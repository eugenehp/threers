//! `Antialias::Learned`: `TemporalAaPass` with the trained network steering
//! its resolve (`src/postprocessing/learned_taa`).
//!
//! Two scenes, each frame scored against a supersampled, accumulated
//! reference of itself: a box sliding across the frame (where history goes
//! stale) and a fan of sub-pixel wires under a slowly turning camera (where
//! one sample a pixel misses most). The network must run — its frames differ
//! from the hand-written resolve's, which they would match byte for byte had
//! it fallen back — and must come closer to the reference than that resolve.
//!
//! Skipped without a GPU adapter.

use threers::prelude::*;

const N: u32 = 128;
const FRAMES: usize = 24;

fn camera(k: usize) -> PerspectiveCamera {
    let a = k as f32 * 0.01;
    let mut c = PerspectiveCamera::new(50.0, 1.0, 0.1, 100.0);
    c.position = Vector3::new(a.sin() * 3.0, 0.2, a.cos() * 3.0);
    c.look_at(Vector3::ZERO);
    c
}

fn wires() -> Scene {
    let mut s = Scene::new();
    s.background = Color::BLACK;
    for i in 0..20 {
        let mut w = Object3D::mesh(Mesh::new(
            BoxGeometry::new(0.006, 3.0, 0.006),
            Material::Basic(BasicMaterial::new(Color::WHITE)),
        ));
        w.rotate_z(i as f32 * std::f32::consts::PI / 20.0);
        s.add(w);
    }
    s
}

fn sliding() -> (Scene, ObjectId) {
    let mut s = Scene::new();
    s.background = Color::new(0.1, 0.12, 0.16);
    let mut cube = Object3D::mesh(Mesh::new(
        BoxGeometry::new(0.8, 0.8, 0.8),
        Material::Basic(BasicMaterial::new(Color::new(0.9, 0.7, 0.3))),
    ));
    cube.rotate_z(0.3);
    let id = s.add(cube);
    (s, id)
}

fn error(a: &[u8], b: &[u8]) -> f64 {
    a.iter()
        .zip(b)
        .map(|(x, y)| x.abs_diff(*y) as f64)
        .sum::<f64>()
        / a.len() as f64
}

/// Mean error over the last 12 frames, and the last frame.
fn run(level: Antialias, moving_box: bool) -> Option<(f64, Vec<u8>)> {
    let mut hr = HeadlessRenderer::builder()
        .size(N, N)
        .antialias(level)
        .build()
        .ok()?;
    let mut truth = HeadlessRenderer::builder()
        .size(N, N)
        .antialias(Antialias::Custom {
            supersample: 4,
            msaa: 4,
            samples: 16,
        })
        .build()
        .ok()?;
    let (mut s, id) = if moving_box {
        sliding()
    } else {
        (wires(), ObjectId::default())
    };
    let (mut st, _) = if moving_box {
        sliding()
    } else {
        (wires(), ObjectId::default())
    };
    let (mut sum, mut last) = (0.0, Vec::new());
    for k in 0..FRAMES {
        let cam = if moving_box { camera(0) } else { camera(k) };
        if moving_box {
            let x = -0.6 + k as f32 * 0.05;
            s.arena.get_mut(id).unwrap().position.x = x;
            st.arena.get_mut(id).unwrap().position.x = x;
        }
        last = hr.render_antialiased(&mut s, &cam);
        if k >= FRAMES - 12 {
            sum += error(&last, &truth.render_antialiased(&mut st, &cam)) / 12.0;
        }
    }
    Some((sum, last))
}

#[test]
fn the_network_runs_and_beats_the_hand_written_resolve() {
    for (name, moving_box) in [("sliding box", true), ("turning wires", false)] {
        let Some((hand, hand_frame)) = run(Antialias::Temporal, moving_box) else {
            return;
        };
        let (learned, learned_frame) = run(Antialias::Learned, moving_box).unwrap();
        eprintln!("{name}: hand-written {hand:.3}, learned {learned:.3}");
        assert_ne!(
            hand_frame, learned_frame,
            "{name}: the network ran (not the fallback)"
        );
        assert!(
            learned < hand,
            "{name}: learned ({learned:.3}) beats hand-written ({hand:.3})"
        );
    }
}
