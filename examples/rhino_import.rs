//! Draws a Rhino `.3dm` file, and says what is in it.
//!
//! Without a file it draws a small one from the tests. Written to
//! `out/rhino_import.png`.
//!
//! ```bash
//! cargo run --release --example rhino_import --features three-dm -- part.3dm
//! ```

use threers::loaders::rhino::{RhinoFile, RhinoGeometry};
use threers::prelude::*;

const W: u32 = 1200;
const H: u32 = 900;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1);
    let path = path.unwrap_or_else(|| "tests/rhino_fixtures/shapes.8.3dm".into());
    let file = RhinoFile::parse(&std::fs::read(&path)?)?;
    println!("{path}: version {}", file.version);
    for o in &file.objects {
        let what = match &o.geometry {
            RhinoGeometry::Points(p) => format!("{} points", p.len()),
            RhinoGeometry::Curve(_) => "a curve".into(),
            RhinoGeometry::Surface(_) => "a surface".into(),
            RhinoGeometry::Brep(b) => format!("a solid or sheet of {} faces", b.faces.len()),
            RhinoGeometry::Mesh(_) => "a mesh".into(),
            RhinoGeometry::Block { .. } => "a block".into(),
            _ => "something else that is read".into(),
        };
        println!("  {:?} {what}", o.name);
    }
    for (what, times) in &file.skipped {
        println!("  not read: {what}, {times} times");
    }

    // How big it all is, from a rough look first.
    let mut rough = Scene::new();
    file.add_to(&mut rough, 1.0);
    let (lo, hi) = bounds(&mut rough);
    let size = (hi - lo).length().max(1e-6);

    let mut scene = Scene::new();
    scene.background = Color::from_hex(0xe9ecf0);
    let (root, failed) = file.add_to(&mut scene, size as f64 * 2e-4);
    if !failed.is_empty() {
        println!("  could not be drawn: {failed:?}");
    }
    // Rhino has z up.
    let group = scene.get_mut(root).ok_or("no group")?;
    group.set_rotation_from_axis_angle(Vector3::new(1.0, 0.0, 0.0), -std::f32::consts::FRAC_PI_2);
    scene.add_light(AmbientLight::new(Color::WHITE, 0.7));
    for (at, power) in [([1.0, 2.0, 1.5], 2.2), ([-2.0, 0.6, 0.4], 0.8)] {
        let mut light = Object3D::light(DirectionalLight::new(Color::WHITE, power));
        light.position = Vector3::new(at[0], at[1], at[2]);
        scene.add(light);
    }
    let (lo, hi) = bounds(&mut scene);
    let middle = (lo + hi) * 0.5;
    let mut camera = PerspectiveCamera::new(35.0, W as f32 / H as f32, size * 0.01, size * 10.0);
    camera.position = middle + Vector3::new(0.75, 0.6, 1.1) * size;
    camera.target = middle;

    let mut renderer = HeadlessRenderer::builder()
        .size(W, H)
        .supersample(2)
        .build()?;
    let px = renderer.render_to_rgba_resolved(&mut scene, &camera);
    std::fs::create_dir_all("out")?;
    std::fs::write("out/rhino_import.png", threers::encode_png(W, H, &px))?;
    println!("out/rhino_import.png");
    Ok(())
}

fn bounds(scene: &mut Scene) -> (Vector3, Vector3) {
    scene.update_world();
    let mut lo = Vector3::new(f32::MAX, f32::MAX, f32::MAX);
    let mut hi = lo * -1.0;
    scene.arena.traverse_visible(scene.root, &mut |_, o| {
        let geometry = match &o.kind {
            ObjectKind::Mesh(m) => &m.geometry,
            ObjectKind::LineSegments(l) => &l.geometry,
            ObjectKind::Points(p) => &p.geometry,
            _ => return,
        };
        for p in geometry.positions().into_iter().flatten() {
            let p = p.apply_matrix4(&o.matrix_world);
            lo = Vector3::new(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z));
            hi = Vector3::new(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z));
        }
    });
    (lo, hi)
}
