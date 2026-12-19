//! Where poses come from: clips sampled at a time.

use crate::error::AnimError;
use crate::pose::{delta_between, Transform};
use std::sync::Arc;
use threers_math::Quaternion;

/// Something that can say where every joint is at a time: a keyframed clip,
/// a compressed one, a procedural motion.
///
/// A clip is a stretch of motion from time zero to its duration. Whether it
/// repeats is not the clip's business but the player's: a state of a state
/// machine loops a clip by asking for times wrapped back into its length
/// ([wrap_time], or [sample_looping](ClipSource::sample_looping)).
pub trait ClipSource: std::fmt::Debug + Send + Sync {
    /// How many joints the clip animates.
    fn joint_count(&self) -> usize;

    /// The clip's length in seconds: finite and above zero.
    fn duration(&self) -> f32;

    /// One joint's local transform at a time. Times before the start and
    /// after the end hold the first and last pose. A joint out of range is
    /// at the identity.
    fn sample_joint(&self, joint: usize, time: f32) -> Transform;

    /// Every joint's local transform at a time, into "out". If "out" is
    /// longer than the clip has joints, the rest is left as it was.
    fn sample(&self, time: f32, out: &mut [Transform]) {
        for (joint, slot) in out.iter_mut().enumerate().take(self.joint_count()) {
            *slot = self.sample_joint(joint, time);
        }
    }

    /// The pose at a time on a clip played round and round.
    fn sample_looping(&self, time: f32, out: &mut [Transform]) {
        self.sample(wrap_time(time, self.duration()), out);
    }

    /// Whether the clip's transforms are deltas to lay over another pose
    /// (see [AdditiveClip]) instead of poses in their own right. Root motion
    /// is not taken from additive clips.
    fn is_additive(&self) -> bool {
        false
    }
}

/// A time wrapped into "0..duration", for a clip that repeats. Times that are
/// not finite, and durations that are not positive, give zero.
pub fn wrap_time(time: f32, duration: f32) -> f32 {
    if !time.is_finite() || !duration.is_finite() || duration <= 0.0 {
        return 0.0;
    }
    let t = time.rem_euclid(duration);
    // rem_euclid can round up to the divisor itself for a tiny negative time.
    if t >= duration {
        0.0
    } else {
        t
    }
}

/// One key of a track: the joint's transform at a time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Key {
    pub time: f32,
    pub transform: Transform,
}

impl Key {
    pub const fn new(time: f32, transform: Transform) -> Self {
        Self { time, transform }
    }
}

/// A clip of keyframes, one track per joint, interpolated linearly between
/// keys (rotations by slerp on the shorter arc).
///
/// The plain reference implementation of [ClipSource]: no compression, a
/// binary search per joint per sample.
#[derive(Debug, Clone, PartialEq)]
pub struct KeyframeClip {
    duration: f32,
    tracks: Vec<Vec<Key>>,
}

impl KeyframeClip {
    /// A clip of "joints" joints and "duration" seconds with no keys yet. A
    /// joint without keys stays at the identity.
    pub fn new(joints: usize, duration: f32) -> Result<Self, AnimError> {
        if !duration.is_finite() || duration <= 0.0 {
            return Err(AnimError::BadDuration);
        }
        Ok(Self {
            duration,
            tracks: vec![Vec::new(); joints],
        })
    }

    /// Gives a joint its keys. Their times must strictly increase and lie
    /// within the clip. Rotations are normalised on the way in.
    pub fn set_track(&mut self, joint: usize, mut keys: Vec<Key>) -> Result<(), AnimError> {
        let joints = self.tracks.len();
        let track = self
            .tracks
            .get_mut(joint)
            .ok_or(AnimError::JointOutOfRange { joint, joints })?;
        for (index, key) in keys.iter_mut().enumerate() {
            let t = &mut key.transform;
            let q = t.rotation;
            let v = [t.translation, t.scale];
            if !key.time.is_finite()
                || v.iter()
                    .any(|v| !(v.x.is_finite() && v.y.is_finite() && v.z.is_finite()))
                || !(q.x.is_finite() && q.y.is_finite() && q.z.is_finite() && q.w.is_finite())
            {
                return Err(AnimError::NonFinite { what: "keyframe" });
            }
            if key.time < 0.0 || key.time > self.duration {
                return Err(AnimError::KeyOrder { index });
            }
            if q.dot(q) < 1e-12 {
                return Err(AnimError::ZeroRotation);
            }
            t.rotation = q.normalize();
        }
        if let Some(index) = keys.windows(2).position(|w| w[1].time <= w[0].time) {
            return Err(AnimError::KeyOrder { index: index + 1 });
        }
        *track = keys;
        Ok(())
    }

    /// [set_track](Self::set_track), for building a clip in one expression.
    pub fn with_track(mut self, joint: usize, keys: Vec<Key>) -> Result<Self, AnimError> {
        self.set_track(joint, keys)?;
        Ok(self)
    }
}

impl ClipSource for KeyframeClip {
    fn joint_count(&self) -> usize {
        self.tracks.len()
    }

    fn duration(&self) -> f32 {
        self.duration
    }

    fn sample_joint(&self, joint: usize, time: f32) -> Transform {
        let Some(keys) = self.tracks.get(joint) else {
            return Transform::IDENTITY;
        };
        let (Some(first), Some(last)) = (keys.first(), keys.last()) else {
            return Transform::IDENTITY;
        };
        // NaN compares false both ways and falls through to the first key.
        if time >= last.time {
            return last.transform;
        }
        if time <= first.time || time.is_nan() {
            return first.transform;
        }
        // The first key after "time": at least 1, since time is past the first.
        let next = keys.partition_point(|k| k.time <= time);
        let (a, b) = (&keys[next - 1], &keys[next]);
        let u = (time - a.time) / (b.time - a.time);
        Transform {
            translation: a.transform.translation.lerp(b.transform.translation, u),
            rotation: a.transform.rotation.slerp(b.transform.rotation, u),
            scale: a.transform.scale.lerp(b.transform.scale, u),
        }
    }
}

/// A clip read as deltas from a reference pose: what an additive blend lays
/// over another animation. A lean, a breath or a recoil is authored as a
/// whole pose; subtracting the pose it was authored over leaves just the
/// lean, which can then ride on anything.
#[derive(Debug, Clone)]
pub struct AdditiveClip {
    clip: Arc<dyn ClipSource>,
    reference: Vec<Transform>,
}

impl AdditiveClip {
    /// "clip", as deltas from "reference" (one transform per joint).
    pub fn new(clip: Arc<dyn ClipSource>, reference: Vec<Transform>) -> Result<Self, AnimError> {
        if reference.len() != clip.joint_count() {
            return Err(AnimError::JointCount {
                expected: clip.joint_count(),
                found: reference.len(),
            });
        }
        Ok(Self { clip, reference })
    }

    /// "clip", as deltas from its own pose at "time": the usual choice, with
    /// time zero.
    pub fn from_frame(clip: Arc<dyn ClipSource>, time: f32) -> Self {
        let mut reference = vec![Transform::IDENTITY; clip.joint_count()];
        clip.sample(time, &mut reference);
        Self { clip, reference }
    }
}

impl ClipSource for AdditiveClip {
    fn joint_count(&self) -> usize {
        self.clip.joint_count()
    }

    fn duration(&self) -> f32 {
        self.clip.duration()
    }

    fn sample_joint(&self, joint: usize, time: f32) -> Transform {
        match self.reference.get(joint) {
            Some(reference) => delta_between(reference, &self.clip.sample_joint(joint, time)),
            None => Transform {
                rotation: Quaternion::IDENTITY,
                ..Transform::IDENTITY
            },
        }
    }

    fn is_additive(&self) -> bool {
        true
    }
}
