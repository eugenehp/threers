//! Geometry nodes in the style of other procedural tools — one object
//! each, on a floor in two rows:
//!
//! 1. a gyroid ball (nTop) — a triply periodic minimal surface thickened,
//!    cut to a sphere, from a Formula through Field to SDF;
//! 2. a strut lattice (nTop, Grasshopper) — an icosphere's edges as rods,
//!    melted at the joints;
//! 3. a Volume Builder (Cinema 4D, Womp) — balls smooth-unioned onto a
//!    rounded box, a ball cut out;
//! 4. eroded hills (Gaea, World Machine) — ridged noise, thermal then
//!    hydraulic erosion, coloured by water flow and silt;
//! 5. terraces (Gaea) — ridged hills cut into soft shelves;
//! 6. a PCG forest (Unreal) — points on hills, pruned so none overlap,
//!    cleared round a boulder, trees and rocks spawned by weighted choice;
//! 7. a wrangle (Houdini) — a grid moved and coloured by VEX-like code;
//! 8. low-poly panels (Modo, Houdini) — a sphere Decimated, its faces
//!    Inset and raised, Smooth by Angle.
//!
//! Written to `out/geometry_nodes_studio.png`.
//!
//! ```bash
//! cargo run --release --example geometry_nodes_studio
//! ```

use threers::geometry_nodes::{
    expr, modeling, nodes, pcg, sdf, terrain, Domain, Field, Geometry, SdfOp, TextureKind,
    TextureOutput,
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

fn gyroid_ball() -> Geometry {
    let body = sdf::field_to_sdf(
        &f("max(abs(gyroid(P, 1.6)) - 0.035, sphere(P, 0.6))"),
        Vector3::ONE * -0.7,
        Vector3::ONE * 0.7,
        110,
        1.0,
        3,
    )
    .unwrap();
    let m = nodes::volume_to_mesh(&body, 0.0);
    let colour = f("vec(0.3 + 0.5 * (y + 0.6), 0.55, 0.9 - 0.4 * (y + 0.6))");
    nodes::transform(
        &nodes::store_named_attribute(&m, Domain::Point, "color", &colour),
        Vector3::new(0.0, -0.25, 0.0),
        Vector3::ZERO,
        Vector3::ONE,
    )
}

fn strut_lattice() -> Geometry {
    let frame = sdf::struts_to_sdf(&nodes::ico_sphere(0.6, 1), 0.06, 0.05, 0.02, 3).unwrap();
    let m = sdf::smooth(frame.volume.as_ref().unwrap(), 1);
    let m = nodes::volume_to_mesh(
        &Geometry {
            volume: Some(m),
            ..Default::default()
        },
        0.0,
    );
    nodes::transform(
        &colored(&m, [0.85, 0.8, 0.72]),
        Vector3::new(0.0, -0.25, 0.0),
        Vector3::ZERO,
        Vector3::ONE,
    )
}

fn volume_builder() -> Geometry {
    let vs = 0.025;
    let block = sdf::field_to_sdf(
        &f("box(P, vec(0.8, 0.5, 0.8)) - 0.06"),
        Vector3::ONE * -0.7,
        Vector3::ONE * 0.7,
        56,
        1.0,
        4,
    )
    .unwrap();
    let balls = nodes::points(3, &f("vec((i - 1) * 0.4, 0.3, 0)"), &0.22.into());
    let balls = sdf::points_to_sdf(&balls, &Field::attribute("radius"), vs, 4).unwrap();
    let hole = sdf::points_to_sdf(
        &nodes::points(1, &Field::vector(0.0, 0.0, 0.42), &0.25.into()),
        &0.25.into(),
        vs,
        4,
    )
    .unwrap();
    let melted = sdf::boolean(
        block.volume.as_ref().unwrap(),
        balls.volume.as_ref().unwrap(),
        SdfOp::Union,
        0.12,
    )
    .unwrap();
    let cut = sdf::boolean(
        &melted,
        hole.volume.as_ref().unwrap(),
        SdfOp::Difference,
        0.05,
    )
    .unwrap();
    let m = nodes::volume_to_mesh(
        &Geometry {
            volume: Some(cut),
            ..Default::default()
        },
        0.0,
    );
    nodes::transform(
        &colored(&m, [0.9, 0.5, 0.45]),
        Vector3::new(0.0, -0.45, 0.0),
        Vector3::ZERO,
        Vector3::ONE,
    )
}

fn hills(seed_offset: f32) -> Geometry {
    let grid = nodes::mesh_grid(1.7, 1.7, 90, 90);
    let ridge = Field::texture(
        TextureKind::Ridged,
        Field::Position.add(Field::vector(seed_offset, 0.0, 0.0)),
        0.9,
        0.0,
        TextureOutput::Fac,
    );
    nodes::set_position(
        &grid,
        &true.into(),
        None,
        &Field::combine(0.0.into(), ridge.mul(0.9f32), 0.0.into()),
    )
}

fn eroded() -> Geometry {
    let slumped = terrain::thermal_erosion(&hills(0.0), 30, 40f32.to_radians(), 0.4, &1.0.into());
    let washed = terrain::hydraulic_erosion(&slumped, 20000, 0.3, 0.3, 0.02, 7);
    // Rock where it is steep, silt where it was laid down, water where it
    // ran.
    let colour = f("mix(mix(vec(0.45, 0.4, 0.35), vec(0.35, 0.55, 0.3), clamp(ny * 3 - 1.8, 0, 1)), vec(0.85, 0.75, 0.55), clamp(@deposit * 60, 0, 1))");
    let coloured = nodes::store_named_attribute(&washed, Domain::Point, "color", &colour);
    let wet = f("mix(@color, vec(0.25, 0.45, 0.75), clamp(@flow * 3 - 1.8, 0, 1))");
    let g = nodes::store_named_attribute(&coloured, Domain::Point, "color", &wet);
    nodes::transform(
        &g,
        Vector3::new(0.0, -0.85, 0.0),
        Vector3::ZERO,
        Vector3::ONE,
    )
}

fn terraces() -> Geometry {
    let stepped = terrain::terrace(&hills(5.0), 7.0, 0.25, &1.0.into());
    let colour = f("mix(vec(0.75, 0.6, 0.4), vec(0.5, 0.65, 0.35), clamp(ny * 4 - 3, 0, 1))");
    let g = nodes::store_named_attribute(
        &modeling::smooth_by_angle(&stepped, 0.5),
        Domain::Point,
        "color",
        &colour,
    );
    nodes::transform(
        &g,
        Vector3::new(0.0, -0.85, 0.0),
        Vector3::ZERO,
        Vector3::ONE,
    )
}

fn pcg_forest() -> Geometry {
    let ground = nodes::set_position(
        &nodes::mesh_grid(1.7, 1.7, 40, 40),
        &true.into(),
        None,
        &f("vec(0, noise(P * 1.5) * 0.3, 0)"),
    );
    let boulder = nodes::transform(
        &nodes::ico_sphere(0.22, 2),
        Vector3::new(0.2, 0.15, 0.1),
        Vector3::ZERO,
        Vector3::new(1.2, 0.8, 1.0),
    );
    let pts = nodes::distribute_points_on_faces(&ground, 300.0, None, 3);
    let pts = pcg::density_filter(&pts, &f("noise(P * 3)"), 0.45, 1.0);
    let pts = pcg::difference(&pts, &boulder, 0.08);
    let pts = pcg::self_prune(&pts, &0.05.into(), &Field::random_float(0.0, 1.0, 1));
    let tree = nodes::join(&[
        colored(
            &nodes::transform(
                &nodes::cone(8, 0.0, 0.07, 0.22, true),
                Vector3::new(0.0, 0.15, 0.0),
                Vector3::ZERO,
                Vector3::ONE,
            ),
            [0.25, 0.5, 0.3],
        ),
        colored(
            &nodes::transform(
                &nodes::cylinder(6, 0.015, 0.06, true),
                Vector3::new(0.0, 0.03, 0.0),
                Vector3::ZERO,
                Vector3::ONE,
            ),
            [0.4, 0.28, 0.18],
        ),
    ]);
    let rock = colored(
        &nodes::transform(
            &nodes::ico_sphere(0.03, 1),
            Vector3::new(0.0, 0.01, 0.0),
            Vector3::ZERO,
            Vector3::new(1.3, 0.7, 1.0),
        ),
        [0.55, 0.53, 0.5],
    );
    let pool = nodes::geometry_to_instance(&[tree, rock]);
    let spawn = nodes::instance_on_points_pick(
        &pts,
        &true.into(),
        &pool,
        &pcg::weighted_index(&[4.0, 1.0], 5),
        &Field::random_vector(0.0, 0.0, 1).add(Field::combine(
            0.0.into(),
            Field::random_float(0.0, 6.0, 2),
            0.0.into(),
        )),
        &Field::random_vector(0.8, 1.3, 4),
    );
    let g = nodes::join(&[
        colored(&ground, [0.45, 0.6, 0.35]),
        colored(&boulder, [0.5, 0.48, 0.46]),
        nodes::realize_instances(&spawn),
    ]);
    nodes::transform(
        &g,
        Vector3::new(0.0, -0.85, 0.0),
        Vector3::ZERO,
        Vector3::ONE,
    )
}

fn wrangled() -> Geometry {
    let grid = nodes::mesh_grid(1.6, 1.6, 64, 64);
    let code = "
        // Ripples out from the middle, damped.
        r = length(vec(x, 0, z));
        @P.y = sin(r * 18) * 0.08 * exp(-r * 2);
        // Crests warm, troughs cool.
        t = clamp(@P.y * 8 + 0.5, 0, 1);
        @color = mix(vec(0.15, 0.3, 0.7), vec(0.95, 0.6, 0.3), t);
    ";
    let g = expr::wrangle(&grid, Domain::Point, code).unwrap();
    nodes::transform(
        &g,
        Vector3::new(0.0, -0.7, 0.0),
        Vector3::ZERO,
        Vector3::ONE,
    )
}

fn panels() -> Geometry {
    let low = modeling::decimate(&nodes::ico_sphere(0.6, 3), 0.12);
    let inset = modeling::inset(&low, &true.into(), 0.03, 0.03);
    let colour = Field::switch(
        Field::attribute("top"),
        Field::vector(0.92, 0.8, 0.35),
        Field::vector(0.2, 0.22, 0.28),
    );
    let g = nodes::store_named_attribute(
        &modeling::smooth_by_angle(&inset, 0.6),
        Domain::Face,
        "color",
        &colour,
    );
    nodes::transform(
        &g,
        Vector3::new(0.0, -0.25, 0.0),
        Vector3::ZERO,
        Vector3::ONE,
    )
}

fn main() {
    let builders: [fn() -> Geometry; 8] = [
        gyroid_ball,
        strut_lattice,
        volume_builder,
        eroded,
        terraces,
        pcg_forest,
        wrangled,
        panels,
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
    std::fs::write("out/geometry_nodes_studio.png", encode_png(W, H, &px)).unwrap();
    println!("wrote out/geometry_nodes_studio.png");
}
