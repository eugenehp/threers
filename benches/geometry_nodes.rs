//! What evaluating geometry-node fields costs.
//!
//! `cargo bench --bench geometry_nodes` (add `--features parallel` to let
//! fields spread over threads). Each case runs a few times and prints the
//! median and range of wall time and of CPU time: the CPU time of this
//! thread alone, and of the whole process, which counts worker threads too.
//! On a loaded machine wall time drifts with other work while the thread's
//! CPU time does not, so compare single-threaded runs by that column.
//!
//! Each case runs under the reference evaluator (every node each time it is
//! read, every branch of a switch) and the current one in turn, and the last
//! line gives the change in median thread CPU time.
//!
//! The cases are the places a field evaluator wins or loses time:
//!
//! - **shared** — one noise feeding a selection and an offset three times
//!   over, on a million points: work done once or four times.
//! - **switch** — a per-point Switch between a Voronoi and a noise offset:
//!   every point needs only one of them.
//! - **constant switch** — the same Switch with a fixed condition.
//! - **chain** — five Set Positions and a Store Named Attribute in a row
//!   on a million points: what passing geometry from node to node costs.
//! - **scatter** — distribute, instance and realise: little field work, a
//!   guard that the rest does not get slower.
//! - **tiny** — twenty thousand evaluations on sixteen points, as zones and
//!   per-instance work do: the evaluator's fixed cost per call.

use std::hint::black_box;
use std::time::Instant;

use threers::geometry_nodes::eval::set_reference;
use threers::geometry_nodes::field::PointContext;
use threers::geometry_nodes::{Field, NodeTree, PointCloud};

#[repr(C)]
struct Timespec {
    sec: i64,
    nsec: i64,
}

unsafe extern "C" {
    fn clock_gettime(clock: i32, t: *mut Timespec) -> i32;
}

#[cfg(target_os = "macos")]
const THREAD: i32 = 16;
#[cfg(target_os = "macos")]
const PROCESS: i32 = 12;
#[cfg(not(target_os = "macos"))]
const THREAD: i32 = 3;
#[cfg(not(target_os = "macos"))]
const PROCESS: i32 = 2;

fn cpu(clock: i32) -> f64 {
    let mut t = Timespec { sec: 0, nsec: 0 };
    unsafe { clock_gettime(clock, &mut t) };
    t.sec as f64 + t.nsec as f64 * 1e-9
}

/// One timing: wall, this thread's CPU and the process's CPU, in ms.
fn time(f: &dyn Fn()) -> [f64; 3] {
    let (w, t, p) = (Instant::now(), cpu(THREAD), cpu(PROCESS));
    f();
    [
        w.elapsed().as_secs_f64() * 1e3,
        (cpu(THREAD) - t) * 1e3,
        (cpu(PROCESS) - p) * 1e3,
    ]
}

/// Runs a case under the reference evaluator and the current one in turn,
/// so both see the same load, and prints both.
fn run(name: &str, runs: usize, f: &dyn Fn()) {
    let mut samples = [Vec::new(), Vec::new()];
    for mode in [true, false] {
        set_reference(mode);
        f();
    }
    for _ in 0..runs {
        for (k, mode) in [true, false].into_iter().enumerate() {
            set_reference(mode);
            samples[k].push(time(f));
        }
    }
    set_reference(false);
    let show = |s: &[[f64; 3]], c: usize| {
        let mut v: Vec<f64> = s.iter().map(|x| x[c]).collect();
        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        format!(
            "{:8.1} [{:7.1} – {:7.1}]",
            v[v.len() / 2],
            v[0],
            v[v.len() - 1]
        )
    };
    let median = |s: &[[f64; 3]]| {
        let mut v: Vec<f64> = s.iter().map(|x| x[1]).collect();
        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        v[v.len() / 2]
    };
    for (k, label) in ["reference", "current"].into_iter().enumerate() {
        println!(
            "{name:16} {label:9} wall {}  thread {}  process {}  ms",
            show(&samples[k], 0),
            show(&samples[k], 1),
            show(&samples[k], 2)
        );
    }
    println!(
        "{name:16} thread CPU {:+.0}%",
        (median(&samples[1]) / median(&samples[0]) - 1.0) * 100.0
    );
}

const GRID: &str = r#"{"id": "grid", "type": "MeshGrid", "inputs": {"Size X": 10, "Size Y": 10, "Vertices X": 1000, "Vertices Y": 1000}}"#;

fn tree(nodes: &str, output: &str) -> NodeTree {
    NodeTree::from_json(&format!(
        r#"{{"nodes": [{GRID}, {nodes}], "output": {{"node": "{output}"}}}}"#
    ))
    .expect("the tree")
}

fn main() {
    // The offset is normal × (0.4 n + 0.2 n²), selected where n > 0.3: one
    // noise read four times.
    let shared = tree(
        r#"
        {"id": "n", "type": "NoiseTexture", "inputs": {"Scale": 3}},
        {"id": "a", "type": "Math", "inputs": {"Operation": "Multiply", "A": {"node": "n"}, "B": 0.4}},
        {"id": "sq", "type": "Math", "inputs": {"Operation": "Multiply", "A": {"node": "n"}, "B": {"node": "n"}}},
        {"id": "b", "type": "Math", "inputs": {"Operation": "Multiply", "A": {"node": "sq"}, "B": 0.2}},
        {"id": "h", "type": "Math", "inputs": {"Operation": "Add", "A": {"node": "a"}, "B": {"node": "b"}}},
        {"id": "nrm", "type": "Normal"},
        {"id": "off", "type": "VectorMath", "inputs": {"Operation": "Multiply", "A": {"node": "nrm"}, "B": {"node": "h"}}},
        {"id": "sel", "type": "Compare", "inputs": {"Operation": "Greater Than", "A": {"node": "n"}, "B": 0.3}},
        {"id": "set", "type": "SetPosition", "inputs": {"Geometry": {"node": "grid"}, "Selection": {"node": "sel"}, "Offset": {"node": "off"}}}
        "#,
        "set",
    );
    let switch = |condition: &str| {
        tree(
            &format!(
                r#"
                {condition},
                {{"id": "v", "type": "VoronoiTexture", "inputs": {{"Scale": 4}}}},
                {{"id": "n", "type": "NoiseTexture", "inputs": {{"Scale": 3}}}},
                {{"id": "nrm", "type": "Normal"}},
                {{"id": "ov", "type": "VectorMath", "inputs": {{"Operation": "Multiply", "A": {{"node": "nrm"}}, "B": {{"node": "v"}}}}}},
                {{"id": "on", "type": "VectorMath", "inputs": {{"Operation": "Multiply", "A": {{"node": "nrm"}}, "B": {{"node": "n"}}}}}},
                {{"id": "sw", "type": "Switch", "inputs": {{"Switch": {{"node": "c"}}, "True": {{"node": "ov"}}, "False": {{"node": "on"}}}}}},
                {{"id": "set", "type": "SetPosition", "inputs": {{"Geometry": {{"node": "grid"}}, "Offset": {{"node": "sw"}}}}}}
                "#
            ),
            "set",
        )
    };
    let per_point = switch(
        r#"{"id": "p", "type": "Position"},
           {"id": "x", "type": "SeparateXYZ", "inputs": {"Vector": {"node": "p"}}},
           {"id": "c", "type": "Compare", "inputs": {"Operation": "Greater Than", "A": {"node": "x", "socket": "X"}, "B": 0}}"#,
    );
    let constant = switch(r#"{"id": "c", "type": "Boolean", "inputs": {"Boolean": true}}"#);
    let chain = tree(
        r#"
        {"id": "s1", "type": "SetPosition", "inputs": {"Geometry": {"node": "grid"}, "Offset": [0, 0.01, 0]}},
        {"id": "s2", "type": "SetPosition", "inputs": {"Geometry": {"node": "s1"}, "Offset": [0.01, 0, 0]}},
        {"id": "s3", "type": "SetPosition", "inputs": {"Geometry": {"node": "s2"}, "Offset": [0, 0, 0.01]}},
        {"id": "s4", "type": "SetPosition", "inputs": {"Geometry": {"node": "s3"}, "Offset": [0, 0.01, 0]}},
        {"id": "s5", "type": "SetPosition", "inputs": {"Geometry": {"node": "s4"}, "Offset": [0.01, 0, 0]}},
        {"id": "idx", "type": "Index"},
        {"id": "store", "type": "StoreNamedAttribute", "inputs": {"Geometry": {"node": "s5"}, "Name": "k", "Value": {"node": "idx"}}}
        "#,
        "store",
    );
    let scatter = NodeTree::from_json(
        r#"{"nodes": [
            {"id": "grid", "type": "MeshGrid", "inputs": {"Size X": 20, "Size Y": 20, "Vertices X": 200, "Vertices Y": 200}},
            {"id": "pts", "type": "DistributePointsOnFaces", "inputs": {"Mesh": {"node": "grid"}, "Density": 200, "Seed": 3}},
            {"id": "rot", "type": "RandomValue", "inputs": {"Data Type": "Vector", "Min": 0, "Max": 6.28, "Seed": 1}},
            {"id": "scl", "type": "RandomValue", "inputs": {"Data Type": "Vector", "Min": 0.5, "Max": 1.5, "Seed": 2}},
            {"id": "cube", "type": "MeshCube", "inputs": {"Size": [0.05, 0.05, 0.05]}},
            {"id": "inst", "type": "InstanceOnPoints", "inputs": {"Points": {"node": "pts"}, "Instance": {"node": "cube"}, "Rotation": {"node": "rot"}, "Scale": {"node": "scl"}}},
            {"id": "real", "type": "RealizeInstances", "inputs": {"Geometry": {"node": "inst"}}}
        ], "output": {"node": "real"}}"#,
    )
    .expect("the scatter tree");
    let cloud = PointCloud {
        positions: (0..16)
            .map(|i| threers::math::Vector3::new(i as f32, 0.0, 0.0))
            .collect(),
        ..Default::default()
    };
    let noise = Field::noise(Field::Position, 2.0);
    let tiny = Field::Position
        .add(Field::random_vector(-0.1, 0.1, 4))
        .mul(noise.clone().add(noise));

    let runs = std::env::var("RUNS")
        .ok()
        .and_then(|r| r.parse().ok())
        .unwrap_or(5);
    let filter = std::env::args()
        .skip(1)
        .find(|a| !a.starts_with('-'))
        .unwrap_or_default();
    type Case<'a> = (&'a str, Box<dyn Fn() + 'a>);
    let cases: [Case; 6] = [
        (
            "shared",
            Box::new(|| drop(black_box(shared.evaluate().unwrap()))),
        ),
        (
            "switch",
            Box::new(|| drop(black_box(per_point.evaluate().unwrap()))),
        ),
        (
            "constant switch",
            Box::new(|| drop(black_box(constant.evaluate().unwrap()))),
        ),
        (
            "chain",
            Box::new(|| drop(black_box(chain.evaluate().unwrap()))),
        ),
        (
            "scatter",
            Box::new(|| drop(black_box(scatter.evaluate().unwrap()))),
        ),
        (
            "tiny",
            Box::new(|| {
                for _ in 0..20_000 {
                    black_box(tiny.evaluate(&PointContext(&cloud)));
                }
            }),
        ),
    ];
    for (name, f) in cases.iter() {
        if name.contains(filter.as_str()) {
            run(name, runs, f);
        }
    }
    // What each case made, bit for bit: a faster evaluator must make the
    // same geometry.
    if std::env::var("CHECKSUM").is_ok() {
        let fnv = |bits: &mut dyn Iterator<Item = u32>| {
            bits.fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
                (h ^ b as u64).wrapping_mul(0x100_0000_01b3)
            })
        };
        for (name, t) in [
            ("shared", &shared),
            ("switch", &per_point),
            ("constant switch", &constant),
            ("chain", &chain),
            ("scatter", &scatter),
        ] {
            set_reference(true);
            let a = t.evaluate().unwrap();
            set_reference(false);
            let g = t.evaluate().unwrap();
            assert_eq!(
                a, g,
                "{name}: the current evaluator differs from the reference"
            );
            let m = g.mesh.expect("a mesh");
            println!(
                "checksum {name:16} {:016x}",
                fnv(&mut m.positions.iter().flat_map(|p| [
                    p.x.to_bits(),
                    p.y.to_bits(),
                    p.z.to_bits()
                ]))
            );
        }
        let v = tiny.evaluate(&PointContext(&cloud));
        println!(
            "checksum {:16} {:016x}",
            "tiny",
            fnv(&mut v.iter().map(|x| x.as_vector()).flat_map(|p| [
                p.x.to_bits(),
                p.y.to_bits(),
                p.z.to_bits()
            ]))
        );
    }
}
