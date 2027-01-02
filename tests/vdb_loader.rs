//! The OpenVDB reader against OpenVDB itself: every fixture in
//! `tests/vdb_fixtures` was written by OpenVDB 13 (`generate.py` there) along
//! with a hash of each grid's dense values as OpenVDB reads it back. The reader must
//! agree voxel for voxel, on the active bounds, and on where each voxel is in
//! the world.

use threers::loaders::json::{self, Value};
use threers::loaders::vdb::{VdbFile, VdbGrid, VdbGridOf, VdbTile, VdbValue, VdbVectorGrid};
use threers::math::Matrix4;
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

/// One grid against what OpenVDB says of it: the active bounds and count,
/// the background, every dense value (hashed) and where voxels are.
fn check_grid<T: VdbValue>(g: &VdbGridOf<T>, t: &Value, label: &str) {
    let (lo, hi) = g.active_bounds().unwrap();
    assert_eq!(
        (lo, hi),
        (ints(t.get("min").unwrap()), ints(t.get("max").unwrap())),
        "{label}: active bounds"
    );
    let background = t.get("background").unwrap();
    let want: Vec<f32> = match background.as_array() {
        Some(a) => a.iter().map(|v| v.as_f32().unwrap()).collect(),
        None => vec![background.as_f32().unwrap()],
    };
    let have: Vec<f32> = (0..T::COMPONENTS).map(|c| g.background.get(c)).collect();
    assert_eq!(have, want, "{label}: background");
    assert_eq!(
        g.active_voxels(),
        t.get("active").unwrap().as_u64().unwrap(),
        "{label}: active voxel count"
    );
    if let Some(class) = t.get("class").and_then(Value::as_str) {
        let have = if g.class.is_empty() {
            "unknown"
        } else {
            &g.class
        };
        assert_eq!(have, class, "{label}: class");
    }
    if let Some(ty) = t.get("vector_type").and_then(Value::as_str) {
        assert_eq!(
            g.metadata("vector_type").unwrap_or("invariant"),
            ty,
            "{label}: vector type"
        );
    }

    // The dense values, hashed as `generate.py` hashes OpenVDB's: FNV-1a
    // over their f32 bits, x fastest.
    let (_, values) = g.dense_values(lo, hi).unwrap();
    assert_eq!(
        values.len() as u64,
        t.get("count").unwrap().as_u64().unwrap()
    );
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for v in &values {
        for c in 0..T::COMPONENTS {
            for b in v.get(c).to_le_bytes() {
                h = (h ^ b as u64).wrapping_mul(0x100_0000_01b3);
            }
        }
    }
    let want = t.get("values_fnv1a").and_then(Value::as_str).unwrap();
    assert_eq!(
        format!("{h:016x}"),
        want,
        "{label}: values differ from OpenVDB's"
    );
    // Index to world: the origin and the three unit steps.
    let o = vec3(t.get("origin").unwrap());
    let m = &g.index_to_world;
    assert!(
        (Vector3::ZERO.apply_matrix4(m) - o).length() < 1e-5,
        "{label}: origin"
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
            "{label}: axis {k}: {step:?} vs {:?}",
            vec3(axis)
        );
    }
    eprintln!(
        "{label}: {} values, {} active, {} leaves, {} tiles: exact",
        values.len(),
        g.active_voxels(),
        g.leaves.len(),
        g.tiles.len()
    );
}

/// A file against OpenVDB's account of it, grid for grid.
fn check_file(file: &VdbFile, truth: &Value, name: &str) {
    let want = truth.as_object().unwrap();
    assert_eq!(
        file.grids.len() + file.vector_grids.len(),
        want.len(),
        "{name}: grids {:?} and {:?}",
        file.grids.iter().map(|g| &g.name).collect::<Vec<_>>(),
        file.vector_grids
            .iter()
            .map(|g| &g.name)
            .collect::<Vec<_>>()
    );
    for (grid_name, t) in want {
        let label = format!("{name}/{grid_name}");
        if t.get("background").unwrap().as_array().is_some() {
            let g = file
                .vector_grid(grid_name)
                .unwrap_or_else(|| panic!("{name}: no vector grid {grid_name}"));
            check_grid(g, t, &label);
        } else {
            let g = file
                .grid(grid_name)
                .unwrap_or_else(|| panic!("{name}: no grid {grid_name}"));
            check_grid(g, t, &label);
        }
    }
}

fn check(name: &str) {
    let (file, truth) = fixture(name);
    check_file(&file, &truth, name);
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
/// them vectors.
#[test]
fn blender_smoke_cache() {
    check("blender_smoke");
    let (file, _) = fixture("blender_smoke");
    assert!(file.skipped.is_empty(), "{:?}", file.skipped);
    assert!(file.vector_grid("velocity").is_some());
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

/// Written and read again, a file is what it was.
#[test]
fn written_files_read_back_the_same() {
    for name in ["smoke", "smoke_half", "fire", "blender_smoke"] {
        let (file, truth) = fixture(name);
        let bytes = file.write().unwrap();
        let back = VdbFile::parse(&bytes).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(back, file, "{name}");
        check_file(&back, &truth, name);
        // The same grids give the same bytes.
        assert_eq!(back.write().unwrap(), bytes);
    }
    // Two grids of one name keep it.
    let (mut file, _) = fixture("smoke");
    file.grids.push(file.grids[0].clone());
    let back = VdbFile::parse(&file.write().unwrap()).unwrap();
    assert_eq!(back, file);
}

fn leaf(origin: [i32; 3], f: impl Fn(usize) -> (f32, bool)) -> threers::loaders::vdb::VdbLeaf {
    let mut values = Box::new([0.0f32; 512]);
    let mut active = [0u64; 8];
    for n in 0..512 {
        let (v, on) = f(n);
        values[n] = v;
        if on {
            active[n >> 6] |= 1 << (n & 63);
        }
    }
    threers::loaders::vdb::VdbLeaf {
        origin,
        values,
        active,
    }
}

/// Grids made here, over everything the writer has a case for.
fn made() -> VdbFile {
    // A level set: a background of 3 outside and −3 inside, and leaves whose
    // inactive voxels are each of the ways the format has of saying them.
    let corners = |n: usize| n == 0 || n == 511;
    let wave = |n: usize| (n as f32 * 0.37).sin();
    let mut sdf = VdbGrid::new(
        "surface",
        Matrix4::scale(Vector3::new(0.25, 0.25, 0.25)),
        3.0,
    )
    .with_class("level set");
    sdf.leaves = vec![
        // all active
        leaf([0, 0, 0], |n| (wave(n), true)),
        // inactive: the background only
        leaf([8, 0, 0], |n| {
            if corners(n) {
                (wave(n), true)
            } else {
                (3.0, false)
            }
        }),
        // its negative only
        leaf([-8, 0, 0], |n| {
            if corners(n) {
                (wave(n), true)
            } else {
                (-3.0, false)
            }
        }),
        // both
        leaf([0, 8, 0], |n| match n {
            n if corners(n) => (wave(n), true),
            n if n < 200 => (-3.0, false),
            _ => (3.0, false),
        }),
        // one other value
        leaf([0, -8, 0], |n| {
            if corners(n) {
                (wave(n), true)
            } else {
                (0.5, false)
            }
        }),
        // the background and another
        leaf([0, 0, 8], |n| match n {
            n if corners(n) => (wave(n), true),
            n if n % 3 == 0 => (0.5, false),
            _ => (3.0, false),
        }),
        // two others
        leaf([0, 0, -8], |n| match n {
            n if corners(n) => (wave(n), true),
            n if n % 5 == 0 => (0.5, false),
            _ => (-1.5, false),
        }),
        // many
        leaf([8, 8, 8], |n| (wave(n), n % 2 == 0)),
    ];

    // Fog with tiles of each size, on a transform that is not square, and a
    // leaf inside the largest tile: the rest of that tile stays.
    let mut fog = VdbGrid::new(
        "density",
        Matrix4::translation(Vector3::new(1.0, -2.0, 0.5))
            .multiply(&Matrix4::scale(Vector3::new(0.1, 0.2, 0.3))),
        0.0,
    )
    .with_class("fog volume")
    .with_metadata("note", "made by threers");
    let tile = |origin, log2, value, active| VdbTile {
        origin,
        log2,
        value,
        active,
    };
    fog.tiles = vec![
        tile([128, 0, 0], 7, 0.75, true),
        tile([0, 0, 0], 3, 0.25, true),
        tile([16, 8, 24], 3, 0.5, false),
        tile([-128, -128, -128], 7, 0.125, false),
        tile([-4096, 0, 0], 12, 0.0, false),
    ];
    fog.leaves = vec![
        leaf([136, 16, 64], |n| (wave(n).abs(), n % 7 != 0)),
        leaf([8, 0, 0], |n| (wave(n).abs() + 0.1, true)),
        leaf([-8, -8, -8], |n| (wave(n).abs() + 0.1, n > 300)),
    ];

    // From a block of values, starting below zero.
    let dims = [21u32, 9, 14];
    let values: Vec<f32> = (0..dims.iter().product::<u32>())
        .map(|i| {
            let v = (i as f32 * 0.11).sin();
            if v > 0.2 {
                300.0 + 900.0 * v
            } else {
                300.0
            }
        })
        .collect();
    // Turned about Y, scaled and moved.
    let (sin, cos) = 0.5f32.sin_cos();
    let mut rotate = Matrix4::identity();
    rotate.elements[0] = 0.05 * cos;
    rotate.elements[2] = -0.05 * sin;
    rotate.elements[5] = 0.07;
    rotate.elements[8] = 0.05 * sin;
    rotate.elements[10] = 0.05 * cos;
    rotate.elements[12] = 1.0;
    rotate.elements[13] = -2.0;
    let heat = VdbGrid::from_dense("temperature", dims, &values, [-13, -5, 2], rotate, 300.0);

    // Vectors.
    let vectors: Vec<[f32; 3]> = (0..dims.iter().product::<u32>())
        .map(|i| {
            let a = i as f32 * 0.07;
            if a.sin() > 0.0 {
                [a.cos(), a.sin(), (a * 3.0).cos()]
            } else {
                [0.0; 3]
            }
        })
        .collect();
    let mut vel = VdbVectorGrid::from_dense("vel", dims, &vectors, [-3, 0, -30], rotate, [0.0; 3])
        .with_class("staggered")
        .with_metadata("vector_type", "contravariant relative");
    vel.tiles.push(threers::loaders::vdb::VdbTileOf {
        origin: [64, 64, 64],
        log2: 3,
        value: [1.0, -2.0, 3.0],
        active: true,
    });
    // A geometry-nodes signed distance: a ball, its band and its inside.
    use threers::geometry_nodes::Volume;
    let mut ball = Volume::new_sdf(Vector3::new(-1.0, 0.0, 0.5), 0.1, 0.3).unwrap();
    for k in -16..16 {
        for j in -16..16 {
            for i in -16..16 {
                let d = (ball.centre(i, j, k) - Vector3::new(-1.0, 0.0, 0.5)).length() - 1.0;
                if d < 0.3 {
                    ball.set(i, j, k, d.max(-0.3));
                }
            }
        }
    }
    let ball = VdbGrid::from_node_volume("ball", &ball);
    VdbFile {
        grids: vec![sdf, fog, heat, ball],
        vector_grids: vec![vel],
        skipped: Vec::new(),
    }
}

/// Every value of `a` over its active bounds is `b`'s there.
fn same_values<T: VdbValue>(a: &VdbGridOf<T>, b: &VdbGridOf<T>) {
    let (lo, hi) = b.active_bounds().unwrap();
    assert_eq!(a.dense_values(lo, hi), b.dense_values(lo, hi), "{}", a.name);
    assert_eq!((a.background, &a.class), (b.background, &b.class));
}

/// The grids made here come back from a file with every value.
#[test]
fn made_grids_read_back() {
    let file = made();
    let back = VdbFile::parse(&file.write().unwrap()).unwrap();
    for (a, b) in file.grids.iter().zip(&back.grids) {
        same_values(a, b);
    }
    for (a, b) in file.vector_grids.iter().zip(&back.vector_grids) {
        same_values(a, b);
        assert_eq!(b.metadata("vector_type"), Some("contravariant relative"));
    }
    assert_eq!(
        back.grid("density").unwrap().metadata("note"),
        Some("made by threers")
    );
    // The leaf inside the 128-voxel tile left the tile around it.
    let fog = back.grid("density").unwrap();
    let at = |p: [i32; 3]| fog.dense_values(p, p).unwrap().1[0];
    assert_eq!(at([255, 127, 127]), 0.75);
    assert_eq!(at([136, 16, 64]), 0.0); // the leaf's first voxel, inactive
    assert_eq!(fog.active_voxels(), file.grids[1].active_voxels() - 512);
}

/// A tile the tree has no place for is refused.
#[test]
fn odd_tiles_are_refused() {
    let mut g = VdbGrid::new("g", Matrix4::identity(), 0.0);
    g.tiles.push(VdbTile {
        origin: [0, 0, 0],
        log2: 4,
        value: 1.0,
        active: true,
    });
    let file = VdbFile {
        grids: vec![g.clone()],
        ..VdbFile::default()
    };
    assert!(file.write().is_err());
    g.tiles[0] = VdbTile {
        origin: [4, 0, 0],
        log2: 3,
        value: 1.0,
        active: true,
    };
    let file = VdbFile {
        grids: vec![g],
        ..VdbFile::default()
    };
    assert!(file.write().is_err());
}

/// A volume to a file and back is the volume.
#[test]
fn volumes_go_to_files_and_back() {
    use threers::grid_volume::{GridVolume, VoxelGrid};
    let density = VoxelGrid::from_fn([12, 9, 17], |p| {
        let d = (p - Vector3::new(0.5, 0.5, 0.5)).length();
        (1.0 - d * 2.5).max(0.0)
    });
    let heat = VoxelGrid::from_fn([6, 5, 8], |p| 300.0 + 1500.0 * p.y);
    let volume = GridVolume::new(
        density.clone(),
        Vector3::new(-1.0, 0.0, 2.0),
        Vector3::new(2.0, 1.5, 6.0),
        5.0,
    )
    .with_temperature(heat.clone(), 1.0);
    let bytes = VdbFile::from_volume(&volume).write().unwrap();
    let back = VdbFile::parse(&bytes).unwrap().volume(5.0).unwrap();
    // The file holds what was not zero: each of the volume's samples is the
    // one at the same place in the world in what came back, or is zero and
    // outside it.
    let to_back = back.transform.invert().multiply(&volume.transform);
    let (n, m) = (density.dims, back.density.dims);
    let mut compared = 0;
    for k in 0..n[2] {
        for j in 0..n[1] {
            for i in 0..n[0] {
                let a = density.at(i as i32, j as i32, k as i32);
                let unit = Vector3::new(
                    (i as f32 + 0.5) / n[0] as f32,
                    (j as f32 + 0.5) / n[1] as f32,
                    (k as f32 + 0.5) / n[2] as f32,
                );
                let p = unit.apply_matrix4(&to_back);
                let q = [
                    p.x * m[0] as f32 - 0.5,
                    p.y * m[1] as f32 - 0.5,
                    p.z * m[2] as f32 - 0.5,
                ];
                let at = q.map(|c| c.round() as i32);
                let inside = (0..3).all(|c| at[c] >= 0 && at[c] < m[c] as i32);
                if !inside {
                    assert_eq!(a, 0.0, "density outside what the file kept");
                    continue;
                }
                assert!(
                    (0..3).all(|c| (q[c] - at[c] as f32).abs() < 1e-3),
                    "off the samples: {q:?}"
                );
                assert_eq!(a, back.density.at(at[0], at[1], at[2]));
                compared += u32::from(a > 0.0);
            }
        }
    }
    assert!(compared > 100 && m != n, "{compared} compared, {m:?}");
    assert!(back.temperature.is_some());
}

/// Blender's Python, whose `openvdb` module is OpenVDB 13.
const BLENDER_PYTHON: &str =
    "/Applications/Blender.app/Contents/Resources/5.1/python/bin/python3.13";

/// What OpenVDB says of `bytes`, by `generate.py dump`; `None` without
/// Blender's Python to run it.
fn openvdb_truth(bytes: &[u8], name: &str) -> Option<Value> {
    if !std::path::Path::new(BLENDER_PYTHON).exists() {
        return None;
    }
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    let (vdb, out) = (
        dir.join(format!("{name}.vdb")),
        dir.join(format!("{name}.json")),
    );
    std::fs::write(&vdb, bytes).unwrap();
    let script = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/vdb_fixtures/generate.py"
    );
    let run = std::process::Command::new(BLENDER_PYTHON)
        .arg("-I")
        .arg(script)
        .arg("dump")
        .arg(&vdb)
        .arg(&out)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "OpenVDB could not read {name}: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    Some(json::parse(&std::fs::read_to_string(&out).unwrap()).unwrap())
}

/// OpenVDB reads what is written here as this reader does: the fixtures
/// written again, and the made grids. Needs Blender installed; says so and
/// passes without it.
#[test]
fn openvdb_reads_what_is_written() {
    for name in ["smoke", "smoke_half", "fire", "blender_smoke"] {
        let (file, truth) = fixture(name);
        let Some(theirs) = openvdb_truth(&file.write().unwrap(), name) else {
            eprintln!("skipped: no OpenVDB at {BLENDER_PYTHON}");
            return;
        };
        // What OpenVDB makes of the copy is what it made of the original.
        check_file(&file, &theirs, name);
        check_file(&file, &truth, name);
    }
    let bytes = made().write().unwrap();
    let theirs = openvdb_truth(&bytes, "made").unwrap();
    check_file(&VdbFile::parse(&bytes).unwrap(), &theirs, "made");
    // Two grids of one name: OpenVDB takes the file.
    let (mut twice, truth) = fixture("smoke");
    twice.grids.push(twice.grids[0].clone());
    let theirs = openvdb_truth(&twice.write().unwrap(), "twice").unwrap();
    check_grid(
        &twice.grids[1],
        theirs.get("density").unwrap(),
        "twice/density",
    );
    check_grid(
        &twice.grids[1],
        truth.get("density").unwrap(),
        "twice/density",
    );
}

/// A geometry-nodes volume goes to a grid and comes back.
#[test]
fn node_volumes_go_to_grids_and_back() {
    use threers::geometry_nodes::{GridKind, Volume};
    let file = made();
    let ball = file.grid("ball").unwrap();
    assert_eq!(ball.class, "level set");
    // Only the band is active; the inside is kept, inactive.
    let inside = ball
        .leaves
        .iter()
        .flat_map(|l| l.values.iter())
        .filter(|v| **v == -0.3)
        .count();
    assert!(inside > 1000 && ball.active_voxels() > 1000);
    let back = VdbFile::parse(&file.write().unwrap()).unwrap();
    let volume = back.grid("ball").unwrap().to_node_volume().unwrap();
    assert_eq!(volume.kind, GridKind::Sdf);
    assert!((volume.voxel_size - 0.1).abs() < 1e-6 && volume.background == 0.3);
    assert!((volume.origin - Vector3::new(-1.0, 0.0, 0.5)).length() < 1e-5);
    for (i, j, k) in [
        (0, 0, 0),
        (9, 0, 0),
        (10, 0, 0),
        (12, 0, 0),
        (-3, 7, -6),
        (40, 0, 0),
    ] {
        let d = (volume.centre(i, j, k) - Vector3::new(-1.0, 0.0, 0.5)).length() - 1.0;
        let want = d.clamp(-0.3, 0.3);
        assert!((volume.at(i, j, k) - want).abs() < 1e-5, "{i} {j} {k}");
    }
    // A density keeps what is not zero.
    let fog = Volume::from_fn(
        Vector3::new(-1.0, -1.0, -1.0),
        Vector3::new(1.0, 1.0, 1.0),
        0.125,
        |p| (1.0 - p.length()).max(0.0),
    )
    .unwrap();
    let grid = VdbGrid::from_node_volume("fog", &fog);
    assert_eq!(grid.active_voxels(), fog.active_count() as u64);
    let again = grid.to_node_volume().unwrap();
    assert_eq!(again.active_count(), fog.active_count());
    for (p, v) in fog.active() {
        assert_eq!(again.at(p[0], p[1], p[2]), v);
    }
    // A turned grid has no volume to be.
    assert!(file.grid("temperature").unwrap().to_node_volume().is_err());
}
