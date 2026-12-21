//! Ground truth for JADE: a translucent soap bar path traced by threers
//! (random-walk subsurface scattering, which shares no code with the foam's
//! transport), one point light per image, several cameras.
//!
//! ```text
//! cargo run --release --features foam,raytrace --example jade_dataset -- out/jade-olat
//! ```
//!
//! The medium: mean free path (1/6, 1/12, 1/30) — σ_t = (6, 12, 30) — and
//! base colour (0.85, 0.7, 0.45), IOR 1.4, roughness 0.3.
mod jade_shapes;

use threers::foam::dataset::{fibonacci_sphere, Dataset, View};
use threers::foam::jade::{Camera, PointLight};
use threers::foam::V3;
use threers::lights::{Light, PointLight as TPointLight};
use threers::raytrace::{BackgroundMode, RaytraceRenderer, RaytraceSettings};
use threers::sdf::Sdf3;
use threers::{
    Color, Material, Mesh, Object3D, PerspectiveCamera, PhysicalMaterial, Scene, Vector3,
};

pub const SIGMA_T: [f32; 3] = [6.0, 12.0, 30.0];
pub const BASE: [f32; 3] = [0.85, 0.7, 0.45];

fn main() {
    let dir = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "out/jade-olat".into());
    let (w, h) = (96u32, 72u32);
    let spp: u32 = std::env::var("SPP")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(128);
    let n_poses: usize = std::env::var("POSES")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(12);
    let n_lights = 12;

    let sdf = |p: Vector3| jade_shapes::soap(V3::new(p.x as f64, p.y as f64, p.z as f64)) as f32;
    let (lo, hi) = (jade_shapes::SOAP_LO, jade_shapes::SOAP_HI);
    let mesh = sdf.to_surface_nets(
        0.015,
        Vector3::new(lo.x() as f32, lo.y() as f32, lo.z() as f32),
        Vector3::new(hi.x() as f32, hi.y() as f32, hi.z() as f32),
    );
    println!("soap mesh: {} triangles", mesh.triangle_count());
    let mut material = PhysicalMaterial::new(Color::new(BASE[0], BASE[1], BASE[2]))
        .with_roughness(0.3)
        .with_subsurface(
            1.0,
            Vector3::new(1.0 / SIGMA_T[0], 1.0 / SIGMA_T[1], 1.0 / SIGMA_T[2]),
        );
    material.ior = 1.4;
    material.metalness = 0.0;
    let geometry = mesh.to_geometry();

    let center = V3::new(0.0, 0.1, 0.0);
    let lights = fibonacci_sphere(n_lights, 3.5, center);
    let mut data = Dataset {
        width: w,
        height: h,
        views: Vec::new(),
    };
    let t0 = std::time::Instant::now();
    for pose in 0..n_poses {
        // Two rings, above and below, offset in azimuth.
        let ring = pose % 2;
        let a = (pose as f64 + 0.5 * ring as f64) / n_poses as f64 * std::f64::consts::TAU;
        let y = if ring == 0 { 1.3 } else { -0.9 };
        let cam_pos = center + V3::new(3.3 * a.cos(), y, 3.3 * a.sin());
        let fov = 38.0;
        for (li, lp) in lights.iter().enumerate() {
            let mut scene = Scene::new();
            scene.add(Object3D::mesh(Mesh::new(
                geometry.clone(),
                Material::Physical(material.clone()),
            )));
            let mut l = Object3D::light(Light::Point(TPointLight::new(
                Color::new(1.0, 1.0, 1.0),
                20.0,
            )));
            l.position = Vector3::new(lp.x() as f32, lp.y() as f32, lp.z() as f32);
            scene.add(l);
            let mut camera = PerspectiveCamera::new(fov as f32, w as f32 / h as f32, 0.05, 100.0);
            camera.position =
                Vector3::new(cam_pos.x() as f32, cam_pos.y() as f32, cam_pos.z() as f32);
            camera.look_at(Vector3::new(
                center.x() as f32,
                center.y() as f32,
                center.z() as f32,
            ));
            let mut r = RaytraceRenderer::new(w, h);
            // The reference preset: no adaptive sampling, denoiser or
            // indirect clamp, all of which bias rare heavy light such as
            // subsurface walks through a thick object.
            r.set_settings(RaytraceSettings {
                max_bounces: 16,
                background: BackgroundMode::Transparent,
                ..RaytraceSettings::final_quality().with_samples(spp)
            });
            let rgba = r.render_to_hdr(&mut scene, &camera);
            data.views.push(View {
                file: format!("p{pose}_l{li}.f32"),
                pose,
                light_index: li,
                camera: Camera::look_at(cam_pos, center, V3::new(0.0, 1.0, 0.0), fov, w, h),
                target: center,
                fov_y: fov,
                light: PointLight {
                    position: *lp,
                    intensity: [20.0; 3],
                },
                rgba,
            });
        }
        println!("pose {pose} done, {:.1?}", t0.elapsed());
    }
    data.save(std::path::Path::new(&dir)).unwrap();
    println!("wrote {} views to {dir}", data.views.len());
}
