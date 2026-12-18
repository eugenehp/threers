//! Robots from URDF and MJCF: a [`RobotModel`] (read by
//! `threers::loaders::robot`) built into this world's bodies, colliders and
//! joints, and drawn by scene nodes that follow them.
//!
//! ```no_run
//! use threers::loaders::robot::load_robot;
//! use threers::Scene;
//! use threers_physics::prelude::*;
//! use threers_physics::robot::{spawn_robot, RobotOptions};
//!
//! let model = load_robot("humanoid.xml", &[]).unwrap();
//! let mut world = World::new();
//! let mut scene = Scene::new();
//! let root = scene.root;
//! let mut robot = spawn_robot(&model, &mut world, Some((&mut scene.arena, root)), &RobotOptions::default());
//! robot.set_control(&mut world, "knee_right", 0.5); // MuJoCo's ctrl
//! // Applies muscles, site actuators and adhesion; steps; reads sensors.
//! robot.step(&mut world, 1.0 / 60.0);
//! world.sync_to_scene(&mut scene.arena);
//! // Lights that track or aim; a model camera; the headlight and sky with it.
//! robot.sync_scene(&world, &mut scene.arena);
//! if let Some(camera) = robot.perspective_camera(&world, "side") {
//!     robot.follow_viewer(&mut scene.arena, &camera);
//! }
//! ```
//!
//! # How the model becomes bodies
//!
//! - A body welded to its parent (no joints) is part of its parent: its
//!   colliders, visuals and mass go onto the parent's rigid body, as MuJoCo
//!   and URDF compilers merge fixed links. A body welded to the world is
//!   fixed.
//! - One joint becomes one joint: hinge → [`Joint::revolute`], slide →
//!   [`Joint::prismatic`], ball → [`Joint::spherical`], free → none (the body
//!   moves on its own), planar → a [`Joint::generic_framed`].
//! - Several joints on one body (MJCF), sharing a point and with mutually
//!   perpendicular axes, become one [`Joint::generic_framed`] with those
//!   axes free or limited. Any other set is chained, in order, through light
//!   bodies with no colliders — `parent → j1 → · → j2 → … → body`.
//! - A body never collides with its parent ([`World::exclude_collision`]),
//!   as in MuJoCo, nor with the pairs MJCF `<contact><exclude>` names.
//! - Joint limits, springs and dampers carry over, measured from the
//!   model's pose; dry joint friction is a coupling of the one joint with
//!   the friction as its force ceiling.
//! - Mass is the `inertial` the file gives (merged bodies' combined about
//!   their common centre), its inertia tensor whole, in whatever frame the
//!   file turned it; without one, it comes from the collision geoms'
//!   volumes at their density (MJCF's default 1000).
//! - Collision meshes are their convex hulls, as MuJoCo collides them.
//! - MJCF actuators on hinges and slides drive them through the joint's
//!   motor and spring ([`SpawnedRobot::set_control`]): a `motor` as a
//!   constant torque, a `position` servo as the joint's spring pulled to the
//!   control, a `velocity` servo as a motor at it.

mod actuation;
mod delay;
mod dynamics;
mod flex;
pub use dynamics::{Jacobians, TransitionDerivatives};
#[cfg(test)]
mod option_tests;
pub(crate) mod passive;
pub(crate) mod scene;
mod sensors;
mod state;

pub use sensors::Sensor;

use crate::body::{BodyId, RigidBody};
use crate::collider::Collider;
use crate::joint::{Dof, DofMotion, Joint, JointId, JointKind, JointLimits, JointSpring, Motor};
use crate::math::{Isometry, Mat3};
use crate::shape::Shape;
use crate::tendon::{TendonId, TendonKind};
use crate::world::World;
use std::collections::HashMap;
use std::sync::Arc;
use threers::core::{BufferGeometry, Mesh, Object3D, ObjectArena, ObjectId};
use threers::loaders::robot::{
    ActuatorKind, ActuatorTarget, EqualityKind, GeomShape, Inertial, Pose, RobotActuator,
    RobotGeom, RobotJoint, RobotJointKind, RobotModel,
};
use threers::math::{Quaternion, Vector3};

/// How to place and build a robot.
#[derive(Debug, Clone)]
pub struct RobotOptions {
    /// Where the model's frame goes in the world. The default turns both
    /// formats' Z-up into this engine's Y-up (a quarter turn about X), at
    /// the origin.
    pub base: Isometry,
    /// Make a model's root bodies that have no joint free rather than fixed:
    /// a URDF robot that should fall and walk rather than stand bolted down.
    pub floating_base: bool,
    /// Build scene nodes for the visual geoms (when an arena is given).
    pub visuals: bool,
    /// Set the world's gravity to the model's (MJCF `<option gravity>`),
    /// turned into the world's frame. Off, the world's is left alone and the
    /// model's reported in [`SpawnedRobot::gravity`] — a world can hold
    /// several robots, and whose gravity wins is the caller's to say.
    pub use_model_gravity: bool,
    /// Take the model's `<option>`s for the world: its `timestep`, and no
    /// gravity when its `gravity` flag is off. Off, they are reported in
    /// [`SpawnedRobot::options`] and the world's own are kept.
    pub use_model_options: bool,
    /// Collide with MuJoCo's contact model — each geom's `condim`
    /// (torsional and rolling friction), soft contacts by `solref` and
    /// `solimp`, `priority` and `solmix`: see [`crate::contact_model`]. Off,
    /// the robot's contacts are this engine's own rigid ones.
    pub mujoco_contacts: bool,
}

impl Default for RobotOptions {
    fn default() -> Self {
        Self {
            base: Isometry::from_rotation(z_up_to_y_up()),
            floating_base: false,
            visuals: true,
            use_model_gravity: false,
            use_model_options: false,
            mujoco_contacts: true,
        }
    }
}

/// The quarter turn about X that takes +Z to +Y.
pub fn z_up_to_y_up() -> Quaternion {
    Quaternion::from_axis_angle(Vector3::new(1.0, 0.0, 0.0), -std::f32::consts::FRAC_PI_2)
}

/// A robot in a world.
#[derive(Debug, Clone, Default)]
pub struct SpawnedRobot {
    /// Each model body's rigid body, by name. Bodies merged into a parent
    /// map to the parent's.
    pub bodies: HashMap<String, BodyId>,
    /// Each model joint, by name. The joints of a body that became one
    /// generic joint all map to it.
    pub joints: HashMap<String, JointId>,
    /// Each rigid body's scene node, by the name of the model body that
    /// carries it.
    pub nodes: HashMap<String, ObjectId>,
    /// The model's gravity (MJCF `<option gravity>`) in this world's frame,
    /// for the caller to apply — spawning does not change the world's.
    pub gravity: Option<Vector3>,
    /// What the model or this build could not carry over.
    pub warnings: Vec<String>,
    /// The model's actuators that drive a joint here, with their controls;
    /// set them with [`SpawnedRobot::set_control`].
    pub actuators: Vec<Actuator>,
    /// The model's sensors this build can read; [`SpawnedRobot::update_sensors`]
    /// fills [`Self::sensordata`].
    pub sensors: Vec<Sensor>,
    /// Every sensor's reading, laid out as MuJoCo's `data.sensordata`: each
    /// sensor's numbers from its [`Sensor::offset`].
    pub sensordata: Vec<f32>,
    /// Where each model joint's coordinate lives, by name.
    drives: HashMap<String, Drive>,
    /// Where each named body, geom and site is.
    frames: sensors::Frames,
    /// Rigid bodies' velocities at the last sensor update, for the force
    /// and torque sensors' accelerations.
    motion: HashMap<BodyId, sensors::Motion>,
    /// Each model tendon's limit and spring, as this world's tendons (which
    /// push as well as pull, as MuJoCo's do). A tendon with neither has none.
    pub tendons: HashMap<String, Vec<TendonId>>,
    /// The tendon each tendon actuator pulls (or pushes) through, by name.
    actuator_tendons: HashMap<String, TendonId>,
    /// Each equality constraint, by name: a joint (connect, weld) or a
    /// coupling (joint, tendon).
    equalities: HashMap<String, Equality>,
    /// The model's keyframes; [`SpawnedRobot::reset_to_keyframe`] puts the
    /// robot in one.
    pub keyframes: Vec<threers::loaders::robot::RobotKeyframe>,
    /// The body tree, to place bodies by joint coordinates.
    state: state::Tree,
    /// Each actuator's activation (MuJoCo's `act`), for those with dynamics.
    act: Vec<f32>,
    /// Each stepped actuator's force at its last step.
    forces: Vec<f32>,
    /// What each stepped actuator needs: see [`actuation`].
    stepped: Vec<Option<actuation::Stepped>>,
    /// Real time not yet consumed by a fixed step, for [`SpawnedRobot::step`].
    accumulator: f32,
    /// Each actuator's control as last set, before any delay.
    commands: Vec<f32>,
    /// Delayed actuators' and sensors' histories.
    ctrl_history: Vec<Option<delay::History>>,
    sensor_history: Vec<Option<delay::History>>,
    /// The model's deformables.
    flexes: Vec<flex::FlexRuntime>,
    /// Bodies with passive forces: the medium's, gravity compensation.
    passive: Vec<passive::PassiveBody>,
    /// The medium's wind, in the world's frame.
    wind: Vector3,
    /// The model's `<option>`s (see [`RobotOptions::use_model_options`]).
    pub options: threers::loaders::robot::ModelOptions,
    /// The model's lights' scene nodes, by name.
    pub light_nodes: HashMap<String, ObjectId>,
    /// The sky's scene node (MJCF `type="skybox"`): six faces around the
    /// origin; [`SpawnedRobot::follow_viewer`] keeps it on the viewer.
    pub skybox: Option<ObjectId>,
    /// The headlight's scene node: a directional light that
    /// [`SpawnedRobot::follow_viewer`] points where the viewer looks.
    pub headlight: Option<ObjectId>,
    /// The model's cameras, ready to be posed.
    cameras: Vec<scene::CameraRig>,
    /// Lights that track a body or look at one, moved by
    /// [`SpawnedRobot::sync_scene`].
    tracked_lights: Vec<scene::LightRig>,
    /// Model body names, in model order.
    body_names: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Equality {
    Joint(JointId),
    Tendon(TendonId),
}

/// An actuator, and the control it was last given.
#[derive(Debug, Clone, PartialEq)]
pub struct Actuator {
    pub spec: RobotActuator,
    /// The control in force, clamped to the actuator's range. Starts at 0, as
    /// in MuJoCo — so a position servo holds its joint at 0 from the start.
    pub ctrl: f32,
}

/// Which part of which joint a model joint's coordinate is.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Slot {
    /// A hinge's or slider's own coordinate.
    Axial,
    /// One axis of a generic joint.
    Angular(usize),
    Linear(usize),
}

/// A model joint as built: where its coordinate is, how this engine's
/// coordinate relates to the model's (`ours = shift + sign · model's`), and
/// its own spring.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Drive {
    joint: JointId,
    slot: Slot,
    sign: f32,
    shift: f32,
    /// Stiffness, rest (in this engine's coordinate) and damping.
    spring: (f32, f32, f32),
}

impl SpawnedRobot {
    /// Set an actuator's control, as MuJoCo's `ctrl`: clamped to its control
    /// range, then turned into its joint's motor and spring — a `motor`
    /// pushes with `gear · gain · ctrl` (within its force range), a
    /// `position` servo pulls the joint toward `ctrl / gear`, a `velocity`
    /// servo drives it at `ctrl / gear`. Wakes the joint's bodies. `false`
    /// if there is no such actuator.
    pub fn set_control(&mut self, world: &mut World, actuator: &str, ctrl: f32) -> bool {
        let Some(k) = self.actuators.iter().position(|a| a.spec.name == actuator) else {
            return false;
        };
        let a = &mut self.actuators[k];
        let ctrl = match a.spec.ctrl_range {
            Some((lo, hi)) => ctrl.clamp(lo, hi),
            None => ctrl,
        };
        if let Some(c) = self.commands.get_mut(k) {
            *c = ctrl;
        }
        // A delayed actuator acts on it once the delay has passed, in
        // `step_fixed`.
        if self.delayed(k) {
            return true;
        }
        let a = &mut self.actuators[k];
        a.ctrl = ctrl;
        if self.actuator_tendons.contains_key(&a.spec.name) {
            self.apply_tendon(world, k);
        } else if let ActuatorTarget::Joint(joint) = a.spec.target.clone() {
            self.apply(world, &joint);
        }
        true
    }

    /// A tendon actuator's force, as its own tendon's: a `motor` a constant
    /// force along the tendon (positive lengthens it, as in MuJoCo, so it
    /// is a negative tension), a `position` servo a spring toward
    /// `ctrl / gear`. Wakes what the tendon touches.
    fn apply_tendon(&self, world: &mut World, k: usize) {
        let a = &self.actuators[k];
        let Some(&id) = self.actuator_tendons.get(&a.spec.name) else {
            return;
        };
        let gear = a.spec.gear;
        let kind = match &a.spec.kind {
            ActuatorKind::General(_) => return,
            &ActuatorKind::Motor { gain } => {
                let force = gain * a.ctrl;
                let force = a
                    .spec
                    .force_range
                    .map_or(force, |(lo, hi)| force.clamp(lo, hi));
                TendonKind::Force {
                    tension: -gear * force,
                }
            }
            &ActuatorKind::Position { kp, kv } => TendonKind::Spring {
                rest_length: a.ctrl / gear,
                stiffness: kp * gear * gear,
                damping: kv * gear * gear,
            },
            &ActuatorKind::Velocity { kv } => {
                // As on a joint: rigid up to the force the servo would give
                // at its largest control from rest.
                let largest = a
                    .spec
                    .ctrl_range
                    .map_or(1.0, |(lo, hi)| lo.abs().max(hi.abs()));
                let cap = match a.spec.force_range {
                    Some((lo, hi)) => lo.abs().max(hi.abs()) * gear.abs(),
                    None => kv * gear.abs() * largest.max(1e-3),
                };
                TendonKind::Motor {
                    velocity: a.ctrl / gear,
                    max_force: cap,
                }
            }
        };
        let Some(t) = world.tendon_mut(id) else {
            return;
        };
        t.kind = kind;
        // A position servo's force range, as the tendon's tension: the force
        // along the length is `gear · F`, and a tension pulls (shortens).
        if let (ActuatorKind::Position { .. }, Some((lo, hi))) = (&a.spec.kind, a.spec.force_range)
        {
            let (x, y) = (-gear * hi, -gear * lo);
            t.tension_range = Some((x.min(y), x.max(y)));
        }
        let mut bodies: Vec<BodyId> = t.bodies().collect();
        let joints: Vec<_> = t.coordinates.iter().map(|c| c.joint).collect();
        for j in joints {
            if let Some(j) = world.joint(j) {
                bodies.extend([j.body_a, j.body_b]);
            }
        }
        for id in bodies {
            if let Some(b) = world.body_mut(id) {
                b.wake_up();
            }
        }
    }

    /// Switch an equality constraint on or off, as MuJoCo's `eq_active`.
    /// Wakes what it joins. `false` if there is no such constraint.
    pub fn set_equality_active(&self, world: &mut World, name: &str, active: bool) -> bool {
        let mut bodies = Vec::new();
        match self.equalities.get(name) {
            Some(Equality::Joint(id)) => {
                let Some(j) = world.joint_mut(*id) else {
                    return false;
                };
                j.enabled = active;
                bodies.extend([j.body_a, j.body_b]);
            }
            Some(Equality::Tendon(id)) => {
                let Some(t) = world.tendon_mut(*id) else {
                    return false;
                };
                t.enabled = active;
                let joints: Vec<JointId> = t.coordinates.iter().map(|c| c.joint).collect();
                for j in joints.iter().filter_map(|j| world.joint(*j)) {
                    bodies.extend([j.body_a, j.body_b]);
                }
            }
            None => return false,
        }
        for id in bodies {
            if let Some(b) = world.body_mut(id) {
                b.wake_up();
            }
        }
        true
    }

    /// An actuator's control in force.
    /// An actuator's control as last set (a delayed one acts on an older
    /// one).
    pub fn control(&self, actuator: &str) -> Option<f32> {
        let k = self
            .actuators
            .iter()
            .position(|a| a.spec.name == actuator)?;
        Some(
            self.commands
                .get(k)
                .copied()
                .unwrap_or(self.actuators[k].ctrl),
        )
    }

    /// Rebuild one model joint's motor and spring from its own spring and
    /// every actuator on it. Position servos and the joint's spring add, as
    /// linear springs do; a joint has one motor, so the last motor or
    /// velocity actuator on it drives.
    fn apply(&self, world: &mut World, joint: &str) {
        let Some(d) = self.drives.get(joint).copied() else {
            return;
        };
        let (mut k, mut rest_k, mut damping) = (d.spring.0, d.spring.0 * d.spring.1, d.spring.2);
        let mut motor: Option<Motor> = None;
        for a in self.actuators.iter().filter(|a| {
            a.spec.target == ActuatorTarget::Joint(joint.to_string())
                && !self.actuator_tendons.contains_key(&a.spec.name)
        }) {
            let gear = a.spec.gear;
            let clamp = |f: f32| match a.spec.force_range {
                Some((lo, hi)) => f.clamp(lo, hi),
                None => f,
            };
            match &a.spec.kind {
                ActuatorKind::General(_) => {}
                &ActuatorKind::Position { kp, kv } => {
                    // kp · (ctrl − gear · q) acts on the joint through the gear.
                    let kp = kp * gear * gear;
                    let target = d.shift + d.sign * a.ctrl / gear;
                    k += kp;
                    rest_k += kp * target;
                    damping += kv * gear * gear;
                }
                ActuatorKind::Velocity { kv } => {
                    // A motor is rigid up to its cap: the cap is the force the
                    // servo would give at its largest control from rest.
                    let largest = a
                        .spec
                        .ctrl_range
                        .map_or(1.0, |(lo, hi)| lo.abs().max(hi.abs()));
                    let cap = match a.spec.force_range {
                        Some((lo, hi)) => lo.abs().max(hi.abs()) * gear.abs(),
                        None => kv * gear.abs() * largest.max(1e-3),
                    };
                    motor = Some(Motor::new(d.sign * a.ctrl / gear, cap));
                }
                ActuatorKind::Motor { gain } => {
                    // A constant torque: a motor chasing a speed it never
                    // reaches, capped at the torque.
                    let torque = gear * clamp(gain * a.ctrl);
                    motor = (torque != 0.0)
                        .then(|| Motor::new(d.sign * torque.signum() * 1.0e4, torque.abs()));
                }
            }
        }
        let spring = (k > 0.0 || damping > 0.0).then(|| {
            let rest = if k > 0.0 { rest_k / k } else { d.spring.1 };
            JointSpring::new(k, rest, damping)
        });
        let Some(j) = world.joint_mut(d.joint) else {
            return;
        };
        let (a, b) = (j.body_a, j.body_b);
        match (&mut j.kind, d.slot) {
            (
                JointKind::Revolute {
                    motor: m,
                    spring: s,
                    ..
                }
                | JointKind::Prismatic {
                    motor: m,
                    spring: s,
                    ..
                },
                Slot::Axial,
            ) => {
                *m = motor;
                *s = spring;
            }
            (JointKind::Generic { angular, .. }, Slot::Angular(i)) => {
                angular[i].motor = motor;
                angular[i].spring = spring;
            }
            (JointKind::Generic { linear, .. }, Slot::Linear(i)) => {
                linear[i].motor = motor;
                linear[i].spring = spring;
            }
            _ => return,
        }
        for id in [a, b] {
            if let Some(body) = world.body_mut(id) {
                body.wake_up();
            }
        }
    }
}

/// Build `model` into `world`, with scene nodes for its visual geoms under
/// `scene`'s node (an untransformed one: [`World::sync_to_scene`] writes
/// world poses into the nodes) when given.
pub fn spawn_robot(
    model: &RobotModel,
    world: &mut World,
    mut scene: Option<(&mut ObjectArena, ObjectId)>,
    options: &RobotOptions,
) -> SpawnedRobot {
    let base = Pose::new(options.base.translation, options.base.rotation);
    let poses: Vec<Pose> = model
        .world_poses()
        .iter()
        .map(|p| base.compose(p))
        .collect();
    let n = model.bodies.len();
    if options.use_model_gravity
        && let Some(g) = model.gravity
    {
        world.gravity = base.transform_vector(g);
    }
    if options.use_model_options {
        world.timestep = model.options.timestep;
        world.solver_config.elliptic_cones = model.options.elliptic_cones;
        world.solver_config.impratio = model.options.impratio;
        if !model.options.flag("gravity") {
            world.gravity = Vector3::ZERO;
        }
    }
    let mut out = SpawnedRobot {
        options: model.options.clone(),
        gravity: model.gravity.map(|g| base.transform_vector(g)),
        warnings: model.warnings.clone(),
        ..Default::default()
    };
    let warn = |out: &mut SpawnedRobot, line: String| {
        if !out.warnings.contains(&line) {
            out.warnings.push(line);
        }
    };

    // Which rigid body carries each model body, and whether it is fixed.
    let free_root = |i: usize| {
        let b = &model.bodies[i];
        b.parent.is_none() && b.joints.is_empty() && options.floating_base && !b.mocap
    };
    let mut carrier = vec![0usize; n];
    for i in 0..n {
        let b = &model.bodies[i];
        carrier[i] = match b.parent {
            Some(p) if b.joints.is_empty() && !b.mocap => carrier[p],
            _ => i,
        };
    }
    let is_fixed = |c: usize| {
        let b = &model.bodies[c];
        b.parent.is_none() && b.joints.is_empty() && !b.mocap && !free_root(c)
    };

    // ---- rigid bodies ----
    let mut body_of: Vec<Option<BodyId>> = vec![None; n];
    let mut looks = scene::Looks::default();
    let mut collider_owners: HashMap<BodyId, Vec<usize>> = HashMap::new();
    let mut collider_geoms: HashMap<BodyId, Vec<String>> = HashMap::new();
    for c in (0..n).filter(|&c| carrier[c] == c) {
        let members: Vec<usize> = (0..n).filter(|&i| carrier[i] == c).collect();
        let frame = poses[c];
        let inv = frame.inverse();
        let mut builder = if is_fixed(c) {
            RigidBody::fixed()
        } else if model.bodies[c].mocap {
            RigidBody::kinematic()
        } else {
            RigidBody::dynamic()
        }
        .translation(frame.position)
        .rotation(frame.rotation)
        // MuJoCo bodies have no damping of their own; joints and the
        // model's own dampers are all there is.
        .linear_damping(0.0)
        .angular_damping(0.0);

        let mut has_collider = false;
        // The model body each collider came from, in collider order.
        let mut owners: Vec<usize> = Vec::new();
        let mut geom_names: Vec<String> = Vec::new();
        for &i in &members {
            let local = inv.compose(&poses[i]);
            // A geom that collides with nothing by its filter still does
            // with what a `<pair>` names it with.
            let paired = |g: &RobotGeom| {
                model
                    .pairs
                    .iter()
                    .any(|p| p.geom1 == g.name || p.geom2 == g.name)
            };
            for g in model.bodies[i]
                .geoms
                .iter()
                .filter(|g| g.usage.collision || paired(g))
            {
                match collider(
                    g,
                    &local.compose(&g.pose),
                    is_fixed(c),
                    model.options.flag("contact"),
                )
                .map(|col| {
                    if options.mujoco_contacts {
                        col.contact_model(contact_model(&g.contact))
                    } else {
                        col
                    }
                }) {
                    Ok(col) => {
                        builder = builder.collider(col);
                        has_collider = true;
                        owners.push(i);
                        geom_names.push(g.name.clone());
                    }
                    Err(why) => warn(&mut out, why),
                }
            }
        }

        if !is_fixed(c) {
            // Mass: the files' inertials, combined; else the colliders'.
            let inertials: Vec<(Inertial, Pose)> = members
                .iter()
                .filter_map(|&i| {
                    model.bodies[i]
                        .inertial
                        .map(|m| (m, inv.compose(&poses[i])))
                })
                .filter(|(m, _)| m.mass > 0.0)
                .collect();
            if !inertials.is_empty() {
                let (mass, com, tensor) = combine(&inertials);
                // The whole tensor: a file's inertia in a frame turned away
                // from the body's is kept as given, not cut to its diagonal.
                let t = tensor;
                let d = |v: f32| v.max(1e-9);
                builder = builder.mass(mass).center_of_mass(com).inertia_tensor(Mat3 {
                    m: [
                        d(t[0]),
                        t[3],
                        t[4],
                        t[3],
                        d(t[1]),
                        t[5],
                        t[4],
                        t[5],
                        d(t[2]),
                    ],
                });
            } else if !has_collider {
                warn(
                    &mut out,
                    format!(
                        "robot: body {:?} has no mass and no collision geoms; given 10 g",
                        model.bodies[c].name
                    ),
                );
                builder = builder
                    .mass(0.01)
                    .principal_inertia(Vector3::new(1e-5, 1e-5, 1e-5));
            }
        }

        // The scene node, before the body, so the body can be bound to it.
        let node = match (&mut scene, options.visuals) {
            (Some((arena, parent)), true) => {
                let mut group = Object3D::group();
                group.name = model.bodies[c].name.clone();
                group.position = frame.position;
                group.quaternion = frame.rotation;
                let id = arena.insert(group);
                arena.add_child(*parent, id);
                for &i in &members {
                    let local = inv.compose(&poses[i]);
                    for g in model.bodies[i].geoms.iter().filter(|g| g.usage.visual) {
                        if let Some(mesh) = visual(g, &local.compose(&g.pose), model, &mut looks) {
                            let mid = arena.insert(mesh);
                            arena.add_child(id, mid);
                        }
                    }
                }
                out.nodes.insert(model.bodies[c].name.clone(), id);
                Some(id)
            }
            _ => None,
        };
        if let Some(node) = node {
            builder = builder.scene_object(node);
        }
        let id = world.add_body(builder);
        for &i in &members {
            body_of[i] = Some(id);
            out.bodies.insert(model.bodies[i].name.clone(), id);
        }
        collider_owners.insert(id, owners);
        collider_geoms.insert(id, geom_names);
    }

    out.frames = sensors::Frames::build(
        model,
        world,
        base,
        &poses,
        &carrier,
        &body_of,
        collider_owners,
        collider_geoms,
    );
    out.prepare_passive(model, world);
    // Explicit contact pairs.
    for p in &model.pairs {
        match (out.frames.collider(&p.geom1), out.frames.collider(&p.geom2)) {
            (Some((a, ca)), Some((b, cb))) => world.add_contact_pair(
                a,
                ca,
                b,
                cb,
                crate::world::ContactPairSettings {
                    friction: Some(p.friction[0]),
                    margin: p.margin,
                    gap: p.gap,
                    params: Some(crate::contact_model::ContactParams {
                        condim: p.condim.clamp(1, 6) as u8,
                        friction: p.friction,
                        solref: p.solref,
                        solimp: p.solimp,
                    }),
                },
            ),
            _ => warn(
                &mut out,
                format!(
                    "robot: contact pair {:?} names a geom with no collider; left out",
                    p.name
                ),
            ),
        }
    }
    // Deformables: their points, edges and elasticity, and their meshes.
    {
        let visuals = if options.visuals {
            scene.as_mut().map(|(a, p)| (&mut **a, *p))
        } else {
            None
        };
        out.spawn_flexes(model, world, visuals);
    }
    // Lights, sky and cameras, at the model's pose.
    let visuals = if options.visuals {
        scene.as_mut().map(|(a, p)| (&mut **a, *p))
    } else {
        None
    };
    out.dress_scene(model, world, visuals);

    // ---- joints ----
    let mut world_anchor: Option<BodyId> = None;
    for i in (0..n).filter(|&i| carrier[i] == i && !model.bodies[i].joints.is_empty()) {
        let b = &model.bodies[i];
        let child = body_of[i].unwrap();
        if let Some(p) = b.parent {
            world.exclude_collision(body_of[p].unwrap(), child);
        }
        let joints: Vec<&RobotJoint> = b
            .joints
            .iter()
            .filter(|j| j.kind != RobotJointKind::Free)
            .collect();
        if joints.len() < b.joints.len() && !joints.is_empty() {
            warn(
                &mut out,
                format!(
                    "robot: body {:?} has a free joint and others; the others are left out",
                    b.name
                ),
            );
            continue;
        }
        if joints.is_empty() {
            continue;
        }
        let parent = match b.parent {
            Some(p) => body_of[p].unwrap(),
            None => *world_anchor.get_or_insert_with(|| world.add_body(RigidBody::fixed())),
        };
        if joints.len() == 1 {
            if let Some((id, drive)) = single_joint(world, parent, child, &poses[i], joints[0]) {
                out.joints.insert(joints[0].name.clone(), id);
                out.drives
                    .extend(drive.map(|d| (joints[0].name.clone(), d)));
            }
        } else if let Some((id, drives)) = generic_joint(world, parent, child, &poses[i], &joints) {
            for j in &joints {
                out.joints.insert(j.name.clone(), id);
            }
            out.drives.extend(drives);
        } else {
            // A chain through light bodies, one joint each, at the child's pose.
            let mut prev = parent;
            for (k, j) in joints.iter().enumerate() {
                let next = if k + 1 == joints.len() {
                    child
                } else {
                    let link = world.add_body(
                        RigidBody::dynamic()
                            .translation(poses[i].position)
                            .rotation(poses[i].rotation)
                            .mass(1e-3)
                            .principal_inertia(Vector3::new(1e-6, 1e-6, 1e-6)),
                    );
                    world.exclude_collision(link, parent);
                    out.state.chains.entry(i).or_default().push(link);
                    link
                };
                if let Some((id, drive)) = single_joint(world, prev, next, &poses[i], j) {
                    out.joints.insert(j.name.clone(), id);
                    out.drives.extend(drive.map(|d| (j.name.clone(), d)));
                }
                prev = next;
            }
        }
    }

    for &(a, b) in &model.excluded_pairs {
        if let (Some(a), Some(b)) = (body_of[a], body_of[b]) {
            world.exclude_collision(a, b);
        }
    }

    // Dry joint friction: a motor held at rest with the friction as its
    // ceiling, on the joint's own coordinate — a coupling of one joint, so
    // it leaves the joint's motor to its actuators.
    for b in &model.bodies {
        for j in b.joints.iter().filter(|j| j.friction > 0.0) {
            match out.drives.get(&j.name) {
                Some(d) => {
                    let mut t = crate::tendon::Tendon::coupling(
                        vec![crate::tendon::CoordinateTerm {
                            joint: d.joint,
                            coordinate: sensors::coordinate_of(d.slot),
                            coefficient: 1.0,
                        }],
                        0.0,
                    );
                    t.kind = TendonKind::Motor {
                        velocity: 0.0,
                        max_force: j.friction,
                    };
                    world.add_tendon(t);
                }
                None => warn(
                    &mut out,
                    format!(
                        "robot: dry friction on {:?}, not a hinge or slide here, is not modelled",
                        j.name
                    ),
                ),
            }
        }
    }

    // Tendons: measured for sensors, and their limits, springs, dampers and
    // friction carried by this world's tendons.
    out.build_tendons(model);
    for t in &model.tendons {
        let Some(base) = out.physical_tendon(&t.name) else {
            continue;
        };
        let mut ids = Vec::new();
        if let Some((min, max)) = t.range {
            let mut limit = base.clone();
            limit.kind = TendonKind::Limit { min, max };
            ids.push(world.add_tendon(limit));
        }
        if let Some(&limit) = ids.first()
            && t.range.is_some()
        {
            out.frames
                .add_tendon_limit(&t.name, limit, t.range.unwrap());
        }
        if t.stiffness > 0.0 || t.damping > 0.0 {
            let rest = match t.spring_length {
                Some(l) => l,
                None => base
                    .length_in(world.bodies(), world.joints())
                    .unwrap_or(0.0),
            };
            let mut spring = base.clone();
            spring.kind = TendonKind::Spring {
                rest_length: rest,
                stiffness: t.stiffness,
                damping: t.damping,
            };
            let id = world.add_tendon(spring);
            out.frames.add_tendon_spring(id);
            ids.push(id);
        }
        if t.friction > 0.0 {
            let mut friction = base.clone();
            friction.kind = TendonKind::Motor {
                velocity: 0.0,
                max_force: t.friction,
            };
            ids.push(world.add_tendon(friction));
        }
        if !ids.is_empty() {
            out.tendons.insert(t.name.clone(), ids);
        }
    }

    // Equality constraints. Bodies they join still collide, as in MuJoCo.
    let references: HashMap<&str, f32> = model
        .bodies
        .iter()
        .flat_map(|b| &b.joints)
        .map(|j| (j.name.as_str(), j.reference))
        .collect();
    let site_point = |name: &str| -> Option<(BodyId, Vector3)> {
        let s = model.sites.iter().find(|s| s.name == name)?;
        Some((
            body_of[s.body]?,
            poses[s.body].transform_point(s.pose.position),
        ))
    };
    for eq in &model.equalities {
        let mut anchor_body = |world: &mut World| {
            *world_anchor.get_or_insert_with(|| world.add_body(RigidBody::fixed()))
        };
        let body_point = |name: &str, anchor: Vector3| -> Option<(BodyId, Vector3)> {
            let i = model.body(name)?;
            Some((body_of[i]?, poses[i].transform_point(anchor)))
        };
        // Two ends: a body and the point it is held at, in the world.
        let ends = match &eq.kind {
            EqualityKind::Connect {
                body1,
                body2,
                anchor,
            }
            | EqualityKind::Weld {
                body1,
                body2,
                anchor,
            } => body_point(body1, *anchor).and_then(|(b1, p)| {
                let b2 = match body2 {
                    Some(name) => body_point(name, *anchor)?.0,
                    None => anchor_body(world),
                };
                Some(((b1, p), (b2, p)))
            }),
            EqualityKind::ConnectSites { site1, site2 }
            | EqualityKind::WeldSites { site1, site2 } => site_point(site1).zip(site_point(site2)),
            _ => None,
        };
        let built = match &eq.kind {
            // A flex's edge equality goes with the flex (`edge_equality`).
            EqualityKind::Flex { .. } => continue,
            EqualityKind::Connect { .. }
            | EqualityKind::ConnectSites { .. }
            | EqualityKind::Weld { .. }
            | EqualityKind::WeldSites { .. } => {
                ends.filter(|((b1, _), (b2, _))| b1 != b2)
                    .map(|((b1, p1), (b2, p2))| {
                        let local = |b: BodyId, p: Vector3| {
                            world.body(b).unwrap().position.inverse_transform_point(p)
                        };
                        let (a1, a2) = (local(b1, p1), local(b2, p2));
                        let mut joint = if matches!(
                            eq.kind,
                            EqualityKind::Connect { .. } | EqualityKind::ConnectSites { .. }
                        ) {
                            Joint::spherical(b2, b1, a2, a1)
                        } else {
                            Joint::fixed(world.bodies(), b2, b1, a2, a1)
                        };
                        joint.collide_connected = true;
                        joint.enabled = eq.active;
                        Equality::Joint(world.add_joint(joint))
                    })
            }
            EqualityKind::Joint {
                joint1,
                joint2,
                poly,
            }
            | EqualityKind::Tendon {
                tendon1: joint1,
                tendon2: joint2,
                poly,
            } => {
                if poly[2..].iter().any(|c| *c != 0.0) {
                    warn(
                        &mut out,
                        format!(
                            "robot: equality {:?}'s polynomial beyond its linear term is left out",
                            eq.name
                        ),
                    );
                }
                // Each side as joints and coefficients, with its reference value.
                let side = |out: &SpawnedRobot, name: &str| -> Option<(Vec<(String, f32)>, f32)> {
                    if matches!(eq.kind, EqualityKind::Joint { .. }) {
                        Some((
                            vec![(name.to_string(), 1.0)],
                            references.get(name).copied().unwrap_or(0.0),
                        ))
                    } else {
                        let terms = out.fixed_terms(name)?.to_vec();
                        let rest = terms
                            .iter()
                            .map(|(j, c)| c * references.get(j.as_str()).copied().unwrap_or(0.0))
                            .sum();
                        Some((terms, rest))
                    }
                };
                // (x₁ − x₁⁰) − a₀ − a₁ (x₂ − x₂⁰) = 0
                (|| {
                    let (mut terms, r1) = side(&out, joint1)?;
                    let mut constant = -r1 - poly[0];
                    if let Some(j2) = joint2 {
                        let (t2, r2) = side(&out, j2)?;
                        terms.extend(t2.into_iter().map(|(j, c)| (j, -poly[1] * c)));
                        constant += poly[1] * r2;
                    }
                    let mut t = out.coupling(&terms, constant)?;
                    t.kind = TendonKind::Limit { min: 0.0, max: 0.0 };
                    t.enabled = eq.active;
                    Some(Equality::Tendon(world.add_tendon(t)))
                })()
            }
        };
        match built {
            Some(e) => {
                out.equalities.insert(eq.name.clone(), e);
            }
            None => warn(
                &mut out,
                format!("robot: equality {:?} names what this build does not have (or joins a body to itself); left out", eq.name),
            ),
        }
    }

    // Actuators, each at control 0 as MuJoCo starts them.
    for spec in &model.actuators {
        let usable = match &spec.target {
            // A position servo with a force range pulls through a coupling of
            // its one joint, whose tension can be capped; a joint's own
            // spring has no ceiling.
            ActuatorTarget::Joint(j)
                if (matches!(spec.kind, ActuatorKind::Position { .. })
                    && spec.force_range.is_some())
                    || matches!(spec.kind, ActuatorKind::General(_)) =>
            {
                match out.coupling(&[(j.clone(), 1.0)], 0.0) {
                    Some(mut t) => {
                        t.pushes = true;
                        let id = world.add_tendon(t);
                        out.actuator_tendons.insert(spec.name.clone(), id);
                        true
                    }
                    None => false,
                }
            }
            ActuatorTarget::Joint(j) => out.drives.contains_key(j),
            ActuatorTarget::Tendon(t) => match out.physical_tendon(t) {
                Some(base) => {
                    let id = world.add_tendon(base);
                    out.actuator_tendons.insert(spec.name.clone(), id);
                    true
                }
                None => false,
            },
            // Wrenches at sites and adhesion are applied each step.
            ActuatorTarget::Site { site, refsite, .. } => {
                out.frames.site(site).is_some()
                    && refsite
                        .as_ref()
                        .is_none_or(|r| out.frames.site(r).is_some())
            }
            ActuatorTarget::Body(b) => out.frames.body_named(b).is_some(),
            // The joint-space engine's (`mj`): left out here.
            ActuatorTarget::JointInParent(_) | ActuatorTarget::SliderCrank { .. } => false,
        };
        if usable {
            out.actuators.push(Actuator {
                spec: spec.clone(),
                ctrl: 0.0,
            });
        } else {
            warn(
                &mut out,
                format!(
                    "robot: actuator {:?} drives {:?}, which this build cannot drive; left out",
                    spec.name, spec.target
                ),
            );
        }
    }
    for k in 0..out.actuators.len() {
        if out
            .actuator_tendons
            .contains_key(&out.actuators[k].spec.name)
        {
            out.apply_tendon(world, k);
        }
    }
    // The tree first: a spatial tendon's length range is found by moving it.
    out.state.fill(model, base, &carrier, &body_of);
    out.prepare_actuation(world);
    let mut driven: Vec<String> = out
        .actuators
        .iter()
        .filter_map(|a| match &a.spec.target {
            ActuatorTarget::Joint(j) => Some(j.clone()),
            _ => None,
        })
        .collect();
    driven.sort();
    driven.dedup();
    for joint in driven {
        let motors = out
            .actuators
            .iter()
            .filter(|a| {
                a.spec.target == ActuatorTarget::Joint(joint.clone())
                    && !matches!(a.spec.kind, ActuatorKind::Position { .. })
            })
            .count();
        if motors > 1 {
            warn(
                &mut out,
                format!("robot: joint {joint:?} has several motor or velocity actuators; the last drives"),
            );
        }
        out.apply(world, &joint);
    }
    out.add_sensors(model);
    out.prepare_delays(world);
    out.keyframes = model.keyframes.clone();
    out.update_sensors(world);
    out
}

/// Where a joint attaches, in each body's frame: the anchors, and `axis` (in
/// the child's frame) as each body sees it.
fn frames(
    world: &World,
    parent: BodyId,
    child_pose: &Pose,
    j: &RobotJoint,
) -> (Vector3, Vector3, Vector3, Vector3) {
    let p = world.body(parent).unwrap().position;
    let point = child_pose.transform_point(j.position);
    let axis_world = child_pose.transform_vector(j.axis);
    (
        p.inverse_transform_point(point),
        j.position,
        p.inverse_transform_vector(axis_world),
        j.axis,
    )
}

fn single_joint(
    world: &mut World,
    parent: BodyId,
    child: BodyId,
    child_pose: &Pose,
    j: &RobotJoint,
) -> Option<(JointId, Option<Drive>)> {
    let (anchor_a, anchor_b, axis_a, axis_b) = frames(world, parent, child_pose, j);
    // This engine's coordinate for a hinge or slide, as `shift + sign · q`.
    let mut axial: Option<(f32, f32)> = None;
    let joint = match j.kind {
        RobotJointKind::Hinge => {
            // A hinge's angle reads zero where the two frames coincide; the
            // model's coordinates read `reference` at the pose it is built in.
            let rest = crate::joint::axial_angle(
                world.body(parent)?.rotation(),
                world.body(child)?.rotation(),
                axis_a.normalize(),
            );
            let shift = rest - j.reference;
            axial = Some((1.0, shift));
            let mut joint = Joint::revolute(parent, child, anchor_a, anchor_b, axis_a, axis_b);
            if let Some((lo, hi)) = j.range {
                joint = joint.with_limits(lo + shift, hi + shift);
            }
            spring(joint, j, 1.0, shift)
        }
        RobotJointKind::Slide => {
            // This engine's slider reads the anchors' separation `a − b` along
            // the axis, so the child moving along +axis reads *down*: ours is
            // `reference − q`, zero at the model's pose.
            let (sign, shift) = (-1.0, j.reference);
            axial = Some((sign, shift));
            let mut joint = Joint::prismatic(parent, child, anchor_a, anchor_b, axis_a, axis_b);
            if let Some((lo, hi)) = j.range {
                joint = joint.with_limits(shift + sign * hi, shift + sign * lo);
            }
            spring(joint, j, sign, shift)
        }
        RobotJointKind::Ball => {
            let joint = Joint::spherical(parent, child, anchor_a, anchor_b);
            if let Some((_, cone)) = j.range {
                // The cone: how far the child has turned from its pose here,
                // whichever way, held at most `cone`.
                let rest = world
                    .body(parent)?
                    .rotation()
                    .conjugate()
                    .multiply(world.body(child)?.rotation());
                let id = world.add_joint(joint);
                let mut limit = crate::tendon::Tendon::coupling(
                    vec![crate::tendon::CoordinateTerm {
                        joint: id,
                        coordinate: crate::tendon::JointCoordinate::BallAngle { rest },
                        coefficient: 1.0,
                    }],
                    0.0,
                );
                limit.kind = TendonKind::Limit {
                    min: -1.0,
                    max: cone,
                };
                world.add_tendon(limit);
                return Some((id, None));
            }
            joint
        }
        RobotJointKind::Planar => {
            // Free along the plane's two axes and about its normal.
            let frame_b = basis_from_x(j.axis);
            let frame_a = world
                .body(parent)?
                .rotation()
                .conjugate()
                .multiply(child_pose.rotation)
                .multiply(frame_b);
            Joint::generic_framed(
                world.bodies(),
                parent,
                child,
                anchor_a,
                anchor_b,
                frame_a,
                frame_b,
            )?
            .with_linear_dof(1, Dof::FREE)
            .with_linear_dof(2, Dof::FREE)
            .with_angular_dof(0, Dof::FREE)
        }
        RobotJointKind::Free => return None,
    };
    let id = world.add_joint(joint);
    let drive = axial.map(|(sign, shift)| Drive {
        joint: id,
        slot: Slot::Axial,
        sign,
        shift,
        spring: (j.stiffness, shift + sign * j.spring_reference, j.damping),
    });
    Some((id, drive))
}

/// Damping and stiffness, with the spring's rest in this engine's coordinate
/// (`shift + sign · q`) as the limits are.
fn spring(joint: Joint, j: &RobotJoint, sign: f32, shift: f32) -> Joint {
    if j.stiffness > 0.0 {
        joint.with_spring(j.stiffness, shift + sign * j.spring_reference, j.damping)
    } else if j.damping > 0.0 {
        joint.with_damping(j.damping)
    } else {
        joint
    }
}

/// Several hinges and slides through one point with perpendicular axes, as
/// one joint: those axes of a generic joint free (or limited), the rest
/// locked. `None` when the set is not like that.
fn generic_joint(
    world: &mut World,
    parent: BodyId,
    child: BodyId,
    child_pose: &Pose,
    joints: &[&RobotJoint],
) -> Option<(JointId, Vec<(String, Drive)>)> {
    if joints.len() > 3 {
        return None;
    }
    let at = joints[0].position;
    if joints.iter().any(|j| {
        !matches!(j.kind, RobotJointKind::Hinge | RobotJointKind::Slide)
            || (j.position - at).length() > 1e-6
            || j.reference != 0.0
    }) {
        return None;
    }
    // The distinct axes, which must be perpendicular.
    let mut axes: Vec<Vector3> = Vec::new();
    for j in joints {
        if !axes.iter().any(|a| a.dot(j.axis).abs() > 1.0 - 1e-5) {
            axes.push(j.axis);
        }
    }
    for (k, a) in axes.iter().enumerate() {
        if axes[k + 1..].iter().any(|b| a.dot(*b).abs() > 1e-4) {
            return None;
        }
    }
    let x = axes[0];
    // One distinct axis (a hinge and a slide along it): any perpendicular.
    let y = match axes.get(1) {
        Some(&y) => y,
        None => Vector3::new(0.0, 1.0, 0.0).apply_quaternion(basis_from_x(x)),
    };
    let z = x.cross(y);
    let frame_b = from_axes(x, y, z);
    let basis = [x, y, z];
    let (anchor_a, anchor_b, _, _) = frames(world, parent, child_pose, joints[0]);
    let frame_a = world
        .body(parent)?
        .rotation()
        .conjugate()
        .multiply(child_pose.rotation)
        .multiply(frame_b);
    let mut joint = Joint::generic_framed(
        world.bodies(),
        parent,
        child,
        anchor_a,
        anchor_b,
        frame_a,
        frame_b,
    )?;
    let mut slots = Vec::with_capacity(joints.len());
    for j in joints {
        let k = basis
            .iter()
            .position(|b| b.dot(j.axis).abs() > 1.0 - 1e-4)?;
        // An axis given the other way round measures the other way.
        let sign = basis[k].dot(j.axis).signum();
        let motion = match j.range {
            Some((lo, hi)) => {
                let (a, b) = (lo * sign, hi * sign);
                DofMotion::Limited(JointLimits::new(a.min(b), a.max(b)))
            }
            None => DofMotion::Free,
        };
        let dof = Dof {
            motion,
            motor: None,
            spring: (j.stiffness > 0.0 || j.damping > 0.0)
                .then(|| JointSpring::new(j.stiffness, j.spring_reference * sign, j.damping)),
        };
        let slot = match j.kind {
            RobotJointKind::Hinge => Slot::Angular(k),
            _ => Slot::Linear(k),
        };
        joint = match slot {
            Slot::Angular(_) => joint.with_angular_dof(k, dof),
            _ => joint.with_linear_dof(k, dof),
        };
        slots.push((j, slot, sign));
    }
    let id = world.add_joint(joint);
    let drives = slots
        .into_iter()
        .map(|(j, slot, sign)| {
            let drive = Drive {
                joint: id,
                slot,
                sign,
                shift: 0.0,
                spring: (j.stiffness, j.spring_reference * sign, j.damping),
            };
            (j.name.clone(), drive)
        })
        .collect();
    Some((id, drives))
}

/// A rotation taking +X to `x` (unit).
fn basis_from_x(x: Vector3) -> Quaternion {
    Quaternion::from_unit_vectors(Vector3::new(1.0, 0.0, 0.0), x.normalize())
}

/// The rotation whose columns are `x`, `y`, `z`.
fn from_axes(x: Vector3, y: Vector3, z: Vector3) -> Quaternion {
    let mut m = threers::math::Matrix4::identity();
    let e = &mut m.elements;
    e[0] = x.x;
    e[1] = x.y;
    e[2] = x.z;
    e[4] = y.x;
    e[5] = y.y;
    e[6] = y.z;
    e[8] = z.x;
    e[9] = z.y;
    e[10] = z.z;
    Quaternion::from_rotation_matrix(&m).normalize()
}

/// A model height field as this engine's: Y up and rows along +Z in its own
/// frame — which [`y_to_z`] turns onto the geom's, Z up — so MuJoCo's rows,
/// along +Y, run backwards.
fn height_field(
    f: &threers::loaders::robot::RobotHeightField,
) -> Option<crate::heightfield::HeightField> {
    let mut heights = Vec::with_capacity(f.nrow * f.ncol);
    for k in 0..f.nrow {
        heights.extend_from_slice(&f.elevation[(f.nrow - 1 - k) * f.ncol..(f.nrow - k) * f.ncol]);
    }
    crate::heightfield::HeightField::new(
        heights,
        f.ncol,
        f.nrow,
        Vector3::new(2.0 * f.size[0], f.size[2], 2.0 * f.size[1]),
    )
}

/// A geom's contact settings as this engine's contact model.
pub(crate) fn contact_model(c: &threers::loaders::robot::GeomContact) -> crate::contact_model::ContactModel {
    crate::contact_model::ContactModel {
        condim: c.condim.clamp(1, 6) as u8,
        friction: c.friction,
        solref: c.solref,
        solimp: c.solimp,
        priority: c.priority,
        solmix: c.solmix,
    }
}

/// The quarter turn about X that lays this engine's Y-aligned capsules and
/// cylinders along a geom's Z.
fn y_to_z() -> Quaternion {
    Quaternion::from_axis_angle(Vector3::new(1.0, 0.0, 0.0), std::f32::consts::FRAC_PI_2)
}

pub(crate) fn collider(g: &RobotGeom, local: &Pose, fixed: bool, contacts: bool) -> Result<Collider, String> {
    let mut rotation = local.rotation;
    let shape = match &g.shape {
        GeomShape::Sphere { radius } => Shape::ball(*radius),
        GeomShape::Capsule {
            radius,
            half_length,
        } => {
            rotation = rotation.multiply(y_to_z());
            Shape::capsule(*half_length, *radius)
        }
        GeomShape::Cylinder {
            radius,
            half_length,
        } => {
            rotation = rotation.multiply(y_to_z());
            Shape::cylinder(*half_length, *radius)
        }
        GeomShape::Box { half_extents } => {
            Shape::cuboid(half_extents.x, half_extents.y, half_extents.z)
        }
        GeomShape::Ellipsoid { radii } => {
            let sphere = threers::geometries::SphereGeometry::new(1.0, 16, 12);
            let mut g2 = sphere.clone();
            if let Some(p) = sphere.get_attribute("position") {
                let mut a = p.clone();
                for v in a.array.as_chunks_mut::<3>().0 {
                    v[0] *= radii.x;
                    v[1] *= radii.y;
                    v[2] *= radii.z;
                }
                g2.set_attribute("position", a);
            }
            Shape::convex_hull_from_geometry(&g2).ok_or("robot: an ellipsoid's hull failed")?
        }
        GeomShape::Plane { .. } => {
            if !fixed {
                return Err("robot: planes on moving bodies are not supported; left out".into());
            }
            Shape::half_space(Vector3::new(0.0, 0.0, 1.0))
        }
        GeomShape::Mesh { geometry } => Shape::convex_hull_from_geometry(geometry)
            .ok_or_else(|| format!("robot: geom {:?}'s mesh has no hull; left out", g.name))?,
        GeomShape::HeightField { field } => {
            if !fixed {
                return Err(format!(
                    "robot: height field {:?} is on a moving body; left out (it can only be ground)",
                    g.name
                ));
            }
            rotation = rotation.multiply(y_to_z());
            Shape::HeightField(Arc::new(height_field(field).ok_or_else(|| {
                format!("robot: height field {:?} is degenerate; left out", g.name)
            })?))
        }
    };
    let mut c = Collider::new(shape)
        .translation(local.position)
        .rotation(rotation);
    if let Some(f) = g.friction {
        c = c.friction(f);
    }
    // MuJoCo's contacts: the larger friction of the two; no bounce (its
    // softness is damped); its filter, `contype` and `conaffinity` — which,
    // against a collider in every group (this engine's default), passes.
    c.material = c
        .material
        .with_friction_combine(crate::material::CombineRule::Max);
    c.material.restitution = 0.0;
    let gc = &g.contact;
    c = c.groups(if contacts {
        crate::material::InteractionGroups::mujoco(gc.contype, gc.conaffinity)
    } else {
        crate::material::InteractionGroups::NONE
    });
    c = c.margin(gc.margin, gc.gap);
    if let Some(m) = g.mass {
        // A geom's mass, as the density that gives it.
        let volume = Collider::new(c.shape.clone())
            .density(1.0)
            .mass_properties()
            .mass;
        if volume > 0.0 {
            c = c.density(m / volume);
        }
    } else if let Some(d) = g.density {
        c = c.density(d);
    }
    Ok(c)
}

pub(crate) fn visual(
    g: &RobotGeom,
    local: &Pose,
    model: &RobotModel,
    looks: &mut scene::Looks,
) -> Option<Object3D> {
    use threers::geometries::{
        BoxGeometry, CapsuleGeometry, CylinderGeometry, PlaneGeometry, SphereGeometry,
    };
    let mut rotation = local.rotation;
    let mut scale = Vector3::ONE;
    let geometry: Arc<BufferGeometry> = match &g.shape {
        GeomShape::Sphere { radius } => Arc::new(SphereGeometry::new(*radius, 24, 16)),
        GeomShape::Capsule {
            radius,
            half_length,
        } => {
            rotation = rotation.multiply(y_to_z());
            Arc::new(CapsuleGeometry::new(*radius, 2.0 * half_length, 8, 16))
        }
        GeomShape::Cylinder {
            radius,
            half_length,
        } => {
            rotation = rotation.multiply(y_to_z());
            Arc::new(CylinderGeometry::new(
                *radius,
                *radius,
                2.0 * half_length,
                24,
                1,
                false,
                0.0,
                std::f32::consts::TAU,
            ))
        }
        GeomShape::Box { half_extents: h } => {
            Arc::new(BoxGeometry::new(2.0 * h.x, 2.0 * h.y, 2.0 * h.z))
        }
        GeomShape::Ellipsoid { radii } => {
            scale = *radii;
            Arc::new(SphereGeometry::new(1.0, 24, 16))
        }
        GeomShape::Plane { half_size: (x, y) } => {
            let (w, h) = (
                if *x > 0.0 { 2.0 * x } else { 40.0 },
                if *y > 0.0 { 2.0 * y } else { 40.0 },
            );
            Arc::new(PlaneGeometry::new(w, h))
        }
        GeomShape::Mesh { geometry } => geometry.clone(),
        GeomShape::HeightField { field } => {
            rotation = rotation.multiply(y_to_z());
            let mut surface = height_field(field)?.to_geometry();
            threers::utils::compute_vertex_normals(&mut surface);
            Arc::new(surface)
        }
    };
    // A vertex of `geometry` in the geom's frame, for texture coordinates.
    let turn = local.rotation.conjugate().multiply(rotation);
    let to_geom = move |v: Vector3| {
        Vector3::new(v.x * scale.x, v.y * scale.y, v.z * scale.z).apply_quaternion(turn)
    };
    let (geometry, material) = scene::dress(g, geometry, &to_geom, model, looks);
    let mut obj = Object3D::mesh(Mesh::from_arc(geometry, Arc::new(material)));
    obj.name = g.name.clone();
    obj.position = local.position;
    obj.quaternion = rotation;
    obj.scale = scale;
    obj.cast_shadow = true;
    obj.receive_shadow = true;
    Some(obj)
}

/// Inertials, each with the pose of its body in the carrier's frame:
/// total mass, centre, and the tensor about that centre in the carrier's
/// frame (`[ixx, iyy, izz, ixy, ixz, iyz]`).
fn combine(parts: &[(Inertial, Pose)]) -> (f32, Vector3, [f32; 6]) {
    let mass: f32 = parts.iter().map(|(m, _)| m.mass).sum();
    let com = parts.iter().fold(Vector3::ZERO, |acc, (m, p)| {
        acc + p.transform_point(m.center) * m.mass
    }) * (1.0 / mass);
    let mut t = [0.0f32; 6];
    for (m, p) in parts {
        let r = Inertial::rotate_tensor(m.inertia, p.rotation);
        let d = p.transform_point(m.center) - com;
        let dd = d.dot(d);
        let shift = [
            m.mass * (dd - d.x * d.x),
            m.mass * (dd - d.y * d.y),
            m.mass * (dd - d.z * d.z),
            -m.mass * d.x * d.y,
            -m.mass * d.x * d.z,
            -m.mass * d.y * d.z,
        ];
        for k in 0..6 {
            t[k] += r[k] + shift[k];
        }
    }
    (mass, com, t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use threers::loaders::robot::{parse_mjcf, parse_urdf, NoAssets};

    /// A fixed base at 1 m and a 1 m arm on a hinge about Y (URDF's frame),
    /// limited to ±0.5 rad, pointing along +X: gravity swings it down until
    /// the limit holds it. A tool is welded to the arm's end.
    const PENDULUM: &str = r#"<robot name="p">
      <link name="base"><collision><geometry><box size="0.1 0.1 0.1"/></geometry></collision></link>
      <link name="arm">
        <inertial><origin xyz="0.5 0 0"/><mass value="1"/><inertia ixx="0.01" iyy="0.1" izz="0.1" ixy="0" ixz="0" iyz="0"/></inertial>
        <visual><origin xyz="0.5 0 0" rpy="0 1.5707963 0"/><geometry><cylinder radius="0.02" length="1"/></geometry></visual>
      </link>
      <link name="tool">
        <inertial><mass value="0.5"/><inertia ixx="0.001" iyy="0.001" izz="0.001" ixy="0" ixz="0" iyz="0"/></inertial>
      </link>
      <joint name="hinge" type="revolute"><parent link="base"/><child link="arm"/>
        <origin xyz="0 0 1"/><axis xyz="0 1 0"/><limit lower="-0.5" upper="0.5"/></joint>
      <joint name="weld" type="fixed"><parent link="arm"/><child link="tool"/><origin xyz="1 0 0"/></joint>
    </robot>"#;

    fn turned(world: &World, id: BodyId, from: Quaternion) -> f32 {
        let q = from
            .conjugate()
            .multiply(world.body(id).unwrap().rotation());
        2.0 * q.w.abs().min(1.0).acos()
    }

    #[test]
    fn a_urdf_pendulum_swings_to_its_limit() {
        let model = parse_urdf(PENDULUM, &NoAssets).unwrap();
        let mut world = World::new();
        let mut arena = ObjectArena::new();
        let root = arena.insert(Object3D::group());
        let robot = spawn_robot(
            &model,
            &mut world,
            Some((&mut arena, root)),
            &RobotOptions::default(),
        );

        // Z-up to Y-up: the hinge 1 m up is 1 m up here.
        let arm = robot.bodies["arm"];
        assert!((world.body(arm).unwrap().translation().y - 1.0).abs() < 1e-5);
        assert!(world.body(robot.bodies["base"]).unwrap().is_fixed());
        // The tool is welded on: same body, masses combined.
        assert_eq!(robot.bodies["tool"], arm);
        assert!((world.body(arm).unwrap().mass() - 1.5).abs() < 1e-4);
        assert!(robot.joints.contains_key("hinge"));
        // A node per rigid body, holding the visual.
        let node = robot.nodes["arm"];
        assert_eq!(arena.get(node).unwrap().children.len(), 1);

        let start = world.body(arm).unwrap().rotation();
        let mut most: f32 = 0.0;
        for _ in 0..180 {
            world.step(1.0 / 60.0);
            most = most.max(turned(&world, arm, start));
        }
        assert!(most > 0.4, "it swung: {most}");
        assert!(most < 0.55, "the limit held: {most}");
        world.sync_to_scene(&mut arena);
        let drawn = arena.get(node).unwrap().quaternion;
        assert!((drawn.dot(world.body(arm).unwrap().rotation()).abs() - 1.0).abs() < 1e-5);
    }

    /// A hinge whose child starts turned a quarter about the axis: the limits
    /// are measured from the pose the model is built in, so it does not snap
    /// back a quarter turn into a range of ±10°.
    #[test]
    fn limits_are_measured_from_the_model_pose() {
        let doc = r#"<mujoco><option gravity="0 0 0"/><worldbody>
          <body name="base"><geom type="box" size=".1 .1 .1"/>
            <body name="lid" euler="0 0 90"><joint name="j" axis="0 0 1" range="-10 10"/>
              <geom type="box" size=".5 .05 .05" pos=".5 0 0"/></body></body></worldbody></mujoco>"#;
        let model = parse_mjcf(doc, &NoAssets).unwrap();
        let mut world = World::new();
        world.gravity = Vector3::ZERO;
        let robot = spawn_robot(&model, &mut world, None, &RobotOptions::default());
        let lid = robot.bodies["lid"];
        let start = world.body(lid).unwrap().rotation();
        for _ in 0..60 {
            world.step(1.0 / 60.0);
        }
        assert!(
            turned(&world, lid, start) < 0.05,
            "moved {}",
            turned(&world, lid, start)
        );
    }

    /// Perpendicular joints through one point are one generic joint; others
    /// are chained through a light body. Overlapping parent and child never
    /// collide.
    #[test]
    fn several_joints_on_one_body() {
        let doc = r#"<mujoco><worldbody>
          <body name="pelvis"><geom size=".2"/>
            <body name="hip" pos="0 0 -.1"><joint name="x" axis="1 0 0"/><joint name="y" axis="0 1 0" range="-30 30"/>
              <geom size=".2"/></body>
            <body name="ankle" pos="0 0 -.1"><joint name="a" axis="0 1 0" pos="0 0 .08"/><joint name="b" axis="1 0 .5" pos="0 0 .04"/>
              <geom size=".2"/></body></body></worldbody></mujoco>"#;
        let model = parse_mjcf(doc, &NoAssets).unwrap();
        let mut world = World::new();
        let robot = spawn_robot(&model, &mut world, None, &RobotOptions::default());
        assert_eq!(robot.joints["x"], robot.joints["y"], "one generic joint");
        assert_ne!(robot.joints["a"], robot.joints["b"], "a chain");
        // Three model bodies, plus the chain's link.
        assert_eq!(world.bodies().len(), 4);

        world.gravity = Vector3::ZERO;
        world.step(1.0 / 60.0);
        let (pelvis, hip) = (robot.bodies["pelvis"], robot.bodies["hip"]);
        let touching = world.contacts().iter().any(|m| {
            m.touching
                && [m.key.body_a, m.key.body_b].contains(&pelvis)
                && [m.key.body_a, m.key.body_b].contains(&hip)
        });
        assert!(!touching, "parent and child overlap but do not collide");
        // Siblings that overlap still do.
        let (hip, ankle) = (robot.bodies["hip"], robot.bodies["ankle"]);
        assert!(world.contacts().iter().any(|m| m.touching
            && [m.key.body_a, m.key.body_b].contains(&hip)
            && [m.key.body_a, m.key.body_b].contains(&ankle)));
    }

    /// One hinge about the model's Z on a 1 kg·m² rotor, its child turned a
    /// quarter about the axis at rest (so this engine's angle and the
    /// model's differ by that), with the actuators given; no gravity.
    fn rotor(actuators: &str) -> (World, SpawnedRobot, JointId) {
        let doc = format!(
            r#"<mujoco><option gravity="0 0 0"/><worldbody>
              <body name="base"><geom type="box" size=".1 .1 .1"/>
                <body name="rotor" euler="0 0 90">
                  <joint name="j" axis="0 0 1"/>
                  <inertial pos="0 0 0" mass="1" diaginertia="1 1 1"/>
                </body></body></worldbody>
              <actuator>{actuators}</actuator></mujoco>"#
        );
        let model = parse_mjcf(&doc, &NoAssets).unwrap();
        let mut world = World::new();
        world.gravity = Vector3::ZERO;
        let robot = spawn_robot(&model, &mut world, None, &RobotOptions::default());
        let id = robot.joints["j"];
        (world, robot, id)
    }

    /// A hinge's angle, as its limits read it (`World::joint_angle` needs
    /// the `mechanism` feature).
    fn angle(world: &World, j: JointId) -> f32 {
        let joint = world.joint(j).unwrap();
        let JointKind::Revolute { local_axis_a, .. } = joint.kind else {
            panic!("a hinge")
        };
        crate::joint::axial_angle(
            world.body(joint.body_a).unwrap().rotation(),
            world.body(joint.body_b).unwrap().rotation(),
            local_axis_a,
        )
    }

    fn run(world: &mut World, seconds: f32) {
        for _ in 0..(seconds * 60.0) as usize {
            world.step(1.0 / 60.0);
        }
    }

    #[test]
    fn a_position_servo_drives_its_joint_to_the_control() {
        let (mut world, mut robot, j) =
            rotor(r#"<position name="servo" joint="j" kp="50" kv="10" ctrlrange="-1 1"/>"#);
        let zero = angle(&world, j);
        run(&mut world, 1.0);
        assert!(
            (angle(&world, j) - zero).abs() < 1e-3,
            "held at 0 from the start"
        );

        assert!(robot.set_control(&mut world, "servo", 0.6));
        run(&mut world, 3.0);
        let moved = angle(&world, j) - zero;
        assert!((moved - 0.6).abs() < 0.02, "reached the target: {moved}");

        // Clamped to the control range.
        robot.set_control(&mut world, "servo", 5.0);
        assert_eq!(robot.control("servo"), Some(1.0));
        run(&mut world, 3.0);
        assert!((angle(&world, j) - zero - 1.0).abs() < 0.02);
        assert!(!robot.set_control(&mut world, "nothing", 1.0));
    }

    #[test]
    fn a_velocity_servo_turns_its_joint_at_the_control() {
        let (mut world, mut robot, j) = rotor(r#"<velocity name="v" joint="j" kv="20"/>"#);
        robot.set_control(&mut world, "v", 0.5);
        run(&mut world, 0.5);
        let a = angle(&world, j);
        run(&mut world, 1.0);
        let speed = angle(&world, j) - a;
        assert!((speed - 0.5).abs() < 0.02, "0.5 rad/s: {speed}");
    }

    /// A `motor` pushes with gear · ctrl: on a 1 kg·m² rotor, 2 N·m turns it
    /// θ = ½ · 2 · t² in t seconds. The force range caps the actuator's
    /// force before the gear multiplies it, as MuJoCo's does.
    #[test]
    fn a_motor_applies_gear_times_control() {
        let (mut world, mut robot, j) = rotor(r#"<motor name="m" joint="j" gear="4"/>"#);
        let zero = angle(&world, j);
        robot.set_control(&mut world, "m", 0.5);
        run(&mut world, 1.0);
        let turned = angle(&world, j) - zero;
        assert!((turned - 1.0).abs() < 0.05, "½ · 2 · 1²: {turned}");

        let (mut world, mut robot, j) =
            rotor(r#"<motor name="m" joint="j" gear="4" forcerange="-0.25 0.25"/>"#);
        let zero = angle(&world, j);
        robot.set_control(&mut world, "m", -0.5);
        run(&mut world, 1.0);
        let turned = angle(&world, j) - zero;
        assert!(
            (turned + 0.5).abs() < 0.03,
            "−0.5 capped to −0.25, times 4: −1 N·m: {turned}"
        );
    }

    /// Servos on two perpendicular joints of one body (one generic joint),
    /// one declared along a negative axis: each turns its own axis its own
    /// way.
    #[test]
    fn servos_on_a_generic_joint_turn_each_axis() {
        let doc = r#"<mujoco><option gravity="0 0 0"/><worldbody>
          <body name="base"><geom type="box" size=".1 .1 .1"/>
            <body name="head"><joint name="pan" axis="0 0 1"/><joint name="tilt" axis="0 -1 0"/>
              <inertial pos="0 0 0" mass="1" diaginertia=".1 .1 .1"/></body></body></worldbody>
          <actuator><position name="pan" joint="pan" kp="20" kv="2"/><position name="tilt" joint="tilt" kp="20" kv="2"/></actuator>
          </mujoco>"#;
        let model = parse_mjcf(doc, &NoAssets).unwrap();
        let mut world = World::new();
        world.gravity = Vector3::ZERO;
        let mut robot = spawn_robot(&model, &mut world, None, &RobotOptions::default());
        assert_eq!(robot.joints["pan"], robot.joints["tilt"]);
        let head = robot.bodies["head"];
        let base = world.body(robot.bodies["base"]).unwrap().rotation();
        let start = world.body(head).unwrap().rotation();

        robot.set_control(&mut world, "tilt", 0.3);
        run(&mut world, 3.0);
        // In the model's frame: 0.3 about (0, -1, 0); this world is Y-up.
        let relative = base
            .conjugate()
            .multiply(world.body(head).unwrap().rotation());
        let want = base
            .conjugate()
            .multiply(start)
            .multiply(Quaternion::from_axis_angle(
                Vector3::new(0.0, -1.0, 0.0),
                0.3,
            ));
        assert!(
            relative.dot(want).abs() > 0.9999,
            "{relative:?} vs {want:?}"
        );
    }

    /// A hinge along +Y and a slide along −Y share one line (a cylindrical
    /// joint): the slide's coordinate runs against the generic joint's axis,
    /// and its servo must push the model's way.
    #[test]
    fn a_servo_on_an_axis_declared_backwards() {
        let doc = r#"<mujoco><option gravity="0 0 0"/><worldbody>
          <body name="base"><geom type="box" size=".1 .1 .1"/>
            <body name="sleeve"><joint name="turn" axis="0 1 0"/><joint name="push" type="slide" axis="0 -1 0"/>
              <inertial pos="0 0 0" mass="1" diaginertia=".1 .1 .1"/></body></body></worldbody>
          <actuator><position name="push" joint="push" kp="50" kv="10"/></actuator></mujoco>"#;
        let model = parse_mjcf(doc, &NoAssets).unwrap();
        let mut world = World::new();
        world.gravity = Vector3::ZERO;
        let mut robot = spawn_robot(&model, &mut world, None, &RobotOptions::default());
        assert_eq!(robot.joints["turn"], robot.joints["push"]);
        let sleeve = robot.bodies["sleeve"];
        let start = world.body(sleeve).unwrap().translation();
        robot.set_control(&mut world, "push", 0.2);
        run(&mut world, 3.0);
        // 0.2 along the model's −Y, which this Y-up world calls +Z.
        let moved = world.body(sleeve).unwrap().translation() - start;
        assert!(
            (moved - Vector3::new(0.0, 0.0, 0.2)).length() < 0.01,
            "{moved:?}"
        );
    }

    /// A plain slide: its servo moves the child the model's way, and an
    /// asymmetric range stops it on the right side — this engine's slider
    /// counts the other way round, which only an asymmetric case shows.
    #[test]
    fn a_slide_servo_and_its_limit_go_the_models_way() {
        let doc = r#"<mujoco><option gravity="0 0 0"/><worldbody>
          <body name="base"><geom type="box" size=".1 .1 .1"/>
            <body name="car"><joint name="s" type="slide" axis="1 0 0" range="0 0.1"/>
              <inertial pos="0 0 0" mass="1" diaginertia=".1 .1 .1"/></body></body></worldbody>
          <actuator><position name="p" joint="s" kp="200" kv="20"/></actuator>
          <sensor><jointpos name="x" joint="s"/></sensor></mujoco>"#;
        let model = parse_mjcf(doc, &NoAssets).unwrap();
        let mut world = World::new();
        world.gravity = Vector3::ZERO;
        let mut robot = spawn_robot(&model, &mut world, None, &RobotOptions::default());
        let car = robot.bodies["car"];
        let start = world.body(car).unwrap().translation();

        robot.set_control(&mut world, "p", 0.05);
        run(&mut world, 2.0);
        robot.update_sensors(&world);
        let moved = world.body(car).unwrap().translation() - start;
        assert!(
            (moved - Vector3::new(0.05, 0.0, 0.0)).length() < 2e-3,
            "{moved:?}"
        );
        assert!((robot.sensor("x").unwrap()[0] - 0.05).abs() < 2e-3);

        robot.set_control(&mut world, "p", 0.5);
        run(&mut world, 2.0);
        let moved = world.body(car).unwrap().translation() - start;
        assert!(
            (moved.x - 0.1).abs() < 5e-3,
            "held at the upper limit: {moved:?}"
        );
    }

    /// A slider 1 m out on X from a fixed anchor, a cable between them; no
    /// gravity. `extra` goes in the tendon's attributes, `actuators` and
    /// `sensors` in theirs.
    fn cable(extra: &str, actuators: &str) -> (World, SpawnedRobot) {
        let doc = format!(
            r#"<mujoco><option gravity="0 0 0"/><worldbody><site name="anchor"/>
              <body name="car" pos="1 0 0"><joint name="s" type="slide" axis="1 0 0" damping="2"/>
                <inertial pos="0 0 0" mass="1" diaginertia=".1 .1 .1"/><site name="eye"/></body></worldbody>
              <tendon><spatial name="cable" {extra}><site site="anchor"/><site site="eye"/></spatial></tendon>
              <actuator>{actuators}</actuator>
              <sensor><tendonpos name="len" tendon="cable"/></sensor></mujoco>"#
        );
        let model = parse_mjcf(&doc, &NoAssets).unwrap();
        let mut world = World::new();
        world.gravity = Vector3::ZERO;
        let robot = spawn_robot(&model, &mut world, None, &RobotOptions::default());
        (world, robot)
    }

    /// A tendon spring pulls the cable in to its spring length — and pushes
    /// it out to one longer than it is, as MuJoCo's does and a cable cannot.
    #[test]
    fn a_tendon_spring_pulls_and_pushes() {
        for rest in [0.5f32, 1.5] {
            let (mut world, mut robot) =
                cable(&format!(r#"stiffness="40" springlength="{rest}""#), "");
            assert_eq!(robot.tendons["cable"].len(), 1);
            run(&mut world, 4.0);
            robot.update_sensors(&world);
            let len = robot.sensor("len").unwrap()[0];
            assert!((len - rest).abs() < 0.01, "rest {rest}: {len}");
        }
    }

    /// A motor on a tendon pushes along it (positive lengthens, as in
    /// MuJoCo): 2 N on 1 kg, from rest; and a range stops it.
    #[test]
    fn a_tendon_motor_and_range() {
        let (mut world, mut robot) = cable("", r#"<motor name="m" tendon="cable"/>"#);
        robot.set_control(&mut world, "m", 2.0);
        let car = robot.bodies["car"];
        let start = world.body(car).unwrap().translation().x;
        run(&mut world, 0.5);
        let moved = world.body(car).unwrap().translation().x - start;
        assert!(moved > 0.15, "pushed outward: {moved}");

        let (mut world, mut robot) =
            cable(r#"range="0 1.2""#, r#"<motor name="m" tendon="cable"/>"#);
        robot.set_control(&mut world, "m", 2.0);
        run(&mut world, 2.0);
        robot.update_sensors(&world);
        let len = robot.sensor("len").unwrap()[0];
        assert!((len - 1.2).abs() < 0.02, "held at the range's end: {len}");
    }

    /// A fixed tendon of a turned hinge and a slide (two joints whose
    /// coordinates this engine counts with an offset and the other way round)
    /// keeps `q_hinge + q_slide` in its range: driving the hinge drags the
    /// slide back. A position servo on the tendon then sets the sum.
    #[test]
    fn a_fixed_tendon_couples_its_joints() {
        let doc = r#"<mujoco><option gravity="0 0 0"/><worldbody>
          <body name="base"><geom type="box" size=".1 .1 .1"/>
            <body name="rotor" euler="0 0 90"><joint name="h" axis="0 0 1"/>
              <inertial pos="0 0 0" mass="1" diaginertia="1 1 1"/></body>
            <body name="car"><joint name="s" type="slide" axis="1 0 0" damping="5"/>
              <inertial pos="0 0 0" mass="1" diaginertia=".1 .1 .1"/></body></body></worldbody>
          <tendon><fixed name="sum" range="-0.2 0.2"><joint joint="h" coef="1"/><joint joint="s" coef="1"/></fixed></tendon>
          <actuator><velocity name="spin" joint="h" kv="50" forcerange="-100 100"/><position name="set" tendon="sum" kp="0"/></actuator>
          <sensor><jointpos name="h" joint="h"/><jointpos name="s" joint="s"/><tendonpos name="sum" tendon="sum"/></sensor></mujoco>"#;
        let model = parse_mjcf(doc, &NoAssets).unwrap();
        let mut world = World::new();
        world.gravity = Vector3::ZERO;
        let mut robot = spawn_robot(&model, &mut world, None, &RobotOptions::default());
        robot.set_control(&mut world, "spin", 1.0);
        for _ in 0..60 {
            world.step(1.0 / 60.0);
            robot.update_sensors(&world);
            let sum = robot.sensor("sum").unwrap()[0];
            assert!(sum < 0.2 + 0.03, "within the range: {sum}");
        }
        let r = |n: &str| robot.sensor(n).unwrap()[0];
        assert!(
            r("h") > 0.6 && r("s") < -0.4,
            "the hinge dragged the slide back: {} {}",
            r("h"),
            r("s")
        );
        assert!((r("sum") - (r("h") + r("s"))).abs() < 1e-5);
    }

    /// A position servo on a fixed tendon `2·q` (a turned hinge, so with an
    /// offset) sets the tendon, and so the joint to half the control.
    #[test]
    fn a_tendon_servo_sets_its_length() {
        let doc = r#"<mujoco><option gravity="0 0 0"/><worldbody>
          <body name="base"><geom type="box" size=".1 .1 .1"/>
            <body name="rotor" euler="0 0 90"><joint name="h" axis="0 0 1"/>
              <inertial pos="0 0 0" mass="1" diaginertia="1 1 1"/></body></body></worldbody>
          <tendon><fixed name="twice"><joint joint="h" coef="2"/></fixed></tendon>
          <actuator><position name="set" tendon="twice" kp="20" kv="5"/></actuator>
          <sensor><jointpos name="q" joint="h"/><actuatorpos name="len" actuator="set"/></sensor></mujoco>"#;
        let model = parse_mjcf(doc, &NoAssets).unwrap();
        let mut world = World::new();
        world.gravity = Vector3::ZERO;
        let mut robot = spawn_robot(&model, &mut world, None, &RobotOptions::default());
        robot.set_control(&mut world, "set", 0.3);
        run(&mut world, 4.0);
        robot.update_sensors(&world);
        let q = robot.sensor("q").unwrap()[0];
        assert!((q - 0.15).abs() < 0.005, "half the control: {q}");
        assert!(
            (robot.sensor("len").unwrap()[0] - 0.3).abs() < 0.01,
            "the actuator reads its tendon"
        );
    }

    /// Dry joint friction holds a pendulum held out level against a gravity
    /// torque weaker than it (1 kg at 0.5 m: 4.9 N·m) and lets one stronger
    /// slip. Held, it settles in the first steps — the friction starts with no
    /// warm start — and then does not move at all.
    #[test]
    fn joint_friction_holds_or_slips() {
        for (friction, holds) in [(6.0f32, true), (3.0, false)] {
            let doc = format!(
                r#"<mujoco><worldbody><body name="base"><geom type="box" size=".1 .1 .1"/>
                  <body name="arm"><joint name="j" axis="0 1 0" frictionloss="{friction}"/>
                    <inertial pos=".5 0 0" mass="1" diaginertia=".01 .01 .01"/></body></body></worldbody>
                  <sensor><jointpos name="q" joint="j"/></sensor></mujoco>"#
            );
            let model = parse_mjcf(&doc, &NoAssets).unwrap();
            assert!(!model.warnings.iter().any(|w| w.contains("friction")));
            let mut world = World::new();
            let mut robot = spawn_robot(&model, &mut world, None, &RobotOptions::default());
            run(&mut world, 0.5);
            robot.update_sensors(&world);
            let settled = robot.sensor("q").unwrap()[0];
            run(&mut world, 1.0);
            robot.update_sensors(&world);
            let q = robot.sensor("q").unwrap()[0];
            if holds {
                assert!(settled.abs() < 0.05, "settled near level: {settled}");
                assert!((q - settled).abs() < 1e-3, "then held: {settled} → {q}");
            } else {
                assert!(
                    q - settled > 0.2,
                    "slipped and kept swinging: {settled} → {q}"
                );
            }
        }
    }

    /// A tendon's friction holds against a weaker motor along it and slips
    /// under a stronger; a velocity actuator on a tendon drives its rate.
    #[test]
    fn tendon_friction_and_velocity() {
        for (push, moves) in [(1.0f32, false), (3.0, true)] {
            let (mut world, mut robot) =
                cable(r#"frictionloss="2""#, r#"<motor name="m" tendon="cable"/>"#);
            robot.set_control(&mut world, "m", push);
            run(&mut world, 1.0);
            robot.update_sensors(&world);
            let len = robot.sensor("len").unwrap()[0];
            assert_eq!(len > 1.05, moves, "push {push}: {len}");
        }

        let (mut world, mut robot) = cable("", r#"<velocity name="v" tendon="cable" kv="50"/>"#);
        robot.set_control(&mut world, "v", 0.4);
        run(&mut world, 0.5);
        robot.update_sensors(&world);
        let a = robot.sensor("len").unwrap()[0];
        run(&mut world, 1.0);
        robot.update_sensors(&world);
        let rate = robot.sensor("len").unwrap()[0] - a;
        assert!((rate - 0.4).abs() < 0.01, "0.4 m/s: {rate}");
    }

    /// An inertia given in a turned frame is kept whole: principal moments
    /// (1, 4, 4) turned 45° about Z are, in the body's frame, Ixx = Iyy = 2.5,
    /// Izz = 4 and Ixy = −1.5 — not their diagonal.
    #[test]
    fn a_turned_inertia_is_kept_whole() {
        let doc = r#"<mujoco><worldbody><body name="rod" pos="0 0 1"><freejoint/>
          <inertial pos="0 0 0" mass="2" diaginertia="1 4 4" euler="0 0 45"/></body></worldbody></mujoco>"#;
        let model = parse_mjcf(doc, &NoAssets).unwrap();
        let mut world = World::new();
        let robot = spawn_robot(&model, &mut world, None, &RobotOptions::default());
        assert!(robot.warnings.is_empty(), "{:?}", robot.warnings);
        let body = world.body(robot.bodies["rod"]).unwrap();
        let inertia = body.world_inv_inertia().inverse();
        let base = RobotOptions::default().base.rotation;
        let want = [[2.5f32, -1.5, 0.0], [-1.5, 2.5, 0.0], [0.0, 0.0, 4.0]];
        for (k, row) in want.iter().enumerate() {
            let e = [
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
            ][k];
            let got = inertia.mul_vec(e.apply_quaternion(base));
            let expect = Vector3::new(row[0], row[1], row[2]).apply_quaternion(base);
            assert!(
                (got - expect).length() < 1e-3,
                "column {k}: {got:?} vs {expect:?}"
            );
        }
    }

    /// A free body connected to the world at a point off its centre swings
    /// about that point, which stays put; welded, it does not fall at all.
    #[test]
    fn connect_and_weld() {
        let doc = |eq: &str| {
            format!(
                r#"<mujoco><worldbody><body name="b" pos="0 0 1"><freejoint/>
                  <inertial pos="0 0 0" mass="1" diaginertia=".01 .01 .01"/></body></worldbody>
                  <equality>{eq}</equality></mujoco>"#
            )
        };
        let base = RobotOptions::default().base;
        let pivot_model = Vector3::new(0.5, 0.0, 1.0);
        let pivot = base.transform_point(pivot_model);

        let model =
            parse_mjcf(&doc(r#"<connect body1="b" anchor="0.5 0 0"/>"#), &NoAssets).unwrap();
        let mut world = World::new();
        let robot = spawn_robot(&model, &mut world, None, &RobotOptions::default());
        let b = robot.bodies["b"];
        let local = world
            .body(b)
            .unwrap()
            .position
            .inverse_transform_point(pivot);
        run(&mut world, 1.0);
        let body = world.body(b).unwrap();
        assert!(
            (body.position.transform_point(local) - pivot).length() < 5e-3,
            "the point stays"
        );
        let centre = body.translation();
        assert!(
            (centre - pivot).length() - 0.5 < 5e-3,
            "on its 0.5 m circle: {centre:?}"
        );
        assert!(
            (centre - base.transform_point(Vector3::new(0.0, 0.0, 1.0))).length() > 0.3,
            "it swung: {centre:?}"
        );

        let model = parse_mjcf(&doc(r#"<weld body1="b"/>"#), &NoAssets).unwrap();
        let mut world = World::new();
        let robot = spawn_robot(&model, &mut world, None, &RobotOptions::default());
        let b = robot.bodies["b"];
        let start = world.body(b).unwrap().translation();
        run(&mut world, 1.0);
        assert!(
            (world.body(b).unwrap().translation() - start).length() < 1e-3,
            "welded in place"
        );
    }

    /// An inactive weld lets the body fall until switched on.
    #[test]
    fn an_equality_switched_on() {
        let doc = r#"<mujoco><worldbody><body name="b" pos="0 0 1"><freejoint/>
          <inertial pos="0 0 0" mass="1" diaginertia=".01 .01 .01"/></body></worldbody>
          <equality><weld name="hold" body1="b" active="false"/></equality></mujoco>"#;
        let model = parse_mjcf(doc, &NoAssets).unwrap();
        let mut world = World::new();
        let robot = spawn_robot(&model, &mut world, None, &RobotOptions::default());
        let b = robot.bodies["b"];
        run(&mut world, 0.2);
        assert!(
            world.body(b).unwrap().linear_velocity.length() > 1.0,
            "falling"
        );
        assert!(robot.set_equality_active(&mut world, "hold", true));
        assert!(!robot.set_equality_active(&mut world, "nothing", true));
        run(&mut world, 1.0);
        assert!(
            world.body(b).unwrap().linear_velocity.length() < 0.05,
            "held"
        );
    }

    /// Joint and tendon equalities couple coordinates: `q₁ = 0.5 + 2·q₂`, and
    /// two fixed tendons held opposite.
    #[test]
    fn joint_and_tendon_equalities() {
        let doc = |eq: &str, tendons: &str| {
            format!(
                r#"<mujoco><option gravity="0 0 0"/><worldbody><body name="base"><geom type="box" size=".1 .1 .1"/>
                  <body name="r1"><joint name="j1" axis="0 0 1"/><inertial pos="0 0 0" mass="1" diaginertia="1 1 1"/></body>
                  <body name="r2" pos="2 0 0"><joint name="j2" axis="0 0 1"/><inertial pos="0 0 0" mass="1" diaginertia="1 1 1"/></body>
                  </body></worldbody>
                  <tendon>{tendons}</tendon><equality>{eq}</equality>
                  <actuator><position name="p" joint="j2" kp="100" kv="20"/></actuator>
                  <sensor><jointpos name="q1" joint="j1"/><jointpos name="q2" joint="j2"/></sensor></mujoco>"#
            )
        };
        let check = |xml: String, want: f32| {
            let model = parse_mjcf(&xml, &NoAssets).unwrap();
            let mut world = World::new();
            world.gravity = Vector3::ZERO;
            let mut robot = spawn_robot(&model, &mut world, None, &RobotOptions::default());
            assert!(robot.warnings.is_empty(), "{:?}", robot.warnings);
            robot.set_control(&mut world, "p", 0.2);
            run(&mut world, 4.0);
            robot.update_sensors(&world);
            let (q1, q2) = (
                robot.sensor("q1").unwrap()[0],
                robot.sensor("q2").unwrap()[0],
            );
            assert!((q2 - 0.2).abs() < 0.01, "{q2}");
            assert!((q1 - want).abs() < 0.01, "q1 {q1}, want {want}");
        };
        check(
            doc(r#"<joint joint1="j1" joint2="j2" polycoef="0.5 2"/>"#, ""),
            0.9,
        );
        check(
            doc(
                r#"<tendon tendon1="a" tendon2="b" polycoef="0 -1"/>"#,
                r#"<fixed name="a"><joint joint="j1" coef="1"/></fixed><fixed name="b"><joint joint="j2" coef="1"/></fixed>"#,
            ),
            -0.2,
        );
    }

    /// A keyframe puts every kind of joint where it says, at the speed it
    /// says: read back by the sensors, and moving on from there.
    #[test]
    fn a_keyframe_places_every_joint() {
        let doc = r#"<mujoco><option gravity="0 0 0"/><worldbody>
          <body name="base"><geom type="box" size=".1 .1 .1"/>
            <body name="rotor" euler="0 0 90"><joint name="h" axis="0 0 1"/>
              <inertial pos="0 0 0" mass="1" diaginertia="1 1 1"/></body>
            <body name="car" pos="0 2 0"><joint name="s" type="slide" axis="1 0 0" ref="0.1"/>
              <inertial pos="0 0 0" mass="1" diaginertia=".1 .1 .1"/></body>
            <body name="knob" pos="0 -2 0"><joint name="ball" type="ball"/>
              <inertial pos="0 0 0" mass="1" diaginertia=".1 .1 .1"/></body>
            <body name="foot" pos="0 0 -2"><joint name="a" axis="0 1 0" pos="0 0 .1"/><joint name="b" axis="1 0 .5" pos="0 0 .05"/>
              <inertial pos="0 0 0" mass="1" diaginertia=".1 .1 .1"/></body></body>
          <body name="free" pos="5 5 5"><freejoint/><inertial pos="0 0 0" mass="1" diaginertia=".1 .1 .1"/></body></worldbody>
          <actuator><position name="servo" joint="s" kp="0"/></actuator>
          <keyframe><key name="pose" time="3" ctrl="0.25"
            qpos="0.7  0.4  0.7071068 0 0 0.7071068  0.3 -0.2  1 2 3 1 0 0 0"
            qvel="1.5  0    0 0 0                    0 0      0.5 0 0 0 0 2"/></keyframe>
          <sensor><jointpos name="h" joint="h"/><jointvel name="hd" joint="h"/><jointpos name="s" joint="s"/>
            <ballquat name="ball" joint="ball"/><jointpos name="a" joint="a"/><jointpos name="b" joint="b"/>
            <framepos name="fp" objtype="xbody" objname="free"/><framelinvel name="fv" objtype="xbody" objname="free"/>
            <frameangvel name="fw" objtype="xbody" objname="free"/></sensor></mujoco>"#;
        let model = parse_mjcf(doc, &NoAssets).unwrap();
        let mut world = World::new();
        world.gravity = Vector3::ZERO;
        let mut robot = spawn_robot(&model, &mut world, None, &RobotOptions::default());
        assert!(!robot.reset_to_keyframe(&mut world, "nothing"));
        assert!(robot.reset_to_keyframe(&mut world, "pose"));
        robot.update_sensors(&world);
        let r = |n: &str| robot.sensor(n).unwrap().to_vec();
        let near = |a: &[f32], b: &[f32]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-4);
        assert!(
            near(&r("h"), &[0.7]) && near(&r("hd"), &[1.5]),
            "{:?} {:?}",
            r("h"),
            r("hd")
        );
        assert!(near(&r("s"), &[0.4]), "{:?}", r("s"));
        assert!(
            near(
                &r("ball"),
                &[
                    std::f32::consts::FRAC_1_SQRT_2,
                    0.0,
                    0.0,
                    std::f32::consts::FRAC_1_SQRT_2
                ]
            ),
            "{:?}",
            r("ball")
        );
        assert!(
            near(&r("a"), &[0.3]) && near(&r("b"), &[-0.2]),
            "a chain: {:?} {:?}",
            r("a"),
            r("b")
        );
        assert!(
            near(&r("fp"), &[1.0, 2.0, 3.0])
                && near(&r("fv"), &[0.5, 0.0, 0.0])
                && near(&r("fw"), &[0.0, 0.0, 2.0])
        );
        assert_eq!(robot.control("servo"), Some(0.25));
        assert!((world.time() - 3.0).abs() < 1e-9);

        // And it moves on from there: nothing fights the state it was put in.
        world.step_fixed();
        robot.update_sensors(&world);
        let r = |n: &str| robot.sensor(n).unwrap().to_vec();
        assert!(
            (r("h")[0] - (0.7 + 1.5 * world.timestep)).abs() < 1e-3,
            "{:?}",
            r("h")
        );
        assert!(near(&r("a"), &[0.3]) && near(&r("b"), &[-0.2]));
    }

    /// A position servo's force range caps it: 1 N·m on a 1 kg·m² rotor
    /// turns it ½·t² toward a far target, where uncapped it would be there.
    #[test]
    fn a_servo_force_range_caps_it() {
        let (mut world, mut robot, j) =
            rotor(r#"<position name="p" joint="j" kp="100" kv="20" forcerange="-1 1"/>"#);
        let zero = angle(&world, j);
        robot.set_control(&mut world, "p", 1.0);
        run(&mut world, 0.5);
        let turned = angle(&world, j) - zero;
        assert!((turned - 0.125).abs() < 0.01, "½·1·0.5²: {turned}");
        assert!(robot.warnings.is_empty(), "{:?}", robot.warnings);
    }

    /// A ball joint's cone: an arm starting level on a ball joint falls, and
    /// is stopped 30° from where it started. Hitting the stop, the cone and
    /// the joint's own constraint share the arm, and at the default 8
    /// iterations the solve lets it past by a degree or two before holding it
    /// exactly — as a joint limit hit at speed does.
    #[test]
    fn a_ball_joint_cone() {
        let doc = r#"<mujoco><worldbody><body name="base"><geom type="box" size=".1 .1 .1"/>
          <body name="arm"><joint name="b" type="ball" range="0 30"/>
            <inertial pos=".5 0 0" mass="1" diaginertia=".01 .01 .01"/></body></body></worldbody></mujoco>"#;
        let model = parse_mjcf(doc, &NoAssets).unwrap();
        assert!(model.warnings.is_empty(), "{:?}", model.warnings);
        let mut world = World::new();
        let robot = spawn_robot(&model, &mut world, None, &RobotOptions::default());
        let arm = robot.bodies["arm"];
        let start = world.body(arm).unwrap().rotation();
        let mut most: f32 = 0.0;
        for _ in 0..120 {
            world.step(1.0 / 60.0);
            most = most.max(turned(&world, arm, start));
        }
        let cone = 30f32.to_radians();
        let settled = turned(&world, arm, start);
        assert!(
            (settled - cone).abs() < 0.2f32.to_radians(),
            "held at 30°: {}°",
            settled.to_degrees()
        );
        assert!(
            most < cone + 2f32.to_radians(),
            "past it by at most 2°: {}°",
            most.to_degrees()
        );
    }

    /// The model's gravity becomes the world's when asked.
    #[test]
    fn the_models_gravity_on_request() {
        let model = parse_mjcf(
            r#"<mujoco><option gravity="0 0 -3"/><worldbody/></mujoco>"#,
            &NoAssets,
        )
        .unwrap();
        let mut world = World::new();
        let options = RobotOptions {
            use_model_gravity: true,
            ..Default::default()
        };
        spawn_robot(&model, &mut world, None, &options);
        assert!((world.gravity - Vector3::new(0.0, -3.0, 0.0)).length() < 1e-5);
    }

    /// A root with no joint is bolted down, unless the base floats.
    #[test]
    fn floating_base() {
        let doc = r#"<robot name="r"><link name="base"><collision><geometry><sphere radius="0.1"/></geometry></collision></link></robot>"#;
        let model = parse_urdf(doc, &NoAssets).unwrap();
        let mut world = World::new();
        let fixed = spawn_robot(&model, &mut world, None, &RobotOptions::default());
        assert!(world.body(fixed.bodies["base"]).unwrap().is_fixed());
        let options = RobotOptions {
            floating_base: true,
            ..Default::default()
        };
        let free = spawn_robot(&model, &mut world, None, &options);
        assert!(world.body(free.bodies["base"]).unwrap().is_dynamic());
    }

    /// The model's gravity comes back in the world's frame; the world's is
    /// left alone.
    #[test]
    fn gravity_is_reported_not_applied() {
        let model = parse_mjcf(
            r#"<mujoco><option gravity="0 0 -3"/><worldbody/></mujoco>"#,
            &NoAssets,
        )
        .unwrap();
        let mut world = World::new();
        let before = world.gravity;
        let robot = spawn_robot(&model, &mut world, None, &RobotOptions::default());
        assert!((robot.gravity.unwrap() - Vector3::new(0.0, -3.0, 0.0)).length() < 1e-5);
        assert_eq!(world.gravity, before);
    }

    /// An MJCF height field is ground the way MuJoCo lays it out: rows run
    /// along the model's +Y. A ramp rising 1 m over 4 m toward +Y: a ray
    /// finds it 0.25 m up at y = −1, and a ball rests on it there, then rolls
    /// toward −Y. One on a moving body is refused.
    #[test]
    fn height_field_ground() {
        let model = parse_mjcf(
            r#"<mujoco><asset><hfield name="ramp" nrow="5" ncol="2" elevation="4 4 3 3 2 2 1 1 0 0" size="2 2 1 .1"/></asset>
              <worldbody><geom name="ground" type="hfield" hfield="ramp"/>
                <body name="ball" pos="0 1 1.2"><freejoint/><geom size=".1"/></body>
                <body name="cart" pos="5 0 1"><freejoint/><geom size=".1"/><geom type="hfield" hfield="ramp"/></body></worldbody></mujoco>"#,
            &NoAssets,
        )
        .unwrap();
        let mut world = World::new();
        let robot = spawn_robot(&model, &mut world, None, &RobotOptions::default());
        assert!(
            robot.warnings.iter().any(|w| w.contains("moving body")),
            "{:?}",
            robot.warnings
        );
        // The model's (x, y, z) is this world's (x, z, −y).
        let ray =
            threers::math::Ray::new(Vector3::new(0.0, 10.0, 1.0), Vector3::new(0.0, -1.0, 0.0));
        let hit = world
            .raycast(&ray, 100.0, crate::query::QueryFilter::default())
            .unwrap();
        assert!((hit.point.y - 0.25).abs() < 1e-3, "{hit:?}");
        let ball = robot.bodies["ball"];
        let lift = 0.1 / (0.25f32).atan().cos();
        // Never into the surface under it, at any step.
        let mut deepest = f32::INFINITY;
        for _ in 0..60 {
            world.step_fixed();
            let p = world.body(ball).unwrap().translation();
            deepest = deepest.min(p.y - (-p.z + 2.0) / 4.0 - lift);
        }
        let p = world.body(ball).unwrap().translation();
        let model_y = -p.z;
        let surface = (model_y + 2.0) / 4.0;
        assert!((p.y - surface - lift).abs() < 0.02, "{p:?} over {surface}");
        assert!(model_y < 0.95, "rolled toward −Y: {model_y}");
        assert!(deepest > -0.01, "never through: {deepest}");
    }
}
