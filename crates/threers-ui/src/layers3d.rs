//! 2.5D layers: flat boxes in a shared 3D space seen through one camera,
//! limbs that reach for a point, and boxes that ride along a path.
//!
//! - **Camera** ([`Ui::set_camera`]): every turned or lifted box
//!   ([`Transform3d`](crate::depth::Transform3d)) inside the scope is seen
//!   from one eye instead of from in front of its own middle: they share a
//!   vanishing point, and the camera pans, dollies in and out, and orbits
//!   round a target, as a compositor's camera layer does. Its settings
//!   animate with [`Property::Camera`](crate::animation::Property::Camera).
//! - **Two-bone IK** ([`two_bone`], [`Ui::reach`]): an upper and a lower
//!   bone (boxes, each with its joint at its left edge's middle) turned so
//!   the end of the lower one reaches a point: an arm, a leg, a crane.
//! - **Riding** ([`Ui::set_ride`]): a box placed a share of the way along
//!   another node's path, by length, turned along it if asked: a satellite
//!   on its orbit, a car on its road. The share animates with
//!   [`Property::RideAt`](crate::animation::Property::RideAt).
//!
//! Lighting is the depth module's ([`Ui::set_light`], `shading`, `glare`).
//!
//! ```
//! use threers_ui::depth::Transform3d;
//! use threers_ui::layers3d::Camera;
//! use threers_ui::{style, FixedWidthText, Ui};
//!
//! let mut ui = Ui::new();
//! let root = ui.root();
//! let stage = ui.add_box(root, style! { width: 800px; height: 600px; });
//! let card = ui.add_box(stage, style! { width: 200px; height: 120px; });
//! ui.set_transform3d(card, Transform3d { depth: -300.0, ..Transform3d::default() });
//! ui.set_camera(stage, Some(Camera { yaw: 0.3, ..Camera::default() }));
//! ui.layout(800.0, 600.0, &mut FixedWidthText(7.0));
//! assert!(ui.camera(stage).is_some());
//! ```

use crate::depth::Transform3d;
use crate::tree::{NodeId, Rect, Ui};

/// A camera over a scope's 3D boxes. Lengths in pixels, angles in radians.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    /// Where it looks straight at, as fractions of the scope's box
    /// (`(0.5, 0.5)` its middle): the vanishing point.
    pub look_at: (f32, f32),
    /// The camera moved across and down (the scene moves the other way).
    pub pan: (f32, f32),
    /// The camera moved toward the scene (positive) or back.
    pub dolly: f32,
    /// Orbited round the target: turned about the vertical (yaw) and the
    /// horizontal (pitch).
    pub yaw: f32,
    pub pitch: f32,
    /// How deep the orbit's centre is (0 the scope's plane).
    pub target_depth: f32,
    /// The eye's distance from the plane: less is more dramatic.
    pub perspective: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            look_at: (0.5, 0.5),
            pan: (0.0, 0.0),
            dolly: 0.0,
            yaw: 0.0,
            pitch: 0.0,
            target_depth: 0.0,
            perspective: 1200.0,
        }
    }
}

impl Camera {
    /// Its settings as numbers, by [`Property::Camera`](crate::animation::Property::Camera)'s index: pan x,
    /// pan y, dolly, yaw, pitch, target depth, perspective.
    pub fn get(&self, i: usize) -> f32 {
        match i {
            0 => self.pan.0,
            1 => self.pan.1,
            2 => self.dolly,
            3 => self.yaw,
            4 => self.pitch,
            5 => self.target_depth,
            _ => self.perspective,
        }
    }

    pub fn set(&mut self, i: usize, v: f32) {
        match i {
            0 => self.pan.0 = v,
            1 => self.pan.1 = v,
            2 => self.dolly = v,
            3 => self.yaw = v,
            4 => self.pitch = v,
            5 => self.target_depth = v,
            _ => self.perspective = v.max(1.0),
        }
    }

    /// How it sees the scope `scope` (its box in the window).
    pub fn view(&self, scope: Rect) -> View {
        View {
            eye: (
                scope.x + scope.width * self.look_at.0,
                scope.y + scope.height * self.look_at.1,
            ),
            pan: self.pan,
            dolly: self.dolly,
            yaw: self.yaw,
            pitch: self.pitch,
            target_depth: self.target_depth,
            perspective: self.perspective,
        }
    }
}

/// A camera placed over a scope: what a [`Transform3d`] projects through.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    /// The vanishing point, in window pixels.
    pub eye: (f32, f32),
    pub pan: (f32, f32),
    pub dolly: f32,
    pub yaw: f32,
    pub pitch: f32,
    pub target_depth: f32,
    pub perspective: f32,
}

impl View {
    /// A point of the scene (window pixels, depth toward the viewer) as
    /// the camera has it: panned, orbited round its target, dollied.
    pub fn see(&self, x: f32, y: f32, z: f32) -> (f32, f32, f32) {
        let (x, y) = (x - self.pan.0, y - self.pan.1);
        let (tx, ty, tz) = (self.eye.0, self.eye.1, self.target_depth);
        let (dx, dy, dz) = (x - tx, y - ty, z - tz);
        // Yaw about the vertical, then pitch about the horizontal.
        let (sy, cy) = self.yaw.sin_cos();
        let (dx, dz) = (dx * cy + dz * sy, -dx * sy + dz * cy);
        let (sp, cp) = self.pitch.sin_cos();
        let (dy, dz) = (dy * cp - dz * sp, dy * sp + dz * cp);
        (tx + dx, ty + dy, tz + dz + self.dolly)
    }
}

/// A box placed along a path. See the [module docs](self).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ride {
    /// The path node it rides.
    pub path: NodeId,
    /// How far along, 0 to 1 of its length (measured in the path's own
    /// units, as a trim measures it; past 1 round again on a closed path).
    pub at: f32,
    /// Turned to face along the path.
    pub orient: bool,
}

/// The angles that put a two-bone limb's end at `target`: the upper
/// bone's (from the x axis, clockwise as y runs down) and the lower's
/// relative to it, for bones `upper` and `lower` long from `root`. `bend`
/// picks the elbow's side. Out of reach, the limb points straight at it.
///
/// ```
/// let (a, b) = threers_ui::layers3d::two_bone((0.0, 0.0), 1.0, 1.0, (1.0, 1.0), true);
/// let elbow = (a.cos(), a.sin());
/// let hand = (elbow.0 + (a + b).cos(), elbow.1 + (a + b).sin());
/// assert!((hand.0 - 1.0).abs() < 1e-5 && (hand.1 - 1.0).abs() < 1e-5);
/// ```
pub fn two_bone(
    root: (f32, f32),
    upper: f32,
    lower: f32,
    target: (f32, f32),
    bend: bool,
) -> (f32, f32) {
    let (dx, dy) = (target.0 - root.0, target.1 - root.1);
    let d = dx
        .hypot(dy)
        .clamp((upper - lower).abs() + 1e-4, upper + lower - 1e-4);
    let toward = dy.atan2(dx);
    // The law of cosines for the triangle root, elbow, hand.
    let cos_root = ((upper * upper + d * d - lower * lower) / (2.0 * upper * d)).clamp(-1.0, 1.0);
    let cos_elbow =
        ((upper * upper + lower * lower - d * d) / (2.0 * upper * lower)).clamp(-1.0, 1.0);
    let s = if bend { 1.0 } else { -1.0 };
    let a = toward - s * cos_root.acos();
    let b = s * (std::f32::consts::PI - cos_elbow.acos());
    (a, b)
}

impl Ui {
    /// Sees the 3D boxes inside `scope` through `camera` (`None`: each
    /// from in front of its own middle, as before).
    pub fn set_camera(&mut self, scope: NodeId, camera: Option<Camera>) {
        match camera {
            Some(c) => self.env.cameras.insert(scope, c),
            None => self.env.cameras.remove(&scope),
        };
        self.touch_paint();
    }

    pub fn camera(&self, scope: NodeId) -> Option<Camera> {
        self.env.cameras.get(&scope).copied()
    }

    /// Places `node` along a path (see [`Ride`]); `None` takes it off.
    pub fn set_ride(&mut self, node: NodeId, ride: Option<Ride>) {
        match ride {
            Some(r) => self.env.rides.insert(node, r),
            None => self.env.rides.remove(&node),
        };
        self.touch_paint();
    }

    pub fn ride(&self, node: NodeId) -> Option<Ride> {
        self.env.rides.get(&node).copied()
    }

    /// Turns `upper` and `lower` (bones: boxes laid out end to end, each
    /// jointed at its left edge's middle, as long as it is wide) so the
    /// lower one's end reaches `target` (window pixels). Their other
    /// transform settings are kept.
    pub fn reach(&mut self, upper: NodeId, lower: NodeId, target: (f32, f32), bend: bool) {
        let (ru, rl) = (self.rect(upper), self.rect(lower));
        let root = (ru.x, ru.y + ru.height / 2.0);
        let (a, b) = two_bone(root, ru.width, rl.width, target, bend);
        let elbow = (root.0 + ru.width * a.cos(), root.1 + ru.width * a.sin());
        let rest = (rl.x, rl.y + rl.height / 2.0);
        let t = self.transform3d(upper).unwrap_or_default();
        self.set_transform3d(
            upper,
            Transform3d {
                origin: (0.0, 0.5),
                rotate_z: a,
                ..t
            },
        );
        let t = self.transform3d(lower).unwrap_or_default();
        self.set_transform3d(
            lower,
            Transform3d {
                origin: (0.0, 0.5),
                rotate_z: a + b,
                translate_x: elbow.0 - rest.0,
                translate_y: elbow.1 - rest.1,
                ..t
            },
        );
    }

    /// `node`'s transform as it is painted: its own, seen through the
    /// camera of the nearest scope around it, and moved onto the path it
    /// rides.
    pub(crate) fn scene_transform(&self, node: NodeId) -> Option<Transform3d> {
        let ride = self
            .env
            .rides
            .get(&node)
            .and_then(|r| self.ride_place(node, r));
        let own = self.transform3d(node);
        let mut t = match (own, ride) {
            (None, None) => return None,
            (t, _) => t.unwrap_or_default(),
        };
        if let Some((dx, dy, angle)) = ride {
            t.translate_x += dx;
            t.translate_y += dy;
            t.rotate_z += angle;
        }
        if own.is_some()
            && let Some((scope, cam)) = self
                .ancestors(node)
                .skip(1)
                .find_map(|a| self.env.cameras.get(&a).map(|c| (a, *c)))
        {
            t.view = Some(cam.view(self.rect(scope)));
        }
        Some(t)
    }

    /// How far `node` moves to sit at its ride's place, and the path's
    /// heading there (if it is to turn).
    fn ride_place(&self, node: NodeId, ride: &Ride) -> Option<(f32, f32, f32)> {
        if !self.contains(ride.path) {
            return None;
        }
        let crate::NodeKind::Path { d, view_box, .. } = self.kind(ride.path) else {
            return None;
        };
        let lines = crate::path_ops::lines_of(d);
        let (pts, closed) = lines.into_iter().next()?;
        let mut pts = pts;
        if closed {
            pts.push(pts[0]);
        }
        let lengths: Vec<f32> = pts
            .windows(2)
            .scan(0.0, |acc, w| {
                *acc += (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1);
                Some(*acc)
            })
            .collect();
        let total = *lengths.last()?;
        let at = if closed {
            ride.at.rem_euclid(1.0)
        } else {
            ride.at.clamp(0.0, 1.0)
        } * total;
        let i = lengths.partition_point(|&l| l < at).min(lengths.len() - 1);
        let before = if i == 0 { 0.0 } else { lengths[i - 1] };
        let seg = (lengths[i] - before).max(1e-9);
        let f = (at - before) / seg;
        let (a, b) = (pts[i], pts[i + 1]);
        let p = (a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f);
        // From view-box units to the path's box in the window.
        let r = self.rect(ride.path);
        let (sx, sy) = (
            r.width / view_box[2].max(1e-6),
            r.height / view_box[3].max(1e-6),
        );
        let win = (
            r.x + (p.0 - view_box[0]) * sx,
            r.y + (p.1 - view_box[1]) * sy,
        );
        let me = self.rect(node);
        let heading = if ride.orient {
            ((b.1 - a.1) * sy).atan2((b.0 - a.0) * sx)
        } else {
            0.0
        };
        Some((
            win.0 - (me.x + me.width / 2.0),
            win.1 - (me.y + me.height / 2.0),
            heading,
        ))
    }
}

/// [`Property::Camera`](crate::animation::Property::Camera)'s settings, by name, for reading code.
pub mod camera_setting {
    pub const PAN_X: u8 = 0;
    pub const PAN_Y: u8 = 1;
    pub const DOLLY: u8 = 2;
    pub const YAW: u8 = 3;
    pub const PITCH: u8 = 4;
    pub const TARGET_DEPTH: u8 = 5;
    pub const PERSPECTIVE: u8 = 6;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::animation::Property;
    use crate::{style, FixedWidthText};

    fn stage() -> (Ui, NodeId, NodeId) {
        let mut ui = Ui::new();
        let root = ui.root();
        let stage = ui.add_box(root, style! { width: 800px; height: 600px; });
        let card = ui.add_box(
            stage,
            style! { position: absolute; left: 500px; top: 240px; width: 200px; height: 120px; },
        );
        ui.layout(800.0, 600.0, &mut FixedWidthText(7.0));
        (ui, stage, card)
    }

    /// Where the middle of `node`'s box is painted.
    fn middle(ui: &Ui, node: NodeId) -> (f32, f32) {
        let r = ui.rect(node);
        let t = ui.scene_transform(node).unwrap();
        t.project(r, r.x + r.width / 2.0, r.y + r.height / 2.0)
    }

    #[test]
    fn a_camera_shares_one_vanishing_point() {
        let (mut ui, stage, card) = stage();
        ui.set_transform3d(
            card,
            Transform3d {
                depth: -600.0,
                ..Transform3d::default()
            },
        );
        // On its own, a box sunk away shrinks about its own middle.
        let alone = middle(&ui, card);
        assert!((alone.0 - 600.0).abs() < 1e-3 && (alone.1 - 300.0).abs() < 1e-3);
        // Through a camera, it moves toward the stage's middle as well.
        ui.set_camera(stage, Some(Camera::default()));
        let seen = middle(&ui, card);
        let f = 1200.0 / 1800.0;
        assert!((seen.0 - (400.0 + 200.0 * f)).abs() < 1e-2, "{seen:?}");
        assert!((seen.1 - 300.0).abs() < 1e-2);
    }

    #[test]
    fn the_camera_pans_dollies_and_orbits() {
        let (mut ui, stage, card) = stage();
        ui.set_transform3d(card, Transform3d::default());
        let mut cam = Camera {
            pan: (100.0, 0.0),
            ..Camera::default()
        };
        ui.set_camera(stage, Some(cam));
        assert!(
            (middle(&ui, card).0 - 500.0).abs() < 1e-2,
            "panned right, the scene goes left"
        );
        cam.pan = (0.0, 0.0);
        cam.dolly = 600.0;
        ui.set_camera(stage, Some(cam));
        // Nearer: twice as far from the vanishing point.
        assert!(
            (middle(&ui, card).0 - 800.0).abs() < 1e-2,
            "{:?}",
            middle(&ui, card)
        );
        cam.dolly = 0.0;
        cam.yaw = std::f32::consts::FRAC_PI_2;
        ui.set_camera(stage, Some(cam));
        // A quarter turn round the middle: the box's offset goes into depth.
        let m = middle(&ui, card);
        assert!((m.0 - 400.0).abs() < 1e-2, "{m:?}");
        // Animated by property.
        ui.write(
            card,
            Property::Camera(camera_setting::YAW),
            crate::animation::Value::Number(0.0),
        );
        ui.write(
            stage,
            Property::Camera(camera_setting::YAW),
            crate::animation::Value::Number(0.0),
        );
        assert_eq!(ui.camera(stage).unwrap().yaw, 0.0);
    }

    #[test]
    fn a_limb_reaches_its_target() {
        let mut ui = Ui::new();
        let root = ui.root();
        let upper = ui.add_box(
            root,
            style! { position: absolute; left: 100px; top: 100px; width: 120px; height: 20px; },
        );
        let lower = ui.add_box(
            root,
            style! { position: absolute; left: 220px; top: 100px; width: 100px; height: 20px; },
        );
        ui.layout(600.0, 400.0, &mut FixedWidthText(7.0));
        let target = (220.0, 250.0);
        ui.reach(upper, lower, target, true);
        // The lower bone's far end, as painted.
        let r = ui.rect(lower);
        let t = ui.scene_transform(lower).unwrap();
        let hand = t.project(r, r.x + r.width, r.y + r.height / 2.0);
        assert!(
            (hand.0 - target.0).abs() < 0.5 && (hand.1 - target.1).abs() < 0.5,
            "{hand:?}"
        );
        // The elbow is where the upper bone ends.
        let ru = ui.rect(upper);
        let tu = ui.scene_transform(upper).unwrap();
        let elbow = tu.project(ru, ru.x + ru.width, ru.y + ru.height / 2.0);
        let start = t.project(r, r.x, r.y + r.height / 2.0);
        assert!((elbow.0 - start.0).abs() < 0.5 && (elbow.1 - start.1).abs() < 0.5);
    }

    #[test]
    fn a_box_rides_along_a_path() {
        let mut ui = Ui::new();
        let root = ui.root();
        let road = ui.add_path(
            root,
            style! { position: absolute; left: 0px; top: 0px; width: 200px; height: 100px; },
            vec!["M0 50 L100 50 L100 100".into()],
            [0.0, 0.0, 100.0, 100.0],
            Some(1.0),
            false,
        );
        let car = ui.add_box(
            root,
            style! { position: absolute; left: 300px; top: 300px; width: 10px; height: 10px; },
        );
        ui.layout(600.0, 400.0, &mut FixedWidthText(7.0));
        ui.set_ride(
            car,
            Some(Ride {
                path: road,
                at: 0.5,
                orient: true,
            }),
        );
        // Lengths in the path's own units, as a trim measures them: 100
        // along, then 50 down. Half way is 75 along, (150, 50) in the window
        // (the path's box is twice as wide as its view box).
        let m = middle(&ui, car);
        assert!(
            (m.0 - 150.0).abs() < 0.5 && (m.1 - 50.0).abs() < 0.5,
            "{m:?}"
        );
        // Three quarters: 12.5 down the second leg.
        ui.write(car, Property::RideAt, crate::animation::Value::Number(0.75));
        let m = middle(&ui, car);
        assert!(
            (m.0 - 200.0).abs() < 0.5 && (m.1 - 62.5).abs() < 0.5,
            "{m:?}"
        );
        assert!(
            (ui.scene_transform(car).unwrap().rotate_z - std::f32::consts::FRAC_PI_2).abs() < 1e-4,
            "turned down the second leg"
        );
    }
}
