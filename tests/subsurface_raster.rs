//! Subsurface scattering in the raster renderers (`PhysicalMaterial::
//! subsurface`, shaded as pre-integrated skin is): what it must do that plain
//! diffuse does not.
//!
//! A sphere lit only from straight behind shows the camera nothing but its
//! silhouette's thin rim without subsurface scattering. With a mean free path
//! comparable to its radius, light comes through it and wraps round it, so
//! the side facing the camera glows — more in the channel that travels
//! furthest. With a mean free path far smaller than the sphere, nothing does.
//! And lit from the front, the scattering moves light, it does not make it:
//! the sphere is about as bright as with none.
//!
//! wgpu, and Metal with the `metal` feature. Skipped without a GPU adapter.

use threers::lights::{DirectionalLight, Light};
use threers::prelude::*;

const N: u32 = 96;

fn scene(subsurface: f32, radius: Vector3, from_behind: bool) -> Scene {
    let mut s = Scene::new();
    s.background = Color::BLACK;
    let mut sun = DirectionalLight::new(Color::WHITE, 3.0);
    sun.direction = if from_behind {
        Vector3::new(0.0, 0.0, 1.0)
    } else {
        Vector3::new(0.0, 0.0, -1.0)
    };
    let mut l = Object3D::light(Light::Directional(sun));
    l.position = if from_behind {
        Vector3::new(0.0, 0.0, -5.0)
    } else {
        Vector3::new(0.0, 0.0, 5.0)
    };
    s.add(l);
    let m = PhysicalMaterial::new(Color::new(0.9, 0.8, 0.7))
        .with_roughness(0.8)
        .with_metalness(0.0)
        .with_subsurface(subsurface, radius);
    s.add(Object3D::mesh(Mesh::new(
        SphereGeometry::new(1.0, 96, 48),
        Material::Physical(m),
    )));
    s
}

fn camera() -> PerspectiveCamera {
    let mut c = PerspectiveCamera::new(35.0, 1.0, 0.1, 100.0);
    c.position = Vector3::new(0.0, 0.0, 4.5);
    c.look_at(Vector3::ZERO);
    c
}

/// Mean linear RGB over the middle of the disc (the side facing the camera).
fn centre(px: &[u8]) -> Vector3 {
    let lin = |b: u8| {
        let c = b as f32 / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let (mut s, mut n) = (Vector3::ZERO, 0.0);
    for y in N / 2 - 12..N / 2 + 12 {
        for x in N / 2 - 12..N / 2 + 12 {
            let i = ((y * N + x) * 4) as usize;
            s = s + Vector3::new(lin(px[i]), lin(px[i + 1]), lin(px[i + 2]));
            n += 1.0;
        }
    }
    s * (1.0 / n)
}

fn check(backend: &str, mut render: impl FnMut(&mut Scene) -> Vec<u8>) {
    let deep = Vector3::new(1.2, 0.5, 0.25);
    let plain = centre(&render(&mut scene(0.0, deep, true)));
    let glow = centre(&render(&mut scene(1.0, deep, true)));
    let shallow = centre(&render(&mut scene(1.0, deep * 0.01, true)));
    eprintln!("{backend}: backlit centre: plain {plain:?}, deep {glow:?}, shallow {shallow:?}");
    assert!(
        plain.x < 0.01,
        "{backend}: a plain sphere lit from behind shows light ({plain:?})"
    );
    assert!(
        glow.x > 0.05,
        "{backend}: no light through the sphere ({glow:?})"
    );
    assert!(
        glow.x > 1.5 * glow.z,
        "{backend}: red goes furthest, yet {glow:?}"
    );
    assert!(
        shallow.x < 0.2 * glow.x,
        "{backend}: a short mean free path still lets light through ({shallow:?})"
    );

    let front_plain = centre(&render(&mut scene(0.0, deep, false)));
    let front_ss = centre(&render(&mut scene(1.0, deep, false)));
    eprintln!("{backend}: front-lit centre: plain {front_plain:?}, subsurface {front_ss:?}");
    let ratio = front_ss.y / front_plain.y;
    assert!(
        ratio > 0.6 && ratio < 1.2,
        "{backend}: front-lit, subsurface keeps {ratio:.2} of the light"
    );
}

#[test]
fn raster_subsurface_lets_light_through_and_round() {
    let Ok(mut hr) = HeadlessRenderer::builder().size(N, N).build() else {
        eprintln!("skipping: no GPU adapter");
        return;
    };
    check("wgpu", |s| hr.render_to_rgba(s, &camera()));
}

#[cfg(metal_backend)]
#[test]
fn raster_subsurface_lets_light_through_and_round_on_metal() {
    use threers::metal::{MetalError, MetalHeadlessRenderer};
    let mut r = match MetalHeadlessRenderer::builder().size(N, N).build() {
        Ok(r) => r,
        Err(MetalError::NoDevice) => return,
        Err(e) => panic!("metal renderer: {e:?}"),
    };
    check("metal", |s| r.render_to_rgba(s, &camera()).unwrap());
}
