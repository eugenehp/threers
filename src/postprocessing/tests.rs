//! The composer and its passes, natively: sequencing against three.js's
//! rules, each pass's effect measured in the pixels, and the seeded
//! randomness against three.js's draw order.

use super::*;
use crate::renderer::readback;
use crate::{
    AmbientLight, BasicMaterial, BoxGeometry, Color, DirectionalLight, Mesh, Object3D,
    OrthographicCamera, PerspectiveCamera, PlaneGeometry, Scene, StandardMaterial, Vector3,
};

const W: u32 = 64;
const H: u32 = 64;
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

struct Rig {
    gpu: crate::gpu::GpuContext,
    renderer: crate::Renderer,
}

fn rig(what: &str) -> Option<Rig> {
    let gpu = crate::gpu::testing::context(what)?;
    let renderer = crate::Renderer::new(gpu.device.clone(), gpu.queue.clone(), FORMAT, W, H);
    Some(Rig { gpu, renderer })
}

impl Rig {
    /// One frame of `passes` after a RenderPass, into an 8-bit screen target;
    /// RGBA bytes, top row first.
    fn frame(
        &mut self,
        scene: &mut Scene,
        camera: &dyn crate::cameras::Camera,
        passes: Vec<Box<dyn Pass>>,
    ) -> Vec<u8> {
        let mut composer = EffectComposer::with_size(W, H);
        composer.add_pass(RenderPass::new());
        for p in passes {
            composer.add_boxed(p);
        }
        self.run(&mut composer, scene, camera)
    }

    /// Two frames a sixtieth of a second apart (so an accumulating pass has
    /// a history); the second's pixels.
    fn run(
        &mut self,
        composer: &mut EffectComposer,
        scene: &mut Scene,
        camera: &dyn crate::cameras::Camera,
    ) -> Vec<u8> {
        let screen = Target::new(&mut self.renderer, W, H, FORMAT);
        for _ in 0..2 {
            composer.render_frame(
                &mut self.renderer,
                &mut [&mut *scene],
                &[camera],
                &Screen::Target(screen.clone()),
                Some(1.0 / 60.0),
            );
        }
        readback::texture_bytes(
            &self.gpu.device,
            &self.gpu.queue,
            &screen.render_target().color_texture,
        )
    }
}

fn px(bytes: &[u8], x: u32, y: u32) -> [u8; 4] {
    let i = ((y * W + x) * 4) as usize;
    [bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]
}

fn front() -> OrthographicCamera {
    let mut c = OrthographicCamera::new(-1.0, 1.0, 1.0, -1.0, 0.1, 10.0);
    c.position = Vector3::new(0.0, 0.0, 5.0);
    c.look_at(Vector3::ZERO);
    c
}

/// A white square on a dark background, left of centre: (x 16..32, y 16..48).
fn square(background: Color) -> (Scene, crate::core::ObjectId) {
    let mut scene = Scene::new();
    scene.background = background;
    let mut q = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(0.5, 1.0),
        BasicMaterial::new(Color::WHITE).into(),
    ));
    q.position = Vector3::new(-0.25, 0.0, 0.0);
    let id = scene.add(q);
    (scene, id)
}

fn differ(a: &[u8], b: &[u8]) -> usize {
    a.as_chunks::<4>()
        .0
        .iter()
        .zip(b.as_chunks::<4>().0)
        .filter(|(x, y)| {
            x.iter()
                .zip(y.iter())
                .take(3)
                .any(|(p, q)| p.abs_diff(*q) > 2)
        })
        .count()
}

// ---- the composer's rules --------------------------------------------------

/// three.js `EffectComposer.render`: the last *enabled* pass gets
/// `renderToScreen`, the buffers swap after a pass that needs it and not
/// after one that does not, and `insertPass` / `removePass` keep the order.
#[test]
fn the_composer_follows_three_js_sequencing() {
    let mut c = EffectComposer::with_size(W, H);
    c.add_pass(RenderPass::new());
    c.add_pass(ShaderPass::copy());
    let mut disabled = ShaderPass::copy();
    disabled.state.enabled = false;
    c.add_pass(disabled);
    assert!(!c.is_last_enabled_pass(0));
    assert!(
        c.is_last_enabled_pass(1),
        "a disabled pass after it does not count"
    );
    c.insert_boxed(Box::new(FilmPass::default()), 1);
    assert_eq!(
        c.pass_names(),
        ["RenderPass", "FilmPass", "ShaderPass", "ShaderPass"]
    );
    let removed = c.remove_pass(1).expect("removed");
    assert_eq!(removed.name(), "FilmPass");
    c.set_pixel_ratio(2.0);
    assert_eq!(c.drawing_size(), (2 * W, 2 * H));

    let Some(mut r) = rig("composer sequencing") else {
        return;
    };
    let (mut scene, _) = square(Color::BLACK);
    c.set_pixel_ratio(1.0);
    let before_write = {
        c.ensure_buffers(&mut r.renderer);
        c.write_buffer().unwrap().id()
    };
    let screen = Target::new(&mut r.renderer, W, H, FORMAT);
    c.render_frame(
        &mut r.renderer,
        &mut [&mut scene],
        &[&front()],
        &Screen::Target(screen),
        Some(0.0),
    );
    // RenderPass does not swap; the copy does: one swap in all.
    assert_ne!(c.write_buffer().unwrap().id(), before_write);
    assert!(c.passes()[1].state().render_to_screen);
    assert!(!c.passes()[0].state().render_to_screen);
}

/// A pass that draws itself runs in the chain, with the read buffer as its
/// input and — as the last pass — the screen as its target.
#[test]
fn a_draw_pass_runs_in_the_chain() {
    let Some(mut r) = rig("draw pass") else {
        return;
    };
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let seen = calls.clone();
    let draw = DrawPass::new("flat", move |ctx| {
        seen.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        assert_eq!((ctx.width, ctx.height), (W, H));
        let _ = crate::renderer::fullscreen::begin_with(
            ctx.encoder,
            ctx.target,
            crate::renderer::fullscreen::Load::Clear,
            wgpu::Color {
                r: 0.0,
                g: 1.0,
                b: 0.0,
                a: 1.0,
            },
            "flat",
        );
    });
    let (mut scene, _) = square(Color::BLACK);
    let out = r.frame(&mut scene, &front(), vec![Box::new(draw)]);
    // `frame` renders twice.
    assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 2);
    let p = px(&out, W / 2, H / 2);
    assert!(
        p[1] > 200 && p[0] < 40,
        "the draw pass's green did not reach the screen: {p:?}"
    );
}

// ---- randomness ------------------------------------------------------------

/// GlitchPass draws three.js's numbers in three.js's order: the heightmap,
/// sixteen for the UUIDs of the objects its constructor makes, the trigger,
/// then per frame the seed and the glitch.
#[test]
fn glitch_pass_draws_three_js_numbers_in_three_js_order() {
    let _guard = random_lock();
    random::seed_random(42);
    let p = GlitchPass::new(4);
    let mut lcg = Lcg(42);
    for &h in p.height_map() {
        assert_eq!(h, lcg.next() as f32);
    }
    for _ in 0..16 {
        lcg.next();
    }
    let rand_x = 120 + (lcg.next() * 121.0).floor() as i64;
    assert_eq!(p.rand_x, rand_x);
    let mut p = p;
    p.step();
    // Frame 0 is a trigger: seed, amount, angle, seed_x, seed_y, distortions.
    let seed = lcg.next() as f32;
    assert_eq!(p.uniforms.f("seed"), seed);
    assert_eq!(p.uniforms.f("amount"), (lcg.next() / 30.0) as f32);
    random::unseed_random();
}

/// SSAOPass builds three.js's kernel and noise from the stream: the kernel
/// first, then SimplexNoise's 256-entry permutation, then the coordinates.
#[test]
fn ssao_kernel_is_three_js_kernel() {
    let _guard = random_lock();
    random::seed_random(0x5a00426);
    let p = SsaoPass::new(0, 0, W, H, 4);
    let mut lcg = Lcg(0x5a00426);
    for (i, k) in p.kernel().iter().enumerate() {
        let (x, y, z) = (lcg.next() * 2.0 - 1.0, lcg.next() * 2.0 - 1.0, lcg.next());
        let len = (x * x + y * y + z * z).sqrt();
        let s = i as f64 / 4.0;
        let s = 0.1 + 0.9 * s * s;
        assert_eq!(
            *k,
            [
                (x / len * s) as f32,
                (y / len * s) as f32,
                (z / len * s) as f32
            ]
        );
    }
    random::unseed_random();
    assert!(p.noise().iter().all(|v| v.is_finite() && v.abs() <= 1.0));
}

struct Lcg(u32);
impl Lcg {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(1664525).wrapping_add(1013904223);
        self.0 as f64 / 4294967296.0
    }
}

/// The stream is global: tests that draw from it take turns.
fn random_lock() -> std::sync::MutexGuard<'static, ()> {
    random::test_lock()
}

// ---- the passes, in pixels -------------------------------------------------

/// UnrealBloomPass lights the background beside a bright square and leaves
/// the far background alone; with a threshold above the square, nothing.
#[test]
fn unreal_bloom_glows_round_bright_areas() {
    let Some(mut r) = rig("unreal bloom") else {
        return;
    };
    let (mut scene, _) = square(Color::new(0.02, 0.02, 0.02));
    // The baseline is the same pass at strength 0: as the last pass it copies
    // the frame with a MeshBasicMaterial (sRGB on the screen) first.
    let plain = r.frame(
        &mut scene,
        &front(),
        vec![Box::new(UnrealBloomPass::new(W, H, 0.0, 0.0, 0.5))],
    );
    let bloom = r.frame(
        &mut scene,
        &front(),
        vec![Box::new(UnrealBloomPass::new(W, H, 1.5, 0.0, 0.5))],
    );
    let none = r.frame(
        &mut scene,
        &front(),
        vec![Box::new(UnrealBloomPass::new(W, H, 1.5, 0.4, 1.5))],
    );
    let beside = |b: &[u8]| px(b, 34, 32)[0] as i32;
    assert!(
        beside(&bloom) > beside(&plain) + 10,
        "no glow: {} vs {}",
        beside(&bloom),
        beside(&plain)
    );
    // Falling off: far less at the frame's far corner than beside it.
    let far = px(&bloom, 62, 1)[0] as i32 - px(&plain, 62, 1)[0] as i32;
    assert!(
        far * 4 < beside(&bloom) - beside(&plain),
        "no fall-off: {far} at the far corner"
    );
    assert!(
        beside(&none) <= beside(&plain) + 2,
        "bloom below a threshold above the square"
    );
    // `radius` moves the weight from the sharp mips to the wide ones.
    let mut wide = UnrealBloomPass::new(W, H, 1.5, 0.0, 0.5);
    assert!(wide.set("radius", ParamValue::Float(1.0)));
    let wide = r.frame(&mut scene, &front(), vec![Box::new(wide)]);
    assert!(
        differ(&bloom, &wide) > 50,
        "radius did not change the bloom"
    );
}

/// Every SSAOPass output draws something of its own: Depth the linearised
/// depth (it used to copy a target nothing rendered), Normal the normals,
/// SSAO and Blur the occlusion, Default the beauty darkened in the crease.
#[test]
fn ssao_outputs_each_draw_their_buffer() {
    let _guard = random_lock();
    let Some(mut r) = rig("ssao outputs") else {
        return;
    };
    let mut scene = Scene::new();
    scene.background = Color::new(0.5, 0.5, 0.5);
    scene.add_light(AmbientLight::new(Color::WHITE, 1.0));
    let mut floor = Object3D::mesh(Mesh::new(
        BoxGeometry::new(6.0, 0.2, 6.0),
        StandardMaterial::new(Color::WHITE).into(),
    ));
    floor.position = Vector3::new(0.0, -0.6, 0.0);
    scene.add(floor);
    scene.add(Object3D::mesh(Mesh::new(
        BoxGeometry::new(1.0, 1.0, 1.0),
        StandardMaterial::new(Color::WHITE).into(),
    )));
    let mut camera = PerspectiveCamera::new(50.0, 1.0, 0.1, 20.0);
    camera.position = Vector3::new(1.6, 1.2, 2.6);
    camera.look_at(Vector3::new(0.0, -0.2, 0.0));
    let frame = |r: &mut Rig, scene: &mut Scene, output: i32| {
        let mut p = SsaoPass::new(0, 0, W, H, 32);
        p.kernel_radius = 1.5;
        p.output = output;
        r.frame(scene, &camera, vec![Box::new(p)])
    };
    let outs: Vec<Vec<u8>> = (0..5).map(|o| frame(&mut r, &mut scene, o)).collect();
    for (a, an) in outs
        .iter()
        .zip(["Default", "SSAO", "Blur", "Depth", "Normal"])
    {
        let distinct: std::collections::HashSet<[u8; 4]> = a
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| [p[0], p[1], p[2], p[3]])
            .collect();
        assert!(
            distinct.len() > 3,
            "OUTPUT.{an} is flat ({} colours)",
            distinct.len()
        );
    }
    for i in 0..5 {
        for j in i + 1..5 {
            assert!(
                differ(&outs[i], &outs[j]) > 100,
                "outputs {i} and {j} are the same picture"
            );
        }
    }
    // Depth: nearer is brighter (1 - linear depth), the background black.
    let depth = &outs[3];
    assert!(px(depth, W / 2, H / 2)[0] > px(depth, 2, 2)[0]);
}

/// OutlinePass draws its edge round the selected object only, in the visible
/// colour, and in the hidden colour where something in front hides it.
#[test]
fn outline_draws_round_the_selection() {
    let Some(mut r) = rig("outline") else { return };
    let mut scene = Scene::new();
    scene.background = Color::BLACK;
    let mut a = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(0.5, 0.5),
        BasicMaterial::new(Color::new(0.2, 0.2, 0.2)).into(),
    ));
    a.position = Vector3::new(-0.5, 0.0, 0.0);
    let selected = scene.add(a);
    let mut b = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(0.5, 0.5),
        BasicMaterial::new(Color::new(0.2, 0.2, 0.2)).into(),
    ));
    b.position = Vector3::new(0.5, 0.0, 0.0);
    scene.add(b);
    // An occluder over the selection's top-left corner.
    let mut c = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(0.4, 0.4),
        BasicMaterial::new(Color::new(0.2, 0.2, 0.2)).into(),
    ));
    c.position = Vector3::new(-0.75, 0.25, 1.0);
    scene.add(c);
    let mut outline = OutlinePass::new(W, H, 0, 0, vec![selected]);
    outline.visible_edge_color = Color::new(1.0, 0.0, 0.0);
    outline.hidden_edge_color = Color::new(0.0, 0.0, 1.0);
    outline.edge_strength = 6.0;
    let plain = r.frame(&mut scene, &front(), vec![Box::new(ShaderPass::copy())]);
    let out = r.frame(&mut scene, &front(), vec![Box::new(outline)]);
    // Bottom edge of the selection (y = -0.25 → row 40): red appears.
    let red_rows = (14..30)
        .filter(|&x| px(&out, x, 40)[0] as i32 > px(&plain, x, 40)[0] as i32 + 30)
        .count();
    assert!(red_rows > 6, "no visible edge under the selection");
    // The unselected square's edge is untouched.
    let other = (34..50)
        .filter(|&x| {
            differ(
                &out[((40 * W + x) * 4) as usize..][..4],
                &plain[((40 * W + x) * 4) as usize..][..4],
            ) > 0
        })
        .count();
    assert_eq!(other, 0, "the outline reached the unselected square");
    // The selection's top edge (row 24, from x = 8) runs under the occluder
    // (x up to 14.4, rows 17.6..30.4) for its first few pixels: hidden colour
    // there, the visible colour once it comes out (x = 20).
    let blue_over_red = |x, y| px(&out, x, y)[2] as i32 - px(&out, x, y)[0] as i32;
    let hidden = (20..24).any(|y| (9..14).any(|x| blue_over_red(x, y) > 20));
    assert!(hidden, "no hidden-colour edge behind the occluder");
    let visible = (20..24).any(|y| blue_over_red(20, y) < -20);
    assert!(
        visible,
        "no visible-colour edge where the top edge comes out"
    );
}

/// MaskPass confines the passes up to ClearMaskPass to what its scene covers:
/// a ClearPass inside the mask clears only the square.
#[test]
fn mask_pass_confines_the_passes_between() {
    let Some(mut r) = rig("mask pass") else {
        return;
    };
    let (mut scene, _) = square(Color::new(0.3, 0.3, 0.3));
    let mut composer = EffectComposer::with_size(W, H);
    composer.add_pass(RenderPass::new());
    composer.add_pass(MaskPass::new(0, 0));
    composer.add_pass(ClearPass::new(Some(Color::new(1.0, 0.0, 0.0)), 1.0));
    composer.add_pass(ClearMaskPass::new());
    composer.add_pass(ShaderPass::copy());
    let out = r.run(&mut composer, &mut scene, &front());
    let inside = px(&out, 24, 32);
    let outside = px(&out, 50, 32);
    assert!(
        inside[0] > 200 && inside[1] < 40,
        "inside the mask is not the clear colour: {inside:?}"
    );
    assert!(
        outside[0] < 120 && outside[0] == outside[1],
        "outside the mask changed: {outside:?}"
    );
}

/// Each knob moves the frame: a pass's parameter set by name reaches its
/// shader. One frame with the default, one with the knob moved.
#[test]
fn pass_parameters_reach_their_shaders() {
    let _guard = random_lock();
    let Some(mut r) = rig("pass parameters") else {
        return;
    };
    let mut scene = Scene::new();
    scene.background = Color::new(0.1, 0.1, 0.1);
    scene.add_light(AmbientLight::new(Color::WHITE, 0.3));
    scene.add_light(
        DirectionalLight::new(Color::WHITE, 2.0)
            .with_direction(Vector3::new(-0.5, -0.7, -0.5).normalize()),
    );
    scene.add(Object3D::mesh(Mesh::new(
        crate::SphereGeometry::new(0.8, 32, 16),
        StandardMaterial::new(Color::from_hex(0x9aa0a6)).into(),
    )));
    // A wall just behind the sphere, for the occlusion passes to find.
    let mut wall = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(8.0, 8.0),
        StandardMaterial::new(Color::WHITE).into(),
    ));
    wall.position = Vector3::new(0.0, 0.0, -0.9);
    scene.add(wall);
    let mut camera = PerspectiveCamera::new(50.0, 1.0, 0.1, 10.0);
    camera.position = Vector3::new(0.9, 0.9, 2.4);
    camera.look_at(Vector3::ZERO);
    type Make = fn() -> Box<dyn Pass>;
    let cases: Vec<(&str, Make, &str, ParamValue)> = vec![
        // Weak, so neither frame saturates: the additive blend multiplies
        // the bloom by its alpha, strength × Σ factors, as three.js's does.
        (
            "UnrealBloomPass",
            || Box::new(UnrealBloomPass::new(W, H, 0.02, 0.4, 0.1)),
            "strength",
            ParamValue::Float(0.1),
        ),
        (
            "UnrealBloomPass",
            || Box::new(UnrealBloomPass::new(W, H, 0.1, 0.4, 0.1)),
            "threshold",
            ParamValue::Float(0.9),
        ),
        // BloomPass draws into readBuffer only (three.js's never reaches the
        // screen itself): the frame shows it once something copies it on.
        (
            "BloomPass",
            || Box::new(BloomPass::default()),
            "strength",
            ParamValue::Float(3.0),
        ),
        (
            "FilmPass",
            || Box::new(FilmPass::new(0.5, false)),
            "intensity",
            ParamValue::Float(1.0),
        ),
        (
            "FilmPass",
            || Box::new(FilmPass::new(0.5, false)),
            "grayscale",
            ParamValue::Bool(true),
        ),
        (
            "DotScreenPass",
            || Box::new(DotScreenPass::default()),
            "scale",
            ParamValue::Float(0.3),
        ),
        (
            "HalftonePass",
            || Box::new(HalftonePass::new(W, H, &[])),
            "radius",
            ParamValue::Float(8.0),
        ),
        (
            "OutputPass",
            || Box::new(OutputPass::new()),
            "toneMapping",
            ParamValue::Int(4),
        ),
        (
            "InvertPass",
            || Box::new(InvertPass::new(0.0)),
            "amount",
            ParamValue::Float(1.0),
        ),
        (
            "ShaderPass(Copy)",
            || Box::new(ShaderPass::copy()),
            "opacity",
            ParamValue::Float(0.5),
        ),
        (
            "ShaderPass(LuminosityHighPass)",
            || Box::new(ShaderPass::new(ShaderKind::LuminosityHighPass)),
            "luminosityThreshold",
            ParamValue::Float(0.0),
        ),
        (
            "BokehPass",
            || Box::new(BokehPass::new(0, 0, 1.0, 0.025, 0.01)),
            "maxblur",
            ParamValue::Float(0.05),
        ),
        (
            "SAOPass",
            || Box::new(SaoPass::new(0, 0, W, H)),
            "saoIntensity",
            ParamValue::Float(1.0),
        ),
        (
            "RenderPixelatedPass",
            || Box::new(RenderPixelatedPass::new(2, 0, 0)),
            "pixelSize",
            ParamValue::Int(6),
        ),
        (
            "AdaptiveToneMappingPass",
            || Box::new(AdaptiveToneMappingPass::new(false, 64)),
            "middleGrey",
            ParamValue::Float(0.1),
        ),
    ];
    let mut dead = Vec::new();
    for (name, make, key, value) in cases {
        let tail = || -> Box<dyn Pass> { Box::new(ShaderPass::copy()) };
        let before = r.frame(&mut scene, &camera, vec![make(), tail()]);
        let mut p = make();
        assert!(p.set(key, value.clone()), "{name} has no parameter {key}");
        let after = r.frame(&mut scene, &camera, vec![p, tail()]);
        let n = differ(&before, &after);
        if n < 20 {
            dead.push(format!("{name}.{key}: {n} pixels"));
        }
    }
    assert!(
        dead.is_empty(),
        "parameters that do not reach the frame:\n  {}",
        dead.join("\n  ")
    );
}

/// SMAA softens a hard diagonal edge; LUTPass maps colours through its cube
/// (an inverting LUT inverts); RenderTransitionPass shows one scene, the
/// other, or a mix by `mixRatio`.
#[test]
fn smaa_lut_and_transition_do_what_they_say() {
    let Some(mut r) = rig("smaa lut transition") else {
        return;
    };
    let mut scene = Scene::new();
    scene.background = Color::BLACK;
    let mut q = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(1.0, 1.0),
        BasicMaterial::new(Color::WHITE).into(),
    ));
    q.quaternion = crate::Quaternion::from_axis_angle(Vector3::new(0.0, 0.0, 1.0), 0.3);
    scene.add(q);
    let plain = r.frame(&mut scene, &front(), vec![Box::new(ShaderPass::copy())]);
    let smaa = r.frame(&mut scene, &front(), vec![Box::new(SmaaPass::new(W, H))]);
    let grey = |b: &[u8]| {
        b.as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[0] > 20 && p[0] < 235)
            .count()
    };
    assert!(
        grey(&smaa) > grey(&plain) + 10,
        "SMAA added no intermediate edge pixels"
    );

    let mut lut = LutPass::new(1.0);
    let size = 4u32;
    let mut cube = Vec::new();
    for z in 0..size {
        for y in 0..size {
            for x in 0..size {
                let f = |v: u32| 1.0 - v as f32 / (size - 1) as f32;
                cube.push([f(x), f(y), f(z), 1.0]);
            }
        }
    }
    lut.set_lut(size, Some(cube));
    let inverted = r.frame(&mut scene, &front(), vec![Box::new(lut)]);
    let (a, b) = (px(&plain, 2, 2)[0], px(&inverted, 2, 2)[0]);
    assert!(a < 20 && b > 200, "the inverting LUT left black at {b}");

    let (mut other, _) = square(Color::new(0.0, 0.0, 1.0));
    let mut camera = front();
    let mut show = |ratio: f32| -> Vec<u8> {
        let mut t = RenderTransitionPass::new(0, 0, 1, 0);
        t.use_texture = false;
        t.mix_ratio = ratio;
        let mut c = EffectComposer::with_size(W, H);
        c.add_pass(t);
        let screen = Target::new(&mut r.renderer, W, H, FORMAT);
        camera.position = Vector3::new(0.0, 0.0, 5.0);
        c.render_frame(
            &mut r.renderer,
            &mut [&mut scene, &mut other],
            &[&camera],
            &Screen::Target(screen.clone()),
            None,
        );
        readback::texture_bytes(
            &r.gpu.device,
            &r.gpu.queue,
            &screen.render_target().color_texture,
        )
    };
    let a_only = show(1.0);
    let b_only = show(0.0);
    let half = show(0.5);
    assert!(px(&b_only, 60, 4)[2] > 200, "mixRatio 0 is not scene B");
    assert!(px(&a_only, 60, 4)[2] < 20, "mixRatio 1 is not scene A");
    let mid = px(&half, 60, 4)[2];
    assert!(mid > 40 && mid < 220, "mixRatio 0.5 is not a mix: {mid}");
}

/// InvertPass takes the negative of the encoded colour: black and white
/// swap, a mid grey (sRGB 0.5) stays where it is — a negative taken on linear
/// light would make it light — and `amount` 0.5 meets in the middle.
#[test]
fn invert_pass_negates_the_encoded_colour() {
    let Some(mut r) = rig("invert pass") else {
        return;
    };
    let shot = |r: &mut Rig, background: Color, amount: f32| {
        let (mut scene, _) = square(background);
        let pass: Box<dyn Pass> = Box::new(InvertPass::new(amount));
        r.frame(&mut scene, &front(), vec![pass])
    };
    // The composer writes linear light to the 8-bit screen as is.
    let (inside, outside) = ((24, 32), (50, 32));
    let full = shot(&mut r, Color::BLACK, 1.0);
    let (white, black) = (
        px(&full, inside.0, inside.1),
        px(&full, outside.0, outside.1),
    );
    assert!(
        white[0] < 3 && black[0] > 252,
        "black/white not swapped: {white:?} {black:?}"
    );

    // sRGB 0.5 is linear 0.214.
    let mid = 0.214_04_f32;
    let plain = px(
        &shot(&mut r, Color::new(mid, mid, mid), 0.0),
        outside.0,
        outside.1,
    );
    let neg = px(
        &shot(&mut r, Color::new(mid, mid, mid), 1.0),
        outside.0,
        outside.1,
    );
    assert!(
        plain[0].abs_diff(neg[0]) <= 2 && neg[0] < 80,
        "mid grey moved under inversion: {plain:?} -> {neg:?}"
    );

    // Half way, black and white both land on encoded 0.5.
    let half = shot(&mut r, Color::BLACK, 0.5);
    let (a, b) = (
        px(&half, inside.0, inside.1)[0],
        px(&half, outside.0, outside.1)[0],
    );
    assert!(
        a.abs_diff(b) <= 2 && a.abs_diff(55) <= 3,
        "amount 0.5: {a} and {b}"
    );
    assert_eq!(px(&full, outside.0, outside.1)[3], 255, "alpha changed");
}

/// three.js's colour shaders, run by ShaderPass over a flat colour, against
/// their GLSL done on the CPU. The composer writes linear light to the 8-bit
/// screen as is, so a byte is the shader's output × 255.
#[test]
fn colour_shaders_match_three_js() {
    use ParamValue::{Color as C, Float as F, Vec3 as V3};
    let Some(mut r) = rig("colour shaders") else {
        return;
    };
    let c = [0.6f32, 0.3, 0.1];
    let mut scene = Scene::new();
    scene.background = Color::new(c[0], c[1], c[2]);
    let mut shot = |kind: ShaderKind, params: &[(&str, ParamValue)], x: u32, y: u32| {
        let mut p = ShaderPass::new(kind);
        for (k, v) in params {
            assert!(p.set(k, v.clone()), "{kind:?} has no {k}");
        }
        let b = r.frame(&mut scene, &front(), vec![Box::new(p)]);
        px(&b, x, y)
    };
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let map = |f: &dyn Fn(f32) -> f32| [f(c[0]), f(c[1]), f(c[2])];
    let hue_sat = |hue: f32, sat: f32| {
        let (s, k) = (hue * std::f32::consts::PI).sin_cos();
        let r3 = 3f32.sqrt();
        let w = [
            (2.0 * k + 1.0) / 3.0,
            (-r3 * s - k + 1.0) / 3.0,
            (r3 * s - k + 1.0) / 3.0,
        ];
        let rgb = [
            dot(c, w),
            dot(c, [w[2], w[0], w[1]]),
            dot(c, [w[1], w[2], w[0]]),
        ];
        let avg = (rgb[0] + rgb[1] + rgb[2]) / 3.0;
        let t = if sat > 0.0 {
            1.0 - 1.0 / (1.001 - sat)
        } else {
            -sat
        };
        rgb.map(|v| v + (avg - v) * t)
    };
    let oetf = |v: f32| {
        if v <= 0.0031308 {
            v * 12.92
        } else {
            v.powf(0.41666) * 1.055 - 0.055
        }
    };
    let luma = dot(c, [0.299, 0.587, 0.114]);
    let bleach = {
        let lum = dot(c, [0.25, 0.65, 0.1]);
        let l = (10.0 * (lum - 0.45)).clamp(0.0, 1.0);
        map(&|v| {
            let r1 = 2.0 * v * lum;
            let r2 = 1.0 - 2.0 * (1.0 - lum) * (1.0 - v);
            r1 + (r2 - r1) * l
        })
    };
    let sepia = |a: f32| {
        [
            dot(c, [1.0 - 0.607 * a, 0.769 * a, 0.189 * a]),
            dot(c, [0.349 * a, 1.0 - 0.314 * a, 0.168 * a]),
            dot(c, [0.272 * a, 0.534 * a, 1.0 - 0.869 * a]),
        ]
        .map(|v| v.min(1.0))
    };
    // The corner texel's centre, in GL vUv, for the vignette.
    let corner = |offset: f32, darkness: f32| {
        let p = [
            (0.5 / W as f32 - 0.5) * offset,
            (1.0 - 0.5 / H as f32 - 0.5) * offset,
        ];
        let t = p[0] * p[0] + p[1] * p[1];
        map(&|v| v + ((1.0 - darkness) - v) * t)
    };
    let (mid_x, mid_y) = (W / 2, H / 2);
    // Kind, uniforms, the pixel to read, the colour three.js's GLSL gives.
    type Case<'a> = (ShaderKind, Vec<(&'a str, ParamValue)>, (u32, u32), [f32; 3]);
    let cases: Vec<Case> = vec![
        (ShaderKind::Copy, vec![], (mid_x, mid_y), c),
        (
            ShaderKind::BrightnessContrast,
            vec![("brightness", F(0.1)), ("contrast", F(0.3))],
            (mid_x, mid_y),
            map(&|v| (v + 0.1 - 0.5) / 0.7 + 0.5),
        ),
        (
            ShaderKind::BrightnessContrast,
            vec![("contrast", F(-0.5))],
            (mid_x, mid_y),
            map(&|v| (v - 0.5) * 0.5 + 0.5),
        ),
        (
            ShaderKind::HueSaturation,
            vec![("hue", F(0.3)), ("saturation", F(0.4))],
            (mid_x, mid_y),
            hue_sat(0.3, 0.4),
        ),
        (
            ShaderKind::HueSaturation,
            vec![("saturation", F(-0.6))],
            (mid_x, mid_y),
            hue_sat(0.0, -0.6),
        ),
        (
            ShaderKind::Exposure,
            vec![("exposure", F(1.5))],
            (mid_x, mid_y),
            map(&|v| v * 1.5),
        ),
        (
            ShaderKind::GammaCorrection,
            vec![],
            (mid_x, mid_y),
            map(&oetf),
        ),
        (
            ShaderKind::Sepia,
            vec![("amount", F(0.8))],
            (mid_x, mid_y),
            sepia(0.8),
        ),
        (
            ShaderKind::Colorify,
            vec![("color", C([1.0, 0.5, 0.2]))],
            (mid_x, mid_y),
            [luma, luma * 0.5, luma * 0.2],
        ),
        (ShaderKind::BleachBypass, vec![], (mid_x, mid_y), bleach),
        (
            ShaderKind::Technicolor,
            vec![],
            (mid_x, mid_y),
            [c[0], (c[1] + c[2]) * 0.5, (c[1] + c[2]) * 0.5],
        ),
        (
            ShaderKind::ColorCorrection,
            vec![
                ("powRGB", V3([1.5, 2.0, 1.0])),
                ("mulRGB", V3([1.0, 0.8, 1.2])),
                ("addRGB", V3([0.05, 0.0, 0.1])),
            ],
            (mid_x, mid_y),
            [
                (c[0] + 0.05).powf(1.5),
                0.8 * c[1].powf(2.0),
                1.2 * (c[2] + 0.1),
            ],
        ),
        (
            ShaderKind::Vignette,
            vec![],
            (mid_x, mid_y),
            corner(0.0, 1.0),
        ),
        (
            ShaderKind::Vignette,
            vec![("offset", F(1.6)), ("darkness", F(0.7))],
            (0, 0),
            corner(1.6, 0.7),
        ),
    ];
    let mut wrong = Vec::new();
    for (kind, params, (x, y), want) in cases {
        let got = shot(kind, &params, x, y);
        let want = want.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
        if (0..3).any(|i| got[i].abs_diff(want[i]) > 2) {
            wrong.push(format!("{kind:?} {params:?}: {got:?}, want {want:?}"));
        }
    }
    assert!(wrong.is_empty(), "\n  {}", wrong.join("\n  "));
}

/// The geometric ShaderPass shaders on the white square (x 16..32,
/// y 16..48 of 64): RGB shift, Sobel, the nine-tap blurs, kaleido, mirror.
#[test]
fn geometric_shaders_move_the_square_as_three_js_does() {
    use ParamValue::{Float as F, Int as I};
    let Some(mut r) = rig("geometric shaders") else {
        return;
    };
    let (mut scene, _) = square(Color::BLACK);
    let mut shot = |kind: ShaderKind, params: &[(&str, ParamValue)]| {
        let mut p = ShaderPass::new(kind);
        for (k, v) in params {
            assert!(p.set(k, v.clone()), "{kind:?} has no {k}");
        }
        r.frame(&mut scene, &front(), vec![Box::new(p)])
    };

    // Red comes from `amount` to the right (angle 0), blue from the left.
    let shift = shot(ShaderKind::RgbShift, &[("amount", F(0.1))]);
    let left_of = px(&shift, 12, 32);
    let right_of = px(&shift, 36, 32);
    assert!(
        left_of[0] > 250 && left_of[1] < 5 && left_of[2] < 5,
        "red not shifted in from the right: {left_of:?}"
    );
    assert!(
        right_of[2] > 250 && right_of[0] < 5 && right_of[1] < 5,
        "blue not shifted in from the left: {right_of:?}"
    );

    let sobel = shot(ShaderKind::SobelOperator, &[]);
    let (edge, inside, outside) = (px(&sobel, 16, 32), px(&sobel, 24, 32), px(&sobel, 50, 32));
    assert!(
        edge[0] > 250 && inside[0] < 3 && outside[0] < 3 && edge[3] == 255,
        "sobel: edge {edge:?} inside {inside:?} outside {outside:?}"
    );

    // Two texels a tap: the left edge spreads, a vertical blur leaves it.
    let h = shot(ShaderKind::HorizontalBlur, &[("h", F(2.0 / W as f32))]);
    let v = shot(ShaderKind::VerticalBlur, &[("v", F(2.0 / H as f32))]);
    for (name, b, softened) in [("horizontal", &h, true), ("vertical", &v, false)] {
        let (a, z) = (px(b, 15, 32)[0], px(b, 16, 32)[0]);
        let soft = a > 20 && z < 235;
        assert_eq!(soft, softened, "{name} blur across the left edge: {a}, {z}");
    }
    let (top_in, top_out) = (px(&v, 24, 16)[0], px(&v, 24, 15)[0]);
    assert!(
        top_in < 235 && top_out > 20,
        "vertical blur kept the top edge: {top_out}, {top_in}"
    );
    let total = |b: &[u8]| {
        b.as_chunks::<4>()
            .0
            .iter()
            .map(|p| p[0] as u32)
            .sum::<u32>()
    };
    let plain = shot(ShaderKind::Copy, &[]);
    let (t0, t1) = (total(&plain) as f32, total(&h) as f32);
    assert!(
        (t1 / t0 - 1.0).abs() < 0.03,
        "the blur changed the energy: {t0} → {t1}"
    );

    // Side 0 mirrors the left half onto the right, side 1 the other way.
    let m0 = shot(ShaderKind::Mirror, &[("side", I(0))]);
    let m1 = shot(ShaderKind::Mirror, &[("side", I(1))]);
    assert!(
        px(&m0, 40, 32)[0] > 250 && px(&m0, 24, 32)[0] > 250,
        "mirror 0 lost a copy"
    );
    assert!(px(&m1, 24, 32)[0] < 5, "mirror 1 kept the left half");

    // Kaleido against its remap done here: where the source texel is well
    // inside or outside the square, the output is white or black.
    let (sides, angle) = (5.0f32, 0.4f32);
    let k = shot(
        ShaderKind::Kaleido,
        &[("sides", F(sides)), ("angle", F(angle))],
    );
    // KaleidoShader's own constant, not π.
    #[allow(clippy::approx_constant)]
    let tau = 2.0 * 3.1416f32;
    let (mut checked, mut wrong) = (0, Vec::new());
    for y in 0..H {
        for x in 0..W {
            let gx = (x as f32 + 0.5) / W as f32 - 0.5;
            let gy = 1.0 - (y as f32 + 0.5) / H as f32 - 0.5;
            let rr = (gx * gx + gy * gy).sqrt();
            let mut a = gy.atan2(gx) + angle;
            let m = tau / sides;
            a -= m * (a / m).floor();
            a = (a - m / 2.0).abs();
            let (sx, sy) = (rr * a.cos() + 0.5, rr * a.sin() + 0.5);
            // Back to texels, top row first.
            let (tx, ty) = (sx * W as f32, (1.0 - sy) * H as f32);
            let d = (tx - 16.0).min(32.0 - tx).min(ty - 16.0).min(48.0 - ty);
            if d.abs() < 1.5 {
                continue;
            }
            checked += 1;
            let want = if d > 0.0 { 255 } else { 0 };
            let got = px(&k, x, y)[0];
            if got.abs_diff(want) > 3 {
                wrong.push((x, y, got, want));
            }
        }
    }
    assert!(
        checked > 3000 && wrong.is_empty(),
        "kaleido: {} of {checked} wrong, e.g. {:?}",
        wrong.len(),
        &wrong[..wrong.len().min(5)]
    );
}

/// SharpenPass pushes a pixel away from its neighbours: on a mid-grey
/// background the texel next to the white square goes black, the grey far
/// from it stays, and `amount` 0 changes nothing.
#[test]
fn sharpen_rings_an_edge_and_leaves_flat_colour() {
    let Some(mut r) = rig("sharpen") else {
        return;
    };
    let (mut scene, _) = square(Color::new(0.5, 0.5, 0.5));
    let plain = r.frame(&mut scene, &front(), vec![Box::new(ShaderPass::copy())]);
    let none = r.frame(&mut scene, &front(), vec![Box::new(SharpenPass::new(0.0))]);
    let sharp = r.frame(&mut scene, &front(), vec![Box::new(SharpenPass::new(1.0))]);
    assert_eq!(differ(&plain, &none), 0, "amount 0 changed the frame");
    // Outside the left edge: 0.5 + (4·0.5 − (3·0.5 + 1)) = 0.
    let (ring, flat) = (px(&sharp, 15, 32), px(&sharp, 6, 32));
    assert!(ring[0] < 3, "no dark ring outside the edge: {ring:?}");
    assert!(
        flat[0].abs_diff(px(&plain, 6, 32)[0]) <= 1,
        "flat grey moved: {flat:?}"
    );
    assert!(px(&sharp, 24, 32)[0] > 252, "the square's inside changed");
}

/// GrainPass adds zero-mean noise of the asked spread in encoded units,
/// a new pattern each frame, one per channel when `colored`, in cells of
/// `size` pixels.
#[test]
fn grain_is_zero_mean_and_changes_each_frame() {
    let Some(mut r) = rig("grain") else {
        return;
    };
    // sRGB 0.5.
    let mid = 0.214_04_f32;
    let mut scene = Scene::new();
    scene.background = Color::new(mid, mid, mid);
    let encoded = |b: &[u8], ch: usize| -> Vec<f32> {
        b.as_chunks::<4>()
            .0
            .iter()
            .map(|p| {
                let v = p[ch] as f32 / 255.0;
                if v <= 0.0031308 {
                    v * 12.92
                } else {
                    1.055 * v.powf(1.0 / 2.4) - 0.055
                }
            })
            .collect()
    };
    let stats = |v: &[f32]| {
        let m = v.iter().sum::<f32>() / v.len() as f32;
        let var = v.iter().map(|x| (x - m) * (x - m)).sum::<f32>() / v.len() as f32;
        (m, var.sqrt())
    };
    let amount = 0.1f32;
    let mut c = EffectComposer::with_size(W, H);
    c.add_pass(RenderPass::new());
    c.add_pass(GrainPass::new(amount, 1.0, false));
    let a = r.run(&mut c, &mut scene, &front());
    let b = r.run(&mut c, &mut scene, &front());
    let (m, sd) = stats(&encoded(&a, 0));
    // Triangular on [−amount, amount]: σ = amount / √6.
    let want = amount / 6f32.sqrt();
    assert!((m - 0.5).abs() < 0.006, "grain moved the mean to {m}");
    assert!((sd / want - 1.0).abs() < 0.2, "grain σ {sd}, want {want}");
    assert!(
        differ(&a, &b) > (W * H / 2) as usize,
        "the grain did not change between frames"
    );
    assert!(
        a.as_chunks::<4>()
            .0
            .iter()
            .all(|p| p[0] == p[1] && p[1] == p[2]),
        "monochrome grain differs between channels"
    );

    let colored = r.frame(
        &mut scene,
        &front(),
        vec![Box::new(GrainPass::new(amount, 1.0, true))],
    );
    let split = colored
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[0] != p[1] || p[1] != p[2])
        .count();
    assert!(
        split > (W * H / 2) as usize,
        "colored grain is grey: {split} pixels differ"
    );

    let coarse = r.frame(
        &mut scene,
        &front(),
        vec![Box::new(GrainPass::new(amount, 4.0, false))],
    );
    let (mut same, mut cells) = (0, 0);
    for cy in 0..H / 4 {
        for cx in 0..W / 4 {
            let p = px(&coarse, cx * 4, cy * 4);
            cells += 1;
            if (0..4).all(|y| (0..4).all(|x| px(&coarse, cx * 4 + x, cy * 4 + y) == p)) {
                same += 1;
            }
        }
    }
    assert_eq!(same, cells, "size 4 grain is not in 4-pixel cells");
}

/// MotionBlurPass smears what the camera's movement moved: a still camera
/// leaves the square's edge hard, a camera moved 8 pixels between frames
/// spreads it, and `maxBlur` below a pixel keeps it hard.
#[test]
fn motion_blur_follows_the_camera() {
    let Some(mut r) = rig("motion blur") else {
        return;
    };
    let (mut scene, _) = square(Color::BLACK);
    let mut shot = |moved: f32, max_blur: f32| -> Vec<u8> {
        let mut c = EffectComposer::with_size(W, H);
        c.add_pass(RenderPass::new());
        let mut blur = MotionBlurPass::new(0, 0);
        blur.max_blur = max_blur;
        c.add_pass(blur);
        let screen = Target::new(&mut r.renderer, W, H, FORMAT);
        for x in [0.0, moved] {
            let mut camera = front();
            camera.position.x = x;
            camera.look_at(Vector3::new(x, 0.0, 0.0));
            c.render_frame(
                &mut r.renderer,
                &mut [&mut scene],
                &[&camera],
                &Screen::Target(screen.clone()),
                Some(1.0 / 60.0),
            );
        }
        readback::texture_bytes(
            &r.gpu.device,
            &r.gpu.queue,
            &screen.render_target().color_texture,
        )
    };
    // A quarter unit is 8 pixels; the square then spans x 8..24.
    let still = shot(0.0, 0.05);
    let moved = shot(0.25, 0.5);
    let capped = shot(0.25, 0.001);
    let edge = |b: &[u8]| (px(b, 15, 32)[0], px(b, 16, 32)[0]);
    let (a, b) = edge(&still);
    assert!(
        a < 3 && b > 252,
        "a still camera blurred the edge: {a}, {b}"
    );
    let (a, b) = edge(&capped);
    assert!(
        px(&capped, 7, 32)[0] < 3 && px(&capped, 8, 32)[0] > 252,
        "maxBlur did not cap: {a} {b}"
    );
    // The 8-pixel path is centred on each pixel: the left edge at x 8 ramps
    // over x 4..12, about half way at its middle.
    let ramp: Vec<u8> = (2..15).map(|x| px(&moved, x, 32)[0]).collect();
    let mid = px(&moved, 8, 32)[0];
    assert!(
        mid > 90 && mid < 165,
        "the moved edge is not half way at its middle: {ramp:?}"
    );
    assert!(
        ramp.windows(2).all(|w| w[1] >= w[0]),
        "the ramp is not monotone: {ramp:?}"
    );
    assert!(
        px(&moved, 3, 32)[0] < 3 && px(&moved, 14, 32)[0] > 252,
        "the smear is too long: {ramp:?}"
    );
}

/// MotionBlurPass against its shader done here: a perspective camera slid
/// sideways over the floor and box, so the near floor moves further across
/// the screen than the box top behind it. Each pixel's world point is ray
/// cast, put through last frame's camera, and the sharp frame averaged
/// bilinearly along the path between.
#[test]
fn motion_blur_matches_its_cpu_port() {
    let Some(mut r) = rig("motion blur port") else {
        return;
    };
    let mut scene = Scene::new();
    scene.background = Color::BLACK;
    let mut floor = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(6.0, 6.0),
        BasicMaterial::new(Color::new(0.25, 0.25, 0.25)).into(),
    ));
    floor.quaternion = crate::Quaternion::from_axis_angle(
        Vector3::new(1.0, 0.0, 0.0),
        -std::f32::consts::FRAC_PI_2,
    );
    scene.add(floor);
    let mut cube = Object3D::mesh(Mesh::new(
        BoxGeometry::new(1.0, 1.0, 1.0),
        BasicMaterial::new(Color::new(0.8, 0.8, 0.8)).into(),
    ));
    cube.position = Vector3::new(0.0, 0.5, 0.0);
    scene.add(cube);
    let at = |x: f32| {
        let mut c = PerspectiveCamera::new(50.0, 1.0, 0.1, 20.0);
        c.position = Vector3::new(x, 1.6, 2.6);
        c.look_at(Vector3::new(x, 0.4, 0.0));
        c
    };
    let (before, after) = (at(0.0), at(0.12));
    let mut shot = |max_blur: f32| -> Vec<u8> {
        let mut c = EffectComposer::with_size(W, H);
        c.add_pass(RenderPass::new());
        let mut blur = MotionBlurPass::new(0, 0);
        blur.max_blur = max_blur;
        c.add_pass(blur);
        let screen = Target::new(&mut r.renderer, W, H, FORMAT);
        for camera in [&before, &after] {
            c.render_frame(
                &mut r.renderer,
                &mut [&mut scene],
                &[camera],
                &Screen::Target(screen.clone()),
                Some(1.0 / 60.0),
            );
        }
        readback::texture_bytes(
            &r.gpu.device,
            &r.gpu.queue,
            &screen.render_target().color_texture,
        )
    };
    let sharp = shot(0.0);
    let blurred = shot(0.5);

    let now = GtaoTruth::new(&after, Vec::new());
    let then = GtaoTruth::new(&before, Vec::new());
    // The sharp frame bilinearly at texture-space uv, clamped.
    let sample = |uv: [f64; 2]| -> f64 {
        let fx = (uv[0] * W as f64 - 0.5).clamp(0.0, W as f64 - 1.0);
        let fy = (uv[1] * H as f64 - 0.5).clamp(0.0, H as f64 - 1.0);
        let (x0, y0) = (fx.floor() as u32, fy.floor() as u32);
        let (x1, y1) = ((x0 + 1).min(W - 1), (y0 + 1).min(H - 1));
        let (tx, ty) = (fx - x0 as f64, fy - y0 as f64);
        let v = |x, y| px(&sharp, x, y)[0] as f64;
        let top = v(x0, y0) * (1.0 - tx) + v(x1, y0) * tx;
        let bottom = v(x0, y1) * (1.0 - tx) + v(x1, y1) * tx;
        top * (1.0 - ty) + bottom * ty
    };
    let (mut checked, mut moving, mut far, mut sum) = (0, 0, Vec::new(), 0.0);
    for y in 0..H {
        for x in 0..W {
            let p = [
                (x as f64 + 0.5) / W as f64,
                1.0 - (y as f64 + 0.5) / H as f64,
            ];
            // The background is at the far plane, where a ray finds nothing.
            let Some((h, _, _)) = now.cast(p) else {
                continue;
            };
            let v = mat4_mul(&then.view, [h[0], h[1], h[2], 1.0]);
            let c = mat4_mul(&then.proj, v);
            let prev = [c[0] / c[3] * 0.5 + 0.5, c[1] / c[3] * 0.5 + 0.5];
            let vel = [p[0] - prev[0], p[1] - prev[1]];
            let want = if (vel[0] * W as f64).hypot(vel[1] * H as f64) < 0.5 {
                px(&sharp, x, y)[0] as f64
            } else {
                moving += 1;
                (0..16)
                    .map(|i| {
                        let t = i as f64 / 15.0 - 0.5;
                        sample([p[0] + vel[0] * t, 1.0 - (p[1] + vel[1] * t)])
                    })
                    .sum::<f64>()
                    / 16.0
            };
            let got = px(&blurred, x, y)[0] as f64;
            checked += 1;
            sum += (got - want).abs();
            if (got - want).abs() > 4.0 {
                far.push((x, y, got as u8, want.round() as u8));
            }
        }
    }
    let mean = sum / checked as f64;
    assert!(
        moving > 1000,
        "the camera's move blurred only {moving} pixels"
    );
    assert!(
        far.len() * 50 < checked && mean < 1.0,
        "motion blur against its CPU port: mean |Δ| {mean:.2}/255, {} of {checked} beyond 4, e.g. {:?}",
        far.len(),
        &far[..far.len().min(6)]
    );
}

/// GTAOShader (r165, 16 samples, three.js's defaults) on the CPU in f64,
/// over the floor-and-box scene ray-cast rather than rasterised: depth read
/// at the texel containing a sample's uv, as the shader's nearest fetch
/// does, normals from the face hit. The camera's projection maps depth to
/// [0, 1], so the hardware depth is NDC z itself.
struct GtaoTruth {
    proj: [f64; 16],
    inv_proj: [f64; 16],
    view: [f64; 16],
    world: [f64; 16],
    noise: Vec<[f32; 4]>,
}

/// Column-major 4×4 times a vector.
fn mat4_mul(m: &[f64; 16], v: [f64; 4]) -> [f64; 4] {
    let mut o = [0.0; 4];
    for (r, o) in o.iter_mut().enumerate() {
        *o = (0..4).map(|c| m[c * 4 + r] * v[c]).sum();
    }
    o
}

fn v3_dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn v3_cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn v3_norm(a: [f64; 3]) -> [f64; 3] {
    let l = v3_dot(a, a).sqrt();
    [a[0] / l, a[1] / l, a[2] / l]
}

fn v3_add(a: [f64; 3], b: [f64; 3], k: f64) -> [f64; 3] {
    [a[0] + b[0] * k, a[1] + b[1] * k, a[2] + b[2] * k]
}

impl GtaoTruth {
    fn new(camera: &PerspectiveCamera, noise: Vec<[f32; 4]>) -> Self {
        use crate::cameras::Camera;
        let f = |m: crate::Matrix4| m.elements.map(|v| v as f64);
        Self {
            proj: f(camera.projection_matrix()),
            inv_proj: f(camera.projection_matrix().invert()),
            view: f(camera.view_matrix()),
            world: f(camera.view_matrix().invert()),
            noise,
        }
    }

    /// The surface under GL uv `q`: world hit, world normal, which surface.
    fn cast(&self, q: [f64; 2]) -> Option<([f64; 3], [f64; 3], u8)> {
        let v = mat4_mul(
            &self.inv_proj,
            [q[0] * 2.0 - 1.0, q[1] * 2.0 - 1.0, 0.0, 1.0],
        );
        let d = mat4_mul(&self.world, [v[0] / v[3], v[1] / v[3], v[2] / v[3], 0.0]);
        let d = v3_norm([d[0], d[1], d[2]]);
        let o = [self.world[12], self.world[13], self.world[14]];
        let mut best: Option<(f64, [f64; 3], u8)> = None;
        // The floor, 6 × 6 at y = 0.
        if d[1] < 0.0 {
            let t = -o[1] / d[1];
            let h = v3_add(o, d, t);
            if h[0].abs() <= 3.0 && h[2].abs() <= 3.0 {
                best = Some((t, [0.0, 1.0, 0.0], 0));
            }
        }
        // The box, [-0.5, 0.5] × [0, 1] × [-0.5, 0.5], by slabs.
        let (lo, hi) = ([-0.5, 0.0, -0.5], [0.5, 1.0, 0.5]);
        let (mut t0, mut t1, mut axis) = (f64::NEG_INFINITY, f64::INFINITY, 0);
        for a in 0..3 {
            let (ta, tb) = ((lo[a] - o[a]) / d[a], (hi[a] - o[a]) / d[a]);
            let (n, x) = (ta.min(tb), ta.max(tb));
            if n > t0 {
                t0 = n;
                axis = a;
            }
            t1 = t1.min(x);
        }
        if t0 <= t1 && t0 > 0.0 && best.is_none_or(|b| t0 < b.0) {
            let mut n = [0.0; 3];
            n[axis] = -d[axis].signum();
            best = Some((t0, n, 1 + axis as u8 * 2 + (n[axis] > 0.0) as u8));
        }
        best.map(|(t, n, id)| (v3_add(o, d, t), n, id))
    }

    /// GL uv of the centre of the texel holding `q`, as the shader's nearest
    /// depth fetch finds it (rows counted from the top).
    fn snap(q: [f64; 2]) -> [f64; 2] {
        let col = (q[0] * W as f64).floor().clamp(0.0, W as f64 - 1.0);
        let row = ((1.0 - q[1]) * H as f64).floor().clamp(0.0, H as f64 - 1.0);
        [(col + 0.5) / W as f64, 1.0 - (row + 0.5) / H as f64]
    }

    /// The hardware depth under `q`, 1 for the background.
    fn depth(&self, q: [f64; 2]) -> f64 {
        let Some((h, _, _)) = self.cast(Self::snap(q)) else {
            return 1.0;
        };
        let v = mat4_mul(&self.view, [h[0], h[1], h[2], 1.0]);
        let c = mat4_mul(&self.proj, v);
        c[2] / c[3]
    }

    fn view_position(&self, q: [f64; 2], depth: f64) -> [f64; 3] {
        let v = mat4_mul(
            &self.inv_proj,
            [q[0] * 2.0 - 1.0, q[1] * 2.0 - 1.0, depth, 1.0],
        );
        [v[0] / v[3], v[1] / v[3], v[2] / v[3]]
    }

    /// The AO three.js writes at pixel (x, y), top row first; `None` where
    /// the texel or a neighbour is on another surface (a silhouette or the
    /// crease itself), where rasterising and ray casting part.
    fn ao(&self, x: u32, y: u32) -> Option<f64> {
        let p = [
            (x as f64 + 0.5) / W as f64,
            1.0 - (y as f64 + 0.5) / H as f64,
        ];
        let id = |dx: f64, dy: f64| {
            self.cast([p[0] + dx / W as f64, p[1] + dy / H as f64])
                .map(|c| c.2)
        };
        let me = id(0.0, 0.0)?;
        for (dx, dy) in [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0)] {
            if id(dx, dy) != Some(me) {
                return None;
            }
        }
        let (_, n, _) = self.cast(p)?;
        let vn = mat4_mul(&self.view, [n[0], n[1], n[2], 0.0]);
        let view_normal = v3_norm([vn[0], vn[1], vn[2]]);
        let depth = self.depth(p);
        let view_pos = self.view_position(p, depth);
        let (radius, distance_exponent, thickness, fall_off) = (0.25, 1.0, 1.0, 1.0);
        let gx = (p[0] * W as f64).floor() as usize % 5;
        let gy = (p[1] * H as f64).floor() as usize % 5;
        let nt = self.noise[gy * 5 + gx].map(|v| v as f64);
        let rv = [nt[0] * 2.0 - 1.0, nt[1] * 2.0 - 1.0];
        let tangent = v3_norm([rv[0], rv[1], 0.0]);
        let bitangent = [-tangent[1], tangent[0], 0.0];
        let (directions, steps) = (3, 6);
        let view_dir = v3_norm([-view_pos[0], -view_pos[1], -view_pos[2]]);
        let mut ao = 0.0;
        for i in 0..directions {
            let angle = i as f64 / directions as f64 * std::f64::consts::PI;
            let reach = 0.5 + 0.5 * nt[3];
            let sample_dir = v3_norm(v3_add(
                [tangent[0] * angle.cos(), tangent[1] * angle.cos(), 0.0],
                bitangent,
                angle.sin(),
            ));
            let slice_bitangent = v3_norm(v3_cross(sample_dir, view_dir));
            let slice_tangent = v3_cross(slice_bitangent, view_dir);
            let normal_in_slice = v3_norm(v3_add(
                view_normal,
                slice_bitangent,
                -v3_dot(view_normal, slice_bitangent),
            ));
            let t2n = v3_cross(normal_in_slice, slice_bitangent);
            let mut cos_h = [v3_dot(view_dir, t2n), -v3_dot(view_dir, t2n)];
            for j in 0..steps {
                let k = 1.0 + (2.0 / (j + 2) as f64 - 1.0) * fall_off;
                let len = radius * reach * ((j + 1) as f64 / steps as f64).powf(distance_exponent);
                for (side, sign) in [(0, 1.0), (1, -1.0)] {
                    let sv = v3_add(view_pos, sample_dir, len * sign);
                    let c = mat4_mul(&self.proj, [sv[0], sv[1], sv[2], 1.0]);
                    let suv = [c[0] / c[3] * 0.5 + 0.5, c[1] / c[3] * 0.5 + 0.5];
                    let sp = self.view_position(suv, self.depth(suv));
                    let delta = [
                        sp[0] - view_pos[0],
                        sp[1] - view_pos[1],
                        sp[2] - view_pos[2],
                    ];
                    if delta[2].abs() < thickness {
                        let ch = v3_dot(view_dir, v3_norm(delta));
                        cos_h[side] += ((ch - cos_h[side]) * k).max(0.0);
                    }
                }
            }
            let sin_h = [
                (1.0 - cos_h[0] * cos_h[0]).sqrt(),
                (1.0 - cos_h[1] * cos_h[1]).sqrt(),
            ];
            let nx = v3_dot(normal_in_slice, slice_tangent);
            let ny = v3_dot(normal_in_slice, view_dir);
            let nxb = 0.5
                * (cos_h[1].acos() - cos_h[0].acos() + sin_h[0] * cos_h[0] - sin_h[1] * cos_h[1]);
            let nyb = 0.5 * (2.0 - cos_h[0] * cos_h[0] - cos_h[1] * cos_h[1]);
            ao += nx * nxb + ny * nyb;
        }
        Some((ao / directions as f64).clamp(0.0, 1.0))
    }
}

/// GTAOPass on a box standing on a floor: the background stays white, the
/// open floor is unoccluded, the crease where floor meets box darkens, the
/// denoise narrows the AO's spread, and the default output is the frame
/// times the denoised AO — undone by `blendIntensity` 0 and by a clip box
/// far from the scene.
#[test]
fn gtao_darkens_the_crease_and_nothing_else() {
    let _guard = random_lock();
    let Some(mut r) = rig("gtao") else {
        return;
    };
    let mut scene = Scene::new();
    scene.background = Color::BLACK;
    let grey = || BasicMaterial::new(Color::new(0.5, 0.5, 0.5)).into();
    let mut floor = Object3D::mesh(Mesh::new(PlaneGeometry::new(6.0, 6.0), grey()));
    floor.quaternion = crate::Quaternion::from_axis_angle(
        Vector3::new(1.0, 0.0, 0.0),
        -std::f32::consts::FRAC_PI_2,
    );
    scene.add(floor);
    let mut cube = Object3D::mesh(Mesh::new(BoxGeometry::new(1.0, 1.0, 1.0), grey()));
    cube.position = Vector3::new(0.0, 0.5, 0.0);
    scene.add(cube);
    let mut camera = PerspectiveCamera::new(50.0, 1.0, 0.1, 20.0);
    camera.position = Vector3::new(0.0, 1.6, 2.6);
    camera.look_at(Vector3::new(0.0, 0.4, 0.0));

    // Seeded, so every shot's denoise noise — drawn from the stream — is the
    // same and the outputs compare.
    let mut shot = |output: i32, tweak: &dyn Fn(&mut GtaoPass)| -> Vec<u8> {
        random::seed_random(7);
        let mut p = GtaoPass::new(0, 0, W, H);
        random::unseed_random();
        p.output = output;
        tweak(&mut p);
        r.frame(&mut scene, &camera, vec![Box::new(p)])
    };
    let normal = shot(gtao_output::NORMAL, &|_| {});
    let ao = shot(gtao_output::AO, &|_| {});
    let denoised = shot(gtao_output::DENOISE, &|_| {});
    let diffuse = shot(gtao_output::DIFFUSE, &|_| {});
    let blended = shot(gtao_output::DEFAULT, &|_| {});
    let unblended = shot(gtao_output::DEFAULT, &|p| p.blend_intensity = 0.0);
    let clipped = shot(gtao_output::DEFAULT, &|p| {
        p.set_scene_clip_box(Some(([50.0, 50.0, 50.0], [51.0, 51.0, 51.0])))
    });

    // Up the middle column from the bottom: floor, then the box's front face
    // where the packed normal changes.
    let x = W / 2;
    let floor_n = px(&normal, x, H - 1);
    let face_row = (0..H)
        .rev()
        .find(|&y| (0..3).any(|i| px(&normal, x, y)[i].abs_diff(floor_n[i]) > 20))
        .expect("no box in the middle column");
    assert!(
        face_row > 16 && face_row < H - 8,
        "box front face meets the floor at row {face_row}"
    );
    let crease = px(&ao, x, face_row + 1)[0];
    let open = px(&ao, x, H - 2)[0];
    let sky = px(&ao, 2, 0);
    assert_eq!(sky[..3], [255, 255, 255], "background AO is not white");
    assert!(open > 235, "the open floor is occluded: {open}");
    assert!(
        crease + 40 < open,
        "the crease is not darker: {crease} against {open}"
    );

    // The spread of AO over the floor rows below the box.
    let spread = |b: &[u8]| {
        let v: Vec<f32> = (face_row + 1..H)
            .flat_map(|y| (8..W - 8).map(move |x| (x, y)))
            .map(|(x, y)| px(b, x, y)[0] as f32)
            .collect();
        let m = v.iter().sum::<f32>() / v.len() as f32;
        (v.iter().map(|a| (a - m) * (a - m)).sum::<f32>() / v.len() as f32).sqrt()
    };
    assert!(
        spread(&denoised) <= spread(&ao),
        "the denoise widened the AO: {} > {}",
        spread(&denoised),
        spread(&ao)
    );

    let mut wrong = 0;
    for y in 0..H {
        for x in 0..W {
            let (d, a, b) = (
                px(&diffuse, x, y)[0],
                px(&denoised, x, y)[0],
                px(&blended, x, y)[0],
            );
            let want = (d as f32 * a as f32 / 255.0).round() as u8;
            if b.abs_diff(want) > 3 {
                wrong += 1;
            }
        }
    }
    assert_eq!(wrong, 0, "the default output is not diffuse × denoised AO");
    assert!(
        px(&blended, x, face_row + 1)[0] < px(&diffuse, x, face_row + 1)[0],
        "the crease is not darker in the frame"
    );
    assert_eq!(
        differ(&diffuse, &unblended),
        0,
        "blendIntensity 0 changed the frame"
    );
    assert_eq!(
        differ(&diffuse, &clipped),
        0,
        "a clip box far away still occluded"
    );

    // Against GTAOShader done here over ray-cast geometry.
    random::seed_random(7);
    let fresh = GtaoPass::new(0, 0, W, H);
    random::unseed_random();
    let noise = fresh.rotation_noise().to_vec();
    let pd_noise = fresh.denoise_noise().to_vec();
    let truth = GtaoTruth::new(&camera, noise);
    let (mut checked, mut far, mut sum) = (0, Vec::new(), 0.0);
    for y in 0..H {
        for x in 0..W {
            let Some(want) = truth.ao(x, y) else {
                continue;
            };
            let got = px(&ao, x, y)[0] as f64 / 255.0;
            checked += 1;
            sum += (got - want).abs();
            if (got - want).abs() > 6.0 / 255.0 {
                far.push((x, y, (got * 255.0) as u8, (want * 255.0).round() as u8));
            }
        }
    }
    let mean = sum / checked as f64 * 255.0;

    assert!(
        checked > 2000 && far.len() * 50 < checked && mean < 1.5,
        "GTAO against its CPU port: mean |Δ| {mean:.2}/255, {} of {checked} beyond 6, e.g. {:?}",
        far.len(),
        &far[..far.len().min(6)]
    );

    // And PoissonDenoiseShader done here over the AO the GPU drew: its
    // defaults (lumaPhi 10, depthPhi 2, normalPhi 3, radius 8) and the disk
    // three.js starts with (16 samples, 2 rings, exponent 1).
    let ao_at = |uv: [f64; 2]| -> f64 {
        // The AO target bilinearly, texture-space uv, clamped.
        let fx = (uv[0] * W as f64 - 0.5).clamp(0.0, W as f64 - 1.0);
        let fy = (uv[1] * H as f64 - 0.5).clamp(0.0, H as f64 - 1.0);
        let (x0, y0) = (fx.floor() as u32, fy.floor() as u32);
        let (x1, y1) = ((x0 + 1).min(W - 1), (y0 + 1).min(H - 1));
        let (tx, ty) = (fx - x0 as f64, fy - y0 as f64);
        let v = |x, y| px(&ao, x, y)[0] as f64 / 255.0;
        (v(x0, y0) * (1.0 - tx) + v(x1, y0) * tx) * (1.0 - ty)
            + (v(x0, y1) * (1.0 - tx) + v(x1, y1) * tx) * ty
    };
    let view_normal_at = |q: [f64; 2]| -> Option<[f64; 3]> {
        let (_, n, _) = truth.cast(GtaoTruth::snap(q))?;
        let v = mat4_mul(&truth.view, [n[0], n[1], n[2], 0.0]);
        Some(v3_norm([v[0], v[1], v[2]]))
    };
    let (mut checked, mut far, mut sum) = (0, Vec::new(), 0.0);
    for y in 0..H {
        for x in 0..W {
            let p = [
                (x as f64 + 0.5) / W as f64,
                1.0 - (y as f64 + 0.5) / H as f64,
            ];
            let Some(normal) = view_normal_at(p) else {
                continue;
            };
            let depth = truth.depth(p);
            let pos = truth.view_position(p, depth);
            let center = ao_at([p[0], 1.0 - p[1]]);
            let (gx, gy) = (
                (p[0] * W as f64).floor() as usize % 64,
                (p[1] * H as f64).floor() as usize % 64,
            );
            let a = pd_noise[gy * 64 + gx][0] as f64 * 2.0 * std::f64::consts::PI;
            let (sn, cs) = a.sin_cos();
            let (mut total, mut acc) = (1.0, center);
            for i in 0..16 {
                let angle = 2.0 * std::f64::consts::PI * 2.0 * i as f64 / 16.0;
                let rr = i as f64 / 15.0;
                let k = 1.0 + rr * (8.0 - 1.0);
                let (dx, dy) = (angle.cos() * k / W as f64, angle.sin() * k / H as f64);
                // mat2(sin, −cos, sin, cos) · (dx, dy), column-major.
                let sp = [p[0] + sn * dx + sn * dy, p[1] - cs * dx + cs * dy];
                let neighbor = ao_at([sp[0], 1.0 - sp[1]]);
                let sd = truth.depth(sp);
                let sn_ = view_normal_at(sp).unwrap_or([0.0; 3]);
                let spos = truth.view_position(sp, sd);
                let ns = v3_dot(normal, sn_).max(0.0).powf(3.0);
                let ls = (1.0 - (neighbor - center).abs() / 10.0).max(0.0);
                let dd = v3_dot(
                    [pos[0] - spos[0], pos[1] - spos[1], pos[2] - spos[2]],
                    normal,
                )
                .abs();
                let ds = (1.0 - dd / 2.0).max(0.0);
                let w = ls * ds * ns;
                acc += w * neighbor;
                total += w;
            }
            let want = acc / total;
            let got = px(&denoised, x, y)[0] as f64 / 255.0;
            checked += 1;
            sum += (got - want).abs();
            if (got - want).abs() > 4.0 / 255.0 {
                far.push((x, y, (got * 255.0) as u8, (want * 255.0).round() as u8));
            }
        }
    }
    let mean = sum / checked as f64 * 255.0;
    assert!(
        checked > 2000 && far.len() * 50 < checked && mean < 1.0,
        "the denoise against its CPU port: mean |Δ| {mean:.2}/255, {} of {checked} beyond 4, e.g. {:?}",
        far.len(),
        &far[..far.len().min(6)]
    );

    // Depth: one minus the linear depth, so the near floor is lighter than
    // the box and the background black.
    let depth = shot(gtao_output::DEPTH, &|_| {});
    assert_eq!(px(&depth, 2, 0)[0], 0, "background depth is not black");
    assert!(
        px(&depth, x, H - 1)[0] > px(&depth, x, face_row - 2)[0],
        "the near floor is not lighter than the box"
    );
}

/// AfterimagePass keeps a fading trail of what moved: an object drawn last
/// frame and gone this one is still there, dimmer, with `damp` 0.96, and gone
/// with `damp` 0.
#[test]
fn afterimage_leaves_a_fading_trail() {
    let Some(mut r) = rig("afterimage") else {
        return;
    };
    let camera = front();
    let mut trail = |damp: f32| -> u8 {
        let mut c = EffectComposer::with_size(W, H);
        c.add_pass(RenderPass::new());
        c.add_pass(AfterimagePass::new(damp));
        c.add_pass(ShaderPass::copy());
        let screen = Target::new(&mut r.renderer, W, H, FORMAT);
        let (mut with, _) = square(Color::BLACK);
        let mut without = Scene::new();
        without.background = Color::BLACK;
        for scene in [&mut with, &mut without] {
            c.render_frame(
                &mut r.renderer,
                &mut [scene],
                &[&camera],
                &Screen::Target(screen.clone()),
                Some(1.0 / 60.0),
            );
        }
        let b = readback::texture_bytes(
            &r.gpu.device,
            &r.gpu.queue,
            &screen.render_target().color_texture,
        );
        px(&b, 24, 32)[0]
    };
    let (kept, gone) = (trail(0.96), trail(0.0));
    assert!(
        kept > 150 && gone < 10,
        "trail {kept} with damp 0.96, {gone} with 0"
    );
}
