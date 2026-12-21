//! The geometry node editor on iPhone, iPad and Apple Vision Pro: threers'
//! [`NodeEditor`] as the app's UI on the left, what the tree makes in 3D on
//! the right, drawn by threers' Metal renderer — the same editor as the
//! desktop example (`examples/geometry_nodes_editor.rs`) and the browser's.
//!
//! A finger drags nodes and wires and pans the canvas; a double tap opens
//! the palette; a pinch zooms; a hardware keyboard has the desktop's keys.
//! The tree is applied to the scene's object as a modifier whenever it
//! changes.
//!
//! ```sh
//! crates/threers-ios/app/build.sh crates/threers-geometry-nodes-ios          # iPhone simulator
//! crates/threers-ios/app/build.sh crates/threers-geometry-nodes-ios vision   # Vision Pro simulator
//! ```

#![cfg(target_vendor = "apple")]

use std::sync::Arc;

use threers_ios::threers::geometry_nodes::editor::{Mods, DEMO};
use threers_ios::threers::geometry_nodes::{NodeEditor, NodeTree};
use threers_ios::threers::materials::{Material, StandardMaterial};
use threers_ios::threers::prelude::*;
use threers_ios::threers::ui::input::{Event, GesturePhase, TouchPhase};
use threers_ios::threers::ui::{Length, Position, Style, Ui};
use threers_ios::{App, Place, Surface};

/// The share of the window the editor takes, from the left.
const EDITOR: f32 = 0.62;
/// Two taps this near in time (seconds) and place (points) are a double.
const DOUBLE: (f64, f32) = (0.35, 24.0);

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

pub struct NodesApp {
    editor: NodeEditor,
    ui: Ui,
    object: ObjectId,
    /// The UI's size and top inset, last built at.
    built: Option<(f32, f32, f32)>,
    /// The last tap: when and where, for double taps.
    last_tap: Option<(f64, f32, f32)>,
    /// The pinch's scale so far, to zoom by the change.
    pinch: f32,
    top: f32,
}

impl App for NodesApp {
    fn setup(scene: &mut Scene) -> Self {
        scene.background = Color::from_hex(0x9fb3c8);
        scene.add_light(HemisphereLight::new(
            Color::from_hex(0xdde8ff),
            Color::from_hex(0x3a3328),
            1.1,
        ));
        let mut sun = DirectionalLight::new(Color::from_hex(0xfff2dc), 2.4);
        sun.cast_shadow = true;
        let mut l = Object3D::light(Light::Directional(sun));
        l.position = Vector3::new(-5.0, 8.0, 4.0);
        scene.add(l);
        let object = scene.add(Object3D::mesh(Mesh::from_arc(
            Arc::new(BufferGeometry::new()),
            standard(0x8c8c88, 0.8),
        )));
        let mut editor = NodeEditor::new(NodeTree::from_json(DEMO).expect("the demo tree"));
        editor
            .modifier
            .materials
            .insert("ground".into(), standard(0x6f7d4a, 0.95));
        editor
            .modifier
            .materials
            .insert("snow".into(), standard(0xf4f6fa, 0.6));
        if let Err(e) = editor.modifier.apply(scene, object) {
            eprintln!("{e}");
        }
        Self {
            editor,
            ui: Ui::new(),
            object,
            built: None,
            last_tap: None,
            pinch: 1.0,
            top: 0.0,
        }
    }

    fn update(&mut self, scene: &mut Scene, _frame: &threers_ios::threers::xr::Frame) {
        if self.editor.take_changed()
            && let Err(e) = self.editor.modifier.apply(scene, self.object)
        {
            eprintln!("{e}");
        }
    }

    fn focus(&self) -> Option<(Vector3, f32)> {
        Some((Vector3::new(0.0, 0.4, 0.0), 4.5))
    }

    fn covered_left(&self) -> f32 {
        self.editor.viewport[0]
    }

    fn ui(&mut self, surface: &Surface) -> Option<&mut Ui> {
        if surface.place != Place::Screen {
            return None;
        }
        let (top, bottom) = (surface.insets[0], surface.insets[2]);
        let (w, h) = (surface.width * EDITOR, surface.height - top - bottom);
        self.top = top;
        self.editor.resize(w, h);
        let shape = (w, h, top);
        if self.editor.needs_redraw() || self.built != Some(shape) {
            self.built = Some(shape);
            self.ui = Ui::new();
            let root = self.ui.root();
            // The editor below the status bar.
            let s = Style {
                position: Position::Absolute,
                top: Length::Px(top),
                width: Length::Px(w),
                height: Length::Px(h),
                ..Style::default()
            };
            let below = self.ui.add_box(root, s);
            self.editor.build(&mut self.ui, below);
        }
        Some(&mut self.ui)
    }

    fn ui_event(&mut self, place: Place, event: Event, time: f64) -> bool {
        if place != Place::Screen {
            return false;
        }
        let at = |x: f32, y: f32| (x, y - self.top);
        match event {
            Event::Touch { phase, x, y, .. } => {
                let (x, y) = at(x, y);
                if x >= self.editor.viewport[0] && phase == TouchPhase::Start {
                    return false;
                }
                match phase {
                    TouchPhase::Start => {
                        let double = self.last_tap.is_some_and(|(t, px, py)| {
                            time - t < DOUBLE.0 && (px - x).hypot(py - y) < DOUBLE.1
                        });
                        self.last_tap = Some((time, x, y));
                        self.editor
                            .pointer_down(x, y, if double { 2 } else { 1 }, Mods::default());
                    }
                    TouchPhase::Move => self.editor.pointer_move(x, y),
                    TouchPhase::End | TouchPhase::Cancel => self.editor.pointer_up(x, y),
                }
                true
            }
            Event::PointerDown { x, y, .. } => {
                let (x, y) = at(x, y);
                if x >= self.editor.viewport[0] {
                    return false;
                }
                self.editor.pointer_down(x, y, 1, Mods::default());
                true
            }
            Event::PointerMove { x, y } => {
                let (x, y) = at(x, y);
                self.editor.pointer_move(x, y);
                x < self.editor.viewport[0]
            }
            Event::PointerUp { x, y, .. } => {
                let (x, y) = at(x, y);
                self.editor.pointer_up(x, y);
                x < self.editor.viewport[0]
            }
            _ => false,
        }
    }

    fn pinch(&mut self, scale: f32, x: f32, y: f32, phase: GesturePhase) -> bool {
        if x >= self.editor.viewport[0] {
            return false;
        }
        if matches!(phase, GesturePhase::Began) {
            self.pinch = 1.0;
        }
        let (x, y) = (x, y - self.top);
        self.editor.pinch(scale / self.pinch.max(1e-3), x, y);
        self.pinch = scale;
        true
    }

    fn key(&mut self, key: &str, shift: bool) -> bool {
        let text = (key.chars().count() == 1).then_some(key);
        self.editor.key(
            key,
            text,
            Mods {
                shift,
                ..Mods::default()
            },
        );
        true
    }
}

threers_ios::app!(NodesApp);
