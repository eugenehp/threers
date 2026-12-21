//! Geometry nodes from Cinema 4D and Houdini: MoGraph cloners and
//! effectors, falloff fields, deformers, formulas, fracturing and clipping
//! — one object each, on a floor in two rows:
//!
//! 1. a ring of blocks — a Radial Cloner, a Random effector, coloured by
//!    clone order;
//! 2. a field of tiles — a Grid Cloner lifted and swollen by a Plain
//!    effector inside a Spherical field;
//! 3. a stepped tower — a Linear Cloner of plates, a Step effector turning
//!    and shrinking them toward the top;
//! 4. a fractured ball — Voronoi Fracture, pieces pushed apart by a Random
//!    effector, their cut faces darker;
//! 5. a bent, twisted column — Twist then Bend;
//! 6. a formula surface — a grid raised and coloured by a Formula field;
//! 7. a clipped, solidified shell — a sphere Clipped open, Solidified, its
//!    rim light;
//! 8. a lattice blob — a cube's Lattice moved by noise, smoothed, in a
//!    Wireframe cage.
//!
//! Written to `out/geometry_nodes_mograph.png`.
//!
//! ```bash
//! cargo run --release --example geometry_nodes_mograph
//! ```

use threers::geometry_nodes::{
    nodes, Axis, Change, ClonerMode, Domain, FalloffShape, Field, Geometry,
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

/// A formula, which these examples write correctly.
fn f(src: &str) -> Field {
    Field::formula(src).unwrap()
}

fn ring_of_blocks() -> Geometry {
    let block = nodes::mesh_cube(Vector3::new(0.14, 0.3, 0.08));
    let ring = nodes::cloner(
        &[block],
        &ClonerMode::Radial {
            count: 24,
            radius: 0.7,
            start: 0.0,
            end: std::f32::consts::TAU,
            align: true,
        },
    );
    let jitter = Change {
        position: Vector3::new(0.05, 0.15, 0.05),
        rotation: Vector3::new(0.3, 0.6, 0.3),
        scale: Vector3::ONE * 1.4,
    };
    let shaken = nodes::random_effector(&ring, &jitter, 7, true, &1.0.into());
    // Hue round the ring, by clone order.
    let hue = f("vec(0.5 + 0.5 * cos(@clone_factor * tau), 0.5 + 0.5 * cos(@clone_factor * tau - 2.1), 0.5 + 0.5 * cos(@clone_factor * tau + 2.1))");
    let g = nodes::store_named_attribute(&shaken, Domain::Instance, "color", &hue);
    nodes::transform(
        &g,
        Vector3::new(0.0, -0.6, 0.0),
        Vector3::ZERO,
        Vector3::ONE,
    )
}

fn field_of_tiles() -> Geometry {
    let tile = nodes::mesh_cube(Vector3::new(0.12, 0.06, 0.12));
    let grid = nodes::cloner(
        &[tile],
        &ClonerMode::Grid {
            count: [10, 1, 10],
            spacing: Vector3::new(0.15, 1.0, 0.15),
        },
    );
    let near = Field::falloff(
        FalloffShape::Spherical,
        Vector3::new(0.2, 0.0, -0.1),
        Vector3::ZERO,
        0.65,
        0.9,
        false,
    );
    let pop = Change {
        position: Vector3::new(0.0, 0.45, 0.0),
        rotation: Vector3::ZERO,
        scale: Vector3::new(1.0, 3.0, 1.0),
    };
    // Coloured by the field where the tiles lie, then lifted by it.
    let colour = Field::color_ramp(
        near.clone(),
        vec![(0.0, [0.3, 0.35, 0.45, 1.0]), (1.0, [1.0, 0.65, 0.25, 1.0])],
    );
    let coloured = nodes::store_named_attribute(&grid, Domain::Instance, "color", &colour);
    let lifted = nodes::plain_effector(&coloured, &pop, &near);
    nodes::transform(
        &lifted,
        Vector3::new(0.0, -0.85, 0.0),
        Vector3::ZERO,
        Vector3::ONE,
    )
}

fn stepped_tower() -> Geometry {
    let plate = nodes::mesh_cube(Vector3::new(0.9, 0.06, 0.25));
    let stack = nodes::cloner(
        &[plate],
        &ClonerMode::Linear {
            count: 20,
            offset: Vector3::new(0.0, 0.08, 0.0),
            rotation: Vector3::ZERO,
            scale: Vector3::ONE,
        },
    );
    let turn = Change {
        position: Vector3::ZERO,
        rotation: Vector3::new(0.0, 3.0, 0.0),
        scale: Vector3::new(0.35, 1.0, 0.35),
    };
    let stepped = nodes::step_effector(&stack, &turn, &1.0.into());
    let colour = Field::color_ramp(
        Field::attribute("clone_factor"),
        vec![(0.0, [0.2, 0.35, 0.6, 1.0]), (1.0, [0.6, 0.9, 0.95, 1.0])],
    );
    let g = nodes::store_named_attribute(&stepped, Domain::Instance, "color", &colour);
    nodes::transform(
        &g,
        Vector3::new(0.0, -0.85, 0.0),
        Vector3::ZERO,
        Vector3::ONE,
    )
}

fn fractured_ball() -> Geometry {
    let ball = colored(&nodes::uv_sphere(32, 16, 0.55), [0.85, 0.55, 0.3]);
    let seeds: Vec<Vector3> = (0..14u32)
        .map(|k| {
            let r = |c: u32| threers::geometry_nodes::field::hash01(k, 5, c) * 2.0 - 1.0;
            Vector3::new(r(0), r(1), r(2)) * 0.45
        })
        .collect();
    let pieces = nodes::voronoi_fracture(&ball, &seeds);
    // Cut faces dark: their colour set inside each piece.
    let pieces = nodes::on_instances(&pieces, &|p| {
        nodes::store_named_attribute(
            p,
            Domain::Face,
            "color",
            &Field::switch(
                Field::attribute("cap"),
                Field::vector(0.25, 0.12, 0.08),
                Field::attribute("color"),
            ),
        )
    });
    // Blown apart, outward from the centre: a Plain effector by a formula
    // reading each piece's position.
    let outward =
        nodes::translate_instances(&pieces, &true.into(), &f("normalize(P) * 0.18"), false);
    let spun = nodes::random_effector(
        &outward,
        &Change {
            position: Vector3::ZERO,
            rotation: Vector3::new(0.4, 0.4, 0.4),
            scale: Vector3::ONE,
        },
        3,
        true,
        &1.0.into(),
    );
    nodes::transform(
        &spun,
        Vector3::new(0.0, -0.15, 0.0),
        Vector3::ZERO,
        Vector3::ONE,
    )
}

fn bent_column() -> Geometry {
    let col = nodes::subdivide_mesh(&nodes::mesh_cube(Vector3::new(0.25, 1.6, 0.25)), 4);
    let twisted = nodes::twist(&col, Axis::Y, 2.5, &1.0.into());
    let bent = nodes::bend(&twisted, Axis::Y, 1.4, &1.0.into());
    let g = colored(
        &nodes::set_shade_smooth(&bent, &true.into(), false),
        [0.75, 0.6, 0.9],
    );
    let (_, min, max) = nodes::bounding_box(&g);
    nodes::transform(
        &g,
        Vector3::new(-(min.x + max.x) / 2.0, -0.85 - min.y, 0.0),
        Vector3::ZERO,
        Vector3::ONE,
    )
}

fn formula_surface() -> Geometry {
    let grid = nodes::mesh_grid(1.6, 1.6, 60, 60);
    let h = f("sin(x * 7) * cos(z * 7) * 0.12 + 0.1 * noise(P * 3)");
    let raised = nodes::set_position(
        &grid,
        &true.into(),
        None,
        &Field::combine(0.0.into(), h, 0.0.into()),
    );
    let colour = f("vec(0.35 + y * 3, 0.55, 0.85 - y * 3)");
    let g = nodes::store_named_attribute(&raised, Domain::Point, "color", &colour);
    nodes::transform(
        &g,
        Vector3::new(0.0, -0.6, 0.0),
        Vector3::ZERO,
        Vector3::ONE,
    )
}

fn clipped_shell() -> Geometry {
    let ball = nodes::uv_sphere(48, 24, 0.6);
    let open = nodes::clip(
        &ball,
        Vector3::new(0.0, 0.25, 0.0),
        Vector3::new(0.0, -1.0, 0.0),
        false,
    );
    let shell = nodes::solidify(&open, 0.06, -1.0);
    let colour = Field::switch(
        Field::attribute("rim"),
        Field::vector(0.95, 0.9, 0.7),
        Field::vector(0.35, 0.65, 0.55),
    );
    let g = nodes::store_named_attribute(&shell, Domain::Face, "color", &colour);
    nodes::transform(
        &g,
        Vector3::new(0.0, -0.3, 0.0),
        Vector3::ZERO,
        Vector3::ONE,
    )
}

fn lattice_blob() -> Geometry {
    let cube = nodes::subdivision_surface(&nodes::mesh_cube(Vector3::ONE * 0.8), 3);
    let wobble = nodes::lattice(
        &cube,
        [3, 3, 3],
        &f("(vec(noise(P * 2.1), noise(P * 2.3 + 5), noise(P * 2.7 + 9)) - 0.5) * 1.6"),
        &1.0.into(),
    );
    let soft = nodes::smooth(&wobble, 3, 0.5, &1.0.into());
    let cage = nodes::wireframe(&nodes::mesh_cube(Vector3::ONE * 1.05), 0.02, 6, true);
    let g = nodes::join(&[
        colored(&soft, [0.9, 0.45, 0.5]),
        colored(&cage, [0.85, 0.85, 0.9]),
    ]);
    nodes::transform(
        &g,
        Vector3::new(0.0, -0.2, 0.0),
        Vector3::new(0.0, 0.5, 0.0),
        Vector3::ONE,
    )
}

fn main() {
    let builders: [fn() -> Geometry; 8] = [
        ring_of_blocks,
        field_of_tiles,
        stepped_tower,
        fractured_ball,
        bent_column,
        formula_surface,
        clipped_shell,
        lattice_blob,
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
        let mut o = Object3D::mesh(Mesh::new(
            build().to_buffer_geometry(),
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
    std::fs::write("out/geometry_nodes_mograph.png", encode_png(W, H, &px)).unwrap();
    println!("wrote out/geometry_nodes_mograph.png");
}
