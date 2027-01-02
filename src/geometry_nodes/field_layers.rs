//! Field layers: Cinema 4D's Fields system.
//!
//! A [`FieldList`] is a stack of layers, evaluated from the first (the
//! bottom) up. Each layer gives a value by where an element is — inside a
//! shape, near a spline, on another object's points, by a noise, a sound,
//! a vertex map, any other [`Field`] — remaps it ([`Remap`]: strength,
//! inner offset, contour, invert) and blends it onto what the layers below
//! made ([`LayerBlend`], opacity, a mask). Modifier layers change what is
//! below them instead: clamp, quantize, a curve, a formula, a gradient of
//! colours — and Decay, Delay and Freeze, which remember.
//!
//! A list is a field three ways — [`FieldList::value`],
//! [`FieldList::color`] and [`FieldList::direction`] — so one list drives
//! an effector's strength, a deformer's factor, a selection, a vertex map
//! (Store Named Attribute) or a volume (Field to SDF) alike.
//!
//! Layers sit in frames of their own ([`FieldLayer::transform`]): a shape
//! is made at the origin and moved, turned and scaled as an object would
//! be. Threers is Y-up: cylinders, cones, capsules and pinwheels stand on
//! Y, a torus lies in XZ, a linear field runs along X.
//!
//! What remembers does so in an attribute of the geometry it acts on: the
//! layer reads `state` as what it gave the frame before, and
//! [`FieldList::advance`] writes what it gives now. In a Simulation zone
//! that is one node on the zone's state.
//!
//! ```
//! use threers::geometry_nodes::field_layers::{FieldLayer, FieldList, LayerBlend, Shape};
//! use threers::geometry_nodes::{nodes, Domain};
//! use threers::math::Vector3;
//! // A ball of influence with a bite taken out of it, in four steps.
//! let fields = FieldList::new()
//!     .with(FieldLayer::shape(Shape::Sphere { radius: 2.0 }))
//!     .with(
//!         FieldLayer::shape(Shape::Box { size: Vector3::new(1.0, 4.0, 4.0) })
//!             .at(Vector3::new(1.5, 0.0, 0.0))
//!             .blend(LayerBlend::Subtract),
//!     )
//!     .with(FieldLayer::quantize(4));
//! let grid = nodes::mesh_grid(4.0, 4.0, 9, 9);
//! let weighted = nodes::store_named_attribute(&grid, Domain::Point, "weight", &fields.value());
//! assert!(weighted.mesh.unwrap().point_attributes.contains_key("weight"));
//! ```

use std::collections::HashMap;
use std::sync::Arc;

use super::field::{fbm, hash01, Field, FieldContext};
use super::geometry::{Column, Curves, Domain, Geometry, Instances, Mesh, Value};
use super::sample::{ProximityOutput, ProximityTarget};
use super::texture::{color_ramp, float_curve};
use crate::math::{Matrix4, Vector3};

/// The attribute a [`Source::Formula`] reads the value below it from
/// (`value` in a formula made by [`FieldLayer::formula`]).
pub const BELOW: &str = "field_value";

/// How a layer's value meets the value below it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LayerBlend {
    /// The layer's value replaces what is below.
    #[default]
    Normal,
    Add,
    Subtract,
    Multiply,
    Min,
    Max,
    Screen,
    Overlay,
    Average,
    Difference,
}

impl LayerBlend {
    pub fn from_name(s: &str) -> Option<Self> {
        Some(match s {
            "Normal" => Self::Normal,
            "Add" => Self::Add,
            "Subtract" => Self::Subtract,
            "Multiply" => Self::Multiply,
            "Min" | "Minimum" => Self::Min,
            "Max" | "Maximum" => Self::Max,
            "Screen" => Self::Screen,
            "Overlay" => Self::Overlay,
            "Average" => Self::Average,
            "Difference" => Self::Difference,
            _ => return None,
        })
    }

    /// `b` over `a`.
    pub fn mix(self, a: f32, b: f32) -> f32 {
        match self {
            Self::Normal => b,
            Self::Add => a + b,
            Self::Subtract => a - b,
            Self::Multiply => a * b,
            Self::Min => a.min(b),
            Self::Max => a.max(b),
            Self::Screen => 1.0 - (1.0 - a) * (1.0 - b),
            Self::Overlay => {
                if a < 0.5 {
                    2.0 * a * b
                } else {
                    1.0 - 2.0 * (1.0 - a) * (1.0 - b)
                }
            }
            Self::Average => (a + b) * 0.5,
            Self::Difference => (a - b).abs(),
        }
    }
}

/// The shape a remapped value takes between 0 and 1.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Contour {
    #[default]
    None,
    /// Squared: slow out of zero.
    Quadratic,
    /// 0 below the threshold, 1 from it.
    Step(f32),
    /// Held to this many levels, 0 and 1 among them.
    Quantize(u32),
    /// Through a curve: points (x, y) sorted by x, linear between.
    Curve(Vec<(f32, f32)>),
}

fn quantize(v: f32, steps: u32) -> f32 {
    if steps < 2 {
        return if steps == 0 { v } else { 0.0 };
    }
    let n = steps as f32;
    (v.clamp(0.0, 1.0) * n).floor().min(n - 1.0) / (n - 1.0)
}

/// What a layer does to its value before it is blended: C4D's Remapping.
#[derive(Debug, Clone, PartialEq)]
pub struct Remap {
    /// The result times this.
    pub strength: f32,
    pub invert: bool,
    /// The share of the way in from the edge that is already 1: at 0.5 a
    /// sphere is full out to half its radius.
    pub inner_offset: f32,
    /// What 0 and 1 become.
    pub min: f32,
    pub max: f32,
    pub contour: Contour,
    /// Hold the value to 0..1 before anything else.
    pub clamp: bool,
}

impl Default for Remap {
    fn default() -> Self {
        Remap {
            strength: 1.0,
            invert: false,
            inner_offset: 0.0,
            min: 0.0,
            max: 1.0,
            contour: Contour::None,
            clamp: true,
        }
    }
}

impl Remap {
    pub fn apply(&self, raw: f32) -> f32 {
        let mut v = if raw.is_nan() { 0.0 } else { raw };
        if self.clamp {
            v = v.clamp(0.0, 1.0);
        }
        if self.inner_offset > 0.0 {
            v = (v / (1.0 - self.inner_offset).max(1e-6)).min(1.0);
        }
        v = match &self.contour {
            Contour::None => v,
            Contour::Quadratic => v * v.abs(),
            Contour::Step(at) => (v >= *at) as u8 as f32,
            Contour::Quantize(n) => quantize(v, *n),
            Contour::Curve(points) => float_curve(points, v),
        };
        if self.invert {
            v = 1.0 - v;
        }
        (self.min + (self.max - self.min) * v) * self.strength
    }
}

/// A shape field, at the origin of its layer's frame: 1 at its core,
/// falling evenly to 0 at its surface.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Shape {
    Sphere {
        radius: f32,
    },
    /// 0 at `-length / 2` on X, 1 at `+length / 2`.
    Linear {
        length: f32,
    },
    Box {
        size: Vector3,
    },
    /// About Y.
    Cylinder {
        radius: f32,
        height: f32,
    },
    /// About Y, its tip up.
    Cone {
        radius: f32,
        height: f32,
    },
    /// A ring of `radius` in XZ, `tube` thick.
    Torus {
        radius: f32,
        tube: f32,
    },
    /// About Y, `height` from end to end.
    Capsule {
        radius: f32,
        height: f32,
    },
    /// C4D's Radial field: wedges about Y, for pies and pinwheels. 1 from
    /// `start` to `end` (radians, from +X toward +Z), easing in over
    /// `start_transition` before and out over `end_transition` after; the
    /// turn is divided into `iterations` such wedges, all turned by
    /// `offset`.
    Pinwheel {
        start: f32,
        end: f32,
        start_transition: f32,
        end_transition: f32,
        iterations: u32,
        offset: f32,
    },
}

impl Shape {
    pub fn from_name(s: &str) -> Option<Self> {
        Some(match s {
            "Sphere" | "Spherical" => Shape::Sphere { radius: 1.0 },
            "Linear" => Shape::Linear { length: 1.0 },
            "Box" => Shape::Box {
                size: Vector3::ONE * 2.0,
            },
            "Cylinder" => Shape::Cylinder {
                radius: 1.0,
                height: 2.0,
            },
            "Cone" => Shape::Cone {
                radius: 1.0,
                height: 2.0,
            },
            "Torus" => Shape::Torus {
                radius: 1.0,
                tube: 0.25,
            },
            "Capsule" => Shape::Capsule {
                radius: 0.5,
                height: 2.0,
            },
            _ => return None,
        })
    }

    /// The value at `p`, in the shape's own frame, before remapping: above
    /// 0 inside, at or below it outside.
    pub fn raw(&self, p: Vector3) -> f32 {
        let tiny = 1e-9;
        let rho = (p.x * p.x + p.z * p.z).sqrt();
        match *self {
            Shape::Sphere { radius } => 1.0 - p.length() / radius.max(tiny),
            Shape::Linear { length } => 0.5 + p.x / length.max(tiny),
            Shape::Box { size } => {
                let h = size * 0.5;
                1.0 - (p.x.abs() / h.x.max(tiny))
                    .max(p.y.abs() / h.y.max(tiny))
                    .max(p.z.abs() / h.z.max(tiny))
            }
            Shape::Cylinder { radius, height } => {
                1.0 - (rho / radius.max(tiny)).max(p.y.abs() / (height * 0.5).max(tiny))
            }
            Shape::Cone { radius, height } => {
                let h = height.max(tiny);
                let t = (p.y + h * 0.5) / h;
                if !(0.0..=1.0).contains(&t) {
                    return 0.0;
                }
                1.0 - (rho / (radius * (1.0 - t)).max(tiny)).max(p.y.abs() / (h * 0.5))
            }
            Shape::Torus { radius, tube } => {
                let q = ((rho - radius) * (rho - radius) + p.y * p.y).sqrt();
                1.0 - q / tube.max(tiny)
            }
            Shape::Capsule { radius, height } => {
                let half = (height * 0.5 - radius).max(0.0);
                let on = Vector3::new(0.0, p.y.clamp(-half, half), 0.0);
                1.0 - p.distance_to(on) / radius.max(tiny)
            }
            Shape::Pinwheel {
                start,
                end,
                start_transition,
                end_transition,
                iterations,
                offset,
            } => {
                let tau = std::f32::consts::TAU;
                let turn = (p.z.atan2(p.x) - offset).rem_euclid(tau) / tau;
                let u = (turn * iterations.max(1) as f32).fract() * tau;
                let (lo, hi) = (start.min(end), start.max(end));
                let at = |c: f32| {
                    if c < lo {
                        if start_transition > 0.0 {
                            1.0 - (lo - c) / start_transition
                        } else {
                            0.0
                        }
                    } else if c > hi {
                        if end_transition > 0.0 {
                            1.0 - (c - hi) / end_transition
                        } else {
                            0.0
                        }
                    } else {
                        1.0
                    }
                };
                at(u).max(at(u - tau)).max(at(u + tau)).max(0.0)
            }
        }
    }
}

/// How a [`Source::Random`] draws.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RandomMode {
    /// A noise of position: `scale` features a unit, drifting with `time`.
    Noise { scale: f32, time: f32 },
    /// One draw per element, by its id.
    Element,
}

/// How a [`Source::Sound`] reads its bands.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SoundMode {
    /// The loudest band.
    Peak,
    Average,
    /// The bands laid along X over `length`, centred: low notes at −X.
    Along {
        length: f32,
    },
}

/// How a [`Source::Spline`] measures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplineMode {
    /// 1 on the spline, 0 `radius` from it.
    Near,
    /// How far along the spline the nearest place on it is, 0 → 1, within
    /// `radius` of it (anywhere when `radius` is 0).
    Along,
    /// 1 inside the closed splines, seen along their plane's normal.
    Inside,
    Outside,
}

impl SplineMode {
    pub fn from_name(s: &str) -> Option<Self> {
        Some(match s {
            "Near" | "Radius" => Self::Near,
            "Along" => Self::Along,
            "Inside" | "Mask" => Self::Inside,
            "Outside" => Self::Outside,
            _ => return None,
        })
    }
}

/// What of an object a [`Source::Object`] measures to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjectMode {
    /// Its points: a mesh's, a cloud's, a curve's, its instances' places.
    Points,
    /// Its faces.
    Surface,
    /// 1 inside the closed mesh, falling to 0 `radius` outside it.
    Volume,
}

impl ObjectMode {
    pub fn from_name(s: &str) -> Option<Self> {
        Some(match s {
            "Points" | "Point" => Self::Points,
            "Surface" => Self::Surface,
            "Volume" => Self::Volume,
            _ => return None,
        })
    }
}

/// What a Freeze does with what it holds, each time it advances.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FreezeMode {
    /// Nothing: the values stay as caught.
    #[default]
    Hold,
    /// Each element takes the greatest value within `radius` of it.
    Grow,
    /// The least.
    Shrink,
    /// The mean.
    Blur,
}

impl FreezeMode {
    pub fn from_name(s: &str) -> Option<Self> {
        Some(match s {
            "Hold" | "None" => Self::Hold,
            "Grow" => Self::Grow,
            "Shrink" => Self::Shrink,
            "Blur" | "Average" => Self::Blur,
            _ => return None,
        })
    }
}

/// What a layer is.
#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    // Fields and field layers: they make a value.
    /// The same everywhere.
    Solid(f32),
    Shape(Shape),
    Random {
        mode: RandomMode,
        seed: u32,
    },
    /// The loudness of a sound: `bands` as [`super::mograph::spectrum`]
    /// gives them, of which the share from `low` to `high` (0 the lowest
    /// band, 1 the highest) is read.
    Sound {
        bands: Vec<f32>,
        low: f32,
        high: f32,
        mode: SoundMode,
    },
    /// Near, along, inside or outside the curves of a geometry.
    Spline {
        curve: Arc<Geometry>,
        mode: SplineMode,
        radius: f32,
    },
    /// Round another geometry's points, on its surface or in its volume:
    /// 1 there, 0 `radius` away.
    Object {
        geometry: Arc<Geometry>,
        mode: ObjectMode,
        radius: f32,
    },
    /// 0 at the first element, 1 at the last.
    Step,
    /// Any field: a vertex map (an attribute), a texture, a formula, a
    /// volume sampled.
    Field(Field),
    /// Another list, as one layer.
    Group(Arc<FieldList>),

    // Modifiers: they change the value below them. Their layer's remap
    // and blend are not used; its opacity and mask are.
    Clamp {
        min: f32,
        max: f32,
    },
    Invert,
    /// Posterised to this many levels.
    Quantize(u32),
    /// Through a curve: points (x, y) sorted by x.
    Curve(Vec<(f32, f32)>),
    /// `[from_min, from_max]` onto `[to_min, to_max]`, unclamped.
    RangeMap {
        from_min: f32,
        from_max: f32,
        to_min: f32,
        to_max: f32,
    },
    /// A field that reads the value below as the attribute [`BELOW`].
    Formula(Field),
    /// The colour becomes the value below looked up in a gradient.
    Colorize(Vec<(f32, [f32; 4])>),
    /// The value rises at once and falls slowly: what it gave before loses
    /// the share `fade` of itself each second, and the greater of that and
    /// the value below is given. At 0 nothing ever falls back.
    Decay {
        fade: f32,
        dt: f32,
        state: String,
    },
    /// The value follows the one below, closing half the gap every
    /// `amount` seconds.
    Delay {
        amount: f32,
        dt: f32,
        state: String,
    },
    /// The value below, caught the first time the list advances and held
    /// from then on, growing, shrinking or blurring by `radius` each
    /// advance. Remove the `state` attribute to catch it again.
    Freeze {
        mode: FreezeMode,
        radius: f32,
        state: String,
    },
}

impl Source {
    fn is_modifier(&self) -> bool {
        matches!(
            self,
            Source::Clamp { .. }
                | Source::Invert
                | Source::Quantize(_)
                | Source::Curve(_)
                | Source::RangeMap { .. }
                | Source::Formula(_)
                | Source::Colorize(_)
                | Source::Decay { .. }
                | Source::Delay { .. }
                | Source::Freeze { .. }
        )
    }

    fn state(&self) -> Option<&str> {
        match self {
            Source::Decay { state, .. }
            | Source::Delay { state, .. }
            | Source::Freeze { state, .. } => Some(state),
            _ => None,
        }
    }
}

/// The colour a layer lays down where it has a value.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Tint {
    /// None: the colour below shows through (a group hands on its own).
    #[default]
    None,
    Solid([f32; 3]),
    /// By the layer's value.
    Gradient(Vec<(f32, [f32; 4])>),
    Field(Field),
}

/// One layer of a [`FieldList`].
#[derive(Debug, Clone, PartialEq)]
pub struct FieldLayer {
    pub source: Source,
    /// The layer's frame: where its shape, noise, spline or object is.
    pub transform: Matrix4,
    pub remap: Remap,
    pub blend: LayerBlend,
    pub opacity: f32,
    /// A list whose value (0..1) is how much of this layer shows.
    pub mask: Option<Arc<FieldList>>,
    pub color: Tint,
    pub enabled: bool,
}

impl FieldLayer {
    pub fn new(source: Source) -> Self {
        FieldLayer {
            source,
            transform: Matrix4::identity(),
            remap: Remap::default(),
            blend: LayerBlend::Normal,
            opacity: 1.0,
            mask: None,
            color: Tint::None,
            enabled: true,
        }
    }

    pub fn shape(shape: Shape) -> Self {
        Self::new(Source::Shape(shape))
    }

    pub fn solid(value: f32) -> Self {
        Self::new(Source::Solid(value))
    }

    /// Any field as a layer.
    pub fn field(field: Field) -> Self {
        Self::new(Source::Field(field))
    }

    /// A vertex map of the geometry the list acts on: its attribute `name`.
    pub fn vertex_map(name: &str) -> Self {
        Self::field(Field::attribute(name))
    }

    /// A vertex map of another geometry: the attribute `name` of its
    /// element (in `domain`) nearest each place.
    pub fn vertex_map_of(geometry: &Geometry, domain: Domain, name: &str) -> Self {
        Self::field(Field::sample_nearest(
            geometry,
            domain,
            Field::attribute(name),
            Field::Position,
        ))
    }

    /// A volume's density (or distance) where each element is.
    pub fn volume(geometry: &Geometry) -> Self {
        Self::field(Field::sample_volume(geometry, Field::Position))
    }

    /// A noise of position.
    pub fn noise(scale: f32, seed: u32, time: f32) -> Self {
        Self::new(Source::Random {
            mode: RandomMode::Noise { scale, time },
            seed,
        })
    }

    /// One random value per element.
    pub fn random(seed: u32) -> Self {
        Self::new(Source::Random {
            mode: RandomMode::Element,
            seed,
        })
    }

    pub fn sound(bands: &[f32], low: f32, high: f32, mode: SoundMode) -> Self {
        Self::new(Source::Sound {
            bands: bands.to_vec(),
            low,
            high,
            mode,
        })
    }

    pub fn spline(curve: &Geometry, mode: SplineMode, radius: f32) -> Self {
        Self::new(Source::Spline {
            curve: Arc::new(curve.clone()),
            mode,
            radius,
        })
    }

    pub fn object(geometry: &Geometry, mode: ObjectMode, radius: f32) -> Self {
        Self::new(Source::Object {
            geometry: Arc::new(geometry.clone()),
            mode,
            radius,
        })
    }

    pub fn step() -> Self {
        Self::new(Source::Step)
    }

    /// 0 → 1 every `period` seconds of `time`; there and back with
    /// `ping_pong`.
    pub fn time(time: f32, period: f32, ping_pong: bool) -> Self {
        let t = (time / period.max(1e-9)).rem_euclid(if ping_pong { 2.0 } else { 1.0 });
        Self::solid(if t > 1.0 { 2.0 - t } else { t })
    }

    pub fn group(list: FieldList) -> Self {
        Self::new(Source::Group(Arc::new(list)))
    }

    pub fn clamp(min: f32, max: f32) -> Self {
        Self::new(Source::Clamp { min, max })
    }

    pub fn inverted() -> Self {
        Self::new(Source::Invert)
    }

    pub fn quantize(steps: u32) -> Self {
        Self::new(Source::Quantize(steps))
    }

    pub fn curve(points: Vec<(f32, f32)>) -> Self {
        Self::new(Source::Curve(points))
    }

    pub fn range_map(from_min: f32, from_max: f32, to_min: f32, to_max: f32) -> Self {
        Self::new(Source::RangeMap {
            from_min,
            from_max,
            to_min,
            to_max,
        })
    }

    /// A formula of `value`, the value below (and of anything else a
    /// formula reads: `P`, `@attr`, `i` …).
    pub fn formula(src: &str) -> Result<Self, String> {
        Ok(Self::new(Source::Formula(super::expr::parse(
            src,
            &[("value", Field::attribute(BELOW))],
        )?)))
    }

    pub fn colorize(stops: Vec<(f32, [f32; 4])>) -> Self {
        Self::new(Source::Colorize(stops))
    }

    pub fn decay(fade: f32, dt: f32, state: &str) -> Self {
        Self::new(Source::Decay {
            fade,
            dt,
            state: state.into(),
        })
    }

    pub fn delay(amount: f32, dt: f32, state: &str) -> Self {
        Self::new(Source::Delay {
            amount,
            dt,
            state: state.into(),
        })
    }

    pub fn freeze(mode: FreezeMode, radius: f32, state: &str) -> Self {
        Self::new(Source::Freeze {
            mode,
            radius,
            state: state.into(),
        })
    }

    /// The layer's frame moved to `position`.
    pub fn at(mut self, position: Vector3) -> Self {
        self.transform = Matrix4::translation(position).multiply(&self.transform);
        self
    }

    pub fn transformed(mut self, transform: Matrix4) -> Self {
        self.transform = transform;
        self
    }

    pub fn blend(mut self, blend: LayerBlend) -> Self {
        self.blend = blend;
        self
    }

    pub fn opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity;
        self
    }

    pub fn remap(mut self, remap: Remap) -> Self {
        self.remap = remap;
        self
    }

    pub fn strength(mut self, strength: f32) -> Self {
        self.remap.strength = strength;
        self
    }

    pub fn invert(mut self) -> Self {
        self.remap.invert = !self.remap.invert;
        self
    }

    pub fn inner_offset(mut self, inner_offset: f32) -> Self {
        self.remap.inner_offset = inner_offset;
        self
    }

    pub fn contour(mut self, contour: Contour) -> Self {
        self.remap.contour = contour;
        self
    }

    pub fn mask(mut self, mask: FieldList) -> Self {
        self.mask = Some(Arc::new(mask));
        self
    }

    pub fn color(mut self, rgb: [f32; 3]) -> Self {
        self.color = Tint::Solid(rgb);
        self
    }

    pub fn gradient(mut self, stops: Vec<(f32, [f32; 4])>) -> Self {
        self.color = Tint::Gradient(stops);
        self
    }
}

impl From<Shape> for FieldLayer {
    fn from(shape: Shape) -> Self {
        FieldLayer::shape(shape)
    }
}

/// What a list gives as a field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerOutput {
    Value,
    Color,
    /// The way the value rises fastest, a unit vector (zero where it is
    /// level).
    Direction,
}

/// A list's values on the elements of a context.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Sampled {
    pub value: Vec<f32>,
    pub color: Vec<[f32; 3]>,
}

/// A stack of field layers, the first at the bottom.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FieldList {
    pub layers: Vec<FieldLayer>,
}

impl FieldList {
    pub fn new() -> Self {
        Self::default()
    }

    /// The list with `layer` on top.
    pub fn with(mut self, layer: FieldLayer) -> Self {
        self.layers.push(layer);
        self
    }

    pub fn push(&mut self, layer: FieldLayer) {
        self.layers.push(layer);
    }

    /// The list's value as a field.
    pub fn value(&self) -> Field {
        Field::Layers(Arc::new(self.clone()), LayerOutput::Value)
    }

    /// Its colour.
    pub fn color(&self) -> Field {
        Field::Layers(Arc::new(self.clone()), LayerOutput::Color)
    }

    /// The way its value rises: what a force along the field follows.
    pub fn direction(&self) -> Field {
        Field::Layers(Arc::new(self.clone()), LayerOutput::Direction)
    }

    /// The list on the elements of a context.
    pub fn sample(&self, ctx: &dyn FieldContext) -> Sampled {
        let n = ctx.size();
        let world = ctx.position();
        let mut out = Sampled {
            value: vec![0.0; n],
            color: vec![[0.0; 3]; n],
        };
        for layer in &self.layers {
            if layer.enabled && layer.opacity != 0.0 {
                layer.apply(ctx, &world, &mut out);
            }
        }
        out
    }

    /// Whether anything in the list remembers.
    pub fn is_stateful(&self) -> bool {
        let mut found = Vec::new();
        self.stateful(&mut found);
        !found.is_empty()
    }

    /// Each layer that remembers, with the list that gives what it is to
    /// remember: the layers up to it, and it in full.
    fn stateful(&self, out: &mut Vec<(String, FieldList)>) {
        for (k, layer) in self.layers.iter().enumerate() {
            if let Some(mask) = &layer.mask {
                mask.stateful(out);
            }
            if let Source::Group(inner) = &layer.source {
                inner.stateful(out);
            }
            if let Some(name) = layer.source.state() {
                let mut upto = FieldList {
                    layers: self.layers[..=k].to_vec(),
                };
                let last = &mut upto.layers[k];
                last.opacity = 1.0;
                last.mask = None;
                last.enabled = true;
                out.push((name.to_string(), upto));
            }
        }
    }

    /// A frame on: what each Decay, Delay and Freeze in the list gives now
    /// is written to its `state` attribute on `domain`, to be what it gave
    /// before the next time. All are worked out from the states as they
    /// were, then written together.
    pub fn advance(&self, geometry: &Geometry, domain: Domain) -> Geometry {
        let mut found = Vec::new();
        self.stateful(&mut found);
        let mut g = geometry.clone();
        let next = |k: usize| format!("\u{1}field_state_{k}");
        for (k, (_, list)) in found.iter().enumerate() {
            g = super::nodes::store_named_attribute(&g, domain, &next(k), &list.value());
        }
        for (k, (name, _)) in found.iter().enumerate() {
            g = super::nodes::store_named_attribute(&g, domain, name, &Field::attribute(&next(k)));
            g = super::nodes::remove_named_attribute(&g, &next(k));
        }
        g
    }
}

/// A context with its elements somewhere else.
struct Moved<'a> {
    inner: &'a dyn FieldContext,
    positions: Vec<Vector3>,
}

impl FieldContext for Moved<'_> {
    fn size(&self) -> usize {
        self.inner.size()
    }
    fn position(&self) -> Vec<Vector3> {
        self.positions.clone()
    }
    fn normal(&self) -> Vec<Vector3> {
        self.inner.normal()
    }
    fn attribute(&self, name: &str) -> Option<Column> {
        self.inner.attribute(name)
    }
    fn index(&self) -> Option<Vec<i32>> {
        self.inner.index()
    }
    fn mesh(&self) -> Option<(&Mesh, Domain)> {
        self.inner.mesh()
    }
    fn curves(&self) -> Option<(&Curves, Domain)> {
        self.inner.curves()
    }
    fn instances(&self) -> Option<&Instances> {
        self.inner.instances()
    }
}

/// A context with the value below as an attribute.
struct Below<'a> {
    inner: &'a dyn FieldContext,
    value: Column,
}

impl FieldContext for Below<'_> {
    fn size(&self) -> usize {
        self.inner.size()
    }
    fn position(&self) -> Vec<Vector3> {
        self.inner.position()
    }
    fn normal(&self) -> Vec<Vector3> {
        self.inner.normal()
    }
    fn attribute(&self, name: &str) -> Option<Column> {
        if name == BELOW {
            Some(self.value.clone())
        } else {
            self.inner.attribute(name)
        }
    }
    fn index(&self) -> Option<Vec<i32>> {
        self.inner.index()
    }
    fn mesh(&self) -> Option<(&Mesh, Domain)> {
        self.inner.mesh()
    }
    fn curves(&self) -> Option<(&Curves, Domain)> {
        self.inner.curves()
    }
    fn instances(&self) -> Option<&Instances> {
        self.inner.instances()
    }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn floats(values: Vec<Value>) -> Vec<f32> {
    values.iter().map(Value::as_float).collect()
}

/// An attribute as one float per element, when it is there and fits.
fn state(ctx: &dyn FieldContext, name: &str) -> Option<Vec<f32>> {
    let column = ctx.attribute(name)?;
    (column.len() == ctx.size()).then(|| floats(column.values()))
}

impl FieldLayer {
    fn apply(&self, ctx: &dyn FieldContext, world: &[Vector3], out: &mut Sampled) {
        let n = world.len();
        let weight: Vec<f32> = match &self.mask {
            Some(mask) => mask
                .sample(ctx)
                .value
                .iter()
                .map(|m| self.opacity * m.clamp(0.0, 1.0))
                .collect(),
            None => vec![self.opacity; n],
        };
        if self.source.is_modifier() {
            if let Source::Colorize(stops) = &self.source {
                for i in 0..n {
                    let c = color_ramp(stops, out.value[i]);
                    for k in 0..3 {
                        out.color[i][k] = lerp(out.color[i][k], c[k], weight[i]);
                    }
                }
                return;
            }
            let changed = self.modify(ctx, world, &out.value);
            for i in 0..n {
                out.value[i] = lerp(out.value[i], changed[i], weight[i]);
            }
            return;
        }
        let mut inner_color = None;
        let raw = self.raw(ctx, world, &mut inner_color);
        let tint: Option<Vec<[f32; 3]>> = match &self.color {
            Tint::None => inner_color,
            Tint::Solid(c) => Some(vec![*c; n]),
            Tint::Gradient(_) => None,
            Tint::Field(f) => Some(
                f.evaluate(ctx)
                    .iter()
                    .map(|v| {
                        let c = v.as_color();
                        [c[0], c[1], c[2]]
                    })
                    .collect(),
            ),
        };
        for i in 0..n {
            let v = self.remap.apply(raw[i]);
            let below = out.value[i];
            out.value[i] = lerp(below, self.blend.mix(below, v), weight[i]);
            let c = match (&self.color, &tint) {
                (Tint::Gradient(stops), _) => {
                    let c = color_ramp(stops, v);
                    [c[0], c[1], c[2]]
                }
                (_, Some(t)) => t[i],
                _ => continue,
            };
            let w = weight[i] * v.clamp(0.0, 1.0);
            for k in 0..3 {
                let b = out.color[i][k];
                out.color[i][k] = lerp(b, self.blend.mix(b, c[k]), w);
            }
        }
    }

    /// The layer's own value before remapping, for the layers that make
    /// one. A group hands its colour on through `color`.
    fn raw(
        &self,
        ctx: &dyn FieldContext,
        world: &[Vector3],
        color: &mut Option<Vec<[f32; 3]>>,
    ) -> Vec<f32> {
        let n = world.len();
        let inverse = self.transform.invert();
        let local =
            || -> Vec<Vector3> { world.iter().map(|p| p.apply_matrix4(&inverse)).collect() };
        match &self.source {
            Source::Solid(v) => vec![*v; n],
            Source::Shape(shape) => local().into_iter().map(|p| shape.raw(p)).collect(),
            Source::Random { mode, seed } => match *mode {
                RandomMode::Noise { scale, time } => {
                    // Each seed its own corner of the noise.
                    let shift = Vector3::new(
                        hash01(*seed, 11, 0) * 97.0 + time * 0.61,
                        hash01(*seed, 11, 1) * 97.0 + time,
                        hash01(*seed, 11, 2) * 97.0 + time * 0.37,
                    );
                    local()
                        .into_iter()
                        .map(|p| fbm(p * scale + shift))
                        .collect()
                }
                RandomMode::Element => Field::Id
                    .evaluate(ctx)
                    .iter()
                    .map(|id| hash01(id.as_int() as u32, *seed, 0))
                    .collect(),
            },
            Source::Sound {
                bands,
                low,
                high,
                mode,
            } => {
                if bands.is_empty() {
                    return vec![0.0; n];
                }
                let top = (bands.len() - 1) as f32;
                let (lo, hi) = (
                    low.min(*high).clamp(0.0, 1.0),
                    low.max(*high).clamp(0.0, 1.0),
                );
                let read = &bands[(lo * top).floor() as usize..=(hi * top).ceil() as usize];
                match *mode {
                    SoundMode::Peak => vec![read.iter().copied().fold(0.0, f32::max); n],
                    SoundMode::Average => {
                        vec![read.iter().sum::<f32>() / read.len() as f32; n]
                    }
                    SoundMode::Along { length } => local()
                        .into_iter()
                        .map(|p| {
                            let t = (0.5 + p.x / length.max(1e-9)).clamp(0.0, 1.0);
                            let at = (lo + (hi - lo) * t) * top;
                            let k = (at.floor() as usize).min(bands.len() - 1);
                            let next = (k + 1).min(bands.len() - 1);
                            lerp(bands[k], bands[next], at - k as f32)
                        })
                        .collect(),
                }
            }
            Source::Spline {
                curve,
                mode,
                radius,
            } => spline(curve, *mode, *radius, &local()),
            Source::Object {
                geometry,
                mode,
                radius,
            } => object(ctx, geometry, *mode, *radius, local()),
            Source::Step => (0..n)
                .map(|i| {
                    if n > 1 {
                        i as f32 / (n - 1) as f32
                    } else {
                        0.0
                    }
                })
                .collect(),
            Source::Field(f) => floats(f.evaluate(ctx)),
            Source::Group(list) => {
                let s = list.sample(ctx);
                *color = Some(s.color);
                s.value
            }
            _ => vec![0.0; n],
        }
    }

    /// What a modifier makes of the value below it.
    fn modify(&self, ctx: &dyn FieldContext, world: &[Vector3], below: &[f32]) -> Vec<f32> {
        let each = |f: &dyn Fn(f32) -> f32| below.iter().map(|v| f(*v)).collect::<Vec<f32>>();
        match &self.source {
            Source::Clamp { min, max } => {
                let (lo, hi) = (min.min(*max), min.max(*max));
                each(&|v| v.clamp(lo, hi))
            }
            Source::Invert => each(&|v| 1.0 - v),
            Source::Quantize(steps) => each(&|v| quantize(v, *steps)),
            Source::Curve(points) => each(&|v| float_curve(points, v)),
            Source::RangeMap {
                from_min,
                from_max,
                to_min,
                to_max,
            } => {
                let span = from_max - from_min;
                each(&|v| {
                    if span == 0.0 {
                        *to_min
                    } else {
                        to_min + (to_max - to_min) * (v - from_min) / span
                    }
                })
            }
            Source::Formula(f) => floats(f.evaluate(&Below {
                inner: ctx,
                value: Column::Float(below.to_vec().into()),
            })),
            Source::Decay { fade, dt, state: s } => match state(ctx, s) {
                Some(before) => {
                    let keep = (1.0 - fade.clamp(0.0, 1.0)).powf(dt.max(0.0));
                    (0..below.len())
                        .map(|i| below[i].max(before[i] * keep))
                        .collect()
                }
                None => below.to_vec(),
            },
            Source::Delay {
                amount,
                dt,
                state: s,
            } => match state(ctx, s) {
                Some(before) => {
                    let close = if *amount > 0.0 {
                        1.0 - 0.5f32.powf(dt.max(0.0) / amount)
                    } else {
                        1.0
                    };
                    (0..below.len())
                        .map(|i| lerp(before[i], below[i], close))
                        .collect()
                }
                None => below.to_vec(),
            },
            Source::Freeze {
                mode,
                radius,
                state: s,
            } => match state(ctx, s) {
                Some(held) => spread(&held, world, *mode, *radius),
                None => below.to_vec(),
            },
            _ => below.to_vec(),
        }
    }
}

/// Held values grown, shrunk or blurred over the elements within `radius`
/// of each.
fn spread(held: &[f32], at: &[Vector3], mode: FreezeMode, radius: f32) -> Vec<f32> {
    if mode == FreezeMode::Hold || radius <= 0.0 || radius.is_nan() {
        return held.to_vec();
    }
    let cell = |p: Vector3| {
        (
            (p.x / radius).floor() as i32,
            (p.y / radius).floor() as i32,
            (p.z / radius).floor() as i32,
        )
    };
    let mut cells: HashMap<(i32, i32, i32), Vec<u32>> = HashMap::new();
    for (i, p) in at.iter().enumerate() {
        cells.entry(cell(*p)).or_default().push(i as u32);
    }
    let r2 = radius * radius;
    (0..held.len())
        .map(|i| {
            let (cx, cy, cz) = cell(at[i]);
            let (mut acc, mut count) = (held[i], 1.0f32);
            for dx in -1..=1 {
                for dy in -1..=1 {
                    for dz in -1..=1 {
                        let key = (
                            cx.wrapping_add(dx),
                            cy.wrapping_add(dy),
                            cz.wrapping_add(dz),
                        );
                        let Some(list) = cells.get(&key) else {
                            continue;
                        };
                        for &j in list {
                            let j = j as usize;
                            if j == i || (at[j] - at[i]).length_sq() > r2 {
                                continue;
                            }
                            match mode {
                                FreezeMode::Grow => acc = acc.max(held[j]),
                                FreezeMode::Shrink => acc = acc.min(held[j]),
                                _ => {
                                    acc += held[j];
                                    count += 1.0;
                                }
                            }
                        }
                    }
                }
            }
            if mode == FreezeMode::Blur {
                acc / count
            } else {
                acc
            }
        })
        .collect()
}

/// A spline layer's values at places in its frame.
fn spline(curve: &Geometry, mode: SplineMode, radius: f32, at: &[Vector3]) -> Vec<f32> {
    let poly = super::curve_types::poly(curve);
    let Some(curves) = poly.curves.as_ref() else {
        return vec![0.0; at.len()];
    };
    // Each curve's segments, with how far along its curve each starts and
    // ends (0 → 1).
    let mut segments: Vec<(Vector3, Vector3, f32, f32)> = Vec::new();
    for c in 0..curves.curves_len() {
        let r = curves.points(c);
        let mut pts: Vec<Vector3> = curves.positions[r].to_vec();
        if curves.cyclic.get(c).copied().unwrap_or(false) && pts.len() > 2 {
            pts.push(pts[0]);
        }
        let total: f32 = pts.windows(2).map(|w| w[0].distance_to(w[1])).sum();
        let mut run = 0.0;
        for w in pts.windows(2) {
            let len = w[0].distance_to(w[1]);
            let (t0, t1) = if total > 0.0 {
                (run / total, (run + len) / total)
            } else {
                (0.0, 0.0)
            };
            segments.push((w[0], w[1], t0, t1));
            run += len;
        }
    }
    if segments.is_empty() {
        return vec![0.0; at.len()];
    }
    match mode {
        SplineMode::Near | SplineMode::Along => at
            .iter()
            .map(|p| {
                let (mut best, mut along) = (f32::INFINITY, 0.0);
                for &(a, b, t0, t1) in &segments {
                    let ab = b - a;
                    let k = ((*p - a).dot(ab) / ab.length_sq().max(1e-20)).clamp(0.0, 1.0);
                    let d = (a + ab * k).distance_to(*p);
                    if d < best {
                        best = d;
                        along = lerp(t0, t1, k);
                    }
                }
                match mode {
                    SplineMode::Near => 1.0 - best / radius.max(1e-9),
                    _ if radius <= 0.0 || best <= radius => along,
                    _ => 0.0,
                }
            })
            .collect(),
        SplineMode::Inside | SplineMode::Outside => {
            // The plane the splines lie in, by Newell's sum.
            let mut normal = Vector3::ZERO;
            for &(a, b, ..) in &segments {
                normal = normal
                    + Vector3::new(
                        (a.y - b.y) * (a.z + b.z),
                        (a.z - b.z) * (a.x + b.x),
                        (a.x - b.x) * (a.y + b.y),
                    );
            }
            let normal = if normal.length() > 1e-12 {
                normal.normalize()
            } else {
                Vector3::UP
            };
            let side = if normal.x.abs() < 0.9 {
                Vector3::RIGHT
            } else {
                Vector3::UP
            };
            let u = normal.cross(side).normalize();
            let v = normal.cross(u);
            let flat = |p: Vector3| (p.dot(u), p.dot(v));
            let edges: Vec<((f32, f32), (f32, f32))> =
                segments.iter().map(|s| (flat(s.0), flat(s.1))).collect();
            at.iter()
                .map(|p| {
                    let (x, y) = flat(*p);
                    let mut inside = false;
                    for &((ax, ay), (bx, by)) in &edges {
                        if (ay > y) != (by > y) && x < ax + (y - ay) / (by - ay) * (bx - ax) {
                            inside = !inside;
                        }
                    }
                    (inside == (mode == SplineMode::Inside)) as u8 as f32
                })
                .collect()
        }
    }
}

/// An object layer's values at places in its frame.
fn object(
    ctx: &dyn FieldContext,
    geometry: &Geometry,
    mode: ObjectMode,
    radius: f32,
    at: Vec<Vector3>,
) -> Vec<f32> {
    let n = at.len();
    // Instances count by where they are.
    let mut target = geometry.clone();
    if mode == ObjectMode::Points
        && let Some(instances) = target.instances.take()
    {
        let places: Vec<Vector3> = instances
            .transforms
            .iter()
            .map(|m| Vector3::new(m.elements[12], m.elements[13], m.elements[14]))
            .collect();
        let mut cloud = target.points.take().unwrap_or_default();
        cloud.positions.extend(places);
        cloud.attributes = Default::default();
        target.points = Some(cloud);
    }
    let measure = |to: ProximityTarget, at: Vec<Vector3>| -> Vec<f32> {
        floats(
            Field::proximity(&target, to, Field::Position, ProximityOutput::Distance).evaluate(
                &Moved {
                    inner: ctx,
                    positions: at,
                },
            ),
        )
    };
    let fall = |d: f32| 1.0 - d / radius.max(1e-9);
    match mode {
        ObjectMode::Points => measure(ProximityTarget::Points, at)
            .into_iter()
            .map(fall)
            .collect(),
        ObjectMode::Surface => measure(ProximityTarget::Faces, at)
            .into_iter()
            .map(fall)
            .collect(),
        ObjectMode::Volume => {
            let solid = geometry.realized_mesh().map(|m| m.to_buffer_geometry());
            let Some(surface) = solid.and_then(|s| crate::brush::Surface::new(&s).ok()) else {
                return vec![0.0; n];
            };
            // A direction no face of a made shape is likely to lie along.
            let way = Vector3::new(0.431, 0.827, 0.361).normalize();
            at.iter()
                .map(|p| {
                    let (mut from, mut crossings) = (*p, 0);
                    while let Some(hit) = surface.cast(from, way) {
                        crossings += 1;
                        let step = hit.at.distance_to(from).max(1e-6) * 1e-3 + 1e-6;
                        from = hit.at + way * step;
                        if crossings > 256 {
                            break;
                        }
                    }
                    if crossings % 2 == 1 {
                        1.0
                    } else if radius > 0.0 {
                        fall(surface.nearest(*p).at.distance_to(*p))
                    } else {
                        0.0
                    }
                })
                .collect()
        }
    }
}

/// A list as a field's values.
pub(super) fn evaluate(
    list: &FieldList,
    output: LayerOutput,
    ctx: &dyn FieldContext,
) -> Vec<Value> {
    match output {
        LayerOutput::Value => list
            .sample(ctx)
            .value
            .into_iter()
            .map(Value::Float)
            .collect(),
        LayerOutput::Color => list
            .sample(ctx)
            .color
            .into_iter()
            .map(|c| Value::Color([c[0], c[1], c[2], 1.0]))
            .collect(),
        LayerOutput::Direction => {
            let at = ctx.position();
            let reach = at.iter().fold(1.0f32, |m, p| m.max(p.length()));
            let h = reach * 1e-3;
            let moved = |d: Vector3| {
                list.sample(&Moved {
                    inner: ctx,
                    positions: at.iter().map(|p| *p + d).collect(),
                })
                .value
            };
            let axes = [Vector3::RIGHT, Vector3::UP, Vector3::new(0.0, 0.0, 1.0)];
            let sides: Vec<(Vec<f32>, Vec<f32>)> = axes
                .iter()
                .map(|a| (moved(*a * h), moved(*a * -h)))
                .collect();
            (0..at.len())
                .map(|i| {
                    let g = Vector3::new(
                        sides[0].0[i] - sides[0].1[i],
                        sides[1].0[i] - sides[1].1[i],
                        sides[2].0[i] - sides[2].1[i],
                    );
                    Value::Vector(if g.length() > 1e-9 {
                        g.normalize()
                    } else {
                        Vector3::ZERO
                    })
                })
                .collect()
        }
    }
}
