# Windows

Part of the [threers](../README.md) documentation.

`threers::window` opens windows, reads input and runs the event loop. It is the
[`threers-window`](../crates/threers-window) crate, on by default with the
`sketch` feature, and works with any renderer that takes
[raw window handles](https://docs.rs/raw-window-handle).

- New to it: read on, and run `cargo run --release --example window`.
- Coming from winit, which threers used until 0.1.8: [From winit](from-winit.md).
- Sidebars, menus, dialogs, the Dock, notifications, an installed app: [Desktop apps](desktop-apps.md).

## Which one to use

| | You write | It does |
|---|---|---|
| `threers::sketch::sketch` | what a frame shows | the window, renderer, loop, pointer and overlay |
| `window::run_window` | a handler for one window | the window and the loop |
| `window::event_loop::run` | a handler, and the windows too | the loop |
| [`SurfaceRenderer`](embedding.md) | all of it, in winit, tao, Tauri… | only draws |

## One window

```rust,no_run
use threers::prelude::*;
use threers::renderer::WindowRenderer;
use threers::window::event::{Event, WindowEvent};
use threers::window::{Window, run_window};

let attributes = Window::default_attributes().with_title("demo");
run_window(attributes, |window| {
    // Once, when the window is there.
    let mut view = WindowRenderer::new(window.clone()).expect("a GPU");
    let mut scene = Scene::new();
    let mut camera = PerspectiveCamera::new(50.0, view.aspect(), 0.1, 100.0);

    // Then this, with everything that happens.
    move |event, target| match event {
        Event::WindowEvent { event, .. } => match event {
            WindowEvent::CloseRequested => target.exit(),
            WindowEvent::Resized(size) => {
                view.resize(size.width, size.height);
                camera.set_aspect(view.aspect());
            }
            WindowEvent::RedrawRequested => {
                view.render(&mut scene, &camera);
            }
            _ => {}
        },
        Event::AboutToWait => window.request_redraw(), // draw without end
        _ => {}
    }
});
```

`run_window` returns when the loop ends. What the two closures use they own:
add `move`.

## How the loop goes

The handler is one closure. It is never called from inside itself, and sees
things in the order they happened:

```text
NewEvents(Init) → Resumed ─┐
┌──────────────────────────┘
├→ NewEvents(why it woke)
│  WindowEvent, DeviceEvent, MenuCommand …   what happened
│  WindowEvent::RedrawRequested              each window that asked
│  AboutToWait                               all is done
└─ sleeps, as ControlFlow says               until target.exit() → LoopExiting
```

- **Open windows on `Resumed`.** On Android and iOS it comes again each time the
  app is back from the background. Android takes the surface away in between:
  call `WindowRenderer::suspend` on `Suspended` and `resume` on `Resumed`.
- **Draw on `RedrawRequested`.** `window.request_redraw()` asks for one; asking
  ten times before it comes gives one. It works from any thread and wakes the
  loop.
- **Sleep as `target.set_control_flow` says**, until told otherwise:

| | The loop sleeps |
|---|---|
| `ControlFlow::Wait`, the default | until something happens |
| `ControlFlow::WaitUntil(time)` | until then, or until something happens |
| `ControlFlow::Poll` | not at all |

For an animation, ask for a redraw in `AboutToWait`: presenting waits for the
display, so `Poll` is not needed. For a program that changes only when it is
used, ask for one when something has changed, and it takes no power in between.

## Several windows

`event_loop::run` opens none. Open them from the handler, then or later, and
tell them apart by `window_id`. A window closes when it is dropped, along with
the renderer that holds its `Arc`.

```rust,no_run
use std::collections::HashMap;
use threers::window::event::{Event, WindowEvent};
use threers::window::{event_loop, Window};

fn main() -> Result<(), threers::window::Error> {
    let mut windows = HashMap::new();
    event_loop::run(move |event, target| match event {
        Event::Resumed if windows.is_empty() => {
            for title in ["one", "two"] {
                let attributes = Window::default_attributes().with_title(title);
                let window = target.create_window(attributes).expect("a window");
                windows.insert(window.id(), window);
            }
        }
        Event::WindowEvent { window_id, event: WindowEvent::CloseRequested } => {
            windows.remove(&window_id);
            if windows.is_empty() {
                target.exit();
            }
        }
        _ => {}
    })
}
```

## Sizes

`PhysicalSize` and `PhysicalPosition` are pixels; `LogicalSize` and
`LogicalPosition` are what the system measures its own things in.
`window.scale_factor()` is how many of the first make one of the second. Ask
for a window in logical units. Events and `inner_size()` are physical, which is
what a renderer wants.

## Input

| For | Use |
|---|---|
| a shortcut, a letter | `KeyboardInput`, its `logical_key`: what the key means in the user's layout |
| a place on the keyboard (WASD) | `KeyboardInput`, its `physical_key` |
| typing | `KeyboardInput`'s `text`, and with `set_ime_allowed(true)` also `Ime`, which Chinese, Japanese and Korean need |
| modifiers | `ModifiersChanged`; keep the last |
| the pointer | `CursorMoved`, `MouseInput`, `MouseWheel` |
| looking round | `set_cursor_grab(Locked)` and `DeviceEvent::MouseMotion` |
| fingers | `Touch` on a screen; `PinchGesture` and `RotationGesture` on a trackpad |
| files | `HoveredFile`, `DroppedFile` |

X11 cannot lock the pointer and a Mac cannot confine it, so ask for one and
then the other:

```rust
use threers::window::{CursorGrabMode, Error, Window};

fn grab(window: &Window) -> Result<(), Error> {
    window
        .set_cursor_grab(CursorGrabMode::Locked)
        .or_else(|_| window.set_cursor_grab(CursorGrabMode::Confined))
}
```

## Threads

A `Window` is `Send` and `Sync`. What it says of itself (size, scale, focus) is
what the last event said, so asking never waits for the main thread. What it is
told from another thread is done soon after by the main one. Two things stay on
the main thread: running the loop, and, on a Mac and iOS, taking the window's
handle, as `WindowRenderer::new` does.

To hand the loop something from a thread, send it down a channel and ask for a
redraw:

```rust
use std::sync::{mpsc::{channel, Receiver}, Arc};
use threers::window::Window;

fn load(window: Arc<Window>) -> Receiver<Vec<u8>> {
    let (send, loaded) = channel();
    std::thread::spawn(move || {
        let _ = send.send(std::fs::read("model.glb").unwrap_or_default());
        window.request_redraw(); // wakes the loop
    });
    loaded // try_recv() on RedrawRequested
}
```

## Where it runs

| | Through | Notes |
|---|---|---|
| macOS | AppKit | Pinch and rotate, input methods, dropped files |
| iOS, visionOS | UIKit | One window. The program ends with the app |
| Windows | Win32 | Windows 10 and 11. Ship `dxcompiler.dll`: see [below](#shaders-on-windows) |
| Linux, FreeBSD | Wayland or X11 | Libraries are loaded when needed, none is linked |
| Android | NativeActivity | [Android](android.md) |

A browser page has its canvas and a tvOS app its own view, so neither has
`threers::window`.

On Linux the window is Wayland's if the compositor draws title bars, or if
`libdecor` is installed to draw them (GNOME). A window with a menu bar, a toolbar
or panes has [a title bar of threers' own](desktop-apps.md#on-each-system). Otherwise it is X11's if there is
an X server. `THREERS_WINDOW=x11` or `THREERS_WINDOW=wayland` chooses.

Some things a system has no way to do: Wayland does not let a program place,
hide or focus its window, X11 confines the pointer but does not lock it, and a
Mac locks it but does not confine it. `set_cursor_grab` and `drag_window`
return an error; the rest do nothing.

## Shaders on Windows

On Direct3D 12, put `dxcompiler.dll` and `dxil.dll` (from the Windows SDK, or
[DirectXShaderCompiler](https://github.com/microsoft/DirectXShaderCompiler/releases))
beside your program. wgpu uses them if they are there, and otherwise the old
compiler that comes with Windows, which can take minutes over threers' shaders
with the window blank.

A window made `with_transparent(true)` always uses Direct3D 12 there, through
DirectComposition: Vulkan and the ordinary Direct3D path have no alpha.

## In a SwiftUI app

The same program can be a view in a SwiftUI app on macOS, iOS and visionOS:

```rust,ignore
fn app() {
    threers::sketch::sketch(SketchOptions::new("demo"), |s| { /* … */ });
}
threers::window::swiftui_app!(app);
```

```swift
VStack {
    ThreersWindow()
    Slider(value: $speed)
}
```

Start one with

```sh
scripts/new-swiftui-app.sh ~/code/my-app     # LOCAL=1: use this checkout
cd ~/code/my-app
app/build.sh                                 # or: app/build.sh ios, app/build.sh vision
```

SwiftUI owns the window and the loop, so `run_window` returns at once, and the
program starts when the view is shown. When SwiftUI drops the view, the program
gets `CloseRequested` and `LoopExiting` and its handler is dropped. One
`ThreersWindow` can be open at a time.

The Swift is needed only for this: SwiftUI has no interface to other languages.
A window of your own, with toolbars, panes and menus, is [all Rust](desktop-apps.md).
In a SwiftUI app the window, its menus and the Dock's are SwiftUI's to set.

This view is flat on visionOS. For an immersive space, see [XR](xr.md).

## Examples

| | |
|---|---|
| [`window`](../examples/window.rs) | everything on this page: several windows, drawing when needed, a thread, keys, a locked pointer |
| [`cube`](../examples/cube.rs) | `run_window` and a cube |
| [`events`](../crates/threers-window/examples/events.rs) | prints what happens to a window: `cargo run -p threers-window --example events` |
| [`desktop_app`](../examples/desktop_app.rs) | a whole app, which installs itself |
| [`glass_window`](../examples/glass_window.rs) | how a Mac window can look |
