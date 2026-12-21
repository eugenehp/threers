//! A threers-ecs game as an Android app. The game is [`build`]; Android starts
//! it at `android_main`, and `cargo run -p threers-android-demo` runs the same
//! game on a desktop. See `docs/android.md` for building the APK.

use threers_ecs::prelude::*;
use threers_ecs::script::{Script, Scripting};
use threers_ecs::touch::TouchControls;

struct Player;
impl Component for Player {}

fn drive(w: &mut World) {
    let input = w.resource::<Input>();
    let (x, y) = (input.axis("move_x"), input.axis("move_y"));
    let dt = w.resource::<Time>().delta;
    w.each::<(Node, With<Player>)>(|(node, _)| {
        node.position = node.position + Vector3::new(x, 0.0, -y) * (6.0 * dt);
    });
}

/// The game, on any platform.
pub fn build(app: &mut App) {
    app.plugin(Scripting)
        .plugin(TouchControls::new().stick("move_x", "move_y"))
        .plugin(ChaseCamera::new().distance(9.0).height(5.0))
        .fixed_system(drive);
    app.world
        .resource_mut::<Input>()
        .bind_axis("move_x", Key::KeyA, Key::KeyD)
        .bind_axis("move_y", Key::KeyS, Key::KeyW);

    let w = &mut app.world;
    w.scene.background = Color::from_hex(0x9cc7e6);
    w.sun(Vector3::new(-1.0, -2.0, -1.0), 3.0, 40.0);
    w.scene.add_light(AmbientLight::new(Color::WHITE, 0.6));
    w.mesh(
        PlaneGeometry::new(60.0, 60.0),
        StandardMaterial::new(Color::from_hex(0x4c8a3f)),
    )
    .rotated(Quaternion::from_axis_angle(
        Vector3::new(1.0, 0.0, 0.0),
        -std::f32::consts::FRAC_PI_2,
    ))
    .shadows(false, true);
    let player = w
        .mesh(
            BoxGeometry::new(1.0, 1.0, 1.0),
            StandardMaterial::new(Color::from_hex(0xd0603a)),
        )
        .at(Vector3::new(0.0, 0.5, 0.0))
        .shadows(true, false)
        .id();
    w.insert(player, (Player, CameraTarget));
    // A spinner, in a script, to show scripting runs on the device too.
    let spinner = w
        .mesh(
            BoxGeometry::new(0.6, 2.0, 0.6),
            StandardMaterial::new(Color::from_hex(0x3a6fd0)),
        )
        .at(Vector3::new(3.0, 1.0, -3.0))
        .id();
    w.insert(
        spinner,
        Script::new("fn update(dt) { this.rotation.y += dt; }"),
    );
}

/// Runs the game in a window.
pub fn run() {
    let mut app = App::new();
    build(&mut app);
    threers_ecs::window::run(app, WindowOptions::new("threers"));
}

/// Where Android starts the app.
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
fn android_main(app: threers_ecs::window::AndroidApp) {
    threers_ecs::window::set_android_app(app);
    run();
}
