//! Actuators evaluated each step: MuJoCo's general model (`force = gain ·
//! input + bias`, with activation dynamics — muscles, cylinders, filtered
//! and integrating servos, dampers) and the actuators on sites and bodies,
//! whose forces are recomputed as the robot moves. Step a robot that has
//! any through [`SpawnedRobot::step`] (or [`SpawnedRobot::step_fixed`]), so
//! their forces are applied and their activations advanced every step.
//!
//! Motors, position and velocity servos on joints and tendons need none of
//! this: they are the joints' and tendons' own motors and springs, solved
//! implicitly by the world.

use super::sensors::joint_state;
use super::SpawnedRobot;
use crate::body::BodyId;
use crate::tendon::{joint_coordinate, TendonKind};
use crate::world::World;
use threers::loaders::robot::{
    ActuatorBias, ActuatorDynamics, ActuatorGain, ActuatorKind, ActuatorTarget, MuscleParams,
    RobotActuator,
};
use threers::math::Vector3;

/// What a stepped actuator needs beyond its spec.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(super) struct Stepped {
    /// The actuator length's range, a muscle's scale.
    length_range: (f32, f32),
    /// `‖M⁻¹ · moment‖`, approximated — what a muscle's force scales by.
    acc0: f32,
}

/// Whether an actuator is evaluated each step rather than solved by the
/// world as a joint's or tendon's motor and spring.
pub(super) fn is_stepped(spec: &RobotActuator) -> bool {
    matches!(spec.kind, ActuatorKind::General(_))
        || matches!(
            spec.target,
            ActuatorTarget::Site { .. } | ActuatorTarget::Body(_)
        )
}

impl SpawnedRobot {
    /// Work out each stepped actuator's length range and `acc0`, once the
    /// world holds the robot.
    pub(super) fn prepare_actuation(&mut self, world: &mut World) {
        self.act = vec![0.0; self.actuators.len()];
        self.forces = vec![0.0; self.actuators.len()];
        self.stepped = vec![None; self.actuators.len()];
        for k in 0..self.actuators.len() {
            let spec = self.actuators[k].spec.clone();
            if !is_stepped(&spec) {
                continue;
            }
            let muscle_params = match &spec.kind {
                ActuatorKind::General(g) => match (g.gain, g.bias) {
                    (ActuatorGain::Muscle(p), _) | (_, ActuatorBias::Muscle(p)) => Some(p),
                    _ => None,
                },
                _ => None,
            };
            let muscle = muscle_params.is_some();
            // Only a muscle without a force of its own scales by acc0.
            let needs_acc0 = muscle_params.is_some_and(|p| p.force < 0.0);
            let explicit = match &spec.kind {
                ActuatorKind::General(g) => g.length_range,
                _ => None,
            };
            let derived = self
                .derived_length_range(&spec)
                .or_else(|| self.sampled_length_range(world, &spec));
            let length_range = match (explicit, derived) {
                (Some(r), _) | (None, Some(r)) => r,
                (None, None) => {
                    let (len, _) = self.actuator_length(world, k).unwrap_or((0.0, 0.0));
                    if muscle {
                        self.warn(format!(
                            "robot: muscle {:?} drives nothing with a range; its length range is taken as its length ± 0.5",
                            spec.name
                        ));
                    }
                    (len - 0.5, len + 0.5)
                }
            };
            let acc0 = match self.acc0(world, &spec) {
                Some(a) => a,
                None => {
                    if needs_acc0 {
                        self.warn(format!(
                            "robot: muscle {:?}'s acc0 is taken as 1 (set its force to avoid it)",
                            spec.name
                        ));
                    }
                    1.0
                }
            };
            self.stepped[k] = Some(Stepped { length_range, acc0 });
        }
    }

    fn warn(&mut self, line: String) {
        if !self.warnings.contains(&line) {
            self.warnings.push(line);
        }
    }

    /// The actuator length's range from what it drives: gear times a limited
    /// joint's range, or a tendon's (or its joints').
    fn derived_length_range(&self, spec: &RobotActuator) -> Option<(f32, f32)> {
        let scaled = |(lo, hi): (f32, f32)| {
            let (a, b) = (spec.gear * lo, spec.gear * hi);
            (a.min(b), a.max(b))
        };
        match &spec.target {
            ActuatorTarget::Joint(j) => self.frames.joint_range(j).map(scaled),
            ActuatorTarget::Tendon(t) => self.frames.tendon_range(t).map(scaled).or_else(|| {
                let terms = self.fixed_terms(t)?;
                let (mut lo, mut hi) = (0.0, 0.0);
                for (j, c) in terms {
                    let (a, b) = self.frames.joint_range(j)?;
                    lo += (c * a).min(c * b);
                    hi += (c * a).max(c * b);
                }
                Some(scaled((lo, hi)))
            }),
            _ => None,
        }
    }

    /// A spatial tendon's length range, found as MuJoCo finds it — by
    /// moving the joints that change it through their ranges — on a grid of
    /// those joints' configurations, the world put back after.
    fn sampled_length_range(
        &mut self,
        world: &mut World,
        spec: &RobotActuator,
    ) -> Option<(f32, f32)> {
        let ActuatorTarget::Tendon(t) = &spec.target else {
            return None;
        };
        let joints: Vec<(String, (f32, f32))> = self
            .spatial_tendon_joints(t)
            .into_iter()
            .filter_map(|j| {
                let r = self.frames.joint_range(&j)?;
                Some((j, r))
            })
            .collect();
        if joints.is_empty() {
            return None;
        }
        // At most a few thousand configurations, however many joints.
        let per = ((4000f32).powf(1.0 / joints.len() as f32) as usize).clamp(2, 21);
        let (reference, at) = self.state.reference_qpos();
        let saved = world.snapshot();
        let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
        let total = per.pow(joints.len() as u32);
        for n in 0..total {
            let mut qpos = reference.clone();
            let mut rest = n;
            for (j, (a, b)) in &joints {
                let i = rest % per;
                rest /= per;
                if let Some(&k) = at.get(j) {
                    qpos[k] = a + (b - a) * i as f32 / (per - 1) as f32;
                }
            }
            self.set_state(world, &qpos, &[]);
            if let Some((len, _)) = self.tendon_state(world, t) {
                lo = lo.min(len);
                hi = hi.max(len);
            }
        }
        world.restore(&saved);
        self.forget_motion();
        let (a, b) = (spec.gear * lo, spec.gear * hi);
        (lo < hi).then(|| (a.min(b), a.max(b)))
    }

    /// The inverse of a joint's composite inertia — what the joint moves,
    /// about its axis (or its mass, for a slide).
    fn joint_inverse_inertia(&self, world: &World, j: &str) -> Option<f32> {
        let per_joint = |j: &str| -> Option<f32> {
            let d = self.drives.get(j)?;
            let (_, jac) = joint_coordinate(
                world.joints(),
                world.bodies(),
                d.joint,
                super::sensors::coordinate_of(d.slot),
            )?;
            // The child side of the Jacobian: its direction is the axis.
            let (_, lin, ang) = jac[1];
            let joint = world.joint(d.joint)?;
            let point = world
                .body(joint.body_b)?
                .position
                .transform_point(joint.local_anchor_b);
            let mut inertia = 0.0;
            for id in self.frames.bodies_moved_by(j) {
                let b = world.body(id)?;
                if !b.is_dynamic() {
                    continue;
                }
                if ang.length() > 0.0 {
                    let axis = ang.normalize();
                    let i = b.world_inv_inertia().inverse();
                    let r = b.world_center_of_mass() - point;
                    inertia += axis.dot(i.mul_vec(axis)) + b.mass() * axis.cross(r).length_sq();
                } else if lin.length() > 0.0 {
                    inertia += b.mass();
                }
            }
            (inertia > 0.0).then(|| 1.0 / inertia)
        };
        per_joint(j)
    }

    /// `‖M⁻¹ · moment‖`: the gear times each joint's moment arm over its
    /// composite inertia — the diagonal of the generalized mass matrix,
    /// without its coupling. A fixed tendon's moment arms are its
    /// coefficients; a spatial tendon's are found by moving each joint a
    /// hair, the world put back after.
    fn acc0(&mut self, world: &mut World, spec: &RobotActuator) -> Option<f32> {
        let arms: Vec<(String, f32)> = match &spec.target {
            ActuatorTarget::Joint(j) => vec![(j.clone(), 1.0)],
            ActuatorTarget::Tendon(t) => match self.fixed_terms(t) {
                Some(terms) => terms.to_vec(),
                None => {
                    let joints = self.spatial_tendon_joints(t);
                    if joints.is_empty() {
                        return None;
                    }
                    let (reference, at) = self.state.reference_qpos();
                    let saved = world.snapshot();
                    let h = 1e-3;
                    let mut arms = Vec::new();
                    for j in joints {
                        let Some(&k) = at.get(&j) else { continue };
                        let mut length = |dq: f32| {
                            let mut qpos = reference.clone();
                            qpos[k] += dq;
                            self.set_state(world, &qpos, &[]);
                            self.tendon_state(world, t).map(|(l, _)| l)
                        };
                        if let (Some(up), Some(down)) = (length(h), length(-h)) {
                            arms.push((j, (up - down) / (2.0 * h)));
                        }
                    }
                    world.restore(&saved);
                    self.forget_motion();
                    arms
                }
            },
            _ => return None,
        };
        let mut sum = 0.0;
        for (j, arm) in &arms {
            let w = self.joint_inverse_inertia(world, j)?;
            sum += (spec.gear * arm * w).powi(2);
        }
        (sum > 0.0).then(|| sum.sqrt())
    }

    /// An actuator's length and velocity: gear times its joint's or
    /// tendon's coordinate; for a site, its wrench direction's travel
    /// relative to the reference site (zero length without one, as in
    /// MuJoCo).
    pub(super) fn actuator_length(&self, world: &World, k: usize) -> Option<(f32, f32)> {
        let spec = &self.actuators[k].spec;
        match &spec.target {
            ActuatorTarget::Joint(j) => {
                let (q, qd) = joint_state(world, self.drives.get(j)?)?;
                Some((spec.gear * q, spec.gear * qd))
            }
            ActuatorTarget::JointInParent(_) | ActuatorTarget::SliderCrank { .. } => None,
            ActuatorTarget::Tendon(t) => {
                let (l, v) = self.tendon_state(world, t)?;
                Some((spec.gear * l, spec.gear * v))
            }
            ActuatorTarget::Site {
                site,
                refsite,
                gear,
            } => {
                let (id, local) = self.frames.site(site)?;
                let body = world.body(id)?;
                let at = threers::loaders::robot::Pose::new(body.translation(), body.rotation())
                    .compose(&local);
                let (lin, ang) = (
                    Vector3::new(gear[0], gear[1], gear[2]),
                    Vector3::new(gear[3], gear[4], gear[5]),
                );
                let velocity = body.velocity_at_point(at.position);
                match refsite {
                    None => {
                        let into = at.rotation.conjugate();
                        let v = lin.dot(velocity.apply_quaternion(into))
                            + ang.dot(body.angular_velocity.apply_quaternion(into));
                        Some((0.0, v))
                    }
                    Some(r) => {
                        let (rid, rlocal) = self.frames.site(r)?;
                        let rb = world.body(rid)?;
                        let rf =
                            threers::loaders::robot::Pose::new(rb.translation(), rb.rotation())
                                .compose(&rlocal);
                        let into = rf.rotation.conjugate();
                        let offset = (at.position - rf.position).apply_quaternion(into);
                        let turn = into.multiply(at.rotation).normalize();
                        let (s, w) = if turn.w < 0.0 {
                            (-1.0, -turn.w)
                        } else {
                            (1.0, turn.w)
                        };
                        let axis = Vector3::new(turn.x, turn.y, turn.z) * s;
                        let angle = 2.0 * axis.length().atan2(w);
                        let rotvec = if axis.length() > 0.0 {
                            axis.normalize() * angle
                        } else {
                            Vector3::ZERO
                        };
                        let rel_v =
                            (velocity - rb.velocity_at_point(at.position)).apply_quaternion(into);
                        let rel_w =
                            (body.angular_velocity - rb.angular_velocity).apply_quaternion(into);
                        Some((
                            lin.dot(offset) + ang.dot(rotvec),
                            lin.dot(rel_v) + ang.dot(rel_w),
                        ))
                    }
                }
            }
            ActuatorTarget::Body(_) => Some((0.0, 0.0)),
        }
    }

    /// An actuator's length, velocity and force — the force it applied last
    /// step for a stepped one, its motor's or spring's law for the rest.
    pub(super) fn actuator_output(&self, world: &World, k: usize) -> Option<(f32, f32, f32)> {
        let (len, vel) = self.actuator_length(world, k)?;
        let a = &self.actuators[k];
        if self.stepped.get(k).copied().flatten().is_some() {
            return Some((len, vel, self.forces[k]));
        }
        let f = match &a.spec.kind {
            ActuatorKind::Motor { gain } => gain * a.ctrl,
            ActuatorKind::Position { kp, kv } => kp * (a.ctrl - len) - kv * vel,
            ActuatorKind::Velocity { kv } => kv * (a.ctrl - vel),
            ActuatorKind::General(_) => self.forces.get(k).copied().unwrap_or(0.0),
        };
        Some((
            len,
            vel,
            a.spec.force_range.map_or(f, |(lo, hi)| f.clamp(lo, hi)),
        ))
    }

    /// The force a stepped actuator gives now.
    fn stepped_force(&self, k: usize, len: f32, vel: f32) -> f32 {
        let a = &self.actuators[k];
        let Some(info) = self.stepped[k] else {
            return 0.0;
        };
        let f = match &a.spec.kind {
            ActuatorKind::Motor { gain } => gain * a.ctrl,
            ActuatorKind::Position { kp, kv } => kp * (a.ctrl - len) - kv * vel,
            ActuatorKind::Velocity { kv } => kv * (a.ctrl - vel),
            ActuatorKind::General(g) => {
                let input = match g.dynamics {
                    ActuatorDynamics::None => a.ctrl,
                    _ => self.act[k],
                };
                let gain = match g.gain {
                    ActuatorGain::Fixed(g0) => g0,
                    ActuatorGain::Affine([g0, g1, g2]) => g0 + g1 * len + g2 * vel,
                    ActuatorGain::Muscle(p) => {
                        muscle_gain(len, vel, info.length_range, info.acc0, &p)
                    }
                    // A program's; 1 without one, as in MuJoCo.
                    ActuatorGain::User => 1.0,
                };
                let bias = match g.bias {
                    ActuatorBias::None => 0.0,
                    ActuatorBias::Affine([b0, b1, b2]) => b0 + b1 * len + b2 * vel,
                    ActuatorBias::Muscle(p) => muscle_bias(len, info.length_range, info.acc0, &p),
                    ActuatorBias::User => 0.0,
                };
                gain * input + bias
            }
        };
        a.spec.force_range.map_or(f, |(lo, hi)| f.clamp(lo, hi))
    }

    /// Apply every stepped actuator's force for the step about to run.
    pub(super) fn apply_stepped(&mut self, world: &mut World) {
        for k in 0..self.actuators.len() {
            if self.stepped[k].is_none() {
                continue;
            }
            let Some((len, vel)) = self.actuator_length(world, k) else {
                continue;
            };
            let force = self.stepped_force(k, len, vel);
            self.forces[k] = force;
            let spec = self.actuators[k].spec.clone();
            match &spec.target {
                ActuatorTarget::Joint(_) | ActuatorTarget::Tendon(_) => {
                    // Along the length through the gear; a tension pulls.
                    if let Some(&id) = self.actuator_tendons.get(&spec.name)
                        && let Some(t) = world.tendon_mut(id)
                    {
                        t.kind = TendonKind::Force {
                            tension: -spec.gear * force,
                        };
                    }
                }
                ActuatorTarget::Site {
                    site,
                    refsite,
                    gear,
                } => {
                    let Some((id, local)) = self.frames.site(site) else {
                        continue;
                    };
                    let Some(body) = world.body(id) else { continue };
                    let at =
                        threers::loaders::robot::Pose::new(body.translation(), body.rotation())
                            .compose(&local);
                    let frame = match refsite.as_ref().and_then(|r| self.frames.site(r)) {
                        Some((rid, rlocal)) => match world.body(rid) {
                            Some(rb) => Some((
                                rid,
                                threers::loaders::robot::Pose::new(rb.translation(), rb.rotation())
                                    .compose(&rlocal),
                            )),
                            None => continue,
                        },
                        None => None,
                    };
                    let rotation = frame.map_or(at.rotation, |(_, f)| f.rotation);
                    let f =
                        Vector3::new(gear[0], gear[1], gear[2]).apply_quaternion(rotation) * force;
                    let t =
                        Vector3::new(gear[3], gear[4], gear[5]).apply_quaternion(rotation) * force;
                    if let Some(b) = world.body_mut(id) {
                        b.add_force_at_point(f, at.position);
                        b.add_torque(t);
                    }
                    // Against the reference site's body, as its reaction.
                    if let Some((rid, _)) = frame
                        && let Some(rb) = world.body_mut(rid)
                    {
                        rb.add_force_at_point(-f, at.position);
                        rb.add_torque(-t);
                    }
                }
                ActuatorTarget::Body(name) => self.adhere(world, name, force),
                ActuatorTarget::JointInParent(_) | ActuatorTarget::SliderCrank { .. } => {}
            }
        }
    }

    /// Adhesion: `force` shared among the body's contacts, each pulling it
    /// onto what it touches.
    fn adhere(&self, world: &mut World, body: &str, force: f32) {
        let Some((id, owner)) = self.frames.body_named(body) else {
            return;
        };
        let mut pulls: Vec<(BodyId, Vector3, BodyId, Vector3, Vector3)> = Vec::new();
        for m in world
            .contacts()
            .iter()
            .filter(|m| m.touching && !m.is_sensor)
        {
            let ours = |b: BodyId, c: u32| {
                b == id && self.frames.collider_owner(b, c as usize) == Some(owner)
            };
            let (on_a, on_b) = (
                ours(m.key.body_a, m.key.collider_a),
                ours(m.key.body_b, m.key.collider_b),
            );
            if on_a == on_b {
                continue;
            }
            for p in &m.points {
                // This engine's normal runs b → a; toward the other body.
                if on_a {
                    pulls.push((m.key.body_a, p.point_a, m.key.body_b, p.point_b, -m.normal));
                } else {
                    pulls.push((m.key.body_b, p.point_b, m.key.body_a, p.point_a, m.normal));
                }
            }
        }
        if pulls.is_empty() {
            return;
        }
        let share = force / pulls.len() as f32;
        for (ours, at, other, there, toward) in pulls {
            if let Some(b) = world.body_mut(ours) {
                b.add_force_at_point(toward * share, at);
            }
            if let Some(b) = world.body_mut(other) {
                b.add_force_at_point(-toward * share, there);
            }
        }
    }

    /// Advance every activation over a step of `dt`, as MuJoCo does: Euler,
    /// or exactly for `filterexact` — and for muscles, whose activation time
    /// is shorter than a step here; then held in its range.
    pub(super) fn advance_activations(&mut self, dt: f32) {
        for k in 0..self.actuators.len() {
            let ActuatorKind::General(g) = &self.actuators[k].spec.kind else {
                continue;
            };
            let (ctrl, act) = (self.actuators[k].ctrl, self.act[k]);
            let next = match g.dynamics {
                ActuatorDynamics::None | ActuatorDynamics::User => continue,
                ActuatorDynamics::Integrator => act + ctrl * dt,
                ActuatorDynamics::Filter { tau } => {
                    act + (ctrl - act) / tau.max(f32::MIN_POSITIVE) * dt
                }
                ActuatorDynamics::FilterExact { tau } => {
                    let tau = tau.max(f32::MIN_POSITIVE);
                    act + (ctrl - act) * (1.0 - (-dt / tau).exp())
                }
                ActuatorDynamics::Muscle {
                    tau_act,
                    tau_deact,
                    smoothing,
                } => {
                    // MuJoCo steps this by Euler at its 2 ms; a step here is
                    // longer than a muscle's activation time, where Euler
                    // overshoots. Exact over the step with the time constant
                    // held is the same in the small-step limit, and stable.
                    let rate = muscle_dynamics(ctrl, act, tau_act, tau_deact, smoothing);
                    let gap = ctrl.clamp(0.0, 1.0) - act;
                    if gap.abs() < f32::MIN_POSITIVE {
                        act
                    } else {
                        let tau = gap / rate;
                        act + gap * (1.0 - (-dt / tau.max(f32::MIN_POSITIVE)).exp())
                    }
                }
            };
            self.act[k] = match g.act_range {
                Some((lo, hi)) => next.clamp(lo, hi),
                None => next,
            };
        }
    }

    /// An actuator's activation, for those with dynamics.
    pub fn activation(&self, actuator: &str) -> Option<f32> {
        let k = self
            .actuators
            .iter()
            .position(|a| a.spec.name == actuator)?;
        self.act.get(k).copied()
    }

    /// One fixed step of the world with this robot's stepped actuators: their
    /// forces applied, the world stepped, their activations advanced, the
    /// sensors read.
    pub fn step_fixed(&mut self, world: &mut World) {
        self.advance_delays(world);
        self.apply_stepped(world);
        self.apply_passive(world);
        world.step_fixed();
        self.advance_activations(world.timestep);
        self.update_sensors(world);
    }

    /// Advance by `dt` seconds of real time in fixed steps, as
    /// [`World::step`] does, through [`Self::step_fixed`].
    pub fn step(&mut self, world: &mut World, dt: f32) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }
        let budget = world.timestep * world.max_substeps.max(1) as f32;
        self.accumulator = (self.accumulator + dt).min(budget);
        // A hair of slack: steps' worth of time added in pieces sums to a
        // hair under in f32.
        while self.accumulator >= world.timestep * (1.0 - 1e-4) {
            self.step_fixed(world);
            self.accumulator -= world.timestep;
        }
        self.accumulator = self.accumulator.max(0.0);
        world.set_interpolation_alpha(self.accumulator / world.timestep);
    }
}

/// MuJoCo's `mju_muscleGainLength`: the force-length curve, peaking at 1.
fn gain_length(length: f32, lmin: f32, lmax: f32) -> f32 {
    if !(lmin..=lmax).contains(&length) {
        return 0.0;
    }
    let a = 0.5 * (lmin + 1.0);
    let b = 0.5 * (1.0 + lmax);
    let eps = f32::MIN_POSITIVE;
    if length <= a {
        let x = (length - lmin) / (a - lmin).max(eps);
        0.5 * x * x
    } else if length <= 1.0 {
        let x = (1.0 - length) / (1.0 - a).max(eps);
        1.0 - 0.5 * x * x
    } else if length <= b {
        let x = (length - 1.0) / (b - 1.0).max(eps);
        1.0 - 0.5 * x * x
    } else {
        let x = (lmax - length) / (lmax - b).max(eps);
        0.5 * x * x
    }
}

/// The peak force: `force`, or `scale / acc0` when negative.
fn peak(p: &MuscleParams, acc0: f32) -> f32 {
    if p.force < 0.0 {
        p.scale / acc0.max(f32::MIN_POSITIVE)
    } else {
        p.force
    }
}

/// Optimal length, and length normalized by it.
fn normalized(len: f32, length_range: (f32, f32), p: &MuscleParams) -> (f32, f32) {
    let l0 = (length_range.1 - length_range.0) / (p.range.1 - p.range.0).max(f32::MIN_POSITIVE);
    (
        l0,
        p.range.0 + (len - length_range.0) / l0.max(f32::MIN_POSITIVE),
    )
}

/// MuJoCo's `mju_muscleGain`: the active force-length-velocity curve,
/// negative (a muscle pulls).
pub(super) fn muscle_gain(
    len: f32,
    vel: f32,
    length_range: (f32, f32),
    acc0: f32,
    p: &MuscleParams,
) -> f32 {
    let (l0, l) = normalized(len, length_range, p);
    let v = vel / (l0 * p.vmax).max(f32::MIN_POSITIVE);
    let fl = gain_length(l, p.lmin, p.lmax);
    let y = p.fvmax - 1.0;
    let fv = if v <= -1.0 {
        0.0
    } else if v <= 0.0 {
        (v + 1.0) * (v + 1.0)
    } else if v <= y {
        p.fvmax - (y - v) * (y - v) / y.max(f32::MIN_POSITIVE)
    } else {
        p.fvmax
    };
    -peak(p, acc0) * fl * fv
}

/// MuJoCo's `mju_muscleBias`: the passive force, past the optimal length.
pub(super) fn muscle_bias(len: f32, length_range: (f32, f32), acc0: f32, p: &MuscleParams) -> f32 {
    let (_, l) = normalized(len, length_range, p);
    let b = 0.5 * (1.0 + p.lmax);
    let f = peak(p, acc0);
    if l <= 1.0 {
        0.0
    } else if l <= b {
        let x = (l - 1.0) / (b - 1.0).max(f32::MIN_POSITIVE);
        -f * p.fpmax * 0.5 * x * x
    } else {
        let x = (l - b) / (b - 1.0).max(f32::MIN_POSITIVE);
        -f * p.fpmax * (0.5 + x)
    }
}

/// MuJoCo's `mju_muscleDynamics`: the activation's rate, its time constants
/// scaled by activation (Millard et al. 2013).
pub(super) fn muscle_dynamics(
    ctrl: f32,
    act: f32,
    tau_act: f32,
    tau_deact: f32,
    smoothing: f32,
) -> f32 {
    let (c, a) = (ctrl.clamp(0.0, 1.0), act.clamp(0.0, 1.0));
    let tau_act = tau_act * (0.5 + 1.5 * a);
    let tau_deact = tau_deact / (0.5 + 1.5 * a);
    let d = c - act;
    let tau = if smoothing < f32::MIN_POSITIVE {
        if d > 0.0 {
            tau_act
        } else {
            tau_deact
        }
    } else {
        // MuJoCo's quintic smoothstep.
        let x = (d / smoothing + 0.5).clamp(0.0, 1.0);
        tau_deact + (tau_act - tau_deact) * x * x * x * (3.0 * x * (2.0 * x - 5.0) + 10.0)
    };
    d / tau.max(f32::MIN_POSITIVE)
}

#[cfg(test)]
mod tests {
    use super::super::{spawn_robot, RobotOptions};
    use super::*;
    use threers::loaders::robot::{parse_mjcf, NoAssets};

    fn build(doc: &str, gravity: bool) -> (World, SpawnedRobot) {
        let model = parse_mjcf(doc, &NoAssets).unwrap();
        let mut world = World::new();
        if !gravity {
            world.gravity = Vector3::ZERO;
        }
        let robot = spawn_robot(&model, &mut world, None, &RobotOptions::default());
        assert!(
            !robot.warnings.iter().any(|w| w.contains("left out")),
            "{:?}",
            robot.warnings
        );
        (world, robot)
    }

    fn run(world: &mut World, robot: &mut SpawnedRobot, steps: usize) {
        for _ in 0..steps {
            robot.step_fixed(world);
        }
    }

    /// The muscle curves at points worked by hand from MuJoCo's formulas.
    #[test]
    fn muscle_curves() {
        let p = MuscleParams {
            force: 10.0,
            ..Default::default()
        };
        // Length range (0, 1) over normalized range 0.3 wide: L0 = 1/0.3.
        let lr = (0.0, 1.0);
        let l0 = 1.0 / 0.3;
        let at = |normalized: f32| (normalized - 0.75) * l0;
        // At the optimal length, at rest: the full force, pulling.
        assert!((muscle_gain(at(1.0), 0.0, lr, 1.0, &p) + 10.0).abs() < 1e-4);
        // Shortening at vmax optimal lengths per second: none.
        assert!(muscle_gain(at(1.0), -1.5 * l0, lr, 1.0, &p).abs() < 1e-4);
        // Lengthening fast: fvmax times.
        assert!((muscle_gain(at(1.0), 10.0 * l0, lr, 1.0, &p) + 12.0).abs() < 1e-4);
        // Passive: nothing below optimal; half fpmax at (1 + lmax)/2 = 1.3.
        assert_eq!(muscle_bias(at(0.9), lr, 1.0, &p), 0.0);
        assert!((muscle_bias(at(1.3), lr, 1.0, &p) + 10.0 * 1.3 * 0.5).abs() < 1e-3);
        // Force from acc0 when not given.
        let auto = MuscleParams::default();
        assert!((muscle_gain(at(1.0), 0.0, lr, 4.0, &auto) + 200.0 / 4.0).abs() < 1e-3);
        // Activation from rest toward 1: the time constant halves at rest.
        assert!((muscle_dynamics(1.0, 0.0, 0.01, 0.04, 0.0) - 200.0).abs() < 1e-3);
        assert!((muscle_dynamics(0.0, 1.0, 0.01, 0.04, 0.0) + 1.0 / (0.04 / 2.0)).abs() < 1e-3);
    }

    /// One hinged rotor (I = 1) with the given actuators; no gravity.
    fn rotor(actuators: &str) -> (World, SpawnedRobot) {
        build(
            &format!(
                r#"<mujoco><worldbody><body name="base"><geom type="box" size=".1 .1 .1"/>
                  <body name="rotor"><joint name="j" axis="0 0 1" range="-170 170"/>
                    <inertial pos="0 0 0" mass="1" diaginertia="1 1 1"/></body></body></worldbody>
                  <actuator>{actuators}</actuator>
                  <sensor><jointpos name="q" joint="j"/><jointvel name="qd" joint="j"/></sensor></mujoco>"#
            ),
            false,
        )
    }

    #[test]
    fn filtered_and_integrated_activations() {
        let (mut world, mut robot) = rotor(
            r#"<position name="p" joint="j" kp="10" kv="2" timeconst="0.2"/><intvelocity name="i" joint="j" kp="0" actrange="-1 1"/>"#,
        );
        robot.set_control(&mut world, "p", 0.8);
        robot.set_control(&mut world, "i", 0.5);
        run(&mut world, &mut robot, 30);
        let t = 30.0 * world.timestep;
        let want = 0.8 * (1.0 - (-t / 0.2f32).exp());
        assert!(
            (robot.activation("p").unwrap() - want).abs() < 1e-5,
            "exact filter"
        );
        assert!(
            (robot.activation("i").unwrap() - 0.5 * t).abs() < 1e-5,
            "integrates"
        );
        run(&mut world, &mut robot, 300);
        assert_eq!(robot.activation("i"), Some(1.0), "held in its range");
    }

    /// A damper: force −kv·ctrl·velocity, so a spinning rotor slows as
    /// e^(−kv·t).
    #[test]
    fn a_damper_slows_a_rotor() {
        let (mut world, mut robot) =
            rotor(r#"<damper name="d" joint="j" kv="3" ctrlrange="0 1"/>"#);
        robot.set_control(&mut world, "d", 1.0);
        let rotor = robot.bodies["rotor"];
        world
            .body_mut(rotor)
            .unwrap()
            .set_angular_velocity(Vector3::new(0.0, 2.0, 0.0));
        run(&mut world, &mut robot, 60);
        let w = robot.sensor("qd").unwrap()[0];
        assert!((w - 2.0 * (-3.0f32).exp()).abs() < 0.03, "{w}");
    }

    /// A muscle on a hinge: activated, it pulls the joint the way that
    /// shortens it.
    #[test]
    fn a_muscle_pulls() {
        let (mut world, mut robot) =
            rotor(r#"<muscle name="m" joint="j" force="5" lengthrange="-3 3"/>"#);
        robot.set_control(&mut world, "m", 1.0);
        run(&mut world, &mut robot, 30);
        assert!(
            robot.activation("m").unwrap() > 0.95,
            "{:?}",
            robot.activation("m")
        );
        assert!(
            robot.sensor("qd").unwrap()[0] < -0.5,
            "pulled shorter: {:?}",
            robot.sensor("qd")
        );
    }

    /// A motor at a site: force along the site's Z on a free 1 kg body, and
    /// a torque about it.
    #[test]
    fn site_wrenches() {
        let (mut world, mut robot) = build(
            r#"<mujoco><worldbody>
              <body name="b"><freejoint/><inertial pos="0 0 0" mass="1" diaginertia="2 2 2"/><site name="s"/></body>
              </worldbody><actuator><motor name="push" site="s" gear="0 0 1 0 0 0"/>
                <motor name="twist" site="s" gear="0 0 0 0 0 1"/></actuator></mujoco>"#,
            false,
        );
        robot.set_control(&mut world, "push", 2.0);
        robot.set_control(&mut world, "twist", 4.0);
        run(&mut world, &mut robot, 60);
        let b = world.body(robot.bodies["b"]).unwrap();
        // The model's Z is this world's Y.
        assert!(
            (b.linear_velocity - Vector3::new(0.0, 2.0, 0.0)).length() < 0.02,
            "{:?}",
            b.linear_velocity
        );
        assert!(
            (b.angular_velocity - Vector3::new(0.0, 2.0, 0.0)).length() < 0.02,
            "{:?}",
            b.angular_velocity
        );
    }

    /// Cartesian control: a position servo on a site relative to a fixed
    /// reference site holds the body 0.3 along the reference's X — its
    /// length is that offset, its force pushes it there.
    #[test]
    fn a_site_servo_relative_to_another() {
        let (mut world, mut robot) = build(
            r#"<mujoco><worldbody><site name="origin" euler="0 0 90"/>
              <body name="b"><freejoint/><inertial pos="0 0 0" mass="1" diaginertia=".1 .1 .1"/><site name="s"/></body>
              </worldbody><actuator><position name="x" site="s" refsite="origin" gear="1 0 0 0 0 0" kp="50" kv="15"/></actuator>
              <sensor><actuatorpos name="len" actuator="x"/><framepos name="p" objtype="xbody" objname="b"/></sensor></mujoco>"#,
            false,
        );
        robot.set_control(&mut world, "x", 0.3);
        run(&mut world, &mut robot, 240);
        assert!(
            (robot.sensor("len").unwrap()[0] - 0.3).abs() < 0.005,
            "{:?}",
            robot.sensor("len")
        );
        // The reference's X is the model's Y (it is turned a quarter).
        let p = robot.sensor("p").unwrap();
        assert!((p[1] - 0.3).abs() < 0.005 && p[0].abs() < 0.005, "{p:?}");
    }

    /// Adhesion presses a resting box into the floor with its gain on top of
    /// its weight.
    #[test]
    fn adhesion_presses() {
        let (mut world, mut robot) = build(
            r#"<mujoco><worldbody><geom name="floor" type="plane" size="0 0 1"/>
              <body name="box" pos="0 0 .2"><freejoint/><inertial pos="0 0 0" mass="1" diaginertia=".1 .1 .1"/>
                <geom name="g" type="box" size=".2 .2 .2" mass="1"/></body></worldbody>
              <actuator><adhesion name="glue" body="box" gain="20" ctrlrange="0 1"/></actuator>
              <sensor><contact name="net" body1="box" geom2="floor" data="force" reduce="netforce"/></sensor></mujoco>"#,
            true,
        );
        run(&mut world, &mut robot, 60);
        let weight = -robot.sensor("net").unwrap()[2];
        robot.set_control(&mut world, "glue", 1.0);
        run(&mut world, &mut robot, 60);
        let pressed = -robot.sensor("net").unwrap()[2];
        assert!((weight - 9.81).abs() < 0.2, "{weight}");
        assert!((pressed - weight - 20.0).abs() < 0.5, "{pressed}");
    }

    /// A muscle on a spatial tendon finds its length range by moving the
    /// joint: a string from a fixed site 1 m out to a site 0.5 m out on a
    /// rotor turning 0..90° runs from 0.5 to √(1 + 0.25) m, and the world is
    /// put back after.
    #[test]
    fn a_spatial_tendons_length_range_is_sampled() {
        let (world, robot) = build(
            r#"<mujoco><worldbody><site name="anchor" pos="1 0 0"/>
              <body name="rotor"><joint name="j" axis="0 0 1" range="0 90"/>
                <inertial pos="0 0 0" mass="1" diaginertia="1 1 1"/><site name="tip" pos=".5 0 0"/></body></worldbody>
              <tendon><spatial name="t"><site site="anchor"/><site site="tip"/></spatial></tendon>
              <actuator><muscle name="m" tendon="t" force="10"/></actuator></mujoco>"#,
            false,
        );
        assert!(
            robot.warnings.iter().all(|w| !w.contains("muscle")),
            "{:?}",
            robot.warnings
        );
        let (lo, hi) = robot.stepped[0].unwrap().length_range;
        assert!(
            (lo - 0.5).abs() < 1e-3 && (hi - 1.25f32.sqrt()).abs() < 1e-3,
            "{lo} {hi}"
        );
        // The rotor is put back where the model has it.
        let rotor = world.body(robot.bodies["rotor"]).unwrap();
        assert!(rotor.translation().length() < 1e-6);
        assert!(
            (rotor.rotation().w.abs() - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-5,
            "only the Z-up turn"
        );
    }

    /// `step` consumes real time in fixed steps, carrying the remainder.
    #[test]
    fn stepping_real_time() {
        let (mut world, mut robot) = rotor("");
        let dt = world.timestep;
        robot.step(&mut world, 2.5 * dt);
        assert!((world.time() - 2.0 * f64::from(world.timestep)).abs() < 1e-9);
        robot.step(&mut world, 0.5 * dt);
        assert!((world.time() - 3.0 * f64::from(world.timestep)).abs() < 1e-9);
    }
}
