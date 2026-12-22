//! `ShadowSettings::taps` (#15): how many compares a PCF lookup takes. 0 keeps
//! the filter's own count, so `taps: 0` and `taps: 12` on `ShadowType::Pcf`
//! draw the same bytes; one tap is a single compare, a hard edge of a couple
//! of grey levels; 64 make a smoother penumbra than 12, whose disc, turned
//! per point, leaves neighbouring pixels further apart.
//!
//! A box on a floor under a sun from straight above, seen from above, with a
//! wide filter on a small map so the penumbra spans many pixels.
//!
//! Both renderers: wgpu, and Metal with the `metal` feature. Skipped without
//! a GPU adapter.

use threers::cameras::OrthographicCamera;
use threers::lights::{DirectionalLight, Light, ShadowType};
use threers::prelude::*;

const N: u32 = 128;

fn scene(taps: u32) -> Scene {
    let mut s = Scene::new();
    s.background = Color::from_hex(0x000000);
    let mut sun = DirectionalLight::new(Color::WHITE, 2.0);
    sun.direction = Vector3::new(0.0, -1.0, 0.0);
    sun.cast_shadow = true;
    sun.shadow.map_size = 256;
    sun.shadow.camera_size = 6.0;
    sun.shadow.camera_near = 0.5;
    sun.shadow.camera_far = 20.0;
    sun.shadow.radius = 4.0;
    sun.shadow.filter = Some(ShadowType::Pcf);
    sun.shadow.taps = taps;
    let mut sun = Object3D::light(Light::Directional(sun));
    sun.position = Vector3::new(0.0, 8.0, 0.0);
    s.add(sun);

    let mut floor = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(10.0, 10.0),
        LambertMaterial::new(Color::WHITE).into(),
    ));
    floor.rotate_x(-std::f32::consts::FRAC_PI_2);
    floor.receive_shadow = true;
    s.add(floor);
    // Lifted off the floor and seen from above, the box itself is lit: the
    // shadow shows only past its edges, and only through the floor.
    let mut b = Object3D::mesh(Mesh::new(
        BoxGeometry::new(1.2, 0.2, 1.2),
        LambertMaterial::new(Color::from_hex(0x000000)).into(),
    ));
    b.position = Vector3::new(0.0, 2.0, 0.0);
    b.cast_shadow = true;
    s.add(b);
    s
}

/// Seen from below the sun, tilted so the shadow shows beside the box.
fn camera() -> OrthographicCamera {
    let mut c = OrthographicCamera::new(-2.0, 2.0, 2.0, -2.0, 0.1, 30.0);
    c.position = Vector3::new(0.0, 10.0, 0.001);
    c.look_at(Vector3::ZERO);
    c
}

/// The distinct brightnesses in the frame other than full shadow and full
/// light (the penumbra's levels), and how many pixels have one.
fn penumbra(rgba: &[u8]) -> (usize, usize) {
    let red: Vec<u8> = rgba.chunks(4).map(|p| p[0]).collect();
    let (lo, hi) = (*red.iter().min().unwrap(), *red.iter().max().unwrap());
    let between: Vec<u8> = red
        .into_iter()
        .filter(|&v| v > lo + 2 && v + 2 < hi)
        .collect();
    let mut levels = between.clone();
    levels.sort_unstable();
    levels.dedup();
    (levels.len(), between.len())
}

/// The mean step between horizontal neighbours across `mask`'s penumbra
/// pixels: the filter's noise.
fn roughness(rgba: &[u8], mask: &[u8]) -> f64 {
    let red = |img: &[u8], x: u32, y: u32| img[((y * N + x) * 4) as usize] as i32;
    let (lo, hi) = (
        mask.chunks(4).map(|p| p[0]).min().unwrap() as i32,
        mask.chunks(4).map(|p| p[0]).max().unwrap() as i32,
    );
    let (mut sum, mut n) = (0i64, 0i64);
    for y in 0..N {
        for x in 0..N - 1 {
            let m = red(mask, x, y);
            if m > lo + 2 && m + 2 < hi {
                sum += (red(rgba, x + 1, y) - red(rgba, x, y)).abs() as i64;
                n += 1;
            }
        }
    }
    sum as f64 / n.max(1) as f64
}

fn check(backend: &str, mut render: impl FnMut(u32) -> Vec<u8>) {
    let own = render(0);
    let twelve = render(12);
    let one = render(1);
    let many = render(64);
    let (lvl_own, px_own) = penumbra(&own);
    let (lvl_one, _) = penumbra(&one);
    let (rough_own, rough_many) = (roughness(&own, &own), roughness(&many, &own));
    eprintln!(
        "{backend}: penumbra levels — 12 taps {lvl_own}, one {lvl_one}; \
         roughness — 12 taps {rough_own:.2}, 64 {rough_many:.2}"
    );
    assert!(
        px_own > 200,
        "{backend}: no penumbra to measure ({px_own} pixels)"
    );
    assert!(
        own == twelve,
        "{backend}: taps 0 and 12 differ on Pcf, whose own count is 12"
    );
    assert!(
        lvl_one <= 4 && lvl_own > 4 * lvl_one,
        "{backend}: one tap left {lvl_one} penumbra levels (12 taps: {lvl_own})"
    );
    assert!(
        // The penumbra's own gradient stays; only the filter's noise goes.
        rough_many < rough_own * 0.85,
        "{backend}: 64 taps are no smoother than 12 ({rough_many:.2} against {rough_own:.2})"
    );
}

#[test]
fn shadow_taps_set_the_pcf_compare_count() {
    let Ok(mut r) = threers::HeadlessRenderer::builder().size(N, N).build() else {
        eprintln!("skipping: no GPU adapter");
        return;
    };
    check("wgpu", |taps| r.render_to_rgba(&mut scene(taps), &camera()));
}

#[cfg(metal_backend)]
#[test]
fn shadow_taps_set_the_pcf_compare_count_on_metal() {
    use threers::metal::{MetalError, MetalHeadlessRenderer};
    let mut r = match MetalHeadlessRenderer::builder().size(N, N).build() {
        Ok(r) => r,
        Err(MetalError::NoDevice) => return,
        Err(e) => panic!("metal renderer: {e:?}"),
    };
    check("metal", |taps| {
        r.render_to_rgba(&mut scene(taps), &camera()).unwrap()
    });
}
