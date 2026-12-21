//! The OpenVDB reader against OpenVDB itself: every fixture in
//! `tests/vdb_fixtures` was written by OpenVDB 13 (`generate.py` there) along
//! with a hash of each grid's dense values as OpenVDB reads it back. The reader must
//! agree voxel for voxel, on the active bounds, and on where each voxel is in
//! the world.

use threers::loaders::json::{self, Value};
use threers::loaders::vdb::VdbFile;
use threers::math::Vector3;

fn fixture(name: &str) -> (VdbFile, Value) {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/vdb_fixtures/");
    let bytes = std::fs::read(format!("{dir}{name}.vdb")).unwrap();
    let truth =
        json::parse(&std::fs::read_to_string(format!("{dir}{name}.json")).unwrap()).unwrap();
    (
        VdbFile::parse(&bytes).unwrap_or_else(|e| panic!("{name}: {e}")),
        truth,
    )
}

fn ints(v: &Value) -> [i32; 3] {
    let a = v.as_array().unwrap();
    std::array::from_fn(|i| a[i].as_number().unwrap() as i32)
}

fn vec3(v: &Value) -> Vector3 {
    let a = v.as_array().unwrap();
    Vector3::new(
        a[0].as_f32().unwrap(),
        a[1].as_f32().unwrap(),
        a[2].as_f32().unwrap(),
    )
}

fn check(name: &str) {
    let (file, truth) = fixture(name);
    let want = truth.as_object().unwrap();
    assert_eq!(
        file.grids.len(),
        want.len(),
        "{name}: grids {:?}",
        file.grids.iter().map(|g| &g.name).collect::<Vec<_>>()
    );
    for (grid_name, t) in want {
        let g = file
            .grid(grid_name)
            .unwrap_or_else(|| panic!("{name}: no grid {grid_name}"));
        let (lo, hi) = g.active_bounds().unwrap();
        assert_eq!(
            (lo, hi),
            (ints(t.get("min").unwrap()), ints(t.get("max").unwrap())),
            "{name}/{grid_name}: active bounds"
        );
        assert_eq!(g.background, t.get("background").unwrap().as_f32().unwrap());
        let active: u64 = g
            .leaves
            .iter()
            .map(|l| l.active.iter().map(|w| w.count_ones() as u64).sum::<u64>())
            .sum::<u64>()
            + g.tiles
                .iter()
                .filter(|t| t.active)
                .map(|t| 1u64 << (3 * t.log2))
                .sum::<u64>();
        assert_eq!(
            active,
            t.get("active").unwrap().as_u64().unwrap(),
            "{name}/{grid_name}: active voxel count"
        );

        // The dense values, hashed as `generate.py` hashes OpenVDB's: FNV-1a
        // over their f32 bits, x fastest.
        let dense = g.dense(lo, hi).unwrap();
        assert_eq!(
            dense.values.len() as u64,
            t.get("count").unwrap().as_u64().unwrap()
        );
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        for v in &dense.values {
            for b in v.to_le_bytes() {
                h = (h ^ b as u64).wrapping_mul(0x100_0000_01b3);
            }
        }
        let want = t.get("values_fnv1a").and_then(Value::as_str).unwrap();
        assert_eq!(
            format!("{h:016x}"),
            want,
            "{name}/{grid_name}: values differ from OpenVDB's"
        );
        let values = &dense.values;
        // Index to world: the origin and the three unit steps.
        let o = vec3(t.get("origin").unwrap());
        let m = &g.index_to_world;
        assert!(
            (Vector3::ZERO.apply_matrix4(m) - o).length() < 1e-5,
            "{name}/{grid_name}: origin"
        );
        for (k, axis) in t
            .get("axes")
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
        {
            let mut e = [0.0f32; 3];
            e[k] = 1.0;
            let step = Vector3::new(e[0], e[1], e[2]).apply_matrix4(m) - o;
            assert!(
                (step - vec3(axis)).length() < 1e-6,
                "{name}/{grid_name}: axis {k}: {step:?} vs {:?}",
                vec3(axis)
            );
        }
        eprintln!(
            "{name}/{grid_name}: {} values, {active} active, {} leaves, {} tiles: exact",
            values.len(),
            g.leaves.len(),
            g.tiles.len()
        );
    }
}

#[test]
fn blosc_float_grid() {
    check("smoke");
}

#[test]
fn half_float_grid() {
    check("smoke_half");
}

#[test]
fn several_grids_on_a_rotated_transform() {
    check("fire");
}

/// A dense grid over the active bounds, placed by `unit_cube_transform`,
/// puts each sample where OpenVDB says that voxel is.
#[test]
fn unit_cube_lands_on_voxel_centres() {
    let (file, _) = fixture("fire");
    let g = file.grid("density").unwrap();
    let (grid, t) = g.to_voxel_grid().unwrap();
    let (lo, _) = g.active_bounds().unwrap();
    for (i, j, k) in [(0, 0, 0), (3, 5, 7), (12, 12, 12)] {
        let unit = Vector3::new(
            (i as f32 + 0.5) / grid.dims[0] as f32,
            (j as f32 + 0.5) / grid.dims[1] as f32,
            (k as f32 + 0.5) / grid.dims[2] as f32,
        );
        let world = unit.apply_matrix4(&t);
        let index = Vector3::new((lo[0] + i) as f32, (lo[1] + j) as f32, (lo[2] + k) as f32);
        assert!((world - index.apply_matrix4(&g.index_to_world)).length() < 1e-5);
    }
}

/// A Blender (Mantaflow) smoke cache: zlib, half floats, five grids, one of
/// them vectors — which is skipped and said to be.
#[test]
fn blender_smoke_cache() {
    check("blender_smoke");
    let (file, _) = fixture("blender_smoke");
    assert!(
        file.skipped.iter().any(|s| s.starts_with("velocity")),
        "{:?}",
        file.skipped
    );
    // And it makes a volume: density, with the flame as emission.
    let v = file.volume(10.0).unwrap();
    assert!(v.emission.is_some() && v.density.max() > 0.0);
}

/// Corrupt files are errors, never panics or runaway allocations (in wasm
/// either aborts the page): every fixture with bytes flipped, runs zeroed
/// and the end cut off, parsed and, where that succeeds, made into a volume.
#[test]
fn corrupt_files_do_not_panic() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/vdb_fixtures/");
    let mut state = 0x2545_f491_4f6c_dd1du64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let (mut parsed, mut failed) = (0, 0);
    for name in ["smoke", "smoke_half", "fire", "blender_smoke"] {
        let clean = std::fs::read(format!("{dir}{name}.vdb")).unwrap();
        for round in 0..400 {
            let mut b = clean.clone();
            match round % 4 {
                0 => {
                    for _ in 0..1 + next() % 8 {
                        let i = (next() as usize) % b.len();
                        b[i] ^= 1 << (next() % 8);
                    }
                }
                1 => {
                    let i = (next() as usize) % b.len();
                    let n = (next() as usize % 64).min(b.len() - i);
                    b[i..i + n].fill(0xff);
                }
                2 => b.truncate((next() as usize) % b.len()),
                _ => {
                    let i = (next() as usize) % (b.len() - 4);
                    b[i..i + 4].copy_from_slice(&(next() as u32).to_le_bytes());
                }
            }
            match VdbFile::parse(&b) {
                Ok(f) => {
                    parsed += 1;
                    let _ = f.volume(1.0);
                }
                Err(_) => failed += 1,
            }
        }
    }
    eprintln!("corrupted: {parsed} still parsed, {failed} refused");
}
