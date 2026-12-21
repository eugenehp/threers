//! `render_accumulated` replays its first sample's recorded main pass for the
//! rest, with only the jitter changed. The picture must be the one drawing
//! every sample in full gives, and frames it cannot replay must say so and
//! still come out the same.
//!
//! "The same" allows one thing. On Metal the full path does not agree with
//! *itself*: a jittered 2× supersampled frame differs from one process to the
//! next in one pixel by one 8-bit step about half the time (M4 Pro,
//! 2026-12) — same jitter, same draw order, no shadows needed; unjittered
//! frames, 1× frames and the same probe on Vulkan (Radeon 780M) are exact. So
//! a comparison passes with at most [`NOISE_PIXELS`] pixels off by one step.
//! A replay that got a uniform or the jitter wrong moves hundreds.
//!
//! Skipped when no GPU adapter is available.

use std::sync::Arc;
use threers::materials::TransparencyMode;
use threers::prelude::*;

const N: u32 = 96;

/// Pixels the full path flips run to run (see the module docs).
const NOISE_PIXELS: usize = 2;

/// Whether `a` and `b` agree up to the full path's own noise.
fn same_picture(a: &[u8], b: &[u8]) -> Result<(), String> {
    let (n, max) = (
        differing(a, b),
        a.iter()
            .zip(b)
            .map(|(x, y)| x.abs_diff(*y))
            .max()
            .unwrap_or(0),
    );
    if n <= NOISE_PIXELS && max <= 1 {
        Ok(())
    } else {
        Err(format!("{n} pixels differ, by up to {max}"))
    }
}

fn lit_scene(glass: Option<TransparencyMode>) -> Scene {
    let mut scene = Scene::new();
    scene.background = Color::from_hex(0x203040);
    scene.add_light(AmbientLight::new(Color::WHITE, 0.3));
    let mut sun = DirectionalLight::new(Color::WHITE, 2.0);
    sun.cast_shadow = true;
    scene.add_light(sun);
    let checks: Vec<u8> = (0..64 * 64)
        .flat_map(|i| {
            let v = if (i % 64 + i / 64) % 2 == 0 { 230 } else { 20 };
            [v, v / 2, 255 - v, 255]
        })
        .collect();
    let mut floor = PhysicalMaterial::new(Color::WHITE);
    floor.map = Some(Arc::new(Texture::new(
        64,
        64,
        TextureFormat::Rgba8UnormSrgb,
        checks,
    )));
    let mut ground = Object3D::mesh(Mesh::new(PlaneGeometry::new(6.0, 6.0), floor.into()));
    ground.rotate_x(-std::f32::consts::FRAC_PI_2);
    ground.position = Vector3::new(0.0, -0.6, 0.0);
    ground.receive_shadow = true;
    scene.add(ground);
    for i in 0..12 {
        let a = i as f32 * 0.52;
        let mut m = PhysicalMaterial::new(Color::from_hex(0xd08040));
        m.roughness = 0.2 + (i % 4) as f32 * 0.2;
        m.metalness = (i % 2) as f32;
        let mut o = Object3D::mesh(Mesh::new(SphereGeometry::new(0.25, 24, 12), m.into()));
        o.position = Vector3::new(a.cos() * 1.3, (a * 2.0).sin() * 0.3, a.sin() * 1.3);
        o.cast_shadow = true;
        scene.add(o);
    }
    if let Some(mode) = glass {
        let m = PhysicalMaterial::new(Color::WHITE)
            .with_transmission(1.0, 1.5, 0.5)
            .with_transparency(mode);
        scene.add(Object3D::mesh(Mesh::new(
            SphereGeometry::new(0.4, 24, 12),
            m.into(),
        )));
    }
    scene
}

fn perspective() -> PerspectiveCamera {
    let mut c = PerspectiveCamera::new(50.0, 1.0, 0.1, 50.0);
    c.position = Vector3::new(0.0, 2.0, 4.0);
    c.look_at(Vector3::ZERO);
    c
}

fn orthographic() -> OrthographicCamera {
    let mut c = OrthographicCamera::new(-2.0, 2.0, 2.0, -2.0, 0.1, 50.0);
    c.position = Vector3::new(0.0, 2.0, 4.0);
    c.look_at(Vector3::ZERO);
    c
}

/// The accumulated frame, and whether it was replayed.
fn accumulate(
    scene: &mut Scene,
    camera: &dyn Camera,
    supersample: u32,
    msaa: u32,
    replay: bool,
) -> Option<(Vec<u8>, bool)> {
    let mut hr = HeadlessRenderer::builder()
        .size(N, N)
        .supersample(supersample)
        .build()
        .ok()?;
    hr.set_msaa(msaa);
    hr.set_accumulation_replay(replay);
    hr.render_accumulated(scene, camera, 6);
    let px = hr.read_rgba_resolved();
    Some((px, hr.accumulation_replayed()))
}

fn differing(a: &[u8], b: &[u8]) -> usize {
    a.chunks(4).zip(b.chunks(4)).filter(|(x, y)| x != y).count()
}

#[test]
fn replay_matches_drawing_every_sample() {
    let cameras: [(&str, Box<dyn Camera>); 2] = [
        ("perspective", Box::new(perspective())),
        ("orthographic", Box::new(orthographic())),
    ];
    for (name, camera) in &cameras {
        for (ss, msaa) in [(1, 1), (1, 4), (2, 1), (2, 4)] {
            let mut scene = lit_scene(None);
            let Some((full, full_replayed)) = accumulate(&mut scene, &**camera, ss, msaa, false)
            else {
                return;
            };
            let (fast, replayed) = accumulate(&mut scene, &**camera, ss, msaa, true).unwrap();
            assert!(!full_replayed, "replay off draws every sample");
            assert!(
                replayed,
                "{name} ss {ss} msaa {msaa}: an opaque lit scene replays"
            );
            if let Err(e) = same_picture(&full, &fast) {
                panic!("{name} ss {ss} msaa {msaa}: replay changed the picture: {e}");
            }
        }
    }
}

/// The jitter actually moves on replayed samples: averaging them differs
/// from one unjittered draw along every edge.
#[test]
fn replayed_samples_are_jittered() {
    let mut scene = lit_scene(None);
    let camera = perspective();
    let Ok(mut hr) = HeadlessRenderer::builder().size(N, N).build() else {
        return;
    };
    hr.render(&mut scene, &camera);
    let single = hr.read_rgba();
    hr.render_accumulated(&mut scene, &camera, 6);
    assert!(hr.accumulation_replayed());
    let mean = hr.read_rgba();
    let changed = differing(&single, &mean);
    assert!(changed > 200, "accumulation softened {changed} pixels");
}

#[test]
fn frames_that_cannot_replay_fall_back() {
    let camera = perspective();
    for mode in [
        TransparencyMode::Oit,
        TransparencyMode::Refract,
        TransparencyMode::Blend,
    ] {
        let mut scene = lit_scene(Some(mode));
        let Some((full, _)) = accumulate(&mut scene, &camera, 1, 4, false) else {
            return;
        };
        let (fast, replayed) = accumulate(&mut scene, &camera, 1, 4, true).unwrap();
        assert!(!replayed, "{mode:?} glass is drawn in full every sample");
        if let Err(e) = same_picture(&full, &fast) {
            panic!("{mode:?}: the fallback changed the picture: {e}");
        }
    }
}

/// Blended transparency (no glass): its pass is recorded and replayed with
/// the main one, since under jitter the back-to-front order cannot change.
#[test]
fn blended_transparency_replays_too() {
    let camera = perspective();
    for msaa in [1, 4] {
        let mut scene = lit_scene(None);
        for i in 0..4 {
            let mut m = PhysicalMaterial::new(Color::from_hex(0x40c0ff));
            m.opacity = 0.5;
            m.transparent = Some(true);
            let mut o = Object3D::mesh(Mesh::new(SphereGeometry::new(0.35, 24, 12), m.into()));
            o.position = Vector3::new(-0.9 + i as f32 * 0.6, 0.4, 0.8);
            scene.add(o);
        }
        let Some((full, _)) = accumulate(&mut scene, &camera, 1, msaa, false) else {
            return;
        };
        let (fast, replayed) = accumulate(&mut scene, &camera, 1, msaa, true).unwrap();
        assert!(replayed, "msaa {msaa}: blended transparency replays");
        if let Err(e) = same_picture(&full, &fast) {
            panic!("msaa {msaa}: blended transparency replayed differs: {e}");
        }
    }
}
