# From winit

Part of the [threers](../README.md) documentation.

threers used [winit](https://docs.rs/winit) until 0.1.8. Its windows are now its
own, [`threers::window`](windows.md), and winit is no longer a dependency.

**If you use `sketch`**, nothing changes. **If you called `run_window`**, change
the imports. **If you ran winit yourself**, either move as below, or keep it
and draw with [`SurfaceRenderer`](#keeping-winit).

## Why

- winit has no visionOS window; this has.
- On a Mac, asking winit's window for its size from a drawing thread waits for
  the main one. Here it answers from the last event, on any thread.
- Toolbars, sidebars, menus, dialogs and the Dock need the window's own code.
  winit leaves them to you; here they are [Rust calls](desktop-apps.md), on a Mac,
  Windows and Linux, and so is making an installed app.
- There are no versions to match: a program had to have the winit that threers
  had.

## The same program in both

winit 0.30:

```rust,ignore
use std::sync::Arc;
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::window::{Window, WindowId};

#[derive(Default)]
struct App {
    window: Option<Arc<Window>>,
    view: Option<View>, // the renderer
}

impl ApplicationHandler for App {
    fn resumed(&mut self, target: &ActiveEventLoop) {
        let attributes = Window::default_attributes().with_title("demo");
        let window = Arc::new(target.create_window(attributes).unwrap());
        self.view = Some(View::new(window.clone()));
        self.window = Some(window);
    }

    fn window_event(&mut self, target: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let (Some(window), Some(view)) = (&self.window, &mut self.view) else { return };
        match event {
            WindowEvent::CloseRequested => target.exit(),
            WindowEvent::Resized(size) => view.resize(size.width, size.height),
            WindowEvent::RedrawRequested => {
                view.draw();
                window.request_redraw();
            }
            _ => {}
        }
    }
}

fn main() {
    EventLoop::new().unwrap().run_app(&mut App::default()).unwrap();
}
```

`threers::window`:

```rust,no_run
use threers::prelude::*;
use threers::renderer::WindowRenderer;
use threers::window::event::{Event, WindowEvent};
use threers::window::{run_window, Window};

fn main() {
    let attributes = Window::default_attributes().with_title("demo");
    run_window(attributes, |window| {
        let mut view = WindowRenderer::new(window.clone()).unwrap();
        let mut scene = Scene::new();
        let mut camera = PerspectiveCamera::new(50.0, view.aspect(), 0.1, 100.0);
        move |event, target| {
            let Event::WindowEvent { event, .. } = event else { return };
            match event {
                WindowEvent::CloseRequested => target.exit(),
                WindowEvent::Resized(size) => {
                    view.resize(size.width, size.height);
                    camera.set_aspect(view.aspect());
                }
                WindowEvent::RedrawRequested => {
                    view.render(&mut scene, &camera);
                    window.request_redraw();
                }
                _ => {}
            }
        }
    });
}
```

The window is there before the handler is, so nothing is an `Option`. An
`ApplicationHandler` with a good deal in it becomes a struct with one method,
`fn handle(&mut self, event: Event, target: &ActiveEventLoop)`, and
`event_loop::run(move |event, target| app.handle(event, target))`: see
[`examples/window.rs`](../examples/window.rs).

## Where each thing went

Most names are the same, under `threers::window`.

| winit 0.30 | `threers::window` |
|---|---|
| `winit::window::{Window, CursorIcon, …}` | `window::{Window, CursorIcon, …}` |
| `winit::{event, event_loop, keyboard, dpi}` | `window::{event, event_loop, keyboard, dpi}` |
| `EventLoop::new()?.run_app(&mut app)` | `event_loop::run(\|event, target\| …)` |
| `Event<T>` | `Event` |

| `ApplicationHandler` | `Event` |
|---|---|
| `new_events(cause)` | `NewEvents(cause)` |
| `resumed`, `suspended` | `Resumed`, `Suspended` |
| `window_event(id, event)` | `WindowEvent { window_id, event }` |
| `device_event(id, event)` | `DeviceEvent { event }` |
| `about_to_wait`, `exiting` | `AboutToWait`, `LoopExiting` |
| `memory_warning` | `MemoryWarning` |
| `user_event(T)` | your own channel: [Threads](windows.md#threads) |

| winit's call | Here |
|---|---|
| `EventLoopProxy::send_event` | a channel, and `window.request_redraw()` to wake the loop |
| `modifiers.state()` | `modifiers` itself |
| `window.outer_position()?` | `window.outer_position()`, an `Option` |
| `window.fullscreen().is_some()` | `window.is_fullscreen()` |
| `set_fullscreen(Some(Fullscreen::Borderless(None)))` | `set_fullscreen(true)` |
| `current_monitor()?.refresh_rate_millihertz()` | `window.refresh_rate()`, in hertz |
| `focus_window()` | `focus()` |
| `with_name(class, _)` on X11 and Wayland | `with_app_id(class)` |
| `with_fullsize_content_view(true)` and the two with it | `with_contents_under_title_bar(true)` |
| `EventLoopBuilderExtAndroid::with_android_app` | `window::android::set_app`: [Android](android.md) |

These are in `window::desktop`, for a Mac, Windows and, [as far as it
lets them](desktop-apps.md#on-each-system), Linux:

| winit | `window::desktop` |
|---|---|
| `with_blur` | `Looks::backdrop` |
| `with_window_level` | `Looks::level` |
| `with_theme` | `Looks::theme` |
| `with_enabled_buttons` | `Looks::buttons` |
| `with_max_inner_size`, `with_resize_increments` | `Looks::max_size`, `resize_step` |
| `with_content_protected`, `set_cursor_hittest` | `Looks`'s capture and click-through settings |
| `available_monitors` | `displays` |
| `request_user_attention` | `request_attention` |

## What behaves differently

- **Closures own what they use** (`'static`): add `move`. What the loop leaves
  behind goes out through an `Arc` or a channel.
- **Events carry no device ids**, and there is no `Event::UserEvent`.
- **The loop can run again.** After `run` returns, another may be run in the
  same program, except on iOS and visionOS, where the app ends with it.
- **Setters do not answer.** `request_inner_size` returns nothing; a `Resized`
  says what the size became.
- **Nothing is linked on Linux.** Wayland, X11 and `libdecor` are opened when
  needed, so one build runs with any of them.

## What it does not have

Pictures of your own as the pointer, `set_cursor_position`, full screen in
another video mode, `drag_resize_window`, `pump_events` and `run_on_demand`, Redox, and the
web. In a browser threers draws on your page's canvas: [Web](web.md). If you
need one of the others, keep winit.

## Keeping winit

Build threers without `sketch`, and give `SurfaceRenderer` your window. It takes
any with raw-window-handle 0.6 handles, so also tao's and Tauri's:

```toml
threers = { version = "0.1", default-features = false, features = ["render"] }
winit = "0.30"
```

```rust,ignore
let gpu = SurfaceGpu::new()?;
let size = window.inner_size();
let mut view = SurfaceRenderer::new(
    &gpu, window.clone(), size.width, size.height, SurfaceOptions::default(),
)?;
view.render(&mut scene, &camera);
```

[Embedding](embedding.md) has the rest.
