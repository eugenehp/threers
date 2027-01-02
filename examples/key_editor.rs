//! The keyframe editor, drawn without a window: the same keys as a sheet and
//! as curves, over a frame of what they animate.
//!
//! ```sh
//! cargo run --release --example key_editor --features ui
//! ```
//!
//! [`KeyEditor`] is a host's to feed with pointer and key events; here a few
//! are made up, as a session would send them. Writes `out/key_editor.png`.

use threers::overlay::Overlay;
use threers::params::editor::{KeyEditor, Mods};
use threers::params::{Ease, Keys};
use threers::prelude::*;
use threers::ui::{OverlayPainter, Ui};
use threers::{ParamLinks, Params};

const W: u32 = 1200;
const SCENE: u32 = 420;
const PANE: u32 = 230;

fn draw(editor: &KeyEditor) -> Overlay {
    let mut overlay = Overlay::new(W, PANE);
    let mut ui = Ui::new();
    let root = ui.root();
    editor.build(&mut ui, root);
    let mut painter = OverlayPainter::with_scale(&mut overlay, 1.0);
    ui.layout(W as f32, PANE as f32, &mut painter);
    ui.paint(&mut painter);
    overlay
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut params = Params::new();
    params.set_keys(
        "ball.place",
        Keys::new()
            .eased(0.0, [-3.0, 0.5, 0.0], Ease::Smooth)
            .eased(1.0, [-1.0, 2.6, 0.0], Ease::Smooth)
            .eased(2.0, [1.0, 0.5, 0.0], Ease::Smooth)
            .key(3.0, [3.0, 1.6, 0.0]),
    )?;
    params.set_keys(
        "ball.size",
        Keys::new().key(0.0, 0.5).key(2.0, 1.0).key(3.0, 0.7),
    )?;
    params.set_keys(
        "ball.tint",
        Keys::new()
            .key(0.0, Color::new(0.9, 0.2, 0.1))
            .key(3.0, Color::new(0.1, 0.4, 0.9)),
    )?;
    let mut editor = KeyEditor::new(params);
    editor.resize(W as f32, PANE as f32);
    editor.fit();

    // The size eased by handles, the first pulled down flat.
    let plain = Mods::default();
    let first = threers::params::editor::KeyRef::new("ball.size", 0.0);
    editor.selection = [first.clone()].into();
    editor.key("b", plain);
    editor.tracks = ["ball.size".to_string()].into();
    editor.key("g", plain);
    let [handle, _] = editor.handles(&first, 0).expect("handles");
    let flat = editor.y_of(0.5);
    editor.pointer_down(handle[0], handle[1], 1, plain);
    editor.pointer_move(handle[0] + 60.0, flat, plain);
    editor.pointer_up();
    editor.seek(1.4);
    let graph = draw(&editor);
    editor.key("g", plain);
    let sheet = draw(&editor);

    let mut scene = Scene::new();
    scene.background = Color::from_hex(0xc9d3dd);
    scene.add_light(HemisphereLight::new(
        Color::WHITE,
        Color::from_hex(0x8a8070),
        1.6,
    ));
    let mut sun = Object3D::light(DirectionalLight::new(Color::WHITE, 2.0));
    sun.position = Vector3::new(3.0, 6.0, 5.0);
    scene.add(sun);
    let mut ball = Object3D::mesh(Mesh::new(
        SphereGeometry::new(1.0, 48, 32),
        Material::Standard(StandardMaterial::new(Color::WHITE)),
    ));
    ball.name = "ball".into();
    scene.add(ball);
    let mut links = ParamLinks::new();
    links
        .link("ball.place", "ball.position")
        .link("ball.tint", "ball.material.color");
    for axis in ["x", "y", "z"] {
        links.link("ball.size", format!("ball.scale.{axis}"));
    }
    links.apply(&editor.params, &mut scene)?;
    let mut camera = PerspectiveCamera::new(35.0, W as f32 / SCENE as f32, 0.1, 100.0);
    camera.position = Vector3::new(0.0, 2.0, 9.0);
    camera.look_at(Vector3::new(0.0, 1.3, 0.0));
    let mut r = HeadlessRenderer::builder().size(W, SCENE).build()?;
    let mut px = r.render_to_rgba(&mut scene, &camera);
    // An overlay's pixels are as they are shown, over nothing.
    for pane in [&sheet, &graph] {
        px.extend(pane.pixels());
    }
    std::fs::create_dir_all("out")?;
    let png = threers::encode_png(W, SCENE + 2 * PANE, &px);
    std::fs::write("out/key_editor.png", png)?;
    println!("wrote out/key_editor.png");
    Ok(())
}
