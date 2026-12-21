//! Function nodes as Blender has them, beyond the basic arithmetic in
//! [`super::field`]: Noise Texture with Detail, Roughness, Lacunarity,
//! Distortion and the multifractal types; White Noise; Voronoi with F2,
//! Smooth F1, Distance to Edge and N-Sphere Radius under four distance
//! metrics; Map Range with stepped and smooth interpolation; Compare with
//! an epsilon and the vector and colour modes; Mix with colour blend modes;
//! Combine and Separate Color in RGB, HSV and HSL; Float to Integer;
//! Boolean Math's full set; Index Switch.
//!
//! Every input is a field, as in Blender — a scale or a step count can vary
//! per element.

use std::sync::Arc;

use super::eval::map;
use super::field::{hash01, Field, FieldContext};
use super::geometry::Value;
use crate::math::{Quaternion, Vector3};

/// Noise Texture's kinds (Blender 4.1's merged Musgrave types).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoiseType {
    /// Fractal Brownian motion, normalised to [0, 1].
    Fbm,
    Multifractal,
    HeteroTerrain,
    HybridMultifractal,
    RidgedMultifractal,
}

/// Voronoi's feature output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoronoiFeature {
    F1,
    F2,
    SmoothF1,
    DistanceToEdge,
    NSphereRadius,
}

/// How Voronoi measures distance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Metric {
    Euclidean,
    Manhattan,
    Chebyshev,
    Minkowski,
}

/// Which output of a texture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TexOut {
    /// Noise's Fac, Voronoi's Distance, White Noise's Value.
    Value,
    Color,
    /// Voronoi's feature point.
    Position,
    /// Voronoi's N-Sphere Radius.
    Radius,
}

/// Map Range's interpolation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapInterp {
    Linear,
    Stepped,
    SmoothStep,
    SmootherStep,
}

/// What Compare compares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompareType {
    Float,
    Int,
    /// Vectors, by a [`VectorMode`].
    Vector(VectorMode),
    /// Colours: Equal and Not Equal per channel, Brighter and Darker by
    /// mean.
    Color,
}

/// How Compare reduces two vectors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VectorMode {
    /// Every component compared.
    ElementWise,
    Length,
    Average,
    /// `a · b` against `c`.
    DotProduct,
    /// The angle between `a` and `b` against `angle`.
    Direction,
}

/// Compare's operations, Brighter and Darker for colours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompareOp {
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    Equal,
    NotEqual,
    Brighter,
    Darker,
}

/// Mix's colour blend modes, as Blender's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blend {
    Mix,
    Darken,
    Multiply,
    Burn,
    Lighten,
    Screen,
    Dodge,
    Add,
    Overlay,
    SoftLight,
    LinearLight,
    Difference,
    Exclusion,
    Subtract,
    Divide,
    Hue,
    Saturation,
    Color,
    Value,
}

/// The colour models of Combine and Separate Color.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorModel {
    Rgb,
    Hsv,
    Hsl,
}

/// Float to Integer's rounding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rounding {
    Round,
    Floor,
    Ceiling,
    Truncate,
}

/// Boolean Math's operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoolOp {
    And,
    Or,
    Not,
    Nand,
    Nor,
    Xnor,
    Xor,
    Imply,
    Nimply,
}

/// A function node — see the module docs.
#[derive(Debug, Clone, PartialEq)]
pub enum Function {
    /// Noise Texture: `kind` of fractal value noise of `vector` × `scale`,
    /// `detail` octaves past the first (the fraction blending the last),
    /// each `lacunarity` × finer and `roughness` × weaker, the position
    /// first pushed `distortion` along noise; `offset` and `gain` for the
    /// multifractals. Value is Fac; Color three decorrelated noises.
    Noise {
        kind: NoiseType,
        vector: Arc<Field>,
        scale: Arc<Field>,
        detail: Arc<Field>,
        roughness: Arc<Field>,
        lacunarity: Arc<Field>,
        offset: Arc<Field>,
        gain: Arc<Field>,
        distortion: Arc<Field>,
        output: TexOut,
    },
    /// White Noise: a hash of `vector` in [0, 1], or three as a colour.
    WhiteNoise { vector: Arc<Field>, output: TexOut },
    /// Voronoi Texture: `feature` of the cells around `vector` × `scale`,
    /// one feature point per cell jittered by `randomness`; `detail`
    /// octaves (Blender 4's fractal Voronoi, normalised) for F1, F2 and
    /// Smooth F1; `smoothness` for Smooth F1; `exponent` for Minkowski.
    Voronoi {
        feature: VoronoiFeature,
        metric: Metric,
        vector: Arc<Field>,
        scale: Arc<Field>,
        detail: Arc<Field>,
        roughness: Arc<Field>,
        lacunarity: Arc<Field>,
        smoothness: Arc<Field>,
        exponent: Arc<Field>,
        randomness: Arc<Field>,
        output: TexOut,
    },
    /// Map Range: `value` from `[from_min, from_max]` onto `[to_min,
    /// to_max]` by `interp` (`steps` for Stepped), the result clamped to the
    /// target range with `clamp`. Per component when any is a vector.
    MapRange {
        interp: MapInterp,
        clamp: bool,
        value: Arc<Field>,
        from_min: Arc<Field>,
        from_max: Arc<Field>,
        to_min: Arc<Field>,
        to_max: Arc<Field>,
        steps: Arc<Field>,
    },
    /// Compare, as Blender's: floats within `epsilon` are equal; `c` is the
    /// dot product's other side, `angle` the direction's.
    Compare {
        ty: CompareType,
        op: CompareOp,
        a: Arc<Field>,
        b: Arc<Field>,
        c: Arc<Field>,
        angle: Arc<Field>,
        epsilon: Arc<Field>,
    },
    /// Mix: `a` to `b` by `factor` (clamped to [0, 1] with `clamp_factor`;
    /// a vector factor mixes per component), colours by `blend`, the result
    /// clamped with `clamp_result`. `color` treats the inputs as colours.
    Mix {
        blend: Blend,
        color: bool,
        clamp_factor: bool,
        clamp_result: bool,
        factor: Arc<Field>,
        a: Arc<Field>,
        b: Arc<Field>,
    },
    /// Combine Color: three channels in `model` to an RGB vector.
    CombineColor {
        model: ColorModel,
        a: Arc<Field>,
        b: Arc<Field>,
        c: Arc<Field>,
    },
    /// Separate Color: channel `channel` (0–2) of an RGB vector in `model`.
    SeparateColor {
        model: ColorModel,
        color: Arc<Field>,
        channel: u8,
    },
    /// Float to Integer.
    FloatToInt {
        rounding: Rounding,
        value: Arc<Field>,
    },
    /// Boolean Math.
    Bool {
        op: BoolOp,
        a: Arc<Field>,
        b: Arc<Field>,
    },
    /// Index Switch: `items[index]`, zero outside them.
    IndexSwitch {
        index: Arc<Field>,
        items: Vec<Arc<Field>>,
    },
    /// A rotation node (Blender 4's Rotation socket): `op` on `inputs`, in
    /// the order [`RotationOp`] gives for each.
    Rotation {
        op: RotationOp,
        inputs: Vec<Arc<Field>>,
    },
}

/// What a [`Function::Rotation`] does, and the inputs it takes, in order.
/// Axes are threers's: Y is up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RotationOp {
    /// Axis, Angle → the rotation by Angle about Axis.
    AxisAngleToRotation,
    /// Euler (XYZ, radians) → a rotation.
    EulerToRotation,
    /// W, X, Y, Z → that quaternion, normalised.
    QuaternionToRotation,
    /// Rotation → its Euler angles (XYZ, radians).
    RotationToEuler,
    /// Rotation → its axis.
    RotationToAxis,
    /// Rotation → its angle.
    RotationToAngle,
    /// Rotation → one quaternion component: 0 W, 1 X, 2 Y, 3 Z.
    RotationToQuaternion(u8),
    /// Rotation → its inverse.
    Invert,
    /// Rotation, Rotate By → Rotate By applied after Rotation (global), or
    /// before it, about the rotated axes (`local`).
    Rotate { local: bool },
    /// Vector, Rotation → the vector rotated.
    RotateVector,
    /// Rotation, Factor, Vector → the rotation turned so its `axis` (0 X,
    /// 1 Y, 2 Z) points along Vector, by Factor of the way: about the
    /// shortest arc, or only about its `pivot` axis.
    Align { axis: u8, pivot: Option<u8> },
}

impl Field {
    /// A [`Function`] as a field.
    pub fn function(f: Function) -> Field {
        Field::Function(Arc::new(f))
    }
}

pub(super) fn evaluate(f: &Function, ctx: &dyn FieldContext) -> Vec<Value> {
    let n = ctx.size();
    let fl = |f: &Field| {
        f.evaluate(ctx)
            .iter()
            .map(|v| v.as_float())
            .collect::<Vec<_>>()
    };
    let vec = |f: &Field| {
        f.evaluate(ctx)
            .iter()
            .map(|v| v.as_vector())
            .collect::<Vec<_>>()
    };
    match f {
        Function::Noise {
            kind,
            vector,
            scale,
            detail,
            roughness,
            lacunarity,
            offset,
            gain,
            distortion,
            output,
        } => {
            let (v, s, d, r, l, o, g, w) = (
                vec(vector),
                fl(scale),
                fl(detail),
                fl(roughness),
                fl(lacunarity),
                fl(offset),
                fl(gain),
                fl(distortion),
            );
            map(n, true, |i| {
                let p = noise_position(v[i] * s[i], w[i]);
                let fac = |q: Vector3| fractal(*kind, q, d[i], r[i], l[i], o[i], g[i]);
                match output {
                    TexOut::Color => {
                        Value::Vector(Vector3::new(fac(p), fac(p + OFFSET_1), fac(p + OFFSET_2)))
                    }
                    _ => Value::Float(fac(p)),
                }
            })
        }
        Function::WhiteNoise { vector, output } => vec(vector)
            .into_iter()
            .map(|p| {
                let id =
                    p.x.to_bits() ^ p.y.to_bits().rotate_left(11) ^ p.z.to_bits().rotate_left(22);
                match output {
                    TexOut::Color => Value::Vector(Vector3::new(
                        hash01(id, 0xb17e, 0),
                        hash01(id, 0xb17e, 1),
                        hash01(id, 0xb17e, 2),
                    )),
                    _ => Value::Float(hash01(id, 0xb17e, 0)),
                }
            })
            .collect(),
        Function::Voronoi {
            feature,
            metric,
            vector,
            scale,
            detail,
            roughness,
            lacunarity,
            smoothness,
            exponent,
            randomness,
            output,
        } => {
            let (v, s, d, r, l, sm, e, rnd) = (
                vec(vector),
                fl(scale),
                fl(detail),
                fl(roughness),
                fl(lacunarity),
                fl(smoothness),
                fl(exponent),
                fl(randomness),
            );
            map(n, true, |i| {
                let o = voronoi_fractal(
                    *feature,
                    *metric,
                    v[i] * s[i],
                    d[i],
                    r[i],
                    l[i],
                    sm[i],
                    e[i],
                    rnd[i].clamp(0.0, 1.0),
                );
                match output {
                    TexOut::Value => Value::Float(o.distance),
                    TexOut::Color => Value::Vector(o.color),
                    TexOut::Position => {
                        Value::Vector(o.position * (1.0 / if s[i] != 0.0 { s[i] } else { 1.0 }))
                    }
                    TexOut::Radius => Value::Float(o.radius),
                }
            })
        }
        Function::MapRange {
            interp,
            clamp,
            value,
            from_min,
            from_max,
            to_min,
            to_max,
            steps,
        } => {
            let all = [value, from_min, from_max, to_min, to_max].map(|f| f.evaluate(ctx));
            let st = fl(steps);
            (0..n)
                .map(|i| {
                    let vector = all.iter().any(|c| matches!(c[i], Value::Vector(_)));
                    let one = |k: usize| {
                        let g = |j: usize| match all[j][i] {
                            Value::Vector(v) => [v.x, v.y, v.z][k],
                            other => other.as_float(),
                        };
                        map_range(*interp, *clamp, g(0), g(1), g(2), g(3), g(4), st[i])
                    };
                    if vector {
                        Value::Vector(Vector3::new(one(0), one(1), one(2)))
                    } else {
                        Value::Float(one(0))
                    }
                })
                .collect()
        }
        Function::Compare {
            ty,
            op,
            a,
            b,
            c,
            angle,
            epsilon,
        } => {
            let (a, b, c, t, e) = (
                a.evaluate(ctx),
                b.evaluate(ctx),
                fl(c),
                fl(angle),
                fl(epsilon),
            );
            (0..n)
                .map(|i| Value::Bool(compare(*ty, *op, a[i], b[i], c[i], t[i], e[i])))
                .collect()
        }
        Function::Mix {
            blend,
            color,
            clamp_factor,
            clamp_result,
            factor,
            a,
            b,
        } => {
            let (t, a, b) = (factor.evaluate(ctx), a.evaluate(ctx), b.evaluate(ctx));
            (0..n)
                .map(|i| {
                    mix(
                        *blend,
                        *color,
                        *clamp_factor,
                        *clamp_result,
                        t[i],
                        a[i],
                        b[i],
                    )
                })
                .collect()
        }
        Function::CombineColor { model, a, b, c } => {
            let (a, b, c) = (fl(a), fl(b), fl(c));
            (0..n)
                .map(|i| {
                    let rgb = match model {
                        ColorModel::Rgb => [a[i], b[i], c[i]],
                        ColorModel::Hsv => hsv_to_rgb([a[i], b[i], c[i]]),
                        ColorModel::Hsl => hsl_to_rgb([a[i], b[i], c[i]]),
                    };
                    Value::Vector(Vector3::new(rgb[0], rgb[1], rgb[2]))
                })
                .collect()
        }
        Function::SeparateColor {
            model,
            color,
            channel,
        } => color
            .evaluate(ctx)
            .into_iter()
            .map(|v| {
                let rgb = rgb_of(v);
                let m = match model {
                    ColorModel::Rgb => rgb,
                    ColorModel::Hsv => rgb_to_hsv(rgb),
                    ColorModel::Hsl => rgb_to_hsl(rgb),
                };
                Value::Float(match *channel {
                    0..=2 => m[*channel as usize],
                    _ => match v {
                        Value::Color(c) => c[3],
                        _ => 1.0,
                    },
                })
            })
            .collect(),
        Function::FloatToInt { rounding, value } => fl(value)
            .into_iter()
            .map(|x| {
                let r = match rounding {
                    Rounding::Round => x.round(),
                    Rounding::Floor => x.floor(),
                    Rounding::Ceiling => x.ceil(),
                    Rounding::Truncate => x.trunc(),
                };
                // `as` saturates, and NaN goes to 0, as Blender's does.
                Value::Int(r as i32)
            })
            .collect(),
        Function::Bool { op, a, b } => {
            let (a, b) = (a.evaluate(ctx), b.evaluate(ctx));
            (0..n)
                .map(|i| {
                    let (x, y) = (a[i].as_bool(), b[i].as_bool());
                    Value::Bool(match op {
                        BoolOp::And => x && y,
                        BoolOp::Or => x || y,
                        BoolOp::Not => !x,
                        BoolOp::Nand => !(x && y),
                        BoolOp::Nor => !(x || y),
                        BoolOp::Xnor => x == y,
                        BoolOp::Xor => x != y,
                        BoolOp::Imply => !x || y,
                        BoolOp::Nimply => x && !y,
                    })
                })
                .collect()
        }
        Function::Rotation { op, inputs } => {
            let cols: Vec<Vec<Value>> = inputs.iter().map(|f| f.evaluate(ctx)).collect();
            let arg = |k: usize, i: usize| cols.get(k).map_or(Value::Float(0.0), |c| c[i]);
            map(n, false, |i| rotation(*op, &|k| arg(k, i)))
        }
        Function::IndexSwitch { index, items } => {
            let pick: Vec<usize> = index
                .evaluate(ctx)
                .iter()
                .map(|v| usize::try_from(v.as_int()).unwrap_or(usize::MAX))
                .collect();
            let items: Vec<&Field> = items.iter().map(|f| &**f).collect();
            super::eval::select(ctx, &pick, &items, &|first| {
                first
                    .map(|v| super::geometry::Column::from_values(&[v]).zero())
                    .unwrap_or(Value::Float(0.0))
            })
        }
    }
}

// ---- rotations -------------------------------------------------------------

fn unit_axis(k: u8) -> Vector3 {
    match k {
        0 => Vector3::new(1.0, 0.0, 0.0),
        1 => Vector3::new(0.0, 1.0, 0.0),
        _ => Vector3::new(0.0, 0.0, 1.0),
    }
}

/// The rotation by `angle` about `axis` (none about a zero axis).
fn axis_angle(axis: Vector3, angle: f32) -> Quaternion {
    if axis.length() < 1e-12 || !angle.is_finite() {
        return Quaternion::IDENTITY;
    }
    Quaternion::from_axis_angle(axis.normalize(), angle)
}

fn rotation(op: RotationOp, arg: &dyn Fn(usize) -> Value) -> Value {
    let rot = |k| arg(k).as_rotation();
    match op {
        RotationOp::AxisAngleToRotation => {
            Value::Rotation(axis_angle(arg(0).as_vector(), arg(1).as_float()))
        }
        RotationOp::EulerToRotation => Value::Rotation(arg(0).as_rotation()),
        RotationOp::QuaternionToRotation => {
            let q = Quaternion {
                w: arg(0).as_float(),
                x: arg(1).as_float(),
                y: arg(2).as_float(),
                z: arg(3).as_float(),
            };
            let len = q.dot(q).sqrt();
            Value::Rotation(if len > 1e-12 && len.is_finite() {
                Quaternion {
                    x: q.x / len,
                    y: q.y / len,
                    z: q.z / len,
                    w: q.w / len,
                }
            } else {
                Quaternion::IDENTITY
            })
        }
        RotationOp::RotationToEuler => Value::Vector(Value::Rotation(rot(0)).as_vector()),
        RotationOp::RotationToAxis | RotationOp::RotationToAngle => {
            let q = rot(0);
            // The shorter way round: w ≥ 0.
            let q = if q.w < 0.0 {
                Quaternion {
                    x: -q.x,
                    y: -q.y,
                    z: -q.z,
                    w: -q.w,
                }
            } else {
                q
            };
            let s = (1.0 - q.w * q.w).max(0.0).sqrt();
            if op == RotationOp::RotationToAngle {
                Value::Float(2.0 * q.w.min(1.0).acos())
            } else if s < 1e-6 {
                Value::Vector(Vector3::new(1.0, 0.0, 0.0))
            } else {
                Value::Vector(Vector3::new(q.x / s, q.y / s, q.z / s))
            }
        }
        RotationOp::RotationToQuaternion(c) => {
            let q = rot(0);
            Value::Float([q.w, q.x, q.y, q.z][c.min(3) as usize])
        }
        RotationOp::Invert => Value::Rotation(rot(0).invert()),
        RotationOp::Rotate { local } => {
            let (r, by) = (rot(0), rot(1));
            Value::Rotation(if local {
                r.multiply(by)
            } else {
                by.multiply(r)
            })
        }
        RotationOp::RotateVector => Value::Vector(arg(0).as_vector().apply_quaternion(rot(1))),
        RotationOp::Align { axis, pivot } => {
            let (r, factor, to) = (rot(0), arg(1).as_float(), arg(2).as_vector());
            if to.length() < 1e-12 || factor == 0.0 || !factor.is_finite() {
                return Value::Rotation(r);
            }
            let to = to.normalize();
            let from = unit_axis(axis).apply_quaternion(r);
            let turn = match pivot {
                None => {
                    let cross = from.cross(to);
                    // atan2, not acos: a small angle's cosine rounds to 1.
                    let angle = cross.length().atan2(from.dot(to));
                    // Opposite: any axis across the old one.
                    let about = if cross.length() > 1e-6 {
                        cross
                    } else {
                        unit_axis((axis + 1) % 3).apply_quaternion(r)
                    };
                    axis_angle(about, angle * factor)
                }
                Some(p) => {
                    let about = unit_axis(p).apply_quaternion(r).normalize();
                    let flat = |v: Vector3| v - about * v.dot(about);
                    let (a, b) = (flat(from), flat(to));
                    if a.length() < 1e-6 || b.length() < 1e-6 {
                        return Value::Rotation(r);
                    }
                    let (a, b) = (a.normalize(), b.normalize());
                    let angle = a.cross(b).dot(about).atan2(a.dot(b));
                    axis_angle(about, angle * factor)
                }
            };
            Value::Rotation(turn.multiply(r))
        }
    }
}

// ---- noise -----------------------------------------------------------------

const OFFSET_1: Vector3 = Vector3 {
    x: 19.79,
    y: 7.13,
    z: -3.27,
};
const OFFSET_2: Vector3 = Vector3 {
    x: -5.41,
    y: 23.17,
    z: 11.03,
};

fn lattice(x: i32, y: i32, z: i32) -> f32 {
    hash01(
        (x as u32).wrapping_mul(73_856_093)
            ^ (y as u32).wrapping_mul(19_349_663)
            ^ (z as u32).wrapping_mul(83_492_791),
        7,
        0,
    )
}

/// Value noise in [0, 1], the same lattice as [`Field::Noise`].
pub(super) fn value_noise(p: Vector3) -> f32 {
    let (fx, fy, fz) = (p.x.floor(), p.y.floor(), p.z.floor());
    let (ix, iy, iz) = (fx as i32, fy as i32, fz as i32);
    let s = |t: f32| t * t * (3.0 - 2.0 * t);
    let (u, v, w) = (s(p.x - fx), s(p.y - fy), s(p.z - fz));
    let l = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let c = |dx: i32, dy: i32, dz: i32| {
        lattice(
            ix.wrapping_add(dx),
            iy.wrapping_add(dy),
            iz.wrapping_add(dz),
        )
    };
    l(
        l(
            l(c(0, 0, 0), c(1, 0, 0), u),
            l(c(0, 1, 0), c(1, 1, 0), u),
            v,
        ),
        l(
            l(c(0, 0, 1), c(1, 0, 1), u),
            l(c(0, 1, 1), c(1, 1, 1), u),
            v,
        ),
        w,
    )
}

/// Signed value noise, in [−1, 1].
fn snoise(p: Vector3) -> f32 {
    value_noise(p) * 2.0 - 1.0
}

/// The position pushed `distortion` along three noises, as Blender's
/// Distortion does.
fn noise_position(p: Vector3, distortion: f32) -> Vector3 {
    if distortion == 0.0 {
        return p;
    }
    p + Vector3::new(
        snoise(p + OFFSET_1),
        snoise(p + OFFSET_2),
        snoise(p - OFFSET_1),
    ) * distortion
}

/// Each octave's sample point: scaled, and moved on by a fixed offset so
/// octaves do not line up at the origin.
fn octave(p: Vector3, scale: f32) -> Vector3 {
    p * scale + Vector3::new(17.0, 9.0, 3.0) * (scale.log2().max(0.0))
}

/// Blender's fractal noise types (node_noise.h), on value noise. Detail is
/// clamped to 15 octaves as Blender's.
pub fn fractal(
    kind: NoiseType,
    p: Vector3,
    detail: f32,
    roughness: f32,
    lacunarity: f32,
    offset: f32,
    gain: f32,
) -> f32 {
    let detail = detail.clamp(0.0, 15.0);
    let roughness = roughness.max(0.0);
    let whole = detail.floor() as i32;
    let rmd = detail - detail.floor();
    let at = |i: i32| octave(p, lacunarity.powi(i));
    match kind {
        NoiseType::Fbm => {
            let (mut sum, mut amp, mut norm) = (0.0, 1.0, 0.0);
            for i in 0..=whole {
                sum += snoise(at(i)) * amp;
                norm += amp;
                amp *= roughness;
            }
            if rmd > 0.0 {
                let t = snoise(at(whole + 1)) * amp;
                let (s2, n2) = (sum + t, norm + amp);
                let (a, b) = (0.5 * sum / norm + 0.5, 0.5 * s2 / n2 + 0.5);
                return a + (b - a) * rmd;
            }
            0.5 * sum / norm.max(1e-12) + 0.5
        }
        NoiseType::Multifractal => {
            let (mut value, mut pwr) = (1.0, 1.0);
            for i in 0..=whole {
                value *= pwr * snoise(at(i)) + 1.0;
                pwr *= roughness;
            }
            if rmd > 0.0 {
                value *= rmd * pwr * snoise(at(whole + 1)) + 1.0;
            }
            value
        }
        NoiseType::HeteroTerrain => {
            let mut value = offset + snoise(at(0));
            let mut pwr = roughness;
            for i in 1..=whole {
                value += (snoise(at(i)) + offset) * pwr * value;
                pwr *= roughness;
            }
            if rmd > 0.0 {
                value += rmd * (snoise(at(whole + 1)) + offset) * pwr * value;
            }
            value
        }
        NoiseType::HybridMultifractal => {
            let (mut value, mut pwr, mut weight) = (0.0, 1.0, 1.0f32);
            let mut i = 0;
            while i <= whole && weight > 0.001 {
                weight = weight.min(1.0);
                let signal = (snoise(at(i)) + offset) * pwr;
                pwr *= roughness;
                value += weight * signal;
                weight *= gain * signal;
                i += 1;
            }
            if rmd > 0.001 && weight > 0.001 {
                weight = weight.min(1.0);
                value += rmd * weight * (snoise(at(i)) + offset) * pwr;
            }
            value
        }
        NoiseType::RidgedMultifractal => {
            let mut signal = offset - snoise(at(0)).abs();
            signal *= signal;
            let (mut value, mut pwr) = (signal, 1.0);
            for i in 1..=whole {
                let weight = (signal * gain).clamp(0.0, 1.0);
                signal = offset - snoise(at(i)).abs();
                signal = signal * signal * weight;
                pwr *= roughness;
                value += signal * pwr;
            }
            value
        }
    }
}

// ---- Voronoi ---------------------------------------------------------------

struct VoronoiOut {
    distance: f32,
    color: Vector3,
    position: Vector3,
    radius: f32,
}

fn hash3(c: [i32; 3], k: u32) -> f32 {
    // The cell hash of `texture`'s Voronoi, so F1 matches it.
    let id = (c[0] as u32).wrapping_mul(73_856_093)
        ^ (c[1] as u32).wrapping_mul(19_349_663)
        ^ (c[2] as u32).wrapping_mul(83_492_791);
    hash01(id, 0x5eed, k)
}

fn feature_point(c: [i32; 3], randomness: f32) -> Vector3 {
    Vector3::new(
        c[0] as f32 + 0.5 + (hash3(c, 0) - 0.5) * randomness,
        c[1] as f32 + 0.5 + (hash3(c, 1) - 0.5) * randomness,
        c[2] as f32 + 0.5 + (hash3(c, 2) - 0.5) * randomness,
    )
}

fn cell_color(c: [i32; 3]) -> Vector3 {
    Vector3::new(hash3(c, 3), hash3(c, 4), hash3(c, 5))
}

fn distance(metric: Metric, d: Vector3, exponent: f32) -> f32 {
    match metric {
        Metric::Euclidean => d.length(),
        Metric::Manhattan => d.x.abs() + d.y.abs() + d.z.abs(),
        Metric::Chebyshev => d.x.abs().max(d.y.abs()).max(d.z.abs()),
        Metric::Minkowski => {
            let e = exponent.max(1e-3);
            (d.x.abs().powf(e) + d.y.abs().powf(e) + d.z.abs().powf(e)).powf(1.0 / e)
        }
    }
}

fn cells(base: [i32; 3], r: i32) -> impl Iterator<Item = [i32; 3]> {
    (-r..=r).flat_map(move |dz| {
        (-r..=r)
            .flat_map(move |dy| (-r..=r).map(move |dx| [base[0] + dx, base[1] + dy, base[2] + dz]))
    })
}

fn base_cell(p: Vector3) -> [i32; 3] {
    [p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32]
}

/// One octave of Voronoi.
fn voronoi(
    feature: VoronoiFeature,
    metric: Metric,
    p: Vector3,
    smoothness: f32,
    exponent: f32,
    randomness: f32,
) -> VoronoiOut {
    let base = base_cell(p);
    let dist = |q: Vector3| distance(metric, q - p, exponent);
    match feature {
        VoronoiFeature::F1 | VoronoiFeature::F2 => {
            let mut best = [(f32::INFINITY, [0; 3], Vector3::ZERO); 2];
            for c in cells(base, 1) {
                let q = feature_point(c, randomness);
                let d = dist(q);
                if d < best[0].0 {
                    best[1] = best[0];
                    best[0] = (d, c, q);
                } else if d < best[1].0 {
                    best[1] = (d, c, q);
                }
            }
            let (d, c, q) = best[(feature == VoronoiFeature::F2) as usize];
            VoronoiOut {
                distance: d,
                color: cell_color(c),
                position: q,
                radius: 0.0,
            }
        }
        VoronoiFeature::SmoothF1 => {
            let s = (smoothness / 2.0).clamp(0.0, 0.5);
            let (mut sd, mut sc, mut sp) = (8.0f32, Vector3::ZERO, Vector3::ZERO);
            for c in cells(base, 2) {
                let q = feature_point(c, randomness);
                let d = dist(q);
                let h = if s > 0.0 {
                    smoothstep(0.0, 1.0, 0.5 + 0.5 * (sd - d) / s)
                } else if d < sd {
                    1.0
                } else {
                    0.0
                };
                let mut corr = s * h * (1.0 - h);
                sd = sd + (d - sd) * h - corr;
                corr /= 1.0 + 3.0 * s;
                sc = sc + (cell_color(c) - sc) * h - Vector3::new(corr, corr, corr);
                sp = sp + (q - sp) * h - Vector3::new(corr, corr, corr);
            }
            VoronoiOut {
                distance: sd,
                color: sc,
                position: sp,
                radius: 0.0,
            }
        }
        VoronoiFeature::DistanceToEdge => {
            let mut closest = (f32::INFINITY, Vector3::ZERO);
            for c in cells(base, 1) {
                let to = feature_point(c, randomness) - p;
                let d = to.length_sq();
                if d < closest.0 {
                    closest = (d, to);
                }
            }
            let mut edge = f32::INFINITY;
            for c in cells(base, 2) {
                let to = feature_point(c, randomness) - p;
                let between = to - closest.1;
                if between.length_sq() > 1e-10 {
                    edge = edge.min(((to + closest.1) * 0.5).dot(between.normalize()));
                }
            }
            VoronoiOut {
                distance: edge,
                color: Vector3::ZERO,
                position: Vector3::ZERO,
                radius: 0.0,
            }
        }
        VoronoiFeature::NSphereRadius => {
            let mut closest = (f32::INFINITY, [0; 3], Vector3::ZERO);
            for c in cells(base, 1) {
                let q = feature_point(c, randomness);
                let d = (q - p).length_sq();
                if d < closest.0 {
                    closest = (d, c, q);
                }
            }
            let mut nearest = f32::INFINITY;
            for c in cells(closest.1, 1) {
                if c != closest.1 {
                    nearest = nearest.min((feature_point(c, randomness) - closest.2).length());
                }
            }
            VoronoiOut {
                distance: 0.0,
                color: Vector3::ZERO,
                position: Vector3::ZERO,
                radius: nearest * 0.5,
            }
        }
    }
}

/// Blender 4's fractal Voronoi: octaves summed and normalised for F1, F2
/// and Smooth F1; the others are one octave.
#[allow(clippy::too_many_arguments)]
fn voronoi_fractal(
    feature: VoronoiFeature,
    metric: Metric,
    p: Vector3,
    detail: f32,
    roughness: f32,
    lacunarity: f32,
    smoothness: f32,
    exponent: f32,
    randomness: f32,
) -> VoronoiOut {
    let detail = detail.clamp(0.0, 15.0);
    let fractal = matches!(
        feature,
        VoronoiFeature::F1 | VoronoiFeature::F2 | VoronoiFeature::SmoothF1
    );
    if !fractal || detail == 0.0 || roughness == 0.0 || lacunarity == 0.0 {
        return voronoi(feature, metric, p, smoothness, exponent, randomness);
    }
    let (mut amp, mut max_amp, mut scale) = (1.0f32, 0.0f32, 1.0f32);
    let mut out = VoronoiOut {
        distance: 0.0,
        color: Vector3::ZERO,
        position: Vector3::ZERO,
        radius: 0.0,
    };
    let whole = detail.ceil() as i32;
    for i in 0..=whole {
        let o = voronoi(feature, metric, p * scale, smoothness, exponent, randomness);
        let w = if (i as f32) <= detail {
            1.0
        } else {
            detail - detail.floor()
        };
        let a = amp * w;
        max_amp += a;
        out.distance += o.distance * a;
        out.color = out.color + o.color * a;
        out.position = out.position + (o.position * (1.0 / scale) - out.position) * a.min(1.0);
        scale *= lacunarity;
        amp *= roughness.clamp(0.0, 1.0);
    }
    if max_amp > 0.0 {
        out.distance /= max_amp;
        out.color = out.color * (1.0 / max_amp);
    }
    out
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    if a == b {
        return if x < a { 0.0 } else { 1.0 };
    }
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn smootherstep(a: f32, b: f32, x: f32) -> f32 {
    if a == b {
        return if x < a { 0.0 } else { 1.0 };
    }
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

// ---- Map Range, Compare, Mix ------------------------------------------------

/// Blender's Map Range for one float.
#[allow(clippy::too_many_arguments)]
pub fn map_range(
    interp: MapInterp,
    clamp: bool,
    v: f32,
    from_min: f32,
    from_max: f32,
    to_min: f32,
    to_max: f32,
    steps: f32,
) -> f32 {
    let factor = match interp {
        MapInterp::Linear | MapInterp::Stepped if from_max == from_min => return 0.0,
        MapInterp::Linear => (v - from_min) / (from_max - from_min),
        MapInterp::Stepped => {
            let f = (v - from_min) / (from_max - from_min);
            if steps > 0.0 {
                (f * (steps + 1.0)).floor() / steps
            } else {
                0.0
            }
        }
        MapInterp::SmoothStep => {
            if from_min > from_max {
                1.0 - smoothstep(from_max, from_min, v)
            } else {
                smoothstep(from_min, from_max, v)
            }
        }
        MapInterp::SmootherStep => {
            if from_min > from_max {
                1.0 - smootherstep(from_max, from_min, v)
            } else {
                smootherstep(from_min, from_max, v)
            }
        }
    };
    let r = to_min + factor * (to_max - to_min);
    if clamp && matches!(interp, MapInterp::Linear | MapInterp::Stepped) {
        r.clamp(to_min.min(to_max), to_min.max(to_max))
    } else {
        r
    }
}

fn rgb_of(v: Value) -> [f32; 3] {
    match v {
        Value::Color(c) => [c[0], c[1], c[2]],
        Value::Vector(v) => [v.x, v.y, v.z],
        other => {
            let x = other.as_float();
            [x, x, x]
        }
    }
}

fn cmp(op: CompareOp, x: f32, y: f32, eps: f32) -> bool {
    match op {
        CompareOp::Less | CompareOp::Darker => x < y,
        CompareOp::LessEqual => x <= y,
        CompareOp::Greater | CompareOp::Brighter => x > y,
        CompareOp::GreaterEqual => x >= y,
        CompareOp::Equal => (x - y).abs() <= eps,
        CompareOp::NotEqual => (x - y).abs() > eps,
    }
}

#[allow(clippy::too_many_arguments)]
fn compare(
    ty: CompareType,
    op: CompareOp,
    a: Value,
    b: Value,
    c: f32,
    angle: f32,
    eps: f32,
) -> bool {
    let avg = |v: Vector3| (v.x + v.y + v.z) / 3.0;
    match ty {
        CompareType::Float => {
            // A vector given to a float socket becomes its average, as
            // Blender converts it.
            let f = |v: Value| {
                if let Value::Vector(x) = v {
                    avg(x)
                } else {
                    v.as_float()
                }
            };
            cmp(op, f(a), f(b), eps)
        }
        CompareType::Int => {
            let (x, y) = (a.as_int(), b.as_int());
            match op {
                CompareOp::Equal => x == y,
                CompareOp::NotEqual => x != y,
                _ => cmp(op, x as f32, y as f32, 0.0),
            }
        }
        CompareType::Vector(mode) => {
            let (x, y) = (a.as_vector(), b.as_vector());
            match mode {
                VectorMode::ElementWise => {
                    let all =
                        cmp(op, x.x, y.x, eps) && cmp(op, x.y, y.y, eps) && cmp(op, x.z, y.z, eps);
                    // Not Equal holds if any component differs.
                    if op == CompareOp::NotEqual {
                        !compare(ty, CompareOp::Equal, a, b, c, angle, eps)
                    } else {
                        all
                    }
                }
                VectorMode::Length => cmp(op, x.length(), y.length(), eps),
                VectorMode::Average => cmp(op, avg(x), avg(y), eps),
                VectorMode::DotProduct => cmp(op, x.dot(y), c, eps),
                VectorMode::Direction => {
                    let l = x.length() * y.length();
                    let ang = if l > 0.0 {
                        (x.dot(y) / l).clamp(-1.0, 1.0).acos()
                    } else {
                        0.0
                    };
                    cmp(op, ang, angle, eps)
                }
            }
        }
        CompareType::Color => {
            let (x, y) = (rgb_of(a), rgb_of(b));
            match op {
                CompareOp::Equal => (0..3).all(|k| (x[k] - y[k]).abs() <= eps),
                CompareOp::NotEqual => (0..3).any(|k| (x[k] - y[k]).abs() > eps),
                _ => cmp(
                    op,
                    (x[0] + x[1] + x[2]) / 3.0,
                    (y[0] + y[1] + y[2]) / 3.0,
                    eps,
                ),
            }
        }
    }
}

fn mix(
    blend: Blend,
    color: bool,
    clamp_factor: bool,
    clamp_result: bool,
    t: Value,
    a: Value,
    b: Value,
) -> Value {
    let vector = matches!(a, Value::Vector(_) | Value::Color(_))
        || matches!(b, Value::Vector(_) | Value::Color(_))
        || color;
    let tv = match t {
        Value::Vector(v) if !color => v,
        other => {
            let x = other.as_float();
            Vector3::new(x, x, x)
        }
    };
    let tv = if clamp_factor {
        Vector3::new(
            tv.x.clamp(0.0, 1.0),
            tv.y.clamp(0.0, 1.0),
            tv.z.clamp(0.0, 1.0),
        )
    } else {
        tv
    };
    if !vector {
        let r = a.as_float() + (b.as_float() - a.as_float()) * tv.x;
        return Value::Float(if clamp_result { r.clamp(0.0, 1.0) } else { r });
    }
    let (x, y) = (rgb_of(a), rgb_of(b));
    let out = if color {
        blend_rgb(blend, tv.x, x, y)
    } else {
        [
            x[0] + (y[0] - x[0]) * tv.x,
            x[1] + (y[1] - x[1]) * tv.y,
            x[2] + (y[2] - x[2]) * tv.z,
        ]
    };
    let out = if clamp_result {
        out.map(|c| c.clamp(0.0, 1.0))
    } else {
        out
    };
    Value::Vector(Vector3::new(out[0], out[1], out[2]))
}

/// Blender's `ramp_blend` modes on RGB.
pub fn blend_rgb(mode: Blend, t: f32, a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    let s = 1.0 - t;
    let per = |g: &dyn Fn(f32, f32) -> f32| std::array::from_fn::<f32, 3, _>(|k| g(a[k], b[k]));
    match mode {
        Blend::Mix => per(&|x, y| s * x + t * y),
        Blend::Add => per(&|x, y| x + t * y),
        Blend::Multiply => per(&|x, y| x * (s + t * y)),
        Blend::Screen => per(&|x, y| 1.0 - (s + t * (1.0 - y)) * (1.0 - x)),
        Blend::Overlay => per(&|x, y| {
            if x < 0.5 {
                x * (s + 2.0 * t * y)
            } else {
                1.0 - (s + 2.0 * t * (1.0 - y)) * (1.0 - x)
            }
        }),
        Blend::Subtract => per(&|x, y| x - t * y),
        Blend::Divide => per(&|x, y| if y != 0.0 { s * x + t * x / y } else { x }),
        Blend::Difference => per(&|x, y| s * x + t * (x - y).abs()),
        Blend::Exclusion => per(&|x, y| (x + y - 2.0 * x * y).max(0.0) * t + x * s),
        Blend::Darken => per(&|x, y| x.min(y) * t + x * s),
        Blend::Lighten => per(&|x, y| x.max(y) * t + x * s),
        Blend::Dodge => per(&|x, y| {
            if x == 0.0 {
                return 0.0;
            }
            let tmp = 1.0 - t * y;
            if tmp <= 0.0 {
                1.0
            } else {
                (x / tmp).min(1.0)
            }
        }),
        Blend::Burn => per(&|x, y| {
            let tmp = s + t * y;
            if tmp <= 0.0 {
                0.0
            } else {
                (1.0 - (1.0 - x) / tmp).clamp(0.0, 1.0)
            }
        }),
        Blend::SoftLight => per(&|x, y| {
            let scr = 1.0 - (1.0 - y) * (1.0 - x);
            s * x + t * ((1.0 - x) * y * x + x * scr)
        }),
        Blend::LinearLight => per(&|x, y| x + t * (2.0 * y - 1.0)),
        Blend::Hue | Blend::Saturation | Blend::Color | Blend::Value => {
            let (ha, hb) = (rgb_to_hsv(a), rgb_to_hsv(b));
            let target = match mode {
                Blend::Hue if hb[1] != 0.0 => hsv_to_rgb([hb[0], ha[1], ha[2]]),
                Blend::Saturation if ha[1] != 0.0 => hsv_to_rgb([ha[0], hb[1], ha[2]]),
                Blend::Color if hb[1] != 0.0 => hsv_to_rgb([hb[0], hb[1], ha[2]]),
                Blend::Value => hsv_to_rgb([ha[0], ha[1], hb[2]]),
                _ => a,
            };
            std::array::from_fn(|k| s * a[k] + t * target[k])
        }
    }
}

// ---- colour models -----------------------------------------------------------

pub fn rgb_to_hsv(c: [f32; 3]) -> [f32; 3] {
    let (max, min) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
    let d = max - min;
    let h = if d == 0.0 {
        0.0
    } else if max == c[0] {
        ((c[1] - c[2]) / d).rem_euclid(6.0)
    } else if max == c[1] {
        (c[2] - c[0]) / d + 2.0
    } else {
        (c[0] - c[1]) / d + 4.0
    };
    [h / 6.0, if max > 0.0 { d / max } else { 0.0 }, max]
}

pub fn hsv_to_rgb(c: [f32; 3]) -> [f32; 3] {
    let (h, s, v) = ((c[0] - c[0].floor()) * 6.0, c[1], c[2]);
    let f = h - h.floor();
    let (p, q, t) = (v * (1.0 - s), v * (1.0 - s * f), v * (1.0 - s * (1.0 - f)));
    match h.floor() as i32 {
        0 => [v, t, p],
        1 => [q, v, p],
        2 => [p, v, t],
        3 => [p, q, v],
        4 => [t, p, v],
        _ => [v, p, q],
    }
}

pub fn rgb_to_hsl(c: [f32; 3]) -> [f32; 3] {
    let (max, min) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
    let l = (max + min) / 2.0;
    let d = max - min;
    let s = if d == 0.0 {
        0.0
    } else {
        d / (1.0 - (2.0 * l - 1.0).abs()).max(1e-12)
    };
    [rgb_to_hsv(c)[0], s, l]
}

pub fn hsl_to_rgb(c: [f32; 3]) -> [f32; 3] {
    let (h, s, l) = (c[0], c[1], c[2]);
    let v = l + s * l.min(1.0 - l);
    let sv = if v > 0.0 { 2.0 * (1.0 - l / v) } else { 0.0 };
    hsv_to_rgb([h, sv, v])
}
