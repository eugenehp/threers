//! Geometry nodes, Blender's way of building geometry procedurally, both
//! ways threers offers it. The terrain is built in Rust from the nodes as
//! functions: a grid raised by noise (Set Position with a Noise Texture
//! field) and coloured by height (Store Named Attribute). The forest is a
//! node tree read from JSON: points distributed over the terrain, fewer on
//! the heights (a density factor), and a tree — a cone on a cylinder —
//! instanced on each with a random size and lean. The sculpture is a spiral
//! swept with a circle (Curve to Mesh). Written to `out/geometry_nodes.png`.
//!
//! ```bash
//! cargo run --release --example geometry_nodes
//! ```

use threers::geometry_nodes::{nodes, Domain, Field, NodeTree};
use threers::lights::Light;
use threers::postprocessing::{EffectComposer, OutputPass, RenderPass};
use threers::prelude::*;

const W: u32 = 960;
const H: u32 = 540;
const FORMAT: threers::wgpu::TextureFormat = threers::wgpu::TextureFormat::Rgba8Unorm;

/// The forest, as a node tree would be saved: the terrain comes in as a
/// group input socket the Rust side fills.
const FOREST: &str = r#"{
  "nodes": [
    {"id": "height", "type": "SeparateXYZ", "inputs": {"Vector": {"node": "pos"}}},
    {"id": "pos", "type": "Position"},
    {"id": "fewer_up_high", "type": "MapRange", "inputs": {"Value": {"node": "height", "socket": "Y"}, "From Min": -0.2, "From Max": 1.4, "To Min": 1, "To Max": 0}},
    {"id": "points", "type": "DistributePointsOnFaces", "inputs": {"Mesh": {"node": "terrain"}, "Density": 0.9, "Density Factor": {"node": "fewer_up_high"}, "Seed": 11}},
    {"id": "lean", "type": "RandomValue", "inputs": {"Data Type": "Vector", "Min": -0.12, "Max": 0.12, "Seed": 2}},
    {"id": "size", "type": "RandomValue", "inputs": {"Min": 0.6, "Max": 1.35, "Seed": 5}},
    {"id": "trees", "type": "InstanceOnPoints", "inputs": {"Points": {"node": "points"}, "Instance": {"node": "tree"}, "Rotation": {"node": "lean"}, "Scale": {"node": "size"}}},
    {"id": "out", "type": "RealizeInstances", "inputs": {"Geometry": {"node": "trees"}}}
  ],
  "output": {"node": "out"}
}"#;

fn standard(hex: u32, roughness: f32, metalness: f32) -> StandardMaterial {
    let mut m = StandardMaterial::new(Color::from_hex(hex));
    m.roughness = roughness;
    m.metalness = metalness;
    m
}

/// Hills: a grid lifted by fractal noise, coloured from grass to rock to
/// snow by height.
fn terrain() -> threers::geometry_nodes::Geometry {
    let grid = nodes::mesh_grid(16.0, 16.0, 96, 96);
    let lift = Field::combine(
        0.0.into(),
        Field::noise(Field::Position, 0.18).map_range(0.25, 0.75, -0.8, 2.2),
        0.0.into(),
    );
    let hills = nodes::set_position(&grid, &true.into(), None, &lift);
    let h = Field::Position.y();
    let grass = Field::vector(0.18, 0.34, 0.10);
    let rock = Field::vector(0.36, 0.31, 0.25);
    let snow = Field::vector(0.92, 0.93, 0.96);
    let low = Field::Mix(
        h.clone().map_range(0.6, 1.4, 0.0, 1.0).into(),
        grass.into(),
        rock.clone().into(),
    );
    let colour = Field::Mix(
        h.map_range(1.85, 2.05, 0.0, 1.0).into(),
        low.into(),
        snow.into(),
    );
    nodes::store_named_attribute(&hills, Domain::Point, "color", &colour)
}

/// A tree: a dark green cone on a brown trunk, standing on its origin.
fn tree() -> threers::geometry_nodes::Geometry {
    let one = Vector3::ONE;
    let crown = nodes::transform(
        &nodes::cone(10, 0.0, 0.32, 1.1, true),
        Vector3::new(0.0, 0.85, 0.0),
        Vector3::ZERO,
        one,
    );
    let trunk = nodes::transform(
        &nodes::cylinder(8, 0.06, 0.4, true),
        Vector3::new(0.0, 0.2, 0.0),
        Vector3::ZERO,
        one,
    );
    let crown = nodes::store_named_attribute(
        &crown,
        Domain::Point,
        "color",
        &Field::vector(0.22, 0.48, 0.24),
    );
    let trunk = nodes::store_named_attribute(
        &trunk,
        Domain::Point,
        "color",
        &Field::vector(0.48, 0.33, 0.2),
    );
    nodes::join(&[crown, trunk])
}

fn main() {
    let ground = terrain();

    // The forest tree evaluated with the terrain and the tree model put in
    // as nodes of their own: a tree's group inputs are values, so geometry
    // made in Rust joins the tree as constant nodes.
    let mut forest = NodeTree::from_json(FOREST).expect("the forest tree");
    let forest_geometry = evaluate_with(
        &mut forest,
        &[("terrain", ground.clone()), ("tree", tree())],
    );

    let path = nodes::curve_spiral(48, 3.0, 0.9, 0.2, 2.6);
    let path = nodes::transform(
        &path,
        Vector3::new(2.6, 1.4, -2.0),
        Vector3::ZERO,
        Vector3::ONE,
    );
    let sculpture = nodes::curve_to_mesh(&path, Some(&nodes::curve_circle(16, 0.09)), false);

    let mut s = Scene::new();
    s.background = Color::from_hex(0x9fb8d6);
    s.add_light(HemisphereLight::new(
        Color::from_hex(0xcfe0ff),
        Color::from_hex(0x3a3024),
        0.9,
    ));
    let mut sun = DirectionalLight::new(Color::from_hex(0xfff0d8), 2.6);
    sun.cast_shadow = true;
    sun.shadow.camera_size = 22.0;
    sun.shadow.normal_bias = 0.03;
    let mut l = Object3D::light(Light::Directional(sun));
    l.position = Vector3::new(-8.0, 12.0, 6.0);
    s.add(l);
    for (g, material) in [
        (ground.to_buffer_geometry(), standard(0xffffff, 0.95, 0.0)),
        (
            forest_geometry.to_buffer_geometry(),
            standard(0xffffff, 0.8, 0.0),
        ),
        (
            sculpture.to_buffer_geometry(),
            standard(0xd8b050, 0.25, 1.0),
        ),
    ] {
        let mut o = Object3D::mesh(Mesh::new(g, material.into()));
        o.cast_shadow = true;
        o.receive_shadow = true;
        s.add(o);
    }

    let mut camera = PerspectiveCamera::new(42.0, W as f32 / H as f32, 0.1, 100.0);
    camera.position = Vector3::new(9.0, 7.5, 12.0);
    camera.look_at(Vector3::new(0.0, 0.4, -1.0));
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
    std::fs::write("out/geometry_nodes.png", encode_png(W, H, &px)).unwrap();
    println!(
        "wrote out/geometry_nodes.png: {} trees",
        forest_geometry
            .mesh
            .as_ref()
            .map(|m| m.faces_len())
            .unwrap_or(0)
            / 21
    );
}

/// Evaluate `tree` with some of its nodes' ids standing for geometry made
/// elsewhere.
fn evaluate_with(
    tree: &mut NodeTree,
    geometry: &[(&str, threers::geometry_nodes::Geometry)],
) -> threers::geometry_nodes::Geometry {
    let mut parts = Vec::new();
    for (id, g) in geometry {
        parts.push((id.to_string(), g.clone()));
    }
    tree.evaluate_with(&parts).expect("the forest evaluates")
}
