//! More geometry nodes: groups and Repeat zones, nodes that read other
//! geometry, curve radius, and element and instance editing — one object
//! each, on a floor in two rows:
//!
//! 1. a stepped tower — a node group run eight times by a Repeat zone,
//!    each run stepping the top in and raising a storey (JSON);
//! 2. pebbles rained onto a lumpy rock — Raycast from points above, then
//!    Set Position to the hits;
//! 3. a river valley — a grid lowered and coloured by Geometry Proximity
//!    to a curve;
//! 4. a horn — a spiral whose radius grows along it (Set Curve Radius),
//!    swept by Curve to Mesh;
//! 5. beads on a helix — Curve to Points, each bead turned to the tangent;
//! 6. a tiled ball — every edge split, each face shrunk on its own (Split
//!    Edges, Scale Elements);
//! 7. a wireframe — an icosphere's edges as curves (Mesh to Curve), swept
//!    into struts;
//! 8. a spiral staircase — one point duplicated (Duplicate Elements), a
//!    step instanced on each, then raised and turned by its copy number
//!    (Translate and Rotate Instances).
//!
//! Written to `out/geometry_nodes_zones.png`.
//!
//! ```bash
//! cargo run --release --example geometry_nodes_zones
//! ```

use threers::geometry_nodes::{
    nodes, Domain, Field, Geometry, NodeTree, ProximityOutput, ProximityTarget, RaycastOutput,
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

/// The Repeat zone's body, one storey: the top extruded a little and
/// shrunk (a ledge), then extruded straight up (a wall).
const TOWER: &str = r#"{
  "groups": {
    "Storey": {
      "inputs": {"Height": 0.16, "Taper": 0.86},
      "nodes": [
        {"id": "n", "type": "Normal"},
        {"id": "ny", "type": "SeparateXYZ", "inputs": {"Vector": {"node": "n"}}},
        {"id": "up", "type": "Compare", "inputs": {"Operation": "Greater Than", "A": {"node": "ny", "socket": "Y"}, "B": 0.99}},
        {"id": "lip", "type": "ExtrudeMesh", "inputs": {"Mesh": {"group": "Geometry"}, "Selection": {"node": "up"}, "Offset Scale": 0.03}},
        {"id": "step", "type": "ScaleElements", "inputs": {"Geometry": {"node": "lip"}, "Selection": {"node": "lip", "socket": "Top"},
                                                       "Scale": {"group": "Taper"}}},
        {"id": "wall", "type": "ExtrudeMesh", "inputs": {"Mesh": {"node": "step"}, "Selection": {"node": "lip", "socket": "Top"},
                                                     "Offset Scale": {"group": "Height"}}}
      ],
      "outputs": [{"name": "Geometry", "node": "wall"}]
    }
  },
  "nodes": [
    {"id": "base", "type": "MeshCube", "inputs": {"Size": [0.9, 0.2, 0.9]}},
    {"id": "tower", "type": "Repeat", "inputs": {"Body": "Storey", "Iterations": 8, "Geometry": {"node": "base"}}}
  ],
  "output": {"node": "tower"}
}"#;

fn tower() -> Geometry {
    let t = NodeTree::from_json(TOWER).unwrap().evaluate().unwrap();
    colored(
        &nodes::transform(
            &t,
            Vector3::new(0.0, -0.7, 0.0),
            Vector3::ZERO,
            Vector3::ONE,
        ),
        [0.85, 0.78, 0.66],
    )
}

fn pebbles() -> Geometry {
    let rock = nodes::ico_sphere(0.55, 4);
    let bump = Field::Normal.mul(Field::noise(Field::Position, 2.5).sub(0.5).mul(0.5));
    let rock = nodes::set_position(&rock, &true.into(), None, &bump);
    // A cloud of points above, each dropped straight down onto the rock;
    // the ones that miss are deleted.
    let sky = nodes::transform(
        &nodes::mesh_grid(1.3, 1.3, 2, 2),
        Vector3::new(0.0, 2.0, 0.0),
        Vector3::ZERO,
        Vector3::ONE,
    );
    let drops = nodes::distribute_points_on_faces(&sky, 120.0, None, 4);
    let down = Field::vector(0.0, -1.0, 0.0);
    let hit = Field::raycast(
        &rock,
        Field::Position,
        down.clone(),
        10.0,
        RaycastOutput::IsHit,
    );
    let kept = nodes::delete_geometry(
        &drops,
        Domain::Point,
        &Field::unary(threers::geometry_nodes::Unary::Not, hit),
    );
    let landed = nodes::set_position(
        &kept,
        &true.into(),
        Some(&Field::raycast(
            &rock,
            Field::Position,
            down,
            10.0,
            RaycastOutput::HitPosition,
        )),
        &Field::vector(0.0, 0.0, 0.0),
    );
    let pebble = nodes::ico_sphere(0.035, 1);
    let size = Field::random_float(0.6, 1.4, 9);
    let all = nodes::instance_on_points(
        &landed,
        &true.into(),
        &pebble,
        &Field::random_vector(0.0, 3.0, 2),
        &Field::combine(size.clone(), size.clone(), size),
    );
    nodes::join(&[
        colored(&rock, [0.42, 0.4, 0.38]),
        colored(&nodes::realize_instances(&all), [0.95, 0.9, 0.8]),
    ])
}

fn valley() -> Geometry {
    let grid = nodes::mesh_grid(1.8, 1.8, 72, 72);
    let river = nodes::quadratic_bezier(
        32,
        Vector3::new(-0.9, 0.0, -0.6),
        Vector3::new(0.3, 0.0, 0.2),
        Vector3::new(-0.2, 0.0, 0.9),
    );
    let d = Field::proximity(
        &river,
        ProximityTarget::Edges,
        Field::Position,
        ProximityOutput::Distance,
    );
    // Hills away from the river, a channel along it.
    let height = d
        .clone()
        .map_range(0.0, 0.5, -0.12, 0.25)
        .add(Field::noise(Field::Position, 4.0).mul(0.12f32));
    let shaped = nodes::set_position(
        &grid,
        &true.into(),
        None,
        &Field::combine(0.0.into(), height, 0.0.into()),
    );
    let wet = d.map_range(0.03, 0.12, 0.0, 1.0);
    let colour = Field::Mix(
        wet.into(),
        Field::vector(0.15, 0.4, 0.75).into(),
        Field::vector(0.35, 0.6, 0.3).into(),
    );
    let g = nodes::store_named_attribute(&shaped, Domain::Point, "color", &colour);
    nodes::transform(
        &g,
        Vector3::new(0.0, -0.6, 0.0),
        Vector3::ZERO,
        Vector3::ONE,
    )
}

fn horn() -> Geometry {
    let spiral = nodes::curve_spiral(48, 1.6, 0.5, 0.05, 1.4);
    // The radius grows from the tip (the spiral's end) to the bell.
    let n = spiral.curves.as_ref().unwrap().positions.len() as f32;
    let radius = Field::Index
        .mul(-1.0f32)
        .add(n)
        .div(n)
        .map_range(0.0, 1.0, 0.1, 1.0)
        .mul(Field::Index.mul(-1.0f32).add(n).div(n));
    let tapered = nodes::set_curve_radius(&spiral, &true.into(), &radius);
    let h = nodes::curve_to_mesh(&tapered, Some(&nodes::curve_circle(20, 0.22)), true);
    colored(
        &nodes::transform(
            &h,
            Vector3::new(0.0, -0.8, 0.0),
            Vector3::ZERO,
            Vector3::ONE,
        ),
        [0.9, 0.62, 0.25],
    )
}

fn beads() -> Geometry {
    let helix = nodes::curve_spiral(24, 2.5, 0.45, 0.45, 1.4);
    let pts = nodes::curve_to_points(&helix, 40);
    // A flattened bead, its long axis along the curve.
    let bead = nodes::uv_sphere(16, 8, 0.07);
    let bead = nodes::transform(
        &bead,
        Vector3::ZERO,
        Vector3::ZERO,
        Vector3::new(0.7, 1.5, 0.7),
    );
    let on = nodes::instance_on_points(
        &pts,
        &true.into(),
        &bead,
        &Field::attribute("rotation"),
        &Field::vector(1.0, 1.0, 1.0),
    );
    let thread = nodes::curve_to_mesh(&helix, Some(&nodes::curve_circle(8, 0.008)), false);
    let g = nodes::join(&[
        colored(&nodes::realize_instances(&on), [0.75, 0.25, 0.45]),
        colored(&thread, [0.9, 0.9, 0.85]),
    ]);
    nodes::transform(
        &g,
        Vector3::new(0.0, -0.75, 0.0),
        Vector3::ZERO,
        Vector3::ONE,
    )
}

fn tiles() -> Geometry {
    let ball = nodes::ico_sphere(0.6, 3);
    let loose = nodes::split_edges(&ball, &true.into());
    let shrunk = nodes::scale_elements(
        &loose,
        &true.into(),
        &Field::random_float(0.55, 0.85, 1),
        None,
    );
    // Give each tile a little depth.
    let thick = nodes::extrude_mesh(&shrunk, &true.into(), None, 0.04, true);
    let colour = Field::switch(
        Field::attribute("top"),
        Field::vector(0.25, 0.65, 0.7),
        Field::vector(0.1, 0.2, 0.25),
    );
    nodes::store_named_attribute(&thick, Domain::Face, "color", &colour)
}

fn wireframe() -> Geometry {
    let ball = nodes::ico_sphere(0.6, 1);
    let edges = nodes::mesh_to_curve(&ball, &true.into());
    let struts = nodes::curve_to_mesh(&edges, Some(&nodes::curve_circle(8, 0.025)), false);
    let joint = nodes::ico_sphere(0.05, 1);
    let joints = nodes::realize_instances(&nodes::instance_on_points(
        &ball,
        &true.into(),
        &joint,
        &Field::vector(0.0, 0.0, 0.0),
        &Field::vector(1.0, 1.0, 1.0),
    ));
    nodes::join(&[
        colored(&struts, [0.8, 0.82, 0.86]),
        colored(&joints, [0.95, 0.5, 0.2]),
    ])
}

fn staircase() -> Geometry {
    let one = nodes::points(1, &Field::vector(0.0, 0.0, 0.0), &0.1.into());
    let steps = nodes::duplicate_elements(&one, Domain::Point, &true.into(), &18.into());
    // A step reaching out from the post along +X.
    let step = nodes::transform(
        &nodes::mesh_cube(Vector3::new(0.5, 0.05, 0.18)),
        Vector3::new(0.3, 0.0, 0.0),
        Vector3::ZERO,
        Vector3::ONE,
    );
    let placed = nodes::instance_on_points(
        &steps,
        &true.into(),
        &step,
        &Field::vector(0.0, 0.0, 0.0),
        &Field::vector(1.0, 1.0, 1.0),
    );
    let k = Field::attribute("duplicate_index");
    let turned = nodes::rotate_instances(
        &placed,
        &true.into(),
        &Field::combine(0.0.into(), k.clone().mul(0.38f32), 0.0.into()),
        false,
    );
    let raised = nodes::translate_instances(
        &turned,
        &true.into(),
        &Field::combine(0.0.into(), k.mul(0.085f32), 0.0.into()),
        false,
    );
    let post = nodes::transform(
        &nodes::cylinder(16, 0.05, 1.7, true),
        Vector3::new(0.0, 0.75, 0.0),
        Vector3::ZERO,
        Vector3::ONE,
    );
    let g = nodes::join(&[
        colored(&nodes::realize_instances(&raised), [0.6, 0.42, 0.28]),
        colored(&post, [0.3, 0.3, 0.32]),
    ]);
    nodes::transform(
        &g,
        Vector3::new(0.0, -0.8, 0.0),
        Vector3::ZERO,
        Vector3::ONE,
    )
}

fn main() {
    let builders: [fn() -> Geometry; 8] = [
        tower, pebbles, valley, horn, beads, tiles, wireframe, staircase,
    ];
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
        let mut o = Object3D::mesh(Mesh::new(
            g.to_buffer_geometry(),
            standard(0xffffff, 0.55, 0.0).into(),
        ));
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
    std::fs::write("out/geometry_nodes_zones.png", encode_png(W, H, &px)).unwrap();
    println!("wrote out/geometry_nodes_zones.png");
}
