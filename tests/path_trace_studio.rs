//! The path tracer's studio controls, on the CPU backend and the GPU one:
//! area lights that reflections see, per-object ray visibility, holdouts,
//! shadow catchers, light linking and an area light's spread.
//!
//! Each scene is small and lit by one source, so the right answer is a
//! matter of which pixels are lit at all; the tolerances are wide enough for
//! the noise of a few dozen samples and narrow enough that the wrong
//! behaviour cannot pass.

use std::f32::consts::{FRAC_PI_2, PI};

use threers::core::{LightLinking, PathTraceOptions, RayVisibility};
use threers::math::Quaternion;
use threers::prelude::*;
use threers::raytrace::{BackgroundMode, RaytraceRenderer, RaytraceSettings};

const N: u32 = 32;

fn settings(background: BackgroundMode) -> RaytraceSettings {
    RaytraceSettings {
        samples_per_pixel: 64,
        max_bounces: 4,
        background,
        clamp_indirect: 0.0,
        adaptive_threshold: 0.0,
        denoise: false,
        ..Default::default()
    }
}

/// Direct light only: what a shadow takes is then all of it, with no light
/// bounced in from the floor around.
fn direct(background: BackgroundMode) -> RaytraceSettings {
    RaytraceSettings {
        max_bounces: 1,
        ..settings(background)
    }
}

/// The linear RGBA of every pixel.
fn render(
    r: &mut RaytraceRenderer,
    scene: &mut Scene,
    camera: &PerspectiveCamera,
    s: RaytraceSettings,
) -> Vec<[f32; 4]> {
    r.set_settings(s);
    r.render_to_rgba(scene, camera);
    r.film()
        .resolve_hdr()
        .chunks(4)
        .map(|p| [p[0], p[1], p[2], p[3]])
        .collect()
}

/// Mean luminance and alpha over a square of pixels around (x, y).
fn probe(px: &[[f32; 4]], x: u32, y: u32) -> (f32, f32) {
    let (mut l, mut a, mut n) = (0.0, 0.0, 0.0);
    for yy in y.saturating_sub(1)..=(y + 1).min(N - 1) {
        for xx in x.saturating_sub(1)..=(x + 1).min(N - 1) {
            let p = px[(yy * N + xx) as usize];
            l += 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2];
            a += p[3];
            n += 1.0;
        }
    }
    (l / n, a / n)
}

/// Both backends, the GPU one when there is a device.
fn backends() -> Vec<(&'static str, RaytraceRenderer)> {
    let mut out = vec![("cpu", RaytraceRenderer::new(N, N))];
    match threers::raytrace::gpu::GpuBackend::headless() {
        Ok(b) => out.push(("gpu", RaytraceRenderer::with_backend(N, N, Box::new(b)))),
        Err(e) => eprintln!("skipping the GPU backend: {e:?}"),
    }
    out
}

fn camera_at(position: Vector3, target: Vector3, fov: f32) -> PerspectiveCamera {
    let mut c = PerspectiveCamera::new(fov, 1.0, 0.1, 100.0);
    c.position = position;
    c.look_at(target);
    c
}

fn white() -> Material {
    Material::Standard(StandardMaterial::new(Color::WHITE).with_roughness(1.0))
}

/// A floor: a plane laid in xz, facing +y.
fn floor(size: f32) -> Object3D {
    let mut f = Object3D::mesh(Mesh::new(PlaneGeometry::new(size, size), white()));
    f.quaternion = Quaternion::from_axis_angle(Vector3::new(1.0, 0.0, 0.0), -FRAC_PI_2);
    f
}

/// An area light at `position`, emitting towards `target`.
fn area_light(light: RectAreaLight, position: Vector3, target: Vector3) -> Object3D {
    let mut o = Object3D::light(light);
    o.position = position;
    o.look_at(target);
    o
}

#[test]
fn an_area_light_shows_in_a_mirror() {
    // A mirror facing the camera; behind the camera a panel emitting towards
    // the mirror. The camera cannot see the panel directly, only its
    // reflection — which a light that is not geometry never has.
    for (name, mut r) in backends() {
        let mut scene = Scene::new();
        scene.background = Color::BLACK;
        let mirror = Material::Standard(
            StandardMaterial::new(Color::WHITE)
                .with_metalness(1.0)
                .with_roughness(0.0),
        );
        scene.add(Object3D::mesh(Mesh::new(
            PlaneGeometry::new(6.0, 6.0),
            mirror,
        )));
        scene.add(area_light(
            RectAreaLight::new(Color::WHITE, 4.0, 8.0, 8.0),
            Vector3::new(0.0, 0.0, 6.0),
            Vector3::ZERO,
        ));
        let cam = camera_at(Vector3::new(0.0, 0.0, 3.0), Vector3::ZERO, 30.0);
        let px = render(&mut r, &mut scene, &cam, settings(BackgroundMode::Color));
        let (l, _) = probe(&px, N / 2, N / 2);
        eprintln!("{name}: the mirror shows {l:.3}");
        assert!(
            (l - 4.0).abs() < 0.4,
            "{name}: the mirror should show the panel at its radiance, 4 ({l:.3})"
        );
    }
}

#[test]
fn an_area_light_is_seen_from_the_front_and_is_not_there_from_behind() {
    for (name, mut r) in backends() {
        let cam = camera_at(Vector3::new(0.0, 0.0, 5.0), Vector3::ZERO, 20.0);
        // Facing the camera: the camera sees its face.
        let mut scene = Scene::new();
        scene.background = Color::BLACK;
        scene.add(area_light(
            RectAreaLight::new(Color::WHITE, 2.0, 2.0, 2.0),
            Vector3::ZERO,
            Vector3::new(0.0, 0.0, 5.0),
        ));
        let (front, _) = probe(
            &render(&mut r, &mut scene, &cam, settings(BackgroundMode::Color)),
            N / 2,
            N / 2,
        );

        // Hidden from the camera: gone, though it still lights a wall behind
        // the camera's view of it — here, nothing, so black.
        let mut scene = Scene::new();
        scene.background = Color::BLACK;
        let id = scene.add(area_light(
            RectAreaLight::new(Color::WHITE, 2.0, 2.0, 2.0),
            Vector3::ZERO,
            Vector3::new(0.0, 0.0, 5.0),
        ));
        scene.arena.get_mut(id).unwrap().path_trace =
            Some(Box::new(PathTraceOptions::hidden_from_camera()));
        let (hidden, _) = probe(
            &render(&mut r, &mut scene, &cam, settings(BackgroundMode::Color)),
            N / 2,
            N / 2,
        );

        // Facing away, in front of a wall it lights: the camera sees through
        // its back to the wall, unshadowed by the panel.
        let mut scene = Scene::new();
        scene.background = Color::BLACK;
        let mut wall = Object3D::mesh(Mesh::new(PlaneGeometry::new(20.0, 20.0), white()));
        wall.position = Vector3::new(0.0, 0.0, -1.0);
        scene.add(wall);
        scene.add(area_light(
            RectAreaLight::new(Color::WHITE, 2.0, 2.0, 2.0),
            Vector3::ZERO,
            Vector3::new(0.0, 0.0, -5.0),
        ));
        let (behind, _) = probe(
            &render(&mut r, &mut scene, &cam, settings(BackgroundMode::Color)),
            N / 2,
            N / 2,
        );

        eprintln!("{name}: front {front:.3}, hidden {hidden:.3}, wall behind it {behind:.3}");
        assert!(
            (front - 2.0).abs() < 0.1,
            "{name}: its face should show its radiance ({front:.3})"
        );
        assert!(
            hidden < 1e-3,
            "{name}: hidden from the camera ({hidden:.3})"
        );
        // A white wall a unit behind a 2×2 panel of radiance 2 is lit to
        // about 1; the panel's own face would read 2, and a shadow 0.
        assert!(
            behind > 0.5 && behind < 1.5,
            "{name}: the lit wall through its back ({behind:.3})"
        );
    }
}

/// A camera looking straight down at a floor lit from overhead, with a box
/// between the two; the centre pixel is under the box.
fn shadowed_floor(options: Option<PathTraceOptions>) -> Scene {
    let mut scene = Scene::new();
    scene.background = Color::BLACK;
    scene.add(floor(20.0));
    let mut sun = Object3D::light(DirectionalLight::new(Color::WHITE, 2.0));
    sun.position = Vector3::new(0.0, 10.0, 0.0);
    scene.add(sun);
    let mut block = Object3D::mesh(Mesh::new(BoxGeometry::new(1.0, 0.2, 1.0), white()));
    block.position = Vector3::new(0.0, 1.0, 0.0);
    block.name = "block".into();
    block.path_trace = options.map(Box::new);
    scene.add(block);
    scene
}

fn top_down() -> PerspectiveCamera {
    let mut c = PerspectiveCamera::new(30.0, 1.0, 0.1, 100.0);
    c.position = Vector3::new(0.0, 6.0, 0.0);
    c.up = Vector3::new(0.0, 0.0, -1.0);
    c.look_at(Vector3::ZERO);
    c
}

#[test]
fn ray_visibility_hides_from_the_camera_and_from_shadow_rays() {
    for (name, mut r) in backends() {
        let cam = top_down();
        let s = || direct(BackgroundMode::Color);
        let (ordinary, _) = probe(
            &render(&mut r, &mut shadowed_floor(None), &cam, s()),
            N / 2,
            N / 2,
        );
        let hidden = PathTraceOptions {
            visibility: RayVisibility::HIDDEN_FROM_CAMERA,
            ..Default::default()
        };
        let (shadow_only, _) = probe(
            &render(&mut r, &mut shadowed_floor(Some(hidden)), &cam, s()),
            N / 2,
            N / 2,
        );
        let gone = PathTraceOptions {
            visibility: RayVisibility {
                camera: false,
                shadow: false,
                ..RayVisibility::ALL
            },
            ..Default::default()
        };
        let (no_shadow, _) = probe(
            &render(&mut r, &mut shadowed_floor(Some(gone)), &cam, s()),
            N / 2,
            N / 2,
        );
        let (edge, _) = probe(&render(&mut r, &mut shadowed_floor(None), &cam, s()), 2, 2);
        eprintln!("{name}: box seen {ordinary:.3}, its shadow alone {shadow_only:.3}, neither {no_shadow:.3}, open floor {edge:.3}");
        // The box's top is lit like the floor; its shadow, seen through a
        // hidden box, is dark; with no shadow either, the floor is lit.
        assert!(ordinary > 0.3, "{name}: the box's lit top ({ordinary:.3})");
        assert!(
            shadow_only < 0.02 * edge,
            "{name}: the hidden box's shadow ({shadow_only:.3} against {edge:.3})"
        );
        assert!(
            (no_shadow - edge).abs() < 0.05 * edge,
            "{name}: no shadow ({no_shadow:.3} against {edge:.3})"
        );
    }
}

#[test]
fn a_holdout_cuts_the_frame_out() {
    for (name, mut r) in backends() {
        let cam = top_down();
        let mut scene = shadowed_floor(Some(PathTraceOptions::holdout()));
        let px = render(&mut r, &mut scene, &cam, settings(BackgroundMode::Color));
        let (centre, centre_alpha) = probe(&px, N / 2, N / 2);
        let (_, edge_alpha) = probe(&px, 2, 2);
        eprintln!("{name}: holdout {centre:.3} at alpha {centre_alpha:.3}; floor at alpha {edge_alpha:.3}");
        assert!(
            centre < 1e-4 && centre_alpha < 1e-4,
            "{name}: cut out ({centre:.3}, {centre_alpha:.3})"
        );
        assert!(
            edge_alpha > 0.999,
            "{name}: the floor stays ({edge_alpha:.3})"
        );
    }
}

/// A shadow-catcher floor under a box, lit from overhead.
fn caught(background: Color) -> Scene {
    let mut scene = shadowed_floor(None);
    scene.background = background;
    let floor_id = scene.arena.get(scene.root).unwrap().children[0];
    scene.arena.get_mut(floor_id).unwrap().path_trace =
        Some(Box::new(PathTraceOptions::shadow_catcher()));
    // Hide the box from the camera, so the centre pixel shows its shadow.
    let block = scene.arena.get(scene.root).unwrap().children[2];
    scene.arena.get_mut(block).unwrap().path_trace =
        Some(Box::new(PathTraceOptions::hidden_from_camera()));
    scene
}

#[test]
fn a_shadow_catcher_keeps_only_the_shadow() {
    for (name, mut r) in backends() {
        let cam = top_down();
        // Transparent: the shadow is black with alpha, the open floor clear.
        let px = render(
            &mut r,
            &mut caught(Color::BLACK),
            &cam,
            settings(BackgroundMode::Transparent),
        );
        let (shadow, shadow_alpha) = probe(&px, N / 2, N / 2);
        let (open, open_alpha) = probe(&px, 2, 2);
        // Over a grey backdrop: the backdrop, darkened in the shadow only.
        let grey = Color::new(0.5, 0.5, 0.5);
        let px = render(
            &mut r,
            &mut caught(grey),
            &cam,
            settings(BackgroundMode::Color),
        );
        let (on_grey, _) = probe(&px, N / 2, N / 2);
        let (grey_open, _) = probe(&px, 2, 2);
        eprintln!(
            "{name}: transparent shadow {shadow:.3} at alpha {shadow_alpha:.3}, open {open:.3} at {open_alpha:.3}; on grey {on_grey:.3}, open {grey_open:.3}"
        );
        assert!(
            shadow < 1e-3 && shadow_alpha > 0.9,
            "{name}: a black shadow ({shadow:.3}, {shadow_alpha:.3})"
        );
        assert!(
            open < 1e-3 && open_alpha < 0.02,
            "{name}: clear where nothing shadows ({open:.3}, {open_alpha:.3})"
        );
        assert!(
            on_grey < 0.05,
            "{name}: the backdrop in the shadow ({on_grey:.3})"
        );
        assert!(
            (grey_open - 0.5).abs() < 0.03,
            "{name}: the backdrop untouched ({grey_open:.3})"
        );
    }
}

#[test]
fn light_linking_picks_what_a_light_lights_and_what_shadows_it() {
    for (name, mut r) in backends() {
        let cam = camera_at(Vector3::new(0.0, 0.0, 8.0), Vector3::ZERO, 30.0);
        let build = |link: Option<LightLinking>| {
            let mut scene = Scene::new();
            scene.background = Color::BLACK;
            for (n, x) in [("left", -1.2), ("right", 1.2)] {
                let mut s = Object3D::mesh(Mesh::new(SphereGeometry::new(1.0, 32, 16), white()));
                s.position = Vector3::new(x, 0.0, 0.0);
                s.name = n.into();
                scene.add(s);
            }
            // A card between the light and the right sphere.
            let mut card = Object3D::mesh(Mesh::new(PlaneGeometry::new(2.4, 3.0), white()));
            card.position = Vector3::new(1.2, 0.0, 3.0);
            card.name = "card".into();
            card.path_trace = Some(Box::new(PathTraceOptions::hidden_from_camera()));
            scene.add(card);
            let mut light = Object3D::light(PointLight::new(Color::WHITE, 60.0));
            light.position = Vector3::new(0.0, 0.0, 6.0);
            if let Some(l) = link {
                light.path_trace_mut().light_linking = Some(l);
            }
            scene.add(light);
            scene
        };
        let s = || direct(BackgroundMode::Color);
        let (lx, rx, y) = (N / 2 - 6, N / 2 + 6, N / 2);
        let px = render(&mut r, &mut build(None), &cam, s());
        let (left, right) = (probe(&px, lx, y).0, probe(&px, rx, y).0);
        let px = render(
            &mut r,
            &mut build(Some(LightLinking::receivers(["left"]))),
            &cam,
            s(),
        );
        let (left_only, right_unlit) = (probe(&px, lx, y).0, probe(&px, rx, y).0);
        let px = render(
            &mut r,
            &mut build(Some(LightLinking::default().with_blockers(["left"]))),
            &cam,
            s(),
        );
        let right_unblocked = probe(&px, rx, y).0;
        eprintln!(
            "{name}: left {left:.3} right {right:.3}; receivers [left]: {left_only:.3} {right_unlit:.3}; blockers [left]: right {right_unblocked:.3}"
        );
        assert!(left > 0.2, "{name}: the left sphere is lit ({left:.3})");
        assert!(
            right < 0.1 * left,
            "{name}: the card shadows the right sphere ({right:.3})"
        );
        assert!(
            (left_only - left).abs() < 0.1 * left,
            "{name}: still lights the left ({left_only:.3})"
        );
        assert!(
            right_unlit < 1e-4,
            "{name}: does not light the right ({right_unlit:.3})"
        );
        assert!(
            right_unblocked > 0.5 * left,
            "{name}: the card no longer shadows ({right_unblocked:.3})"
        );
    }
}

#[test]
fn a_light_feeds_only_the_lobes_it_is_visible_to() {
    for (name, mut r) in backends() {
        let cam = top_down();
        let build = |visibility: RayVisibility| {
            let mut scene = Scene::new();
            scene.background = Color::BLACK;
            scene.add(floor(20.0));
            let mut sun = Object3D::light(DirectionalLight::new(Color::WHITE, 2.0));
            sun.position = Vector3::new(0.0, 10.0, 0.0);
            sun.path_trace_mut().visibility = visibility;
            scene.add(sun);
            scene
        };
        let (lit, _) = probe(
            &render(
                &mut r,
                &mut build(RayVisibility::ALL),
                &cam,
                settings(BackgroundMode::Color),
            ),
            N / 2,
            N / 2,
        );
        let glossy_only = RayVisibility {
            diffuse: false,
            ..RayVisibility::ALL
        };
        let (dark, _) = probe(
            &render(
                &mut r,
                &mut build(glossy_only),
                &cam,
                settings(BackgroundMode::Color),
            ),
            N / 2,
            N / 2,
        );
        eprintln!("{name}: diffuse floor lit {lit:.3}, by a glossy-only light {dark:.3}");
        assert!(lit > 0.3, "{name}: lit ({lit:.3})");
        assert!(
            dark < 0.05 * lit,
            "{name}: a diffuse floor gets nothing from a glossy-only light ({dark:.3})"
        );
    }
}

#[test]
fn spread_narrows_an_area_light_s_beam() {
    for (name, mut r) in backends() {
        let cam = top_down();
        let build = |spread: f32| {
            let mut scene = Scene::new();
            scene.background = Color::BLACK;
            scene.add(floor(20.0));
            // Small and high, so the floor under it sees it all near its axis.
            let light = RectAreaLight::new(Color::WHITE, 40.0, 0.2, 0.2).with_spread(spread);
            let mut o = area_light(light, Vector3::new(0.0, 4.0, 0.0), Vector3::ZERO);
            o.path_trace = Some(Box::new(PathTraceOptions::hidden_from_camera()));
            scene.add(o);
            scene
        };
        // The edge probe is about 14° off the light's axis: inside a bare
        // panel's spread, outside π/8's (11.25° each side).
        let px = render(&mut r, &mut build(PI), &cam, direct(BackgroundMode::Color));
        let (wide_centre, wide_edge) =
            (probe(&px, N / 2, N / 2).0, probe(&px, N / 2 + 10, N / 2).0);
        let px = render(
            &mut r,
            &mut build(PI / 8.0),
            &cam,
            direct(BackgroundMode::Color),
        );
        let (narrow_centre, narrow_edge) =
            (probe(&px, N / 2, N / 2).0, probe(&px, N / 2 + 10, N / 2).0);
        eprintln!("{name}: spread π centre {wide_centre:.4} edge {wide_edge:.4}; π/8 centre {narrow_centre:.4} edge {narrow_edge:.4}");
        assert!(
            narrow_centre > 0.7 * wide_centre,
            "{name}: about as bright down the axis ({narrow_centre:.4})"
        );
        assert!(
            wide_edge > 0.05 * wide_centre,
            "{name}: a bare panel reaches the edge ({wide_edge:.4})"
        );
        assert!(
            narrow_edge < 0.02 * wide_edge.max(1e-6) + 1e-5,
            "{name}: π/8 does not ({narrow_edge:.4})"
        );
    }
}

/// A 2×2 texture of one colour.
fn solid(rgba: [u8; 4]) -> std::sync::Arc<threers::textures::Texture> {
    std::sync::Arc::new(threers::textures::Texture::new(
        2,
        2,
        threers::textures::TextureFormat::Rgba8Unorm,
        rgba.repeat(4),
    ))
}

#[test]
fn a_decal_colours_only_what_its_box_covers() {
    use threers::core::{Decal, DecalProjection};
    use threers::math::Matrix4;
    for (name, mut r) in backends() {
        let mut scene = Scene::new();
        scene.background = Color::BLACK;
        let mut card = Object3D::mesh(Mesh::new(PlaneGeometry::new(2.0, 2.0), white()));
        // A red square over the middle half of the card.
        card.path_trace_mut().decals.push(Decal::new(
            solid([255, 0, 0, 255]),
            Matrix4::scale(Vector3::new(1.0, 1.0, 0.5)),
            DecalProjection::Planar,
        ));
        scene.add(card);
        let mut sun = Object3D::light(DirectionalLight::new(Color::WHITE, 3.0));
        sun.position = Vector3::new(0.0, 0.0, 5.0);
        scene.add(sun);
        let cam = camera_at(Vector3::new(0.0, 0.0, 4.0), Vector3::ZERO, 30.0);
        let px = render(&mut r, &mut scene, &cam, direct(BackgroundMode::Color));
        let at = |x: u32, y: u32| px[(y * N + x) as usize];
        let (inside, outside) = (at(N / 2, N / 2), at(N / 2 + 11, N / 2));
        eprintln!("{name}: inside {inside:?}, outside {outside:?}");
        // Red, under the white specular every dielectric surface keeps.
        assert!(
            inside[0] > 0.5 && inside[1] < 0.12 * inside[0],
            "{name}: red inside ({inside:?})"
        );
        assert!(
            outside[1] > 0.5 && (outside[0] - outside[1]).abs() < 0.05 * outside[1],
            "{name}: white outside ({outside:?})"
        );
    }
}

#[test]
fn a_label_wraps_the_front_of_a_cylinder_and_not_the_back() {
    use threers::core::Decal;
    for (name, mut r) in backends() {
        let build = |turn: f32| {
            let mut scene = Scene::new();
            scene.background = Color::BLACK;
            let mut can = Object3D::mesh(Mesh::new(
                CylinderGeometry::new(0.5, 0.5, 2.0, 64, 1, false, 0.0, 2.0 * PI),
                white(),
            ));
            // A green label a quarter turn wide, round the front (+z).
            can.path_trace_mut().decals.push(Decal::label(
                solid([0, 255, 0, 255]),
                0.5,
                0.0,
                1.0,
                FRAC_PI_2,
            ));
            can.quaternion = Quaternion::from_axis_angle(Vector3::new(0.0, 1.0, 0.0), turn);
            scene.add(can);
            let mut sun = Object3D::light(DirectionalLight::new(Color::WHITE, 3.0));
            sun.position = Vector3::new(0.0, 0.0, 5.0);
            scene.add(sun);
            scene
        };
        let cam = camera_at(Vector3::new(0.0, 0.0, 5.0), Vector3::ZERO, 30.0);
        let front = render(&mut r, &mut build(0.0), &cam, direct(BackgroundMode::Color))
            [(N / 2 * N + N / 2) as usize];
        // Turned half round: the label is at the back, out of sight.
        let back = render(&mut r, &mut build(PI), &cam, direct(BackgroundMode::Color))
            [(N / 2 * N + N / 2) as usize];
        eprintln!("{name}: front {front:?}, turned away {back:?}");
        assert!(
            front[1] > 0.5 && front[0] < 0.12 * front[1],
            "{name}: the label in front ({front:?})"
        );
        assert!(
            (back[0] - back[1]).abs() < 0.05 * back[1] && back[0] > 0.5,
            "{name}: plain white from behind ({back:?})"
        );
    }
}

#[test]
fn the_higher_priority_volume_is_what_is_there_where_two_overlap() {
    // An absorbing liquid box 2 deep with a clear glass box 1 deep inside it,
    // both of index 1.33, so nothing bends and only absorption tells them
    // apart. With the glass on top, light crosses 1 of liquid (×0.5); with
    // the liquid on top, all 2 (×0.25).
    for (name, mut r) in backends() {
        let build = |glass_first: bool| {
            let mut scene = Scene::new();
            scene.background = Color::BLACK;
            let mut panel = Object3D::mesh(Mesh::new(
                PlaneGeometry::new(20.0, 20.0),
                Material::Basic(BasicMaterial::new(Color::WHITE)),
            ));
            panel.position = Vector3::new(0.0, 0.0, -3.0);
            scene.add(panel);
            let volume = |size: f32, attenuation: Option<f32>, priority: u8| {
                let mut m = PhysicalMaterial::new(Color::WHITE)
                    .with_roughness(0.0)
                    .with_transmission(1.0, 1.33, size);
                if let Some(d) = attenuation {
                    m = m.with_attenuation(Color::new(0.5, 0.5, 0.5), d);
                }
                let mut o = Object3D::mesh(Mesh::new(
                    BoxGeometry::new(1.5, 1.5, size),
                    Material::Physical(m),
                ));
                o.path_trace_mut().priority = priority;
                o
            };
            let (gp, lp) = if glass_first { (2, 1) } else { (1, 2) };
            scene.add(volume(2.0, Some(1.0), lp));
            scene.add(volume(1.0, None, gp));
            scene
        };
        let cam = camera_at(Vector3::new(0.0, 0.0, 6.0), Vector3::ZERO, 8.0);
        let s = || RaytraceSettings {
            max_bounces: 16,
            transmission_max_bounces: 16,
            ..settings(BackgroundMode::Color)
        };
        let (glass_on_top, _) = probe(&render(&mut r, &mut build(true), &cam, s()), N / 2, N / 2);
        let (liquid_on_top, _) = probe(&render(&mut r, &mut build(false), &cam, s()), N / 2, N / 2);
        eprintln!("{name}: glass on top {glass_on_top:.4}, liquid on top {liquid_on_top:.4}");
        let ratio = glass_on_top / liquid_on_top.max(1e-6);
        assert!(
            (ratio - 2.0).abs() < 0.15,
            "{name}: twice the light through half the liquid ({ratio:.3})"
        );
        // The outer faces reflect a little (index 1.33 against air), nothing
        // inside does: what is left is the liquid's ×0.5 per unit.
        assert!(
            (glass_on_top - 0.5 * 0.96).abs() < 0.05,
            "{name}: {glass_on_top:.4}"
        );
    }
}

#[test]
fn regularised_glass_focuses_a_point_light_into_a_caustic() {
    for (name, mut r) in backends() {
        let build = || {
            let mut scene = Scene::new();
            scene.background = Color::BLACK;
            scene.add(floor(20.0));
            let glass = PhysicalMaterial::new(Color::WHITE)
                .with_roughness(0.0)
                .with_transmission(1.0, 1.5, 1.0);
            let mut ball = Object3D::mesh(Mesh::new(
                SphereGeometry::new(0.5, 64, 32),
                Material::Physical(glass),
            ));
            ball.position = Vector3::new(0.0, 1.0, 0.0);
            ball.path_trace = Some(Box::new(PathTraceOptions::hidden_from_camera()));
            scene.add(ball);
            let mut lamp = Object3D::light(PointLight::new(Color::WHITE, 40.0));
            lamp.position = Vector3::new(0.0, 5.0, 0.0);
            scene.add(lamp);
            scene
        };
        let cam = top_down();
        let s = |caustics: f32| {
            RaytraceSettings {
                samples_per_pixel: 256,
                max_bounces: 8,
                ..settings(BackgroundMode::Color)
            }
            .with_caustics(caustics)
        };
        let px = render(&mut r, &mut build(), &cam, s(0.0));
        let (dark, open) = (probe(&px, N / 2, N / 2).0, probe(&px, 3, 3).0);
        let px = render(&mut r, &mut build(), &cam, s(0.15));
        let (focused, open_too) = (probe(&px, N / 2, N / 2).0, probe(&px, 3, 3).0);
        eprintln!("{name}: under the ball {dark:.3} (open {open:.3}); with caustics {focused:.3} (open {open_too:.3})");
        assert!(
            dark < 0.5 * open,
            "{name}: unbiased, the point light's caustic is missed ({dark:.3})"
        );
        assert!(
            focused > 1.5 * open_too,
            "{name}: the ball focuses the light ({focused:.3} against {open_too:.3})"
        );
        assert!(
            (open - open_too).abs() < 0.1 * open,
            "{name}: the open floor does not change ({open:.3}, {open_too:.3})"
        );
    }
}

#[test]
fn a_tiled_frame_matches_one_rendered_whole() {
    // Direct light from a directional light on a matte floor has no noise,
    // so the patches must agree with the whole frame pixel for pixel, seams
    // included.
    let mut scene = shadowed_floor(None);
    let mut cam = top_down();
    cam.aspect = 1.5;
    let s = RaytraceSettings {
        samples_per_pixel: 4,
        ..direct(BackgroundMode::Color)
    };
    let (w, h) = (48u32, 32u32);
    let tiled = threers::raytrace::render_tiled(&mut scene, &cam, w, h, 20, &s, |_, _| {});
    let mut r = RaytraceRenderer::new(w, h);
    r.set_settings(s);
    r.render_to_rgba(&mut scene, &cam);
    let whole = r.film().resolve_hdr();
    let mut worst = 0.0f32;
    for (a, b) in tiled.chunks(4).zip(whole.chunks(4)) {
        worst = worst.max((a[0] - b[0]).abs());
    }
    eprintln!("worst difference {worst}");
    // Only antialiasing along the box's edge can differ.
    let off = tiled
        .chunks(4)
        .zip(whole.chunks(4))
        .filter(|(a, b)| (a[0] - b[0]).abs() > 0.02)
        .count();
    assert!(off < (w * h / 20) as usize, "{off} pixels differ");
}

#[test]
fn a_shading_bevel_rounds_an_edge_s_light() {
    for (name, mut r) in backends() {
        let build = |bevel: f32| {
            let mut scene = Scene::new();
            scene.background = Color::BLACK;
            let mut cube = Object3D::mesh(Mesh::new(BoxGeometry::new(1.0, 1.0, 1.0), white()));
            cube.quaternion = Quaternion::from_axis_angle(Vector3::new(0.0, 1.0, 0.0), PI / 4.0);
            cube.path_trace_mut().bevel = bevel;
            scene.add(cube);
            // From the right: the right face lit, the left in the dark.
            let mut sun = Object3D::light(DirectionalLight::new(Color::WHITE, 3.0));
            sun.position = Vector3::new(10.0, 0.0, 0.0);
            scene.add(sun);
            scene
        };
        let cam = camera_at(Vector3::new(0.0, 0.0, 4.0), Vector3::ZERO, 20.0);
        let row = |px: &[[f32; 4]]| -> Vec<f32> {
            (0..N).map(|x| px[(N / 2 * N + x) as usize][1]).collect()
        };
        let sharp = row(&render(
            &mut r,
            &mut build(0.0),
            &cam,
            direct(BackgroundMode::Color),
        ));
        let rounded = row(&render(
            &mut r,
            &mut build(0.12),
            &cam,
            direct(BackgroundMode::Color),
        ));
        // Beside the edge the light changes; a few pixels out it does not.
        let near: f32 = (N / 2 - 2..N / 2 + 2)
            .map(|x| (rounded[x as usize] - sharp[x as usize]).abs())
            .sum();
        let far =
            (rounded[4] - sharp[4]).abs() + (rounded[N as usize - 5] - sharp[N as usize - 5]).abs();
        let bright = sharp.iter().cloned().fold(0.0f32, f32::max);
        eprintln!("{name}: change beside the edge {near:.3}, far from it {far:.3}, of {bright:.3}");
        assert!(
            near > 0.3 * bright,
            "{name}: the bevel rounds the edge's light ({near:.3})"
        );
        assert!(
            far < 0.03 * bright,
            "{name}: and leaves the faces alone ({far:.3})"
        );
    }
}

#[test]
fn flakes_sparkle_under_a_smooth_coat() {
    use threers::core::Flakes;
    for (name, mut r) in backends() {
        let build = |flakes: Option<Flakes>| {
            let mut scene = Scene::new();
            scene.background = Color::BLACK;
            let paint = PhysicalMaterial::new(Color::new(0.4, 0.02, 0.02))
                .with_roughness(0.5)
                .with_clearcoat(1.0, 0.02);
            let mut panel = Object3D::mesh(Mesh::new(
                PlaneGeometry::new(2.0, 2.0),
                Material::Physical(paint),
            ));
            panel.path_trace_mut().flakes = flakes;
            scene.add(panel);
            // Off the mirror direction: the coat's own highlight is elsewhere,
            // only tilted flakes send this light to the camera.
            let mut lamp = Object3D::light(PointLight::new(Color::WHITE, 30.0));
            lamp.position = Vector3::new(1.5, 1.5, 2.0);
            scene.add(lamp);
            scene
        };
        let cam = camera_at(Vector3::new(0.0, 0.0, 4.0), Vector3::ZERO, 25.0);
        // Pixel-to-pixel change against the mean: sparkle, not the light's
        // falloff across the panel.
        let spread = |px: &[[f32; 4]]| {
            let at = |x: u32, y: u32| px[(y * N + x) as usize][1];
            let (mut d, mut m) = (0.0f32, 0.0f32);
            for y in 8..24 {
                for x in 8..23 {
                    d += (at(x + 1, y) - at(x, y)).abs();
                    m += at(x, y);
                }
            }
            d / m.max(1e-6)
        };
        let s = || direct(BackgroundMode::Color);
        let plain = spread(&render(&mut r, &mut build(None), &cam, s()));
        let flakes = Flakes {
            size: 0.12,
            coverage: 0.4,
            spread: 0.6,
            roughness: 0.05,
            ..Default::default()
        };
        let flaked = spread(&render(&mut r, &mut build(Some(flakes)), &cam, s()));
        eprintln!("{name}: relative spread of the paint plain {plain:.3}, flaked {flaked:.3}");
        assert!(
            flaked > 2.5 * plain,
            "{name}: flakes should sparkle ({flaked:.3} against {plain:.3})"
        );
    }
}

#[test]
fn a_shadow_catcher_can_keep_what_it_reflects() {
    for (name, mut r) in backends() {
        let build = || {
            let mut scene = Scene::new();
            scene.background = Color::BLACK;
            let mirror = Material::Standard(
                StandardMaterial::new(Color::WHITE)
                    .with_metalness(1.0)
                    .with_roughness(0.02),
            );
            let mut f = Object3D::mesh(Mesh::new(PlaneGeometry::new(20.0, 20.0), mirror));
            f.quaternion = Quaternion::from_axis_angle(Vector3::new(1.0, 0.0, 0.0), -FRAC_PI_2);
            f.path_trace = Some(Box::new(PathTraceOptions::shadow_catcher()));
            scene.add(f);
            let mut wall = Object3D::mesh(Mesh::new(
                PlaneGeometry::new(6.0, 2.0),
                Material::Basic(BasicMaterial::new(Color::new(1.0, 0.0, 0.0))),
            ));
            wall.position = Vector3::new(0.0, 1.0, -1.0);
            scene.add(wall);
            scene
        };
        let cam = camera_at(Vector3::new(0.0, 0.4, 3.0), Vector3::ZERO, 10.0);
        let base = settings(BackgroundMode::Transparent);
        let plain = render(&mut r, &mut build(), &cam, base.clone())[(N / 2 * N + N / 2) as usize];
        let kept = render(
            &mut r,
            &mut build(),
            &cam,
            RaytraceSettings {
                catcher_reflections: true,
                samples_per_pixel: 256,
                ..base
            },
        )[(N / 2 * N + N / 2) as usize];
        eprintln!("{name}: catcher alone {plain:?}, keeping reflections {kept:?}");
        assert!(
            plain[0] < 1e-3,
            "{name}: nothing kept by default ({plain:?})"
        );
        assert!(
            kept[0] > 0.6 && kept[1] < 0.05 * kept[0],
            "{name}: the red wall's reflection ({kept:?})"
        );
    }
}

#[test]
fn wear_bares_edges_and_dirties_crevices() {
    use threers::core::Wear;
    for (name, mut r) in backends() {
        // Edges: a red cube whose worn edges show white.
        let cube = |wear: Option<Wear>| {
            let mut scene = Scene::new();
            scene.background = Color::BLACK;
            let paint = Material::Standard(
                StandardMaterial::new(Color::new(0.8, 0.05, 0.05)).with_roughness(1.0),
            );
            let mut c = Object3D::mesh(Mesh::new(BoxGeometry::new(1.0, 1.0, 1.0), paint));
            c.quaternion = Quaternion::from_axis_angle(Vector3::new(0.0, 1.0, 0.0), PI / 4.0);
            c.path_trace_mut().wear = wear;
            scene.add(c);
            let mut sun = Object3D::light(DirectionalLight::new(Color::WHITE, 3.0));
            sun.position = Vector3::new(0.0, 2.0, 10.0);
            scene.add(sun);
            scene
        };
        let worn = Wear {
            edge_radius: 0.08,
            edge_amount: 1.0,
            edge_color: Color::WHITE,
            edge_metalness: 0.0,
            edge_roughness: 1.0,
            cavity_amount: 0.0,
            noise_scale: 10.0,
            ..Default::default()
        };
        let cam = camera_at(Vector3::new(0.0, 0.0, 4.0), Vector3::ZERO, 20.0);
        let edge = |px: &[[f32; 4]]| {
            let p = px[(N / 2 * N + N / 2) as usize];
            p[1] / p[0].max(1e-6)
        };
        let plain = edge(&render(
            &mut r,
            &mut cube(None),
            &cam,
            direct(BackgroundMode::Color),
        ));
        let bare = edge(&render(
            &mut r,
            &mut cube(Some(worn)),
            &cam,
            direct(BackgroundMode::Color),
        ));
        // Crevices: where a wall meets a floor, dark dirt.
        let corner = |wear: Option<Wear>| {
            let mut scene = Scene::new();
            scene.background = Color::BLACK;
            let mut f = floor(6.0);
            f.path_trace_mut().wear = wear;
            scene.add(f);
            let mut wall = Object3D::mesh(Mesh::new(PlaneGeometry::new(6.0, 3.0), white()));
            wall.position = Vector3::new(0.0, 1.5, -0.5);
            scene.add(wall);
            let mut sun = Object3D::light(DirectionalLight::new(Color::WHITE, 3.0));
            sun.position = Vector3::new(0.0, 5.0, 5.0);
            scene.add(sun);
            scene
        };
        let dirty = Wear {
            edge_amount: 0.0,
            cavity_radius: 0.4,
            cavity_amount: 1.0,
            cavity_color: Color::BLACK,
            noise_scale: 10.0,
            ..Default::default()
        };
        // Looking at the corner line itself: the row below it is floor right
        // against the wall.
        let cam2 = camera_at(
            Vector3::new(0.0, 1.2, 2.5),
            Vector3::new(0.0, 0.0, -0.5),
            40.0,
        );
        let s = || RaytraceSettings {
            samples_per_pixel: 128,
            ..direct(BackgroundMode::Color)
        };
        let ratio = |px: &[[f32; 4]]| {
            // Find the row where the wall meets the floor: the floor just
            // below it, against the floor near the bottom of the frame.
            probe(px, N / 2, N / 2 + 1).0 / probe(px, N / 2, N - 3).0.max(1e-6)
        };
        let clean = ratio(&render(&mut r, &mut corner(None), &cam2, s()));
        let grimy = ratio(&render(&mut r, &mut corner(Some(dirty)), &cam2, s()));
        eprintln!("{name}: edge green/red plain {plain:.3}, worn {bare:.3}; corner/open floor clean {clean:.3}, dirty {grimy:.3}");
        assert!(
            bare > plain + 0.25,
            "{name}: worn edges show the white beneath ({bare:.3} against {plain:.3})"
        );
        assert!(
            grimy < 0.9 * clean,
            "{name}: the crevice collects dirt ({grimy:.3} against {clean:.3})"
        );
    }
}

#[test]
fn a_measured_lambertian_reflects_its_albedo() {
    use threers::materials::MeasuredBrdf;
    let table = std::sync::Arc::new(MeasuredBrdf::lambertian(Vector3::new(0.5, 0.5, 0.5)));
    for (name, mut r) in backends() {
        let mut scene = Scene::new();
        scene.background = Color::BLACK;
        let mut card = Object3D::mesh(Mesh::new(PlaneGeometry::new(4.0, 4.0), white()));
        card.path_trace_mut().measured = Some(table.clone());
        scene.add(card);
        let mut sun = Object3D::light(DirectionalLight::new(Color::WHITE, 3.0));
        sun.position = Vector3::new(0.0, 0.0, 10.0);
        scene.add(sun);
        let cam = camera_at(Vector3::new(0.0, 0.0, 4.0), Vector3::ZERO, 20.0);
        let (l, _) = probe(
            &render(&mut r, &mut scene, &cam, direct(BackgroundMode::Color)),
            N / 2,
            N / 2,
        );
        // Albedo / π × irradiance (3, head on).
        let want = 0.5 / PI * 3.0;
        eprintln!("{name}: measured Lambertian {l:.4}, analytic {want:.4}");
        assert!(
            (l - want).abs() < 0.02 * want,
            "{name}: {l:.4} against {want:.4}"
        );
    }
}

#[test]
fn dispersion_splits_white_light_into_a_spectrum() {
    for (name, mut r) in backends() {
        let build = |dispersion: f32| {
            let mut scene = Scene::new();
            scene.background = Color::BLACK;
            // A thin white line, lit by itself, behind a thick tilted slab.
            let mut line = Object3D::mesh(Mesh::new(
                PlaneGeometry::new(0.06, 4.0),
                Material::Basic(BasicMaterial::new(Color::WHITE)),
            ));
            line.position = Vector3::new(0.0, 0.0, -2.0);
            scene.add(line);
            let mut glass = PhysicalMaterial::new(Color::WHITE)
                .with_roughness(0.0)
                .with_transmission(1.0, 1.5, 1.0);
            glass.dispersion = dispersion;
            let mut slab = Object3D::mesh(Mesh::new(
                BoxGeometry::new(3.0, 3.0, 1.0),
                Material::Physical(glass),
            ));
            slab.quaternion = Quaternion::from_axis_angle(Vector3::new(0.0, 1.0, 0.0), 0.8);
            scene.add(slab);
            scene
        };
        let cam = camera_at(
            Vector3::new(0.0, 0.0, 5.0),
            Vector3::new(0.0, 0.0, -2.0),
            12.0,
        );
        let s = || RaytraceSettings {
            samples_per_pixel: 512,
            max_bounces: 8,
            ..settings(BackgroundMode::Color)
        };
        // Where each channel's image of the line sits along the middle row.
        let centroid = |px: &[[f32; 4]], c: usize| {
            let (mut sum, mut w) = (0.0f32, 0.0f32);
            for x in 0..N {
                let v = px[(N / 2 * N + x) as usize][c];
                sum += v * x as f32;
                w += v;
            }
            sum / w.max(1e-6)
        };
        let plain = render(&mut r, &mut build(0.0), &cam, s());
        let split = render(&mut r, &mut build(40.0), &cam, s());
        let (pr, pb) = (centroid(&plain, 0), centroid(&plain, 2));
        let (sr, sb) = (centroid(&split, 0), centroid(&split, 2));
        eprintln!(
            "{name}: red/blue image centres plain {pr:.2}/{pb:.2}, dispersive {sr:.2}/{sb:.2}"
        );
        assert!(
            (pr - pb).abs() < 0.2,
            "{name}: no dispersion, no split ({pr:.2} {pb:.2})"
        );
        assert!(
            (sr - sb).abs() > 0.6,
            "{name}: red and blue bend apart ({sr:.2} {sb:.2})"
        );
    }
}

#[test]
fn the_aces_view_puts_middle_grey_where_ocio_does() {
    use threers::raytrace::ViewTransform;
    let mut scene = Scene::new();
    scene.background = Color::new(0.18, 0.18, 0.18);
    let cam = camera_at(Vector3::new(0.0, 0.0, 4.0), Vector3::ZERO, 20.0);
    let mut r = RaytraceRenderer::new(N, N);
    r.set_settings(RaytraceSettings {
        view: ViewTransform::Aces1SdrVideo,
        ..settings(BackgroundMode::Color)
    });
    let px = r.render_to_rgba(&mut scene, &cam);
    // OCIO: 0.18 → 0.1040625 display-linear; sRGB-encoded, byte 91.
    let byte = px[((N / 2 * N + N / 2) * 4) as usize];
    assert!((byte as i32 - 91).abs() <= 1, "middle grey came out {byte}");
}

#[test]
fn spectral_transport_agrees_with_rgb_where_nothing_depends_on_wavelength() {
    for (name, mut r) in backends() {
        let build = || {
            let mut scene = Scene::new();
            scene.background = Color::new(0.05, 0.05, 0.08);
            scene.add(floor(20.0));
            let red = Material::Standard(
                StandardMaterial::new(Color::new(0.8, 0.05, 0.05)).with_roughness(0.6),
            );
            let mut cube = Object3D::mesh(Mesh::new(BoxGeometry::new(1.0, 1.0, 1.0), red));
            cube.position = Vector3::new(0.0, 0.5, 0.0);
            scene.add(cube);
            let mut sun = Object3D::light(DirectionalLight::new(Color::new(0.6, 1.0, 0.5), 3.0));
            sun.position = Vector3::new(3.0, 8.0, 5.0);
            scene.add(sun);
            scene
        };
        let cam = camera_at(
            Vector3::new(0.0, 2.5, 5.0),
            Vector3::new(0.0, 0.4, 0.0),
            30.0,
        );
        let base = || RaytraceSettings {
            samples_per_pixel: 256,
            ..settings(BackgroundMode::Color)
        };
        let rgb = render(&mut r, &mut build(), &cam, base());
        let spectral = render(
            &mut r,
            &mut build(),
            &cam,
            RaytraceSettings {
                spectral: true,
                ..base()
            },
        );
        // The cube's face, the floor, the sky.
        for (x, y, what) in [
            (N / 2, N / 2, "cube"),
            (4, N - 4, "floor"),
            (N / 2, 2, "sky"),
        ] {
            let (a, b) = (rgb[(y * N + x) as usize], spectral[(y * N + x) as usize]);
            eprintln!("{name}: {what} rgb {a:?} spectral {b:?}");
            let peak = a[0].max(a[1]).max(a[2]);
            for k in 0..3 {
                assert!(
                    (a[k] - b[k]).abs() < 0.08 * peak + 0.01,
                    "{name}: {what} channel {k}: {} against {}",
                    b[k],
                    a[k]
                );
            }
        }
    }
}

/// A sheet of `material` lit by a sun overhead, seen from `y` (above or
/// below): the luminance at the middle.
fn sheet_lit_from_above(r: &mut RaytraceRenderer, material: Material, y: f32) -> f32 {
    let mut scene = Scene::new();
    scene.background = Color::BLACK;
    let mut sheet = Object3D::mesh(Mesh::new(PlaneGeometry::new(20.0, 20.0), material));
    sheet.quaternion = Quaternion::from_axis_angle(Vector3::new(1.0, 0.0, 0.0), -FRAC_PI_2);
    scene.add(sheet);
    let mut sun = Object3D::light(DirectionalLight::new(Color::WHITE, 2.0));
    sun.position = Vector3::new(0.0, 10.0, 0.0);
    scene.add(sun);
    let mut cam = PerspectiveCamera::new(30.0, 1.0, 0.1, 100.0);
    cam.position = Vector3::new(0.0, y, 0.0);
    cam.up = Vector3::new(0.0, 0.0, -1.0);
    cam.look_at(Vector3::ZERO);
    probe(
        &render(r, &mut scene, &cam, direct(BackgroundMode::Color)),
        N / 2,
        N / 2,
    )
    .0
}

#[test]
fn a_translucent_sheet_lets_light_through_to_its_far_side() {
    for (name, mut r) in backends() {
        let paper = |weight: f32| {
            Material::Physical(
                PhysicalMaterial::new(Color::WHITE)
                    .with_roughness(1.0)
                    .with_translucency(weight, Color::WHITE),
            )
        };
        let opaque_top = sheet_lit_from_above(&mut r, paper(0.0), 6.0);
        let opaque_under = sheet_lit_from_above(&mut r, paper(0.0), -6.0);
        let half_top = sheet_lit_from_above(&mut r, paper(0.5), 6.0);
        let half_under = sheet_lit_from_above(&mut r, paper(0.5), -6.0);
        eprintln!("{name}: opaque {opaque_top:.3} / {opaque_under:.3}, half translucent {half_top:.3} / {half_under:.3}");
        // Opaque: dark underneath. Half translucent: half the light comes
        // out on top and half underneath — nothing made, nothing lost.
        assert!(
            opaque_under < 0.01 * opaque_top,
            "{name}: opaque underside {opaque_under:.3}"
        );
        assert!(
            (half_top / opaque_top - 0.5).abs() < 0.08,
            "{name}: top {half_top:.3} of {opaque_top:.3}"
        );
        assert!(
            (half_under / opaque_top - 0.5).abs() < 0.08,
            "{name}: underside {half_under:.3} of {opaque_top:.3}"
        );
    }
}

#[test]
fn a_tinted_coat_colours_what_is_under_it() {
    for (name, mut r) in backends() {
        let coated = |tint: Color| {
            Material::Physical(
                PhysicalMaterial::new(Color::WHITE)
                    .with_roughness(1.0)
                    .with_clearcoat(1.0, 0.3)
                    .with_clearcoat_tint(tint),
            )
        };
        let rgb = |r: &mut RaytraceRenderer, tint: Color| {
            let mut scene_px = {
                let mut scene = Scene::new();
                scene.background = Color::BLACK;
                let mut sheet =
                    Object3D::mesh(Mesh::new(PlaneGeometry::new(20.0, 20.0), coated(tint)));
                sheet.quaternion =
                    Quaternion::from_axis_angle(Vector3::new(1.0, 0.0, 0.0), -FRAC_PI_2);
                scene.add(sheet);
                let mut sun = Object3D::light(DirectionalLight::new(Color::WHITE, 2.0));
                sun.position = Vector3::new(3.0, 10.0, 0.0);
                scene.add(sun);
                render(r, &mut scene, &top_down(), direct(BackgroundMode::Color))
            };
            let p = scene_px.swap_remove(((N / 2) * N + N / 2) as usize);
            [p[0], p[1], p[2]]
        };
        let clear = rgb(&mut r, Color::WHITE);
        let red = rgb(&mut r, Color::new(1.0, 0.2, 0.2));
        eprintln!("{name}: clear coat {clear:?}, red coat {red:?}");
        // Red passes the red coat as through a clear one; green is absorbed
        // twice, about 0.2^(1/cos) — near 0.2² · 5 here, so 0.04..0.3.
        assert!(
            (red[0] / clear[0] - 1.0).abs() < 0.08,
            "{name}: red {red:?} against {clear:?}"
        );
        let g = red[1] / clear[1];
        assert!(
            (0.04..0.3).contains(&g),
            "{name}: green through the red coat {g:.3}"
        );
    }
}

#[test]
fn the_terminator_offset_smooths_a_low_poly_sphere_s_shadow_line() {
    for (name, mut r) in backends() {
        // The light from the side, so a band near the terminator is where
        // the facets self-shadow.
        let lit = |r: &mut RaytraceRenderer, widths: (usize, usize), offset: f32| {
            let mut scene = Scene::new();
            scene.background = Color::BLACK;
            scene.add(Object3D::mesh(Mesh::new(
                SphereGeometry::new(1.0, widths.0, widths.1),
                white(),
            )));
            let mut sun = Object3D::light(DirectionalLight::new(Color::WHITE, 2.0));
            sun.position = Vector3::new(10.0, 3.0, 2.0);
            scene.add(sun);
            let cam = camera_at(Vector3::new(0.0, 0.0, 6.0), Vector3::ZERO, 25.0);
            let px = render(
                r,
                &mut scene,
                &cam,
                RaytraceSettings {
                    shadow_terminator: offset,
                    ..direct(BackgroundMode::Color)
                },
            );
            px.iter()
                .map(|p| 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2])
                .sum::<f32>()
        };
        let coarse_off = lit(&mut r, (8, 6), 0.0);
        let coarse_on = lit(&mut r, (8, 6), 0.1);
        let fine_off = lit(&mut r, (96, 64), 0.0);
        let fine_on = lit(&mut r, (96, 64), 0.1);
        eprintln!(
            "{name}: coarse {coarse_off:.2} → {coarse_on:.2}, fine {fine_off:.2} → {fine_on:.2}"
        );
        // Coarse facets shadow one another near the terminator; lifted off
        // them, the light gets back. A fine sphere has nothing to win.
        assert!(
            coarse_on > coarse_off * 1.03,
            "{name}: coarse {coarse_off:.2} → {coarse_on:.2}"
        );
        assert!(
            (fine_on / fine_off - 1.0).abs() < 0.01,
            "{name}: fine {fine_off:.2} → {fine_on:.2}"
        );
    }
}

#[test]
fn the_data_passes_report_what_the_camera_sees() {
    use threers::raytrace::{DataPass, DataPassOptions};
    let mut scene = shadowed_floor(Some(PathTraceOptions {
        pass_index: 7,
        ..Default::default()
    }));
    // A lamp: emissive, unshadowed, off to one side.
    let mut lamp = Object3D::mesh(Mesh::new(
        BoxGeometry::new(0.5, 0.5, 0.5),
        Material::Standard(
            StandardMaterial::new(Color::BLACK).with_emissive(Color::new(1.0, 0.5, 0.25), 2.0),
        ),
    ));
    lamp.position = Vector3::new(-1.1, 0.25, 0.0);
    scene.add(lamp);
    let cam = top_down();
    let mut r = RaytraceRenderer::new(N, N);
    r.set_settings(direct(BackgroundMode::Color));
    r.prepare(&mut scene, &cam);
    let options = DataPassOptions {
        samples: 4,
        ao_distance: 0.5,
        ao_rays: 64,
        shadow_samples: 4,
        mist_start: 0.0,
        mist_depth: 10.0,
        ..Default::default()
    };
    let d = r.data_passes(&DataPass::ALL, &options).unwrap();
    let at = |pass: DataPass, x: u32, y: u32| {
        let p = &d.get(pass).unwrap()[((y * N + x) * 4) as usize..][..4];
        [p[0], p[1], p[2], p[3]]
    };
    // The box's top is in the middle; the open floor at the corner. The
    // box's shadow falls straight down, under it — hidden from this view —
    // so the shadow pass is checked on a floor seen past a hidden box below.
    let (mid, corner) = ((N / 2, N / 2), (N - 3, N - 3));
    assert_eq!(
        at(DataPass::ObjectIndex, mid.0, mid.1)[0],
        7.0,
        "the box's pass index"
    );
    assert_eq!(
        at(DataPass::ObjectIndex, corner.0, corner.1)[0],
        0.0,
        "the floor has none"
    );
    assert_ne!(
        at(DataPass::MaterialIndex, mid.0, mid.1)[0],
        at(DataPass::MaterialIndex, corner.0, corner.1)[0]
    );
    let diff = at(DataPass::DiffuseColor, corner.0, corner.1);
    assert!(
        (diff[0] - 1.0).abs() < 1e-3 && diff[3] == 1.0,
        "white floor's diffuse colour {diff:?}"
    );
    let gloss = at(DataPass::GlossyColor, corner.0, corner.1);
    assert!(
        (gloss[0] - 0.04).abs() < 1e-3,
        "a dielectric's F0 {gloss:?}"
    );
    assert!((at(DataPass::Roughness, corner.0, corner.1)[0] - 1.0).abs() < 1e-3);
    // In full sun; the lamp's light is a little blocked by the box.
    assert!(
        at(DataPass::Shadow, corner.0, corner.1)[0] > 0.98,
        "open floor in full sun"
    );
    assert!(
        at(DataPass::AmbientOcclusion, corner.0, corner.1)[0] > 0.99,
        "open floor is unoccluded"
    );
    // The lamp: emission, and the floor right beside its base occluded.
    // Pixel columns go as 16 + x / 1.608 · 16 (a 30° view from 6 up).
    let lamp_px = (5, N / 2);
    let e = at(DataPass::Emission, lamp_px.0, lamp_px.1);
    assert!(
        (e[0] - 2.0).abs() < 0.05 && (e[1] - 1.0).abs() < 0.05,
        "lamp emission {e:?}"
    );
    let beside = (1, N / 2);
    let ao = at(DataPass::AmbientOcclusion, beside.0, beside.1)[0];
    assert!(ao < 0.9, "floor at the lamp's foot is occluded ({ao})");
    // UVs run 0..1 across the floor plane; mist follows distance (6 to the
    // floor of 10: quadratic 0.36; the box top nearer).
    let uv = at(DataPass::Uv, corner.0, corner.1);
    assert!(
        (0.0..=1.0).contains(&uv[0]) && (0.0..=1.0).contains(&uv[1]) && uv[0] + uv[1] > 0.0,
        "uv {uv:?}"
    );
    let mist_floor = at(DataPass::Mist, N / 2, 1)[0];
    let mist_box = at(DataPass::Mist, mid.0, mid.1)[0];
    assert!(
        mist_box < mist_floor && (mist_floor - 0.37).abs() < 0.03,
        "mist box {mist_box} floor {mist_floor}"
    );
    // No previous camera: no motion.
    assert_eq!(at(DataPass::Vector, mid.0, mid.1)[0], 0.0);

    // The shadow itself, seen through a box hidden from the camera.
    let hidden = PathTraceOptions {
        visibility: RayVisibility::HIDDEN_FROM_CAMERA,
        ..Default::default()
    };
    let mut shadowed = shadowed_floor(Some(hidden));
    r.prepare(&mut shadowed, &cam);
    let d = r.data_passes(&[DataPass::Shadow], &options).unwrap();
    let s = d.get(DataPass::Shadow).unwrap();
    let (under, open) = (
        s[((N / 2 * N + N / 2) * 4) as usize],
        s[(((N - 3) * N + N - 3) * 4) as usize],
    );
    assert!(
        under < 0.02 && open > 0.98,
        "shadow ratio under the box {under}, open {open}"
    );

    // Move the camera right: the world slides left across the frame.
    let mut moved = PerspectiveCamera::new(30.0, 1.0, 0.1, 100.0);
    moved.position = Vector3::new(0.3, 6.0, 0.0);
    moved.up = Vector3::new(0.0, 0.0, -1.0);
    moved.look_at(Vector3::new(0.3, 0.0, 0.0));
    // Only the camera moved: the scene is kept and the old camera remembered.
    assert!(
        !r.prepare_if_changed(&mut shadowed, &moved),
        "a camera move alone does not rebuild"
    );
    let d = r.data_passes(&[DataPass::Vector], &options).unwrap();
    let v = &d.get(DataPass::Vector).unwrap()[((N / 2 * N + N / 2) * 4) as usize..][..2];
    // 0.3 across a 30° view 6 away: 0.3 / (2·6·tan 15°) of the 32 pixels.
    let expected = -0.3 / (2.0 * 6.0 * (15f32).to_radians().tan()) * N as f32;
    assert!(
        (v[0] - expected).abs() < 0.15 && v[1].abs() < 0.1,
        "motion {v:?}, expected {expected:.2} in x"
    );
    // And every pass goes into one EXR, by Cycles's names.
    assert!(r
        .data_passes(&DataPass::ALL, &options)
        .unwrap()
        .encode_exr()
        .is_ok());
}

#[test]
fn an_ies_profile_shapes_a_point_light_s_beam() {
    // A downlight: full straight down, nothing past 60° from the axis.
    let profile = std::sync::Arc::new(
        threers::lights::IesProfile::parse(
            "IESNA:LM-63-2002\nTILT=NONE\n1 1000 1 5 1 1 2 0.1 0.1 0\n1 1 20\n0 15 30 45 60\n0\n1000 900 600 250 0\n",
        )
        .unwrap(),
    );
    for (name, mut r) in backends() {
        let lit = |r: &mut RaytraceRenderer,
                   ies: Option<std::sync::Arc<threers::lights::IesProfile>>,
                   tilt: f32| {
            let mut scene = Scene::new();
            scene.background = Color::BLACK;
            scene.add(floor(20.0));
            let mut lamp = Object3D::light(PointLight::new(Color::WHITE, 4.0));
            lamp.position = Vector3::new(0.0, 1.0, 0.0);
            // Tilted about z: the beam swings towards +x.
            lamp.quaternion = Quaternion::from_axis_angle(Vector3::new(0.0, 0.0, 1.0), tilt);
            lamp.path_trace = Some(Box::new(PathTraceOptions {
                ies,
                ..Default::default()
            }));
            scene.add(lamp);
            let cam = camera_at(Vector3::new(0.0, 6.0, 0.001), Vector3::ZERO, 50.0);
            render(r, &mut scene, &cam, direct(BackgroundMode::Color))
        };
        // Pixel columns: the floor 3·tan 25° ≈ 2.8 either side of the middle
        // at this height… the camera sees x in ±2.8, 32 pixels.
        let col = |x: f32| ((x / (6.0 * 25f32.to_radians().tan()) * 0.5 + 0.5) * N as f32) as u32;
        let bare = lit(&mut r, None, 0.0);
        let shaped = lit(&mut r, Some(profile.clone()), 0.0);
        let tilted = lit(&mut r, Some(profile.clone()), 0.6);
        let (below, wide) = (col(0.0), col(2.2));
        let (b0, _) = probe(&bare, below, N / 2);
        let (s0, _) = probe(&shaped, below, N / 2);
        let (bw, _) = probe(&bare, wide, N / 2);
        let (sw, _) = probe(&shaped, wide, N / 2);
        // 2.2 out, 1 up: 65.6° from straight down — past the profile's 60°.
        eprintln!("{name}: below {b0:.3} → {s0:.3}, at 2.2 {bw:.3} → {sw:.3}");
        // Straight down is the peak; the probe's 3×3 pixels reach ~10° off
        // the axis, where the profile is already a little under it.
        let k = s0 / b0;
        assert!(
            (0.85..=1.0).contains(&k),
            "{name}: under the light ({s0:.3} vs {b0:.3})"
        );
        assert!(
            bw > 0.02 && sw < 0.02 * bw,
            "{name}: past the cutoff the floor is dark ({sw:.4} vs {bw:.4})"
        );
        // Turned 0.6 rad towards +x, the beam's centre moves 1·tan 0.6 ≈ 0.68
        // over: brighter there than at the same distance the other way.
        let (right, _) = probe(&tilted, col(0.68), N / 2);
        let (left, _) = probe(&tilted, col(-0.68), N / 2);
        assert!(
            right > 2.0 * left,
            "{name}: the tilted beam leans right ({right:.3} vs {left:.3})"
        );
    }
}

#[test]
fn a_translucency_map_says_where_light_gets_through() {
    // Alpha 1 on the left half, 0 on the right: translucent paper with an
    // opaque print over half of it.
    let (w, h) = (8u32, 8u32);
    let data: Vec<u8> = (0..w * h)
        .flat_map(|i| [255, 255, 255, if i % w < w / 2 { 255 } else { 0 }])
        .collect();
    let mut tex =
        threers::textures::Texture::new(w, h, threers::textures::TextureFormat::Rgba8Unorm, data);
    tex.mag_filter = threers::textures::TextureFilter::Nearest;
    let map = std::sync::Arc::new(tex);
    for (name, mut r) in backends() {
        let mut paper = PhysicalMaterial::new(Color::WHITE)
            .with_roughness(1.0)
            .with_translucency(0.5, Color::WHITE);
        paper.diffuse_transmission_map = Some(map.clone());
        let under = {
            let mut scene = Scene::new();
            scene.background = Color::BLACK;
            let mut sheet = Object3D::mesh(Mesh::new(
                PlaneGeometry::new(4.0, 4.0),
                Material::Physical(paper),
            ));
            sheet.quaternion = Quaternion::from_axis_angle(Vector3::new(1.0, 0.0, 0.0), -FRAC_PI_2);
            scene.add(sheet);
            let mut sun = Object3D::light(DirectionalLight::new(Color::WHITE, 2.0));
            sun.position = Vector3::new(0.0, 10.0, 0.0);
            scene.add(sun);
            let mut cam = PerspectiveCamera::new(30.0, 1.0, 0.1, 100.0);
            cam.position = Vector3::new(0.0, -6.0, 0.0);
            cam.up = Vector3::new(0.0, 0.0, -1.0);
            cam.look_at(Vector3::ZERO);
            render(&mut r, &mut scene, &cam, direct(BackgroundMode::Color))
        };
        // From below the image is mirrored in x: sample both sides.
        let (a, _) = probe(&under, N / 4, N / 2);
        let (b, _) = probe(&under, 3 * N / 4, N / 2);
        eprintln!("{name}: underside {a:.3} / {b:.3}");
        let (lit, dark) = (a.max(b), a.min(b));
        // Half translucent white paper puts ~0.31 out underneath (see
        // `a_translucent_sheet_lets_light_through_to_its_far_side`).
        assert!(
            (lit - 0.31).abs() < 0.04,
            "{name}: translucent half {lit:.3}"
        );
        assert!(dark < 0.01, "{name}: opaque half {dark:.3}");
    }
}
