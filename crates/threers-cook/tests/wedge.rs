//! Wedges: what is declared, what is shared, and what a change recooks.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use threers_cook::{
    AssetDecl, CookCache, Cooker, FnImporter, ImportInput, Pack, PackConfig, Wedge, WedgeError,
    WedgeStage,
};

/// The paths an importer was run on, in order.
type Log = Rc<RefCell<Vec<String>>>;

/// What every importer here makes, written out independently of the
/// cooker: its tag, its parameters in order, its source, then what each
/// dependency cooked to.
fn join(tag: &str, input: &ImportInput<'_>) -> Vec<u8> {
    let mut out = format!("[{tag}").into_bytes();
    for (name, value) in input.params {
        out.extend_from_slice(format!(" {name}={value}").as_bytes());
    }
    out.push(b']');
    out.extend_from_slice(input.source);
    for cooked in input.dependencies.values() {
        out.extend_from_slice(cooked);
    }
    out
}

fn cooker(log: &Log) -> Cooker {
    let mut cooker = Cooker::new(PackConfig::default());
    for id in ["sim", "mesh", "render", "sheet"] {
        let log = log.clone();
        cooker
            .register(FnImporter::new(id, 1, move |input: &ImportInput<'_>| {
                log.borrow_mut().push(input.path.to_owned());
                Ok(join(id, input))
            }))
            .unwrap();
    }
    cooker
}

/// A liquid at three viscosities and two seeds, meshed, and rendered at two
/// sample counts.
fn pour() -> Wedge {
    Wedge::new("pour")
        .axis("viscosity", ["0.1", "1", "10"])
        .count("seed", 7, 2)
        .axis("samples", [16, 64])
        .stage(
            WedgeStage::new("sim", "sim", b"tank".to_vec())
                .param("frames", "48")
                .takes("viscosity")
                .takes("seed"),
        )
        .stage(WedgeStage::new("mesh", "mesh", Vec::new()).after("sim"))
        .stage(
            WedgeStage::new("frame", "render", b"camera".to_vec())
                .takes("samples")
                .after("mesh"),
        )
}

#[test]
fn every_combination_is_a_variant_and_shared_work_is_declared_once() {
    let log = Log::default();
    let mut cooker = cooker(&log);
    let wedge = pour();
    assert_eq!(wedge.variant_count().unwrap(), 12);
    let plan = wedge.declare(&mut cooker).unwrap();
    assert_eq!(plan.variants.len(), 12);
    // The last axis changes fastest.
    let values = |i: usize| -> Vec<&str> {
        ["viscosity", "seed", "samples"]
            .map(|a| plan.variants[i].values[a].as_str())
            .to_vec()
    };
    assert_eq!(values(0), ["0.1", "7", "16"]);
    assert_eq!(values(1), ["0.1", "7", "64"]);
    assert_eq!(values(2), ["0.1", "8", "16"]);
    assert_eq!(values(11), ["10", "8", "64"]);
    // Six simulations and six meshes, which do not depend on the samples;
    // twelve frames, which do.
    assert_eq!(plan.assets.len(), 6 + 6 + 12);
    assert_eq!(plan.path(0, "sim"), plan.path(1, "sim"));
    assert_eq!(plan.path(0, "mesh"), plan.path(1, "mesh"));
    assert_ne!(plan.path(0, "frame"), plan.path(1, "frame"));
    assert_ne!(plan.path(0, "sim"), plan.path(2, "sim"));
    assert_eq!(plan.path(0, "sim"), Some("pour/sim/seed=7,viscosity=0.1"));
    assert_eq!(
        plan.path(11, "frame"),
        Some("pour/frame/samples=64,seed=8,viscosity=10")
    );
    assert_eq!(plan.path(12, "frame"), None);
    assert_eq!(plan.path(0, "nothing"), None);
    assert!(plan.assets.iter().all(|p| p.starts_with("pour/")));
    assert_eq!(cooker.paths().count(), 24);

    let mut cache = CookCache::new();
    let out = cooker.cook(&mut cache).unwrap();
    assert_eq!(out.cooked.len(), 24);
    assert_eq!(plan.cooked(&out).len(), 24);
    assert_eq!(log.borrow().len(), 24);

    // Each frame is what its own settings make, all the way down.
    let mut pack = Pack::from_bytes(&out.pack).unwrap();
    for v in &plan.variants {
        let (visc, seed, samples) = (
            &v.values["viscosity"],
            &v.values["seed"],
            &v.values["samples"],
        );
        let want = format!(
            "[render samples={samples}]camera[mesh][sim frames=48 seed={seed} viscosity={visc}]tank"
        );
        assert_eq!(pack.read(&v.paths["frame"]).unwrap(), want.as_bytes());
        // And it is read with what it was made from, each after what it
        // needs.
        assert_eq!(
            pack.closure(&v.paths["frame"]).unwrap(),
            [
                v.paths["sim"].as_str(),
                v.paths["mesh"].as_str(),
                v.paths["frame"].as_str()
            ]
        );
    }
    pack.verify().unwrap();

    // The settings are found again.
    assert_eq!(plan.find(&[("viscosity", "1")]), [4, 5, 6, 7]);
    assert_eq!(plan.find(&[("viscosity", "1"), ("samples", "64")]), [5, 7]);
    assert_eq!(plan.find(&[]).len(), 12);
    assert!(plan.find(&[("viscosity", "3")]).is_empty());
    assert!(plan.find(&[("colour", "red")]).is_empty());
}

#[test]
fn a_second_cook_cooks_nothing_and_a_new_value_only_what_is_new() {
    let log = Log::default();
    let mut cooker = cooker(&log);
    let mut cache = CookCache::new();
    let plan = pour().declare(&mut cooker).unwrap();
    let first = cooker.cook(&mut cache).unwrap();

    log.borrow_mut().clear();
    let again = cooker.cook(&mut cache).unwrap();
    assert!(again.cooked.is_empty() && log.borrow().is_empty());
    assert_eq!(plan.reused(&again).len(), 24);
    assert_eq!(again.pack, first.pack);

    // One more sample count: twelve frames become eighteen, and only the
    // six new ones are cooked. No simulation runs.
    let wider = Wedge::new("pour")
        .axis("viscosity", ["0.1", "1", "10"])
        .count("seed", 7, 2)
        .axis("samples", [16, 64, 256])
        .stage(
            WedgeStage::new("sim", "sim", b"tank".to_vec())
                .param("frames", "48")
                .takes("viscosity")
                .takes("seed"),
        )
        .stage(WedgeStage::new("mesh", "mesh", Vec::new()).after("sim"))
        .stage(
            WedgeStage::new("frame", "render", b"camera".to_vec())
                .takes("samples")
                .after("mesh"),
        );
    let plan = wider.declare(&mut cooker).unwrap();
    assert_eq!(plan.variants.len(), 18);
    let out = cooker.cook(&mut cache).unwrap();
    assert_eq!(out.cooked.len(), 6);
    assert!(out
        .cooked
        .iter()
        .all(|p| p.starts_with("pour/frame/samples=256,")));
    assert_eq!(plan.reused(&out).len(), 24);

    // A value taken away takes its assets away.
    let narrower = Wedge::new("pour")
        .axis("viscosity", ["1"])
        .stage(WedgeStage::new("sim", "sim", b"tank".to_vec()).takes("viscosity"));
    let plan = narrower.declare(&mut cooker).unwrap();
    assert_eq!(cooker.paths().collect::<Vec<_>>(), ["pour/sim/viscosity=1"]);
    assert_eq!(plan.assets.len(), 1);
    // And the plan takes the rest.
    plan.withdraw(&mut cooker);
    assert_eq!(cooker.paths().count(), 0);
}

#[test]
fn a_changed_stage_recooks_from_there_on() {
    let log = Log::default();
    let mut cooker = cooker(&log);
    let mut cache = CookCache::new();
    pour().declare(&mut cooker).unwrap();
    cooker.cook(&mut cache).unwrap();
    // The camera moves: frames are rendered again, from the meshes there
    // are.
    let moved = Wedge::new("pour")
        .axis("viscosity", ["0.1", "1", "10"])
        .count("seed", 7, 2)
        .axis("samples", [16, 64])
        .stage(
            WedgeStage::new("sim", "sim", b"tank".to_vec())
                .param("frames", "48")
                .takes("viscosity")
                .takes("seed"),
        )
        .stage(WedgeStage::new("mesh", "mesh", Vec::new()).after("sim"))
        .stage(
            WedgeStage::new("frame", "render", b"another camera".to_vec())
                .takes("samples")
                .after("mesh"),
        );
    moved.declare(&mut cooker).unwrap();
    log.borrow_mut().clear();
    let out = cooker.cook(&mut cache).unwrap();
    assert_eq!(out.cooked.len(), 12);
    assert!(log.borrow().iter().all(|p| p.starts_with("pour/frame/")));
    assert_eq!(out.reused.len(), 12);
}

#[test]
fn zipped_axes_pair_up() {
    let log = Log::default();
    let mut cooker = cooker(&log);
    let wedge = Wedge::new("takes")
        .axis("viscosity", ["0.1", "10"])
        .axis("samples", ["16", "64"])
        .zipped()
        .stage(WedgeStage::new("sim", "sim", Vec::new()).takes("viscosity"))
        .stage(
            WedgeStage::new("frame", "render", Vec::new())
                .takes("samples")
                .after("sim"),
        );
    let plan = wedge.declare(&mut cooker).unwrap();
    let pairs: Vec<(&str, &str)> = plan
        .variants
        .iter()
        .map(|v| (v.values["viscosity"].as_str(), v.values["samples"].as_str()))
        .collect();
    assert_eq!(pairs, [("0.1", "16"), ("10", "64")]);
    assert_eq!(plan.assets.len(), 4);

    let uneven = Wedge::new("takes")
        .axis("a", ["1", "2"])
        .axis("b", ["1", "2", "3"])
        .zipped();
    assert!(matches!(
        uneven.declare(&mut cooker),
        Err(WedgeError::UnevenAxes {
            len: 3,
            other_len: 2,
            ..
        })
    ));
    // The failed wedge left the good one as it was.
    assert_eq!(cooker.paths().count(), 4);
}

#[test]
fn a_gathering_is_cooked_from_every_variant() {
    let log = Log::default();
    let mut cooker = cooker(&log);
    // What the sheet's importer was told about each frame.
    let told: Rc<RefCell<BTreeMap<String, String>>> = Rc::default();
    let seen = told.clone();
    cooker.replace_importer(FnImporter::new(
        "sheet",
        1,
        move |input: &ImportInput<'_>| {
            for path in input.dependencies.keys() {
                seen.borrow_mut()
                    .insert((*path).to_owned(), input.params[*path].clone());
            }
            Ok(format!("{} frames", input.dependencies.len()).into_bytes())
        },
    ));
    let wedge = Wedge::new("look")
        .range("roughness", 0.0, 1.0, 5)
        .stage(WedgeStage::new("frame", "render", Vec::new()).takes("roughness"))
        .gather("sheet", "sheet", "frame");
    let plan = wedge.declare(&mut cooker).unwrap();
    assert_eq!(plan.gathered["sheet"], "look/sheet");
    let mut cache = CookCache::new();
    let out = cooker.cook(&mut cache).unwrap();
    // The sheet after all its frames.
    assert_eq!(out.cooked.last().map(String::as_str), Some("look/sheet"));
    let mut pack = Pack::from_bytes(&out.pack).unwrap();
    assert_eq!(pack.read("look/sheet").unwrap(), b"5 frames");
    assert_eq!(told.borrow().len(), 5);
    assert_eq!(told.borrow()["look/frame/roughness=0.25"], "roughness=0.25");
    assert_eq!(told.borrow()["look/frame/roughness=1"], "roughness=1");

    // One more frame: it and the sheet are cooked, and nothing else.
    let wedge = Wedge::new("look")
        .axis("roughness", ["0", "0.25", "0.5", "0.75", "1", "2"])
        .stage(WedgeStage::new("frame", "render", Vec::new()).takes("roughness"))
        .gather("sheet", "sheet", "frame");
    wedge.declare(&mut cooker).unwrap();
    let out = cooker.cook(&mut cache).unwrap();
    assert_eq!(out.cooked, ["look/frame/roughness=2", "look/sheet"]);
}

#[test]
fn a_wedge_lives_beside_other_assets() {
    let log = Log::default();
    let mut cooker = cooker(&log);
    cooker
        .add(AssetDecl::new("scene", "mesh", b"room".to_vec()))
        .unwrap();
    // Not the wedge's, though its name begins the same.
    cooker
        .add(AssetDecl::new("lighting", "mesh", b"lamp".to_vec()))
        .unwrap();
    let wedge = Wedge::new("light")
        .axis("exposure", ["-1", "0", "1"])
        .stage(
            WedgeStage::new("frame", "render", Vec::new())
                .takes("exposure")
                .depends_on("scene"),
        );
    let plan = wedge.declare(&mut cooker).unwrap();
    let mut cache = CookCache::new();
    let out = cooker.cook(&mut cache).unwrap();
    assert_eq!(out.cooked.len(), 5);
    assert_eq!(plan.cooked(&out).len(), 3);
    let mut pack = Pack::from_bytes(&out.pack).unwrap();
    assert_eq!(
        pack.read("light/frame/exposure=-1").unwrap(),
        b"[render exposure=-1][mesh]room"
    );
    // The scene changes: every frame is cooked again.
    cooker.set_source("scene", b"hall".to_vec()).unwrap();
    let out = cooker.cook(&mut cache).unwrap();
    assert_eq!(plan.cooked(&out).len(), 3);
    assert_eq!(out.reused, ["lighting"]);
    // Declared again, the wedge leaves the others alone.
    wedge.declare(&mut cooker).unwrap();
    assert!(cooker.paths().any(|p| p == "lighting") && cooker.paths().any(|p| p == "scene"));
    // A stage that wants an asset nobody declared is the cooker's error.
    let lost =
        Wedge::new("lost").stage(WedgeStage::new("a", "mesh", Vec::new()).depends_on("nowhere"));
    lost.declare(&mut cooker).unwrap();
    assert!(cooker.cook(&mut cache).is_err());
}

#[test]
fn awkward_values_still_get_their_own_paths() {
    let log = Log::default();
    let mut cooker = cooker(&log);
    let long = "x".repeat(500);
    let wedge = Wedge::new("odd")
        .axis("file", ["a/b", "a", "b", long.as_str(), "", "é=,"])
        .stage(WedgeStage::new("load", "sim", Vec::new()).takes("file"));
    let plan = wedge.declare(&mut cooker).unwrap();
    assert_eq!(plan.assets.len(), 6);
    assert!(plan.assets.iter().all(|p| p.len() < 200));
    // Exactly the wedge's name, the stage, and one more part.
    assert!(
        plan.assets.iter().all(|p| p.matches('/').count() == 2),
        "{:?}",
        plan.assets
    );
    let mut cache = CookCache::new();
    let out = cooker.cook(&mut cache).unwrap();
    let mut pack = Pack::from_bytes(&out.pack).unwrap();
    let which = plan.find(&[("file", "a/b")])[0];
    assert_eq!(
        pack.read(plan.path(which, "load").unwrap()).unwrap(),
        b"[sim file=a/b]"
    );
    let which = plan.find(&[("file", long.as_str())])[0];
    assert_eq!(
        pack.read(plan.path(which, "load").unwrap()).unwrap(),
        format!("[sim file={long}]").as_bytes()
    );
}

#[test]
fn a_wedge_with_no_axes_is_its_stages_once() {
    let log = Log::default();
    let mut cooker = cooker(&log);
    let wedge = Wedge::new("once")
        .stage(WedgeStage::new("sim", "sim", Vec::new()))
        .stage(WedgeStage::new("mesh", "mesh", Vec::new()).after("sim"));
    let plan = wedge.declare(&mut cooker).unwrap();
    assert_eq!(plan.variants.len(), 1);
    assert_eq!(plan.path(0, "mesh"), Some("once/mesh"));
    // An axis nothing takes makes variations that are all the same assets.
    let wedge = Wedge::new("once")
        .axis("unused", ["1", "2", "3"])
        .stage(WedgeStage::new("sim", "sim", Vec::new()));
    let plan = wedge.declare(&mut cooker).unwrap();
    assert_eq!(plan.variants.len(), 3);
    assert_eq!(plan.assets.len(), 1);
}

#[test]
fn what_is_wrong_with_a_wedge_is_said() {
    let log = Log::default();
    let mut cooker = cooker(&log);
    cooker
        .add(AssetDecl::new("keep", "mesh", Vec::new()))
        .unwrap();
    let stage = |name: &str| WedgeStage::new(name, "sim", Vec::new());
    let check = |wedge: Wedge, cooker: &mut Cooker| {
        let e = wedge.declare(cooker).unwrap_err();
        // Nothing was declared.
        assert_eq!(cooker.paths().collect::<Vec<_>>(), ["keep"]);
        assert!(!e.to_string().is_empty());
        e
    };
    let c = &mut cooker;
    assert!(matches!(
        check(Wedge::new(""), c),
        WedgeError::BadName { .. }
    ));
    assert!(matches!(
        check(Wedge::new("a/b"), c),
        WedgeError::BadName { .. }
    ));
    assert!(matches!(
        check(Wedge::new("w").stage(stage("a/b")), c),
        WedgeError::BadName { .. }
    ));
    assert!(matches!(
        check(Wedge::new("w").axis("a", Vec::<String>::new()), c),
        WedgeError::EmptyAxis { .. }
    ));
    assert!(matches!(
        check(Wedge::new("w").axis("a", ["1"]).axis("a", ["2"]), c),
        WedgeError::DuplicateAxis { .. }
    ));
    assert!(matches!(
        check(Wedge::new("w").stage(stage("s")).stage(stage("s")), c),
        WedgeError::DuplicateStage { .. }
    ));
    assert!(matches!(
        check(
            Wedge::new("w").stage(stage("s")).gather("s", "sheet", "s"),
            c
        ),
        WedgeError::DuplicateStage { .. }
    ));
    assert!(matches!(
        check(Wedge::new("w").stage(stage("s").takes("nothing")), c),
        WedgeError::UnknownAxis { .. }
    ));
    assert!(matches!(
        check(Wedge::new("w").stage(stage("s").after("nothing")), c),
        WedgeError::UnknownStage { .. }
    ));
    assert!(matches!(
        check(
            Wedge::new("w")
                .stage(stage("s"))
                .gather("g", "sheet", "nothing"),
            c
        ),
        WedgeError::UnknownStage { .. }
    ));
    let ring = Wedge::new("w")
        .stage(stage("a").after("c"))
        .stage(stage("b").after("a"))
        .stage(stage("c").after("b"));
    match check(ring, c) {
        WedgeError::Cycle { cycle } => assert_eq!(cycle.len(), 3),
        other => panic!("{other}"),
    }
    assert!(matches!(
        check(Wedge::new("w").stage(stage("a").after("a")), c),
        WedgeError::Cycle { .. }
    ));
    // A thousand cubed is not a wedge anyone meant.
    let huge = Wedge::new("w")
        .count("a", 0, 1000)
        .count("b", 0, 1000)
        .count("c", 0, 1000);
    match check(huge, c) {
        WedgeError::TooManyVariants { count, limit } => {
            assert_eq!((count, limit), (1_000_000_000, 10_000));
        }
        other => panic!("{other}"),
    }
    // Unless it says so.
    let wedge = Wedge::new("w")
        .count("a", 0, 20)
        .count("b", 0, 20)
        .limit(100);
    assert!(matches!(
        check(wedge.clone(), c),
        WedgeError::TooManyVariants { .. }
    ));
    assert_eq!(wedge.limit(400).variant_count().unwrap(), 400);
}

#[test]
fn the_pack_does_not_depend_on_the_order_things_were_said_in() {
    let build = |flip: bool| {
        let log = Log::default();
        let mut cooker = cooker(&log);
        let sim = WedgeStage::new("sim", "sim", b"tank".to_vec()).takes("viscosity");
        let frame = WedgeStage::new("frame", "render", Vec::new())
            .takes("samples")
            .after("sim");
        let wedge = if flip {
            Wedge::new("pour")
                .axis("samples", ["64", "16"])
                .axis("viscosity", ["10", "0.1"])
                .stage(frame)
                .stage(sim)
        } else {
            Wedge::new("pour")
                .axis("viscosity", ["0.1", "10"])
                .axis("samples", ["16", "64"])
                .stage(sim)
                .stage(frame)
        };
        wedge.declare(&mut cooker).unwrap();
        cooker.cook(&mut CookCache::new()).unwrap().pack
    };
    assert_eq!(build(false), build(true));
}
