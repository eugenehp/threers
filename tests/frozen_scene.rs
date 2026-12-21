//! `set_frozen`: a static scene drawn from a recording of its first frame,
//! with only the camera new.
//!
//! Orbiting the camera, every frame must be the picture drawing it in full
//! gives — up to Metal's own run-to-run noise (see `accumulation_replay.rs`)
//! — and must actually come from the recording. A scene the recording cannot
//! stand for (glass) draws in full and says so by replaying nothing. And the
//! promise is a promise: a change made while frozen is not seen until the
//! scene is frozen again.
//!
//! Skipped when no GPU adapter is available.

use std::sync::Arc;
use threers::materials::TransparencyMode;
use threers::prelude::*;

const N: u32 = 96;

fn scene(glass: bool) -> (Scene, ObjectId) {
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
    let mut first = None;
    for i in 0..12 {
        let a = i as f32 * 0.52;
        let mut m = PhysicalMaterial::new(Color::from_hex(0xd08040));
        m.roughness = 0.2 + (i % 4) as f32 * 0.2;
        m.metalness = (i % 2) as f32;
        let mut o = Object3D::mesh(Mesh::new(SphereGeometry::new(0.25, 24, 12), m.into()));
        o.position = Vector3::new(a.cos() * 1.3, (a * 2.0).sin() * 0.3, a.sin() * 1.3);
        o.cast_shadow = true;
        let id = scene.add(o);
        first.get_or_insert(id);
    }
    if glass {
        let m = PhysicalMaterial::new(Color::WHITE)
            .with_transmission(1.0, 1.5, 0.5)
            .with_transparency(TransparencyMode::Refract);
        scene.add(Object3D::mesh(Mesh::new(
            SphereGeometry::new(0.4, 24, 12),
            m.into(),
        )));
    }
    (scene, first.unwrap())
}

/// The camera `k` steps round the scene.
fn camera(k: usize) -> PerspectiveCamera {
    let a = k as f32 * 0.5;
    let mut c = PerspectiveCamera::new(50.0, 1.0, 0.1, 50.0);
    c.position = Vector3::new(a.sin() * 4.0, 2.0, a.cos() * 4.0);
    c.look_at(Vector3::ZERO);
    c
}

fn same_picture(a: &[u8], b: &[u8]) -> Result<(), String> {
    let n = a.chunks(4).zip(b.chunks(4)).filter(|(x, y)| x != y).count();
    let max = a
        .iter()
        .zip(b)
        .map(|(x, y)| x.abs_diff(*y))
        .max()
        .unwrap_or(0);
    if n <= 2 && max <= 1 {
        Ok(())
    } else {
        Err(format!("{n} pixels differ, by up to {max}"))
    }
}

fn renderer(msaa: u32) -> Option<HeadlessRenderer> {
    let mut hr = HeadlessRenderer::builder().size(N, N).build().ok()?;
    hr.set_msaa(msaa);
    Some(hr)
}

#[test]
fn an_orbit_from_the_recording_matches_drawing_in_full() {
    for msaa in [1, 4] {
        let Some(mut full) = renderer(msaa) else {
            return;
        };
        let mut frozen = renderer(msaa).unwrap();
        frozen.set_frozen(true);
        let (mut s_full, _) = scene(false);
        let (mut s_frozen, _) = scene(false);
        for k in 0..6 {
            let expected = full.render_to_rgba(&mut s_full, &camera(k));
            let got = frozen.render_to_rgba(&mut s_frozen, &camera(k));
            if let Err(e) = same_picture(&expected, &got) {
                panic!("msaa {msaa}, camera {k}: the frozen frame differs: {e}");
            }
        }
        // The first frame records; the other five replay.
        assert_eq!(
            frozen.renderer().frames_replayed(),
            5,
            "msaa {msaa}: replayed every later frame"
        );
        assert_eq!(full.renderer().frames_replayed(), 0);
    }
}

#[test]
fn a_frame_the_recording_cannot_stand_for_draws_in_full() {
    let Some(mut full) = renderer(4) else { return };
    let mut frozen = renderer(4).unwrap();
    frozen.set_frozen(true);
    let (mut s_full, _) = scene(true);
    let (mut s_frozen, _) = scene(true);
    for k in 0..3 {
        let expected = full.render_to_rgba(&mut s_full, &camera(k));
        let got = frozen.render_to_rgba(&mut s_frozen, &camera(k));
        if let Err(e) = same_picture(&expected, &got) {
            panic!("camera {k}: glass under set_frozen differs: {e}");
        }
    }
    assert_eq!(
        frozen.renderer().frames_replayed(),
        0,
        "glass is drawn in full every frame"
    );
}

#[test]
fn a_change_shows_once_the_scene_is_frozen_again() {
    let Some(mut hr) = renderer(1) else { return };
    let (mut s, id) = scene(false);
    hr.set_frozen(true);
    let before = hr.render_to_rgba(&mut s, &camera(1));
    s.arena.get_mut(id).unwrap().position.y += 1.0;
    let stale = hr.render_to_rgba(&mut s, &camera(1));
    assert!(
        same_picture(&before, &stale).is_ok(),
        "while frozen, the recording is drawn"
    );
    hr.set_frozen(true);
    let fresh = hr.render_to_rgba(&mut s, &camera(1));
    assert!(
        same_picture(&before, &fresh).is_err(),
        "frozen again, the moved sphere shows"
    );
}

fn mean_error(a: &[u8], b: &[u8]) -> f64 {
    a.iter()
        .zip(b)
        .map(|(x, y)| x.abs_diff(*y) as f64)
        .sum::<f64>()
        / a.len() as f64
}

/// A supersampled frame of `camera(k)`: what temporal AA converges toward.
fn reference(k: usize) -> Vec<u8> {
    let mut hr = HeadlessRenderer::builder()
        .size(N, N)
        .antialias(Antialias::Custom {
            supersample: 3,
            msaa: 4,
            samples: 1,
        })
        .build()
        .unwrap();
    let (mut s, _) = scene(false);
    hr.render_antialiased(&mut s, &camera(k))
}

/// `staticScene`: motion from depth stands in for the velocity prepass when
/// only the camera moves. Not to the byte — depth comes from this frame's
/// jittered draw, the prepass draws unjittered, so motion at depth edges
/// differs by a fraction of a pixel — so judged against a supersampled
/// reference of each frame: no worse than the prepass.
#[test]
fn depth_motion_does_as_well_as_the_velocity_prepass() {
    use threers::postprocessing::{EffectComposer, OutputPass, ParamValue, Pass, TemporalAaPass};
    let Some(mut a) = renderer(1) else { return };
    let mut b = renderer(1).unwrap();
    let (mut sa, _) = scene(false);
    let (mut sb, _) = scene(false);
    let mut ca = EffectComposer::with_size(N, N);
    let mut pa = TemporalAaPass::new(0, 0);
    pa.set("staticScene", ParamValue::Bool(true));
    ca.add_pass(pa);
    ca.add_pass(OutputPass::new());
    let mut cb = EffectComposer::with_size(N, N);
    cb.add_pass(TemporalAaPass::new(0, 0));
    cb.add_pass(OutputPass::new());
    let (mut ea, mut eb) = (0.0, 0.0);
    for k in 0..10 {
        let c = camera(k);
        let truth = reference(k);
        ea += mean_error(&a.compose(&mut ca, &mut sa, &c), &truth) / 10.0;
        eb += mean_error(&b.compose(&mut cb, &mut sb, &c), &truth) / 10.0;
    }
    eprintln!("against the reference: depth motion {ea:.3}, prepass {eb:.3}");
    assert!(
        ea <= eb * 1.05,
        "depth motion ({ea:.3}) is no worse than the prepass ({eb:.3})"
    );
}

/// Temporal AA on a frozen renderer: replayed, jittered (unjittered frames
/// would not converge toward the reference), and as good as drawing in full.
#[test]
fn temporal_on_a_frozen_scene_replays_and_converges() {
    let build = |frozen: bool| {
        let mut hr = HeadlessRenderer::builder()
            .size(N, N)
            .antialias(Antialias::Temporal)
            .build()
            .ok()?;
        hr.set_frozen(frozen);
        Some(hr)
    };
    let Some(mut full) = build(false) else { return };
    let mut frozen = build(true).unwrap();
    let (mut sf, _) = scene(false);
    let (mut sz, _) = scene(false);
    let (mut ef, mut ez) = (0.0, 0.0);
    for k in 0..10 {
        let c = camera(k);
        let truth = reference(k);
        ef += mean_error(&full.render_antialiased(&mut sf, &c), &truth) / 10.0;
        ez += mean_error(&frozen.render_antialiased(&mut sz, &c), &truth) / 10.0;
    }
    eprintln!("against the reference: frozen {ez:.3}, full {ef:.3}");
    assert!(
        frozen.renderer().frames_replayed() >= 9,
        "replayed: {}",
        frozen.renderer().frames_replayed()
    );
    assert!(
        ez <= ef * 1.05,
        "frozen Temporal ({ez:.3}) is as good as drawing in full ({ef:.3})"
    );
}

/// A jitter asked for while frozen (`set_jitter_override`, as the composer's
/// temporal passes ask) moves the replayed frame as it moves a full one.
#[test]
fn a_replayed_frame_takes_the_jitter_asked_for() {
    let Some(mut full) = renderer(1) else { return };
    let mut frozen = renderer(1).unwrap();
    frozen.set_frozen(true);
    let (mut sf, _) = scene(false);
    let (mut sz, _) = scene(false);
    let c = camera(2);
    let still = frozen.render_to_rgba(&mut sz, &c); // records
    for hr in [&mut full, &mut frozen] {
        hr.renderer().set_jitter_override(Some((0.4, -0.3)));
    }
    let expected = full.render_to_rgba(&mut sf, &c);
    let got = frozen.render_to_rgba(&mut sz, &c);
    assert_eq!(
        frozen.renderer().frames_replayed(),
        1,
        "the jittered frame was replayed"
    );
    if let Err(e) = same_picture(&expected, &got) {
        panic!("the replayed jittered frame differs from the full one: {e}");
    }
    assert!(
        same_picture(&still, &got).is_err(),
        "the jitter moved the frame"
    );
}
