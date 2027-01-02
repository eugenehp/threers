//! A real window on a Mac, given the events AppKit would give it. On the
//! main thread, so without the test harness.

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    mac::main()
}

#[cfg(target_os = "macos")]
mod mac {
    use std::cell::RefCell;
    use std::ptr::null_mut;
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::{NSPoint, NSRange, NSString};
    use threers_window::dpi::{LogicalSize, PhysicalSize};
    use threers_window::event::{ElementState, Event, Ime, MouseButton, StartCause, WindowEvent};
    use threers_window::event_loop::ControlFlow;
    use threers_window::keyboard::{Key, KeyCode, NamedKey, PhysicalKey};
    use threers_window::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use threers_window::{run_window, CursorGrabMode, CursorIcon, Window};

    type Id = *mut AnyObject;

    unsafe fn key(window: Id, down: bool, code: u16, chars: &str, plain: &str, flags: usize) {
        unsafe {
            let number: isize = msg_send![window, windowNumber];
            let event: Id = msg_send![class!(NSEvent),
                keyEventWithType: if down { 10usize } else { 11 },
                location: NSPoint::new(0.0, 0.0), modifierFlags: flags, timestamp: 0.0f64,
                windowNumber: number, context: null_mut::<AnyObject>(),
                characters: &*NSString::from_str(chars),
                charactersIgnoringModifiers: &*NSString::from_str(plain),
                isARepeat: false, keyCode: code];
            // Through the application, where ⌘'s releases are looked after.
            let app: Id = msg_send![class!(NSApplication), sharedApplication];
            let _: () = msg_send![app, sendEvent: event];
        }
    }

    unsafe fn mouse(window: Id, kind: usize, x: f64, y: f64) {
        unsafe {
            let number: isize = msg_send![window, windowNumber];
            let event: Id = msg_send![class!(NSEvent),
                mouseEventWithType: kind, location: NSPoint::new(x, y), modifierFlags: 0usize,
                timestamp: 0.0f64, windowNumber: number, context: null_mut::<AnyObject>(),
                eventNumber: 0isize, clickCount: 1isize, pressure: 1.0f32];
            let _: () = msg_send![window, sendEvent: event];
        }
    }

    pub fn main() {
        let log = Rc::new(RefCell::new(Vec::<Event>::new()));
        let seen = log.clone();
        let began = Instant::now();
        let mut frames = 0;
        let attributes = Window::default_attributes()
            .with_title("threers-window test")
            .with_inner_size(LogicalSize::new(400, 300));
        run_window(attributes, move |window| {
            let k = window.scale_factor();
            assert_eq!(
                window.inner_size(),
                LogicalSize::new(400, 300).to_physical(k),
                "the size asked for"
            );
            let RawWindowHandle::AppKit(h) = window.window_handle().unwrap().as_raw() else {
                panic!("not AppKit's");
            };
            let view: Id = h.ns_view.as_ptr().cast();
            let native: Id = unsafe { msg_send![view, window] };
            window.request_redraw();
            move |event, target| {
                assert!(began.elapsed() < Duration::from_secs(30), "stuck");
                if event != Event::AboutToWait {
                    log.borrow_mut().push(event.clone());
                }
                match event {
                    Event::WindowEvent {
                        event: WindowEvent::RedrawRequested,
                        ..
                    } => frames += 1,
                    Event::NewEvents(StartCause::ResumeTimeReached { .. }) => {
                        window.set_title("from a timer");
                        let _ = window.set_cursor_grab(CursorGrabMode::None);
                        // From another thread: heard, and not waited for.
                        let w = window.clone();
                        std::thread::spawn(move || {
                            assert_eq!(
                                w.inner_size(),
                                PhysicalSize::new(500, 350)
                                    .to_logical::<u32>(1.0)
                                    .to_physical(k)
                            );
                            assert!(w.window_handle().is_err(), "a view off the main thread");
                            w.set_title("from a thread");
                            w.request_inner_size(LogicalSize::new(320, 240));
                        })
                        .join()
                        .unwrap();
                    }
                    Event::WindowEvent {
                        event: WindowEvent::Resized(s),
                        ..
                    } if s == LogicalSize::new(320, 240).to_physical(k) => target.exit(),
                    _ => return,
                }
                if frames != 1 {
                    return;
                }
                frames = 100;
                assert!(
                    window.set_cursor_grab(CursorGrabMode::Confined).is_err(),
                    "a Mac cannot confine the pointer"
                );
                for icon in [CursorIcon::NwseResize, CursorIcon::Help, CursorIcon::Wait] {
                    window.set_cursor(icon);
                }
                window.set_cursor_visible(false);
                window.set_cursor_visible(true);
                unsafe {
                    let _: () = msg_send![native, makeKeyAndOrderFront: null_mut::<AnyObject>()];
                    mouse(native, 5, 10.0, 290.0); // moved
                    mouse(native, 1, 10.0, 290.0); // left down
                    mouse(native, 2, 10.0, 290.0); // left up
                    key(native, true, 0x00, "a", "a", 0);
                    key(native, false, 0x00, "a", "a", 0);
                    key(native, true, 0x24, "\r", "\r", 0);
                    key(native, false, 0x24, "\r", "\r", 0);
                    // An input method: composes, then puts in.
                    window.set_ime_allowed(true);
                    let marked = NSString::from_str("に");
                    let _: () = msg_send![view, setMarkedText: &*marked,
                        selectedRange: NSRange::new(1, 0),
                        replacementRange: NSRange::new(0, 0)];
                    let is: bool = msg_send![view, hasMarkedText];
                    assert!(is);
                    let _: () = msg_send![view, insertText: &*NSString::from_str("日"),
                        replacementRange: NSRange::new(0, 0)];
                    // Plain typing is still keys, and told once.
                    key(native, true, 0x0b, "b", "b", 0);
                    key(native, false, 0x0b, "b", "b", 0);
                    window.set_ime_allowed(false);
                }
                window.request_inner_size(LogicalSize::new(500, 350));
                target.set_control_flow(ControlFlow::WaitUntil(
                    Instant::now() + Duration::from_millis(100),
                ));
            }
        });

        let log = seen.borrow();
        let k = |e: &&Event| match e {
            Event::WindowEvent { event, .. } => Some(event.clone()),
            _ => None,
        };
        let window: Vec<WindowEvent> = log.iter().filter_map(|e| k(&e)).collect();
        assert_eq!(log.first(), Some(&Event::Resumed), "{log:?}");
        assert_eq!(log.last(), Some(&Event::LoopExiting), "{log:?}");
        for state in [ElementState::Pressed, ElementState::Released] {
            let button = MouseButton::Left;
            assert!(
                window.contains(&WindowEvent::MouseInput { state, button }),
                "{window:#?}"
            );
        }
        let scale = |l: f64| {
            window.iter().any(|e| {
                matches!(e, WindowEvent::CursorMoved { position } if (position.y / position.x - l).abs() < 1e-6)
            })
        };
        assert!(scale(1.0), "10 from the left and from the top: {window:#?}");
        let keys: Vec<_> = window
            .iter()
            .filter_map(|e| match e {
                WindowEvent::KeyboardInput { event } => Some((
                    event.physical_key,
                    event.logical_key.clone(),
                    event.text.clone(),
                    event.state,
                )),
                _ => None,
            })
            .collect();
        use ElementState::{Pressed, Released};
        let code = PhysicalKey::Code;
        let c = |s: &str| Key::Character(s.to_string());
        let t = |s: &str| Some(s.to_string());
        assert_eq!(
            keys,
            [
                (code(KeyCode::KeyA), c("a"), t("a"), Pressed),
                (code(KeyCode::KeyA), c("a"), None, Released),
                (
                    code(KeyCode::Enter),
                    Key::Named(NamedKey::Enter),
                    t("\r"),
                    Pressed
                ),
                (
                    code(KeyCode::Enter),
                    Key::Named(NamedKey::Enter),
                    None,
                    Released
                ),
                (code(KeyCode::KeyB), c("b"), t("b"), Pressed),
                (code(KeyCode::KeyB), c("b"), None, Released),
            ]
        );
        let ime: Vec<_> = window
            .iter()
            .filter_map(|e| match e {
                WindowEvent::Ime(i) => Some(i.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(
            ime,
            [
                Ime::Enabled,
                Ime::Preedit("に".into(), Some((3, 3))),
                Ime::Preedit(String::new(), None),
                Ime::Commit("日".into()),
                Ime::Disabled,
            ]
        );
        println!("macOS window: ok ({} events)", log.len());
    }
}
