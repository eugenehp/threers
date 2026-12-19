//! Poses and the arithmetic on them: blends, additive deltas and masks.
//!
//! Everything here works joint by joint on local transforms. Translations and
//! scales blend as plain weighted sums. Rotations blend as weighted sums of
//! quaternions too, then get normalised, with one care: "q" and "-q" are the
//! same rotation, so before a quaternion joins a sum it is flipped onto the
//! side of the sum it is nearer to. Without that, two nearly equal rotations
//! written with opposite signs would average to nearly nothing and the joint
//! would swing the long way round.

use crate::error::AnimError;
use threers_math::{Quaternion, Vector3};

/// A joint's place relative to its parent: scale, then rotate, then move.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transform {
    pub translation: Vector3,
    /// A unit quaternion.
    pub rotation: Quaternion,
    pub scale: Vector3,
}

impl Default for Transform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Transform {
    /// No move, no turn, scale one.
    pub const IDENTITY: Self = Self {
        translation: Vector3::ZERO,
        rotation: Quaternion::IDENTITY,
        scale: Vector3::ONE,
    };

    pub const fn new(translation: Vector3, rotation: Quaternion, scale: Vector3) -> Self {
        Self {
            translation,
            rotation,
            scale,
        }
    }

    pub const fn from_translation(translation: Vector3) -> Self {
        Self {
            translation,
            ..Self::IDENTITY
        }
    }

    pub const fn from_rotation(rotation: Quaternion) -> Self {
        Self {
            rotation,
            ..Self::IDENTITY
        }
    }

    /// Where a point given in this joint's frame sits in its parent's.
    pub fn point(&self, p: Vector3) -> Vector3 {
        self.translation + self.rotation * mul_components(self.scale, p)
    }

    /// Part of the way to "other": "t" of 0 is exactly this transform and 1
    /// is exactly the other. The rotation takes the shorter arc.
    pub fn lerp(&self, other: &Self, t: f32) -> Self {
        if t <= 0.0 {
            return *self;
        }
        if t >= 1.0 {
            return *other;
        }
        Self {
            translation: self.translation.lerp(other.translation, t),
            rotation: nlerp(self.rotation, other.rotation, t),
            scale: self.scale.lerp(other.scale, t),
        }
    }
}

pub(crate) fn mul_components(a: Vector3, b: Vector3) -> Vector3 {
    Vector3::new(a.x * b.x, a.y * b.y, a.z * b.z)
}

/// Normalised linear interpolation along the shorter arc: exactly "a" at 0
/// and exactly "b" at 1, a unit quaternion in between.
///
/// Its path is the same great arc a slerp follows; only the speed along it
/// differs, by a few percent at most for rotations under a right angle
/// apart. In return it is cheap and, unlike slerp, extends to any number of
/// rotations, which is what a blend tree needs.
pub fn nlerp(a: Quaternion, b: Quaternion, t: f32) -> Quaternion {
    if t <= 0.0 {
        return a;
    }
    if t >= 1.0 {
        return b;
    }
    let s = if a.dot(b) < 0.0 { -t } else { t };
    let u = 1.0 - t;
    Quaternion::new(
        a.x * u + b.x * s,
        a.y * u + b.y * s,
        a.z * u + b.z * s,
        a.w * u + b.w * s,
    )
    .normalize()
}

/// Adds "q" times "w" to the running sum "sum", on the sum's side.
pub(crate) fn add_rotation(sum: &mut Quaternion, q: Quaternion, w: f32) {
    let w = if sum.dot(q) < 0.0 { -w } else { w };
    sum.x += q.x * w;
    sum.y += q.y * w;
    sum.z += q.z * w;
    sum.w += q.w * w;
}

/// Starts a weighted sum of poses in "out" with "src" times "w".
pub(crate) fn sum_start(out: &mut [Transform], src: &[Transform], w: f32) {
    for (o, s) in out.iter_mut().zip(src) {
        o.translation = s.translation * w;
        o.rotation = Quaternion::new(
            s.rotation.x * w,
            s.rotation.y * w,
            s.rotation.z * w,
            s.rotation.w * w,
        );
        o.scale = s.scale * w;
    }
}

/// Adds "src" times "w" to a sum begun by [sum_start].
pub(crate) fn sum_add(out: &mut [Transform], src: &[Transform], w: f32) {
    for (o, s) in out.iter_mut().zip(src) {
        o.translation = o.translation + s.translation * w;
        add_rotation(&mut o.rotation, s.rotation, w);
        o.scale = o.scale + s.scale * w;
    }
}

/// Ends a weighted sum whose weights added up to one: the rotations are
/// brought back to unit length.
pub(crate) fn sum_finish(out: &mut [Transform]) {
    for o in out {
        o.rotation = o.rotation.normalize();
    }
}

pub(crate) fn lerp_slices(out: &mut [Transform], a: &[Transform], b: &[Transform], t: f32) {
    for ((o, a), b) in out.iter_mut().zip(a).zip(b) {
        *o = a.lerp(b, t);
    }
}

/// The delta that takes "reference" to "pose": added back onto the reference
/// at full weight by [add_delta], it gives the pose again.
pub(crate) fn delta_between(reference: &Transform, pose: &Transform) -> Transform {
    let ratio = |p: f32, r: f32| {
        if r.abs() > f32::MIN_POSITIVE {
            p / r
        } else {
            1.0
        }
    };
    Transform {
        translation: pose.translation - reference.translation,
        rotation: reference
            .rotation
            .conjugate()
            .multiply(pose.rotation)
            .normalize(),
        scale: Vector3::new(
            ratio(pose.scale.x, reference.scale.x),
            ratio(pose.scale.y, reference.scale.y),
            ratio(pose.scale.z, reference.scale.z),
        ),
    }
}

/// Lays "w" of a delta over a joint: the offset is added, the turn is applied
/// after the joint's own (in its own frame) and the scale is multiplied in.
pub(crate) fn add_delta(base: &Transform, delta: &Transform, w: f32) -> Transform {
    if w <= 0.0 {
        return *base;
    }
    let turn = nlerp(Quaternion::IDENTITY, delta.rotation, w);
    let scale = Vector3::ONE.lerp(delta.scale, w.min(1.0));
    Transform {
        translation: base.translation + delta.translation * w,
        rotation: base.rotation.multiply(turn).normalize(),
        scale: mul_components(base.scale, scale),
    }
}

/// How much of a layer each joint takes, from 0 (none) to 1 (all of it).
#[derive(Debug, Clone, PartialEq)]
pub struct JointMask {
    weights: Vec<f32>,
}

impl JointMask {
    /// One weight per joint. Weights are clamped to 0..=1.
    pub fn new(weights: Vec<f32>) -> Result<Self, AnimError> {
        if weights.iter().any(|w| !w.is_finite()) {
            return Err(AnimError::NonFinite {
                what: "mask weight",
            });
        }
        Ok(Self {
            weights: weights.into_iter().map(|w| w.clamp(0.0, 1.0)).collect(),
        })
    }

    /// A mask over "joints" joints that takes the listed ones fully and the
    /// rest not at all.
    pub fn from_joints(joints: usize, selected: &[usize]) -> Result<Self, AnimError> {
        let mut weights = vec![0.0; joints];
        for &j in selected {
            *weights
                .get_mut(j)
                .ok_or(AnimError::JointOutOfRange { joint: j, joints })? = 1.0;
        }
        Ok(Self { weights })
    }

    pub fn len(&self) -> usize {
        self.weights.len()
    }

    pub fn is_empty(&self) -> bool {
        self.weights.is_empty()
    }

    pub fn weights(&self) -> &[f32] {
        &self.weights
    }

    /// The weight of a joint; zero past the end.
    pub fn weight(&self, joint: usize) -> f32 {
        self.weights.get(joint).copied().unwrap_or(0.0)
    }
}

/// One local transform per joint of a skeleton.
#[derive(Debug, Clone, PartialEq)]
pub struct Pose {
    joints: Vec<Transform>,
}

impl Pose {
    /// Every joint at the identity.
    pub fn new(joints: usize) -> Self {
        Self {
            joints: vec![Transform::IDENTITY; joints],
        }
    }

    pub fn from_joints(joints: Vec<Transform>) -> Self {
        Self { joints }
    }

    pub fn len(&self) -> usize {
        self.joints.len()
    }

    pub fn is_empty(&self) -> bool {
        self.joints.is_empty()
    }

    pub fn joints(&self) -> &[Transform] {
        &self.joints
    }

    pub fn joints_mut(&mut self) -> &mut [Transform] {
        &mut self.joints
    }

    fn same_len(&self, other: usize) -> Result<(), AnimError> {
        if other == self.joints.len() {
            Ok(())
        } else {
            Err(AnimError::JointCount {
                expected: self.joints.len(),
                found: other,
            })
        }
    }

    pub fn copy_from(&mut self, other: &Pose) -> Result<(), AnimError> {
        self.same_len(other.len())?;
        self.joints.copy_from_slice(&other.joints);
        Ok(())
    }

    /// Makes this pose the weighted average of "poses".
    ///
    /// The weights need not add up to one: they are divided by their sum.
    /// Negative and non-finite weights count as zero. When a single pose
    /// carries all the weight it is copied bit for bit.
    pub fn blend(&mut self, poses: &[&Pose], weights: &[f32]) -> Result<(), AnimError> {
        if poses.is_empty() {
            return Err(AnimError::Empty);
        }
        if weights.len() != poses.len() {
            return Err(AnimError::WeightCount {
                expected: poses.len(),
                found: weights.len(),
            });
        }
        for p in poses {
            self.same_len(p.len())?;
        }
        let clean = |w: f32| if w.is_finite() && w > 0.0 { w } else { 0.0 };
        let total: f32 = weights.iter().map(|&w| clean(w)).sum();
        if total <= 0.0 {
            return Err(AnimError::ZeroWeights);
        }
        let mut started = false;
        for (p, &w) in poses.iter().zip(weights) {
            let w = clean(w) / total;
            if w == 0.0 {
                continue;
            }
            if w == 1.0 {
                self.joints.copy_from_slice(&p.joints);
                return Ok(());
            }
            if started {
                sum_add(&mut self.joints, &p.joints, w);
            } else {
                sum_start(&mut self.joints, &p.joints, w);
                started = true;
            }
        }
        sum_finish(&mut self.joints);
        Ok(())
    }

    /// Makes this pose "t" of the way from "a" to "b".
    pub fn lerp(&mut self, a: &Pose, b: &Pose, t: f32) -> Result<(), AnimError> {
        self.same_len(a.len())?;
        self.same_len(b.len())?;
        lerp_slices(&mut self.joints, &a.joints, &b.joints, t);
        Ok(())
    }

    /// Makes this pose the delta that takes "reference" to "pose", for
    /// [add](Self::add) to lay over some other pose later.
    pub fn delta(&mut self, reference: &Pose, pose: &Pose) -> Result<(), AnimError> {
        self.same_len(reference.len())?;
        self.same_len(pose.len())?;
        for ((o, r), p) in self
            .joints
            .iter_mut()
            .zip(&reference.joints)
            .zip(&pose.joints)
        {
            *o = delta_between(r, p);
        }
        Ok(())
    }

    /// Lays "weight" of a delta pose over this one, per joint scaled by the
    /// mask when there is one.
    pub fn add(
        &mut self,
        delta: &Pose,
        weight: f32,
        mask: Option<&JointMask>,
    ) -> Result<(), AnimError> {
        self.same_len(delta.len())?;
        if let Some(m) = mask {
            self.same_len(m.len())?;
        }
        for (j, (o, d)) in self.joints.iter_mut().zip(&delta.joints).enumerate() {
            let w = weight * mask.map_or(1.0, |m| m.weight(j));
            *o = add_delta(o, d, w);
        }
        Ok(())
    }

    /// Moves each joint toward "overlay" by "weight" times its mask weight.
    pub fn overlay(
        &mut self,
        overlay: &Pose,
        weight: f32,
        mask: Option<&JointMask>,
    ) -> Result<(), AnimError> {
        self.same_len(overlay.len())?;
        if let Some(m) = mask {
            self.same_len(m.len())?;
        }
        for (j, (o, p)) in self.joints.iter_mut().zip(&overlay.joints).enumerate() {
            *o = o.lerp(p, weight * mask.map_or(1.0, |m| m.weight(j)));
        }
        Ok(())
    }
}
