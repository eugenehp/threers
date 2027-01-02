//! Fields: Blender's lazy per-element values. A field is not a list of
//! numbers but a recipe — "position plus a random offset", "the normal's z
//! above a half" — evaluated against whatever geometry and domain the node
//! that receives it acts on, so one field can drive a mesh's points, its
//! faces, or instances alike.

use std::sync::Arc;

use super::eval::map;
use super::fields_more::CurveSampleOutput;
use super::geometry::{Column, Curves, Domain, Geometry, Instances, Mesh, PointCloud, Value};
use super::sample::{self, AccumulateMode, ProximityOutput, ProximityTarget, RaycastOutput};
use super::texture::{self, InputKind, RotateMode, TextureKind, TextureOutput};
use crate::math::Vector3;

/// Arithmetic on one input. Vectors act per component where that makes
/// sense; `Length` and `Normalize` are the vector's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unary {
    Negate,
    Abs,
    Floor,
    Ceil,
    Fract,
    Sqrt,
    Sin,
    Cos,
    Length,
    Normalize,
    Not,
    /// Toward zero, as an integer.
    Truncate,
    /// To the nearest, as an integer.
    Round,
    Tan,
    Asin,
    Acos,
    Atan,
    Exp,
    /// Natural logarithm (0 for x ≤ 0).
    Log,
    /// −1, 0 or 1.
    Sign,
}

/// Arithmetic on two inputs, broadcasting a float over a vector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Binary {
    Add,
    Subtract,
    Multiply,
    Divide,
    Power,
    Minimum,
    Maximum,
    Modulo,
    Dot,
    Cross,
    Distance,
    And,
    Or,
    /// The angle of (b, a) — `atan2(a, b)`.
    Atan2,
}

/// A comparison, giving a boolean.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compare {
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    Equal,
    NotEqual,
}

/// A field: a value per element, made when it is evaluated.
#[derive(Debug, Clone, PartialEq)]
pub enum Field {
    /// The same everywhere.
    Constant(Value),
    /// Each element's position: a point's, a face's centre, an instance's
    /// translation.
    Position,
    /// The surface normal: a point's (mean of its faces'), a face's, a
    /// curve point's tangent.
    Normal,
    /// The element's index in its domain.
    Index,
    /// A stable identity: the `id` attribute where there is one, else the
    /// index. What random values key on.
    Id,
    /// A named attribute, moved to the domain asked for.
    Attribute(String),
    Unary(Unary, Arc<Field>),
    Binary(Binary, Arc<Field>, Arc<Field>),
    Compare(Compare, Arc<Field>, Arc<Field>),
    /// `if cond { a } else { b }`.
    Switch(Arc<Field>, Arc<Field>, Arc<Field>),
    /// `a + (b − a) × t`.
    Mix(Arc<Field>, Arc<Field>, Arc<Field>),
    /// `value` from `[from_min, from_max]` onto `[to_min, to_max]`, clamped.
    MapRange(Arc<Field>, f32, f32, f32, f32),
    /// A vector from three floats.
    Combine(Arc<Field>, Arc<Field>, Arc<Field>),
    /// One component (0 x, 1 y, 2 z) of a vector.
    Separate(Arc<Field>, u8),
    /// A random value per element, from its id and `seed`: a float in
    /// `[min, max]`, a vector with each component in `[min, max]`, or (with
    /// `kind` Bool) true with probability `min`.
    Random {
        kind: RandomKind,
        min: f32,
        max: f32,
        seed: u32,
    },
    /// Fractal value noise of `position` (a vector field) at `scale`, four
    /// octaves, in [0, 1].
    Noise(Arc<Field>, f32),
    /// The Euler rotation (XYZ, radians) turning +Y onto a vector:
    /// Blender's Align Euler to Vector.
    AlignToVector(Arc<Field>),
    /// Sample Index: `value` evaluated on another geometry's `domain`, read
    /// at `index` (out of range gives zero unless `clamp`).
    SampleIndex {
        geometry: Arc<Geometry>,
        domain: Domain,
        value: Arc<Field>,
        index: Arc<Field>,
        clamp: bool,
    },
    /// Sample Nearest: `value` of the other geometry's element nearest
    /// `position`.
    SampleNearest {
        geometry: Arc<Geometry>,
        domain: Domain,
        value: Arc<Field>,
        position: Arc<Field>,
    },
    /// Geometry Proximity: the closest point on another geometry's points,
    /// edges or faces, or the distance to it.
    Proximity {
        geometry: Arc<Geometry>,
        target: ProximityTarget,
        position: Arc<Field>,
        output: ProximityOutput,
    },
    /// Raycast: from `position` along `direction` up to `length` against
    /// another geometry's faces.
    Raycast {
        geometry: Arc<Geometry>,
        position: Arc<Field>,
        direction: Arc<Field>,
        length: f32,
        output: RaycastOutput,
    },
    /// Accumulate Field: a running sum of `value` in index order, per
    /// `group`.
    Accumulate {
        value: Arc<Field>,
        group: Option<Arc<Field>>,
        mode: AccumulateMode,
    },
    /// A procedural texture of a vector field at `scale`: Voronoi (`param`
    /// its randomness), Wave (`param` its distortion) or Gradient.
    Texture {
        kind: TextureKind,
        vector: Arc<Field>,
        scale: f32,
        param: f32,
        output: TextureOutput,
    },
    /// Color Ramp: a factor through colour stops, as a vector (rgb).
    ColorRamp(Arc<Field>, Vec<(f32, [f32; 4])>),
    /// Float Curve: a value through a piecewise-linear curve.
    FloatCurve(Arc<Field>, Vec<(f32, f32)>),
    /// Vector Rotate: about `center`, by `axis` and `angle` or an Euler.
    VectorRotate {
        mode: RotateMode,
        vector: Arc<Field>,
        center: Arc<Field>,
        axis: Arc<Field>,
        angle: Arc<Field>,
    },
    /// UV Unwrap: a UV per face corner — the `selection` faces cut along
    /// the `seam` edges into islands, flattened conformally, packed
    /// `margin` apart (see [`super::uv`]).
    UvUnwrap {
        selection: Arc<Field>,
        seam: Arc<Field>,
        margin: f32,
    },
    /// Pack UV Islands: the islands of `uv` packed into the unit square.
    PackUvIslands {
        uv: Arc<Field>,
        selection: Arc<Field>,
        margin: f32,
        rotate: bool,
    },
    /// A falloff (C4D's Fields): 0 to 1 by where each element is — inside a
    /// sphere, along a line, in a box, about an axis (see
    /// [`super::deform::FalloffShape`]).
    Falloff {
        shape: super::deform::FalloffShape,
        a: Vector3,
        b: Vector3,
        radius: f32,
        softness: f32,
        invert: bool,
    },
    /// Hash Value: an integer hash of each element's value, from `seed`.
    Hash(Arc<Field>, u32),
    /// Blur Attribute: `value` averaged with its neighbours (along mesh
    /// edges, faces sharing edges, points along a curve) `iterations`
    /// times, `weight` the share each step takes.
    Blur {
        value: Arc<Field>,
        iterations: u32,
        weight: Arc<Field>,
    },
    /// Evaluate at Index: `value` of the element at `index`, 0 outside.
    AtIndex {
        value: Arc<Field>,
        index: Arc<Field>,
    },
    /// Evaluate on Domain: `value` evaluated on another domain of the same
    /// geometry, then moved to this one.
    OnDomain {
        value: Arc<Field>,
        domain: Domain,
    },
    /// Sample Curve: a curve's position, tangent, normal or `value` at a
    /// factor (or length, with `by_length`) along curve `curve`.
    SampleCurve {
        geometry: Arc<Geometry>,
        at: Arc<Field>,
        curve: Arc<Field>,
        by_length: bool,
        value: Option<Arc<Field>>,
        output: CurveSampleOutput,
    },
    /// Image Texture: an image sampled at the element's UV (a vector).
    Image {
        image: Arc<crate::compositing::Plate>,
        uv: Arc<Field>,
    },
    /// Sample Volume: another geometry's volume density at `position`.
    SampleVolume {
        geometry: Arc<Geometry>,
        position: Arc<Field>,
    },
    /// What the geometry itself knows per element: spline parameter, face
    /// area, edge length, mesh island, instance rotation and scale.
    Input(InputKind),
    /// A topology lookup or graph query: corners of a face, edges of a
    /// vertex, shortest edge paths… (see [`super::topology`]).
    Topology(Arc<super::topology::Topology>),
    /// A function node with settings of its own: fractal noise, Voronoi
    /// features, Map Range and Compare modes, blend modes… (see
    /// [`super::functions`]).
    Function(Arc<super::functions::Function>),
    /// A stack of field layers — C4D's Fields: its value, colour or
    /// direction (see [`super::field_layers`]).
    Layers(
        Arc<super::field_layers::FieldList>,
        super::field_layers::LayerOutput,
    ),
}

/// What a [`Field::Random`] gives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RandomKind {
    Float,
    Vector,
    Bool,
}

impl From<f32> for Field {
    fn from(v: f32) -> Self {
        Field::Constant(Value::Float(v))
    }
}

impl From<i32> for Field {
    fn from(v: i32) -> Self {
        Field::Constant(Value::Int(v))
    }
}

impl From<bool> for Field {
    fn from(v: bool) -> Self {
        Field::Constant(Value::Bool(v))
    }
}

impl From<Vector3> for Field {
    fn from(v: Vector3) -> Self {
        Field::Constant(Value::Vector(v))
    }
}

impl From<Value> for Field {
    fn from(v: Value) -> Self {
        Field::Constant(v)
    }
}

/// Arithmetic on fields as on numbers: `Field::Position + offset`,
/// `noise * 0.3`, `-height`.
macro_rules! field_op {
    ($trait:ident, $method:ident, $op:expr) => {
        impl<B: Into<Field>> std::ops::$trait<B> for Field {
            type Output = Field;
            fn $method(self, b: B) -> Field {
                Field::binary($op, self, b.into())
            }
        }
    };
}

field_op!(Add, add, Binary::Add);
field_op!(Sub, sub, Binary::Subtract);
field_op!(Mul, mul, Binary::Multiply);
field_op!(Div, div, Binary::Divide);

impl std::ops::Neg for Field {
    type Output = Field;
    fn neg(self) -> Field {
        Field::unary(Unary::Negate, self)
    }
}

/// Building fields in Rust as one writes them in a node editor.
impl Field {
    pub fn vector(x: f32, y: f32, z: f32) -> Self {
        Field::Constant(Value::Vector(Vector3::new(x, y, z)))
    }

    pub fn attribute(name: &str) -> Self {
        Field::Attribute(name.to_string())
    }

    pub fn random_float(min: f32, max: f32, seed: u32) -> Self {
        Field::Random {
            kind: RandomKind::Float,
            min,
            max,
            seed,
        }
    }

    pub fn random_vector(min: f32, max: f32, seed: u32) -> Self {
        Field::Random {
            kind: RandomKind::Vector,
            min,
            max,
            seed,
        }
    }

    /// True with probability `p`.
    pub fn random_bool(p: f32, seed: u32) -> Self {
        Field::Random {
            kind: RandomKind::Bool,
            min: p,
            max: 0.0,
            seed,
        }
    }

    pub fn noise(position: Field, scale: f32) -> Self {
        Field::Noise(Arc::new(position), scale)
    }

    pub fn unary(op: Unary, a: Field) -> Self {
        Field::Unary(op, Arc::new(a))
    }

    pub fn binary(op: Binary, a: Field, b: Field) -> Self {
        Field::Binary(op, Arc::new(a), Arc::new(b))
    }

    pub fn compare(op: Compare, a: Field, b: Field) -> Self {
        Field::Compare(op, Arc::new(a), Arc::new(b))
    }

    // `a + b` and the rest are the operators below; these methods are the
    // same, callable in a chain without importing `std::ops`.
    #[allow(clippy::should_implement_trait)]
    pub fn add(self, b: impl Into<Field>) -> Self {
        Field::binary(Binary::Add, self, b.into())
    }

    #[allow(clippy::should_implement_trait)]
    pub fn sub(self, b: impl Into<Field>) -> Self {
        Field::binary(Binary::Subtract, self, b.into())
    }

    #[allow(clippy::should_implement_trait)]
    pub fn mul(self, b: impl Into<Field>) -> Self {
        Field::binary(Binary::Multiply, self, b.into())
    }

    #[allow(clippy::should_implement_trait)]
    pub fn div(self, b: impl Into<Field>) -> Self {
        Field::binary(Binary::Divide, self, b.into())
    }

    pub fn gt(self, b: impl Into<Field>) -> Self {
        Field::compare(Compare::Greater, self, b.into())
    }

    pub fn lt(self, b: impl Into<Field>) -> Self {
        Field::compare(Compare::Less, self, b.into())
    }

    pub fn x(self) -> Self {
        Field::Separate(Arc::new(self), 0)
    }

    pub fn y(self) -> Self {
        Field::Separate(Arc::new(self), 1)
    }

    pub fn z(self) -> Self {
        Field::Separate(Arc::new(self), 2)
    }

    pub fn switch(cond: Field, a: Field, b: Field) -> Self {
        Field::Switch(Arc::new(cond), Arc::new(a), Arc::new(b))
    }

    pub fn combine(x: Field, y: Field, z: Field) -> Self {
        Field::Combine(Arc::new(x), Arc::new(y), Arc::new(z))
    }

    pub fn map_range(self, from_min: f32, from_max: f32, to_min: f32, to_max: f32) -> Self {
        Field::MapRange(Arc::new(self), from_min, from_max, to_min, to_max)
    }

    /// The field's values over `ctx`'s elements. Nodes the field reads more
    /// than once are evaluated once (see [`super::eval`]).
    pub fn evaluate(&self, ctx: &dyn FieldContext) -> Vec<Value> {
        super::eval::evaluate(self, ctx)
    }

    /// This node's values, its inputs evaluated through [`evaluate`](Self::evaluate).
    pub(super) fn compute(&self, ctx: &dyn FieldContext) -> Vec<Value> {
        let n = ctx.size();
        let index = || match ctx.index() {
            Some(i) => i.into_iter().map(Value::Int).collect(),
            None => (0..n as i32).map(Value::Int).collect(),
        };
        match self {
            Field::Constant(v) => vec![*v; n],
            Field::Position => ctx.position().into_iter().map(Value::Vector).collect(),
            Field::Normal => ctx.normal().into_iter().map(Value::Vector).collect(),
            Field::Index => index(),
            Field::Id => match ctx.attribute("id") {
                Some(c) => c.values(),
                None => index(),
            },
            Field::Attribute(name) => match ctx.attribute(name) {
                Some(c) => c.values(),
                None => vec![Value::Float(0.0); n],
            },
            Field::Unary(op, a) => {
                let a = a.evaluate(ctx);
                map(a.len(), false, |i| unary(*op, a[i]))
            }
            Field::Binary(op, a, b) => {
                let (a, b) = (a.evaluate(ctx), b.evaluate(ctx));
                map(a.len().min(b.len()), false, |i| binary(*op, a[i], b[i]))
            }
            Field::Compare(op, a, b) => {
                let (a, b) = (a.evaluate(ctx), b.evaluate(ctx));
                map(a.len().min(b.len()), false, |i| {
                    Value::Bool(compare(*op, a[i], b[i]))
                })
            }
            Field::Switch(c, a, b) => {
                let pick: Vec<usize> = c
                    .evaluate(ctx)
                    .iter()
                    .map(|v| if v.as_bool() { 0 } else { 1 })
                    .collect();
                super::eval::select(ctx, &pick, &[a, b], &|_| Value::Float(0.0))
            }
            Field::Mix(t, a, b) => {
                let (t, a, b) = (t.evaluate(ctx), a.evaluate(ctx), b.evaluate(ctx));
                map(n, false, |i| {
                    let k = t[i].as_float();
                    match (a[i], b[i]) {
                        // Rotations the shortest way round.
                        (Value::Rotation(x), Value::Rotation(y)) => Value::Rotation(x.slerp(y, k)),
                        _ => binary(
                            Binary::Add,
                            a[i],
                            binary(
                                Binary::Multiply,
                                binary(Binary::Subtract, b[i], a[i]),
                                Value::Float(k),
                            ),
                        ),
                    }
                })
            }
            Field::MapRange(v, a, b, c, d) => {
                let v = v.evaluate(ctx);
                map(v.len(), false, |i| {
                    let t = ((v[i].as_float() - a) / (b - a)).clamp(0.0, 1.0);
                    Value::Float(c + (d - c) * t)
                })
            }
            Field::Combine(x, y, z) => {
                let (x, y, z) = (x.evaluate(ctx), y.evaluate(ctx), z.evaluate(ctx));
                map(n, false, |i| {
                    Value::Vector(Vector3::new(
                        x[i].as_float(),
                        y[i].as_float(),
                        z[i].as_float(),
                    ))
                })
            }
            Field::Separate(v, axis) => v
                .evaluate(ctx)
                .into_iter()
                .map(|x| {
                    let v = x.as_vector();
                    Value::Float(match axis {
                        0 => v.x,
                        1 => v.y,
                        _ => v.z,
                    })
                })
                .collect(),
            Field::Random {
                kind,
                min,
                max,
                seed,
            } => {
                let ids = Field::Id.evaluate(ctx);
                map(ids.len(), true, |i| {
                    let id = ids[i].as_int() as u32;
                    match kind {
                        RandomKind::Float => Value::Float(min + (max - min) * hash01(id, *seed, 0)),
                        RandomKind::Vector => Value::Vector(Vector3::new(
                            min + (max - min) * hash01(id, *seed, 0),
                            min + (max - min) * hash01(id, *seed, 1),
                            min + (max - min) * hash01(id, *seed, 2),
                        )),
                        RandomKind::Bool => Value::Bool(hash01(id, *seed, 0) < *min),
                    }
                })
            }
            Field::Noise(p, scale) => {
                let p = p.evaluate(ctx);
                map(p.len(), true, |i| {
                    Value::Float(fbm(p[i].as_vector() * *scale))
                })
            }
            Field::AlignToVector(v) => v
                .evaluate(ctx)
                .into_iter()
                .map(|x| Value::Vector(super::nodes::euler_aligning_y(x.as_vector())))
                .collect(),
            Field::SampleIndex {
                geometry,
                domain,
                value,
                index,
                clamp,
            } => sample::sample_index(geometry, *domain, value, index, *clamp, ctx),
            Field::SampleNearest {
                geometry,
                domain,
                value,
                position,
            } => sample::sample_nearest(geometry, *domain, value, position, ctx),
            Field::Proximity {
                geometry,
                target,
                position,
                output,
            } => sample::proximity(geometry, *target, position, *output, ctx),
            Field::Raycast {
                geometry,
                position,
                direction,
                length,
                output,
            } => sample::raycast(geometry, position, direction, *length, *output, ctx),
            Field::Accumulate { value, group, mode } => {
                sample::accumulate(value, group.as_deref(), *mode, ctx)
            }
            Field::Texture {
                kind,
                vector,
                scale,
                param,
                output,
            } => {
                let v = vector.evaluate(ctx);
                map(v.len(), true, |i| {
                    texture::texture(*kind, v[i].as_vector(), *scale, *param, *output)
                })
            }
            Field::ColorRamp(f, stops) => f
                .evaluate(ctx)
                .into_iter()
                .map(|t| {
                    let c = texture::color_ramp(stops, t.as_float());
                    Value::Vector(Vector3::new(c[0], c[1], c[2]))
                })
                .collect(),
            Field::FloatCurve(f, points) => f
                .evaluate(ctx)
                .into_iter()
                .map(|x| Value::Float(texture::float_curve(points, x.as_float())))
                .collect(),
            Field::VectorRotate {
                mode,
                vector,
                center,
                axis,
                angle,
            } => {
                let (v, c, a, t) = (
                    vector.evaluate(ctx),
                    center.evaluate(ctx),
                    axis.evaluate(ctx),
                    angle.evaluate(ctx),
                );
                map(n, true, |i| {
                    Value::Vector(texture::rotate(
                        *mode,
                        v[i].as_vector(),
                        c[i].as_vector(),
                        a[i].as_vector(),
                        t[i].as_float(),
                    ))
                })
            }
            Field::Input(kind) => texture::input(*kind, ctx),
            Field::Topology(t) => super::topology::evaluate(t, ctx),
            Field::Function(f) => super::functions::evaluate(f, ctx),
            Field::Layers(list, output) => super::field_layers::evaluate(list, *output, ctx),
            Field::SampleVolume { geometry, position } => {
                super::volume::sample_volume(geometry, position, ctx)
            }
            Field::Image { image, uv } => super::image::evaluate_image(image, uv, ctx),
            Field::Falloff {
                shape,
                a,
                b,
                radius,
                softness,
                invert,
            } => super::deform::evaluate_falloff(*shape, *a, *b, *radius, *softness, *invert, ctx),
            Field::Hash(v, seed) => v
                .evaluate(ctx)
                .into_iter()
                .map(|x| {
                    let bits = match x {
                        Value::Int(i) => i as u32,
                        Value::Bool(b) => b as u32,
                        Value::Vector(p) => {
                            p.x.to_bits()
                                ^ p.y.to_bits().rotate_left(11)
                                ^ p.z.to_bits().rotate_left(22)
                        }
                        other => other.as_float().to_bits(),
                    };
                    Value::Int((hash01(bits, *seed, 0) * 2_147_483_647.0) as i32)
                })
                .collect(),
            Field::Blur {
                value,
                iterations,
                weight,
            } => super::fields_more::blur(value, *iterations, weight, ctx),
            Field::AtIndex { value, index } => {
                let v = value.evaluate(ctx);
                let zero = v.first().map(|x| match x {
                    Value::Vector(_) => Value::Vector(Vector3::ZERO),
                    Value::Int(_) => Value::Int(0),
                    Value::Bool(_) => Value::Bool(false),
                    _ => Value::Float(0.0),
                });
                index
                    .evaluate(ctx)
                    .iter()
                    .map(|i| {
                        let i = i.as_int();
                        if i >= 0 && (i as usize) < v.len() {
                            v[i as usize]
                        } else {
                            zero.unwrap_or(Value::Float(0.0))
                        }
                    })
                    .collect()
            }
            Field::OnDomain { value, domain } => super::fields_more::on_domain(value, *domain, ctx),
            Field::SampleCurve {
                geometry,
                at,
                curve,
                by_length,
                value,
                output,
            } => super::fields_more::sample_curve(
                geometry,
                at,
                curve,
                *by_length,
                value.as_deref(),
                *output,
                ctx,
            ),
            Field::UvUnwrap {
                selection,
                seam,
                margin,
            } => match ctx.mesh() {
                Some((m, d)) => {
                    let faces: Vec<bool> = selection
                        .evaluate(&MeshContext {
                            mesh: m,
                            domain: Domain::Face,
                        })
                        .iter()
                        .map(|v| v.as_bool())
                        .collect();
                    let edges = m.edges();
                    let cut: std::collections::HashSet<[u32; 2]> = seam
                        .evaluate(&MeshContext {
                            mesh: m,
                            domain: Domain::Edge,
                        })
                        .iter()
                        .zip(&edges)
                        .filter(|(v, _)| v.as_bool())
                        .map(|(_, e)| *e)
                        .collect();
                    let uv = super::uv::unwrap(m, &faces, &|e| cut.contains(&e), *margin);
                    m.adapt(&Column::Vector(uv.into()), Domain::Corner, d)
                        .values()
                }
                None => vec![Value::Vector(Vector3::ZERO); n],
            },
            Field::PackUvIslands {
                uv,
                selection,
                margin,
                rotate,
            } => match ctx.mesh() {
                Some((m, d)) => {
                    let faces: Vec<bool> = selection
                        .evaluate(&MeshContext {
                            mesh: m,
                            domain: Domain::Face,
                        })
                        .iter()
                        .map(|v| v.as_bool())
                        .collect();
                    let current: Vec<Vector3> = uv
                        .evaluate(&MeshContext {
                            mesh: m,
                            domain: Domain::Corner,
                        })
                        .iter()
                        .map(|v| v.as_vector())
                        .collect();
                    let packed = super::uv::pack_islands(m, &current, &faces, *margin, *rotate);
                    m.adapt(&Column::Vector(packed.into()), Domain::Corner, d)
                        .values()
                }
                None => vec![Value::Vector(Vector3::ZERO); n],
            },
        }
    }

    /// As [`evaluate`](Self::evaluate), into a typed column.
    pub fn evaluate_column(&self, ctx: &dyn FieldContext) -> Column {
        Column::from_values(&self.evaluate(ctx))
    }
}

fn unary(op: Unary, v: Value) -> Value {
    let f = |g: fn(f32) -> f32| match v {
        Value::Vector(a) => Value::Vector(Vector3::new(g(a.x), g(a.y), g(a.z))),
        other => Value::Float(g(other.as_float())),
    };
    match op {
        Unary::Negate => f(|x| -x),
        Unary::Abs => f(f32::abs),
        Unary::Floor => f(f32::floor),
        Unary::Ceil => f(f32::ceil),
        Unary::Fract => f(|x| x - x.floor()),
        Unary::Sqrt => f(|x| x.max(0.0).sqrt()),
        Unary::Sin => f(f32::sin),
        Unary::Cos => f(f32::cos),
        Unary::Length => Value::Float(v.as_vector().length()),
        Unary::Normalize => Value::Vector(v.as_vector().normalize()),
        Unary::Not => Value::Bool(!v.as_bool()),
        Unary::Truncate => Value::Int(v.as_float().trunc() as i32),
        Unary::Round => Value::Int(v.as_float().round() as i32),
        Unary::Tan => f(f32::tan),
        Unary::Asin => f(|x| x.clamp(-1.0, 1.0).asin()),
        Unary::Acos => f(|x| x.clamp(-1.0, 1.0).acos()),
        Unary::Atan => f(f32::atan),
        Unary::Exp => f(f32::exp),
        Unary::Log => f(|x| if x > 0.0 { x.ln() } else { 0.0 }),
        Unary::Sign => f(|x| {
            if x > 0.0 {
                1.0
            } else if x < 0.0 {
                -1.0
            } else {
                0.0
            }
        }),
    }
}

fn binary(op: Binary, a: Value, b: Value) -> Value {
    let vector = matches!(a, Value::Vector(_)) || matches!(b, Value::Vector(_));
    let per = |g: fn(f32, f32) -> f32| {
        if vector {
            let (x, y) = (a.as_vector(), b.as_vector());
            Value::Vector(Vector3::new(g(x.x, y.x), g(x.y, y.y), g(x.z, y.z)))
        } else if matches!((a, b), (Value::Int(_), Value::Int(_))) {
            Value::Int(g(a.as_float(), b.as_float()) as i32)
        } else {
            Value::Float(g(a.as_float(), b.as_float()))
        }
    };
    match op {
        Binary::Add => per(|x, y| x + y),
        Binary::Subtract => per(|x, y| x - y),
        Binary::Multiply => per(|x, y| x * y),
        Binary::Divide => per(|x, y| if y != 0.0 { x / y } else { 0.0 }),
        Binary::Power => per(|x, y| x.powf(y)),
        Binary::Minimum => per(f32::min),
        Binary::Maximum => per(f32::max),
        Binary::Modulo => per(|x, y| {
            if y != 0.0 {
                x - y * (x / y).floor()
            } else {
                0.0
            }
        }),
        Binary::Dot => Value::Float(a.as_vector().dot(b.as_vector())),
        Binary::Cross => Value::Vector(a.as_vector().cross(b.as_vector())),
        Binary::Distance => Value::Float(a.as_vector().distance_to(b.as_vector())),
        Binary::And => Value::Bool(a.as_bool() && b.as_bool()),
        Binary::Or => Value::Bool(a.as_bool() || b.as_bool()),
        Binary::Atan2 => per(f32::atan2),
    }
}

fn compare(op: Compare, a: Value, b: Value) -> bool {
    let (x, y) = if matches!(a, Value::Vector(_)) || matches!(b, Value::Vector(_)) {
        (a.as_vector().length(), b.as_vector().length())
    } else {
        (a.as_float(), b.as_float())
    };
    match op {
        Compare::Less => x < y,
        Compare::LessEqual => x <= y,
        Compare::Greater => x > y,
        Compare::GreaterEqual => x >= y,
        Compare::Equal => (x - y).abs() <= 1e-5,
        Compare::NotEqual => (x - y).abs() > 1e-5,
    }
}

/// A hash of an id, a seed and a channel, in [0, 1): stable across runs
/// and platforms.
pub fn hash01(id: u32, seed: u32, channel: u32) -> f32 {
    let mut h = id
        .wrapping_mul(0x9E37_79B1)
        .wrapping_add(seed.wrapping_mul(0x85EB_CA77))
        .wrapping_add(channel.wrapping_mul(0xC2B2_AE3D));
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297A_2D39);
    h ^= h >> 15;
    (h >> 8) as f32 / (1u32 << 24) as f32
}

fn lattice(x: i32, y: i32, z: i32) -> f32 {
    hash01(
        (x as u32).wrapping_mul(73_856_093)
            ^ (y as u32).wrapping_mul(19_349_663)
            ^ (z as u32).wrapping_mul(83_492_791),
        7,
        0,
    )
}

/// Value noise at `p`, smoothly interpolated, in [0, 1].
fn value_noise(p: Vector3) -> f32 {
    let (fx, fy, fz) = (p.x.floor(), p.y.floor(), p.z.floor());
    let (ix, iy, iz) = (fx as i32, fy as i32, fz as i32);
    let s = |t: f32| t * t * (3.0 - 2.0 * t);
    let (u, v, w) = (s(p.x - fx), s(p.y - fy), s(p.z - fz));
    let l = |a: f32, b: f32, t: f32| a + (b - a) * t;
    // Wrapping: a huge position saturates `as i32`, and one more cell
    // past it must not overflow.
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

/// Four octaves of value noise, in [0, 1].
pub(super) fn fbm(p: Vector3) -> f32 {
    let mut sum = 0.0;
    let mut amp = 0.5;
    let mut q = p;
    let mut norm = 0.0;
    for _ in 0..4 {
        sum += amp * value_noise(q);
        norm += amp;
        q = q * 2.03 + Vector3::new(17.0, 9.0, 3.0);
        amp *= 0.5;
    }
    sum / norm
}

/// What a field reads from: a geometry component's elements in one domain.
pub trait FieldContext {
    fn size(&self) -> usize;
    fn position(&self) -> Vec<Vector3>;
    fn normal(&self) -> Vec<Vector3>;
    fn attribute(&self, name: &str) -> Option<Column>;
    /// Each element's index in its domain, when it is not its place here:
    /// a subset of another context's elements. `None` is `0..size`.
    fn index(&self) -> Option<Vec<i32>> {
        None
    }
    /// The mesh and domain, when this is a mesh's — for inputs that read
    /// topology.
    fn mesh(&self) -> Option<(&Mesh, Domain)> {
        None
    }
    /// The curves and domain, when these are curves.
    fn curves(&self) -> Option<(&Curves, Domain)> {
        None
    }
    /// The instances, when these are instances.
    fn instances(&self) -> Option<&Instances> {
        None
    }
}

/// A mesh seen in one domain.
pub struct MeshContext<'a> {
    pub mesh: &'a Mesh,
    pub domain: Domain,
}

impl FieldContext for MeshContext<'_> {
    fn size(&self) -> usize {
        self.mesh.domain_size(self.domain)
    }

    fn position(&self) -> Vec<Vector3> {
        let col = Column::Vector(self.mesh.positions.clone());
        match self.mesh.adapt(&col, Domain::Point, self.domain) {
            Column::Vector(v) => v.into_vec(),
            _ => unreachable!(),
        }
    }

    fn normal(&self) -> Vec<Vector3> {
        match self.domain {
            Domain::Face => self.mesh.face_normals(),
            Domain::Point => self.mesh.point_normals(),
            d => match self.mesh.adapt(
                &Column::Vector(self.mesh.face_normals().into()),
                Domain::Face,
                d,
            ) {
                Column::Vector(v) => v.into_iter().map(|n| n.normalize()).collect(),
                _ => unreachable!(),
            },
        }
    }

    fn attribute(&self, name: &str) -> Option<Column> {
        for d in [Domain::Point, Domain::Face, Domain::Corner] {
            if let Some(c) = self.mesh.attributes(d).and_then(|a| a.get(name)) {
                return Some(self.mesh.adapt(c, d, self.domain));
            }
        }
        None
    }
    fn mesh(&self) -> Option<(&Mesh, Domain)> {
        Some((self.mesh, self.domain))
    }
}

pub struct PointContext<'a>(pub &'a PointCloud);

impl FieldContext for PointContext<'_> {
    fn size(&self) -> usize {
        self.0.positions.len()
    }
    fn position(&self) -> Vec<Vector3> {
        self.0.positions.to_vec()
    }
    fn normal(&self) -> Vec<Vector3> {
        match self.0.attributes.get("normal") {
            Some(Column::Vector(v)) => v.to_vec(),
            _ => vec![Vector3::UP; self.size()],
        }
    }
    fn attribute(&self, name: &str) -> Option<Column> {
        self.0.attributes.get(name).cloned()
    }
}

/// Curves, per point or per curve.
pub struct CurveContext<'a> {
    pub curves: &'a Curves,
    pub domain: Domain,
}

impl FieldContext for CurveContext<'_> {
    fn size(&self) -> usize {
        match self.domain {
            Domain::Curve => self.curves.curves_len(),
            _ => self.curves.positions.len(),
        }
    }
    fn position(&self) -> Vec<Vector3> {
        match self.domain {
            Domain::Curve => (0..self.curves.curves_len())
                .map(|c| {
                    let r = self.curves.points(c);
                    let n = r.len().max(1) as f32;
                    r.fold(Vector3::ZERO, |a, i| a + self.curves.positions[i]) * (1.0 / n)
                })
                .collect(),
            _ => self.curves.positions.to_vec(),
        }
    }
    fn normal(&self) -> Vec<Vector3> {
        match self.domain {
            Domain::Curve => vec![Vector3::UP; self.size()],
            _ => self.curves.tangents(),
        }
    }
    fn attribute(&self, name: &str) -> Option<Column> {
        match self.domain {
            Domain::Curve => self.curves.curve_attributes.get(name).cloned(),
            _ => self.curves.point_attributes.get(name).cloned(),
        }
    }
    fn curves(&self) -> Option<(&Curves, Domain)> {
        Some((self.curves, self.domain))
    }
}

pub struct InstanceContext<'a>(pub &'a Instances);

impl FieldContext for InstanceContext<'_> {
    fn size(&self) -> usize {
        self.0.len()
    }
    fn position(&self) -> Vec<Vector3> {
        self.0
            .transforms
            .iter()
            .map(|m| Vector3::new(m.elements[12], m.elements[13], m.elements[14]))
            .collect()
    }
    fn normal(&self) -> Vec<Vector3> {
        self.0
            .transforms
            .iter()
            .map(|m| Vector3::new(m.elements[8], m.elements[9], m.elements[10]).normalize())
            .collect()
    }
    fn instances(&self) -> Option<&Instances> {
        Some(self.0)
    }
    fn attribute(&self, name: &str) -> Option<Column> {
        self.0.attributes.get(name).cloned()
    }
}
