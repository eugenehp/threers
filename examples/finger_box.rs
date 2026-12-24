//! Finger-jointed laser-cut boxes, rendered headless to a PNG, with their cut
//! files beside it.
//!
//! The boards are slabs that overlap where they are to be joined; every
//! overlap is shared out as fingers, corners and halvings
//! ([`threers::geometries::finger_box`]), so the parts fit at any thickness.
//! On the left a square box with dividers and a lift-off lid, on the right
//! one with rounded corners, its wall one strip bent on a living hinge,
//! under an inset lid. The browser demo (`web/examples/finger-box.html`)
//! runs the same solver.
//!
//! ```text
//! cargo run --release --example finger_box   # out/finger_box.png, -square.svg, -rounded.svg
//! cargo run --release --example finger_box -- out/box.png
//! ```

use std::f32::consts::FRAC_PI_2;

use threers::geometries::finger_box::{
    cut_svgs, BoxPart, FingerBoxShape, Placement, SheetOptions, SlabGroup,
};
use threers::{
    encode_png, Color, DirectionalLight, EdgesGeometry, Euler, FingerBox, FingerBoxLid,
    HeadlessRenderer, HemisphereLight, LineBasicMaterial, LineSegments, Material, Mesh, Object3D,
    PerspectiveCamera, PlaneGeometry, Scene, StandardMaterial, Vector3,
};

fn main() {
    let out = std::env::args()
        .skip(1)
        .find(|a| !a.starts_with("--"))
        .unwrap_or_else(|| "out/finger_box.png".into());

    // Millimetres.
    let square = FingerBox {
        lid: FingerBoxLid::LiftOff {
            height: 24.0,
            clearance: 0.4,
        },
        rows: 1,
        columns: 2,
        handles: true,
        ..FingerBox::default()
    };
    let rounded = FingerBox {
        width: 130.0,
        depth: 100.0,
        height: 80.0,
        thickness: 3.0,
        shape: FingerBoxShape::Rounded { radius: 24.0 },
        lid: FingerBoxLid::Inset { clearance: 0.4 },
        notch: true,
        ..FingerBox::default()
    };

    let mut scene = Scene::new();
    scene.background = Color::new(0.08, 0.086, 0.106);
    for (name, design, x) in [("square", square, -100.0), ("rounded", rounded, 110.0)] {
        let solved = design.solve();
        for w in &solved.warnings {
            eprintln!("{name}: {w}");
        }
        for part in &solved.parts {
            add_part(&mut scene, part, x);
        }
        let svg = std::path::Path::new(&out).with_file_name(format!(
            "{}-{name}.svg",
            std::path::Path::new(&out)
                .file_stem()
                .map_or("finger_box".into(), |s| s.to_string_lossy())
        ));
        if let Some(dir) = svg.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        // One sheet, grown by half a 0.15 mm kerf, without labels.
        let sheet = &cut_svgs(&solved.parts, &SheetOptions::default(), false)[0];
        std::fs::write(&svg, sheet).expect("write svg");
        println!("wrote {} ({} parts)", svg.display(), solved.parts.len());
    }

    let mut ground = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(4000.0, 4000.0),
        StandardMaterial::new(Color::new(0.17, 0.18, 0.21))
            .with_roughness(0.95)
            .with_metalness(0.0)
            .into(),
    ));
    ground.quaternion = Euler::new(-FRAC_PI_2, 0.0, 0.0).to_quaternion();
    ground.receive_shadow = true;
    scene.add(ground);

    scene.add_light(HemisphereLight::new(
        Color::new(0.87, 0.91, 1.0),
        Color::new(0.23, 0.19, 0.15),
        0.9,
    ));
    let mut sun = Object3D::light({
        let mut l = DirectionalLight::new(Color::new(1.0, 0.95, 0.88), 2.4);
        l.cast_shadow = true;
        l.shadow.camera_size = 300.0;
        l.shadow.camera_near = 10.0;
        l.shadow.camera_far = 1400.0;
        l.shadow.map_size = 4096;
        l
    });
    sun.position = Vector3::new(260.0, 420.0, 180.0);
    scene.add(sun);

    let (w, h) = (1600u32, 1000u32);
    let mut renderer = match HeadlessRenderer::builder()
        .size(w, h)
        .supersample(2)
        .build()
    {
        Ok(r) => r,
        Err(e) => {
            eprintln!("headless renderer unavailable ({e}) — needs a GPU adapter.");
            std::process::exit(2);
        }
    };
    let (rw, rh) = renderer.render_size();
    let mut camera = PerspectiveCamera::new(30.0, w as f32 / h as f32, 5.0, 6000.0);
    camera.position = Vector3::new(60.0, 330.0, 520.0);
    camera.look_at(Vector3::new(0.0, 50.0, 0.0));
    scene.update_world();
    let rgba = renderer.render_to_rgba(&mut scene, &camera);
    if let Some(dir) = std::path::Path::new(&out).parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    std::fs::write(&out, encode_png(rw, rh, &rgba)).expect("write png");
    println!("wrote {out} ({rw}x{rh})");
}

/// A part in a wood tone per facing, so the fingers show where two boards
/// meet flush, its edges and hinge cuts drawn; the lid lifted clear and back.
fn add_part(scene: &mut Scene, part: &BoxPart, x: f32) {
    let shade = match part.place {
        Placement::Flat { normal, .. } => [0.9, 1.0, 1.08][normal],
        Placement::Wrapped(_) => 0.95,
    } as f32;
    let base = match part.group {
        SlabGroup::Body => [0.8, 0.64, 0.45],
        SlabGroup::Lid => [0.7, 0.5, 0.31],
        SlabGroup::Divider => [0.93, 0.86, 0.71],
    };
    let color = Color::new(base[0] * shade, base[1] * shade, (base[2] * shade).min(1.0));
    let lift = if part.group == SlabGroup::Lid {
        Vector3::new(x, 70.0, -40.0)
    } else {
        Vector3::new(x, 0.0, 0.0)
    };
    let line = |g, c: Color| {
        let mut o = Object3D::line_segments(LineSegments::new(
            g,
            Material::Line(LineBasicMaterial::new(c)),
        ));
        o.position = lift;
        o
    };
    let geometry = part.geometry();
    scene.add(line(
        EdgesGeometry::with_threshold_degrees(&geometry, 20.0),
        Color::new(0.29, 0.2, 0.13),
    ));
    if let Some(g) = part.lines_geometry() {
        scene.add(line(g, Color::new(0.22, 0.14, 0.08)));
    }
    let mut mesh = Object3D::mesh(Mesh::new(
        geometry,
        StandardMaterial::new(color)
            .with_roughness(0.7)
            .with_metalness(0.0)
            .into(),
    ));
    mesh.position = lift;
    mesh.cast_shadow = true;
    mesh.receive_shadow = true;
    scene.add(mesh);
}
