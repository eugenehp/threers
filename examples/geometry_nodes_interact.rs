//! Volumes casting shadows, selective bevels, and particles acting on one
//! another — one object each, on a floor in two rows:
//!
//! 1. a cloud — a ray-marched volume and its shadow, cast by invisible
//!    shells (`volume_shadow_casters`), dark under the core and soft at
//!    the edge;
//! 2. a smoke column — a taller volume, its shadow stretched across the
//!    floor;
//! 3. a cube with its top edges rounded — Bevel on a selection;
//! 4. a block with one edge rounded — Bevel on a single edge;
//! 5. a sheet with its rim rolled under — Bevel on the open border;
//! 6. a flock — boids that started heading every way, lined up
//!    (separation, alignment, cohesion), each a dart along its heading;
//! 7. a splash — a block of fluid (SPH) dropped on the floor and spreading,
//!    coloured by its density;
//! 8. spaced dots — a clump of particles that pushed each other apart.
//!
//! Written to `out/geometry_nodes_interact.png`.
//!
//! ```bash
//! cargo run --release --example geometry_nodes_interact
//! ```

use threers::geometry_nodes::{
    modeling, nodes, particles, Domain, Field, Geometry, InputKind, VolumeLook,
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

fn f(src: &str) -> Field {
    Field::formula(src).unwrap()
}

/// What to place: a surface, or a volume with its shadow.
enum Item {
    Surface(Geometry),
    Volume(Geometry, VolumeLook),
}

fn cloud() -> Item {
    let d = f("clamp((0.55 - length(P * vec(1, 1.5, 1))) * 5 + (noise(P * 3) - 0.5) * 2.5, 0, 1)");
    let v = nodes::volume_cube(&d, Vector3::ONE * -0.8, Vector3::ONE * 0.8, 64).unwrap();
    Item::Volume(
        nodes::transform(&v, Vector3::new(0.0, 0.1, 0.0), Vector3::ZERO, Vector3::ONE),
        VolumeLook {
            density: 10.0,
            ..Default::default()
        },
    )
}

fn smoke_column() -> Item {
    let d = f("clamp((0.25 + y * 0.12 - length(vec(x + sin(y * 3) * 0.1, 0, z))) * 6 + (noise(P * 4) - 0.5) * 2, 0, 1)");
    let v = nodes::volume_cube(
        &d,
        Vector3::new(-0.6, -0.85, -0.6),
        Vector3::new(0.6, 0.9, 0.6),
        64,
    )
    .unwrap();
    Item::Volume(
        v,
        VolumeLook {
            color: Vector3::new(0.75, 0.78, 0.85),
            density: 8.0,
            ..Default::default()
        },
    )
}

fn rounded_top() -> Item {
    let top = Field::Position.y().gt(0.4f32);
    let g = modeling::bevel_edges(&nodes::mesh_cube(Vector3::ONE * 0.9), &top, 0.15, 5);
    Item::Surface(nodes::transform(
        &colored(&g, [0.85, 0.55, 0.3]),
        Vector3::new(0.0, -0.45, 0.0),
        Vector3::new(0.0, 0.5, 0.0),
        Vector3::ONE,
    ))
}

fn one_edge() -> Item {
    let block = nodes::mesh_cube(Vector3::new(1.0, 0.6, 0.6));
    let edge = Field::binary(
        threers::geometry_nodes::Binary::And,
        Field::Position.y().gt(0.25f32),
        Field::Position.z().gt(0.25f32),
    );
    let g = modeling::bevel_edges(&block, &edge, 0.25, 6);
    let colour = Field::switch(
        Field::attribute("bevel"),
        Field::vector(0.95, 0.85, 0.5),
        Field::vector(0.45, 0.55, 0.7),
    );
    let g = nodes::store_named_attribute(&g, Domain::Face, "color", &colour);
    Item::Surface(nodes::transform(
        &g,
        Vector3::new(0.0, -0.6, 0.0),
        Vector3::new(0.0, -0.5, 0.0),
        Vector3::ONE,
    ))
}

fn rolled_sheet() -> Item {
    let sheet = nodes::set_position(
        &nodes::mesh_grid(1.4, 1.0, 14, 10),
        &true.into(),
        None,
        &f("vec(0, sin(x * 3) * 0.08, 0)"),
    );
    let border = Field::input(InputKind::EdgeFaceCount).lt(2i32);
    let g = modeling::bevel_edges(&sheet, &border, 0.06, 4);
    Item::Surface(nodes::transform(
        &colored(&g, [0.7, 0.75, 0.8]),
        Vector3::new(0.0, -0.55, 0.0),
        Vector3::ZERO,
        Vector3::ONE,
    ))
}

fn flock() -> Item {
    let birds = nodes::points(
        140,
        &f("vec(rand(1) - 0.5, rand(2) * 0.6, rand(3) - 0.5) * 1.6"),
        &0.05.into(),
    );
    let mut birds = nodes::store_named_attribute(
        &birds,
        Domain::Point,
        "velocity",
        &Field::random_vector(-1.0, 1.0, 4),
    );
    let how = particles::Interaction::Flock {
        radius: 1.0,
        separation: 2.0,
        alignment: 3.0,
        cohesion: 0.5,
        max_speed: 1.0,
    };
    for _ in 0..100 {
        birds = particles::integrate(&particles::interact(&birds, &how, 0.04, &1.0.into()), 0.04);
    }
    // Centred where the flock went, each bird a dart along its heading.
    let c = birds
        .points
        .as_ref()
        .unwrap()
        .positions
        .iter()
        .fold(Vector3::ZERO, |a, p| a + *p)
        * (1.0 / 140.0);
    // Drawn smaller than it flew, the whole flock within its tile; any
    // stragglers that lost it dropped.
    let birds = nodes::transform(
        &nodes::transform(&birds, -c, Vector3::ZERO, Vector3::ONE),
        Vector3::ZERO,
        Vector3::ZERO,
        Vector3::ONE * 0.4,
    );
    let birds = nodes::delete_geometry(&birds, Domain::Point, &f("length(P) > 0.9"));
    let dart = nodes::transform(
        &nodes::cone(6, 0.0, 0.025, 0.1, true),
        Vector3::ZERO,
        Vector3::ZERO,
        Vector3::ONE,
    );
    let aimed = nodes::instance_on_points(
        &birds,
        &true.into(),
        &dart,
        &Field::align_to_normal(Field::attribute("velocity")),
        &Field::vector(1.0, 1.0, 1.0),
    );
    let g = colored(&nodes::realize_instances(&aimed), [0.25, 0.3, 0.4]);
    Item::Surface(nodes::transform(
        &g,
        Vector3::new(0.0, -0.2, 0.0),
        Vector3::ZERO,
        Vector3::ONE,
    ))
}

fn splash() -> Item {
    let block = nodes::points(
        500,
        &f("vec(rand(1) - 0.5, rand(2) + 0.2, rand(3) - 0.5) * vec(0.4, 0.6, 0.4)"),
        &0.03.into(),
    );
    let mut w = nodes::store_named_attribute(
        &block,
        Domain::Point,
        "velocity",
        &Field::vector(0.0, 0.0, 0.0),
    );
    let fluid = particles::Interaction::Fluid {
        radius: 0.1,
        rest_density: 4000.0,
        stiffness: 2.0,
        viscosity: 0.05,
    };
    let gravity = particles::Forces {
        gravity: Vector3::new(0.0, -9.8, 0.0),
        drag: 0.2,
        ..Default::default()
    };
    for _ in 0..90 {
        let pushed = particles::interact(
            &particles::apply_forces(&w, &gravity, 0.006, 0.0, &1.0.into()),
            &fluid,
            0.006,
            &1.0.into(),
        );
        w = particles::collide(
            &particles::integrate(&pushed, 0.006),
            Some(0.0),
            &Geometry::default(),
            0.1,
            0.3,
        );
    }
    let w = particles::interact(&w, &fluid, 0.0, &1.0.into());
    let dens = Field::attribute("density");
    let colour = Field::color_ramp(
        dens.mul(1.0 / 6000.0f32),
        vec![(0.0, [0.6, 0.85, 1.0, 1.0]), (1.0, [0.1, 0.3, 0.8, 1.0])],
    );
    let drop = nodes::ico_sphere(0.025, 1);
    let drops = nodes::instance_on_points(
        &w,
        &true.into(),
        &drop,
        &Field::vector(0.0, 0.0, 0.0),
        &Field::vector(1.0, 1.0, 1.0),
    );
    let drops = nodes::store_named_attribute(&drops, Domain::Instance, "color", &colour);
    Item::Surface(nodes::transform(
        &nodes::realize_instances(&drops),
        Vector3::new(0.0, -0.9, 0.0),
        Vector3::ZERO,
        Vector3::ONE,
    ))
}

fn spaced_dots() -> Item {
    let clump = nodes::points(
        160,
        &f("vec(rand(1) - 0.5, 0, rand(3) - 0.5) * 0.3"),
        &0.03.into(),
    );
    let mut p = nodes::store_named_attribute(
        &clump,
        Domain::Point,
        "velocity",
        &Field::vector(0.0, 0.0, 0.0),
    );
    let how = particles::Interaction::Repel {
        radius: 0.11,
        strength: 6.0,
    };
    for _ in 0..120 {
        p = particles::integrate(
            &particles::apply_forces(
                &particles::interact(&p, &how, 0.02, &1.0.into()),
                &particles::Forces {
                    drag: 3.0,
                    ..Default::default()
                },
                0.02,
                0.0,
                &1.0.into(),
            ),
            0.02,
        );
    }
    let dot = nodes::cylinder(10, 0.04, 0.04, true);
    let dots = nodes::instance_on_points(
        &p,
        &true.into(),
        &dot,
        &Field::vector(0.0, 0.0, 0.0),
        &Field::vector(1.0, 1.0, 1.0),
    );
    let g = colored(&nodes::realize_instances(&dots), [0.95, 0.6, 0.3]);
    Item::Surface(nodes::transform(
        &g,
        Vector3::new(0.0, -0.88, 0.0),
        Vector3::ZERO,
        Vector3::ONE,
    ))
}

fn main() {
    let builders: [fn() -> Item; 8] = [
        cloud,
        smoke_column,
        rounded_top,
        one_edge,
        rolled_sheet,
        flock,
        splash,
        spaced_dots,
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
        let at = Vector3::new(-3.3 + col as f32 * 2.2, 0.0, -1.2 + row as f32 * 2.4);
        match build() {
            Item::Surface(g) => {
                // Both sides, so open surfaces (the sheet) cast whole
                // shadows, not just where they curl under.
                let mut mat = standard(0xffffff, 0.55, 0.0);
                mat.side = 2;
                let mut o = Object3D::mesh(Mesh::new(g.to_buffer_geometry(), mat.into()));
                o.position = at;
                o.cast_shadow = true;
                o.receive_shadow = true;
                s.add(o);
            }
            Item::Volume(g, look) => {
                // The volume itself draws no shadow; its shells cast it.
                let mut o = Object3D::mesh(g.volume_mesh(&look).expect("a volume"));
                o.position = at;
                s.add(o);
                for shell in g.volume_shadow_casters(&look, 5) {
                    let mut c = Object3D::mesh(shell);
                    c.position = at;
                    c.cast_shadow = true;
                    s.add(c);
                }
            }
        }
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
    std::fs::write("out/geometry_nodes_interact.png", encode_png(W, H, &px)).unwrap();
    println!("wrote out/geometry_nodes_interact.png");
}
