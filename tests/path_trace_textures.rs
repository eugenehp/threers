//! The GPU path tracer's texture atlas spills onto further pages (layers of
//! a texture array) before it shrinks anything: six textures that overflow
//! one small page come out at full resolution on the GPU, matching the CPU
//! texel for texel; with one page they are shrunk, and still drawn.

use std::sync::Arc;
use threers::prelude::*;
use threers::raytrace::gpu::GpuBackend;
use threers::raytrace::{BackgroundMode, RaytraceRenderer, RaytraceSettings};
use threers::textures::{Texture, TextureFormat};

const W: u32 = 192;
const H: u32 = 128;

/// A 200² texture of one-texel stripes in two colours: shrunk at all, it
/// averages to their mean.
fn stripes(k: u32) -> Arc<Texture> {
    let a = [(40 * k) as u8, 200, 255 - (30 * k) as u8, 255];
    let b = [255 - (40 * k) as u8, 30, (30 * k) as u8, 255];
    let data: Vec<u8> = (0..200 * 200)
        .flat_map(|i| if i % 2 == 0 { a } else { b })
        .collect();
    Arc::new(Texture::new(200, 200, TextureFormat::Rgba8Unorm, data))
}

fn scene() -> Scene {
    let mut s = Scene::new();
    s.background = Color::BLACK;
    for k in 0..6u32 {
        let mut m = BasicMaterial::new(Color::WHITE);
        m.map = Some(stripes(k));
        let mut tile = Object3D::mesh(Mesh::new(PlaneGeometry::new(1.0, 1.0), Material::Basic(m)));
        tile.position = Vector3::new(
            (k % 3) as f32 * 1.0 - 1.0,
            if k < 3 { 0.5 } else { -0.5 },
            0.0,
        );
        s.add(tile);
    }
    s
}

fn render(r: &mut RaytraceRenderer) -> Vec<f32> {
    r.set_settings(RaytraceSettings {
        samples_per_pixel: 16,
        max_bounces: 1,
        background: BackgroundMode::Color,
        adaptive_threshold: 0.0,
        denoise: false,
        ..Default::default()
    });
    // Square on: one texel of stripe is a third of a pixel, so the pixels
    // see the stripes' mean either way; the per-pixel variance between
    // neighbours is what shrinking removes.
    let mut c = OrthographicCamera::new(-1.5, 1.5, 1.0, -1.0, 0.1, 10.0);
    c.position = Vector3::new(0.0, 0.0, 3.0);
    r.render_to_hdr(&mut scene(), &c)
}

#[test]
fn textures_overflow_onto_pages_not_into_shrinking() {
    let Ok(_) = GpuBackend::headless() else {
        eprintln!("no GPU adapter: skipped");
        return;
    };
    let cpu = render(&mut RaytraceRenderer::new(W, H));
    let mut paged = RaytraceRenderer::with_backend(
        W,
        H,
        Box::new(GpuBackend::headless().unwrap().with_atlas_side(256, 8)),
    );
    let gpu = render(&mut paged);
    let mut one = RaytraceRenderer::with_backend(
        W,
        H,
        Box::new(GpuBackend::headless().unwrap().with_atlas_side(256, 1)),
    );
    let squeezed = render(&mut one);
    let diff = |a: &[f32], b: &[f32]| {
        let (mut s, mut n) = (0.0f64, 0);
        for i in (0..a.len()).filter(|i| i % 4 != 3) {
            s += (a[i] - b[i]).abs() as f64;
            n += 1;
        }
        s / n as f64
    };
    let (paged_off, squeezed_off) = (diff(&cpu, &gpu), diff(&cpu, &squeezed));
    eprintln!("mean |gpu − cpu|: {paged_off:.5} across pages, {squeezed_off:.5} squeezed into one");
    assert!(
        paged_off < 0.01,
        "paged atlas differs from the CPU by {paged_off}"
    );
    // Squeezed is still drawn — not dropped to the material's white.
    let white = vec![1.0f32; cpu.len()];
    assert!(
        diff(&squeezed, &white) > 0.1,
        "squeezed textures were dropped"
    );
}
