//! Corrections laid over a finished pose: two-bone IK and look-at.
//!
//! Both work in model space (the space of the character, in which the
//! skeleton's roots sit) and write local rotations back. Both turn joints by
//! composing a model-space turn onto what the animation gave, so whatever
//! twist and style the animation had is kept; nothing is rebuilt from
//! scratch.
//!
//! A model-space turn becomes a local one by conjugating with the parent's
//! orientation, which is exact when the scales above the joint are uniform.
//! Under non-uniform scale a turn is no longer a turn in the parent's frame
//! and the results drift; rigs that squash and stretch their limbs should
//! put these nodes above the scaled joints.

use crate::error::AnimError;
use crate::params::{ParamId, ParamKind, Params, Weight};
use crate::pose::{nlerp, Transform};
use crate::skeleton::Skeleton;
use threers_math::{Quaternion, Vector3};

/// Lengths below this fraction of the chain's length are treated as zero.
const TINY: f32 = 1e-6;

/// A unit vector along "v", or "None" when it is too short to have a direction.
fn direction(v: Vector3, scale: f32) -> Option<Vector3> {
    let len = v.length();
    (len.is_finite() && len > TINY * scale.max(f32::MIN_POSITIVE)).then(|| v * (1.0 / len))
}

/// The part of "v" at right angles to the unit vector "axis", normalised.
fn across(v: Vector3, axis: Vector3, scale: f32) -> Option<Vector3> {
    direction(v - axis * v.dot(axis), scale)
}

/// Applies a model-space turn to a joint whose parent has model orientation
/// "parent": the joint's new local rotation.
fn turn_local(local: Quaternion, parent: Quaternion, turn: Quaternion) -> Quaternion {
    parent
        .conjugate()
        .multiply(turn)
        .multiply(parent)
        .multiply(local)
        .normalize()
}

/// Places the end of a two-bone chain (shoulder, elbow, wrist; hip, knee,
/// ankle) at a target by turning its upper two joints.
///
/// The solve is the closed form. The three joints and the target make a
/// triangle whose side lengths are all known: the two bones, and the
/// distance from the chain's root to the target. The law of cosines gives
/// the angle at the root, and with it where the middle joint has to be, in
/// the plane through the root, the target and the pole (or, with no pole,
/// in the plane the limb is already bent in, so a knee keeps pointing where
/// the animation pointed it). The root joint is then turned by the smallest
/// rotation that puts the middle joint there, and the middle joint by the
/// smallest one that puts the end on the target.
///
/// A target further than the two bones reach leaves the chain straight and
/// pointing at it. With "max_stretch" above one the bones may also lengthen,
/// by up to that factor, to get there.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TwoBoneIk {
    /// The joint the chain hangs from (shoulder, hip).
    pub root: usize,
    /// The hinge (elbow, knee): below "root" in the skeleton, though not
    /// necessarily its child.
    pub mid: usize,
    /// The end placed on the target (wrist, ankle): below "mid".
    pub tip: usize,
    /// A vector parameter: the target, in model space.
    pub target: ParamId,
    /// A vector parameter: a point, in model space, the hinge bends toward.
    pub pole: Option<ParamId>,
    /// 0 leaves the pose alone and 1 applies the whole solve.
    pub weight: Weight,
    /// How many times their length the bones may stretch to reach a far
    /// target: 1 for bones that do not stretch.
    pub max_stretch: f32,
}

impl TwoBoneIk {
    /// A solve at full weight, with no pole and no stretch.
    pub const fn new(root: usize, mid: usize, tip: usize, target: ParamId) -> Self {
        Self {
            root,
            mid,
            tip,
            target,
            pole: None,
            weight: Weight::Constant(1.0),
            max_stretch: 1.0,
        }
    }

    pub(crate) fn check_chain(&self, skeleton: &Skeleton) -> Result<(), AnimError> {
        for joint in [self.root, self.mid, self.tip] {
            skeleton.check_joint(joint)?;
        }
        if !skeleton.is_ancestor(self.root, self.mid) {
            return Err(AnimError::NotAncestor {
                ancestor: self.root,
                joint: self.mid,
            });
        }
        if !skeleton.is_ancestor(self.mid, self.tip) {
            return Err(AnimError::NotAncestor {
                ancestor: self.mid,
                joint: self.tip,
            });
        }
        if !self.max_stretch.is_finite() || self.max_stretch < 1.0 {
            return Err(AnimError::OutOfRange {
                what: "max_stretch",
            });
        }
        Ok(())
    }

    pub(crate) fn check_params(&self, params: &Params) -> Result<(), AnimError> {
        params.expect(self.target, ParamKind::Vector)?;
        if let Some(pole) = self.pole {
            params.expect(pole, ParamKind::Vector)?;
        }
        self.weight.check(params)
    }

    /// Solves toward a target on a pose given as a slice with one transform
    /// per skeleton joint. The chain must have passed its checks.
    pub(crate) fn solve_slice(
        &self,
        skeleton: &Skeleton,
        pose: &mut [Transform],
        target: Vector3,
        pole: Option<Vector3>,
        weight: f32,
    ) {
        let weight = if weight.is_finite() {
            weight.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if weight == 0.0 {
            return;
        }
        let a = skeleton.position_of(pose, self.root);
        let mut b = skeleton.position_of(pose, self.mid);
        let mut c = skeleton.position_of(pose, self.tip);
        let (mut upper, mut lower) = (b.distance_to(a), c.distance_to(b));
        let reach = upper + lower;
        if !(reach.is_finite() && reach > 0.0) {
            return;
        }
        let to_target = target - a;
        let mut distance = to_target.length();
        if !distance.is_finite() {
            return;
        }

        // Stretch: every translation on the way down from the root to the
        // tip is scaled by the same factor, which scales both bones by it and
        // leaves every angle alone.
        let stretch = (distance / reach).clamp(1.0, self.max_stretch.max(1.0));
        if stretch > 1.0 {
            let k = 1.0 + (stretch - 1.0) * weight;
            let mut joint = self.tip;
            while joint != self.root {
                pose[joint].translation = pose[joint].translation * k;
                match skeleton.parent(joint) {
                    Some(p) => joint = p,
                    None => break,
                }
            }
            b = skeleton.position_of(pose, self.mid);
            c = skeleton.position_of(pose, self.tip);
            upper = b.distance_to(a);
            lower = c.distance_to(b);
        }
        let reach = upper + lower;

        // The direction to the target; with the target on the root itself,
        // the way the chain already points.
        let Some(dir) = direction(to_target, reach)
            .or_else(|| direction(c - a, reach))
            .or_else(|| direction(b - a, reach))
        else {
            return;
        };
        // A triangle needs its long side between the difference and the sum
        // of the other two.
        distance = distance.clamp((upper - lower).abs().max(TINY * reach), reach);

        // The way the hinge bends: toward the pole, else the way it bends
        // now, else (a straight limb with no pole) any way across the limb.
        let bend = pole
            .and_then(|p| across(p - a, dir, reach))
            .or_else(|| across(b - a, dir, reach))
            .or_else(|| across(b - c, dir, reach))
            .or_else(|| {
                let axis = if dir.x.abs() < 0.9 {
                    Vector3::RIGHT
                } else {
                    Vector3::UP
                };
                across(axis, dir, 1.0)
            });
        let Some(bend) = bend else { return };

        // Law of cosines for the angle at the root, between the line
        // to the target and the upper bone. Worked in f64: near a straight
        // limb the cosine is within rounding of one, and the sine, its
        // square root's worth further from zero, is what places the hinge.
        // A limb at full stretch is straight exactly, not nearly.
        let (u, l, d) = (upper as f64, lower as f64, distance as f64);
        let cos = if distance >= reach {
            1.0
        } else {
            ((u * u + d * d - l * l) / (2.0 * u * d)).clamp(-1.0, 1.0)
        };
        let sin = (1.0 - cos * cos).max(0.0).sqrt() as f32;
        let cos = cos as f32;
        let new_b = a + (dir * cos + bend * sin) * upper;
        let new_c = a + dir * distance;

        let (Some(old_upper), Some(new_upper)) =
            (direction(b - a, reach), direction(new_b - a, reach))
        else {
            return;
        };
        let turn_root = Quaternion::from_unit_vectors(old_upper, new_upper).normalize();
        // Where the tip went when the root joint turned, carried rigidly.
        let moved_c = new_b + turn_root * (c - b);
        let (Some(old_lower), Some(new_lower)) = (
            direction(moved_c - new_b, reach),
            direction(new_c - new_b, reach),
        ) else {
            return;
        };
        let turn_mid = Quaternion::from_unit_vectors(old_lower, new_lower).normalize();

        let root_parent = skeleton.parent_rotation_of(pose, self.root);
        // Read before the root is rewritten: the middle joint's parent turns
        // with the root, which the conjugation below accounts for.
        let mid_parent = turn_root.multiply(skeleton.parent_rotation_of(pose, self.mid));
        let root_local = turn_local(pose[self.root].rotation, root_parent, turn_root);
        let mid_local = turn_local(pose[self.mid].rotation, mid_parent, turn_mid);
        pose[self.root].rotation = nlerp(pose[self.root].rotation, root_local, weight);
        pose[self.mid].rotation = nlerp(pose[self.mid].rotation, mid_local, weight);
    }

    /// Solves toward a target on a pose. "weight" of 1 applies the whole
    /// solve; the fields "target", "pole" and "weight" of the node are not
    /// read, so this can be used without a parameter set.
    pub fn solve(
        &self,
        skeleton: &Skeleton,
        pose: &mut crate::pose::Pose,
        target: Vector3,
        pole: Option<Vector3>,
        weight: f32,
    ) -> Result<(), AnimError> {
        if pose.len() != skeleton.len() {
            return Err(AnimError::JointCount {
                expected: skeleton.len(),
                found: pose.len(),
            });
        }
        self.check_chain(skeleton)?;
        self.solve_slice(skeleton, pose.joints_mut(), target, pole, weight);
        Ok(())
    }
}

/// Turns a joint so that one of its own axes points at a target: a head
/// toward a point of interest, an eye, a turret.
///
/// The turn is the smallest one that swings the axis onto the line to the
/// target, applied on top of the animated pose, so the roll the animation
/// gave about that axis is kept.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LookAt {
    pub joint: usize,
    /// The direction, in the joint's own frame, that is to point at the target.
    pub axis: Vector3,
    /// A vector parameter: the target, in model space.
    pub target: ParamId,
    /// 0 leaves the pose alone and 1 turns all the way.
    pub weight: Weight,
    /// The most the joint may be turned from where the animation left it,
    /// in radians: a neck only goes so far. "None" for no limit.
    pub max_angle: Option<f32>,
}

impl LookAt {
    /// Looking along "axis" at full weight, with no limit.
    pub const fn new(joint: usize, axis: Vector3, target: ParamId) -> Self {
        Self {
            joint,
            axis,
            target,
            weight: Weight::Constant(1.0),
            max_angle: None,
        }
    }

    pub(crate) fn check_chain(&self, skeleton: &Skeleton) -> Result<(), AnimError> {
        skeleton.check_joint(self.joint)?;
        let len = self.axis.length();
        if !len.is_finite() {
            return Err(AnimError::NonFinite {
                what: "look-at axis",
            });
        }
        if len < TINY {
            return Err(AnimError::OutOfRange {
                what: "look-at axis",
            });
        }
        if self.max_angle.is_some_and(|a| !a.is_finite() || a < 0.0) {
            return Err(AnimError::OutOfRange { what: "max_angle" });
        }
        Ok(())
    }

    pub(crate) fn check_params(&self, params: &Params) -> Result<(), AnimError> {
        params.expect(self.target, ParamKind::Vector)?;
        self.weight.check(params)
    }

    pub(crate) fn solve_slice(
        &self,
        skeleton: &Skeleton,
        pose: &mut [Transform],
        target: Vector3,
        weight: f32,
    ) {
        let weight = if weight.is_finite() {
            weight.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if weight == 0.0 {
            return;
        }
        let origin = skeleton.position_of(pose, self.joint);
        let orientation = skeleton.rotation_of(pose, self.joint);
        let Some(axis) = direction(self.axis, 1.0) else {
            return;
        };
        let forward = (orientation * axis).normalize();
        let offset = target - origin;
        let Some(wanted) = direction(offset, offset.length().max(1.0)) else {
            return;
        };
        let mut turn = Quaternion::from_unit_vectors(forward, wanted).normalize();
        if let Some(limit) = self.max_angle {
            let angle = forward.dot(wanted).clamp(-1.0, 1.0).acos();
            if angle > limit {
                // The same axis of turn, by the limit only.
                let Some(about) = direction(Vector3::new(turn.x, turn.y, turn.z), 1.0) else {
                    return;
                };
                turn = Quaternion::from_axis_angle(about, limit);
            }
        }
        let parent = skeleton.parent_rotation_of(pose, self.joint);
        let local = turn_local(pose[self.joint].rotation, parent, turn);
        pose[self.joint].rotation = nlerp(pose[self.joint].rotation, local, weight);
    }

    /// Turns the joint toward a target on a pose. The fields "target" and
    /// "weight" of the node are not read.
    pub fn solve(
        &self,
        skeleton: &Skeleton,
        pose: &mut crate::pose::Pose,
        target: Vector3,
        weight: f32,
    ) -> Result<(), AnimError> {
        if pose.len() != skeleton.len() {
            return Err(AnimError::JointCount {
                expected: skeleton.len(),
                found: pose.len(),
            });
        }
        self.check_chain(skeleton)?;
        self.solve_slice(skeleton, pose.joints_mut(), target, weight);
        Ok(())
    }
}

/// A correction applied to a whole pose after blending.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PostProcess {
    TwoBoneIk(TwoBoneIk),
    LookAt(LookAt),
}

impl PostProcess {
    pub(crate) fn check_chain(&self, skeleton: &Skeleton) -> Result<(), AnimError> {
        match self {
            Self::TwoBoneIk(ik) => ik.check_chain(skeleton),
            Self::LookAt(look) => look.check_chain(skeleton),
        }
    }

    pub(crate) fn check_params(&self, params: &Params) -> Result<(), AnimError> {
        match self {
            Self::TwoBoneIk(ik) => ik.check_params(params),
            Self::LookAt(look) => look.check_params(params),
        }
    }

    /// Applies the correction, reading its target and weight from "params".
    pub(crate) fn apply(&self, skeleton: &Skeleton, params: &Params, pose: &mut [Transform]) {
        match self {
            Self::TwoBoneIk(ik) => ik.solve_slice(
                skeleton,
                pose,
                params.vector(ik.target),
                ik.pole.map(|p| params.vector(p)),
                ik.weight.value(params),
            ),
            Self::LookAt(look) => look.solve_slice(
                skeleton,
                pose,
                params.vector(look.target),
                look.weight.value(params),
            ),
        }
    }
}
