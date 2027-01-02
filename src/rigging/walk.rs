//! Walking made from nothing: a cycle of steps for a rig's legs.
//!
//! Each foot is set down, stays where it is while the body goes over it,
//! and is lifted forward to where it is set down next; the legs reach for
//! their feet, and the body rises, falls and sways as they take its weight.
//! A [`Gait`] says in what order the feet go. The result is an
//! [`AnimationClip`] of one cycle that loops, or the pose at any moment of
//! it ([`walk_pose`]).
//!
//! ```
//! use threers::rigging::{walk_clip, Gait, Joint, Rig, WalkOptions};
//! use threers::{CylinderGeometry, Scene, StandardMaterial};
//!
//! // Two legs under a hip.
//! let rig = Rig::new(vec![
//!     Joint::new("Hips", None, [0.0, 1.0, 0.0]),
//!     Joint::new("LeftUpLeg", Some(0), [0.1, 0.9, 0.0]),
//!     Joint::new("LeftLeg", Some(1), [0.1, 0.5, 0.02]),
//!     Joint::new("LeftFoot", Some(2), [0.1, 0.1, 0.0]),
//!     Joint::new("RightUpLeg", Some(0), [-0.1, 0.9, 0.0]),
//!     Joint::new("RightLeg", Some(4), [-0.1, 0.5, 0.02]),
//!     Joint::new("RightFoot", Some(5), [-0.1, 0.1, 0.0]),
//! ])?;
//! let (root, legs) = rig.walk_legs(Gait::Biped)?;
//! let options = WalkOptions::for_legs(&rig, &legs);
//!
//! let mut scene = Scene::new();
//! let parent = scene.root;
//! let skin = CylinderGeometry::new(0.2, 0.2, 1.0, 8, 8, false, 0.0, std::f32::consts::TAU);
//! let rigged = rig.add_to(&mut scene, parent, &skin, StandardMaterial::default().into())?;
//! let clip = walk_clip(&rig, &rigged, root, &legs, &options, "Walk")?;
//! assert_eq!(clip.duration, options.cycle);
//! # Ok::<(), threers::rigging::RigError>(())
//! ```

use super::{fail, Rig, RigError, Rigged};
use crate::animation::{AnimationClip, KeyframeTrack, TrackTarget};
use crate::math::{Quaternion, Vector3};

/// In what order feet are set down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gait {
    /// Two legs, one after the other.
    Biped,
    /// Four legs, each on its own: hind left, front left, hind right, front
    /// right. Three feet are down most of the time.
    Walk,
    /// Four legs in pairs across the body: front left with hind right.
    Trot,
    /// Four legs in pairs along it: both left, then both right.
    Pace,
    /// The hind pair and then the front pair, each a little apart, and all
    /// four off the ground between.
    Gallop,
}

impl Gait {
    /// The share of a cycle a foot is down.
    pub fn duty(self) -> f32 {
        match self {
            Gait::Biped => 0.6,
            Gait::Walk => 0.7,
            Gait::Trot | Gait::Pace => 0.5,
            Gait::Gallop => 0.35,
        }
    }

    /// When in the cycle a foot is set down, 0 to 1.
    pub fn phase(self, front: bool, left: bool) -> f32 {
        match (self, front, left) {
            (Gait::Biped, _, true) => 0.0,
            (Gait::Biped, _, false) => 0.5,
            (Gait::Walk, false, true) => 0.0,
            (Gait::Walk, true, true) => 0.25,
            (Gait::Walk, false, false) => 0.5,
            (Gait::Walk, true, false) => 0.75,
            (Gait::Trot, true, true) | (Gait::Trot, false, false) => 0.0,
            (Gait::Trot, _, _) => 0.5,
            (Gait::Pace, _, true) => 0.0,
            (Gait::Pace, _, false) => 0.5,
            (Gait::Gallop, false, true) => 0.0,
            (Gait::Gallop, false, false) => 0.1,
            (Gait::Gallop, true, true) => 0.5,
            (Gait::Gallop, true, false) => 0.6,
        }
    }
}

/// A leg that steps: three joints of a rig, each the parent of the next.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WalkLeg {
    /// The joint that turns it: a hip or a shoulder.
    pub upper: usize,
    /// The joint that bends: a knee.
    pub lower: usize,
    /// The joint that is planted: an ankle.
    pub foot: usize,
    /// When in the cycle it is set down, 0 to 1.
    pub phase: f32,
}

/// How a rig walks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WalkOptions {
    /// How far the body goes in one cycle.
    pub stride: f32,
    /// How long one cycle takes, in seconds.
    pub cycle: f32,
    /// The share of a cycle a foot is down.
    pub duty: f32,
    /// How high a foot is lifted.
    pub step_height: f32,
    /// How far the body is lowered, so that a leg reaches its foot at both
    /// ends of a step. Too little and the feet leave the ground there.
    pub crouch: f32,
    /// How far the body rises and falls.
    pub bounce: f32,
    /// How far it sways to the side it stands on.
    pub sway: f32,
    pub up: Vector3,
    /// The way it walks.
    pub forward: Vector3,
    /// Keeps the body where it is, the ground going by under it. Otherwise
    /// the root joint goes forward by a stride each cycle.
    pub in_place: bool,
    /// Keys a second in a clip.
    pub fps: f32,
}

impl Default for WalkOptions {
    /// For legs a unit long: see [`for_legs`](Self::for_legs).
    fn default() -> Self {
        WalkOptions {
            stride: 1.2,
            cycle: 1.0,
            duty: 0.6,
            step_height: 0.12,
            crouch: 0.08,
            bounce: 0.02,
            sway: 0.015,
            up: Vector3::new(0.0, 1.0, 0.0),
            forward: Vector3::new(0.0, 0.0, 1.0),
            in_place: false,
            fps: 30.0,
        }
    }
}

impl WalkOptions {
    /// An easy walk for these legs: every length by how long they are, and
    /// low enough that the shortest of them reaches.
    pub fn for_legs(rig: &Rig, legs: &[WalkLeg]) -> WalkOptions {
        let o = WalkOptions::default();
        let long = legs
            .iter()
            .filter_map(|l| Limb::new(rig, l, &o).ok())
            .map(|l| l.a + l.b)
            .fold(f32::MAX, f32::min);
        let long = if long == f32::MAX { 1.0 } else { long };
        WalkOptions {
            stride: o.stride * long,
            step_height: o.step_height * long,
            crouch: o.crouch * long,
            bounce: o.bounce * long,
            sway: o.sway * long,
            ..o
        }
    }

    /// The same with a gait's share of the cycle on the ground.
    pub fn gait(mut self, gait: Gait) -> WalkOptions {
        self.duty = gait.duty();
        self
    }
}

/// A rig at one moment of its walk.
#[derive(Debug, Clone, PartialEq)]
pub struct WalkPose {
    /// How far the root joint is from where it rests.
    pub root: Vector3,
    /// How each joint of the legs is turned against its parent, by the
    /// joint's number. The others are not turned.
    pub turns: Vec<(usize, Quaternion)>,
}

fn v(p: [f64; 3]) -> Vector3 {
    Vector3::new(p[0] as f32, p[1] as f32, p[2] as f32)
}

/// The turn that takes the axes x, y, z onto three others, each set at
/// right angles.
fn turn(from: [Vector3; 3], to: [Vector3; 3]) -> Quaternion {
    // to · fromᵀ, by its rows and columns.
    let m = |r: usize, c: usize| -> f32 {
        (0..3)
            .map(|k| to[k].to_array()[r] * from[k].to_array()[c])
            .sum()
    };
    let trace = m(0, 0) + m(1, 1) + m(2, 2);
    let q = if trace > 0.0 {
        let s = (trace + 1.0).sqrt() * 2.0;
        [
            (m(2, 1) - m(1, 2)) / s,
            (m(0, 2) - m(2, 0)) / s,
            (m(1, 0) - m(0, 1)) / s,
            0.25 * s,
        ]
    } else if m(0, 0) > m(1, 1) && m(0, 0) > m(2, 2) {
        let s = (1.0 + m(0, 0) - m(1, 1) - m(2, 2)).sqrt() * 2.0;
        [
            0.25 * s,
            (m(0, 1) + m(1, 0)) / s,
            (m(0, 2) + m(2, 0)) / s,
            (m(2, 1) - m(1, 2)) / s,
        ]
    } else if m(1, 1) > m(2, 2) {
        let s = (1.0 + m(1, 1) - m(0, 0) - m(2, 2)).sqrt() * 2.0;
        [
            (m(0, 1) + m(1, 0)) / s,
            0.25 * s,
            (m(1, 2) + m(2, 1)) / s,
            (m(0, 2) - m(2, 0)) / s,
        ]
    } else {
        let s = (1.0 + m(2, 2) - m(0, 0) - m(1, 1)).sqrt() * 2.0;
        [
            (m(0, 2) + m(2, 0)) / s,
            (m(1, 2) + m(2, 1)) / s,
            0.25 * s,
            (m(1, 0) - m(0, 1)) / s,
        ]
    };
    Quaternion::new(q[0], q[1], q[2], q[3]).normalize()
}

/// A leg as it rests.
struct Limb {
    hip: Vector3,
    foot: Vector3,
    /// How long its two bones are.
    a: f32,
    b: f32,
    /// The side its knee is on.
    pole: Vector3,
    /// Its bones' axes at rest: along the bone, across the leg's plane, and
    /// the third.
    upper: [Vector3; 3],
    lower: [Vector3; 3],
}

fn axes(along: Vector3, across: Vector3) -> [Vector3; 3] {
    let x = along.normalize();
    [x, across, x.cross(across)]
}

impl Limb {
    fn new(rig: &Rig, leg: &WalkLeg, o: &WalkOptions) -> Result<Limb, RigError> {
        let joints = rig.joints();
        let at = |i: usize| joints.get(i).map(|j| v(j.at));
        let (Some(hip), Some(knee), Some(foot)) = (at(leg.upper), at(leg.lower), at(leg.foot))
        else {
            return fail("a leg names a joint the rig has not");
        };
        if joints[leg.lower].parent != Some(leg.upper) || joints[leg.foot].parent != Some(leg.lower)
        {
            return fail(format!(
                "the leg at {:?} is not three joints each under the last",
                joints[leg.upper].name
            ));
        }
        let (a, b) = (knee.distance_to(hip), foot.distance_to(knee));
        if a < 1e-6 || b < 1e-6 {
            return fail(format!(
                "the leg at {:?} has a bone of no length",
                joints[leg.upper].name
            ));
        }
        // The side the knee is on: where it is off the line from hip to
        // foot, or forward for a leg that rests straight.
        let line = (foot - hip).normalize();
        let off = (knee - hip) - line * (knee - hip).dot(line);
        let mut pole = if off.length() > 1e-3 * (a + b) {
            off
        } else {
            o.forward - line * o.forward.dot(line)
        };
        if pole.length() < 1e-6 {
            pole = o.up.cross(line);
        }
        let pole = pole.normalize();
        let across = line.cross(pole).normalize();
        // A straight leg's bones are in any plane: take them as on the line.
        let flat = |d: Vector3| (d - across * d.dot(across)).normalize();
        Ok(Limb {
            hip,
            foot,
            a,
            b,
            pole,
            upper: axes(flat(knee - hip), across),
            lower: axes(flat(foot - knee), across),
        })
    }

    /// How the upper and lower bones are turned, in the rig's space, for the
    /// hip and the foot at two places; and where the foot then is.
    fn reach(&self, hip: Vector3, foot: Vector3) -> (Quaternion, Quaternion, Vector3) {
        let (a, b) = (self.a, self.b);
        let to = foot - hip;
        let far = to
            .length()
            .clamp((a - b).abs() + 1e-5, (a + b) * (1.0 - 1e-5));
        let line = if to.length() > 1e-9 {
            to.normalize()
        } else {
            (self.foot - self.hip).normalize()
        };
        let foot = hip + line * far;
        let mut side = self.pole - line * self.pole.dot(line);
        if side.length() < 1e-6 {
            side = self.upper[2];
        }
        let side = side.normalize();
        let across = line.cross(side).normalize();
        let cos = ((a * a + far * far - b * b) / (2.0 * a * far)).clamp(-1.0, 1.0);
        let knee = hip + (line * cos + side * (1.0 - cos * cos).sqrt()) * a;
        let upper = turn(self.upper, axes(knee - hip, across));
        let lower = turn(self.lower, axes(foot - knee, across));
        (upper, lower, foot)
    }
}

/// The rig at one moment of its walk: `phase` is how far through the cycle,
/// 0 to 1, and beyond for the cycles after. The root is moved and the legs'
/// joints turned; feet stay level.
///
/// # Errors
/// If `root` or a leg names a joint the rig has not, a leg is not three
/// joints each under the last, or a joint above a leg is one of another
/// leg's.
pub fn walk_pose(
    rig: &Rig,
    root: usize,
    legs: &[WalkLeg],
    options: &WalkOptions,
    phase: f32,
) -> Result<WalkPose, RigError> {
    let o = options;
    if root >= rig.joints().len() {
        return fail("the root is not a joint of the rig");
    }
    let (up, forward) = (o.up.normalize(), o.forward.normalize());
    let side = up.cross(forward).normalize();
    let duty = o.duty.clamp(0.05, 0.95);
    let tau = std::f32::consts::TAU;
    // Which side the body stands on, by the legs that are down.
    let mut lean = 0.0;
    let mut down = 0.0f32;
    let limbs: Vec<Limb> = legs
        .iter()
        .map(|l| Limb::new(rig, l, o))
        .collect::<Result<_, _>>()?;
    let mid =
        limbs.iter().fold(Vector3::ZERO, |s, l| s + l.foot) * (1.0 / limbs.len().max(1) as f32);
    for (leg, limb) in legs.iter().zip(&limbs) {
        let u = (phase - leg.phase).rem_euclid(1.0);
        // Most in the middle of its stand.
        let weight = if u < duty {
            (u / duty * tau * 0.5).sin()
        } else {
            0.0
        };
        lean += weight * (limb.foot - mid).dot(side).signum();
        down += weight;
    }
    let lean = if down > 1e-6 { lean / down } else { 0.0 };
    // Lowest as weight comes onto a foot: once for each time feet are set
    // down, which is as often as there are different phases.
    let mut beats: Vec<i32> = legs
        .iter()
        .map(|l| (l.phase.rem_euclid(1.0) * 1000.0) as i32)
        .collect();
    beats.sort_unstable();
    beats.dedup();
    let beats = beats.len().max(1) as f32;
    let first = legs.first().map_or(0.0, |l| l.phase);
    let rise = -(((phase - first) * beats - 0.15) * tau).cos() * o.bounce;
    let travel = if o.in_place { 0.0 } else { o.stride * phase };
    let settle = up * (rise - o.crouch) + side * (lean * o.sway);
    let mut turns = Vec::with_capacity(legs.len() * 3);
    let reach = o.stride * duty;
    for (leg, limb) in legs.iter().zip(&limbs) {
        let u = (phase - leg.phase).rem_euclid(1.0);
        // Where the foot is from where it rests, the body being still.
        let (along, lift) = if u < duty {
            (reach * (0.5 - u / duty), 0.0)
        } else {
            // Forward by a whole stride over the ground, starting and
            // ending still on it.
            let t = (u - duty) / (1.0 - duty);
            let gone = t - (tau * t).sin() / tau;
            let along = -0.5 * reach + o.stride * gone - o.stride * (1.0 - duty) * t;
            (
                along,
                o.step_height * (std::f32::consts::PI * t).sin().powi(2),
            )
        };
        let foot = limb.foot + forward * along + up * lift;
        let (upper, lower, _) = limb.reach(limb.hip + settle, foot);
        turns.push((leg.upper, upper));
        turns.push((leg.lower, upper.invert().multiply(lower)));
        // Level, whatever the leg does.
        turns.push((leg.foot, lower.invert()));
    }
    Ok(WalkPose {
        root: settle + forward * travel,
        turns,
    })
}

/// One cycle of a walk as a clip for a rig in a scene: the root joint's
/// place and the turns of the legs' joints, keyed
/// [`fps`](WalkOptions::fps) times a second, the last key the first again
/// (but for the stride the root has gone, unless it walks in place).
///
/// # Errors
/// As [`walk_pose`], or if `rigged` is not of this rig.
pub fn walk_clip(
    rig: &Rig,
    rigged: &Rigged,
    root: usize,
    legs: &[WalkLeg],
    options: &WalkOptions,
    name: &str,
) -> Result<AnimationClip, RigError> {
    if rigged.joints.len() != rig.joints().len() {
        return fail("the scene's joints are not this rig's");
    }
    let frames = ((options.cycle * options.fps).round() as usize).max(2);
    let times: Vec<f32> = (0..=frames)
        .map(|i| options.cycle * i as f32 / frames as f32)
        .collect();
    let poses: Vec<WalkPose> = (0..=frames)
        .map(|i| walk_pose(rig, root, legs, options, i as f32 / frames as f32))
        .collect::<Result<_, _>>()?;
    let joints = rig.joints();
    let rest = v(joints[root].at)
        - joints[root]
            .parent
            .map_or(Vector3::ZERO, |p| v(joints[p].at));
    let mut tracks = vec![KeyframeTrack::vector(
        rigged.joints[root],
        TrackTarget::Position,
        times.clone(),
        poses.iter().map(|p| rest + p.root).collect(),
    )];
    for k in 0..poses[0].turns.len() {
        let joint = poses[0].turns[k].0;
        let mut turns: Vec<Quaternion> = poses.iter().map(|p| p.turns[k].1).collect();
        // The same turn has two signs: keep to the nearer, so that nothing
        // goes the long way round between keys.
        for i in 1..turns.len() {
            let (a, b) = (turns[i - 1], turns[i]);
            if a.x * b.x + a.y * b.y + a.z * b.z + a.w * b.w < 0.0 {
                turns[i] = Quaternion::new(-b.x, -b.y, -b.z, -b.w);
            }
        }
        tracks.push(KeyframeTrack::quaternion(
            rigged.joints[joint],
            TrackTarget::Quaternion,
            times.clone(),
            turns,
        ));
    }
    Ok(AnimationClip::new(name, options.cycle, tracks))
}

impl Rig {
    /// The root and the legs of a rig that [`Rig::fit`] or
    /// [`Rig::fit_quadruped`] made, or one with their joint names, with the
    /// order a gait sets them down in: `LeftUpLeg`, `LeftLeg` and
    /// `LeftFoot` and the same on the right for [`Gait::Biped`], and
    /// `FrontLeftUpLeg` to `HindRightFoot` for the others. The root is
    /// `Hips`.
    ///
    /// # Errors
    /// If a joint of those names is missing.
    pub fn walk_legs(&self, gait: Gait) -> Result<(usize, Vec<WalkLeg>), RigError> {
        let find = |name: String| {
            self.joint(&name)
                .ok_or_else(|| RigError(format!("the rig has no joint {name:?}")))
        };
        let ends: &[&str] = match gait {
            Gait::Biped => &[""],
            _ => &["Front", "Hind"],
        };
        let mut legs = Vec::new();
        for end in ends {
            for side in ["Left", "Right"] {
                legs.push(WalkLeg {
                    upper: find(format!("{end}{side}UpLeg"))?,
                    lower: find(format!("{end}{side}Leg"))?,
                    foot: find(format!("{end}{side}Foot"))?,
                    phase: gait.phase(*end == "Front", side == "Left"),
                });
            }
        }
        Ok((find("Hips".into())?, legs))
    }
}

#[cfg(test)]
mod tests;
