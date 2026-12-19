//! A second set of checks, written against the specification rather than
//! against the build: meshes with hard creases, spikes, fins and a twist,
//! other meshlet and group sizes, and eyes placed where rounding is worst.

mod common;

use common::{to64, weld, Surface, TestMesh};
use std::collections::HashMap;
use threers_math::{Rng, Vector3};
use threers_meshlet::{BuildConfig, BuildError, MeshInput, Meshlet, MeshletMesh, View};

/// A cube of n × n cells a face, blown out to a lumpy ball. Each face has
/// its own vertices, so the twelve edges and eight corners are seams of
/// two and three vertex records at one position. Returns the mesh and
/// three attribute floats per vertex: the face number and (u, v).
fn seamed_ball(n: usize) -> (TestMesh, Vec<f32>) {
    // The position depends only on the integer lattice point, so the copies
    // of a point on different faces are bit-for-bit equal.
    let place = |c: [usize; 3]| {
        let p = c.map(|x| 2.0 * x as f32 / n as f32 - 1.0);
        let l = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt();
        let bump = 1.0 + 0.12 * ((5.0 * p[0]).sin() * (4.0 * p[1]).cos() + (6.0 * p[2]).sin());
        [p[0] / l * bump, p[1] / l * bump, p[2] / l * bump]
    };
    let mut positions = Vec::new();
    let mut attributes = Vec::new();
    let mut indices = Vec::new();
    for face in 0..6usize {
        let (axis, high) = (face / 2, face % 2 == 1);
        let first = positions.len() as u32;
        for j in 0..=n {
            for i in 0..=n {
                let mut c = [0; 3];
                c[axis] = if high { n } else { 0 };
                c[(axis + 1) % 3] = i;
                c[(axis + 2) % 3] = j;
                positions.push(place(c));
                attributes.extend_from_slice(&[
                    face as f32,
                    i as f32 / n as f32,
                    j as f32 / n as f32,
                ]);
            }
        }
        let at = |i: usize, j: usize| first + (j * (n + 1) + i) as u32;
        for j in 0..n {
            for i in 0..n {
                let quad = [at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1)];
                // Outward on the high side; the low side is its mirror.
                let tris = if high {
                    [[0, 1, 2], [0, 2, 3]]
                } else {
                    [[0, 2, 1], [0, 3, 2]]
                };
                for t in tris {
                    indices.extend(t.map(|k| quad[k]));
                }
            }
        }
    }
    (
        TestMesh {
            name: "seamed ball",
            positions,
            indices,
            closed: true,
        },
        attributes,
    )
}

/// A terrain whose every vertex is thrown up or down by as much as a cell
/// and a half: all peaks and pits, the worst case for an error that is
/// found by sampling.
fn spikes(n: usize, seed: u64) -> TestMesh {
    let mut rng = Rng::new(seed);
    let cell = 2.0 / n as f32;
    let mut positions = Vec::new();
    for j in 0..=n {
        for i in 0..=n {
            positions.push([
                i as f32 * cell - 1.0,
                rng.range(-1.5, 1.5) * cell,
                j as f32 * cell - 1.0,
            ]);
        }
    }
    let at = |i: usize, j: usize| (j * (n + 1) + i) as u32;
    let mut indices = Vec::new();
    for j in 0..n {
        for i in 0..n {
            indices.extend_from_slice(&[at(i, j), at(i, j + 1), at(i + 1, j)]);
            indices.extend_from_slice(&[at(i + 1, j), at(i, j + 1), at(i + 1, j + 1)]);
        }
    }
    TestMesh {
        name: "spikes",
        positions,
        indices,
        closed: false,
    }
}

/// A wavy plate with a second sheet standing on its middle line: every edge
/// of that line has three triangles.
fn plate_with_fin(n: usize, tall: usize) -> TestMesh {
    let cell = 2.0 / n as f32;
    let mut positions = Vec::new();
    for j in 0..=n {
        for i in 0..=n {
            let (x, z) = (i as f32 * cell - 1.0, j as f32 * cell - 1.0);
            positions.push([x, 0.1 * (4.0 * x).sin() * (3.0 * z).cos(), z]);
        }
    }
    let at = |i: usize, j: usize| (j * (n + 1) + i) as u32;
    let mut indices = Vec::new();
    for j in 0..n {
        for i in 0..n {
            indices.extend_from_slice(&[at(i, j), at(i, j + 1), at(i + 1, j)]);
            indices.extend_from_slice(&[at(i + 1, j), at(i, j + 1), at(i + 1, j + 1)]);
        }
    }
    // The fin's bottom row is the plate's own middle column of vertices.
    let mid = n / 2;
    let first = positions.len();
    for k in 1..=tall {
        for j in 0..=n {
            let base = positions[at(mid, j) as usize];
            let y = base[1] + k as f32 * cell;
            positions.push([
                base[0] + 0.05 * (9.0 * y).sin() * (5.0 * base[2]).cos(),
                y,
                base[2],
            ]);
        }
    }
    let fin = |k: usize, j: usize| {
        if k == 0 {
            at(mid, j)
        } else {
            (first + (k - 1) * (n + 1) + j) as u32
        }
    };
    for k in 0..tall {
        for j in 0..n {
            indices.extend_from_slice(&[fin(k, j), fin(k + 1, j), fin(k, j + 1)]);
            indices.extend_from_slice(&[fin(k, j + 1), fin(k + 1, j), fin(k + 1, j + 1)]);
        }
    }
    TestMesh {
        name: "plate with fin",
        positions,
        indices,
        closed: false,
    }
}

/// A Möbius strip: one side, one boundary loop, and no way to orient its
/// triangles consistently.
fn moebius(around: usize, across: usize) -> TestMesh {
    let mut positions = Vec::new();
    for i in 0..around {
        let u = std::f32::consts::TAU * i as f32 / around as f32;
        for j in 0..=across {
            let w = 0.8 * (j as f32 / across as f32 - 0.5);
            let r = 1.0 + w * (0.5 * u).cos();
            positions.push([
                r * u.cos(),
                w * (0.5 * u).sin() + 0.03 * (7.0 * u).sin(),
                r * u.sin(),
            ]);
        }
    }
    let at = |i: usize, j: usize| {
        if i == around {
            (across - j) as u32
        } else {
            (i * (across + 1) + j) as u32
        }
    };
    let mut indices = Vec::new();
    for i in 0..around {
        for j in 0..across {
            indices.extend_from_slice(&[at(i, j), at(i, j + 1), at(i + 1, j)]);
            indices.extend_from_slice(&[at(i + 1, j), at(i, j + 1), at(i + 1, j + 1)]);
        }
    }
    TestMesh {
        name: "moebius",
        positions,
        indices,
        closed: false,
    }
}

fn build(mesh: &TestMesh, config: &BuildConfig) -> MeshletMesh {
    MeshletMesh::build(&MeshInput::new(&mesh.positions, &mesh.indices), config)
        .expect("a valid mesh builds")
}

/// How many triangles use each undirected edge, by position.
fn edge_uses(indices: &[u32], ids: &[u32]) -> HashMap<(u32, u32), u32> {
    let mut uses = HashMap::new();
    for t in indices.as_chunks::<3>().0 {
        for k in 0..3 {
            let (a, b) = (ids[t[k] as usize], ids[t[(k + 1) % 3] as usize]);
            *uses.entry((a.min(b), a.max(b))).or_insert(0u32) += 1;
        }
    }
    uses
}

/// The edges used exactly "count" times, sorted.
fn edges_used(uses: &HashMap<(u32, u32), u32>, count: u32) -> Vec<(u32, u32)> {
    let mut list: Vec<(u32, u32)> = uses
        .iter()
        .filter(|x| *x.1 == count)
        .map(|x| *x.0)
        .collect();
    list.sort_unstable();
    list
}

/// Six times the volume a closed, oriented surface encloses.
fn volume6(positions: &[[f32; 3]], indices: &[u32]) -> f64 {
    indices
        .as_chunks::<3>()
        .0
        .iter()
        .map(|t| {
            let [a, b, c] = t.map(|v| to64(positions[v as usize]));
            a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0])
                + a[2] * (b[0] * c[1] - b[1] * c[0])
        })
        .sum()
}

fn area(positions: &[[f32; 3]], indices: &[u32]) -> f64 {
    indices
        .as_chunks::<3>()
        .0
        .iter()
        .map(|t| {
            let [a, b, c] = t.map(|v| to64(positions[v as usize]));
            let (u, v) = (
                [b[0] - a[0], b[1] - a[1], b[2] - a[2]],
                [c[0] - a[0], c[1] - a[1], c[2] - a[2]],
            );
            let n = [
                u[1] * v[2] - u[2] * v[1],
                u[2] * v[0] - u[0] * v[2],
                u[0] * v[1] - u[1] * v[0],
            ];
            0.5 * (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt()
        })
        .sum()
}

/// Vertices − edges + faces, counting places and not vertex records.
fn euler(indices: &[u32], ids: &[u32]) -> i64 {
    let mut places: Vec<u32> = indices.iter().map(|&v| ids[v as usize]).collect();
    places.sort_unstable();
    places.dedup();
    places.len() as i64 - edge_uses(indices, ids).len() as i64 + (indices.len() / 3) as i64
}

/// Views chosen to be awkward: eyes on and just off the level-of-detail
/// spheres of random meshlets, at their centres, far away, and thresholds
/// set exactly at some meshlet's projected error.
fn awkward_views(built: &MeshletMesh, count: usize, seed: u64) -> Vec<View> {
    let mut rng = Rng::new(seed);
    let mut views = Vec::new();
    for i in 0..count {
        let m = &built.meshlets[rng.below(built.meshlets.len())];
        let (c, r) = if i % 2 == 0 {
            (m.lod_center, m.lod_radius)
        } else {
            (m.parent_center, m.parent_radius)
        };
        let c = Vector3::new(c[0], c[1], c[2]);
        let eye = match i % 5 {
            0 => c + rng.on_sphere() * r,
            1 => c + rng.on_sphere() * (r * 1.000_001),
            2 => c,
            3 => c + rng.on_sphere() * (r * rng.range(1.0, 3.0)),
            _ => rng.on_sphere() * 1e6,
        };
        let near = [0.0, 1e-6, 0.05][i % 3];
        let mut view = View::perspective(eye, rng.range(0.2, 2.0), 1080.0, near, 1.0);
        let other = &built.meshlets[rng.below(built.meshlets.len())];
        let pixels = view.projected_error(&other.lod_bounds());
        view.threshold = if pixels.is_finite() && pixels > 0.0 && i % 4 != 3 {
            pixels
        } else {
            0.02 * 50000f32.powf(rng.f32())
        };
        views.push(view);
    }
    views
}

/// Closed surfaces with creases and seams, under several meshlet and group
/// sizes: whatever the view, the cut must be a closed, consistently
/// oriented surface of the same genus that encloses the same volume to
/// within what the recorded errors allow.
#[test]
fn cuts_of_closed_meshes_are_closed_and_enclose_the_same_volume() {
    let (ball, _) = seamed_ball(18);
    let torus = common::torus(50, 22, 1.3, 0.35);
    let configs = [
        BuildConfig::default(),
        BuildConfig {
            group_size: 2,
            ..BuildConfig::default()
        },
        BuildConfig {
            group_size: 7,
            max_vertices: 24,
            max_triangles: 30,
            ..BuildConfig::default()
        },
        BuildConfig {
            max_vertices: 200,
            max_triangles: 300,
            simplify_ratio: 0.3,
            min_free_kept: 0.0,
            ..BuildConfig::default()
        },
    ];
    for mesh in [&ball, &torus] {
        let ids = weld(&mesh.positions);
        let source_volume = volume6(&mesh.positions, &mesh.indices) / 6.0;
        let source_area = area(&mesh.positions, &mesh.indices);
        let genus_number = euler(&mesh.indices, &ids);
        for (c, config) in configs.iter().enumerate() {
            let built = build(mesh, config);
            assert!(
                built.stats.levels >= 3,
                "{} config {c}: only {} levels",
                mesh.name,
                built.stats.levels
            );
            let mut views = awkward_views(&built, 30, 5 + c as u64);
            views.extend(common::random_views(20, 90 + c as u64));
            let mut coarsest = usize::MAX;
            for (i, view) in views.iter().enumerate() {
                let context = format!("{} config {c} view {i}", mesh.name);
                let cut = built.select(view);
                let indices = built.indices(&cut);
                assert!(!indices.is_empty(), "{context}: nothing drawn");
                coarsest = coarsest.min(indices.len() / 3);
                let mut directed: HashMap<(u32, u32), u32> = HashMap::new();
                for t in indices.as_chunks::<3>().0 {
                    for k in 0..3 {
                        *directed
                            .entry((ids[t[k] as usize], ids[t[(k + 1) % 3] as usize]))
                            .or_insert(0) += 1;
                    }
                }
                for (&(a, b), &n) in &directed {
                    assert_eq!(n, 1, "{context}: an edge is drawn {n} times one way");
                    assert!(
                        directed.contains_key(&(b, a)),
                        "{context}: a crack along an edge"
                    );
                }
                assert_eq!(
                    euler(&indices, &ids),
                    genus_number,
                    "{context}: the topology changed"
                );
                let largest = cut
                    .iter()
                    .map(|&m| built.meshlets[m as usize].error as f64)
                    .fold(0.0, f64::max);
                let volume = volume6(&mesh.positions, &indices) / 6.0;
                let allowed = largest * source_area.max(area(&mesh.positions, &indices)) + 1e-9;
                assert!(
                    (volume - source_volume).abs() <= allowed,
                    "{context}: volume {volume} against {source_volume}, allowed {allowed}"
                );
            }
            assert!(
                coarsest * 4 < mesh.triangle_count(),
                "{} config {c}: no view drew fewer than {coarsest}",
                mesh.name
            );
        }
    }
}

/// The promise the whole scheme rests on, checked group by group and not
/// through cuts: what a group was made from and what it was made into have
/// the same rim, edge for edge.
#[test]
fn every_group_keeps_its_rim_exactly() {
    let (ball, _) = seamed_ball(20);
    let fin = plate_with_fin(30, 8);
    let band = moebius(120, 10);
    for (mesh, lock_border) in [(&ball, false), (&fin, true), (&band, true)] {
        let built = build(
            mesh,
            &BuildConfig {
                lock_border,
                ..BuildConfig::default()
            },
        );
        let ids = weld(&mesh.positions);
        assert!(built.stats.groups > 4);
        let mut members: Vec<Vec<u32>> = vec![Vec::new(); built.stats.groups];
        let mut products: Vec<Vec<u32>> = vec![Vec::new(); built.stats.groups];
        for (i, m) in built.meshlets.iter().enumerate() {
            if m.parent_group != u32::MAX {
                members[m.parent_group as usize].push(i as u32);
            }
            if m.group != u32::MAX {
                products[m.group as usize].push(i as u32);
            }
        }
        for g in 0..built.stats.groups {
            assert!(
                !members[g].is_empty() && !products[g].is_empty(),
                "{}: group {g} is empty on one side",
                mesh.name
            );
            let before = edge_uses(&built.indices(&members[g]), &ids);
            let after = edge_uses(&built.indices(&products[g]), &ids);
            // Odd counts are the rim: where the patch meets something else
            // (or, at three, a fin, whose edges are locked for good).
            for count in [1, 3] {
                assert_eq!(
                    edges_used(&before, count),
                    edges_used(&after, count),
                    "{}: group {g} changed its rim",
                    mesh.name
                );
            }
            assert!(
                after.values().all(|&n| n <= 3),
                "{}: group {g} made an edge with four triangles",
                mesh.name
            );
            let (b, a) = (
                built.indices(&members[g]).len(),
                built.indices(&products[g]).len(),
            );
            assert!(
                a < b,
                "{}: group {g} went from {b} to {a} triangles",
                mesh.name
            );
            // One record for the group on both sides of it, bit for bit.
            let first = built.meshlets[products[g][0] as usize];
            for &p in &products[g] {
                let m = &built.meshlets[p as usize];
                assert_eq!(
                    (m.lod_center, m.lod_radius.to_bits(), m.error.to_bits()),
                    (
                        first.lod_center,
                        first.lod_radius.to_bits(),
                        first.error.to_bits()
                    )
                );
            }
            for &c in &members[g] {
                let m = &built.meshlets[c as usize];
                assert_eq!(
                    (
                        m.parent_center,
                        m.parent_radius.to_bits(),
                        m.parent_error.to_bits()
                    ),
                    (
                        first.lod_center,
                        first.lod_radius.to_bits(),
                        first.error.to_bits()
                    )
                );
                assert!(m.error <= first.error && m.lod < first.lod);
                let d = (0..3)
                    .map(|k| (m.lod_center[k] as f64 - first.lod_center[k] as f64).powi(2))
                    .sum::<f64>()
                    .sqrt();
                assert!(
                    d + m.lod_radius as f64 <= first.lod_radius as f64,
                    "{}: group {g} does not contain a member's sphere",
                    mesh.name
                );
            }
        }
    }
}

/// A fin on a plate and a Möbius strip: surfaces that are not manifold or
/// not orientable. No cut may open an edge that was closed, close one that
/// was open, or change which edges carry three triangles.
#[test]
fn fins_and_twists_stay_as_they_were_in_every_cut() {
    let fin = plate_with_fin(36, 10);
    let band = moebius(160, 12);
    for mesh in [&fin, &band] {
        let ids = weld(&mesh.positions);
        let source = edge_uses(&mesh.indices, &ids);
        let mut on_border = vec![false; mesh.positions.len()];
        for (a, b) in edges_used(&source, 1) {
            on_border[a as usize] = true;
            on_border[b as usize] = true;
        }
        let border_pieces = pieces(&edges_used(&source, 1));
        for lock_border in [false, true] {
            let built = build(
                mesh,
                &BuildConfig {
                    lock_border,
                    ..BuildConfig::default()
                },
            );
            assert!(
                built.stats.levels >= 4,
                "{}: {} levels",
                mesh.name,
                built.stats.levels
            );
            let mut views = awkward_views(&built, 50, 21);
            views.extend(common::random_views(50, 22));
            let mut coarsest = usize::MAX;
            for (i, view) in views.iter().enumerate() {
                let context = format!("{} (locked: {lock_border}) view {i}", mesh.name);
                let indices = built.indices(&built.select(view));
                coarsest = coarsest.min(indices.len() / 3);
                let uses = edge_uses(&indices, &ids);
                assert!(
                    uses.values().all(|&n| n <= 3),
                    "{context}: an edge with four triangles"
                );
                assert_eq!(
                    edges_used(&uses, 3),
                    edges_used(&source, 3),
                    "{context}: the fin's root changed"
                );
                let open = edges_used(&uses, 1);
                if lock_border {
                    assert_eq!(
                        open,
                        edges_used(&source, 1),
                        "{context}: the border changed"
                    );
                } else {
                    for &(a, b) in &open {
                        assert!(
                            on_border[a as usize] && on_border[b as usize],
                            "{context}: a crack inside the surface"
                        );
                    }
                    assert_eq!(
                        pieces(&open),
                        border_pieces,
                        "{context}: the border came apart or joined up"
                    );
                }
            }
            assert!(
                coarsest * 3 < mesh.triangle_count(),
                "{}: no view drew fewer than {coarsest}",
                mesh.name
            );
        }
    }
}

/// How many connected pieces a set of edges is in.
fn pieces(edges: &[(u32, u32)]) -> usize {
    let mut at: HashMap<u32, Vec<u32>> = HashMap::new();
    for &(a, b) in edges {
        at.entry(a).or_default().push(b);
        at.entry(b).or_default().push(a);
    }
    let mut seen: HashMap<u32, ()> = HashMap::new();
    let mut count = 0;
    for &start in at.keys() {
        if seen.contains_key(&start) {
            continue;
        }
        count += 1;
        let mut todo = vec![start];
        while let Some(v) = todo.pop() {
            if seen.insert(v, ()).is_none() {
                todo.extend(at[&v].iter().copied());
            }
        }
    }
    count
}

/// The lattice points of a triangle, corners included, n steps a side.
fn lattice(t: &[[f64; 3]; 3], n: usize, mut f: impl FnMut([f64; 3])) {
    for i in 0..=n {
        for j in 0..=n - i {
            let (u, v) = (i as f64 / n as f64, j as f64 / n as f64);
            f([0, 1, 2].map(|k| t[0][k] * (1.0 - u - v) + t[1][k] * u + t[2][k] * v));
        }
    }
}

/// The recorded errors against a far denser sampling than the build's own,
/// on surfaces chosen to be hard for it: spikes a cell and a half high,
/// and a creased ball. Each drawn meshlet must lie within its own error of
/// the source; the source must lie within the largest error drawn of the
/// cut.
#[test]
fn recorded_errors_hold_under_dense_sampling_of_rough_surfaces() {
    let (ball, _) = seamed_ball(12);
    let rough = spikes(26, 3);
    let sparse = spikes(12, 8);
    let cases = [
        (&ball, BuildConfig::default()),
        (&rough, BuildConfig::default()),
        (
            &sparse,
            BuildConfig {
                max_vertices: 12,
                max_triangles: 16,
                min_free_kept: 0.0,
                ..BuildConfig::default()
            },
        ),
    ];
    for (case, (mesh, config)) in cases.iter().enumerate() {
        let built = build(mesh, config);
        let source = Surface::new(&mesh.positions, &mesh.indices);
        let mut errors: Vec<f32> = built
            .meshlets
            .iter()
            .map(|m| m.error)
            .filter(|e| *e > 0.0)
            .collect();
        errors.sort_by(f32::total_cmp);
        errors.dedup();
        assert!(
            errors.len() >= 3,
            "{} case {case}: {} distinct errors",
            mesh.name,
            errors.len()
        );
        let mut worst = 0.0f64;
        // Each meshlet of every level against the source, once.
        for (i, m) in built.meshlets.iter().enumerate() {
            if m.lod == 0 {
                assert_eq!(m.error, 0.0);
                continue;
            }
            let surface = Surface::new(&mesh.positions, &built.indices(&[i as u32]));
            for t in surface.triangles() {
                lattice(t, 5, |p| {
                    let d = source.distance(p);
                    assert!(
                        d <= m.error as f64 + 1e-6,
                        "{} case {case}: a level-{} meshlet is {d} from the source, recorded {}",
                        mesh.name,
                        m.lod,
                        m.error
                    );
                    worst = worst.max(d / m.error as f64);
                });
            }
        }
        // The source against a spread of uniform cuts.
        for e in errors
            .iter()
            .step_by(errors.len().div_ceil(6))
            .chain(errors.last())
        {
            let cut = built.select(&View::orthographic(Vector3::ZERO, 1.0, 1.0, *e));
            let largest = cut
                .iter()
                .map(|&m| built.meshlets[m as usize].error as f64)
                .fold(0.0, f64::max);
            assert!(largest <= *e as f64);
            let surface = Surface::new(&mesh.positions, &built.indices(&cut));
            for t in source.triangles() {
                lattice(t, 5, |p| {
                    let d = surface.distance(p);
                    assert!(d <= largest + 1e-6, "{} case {case}: the source is {d} from a cut whose largest error is {largest}", mesh.name);
                    if largest > 0.0 {
                        worst = worst.max(d / largest);
                    }
                });
            }
        }
        eprintln!(
            "{} case {case}: largest measured distance is {worst:.3} of the error recorded",
            mesh.name
        );
        assert!(
            worst > 0.4,
            "{} case {case}: errors are {worst} of what was recorded: idle bounds",
            mesh.name
        );
    }
}

/// From one eye, a larger tolerance never draws more triangles, step by
/// step over a fine sweep; a zero tolerance draws the source and an
/// unbounded one draws the roots.
#[test]
fn triangle_count_never_rises_with_the_threshold() {
    let (ball, _) = seamed_ball(20);
    let rough = spikes(40, 5);
    let mut rng = Rng::new(404);
    for mesh in [&ball, &rough] {
        let built = build(mesh, &BuildConfig::default());
        let roots: usize = built
            .meshlets
            .iter()
            .filter(|m| m.parent_group == u32::MAX)
            .map(|m| m.triangle_count as usize)
            .sum();
        for round in 0..12 {
            let eye = rng.on_sphere() * (0.2 * 200f32.powf(rng.f32()));
            let near = if round % 2 == 0 { 0.0 } else { 0.02 };
            let count = |threshold: f32| {
                let view = View::perspective(eye, 1.0, 1080.0, near, threshold);
                built.indices(&built.select(&view)).len() / 3
            };
            let mut last = count(0.0);
            assert_eq!(
                last,
                mesh.triangle_count(),
                "{}: a zero threshold must draw the source",
                mesh.name
            );
            let mut distinct = 1;
            for step in 0..80 {
                let now = count(1e-3 * 1.25f32.powi(step));
                assert!(
                    now <= last,
                    "{} eye {round}: {last} triangles became {now} as the threshold rose",
                    mesh.name
                );
                distinct += usize::from(now != last);
                last = now;
            }
            // With no near plane an eye inside a sphere sees its error as
            // unbounded, and rightly refuses it at any threshold.
            if near > 0.0 {
                assert_eq!(count(f32::MAX), roots);
            }
            assert!(
                distinct >= 4 || near == 0.0,
                "{} eye {round}: only {distinct} different cuts in the sweep",
                mesh.name
            );
        }
    }
}

/// Seams: a triangle of any level uses only vertices of one face of the
/// ball (attributes are carried by vertex, so a vertex from the wrong side
/// of a crease would bring the wrong normal or texture with it), and every
/// meshlet vertex carries exactly its source row.
#[test]
fn creases_keep_each_triangle_on_its_own_face() {
    let (mesh, attributes) = seamed_ball(16);
    let input = MeshInput::new(&mesh.positions, &mesh.indices).with_attributes(&attributes, 3);
    let built = MeshletMesh::build(&input, &BuildConfig::default()).unwrap();
    assert!(built.stats.levels >= 4);
    assert_eq!(built.attributes.len(), 3 * built.vertices.len());
    assert_eq!(built.positions.len(), built.vertices.len());
    for (i, &v) in built.vertices.iter().enumerate() {
        assert_eq!(
            built.attributes[3 * i..3 * i + 3],
            attributes[3 * v as usize..3 * v as usize + 3]
        );
        assert_eq!(built.positions[i], mesh.positions[v as usize]);
    }
    let mut coarse = 0;
    for (i, m) in built.meshlets.iter().enumerate() {
        for t in built.meshlet_triangles(i) {
            let face = t.map(|v| attributes[3 * v as usize]);
            assert!(
                face[0] == face[1] && face[1] == face[2],
                "a level-{} triangle mixes faces {face:?}",
                m.lod
            );
        }
        if m.parent_group == u32::MAX {
            coarse += m.triangle_count as usize;
        }
    }
    assert!(
        coarse * 8 < mesh.triangle_count(),
        "{coarse} triangles at the root"
    );
}

fn assert_sane(built: &MeshletMesh, config: &BuildConfig, context: &str) {
    let mut micro = 0;
    let mut vertices = 0;
    for (i, m) in built.meshlets.iter().enumerate() {
        assert!(
            m.vertex_count as usize <= config.max_vertices
                && m.triangle_count as usize <= config.max_triangles,
            "{context}: limits"
        );
        assert!(m.triangle_count > 0, "{context}: an empty meshlet");
        assert_eq!(
            (m.vertex_offset, m.triangle_offset),
            (vertices, micro),
            "{context}: offsets"
        );
        vertices += m.vertex_count;
        micro += 3 * m.triangle_count;
        assert!(
            built
                .meshlet_micro_indices(i)
                .iter()
                .all(|&k| (k as u32) < m.vertex_count),
            "{context}: micro-index out of range"
        );
        assert!(
            m.error >= 0.0 && m.parent_error >= m.error,
            "{context}: errors {} then {}",
            m.error,
            m.parent_error
        );
        assert!(m.radius >= 0.0 && m.lod_radius >= 0.0, "{context}: radii");
        assert_eq!(Meshlet::from_words(&m.to_words()).to_words(), m.to_words());
    }
    assert_eq!(vertices as usize, built.vertices.len());
    assert_eq!(micro as usize, built.micro_indices.len());
    let level0: usize = built
        .meshlets
        .iter()
        .filter(|m| m.lod == 0)
        .map(|m| m.triangle_count as usize)
        .sum();
    assert_eq!(level0, built.stats.source_triangles, "{context}: level 0");
}

/// Inputs and settings at the edges of what is allowed: nothing may panic,
/// every limit must hold, and level 0 must be the input.
#[test]
fn extreme_inputs_and_settings_build_without_panicking() {
    let mut rng = Rng::new(99);
    let (ball, _) = seamed_ball(5);
    let grid = spikes(9, 1);
    let scaled = |mesh: &TestMesh, s: f32, shift: f32| -> Vec<[f32; 3]> {
        mesh.positions
            .iter()
            .map(|p| [p[0] * s + shift, p[1] * s, p[2] * s])
            .collect()
    };
    let configs = [
        BuildConfig::default(),
        BuildConfig {
            max_vertices: 3,
            max_triangles: 1,
            ..BuildConfig::default()
        },
        BuildConfig {
            max_vertices: 256,
            max_triangles: 1000,
            group_size: 2,
            ..BuildConfig::default()
        },
        BuildConfig {
            max_vertices: 5,
            max_triangles: u32::MAX as usize / 3,
            group_size: 1000,
            ..BuildConfig::default()
        },
        BuildConfig {
            simplify_ratio: 0.01,
            max_kept: 0.02,
            min_free_kept: 0.99,
            ..BuildConfig::default()
        },
        BuildConfig {
            simplify_ratio: 0.99,
            max_kept: 0.995,
            cone_weight: 1e30,
            threads: 100_000,
            ..BuildConfig::default()
        },
        BuildConfig {
            max_levels: 0,
            ..BuildConfig::default()
        },
        BuildConfig {
            max_levels: 1,
            lock_border: true,
            threads: 1,
            ..BuildConfig::default()
        },
    ];
    let mut inputs: Vec<(String, Vec<[f32; 3]>, Vec<u32>)> = Vec::new();
    for mesh in [&ball, &grid] {
        inputs.push((
            mesh.name.to_string(),
            mesh.positions.clone(),
            mesh.indices.clone(),
        ));
        inputs.push((
            format!("{} huge", mesh.name),
            scaled(mesh, 1e37, 0.0),
            mesh.indices.clone(),
        ));
        inputs.push((
            format!("{} largest", mesh.name),
            scaled(mesh, f32::MAX / 2.0, 0.0),
            mesh.indices.clone(),
        ));
        inputs.push((
            format!("{} tiny", mesh.name),
            scaled(mesh, 1e-38, 0.0),
            mesh.indices.clone(),
        ));
        inputs.push((
            format!("{} far off", mesh.name),
            scaled(mesh, 1.0, 1e7),
            mesh.indices.clone(),
        ));
        // Flattened onto a line: every triangle has no area.
        inputs.push((
            format!("{} line", mesh.name),
            mesh.positions.iter().map(|p| [p[0], 0.0, 0.0]).collect(),
            mesh.indices.clone(),
        ));
        // Every triangle twice, the second time turned over.
        let mut doubled = mesh.indices.clone();
        for t in mesh.indices.as_chunks::<3>().0 {
            doubled.extend_from_slice(&[t[0], t[2], t[1]]);
        }
        inputs.push((
            format!("{} doubled", mesh.name),
            mesh.positions.clone(),
            doubled,
        ));
    }
    // A handful of positions, so most triangles repeat or have no area.
    let few: Vec<[f32; 3]> = (0..5).map(|i| [i as f32, (i * i) as f32, 0.0]).collect();
    inputs.push((
        "few".into(),
        few,
        (0..900).map(|_| rng.below(5) as u32).collect(),
    ));
    inputs.push((
        "one".into(),
        vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        vec![0, 1, 2],
    ));
    inputs.push((
        "bowtie".into(),
        vec![
            [0.0; 3],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [-1.0, 0.0, 0.0],
            [0.0, -1.0, 0.0],
        ],
        vec![0, 1, 2, 0, 3, 4],
    ));
    inputs.push((
        "all one point".into(),
        vec![[2.0; 3]; 30],
        (0..90).map(|i| i % 30).collect(),
    ));
    inputs.push(("nothing".into(), Vec::new(), Vec::new()));
    for (name, positions, indices) in &inputs {
        for (c, config) in configs.iter().enumerate() {
            let context = format!("{name} config {c}");
            let built = MeshletMesh::build(&MeshInput::new(positions, indices), config)
                .unwrap_or_else(|e| panic!("{context}: {e}"));
            assert_sane(&built, config, &context);
            assert_eq!(
                built.stats.source_triangles + built.stats.degenerate_triangles,
                indices.len() / 3
            );
            for threshold in [0.0, 1.0, f32::INFINITY, f32::NAN, -1.0] {
                for eye in [
                    Vector3::ZERO,
                    Vector3::new(f32::MAX, 0.0, 0.0),
                    Vector3::new(f32::NAN, 0.0, 0.0),
                    Vector3::new(f32::INFINITY, 1.0, 1.0),
                ] {
                    let view = View::perspective(eye, 1.0, 1080.0, 0.0, threshold);
                    let cut = built.select(&view);
                    assert!(
                        built.indices(&cut).len() / 3 <= built.stats.source_triangles,
                        "{context}: more drawn than the source has"
                    );
                    for m in &built.meshlets {
                        let _ = view.projected_error(&m.lod_bounds());
                        let _ = m.faces_away(eye);
                    }
                }
            }
            // Zero tolerance from anywhere finite draws every source triangle
            // that has not been simplified at no cost.
            let cut = built.select(&View::orthographic(Vector3::ZERO, 1.0, 1.0, 0.0));
            assert_eq!(
                cut.is_empty(),
                built.meshlets.is_empty(),
                "{context}: a zero threshold drew nothing"
            );
        }
    }
}

/// The accessors are safe on records a caller filled in by hand, or read
/// back from a file: offsets and counts that point nowhere give nothing.
#[test]
fn accessors_ignore_records_that_point_outside_the_arrays() {
    let (ball, _) = seamed_ball(4);
    let mut built = build(&ball, &BuildConfig::default());
    built.meshlets[0].vertex_offset = u32::MAX;
    built.meshlets[0].vertex_count = u32::MAX;
    built.meshlets[0].triangle_offset = u32::MAX;
    built.meshlets[0].triangle_count = u32::MAX;
    assert!(built.meshlet_vertices(0).is_empty());
    assert!(built.meshlet_micro_indices(0).is_empty());
    assert_eq!(built.meshlet_triangles(0).count(), 0);
    assert!(built.meshlet_vertices(usize::MAX).is_empty());
    assert!(built.indices(&[0, u32::MAX]).is_empty());
    built.micro_indices.iter_mut().for_each(|k| *k = 255);
    assert_eq!(built.meshlet_triangles(1).count(), 0);
}

#[test]
fn bad_input_is_an_error_and_never_a_panic() {
    let p = [[0.0f32; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
    let c = BuildConfig::default();
    let build = |positions: &[[f32; 3]], indices: &[u32], config: &BuildConfig| {
        MeshletMesh::build(&MeshInput::new(positions, indices), config).map(|_| ())
    };
    assert_eq!(
        build(&p, &[0, 1], &c),
        Err(BuildError::IndexCount { len: 2 })
    );
    assert_eq!(
        build(&p, &[0, 1, 3], &c),
        Err(BuildError::IndexOutOfRange {
            at: 2,
            index: 3,
            vertices: 3
        })
    );
    assert_eq!(
        build(&[], &[0, 0, 0], &c),
        Err(BuildError::IndexOutOfRange {
            at: 0,
            index: 0,
            vertices: 0
        })
    );
    let bad = [[0.0f32; 3], [f32::NAN, 0.0, 0.0], [0.0, f32::INFINITY, 0.0]];
    assert_eq!(
        build(&bad, &[0, 1, 2], &c),
        Err(BuildError::NonFinitePosition { vertex: 1 })
    );
    let input = MeshInput::new(&p, &[0, 1, 2]);
    assert_eq!(
        MeshletMesh::build(&input.with_attributes(&[], 0), &c).map(|_| ()),
        Err(BuildError::AttributeStride)
    );
    assert_eq!(
        MeshletMesh::build(&input.with_attributes(&[0.0; 5], 2), &c).map(|_| ()),
        Err(BuildError::AttributeLength {
            expected: 6,
            found: 5
        })
    );
    assert_eq!(
        MeshletMesh::build(&input.with_attributes(&[0.0; 5], usize::MAX), &c).map(|_| ()),
        Err(BuildError::TooLarge)
    );
    for (field, config) in [
        (
            "max_vertices",
            BuildConfig {
                max_vertices: 2,
                ..c
            },
        ),
        (
            "max_vertices",
            BuildConfig {
                max_vertices: 257,
                ..c
            },
        ),
        (
            "max_triangles",
            BuildConfig {
                max_triangles: 0,
                ..c
            },
        ),
        ("group_size", BuildConfig { group_size: 1, ..c }),
        (
            "simplify_ratio",
            BuildConfig {
                simplify_ratio: f32::NAN,
                ..c
            },
        ),
        (
            "simplify_ratio",
            BuildConfig {
                simplify_ratio: 1.0,
                ..c
            },
        ),
        (
            "min_free_kept",
            BuildConfig {
                min_free_kept: 1.0,
                ..c
            },
        ),
        (
            "min_free_kept",
            BuildConfig {
                min_free_kept: f32::NAN,
                ..c
            },
        ),
        ("max_kept", BuildConfig { max_kept: 0.4, ..c }),
        (
            "max_kept",
            BuildConfig {
                max_kept: f32::NAN,
                ..c
            },
        ),
        (
            "cone_weight",
            BuildConfig {
                cone_weight: f32::INFINITY,
                ..c
            },
        ),
        (
            "cone_weight",
            BuildConfig {
                cone_weight: -1.0,
                ..c
            },
        ),
    ] {
        let e = build(&p, &[0, 1, 2], &config).unwrap_err();
        assert_eq!(e, BuildError::InvalidConfig { field });
        assert!(e.to_string().contains(field));
    }
}
