//! More than eight point and spot lights: the clustered light list.
//!
//! The oracle is that light adds. A float render target stores linear,
//! untone-mapped light, so one render of a scene with N lights must be the
//! sum of renders of the same scene with eight of them visible at a time —
//! and eight at a time is the path that existed before the list did
//! (`LightClustering::Off`, the frame uniform's arrays). Nothing here
//! compares the clustered path with itself.
//!
//! What the sum may differ by: each render is stored in half floats, eleven
//! significant bits, so each term is off by up to one part in 1,024 if the
//! driver truncates (half that if it rounds). Thirty-two terms and the one
//! render they are compared with stay inside three parts in a thousand of
//! the sum; a missing light is tens of percent.
//!
//! Skipped without a GPU adapter, and on a device with no storage buffer to
//! spare for the list (`Renderer::supports_light_clustering`).

use std::sync::Arc;
use threers::lights::{Light, PointLight, SpotLight};
use threers::prelude::*;
use threers::renderer::readback::{as_f32, texture_bytes};
use threers::renderer::{LightClusterConfig, LightClusterError, LightClustering};
use threers::scene::Medium;
use threers::textures::{Texture, TextureFormat};

const W: u32 = 96;
const H: u32 = 64;

/// A renderer that can cluster, in `Auto` whatever the environment says.
fn renderer(width: u32, height: u32) -> Option<HeadlessRenderer> {
    let Ok(mut hr) = HeadlessRenderer::builder().size(width, height).build() else {
        eprintln!("skipping: no GPU adapter");
        return None;
    };
    if !hr.renderer().supports_light_clustering() {
        eprintln!("skipping: this device has no storage buffer to spare for the light list");
        return None;
    }
    set_mode(&mut hr, LightClustering::Auto);
    Some(hr)
}

fn set_mode(hr: &mut HeadlessRenderer, mode: LightClustering) {
    let r = hr.renderer();
    let config = LightClusterConfig {
        mode,
        ..r.light_cluster_config()
    };
    r.set_light_cluster_config(config)
        .expect("a change of mode is always in range");
}

/// `scene` from `camera` as linear light: RGBA `f32`, row 0 at the top, in a
/// target of its own (new, so what a viewport leaves untouched is zero).
fn linear(hr: &mut HeadlessRenderer, scene: &mut Scene, camera: &dyn Camera) -> Vec<f32> {
    let renderer = hr.renderer();
    let (device, queue) = (renderer.device_arc(), renderer.queue_arc());
    let rt = RenderTarget::new(&device, W, H, wgpu::TextureFormat::Rgba16Float);
    renderer.render_to(scene, camera, &rt);
    as_f32(&texture_bytes(&device, &queue, &rt.color_texture))
}

/// A lit scene and its lights, in traversal order.
struct Field {
    scene: Scene,
    points: Vec<ObjectId>,
    spots: Vec<ObjectId>,
}

impl Field {
    /// Show point and spot lights `range` and hide the rest.
    fn show(&mut self, range: std::ops::Range<usize>) {
        for ids in [&self.points, &self.spots] {
            for (i, &id) in ids.iter().enumerate() {
                self.scene
                    .arena
                    .get_mut(id)
                    .expect("a light of the field")
                    .visible = range.contains(&i);
            }
        }
    }

    fn show_all(&mut self) {
        self.show(0..usize::MAX);
    }
}

/// `cols × rows` point lights two units apart over a floor, each reaching
/// its neighbours and no further, and as many spot lights between them
/// pointing down; among them spheres in each lit material — Standard,
/// Physical with clearcoat and sheen, Lambert, Phong, Toon. Black background,
/// no ambient, emissive or environment light: every photon is a point or
/// spot light's. With `shadows`, the first point light and the first spot
/// light cast them (both among the first eight, so they are one group's).
fn field(cols: usize, rows: usize, shadows: bool) -> Field {
    let mut scene = Scene::new();
    scene.background = Color::BLACK;
    let (cx, cz) = (cols as f32 - 1.0, rows as f32 - 1.0);
    let mut floor = StandardMaterial::new(Color::new(0.8, 0.8, 0.8));
    floor.roughness = 0.6;
    floor.metalness = 0.0;
    let mut ground = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(2.0 * cols as f32 + 6.0, 2.0 * rows as f32 + 6.0),
        Material::Standard(floor),
    ));
    ground.rotate_x(-std::f32::consts::FRAC_PI_2);
    ground.receive_shadow = true;
    scene.add(ground);

    let materials = |k: usize| -> Material {
        match k % 5 {
            0 => Material::Physical(
                PhysicalMaterial::new(Color::new(0.7, 0.2, 0.2))
                    .with_clearcoat(1.0, 0.1)
                    .with_sheen(1.0, Color::new(0.9, 0.8, 0.3), 0.4),
            ),
            1 => Material::Lambert(LambertMaterial::new(Color::new(0.3, 0.7, 0.3))),
            2 => {
                let mut m = PhongMaterial::new(Color::new(0.3, 0.3, 0.8));
                m.shininess = 40.0;
                Material::Phong(m)
            }
            3 => Material::Toon(ToonMaterial::new(Color::new(0.8, 0.6, 0.2))),
            _ => {
                let mut m = StandardMaterial::new(Color::new(0.9, 0.9, 0.9));
                m.metalness = 1.0;
                m.roughness = 0.3;
                Material::Standard(m)
            }
        }
    };
    for k in 0..15 {
        let a = k as f32 * 0.9;
        let r = 1.2 + 0.45 * k as f32;
        let mut o = Object3D::mesh(Mesh::new(SphereGeometry::new(0.5, 24, 12), materials(k)));
        o.position = Vector3::new(a.cos() * r, 0.5, a.sin() * r * 0.6);
        o.cast_shadow = true;
        o.receive_shadow = true;
        scene.add(o);
    }

    let tints = [
        Color::new(1.0, 0.85, 0.7),
        Color::new(0.7, 0.85, 1.0),
        Color::new(0.8, 1.0, 0.8),
    ];
    let mut points = Vec::new();
    let mut spots = Vec::new();
    for i in 0..cols * rows {
        let (x, z) = ((i % cols) as f32 * 2.0 - cx, (i / cols) as f32 * 2.0 - cz);
        let mut l = PointLight::new(tints[i % 3], 1.5);
        l.distance = 2.4 + 0.3 * (i % 4) as f32;
        l.cast_shadow = shadows && i == 0;
        let mut o = Object3D::light(Light::Point(l));
        o.position = Vector3::new(x, 0.7 + 0.2 * ((i * 7) % 3) as f32, z);
        points.push(scene.add(o));
    }
    for i in 0..cols * rows {
        let (x, z) = (
            (i % cols) as f32 * 2.0 - cx + 1.0,
            (i / cols) as f32 * 2.0 - cz + 1.0,
        );
        let mut l = SpotLight::new(tints[(i + 1) % 3], 8.0);
        l.distance = 5.0;
        l.angle = 0.45 + 0.05 * (i % 3) as f32;
        l.penumbra = if i % 4 == 0 { 0.0 } else { 0.3 };
        l.direction =
            Vector3::new(0.2 * (i as f32).sin(), -1.0, 0.2 * (i as f32).cos()).normalize();
        l.cast_shadow = shadows && i == 0;
        let mut o = Object3D::light(Light::Spot(l));
        o.position = Vector3::new(x, 2.5, z);
        spots.push(scene.add(o));
    }
    Field {
        scene,
        points,
        spots,
    }
}

/// The scene eight point and eight spot lights at a time, through the frame
/// uniform's arrays, added up.
fn sum_of_eights(hr: &mut HeadlessRenderer, f: &mut Field, camera: &dyn Camera) -> Vec<f32> {
    set_mode(hr, LightClustering::Off);
    let mut sum = vec![0.0f32; (W * H * 4) as usize];
    let groups = f.points.len().max(f.spots.len()).div_ceil(8);
    for g in 0..groups {
        f.show(8 * g..8 * g + 8);
        let part = linear(hr, &mut f.scene, camera);
        let stats = hr.renderer().light_stats();
        assert!(
            !stats.clustered && stats.left_out == 0,
            "group {g} is eight lights through the frame uniform: {stats:?}"
        );
        for (s, p) in sum.iter_mut().zip(&part) {
            *s += p;
        }
    }
    f.show_all();
    set_mode(hr, LightClustering::Auto);
    sum
}

/// What two pictures of the same light may differ by, per channel: the half
/// floats they were stored in (see the module docs).
fn close(one: f32, sum: f32) -> bool {
    (one - sum).abs() <= 1e-5 + 3e-3 * sum.abs()
}

/// Pixels of `one` that are not the sum `parts`.
fn mismatches(one: &[f32], parts: &[f32]) -> usize {
    one.chunks(4)
        .zip(parts.chunks(4))
        .filter(|(a, b)| (0..3).any(|c| !close(a[c], b[c])))
        .count()
}

fn assert_is_the_sum(one: &[f32], parts: &[f32], what: &str) {
    let lit = parts
        .chunks(4)
        .filter(|p| p[0] + p[1] + p[2] > 0.01)
        .count();
    assert!(
        lit * 4 > parts.len() / 4,
        "{what}: only {lit} pixels are lit, which tests little"
    );
    for (i, (a, b)) in one.chunks(4).zip(parts.chunks(4)).enumerate() {
        for c in 0..3 {
            assert!(
                close(a[c], b[c]),
                "{what}: pixel ({}, {}) channel {c} is {} in one render and {} summed over renders of eight lights",
                i as u32 % W,
                i as u32 / W,
                a[c],
                b[c]
            );
        }
    }
}

fn perspective(fov: f32, from: Vector3, to: Vector3) -> PerspectiveCamera {
    let mut c = PerspectiveCamera::new(fov, W as f32 / H as f32, 0.1, 200.0);
    c.position = from;
    c.look_at(to);
    c
}

fn top_down(half_width: f32) -> OrthographicCamera {
    let half_height = half_width * H as f32 / W as f32;
    let mut c = OrthographicCamera::new(
        -half_width,
        half_width,
        half_height,
        -half_height,
        0.1,
        60.0,
    );
    c.position = Vector3::new(0.0, 20.0, 0.0);
    c.up = Vector3::new(0.0, 0.0, -1.0);
    c.look_at(Vector3::ZERO);
    c
}

/// 256 point lights and 256 spot lights, two of them casting shadows, in one
/// render: the sum of 32 renders of eight and eight. From among the lights
/// (inside their ranges, most of them behind the camera), from far off, and
/// from above without perspective.
#[test]
fn five_hundred_lights_equal_the_sum_of_renders_of_eight() {
    let Some(mut hr) = renderer(W, H) else { return };
    let mut f = field(16, 16, true);
    let cameras: [(&str, Box<dyn Camera>); 3] = [
        (
            "among the lights",
            Box::new(perspective(
                60.0,
                Vector3::new(0.3, 1.4, 0.2),
                Vector3::new(8.0, 0.3, 5.0),
            )),
        ),
        (
            "from far off",
            Box::new(perspective(
                45.0,
                Vector3::new(0.0, 30.0, 42.0),
                Vector3::ZERO,
            )),
        ),
        ("from above", Box::new(top_down(18.0))),
    ];
    for (name, camera) in &cameras {
        let full = linear(&mut hr, &mut f.scene, &**camera);
        let stats = hr.renderer().light_stats();
        assert!(
            stats.clustered,
            "{name}: 512 lights are clustered: {stats:?}"
        );
        assert_eq!(
            (stats.point, stats.spot, stats.left_out),
            (256, 256, 0),
            "{name}"
        );
        assert_eq!(
            (stats.everywhere_point, stats.everywhere_spot),
            (0, 0),
            "{name}: every light has a range"
        );
        assert_eq!(
            (stats.promoted_point, stats.promoted_spot),
            (0, 0),
            "{name}"
        );
        // The grid is doing something: no cell evaluates all of them.
        assert!(
            stats.longest_list < 256,
            "{name}: a cell lists {} lights",
            stats.longest_list
        );
        assert!(stats.cluster_entries > 0, "{name}");

        let parts = sum_of_eights(&mut hr, &mut f, &**camera);
        assert_is_the_sum(&full, &parts, name);

        // And the comparison is one that notices lights going missing: the
        // old cap, all 512 lights visible, is nowhere near the sum.
        set_mode(&mut hr, LightClustering::Off);
        let capped = linear(&mut hr, &mut f.scene, &**camera);
        let stats = hr.renderer().light_stats();
        assert_eq!(
            (stats.point, stats.spot, stats.left_out, stats.clustered),
            (8, 8, 496, false),
            "{name}"
        );
        set_mode(&mut hr, LightClustering::Auto);
        let wrong = mismatches(&capped, &parts);
        assert!(
            wrong > 300,
            "{name}: eight lights of each kind differ from all of them in only {wrong} pixels"
        );
    }
}

/// A four-colour cookie, as `spot_cookie.rs` has it.
fn cookie(seed: u8) -> Arc<Texture> {
    let s = 8u32;
    let quadrants = [[255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, seed]];
    let mut data = Vec::with_capacity((s * s * 4) as usize);
    for y in 0..s {
        for x in 0..s {
            data.extend(quadrants[(y >= s / 2) as usize * 2 + (x >= s / 2) as usize]);
            data.push(255);
        }
    }
    Arc::new(Texture::new(s, s, TextureFormat::Rgba8Unorm, data))
}

/// Eight point and eight spot lights — some with a range and some without, a
/// cookie, shadows — beside a directional and a hemisphere light.
fn eight_of_each() -> Scene {
    let mut f = field(1, 1, false);
    f.show(0..0);
    let mut scene = f.scene;
    for i in 0..8 {
        let a = i as f32 * std::f32::consts::FRAC_PI_4;
        let mut l = PointLight::new(Color::new(1.0, 0.9, 0.8), 3.0);
        l.distance = if i % 2 == 0 { 0.0 } else { 6.0 };
        l.cast_shadow = i == 1;
        let mut o = Object3D::light(Light::Point(l));
        o.position = Vector3::new(a.cos() * 3.0, 1.5, a.sin() * 3.0);
        scene.add(o);

        let from = Vector3::new((a + 0.4).cos() * 4.5, 3.0, (a + 0.4).sin() * 4.5);
        let mut l = SpotLight::new(Color::new(0.8, 0.9, 1.0), 20.0);
        l.distance = if i % 3 == 0 { 0.0 } else { 9.0 };
        l.angle = 0.5;
        l.penumbra = 0.4;
        l.direction = (Vector3::new(0.0, 0.3, 0.0) - from).normalize();
        l.cast_shadow = i == 2;
        l.map = (i == 0).then(|| cookie(255));
        let mut o = Object3D::light(Light::Spot(l));
        o.position = from;
        scene.add(o);
    }
    let mut sun = DirectionalLight::new(Color::WHITE, 0.6)
        .with_direction(Vector3::new(-4.0, -8.0, -3.0).normalize());
    sun.cast_shadow = true;
    let mut o = Object3D::light(Light::Directional(sun));
    o.position = Vector3::new(4.0, 8.0, 3.0);
    scene.add(o);
    scene.add_light(HemisphereLight::new(
        Color::new(0.2, 0.25, 0.4),
        Color::new(0.1, 0.08, 0.05),
        1.0,
    ));
    scene
}

/// At eight lights of each kind `Auto` reads the frame uniform and one more
/// light sends the frame through the list. The two paths must agree there,
/// or a light added at that boundary would make the picture jump: the same
/// sixteen lights through the list (`On`) and through the uniform (`Off`),
/// in linear light and as the 8-bit picture.
#[test]
fn clustered_equals_unclustered_for_eight_lights() {
    let Some(mut hr) = renderer(W, H) else { return };
    let mut scene = eight_of_each();
    let camera = perspective(
        50.0,
        Vector3::new(5.0, 6.0, 9.0),
        Vector3::new(0.0, 0.3, 0.0),
    );

    set_mode(&mut hr, LightClustering::Off);
    let uniform = linear(&mut hr, &mut scene, &camera);
    let uniform_stats = hr.renderer().light_stats();
    let uniform_picture = hr.render_to_rgba(&mut scene, &camera);
    assert!(!uniform_stats.clustered);

    set_mode(&mut hr, LightClustering::On);
    let listed = linear(&mut hr, &mut scene, &camera);
    let stats = hr.renderer().light_stats();
    let listed_picture = hr.render_to_rgba(&mut scene, &camera);
    assert!(stats.clustered, "`On` clusters at any count: {stats:?}");
    assert_eq!((stats.point, stats.spot, stats.left_out), (8, 8, 0));
    // Lights 0, 2, 4, 6 and spots 0, 3, 6 have no range.
    assert_eq!((stats.everywhere_point, stats.everywhere_spot), (4, 3));
    assert_eq!((stats.unshadowed, stats.cookies_dropped), (0, 0));

    // The same lights in another order of summation: rounding, no more.
    let lit = uniform
        .chunks(4)
        .filter(|p| p[0] + p[1] + p[2] > 0.01)
        .count();
    // The floor of a one-light field is eight units square: a quarter of
    // this frame, and every pixel of it is compared.
    assert!(lit > 1000, "only {lit} pixels lit");
    for (i, (a, b)) in listed.chunks(4).zip(uniform.chunks(4)).enumerate() {
        for c in 0..3 {
            assert!(
                (a[c] - b[c]).abs() <= 1e-5 + 2e-3 * b[c].abs(),
                "pixel ({}, {}) channel {c}: {} through the list, {} through the frame uniform",
                i as u32 % W,
                i as u32 / W,
                a[c],
                b[c]
            );
        }
    }
    let worst = listed_picture
        .iter()
        .zip(&uniform_picture)
        .map(|(a, b)| a.abs_diff(*b))
        .max()
        .unwrap_or(0);
    assert!(worst <= 1, "the 8-bit pictures differ by {worst}");

    // `Auto` at exactly eight is the uniform path.
    set_mode(&mut hr, LightClustering::Auto);
    linear(&mut hr, &mut scene, &camera);
    assert!(!hr.renderer().light_stats().clustered);
}

/// `Scene::medium` marches each view ray and gathers light at every step, so
/// each step looks up its own cell: a step is not where the surface is.
/// In-scatter adds as surface light does, so forty lights of each kind
/// through haze are the sum of five renders of eight.
///
/// Behind the field stands a black wall, out of every light's range. It
/// reflects nothing, so what a pixel of it shows is in-scatter alone, from
/// lights the ray passed on its way — none of which reach the wall's own
/// cell.
#[test]
fn the_medium_scatters_every_clustered_light() {
    let Some(mut hr) = renderer(W, H) else { return };
    let mut f = field(8, 5, false);
    let mut wall = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(60.0, 20.0),
        Material::Lambert(LambertMaterial::new(Color::BLACK)),
    ));
    wall.position = Vector3::new(0.0, 10.0, -14.0);
    f.scene.add(wall);
    let camera = perspective(
        55.0,
        Vector3::new(0.5, 2.0, 14.0),
        Vector3::new(0.0, 1.5, 0.0),
    );

    let clear = linear(&mut hr, &mut f.scene, &camera);
    f.scene.medium = Some(Medium {
        density: 0.08,
        albedo: Vector3::new(0.9, 0.9, 0.9),
        anisotropy: 0.4,
        bounds: None,
    });
    let full = linear(&mut hr, &mut f.scene, &camera);
    let stats = hr.renderer().light_stats();
    assert!(
        stats.clustered && stats.point == 40 && stats.spot == 40,
        "{stats:?}"
    );
    let parts = sum_of_eights(&mut hr, &mut f, &camera);
    assert_is_the_sum(&full, &parts, "through haze");

    // The wall is black in clear air and glows through haze: light scattered
    // toward the camera by the lights the ray crossed.
    let glowing = full
        .chunks(4)
        .zip(clear.chunks(4))
        .filter(|(haze, clear)| clear[0] + clear[1] + clear[2] < 1e-5 && haze[1] > 2e-3)
        .count();
    assert!(
        glowing > 300,
        "haze lights {glowing} pixels of the black wall"
    );
}

fn same_picture(a: &[u8], b: &[u8]) -> Result<(), String> {
    let n = a.chunks(4).zip(b.chunks(4)).filter(|(x, y)| x != y).count();
    let max = a
        .iter()
        .zip(b)
        .map(|(x, y)| x.abs_diff(*y))
        .max()
        .unwrap_or(0);
    if n <= 2 && max <= 1 {
        Ok(())
    } else {
        Err(format!("{n} pixels differ, by up to {max}"))
    }
}

/// Refracting glass has a pass and a light loop of its own (`fs_ss_glass`).
/// Glass is not a sum of its lights — it shows what is behind it — so the
/// oracle here is equality: eight lights through the list and through the
/// frame uniform are one picture. Then a twelfth light, which only the list
/// can carry, puts a highlight on the glass that the capped path cannot.
#[test]
fn refracting_glass_takes_clustered_lights() {
    let Some(mut hr) = renderer(W, H) else { return };
    let mut scene = Scene::new();
    scene.background = Color::BLACK;
    let mut glass = PhysicalMaterial::new(Color::WHITE)
        .with_transmission(1.0, 1.5, 0.5)
        .with_transparency(TransparencyMode::Refract);
    // Smooth enough for a light to show as a highlight: clear glass has no
    // diffuse term for it to show in.
    glass.roughness = 0.2;
    scene.add(Object3D::mesh(Mesh::new(
        SphereGeometry::new(1.0, 32, 16),
        Material::Physical(glass),
    )));
    let mut behind = Object3D::mesh(Mesh::new(
        SphereGeometry::new(0.6, 24, 12),
        Material::Lambert(LambertMaterial::new(Color::new(0.2, 0.6, 0.9))),
    ));
    behind.position = Vector3::new(0.4, 0.0, -6.0);
    scene.add(behind);
    let mut lights = Vec::new();
    for i in 0..12 {
        let a = i as f32 * 0.7;
        // Eleven lights in a ring about the glass, the first eight most of
        // the way round it; the twelfth beside the glass, in front of it,
        // with a range that ends short of everything else.
        let (position, distance) = if i == 11 {
            (Vector3::new(1.2, 1.2, 2.2), 3.0)
        } else {
            (
                Vector3::new(a.cos() * 3.0, 1.0 + 0.2 * (i % 3) as f32, a.sin() * 3.0),
                7.0,
            )
        };
        let mut l = PointLight::new(Color::WHITE, 6.0);
        l.distance = distance;
        let mut o = Object3D::light(Light::Point(l));
        o.position = position;
        lights.push(scene.add(o));
    }
    let camera = perspective(40.0, Vector3::new(0.0, 0.3, 5.0), Vector3::ZERO);
    let show = |scene: &mut Scene, n: usize, twelfth: bool| {
        for (i, &id) in lights.iter().enumerate() {
            scene.arena.get_mut(id).expect("a light").visible = i < n || (i == 11 && twelfth);
        }
    };

    // Eight lights, either way.
    show(&mut scene, 8, false);
    set_mode(&mut hr, LightClustering::Off);
    let uniform = hr.render_to_rgba(&mut scene, &camera);
    set_mode(&mut hr, LightClustering::On);
    let listed = hr.render_to_rgba(&mut scene, &camera);
    assert!(hr.renderer().light_stats().clustered);
    if let Err(e) = same_picture(&uniform, &listed) {
        panic!("eight lights on glass through the list and through the frame uniform: {e}");
    }
    assert!(
        uniform.chunks(4).any(|p| p[0] > 40),
        "the glass picture is not black"
    );

    // All twelve: the twelfth shows on the glass where the list is read…
    let brightest_gain = |with: &[u8], without: &[u8]| {
        with.chunks(4)
            .zip(without.chunks(4))
            .map(|(a, b)| a[0].saturating_sub(b[0]))
            .max()
            .unwrap_or(0)
    };
    set_mode(&mut hr, LightClustering::Auto);
    show(&mut scene, 11, true);
    let with = hr.render_to_rgba(&mut scene, &camera);
    assert!(hr.renderer().light_stats().clustered);
    show(&mut scene, 11, false);
    let without = hr.render_to_rgba(&mut scene, &camera);
    let gain = brightest_gain(&with, &without);
    assert!(
        gain > 30,
        "a twelfth light brightens the glass by {gain} of 255 at most"
    );
    // …and not at the cap of eight, where it is not drawn at all.
    set_mode(&mut hr, LightClustering::Off);
    show(&mut scene, 11, true);
    let capped_with = hr.render_to_rgba(&mut scene, &camera);
    assert_eq!(hr.renderer().light_stats().left_out, 4);
    show(&mut scene, 11, false);
    let capped_without = hr.render_to_rgba(&mut scene, &camera);
    assert!(
        same_picture(&capped_with, &capped_without).is_ok(),
        "the twelfth light is past the cap of eight"
    );
}

/// A frozen scene draws from a recording with only the camera new — and the
/// grid belongs to a camera. Camera A looks down +x; camera B stands in the
/// same place looking down -x, at floor and spheres lit by lights that are
/// all behind A's eye plane, where A's grid lists nothing. Replayed from B
/// the picture is B's own — what the same renderer draws from B with nothing
/// recorded — only if the replay binned the lights again.
#[test]
fn a_frozen_scene_rebuilds_its_clusters_for_each_camera() {
    let Some(mut hr) = renderer(W, H) else { return };
    let mut f = field(8, 5, false);
    let eye = Vector3::new(0.0, 1.6, 0.0);
    let a = perspective(60.0, eye, Vector3::new(6.0, 0.2, 0.5));
    let b = perspective(60.0, eye, Vector3::new(-6.0, 0.2, -0.5));

    hr.set_frozen(true);
    hr.render_to_rgba(&mut f.scene, &a);
    assert!(hr.renderer().light_stats().clustered);
    let replayed = hr.render_to_rgba(&mut f.scene, &b);
    assert_eq!(
        hr.renderer().frames_replayed(),
        1,
        "the second frame came from the recording"
    );
    assert!(hr.renderer().light_stats().clustered);
    hr.set_frozen(false);
    let expected = hr.render_to_rgba(&mut f.scene, &b);
    assert_eq!(hr.renderer().frames_replayed(), 1, "and the third did not");
    assert!(
        expected.chunks(4).filter(|p| p[0] > 30).count() > 500,
        "camera B sees lit floor"
    );
    if let Err(e) = same_picture(&expected, &replayed) {
        panic!("camera B from camera A's recording: {e}");
    }

    // The accumulation replay: the same camera with the projection nudged a
    // fraction of a pixel per sample.
    let mut pictures = Vec::new();
    for replay in [false, true] {
        hr.set_accumulation_replay(replay);
        hr.render_accumulated(&mut f.scene, &a, 4);
        assert_eq!(hr.accumulation_replayed(), replay);
        assert!(hr.renderer().light_stats().clustered);
        pictures.push(hr.read_rgba_resolved());
    }
    if let Err(e) = same_picture(&pictures[0], &pictures[1]) {
        panic!("accumulated from the recording and drawn sample by sample: {e}");
    }
}

/// sRGB bytes to linear light and back, for the cube face's 8-bit target.
fn decode(v: u8) -> f32 {
    let c = v as f32 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn encode(l: f32) -> f32 {
    let l = l.clamp(0.0, 1.0);
    255.0
        * if l <= 0.003_130_8 {
            l * 12.92
        } else {
            1.055 * l.powf(1.0 / 2.4) - 0.055
        }
}

/// One face of `cube`, tightly packed.
fn read_face(
    hr: &mut HeadlessRenderer,
    cube: &threers::renderer::CubeRenderTarget,
    side: u32,
) -> Vec<u8> {
    let (device, queue) = (hr.renderer().device_arc(), hr.renderer().queue_arc());
    let padded = (side * 4).div_ceil(256) * 256;
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: (padded * side) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        cube.color_texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(side),
            },
        },
        wgpu::Extent3d {
            width: side,
            height: side,
            depth_or_array_layers: 1,
        },
    );
    queue.submit([encoder.finish()]);
    buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    let data = buffer
        .slice(..)
        .get_mapped_range()
        .expect("mapped")
        .to_vec();
    (0..side)
        .flat_map(|y| data[(y * padded) as usize..(y * padded + side * 4) as usize].to_vec())
        .collect()
}

/// A viewport and a cube face are renders of their own, each with its own
/// camera and so its own grid. Each is drawn straight after a render from a
/// camera facing the other way — whose grid lists none of the lights this
/// one sees — and must still be the sum of its renders of eight.
#[test]
fn a_viewport_and_a_cube_face_cluster_for_their_own_camera() {
    let Some(mut hr) = renderer(W, H) else { return };
    // Single-sampled, so a pixel of the cube face is one fragment's light
    // and the sum over renders is taken of the same fragments.
    hr.set_msaa(1);
    let mut f = field(8, 5, false);
    let eye = Vector3::new(0.0, 1.6, 0.0);
    let other = perspective(60.0, eye, Vector3::new(6.0, 0.2, 0.5));
    let camera = perspective(60.0, eye, Vector3::new(-6.0, 0.2, -0.5));

    // In a viewport: 64 × 40 pixels of the 96 × 64 target.
    linear(&mut hr, &mut f.scene, &other);
    hr.renderer().set_viewport(16.0, 12.0, 64.0, 40.0);
    let full = linear(&mut hr, &mut f.scene, &camera);
    let stats = hr.renderer().light_stats();
    assert!(stats.clustered, "{stats:?}");
    // Fitted to this camera: a grid that listed everything everywhere would
    // have every list eighty long. (A grid left over from the other camera
    // is caught by the sum below, not here.)
    assert!(stats.longest_list < 80, "{stats:?}");
    assert_eq!(
        (stats.promoted_point, stats.promoted_spot),
        (0, 0),
        "{stats:?}"
    );
    let parts = sum_of_eights(&mut hr, &mut f, &camera);
    let drawn = parts
        .chunks(4)
        .filter(|p| p[0] + p[1] + p[2] > 0.01)
        .count();
    assert!(
        drawn > 600 && drawn <= 64 * 40,
        "{drawn} pixels drawn in a 64 × 40 viewport"
    );
    for (i, (a, b)) in full.chunks(4).zip(parts.chunks(4)).enumerate() {
        assert!(
            (0..3).all(|c| close(a[c], b[c])),
            "viewport pixel {i}: {a:?} in one render, {b:?} summed"
        );
    }
    hr.renderer().set_viewport(0.0, 0.0, W as f32, H as f32);

    // On a cube face: 8-bit sRGB, so the sum is taken in linear light and
    // encoded again. Each of the five terms and the one render is within
    // half a step of its own value, and the encoding is steepest at the
    // dark end, so half a step of a term is at most half a step of the sum:
    // three steps in all.
    let side = 64u32;
    let (device, format) = (hr.renderer().device_arc(), hr.renderer().color_format());
    let cube = RenderTarget::new_cube(&device, side, format);
    let mut square = perspective(90.0, eye, Vector3::new(-6.0, 0.2, -0.5));
    square.aspect = 1.0;
    linear(&mut hr, &mut f.scene, &other);
    hr.renderer()
        .render_to_cube_face(&mut f.scene, &square, &cube, 0);
    let stats = hr.renderer().light_stats();
    assert!(stats.clustered && stats.longest_list < 80, "{stats:?}");
    let face = read_face(&mut hr, &cube, side);

    set_mode(&mut hr, LightClustering::Off);
    let mut sum = vec![0.0f32; face.len()];
    for g in 0..5 {
        f.show(8 * g..8 * g + 8);
        hr.renderer()
            .render_to_cube_face(&mut f.scene, &square, &cube, 0);
        for (s, v) in sum.iter_mut().zip(read_face(&mut hr, &cube, side)) {
            *s += decode(v);
        }
    }
    f.show_all();
    set_mode(&mut hr, LightClustering::Auto);
    let lit = face.chunks(4).filter(|p| p[0] > 30).count();
    assert!(lit > 500, "the face shows {lit} lit pixels");
    for (i, (got, want)) in face.chunks(4).zip(sum.chunks(4)).enumerate() {
        for c in 0..3 {
            assert!(
                (got[c] as f32 - encode(want[c])).abs() <= 3.05,
                "cube face pixel {i} channel {c}: {} in one render, {} summed over renders of eight",
                got[c],
                encode(want[c])
            );
        }
    }
}

/// `set_max_lights` is the limit: with sixteen of each allowed, a scene of
/// forty of each draws its first sixteen, says twenty-four of each were left
/// out, and is the picture of those sixteen alone.
#[test]
fn the_limit_is_what_was_set() {
    let Some(mut hr) = renderer(W, H) else { return };
    let mut f = field(8, 5, false);
    let camera = perspective(
        55.0,
        Vector3::new(0.5, 9.0, 12.0),
        Vector3::new(0.0, 0.0, 0.0),
    );
    let defaults = hr.renderer().light_cluster_config();
    assert_eq!(
        (
            defaults.max_point_lights,
            defaults.max_spot_lights,
            defaults.max_unbounded_lights
        ),
        (256, 256, 8)
    );

    // Out of range: refused, with what was asked and what is allowed, and
    // nothing changed.
    assert_eq!(
        hr.renderer().set_max_lights(4, 16),
        Err(LightClusterError::LimitOutOfRange {
            asked: 4,
            min: 8,
            max: 16_384
        })
    );
    assert_eq!(
        hr.renderer().set_max_lights(16, 20_000),
        Err(LightClusterError::LimitOutOfRange {
            asked: 20_000,
            min: 8,
            max: 16_384
        })
    );
    let grid = LightClusterConfig {
        grid: [16, 0, 24],
        ..defaults
    };
    assert_eq!(
        hr.renderer().set_light_cluster_config(grid),
        Err(LightClusterError::GridOutOfRange { grid: [16, 0, 24] })
    );
    assert_eq!(hr.renderer().light_cluster_config(), defaults);

    hr.renderer()
        .set_max_lights(16, 16)
        .expect("sixteen of each is in range");
    let limited = linear(&mut hr, &mut f.scene, &camera);
    let stats = hr.renderer().light_stats();
    assert_eq!((stats.point, stats.spot, stats.left_out), (16, 16, 48));
    assert!(stats.clustered);

    hr.renderer()
        .set_max_lights(2048, 2048)
        .expect("and so is two thousand");
    f.show(0..16);
    let sixteen = linear(&mut hr, &mut f.scene, &camera);
    assert_eq!(hr.renderer().light_stats().left_out, 0);
    for (i, (a, b)) in limited.chunks(4).zip(sixteen.chunks(4)).enumerate() {
        assert!(
            (0..3).all(|c| (a[c] - b[c]).abs() <= 1e-6 + 1e-4 * b[c].abs()),
            "pixel {i}: {a:?} limited to sixteen, {b:?} with sixteen"
        );
    }
    f.show_all();
    let all = linear(&mut hr, &mut f.scene, &camera);
    assert!(
        mismatches(&limited, &all) > 300,
        "sixteen lights of each kind are not all forty"
    );
}

/// `many_lights.rs` with twelve: a row of point lights over a dark floor,
/// each lighting its own patch. All twelve patches are lit; at the old cap
/// the ninth to twelfth stay dark.
#[test]
fn twelve_point_lights_all_light_the_floor() {
    let (w, h) = (480u32, 64u32);
    let Some(mut hr) = renderer(w, h) else { return };
    let mut scene = Scene::new();
    scene.background = Color::BLACK;
    let mut floor = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(26.0, 4.0),
        Material::Standard(StandardMaterial::new(Color::WHITE)),
    ));
    floor.rotate_x(-std::f32::consts::FRAC_PI_2);
    scene.add(floor);
    let xs: Vec<f32> = (0..12).map(|i| -11.0 + i as f32 * 2.0).collect();
    for &x in &xs {
        let mut l = PointLight::new(Color::WHITE, 4.0);
        l.distance = 1.6;
        let mut o = Object3D::light(Light::Point(l));
        o.position = Vector3::new(x, 0.5, 0.0);
        scene.add(o);
    }
    let half_height = 13.0 * h as f32 / w as f32;
    let mut camera = OrthographicCamera::new(-13.0, 13.0, half_height, -half_height, 0.1, 20.0);
    camera.position = Vector3::new(0.0, 5.0, 0.0);
    camera.up = Vector3::new(0.0, 0.0, -1.0);
    camera.look_at(Vector3::ZERO);
    let patch = |img: &[u8], x: f32| {
        let px = ((x + 13.0) / 26.0 * w as f32) as u32;
        let o = (((h / 2) * w + px) * 4) as usize;
        img[o] as u32 + img[o + 1] as u32 + img[o + 2] as u32
    };

    let img = hr.render_to_rgba(&mut scene, &camera);
    assert!(hr.renderer().light_stats().clustered);
    for (i, &x) in xs.iter().enumerate() {
        let (under, between) = (patch(&img, x), patch(&img, x + 1.0));
        assert!(
            under > 60 && under > between + 30,
            "light {i}: its patch {under} against the dark between {between}"
        );
    }

    set_mode(&mut hr, LightClustering::Off);
    let img = hr.render_to_rgba(&mut scene, &camera);
    assert_eq!(hr.renderer().light_stats().left_out, 4);
    for (i, &x) in xs.iter().enumerate() {
        let under = patch(&img, x);
        assert_eq!(
            under > 60,
            i < 8,
            "light {i} at the cap of eight: its patch is {under}"
        );
    }
}

/// Shadow records are sixteen, and the lights a frame had before the list —
/// the first eight of each kind — keep theirs. Twenty casting point lights
/// and then a casting sun: the sun's shadow is still there (it would not be
/// if the points took records in traversal order), the first eight points
/// have theirs, seven more go to the points after them, and the last five
/// are reported as unshadowed.
#[test]
fn lights_past_the_eighth_take_only_the_shadow_records_left_over() {
    let Some(mut hr) = renderer(W, H) else { return };
    let mut scene = Scene::new();
    scene.background = Color::BLACK;
    let mut ground = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(30.0, 30.0),
        Material::Standard(StandardMaterial::new(Color::WHITE)),
    ));
    ground.rotate_x(-std::f32::consts::FRAC_PI_2);
    ground.receive_shadow = true;
    scene.add(ground);
    let mut post = Object3D::mesh(Mesh::new(
        BoxGeometry::new(1.0, 1.0, 1.0),
        Material::Standard(StandardMaterial::new(Color::WHITE)),
    ));
    post.position = Vector3::new(0.0, 0.5, 0.0);
    post.cast_shadow = true;
    scene.add(post);
    // A ring of small casting lights that do not reach the middle.
    for i in 0..20 {
        let a = i as f32 * std::f32::consts::TAU / 20.0;
        let mut l = PointLight::new(Color::WHITE, 1.0);
        l.distance = 2.0;
        l.cast_shadow = true;
        let mut o = Object3D::light(Light::Point(l));
        o.position = Vector3::new(a.cos() * 7.0, 0.8, a.sin() * 7.0);
        scene.add(o);
    }
    // The sun last, from +x and two up for one across: the post's top edge
    // at x = -0.5, one unit up, shades the floor from x = -0.5 to x = -1.
    let mut sun = DirectionalLight::new(Color::WHITE, 2.0)
        .with_direction(Vector3::new(-1.0, -2.0, 0.0).normalize());
    sun.cast_shadow = true;
    let mut o = Object3D::light(Light::Directional(sun));
    o.position = Vector3::new(5.0, 10.0, 0.0);
    let sun = scene.add(o);

    let camera = top_down(9.0);
    // The floor at world (x, 0, 0): x across the picture.
    let at = |img: &[f32], x: f32| {
        img[(((H / 2) * W + ((x + 9.0) / 18.0 * W as f32) as u32) * 4) as usize]
    };
    let shadowed = linear(&mut hr, &mut scene, &camera);
    let stats = hr.renderer().light_stats();
    assert!(stats.clustered && stats.point == 20, "{stats:?}");
    assert_eq!(stats.unshadowed, 5, "21 casting lights, 16 records");
    if let ObjectKind::Light(Light::Directional(l)) =
        &mut scene.arena.get_mut(sun).expect("the sun").kind
    {
        l.cast_shadow = false;
    }
    let unshadowed = linear(&mut hr, &mut scene, &camera);
    assert_eq!(hr.renderer().light_stats().unshadowed, 4);
    let (in_shadow, lit) = (at(&shadowed, -0.8), at(&unshadowed, -0.8));
    assert!(
        lit > 0.2 && in_shadow < 0.25 * lit,
        "in the post's shadow: {in_shadow} with the sun casting, {lit} without"
    );
    let (open, open_lit) = (at(&shadowed, -3.0), at(&unshadowed, -3.0));
    assert!(
        close(open, open_lit) && open > 0.2,
        "in the open: {open} and {open_lit}"
    );
}

/// A cookie is a layer of one texture array, so only the first eight spot
/// lights may carry one. Three hundred spot lights with three hundred
/// different cookies draw — no array of three hundred layers is asked for —
/// and 292 cookies are reported unused: the picture is the one with cookies
/// on the first eight only, and not the one with none.
#[test]
fn cookies_stay_with_the_first_eight_spot_lights() {
    let Some(mut hr) = renderer(W, H) else { return };
    hr.renderer().set_max_lights(256, 512).expect("in range");
    // The scene with a cookie on each of its first `cookies` spot lights.
    // A field of seven by five for its floor, twenty by sixteen: all three
    // hundred lights stand over it.
    let scene = |cookies: usize| {
        let mut f = field(7, 5, false);
        f.show(0..0);
        for i in 0..300usize {
            let mut l = SpotLight::new(Color::WHITE, 8.0);
            l.distance = 4.0;
            l.angle = 0.5;
            l.map = (i < cookies).then(|| cookie((i % 251) as u8));
            let mut o = Object3D::light(Light::Spot(l));
            o.position = Vector3::new((i % 20) as f32 - 9.5, 2.5, (i / 20) as f32 - 7.0);
            f.scene.add(o);
        }
        f.scene
    };
    let camera = top_down(12.0);
    let all = linear(&mut hr, &mut scene(300), &camera);
    let stats = hr.renderer().light_stats();
    assert_eq!(
        (stats.spot, stats.left_out, stats.cookies_dropped),
        (300, 0, 292)
    );
    assert!(stats.clustered);
    assert!(
        all.chunks(4).filter(|p| p[0] + p[1] + p[2] > 0.05).count() > 1000,
        "the floor is lit"
    );

    let eight = linear(&mut hr, &mut scene(8), &camera);
    assert_eq!(hr.renderer().light_stats().cookies_dropped, 0);
    assert_eq!(
        mismatches(&all, &eight),
        0,
        "cookies past the eighth light change nothing"
    );
    let none = linear(&mut hr, &mut scene(0), &camera);
    let tinted = mismatches(&all, &none);
    assert!(
        tinted > 40,
        "the first eight cookies tint only {tinted} pixels"
    );
}
