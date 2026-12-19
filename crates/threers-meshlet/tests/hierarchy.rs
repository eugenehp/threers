//! What a build must produce whatever is drawn from it: level 0 is the
//! source, every meshlet is within its limits, and the errors and spheres
//! are ordered the way selection relies on.

mod common;

use common::{random_views, standard_meshes, TestMesh};
use std::collections::HashMap;
use std::sync::OnceLock;
use threers_meshlet::{
    BuildConfig, BuildError, LodBounds, MeshInput, Meshlet, MeshletMesh, MESHLET_WORDS,
};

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

/// A triangle with its lowest index first, keeping its winding.
fn canonical(t: [u32; 3]) -> [u32; 3] {
    let k = (0..3).min_by_key(|&k| t[k]).unwrap();
    [t[k], t[(k + 1) % 3], t[(k + 2) % 3]]
}

#[test]
fn level_zero_is_exactly_the_source_triangles() {
    for (mesh, built) in built() {
        let mut want: HashMap<[u32; 3], i32> = HashMap::new();
        for t in mesh.indices.as_chunks::<3>().0 {
            *want.entry(canonical([t[0], t[1], t[2]])).or_insert(0) += 1;
        }
        let mut count = 0;
        for (i, m) in built.meshlets.iter().enumerate() {
            if m.lod == 0 {
                for t in built.meshlet_triangles(i) {
                    count += 1;
                    let left = want.get_mut(&canonical(t)).unwrap_or_else(|| {
                        panic!("{}: level 0 has a triangle the source lacks", mesh.name)
                    });
                    *left -= 1;
                }
            }
        }
        assert_eq!(count, mesh.triangle_count(), "{}", mesh.name);
        assert!(
            want.values().all(|&n| n == 0),
            "{}: a source triangle is missing or doubled",
            mesh.name
        );
        assert_eq!(built.stats.source_triangles, mesh.triangle_count());
        assert_eq!(built.stats.degenerate_triangles, 0);
    }
}

#[test]
fn every_meshlet_is_within_limits_and_addresses_its_own_data() {
    for (mesh, built) in built() {
        let mut vertex_end = 0;
        let mut micro_end = 0;
        for (i, m) in built.meshlets.iter().enumerate() {
            assert!(
                m.vertex_count >= 3 && m.vertex_count <= 64,
                "{}: {} vertices",
                mesh.name,
                m.vertex_count
            );
            assert!(
                m.triangle_count >= 1 && m.triangle_count <= 124,
                "{}: {} triangles",
                mesh.name,
                m.triangle_count
            );
            // Laid out end to end, in order, with nothing shared or skipped.
            assert_eq!(m.vertex_offset, vertex_end);
            assert_eq!(m.triangle_offset, micro_end);
            vertex_end += m.vertex_count;
            micro_end += 3 * m.triangle_count;
            let vertices = built.meshlet_vertices(i);
            let mut used = vec![false; vertices.len()];
            for &b in built.meshlet_micro_indices(i) {
                assert!(
                    (b as u32) < m.vertex_count,
                    "micro-index past the meshlet's vertices"
                );
                used[b as usize] = true;
            }
            assert!(
                used.iter().all(|&u| u),
                "{}: a meshlet lists a vertex it never uses",
                mesh.name
            );
            let mut distinct = vertices.to_vec();
            distinct.sort_unstable();
            distinct.dedup();
            assert_eq!(
                distinct.len(),
                vertices.len(),
                "a meshlet lists a vertex twice"
            );
            for (k, &v) in vertices.iter().enumerate() {
                assert_eq!(
                    built.positions[m.vertex_offset as usize + k],
                    mesh.positions[v as usize]
                );
            }
            for t in built.meshlet_triangles(i) {
                assert!(
                    t[0] != t[1] && t[1] != t[2] && t[2] != t[0],
                    "degenerate triangle in a meshlet"
                );
            }
        }
        assert_eq!(vertex_end as usize, built.vertices.len());
        assert_eq!(micro_end as usize, built.micro_indices.len());
        assert_eq!(built.positions.len(), built.vertices.len());
        assert!(built.attributes.is_empty() && built.attribute_stride == 0);
    }
}

fn contains(outer: &LodBounds, inner: &LodBounds) -> bool {
    let d: f64 = (0..3)
        .map(|k| (outer.center[k] as f64 - inner.center[k] as f64).powi(2))
        .sum::<f64>()
        .sqrt();
    d + inner.radius as f64 <= outer.radius as f64
}

/// The ordering that makes a per-meshlet test add up to a consistent cut.
#[test]
fn errors_and_spheres_are_monotonic_up_the_hierarchy() {
    for (mesh, built) in built() {
        let mut produced: HashMap<u32, LodBounds> = HashMap::new();
        let mut consumed: HashMap<u32, LodBounds> = HashMap::new();
        let mut roots = 0;
        for m in &built.meshlets {
            let (own, parent) = (m.lod_bounds(), m.parent_lod_bounds());
            assert!(own.error >= 0.0 && own.error.is_finite());
            assert!(
                parent.error >= own.error,
                "{}: a parent with less error than its child",
                mesh.name
            );
            assert!(
                contains(&parent, &own),
                "{}: a parent sphere that does not contain its child's",
                mesh.name
            );
            // Level 0 is the source; everything else was made by a group.
            assert_eq!(m.lod == 0, m.group == u32::MAX);
            assert_eq!(
                m.lod == 0,
                own.error == 0.0 && m.lod_center == m.center && m.lod_radius == m.radius
            );
            if m.group != u32::MAX {
                // Every meshlet a group made carries the same bounds...
                assert_eq!(*produced.entry(m.group).or_insert(own), own);
            }
            if m.parent_group == u32::MAX {
                roots += 1;
                assert_eq!(parent.error, f32::INFINITY);
            } else {
                // ...and every meshlet it consumed carries them as its parent's.
                assert_eq!(*consumed.entry(m.parent_group).or_insert(parent), parent);
            }
        }
        assert_eq!(roots, built.stats.root_meshlets);
        assert_eq!(produced.len(), built.stats.groups);
        assert_eq!(consumed.len(), built.stats.groups);
        for (group, bounds) in &produced {
            assert_eq!(
                consumed.get(group),
                Some(bounds),
                "{}: a group's two sides disagree",
                mesh.name
            );
        }
        // Each of these meshes is one connected piece and comes down to one
        // meshlet, in about log2 of the leaf count levels.
        assert_eq!(built.stats.root_meshlets, 1, "{}", mesh.name);
        let leaves = built.stats.leaf_meshlets as f64;
        assert!(
            (built.stats.levels as f64) <= 2.0 * leaves.log2() + 2.0,
            "{}: {} levels",
            mesh.name,
            built.stats.levels
        );
        // And the hierarchy is not much bigger than its leaves: halving the
        // triangles at each level would make it twice as big in all.
        assert!(
            built.meshlets.len() <= 3 * built.stats.leaf_meshlets,
            "{}: {} meshlets over {} leaves",
            mesh.name,
            built.meshlets.len(),
            built.stats.leaf_meshlets
        );
    }
}

/// For every view, if a meshlet's parent is acceptable then so is the
/// meshlet. This is the property selection needs, checked on the predicate
/// itself rather than on the numbers that are meant to guarantee it.
#[test]
fn acceptance_is_monotonic_for_random_views() {
    let views = random_views(400, 99);
    for (mesh, built) in built() {
        // Also from eyes placed exactly on sphere centres and surfaces,
        // where the distance to the sphere is zero or changes sign.
        let mut views = views.clone();
        for m in built.meshlets.iter().step_by(7) {
            let mut v = views[0];
            v.eye = threers_math::Vector3::new(
                m.parent_center[0],
                m.parent_center[1],
                m.parent_center[2],
            );
            views.push(v);
            v.eye.x += m.parent_radius;
            views.push(v);
        }
        for view in &views {
            for m in &built.meshlets {
                if view.accepts(&m.parent_lod_bounds()) {
                    assert!(
                        view.accepts(&m.lod_bounds()),
                        "{}: parent acceptable, child not, for {view:?}",
                        mesh.name
                    );
                }
            }
        }
    }
}

#[test]
fn the_result_does_not_depend_on_the_thread_count() {
    let mesh = common::torus(48, 24, 1.0, 0.4);
    let input = MeshInput::new(&mesh.positions, &mesh.indices);
    let one = MeshletMesh::build(
        &input,
        &BuildConfig {
            threads: 1,
            ..BuildConfig::default()
        },
    )
    .unwrap();
    let five = MeshletMesh::build(
        &input,
        &BuildConfig {
            threads: 5,
            ..BuildConfig::default()
        },
    )
    .unwrap();
    assert!(one.stats.levels > 2);
    assert_eq!(one, five);
}

#[test]
fn records_survive_the_trip_through_words_and_bytes() {
    let (_, built) = &built()[0];
    let words = built.meshlet_words();
    let bytes = built.meshlet_bytes();
    assert_eq!(std::mem::size_of::<Meshlet>(), 4 * MESHLET_WORDS);
    assert_eq!(words.len(), built.meshlets.len() * MESHLET_WORDS);
    assert_eq!(bytes.len(), words.len() * 4);
    for (i, m) in built.meshlets.iter().enumerate() {
        let mut w = [0u32; MESHLET_WORDS];
        for (k, slot) in w.iter_mut().enumerate() {
            let at = 4 * (i * MESHLET_WORDS + k);
            *slot = u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
            assert_eq!(*slot, words[i * MESHLET_WORDS + k]);
        }
        // Compared as bits: the root's parent error is infinite and would
        // still compare equal, but a NaN anywhere would not, and should not
        // be there.
        let back = Meshlet::from_words(&w);
        assert_eq!(back, *m);
        // The fields are where the documentation says they are.
        assert_eq!(f32::from_bits(w[3]), m.radius);
        assert_eq!(w[11], m.lod);
        assert_eq!(f32::from_bits(w[20]), m.error);
        assert_eq!(w[25], m.triangle_count);
    }
    let packed = built.micro_index_words();
    assert_eq!(packed.len(), built.micro_indices.len().div_ceil(4));
    for (b, &byte) in built.micro_indices.iter().enumerate() {
        assert_eq!(((packed[b / 4] >> (8 * (b % 4))) & 0xff) as u8, byte);
    }
}

#[test]
fn malformed_input_is_refused_with_a_reason() {
    let positions = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
    let config = BuildConfig::default();
    let build = |input: MeshInput<'_>| MeshletMesh::build(&input, &config);
    assert_eq!(
        build(MeshInput::new(&positions, &[0, 1])),
        Err(BuildError::IndexCount { len: 2 })
    );
    assert_eq!(
        build(MeshInput::new(&positions, &[0, 1, 3])),
        Err(BuildError::IndexOutOfRange {
            at: 2,
            index: 3,
            vertices: 3
        })
    );
    let bad = [[0.0, 0.0, 0.0], [f32::NAN, 0.0, 0.0], [0.0, 1.0, 0.0]];
    assert_eq!(
        build(MeshInput::new(&bad, &[0, 1, 2])),
        Err(BuildError::NonFinitePosition { vertex: 1 })
    );
    // An unused vertex may hold anything.
    let unused = [
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [f32::INFINITY, 0.0, 0.0],
    ];
    assert!(build(MeshInput::new(&unused, &[0, 1, 2])).is_ok());
    assert_eq!(
        build(MeshInput::new(&positions, &[0, 1, 2]).with_attributes(&[0.0; 5], 2)),
        Err(BuildError::AttributeLength {
            expected: 6,
            found: 5
        })
    );
    assert_eq!(
        build(MeshInput::new(&positions, &[0, 1, 2]).with_attributes(&[], 0)),
        Err(BuildError::AttributeStride)
    );
    for (field, config) in [
        (
            "max_vertices",
            BuildConfig {
                max_vertices: 257,
                ..config
            },
        ),
        (
            "max_vertices",
            BuildConfig {
                max_vertices: 2,
                ..config
            },
        ),
        (
            "max_triangles",
            BuildConfig {
                max_triangles: 0,
                ..config
            },
        ),
        (
            "group_size",
            BuildConfig {
                group_size: 1,
                ..config
            },
        ),
        (
            "simplify_ratio",
            BuildConfig {
                simplify_ratio: 1.0,
                ..config
            },
        ),
        (
            "simplify_ratio",
            BuildConfig {
                simplify_ratio: f32::NAN,
                ..config
            },
        ),
        (
            "min_free_kept",
            BuildConfig {
                min_free_kept: 1.0,
                ..config
            },
        ),
        (
            "max_kept",
            BuildConfig {
                max_kept: 0.2,
                ..config
            },
        ),
        (
            "cone_weight",
            BuildConfig {
                cone_weight: -1.0,
                ..config
            },
        ),
    ] {
        let got = MeshletMesh::build(&MeshInput::new(&positions, &[0, 1, 2]), &config);
        assert_eq!(got, Err(BuildError::InvalidConfig { field }));
    }
    let error: Box<dyn std::error::Error> = Box::new(BuildError::IndexCount { len: 2 });
    assert!(error.to_string().contains("multiple of three"));
}

#[test]
fn empty_and_tiny_meshes_build() {
    let config = BuildConfig::default();
    let empty = MeshletMesh::build(&MeshInput::new(&[], &[]), &config).unwrap();
    assert!(empty.meshlets.is_empty() && empty.vertices.is_empty() && empty.stats.levels == 0);

    let positions = [
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0],
    ];
    // One real triangle, one with a repeated index, one whose two corners
    // are different vertices at the same place.
    let one = MeshletMesh::build(
        &MeshInput::new(&positions, &[0, 1, 2, 1, 1, 2, 0, 3, 2]),
        &config,
    )
    .unwrap();
    assert_eq!(one.meshlets.len(), 1);
    assert_eq!(one.stats.degenerate_triangles, 2);
    assert_eq!(
        one.meshlet_triangles(0).collect::<Vec<_>>(),
        vec![[0, 1, 2]]
    );
    assert_eq!(one.meshlets[0].parent_error, f32::INFINITY);
    assert_eq!(one.meshlet_triangles(5).count(), 0);
}

/// Other limits than the defaults are honoured too, down to meshlets of a
/// few triangles and up to the most a byte can index.
#[test]
fn other_limits_are_honoured() {
    let mesh = common::sphere(24, 32);
    let input = MeshInput::new(&mesh.positions, &mesh.indices);
    for (max_vertices, max_triangles, group_size) in [(8, 6, 2), (32, 40, 6), (256, 400, 4)] {
        let config = BuildConfig {
            max_vertices,
            max_triangles,
            group_size,
            ..BuildConfig::default()
        };
        let built = MeshletMesh::build(&input, &config).unwrap();
        for m in &built.meshlets {
            assert!(
                m.vertex_count as usize <= max_vertices
                    && m.triangle_count as usize <= max_triangles
            );
        }
        let level0: u32 = built
            .meshlets
            .iter()
            .filter(|m| m.lod == 0)
            .map(|m| m.triangle_count)
            .sum();
        assert_eq!(level0 as usize, mesh.triangle_count());
        assert!(built.stats.levels > 1);
    }
}
