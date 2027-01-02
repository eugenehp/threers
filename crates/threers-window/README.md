# threers-window

Windows, input and the event loop for [threers](https://threers.dev), or for
any renderer that takes a [raw window handle](https://docs.rs/raw-window-handle):
macOS, iOS, visionOS, Windows, Linux and FreeBSD (Wayland and X11), and Android.

```rust,no_run
use threers_window::event::{Event, WindowEvent};
use threers_window::{Window, run_window};

run_window(Window::default_attributes().with_title("demo"), |window| {
    move |event, target| match event {
        Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => target.exit(),
        Event::WindowEvent { event: WindowEvent::RedrawRequested, .. } => { /* draw */ }
        Event::AboutToWait => window.request_redraw(),
        _ => {}
    }
});
```

- A `Window`'s methods may be called from any thread, and asking it for its
  size or scale never waits for the main one.
- Each backend is the system's own library. On Linux none is linked: Wayland,
  X11 and `libdecor` (title bars on GNOME) are opened when they are needed.
- On a Mac, Windows and Linux, `desktop` has sidebars, toolbars, menus, dialogs,
  the Dock or the taskbar, notifications, global shortcuts and screen readers,
  and `desktop::Bundle` makes an installed app of the program: a signed `.app`,
  an entry in the Start menu, or a `.desktop` file and a `.deb`. All of it is
  Rust calls.
- A program can also be a view in a SwiftUI app: `swiftui_app!` and
  [`swift/ThreersWindow.swift`](swift/ThreersWindow.swift).

`cargo run --example events` prints everything that happens to a window. The
[guide](https://github.com/eugenehp/threers/blob/main/docs/windows.md) explains
the loop, input and threads, and the differences between systems. There is one
for [moving from winit](https://github.com/eugenehp/threers/blob/main/docs/from-winit.md)
and one for [desktop apps](https://github.com/eugenehp/threers/blob/main/docs/desktop-apps.md).

MIT licence.
