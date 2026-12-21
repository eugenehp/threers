//! The geometry node editor in a window: the tree on the left, edited by
//! mouse, trackpad and keyboard; what it makes on the right, in 3D, applied
//! to a scene object as Blender's Geometry Nodes modifier applies it.
//!
//! ```sh
//! cargo run --release --example geometry_nodes_editor --features ui,sketch [tree.json]
//! THREERS_BACKEND=metal cargo run --release --example geometry_nodes_editor --features ui,sketch,metal
//! cargo run --release --example geometry_nodes_editor --features ui,sketch -- --snapshot editor.png
//! ```
//!
//! The same editor ([`NodeEditor`]) runs in an iOS, iPadOS or visionOS app
//! through `threers-ios` and in the browser; this is its desktop host:
//! window events in, the editor drawn on the overlay, the modifier applied
//! when the tree changes. ⇧A or a double click adds a node; drag from an
//! output to an input to wire them; click a value to type one; V views a
//! node in the spreadsheet; O makes it the output; Tab enters a group;
//! ⌘Z, ⌘C, ⌘V, ⌘D, ⌘J; ⌘S saves to the file given (or `tree.json`). Drag
//! on the right to turn the model.

use std::sync::Arc;

use threers::geometry_nodes::editor::Mods;
use threers::geometry_nodes::{NodeEditor, NodeTree};
use threers::materials::StandardMaterial;
use threers::overlay::Overlay;
use threers::prelude::*;
use threers::sketch::{sketch, Frame, SketchEvent, SketchOptions};
use threers::ui::{OverlayPainter, Ui};

/// The share of the window the editor takes, from the left.
const EDITOR: f32 = 0.62;

fn standard(hex: u32, roughness: f32) -> Arc<Material> {
    Arc::new(
        StandardMaterial {
            color: Color::from_hex(hex),
            roughness,
            ..Default::default()
        }
        .into(),
    )
}

/// The scene the tree is applied to: lights, and the object.
fn scene(editor: &mut NodeEditor) -> (Scene, ObjectId) {
    let mut s = Scene::new();
    s.background = Color::from_hex(0x9fb3c8);
    s.add_light(HemisphereLight::new(
        Color::from_hex(0xdde8ff),
        Color::from_hex(0x3a3328),
        1.1,
    ));
    let mut sun = DirectionalLight::new(Color::from_hex(0xfff2dc), 2.4);
    sun.cast_shadow = true;
    sun.shadow.camera_size = 9.0;
    let mut l = Object3D::light(Light::Directional(sun));
    l.position = Vector3::new(-5.0, 8.0, 4.0);
    s.add(l);
    let mut hill = Object3D::mesh(Mesh::from_arc(
        Arc::new(BufferGeometry::new()),
        standard(0x8c8c88, 0.8),
    ));
    hill.cast_shadow = true;
    hill.receive_shadow = true;
    let id = s.add(hill);
    editor
        .modifier
        .materials
        .insert("ground".into(), standard(0x6f7d4a, 0.95));
    editor
        .modifier
        .materials
        .insert("snow".into(), standard(0xf4f6fa, 0.6));
    (s, id)
}

fn camera(width: f32, height: f32, turn: f32) -> PerspectiveCamera {
    let mut c = PerspectiveCamera::new(40.0, width / height.max(1.0), 0.1, 200.0);
    // The model sits in the window's right part: aim to the left of it.
    let at = Vector3::new(9.5 * turn.sin(), 6.5, 9.5 * turn.cos());
    c.position = at;
    c.look_at(Vector3::new(0.0, 0.3, 0.0));
    c.set_view_offset(width, height, -width * EDITOR * 0.5, 0.0, width, height);
    c
}

fn mods(m: &threers::sketch::Modifiers) -> Mods {
    Mods {
        shift: m.shift,
        ctrl: m.control,
        alt: m.alt,
        meta: m.meta,
    }
}

/// The editor drawn over `overlay`, `scale` overlay pixels to a point.
fn draw(editor: &NodeEditor, overlay: &mut Overlay, scale: f32) {
    let mut ui = Ui::new();
    let root = ui.root();
    editor.build(&mut ui, root);
    let mut painter = OverlayPainter::with_scale(overlay, scale);
    ui.layout(editor.viewport[0], editor.viewport[1], &mut painter);
    ui.paint(&mut painter);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let snapshot = args
        .iter()
        .position(|a| a == "--snapshot")
        .and_then(|i| args.get(i + 1))
        .cloned();
    let path = args
        .iter()
        .find(|a| !a.starts_with("--") && Some(*a) != snapshot.as_ref())
        .cloned();
    let mut editor = match path.as_ref().and_then(|p| std::fs::read_to_string(p).ok()) {
        Some(src) => NodeEditor::load(&src)
            .unwrap_or_else(|e| panic!("{}: {e}", path.as_deref().unwrap_or(""))),
        None => NodeEditor::new(
            NodeTree::from_json(threers::geometry_nodes::editor::DEMO).expect("the demo tree"),
        ),
    };
    let save_to = path.unwrap_or_else(|| "tree.json".into());

    if let Some(out) = snapshot {
        // One frame, drawn without a window: the scene on the GPU, the
        // editor on the CPU over it.
        let (w, h) = (1800u32, 1000u32);
        editor.resize(w as f32 * EDITOR, h as f32);
        let (mut s, id) = scene(&mut editor);
        editor.modifier.apply(&mut s, id).expect("the tree");
        editor.selection = ["hill".to_string()].into();
        editor.set_viewer("hill", 0);
        let mut r = threers::HeadlessRenderer::builder()
            .size(w, h)
            .build()
            .expect("a GPU adapter");
        let mut px = r.render_to_rgba(&mut s, &camera(w as f32, h as f32, 0.7));
        let mut ov = Overlay::new(w, h);
        draw(&editor, &mut ov, 1.0);
        for (dst, src) in px.chunks_mut(4).zip(ov.pixels().chunks(4)) {
            let a = src[3] as f32 / 255.0;
            for k in 0..3 {
                dst[k] = (src[k] as f32 + dst[k] as f32 * (1.0 - a))
                    .round()
                    .min(255.0) as u8;
            }
        }
        std::fs::write(&out, threers::encode_png(w, h, &px)).expect("write the PNG");
        println!(
            "wrote {out}: {}",
            editor
                .modifier
                .stats()
                .iter()
                .map(|s| format!("{} {:.2} ms", s.id, s.seconds * 1e3))
                .collect::<Vec<_>>()
                .join(", ")
        );
        return;
    }

    sketch(
        SketchOptions::new("threers — geometry nodes")
            .size(1500, 900)
            .on_demand(true),
        move |_s| {
            let mut object: Option<ObjectId> = None;
            let mut turn = 0.7f32;
            let mut turning: Option<f32> = None;
            move |f: &mut Frame| {
                // The scene lives in the sketch's: made on the first frame.
                let id = *object.get_or_insert_with(|| {
                    let (s, id) = scene(&mut editor);
                    *f.scene = s;
                    id
                });
                let sf = f.scale_factor;
                let split = f.width as f32 * EDITOR;
                editor.resize(split / sf, f.height as f32 / sf);
                for e in f.events.iter() {
                    match e {
                        SketchEvent::Press {
                            x,
                            y,
                            clicks,
                            modifiers,
                        } => {
                            if *x < split {
                                editor.pointer_down(x / sf, y / sf, *clicks, mods(modifiers));
                            } else {
                                turning = Some(*x);
                            }
                        }
                        SketchEvent::Move { x, y } => {
                            if let Some(last) = turning {
                                turn -= (x - last) * 0.006;
                                turning = Some(*x);
                            } else {
                                editor.pointer_move(x / sf, y / sf);
                            }
                        }
                        SketchEvent::Release { x, y } => {
                            if turning.take().is_none() {
                                editor.pointer_up(x / sf, y / sf);
                            }
                        }
                        SketchEvent::Wheel { dx, dy, x, y } if *x < split => {
                            editor.wheel(dx / sf, dy / sf, x / sf, y / sf, Mods::default())
                        }
                        SketchEvent::Pinch { scale, x, y, .. } if *x < split => {
                            editor.pinch(*scale, x / sf, y / sf)
                        }
                        SketchEvent::Key {
                            key,
                            text,
                            modifiers,
                            ..
                        } => {
                            let m = mods(modifiers);
                            if (m.meta || m.ctrl) && key.eq_ignore_ascii_case("s") {
                                match std::fs::write(&save_to, editor.save()) {
                                    Ok(()) => println!("saved {save_to}"),
                                    Err(e) => eprintln!("{save_to}: {e}"),
                                }
                            } else {
                                editor.key(key, text.as_deref(), m);
                            }
                        }
                        _ => {}
                    }
                }
                if editor.take_changed()
                    && let Err(e) = editor.modifier.apply(f.scene, id)
                {
                    eprintln!("{e}");
                }
                *f.camera = camera(f.width as f32, f.height as f32, turn);
                draw(&editor, f.overlay, sf);
            }
        },
    );
}
