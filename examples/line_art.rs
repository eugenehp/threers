//! A line drawing of a scene: outlines, creases and the lines where parts
//! pass through each other, with what is hidden dashed.
//!
//! ```text
//! cargo run --release --example line_art
//! ```
//!
//! Writes `out/line_art.svg`. `LineRenderer` runs on the CPU, so this needs
//! no GPU and no window.

use threers::prelude::*;
use threers::renderers::{LineKind, LineOptions, LineRenderer, LineStyle, LineStyles};

/// A block with a shaft through it, a ring round the shaft, a ball sunk into
/// the block's corner and a knot beside it.
fn still_life() -> Scene {
    let paint: Material = BasicMaterial::new(Color::WHITE).into();
    let mut scene = Scene::new();
    let mut put = |geometry: BufferGeometry, at: Vector3, turn: fn(&mut Object3D)| {
        let mut o = Object3D::mesh(Mesh::new(geometry, paint.clone()));
        o.position = at;
        turn(&mut o);
        scene.add(o);
    };
    let tau = std::f32::consts::TAU;
    put(BoxGeometry::new(2.4, 1.2, 1.6), Vector3::ZERO, |_| {});
    // The shaft lies along x, and the ring stands on edge round it.
    put(
        CylinderGeometry::new(0.35, 0.35, 3.6, 48, 1, false, 0.0, tau),
        Vector3::ZERO,
        |o| {
            o.rotate_z(std::f32::consts::FRAC_PI_2);
        },
    );
    put(
        TorusGeometry::new(0.6, 0.12, 16, 64, tau),
        Vector3::new(1.5, 0.0, 0.0),
        |o| {
            o.rotate_y(std::f32::consts::FRAC_PI_2);
        },
    );
    put(
        SphereGeometry::new(0.55, 48, 32),
        Vector3::new(-1.2, 0.6, 0.8),
        |_| {},
    );
    put(
        TorusKnotGeometry::new(0.5, 0.16, 160, 16, 2, 3),
        Vector3::new(0.3, 1.5, -0.2),
        |_| {},
    );
    scene
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut scene = still_life();
    let (w, h) = (1200u32, 900u32);
    let mut camera = PerspectiveCamera::new(32.0, w as f32 / h as f32, 0.1, 100.0);
    camera.position = Vector3::new(4.6, 3.4, 6.2);
    camera.look_at(Vector3::new(0.1, 0.35, 0.0));

    let options = LineOptions {
        intersections: true,
        hidden: true,
        ..Default::default()
    };
    let started = std::time::Instant::now();
    let art = LineRenderer::new(w, h)
        .with_options(options)
        .render(&mut scene, &camera);

    // Each kind in its own ink: a heavy outline, thin creases, and the
    // lines where two parts meet in red.
    let ink = Color::from_hex(0x1b2a3a);
    let styles = LineStyles {
        silhouette: LineStyle::new(ink, 2.5),
        border: LineStyle::new(ink, 2.5),
        crease: LineStyle::new(ink, 1.1),
        intersection: LineStyle::new(Color::from_hex(0xc0392b), 1.6),
        hidden: LineStyle::new(Color::from_hex(0x9aa7b4), 0.8).dashed(5.0, 4.0),
        background: Some(Color::from_hex(0xfbf8f1)),
    };
    std::fs::create_dir_all("out")?;
    std::fs::write("out/line_art.svg", art.to_svg(&styles))?;

    println!(
        "{} strokes in {:.0} ms",
        art.strokes.len(),
        started.elapsed().as_secs_f32() * 1e3
    );
    for kind in LineKind::ALL {
        let length = art.length(kind);
        if length > 0.0 {
            println!("  {kind:?}: {length:.0} px");
        }
    }
    println!("  hidden: {:.0} px", art.hidden_length());
    println!("wrote out/line_art.svg");
    Ok(())
}
