//! Geometry node trees with awkward inputs: every node in the editor's
//! catalogue, fed odd values, must give geometry or an error — never panic.
//!
//! A panic in wasm aborts the page, and a tree can come from a file or a
//! user typing into the editor, so a bad value has to be an `Err`. Each node
//! gets mixed geometry (a mesh, curves and points) on its geometry inputs and
//! values drawn from zero, negatives, fractions, NaN and infinity on the
//! rest; `huge_inputs_are_refused` then gives each input alone a size no
//! machine has the memory for, which must be refused before anything is
//! allocated.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::time::{Duration, Instant};

use threers::geometry_nodes::{Input, NodeTree, Value};
use threers::loaders::json;
use threers::math::Vector3;

/// An allocator that refuses what this machine should not be asked for:
/// one block over 1 GiB, or over 4 GiB live. A node that tries fails here —
/// "memory allocation failed", the trace naming it — rather than pressing
/// every other process on the machine out of memory first.
struct Capped;

static LIVE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

unsafe impl std::alloc::GlobalAlloc for Capped {
    unsafe fn alloc(&self, layout: std::alloc::Layout) -> *mut u8 {
        use std::sync::atomic::Ordering;
        let live = LIVE.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
        if layout.size() > 1 << 30 || live > 4 << 30 {
            LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
            return std::ptr::null_mut();
        }
        unsafe { std::alloc::System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: std::alloc::Layout) {
        LIVE.fetch_sub(layout.size(), std::sync::atomic::Ordering::Relaxed);
        unsafe { std::alloc::System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Capped = Capped;

struct Entry {
    kind: String,
    values: Vec<String>,
    geometry: Vec<String>,
}

fn catalogue() -> Vec<Entry> {
    let src = include_str!("../src/geometry_nodes/catalog.json");
    let all = json::parse(src).expect("the catalogue");
    all.as_array()
        .expect("a list")
        .iter()
        .map(|n| {
            let names = |kind: &str| -> Vec<String> {
                n.get("inputs")
                    .and_then(|i| i.as_array())
                    .into_iter()
                    .flatten()
                    .filter(|i| i.get("kind").and_then(|k| k.as_str()) == Some(kind))
                    .filter_map(|i| i.get("name").and_then(|s| s.as_str()).map(str::to_string))
                    .collect()
            };
            Entry {
                kind: n
                    .get("type")
                    .and_then(|t| t.as_str())
                    .expect("a type")
                    .to_string(),
                values: names("value"),
                geometry: names("geometry"),
            }
        })
        .collect()
}

/// A small deterministic generator (xorshift).
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

const AWKWARD: [f32; 12] = [
    0.0,
    1.0,
    -1.0,
    2.0,
    0.5,
    -0.5,
    7.0,
    64.0,
    1e-6,
    f32::NAN,
    f32::INFINITY,
    f32::NEG_INFINITY,
];

fn awkward(rng: &mut Rng) -> Input {
    let x = AWKWARD[rng.below(AWKWARD.len())];
    match rng.below(6) {
        0 => Input::Value(Value::Vector(Vector3::new(
            x,
            AWKWARD[rng.below(AWKWARD.len())],
            x,
        ))),
        1 => Input::Value(Value::Int(x as i32)),
        2 => Input::Value(Value::Bool(x > 0.5)),
        3 => Input::Name(
            [
                "", "Nope", "Face", "Point", "Edge", "Instance", "Curve", "Add",
            ][rng.below(8)]
            .into(),
        ),
        _ => Input::Value(Value::Float(x)),
    }
}

/// A tree whose node `n` is `kind`, its geometry inputs a joined mesh,
/// curve circle and point cloud, its other inputs `values`.
fn tree(kind: &str, geometry: &[String], values: Vec<(String, Input)>) -> NodeTree {
    let mut t = NodeTree::new();
    let grid = t.add(
        "grid",
        "MeshGrid",
        &[
            ("Vertices X", Input::Value(Value::Int(5))),
            ("Vertices Y", Input::Value(Value::Int(4))),
        ],
    );
    let circle = t.add(
        "circle",
        "CurveCircle",
        &[("Resolution", Input::Value(Value::Int(9)))],
    );
    let points = t.add(
        "points",
        "Points",
        &[("Count", Input::Value(Value::Int(6)))],
    );
    let link = |n: &str| Input::Link {
        node: n.to_string(),
        socket: None,
    };
    t.add(
        "src",
        "JoinGeometry",
        &[(
            "Geometry",
            Input::Links(vec![link(&grid), link(&circle), link(&points)]),
        )],
    );
    let mut inputs: Vec<(String, Input)> =
        geometry.iter().map(|g| (g.clone(), link("src"))).collect();
    inputs.extend(values);
    let refs: Vec<(&str, Input)> = inputs
        .iter()
        .map(|(k, v)| (k.as_str(), v.clone()))
        .collect();
    t.add("n", kind, &refs);
    t.set_output("n", None);
    t
}

/// Runs a tree, giving what went wrong: a panic's message, or a run that
/// took far too long.
fn trouble(t: &NodeTree) -> Option<String> {
    // With FUZZ_TRACE set, each tree is printed before it runs: an abort
    // (a failed allocation) cannot be caught, and this names its node.
    if std::env::var_os("FUZZ_TRACE").is_some() {
        eprintln!("{:?}", t.nodes.last().map(|n| (&n.kind, &n.inputs)));
    }
    let start = Instant::now();
    let r = catch_unwind(AssertUnwindSafe(|| t.evaluate()));
    let took = start.elapsed();
    match r {
        Err(p) => Some(format!(
            "panicked: {}",
            p.downcast_ref::<String>()
                .cloned()
                .or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or_default()
        )),
        // Long enough for a 4096² image on a busy machine; a hang runs far
        // past it.
        Ok(_) if took > Duration::from_secs(60) => Some(format!("took {took:.1?}")),
        Ok(_) => None,
    }
}

fn describe(values: &[(String, Input)]) -> String {
    values
        .iter()
        .map(|(k, v)| format!("{k}={v:?}"))
        .collect::<Vec<_>>()
        .join(", ")
}

#[test]
fn awkward_inputs_never_panic() {
    // Panics are reported here, not printed by the hook for each one.
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut found = Vec::new();
    for e in catalogue() {
        for round in 0..12 {
            // The first round leaves every value at its default.
            let mut values: Vec<(String, Input)> = Vec::new();
            for v in e.values.iter().filter(|_| round > 0) {
                if rng.below(3) > 0 {
                    values.push((v.clone(), awkward(&mut rng)));
                }
            }
            let t = tree(&e.kind, &e.geometry, values.clone());
            if let Some(what) = trouble(&t) {
                found.push(format!("{} [{}]: {what}", e.kind, describe(&values)));
                break;
            }
        }
    }
    std::panic::set_hook(hook);
    assert!(
        found.is_empty(),
        "{} nodes failed:\n{}",
        found.len(),
        found.join("\n")
    );
}

/// Each input alone at a size no machine has the memory for. A failed
/// allocation aborts rather than panics, so each case runs in a process of
/// its own — this test binary again, running [`huge_case`] — and an abort is
/// a failure reported with its case, not the end of the run.
#[test]
fn huge_inputs_are_refused() {
    let exe = std::env::current_exe().expect("this test binary");
    let mut cases = Vec::new();
    for e in catalogue() {
        for v in &e.values {
            for big in ["1e7", "1e9", "2147483647"] {
                cases.push(format!("{}|{v}|{big}", e.kind));
            }
        }
    }
    let found = std::sync::Mutex::new(Vec::new());
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| loop {
                let k = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(case) = cases.get(k) else { break };
                let out = std::process::Command::new(&exe)
                    .args([
                        "huge_case",
                        "--exact",
                        "--ignored",
                        "--nocapture",
                        "--test-threads",
                        "1",
                    ])
                    .env("FUZZ_CASE", case)
                    .output()
                    .expect("a child test");
                if !out.status.success() {
                    let err = String::from_utf8_lossy(&out.stderr);
                    let why = err
                        .lines()
                        .find(|l| {
                            l.contains("memory allocation")
                                || l.contains("panicked")
                                || l.contains("took")
                        })
                        .unwrap_or("failed");
                    found.lock().unwrap().push(format!("{case}: {why}"));
                }
            });
        }
    });
    let mut found = found.into_inner().unwrap();
    found.sort();
    assert!(
        found.is_empty(),
        "{} of {} cases failed:\n{}",
        found.len(),
        cases.len(),
        found.join("\n")
    );
}

/// One case of [`huge_inputs_are_refused`], named by `FUZZ_CASE`
/// (`type|input|value`): ignored unless that runs it.
#[test]
#[ignore = "run by huge_inputs_are_refused, one case per process"]
fn huge_case() {
    let Ok(case) = std::env::var("FUZZ_CASE") else {
        return;
    };
    let mut parts = case.splitn(3, '|');
    let (kind, input, big) = (
        parts.next().unwrap(),
        parts.next().unwrap(),
        parts.next().unwrap().parse::<f32>().unwrap(),
    );
    let e = catalogue()
        .into_iter()
        .find(|e| e.kind == kind)
        .expect("a catalogued node");
    let values = vec![(input.to_string(), Input::Value(Value::Float(big)))];
    if let Some(what) = trouble(&tree(&e.kind, &e.geometry, values)) {
        panic!("{what}");
    }
}
