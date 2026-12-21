//! Condensation drops and UDIM tile sets, rendered.
//!
//! - Water drops (`geometries::condensation`) on a striped plate bend the
//!   stripes under them: in the path tracer, and in the raster renderer's
//!   refraction pass (which drew no instanced glass before).
//! - A plane whose UVs span two UDIM tiles, red 1001 and blue 1002, packed
//!   (`UdimSet::pack`) and remapped (`UdimLayout::remap_geometry`), shows red
//!   on its left half and blue on its right — up to the seam, with neither
//!   colour bleeding into the other — in both renderers.

use std::sync::Arc;
use threers::core::BufferAttribute;
use threers::geometries::{condensation, water_material, CondensationOptions, ScatterOptions};
use threers::math::Matrix4;
use threers::prelude::*;
use threers::raytrace::{BackgroundMode, RaytraceRenderer, RaytraceSettings};
use threers::textures::udim::{UdimPackOptions, UdimSet};
use threers::textures::{Texture, TextureFormat};

const N: u32 = 64;

fn top_camera() -> PerspectiveCamera {
    let mut c = PerspectiveCamera::new(30.0, 1.0, 0.1, 100.0);
    c.position = Vector3::new(0.0, 4.0, 0.0001);
    c.look_at(Vector3::ZERO);
    c
}

fn drops_scene(with_drops: bool) -> Scene {
    let mut s = Scene::new();
    s.background = Color::WHITE;
    s.add_light(AmbientLight::new(Color::WHITE, 1.0));
    let plate = PlaneGeometry::new(2.0, 2.0);
    let flat = Matrix4::compose(
        Vector3::ZERO,
        Quaternion::from_axis_angle(Vector3::new(1.0, 0.0, 0.0), -std::f32::consts::FRAC_PI_2),
        Vector3::ONE,
    );
    // Stripes, so refraction shows as stripes bent out of line.
    let side = 64u32;
    let stripes: Vec<u8> = (0..side * side)
        .flat_map(|i| {
            if (i % side / 4).is_multiple_of(2) {
                [20, 20, 20, 255]
            } else {
                [220, 220, 220, 255]
            }
        })
        .collect();
    let mut m = BasicMaterial::new(Color::WHITE);
    m.map = Some(Arc::new(Texture::new(
        side,
        side,
        TextureFormat::Rgba8Unorm,
        stripes,
    )));
    let mut o = Object3D::mesh(Mesh::new(plate.clone(), Material::Basic(m)));
    o.rotate_x(-std::f32::consts::FRAC_PI_2);
    s.add(o);
    if with_drops {
        let drops = condensation(
            &plate,
            flat,
            water_material(),
            &CondensationOptions {
                scatter: ScatterOptions {
                    count: 300,
                    seed: 5,
                    scale: (0.03, 0.08),
                    min_spacing: 0.1,
                    ..Default::default()
                },
                ..Default::default()
            },
        );
        assert!(drops.count() > 100, "only {} drops", drops.count());
        s.add(Object3D::instanced_mesh(drops));
    }
    s
}

/// How many pixels the drops changed by more than a tenth of full scale.
fn changed(a: &[u8], b: &[u8]) -> usize {
    a.chunks(4)
        .zip(b.chunks(4))
        .filter(|(p, q)| (p[1] as i32 - q[1] as i32).abs() > 25)
        .count()
}

#[test]
fn drops_refract_what_is_behind_them() {
    let settings = RaytraceSettings {
        samples_per_pixel: 16,
        max_bounces: 8,
        background: BackgroundMode::Color,
        denoise: false,
        ..Default::default()
    };
    let render = |wet: bool| {
        let mut r = RaytraceRenderer::new(N, N);
        r.set_settings(settings.clone());
        r.render_to_rgba(&mut drops_scene(wet), &top_camera())
    };
    let n = changed(&render(false), &render(true));
    eprintln!("path tracer: the drops change {n} of {} pixels", N * N);
    assert!(
        n > (N * N / 10) as usize,
        "the drops refract nothing ({n} pixels)"
    );

    if let Ok(mut hr) = HeadlessRenderer::builder().size(N, N).build() {
        let bare = hr.render_to_rgba(&mut drops_scene(false), &top_camera());
        let wet = hr.render_to_rgba(&mut drops_scene(true), &top_camera());
        let n = changed(&bare, &wet);
        eprintln!("raster: the drops change {n} of {} pixels", N * N);
        // Screen-space refraction, as three.js's transmission, shifts what is
        // behind by the drop's thickness along one refracted ray: on drops a
        // few hundredths of a unit tall over stripes an eighth of a unit wide
        // that moves a few edges, where the path tracer's curved lenses bend
        // whole stripes. It drew none of them before instanced glass was
        // drawn copy by copy (0 pixels).
        assert!(n > 32, "raster: the drops refract nothing ({n} pixels)");
    }
}

fn udim_scene() -> Scene {
    let tile = |rgba: [u8; 4]| {
        Arc::new(Texture::new(
            32,
            32,
            TextureFormat::Rgba8Unorm,
            rgba.repeat(32 * 32),
        ))
    };
    let mut set = UdimSet::new();
    set.insert(1001, tile([230, 20, 20, 255]))
        .insert(1002, tile([20, 20, 230, 255]));
    let atlas = set
        .pack(&UdimPackOptions {
            max_side: 256,
            gutter: 4,
        })
        .unwrap();
    let mut g = PlaneGeometry::with_segments(2.0, 1.0, 2, 1);
    let mut uv = g.get_attribute("uv").unwrap().array.clone();
    for i in (0..uv.len()).step_by(2) {
        uv[i] *= 2.0; // u 0–2: two tiles across
    }
    g.set_attribute("uv", BufferAttribute::new(uv, 2));
    assert_eq!(atlas.layout.remap_geometry(&mut g), 0);
    let mut m = BasicMaterial::new(Color::WHITE);
    m.map = Some(atlas.texture.clone());
    let mut s = Scene::new();
    s.background = Color::BLACK;
    let mut o = Object3D::mesh(Mesh::new(g, Material::Basic(m)));
    o.rotate_x(-std::f32::consts::FRAC_PI_2);
    s.add(o);
    s
}

fn check_halves(px: &[u8], who: &str) {
    // The plane spans x -1..1 and fills the middle of the frame; sample the
    // middle row, left and right of the seam and right next to it.
    let row = N / 2;
    let at = |x: u32| {
        let i = ((row * N + x) * 4) as usize;
        [px[i], px[i + 1], px[i + 2]]
    };
    // Compared channel to channel: tone mapping lifts both a little.
    for x in [N / 2 - 12, N / 2 - 3] {
        let p = at(x);
        assert!(
            p[0] as f32 > 2.0 * p[2] as f32 && p[0] > 120,
            "{who}: left of the seam at {x} is {p:?}, not red"
        );
    }
    for x in [N / 2 + 2, N / 2 + 12] {
        let p = at(x);
        assert!(
            p[2] as f32 > 2.0 * p[0] as f32 && p[2] > 120,
            "{who}: right of the seam at {x} is {p:?}, not blue"
        );
    }
}

#[test]
fn a_udim_set_shows_each_tile_on_its_own_square() {
    let mut r = RaytraceRenderer::new(N, N);
    r.set_settings(RaytraceSettings {
        samples_per_pixel: 4,
        background: BackgroundMode::Color,
        denoise: false,
        ..Default::default()
    });
    let mut c = top_camera();
    c.position = Vector3::new(0.0, 2.4, 0.0001);
    check_halves(&r.render_to_rgba(&mut udim_scene(), &c), "path tracer");
    if let Ok(mut hr) = HeadlessRenderer::builder().size(N, N).build() {
        check_halves(&hr.render_to_rgba(&mut udim_scene(), &c), "raster");
    }
}

/// The drops on the native Metal renderer, which draws refracting glass as
/// three.js's transmission: instanced, they bend the stripes too.
#[cfg(metal_backend)]
#[test]
fn drops_refract_on_metal() {
    use threers::metal::{MetalError, MetalHeadlessRenderer};
    let mut r = match MetalHeadlessRenderer::builder().size(N, N).build() {
        Ok(r) => r,
        Err(MetalError::NoDevice) => return,
        Err(e) => panic!("metal renderer: {e:?}"),
    };
    let bare = r
        .render_to_rgba(&mut drops_scene(false), &top_camera())
        .unwrap();
    let wet = r
        .render_to_rgba(&mut drops_scene(true), &top_camera())
        .unwrap();
    let n = changed(&bare, &wet);
    eprintln!("metal: the drops change {n} of {} pixels", N * N);
    assert!(n > 32, "metal: the drops refract nothing ({n} pixels)");
}
