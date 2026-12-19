//! The cooker against a model of it: after every kind of edit to a set of
//! declarations, the importers that run must be exactly the assets whose
//! inputs — written out in full, dependencies and all, with no hashing —
//! were never cooked before, and the pack must hold what cooking everything
//! from nothing would give.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use threers_cook::{
    AssetDecl, BuildError, CookCache, CookError, Cooker, FnImporter, Hash256, ImportInput, Pack,
    PackBuilder, PackConfig,
};
use threers_math::Rng;

/// One declared asset, as the model holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Decl {
    importer: String,
    source: Vec<u8>,
    params: BTreeMap<String, String>,
    deps: BTreeSet<String>,
}

/// Everything declared: the assets, and each importer's version.
#[derive(Debug, Clone, PartialEq, Eq)]
struct World {
    assets: BTreeMap<String, Decl>,
    versions: BTreeMap<String, u32>,
}

type Log = Rc<RefCell<Vec<String>>>;

/// Appends `bytes` behind its length, so that no two different lists of
/// parts ever run together into the same output.
fn part(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(bytes);
}

/// What the test importers produce: every input written out, each
/// dependency's cooked bytes included whole. Two assets cook to the same
/// bytes only if they have the same path, importer, version, parameters,
/// source and, all the way down, dependencies.
fn importer(id: &str, version: u32, log: &Log) -> impl threers_cook::Importer + 'static {
    let (tag, log) = (format!("{id}@{version}"), log.clone());
    FnImporter::new(id, version, move |input: &ImportInput<'_>| {
        log.borrow_mut().push(input.path.to_owned());
        let mut out = Vec::new();
        part(&mut out, tag.as_bytes());
        part(&mut out, input.path.as_bytes());
        part(&mut out, input.source);
        for (name, value) in input.params {
            part(&mut out, name.as_bytes());
            part(&mut out, value.as_bytes());
        }
        part(&mut out, b"deps");
        for (path, cooked) in &input.dependencies {
            part(&mut out, path.as_bytes());
            part(&mut out, cooked);
        }
        Ok(out)
    })
}

/// The same bytes worked out from the model by plain recursion: what the
/// asset at `path` must cook to, with no cooker and no cache involved.
fn expected(world: &World, path: &str) -> Vec<u8> {
    let decl = &world.assets[path];
    let mut out = Vec::new();
    part(
        &mut out,
        format!("{}@{}", decl.importer, world.versions[&decl.importer]).as_bytes(),
    );
    part(&mut out, path.as_bytes());
    part(&mut out, &decl.source);
    for (name, value) in &decl.params {
        part(&mut out, name.as_bytes());
        part(&mut out, value.as_bytes());
    }
    part(&mut out, b"deps");
    for dep in &decl.deps {
        part(&mut out, dep.as_bytes());
        part(&mut out, &expected(world, dep));
    }
    out
}

fn declare(path: &str, decl: &Decl) -> AssetDecl {
    let mut asset = AssetDecl::new(path, &decl.importer, decl.source.clone());
    for (name, value) in &decl.params {
        asset = asset.param(name, value);
    }
    for dep in &decl.deps {
        asset = asset.depends_on(dep);
    }
    asset
}

/// A cooker holding `world`, its assets declared last to first.
fn cooker_for(world: &World, log: &Log) -> Cooker {
    let mut cooker = Cooker::new(CONFIG);
    for (path, decl) in world.assets.iter().rev() {
        cooker.add(declare(path, decl)).unwrap();
    }
    for (id, &version) in &world.versions {
        cooker.register(importer(id, version, log)).unwrap();
    }
    cooker
}

const CONFIG: PackConfig = PackConfig {
    alignment: 8,
    chunk_len: 64,
    compress: true,
};

/// Asset `n` may depend only on assets of lower `n`, which keeps the model
/// free of rings; the paths are scrambled so that path order, which the
/// cooker numbers assets by, has nothing to do with dependency order.
fn path_of(n: usize) -> String {
    format!("{:02}-{n}", (n * 7 + 3) % 10)
}

fn number_of(path: &str) -> usize {
    path[3..].parse().unwrap()
}

/// One random edit. Returns false if it turned out to change nothing.
fn edit(world: &mut World, rng: &mut Rng, history: &[World]) -> bool {
    let before = world.clone();
    let paths: Vec<String> = world.assets.keys().cloned().collect();
    // Half the edits land on the same three assets, so that one asset is
    // edited again and again: a value changed back, a parameter set twice.
    let among = if rng.below(2) == 0 {
        paths.len().min(3)
    } else {
        paths.len()
    };
    let pick = paths[rng.below(among)].clone();
    let n = number_of(&pick);
    match rng.below(13) {
        0 => world
            .assets
            .get_mut(&pick)
            .unwrap()
            .source
            .push(rng.next_u32() as u8),
        1 => world.assets.get_mut(&pick).unwrap().source.clear(),
        2 | 10 | 11 => {
            // Few names and few values, so that the same name is often set
            // to a different value, and "a" = "bc" meets "ab" = "c".
            let name = ["a", "ab", ""][rng.below(3)];
            let value = ["bc", "c", "", "a"][rng.below(4)];
            world
                .assets
                .get_mut(&pick)
                .unwrap()
                .params
                .insert(name.into(), value.into());
        }
        3 => {
            let params = &mut world.assets.get_mut(&pick).unwrap().params;
            if let Some(name) = params.keys().next().cloned() {
                params.remove(&name);
            }
        }
        4 if n > 0 => {
            let dep = path_of(rng.below(n));
            if world.assets.contains_key(&dep) {
                world.assets.get_mut(&pick).unwrap().deps.insert(dep);
            }
        }
        5 => {
            let deps = &mut world.assets.get_mut(&pick).unwrap().deps;
            if let Some(dep) = deps.iter().nth(rng.below(deps.len().max(1))).cloned() {
                deps.remove(&dep);
            }
        }
        6 => {
            let id = ["x", "y"][rng.below(2)];
            *world.versions.get_mut(id).unwrap() += 1;
        }
        7 => {
            let decl = world.assets.get_mut(&pick).unwrap();
            decl.importer = if decl.importer == "x" {
                "y".into()
            } else {
                "x".into()
            };
        }
        8 => {
            // Withdraw an asset nothing depends on.
            if paths.len() > 3 && world.assets.values().all(|decl| !decl.deps.contains(&pick)) {
                world.assets.remove(&pick);
            }
        }
        9 => {
            // Declare one that is missing, if any is.
            if let Some(missing) = (0..12)
                .map(path_of)
                .find(|path| !world.assets.contains_key(path))
            {
                let deps = (0..number_of(&missing))
                    .map(path_of)
                    .filter(|dep| world.assets.contains_key(dep) && rng.below(3) == 0)
                    .collect();
                let decl = Decl {
                    importer: "x".into(),
                    source: vec![rng.next_u32() as u8],
                    params: BTreeMap::new(),
                    deps,
                };
                world.assets.insert(missing, decl);
            }
        }
        _ => *world = history[rng.below(history.len())].clone(),
    }
    *world != before
}

/// Sixty random edits to a dozen assets, three times over, a cook after
/// each. The importers themselves record what ran.
#[test]
fn every_kind_of_edit_recooks_exactly_what_it_changes() {
    for seed in 0..3 {
        let mut rng = Rng::new(920 + seed);
        let mut world = World {
            assets: BTreeMap::new(),
            versions: [("x".to_owned(), 1), ("y".to_owned(), 1)].into(),
        };
        for n in 0..10 {
            let deps = (0..n).filter(|_| rng.below(4) == 0).map(path_of).collect();
            let decl = Decl {
                importer: ["x", "y"][rng.below(2)].into(),
                source: vec![n as u8; rng.below(200)],
                params: BTreeMap::new(),
                deps,
            };
            world.assets.insert(path_of(n), decl);
        }
        let log: Log = Log::default();
        let mut cache = CookCache::new();
        // Every output the cache has ever been given: what it may reuse.
        let mut held: BTreeSet<Vec<u8>> = BTreeSet::new();
        let mut history = vec![world.clone()];
        let (mut reverts_to_nothing, mut total_cooked, mut total_declared) = (0, 0, 0);
        for step in 0..60 {
            if step > 0 {
                while !edit(&mut world, &mut rng, &history) {}
                history.push(world.clone());
            }
            let outputs: BTreeMap<String, Vec<u8>> = world
                .assets
                .keys()
                .map(|path| (path.clone(), expected(&world, path)))
                .collect();
            let fresh: BTreeSet<String> = outputs
                .iter()
                .filter(|(_, bytes)| !held.contains(*bytes))
                .map(|(path, _)| path.clone())
                .collect();

            log.borrow_mut().clear();
            let cooker = cooker_for(&world, &log);
            let out = cooker.cook(&mut cache).unwrap();
            let ran = log.borrow().clone();
            assert_eq!(
                ran, out.cooked,
                "seed {seed} step {step}: the report is what ran"
            );
            assert_eq!(
                ran.iter().cloned().collect::<BTreeSet<_>>(),
                fresh,
                "seed {seed} step {step}"
            );
            assert_eq!(ran.len(), fresh.len(), "nothing ran twice");
            for (at, path) in ran.iter().enumerate() {
                for dep in &world.assets[path].deps {
                    if let Some(dep_at) = ran.iter().position(|other| other == dep) {
                        assert!(dep_at < at, "{dep} cooked after {path}: {ran:?}");
                    }
                }
            }
            let reused: BTreeSet<String> = out.reused.iter().cloned().collect();
            assert_eq!(reused.len(), out.reused.len());
            assert!(reused.is_disjoint(&fresh));
            assert_eq!(reused.len() + fresh.len(), world.assets.len());
            if fresh.is_empty() {
                reverts_to_nothing += 1;
            }
            total_cooked += fresh.len();
            total_declared += world.assets.len();

            let mut pack = Pack::from_bytes(&out.pack).unwrap();
            pack.verify().unwrap();
            assert!(pack.paths().eq(world.assets.keys().map(String::as_str)));
            for (path, bytes) in &outputs {
                assert_eq!(&pack.read(path).unwrap(), bytes, "{path}");
                assert!(pack
                    .dependencies(path)
                    .unwrap()
                    .into_iter()
                    .eq(world.assets[path].deps.iter().map(String::as_str)));
                assert_eq!(pack.asset(path).unwrap().key, out.keys[path]);
            }
            // No two assets share a key: the path is part of it.
            assert_eq!(
                out.keys.values().collect::<BTreeSet<_>>().len(),
                world.assets.len()
            );

            held.extend(outputs.into_values());
            match step % 6 {
                // From nothing, the same bytes.
                2 => {
                    let clean = cooker_for(&world, &Log::default())
                        .cook(&mut CookCache::new())
                        .unwrap();
                    assert!(
                        clean.pack == out.pack,
                        "seed {seed} step {step}: clean and incremental differ"
                    );
                    assert_eq!(clean.cooked.len(), world.assets.len());
                }
                // Carry on from the pack alone: the cache then holds this
                // cook's assets and nothing older.
                4 => {
                    cache = CookCache::from_pack(&mut pack).unwrap();
                    assert_eq!(cache.len(), world.assets.len());
                    held = world
                        .assets
                        .keys()
                        .map(|path| expected(&world, path))
                        .collect();
                }
                _ => {}
            }
        }
        assert!(
            reverts_to_nothing >= 1,
            "seed {seed}: no edit was ever undone for free"
        );
        // Some work, and less than cooking everything every time.
        assert!(
            total_cooked > 100 && total_cooked < total_declared,
            "seed {seed}: {total_cooked} of {total_declared} cooked"
        );
    }
}

/// Which nodes each node reaches by one or more steps (Warshall).
fn reach(deps: &[Vec<usize>]) -> Vec<Vec<bool>> {
    let n = deps.len();
    let mut reach = vec![vec![false; n]; n];
    for (node, list) in deps.iter().enumerate() {
        for &dep in list {
            reach[node][dep] = true;
        }
    }
    for k in 0..n {
        for i in 0..n {
            for j in 0..n {
                if reach[i][k] && reach[k][j] {
                    reach[i][j] = true;
                }
            }
        }
    }
    reach
}

/// A named ring is a real one: distinct declared assets, each depending on
/// the next and the last on the first.
fn assert_ring(cycle: &[String], deps: &[Vec<usize>]) {
    let numbers: Vec<usize> = cycle
        .iter()
        .map(|path| path[1..].parse().unwrap())
        .collect();
    assert!(!numbers.is_empty());
    assert_eq!(
        numbers.iter().collect::<BTreeSet<_>>().len(),
        numbers.len(),
        "{cycle:?} repeats"
    );
    for (at, &node) in numbers.iter().enumerate() {
        let next = numbers[(at + 1) % numbers.len()];
        assert!(
            deps[node].contains(&next),
            "{cycle:?} is not a ring of {deps:?}"
        );
    }
}

/// Random graphs, self-dependencies included, given to the cooker and to
/// the pack builder. Each must refuse exactly the graphs in which some
/// asset reaches itself, naming a ring that is really there, and the
/// cooker must refuse before any importer runs.
#[test]
fn rings_are_refused_and_named_and_nothing_else_is() {
    let mut rng = Rng::new(930);
    let (mut rings, mut sound) = (0, 0);
    for _ in 0..500 {
        let n = 1 + rng.below(8);
        let deps: Vec<Vec<usize>> = (0..n)
            .map(|_| (0..n).filter(|_| rng.below(n + 3) == 0).collect())
            .collect();
        let reach = reach(&deps);
        let cyclic = (0..n).any(|node| reach[node][node]);
        let name = |node: usize| format!("n{node}");

        let log = Log::default();
        let mut cooker = Cooker::new(CONFIG);
        cooker.register(importer("x", 1, &log)).unwrap();
        let mut builder = PackBuilder::new(CONFIG);
        let mut order: Vec<usize> = (0..n).collect();
        rng.shuffle(&mut order);
        for node in order {
            let mut asset = AssetDecl::new(&name(node), "x", vec![node as u8]);
            for &dep in &deps[node] {
                asset = asset.depends_on(&name(dep));
            }
            cooker.add(asset).unwrap();
            builder
                .add(
                    &name(node),
                    Hash256::default(),
                    vec![node as u8],
                    deps[node].iter().map(|&dep| name(dep)),
                )
                .unwrap();
        }
        let cooked = cooker.cook(&mut CookCache::new());
        let built = builder.build();
        if cyclic {
            let Err(CookError::Cycle { cycle }) = cooked else {
                panic!(
                    "{deps:?} has a ring, yet the cooker gave {:?}",
                    cooked.map(|out| out.cooked)
                );
            };
            assert_ring(&cycle, &deps);
            assert!(
                log.borrow().is_empty(),
                "an importer ran before the ring was found"
            );
            let Err(BuildError::Cycle { cycle: built }) = built else {
                panic!("{deps:?} has a ring, yet the builder built");
            };
            assert_ring(&built, &deps);
            assert_eq!(built, cycle, "the same graph, the same ring");
            rings += 1;
        } else {
            let out = cooked.unwrap();
            assert_eq!(out.cooked.len(), n);
            for (at, path) in out.cooked.iter().enumerate() {
                let node: usize = path[1..].parse().unwrap();
                for &dep in &deps[node] {
                    assert!(
                        out.cooked
                            .iter()
                            .position(|other| *other == name(dep))
                            .unwrap()
                            < at
                    );
                }
            }
            built.unwrap();
            sound += 1;
        }
    }
    assert!(rings > 100 && sound > 100, "{rings} rings, {sound} sound");
}
