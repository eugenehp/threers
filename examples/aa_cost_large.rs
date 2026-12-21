//! Every anti-aliasing technique the headless renderer has, and their
//! combinations: what each costs as a scene grows, and how close each comes
//! to a heavily sampled reference.
//!
//! ```sh
//! cargo run --release --example aa_cost_large              # 200 and 20000 meshes
//! cargo run --release --example aa_cost_large -- 200 5000 20000
//! ```
//!
//! **Cost**: a grid of shadow-casting boxes under a sun at 1920×1080, in ms a
//! frame through `render_antialiased`. A large scene costs per object, not
//! per pixel, so whatever resolves more samples inside one draw (MSAA,
//! supersampling) or after it (FXAA, SMAA) stays near `off`, and whatever
//! draws the scene again (accumulation) costs a frame per sample.
//!
//! **Error**: mean absolute difference from a reference drawn at 4×
//! supersampling, 4× MSAA and 64 jittered samples, in 8-bit steps, at
//! 256×256, on three kinds of aliasing:
//! - `edges`: a white box tilted against black — geometry edges.
//! - `texture`: a receding plane of one-texel checks without mipmaps —
//!   shading aliasing, which MSAA cannot touch.
//! - `thin`: a fan of wires thinner than a pixel — geometry that falls
//!   between samples.
//! - `moving`: a box sliding across the frame, each frame against its own
//!   reference — where temporal methods ghost or smear.
//!
//! The temporal levels (`Taa`, `Temporal`) are scored on stills after the
//! history has had 32 and 16 frames, and timed per frame.
//!
//! The reference is itself a filter (jittered box over a Mitchell resolve),
//! so a technique with a different footprint — FXAA's blur, SMAA's blend —
//! carries some error that is softness rather than aliasing.
//!
//! `AA_REPS` sets the timed renders per cell (default 3). `AA_DUMP=<dir>`
//! writes every quality frame there as a PNG, and `AA_ONLY=<name>` runs
//! only the configurations whose name contains it. `AA_REPLAY=0` draws every
//! accumulated sample in full instead of replaying the first. `AA_SIZE=WxH`
//! sets the timed frames' size, and `AA_COST_ONLY=1` skips the quality
//! scenes and prints the supersample factor each configuration ended at.
//! `AA_BUDGET_MB` sets `antialias_memory` for the timed frames.
use std::sync::Arc;
use std::time::Instant;
use threers::postprocessing::PostAa;
use threers::prelude::*;

/// `(name, level, post filter)`. `High` picks 3× or 2× supersampling by
/// memory; `AA_COST_ONLY=1` prints which.
type Config = (&'static str, Antialias, PostAa);

fn custom(supersample: u32, msaa: u32, samples: u32) -> Antialias {
    Antialias::Custom {
        supersample,
        msaa,
        samples,
    }
}

fn configs() -> Vec<Config> {
    vec![
        ("off", Antialias::Off, PostAa::None),
        ("fxaa", Antialias::Off, PostAa::Fxaa),
        ("smaa", Antialias::Off, PostAa::Smaa),
        ("cmaa2", Antialias::Off, PostAa::Cmaa2),
        ("msaa4", Antialias::Fast, PostAa::None),
        ("msaa4+smaa", Antialias::Fast, PostAa::Smaa),
        ("msaa4+cmaa2", Antialias::Fast, PostAa::Cmaa2),
        ("ssaa2", custom(2, 1, 1), PostAa::None),
        ("ssaa3", custom(3, 1, 1), PostAa::None),
        ("msaa4+ssaa2", custom(2, 4, 1), PostAa::None),
        ("msaa4+ssaa3", custom(3, 4, 1), PostAa::None),
        ("High (auto)", Antialias::High, PostAa::None),
        ("High+fxaa", Antialias::High, PostAa::Fxaa),
        ("High+smaa", Antialias::High, PostAa::Smaa),
        ("High+cmaa2", Antialias::High, PostAa::Cmaa2),
        ("accum8", custom(1, 1, 8), PostAa::None),
        ("msaa4+accum8", custom(1, 4, 8), PostAa::None),
        ("ssaa2+msaa4+accum8 (Best)", Antialias::Best, PostAa::None),
        // three.js's post-processing passes, through the composer.
        (
            "three SSAA L2 (4)",
            Antialias::Ssaa { level: 2 },
            PostAa::None,
        ),
        (
            "three SSAA L3 (8)",
            Antialias::Ssaa { level: 3 },
            PostAa::None,
        ),
        (
            "three SSAA L4 (16)",
            Antialias::Ssaa { level: 4 },
            PostAa::None,
        ),
        (
            "three SSAA L5 (32)",
            Antialias::Ssaa { level: 5 },
            PostAa::None,
        ),
        ("three TAA (accumulate)", Antialias::Taa, PostAa::None),
        ("Temporal (motion vec)", Antialias::Temporal, PostAa::None),
        (
            "TemporalUpscale 0.5",
            Antialias::TemporalUpscale { scale: 0.5 },
            PostAa::None,
        ),
    ]
}

// ---- cost ----

fn grid(n: usize) -> (Scene, PerspectiveCamera) {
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
    let mut c = PerspectiveCamera::new(45.0, 16.0 / 9.0, 0.1, 500.0);
    c.position = Vector3::new(0.0, side as f32 * 0.5, side as f32 * 0.6);
    c.look_at(Vector3::ZERO);
    s.update_world();
    (s, c)
}

/// Output size for the timed frames: `AA_SIZE=WxH`, default 1920x1080.
fn cost_size() -> (u32, u32) {
    std::env::var("AA_SIZE")
        .ok()
        .and_then(|v| {
            let (w, h) = v.split_once('x')?;
            Some((w.parse().ok()?, h.parse().ok()?))
        })
        .unwrap_or((1920, 1080))
}

/// Milliseconds a frame, and the supersample factor the renderer chose.
fn cost(
    scene: &mut Scene,
    camera: &PerspectiveCamera,
    (_, level, post): Config,
    reps: u32,
) -> (f64, u32) {
    let (w, h) = cost_size();
    let budget = std::env::var("AA_BUDGET_MB")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .map_or(threers::DEFAULT_ANTIALIAS_MEMORY, |mb| mb << 20);
    let mut r = HeadlessRenderer::builder()
        .size(w, h)
        .antialias(level)
        .antialias_memory(budget)
        .post_aa(post)
        .build()
        .unwrap();
    r.set_accumulation_replay(std::env::var("AA_REPLAY").map_or(true, |v| v != "0"));
    r.render_antialiased(scene, camera);
    let t = Instant::now();
    for _ in 0..reps {
        r.render_antialiased(scene, camera);
    }
    let ss = r.render_size().0 / w;
    (t.elapsed().as_secs_f64() * 1000.0 / reps as f64, ss)
}

// ---- quality ----

const Q: u32 = 256;

fn camera() -> PerspectiveCamera {
    let mut c = PerspectiveCamera::new(50.0, 1.0, 0.1, 100.0);
    c.position = Vector3::new(0.0, 0.0, 3.0);
    c.look_at(Vector3::ZERO);
    c
}

fn edges() -> Scene {
    let mut scene = Scene::new();
    scene.background = Color::BLACK;
    let mut cube = Object3D::mesh(Mesh::new(
        BoxGeometry::new(1.2, 1.2, 1.2),
        Material::Basic(BasicMaterial::new(Color::WHITE)),
    ));
    cube.rotate_z(0.3);
    scene.add(cube);
    scene
}

fn texture() -> Scene {
    const T: u32 = 512;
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
    material.map = Some(Arc::new(tex));
    let mut plane = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(4.0, 4.0),
        Material::Basic(material),
    ));
    plane.rotate_x(-1.1);
    let mut scene = Scene::new();
    scene.background = Color::BLACK;
    scene.add(plane);
    scene
}

fn thin() -> Scene {
    let mut scene = Scene::new();
    scene.background = Color::BLACK;
    for i in 0..24 {
        let mut wire = Object3D::mesh(Mesh::new(
            BoxGeometry::new(0.004, 3.0, 0.004),
            Material::Basic(BasicMaterial::new(Color::WHITE)),
        ));
        wire.rotate_z(i as f32 * std::f32::consts::PI / 24.0);
        scene.add(wire);
    }
    scene
}

/// Calls a still view gets before its frame is scored: the temporal levels
/// need a history — TAA's thirty-two samples, Temporal's settled average.
fn warmup(level: Antialias) -> usize {
    match level {
        Antialias::Taa => 32,
        Antialias::Temporal | Antialias::TemporalUpscale { .. } => 16,
        _ => 1,
    }
}

fn frame(make: fn() -> Scene, level: Antialias, post: PostAa) -> Vec<u8> {
    let mut hr = HeadlessRenderer::builder()
        .size(Q, Q)
        .antialias(level)
        .post_aa(post)
        .build()
        .unwrap();
    let mut scene = make();
    let mut px = Vec::new();
    for _ in 0..warmup(level) {
        px = hr.render_antialiased(&mut scene, &camera());
    }
    px
}

/// The `moving` column: a box sliding across the frame for 24 frames, each
/// scored against a reference of that frame alone, averaged over the last
/// 16. Temporal methods are judged here, where history can go wrong.
const MOVING_FRAMES: usize = 24;

fn moving_scene() -> (Scene, ObjectId) {
    let mut scene = Scene::new();
    scene.background = Color::BLACK;
    let mut cube = Object3D::mesh(Mesh::new(
        BoxGeometry::new(0.8, 0.8, 0.8),
        Material::Basic(BasicMaterial::new(Color::WHITE)),
    ));
    cube.rotate_z(0.3);
    let id = scene.add(cube);
    (scene, id)
}

fn moving_x(f: usize) -> f32 {
    -0.6 + f as f32 * 0.05
}

fn moving_truth() -> Vec<Vec<u8>> {
    let (mut scene, id) = moving_scene();
    let mut hr = HeadlessRenderer::builder()
        .size(Q, Q)
        .antialias(custom(4, 4, 16))
        .build()
        .unwrap();
    (0..MOVING_FRAMES)
        .map(|f| {
            scene.arena.get_mut(id).unwrap().position.x = moving_x(f);
            hr.render_antialiased(&mut scene, &camera())
        })
        .collect()
}

fn moving_error(level: Antialias, post: PostAa, truth: &[Vec<u8>]) -> f64 {
    let (mut scene, id) = moving_scene();
    let mut hr = HeadlessRenderer::builder()
        .size(Q, Q)
        .antialias(level)
        .post_aa(post)
        .build()
        .unwrap();
    let mut sum = 0.0;
    for (f, truth) in truth.iter().enumerate() {
        scene.arena.get_mut(id).unwrap().position.x = moving_x(f);
        let px = hr.render_antialiased(&mut scene, &camera());
        if f >= MOVING_FRAMES - 16 {
            sum += error(&px, truth) / 16.0;
        }
    }
    sum
}

fn error(a: &[u8], b: &[u8]) -> f64 {
    let sum: u64 = a
        .iter()
        .zip(b)
        .step_by(4)
        .map(|(x, y)| x.abs_diff(*y) as u64)
        .sum();
    sum as f64 / (a.len() / 4) as f64
}

fn main() {
    let sizes: Vec<usize> = std::env::args()
        .skip(1)
        .filter_map(|a| a.parse().ok())
        .collect();
    let sizes = if sizes.is_empty() {
        vec![200, 20000]
    } else {
        sizes
    };
    let reps: u32 = std::env::var("AA_REPS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(3);
    let dump = std::env::var("AA_DUMP").ok();
    let only = std::env::var("AA_ONLY").ok();

    let cost_only = std::env::var("AA_COST_ONLY").is_ok_and(|v| v != "0");
    #[allow(clippy::type_complexity)]
    let scenes: [(&str, fn() -> Scene); 3] =
        [("edges", edges), ("texture", texture), ("thin", thin)];
    let truth: Vec<Vec<u8>> = scenes
        .iter()
        .filter(|_| !cost_only)
        .map(|(_, make)| frame(*make, custom(4, 4, 64), PostAa::None))
        .collect();
    let moving = if cost_only {
        Vec::new()
    } else {
        moving_truth()
    };
    let mut grids: Vec<(Scene, PerspectiveCamera)> = sizes.iter().map(|&n| grid(n)).collect();

    print!("{:<26}", "");
    for n in &sizes {
        print!("{:>10}", format!("{n} ms"));
    }
    if cost_only {
        print!("{:>8}", "chose");
    } else {
        for (name, _) in &scenes {
            print!("{name:>9}");
        }
        print!("{:>9}", "moving");
    }
    println!("   ({}x{})", cost_size().0, cost_size().1);
    for config in configs() {
        if only.as_deref().is_some_and(|o| !config.0.contains(o)) {
            continue;
        }
        print!("{:<26}", config.0);
        let mut chosen = 0;
        for (s, c) in grids.iter_mut() {
            let (ms, ss) = cost(s, c, config, reps);
            chosen = ss;
            print!("{ms:>10.1}");
        }
        if cost_only {
            println!("{:>8}", format!("ss {chosen}"));
            continue;
        }
        for ((scene, make), truth) in scenes.iter().zip(&truth) {
            let px = frame(*make, config.1, config.2);
            if let Some(dir) = &dump {
                let file = format!(
                    "{dir}/{scene}-{}.png",
                    config.0.replace(['+', ' ', '(', ')'], "_")
                );
                std::fs::write(file, threers::utils::png::encode_png(Q, Q, &px)).unwrap();
            }
            print!("{:>9.2}", error(&px, truth));
        }
        print!("{:>9.2}", moving_error(config.1, config.2, &moving));
        println!();
    }
}
