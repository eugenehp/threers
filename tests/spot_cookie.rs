//! Spot-light cookies (three.js `SpotLight.map`).
//!
//! A spot light lights a floor through a four-colour cookie. Which colour a
//! floor point gets comes from geometry, not from another renderer: project the
//! point through the light's shadow camera (`Matrix4::look_at` from the light
//! along its direction, a square frustum `2 · angle` wide) and read the
//! quadrant. Each pixel is the cookie-lit frame over the same frame without a
//! cookie, so falloff and the cone cancel and what is left is the cookie's
//! colour. That pins the orientation down too: UV (0, 0) at the frustum's
//! lower left, and the image's top row at the top, as three.js has it.
//!
//! The cookies share a texture with the rect-area light tables, which then sit
//! in the corner of a larger layer; a rect-area light must look the same with a
//! cookie in the scene as without.
//!
//! Both renderers: wgpu, and Metal with the `metal` feature.
//!
//! Skipped when no GPU adapter is available.

use std::sync::Arc;
use threers::lights::{Light, RectAreaLight, SpotLight};
use threers::prelude::*;
use threers::textures::{Texture, TextureFormat};

const N: u32 = 256;
const EYE: Vector3 = Vector3::new(0.0, 12.0, 9.0);
const FOV_DEG: f32 = 50.0;
const LIGHT: Vector3 = Vector3::new(1.0, 7.0, 2.0);
const AIM: Vector3 = Vector3::new(-0.5, 0.0, -0.5);
const ANGLE: f32 = 0.7;

/// The image's quadrants, linear RGB: top left, top right, bottom left,
/// bottom right, as the image is stored (row 0 at the top).
const QUADRANTS: [[f32; 3]; 4] = [
    [1.0, 0.0, 0.0],
    [0.0, 1.0, 0.0],
    [0.0, 0.0, 1.0],
    [1.0, 1.0, 1.0],
];

fn cookie() -> Arc<Texture> {
    let s = 64u32;
    let mut data = Vec::with_capacity((s * s * 4) as usize);
    for y in 0..s {
        for x in 0..s {
            let q = (y >= s / 2) as usize * 2 + (x >= s / 2) as usize;
            data.extend(QUADRANTS[q].map(|c| (c * 255.0) as u8));
            data.push(255);
        }
    }
    // Linear bytes, so the quadrant colours are the ratios measured.
    Arc::new(Texture::new(s, s, TextureFormat::Rgba8Unorm, data))
}

fn spot(map: Option<Arc<Texture>>, aim: Vector3) -> Object3D {
    let mut l = SpotLight::new(Color::WHITE, 80.0);
    l.angle = ANGLE;
    l.penumbra = 0.0;
    l.direction = (aim - LIGHT).normalize();
    l.map = map;
    let mut obj = Object3D::light(Light::Spot(l));
    obj.position = LIGHT;
    obj
}

fn floor(s: &mut Scene) {
    let mut m = StandardMaterial::new(Color::WHITE);
    m.metalness = 0.0;
    m.roughness = 1.0;
    let mut floor = Object3D::mesh(Mesh::new(PlaneGeometry::new(60.0, 60.0), m.into()));
    floor.rotate_x(-std::f32::consts::FRAC_PI_2);
    s.add(floor);
}

fn scene(map: Option<Arc<Texture>>) -> Scene {
    let mut s = Scene::new();
    s.background = Color::from_hex(0x000000);
    s.add(spot(map, AIM));
    floor(&mut s);
    s
}

fn camera() -> PerspectiveCamera {
    let mut c = PerspectiveCamera::new(FOV_DEG, 1.0, 0.1, 100.0);
    c.position = EYE;
    c.look_at(Vector3::ZERO);
    c
}

/// The floor point under pixel `(x, y)`.
fn floor_point(x: f32, y: f32) -> Option<Vector3> {
    let f = (Vector3::ZERO - EYE).normalize();
    let r = f.cross(Vector3::UP).normalize();
    let u = r.cross(f);
    let h = (FOV_DEG.to_radians() * 0.5).tan();
    let (nx, ny) = (x / N as f32 * 2.0 - 1.0, 1.0 - y / N as f32 * 2.0);
    let d = (f + r * (nx * h) + u * (ny * h)).normalize();
    if d.y >= 0.0 {
        return None;
    }
    Some(EYE + d * (-EYE.y / d.y))
}

/// The cookie UV at `p`, through the light's shadow camera.
fn cookie_uv(p: Vector3) -> Option<(f32, f32)> {
    let dir = (AIM - LIGHT).normalize();
    let view = Matrix4::look_at(LIGHT, LIGHT + dir, Vector3::UP).elements;
    let right = Vector3::new(view[0], view[4], view[8]);
    let up = Vector3::new(view[1], view[5], view[9]);
    let v = p - LIGHT;
    let depth = v.dot(dir);
    let k = 1.0 / (ANGLE.tan() * depth);
    let (nx, ny) = (v.dot(right) * k, v.dot(up) * k);
    (nx.abs() < 1.0 && ny.abs() < 1.0).then_some((nx * 0.5 + 0.5, ny * 0.5 + 0.5))
}

/// The quadrant colour expected at pixel `(x, y)`, or `None` near a quadrant
/// edge, outside the cone, or off the floor.
fn expected(x: u32, y: u32) -> Option<[f32; 3]> {
    let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
    let p = floor_point(cx, cy)?;
    let dir = (AIM - LIGHT).normalize();
    if (p - LIGHT).normalize().dot(dir) < (ANGLE * 0.9).cos() {
        return None;
    }
    let quadrant = |p: Vector3| {
        let (u, v) = cookie_uv(p)?;
        // v = 1 is the image's top row.
        Some((v < 0.5) as usize * 2 + (u >= 0.5) as usize)
    };
    let q = quadrant(p)?;
    for (dx, dy) in [(-3.0, 0.0), (3.0, 0.0), (0.0, -3.0), (0.0, 3.0)] {
        if quadrant(floor_point(cx + dx, cy + dy)?)? != q {
            return None;
        }
    }
    Some(QUADRANTS[q])
}

fn linear(b: u8) -> f64 {
    let c = b as f64 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

#[test]
fn a_cookie_tints_the_light_where_it_projects() {
    let Ok(mut hr) = HeadlessRenderer::builder().size(N, N).build() else {
        eprintln!("skipping: no GPU adapter");
        return;
    };
    tints("wgpu", |s| hr.render_to_rgba(s, &camera()));
}

#[test]
fn a_cookie_leaves_rect_area_lights_alone() {
    let Ok(mut hr) = HeadlessRenderer::builder().size(N, N).build() else {
        eprintln!("skipping: no GPU adapter");
        return;
    };
    leaves_rect_lights_alone("wgpu", |s| hr.render_to_rgba(s, &camera()));
}

#[cfg(metal_backend)]
fn metal() -> Option<threers::metal::MetalHeadlessRenderer> {
    use threers::metal::{MetalError, MetalHeadlessRenderer};
    match MetalHeadlessRenderer::builder().size(N, N).build() {
        Ok(r) => Some(r),
        Err(MetalError::NoDevice) => None,
        Err(e) => panic!("metal renderer: {e:?}"),
    }
}

#[cfg(metal_backend)]
#[test]
fn a_cookie_tints_the_light_where_it_projects_on_metal() {
    let Some(mut r) = metal() else { return };
    tints("metal", |s| r.render_to_rgba(s, &camera()).unwrap());
}

#[cfg(metal_backend)]
#[test]
fn a_cookie_leaves_rect_area_lights_alone_on_metal() {
    let Some(mut r) = metal() else { return };
    leaves_rect_lights_alone("metal", |s| r.render_to_rgba(s, &camera()).unwrap());
}

/// A cookie far finer than the pixels it lands on — a one-texel checker at
/// 1024², some five texels to a pixel on this floor — must come out its
/// average, an even grey, not the aliased black-and-white noise one level
/// would give.
fn filters_from_afar(backend: &str, mut render: impl FnMut(&mut Scene) -> Vec<u8>) {
    let s = 1024u32;
    let data: Vec<u8> = (0..s * s)
        .flat_map(|i| {
            let v = if (i % s + i / s).is_multiple_of(2) {
                255
            } else {
                0
            };
            [v, v, v, 255]
        })
        .collect();
    let checker = Arc::new(Texture::new(s, s, TextureFormat::Rgba8Unorm, data));
    let lit = render(&mut scene(Some(checker)));
    let bare = render(&mut scene(None));
    let mut ratios = Vec::new();
    for y in 0..N {
        for x in 0..N {
            if expected(x, y).is_none() {
                continue;
            }
            let i = ((y * N + x) * 4) as usize;
            let base = linear(bare[i]);
            if base < 0.02 || base > 0.95 {
                continue;
            }
            ratios.push(linear(lit[i]) / base);
        }
    }
    let n = ratios.len() as f64;
    let mean = ratios.iter().sum::<f64>() / n;
    let sd = (ratios.iter().map(|r| (r - mean) * (r - mean)).sum::<f64>() / n).sqrt();
    eprintln!("{backend}: checker cookie from afar: mean {mean:.3}, spread {sd:.3} over {n} px");
    assert!(n > 1000.0);
    assert!(
        (mean - 0.5).abs() < 0.08,
        "{backend}: the checker averages to {mean:.3}, not a half"
    );
    assert!(sd < 0.08, "{backend}: the checker aliases (spread {sd:.3})");
}

#[test]
fn a_fine_cookie_is_filtered_from_afar() {
    let Ok(mut hr) = HeadlessRenderer::builder().size(N, N).build() else {
        eprintln!("skipping: no GPU adapter");
        return;
    };
    filters_from_afar("wgpu", |s| hr.render_to_rgba(s, &camera()));
}

#[cfg(metal_backend)]
#[test]
fn a_fine_cookie_is_filtered_from_afar_on_metal() {
    let Some(mut r) = metal() else { return };
    filters_from_afar("metal", |s| r.render_to_rgba(s, &camera()).unwrap());
}

fn tints(backend: &str, mut render: impl FnMut(&mut Scene) -> Vec<u8>) {
    let lit = render(&mut scene(Some(cookie())));
    let bare = render(&mut scene(None));
    let mut seen = [0usize; 4];
    let mut worst = 0.0f64;
    for y in 0..N {
        for x in 0..N {
            let Some(want) = expected(x, y) else { continue };
            let i = ((y * N + x) * 4) as usize;
            // The bare frame's brightest channel: white light on a white floor.
            let base = linear(bare[i])
                .max(linear(bare[i + 1]))
                .max(linear(bare[i + 2]));
            if base < 0.02 || base > 0.95 {
                continue;
            }
            let q = QUADRANTS.iter().position(|c| *c == want).unwrap();
            seen[q] += 1;
            for c in 0..3 {
                let got = linear(lit[i + c]) / base;
                worst = worst.max((got - want[c] as f64).abs());
            }
        }
    }
    eprintln!("{backend}: cookie quadrants seen {seen:?}, worst channel error {worst:.3}");
    for (q, n) in seen.iter().enumerate() {
        assert!(
            *n > 200,
            "{backend}: quadrant {q} barely in view ({n} px) — the fixture is off"
        );
    }
    assert!(
        worst < 0.08,
        "{backend}: a floor pixel's colour is {worst:.3} off its cookie quadrant's"
    );
}

fn leaves_rect_lights_alone(backend: &str, mut render: impl FnMut(&mut Scene) -> Vec<u8>) {
    let build = |with_cookie: bool| {
        let mut s = Scene::new();
        s.background = Color::from_hex(0x000000);
        let mut rect = Object3D::light(Light::RectArea(RectAreaLight::new(
            Color::from_hex(0xffb070),
            6.0,
            3.0,
            1.5,
        )));
        rect.position = Vector3::new(-1.0, 3.0, 2.0);
        rect.look_at(Vector3::ZERO);
        s.add(rect);
        if with_cookie {
            // Aimed up and away, so it lights nothing in view: only the
            // texture the tables live in changes. A 256² cookie makes the
            // layers four times the tables' size.
            let mut big = (*cookie()).clone();
            big.width = 256;
            big.height = 256;
            big.data = Arc::new(vec![255; 256 * 256 * 4]);
            s.add(spot(Some(Arc::new(big)), Vector3::new(0.0, 20.0, -30.0)));
        }
        let mut m = StandardMaterial::new(Color::from_hex(0xd0d0d0));
        m.roughness = 0.35;
        m.metalness = 0.0;
        let mut floor = Object3D::mesh(Mesh::new(PlaneGeometry::new(60.0, 60.0), m.into()));
        floor.rotate_x(-std::f32::consts::FRAC_PI_2);
        s.add(floor);
        s
    };
    let plain = render(&mut build(false));
    let cookied = render(&mut build(true));
    let lit = plain.chunks(4).filter(|p| p[0] > 20).count();
    assert!(
        lit > 2000,
        "{backend}: the rect light barely lights the floor ({lit} px)"
    );
    let worst = plain
        .iter()
        .zip(&cookied)
        .map(|(a, b)| (*a as i32 - *b as i32).abs())
        .max()
        .unwrap();
    assert!(
        worst <= 2,
        "{backend}: a cookie elsewhere in the scene moved the rect light's shading by {worst}/255"
    );
}

/// The path tracer, CPU and GPU: the same cookie, the same quadrants. Direct
/// light only from a delta light, so a pixel's only noise is where in it the
/// camera ray lands.
#[cfg(feature = "raytrace")]
#[test]
fn the_path_tracer_projects_the_same_cookie() {
    use threers::raytrace::{BackgroundMode, RaytraceRenderer, RaytraceSettings};
    let settings = RaytraceSettings {
        samples_per_pixel: 4,
        max_bounces: 1,
        min_bounces: 1,
        background: BackgroundMode::Color,
        clamp_indirect: 0.0,
        adaptive_threshold: 0.0,
        denoise: false,
        light_radius: 0.0,
        ..Default::default()
    };
    // Linear HDR, rescaled into the bytes `tints` measures: a ratio of two
    // frames lit by one light is all it reads, so the tone curve is not wanted.
    let to_bytes = |hdr: Vec<f32>| -> Vec<u8> {
        hdr.chunks(4)
            .flat_map(|p| {
                let enc = |c: f32| {
                    let c = (c * 0.25).clamp(0.0, 1.0) as f64;
                    let s = if c <= 0.0031308 {
                        c * 12.92
                    } else {
                        1.055 * c.powf(1.0 / 2.4) - 0.055
                    };
                    (s * 255.0).round() as u8
                };
                [enc(p[0]), enc(p[1]), enc(p[2]), 255]
            })
            .collect()
    };
    let mut cpu = RaytraceRenderer::new(N, N);
    cpu.set_settings(settings.clone());
    tints("path tracer (cpu)", |s| {
        to_bytes(cpu.render_to_hdr(s, &camera()))
    });
    match threers::raytrace::gpu::GpuBackend::headless() {
        Ok(backend) => {
            let mut gpu = RaytraceRenderer::with_backend(N, N, Box::new(backend));
            gpu.set_settings(settings);
            tints("path tracer (gpu)", |s| {
                to_bytes(gpu.render_to_hdr(s, &camera()))
            });
        }
        Err(e) => eprintln!("skipping the GPU backend: {e:?}"),
    }
}

/// The surfaces with lighting of their own — fur and sand — take the cookie
/// too: a cookie black on its left half darkens the left half of what the
/// light reaches and leaves the right as it was.
#[test]
fn fur_and_sand_are_tinted_by_the_cookie() {
    use threers::fur::{fur_object, FurMaterial};
    use threers::particles::sand::SandBed;
    use threers::particles::Heightfield;
    let Ok(mut hr) = HeadlessRenderer::builder().size(N, N).build() else {
        eprintln!("skipping: no GPU adapter");
        return;
    };
    let half_black = {
        let s = 16u32;
        let data: Vec<u8> = (0..s * s)
            .flat_map(|i| {
                if i % s < s / 2 {
                    [0, 0, 0, 255]
                } else {
                    [255, 255, 255, 255]
                }
            })
            .collect();
        Arc::new(Texture::new(s, s, TextureFormat::Rgba8Unorm, data))
    };
    type Make = Box<dyn Fn() -> Object3D>;
    let objects: [(&str, Make); 2] = [
        (
            "fur",
            Box::new(|| {
                let mut o = fur_object(PlaneGeometry::new(8.0, 8.0), &FurMaterial::default());
                o.rotate_x(-std::f32::consts::FRAC_PI_2);
                o
            }),
        ),
        (
            "sand",
            Box::new(|| SandBed::new(Heightfield::new([0.0, 0.0], [10.0, 10.0], 64, 0.0)).object()),
        ),
    ];
    for (name, make) in &objects {
        let frame = |map: Option<Arc<Texture>>, hr: &mut HeadlessRenderer| {
            let mut s = Scene::new();
            s.background = Color::BLACK;
            let mut l = SpotLight::new(Color::WHITE, 120.0);
            l.angle = 0.6;
            l.direction = Vector3::new(0.0, -1.0, -0.01).normalize();
            l.map = map;
            let mut o = Object3D::light(Light::Spot(l));
            o.position = Vector3::new(0.0, 6.0, 0.0);
            s.add(o);
            s.add(make());
            let mut c = PerspectiveCamera::new(45.0, 1.0, 0.1, 100.0);
            c.position = Vector3::new(0.0, 9.0, 0.01);
            c.look_at(Vector3::ZERO);
            hr.render_to_rgba(&mut s, &c)
        };
        let bare = frame(None, &mut hr);
        let cut = frame(Some(half_black.clone()), &mut hr);
        let sum = |px: &[u8], left: bool| -> f64 {
            let mut t = 0.0;
            for y in N / 4..3 * N / 4 {
                let xs = if left {
                    N / 4..N / 2 - 8
                } else {
                    N / 2 + 8..3 * N / 4
                };
                for x in xs {
                    let i = ((y * N + x) * 4) as usize;
                    t += linear(px[i]) + linear(px[i + 1]) + linear(px[i + 2]);
                }
            }
            t
        };
        let (left, right) = (
            sum(&cut, true) / sum(&bare, true),
            sum(&cut, false) / sum(&bare, false),
        );
        eprintln!("{name}: left keeps {left:.3}, right {right:.3}");
        assert!(
            sum(&bare, true) > 10.0,
            "{name}: the light does not reach it"
        );
        assert!(
            left < 0.1,
            "{name}: the cookie's black half lets {left:.3} through"
        );
        assert!(
            right > 0.9,
            "{name}: the cookie's white half keeps only {right:.3}"
        );
    }
}

/// Refracting glass (`TransparencyMode::Refract`, its own pass on wgpu) is
/// lit through the cookie too, where the backend has a texture unit for it
/// (native wgpu, and Metal): a frosted plate's highlight from a spot at the
/// camera goes dark on the cookie's black half.
fn glass_takes_the_cookie(backend: &str, mut render: impl FnMut(&mut Scene) -> Vec<u8>) {
    use threers::materials::TransparencyMode;
    let half_black = {
        let s = 16u32;
        let data: Vec<u8> = (0..s * s)
            .flat_map(|i| {
                if i % s < s / 2 {
                    [0, 0, 0, 255]
                } else {
                    [255, 255, 255, 255]
                }
            })
            .collect();
        Arc::new(Texture::new(s, s, TextureFormat::Rgba8Unorm, data))
    };
    let frame = |map: Option<Arc<Texture>>, render: &mut dyn FnMut(&mut Scene) -> Vec<u8>| {
        let mut s = Scene::new();
        s.background = Color::BLACK;
        let mut l = SpotLight::new(Color::WHITE, 60.0);
        l.angle = 0.6;
        l.direction = Vector3::new(0.0, 0.0, -1.0);
        l.map = map;
        let mut o = Object3D::light(Light::Spot(l));
        o.position = Vector3::new(0.0, 0.0, 4.0);
        s.add(o);
        let glass = PhysicalMaterial::new(Color::WHITE)
            .with_roughness(0.45)
            .with_transmission(1.0, 1.5, 0.1)
            .with_transparency(TransparencyMode::Refract);
        s.add(Object3D::mesh(Mesh::new(
            PlaneGeometry::new(4.0, 4.0),
            Material::Physical(glass),
        )));
        render(&mut s)
    };
    let bare = frame(None, &mut render);
    let cut = frame(Some(half_black), &mut render);
    let sum = |px: &[u8], left: bool| -> f64 {
        let mut t = 0.0;
        for y in N / 2 - 20..N / 2 + 20 {
            let xs = if left {
                N / 2 - 30..N / 2 - 6
            } else {
                N / 2 + 6..N / 2 + 30
            };
            for x in xs {
                let i = ((y * N + x) * 4) as usize;
                t += linear(px[i]) + linear(px[i + 1]) + linear(px[i + 2]);
            }
        }
        t
    };
    let (left, right) = (
        sum(&cut, true) / sum(&bare, true),
        sum(&cut, false) / sum(&bare, false),
    );
    eprintln!("{backend}: glass highlight keeps {left:.3} under black, {right:.3} under white");
    assert!(
        sum(&bare, true) > 5.0,
        "{backend}: no highlight on the glass"
    );
    assert!(
        left < 0.15,
        "{backend}: the cookie's black half lights the glass ({left:.3})"
    );
    assert!(
        right > 0.85,
        "{backend}: the white half dims the glass ({right:.3})"
    );
}

#[test]
fn refracting_glass_is_lit_through_the_cookie() {
    let Ok(mut hr) = HeadlessRenderer::builder().size(N, N).build() else {
        eprintln!("skipping: no GPU adapter");
        return;
    };
    glass_takes_the_cookie("wgpu", |s| hr.render_to_rgba(s, &camera_at_light()));
}

#[cfg(metal_backend)]
#[test]
fn refracting_glass_is_lit_through_the_cookie_on_metal() {
    let Some(mut r) = metal() else { return };
    glass_takes_the_cookie("metal", |s| {
        r.render_to_rgba(s, &camera_at_light()).unwrap()
    });
}

fn camera_at_light() -> PerspectiveCamera {
    let mut c = PerspectiveCamera::new(50.0, 1.0, 0.1, 100.0);
    c.position = Vector3::new(0.0, 0.0, 4.0);
    c.look_at(Vector3::ZERO);
    c
}
