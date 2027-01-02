//! Looking a surface over: how it curves, how it leans, how it meets the next.

use super::reshape::{edge_faces, size_of};
use super::snap::triangles;
use super::CadError;
use crate::brep::{Body, Surface};
use crate::core::{BufferAttribute, BufferGeometry};
use crate::materials::MatcapMaterial;
use crate::math::Matrix4;
use crate::nurbs::{v3, Continuity, NurbsCurve, V3};
use crate::textures::{Texture, TextureFormat};
use std::collections::HashMap;
use std::sync::Arc;

/// How a surface bends at a point: two curvatures, 1 over a radius, along two
/// directions at right angles. One is above 0 where the surface bends away
/// from its normal, as a ball does.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bending {
    pub normal: V3,
    /// The larger first.
    pub curvature: [f64; 2],
    pub along: [V3; 2],
}

impl Bending {
    /// Along a direction in the surface.
    pub fn towards(&self, way: V3) -> f64 {
        let [a, b] = self.along.map(|d| v3::dot(d, way));
        let all = (a * a + b * b).max(f64::MIN_POSITIVE);
        (self.curvature[0] * a * a + self.curvature[1] * b * b) / all
    }

    pub fn mean(&self) -> f64 {
        0.5 * (self.curvature[0] + self.curvature[1])
    }

    /// The product of the two: 0 where a flat sheet could lie on it.
    pub fn gaussian(&self) -> f64 {
        self.curvature[0] * self.curvature[1]
    }

    /// The one further from 0.
    pub fn tightest(&self) -> f64 {
        let [a, b] = self.curvature;
        if a.abs() >= b.abs() {
            a
        } else {
            b
        }
    }

    fn sorted(normal: V3, a: (f64, V3), b: (f64, V3)) -> Bending {
        let (a, b) = if a.0 >= b.0 { (a, b) } else { (b, a) };
        Bending {
            normal,
            curvature: [a.0, b.0],
            along: [a.1, b.1],
        }
    }

    fn turned(self) -> Bending {
        let [a, b] = [0, 1].map(|k| (-self.curvature[k], self.along[k]));
        Bending::sorted(v3::scale(self.normal, -1.0), a, b)
    }
}

/// How a surface bends at its parameters. `None` where it has no one normal,
/// as at a cone's tip.
///
/// ```
/// use threers::brep::Surface;
/// use threers::cad::bending;
///
/// let ball = Surface::sphere([0.0; 3], 4.0);
/// let b = bending(&ball, 0.3, 0.2).unwrap();
/// assert!((b.mean() - 0.25).abs() < 1e-12);
/// ```
pub fn bending(surface: &Surface, u: f64, v: f64) -> Option<Bending> {
    let n = surface.normal(u, v)?;
    let p = surface.point(u, v);
    // Round an axis: once round it, and once along.
    let round = |centre: V3, axis: V3| {
        let d = v3::sub(p, centre);
        let out = v3::sub(d, v3::scale(axis, v3::dot(d, axis)));
        let away = v3::norm(out);
        let way = v3::normalize(v3::cross(axis, out))?;
        // By how much the normal turns with it.
        Some((v3::dot(n, out) / (away * away), way, v3::cross(n, way)))
    };
    Some(match surface {
        Surface::Plane { .. } => {
            let a = crate::nurbs::construct::perpendicular(n);
            Bending::sorted(n, (0.0, a), (0.0, v3::cross(n, a)))
        }
        Surface::Sphere { radius, .. } => {
            let a = crate::nurbs::construct::perpendicular(n);
            let k = 1.0 / radius;
            Bending::sorted(n, (k, a), (k, v3::cross(n, a)))
        }
        Surface::Cylinder { origin, axis, .. } => {
            let (k, a, b) = round(*origin, *axis)?;
            Bending::sorted(n, (k, a), (0.0, b))
        }
        Surface::Cone { apex, axis, .. } => {
            let (k, a, b) = round(*apex, *axis)?;
            Bending::sorted(n, (k, a), (0.0, b))
        }
        Surface::Torus {
            center,
            axis,
            minor,
            ..
        } => {
            let (k, a, b) = round(*center, *axis)?;
            Bending::sorted(n, (k, a), (1.0 / minor, b))
        }
        Surface::Nurbs(s) => {
            let d = s.derivatives_fixed(u, v, 2);
            let (su, sv) = (d[1][0], d[0][1]);
            // In a square frame on the surface.
            let x = v3::normalize(su)?;
            let y = v3::cross(n, x);
            let (a, b, c) = (v3::dot(su, x), v3::dot(sv, x), v3::dot(sv, y));
            if a.abs() * c.abs() <= 1e-14 * v3::norm(su) * v3::norm(sv) {
                return None;
            }
            let [uu, uv, vv] = [d[2][0], d[1][1], d[0][2]].map(|p| -v3::dot(p, n));
            // The way x is u over a; the way y is what is left of v.
            let xx = uu / (a * a);
            let xy = (uv - b * a * xx) / (a * c);
            let yy = (vv - b * b * xx - 2.0 * b * c * xy) / (c * c);
            let turn = 0.5 * (2.0 * xy).atan2(xx - yy);
            let (s, co) = turn.sin_cos();
            let one = v3::add(v3::scale(x, co), v3::scale(y, s));
            let two = v3::cross(n, one);
            let k = xx * co * co + 2.0 * xy * s * co + yy * s * s;
            Bending::sorted(n, (k, one), (xx + yy - k, two))
        }
    })
}

/// At the point of a face nearest to `p`, its normal pointing out of the
/// solid.
fn on_face(body: &Body, face: usize, p: V3) -> Option<Bending> {
    let f = &body.faces()[face];
    let s = &body.surfaces()[f.surface];
    let (u, v) = s.invert(p)?;
    let b = bending(s, u, v)?;
    Some(if f.flipped { b.turned() } else { b })
}

/// What [`inspect`] shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Check {
    /// How far each place leans, in degrees, for a part that is pulled out of
    /// a mould along `pull`: 90 faces along it, 0 stands upright. Green leans
    /// `least` or more, blue as much the other way, for the mould's other
    /// half, and red is between and would stick.
    Draft { pull: V3, least: f64 },
    /// Blue where it is hollow, green where it is flat, red where it bulges:
    /// full at a curvature of `most`.
    Curvature { of: Bent, most: f64 },
}

/// Which curvature to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Bent {
    Mean,
    /// The product of the two: green is what can be laid flat.
    Gaussian,
    /// Of the two, the one further from 0: where a cutter of a radius does not
    /// reach.
    Tightest,
}

/// A solid or a sheet coloured by a [`Check`].
#[derive(Debug, Clone)]
pub struct Inspected {
    /// With the exact normals, and colours in its `color` attribute that a
    /// white material shows.
    pub mesh: BufferGeometry,
    /// The least and the most there is, and where.
    pub least: (f64, V3),
    pub most: (f64, V3),
    /// The same for each face.
    pub faces: Vec<[f64; 2]>,
}

impl Inspected {
    /// The mesh without its colours, for [`zebra`].
    pub fn plain(&self) -> BufferGeometry {
        let mut mesh = BufferGeometry::new();
        for name in ["position", "normal"] {
            if let Some(a) = self.mesh.get_attribute(name) {
                mesh.set_attribute(name, a.clone());
            }
        }
        mesh
    }
}

/// Colours a body by how it leans or bends.
///
/// ```
/// use threers::brep::Body;
/// use threers::cad::{inspect, Check};
///
/// let rod = Body::cylinder([0.0; 3], [0.0, 0.0, 1.0], 5.0, 20.0);
/// let check = Check::Draft { pull: [0.0, 0.0, 1.0], least: 2.0 };
/// let seen = inspect(&rod, check, 1e-2)?;
/// // Its ends face the mould's two halves, and its side stands upright.
/// assert!((seen.most.0 - 90.0).abs() < 1e-9 && (seen.least.0 + 90.0).abs() < 1e-9);
/// assert!(seen.faces.iter().any(|f| f[0].abs() < 1e-9 && f[1].abs() < 1e-9));
/// # Ok::<(), threers::cad::CadError>(())
/// ```
pub fn inspect(body: &Body, check: Check, tolerance: f64) -> Result<Inspected, CadError> {
    let fail = |m: &str| Err(CadError(m.into()));
    if !(tolerance > 0.0 && tolerance.is_finite()) {
        return fail("the tolerance is not above 0");
    }
    let pull = match check {
        Check::Draft { pull, least } => {
            if !(0.0..90.0).contains(&least) {
                return fail("the least draft is from 0 to 90 degrees");
            }
            match v3::normalize(pull).filter(|p| p.iter().all(|c| c.is_finite())) {
                Some(p) => p,
                None => return fail("the pull has no direction"),
            }
        }
        Check::Curvature { most, .. } if !(most > 0.0 && most.is_finite()) => {
            return fail("the curvature to show is not above 0");
        }
        Check::Curvature { .. } => [0.0; 3],
    };
    let mut body = body.clone();
    body.refine_edges(tolerance);
    let (mesh, _, face_of) = body.tessellate_faces(tolerance);
    let tris = triangles(&mesh, &Matrix4::identity());
    // Colours change across a face that is nearly flat too.
    let longest = size_of(body.vertices()) / 48.0;
    let mut points: Vec<f32> = Vec::new();
    let mut normals: Vec<f32> = Vec::new();
    let mut colors: Vec<f32> = Vec::new();
    let mut least = (f64::MAX, [0.0; 3]);
    let mut most = (f64::MIN, [0.0; 3]);
    let mut faces = vec![[f64::MAX, f64::MIN]; body.faces().len()];
    let mut known: HashMap<(usize, [u64; 3]), (V3, f64, bool)> = HashMap::new();
    for (t, i) in &tris {
        let face = face_of[*i] as usize;
        let flat = matches!(
            body.surfaces()[body.faces()[face].surface],
            Surface::Plane { .. }
        );
        let square = v3::cross(v3::sub(t[1], t[0]), v3::sub(t[2], t[0]));
        let own = v3::normalize(square).unwrap_or([0.0, 0.0, 1.0]);
        for t in divided(*t, if flat { f64::MAX } else { longest }) {
            for p in t {
                let key = (face, p.map(|c| (c + 0.0).to_bits()));
                let (n, value, sure) = *known.entry(key).or_insert_with(|| {
                    let b = on_face(&body, face, p);
                    let n = b.map_or(own, |b| b.normal);
                    let value = match (check, b) {
                        (Check::Draft { .. }, _) => {
                            v3::dot(n, pull).clamp(-1.0, 1.0).asin().to_degrees()
                        }
                        // A tip bends endlessly; what is round it shows that.
                        (_, None) => f64::NAN,
                        (Check::Curvature { of, .. }, Some(b)) => match of {
                            Bent::Mean => b.mean(),
                            Bent::Gaussian => b.gaussian(),
                            Bent::Tightest => b.tightest(),
                        },
                    };
                    (n, value, b.is_some())
                });
                if sure && value < least.0 {
                    least = (value, p);
                }
                if sure && value > most.0 {
                    most = (value, p);
                }
                if sure {
                    let f = &mut faces[face];
                    *f = [f[0].min(value), f[1].max(value)];
                }
                points.extend(p.map(|c| c as f32));
                normals.extend(n.map(|c| c as f32));
                colors.extend(color(check, value));
            }
        }
    }
    if least.0 > most.0 {
        return fail("there is no surface to look at");
    }
    let mut mesh = BufferGeometry::new();
    mesh.set_attribute("position", BufferAttribute::new(points, 3));
    mesh.set_attribute("normal", BufferAttribute::new(normals, 3));
    mesh.set_attribute("color", BufferAttribute::new(colors, 3));
    Ok(Inspected {
        mesh,
        least,
        most,
        faces,
    })
}

/// A triangle in pieces no longer than `longest`, or 256 of them.
fn divided(t: [V3; 3], longest: f64) -> Vec<[V3; 3]> {
    let long = (0..3).map(|k| v3::dist(t[k], t[(k + 1) % 3]));
    let long = long.fold(0.0, f64::max);
    let n = ((long / longest).ceil() as usize).clamp(1, 16);
    let at = |i: usize, j: usize| {
        let (a, b) = (i as f64 / n as f64, j as f64 / n as f64);
        [0, 1, 2].map(|k| t[0][k] * (1.0 - a - b) + t[1][k] * a + t[2][k] * b)
    };
    if n == 1 {
        return vec![t];
    }
    let mut out = Vec::with_capacity(n * n);
    for i in 0..n {
        for j in 0..n - i {
            out.push([at(i, j), at(i + 1, j), at(i, j + 1)]);
            if i + j + 1 < n {
                out.push([at(i + 1, j), at(i + 1, j + 1), at(i, j + 1)]);
            }
        }
    }
    out
}

fn color(check: Check, value: f64) -> [f32; 3] {
    match check {
        Check::Draft { least, .. } => {
            // What leans as asked does so but for rounding.
            if value >= least - 1e-6 && value > 1e-6 {
                [0.10, 0.55, 0.22]
            } else if value <= -least + 1e-6 && value < -1e-6 {
                [0.10, 0.28, 0.75]
            } else {
                [0.75, 0.07, 0.05]
            }
        }
        Check::Curvature { most, .. } => {
            let t = if value.is_finite() {
                (value / most).clamp(-1.0, 1.0) as f32
            } else {
                1.0
            };
            let (flat, end) = if t < 0.0 {
                ([0.12, 0.60, 0.20], [0.05, 0.12, 0.80])
            } else {
                ([0.12, 0.60, 0.20], [0.85, 0.06, 0.04])
            };
            // By way of cyan or yellow, to tell halfway from either end.
            let middle = if t < 0.0 {
                [0.05, 0.60, 0.75]
            } else {
                [0.85, 0.65, 0.05]
            };
            let t = 2.0 * t.abs();
            let mix =
                |a: [f32; 3], b: [f32; 3], t: f32| [0, 1, 2].map(|k| a[k] + (b[k] - a[k]) * t);
            if t < 1.0 {
                mix(flat, middle, t)
            } else {
                mix(middle, end, t - 1.0)
            }
        }
    }
}

/// A material that shows a surface as if it were polished and stood in a room
/// of `stripes` straight lamps. Where two surfaces meet, stripes that jump
/// show a crease, stripes with a kink show a jump in curvature, and stripes
/// that run on smoothly show neither.
///
/// It is only as good as the mesh's normals: those of [`inspect`] are exact.
pub fn zebra(stripes: u32) -> MatcapMaterial {
    const N: u32 = 512;
    let stripes = f64::from(stripes.clamp(1, 64));
    let mut data = Vec::with_capacity((N * N * 4) as usize);
    for y in 0..N {
        for x in 0..N {
            // Which way a surface faces that shows this place, and which way
            // it mirrors the eye.
            let at = |i: u32| (f64::from(i) + 0.5) / f64::from(N) * 2.0 - 1.0;
            let (nx, ny) = (at(x), -at(y));
            let nz = (1.0 - nx * nx - ny * ny).max(0.0).sqrt();
            let (ry, rz) = (2.0 * nz * ny, 2.0 * nz * nz - 1.0);
            let rx = 2.0 * nz * nx;
            // Its height over the lamps' ends, round them.
            let turn = ry.atan2((rz * rz + rx * rx).sqrt().copysign(rz + 1e-12));
            let phase = (turn / std::f64::consts::PI + 1.0) * stripes;
            let t = (phase.fract() - 0.5).abs() * 4.0 - 1.0;
            // As sharp as the picture is fine.
            let edge = f64::from(N) / (8.0 * stripes);
            let light = (0.5 + t * edge).clamp(0.0, 1.0);
            let v = (12.0 + 232.0 * light) as u8;
            data.extend([v, v, v, 255]);
        }
    }
    MatcapMaterial::new(Arc::new(Texture::new(
        N,
        N,
        TextureFormat::Rgba8UnormSrgb,
        data,
    )))
}

/// Lines standing on a curve, each as long as the curve is bent there.
#[derive(Debug, Clone, Default)]
pub struct Comb {
    /// From the curve outwards, away from the side it curls to.
    pub teeth: Vec<[V3; 2]>,
    /// The most it is bent, 1 over a radius, and where.
    pub most: (f64, V3),
}

impl Comb {
    /// The line along the ends, to draw with the teeth.
    pub fn tips(&self) -> Vec<V3> {
        self.teeth.iter().map(|t| t[1]).collect()
    }
}

/// A curvature comb of `teeth` along a curve, a curvature of 1 shown `scale`
/// long. A step in the ends is a jump in curvature, and a wave in them one in
/// the curve that the eye does not find.
///
/// ```
/// use threers::cad::comb;
/// use threers::nurbs::construct::circle;
///
/// let ring = circle([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], 4.0);
/// let c = comb(&ring, 50, 8.0);
/// assert!((c.most.0 - 0.25).abs() < 1e-9);
/// // 4 out to the curve and 2 further.
/// assert!(c.teeth.iter().all(|t| (t[1][0].hypot(t[1][1]) - 6.0).abs() < 1e-9));
/// ```
pub fn comb(curve: &NurbsCurve, teeth: usize, scale: f64) -> Comb {
    let mut out = Comb::default();
    let teeth = teeth.max(2);
    for i in 0..teeth {
        let u = curve.param_at(i as f64 / (teeth - 1) as f64);
        let d = curve.derivatives(u, 2);
        let speed = v3::dot(d[1], d[1]);
        // The bend, square to the way.
        let bend = if speed > 0.0 {
            let on = v3::scale(d[1], v3::dot(d[2], d[1]) / speed);
            v3::scale(v3::sub(d[2], on), 1.0 / speed)
        } else {
            [0.0; 3]
        };
        let k = v3::norm(bend);
        if k > out.most.0 || i == 0 {
            out.most = (k, d[0]);
        }
        out.teeth
            .push([d[0], v3::sub(d[0], v3::scale(bend, scale))]);
    }
    out
}

/// How two faces meet along an edge, at its worst.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgeJoint {
    /// Between the ways they face, in degrees: 0 is no crease.
    pub angle: f64,
    /// Where that is.
    pub at: V3,
    /// Between their curvatures across the edge, 1 over a radius.
    pub curvature: f64,
}

impl EdgeJoint {
    /// How smooth that is, where an angle in degrees and a difference in
    /// curvature up to these pass for none.
    pub fn continuity(&self, angle: f64, curvature: f64) -> Continuity {
        if self.angle > angle {
            Continuity::Position
        } else if self.curvature > curvature {
            Continuity::Tangent
        } else {
            Continuity::Curvature
        }
    }
}

/// Measures how smoothly the faces at an edge run into each other. `None` at
/// the edge of a sheet, and where a face has no normal.
pub fn edge_joint(body: &Body, edge: usize) -> Option<EdgeJoint> {
    let [a, b] = edge_faces(body).get(edge)?[..] else {
        return None;
    };
    let run = &body.edges()[edge].vertices;
    let run: Vec<V3> = run.iter().map(|&v| body.vertices()[v]).collect();
    let mut worst: Option<EdgeJoint> = None;
    for (i, &p) in run.iter().enumerate() {
        let (from, to) = (run[i.saturating_sub(1)], run[(i + 1).min(run.len() - 1)]);
        let way = v3::normalize(v3::sub(to, from))?;
        let (x, y) = (on_face(body, a, p)?, on_face(body, b, p)?);
        let sine = v3::norm(v3::cross(x.normal, y.normal));
        let angle = sine.atan2(v3::dot(x.normal, y.normal)).to_degrees();
        let across = |b: &Bending| b.towards(v3::cross(b.normal, way));
        let curvature = (across(&x) - across(&y)).abs();
        let w = worst.get_or_insert(EdgeJoint {
            angle,
            at: p,
            curvature,
        });
        if angle > w.angle {
            (w.angle, w.at) = (angle, p);
        }
        w.curvature = w.curvature.max(curvature);
    }
    worst
}
