//! The cooker: what is cooked, when, in what order, and what comes out.

mod common;

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use common::random_bytes;
use threers_cook::{
    AssetDecl, CookCache, CookError, Cooker, FnImporter, ImportInput, Pack, PackConfig,
};
use threers_math::Rng;

/// The paths an importer was run on, in order.
type Log = Rc<RefCell<Vec<String>>>;

/// What the "join" importer makes, written out independently of it: a tag,
/// the parameters, the source, then each dependency's cooked bytes in path
/// order behind its path.
fn join(tag: &str, input: &ImportInput<'_>) -> Vec<u8> {
    let mut out = format!("[{tag}:{}", input.path).into_bytes();
    for (name, value) in input.params {
        out.extend_from_slice(format!(" {name}={value}").as_bytes());
    }
    out.push(b']');
    out.extend_from_slice(input.source);
    for (path, cooked) in &input.dependencies {
        out.extend_from_slice(format!("<{path}>").as_bytes());
        out.extend_from_slice(cooked);
    }
    out
}

fn logging_importer(id: &str, version: u32, log: &Log) -> impl threers_cook::Importer + 'static {
    let log = log.clone();
    let tag = format!("{id}{version}");
    FnImporter::new(id, version, move |input: &ImportInput<'_>| {
        log.borrow_mut().push(input.path.to_owned());
        Ok(join(&tag, input))
    })
}

/// A test's own copy of what it declared.
#[derive(Clone)]
struct Decl {
    importer: &'static str,
    source: Vec<u8>,
    params: BTreeMap<String, String>,
    dependencies: BTreeSet<String>,
}

impl Decl {
    fn declare(&self, path: &str) -> AssetDecl {
        let mut decl = AssetDecl::new(path, self.importer, self.source.clone());
        for (name, value) in &self.params {
            decl = decl.param(name, value);
        }
        for dependency in &self.dependencies {
            decl = decl.depends_on(dependency);
        }
        decl
    }
}

/// A random acyclic set of declarations. Paths are random, so a
/// dependency's path may sort before or after its dependent's.
fn random_decls(rng: &mut Rng, count: usize) -> BTreeMap<String, Decl> {
    let mut made: Vec<String> = Vec::new();
    let mut decls = BTreeMap::new();
    while made.len() < count {
        let path = format!("{:06x}", rng.next_u32() & 0xff_ffff);
        if decls.contains_key(&path) {
            continue;
        }
        let mut dependencies = BTreeSet::new();
        for _ in 0..rng.below(4) {
            if let Some(other) = rng.pick(&made) {
                dependencies.insert(other.clone());
            }
        }
        let importer = ["join", "other"][rng.below(2)];
        let len = rng.below(400);
        let decl = Decl {
            importer,
            source: random_bytes(rng, len),
            params: BTreeMap::new(),
            dependencies,
        };
        decls.insert(path.clone(), decl);
        made.push(path);
    }
    decls
}

/// What every asset should cook to, worked out by recursion on the
/// declarations with the importer's tags given.
fn expected_outputs(
    decls: &BTreeMap<String, Decl>,
    tags: &BTreeMap<&str, String>,
) -> BTreeMap<String, Vec<u8>> {
    fn cook(
        path: &str,
        decls: &BTreeMap<String, Decl>,
        tags: &BTreeMap<&str, String>,
        done: &mut BTreeMap<String, Vec<u8>>,
    ) {
        if done.contains_key(path) {
            return;
        }
        let decl = &decls[path];
        for dependency in &decl.dependencies {
            cook(dependency, decls, tags, done);
        }
        let dependencies = decl
            .dependencies
            .iter()
            .map(|d| (d.as_str(), done[d].as_slice()))
            .collect();
        let input = ImportInput {
            path,
            source: &decl.source,
            params: &decl.params,
            dependencies,
        };
        let bytes = join(&tags[decl.importer], &input);
        done.insert(path.to_owned(), bytes);
    }
    let mut done = BTreeMap::new();
    for path in decls.keys() {
        cook(path, decls, tags, &mut done);
    }
    done
}

/// `roots` and every asset that depends on any of them, directly or not:
/// grown until it stops growing.
fn dependents_by_fixpoint(decls: &BTreeMap<String, Decl>, roots: &[&str]) -> BTreeSet<String> {
    let mut set: BTreeSet<String> = roots.iter().map(|&r| r.to_owned()).collect();
    loop {
        let before = set.len();
        for (path, decl) in decls {
            if decl.dependencies.iter().any(|d| set.contains(d)) {
                set.insert(path.clone());
            }
        }
        if set.len() == before {
            return set;
        }
    }
}

fn cooker_for(decls: &BTreeMap<String, Decl>, log: &Log) -> Cooker {
    let mut cooker = Cooker::new(PackConfig {
        chunk_len: 256,
        ..PackConfig::default()
    });
    cooker.register(logging_importer("join", 1, log)).unwrap();
    cooker.register(logging_importer("other", 1, log)).unwrap();
    for (path, decl) in decls {
        cooker.add(decl.declare(path)).unwrap();
    }
    cooker
}

/// Each path in `order` comes after all of its dependencies that are also
/// in `order`.
fn assert_dependency_order(order: &[String], decls: &BTreeMap<String, Decl>) {
    for (at, path) in order.iter().enumerate() {
        for dependency in &decls[path].dependencies {
            assert!(
                !order[at..].contains(dependency),
                "{dependency} was cooked after {path}, which needs it"
            );
        }
    }
}

fn assert_pack_holds(
    pack: &[u8],
    expected: &BTreeMap<String, Vec<u8>>,
    decls: &BTreeMap<String, Decl>,
) {
    let mut pack = Pack::from_bytes(pack).unwrap();
    assert_eq!(
        pack.paths().collect::<Vec<_>>(),
        expected.keys().collect::<Vec<_>>()
    );
    for (path, bytes) in expected {
        assert!(pack.read(path).unwrap() == *bytes, "asset {path}");
        assert_eq!(
            pack.dependencies(path).unwrap(),
            decls[path].dependencies.iter().collect::<Vec<_>>()
        );
    }
    pack.verify().unwrap();
}

/// The heart of it: on random graphs, a first cook runs every importer
/// once; an unchanged cook runs none; a cook after one change runs exactly
/// the changed asset and what depends on it; and each time the pack holds
/// what cooking everything from scratch would give.
#[test]
fn recooks_exactly_the_changed_asset_and_its_dependents() {
    let mut rng = Rng::new(21);
    let tags = BTreeMap::from([("join", "join1".to_owned()), ("other", "other1".to_owned())]);
    for _ in 0..12 {
        let mut decls = random_decls(&mut rng, 30);
        let log: Log = Log::default();
        let mut cooker = cooker_for(&decls, &log);
        let mut cache = CookCache::new();

        let first = cooker.cook(&mut cache).unwrap();
        assert_eq!(
            first.cooked.iter().cloned().collect::<BTreeSet<_>>(),
            decls.keys().cloned().collect()
        );
        assert_eq!(first.cooked.len(), decls.len(), "each once");
        assert_eq!(*log.borrow(), first.cooked, "the report is what ran");
        assert!(first.reused.is_empty());
        assert_dependency_order(&first.cooked, &decls);
        assert_pack_holds(&first.pack, &expected_outputs(&decls, &tags), &decls);

        log.borrow_mut().clear();
        let again = cooker.cook(&mut cache).unwrap();
        assert!(
            again.cooked.is_empty() && log.borrow().is_empty(),
            "nothing changed, nothing ran"
        );
        assert_eq!(again.reused.len(), decls.len());
        assert!(again.pack == first.pack);

        for _ in 0..6 {
            let paths: Vec<String> = decls.keys().cloned().collect();
            let changed = rng.pick(&paths).unwrap().clone();
            // Change the source or a parameter; either is an input.
            let decl = decls.get_mut(&changed).unwrap();
            if rng.chance(0.5) {
                decl.source.push(rng.next_u32() as u8);
                cooker.set_source(&changed, decl.source.clone()).unwrap();
            } else {
                decl.params
                    .insert("quality".into(), rng.next_u32().to_string());
                cooker.replace(decl.declare(&changed));
            }
            log.borrow_mut().clear();
            let out = cooker.cook(&mut cache).unwrap();
            let expected = dependents_by_fixpoint(&decls, &[&changed]);
            assert_eq!(
                out.cooked.iter().cloned().collect::<BTreeSet<_>>(),
                expected,
                "after changing {changed}"
            );
            assert_eq!(out.cooked.len(), expected.len(), "each once");
            assert_eq!(*log.borrow(), out.cooked);
            assert_eq!(out.cooked.len() + out.reused.len(), decls.len());
            assert_eq!(
                out.cooked[0], changed,
                "the changed asset first: the rest depend on it"
            );
            assert_dependency_order(&out.cooked, &decls);
            assert_pack_holds(&out.pack, &expected_outputs(&decls, &tags), &decls);

            // An incremental cook and a cook from nothing are the same bytes.
            let fresh = cooker_for(&decls, &Log::default())
                .cook(&mut CookCache::new())
                .unwrap();
            assert!(out.pack == fresh.pack, "incremental and clean cooks agree");
            assert_eq!(out.keys, fresh.keys);
        }
    }
}

/// Raising an importer's version recooks every asset that uses it and
/// their dependents, and nothing else.
#[test]
fn a_new_importer_version_recooks_its_assets_and_their_dependents() {
    let mut rng = Rng::new(22);
    for _ in 0..8 {
        let decls = random_decls(&mut rng, 25);
        let log: Log = Log::default();
        let mut cooker = cooker_for(&decls, &log);
        let mut cache = CookCache::new();
        cooker.cook(&mut cache).unwrap();

        cooker.replace_importer(logging_importer("other", 2, &log));
        log.borrow_mut().clear();
        let out = cooker.cook(&mut cache).unwrap();
        let users: Vec<&str> = decls
            .iter()
            .filter(|(_, d)| d.importer == "other")
            .map(|(p, _)| p.as_str())
            .collect();
        assert_eq!(
            out.cooked.iter().cloned().collect::<BTreeSet<_>>(),
            dependents_by_fixpoint(&decls, &users)
        );
        assert_dependency_order(&out.cooked, &decls);
        let tags = BTreeMap::from([("join", "join1".to_owned()), ("other", "other2".to_owned())]);
        assert_pack_holds(&out.pack, &expected_outputs(&decls, &tags), &decls);

        // Going back to version 1 finds everything still in the cache.
        cooker.replace_importer(logging_importer("other", 1, &log));
        assert!(cooker.cook(&mut cache).unwrap().cooked.is_empty());
    }
}

#[test]
fn declaration_order_does_not_change_the_pack() {
    let mut rng = Rng::new(23);
    let decls = random_decls(&mut rng, 40);
    let reference = cooker_for(&decls, &Log::default())
        .cook(&mut CookCache::new())
        .unwrap();
    for _ in 0..5 {
        let mut order: Vec<&String> = decls.keys().collect();
        rng.shuffle(&mut order);
        let mut cooker = Cooker::new(PackConfig {
            chunk_len: 256,
            ..PackConfig::default()
        });
        // Assets first, importers after, and those in the other order too.
        for path in order {
            cooker.add(decls[path].declare(path)).unwrap();
        }
        cooker
            .register(logging_importer("other", 1, &Log::default()))
            .unwrap();
        cooker
            .register(logging_importer("join", 1, &Log::default()))
            .unwrap();
        let out = cooker.cook(&mut CookCache::new()).unwrap();
        assert!(out.pack == reference.pack, "byte-identical");
        assert_eq!(out.cooked, reference.cooked, "and cooked in the same order");
    }
}

/// A pack is its own cache: a cook started from nothing but the last pack
/// recooks only what changed since.
#[test]
fn a_previous_pack_serves_as_the_cache() {
    let mut rng = Rng::new(24);
    let mut decls = random_decls(&mut rng, 20);
    let log: Log = Log::default();
    let first = cooker_for(&decls, &log)
        .cook(&mut CookCache::new())
        .unwrap();

    let mut cache = CookCache::from_pack(&mut Pack::from_bytes(&first.pack).unwrap()).unwrap();
    assert_eq!(cache.len(), decls.len());
    for (path, key) in &first.keys {
        assert_eq!(
            cache.get(key),
            Some(
                Pack::from_bytes(&first.pack)
                    .unwrap()
                    .read(path)
                    .unwrap()
                    .as_slice()
            )
        );
    }
    log.borrow_mut().clear();
    let again = cooker_for(&decls, &log).cook(&mut cache).unwrap();
    assert!(again.cooked.is_empty() && again.pack == first.pack);

    let changed = decls.keys().next().unwrap().clone();
    decls.get_mut(&changed).unwrap().source = b"new".to_vec();
    let out = cooker_for(&decls, &log).cook(&mut cache).unwrap();
    assert_eq!(
        out.cooked.iter().cloned().collect::<BTreeSet<_>>(),
        dependents_by_fixpoint(&decls, &[&changed])
    );

    // Dropping what the last cook did not use leaves exactly its assets.
    assert!(cache.len() > decls.len());
    let live: BTreeSet<_> = out.keys.values().copied().collect();
    cache.retain(|key| live.contains(key));
    assert_eq!(cache.len(), decls.len());
    assert!(cooker_for(&decls, &log)
        .cook(&mut cache)
        .unwrap()
        .cooked
        .is_empty());
}

#[test]
fn a_cycle_is_an_error_that_names_it() {
    let log = Log::default();
    let mut cooker = Cooker::new(PackConfig::default());
    cooker.register(logging_importer("join", 1, &log)).unwrap();
    cooker.add(AssetDecl::new("free", "join", vec![])).unwrap();
    cooker
        .add(AssetDecl::new("material", "join", vec![]).depends_on("texture"))
        .unwrap();
    cooker
        .add(
            AssetDecl::new("texture", "join", vec![])
                .depends_on("atlas")
                .depends_on("free"),
        )
        .unwrap();
    cooker
        .add(AssetDecl::new("atlas", "join", vec![]).depends_on("material"))
        .unwrap();
    cooker
        .add(AssetDecl::new("scene", "join", vec![]).depends_on("material"))
        .unwrap();
    let error = cooker.cook(&mut CookCache::new()).unwrap_err();
    let CookError::Cycle { cycle } = &error else {
        panic!("{error:?}")
    };
    // atlas needs material needs texture needs atlas; scene and free are
    // not part of it.
    assert_eq!(cycle, &["atlas", "material", "texture"]);
    assert_eq!(
        error.to_string(),
        "assets depend on each other in a cycle: atlas -> material -> texture -> atlas"
    );
    assert!(
        log.borrow().is_empty(),
        "nothing is cooked when the graph is wrong"
    );

    // An asset that depends on itself is the shortest cycle.
    cooker.replace(AssetDecl::new("atlas", "join", vec![]));
    cooker.replace(AssetDecl::new("free", "join", vec![]).depends_on("free"));
    let error = cooker.cook(&mut CookCache::new()).unwrap_err();
    assert!(
        matches!(&error, CookError::Cycle { cycle } if cycle == &["free"]),
        "{error:?}"
    );
    assert!(error.to_string().ends_with("free -> free"));

    // Break it and the rest cooks.
    cooker.replace(AssetDecl::new("free", "join", vec![]));
    assert_eq!(
        cooker.cook(&mut CookCache::new()).unwrap().cooked,
        ["atlas", "free", "texture", "material", "scene"]
    );
}

#[test]
fn bad_declarations_are_errors() {
    let log = Log::default();
    let mut cooker = Cooker::new(PackConfig::default());
    cooker.register(logging_importer("join", 1, &log)).unwrap();
    assert!(matches!(
        cooker.register(logging_importer("join", 2, &log)),
        Err(CookError::DuplicateImporter { id }) if id == "join"
    ));
    cooker
        .add(AssetDecl::new("a", "join", vec![1]).depends_on("missing"))
        .unwrap();
    assert!(
        matches!(cooker.add(AssetDecl::new("a", "join", vec![])), Err(CookError::DuplicateAsset { path }) if path == "a")
    );
    assert!(
        matches!(cooker.set_source("b", vec![]), Err(CookError::UnknownAsset { path }) if path == "b")
    );
    assert!(matches!(
        cooker.cook(&mut CookCache::new()),
        Err(CookError::UnknownDependency { asset, dependency }) if asset == "a" && dependency == "missing"
    ));
    cooker.replace(AssetDecl::new("a", "nobody", vec![1]));
    assert!(matches!(
        cooker.cook(&mut CookCache::new()),
        Err(CookError::UnknownImporter { asset, importer }) if asset == "a" && importer == "nobody"
    ));
    assert_eq!(
        cooker.remove("a").map(|decl| decl.path().to_owned()),
        Some("a".to_owned())
    );
    assert_eq!(cooker.paths().count(), 0);
}

/// A failing importer is reported with the asset it failed on, and what
/// cooked before it stays in the cache for the retry.
#[test]
fn an_importer_failure_names_the_asset_and_keeps_earlier_work() {
    #[derive(Debug)]
    struct Unreadable;
    impl std::fmt::Display for Unreadable {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "unreadable source")
        }
    }
    impl std::error::Error for Unreadable {}

    let log = Log::default();
    let mut cooker = Cooker::new(PackConfig::default());
    cooker.register(logging_importer("join", 1, &log)).unwrap();
    cooker
        .register(FnImporter::new("picky", 1, |input: &ImportInput<'_>| {
            if input.source.is_empty() {
                Err(Unreadable.into())
            } else {
                Ok(input.source.to_vec())
            }
        }))
        .unwrap();
    cooker
        .add(AssetDecl::new("base", "join", b"x".to_vec()))
        .unwrap();
    cooker
        .add(AssetDecl::new("top", "picky", vec![]).depends_on("base"))
        .unwrap();
    let mut cache = CookCache::new();
    let error = cooker.cook(&mut cache).unwrap_err();
    assert!(
        matches!(&error, CookError::Import { asset, importer, .. } if asset == "top" && importer == "picky")
    );
    assert!(error.to_string().contains("unreadable source"), "{error}");
    assert!(std::error::Error::source(&error).is_some());

    cooker.set_source("top", b"fine".to_vec()).unwrap();
    let out = cooker.cook(&mut cache).unwrap();
    assert_eq!(
        (out.cooked, out.reused),
        (vec!["top".to_owned()], vec!["base".to_owned()])
    );
    assert_eq!(
        *log.borrow(),
        ["base"],
        "base was cooked once, in the failed run"
    );
}
