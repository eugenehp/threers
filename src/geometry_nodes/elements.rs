//! Geometry nodes from Blender's catalogue that reorder or rebuild
//! elements: Sort Elements, Set ID, Edge Paths to Curves, Interpolate
//! Curves (hair children from guides) and Set Curve Normal.

use std::collections::HashMap;

use super::field::{CurveContext, Field, InstanceContext, MeshContext, PointContext};
use super::geometry::{Column, Curves, Domain, Geometry, Mesh, PointCloud, Value};
use crate::math::Vector3;

fn bools(f: &Field, ctx: &dyn super::field::FieldContext) -> Vec<bool> {
    f.evaluate(ctx).iter().map(|v| v.as_bool()).collect()
}

fn ints(f: &Field, ctx: &dyn super::field::FieldContext) -> Vec<i32> {
    f.evaluate(ctx).iter().map(|v| v.as_int()).collect()
}

/// The new order of `n` elements: the selected ones sorted by group, then
/// key, then index, back into the places selected ones held; the others
/// stay put. `order[new] = old`.
fn sorted_order(selected: &[bool], group: &[i32], key: &[f32]) -> Vec<usize> {
    let n = selected.len();
    let slots: Vec<usize> = (0..n).filter(|&i| selected[i]).collect();
    let mut chosen = slots.clone();
    chosen.sort_by(|&a, &b| {
        group[a]
            .cmp(&group[b])
            .then(key[a].total_cmp(&key[b]))
            .then(a.cmp(&b))
    });
    let mut order: Vec<usize> = (0..n).collect();
    for (slot, old) in slots.into_iter().zip(chosen) {
        order[slot] = old;
    }
    order
}

fn gather_all(a: &super::geometry::Attributes, order: &[usize]) -> super::geometry::Attributes {
    a.iter()
        .map(|(k, c)| (k.clone(), c.gather(order)))
        .collect()
}

fn order_by(
    ctx: &dyn super::field::FieldContext,
    selection: &Field,
    group: &Field,
    key: &Field,
) -> Vec<usize> {
    let key: Vec<f32> = key.evaluate(ctx).iter().map(|v| v.as_float()).collect();
    sorted_order(&bools(selection, ctx), &ints(group, ctx), &key)
}

/// A mesh's points in a new order (`order[new] = old`), faces and edges
/// following.
fn permute_mesh_points(m: &Mesh, order: &[usize]) -> Mesh {
    let mut new_of = vec![0u32; order.len()];
    for (new, &old) in order.iter().enumerate() {
        new_of[old] = new as u32;
    }
    Mesh {
        positions: order.iter().map(|&o| m.positions[o]).collect(),
        face_offsets: m.face_offsets.clone(),
        corner_verts: m.corner_verts.iter().map(|&v| new_of[v as usize]).collect(),
        loose_edges: m
            .loose_edges
            .iter()
            .map(|e| [new_of[e[0] as usize], new_of[e[1] as usize]])
            .collect(),
        point_attributes: gather_all(&m.point_attributes, order),
        face_attributes: m.face_attributes.clone(),
        corner_attributes: m.corner_attributes.clone(),
    }
}

/// A mesh's faces in a new order, their corners moving with them.
fn permute_mesh_faces(m: &Mesh, order: &[usize]) -> Mesh {
    let mut corners = Vec::with_capacity(m.corner_verts.len());
    let mut offsets = vec![0u32];
    for &f in order {
        corners.extend(m.corner_range(f));
        offsets.push(corners.len() as u32);
    }
    Mesh {
        positions: m.positions.clone(),
        face_offsets: offsets.into(),
        corner_verts: corners.iter().map(|&c| m.corner_verts[c]).collect(),
        loose_edges: m.loose_edges.clone(),
        point_attributes: m.point_attributes.clone(),
        face_attributes: gather_all(&m.face_attributes, order),
        corner_attributes: gather_all(&m.corner_attributes, &corners),
    }
}

/// Curves in a new order, each with its points.
fn permute_curves(c: &Curves, order: &[usize]) -> Curves {
    let mut points = Vec::with_capacity(c.positions.len());
    let mut offsets = vec![0u32];
    for &k in order {
        points.extend(c.points(k));
        offsets.push(points.len() as u32);
    }
    Curves {
        positions: points.iter().map(|&p| c.positions[p]).collect(),
        curve_offsets: offsets.into(),
        cyclic: order
            .iter()
            .map(|&k| c.cyclic.get(k).copied().unwrap_or(false))
            .collect(),
        point_attributes: gather_all(&c.point_attributes, &points),
        curve_attributes: gather_all(&c.curve_attributes, order),
    }
}

/// Sort Elements: the selected elements of `domain` reordered by
/// `group_id`, then `sort_key` (ascending; ties keep their order), into
/// the places the selected ones held. Mesh points (faces and edges
/// renumbered to follow) and faces (with their corners), point-cloud
/// points, whole curves, and instances; other domains are left as they
/// are, as Blender leaves them.
pub fn sort_elements(
    geometry: &Geometry,
    domain: Domain,
    selection: &Field,
    group_id: &Field,
    sort_key: &Field,
) -> Geometry {
    let mut g = geometry.clone();
    if let Some(m) = &g.mesh {
        match domain {
            Domain::Point => {
                let order = order_by(
                    &MeshContext { mesh: m, domain },
                    selection,
                    group_id,
                    sort_key,
                );
                g.mesh = Some(permute_mesh_points(m, &order));
            }
            Domain::Face => {
                let order = order_by(
                    &MeshContext { mesh: m, domain },
                    selection,
                    group_id,
                    sort_key,
                );
                g.mesh = Some(permute_mesh_faces(m, &order));
            }
            _ => {}
        }
    }
    if let (Some(p), Domain::Point) = (&g.points, domain) {
        let order = order_by(&PointContext(p), selection, group_id, sort_key);
        g.points = Some(PointCloud {
            positions: order.iter().map(|&o| p.positions[o]).collect(),
            attributes: gather_all(&p.attributes, &order),
        });
    }
    if let (Some(c), Domain::Curve) = (&g.curves, domain) {
        let order = order_by(
            &CurveContext { curves: c, domain },
            selection,
            group_id,
            sort_key,
        );
        g.curves = Some(permute_curves(c, &order));
    }
    if let (Some(i), Domain::Instance) = (&g.instances, domain) {
        let order = order_by(&InstanceContext(i), selection, group_id, sort_key);
        let mut out = i.clone();
        out.reference_index = order.iter().map(|&o| i.reference_index[o]).collect();
        out.transforms = order.iter().map(|&o| i.transforms[o]).collect();
        out.attributes = gather_all(&i.attributes, &order);
        g.instances = Some(out);
    }
    g
}

/// Set ID: the `id` attribute — what Random Value and the other id-keyed
/// fields read — on the selected points (mesh, point cloud and curve
/// points) and instances; the rest keep theirs (their index if they had
/// none).
pub fn set_id(geometry: &Geometry, selection: &Field, id: &Field) -> Geometry {
    let apply = |attrs: &mut super::geometry::Attributes, ctx: &dyn super::field::FieldContext| {
        let (sel, new) = (bools(selection, ctx), ints(id, ctx));
        let mut col: Vec<i32> = match attrs.get("id") {
            Some(c) => c.values().iter().map(|v| v.as_int()).collect(),
            None => (0..sel.len() as i32).collect(),
        };
        for (k, s) in sel.iter().enumerate() {
            if *s {
                col[k] = new[k];
            }
        }
        attrs.insert("id".into(), Column::Int(col.into()));
    };
    let mut g = geometry.clone();
    if let Some(m) = &mut g.mesh {
        let ctx_mesh = m.clone();
        apply(
            &mut m.point_attributes,
            &MeshContext {
                mesh: &ctx_mesh,
                domain: Domain::Point,
            },
        );
    }
    if let Some(p) = &mut g.points {
        let snapshot = p.clone();
        apply(&mut p.attributes, &PointContext(&snapshot));
    }
    if let Some(c) = &mut g.curves {
        let snapshot = c.clone();
        apply(
            &mut c.point_attributes,
            &CurveContext {
                curves: &snapshot,
                domain: Domain::Point,
            },
        );
    }
    if let Some(i) = &mut g.instances {
        let snapshot = i.clone();
        apply(&mut i.attributes, &InstanceContext(&snapshot));
    }
    g
}

/// Edge Paths to Curves: a poly curve along each path from a `start` point
/// following `next` (a point's next point, as Shortest Edge Paths gives),
/// the mesh's point attributes carried onto the curve points.
pub fn edge_paths_to_curves(geometry: &Geometry, start: &Field, next: &Field) -> Geometry {
    let Some(m) = geometry.mesh.as_ref() else {
        return Geometry::default();
    };
    let ctx = MeshContext {
        mesh: m,
        domain: Domain::Point,
    };
    let paths = super::topology::edge_paths(m, &bools(start, &ctx), &ints(next, &ctx));
    let mut c = Curves {
        curve_offsets: vec![0].into(),
        ..Default::default()
    };
    let mut from = Vec::new();
    for path in paths {
        c.positions.extend(path.iter().map(|&p| m.positions[p]));
        from.extend(path);
        c.curve_offsets.push(c.positions.len() as u32);
        c.cyclic.push(false);
    }
    c.point_attributes = gather_all(&m.point_attributes, &from);
    Geometry::from_curves(c)
}

/// The settings Interpolate Curves takes besides its geometry.
#[derive(Debug, Clone)]
pub struct InterpolateCurves {
    /// Each guide's up (curve domain), turned onto the child's `point_up`.
    pub guide_up: Option<Field>,
    /// Guides are only used by points of the same group (curve domain).
    pub guide_group: Field,
    pub point_up: Option<Field>,
    pub point_group: Field,
    /// How many guides each child follows, nearest first.
    pub max_neighbors: usize,
}

impl Default for InterpolateCurves {
    fn default() -> Self {
        Self {
            guide_up: None,
            guide_group: Field::from(0),
            point_up: None,
            point_group: Field::from(0),
            max_neighbors: 4,
        }
    }
}

/// A rotation taking unit `a` onto unit `b`, applied to `v` (Rodrigues).
fn rotate_onto(a: Vector3, b: Vector3, v: Vector3) -> Vector3 {
    let (a, b) = (a.normalize(), b.normalize());
    let axis = a.cross(b);
    let s = axis.length();
    let c = a.dot(b);
    if s < 1e-6 {
        if c > 0.0 {
            return v;
        }
        // Opposite: half a turn about any axis square to `a`.
        let k = if a.x.abs() < 0.9 {
            Vector3::new(1.0, 0.0, 0.0)
        } else {
            Vector3::new(0.0, 1.0, 0.0)
        };
        let k = (k - a * k.dot(a)).normalize();
        return k * (2.0 * k.dot(v)) - v;
    }
    let k = axis * (1.0 / s);
    v * c + k.cross(v) * s + k * (k.dot(v) * (1.0 - c))
}

/// Each curve resampled to `count` points evenly by length, as offsets from
/// its first point.
fn shape(c: &Curves, k: usize, count: usize) -> Vec<Vector3> {
    let pts: Vec<Vector3> = c.points(k).map(|p| c.positions[p]).collect();
    if pts.len() < 2 {
        return vec![Vector3::ZERO; count];
    }
    let mut acc = vec![0.0f32];
    for w in pts.windows(2) {
        acc.push(acc.last().unwrap() + w[0].distance_to(w[1]));
    }
    let total = *acc.last().unwrap();
    (0..count)
        .map(|j| {
            let t = if count > 1 {
                total * j as f32 / (count - 1) as f32
            } else {
                0.0
            };
            let s = acc.partition_point(|&a| a <= t).clamp(1, pts.len() - 1);
            let span = acc[s] - acc[s - 1];
            let u = if span > 0.0 {
                (t - acc[s - 1]) / span
            } else {
                0.0
            };
            pts[s - 1].lerp(pts[s], u) - pts[0]
        })
        .collect()
}

/// Interpolate Curves: a child curve at every point of `points`, shaped as
/// the weighted mean of its nearest guide curves' shapes (inverse-distance
/// weights between root and point, up to `max_neighbors` guides of the
/// same group), each guide's shape turned from its up onto the point's.
/// Children have as many points as the guide with the most. Points'
/// attributes become the children's curve attributes; the guides' point
/// attributes (floats, vectors) are interpolated onto the children's
/// points. The child's curve attributes `.closest_index` and
/// `.closest_weight` are the nearest guide and its weight.
pub fn interpolate_curves(guides: &Geometry, points: &Geometry, s: &InterpolateCurves) -> Geometry {
    let guides = super::curve_types::poly(guides);
    let Some(gc) = guides.curves.as_ref() else {
        return Geometry::default();
    };
    let pts: (
        Vec<Vector3>,
        super::geometry::Attributes,
        Vec<i32>,
        Option<Vec<Vector3>>,
    ) = if let Some(p) = &points.points {
        let ctx = PointContext(p);
        (
            p.positions.to_vec(),
            p.attributes.clone(),
            ints(&s.point_group, &ctx),
            s.point_up
                .as_ref()
                .map(|f| f.evaluate(&ctx).iter().map(|v| v.as_vector()).collect()),
        )
    } else if let Some(m) = &points.mesh {
        let ctx = MeshContext {
            mesh: m,
            domain: Domain::Point,
        };
        (
            m.positions.to_vec(),
            m.point_attributes.clone(),
            ints(&s.point_group, &ctx),
            s.point_up
                .as_ref()
                .map(|f| f.evaluate(&ctx).iter().map(|v| v.as_vector()).collect()),
        )
    } else {
        return Geometry::default();
    };
    let (positions, attrs, groups, ups) = pts;
    let n_guides = gc.curves_len();
    if n_guides == 0 || positions.is_empty() {
        return Geometry::default();
    }
    let cc = CurveContext {
        curves: gc,
        domain: Domain::Curve,
    };
    let guide_group = ints(&s.guide_group, &cc);
    let guide_up: Option<Vec<Vector3>> = s
        .guide_up
        .as_ref()
        .map(|f| f.evaluate(&cc).iter().map(|v| v.as_vector()).collect());
    let count = (0..n_guides)
        .map(|k| gc.points(k).len())
        .max()
        .unwrap_or(2)
        .max(2);
    let shapes: Vec<Vec<Vector3>> = (0..n_guides).map(|k| shape(gc, k, count)).collect();
    let roots: Vec<Vector3> = (0..n_guides)
        .map(|k| gc.positions[gc.points(k).start])
        .collect();
    let mut by_group: HashMap<i32, Vec<usize>> = HashMap::new();
    for (k, g) in guide_group.iter().enumerate() {
        by_group.entry(*g).or_default().push(k);
    }
    // For the guides' point attributes: each child point's place along its
    // guides, as a parameter 0..1.
    let guide_floats: Vec<(&String, &Column)> = gc
        .point_attributes
        .iter()
        .filter(|(_, c)| matches!(c, Column::Float(_) | Column::Vector(_)))
        .collect();
    let mut out = Curves {
        curve_offsets: vec![0].into(),
        ..Default::default()
    };
    let mut closest_index = Vec::new();
    let mut closest_weight = Vec::new();
    let mut kept = Vec::new();
    let mut point_cols: Vec<Vec<Value>> = vec![Vec::new(); guide_floats.len()];
    for (i, p) in positions.iter().enumerate() {
        let Some(cands) = by_group.get(&groups[i]) else {
            continue;
        };
        let mut near: Vec<(f32, usize)> = cands
            .iter()
            .map(|&k| ((roots[k] - *p).length(), k))
            .collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        near.truncate(s.max_neighbors.max(1));
        let weights: Vec<f32> = if near[0].0 < 1e-6 {
            near.iter()
                .enumerate()
                .map(|(j, _)| if j == 0 { 1.0 } else { 0.0 })
                .collect()
        } else {
            let w: Vec<f32> = near.iter().map(|(d, _)| 1.0 / d).collect();
            let sum: f32 = w.iter().sum();
            w.iter().map(|x| x / sum).collect()
        };
        // `j` indexes every neighbour's shape at once.
        #[allow(clippy::needless_range_loop)]
        for j in 0..count {
            let mut off = Vector3::ZERO;
            for ((_, k), w) in near.iter().zip(&weights) {
                let mut o = shapes[*k][j];
                if let (Some(gu), Some(pu)) = (&guide_up, &ups) {
                    o = rotate_onto(gu[*k], pu[i], o);
                }
                off = off + o * *w;
            }
            out.positions.push(*p + off);
            for (col, (_, src)) in point_cols.iter_mut().zip(&guide_floats) {
                let t = j as f32 / (count - 1) as f32;
                let mut acc_f = 0.0;
                let mut acc_v = Vector3::ZERO;
                for ((_, k), w) in near.iter().zip(&weights) {
                    let r = gc.points(*k);
                    let x = t * (r.len() - 1) as f32;
                    let (a, u) = ((x.floor() as usize).min(r.len() - 1), x - x.floor());
                    let b = (a + 1).min(r.len() - 1);
                    match src {
                        Column::Float(v) => {
                            acc_f += w * (v[r.start + a] + (v[r.start + b] - v[r.start + a]) * u)
                        }
                        Column::Vector(v) => {
                            acc_v = acc_v + v[r.start + a].lerp(v[r.start + b], u) * *w
                        }
                        _ => {}
                    }
                }
                col.push(if matches!(src, Column::Float(_)) {
                    Value::Float(acc_f)
                } else {
                    Value::Vector(acc_v)
                });
            }
        }
        out.curve_offsets.push(out.positions.len() as u32);
        out.cyclic.push(false);
        closest_index.push(near[0].1 as i32);
        closest_weight.push(weights[0]);
        kept.push(i);
    }
    for ((name, _), col) in guide_floats.iter().zip(point_cols) {
        out.point_attributes
            .insert((*name).clone(), Column::from_values(&col));
    }
    out.curve_attributes = gather_all(&attrs, &kept);
    // A point's own `radius` is not a curve's.
    out.curve_attributes.remove("radius");
    out.curve_attributes
        .insert(".closest_index".into(), Column::Int(closest_index.into()));
    out.curve_attributes.insert(
        ".closest_weight".into(),
        Column::Float(closest_weight.into()),
    );
    Geometry::from_curves(out)
}

/// How Set Curve Normal turns a curve's normals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NormalMode {
    /// Rotation-minimising frames (the default), the twist a closed curve
    /// gathers spread evenly around it so the ends meet.
    MinimumTwist,
    /// Square to the tangent and the world's up (Blender's Z Up; Y is up
    /// here).
    Up,
    /// The `custom_normal` point attribute, made square to the tangent.
    Free,
}

/// Set Curve Normal: the normal mode of the selected curves (curve
/// attribute `normal_mode`, 0 to 2), and for Free their points'
/// `custom_normal`. Curve to Mesh, Sample Curve and the Normal input on
/// curves follow it.
pub fn set_curve_normal(
    geometry: &Geometry,
    selection: &Field,
    mode: NormalMode,
    normal: &Field,
) -> Geometry {
    let mut g = geometry.clone();
    let Some(c) = &mut g.curves else { return g };
    let snapshot = c.clone();
    let sel = bools(
        selection,
        &CurveContext {
            curves: &snapshot,
            domain: Domain::Curve,
        },
    );
    let mut modes: Vec<i32> = match c.curve_attributes.get("normal_mode") {
        Some(col) => col.values().iter().map(|v| v.as_int()).collect(),
        None => vec![0; c.curves_len()],
    };
    for (k, s) in sel.iter().enumerate() {
        if *s {
            modes[k] = mode as i32;
        }
    }
    c.curve_attributes
        .insert("normal_mode".into(), Column::Int(modes.into()));
    if mode == NormalMode::Free {
        let new: Vec<Vector3> = normal
            .evaluate(&CurveContext {
                curves: &snapshot,
                domain: Domain::Point,
            })
            .iter()
            .map(|v| v.as_vector())
            .collect();
        let mut col: Vec<Vector3> = match c.point_attributes.get("custom_normal") {
            Some(Column::Vector(v)) => v.to_vec(),
            _ => vec![Vector3::UP; c.positions.len()],
        };
        for (k, s) in sel.iter().enumerate() {
            if *s {
                for p in snapshot.points(k) {
                    col[p] = new[p];
                }
            }
        }
        c.point_attributes
            .insert("custom_normal".into(), Column::Vector(col.into()));
    }
    g
}

/// Curve `k`'s frames (tangent, normal, binormal) when a Set Curve Normal
/// chose its mode, else `None` (the plain rotation-minimising frames).
pub(super) fn curve_normal_frames(
    c: &Curves,
    k: usize,
    tangents: &[Vector3],
) -> Option<Vec<(Vector3, Vector3, Vector3)>> {
    let mode = c.curve_attributes.get("normal_mode")?.get(k).as_int();
    let r = c.points(k);
    let frame = |t: Vector3, n: Vector3| {
        let n = (n - t * n.dot(t)).normalize();
        (t, n, t.cross(n))
    };
    match mode {
        1 => Some(
            r.map(|i| {
                let t = tangents[i];
                let side = t.cross(Vector3::UP);
                frame(
                    t,
                    if side.length() > 1e-6 {
                        side
                    } else {
                        t.cross(Vector3::new(1.0, 0.0, 0.0))
                    },
                )
            })
            .collect(),
        ),
        2 => {
            let custom = match c.point_attributes.get("custom_normal") {
                Some(Column::Vector(v)) => v,
                _ => return None,
            };
            Some(r.map(|i| frame(tangents[i], custom[i])).collect())
        }
        _ => {
            // Minimum twist, closed: parallel transport, then the angle
            // the frame is off by on coming round spread along the curve.
            let pts: Vec<usize> = r.collect();
            let t0 = tangents[pts[0]];
            let mut n = if t0.cross(Vector3::UP).length() > 1e-3 {
                t0.cross(Vector3::UP).normalize()
            } else {
                t0.cross(Vector3::new(1.0, 0.0, 0.0)).normalize()
            };
            let mut out = Vec::with_capacity(pts.len());
            for &i in &pts {
                let t = tangents[i];
                n = (n - t * n.dot(t)).normalize();
                out.push((t, n, t.cross(n)));
            }
            if c.cyclic.get(k).copied().unwrap_or(false) && pts.len() > 2 {
                // Carry the last normal on to the first point and measure.
                let t = tangents[pts[0]];
                let carried = (n - t * n.dot(t)).normalize();
                let first = out[0].1;
                let angle = first.cross(carried).dot(t).atan2(first.dot(carried));
                let len = pts.len() as f32;
                for (j, f) in out.iter_mut().enumerate() {
                    let a = -angle * j as f32 / len;
                    let (t, n, b) = *f;
                    let n2 = n * a.cos() + b * a.sin();
                    *f = (t, n2, t.cross(n2));
                }
            }
            Some(out)
        }
    }
}
