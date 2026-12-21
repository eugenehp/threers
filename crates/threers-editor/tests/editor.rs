//! The editor against what it must do: the gizmo's arithmetic against points
//! worked out by hand, undo and redo against snapshots of the world taken
//! along the way, and a session driven by the mouse and keys.

use std::collections::BTreeMap;
use threers_ecs::prelude::*;
use threers_ecs::reflect;
use threers_editor::gizmo::{self, Axis, Ray};
use threers_editor::history::{self, Edit, History, Pose};
use threers_editor::{Editor, EditorPlugin, Mode};

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-4
}

fn toward(from: Vector3, to: Vector3) -> Ray {
    Ray::new(from, to - from)
}

#[test]
fn gizmo_arithmetic() {
    let eye = Vector3::new(0.5, 4.0, 10.0);
    let o = Vector3::new(1.0, 0.0, 0.0);
    // Pointing at two points on the X axis moves by the distance between them.
    let d = gizmo::translate_axis(
        &toward(eye, Vector3::new(2.0, 0.0, 0.0)),
        &toward(eye, Vector3::new(5.5, 0.0, 0.0)),
        o,
        Axis::X.vector(),
    )
    .unwrap();
    assert!(
        close(d.x, 3.5) && close(d.y, 0.0) && close(d.z, 0.0),
        "{d:?}"
    );
    // Pointing off the axis: the nearest point on it.
    let off = gizmo::along_axis(
        &toward(eye, Vector3::new(3.0, 0.0, 0.0)),
        o,
        Axis::X.vector(),
    )
    .unwrap();
    assert!(close(off, 2.0), "{off}");
    // Along the axis there is no answer.
    assert!(gizmo::along_axis(
        &Ray::new(Vector3::ZERO, Axis::X.vector()),
        o,
        Axis::X.vector()
    )
    .is_none());

    // A quarter turn round Y, from +X to -Z: right-handed, +90 degrees, and
    // the quaternion of it carries the first point onto the second.
    let a = Vector3::new(3.0, 0.0, 0.0);
    let b = Vector3::new(0.0, 0.0, -2.0);
    let up = Vector3::new(0.0, 6.0, 0.0);
    let angle = gizmo::rotate(
        &toward(up, a),
        &toward(up, b),
        Vector3::ZERO,
        Axis::Y.vector(),
    )
    .unwrap();
    assert!(close(angle, std::f32::consts::FRAC_PI_2), "{angle}");
    let turned = a
        .normalize()
        .apply_quaternion(Quaternion::from_axis_angle(Vector3::UP, angle));
    assert!((turned - b.normalize()).length() < 1e-4, "{turned:?}");

    // Twice as far out is twice the size.
    let k = gizmo::scale(
        &toward(eye, Vector3::new(2.0, 0.0, 0.0)),
        &toward(eye, Vector3::new(3.0, 0.0, 0.0)),
        o,
        Axis::X.vector(),
    )
    .unwrap();
    assert!(close(k, 2.0), "{k}");

    let p = gizmo::translate_plane(
        &toward(up, Vector3::new(1.0, 0.0, 1.0)),
        &toward(up, Vector3::new(2.0, 0.0, -1.0)),
        Vector3::ZERO,
        Vector3::UP,
    )
    .unwrap();
    assert!(
        close(p.x, 1.0) && close(p.y, 0.0) && close(p.z, -2.0),
        "{p:?}"
    );

    assert_eq!(gizmo::snap(1.26, 0.5), 1.5);
    assert_eq!(gizmo::snap(-0.2, 0.5), 0.0);
    assert_eq!(gizmo::snap(0.37, 0.0), 0.37);

    // Which handle the pointer is on.
    let at = |p: Vector3| toward(eye, p);
    assert_eq!(
        gizmo::pick_arrow(&at(Vector3::new(0.8, 0.0, 0.0)), Vector3::ZERO, 1.0, 0.1),
        Some(Axis::X)
    );
    assert_eq!(
        gizmo::pick_arrow(&at(Vector3::new(0.0, 0.6, 0.0)), Vector3::ZERO, 1.0, 0.1),
        Some(Axis::Y)
    );
    assert_eq!(
        gizmo::pick_arrow(&at(Vector3::new(0.0, 0.0, 0.5)), Vector3::ZERO, 1.0, 0.1),
        Some(Axis::Z)
    );
    assert_eq!(
        gizmo::pick_arrow(&at(Vector3::new(0.5, 0.5, 0.0)), Vector3::ZERO, 1.0, 0.1),
        None
    );
    assert_eq!(
        gizmo::pick_ring(
            &toward(up, Vector3::new(0.0, 0.0, 2.0)),
            Vector3::ZERO,
            2.0,
            0.1
        ),
        Some(Axis::Y)
    );
}

#[derive(Default, Clone, PartialEq, Debug)]
struct Stats {
    hp: f32,
    armed: bool,
}
impl Component for Stats {}
reflect!(Stats { hp, armed });

/// Everything the editor can change, by name, with the parent's name.
type Snapshot = BTreeMap<String, (String, [u32; 10], Vec<(String, String)>)>;

fn snapshot(w: &World) -> Snapshot {
    let mut out = Snapshot::new();
    let root = w.scene.root;
    w.scene.arena.traverse(root, &mut |id, n| {
        if id == root {
            return;
        }
        let parent = n
            .parent
            .and_then(|p| w.node(p))
            .map(|p| p.name.clone())
            .unwrap_or_default();
        let (p, q, s) = (n.position, n.quaternion, n.scale);
        let bits = [p.x, p.y, p.z, q.x, q.y, q.z, q.w, s.x, s.y, s.z].map(f32::to_bits);
        let fields = w
            .inspect(id)
            .into_iter()
            .flat_map(|(c, fs)| {
                fs.into_iter()
                    .map(move |(f, v)| (format!("{c}.{f}"), format!("{v:?}")))
            })
            .collect();
        assert!(
            out.insert(n.name.clone(), (parent, bits, fields)).is_none(),
            "two named {}",
            n.name
        );
    });
    out
}

struct Rng(u64);
impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
    fn f(&mut self) -> f32 {
        self.below(2001) as f32 / 100.0 - 10.0
    }
}

/// Random edits, undos and redos; every undo and redo must give back the
/// world as it was at that step, entities deleted and made again included.
#[test]
fn undo_and_redo_give_back_each_step() {
    for seed in 1..=40u64 {
        let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        let mut w = World::new();
        w.register::<Stats>();
        let mut names = 0;
        let mut name = || {
            names += 1;
            // No spaces, so never what the editor names a copy ("n4 2").
            format!("n{names}")
        };
        for _ in 0..4 {
            let mut o = Object3D::group();
            o.name = name();
            let id = w.spawn(o);
            w.insert(
                id,
                Stats {
                    hp: 10.0,
                    armed: false,
                },
            );
            for _ in 0..rng.below(3) {
                let mut c = Object3D::group();
                c.name = name();
                let child = w.spawn_under(id, c);
                if rng.below(2) == 0 {
                    w.insert(
                        child,
                        Stats {
                            hp: 1.0,
                            armed: true,
                        },
                    );
                }
            }
        }
        let mut history = History::new();
        let mut states = vec![snapshot(&w)];
        let mut at = 0;
        for step in 0..120 {
            let mut alive = Vec::new();
            w.scene
                .arena
                .traverse(w.scene.root, &mut |id, _| alive.push(id));
            alive.remove(0);
            let op = rng.below(9);
            if op == 7 && history.undo_steps() > 0 {
                assert!(history.undo(&mut w));
                at -= 1;
                assert_eq!(snapshot(&w), states[at], "seed {seed} step {step}: undo");
                continue;
            }
            if op == 8 && history.redo_steps() > 0 {
                assert!(history.redo(&mut w));
                at += 1;
                assert_eq!(snapshot(&w), states[at], "seed {seed} step {step}: redo");
                continue;
            }
            if alive.is_empty() {
                continue;
            }
            let id = alive[rng.below(alive.len())];
            match op {
                0 | 1 => {
                    let before = Pose::of(&w, id).unwrap();
                    let after = Pose {
                        position: Vector3::new(rng.f(), rng.f(), rng.f()),
                        quaternion: Quaternion::from_axis_angle(Vector3::UP, rng.f()),
                        scale: Vector3::new(1.0, rng.f().abs() + 0.1, 1.0),
                    };
                    history.apply(
                        &mut w,
                        Edit::Pose {
                            entity: id,
                            before,
                            after,
                        },
                    );
                }
                2 if w.has::<Stats>(id) => {
                    let before =
                        threers_ecs::FieldValue::Number(f64::from(w.get::<Stats>(id).unwrap().hp));
                    let after = threers_ecs::FieldValue::Number(rng.f() as f64);
                    history.apply(
                        &mut w,
                        Edit::Field {
                            entity: id,
                            component: "Stats".into(),
                            field: "hp".into(),
                            before,
                            after,
                        },
                    );
                }
                3 => {
                    let before = w.node(id).unwrap().name.clone();
                    history.apply(
                        &mut w,
                        Edit::Rename {
                            entity: id,
                            before,
                            after: name(),
                        },
                    );
                }
                4 => {
                    let edit = history::despawn(&mut w, id).unwrap();
                    history.record(edit);
                }
                5 | 6 => {
                    let (_, edit) = history::duplicate(&mut w, id).unwrap();
                    history.record(edit);
                }
                _ => continue,
            }
            states.truncate(at + 1);
            states.push(snapshot(&w));
            at += 1;
        }
        // All the way back, and all the way forward again.
        while history.undo(&mut w) {
            at -= 1;
            assert_eq!(snapshot(&w), states[at], "seed {seed}: unwinding");
        }
        assert_eq!(at, 0);
        while history.redo(&mut w) {
            at += 1;
            assert_eq!(snapshot(&w), states[at], "seed {seed}: winding");
        }
        assert_eq!(at, states.len() - 1);
    }
}

#[test]
fn a_drag_is_one_step() {
    let mut w = World::new();
    let id = w.spawn(Object3D::group());
    let mut h = History::new();
    h.merging = true;
    let p = |x| Pose {
        position: Vector3::new(x, 0.0, 0.0),
        quaternion: Quaternion::IDENTITY,
        scale: Vector3::new(1.0, 1.0, 1.0),
    };
    for x in 1..5 {
        h.apply(
            &mut w,
            Edit::Pose {
                entity: id,
                before: p(x as f32 - 1.0),
                after: p(x as f32),
            },
        );
    }
    assert_eq!(h.undo_steps(), 1);
    h.undo(&mut w);
    assert_eq!(w.node(id).unwrap().position.x, 0.0);
}

/// The screen point of a world point, for a `width` by `height` view.
fn screen(camera: &PerspectiveCamera, p: Vector3, width: f32, height: f32) -> Vector2 {
    let ndc = p.project(&camera.view_matrix(), &camera.projection_matrix());
    Vector2::new((ndc.x + 1.0) / 2.0 * width, (1.0 - ndc.y) / 2.0 * height)
}

fn tap(app: &mut App, key: Key) {
    app.world.resource_mut::<Input>().press(key);
    app.frame(1.0 / 60.0);
    app.world.resource_mut::<Input>().release(key);
}

#[test]
fn a_session_with_the_mouse_and_keys() {
    let mut app = App::new();
    app.resource(Hud::new(800, 600));
    app.resource(MainCamera(PerspectiveCamera::new(
        50.0,
        800.0 / 600.0,
        0.1,
        100.0,
    )));
    app.world.register::<Stats>();
    app.plugin(EditorPlugin::new(
        std::env::temp_dir()
            .join("threers-editor-test.json")
            .to_string_lossy(),
    ));
    {
        let cam = &mut app.world.resource_mut::<MainCamera>().0;
        cam.position = Vector3::new(3.0, 4.0, 8.0);
        cam.look_at(Vector3::ZERO);
    }
    let mut o = Object3D::mesh(Mesh::new(
        BoxGeometry::new(1.0, 1.0, 1.0),
        Material::Basic(BasicMaterial::new(Color::WHITE)),
    ));
    o.name = "crate".into();
    let id = app.world.spawn(o);
    app.world.insert(
        id,
        Stats {
            hp: 5.0,
            armed: false,
        },
    );
    app.frame(1.0 / 60.0);

    // F1: editing, and the game's clock stops.
    tap(&mut app, Key::F1);
    assert!(app.world.resource::<Editor>().on);
    assert!(app.world.resource::<Time>().paused);

    // Click the crate: selected.
    let cam = app.world.resource::<MainCamera>().0.clone();
    let at = screen(&cam, Vector3::new(0.0, 0.0, 0.5), 800.0, 600.0);
    let input = app.world.resource_mut::<Input>();
    input.move_mouse(at);
    input.press(MouseButton::Left);
    app.frame(1.0 / 60.0);
    app.world.resource_mut::<Input>().release(MouseButton::Left);
    app.frame(1.0 / 60.0);
    assert_eq!(app.world.resource::<Editor>().selected, Some(id));

    // Drag the X arrow from 0.6 along it to 2.1 along it: the crate moves 1.5.
    let size = (cam.position - Vector3::ZERO).length() * 0.15;
    let from = screen(&cam, Vector3::new(size * 0.6, 0.0, 0.0), 800.0, 600.0);
    let to = screen(&cam, Vector3::new(size * 0.6 + 1.5, 0.0, 0.0), 800.0, 600.0);
    let input = app.world.resource_mut::<Input>();
    input.move_mouse(from);
    input.press(MouseButton::Left);
    app.frame(1.0 / 60.0);
    assert!(
        app.world.resource::<Editor>().dragging(),
        "the press missed the arrow"
    );
    for i in 1..=4 {
        let t = i as f32 / 4.0;
        app.world.resource_mut::<Input>().move_mouse(Vector2::new(
            from.x + (to.x - from.x) * t,
            from.y + (to.y - from.y) * t,
        ));
        app.frame(1.0 / 60.0);
    }
    app.world.resource_mut::<Input>().release(MouseButton::Left);
    app.frame(1.0 / 60.0);
    let p = app.world.node(id).unwrap().position;
    assert!(
        (p.x - 1.5).abs() < 0.02 && p.y.abs() < 1e-4 && p.z.abs() < 1e-4,
        "{p:?}"
    );
    assert_eq!(app.world.resource::<Editor>().history.undo_steps(), 1);

    // A field: hp up by a tenth, then a whole one.
    tap(&mut app, Key::Equal);
    app.world.resource_mut::<Input>().press(Key::ShiftLeft);
    tap(&mut app, Key::Equal);
    app.world.resource_mut::<Input>().release(Key::ShiftLeft);
    assert!((app.world.get::<Stats>(id).unwrap().hp - 6.1).abs() < 1e-4);

    // Rotate mode, then undo everything with Ctrl+Z.
    tap(&mut app, Key::KeyE);
    assert_eq!(app.world.resource::<Editor>().mode, Mode::Rotate);
    app.world.resource_mut::<Input>().press(Key::ControlLeft);
    for _ in 0..3 {
        tap(&mut app, Key::KeyZ);
    }
    app.world.resource_mut::<Input>().release(Key::ControlLeft);
    assert_eq!(app.world.node(id).unwrap().position, Vector3::ZERO);
    assert_eq!(app.world.get::<Stats>(id).unwrap().hp, 5.0);

    // Duplicate, delete the original, undo the delete: two crates again.
    app.world.resource_mut::<Input>().press(Key::ControlLeft);
    tap(&mut app, Key::KeyD);
    app.world.resource_mut::<Input>().release(Key::ControlLeft);
    let copy = app.world.resource::<Editor>().selected.unwrap();
    assert_ne!(copy, id);
    assert_eq!(app.world.node(copy).unwrap().name, "crate 2");
    app.world.resource_mut::<Editor>().selected = Some(id);
    tap(&mut app, Key::Delete);
    assert!(!app.world.is_alive(id));
    app.world.resource_mut::<Input>().press(Key::ControlLeft);
    tap(&mut app, Key::KeyZ);
    // Saved, changed, loaded back.
    tap(&mut app, Key::KeyS);
    app.world.resource_mut::<Input>().release(Key::ControlLeft);
    let names: Vec<String> = threers_editor::hierarchy(&app.world)
        .into_iter()
        .map(|r| r.2)
        .collect();
    assert_eq!(names, ["crate 2", "crate"]);
    let back = threers_editor::hierarchy(&app.world)[1].0;
    app.world.get_mut::<Stats>(back).unwrap().hp = 99.0;
    app.world.resource_mut::<Input>().press(Key::ControlLeft);
    tap(&mut app, Key::KeyO);
    app.world.resource_mut::<Input>().release(Key::ControlLeft);
    let message = app.world.resource::<Editor>().message.clone();
    assert!(message.starts_with("loaded"), "{message}");
    let back = threers_editor::hierarchy(&app.world)[1].0;
    assert_eq!(app.world.get::<Stats>(back).unwrap().hp, 5.0);

    // F1 again: playing, and the clock runs.
    tap(&mut app, Key::F1);
    assert!(!app.world.resource::<Editor>().on);
    assert!(!app.world.resource::<Time>().paused);
}
