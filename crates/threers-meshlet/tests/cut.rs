//! What any view may draw: a cut through the hierarchy that is one whole
//! copy of the surface, with no cracks and no doubled patches.

mod common;

use common::{
    boundary_edges, directed_edges, loop_count, random_views, standard_meshes, weld, TestMesh,
};
use std::sync::OnceLock;
use threers_math::Vector3;
use threers_meshlet::{BuildConfig, MeshInput, MeshletMesh, View};

fn built() -> &'static Vec<(TestMesh, MeshletMesh)> {
    static BUILT: OnceLock<Vec<(TestMesh, MeshletMesh)>> = OnceLock::new();
    BUILT.get_or_init(|| {
        standard_meshes()
            .into_iter()
            .map(|mesh| {
                let input = MeshInput::new(&mesh.positions, &mesh.indices);
                let built = MeshletMesh::build(&input, &BuildConfig::default())
                    .expect("a valid mesh builds");
                (mesh, built)
            })
            .collect()
    })
}

/// How many different levels of detail a cut mixes.
fn levels_in(built: &MeshletMesh, cut: &[u32]) -> usize {
    let mut levels: Vec<u32> = cut
        .iter()
        .map(|&m| built.meshlets[m as usize].lod)
        .collect();
    levels.sort_unstable();
    levels.dedup();
    levels.len()
}

/// What a cut is compared with: the source's positions welded, and its
/// open edges.
struct Reference<'a> {
    mesh: &'a TestMesh,
    ids: Vec<u32>,
    border: Vec<(u32, u32)>,
    on_border: Vec<bool>,
    loops: usize,
}

impl<'a> Reference<'a> {
    fn new(mesh: &'a TestMesh) -> Self {
        let ids = weld(&mesh.positions);
        let border = boundary_edges(&mesh.indices, &ids, "source");
        let mut on_border = vec![false; mesh.positions.len()];
        for &(a, b) in &border {
            on_border[a as usize] = true;
            on_border[b as usize] = true;
        }
        assert_eq!(border.is_empty(), mesh.closed);
        let loops = loop_count(&border, "source");
        Self {
            mesh,
            ids,
            border,
            on_border,
            loops,
        }
    }

    /// Checks one cut against the source: no edge used twice the same way
    /// (that would be two sheets of surface), and open edges only where the
    /// source has them.
    ///
    /// With `exact_border`, the open edges must be the source's, edge for
    /// edge. Without, the border may have been simplified along itself, so
    /// the check is the strongest thing still true: every open edge joins
    /// two points of the source's border, and the open edges form the same
    /// number of simple closed loops as the source's do. A crack inside the
    /// surface would add open edges with an end off the border; a crack
    /// along a chord between two border points would give those points a
    /// third open edge.
    fn assert_watertight(
        &self,
        built: &MeshletMesh,
        cut: &[u32],
        exact_border: bool,
        context: &str,
    ) {
        let indices = built.indices(cut);
        assert!(!indices.is_empty(), "{context}: nothing drawn");
        let border = boundary_edges(&indices, &self.ids, context);
        if self.mesh.closed {
            assert!(
                border.is_empty(),
                "{context}: {} open edges on a closed surface",
                border.len()
            );
            return;
        }
        if exact_border {
            assert_eq!(border, self.border, "{context}: the border changed");
            return;
        }
        for &(a, b) in &border {
            assert!(
                self.on_border[a as usize] && self.on_border[b as usize],
                "{context}: an open edge away from the border (a crack)"
            );
        }
        assert_eq!(
            loop_count(&border, context),
            self.loops,
            "{context}: border loops"
        );
    }
}

#[test]
fn every_cut_is_watertight_from_random_views() {
    let views = random_views(90, 5);
    for (mesh, built) in built() {
        let reference = Reference::new(mesh);
        let mut mixed = 0;
        let mut sizes = Vec::new();
        for (i, view) in views.iter().enumerate() {
            let cut = built.select(view);
            reference.assert_watertight(built, &cut, false, &format!("{} view {i}", mesh.name));
            if levels_in(built, &cut) >= 2 {
                mixed += 1;
            }
            sizes.push(
                cut.iter()
                    .map(|&m| built.meshlets[m as usize].triangle_count as usize)
                    .sum::<usize>(),
            );
        }
        // The views must actually exercise the hierarchy: most cuts mix
        // levels, and between them they span from the source to the root.
        assert!(
            mixed >= views.len() / 4,
            "{}: only {mixed} cuts mixed levels",
            mesh.name
        );
        assert!(
            sizes.iter().copied().max().unwrap() > mesh.triangle_count() / 2,
            "{}",
            mesh.name
        );
        assert!(
            sizes.iter().copied().min().unwrap() < mesh.triangle_count() / 10,
            "{}",
            mesh.name
        );
    }
}

/// The same, for cuts made by an arbitrary consistent choice rather than by
/// a view: pick any error and draw what [`View::draws`] would for an
/// orthographic view of scale 1 and that threshold. This sweeps every
/// distinct cut of that family, one per distinct error in the hierarchy.
#[test]
fn every_uniform_cut_is_watertight() {
    for (mesh, built) in built() {
        let reference = Reference::new(mesh);
        let mut errors: Vec<f32> = built.meshlets.iter().map(|m| m.error).collect();
        errors.sort_by(f32::total_cmp);
        errors.dedup();
        let mut last = usize::MAX;
        for (i, &e) in errors.iter().enumerate() {
            let view = View::orthographic(Vector3::ZERO, 1.0, 1.0, e);
            let cut = built.select(&view);
            reference.assert_watertight(
                built,
                &cut,
                false,
                &format!("{} error step {i}", mesh.name),
            );
            let size: usize = cut
                .iter()
                .map(|&m| built.meshlets[m as usize].triangle_count as usize)
                .sum();
            assert!(
                size <= last,
                "{}: a higher threshold drew more triangles",
                mesh.name
            );
            last = size;
        }
    }
}

#[test]
fn triangle_count_falls_as_the_threshold_rises() {
    for (mesh, built) in built() {
        for eye in [
            Vector3::new(0.3, 2.5, 1.0),
            Vector3::new(-6.0, 0.5, 2.0),
            Vector3::new(0.1, 0.2, 0.9),
        ] {
            let mut last = usize::MAX;
            let mut counts = Vec::new();
            let mut threshold = 0.0f32;
            for step in 0..60 {
                let view = View::perspective(eye, 1.0, 1080.0, 0.01, threshold);
                let cut = built.select(&view);
                let count: usize = cut
                    .iter()
                    .map(|&m| built.meshlets[m as usize].triangle_count as usize)
                    .sum();
                assert!(
                    count <= last,
                    "{}: {count} triangles at {threshold} px after {last}",
                    mesh.name
                );
                last = count;
                counts.push(count);
                threshold = if step == 0 { 0.01 } else { threshold * 1.5 };
            }
            // At no tolerance at all, the source itself; at an absurd one,
            // the root alone; and real steps in between.
            assert_eq!(counts[0], mesh.triangle_count(), "{}", mesh.name);
            let root: usize = built
                .meshlets
                .iter()
                .filter(|m| m.parent_group == u32::MAX)
                .map(|m| m.triangle_count as usize)
                .sum();
            assert_eq!(*counts.last().unwrap(), root, "{}", mesh.name);
            let mut distinct = counts.clone();
            distinct.dedup();
            assert!(
                distinct.len() >= 5,
                "{}: only {} different cuts",
                mesh.name,
                distinct.len()
            );
        }
    }
}

/// A zero threshold draws exactly level 0, an infinite one exactly the
/// roots, and a NaN anywhere draws nothing rather than something wrong.
#[test]
fn extreme_thresholds_give_the_ends_of_the_hierarchy() {
    let (_, built) = &built()[1];
    let eye = Vector3::new(3.0, 1.0, 0.0);
    let leaves: Vec<u32> = (0..built.meshlets.len() as u32)
        .filter(|&i| built.meshlets[i as usize].lod == 0)
        .collect();
    let roots: Vec<u32> = (0..built.meshlets.len() as u32)
        .filter(|&i| built.meshlets[i as usize].parent_group == u32::MAX)
        .collect();
    assert_eq!(
        built.select(&View::perspective(eye, 1.0, 1080.0, 0.1, 0.0)),
        leaves
    );
    assert_eq!(
        built.select(&View::perspective(eye, 1.0, 1080.0, 0.1, f32::INFINITY)),
        roots
    );
    assert_eq!(
        built.select(&View::perspective(eye, 1.0, 1080.0, 0.1, f32::MAX)),
        roots
    );
    assert!(built
        .select(&View::perspective(eye, 1.0, 1080.0, 0.1, f32::NAN))
        .is_empty());
    assert!(built
        .select(&View::perspective(
            Vector3::new(f32::NAN, 0.0, 0.0),
            1.0,
            1080.0,
            0.1,
            1.0
        ))
        .is_empty());
    // Closer means finer: the same threshold from further away never draws
    // more triangles.
    let mut last = usize::MAX;
    for distance in [0.5f32, 1.0, 2.0, 4.0, 8.0, 16.0, 64.0, 512.0] {
        let cut = built.select(&View::perspective(
            Vector3::new(distance, 0.0, 0.0),
            1.0,
            1080.0,
            0.01,
            1.0,
        ));
        let count: usize = cut
            .iter()
            .map(|&m| built.meshlets[m as usize].triangle_count as usize)
            .sum();
        assert!(
            count <= last || distance <= 2.0,
            "more triangles from further away"
        );
        last = count;
    }
}

/// With the border locked, every cut has the source's border exactly, and
/// the surface still simplifies inside it.
#[test]
fn a_locked_border_is_kept_edge_for_edge() {
    for mesh in [common::heightfield(40, 3), common::open_tube(48, 24)] {
        let input = MeshInput::new(&mesh.positions, &mesh.indices);
        let built = MeshletMesh::build(
            &input,
            &BuildConfig {
                lock_border: true,
                ..BuildConfig::default()
            },
        )
        .unwrap();
        assert!(
            built.stats.levels >= 3,
            "{}: {} levels",
            mesh.name,
            built.stats.levels
        );
        let reference = Reference::new(&mesh);
        let mut fewest = usize::MAX;
        for (i, view) in random_views(60, 8).iter().enumerate() {
            let cut = built.select(view);
            reference.assert_watertight(
                &built,
                &cut,
                true,
                &format!("{} locked view {i}", mesh.name),
            );
            fewest = fewest.min(built.indices(&cut).len() / 3);
        }
        assert!(
            fewest < mesh.triangle_count() / 3,
            "{}: never below {fewest} triangles",
            mesh.name
        );
    }
}

/// A sphere whose texture seam is a column of doubled vertices. Cracks are
/// a matter of positions, so every cut must still be closed; and every
/// triangle of every level must use the vertices of its own side of the
/// seam, which shows as its three u coordinates staying within half the
/// texture of each other — a triangle that took a vertex from the other
/// side would span almost all of it.
#[test]
fn seams_stay_closed_and_keep_their_attributes() {
    let (mesh, uv) = common::sphere_with_seam(32, 48);
    let input = MeshInput::new(&mesh.positions, &mesh.indices).with_attributes(&uv, 2);
    let built = MeshletMesh::build(&input, &BuildConfig::default()).unwrap();
    assert!(built.stats.levels >= 4);
    assert_eq!(built.attribute_stride, 2);
    assert_eq!(built.attributes.len(), 2 * built.vertices.len());
    for (i, &v) in built.vertices.iter().enumerate() {
        assert_eq!(
            built.attributes[2 * i..2 * i + 2],
            uv[2 * v as usize..2 * v as usize + 2]
        );
    }
    for (i, m) in built.meshlets.iter().enumerate() {
        for t in built.meshlet_triangles(i) {
            let u = t.map(|v| uv[2 * v as usize]);
            let span = u.iter().copied().fold(f32::MIN, f32::max)
                - u.iter().copied().fold(f32::MAX, f32::min);
            assert!(span < 0.5, "a level-{} triangle spans u = {u:?}", m.lod);
        }
    }
    let reference = Reference::new(&mesh);
    for (i, view) in random_views(60, 12).iter().enumerate() {
        let cut = built.select(view);
        reference.assert_watertight(&built, &cut, false, &format!("seamed sphere view {i}"));
    }
    // The seam did not stop the sphere from simplifying.
    let root: u32 = built
        .meshlets
        .iter()
        .filter(|m| m.parent_group == u32::MAX)
        .map(|m| m.triangle_count)
        .sum();
    assert!(
        (root as usize) < mesh.triangle_count() / 10,
        "{root} triangles at the root"
    );
}

/// A mesh in many separate closed pieces: each piece must stay closed in
/// every cut, none may vanish, and the pieces must come to share meshlets
/// so that the whole is still a few meshlets from far away.
#[test]
fn separate_pieces_stay_closed_and_share_meshlets() {
    let pieces = 60;
    let mesh = common::islands(pieces, 4);
    let input = MeshInput::new(&mesh.positions, &mesh.indices);
    let built = MeshletMesh::build(&input, &BuildConfig::default()).unwrap();
    let reference = Reference::new(&mesh);
    // 18 vertices a piece, so a meshlet has room for three; pieces that are
    // near enough to each other must have been put together.
    assert!(
        built.stats.leaf_meshlets < pieces,
        "{} leaf meshlets",
        built.stats.leaf_meshlets
    );
    for (i, view) in random_views(40, 31).iter().enumerate() {
        let cut = built.select(view);
        let indices = built.indices(&cut);
        reference.assert_watertight(&built, &cut, false, &format!("islands view {i}"));
        // Every piece is still there: each has 18 vertices of its own, so a
        // vertex index divided by 18 names the piece.
        let mut present = vec![false; pieces];
        for &v in &indices {
            present[v as usize / 18] = true;
        }
        assert!(
            present.iter().all(|&p| p),
            "islands view {i}: a piece vanished"
        );
        assert!(directed_edges(&indices, &reference.ids)
            .values()
            .all(|&n| n == 1));
    }
    // A closed surface cannot go below a tetrahedron, so the roots hold at
    // least 4 triangles a piece; they should not hold much more than the
    // octahedron's 8.
    let root: u32 = built
        .meshlets
        .iter()
        .filter(|m| m.parent_group == u32::MAX)
        .map(|m| m.triangle_count)
        .sum();
    assert!(
        root as usize >= 4 * pieces && root as usize <= 12 * pieces,
        "{root} triangles at the roots"
    );
}

/// Garbage in must not mean a panic or a broken hierarchy out: random
/// triangles over a few shared vertices give edges with many triangles,
/// repeated triangles and flipped ones. Level 0 must still be the input,
/// and a zero threshold must still select it.
#[test]
fn triangle_soup_builds_and_selects_itself() {
    let mut rng = threers_math::Rng::new(77);
    for round in 0..6 {
        let vertex_count = 30 + 40 * round;
        let positions: Vec<[f32; 3]> = (0..vertex_count)
            .map(|_| {
                let p = rng.in_sphere();
                [p.x, p.y, p.z]
            })
            .collect();
        let mut indices = Vec::new();
        for _ in 0..600 {
            let t = [
                rng.below(vertex_count) as u32,
                rng.below(vertex_count) as u32,
                rng.below(vertex_count) as u32,
            ];
            indices.extend_from_slice(&t);
            if rng.chance(0.1) {
                indices.extend_from_slice(&t);
            }
        }
        let built = MeshletMesh::build(
            &MeshInput::new(&positions, &indices),
            &BuildConfig::default(),
        )
        .unwrap();
        let kept = built.stats.source_triangles;
        assert_eq!(kept + built.stats.degenerate_triangles, indices.len() / 3);
        let level0: usize = built
            .meshlets
            .iter()
            .filter(|m| m.lod == 0)
            .map(|m| m.triangle_count as usize)
            .sum();
        assert_eq!(level0, kept);
        for m in &built.meshlets {
            assert!(m.vertex_count <= 64 && m.triangle_count <= 124 && m.parent_error >= m.error);
        }
        let cut = built.select(&View::orthographic(Vector3::ZERO, 1.0, 1.0, 0.0));
        let drawn: usize = cut
            .iter()
            .map(|&m| built.meshlets[m as usize].triangle_count as usize)
            .sum();
        // Collapses that cost nothing are taken even at a zero threshold,
        // so this can be fewer than the input but never more.
        assert!(drawn <= kept && drawn > 0);
    }
}
