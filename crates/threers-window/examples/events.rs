//! Prints everything that happens to a window.
//!
//! ```sh
//! cargo run -p threers-window --example events
//! ```
//!
//! F: full screen · M: maximise · L: lock the pointer · C: next cursor ·
//! I: input method on or off · Escape: quit. `--frames N` quits after N.

#[path = "support/paint.rs"]
mod paint;

use threers_window::event::{Event, WindowEvent};
use threers_window::keyboard::{Key, NamedKey};
use threers_window::{run_window, CursorGrabMode, CursorIcon, Window};

fn main() {
    let mut args = std::env::args().skip_while(|a| a != "--frames").skip(1);
    let limit: Option<u32> = args.next().and_then(|n| n.parse().ok());
    let icons = [
        CursorIcon::Default,
        CursorIcon::Pointer,
        CursorIcon::Text,
        CursorIcon::Crosshair,
        CursorIcon::NwseResize,
        CursorIcon::Wait,
    ];
    let attributes = Window::default_attributes().with_title("threers-window: events");
    run_window(attributes, move |window| {
        println!(
            "window {:?} at {:?}, scale {}, theme {:?}, {:?} Hz",
            window.inner_size(),
            window.outer_position(),
            window.scale_factor(),
            window.theme(),
            window.refresh_rate()
        );
        window.request_redraw();
        let (mut frames, mut icon, mut ime, mut locked) = (0, 0, false, false);
        let mut paint = paint::Paint::new(&window);
        move |event, target| {
            let Event::WindowEvent { event, .. } = event else {
                if !matches!(event, Event::AboutToWait | Event::NewEvents(_)) {
                    println!("{event:?}");
                } else if limit.is_some() {
                    window.request_redraw();
                }
                return;
            };
            if event != WindowEvent::RedrawRequested {
                println!("{event:?}");
            }
            match event {
                WindowEvent::CloseRequested => target.exit(),
                WindowEvent::RedrawRequested => {
                    paint.draw(&window);
                    frames += 1;
                    if limit.is_some_and(|n| frames >= n) {
                        println!("{frames} frames");
                        target.exit();
                    }
                }
                WindowEvent::KeyboardInput { event: key } if key.state.is_pressed() => {
                    match key.logical_key.as_ref() {
                        Key::Named(NamedKey::Escape) => target.exit(),
                        Key::Character("f") => window.set_fullscreen(!window.is_fullscreen()),
                        Key::Character("m") => window.set_maximized(!window.is_maximized()),
                        Key::Character("l") => {
                            locked = !locked;
                            let mode = if locked {
                                CursorGrabMode::Locked
                            } else {
                                CursorGrabMode::None
                            };
                            let done = window
                                .set_cursor_grab(mode)
                                .or_else(|_| window.set_cursor_grab(CursorGrabMode::Confined));
                            println!("grab: {done:?}");
                        }
                        Key::Character("c") => {
                            icon = (icon + 1) % icons.len();
                            window.set_cursor(icons[icon]);
                        }
                        Key::Character("i") => {
                            ime = !ime;
                            window.set_ime_allowed(ime);
                            println!("input method: {ime}");
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
    });
}
