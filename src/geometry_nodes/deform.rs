//! Deformers — Cinema 4D's deformer objects, Blender's Simple Deform and
//! friends, Houdini's Bend and Twist — and falloff fields (C4D's Fields)
//! that limit them.
//!
//! Every deformer moves points: mesh points, cloud points, curve points
//! (Bézier handles carried with them) and instances' positions. Each takes
//! a `factor` field — 1 the full deformation, 0 none, between a blend — so
//! a falloff, a texture or a formula can confine it.
//!
//! The shaping deformers (Bend, Twist, Taper, Bulge, Shear) work along an
//! axis over the geometry's extent on it: `t` runs 0 → 1 from its lowest
//! point on the axis to its highest.

use super::field::{CurveContext, Field, FieldContext, InstanceContext, MeshContext, PointContext};
use super::geometry::{Column, Domain, Geometry, PointCloud, Value};
use crate::math::Vector3;

/// One of X, Y, Z.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    X,
    Y,
    Z,
}

impl Axis {
    pub fn from_name(s: &str) -> Option<Self> {
        Some(match s {
            "X" | "x" => Axis::X,
            "Y" | "y" => Axis::Y,
            "Z" | "z" => Axis::Z,
            _ => return None,
        })
    }

    pub fn vector(self) -> Vector3 {
        match self {
            Axis::X => Vector3::new(1.0, 0.0, 0.0),
            Axis::Y => Vector3::new(0.0, 1.0, 0.0),
            Axis::Z => Vector3::new(0.0, 0.0, 1.0),
        }
    }

    /// The axis a bend or shear leans toward: X for Y and Z, Y for X.
    fn toward(self) -> Vector3 {
        match self {
            Axis::X => Vector3::new(0.0, 1.0, 0.0),
            _ => Vector3::new(1.0, 0.0, 0.0),
        }
    }
}

/// Every point position a deformer moves, with the weight field evaluated
/// in each component's own context: `f(p, w)` gives the new position.
pub fn deform(
    geometry: &Geometry,
    factor: &Field,
    f: &dyn Fn(Vector3, f32) -> Vector3,
) -> Geometry {
    let mut g = geometry.clone();
    let weights = |field: &Field, ctx: &dyn FieldContext| -> Vec<f32> {
        field.evaluate(ctx).iter().map(|v| v.as_float()).collect()
    };
    if let Some(m) = &mut g.mesh {
        let w = weights(
            factor,
            &MeshContext {
                mesh: m,
                domain: Domain::Point,
            },
        );
        for (p, w) in m.positions.iter_mut().zip(w) {
            *p = f(*p, w);
        }
    }
    if let Some(p) = &mut g.points {
        let w = weights(factor, &PointContext(p));
        for (q, w) in p.positions.iter_mut().zip(w) {
            *q = f(*q, w);
        }
    }
    if let Some(c) = &mut g.curves {
        let w = weights(
            factor,
            &CurveContext {
                curves: c,
                domain: Domain::Point,
            },
        );
        for name in ["handle_left", "handle_right"] {
            if let Some(Column::Vector(h)) = c.point_attributes.get_mut(name) {
                for (q, w) in h.iter_mut().zip(&w) {
                    *q = f(*q, *w);
                }
            }
        }
        for (q, w) in c.positions.iter_mut().zip(w) {
            *q = f(*q, w);
        }
    }
    if let Some(inst) = &mut g.instances {
        let w = weights(factor, &InstanceContext(inst));
        for (m, w) in inst.transforms.iter_mut().zip(w) {
            let p = f(
                Vector3::new(m.elements[12], m.elements[13], m.elements[14]),
                w,
            );
            m.elements[12] = p.x;
            m.elements[13] = p.y;
            m.elements[14] = p.z;
        }
    }
    g
}

/// The geometry's lowest and highest coordinate along `axis`, and its
/// bounding box's centre.
fn extent(geometry: &Geometry, axis: Vector3) -> (f32, f32, Vector3) {
    let pts = super::sample::all_positions(geometry);
    let mut inst_pts = Vec::new();
    if let Some(i) = &geometry.instances {
        inst_pts.extend(
            i.transforms
                .iter()
                .map(|m| Vector3::new(m.elements[12], m.elements[13], m.elements[14])),
        );
    }
    let all: Vec<Vector3> = pts.into_iter().chain(inst_pts).collect();
    if all.is_empty() {
        return (0.0, 1.0, Vector3::ZERO);
    }
    let lo = all.iter().map(|p| p.dot(axis)).fold(f32::MAX, f32::min);
    let hi = all.iter().map(|p| p.dot(axis)).fold(f32::MIN, f32::max);
    let min = all.iter().fold(all[0], |a, p| a.min(*p));
    let max = all.iter().fold(all[0], |a, p| a.max(*p));
    (lo, if hi > lo { hi } else { lo + 1.0 }, (min + max) * 0.5)
}

fn blend(p: Vector3, q: Vector3, w: f32) -> Vector3 {
    p + (q - p) * w
}

/// Bend: the geometry curled along `axis` toward the next axis (X, or Y
/// for an X bend) through `angle` radians over its length — a column
/// bent into an arc. Negative bends the other way.
pub fn bend(geometry: &Geometry, axis: Axis, angle: f32, factor: &Field) -> Geometry {
    let (a, b) = (axis.vector(), axis.toward());
    let (lo, hi, _) = extent(geometry, a);
    let length = hi - lo;
    deform(geometry, factor, &|p, w| {
        let angle = angle * w;
        if angle.abs() < 1e-6 {
            return p;
        }
        let r = length / angle;
        let (s, x) = (p.dot(a) - lo, p.dot(b));
        let theta = s / r;
        let along = (r - x) * theta.sin();
        let across = r - (r - x) * theta.cos();
        p + a * (along - s) + b * (across - x)
    })
}

/// Twist: the geometry turned about `axis` by `angle` radians from its
/// bottom to its top.
pub fn twist(geometry: &Geometry, axis: Axis, angle: f32, factor: &Field) -> Geometry {
    let a = axis.vector();
    let (lo, hi, c) = extent(geometry, a);
    deform(geometry, factor, &|p, w| {
        let t = (p.dot(a) - lo) / (hi - lo);
        let q = crate::math::Quaternion::from_axis_angle(a, angle * t * w);
        let rel = p - c;
        c + rel.apply_quaternion(q)
    })
}

/// Taper: the geometry's cross-section scaled by `1 + amount × t` up
/// `axis` — narrowing (negative) or flaring (positive).
pub fn taper(geometry: &Geometry, axis: Axis, amount: f32, factor: &Field) -> Geometry {
    scale_across(geometry, axis, factor, &|t| 1.0 + amount * t)
}

/// Bulge: the cross-section swollen by `amount` at the middle of `axis`,
/// unchanged at the ends.
pub fn bulge(geometry: &Geometry, axis: Axis, amount: f32, factor: &Field) -> Geometry {
    scale_across(geometry, axis, factor, &|t| {
        1.0 + amount * 4.0 * t * (1.0 - t)
    })
}

fn scale_across(
    geometry: &Geometry,
    axis: Axis,
    factor: &Field,
    k: &dyn Fn(f32) -> f32,
) -> Geometry {
    let a = axis.vector();
    let (lo, hi, c) = extent(geometry, a);
    deform(geometry, factor, &|p, w| {
        let t = (p.dot(a) - lo) / (hi - lo);
        let rel = p - c;
        let along = a * rel.dot(a);
        let across = rel - along;
        blend(p, c + along + across * k(t), w)
    })
}

/// Shear: the geometry slanted toward the next axis by `amount` (its top
/// moved that far, its bottom not).
pub fn shear(geometry: &Geometry, axis: Axis, amount: f32, factor: &Field) -> Geometry {
    let (a, b) = (axis.vector(), axis.toward());
    let (lo, hi, _) = extent(geometry, a);
    deform(geometry, factor, &|p, w| {
        p + b * (amount * (p.dot(a) - lo) / (hi - lo) * w)
    })
}

/// Wave: points moved along `direction` by a sine wave of `amplitude` and
/// `wavelength` — running out in rings from `origin` (radial) or along X
/// (linear), its crests `phase` radians on.
pub fn wave(
    geometry: &Geometry,
    direction: Vector3,
    amplitude: f32,
    wavelength: f32,
    phase: f32,
    radial: bool,
    origin: Vector3,
    factor: &Field,
) -> Geometry {
    let d = if direction.length() > 0.0 {
        direction.normalize()
    } else {
        Vector3::UP
    };
    let k = std::f32::consts::TAU / wavelength.max(1e-6);
    deform(geometry, factor, &|p, w| {
        let rel = p - origin;
        let s = if radial {
            (rel - d * rel.dot(d)).length()
        } else {
            rel.x
        };
        p + d * (amplitude * (s * k - phase).sin() * w)
    })
}

/// Spherify: points pulled onto a sphere about the geometry's centre, at
/// their mean distance from it.
pub fn spherify(geometry: &Geometry, factor: &Field) -> Geometry {
    let pts = super::sample::all_positions(geometry);
    if pts.is_empty() {
        return geometry.clone();
    }
    let (_, _, c) = extent(geometry, Vector3::UP);
    let r = pts.iter().map(|p| p.distance_to(c)).sum::<f32>() / pts.len() as f32;
    deform(geometry, factor, &|p, w| {
        let d = p - c;
        if d.length() < 1e-9 {
            return p;
        }
        blend(p, c + d.normalize() * r, w)
    })
}

/// Lattice (free-form deformation): a `res`³ grid of control points
/// around the geometry, each moved by `offset` — a field evaluated on the
/// lattice's points — and the geometry carried smoothly with them
/// (Bernstein polynomials, so a lattice left still changes nothing).
pub fn lattice(geometry: &Geometry, res: [u32; 3], offset: &Field, factor: &Field) -> Geometry {
    let pts = super::sample::all_positions(geometry);
    if pts.is_empty() {
        return geometry.clone();
    }
    let n = res.map(|r| r.clamp(2, 16) as usize);
    let lo = pts.iter().fold(pts[0], |a, p| a.min(*p));
    let hi = pts.iter().fold(pts[0], |a, p| a.max(*p));
    let size = (hi - lo).max(Vector3::ONE * 1e-6);
    let mut lattice_pts = Vec::with_capacity(n[0] * n[1] * n[2]);
    for k in 0..n[2] {
        for j in 0..n[1] {
            for i in 0..n[0] {
                let f = Vector3::new(
                    i as f32 / (n[0] - 1) as f32,
                    j as f32 / (n[1] - 1) as f32,
                    k as f32 / (n[2] - 1) as f32,
                );
                lattice_pts.push(lo + Vector3::new(f.x * size.x, f.y * size.y, f.z * size.z));
            }
        }
    }
    let cloud = PointCloud {
        positions: lattice_pts.into(),
        ..Default::default()
    };
    let offsets: Vec<Vector3> = offset
        .evaluate(&PointContext(&cloud))
        .iter()
        .map(|v| v.as_vector())
        .collect();
    let binom = |n: usize, k: usize| -> f32 {
        (1..=k).fold(1.0f32, |acc, i| acc * (n - k + i) as f32 / i as f32)
    };
    let bern = |n: usize, i: usize, t: f32| {
        binom(n - 1, i) * t.powi(i as i32) * (1.0 - t).powi((n - 1 - i) as i32)
    };
    deform(geometry, factor, &|p, w| {
        let t = p - lo;
        let t = Vector3::new(
            (t.x / size.x).clamp(0.0, 1.0),
            (t.y / size.y).clamp(0.0, 1.0),
            (t.z / size.z).clamp(0.0, 1.0),
        );
        let mut d = Vector3::ZERO;
        for k in 0..n[2] {
            let bk = bern(n[2], k, t.z);
            for j in 0..n[1] {
                let bj = bern(n[1], j, t.y) * bk;
                for i in 0..n[0] {
                    d = d + offsets[i + n[0] * (j + n[1] * k)] * (bern(n[0], i, t.x) * bj);
                }
            }
        }
        p + d * w
    })
}

/// Smooth (Laplacian): `iterations` times, each point moved `strength` of
/// the way to the mean of its neighbours — along a mesh's edges, a curve's
/// points — weighted by `factor`.
pub fn smooth(geometry: &Geometry, iterations: u32, strength: f32, factor: &Field) -> Geometry {
    let mut g = geometry.clone();
    let iterations = iterations.min(1000);
    if let Some(m) = &mut g.mesh {
        let w: Vec<f32> = factor
            .evaluate(&MeshContext {
                mesh: m,
                domain: Domain::Point,
            })
            .iter()
            .map(|v| v.as_float())
            .collect();
        let mut nbrs: Vec<Vec<usize>> = vec![Vec::new(); m.positions.len()];
        for e in m.edges() {
            nbrs[e[0] as usize].push(e[1] as usize);
            nbrs[e[1] as usize].push(e[0] as usize);
        }
        for _ in 0..iterations {
            let old = m.positions.clone();
            let pos = m.positions.make_mut();
            for (i, ns) in nbrs.iter().enumerate() {
                if !ns.is_empty() {
                    let mean =
                        ns.iter().fold(Vector3::ZERO, |a, &j| a + old[j]) * (1.0 / ns.len() as f32);
                    pos[i] = old[i] + (mean - old[i]) * (strength * w[i]);
                }
            }
        }
    }
    if let Some(c) = &mut g.curves {
        let w: Vec<f32> = factor
            .evaluate(&CurveContext {
                curves: c,
                domain: Domain::Point,
            })
            .iter()
            .map(|v| v.as_float())
            .collect();
        for _ in 0..iterations {
            let old = c.positions.clone();
            for k in 0..c.curves_len() {
                let r = c.points(k);
                let n = r.len();
                for (j, i) in r.clone().enumerate() {
                    let ends = !c.cyclic[k] && (j == 0 || j + 1 == n);
                    if ends || n < 3 {
                        continue;
                    }
                    let (a, b) = (r.start + (j + n - 1) % n, r.start + (j + 1) % n);
                    let mean = (old[a] + old[b]) * 0.5;
                    c.positions[i] = old[i] + (mean - old[i]) * (strength * w[i]);
                }
            }
        }
    }
    g
}

/// Displace: points moved along `direction` (each point's normal when
/// `None`) by `height` — a field, a texture — times `strength`.
pub fn displace(
    geometry: &Geometry,
    height: &Field,
    strength: f32,
    direction: Option<Vector3>,
) -> Geometry {
    let mut g = geometry.clone();
    let along = |ctx: &dyn FieldContext, pos: &mut Vec<Vector3>| {
        let h: Vec<f32> = height.evaluate(ctx).iter().map(|v| v.as_float()).collect();
        let n = match direction {
            Some(d) => vec![d.normalize(); pos.len()],
            None => ctx.normal(),
        };
        for i in 0..pos.len() {
            pos[i] = pos[i] + n[i] * (h[i] * strength);
        }
    };
    if let Some(m) = &mut g.mesh {
        let snapshot = m.clone();
        along(
            &MeshContext {
                mesh: &snapshot,
                domain: Domain::Point,
            },
            &mut m.positions,
        );
    }
    if let Some(p) = &mut g.points {
        let snapshot = p.clone();
        along(&PointContext(&snapshot), &mut p.positions);
    }
    g
}

/// Explode: the mesh's faces torn apart — each pushed out along its normal
/// by `distance` × `factor` (a field on faces) and turned about its centre
/// by up to `rotation` radians at random.
pub fn explode(
    geometry: &Geometry,
    distance: f32,
    rotation: f32,
    seed: u32,
    factor: &Field,
) -> Geometry {
    let split = super::nodes::split_edges(geometry, &Field::from(true));
    let mut g = split.clone();
    let Some(m) = &mut g.mesh else {
        return g;
    };
    let ctx = MeshContext {
        mesh: split.mesh.as_ref().unwrap(),
        domain: Domain::Face,
    };
    let w: Vec<f32> = factor.evaluate(&ctx).iter().map(|v| v.as_float()).collect();
    let normals = m.face_normals();
    let centres = m.face_centers();
    let mut moved = m.positions.clone();
    for f in 0..m.faces_len() {
        let r = |c: u32| super::field::hash01(f as u32, seed, c) * 2.0 - 1.0;
        let axis = Vector3::new(r(0), r(1), r(2));
        let axis = if axis.length() > 1e-6 {
            axis.normalize()
        } else {
            Vector3::UP
        };
        let q = crate::math::Quaternion::from_axis_angle(axis, rotation * r(3) * w[f]);
        for &v in m.face(f) {
            let rel = m.positions[v as usize] - centres[f];
            moved[v as usize] =
                centres[f] + rel.apply_quaternion(q) + normals[f] * (distance * w[f]);
        }
    }
    m.positions = moved;
    g
}

/// The shape of a falloff field.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FalloffShape {
    /// 1 within `radius × (1 − softness)` of `a`, 0 beyond `radius`.
    Spherical,
    /// 0 at `a`, 1 at `a + b`, smooth between, held past the ends.
    Linear,
    /// 1 inside a box centred at `a` of size `b`, softening over
    /// `softness` inside its faces.
    Box,
    /// As Spherical about the line through `a` along `b` (a cylinder).
    Radial,
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = if e1 > e0 {
        ((x - e0) / (e1 - e0)).clamp(0.0, 1.0)
    } else if x < e0 {
        0.0
    } else {
        1.0
    };
    t * t * (3.0 - 2.0 * t)
}

pub(super) fn falloff(
    shape: FalloffShape,
    a: Vector3,
    b: Vector3,
    radius: f32,
    softness: f32,
    invert: bool,
    p: Vector3,
) -> f32 {
    let soft = softness.clamp(0.0, 1.0);
    let w = match shape {
        FalloffShape::Spherical => {
            1.0 - smoothstep(radius * (1.0 - soft), radius, p.distance_to(a))
        }
        FalloffShape::Radial => {
            let axis = if b.length() > 0.0 {
                b.normalize()
            } else {
                Vector3::UP
            };
            let rel = p - a;
            1.0 - smoothstep(
                radius * (1.0 - soft),
                radius,
                (rel - axis * rel.dot(axis)).length(),
            )
        }
        FalloffShape::Linear => {
            let len2 = b.length_sq().max(1e-12);
            smoothstep(0.0, 1.0, (p - a).dot(b) / len2)
        }
        FalloffShape::Box => {
            let half = b * 0.5;
            let s = soft * half.x.min(half.y).min(half.z);
            let inner = half - Vector3::ONE * s;
            let q = p - a;
            let out = Vector3::new(
                (q.x.abs() - inner.x).max(0.0),
                (q.y.abs() - inner.y).max(0.0),
                (q.z.abs() - inner.z).max(0.0),
            );
            1.0 - smoothstep(0.0, s.max(1e-6), out.length())
        }
    };
    if invert {
        1.0 - w
    } else {
        w
    }
}

/// Building falloff fields.
impl Field {
    pub fn falloff(
        shape: FalloffShape,
        a: Vector3,
        b: Vector3,
        radius: f32,
        softness: f32,
        invert: bool,
    ) -> Field {
        Field::Falloff {
            shape,
            a,
            b,
            radius,
            softness,
            invert,
        }
    }
}

pub(super) fn evaluate_falloff(
    shape: FalloffShape,
    a: Vector3,
    b: Vector3,
    radius: f32,
    softness: f32,
    invert: bool,
    ctx: &dyn FieldContext,
) -> Vec<Value> {
    ctx.position()
        .into_iter()
        .map(|p| Value::Float(falloff(shape, a, b, radius, softness, invert, p)))
        .collect()
}

/// A curve as a deformer reads it: its points, how far along each is, and a
/// frame carried along it without twisting.
struct Rail {
    points: Vec<Vector3>,
    along: Vec<f32>,
    tangents: Vec<Vector3>,
    normals: Vec<Vector3>,
    cyclic: bool,
}

impl Rail {
    /// The first curve of a geometry, with `toward` as near as may be to
    /// its first normal.
    fn new(curve: &Geometry, toward: Vector3) -> Option<Rail> {
        let g = super::curve_types::poly(curve);
        let c = g.curves.as_ref().filter(|c| c.curves_len() > 0)?;
        let cyclic = c.cyclic[0];
        let mut points: Vec<Vector3> = c.positions[c.points(0)].to_vec();
        points.dedup_by(|a, b| a.distance_to(*b) <= 0.0);
        if cyclic && points.len() > 1 {
            points.push(points[0]);
        }
        if points.len() < 2 {
            return None;
        }
        let n = points.len();
        let mut along = vec![0.0; n];
        for i in 1..n {
            along[i] = along[i - 1] + points[i].distance_to(points[i - 1]);
        }
        let tangents: Vec<Vector3> = (0..n)
            .map(|i| {
                let (a, b) = if cyclic {
                    (points[(i + n - 2) % (n - 1)], points[(i + 1) % (n - 1)])
                } else {
                    (points[i.saturating_sub(1)], points[(i + 1).min(n - 1)])
                };
                (b - a).normalize()
            })
            .collect();
        let first = toward - tangents[0] * tangents[0].dot(toward);
        let first = if first.length() > 1e-6 {
            first.normalize()
        } else {
            let other = if tangents[0].x.abs() < 0.9 {
                Vector3::new(1.0, 0.0, 0.0)
            } else {
                Vector3::UP
            };
            tangents[0].cross(other).normalize()
        };
        let mut normals = vec![first; n];
        for i in 1..n {
            let turn = crate::math::Quaternion::from_unit_vectors(tangents[i - 1], tangents[i]);
            let carried = normals[i - 1].apply_quaternion(turn);
            let square = carried - tangents[i] * tangents[i].dot(carried);
            normals[i] = if square.length() > 1e-6 {
                square.normalize()
            } else {
                normals[i - 1]
            };
        }
        Some(Rail {
            points,
            along,
            tangents,
            normals,
            cyclic,
        })
    }

    fn length(&self) -> f32 {
        *self.along.last().unwrap()
    }

    /// The place, tangent and normal `s` along it: round again past the end
    /// of a closed curve, straight on past the ends of an open one.
    fn at(&self, s: f32) -> (Vector3, Vector3, Vector3) {
        let length = self.length();
        let s = if self.cyclic { s.rem_euclid(length) } else { s };
        let last = self.points.len() - 1;
        if s <= 0.0 {
            return (
                self.points[0] + self.tangents[0] * s,
                self.tangents[0],
                self.normals[0],
            );
        }
        if s >= length {
            let over = s - length;
            return (
                self.points[last] + self.tangents[last] * over,
                self.tangents[last],
                self.normals[last],
            );
        }
        let i = self.along.partition_point(|a| *a <= s).clamp(1, last);
        let t = (s - self.along[i - 1]) / (self.along[i] - self.along[i - 1]).max(1e-20);
        let tangent = self.tangents[i - 1].lerp(self.tangents[i], t).normalize();
        let normal = self.normals[i - 1].lerp(self.normals[i], t);
        let normal = (normal - tangent * tangent.dot(normal)).normalize();
        (self.points[i - 1].lerp(self.points[i], t), tangent, normal)
    }
}

/// Spline Wrap (Blender's Curve modifier): the geometry laid along the first
/// curve of `curve`. Its extent on `axis` runs along the curve — from
/// `offset` to `offset + size`, both as shares of the curve's length — and
/// what lies off the axis keeps its distance from the curve, in a frame that
/// follows it without twisting. Past the ends of an open curve the geometry
/// goes straight on; a closed one it goes round again.
pub fn spline_wrap(
    geometry: &Geometry,
    curve: &Geometry,
    axis: Axis,
    offset: f32,
    size: f32,
    factor: &Field,
) -> Geometry {
    let (a, side) = (axis.vector(), axis.toward());
    let third = a.cross(side);
    let Some(rail) = Rail::new(curve, side) else {
        return geometry.clone();
    };
    let (lo, hi, centre) = extent(geometry, a);
    let length = rail.length();
    deform(geometry, factor, &|p, w| {
        let t = (p.dot(a) - lo) / (hi - lo);
        let (at, tangent, normal) = rail.at((offset + t * size) * length);
        let rel = p - centre;
        let q = at + normal * rel.dot(side) + tangent.cross(normal) * rel.dot(third);
        blend(p, q, w)
    })
}

/// The points of one part of a geometry and their named attributes.
fn parts(
    g: &mut Geometry,
) -> Vec<(
    &mut super::geometry::Shared<Vector3>,
    &mut super::geometry::Attributes,
)> {
    let mut out = Vec::new();
    if let Some(m) = &mut g.mesh {
        out.push((&mut m.positions, &mut m.point_attributes));
    }
    if let Some(p) = &mut g.points {
        out.push((&mut p.positions, &mut p.attributes));
    }
    if let Some(c) = &mut g.curves {
        out.push((&mut c.positions, &mut c.point_attributes));
    }
    out
}

/// The weights of a field on each part [`parts`] gives, in its order.
fn part_weights(g: &Geometry, factor: &Field) -> Vec<Vec<f32>> {
    let floats = |ctx: &dyn FieldContext| -> Vec<f32> {
        factor.evaluate(ctx).iter().map(|v| v.as_float()).collect()
    };
    let mut out = Vec::new();
    if let Some(m) = &g.mesh {
        out.push(floats(&MeshContext {
            mesh: m,
            domain: Domain::Point,
        }));
    }
    if let Some(p) = &g.points {
        out.push(floats(&PointContext(p)));
    }
    if let Some(c) = &g.curves {
        out.push(floats(&CurveContext {
            curves: c,
            domain: Domain::Point,
        }));
    }
    out
}

/// The attribute [`jiggle`] keeps each point's speed in.
pub const JIGGLE_VELOCITY: &str = "jiggle_velocity";

/// Jiggle: points that lag behind where they should be and swing past it, as
/// on springs. `geometry` is this frame's shape; `previous` is what this gave
/// for the last frame, with its speeds in [`JIGGLE_VELOCITY`] — the state of
/// a Simulation zone. Each point is drawn to its place with `stiffness` and
/// slowed with `damping` over `dt` seconds. `factor` is how far a point may
/// leave its place at all: 0 holds it there.
///
/// Where `previous` has not the same points, the shape starts at rest.
pub fn jiggle(
    geometry: &Geometry,
    previous: &Geometry,
    stiffness: f32,
    damping: f32,
    dt: f32,
    factor: &Field,
) -> Geometry {
    let weights = part_weights(geometry, factor);
    let mut g = geometry.clone();
    let mut before = previous.clone();
    let olds = parts(&mut before);
    let same = olds.len() == weights.len();
    let mut olds = olds.into_iter();
    // Steps short enough for the springs to stay steady.
    let (stiffness, damping, dt) = (stiffness.max(0.0), damping.max(0.0), dt.max(0.0));
    let steps = ((dt * (stiffness.sqrt() + damping) / 0.5).ceil() as usize).clamp(1, 256);
    let h = dt / steps as f32;
    for ((positions, attributes), w) in parts(&mut g).into_iter().zip(weights) {
        let old = olds.next().filter(|o| same && o.0.len() == positions.len());
        let mut speeds = vec![Vector3::ZERO; positions.len()];
        if let Some((was, had)) = old {
            let speed = match had.get(JIGGLE_VELOCITY) {
                Some(Column::Vector(v)) if v.len() == was.len() => Some(v),
                _ => None,
            };
            for (i, target) in positions.iter_mut().enumerate() {
                let (mut x, mut v) = (was[i], speed.map_or(Vector3::ZERO, |s| s[i]));
                for _ in 0..steps {
                    v = v + ((*target - x) * stiffness - v * damping) * h;
                    x = x + v * h;
                }
                speeds[i] = v * w[i].clamp(0.0, 1.0);
                *target = blend(*target, x, w[i].clamp(0.0, 1.0));
            }
        }
        attributes.insert(JIGGLE_VELOCITY.into(), Column::Vector(speeds.into()));
    }
    g
}

/// Collision: points inside `collider` — a closed mesh — are moved to the
/// nearest place on its surface, and `offset` beyond it; points outside but
/// nearer than `offset` are moved out to it. `factor` blends. Which way the
/// collider's faces are wound does not matter.
pub fn collision(
    geometry: &Geometry,
    collider: &Geometry,
    offset: f32,
    factor: &Field,
) -> Geometry {
    let Some(solid) = collider.realized_mesh().map(|m| m.to_buffer_geometry()) else {
        return geometry.clone();
    };
    let Ok(surface) = crate::brush::Surface::new(&solid) else {
        return geometry.clone();
    };
    // Directions no face of a made shape is likely to lie along. A ray
    // through an edge or a corner can count it twice, so three are asked
    // and two believed.
    let ways = [
        Vector3::new(0.431, 0.827, 0.361).normalize(),
        Vector3::new(-0.713, 0.289, 0.639).normalize(),
        Vector3::new(0.267, -0.534, -0.802).normalize(),
    ];
    let inside = |p: Vector3| {
        let odd = |way: Vector3| {
            let (mut from, mut crossings) = (p, 0);
            while let Some(hit) = surface.cast(from, way) {
                crossings += 1;
                let step = hit.at.distance_to(from).max(1e-6) * 1e-3 + 1e-6;
                from = hit.at + way * step;
                if crossings > 256 {
                    break;
                }
            }
            crossings % 2 == 1
        };
        ways.iter().filter(|w| odd(**w)).count() >= 2
    };
    deform(geometry, factor, &|p, w| {
        let touch = surface.nearest(p);
        let out = touch.at - p;
        let far = out.length();
        // On the surface itself there is no way to it: its own way out.
        let on = far <= 1e-5 * (1.0 + p.length());
        let q = if on {
            // Out is the side of the face that is not inside, whichever
            // way the face is wound.
            let reach = 1e-3 * (1.0 + p.length());
            let out = if inside(touch.at + touch.normal * reach) {
                -touch.normal
            } else {
                touch.normal
            };
            touch.at + out * offset
        } else if inside(p) {
            touch.at + out * (offset / far)
        } else if far < offset {
            touch.at - out * (offset / far)
        } else {
            p
        };
        blend(p, q, w)
    })
}

/// Wind: a flag's ripple. Waves `wavelength` long run along `along` at
/// `speed` wavelengths a second and move points by up to `amplitude` along
/// `direction`; `turbulence` (0 none, 1 as much again) adds a second,
/// slanting wave so that no two moments look alike. With `flag`, the end
/// lowest on `along` is held and the waves grow from it.
pub fn wind(
    geometry: &Geometry,
    direction: Vector3,
    along: Axis,
    amplitude: f32,
    wavelength: f32,
    speed: f32,
    time: f32,
    turbulence: f32,
    flag: bool,
    factor: &Field,
) -> Geometry {
    let a = along.vector();
    let across = a.cross(along.toward());
    let way = if direction.length() > 0.0 {
        direction.normalize()
    } else {
        across
    };
    let (lo, hi, _) = extent(geometry, a);
    let k = std::f32::consts::TAU / wavelength.abs().max(1e-6);
    let turn = std::f32::consts::TAU * speed * time;
    deform(geometry, factor, &|p, w| {
        let s = p.dot(a);
        let mut wave = (k * s - turn).sin();
        if turbulence != 0.0 {
            wave += turbulence * (1.7 * k * s + 1.3 * k * p.dot(across) - 2.3 * turn + 1.3).sin();
        }
        let grow = if flag { (s - lo) / (hi - lo) } else { 1.0 };
        p + way * (amplitude * wave * grow * w)
    })
}
