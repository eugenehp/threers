//! `BufferGeometry::compact_vertices`: a mesh uploaded at 36 bytes a vertex
//! instead of 64 draws as the full layout does. Normals are `snorm16` and
//! colours `unorm8`, so the images match to within a little quantisation, not
//! byte for byte.
//!
//! One scene, every pipeline family a mesh reaches: lit Standard with
//! shadows cast and received, vertex colours on Basic, a ShaderMaterial,
//! points, MSAA on and off. Rendered with every geometry compact and with
//! none, and compared.
//!
//! Skipped when no GPU adapter is available.

use std::sync::Arc;

use threers::{
    BasicMaterial, BoxGeometry, BufferAttribute, BufferGeometry, Color, DirectionalLight,
    HeadlessRenderer, Material, Mesh, Object3D, ObjectKind, PerspectiveCamera, PlaneGeometry,
    Points, PointsMaterial, RenderBackend, Scene, ShaderMaterial, SphereGeometry, StandardMaterial,
    Vector3,
};

const N: u32 = 96;

fn renderer(msaa: u32) -> Option<HeadlessRenderer> {
    match HeadlessRenderer::builder()
        .size(N, N)
        .backend(RenderBackend::Wgpu)
        .build()
    {
        Ok(mut r) => {
            r.set_msaa(msaa);
            Some(r)
        }
        Err(e) => {
            eprintln!("skipping: {e}");
            None
        }
    }
}

fn scene(compact: bool) -> Scene {
    let mut s = Scene::new();
    s.background = Color::from_hex(0x101418);
    let mut sun = DirectionalLight::new(Color::WHITE, 2.5);
    sun.direction = Vector3::new(-0.3, -1.0, -0.5).normalize();
    sun.cast_shadow = true;
    sun.shadow.map_size = 1024;
    sun.shadow.camera_size = 12.0;
    s.add_light(sun);
    s.add_light(threers::lights::AmbientLight::new(Color::WHITE, 0.3));

    let mut floor_mat = StandardMaterial::new(Color::from_hex(0xb0b0b0));
    floor_mat.roughness = 0.9;
    let mut floor = Object3D::mesh(Mesh::new(PlaneGeometry::new(10.0, 10.0), floor_mat.into()));
    floor.rotate_x(-std::f32::consts::FRAC_PI_2);
    floor.position = Vector3::new(0.0, -1.0, 0.0);
    floor.receive_shadow = true;
    s.add(floor);

    let mut ball_mat = StandardMaterial::new(Color::from_hex(0xd4553c));
    ball_mat.roughness = 0.35;
    ball_mat.metalness = 0.2;
    let mut ball = Object3D::mesh(Mesh::new(SphereGeometry::new(0.8, 48, 24), ball_mat.into()));
    ball.position = Vector3::new(-0.9, 0.0, 0.0);
    ball.cast_shadow = true;
    s.add(ball);

    // vertex colours on a basic material
    let mut cube = BoxGeometry::new(0.9, 0.9, 0.9);
    let n = cube.get_attribute("position").unwrap().count();
    let colors: Vec<f32> = (0..n)
        .flat_map(|i| [(i % 3) as f32 / 2.0, 0.6, 1.0 - (i % 5) as f32 / 4.0])
        .collect();
    cube.set_attribute("color", BufferAttribute::new(colors, 3));
    // the colour attribute is drawn wherever the geometry has one
    let basic = BasicMaterial::new(Color::WHITE);
    let mut c = Object3D::mesh(Mesh::new(cube, basic.into()));
    c.position = Vector3::new(0.9, -0.3, 0.4);
    c.cast_shadow = true;
    s.add(c);

    // a shader material: normal as colour
    let fragment = "@fragment fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
        return vec4<f32>(normalize(in.world_normal) * 0.5 + 0.5, 1.0);
    }";
    let mut sm = Object3D::mesh(Mesh::new(
        SphereGeometry::new(0.4, 24, 12),
        Material::Shader(ShaderMaterial::new(fragment)),
    ));
    sm.position = Vector3::new(0.6, 0.7, -0.6);
    s.add(sm);

    // points
    let mut pg = BufferGeometry::new();
    pg.set_attribute(
        "position",
        BufferAttribute::new(vec![-1.6, 1.0, 0.0, 1.6, 1.0, 0.0], 3),
    );
    let mut pm = PointsMaterial::new(Color::from_hex(0x00ff88), 8.0);
    pm.size_attenuation = false;
    s.add(Object3D::points(Points::new(pg, Material::Points(pm))));

    let ids: Vec<_> = s.arena.nodes.keys().collect();
    for id in ids {
        let o = s.arena.get_mut(id).unwrap();
        let g = match &mut o.kind {
            ObjectKind::Mesh(m) => &mut m.geometry,
            ObjectKind::Points(p) => &mut p.geometry,
            _ => continue,
        };
        Arc::make_mut(g).compact_vertices = compact;
    }
    s
}

fn camera() -> PerspectiveCamera {
    let mut c = PerspectiveCamera::new(45.0, 1.0, 0.1, 50.0);
    c.position = Vector3::new(0.0, 1.6, 5.0);
    c.look_at(Vector3::ZERO);
    c
}

#[test]
fn compact_vertices_draw_as_the_full_layout() {
    for msaa in [1, 4] {
        let Some(mut hr) = renderer(msaa) else { return };
        let full = hr.render_to_rgba(&mut scene(false), &camera());
        let Some(mut hr) = renderer(msaa) else { return };
        let compact = hr.render_to_rgba(&mut scene(true), &camera());
        let empty = {
            let Some(mut hr) = renderer(msaa) else { return };
            let mut s = Scene::new();
            s.background = Color::from_hex(0x101418);
            hr.render_to_rgba(&mut s, &camera())
        };
        let drawn = compact.iter().zip(&empty).filter(|(a, b)| a != b).count();
        assert!(
            drawn > (N * N) as usize,
            "msaa {msaa}: the compact scene drew almost nothing ({drawn})"
        );
        let mut worst = 0u8;
        let mut sum = 0u64;
        for (a, b) in full.iter().zip(&compact) {
            let d = a.abs_diff(*b);
            worst = worst.max(d);
            sum += d as u64;
        }
        let mean = sum as f64 / full.len() as f64;
        eprintln!("msaa {msaa}: {drawn} channels drawn, mean difference {mean:.4}, worst {worst}");
        assert!(mean < 0.5, "msaa {msaa}: mean difference {mean:.3}");
        assert!(worst <= 24, "msaa {msaa}: worst channel difference {worst}");
    }
}

/// The vertex buffer really is 36 bytes a vertex.
#[test]
fn compact_vertex_buffers_are_36_bytes_a_vertex() {
    let Some(mut hr) = renderer(1) else { return };
    let mut s = scene(true);
    hr.render_to_rgba(&mut s, &camera());
    let mut checked = 0;
    for (_, o) in s.arena.nodes.iter() {
        if let ObjectKind::Mesh(m) = &o.kind {
            let n = m.geometry.get_attribute("position").unwrap().count() as u64;
            let size = hr
                .renderer()
                .vertex_buffer(&m.geometry)
                .expect("uploaded")
                .size();
            assert!(
                size >= n * 36 && size < n * 64,
                "{n} vertices in {size} bytes"
            );
            checked += 1;
        }
    }
    assert!(checked >= 3);
}
