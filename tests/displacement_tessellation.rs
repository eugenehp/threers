//! Displacement finer than the mesh (`RaytraceSettings::displacement_edge`,
//! `geometries::tessellate_for_displacement`).
//!
//! A two-triangle plane carries a height map with a raised disc in the middle.
//! Its four corners sit on the black field, so displacing the mesh's own
//! vertices moves nothing. Tessellated, the disc must stand up where the map
//! says, to the height it says: rays cast straight down through the flattened
//! scene land at the height map's height, inside the disc and outside it,
//! away from its edge.

use std::sync::Arc;
use threers::prelude::*;
use threers::raytrace::{RaytraceScene, RaytraceSettings};
use threers::textures::{Texture, TextureFormat};

const HEIGHT: f32 = 0.3;
const R: f32 = 0.25; // disc radius in UV

fn height_map() -> Arc<Texture> {
    let s = 128u32;
    let data = (0..s * s)
        .flat_map(|i| {
            let (u, v) = (
                (i % s) as f32 / s as f32 - 0.5,
                (i / s) as f32 / s as f32 - 0.5,
            );
            let x = if (u * u + v * v).sqrt() < R { 255 } else { 0 };
            [x, x, x, 255]
        })
        .collect();
    Arc::new(Texture::new(s, s, TextureFormat::Rgba8Unorm, data))
}

fn scene() -> Scene {
    let mut s = Scene::new();
    let mut m = StandardMaterial::new(Color::WHITE);
    m.displacement_map = Some(height_map());
    m.displacement_scale = HEIGHT;
    // A plane in XY facing +Z, laid flat facing +Y.
    let mut plane = Object3D::mesh(Mesh::new(PlaneGeometry::new(2.0, 2.0), m.into()));
    plane.rotate_x(-std::f32::consts::FRAC_PI_2);
    s.add(plane);
    s
}

/// The height straight down at `(x, z)`, if the ray hits.
fn height_at(rt: &RaytraceScene, x: f32, z: f32) -> Option<f32> {
    let o = Vector3::new(x, 5.0, z);
    rt.bvh
        .intersect(
            &rt.tris,
            o,
            Vector3::new(0.0, -1.0, 0.0),
            1e-4,
            f32::INFINITY,
        )
        .map(|h| 5.0 - h.t)
}

#[test]
fn tessellated_displacement_raises_what_the_map_raises() {
    let flat = RaytraceScene::build(&mut scene(), &RaytraceSettings::default());
    let dense = RaytraceScene::build(
        &mut scene(),
        &RaytraceSettings {
            displacement_edge: 0.01,
            ..Default::default()
        },
    );
    assert_eq!(flat.tris.len(), 2);
    assert!(
        dense.tris.len() > 1000,
        "only {} triangles",
        dense.tris.len()
    );

    // The plane spans x, z in [-1, 1]; UV (u, v) maps to x = 2u - 1 and,
    // laid flat, z = 1 - 2v. The disc is r < 2R = 0.5 in world units.
    let mut checked = 0;
    for i in 0..41 {
        for j in 0..41 {
            let (x, z) = (-0.95 + 1.9 * i as f32 / 40.0, -0.95 + 1.9 * j as f32 / 40.0);
            let r = (x * x + z * z).sqrt();
            if (r - 2.0 * R).abs() < 0.08 {
                continue; // the step itself
            }
            let want = if r < 2.0 * R { HEIGHT } else { 0.0 };
            let got = height_at(&dense, x, z).expect("a ray straight down misses the plane");
            assert!(
                (got - want).abs() < 0.01,
                "at ({x:.2}, {z:.2}) the surface is at {got:.3}, the map says {want}"
            );
            let untessellated = height_at(&flat, x, z).unwrap();
            assert!(
                untessellated.abs() < 1e-4,
                "the bare mesh moved ({untessellated})"
            );
            checked += 1;
        }
    }
    assert!(checked > 1000);
    // The material does not displace the displaced geometry a second time.
    let top = height_at(&dense, 0.0, 0.0).unwrap();
    assert!((top - HEIGHT).abs() < 0.01, "the disc's top is at {top}");
}

#[test]
fn the_raster_path_gets_the_same_detail_from_the_same_function() {
    // What `tessellate_for_displacement` returns is undisplaced: the
    // material's map moves it in the vertex shader, as for any geometry.
    let dense = threers::geometries::tessellate_for_displacement(
        &PlaneGeometry::new(2.0, 2.0),
        &height_map(),
        &threers::geometries::TessellateOptions {
            max_edge: 0.08,
            tolerance: 0.0025,
            scale: HEIGHT,
            ..Default::default()
        },
    );
    let pos = &dense.get_attribute("position").unwrap().array;
    assert!(
        pos.chunks(3).all(|p| p[2].abs() < 1e-6),
        "tessellation displaced the plane"
    );
    assert!(dense.index.as_ref().unwrap().len() / 3 > 1000);
}

/// In the raster renderer, moving the vertices leaves the normals flat, so a
/// slope in the height map does not change the shading; `bake_displacement`
/// puts the relief into the geometry with its own normals, and then it does.
/// A plane with a ramp across its middle third, lit from the side the ramp
/// faces away from: baked, the ramp is darker than the flats either side;
/// displaced in the vertex shader, the same.
#[test]
fn baked_displacement_shades_the_relief_in_the_raster_renderer() {
    let Ok(mut hr) = HeadlessRenderer::builder().size(96, 96).build() else {
        eprintln!("skipping: no GPU adapter");
        return;
    };
    let s = 128u32;
    let ramp: Vec<u8> = (0..s * s)
        .flat_map(|i| {
            let u = (i % s) as f32 / s as f32;
            let h = ((u - 1.0 / 3.0) * 3.0).clamp(0.0, 1.0);
            let b = (h * 255.0) as u8;
            [b, b, b, 255]
        })
        .collect();
    let map = Arc::new(Texture::new(s, s, TextureFormat::Rgba8Unorm, ramp));
    let options = threers::geometries::TessellateOptions {
        max_edge: 0.05,
        ..Default::default()
    };
    let render = |hr: &mut HeadlessRenderer, bake: bool| {
        let mut sc = Scene::new();
        sc.background = Color::BLACK;
        let mut sun = threers::lights::DirectionalLight::new(Color::WHITE, 2.0);
        sun.direction = Vector3::new(-1.0, -0.6, 0.0).normalize();
        let mut l = Object3D::light(threers::lights::Light::Directional(sun));
        // From +X, low: the ramp rises towards +X, so it faces away.
        l.position = Vector3::new(5.0, 3.0, 0.0);
        sc.add(l);
        let mut m = StandardMaterial::new(Color::WHITE)
            .with_roughness(1.0)
            .with_metalness(0.0);
        m.displacement_map = Some(map.clone());
        m.displacement_scale = 0.6;
        let dense = threers::geometries::tessellate_for_displacement(
            &PlaneGeometry::new(2.0, 2.0),
            &map,
            &options,
        );
        let mut mesh = Mesh::new(dense, m.into());
        if bake {
            assert!(threers::geometries::bake_displacement(&mut mesh, &options));
        }
        let mut plane = Object3D::mesh(mesh);
        plane.rotate_x(-std::f32::consts::FRAC_PI_2);
        sc.add(plane);
        let mut cam = PerspectiveCamera::new(30.0, 1.0, 0.1, 100.0);
        cam.position = Vector3::new(0.0, 6.0, 0.001);
        cam.look_at(Vector3::ZERO);
        hr.render_to_rgba(&mut sc, &cam)
    };
    let mean = |px: &[u8], x0: usize, x1: usize| {
        let (mut s, mut n) = (0.0, 0.0);
        for y in 40..56 {
            for x in x0..x1 {
                s += px[(y * 96 + x) * 4] as f32;
                n += 1.0;
            }
        }
        s / n
    };
    for bake in [false, true] {
        let px = render(&mut hr, bake);
        // The plane spans about x 24..72 at this distance; thirds of it.
        let (left, ramp, right) = (mean(&px, 28, 36), mean(&px, 44, 52), mean(&px, 60, 68));
        eprintln!("baked {bake}: left {left:.1}, ramp {ramp:.1}, right {right:.1}");
        assert!(left > 20.0, "the plane is not lit");
        if bake {
            assert!(
                ramp < 0.5 * left.min(right),
                "the ramp is not shaded darker"
            );
        } else {
            assert!(
                (ramp - left).abs() < 0.1 * left,
                "flat normals should shade the ramp like the flats"
            );
        }
    }
}

/// An instanced displaced mesh stays instanced: displacement is in the
/// geometry's space, so every copy's surface is the same, and the geometry is
/// tessellated once — for the copy stretched most, so the edge target holds
/// on each — where it used to be tessellated and stored a copy. Each copy's
/// disc stands at the map's height times its scale.
#[test]
fn instanced_displacement_is_tessellated_once() {
    use threers::core::InstancedMesh;
    use threers::math::{Matrix4, Quaternion};
    let scales = [1.0f32, 0.5, 1.5];
    let centres = [-3.0f32, 0.0, 3.0];
    let mut s = Scene::new();
    let mut m = StandardMaterial::new(Color::WHITE);
    m.displacement_map = Some(height_map());
    m.displacement_scale = HEIGHT;
    let mut im = InstancedMesh::new(PlaneGeometry::new(2.0, 2.0), m.into(), 3);
    let flat =
        Quaternion::from_axis_angle(Vector3::new(1.0, 0.0, 0.0), -std::f32::consts::FRAC_PI_2);
    for k in 0..3 {
        let sc = scales[k];
        im.set_matrix_at(
            k,
            Matrix4::compose(
                Vector3::new(centres[k], 0.0, 0.0),
                flat,
                Vector3::new(sc, sc, sc),
            ),
        );
    }
    s.add(Object3D::instanced_mesh(im));
    let settings = RaytraceSettings {
        displacement_edge: 0.02,
        ..Default::default()
    };
    let rt = RaytraceScene::build(&mut s, &settings);
    assert_eq!(
        rt.instances.len(),
        3,
        "the displaced copies were copied out"
    );
    assert_eq!(rt.blases.len(), 1);
    let one = RaytraceScene::build(&mut scene(), &settings).tris.len();
    // Once, at the finest copy's (×1.5) need: about 1.5² of the unit plate's.
    assert!(
        rt.tris.len() < 4 * one,
        "{} triangles stored, {one} for one plate",
        rt.tris.len()
    );
    assert!(
        rt.tris.len() > one,
        "the largest copy is no finer than a unit plate"
    );

    let down = |x: f32, z: f32| {
        rt.intersect(
            Vector3::new(x, 5.0, z),
            Vector3::new(0.0, -1.0, 0.0),
            1e-4,
            f32::INFINITY,
        )
        .map(|h| 5.0 - h.t)
    };
    for k in 0..3 {
        let (c, sc) = (centres[k], scales[k]);
        let top = down(c, 0.0).expect("missed the copy");
        let rim = down(c + 0.9 * sc, 0.0).expect("missed the copy's rim");
        eprintln!("copy ×{sc}: disc top {top:.3}, rim {rim:.3}");
        assert!(
            (top - HEIGHT * sc).abs() < 0.01 * sc.max(1.0),
            "copy ×{sc}: the disc stands at {top}"
        );
        assert!(
            rim.abs() < 0.01,
            "copy ×{sc}: the field around the disc is at {rim}"
        );
    }
}

/// Diced by the view (`RaytraceSettings::dicing_rate`): the disc stands up
/// as with a fixed edge length, the triangles near the camera are about the
/// rate in pixels and those far off much bigger in the world, a closer
/// camera gets more of them, and moving the camera re-dices.
#[test]
fn view_dicing_follows_the_camera() {
    let settings = RaytraceSettings {
        dicing_rate: 2.0,
        ..Default::default()
    };
    let cam_at = |d: f32| {
        let mut c = PerspectiveCamera::new(40.0, 1.0, 0.01, 100.0);
        c.position = Vector3::new(0.0, 0.6 * d, 1.6 * d);
        c.look_at(Vector3::ZERO);
        c
    };
    let build = |d: f32| {
        let cam = cam_at(d);
        RaytraceScene::build_for_view(
            &mut scene(),
            &settings,
            Layers::default(),
            Some(&cam),
            Some(256),
        )
    };
    let (near, far) = (build(1.0), build(3.0));
    eprintln!(
        "diced at 2 px on a 256-px image: {} triangles near, {} far",
        near.tris.len(),
        far.tris.len()
    );
    assert!(
        near.tris.len() > 2000 && near.tris.len() > 3 * far.tris.len(),
        "{} near vs {} far",
        near.tris.len(),
        far.tris.len()
    );

    // The disc is up where the map says.
    for (x, z, want) in [
        (0.0, 0.0, HEIGHT),
        (0.2, -0.1, HEIGHT),
        (0.8, 0.8, 0.0),
        (-0.85, 0.3, 0.0),
    ] {
        let got = height_at(&near, x, z).unwrap();
        assert!((got - want).abs() < 0.01, "at ({x}, {z}): {got}");
    }

    // Edges near the camera (the plane's +z edge) are short; far ones long.
    let mean_edge = |rt: &RaytraceScene, zlo: f32, zhi: f32| {
        let (mut s, mut n) = (0.0f32, 0);
        for t in &rt.tris {
            let c = (t[0] + t[1] + t[2]) * (1.0 / 3.0);
            if c.z > zlo && c.z < zhi {
                s += (t[0] - t[1]).length();
                n += 1;
            }
        }
        s / n.max(1) as f32
    };
    let (front, back) = (mean_edge(&near, 0.7, 1.0), mean_edge(&near, -1.0, -0.7));
    assert!(
        back > 1.3 * front,
        "edges {front} near the camera, {back} far from it"
    );

    // Rendered: the scene says it depends on the camera, so moving the
    // camera re-dices it.
    let mut r = threers::raytrace::RaytraceRenderer::new(64, 64);
    r.set_settings(RaytraceSettings {
        samples_per_pixel: 1,
        ..settings.clone()
    });
    r.render(&mut scene(), &cam_at(1.0)).unwrap();
    let n1 = r.traced_scene().unwrap().tris.len();
    r.render(&mut scene(), &cam_at(3.0)).unwrap();
    let n3 = r.traced_scene().unwrap().tris.len();
    assert!(n1 > 2 * n3, "re-diced: {n1} then {n3}");
}
