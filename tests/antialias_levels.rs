//! `HeadlessBuilder::antialias`: each level delivers what it says, at the
//! output size, through the one call `render_antialiased`.
//!
//! Two scenes, each compared with a reference drawn at 4× supersampling, 4×
//! MSAA and 64 accumulated samples. A white box tilted against black has
//! only edge aliasing, which multisampling resolves: there each of Off, Fast
//! and High must sit closer to the reference than the one before. A
//! receding plane of one-texel checks has shading aliasing, which MSAA does
//! not touch and only more shading samples do: there Best must beat High.
//!
//! Best is *not* closer than High on the box. Its jitter is a box half a
//! render pixel wide on top of the supersample's Mitchell resolve, so it
//! draws an edge slightly softer, which reads as distance from a reference
//! with a different filter mix. That is a filter difference, not aliasing.
//!
//! Skipped when no GPU adapter is available.

use threers::postprocessing::PostAa;
use threers::prelude::*;

const N: u32 = 128;

fn checks() -> (Scene, PerspectiveCamera) {
    const T: u32 = 256;
    let data: Vec<u8> = (0..T * T)
        .flat_map(|i| {
            let v = if (i % T + i / T).is_multiple_of(2) {
                255
            } else {
                0
            };
            [v, v, v, 255]
        })
        .collect();
    let mut tex = Texture::new(T, T, TextureFormat::Rgba8UnormSrgb, data);
    tex.mag_filter = TextureFilter::Nearest;
    tex.min_filter = TextureFilter::Nearest;
    let mut material = BasicMaterial::new(Color::WHITE);
    material.map = Some(std::sync::Arc::new(tex));
    let mut plane = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(4.0, 4.0),
        Material::Basic(material),
    ));
    plane.rotate_x(-1.1);
    let mut scene = Scene::new();
    scene.background = Color::BLACK;
    scene.add(plane);
    let mut camera = PerspectiveCamera::new(50.0, 1.0, 0.1, 100.0);
    camera.position = Vector3::new(0.0, 0.0, 3.0);
    camera.look_at(Vector3::ZERO);
    (scene, camera)
}

fn box_edge() -> (Scene, PerspectiveCamera) {
    let mut scene = Scene::new();
    scene.background = Color::BLACK;
    let mut cube = Object3D::mesh(Mesh::new(
        BoxGeometry::new(1.2, 1.2, 1.2),
        Material::Basic(BasicMaterial::new(Color::WHITE)),
    ));
    cube.rotate_z(0.3);
    scene.add(cube);
    let mut camera = PerspectiveCamera::new(50.0, 1.0, 0.1, 100.0);
    camera.position = Vector3::new(0.0, 0.0, 3.0);
    camera.look_at(Vector3::ZERO);
    (scene, camera)
}

type Make = fn() -> (Scene, PerspectiveCamera);

/// The frame at `level`, and whether its last draw was multisampled.
fn frame(make: Make, level: Antialias) -> Option<(Vec<u8>, bool)> {
    let (mut scene, camera) = make();
    let mut hr = HeadlessRenderer::builder()
        .size(N, N)
        .antialias(level)
        .build()
        .ok()?;
    let px = hr.render_antialiased(&mut scene, &camera);
    Some((px, hr.renderer().last_frame_multisampled()))
}

fn reference(make: Make) -> Option<Vec<u8>> {
    let (mut scene, camera) = make();
    let mut hr = HeadlessRenderer::builder()
        .size(N, N)
        .supersample(4)
        .build()
        .ok()?;
    hr.set_msaa(4);
    hr.render_accumulated(&mut scene, &camera, 64);
    Some(hr.read_rgba_resolved())
}

/// Mean absolute difference of the red channel, in 8-bit steps.
fn error(a: &[u8], b: &[u8]) -> f64 {
    let sum: u64 = a
        .iter()
        .zip(b)
        .step_by(4)
        .map(|(x, y)| x.abs_diff(*y) as u64)
        .sum();
    sum as f64 / (a.len() / 4) as f64
}

/// `(level, error)` for every level, checking the readback size and that
/// multisampling engaged exactly when the level asks for it.
fn errors(make: Make) -> Option<Vec<(Antialias, f64)>> {
    let truth = reference(make)?;
    let mut out = Vec::new();
    for level in [
        Antialias::Off,
        Antialias::Fast,
        Antialias::High,
        Antialias::Best,
    ] {
        let (px, multisampled) = frame(make, level).expect("adapter found once already");
        assert_eq!(
            px.len(),
            (N * N * 4) as usize,
            "{level:?} reads back at the output size"
        );
        assert_eq!(
            multisampled,
            level != Antialias::Off,
            "{level:?} multisamples exactly when it should"
        );
        out.push((level, error(&px, &truth)));
    }
    eprintln!("{out:?}");
    Some(out)
}

#[test]
fn edges_improve_with_each_single_draw_level() {
    let Some(e) = errors(box_edge) else { return };
    let (off, fast, high, best) = (e[0].1, e[1].1, e[2].1, e[3].1);
    assert!(
        fast < off * 0.6,
        "MSAA resolves edges: {fast:.3} against {off:.3}"
    );
    assert!(
        high < fast * 0.6,
        "supersampling on top: {high:.3} against {fast:.3}"
    );
    assert!(
        best < fast,
        "Best stays well antialiased: {best:.3} against {fast:.3}"
    );
}

#[test]
fn accumulation_settles_shading_aliasing() {
    let Some(e) = errors(checks) else { return };
    let (high, best) = (e[2].1, e[3].1);
    assert!(
        best < high * 0.8,
        "Best resolves sub-pixel texture: {best:.3} against {high:.3}"
    );
}

fn filtered(make: Make, level: Antialias, post: PostAa) -> Option<Vec<u8>> {
    let (mut scene, camera) = make();
    let mut hr = HeadlessRenderer::builder()
        .size(N, N)
        .antialias(level)
        .post_aa(post)
        .build()
        .ok()?;
    Some(hr.render_antialiased(&mut scene, &camera))
}

#[test]
fn post_filters_soften_hard_edges() {
    let Some(truth) = reference(box_edge) else {
        return;
    };
    let off = filtered(box_edge, Antialias::Off, PostAa::None).unwrap();
    let e_off = error(&off, &truth);
    for post in [PostAa::Fxaa, PostAa::Smaa, PostAa::Cmaa2] {
        let px = filtered(box_edge, Antialias::Off, post).unwrap();
        let e = error(&px, &truth);
        eprintln!("{post:?}: {e:.3} against {e_off:.3} unfiltered");
        assert!(
            e < e_off * 0.85,
            "{post:?} softens the edge: {e:.3} against {e_off:.3}"
        );
        // Flat areas come back byte for byte: the centre of the box and a
        // corner of the background.
        for (x, y) in [(N / 2, N / 2), (2, 2)] {
            let i = ((y * N + x) * 4) as usize;
            assert_eq!(
                px[i..i + 4],
                off[i..i + 4],
                "{post:?} leaves ({x}, {y}) alone"
            );
        }
    }
}

/// The filter runs on the frame the readback returns — after the
/// supersample resolve, not on a target the resolve then overwrites.
#[test]
fn post_filters_reach_the_resolved_frame() {
    let Some(plain) = filtered(box_edge, Antialias::High, PostAa::None) else {
        return;
    };
    let fxaa = filtered(box_edge, Antialias::High, PostAa::Fxaa).unwrap();
    assert_eq!(fxaa.len(), plain.len(), "read back at the output size");
    let changed = fxaa
        .chunks(4)
        .zip(plain.chunks(4))
        .filter(|(a, b)| a != b)
        .count();
    assert!(
        changed > 50,
        "FXAA changed {changed} pixels of the resolved frame"
    );
}

/// High renders at 3× where the frame fits the memory budget, and 2× where
/// it does not.
#[test]
fn high_supersamples_three_times_when_memory_allows() {
    let build = |budget: u64| {
        HeadlessRenderer::builder()
            .size(N, N)
            .antialias(Antialias::High)
            .antialias_memory(budget)
            .build()
            .ok()
    };
    let Some(roomy) = build(threers::DEFAULT_ANTIALIAS_MEMORY) else {
        return;
    };
    assert_eq!(roomy.render_size(), (3 * N, 3 * N));
    // 3× of N² at 40 bytes a pixel is 5.9 MB here; give it less.
    let tight = build(4 << 20).unwrap();
    assert_eq!(tight.render_size(), (2 * N, 2 * N));
}

/// The default budget's arithmetic, checked where it decides: 1440p fits 3×,
/// 4K does not. (No GPU needed to know the sizes; the device only caps them.)
#[test]
fn default_budget_takes_1440p_to_three_and_4k_to_two() {
    let bytes = |w: u64, h: u64, ss: u64| w * h * ss * ss * 40;
    assert!(bytes(2560, 1440, 3) <= threers::DEFAULT_ANTIALIAS_MEMORY);
    assert!(bytes(3840, 2160, 3) > threers::DEFAULT_ANTIALIAS_MEMORY);
}

#[test]
fn a_later_supersample_overrides_the_level() {
    let Ok(hr) = HeadlessRenderer::builder()
        .size(N, N)
        .antialias(Antialias::High)
        .supersample(1)
        .build()
    else {
        return;
    };
    assert_eq!(hr.render_size(), (N, N));
}

// ---- the levels drawn by post-processing passes ----

fn frames(make: Make, level: Antialias, n: usize) -> Option<Vec<u8>> {
    let (mut scene, camera) = make();
    let mut hr = HeadlessRenderer::builder()
        .size(N, N)
        .antialias(level)
        .build()
        .ok()?;
    let mut px = Vec::new();
    for _ in 0..n {
        px = hr.render_antialiased(&mut scene, &camera);
    }
    Some(px)
}

/// One unjittered SSAA sample is the plain frame: the composer route keeps
/// the colours the ordinary one has.
#[test]
fn ssaa_level_zero_is_the_plain_frame() {
    for make in [box_edge as Make, checks] {
        let Some(plain) = frames(make, Antialias::Off, 1) else {
            return;
        };
        let ssaa = frames(make, Antialias::Ssaa { level: 0 }, 1).unwrap();
        assert_eq!(ssaa.len(), plain.len());
        let worst = ssaa
            .iter()
            .zip(&plain)
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap();
        assert!(
            worst <= 1,
            "SSAA level 0 differs from the plain frame by {worst}"
        );
    }
}

#[test]
fn ssaa_and_taa_resolve_aliasing() {
    let Some(truth) = reference(checks) else {
        return;
    };
    let off = error(&frames(checks, Antialias::Off, 1).unwrap(), &truth);
    let ssaa = error(
        &frames(checks, Antialias::Ssaa { level: 4 }, 1).unwrap(),
        &truth,
    );
    let taa_once = error(&frames(checks, Antialias::Taa, 1).unwrap(), &truth);
    let taa_many = error(&frames(checks, Antialias::Taa, 40).unwrap(), &truth);
    eprintln!(
        "checks: off {off:.2}, ssaa16 {ssaa:.2}, taa x1 {taa_once:.2}, taa x40 {taa_many:.2}"
    );
    assert!(ssaa < off * 0.5, "SSAA level 4: {ssaa:.2} against {off:.2}");
    assert!(
        taa_many < taa_once * 0.8,
        "TAA accumulates: {taa_many:.2} after 40, {taa_once:.2} after 1"
    );
    let temporal = error(&frames(checks, Antialias::Temporal, 16).unwrap(), &truth);
    eprintln!("checks: temporal x16 {temporal:.2}");
    assert!(
        temporal < off * 0.7,
        "Temporal settles on a still view: {temporal:.2} against {off:.2}"
    );
}

/// A box sliding across the frame. Each frame is compared with a reference
/// of that frame alone: Temporal follows the motion; TAA's accumulation
/// does not, and smears.
#[test]
fn temporal_follows_motion() {
    let (_, camera) = box_edge();
    let mut scene = Scene::new();
    scene.background = Color::BLACK;
    let mut cube = Object3D::mesh(Mesh::new(
        BoxGeometry::new(0.8, 0.8, 0.8),
        Material::Basic(BasicMaterial::new(Color::WHITE)),
    ));
    cube.rotate_z(0.3);
    let id = scene.add(cube);
    let mut levels: Vec<(Antialias, Option<HeadlessRenderer>)> =
        [Antialias::Off, Antialias::Taa, Antialias::Temporal]
            .into_iter()
            .map(|l| {
                (
                    l,
                    HeadlessRenderer::builder()
                        .size(N, N)
                        .antialias(l)
                        .build()
                        .ok(),
                )
            })
            .collect();
    if levels[0].1.is_none() {
        return;
    }
    let Ok(mut truth_hr) = HeadlessRenderer::builder()
        .size(N, N)
        .supersample(4)
        .build()
    else {
        return;
    };
    truth_hr.set_msaa(4);
    let mut errs = vec![0.0; levels.len()];
    for f in 0..24 {
        scene.arena.get_mut(id).unwrap().position.x = -0.6 + f as f32 * 0.05;
        truth_hr.render_accumulated(&mut scene, &camera, 16);
        let truth = truth_hr.read_rgba_resolved();
        for (k, (_, hr)) in levels.iter_mut().enumerate() {
            let px = hr.as_mut().unwrap().render_antialiased(&mut scene, &camera);
            if f >= 8 {
                errs[k] += error(&px, &truth) / 16.0;
            }
        }
    }
    let (off, taa, temporal) = (errs[0], errs[1], errs[2]);
    eprintln!("moving: off {off:.2}, taa {taa:.2}, temporal {temporal:.2}");
    assert!(
        temporal < off,
        "Temporal beats no AA while moving: {temporal:.2} against {off:.2}"
    );
    assert!(
        taa > temporal * 2.0,
        "TAA smears what moves: {taa:.2} against {temporal:.2}"
    );
}

/// Half the resolution each way, rebuilt over 16 frames: closer to the
/// reference than a full-size frame drawn without antialiasing, at a quarter
/// of the pixels drawn.
#[test]
fn temporal_upscale_rebuilds_a_still_view() {
    let Some(truth) = reference(checks) else {
        return;
    };
    let off = error(&frames(checks, Antialias::Off, 1).unwrap(), &truth);
    let up = frames(checks, Antialias::TemporalUpscale { scale: 0.5 }, 16).unwrap();
    assert_eq!(up.len(), (N * N * 4) as usize, "at the output size");
    let e = error(&up, &truth);
    eprintln!("checks: off {off:.2}, temporal upscale 0.5 x16 {e:.2}");
    assert!(
        e < off,
        "temporal upscale ({e:.2}) beats the full-size frame without AA ({off:.2})"
    );
}

/// CMAA2 is conservative: on a plane of fine checks, where nearly every
/// pixel is an edge to a luma test, it moves pixels far less than FXAA, which
/// blurs along all of them. (It touches about as many: each candidate pixel
/// goes through Intel's packed R11G11B10 colour, which can move a value by a
/// step even with no blend — so count how far, not how many.)
#[test]
fn cmaa2_leaves_texture_detail_that_fxaa_blurs() {
    let Some(off) = filtered(checks, Antialias::Off, PostAa::None) else {
        return;
    };
    let moved = |post| {
        let px = filtered(checks, Antialias::Off, post).unwrap();
        error(&px, &off)
    };
    let (fxaa, cmaa2) = (moved(PostAa::Fxaa), moved(PostAa::Cmaa2));
    eprintln!("mean change on the checks: FXAA {fxaa:.2}, CMAA2 {cmaa2:.2}");
    assert!(cmaa2 > 0.0, "CMAA2 did something");
    assert!(
        cmaa2 * 2.0 < fxaa,
        "CMAA2 ({cmaa2:.2}) moves pixels well under half as far as FXAA ({fxaa:.2})"
    );
}

/// SMAA T2x: on a still edge, the second sub-pixel position adds coverage
/// SMAA 1x cannot invent; on a moving box, its history follows the motion.
#[test]
fn smaa_t2x_beats_smaa_and_follows_motion() {
    let Some(truth) = reference(box_edge) else {
        return;
    };
    let smaa = error(
        &filtered(box_edge, Antialias::Off, PostAa::Smaa).unwrap(),
        &truth,
    );
    let t2x = error(&frames(box_edge, Antialias::SmaaT2x, 8).unwrap(), &truth);
    eprintln!("edge: SMAA 1x {smaa:.3}, SMAA T2x {t2x:.3}");
    assert!(
        t2x < smaa,
        "T2x ({t2x:.3}) beats SMAA 1x ({smaa:.3}) on a still edge"
    );

    let (_, camera) = box_edge();
    let mut scene = Scene::new();
    scene.background = Color::BLACK;
    let mut cube = Object3D::mesh(Mesh::new(
        BoxGeometry::new(0.8, 0.8, 0.8),
        Material::Basic(BasicMaterial::new(Color::WHITE)),
    ));
    cube.rotate_z(0.3);
    let id = scene.add(cube);
    let mut levels: Vec<HeadlessRenderer> = [Antialias::Off, Antialias::SmaaT2x]
        .into_iter()
        .map(|l| {
            HeadlessRenderer::builder()
                .size(N, N)
                .antialias(l)
                .build()
                .unwrap()
        })
        .collect();
    let mut truth_hr = HeadlessRenderer::builder()
        .size(N, N)
        .supersample(4)
        .build()
        .unwrap();
    truth_hr.set_msaa(4);
    let mut errs = [0.0f64; 2];
    for f in 0..24 {
        scene.arena.get_mut(id).unwrap().position.x = -0.6 + f as f32 * 0.05;
        truth_hr.render_accumulated(&mut scene, &camera, 16);
        let truth = truth_hr.read_rgba_resolved();
        for (k, hr) in levels.iter_mut().enumerate() {
            let px = hr.render_antialiased(&mut scene, &camera);
            if f >= 8 {
                errs[k] += error(&px, &truth) / 16.0;
            }
        }
    }
    eprintln!("moving: off {:.3}, SMAA T2x {:.3}", errs[0], errs[1]);
    assert!(
        errs[1] < errs[0],
        "T2x ({:.3}) beats no AA while moving ({:.3})",
        errs[1],
        errs[0]
    );
}

/// 8× MSAA where the adapter has it: the renderer really draws with 8, and
/// the edge comes out closer to the reference than at 4×. Where it does not,
/// 4× (said on stderr) — checked, not assumed.
#[test]
fn eight_sample_msaa_where_the_adapter_has_it() {
    let Some(truth) = reference(box_edge) else {
        return;
    };
    let level = |msaa| Antialias::Custom {
        supersample: 1,
        msaa,
        samples: 1,
    };
    let (mut s4, c) = box_edge();
    let mut hr4 = HeadlessRenderer::builder()
        .size(N, N)
        .antialias(level(4))
        .build()
        .unwrap();
    let px4 = hr4.render_antialiased(&mut s4, &c);
    let (mut s8, _) = box_edge();
    let mut hr8 = HeadlessRenderer::builder()
        .size(N, N)
        .antialias(level(8))
        .build()
        .unwrap();
    let px8 = hr8.render_antialiased(&mut s8, &c);
    let got = hr8.renderer().msaa();
    eprintln!("msaa asked 8, got {got}");
    assert!(got == 8 || got == 4, "8 or the 4 it falls back to");
    assert!(hr8.renderer().last_frame_multisampled());
    if got == 8 {
        let (e4, e8) = (error(&px4, &truth), error(&px8, &truth));
        eprintln!("edge: 4x {e4:.3}, 8x {e8:.3}");
        assert!(e8 < e4, "8x ({e8:.3}) is closer than 4x ({e4:.3})");
    }
}

/// Sample-rate shading: plain MSAA shades once a pixel and does nothing for
/// a fine texture; shading each of its four samples resolves it as 2×
/// supersampling would.
#[test]
fn sample_shading_resolves_texture_under_msaa() {
    let Some(truth) = reference(checks) else {
        return;
    };
    let run = |per_sample: bool| {
        let (mut s, c) = checks();
        let mut hr = HeadlessRenderer::builder()
            .size(N, N)
            .antialias(Antialias::Fast)
            .sample_shading(per_sample)
            .build()
            .unwrap();
        error(&hr.render_antialiased(&mut s, &c), &truth)
    };
    let (per_pixel, per_sample) = (run(false), run(true));
    eprintln!("checks under 4x MSAA: shaded per pixel {per_pixel:.2}, per sample {per_sample:.2}");
    assert!(
        per_sample < per_pixel * 0.6,
        "per-sample shading ({per_sample:.2}) resolves the texture ({per_pixel:.2})"
    );
}
