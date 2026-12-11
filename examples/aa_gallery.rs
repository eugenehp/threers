//! Every anti-aliasing method the renderer has, side by side: one scene
//! drawn with each, what each costs on a large scene, and how close each
//! comes to a heavily sampled reference — written as one HTML page and
//! opened in the browser.
//!
//! ```sh
//! cargo run --release --example aa_gallery
//! cargo run --release --example aa_gallery --features metalfx   # + MetalFX, on a Mac
//! ```
//!
//! The page has the scene as each method draws it, with a loupe that
//! follows the pointer over every frame at once; cost against error on one
//! chart, the methods no other beats on both marked; and a sortable table.
//!
//! **Cost** is ms a frame through `render_antialiased` at 1920×1080 on a
//! grid of shadow-casting boxes (`AA_MESHES`, default 2000), readback
//! included, after a warm-up frame; `AA_REPS` frames are timed (default 3).
//! **Error** is the mean absolute difference from a reference drawn at 4×
//! supersampling, 4× MSAA and 64 jittered samples, in 8-bit steps at
//! 256×256, on four kinds of aliasing: a tilted box (edges), a receding
//! plane of one-texel checks (texture), a fan of sub-pixel wires (thin), and
//! a box sliding across the frame (moving, each frame against its own
//! reference). The temporal methods are scored after their history settles.
//!
//! Writes `out/aa_gallery/index.html` (or the path given) and opens it;
//! `AA_NO_OPEN=1` only writes it. GPU timings are only as quiet as the GPU:
//! other work on it shows up here.
use std::fmt::Write as _;
use std::sync::Arc;
use std::time::Instant;
use threers::PixelFilter;
use threers::postprocessing::PostAa;
use threers::prelude::*;

// ---- the methods ----

#[derive(Clone, Copy)]
enum Engine {
    Wgpu,
    #[cfg(all(feature = "metalfx", target_os = "macos"))]
    MetalFx(threers::metal::MetalUpscale),
}

#[derive(Clone, Copy)]
struct Method {
    name: &'static str,
    family: &'static str,
    about: &'static str,
    level: Antialias,
    post: PostAa,
    msaa8: bool,
    per_sample: bool,
    filter: PixelFilter,
    engine: Engine,
}

const fn m(name: &'static str, family: &'static str, about: &'static str, level: Antialias, post: PostAa) -> Method {
    Method {
        name,
        family,
        about,
        level,
        post,
        msaa8: false,
        per_sample: false,
        filter: PixelFilter::Box,
        engine: Engine::Wgpu,
    }
}

const fn custom(supersample: u32, msaa: u32, samples: u32) -> Antialias {
    Antialias::Custom { supersample, msaa, samples }
}

fn methods() -> Vec<Method> {
    use Antialias as A;
    use PostAa as P;
    #[allow(unused_mut)]
    let mut v = vec![
        m("Off", "none", "One sample a pixel.", A::Off, P::None),
        m("FXAA", "post filter", "Blurs along edges found by luma contrast, after the frame.", A::Off, P::Fxaa),
        m("SMAA", "post filter", "Finds edge shapes and blends across them by their coverage, after the frame.", A::Off, P::Smaa),
        m("CMAA2", "post filter", "Intel's conservative morphological AA: only clear edges, in compute.", A::Off, P::Cmaa2),
        m("MSAA 4×", "MSAA", "Four coverage samples a pixel, one shade: geometry edges only (Fast).", A::Fast, P::None),
        Method { msaa8: true, ..m("MSAA 8×", "MSAA", "Eight coverage samples, where the adapter has them (else 4×).", custom(1, 8, 1), P::None) },
        Method {
            per_sample: true,
            ..m("MSAA 4× per-sample shading", "MSAA", "MSAA that shades every sample: textures and lighting resolved too.", A::Fast, P::None)
        },
        m("MSAA 4× + SMAA", "MSAA", "MSAA for geometry, SMAA for what it leaves.", A::Fast, P::Smaa),
        m("MSAA 4× + CMAA2", "MSAA", "MSAA for geometry, CMAA2 for what it leaves.", A::Fast, P::Cmaa2),
        m("SSAA 2×", "supersampling", "Drawn at 2× each way and filtered down.", custom(2, 1, 1), P::None),
        m("SSAA 3×", "supersampling", "Drawn at 3× each way and filtered down.", custom(3, 1, 1), P::None),
        m("High", "supersampling", "MSAA 4× at 3× (2× when memory is short) supersampling.", A::High, P::None),
        m("High + SMAA", "supersampling", "High, then SMAA.", A::High, P::Smaa),
        m("Accumulate 8", "accumulation", "Eight jittered frames averaged.", custom(1, 1, 8), P::None),
        m("MSAA 4× + accumulate 8", "accumulation", "Eight jittered MSAA frames averaged.", custom(1, 4, 8), P::None),
        m("Best", "accumulation", "SSAA 2× + MSAA 4× + 16 jittered frames.", A::Best, P::None),
        Method {
            filter: PixelFilter::BlackmanHarris { width: 1.5 },
            ..m("Best, Blackman-Harris", "accumulation", "Best with Cycles' 1.5-pixel Blackman-Harris filter: softer, steadier.", A::Best, P::None)
        },
        m("three.js SSAA level 2", "three.js pass", "SSAARenderPass: 4 jittered frames.", A::Ssaa { level: 2 }, P::None),
        m("three.js SSAA level 4", "three.js pass", "SSAARenderPass: 16 jittered frames.", A::Ssaa { level: 4 }, P::None),
        m("three.js TAA", "three.js pass", "TAARenderPass: jittered frames accumulated over a still view.", A::Taa, P::None),
        m("Temporal", "temporal", "One jittered frame each, blended into a motion-following, colour-clipped history.", A::Temporal, P::None),
        m("SMAA T2x", "temporal", "SMAA on each frame, two jitter positions, half-and-half with history.", A::SmaaT2x, P::None),
        m("Temporal upscale ½", "upscaling", "A quarter of the pixels a frame, rebuilt to full size over time (after FSR 2).", A::TemporalUpscale { scale: 0.5 }, P::None),
    ];
    #[cfg(all(feature = "metalfx", target_os = "macos"))]
    {
        use threers::metal::MetalUpscale;
        v.push(Method {
            engine: Engine::MetalFx(MetalUpscale::MetalFx),
            ..m("MetalFX spatial ½", "upscaling", "Metal renderer at half size, MetalFX's spatial scaler.", A::Off, P::None)
        });
        v.push(Method {
            engine: Engine::MetalFx(MetalUpscale::MetalFxTemporal),
            ..m("MetalFX temporal ½", "upscaling", "Metal renderer at half size, jittered, MetalFX's temporal scaler.", A::Off, P::None)
        });
    }
    v
}

type Draw = Box<dyn FnMut(&mut Scene, &PerspectiveCamera) -> Vec<u8>>;

/// A renderer for `method` at `w × h`, and what it actually ran as.
fn renderer(method: &Method, w: u32, h: u32) -> (Draw, String) {
    match method.engine {
        Engine::Wgpu => {
            let mut b = HeadlessRenderer::builder()
                .size(w, h)
                .antialias(method.level)
                .post_aa(method.post)
                .pixel_filter(method.filter)
                .sample_shading(method.per_sample);
            if method.msaa8 {
                b = b.msaa_samples(8);
            }
            let mut hr = b.build().expect("a GPU adapter");
            hr.set_accumulation_replay(true);
            let ss = hr.render_size().0 / w;
            let msaa = hr.renderer().msaa();
            let ran = match (ss, msaa) {
                (1, 1) => String::new(),
                (1, n) => format!("MSAA {n}×"),
                (s, 1) => format!("SSAA {s}×"),
                (s, n) => format!("SSAA {s}× + MSAA {n}×"),
            };
            (Box::new(move |s, c| hr.render_antialiased(s, c)), ran)
        }
        #[cfg(all(feature = "metalfx", target_os = "macos"))]
        Engine::MetalFx(mode) => {
            let mut hr = threers::metal::MetalHeadlessRenderer::builder()
                .size(w, h)
                .render_scale(2)
                .upscale(mode)
                .build()
                .expect("a Metal device");
            let draw: Draw = Box::new(move |s, c| hr.render_to_rgba(s, c).expect("a Metal frame"));
            (draw, "Metal backend".into())
        }
    }
}

/// Calls a still view gets before it is scored: the temporal methods need
/// their history.
fn warmup(method: &Method) -> usize {
    match (method.level, method.engine) {
        (Antialias::Taa, _) => 32,
        (Antialias::Temporal | Antialias::TemporalUpscale { .. } | Antialias::SmaaT2x, _) => 16,
        #[cfg(all(feature = "metalfx", target_os = "macos"))]
        (_, Engine::MetalFx(_)) => 16,
        _ => 1,
    }
}

// ---- scenes ----

const Q: u32 = 256;
const SHOW: (u32, u32) = (480, 300);

fn checker(t: u32) -> Arc<Texture> {
    let data: Vec<u8> = (0..t * t)
        .flat_map(|i| {
            let v = if (i % t + i / t).is_multiple_of(2) { 255 } else { 0 };
            [v, v, v, 255]
        })
        .collect();
    let mut tex = Texture::new(t, t, TextureFormat::Rgba8UnormSrgb, data);
    tex.mag_filter = TextureFilter::Nearest;
    tex.min_filter = TextureFilter::Nearest;
    Arc::new(tex)
}

fn white() -> Material {
    Material::Basic(BasicMaterial::new(Color::WHITE))
}

fn square_camera() -> PerspectiveCamera {
    let mut c = PerspectiveCamera::new(50.0, 1.0, 0.1, 100.0);
    c.position = Vector3::new(0.0, 0.0, 3.0);
    c.look_at(Vector3::ZERO);
    c
}

fn edges() -> Scene {
    let mut s = Scene::new();
    s.background = Color::BLACK;
    let mut cube = Object3D::mesh(Mesh::new(BoxGeometry::new(1.2, 1.2, 1.2), white()));
    cube.rotate_z(0.3);
    s.add(cube);
    s
}

fn texture() -> Scene {
    let mut material = BasicMaterial::new(Color::WHITE);
    material.map = Some(checker(512));
    let mut plane = Object3D::mesh(Mesh::new(PlaneGeometry::new(4.0, 4.0), Material::Basic(material)));
    plane.rotate_x(-1.1);
    let mut s = Scene::new();
    s.background = Color::BLACK;
    s.add(plane);
    s
}

fn thin() -> Scene {
    let mut s = Scene::new();
    s.background = Color::BLACK;
    for i in 0..24 {
        let mut wire = Object3D::mesh(Mesh::new(BoxGeometry::new(0.004, 3.0, 0.004), white()));
        wire.rotate_z(i as f32 * std::f32::consts::PI / 24.0);
        s.add(wire);
    }
    s
}

/// What the gallery shows: all three kinds of aliasing in one frame — a
/// tilted box, a fan of wires, and a checker floor running away.
fn showcase() -> (Scene, PerspectiveCamera) {
    let mut s = Scene::new();
    s.background = Color::from_hex(0x0b0d12);
    let mut floor_m = BasicMaterial::new(Color::from_hex(0xe8e4da));
    floor_m.map = Some(checker(256));
    let mut floor = Object3D::mesh(Mesh::new(PlaneGeometry::new(12.0, 12.0), Material::Basic(floor_m)));
    floor.rotate_x(-std::f32::consts::FRAC_PI_2);
    floor.position = Vector3::new(0.0, -0.8, -3.0);
    s.add(floor);
    let mut cube = Object3D::mesh(Mesh::new(
        BoxGeometry::new(0.9, 0.9, 0.9),
        Material::Basic(BasicMaterial::new(Color::from_hex(0xf2b84b))),
    ));
    cube.position = Vector3::new(-0.95, 0.05, 0.0);
    cube.rotate_z(0.35);
    cube.rotate_y(0.5);
    s.add(cube);
    for i in 0..16 {
        let mut wire = Object3D::mesh(Mesh::new(
            BoxGeometry::new(0.006, 1.6, 0.006),
            Material::Basic(BasicMaterial::new(Color::from_hex(0x9fd3ff))),
        ));
        wire.position = Vector3::new(1.0, 0.1, 0.0);
        wire.rotate_z(i as f32 * std::f32::consts::PI / 16.0);
        s.add(wire);
    }
    let mut c = PerspectiveCamera::new(45.0, SHOW.0 as f32 / SHOW.1 as f32, 0.1, 100.0);
    c.position = Vector3::new(0.0, 0.35, 3.2);
    c.look_at(Vector3::new(0.0, -0.1, 0.0));
    (s, c)
}

fn grid(n: usize) -> (Scene, PerspectiveCamera) {
    let mut s = Scene::new();
    s.background = Color::from_hex(0x101820);
    s.add_light(AmbientLight::new(Color::WHITE, 0.4));
    let mut sun = DirectionalLight::new(Color::WHITE, 2.0);
    sun.cast_shadow = true;
    s.add_light(sun);
    let side = (n as f32).sqrt().ceil() as usize;
    for i in 0..n {
        let mut mat = PhysicalMaterial::new(Color::from_hex(0xd8dee9));
        mat.roughness = 0.3 + (i % 7) as f32 * 0.1;
        let mut o = Object3D::mesh(Mesh::new(BoxGeometry::new(0.4, 0.4, 0.4), mat.into()));
        let (x, z) = ((i % side) as f32, (i / side) as f32);
        o.position = Vector3::new(x - side as f32 / 2.0, (x * 0.7 + z).sin() * 0.3, z - side as f32 / 2.0);
        o.cast_shadow = true;
        s.add(o);
    }
    let mut c = PerspectiveCamera::new(45.0, 16.0 / 9.0, 0.1, 500.0);
    c.position = Vector3::new(0.0, side as f32 * 0.5, side as f32 * 0.6);
    c.look_at(Vector3::ZERO);
    (s, c)
}

const MOVING_FRAMES: usize = 24;

fn moving_scene() -> (Scene, ObjectId) {
    let mut s = Scene::new();
    s.background = Color::BLACK;
    let mut cube = Object3D::mesh(Mesh::new(BoxGeometry::new(0.8, 0.8, 0.8), white()));
    cube.rotate_z(0.3);
    let id = s.add(cube);
    (s, id)
}

fn moving_x(f: usize) -> f32 {
    -0.6 + f as f32 * 0.05
}

// ---- measuring ----

const REFERENCE: Antialias = custom(4, 4, 64);

fn reference(make: fn() -> Scene) -> Vec<u8> {
    let mut hr = HeadlessRenderer::builder().size(Q, Q).antialias(REFERENCE).build().expect("a GPU adapter");
    hr.set_accumulation_replay(true);
    hr.render_antialiased(&mut make(), &square_camera())
}

fn moving_reference() -> Vec<Vec<u8>> {
    let (mut s, id) = moving_scene();
    let mut hr = HeadlessRenderer::builder().size(Q, Q).antialias(custom(4, 4, 16)).build().unwrap();
    (0..MOVING_FRAMES)
        .map(|f| {
            s.arena.get_mut(id).unwrap().position.x = moving_x(f);
            hr.render_antialiased(&mut s, &square_camera())
        })
        .collect()
}

/// Mean absolute difference over red, green and blue, in 8-bit steps.
fn error(a: &[u8], b: &[u8]) -> f64 {
    let (mut sum, mut n) = (0u64, 0u64);
    for (p, q) in a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0) {
        for c in 0..3 {
            sum += p[c].abs_diff(q[c]) as u64;
        }
        n += 3;
    }
    sum as f64 / n.max(1) as f64
}

fn still(method: &Method, make: fn() -> Scene, camera: &PerspectiveCamera, (w, h): (u32, u32)) -> (Vec<u8>, String) {
    let (mut draw, ran) = renderer(method, w, h);
    let mut s = make();
    let mut px = Vec::new();
    for _ in 0..warmup(method) {
        px = draw(&mut s, camera);
    }
    (px, ran)
}

fn moving_error(method: &Method, truth: &[Vec<u8>]) -> f64 {
    let (mut draw, _) = renderer(method, Q, Q);
    let (mut s, id) = moving_scene();
    let mut sum = 0.0;
    for (f, truth) in truth.iter().enumerate() {
        s.arena.get_mut(id).unwrap().position.x = moving_x(f);
        let px = draw(&mut s, &square_camera());
        if f >= MOVING_FRAMES - 16 {
            sum += error(&px, truth) / 16.0;
        }
    }
    sum
}

fn cost(method: &Method, scene: &mut Scene, camera: &PerspectiveCamera, reps: u32) -> f64 {
    let (mut draw, _) = renderer(method, 1920, 1080);
    draw(scene, camera);
    let t = Instant::now();
    for _ in 0..reps {
        draw(scene, camera);
    }
    t.elapsed().as_secs_f64() * 1000.0 / reps as f64
}

struct Row {
    method: Method,
    ran: String,
    ms: f64,
    errors: [f64; 4],
    image: String,
}

impl Row {
    fn mean_error(&self) -> f64 {
        self.errors.iter().sum::<f64>() / 4.0
    }
}

// ---- the page ----

fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = ((c[0] as u32) << 16) | ((*c.get(1).unwrap_or(&0) as u32) << 8) | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= c.len() {
                out.push(T[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn png_uri((w, h): (u32, u32), rgba: &[u8]) -> String {
    format!("data:image/png;base64,{}", base64(&threers::utils::png::encode_png(w, h, rgba)))
}

fn json_str(s: &str) -> String {
    let mut out = String::from("\"");
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '<' => out.push_str("\\u003c"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The machine, as `sysctl`/`/proc` put it; the GPU is the adapter wgpu
/// picks, which on Apple silicon is this chip.
fn machine() -> String {
    let cmd = if cfg!(target_os = "macos") {
        std::process::Command::new("sysctl").args(["-n", "machdep.cpu.brand_string"]).output().ok()
    } else {
        std::process::Command::new("sh").args(["-c", "grep -m1 'model name' /proc/cpuinfo | cut -d: -f2"]).output().ok()
    };
    cmd.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown machine".into())
}

fn page(rows: &[Row], reference_image: &str, meshes: usize, reps: u32) -> String {
    let mut data = String::from("[");
    for (i, r) in rows.iter().enumerate() {
        if i > 0 {
            data.push(',');
        }
        let _ = write!(
            data,
            "{{\"name\":{},\"family\":{},\"about\":{},\"ran\":{},\"ms\":{:.3},\"edges\":{:.3},\"texture\":{:.3},\"thin\":{:.3},\"moving\":{:.3},\"error\":{:.3}}}",
            json_str(r.method.name),
            json_str(r.method.family),
            json_str(r.method.about),
            json_str(&r.ran),
            r.ms,
            r.errors[0],
            r.errors[1],
            r.errors[2],
            r.errors[3],
            r.mean_error()
        );
    }
    data.push(']');
    let mut tiles = String::new();
    let tile = |name: &str, note: &str, image: &str, id: &str| {
        format!(
            "<figure class=\"tile\" id=\"{id}\"><div class=\"frame\" style=\"background-image:url({image})\"><div class=\"lens\"></div></div>\
             <div class=\"zoom\" style=\"background-image:url({image})\"></div><figcaption><b>{name}</b><span>{note}</span></figcaption></figure>"
        )
    };
    tiles.push_str(&tile("Reference", "SSAA 4× + MSAA 4× + 64 samples", reference_image, "tile-ref"));
    for (i, r) in rows.iter().enumerate() {
        let note = format!("{:.1} ms · error {:.2}", r.ms, r.mean_error());
        tiles.push_str(&tile(r.method.name, &note, &r.image, &format!("tile-{i}")));
    }
    TEMPLATE
        .replace("__DATA__", &data)
        .replace("__TILES__", &tiles)
        .replace("__MACHINE__", &machine())
        .replace("__MESHES__", &meshes.to_string())
        .replace("__REPS__", &reps.to_string())
        .replace("__W__", &SHOW.0.to_string())
        .replace("__H__", &SHOW.1.to_string())
}

fn main() {
    let out = std::env::args().nth(1).unwrap_or_else(|| "out/aa_gallery/index.html".into());
    let meshes: usize = std::env::var("AA_MESHES").ok().and_then(|v| v.parse().ok()).unwrap_or(2000);
    let reps: u32 = std::env::var("AA_REPS").ok().and_then(|v| v.parse().ok()).unwrap_or(3);
    if HeadlessRenderer::builder().size(8, 8).build().is_err() {
        eprintln!("no GPU adapter; nothing to measure");
        return;
    }

    let scenes: [fn() -> Scene; 3] = [edges, texture, thin];
    eprintln!("references…");
    let truths: Vec<Vec<u8>> = scenes.iter().map(|&s| reference(s)).collect();
    let moving_truth = moving_reference();
    let (mut show, show_cam) = showcase();
    let reference_image = {
        let mut hr = HeadlessRenderer::builder().size(SHOW.0, SHOW.1).antialias(REFERENCE).build().unwrap();
        hr.set_accumulation_replay(true);
        png_uri(SHOW, &hr.render_antialiased(&mut show, &show_cam))
    };
    let (mut big, big_cam) = grid(meshes);

    let mut rows = Vec::new();
    for method in methods() {
        let ms = cost(&method, &mut big, &big_cam, reps);
        let mut errors = [0.0; 4];
        for (i, &make) in scenes.iter().enumerate() {
            errors[i] = error(&still(&method, make, &square_camera(), (Q, Q)).0, &truths[i]);
        }
        errors[3] = moving_error(&method, &moving_truth);
        let (shown, ran) = still(&method, || showcase().0, &show_cam, SHOW);
        let row = Row { method, ran, ms, errors, image: png_uri(SHOW, &shown) };
        eprintln!(
            "{:<28}{:>9.2} ms  error {:>6.2}  (edges {:.2} texture {:.2} thin {:.2} moving {:.2}) {}",
            method.name, ms, row.mean_error(), errors[0], errors[1], errors[2], errors[3], row.ran
        );
        rows.push(row);
    }

    let html = page(&rows, &reference_image, meshes, reps);
    if let Some(dir) = std::path::Path::new(&out).parent() {
        std::fs::create_dir_all(dir).expect("output directory");
    }
    std::fs::write(&out, html).expect("write the page");
    let path = std::fs::canonicalize(&out).unwrap();
    println!("wrote {}", path.display());
    if std::env::var("AA_NO_OPEN").is_ok_and(|v| v != "0") {
        return;
    }
    let opener = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    let _ = std::process::Command::new(opener).arg(&path).status();
}

const TEMPLATE: &str = r##"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>threers anti-aliasing gallery</title>
<style>
.viz-root {
  color-scheme: light;
  --surface-0: #f4f3f0;
  --surface-1: #fcfcfb;
  --border: #e2e0da;
  --grid: #ecebe7;
  --text-primary: #0b0b0b;
  --text-secondary: #52514e;
  --text-muted: #7a7975;
  --series-1: #2a78d6;
  --series-2: #eb6834;
  --bar-track: #ecebe7;
}
@media (prefers-color-scheme: dark) {
  :root:where(:not([data-theme="light"])) .viz-root {
    color-scheme: dark;
    --surface-0: #111110;
    --surface-1: #1a1a19;
    --border: #2e2e2c;
    --grid: #262624;
    --text-primary: #f0efec;
    --text-secondary: #c3c2b7;
    --text-muted: #8f8e86;
    --series-1: #3987e5;
    --series-2: #d95926;
    --bar-track: #262624;
  }
}
* { box-sizing: border-box; }
body { margin: 0; font: 14px/1.45 -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif; }
.viz-root { background: var(--surface-0); color: var(--text-primary); min-height: 100vh; padding: 28px 32px 64px; }
h1 { font-size: 22px; margin: 0 0 4px; }
h2 { font-size: 16px; margin: 36px 0 4px; }
p.sub, .note { color: var(--text-secondary); margin: 0 0 14px; max-width: 900px; }
.card { background: var(--surface-1); border: 1px solid var(--border); border-radius: 10px; padding: 16px; }
.gallery { display: grid; grid-template-columns: repeat(auto-fill, minmax(300px, 1fr)); gap: 14px; }
.tile { margin: 0; background: var(--surface-1); border: 1px solid var(--border); border-radius: 10px; overflow: hidden; }
.tile.hl { outline: 2px solid var(--series-2); }
.frame { position: relative; aspect-ratio: __W__ / __H__; background-size: 100% 100%; cursor: crosshair; }
.lens { position: absolute; border: 1.5px solid #fff; box-shadow: 0 0 0 1px #000; pointer-events: none; }
.zoom { height: 150px; background-repeat: no-repeat; image-rendering: pixelated; border-top: 1px solid var(--border); }
figcaption { display: flex; justify-content: space-between; gap: 8px; padding: 8px 10px; font-size: 13px; }
figcaption span { color: var(--text-secondary); white-space: nowrap; }
.chart-wrap { position: relative; }
svg text { fill: var(--text-secondary); font-size: 12px; }
svg .axis-title { fill: var(--text-primary); font-size: 12px; }
svg .label { fill: var(--text-primary); font-size: 12px; }
.legend { display: flex; gap: 18px; color: var(--text-secondary); font-size: 13px; margin: 0 0 8px; }
.legend i { display: inline-block; width: 10px; height: 10px; border-radius: 50%; margin-right: 6px; vertical-align: -1px; }
.tip { position: absolute; pointer-events: none; background: var(--surface-1); color: var(--text-primary); border: 1px solid var(--border);
  border-radius: 8px; padding: 8px 10px; font-size: 12px; box-shadow: 0 4px 16px rgba(0,0,0,.18); max-width: 280px; display: none; }
.tip b { display: block; margin-bottom: 2px; }
.tip .muted { color: var(--text-secondary); }
table { width: 100%; border-collapse: collapse; font-size: 13px; }
th { text-align: left; color: var(--text-secondary); font-weight: 600; padding: 6px 8px; border-bottom: 1px solid var(--border); cursor: pointer; user-select: none; white-space: nowrap; }
th.num, td.num { text-align: right; }
th[aria-sort="ascending"]::after { content: " ▲"; } th[aria-sort="descending"]::after { content: " ▼"; }
td { padding: 6px 8px; border-bottom: 1px solid var(--grid); vertical-align: middle; }
td.fam, td.ran { color: var(--text-secondary); }
tr:hover td { background: var(--grid); }
.cell-bar { display: flex; align-items: center; gap: 8px; justify-content: flex-end; }
.cell-bar .track { width: 90px; height: 8px; background: var(--bar-track); border-radius: 4px; overflow: hidden; }
.cell-bar .fill { height: 100%; background: var(--series-1); border-radius: 0 4px 4px 0; }
.best { color: var(--series-2); font-weight: 600; }
</style>
</head>
<body>
<div class="viz-root">
<h1>Anti-aliasing in threers</h1>
<p class="sub">Every method <code>HeadlessRenderer::render_antialiased</code> offers, on __MACHINE__. Cost: ms a frame at 1920×1080 on __MESHES__ shadow-casting boxes, readback included, mean of __REPS__ frames. Error: mean absolute difference from the reference in 8-bit steps, averaged over four scenes (edges, texture, sub-pixel wires, motion). Lower is better on both.</p>

<h2>The scene, drawn by each</h2>
<p class="note">Move the pointer over any frame: every frame zooms to the same spot below it, pixel for pixel.</p>
<div class="gallery" id="gallery">__TILES__</div>

<h2>Cost against error</h2>
<p class="note">Each dot is a method. Orange marks the methods nothing else beats on both speed and quality: the ones worth choosing between. Cost is on a log scale.</p>
<div class="card chart-wrap" id="chart">
  <div class="legend"><span><i style="background:var(--series-1)"></i>Method</span><span><i style="background:var(--series-2)"></i>Nothing faster is better</span></div>
  <svg id="scatter" width="100%" height="460" role="img" aria-label="Scatter of each method's cost in milliseconds against its error"></svg>
  <div class="tip" id="tip"></div>
</div>

<h2>All the numbers</h2>
<p class="note">Click a column to sort. Error columns are per scene; "ran as" is what the renderer chose where the method leaves it a choice.</p>
<div class="card"><table id="table"></table></div>
</div>

<script>
const rows = __DATA__;
const css = n => getComputedStyle(document.querySelector('.viz-root')).getPropertyValue(n).trim();

// Methods no other beats on both cost and error.
rows.forEach(r => r.best = !rows.some(o => o !== r && o.ms <= r.ms && o.error <= r.error && (o.ms < r.ms || o.error < r.error)));

// ---- loupe: one pointer position, every frame ----
const Z = 4, W = __W__, H = __H__;
function setLens(fx, fy) {
  document.querySelectorAll('.tile').forEach(t => {
    const frame = t.querySelector('.frame'), zoom = t.querySelector('.zoom'), lens = t.querySelector('.lens');
    const fw = frame.clientWidth, fh = frame.clientHeight, zw = zoom.clientWidth, zh = zoom.clientHeight;
    const scale = fw / W;                       // frame px a source px
    const sw = zw / Z, sh = zh / Z;             // source px the zoom shows
    const sx = Math.min(Math.max(fx * W - sw / 2, 0), W - sw), sy = Math.min(Math.max(fy * H - sh / 2, 0), H - sh);
    zoom.style.backgroundSize = `${W * Z}px ${H * Z}px`;
    zoom.style.backgroundPosition = `${-sx * Z}px ${-sy * Z}px`;
    Object.assign(lens.style, { left: sx * scale + 'px', top: sy * scale + 'px', width: sw * scale + 'px', height: sh * scale + 'px' });
  });
}
document.querySelectorAll('.frame').forEach(f => f.addEventListener('pointermove', e => {
  const b = f.getBoundingClientRect();
  setLens((e.clientX - b.left) / b.width, (e.clientY - b.top) / b.height);
}));
addEventListener('resize', () => setLens(0.68, 0.43));
setLens(0.68, 0.43);

// ---- scatter ----
function scatter() {
  const svg = document.getElementById('scatter'), tip = document.getElementById('tip');
  const w = svg.clientWidth, h = 460, m = { l: 56, r: 24, t: 12, b: 46 };
  const xs = rows.map(r => r.ms), ys = rows.map(r => r.error);
  const x0 = Math.log10(Math.min(...xs) * 0.8), x1 = Math.log10(Math.max(...xs) * 1.25);
  const y1 = Math.max(...ys) * 1.1;
  const X = v => m.l + (Math.log10(v) - x0) / (x1 - x0) * (w - m.l - m.r);
  const Y = v => h - m.b - v / y1 * (h - m.t - m.b);
  const ns = 'http://www.w3.org/2000/svg';
  const el = (t, a, p = svg) => { const e = document.createElementNS(ns, t); for (const k in a) e.setAttribute(k, a[k]); p.appendChild(e); return e; };
  svg.innerHTML = '';
  // grid & axes: recessive
  const ticks = [0.5, 1, 2, 5, 10, 20, 50, 100, 200, 500, 1000, 2000].filter(v => Math.log10(v) >= x0 && Math.log10(v) <= x1);
  ticks.forEach(v => { el('line', { x1: X(v), x2: X(v), y1: m.t, y2: h - m.b, stroke: css('--grid') }); el('text', { x: X(v), y: h - m.b + 16, 'text-anchor': 'middle' }).textContent = v; });
  const step = y1 > 20 ? 5 : y1 > 8 ? 2 : 1;
  for (let v = 0; v <= y1; v += step) { el('line', { x1: m.l, x2: w - m.r, y1: Y(v), y2: Y(v), stroke: css('--grid') }); el('text', { x: m.l - 8, y: Y(v) + 4, 'text-anchor': 'end' }).textContent = v; }
  el('line', { x1: m.l, x2: w - m.r, y1: h - m.b, y2: h - m.b, stroke: css('--border') });
  el('text', { x: (m.l + w - m.r) / 2, y: h - 8, 'text-anchor': 'middle', class: 'axis-title' }).textContent = 'ms a frame, 1920×1080 (log scale)';
  el('text', { x: 14, y: (m.t + h - m.b) / 2, 'text-anchor': 'middle', class: 'axis-title', transform: `rotate(-90 14 ${(m.t + h - m.b) / 2})` }).textContent = 'error, 8-bit steps';
  // the front, as a step line through the best
  const front = rows.filter(r => r.best).sort((a, b) => a.ms - b.ms);
  if (front.length > 1) {
    let d = `M${X(front[0].ms)},${Y(front[0].error)}`;
    for (let i = 1; i < front.length; i++) d += `H${X(front[i].ms)}V${Y(front[i].error)}`;
    el('path', { d, fill: 'none', stroke: css('--series-2'), 'stroke-width': 2, 'stroke-dasharray': '4 3', opacity: 0.7 });
  }
  // dots: best on top; a 2px surface ring keeps overlaps apart
  [...rows].sort((a, b) => a.best - b.best).forEach(r => {
    const g = el('g', { tabindex: 0, style: 'cursor:pointer' });
    el('circle', { cx: X(r.ms), cy: Y(r.error), r: 16, fill: 'transparent' }, g);
    el('circle', { cx: X(r.ms), cy: Y(r.error), r: 6, fill: css(r.best ? '--series-2' : '--series-1'), stroke: css('--surface-1'), 'stroke-width': 2 }, g);
    const show = () => {
      tip.innerHTML = `<b>${r.name}</b><span class="muted">${r.about}</span><br>${r.ms.toFixed(1)} ms · error ${r.error.toFixed(2)}${r.ran ? `<br><span class="muted">ran as ${r.ran}</span>` : ''}`;
      tip.style.display = 'block';
      const cw = document.getElementById('chart').clientWidth;
      tip.style.left = Math.min(X(r.ms) + 30, cw - 290) + 'px'; tip.style.top = (Y(r.error) + 20) + 'px';
      document.getElementById('tile-' + rows.indexOf(r)).classList.add('hl');
    };
    const hide = () => { tip.style.display = 'none'; document.querySelectorAll('.tile.hl').forEach(t => t.classList.remove('hl')); };
    g.addEventListener('pointerenter', show); g.addEventListener('focus', show);
    g.addEventListener('pointerleave', hide); g.addEventListener('blur', hide);
    g.addEventListener('click', () => document.getElementById('tile-' + rows.indexOf(r)).scrollIntoView({ behavior: 'smooth', block: 'center' }));
  });
  // direct labels on the front only, pushed apart vertically
  const placed = [];
  front.forEach(r => {
    let y = Y(r.error) - 10;
    while (placed.some(p => Math.abs(p.y - y) < 14 && Math.abs(p.x - X(r.ms)) < 140)) y -= 14;
    placed.push({ x: X(r.ms), y });
    const right = X(r.ms) > w - 170;
    el('text', { x: X(r.ms) + (right ? -10 : 10), y, 'text-anchor': right ? 'end' : 'start', class: 'label' }).textContent = r.name;
  });
}
scatter();
addEventListener('resize', scatter);
matchMedia('(prefers-color-scheme: dark)').addEventListener('change', scatter);

// ---- table ----
const cols = [
  { k: 'name', t: 'Method' }, { k: 'family', t: 'Kind' },
  { k: 'ms', t: 'ms a frame', num: true, bar: true }, { k: 'error', t: 'Error (mean)', num: true, bar: true },
  { k: 'edges', t: 'Edges', num: true }, { k: 'texture', t: 'Texture', num: true }, { k: 'thin', t: 'Thin', num: true }, { k: 'moving', t: 'Moving', num: true },
  { k: 'ran', t: 'Ran as' },
];
let sortKey = 'ms', asc = true;
function table() {
  const t = document.getElementById('table');
  const max = { ms: Math.max(...rows.map(r => r.ms)), error: Math.max(...rows.map(r => r.error)) };
  const sorted = [...rows].sort((a, b) => (a[sortKey] < b[sortKey] ? -1 : a[sortKey] > b[sortKey] ? 1 : 0) * (asc ? 1 : -1));
  t.innerHTML = '<thead><tr>' + cols.map(c => `<th class="${c.num ? 'num' : ''}" data-k="${c.k}" aria-sort="${c.k === sortKey ? (asc ? 'ascending' : 'descending') : 'none'}">${c.t}</th>`).join('') + '</tr></thead><tbody>' +
    sorted.map(r => '<tr>' + cols.map(c => {
      const v = r[c.k];
      if (c.k === 'name') return `<td${r.best ? ' class="best"' : ''} title="${r.about}">${v}</td>`;
      if (c.bar) {
        const pct = Math.max(2, v / max[c.k] * 100);
        return `<td class="num"><div class="cell-bar"><span>${v.toFixed(c.k === 'ms' ? 1 : 2)}</span><div class="track"><div class="fill" style="width:${pct}%"></div></div></div></td>`;
      }
      if (c.num) return `<td class="num">${v.toFixed(2)}</td>`;
      return `<td class="${c.k === 'family' ? 'fam' : c.k === 'ran' ? 'ran' : ''}">${v}</td>`;
    }).join('') + '</tr>').join('') + '</tbody>';
  t.querySelectorAll('th').forEach(th => th.addEventListener('click', () => {
    const k = th.dataset.k; asc = k === sortKey ? !asc : true; sortKey = k; table();
  }));
}
table();
</script>
</body>
</html>
"##;
