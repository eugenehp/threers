//! Every anti-aliasing method the renderer has, side by side: one scene
//! drawn with each, what each costs, how close each comes to a heavily
//! sampled reference and how much each flickers in motion — written as one
//! HTML page and opened in the browser.
//!
//! ```sh
//! cargo run --release --example aa_gallery
//! cargo run --release --example aa_gallery --features metalfx   # + MetalFX, on a Mac
//! AA_COMPARE=amd.json cargo run --release --example aa_gallery   # + another GPU's numbers
//! ```
//!
//! The page has the scene as each method draws it, with a loupe that
//! follows the pointer over every frame at once, a switch to the reference
//! or a difference map, and the loupe playing the motion test (the camera
//! creep) or the sliding box (the moving scene's last 16 frames, cropped
//! where its edge crosses; `#zoom=sliding` opens on it); cost against
//! error on one chart, the methods no other beats on both marked; and a
//! sortable table.
//!
//! **Cost** is the median of `AA_REPS` frames (default 7) through
//! `render_antialiased`, each timed alone, less the median of reading a frame
//! back, at 1920×1080 and 3840×2160 (`AA_4K=0` skips it) on a grid of
//! shadow-casting boxes (`AA_MESHES`, default 2000). On a Mac the GPU's load
//! is sampled before each method is timed; a page whose GPU was not idle
//! says so at the top, because the numbers are then the other work's too.
//!
//! **Error** is the mean absolute difference from a reference drawn at 4×
//! supersampling, 4× MSAA and 64 jittered samples, in 8-bit steps at
//! 256×256: a tilted box (edges), a receding mipmapped checker (texture), a
//! fan of sub-pixel wires (thin), and a box sliding across the frame
//! (moving, each frame against its own reference). Their mean is the
//! headline. Two more columns are not in it: a one-texel checker without
//! mipmaps (texture, worst case — mipmaps take most real textures out of
//! it), and **flicker**: the camera creeping a quarter pixel a frame, how far
//! each frame-to-frame change departs from the reference's.
//!
//! Writes `out/aa_gallery/index.html` and `results.json` beside it (or under
//! the directory given) and opens the page; `AA_NO_OPEN=1` only writes.
//! `AA_COMPARE` names another run's `results.json` (another GPU, say) whose
//! timings join the table and the chart. `AA_ONLY=Temporal,Learned` measures
//! only the methods whose names contain one of those.
use std::fmt::Write as _;
use std::sync::Arc;
use std::time::Instant;
use threers::postprocessing::PostAa;
use threers::prelude::*;
use threers::PixelFilter;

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

const fn m(
    name: &'static str,
    family: &'static str,
    about: &'static str,
    level: Antialias,
    post: PostAa,
) -> Method {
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
    Antialias::Custom {
        supersample,
        msaa,
        samples,
    }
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
        m("Learned temporal", "temporal", "Temporal, with a trained network choosing the blend, clip and reconstruction filter per pixel (up to 1920×1080; Temporal above, so its 4K cost is Temporal's).", A::Learned, P::None),
        m("Temporal upscale ½", "upscaling", "A quarter of the pixels a frame, rebuilt to full size over time (after FSR 2).", A::TemporalUpscale { scale: 0.5 }, P::None),
    ];
    #[cfg(all(feature = "metalfx", target_os = "macos"))]
    {
        use threers::metal::MetalUpscale;
        v.push(Method {
            engine: Engine::MetalFx(MetalUpscale::MetalFx),
            ..m(
                "MetalFX spatial ½",
                "upscaling",
                "Metal renderer at half size, MetalFX's spatial scaler.",
                A::Off,
                P::None,
            )
        });
        v.push(Method {
            engine: Engine::MetalFx(MetalUpscale::MetalFxTemporal),
            ..m(
                "MetalFX temporal ½",
                "upscaling",
                "Metal renderer at half size, jittered, MetalFX's temporal scaler.",
                A::Off,
                P::None,
            )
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
        (
            Antialias::Temporal
            | Antialias::Learned
            | Antialias::TemporalUpscale { .. }
            | Antialias::SmaaT2x,
            _,
        ) => 16,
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
            let v = if (i % t + i / t).is_multiple_of(2) {
                255
            } else {
                0
            };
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
    let mut plane = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(4.0, 4.0),
        Material::Basic(material),
    ));
    plane.rotate_x(-1.1);
    let mut s = Scene::new();
    s.background = Color::BLACK;
    s.add(plane);
    s
}

/// The checker as real textures are drawn: mipmapped and filtered, so a
/// method is judged on what is left once the texture itself has done its part.
fn texture_mipmapped() -> Scene {
    let mut tex = (*checker(512)).clone();
    tex.mag_filter = TextureFilter::Linear;
    tex.min_filter = TextureFilter::Linear;
    tex.mipmap_filter = Some(TextureFilter::Linear);
    let mut material = BasicMaterial::new(Color::WHITE);
    material.map = Some(Arc::new(tex));
    let mut plane = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(4.0, 4.0),
        Material::Basic(material),
    ));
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
    let mut floor = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(12.0, 12.0),
        Material::Basic(floor_m),
    ));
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
    let mut hr = HeadlessRenderer::builder()
        .size(Q, Q)
        .antialias(REFERENCE)
        .build()
        .expect("a GPU adapter");
    hr.set_accumulation_replay(true);
    hr.render_antialiased(&mut make(), &square_camera())
}

fn moving_reference() -> Vec<Vec<u8>> {
    let (mut s, id) = moving_scene();
    let mut hr = HeadlessRenderer::builder()
        .size(Q, Q)
        .antialias(custom(4, 4, 16))
        .build()
        .unwrap();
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

fn still(
    method: &Method,
    make: fn() -> Scene,
    camera: &PerspectiveCamera,
    (w, h): (u32, u32),
) -> (Vec<u8>, String) {
    let (mut draw, ran) = renderer(method, w, h);
    let mut s = make();
    let mut px = Vec::new();
    for _ in 0..warmup(method) {
        px = draw(&mut s, camera);
    }
    (px, ran)
}

/// The moving box's error over its last 16 frames, and those frames
/// cropped (`slide_crop`) for the page's sliding clip.
fn moving_error(method: &Method, truth: &[Vec<u8>]) -> (f64, Vec<Vec<u8>>) {
    let (mut draw, _) = renderer(method, Q, Q);
    let (mut s, id) = moving_scene();
    let (mut sum, mut frames) = (0.0, Vec::new());
    for (f, truth) in truth.iter().enumerate() {
        s.arena.get_mut(id).unwrap().position.x = moving_x(f);
        let px = draw(&mut s, &square_camera());
        if f >= MOVING_FRAMES - 16 {
            sum += error(&px, truth) / 16.0;
            frames.push(slide_crop(&px));
        }
    }
    (sum, frames)
}

/// The band of the moving box's frame its right edge crosses, the clips'
/// size.
fn slide_crop(px: &[u8]) -> Vec<u8> {
    let (w, h) = (CLIP.2, CLIP.3);
    let (x0, y0) = (Q - w, (Q - h) / 2);
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for y in y0..y0 + h {
        let i = ((y * Q + x0) * 4) as usize;
        out.extend_from_slice(&px[i..i + (w * 4) as usize]);
    }
    out
}

// ---- motion: flicker and the clips ----

const CREEP_FRAMES: usize = 12;
/// The part of the showcase the clips show, in its pixels: the wire fan's
/// hub against the floor's horizon.
const CLIP: (u32, u32, u32, u32) = (264, 84, 160, 100);

/// The showcase camera crept `k` quarter pixels to the right.
fn creep_camera(base: &PerspectiveCamera, k: usize) -> PerspectiveCamera {
    let mut c = base.clone();
    let px = 2.0 * 3.2 * (22.5f32).to_radians().tan() / SHOW.1 as f32;
    let dx = Vector3::new(k as f32 * 0.25 * px, 0.0, 0.0);
    c.position = base.position + dx;
    c.look_at(Vector3::new(0.0, -0.1, 0.0) + dx);
    c
}

fn crop(px: &[u8]) -> Vec<u8> {
    let (x0, y0, w, h) = CLIP;
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for y in y0..y0 + h {
        let i = ((y * SHOW.0 + x0) * 4) as usize;
        out.extend_from_slice(&px[i..i + (w * 4) as usize]);
    }
    out
}

fn creep_reference(base: &PerspectiveCamera) -> Vec<Vec<u8>> {
    let mut hr = HeadlessRenderer::builder()
        .size(SHOW.0, SHOW.1)
        .antialias(custom(4, 4, 16))
        .build()
        .unwrap();
    hr.set_accumulation_replay(true);
    let mut s = showcase().0;
    (0..CREEP_FRAMES)
        .map(|k| hr.render_antialiased(&mut s, &creep_camera(base, k)))
        .collect()
}

/// How far each frame-to-frame change departs from the reference's, in
/// 8-bit steps: shimmer and crawl, which a still frame cannot show. Also the
/// clip's frames.
fn flicker(method: &Method, base: &PerspectiveCamera, truth: &[Vec<u8>]) -> (f64, Vec<Vec<u8>>) {
    let (mut draw, _) = renderer(method, SHOW.0, SHOW.1);
    let mut s = showcase().0;
    // A temporal method starts from a settled history, as it would mid-shot.
    for _ in 0..warmup(method) {
        draw(&mut s, &creep_camera(base, 0));
    }
    let frames: Vec<Vec<u8>> = (0..CREEP_FRAMES)
        .map(|k| draw(&mut s, &creep_camera(base, k)))
        .collect();
    let mut sum = 0.0;
    for k in 1..CREEP_FRAMES {
        let (mut e, mut n) = (0.0f64, 0usize);
        for i in (0..frames[k].len()).filter(|i| i % 4 != 3) {
            let df = frames[k][i] as f64 - frames[k - 1][i] as f64;
            let dr = truth[k][i] as f64 - truth[k - 1][i] as f64;
            e += (df - dr).abs();
            n += 1;
        }
        sum += e / n as f64;
    }
    (
        sum / (CREEP_FRAMES - 1) as f64,
        frames.iter().map(|f| crop(f)).collect(),
    )
}

// ---- cost ----

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

/// The GPU's utilisation, as macOS reports it, after a moment's rest so it
/// is not still counting this program's last work.
fn gpu_busy() -> Option<u32> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    std::thread::sleep(std::time::Duration::from_millis(400));
    let out = std::process::Command::new("ioreg")
        .args(["-r", "-d", "1", "-c", "IOAccelerator"])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let at = text.find("\"Device Utilization %\"=")?;
    text[at + 23..]
        .split(|c: char| !c.is_ascii_digit())
        .next()?
        .parse()
        .ok()
}

/// Median ms to read a frame of this size back: subtracted from every
/// frame time, which `render_antialiased` reads back too.
fn readback_ms(w: u32, h: u32) -> f64 {
    let mut hr = HeadlessRenderer::builder().size(w, h).build().unwrap();
    let (mut s, c) = grid(16);
    hr.render(&mut s, &c);
    median(
        (0..9)
            .map(|_| {
                let t = Instant::now();
                let _ = hr.read_rgba();
                t.elapsed().as_secs_f64() * 1000.0
            })
            .collect(),
    )
}

fn cost(
    method: &Method,
    scene: &mut Scene,
    camera: &PerspectiveCamera,
    (w, h): (u32, u32),
    reps: u32,
    readback: f64,
) -> f64 {
    let (mut draw, _) = renderer(method, w, h);
    for _ in 0..2 {
        draw(scene, camera);
    }
    let times = (0..reps)
        .map(|_| {
            let t = Instant::now();
            draw(scene, camera);
            t.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    (median(times) - readback).max(0.0)
}

struct Row {
    method: Method,
    ran: String,
    ms: f64,
    ms4k: Option<f64>,
    busy: Option<u32>,
    /// edges, texture (mipmapped), thin, moving — the headline's four — then
    /// texture without mipmaps and flicker.
    errors: [f64; 6],
    image: String,
    clip: Vec<String>,
    /// The moving box's last frames, cropped.
    slide: Vec<String>,
}

impl Row {
    fn mean_error(&self) -> f64 {
        self.errors[..4].iter().sum::<f64>() / 4.0
    }
}

// ---- the page ----

fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = ((c[0] as u32) << 16)
            | ((*c.get(1).unwrap_or(&0) as u32) << 8)
            | *c.get(2).unwrap_or(&0) as u32;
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
    format!(
        "data:image/png;base64,{}",
        base64(&threers::utils::png::encode_png(w, h, rgba))
    )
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

fn opt(v: Option<f64>) -> String {
    v.map_or("null".into(), |v| format!("{v:.3}"))
}

/// This run as JSON: what `AA_COMPARE` reads back, and the page's data.
fn results_json(gpu: &str, machine: &str, meshes: usize, rows: &[Row]) -> String {
    let mut s = format!(
        "{{\"gpu\":{},\"machine\":{},\"meshes\":{meshes},\"rows\":[",
        json_str(gpu),
        json_str(machine)
    );
    for (i, r) in rows.iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        let e = r.errors;
        let _ = write!(
            s,
            "\n{{\"name\":{},\"family\":{},\"about\":{},\"ran\":{},\"ms\":{:.3},\"ms4k\":{},\"busy\":{},\
             \"edges\":{:.3},\"texture\":{:.3},\"thin\":{:.3},\"moving\":{:.3},\"texture_worst\":{:.3},\"flicker\":{:.3},\"error\":{:.3}}}",
            json_str(r.method.name),
            json_str(r.method.family),
            json_str(r.method.about),
            json_str(&r.ran),
            r.ms,
            opt(r.ms4k),
            r.busy.map_or("null".into(), |b| b.to_string()),
            e[0],
            e[1],
            e[2],
            e[3],
            e[4],
            e[5],
            r.mean_error()
        );
    }
    s.push_str("]}");
    s
}

/// The machine, as `sysctl`/`/proc` put it.
fn machine() -> String {
    let cmd = if cfg!(target_os = "macos") {
        std::process::Command::new("sysctl")
            .args(["-n", "machdep.cpu.brand_string"])
            .output()
            .ok()
    } else {
        std::process::Command::new("sh")
            .args(["-c", "grep -m1 'model name' /proc/cpuinfo | cut -d: -f2"])
            .output()
            .ok()
    };
    cmd.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown machine".into())
}

fn page(
    results: &str,
    others: &[String],
    rows: &[Row],
    reference_image: &str,
    (reference_clip, reference_slide): (&[String], &[String]),
    reps: u32,
) -> String {
    let tile = |name: &str,
                note: &str,
                image: &str,
                id: &str,
                clip: &[String],
                slide: &[String]| {
        let json = |v: &[String]| v.iter().map(|c| json_str(c)).collect::<Vec<_>>().join(",");
        let (frames, slides) = (json(clip), json(slide));
        format!(
            "<figure class=\"tile\" id=\"{id}\" data-image=\"{image}\" data-clip='[{frames}]' data-slide='[{slides}]'>\
             <div class=\"frame\" style=\"background-image:url({image})\"><div class=\"lens\"></div></div>\
             <div class=\"zoom\" style=\"background-image:url({image})\"></div><figcaption><b>{name}</b><span>{note}</span></figcaption></figure>"
        )
    };
    let mut tiles = tile(
        "Reference",
        "SSAA 4× + MSAA 4× + 64 samples",
        reference_image,
        "tile-ref",
        reference_clip,
        reference_slide,
    );
    for (i, r) in rows.iter().enumerate() {
        let note = format!(
            "{:.1} ms · error {:.2} · flicker {:.2}",
            r.ms,
            r.mean_error(),
            r.errors[5]
        );
        tiles.push_str(&tile(
            r.method.name,
            &note,
            &r.image,
            &format!("tile-{i}"),
            &r.clip,
            &r.slide,
        ));
    }
    TEMPLATE
        .replace("__RESULTS__", results)
        .replace("__OTHERS__", &format!("[{}]", others.join(",")))
        .replace("__TILES__", &tiles)
        .replace("__REPS__", &reps.to_string())
        .replace("__W__", &SHOW.0.to_string())
        .replace("__H__", &SHOW.1.to_string())
        .replace("__CX__", &CLIP.0.to_string())
        .replace("__CY__", &CLIP.1.to_string())
        .replace("__CW__", &CLIP.2.to_string())
        .replace("__CH__", &CLIP.3.to_string())
}

fn main() {
    let out = std::path::PathBuf::from(
        std::env::args()
            .nth(1)
            .unwrap_or_else(|| "out/aa_gallery".into()),
    );
    let meshes: usize = std::env::var("AA_MESHES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(2000);
    let reps: u32 = std::env::var("AA_REPS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(7);
    let four_k = std::env::var("AA_4K").map_or(true, |v| v != "0");
    let Ok(probe) = HeadlessRenderer::builder().size(8, 8).build() else {
        eprintln!("no GPU adapter; nothing to measure");
        return;
    };
    let info = probe.adapter_info();
    let gpu = format!("{} ({:?})", info.name, info.backend);
    drop(probe);
    let others: Vec<String> = std::env::var("AA_COMPARE")
        .ok()
        .into_iter()
        .flat_map(|p| p.split(',').map(str::to_string).collect::<Vec<_>>())
        .filter_map(|p| {
            std::fs::read_to_string(&p)
                .map_err(|e| eprintln!("AA_COMPARE {p}: {e}"))
                .ok()
        })
        .collect();

    let scenes: [fn() -> Scene; 5] = [edges, texture_mipmapped, thin, texture, texture];
    eprintln!("references…");
    let truths: Vec<Vec<u8>> = scenes[..4].iter().map(|&s| reference(s)).collect();
    let moving_truth = moving_reference();
    let (mut show, show_cam) = showcase();
    let reference_image = {
        let mut hr = HeadlessRenderer::builder()
            .size(SHOW.0, SHOW.1)
            .antialias(REFERENCE)
            .build()
            .unwrap();
        hr.set_accumulation_replay(true);
        png_uri(SHOW, &hr.render_antialiased(&mut show, &show_cam))
    };
    let creep_truth = creep_reference(&show_cam);
    let clip_size = (CLIP.2, CLIP.3);
    let reference_clip: Vec<String> = creep_truth
        .iter()
        .map(|f| png_uri(clip_size, &crop(f)))
        .collect();
    let reference_slide: Vec<String> = moving_truth[MOVING_FRAMES - 16..]
        .iter()
        .map(|f| png_uri(clip_size, &slide_crop(f)))
        .collect();
    let (mut big, big_cam) = grid(meshes);
    let readback = (
        readback_ms(1920, 1080),
        four_k.then(|| readback_ms(3840, 2160)),
    );
    eprintln!(
        "readback: {:.2} ms at 1080p{}",
        readback.0,
        readback
            .1
            .map_or(String::new(), |r| format!(", {r:.2} ms at 4K"))
    );

    // `AA_ONLY=Temporal,Learned`: just the methods whose names contain one
    // of these, for a quick comparison.
    let only: Option<Vec<String>> = std::env::var("AA_ONLY")
        .ok()
        .map(|v| v.split(',').map(str::to_string).collect());
    let mut rows = Vec::new();
    for method in methods().into_iter().filter(|m| {
        only.as_ref()
            .is_none_or(|o| o.iter().any(|w| m.name.contains(w.as_str())))
    }) {
        let busy = gpu_busy();
        let ms = cost(&method, &mut big, &big_cam, (1920, 1080), reps, readback.0);
        let ms4k = readback
            .1
            .map(|r| cost(&method, &mut big, &big_cam, (3840, 2160), reps.min(5), r));
        let mut errors = [0.0; 6];
        // edges, mipmapped texture, thin; then the moving box; then the
        // unmipmapped checker; then flicker.
        for (i, &make) in scenes[..3].iter().enumerate() {
            errors[i] = error(
                &still(&method, make, &square_camera(), (Q, Q)).0,
                &truths[i],
            );
        }
        let (moving, slide) = moving_error(&method, &moving_truth);
        errors[3] = moving;
        errors[4] = error(
            &still(&method, texture, &square_camera(), (Q, Q)).0,
            &truths[3],
        );
        let (flick, clip) = flicker(&method, &show_cam, &creep_truth);
        errors[5] = flick;
        let (shown, ran) = still(&method, || showcase().0, &show_cam, SHOW);
        let row = Row {
            method,
            ran,
            ms,
            ms4k,
            busy,
            errors,
            image: png_uri(SHOW, &shown),
            clip: clip.iter().map(|f| png_uri(clip_size, f)).collect(),
            slide: slide.iter().map(|f| png_uri(clip_size, f)).collect(),
        };
        eprintln!(
            "{:<28}{:>8.2} ms{}  error {:>5.2}  flicker {:>5.2}  (edges {:.2} texture {:.2} thin {:.2} moving {:.2} worst-texture {:.2}){}{}",
            method.name,
            ms,
            ms4k.map_or(String::new(), |m| format!(" {m:>8.2} ms 4K")),
            row.mean_error(),
            errors[5],
            errors[0],
            errors[1],
            errors[2],
            errors[3],
            errors[4],
            busy.map_or(String::new(), |b| format!("  gpu {b}% busy")),
            if row.ran.is_empty() { String::new() } else { format!("  [{}]", row.ran) }
        );
        rows.push(row);
    }

    std::fs::create_dir_all(&out).expect("output directory");
    let results = results_json(&gpu, &machine(), meshes, &rows);
    std::fs::write(out.join("results.json"), &results).expect("write the results");
    let html = page(
        &results,
        &others,
        &rows,
        &reference_image,
        (&reference_clip, &reference_slide),
        reps,
    );
    let index = out.join("index.html");
    std::fs::write(&index, html).expect("write the page");
    let path = std::fs::canonicalize(&index).unwrap();
    println!("wrote {}", path.display());
    if std::env::var("AA_NO_OPEN").is_ok_and(|v| v != "0") {
        return;
    }
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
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
  --surface-0: #f4f3f0; --surface-1: #fcfcfb; --border: #e2e0da; --grid: #ecebe7;
  --text-primary: #0b0b0b; --text-secondary: #52514e; --text-muted: #7a7975;
  --series-1: #2a78d6; --series-2: #eb6834; --bar-track: #ecebe7;
  --warn-bg: #fdf1e3; --warn-border: #eda100;
}
@media (prefers-color-scheme: dark) {
  :root:where(:not([data-theme="light"])) .viz-root {
    color-scheme: dark;
    --surface-0: #111110; --surface-1: #1a1a19; --border: #2e2e2c; --grid: #262624;
    --text-primary: #f0efec; --text-secondary: #c3c2b7; --text-muted: #8f8e86;
    --series-1: #3987e5; --series-2: #d95926; --bar-track: #262624;
    --warn-bg: #2b2110; --warn-border: #c98500;
  }
}
* { box-sizing: border-box; }
body { margin: 0; font: 14px/1.45 -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif; }
.viz-root { background: var(--surface-0); color: var(--text-primary); min-height: 100vh; padding: 28px 32px 64px; }
h1 { font-size: 22px; margin: 0 0 4px; }
h2 { font-size: 16px; margin: 36px 0 4px; }
p.sub, .note { color: var(--text-secondary); margin: 0 0 14px; max-width: 920px; }
.warn { background: var(--warn-bg); border: 1px solid var(--warn-border); border-radius: 8px; padding: 10px 14px; margin: 0 0 16px; max-width: 920px; }
.card { background: var(--surface-1); border: 1px solid var(--border); border-radius: 10px; padding: 16px; }
.controls { display: flex; flex-wrap: wrap; gap: 18px; align-items: center; margin: 0 0 12px; color: var(--text-secondary); font-size: 13px; }
.seg { display: inline-flex; border: 1px solid var(--border); border-radius: 8px; overflow: hidden; margin-left: 6px; }
.seg button { font: inherit; background: var(--surface-1); color: var(--text-secondary); border: 0; padding: 5px 10px; cursor: pointer; }
.seg button + button { border-left: 1px solid var(--border); }
.seg button[aria-pressed="true"] { background: var(--series-1); color: #fff; }
select { font: inherit; background: var(--surface-1); color: var(--text-primary); border: 1px solid var(--border); border-radius: 6px; padding: 3px 6px; margin-left: 6px; }
.ramp { display: inline-flex; align-items: center; gap: 6px; }
.ramp[hidden] { display: none; }
.ramp i { display: inline-block; width: 120px; height: 10px; border-radius: 3px; background: linear-gradient(90deg, #f4f3f0, #cde2fb, #86b6ef, #3987e5, #1c5cab, #0d366b); }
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
svg .axis-title { fill: var(--text-primary); }
svg .label { fill: var(--text-primary); }
.legend { display: flex; gap: 18px; color: var(--text-secondary); font-size: 13px; margin: 0 0 8px; flex-wrap: wrap; align-items: center; }
.legend i { display: inline-block; width: 10px; height: 10px; border-radius: 50%; margin-right: 6px; vertical-align: -1px; }
.tip { position: absolute; pointer-events: none; background: var(--surface-1); color: var(--text-primary); border: 1px solid var(--border);
  border-radius: 8px; padding: 8px 10px; font-size: 12px; box-shadow: 0 4px 16px rgba(0,0,0,.18); max-width: 290px; display: none; }
.tip b { display: block; margin-bottom: 2px; }
.tip .muted { color: var(--text-secondary); }
.table-wrap { overflow-x: auto; }
table { width: 100%; border-collapse: collapse; font-size: 13px; }
th { text-align: left; color: var(--text-secondary); font-weight: 600; padding: 6px 8px; border-bottom: 1px solid var(--border); cursor: pointer; user-select: none; white-space: nowrap; }
th.num, td.num { text-align: right; }
th[aria-sort="ascending"]::after { content: " ▲"; } th[aria-sort="descending"]::after { content: " ▼"; }
td { padding: 6px 8px; border-bottom: 1px solid var(--grid); vertical-align: middle; white-space: nowrap; }
td.dim { color: var(--text-secondary); }
tr:hover td { background: var(--grid); }
.cell-bar { display: flex; align-items: center; gap: 8px; justify-content: flex-end; }
.cell-bar .track { width: 80px; height: 8px; background: var(--bar-track); border-radius: 4px; overflow: hidden; }
.cell-bar .fill { height: 100%; background: var(--series-1); border-radius: 0 4px 4px 0; }
.best { color: var(--series-2); font-weight: 600; }
</style>
</head>
<body>
<div class="viz-root">
<h1>Anti-aliasing in threers</h1>
<p class="sub" id="sub"></p>
<div class="warn" id="warn" hidden></div>

<h2>The scene, drawn by each</h2>
<p class="note">Move the pointer over any frame: every frame zooms to the same spot below it, pixel for pixel. <b>Motion</b> plays the flicker test in the zoom: the camera creeping a quarter pixel a frame.</p>
<div class="controls">
  <span>Show<span class="seg" id="show"><button aria-pressed="true" data-v="method">Method</button><button aria-pressed="false" data-v="reference">Reference</button><button aria-pressed="false" data-v="diff">Difference</button></span></span>
  <span>Zoom<span class="seg" id="zoommode"><button aria-pressed="true" data-v="still">Still</button><button aria-pressed="false" data-v="motion">Motion</button><button aria-pressed="false" data-v="sliding">Sliding</button></span></span>
  <span class="ramp" id="ramp" hidden>difference: 0 <i></i> 48+ steps</span>
</div>
<div class="gallery" id="gallery">__TILES__</div>

<h2>Cost against error</h2>
<p class="note">Each dot is a method. Orange marks the methods nothing else beats on both speed and quality: the ones worth choosing between. Cost is on a log scale.</p>
<div class="card chart-wrap" id="chart">
  <div class="legend">
    <span><i style="background:var(--series-1)"></i>Method</span><span><i style="background:var(--series-2)"></i>Nothing faster is better</span>
    <span>Cost at<select id="res"><option value="ms">1920×1080</option><option value="ms4k">3840×2160</option></select></span>
    <span>on<select id="machine"></select></span>
  </div>
  <svg id="scatter" width="100%" height="460" role="img" aria-label="Scatter of each method's cost in milliseconds against its error"></svg>
  <div class="tip" id="tip"></div>
</div>

<h2>All the numbers</h2>
<p class="note">Click a column to sort. Error is the mean of edges, texture, thin and moving. Texture without mipmaps and flicker are shown beside it, not in it. "GPU busy" is the GPU's load just before that method was timed.</p>
<div class="card table-wrap"><table id="table"></table></div>
</div>

<script>
const here = __RESULTS__;
const others = __OTHERS__;
const rows = here.rows;
const css = n => getComputedStyle(document.querySelector('.viz-root')).getPropertyValue(n).trim();
const W = __W__, H = __H__, CLIP = { x: __CX__, y: __CY__, w: __CW__, h: __CH__ };

document.getElementById('sub').innerHTML =
  `Every method <code>HeadlessRenderer::render_antialiased</code> offers, on ${here.gpu}, ${here.machine}. Cost: median ms a frame of __REPS__, readback taken out, on ${here.meshes.toLocaleString()} shadow-casting boxes. Error and flicker: mean absolute difference from the reference in 8-bit steps. Lower is better everywhere.`;
const busy = rows.map(r => r.busy).filter(b => b != null);
if (busy.length && Math.max(...busy) > 20) {
  const w = document.getElementById('warn');
  w.hidden = false;
  w.textContent = `The GPU was not idle while this ran: up to ${Math.max(...busy)}% busy before a method was timed (median ${busy.sort((a, b) => a - b)[busy.length >> 1]}%). The timings include that other work; the errors do not depend on it.`;
}

// ---- tiles: method, reference or difference; still or motion ----
const tiles = [...document.querySelectorAll('.tile')];
const refTile = document.getElementById('tile-ref');
let show = 'method', zoomMode = 'still', lensAt = [0.68, 0.43];
const loadImg = src => new Promise(r => { const i = new Image(); i.onload = () => r(i); i.src = src; });
const pixels = async src => { const c = document.createElement('canvas'); c.width = W; c.height = H; const x = c.getContext('2d'); x.drawImage(await loadImg(src), 0, 0); return x.getImageData(0, 0, W, H); };
// Sequential, one hue: light where it matches, darker the further off.
const ramp = [[244,243,240],[205,226,251],[134,182,239],[57,135,229],[28,92,171],[13,54,107]];
function shade(t) { t = Math.min(1, t) * (ramp.length - 1); const i = Math.min(ramp.length - 2, Math.floor(t)), f = t - i; return ramp[i].map((v, k) => v + (ramp[i + 1][k] - v) * f); }
let diffs = null;
async function makeDiffs() {
  const ref = await pixels(refTile.dataset.image);
  diffs = new Map();
  for (const t of tiles) {
    const img = await pixels(t.dataset.image);
    const c = document.createElement('canvas'); c.width = W; c.height = H;
    const x = c.getContext('2d'), out = x.createImageData(W, H);
    for (let i = 0; i < W * H * 4; i += 4) {
      const d = (Math.abs(img.data[i] - ref.data[i]) + Math.abs(img.data[i + 1] - ref.data[i + 1]) + Math.abs(img.data[i + 2] - ref.data[i + 2])) / 3;
      const [r, g, b] = shade(d / 48);
      out.data[i] = r; out.data[i + 1] = g; out.data[i + 2] = b; out.data[i + 3] = 255;
    }
    x.putImageData(out, 0, 0);
    diffs.set(t, c.toDataURL());
  }
}
const clips = new Map(tiles.map(t => [t, JSON.parse(t.dataset.clip || '[]')]));
const slides = new Map(tiles.map(t => [t, JSON.parse(t.dataset.slide || '[]')]));
let clipFrame = 0, clipTimer = null;
function imageFor(t) { return show === 'reference' ? refTile.dataset.image : show === 'diff' ? diffs.get(t) : t.dataset.image; }
function render() {
  tiles.forEach(t => {
    const img = imageFor(t);
    t.querySelector('.frame').style.backgroundImage = `url(${img})`;
    const zoom = t.querySelector('.zoom');
    if (zoomMode === 'motion' || zoomMode === 'sliding') {
      const m = zoomMode === 'motion' ? clips : slides;
      const c = (show === 'reference' ? m.get(refTile) : m.get(t));
      if (c.length) zoom.style.backgroundImage = `url(${c[clipFrame % c.length]})`;
    } else {
      zoom.style.backgroundImage = `url(${img})`;
    }
  });
  setLens();
}
function setLens() {
  tiles.forEach(t => {
    const frame = t.querySelector('.frame'), zoom = t.querySelector('.zoom'), lens = t.querySelector('.lens');
    const fw = frame.clientWidth, zw = zoom.clientWidth, zh = zoom.clientHeight, scale = fw / W;
    if (zoomMode === 'sliding') {
      // A clip of the moving box, not of the frame above: no lens.
      const z = Math.min(zw / CLIP.w, zh / CLIP.h);
      zoom.style.backgroundSize = `${CLIP.w * z}px ${CLIP.h * z}px`;
      zoom.style.backgroundPosition = 'center';
      lens.style.width = '0px';
      return;
    }
    if (zoomMode === 'motion') {
      // The clip is its own image: fit it to the zoom.
      const z = Math.min(zw / CLIP.w, zh / CLIP.h);
      zoom.style.backgroundSize = `${CLIP.w * z}px ${CLIP.h * z}px`;
      zoom.style.backgroundPosition = 'center';
      Object.assign(lens.style, { left: CLIP.x * scale + 'px', top: CLIP.y * scale + 'px', width: CLIP.w * scale + 'px', height: CLIP.h * scale + 'px' });
      return;
    }
    const Z = 4, sw = zw / Z, sh = zh / Z;
    const sx = Math.min(Math.max(lensAt[0] * W - sw / 2, 0), W - sw), sy = Math.min(Math.max(lensAt[1] * H - sh / 2, 0), H - sh);
    zoom.style.backgroundSize = `${W * Z}px ${H * Z}px`;
    zoom.style.backgroundPosition = `${-sx * Z}px ${-sy * Z}px`;
    Object.assign(lens.style, { left: sx * scale + 'px', top: sy * scale + 'px', width: sw * scale + 'px', height: sh * scale + 'px' });
  });
}
document.querySelectorAll('.frame').forEach(f => f.addEventListener('pointermove', e => {
  if (zoomMode !== 'still') return;
  const b = f.getBoundingClientRect();
  lensAt = [(e.clientX - b.left) / b.width, (e.clientY - b.top) / b.height];
  setLens();
}));
function segmented(id, onChange) {
  const el = document.getElementById(id);
  el.querySelectorAll('button').forEach(b => b.addEventListener('click', async () => {
    el.querySelectorAll('button').forEach(o => o.setAttribute('aria-pressed', String(o === b)));
    await onChange(b.dataset.v);
  }));
}
segmented('show', async v => { show = v; if (v === 'diff' && !diffs) await makeDiffs(); document.getElementById('ramp').hidden = v !== 'diff'; render(); });
segmented('zoommode', v => {
  zoomMode = v;
  clearInterval(clipTimer);
  if (v !== 'still') clipTimer = setInterval(() => { clipFrame++; render(); }, 160);
  render();
});
addEventListener('resize', setLens);
render();
// `#show=diff&zoom=motion` opens on those views: for links, and screenshots.
{
  const want = new URLSearchParams(location.hash.slice(1));
  for (const [id, key] of [['show', 'show'], ['zoommode', 'zoom']]) {
    const b = want.get(key) && document.querySelector(`#${id} button[data-v="${want.get(key)}"]`);
    if (b) b.click();
  }
}

// ---- scatter ----
const machines = [here, ...others];
const sel = document.getElementById('machine');
machines.forEach((m, i) => sel.add(new Option(m.gpu, i)));
function pointsFor() {
  const m = machines[+sel.value], key = document.getElementById('res').value;
  const byName = new Map(m.rows.map(r => [r.name, r]));
  // Errors are this run's; cost is the chosen machine's.
  const pts = rows.map(r => ({ r, x: byName.get(r.name)?.[key], y: r.error })).filter(p => p.x != null && p.x > 0);
  pts.forEach(p => p.best = !pts.some(o => o !== p && o.x <= p.x && o.y <= p.y && (o.x < p.x || o.y < p.y)));
  return { pts, label: `${key === 'ms' ? '1920×1080' : '3840×2160'}, ${m.gpu}` };
}
function scatter() {
  const svg = document.getElementById('scatter'), tip = document.getElementById('tip');
  const { pts, label } = pointsFor();
  svg.innerHTML = '';
  if (!pts.length) return;
  const w = svg.clientWidth, h = 460, m = { l: 56, r: 24, t: 12, b: 46 };
  const xs = pts.map(p => p.x), ys = pts.map(p => p.y);
  const x0 = Math.log10(Math.min(...xs) * 0.8), x1 = Math.log10(Math.max(...xs) * 1.25), y1 = Math.max(...ys) * 1.1;
  const X = v => m.l + (Math.log10(v) - x0) / (x1 - x0) * (w - m.l - m.r);
  const Y = v => h - m.b - v / y1 * (h - m.t - m.b);
  const ns = 'http://www.w3.org/2000/svg';
  const el = (t, a, p = svg) => { const e = document.createElementNS(ns, t); for (const k in a) e.setAttribute(k, a[k]); p.appendChild(e); return e; };
  [0.5, 1, 2, 5, 10, 20, 50, 100, 200, 500, 1000, 2000, 5000].filter(v => Math.log10(v) >= x0 && Math.log10(v) <= x1).forEach(v => {
    el('line', { x1: X(v), x2: X(v), y1: m.t, y2: h - m.b, stroke: css('--grid') });
    el('text', { x: X(v), y: h - m.b + 16, 'text-anchor': 'middle' }).textContent = v;
  });
  const step = y1 > 20 ? 5 : y1 > 8 ? 2 : 1;
  for (let v = 0; v <= y1; v += step) { el('line', { x1: m.l, x2: w - m.r, y1: Y(v), y2: Y(v), stroke: css('--grid') }); el('text', { x: m.l - 8, y: Y(v) + 4, 'text-anchor': 'end' }).textContent = v; }
  el('line', { x1: m.l, x2: w - m.r, y1: h - m.b, y2: h - m.b, stroke: css('--border') });
  el('text', { x: (m.l + w - m.r) / 2, y: h - 8, 'text-anchor': 'middle', class: 'axis-title' }).textContent = `ms a frame, ${label} (log scale)`;
  el('text', { x: 14, y: (m.t + h - m.b) / 2, 'text-anchor': 'middle', class: 'axis-title', transform: `rotate(-90 14 ${(m.t + h - m.b) / 2})` }).textContent = 'error, 8-bit steps';
  const front = pts.filter(p => p.best).sort((a, b) => a.x - b.x);
  if (front.length > 1) {
    let d = `M${X(front[0].x)},${Y(front[0].y)}`;
    for (let i = 1; i < front.length; i++) d += `H${X(front[i].x)}V${Y(front[i].y)}`;
    el('path', { d, fill: 'none', stroke: css('--series-2'), 'stroke-width': 2, 'stroke-dasharray': '4 3', opacity: 0.7 });
  }
  [...pts].sort((a, b) => a.best - b.best).forEach(p => {
    const r = p.r, i = rows.indexOf(r);
    const g = el('g', { tabindex: 0, style: 'cursor:pointer' });
    el('circle', { cx: X(p.x), cy: Y(p.y), r: 16, fill: 'transparent' }, g);
    el('circle', { cx: X(p.x), cy: Y(p.y), r: 6, fill: css(p.best ? '--series-2' : '--series-1'), stroke: css('--surface-1'), 'stroke-width': 2 }, g);
    const showTip = () => {
      tip.innerHTML = `<b>${r.name}</b><span class="muted">${r.about}</span><br>${p.x.toFixed(1)} ms · error ${r.error.toFixed(2)} · flicker ${r.flicker.toFixed(2)}${r.ran ? `<br><span class="muted">ran as ${r.ran}</span>` : ''}`;
      tip.style.display = 'block';
      const cw = document.getElementById('chart').clientWidth;
      tip.style.left = Math.min(X(p.x) + 30, cw - 300) + 'px'; tip.style.top = (Y(p.y) + 40) + 'px';
      document.getElementById('tile-' + i).classList.add('hl');
    };
    const hide = () => { tip.style.display = 'none'; document.querySelectorAll('.tile.hl').forEach(t => t.classList.remove('hl')); };
    g.addEventListener('pointerenter', showTip); g.addEventListener('focus', showTip);
    g.addEventListener('pointerleave', hide); g.addEventListener('blur', hide);
    g.addEventListener('click', () => document.getElementById('tile-' + i).scrollIntoView({ behavior: 'smooth', block: 'center' }));
  });
  const placed = [];
  front.forEach(p => {
    let y = Y(p.y) - 10;
    while (placed.some(q => Math.abs(q.y - y) < 14 && Math.abs(q.x - X(p.x)) < 150)) y -= 14;
    placed.push({ x: X(p.x), y });
    const right = X(p.x) > w - 170;
    el('text', { x: X(p.x) + (right ? -10 : 10), y, 'text-anchor': right ? 'end' : 'start', class: 'label' }).textContent = p.r.name;
  });
}
['res', 'machine'].forEach(id => document.getElementById(id).addEventListener('change', () => { scatter(); table(); }));
scatter();
addEventListener('resize', scatter);
matchMedia('(prefers-color-scheme: dark)').addEventListener('change', scatter);

// ---- table ----
others.forEach((m, j) => { const by = new Map(m.rows.map(r => [r.name, r])); rows.forEach(r => { r['other' + j] = by.get(r.name)?.ms ?? null; }); });
const cols = [
  { k: 'name', t: 'Method' }, { k: 'family', t: 'Kind', dim: true },
  { k: 'ms', t: 'ms 1080p', num: true, bar: true }, { k: 'ms4k', t: 'ms 4K', num: true, bar: true },
  ...others.map((m, j) => ({ k: 'other' + j, t: `ms 1080p, ${m.gpu}`, num: true, bar: true })),
  { k: 'error', t: 'Error', num: true, bar: true },
  { k: 'edges', t: 'Edges', num: true }, { k: 'texture', t: 'Texture', num: true }, { k: 'thin', t: 'Thin', num: true }, { k: 'moving', t: 'Moving', num: true },
  { k: 'texture_worst', t: 'Texture, no mips', num: true }, { k: 'flicker', t: 'Flicker', num: true, bar: true },
  { k: 'busy', t: 'GPU busy %', num: true }, { k: 'ran', t: 'Ran as', dim: true },
];
let sortKey = 'ms', asc = true;
function table() {
  const t = document.getElementById('table');
  const { pts } = pointsFor();
  const best = new Set(pts.filter(p => p.best).map(p => p.r.name));
  const max = {};
  cols.filter(c => c.bar).forEach(c => { max[c.k] = Math.max(...rows.map(r => r[c.k] ?? 0)); });
  const key = r => r[sortKey] ?? (asc ? Infinity : -Infinity);
  const sorted = [...rows].sort((a, b) => (key(a) < key(b) ? -1 : key(a) > key(b) ? 1 : 0) * (asc ? 1 : -1));
  t.innerHTML = '<thead><tr>' + cols.map(c => `<th class="${c.num ? 'num' : ''}" data-k="${c.k}" aria-sort="${c.k === sortKey ? (asc ? 'ascending' : 'descending') : 'none'}">${c.t}</th>`).join('') + '</tr></thead><tbody>' +
    sorted.map(r => '<tr>' + cols.map(c => {
      const v = r[c.k];
      if (c.k === 'name') return `<td${best.has(r.name) ? ' class="best"' : ''} title="${r.about}">${v}</td>`;
      if (v == null || v === '') return `<td class="${c.num ? 'num' : ''} dim">—</td>`;
      if (c.bar) {
        const pct = Math.max(2, v / max[c.k] * 100);
        return `<td class="num"><div class="cell-bar"><span>${v.toFixed(c.k.startsWith('ms') || c.k.startsWith('other') ? 1 : 2)}</span><div class="track"><div class="fill" style="width:${pct}%"></div></div></div></td>`;
      }
      if (c.num) return `<td class="num">${c.k === 'busy' ? v : v.toFixed(2)}</td>`;
      return `<td class="${c.dim ? 'dim' : ''}">${v}</td>`;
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
