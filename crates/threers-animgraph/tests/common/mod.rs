//! Helpers shared by the tests.
#![allow(dead_code)]

use std::f32::consts::PI;
use std::sync::Arc;
use threers_animgraph::*;
use threers_math::{Quaternion, Rng, Vector3};

/// A clip given by a function of (joint, phase), phase running 0 to 1.
#[derive(Clone)]
pub struct FnClip {
    pub joints: usize,
    pub duration: f32,
    pub f: Arc<dyn Fn(usize, f32) -> Transform + Send + Sync>,
}

impl std::fmt::Debug for FnClip {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "FnClip({} joints, {} s)", self.joints, self.duration)
    }
}

impl ClipSource for FnClip {
    fn joint_count(&self) -> usize {
        self.joints
    }
    fn duration(&self) -> f32 {
        self.duration
    }
    fn sample_joint(&self, joint: usize, time: f32) -> Transform {
        (self.f)(joint, (time / self.duration).clamp(0.0, 1.0))
    }
}

pub fn fn_clip(
    joints: usize,
    duration: f32,
    f: impl Fn(usize, f32) -> Transform + Send + Sync + 'static,
) -> Arc<dyn ClipSource> {
    Arc::new(FnClip {
        joints,
        duration,
        f: Arc::new(f),
    })
}

/// A clip that holds one pose.
pub fn still(pose: Vec<Transform>, duration: f32) -> Arc<dyn ClipSource> {
    fn_clip(pose.len(), duration, move |j, _| pose[j])
}

pub fn at_x(x: f32) -> Transform {
    Transform::from_translation(Vector3::new(x, 0.0, 0.0))
}

/// A one-joint clip holding the joint at x.
pub fn still_x(x: f32, duration: f32) -> Arc<dyn ClipSource> {
    still(vec![at_x(x)], duration)
}

pub fn random_rotation(rng: &mut Rng) -> Quaternion {
    Quaternion::from_axis_angle(rng.on_sphere(), rng.range(-PI, PI)).normalize()
}

pub fn random_transform(rng: &mut Rng) -> Transform {
    Transform {
        translation: Vector3::new(
            rng.range(-2.0, 2.0),
            rng.range(-2.0, 2.0),
            rng.range(-2.0, 2.0),
        ),
        rotation: random_rotation(rng),
        scale: Vector3::new(
            rng.range(0.5, 2.0),
            rng.range(0.5, 2.0),
            rng.range(0.5, 2.0),
        ),
    }
}

pub fn random_pose(rng: &mut Rng, joints: usize) -> Vec<Transform> {
    (0..joints).map(|_| random_transform(rng)).collect()
}

pub fn close(a: Vector3, b: Vector3, eps: f32) -> bool {
    a.distance_to(b) <= eps
}

/// Whether two unit quaternions are the same rotation, to within eps (as
/// 1 - |dot|, which is about an eighth of the squared angle between them).
pub fn same_rotation(a: Quaternion, b: Quaternion, eps: f32) -> bool {
    1.0 - a.dot(b).abs() <= eps
}

pub fn same_transform(a: &Transform, b: &Transform, eps: f32) -> bool {
    close(a.translation, b.translation, eps)
        && close(a.scale, b.scale, eps)
        && same_rotation(a.rotation, b.rotation, eps)
}

pub fn unit_length(q: Quaternion) -> bool {
    (q.dot(q).sqrt() - 1.0).abs() < 1e-6
}

/// The angle of the rotation between two unit quaternions, in 0..=pi.
pub fn angle_between(a: Quaternion, b: Quaternion) -> f32 {
    2.0 * a.dot(b).abs().min(1.0).acos()
}

/// A one-layer animator over a single state playing a tree.
pub fn single_state(skeleton: Arc<Skeleton>, params: Params, tree: BlendTree) -> Animator {
    let mut machine = StateMachine::new();
    machine.add_state(State::new("only", tree));
    let mut animator = Animator::new(skeleton, params);
    animator
        .add_layer(Layer::new(machine))
        .expect("a valid layer");
    animator
}
