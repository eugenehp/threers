//! A JADE reconstruction handed to the threers path tracer (option 1): the
//! walls exported as a closed mesh, the medium as `subsurface_radius = 1/σ_t`
//! with the walls' base colours as vertex colours, rendered by random-walk subsurface
//! scattering next to JADE's own render of the same view and light.
//!
//! ```text
//! cargo run --release --features foam,raytrace --example jade_pathtrace -- [sigma_t multiplier]
//! ```
//!
//! Writes `out/jade_pathtrace_x<m>.png`: path traced left, JADE right.
mod jade_shapes;

use threers::foam::jade::{from_sdf, sample_sites, Camera, Medium, PointLight};
use threers::foam::V3;
use threers::lights::{Light, PointLight as TPointLight};
use threers::raytrace::{BackgroundMode, RaytraceRenderer, RaytraceSettings};
use threers::{
    encode_png, BufferAttribute, BufferGeometry, Color, Material, Mesh, Object3D,
    PerspectiveCamera, PhysicalMaterial, Scene, Vector3,
};

fn tonemap(v: f32) -> u8 {
    let x = v.max(0.0);
    let x = x / (1.0 + x);
    let s = if x <= 0.0031308 {
        12.92 * x
    } else {
        1.055 * x.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0).round().clamp(0.0, 255.0) as u8
}

fn main() {
    let m: f64 = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(1.0);
    let (w, h) = (240u32, 180u32);
    let sites = sample_sites(
        jade_shapes::soap,
        jade_shapes::SOAP_LO,
        jade_shapes::SOAP_HI,
        30_000,
        60_000,
        0.05,
        3,
    );
    let mut j = from_sdf(
        jade_shapes::soap,
        &sites,
        Medium {
            sigma_t: [6.0 * m, 12.0 * m, 30.0 * m],
            g: 0.0,
            eta: 1.4,
        },
    );
    j.surface.base_color.fill([0.85, 0.7, 0.45]);
    j.surface
        .rough_logits
        .iter_mut()
        .for_each(|l| *l = [-4.0, 4.0, -4.0, -4.0]); // roughness 0.2
    let ex = j.export_mesh_smoothed(20);

    let mut g = BufferGeometry::new();
    g.set_attribute(
        "position",
        BufferAttribute::new(ex.positions.iter().flatten().copied().collect(), 3),
    );
    g.set_attribute(
        "normal",
        BufferAttribute::new(ex.normals.iter().flatten().copied().collect(), 3),
    );
    // Per-corner base colours as vertex colours on a white material: the
    // path tracer multiplies the two, and its random walk inverts the
    // product to the single-scattering albedo, as JADE does.
    g.set_attribute(
        "color",
        BufferAttribute::new(ex.colors.iter().flatten().copied().collect(), 3),
    );
    g.set_index(ex.indices.clone());
    let mut mat = PhysicalMaterial::new(Color::new(1.0, 1.0, 1.0))
        .with_roughness(ex.roughness.iter().sum::<f32>() / ex.roughness.len() as f32)
        .with_subsurface(
            1.0,
            Vector3::new(
                ex.mean_free_path[0],
                ex.mean_free_path[1],
                ex.mean_free_path[2],
            ),
        );
    mat.ior = ex.ior;
    mat.metalness = 0.0;

    let cam_pos = V3::new(0.6, 1.4, 3.4);
    let target = V3::new(0.0, 0.15, 0.0);
    let light_pos = V3::new(-0.5, 1.2, -3.0);
    let mut scene = Scene::new();
    scene.add(Object3D::mesh(Mesh::new(g, Material::Physical(mat))));
    let mut l = Object3D::light(Light::Point(TPointLight::new(
        Color::new(1.0, 1.0, 1.0),
        20.0,
    )));
    l.position = Vector3::new(
        light_pos.x() as f32,
        light_pos.y() as f32,
        light_pos.z() as f32,
    );
    scene.add(l);
    let mut camera = PerspectiveCamera::new(35.0, w as f32 / h as f32, 0.05, 100.0);
    camera.position = Vector3::new(cam_pos.x() as f32, cam_pos.y() as f32, cam_pos.z() as f32);
    camera.look_at(Vector3::new(
        target.x() as f32,
        target.y() as f32,
        target.z() as f32,
    ));
    let mut r = RaytraceRenderer::new(w, h);
    // The reference preset: no adaptive sampling, denoiser or indirect
    // clamp, which bias rare heavy light such as subsurface walks.
    r.set_settings(RaytraceSettings {
        max_bounces: 16,
        background: BackgroundMode::Transparent,
        ..RaytraceSettings::final_quality().with_samples(
            std::env::var("SPP")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(64),
        )
    });
    let t = std::time::Instant::now();
    let pt = r.render_to_hdr(&mut scene, &camera);
    println!("path traced in {:.1?}", t.elapsed());

    let cam = Camera::look_at(cam_pos, target, V3::new(0.0, 1.0, 0.0), 35.0, w, h);
    let ls = j.light(PointLight {
        position: light_pos,
        intensity: [20.0; 3],
    });
    let (img, _) = j.render_spp(&ls, &cam, 4);

    // Mean linear radiance over the soap's body, both renderers.
    let (mut a, mut b, mut n) = ([0f64; 3], [0f64; 3], 0);
    for y in ((h as usize) / 2)..(h as usize * 5 / 6) {
        for x in (w as usize / 4)..(w as usize * 3 / 4) {
            let i = y * w as usize + x;
            for k in 0..3 {
                a[k] += pt[i * 4 + k] as f64;
                b[k] += img[i][k] as f64;
            }
            n += 1;
        }
    }
    let f = |v: [f64; 3]| v.map(|x| (x / n as f64 * 1e4).round() / 1e4);
    println!(
        "body mean radiance: path traced {:?}, JADE {:?}",
        f(a),
        f(b)
    );

    let mut out = vec![0u8; (2 * w * h * 4) as usize];
    for y in 0..h as usize {
        for x in 0..w as usize {
            let i = y * w as usize + x;
            for k in 0..3 {
                out[(y * 2 * w as usize + x) * 4 + k] = tonemap(pt[i * 4 + k] * 2.0);
                out[(y * 2 * w as usize + w as usize + x) * 4 + k] = tonemap(img[i][k] * 2.0);
            }
            out[(y * 2 * w as usize + x) * 4 + 3] = 255;
            out[(y * 2 * w as usize + w as usize + x) * 4 + 3] = 255;
        }
    }
    std::fs::create_dir_all("out").unwrap();
    let path = format!("out/jade_pathtrace_x{m}.png");
    std::fs::write(&path, encode_png(2 * w, h, &out)).unwrap();
    println!("wrote {path}");
}
