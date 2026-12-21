//! The editor as a plugin: what it keeps, and the system that runs it.

use crate::gizmo::{self, Axis, Ray};
use crate::history::{self, Edit, History, Pose};
use threers::math::{Color, Quaternion, Vector2, Vector3};
use threers_ecs::hud::{with_hud, Hud};
use threers_ecs::prelude::*;
use threers_ecs::registry::FieldValue;

/// What the gizmo does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Arrows: move along an axis. W.
    Move,
    /// Rings: turn about an axis. E.
    Rotate,
    /// Arrows: stretch along an axis. R.
    Scale,
}

/// A drag in progress.
#[derive(Debug, Clone, Copy)]
struct Drag {
    axis: Axis,
    from: Ray,
    before: Pose,
}

/// The editor's state, a resource. See the [crate docs](crate).
pub struct Editor {
    /// Editing, rather than playing. F1.
    pub on: bool,
    /// What the gizmo does.
    pub mode: Mode,
    /// What is selected.
    pub selected: Option<Entity>,
    /// The selected entity's field that `-` and `=` change, by place in the
    /// inspector's list.
    pub field: usize,
    /// Moves snap to multiples of this, turns to this many degrees times ten,
    /// scales to this many tenths; `None` for no snapping. Toggled with G.
    pub snap: Option<f32>,
    /// Where Ctrl+S saves and Ctrl+O loads.
    pub path: String,
    /// The steps to undo and redo.
    pub history: History,
    /// The last thing said, on the status line.
    pub message: String,
    drag: Option<Drag>,
    /// Whether the game was paused before editing began.
    was_paused: bool,
}

impl Editor {
    /// Saving to `path`.
    pub fn new(path: impl Into<String>) -> Self {
        Self {
            on: false,
            mode: Mode::Move,
            selected: None,
            field: 0,
            snap: None,
            path: path.into(),
            history: History::new(),
            message: String::new(),
            drag: None,
            was_paused: false,
        }
    }

    /// Whether a gizmo drag is under way.
    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }
}

/// The editor: F1 turns it on and off. See the [crate docs](crate).
pub struct EditorPlugin {
    path: String,
}

impl EditorPlugin {
    /// Saving levels to `path` (`level.json` by default).
    pub fn new(path: impl Into<String>) -> Self {
        Self { path: path.into() }
    }
}

impl Default for EditorPlugin {
    fn default() -> Self {
        Self::new("level.json")
    }
}

impl Plugin for EditorPlugin {
    fn build(self, app: &mut App) {
        app.world.insert_resource(Editor::new(self.path));
        app.system(editor_step);
    }
}

/// How big the gizmo is, as a share of its distance from the camera, so it
/// is the same size on screen near and far.
const GIZMO: f32 = 0.15;

fn pointer_ray(w: &World) -> Option<Ray> {
    let camera = &w.get_resource::<MainCamera>()?.0;
    let (width, height) = w.get_resource::<Hud>()?.size();
    let at = w.resource::<Input>().mouse_position;
    let ndc = Vector2::new(
        at.x / width as f32 * 2.0 - 1.0,
        1.0 - at.y / height as f32 * 2.0,
    );
    let mut caster = threers::core::Raycaster::default();
    caster.set_from_camera(ndc, camera);
    Some(Ray::new(caster.ray.origin, caster.ray.direction))
}

fn gizmo_size(w: &World, at: Vector3) -> f32 {
    w.get_resource::<MainCamera>()
        .map_or(1.0, |c| (c.0.position - at).length() * GIZMO)
}

/// Where the gizmo sits: the selected entity's world position.
fn gizmo_origin(w: &World, id: Entity) -> Option<Vector3> {
    Some(w.node(id)?.world_position())
}

/// One frame of the editor.
pub fn editor_step(w: &mut World) {
    let toggled = w.resource::<Input>().was_pressed(Key::F1);
    if toggled {
        let on = !w.resource::<Editor>().on;
        let paused = w.resource::<Time>().paused;
        let e = w.resource_mut::<Editor>();
        e.on = on;
        e.drag = None;
        if on {
            e.was_paused = paused;
        }
        let was = e.was_paused;
        // The game stands still while it is edited.
        w.resource_mut::<Time>().paused = on || was;
    }
    if !w.resource::<Editor>().on {
        return;
    }
    keys(w);
    mouse(w);
    draw(w);
}

fn keys(w: &mut World) {
    let input = w.resource::<Input>();
    let ctrl = input.is_down(Key::ControlLeft) || input.is_down(Key::ControlRight);
    let shift = input.is_down(Key::ShiftLeft) || input.is_down(Key::ShiftRight);
    let pressed: Vec<Key> = [
        Key::KeyW,
        Key::KeyE,
        Key::KeyR,
        Key::KeyG,
        Key::KeyZ,
        Key::KeyY,
        Key::KeyD,
        Key::KeyS,
        Key::KeyO,
        Key::Delete,
        Key::Tab,
        Key::BracketLeft,
        Key::BracketRight,
        Key::Minus,
        Key::Equal,
        Key::Escape,
    ]
    .into_iter()
    .filter(|&k| input.was_pressed(k))
    .collect();
    for key in pressed {
        // The game does not see what the editor took.
        w.resource_mut::<Input>().consume(key);
        match (key, ctrl) {
            (Key::KeyZ, true) if shift => redo(w),
            (Key::KeyZ, true) => undo(w),
            (Key::KeyY, true) => redo(w),
            (Key::KeyD, true) => duplicate(w),
            (Key::KeyS, true) => save(w),
            (Key::KeyO, true) => load(w),
            (Key::KeyW, false) => w.resource_mut::<Editor>().mode = Mode::Move,
            (Key::KeyE, false) => w.resource_mut::<Editor>().mode = Mode::Rotate,
            (Key::KeyR, false) => w.resource_mut::<Editor>().mode = Mode::Scale,
            (Key::KeyG, false) => {
                let e = w.resource_mut::<Editor>();
                e.snap = if e.snap.is_some() { None } else { Some(0.5) };
            }
            (Key::Delete, _) => delete(w),
            (Key::Escape, _) => w.resource_mut::<Editor>().selected = None,
            (Key::Tab, _) => select_next(w, if shift { -1 } else { 1 }),
            (Key::BracketLeft, _) => step_field(w, -1),
            (Key::BracketRight, _) => step_field(w, 1),
            (Key::Minus, _) => nudge(w, if shift { -10.0 } else { -1.0 }),
            (Key::Equal, _) => nudge(w, if shift { 10.0 } else { 1.0 }),
            _ => {}
        }
    }
}

fn say(w: &mut World, message: impl Into<String>) {
    w.resource_mut::<Editor>().message = message.into();
}

/// Undoes the last step.
pub fn undo(w: &mut World) {
    let mut history = std::mem::take(&mut w.resource_mut::<Editor>().history);
    let done = history.undo(w);
    w.resource_mut::<Editor>().history = history;
    say(w, if done { "undone" } else { "nothing to undo" });
    keep_selection(w);
}

/// Does the last undone step again.
pub fn redo(w: &mut World) {
    let mut history = std::mem::take(&mut w.resource_mut::<Editor>().history);
    let done = history.redo(w);
    w.resource_mut::<Editor>().history = history;
    say(w, if done { "redone" } else { "nothing to redo" });
    keep_selection(w);
}

/// Applies `edit` and records it, as the editor's own changes are.
pub fn apply(w: &mut World, edit: Edit) {
    let mut history = std::mem::take(&mut w.resource_mut::<Editor>().history);
    history.apply(w, edit);
    w.resource_mut::<Editor>().history = history;
}

fn keep_selection(w: &mut World) {
    if let Some(id) = w.resource::<Editor>().selected
        && !w.is_alive(id)
    {
        w.resource_mut::<Editor>().selected = None;
    }
}

fn delete(w: &mut World) {
    let Some(id) = w.resource::<Editor>().selected else {
        return;
    };
    if let Some(edit) = history::despawn(w, id) {
        let e = w.resource_mut::<Editor>();
        e.history.record(edit);
        e.selected = None;
        say(w, "deleted");
    }
}

fn duplicate(w: &mut World) {
    let Some(id) = w.resource::<Editor>().selected else {
        return;
    };
    if let Some((new, edit)) = history::duplicate(w, id) {
        let e = w.resource_mut::<Editor>();
        e.history.record(edit);
        e.selected = Some(new);
        say(w, "duplicated");
    }
}

fn save(w: &mut World) {
    let path = w.resource::<Editor>().path.clone();
    let text = w.save();
    let message = match std::fs::write(&path, text) {
        Ok(()) => format!("saved {path}"),
        Err(error) => format!("could not save {path}: {error}"),
    };
    say(w, message);
}

fn load(w: &mut World) {
    let path = w.resource::<Editor>().path.clone();
    let message = match std::fs::read_to_string(&path)
        .map_err(|e| e.to_string())
        .and_then(|t| w.load(&t))
    {
        Ok(()) => {
            // Entities may be new; no step before the load points at them.
            let e = w.resource_mut::<Editor>();
            e.history.clear();
            e.selected = None;
            format!("loaded {path}")
        }
        Err(error) => format!("could not load {path}: {error}"),
    };
    say(w, message);
}

/// The entities the hierarchy lists, in its order, with their depth: every
/// named node under the root, and every one with registered components.
pub fn hierarchy(w: &World) -> Vec<(Entity, usize, String)> {
    let inspectable = w.inspectable();
    let mut rows = Vec::new();
    fn walk(
        w: &World,
        id: Entity,
        depth: usize,
        keep: &[Entity],
        rows: &mut Vec<(Entity, usize, String)>,
    ) {
        let Some(node) = w.node(id) else {
            return;
        };
        let shown = node.name != "gizmos" && (!node.name.is_empty() || keep.contains(&id));
        if shown {
            let name = if node.name.is_empty() {
                format!("{id:?}")
            } else {
                node.name.clone()
            };
            rows.push((id, depth, name));
        }
        for &child in &node.children {
            walk(w, child, depth + usize::from(shown), keep, rows);
        }
    }
    let root = w.scene.root;
    if let Some(node) = w.node(root) {
        for &child in &node.children {
            walk(w, child, 0, &inspectable, &mut rows);
        }
    }
    rows
}

fn select_next(w: &mut World, step: i32) {
    let rows = hierarchy(w);
    if rows.is_empty() {
        return;
    }
    let at = w
        .resource::<Editor>()
        .selected
        .and_then(|s| rows.iter().position(|r| r.0 == s));
    let n = rows.len() as i32;
    let next = match at {
        Some(i) => (i as i32 + step).rem_euclid(n),
        None if step > 0 => 0,
        None => n - 1,
    };
    let e = w.resource_mut::<Editor>();
    e.selected = Some(rows[next as usize].0);
    e.field = 0;
}

/// The selected entity's editable fields, flattened: (component, field, value).
pub fn fields(w: &World, id: Entity) -> Vec<(&'static str, &'static str, FieldValue)> {
    w.inspect(id)
        .into_iter()
        .flat_map(|(c, fs)| fs.into_iter().map(move |(f, v)| (c, f, v)))
        .collect()
}

fn step_field(w: &mut World, step: i32) {
    let Some(id) = w.resource::<Editor>().selected else {
        return;
    };
    let n = fields(w, id).len() as i32;
    if n > 0 {
        let e = w.resource_mut::<Editor>();
        e.field = (e.field as i32 + step).rem_euclid(n) as usize;
    }
}

/// Changes the chosen field: numbers by `amount` tenths, yes/no flipped.
fn nudge(w: &mut World, amount: f32) {
    let Some(id) = w.resource::<Editor>().selected else {
        return;
    };
    let list = fields(w, id);
    let Some((component, field, before)) = list.get(w.resource::<Editor>().field).cloned() else {
        return;
    };
    let after = match &before {
        FieldValue::Number(v) => FieldValue::Number(v + f64::from(amount) * 0.1),
        FieldValue::Bool(v) => FieldValue::Bool(!v),
        _ => return,
    };
    apply(
        w,
        Edit::Field {
            entity: id,
            component: component.to_owned(),
            field: field.to_owned(),
            before,
            after,
        },
    );
}

fn mouse(w: &mut World) {
    let input = w.resource::<Input>();
    let (pressed, down) = (
        input.was_pressed(MouseButton::Left),
        input.is_down(MouseButton::Left),
    );
    let Some(ray) = pointer_ray(w) else {
        return;
    };
    let selected = w.resource::<Editor>().selected.filter(|&s| w.is_alive(s));

    if let Some(drag) = w.resource::<Editor>().drag {
        let Some(id) = selected else {
            w.resource_mut::<Editor>().drag = None;
            return;
        };
        let pose = dragged(w, &drag, &ray);
        pose.apply(w, id);
        if !down {
            let e = w.resource_mut::<Editor>();
            e.drag = None;
            if pose != drag.before {
                e.history.record(Edit::Pose {
                    entity: id,
                    before: drag.before,
                    after: pose,
                });
            }
        }
        return;
    }
    if !pressed {
        return;
    }
    w.resource_mut::<Input>().consume(MouseButton::Left);
    // On a handle of the selected entity's gizmo: start dragging it.
    if let Some(id) = selected
        && let Some(origin) = gizmo_origin(w, id)
    {
        let size = gizmo_size(w, origin);
        let handle = match w.resource::<Editor>().mode {
            Mode::Rotate => gizmo::pick_ring(&ray, origin, size, size * 0.12),
            _ => gizmo::pick_arrow(&ray, origin, size, size * 0.12),
        };
        if let Some(axis) = handle {
            let before = Pose::of(w, id).expect("alive");
            w.resource_mut::<Editor>().drag = Some(Drag {
                axis,
                from: ray,
                before,
            });
            return;
        }
    }
    // Elsewhere: select what is under the pointer.
    let picked = pick(w, &ray);
    let e = w.resource_mut::<Editor>();
    if e.selected != picked {
        e.field = 0;
    }
    e.selected = picked;
}

/// The pose a drag gives now.
fn dragged(w: &World, drag: &Drag, ray: &Ray) -> Pose {
    let id = w
        .resource::<Editor>()
        .selected
        .expect("dragging the selection");
    let snap = w.resource::<Editor>().snap;
    let origin = w
        .node(id)
        .map(|n| n.world_position() - n.position + drag.before.position)
        .unwrap_or(drag.before.position);
    let mut pose = drag.before;
    let axis = drag.axis.vector();
    match w.resource::<Editor>().mode {
        Mode::Move => {
            if let Some(d) = gizmo::translate_axis(&drag.from, ray, origin, axis) {
                let mut moved = drag.before.position + d;
                if let Some(step) = snap {
                    moved = gizmo::snap3(moved, step);
                }
                pose.position = moved;
            }
        }
        Mode::Rotate => {
            if let Some(mut angle) = gizmo::rotate(&drag.from, ray, origin, axis) {
                if let Some(step) = snap {
                    angle = gizmo::snap(angle, (step * 30.0).to_radians());
                }
                pose.quaternion =
                    Quaternion::from_axis_angle(axis, angle).multiply(drag.before.quaternion);
            }
        }
        Mode::Scale => {
            if let Some(mut k) = gizmo::scale(&drag.from, ray, origin, axis) {
                if let Some(step) = snap {
                    k = gizmo::snap(k, step * 0.2).max(0.01);
                }
                let s = drag.before.scale;
                pose.scale = match drag.axis {
                    Axis::X => Vector3::new(s.x * k, s.y, s.z),
                    Axis::Y => Vector3::new(s.x, s.y * k, s.z),
                    Axis::Z => Vector3::new(s.x, s.y, s.z * k),
                };
            }
        }
    }
    pose
}

/// The entity under the ray: the nearest mesh hit, or its nearest ancestor
/// that the hierarchy lists.
fn pick(w: &World, ray: &Ray) -> Option<Entity> {
    let mut caster = threers::core::Raycaster::default();
    caster.ray.origin = ray.origin;
    caster.ray.direction = ray.direction;
    let listed: Vec<Entity> = hierarchy(w).into_iter().map(|r| r.0).collect();
    for hit in caster.intersect_object(&w.scene.arena, w.scene.root, true) {
        if w.node(hit.object).is_some_and(|n| n.name == "gizmos") {
            continue;
        }
        let mut id = Some(hit.object);
        while let Some(at) = id {
            if listed.contains(&at) {
                return Some(at);
            }
            id = w.node(at).and_then(|n| n.parent);
        }
        return Some(hit.object);
    }
    None
}

fn draw(w: &mut World) {
    let editor = w.resource::<Editor>();
    let (selected, mode) = (editor.selected.filter(|&s| w.is_alive(s)), editor.mode);
    let colors = [
        Color::from_hex(0xe5484d),
        Color::from_hex(0x46a758),
        Color::from_hex(0x3e63dd),
    ];
    if let Some(id) = selected
        && let Some(origin) = gizmo_origin(w, id)
    {
        let size = gizmo_size(w, origin);
        let active = w.resource::<Editor>().drag.map(|d| d.axis);
        let g = w.resource_mut::<Gizmos>();
        for (axis, color) in Axis::ALL.into_iter().zip(colors) {
            let color = if active == Some(axis) {
                Color::from_hex(0xffd60a)
            } else {
                color
            };
            let v = axis.vector();
            match mode {
                Mode::Move => {
                    g.arrow(origin, origin + v * size, color);
                }
                Mode::Scale => {
                    g.line(origin, origin + v * size, color);
                    g.sphere(origin + v * size, size * 0.05, color);
                }
                Mode::Rotate => {
                    let (a, b) = match axis {
                        Axis::X => (Vector3::new(0.0, 1.0, 0.0), Vector3::new(0.0, 0.0, 1.0)),
                        Axis::Y => (Vector3::new(0.0, 0.0, 1.0), Vector3::new(1.0, 0.0, 0.0)),
                        Axis::Z => (Vector3::new(1.0, 0.0, 0.0), Vector3::new(0.0, 1.0, 0.0)),
                    };
                    g.circle(origin, a, b, size, color);
                }
            }
        }
    }

    // The hierarchy on the left, the inspector on the right, the status line
    // along the bottom.
    let rows = hierarchy(w);
    let inspector: Vec<String> = selected.map_or_else(Vec::new, |id| {
        let chosen = w.resource::<Editor>().field;
        let mut lines = Vec::new();
        if let Some(n) = w.node(id) {
            let p = n.position;
            let s = n.scale;
            lines.push(format!("position ({:.2}, {:.2}, {:.2})", p.x, p.y, p.z));
            lines.push(format!("scale ({:.2}, {:.2}, {:.2})", s.x, s.y, s.z));
        }
        for (i, (c, f, v)) in fields(w, id).into_iter().enumerate() {
            let mark = if i == chosen { ">" } else { " " };
            lines.push(format!("{mark} {c}.{f} = {v}"));
        }
        lines
    });
    let e = w.resource::<Editor>();
    let status = format!(
        "EDITOR  {:?}{}  undo {} redo {}  {}",
        e.mode,
        if e.snap.is_some() { " snap" } else { "" },
        e.history.undo_steps(),
        e.history.redo_steps(),
        e.message
    );
    with_hud(w, |hud| {
        let (_, height) = hud.size();
        let height = height as f32;
        hud.no_stroke();
        hud.text_size(13.0);
        hud.fill_alpha(Color::from_hex(0x000000), 0.6);
        hud.rect(8.0, 8.0, 220.0, 12.0 + 16.0 * rows.len().min(40) as f32);
        for (i, (id, depth, name)) in rows.iter().take(40).enumerate() {
            hud.fill(if Some(*id) == selected {
                Color::from_hex(0xffd60a)
            } else {
                Color::WHITE
            });
            hud.text(16.0 + 12.0 * *depth as f32, 24.0 + 16.0 * i as f32, name);
        }
        if !inspector.is_empty() {
            let (width, _) = hud.size();
            let x = width as f32 - 300.0;
            hud.fill_alpha(Color::from_hex(0x000000), 0.6);
            hud.rect(x - 8.0, 8.0, 300.0, 12.0 + 16.0 * inspector.len() as f32);
            hud.fill(Color::WHITE);
            for (i, line) in inspector.iter().enumerate() {
                hud.text(x, 24.0 + 16.0 * i as f32, line);
            }
        }
        hud.fill_alpha(Color::from_hex(0x000000), 0.6);
        hud.rect(0.0, height - 24.0, 900.0, 24.0);
        hud.fill(Color::WHITE);
        hud.text(8.0, height - 8.0, &status);
    });
}
