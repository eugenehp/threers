//! Geometry nodes, round five — volumes drawn as volumes, UV unwrapping,
//! handle types, text as instances, and bakes — on a floor in two rows:
//!
//! 1. a cloud — a Volume Cube of noisy density, drawn by ray-marching
//!    (`Geometry::volume_mesh`): light absorbed through it, scattered from
//!    the sun with self-shadowing;
//! 2. a flame — points up a curve, wider as they rise, to a volume, drawn
//!    with emission;
//! 3. a smoke ring — points round a circle to a sparse volume, tinted;
//! 4. an unwrapped knot — a tube cut along one seam line, flattened by UV
//!    Unwrap (LSCM), a checker showing the map;
//! 5. a cube of packed islands — every edge a seam, each face its own
//!    island packed into the square, a checker on each;
//! 6. handle types — the same five control points as Bézier curves with
//!    Auto, Vector and Align handles;
//! 7. text as instances — "Ago" twice, one instance per character, filled
//!    and extruded in place, each character turned and raised by its line;
//! 8. a baked bounce — a ball simulated over 36 frames, baked, every third
//!    frame shown.
//!
//! Written to `out/geometry_nodes_baked.png`.
//!
//! ```bash
//! cargo run --release --example geometry_nodes_baked
//! ```

use std::sync::Arc;

use threers::geometry_nodes::{
    nodes, CurveType, Domain, Field, Geometry, HandleSide, HandleType, NodeTree, Unary, VolumeLook,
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

/// A checker of `cells` squares a side, for showing UV maps.
fn checker(cells: u32) -> Arc<Texture> {
    let size = cells * 16;
    let mut data = vec![0u8; (size * size * 4) as usize];
    for y in 0..size {
        for x in 0..size {
            let on = ((x / 16) + (y / 16)) % 2 == 0;
            let (r, g, b) = if on { (235, 225, 205) } else { (70, 110, 160) };
            let i = ((y * size + x) * 4) as usize;
            data[i..i + 4].copy_from_slice(&[r, g, b, 255]);
        }
    }
    let mut t = Texture::new(size, size, TextureFormat::Rgba8UnormSrgb, data);
    t.flip_y = false;
    Arc::new(t)
}

/// One object to place: geometry with its look.
enum Item {
    Surface(Geometry),
    Textured(Geometry),
    Volume(Geometry, VolumeLook),
}

fn cloud() -> Item {
    let ball = Field::unary(
        Unary::Length,
        Field::Position.mul(Field::vector(1.0, 1.5, 1.0)),
    );
    let puffs = Field::noise(Field::Position, 3.0).sub(0.5f32).mul(0.5f32);
    let d = ball
        .mul(-1.0f32)
        .add(0.55f32)
        .add(puffs)
        .mul(5.0f32)
        .clamp(0.0f32, 1.0f32);
    let v = nodes::volume_cube(&d, Vector3::ONE * -0.8, Vector3::ONE * 0.8, 72).unwrap();
    Item::Volume(
        v,
        VolumeLook {
            density: 10.0,
            ..Default::default()
        },
    )
}

fn flame() -> Item {
    let path = nodes::resample_curve(
        &nodes::quadratic_bezier(
            8,
            Vector3::new(0.0, -0.5, 0.0),
            Vector3::new(0.25, 0.2, 0.0),
            Vector3::new(-0.1, 0.95, 0.0),
        ),
        40,
    );
    let pts = nodes::curve_to_points(&path, 0);
    // Wide at the base, a point at the tip.
    let pts = nodes::store_named_attribute(
        &pts,
        Domain::Point,
        "radius",
        &Field::Index.mul(-1.0f32).add(40.0f32).mul(0.009f32),
    );
    let wobble = Field::noise(Field::Position, 4.0).sub(0.5f32).mul(0.12f32);
    let pts = nodes::set_position(
        &pts,
        &true.into(),
        None,
        &Field::combine(wobble.clone(), 0.0.into(), wobble),
    );
    let v = nodes::points_to_volume(&pts, 0.025, &Field::attribute("radius")).unwrap();
    Item::Volume(
        v,
        VolumeLook {
            color: Vector3::new(0.3, 0.1, 0.05),
            density: 6.0,
            emission: Vector3::new(9.0, 3.5, 0.8),
            ..Default::default()
        },
    )
}

fn smoke_ring() -> Item {
    let ring = nodes::curve_to_points(&nodes::curve_circle(48, 0.55), 0);
    let puff = Field::random_float(0.12, 0.2, 3);
    let lifted = nodes::set_position(
        &ring,
        &true.into(),
        None,
        &Field::combine(
            0.0.into(),
            Field::noise(Field::Position, 3.0).sub(0.5f32).mul(0.2f32),
            0.0.into(),
        ),
    );
    let v = nodes::points_to_volume(&lifted, 0.025, &puff).unwrap();
    let v = nodes::transform(
        &v,
        Vector3::new(0.0, -0.2, 0.0),
        Vector3::new(0.5, 0.0, 0.0),
        Vector3::ONE,
    );
    Item::Volume(
        v,
        VolumeLook {
            color: Vector3::new(0.55, 0.7, 0.95),
            density: 7.0,
            ..Default::default()
        },
    )
}

fn unwrapped_knot() -> Item {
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
        &10.into(),
    );
    let tube = nodes::curve_to_mesh(&smooth, Some(&nodes::curve_circle(12, 0.1)), false);
    // One seam along the tube — the edges joining each ring's first point
    // to the next ring's — and one ring across it, so it opens into a
    // strip. A point field read on edges is the mean of the two ends:
    // both ends chosen gives 1.
    let on_seam = Field::binary(
        threers::geometry_nodes::Binary::Or,
        Field::compare(
            threers::geometry_nodes::Compare::Equal,
            Field::binary(
                threers::geometry_nodes::Binary::Modulo,
                Field::Index,
                12.into(),
            ),
            0.into(),
        ),
        Field::Index.lt(12i32),
    );
    let uv = Field::uv_unwrap(true.into(), on_seam.gt(0.75f32), 0.01);
    Item::Textured(nodes::store_named_attribute(
        &tube,
        Domain::Corner,
        "uv",
        &uv,
    ))
}

fn packed_cube() -> Item {
    let cube = nodes::subdivide_mesh(&nodes::mesh_cube(Vector3::ONE * 0.9), 1);
    // Cut where faces meet at an angle: the cube's twelve edges.
    let seam = Field::input(threers::geometry_nodes::InputKind::EdgeAngleUnsigned).gt(0.5f32);
    let uv = Field::uv_unwrap(true.into(), seam, 0.02);
    let g = nodes::store_named_attribute(&cube, Domain::Corner, "uv", &uv);
    Item::Textured(nodes::transform(
        &g,
        Vector3::new(0.0, -0.35, 0.0),
        Vector3::new(0.0, 0.6, 0.0),
        Vector3::ONE,
    ))
}

fn handle_types() -> Item {
    let zig: Vec<Vector3> = (0..5)
        .map(|i| {
            Vector3::new(
                -0.6 + 0.3 * i as f32,
                if i % 2 == 1 { 0.35 } else { 0.0 },
                0.0,
            )
        })
        .collect();
    let base = Geometry::from_curves(threers::geometry_nodes::Curves::single(zig, false));
    let bez = nodes::set_spline_type(&base, &true.into(), CurveType::Bezier);
    let mut parts = Vec::new();
    for (k, (kind, rgb)) in [
        (HandleType::Auto, [0.95, 0.6, 0.3]),
        (HandleType::Vector, [0.4, 0.75, 0.95]),
        (HandleType::Align, [0.7, 0.9, 0.5]),
    ]
    .into_iter()
    .enumerate()
    {
        let mut c = nodes::set_handle_type(&bez, &true.into(), HandleSide::Both, kind);
        if kind == HandleType::Align {
            // Aligned handles pulled long on the middle point.
            c = nodes::set_handle_positions(
                &c,
                &Field::compare(
                    threers::geometry_nodes::Compare::Equal,
                    Field::Index,
                    2.into(),
                ),
                HandleSide::Right,
                None,
                &Field::vector(0.35, 0.0, 0.0),
            );
        }
        let tube = nodes::curve_to_mesh(&c, Some(&nodes::curve_circle(10, 0.035)), true);
        parts.push(colored(
            &nodes::transform(
                &tube,
                Vector3::new(0.0, -0.75 + 0.5 * k as f32, -0.2 + 0.2 * k as f32),
                Vector3::ZERO,
                Vector3::ONE,
            ),
            rgb,
        ));
    }
    Item::Surface(nodes::join(&parts))
}

fn text_instances() -> Item {
    let font = Font::parse(FONT).unwrap();
    let text = nodes::string_to_curve_instances(
        &font,
        "Ago\nAgo",
        &nodes::TextLayout {
            size: 0.5,
            align: 0.0,
            line_spacing: 1.3,
            ..Default::default()
        },
    );
    // Filled and extruded in place: still one instance per character.
    let solid = nodes::on_instances(&text, &|g| {
        let filled = nodes::fill_curve(g);
        let e = nodes::extrude_mesh(&filled, &true.into(), None, 0.12, false);
        nodes::store_named_attribute(
            &e,
            Domain::Face,
            "color",
            &Field::switch(
                Field::attribute("top"),
                Field::vector(0.97, 0.95, 0.9),
                Field::vector(0.85, 0.3, 0.35),
            ),
        )
    });
    // Each character turned a little by its index, the second line pushed
    // back.
    let turned = nodes::rotate_instances(
        &solid,
        &true.into(),
        &Field::combine(
            0.0.into(),
            Field::Index.mul(0.25f32).sub(0.6f32),
            0.0.into(),
        ),
        true,
    );
    let back = nodes::translate_instances(
        &turned,
        &true.into(),
        &Field::combine(
            0.0.into(),
            0.0.into(),
            Field::attribute("line").mul(-0.4f32),
        ),
        false,
    );
    Item::Surface(nodes::transform(
        &back,
        Vector3::new(0.0, 0.25, 0.1),
        Vector3::ZERO,
        Vector3::ONE,
    ))
}

/// A ball dropped from 1.4, bouncing: velocity in an attribute, gravity
/// each frame, a bounce off the floor losing a little.
const BOUNCE: &str = r#"{
  "groups": {
    "Fall": {
      "nodes": [
        {"id": "dt", "type": "Value", "inputs": {"Value": 0}},
        {"id": "v", "type": "NamedAttribute", "inputs": {"Name": "vy"}},
        {"id": "g", "type": "Math", "inputs": {"Operation": "Multiply", "A": {"group": "Delta Time"}, "B": -9.8}},
        {"id": "v2", "type": "Math", "inputs": {"Operation": "Add", "A": {"node": "v"}, "B": {"node": "g"}}},
        {"id": "dy", "type": "Math", "inputs": {"Operation": "Multiply", "A": {"node": "v2"}, "B": {"group": "Delta Time"}}},
        {"id": "off", "type": "CombineXYZ", "inputs": {"Y": {"node": "dy"}}},
        {"id": "moved", "type": "SetPosition", "inputs": {"Geometry": {"group": "Geometry"}, "Offset": {"node": "off"}}},
        {"id": "pos", "type": "Position"},
        {"id": "py", "type": "SeparateXYZ", "inputs": {"Vector": {"node": "pos"}}},
        {"id": "low", "type": "Compare", "inputs": {"Operation": "Less Than", "A": {"node": "py", "socket": "Y"}, "B": 0}},
        {"id": "falling", "type": "Compare", "inputs": {"Operation": "Less Than", "A": {"node": "v2"}, "B": 0}},
        {"id": "hit", "type": "BooleanMath", "inputs": {"Operation": "And", "A": {"node": "low"}, "B": {"node": "falling"}}},
        {"id": "bounced", "type": "Math", "inputs": {"Operation": "Multiply", "A": {"node": "v2"}, "B": -0.75}},
        {"id": "vnew", "type": "Switch", "inputs": {"Switch": {"node": "hit"}, "True": {"node": "bounced"}, "False": {"node": "v2"}}},
        {"id": "store", "type": "StoreNamedAttribute", "inputs": {"Geometry": {"node": "moved"}, "Name": "vy", "Value": {"node": "vnew"}}}
      ],
      "outputs": [{"name": "Geometry", "node": "store"}]
    }
  },
  "nodes": [
    {"id": "start", "type": "Points", "inputs": {"Count": 1, "Position": [0, 1.4, 0]}},
    {"id": "sim", "type": "Simulation", "inputs": {"Body": "Fall", "Geometry": {"node": "start"}}}
  ],
  "output": {"node": "sim"}
}"#;

fn baked_bounce() -> Item {
    let mut sim = NodeTree::from_json(BOUNCE).unwrap().simulator();
    let baked = sim.bake(36, 1.0 / 30.0).unwrap();
    // Every third frame, a ball at the point, older ones smaller and
    // paler, spread along x as if time ran sideways.
    let mut parts = Vec::new();
    for (k, f) in baked.frames.iter().enumerate().step_by(3) {
        let p = f.points.as_ref().unwrap().positions[0];
        let age = k as f32 / 35.0;
        let ball = nodes::transform(
            &nodes::ico_sphere(0.06 + 0.04 * age, 2),
            Vector3::new(-0.7 + 1.4 * age, p.y * 0.6 - 0.8, 0.0),
            Vector3::ZERO,
            Vector3::ONE,
        );
        parts.push(colored(
            &ball,
            [0.95 - 0.5 * age, 0.5 + 0.3 * age, 0.35 + 0.55 * age],
        ));
    }
    Item::Surface(nodes::join(&parts))
}

fn main() {
    let builders: [fn() -> Item; 8] = [
        cloud,
        flame,
        smoke_ring,
        unwrapped_knot,
        packed_cube,
        handle_types,
        text_instances,
        baked_bounce,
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
    let grid = checker(8);
    for (i, build) in builders.iter().enumerate() {
        let (col, row) = (i % 4, i / 4);
        let item = build();
        // A volume's box is no surface to cast a shadow: the shadow map
        // would draw the box, not the density.
        let casts = !matches!(item, Item::Volume(..));
        let mesh = match item {
            Item::Surface(g) => {
                Mesh::new(g.to_buffer_geometry(), standard(0xffffff, 0.55, 0.0).into())
            }
            Item::Textured(g) => {
                let mut m = standard(0xffffff, 0.6, 0.0);
                m.map = Some(grid.clone());
                Mesh::new(g.to_buffer_geometry(), m.into())
            }
            Item::Volume(g, look) => g.volume_mesh(&look).expect("a volume"),
        };
        let mut o = Object3D::mesh(mesh);
        o.position = Vector3::new(-3.3 + col as f32 * 2.2, 0.0, -1.2 + row as f32 * 2.4);
        o.cast_shadow = casts;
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
    std::fs::write("out/geometry_nodes_baked.png", encode_png(W, H, &px)).unwrap();
    println!("wrote out/geometry_nodes_baked.png");
}
