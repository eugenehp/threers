//! Eight-ball on a 9 ft table, with ball physics after Dr. Dave Alciatore's
//! technical proofs (<https://drdavepoolinfo.com/technical-proof/>): squirt,
//! slide turning to roll, throw, spin transfer, draw off the cushion. The
//! models, and the proofs they come from, are in `pool/physics.rs`; the game,
//! scene and HUD in `pool/game.rs`, which `crates/threers-pool` also runs in a
//! browser (`web/pool/build.sh`).
//!
//! ```text
//! cargo run --release --example pool
//! ```
//!
//! Mouse: aim · hold the left button and let go to shoot, the longer the
//! harder, or pull the bar on the right down and let go · arrow keys, or the
//! cue ball in the corner: where the tip meets the cue ball (english, follow
//! and draw; 0 centres it) · right-drag: orbit · scroll: zoom · V: behind the
//! cue ball or over the table · N: new game. By touch: a finger aims (and
//! carries the ball in hand), the bar shoots, two fingers orbit and pinch to
//! zoom, and the view and new game buttons stand in for the keys.
//!
//! `--still <png>` renders one frame without a window instead: the table
//! after a break, lined up on the next shot.
//!
//! The rules are eight-ball's, simplified: the first ball the cue ball hits
//! must be one of yours (the 8 once your group is down), a foul gives ball in
//! hand anywhere, and the 8 potted early loses. There is no call-your-pocket
//! and no rail-after-contact rule; an 8 on the break is spotted again.

#[path = "pool/game.rs"]
mod game;
#[path = "pool/physics.rs"]
mod physics;

use game::{build_scene, hud, overview, sync_scene, App, Button, Game, Key, Phase, Pointer};
use physics::{v3, R};
use std::time::Instant;

use threers::overlay::Overlay;
use threers::renderer::WindowRenderer;
use threers::window::event::{
    ElementState, Event as WindowSystemEvent, MouseButton, MouseScrollDelta, WindowEvent,
};
use threers::window::keyboard::{Key as WindowKey, NamedKey};
use threers::PerspectiveCamera;

/// The table after a break, lined up on the next shot, rendered headless.
fn still(path: &str) {
    let mut game = Game::new(7);
    game.aim = v3(1.0, 0.004, 0.0).norm();
    game.shoot(1.0);
    while game.table.moving() {
        game.table.step();
    }
    game.settle();
    if game.table.balls[0].on_table {
        game.phase = Phase::Aiming;
    } else {
        game.place(v3(-0.6, 0.1, 0.0), false);
        game.phase = Phase::Aiming;
    }
    let c = game.cue();
    let target = (1..16)
        .filter(|&n| game.table.balls[n].on_table)
        .min_by(|&a, &b| {
            let d = |n: usize| (game.table.balls[n].pos - c).len();
            d(a).total_cmp(&d(b))
        })
        .unwrap();
    game.aim = (game.table.balls[target].pos - c)
        .norm()
        .rotate(0.25 * R / (game.table.balls[target].pos - c).len());
    (game.side, game.height) = (0.2, -0.3);
    let (mut scene, scenery) = build_scene(&game);
    let power = Some(0.45);
    sync_scene(&mut scene, &scenery, &game, power);

    let (w, h) = (1600u32, 1000u32);
    let mut camera = PerspectiveCamera::new(42.0, w as f32 / h as f32, 0.02, 30.0);
    overview(&mut camera);
    let mut hr = threers::HeadlessRenderer::builder()
        .size(w, h)
        .color_format(threers::wgpu::TextureFormat::Rgba8Unorm)
        .build()
        .expect("a GPU adapter");
    hr.set_msaa(4);
    let mut rgba = hr.render_to_rgba(&mut scene, &camera);
    let mut overlay = Overlay::new(w, h);
    hud(&mut overlay, &game, power, 1.25, false);
    for (px, o) in rgba
        .chunks_exact_mut(4)
        .zip(overlay.pixels().chunks_exact(4))
    {
        let a = o[3] as f32 / 255.0;
        for k in 0..3 {
            px[k] = (px[k] as f32 * (1.0 - a) + o[k] as f32 * a).round() as u8;
        }
    }
    std::fs::write(path, threers::utils::png::encode_png(w, h, &rgba)).expect("write the still");
    println!("wrote {path}");
}

fn main() {
    env_logger::init();
    let args: Vec<String> = std::env::args().collect();
    if let Some(i) = args.iter().position(|a| a == "--still") {
        still(args.get(i + 1).map(String::as_str).unwrap_or("pool.png"));
        return;
    }
    let attributes = threers::window::Window::default_attributes()
        .with_title("threers — pool")
        .with_inner_size(threers::window::dpi::LogicalSize::new(1280, 800));
    threers::sketch::run_window(attributes, move |window| {
        let mut view = WindowRenderer::new(window.clone()).expect("a GPU for the window");
        view.set_msaa(4);
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(1);
        let mut app = App::new(seed, view.size(), window.scale_factor());
        let start = Instant::now();
        let win = window.clone();

        move |event, target| {
            let WindowSystemEvent::WindowEvent { event, window_id } = event else {
                return;
            };
            if window_id != win.id() {
                return;
            }
            let now = start.elapsed().as_secs_f64();
            match event {
                WindowEvent::CloseRequested => target.exit(),
                // Focus gone mid-stroke: the button-up goes elsewhere.
                WindowEvent::Focused(false) => app.pointer_cancel(Pointer::MOUSE),
                WindowEvent::Resized(s) => {
                    view.resize(s.width, s.height);
                    app.resize(view.size(), win.scale_factor());
                }
                WindowEvent::KeyboardInput { event: key, .. }
                    if key.state == ElementState::Pressed =>
                {
                    let key = match key.logical_key.as_ref() {
                        WindowKey::Named(NamedKey::ArrowUp) => Key::Up,
                        WindowKey::Named(NamedKey::ArrowDown) => Key::Down,
                        WindowKey::Named(NamedKey::ArrowRight) => Key::Right,
                        WindowKey::Named(NamedKey::ArrowLeft) => Key::Left,
                        WindowKey::Named(NamedKey::Escape) => Key::Cancel,
                        WindowKey::Character("0") => Key::Centre,
                        WindowKey::Character("v" | "V") => Key::View,
                        WindowKey::Character("n" | "N") => Key::NewGame,
                        _ => return,
                    };
                    app.key(key);
                }
                WindowEvent::MouseInput { state, button, .. } => {
                    let button = match button {
                        MouseButton::Left => Button::Left,
                        MouseButton::Right => Button::Right,
                        _ => return,
                    };
                    match state {
                        ElementState::Pressed => app.pointer_down(Pointer::MOUSE, button, now),
                        ElementState::Released => app.pointer_up(Pointer::MOUSE, button, now),
                    }
                }
                WindowEvent::CursorMoved { position, .. } => {
                    app.pointer_move(Pointer::MOUSE, position.x, position.y);
                }
                // A touch screen: each finger a pointer of its own.
                WindowEvent::Touch(t) => {
                    use threers::window::event::TouchPhase;
                    let f = Pointer {
                        id: t.id as i32,
                        touch: true,
                    };
                    let (x, y) = (t.location.x, t.location.y);
                    match t.phase {
                        TouchPhase::Started => {
                            app.pointer_move(f, x, y);
                            app.pointer_down(f, Button::Left, now);
                        }
                        TouchPhase::Moved => app.pointer_move(f, x, y),
                        TouchPhase::Ended => app.pointer_up(f, Button::Left, now),
                        TouchPhase::Cancelled => app.pointer_cancel(f),
                    }
                }
                WindowEvent::MouseWheel { delta, .. } => app.wheel(match delta {
                    MouseScrollDelta::LineDelta(_, y) => y * 40.0,
                    MouseScrollDelta::PixelDelta(p) => p.y as f32,
                }),
                WindowEvent::RedrawRequested => {
                    app.frame(now);
                    view.render_frame(&mut app.scene, &app.camera, None, Some(&mut app.overlay));
                    win.request_redraw();
                }
                _ => {}
            }
        }
    });
}
