//! Geometry nodes for the jobs other tools are known for — one object
//! each, on a floor in two rows:
//!
//! 1. a rounded cube — Bevel with four segments;
//! 2. a cut gem — an icosphere chamfered (Bevel, one segment);
//! 3. a tray — a grid's faces inset together as a region and sunk;
//! 4. a tiled panel (Substance Designer) — tiles, grain and wear blended
//!    into a colour map and a normal map, on a plane;
//! 5. cobbles (Substance into geometry) — the same tiles sampled as a field
//!    to raise a grid;
//! 6. a fountain (Niagara, VFX Graph) — particles emitted, pushed, moved and
//!    bounced in a Simulation zone, with trails;
//! 7. eroded hills — heightfield droplet erosion on a grid, by water flow;
//! 8. a MASH spiral — clones along a curve, shimmered by a Signal effector.
//!
//! Written to `out/geometry_nodes_vfx.png`.
//!
//! ```bash
//! cargo run --release --example geometry_nodes_vfx
//! ```

use std::sync::Arc;

use threers::geometry_nodes::{
    image, modeling, nodes, terrain, Change, ClonerMode, Domain, Field, Geometry, NodeTree,
    TextureKind, TextureOutput,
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

fn colored(g: &Geometry, rgb: [f32; 3]) -> Geometry {
    nodes::store_named_attribute(
        g,
        Domain::Point,
        "color",
        &Field::vector(rgb[0], rgb[1], rgb[2]),
    )
}

/// What to draw: plain geometry, or a mesh with its own material.
enum Item {
    Surface(Box<Geometry>),
    Mesh(Mesh),
}

fn rounded_cube() -> Item {
    let g = modeling::bevel(&nodes::mesh_cube(Vector3::ONE * 0.9), 0.12, 4);
    Item::Surface(Box::new(nodes::transform(
        &colored(&g, [0.85, 0.4, 0.35]),
        Vector3::new(0.0, -0.45, 0.0),
        Vector3::new(0.0, 0.5, 0.0),
        Vector3::ONE,
    )))
}

fn gem() -> Item {
    let g = modeling::bevel(&nodes::ico_sphere(0.55, 1), 0.06, 1);
    let colour = Field::switch(
        Field::attribute("bevel"),
        Field::vector(0.55, 0.85, 0.95),
        Field::vector(0.25, 0.5, 0.85),
    );
    Item::Surface(Box::new(nodes::transform(
        &nodes::store_named_attribute(&g, Domain::Face, "color", &colour),
        Vector3::new(0.0, -0.3, 0.0),
        Vector3::ZERO,
        Vector3::ONE,
    )))
}

fn tray() -> Item {
    let slab = nodes::extrude_mesh(
        &nodes::mesh_grid(1.4, 1.0, 5, 4),
        &true.into(),
        None,
        0.15,
        false,
    );
    let top = Field::attribute("top");
    let sunk = modeling::inset_region(&slab, &top, 0.12, -0.1);
    let colour = Field::switch(
        Field::attribute("side"),
        Field::vector(0.85, 0.75, 0.55),
        Field::switch(
            Field::attribute("top"),
            Field::vector(0.55, 0.35, 0.22),
            Field::vector(0.7, 0.55, 0.38),
        ),
    );
    let g = nodes::store_named_attribute(&sunk, Domain::Face, "color", &colour);
    Item::Surface(Box::new(nodes::transform(
        &g,
        Vector3::new(0.0, -0.85, 0.0),
        Vector3::ZERO,
        Vector3::ONE,
    )))
}

/// A texture graph: tiles worn by grain, edges dirtied by curvature.
fn tile_maps() -> (threers::compositing::Plate, threers::compositing::Plate) {
    let src = r#"{"nodes": [
        {"id": "tiles", "type": "TileGenerator", "inputs": {"Resolution": 512, "X Amount": 4, "Y Amount": 8, "Offset": 0.5, "Gap": 0.04, "Bevel": 0.08, "Height Variation": 0.35, "Seed": 3}},
        {"id": "grain", "type": "ImageNoise", "inputs": {"Resolution": 512, "Scale": 24, "Seed": 2}},
        {"id": "worn", "type": "Blend", "inputs": {"Foreground": {"node": "grain"}, "Background": {"node": "tiles"}, "Mode": "Multiply", "Opacity": 0.35}},
        {"id": "edges", "type": "Curvature", "inputs": {"Height": {"node": "worn"}, "Strength": 2}},
        {"id": "base", "type": "GradientMap", "inputs": {"Image": {"node": "worn"}, "Stops": [[0, 0.12, 0.1, 0.09, 1], [0.5, 0.55, 0.3, 0.2, 1], [1, 0.85, 0.55, 0.4, 1]]}},
        {"id": "dirty", "type": "Blend", "inputs": {"Foreground": {"node": "edges"}, "Background": {"node": "base"}, "Mode": "Overlay", "Opacity": 0.6}},
        {"id": "normal", "type": "HeightToNormal", "inputs": {"Height": {"node": "worn"}, "Strength": 3}},
        {"id": "pick", "type": "Blend", "inputs": {"Foreground": {"node": "dirty"}, "Background": {"node": "dirty"}}}
    ], "output": {"node": "pick"}}"#;
    let tree = NodeTree::from_json(src).unwrap();
    // The colour and normal maps, each the graph's node of that id run as
    // the group's output.
    let image_of = |id: &str| {
        let mut t = tree.clone();
        t.output = None;
        t.outputs = vec![("Image".into(), (id.into(), None))];
        match &t.evaluate_group(&Default::default()).unwrap()[0].1 {
            threers::geometry_nodes::Socket::Image(p) => (**p).clone(),
            _ => unreachable!(),
        }
    };
    (image_of("dirty"), image_of("normal"))
}

fn tiled_panel() -> Item {
    let (colour, normal) = tile_maps();
    let mut m = standard(0xffffff, 0.7, 0.0);
    m.map = Some(Arc::new(image::to_texture(&colour, false)));
    m.normal_map = Some(Arc::new(image::to_texture(&normal, true)));
    let plane = nodes::transform(
        &nodes::mesh_grid(1.4, 1.4, 2, 2),
        Vector3::new(0.0, -0.3, 0.0),
        Vector3::new(0.9, 0.0, 0.0),
        Vector3::ONE,
    );
    Item::Mesh(Mesh::new(plane.to_buffer_geometry(), m.into()))
}

fn cobbles() -> Item {
    let heights = Arc::new(image::tiles(256, 5, 5, 0.06, 0.5, 0.2, 0.4, 9));
    let grid = nodes::mesh_grid(1.5, 1.5, 120, 120);
    let h = Field::image(heights.clone(), Field::attribute("uv")).x();
    let raised = nodes::set_position(
        &grid,
        &true.into(),
        None,
        &Field::combine(0.0.into(), h.clone().mul(0.12f32), 0.0.into()),
    );
    let colour = Field::color_ramp(
        h,
        vec![
            (0.0, [0.15, 0.14, 0.13, 1.0]),
            (0.6, [0.5, 0.48, 0.45, 1.0]),
            (1.0, [0.72, 0.7, 0.66, 1.0]),
        ],
    );
    let g = nodes::store_named_attribute(&raised, Domain::Point, "color", &colour);
    Item::Surface(Box::new(nodes::transform(
        &g,
        Vector3::new(0.0, -0.85, 0.0),
        Vector3::ZERO,
        Vector3::ONE,
    )))
}

const FOUNTAIN: &str = r#"{
  "groups": {"Fountain": {"nodes": [
    {"id": "nozzle", "type": "MeshCircle", "inputs": {"Vertices": 12, "Radius": 0.05, "Fill Type": "NGon"}},
    {"id": "emit", "type": "EmitParticles", "inputs": {"Particles": {"group": "Particles"}, "Source": {"node": "nozzle"}, "Rate": 260, "Velocity": [0, 3.2, 0], "Spread": 0.7, "Lifetime Min": 0.9, "Lifetime Max": 1.4, "Delta Time": {"group": "Delta Time"}, "Frame": {"group": "Frame"}}},
    {"id": "push", "type": "ParticleForces", "inputs": {"Particles": {"node": "emit"}, "Gravity": [0, -6, 0], "Turbulence": 0.4, "Delta Time": {"group": "Delta Time"}}},
    {"id": "move", "type": "ParticleIntegrate", "inputs": {"Particles": {"node": "push"}, "Delta Time": {"group": "Delta Time"}}},
    {"id": "land", "type": "ParticleCollide", "inputs": {"Particles": {"node": "move"}, "Bounce": 0.35, "Friction": 0.3}},
    {"id": "trail", "type": "ParticleTrails", "inputs": {"Particles": {"node": "land"}, "Trails": {"group": "Trails"}, "Length": 5}}
  ], "outputs": [{"name": "Particles", "node": "land"}, {"name": "Trails", "node": "trail"}]}},
  "nodes": [{"id": "sim", "type": "Simulation", "inputs": {"Body": "Fountain"}},
            {"id": "out", "type": "JoinGeometry", "inputs": {"Geometry": [{"node": "sim", "socket": "Particles"}, {"node": "sim", "socket": "Trails"}]}}],
  "output": {"node": "out"}
}"#;

fn fountain() -> Item {
    let mut sim = NodeTree::from_json(FOUNTAIN).unwrap().simulator();
    let mut g = Geometry::default();
    for _ in 0..40 {
        g = sim.step(1.0 / 30.0).unwrap();
    }
    let drop = nodes::ico_sphere(0.018, 1);
    let drops = nodes::instance_on_points(
        &Geometry {
            points: g.points.clone(),
            ..Default::default()
        },
        &true.into(),
        &drop,
        &Field::vector(0.0, 0.0, 0.0),
        &Field::vector(1.0, 1.0, 1.0),
    );
    let trails = nodes::curve_to_mesh(
        &Geometry {
            curves: g.curves.clone(),
            ..Default::default()
        },
        Some(&nodes::curve_circle(4, 0.006)),
        false,
    );
    let basin = nodes::transform(
        &modeling::bevel(&nodes::cylinder(32, 0.8, 0.1, true), 0.02, 2),
        Vector3::new(0.0, -0.05, 0.0),
        Vector3::ZERO,
        Vector3::ONE,
    );
    let all = nodes::join(&[
        colored(&nodes::realize_instances(&drops), [0.6, 0.85, 1.0]),
        colored(&trails, [0.4, 0.65, 0.95]),
        colored(&basin, [0.6, 0.6, 0.62]),
    ]);
    Item::Surface(Box::new(nodes::transform(
        &all,
        Vector3::new(0.0, -0.85, 0.0),
        Vector3::ZERO,
        Vector3::ONE,
    )))
}

fn eroded() -> Item {
    let grid = nodes::mesh_grid(1.7, 1.7, 128, 128);
    let ridge = Field::texture(
        TextureKind::Ridged,
        Field::Position,
        1.0,
        0.0,
        TextureOutput::Fac,
    );
    let hills = nodes::set_position(
        &grid,
        &true.into(),
        None,
        &Field::combine(0.0.into(), ridge.mul(0.7f32), 0.0.into()),
    );
    let washed = terrain::hydraulic_erosion(&hills, 40000, 0.3, 0.3, 0.02, 3);
    let colour = Field::formula("mix(mix(vec(0.5, 0.45, 0.4), vec(0.35, 0.55, 0.3), clamp(ny * 4 - 2.6, 0, 1)), vec(0.3, 0.45, 0.7), clamp(@flow * 2.5 - 1, 0, 1))").unwrap();
    let g = nodes::store_named_attribute(&washed, Domain::Point, "color", &colour);
    Item::Surface(Box::new(nodes::transform(
        &g,
        Vector3::new(0.0, -0.85, 0.0),
        Vector3::ZERO,
        Vector3::ONE,
    )))
}

fn mash_spiral() -> Item {
    let spiral = nodes::curve_spiral(48, 2.5, 0.6, 0.25, 1.3);
    let leaf = nodes::mesh_cube(Vector3::new(0.16, 0.03, 0.1));
    let clones = nodes::cloner(
        &[leaf],
        &ClonerMode::Curve {
            curve: Arc::new(spiral),
            count: 28,
            align: true,
        },
    );
    let shimmer = nodes::signal_effector(
        &clones,
        &Change {
            position: Vector3::new(0.05, 0.05, 0.05),
            rotation: Vector3::new(0.0, 0.0, 0.8),
            scale: Vector3::ONE * 1.6,
        },
        2.0,
        2.0,
        1.0,
        &1.0.into(),
    );
    let colour = Field::color_ramp(
        Field::attribute("clone_factor"),
        vec![(0.0, [0.95, 0.85, 0.3, 1.0]), (1.0, [0.9, 0.35, 0.5, 1.0])],
    );
    let g = nodes::store_named_attribute(&shimmer, Domain::Instance, "color", &colour);
    Item::Surface(Box::new(nodes::transform(
        &g,
        Vector3::new(0.0, -0.8, 0.0),
        Vector3::ZERO,
        Vector3::ONE,
    )))
}

fn main() {
    let builders: [fn() -> Item; 8] = [
        rounded_cube,
        gem,
        tray,
        tiled_panel,
        cobbles,
        fountain,
        eroded,
        mash_spiral,
    ];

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
    for (i, build) in builders.iter().enumerate() {
        let (col, row) = (i % 4, i / 4);
        let mesh = match build() {
            Item::Surface(g) => {
                Mesh::new(g.to_buffer_geometry(), standard(0xffffff, 0.55, 0.0).into())
            }
            Item::Mesh(m) => m,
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
    std::fs::write("out/geometry_nodes_vfx.png", encode_png(W, H, &px)).unwrap();
    println!("wrote out/geometry_nodes_vfx.png");
}
