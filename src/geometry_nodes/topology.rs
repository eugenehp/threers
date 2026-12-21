//! Topology fields, as Blender's Mesh Topology and Curve Topology nodes
//! have them: what a face's corners are, which edges meet at a point,
//! which curve a point is on — indices to feed Sample Index or Evaluate at
//! Index — and the graph nodes built on them: Shortest Edge Paths, Edge
//! Paths to Selection, Edges to Face Groups, Face Group Boundaries, Index
//! of Nearest and Sample UV Surface.
//!
//! Each is a [`Field::Topology`]: evaluated on whatever domain asks, its
//! index inputs read there (defaulting to that domain's own index), and
//! its weights on the domain the lookup sorts (a face's corners by corner
//! weights, a point's edges by edge weights).

use std::collections::{BinaryHeap, HashMap};
use std::sync::Arc;

use super::field::{CurveContext, Field, FieldContext, MeshContext};
use super::geometry::{Curves, Domain, Geometry, Mesh, Value};
use crate::math::Vector3;

/// A topology lookup — see the module docs. Inputs are fields; outputs
/// pick which of the node's sockets the field is.
#[derive(Debug, Clone, PartialEq)]
pub enum Topology {
    /// Corners of Face: the `sort_index`-th corner of face `face`, its
    /// corners ordered by `weights` (corner domain; ties by index), or the
    /// face's corner count.
    CornersOfFace {
        face: Arc<Field>,
        weights: Arc<Field>,
        sort_index: Arc<Field>,
        total: bool,
    },
    /// Corners of Vertex: as [`CornersOfFace`](Self::CornersOfFace), the
    /// corners using point `vertex`.
    CornersOfVertex {
        vertex: Arc<Field>,
        weights: Arc<Field>,
        sort_index: Arc<Field>,
        total: bool,
    },
    /// Edges of Vertex: the `sort_index`-th edge at point `vertex` by
    /// `weights` (edge domain), or how many there are.
    EdgesOfVertex {
        vertex: Arc<Field>,
        weights: Arc<Field>,
        sort_index: Arc<Field>,
        total: bool,
    },
    /// Edges of Corner: the edge from corner `corner` to the next corner in
    /// its face, or (`previous`) from the corner before it.
    EdgesOfCorner { corner: Arc<Field>, previous: bool },
    /// Face of Corner: the face corner `corner` is in, or (`index_in_face`)
    /// its place in that face.
    FaceOfCorner {
        corner: Arc<Field>,
        index_in_face: bool,
    },
    /// Vertex of Corner: the point corner `corner` uses.
    VertexOfCorner { corner: Arc<Field> },
    /// Offset Corner in Face: the corner `offset` places on from `corner`
    /// around its face, wrapping.
    OffsetCornerInFace {
        corner: Arc<Field>,
        offset: Arc<Field>,
    },
    /// Edge Vertices: an edge's first or second point (`second`), as an
    /// index or (`position`) where it is.
    EdgeVertices { second: bool, position: bool },
    /// Points of Curve: the `sort_index`-th point of curve `curve` by
    /// `weights` (point domain), or its point count.
    PointsOfCurve {
        curve: Arc<Field>,
        weights: Arc<Field>,
        sort_index: Arc<Field>,
        total: bool,
    },
    /// Curve of Point: the curve point `point` is on, or (`index_in_curve`)
    /// its place on it.
    CurveOfPoint {
        point: Arc<Field>,
        index_in_curve: bool,
    },
    /// Offset Point in Curve: the point `offset` places on from `point`
    /// along its curve (wrapping on a cyclic one), or (`valid`) whether
    /// that stays on the curve.
    OffsetPointInCurve {
        point: Arc<Field>,
        offset: Arc<Field>,
        valid: bool,
    },
    /// Endpoint Selection: true for the first `start` and last `end` points
    /// of each curve (both curve-domain integer fields).
    EndpointSelection { start: Arc<Field>, end: Arc<Field> },
    /// Shortest Edge Paths: from each point, the next point on its
    /// cheapest path along edges to an `end` point (`end` itself, or −1
    /// when there is none — its own index, as Blender gives), or the path's
    /// whole cost. Edge costs come from `cost` (edge domain, at least 0).
    ShortestEdgePaths {
        end: Arc<Field>,
        cost: Arc<Field>,
        total_cost: bool,
    },
    /// Edge Paths to Selection: the edges walked from every `start` point
    /// following `next` (a point's next point, as Shortest Edge Paths
    /// gives) until a point leads nowhere or back on itself.
    EdgePathsToSelection { start: Arc<Field>, next: Arc<Field> },
    /// Edges to Face Groups: an id per face, faces sharing an edge that is
    /// not a `boundary` edge being in one group; ids in order of each
    /// group's first face.
    EdgesToFaceGroups { boundary: Arc<Field> },
    /// Face Group Boundaries: true on edges between faces of different
    /// `group` (face domain) and on the mesh's open borders.
    FaceGroupBoundaries { group: Arc<Field> },
    /// Index of Nearest: the index of the nearest other element (by
    /// `position`) with the same `group`, or (`has_neighbor`) whether there
    /// is one.
    IndexOfNearest {
        position: Arc<Field>,
        group: Arc<Field>,
        has_neighbor: bool,
    },
    /// Sample UV Surface: `value` (corner domain) of `geometry`'s mesh where
    /// its `uv_map` (corner domain) reaches `sample_uv`, interpolated in the
    /// triangle that holds it, or (`is_valid`) whether one does.
    SampleUvSurface {
        geometry: Arc<Geometry>,
        value: Arc<Field>,
        uv_map: Arc<Field>,
        sample_uv: Arc<Field>,
        is_valid: bool,
    },
}

impl Field {
    /// A [`Topology`] lookup as a field.
    pub fn topology(t: Topology) -> Field {
        Field::Topology(Arc::new(t))
    }
}

fn ints(f: &Field, ctx: &dyn FieldContext) -> Vec<i32> {
    f.evaluate(ctx).iter().map(|v| v.as_int()).collect()
}

fn floats(f: &Field, ctx: &dyn FieldContext) -> Vec<f32> {
    f.evaluate(ctx).iter().map(|v| v.as_float()).collect()
}

fn bools(f: &Field, ctx: &dyn FieldContext) -> Vec<bool> {
    f.evaluate(ctx).iter().map(|v| v.as_bool()).collect()
}

/// The `k`-th of `items` sorted by weight (ties by index), `k` wrapping as
/// Blender's Sort Index does; −1 when there are none.
fn pick_sorted(items: &[usize], weights: &[f32], k: i32) -> i32 {
    if items.is_empty() {
        return -1;
    }
    let mut sorted = items.to_vec();
    sorted.sort_by(|&a, &b| weights[a].total_cmp(&weights[b]).then(a.cmp(&b)));
    sorted[k.rem_euclid(sorted.len() as i32) as usize] as i32
}

/// The edges at each point, as indices into `edges`.
pub(super) fn point_edges(points: usize, edges: &[[u32; 2]]) -> Vec<Vec<usize>> {
    let mut out = vec![Vec::new(); points];
    for (e, [a, b]) in edges.iter().enumerate() {
        out[*a as usize].push(e);
        out[*b as usize].push(e);
    }
    out
}

/// Each edge's index by its sorted point pair.
pub(super) fn edge_index(edges: &[[u32; 2]]) -> HashMap<[u32; 2], usize> {
    edges.iter().enumerate().map(|(i, e)| (*e, i)).collect()
}

/// Each corner's face.
pub(super) fn corner_faces(mesh: &Mesh) -> Vec<usize> {
    let mut out = vec![0; mesh.corner_verts.len()];
    for f in 0..mesh.faces_len() {
        for c in mesh.corner_range(f) {
            out[c] = f;
        }
    }
    out
}

fn in_range(i: i32, n: usize) -> Option<usize> {
    (i >= 0 && (i as usize) < n).then_some(i as usize)
}

pub(super) fn evaluate(t: &Topology, ctx: &dyn FieldContext) -> Vec<Value> {
    let n = ctx.size();
    let mesh = ctx.mesh().map(|(m, _)| m);
    let curves = ctx.curves().map(|(c, _)| c);
    let int_out = |v: Vec<i32>| v.into_iter().map(Value::Int).collect::<Vec<_>>();
    let zero = || vec![Value::Int(0); n];
    match t {
        Topology::CornersOfFace {
            face,
            weights,
            sort_index,
            total,
        } => {
            let Some(m) = mesh else { return zero() };
            let w = floats(
                weights,
                &MeshContext {
                    mesh: m,
                    domain: Domain::Corner,
                },
            );
            let (face, k) = (ints(face, ctx), ints(sort_index, ctx));
            int_out(
                (0..n)
                    .map(|i| match in_range(face[i], m.faces_len()) {
                        None => {
                            if *total {
                                0
                            } else {
                                -1
                            }
                        }
                        Some(f) if *total => m.corner_range(f).len() as i32,
                        Some(f) => pick_sorted(&m.corner_range(f).collect::<Vec<_>>(), &w, k[i]),
                    })
                    .collect(),
            )
        }
        Topology::CornersOfVertex {
            vertex,
            weights,
            sort_index,
            total,
        } => {
            let Some(m) = mesh else { return zero() };
            let w = floats(
                weights,
                &MeshContext {
                    mesh: m,
                    domain: Domain::Corner,
                },
            );
            let around = m.point_corners();
            let (v, k) = (ints(vertex, ctx), ints(sort_index, ctx));
            int_out(
                (0..n)
                    .map(|i| match in_range(v[i], around.len()) {
                        None => {
                            if *total {
                                0
                            } else {
                                -1
                            }
                        }
                        Some(p) if *total => around[p].len() as i32,
                        Some(p) => pick_sorted(&around[p], &w, k[i]),
                    })
                    .collect(),
            )
        }
        Topology::EdgesOfVertex {
            vertex,
            weights,
            sort_index,
            total,
        } => {
            let Some(m) = mesh else { return zero() };
            let edges = m.edges();
            let w = floats(
                weights,
                &MeshContext {
                    mesh: m,
                    domain: Domain::Edge,
                },
            );
            let around = point_edges(m.positions.len(), &edges);
            let (v, k) = (ints(vertex, ctx), ints(sort_index, ctx));
            int_out(
                (0..n)
                    .map(|i| match in_range(v[i], around.len()) {
                        None => {
                            if *total {
                                0
                            } else {
                                -1
                            }
                        }
                        Some(p) if *total => around[p].len() as i32,
                        Some(p) => pick_sorted(&around[p], &w, k[i]),
                    })
                    .collect(),
            )
        }
        Topology::EdgesOfCorner { corner, previous } => {
            let Some(m) = mesh else { return zero() };
            let index = edge_index(&m.edges());
            let faces = corner_faces(m);
            int_out(
                ints(corner, ctx)
                    .into_iter()
                    .map(|c| match in_range(c, m.corner_verts.len()) {
                        None => -1,
                        Some(c) => {
                            let r = m.corner_range(faces[c]);
                            let len = r.len();
                            let at = c - r.start;
                            let (a, b) = if *previous {
                                (r.start + (at + len - 1) % len, c)
                            } else {
                                (c, r.start + (at + 1) % len)
                            };
                            let (a, b) = (m.corner_verts[a], m.corner_verts[b]);
                            index
                                .get(&[a.min(b), a.max(b)])
                                .map(|&e| e as i32)
                                .unwrap_or(-1)
                        }
                    })
                    .collect(),
            )
        }
        Topology::FaceOfCorner {
            corner,
            index_in_face,
        } => {
            let Some(m) = mesh else { return zero() };
            let faces = corner_faces(m);
            int_out(
                ints(corner, ctx)
                    .into_iter()
                    .map(|c| match in_range(c, faces.len()) {
                        None => {
                            if *index_in_face {
                                0
                            } else {
                                -1
                            }
                        }
                        Some(c) if *index_in_face => (c - m.corner_range(faces[c]).start) as i32,
                        Some(c) => faces[c] as i32,
                    })
                    .collect(),
            )
        }
        Topology::VertexOfCorner { corner } => {
            let Some(m) = mesh else { return zero() };
            int_out(
                ints(corner, ctx)
                    .into_iter()
                    .map(|c| {
                        in_range(c, m.corner_verts.len())
                            .map(|c| m.corner_verts[c] as i32)
                            .unwrap_or(-1)
                    })
                    .collect(),
            )
        }
        Topology::OffsetCornerInFace { corner, offset } => {
            let Some(m) = mesh else { return zero() };
            let faces = corner_faces(m);
            let (c, o) = (ints(corner, ctx), ints(offset, ctx));
            int_out(
                (0..n)
                    .map(|i| match in_range(c[i], faces.len()) {
                        None => -1,
                        Some(c) => {
                            let r = m.corner_range(faces[c]);
                            (r.start
                                + ((c - r.start) as i32 + o[i]).rem_euclid(r.len() as i32) as usize)
                                as i32
                        }
                    })
                    .collect(),
            )
        }
        Topology::EdgeVertices { second, position } => {
            let Some((m, Domain::Edge)) = ctx.mesh() else {
                return if *position {
                    vec![Value::Vector(Vector3::ZERO); n]
                } else {
                    zero()
                };
            };
            m.edges()
                .iter()
                .map(|e| {
                    let v = e[*second as usize];
                    if *position {
                        Value::Vector(m.positions[v as usize])
                    } else {
                        Value::Int(v as i32)
                    }
                })
                .collect()
        }
        Topology::PointsOfCurve {
            curve,
            weights,
            sort_index,
            total,
        } => {
            let Some(cv) = curves else { return zero() };
            let w = floats(
                weights,
                &CurveContext {
                    curves: cv,
                    domain: Domain::Point,
                },
            );
            let (c, k) = (ints(curve, ctx), ints(sort_index, ctx));
            int_out(
                (0..n)
                    .map(|i| match in_range(c[i], cv.curves_len()) {
                        None => {
                            if *total {
                                0
                            } else {
                                -1
                            }
                        }
                        Some(c) if *total => cv.points(c).len() as i32,
                        Some(c) => pick_sorted(&cv.points(c).collect::<Vec<_>>(), &w, k[i]),
                    })
                    .collect(),
            )
        }
        Topology::CurveOfPoint {
            point,
            index_in_curve,
        } => {
            let Some(cv) = curves else { return zero() };
            let of = point_curves(cv);
            int_out(
                ints(point, ctx)
                    .into_iter()
                    .map(|p| match in_range(p, of.len()) {
                        None => {
                            if *index_in_curve {
                                0
                            } else {
                                -1
                            }
                        }
                        Some(p) if *index_in_curve => (p - cv.points(of[p]).start) as i32,
                        Some(p) => of[p] as i32,
                    })
                    .collect(),
            )
        }
        Topology::OffsetPointInCurve {
            point,
            offset,
            valid,
        } => {
            let Some(cv) = curves else {
                return if *valid {
                    vec![Value::Bool(false); n]
                } else {
                    zero()
                };
            };
            let of = point_curves(cv);
            let (p, o) = (ints(point, ctx), ints(offset, ctx));
            (0..n)
                .map(|i| {
                    let found = in_range(p[i], of.len()).and_then(|p| {
                        let c = of[p];
                        let r = cv.points(c);
                        let at = (p - r.start) as i32 + o[i];
                        if cv.cyclic.get(c).copied().unwrap_or(false) {
                            Some(r.start + at.rem_euclid(r.len() as i32) as usize)
                        } else {
                            in_range(at, r.len()).map(|a| r.start + a)
                        }
                    });
                    if *valid {
                        Value::Bool(found.is_some())
                    } else {
                        Value::Int(found.map(|x| x as i32).unwrap_or(p[i]))
                    }
                })
                .collect()
        }
        Topology::EndpointSelection { start, end } => {
            let Some((cv, d)) = ctx.curves() else {
                return vec![Value::Bool(false); n];
            };
            let cc = CurveContext {
                curves: cv,
                domain: Domain::Curve,
            };
            let (s, e) = (ints(start, &cc), ints(end, &cc));
            let mut sel = vec![false; cv.positions.len()];
            for c in 0..cv.curves_len() {
                let r = cv.points(c);
                for (k, p) in r.clone().enumerate() {
                    sel[p] = (k as i32) < s[c] || ((r.len() - 1 - k) as i32) < e[c];
                }
            }
            if d == Domain::Curve {
                (0..cv.curves_len())
                    .map(|c| Value::Bool(cv.points(c).any(|p| sel[p])))
                    .collect()
            } else {
                sel.into_iter().map(Value::Bool).collect()
            }
        }
        Topology::ShortestEdgePaths {
            end,
            cost,
            total_cost,
        } => {
            let Some((m, d)) = ctx.mesh() else {
                return zero();
            };
            let (next, total) = shortest_edge_paths(
                m,
                &bools(
                    end,
                    &MeshContext {
                        mesh: m,
                        domain: Domain::Point,
                    },
                ),
                &floats(
                    cost,
                    &MeshContext {
                        mesh: m,
                        domain: Domain::Edge,
                    },
                ),
            );
            let col = if *total_cost {
                super::geometry::Column::Float(
                    total
                        .into_iter()
                        .map(|c| if c.is_finite() { c } else { 0.0 })
                        .collect(),
                )
            } else {
                super::geometry::Column::Int(next.into())
            };
            m.adapt(&col, Domain::Point, d).values()
        }
        Topology::EdgePathsToSelection { start, next } => {
            let Some((m, d)) = ctx.mesh() else {
                return vec![Value::Bool(false); n];
            };
            let pc = MeshContext {
                mesh: m,
                domain: Domain::Point,
            };
            let sel = edge_paths_to_selection(m, &bools(start, &pc), &ints(next, &pc));
            m.adapt(&super::geometry::Column::Bool(sel.into()), Domain::Edge, d)
                .values()
        }
        Topology::EdgesToFaceGroups { boundary } => {
            let Some((m, d)) = ctx.mesh() else {
                return zero();
            };
            let groups = edges_to_face_groups(
                m,
                &bools(
                    boundary,
                    &MeshContext {
                        mesh: m,
                        domain: Domain::Edge,
                    },
                ),
            );
            if d == Domain::Face {
                int_out(groups)
            } else {
                m.adapt(
                    &super::geometry::Column::Int(groups.into()),
                    Domain::Face,
                    d,
                )
                .values()
            }
        }
        Topology::FaceGroupBoundaries { group } => {
            let Some((m, d)) = ctx.mesh() else {
                return vec![Value::Bool(false); n];
            };
            let g = ints(
                group,
                &MeshContext {
                    mesh: m,
                    domain: Domain::Face,
                },
            );
            let edges = m.edges();
            let index = edge_index(&edges);
            let mut first: Vec<Option<i32>> = vec![None; edges.len()];
            let mut boundary = vec![false; edges.len()];
            let mut uses = vec![0u32; edges.len()];
            for (f, &group) in g.iter().enumerate().take(m.faces_len()) {
                let face = m.face(f);
                for k in 0..face.len() {
                    let (a, b) = (face[k], face[(k + 1) % face.len()]);
                    let Some(&e) = index.get(&[a.min(b), a.max(b)]) else {
                        continue;
                    };
                    uses[e] += 1;
                    match first[e] {
                        None => first[e] = Some(group),
                        Some(x) if x != group => boundary[e] = true,
                        _ => {}
                    }
                }
            }
            for e in 0..edges.len() {
                boundary[e] |= uses[e] == 1;
            }
            m.adapt(
                &super::geometry::Column::Bool(boundary.into()),
                Domain::Edge,
                d,
            )
            .values()
        }
        Topology::IndexOfNearest {
            position,
            group,
            has_neighbor,
        } => {
            let (p, g) = (position.evaluate(ctx), ints(group, ctx));
            let p: Vec<Vector3> = p.iter().map(|v| v.as_vector()).collect();
            let found = index_of_nearest(&p, &g);
            if *has_neighbor {
                found
                    .into_iter()
                    .map(|i| Value::Bool(i.is_some()))
                    .collect()
            } else {
                found
                    .into_iter()
                    .enumerate()
                    .map(|(k, i)| Value::Int(i.map(|i| i as i32).unwrap_or(k as i32)))
                    .collect()
            }
        }
        Topology::SampleUvSurface {
            geometry,
            value,
            uv_map,
            sample_uv,
            is_valid,
        } => sample_uv_surface(geometry, value, uv_map, sample_uv, *is_valid, ctx),
    }
}

/// Each point's curve.
pub(super) fn point_curves(c: &Curves) -> Vec<usize> {
    let mut out = vec![0; c.positions.len()];
    for k in 0..c.curves_len() {
        for p in c.points(k) {
            out[p] = k;
        }
    }
    out
}

#[derive(PartialEq)]
struct Visit(f32, usize);
impl Eq for Visit {}
impl PartialOrd for Visit {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Visit {
    // A min-heap on cost, ties by index so runs are repeatable.
    fn cmp(&self, o: &Self) -> std::cmp::Ordering {
        o.0.total_cmp(&self.0).then(o.1.cmp(&self.1))
    }
}

/// Dijkstra from every end point at once: each point's next point toward
/// its nearest end (its own index at an end or where none is reachable,
/// as Blender gives), and the cost of that path (infinite if none).
pub fn shortest_edge_paths(m: &Mesh, end: &[bool], cost: &[f32]) -> (Vec<i32>, Vec<f32>) {
    let edges = m.edges();
    let around = point_edges(m.positions.len(), &edges);
    let n = m.positions.len();
    let mut dist = vec![f32::INFINITY; n];
    let mut next: Vec<i32> = (0..n as i32).collect();
    let mut heap = BinaryHeap::new();
    for (p, d) in dist.iter_mut().enumerate().take(n) {
        if end.get(p).copied().unwrap_or(false) {
            *d = 0.0;
            heap.push(Visit(0.0, p));
        }
    }
    while let Some(Visit(d, p)) = heap.pop() {
        if d > dist[p] {
            continue;
        }
        for &e in &around[p] {
            let q = (edges[e][0] + edges[e][1]) as usize - p;
            let nd = d + cost.get(e).copied().unwrap_or(1.0).max(0.0);
            if nd < dist[q] {
                dist[q] = nd;
                next[q] = p as i32;
                heap.push(Visit(nd, q));
            }
        }
    }
    (next, dist)
}

/// The edges walked from each start point along `next`, stopping where a
/// point leads to itself, out of range, or somewhere already walked.
pub fn edge_paths_to_selection(m: &Mesh, start: &[bool], next: &[i32]) -> Vec<bool> {
    let edges = m.edges();
    let index = edge_index(&edges);
    let mut sel = vec![false; edges.len()];
    let mut seen = vec![false; m.positions.len()];
    for (s, _) in start.iter().enumerate().filter(|(_, b)| **b) {
        let mut p = s;
        let mut walked = Vec::new();
        loop {
            if seen[p] {
                break;
            }
            seen[p] = true;
            walked.push(p);
            let Some(q) = next.get(p).and_then(|&q| in_range(q, m.positions.len())) else {
                break;
            };
            if q == p {
                break;
            }
            let (a, b) = (p as u32, q as u32);
            if let Some(&e) = index.get(&[a.min(b), a.max(b)]) {
                sel[e] = true;
            } else {
                break;
            }
            p = q;
        }
        // Points stay walked only for this path: another may share them.
        for w in walked {
            seen[w] = false;
        }
    }
    sel
}

/// The paths from each start point along `next` as point lists, one per
/// start that moves, as Edge Paths to Curves gives.
pub fn edge_paths(m: &Mesh, start: &[bool], next: &[i32]) -> Vec<Vec<usize>> {
    let n = m.positions.len();
    let mut out = Vec::new();
    for (s, _) in start.iter().enumerate().filter(|(i, b)| **b && *i < n) {
        let mut path = vec![s];
        let mut on = vec![false; n];
        on[s] = true;
        let mut p = s;
        while let Some(q) = next.get(p).and_then(|&q| in_range(q, n)) {
            if q == p || on[q] {
                break;
            }
            on[q] = true;
            path.push(q);
            p = q;
        }
        if path.len() > 1 {
            out.push(path);
        }
    }
    out
}

/// Face groups: faces joined across non-boundary edges, ids in order of
/// each group's lowest face.
pub fn edges_to_face_groups(m: &Mesh, boundary: &[bool]) -> Vec<i32> {
    let edges = m.edges();
    let index = edge_index(&edges);
    let mut faces_of_edge: Vec<Vec<usize>> = vec![Vec::new(); edges.len()];
    for f in 0..m.faces_len() {
        let face = m.face(f);
        for k in 0..face.len() {
            let (a, b) = (face[k], face[(k + 1) % face.len()]);
            if let Some(&e) = index.get(&[a.min(b), a.max(b)]) {
                faces_of_edge[e].push(f);
            }
        }
    }
    let mut group = vec![-1i32; m.faces_len()];
    let mut next = 0;
    for f0 in 0..m.faces_len() {
        if group[f0] >= 0 {
            continue;
        }
        group[f0] = next;
        let mut stack = vec![f0];
        while let Some(f) = stack.pop() {
            let face = m.face(f);
            for k in 0..face.len() {
                let (a, b) = (face[k], face[(k + 1) % face.len()]);
                let Some(&e) = index.get(&[a.min(b), a.max(b)]) else {
                    continue;
                };
                if boundary.get(e).copied().unwrap_or(false) {
                    continue;
                }
                for &g in &faces_of_edge[e] {
                    if group[g] < 0 {
                        group[g] = next;
                        stack.push(g);
                    }
                }
            }
        }
        next += 1;
    }
    group
}

/// For each element the nearest other with the same group, by a uniform
/// grid per group, rings searched outward until no closer cell remains.
pub fn index_of_nearest(p: &[Vector3], group: &[i32]) -> Vec<Option<usize>> {
    let mut by_group: HashMap<i32, Vec<usize>> = HashMap::new();
    for (i, g) in group.iter().enumerate() {
        by_group.entry(*g).or_default().push(i);
    }
    let mut out = vec![None; p.len()];
    for members in by_group.values() {
        if members.len() < 2 {
            continue;
        }
        let lo = members.iter().fold(p[members[0]], |a, &i| a.min(p[i]));
        let hi = members.iter().fold(p[members[0]], |a, &i| a.max(p[i]));
        let size = hi - lo;
        let extent = size.x.max(size.y).max(size.z);
        // About two members a cell.
        let cell = if extent > 0.0 {
            (extent / (members.len() as f32 / 2.0).cbrt().max(1.0)).max(extent * 1e-6)
        } else {
            1.0
        };
        let key = |q: Vector3| {
            let r = (q - lo) * (1.0 / cell);
            [r.x.floor() as i32, r.y.floor() as i32, r.z.floor() as i32]
        };
        let mut grid: HashMap<[i32; 3], Vec<usize>> = HashMap::new();
        for &i in members {
            grid.entry(key(p[i])).or_default().push(i);
        }
        let dims = key(hi);
        let max_ring = dims[0].max(dims[1]).max(dims[2]) + 1;
        for &i in members {
            let c = key(p[i]);
            let mut best: Option<(f32, usize)> = None;
            for ring in 0..=max_ring {
                // Every point in ring r is at least (r − 1)·cell away.
                if let Some((d, _)) = best
                    && d < ((ring - 1).max(0) as f32 * cell).powi(2)
                {
                    break;
                }
                for dz in -ring..=ring {
                    for dy in -ring..=ring {
                        for dx in -ring..=ring {
                            if dx.abs().max(dy.abs()).max(dz.abs()) != ring {
                                continue;
                            }
                            let Some(list) = grid.get(&[c[0] + dx, c[1] + dy, c[2] + dz]) else {
                                continue;
                            };
                            for &j in list {
                                if j == i {
                                    continue;
                                }
                                let d = (p[j] - p[i]).length_sq();
                                if best.is_none_or(|(bd, bj)| d < bd || (d == bd && j < bj)) {
                                    best = Some((d, j));
                                }
                            }
                        }
                    }
                }
            }
            out[i] = best.map(|(_, j)| j);
        }
    }
    out
}

fn sample_uv_surface(
    geometry: &Geometry,
    value: &Field,
    uv_map: &Field,
    sample_uv: &Field,
    is_valid: bool,
    ctx: &dyn FieldContext,
) -> Vec<Value> {
    let n = ctx.size();
    let at: Vec<Vector3> = sample_uv
        .evaluate(ctx)
        .iter()
        .map(|v| v.as_vector())
        .collect();
    let Some(m) = geometry.mesh.as_ref() else {
        return vec![
            if is_valid {
                Value::Bool(false)
            } else {
                Value::Float(0.0)
            };
            n
        ];
    };
    let cc = MeshContext {
        mesh: m,
        domain: Domain::Corner,
    };
    let uv: Vec<Vector3> = uv_map.evaluate(&cc).iter().map(|v| v.as_vector()).collect();
    let vals = value.evaluate(&cc);
    let tris = m.triangle_corners();
    // Triangles binned on a grid over their UV bounds.
    let (mut lo, mut hi) = (
        Vector3::new(f32::INFINITY, f32::INFINITY, 0.0),
        Vector3::new(f32::NEG_INFINITY, f32::NEG_INFINITY, 0.0),
    );
    for t in &tris {
        for &c in t {
            lo = lo.min(uv[c]);
            hi = hi.max(uv[c]);
        }
    }
    let side = ((tris.len() as f32).sqrt().ceil() as i32).clamp(1, 512);
    let span = Vector3::new((hi.x - lo.x).max(1e-12), (hi.y - lo.y).max(1e-12), 1.0);
    let cell = |u: f32, v: f32| {
        let x = (((u - lo.x) / span.x) * side as f32).floor() as i32;
        let y = (((v - lo.y) / span.y) * side as f32).floor() as i32;
        (x.clamp(0, side - 1), y.clamp(0, side - 1))
    };
    let mut grid: Vec<Vec<usize>> = vec![Vec::new(); (side * side) as usize];
    for (k, t) in tris.iter().enumerate() {
        let (a, b, c) = (uv[t[0]], uv[t[1]], uv[t[2]]);
        let (x0, y0) = cell(a.x.min(b.x).min(c.x), a.y.min(b.y).min(c.y));
        let (x1, y1) = cell(a.x.max(b.x).max(c.x), a.y.max(b.y).max(c.y));
        for y in y0..=y1 {
            for x in x0..=x1 {
                grid[(y * side + x) as usize].push(k);
            }
        }
    }
    let zero = vals
        .first()
        .map(|v| super::geometry::Column::from_values(&[*v]).zero())
        .unwrap_or(Value::Float(0.0));
    at.iter()
        .map(|q| {
            let inside = q.x >= lo.x - 1e-6
                && q.x <= hi.x + 1e-6
                && q.y >= lo.y - 1e-6
                && q.y <= hi.y + 1e-6;
            let hit = inside
                .then(|| {
                    let (x, y) = cell(q.x, q.y);
                    grid[(y * side + x) as usize].iter().find_map(|&k| {
                        let t = tris[k];
                        barycentric(uv[t[0]], uv[t[1]], uv[t[2]], *q).map(|w| (t, w))
                    })
                })
                .flatten();
            match (hit, is_valid) {
                (h, true) => Value::Bool(h.is_some()),
                (None, false) => zero,
                (Some((t, w)), false) => mix3(vals[t[0]], vals[t[1]], vals[t[2]], w),
            }
        })
        .collect()
}

/// `q`'s barycentric weights in the 2D (xy) triangle `a b c`, if inside.
fn barycentric(a: Vector3, b: Vector3, c: Vector3, q: Vector3) -> Option<[f32; 3]> {
    let det = (b.x - a.x) * (c.y - a.y) - (c.x - a.x) * (b.y - a.y);
    if det.abs() < 1e-20 {
        return None;
    }
    let u = ((q.x - a.x) * (c.y - a.y) - (c.x - a.x) * (q.y - a.y)) / det;
    let v = ((b.x - a.x) * (q.y - a.y) - (q.x - a.x) * (b.y - a.y)) / det;
    let eps = -1e-5;
    (u >= eps && v >= eps && u + v <= 1.0 - eps).then_some([1.0 - u - v, u, v])
}

fn mix3(a: Value, b: Value, c: Value, w: [f32; 3]) -> Value {
    match (a, b, c) {
        (Value::Vector(a), Value::Vector(b), Value::Vector(c)) => {
            Value::Vector(a * w[0] + b * w[1] + c * w[2])
        }
        (Value::Color(a), Value::Color(b), Value::Color(c)) => {
            Value::Color(std::array::from_fn(|k| {
                a[k] * w[0] + b[k] * w[1] + c[k] * w[2]
            }))
        }
        (Value::Bool(_), ..) | (Value::Int(_), ..) => {
            // The nearest corner's, as Blender does for discrete types.
            let k = if w[0] >= w[1] && w[0] >= w[2] {
                0
            } else if w[1] >= w[2] {
                1
            } else {
                2
            };
            [a, b, c][k]
        }
        _ => Value::Float(a.as_float() * w[0] + b.as_float() * w[1] + c.as_float() * w[2]),
    }
}
