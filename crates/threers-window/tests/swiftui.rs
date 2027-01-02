//! A program in a view given to SwiftUI, on a Mac: here AppKit stands in for
//! SwiftUI, which does with the view what this does. On the main thread, so
//! without the test harness.

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    mac::main()
}

#[cfg(target_os = "macos")]
mod mac {
    use std::cell::RefCell;
    use std::ffi::c_void;
    use std::rc::Rc;

    use objc2::rc::{Allocated, Retained};
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
    use threers_window::dpi::PhysicalSize;
    use threers_window::event::{Event, WindowEvent};
    use threers_window::{run_window, swiftui, Window};

    thread_local! {
        static SEEN: Rc<RefCell<Vec<Event>>> = Rc::default();
    }

    fn program() {
        let seen = SEEN.with(Rc::clone);
        let attributes = Window::default_attributes().with_title("not this one's to say");
        run_window(attributes, move |window| {
            let size = window.inner_size();
            assert!(size.width > 0 && size.height > 0, "it opens with its size");
            // Drawn without asking: a sketch waits for that.
            move |event, _| {
                let _ = &window;
                seen.borrow_mut().push(event);
            }
        });
        // It has returned at once: SwiftUI's loop is the one that runs.
    }

    fn spin(seconds: f64) {
        unsafe {
            let until: *mut AnyObject =
                msg_send![class!(NSDate), dateWithTimeIntervalSinceNow: seconds];
            let run: *mut AnyObject = msg_send![class!(NSRunLoop), currentRunLoop];
            let _: () = msg_send![run, runUntilDate: until];
        }
    }

    fn show(host: &AnyObject, size: (f64, f64)) -> Retained<AnyObject> {
        let view: *mut c_void = swiftui::open(program);
        assert!(!view.is_null());
        assert!(swiftui::open(program).is_null(), "one at a time");
        unsafe {
            let view: Retained<AnyObject> = Retained::from_raw(view.cast()).unwrap();
            // SwiftUI puts it in first and gives it a size after.
            let content: *mut AnyObject = msg_send![host, contentView];
            let _: () = msg_send![content, addSubview: &*view];
            spin(0.05);
            assert!(SEEN.with(|s| s.borrow().is_empty()), "no size yet");
            let _: () = msg_send![&*view, setFrameSize: NSSize::new(size.0, size.1)];
            assert!(
                SEEN.with(|s| s.borrow().is_empty()),
                "not inside its layout"
            );
            spin(0.3);
            view
        }
    }

    pub fn main() {
        unsafe {
            let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
            let _: bool = msg_send![app, setActivationPolicy: 1isize];
            let host: Allocated<AnyObject> = msg_send![class!(NSWindow), alloc];
            let host: Retained<AnyObject> = msg_send![host,
                initWithContentRect: NSRect::new(NSPoint::new(100.0, 100.0), NSSize::new(400.0, 300.0)),
                styleMask: 15usize, backing: 2usize, defer: false];
            let _: () = msg_send![&*host, setReleasedWhenClosed: false];
            let _: () = msg_send![&*host, setTitle: &*NSString::from_str("the app's")];
            let _: () = msg_send![&*host, orderFrontRegardless];
            let scale: f64 = msg_send![&*host, backingScaleFactor];

            // Shown, taken away, and shown again.
            for round in 0..2 {
                let view = show(&host, (200.0, 100.0));
                let _: () = msg_send![&*view, setFrameSize: NSSize::new(300.0, 100.0)];
                spin(0.1);
                swiftui::close();
                let _: () = msg_send![&*view, removeFromSuperview];
                spin(0.05);

                let seen = SEEN.with(|s| std::mem::take(&mut *s.borrow_mut()));
                assert_eq!(seen.first(), Some(&Event::Resumed), "{round}: {seen:?}");
                let is = |e: WindowEvent| {
                    seen.iter()
                        .position(|s| matches!(s, Event::WindowEvent { event, .. } if *event == e))
                        .unwrap_or_else(|| panic!("{round}: no {e:?} in {seen:?}"))
                };
                let drawn = is(WindowEvent::RedrawRequested);
                let wider = PhysicalSize::new((300.0 * scale) as u32, (100.0 * scale) as u32);
                let resized = is(WindowEvent::Resized(wider));
                let closed = is(WindowEvent::CloseRequested);
                assert!(drawn < resized && resized < closed, "{round}: {seen:?}");
                assert_eq!(seen.last(), Some(&Event::LoopExiting), "{round}: {seen:?}");
            }
            let title: Retained<NSString> = msg_send![&*host, title];
            assert_eq!(title.to_string(), "the app's");
        }
        println!("a view in another's window: ok");
    }
}
