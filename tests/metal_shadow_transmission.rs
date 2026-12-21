//! A transmissive caster's shadow on the native Metal backend: thin glass
//! (a physical material with `transmission` and no `thickness`) lets its
//! share of light through its shadow, dithered and filtered into a partial
//! shadow, as the wgpu renderer does — the volume shadow shells of
//! `geometry_nodes::volume_shadow_casters` are such casters. Metal once
//! cast them as solid.
//!
//! ```bash
//! cargo test --features metal --test metal_shadow_transmission
//! ```

#![cfg(metal_backend)]

use threers::lights::{DirectionalLight, Light};
use threers::materials::{Material, PhysicalMaterial};
use threers::{
    Color, HeadlessRenderer, Mesh, Object3D, PerspectiveCamera, PlaneGeometry, RenderBackend,
    Scene, StandardMaterial, Vector3,
};

const W: u32 = 96;
const H: u32 = 96;

/// Thin white glass with no Fresnel loss (`ior` 1) passes `transmission`
/// of the light; `None` is no caster at all.
fn scene(transmission: Option<f32>) -> Scene {
    let mut s = Scene::new();
    s.background = Color::from_hex(0x000000);
    let mut sun = DirectionalLight::new(Color::WHITE, 2.0);
    sun.cast_shadow = true;
    sun.shadow.camera_size = 8.0;
    let mut light = Object3D::light(Light::Directional(sun));
    light.position = Vector3::new(0.0, 6.0, 0.001);
    s.add(light);
    let mut floor = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(8.0, 8.0),
        StandardMaterial::new(Color::from_hex(0xb0b0b0))
            .with_roughness(1.0)
            .into(),
    ));
    floor.rotate_x(-std::f32::consts::FRAC_PI_2);
    floor.receive_shadow = true;
    s.add(floor);
    if let Some(t) = transmission {
        let mut glass = PhysicalMaterial::new(Color::WHITE);
        glass.transmission = t;
        glass.thickness = 0.0;
        glass.ior = 1.0;
        glass.side = 2;
        // Shadow only, as the volume shells are: the camera sees the floor.
        glass.render_state.color_write = false;
        glass.render_state.depth_write = Some(false);
        let mut caster = Object3D::mesh(Mesh::new(
            PlaneGeometry::new(3.0, 3.0),
            Material::Physical(glass),
        ));
        caster.rotate_x(-std::f32::consts::FRAC_PI_2);
        caster.position.y = 1.5;
        caster.cast_shadow = true;
        s.add(caster);
    }
    s
}

/// The mean brightness of the middle of the frame, the floor under the
/// caster, in linear light (the frame is sRGB-encoded) scaled to 0–255.
fn shade(metal: bool, transmission: Option<f32>) -> f64 {
    let mut hr = HeadlessRenderer::builder()
        .backend(if metal {
            RenderBackend::Metal
        } else {
            RenderBackend::Wgpu
        })
        .size(W, H)
        .build()
        .expect("headless renderer");
    assert_eq!(hr.is_native_metal(), metal);
    let mut camera = PerspectiveCamera::new(40.0, 1.0, 0.1, 100.0);
    camera.position = Vector3::new(0.0, 6.0, 0.01);
    camera.target = Vector3::ZERO;
    let px = hr.render_to_rgba_resolved(&mut scene(transmission), &camera);
    let (x0, x1, y0, y1) = (W / 2 - 12, W / 2 + 12, H / 2 - 12, H / 2 + 12);
    let mut sum = 0.0;
    for y in y0..y1 {
        for x in x0..x1 {
            let i = ((y * W + x) * 4) as usize;
            let linear = |c: u8| {
                let c = c as f64 / 255.0;
                255.0
                    * if c <= 0.04045 {
                        c / 12.92
                    } else {
                        ((c + 0.055) / 1.055).powf(2.4)
                    }
            };
            sum += (linear(px[i]) + linear(px[i + 1]) + linear(px[i + 2])) / 3.0;
        }
    }
    sum / ((x1 - x0) * (y1 - y0)) as f64
}

#[test]
fn thin_glass_casts_a_partial_shadow_on_metal_as_on_wgpu() {
    if threers::metal::MetalDevice::new().is_err() {
        eprintln!("skipping: no Metal device");
        return;
    }
    for metal in [false, true] {
        let lit = shade(metal, None);
        let dark = shade(metal, Some(0.0));
        let half = shade(metal, Some(0.5));
        let backend = if metal { "Metal" } else { "wgpu" };
        eprintln!("{backend}: lit {lit:.1}, opaque caster {dark:.1}, half-transmitting {half:.1}");
        assert!(
            lit - dark > 15.0,
            "{backend}: the opaque caster casts no shadow ({lit:.1} vs {dark:.1})"
        );
        // Half the light through: well between, not solid and not gone.
        let t = (half - dark) / (lit - dark);
        assert!(
            (0.35..0.65).contains(&t),
            "{backend}: thin glass passing half the light leaves {:.0}% of it",
            t * 100.0
        );
    }
    let (w, m) = (shade(false, Some(0.5)), shade(true, Some(0.5)));
    assert!(
        (w - m).abs() < 3.0,
        "the partial shadow is {w:.1} on wgpu and {m:.1} on Metal"
    );
}
