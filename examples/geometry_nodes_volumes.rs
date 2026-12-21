//! Geometry nodes with volumes, curve types, text and topology — one object
//! each, on a floor in two rows:
//!
//! 1. metaballs — points of different radii to a volume (Points to
//!    Volume), meshed where they merge (Volume to Mesh);
//! 2. a gyroid in a ball — a Volume Cube of a density field, meshed;
//! 3. bubbles in a jar — points scattered in a sphere's volume (Mesh to
//!    Volume, Distribute Points in Volume), a small sphere on each;
//! 4. a knot — eight points made a closed Catmull–Rom curve, swept;
//! 5. an arch — a Bézier segment, its handles pulled up (Set Handle
//!    Positions), swept with a growing radius;
//! 6. text — "Ago" (String to Curves), filled with its counters as holes,
//!    given depth;
//! 7. ridged terrain — noise hills coloured by Edge Angle, sharp ridges
//!    light;
//! 8. a garden — a tree, a bush and a rock made instances (Geometry to
//!    Instance), each point picking one at random (Pick Instance).
//!
//! Written to `out/geometry_nodes_volumes.png`.
//!
//! ```bash
//! cargo run --release --example geometry_nodes_volumes
//! ```

use threers::geometry_nodes::{
    nodes, Binary, CurveType, Domain, Field, Geometry, HandleSide, InputKind, Unary,
};
use threers::lights::Light;
use threers::loaders::typeface::Font;
use threers::postprocessing::{EffectComposer, OutputPass, RenderPass};
use threers::prelude::*;

const W: u32 = 1280;
const H: u32 = 640;
const FORMAT: threers::wgpu::TextureFormat = threers::wgpu::TextureFormat::Rgba8Unorm;
/// three.js's helvetiker, the glyphs "?Ago" only: enough for a word.
const FONT: &str = include_str!("../src/curves/shapes/testdata/helvetiker_subset.typeface.json");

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

fn metaballs() -> Geometry {
    // Seven points on a little spiral, each a different size.
    let at = Field::combine(
        Field::unary(Unary::Cos, Field::Index.mul(1.3f32)).mul(0.35f32),
        Field::Index.mul(0.15f32),
        Field::unary(Unary::Sin, Field::Index.mul(1.3f32)).mul(0.35f32),
    );
    let pts = nodes::points(7, &at, &Field::random_float(0.2, 0.34, 4));
    let vol = nodes::points_to_volume(&pts, 0.03, &Field::attribute("radius")).unwrap();
    // A low threshold lets neighbouring balls run together.
    let blob = nodes::volume_to_mesh(&vol, 0.3);
    let colour = Field::color_ramp(
        Field::Position.y().map_range(-0.3, 1.2, 0.0, 1.0),
        vec![(0.0, [0.95, 0.4, 0.3, 1.0]), (1.0, [0.98, 0.8, 0.35, 1.0])],
    );
    let g = nodes::store_named_attribute(&blob, Domain::Point, "color", &colour);
    nodes::transform(
        &g,
        Vector3::new(0.0, -0.55, 0.0),
        Vector3::ZERO,
        Vector3::ONE,
    )
}

fn gyroid() -> Geometry {
    let k = 9.0f32;
    let s = |f: Field| Field::unary(Unary::Sin, f.mul(k));
    let c = |f: Field| Field::unary(Unary::Cos, f.mul(k));
    let (x, y, z) = (
        Field::Position.x(),
        Field::Position.y(),
        Field::Position.z(),
    );
    let g = s(x.clone())
        .mul(c(y.clone()))
        .add(s(y).mul(c(z.clone())))
        .add(s(z).mul(c(x)));
    // Inside the sheet's band, inside a ball.
    let band = Field::unary(Unary::Abs, g).lt(0.45f32);
    let ball = Field::unary(Unary::Length, Field::Position).lt(0.62f32);
    let density = Field::binary(Binary::And, band, ball);
    let vol = nodes::volume_cube(&density, Vector3::ONE * -0.7, Vector3::ONE * 0.7, 90).unwrap();
    colored(&nodes::volume_to_mesh(&vol, 0.5), [0.35, 0.65, 0.85])
}

fn bubbles() -> Geometry {
    let jar = nodes::cylinder(40, 0.45, 1.3, true);
    let inside = nodes::mesh_to_volume(
        &nodes::transform(&jar, Vector3::ZERO, Vector3::ZERO, Vector3::ONE * 0.9),
        0.04,
    )
    .unwrap();
    let pts = nodes::distribute_points_in_volume(&inside, 140.0, 5, 0.5);
    let size = Field::random_float(0.4, 1.0, 2);
    let bubble = nodes::ico_sphere(0.05, 2);
    let all = nodes::realize_instances(&nodes::instance_on_points(
        &pts,
        &true.into(),
        &bubble,
        &Field::vector(0.0, 0.0, 0.0),
        &Field::combine(size.clone(), size.clone(), size),
    ));
    // The jar as a thin open shell around them: its side faces only.
    let glass = nodes::delete_geometry(&jar, Domain::Face, &Field::Normal.y().gt(0.9f32));
    let g = nodes::join(&[
        colored(&all, [0.55, 0.85, 0.95]),
        colored(&nodes::flip_faces(&glass, &true.into()), [0.85, 0.88, 0.9]),
    ]);
    nodes::transform(
        &g,
        Vector3::new(0.0, -0.2, 0.0),
        Vector3::ZERO,
        Vector3::ONE,
    )
}

fn knot() -> Geometry {
    // A trefoil's eight points, joined smoothly through each.
    let pts: Vec<Vector3> = (0..8)
        .map(|i| {
            let t = std::f32::consts::TAU * i as f32 / 8.0;
            Vector3::new(
                (t.sin() + 2.0 * (2.0 * t).sin()) * 0.2,
                (3.0 * t).sin() * -0.2,
                (t.cos() - 2.0 * (2.0 * t).cos()) * 0.2,
            )
        })
        .collect();
    let line = Geometry::from_curves(threers::geometry_nodes::Curves::single(pts, true));
    let smooth = nodes::set_spline_resolution(
        &nodes::set_spline_type(&line, &true.into(), CurveType::CatmullRom),
        &true.into(),
        &16.into(),
    );
    let tube = nodes::curve_to_mesh(&smooth, Some(&nodes::curve_circle(16, 0.08)), false);
    colored(&tube, [0.85, 0.55, 0.9])
}

fn arch() -> Geometry {
    let b = nodes::bezier_segment(
        32,
        Vector3::new(-0.6, 0.0, 0.0),
        Vector3::new(-0.6, 0.6, 0.0),
        Vector3::new(0.6, 0.6, 0.0),
        Vector3::new(0.6, 0.0, 0.0),
    );
    // Pull both inner handles higher.
    let pulled = nodes::set_handle_positions(
        &b,
        &Field::Index.lt(1i32),
        HandleSide::Right,
        None,
        &Field::vector(0.0, 0.7, 0.0),
    );
    let pulled = nodes::set_handle_positions(
        &pulled,
        &Field::Index.gt(0i32),
        HandleSide::Left,
        None,
        &Field::vector(0.0, 0.7, 0.0),
    );
    let thick = nodes::set_curve_radius(
        &pulled,
        &true.into(),
        &Field::input(InputKind::SplineFactor)
            .mul(2.0f32)
            .add(0.6f32),
    );
    let g = nodes::curve_to_mesh(&thick, Some(&nodes::curve_circle(20, 0.06)), true);
    colored(
        &nodes::transform(
            &g,
            Vector3::new(0.0, -0.85, 0.0),
            Vector3::ZERO,
            Vector3::ONE,
        ),
        [0.92, 0.72, 0.32],
    )
}

fn text() -> Geometry {
    let font = Font::parse(FONT).unwrap();
    let curves = nodes::string_to_curves(&font, "Ago", 0.6, 8);
    let flat = nodes::fill_curve(&curves);
    let solid = nodes::extrude_mesh(&flat, &true.into(), None, 0.15, false);
    let colour = Field::switch(
        Field::attribute("top"),
        Field::vector(0.95, 0.95, 0.92),
        Field::vector(0.8, 0.25, 0.3),
    );
    let g = nodes::store_named_attribute(&solid, Domain::Face, "color", &colour);
    // Centred on the plinth.
    let (_, min, max) = nodes::bounding_box(&g);
    nodes::transform(
        &g,
        Vector3::new(-(min.x + max.x) / 2.0, -0.5, 0.0),
        Vector3::ZERO,
        Vector3::ONE,
    )
}

fn terrain() -> Geometry {
    let grid = nodes::mesh_grid(1.6, 1.6, 40, 40);
    let h = Field::noise(Field::Position, 1.1).map_range(0.3, 0.75, 0.0, 0.45);
    let hills = nodes::set_position(
        &grid,
        &true.into(),
        None,
        &Field::combine(0.0.into(), h, 0.0.into()),
    );
    let sharp = Field::input(InputKind::EdgeAngleUnsigned).map_range(0.08, 0.3, 0.0, 1.0);
    let colour = Field::color_ramp(
        sharp,
        vec![
            (0.0, [0.25, 0.45, 0.25, 1.0]),
            (0.5, [0.55, 0.5, 0.4, 1.0]),
            (1.0, [0.95, 0.95, 0.95, 1.0]),
        ],
    );
    let g = nodes::store_named_attribute(&hills, Domain::Point, "color", &colour);
    let g = nodes::set_shade_smooth(&g, &true.into(), false);
    nodes::transform(
        &g,
        Vector3::new(0.0, -0.85, 0.0),
        Vector3::ZERO,
        Vector3::ONE,
    )
}

fn garden() -> Geometry {
    let tree = nodes::join(&[
        colored(
            &nodes::transform(
                &nodes::cone(10, 0.0, 0.14, 0.45, true),
                Vector3::new(0.0, 0.32, 0.0),
                Vector3::ZERO,
                Vector3::ONE,
            ),
            [0.25, 0.55, 0.3],
        ),
        colored(
            &nodes::transform(
                &nodes::cylinder(8, 0.03, 0.12, true),
                Vector3::new(0.0, 0.06, 0.0),
                Vector3::ZERO,
                Vector3::ONE,
            ),
            [0.45, 0.3, 0.2],
        ),
    ]);
    let bush = colored(
        &nodes::transform(
            &nodes::ico_sphere(0.1, 2),
            Vector3::new(0.0, 0.07, 0.0),
            Vector3::ZERO,
            Vector3::ONE,
        ),
        [0.4, 0.65, 0.3],
    );
    let rock = colored(
        &nodes::transform(
            &nodes::ico_sphere(0.07, 1),
            Vector3::new(0.0, 0.03, 0.0),
            Vector3::ZERO,
            Vector3::new(1.3, 0.7, 1.0),
        ),
        [0.55, 0.53, 0.5],
    );
    let pool = nodes::geometry_to_instance(&[tree, bush, rock]);
    let lawn = nodes::mesh_grid(1.5, 1.5, 2, 2);
    let pts = nodes::distribute_points_on_faces(&lawn, 18.0, None, 9);
    let pick = Field::random_float(0.0, 2.999, 4).map_range(0.0, 3.0, 0.0, 3.0);
    let pick = Field::unary(Unary::Floor, pick);
    let placed = nodes::instance_on_points_pick(
        &pts,
        &true.into(),
        &pool,
        &pick,
        &Field::random_vector(0.0, 0.0, 1).add(Field::combine(
            0.0.into(),
            Field::random_float(0.0, 6.0, 3),
            0.0.into(),
        )),
        &Field::vector(1.0, 1.0, 1.0),
    );
    let g = nodes::join(&[
        colored(&lawn, [0.35, 0.5, 0.3]),
        nodes::realize_instances(&placed),
    ]);
    nodes::transform(
        &g,
        Vector3::new(0.0, -0.85, 0.0),
        Vector3::ZERO,
        Vector3::ONE,
    )
}

fn main() {
    let builders: [fn() -> Geometry; 8] = [
        metaballs, gyroid, bubbles, knot, arch, text, terrain, garden,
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
    std::fs::write("out/geometry_nodes_volumes.png", encode_png(W, H, &px)).unwrap();
    println!("wrote out/geometry_nodes_volumes.png");
}
