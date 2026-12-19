//! Root motion: taking the travel out of a clip and handing it to whoever
//! moves the character.
//!
//! A walk cycle authored with the hips moving forward cannot loop in place:
//! at the wrap the character would jump back to where the clip began. So the
//! travel of one joint, the root, is split off. What is left in the pose
//! keeps the character over its own origin, and the travel comes out as a
//! step per update for the game to apply to the character's transform (or
//! to hand to a physics controller, which may refuse part of it).
//!
//! The split is exact. Write R(t) for the root joint's transform at clip
//! time t and M(t) for the part of it being extracted (say, its ground-plane
//! position and its heading). The pose keeps the residual L(t), defined by
//! R = M then L, and the step from t0 to t1 is the D with M(t0) then D =
//! M(t1). Steps therefore chain: applying the steps of any split of an
//! interval, one after another, gives the step of the whole interval, and a
//! character moved by the steps and posed with the residual has its root
//! exactly where the clip put it, up to the fixed offset M(0). Across a loop
//! the end of the clip is taken to continue into its start, so every lap
//! adds the same step, M(0) to M(end).

use crate::clip::ClipSource;
use crate::pose::{add_rotation, Transform};
use threers_math::{Quaternion, Vector3};

/// How much of the root joint's rotation is extracted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RootRotation {
    /// None: the root keeps all of its rotation.
    #[default]
    None,
    /// The heading only: the twist about the vertical (Y) axis. Leaning and
    /// rolling stay in the pose.
    Yaw,
    /// All of it.
    Full,
}

/// Which joint carries the character's travel, and which parts of its motion
/// are travel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RootMotion {
    pub joint: usize,
    /// Per axis (x, y, z): whether translation along it is extracted. The
    /// usual choice leaves y, the bob of the hips, in the pose.
    pub translation: [bool; 3],
    pub rotation: RootRotation,
}

impl RootMotion {
    /// Ground-plane translation (x and z) of a joint, and no rotation.
    pub const fn planar(joint: usize) -> Self {
        Self {
            joint,
            translation: [true, false, true],
            rotation: RootRotation::None,
        }
    }

    /// The extracted part M of a root transform.
    pub fn motion_part(&self, root: &Transform) -> RootDelta {
        let pick = |on: bool, v: f32| if on { v } else { 0.0 };
        let p = root.translation;
        let q = root.rotation;
        RootDelta {
            translation: Vector3::new(
                pick(self.translation[0], p.x),
                pick(self.translation[1], p.y),
                pick(self.translation[2], p.z),
            ),
            rotation: match self.rotation {
                RootRotation::None => Quaternion::IDENTITY,
                // The twist of q about Y is q with its x and z dropped,
                // renormalised. A half turn about a level axis has no heading
                // (y and w both zero) and normalises to the identity.
                RootRotation::Yaw => Quaternion::new(0.0, q.y, 0.0, q.w).normalize(),
                RootRotation::Full => q,
            },
        }
    }

    /// The part L of a root transform that stays in the pose: the transform
    /// with [motion_part](Self::motion_part) undone in front of it.
    pub fn residual(&self, root: &Transform) -> Transform {
        let m = self.motion_part(root);
        let back = m.rotation.conjugate();
        Transform {
            translation: back * (root.translation - m.translation),
            rotation: back.multiply(root.rotation).normalize(),
            scale: root.scale,
        }
    }

    /// The step a clip's root takes between two times given in laps of the
    /// clip ("cycles": 2.25 is a quarter of the way through the third lap),
    /// with "from" no later than "to".
    ///
    /// A looping clip adds its whole travel for every wrap in between, however
    /// many there are, at a cost that grows with the logarithm of their
    /// number. A clip that does not loop holds its last pose past one lap and
    /// so stops travelling there.
    pub fn delta<C: ClipSource + ?Sized>(
        &self,
        clip: &C,
        from: f64,
        to: f64,
        looping: bool,
    ) -> RootDelta {
        if clip.is_additive() || to <= from || to.is_nan() || from.is_nan() {
            return RootDelta::IDENTITY;
        }
        let duration = clip.duration();
        let at = |phase: f64| {
            let time = (phase * duration as f64) as f32;
            self.motion_part(&clip.sample_joint(self.joint, time))
        };
        if !looping {
            let (a, b) = (from.clamp(0.0, 1.0), to.clamp(0.0, 1.0));
            return at(a).inverse().then(&at(b));
        }
        let (from, to) = (from.max(0.0), to.max(0.0));
        let (lap0, lap1) = (from.floor(), to.floor());
        let (start, end) = (at(0.0), at(1.0));
        let first = at(from - lap0).inverse();
        if lap0 == lap1 {
            return first.then(&at(to - lap1));
        }
        let lap = start.inverse().then(&end);
        // Whole laps strictly between the two partial ones.
        let whole = (lap1 - lap0 - 1.0) as u64;
        first
            .then(&end)
            .then(&lap.pow(whole))
            .then(&start.inverse())
            .then(&at(to - lap1))
    }

    /// [delta](Self::delta) with the two times in seconds.
    pub fn delta_seconds<C: ClipSource + ?Sized>(
        &self,
        clip: &C,
        from: f32,
        to: f32,
        looping: bool,
    ) -> RootDelta {
        let d = clip.duration() as f64;
        self.delta(clip, from as f64 / d, to as f64 / d, looping)
    }
}

/// A rigid step: turn by "rotation", having moved by "translation" (given in
/// the frame before the turn). What a character's transform is advanced by.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RootDelta {
    pub translation: Vector3,
    pub rotation: Quaternion,
}

impl Default for RootDelta {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl RootDelta {
    /// No step.
    pub const IDENTITY: Self = Self {
        translation: Vector3::ZERO,
        rotation: Quaternion::IDENTITY,
    };

    /// This step followed by "next", which is given in the frame this step
    /// ends in.
    pub fn then(&self, next: &Self) -> Self {
        Self {
            translation: self.translation + self.rotation * next.translation,
            rotation: self.rotation.multiply(next.rotation).normalize(),
        }
    }

    /// The step that undoes this one.
    pub fn inverse(&self) -> Self {
        let back = self.rotation.conjugate();
        Self {
            translation: -(back * self.translation),
            rotation: back,
        }
    }

    /// This step taken "n" times over, by repeated squaring.
    pub fn pow(&self, mut n: u64) -> Self {
        let mut result = Self::IDENTITY;
        let mut square = *self;
        while n > 0 {
            if n & 1 == 1 {
                result = result.then(&square);
            }
            square = square.then(&square);
            n >>= 1;
        }
        result
    }

    /// Part of the way from this step to "other": exactly this at 0 and
    /// exactly the other at 1.
    pub fn lerp(&self, other: &Self, t: f32) -> Self {
        if t <= 0.0 {
            return *self;
        }
        if t >= 1.0 {
            return *other;
        }
        Self {
            translation: self.translation.lerp(other.translation, t),
            rotation: crate::pose::nlerp(self.rotation, other.rotation, t),
        }
    }

    /// Where a point of the frame after the step is in the frame before it.
    pub fn point(&self, p: Vector3) -> Vector3 {
        self.translation + self.rotation * p
    }

    pub(crate) fn scaled(&self, w: f32) -> Self {
        let q = self.rotation;
        Self {
            translation: self.translation * w,
            rotation: Quaternion::new(q.x * w, q.y * w, q.z * w, q.w * w),
        }
    }

    /// Adds "w" of another step into a weighted sum begun with [scaled].
    pub(crate) fn accumulate(&mut self, other: &Self, w: f32) {
        self.translation = self.translation + other.translation * w;
        add_rotation(&mut self.rotation, other.rotation, w);
    }

    pub(crate) fn finished(&self) -> Self {
        Self {
            translation: self.translation,
            rotation: self.rotation.normalize(),
        }
    }
}
