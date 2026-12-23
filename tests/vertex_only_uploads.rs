//! A geometry whose vertices change and whose index does not uploads its
//! vertices alone: `set_attribute` moves `BufferGeometry::index_version` no
//! further, and the renderer keeps the index buffer it has. Fur's shadow
//! casters and hair are rewritten on the CPU every frame and used to send
//! their unchanged triangles each time too.
//!
//! The picture must be the one a fresh upload of the same geometry gives, in
//! the full vertex layout and the compact one.
//!
//! Skipped when no GPU adapter is available.

use std::sync::Arc;

use threers::{
    BufferAttribute, BufferGeometry, Color, DirectionalLight, HeadlessRenderer, LambertMaterial,
    Material, Mesh, Object3D, ObjectId, ObjectKind, PerspectiveCamera, Scene, SphereGeometry,
    Vector3,
};

fn scene_of(g: BufferGeometry) -> (Scene, ObjectId) {
    let mut s = Scene::new();
    s.background = Color::from_hex(0x101418);
    s.add_light(
        DirectionalLight::new(Color::WHITE, 2.0).with_direction(Vector3::new(-0.5, -1.0, -0.3)),
    );
    let id = s.add(Object3D::mesh(Mesh::new(
        g,
        Material::Lambert(LambertMaterial::new(Color::from_hex(0xd4553c))),
    )));
    s.update_world();
    (s, id)
}

fn camera() -> PerspectiveCamera {
    let mut c = PerspectiveCamera::new(45.0, 1.0, 0.1, 50.0);
    c.position = Vector3::new(0.0, 1.0, 4.0);
    c.look_at(Vector3::ZERO);
    c
}

/// `g` squashed and leaned over by `t`: every vertex moves, none is added.
fn deformed(g: &BufferGeometry, t: f32) -> Vec<f32> {
    g.get_attribute("position")
        .unwrap()
        .array
        .chunks(3)
        .flat_map(|p| [p[0] * (1.0 + t) + p[1] * t, p[1] * (1.0 - 0.5 * t), p[2]])
        .collect()
}

fn geometry_of(s: &mut Scene, id: ObjectId) -> &mut BufferGeometry {
    match &mut s.arena.get_mut(id).unwrap().kind {
        ObjectKind::Mesh(m) => Arc::make_mut(&mut m.geometry),
        _ => unreachable!(),
    }
}

#[test]
fn only_the_vertices_are_uploaded_again() {
    for compact in [false, true] {
        let Ok(mut hr) = HeadlessRenderer::builder().size(96, 96).build() else {
            eprintln!("skipping: no GPU adapter");
            return;
        };
        let mut g = SphereGeometry::new(1.0, 32, 16);
        g.compact_vertices = compact;
        let (mut s, id) = scene_of(g.clone());
        let before = hr.render_to_rgba(&mut s, &camera());
        let swaps = hr.renderer().vertex_swaps();

        for (n, t) in [0.3, 0.6].into_iter().enumerate() {
            let moved = deformed(&g, t);
            geometry_of(&mut s, id)
                .set_attribute("position", BufferAttribute::new(moved.clone(), 3));
            let swapped = hr.render_to_rgba(&mut s, &camera());
            assert_eq!(
                hr.renderer().vertex_swaps(),
                swaps + n as u64 + 1,
                "compact {compact}: the vertices were not uploaded alone"
            );
            assert_eq!(hr.renderer().index_swaps(), 0);
            assert_ne!(swapped, before, "compact {compact}: nothing moved");

            // The same geometry uploaded whole, by a renderer of its own.
            let mut fresh = g.clone();
            fresh.set_attribute("position", BufferAttribute::new(moved, 3));
            let (mut other, _) = scene_of(fresh);
            let Ok(mut hr2) = HeadlessRenderer::builder().size(96, 96).build() else {
                return;
            };
            assert_eq!(
                hr2.render_to_rgba(&mut other, &camera()),
                swapped,
                "compact {compact}, {t}: differs from a whole upload"
            );
        }

        // A new index (or vertex count) is a whole upload again.
        let swaps = hr.renderer().vertex_swaps();
        let geom = geometry_of(&mut s, id);
        let index = geom.index.clone().unwrap();
        geom.set_index(index[..index.len() / 2].to_vec());
        let half = hr.render_to_rgba(&mut s, &camera());
        assert_eq!(hr.renderer().vertex_swaps(), swaps);
        let mut fresh = g.clone();
        fresh.set_attribute("position", BufferAttribute::new(deformed(&g, 0.6), 3));
        fresh.set_index(index[..index.len() / 2].to_vec());
        let (mut other, _) = scene_of(fresh);
        let Ok(mut hr2) = HeadlessRenderer::builder().size(96, 96).build() else {
            return;
        };
        assert_eq!(hr2.render_to_rgba(&mut other, &camera()), half);
    }
}
