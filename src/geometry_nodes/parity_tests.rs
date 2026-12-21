//! Tests for the topology, function and element nodes from Blender's
//! catalogue (`topology`, `functions`, `elements`): each checked against a
//! property it must have or a brute-force answer, not against itself.

use super::field::{CurveContext, Field, MeshContext, PointContext};
use super::functions::{
    self, Blend, BoolOp, CompareOp, CompareType, Function, MapInterp, Metric, NoiseType, TexOut,
    VectorMode, VoronoiFeature,
};
use super::geometry::{Column, Curves, Domain, Geometry, Mesh, Value};
use super::topology::{self, Topology};
use super::{elements, nodes, NodeTree};
use crate::math::Vector3;
use std::sync::Arc;

fn a(f: Field) -> Arc<Field> {
    Arc::new(f)
}

fn mesh(g: &Geometry) -> &Mesh {
    g.mesh.as_ref().expect("a mesh")
}

fn on(m: &Mesh, d: Domain, f: &Field) -> Vec<Value> {
    f.evaluate(&MeshContext { mesh: m, domain: d })
}

fn ints(v: Vec<Value>) -> Vec<i32> {
    v.iter().map(|x| x.as_int()).collect()
}

fn floats(v: Vec<Value>) -> Vec<f32> {
    v.iter().map(|x| x.as_float()).collect()
}

fn bools(v: Vec<Value>) -> Vec<bool> {
    v.iter().map(|x| x.as_bool()).collect()
}

fn t(x: Topology) -> Field {
    Field::topology(x)
}

/// Every corner found again through its face: Face of Corner, Index in
/// Face, Corners of Face (ordered by index) give it back; Vertex of Corner
/// is its point; the next and previous edges join the right points, and
/// each corner's previous edge is the next edge of the corner before.
#[test]
fn corner_lookups_agree_with_the_mesh() {
    let g = nodes::subdivide_mesh(&nodes::mesh_cube(Vector3::ONE), 1);
    let m = mesh(&g);
    let corners = m.corner_verts.len();
    let face = ints(on(
        m,
        Domain::Corner,
        &t(Topology::FaceOfCorner {
            corner: a(Field::Index),
            index_in_face: false,
        }),
    ));
    let at = ints(on(
        m,
        Domain::Corner,
        &t(Topology::FaceOfCorner {
            corner: a(Field::Index),
            index_in_face: true,
        }),
    ));
    for c in 0..corners {
        assert!(m.corner_range(face[c] as usize).contains(&c), "corner {c}");
        assert_eq!(m.corner_range(face[c] as usize).start + at[c] as usize, c);
    }
    let face_f = Field::topology(Topology::FaceOfCorner {
        corner: a(Field::Index),
        index_in_face: false,
    });
    let k_f = Field::topology(Topology::FaceOfCorner {
        corner: a(Field::Index),
        index_in_face: true,
    });
    let again = ints(on(
        m,
        Domain::Corner,
        &t(Topology::CornersOfFace {
            face: a(face_f),
            weights: a(Field::Index),
            sort_index: a(k_f),
            total: false,
        }),
    ));
    assert_eq!(again, (0..corners as i32).collect::<Vec<_>>());
    let vert = ints(on(
        m,
        Domain::Corner,
        &t(Topology::VertexOfCorner {
            corner: a(Field::Index),
        }),
    ));
    assert_eq!(
        vert,
        m.corner_verts.iter().map(|&v| v as i32).collect::<Vec<_>>()
    );
    let edges = m.edges();
    let next = ints(on(
        m,
        Domain::Corner,
        &t(Topology::EdgesOfCorner {
            corner: a(Field::Index),
            previous: false,
        }),
    ));
    let prev = ints(on(
        m,
        Domain::Corner,
        &t(Topology::EdgesOfCorner {
            corner: a(Field::Index),
            previous: true,
        }),
    ));
    let before = ints(on(
        m,
        Domain::Corner,
        &t(Topology::OffsetCornerInFace {
            corner: a(Field::Index),
            offset: a(Field::from(-1)),
        }),
    ));
    let after = ints(on(
        m,
        Domain::Corner,
        &t(Topology::OffsetCornerInFace {
            corner: a(Field::Index),
            offset: a(Field::from(1)),
        }),
    ));
    for c in 0..corners {
        let (v, w) = (m.corner_verts[c], m.corner_verts[after[c] as usize]);
        assert_eq!(
            edges[next[c] as usize],
            [v.min(w), v.max(w)],
            "next edge of corner {c}"
        );
        assert_eq!(
            prev[c], next[before[c] as usize],
            "previous edge of corner {c}"
        );
        // Offsetting a whole face round comes back.
        let n = m.corner_range(face[c] as usize).len() as i32;
        let round = ints(on(
            m,
            Domain::Corner,
            &t(Topology::OffsetCornerInFace {
                corner: a(Field::from(c as i32)),
                offset: a(Field::from(n)),
            }),
        ));
        assert_eq!(round[0], c as i32);
    }
    // Totals: quads have four corners.
    let total = ints(on(
        m,
        Domain::Face,
        &t(Topology::CornersOfFace {
            face: a(Field::Index),
            weights: a(Field::from(0.0)),
            sort_index: a(Field::from(0)),
            total: true,
        }),
    ));
    assert!(total.iter().all(|&n| n == 4));
}

/// Corners and edges at a point, counted and sorted: on a grid the corner
/// points have two edges and one corner, inner points four of each; the
/// edges come sorted by the weight given, and Sort Index wraps.
#[test]
fn vertex_lookups_count_and_sort() {
    let g = nodes::mesh_grid(2.0, 2.0, 4, 4);
    let m = mesh(&g);
    let point_edges = topology::point_edges(m.positions.len(), &m.edges());
    let total = ints(on(
        m,
        Domain::Point,
        &t(Topology::EdgesOfVertex {
            vertex: a(Field::Index),
            weights: a(Field::from(0.0)),
            sort_index: a(Field::from(0)),
            total: true,
        }),
    ));
    let corners = ints(on(
        m,
        Domain::Point,
        &t(Topology::CornersOfVertex {
            vertex: a(Field::Index),
            weights: a(Field::from(0.0)),
            sort_index: a(Field::from(0)),
            total: true,
        }),
    ));
    for p in 0..m.positions.len() {
        assert_eq!(total[p] as usize, point_edges[p].len());
        assert_eq!(
            corners[p] as usize,
            m.corner_verts.iter().filter(|&&v| v as usize == p).count()
        );
    }
    assert_eq!(total[0], 2);
    assert_eq!(total[5], 4);
    // Longest edge last by weight −length: sort index 0 is the longest… all
    // grid edges are alike, so weight by the edge's other end's x instead.
    let other_x = Field::topology(Topology::EdgeVertices {
        second: true,
        position: true,
    })
    .x();
    let first = ints(on(
        m,
        Domain::Point,
        &t(Topology::EdgesOfVertex {
            vertex: a(Field::Index),
            weights: a(other_x.clone()),
            sort_index: a(Field::from(0)),
            total: false,
        }),
    ));
    // Sort Index wraps: each point's own edge count lands back on 0.
    let count = Field::topology(Topology::EdgesOfVertex {
        vertex: a(Field::Index),
        weights: a(Field::from(0.0)),
        sort_index: a(Field::from(0)),
        total: true,
    });
    let wrapped = ints(on(
        m,
        Domain::Point,
        &t(Topology::EdgesOfVertex {
            vertex: a(Field::Index),
            weights: a(other_x.clone()),
            sort_index: a(count),
            total: false,
        }),
    ));
    let edges = m.edges();
    let xs: Vec<f32> = edges.iter().map(|e| m.positions[e[1] as usize].x).collect();
    for p in 0..m.positions.len() {
        let min = point_edges[p]
            .iter()
            .map(|&e| xs[e])
            .fold(f32::INFINITY, f32::min);
        assert_eq!(xs[first[p] as usize], min, "point {p}");
        assert_eq!(wrapped[p], first[p]);
    }
}

#[test]
fn edge_vertices_read_each_edge() {
    let g = nodes::mesh_cube(Vector3::ONE);
    let m = mesh(&g);
    let edges = m.edges();
    let v1 = ints(on(
        m,
        Domain::Edge,
        &t(Topology::EdgeVertices {
            second: false,
            position: false,
        }),
    ));
    let p2: Vec<Vector3> = on(
        m,
        Domain::Edge,
        &t(Topology::EdgeVertices {
            second: true,
            position: true,
        }),
    )
    .iter()
    .map(|v| v.as_vector())
    .collect();
    assert_eq!(edges.len(), 12);
    for (e, [x, y]) in edges.iter().enumerate() {
        assert_eq!(v1[e] as u32, *x);
        assert_eq!(p2[e], m.positions[*y as usize]);
    }
}

fn two_curves() -> Curves {
    let mut c = Curves::single(
        (0..5).map(|i| Vector3::new(i as f32, 0.0, 0.0)).collect(),
        false,
    );
    c.append(&Curves::single(
        (0..4).map(|i| Vector3::new(0.0, i as f32, 0.0)).collect(),
        true,
    ));
    c
}

/// Points of Curve, Curve of Point, Offset Point in Curve (wrapping only
/// on the cyclic curve) and Endpoint Selection on two curves.
#[test]
fn curve_topology() {
    let c = two_curves();
    let pts = CurveContext {
        curves: &c,
        domain: Domain::Point,
    };
    let crv = CurveContext {
        curves: &c,
        domain: Domain::Curve,
    };
    let total = ints(
        t(Topology::PointsOfCurve {
            curve: a(Field::Index),
            weights: a(Field::from(0.0)),
            sort_index: a(Field::from(0)),
            total: true,
        })
        .evaluate(&crv),
    );
    assert_eq!(total, vec![5, 4]);
    // The last point of each curve: sort by −index.
    let last = ints(
        t(Topology::PointsOfCurve {
            curve: a(Field::Index),
            weights: a(Field::Index.mul(-1.0)),
            sort_index: a(Field::from(0)),
            total: false,
        })
        .evaluate(&crv),
    );
    assert_eq!(last, vec![4, 8]);
    let which = ints(
        t(Topology::CurveOfPoint {
            point: a(Field::Index),
            index_in_curve: false,
        })
        .evaluate(&pts),
    );
    let place = ints(
        t(Topology::CurveOfPoint {
            point: a(Field::Index),
            index_in_curve: true,
        })
        .evaluate(&pts),
    );
    assert_eq!(which, vec![0, 0, 0, 0, 0, 1, 1, 1, 1]);
    assert_eq!(place, vec![0, 1, 2, 3, 4, 0, 1, 2, 3]);
    let step = |o: i32, valid: bool| {
        t(Topology::OffsetPointInCurve {
            point: a(Field::Index),
            offset: a(Field::from(o)),
            valid,
        })
        .evaluate(&pts)
    };
    assert_eq!(
        bools(step(1, true)),
        vec![true, true, true, true, false, true, true, true, true]
    );
    assert_eq!(ints(step(1, false)), vec![1, 2, 3, 4, 4, 6, 7, 8, 5]);
    assert_eq!(ints(step(-1, false))[5], 8);
    let ends = bools(
        t(Topology::EndpointSelection {
            start: a(Field::from(1)),
            end: a(Field::from(2)),
        })
        .evaluate(&pts),
    );
    assert_eq!(
        ends,
        vec![true, false, false, true, true, true, false, true, true]
    );
}

/// Shortest Edge Paths on a grid with unit costs is the Manhattan distance
/// in steps; following Next Vertex Index walks there, Edge Paths to
/// Selection marks those edges and Edge Paths to Curves draws the walk.
#[test]
fn shortest_paths_walk_a_grid() {
    let (nx, ny) = (6usize, 5usize);
    let g = nodes::mesh_grid(5.0, 4.0, nx as u32, ny as u32);
    let m = mesh(&g);
    let end = Field::Index.lt(0.5); // point 0 alone
    let cost = Field::from(1.0);
    let total = floats(on(
        m,
        Domain::Point,
        &t(Topology::ShortestEdgePaths {
            end: a(end.clone()),
            cost: a(cost.clone()),
            total_cost: true,
        }),
    ));
    let next = ints(on(
        m,
        Domain::Point,
        &t(Topology::ShortestEdgePaths {
            end: a(end.clone()),
            cost: a(cost.clone()),
            total_cost: false,
        }),
    ));
    for j in 0..ny {
        for i in 0..nx {
            let p = j * nx + i;
            assert_eq!(total[p], (i + j) as f32, "point {p}");
            if p > 0 {
                assert_eq!(total[next[p] as usize], total[p] - 1.0);
            } else {
                assert_eq!(next[p], 0, "an end leads to itself");
            }
        }
    }
    // From the far corner.
    let far = (nx * ny - 1) as i32;
    let start = Field::Index.gt(far as f32 - 0.5);
    let next_f = Field::topology(Topology::ShortestEdgePaths {
        end: a(end),
        cost: a(cost),
        total_cost: false,
    });
    let sel = bools(on(
        m,
        Domain::Edge,
        &t(Topology::EdgePathsToSelection {
            start: a(start.clone()),
            next: a(next_f.clone()),
        }),
    ));
    assert_eq!(sel.iter().filter(|&&s| s).count(), nx + ny - 2);
    let curves = elements::edge_paths_to_curves(&g, &start, &next_f);
    let c = curves.curves.as_ref().unwrap();
    assert_eq!(c.curves_len(), 1);
    assert_eq!(c.positions.len(), nx + ny - 1);
    assert_eq!(c.positions[0], m.positions[far as usize]);
    assert_eq!(*c.positions.last().unwrap(), m.positions[0]);
    // A cheap row is preferred: make every edge on the bottom row (y index
    // 0) nearly free and the paths from its far end take it.
    let on_row = Field::topology(Topology::EdgeVertices {
        second: false,
        position: true,
    })
    .z()
    .lt(m.positions[0].z + 1e-3)
    .and_also(
        Field::topology(Topology::EdgeVertices {
            second: true,
            position: true,
        })
        .z()
        .lt(m.positions[0].z + 1e-3),
    );
    let cheap = Field::switch(on_row, Field::from(0.01), Field::from(1.0));
    let total = floats(on(
        m,
        Domain::Point,
        &t(Topology::ShortestEdgePaths {
            end: a(Field::Index.lt(0.5)),
            cost: a(cheap),
            total_cost: true,
        }),
    ));
    assert!(
        (total[nx - 1] - 0.01 * (nx - 1) as f32).abs() < 1e-4,
        "{}",
        total[nx - 1]
    );
}

impl Field {
    fn and_also(self, b: Field) -> Field {
        Field::binary(super::field::Binary::And, self, b)
    }
}

/// Edges to Face Groups: no boundaries makes one group, all edges as
/// boundaries one group a face, the cube's edges between differently
/// facing faces six; Face Group Boundaries turns groups back into exactly
/// those edges.
#[test]
fn face_groups_and_their_boundaries() {
    let g = nodes::subdivide_mesh(&nodes::mesh_cube(Vector3::ONE), 1);
    let m = mesh(&g);
    let group = |b: Field| {
        ints(on(
            m,
            Domain::Face,
            &t(Topology::EdgesToFaceGroups { boundary: a(b) }),
        ))
    };
    assert!(group(Field::from(false)).iter().all(|&x| x == 0));
    assert_eq!(
        group(Field::from(true)),
        (0..m.faces_len() as i32).collect::<Vec<_>>()
    );
    let sharp = Field::input(super::texture::InputKind::EdgeAngleUnsigned).gt(0.5);
    let groups = group(sharp.clone());
    assert_eq!(*groups.iter().max().unwrap(), 5);
    // Each group is one side: its faces' normals agree.
    let normals = m.face_normals();
    for f in 0..m.faces_len() {
        let first = groups.iter().position(|&x| x == groups[f]).unwrap();
        assert!(normals[f].dot(normals[first]) > 0.99);
    }
    let back = bools(on(
        m,
        Domain::Edge,
        &t(Topology::FaceGroupBoundaries {
            group: a(Field::topology(Topology::EdgesToFaceGroups {
                boundary: a(sharp.clone()),
            })),
        }),
    ));
    assert_eq!(back, bools(on(m, Domain::Edge, &sharp)));
    assert_eq!(back.iter().filter(|&&b| b).count(), 12 * 2);
}

/// Index of Nearest against a scan, with groups, ties to the lower index,
/// and a lone member of its group having no neighbour.
#[test]
fn index_of_nearest_matches_a_scan() {
    let pts: Vec<Vector3> = (0..400u32)
        .map(|i| {
            let r = |c| super::field::hash01(i, 3, c);
            Vector3::new(r(0) * 4.0, r(1) * 0.5, r(2) * 2.0)
        })
        .collect();
    let group: Vec<i32> = (0..400).map(|i| if i == 399 { 7 } else { i % 3 }).collect();
    let found = topology::index_of_nearest(&pts, &group);
    for i in 0..pts.len() {
        let mut best: Option<(f32, usize)> = None;
        for j in 0..pts.len() {
            if j != i && group[j] == group[i] {
                let d = (pts[j] - pts[i]).length_sq();
                if best.is_none_or(|(bd, _)| d < bd) {
                    best = Some((d, j));
                }
            }
        }
        assert_eq!(found[i], best.map(|b| b.1), "element {i}");
    }
    assert_eq!(found[399], None);
}

/// Sample UV Surface finds a grid's points by their UVs, and anything
/// between them by interpolation; outside the map is not valid.
#[test]
fn sample_uv_surface_finds_points_by_uv() {
    let g = Arc::new(nodes::mesh_grid(2.0, 3.0, 5, 7));
    let m = mesh(&g);
    // The grid's UVs are per point; read per corner, as the node reads them.
    let uv: Vec<Vector3> = on(m, Domain::Corner, &Field::attribute("uv"))
        .iter()
        .map(|v| v.as_vector())
        .collect();
    assert!(uv.iter().any(|u| *u != Vector3::ZERO), "the grid has UVs");
    let mut probe = Mesh::new(uv.clone(), &[]);
    probe.positions.push(Vector3::new(2.0, 2.0, 0.0));
    let field = |is_valid| {
        t(Topology::SampleUvSurface {
            geometry: g.clone(),
            value: a(Field::Position),
            uv_map: a(Field::attribute("uv")),
            sample_uv: a(Field::Position),
            is_valid,
        })
    };
    let ctx = MeshContext {
        mesh: &probe,
        domain: Domain::Point,
    };
    let at = field(false).evaluate(&ctx);
    let valid = bools(field(true).evaluate(&ctx));
    for (c, &v) in m.corner_verts.iter().enumerate() {
        assert!(valid[c]);
        assert!(
            at[c].as_vector().distance_to(m.positions[v as usize]) < 1e-4,
            "corner {c}"
        );
    }
    assert!(!valid[uv.len()]);
}

fn eval(f: Function, n: usize) -> Vec<Value> {
    let m = Mesh::new(vec![Vector3::ZERO; n], &[]);
    Field::function(f).evaluate(&MeshContext {
        mesh: &m,
        domain: Domain::Point,
    })
}

fn one(f: Function) -> Value {
    eval(f, 1)[0]
}

#[test]
fn map_range_modes() {
    let mr =
        |interp, clamp, v: f32| functions::map_range(interp, clamp, v, 2.0, 4.0, 10.0, 20.0, 4.0);
    assert_eq!(mr(MapInterp::Linear, true, 3.0), 15.0);
    assert_eq!(mr(MapInterp::Linear, true, 6.0), 20.0);
    assert_eq!(mr(MapInterp::Linear, false, 6.0), 30.0);
    // Stepped in fifths of the range, four steps: Blender's floor(f·5)/4.
    assert_eq!(mr(MapInterp::Stepped, true, 2.9), 10.0 + 10.0 * (2.0 / 4.0));
    assert_eq!(mr(MapInterp::SmoothStep, true, 3.0), 15.0);
    assert!(mr(MapInterp::SmoothStep, true, 2.2) < mr(MapInterp::Linear, true, 2.2));
    assert!(mr(MapInterp::SmootherStep, true, 2.2) < mr(MapInterp::SmoothStep, true, 2.2));
    // A vector maps per component.
    let v = one(Function::MapRange {
        interp: MapInterp::Linear,
        clamp: true,
        value: a(Field::from(Vector3::new(0.0, 0.5, 1.0))),
        from_min: a(Field::from(0.0)),
        from_max: a(Field::from(1.0)),
        to_min: a(Field::from(Vector3::new(0.0, 0.0, 10.0))),
        to_max: a(Field::from(2.0)),
        steps: a(Field::from(4.0)),
    });
    assert_eq!(v.as_vector(), Vector3::new(0.0, 1.0, 2.0));
}

#[test]
fn compare_modes() {
    let cmp = |ty, op, x: Field, y: Field| {
        one(Function::Compare {
            ty,
            op,
            a: a(x),
            b: a(y),
            c: a(Field::from(0.5)),
            angle: a(Field::from(0.3)),
            epsilon: a(Field::from(0.001)),
        })
        .as_bool()
    };
    let v = |x, y, z| Field::from(Vector3::new(x, y, z));
    assert!(cmp(
        CompareType::Float,
        CompareOp::Equal,
        Field::from(1.0),
        Field::from(1.0005)
    ));
    assert!(!cmp(
        CompareType::Float,
        CompareOp::Equal,
        Field::from(1.0),
        Field::from(1.01)
    ));
    assert!(!cmp(
        CompareType::Int,
        CompareOp::Equal,
        Field::from(1),
        Field::from(2)
    ));
    let ew = CompareType::Vector(VectorMode::ElementWise);
    assert!(cmp(ew, CompareOp::Less, v(0.0, 0.0, 0.0), v(1.0, 1.0, 1.0)));
    assert!(!cmp(
        ew,
        CompareOp::Less,
        v(0.0, 2.0, 0.0),
        v(1.0, 1.0, 1.0)
    ));
    assert!(cmp(
        ew,
        CompareOp::NotEqual,
        v(0.0, 2.0, 0.0),
        v(0.0, 1.0, 0.0)
    ));
    assert!(!cmp(
        ew,
        CompareOp::NotEqual,
        v(0.0, 1.0, 0.0),
        v(0.0, 1.0, 0.0)
    ));
    assert!(cmp(
        CompareType::Vector(VectorMode::Length),
        CompareOp::Greater,
        v(3.0, 0.0, 0.0),
        v(1.0, 1.0, 1.0)
    ));
    assert!(cmp(
        CompareType::Vector(VectorMode::Average),
        CompareOp::Less,
        v(3.0, 0.0, -3.0),
        v(0.1, 0.0, 0.0)
    ));
    assert!(cmp(
        CompareType::Vector(VectorMode::DotProduct),
        CompareOp::Greater,
        v(1.0, 0.0, 0.0),
        v(1.0, 1.0, 0.0)
    ));
    assert!(cmp(
        CompareType::Vector(VectorMode::Direction),
        CompareOp::Less,
        v(1.0, 0.0, 0.0),
        v(1.0, 0.2, 0.0)
    ));
    assert!(!cmp(
        CompareType::Vector(VectorMode::Direction),
        CompareOp::Less,
        v(1.0, 0.0, 0.0),
        v(0.0, 1.0, 0.0)
    ));
    assert!(cmp(
        CompareType::Color,
        CompareOp::Brighter,
        v(0.9, 0.9, 0.9),
        v(0.2, 0.3, 0.1)
    ));
}

#[test]
fn mix_blends_and_clamps() {
    let mix = |blend, color, clamp_factor, t: f32, x: Field, y: Field| {
        one(Function::Mix {
            blend,
            color,
            clamp_factor,
            clamp_result: false,
            factor: a(Field::from(t)),
            a: a(x),
            b: a(y),
        })
    };
    assert_eq!(
        mix(
            Blend::Mix,
            false,
            true,
            2.0,
            Field::from(1.0),
            Field::from(3.0)
        )
        .as_float(),
        3.0
    );
    assert_eq!(
        mix(
            Blend::Mix,
            false,
            false,
            2.0,
            Field::from(1.0),
            Field::from(3.0)
        )
        .as_float(),
        5.0
    );
    let c = |r, g, b| Field::from(Vector3::new(r, g, b));
    assert_eq!(
        mix(
            Blend::Multiply,
            true,
            true,
            1.0,
            c(0.5, 1.0, 0.2),
            c(0.5, 0.5, 1.0)
        )
        .as_vector(),
        Vector3::new(0.25, 0.5, 0.2)
    );
    assert_eq!(
        mix(
            Blend::Screen,
            true,
            true,
            1.0,
            c(0.5, 0.0, 1.0),
            c(0.5, 0.5, 0.0)
        )
        .as_vector(),
        Vector3::new(0.75, 0.5, 1.0)
    );
    assert_eq!(
        mix(
            Blend::Difference,
            true,
            true,
            1.0,
            c(0.5, 0.0, 1.0),
            c(0.25, 0.5, 0.0)
        )
        .as_vector(),
        Vector3::new(0.25, 0.5, 1.0)
    );
    // Hue takes the hue of B and keeps A's saturation and value.
    let hue = mix(
        Blend::Hue,
        true,
        true,
        1.0,
        c(1.0, 0.0, 0.0),
        c(0.0, 0.5, 0.0),
    )
    .as_vector();
    assert!(
        hue.distance_to(Vector3::new(0.0, 1.0, 0.0)) < 1e-5,
        "{hue:?}"
    );
    // Non-uniform: a vector factor per component.
    let v = one(Function::Mix {
        blend: Blend::Mix,
        color: false,
        clamp_factor: true,
        clamp_result: false,
        factor: a(c(0.0, 0.5, 1.0)),
        a: a(c(0.0, 0.0, 0.0)),
        b: a(c(2.0, 2.0, 2.0)),
    });
    assert_eq!(v.as_vector(), Vector3::new(0.0, 1.0, 2.0));
}

#[test]
fn colour_models_round_trip() {
    for i in 0..200u32 {
        let r = |c| super::field::hash01(i, 11, c);
        let rgb = [r(0), r(1), r(2)];
        let back = functions::hsv_to_rgb(functions::rgb_to_hsv(rgb));
        let back2 = functions::hsl_to_rgb(functions::rgb_to_hsl(rgb));
        for k in 0..3 {
            assert!(
                (back[k] - rgb[k]).abs() < 1e-5 && (back2[k] - rgb[k]).abs() < 1e-5,
                "{rgb:?} → {back:?} / {back2:?}"
            );
        }
    }
    assert_eq!(functions::rgb_to_hsv([1.0, 0.0, 0.0]), [0.0, 1.0, 1.0]);
    assert_eq!(
        functions::rgb_to_hsl([0.0, 0.0, 1.0]),
        [2.0 / 3.0, 1.0, 0.5]
    );
}

#[test]
fn boolean_math_and_rounding_and_index_switch() {
    let table = |op| {
        [(false, false), (false, true), (true, false), (true, true)].map(|(x, y)| {
            one(Function::Bool {
                op,
                a: a(Field::from(x)),
                b: a(Field::from(y)),
            })
            .as_bool()
        })
    };
    assert_eq!(table(BoolOp::Nand), [true, true, true, false]);
    assert_eq!(table(BoolOp::Nor), [true, false, false, false]);
    assert_eq!(table(BoolOp::Xnor), [true, false, false, true]);
    assert_eq!(table(BoolOp::Xor), [false, true, true, false]);
    assert_eq!(table(BoolOp::Imply), [true, true, false, true]);
    assert_eq!(table(BoolOp::Nimply), [false, false, true, false]);
    let round = |r, x: f32| {
        one(Function::FloatToInt {
            rounding: r,
            value: a(Field::from(x)),
        })
        .as_int()
    };
    use functions::Rounding::*;
    assert_eq!(
        [
            round(Round, -1.5),
            round(Floor, -1.5),
            round(Ceiling, -1.5),
            round(Truncate, -1.5)
        ],
        [-2, -2, -1, -1]
    );
    let v = eval(
        Function::IndexSwitch {
            index: a(Field::Index),
            items: vec![a(Field::from(10.0)), a(Field::from(20.0))],
        },
        3,
    );
    assert_eq!(floats(v), vec![10.0, 20.0, 0.0]);
}

fn voronoi(feature: VoronoiFeature, metric: Metric, p: Vector3, output: TexOut) -> Value {
    let m = Mesh::new(vec![p], &[]);
    Field::function(Function::Voronoi {
        feature,
        metric,
        vector: a(Field::Position),
        scale: a(Field::from(1.0)),
        detail: a(Field::from(0.0)),
        roughness: a(Field::from(0.5)),
        lacunarity: a(Field::from(2.0)),
        smoothness: a(Field::from(1.0)),
        exponent: a(Field::from(0.5)),
        randomness: a(Field::from(1.0)),
        output,
    })
    .evaluate(&MeshContext {
        mesh: &m,
        domain: Domain::Point,
    })[0]
}

/// F1 is exactly the plain Voronoi texture's; F2 is never nearer; the
/// distance to an edge is half the gap between the two nearest points
/// along their join, and zero on it; Smooth F1 lies under F1; the
/// position is a feature point at the F1 distance.
#[test]
fn voronoi_features() {
    use super::texture::{TextureKind, TextureOutput};
    for i in 0..300u32 {
        let r = |c| super::field::hash01(i, 5, c) * 6.0 - 3.0;
        let p = Vector3::new(r(0), r(1), r(2));
        let m = Mesh::new(vec![p], &[]);
        let ctx = MeshContext {
            mesh: &m,
            domain: Domain::Point,
        };
        let plain = Field::texture(
            TextureKind::Voronoi,
            Field::Position,
            1.0,
            1.0,
            TextureOutput::Fac,
        )
        .evaluate(&ctx)[0]
            .as_float();
        let plain_c = Field::texture(
            TextureKind::Voronoi,
            Field::Position,
            1.0,
            1.0,
            TextureOutput::Color,
        )
        .evaluate(&ctx)[0]
            .as_vector();
        let f1 = voronoi(VoronoiFeature::F1, Metric::Euclidean, p, TexOut::Value).as_float();
        assert_eq!(f1, plain);
        assert_eq!(
            voronoi(VoronoiFeature::F1, Metric::Euclidean, p, TexOut::Color).as_vector(),
            plain_c
        );
        let pos = voronoi(VoronoiFeature::F1, Metric::Euclidean, p, TexOut::Position).as_vector();
        assert!((pos.distance_to(p) - f1).abs() < 1e-5);
        let f2 = voronoi(VoronoiFeature::F2, Metric::Euclidean, p, TexOut::Value).as_float();
        assert!(f2 >= f1);
        // No further from an edge than from the bisector of the two nearest
        // feature points, and not inside another cell.
        let q2 = voronoi(VoronoiFeature::F2, Metric::Euclidean, p, TexOut::Position).as_vector();
        let bisector = (f2 * f2 - f1 * f1) / (2.0 * pos.distance_to(q2));
        let edge = voronoi(
            VoronoiFeature::DistanceToEdge,
            Metric::Euclidean,
            p,
            TexOut::Value,
        )
        .as_float();
        assert!(
            edge >= -1e-5 && edge <= bisector + 1e-4,
            "edge {edge} bisector {bisector}"
        );
        let smooth = voronoi(
            VoronoiFeature::SmoothF1,
            Metric::Euclidean,
            p,
            TexOut::Value,
        )
        .as_float();
        assert!(smooth <= f1 + 1e-5, "smooth {smooth} f1 {f1}");
        for metric in [Metric::Manhattan, Metric::Chebyshev, Metric::Minkowski] {
            let d = voronoi(VoronoiFeature::F1, metric, p, TexOut::Value).as_float();
            assert!(d.is_finite() && d >= 0.0);
        }
        let manhattan = voronoi(VoronoiFeature::F1, Metric::Manhattan, p, TexOut::Value).as_float();
        let chebyshev = voronoi(VoronoiFeature::F1, Metric::Chebyshev, p, TexOut::Value).as_float();
        assert!(chebyshev <= f1 + 1e-5 && f1 <= manhattan + 1e-5);
    }
    // Half-way between two feature points the edge distance is ~0: take a
    // point's F1 and F2 positions and test their midpoint.
    let p = Vector3::new(0.3, 0.7, 0.1);
    let q1 = voronoi(VoronoiFeature::F1, Metric::Euclidean, p, TexOut::Position).as_vector();
    let q2 = voronoi(VoronoiFeature::F2, Metric::Euclidean, p, TexOut::Position).as_vector();
    let mid = (q1 + q2) * 0.5;
    let at_mid_f1 = voronoi(VoronoiFeature::F1, Metric::Euclidean, mid, TexOut::Value).as_float();
    if (at_mid_f1 - mid.distance_to(q1)).abs() < 1e-5 {
        assert!(
            voronoi(
                VoronoiFeature::DistanceToEdge,
                Metric::Euclidean,
                mid,
                TexOut::Value
            )
            .as_float()
                < 1e-3
        );
    }
}

/// fBM stays in [0, 1] and gets rougher with more detail; the other
/// types are finite; Distortion moves it.
#[test]
fn fractal_noise() {
    let mut var = [0.0f32; 2];
    for (k, detail) in [0.0f32, 6.0].into_iter().enumerate() {
        let mut diffs = 0.0;
        for i in 0..2000u32 {
            let p = Vector3::new(i as f32 * 0.013, 0.37, 1.1);
            let v = functions::fractal(NoiseType::Fbm, p, detail, 0.6, 2.0, 0.0, 1.0);
            let w = functions::fractal(
                NoiseType::Fbm,
                p + Vector3::new(0.013, 0.0, 0.0),
                detail,
                0.6,
                2.0,
                0.0,
                1.0,
            );
            assert!((0.0..=1.0).contains(&v), "{v}");
            diffs += (w - v).abs();
        }
        var[k] = diffs;
    }
    assert!(var[1] > var[0] * 1.5, "{var:?}");
    for kind in [
        NoiseType::Multifractal,
        NoiseType::HeteroTerrain,
        NoiseType::HybridMultifractal,
        NoiseType::RidgedMultifractal,
    ] {
        for i in 0..200u32 {
            let p = Vector3::new(i as f32 * 0.07, 0.1, -0.4);
            let v = functions::fractal(kind, p, 4.5, 0.5, 2.0, 1.0, 1.0);
            assert!(v.is_finite(), "{kind:?}");
        }
    }
    let n = |distortion: f32| {
        one(Function::Noise {
            kind: NoiseType::Fbm,
            vector: a(Field::from(Vector3::new(0.3, 0.2, 0.1))),
            scale: a(Field::from(3.0)),
            detail: a(Field::from(2.0)),
            roughness: a(Field::from(0.5)),
            lacunarity: a(Field::from(2.0)),
            offset: a(Field::from(0.0)),
            gain: a(Field::from(1.0)),
            distortion: a(Field::from(distortion)),
            output: TexOut::Value,
        })
        .as_float()
    };
    assert_ne!(n(0.0), n(1.0));
}

/// Sort Elements: points by −x reverse a line's order and the faces
/// follow; faces sorted by their centre's x; curves; ties keep order; and
/// unselected elements stay where they are.
#[test]
fn sort_elements_reorders_and_renumbers() {
    let g = nodes::mesh_grid(3.0, 1.0, 4, 2);
    let before = mesh(&g).clone();
    let sorted = elements::sort_elements(
        &g,
        Domain::Point,
        &Field::from(true),
        &Field::from(0),
        &Field::Position.x().mul(-1.0),
    );
    let m = mesh(&sorted);
    let xs: Vec<f32> = m.positions.iter().map(|p| p.x).collect();
    assert!(xs.windows(2).all(|w| w[0] >= w[1]), "{xs:?}");
    // Same faces, as positions.
    let face_points = |m: &Mesh, f| {
        m.face(f)
            .iter()
            .map(|&v| m.positions[v as usize])
            .collect::<Vec<_>>()
    };
    for f in 0..m.faces_len() {
        assert_eq!(face_points(m, f), face_points(&before, f));
    }
    // Only the selected (x < 0) points move.
    let part = elements::sort_elements(
        &g,
        Domain::Point,
        &Field::Position.x().lt(0.0),
        &Field::from(0),
        &Field::Position.z().mul(-1.0),
    );
    for (p, q) in mesh(&part).positions.iter().zip(&before.positions) {
        if q.x >= 0.0 {
            assert_eq!(p, q);
        }
    }
    // Faces by −x of their centre, corners with them.
    let faces = elements::sort_elements(
        &g,
        Domain::Face,
        &Field::from(true),
        &Field::from(0),
        &Field::Position.x().mul(-1.0),
    );
    let centres = mesh(&faces).face_centers();
    assert!(centres.windows(2).all(|w| w[0].x >= w[1].x));
    // Group first: odd and even curves.
    let mut c = Curves {
        curve_offsets: vec![0].into(),
        ..Default::default()
    };
    for k in 0..6 {
        c.append(&Curves::single(
            vec![
                Vector3::new(k as f32, 0.0, 0.0),
                Vector3::new(k as f32, 1.0, 0.0),
            ],
            false,
        ));
    }
    let g = Geometry::from_curves(c);
    let s = elements::sort_elements(
        &g,
        Domain::Curve,
        &Field::from(true),
        &Field::Index.binary_mod(2),
        &Field::from(0.0),
    );
    let firsts: Vec<f32> = (0..6)
        .map(|k| s.curves.as_ref().unwrap().positions[2 * k].x)
        .collect();
    assert_eq!(firsts, vec![0.0, 2.0, 4.0, 1.0, 3.0, 5.0]);
}

impl Field {
    fn binary_mod(self, m: i32) -> Field {
        Field::binary(super::field::Binary::Modulo, self, Field::from(m))
    }
}

#[test]
fn set_id_drives_random_values() {
    let g = nodes::mesh_grid(1.0, 1.0, 3, 3);
    let same = elements::set_id(&g, &Field::from(true), &Field::from(5));
    let r = Field::random_float(0.0, 1.0, 1);
    let v = floats(on(mesh(&same), Domain::Point, &r));
    assert!(v.iter().all(|&x| x == v[0]));
    let some = elements::set_id(&g, &Field::Index.lt(2.0), &Field::from(5));
    let ids = ints(on(mesh(&some), Domain::Point, &Field::Id));
    assert_eq!(ids, vec![5, 5, 2, 3, 4, 5, 6, 7, 8]);
}

/// Interpolate Curves: a child on a guide's root copies it; one half-way
/// between two guides is their mean; groups keep children to their own
/// guides; Guide/Point Up turn the shape; the outputs name the nearest.
#[test]
fn interpolate_curves_blends_guides() {
    let guide = |x: f32, lean: f32| {
        Curves::single(
            (0..5)
                .map(|i| Vector3::new(x + lean * i as f32 * 0.1, i as f32 * 0.25, 0.0))
                .collect(),
            false,
        )
    };
    let mut gc = guide(0.0, 1.0);
    gc.append(&guide(2.0, -1.0));
    gc.curve_attributes
        .insert("group".into(), Column::Int(vec![0, 1].into()));
    let guides = Geometry::from_curves(gc.clone());
    let pts = super::geometry::PointCloud {
        positions: vec![
            Vector3::new(0.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
        ]
        .into(),
        attributes: Default::default(),
    };
    let mut pts = pts;
    pts.attributes
        .insert("group".into(), Column::Int(vec![0, 0, 1].into()));
    let points = Geometry::from_points(pts.clone());
    let out = elements::interpolate_curves(
        &guides,
        &points,
        &elements::InterpolateCurves {
            max_neighbors: 2,
            ..Default::default()
        },
    );
    let c = out.curves.as_ref().unwrap();
    assert_eq!(c.curves_len(), 3);
    for (j, p) in c.points(0).enumerate() {
        assert!(c.positions[p].distance_to(gc.positions[j]) < 1e-5);
    }
    // Midway: the leans cancel, so the child stands straight up.
    for (j, p) in c.points(1).enumerate() {
        assert!(
            c.positions[p].distance_to(Vector3::new(1.0, j as f32 * 0.25, 0.0)) < 1e-5,
            "{:?}",
            c.positions[p]
        );
    }
    let ctx = CurveContext {
        curves: c,
        domain: Domain::Curve,
    };
    assert_eq!(
        ints(Field::attribute(".closest_index").evaluate(&ctx))[0],
        0
    );
    // Groups: the third child follows guide 1 alone.
    let grouped = elements::interpolate_curves(
        &guides,
        &points,
        &elements::InterpolateCurves {
            guide_group: Field::attribute("group"),
            point_group: Field::attribute("group"),
            max_neighbors: 2,
            ..Default::default()
        },
    );
    let c = grouped.curves.as_ref().unwrap();
    let r = c.points(2);
    let tip = c.positions[r.end - 1] - c.positions[r.start];
    let guide_tip = gc.positions[9] - gc.positions[5];
    assert!(tip.distance_to(guide_tip) < 1e-5);
    // Up: a child whose up is +X gets the shape turned from +Y onto +X.
    let turned = elements::interpolate_curves(
        &guides,
        &Geometry::from_points(super::geometry::PointCloud {
            positions: vec![Vector3::ZERO].into(),
            attributes: Default::default(),
        }),
        &elements::InterpolateCurves {
            guide_up: Some(Field::vector(0.0, 1.0, 0.0)),
            point_up: Some(Field::vector(1.0, 0.0, 0.0)),
            max_neighbors: 1,
            ..Default::default()
        },
    );
    let c = turned.curves.as_ref().unwrap();
    let tip = c.positions[c.points(0).end - 1];
    assert!(tip.x > 0.9, "{tip:?}");
    let _ = PointContext(&pts);
}

/// Set Curve Normal: Free points the profile's normal where asked; Up
/// keeps the normal level; Minimum Twist on a closed curve meets itself.
#[test]
fn set_curve_normal_modes() {
    let helix: Vec<Vector3> = (0..40)
        .map(|i| {
            let a = i as f32 * 0.3;
            Vector3::new(a.cos(), i as f32 * 0.05, a.sin())
        })
        .collect();
    let g = Geometry::from_curves(Curves::single(helix, false));
    let up = elements::set_curve_normal(
        &g,
        &Field::from(true),
        elements::NormalMode::Up,
        &Field::from(0.0),
    );
    let frames = super::nodes::curve_frames(up.curves.as_ref().unwrap(), 0);
    for (t, n, _) in &frames {
        assert!(n.y.abs() < 1e-4, "level normal {n:?}");
        assert!(t.dot(*n).abs() < 1e-4);
    }
    let free = elements::set_curve_normal(
        &g,
        &Field::from(true),
        elements::NormalMode::Free,
        &Field::vector(0.0, 1.0, 0.0),
    );
    let frames = super::nodes::curve_frames(free.curves.as_ref().unwrap(), 0);
    for (t, n, _) in &frames {
        let want = (Vector3::UP - *t * t.y).normalize();
        assert!(n.distance_to(want) < 1e-4);
    }
    // A closed, twisted loop: a trefoil-ish knot.
    let knot: Vec<Vector3> = (0..120)
        .map(|i| {
            let s = i as f32 / 120.0 * std::f32::consts::TAU;
            Vector3::new(
                (s).sin() + 2.0 * (2.0 * s).sin(),
                (s).cos() - 2.0 * (2.0 * s).cos(),
                -(3.0 * s).sin(),
            )
        })
        .collect();
    let g = Geometry::from_curves(Curves::single(knot, true));
    let twist = elements::set_curve_normal(
        &g,
        &Field::from(true),
        elements::NormalMode::MinimumTwist,
        &Field::from(0.0),
    );
    let c = twist.curves.as_ref().unwrap();
    let frames = super::nodes::curve_frames(c, 0);
    // Carry the last normal one step on: it must land on the first.
    let (t0, n0, _) = frames[0];
    let (_, nl, _) = *frames.last().unwrap();
    let carried = (nl - t0 * nl.dot(t0)).normalize();
    assert!(
        carried.dot(n0) > 0.995,
        "closing twist {}",
        carried.dot(n0).acos()
    );
    // And the plain frames do not close on this knot, so the test means something.
    let plain = super::nodes::curve_frames(g.curves.as_ref().unwrap(), 0);
    let (pt0, pn0, _) = plain[0];
    let pl = plain.last().unwrap().1;
    assert!((pl - pt0 * pl.dot(pt0)).normalize().dot(pn0) < 0.99);
}

/// The nodes by their Blender names in a JSON tree: a grid's points
/// reversed by Sort Elements, topology fields stored as attributes, Index
/// Switch, Menu Switch and the extended Map Range, Compare and Mix.
#[test]
fn blender_names_in_a_tree() {
    let src = r#"{
        "nodes": [
            {"id": "grid", "type": "MeshGrid", "inputs": {"Size X": 3, "Size Y": 1, "Vertices X": 4, "Vertices Y": 2}},
            {"id": "pos", "type": "Position"},
            {"id": "sx", "type": "SeparateXYZ", "inputs": {"Vector": {"node": "pos"}}},
            {"id": "neg", "type": "Math", "inputs": {"Operation": "Multiply", "A": {"node": "sx", "socket": "X"}, "B": -1}},
            {"id": "sort", "type": "SortElements", "inputs": {"Geometry": {"node": "grid"}, "Sort Key": {"node": "neg"}, "Domain": "Point"}},
            {"id": "edges", "type": "EdgesOfVertex"},
            {"id": "store", "type": "StoreNamedAttribute", "inputs": {"Geometry": {"node": "sort"}, "Name": "valence", "Value": {"node": "edges", "socket": "Total"}}},
            {"id": "step", "type": "MapRange", "inputs": {"Value": {"node": "sx", "socket": "X"}, "From Min": -1.5, "From Max": 1.5, "To Min": 0, "To Max": 3, "Interpolation Type": "Stepped Linear", "Steps": 3}},
            {"id": "store2", "type": "StoreNamedAttribute", "inputs": {"Geometry": {"node": "store"}, "Name": "step", "Value": {"node": "step"}}},
            {"id": "pick", "type": "IndexSwitch", "inputs": {"Index": {"node": "valence_r"}, "0": 0, "1": 10, "2": 20, "3": 30}},
            {"id": "valence_r", "type": "NamedAttribute", "inputs": {"Name": "valence"}},
            {"id": "store3", "type": "StoreNamedAttribute", "inputs": {"Geometry": {"node": "store2"}, "Name": "picked", "Value": {"node": "pick"}}},
            {"id": "menu", "type": "MenuSwitch", "inputs": {"Menu": "Keep", "Keep": {"node": "store3"}, "Drop": {"node": "grid"}}},
            {"id": "cmp", "type": "Compare", "inputs": {"Data Type": "Vector", "Mode": "Element-Wise", "Operation": "Greater Than", "A": {"node": "pos"}, "B": [-10, -10, -10]}},
            {"id": "mix", "type": "Mix", "inputs": {"Data Type": "Color", "Blend Type": "Multiply", "Factor": 1, "A": [1, 0.5, 0.25], "B": [0.5, 0.5, 0.5]}},
            {"id": "store4", "type": "StoreNamedAttribute", "inputs": {"Geometry": {"node": "menu"}, "Name": "inside", "Value": {"node": "cmp"}}},
            {"id": "store5", "type": "StoreNamedAttribute", "inputs": {"Geometry": {"node": "store4"}, "Name": "tint", "Value": {"node": "mix"}}}
        ],
        "output": {"node": "store5"}
    }"#;
    let tree = NodeTree::from_json(src).unwrap();
    let g = tree.evaluate().unwrap();
    let m = mesh(&g);
    let xs: Vec<f32> = m.positions.iter().map(|p| p.x).collect();
    assert!(xs.windows(2).all(|w| w[0] >= w[1]), "{xs:?}");
    let valence = ints(on(m, Domain::Point, &Field::attribute("valence")));
    assert_eq!(valence, vec![2, 2, 3, 3, 3, 3, 2, 2]);
    let picked = floats(on(m, Domain::Point, &Field::attribute("picked")));
    assert_eq!(
        picked,
        valence.iter().map(|&v| v as f32 * 10.0).collect::<Vec<_>>()
    );
    let step = floats(on(m, Domain::Point, &Field::attribute("step")));
    assert_eq!(step[0], 3.0);
    assert_eq!(*step.last().unwrap(), 0.0);
    assert!(bools(on(m, Domain::Point, &Field::attribute("inside")))
        .iter()
        .all(|&b| b));
    let tint = on(m, Domain::Point, &Field::attribute("tint"))[0].as_vector();
    assert_eq!(tint, Vector3::new(0.5, 0.25, 0.125));
    // The JSON round-trips.
    assert_eq!(
        NodeTree::from_json(&tree.to_json())
            .unwrap()
            .evaluate()
            .unwrap(),
        g
    );
    // Bad settings are errors, not panics.
    let bad = src.replace("\"Stepped Linear\"", "\"Wobbly\"");
    assert!(NodeTree::from_json(&bad).unwrap().evaluate().is_err());
}

/// Noise Texture without the new settings is the plain one, unchanged.
#[test]
fn plain_noise_texture_is_unchanged() {
    let src = |extra: &str| {
        format!(
            r#"{{"nodes": [
            {{"id": "grid", "type": "MeshGrid", "inputs": {{"Size X": 2, "Size Y": 2, "Vertices X": 5, "Vertices Y": 5}}}},
            {{"id": "n", "type": "NoiseTexture", "inputs": {{"Scale": 3{extra}}}}},
            {{"id": "s", "type": "StoreNamedAttribute", "inputs": {{"Geometry": {{"node": "grid"}}, "Name": "n", "Value": {{"node": "n"}}}}}}
        ], "output": {{"node": "s"}}}}"#
        )
    };
    let read = |s: String| {
        let g = NodeTree::from_json(&s).unwrap().evaluate().unwrap();
        floats(on(mesh(&g), Domain::Point, &Field::attribute("n")))
    };
    let plain = read(src(""));
    let g = nodes::mesh_grid(2.0, 2.0, 5, 5);
    let direct = floats(on(
        mesh(&g),
        Domain::Point,
        &Field::noise(Field::Position, 3.0),
    ));
    assert_eq!(plain, direct);
    let detailed = read(src(
        ", \"Detail\": 6, \"Noise Type\": \"Ridged Multifractal\", \"Offset\": 1",
    ));
    assert_ne!(plain, detailed);
}
