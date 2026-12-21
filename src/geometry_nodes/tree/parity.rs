//! Nodes of Blender's catalogue built in [`super::super::topology`],
//! [`super::super::functions`] and [`super::super::elements`], by their
//! Blender names. Map Range, Compare, Mix, Boolean Math and Voronoi
//! Texture are answered here in full (their earlier forms are the default
//! settings of these); Noise Texture only when a setting the plain one
//! lacks is given.

use std::sync::Arc;

use super::super::elements::{self, InterpolateCurves, NormalMode};
use super::super::field::Field;
use super::super::functions::{
    Blend, BoolOp, ColorModel, CompareOp, CompareType, Function, MapInterp, Metric, NoiseType,
    Rounding, TexOut, VectorMode, VoronoiFeature,
};
use super::super::geometry::Domain;
use super::super::topology::Topology;
use super::{field, geo, Inputs, Outputs, Resolved, Socket};

fn a(f: Field) -> Arc<Field> {
    Arc::new(f)
}

fn out(name: &str, f: Field) -> (String, Socket) {
    (name.to_string(), Socket::Field(f))
}

/// The node, if it is one of these; `None` hands it to the main table.
pub(super) fn evaluate(kind: &str, i: &Inputs) -> Option<Result<Outputs, String>> {
    let fv = |n: &str, d: f32| a(i.field(n, Field::from(d)));
    let fi = |n: &str, d: i32| a(i.field(n, Field::from(d)));
    let fb = |n: &str, d: bool| a(i.field(n, Field::from(d)));
    let index = |n: &str| a(i.field(n, Field::Index));
    let topo = |t: Topology| Field::topology(t);
    let func = |f: Function| Field::function(f);
    let sel = || i.field("Selection", Field::from(true));
    Some(Ok(match kind {
        // Mesh topology.
        "CornersOfFace" => {
            let (f, w, k) = (index("Face Index"), fv("Weights", 0.0), fi("Sort Index", 0));
            vec![
                out(
                    "Corner Index",
                    topo(Topology::CornersOfFace {
                        face: f.clone(),
                        weights: w.clone(),
                        sort_index: k.clone(),
                        total: false,
                    }),
                ),
                out(
                    "Total",
                    topo(Topology::CornersOfFace {
                        face: f,
                        weights: w,
                        sort_index: k,
                        total: true,
                    }),
                ),
            ]
        }
        "CornersOfVertex" => {
            let (v, w, k) = (
                index("Vertex Index"),
                fv("Weights", 0.0),
                fi("Sort Index", 0),
            );
            vec![
                out(
                    "Corner Index",
                    topo(Topology::CornersOfVertex {
                        vertex: v.clone(),
                        weights: w.clone(),
                        sort_index: k.clone(),
                        total: false,
                    }),
                ),
                out(
                    "Total",
                    topo(Topology::CornersOfVertex {
                        vertex: v,
                        weights: w,
                        sort_index: k,
                        total: true,
                    }),
                ),
            ]
        }
        "EdgesOfVertex" => {
            let (v, w, k) = (
                index("Vertex Index"),
                fv("Weights", 0.0),
                fi("Sort Index", 0),
            );
            vec![
                out(
                    "Edge Index",
                    topo(Topology::EdgesOfVertex {
                        vertex: v.clone(),
                        weights: w.clone(),
                        sort_index: k.clone(),
                        total: false,
                    }),
                ),
                out(
                    "Total",
                    topo(Topology::EdgesOfVertex {
                        vertex: v,
                        weights: w,
                        sort_index: k,
                        total: true,
                    }),
                ),
            ]
        }
        "EdgesOfCorner" => {
            let c = index("Corner Index");
            vec![
                out(
                    "Next Edge Index",
                    topo(Topology::EdgesOfCorner {
                        corner: c.clone(),
                        previous: false,
                    }),
                ),
                out(
                    "Previous Edge Index",
                    topo(Topology::EdgesOfCorner {
                        corner: c,
                        previous: true,
                    }),
                ),
            ]
        }
        "FaceOfCorner" => {
            let c = index("Corner Index");
            vec![
                out(
                    "Face Index",
                    topo(Topology::FaceOfCorner {
                        corner: c.clone(),
                        index_in_face: false,
                    }),
                ),
                out(
                    "Index in Face",
                    topo(Topology::FaceOfCorner {
                        corner: c,
                        index_in_face: true,
                    }),
                ),
            ]
        }
        "VertexOfCorner" => field(
            "Vertex Index",
            topo(Topology::VertexOfCorner {
                corner: index("Corner Index"),
            }),
        ),
        "OffsetCornerInFace" => field(
            "Corner Index",
            topo(Topology::OffsetCornerInFace {
                corner: index("Corner Index"),
                offset: fi("Offset", 0),
            }),
        ),
        "EdgeVertices" => vec![
            out(
                "Vertex Index 1",
                topo(Topology::EdgeVertices {
                    second: false,
                    position: false,
                }),
            ),
            out(
                "Vertex Index 2",
                topo(Topology::EdgeVertices {
                    second: true,
                    position: false,
                }),
            ),
            out(
                "Position 1",
                topo(Topology::EdgeVertices {
                    second: false,
                    position: true,
                }),
            ),
            out(
                "Position 2",
                topo(Topology::EdgeVertices {
                    second: true,
                    position: true,
                }),
            ),
        ],
        // Curve topology.
        "PointsOfCurve" => {
            let (c, w, k) = (
                index("Curve Index"),
                fv("Weights", 0.0),
                fi("Sort Index", 0),
            );
            vec![
                out(
                    "Point Index",
                    topo(Topology::PointsOfCurve {
                        curve: c.clone(),
                        weights: w.clone(),
                        sort_index: k.clone(),
                        total: false,
                    }),
                ),
                out(
                    "Total",
                    topo(Topology::PointsOfCurve {
                        curve: c,
                        weights: w,
                        sort_index: k,
                        total: true,
                    }),
                ),
            ]
        }
        "CurveOfPoint" => {
            let p = index("Point Index");
            vec![
                out(
                    "Curve Index",
                    topo(Topology::CurveOfPoint {
                        point: p.clone(),
                        index_in_curve: false,
                    }),
                ),
                out(
                    "Index in Curve",
                    topo(Topology::CurveOfPoint {
                        point: p,
                        index_in_curve: true,
                    }),
                ),
            ]
        }
        "OffsetPointInCurve" => {
            let (p, o) = (index("Point Index"), fi("Offset", 0));
            vec![
                out(
                    "Is Valid Offset",
                    topo(Topology::OffsetPointInCurve {
                        point: p.clone(),
                        offset: o.clone(),
                        valid: true,
                    }),
                ),
                out(
                    "Point Index",
                    topo(Topology::OffsetPointInCurve {
                        point: p,
                        offset: o,
                        valid: false,
                    }),
                ),
            ]
        }
        "EndpointSelection" => field(
            "Selection",
            topo(Topology::EndpointSelection {
                start: fi("Start Size", 1),
                end: fi("End Size", 1),
            }),
        ),
        // Graph.
        "ShortestEdgePaths" => {
            let (e, c) = (fb("End Vertex", false), fv("Edge Cost", 1.0));
            vec![
                out(
                    "Next Vertex Index",
                    topo(Topology::ShortestEdgePaths {
                        end: e.clone(),
                        cost: c.clone(),
                        total_cost: false,
                    }),
                ),
                out(
                    "Total Cost",
                    topo(Topology::ShortestEdgePaths {
                        end: e,
                        cost: c,
                        total_cost: true,
                    }),
                ),
            ]
        }
        "EdgePathsToSelection" => field(
            "Selection",
            topo(Topology::EdgePathsToSelection {
                start: fb("Start Vertices", true),
                next: fi("Next Vertex Index", -1),
            }),
        ),
        "EdgePathsToCurves" => geo(
            "Curves",
            elements::edge_paths_to_curves(
                &i.geometry("Mesh"),
                &i.field("Start Vertices", Field::from(true)),
                &i.field("Next Vertex Index", Field::from(-1)),
            ),
        ),
        "EdgesToFaceGroups" => field(
            "Face Group ID",
            topo(Topology::EdgesToFaceGroups {
                boundary: fb("Boundary Edges", false),
            }),
        ),
        "FaceGroupBoundaries" => field(
            "Boundary Edges",
            topo(Topology::FaceGroupBoundaries {
                group: fi("Face Group ID", 0),
            }),
        ),
        "IndexOfNearest" => {
            let (p, g) = (a(i.field("Position", Field::Position)), fi("Group ID", 0));
            vec![
                out(
                    "Index",
                    topo(Topology::IndexOfNearest {
                        position: p.clone(),
                        group: g.clone(),
                        has_neighbor: false,
                    }),
                ),
                out(
                    "Has Neighbor",
                    topo(Topology::IndexOfNearest {
                        position: p,
                        group: g,
                        has_neighbor: true,
                    }),
                ),
            ]
        }
        "SampleUVSurface" | "SampleUvSurface" => {
            let g = Arc::new(i.geometry("Mesh"));
            let (v, uv, at) = (
                fv("Value", 0.0),
                a(i.field("Source UV Map", Field::attribute("uv"))),
                a(i.field("Sample UV", Field::Position)),
            );
            vec![
                out(
                    "Value",
                    topo(Topology::SampleUvSurface {
                        geometry: g.clone(),
                        value: v.clone(),
                        uv_map: uv.clone(),
                        sample_uv: at.clone(),
                        is_valid: false,
                    }),
                ),
                out(
                    "Is Valid",
                    topo(Topology::SampleUvSurface {
                        geometry: g,
                        value: v,
                        uv_map: uv,
                        sample_uv: at,
                        is_valid: true,
                    }),
                ),
            ]
        }
        // Textures.
        "NoiseTexture" => {
            let extended = [
                "Detail",
                "Roughness",
                "Lacunarity",
                "Distortion",
                "Offset",
                "Gain",
                "Noise Type",
            ]
            .iter()
            .any(|n| i.0.contains_key(*n))
                || (i.has("Scale") && i.value("Scale").is_none());
            let kind = match i.name("Noise Type", "fBM").as_str() {
                "Multifractal" => NoiseType::Multifractal,
                "Hetero Terrain" => NoiseType::HeteroTerrain,
                "Hybrid Multifractal" => NoiseType::HybridMultifractal,
                "Ridged Multifractal" => NoiseType::RidgedMultifractal,
                _ => NoiseType::Fbm,
            };
            let n = |output| {
                func(Function::Noise {
                    kind,
                    vector: a(i.field("Vector", Field::Position)),
                    scale: fv("Scale", 5.0),
                    detail: if extended {
                        fv("Detail", 2.0)
                    } else {
                        Arc::new(Field::from(0.0))
                    },
                    roughness: fv("Roughness", 0.5),
                    lacunarity: fv("Lacunarity", 2.0),
                    offset: fv("Offset", 0.0),
                    gain: fv("Gain", 1.0),
                    distortion: fv("Distortion", 0.0),
                    output,
                })
            };
            // Without the new settings Fac is the old single-octave noise,
            // unchanged; Color is one octave of the same lattice.
            let fac = if extended {
                n(TexOut::Value)
            } else {
                Field::noise(i.field("Vector", Field::Position), i.float("Scale", 5.0))
            };
            vec![out("Fac", fac), out("Color", n(TexOut::Color))]
        }
        "WhiteNoiseTexture" | "WhiteNoise" => {
            let v = a(i.field("Vector", Field::Position));
            vec![
                out(
                    "Value",
                    func(Function::WhiteNoise {
                        vector: v.clone(),
                        output: TexOut::Value,
                    }),
                ),
                out(
                    "Color",
                    func(Function::WhiteNoise {
                        vector: v,
                        output: TexOut::Color,
                    }),
                ),
            ]
        }
        "VoronoiTexture" => {
            let feature = match i.name("Feature", "F1").as_str() {
                "F1" => VoronoiFeature::F1,
                "F2" => VoronoiFeature::F2,
                "Smooth F1" => VoronoiFeature::SmoothF1,
                "Distance to Edge" => VoronoiFeature::DistanceToEdge,
                "N-Sphere Radius" => VoronoiFeature::NSphereRadius,
                other => return Some(Err(format!("no Voronoi feature {other:?}"))),
            };
            let metric = match i.name("Distance", "Euclidean").as_str() {
                "Euclidean" => Metric::Euclidean,
                "Manhattan" => Metric::Manhattan,
                "Chebychev" | "Chebyshev" => Metric::Chebyshev,
                "Minkowski" => Metric::Minkowski,
                other => return Some(Err(format!("no Voronoi distance {other:?}"))),
            };
            let v = |output| {
                func(Function::Voronoi {
                    feature,
                    metric,
                    vector: a(i.field("Vector", Field::Position)),
                    scale: fv("Scale", 5.0),
                    detail: fv("Detail", 0.0),
                    roughness: fv("Roughness", 0.5),
                    lacunarity: fv("Lacunarity", 2.0),
                    smoothness: fv("Smoothness", 1.0),
                    exponent: fv("Exponent", 0.5),
                    randomness: fv("Randomness", 1.0),
                    output,
                })
            };
            vec![
                out("Distance", v(TexOut::Value)),
                out("Color", v(TexOut::Color)),
                out("Position", v(TexOut::Position)),
                out("Radius", v(TexOut::Radius)),
            ]
        }
        // Utilities.
        "MapRange" => {
            let interp = match i.name("Interpolation Type", "Linear").as_str() {
                "Linear" => MapInterp::Linear,
                "Stepped Linear" | "Stepped" => MapInterp::Stepped,
                "Smooth Step" => MapInterp::SmoothStep,
                "Smoother Step" => MapInterp::SmootherStep,
                other => return Some(Err(format!("no Map Range interpolation {other:?}"))),
            };
            let value = if i.has("Vector") {
                a(i.field("Vector", Field::from(1.0)))
            } else {
                fv("Value", 1.0)
            };
            let f = func(Function::MapRange {
                interp,
                clamp: i.bool("Clamp", true),
                value,
                from_min: fv("From Min", 0.0),
                from_max: fv("From Max", 1.0),
                to_min: fv("To Min", 0.0),
                to_max: fv("To Max", 1.0),
                steps: fv("Steps", 4.0),
            });
            vec![out("Result", f.clone()), out("Vector", f)]
        }
        "Compare" => {
            let op = match i.name("Operation", "Greater Than").as_str() {
                "Less Than" => CompareOp::Less,
                "Less Than or Equal" => CompareOp::LessEqual,
                "Greater Than" => CompareOp::Greater,
                "Greater Than or Equal" => CompareOp::GreaterEqual,
                "Equal" => CompareOp::Equal,
                "Not Equal" => CompareOp::NotEqual,
                "Brighter" => CompareOp::Brighter,
                "Darker" => CompareOp::Darker,
                other => return Some(Err(format!("no comparison {other:?}"))),
            };
            let ty = match i.name("Data Type", "Float").as_str() {
                "Float" => CompareType::Float,
                "Integer" | "Int" => CompareType::Int,
                "Color" | "RGBA" => CompareType::Color,
                "Vector" => CompareType::Vector(match i.name("Mode", "Element-Wise").as_str() {
                    "Element-Wise" | "Element-wise" => VectorMode::ElementWise,
                    "Length" => VectorMode::Length,
                    "Average" => VectorMode::Average,
                    "Dot Product" => VectorMode::DotProduct,
                    "Direction" => VectorMode::Direction,
                    other => return Some(Err(format!("no Compare mode {other:?}"))),
                }),
                other => return Some(Err(format!("no Compare data type {other:?}"))),
            };
            field(
                "Result",
                func(Function::Compare {
                    ty,
                    op,
                    a: fv("A", 0.0),
                    b: fv("B", 0.0),
                    c: fv("C", 0.0),
                    angle: fv("Angle", 0.0),
                    epsilon: fv("Epsilon", 0.001),
                }),
            )
        }
        "Mix" => {
            let color = matches!(i.name("Data Type", "Float").as_str(), "Color" | "RGBA");
            let blend = match i.name("Blend Type", "Mix").as_str() {
                "Mix" => Blend::Mix,
                "Darken" => Blend::Darken,
                "Multiply" => Blend::Multiply,
                "Color Burn" | "Burn" => Blend::Burn,
                "Lighten" => Blend::Lighten,
                "Screen" => Blend::Screen,
                "Color Dodge" | "Dodge" => Blend::Dodge,
                "Add" => Blend::Add,
                "Overlay" => Blend::Overlay,
                "Soft Light" => Blend::SoftLight,
                "Linear Light" => Blend::LinearLight,
                "Difference" => Blend::Difference,
                "Exclusion" => Blend::Exclusion,
                "Subtract" => Blend::Subtract,
                "Divide" => Blend::Divide,
                "Hue" => Blend::Hue,
                "Saturation" => Blend::Saturation,
                "Color" => Blend::Color,
                "Value" => Blend::Value,
                other => return Some(Err(format!("no blend type {other:?}"))),
            };
            let factor = if i.name("Factor Mode", "Uniform") == "Non-Uniform" {
                a(i.field("Factor", Field::vector(0.5, 0.5, 0.5)))
            } else {
                fv("Factor", 0.5)
            };
            field(
                "Result",
                func(Function::Mix {
                    blend,
                    color,
                    clamp_factor: i.bool("Clamp Factor", true),
                    clamp_result: i.bool("Clamp Result", false),
                    factor,
                    a: fv("A", 0.0),
                    b: fv("B", 0.0),
                }),
            )
        }
        "CombineColor" => {
            let model = color_model(&i.name("Mode", "RGB"));
            let names = channel_names(model);
            let ch = |k: usize| fv(names[k], 0.0);
            field(
                "Color",
                func(Function::CombineColor {
                    model,
                    a: ch(0),
                    b: ch(1),
                    c: ch(2),
                }),
            )
        }
        "SeparateColor" => {
            let model = color_model(&i.name("Mode", "RGB"));
            let names = channel_names(model);
            let c = a(i.field("Color", Field::vector(1.0, 1.0, 1.0)));
            (0..4u8)
                .map(|k| {
                    let name = if k < 3 { names[k as usize] } else { "Alpha" };
                    out(
                        name,
                        func(Function::SeparateColor {
                            model,
                            color: c.clone(),
                            channel: k,
                        }),
                    )
                })
                .collect()
        }
        "FloatToInteger" => {
            let rounding = match i.name("Rounding Mode", "Round").as_str() {
                "Round" => Rounding::Round,
                "Floor" => Rounding::Floor,
                "Ceiling" | "Ceil" => Rounding::Ceiling,
                "Truncate" => Rounding::Truncate,
                other => return Some(Err(format!("no rounding mode {other:?}"))),
            };
            field(
                "Integer",
                func(Function::FloatToInt {
                    rounding,
                    value: fv("Float", 0.0),
                }),
            )
        }
        "BooleanMath" => {
            let op = match i.name("Operation", "And").as_str() {
                "And" => BoolOp::And,
                "Or" => BoolOp::Or,
                "Not" => BoolOp::Not,
                "Not And" | "Nand" => BoolOp::Nand,
                "Not Or" | "Nor" => BoolOp::Nor,
                "Equal" | "Xnor" => BoolOp::Xnor,
                "Not Equal" | "Xor" => BoolOp::Xor,
                "Imply" => BoolOp::Imply,
                "Subtract" | "Nimply" => BoolOp::Nimply,
                other => return Some(Err(format!("no boolean operation {other:?}"))),
            };
            field(
                "Boolean",
                func(Function::Bool {
                    op,
                    a: fb("A", false),
                    b: fb("B", false),
                }),
            )
        }
        "IndexSwitch" => return Some(index_switch(i)),
        "MenuSwitch" => {
            let menu = i.name("Menu", "");
            return Some(match i.0.get(&menu) {
                Some(Resolved::Socket(s)) => Ok(vec![("Output".to_string(), s.clone())]),
                Some(Resolved::Many(list)) if !list.is_empty() => Ok(vec![(
                    "Output".to_string(),
                    Socket::Geometry(Box::new(i.geometry(&menu))),
                )]),
                _ => Err(format!("the menu has no item {menu:?}")),
            });
        }
        // Geometry.
        "SortElements" => geo(
            "Geometry",
            elements::sort_elements(
                &i.geometry("Geometry"),
                i.domain(Domain::Point),
                &sel(),
                &i.field("Group ID", Field::from(0)),
                &i.field("Sort Key", Field::from(0.0)),
            ),
        ),
        "SetID" | "SetId" => geo(
            "Geometry",
            elements::set_id(
                &i.geometry("Geometry"),
                &sel(),
                &i.field("ID", Field::Index),
            ),
        ),
        "InterpolateCurves" => {
            let settings = InterpolateCurves {
                guide_up: i
                    .has("Guide Up")
                    .then(|| i.field("Guide Up", Field::Normal)),
                guide_group: i.field("Guide Group ID", Field::from(0)),
                point_up: i
                    .has("Point Up")
                    .then(|| i.field("Point Up", Field::Normal)),
                point_group: i.field("Point Group ID", Field::from(0)),
                max_neighbors: i.int("Max Neighbors", 4).clamp(1, 64) as usize,
            };
            let g = elements::interpolate_curves(
                &i.geometry("Guide Curves"),
                &i.geometry("Points"),
                &settings,
            );
            vec![
                ("Curves".to_string(), Socket::Geometry(Box::new(g))),
                out("Closest Index", Field::attribute(".closest_index")),
                out("Closest Weight", Field::attribute(".closest_weight")),
            ]
        }
        "SetCurveNormal" => {
            let mode = match i.name("Mode", "Minimum Twist").as_str() {
                "Minimum Twist" => NormalMode::MinimumTwist,
                "Z Up" | "Y Up" | "Up" => NormalMode::Up,
                "Free" => NormalMode::Free,
                other => return Some(Err(format!("no normal mode {other:?}"))),
            };
            geo(
                "Curve",
                elements::set_curve_normal(
                    &i.geometry("Curve"),
                    &sel(),
                    mode,
                    &i.field("Normal", Field::vector(0.0, 1.0, 0.0)),
                ),
            )
        }
        _ => return None,
    }))
}

fn color_model(name: &str) -> ColorModel {
    match name {
        "HSV" => ColorModel::Hsv,
        "HSL" => ColorModel::Hsl,
        _ => ColorModel::Rgb,
    }
}

fn channel_names(model: ColorModel) -> [&'static str; 3] {
    match model {
        ColorModel::Rgb => ["Red", "Green", "Blue"],
        ColorModel::Hsv => ["Hue", "Saturation", "Value"],
        ColorModel::Hsl => ["Hue", "Saturation", "Lightness"],
    }
}

/// Index Switch: items are the inputs named `0`, `1`, … (or `Item 0`, …).
/// Fields switch per element; geometry needs a constant index.
fn index_switch(i: &Inputs) -> Result<Outputs, String> {
    let mut items: Vec<(usize, &Resolved)> =
        i.0.iter()
            .filter_map(|(name, r)| {
                name.strip_prefix("Item ")
                    .unwrap_or(name)
                    .parse::<usize>()
                    .ok()
                    .map(|k| (k, r))
            })
            .collect();
    items.sort_by_key(|(k, _)| *k);
    let geometry = items
        .iter()
        .any(|(_, r)| matches!(r, Resolved::Socket(Socket::Geometry(_)) | Resolved::Many(_)));
    if geometry {
        let k = i.int("Index", 0);
        let pick = items.iter().find(|(n, _)| *n as i32 == k).map(|(n, _)| *n);
        let name = |n: usize| {
            if i.0.contains_key(&n.to_string()) {
                n.to_string()
            } else {
                format!("Item {n}")
            }
        };
        let g = pick.map(|n| i.geometry(&name(n))).unwrap_or_default();
        return Ok(vec![("Output".to_string(), Socket::Geometry(Box::new(g)))]);
    }
    let len = items.last().map(|(k, _)| k + 1).unwrap_or(0);
    // Unset items share one zero.
    let zero = Arc::new(Field::from(0.0));
    let mut fields = vec![zero; len];
    for (k, r) in items {
        if let Resolved::Socket(Socket::Field(f)) = r {
            fields[k] = Arc::new(f.clone());
        }
    }
    Ok(field(
        "Output",
        Field::function(Function::IndexSwitch {
            index: Arc::new(i.field("Index", Field::from(0))),
            items: fields,
        }),
    ))
}
