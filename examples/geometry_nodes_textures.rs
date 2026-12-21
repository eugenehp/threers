//! Still more geometry nodes: textures and ramps, curve tilt and fillets,
//! dual meshes, material indices, and the For Each and Simulation zones —
//! one object each, on a floor in two rows:
//!
//! 1. a rock — an icosphere pushed out by Voronoi distance, coloured
//!    through a Color Ramp;
//! 2. a vase — a line's radius shaped by a Float Curve of its Spline
//!    Parameter, swept, banded by a Wave Texture;
//! 3. a twisted ribbon — a flat profile swept along a helix, its tilt
//!    growing along the curve (Set Curve Tilt);
//! 4. a badge — a star with its corners rounded (Fillet Curve), filled and
//!    given depth;
//! 5. a ball of panels — an icosphere's Dual Mesh (pentagons and hexagons),
//!    split and shrunk, the faces smaller than the mean Face Area (by
//!    Attribute Statistic) dark;
//! 6. a stack of blocks with two materials — Set Material Index by Mesh
//!    Island, rendered with `Mesh::with_materials`;
//! 7. a ring of spires — a For Each zone building one per point of a
//!    circle, each taller by its index (JSON);
//! 8. a spiral of beads laid down over 48 frames by a Simulation zone that
//!    adds one each frame (JSON).
//!
//! Written to `out/geometry_nodes_textures.png`.
//!
//! ```bash
//! cargo run --release --example geometry_nodes_textures
//! ```

use threers::geometry_nodes::{
    nodes, Domain, Field, Geometry, InputKind, NodeTree, TextureKind, TextureOutput,
};
use threers::lights::Light;
use threers::postprocessing::{EffectComposer, OutputPass, RenderPass};
use threers::prelude::*;

const W: u32 = 1280;
const H: u32 = 640;
const FORMAT: threers::wgpu::TextureFormat = threers::wgpu::TextureFormat::Rgba8Unorm;

fn standard(hex: u32, roughness: f32, metalness: f32) -> StandardMaterial {
    let mut m = StandardMaterial::new(Color::from_hex(hex));
    m.roughness = roughness;
    m.metalness = metalness;
    m
}

fn rock() -> Geometry {
    let ball = nodes::ico_sphere(0.6, 5);
    let cells = Field::texture(
        TextureKind::Voronoi,
        Field::Position,
        3.0,
        1.0,
        TextureOutput::Fac,
    );
    let pushed = nodes::set_position(
        &ball,
        &true.into(),
        None,
        &Field::Normal.mul(cells.clone().mul(0.18f32)),
    );
    let ramp = Field::color_ramp(
        cells,
        vec![
            (0.1, [0.25, 0.22, 0.2, 1.0]),
            (0.5, [0.55, 0.5, 0.42, 1.0]),
            (0.8, [0.85, 0.8, 0.7, 1.0]),
        ],
    );
    nodes::store_named_attribute(&pushed, Domain::Point, "color", &ramp)
}

fn vase() -> Geometry {
    let spine = nodes::resample_curve(
        &nodes::curve_line(Vector3::new(0.0, -0.8, 0.0), Vector3::new(0.0, 0.8, 0.0)),
        48,
    );
    let profile = Field::float_curve(
        Field::input(InputKind::SplineFactor),
        vec![
            (0.0, 0.45),
            (0.15, 0.6),
            (0.45, 0.75),
            (0.75, 0.32),
            (0.9, 0.28),
            (1.0, 0.42),
        ],
    );
    let shaped = nodes::set_curve_radius(&spine, &true.into(), &profile);
    let body = nodes::curve_to_mesh(&shaped, Some(&nodes::curve_circle(48, 0.8)), true);
    // Bands up the height: the wave runs along X, so feed it Y.
    let bands = Field::texture(
        TextureKind::WaveBands,
        Field::combine(Field::Position.y(), 0.0.into(), 0.0.into()),
        0.8,
        0.0,
        TextureOutput::Fac,
    );
    let colour = Field::color_ramp(
        bands,
        vec![
            (0.0, [0.15, 0.3, 0.55, 1.0]),
            (1.0, [0.92, 0.88, 0.78, 1.0]),
        ],
    );
    nodes::store_named_attribute(&body, Domain::Point, "color", &colour)
}

fn ribbon() -> Geometry {
    let helix = nodes::curve_spiral(40, 1.6, 0.35, 0.35, 1.5);
    let twist = Field::input(InputKind::SplineFactor).mul(std::f32::consts::TAU * 1.5);
    let tilted = nodes::set_curve_tilt(&helix, &true.into(), &twist);
    let strip = nodes::curve_line(Vector3::new(-0.14, 0.0, 0.0), Vector3::new(0.14, 0.0, 0.0));
    let r = nodes::curve_to_mesh(&tilted, Some(&strip), false);
    // Both sides drawn.
    let back = nodes::flip_faces(&r, &true.into());
    let colour = Field::color_ramp(
        Field::Position.y().map_range(0.0, 1.5, 0.0, 1.0),
        vec![(0.0, [0.9, 0.3, 0.3, 1.0]), (1.0, [0.95, 0.8, 0.25, 1.0])],
    );
    let g = nodes::join(&[r, back]);
    let g = nodes::store_named_attribute(&g, Domain::Point, "color", &colour);
    nodes::transform(
        &g,
        Vector3::new(0.0, -0.75, 0.0),
        Vector3::ZERO,
        Vector3::ONE,
    )
}

fn badge() -> Geometry {
    let star = nodes::curve_star(6, 0.35, 0.65, 0.0);
    let round = nodes::fillet_curve(&star, 0.12, 5);
    let flat = nodes::fill_curve(&round);
    let solid = nodes::extrude_mesh(&flat, &true.into(), None, 0.12, false);
    let colour = Field::switch(
        Field::attribute("top"),
        Field::vector(0.95, 0.78, 0.3),
        Field::vector(0.6, 0.42, 0.15),
    );
    let g = nodes::store_named_attribute(&solid, Domain::Face, "color", &colour);
    nodes::transform(
        &g,
        Vector3::ZERO,
        Vector3::new(std::f32::consts::FRAC_PI_2, 0.0, 0.0),
        Vector3::ONE,
    )
}

fn panels() -> Geometry {
    let dual = nodes::dual_mesh(&nodes::ico_sphere(0.6, 1));
    // Pentagons are smaller than hexagons: colour the faces below the mean
    // area (Attribute Statistic) dark.
    let area = Field::input(InputKind::FaceArea);
    let mean = nodes::attribute_statistic(&dual, Domain::Face, &area, &true.into())
        .mean
        .x;
    let small = area.lt(mean * 0.92);
    let coloured = nodes::store_named_attribute(
        &dual,
        Domain::Face,
        "color",
        &Field::switch(
            small,
            Field::vector(0.1, 0.1, 0.12),
            Field::vector(0.95, 0.95, 0.92),
        ),
    );
    let loose = nodes::split_edges(&coloured, &true.into());
    let shrunk = nodes::scale_elements(&loose, &true.into(), &0.9.into(), None);
    nodes::extrude_mesh(&shrunk, &true.into(), None, 0.03, true)
}

fn blocks() -> Geometry {
    let mut parts = Vec::new();
    for k in 0..5 {
        let w = 1.0 - k as f32 * 0.15;
        parts.push(nodes::transform(
            &nodes::mesh_cube(Vector3::new(w, 0.28, w)),
            Vector3::new(0.0, -0.75 + k as f32 * 0.3, 0.0),
            Vector3::new(0.0, k as f32 * 0.3, 0.0),
            Vector3::ONE,
        ));
    }
    let stack = nodes::join(&parts);
    let odd = Field::binary(
        threers::geometry_nodes::Binary::Modulo,
        Field::input(InputKind::MeshIsland),
        2i32.into(),
    );
    nodes::set_material_index(&stack, &true.into(), &odd)
}

/// For Each: a spire on every point of a circle, taller by its index.
const SPIRES: &str = r#"{
  "groups": {
    "Spire": {
      "nodes": [
        {"id": "h", "type": "Math", "inputs": {"Operation": "Multiply", "A": {"group": "Index"}, "B": 0.045}},
        {"id": "hh", "type": "Math", "inputs": {"Operation": "Add", "A": {"node": "h"}, "B": 0.2}},
        {"id": "s", "type": "CombineXYZ", "inputs": {"X": 1, "Y": {"node": "hh"}, "Z": 1}},
        {"id": "cone", "type": "Cone", "inputs": {"Vertices": 12, "Radius Bottom": 0.1, "Depth": 2}},
        {"id": "up", "type": "Transform", "inputs": {"Geometry": {"node": "cone"}, "Translation": [0, 1, 0]}},
        {"id": "inst", "type": "InstanceOnPoints", "inputs": {"Points": {"group": "Element"}, "Instance": {"node": "up"}, "Scale": {"node": "s"}}},
        {"id": "real", "type": "RealizeInstances", "inputs": {"Geometry": {"node": "inst"}}}
      ],
      "outputs": [{"name": "Geometry", "node": "real"}]
    }
  },
  "nodes": [
    {"id": "ring", "type": "MeshCircle", "inputs": {"Vertices": 12, "Radius": 0.6}},
    {"id": "each", "type": "ForEachElement", "inputs": {"Body": "Spire", "Geometry": {"node": "ring"}, "Domain": "Point"}},
    {"id": "base", "type": "Cylinder", "inputs": {"Vertices": 48, "Radius": 0.75, "Depth": 0.08}},
    {"id": "all", "type": "JoinGeometry", "inputs": {"Geometry": [{"node": "each"}, {"node": "base"}]}}
  ],
  "output": {"node": "all"}
}"#;

fn spires() -> Geometry {
    let g = NodeTree::from_json(SPIRES).unwrap().evaluate().unwrap();
    let colour = Field::color_ramp(
        Field::Position.y().map_range(0.0, 1.2, 0.0, 1.0),
        vec![(0.0, [0.3, 0.35, 0.6, 1.0]), (1.0, [0.75, 0.85, 1.0, 1.0])],
    );
    let g = nodes::store_named_attribute(&g, Domain::Point, "color", &colour);
    nodes::transform(
        &g,
        Vector3::new(0.0, -0.85, 0.0),
        Vector3::ZERO,
        Vector3::ONE,
    )
}

/// Simulation: each frame a bead is added further round and higher; the
/// beads so far are the zone's state.
const BEADS: &str = r#"{
  "groups": {
    "Lay": {
      "nodes": [
        {"id": "t", "type": "Math", "inputs": {"Operation": "Multiply", "A": {"group": "Frame"}, "B": 0.42}},
        {"id": "cos", "type": "Math", "inputs": {"Operation": "Cosine", "A": {"node": "t"}}},
        {"id": "sin", "type": "Math", "inputs": {"Operation": "Sine", "A": {"node": "t"}}},
        {"id": "r", "type": "Math", "inputs": {"Operation": "Multiply", "A": {"group": "Frame"}, "B": 0.011}},
        {"id": "rr", "type": "Math", "inputs": {"Operation": "Add", "A": {"node": "r"}, "B": 0.1}},
        {"id": "x", "type": "Math", "inputs": {"Operation": "Multiply", "A": {"node": "cos"}, "B": {"node": "rr"}}},
        {"id": "z", "type": "Math", "inputs": {"Operation": "Multiply", "A": {"node": "sin"}, "B": {"node": "rr"}}},
        {"id": "y", "type": "Math", "inputs": {"Operation": "Multiply", "A": {"group": "Frame"}, "B": 0.028}},
        {"id": "at", "type": "CombineXYZ", "inputs": {"X": {"node": "x"}, "Y": {"node": "y"}, "Z": {"node": "z"}}},
        {"id": "bead", "type": "IcoSphere", "inputs": {"Radius": 0.07, "Subdivisions": 2}},
        {"id": "placed", "type": "SetPosition", "inputs": {"Geometry": {"node": "bead"}, "Offset": {"node": "at"}}},
        {"id": "more", "type": "JoinGeometry", "inputs": {"Geometry": [{"group": "Geometry"}, {"node": "placed"}]}}
      ],
      "outputs": [{"name": "Geometry", "node": "more"}]
    }
  },
  "nodes": [
    {"id": "sim", "type": "Simulation", "inputs": {"Body": "Lay"}}
  ],
  "output": {"node": "sim"}
}"#;

fn beads() -> Geometry {
    let mut sim = NodeTree::from_json(BEADS).unwrap().simulator();
    let mut g = Geometry::default();
    for _ in 0..48 {
        g = sim.step(1.0 / 24.0).unwrap();
    }
    let colour = Field::texture(
        TextureKind::Voronoi,
        Field::Position,
        6.0,
        1.0,
        TextureOutput::Color,
    );
    let g = nodes::store_named_attribute(&g, Domain::Point, "color", &colour);
    nodes::transform(
        &g,
        Vector3::new(0.0, -0.8, 0.0),
        Vector3::ZERO,
        Vector3::ONE,
    )
}

fn main() {
    let builders: [fn() -> Geometry; 8] =
        [rock, vase, ribbon, badge, panels, blocks, spires, beads];
    let objects: Vec<Geometry> = builders.iter().map(|b| b()).collect();

    let mut s = Scene::new();
    s.background = Color::from_hex(0x1b1f27);
    s.add_light(HemisphereLight::new(
        Color::from_hex(0xc8d8ff),
        Color::from_hex(0x2a241c),
        0.8,
    ));
    let mut sun = DirectionalLight::new(Color::from_hex(0xfff2e0), 2.4);
    sun.cast_shadow = true;
    sun.shadow.camera_size = 14.0;
    sun.shadow.normal_bias = 0.02;
    let mut l = Object3D::light(Light::Directional(sun));
    l.position = Vector3::new(-5.0, 9.0, 6.0);
    s.add(l);
    let mut floor = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(30.0, 30.0),
        standard(0x6c6a66, 0.9, 0.0).into(),
    ));
    floor.rotate_x(-std::f32::consts::FRAC_PI_2);
    floor.position.y = -0.9;
    floor.receive_shadow = true;
    s.add(floor);
    for (i, g) in objects.iter().enumerate() {
        let (col, row) = (i % 4, i / 4);
        let geometry = g.to_buffer_geometry();
        // The blocks carry material indices: matte stone and brass.
        let mesh = if geometry.groups.is_empty() {
            Mesh::new(geometry, standard(0xffffff, 0.55, 0.0).into())
        } else {
            Mesh::with_materials(
                std::sync::Arc::new(geometry),
                vec![
                    std::sync::Arc::new(standard(0x8c8f96, 0.85, 0.0).into()),
                    std::sync::Arc::new(standard(0xd4a24c, 0.35, 0.4).into()),
                ],
            )
        };
        let mut o = Object3D::mesh(mesh);
        o.position = Vector3::new(-3.3 + col as f32 * 2.2, 0.0, -1.2 + row as f32 * 2.4);
        o.cast_shadow = true;
        o.receive_shadow = true;
        s.add(o);
    }

    let mut camera = PerspectiveCamera::new(38.0, W as f32 / H as f32, 0.1, 100.0);
    camera.position = Vector3::new(0.0, 4.8, 8.6);
    camera.look_at(Vector3::new(0.0, -0.2, 0.0));
    let mut hr = HeadlessRenderer::builder()
        .size(W, H)
        .color_format(FORMAT)
        .build()
        .expect("a GPU adapter");
    let mut composer = EffectComposer::with_size(W, H);
    composer.set_screen_format(FORMAT);
    composer.add_pass(RenderPass::new());
    composer.add_pass(OutputPass::new());
    let px = hr.compose(&mut composer, &mut s, &camera);
    std::fs::create_dir_all("out").unwrap();
    std::fs::write("out/geometry_nodes_textures.png", encode_png(W, H, &px)).unwrap();
    println!("wrote out/geometry_nodes_textures.png");
}
