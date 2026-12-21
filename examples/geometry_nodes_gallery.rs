//! Geometry nodes, one object per family of nodes, on a floor in two rows:
//!
//! 1. greebles — a cube's faces extruded individually by random amounts;
//! 2. a smooth blob — Subdivision Surface on a cube with a face extruded;
//! 3. spheres instanced on an icosphere's points, along its normals;
//! 4. a sphere wobbled by noise (Set Position with a Noise Texture field);
//! 5. a perforated shell — Delete Geometry on random faces, then
//!    Flip Faces inside;
//! 6. a capped tube along a quadratic Bézier (Curve to Mesh with Fill Caps);
//! 7. a city block — a grid's faces extruded up by random heights, the
//!    tops coloured;
//! 8. a filled star — a curve pushed in and out by Index, then Fill Curve.
//!
//! Written to `out/geometry_nodes_gallery.png`.
//!
//! ```bash
//! cargo run --release --example geometry_nodes_gallery
//! ```

use threers::geometry_nodes::{nodes, Binary, Domain, Field, Geometry};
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

fn greebles() -> Geometry {
    let cube = nodes::subdivide_mesh(&nodes::mesh_cube(Vector3::ONE), 2);
    // Each face out along its own normal by its own random amount.
    let offset = Field::Normal.mul(Field::random_float(0.02, 0.2, 3));
    colored(
        &nodes::extrude_mesh(&cube, &true.into(), Some(&offset), 1.0, true),
        [0.55, 0.58, 0.62],
    )
}

fn smooth_blob() -> Geometry {
    let cube = nodes::mesh_cube(Vector3::new(1.0, 1.0, 1.0));
    let top = Field::Normal.y().gt(0.5);
    let tall = nodes::extrude_mesh(&cube, &top, None, 0.8, false);
    let tall = nodes::extrude_mesh(&tall, &Field::attribute("top"), None, 0.5, false);
    let blob = nodes::subdivision_surface(&tall, 3);
    colored(
        &nodes::transform(
            &blob,
            Vector3::new(0.0, -0.3, 0.0),
            Vector3::ZERO,
            Vector3::ONE,
        ),
        [0.85, 0.35, 0.3],
    )
}

fn studded_ball() -> Geometry {
    let core = nodes::ico_sphere(0.5, 2);
    let stud = nodes::transform(
        &nodes::cone(12, 0.0, 0.06, 0.25, true),
        Vector3::new(0.0, 0.1, 0.0),
        Vector3::ZERO,
        Vector3::ONE,
    );
    let studs = nodes::instance_on_points(
        &core,
        &true.into(),
        &stud,
        &Field::align_to_normal(Field::Normal),
        &Field::vector(1.0, 1.0, 1.0),
    );

    nodes::join(&[
        colored(&core, [0.2, 0.45, 0.8]),
        colored(&nodes::realize_instances(&studs), [0.9, 0.85, 0.75]),
    ])
}

fn wobble() -> Geometry {
    let sphere = nodes::uv_sphere(64, 32, 0.6);
    let bump = Field::Normal.mul(Field::noise(Field::Position, 3.0).sub(0.5).mul(0.5));
    colored(
        &nodes::set_position(&sphere, &true.into(), None, &bump),
        [0.35, 0.7, 0.45],
    )
}

fn perforated() -> Geometry {
    let shell = nodes::ico_sphere(0.6, 3);
    let holes = nodes::delete_geometry(&shell, Domain::Face, &Field::random_bool(0.35, 8));
    // Both sides drawn: the inside as its own flipped copy, a little in.
    let inside = nodes::flip_faces(
        &nodes::transform(&holes, Vector3::ZERO, Vector3::ZERO, Vector3::ONE * 0.97),
        &true.into(),
    );
    nodes::join(&[
        colored(&holes, [0.9, 0.75, 0.3]),
        colored(&inside, [0.4, 0.2, 0.1]),
    ])
}

fn tube() -> Geometry {
    let path = nodes::quadratic_bezier(
        32,
        Vector3::new(-0.6, 0.0, 0.0),
        Vector3::new(0.0, 1.6, 0.0),
        Vector3::new(0.6, 0.0, 0.0),
    );
    let t = nodes::curve_to_mesh(&path, Some(&nodes::curve_circle(24, 0.12)), true);
    colored(
        &nodes::transform(
            &t,
            Vector3::new(0.0, -0.4, 0.0),
            Vector3::ZERO,
            Vector3::ONE,
        ),
        [0.6, 0.4, 0.8],
    )
}

fn city() -> Geometry {
    let grid = nodes::mesh_grid(1.4, 1.4, 6, 6);
    let blocks = nodes::delete_geometry(&grid, Domain::Face, &Field::random_bool(0.25, 4));
    let up = Field::combine(0.0.into(), Field::random_float(0.1, 0.9, 6), 0.0.into());
    let towers = nodes::extrude_mesh(&blocks, &true.into(), Some(&up), 1.0, true);
    let colour = Field::switch(
        Field::attribute("top"),
        Field::vector(0.95, 0.85, 0.5),
        Field::vector(0.45, 0.48, 0.55),
    );
    let shaded = nodes::store_named_attribute(&towers, Domain::Face, "color", &colour);
    nodes::transform(
        &shaded,
        Vector3::new(0.0, -0.5, 0.0),
        Vector3::ZERO,
        Vector3::ONE,
    )
}

fn star() -> Geometry {
    let ring = nodes::curve_circle(20, 0.6);
    // Every other point pulled in: Index modulo 2.
    let odd = Field::binary(Binary::Modulo, Field::Index, 2.into()).gt(0.5);
    let pulled = nodes::set_position(
        &ring,
        &odd,
        Some(&Field::Position.mul(0.45)),
        &Field::vector(0.0, 0.0, 0.0),
    );
    let flat = nodes::fill_curve(&pulled);
    // Stood up to face the camera, given a little thickness.
    let solid = nodes::extrude_mesh(&flat, &true.into(), None, 0.15, false);
    colored(
        &nodes::transform(
            &solid,
            Vector3::ZERO,
            Vector3::new(std::f32::consts::FRAC_PI_2, 0.0, 0.0),
            Vector3::ONE,
        ),
        [0.95, 0.75, 0.2],
    )
}

fn main() {
    let builders: [fn() -> Geometry; 8] = [
        greebles,
        smooth_blob,
        studded_ball,
        wobble,
        perforated,
        tube,
        city,
        star,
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
    std::fs::write("out/geometry_nodes_gallery.png", encode_png(W, H, &px)).unwrap();
    println!("wrote out/geometry_nodes_gallery.png");
}
