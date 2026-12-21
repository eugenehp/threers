//! More fields: procedural textures (Voronoi, Wave, Gradient), Color Ramp,
//! Float Curve, Vector Rotate, and the inputs that read topology — Spline
//! Parameter, Face Area, Edge Length, Mesh Island, Instance Rotation and
//! Scale.

use std::sync::Arc;

use super::field::{hash01, Field, FieldContext};
use super::geometry::{Column, Domain, Value};
use crate::math::{Euler, Quaternion, Vector3};

/// Which procedural texture a [`Field::Texture`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextureKind {
    /// Voronoi F1: `Distance` to the nearest feature point (Euclidean), or
    /// that cell's random `Color`.
    Voronoi,
    /// Bands along X (`param` the distortion), a sine wave in [0, 1].
    WaveBands,
    /// Rings about the origin, a sine wave in [0, 1].
    WaveRings,
    /// `x` clamped to [0, 1].
    GradientLinear,
    /// The angle about Z, from 0 to 1 around.
    GradientRadial,
    /// `1 − |v|`, clamped.
    GradientSpherical,
    /// Alternating unit cubes, 1 and 0.
    Checker,
    /// Ridged multifractal (terrain's sharp crests): inverted, squared
    /// noise summed over octaves, in [0, 1].
    Ridged,
    /// Bricks in rows along X and Y, every other row shifted half a
    /// brick: 1 on a brick, 0 in the mortar (`param` its width, a fraction
    /// of a brick's height).
    Brick,
}

/// Which output of a texture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextureOutput {
    /// The scalar: Voronoi's distance, a wave or gradient's value.
    Fac,
    /// Voronoi's cell colour (the value as grey for the others).
    Color,
}

/// What a [`Field::Input`] reads from the geometry it is evaluated on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputKind {
    /// How far along its curve a point is, 0 to 1 by length (curves).
    SplineFactor,
    /// The length along its curve to a point (curves).
    SplineLength,
    /// A point's index within its own curve (curves).
    SplineIndex,
    /// A curve's whole length, per point or per curve.
    CurveLength,
    /// Each face's area (faces; moved to other domains as an attribute).
    FaceArea,
    /// Each edge's length (edges).
    EdgeLength,
    /// The index of the connected piece of mesh an element is in.
    MeshIsland,
    /// An instance's Euler rotation (XYZ, radians).
    InstanceRotation,
    /// An instance's scale.
    InstanceScale,
    /// The angle between an edge's two faces' normals, 0 to π (0 flat).
    EdgeAngleUnsigned,
    /// As unsigned, negative where the edge is concave.
    EdgeAngleSigned,
    /// How many faces use an edge.
    EdgeFaceCount,
    /// How many corners a face has.
    FaceVertexCount,
    /// How many faces share an edge with a face.
    FaceNeighborCount,
    /// How many edges meet at a point.
    VertexEdgeCount,
    /// How many faces use a point.
    VertexFaceCount,
    /// How far a face's corners stray from its plane, at most.
    FacePlanarity,
}

fn hash3(c: [i32; 3], k: u32) -> f32 {
    let id = (c[0] as u32).wrapping_mul(73_856_093)
        ^ (c[1] as u32).wrapping_mul(19_349_663)
        ^ (c[2] as u32).wrapping_mul(83_492_791);
    hash01(id, 0x5eed, k)
}

/// Voronoi F1 at `p`: the distance to the nearest feature point (one per
/// unit cell, jittered by `randomness`) and that cell's colour.
fn voronoi(p: Vector3, randomness: f32) -> (f32, Vector3) {
    let base = [p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32];
    let mut best = (f32::INFINITY, Vector3::ZERO);
    for dz in -1..=1 {
        for dy in -1..=1 {
            for dx in -1..=1 {
                let c = [base[0] + dx, base[1] + dy, base[2] + dz];
                let feature = Vector3::new(
                    c[0] as f32 + 0.5 + (hash3(c, 0) - 0.5) * randomness,
                    c[1] as f32 + 0.5 + (hash3(c, 1) - 0.5) * randomness,
                    c[2] as f32 + 0.5 + (hash3(c, 2) - 0.5) * randomness,
                );
                let d = feature.distance_to(p);
                if d < best.0 {
                    best = (d, Vector3::new(hash3(c, 3), hash3(c, 4), hash3(c, 5)));
                }
            }
        }
    }
    best
}

pub(super) fn texture(
    kind: TextureKind,
    v: Vector3,
    scale: f32,
    param: f32,
    output: TextureOutput,
) -> Value {
    let fac = |f: f32| match output {
        TextureOutput::Fac => Value::Float(f),
        TextureOutput::Color => Value::Vector(Vector3::new(f, f, f)),
    };
    match kind {
        TextureKind::Voronoi => {
            let (d, c) = voronoi(v * scale, param);
            match output {
                TextureOutput::Fac => Value::Float(d),
                TextureOutput::Color => Value::Vector(c),
            }
        }
        TextureKind::WaveBands => {
            let x = v.x * scale * 20.0 + param * super::field::fbm(v * scale);
            fac(0.5 + 0.5 * (x - std::f32::consts::FRAC_PI_2).sin())
        }
        TextureKind::WaveRings => {
            let x = v.length() * scale * 20.0 + param * super::field::fbm(v * scale);
            fac(0.5 + 0.5 * (x - std::f32::consts::FRAC_PI_2).sin())
        }
        TextureKind::GradientLinear => fac(v.x.clamp(0.0, 1.0)),
        TextureKind::GradientRadial => {
            fac((v.y.atan2(v.x) / std::f32::consts::TAU).rem_euclid(1.0))
        }
        TextureKind::GradientSpherical => fac((1.0 - v.length()).max(0.0)),
        TextureKind::Ridged => {
            let p = v * scale;
            let (mut sum, mut amp, mut norm) = (0.0, 1.0, 0.0);
            for o in 0..5 {
                let n = super::field::fbm(
                    p * (1u32 << o) as f32 + Vector3::new(o as f32 * 17.3, 0.0, o as f32 * 9.1),
                );
                let ridge = 1.0 - (2.0 * n - 1.0).abs();
                sum += ridge * ridge * amp;
                norm += amp;
                amp *= 0.5;
            }
            fac(sum / norm)
        }
        TextureKind::Checker => {
            let p = v * scale;
            let s = p.x.floor() as i64 + p.y.floor() as i64 + p.z.floor() as i64;
            fac(if s.rem_euclid(2) == 0 { 1.0 } else { 0.0 })
        }
        TextureKind::Brick => {
            // Bricks twice as long as high.
            let p = v * scale;
            let row = p.y.floor();
            let x = p.x * 0.5
                + if (row as i64).rem_euclid(2) == 1 {
                    0.5
                } else {
                    0.0
                };
            let (fx, fy) = (x - x.floor(), p.y - row);
            let m = param.clamp(0.0, 0.5);
            let mortar = fx < m * 0.5 || fx > 1.0 - m * 0.5 || fy < m || fy > 1.0 - m;
            fac(if mortar { 0.0 } else { 1.0 })
        }
    }
}

/// A Color Ramp's stops: positions in [0, 1] with colours, sorted; linear
/// between them, constant past the ends.
pub(super) fn color_ramp(stops: &[(f32, [f32; 4])], t: f32) -> [f32; 4] {
    if stops.is_empty() {
        return [t, t, t, 1.0];
    }
    if t <= stops[0].0 {
        return stops[0].1;
    }
    for w in stops.windows(2) {
        let ((a, ca), (b, cb)) = (w[0], w[1]);
        if t <= b {
            let k = if b > a { (t - a) / (b - a) } else { 1.0 };
            return [0, 1, 2, 3].map(|i| ca[i] + (cb[i] - ca[i]) * k);
        }
    }
    stops[stops.len() - 1].1
}

/// A Float Curve: `points` (x, y) sorted by x, linear between them,
/// constant past the ends.
pub(super) fn float_curve(points: &[(f32, f32)], x: f32) -> f32 {
    color_ramp(
        &points
            .iter()
            .map(|&(x, y)| (x, [y, 0.0, 0.0, 0.0]))
            .collect::<Vec<_>>(),
        x,
    )[0]
}

/// How a [`Field::VectorRotate`] turns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RotateMode {
    /// About `axis` by `angle` radians.
    AxisAngle,
    /// By an Euler rotation (XYZ, radians) in `axis`; `angle` unused.
    Euler,
}

pub(super) fn rotate(
    mode: RotateMode,
    v: Vector3,
    center: Vector3,
    axis: Vector3,
    angle: f32,
) -> Vector3 {
    let q = match mode {
        RotateMode::AxisAngle => {
            let a = if axis.length() > 0.0 {
                axis.normalize()
            } else {
                Vector3::UP
            };
            Quaternion::from_axis_angle(a, angle)
        }
        RotateMode::Euler => Quaternion::from_euler(Euler::new(axis.x, axis.y, axis.z)),
    };
    (v - center).apply_quaternion(q) + center
}

pub(super) fn input(kind: InputKind, ctx: &dyn FieldContext) -> Vec<Value> {
    let n = ctx.size();
    let floats = |v: Vec<f32>| v.into_iter().map(Value::Float).collect::<Vec<_>>();
    match kind {
        InputKind::SplineFactor
        | InputKind::SplineLength
        | InputKind::SplineIndex
        | InputKind::CurveLength => {
            let Some((c, domain)) = ctx.curves() else {
                return vec![Value::Float(0.0); n];
            };
            let mut along = vec![0.0f32; c.positions.len()];
            let mut index = vec![0i32; c.positions.len()];
            let mut totals = vec![0.0f32; c.curves_len()];
            let mut total_of = vec![0.0f32; c.positions.len()];
            for k in 0..c.curves_len() {
                let r = c.points(k);
                let mut s = 0.0;
                for (j, i) in r.clone().enumerate() {
                    if j > 0 {
                        s += c.positions[i].distance_to(c.positions[i - 1]);
                    }
                    along[i] = s;
                    index[i] = j as i32;
                }
                if c.cyclic[k] && r.len() > 2 {
                    s += c.positions[r.end - 1].distance_to(c.positions[r.start]);
                }
                totals[k] = s;
                for i in r {
                    total_of[i] = s;
                }
            }
            if domain == Domain::Curve {
                return match kind {
                    InputKind::CurveLength | InputKind::SplineLength => floats(totals),
                    _ => (0..c.curves_len()).map(|k| Value::Int(k as i32)).collect(),
                };
            }
            match kind {
                InputKind::SplineFactor => floats(
                    along
                        .iter()
                        .zip(&total_of)
                        .map(|(a, t)| if *t > 0.0 { a / t } else { 0.0 })
                        .collect(),
                ),
                InputKind::SplineLength => floats(along),
                InputKind::CurveLength => floats(total_of),
                _ => index.into_iter().map(Value::Int).collect(),
            }
        }
        InputKind::FaceArea => match ctx.mesh() {
            Some((m, d)) => m
                .adapt(&Column::Float(m.face_areas().into()), Domain::Face, d)
                .values(),
            None => vec![Value::Float(0.0); n],
        },
        InputKind::EdgeLength => match ctx.mesh() {
            Some((m, Domain::Edge)) => floats(
                m.edges()
                    .iter()
                    .map(|e| m.positions[e[0] as usize].distance_to(m.positions[e[1] as usize]))
                    .collect(),
            ),
            _ => vec![Value::Float(0.0); n],
        },
        InputKind::MeshIsland => match ctx.mesh() {
            Some((m, d)) => {
                let islands = mesh_islands(m);
                let col = Column::Int(islands.into());
                // Every point of a face is in one island: the face's mean is
                // that island exactly.
                m.adapt(&col, Domain::Point, d)
                    .values()
                    .into_iter()
                    .map(|v| Value::Int(v.as_int()))
                    .collect()
            }
            None => vec![Value::Int(0); n],
        },
        InputKind::EdgeAngleUnsigned
        | InputKind::EdgeAngleSigned
        | InputKind::EdgeFaceCount
        | InputKind::FaceVertexCount
        | InputKind::FaceNeighborCount
        | InputKind::VertexEdgeCount
        | InputKind::VertexFaceCount
        | InputKind::FacePlanarity => match ctx.mesh() {
            Some((m, d)) => {
                let (col, native) = topology(kind, m);
                m.adapt(&col, native, d).values()
            }
            None => vec![Value::Float(0.0); n],
        },
        InputKind::InstanceRotation | InputKind::InstanceScale => match ctx.instances() {
            Some(inst) => inst
                .transforms
                .iter()
                .map(|m| {
                    let (_, q, s) = m.decompose();
                    Value::Vector(if kind == InputKind::InstanceScale {
                        s
                    } else {
                        let e = Euler::from_quaternion(q, crate::math::EulerOrder::XYZ);
                        Vector3::new(e.x, e.y, e.z)
                    })
                })
                .collect(),
            None => vec![Value::Vector(Vector3::ZERO); n],
        },
    }
}

/// A topology input on its own domain.
fn topology(kind: InputKind, m: &super::geometry::Mesh) -> (Column, Domain) {
    let edges = m.edges();
    let edge_index: std::collections::HashMap<[u32; 2], usize> =
        edges.iter().enumerate().map(|(i, e)| (*e, i)).collect();
    let mut edge_faces: Vec<Vec<usize>> = vec![Vec::new(); edges.len()];
    for f in 0..m.faces_len() {
        let face = m.face(f);
        for i in 0..face.len() {
            let (a, b) = (face[i], face[(i + 1) % face.len()]);
            edge_faces[edge_index[&[a.min(b), a.max(b)]]].push(f);
        }
    }
    let ints = |v: Vec<usize>| Column::Int(v.into_iter().map(|x| x as i32).collect());
    match kind {
        InputKind::EdgeAngleUnsigned | InputKind::EdgeAngleSigned => {
            let normals = m.face_normals();
            let centres = m.face_centers();
            let angles = edge_faces
                .iter()
                .map(|fs| {
                    if fs.len() != 2 {
                        return 0.0;
                    }
                    let (a, b) = (normals[fs[0]], normals[fs[1]]);
                    let angle = a.dot(b).clamp(-1.0, 1.0).acos();
                    // Concave where the other face's centre is in front of
                    // the first face.
                    let concave = (centres[fs[1]] - centres[fs[0]]).dot(a) > 1e-7;
                    if kind == InputKind::EdgeAngleSigned && concave {
                        -angle
                    } else {
                        angle
                    }
                })
                .collect();
            (Column::Float(angles), Domain::Edge)
        }
        InputKind::EdgeFaceCount => (
            ints(edge_faces.iter().map(|f| f.len()).collect()),
            Domain::Edge,
        ),
        InputKind::FaceVertexCount => (
            ints((0..m.faces_len()).map(|f| m.face(f).len()).collect()),
            Domain::Face,
        ),
        InputKind::FaceNeighborCount => {
            let mut nbrs: Vec<std::collections::BTreeSet<usize>> =
                vec![Default::default(); m.faces_len()];
            for fs in &edge_faces {
                for &a in fs {
                    for &b in fs {
                        if a != b {
                            nbrs[a].insert(b);
                        }
                    }
                }
            }
            (ints(nbrs.iter().map(|s| s.len()).collect()), Domain::Face)
        }
        InputKind::VertexEdgeCount => {
            let mut c = vec![0usize; m.positions.len()];
            for e in &edges {
                c[e[0] as usize] += 1;
                c[e[1] as usize] += 1;
            }
            (ints(c), Domain::Point)
        }
        InputKind::VertexFaceCount => {
            let mut c = vec![0usize; m.positions.len()];
            for f in 0..m.faces_len() {
                for &v in m.face(f) {
                    c[v as usize] += 1;
                }
            }
            (ints(c), Domain::Point)
        }
        _ => {
            // Face planarity.
            let normals = m.face_normals();
            let centres = m.face_centers();
            let p = (0..m.faces_len())
                .map(|f| {
                    m.face(f)
                        .iter()
                        .map(|&v| (m.positions[v as usize] - centres[f]).dot(normals[f]).abs())
                        .fold(0.0f32, f32::max)
                })
                .collect();
            (Column::Float(p), Domain::Face)
        }
    }
}

/// Each point's island: points joined by faces and loose edges, numbered
/// in order of their first point.
pub(super) fn mesh_islands(m: &super::geometry::Mesh) -> Vec<i32> {
    let mut parent: Vec<usize> = (0..m.positions.len()).collect();
    fn find(p: &mut [usize], mut i: usize) -> usize {
        while p[i] != i {
            p[i] = p[p[i]];
            i = p[i];
        }
        i
    }
    for e in m.edges() {
        let (a, b) = (
            find(&mut parent, e[0] as usize),
            find(&mut parent, e[1] as usize),
        );
        if a != b {
            parent[a.max(b)] = a.min(b);
        }
    }
    let mut number = std::collections::HashMap::new();
    (0..m.positions.len())
        .map(|i| {
            let r = find(&mut parent, i);
            let next = number.len() as i32;
            *number.entry(r).or_insert(next)
        })
        .collect()
}

/// Building the texture and utility fields.
impl Field {
    pub fn texture(
        kind: TextureKind,
        vector: Field,
        scale: f32,
        param: f32,
        output: TextureOutput,
    ) -> Field {
        Field::Texture {
            kind,
            vector: Arc::new(vector),
            scale,
            param,
            output,
        }
    }

    pub fn color_ramp(factor: Field, stops: Vec<(f32, [f32; 4])>) -> Field {
        let mut stops = stops;
        stops.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        Field::ColorRamp(Arc::new(factor), stops)
    }

    pub fn float_curve(value: Field, points: Vec<(f32, f32)>) -> Field {
        let mut points = points;
        points.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        Field::FloatCurve(Arc::new(value), points)
    }

    pub fn clamp(self, min: impl Into<Field>, max: impl Into<Field>) -> Field {
        use super::field::Binary;
        Field::binary(
            Binary::Minimum,
            Field::binary(Binary::Maximum, self, min.into()),
            max.into(),
        )
    }

    pub fn vector_rotate(
        vector: Field,
        center: Field,
        axis: Field,
        angle: Field,
        mode: RotateMode,
    ) -> Field {
        Field::VectorRotate {
            mode,
            vector: Arc::new(vector),
            center: Arc::new(center),
            axis: Arc::new(axis),
            angle: Arc::new(angle),
        }
    }

    pub fn input(kind: InputKind) -> Field {
        Field::Input(kind)
    }

    /// UV Unwrap of the faces in `selection`, cut along `seam` edges.
    pub fn uv_unwrap(selection: Field, seam: Field, margin: f32) -> Field {
        Field::UvUnwrap {
            selection: Arc::new(selection),
            seam: Arc::new(seam),
            margin,
        }
    }

    /// Pack UV Islands of the map `uv`.
    pub fn pack_uv_islands(uv: Field, selection: Field, margin: f32, rotate: bool) -> Field {
        Field::PackUvIslands {
            uv: Arc::new(uv),
            selection: Arc::new(selection),
            margin,
            rotate,
        }
    }
}
