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
