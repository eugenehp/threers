use super::*;
use crate::core::BufferAttribute;
use crate::geometries::{PlaneGeometry, SphereGeometry};

/// A mesh of triangles from corners, three a triangle.
fn soup(corners: &[[f32; 3]]) -> BufferGeometry {
    let mut g = BufferGeometry::new();
    g.set_attribute("position", BufferAttribute::new(corners.concat(), 3));
    g
}

fn moved(mut g: BufferGeometry, f: impl Fn(Vector3) -> Vector3) -> BufferGeometry {
    let p = g.get_attribute("position").unwrap().clone();
    let out: Vec<f32> = p
        .array
        .as_chunks::<3>()
        .0
        .iter()
        .flat_map(|c| f(Vector3::new(c[0], c[1], c[2])).to_array())
        .collect();
    g.set_attribute("position", BufferAttribute::new(out, 3));
    g
}

#[test]
fn a_tilted_plane_bakes_its_tilt_in_tangent_space() {
    let low = PlaneGeometry::new(2.0, 2.0);
    let angle = 0.3f32;
    // Turned about x: its normal goes from +z towards −y.
    let high = moved(PlaneGeometry::new(6.0, 6.0), |p| {
        Vector3::new(p.x, p.y * angle.cos(), p.y * angle.sin())
    });
    let mut high = high;
    high.set_attribute("normal", BufferAttribute::new(Vec::new(), 3));
    let baker = Baker::new(&low, &BakeOptions::new(32, 32).distance(2.0)).unwrap();
    assert_eq!(baker.covered(), 32 * 32);
    let onto = baker.project(&high).unwrap();
    assert_eq!(onto.found(), 32 * 32);
    let map = onto.normals();
    // The plane's tangent is +x (u) and its bitangent +y (v).
    let want = [0.5, 0.5 - 0.5 * angle.sin(), 0.5 + 0.5 * angle.cos()];
    for p in &map.data {
        for k in 0..3 {
            assert!((p[k] - want[k]).abs() < 1e-4, "{p:?} against {want:?}");
        }
    }
    let bytes = map.to_texture();
    assert_eq!(bytes.data.len(), 32 * 32 * 4);
    assert_eq!(bytes.data[2], ((want[2] * 255.0) + 0.5) as u8);
}

#[test]
fn tangent_normals_put_back_are_the_object_normals() {
    let low = SphereGeometry::new(1.0, 10, 6);
    let high = SphereGeometry::new(1.02, 64, 40);
    let baker = Baker::new(&low, &BakeOptions::new(48, 48).margin(0)).unwrap();
    let onto = baker.project(&high).unwrap();
    assert!(onto.found() * 10 > baker.covered() * 9);
    let (tangent, object) = (onto.normals(), onto.object_normals());
    let mut checked = 0;
    for p in &baker.places {
        let i = p.texel as usize;
        if !tangent.covered[i] {
            continue;
        }
        let t = tangent.data[i].map(|v| v * 2.0 - 1.0);
        let o = object.data[i].map(|v| v * 2.0 - 1.0);
        let across = p.normal.cross(p.tangent) * p.sign;
        let back = p.tangent * t[0] + across * t[1] + p.normal * t[2];
        assert!(back.distance_to(Vector3::new(o[0], o[1], o[2])) < 1e-3);
        // And the ball's normal is the way out from its middle.
        let out = (p.at + p.normal * 0.0).normalize();
        assert!(back.dot(out) > 0.97, "{back:?} at {out:?}");
        checked += 1;
    }
    assert!(checked > 500);
}

#[test]
fn half_the_sky_is_hidden_at_the_foot_of_a_wall() {
    let low = PlaneGeometry::new(2.0, 2.0);
    // The floor, and a wall on x = 0 one high and far wider than it.
    let (f, w) = (4.0, 400.0);
    let high = soup(&[
        [-f, -f, 0.0],
        [f, -f, 0.0],
        [f, f, 0.0],
        [-f, -f, 0.0],
        [f, f, 0.0],
        [-f, f, 0.0],
        [0.0, -w, 0.0],
        [0.0, w, 0.0],
        [0.0, w, 1.0],
        [0.0, -w, 0.0],
        [0.0, w, 1.0],
        [0.0, -w, 1.0],
    ]);
    let baker = Baker::new(&low, &BakeOptions::new(64, 64).distance(0.5)).unwrap();
    let ao = baker.project(&high).unwrap().ambient_occlusion(256, None);
    // Right beside the wall, and at the floor's rim a unit from it.
    let near = ao.get(32, 20)[0];
    let far = ao.get(63, 20)[0];
    assert!((near - 0.5).abs() < 0.03, "{near}");
    // A long wall that rises to an angle b over the ground hides
    // (1 − cos b) / 2 of a sky that counts by the cosine.
    let want = 0.5 + 0.5 * (1.0f32 / (63.5 / 32.0 - 1.0)).atan().cos();
    assert!((far - want).abs() < 0.03, "{far} against {want}");
    // With a short reach the wall is too far from the rim to count.
    let short = baker
        .project(&high)
        .unwrap()
        .ambient_occlusion(64, Some(0.5));
    assert_eq!(short.get(63, 20)[0], 1.0);
}

#[test]
fn a_ball_curves_as_one_over_its_radius() {
    let ball = SphereGeometry::new(2.0, 48, 32);
    let baker = Baker::new(&ball, &BakeOptions::new(40, 40).margin(0)).unwrap();
    let curve = baker.project(&ball).unwrap().curvature();
    let (lo, hi) = curve.range();
    assert!(lo > 0.45 && hi < 0.6, "{lo} to {hi}");
    let grey = curve.remapped(0.0, 1.0);
    let (lo, hi) = grey.range();
    assert!(lo > 0.45 && hi < 0.6);
}

#[test]
fn height_is_how_far_out_the_other_mesh_is() {
    let low = SphereGeometry::new(1.0, 24, 16);
    let high = SphereGeometry::new(1.1, 24, 16);
    let baker = Baker::new(&low, &BakeOptions::new(40, 40).margin(0)).unwrap();
    let (lo, hi) = baker.project(&high).unwrap().height().range();
    assert!(lo > 0.09 && hi < 0.11, "{lo} to {hi}");
    let inside = SphereGeometry::new(0.9, 24, 16);
    let (lo, hi) = baker.project(&inside).unwrap().height().range();
    assert!(lo > -0.11 && hi < -0.09, "{lo} to {hi}");
}

#[test]
fn colours_and_pictures_move_to_the_plain_mesh() {
    let low = PlaneGeometry::new(2.0, 2.0);
    let mut high = PlaneGeometry::new(2.0, 2.0);
    // Red grows with x.
    let colour: Vec<f32> = high
        .positions()
        .unwrap()
        .flat_map(|p| [(p.x + 1.0) * 0.5, 0.25, 0.0])
        .collect();
    high.set_attribute("color", BufferAttribute::new(colour, 3));
    let baker = Baker::new(&low, &BakeOptions::new(16, 16)).unwrap();
    let onto = baker.project(&high).unwrap();
    let map = onto.attribute("color").unwrap();
    for x in 0..16 {
        let p = map.get(x, 5);
        assert!((p[0] - (x as f32 + 0.5) / 16.0).abs() < 1e-4);
        assert_eq!((p[1], p[3]), (0.25, 1.0));
    }
    assert!(onto.attribute("nothing").is_err());

    // A picture of four texels a side comes back as it was at that size.
    let bytes: Vec<u8> = (0..64u32).map(|i| (i * 37 % 256) as u8).collect();
    let picture = Texture::new(4, 4, TextureFormat::Rgba8Unorm, bytes.clone());
    let same = Baker::new(&low, &BakeOptions::new(4, 4)).unwrap();
    let moved = same.project(&high).unwrap().texture(&picture).unwrap();
    assert_eq!(moved.to_texture().data.as_slice(), bytes.as_slice());
}

#[test]
fn the_margin_carries_the_rim_outwards() {
    // One triangle over the lower left half of the UVs.
    let mut g = soup(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]);
    g.set_attribute(
        "uv",
        BufferAttribute::new(vec![0.0, 0.0, 0.6, 0.0, 0.0, 0.6], 2),
    );
    let none = Baker::new(&g, &BakeOptions::new(32, 32).margin(0)).unwrap();
    let some = Baker::new(&g, &BakeOptions::new(32, 32).margin(3)).unwrap();
    let (a, b) = (none.positions(), some.positions());
    assert_eq!(a.covered, b.covered);
    let filled = |m: &Baked| m.data.iter().filter(|p| p[3] == 1.0).count();
    assert_eq!(filled(&a), none.covered());
    assert!(filled(&b) > filled(&a) + 40);
    // Row 31 is v = 0 (the picture's first row is the top), so the corner
    // at the UVs' origin is the place at the mesh's.
    let p = a.get(0, 31);
    assert!(p[0] < 0.05 && p[1] < 0.05);
    assert!(a.get(31, 0)[3] == 0.0);
}

#[test]
fn what_cannot_be_baked_says_why() {
    let bare = soup(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]);
    let e = Baker::new(&bare, &BakeOptions::new(8, 8)).unwrap_err();
    assert!(e.to_string().contains("uv"));
    let plane = PlaneGeometry::new(1.0, 1.0);
    assert!(Baker::new(&plane, &BakeOptions::new(0, 8)).is_err());
    // Nothing within reach: no texel finds the other mesh.
    let far = moved(PlaneGeometry::new(1.0, 1.0), |p| {
        p + Vector3::new(0.0, 0.0, 9.0)
    });
    let baker = Baker::new(&plane, &BakeOptions::new(8, 8).distance(0.1)).unwrap();
    assert_eq!(baker.project(&far).unwrap().found(), 0);
}

#[cfg(feature = "raytrace")]
#[test]
fn a_lit_floor_bakes_its_light_and_its_shadow() {
    use crate::lights::{AmbientLight, DirectionalLight, Light};
    use crate::materials::StandardMaterial;
    use crate::math::Color;
    use crate::raytrace::RaytraceSettings;
    use crate::{Mesh, Object3D, Scene};

    let floor = PlaneGeometry::new(4.0, 4.0);
    let mut scene = Scene::new();
    scene.background = Color::new(0.0, 0.0, 0.0);
    let mut o = Object3D::mesh(Mesh::new(
        floor.clone(),
        StandardMaterial::new(Color::new(0.5, 0.5, 0.5)).into(),
    ));
    o.rotate_x(-std::f32::consts::FRAC_PI_2);
    let id = scene.add(o);
    // A roof over the half with x below zero.
    let mut roof = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(2.0, 4.0),
        StandardMaterial::new(Color::new(0.0, 0.0, 0.0)).into(),
    ));
    roof.rotate_x(-std::f32::consts::FRAC_PI_2);
    roof.position = Vector3::new(-1.0, 1.0, 0.0);
    scene.add(roof);
    let mut sun = DirectionalLight::new(Color::WHITE, 2.5);
    sun.direction = Vector3::new(0.0, -1.0, 0.0);
    scene.add(Object3D::light(Light::Directional(sun)));

    let baker = Baker::new(&floor, &BakeOptions::new(16, 16).margin(0)).unwrap();
    let settings = RaytraceSettings::default();
    let map = baker.light(&mut scene, id, 8, &settings).unwrap();
    // In the sun: what it delivers. Under the black roof: nothing.
    let lit = map.get(12, 8);
    let dark = map.get(3, 8);
    assert!((lit[0] - 2.5).abs() < 0.05, "{lit:?}");
    assert!(dark[0] < 0.02, "{dark:?}");
    assert!(map.to_texture_f32().format == TextureFormat::Rgba16Float);

    // Light from everywhere alike falls as π of it on a floor under the sky.
    let mut open = Scene::new();
    open.background = Color::new(0.0, 0.0, 0.0);
    let mut o = Object3D::mesh(Mesh::new(
        floor.clone(),
        StandardMaterial::new(Color::new(0.5, 0.5, 0.5)).into(),
    ));
    o.rotate_x(-std::f32::consts::FRAC_PI_2);
    let id = open.add(o);
    open.add(Object3D::light(Light::Ambient(AmbientLight::new(
        Color::WHITE,
        0.2,
    ))));
    let map = baker.light(&mut open, id, 16, &settings).unwrap();
    let p = map.get(8, 8);
    assert!((p[0] - 0.2 * std::f32::consts::PI).abs() < 0.03, "{p:?}");
}
