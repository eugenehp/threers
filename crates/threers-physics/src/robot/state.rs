//! Putting a robot in a state by its joint coordinates — MuJoCo's `qpos`
//! and `qvel` — and its keyframes.

use super::SpawnedRobot;
use crate::body::BodyId;
use crate::math::Isometry;
use crate::world::World;
use std::collections::HashMap;
use threers::loaders::robot::{Pose, RobotJoint, RobotJointKind, RobotModel};
use threers::math::{Quaternion, Vector3};

/// The model's tree, as built: what placing it by coordinates needs.
#[derive(Debug, Clone, Default)]
pub(super) struct Tree {
    pub(super) base: Pose,
    pub(super) bodies: Vec<Node>,
    /// The light bodies a chain of joints runs through, by model body.
    pub(super) chains: HashMap<usize, Vec<BodyId>>,
    /// Mocap bodies, in model order.
    mocap: Vec<usize>,
    /// The model's actuators by name, in its order (a keyframe's `ctrl`),
    /// and whether each has an activation (a slot in its `act`).
    actuators: Vec<(String, bool)>,
}

#[derive(Debug, Clone)]
pub(super) struct Node {
    pub(super) parent: Option<usize>,
    pub(super) pose: Pose,
    pub(super) joints: Vec<RobotJoint>,
    /// The rigid body this model body is, when it is its own (not welded
    /// into a parent's).
    body: Option<BodyId>,
}

impl Tree {
    pub(super) fn fill(
        &mut self,
        model: &RobotModel,
        base: Pose,
        carrier: &[usize],
        body_of: &[Option<BodyId>],
    ) {
        self.base = base;
        self.bodies = model
            .bodies
            .iter()
            .enumerate()
            .map(|(i, b)| Node {
                parent: b.parent,
                pose: b.pose,
                joints: b.joints.clone(),
                body: (carrier[i] == i).then_some(body_of[i]).flatten(),
            })
            .collect();
        self.mocap = (0..model.bodies.len())
            .filter(|&i| model.bodies[i].mocap)
            .collect();
        self.actuators = model
            .actuators
            .iter()
            .map(|a| {
                let dynamic = matches!(&a.kind, threers::loaders::robot::ActuatorKind::General(g)
                    if g.dynamics != threers::loaders::robot::ActuatorDynamics::None);
                (a.name.clone(), dynamic)
            })
            .collect();
    }
}

impl Tree {
    /// The model's own `qpos` — each joint at its reference, each free body
    /// where the model puts it — and where each hinge's or slide's
    /// coordinate is in it.
    pub(super) fn reference_qpos(&self) -> (Vec<f32>, HashMap<String, usize>) {
        let (mut qpos, mut at) = (Vec::new(), HashMap::new());
        let mut poses: Vec<Pose> = Vec::with_capacity(self.bodies.len());
        for node in &self.bodies {
            let pose = match node.parent {
                Some(p) => poses[p].compose(&node.pose),
                None => node.pose,
            };
            poses.push(pose);
            for j in &node.joints {
                match j.kind {
                    RobotJointKind::Free => {
                        let (p, q) = (pose.position, pose.rotation);
                        qpos.extend([p.x, p.y, p.z, q.w, q.x, q.y, q.z]);
                    }
                    RobotJointKind::Ball => qpos.extend([1.0, 0.0, 0.0, 0.0]),
                    RobotJointKind::Hinge | RobotJointKind::Slide => {
                        at.insert(j.name.clone(), qpos.len());
                        qpos.push(j.reference);
                    }
                    RobotJointKind::Planar => {}
                }
            }
        }
        (qpos, at)
    }
}

/// A frame's pose and velocity in the model's frame: the velocity as the
/// angular velocity and the velocity of the point at the origin, so a
/// point `x` moves at `v0 + ω × x`.
#[derive(Debug, Clone, Copy)]
struct Moving {
    pose: Pose,
    spin: Vector3,
    v0: Vector3,
}

impl SpawnedRobot {
    /// Put the robot in a keyframe by name: its joint coordinates and
    /// velocities, mocap poses, controls and time. `false` if there is no
    /// such keyframe.
    pub fn reset_to_keyframe(&mut self, world: &mut World, name: &str) -> bool {
        let Some(key) = self.keyframes.iter().find(|k| k.name == name).cloned() else {
            return false;
        };
        self.set_state(world, &key.qpos, &key.qvel);
        for (k, &m) in self.state.mocap.clone().iter().enumerate() {
            let Some(id) = self.state.bodies[m].body else {
                continue;
            };
            let at = |v: &[f32], n: usize| v.get(k * n..k * n + n).map(|s| s.to_vec());
            let mut pose = self.model_pose_of(world, id);
            if let Some(p) = at(&key.mpos, 3) {
                pose.position = Vector3::new(p[0], p[1], p[2]);
            }
            if let Some(q) = at(&key.mquat, 4) {
                pose.rotation = Quaternion {
                    w: q[0],
                    x: q[1],
                    y: q[2],
                    z: q[3],
                }
                .normalize();
            }
            let world_pose = self.state.base.compose(&pose);
            if let Some(b) = world.body_mut(id) {
                b.set_position(Isometry::new(world_pose.position, world_pose.rotation));
            }
        }
        for (k, ctrl) in key.ctrl.iter().enumerate() {
            if let Some((name, _)) = self.state.actuators.get(k).cloned() {
                self.set_control(world, &name, *ctrl);
            }
        }
        // Activations, one per actuator with dynamics, in model order.
        let dynamic: Vec<String> = self
            .state
            .actuators
            .iter()
            .filter(|a| a.1)
            .map(|a| a.0.clone())
            .collect();
        for (name, act) in dynamic.iter().zip(&key.act) {
            if let Some(k) = self.actuators.iter().position(|a| &a.spec.name == name) {
                self.act[k] = *act;
            }
        }
        world.set_time(f64::from(key.time));
        self.forget_motion();
        true
    }

    /// Place every body by joint coordinates and velocities in MuJoCo's
    /// layout (see [`RobotKeyframe`](threers::loaders::robot::RobotKeyframe));
    /// what is missing is the model's own pose, and rest.
    pub fn set_state(&mut self, world: &mut World, qpos: &[f32], qvel: &[f32]) {
        let (mut p, mut v) = (0usize, 0usize);
        let mut frames: Vec<Moving> = Vec::with_capacity(self.state.bodies.len());
        let nodes = self.state.bodies.clone();
        for (i, node) in nodes.iter().enumerate() {
            let parent = node.parent.map(|k| frames[k]).unwrap_or(Moving {
                pose: Pose::IDENTITY,
                spin: Vector3::ZERO,
                v0: Vector3::ZERO,
            });
            let mut f = Moving {
                pose: parent.pose.compose(&node.pose),
                ..parent
            };
            for (k, j) in node.joints.iter().enumerate() {
                let take = |list: &[f32], at: &mut usize, n: usize| -> Option<Vec<f32>> {
                    let out = list.get(*at..*at + n).map(|s| s.to_vec());
                    *at += n;
                    out
                };
                let point = f.pose.transform_point(j.position);
                let axis = f.pose.transform_vector(j.axis);
                match j.kind {
                    RobotJointKind::Free => {
                        if let Some(q) = take(qpos, &mut p, 7) {
                            f.pose = Pose::new(
                                Vector3::new(q[0], q[1], q[2]),
                                Quaternion {
                                    w: q[3],
                                    x: q[4],
                                    y: q[5],
                                    z: q[6],
                                }
                                .normalize(),
                            );
                        }
                        let (lin, ang) = match take(qvel, &mut v, 6) {
                            Some(d) => (
                                Vector3::new(d[0], d[1], d[2]),
                                Vector3::new(d[3], d[4], d[5]),
                            ),
                            None => (Vector3::ZERO, Vector3::ZERO),
                        };
                        // Angular in the body's frame; linear of its origin, in the world.
                        f.spin = f.pose.transform_vector(ang);
                        f.v0 = lin - f.spin.cross(f.pose.position);
                    }
                    RobotJointKind::Ball => {
                        if let Some(q) = take(qpos, &mut p, 4) {
                            let turn = Quaternion {
                                w: q[0],
                                x: q[1],
                                y: q[2],
                                z: q[3],
                            }
                            .normalize();
                            f.pose = about(f.pose, j.position, turn);
                        }
                        if let Some(d) = take(qvel, &mut v, 3) {
                            let w = f.pose.transform_vector(Vector3::new(d[0], d[1], d[2]));
                            f.spin = f.spin + w;
                            f.v0 = f.v0 + point.cross(w);
                        }
                    }
                    RobotJointKind::Hinge | RobotJointKind::Slide => {
                        let q = take(qpos, &mut p, 1).map_or(j.reference, |q| q[0]) - j.reference;
                        let qd = take(qvel, &mut v, 1).map_or(0.0, |d| d[0]);
                        if j.kind == RobotJointKind::Hinge {
                            f.pose =
                                about(f.pose, j.position, Quaternion::from_axis_angle(j.axis, q));
                            f.spin = f.spin + axis * qd;
                            f.v0 = f.v0 + point.cross(axis * qd);
                        } else {
                            f.pose.position = f.pose.position + axis * q;
                            f.v0 = f.v0 + axis * qd;
                        }
                    }
                    RobotJointKind::Planar => {}
                }
                // A chain's light body sits where the joints so far put it.
                if let Some(link) = self.state.chains.get(&i).and_then(|c| c.get(k)) {
                    self.place(world, *link, &f);
                }
            }
            if let Some(id) = node.body {
                self.place(world, id, &f);
            }
            frames.push(f);
        }
        self.forget_motion();
    }

    /// Put a rigid body at a model-frame pose and velocity.
    fn place(&self, world: &mut World, id: BodyId, f: &Moving) {
        let base = self.state.base;
        let pose = base.compose(&f.pose);
        let Some(b) = world.body_mut(id) else { return };
        if b.is_fixed() {
            return;
        }
        b.set_position(Isometry::new(pose.position, pose.rotation));
        let com = base.inverse().transform_point(b.world_center_of_mass());
        b.set_linear_velocity(base.transform_vector(f.v0 + f.spin.cross(com)));
        b.set_angular_velocity(base.transform_vector(f.spin));
    }

    /// A rigid body's pose in the model's frame.
    fn model_pose_of(&self, world: &World, id: BodyId) -> Pose {
        let b = world.body(id).unwrap();
        self.state
            .base
            .inverse()
            .compose(&Pose::new(b.translation(), b.rotation()))
    }
}

/// `pose` turned by `turn` about the point `at` (in its own frame).
fn about(pose: Pose, at: Vector3, turn: Quaternion) -> Pose {
    let pivot = Pose::new(at, Quaternion::identity());
    pose.compose(&pivot)
        .compose(&Pose::new(Vector3::ZERO, turn))
        .compose(&pivot.inverse())
}
