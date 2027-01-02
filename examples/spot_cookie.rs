//! A spot light through a cookie (three.js `SpotLight.map`): a warm late-sun
//! spot casting palm-frond shadow over a can on a stone floor, the way a
//! product shot fakes foliage with a gobo instead of modelling the leaves.
//!
//! The cookie is drawn here — fronds fanning from a stem, with gaps between
//! the leaflets — and the light sways slowly, so the pattern drifts across the
//! scene as if in wind. Real shadows of the can are on as well: the cookie
//! tints the light, the shadow map still decides where it is blocked.
//!
//! ```text
//! cargo run --example spot_cookie
//! cargo run --example spot_cookie -- --snapshot spot_cookie.png
//! ```

use std::sync::Arc;
use threers::cameras::Camera;
use threers::lights::{Light, SpotLight};
use threers::renderer::WindowRenderer;
use threers::textures::{Texture, TextureFormat};
use threers::{
    AmbientLight, Color, CylinderGeometry, Euler, Mesh, Object3D, PerspectiveCamera, PlaneGeometry,
    Scene, StandardMaterial, Vector3,
};

use threers::window::event::{Event, WindowEvent};

/// Fronds from a stem below the frame: each a curved spine with leaflets off
/// both sides. White where light passes, black where a leaf blocks it, soft at
/// the edges so the gobo reads as out-of-focus foliage.
fn palm_cookie(size: u32) -> Arc<Texture> {
    let mut alpha = vec![1.0f32; (size * size) as usize];
    let s = size as f32;
    let fronds = [
        (-1.25f32, 0.95f32),
        (-0.75, 1.05),
        (-0.3, 1.1),
        (0.15, 1.0),
        (0.6, 1.05),
        (1.05, 0.9),
    ];
    for (angle, length) in fronds {
        // The spine bends downwards along its length, like a frond's weight.
        let steps = 160;
        for i in 0..steps {
            let t = i as f32 / steps as f32;
            let bend = angle + t * t * 0.6 * angle.signum();
            let r = t * length;
            let (x, y) = (0.5 + r * bend.sin() * 0.5, 0.05 + r * bend.cos() * 0.5);
            // Leaflets: short strokes either side, shorter towards the tip.
            let leaflet = 0.16 * (1.0 - t).powf(0.6);
            for side in [-1.0f32, 1.0] {
                let a = bend + side * 1.1;
                for k in 0..24 {
                    let u = k as f32 / 24.0 * leaflet;
                    let (lx, ly) = (x + u * a.sin(), y + u * a.cos());
                    // A leaflet every few steps of the spine, light between.
                    if i % 5 == 0 {
                        stamp(&mut alpha, size, lx * s, ly * s, s * 0.005);
                    }
                }
            }
            stamp(&mut alpha, size, x * s, y * s, s * 0.006);
        }
    }
    // Rows are stored top first; a cookie's top is the light's +Y, so flip
    // the drawing (stem at y = 0.05 above) to put the stem at the bottom.
    let mut data = Vec::with_capacity((size * size * 4) as usize);
    for y in (0..size).rev() {
        for x in 0..size {
            let a = alpha[(y * size + x) as usize];
            let v = (a * 255.0) as u8;
            data.extend([v, v, v, 255]);
        }
    }
    Arc::new(Texture::new(
        size,
        size,
        TextureFormat::Rgba8UnormSrgb,
        data,
    ))
}

/// Darken a soft disc of radius `r` at `(cx, cy)`.
fn stamp(alpha: &mut [f32], size: u32, cx: f32, cy: f32, r: f32) {
    let (x0, x1) = (
        (cx - r * 2.0).max(0.0) as u32,
        ((cx + r * 2.0) as u32).min(size - 1),
    );
    let (y0, y1) = (
        (cy - r * 2.0).max(0.0) as u32,
        ((cy + r * 2.0) as u32).min(size - 1),
    );
    for y in y0..=y1 {
        for x in x0..=x1 {
            let d = ((x as f32 - cx).powi(2) + (y as f32 - cy).powi(2)).sqrt() / r;
            let cover = (1.5 - d).clamp(0.0, 1.0);
            let a = &mut alpha[(y * size + x) as usize];
            *a = a.min(1.0 - cover);
        }
    }
}

/// The scene, the light's id and position, and the camera.
fn build() -> (Scene, threers::core::ObjectId, Vector3, PerspectiveCamera) {
    let mut scene = Scene::new();
    scene.background = Color::from_hex(0x0b0d12);
    scene.add_light(AmbientLight::new(Color::from_hex(0x8090b0), 0.15));

    let light_at = Vector3::new(-3.0, 6.5, 3.5);
    let mut spot = SpotLight::new(Color::from_hex(0xffd59a), 180.0);
    spot.angle = 0.55;
    spot.penumbra = 0.35;
    spot.cast_shadow = true;
    spot.shadow.camera_near = 1.0;
    spot.shadow.camera_far = 20.0;
    spot.shadow.normal_bias = 0.02;
    spot.direction = (Vector3::ZERO - light_at).normalize();
    spot.map = Some(palm_cookie(512));
    let mut light = Object3D::light(Light::Spot(spot));
    light.position = light_at;
    let light_id = scene.add(light);

    // The can: a short cylinder, satin metal.
    let mut can = Object3D::mesh(Mesh::new(
        CylinderGeometry::new(0.45, 0.45, 1.4, 64, 1, false, 0.0, std::f32::consts::TAU),
        StandardMaterial::new(Color::from_hex(0xd8453a))
            .with_roughness(0.4)
            .with_metalness(0.15)
            .into(),
    ));
    can.position = Vector3::new(0.0, 0.7, 0.0);
    can.cast_shadow = true;
    can.receive_shadow = true;
    scene.add(can);

    let mut floor = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(20.0, 20.0),
        StandardMaterial::new(Color::from_hex(0xb8ad9c))
            .with_roughness(0.9)
            .with_metalness(0.0)
            .into(),
    ));
    floor.receive_shadow = true;
    floor.quaternion = Euler::new(-std::f32::consts::FRAC_PI_2, 0.0, 0.0).to_quaternion();
    scene.add(floor);

    let mut camera = PerspectiveCamera::new(40.0, 960.0 / 640.0, 0.1, 100.0);
    camera.position = Vector3::new(3.2, 2.6, 4.6);
    camera.look_at(Vector3::new(0.0, 0.6, 0.0));
    (scene, light_id, light_at, camera)
}

fn main() {
    env_logger::init();
    // `--snapshot out.png`: the opening frame, headless, instead of a window.
    if let Some(path) = std::env::args().skip_while(|a| a != "--snapshot").nth(1) {
        let (mut scene, _, _, camera) = build();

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
        .with_title("threers — spot light cookie")
        .with_inner_size(threers::window::dpi::LogicalSize::new(960, 640));
    threers::sketch::run_window(attributes, move |window| {
        // wgpu by default; the native Metal backend with `--features metal` and
        // `THREERS_BACKEND=metal`.
        let mut view = WindowRenderer::new(window.clone()).expect("a GPU for the window");

        let (mut scene, light_id, light_at, mut camera) = build();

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
                    WindowEvent::RedrawRequested => {
                        // Sway: the aim wanders a little around the can, so
                        // the frond shadows drift over it.
                        let t = start.elapsed().as_secs_f32();
                        let aim =
                            Vector3::new(0.35 * (t * 0.7).sin(), 0.0, 0.25 * (t * 0.45).cos());
                        if let Some(obj) = scene.get_mut(light_id)
                            && let threers::core::ObjectKind::Light(Light::Spot(l)) = &mut obj.kind
                        {
                            l.direction = (aim - light_at).normalize();
                        }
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
