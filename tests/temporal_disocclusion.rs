//! Temporal AA's `disocclusion`: history dropped where last frame's depth
//! says the surface was hidden then.
//!
//! A grey pole before a fine black-and-white checker wall, the camera panning
//! so wall appears from behind the pole. The wall's neighbourhood spans black
//! to white, so the colour clip keeps the pole's grey as history there — a
//! ghost of the pole trailing across the wall. Each frame is scored against a
//! supersampled frame of its own; with `disocclusion` the ghost goes. A still
//! camera uncovers nothing, so there it must change nothing.
//!
//! Skipped when no GPU adapter is available.

use std::sync::Arc;
use threers::postprocessing::{EffectComposer, OutputPass, ParamValue, Pass, TemporalAaPass};
use threers::prelude::*;

const N: u32 = 128;

fn scene() -> Scene {
    const T: u32 = 64;
    let data: Vec<u8> = (0..T * T)
        .flat_map(|i| {
            let v = if (i % T / 2 + i / T / 2).is_multiple_of(2) {
                240
            } else {
                15
            };
            [v, v, v, 255]
        })
        .collect();
    let mut tex = Texture::new(T, T, TextureFormat::Rgba8UnormSrgb, data);
    tex.mag_filter = TextureFilter::Nearest;
    let mut wall_m = BasicMaterial::new(Color::WHITE);
    wall_m.map = Some(Arc::new(tex));
    let mut wall = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(6.0, 6.0),
        Material::Basic(wall_m),
    ));
    wall.position = Vector3::new(0.0, 0.0, -2.0);
    let pole = Object3D::mesh(Mesh::new(
        BoxGeometry::new(0.3, 4.0, 0.3),
        Material::Basic(BasicMaterial::new(Color::new(0.5, 0.5, 0.5))),
    ));
    let mut scene = Scene::new();
    scene.background = Color::BLACK;
    scene.add(wall);
    scene.add(pole);
    scene
}

fn camera(k: usize, pan: bool) -> PerspectiveCamera {
    let x = if pan { -0.6 + k as f32 * 0.06 } else { 0.0 };
    let mut c = PerspectiveCamera::new(50.0, 1.0, 0.1, 50.0);
    c.position = Vector3::new(x, 0.0, 3.0);
    c.look_at(Vector3::new(x, 0.0, 0.0));
    c
}

fn error(a: &[u8], b: &[u8]) -> f64 {
    a.iter()
        .zip(b)
        .map(|(x, y)| x.abs_diff(*y) as f64)
        .sum::<f64>()
        / a.len() as f64
}

/// Mean error over the last 12 of 20 frames, against each frame's own
/// supersampled reference.
fn run(disocclusion: bool, pan: bool) -> Option<f64> {
    let mut hr = HeadlessRenderer::builder().size(N, N).build().ok()?;
    let mut truth = HeadlessRenderer::builder()
        .size(N, N)
        .supersample(4)
        .build()
        .ok()?;
    truth.set_msaa(4);
    let mut s = scene();
    let mut st = scene();
    let mut c = EffectComposer::with_size(N, N);
    let mut p = TemporalAaPass::new(0, 0);
    p.set("staticScene", ParamValue::Bool(true));
    p.set("disocclusion", ParamValue::Bool(disocclusion));
    c.add_pass(p);
    c.add_pass(OutputPass::new());
    let mut sum = 0.0;
    for k in 0..20 {
        let cam = camera(k, pan);
        let px = hr.compose(&mut c, &mut s, &cam);
        if k >= 8 {
            truth.render_accumulated(&mut st, &cam, 16);
            let t = truth.read_rgba_resolved();
            if k == 19
                && let Ok(dir) = std::env::var("DIS_DUMP")
            {
                let tag = format!("{}-{}", if pan { "pan" } else { "still" }, disocclusion);
                std::fs::write(
                    format!("{dir}/{tag}.png"),
                    threers::utils::png::encode_png(N, N, &px),
                )
                .unwrap();
                std::fs::write(
                    format!("{dir}/{tag}-truth.png"),
                    threers::utils::png::encode_png(N, N, &t),
                )
                .unwrap();
            }
            sum += error(&px, &t) / 12.0;
        }
    }
    Some(sum)
}

#[test]
fn disocclusion_drops_the_ghost_of_what_moved_away() {
    let Some(off) = run(false, true) else { return };
    let on = run(true, true).unwrap();
    eprintln!("panning: disocclusion off {off:.3}, on {on:.3}");
    assert!(
        on < off,
        "dropping disoccluded history ({on:.3}) beats keeping it ({off:.3})"
    );
}

#[test]
fn disocclusion_changes_nothing_when_nothing_is_uncovered() {
    let Some(off) = run(false, false) else { return };
    let on = run(true, false).unwrap();
    eprintln!("still: disocclusion off {off:.3}, on {on:.3}");
    assert!(
        (on - off).abs() < 0.02 * off.max(0.1),
        "a still view is left alone: {on:.3} against {off:.3}"
    );
}
