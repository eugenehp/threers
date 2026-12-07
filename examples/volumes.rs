//! Smoke, fire and clouds: voxel volumes in the path tracer.
//!
//! A cumulus cloud (white, strongly forward scattering, dense enough that
//! light bounces dozens of times inside it) and a fire (sooty smoke, a
//! temperature grid glowing as a black body, a flame grid) over a floor, lit
//! by a low sun and a sky. Or any OpenVDB file — its `density`,
//! `temperature` and `flame` grids — in place of the two.
//!
//! ```text
//! cargo run --release --example volumes --features raytrace,parallel
//! cargo run --release --example volumes --features raytrace,parallel -- explosion.vdb
//! ```
//!
//! Renders on the GPU when there is one, else the CPU. Writes
//! `out/volumes.png`.

use threers::grid_volume::{GridVolume, VoxelGrid};
use threers::lights::{DirectionalLight, HemisphereLight, Light};
use threers::loaders::vdb::VdbFile;
use threers::raytrace::{gpu::GpuBackend, BackgroundMode, RaytraceRenderer, RaytraceSettings};
use threers::{
    encode_png, Color, Material, Mesh, Object3D, PerspectiveCamera, PlaneGeometry, Scene,
    StandardMaterial, ToneMapping, Vector3,
};

const W: u32 = 960;
const H: u32 = 540;

/// Value noise, smoothly interpolated, in [0, 1].
fn noise(p: Vector3) -> f32 {
    let hash = |x: i32, y: i32, z: i32| {
        let mut h = (x as u32).wrapping_mul(0x8da6_b343)
            ^ (y as u32).wrapping_mul(0xd816_3841)
            ^ (z as u32).wrapping_mul(0xcb1a_b31f);
        h ^= h >> 13;
        h = h.wrapping_mul(0x5bd1_e995);
        (h ^ (h >> 15)) as f32 / u32::MAX as f32
    };
    let (fx, fy, fz) = (p.x.floor(), p.y.floor(), p.z.floor());
    let (i, j, k) = (fx as i32, fy as i32, fz as i32);
    let s = |t: f32| t * t * (3.0 - 2.0 * t);
    let (u, v, w) = (s(p.x - fx), s(p.y - fy), s(p.z - fz));
    let l = |a: f32, b: f32, t: f32| a + (b - a) * t;
    l(
        l(
            l(hash(i, j, k), hash(i + 1, j, k), u),
            l(hash(i, j + 1, k), hash(i + 1, j + 1, k), u),
            v,
        ),
        l(
            l(hash(i, j, k + 1), hash(i + 1, j, k + 1), u),
            l(hash(i, j + 1, k + 1), hash(i + 1, j + 1, k + 1), u),
            v,
        ),
        w,
    )
}

fn fbm(p: Vector3, octaves: u32) -> f32 {
    let (mut sum, mut amp, mut f) = (0.0, 0.5, 1.0);
    for _ in 0..octaves {
        sum += amp * noise(p * f);
        amp *= 0.5;
        f *= 2.03;
    }
    sum
}

/// A cumulus: a few overlapping blobs, flat-bottomed, eroded by noise.
fn cloud() -> GridVolume {
    let blobs = [
        (Vector3::new(0.5, 0.42, 0.5), 0.3),
        (Vector3::new(0.3, 0.38, 0.45), 0.2),
        (Vector3::new(0.7, 0.36, 0.55), 0.22),
        (Vector3::new(0.55, 0.6, 0.48), 0.2),
    ];
    let density = VoxelGrid::from_fn([96, 64, 96], |p| {
        let q = Vector3::new(p.x, p.y * 1.5, p.z);
        let shape = blobs
            .iter()
            .map(|&(c, r)| 1.0 - (q - Vector3::new(c.x, c.y * 1.5, c.z)).length() / r)
            .fold(f32::MIN, f32::max);
        let base = ((p.y - 0.18) * 12.0).clamp(0.0, 1.0);
        let d = shape + (fbm(p * 7.0, 5) - 0.5) * 0.7;
        (d * 3.0).clamp(0.0, 1.0) * base
    });
    GridVolume::new(
        density,
        Vector3::new(-3.6, 1.2, -3.0),
        Vector3::new(0.4, 3.9, 1.0),
        14.0,
    )
    .with_name("cloud")
    .with_albedo(Vector3::new(0.99, 0.99, 0.99))
    .with_anisotropy(0.6)
}

/// A fire: a flame at the bottom, hot gas rising and cooling, soot above.
fn fire() -> GridVolume {
    let dims = [64, 112, 64];
    let plume = |p: Vector3| {
        // Narrow at the base, widening and wandering as it rises.
        let y = p.y;
        let sway = Vector3::new((y * 9.0).sin() * 0.05 * y, 0.0, (y * 7.0).cos() * 0.04 * y);
        let r = ((p - Vector3::new(0.5, y, 0.5) - sway).length()) / (0.18 + 0.3 * y);
        let turb = fbm(Vector3::new(p.x * 9.0, y * 6.0 - 2.0, p.z * 9.0), 4);
        ((1.0 - r) + (turb - 0.5) * 0.9).clamp(0.0, 1.0)
    };
    let smoke = VoxelGrid::from_fn(dims, |p| {
        plume(p) * ((p.y - 0.25) * 2.5).clamp(0.0, 1.0) * (1.0 - p.y).clamp(0.0, 1.0)
    });
    let kelvin = VoxelGrid::from_fn(dims, |p| {
        let heat = plume(p) * (1.0 - p.y * 1.6).clamp(0.0, 1.0);
        700.0 + 1500.0 * heat
    });
    let flame = VoxelGrid::from_fn(dims, |p| (plume(p) * (1.0 - p.y * 3.0)).clamp(0.0, 1.0));
    GridVolume::new(
        smoke,
        Vector3::new(0.6, 0.0, -1.2),
        Vector3::new(2.8, 3.4, 1.0),
        5.0,
    )
    .with_name("fire")
    .with_albedo(Vector3::new(0.25, 0.25, 0.25))
    .with_anisotropy(0.2)
    .with_temperature(kelvin, 3.0)
    .with_emission(flame, Vector3::new(1.0, 0.45, 0.12), 25.0)
}

fn main() {
    std::fs::create_dir_all("out").expect("create out/");
    let mut scene = Scene::new();
    scene.background = Color::new(0.35, 0.5, 0.75);
    match std::env::args().nth(1) {
        Some(path) => {
            let file = VdbFile::parse(&std::fs::read(&path).expect("read the VDB"))
                .expect("parse the VDB");
            for s in &file.skipped {
                println!("skipped grid {s}");
            }
            let mut v = file.volume(10.0).expect("no scalar grid in the file");
            // Fit it to the frame: about three units across, on the floor.
            let lo = Vector3::ZERO.apply_matrix4(&v.transform);
            let hi = Vector3::ONE.apply_matrix4(&v.transform);
            let size = (hi - lo)
                .x
                .abs()
                .max((hi - lo).y.abs())
                .max((hi - lo).z.abs())
                .max(1e-6);
            let k = 3.0 / size;
            let centre = (lo + hi) * 0.5;
            let place = threers::math::Matrix4::translation(Vector3::new(0.0, 1.5, -1.0))
                .multiply(&threers::math::Matrix4::scale(Vector3::new(k, k, k)))
                .multiply(&threers::math::Matrix4::translation(-centre));
            v.transform = place.multiply(&v.transform);
            v.density_scale /= k;
            scene.volumes.push(v);
        }
        None => {
            scene.volumes.push(cloud());
            scene.volumes.push(fire());
        }
    }

    let mut floor = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(40.0, 40.0),
        Material::Standard(StandardMaterial::new(Color::new(0.35, 0.33, 0.3)).with_roughness(0.9)),
    ));
    floor.rotate_x(-std::f32::consts::FRAC_PI_2);
    scene.add(floor);
    let mut sun = DirectionalLight::new(Color::new(1.0, 0.92, 0.8), 4.0);
    sun.direction = Vector3::new(-0.6, -0.5, -0.6).normalize();
    scene.add(Object3D::light(Light::Directional(sun)));
    scene.add(Object3D::light(Light::Hemisphere(HemisphereLight::new(
        Color::new(0.45, 0.6, 0.9),
        Color::new(0.2, 0.18, 0.15),
        0.8,
    ))));

    let mut camera = PerspectiveCamera::new(40.0, W as f32 / H as f32, 0.1, 200.0);
    camera.position = Vector3::new(0.0, 2.0, 9.0);
    camera.look_at(Vector3::new(-0.4, 1.8, -1.0));

    let settings = RaytraceSettings {
        samples_per_pixel: 256,
        max_bounces: 64,
        clamp_indirect: 8.0,
        background: BackgroundMode::Color,
        tone_mapping: ToneMapping::AgX,
        ..Default::default()
    };
    let mut r = match GpuBackend::headless() {
        Ok(gpu) => {
            println!("rendering on the GPU");
            RaytraceRenderer::with_backend(W, H, Box::new(gpu))
        }
        Err(_) => {
            println!("rendering on the CPU");
            RaytraceRenderer::new(W, H)
        }
    };
    r.set_settings(settings);
    let t = std::time::Instant::now();
    let rgba = r.render_to_rgba(&mut scene, &camera);
    println!("{W}x{H} in {:.1} s", t.elapsed().as_secs_f32());
    std::fs::write("out/volumes.png", encode_png(W, H, &rgba)).expect("write png");
    println!("wrote out/volumes.png");
}
