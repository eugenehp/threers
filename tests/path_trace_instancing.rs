//! Instancing in the path tracer: an `InstancedMesh` is traced as one
//! geometry and a transform a copy (a two-level BVH), not copied triangle for
//! triangle into the world.
//!
//! A field of spheres, instanced, must render as the same spheres added one
//! mesh each — same light, same shadows, same reflections — while the traced
//! scene holds one sphere's triangles instead of four hundred. Copies whose
//! material emits stay instances too: light sampling picks a copy and one of
//! its triangles, and they light the scene as copies added one by one do.
//!
//! CPU and GPU backends both.

use threers::lights::{DirectionalLight, Light};
use threers::prelude::*;
use threers::raytrace::{BackgroundMode, RaytraceRenderer, RaytraceScene, RaytraceSettings};

const N: u32 = 64;
const GRID: i32 = 20;

fn transforms() -> Vec<Matrix4> {
    let mut out = Vec::new();
    for i in 0..GRID {
        for j in 0..GRID {
            let s = 0.6 + 0.4 * (((i * 7 + j * 3) % 5) as f32 / 4.0);
            let q = Quaternion::from_axis_angle(Vector3::new(0.0, 1.0, 0.0), (i + j) as f32 * 0.3);
            out.push(Matrix4::compose(
                Vector3::new(
                    i as f32 - GRID as f32 / 2.0,
                    0.3 * s,
                    j as f32 - GRID as f32 / 2.0,
                ),
                q,
                Vector3::new(s, s * 0.8, s),
            ));
        }
    }
    out
}

fn ball_material() -> Material {
    StandardMaterial::new(Color::from_hex(0xb04030))
        .with_roughness(0.4)
        .with_metalness(0.0)
        .into()
}

fn scene(instanced: bool) -> Scene {
    let mut s = Scene::new();
    s.background = Color::from_hex(0x101820);
    let mut sun = DirectionalLight::new(Color::WHITE, 2.5);
    sun.direction = Vector3::new(-0.4, -1.0, -0.3).normalize();
    let mut l = Object3D::light(Light::Directional(sun));
    l.position = Vector3::new(4.0, 10.0, 3.0);
    s.add(l);
    s.add_light(AmbientLight::new(Color::WHITE, 0.2));
    let ball = SphereGeometry::new(0.3, 24, 12);
    if instanced {
        let mut im = InstancedMesh::new(ball, ball_material(), GRID as usize * GRID as usize);
        for (k, m) in transforms().into_iter().enumerate() {
            im.set_matrix_at(k, m);
        }
        s.add(Object3D::instanced_mesh(im));
    } else {
        let material = std::sync::Arc::new(ball_material());
        let geometry = std::sync::Arc::new(ball);
        for m in transforms() {
            let mut mesh = Mesh::new((*geometry).clone(), (*material).clone());
            mesh.geometry = geometry.clone();
            mesh.material = material.clone();
            let mut o = Object3D::mesh(mesh);
            let (p, q, sc) = m.decompose();
            o.position = p;
            o.quaternion = q;
            o.scale = sc;
            s.add(o);
        }
    }
    let mut floor = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(40.0, 40.0),
        StandardMaterial::new(Color::from_hex(0x9a9a9a))
            .with_roughness(0.3)
            .with_metalness(0.0)
            .into(),
    ));
    floor.rotate_x(-std::f32::consts::FRAC_PI_2);
    s.add(floor);
    s
}

fn camera() -> PerspectiveCamera {
    let mut c = PerspectiveCamera::new(45.0, 1.0, 0.1, 100.0);
    c.position = Vector3::new(0.0, 8.0, 14.0);
    c.look_at(Vector3::new(0.0, 0.0, 0.0));
    c
}

fn settings() -> RaytraceSettings {
    RaytraceSettings {
        samples_per_pixel: 16,
        max_bounces: 4,
        background: BackgroundMode::Color,
        adaptive_threshold: 0.0,
        denoise: false,
        ..Default::default()
    }
}

#[test]
fn instanced_spheres_are_stored_once() {
    let rt = RaytraceScene::build(&mut scene(true), &settings());
    let one_ball = 24 * 12 * 2;
    assert_eq!(rt.instances.len(), (GRID * GRID) as usize);
    assert_eq!(rt.blases.len(), 1);
    assert!(
        rt.tris.len() < 2 * one_ball,
        "{} triangles stored for {} instanced spheres",
        rt.tris.len(),
        GRID * GRID
    );
    let flat = RaytraceScene::build(&mut scene(false), &settings());
    assert!(flat.tris.len() > 300 * one_ball);
    assert!(flat.instances.is_empty());
}

fn check(make: impl Fn() -> RaytraceRenderer, backend: &str) {
    let mut a = make();
    a.set_settings(settings());
    let inst = a.render_to_hdr(&mut scene(true), &camera());
    let mut b = make();
    b.set_settings(settings());
    let flat = b.render_to_hdr(&mut scene(false), &camera());
    let (mut diff, mut total) = (0.0f64, 0.0f64);
    for (x, y) in inst.iter().zip(&flat) {
        diff += (x - y).abs() as f64;
        total += y.abs() as f64;
    }
    let rel = diff / total;
    eprintln!(
        "{backend}: instanced against one mesh a sphere: mean difference {:.4}",
        rel
    );
    // The same paths through the same geometry; what differs is the last
    // bits of each transformed vertex, which can move a sample's path.
    assert!(
        rel < 0.02,
        "{backend}: the instanced field renders {rel:.4} off the copied one"
    );
}

#[test]
fn instanced_spheres_render_as_copies_do() {
    check(|| RaytraceRenderer::new(N, N), "cpu");
    if threers::raytrace::gpu::GpuBackend::headless().is_ok() {
        check(
            || {
                RaytraceRenderer::with_backend(
                    N,
                    N,
                    Box::new(threers::raytrace::gpu::GpuBackend::headless().unwrap()),
                )
            },
            "gpu",
        );
    }
}

/// A lamp field: small panels and balls over a floor, the panels unlit and
/// tinted, the balls lit with `emissive`, at several scales — as instances, or as one mesh a lamp —
/// beside an instanced geometry that emits nothing.
fn lamps(instanced: bool) -> Scene {
    let mut s = Scene::new();
    s.background = Color::BLACK;
    let place = |k: usize| {
        let (i, j) = ((k % 4) as f32, (k / 4) as f32);
        // Sizes forty times apart in area, so that a copy given another's
        // probability gets the MIS weight far wrong.
        let sc = 0.3 + 0.8 * (k % 3) as f32;
        Matrix4::compose(
            Vector3::new(i * 1.6 - 2.4, 1.2 + 0.1 * j, j * 1.6 - 2.4),
            Quaternion::from_axis_angle(
                Vector3::new(1.0, 0.0, 0.0),
                std::f32::consts::FRAC_PI_2 + 0.2 * i,
            ),
            // Uniform: the copies' triangles keep their geometry's
            // proportions, so instanced and copied lamps pick alike.
            Vector3::new(sc, sc, sc),
        )
    };
    let tints: Vec<Color> = (0..16)
        .map(|k| Color::new(1.0, 0.3 + 0.7 * (k % 2) as f32, 0.2 + 0.2 * (k % 4) as f32))
        .collect();
    let materials: [Material; 2] = [
        Material::Basic(BasicMaterial::new(Color::new(2.0, 2.0, 2.0))),
        StandardMaterial::new(Color::BLACK)
            .with_emissive(Color::new(0.6, 0.8, 1.0), 3.0)
            .into(),
    ];
    // Panels, and balls whose triangles differ in size (the poles' are
    // small), so the pick inside a copy is weighted too.
    let shapes = [PlaneGeometry::new(0.6, 0.6), SphereGeometry::new(0.3, 8, 6)];
    for (m, material) in materials.iter().enumerate() {
        let panel = &shapes[m];
        let ks: Vec<usize> = (0..16).filter(|k| k % 2 == m).collect();
        if instanced {
            let mut im = InstancedMesh::new(panel.clone(), material.clone(), ks.len());
            for (n, &k) in ks.iter().enumerate() {
                im.set_matrix_at(n, place(k));
            }
            im.colors = ks.iter().map(|&k| tints[k]).collect();
            s.add(Object3D::instanced_mesh(im));
        } else {
            for &k in &ks {
                let mut g = panel.clone();
                // The instance tint is a vertex colour (three.js's
                // `instanceColor`): the same, one mesh a lamp.
                let n = g.get_attribute("position").unwrap().count();
                let c = tints[k];
                g.set_attribute(
                    "color",
                    threers::core::BufferAttribute::new([c.r, c.g, c.b].repeat(n), 3),
                );
                let mut o = Object3D::mesh(Mesh::new(g, material.clone()));
                let (p, q, sc) = place(k).decompose();
                o.position = p;
                o.quaternion = q;
                o.scale = sc;
                s.add(o);
            }
        }
    }
    // Instanced, emitting nothing: posts between the lamps.
    let mut posts = InstancedMesh::new(BoxGeometry::new(0.15, 0.8, 0.15), ball_material(), 4);
    for k in 0..4 {
        posts.set_matrix_at(
            k,
            Matrix4::translation(Vector3::new(k as f32 * 1.6 - 1.6, 0.4, 0.8)),
        );
    }
    s.add(Object3D::instanced_mesh(posts));
    let mut floor = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(20.0, 20.0),
        StandardMaterial::new(Color::from_hex(0xcccccc))
            .with_roughness(0.15)
            .with_metalness(0.0)
            .into(),
    ));
    // Glossy, so paths that hit a lamp by the BSDF carry much of the light.
    floor.rotate_x(-std::f32::consts::FRAC_PI_2);
    s.add(floor);
    s
}

/// Emitting instances stay instances: light sampling picks a copy, then one
/// of its geometry's triangles, so neither the geometry nor its emitters are
/// stored a copy.
#[test]
fn emitting_instances_stay_instanced() {
    let rt = RaytraceScene::build(&mut lamps(true), &settings());
    assert_eq!(rt.instances.len(), 16 + 4);
    assert_eq!(rt.blases.len(), 3);
    // An entry a lamp, and the panel's two triangles once for each of the
    // two lamp geometries; the posts give none.
    assert_eq!(rt.emissive.len(), 16);
    assert_eq!(rt.emissive.local.len(), 2 + 8 * 6 * 2 - 2 * 8);
    let flat_entries = 8 * 2 + 8 * (8 * 6 * 2 - 2 * 8);
    let flat = RaytraceScene::build(&mut lamps(false), &settings());
    assert_eq!(flat.emissive.len(), flat_entries);
    // Each copy's entries carry its area in the world: scale included.
    let total = |rt: &RaytraceScene| rt.emissive.tris.iter().map(|e| e.area).sum::<f32>();
    assert!(
        (total(&rt) - total(&flat)).abs() < 1e-3 * total(&flat),
        "{} vs {}",
        total(&rt),
        total(&flat)
    );
}

/// …and light the scene as the same lamps added one mesh each: by light
/// sampling, by paths that hit them, and with MIS between.
#[test]
fn emitting_instances_light_as_copies_do() {
    let mut cam = PerspectiveCamera::new(50.0, 1.0, 0.1, 100.0);
    cam.position = Vector3::new(0.0, 5.0, 7.0);
    cam.look_at(Vector3::new(0.0, 0.3, 0.0));
    // The global choice of emitter: with it the two scenes draw the same
    // lamps with the same numbers (below). The light tree groups a copy's
    // triangles under one leaf, so it agrees only on average —
    // `emitting_instances_light_as_copies_do_by_the_tree`.
    let run = |make: &dyn Fn() -> RaytraceRenderer, backend: &str| {
        let render = |instanced: bool| {
            let mut r = make();
            r.set_settings(RaytraceSettings {
                samples_per_pixel: 64,
                light_tree: false,
                ..settings()
            });
            r.render_to_hdr(&mut lamps(instanced), &cam)
        };
        let (inst, flat) = (render(true), render(false));
        let mean = |h: &[f32]| {
            let mut m = [0.0f64; 3];
            for p in h.chunks(4) {
                for c in 0..3 {
                    m[c] += p[c] as f64;
                }
            }
            m.map(|v| v / (h.len() / 4) as f64)
        };
        let (a, b) = (mean(&inst), mean(&flat));
        // Per pixel, smoothed over 4×4 blocks, so that noise averages out.
        let block = |h: &[f32], bx: u32, by: u32| {
            let mut t = 0.0f64;
            for y in by * 4..by * 4 + 4 {
                for x in bx * 4..bx * 4 + 4 {
                    let i = ((y * N + x) * 4) as usize;
                    t += (h[i] + h[i + 1] + h[i + 2]) as f64;
                }
            }
            t
        };
        let (mut diff, mut total) = (0.0, 0.0);
        for by in 0..N / 4 {
            for bx in 0..N / 4 {
                let (x, y) = (block(&inst, bx, by), block(&flat, bx, by));
                diff += (x - y).abs();
                total += y;
            }
        }
        eprintln!(
            "{backend}: mean {a:.4?} instanced, {b:.4?} one mesh a lamp; blocks differ {:.4}",
            diff / total
        );
        // The same entries in the same order, so the same random numbers pick
        // the same lamps: the two agree but for the last bits of transformed
        // vertices. A copy whose direct hits took another copy's probability
        // (a wrong MIS weight, which only biases) came out 0.45% off.
        for c in 0..3 {
            assert!(
                (a[c] - b[c]).abs() < 0.002 * b[c],
                "{backend}: channel {c}: {} instanced, {} copied",
                a[c],
                b[c]
            );
        }
        assert!(
            diff / total < 0.0015,
            "{backend}: the instanced lamps light {:.4} off the copied ones",
            diff / total
        );
    };
    run(&|| RaytraceRenderer::new(N, N), "cpu");
    if threers::raytrace::gpu::GpuBackend::headless().is_ok() {
        run(
            &|| {
                RaytraceRenderer::with_backend(
                    N,
                    N,
                    Box::new(threers::raytrace::gpu::GpuBackend::headless().unwrap()),
                )
            },
            "gpu",
        );
    }
}

/// `InstancedMesh::colors` tints each copy, as it does in the raster
/// renderer: a box twice, one tinted red and one blue, under a white sun —
/// traced as instances (lit), and copied out (unlit, which the path tracer
/// treats as an emitter of its own colour). As three.js has it, the tint is a
/// vertex colour: it multiplies the diffuse colour and an unlit colour, but
/// not a lit material's `emissive`.
#[test]
fn instance_colours_tint_each_copy() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Kind {
        Lit,
        Unlit,
        LitEmissive,
    }
    let tinted = |kind: Kind| {
        let mut s = Scene::new();
        s.background = Color::BLACK;
        let mut sun = DirectionalLight::new(Color::WHITE, 3.0);
        sun.direction = Vector3::new(0.0, -1.0, -0.5).normalize();
        let mut l = Object3D::light(Light::Directional(sun));
        l.position = Vector3::new(0.0, 10.0, 5.0);
        s.add(l);
        let m: Material = match kind {
            Kind::Unlit => Material::Basic(BasicMaterial::new(Color::new(0.8, 0.8, 0.8))),
            Kind::Lit => StandardMaterial::new(Color::WHITE)
                .with_roughness(1.0)
                .with_metalness(0.0)
                .into(),
            Kind::LitEmissive => StandardMaterial::new(Color::WHITE)
                .with_roughness(1.0)
                .with_metalness(0.0)
                .with_emissive(Color::WHITE, 0.5)
                .into(),
        };
        let mut im = InstancedMesh::new(BoxGeometry::new(1.0, 1.0, 1.0), m, 2);
        im.set_matrix_at(0, Matrix4::translation(Vector3::new(-1.0, 0.0, 0.0)));
        im.set_matrix_at(1, Matrix4::translation(Vector3::new(1.0, 0.0, 0.0)));
        im.colors = vec![Color::new(1.0, 0.1, 0.1), Color::new(0.1, 0.1, 1.0)];
        s.add(Object3D::instanced_mesh(im));
        s
    };
    let mut cam = PerspectiveCamera::new(40.0, 1.0, 0.1, 100.0);
    cam.position = Vector3::new(0.0, 2.0, 6.0);
    cam.look_at(Vector3::ZERO);
    let px = |hdr: &[f32], x: u32, y: u32| {
        let i = ((y * N + x) * 4) as usize;
        [hdr[i], hdr[i + 1], hdr[i + 2]]
    };
    let mut renderers: Vec<(&str, RaytraceRenderer)> = vec![("cpu", RaytraceRenderer::new(N, N))];
    if let Ok(b) = threers::raytrace::gpu::GpuBackend::headless() {
        renderers.push(("gpu", RaytraceRenderer::with_backend(N, N, Box::new(b))));
    }
    for (backend, mut r) in renderers {
        r.set_settings(settings());
        for kind in [Kind::Lit, Kind::Unlit, Kind::LitEmissive] {
            let hdr = r.render_to_hdr(&mut tinted(kind), &cam);
            // The boxes' fronts, left and right of centre.
            let (left, right) = (px(&hdr, N / 2 - 10, N / 2), px(&hdr, N / 2 + 10, N / 2));
            eprintln!("{backend} {kind:?}: left {left:?}, right {right:?}");
            assert!(
                left[0] > right[0] && right[2] > left[2],
                "{backend} {kind:?}: the copies are not tinted apart"
            );
            if kind == Kind::LitEmissive {
                // White emission on both, untinted, over the tinted diffuse.
                assert!(
                    left[2] > 0.45 && right[0] > 0.45,
                    "{backend}: the tint reached `emissive`"
                );
            } else {
                assert!(
                    left[0] > 3.0 * left[2],
                    "{backend} {kind:?}: the left copy is not red: {left:?}"
                );
                assert!(
                    right[2] > 3.0 * right[0],
                    "{backend} {kind:?}: the right copy is not blue: {right:?}"
                );
            }
        }
    }
}

/// An unlit emitter's light carries its vertex colour whichever way a path
/// finds it: a red-tinted panel over a white floor lights the floor red
/// (light sampling used to send white light from it, which the paths that hit
/// it directly did not, and the two estimates disagreed).
#[test]
fn a_tinted_unlit_emitter_lights_in_its_tint() {
    let mut s = Scene::new();
    s.background = Color::BLACK;
    let mut panel = PlaneGeometry::new(2.0, 2.0);
    let n = panel.get_attribute("position").unwrap().count();
    panel.set_attribute(
        "color",
        threers::core::BufferAttribute::new([1.0, 0.1, 0.1].repeat(n), 3),
    );
    let mut lamp = Object3D::mesh(Mesh::new(
        panel,
        Material::Basic(BasicMaterial::new(Color::WHITE)),
    ));
    lamp.rotate_x(std::f32::consts::FRAC_PI_2);
    lamp.position = Vector3::new(0.0, 1.5, 0.0);
    s.add(lamp);
    let mut floor = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(10.0, 10.0),
        StandardMaterial::new(Color::WHITE)
            .with_roughness(1.0)
            .with_metalness(0.0)
            .into(),
    ));
    floor.rotate_x(-std::f32::consts::FRAC_PI_2);
    s.add(floor);
    let mut cam = PerspectiveCamera::new(40.0, 1.0, 0.1, 100.0);
    cam.position = Vector3::new(0.0, 0.6, 5.0);
    cam.look_at(Vector3::new(0.0, 0.0, 0.0));
    let mut renderers: Vec<(&str, RaytraceRenderer)> = vec![("cpu", RaytraceRenderer::new(N, N))];
    if let Ok(b) = threers::raytrace::gpu::GpuBackend::headless() {
        renderers.push(("gpu", RaytraceRenderer::with_backend(N, N, Box::new(b))));
    }
    for (backend, mut r) in renderers {
        r.set_settings(settings());
        let hdr = r.render_to_hdr(&mut s, &cam);
        // The floor, below the panel.
        let i = (((N * 3 / 4) * N + N / 2) * 4) as usize;
        let p = [hdr[i], hdr[i + 1], hdr[i + 2]];
        eprintln!("{backend}: floor under a red panel {p:?}");
        assert!(p[0] > 0.01, "{backend}: the panel does not light the floor");
        assert!(
            p[0] > 5.0 * p[2],
            "{backend}: the panel's light is not red: {p:?}"
        );
    }
}

/// The same with the light tree, which groups a copy's emitters under one
/// leaf and the copied lamps' triangles each under its own: different
/// choices, so the two agree as converged images do. A copy hit by a BSDF
/// ray takes its probability from its entry's leaf and its share within it.
#[test]
fn emitting_instances_light_as_copies_do_by_the_tree() {
    let mut cam = PerspectiveCamera::new(50.0, 1.0, 0.1, 100.0);
    cam.position = Vector3::new(0.0, 5.0, 7.0);
    cam.look_at(Vector3::new(0.0, 0.3, 0.0));
    let spp = 1024;
    let run = |make: &dyn Fn() -> RaytraceRenderer, backend: &str| {
        let render = |instanced: bool| {
            let mut r = make();
            r.set_settings(RaytraceSettings {
                samples_per_pixel: spp,
                light_tree: true,
                ..settings()
            });
            r.render_to_hdr(&mut lamps(instanced), &cam)
        };
        let (inst, flat) = (render(true), render(false));
        let mean = |h: &[f32]| {
            let mut m = [0.0f64; 3];
            for p in h.chunks(4) {
                for c in 0..3 {
                    m[c] += p[c] as f64;
                }
            }
            m.map(|v| v / (h.len() / 4) as f64)
        };
        let (a, b) = (mean(&inst), mean(&flat));
        eprintln!("{backend}, tree: mean {a:.4?} instanced, {b:.4?} one mesh a lamp");
        // 0.1 % apart at 1024 and 4096 samples; the wrong-copy MIS weight
        // this guards against was 0.45 %.
        for c in 0..3 {
            assert!(
                (a[c] - b[c]).abs() < 0.0025 * b[c],
                "{backend}: channel {c}: {} instanced, {} copied",
                a[c],
                b[c]
            );
        }
    };
    run(&|| RaytraceRenderer::new(N, N), "cpu");
    if threers::raytrace::gpu::GpuBackend::headless().is_ok() {
        run(
            &|| {
                RaytraceRenderer::with_backend(
                    N,
                    N,
                    Box::new(threers::raytrace::gpu::GpuBackend::headless().unwrap()),
                )
            },
            "gpu",
        );
    }
}
