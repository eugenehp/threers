//! Displacement finer than the mesh: an engraved medallion on a two-triangle
//! plane, the way the Jägermeister bottle's embossing is displaced in an
//! offline render.
//!
//! The height map is drawn here: a raised rim, rings and a star, much finer
//! than the plane's four corners. Rendered twice with the path tracer, under a
//! low raking light:
//!
//! - left, `displacement_edge: 0` — the mesh's own vertices are displaced,
//!   and with four of them nothing moves;
//! - right, `displacement_edge: 0.004` — the plane is split until the map's
//!   detail shows and displaced on the CPU with normals from the moved
//!   surface, so the relief casts its own shadows.
//!
//! For the raster renderers, `geometries::tessellate_for_displacement` gives
//! the same dense mesh; the material's `displacement_map` then moves it in
//! the vertex shader.
//!
//! ```text
//! cargo run --release --example displacement_detail --features raytrace,parallel
//! ```
//!
//! Writes `out/displacement_detail.png`.

use std::sync::Arc;
use threers::lights::{DirectionalLight, Light};
use threers::raytrace::{BackgroundMode, RaytraceRenderer, RaytraceSettings};
use threers::textures::{Texture, TextureFormat};
use threers::{
    encode_png, AmbientLight, Color, Mesh, Object3D, PerspectiveCamera, PlaneGeometry, Scene,
    StandardMaterial, Vector3,
};

const W: u32 = 400;
const H: u32 = 400;

/// The medallion: a rim, three rings and a five-pointed star, smooth-edged.
fn medallion(size: u32) -> Arc<Texture> {
    let mut data = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let (u, v) = (
                x as f32 / size as f32 * 2.0 - 1.0,
                y as f32 / size as f32 * 2.0 - 1.0,
            );
            let r = (u * u + v * v).sqrt();
            let a = v.atan2(u);
            let band = |r0: f32, w: f32| (1.0 - ((r - r0).abs() / w)).clamp(0.0, 1.0);
            let rim = band(0.85, 0.06);
            let rings = band(0.7, 0.015) + band(0.62, 0.015) + band(0.54, 0.015);
            // A star: radius swinging between 0.18 and 0.45 five times round.
            let star_r = 0.18 + 0.27 * (0.5 + 0.5 * (a * 5.0).cos()).powf(3.0);
            let star = ((star_r - r) / 0.02).clamp(0.0, 1.0);
            let h = (rim + rings * 0.6 + star * 0.8).min(1.0);
            let b = (h * 255.0) as u8;
            data.extend([b, b, b, 255]);
        }
    }
    Arc::new(Texture::new(size, size, TextureFormat::Rgba8Unorm, data))
}

fn scene() -> Scene {
    let mut s = Scene::new();
    s.background = Color::from_hex(0x101216);
    s.add_light(AmbientLight::new(Color::from_hex(0x30343c), 0.6));
    let mut sun = Object3D::light(Light::Directional({
        let mut l = DirectionalLight::new(Color::from_hex(0xfff0dc), 3.0);
        // Low, from the left: the relief shows by its shadows.
        l.direction = Vector3::new(1.0, -0.35, -0.3).normalize();
        l
    }));
    sun.position = Vector3::new(-5.0, 1.75, 1.5);
    s.add(sun);

    let mut m = StandardMaterial::new(Color::from_hex(0xb08d57))
        .with_roughness(0.45)
        .with_metalness(0.9);
    m.displacement_map = Some(medallion(512));
    m.displacement_scale = 0.06;
    let mut plate = Object3D::mesh(Mesh::new(PlaneGeometry::new(2.0, 2.0), m.into()));
    plate.rotate_x(-std::f32::consts::FRAC_PI_2);
    s.add(plate);
    s
}

fn main() {
    let mut camera = PerspectiveCamera::new(40.0, 1.0, 0.1, 100.0);
    camera.position = Vector3::new(0.0, 2.4, 1.4);
    camera.look_at(Vector3::ZERO);

    let spp = std::env::var("SPP")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(64);
    let mut halves = Vec::new();
    for edge in [0.0f32, 0.004] {
        let mut r = RaytraceRenderer::new(W, H);
        r.set_settings(RaytraceSettings {
            samples_per_pixel: spp,
            max_bounces: 4,
            background: BackgroundMode::Color,
            displacement_edge: edge,
            ..Default::default()
        });
        let t = std::time::Instant::now();
        halves.push(r.render_to_rgba(&mut scene(), &camera));
        let tris = r.traced_scene().map_or(0, |s| s.tris.len());
        println!(
            "displacement_edge {edge}: {tris} triangles, {:.1} s",
            t.elapsed().as_secs_f32()
        );
    }
    let mut sheet = vec![0u8; (W * 2 * H * 4) as usize];
    for y in 0..H as usize {
        for (k, half) in halves.iter().enumerate() {
            let src = y * W as usize * 4;
            let dst = (y * W as usize * 2 + k * W as usize) * 4;
            sheet[dst..dst + W as usize * 4].copy_from_slice(&half[src..src + W as usize * 4]);
        }
    }
    std::fs::create_dir_all("out").unwrap();
    std::fs::write("out/displacement_detail.png", encode_png(W * 2, H, &sheet)).unwrap();
    println!("wrote out/displacement_detail.png");
}
