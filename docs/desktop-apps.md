# Desktop apps

Part of the [threers](../README.md) documentation.

`threers::window::desktop` is what makes a window an app: sidebars, toolbars,
menus, dialogs, the Dock, notifications, shortcuts, and an installed app with
an icon. All of it is said in Rust, and works on a Mac, on Windows and on
Linux. On other systems it is there and does nothing, so a program needs no `cfg`.
[Windows](windows.md) explains the window and the loop it adds to.

```sh
cargo run --release --example desktop_app               # a whole app
cargo run --release --example desktop_app -- --install  # in your Applications, Start menu or app menu
cargo run --release --example glass_window              # how a Mac window can look
```

- [How it fits together](#how-it-fits-together) · [On each system](#on-each-system)
- [Looks](#looks) · [Panes and controls](#panes-and-controls) · [Menus](#menus) · [The Dock and icons](#the-dock-and-icons)
- [Dialogs and quitting](#dialogs-and-quitting) · [Placing windows](#placing-windows) · [Dragging and sharing](#dragging-and-sharing)
- [The system](#the-system) · [Screen readers](#screen-readers) · [Making an app](#making-an-app)

## How it fits together

You say how things are to be, and hear what the user did as events.

| | Said with | Changed with |
|---|---|---|
| a window | `WindowAttributes::with_looks(Looks)` | `window.set_looks(Looks)` |
| the app | `desktop::set_menu_bar`, `set_dock_icon`, … | the same function again |
| a sketch's window | `SketchOptions::looks(Looks)` | |

Things the user presses have an id, a string of yours:

| Event | In a sketch | From |
|---|---|---|
| `Event::MenuCommand(id)` | `SketchEvent::Menu` | menus, toolbar and sidebar buttons, rows, global shortcuts |
| `Event::Desktop(DesktopEvent::…)` | `SketchEvent::Desktop` | controls with a value, dialogs, notifications, the system |
| `Event::OpenUrls` | | files and URLs opened with the app, and files opened lately |
| `Event::Reopen` | | a press on the Dock icon |

A `Looks` is the whole of a window's looks, and `set_looks` changes only
what differs. So keep your program's state in a struct, make the looks from it
in one function, and after each event that changed it say them again.
[`desktop_app`](../examples/desktop_app.rs) is built so.

```rust,no_run
use threers::window::event::Event;
use threers::window::desktop::{Control, DesktopEvent, Looks, Pane, Value};
use threers::window::{run_window, Window};

fn looks(size: f64) -> Looks {
    Looks::new()
        .subtitle(format!("{size:.1} mm"))
        .inspector(Pane::new([Control::slider("size", "Size", size, 0.0..=50.0)]))
}

run_window(Window::default_attributes().with_looks(looks(20.0)), |window| {
    move |event, _| match event {
        Event::Desktop(DesktopEvent::Control { id, value: Value::Number(n) }) if id == "size" => {
            let _ = window.set_looks(looks(n));
        }
        _ => {}
    }
});
```

Places in a window (`Area`) are in points from its top left. The functions may
be called from any thread. Shortcuts are written as for a Mac: `cmd` is Ctrl
on Windows and Linux.

A new window is as wide as you ask with its panes in it, and as high as you ask
without its bars. `inner_size()` is always what you draw.

## On each system

On a Mac everything is AppKit's. Windows and Linux have no one toolkit, so
threers draws the title bar, menus, panes and alerts itself, in the system's
fonts, icons, accent colour and light or dark. File dialogs, notifications, the
taskbar and the like are the system's own. Nothing has to be shipped or
installed for it: Windows has what the drawing needs, and on Linux cairo and
pango are opened when they are used, and every desktop has them.

| | Mac | Windows | Linux |
|---|---|---|---|
| Panes, controls, toolbars, menus, alerts | yes | yes. F10 opens the menu bar | yes. F10 opens the menu bar |
| File, colour and font dialogs, notifications, keeping awake, settings | yes | yes | yes, through the desktop's portals and services |
| Blur and glass | yes | Mica and acrylic, from Windows 11 22H2; before it, an opaque window | see-through, not blurred |
| Opacity, always on top, placing a window, popovers | yes | yes | X11. On Wayland only what the compositor lets a program do; GNOME's does none of them |
| The Dock's badge, progress, icon and menu | yes | on the taskbar's button | in docks that follow Unity's: Ubuntu's, KDE's |
| Status item | yes | by the clock; its title is in the tip | KDE; GNOME with its AppIndicator extension, which Ubuntu has |
| Global shortcuts | yes | yes | X11. On Wayland the user is asked once, and the app has to be [installed](#making-an-app) |
| Open at login, recent files | yes | yes | yes |
| Screen readers | VoiceOver | Narrator and others, through UI Automation | Orca |
| Spotlight, or GNOME's search | yes | no | from the installed `.deb`, while the program runs |
| Shortcuts and Siri | yes | the icon's menu, and the command line | the icon's menu, and the command line |
| Handoff, Services, Touch Bar, haptics, window tabs, widgets | yes | no | no |

On Windows:

- The menu bar is a part of the window. Say it before the window opens, or that
  one has none. It is so on Linux too.
- Menus show shortcuts with Ctrl, and Alt+Space and a right press on the title
  bar open the window's own menu. Snap layouts show over the maximise button.
- A window that is less than opaque has no blur: a plain colour is there for it.
- Of a window's looks, `shadow`, `spaces` and dragging it by its contents do nothing.
- The taskbar's menu starts the program once more for each choice. That one
  tells the first and ends, before your `main` opens a window: make a window
  only in the loop.
- Notifications need no installed app. Outside one they carry the name of the
  program's file, or the [`Bundle`](#making-an-app)'s if there is one.

On Linux:

- `Window::focus` brings a window forward on Wayland with what the user just
  pressed: a launcher, a link, a notification. Without that, GNOME says that the
  window is ready and leaves it where it is.
- A global shortcut is shown to the user by the title of the menu item with the
  same `id`: give it one.
- A colour control picks a colour off the screen: that is what the desktop has.

## Looks

```rust
use threers::window::desktop::{Backdrop, Looks, Material, TitleBar, Toolbar, ToolbarStyle};

let looks = Looks::new()
    .backdrop(Backdrop::Material(Material::Sidebar))
    .title_bar(TitleBar::Over)
    .toolbar(Toolbar::new(ToolbarStyle::Unified).button("play", "Play", "play.fill"));
```

| | |
|---|---|
| Backdrop | opaque, clear, a colour, a system blur (`Material`), Liquid Glass (a blur before macOS 26) |
| Title bar | standard, clear, over the contents, buttons only, hidden; subtitle, separator, which buttons, the document's icon, the unsaved dot |
| Toolbar | buttons, menus and controls, with spaces, in each of the system's styles; one the user can rearrange |
| Window | utility, HUD and non-activating panels; level, spaces, opacity, shadow, corner radius, light or dark, click-through, left out of screen capture |
| Shape | an ellipse, a polygon or a smooth curve (`Shape`); presses outside it go to what is behind |

On Windows and Linux a header that is over the contents goes above them where there is a
menu bar or a strip under it.

A backdrop shows only where the frame is see-through:

```rust
use threers::prelude::*;
use threers::renderer::WindowRenderer;

fn see_through(view: &mut WindowRenderer, scene: &mut Scene) {
    view.set_transparent(true);
    scene.background = Color::new(0.0, 0.0, 0.0); // alpha is premultiplied
    scene.background_alpha = 0.0;
}
```

`SketchOptions::looks` does this for you.

## Panes and controls

A window can have a `sidebar`, an `inspector`, `strip`s under its title bar or at
its ends, and a `touch_bar`. All are lists of `Control`s, and your contents
keep the middle.

```rust
use threers::window::desktop::{Control, Looks, Pane, Strip, StripEdge};

let looks = Looks::new()
    .sidebar(Pane::new([
        Control::heading("Parts"),
        Control::row("bolt", "Bolt").icon("circle").badge("4").selected(true),
        Control::row("nut", "Nut").icon("hexagon"),
    ]))
    .inspector(Pane::new([
        Control::text("name", "Name").containing("M4 × 20"),
        Control::toggle("wire", "Wireframe", false),
        Control::color("color", [1.0, 0.5, 0.1, 1.0]),
    ]))
    .strip(Strip::new(StripEdge::Below, [Control::segments("view", ["Front", "Top"], 0)]));
```

| `Control` | What it says |
|---|---|
| `row`, `button` | `MenuCommand(id)` |
| `toggle` | `Value::On` |
| `slider` | `Value::Number` |
| `text`, `search` | `Value::Text` as it is typed, `Value::Entered` on Return |
| `choice`, `segments` | `Value::Chosen`, its place in the list |
| `color` | `Value::Color` |
| `label`, `heading`, `Separator` | nothing |

Toolbars take the same controls.

## Menus

```rust
use threers::window::desktop::{self, Menu, MenuItem, Role, StatusItem};

fn menus() {
    desktop::set_menu_bar(vec![
        Menu::new("File")
            .item(MenuItem::new("open", "Open…").shortcut("cmd+o"))
            .item(MenuItem::recents()),
        Menu::new("View").role(Role::ToggleSidebar),
        Menu::window(),
    ]);
    // At the bar's right.
    desktop::set_status_item(Some(StatusItem {
        icon: Some("cube".into()),
        items: vec![MenuItem::new("next", "Next Part")],
        ..StatusItem::default()
    }));
}
```

On a Mac the app's own menu and Edit are there without asking; on Windows and Linux Quit
is added to the first. Items can have an icon, a
tick, a subtitle, a badge, and an alternative shown with ⌥. `set_status_item_named`
gives more than one item at the right; each has a menu, tells you it was pressed
(`press`), or shows one of your windows under it (`popover`).
`desktop::set_global_shortcut("show", Some("cmd+alt+p"))` works from any app.

## The Dock and icons

```rust
use std::time::Duration;
use threers::window::desktop::{self, Icon};

fn busy(frames: Vec<Icon>, done: f64) {
    desktop::set_dock_badge(Some("3"));
    desktop::set_dock_progress(Some(done));
    // Over and over, or `.times(3)`. An animated GIF plays by itself.
    desktop::set_dock_icon(Some(Icon::animated(frames, Duration::from_millis(80))));
}

fn idle() {
    desktop::set_dock_progress(None);
    desktop::set_dock_icon(None); // the app's own again
}
```

Every picture is an `Icon`: RGBA pixels, a file's bytes (PNG, ICNS, PDF, SVG;
PNG, JPEG, GIF and ICO on Windows), a path, an image of the bundle, or an SF Symbol
by its name. On Windows and Linux the common symbols become the system's icons; on
Linux any name of its icon theme works too. A
symbol can have colours, a level and an effect (`.effect(Effect::Pulse)`).

| | Lasts |
|---|---|
| `set_dock_icon`, `set_dock_icons(light, dark)` | while the program runs |
| `set_app_file_icon` | always, in the Finder too; not in a sandbox. On Windows and Linux, that of the [installed](#making-an-app) app in its menu |
| `set_dock_at_rest` | in the Dock while the app is not running; say so in its [`Bundle`](#making-an-app) |

**A live 3D icon** is a small `HeadlessRenderer` whose pixels go to
`set_dock_icon` a few times a second. `desktop_app` does it.

`set_dock_menu`, `request_attention` (bouncing), `set_app_kind` (not in the Dock
at all) and `set_presentation` (hiding the Dock and the menu bar) are the rest.

## Dialogs and quitting

A dialog is shown on a window, or by itself with `None`. The program goes on,
and the answer comes as an event with the id you gave.

```rust
use threers::window::event::Event;
use threers::window::desktop::{self, Alert, FileDialog, DesktopEvent};
use threers::window::Window;

// Once, at the start: desktop::ask_before_quit(true);
fn handle(event: &Event, window: &Window, saved: bool) {
    match event {
        Event::MenuCommand(id) if id == "save" => {
            FileDialog::save("where").types(["stl"]).name("Bolt.stl").show(Some(window));
        }
        Event::Desktop(DesktopEvent::Files { id, paths }) if id == "where" => match paths.first() {
            Some(path) => desktop::add_recent(path), // and write it
            None => {}                             // cancelled
        },
        Event::Desktop(DesktopEvent::QuitRequested) if saved => desktop::answer_quit(true),
        Event::Desktop(DesktopEvent::QuitRequested) => Alert::new("quit", "Quit without saving?")
            .buttons(["Quit", "Cancel"])
            .destructive(0)
            .show(Some(window)),
        Event::Desktop(DesktopEvent::Alert { id, button, .. }) if id == "quit" => {
            desktop::answer_quit(*button == 0);
        }
        _ => {}
    }
}
```

After `QuitRequested` the system waits, also when it is logging out, so always
call `answer_quit`.

## Placing windows

| | |
|---|---|
| `Looks::remember("main")` | the same size and place the next time |
| `max_size`, `aspect_ratio`, `resize_step` | how it can be sized |
| `displays()` | each one's area, scale, refresh rate, HDR headroom and notch |
| `place(window, Place::Left, time)` | halves, quarters, thirds, a whole display, beside the notch |
| `animate(window, Change { … }, time)` | its place, size and opacity |
| `attach(parent, child)` | moves with it, in front |
| `show_popover(content, over, area, edge)` | a window of yours with an arrow to something |
| `add_tab`, `tab`, `tabs` | windows as tabs of one |

## Dragging and sharing

`drag_out` starts a drag from your window, called as the pointer moves with the
button down. A promise is written only if it is dropped somewhere:

```rust
use threers::window::desktop::{self, Item};
use threers::window::Window;

fn drag(window: &Window, stl: Vec<u8>) {
    let file = Item::promise("Bolt.stl", move |path| std::fs::write(path, &stl));
    desktop::drag_out(window, vec![file], Some("cube.fill".into()));
}
```

What is dropped on a window comes as `WindowEvent::DroppedFile`, `DroppedText`,
`DroppedUrl` and `DroppedImage`; on Linux files only. `share` opens the share menu, `quick_look` shows
files, and `show_colors` and `show_fonts` open the system's panels. `haptic`
taps the trackpad; `WindowEvent::Pressure`, `SwipeGesture`, `SmartZoom` and `Pen`
are what it and a tablet tell.

## The system

| | |
|---|---|
| `Notification` * | with buttons, a reply field, a picture, or later (`after`); pressed: `DesktopEvent::Notification` |
| `keep_awake("Rendering", false)` | until what it returns is dropped |
| `power()`, `DesktopEvent::PowerChanged` | Low Power Mode and heat: draw less |
| `DesktopEvent::WillSleep`, `DidWake` | |
| `settings()`, `DesktopEvent::SettingsChanged` | accent colour, reduced motion and transparency, contrast |
| `set_open_at_login` * | |
| `set_activity` * | Handoff to the user's other devices |
| `index_for_spotlight` * | what the app has, found in Spotlight |

\* On a Mac, only in an [app](#making-an-app). Outside one they do nothing, or
return an error.

## Screen readers

A 3D view is only pixels to VoiceOver, Narrator or Orca. `threers::accessibility::elements` lists
a scene's visible named objects with their places:

```rust
use threers::accessibility::elements;
use threers::prelude::*;
use threers::window::{desktop, Window};

fn tell(window: &Window, scene: &Scene, camera: &PerspectiveCamera, size: (u32, u32)) {
    let parts = elements(scene, camera, size, window.scale_factor());
    desktop::set_elements(window, "An engine in pieces", parts);
}
```

Call it when things have come to rest, not at every frame. A press on one comes
as `DesktopEvent::Element`. `desktop::announce` says something.

## Making an app

An app has a name, an icon, and things it opens. Say them in a `Bundle`, and
the program makes the app of itself:

```rust,no_run
use threers::window::desktop::{Action, Bundle, Param};

fn bundle() -> Bundle {
    Bundle::new("Parts", "com.example.parts")
        .version(env!("CARGO_PKG_VERSION"))
        .icon("icon.png") // 1024 × 1024
        .file_types(["stl", "obj"])
        .schemes(["parts"])
        .action(
            Action::new("show", "Show Part")
                .asks(Param::text("part", "Part"))
                .asks(Param::number("size", "Size")),
        )
}

fn main() {
    if bundle().command() {
        return; // it was started to make the app
    }
    // … the program …
}
```

```sh
cargo run --release -- --install     # for you, on this computer
cargo run --release -- --package out # to give to others
cargo run --release -- --uninstall
```

| | Mac | Windows | Linux |
|---|---|---|---|
| `--install` | `~/Applications/Parts.app` | `%LOCALAPPDATA%\Programs\Parts`, in the Start menu and in Settings' installed apps | `~/.local/share`: a `.desktop` file, the icon, kinds of files |
| `--package` | `Parts.app` | a folder and a `.zip` of it | a folder laid out as `/usr` is, and a `.deb` where `dpkg-deb` is |

Files and links come as `Event::OpenUrls`. On Windows and Linux an installed app runs once:
started again, it tells the one that runs and ends. To call it from a program
of your own instead, use `Bundle::package` and `Bundle::install`.

**On Windows** the program's file gets the icon, the name and the version, and
starts with no terminal. Nobody needs to be an administrator. The user
chooses the app for its files the first time, as Windows wants it, and removes it
in Settings; what is running then goes when it ends. `dxcompiler.dll` and
`dxil.dll` go along if they are [beside the program](windows.md#shaders-on-windows);
add other files it needs to the folder yourself. Without a signature Windows
warns who downloads it: `sign("Your Company")`, or `THREERS_SIGN`, signs with a
certificate of yours through the SDK's `signtool`.

**Actions** are what others can ask of the app: Shortcuts, Siri and Spotlight on
a Mac, and the icon's menu on Windows and Linux (those that ask for nothing). They start the
app if need be, and come as an event:

```rust
use threers::window::desktop::{DesktopEvent, Value};
use threers::window::event::Event;

fn handle(event: &Event) {
    if let Event::Desktop(DesktopEvent::Action { id, values }) = event {
        for (name, value) in values {
            if let ("show", "part", Value::Text(part)) = (id.as_str(), name.as_str(), value) {
                println!("show {part}");
            }
        }
    }
}
```

From a terminal: `parts --desktop-action show part=Bolt size=2`.

**For a Mac only:**

| | |
|---|---|
| `icon("app.icon")`, `icon("app.icns")` | also Icon Composer's, whose layers macOS 26 draws as glass |
| `no_dock(true)` | only in the menu bar |
| `dock_at_rest(true)` | for `set_dock_at_rest`. The Mac App Store takes no app with it |
| `service(id, title)`, `activities` | other apps' Services menu, and Handoff |
| `widget(Widget::new(…))`, `group` | a widget that shows the picture last given to `desktop::set_widget` |
| `info(key, value)`, `entitlement` | anything else of its `Info.plist` and its rights |
| `sign("Developer ID Application: …")` | for other Macs. Without it the app is for this one only |
| `notarize("profile")` | Apple's check: a keychain profile of `notarytool store-credentials` |

`THREERS_SIGN` and `THREERS_NOTARY` in the environment do as the last two, so
that no name is in your source. A Mac app is made with Apple's command line
tools (`xcode-select --install`). Actions and a widget need Xcode itself: the
system reads them from compiled Swift, which `Bundle` writes and compiles. A
widget and its app share a folder, so they have to be signed by a team.

To put threers in an app that is already SwiftUI, see
[In a SwiftUI app](windows.md#in-a-swiftui-app).
