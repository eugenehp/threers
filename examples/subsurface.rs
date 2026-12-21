//! Subsurface scattering in the path tracer (`PhysicalMaterial::subsurface`):
//! the same jade teapot twice, left without and right with, lit from behind.
//!
//! Without it, the light behind the teapot only rims its edge. With it, light
//! goes into the stone, scatters there and comes out on the side facing the
//! camera: the thin spout, handle and lid glow, and the shadowed side is not
//! black. Green travels furthest in jade (`subsurface_radius` is longest in
//! green), so what comes through is greener and deeper than the surface.
//!
//! The walk is in world units: the teapot is about 2 units across and light
//! goes a few tenths of a unit before it scatters. Shrink the teapot and keep
//! the radius, and it turns to glass-like milk; grow it, and to opaque stone.
//!
//! ```text
//! cargo run --release --example subsurface --features raytrace,parallel
//! SPP=128 cargo run --release --example subsurface --features raytrace,parallel  # quick, grainy
//! ```
//!
//! Writes `out/subsurface.png`, and `out/subsurface_raster.png` from the raster
//! renderer's approximation of the same material.

use threers::geometries::{TeapotGeometry, TeapotOptions};
use threers::lights::{Light, PointLight};
use threers::raytrace::{BackgroundMode, RaytraceRenderer, RaytraceSettings};
use threers::{
    encode_png, AmbientLight, Color, Material, Mesh, Object3D, PerspectiveCamera, PhysicalMaterial,
    PlaneGeometry, Scene, StandardMaterial, Vector3,
};

const W: u32 = 640;
const H: u32 = 360;

fn scene() -> Scene {
    let mut s = Scene::new();
    s.background = Color::from_hex(0x0c0e12);
    s.add_light(AmbientLight::new(Color::from_hex(0x404858), 0.15));
    // The back light, warm and strong, behind and a little above.
    let mut back = Object3D::light(Light::Point(PointLight::new(
        Color::from_hex(0xfff0d8),
        160.0,
    )));
    back.position = Vector3::new(0.0, 2.6, -3.2);
    s.add(back);
    // A weak front fill so the near sides read.
    let mut fill = Object3D::light(Light::Point(PointLight::new(
        Color::from_hex(0xc8d8ff),
        12.0,
    )));
    fill.position = Vector3::new(2.0, 2.5, 5.0);
    s.add(fill);

    let teapot = TeapotGeometry::new(TeapotOptions {
        size: 1.0,
        segments: 16,
        ..Default::default()
    });
    let jade = |subsurface: f32| {
        Material::Physical(
            PhysicalMaterial::new(Color::from_hex(0x6fbf86))
                .with_roughness(0.35)
                .with_metalness(0.0)
                .with_subsurface(subsurface, Vector3::new(0.12, 0.35, 0.15)),
        )
    };
    for (x, ss) in [(-1.55f32, 0.0f32), (1.55, 1.0)] {
        let mut pot = Object3D::mesh(Mesh::new(teapot.clone(), jade(ss)));
        pot.position = Vector3::new(x, 0.75, 0.0);
        s.add(pot);
    }

    let mut floor = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(30.0, 30.0),
        StandardMaterial::new(Color::from_hex(0x2a2a2e))
            .with_roughness(0.6)
            .with_metalness(0.0)
            .into(),
    ));
    floor.rotate_x(-std::f32::consts::FRAC_PI_2);
    s.add(floor);
    s
}

fn main() {
    let mut camera = PerspectiveCamera::new(32.0, W as f32 / H as f32, 0.1, 100.0);
    camera.position = Vector3::new(0.0, 2.3, 7.5);
    camera.look_at(Vector3::new(0.0, 0.8, 0.0));

    let mut r = RaytraceRenderer::new(W, H);
    r.set_settings(RaytraceSettings {
        samples_per_pixel: std::env::var("SPP")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(512),
        max_bounces: 12,
        background: BackgroundMode::Color,
        ..Default::default()
    });
    let t = std::time::Instant::now();
    let rgba = r.render_to_rgba(&mut scene(), &camera);
    std::fs::create_dir_all("out").unwrap();
    std::fs::write("out/subsurface.png", encode_png(W, H, &rgba)).unwrap();
    println!(
        "wrote out/subsurface.png in {:.1} s",
        t.elapsed().as_secs_f32()
    );

    // The same scene in the raster renderer, where subsurface scattering is
    // shaded as pre-integrated skin is rather than walked: an approximation
    // for previews and realtime, from the same material.
    if let Ok(mut hr) = threers::HeadlessRenderer::builder().size(W, H).build() {
        let px = hr.render_to_rgba(&mut scene(), &camera);
        std::fs::write("out/subsurface_raster.png", encode_png(W, H, &px)).unwrap();
        println!("wrote out/subsurface_raster.png");
    }
}
