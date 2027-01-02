//! Grazing highlights at silhouettes (issue #12), with the fix on and off.
//!
//! Polished metal and clear-coated shapes turn under a low sun from behind
//! and a lamp close beside them. Where a surface turns away from the camera,
//! n · v runs through zero inside the edge's last pixel; GGX's visibility term
//! peaks there, and a highlight far thinner than the pixel used to land on a
//! few of them as white specks along the edge. threers now fades that
//! specular over the last pixel (`Renderer::set_silhouette_specular_fade`).
//!
//! ```text
//! cargo run --release --example silhouette_specular
//! cargo run --release --example silhouette_specular -- --png out.png
//! ```
//!
//! In the window, `F` switches the fade off and on (the title says which).
//! `--png` draws one frame both ways, side by side and enlarged 3× so the
//! pixels show: off on the left, on the right.

use std::time::Instant;

use threers::cameras::Camera;
use threers::geometries::{CapsuleGeometry, RoundedBoxGeometry, TorusGeometry};
use threers::lights::{DirectionalLight, Light, PointLight};
use threers::prelude::*;
use threers::renderer::WindowRenderer;

use threers::window::event::{ElementState, Event, WindowEvent};
use threers::window::keyboard::Key;

/// The shapes, by index into the scene, and how fast each turns.
struct Shapes(Vec<(ObjectId, f32)>);

fn scene() -> (Scene, Shapes) {
    let mut s = Scene::new();
    s.background = Color::from_hex(0x05070a);
    s.add_light(AmbientLight::new(Color::WHITE, 0.03));

    // A low sun behind the shapes and to the right: its light grazes the
    // edges the camera sees.
    let mut sun = DirectionalLight::new(Color::from_hex(0xfff1dd), 4.0);
    sun.direction = Vector3::new(-0.8, -0.25, 0.55).normalize();
    let mut sun = Object3D::light(Light::Directional(sun));
    sun.position = Vector3::new(8.0, 2.5, -5.5);
    s.add(sun);
    // A lamp close behind the row, where specks are worst.
    let mut lamp = Object3D::light(Light::Point(PointLight::new(
        Color::from_hex(0x9fc4ff),
        6.0,
    )));
    lamp.position = Vector3::new(-0.6, 1.4, -1.4);
    s.add(lamp);

    let metal = |hex| -> Material {
        StandardMaterial::new(Color::from_hex(hex))
            .with_metalness(1.0)
            .with_roughness(0.05)
            .into()
    };
    let coated = |hex| -> Material {
        let mut m = PhysicalMaterial::new(Color::from_hex(hex));
        m.roughness = 0.7;
        m.clearcoat = 1.0;
        m.clearcoat_roughness = 0.02;
        m.into()
    };
    let items: [(BufferGeometry, Material, f32, f32); 4] = [
        (
            RoundedBoxGeometry::new(1.2, 1.2, 1.2, 4, 0.12),
            metal(0xd8d8e0),
            -2.7,
            0.35,
        ),
        (
            SphereGeometry::new(0.75, 96, 48),
            coated(0x7a1020),
            -0.9,
            0.0,
        ),
        (
            TorusGeometry::new(0.6, 0.22, 48, 128, std::f32::consts::TAU),
            metal(0xe8c070),
            0.9,
            0.5,
        ),
        (
            CapsuleGeometry::new(0.4, 0.8, 16, 64),
            coated(0x103060),
            2.7,
            -0.4,
        ),
    ];
    let mut shapes = Vec::new();
    for (geometry, material, x, spin) in items {
        let mut o = Object3D::mesh(Mesh::new(geometry, material));
        o.position = Vector3::new(x, 0.0, 0.0);
        shapes.push((s.add(o), spin));
    }
    (s, Shapes(shapes))
}

fn pose(scene: &mut Scene, shapes: &Shapes, t: f32) {
    for &(id, spin) in &shapes.0 {
        if let Some(o) = scene.get_mut(id) {
            o.quaternion = Euler::new(0.6 + t * spin * 0.5, t * spin, 0.2).to_quaternion();
        }
    }
}

fn camera(aspect: f32) -> PerspectiveCamera {
    let mut c = PerspectiveCamera::new(24.0, aspect, 0.1, 100.0);
    c.position = Vector3::new(0.0, 0.8, 8.0);
    c.look_at(Vector3::new(0.0, 0.0, 0.0));
    c
}

fn main() {
    env_logger::init();
    let args: Vec<String> = std::env::args().collect();
    if let Some(i) = args.iter().position(|a| a == "--png") {
        let out = args
            .get(i + 1)
            .map(String::as_str)
            .unwrap_or("silhouette_specular.png");
        write_png(out);
        return;
    }
    pollster::block_on(run());
}

/// One frame with the fade off and on, side by side, each pixel 3×3.
fn write_png(out: &str) {
    const W: u32 = 400;
    const H: u32 = 160;
    const ZOOM: u32 = 3;
    let mut r = threers::HeadlessRenderer::builder()
        .size(W, H)
        .build()
        .expect("a GPU adapter");
    let (mut s, shapes) = scene();
    pose(&mut s, &shapes, 1.3);
    let cam = camera(W as f32 / H as f32);
    let mut halves = Vec::new();
    for fade in [false, true] {
        r.renderer().set_silhouette_specular_fade(fade);
        halves.push(r.render_to_rgba(&mut s, &cam));
    }
    let (ow, oh) = (2 * W * ZOOM + ZOOM, H * ZOOM);
    let mut img = vec![255u8; (ow * oh * 4) as usize];
    for (k, half) in halves.iter().enumerate() {
        for y in 0..oh {
            for x in 0..W * ZOOM {
                let src = (((y / ZOOM) * W + x / ZOOM) * 4) as usize;
                let dx = k as u32 * (W * ZOOM + ZOOM) + x;
                let dst = ((y * ow + dx) * 4) as usize;
                img[dst..dst + 4].copy_from_slice(&half[src..src + 4]);
            }
        }
    }
    std::fs::write(out, threers::utils::png::encode_png(ow, oh, &img)).expect("write the PNG");
    let changed = halves[0]
        .chunks(4)
        .zip(halves[1].chunks(4))
        .filter(|(a, b)| a != b)
        .count();
    println!(
        "{out}: fade off (left), on (right); {changed} of {} pixels differ",
        W * H
    );
}

async fn run() {
    let attributes = threers::window::Window::default_attributes()
        .with_title("threers — silhouette specular: fade on (F toggles)")
        .with_inner_size(threers::window::dpi::LogicalSize::new(1100, 500));
    threers::sketch::run_window(attributes, move |window| {
        let mut view = WindowRenderer::new(window.clone()).expect("a GPU for the window");
        let (mut scene, shapes) = scene();
        let mut camera = camera(view.aspect());
        let mut fade = true;
        let start = Instant::now();
        let win = window.clone();

        move |event, target| match event {
            Event::WindowEvent { event, window_id } if window_id == win.id() => match event {
                WindowEvent::CloseRequested => target.exit(),
                WindowEvent::Resized(size) => {
                    view.resize(size.width, size.height);
                    camera.set_aspect(view.aspect());
                }
                WindowEvent::KeyboardInput { event: key, .. }
                    if key.state == ElementState::Pressed
                        && matches!(key.logical_key.as_ref(), Key::Character("f" | "F")) =>
                {
                    fade = !fade;
                    win.set_title(&format!(
                        "threers — silhouette specular: fade {} (F toggles)",
                        if fade { "on" } else { "off" }
                    ));
                }
                WindowEvent::RedrawRequested => {
                    // The native Metal backend has no switch: it draws as
                    // three.js does.
                    if let Some(r) = view.renderer() {
                        r.set_silhouette_specular_fade(fade);
                    }
                    pose(&mut scene, &shapes, start.elapsed().as_secs_f32());
                    view.render(&mut scene, &camera);
                    win.request_redraw();
                }
                _ => {}
            },
            _ => {}
        }
    });
}
