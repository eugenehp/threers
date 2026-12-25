//! `AccumulatePass` on the native Metal backend: the mean goes on converging
//! there (through the post-fx shader, into 32-bit targets) as it does on
//! wgpu through its own pipelines, rather than drawing one sample a frame.

#![cfg(metal_backend)]

use threers::postprocessing::{AccumulatePass, EffectComposer, ParamValue, Pass};
use threers::{
    BasicMaterial, Color, HeadlessRenderer, Mesh, Object3D, OrthographicCamera, PlaneGeometry,
    RenderBackend, Scene, Vector3,
};

const SIZE: u32 = 32;

/// A white square tilted on black, so its edges cross pixels at every phase.
fn scene() -> Scene {
    let mut scene = Scene::new();
    scene.background = Color::BLACK;
    let mut q = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(1.03, 1.03),
        BasicMaterial::new(Color::WHITE).into(),
    ));
    q.set_rotation_from_axis_angle(Vector3::new(0.0, 0.0, 1.0), 0.3);
    scene.add(q);
    scene.update_world();
    scene
}

/// The composer's screen after `frames` frames, and how many samples the
/// mean then holds.
fn accumulate(metal: bool, frames: usize) -> (Vec<u8>, f32) {
    let mut hr = HeadlessRenderer::builder()
        .backend(if metal {
            RenderBackend::Metal
        } else {
            RenderBackend::Wgpu
        })
        .size(SIZE, SIZE)
        .color_format(wgpu::TextureFormat::Rgba8Unorm)
        .build()
        .expect("headless renderer");
    hr.set_msaa(1);
    assert_eq!(hr.is_native_metal(), metal);
    let mut scene = scene();
    let mut camera = OrthographicCamera::new(-1.0, 1.0, 1.0, -1.0, 0.1, 10.0);
    camera.position = Vector3::new(0.0, 0.0, 5.0);
    camera.look_at(Vector3::ZERO);
    let mut composer = EffectComposer::with_size(SIZE, SIZE);
    let mut pass = AccumulatePass::new(0, 0);
    pass.set("maxSamples", ParamValue::Int(64));
    composer.add_pass(pass);
    let mut px = Vec::new();
    for _ in 0..frames {
        px = hr.compose(&mut composer, &mut scene, &camera);
    }
    let samples = composer.passes()[0]
        .get("samples")
        .and_then(|v| v.as_f32())
        .unwrap_or(0.0);
    (px, samples)
}

/// Pixels part covered: the antialiased edge.
fn grey(px: &[u8]) -> usize {
    px.chunks(4).filter(|p| p[0] > 30 && p[0] < 225).count()
}

#[test]
fn accumulate_converges_on_metal_as_on_wgpu() {
    if threers::metal::MetalDevice::new().is_err() {
        eprintln!("skipping: no Metal device");
        return;
    }
    let (one, n1) = accumulate(true, 1);
    let (many, n) = accumulate(true, 32);
    assert_eq!((n1, n), (1.0, 32.0));
    assert!(
        grey(&many) > grey(&one) + 20,
        "edges on Metal: {} grey after one frame, {} after 32",
        grey(&one),
        grey(&many)
    );
    // The same mean as wgpu's but for edge samples the two backends' jittered
    // rasterisation breaks the other way: at most one sample of the 32 (8/255)
    // at a pixel, and at few pixels.
    let (wgpu, _) = accumulate(false, 32);
    let diff: Vec<u8> = wgpu
        .iter()
        .zip(&many)
        .map(|(a, b)| a.abs_diff(*b))
        .collect();
    let worst = *diff.iter().max().unwrap();
    let off = diff.iter().filter(|&&d| d > 2).count();
    assert!(
        worst <= 255 / 32 + 2,
        "Metal's mean differs from wgpu's by up to {worst}/255"
    );
    assert!(
        off * 50 < diff.len(),
        "{off} of {} values differ",
        diff.len()
    );
}

/// The screen after one frame of a `RenderPass` and a `GlarePass` over a
/// small bright square on black.
fn glare(metal: bool, intensity: i32) -> Vec<u8> {
    use threers::postprocessing::{GlarePass, RenderPass};
    let mut hr = HeadlessRenderer::builder()
        .backend(if metal {
            RenderBackend::Metal
        } else {
            RenderBackend::Wgpu
        })
        .size(64, 64)
        .color_format(wgpu::TextureFormat::Rgba8Unorm)
        .build()
        .expect("headless renderer");
    hr.set_msaa(1);
    assert_eq!(hr.is_native_metal(), metal);
    let mut scene = Scene::new();
    scene.background = Color::BLACK;
    scene.add(Object3D::mesh(Mesh::new(
        PlaneGeometry::new(0.06, 0.06),
        BasicMaterial::new(Color::new(40.0, 40.0, 40.0)).into(),
    )));
    scene.update_world();
    let mut camera = OrthographicCamera::new(-1.0, 1.0, 1.0, -1.0, 0.1, 10.0);
    camera.position = Vector3::new(0.0, 0.0, 5.0);
    camera.look_at(Vector3::ZERO);
    let mut composer = EffectComposer::with_size(64, 64);
    composer.add_pass(RenderPass::new());
    let mut g = GlarePass::new();
    g.set("intensity", ParamValue::Int(intensity));
    g.set("resolution", ParamValue::Int(128));
    composer.add_pass(g);
    hr.compose(&mut composer, &mut scene, &camera)
}

#[test]
fn glare_diffracts_on_metal_as_on_wgpu() {
    if threers::metal::MetalDevice::new().is_err() {
        eprintln!("skipping: no Metal device");
        return;
    }
    let lit = |px: &[u8]| px.chunks(4).filter(|p| p[0] > 8).count();
    let plain = glare(true, 0);
    let metal = glare(true, 4);
    assert!(
        lit(&metal) > lit(&plain) + 50,
        "no glare on Metal: {} lit pixels with it, {} without",
        lit(&metal),
        lit(&plain)
    );
    let wgpu = glare(false, 4);
    let diff: Vec<u8> = wgpu
        .iter()
        .zip(&metal)
        .map(|(a, b)| a.abs_diff(*b))
        .collect();
    let worst = *diff.iter().max().unwrap();
    let mean = diff.iter().map(|&d| d as f64).sum::<f64>() / diff.len() as f64;
    eprintln!("glare on Metal vs wgpu: worst {worst}/255, mean {mean:.3}");
    assert!(
        worst <= 3,
        "Metal's glare differs from wgpu's by up to {worst}/255"
    );
}
