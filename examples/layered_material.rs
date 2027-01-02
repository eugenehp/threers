//! Mask-layered materials (`materials::bake_layers`): an energy-drink can
//! whose label is a stack of layers over brushed aluminium, as a look-dev
//! artist builds one with Arnold's `aiLayerRGBA` and black-and-white masks.
//!
//! - the base: aluminium, metallic and fairly smooth;
//! - paint: a deep blue band round the middle, matte and not metallic, where
//!   the first mask is white;
//! - a lime stripe across the paint, from the second mask;
//! - lettering: block capitals, glossy white, from the third mask — over the
//!   paint where they fall on it, keeping its matte finish around them.
//!
//! The masks are drawn here as images; in production they would be painted.
//! Baking puts the stack into the material's own maps, so the raster renderer
//! (and the path tracer, and WebGL2) draws it with nothing extra per pixel.
//!
//! ```text
//! cargo run --example layered_material
//! cargo run --example layered_material -- --snapshot layered_material.png
//! ```

use std::sync::Arc;
use threers::cameras::Camera;
use threers::lights::{Light, SpotLight};
use threers::materials::{bake_layers, MaskChannel, MaterialLayer};
use threers::renderer::WindowRenderer;
use threers::textures::{Texture, TextureFormat};
use threers::{
    AmbientLight, Color, CylinderGeometry, DirectionalLight, Euler, Mesh, Object3D,
    PerspectiveCamera, PlaneGeometry, Scene, StandardMaterial, Vector3,
};

use threers::window::event::{Event, WindowEvent};

const MASK: u32 = 1024;
/// The turn that brings the lettering's middle (u ≈ 0.46 round the can,
/// where u = 0 faces +Z) to face the camera.
const FRONT: f32 = -0.46 * std::f32::consts::TAU;

/// A mask drawn by `f(u, v)` (v = 1 at the top of the can), white where true.
fn mask(f: impl Fn(f32, f32) -> f32) -> Arc<Texture> {
    let mut data = Vec::with_capacity((MASK * MASK * 4) as usize);
    for y in 0..MASK {
        for x in 0..MASK {
            let (u, v) = (
                (x as f32 + 0.5) / MASK as f32,
                1.0 - (y as f32 + 0.5) / MASK as f32,
            );
            let a = (f(u, v).clamp(0.0, 1.0) * 255.0) as u8;
            data.extend([a, a, a, 255]);
        }
    }
    Arc::new(Texture::new(MASK, MASK, TextureFormat::Rgba8Unorm, data))
}

/// Block capitals "NRG" as rectangles in a 5×7 grid per letter, at `u0` round
/// the can and `v0..v0 + h` up it.
fn lettering(u: f32, v: f32, u0: f32, v0: f32, h: f32) -> f32 {
    // Each letter: rectangles (x0, y0, x1, y1) in cells, y up.
    let letters: [&[(f32, f32, f32, f32)]; 3] = [
        &[
            (0.0, 0.0, 1.0, 7.0),
            (4.0, 0.0, 5.0, 7.0),
            (1.0, 4.0, 2.0, 6.0),
            (2.0, 3.0, 3.0, 5.0),
            (3.0, 1.0, 4.0, 4.0),
        ],
        &[
            (0.0, 0.0, 1.0, 7.0),
            (1.0, 6.0, 4.0, 7.0),
            (4.0, 4.0, 5.0, 6.0),
            (1.0, 3.0, 4.0, 4.0),
            (3.0, 0.0, 4.0, 3.0),
            (4.0, 0.0, 5.0, 1.0),
        ],
        &[
            (0.0, 1.0, 1.0, 6.0),
            (1.0, 6.0, 5.0, 7.0),
            (1.0, 0.0, 4.0, 1.0),
            (4.0, 1.0, 5.0, 4.0),
            (2.0, 3.0, 5.0, 4.0),
        ],
    ];
    let cell = h / 7.0;
    // The can is about 3.3 times round as it is tall: cells are square on it.
    let cell_u = cell / 3.3;
    for (k, rects) in letters.iter().enumerate() {
        let lx = (u - u0) / cell_u - k as f32 * 6.0;
        let ly = (v - v0) / cell;
        for &(x0, y0, x1, y1) in *rects {
            if lx >= x0 && lx < x1 && ly >= y0 && ly < y1 {
                return 1.0;
            }
        }
    }
    0.0
}

/// The can, with its label baked.
fn can_material() -> StandardMaterial {
    let mut m = StandardMaterial::new(Color::from_hex(0xd6d8dc))
        .with_metalness(1.0)
        .with_roughness(0.28);
    let soft = |d: f32| (d * 400.0).clamp(0.0, 1.0); // antialiased edge
    bake_layers(
        &mut m,
        &[
            MaterialLayer::new(
                mask(|_, v| soft(v - 0.14) * soft(0.86 - v)),
                MaskChannel::Red,
            )
            .with_color(Color::from_hex(0x0d2a6b))
            .with_roughness(0.55)
            .with_metalness(0.15),
            MaterialLayer::new(
                mask(|u, v| {
                    let band = (v - 0.25 - 0.08 * (u * std::f32::consts::TAU * 2.0).sin()).abs();
                    soft(0.045 - band)
                }),
                MaskChannel::Red,
            )
            .with_color(Color::from_hex(0x9be22d))
            .with_roughness(0.5),
            MaterialLayer::new(
                mask(|u, v| lettering(u, v, 0.35, 0.42, 0.3)),
                MaskChannel::Red,
            )
            .with_color(Color::from_hex(0xf4f4f0))
            .with_roughness(0.2),
        ],
        None,
    );
    m
}

fn build() -> (Scene, PerspectiveCamera, threers::core::ObjectId) {
    let mut scene = Scene::new();
    scene.background = Color::from_hex(0x15171c);
    // Something for the aluminium to reflect: three.js's studio room.
    scene.environment = Some(threers::extras::RoomEnvironment::pmrem(128));
    scene.add_light(AmbientLight::new(Color::from_hex(0x9aa4b8), 0.2));
    let mut key = Object3D::light(Light::Directional({
        let mut l = DirectionalLight::new(Color::from_hex(0xfff3e2), 2.2);
        l.cast_shadow = true;
        l
    }));
    key.position = Vector3::new(3.0, 4.0, 5.0);
    scene.add(key);
    let mut rim = SpotLight::new(Color::from_hex(0xb8d4ff), 60.0);
    rim.angle = 0.5;
    rim.penumbra = 0.6;
    rim.direction = Vector3::new(0.6, -0.5, 1.0).normalize();
    let mut rim = Object3D::light(Light::Spot(rim));
    rim.position = Vector3::new(-3.0, 3.0, -4.0);
    scene.add(rim);

    let mut can = Object3D::mesh(Mesh::new(
        CylinderGeometry::new(0.5, 0.5, 1.65, 128, 1, false, 0.0, std::f32::consts::TAU),
        can_material().into(),
    ));
    can.position = Vector3::new(0.0, 0.825, 0.0);
    can.quaternion = Euler::new(0.0, FRONT, 0.0).to_quaternion();
    can.cast_shadow = true;
    let can_id = scene.add(can);

    let mut floor = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(12.0, 12.0),
        StandardMaterial::new(Color::from_hex(0x3a3d44))
            .with_roughness(0.8)
            .with_metalness(0.0)
            .into(),
    ));
    floor.quaternion = Euler::new(-std::f32::consts::FRAC_PI_2, 0.0, 0.0).to_quaternion();
    floor.receive_shadow = true;
    scene.add(floor);

    let mut camera = PerspectiveCamera::new(35.0, 960.0 / 640.0, 0.1, 100.0);
    camera.position = Vector3::new(0.0, 1.5, 4.2);
    camera.look_at(Vector3::new(0.0, 0.8, 0.0));
    (scene, camera, can_id)
}

fn main() {
    env_logger::init();
    // `--snapshot out.png`: the opening frame, headless, instead of a window.
    if let Some(path) = std::env::args().skip_while(|a| a != "--snapshot").nth(1) {
        let (mut scene, camera, _) = build();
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
        .with_title("threers — layered material")
        .with_inner_size(threers::window::dpi::LogicalSize::new(960, 640));
    threers::sketch::run_window(attributes, move |window| {
        let mut view = WindowRenderer::new(window.clone()).expect("a GPU for the window");
        let (mut scene, mut camera, can_id) = build();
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
                        // Turn the can slowly to show the label round it.
                        if let Some(can) = scene.get_mut(can_id) {
                            let a = FRONT + start.elapsed().as_secs_f32() * 0.4;
                            can.quaternion = Euler::new(0.0, a, 0.0).to_quaternion();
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
