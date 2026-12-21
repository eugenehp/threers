//! Virtual shadow maps (`ShadowSettings::virtual_map`): the shadow is where
//! geometry says it is, as finely as the picture shows, and only the pages
//! something changed in are drawn again.
//!
//! Skipped when no GPU adapter is available.

use threers::core::ObjectId;
use threers::lights::Light;
use threers::prelude::*;
use threers::renderer::ShadowMap;
use threers::Camera;

const W: u32 = 256;

fn sun_dir() -> Vector3 {
    Vector3::new(-0.6, -1.0, -0.25).normalize()
}

fn sun(virtual_map: bool, filter: ShadowType) -> Object3D {
    let mut sun = DirectionalLight::new(Color::WHITE, 2.0);
    sun.direction = sun_dir();
    sun.cast_shadow = true;
    sun.shadow = ShadowSettings {
        filter: Some(filter),
        virtual_map: virtual_map.then(VirtualShadow::default),
        ..Default::default()
    };
    Object3D::light(Light::Directional(sun))
}

fn floor(size: f32) -> Object3D {
    let mut floor = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(size, size),
        Material::Lambert(LambertMaterial::new(Color::WHITE)),
    ));
    floor.rotate_x(-std::f32::consts::FRAC_PI_2);
    floor.receive_shadow = true;
    floor
}

/// A box standing at `at`, `half` its half extents.
fn block(at: Vector3, half: Vector3) -> Object3D {
    let mut o = Object3D::mesh(Mesh::new(
        BoxGeometry::new(half.x * 2.0, half.y * 2.0, half.z * 2.0),
        Material::Lambert(LambertMaterial::new(Color::WHITE)),
    ));
    o.position = at + Vector3::new(0.0, half.y, 0.0);
    o.cast_shadow = true;
    o
}

fn camera(eye: Vector3, at: Vector3) -> PerspectiveCamera {
    let mut c = PerspectiveCamera::new(50.0, 1.0, 0.1, 2000.0);
    c.position = eye;
    c.look_at(at);
    c
}

/// A renderer that can, or `None` having said why not.
fn renderer() -> Option<HeadlessRenderer> {
    let Ok(mut hr) = HeadlessRenderer::builder().size(W, W).lazy(true).build() else {
        eprintln!("skipping: no GPU adapter");
        return None;
    };
    if !hr.renderer().supports_virtual_shadows() {
        eprintln!("skipping: no virtual shadow maps on this device");
        return None;
    }
    Some(hr)
}

/// Whether the segment from `p` toward the sun meets the box.
fn blocked(p: Vector3, at: Vector3, half: Vector3) -> bool {
    let d = -sun_dir();
    let (mut t0, mut t1) = (1e-4f32, f32::MAX);
    let c = at + Vector3::new(0.0, half.y, 0.0);
    for (p, d, c, h) in [
        (p.x, d.x, c.x, half.x),
        (p.y, d.y, c.y, half.y),
        (p.z, d.z, c.z, half.z),
    ] {
        let (a, b) = ((c - h - p) / d, (c + h - p) / d);
        t0 = t0.max(a.min(b));
        t1 = t1.min(a.max(b));
    }
    t0 < t1
}

/// Where the ray through a pixel meets the ground, if it does before the box.
fn ground_at(
    cam: &PerspectiveCamera,
    x: f32,
    y: f32,
    at: Vector3,
    half: Vector3,
) -> Option<Vector3> {
    let inv = cam
        .projection_matrix()
        .multiply(&cam.view_matrix())
        .invert();
    let far =
        Vector3::new(x / W as f32 * 2.0 - 1.0, 1.0 - y / W as f32 * 2.0, 0.5).apply_matrix4(&inv);
    let d = (far - cam.position).normalize();
    if d.y > -1e-3 {
        return None;
    }
    let t = -cam.position.y / d.y;
    let c = at + Vector3::new(0.0, half.y, 0.0);
    let (mut t0, mut t1) = (0.0f32, t);
    let e = cam.position;
    for (p, d, c, h) in [
        (e.x, d.x, c.x, half.x),
        (e.y, d.y, c.y, half.y),
        (e.z, d.z, c.z, half.z),
    ] {
        // A little larger: a pixel on the box's outline is not the ground's.
        let h = h * 1.05;
        let (a, b) = ((c - h - p) / d, (c + h - p) / d);
        t0 = t0.max(a.min(b));
        t1 = t1.min(a.max(b));
    }
    (t0 >= t1).then(|| e + d * t)
}

fn red(px: &[u8], x: u32, y: u32) -> u8 {
    px[((y * W + x) * 4) as usize]
}

/// Every pixel of ground is shadowed exactly where a ray to the sun is
/// blocked, but for the pixels the edge goes through: near the origin, and
/// hundreds of units from it, close up and from far away.
#[test]
fn the_shadow_is_where_geometry_puts_it() {
    let Some(mut hr) = renderer() else { return };
    for (at, half, eye) in [
        (
            Vector3::ZERO,
            Vector3::new(0.5, 0.5, 0.5),
            Vector3::new(1.0, 3.0, 4.0),
        ),
        (
            Vector3::ZERO,
            Vector3::new(0.05, 1.0, 0.05),
            Vector3::new(1.5, 2.0, 3.0),
        ),
        (
            Vector3::new(340.0, 0.0, -210.0),
            Vector3::new(0.5, 1.0, 0.5),
            Vector3::new(1.0, 3.0, 4.0),
        ),
        // 90 units off, where the box is a few pixels wide.
        (
            Vector3::new(20.0, 0.0, 5.0),
            Vector3::new(3.0, 5.0, 3.0),
            Vector3::new(20.0, 60.0, 70.0),
        ),
    ] {
        let mut s = Scene::new();
        s.add_light(AmbientLight::new(Color::WHITE, 0.3));
        s.add(sun(true, ShadowType::Basic));
        // The ground casts too, though not on itself: a page with only ground
        // over it is drawn and looked up like any other.
        let mut ground = floor(1500.0);
        ground.cast_shadow = true;
        s.add(ground);
        s.add(block(at, half));
        let cam = camera(at + eye, at);
        let px = hr.render_to_rgba(&mut s, &cam);
        let stats = hr.renderer().virtual_shadow_stats();
        assert_eq!(
            (stats.lights, stats.missing, stats.coarsened),
            (1, 0, 0),
            "{stats:?}"
        );
        let (mut dark, mut wrong, mut checked) = (0, 0, 0);
        let lit = (0..W * W).map(|i| px[i as usize * 4]).max().unwrap();
        for y in 0..W {
            for x in 0..W {
                // The answer at the pixel's middle, where it is also the
                // answer a pixel and a half away on every side.
                let near = |r: f32| {
                    [
                        (0.0, 0.0),
                        (r, 0.0),
                        (-r, 0.0),
                        (0.0, r),
                        (0.0, -r),
                        (r, r),
                        (-r, r),
                        (r, -r),
                        (-r, -r),
                    ]
                    .map(|(dx, dy)| {
                        ground_at(&cam, x as f32 + 0.5 + dx, y as f32 + 0.5 + dy, at, half)
                            .map(|p| blocked(p, at, half))
                    })
                };
                let n = near(1.5);
                let Some(want) = n[0] else { continue };
                if n.iter().any(|v| *v != Some(want)) {
                    continue;
                }
                checked += 1;
                dark += want as u32;
                let shadowed = red(&px, x, y) < lit / 2 + 20;
                wrong += (shadowed != want) as u32;
            }
        }
        eprintln!("at {at:?}: {checked} pixels, {dark} in shadow, {wrong} wrong; {stats:?}");
        assert!(checked > 10_000 && dark > 40, "{checked} {dark}");
        assert_eq!(wrong, 0);
    }
}

fn town() -> (Scene, Vec<ObjectId>) {
    let mut s = Scene::new();
    s.add_light(AmbientLight::new(Color::WHITE, 0.3));
    // Finer than the picture, which is only two pages wide as it is.
    let mut light = sun(true, ShadowType::Pcf);
    if let ObjectKind::Light(Light::Directional(l)) = &mut light.kind {
        l.shadow.virtual_map.as_mut().unwrap().resolution_bias = -2.0;
    }
    s.add(light);
    s.add(floor(200.0));
    let mut ids = Vec::new();
    let geometry = std::sync::Arc::new(BoxGeometry::new(0.4, 0.8, 0.4));
    let material = std::sync::Arc::new(Material::Lambert(LambertMaterial::new(Color::WHITE)));
    for i in 0..40 {
        let at = Vector3::new((i % 8) as f32 * 2.0 - 7.0, 0.4, (i / 8) as f32 * -2.0);
        let mut o = Object3D::mesh(Mesh::from_arc(geometry.clone(), material.clone()));
        o.position = at;
        o.cast_shadow = true;
        o.receive_shadow = true;
        ids.push(s.add(o));
    }
    (s, ids)
}

fn town_camera(x: f32) -> PerspectiveCamera {
    camera(Vector3::new(x, 5.0, 8.0), Vector3::new(x, 0.0, -2.0))
}

/// The picture a renderer that has drawn nothing else makes.
fn fresh(scene: &mut Scene, cam: &PerspectiveCamera) -> Vec<u8> {
    renderer().unwrap().render_to_rgba(scene, cam)
}

/// The picture with every page drawn again, each into the slot it has: what
/// kept pages are held to. (A second renderer would give pages other slots, and
/// a filter's weights round differently at another place in the pool: a pixel
/// in a picture may be a step or two off.)
fn redrawn(hr: &mut HeadlessRenderer, scene: &mut Scene, cam: &PerspectiveCamera) -> Vec<u8> {
    *hr.renderer().shadow_map_mut() = ShadowMap {
        auto_update: false,
        needs_update: true,
    };
    let px = hr.render_to_rgba(scene, cam);
    let stats = hr.renderer().virtual_shadow_stats();
    assert_eq!(stats.drawn, stats.needed);
    hr.renderer().shadow_map_mut().auto_update = true;
    px
}

/// The same picture, byte for byte; says where not rather than printing both.
#[track_caller]
fn same(a: &[u8], b: &[u8], what: &str) {
    let off: Vec<_> = (0..W * W)
        .filter(|&i| a[i as usize * 4..][..4] != b[i as usize * 4..][..4])
        .map(|i| (i % W, i / W, a[i as usize * 4], b[i as usize * 4]))
        .collect();
    assert!(
        off.is_empty(),
        "{what}: {} pixels differ, first {:?}",
        off.len(),
        &off[..off.len().min(8)]
    );
}

/// What a renderer that has drawn nothing else draws, to within how a filter
/// rounds: `redrawn` cannot tell what a page still holds from before.
#[track_caller]
fn like_new(px: &[u8], scene: &mut Scene, cam: &PerspectiveCamera, what: &str) {
    let new = fresh(scene, cam);
    let off: Vec<_> = (0..W * W)
        .map(|i| (i % W, i / W, px[i as usize * 4], new[i as usize * 4]))
        .filter(|(_, _, a, b)| a.abs_diff(*b) > 4)
        .collect();
    // A tap or two of a filter falls the other way at another place in the
    // pool. A shadow left behind is hundreds of pixels.
    assert!(
        off.len() <= 3,
        "{what}: {} pixels are off a new renderer's, first {:?}",
        off.len(),
        &off[..off.len().min(8)]
    );
}

/// A still view draws no page, a moving one the few that come into it, a
/// moved caster its own; and pages kept from before make the picture that
/// drawing them all would.
#[test]
fn pages_are_kept_until_something_moves_over_them() {
    for auto in [false, true] {
        let Some(mut hr) = renderer() else { return };
        hr.renderer().set_auto_instancing(auto);
        let (mut s, ids) = town();
        let step = |hr: &mut HeadlessRenderer, s: &mut Scene, x: f32| {
            let px = hr.render_to_rgba(s, &town_camera(x));
            (px, hr.renderer().virtual_shadow_stats())
        };
        let (_, first) = step(&mut hr, &mut s, 0.0);
        assert!(first.drawn == first.needed && first.drawn > 10, "{first:?}");
        let (_, still) = step(&mut hr, &mut s, 0.0);
        assert_eq!(still.drawn, 0, "{still:?}");
        let (moved_px, moved) = step(&mut hr, &mut s, 0.3);
        assert!(moved.drawn * 3 < moved.needed, "{moved:?}");
        same(
            &moved_px,
            &redrawn(&mut hr, &mut s, &town_camera(0.3)),
            "kept pages",
        );

        s.get_mut(ids[3]).unwrap().position.x += 0.7;
        let (px, one) = step(&mut hr, &mut s, 0.3);
        assert!(
            one.drawn > 0 && one.drawn * 3 < one.needed,
            "{one:?}, auto {auto}"
        );
        assert!(px != moved_px);
        same(
            &px,
            &redrawn(&mut hr, &mut s, &town_camera(0.3)),
            "a moved caster",
        );
        like_new(&px, &mut s, &town_camera(0.3), "a moved caster");

        // Gone, and its shadow with it.
        s.get_mut(ids[3]).unwrap().visible = false;
        let (px, _) = step(&mut hr, &mut s, 0.3);
        same(
            &px,
            &redrawn(&mut hr, &mut s, &town_camera(0.3)),
            "a hidden caster",
        );
        like_new(&px, &mut s, &town_camera(0.3), "a hidden caster");
        eprintln!("auto {auto}: first {first:?}, moved {moved:?}, one {one:?}");
    }
}

#[test]
fn moving_one_instance_draws_its_pages() {
    let Some(mut hr) = renderer() else { return };
    let mut s = Scene::new();
    s.add_light(AmbientLight::new(Color::WHITE, 0.3));
    s.add(sun(true, ShadowType::Pcf));
    // The ground casts too, as it does in most scenes: a page the instance has
    // left is still looked up, and has to have forgotten it.
    let mut ground = floor(200.0);
    ground.cast_shadow = true;
    s.add(ground);
    let mut im = InstancedMesh::new(
        BoxGeometry::new(0.4, 0.8, 0.4),
        Material::Lambert(LambertMaterial::new(Color::WHITE)),
        40,
    );
    let place = |i: usize, dx: f32| {
        Matrix4::translation(Vector3::new(
            (i % 8) as f32 * 2.0 - 7.0 + dx,
            0.4,
            (i / 8) as f32 * -2.0,
        ))
    };
    (0..40).for_each(|i| im.set_matrix_at(i, place(i, 0.0)));
    let mut o = Object3D::instanced_mesh(im);
    o.cast_shadow = true;
    let id = s.add(o);
    let cam = town_camera(0.0);
    hr.render(&mut s, &cam);
    if let ObjectKind::InstancedMesh(im) = &mut s.get_mut(id).unwrap().kind {
        im.set_matrix_at(5, place(5, 0.6));
    }
    let px = hr.render_to_rgba(&mut s, &cam);
    let one = hr.renderer().virtual_shadow_stats();
    assert!(one.drawn > 0 && one.drawn * 3 < one.needed, "{one:?}");
    same(&px, &redrawn(&mut hr, &mut s, &cam), "a moved instance");
    like_new(&px, &mut s, &cam, "a moved instance");
}

/// Pixels neither lit nor in shadow, nearer the box's foot and further out.
fn soft(px: &[u8], cam: &PerspectiveCamera, at: Vector3, half: Vector3) -> [u32; 2] {
    let (lo, hi) = (0..W * W).fold((255, 0), |(lo, hi), i| {
        let v = px[i as usize * 4];
        (v.min(lo), v.max(hi))
    });
    let mut n = [0; 2];
    for y in 0..W {
        for x in 0..W {
            let Some(p) = ground_at(cam, x as f32 + 0.5, y as f32 + 0.5, at, half) else {
                continue;
            };
            let v = red(px, x, y);
            if v > lo + 12 && v < hi - 12 {
                n[usize::from((p - at).length() > 0.8)] += 1;
            }
        }
    }
    n
}

/// Each filter widens the edge over the last, and PCSS the more the further
/// the shadow falls from what casts it.
#[test]
fn filters_soften_the_edge() {
    let Some(mut hr) = renderer() else { return };
    let (at, half) = (Vector3::ZERO, Vector3::new(0.2, 2.0, 0.2));
    let cam = camera(Vector3::new(1.2, 5.0, 3.0), Vector3::new(-1.2, 0.0, -0.4));
    let mut widths = Vec::new();
    for filter in [
        ShadowType::Basic,
        ShadowType::Pcf,
        ShadowType::PcfSoft,
        ShadowType::Pcss,
    ] {
        let mut s = Scene::new();
        s.add_light(AmbientLight::new(Color::WHITE, 0.3));
        let mut light = sun(true, filter);
        if let ObjectKind::Light(Light::Directional(l)) = &mut light.kind {
            l.shadow.light_size = 0.12;
        }
        s.add(light);
        s.add(floor(100.0));
        s.add(block(at, half));
        let px = hr.render_to_rgba(&mut s, &cam);
        widths.push(soft(&px, &cam, at, half));
    }
    eprintln!("edge pixels near and far: {widths:?}");
    let sum = |i: usize| widths[i][0] + widths[i][1];
    assert!(sum(0) < sum(1) && sum(1) < sum(2), "{widths:?}");
    assert!(widths[3][1] > 2 * widths[2][1], "{widths:?}");
    // Further out a filter of one width finds only more edge to soften.
    let spread = |i: usize| widths[i][1] as f32 / widths[i][0].max(1) as f32;
    assert!(spread(3) > 1.5 * spread(2), "{widths:?}");
}

/// One renderer drawing a scene with a virtual shadow, one without, and the
/// first again: the pages' pool is a layer the second draws an ordinary map
/// into.
#[test]
fn ordinary_shadows_and_virtual_ones_do_not_disturb_each_other() {
    let Some(mut hr) = renderer() else { return };
    let scene = |virtual_map: bool| {
        let mut s = Scene::new();
        s.add_light(AmbientLight::new(Color::WHITE, 0.3));
        s.add(sun(virtual_map, ShadowType::Pcf));
        s.add(floor(100.0));
        s.add(block(Vector3::ZERO, Vector3::new(0.5, 1.0, 0.5)));
        s
    };
    let cam = camera(Vector3::new(1.0, 5.0, 6.0), Vector3::ZERO);
    let (mut a, mut b) = (scene(true), scene(false));
    let want = [fresh(&mut a, &cam), fresh(&mut b, &cam)];
    for turn in 0..3 {
        same(
            &hr.render_to_rgba(&mut a, &cam),
            &want[0],
            &format!("virtual, turn {turn}"),
        );
        same(
            &hr.render_to_rgba(&mut b, &cam),
            &want[1],
            &format!("ordinary, turn {turn}"),
        );
        assert_eq!(hr.renderer().virtual_shadow_stats(), Default::default());
    }
    // Both kinds of light in one scene.
    let mut both = scene(true);
    both.add(sun(false, ShadowType::Pcf));
    let want = fresh(&mut both, &cam);
    same(&hr.render_to_rgba(&mut both, &cam), &want, "both kinds");
}

/// A `ShaderMaterial` cannot read the pages: it gets the light's ordinary
/// shadow, while what stands beside it gets the virtual one.
#[test]
fn a_shader_material_reads_the_ordinary_shadow() {
    let Some(mut hr) = renderer() else { return };
    let mut s = Scene::new();
    s.add(sun(true, ShadowType::Pcf));
    let mut ground = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(8.0, 8.0),
        Material::Shader(ShaderMaterial::new(
            "@fragment\nfn fs_main(in: VsOut) -> @location(0) vec4<f32> {\n\
             let s = shadow_factor(in.world_pos, vec3<f32>(0.0, 1.0, 0.0));\n\
             return vec4<f32>(s, s, s, 1.0);\n}\n",
        )),
    ));
    ground.rotate_x(-std::f32::consts::FRAC_PI_2);
    s.add(ground);
    let (at, half) = (Vector3::ZERO, Vector3::new(0.5, 0.5, 0.5));
    s.add(block(at, half));
    let cam = camera(Vector3::new(0.5, 4.0, 4.0), Vector3::ZERO);
    let px = hr.render_to_rgba(&mut s, &cam);
    assert_eq!(hr.renderer().virtual_shadow_stats().lights, 1);
    let (mut dark, mut lit) = (0, 0);
    for y in (0..W).step_by(4) {
        for x in (0..W).step_by(4) {
            let answers = [-4.0, 0.0, 4.0].map(|d| {
                ground_at(&cam, x as f32 + d, y as f32 + d, at, half)
                    .filter(|p| p.x.abs() < 3.9 && p.z.abs() < 3.9)
                    .map(|p| blocked(p, at, half))
            });
            match answers {
                [Some(true), Some(true), Some(true)] => {
                    dark += 1;
                    assert!(red(&px, x, y) < 60, "({x}, {y}) is lit");
                }
                [Some(false), Some(false), Some(false)] => {
                    lit += (red(&px, x, y) > 200) as u32;
                }
                _ => {}
            }
        }
    }
    assert!(dark > 10 && lit > 300, "{dark} {lit}");
}

/// With `auto_update` off, a page is drawn when it is first needed and then
/// only when asked for.
#[test]
fn auto_update_off_keeps_the_pages_it_has() {
    let Some(mut hr) = renderer() else { return };
    let (mut s, ids) = town();
    let cam = town_camera(0.0);
    hr.renderer().shadow_map_mut().auto_update = false;
    let before = hr.render_to_rgba(&mut s, &cam);
    // Hidden, so that only its shadow is left to tell.
    s.get_mut(ids[3]).unwrap().visible = false;
    hr.render(&mut s, &cam);
    assert_eq!(hr.renderer().virtual_shadow_stats().drawn, 0);
    hr.renderer().shadow_map_mut().needs_update = true;
    let after = hr.render_to_rgba(&mut s, &cam);
    let stats = hr.renderer().virtual_shadow_stats();
    assert_eq!(stats.drawn, stats.needed);
    assert!(!hr.renderer().shadow_map().needs_update);
    assert!(before != after);
    same(&after, &fresh(&mut s, &cam), "asked to update");
}

/// A skinned caster redraws the pages its pose can reach, not every page: its
/// geometry's own bounds do not say where that is.
#[test]
fn an_animated_skin_draws_the_pages_round_it() {
    use threers::core::{Bone, Skeleton, SkinnedMesh};
    let Some(mut hr) = renderer() else { return };
    let (mut s, _) = town();
    let mut geom = BoxGeometry::new(0.4, 2.0, 0.4);
    let count = geom.get_attribute("position").unwrap().count();
    let upper: Vec<bool> = (0..count)
        .map(|i| geom.get_attribute("position").unwrap().array[i * 3 + 1] > 0.0)
        .collect();
    let pick = |bone: usize| {
        if bone == 0 {
            [1.0, 0.0, 0.0, 0.0]
        } else {
            [0.0, 1.0, 0.0, 0.0]
        }
    };
    geom.set_attribute(
        "joint",
        BufferAttribute::new((0..count).flat_map(|_| [0.0, 1.0, 0.0, 0.0]).collect(), 4),
    );
    geom.set_attribute(
        "weight",
        BufferAttribute::new(upper.iter().flat_map(|&u| pick(u as usize)).collect(), 4),
    );
    let bone = || Bone {
        node: ObjectId::default(),
        inverse_bind: Matrix4::identity(),
    };
    // The bones put it 3 in front of the houses, whatever its node says.
    let pose = |lean: f32| {
        vec![
            Matrix4::translation(Vector3::new(0.0, 1.0, 3.0)),
            Matrix4::translation(Vector3::new(lean, 1.0, 3.0)),
        ]
    };
    let mut skeleton = Skeleton::new(vec![bone(), bone()]);
    skeleton.bone_matrices = pose(0.0);
    let mut o = Object3D::skinned_mesh(SkinnedMesh::new(
        geom,
        Material::Lambert(LambertMaterial::new(Color::WHITE)),
        skeleton,
    ));
    o.position = Vector3::new(0.0, 0.0, 3.0);
    o.cast_shadow = true;
    let id = s.add(o);
    let cam = town_camera(0.0);
    let before = hr.render_to_rgba(&mut s, &cam);
    if let ObjectKind::SkinnedMesh(sm) = &mut s.get_mut(id).unwrap().kind {
        std::sync::Arc::make_mut(&mut sm.skeleton).bone_matrices = pose(0.5);
    }
    let after = hr.render_to_rgba(&mut s, &cam);
    let stats = hr.renderer().virtual_shadow_stats();
    assert!(stats.drawn > 0 && stats.drawn < stats.needed, "{stats:?}");
    assert!(before != after);
    same(&after, &redrawn(&mut hr, &mut s, &cam), "a posed skin");
    like_new(&after, &mut s, &cam, "a posed skin");
}

/// A caster drawn by its own vertex stage casts into the pages what that
/// draws, wherever it puts it.
#[test]
fn a_shader_with_a_vertex_stage_casts_what_it_draws() {
    let Some(mut hr) = renderer() else { return };
    let mut s = Scene::new();
    s.add_light(AmbientLight::new(Color::WHITE, 0.3));
    s.add(sun(true, ShadowType::Basic));
    s.add(floor(30.0));
    let mut sm = ShaderMaterial::new(
        "@fragment\nfn fs_main(in: VsOut) -> @location(0) vec4<f32> {\n\
         return vec4<f32>(0.0, 0.0, 1.0, 1.0);\n}\n",
    );
    sm.vertex = Some(
        "@vertex\nfn vs_custom(in: VsIn) -> VsOut {\n\
         var out = standard_vertex(in);\n\
         out.world_pos.x = out.world_pos.x + u_data.data[0].x;\n\
         out.clip_pos = frame.view_proj * vec4<f32>(out.world_pos, 1.0);\n\
         out.clip_zw = out.clip_pos.zw;\n\
         return out;\n}\n"
            .to_string(),
    );
    sm.shadow_vertex = true;
    sm.data = vec![[2.0, 0.0, 0.0, 0.0]];
    let mut o = Object3D::mesh(Mesh::new(
        BoxGeometry::new(1.0, 1.0, 1.0),
        Material::Shader(sm),
    ));
    // Its geometry stands two to the left of where it is drawn.
    o.position = Vector3::new(-2.0, 0.5, 0.0);
    o.cast_shadow = true;
    s.add(o);
    let (at, half) = (Vector3::ZERO, Vector3::new(0.5, 0.5, 0.5));
    let cam = camera(Vector3::new(0.5, 5.0, 6.0), Vector3::ZERO);
    let px = hr.render_to_rgba(&mut s, &cam);
    let lit = (0..W * W).map(|i| px[i as usize * 4]).max().unwrap();
    let (mut dark, mut wrong) = (0, 0);
    for y in (0..W).step_by(2) {
        for x in (0..W).step_by(2) {
            let n = [
                (0.0, 0.0),
                (2.0, 2.0),
                (-2.0, 2.0),
                (2.0, -2.0),
                (-2.0, -2.0),
            ]
            .map(|(dx, dy)| {
                ground_at(&cam, x as f32 + 0.5 + dx, y as f32 + 0.5 + dy, at, half)
                    .filter(|p| p.x.abs() < 14.0 && p.z.abs() < 14.0)
                    .map(|p| blocked(p, at, half))
            });
            let Some(want) = n[0] else { continue };
            if n.iter().all(|v| *v == Some(want)) {
                dark += want as u32;
                wrong += ((red(&px, x, y) < lit / 2 + 20) != want) as u32;
            }
        }
    }
    assert!(dark > 30, "{dark}");
    assert_eq!(wrong, 0);
}
