//! Cryptomatte (`RaytraceSettings::cryptomatte`): per pixel, the IDs of the
//! objects its samples first saw, with their coverage, most first.
//!
//! - A matte for any object comes out of the ranks after the render: summing
//!   its ID's coverage over them gives, sample for sample, the matte the
//!   renderer keeps when the object is named in `RaytraceSettings::mattes`.
//! - Inside an object one ID covers the pixel; along an edge two share it;
//!   a pixel's coverage never passes 1, and is 1 where no sky shows.
//! - Parts take their outermost named ancestor as their asset; an object with
//!   no name of its own takes its nearest named ancestor's.
//! - The EXR carries `CryptoObject00`… as full floats, with the metadata and
//!   manifest a compositor's Cryptomatte node reads.
//!
//! CPU and GPU backends both.

use threers::prelude::*;
use threers::raytrace::cryptomatte::{crypto_id, layer_key};
use threers::raytrace::{BackgroundMode, RaytraceRenderer, RaytraceSettings};

const N: u32 = 64;

fn scene() -> Scene {
    let mut s = Scene::new();
    s.background = Color::BLACK;
    s.add_light(AmbientLight::new(Color::WHITE, 1.0));
    let m = |c: u32| -> Material {
        StandardMaterial::new(Color::from_hex(c))
            .with_roughness(0.8)
            .into()
    };
    let mut props = Object3D::group();
    props.name = "props".into();
    let props = s.add(props);
    for (name, x) in [("left", -0.9f32), ("right", 0.9)] {
        let mut o = Object3D::mesh(Mesh::new(SphereGeometry::new(0.7, 48, 24), m(0xc04030)));
        o.name = name.into();
        o.position = Vector3::new(x, 0.7, 0.0);
        let id = s.arena.insert(o);
        s.arena.add_child(props, id);
    }
    // Unnamed, under "right": its object is "right", its asset "props".
    let mut cap = Object3D::mesh(Mesh::new(BoxGeometry::new(0.4, 0.4, 0.4), m(0x30c040)));
    cap.position = Vector3::new(0.0, 0.8, 0.0);
    let right = s.arena.get(props).unwrap().children[1];
    let cap = s.arena.insert(cap);
    s.arena.add_child(right, cap);
    let mut floor = Object3D::mesh(Mesh::new(PlaneGeometry::new(6.0, 6.0), m(0x909090)));
    floor.name = "floor".into();
    floor.rotate_x(-std::f32::consts::FRAC_PI_2);
    s.add(floor);
    s
}

fn camera() -> PerspectiveCamera {
    let mut c = PerspectiveCamera::new(40.0, 1.0, 0.1, 100.0);
    c.position = Vector3::new(0.0, 2.0, 5.0);
    c.look_at(Vector3::new(0.0, 0.6, 0.0));
    c
}

fn check(r: &mut RaytraceRenderer, backend: &str) {
    r.set_settings(RaytraceSettings {
        samples_per_pixel: 16,
        background: BackgroundMode::Color,
        adaptive_threshold: 0.0,
        denoise: false,
        cryptomatte: true,
        mattes: vec!["left".into()],
        ..Default::default()
    });
    r.render(&mut scene(), &camera()).unwrap();
    let objects = r.resolve_cryptomatte(0).expect("cryptomatte is on");
    let assets = r.resolve_cryptomatte(1).unwrap();
    let ranks = objects.len() / (N * N) as usize;
    let pixel = |all: &[[f32; 2]], i: usize| all[i * ranks..(i + 1) * ranks].to_vec();
    let coverage_of = |all: &[[f32; 2]], i: usize, id: f32| -> f32 {
        pixel(all, i)
            .iter()
            .filter(|r| r[0].to_bits() == id.to_bits() && r[1] > 0.0)
            .map(|r| r[1])
            .sum()
    };

    // The matte for "left", from the ranks, against the one kept by name.
    let named = r.resolve_matte(0).unwrap();
    let left = crypto_id("left");
    let mut worst = 0.0f32;
    let (mut inside, mut edge) = (0, 0);
    for (i, &named) in named.iter().enumerate().take((N * N) as usize) {
        let c = coverage_of(&objects, i, left);
        worst = worst.max((c - named).abs());
        let p = pixel(&objects, i);
        let total: f32 = p.iter().map(|r| r[1]).sum();
        assert!(total <= 1.0 + 1e-5, "{backend}: pixel {i} covered {total}");
        assert!(
            p.windows(2).all(|w| w[0][1] >= w[1][1]),
            "{backend}: ranks out of order at {i}"
        );
        if c > 0.999 {
            inside += 1;
            assert!(
                coverage_of(&assets, i, crypto_id("props")) > 0.999,
                "{backend}: left's asset is not props"
            );
        } else if c > 0.05 && total > 0.999 {
            edge += 1;
            assert!(p[1][1] > 0.0, "{backend}: an edge pixel with one ID");
        }
    }
    eprintln!("{backend}: matte from the ranks within {worst:.1e} of the named one; {inside} inside, {edge} along the edge");
    assert!(
        worst < 1e-5,
        "{backend}: the Cryptomatte matte differs from the named matte by {worst}"
    );
    assert!(inside > 100 && edge > 10);

    // The unnamed cap is "right" as an object, "props" as an asset; the
    // floor is its own asset.
    let (mut cap, mut floor) = (0, 0);
    for i in 0..(N * N) as usize {
        if coverage_of(&objects, i, crypto_id("right")) > 0.999 {
            cap += (coverage_of(&assets, i, crypto_id("props")) > 0.999) as usize;
        }
        if coverage_of(&objects, i, crypto_id("floor")) > 0.999 {
            floor += (coverage_of(&assets, i, crypto_id("floor")) > 0.999) as usize;
        }
    }
    assert!(
        cap > 50 && floor > 200,
        "{backend}: {cap} cap pixels, {floor} floor pixels with the right asset"
    );
    assert!(
        objects.iter().all(|r| r[1] == 0.0 || r[0].is_normal()),
        "{backend}: an ID that is not a normal float"
    );

    // The EXR: the layers, full floats, and the metadata.
    let exr = r.encode_exr().unwrap();
    let text = String::from_utf8_lossy(&exr);
    for layer in [
        "CryptoObject00",
        "CryptoObject01",
        "CryptoObject02",
        "CryptoAsset00",
        "CryptoAsset02",
    ] {
        assert!(
            text.contains(&format!("{layer}.R")),
            "{backend}: no {layer} in the EXR"
        );
    }
    let key = layer_key("CryptoObject");
    for field in ["name", "hash", "conversion", "manifest"] {
        assert!(
            text.contains(&format!("cryptomatte/{key}/{field}")),
            "{backend}: no {field} metadata"
        );
    }
    assert!(text.contains("MurmurHash3_32") && text.contains("uint32_to_float32"));
    assert!(
        text.contains(&format!("\"left\":\"{:08x}\"", left.to_bits())),
        "{backend}: left is not in the manifest"
    );
}

#[test]
fn cryptomatte_ranks_give_every_object_a_matte() {
    let mut cpu = RaytraceRenderer::new(N, N);
    check(&mut cpu, "cpu");
    if let Ok(backend) = threers::raytrace::gpu::GpuBackend::headless() {
        let mut gpu = RaytraceRenderer::with_backend(N, N, Box::new(backend));
        check(&mut gpu, "gpu");
    }
}
