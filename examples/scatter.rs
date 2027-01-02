//! Scattering instances over a surface (`threers::geometries::scatter_*`):
//! moss tufts over the tops of a boulder, pebbles strewn round it, thinning
//! out where a painted mask says the ground is bare.
//!
//! - The moss keeps to surfaces within 50° of up (`max_slope`), stands along
//!   the rock's normal (`align_to_normal: 1`), and is spaced so tufts do not
//!   sink into one another (`min_spacing`).
//! - The pebbles lie on the ground with a random heading, a little lean and a
//!   spread of sizes, placed by a density map: a ring round the boulder,
//!   fading out.
//!
//! Each is one `InstancedMesh`: a single draw however many copies there are.
//! Press space for a new seed.
//!
//! ```text
//! cargo run --example scatter
//! cargo run --example scatter -- --snapshot scatter.png
//! cargo run --release --example scatter --features raytrace,parallel -- --path-trace scatter_pt.png
//! ```

use std::sync::Arc;
use threers::cameras::Camera;
use threers::geometries::{
    scatter_instanced_mesh, ConeGeometry, IcosahedronGeometry, PlaneGeometry, ScatterOptions,
    SphereGeometry,
};
use threers::math::Matrix4;
use threers::renderer::WindowRenderer;
use threers::textures::{Texture, TextureFormat};
use threers::{
    AmbientLight, BufferGeometry, Color, DirectionalLight, Euler, Mesh, Object3D,
    PerspectiveCamera, Scene, StandardMaterial, Vector3,
};

use threers::window::event::{ElementState, Event, KeyEvent, WindowEvent};
use threers::window::keyboard::{Key, NamedKey};

/// A lumpy boulder: a sphere pushed in and out by a few sine waves, wider
/// than tall, sitting on the ground.
fn boulder() -> BufferGeometry {
    let mut g = SphereGeometry::new(1.6, 96, 48);
    if let Some(p) = g.attributes.get_mut("position") {
        for v in p.array.chunks_mut(3) {
            let (x, y, z) = (v[0], v[1], v[2]);
            let bump = 1.0
                + 0.12 * (x * 2.1 + z * 0.7).sin() * (y * 1.7).cos()
                + 0.06 * (x * 5.3 - y * 3.1 + z * 4.2).sin();
            v[0] = x * bump * 1.25;
            v[1] = y * bump * 0.8 + 0.9;
            v[2] = z * bump;
        }
    }
    // Indexed, so the recomputed normals are shared between faces and smooth.
    g.attributes.remove("normal");
    threers::utils::compute_vertex_normals(&mut g);
    g
}

/// A ring round the boulder, fading out: the pebbles' density map, in the
/// ground plane's UV.
fn pebble_mask(size: u32) -> Arc<Texture> {
    let mut data = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let (u, v) = (x as f32 / size as f32 - 0.5, y as f32 / size as f32 - 0.5);
            let r = (u * u + v * v).sqrt() * 2.0;
            // Dense just outside the rock, gone a few metres out, patchy.
            let ring =
                ((r - 0.2) / 0.06).clamp(0.0, 1.0) * (1.0 - r / 0.65).clamp(0.0, 1.0).powf(1.5);
            let patchy = 0.6 + 0.4 * (u * 23.0).sin() * (v * 19.0).cos();
            let a = (ring * patchy * 255.0).clamp(0.0, 255.0) as u8;
            data.extend([a, a, a, 255]);
        }
    }
    Arc::new(Texture::new(size, size, TextureFormat::Rgba8Unorm, data))
}

/// The moss and pebbles for `seed`, as two instanced meshes.
fn scatter(
    scene: &mut Scene,
    rock: &BufferGeometry,
    ground: &BufferGeometry,
    ground_m: Matrix4,
    seed: u64,
) -> [threers::core::ObjectId; 2] {
    let moss = scatter_instanced_mesh(
        rock,
        Matrix4::identity(),
        ConeGeometry::new(0.05, 0.16, 6, 1, false, 0.0, std::f32::consts::TAU),
        StandardMaterial::new(Color::from_hex(0x5f7d2a))
            .with_roughness(0.95)
            .with_metalness(0.0)
            .into(),
        &ScatterOptions {
            count: 2500,
            seed,
            max_slope: 50f32.to_radians(),
            min_spacing: 0.035,
            scale: (0.6, 1.4),
            tilt: 0.25,
            ..Default::default()
        },
    );
    let pebbles = scatter_instanced_mesh(
        ground,
        ground_m,
        IcosahedronGeometry::new(0.08, 1),
        StandardMaterial::new(Color::from_hex(0x8a8178))
            .with_roughness(0.8)
            .with_metalness(0.0)
            .into(),
        &ScatterOptions {
            count: 700,
            seed: seed ^ 0x5eed,
            density_map: Some(pebble_mask(128)),
            scale: (0.3, 1.3),
            tilt: 0.6,
            min_spacing: 0.09,
            ..Default::default()
        },
    );
    [moss, pebbles].map(|im| {
        let mut obj = Object3D::instanced_mesh(im);
        obj.cast_shadow = true;
        obj.receive_shadow = true;
        scene.add(obj)
    })
}

/// The scene for `seed`: the boulder and ground geometry and placement the
/// copies scatter over, the copies' ids, and the camera.
#[allow(clippy::type_complexity)]
fn build(
    seed: u64,
) -> (
    Scene,
    BufferGeometry,
    BufferGeometry,
    Matrix4,
    [threers::core::ObjectId; 2],
    PerspectiveCamera,
) {
    let mut scene = Scene::new();
    scene.background = Color::from_hex(0xa9b8c6);
    scene.add_light(AmbientLight::new(Color::from_hex(0xc8d4e0), 0.45));
    let mut sun = Object3D::light({
        let mut l = DirectionalLight::new(Color::from_hex(0xfff1dc), 2.2);
        l.cast_shadow = true;
        l.shadow.camera_size = 9.0;
        l.shadow.camera_near = 0.5;
        l.shadow.camera_far = 30.0;
        l.shadow.normal_bias = 0.02;
        l
    });
    sun.position = Vector3::new(5.0, 9.0, 3.0);
    scene.add(sun);

    let rock_geometry = boulder();
    let mut rock = Object3D::mesh(Mesh::new(
        rock_geometry.clone(),
        StandardMaterial::new(Color::from_hex(0x77736c))
            .with_roughness(0.9)
            .with_metalness(0.0)
            .into(),
    ));
    rock.cast_shadow = true;
    rock.receive_shadow = true;
    scene.add(rock);

    // The ground is a plane turned flat; the pebbles scatter over it in
    // the same world placement.
    let ground_geometry = PlaneGeometry::new(14.0, 14.0);
    let ground_rotation = Euler::new(-std::f32::consts::FRAC_PI_2, 0.0, 0.0).to_quaternion();
    let ground_matrix =
        Matrix4::compose(Vector3::ZERO, ground_rotation, Vector3::new(1.0, 1.0, 1.0));
    let mut ground = Object3D::mesh(Mesh::new(
        ground_geometry.clone(),
        StandardMaterial::new(Color::from_hex(0x9c8f78))
            .with_roughness(1.0)
            .with_metalness(0.0)
            .into(),
    ));
    ground.quaternion = ground_rotation;
    ground.receive_shadow = true;
    scene.add(ground);

    let copies = scatter(
        &mut scene,
        &rock_geometry,
        &ground_geometry,
        ground_matrix,
        seed,
    );

    let mut camera = PerspectiveCamera::new(40.0, 960.0 / 640.0, 0.1, 100.0);
    camera.position = Vector3::new(5.5, 3.6, 6.5);
    camera.look_at(Vector3::new(0.0, 0.8, 0.0));
    (
        scene,
        rock_geometry,
        ground_geometry,
        ground_matrix,
        copies,
        camera,
    )
}

fn main() {
    env_logger::init();
    // `--path-trace out.png`: the opening frame path traced, where the
    // instanced moss and pebbles are traced as instances — one geometry each,
    // a transform a copy — rather than copied out triangle by triangle.
    #[cfg(feature = "raytrace")]
    if let Some(path) = std::env::args().skip_while(|a| a != "--path-trace").nth(1) {
        use threers::raytrace::{RaytraceRenderer, RaytraceSettings};
        let (mut scene, _, _, _, _, camera) = build(1);
        let (w, h) = (960, 640);
        let mut r = RaytraceRenderer::new(w, h);
        r.set_settings(RaytraceSettings {
            samples_per_pixel: std::env::var("SPP")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(64),
            ..Default::default()
        });
        let t = std::time::Instant::now();
        let px = r.render_to_rgba(&mut scene, &camera);
        if let Some(rt) = r.traced_scene() {
            println!(
                "{} instances of {} geometries; {} triangles stored, {:.1} s",
                rt.instances.len(),
                rt.blases.len(),
                rt.tris.len(),
                t.elapsed().as_secs_f32()
            );
        }
        std::fs::write(&path, threers::prelude::encode_png(w, h, &px)).unwrap();
        println!("wrote {path}");
        return;
    }
    // `--snapshot out.png`: the opening frame, headless, instead of a window.
    if let Some(path) = std::env::args().skip_while(|a| a != "--snapshot").nth(1) {
        let (mut scene, _, _, _, _, camera) = build(1);
        let (w, h) = (960, 640);
        let mut hr = threers::HeadlessRenderer::builder()
            .size(w, h)
            .build()
            .expect("a GPU");
        let px = hr.render_to_rgba(&mut scene, &camera);
        std::fs::write(&path, threers::prelude::encode_png(w, h, &px)).unwrap();
        println!("wrote {path}");
        return;
    }
    pollster::block_on(run());
}

async fn run() {
    let attributes = threers::window::Window::default_attributes()
        .with_title("threers — scatter (space: new seed)")
        .with_inner_size(threers::window::dpi::LogicalSize::new(960, 640));
    threers::sketch::run_window(attributes, move |window| {
        // wgpu by default; the native Metal backend with `--features metal` and
        // `THREERS_BACKEND=metal`.
        let mut view = WindowRenderer::new(window.clone()).expect("a GPU for the window");

        let (mut scene, rock_geometry, ground_geometry, ground_matrix, mut copies, mut camera) =
            build(1);
        let mut seed = 1u64;

        let start = std::time::Instant::now();
        let window_for_loop = window.clone();
        move |event, target| match event {
            Event::WindowEvent { event, window_id } if window_id == window_for_loop.id() => {
                match event {
                    WindowEvent::CloseRequested => target.exit(),
                    WindowEvent::Resized(new_size) => {
                        view.resize(new_size.width, new_size.height);
                        camera.set_aspect(view.aspect());
                    }
                    WindowEvent::KeyboardInput {
                        event:
                            KeyEvent {
                                logical_key: Key::Named(NamedKey::Space),
                                state: ElementState::Pressed,
                                ..
                            },
                        ..
                    } => {
                        for id in copies {
                            scene.arena.remove_subtree(id);
                        }
                        seed += 1;
                        copies = scatter(
                            &mut scene,
                            &rock_geometry,
                            &ground_geometry,
                            ground_matrix,
                            seed,
                        );
                    }
                    WindowEvent::RedrawRequested => {
                        // A slow orbit.
                        let a = start.elapsed().as_secs_f32() * 0.15;
                        camera.position = Vector3::new(8.5 * a.cos(), 3.6, 8.5 * a.sin());
                        camera.look_at(Vector3::new(0.0, 0.8, 0.0));
                        scene.update_world();
                        view.render(&mut scene, &camera);
                    }
                    _ => {}
                }
            }
            Event::AboutToWait => window_for_loop.request_redraw(),
            _ => {}
        }
    });
}
