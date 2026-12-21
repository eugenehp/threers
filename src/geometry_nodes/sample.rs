//! Fields that read *another* geometry — Sample Index, Sample Nearest,
//! Geometry Proximity, Raycast — and Accumulate Field, which reads the
//! elements before each one; and the statistics nodes compute from.

use std::sync::Arc;

use super::field::{CurveContext, Field, FieldContext, InstanceContext, MeshContext, PointContext};
use super::geometry::{Domain, Geometry, Value};
use crate::math::Vector3;

/// The component of `geometry` that has `domain`, as a field context: a
/// mesh for points, edges, faces and corners (a point cloud, then curve
/// points, standing in for points when there is no mesh), curves for the
/// curve domain, instances for the instance domain.
pub fn context_for(geometry: &Geometry, domain: Domain) -> Option<Box<dyn FieldContext + '_>> {
    match domain {
        Domain::Point => {
            if let Some(m) = &geometry.mesh {
                return Some(Box::new(MeshContext { mesh: m, domain }));
            }
            if let Some(p) = &geometry.points {
                return Some(Box::new(PointContext(p)));
            }
            geometry.curves.as_ref().map(|c| {
                Box::new(CurveContext {
                    curves: c,
                    domain: Domain::Point,
                }) as Box<dyn FieldContext>
            })
        }
        Domain::Edge | Domain::Face | Domain::Corner => geometry
            .mesh
            .as_ref()
            .map(|m| Box::new(MeshContext { mesh: m, domain }) as Box<dyn FieldContext>),
        Domain::Curve => geometry
            .curves
            .as_ref()
            .map(|c| Box::new(CurveContext { curves: c, domain }) as Box<dyn FieldContext>),
        Domain::Instance => geometry
            .instances
            .as_ref()
            .map(|i| Box::new(InstanceContext(i)) as Box<dyn FieldContext>),
    }
}

/// What a [`Field::Proximity`] measures to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProximityTarget {
    Points,
    Edges,
    Faces,
}

/// What a [`Field::Proximity`] gives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProximityOutput {
    /// The closest position on the target.
    Position,
    Distance,
}

/// What a [`Field::Raycast`] gives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RaycastOutput {
    IsHit,
    HitPosition,
    HitNormal,
    HitDistance,
}

/// How [`Field::Accumulate`] sums.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccumulateMode {
    /// Up to and including each element.
    Leading,
    /// Before each element.
    Trailing,
    /// Of all the elements (of its group).
    Total,
}

pub(super) fn sample_index(
    geometry: &Geometry,
    domain: Domain,
    value: &Field,
    index: &Field,
    clamp: bool,
    ctx: &dyn FieldContext,
) -> Vec<Value> {
    let src = context_for(geometry, domain)
        .map(|c| value.evaluate(c.as_ref()))
        .unwrap_or_default();
    let idx = index.evaluate(ctx);
    let zero = src.first().map(zero_like).unwrap_or(Value::Float(0.0));
    idx.iter()
        .map(|i| {
            let mut i = i.as_int();
            if clamp && !src.is_empty() {
                i = i.clamp(0, src.len() as i32 - 1);
            }
            if i >= 0 && (i as usize) < src.len() {
                src[i as usize]
            } else {
                zero
            }
        })
        .collect()
}

fn zero_like(v: &Value) -> Value {
    match v {
        Value::Float(_) => Value::Float(0.0),
        Value::Int(_) => Value::Int(0),
        Value::Bool(_) => Value::Bool(false),
        Value::Vector(_) => Value::Vector(Vector3::ZERO),
        Value::Color(_) => Value::Color([0.0; 4]),
        Value::Rotation(_) => Value::Rotation(crate::math::Quaternion::IDENTITY),
    }
}

/// A uniform grid over points, for nearest-point queries that do not scan
/// every point.
struct Grid {
    points: Vec<Vector3>,
    min: Vector3,
    cell: f32,
    dims: [usize; 3],
    cells: Vec<Vec<u32>>,
}

impl Grid {
    fn new(points: Vec<Vector3>) -> Self {
        let mut min = Vector3::new(f32::INFINITY, f32::INFINITY, f32::INFINITY);
        let mut max = -min;
        for p in &points {
            min = min.min(*p);
            max = max.max(*p);
        }
        if points.is_empty() {
            min = Vector3::ZERO;
            max = Vector3::ZERO;
        }
        let size = max - min;
        let volume = (size.x.max(1e-6) * size.y.max(1e-6) * size.z.max(1e-6)).max(1e-18);
        let cell = (volume / points.len().max(1) as f32)
            .cbrt()
            .max(size.x.max(size.y).max(size.z) / 64.0)
            .max(1e-6);
        let dims = [
            ((size.x / cell) as usize + 1).min(256),
            ((size.y / cell) as usize + 1).min(256),
            ((size.z / cell) as usize + 1).min(256),
        ];
        let mut cells = vec![Vec::new(); dims[0] * dims[1] * dims[2]];
        let mut g = Grid {
            points,
            min,
            cell,
            dims,
            cells: Vec::new(),
        };
        for (i, p) in g.points.iter().enumerate() {
            let c = g.cell_of(*p);
            cells[g.index(c)].push(i as u32);
        }
        g.cells = cells;
        g
    }

    fn cell_of(&self, p: Vector3) -> [i64; 3] {
        let d = (p - self.min) * (1.0 / self.cell);
        [
            (d.x.floor() as i64).clamp(0, self.dims[0] as i64 - 1),
            (d.y.floor() as i64).clamp(0, self.dims[1] as i64 - 1),
            (d.z.floor() as i64).clamp(0, self.dims[2] as i64 - 1),
        ]
    }

    fn index(&self, c: [i64; 3]) -> usize {
        (c[2] as usize * self.dims[1] + c[1] as usize) * self.dims[0] + c[0] as usize
    }

    /// The nearest point's index: rings of cells outward until the best
    /// found is nearer than any unvisited ring could be.
    fn nearest(&self, q: Vector3) -> Option<usize> {
        if self.points.is_empty() {
            return None;
        }
        let c = self.cell_of(q);
        let mut best: Option<(f32, usize)> = None;
        let max_ring = self.dims.iter().copied().max().unwrap_or(1) as i64;
        for ring in 0..=max_ring {
            for dz in -ring..=ring {
                for dy in -ring..=ring {
                    for dx in -ring..=ring {
                        if dx.abs().max(dy.abs()).max(dz.abs()) != ring {
                            continue;
                        }
                        let cc = [c[0] + dx, c[1] + dy, c[2] + dz];
                        if cc
                            .iter()
                            .zip(self.dims)
                            .any(|(&v, d)| v < 0 || v >= d as i64)
                        {
                            continue;
                        }
                        for &i in &self.cells[self.index(cc)] {
                            let d = self.points[i as usize].distance_to(q);
                            if best.map(|(b, _)| d < b).unwrap_or(true) {
                                best = Some((d, i as usize));
                            }
                        }
                    }
                }
            }
            if let Some((b, _)) = best {
                // Points outside rings 0..=ring are at least `ring` cells off
                // in some axis — beyond `ring × cell` minus the query's
                // offset in its own cell, so `ring × cell` with one cell of
                // slack.
                if b <= (ring as f32) * self.cell {
                    break;
                }
            }
        }
        best.map(|(_, i)| i)
    }
}

pub(super) fn sample_nearest(
    geometry: &Geometry,
    domain: Domain,
    value: &Field,
    position: &Field,
    ctx: &dyn FieldContext,
) -> Vec<Value> {
    let Some(src) = context_for(geometry, domain) else {
        return vec![Value::Float(0.0); ctx.size()];
    };
    let values = value.evaluate(src.as_ref());
    let grid = Grid::new(src.position());
    position
        .evaluate(ctx)
        .iter()
        .map(|q| match grid.nearest(q.as_vector()) {
            Some(i) => values[i],
            None => Value::Float(0.0),
        })
        .collect()
}

/// The closest point on segment `ab` to `p`.
fn closest_on_segment(p: Vector3, a: Vector3, b: Vector3) -> Vector3 {
    let ab = b - a;
    let t = if ab.length_sq() > 0.0 {
        ((p - a).dot(ab) / ab.length_sq()).clamp(0.0, 1.0)
    } else {
        0.0
    };
    a + ab * t
}

/// The closest point on triangle `abc` to `p` (Ericson, Real-Time
/// Collision Detection, 5.1.5).
pub(super) fn closest_on_triangle(p: Vector3, a: Vector3, b: Vector3, c: Vector3) -> Vector3 {
    let (ab, ac, ap) = (b - a, c - a, p - a);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = p - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return a + ab * (d1 / (d1 - d3));
    }
    let cp = p - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return a + ac * (d2 / (d2 - d6));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        return b + (c - b) * ((d4 - d3) / ((d4 - d3) + (d5 - d6)));
    }
    let denom = 1.0 / (va + vb + vc);
    a + ab * (vb * denom) + ac * (vc * denom)
}

fn triangles(geometry: &Geometry) -> Vec<[Vector3; 3]> {
    let Some(m) = geometry.realized_mesh() else {
        return Vec::new();
    };
    m.triangle_corners()
        .iter()
        .map(|t| t.map(|c| m.positions[m.corner_verts[c] as usize]))
        .collect()
}

pub(super) fn proximity(
    geometry: &Geometry,
    target: ProximityTarget,
    position: &Field,
    output: ProximityOutput,
    ctx: &dyn FieldContext,
) -> Vec<Value> {
    let geometry = &*super::curve_types::poly(geometry);
    let queries = position.evaluate(ctx);
    let closest: Vec<Option<Vector3>> = match target {
        ProximityTarget::Points => {
            let mut pts = Vec::new();
            if let Some(m) = geometry.realized_mesh() {
                pts.extend(m.positions);
            }
            if let Some(p) = &geometry.points {
                pts.extend_from_slice(&p.positions);
            }
            if let Some(c) = &geometry.curves {
                pts.extend_from_slice(&c.positions);
            }
            let grid = Grid::new(pts);
            queries
                .iter()
                .map(|q| grid.nearest(q.as_vector()).map(|i| grid.points[i]))
                .collect()
        }
        ProximityTarget::Edges => {
            let mut segs = Vec::new();
            if let Some(m) = geometry.realized_mesh() {
                segs.extend(
                    m.edges()
                        .iter()
                        .map(|e| (m.positions[e[0] as usize], m.positions[e[1] as usize])),
                );
            }
            if let Some(c) = &geometry.curves {
                for k in 0..c.curves_len() {
                    let r = c.points(k);
                    for i in r.start..r.end.saturating_sub(1) {
                        segs.push((c.positions[i], c.positions[i + 1]));
                    }
                }
            }
            queries
                .iter()
                .map(|q| {
                    let q = q.as_vector();
                    segs.iter()
                        .map(|(a, b)| closest_on_segment(q, *a, *b))
                        .min_by(|x, y| x.distance_to(q).total_cmp(&y.distance_to(q)))
                })
                .collect()
        }
        ProximityTarget::Faces => {
            let tris = triangles(geometry);
            queries
                .iter()
                .map(|q| {
                    let q = q.as_vector();
                    tris.iter()
                        .map(|t| closest_on_triangle(q, t[0], t[1], t[2]))
                        .min_by(|x, y| x.distance_to(q).total_cmp(&y.distance_to(q)))
                })
                .collect()
        }
    };
    queries
        .iter()
        .zip(closest)
        .map(|(q, c)| match (output, c) {
            (ProximityOutput::Position, Some(c)) => Value::Vector(c),
            (ProximityOutput::Distance, Some(c)) => Value::Float(c.distance_to(q.as_vector())),
            (ProximityOutput::Position, None) => Value::Vector(q.as_vector()),
            (ProximityOutput::Distance, None) => Value::Float(0.0),
        })
        .collect()
}

/// Möller–Trumbore: the distance along `dir` (unit) from `o` to triangle
/// `t`, if it is hit in front.
fn ray_triangle(o: Vector3, dir: Vector3, t: &[Vector3; 3]) -> Option<f32> {
    let (e1, e2) = (t[1] - t[0], t[2] - t[0]);
    let p = dir.cross(e2);
    let det = e1.dot(p);
    if det.abs() < 1e-12 {
        return None;
    }
    let inv = 1.0 / det;
    let s = o - t[0];
    let u = s.dot(p) * inv;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = s.cross(e1);
    let v = dir.dot(q) * inv;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let d = e2.dot(q) * inv;
    (d > 1e-6).then_some(d)
}

pub(super) fn raycast(
    geometry: &Geometry,
    position: &Field,
    direction: &Field,
    length: f32,
    output: RaycastOutput,
    ctx: &dyn FieldContext,
) -> Vec<Value> {
    let tris = triangles(geometry);
    let origins = position.evaluate(ctx);
    let dirs = direction.evaluate(ctx);
    origins
        .iter()
        .zip(dirs)
        .map(|(o, d)| {
            let (o, d) = (o.as_vector(), d.as_vector().normalize());
            let hit = tris
                .iter()
                .filter_map(|t| ray_triangle(o, d, t).map(|dist| (dist, t)))
                .filter(|(dist, _)| *dist <= length)
                .min_by(|a, b| a.0.total_cmp(&b.0));
            match (output, hit) {
                (RaycastOutput::IsHit, h) => Value::Bool(h.is_some()),
                (RaycastOutput::HitPosition, Some((dist, _))) => Value::Vector(o + d * dist),
                (RaycastOutput::HitNormal, Some((_, t))) => {
                    Value::Vector((t[1] - t[0]).cross(t[2] - t[0]).normalize())
                }
                (RaycastOutput::HitDistance, Some((dist, _))) => Value::Float(dist),
                (RaycastOutput::HitDistance, None) => Value::Float(0.0),
                (_, None) => Value::Vector(Vector3::ZERO),
            }
        })
        .collect()
}

pub(super) fn accumulate(
    value: &Field,
    group: Option<&Field>,
    mode: AccumulateMode,
    ctx: &dyn FieldContext,
) -> Vec<Value> {
    let values = value.evaluate(ctx);
    let groups: Vec<i32> = match group {
        Some(g) => g.evaluate(ctx).iter().map(|v| v.as_int()).collect(),
        None => vec![0; values.len()],
    };
    let vector = matches!(values.first(), Some(Value::Vector(_)));
    let add = |a: Value, b: Value| -> Value {
        if vector {
            Value::Vector(a.as_vector() + b.as_vector())
        } else {
            Value::Float(a.as_float() + b.as_float())
        }
    };
    let zero = if vector {
        Value::Vector(Vector3::ZERO)
    } else {
        Value::Float(0.0)
    };
    let mut running: std::collections::HashMap<i32, Value> = std::collections::HashMap::new();
    let mut out = Vec::with_capacity(values.len());
    for (v, g) in values.iter().zip(&groups) {
        let before = *running.get(g).unwrap_or(&zero);
        let after = add(before, *v);
        running.insert(*g, after);
        out.push(match mode {
            AccumulateMode::Leading => after,
            AccumulateMode::Trailing => before,
            AccumulateMode::Total => zero,
        });
    }
    if mode == AccumulateMode::Total {
        for (o, g) in out.iter_mut().zip(&groups) {
            *o = running[g];
        }
    }
    out
}

/// Attribute Statistic: of `value` over `geometry`'s `domain` where
/// `selection` holds — mean, min, max, sum, count, range and standard
/// deviation of the floats (vectors by component).
pub fn attribute_statistic(
    geometry: &Geometry,
    domain: Domain,
    value: &Field,
    selection: &Field,
) -> Statistics {
    let Some(ctx) = context_for(geometry, domain) else {
        return Statistics::default();
    };
    let sel = selection.evaluate(ctx.as_ref());
    let vals: Vec<Vector3> = value
        .evaluate(ctx.as_ref())
        .iter()
        .zip(&sel)
        .filter(|(_, s)| s.as_bool())
        .map(|(v, _)| v.as_vector())
        .collect();
    let n = vals.len();
    if n == 0 {
        return Statistics::default();
    }
    let sum = vals.iter().fold(Vector3::ZERO, |a, v| a + *v);
    let mean = sum * (1.0 / n as f32);
    let min = vals.iter().fold(vals[0], |a, v| a.min(*v));
    let max = vals.iter().fold(vals[0], |a, v| a.max(*v));
    let var = vals.iter().fold(Vector3::ZERO, |a, v| {
        let d = *v - mean;
        a + Vector3::new(d.x * d.x, d.y * d.y, d.z * d.z)
    }) * (1.0 / n as f32);
    let median = {
        let mid = |mut v: Vec<f32>| {
            v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            if n % 2 == 1 {
                v[n / 2]
            } else {
                (v[n / 2 - 1] + v[n / 2]) * 0.5
            }
        };
        Vector3::new(
            mid(vals.iter().map(|v| v.x).collect()),
            mid(vals.iter().map(|v| v.y).collect()),
            mid(vals.iter().map(|v| v.z).collect()),
        )
    };
    Statistics {
        mean,
        median,
        min,
        max,
        sum,
        count: n,
        range: max - min,
        standard_deviation: Vector3::new(var.x.sqrt(), var.y.sqrt(), var.z.sqrt()),
    }
}

/// What [`attribute_statistic`] gives (floats are each vector's x).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Statistics {
    pub mean: Vector3,
    /// Per component.
    pub median: Vector3,
    pub min: Vector3,
    pub max: Vector3,
    pub sum: Vector3,
    pub count: usize,
    pub range: Vector3,
    pub standard_deviation: Vector3,
}

/// Every position of a geometry — mesh points, cloud points, curve points,
/// instances realised.
pub fn all_positions(geometry: &Geometry) -> Vec<Vector3> {
    let mut pts = Vec::new();
    if let Some(m) = geometry.realized_mesh() {
        pts.extend(m.positions);
    }
    if let Some(p) = &geometry.points {
        pts.extend_from_slice(&p.positions);
    }
    if let Some(c) = &geometry.curves {
        pts.extend_from_slice(&c.positions);
    }
    pts
}

/// Bounding Box: the box around the geometry, as a cube mesh, with its
/// corners.
pub fn bounding_box(geometry: &Geometry) -> (Geometry, Vector3, Vector3) {
    let pts = all_positions(geometry);
    if pts.is_empty() {
        return (Geometry::default(), Vector3::ZERO, Vector3::ZERO);
    }
    let min = pts.iter().fold(pts[0], |a, p| a.min(*p));
    let max = pts.iter().fold(pts[0], |a, p| a.max(*p));
    let cube = super::nodes::mesh_cube(max - min);
    let centred = super::nodes::transform(&cube, (min + max) * 0.5, Vector3::ZERO, Vector3::ONE);
    (centred, min, max)
}

/// Domain Size: how many points, edges, faces and corners the mesh has, and
/// how many points, curves and instances the other components.
pub fn domain_size(geometry: &Geometry) -> [usize; 7] {
    let m = geometry.mesh.as_ref();
    [
        m.map(|m| m.positions.len()).unwrap_or(0),
        m.map(|m| m.edges().len()).unwrap_or(0),
        m.map(|m| m.faces_len()).unwrap_or(0),
        m.map(|m| m.corner_verts.len()).unwrap_or(0),
        geometry
            .points
            .as_ref()
            .map(|p| p.positions.len())
            .unwrap_or(0),
        geometry
            .curves
            .as_ref()
            .map(|c| c.curves_len())
            .unwrap_or(0),
        geometry.instances.as_ref().map(|i| i.len()).unwrap_or(0),
    ]
}

/// Building the sampling fields.
impl Field {
    pub fn sample_index(
        geometry: &Geometry,
        domain: Domain,
        value: Field,
        index: Field,
        clamp: bool,
    ) -> Field {
        Field::SampleIndex {
            geometry: Arc::new(geometry.clone()),
            domain,
            value: Arc::new(value),
            index: Arc::new(index),
            clamp,
        }
    }

    pub fn sample_nearest(
        geometry: &Geometry,
        domain: Domain,
        value: Field,
        position: Field,
    ) -> Field {
        Field::SampleNearest {
            geometry: Arc::new(geometry.clone()),
            domain,
            value: Arc::new(value),
            position: Arc::new(position),
        }
    }

    pub fn proximity(
        geometry: &Geometry,
        target: ProximityTarget,
        position: Field,
        output: ProximityOutput,
    ) -> Field {
        Field::Proximity {
            geometry: Arc::new(geometry.clone()),
            target,
            position: Arc::new(position),
            output,
        }
    }

    pub fn raycast(
        geometry: &Geometry,
        position: Field,
        direction: Field,
        length: f32,
        output: RaycastOutput,
    ) -> Field {
        Field::Raycast {
            geometry: Arc::new(geometry.clone()),
            position: Arc::new(position),
            direction: Arc::new(direction),
            length,
            output,
        }
    }

    pub fn accumulate(value: Field, group: Option<Field>, mode: AccumulateMode) -> Field {
        Field::Accumulate {
            value: Arc::new(value),
            group: group.map(Arc::new),
            mode,
        }
    }
}
