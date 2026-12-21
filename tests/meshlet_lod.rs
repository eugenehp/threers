//! `MeshletLod`: a scene's mesh at the detail its distance needs. What is
//! chosen is checked against the error it promises, and the index-only upload
//! against a geometry made afresh.
#![cfg(feature = "meshlet")]

use std::sync::Arc;
use threers::core::BufferAttribute;
use threers::meshlet_lod::{BuildConfig, LodError, MeshletLod};
use threers::prelude::*;

/// Rolling ground, 48 units square.
fn ground() -> BufferGeometry {
    let n = 48u32;
    let height = |x: f32, z: f32| 2.0 * (x * 0.21).sin() * (z * 0.17).cos();
    let mut positions = Vec::new();
    let mut normals = Vec::new();
    let mut index = Vec::new();
    for j in 0..=n {
        for i in 0..=n {
            let (x, z) = (i as f32 - 24.0, j as f32 - 24.0);
            positions.extend([x, height(x, z), z]);
            let slope = |dx: f32, dz: f32| (height(x + dx, z + dz) - height(x - dx, z - dz)) * 50.0;
            let n = Vector3::new(-slope(0.01, 0.0), 1.0, -slope(0.0, 0.01)).normalize();
            normals.extend([n.x, n.y, n.z]);
        }
    }
    for j in 0..n {
        for i in 0..n {
            let a = j * (n + 1) + i;
            let b = a + n + 1;
            index.extend([a, b, a + 1, a + 1, b, b + 1]);
        }
    }
    let mut g = BufferGeometry::new();
    g.set_attribute("position", BufferAttribute::new(positions, 3));
    g.set_attribute("normal", BufferAttribute::new(normals, 3));
    g.set_index(index);
    g
}

fn scene_of(g: BufferGeometry) -> (Scene, ObjectId) {
    let mut s = Scene::new();
    s.add_light(
        DirectionalLight::new(Color::WHITE, 2.0).with_direction(Vector3::new(-0.5, -1.0, -0.3)),
    );
    let id = s.add(Object3D::mesh(Mesh::new(
        g,
        Material::Lambert(LambertMaterial::new(Color::WHITE)),
    )));
    s.update_world();
    (s, id)
}

fn camera(up: f32) -> PerspectiveCamera {
    let mut c = PerspectiveCamera::new(50.0, 1.0, 0.1, 5000.0);
    c.position = Vector3::new(0.0, up, up);
    c.look_at(Vector3::ZERO);
    c
}

fn index_of(s: &Scene, id: ObjectId) -> Vec<u32> {
    let ObjectKind::Mesh(m) = &s.arena.get(id).unwrap().kind else {
        unreachable!()
    };
    m.geometry.index.clone().unwrap()
}

#[test]
fn farther_is_coarser_and_a_still_camera_changes_nothing() {
    let g = ground();
    let mut lod = MeshletLod::build(&g, &BuildConfig::default()).unwrap();
    let (mut s, id) = scene_of(g);
    let mut last = usize::MAX;
    for up in [2.0, 100.0, 400.0, 1500.0] {
        assert!(lod.update(&mut s, id, &camera(up), 1080.0), "{up} up");
        assert!(
            !lod.update(&mut s, id, &camera(up), 1080.0),
            "{up} up, again"
        );
        assert_eq!(index_of(&s, id).len() / 3, lod.triangles());
        assert!(
            lod.triangles() < last,
            "{up} up: {} after {last}",
            lod.triangles()
        );
        last = lod.triangles();
    }
    assert!(last < 200, "{last} triangles for a speck");
    // With no error allowed, it is the mesh as it was.
    lod.threshold = 0.0;
    lod.update(&mut s, id, &camera(1500.0), 1080.0);
    assert_eq!(lod.triangles(), 48 * 48 * 2);
}

/// A mesh twice the size seen from twice as far is the same picture, so the
/// same choice: the object's scale is taken into account, and once only.
#[test]
fn scale_and_distance_cancel() {
    let g = ground();
    let built = MeshletLod::build(&g, &BuildConfig::default()).unwrap();
    let pick = |scale: f32, up: f32| {
        let (mut s, id) = scene_of(g.clone());
        s.get_mut(id).unwrap().scale = Vector3::new(scale, scale, scale);
        s.update_world();
        let mut lod = built.clone();
        lod.update(&mut s, id, &camera(up), 1080.0);
        index_of(&s, id)
    };
    let once = pick(1.0, 64.0);
    assert!(once.len() < 48 * 48 * 6);
    assert_eq!(pick(2.0, 128.0), once);
    assert_eq!(pick(0.5, 32.0), once);
    assert_ne!(pick(4.0, 64.0), once);
}

#[test]
fn a_shared_geometry_is_not_changed_for_the_others() {
    let shared = Arc::new(ground());
    let white = Arc::new(Material::Basic(BasicMaterial::new(Color::WHITE)));
    let mut s = Scene::new();
    let ids = [0, 1].map(|_| {
        s.add(Object3D::mesh(Mesh::from_arc(
            shared.clone(),
            white.clone(),
        )))
    });
    s.update_world();
    let mut lod = MeshletLod::build(&shared, &BuildConfig::default()).unwrap();
    lod.update(&mut s, ids[0], &camera(1500.0), 1080.0);
    assert!(index_of(&s, ids[0]).len() < 600);
    assert_eq!(index_of(&s, ids[1]).len(), 48 * 48 * 6);
}

#[test]
fn what_cannot_be_cut_up_is_refused() {
    let build = |g: &BufferGeometry| MeshletLod::build(g, &BuildConfig::default()).err();
    assert_eq!(build(&BufferGeometry::new()), Some(LodError::NoPositions));
    let mut grouped = ground();
    grouped.add_group(0, 30, 0);
    assert_eq!(build(&grouped), Some(LodError::Grouped));
    let mut ranged = ground();
    ranged.set_draw_range(0, 30);
    assert_eq!(build(&ranged), Some(LodError::Grouped));
}

/// Through the renderer: the vertices go up once, and what is drawn from the
/// swapped index is what a new geometry with that index draws.
#[test]
fn only_the_index_is_uploaded_again() {
    let Ok(mut hr) = HeadlessRenderer::builder().size(128, 128).build() else {
        eprintln!("skipping: no GPU adapter");
        return;
    };
    let g = ground();
    let mut lod = MeshletLod::build(&g, &BuildConfig::default()).unwrap();
    let (mut s, id) = scene_of(g.clone());
    let full = hr.render_to_rgba(&mut s, &camera(30.0));
    for (n, up) in [30.0, 60.0, 200.0].into_iter().enumerate() {
        let cam = camera(up);
        assert!(lod.update(&mut s, id, &cam, 128.0));
        let swapped = hr.render_to_rgba(&mut s, &cam);
        assert_eq!(hr.renderer().index_swaps(), n as u64 + 1);

        let mut fresh = g.clone();
        fresh.set_index(index_of(&s, id));
        let (mut other, _) = scene_of(fresh);
        assert_eq!(hr.render_to_rgba(&mut other, &cam), swapped, "{up} up");
        assert_eq!(hr.renderer().index_swaps(), n as u64 + 1);
        if n == 0 {
            let off = full
                .iter()
                .zip(&swapped)
                .filter(|(a, b)| a.abs_diff(**b) > 24)
                .count();
            assert!(
                off < full.len() / 50,
                "{off} of {} bytes differ visibly from the full mesh",
                full.len()
            );
        }
    }
}
