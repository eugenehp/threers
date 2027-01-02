//! One set of parameters driving a scene, a camera and a node tree at once.
//!
//! A row of posts, a lid and a lamp. Only `open` is keyframed and only
//! `width` is a dimension; everything else is an expression over them: how
//! many posts fit the width (a geometry-nodes input), the lid's angle and
//! roughness, the lamp, and how far back the camera must stand. Four moments
//! side by side, the last with another `width`.
//!
//! Written to `out/params.png`, and the set itself to `out/params.json`.
//!
//! ```bash
//! cargo run --release --example params
//! ```

use threers::geometry_nodes::{GeometryNodesModifier, NodeTree};
use threers::params::{Ease, Keys, ParamLinks, Params};
use threers::prelude::*;

const W: u32 = 480;
const H: u32 = 400;

/// `Count` posts of `Radius`, from `Start` to `End`.
const POSTS: &str = r#"{
  "inputs": {"Start": [-1, 0, 0], "End": [1, 0, 0], "Radius": 0.06},
  "nodes": [
    {"id": "line", "type": "CurveLine", "inputs": {"Start": {"group": "Start"}, "End": {"group": "End"}}},
    {"id": "points", "type": "CurveToPoints", "inputs": {"Curve": {"node": "line"}, "Count": {"group": "Count"}}},
    {"id": "post", "type": "Cylinder", "inputs": {"Vertices": 32, "Radius": {"group": "Radius"}, "Depth": 0.8}},
    {"id": "posts", "type": "InstanceOnPoints", "inputs": {"Points": {"node": "points"}, "Instance": {"node": "post"}}},
    {"id": "out", "type": "RealizeInstances", "inputs": {"Geometry": {"node": "posts"}}}
  ],
  "output": {"node": "out"}
}"#;

fn named(name: &str, mut o: Object3D) -> Object3D {
    o.name = name.into();
    o.cast_shadow = true;
    o.receive_shadow = true;
    o
}

fn standard(hex: u32) -> Material {
    StandardMaterial::new(Color::from_hex(hex))
        .with_roughness(0.6)
        .into()
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut scene = Scene::new();
    scene.background = Color::from_hex(0x20242c);
    scene.add_light(AmbientLight::new(Color::WHITE, 0.5));
    let mut sun = named(
        "Sun",
        Object3D::light(DirectionalLight::new(Color::WHITE, 2.5)),
    );
    sun.position = Vector3::new(2.0, 5.0, 4.0);
    scene.add(sun);

    let slab = || BoxGeometry::new(1.0, 0.08, 1.0);
    scene.add(named(
        "Base",
        Object3D::mesh(Mesh::new(slab(), standard(0x8a93a3))),
    ));
    // The lid turns about its back edge, so it hangs from a hinge there.
    let mut hinge = named("Hinge", Object3D::group());
    hinge.position = Vector3::new(0.0, 0.88, -0.5);
    let hinge = scene.add(hinge);
    let mut lid = named("Lid", Object3D::mesh(Mesh::new(slab(), standard(0xe08a3c))));
    lid.position = Vector3::new(0.0, 0.0, 0.5);
    let lid = scene.arena.insert(lid);
    scene.arena.add_child(hinge, lid);
    let mut lamp = named(
        "Lamp",
        Object3D::light(PointLight::new(Color::from_hex(0xffc070), 1.0)),
    );
    lamp.position = Vector3::new(0.0, 0.45, 0.0);
    lamp.cast_shadow = false;
    scene.add(lamp);
    let mut posts = named(
        "Posts",
        Object3D::mesh(Mesh::new(
            BoxGeometry::new(1.0, 1.0, 1.0),
            standard(0xd8dde6),
        )),
    );
    posts.position = Vector3::new(0.0, 0.44, 0.35);
    let posts = scene.add(posts);
    let mut tree = GeometryNodesModifier::new(NodeTree::from_json(POSTS)?);

    let mut camera = PerspectiveCamera::new(40.0, W as f32 / H as f32, 0.1, 100.0);

    // What there is to set…
    let mut p = Params::new();
    p.set("width", 2.0)?;
    p.set_range("width", 0.5, 6.0)?;
    p.set_keys(
        "open",
        Keys::new()
            .eased(0.0, 0.0, Ease::Bezier(0.6, 0.0, 0.2, 1.0))
            .key(2.0, 1.0),
    )?;
    // …and what follows from it.
    p.set_expr("post.spacing", "0.3")?;
    p.set_expr("post.count", "floor((width - 0.2) / post.spacing) + 1")?;
    p.set_expr("post.span", "(post.count - 1) * post.spacing")?;
    p.set_expr("post.first", "vec(-post.span / 2, 0, 0)")?;
    p.set_expr("post.last", "vec(post.span / 2, 0, 0)")?;
    p.set_expr("lid.angle", "-open * radians(70)")?;
    p.set_expr("lid.roughness", "mix(0.7, 0.25, open)")?;
    p.set_expr("lamp.power", "6 * smoothstep(0.1, 0.8, open)")?;
    p.set_expr("camera.distance", "2.6 + width * 1.1")?;
    p.set_expr("camera.position", "vec(0.35, 0.45, 0.8) * camera.distance")?;

    // Where it goes: one set of links for each target.
    let mut to_scene = ParamLinks::new();
    to_scene
        .link("width", "Base.scale.x")
        .link("width", "Lid.scale.x")
        .link("lid.angle", "Hinge.rotation.x")
        .link("lid.roughness", "Lid.material.roughness")
        .link("lamp.power", "Lamp.intensity");
    let mut to_tree = ParamLinks::new();
    to_tree
        .link("post.count", "Count")
        .link("post.first", "Start")
        .link("post.last", "End");
    let mut to_camera = ParamLinks::new();
    to_camera.link("camera.position", "position");
    tree.set_input("Count", threers::geometry_nodes::Value::Int(1));
    camera.target = Vector3::new(0.0, 0.55, 0.0);

    let mut hr = HeadlessRenderer::builder()
        .size(W, H)
        .supersample(2)
        .build()?;
    let shots = [(0.0, 2.0), (1.0, 2.0), (2.0, 2.0), (2.0, 3.5)];
    let mut sheet = vec![255u8; (W * shots.len() as u32 * H * 4) as usize];
    for (n, (time, width)) in shots.into_iter().enumerate() {
        p.set("width", width)?;
        p.update(time)?;
        to_scene.apply(&p, &mut scene)?;
        to_camera.apply(&p, &mut camera)?;
        if to_tree.apply(&p, &mut tree)? > 0 {
            tree.apply(&mut scene, posts)?;
        }
        let show = |name: &str| p.number(name).unwrap_or(f64::NAN);
        println!(
            "t {time:.1}  width {width:.1}  posts {}  lid {:6.1}°  lamp {:.2}",
            show("post.count"),
            show("lid.angle").to_degrees(),
            show("lamp.power"),
        );
        let px = hr.render_to_rgba_resolved(&mut scene, &camera);
        let (row, stride) = (W as usize * 4, W as usize * 4 * shots.len());
        for y in 0..H as usize {
            sheet[y * stride + n * row..][..row].copy_from_slice(&px[y * row..][..row]);
        }
    }
    std::fs::create_dir_all("out")?;
    std::fs::write(
        "out/params.png",
        threers::encode_png(W * shots.len() as u32, H, &sheet),
    )?;
    std::fs::write("out/params.json", p.to_json())?;
    println!("out/params.png");
    Ok(())
}
