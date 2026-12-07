//! The MaterialX reader against MaterialX itself.
//!
//! `tests/materialx_fixtures/models.mtlx` has one material per shading model
//! — Standard Surface, OpenPBR, `UsdPreviewSurface`, glTF PBR — some inputs
//! set and the rest left to their defaults; `models.json` is every input's
//! value as MaterialX 1.39 resolves it. Each material's fields must be what
//! those values say, so a wrong default or a misread input shows.
//!
//! `textured.mtlx` connects inputs to node graphs over small PNGs whose
//! texels are known: a lone tiled image (kept as a texture, its tiling
//! kept), an image times a colour, a channel extracted and scaled, a normal
//! map — the evaluated ones checked texel by texel.

use std::sync::Arc;
use threers::loaders::json::{self, Value};
use threers::loaders::materialx::{self, MtlxMaterial};
use threers::math::Vector2;
use threers::textures::{CpuTexture, Texture};

fn dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/materialx_fixtures")
}

fn load(name: &str) -> Vec<MtlxMaterial> {
    let src = std::fs::read_to_string(dir().join(name)).unwrap();
    materialx::parse(&src, &mut |file: &str, srgb: bool| {
        let bytes = std::fs::read(dir().join(file)).ok()?;
        materialx::decode_image(file, &bytes, srgb).map(Arc::new)
    })
    .unwrap()
}

fn close(a: f32, b: f32, what: &str) {
    assert!(
        (a - b).abs() <= 1e-5 * b.abs().max(1.0),
        "{what}: {a} vs {b}"
    );
}

#[test]
fn every_shading_model_reads_as_materialx_resolves_it() {
    let truth = json::parse(&std::fs::read_to_string(dir().join("models.json")).unwrap()).unwrap();
    let mats = load("models.mtlx");
    assert_eq!(mats.len(), 4);
    for m in &mats {
        let t = truth
            .get(&m.name)
            .unwrap_or_else(|| panic!("{} not in the truth", m.name));
        let inputs = t.get("inputs").unwrap();
        let v = |k: &str| -> Vec<f32> {
            inputs
                .get(k)
                .unwrap_or_else(|| panic!("{k}"))
                .as_array()
                .unwrap()
                .iter()
                .map(|x| x.as_f32().unwrap())
                .collect()
        };
        let s = |k: &str| v(k)[0];
        let p = &m.material;
        let rgb = |c: threers::math::Color| [c.r, c.g, c.b];
        let check3 = |got: [f32; 3], want: [f32; 3], what: &str| {
            for i in 0..3 {
                close(got[i], want[i], what);
            }
        };
        match t.get("model").and_then(Value::as_str).unwrap() {
            "standard_surface" => {
                let (b, c) = (s("base"), v("base_color"));
                check3(
                    rgb(p.color),
                    [b * c[0], b * c[1], b * c[2]],
                    "base × base_color",
                );
                close(p.metalness, s("metalness"), "metalness");
                close(p.roughness, s("specular_roughness"), "roughness");
                close(p.ior, s("specular_IOR"), "ior");
                close(p.specular_intensity, s("specular"), "specular");
                close(p.clearcoat, s("coat"), "coat");
                close(p.clearcoat_roughness, s("coat_roughness"), "coat_roughness");
                check3(
                    rgb(p.clearcoat_tint),
                    [v("coat_color")[0], v("coat_color")[1], v("coat_color")[2]],
                    "coat_color",
                );
                close(p.sheen, s("sheen"), "sheen");
                close(p.sheen_roughness, s("sheen_roughness"), "sheen_roughness");
                close(p.anisotropy, s("specular_anisotropy"), "anisotropy");
                close(
                    p.anisotropy_rotation,
                    s("specular_rotation") * std::f32::consts::TAU,
                    "anisotropy rotation",
                );
                close(
                    p.iridescence_thickness_range[0],
                    s("thin_film_thickness"),
                    "thin film (nm)",
                );
                close(p.iridescence_ior, s("thin_film_IOR"), "thin film IOR");
                let e = (s("emission"), v("emission_color"));
                check3(
                    rgb(p.emissive),
                    [e.0 * e.1[0], e.0 * e.1[1], e.0 * e.1[2]],
                    "emission",
                );
                close(p.transmission, s("transmission"), "transmission");
            }
            "open_pbr_surface" => {
                let (b, c) = (s("base_weight"), v("base_color"));
                check3(rgb(p.color), [b * c[0], b * c[1], b * c[2]], "base");
                close(p.roughness, s("specular_roughness"), "roughness");
                close(p.ior, s("specular_ior"), "ior");
                close(p.transmission, s("transmission_weight"), "transmission");
                check3(
                    rgb(p.attenuation_color),
                    [
                        v("transmission_color")[0],
                        v("transmission_color")[1],
                        v("transmission_color")[2],
                    ],
                    "transmission colour",
                );
                close(
                    p.attenuation_distance,
                    s("transmission_depth"),
                    "transmission depth",
                );
                close(p.iridescence, s("thin_film_weight"), "thin film");
                // OpenPBR's thickness is in micrometres.
                close(
                    p.iridescence_thickness_range[0],
                    s("thin_film_thickness") * 1000.0,
                    "thin film (nm)",
                );
                close(p.iridescence_ior, s("thin_film_ior"), "thin film IOR");
                close(p.sheen, s("fuzz_weight"), "fuzz");
                close(p.sheen_roughness, s("fuzz_roughness"), "fuzz roughness");
                close(p.opacity, s("geometry_opacity"), "opacity");
                assert_eq!(p.transparent, Some(true));
            }
            "UsdPreviewSurface" => {
                check3(
                    rgb(p.color),
                    [
                        v("diffuseColor")[0],
                        v("diffuseColor")[1],
                        v("diffuseColor")[2],
                    ],
                    "diffuseColor",
                );
                close(p.roughness, s("roughness"), "roughness");
                close(p.metalness, s("metallic"), "metallic");
                close(p.clearcoat, s("clearcoat"), "clearcoat");
                close(
                    p.clearcoat_roughness,
                    s("clearcoatRoughness"),
                    "clearcoatRoughness",
                );
                close(p.opacity, s("opacity"), "opacity");
                close(p.ior, s("ior"), "ior");
            }
            "gltf_pbr" => {
                check3(
                    rgb(p.color),
                    [v("base_color")[0], v("base_color")[1], v("base_color")[2]],
                    "base_color",
                );
                close(p.roughness, s("roughness"), "roughness");
                check3(
                    rgb(p.emissive),
                    [v("emissive")[0], v("emissive")[1], v("emissive")[2]],
                    "emissive",
                );
                close(
                    p.emissive_intensity,
                    s("emissive_strength"),
                    "emissive_strength",
                );
                // alpha_mode 1 is a mask.
                assert_eq!(s("alpha_mode"), 1.0);
                close(p.alpha_test, s("alpha_cutoff"), "alpha_cutoff");
                close(p.ior, s("ior"), "ior");
            }
            other => panic!("{other}"),
        }
        eprintln!(
            "{}: {} notes {:?}",
            m.name,
            t.get("model").and_then(Value::as_str).unwrap(),
            m.notes
        );
    }
}

fn srgb_to_linear(b: u8) -> f32 {
    let c = b as f32 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn sampler(t: &Arc<Texture>) -> CpuTexture {
    CpuTexture::from_texture(t).unwrap()
}

#[test]
fn node_graphs_become_textures() {
    let mats = load("textured.mtlx");
    let painted = mats.iter().find(|m| m.name == "painted_mat").unwrap();
    let plain = mats.iter().find(|m| m.name == "plain_mat").unwrap();
    assert!(
        painted.notes.is_empty() && plain.notes.is_empty(),
        "{:?} {:?}",
        painted.notes,
        plain.notes
    );

    // A lone tiled image is the texture itself, its tiling on the texture.
    let map = plain.material.map.as_ref().expect("plain base_color map");
    assert_eq!((map.width, map.height), (32, 32));
    assert_eq!((map.repeat.x, map.repeat.y), (3.0, 3.0));
    assert_eq!((plain.material.color.r, plain.material.color.g), (1.0, 1.0));

    // The checker tiled twice, times (0.5, 1, 1): baked. Squares are 1/16 of
    // UV after tiling; sample their centres.
    let base = sampler(
        painted
            .material
            .map
            .as_ref()
            .expect("painted base_color map"),
    );
    let red = [
        srgb_to_linear(220) * 0.5,
        srgb_to_linear(30),
        srgb_to_linear(40),
    ];
    let blue = [
        srgb_to_linear(20) * 0.5,
        srgb_to_linear(60),
        srgb_to_linear(200),
    ];
    for (i, j) in [(0, 0), (1, 0), (3, 5), (10, 7), (15, 15)] {
        let uv = Vector2::new((i as f32 + 0.5) / 16.0, (j as f32 + 0.5) / 16.0);
        let got = base.sample(uv);
        // Square (i, j) in UV, v up; the image's rows go down, so its row of
        // squares is counted from the top: (7 - j % 8).
        let want = if (i % 8 + (7 - j % 8)) % 2 == 0 {
            red
        } else {
            blue
        };
        for c in 0..3 {
            assert!(
                (got[c] * painted.material.color.r.max(1.0) - want[c]).abs() < 0.01,
                "square ({i}, {j}) channel {c}: {} vs {}",
                got[c],
                want[c]
            );
        }
    }

    // Roughness: rough.png's red, a ramp 4/255 a texel, halved; in the G
    // channel (where the material reads roughness) and every other.
    let rough = sampler(
        painted
            .material
            .roughness_map
            .as_ref()
            .expect("roughness map"),
    );
    for x in [0u32, 5, 31, 63] {
        let got = rough.sample(Vector2::new((x as f32 + 0.5) / 64.0, 0.5));
        let want = (x * 4) as f32 / 255.0 * 0.5;
        assert!(
            (got[1] - want).abs() < 1.5 / 255.0,
            "roughness at texel {x}: {} vs {want}",
            got[1]
        );
    }
    assert_eq!(painted.material.roughness, 1.0);

    // The normal map, linear, with its scale.
    let n = sampler(painted.material.normal_map.as_ref().expect("normal map"));
    assert_eq!(painted.material.normal_scale.x, 0.7);
    let got = n.sample(Vector2::new(12.5 / 16.0, 0.5));
    assert!(
        (got[0] - (128 + 4 * 4) as f32 / 255.0).abs() < 1.5 / 255.0
            && (got[2] - 230.0 / 255.0).abs() < 1.5 / 255.0,
        "{got:?}"
    );
}

#[test]
fn not_materialx_is_refused() {
    assert!(materialx::parse("<collada/>", &mut |_, _| None).is_err());
    assert!(materialx::parse("not xml at all <", &mut |_, _| None).is_err());
}
