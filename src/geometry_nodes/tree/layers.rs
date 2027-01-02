//! Field layers as nodes (see [`super::super::field_layers`]): each node is
//! one layer, laid on the list that comes in by `Below`, and gives the
//! list so far as `Value`, `Color` and `Direction`. A `Below` that is not
//! a list — a number, any other field — becomes its bottom layer.

use std::sync::Arc;

use super::super::field::Field;
use super::super::field_layers::{
    Contour, FieldLayer, FieldList, FreezeMode, LayerBlend, LayerOutput, ObjectMode, Shape,
    SoundMode, SplineMode, Tint,
};
use super::super::geometry::{Column, Domain};
use super::{geo, Inputs, Outputs, Socket};
use crate::math::{Euler, Matrix4, Quaternion, Vector3};

/// A field input as a list: the list it came from, or itself as one layer.
fn list_of(f: Field) -> FieldList {
    match f {
        Field::Layers(list, _) => (*list).clone(),
        other => FieldList::new().with(FieldLayer::field(other)),
    }
}

fn stops(rows: &[Vec<f32>]) -> Vec<(f32, [f32; 4])> {
    rows.iter()
        .filter(|r| r.len() >= 4)
        .map(|r| (r[0], [r[1], r[2], r[3], r.get(4).copied().unwrap_or(1.0)]))
        .collect()
}

fn points(rows: &[Vec<f32>]) -> Vec<(f32, f32)> {
    rows.iter()
        .filter(|r| r.len() >= 2)
        .map(|r| (r[0], r[1]))
        .collect()
}

/// The inputs every layer has — frame, remapping, blend, opacity, mask and
/// colour — read onto `layer`, and the layer laid on `Below`.
fn stack(i: &Inputs, mut layer: FieldLayer) -> Result<Outputs, String> {
    let turn = i.vector("Rotation", Vector3::ZERO);
    layer.transform = Matrix4::compose(
        i.vector("Position", Vector3::ZERO),
        Quaternion::from_euler(Euler::new(turn.x, turn.y, turn.z)),
        i.vector("Scale", Vector3::ONE),
    );
    let r = &mut layer.remap;
    r.strength = i.float("Strength", 1.0);
    r.invert = i.bool("Invert", false);
    r.inner_offset = i.float("Inner Offset", 0.0).clamp(0.0, 1.0);
    r.min = i.float("Min", 0.0);
    r.max = i.float("Max", 1.0);
    r.clamp = i.bool("Clamp", true);
    r.contour = match i.name("Contour", "None").as_str() {
        "None" => Contour::None,
        "Quadratic" => Contour::Quadratic,
        "Step" => Contour::Step(i.float("Step", 0.5)),
        "Quantize" => Contour::Quantize(i.int("Steps", 4).max(0) as u32),
        "Curve" => Contour::Curve(match i.list("Curve") {
            Some(rows) => points(rows),
            None => vec![(0.0, 0.0), (1.0, 1.0)],
        }),
        other => return Err(format!("no such contour {other:?}")),
    };
    let blend = i.name("Blend", "Normal");
    layer.blend = LayerBlend::from_name(&blend).ok_or(format!("no such blend {blend:?}"))?;
    layer.opacity = i.float("Opacity", 1.0);
    if i.has("Mask") {
        layer.mask = Some(Arc::new(list_of(i.field("Mask", Field::from(1.0)))));
    }
    if let Some(rows) = i.list("Gradient") {
        layer.color = Tint::Gradient(stops(rows));
    } else if i.has("Color") {
        layer.color = match i.value("Color") {
            Some(c) => {
                let c = c.as_vector();
                Tint::Solid([c.x, c.y, c.z])
            }
            None => Tint::Field(i.field("Color", Field::from(1.0))),
        };
    }
    let mut list = if i.has("Below") {
        list_of(i.field("Below", Field::from(0.0)))
    } else {
        FieldList::new()
    };
    list.push(layer);
    let list = Arc::new(list);
    let out = |name: &str, o: LayerOutput| {
        (
            name.to_string(),
            Socket::Field(Field::Layers(list.clone(), o)),
        )
    };
    Ok(vec![
        out("Value", LayerOutput::Value),
        out("Color", LayerOutput::Color),
        out("Direction", LayerOutput::Direction),
    ])
}

/// The node, if it is one of these; `None` hands it to the main table.
pub(super) fn evaluate(kind: &str, i: &Inputs) -> Option<Result<Outputs, String>> {
    let state = |default: &str| i.name("State", default);
    let dt = || i.float("Delta Time", 1.0 / 24.0);
    let layer = match kind {
        "ShapeField" => {
            let name = i.name("Shape", "Sphere");
            let (radius, height) = (i.float("Radius", 1.0), i.float("Height", 2.0));
            match name.as_str() {
                "Sphere" | "Spherical" => Shape::Sphere { radius },
                "Linear" => Shape::Linear {
                    length: i.float("Length", 1.0),
                },
                "Box" => Shape::Box {
                    size: i.vector("Size", Vector3::ONE * 2.0),
                },
                "Cylinder" => Shape::Cylinder { radius, height },
                "Cone" => Shape::Cone { radius, height },
                "Torus" => Shape::Torus {
                    radius,
                    tube: i.float("Tube", 0.25),
                },
                "Capsule" => Shape::Capsule { radius, height },
                other => return Some(Err(format!("no such field shape {other:?}"))),
            }
            .into()
        }
        "PinwheelField" => Shape::Pinwheel {
            start: i.float("Start Angle", 0.0),
            end: i.float("End Angle", std::f32::consts::PI),
            start_transition: i.float("Start Transition", 0.0).max(0.0),
            end_transition: i.float("End Transition", 0.0).max(0.0),
            iterations: i.int("Iterations", 1).clamp(1, 4096) as u32,
            offset: i.float("Offset", 0.0),
        }
        .into(),
        "SolidField" => FieldLayer::solid(i.float("Value", 1.0)),
        "FieldLayer" => FieldLayer::field(i.field("Value", Field::from(1.0))),
        "VertexMapField" => {
            let name = i.name("Name", "weight");
            if i.has("Geometry") {
                FieldLayer::vertex_map_of(&i.geometry("Geometry"), i.domain(Domain::Point), &name)
            } else {
                FieldLayer::vertex_map(&name)
            }
        }
        "VolumeField" => FieldLayer::volume(&i.geometry("Volume")),
        "RandomField" => {
            let seed = i.int("Seed", 0) as u32;
            match i.name("Mode", "Noise").as_str() {
                "Noise" => {
                    FieldLayer::noise(i.float("Noise Scale", 1.0), seed, i.float("Time", 0.0))
                }
                "Element" | "Random" => FieldLayer::random(seed),
                other => return Some(Err(format!("no such random mode {other:?}"))),
            }
        }
        "SoundField" => {
            // The bands: the points' `level`, or their heights.
            let spectrum = i.geometry("Spectrum");
            let bands: Vec<f32> = match spectrum.points.as_ref() {
                Some(p) => match p.attributes.get("level") {
                    Some(Column::Float(l)) => l.to_vec(),
                    _ => p.positions.iter().map(|p| p.y).collect(),
                },
                None => Vec::new(),
            };
            let mode = match i.name("Mode", "Peak").as_str() {
                "Peak" => SoundMode::Peak,
                "Average" => SoundMode::Average,
                "Along" => SoundMode::Along {
                    length: i.float("Length", 1.0),
                },
                other => return Some(Err(format!("no such sound mode {other:?}"))),
            };
            FieldLayer::sound(&bands, i.float("Low", 0.0), i.float("High", 1.0), mode)
        }
        "SplineField" => {
            let mode = i.name("Mode", "Near");
            let Some(mode) = SplineMode::from_name(&mode) else {
                return Some(Err(format!("no such spline mode {mode:?}")));
            };
            FieldLayer::spline(&i.geometry("Curve"), mode, i.float("Radius", 1.0))
        }
        "ObjectField" | "PointObjectField" => {
            let mode = i.name("Mode", "Points");
            let Some(mode) = ObjectMode::from_name(&mode) else {
                return Some(Err(format!("no such object mode {mode:?}")));
            };
            FieldLayer::object(&i.geometry("Geometry"), mode, i.float("Radius", 1.0))
        }
        "StepField" => FieldLayer::step(),
        "TimeField" => FieldLayer::time(
            i.float("Time", 0.0),
            i.float("Period", 1.0),
            i.name("Mode", "Loop") == "Ping Pong",
        ),
        // Modifiers.
        "ClampField" => FieldLayer::clamp(i.float("Min", 0.0), i.float("Max", 1.0)),
        "InvertField" => FieldLayer::inverted(),
        "QuantizeField" => FieldLayer::quantize(i.int("Steps", 4).max(0) as u32),
        "CurveField" => FieldLayer::curve(match i.list("Points") {
            Some(rows) => points(rows),
            None => vec![(0.0, 0.0), (1.0, 1.0)],
        }),
        "RangeMapField" => FieldLayer::range_map(
            i.float("From Min", 0.0),
            i.float("From Max", 1.0),
            i.float("To Min", 0.0),
            i.float("To Max", 1.0),
        ),
        "FormulaField" => match FieldLayer::formula(&i.name("Formula", "value")) {
            Ok(l) => l,
            Err(e) => return Some(Err(e)),
        },
        "ColorizeField" => FieldLayer::colorize(match i.list("Stops") {
            Some(rows) => stops(rows),
            None => vec![(0.0, [0.0, 0.0, 0.0, 1.0]), (1.0, [1.0, 1.0, 1.0, 1.0])],
        }),
        "DecayField" => FieldLayer::decay(i.float("Fade", 0.5), dt(), &state("field_decay")),
        "DelayField" => FieldLayer::delay(i.float("Amount", 0.25), dt(), &state("field_delay")),
        "FreezeField" => {
            let mode = i.name("Mode", "Hold");
            let Some(mode) = FreezeMode::from_name(&mode) else {
                return Some(Err(format!("no such freeze mode {mode:?}")));
            };
            FieldLayer::freeze(mode, i.float("Radius", 0.0), &state("field_freeze"))
        }
        "AdvanceFields" => {
            let list = list_of(i.field("Value", Field::from(0.0)));
            return Some(Ok(geo(
                "Geometry",
                list.advance(&i.geometry("Geometry"), i.domain(Domain::Point)),
            )));
        }
        _ => return None,
    };
    // A modifier's layer has no remapping, so `stack` reading Min and Max
    // again for one does nothing.
    Some(stack(i, layer))
}
