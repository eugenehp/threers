//! A small parts viewer that is a whole desktop app, on a Mac, Windows and
//! Linux: a sidebar and an inspector, a toolbar with a search field, menus,
//! open, save and alert dialogs, files opened lately, a menu by the clock, a
//! part dragged out as an STL, a screen reader, and a question before it quits.
//! On a Mac all of it is the system's, with an icon in the Dock drawn live in
//! 3D. All of it is said in Rust.
//!
//! ```sh
//! cargo run --release --example desktop_app
//! ```
//!
//! Drag: turn the part. Alt-drag: take it out of the window, to a folder.
//!
//! It makes an app of itself too, with an icon it draws, files and links it
//! opens, and what Shortcuts and Siri, or the icon's menu, can ask of it:
//!
//! ```sh
//! cargo run --release --example desktop_app -- --install    # or --package, --uninstall
//! ```
//!
//! Elsewhere it is a window with a part in it.

use std::sync::Arc;
use std::time::{Duration, Instant};

use threers::exporters::{write_stl_binary, ExportObject};
use threers::prelude::*;
use threers::renderer::{HeadlessConfig, HeadlessRenderer, WindowRenderer};
use threers::window::desktop::{
    self, Action, Alert, Backdrop, Bundle, Control, DesktopEvent, Effect, FileDialog, Icon, Item,
    Looks, Material, Menu, MenuItem, Notification, Pane, Param, Role, Shape, StatusItem, TitleBar,
    Toolbar, ToolbarItem, ToolbarStyle, Value,
};
use threers::window::dpi::LogicalSize;
use threers::window::event::{ElementState, Event, WindowEvent};
use threers::window::keyboard::ModifiersState;
use threers::window::{event_loop, Window};

const PARTS: [(&str, &str); 4] = [
    ("Ring", "circle"),
    ("Cube", "cube"),
    ("Cone", "cone"),
    ("Knot", "scribble.variable"),
];

/// What the program is about: the window's controls say it, and change it.
#[derive(Clone)]
struct State {
    part: usize,
    find: String,
    size: f64,
    color: [f32; 4],
    spins: bool,
    saved: bool,
}

impl Default for State {
    fn default() -> Self {
        Self {
            part: 0,
            find: String::new(),
            size: 1.0,
            color: [1.0, 0.44, 0.26, 1.0],
            spins: true,
            saved: true,
        }
    }
}

impl State {
    fn geometry(&self) -> BufferGeometry {
        let round = std::f32::consts::TAU;
        match self.part {
            0 => TorusGeometry::new(0.8, 0.32, 24, 64, round),
            1 => BoxGeometry::new(1.3, 1.3, 1.3),
            2 => ConeGeometry::new(0.8, 1.6, 64, 1, false, 0.0, round),
            _ => TorusKnotGeometry::new(0.65, 0.22, 160, 24, 2, 3),
        }
    }

    fn looks(&self) -> Looks {
        let find = self.find.to_lowercase();
        let parts = PARTS
            .iter()
            .enumerate()
            .filter(|(_, (name, _))| name.to_lowercase().contains(&find))
            .map(|(i, (name, icon))| {
                Control::row(format!("part {i}"), *name)
                    .icon(*icon)
                    .selected(i == self.part)
            });
        let busy = Icon::symbol("gearshape").effect(Effect::Rotate);
        let still = Icon::symbol("gearshape");
        Looks::new()
            .backdrop(Backdrop::Material(Material::UnderWindowBackground))
            .title_bar(TitleBar::Over)
            .subtitle(PARTS[self.part].0)
            .edited(!self.saved)
            .remember("desktop_app")
            .sidebar(Pane::new(
                std::iter::once(Control::heading("Parts")).chain(parts),
            ))
            .inspector(Pane::new([
                Control::heading(PARTS[self.part].0),
                Control::slider("size", "Size", self.size, 0.4..=1.6),
                Control::color("color", self.color),
                Control::toggle("spins", "Turns by itself", self.spins),
                Control::Separator,
                Control::button("save", "Save as STL…").icon("square.and.arrow.down"),
            ]))
            .toolbar(
                Toolbar::new(ToolbarStyle::Unified)
                    .item(ToolbarItem::SidebarToggle)
                    .button("spin", "Turn", if self.spins { busy } else { still })
                    .button("share", "Share", "square.and.arrow.up")
                    .flexible_space()
                    .control(
                        "Find",
                        Control::search("find", "Find a part").containing(&self.find),
                    ),
            )
    }

    fn stl(&self) -> Vec<u8> {
        let mut part = ExportObject::mesh(PARTS[self.part].0, self.geometry());
        for i in [0, 5, 10] {
            part.matrix_world[i] = self.size;
        }
        write_stl_binary(&[part])
    }

    fn file(&self) -> String {
        format!("{}.stl", PARTS[self.part].0)
    }
}

/// The app, as the system knows it.
fn bundle() -> Bundle {
    let mut app = Bundle::new("Parts", "dev.threers.parts")
        .version(env!("CARGO_PKG_VERSION"))
        .about("Shows a few parts")
        .categories(["Graphics"])
        .schemes(["threers-parts"])
        .action(Action::new("next", "Next Part").about("Shows the part after this one"))
        .action(
            Action::new("show", "Show Part")
                .about("Shows a part, as large as you like")
                .asks(Param::choice("part", "Part", PARTS.map(|p| p.0)))
                .asks(Param::number("size", "Size")),
        );
    if Bundle::is_asked_for()
        && let Some(pixels) = icon(1024)
    {
        app = app.icon_rgba(1024, 1024, pixels);
    }
    app
}

/// The first part, drawn for the app's icon.
fn icon(size: u32) -> Option<Vec<u8>> {
    let config = HeadlessConfig {
        width: size,
        height: size,
        ..HeadlessConfig::default()
    };
    let mut view = HeadlessRenderer::new(config).ok()?;
    let (mut scene, part) = scene();
    let state = State::default();
    dress(&mut scene, part, &state);
    turn(&mut scene, part, (0.6, 0.4), 1.0);
    Some(view.render_to_rgba(&mut scene, &camera(1.0)))
}

fn menus() {
    desktop::set_menu_bar(vec![
        Menu::new("File")
            .item(MenuItem::new("open", "Open…").shortcut("cmd+o"))
            .item(MenuItem::recents())
            .separator()
            .item(MenuItem::new("save", "Save as STL…").shortcut("cmd+s")),
        Menu::new("Part")
            .item(MenuItem::Header("Shape".into()))
            .item(MenuItem::new("spin", "Turn").shortcut("cmd+t"))
            .item(MenuItem::new("next", "Next Part").shortcut("cmd+right")),
        Menu::new("View").role(Role::ToggleSidebar),
        Menu::window(),
    ]);
    // From any app: Ctrl-Alt-P on Windows and Linux.
    if let Err(e) = desktop::set_global_shortcut("next", Some("cmd+alt+p")) {
        log::warn!("{e}");
    }
}

/// A part, its lights and the camera on it; the object to turn.
fn scene() -> (Scene, ObjectId) {
    let mut scene = Scene::new();
    scene.background = Color::new(0.0, 0.0, 0.0);
    scene.background_alpha = 0.0;
    let part = scene.add(Object3D::group());
    scene.add_light(AmbientLight::new(Color::from_hex(0xffffff), 0.5));
    let mut key = Object3D::light(DirectionalLight::new(Color::from_hex(0xffffff), 2.2));
    key.position = Vector3::new(3.0, 5.0, 4.0);
    scene.add(key);
    (scene, part)
}

fn dress(scene: &mut Scene, part: ObjectId, state: &State) {
    let [r, g, b, _] = state.color;
    let color = Color::from_srgb([r, g, b]);
    let material = StandardMaterial::new(color).with_roughness(0.35);
    let mut made = Object3D::mesh(Mesh::new(state.geometry(), material.into()));
    made.name = PARTS[state.part].0.into();
    if let Some(o) = scene.get_mut(part) {
        (o.kind, o.name) = (made.kind, made.name);
    }
}

fn turn(scene: &mut Scene, part: ObjectId, at: (f32, f32), size: f64) {
    if let Some(o) = scene.get_mut(part) {
        o.quaternion = Euler::new(at.1, at.0, 0.0).to_quaternion();
        let s = size as f32;
        o.scale = Vector3::new(s, s, s);
    }
}

fn camera(aspect: f32) -> PerspectiveCamera {
    let mut camera = PerspectiveCamera::new(40.0, aspect, 0.1, 100.0);
    camera.position = Vector3::new(0.0, 0.8, 4.6);
    camera.look_at(Vector3::ZERO);
    camera
}

fn main() {
    env_logger::init();
    if bundle().command() {
        return;
    }
    let mut state = State::default();
    menus();
    desktop::ask_before_quit(true);
    let (mut scene, part) = scene();
    dress(&mut scene, part, &state);

    // The Dock's picture is the same scene, small, a few times a second.
    const DOCK: u32 = 128;
    let mut dock = cfg!(target_os = "macos")
        .then(|| {
            HeadlessRenderer::new(HeadlessConfig {
                width: DOCK,
                height: DOCK,
                ..HeadlessConfig::default()
            })
        })
        .and_then(Result::ok);
    let mut dock_at = Instant::now();

    let mut shown: Option<(Arc<Window>, WindowRenderer, PerspectiveCamera)> = None;
    let mut bubble: Option<(Arc<Window>, WindowRenderer)> = None;
    let (mut angle, mut drag) = ((0.6f32, 0.4f32), None);
    let (mut pointer, mut held) = ((0.0, 0.0), ModifiersState::default());
    let mut last = Instant::now();
    let mut told = None;
    let exits = std::env::var("EXIT_AFTER")
        .ok()
        .and_then(|s| s.parse().ok());
    let began = Instant::now();

    let ran = event_loop::run(move |event, target| {
        let was = state.clone();
        match event {
            Event::Resumed if shown.is_none() => {
                let attributes = Window::default_attributes()
                    .with_title("Parts")
                    .with_inner_size(LogicalSize::new(1040, 620))
                    .with_transparent(true)
                    .with_looks(state.looks());
                let window = Arc::new(target.create_window(attributes).expect("a window"));
                let mut view = WindowRenderer::new(window.clone()).expect("a GPU for the window");
                view.set_msaa(4);
                view.set_transparent(true);
                let camera = camera(view.aspect());
                shown = Some((window, view, camera));

                let mut item = StatusItem {
                    icon: Some("cube".into()),
                    tool_tip: "The part. Right-click for more".into(),
                    items: vec![MenuItem::new("next", "Next Part")],
                    ..StatusItem::default()
                };
                // A Mac can have a window under it, a round one.
                if cfg!(target_os = "macos") {
                    let attributes = Window::default_attributes()
                        .with_inner_size(LogicalSize::new(220, 220))
                        .with_transparent(true)
                        .with_visible(false)
                        .with_looks(Looks::new().shape(Shape::Ellipse));
                    let window = Arc::new(target.create_window(attributes).expect("a window"));
                    let mut view = WindowRenderer::new(window.clone()).expect("a GPU");
                    view.set_transparent(true);
                    item.popover = Some(window.id());
                    bubble = Some((window, view));
                }
                desktop::set_status_item(Some(item));
            }
            Event::MenuCommand(id) => match id.as_str() {
                "spin" => state.spins = !state.spins,
                "next" => state.part = (state.part + 1) % PARTS.len(),
                "open" => FileDialog::open("open")
                    .types(["stl", "obj", "gltf", "glb"])
                    .message("This one only adds it to Open Recent")
                    .show(shown.as_ref().map(|s| &*s.0)),
                "save" => FileDialog::save("save")
                    .types(["stl"])
                    .name(state.file())
                    .show(shown.as_ref().map(|s| &*s.0)),
                "share" => {
                    if let Some((window, ..)) = &shown {
                        let size = window.inner_size().to_logical::<f64>(window.scale_factor());
                        let text = format!("{}, from threers", PARTS[state.part].0);
                        let at = desktop::Area::new(size.width - 60.0, 52.0, 1.0, 1.0);
                        desktop::share(window, vec![Item::Text(text)], at);
                    }
                }
                id => {
                    if let Some(i) = id.strip_prefix("part ").and_then(|i| i.parse().ok()) {
                        state.part = i;
                    }
                }
            },
            Event::Desktop(event) => match event {
                DesktopEvent::Control { id, value } => match (id.as_str(), value) {
                    ("size", Value::Number(n)) => state.size = n,
                    ("color", Value::Color(c)) => state.color = c,
                    ("spins", Value::On(on)) => state.spins = on,
                    ("find", Value::Text(t) | Value::Entered(t)) => state.find = t,
                    _ => {}
                },
                DesktopEvent::Files { id, paths } => match (id.as_str(), paths.first()) {
                    ("open", Some(path)) => desktop::add_recent(path),
                    ("save", Some(path)) => match std::fs::write(path, state.stl()) {
                        Ok(()) => {
                            state.saved = true;
                            desktop::add_recent(path);
                            Notification::new("saved", "Saved")
                                .text(path.display().to_string())
                                .show();
                        }
                        Err(e) => Alert::new("failed", "The part was not saved")
                            .text(e.to_string())
                            .show(shown.as_ref().map(|s| &*s.0)),
                    },
                    _ => {}
                },
                DesktopEvent::Action { id, values } => {
                    log::info!("asked for {id} {values:?}");
                    if id == "next" {
                        state.part = (state.part + 1) % PARTS.len();
                    }
                    for (what, value) in values {
                        match (what.as_str(), value) {
                            ("part", Value::Chosen(i)) if i < PARTS.len() => state.part = i,
                            ("size", Value::Number(n)) => state.size = n.clamp(0.4, 1.6),
                            _ => {}
                        }
                    }
                }
                DesktopEvent::QuitRequested if state.saved => desktop::answer_quit(true),
                DesktopEvent::QuitRequested => Alert::new("quit", "Quit without saving the part?")
                    .buttons(["Quit", "Cancel"])
                    .destructive(0)
                    .show(shown.as_ref().map(|s| &*s.0)),
                DesktopEvent::Alert { id, button, .. } if id == "quit" => {
                    desktop::answer_quit(button == 0);
                }
                DesktopEvent::Element { .. } => state.part = (state.part + 1) % PARTS.len(),
                _ => {}
            },
            Event::WindowEvent { window_id, event } => {
                let Some((window, view, camera)) = &mut shown else {
                    return;
                };
                if let Some((window, view)) = bubble.as_mut().filter(|b| b.0.id() == window_id) {
                    match event {
                        WindowEvent::Resized(s) => view.resize(s.width, s.height),
                        WindowEvent::RedrawRequested => {
                            view.render(&mut scene, &self::camera(view.aspect()));
                        }
                        _ => {}
                    }
                    let _ = window;
                    return;
                }
                match event {
                    WindowEvent::CloseRequested => target.exit(),
                    WindowEvent::Resized(s) => {
                        view.resize(s.width, s.height);
                        camera.set_aspect(view.aspect());
                    }
                    WindowEvent::ModifiersChanged(now) => held = now,
                    WindowEvent::MouseInput { state: now, .. } => {
                        drag = (now == ElementState::Pressed).then_some(pointer);
                    }
                    WindowEvent::CursorMoved { position } => {
                        let to = (position.x as f32, position.y as f32);
                        if let Some(from) = drag {
                            if held.alt_key() {
                                // Written when the Finder takes it.
                                let taken = state.clone();
                                let item = Item::promise(state.file(), move |path| {
                                    std::fs::write(path, taken.stl())
                                });
                                desktop::drag_out(window, vec![item], Some("cube.fill".into()));
                                drag = None;
                            } else {
                                angle.0 += (to.0 - from.0) * 0.008;
                                angle.1 = (angle.1 + (to.1 - from.1) * 0.008).clamp(-1.5, 1.5);
                                drag = Some(to);
                            }
                        }
                        pointer = to;
                    }
                    WindowEvent::RedrawRequested => {
                        let step = last.elapsed().as_secs_f32();
                        last = Instant::now();
                        if state.spins && drag.is_none() {
                            angle.0 += step * 0.7;
                        }
                        turn(&mut scene, part, angle, state.size);
                        view.render(&mut scene, camera);
                        // Once for each part, not at every frame.
                        if told.replace(state.part) != Some(state.part) {
                            let size = view.size();
                            let all = threers::accessibility::elements(
                                &scene,
                                camera,
                                size,
                                window.scale_factor(),
                            );
                            desktop::set_elements(window, "The part chosen", all);
                        }
                        if let Some(view) = &mut dock
                            && dock_at.elapsed() > Duration::from_millis(125)
                        {
                            dock_at = Instant::now();
                            let pixels = view.render_to_rgba(&mut scene, &self::camera(1.0));
                            desktop::set_dock_icon(Icon::from_rgba(DOCK, DOCK, pixels).ok());
                        }
                        if let Some((window, _)) = &bubble
                            && window.has_focus()
                        {
                            window.request_redraw();
                        }
                    }
                    _ => {}
                }
            }
            Event::AboutToWait => {
                if let Some((window, ..)) = &shown {
                    window.request_redraw();
                }
                if exits.is_some_and(|s| began.elapsed().as_secs_f64() > s) {
                    target.exit();
                }
            }
            _ => {}
        }
        let drawn = |s: &State| (s.part, s.color);
        let controls = |s: &State| (s.part, s.size, s.color, s.spins, s.saved, s.find.clone());
        if drawn(&was) != drawn(&state) || was.size != state.size {
            state.saved = false;
        }
        if drawn(&was) != drawn(&state) {
            dress(&mut scene, part, &state);
        }
        if controls(&was) != controls(&state)
            && let Some((window, ..)) = &shown
            && let Err(e) = window.set_looks(state.looks())
        {
            log::warn!("{e}");
        }
    });
    if let Err(e) = ran {
        eprintln!("{e}");
    }
}
