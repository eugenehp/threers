//! A small level to edit: press F1, click a crate, drag the arrows.
//!
//! cargo run -p threers-editor --example editor

use threers_ecs::prelude::*;
use threers_ecs::reflect;
use threers_editor::EditorPlugin;

/// Something the inspector can change.
#[derive(Default)]
struct Spin {
    speed: f32,
    on: bool,
}
impl Component for Spin {}
reflect!(Spin { speed, on });

fn spin(w: &mut World) {
    let dt = w.resource::<Time>().delta;
    w.each::<(Node, &Spin)>(|(node, s)| {
        if s.on {
            node.quaternion = node
                .quaternion
                .multiply(Quaternion::from_axis_angle(Vector3::UP, s.speed * dt));
        }
    });
}

fn main() {
    let mut app = App::new();
    app.world.register::<Spin>();
    app.plugin(EditorPlugin::new("editor-level.json"))
        .fixed_system(spin);
    let w = &mut app.world;
    w.resource_mut::<MainCamera>().0.position = Vector3::new(6.0, 5.0, 9.0);
    w.resource_mut::<MainCamera>().0.look_at(Vector3::ZERO);
    w.scene.background = Color::from_hex(0x9cc7e6);
    w.sun(Vector3::new(-1.0, -2.0, -1.0), 3.0, 30.0);
    w.scene.add_light(AmbientLight::new(Color::WHITE, 0.6));
    w.mesh(
        BoxGeometry::new(20.0, 0.2, 20.0),
        StandardMaterial::new(Color::from_hex(0x4c8a3f)),
    )
    .at(Vector3::new(0.0, -0.1, 0.0))
    .named("ground")
    .shadows(false, true);
    for i in 0..4 {
        let id = w
            .mesh(
                BoxGeometry::new(1.0, 1.0, 1.0),
                StandardMaterial::new(Color::from_hex(0xb07a42)),
            )
            .at(Vector3::new(i as f32 * 2.0 - 3.0, 0.5, 0.0))
            .named(format!("crate {}", i + 1))
            .shadows(true, true)
            .id();
        w.insert(
            id,
            Spin {
                speed: 1.0,
                on: i % 2 == 0,
            },
        );
    }
    threers_ecs::window::run(app, WindowOptions::new("threers editor"));
}
