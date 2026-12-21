//! Orbiting a large static scene: drawn in full each frame against
//! `set_frozen`, which draws from a recording of the first with only the
//! camera new.
//!
//! ```sh
//! cargo run --release --example frozen_orbit -- 5000 20000
//! ```
//!
//! A grid of shadow-casting boxes under a sun, 1920×1080 with 4× MSAA, the
//! camera going round it for 30 frames; ms a frame after the first, which
//! records. The `temporal` columns are `Antialias::Temporal`: drawn in full
//! it draws the scene twice a frame (the velocity prepass); frozen, it
//! replays the recording and takes its motion from depth.
use std::time::Instant;
use threers::prelude::*;

fn grid(n: usize) -> Scene {
    let mut s = Scene::new();
    s.background = Color::from_hex(0x101820);
    s.add_light(AmbientLight::new(Color::WHITE, 0.4));
    let mut sun = DirectionalLight::new(Color::WHITE, 2.0);
    sun.cast_shadow = true;
    s.add_light(sun);
    let side = (n as f32).sqrt().ceil() as usize;
    for i in 0..n {
        let mut m = PhysicalMaterial::new(Color::from_hex(0xd8dee9));
        m.roughness = 0.3 + (i % 7) as f32 * 0.1;
        let mut o = Object3D::mesh(Mesh::new(BoxGeometry::new(0.4, 0.4, 0.4), m.into()));
        let (x, z) = ((i % side) as f32, (i / side) as f32);
        o.position = Vector3::new(
            x - side as f32 / 2.0,
            (x * 0.7 + z).sin() * 0.3,
            z - side as f32 / 2.0,
        );
        o.cast_shadow = true;
        s.add(o);
    }
    s
}

fn camera(n: usize, k: usize) -> PerspectiveCamera {
    let r = (n as f32).sqrt() * 0.7;
    let a = k as f32 * 0.05;
    let mut c = PerspectiveCamera::new(45.0, 16.0 / 9.0, 0.1, 500.0);
    c.position = Vector3::new(a.sin() * r, r * 0.6, a.cos() * r);
    c.look_at(Vector3::ZERO);
    c
}

fn orbit(n: usize, frozen: bool, temporal: bool) -> f64 {
    let mut s = grid(n);
    let level = if temporal {
        Antialias::Temporal
    } else {
        Antialias::Fast
    };
    let mut hr = HeadlessRenderer::builder()
        .size(1920, 1080)
        .antialias(level)
        .build()
        .unwrap();
    hr.set_frozen(frozen);
    let mut frame = |hr: &mut HeadlessRenderer, k| {
        if temporal {
            let _ = hr.render_antialiased(&mut s, &camera(n, k));
        } else {
            hr.render(&mut s, &camera(n, k));
        }
    };
    frame(&mut hr, 0);
    let _ = hr.read_rgba();
    let t = Instant::now();
    for k in 1..=30 {
        frame(&mut hr, k);
    }
    let _ = hr.read_rgba();
    let ms = t.elapsed().as_secs_f64() * 1000.0 / 30.0;
    if frozen {
        assert!(
            hr.renderer().frames_replayed() >= 30,
            "every frame after the first replayed"
        );
    }
    ms
}

fn main() {
    let sizes: Vec<usize> = std::env::args()
        .skip(1)
        .filter_map(|a| a.parse().ok())
        .collect();
    let sizes = if sizes.is_empty() {
        vec![5000, 20000]
    } else {
        sizes
    };
    println!(
        "{:>8}{:>12}{:>12}{:>16}{:>16}   (ms a frame, 1920x1080)",
        "meshes", "full", "frozen", "temporal full", "temporal frozen"
    );
    for n in sizes {
        println!(
            "{n:>8}{:>12.1}{:>12.1}{:>16.1}{:>16.1}",
            orbit(n, false, false),
            orbit(n, true, false),
            orbit(n, false, true),
            orbit(n, true, true)
        );
    }
}
