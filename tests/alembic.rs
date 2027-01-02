//! Alembic against Blender, both ways: `tests/alembic_fixtures/animated.abc`
//! was written by Blender (`generate.py` there) and `animated.json` is what
//! Blender reads back from it (`dump.py`), which the reader must agree with
//! at every frame; and what the writer writes is read by Blender and by the
//! reader to the same things.

use threers::loaders::alembic::{
    ops_matrix, Archive, ArchiveWriter, CurveBasis, CurveType, Curves, Node, OutObject, OutShape,
    Points, PolyMesh, Schema, Shape, XformOp,
};
use threers::loaders::json::{self, Value};
use threers::math::{Matrix4, Vector3};

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/alembic_fixtures/");

/// Alembic is Y-up and Blender Z-up: the file's (x, y, z) is Blender's
/// (x, -z, y).
fn to_blender(p: Vector3) -> Vector3 {
    Vector3::new(p.x, -p.z, p.y)
}

fn vec3(v: &Value) -> Vector3 {
    let a = v.as_array().unwrap();
    Vector3::new(
        a[0].as_f32().unwrap(),
        a[1].as_f32().unwrap(),
        a[2].as_f32().unwrap(),
    )
}

fn point(values: &[f32], i: usize) -> Vector3 {
    Vector3::new(values[i * 3], values[i * 3 + 1], values[i * 3 + 2])
}

fn close(a: Vector3, b: Vector3, tolerance: f32, what: &str) {
    assert!((a - b).length() <= tolerance, "{what}: {a:?} vs {b:?}");
}

/// The name Blender gives what it makes of a node: the transform above the
/// shape.
fn blender_name(node: &Node) -> &str {
    let mut parts = node.path.rsplit('/');
    parts.next();
    parts.next().unwrap_or("")
}

/// Every frame of `archive` against what Blender read from the same file.
/// Returns how many shapes were compared.
fn check_against_blender(archive: &Archive<'_>, truth: &Value, label: &str) -> usize {
    let fps = truth.get("fps").unwrap().as_number().unwrap();
    let mut compared = 0;
    for (f, frame) in truth
        .get("frames")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
    {
        let nodes = archive.nodes((f + 1) as f64 / fps);
        for (name, o) in frame.as_object().unwrap() {
            let ty = o.get("type").and_then(Value::as_str).unwrap();
            let base = name.split('.').next().unwrap();
            let what = format!("{label} frame {} {name}", f + 1);
            let node = nodes.iter().find(|n| {
                blender_name(n) == base
                    && matches!(
                        (&n.shape, ty),
                        (Shape::Mesh(_), "MESH")
                            | (Shape::Curves(_), "CURVES")
                            | (Shape::Curves(_), "CURVE")
                            | (Shape::Points(_), "POINTCLOUD")
                    )
            });
            let Some(node) = node else {
                assert_eq!(ty, "EMPTY", "{what}: nothing read for it");
                continue;
            };
            compared += 1;

            // Where it is: the same places in the world, by both.
            let m: Vec<f32> = o
                .get("matrix")
                .unwrap()
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_f32().unwrap())
                .collect();
            let theirs = |p: Vector3| {
                Vector3::new(
                    m[0] * p.x + m[1] * p.y + m[2] * p.z + m[3],
                    m[4] * p.x + m[5] * p.y + m[6] * p.z + m[7],
                    m[8] * p.x + m[9] * p.y + m[10] * p.z + m[11],
                )
            };
            for q in [
                Vector3::ZERO,
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
            ] {
                close(
                    to_blender(q.apply_matrix4(&node.world)),
                    theirs(to_blender(q)),
                    2e-5,
                    &format!("{what}: world matrix at {q:?}"),
                );
            }

            match &node.shape {
                Shape::Mesh(mesh) => {
                    let points = o.get("points").unwrap().as_array().unwrap();
                    assert_eq!(points.len(), mesh.points.len() / 3, "{what}: points");
                    for (i, p) in points.iter().enumerate() {
                        close(to_blender(point(&mesh.points, i)), vec3(p), 2e-6, &what);
                    }
                    let faces = o.get("faces").unwrap().as_array().unwrap();
                    assert_eq!(faces.len(), mesh.face_counts.len(), "{what}: faces");
                    let uvs = o.get("uvs").and_then(Value::as_array);
                    let normals = o.get("normals").and_then(Value::as_array);
                    assert_eq!(uvs.is_some(), !mesh.uvs.is_empty(), "{what}: has UVs");
                    let (mut at, mut loop_at) = (0usize, 0usize);
                    for (face, &count) in faces.iter().zip(&mesh.face_counts) {
                        let count = count as usize;
                        let ours = &mesh.face_indices[at..at + count];
                        let theirs: Vec<i32> = face
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|v| v.as_number().unwrap() as i32)
                            .collect();
                        // Blender winds the other way: the same corners
                        // going round backwards.
                        let start = theirs.iter().position(|v| *v == ours[0]).expect("corner");
                        for k in 0..count {
                            assert_eq!(
                                theirs[(start + k) % count],
                                ours[(count - k) % count],
                                "{what}: face {ours:?} vs {theirs:?}"
                            );
                        }
                        // UVs and normals belong to corners: find each of
                        // Blender's by the point it is at.
                        for (k, v) in theirs.iter().enumerate() {
                            let corner = at + ours.iter().position(|p| p == v).unwrap();
                            if let Some(uvs) = uvs {
                                let uv = uvs[loop_at + k].as_array().unwrap();
                                for c in 0..2 {
                                    let d = uv[c].as_f32().unwrap() - mesh.uvs[corner * 2 + c];
                                    assert!(d.abs() < 2e-6, "{what}: uv");
                                }
                            }
                            if let (Some(normals), false) = (normals, mesh.normals.is_empty()) {
                                close(
                                    to_blender(point(&mesh.normals, corner)),
                                    vec3(&normals[loop_at + k]),
                                    2e-3,
                                    &format!("{what}: normal"),
                                );
                            }
                        }
                        at += count;
                        loop_at += count;
                    }
                }
                Shape::Curves(curves) => {
                    let splines = o.get("splines").unwrap().as_array().unwrap();
                    assert_eq!(splines.len(), curves.counts.len(), "{what}: curves");
                    let mut at = 0usize;
                    for (spline, &count) in splines.iter().zip(&curves.counts) {
                        let points = spline.get("points").unwrap().as_array().unwrap();
                        assert_eq!(points.len(), count as usize, "{what}: curve points");
                        for (k, p) in points.iter().enumerate() {
                            close(
                                to_blender(point(&curves.points, at + k)),
                                vec3(p),
                                2e-6,
                                &what,
                            );
                            if let (Some(radius), false) = (
                                spline.get("radius").and_then(Value::as_array),
                                curves.widths.is_empty(),
                            ) {
                                let r = radius[k].as_f32().unwrap();
                                assert!(
                                    (r - curves.widths[at + k] / 2.0).abs() < 1e-6,
                                    "{what}: width"
                                );
                            }
                        }
                        assert_eq!(
                            spline.get("cyclic").and_then(Value::as_bool),
                            Some(curves.periodic),
                            "{what}: closed"
                        );
                        at += count as usize;
                    }
                }
                Shape::Points(cloud) => {
                    let points = o.get("points").unwrap().as_array().unwrap();
                    assert_eq!(points.len(), cloud.points.len() / 3, "{what}: points");
                    for (i, p) in points.iter().enumerate() {
                        close(to_blender(point(&cloud.points, i)), vec3(p), 2e-6, &what);
                    }
                    if !cloud.widths.is_empty() {
                        for (r, w) in o
                            .get("radius")
                            .unwrap()
                            .as_array()
                            .unwrap()
                            .iter()
                            .zip(&cloud.widths)
                        {
                            assert!(
                                (r.as_f32().unwrap() - w / 2.0).abs() < 1e-6,
                                "{what}: width"
                            );
                        }
                    }
                }
            }
        }
    }
    compared
}

/// Blender's file, frame for frame as Blender reads it.
#[test]
fn blenders_file_reads_as_blender_reads_it() {
    let bytes = std::fs::read(format!("{DIR}animated.abc")).unwrap();
    let truth =
        json::parse(&std::fs::read_to_string(format!("{DIR}animated.json")).unwrap()).unwrap();
    let archive = Archive::open(&bytes).unwrap();
    assert_eq!(archive.frames_per_second(), Some(24.0));
    let (start, end) = archive.time_range().unwrap();
    assert!((start - 1.0 / 24.0).abs() < 1e-9 && (end - 4.0 / 24.0).abs() < 1e-9);
    // Two meshes, two sets of curves and a cloud, four frames each.
    assert_eq!(check_against_blender(&archive, &truth, "animated"), 24);

    // What it is made of.
    let spinner = archive.root.find("/Spinner").unwrap();
    assert_eq!(spinner.schema(), Schema::Xform);
    assert_eq!(
        archive
            .root
            .find("/Spinner/Wobble/Wobble")
            .unwrap()
            .schema(),
        Schema::PolyMesh
    );
    // The cube moves: its transform is not the same at the ends.
    let a = archive.xform(spinner, 1.0 / 24.0).unwrap();
    let b = archive.xform(spinner, 4.0 / 24.0).unwrap();
    assert!(a.inherits && a.matrix != b.matrix);
    // Before the first sample is the first, after the last the last.
    assert_eq!(archive.xform(spinner, -5.0).unwrap(), a);
    assert_eq!(archive.xform(spinner, 99.0).unwrap(), b);
    // The grid's points move and its faces do not.
    let wobble = archive.root.find("/Spinner/Wobble/Wobble").unwrap();
    let first = archive.poly_mesh(wobble, 1.0 / 24.0).unwrap();
    let last = archive.poly_mesh(wobble, 4.0 / 24.0).unwrap();
    assert!(first.points != last.points && first.face_indices == last.face_indices);
    assert_eq!(first.uvs.len(), first.face_indices.len() * 2);
    // Blender leaves the normals of a smooth mesh out, and writes a flat
    // one's a face corner.
    assert!(first.normals.is_empty());
    let cube = archive
        .poly_mesh(archive.root.find("/Spinner/Spinner").unwrap(), 0.0)
        .unwrap();
    assert_eq!(cube.normals.len(), cube.face_indices.len() * 3);
    // The cloud's points have ids, speeds and sizes.
    let dust = archive
        .points(archive.root.find("/Emitter/Dust").unwrap(), 0.0)
        .unwrap();
    assert_eq!(dust.ids.len(), 9);
    assert_eq!(dust.velocities.len(), 27);
    assert_eq!(dust.widths, vec![0.125; 9]);
    // The ring is a closed NURBS curve of order 4.
    let ring = archive
        .curves(archive.root.find("/Ring/Ring").unwrap(), 0.0)
        .unwrap();
    assert!(ring.periodic && ring.orders == [4], "{ring:?}");
    assert_eq!(
        (ring.kind, ring.basis),
        (CurveType::VariableOrder, CurveBasis::BSpline)
    );
    assert_eq!(
        ring.line_segments()
            .get_attribute("position")
            .unwrap()
            .count(),
        2 * ring.counts[0] as usize
    );
}

/// Faces come out of `geometry` wound counter-clockwise: a closed mesh's
/// volume, summed over its triangles, is positive.
#[test]
fn meshes_face_outward() {
    let bytes = std::fs::read(format!("{DIR}animated.abc")).unwrap();
    let archive = Archive::open(&bytes).unwrap();
    let cube = archive.root.find("/Spinner/Spinner").unwrap();
    let mesh = archive.poly_mesh(cube, 0.0).unwrap();
    for geometry in [mesh.geometry(), mesh.surface()] {
        let p = geometry.get_attribute("position").unwrap();
        let index = geometry.index.as_ref().unwrap();
        let at = |i: u32| point(&p.array, i as usize);
        let volume: f32 = index
            .chunks_exact(3)
            .map(|t| at(t[0]).dot(at(t[1]).cross(at(t[2]))) / 6.0)
            .sum();
        assert!((volume - 8.0).abs() < 1e-4, "a cube of side 2: {volume}");
    }
    // The cube's UVs split its corners; its points alone do not.
    assert_eq!(
        mesh.geometry().get_attribute("position").unwrap().count(),
        8
    );
    let surface = mesh.surface();
    assert!(surface.get_attribute("position").unwrap().count() > 8);
    assert!(surface.get_attribute("uv").is_some() && surface.get_attribute("normal").is_some());
}

/// A scene for the writer: everything it writes, moving.
fn scene() -> ArchiveWriter {
    let frames = 5;
    // A tetrahedron, wound clockwise from outside as Alembic has it, whose
    // top rises.
    let tetra = |f: usize| PolyMesh {
        name: "TetraShape".into(),
        points: vec![
            0.0,
            0.0,
            0.0,
            1.0,
            0.0,
            0.0,
            0.0,
            0.0,
            1.0,
            0.25,
            1.0 + 0.2 * f as f32,
            0.25,
        ],
        face_counts: vec![3, 3, 3, 3],
        face_indices: vec![0, 1, 2, 0, 3, 1, 1, 3, 2, 2, 3, 0],
        uvs: (0..12)
            .flat_map(|c| [c as f32 / 12.0, 1.0 - c as f32 / 24.0])
            .collect(),
        normals: (0..12)
            .flat_map(|c| {
                let n = Vector3::new(1.0 + c as f32, 2.0, 0.5 * (c / 3) as f32 - 1.0).normalize();
                [n.x, n.y, n.z]
            })
            .collect(),
        velocities: vec![0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 4.8, 0.0],
        subdivision: false,
    };
    // A quad and a triangle that never change.
    let flat = PolyMesh {
        name: String::new(),
        points: vec![
            0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 1.0, 1.0, 0.0, 0.0, 2.0, 0.5, 0.5,
        ],
        face_counts: vec![4, 3],
        face_indices: vec![0, 1, 2, 3, 3, 2, 4],
        ..PolyMesh::default()
    };
    let wires = |f: usize| Curves {
        name: "Wires".into(),
        points: (0..7)
            .flat_map(|i| [i as f32 * 0.5, (i as f32 + f as f32).sin(), 0.1 * i as f32])
            .collect(),
        counts: vec![4, 3],
        kind: CurveType::Linear,
        periodic: false,
        basis: CurveBasis::None,
        widths: (0..7).map(|i| 0.1 + 0.02 * i as f32).collect(),
        ..Curves::default()
    };
    let dust = |f: usize| Points {
        name: "Dust".into(),
        points: (0..6)
            .flat_map(|i| [i as f32, 0.5 * f as f32, (i * i) as f32 * 0.1])
            .collect(),
        ids: (10..16).collect(),
        velocities: (0..6).flat_map(|_| [0.0, 12.0, 0.0]).collect(),
        widths: (0..6).map(|i| 0.2 + 0.1 * i as f32).collect(),
    };
    let moving = |f: usize| {
        vec![
            XformOp::Translate([1.0 + 0.5 * f as f64, 0.25 * f as f64, -2.0]),
            XformOp::Rotate {
                axis: [1.0, 2.0, 0.5],
                degrees: 20.0 * f as f64,
            },
            XformOp::RotateX(10.0 * f as f64),
            XformOp::RotateY(-35.0),
            XformOp::RotateZ(5.0 * f as f64),
            XformOp::Scale([1.0, 1.0 + 0.1 * f as f64, 2.0]),
        ]
    };
    // A matrix that settles: the same for the last three frames.
    let settle = |f: usize| {
        let f = f.min(2) as f32;
        Matrix4::translation(Vector3::new(0.0, f, 1.0)).multiply(&Matrix4::scale(Vector3::new(
            1.0 + f,
            1.0,
            1.0,
        )))
    };
    // Blender's frame 1 is at 1/24 s: a sample on each of its frames, so it
    // has nothing to interpolate.
    let mut archive = ArchiveWriter::new(24.0);
    archive.start_time = 1.0 / 24.0;
    archive
        .with_object(
            OutObject::new("Tetra")
                .with_ops((0..frames).map(moving).collect())
                .with_shape(OutShape::Mesh((0..frames).map(tetra).collect()))
                .with_child(
                    OutObject::new("Flat")
                        .with_matrices(&(0..frames).map(settle).collect::<Vec<_>>())
                        .with_shape(OutShape::Mesh(vec![flat])),
                ),
        )
        .with_object(
            OutObject::new("Wires")
                .with_matrices(&[Matrix4::translation(Vector3::new(-3.0, 0.5, 0.0))])
                .with_shape(OutShape::Curves((0..frames).map(wires).collect())),
        )
        .with_object(
            OutObject::new("Dust").with_shape(OutShape::Points((0..frames).map(dust).collect())),
        )
}

/// What is written reads back as what was given, frame for frame.
#[test]
fn written_archives_read_back() {
    let scene = scene();
    let bytes = scene.write().unwrap();
    assert_eq!(
        scene.write().unwrap(),
        bytes,
        "the same scene, the same bytes"
    );
    let archive = Archive::open(&bytes).unwrap();
    assert_eq!(archive.frames_per_second(), Some(24.0));
    let (start, end) = archive.time_range().unwrap();
    assert!((start - 1.0 / 24.0).abs() < 1e-12 && (end - 5.0 / 24.0).abs() < 1e-12);
    let tetra = &scene.objects[0];
    for f in 0..5 {
        // Between samples the earlier one holds.
        for time in [(f as f64 + 1.0) / 24.0, (f as f64 + 1.4) / 24.0] {
            let nodes = archive.nodes(time);
            assert_eq!(nodes.len(), 4);
            let world = ops_matrix(&tetra.transform[f]);
            assert_eq!(nodes[0].path, "/Tetra/TetraShape");
            assert_eq!(nodes[0].world, world);
            let Some(OutShape::Mesh(samples)) = &tetra.shape else {
                unreachable!()
            };
            assert_eq!(nodes[0].shape, Shape::Mesh(samples[f].clone()));
            // The child is under its parent, and is named for it.
            assert_eq!(nodes[1].path, "/Tetra/Flat/FlatShape");
            let flat = ops_matrix(&tetra.children[0].transform[f]);
            assert_eq!(nodes[1].world, world.multiply(&flat));
            for (node, object) in nodes[2..].iter().zip(&scene.objects[1..]) {
                let same = match (&node.shape, object.shape.as_ref().unwrap()) {
                    (Shape::Curves(c), OutShape::Curves(s)) => *c == s[f],
                    (Shape::Points(p), OutShape::Points(s)) => *p == s[f],
                    _ => false,
                };
                assert!(same, "{} at frame {f}", node.path);
            }
        }
    }
    // The operations come back as they were given.
    let x = archive
        .xform(archive.root.find("/Tetra").unwrap(), 3.0 / 24.0)
        .unwrap();
    assert_eq!(x.ops, tetra.transform[2]);
    // What never changes is kept once, and what settles only until it has.
    let header = |path: &str, compound: &str, name: &str| {
        archive
            .property_headers(archive.root.find(path).unwrap(), compound)
            .into_iter()
            .find(|h| h.name == name)
            .unwrap_or_else(|| panic!("{path}: no {name}"))
    };
    let moving = header("/Tetra", ".xform", ".vals");
    assert_eq!(
        (
            moving.sample_count,
            moving.first_changed,
            moving.last_changed
        ),
        (5, 1, 4)
    );
    let settles = header("/Tetra/Flat", ".xform", ".vals");
    assert_eq!(
        (
            settles.sample_count,
            settles.first_changed,
            settles.last_changed
        ),
        (5, 1, 2)
    );
    let still = header("/Wires", ".xform", ".vals");
    assert_eq!((still.sample_count, still.last_changed), (1, 0));
    let faces = header("/Tetra/TetraShape", ".geom", ".faceIndices");
    assert_eq!((faces.sample_count, faces.last_changed), (5, 0));
    assert_eq!(header("/Tetra/TetraShape", ".geom", "P").last_changed, 4);
    assert_eq!(header("/Tetra/TetraShape", ".geom", "uv").extent, 2);
    // So the same mesh given five times over costs next to nothing.
    let mut again = scene;
    let flat = again.objects[0].children[0].shape.as_mut().unwrap();
    if let OutShape::Mesh(samples) = flat {
        *samples = vec![samples[0].clone(); 5];
    }
    let longer = again.write().unwrap();
    assert!(
        longer.len() < bytes.len() + 64,
        "{} vs {}",
        longer.len(),
        bytes.len()
    );
    assert_eq!(
        Archive::open(&longer).unwrap().nodes(0.1),
        archive.nodes(0.1)
    );
}

/// Frames that do not agree on their operations, and names that clash, are
/// refused.
#[test]
fn bad_scenes_are_refused() {
    let odd = OutObject::new("A").with_ops(vec![
        vec![XformOp::RotateX(1.0)],
        vec![XformOp::RotateY(1.0)],
    ]);
    assert!(ArchiveWriter::new(24.0).with_object(odd).write().is_err());
    let twice = ArchiveWriter::new(24.0)
        .with_object(OutObject::new("A"))
        .with_object(OutObject::new("A"));
    assert!(twice.write().is_err());
    let empty = OutObject::new("B").with_shape(OutShape::Mesh(Vec::new()));
    assert!(ArchiveWriter::new(24.0).with_object(empty).write().is_err());
}

const BLENDER: &str = "/Applications/Blender.app/Contents/MacOS/Blender";

/// Blender reads what is written here as this reader does. Needs Blender
/// installed; says so and passes without it.
#[test]
fn blender_reads_what_is_written() {
    if !std::path::Path::new(BLENDER).exists() {
        eprintln!("skipped: no Blender at {BLENDER}");
        return;
    }
    let bytes = scene().write().unwrap();
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    let (abc, out) = (dir.join("written.abc"), dir.join("written.json"));
    std::fs::write(&abc, &bytes).unwrap();
    let _ = std::fs::remove_file(&out);
    let run = std::process::Command::new(BLENDER)
        .args(["-b", "--factory-startup", "--python"])
        .arg(format!("{DIR}dump.py"))
        .arg("--")
        .arg(&abc)
        .arg(&out)
        .arg("5")
        .output()
        .unwrap();
    let text = std::fs::read_to_string(&out).unwrap_or_else(|_| {
        panic!(
            "Blender did not read it: {}\n{}",
            String::from_utf8_lossy(&run.stdout),
            String::from_utf8_lossy(&run.stderr)
        )
    });
    let truth = json::parse(&text).unwrap();
    let archive = Archive::open(&bytes).unwrap();
    let compared = check_against_blender(&archive, &truth, "written");
    eprintln!("Blender agreed on {compared} shapes");
    assert_eq!(compared, 20);
}

/// Corrupt files are errors or odd scenes, never panics: both files with
/// bytes flipped, runs overwritten and the end cut off, opened and read all
/// the way to geometry.
#[test]
fn corrupt_files_do_not_panic() {
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let (mut opened, mut refused) = (0, 0);
    for clean in [
        std::fs::read(format!("{DIR}animated.abc")).unwrap(),
        scene().write().unwrap(),
    ] {
        for round in 0..600 {
            let mut b = clean.clone();
            match round % 4 {
                0 => {
                    for _ in 0..1 + next() % 6 {
                        let i = (next() as usize) % b.len();
                        b[i] ^= 1 << (next() % 8);
                    }
                }
                1 => {
                    let i = (next() as usize) % b.len();
                    let n = (next() as usize % 32).min(b.len() - i);
                    b[i..i + n].fill(0xff);
                }
                2 => b.truncate((next() as usize) % b.len()),
                _ => {
                    let i = (next() as usize) % (b.len() - 8);
                    let v = next() % (2 * b.len() as u64);
                    b[i..i + 8].copy_from_slice(&v.to_le_bytes());
                }
            }
            match Archive::open(&b) {
                Ok(a) => {
                    opened += 1;
                    let _ = a.time_range();
                    for time in [0.0, 0.1, 1e9, f64::NAN] {
                        for node in a.nodes(time) {
                            match &node.shape {
                                Shape::Mesh(m) => drop((m.geometry(), m.surface())),
                                Shape::Curves(c) => drop(c.line_segments()),
                                Shape::Points(p) => drop(p.geometry()),
                            }
                        }
                    }
                }
                Err(_) => refused += 1,
            }
        }
    }
    eprintln!("corrupted: {opened} still opened, {refused} refused");
    assert!(opened > 100);
}
