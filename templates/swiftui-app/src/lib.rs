//! A threers sketch shown inside a SwiftUI app. `app/App.swift` is the app.

use std::sync::atomic::{AtomicU32, Ordering};

use threers::prelude::*;
use threers::sketch::{sketch, Frame, SketchOptions};

/// Turns a second, as the bits of an `f32`: SwiftUI's slider sets it.
static SPEED: AtomicU32 = AtomicU32::new(0x3e80_0000); // 0.25

/// Called from `App.swift`.
#[unsafe(no_mangle)]
extern "C" fn app_set_speed(turns_a_second: f32) {
    SPEED.store(turns_a_second.to_bits(), Ordering::Relaxed);
}

/// What is in the view: any program that `sketch` or `run_window` runs.
fn app() {
    sketch(SketchOptions::new("threers"), |s| {
        let cube = s.scene.add_mesh(
            BoxGeometry::new(1.2, 1.2, 1.2),
            StandardMaterial::new(Color::from_hex(0xff6633)).into(),
        );
        s.scene.add_light(AmbientLight::new(Color::WHITE, 0.4));
        s.scene.add_light(DirectionalLight::new(Color::WHITE, 2.5));
        s.camera.position = Vector3::new(2.5, 2.0, 3.5);
        s.camera.look_at(Vector3::ZERO);

        let mut angle = 0.0;
        move |f: &mut Frame| {
            angle +=
                f.delta * f32::from_bits(SPEED.load(Ordering::Relaxed)) * std::f32::consts::TAU;
            if let Some(cube) = f.scene.get_mut(cube) {
                cube.quaternion = Euler::new(0.0, angle, 0.0).to_quaternion();
            }
        }
    });
}

threers::window::swiftui_app!(app);
