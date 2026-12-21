//! The shim's `DragControls`, `FlyControls` and `TransformControls` (its
//! gizmo and drag plane): what was left in their JavaScript once the controls
//! themselves ran in `crate::controls` — the pointer in NDC, the gizmo's
//! groups and which of them show, which handles and materials changed since
//! the last update, the hover pick, and what each control event does to the
//! object. The DOM listeners and `dispatchEvent` stay in JS.

use crate::controls::transform::gizmo::{Group, Handle, Mode};
use crate::controls::transform::{PropValue, TcEvent};

/// A pointer's client position over the element's bounding rect in NDC, as
/// three.js computes it: `(clientX - rect.left) / rect.width * 2 - 1`, and
/// `y` up.
pub fn pointer_ndc(client: [f64; 2], rect_min: [f64; 2], rect_size: [f64; 2]) -> [f64; 2] {
    [
        (client[0] - rect_min[0]) / rect_size[0] * 2.0 - 1.0,
        -(client[1] - rect_min[1]) / rect_size[1] * 2.0 + 1.0,
    ]
}

/// `FlyControls.moveState`'s keys, in the order `WebFlyControls.moveState`
/// returns them.
pub const FLY_MOVE_KEYS: [&str; 12] = [
    "up",
    "down",
    "left",
    "right",
    "forward",
    "back",
    "pitchUp",
    "pitchDown",
    "yawLeft",
    "yawRight",
    "rollLeft",
    "rollRight",
];

/// What a `drag` event writes back onto the dragged object from its node:
/// the quaternion in rotate mode, else the position, as `(field, values)`.
pub fn drag_pose(
    rotate: bool,
    position: [f64; 3],
    quaternion: [f64; 4],
) -> (&'static str, Vec<f64>) {
    if rotate {
        ("quaternion", quaternion.to_vec())
    } else {
        ("position", position.to_vec())
    }
}

/// The gizmo's groups in the order the shim creates them (each when the
/// first of its handles comes, as `setupGizmo` adds them), and each
/// handle's index into that list.
pub fn gizmo_groups(handles: &[Handle]) -> (Vec<(Group, Mode)>, Vec<usize>) {
    let mut groups: Vec<(Group, Mode)> = Vec::new();
    let mut of = Vec::with_capacity(handles.len());
    for h in handles {
        let key = (h.group, h.mode);
        let i = match groups.iter().position(|g| *g == key) {
            Some(i) => i,
            None => {
                groups.push(key);
                groups.len() - 1
            }
        };
        of.push(i);
    }
    (groups, of)
}

/// The groups' names in three.js's `gizmo` / `picker` / `helper`.
pub fn group_name(g: Group) -> &'static str {
    match g {
        Group::Gizmo => "gizmo",
        Group::Picker => "picker",
        Group::Helper => "helper",
    }
}

/// Whether a group shows when created: pickers are hidden.
pub fn group_starts_visible(g: Group) -> bool {
    g != Group::Picker
}

/// Whether each group shows for `mode` after an update: only the current
/// mode's gizmo and helper; the pickers stay hidden.
pub fn group_visibility(groups: &[(Group, Mode)], mode: &str) -> Vec<bool> {
    groups
        .iter()
        .map(|&(g, m)| g != Group::Picker && m.name() == mode)
        .collect()
}

/// Which records of `stride` numbers in `next` differ from `last` (all of
/// them when nothing was sent yet), compared as JavaScript's `!==` does.
pub fn changed_records(last: Option<&[f64]>, next: &[f64], stride: usize) -> Vec<usize> {
    let n = next.len() / stride.max(1);
    (0..n)
        .filter(|&i| {
            let r = i * stride..(i + 1) * stride;
            match last.and_then(|l| l.get(r.clone())) {
                Some(old) => old.iter().zip(&next[r]).any(|(a, b)| a != b),
                None => true,
            }
        })
        .collect()
}

/// `pointerHover`'s pick: the first hit (nearest first) whose handle is
/// visible.
pub fn first_visible_hit<'a>(names: &'a [String], visible: &[bool]) -> Option<&'a str> {
    names
        .iter()
        .zip(visible)
        .find(|(_, v)| **v)
        .map(|(n, _)| n.as_str())
}

/// What a control event does in the shim: a property's `<name>-changed`
/// and `change`, a pose field of the attached object set, or an event
/// dispatched (`type`, and `mode` for `mouseDown` / `mouseUp`).
#[derive(Debug, Clone, PartialEq)]
pub enum Emit<'a> {
    Prop(&'static str, &'a PropValue),
    Pose(&'static str, &'a [f64]),
    Event(&'static str, Option<&'a str>),
}

pub fn emit_of(e: &TcEvent) -> Emit<'_> {
    match e {
        TcEvent::Prop(name, value) => Emit::Prop(name, value),
        TcEvent::SetPosition(p) => Emit::Pose("position", p),
        TcEvent::SetQuaternion(q) => Emit::Pose("quaternion", q),
        TcEvent::SetScale(s) => Emit::Pose("scale", s),
        TcEvent::Change => Emit::Event("change", None),
        TcEvent::ObjectChange => Emit::Event("objectChange", None),
        TcEvent::MouseDown(m) => Emit::Event("mouseDown", Some(m)),
        TcEvent::MouseUp(m) => Emit::Event("mouseUp", Some(m)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controls::transform::gizmo::handles;
    use crate::controls::transform::math::{self, M4, Q, V3};
    use crate::controls::transform::{CameraState, ObjectState, Pointer, TransformControls};
    use std::f64::consts::PI;

    /// A perspective camera at `pos` looking at the origin (fov 50, aspect 1).
    fn camera_at(pos: V3) -> CameraState {
        let mut m = math::IDENTITY_M4;
        math::look_at(&mut m, pos, [0.0; 3], [0.0, 1.0, 0.0]);
        let q = math::quat_from_rotation_matrix(&m);
        let (fov, near, far) = (50.0_f64, 0.1_f64, 100.0_f64);
        let top = near * (PI / 180.0 * 0.5 * fov).tan();
        let (x, y) = (near / top, near / top);
        let c = -(far + near) / (far - near);
        let d = -2.0 * far * near / (far - near);
        let proj: M4 = [
            x, 0.0, 0.0, 0.0, 0.0, y, 0.0, 0.0, 0.0, 0.0, c, -1.0, 0.0, 0.0, d, 0.0,
        ];
        CameraState {
            matrix_world: math::compose(pos, q, [1.0; 3]),
            projection_matrix_inverse: math::invert(&proj),
            fov,
            near,
            far,
            ..CameraState::default()
        }
    }

    fn object(q: Q) -> ObjectState {
        ObjectState {
            position: [0.0; 3],
            quaternion: q,
            scale: [1.0; 3],
            matrix_world: math::compose([0.0; 3], q, [1.0; 3]),
            parent_matrix_world: Some(math::IDENTITY_M4),
        }
    }

    fn at(cam: &CameraState, p: V3, button: i32) -> Option<Pointer> {
        let view = math::invert(&cam.matrix_world);
        let proj = math::invert(&cam.projection_matrix_inverse);
        let v = math::apply_m4(math::apply_m4(p, &view), &proj);
        Some(Pointer {
            x: v[0],
            y: v[1],
            button,
        })
    }

    /// Grab `axis` in `mode` at world `from`, move to `to`: the events.
    fn drag(
        tc: &mut TransformControls,
        cam: &CameraState,
        obj: &ObjectState,
        axis: &str,
        from: V3,
        to: V3,
    ) -> Vec<TcEvent> {
        tc.set_has_object(true);
        tc.update_matrix_world(Some(obj), cam, &math::IDENTITY_M4);
        tc.pointer_hover(Some(axis));
        tc.update_matrix_world(Some(obj), cam, &math::IDENTITY_M4);
        tc.pointer_down(at(cam, from, 0), Some(obj), cam);
        assert!(tc.dragging());
        tc.pointer_move(at(cam, to, -1), Some(obj), cam)
    }

    fn quaternion(ev: &[TcEvent]) -> Q {
        ev.iter()
            .find_map(|e| match e {
                TcEvent::SetQuaternion(q) => Some(*q),
                _ => None,
            })
            .expect("rotated")
    }

    fn scale(ev: &[TcEvent]) -> V3 {
        ev.iter()
            .find_map(|e| match e {
                TcEvent::SetScale(s) => Some(*s),
                _ => None,
            })
            .expect("scaled")
    }

    fn about_z(deg: f64) -> Q {
        let h = deg.to_radians() / 2.0;
        [0.0, 0.0, h.sin(), h.cos()]
    }

    fn close(a: &[f64], b: &[f64], eps: f64) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < eps)
    }

    fn rotating(snap: Option<f64>, space: &str) -> TransformControls {
        let mut tc = TransformControls::new();
        tc.set_property("mode", PropValue::Str("rotate".into()));
        tc.set_property("space", PropValue::Str(space.into()));
        if let Some(s) = snap {
            tc.set_property("rotationSnap", PropValue::Num(s));
        }
        tc
    }

    /// Facing the Z ring head on, the angle is the pointer's sweep around
    /// the object: 50° counter-clockwise turns the object 50° about +Z.
    #[test]
    fn rotate_z_turns_by_the_swept_angle() {
        let cam = camera_at([0.0, 0.0, 5.0]);
        let obj = object(math::IDENTITY_Q);
        let mut tc = rotating(None, "world");
        let a = 50f64.to_radians();
        let ev = drag(
            &mut tc,
            &cam,
            &obj,
            "Z",
            [0.8, 0.0, 0.0],
            [0.8 * a.cos(), 0.8 * a.sin(), 0.0],
        );
        assert!(
            (tc.rotation_angle() - a).abs() < 1e-9,
            "{}",
            tc.rotation_angle()
        );
        assert!(
            close(&quaternion(&ev), &about_z(50.0), 1e-9),
            "{:?}",
            quaternion(&ev)
        );
        // The other way round is a negative angle.
        let mut tc = rotating(None, "world");
        let ev = drag(
            &mut tc,
            &cam,
            &obj,
            "Z",
            [0.8, 0.0, 0.0],
            [0.8 * a.cos(), -0.8 * a.sin(), 0.0],
        );
        assert!(close(&quaternion(&ev), &about_z(-50.0), 1e-9));
    }

    #[test]
    fn rotation_snap_rounds_the_angle_to_the_step() {
        let cam = camera_at([0.0, 0.0, 5.0]);
        let obj = object(math::IDENTITY_Q);
        let step = PI / 4.0;
        for (deg, snapped) in [(50.0, 45.0_f64), (70.0, 90.0), (20.0, 0.0), (-30.0, -45.0)] {
            let mut tc = rotating(Some(step), "world");
            let a = f64::to_radians(deg);
            let ev = drag(
                &mut tc,
                &cam,
                &obj,
                "Z",
                [0.8, 0.0, 0.0],
                [0.8 * a.cos(), 0.8 * a.sin(), 0.0],
            );
            assert!(
                (tc.rotation_angle() - snapped.to_radians()).abs() < 1e-12,
                "{deg}°"
            );
            assert!(
                close(&quaternion(&ev), &about_z(snapped), 1e-12),
                "{deg}°: {:?}",
                quaternion(&ev)
            );
        }
    }

    /// In local space the delta goes after the starting rotation; in world
    /// space before it. About the same axis both add up.
    #[test]
    fn rotate_delta_composes_with_the_start_in_either_space() {
        let cam = camera_at([0.0, 0.0, 5.0]);
        let start = about_z(30.0);
        let obj = object(start);
        for space in ["local", "world"] {
            let mut tc = rotating(Some(PI / 4.0), space);
            let (a, b) = (30f64.to_radians(), 80f64.to_radians());
            let ev = drag(
                &mut tc,
                &cam,
                &obj,
                "Z",
                [0.8 * a.cos(), 0.8 * a.sin(), 0.0],
                [0.8 * b.cos(), 0.8 * b.sin(), 0.0],
            );
            assert!(
                close(&quaternion(&ev), &about_z(75.0), 1e-9),
                "{space}: {:?}",
                quaternion(&ev)
            );
        }
    }

    #[test]
    fn scale_snap_rounds_and_never_reaches_zero() {
        let cam = camera_at([3.0, 4.0, 5.0]);
        let obj = object(math::IDENTITY_Q);
        let mut scaling = || {
            let mut tc = TransformControls::new();
            tc.set_property("mode", PropValue::Str("scale".into()));
            tc.set_property("scaleSnap", PropValue::Num(0.5));
            tc
        };
        // ×2.6 along X → 2.5; Y and Z untouched.
        let ev = drag(
            &mut scaling(),
            &cam,
            &obj,
            "X",
            [0.5, 0.0, 0.0],
            [1.3, 0.0, 0.0],
        );
        assert_eq!(scale(&ev), [2.5, 1.0, 1.0]);
        // ×0.1 rounds to 0, which three.js replaces by the step.
        let ev = drag(
            &mut scaling(),
            &cam,
            &obj,
            "X",
            [0.5, 0.0, 0.0],
            [0.05, 0.0, 0.0],
        );
        assert_eq!(scale(&ev), [0.5, 1.0, 1.0]);
    }

    #[test]
    fn local_translation_snap_rounds_along_the_object_axes() {
        let cam = camera_at([3.0, 4.0, 5.0]);
        let obj = object(about_z(90.0));
        let mut tc = TransformControls::new();
        tc.set_property("space", PropValue::Str("local".into()));
        tc.set_property("translationSnap", PropValue::Num(0.5));
        // The local X axis is world +Y: 0.7 along it snaps to 0.5.
        let ev = drag(&mut tc, &cam, &obj, "X", [0.0, 0.2, 0.0], [0.0, 0.9, 0.0]);
        let p = ev
            .iter()
            .find_map(|e| match e {
                TcEvent::SetPosition(p) => Some(*p),
                _ => None,
            })
            .expect("moved");
        assert!(close(&p, &[0.0, 0.5, 0.0], 1e-12), "{p:?}");
    }

    #[test]
    fn pointer_ndc_matches_three() {
        assert_eq!(
            pointer_ndc([10.0, 20.0], [10.0, 20.0], [200.0, 100.0]),
            [-1.0, 1.0]
        );
        assert_eq!(
            pointer_ndc([210.0, 120.0], [10.0, 20.0], [200.0, 100.0]),
            [1.0, -1.0]
        );
        assert_eq!(
            pointer_ndc([60.0, 45.0], [10.0, 20.0], [200.0, 100.0]),
            [-0.5, 0.5]
        );
    }

    #[test]
    fn groups_come_in_creation_order_and_show_by_mode() {
        let h = handles();
        let (groups, of) = gizmo_groups(&h);
        assert_eq!(groups.len(), 9);
        assert_eq!(groups[of[0]], (h[0].group, h[0].mode));
        for (i, handle) in h.iter().enumerate() {
            assert_eq!(groups[of[i]], (handle.group, handle.mode));
            assert!(of[i] <= of[..i].iter().copied().max().map_or(0, |m| m + 1));
        }
        let shown = group_visibility(&groups, "rotate");
        for (g, s) in groups.iter().zip(&shown) {
            assert_eq!(*s, g.0 != Group::Picker && g.1 == Mode::Rotate);
        }
        assert!(!group_starts_visible(Group::Picker));
    }

    #[test]
    fn changed_records_compare_like_strict_inequality() {
        let next = [1.0, 2.0, 3.0, 4.0, f64::NAN, 6.0];
        assert_eq!(changed_records(None, &next, 2), vec![0, 1, 2]);
        let last = [1.0, 2.0, 3.0, 5.0, f64::NAN, 6.0];
        // NaN !== NaN, so a NaN record always counts as changed.
        assert_eq!(changed_records(Some(&last), &next, 2), vec![1, 2]);
        assert_eq!(changed_records(Some(&last[..2]), &next, 2), vec![1, 2]);
    }

    #[test]
    fn hover_picks_the_first_visible_hit() {
        let names = ["XY".to_string(), "X".to_string(), "Y".to_string()];
        assert_eq!(first_visible_hit(&names, &[false, true, true]), Some("X"));
        assert_eq!(first_visible_hit(&names, &[false, false, false]), None);
    }

    #[test]
    fn events_map_to_props_poses_and_dispatches() {
        let v = PropValue::Bool(true);
        assert_eq!(
            emit_of(&TcEvent::Prop("dragging", v.clone())),
            Emit::Prop("dragging", &v)
        );
        assert_eq!(
            emit_of(&TcEvent::SetScale([1.0, 2.0, 3.0])),
            Emit::Pose("scale", &[1.0, 2.0, 3.0])
        );
        assert_eq!(
            emit_of(&TcEvent::MouseUp("rotate".into())),
            Emit::Event("mouseUp", Some("rotate"))
        );
        assert_eq!(
            emit_of(&TcEvent::ObjectChange),
            Emit::Event("objectChange", None)
        );
        assert_eq!(
            drag_pose(true, [1.0; 3], [0.0, 0.0, 0.0, 1.0]).0,
            "quaternion"
        );
        assert_eq!(
            drag_pose(false, [1.0; 3], [0.0, 0.0, 0.0, 1.0]),
            ("position", vec![1.0; 3])
        );
    }
}
