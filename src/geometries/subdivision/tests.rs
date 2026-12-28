use super::*;

/// The geometry with nothing but positions (and its index and polygons), so
/// that subdivision has nothing face-varying to split vertices by.
fn plain(g: &BufferGeometry) -> BufferGeometry {
    let mut g = g.clone();
    g.attributes.retain(|name, _| name == "position");
    g
}

fn quads_everywhere(g: &BufferGeometry) {
    let counts = g.polygon_counts().expect("grouped");
    assert!(counts.iter().all(|&c| c == 2), "every face two triangles");
    for r in g.polygon_ranges() {
        assert_eq!(
            g.polygon_loop(r).map(|c| c.len()),
            Some(4),
            "every face a quad"
        );
    }
}

#[test]
fn a_box_refines_to_24_then_96_quads() {
    let cube = crate::geometries::BoxGeometry::new(2.0, 2.0, 2.0);
    // 24 split vertices weld to the 8 corners of one closed cage.
    let cage = cube.subdivision_cage();
    assert_eq!(cage.positions.len(), 8);
    assert_eq!(cage.counts, vec![4; 6]);
    let one = cube.subdivide(1);
    assert_eq!(one.polygon_counts().unwrap().len(), 24);
    // 8 + 12 + 6 points, split where the box's UVs are.
    assert_eq!(
        plain(&cube)
            .subdivide(1)
            .get_attribute("position")
            .unwrap()
            .count(),
        8 + 12 + 6
    );
    quads_everywhere(&one);
    let two = cube.subdivide(2);
    assert_eq!(two.polygon_counts().unwrap().len(), 96);
    quads_everywhere(&two);
    assert!(two.get_attribute("normal").is_some());
    assert!(two.get_attribute("uv").is_some(), "carried, see the docs");
}

/// The limit of a cube is a rounded blob inside it: every vertex strictly
/// inside, the whole thing symmetric under the cube's own symmetries, and
/// much rounder than the cube (a cube's corner-to-face-centre ratio is √3).
#[test]
fn a_cube_rounds_toward_a_sphere_inside_itself() {
    let g = crate::geometries::BoxGeometry::new(2.0, 2.0, 2.0).subdivide(3);
    let p: Vec<[f32; 3]> = g
        .get_attribute("position")
        .unwrap()
        .array
        .as_chunks::<3>()
        .0
        .iter()
        .map(|c| [c[0], c[1], c[2]])
        .collect();
    let has = |q: [f32; 3]| p.iter().any(|v| (0..3).all(|i| (v[i] - q[i]).abs() < 1e-5));
    let (mut lo, mut hi) = (f32::INFINITY, 0.0f32);
    for v in &p {
        assert!(v.iter().all(|c| c.abs() < 1.0), "{v:?} not strictly inside");
        let r = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        lo = lo.min(r);
        hi = hi.max(r);
        for mirrored in [[-v[0], v[1], v[2]], [v[0], -v[1], v[2]], [v[1], v[2], v[0]]] {
            assert!(has(mirrored), "{v:?} has no mirror {mirrored:?}");
        }
    }
    assert!(hi / lo < 1.2, "radius ratio {}", hi / lo);
    quads_everywhere(&g);
}

/// An open sheet keeps its border: corners stay, the outline stays on the
/// square's sides, and nothing leaves the square.
#[test]
fn an_open_boundary_is_held() {
    let plane = crate::geometries::PlaneGeometry::with_segments(2.0, 2.0, 2, 2);
    let g = plane.subdivide(2);
    quads_everywhere(&g);
    let p = &g.get_attribute("position").unwrap().array;
    for c in [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]] {
        assert!(
            p.as_chunks::<3>()
                .0
                .iter()
                .any(|v| v[0] == c[0] && v[1] == c[1]),
            "corner {c:?} moved"
        );
    }
    assert!(p
        .as_chunks::<3>()
        .0
        .iter()
        .all(|v| v[0].abs() <= 1.0 && v[1].abs() <= 1.0 && v[2] == 0.0));
    // Each outline edge (used by one quad) lies on a side of the square.
    let edges = g.polygon_edges();
    let mut uses = HashMap::new();
    for r in g.polygon_ranges() {
        let c = g.polygon_loop(r).unwrap();
        for k in 0..4 {
            *uses.entry(key(c[k], c[(k + 1) % 4])).or_insert(0) += 1;
        }
    }
    let border: Vec<_> = edges
        .iter()
        .filter(|e| uses[&key(e[0], e[1])] == 1)
        .collect();
    assert_eq!(border.len(), 4 * 2 * 4, "sides × cells × 4 per cell side");
    for e in border {
        let (a, b) = (e[0] as usize * 3, e[1] as usize * 3);
        let on_side =
            (p[a] == p[b] && p[a].abs() == 1.0) || (p[a + 1] == p[b + 1] && p[a + 1].abs() == 1.0);
        assert!(on_side, "border edge {e:?} left the square");
    }
}

/// Triangles refine as Catmull–Clark on triangles: three quads each.
#[test]
fn triangles_become_three_quads_each() {
    let mut tet = BufferGeometry::new();
    tet.set_attribute(
        "position",
        BufferAttribute::new(
            vec![
                1.0, 1.0, 1.0, -1.0, -1.0, 1.0, -1.0, 1.0, -1.0, 1.0, -1.0, -1.0,
            ],
            3,
        ),
    );
    tet.set_index(vec![0, 1, 2, 0, 3, 1, 0, 2, 3, 1, 3, 2]);
    let g = tet.subdivide(1);
    assert_eq!(g.polygon_counts().unwrap().len(), 12);
    quads_everywhere(&g);
}

/// The geometry entry point is the cage function on the welded cage, and
/// both are deterministic.
#[test]
fn matches_the_cage_function_and_repeats_exactly() {
    let sphere = plain(&crate::geometries::SphereGeometry::new(1.0, 8, 6));
    let a = sphere.subdivide(2);
    let b = sphere.subdivide(2);
    assert_eq!(
        a.get_attribute("position").unwrap().array,
        b.get_attribute("position").unwrap().array
    );
    assert_eq!(a.index, b.index);
    let options = SubdivisionOptions {
        sharp_boundary: true,
        ..Default::default()
    };
    let direct = catmull_clark(sphere.subdivision_cage(), 2, &options);
    let flat: Vec<f32> = direct.positions.iter().flatten().copied().collect();
    assert_eq!(a.get_attribute("position").unwrap().array, flat);
    quads_everywhere(&a);
}

#[test]
fn level_zero_is_the_welded_cage() {
    let g = plain(&crate::geometries::BoxGeometry::new(1.0, 1.0, 1.0)).subdivide(0);
    assert_eq!(g.get_attribute("position").unwrap().count(), 8);
    quads_everywhere(&g);
    assert!(BufferGeometry::new().subdivide(2).triangle_count() == 0);
}

// ---------------------------------------------------------------------------
// Against Blender (OpenSubdiv)
// ---------------------------------------------------------------------------

/// Blender's crease (0–1) as OpenSubdiv sharpness.
fn blender_sharpness(crease: f64) -> f32 {
    (10.0 * crease * crease) as f32
}

fn numbers(v: &crate::loaders::json::Value) -> Vec<f64> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_number().unwrap())
        .collect()
}

/// Every case `tests/subdivision_fixtures/generate.py` had Blender refine —
/// creases sharp, semi-sharp and varying along a chain, darts, soft and hard
/// corners, both boundary rules, n-gons and triangles — comes out as the
/// same points. Blender numbers its vertices its own way, so the two are
/// compared as point sets, each way round.
#[test]
fn matches_blender_opensubdiv() {
    let text = include_str!("../../../tests/subdivision_fixtures/blender.json");
    let root = crate::loaders::json::parse(text).unwrap();
    let mut report = Vec::new();
    for case in root.get("cases").unwrap().as_array().unwrap() {
        let name = case.get("name").unwrap().as_str().unwrap();
        let pos = numbers(case.get("positions").unwrap());
        let cage = Cage {
            positions: pos
                .chunks(3)
                .map(|c| [c[0] as f32, c[1] as f32, c[2] as f32])
                .collect(),
            counts: numbers(case.get("counts").unwrap())
                .iter()
                .map(|&x| x as u32)
                .collect(),
            indices: numbers(case.get("indices").unwrap())
                .iter()
                .map(|&x| x as u32)
                .collect(),
        };
        let options = SubdivisionOptions {
            sharp_boundary: case.get("keep_corners").unwrap().as_bool().unwrap(),
            edge_sharpness: case
                .get("edges")
                .unwrap()
                .as_array()
                .unwrap()
                .iter()
                .map(|e| {
                    let e = numbers(e);
                    (e[0] as u32, e[1] as u32, blender_sharpness(e[2]))
                })
                .collect(),
            vertex_sharpness: case
                .get("verts")
                .unwrap()
                .as_array()
                .unwrap()
                .iter()
                .map(|v| {
                    let v = numbers(v);
                    (v[0] as u32, blender_sharpness(v[1]))
                })
                .collect(),
            ..Default::default()
        };
        let levels = case.get("levels").unwrap().as_number().unwrap() as usize;
        let ours = catmull_clark(cage, levels, &options);
        let theirs: Vec<[f32; 3]> = numbers(case.get("points").unwrap())
            .chunks(3)
            .map(|c| [c[0] as f32, c[1] as f32, c[2] as f32])
            .collect();
        let faces = case.get("faces").unwrap().as_number().unwrap() as usize;
        let nearest = |p: &[f32; 3], set: &[[f32; 3]]| {
            set.iter()
                .map(|q| (0..3).map(|i| (p[i] - q[i]).abs()).fold(0.0f32, f32::max))
                .fold(f32::INFINITY, f32::min)
        };
        let worst = theirs
            .iter()
            .map(|p| nearest(p, &ours.positions))
            .chain(ours.positions.iter().map(|p| nearest(p, &theirs)))
            .fold(0.0f32, f32::max);
        let ok = worst < 2e-5 && ours.positions.len() == theirs.len() && ours.counts.len() == faces;
        report.push(format!(
            "{} {name}: {} points (Blender {}), {} faces (Blender {faces}), worst {worst:.2e}",
            if ok { "ok  " } else { "FAIL" },
            ours.positions.len(),
            theirs.len(),
            ours.counts.len(),
        ));
    }
    let failed = report.iter().any(|l| l.starts_with("FAIL"));
    assert!(!failed, "\n{}", report.join("\n"));
}

// ---------------------------------------------------------------------------
// Face-varying data
// ---------------------------------------------------------------------------

fn rows(g: &BufferGeometry, name: &str) -> Vec<Vec<f32>> {
    let a = g.get_attribute(name).unwrap();
    a.array.chunks(a.item_size).map(|c| c.to_vec()).collect()
}

/// A flat regular grid refines onto itself — Catmull–Clark moves none of its
/// points off the grid, the border held — so UVs, which are linear in
/// position on the grid, must stay exactly linear in position.
#[test]
fn uvs_follow_a_flat_grid() {
    let plane = crate::geometries::PlaneGeometry::with_segments(2.0, 2.0, 2, 2);
    let g = plane.subdivide(2);
    quads_everywhere(&g);
    let (p, uv) = (rows(&g, "position"), rows(&g, "uv"));
    assert_eq!(p.len(), uv.len());
    assert_eq!(p.len(), 9 * 9, "no seams on a plane: welded");
    for (p, uv) in p.iter().zip(&uv) {
        assert!(
            (uv[0] - (p[0] / 2.0 + 0.5)).abs() < 1e-6 && (uv[1] - (p[1] / 2.0 + 0.5)).abs() < 1e-6,
            "uv {uv:?} at {p:?}"
        );
    }
}

/// A box's UVs are split at every edge: the refined box keeps them split
/// there and only there, each face's UVs fill its own square, and the
/// normals — taken from the welded surface — are smooth across the seams.
#[test]
fn uv_seams_split_vertices_not_normals() {
    let cube = crate::geometries::BoxGeometry::new(2.0, 2.0, 2.0);
    let g = cube.subdivide(2);
    quads_everywhere(&g);
    let (p, uv, n) = (rows(&g, "position"), rows(&g, "uv"), rows(&g, "normal"));
    // Split, but only where the values differ: no two vertices carry the
    // same point and UV, and there are more than the 98 welded points.
    assert!(p.len() > 98 && p.len() <= 6 * 25, "{} vertices", p.len());
    for i in 0..p.len() {
        for j in 0..i {
            assert!(p[i] != p[j] || uv[i] != uv[j], "vertex {i} repeats {j}");
        }
    }
    assert!(uv.iter().flatten().all(|x| (0.0..=1.0).contains(x)));
    for i in 0..p.len() {
        for j in 0..i {
            if p[i] == p[j] {
                let d: f32 = (0..3).map(|k| (n[i][k] - n[j][k]).abs()).sum();
                assert!(
                    d < 1e-5,
                    "normals {:?} and {:?} differ at {:?}",
                    n[i],
                    n[j],
                    p[i]
                );
            }
        }
    }
    // Linear within each face: two levels split a face's 0–1 square in
    // quarters, so every UV is a multiple of a quarter.
    assert!(
        uv.iter().flatten().all(|x| (x * 4.0).fract() == 0.0),
        "UVs off the quarter grid"
    );
}

/// Semi-sharp creases on a `BufferGeometry`, by cage vertex: the sharper the
/// crease round the box's top, the closer the refined top stays to the cage's
/// top face — and an infinite crease keeps it there.
#[test]
fn sharper_creases_hold_the_edge_closer() {
    let cube = plain(&crate::geometries::BoxGeometry::new(2.0, 2.0, 2.0));
    let cage = cube.subdivision_cage();
    let at = |v: u32| cage.positions[v as usize];
    let top: Vec<u32> = (0..cage.positions.len() as u32)
        .filter(|&v| at(v)[1] == 1.0)
        .collect();
    assert_eq!(top.len(), 4);
    // The ring: top corners one side of the square apart.
    let ring: Vec<(u32, u32)> = top
        .iter()
        .flat_map(|&a| top.iter().map(move |&b| (a, b)))
        .filter(|&(a, b)| a < b && (at(a)[0] == at(b)[0]) != (at(a)[2] == at(b)[2]))
        .collect();
    assert_eq!(ring.len(), 4);
    let gap = |s: f32| {
        let g = cube.subdivide_with(
            3,
            &SubdivisionOptions {
                sharp_boundary: true,
                edge_sharpness: ring.iter().map(|&(a, b)| (a, b, s)).collect(),
                ..Default::default()
            },
        );
        // How far the surface sits from the middle of the front top edge.
        rows(&g, "position")
            .iter()
            .filter(|p| p[0] == 0.0)
            .map(|p| ((1.0 - p[1]).powi(2) + (1.0 - p[2]).powi(2)).sqrt())
            .fold(f32::INFINITY, f32::min)
    };
    let gaps: Vec<f32> = [0.0, 0.5, 1.0, 2.0, 10.0].iter().map(|&s| gap(s)).collect();
    assert!(gaps.windows(2).all(|w| w[1] < w[0]), "{gaps:?}");
    // An infinite crease keeps the top face flat to the ring, so the edge's
    // middle stays at the top (the ring itself rounds in plan, as a cubic
    // B-spline round the square).
    let g = cube.subdivide_with(
        3,
        &SubdivisionOptions {
            creases: ring.clone(),
            ..Default::default()
        },
    );
    assert!(rows(&g, "position")
        .iter()
        .filter(|p| p[0] == 0.0 && p[2] > 0.5 && p[1] > 0.5)
        .any(|p| p[1] == 1.0));
}

/// Creases by this geometry's own vertex indices: a box's 24 split vertices
/// map onto its 8 cage corners, so creasing an edge between any of a
/// corner's copies creases the same cage edge.
#[test]
fn creases_by_geometry_vertex() {
    let cube = crate::geometries::BoxGeometry::new(2.0, 2.0, 2.0);
    let ids = cube.subdivision_cage_ids();
    assert_eq!(ids.len(), 24);
    assert!(ids.iter().all(|i| i.is_some_and(|i| i < 8)));
    // Two vertices of the first face that share a side.
    let face = cube.faces().next().unwrap();
    let (a, b) = (face[0], face[1]);
    let by_vertex = cube.subdivision_options_by_vertex(true, &[(a, b, 3.0)], &[(a, 0.5)]);
    let (ca, cb) = (ids[a as usize].unwrap(), ids[b as usize].unwrap());
    assert_eq!(by_vertex.edge_sharpness, vec![(ca, cb, 3.0)]);
    assert_eq!(by_vertex.vertex_sharpness, vec![(ca, 0.5)]);
    let direct = SubdivisionOptions {
        sharp_boundary: true,
        edge_sharpness: vec![(ca, cb, 3.0)],
        vertex_sharpness: vec![(ca, 0.5)],
        ..Default::default()
    };
    let p = |o: &SubdivisionOptions| {
        cube.subdivide_with(2, o)
            .get_attribute("position")
            .unwrap()
            .array
            .clone()
    };
    assert_eq!(p(&by_vertex), p(&direct));
    assert_ne!(
        p(&by_vertex),
        p(&SubdivisionOptions {
            sharp_boundary: true,
            ..Default::default()
        })
    );
}
