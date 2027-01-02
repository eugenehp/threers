//! A cube with nothing drawn behind it, in each kind of window a Mac has:
//! glass, the system's blurs, clear, tinted, with and without a title bar.
//! Its toolbar and menus are the system's, and the Dock shows how far round
//! the cube has gone; its icon at the right of the menu bar turns too.
//!
//! ```sh
//! cargo run --release --example glass_window
//! ```
//!
//! The Look menu, the toolbar's arrow or Space: the next one. Elsewhere it
//! is a see-through window, where the system has them.

use std::time::{Duration, Instant};

use threers::prelude::*;
use threers::renderer::WindowRenderer;
use threers::window::desktop::{
    self, Backdrop, GlassStyle, Icon, Looks, Material, Menu, MenuItem, StatusItem, TitleBar,
    Toolbar, ToolbarStyle,
};
use threers::window::event::{ElementState, Event, WindowEvent};
use threers::window::keyboard::{Key, NamedKey};
use threers::window::Window;

/// What the menu calls them, and what they are.
fn looks() -> Vec<(&'static str, Looks)> {
    let new = Looks::new;
    let glass = |style, tint| Backdrop::Glass { style, tint };
    let bar = Toolbar::new(ToolbarStyle::Unified).flexible_space().button(
        "next",
        "Next look",
        "arrow.right.circle",
    );
    vec![
        (
            "Glass",
            new()
                .backdrop(glass(GlassStyle::Regular, None))
                .title_bar(TitleBar::Over)
                .toolbar(bar.clone()),
        ),
        (
            "Clear glass, tinted",
            new()
                .backdrop(glass(GlassStyle::Clear, Some([0.3, 0.5, 1.0, 0.4])))
                .title_bar(TitleBar::ButtonsOnly),
        ),
        (
            "Sidebar",
            new()
                .backdrop(Backdrop::Material(Material::Sidebar))
                .title_bar(TitleBar::Clear)
                .subtitle("the contents stay below the bar")
                .toolbar(bar),
        ),
        (
            "Dark panel",
            new()
                .backdrop(Backdrop::Material(Material::Hud))
                .theme(threers::window::Theme::Dark)
                .title_bar(TitleBar::Hidden)
                .corner_radius(24.0),
        ),
        (
            "Only the cube",
            new()
                .backdrop(Backdrop::Clear)
                .title_bar(TitleBar::Hidden)
                .shadow(false),
        ),
        (
            "Half red",
            new()
                .backdrop(Backdrop::Color([0.8, 0.1, 0.1, 0.5]))
                .title_bar(TitleBar::Over),
        ),
        ("Plain", new().backdrop(Backdrop::Opaque)),
    ]
}

fn menus(chosen: usize) {
    let look = looks()
        .iter()
        .enumerate()
        .fold(Menu::new("Look"), |menu, (i, (name, _))| {
            menu.item(
                MenuItem::new(format!("look {i}"), *name)
                    .shortcut(&format!("cmd+{}", i + 1))
                    .checked(i == chosen),
            )
        });
    desktop::set_menu_bar(vec![look, Menu::window()]);
}

fn main() {
    env_logger::init();
    desktop::set_dock_menu(vec![MenuItem::new("next", "Next Look")]);
    menus(0);
    let turning = ["cube", "rotate.3d", "cube.fill", "rotate.3d"].map(Icon::symbol);
    desktop::set_status_item(Some(StatusItem {
        icon: Some(Icon::animated(turning, Duration::from_millis(500))),
        items: vec![MenuItem::new("next", "Next Look")],
        ..StatusItem::default()
    }));
    let attributes = Window::default_attributes()
        .with_title("threers — glass")
        .with_inner_size(threers::window::dpi::LogicalSize::new(720, 520))
        .with_transparent(true)
        .with_looks(looks().remove(0).1);
    threers::sketch::run_window(attributes, |window| {
        let mut view = WindowRenderer::new(window.clone()).expect("a GPU for the window");
        view.set_msaa(4);
        view.set_transparent(true);

        let mut scene = Scene::new();
        // Black, as alpha is premultiplied: any other colour would glow.
        scene.background = Color::new(0.0, 0.0, 0.0);
        scene.background_alpha = 0.0;
        let cube = scene.add(Object3D::mesh(Mesh::new(
            BoxGeometry::new(1.4, 1.4, 1.4),
            StandardMaterial::new(Color::from_hex(0xff7043))
                .with_roughness(0.35)
                .into(),
        )));
        scene.add_light(AmbientLight::new(Color::from_hex(0xffffff), 0.5));
        let mut key = Object3D::light(DirectionalLight::new(Color::from_hex(0xffffff), 2.0));
        key.position = Vector3::new(3.0, 5.0, 4.0);
        scene.add(key);
        let mut camera = PerspectiveCamera::new(45.0, view.aspect(), 0.1, 100.0);
        camera.position = Vector3::new(0.0, 1.2, 4.2);
        camera.look_at(Vector3::ZERO);

        let began = Instant::now();
        let (mut look, mut shown) = (0, None);
        move |event, target| match event {
            Event::MenuCommand(id) => {
                look = match id.strip_prefix("look ").and_then(|n| n.parse().ok()) {
                    Some(n) => n,
                    None => (look + 1) % looks().len(),
                };
                menus(look);
                if let Err(e) = window.set_looks(looks().remove(look).1) {
                    log::warn!("{e}");
                }
            }
            Event::AboutToWait => window.request_redraw(),
            Event::WindowEvent { event, .. } => match event {
                WindowEvent::CloseRequested => target.exit(),
                WindowEvent::Resized(s) => {
                    view.resize(s.width, s.height);
                    camera.set_aspect(view.aspect());
                }
                WindowEvent::KeyboardInput { event: key }
                    if key.state == ElementState::Pressed && !key.repeat =>
                {
                    match key.logical_key {
                        Key::Named(NamedKey::Escape) => target.exit(),
                        Key::Named(NamedKey::Space) => {
                            look = (look + 1) % looks().len();
                            menus(look);
                            let _ = window.set_looks(looks().remove(look).1);
                        }
                        _ => {}
                    }
                }
                // Nothing here takes a press, so it moves the window.
                WindowEvent::MouseInput {
                    state: ElementState::Pressed,
                    ..
                } => {
                    let _ = window.drag_window();
                }
                WindowEvent::RedrawRequested => {
                    let turn = began.elapsed().as_secs_f32() / 8.0;
                    if let Some(o) = scene.get_mut(cube) {
                        let y = turn * std::f32::consts::TAU;
                        o.quaternion = Euler::new(0.35, y, 0.0).to_quaternion();
                    }
                    let percent = (turn.fract() * 20.0) as u32;
                    if shown.replace(percent) != Some(percent) {
                        desktop::set_dock_progress(Some(f64::from(percent) / 20.0));
                    }
                    view.render(&mut scene, &camera);
                }
                _ => {}
            },
            _ => {}
        }
    });
}
