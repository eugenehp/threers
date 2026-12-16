//! MuJoCo's generalized-coordinate view of a robot, computed from this
//! world's bodies: `qpos` and `qvel` read back, Jacobians, the joint-space
//! mass matrix, bias forces, inverse and forward dynamics (recursive
//! Newton–Euler over the model's joint tree), and finite-difference
//! transition derivatives for control.
//!
//! Everything is in MuJoCo's terms: its dof order (model bodies, their
//! joints, a free joint's three translations then three rotations, a ball's
//! three rotations), the model's Z-up frame, a free joint's angular velocity
//! in its body's frame and a ball's in its child's.

use super::sensors::joint_state;
use super::SpawnedRobot;
use crate::world::World;
use threers::loaders::robot::{Inertial, Pose, RobotJointKind};
use threers::math::{Quaternion, Vector3};

/// A point's Jacobians, `(jacp, jacr)`: three rows of `nv` each, for its
/// velocity and its body's angular velocity.
pub type Jacobians = (Vec<Vec<f32>>, Vec<Vec<f32>>);

/// A spatial vector at the world origin: angular then linear (a motion's
/// ω and the velocity of the point at the origin; a force's moment about
/// the origin and its force).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct Spatial {
    w: Vector3,
    v: Vector3,
}

impl Spatial {
    fn add(self, o: Self) -> Self {
        Self {
            w: self.w + o.w,
            v: self.v + o.v,
        }
    }
    fn scale(self, k: f32) -> Self {
        Self {
            w: self.w * k,
            v: self.v * k,
        }
    }
    /// Motion × motion.
    fn cross_motion(self, m: Self) -> Self {
        Self {
            w: self.w.cross(m.w),
            v: self.w.cross(m.v) + self.v.cross(m.w),
        }
    }
    /// Motion × force.
    fn cross_force(self, f: Self) -> Self {
        Self {
            w: self.w.cross(f.w) + self.v.cross(f.v),
            v: self.w.cross(f.v),
        }
    }
    /// A motion's power against a force.
    fn dot(self, f: Self) -> f32 {
        self.w.dot(f.w) + self.v.dot(f.v)
    }
}

/// A body's mass, centre of mass and rotational inertia about it, in the
/// world.
#[derive(Debug, Clone, Copy)]
struct BodyInertia {
    mass: f32,
    com: Vector3,
    /// `[ixx, iyy, izz, ixy, ixz, iyz]`.
    tensor: [f32; 6],
}

impl BodyInertia {
    fn mul(&self, t: Vector3) -> Vector3 {
        let [xx, yy, zz, xy, xz, yz] = self.tensor;
        Vector3::new(
            xx * t.x + xy * t.y + xz * t.z,
            xy * t.x + yy * t.y + yz * t.z,
            xz * t.x + yz * t.y + zz * t.z,
        )
    }
    /// Spatial inertia times a motion: (I_c·ω + c × p, p), p = m·(v + ω × c).
    fn apply(&self, m: Spatial) -> Spatial {
        let p = (m.v + m.w.cross(self.com)) * self.mass;
        Spatial {
            w: self.mul(m.w) + self.com.cross(p),
            v: p,
        }
    }
}

/// One dof: its motion axis (unit rate) in the world, and its body.
#[derive(Debug, Clone, Copy)]
struct Dof {
    body: usize,
    axis: Spatial,
    /// A free joint's translations stay world-fixed.
    world_fixed: bool,
}

/// The tree posed now: each model body's dofs, inertia and frame.
struct Posed {
    dofs: Vec<Dof>,
    /// Each model body's parent and inertia.
    parents: Vec<Option<usize>>,
    inertia: Vec<Option<BodyInertia>>,
}

/// Rotation about `axis` by `angle`, about the point `at`.
fn turn_about(frame: Pose, at: Vector3, axis: Vector3, angle: f32) -> Pose {
    let q = Quaternion::from_axis_angle(axis, angle);
    Pose::new(
        at + (frame.position - at).apply_quaternion(q),
        q.multiply(frame.rotation).normalize(),
    )
}

impl SpawnedRobot {
    /// Each model body's frame in the world, now.
    fn body_frame_now(&self, world: &World, i: usize) -> Option<Pose> {
        let (id, local) = self.frames.model_body(i)?;
        let b = world.body(id)?;
        Some(Pose::new(b.translation(), b.rotation()).compose(&local))
    }

    /// Model body `i`'s inertia in the world: its `<inertial>`, or what its
    /// colliders give.
    fn body_inertia(&self, world: &World, i: usize) -> Option<BodyInertia> {
        let (id, local) = self.frames.model_body(i)?;
        let rigid = world.body(id)?;
        let carrier = Pose::new(rigid.translation(), rigid.rotation());
        let (mass, center, tensor) = match self.frames.inertial(i) {
            Some(m) if m.mass > 0.0 => {
                let frame = carrier.compose(&local);
                (
                    m.mass,
                    frame.transform_point(m.center),
                    Inertial::rotate_tensor(m.inertia, frame.rotation),
                )
            }
            _ => {
                let owners = self.frames.collider_owners_of(id);
                let mut total = crate::shape::MassProperties::ZERO;
                for (k, c) in rigid.colliders().iter().enumerate() {
                    if owners.get(k) == Some(&i) {
                        total = total.merged(&c.mass_properties());
                    }
                }
                let m = total.inertia.m;
                let t = [m[0], m[4], m[8], m[1], m[2], m[5]];
                (
                    total.mass,
                    carrier.transform_point(total.center_of_mass),
                    Inertial::rotate_tensor(t, carrier.rotation),
                )
            }
        };
        (mass > 0.0).then_some(BodyInertia {
            mass,
            com: center,
            tensor,
        })
    }

    /// The number of dofs (MuJoCo's `nv`).
    pub fn nv(&self) -> usize {
        self.state
            .bodies
            .iter()
            .flat_map(|n| &n.joints)
            .map(|j| match j.kind {
                RobotJointKind::Free => 6,
                RobotJointKind::Ball => 3,
                RobotJointKind::Hinge | RobotJointKind::Slide => 1,
                RobotJointKind::Planar => 0,
            })
            .sum()
    }

    /// A joint's coordinate and rate as MuJoCo counts them. Where a body
    /// has several hinges (built here as one generic joint, whose own
    /// coordinates are each a turn about a fixed axis), they are solved
    /// exactly as MuJoCo composes them — each turning about its axis as the
    /// ones before it leave it, `R = R(a₁,θ₁)·R(a₂,θ₂)…` — and their rates from
    /// the relative spin.
    pub(super) fn joint_value(&self, world: &World, joint: &str) -> Option<(f32, f32)> {
        let i = self.frames.joint_body_of(joint)?;
        let node = &self.state.bodies[i];
        let hinges =
            node.joints.len() > 1 && node.joints.iter().all(|j| j.kind == RobotJointKind::Hinge);
        if !hinges {
            return joint_state(world, self.drives.get(joint)?);
        }
        let k = node.joints.iter().position(|j| j.name == joint)?;
        let solved = self.sequential_hinges(world, i)?;
        Some(solved[k])
    }

    /// Every hinge of model body `i`, solved: see [`Self::joint_value`].
    fn sequential_hinges(&self, world: &World, i: usize) -> Option<Vec<(f32, f32)>> {
        let node = &self.state.bodies[i];
        let frame = self.body_frame_now(world, i)?;
        let parent_frame = match node.parent {
            Some(p) => self.body_frame_now(world, p).unwrap_or(self.frames.base()),
            None => self.frames.base(),
        };
        let rest = parent_frame.compose(&node.pose);
        let target = rest
            .rotation
            .conjugate()
            .multiply(frame.rotation)
            .normalize();
        let axes: Vec<Vector3> = node.joints.iter().map(|j| j.axis.normalize()).collect();
        let n = axes.len();
        // From the engine's own coordinates, then Gauss–Newton.
        let mut theta: Vec<f32> = node
            .joints
            .iter()
            .map(|j| {
                self.drives
                    .get(&j.name)
                    .and_then(|d| joint_state(world, d))
                    .map_or(0.0, |s| s.0)
                    - j.reference
            })
            .collect();
        // Each axis carried into the final frame: the Jacobian's columns.
        let columns = |theta: &[f32]| -> Vec<Vector3> {
            (0..n)
                .map(|k| {
                    let mut after = Quaternion::identity();
                    for m in k + 1..n {
                        after = after.multiply(Quaternion::from_axis_angle(axes[m], theta[m]));
                    }
                    axes[k].apply_quaternion(after.conjugate())
                })
                .collect()
        };
        let solve = |cols: &[Vector3], rhs: Vector3| -> Vec<f32> {
            // Least squares: (JᵀJ) x = Jᵀ r.
            let jtj: Vec<Vec<f32>> = (0..n)
                .map(|a| (0..n).map(|b| cols[a].dot(cols[b])).collect())
                .collect();
            let jtr: Vec<f32> = cols.iter().map(|c| c.dot(rhs)).collect();
            solve_spd(&jtj, &jtr)
        };
        for _ in 0..8 {
            let mut est = Quaternion::identity();
            for k in 0..n {
                est = est.multiply(Quaternion::from_axis_angle(axes[k], theta[k]));
            }
            let mut d = est.conjugate().multiply(target).normalize();
            if d.w < 0.0 {
                d = Quaternion {
                    w: -d.w,
                    x: -d.x,
                    y: -d.y,
                    z: -d.z,
                };
            }
            let s = Vector3::new(d.x, d.y, d.z);
            if s.length() < 1e-9 {
                break;
            }
            let err = s.normalize() * (2.0 * s.length().atan2(d.w));
            let step = solve(&columns(&theta), err);
            for k in 0..n {
                theta[k] += step[k];
            }
        }
        // Rates: the relative spin in the body's frame, J·q̇ = ω.
        let spin = |id: Option<crate::body::BodyId>| {
            id.and_then(|id| world.body(id))
                .map_or(Vector3::ZERO, |b| b.angular_velocity)
        };
        let own = spin(self.frames.model_body(i).map(|m| m.0));
        let parent = spin(
            node.parent
                .and_then(|p| self.frames.model_body(p))
                .map(|m| m.0),
        );
        let omega = (own - parent).apply_quaternion(frame.rotation.conjugate());
        let rates = solve(&columns(&theta), omega);
        Some(
            node.joints
                .iter()
                .enumerate()
                .map(|(k, j)| (theta[k] + j.reference, rates[k]))
                .collect(),
        )
    }

    /// MuJoCo's `qpos`, read off the world.
    pub fn qpos(&self, world: &World) -> Vec<f32> {
        let to_model = self.frames.base().inverse();
        let mut out = Vec::new();
        for (i, node) in self.state.bodies.iter().enumerate() {
            for j in &node.joints {
                match j.kind {
                    RobotJointKind::Free => {
                        let f = self
                            .body_frame_now(world, i)
                            .map(|f| to_model.compose(&f))
                            .unwrap_or(Pose::IDENTITY);
                        let (p, q) = (f.position, f.rotation);
                        out.extend([p.x, p.y, p.z, q.w, q.x, q.y, q.z]);
                    }
                    RobotJointKind::Ball => {
                        let q = self
                            .ball(world, &j.name)
                            .map_or(Quaternion::identity(), |b| b.0);
                        out.extend([q.w, q.x, q.y, q.z]);
                    }
                    RobotJointKind::Hinge | RobotJointKind::Slide => {
                        out.push(
                            self.joint_value(world, &j.name)
                                .map_or(j.reference, |s| s.0),
                        );
                    }
                    RobotJointKind::Planar => {}
                }
            }
        }
        out
    }

    /// MuJoCo's `qvel`, read off the world.
    pub fn qvel(&self, world: &World) -> Vec<f32> {
        let to_model = self.frames.base().inverse();
        let mut out = Vec::new();
        for (i, node) in self.state.bodies.iter().enumerate() {
            for j in &node.joints {
                match j.kind {
                    RobotJointKind::Free => {
                        let (lin, ang) = self
                            .frames
                            .model_body(i)
                            .and_then(|(id, _)| {
                                let b = world.body(id)?;
                                let f = self.body_frame_now(world, i)?;
                                Some((
                                    to_model.transform_vector(b.velocity_at_point(f.position)),
                                    b.angular_velocity.apply_quaternion(f.rotation.conjugate()),
                                ))
                            })
                            .unwrap_or((Vector3::ZERO, Vector3::ZERO));
                        out.extend([lin.x, lin.y, lin.z, ang.x, ang.y, ang.z]);
                    }
                    RobotJointKind::Ball => {
                        let w = self.ball(world, &j.name).map_or(Vector3::ZERO, |b| b.1);
                        out.extend([w.x, w.y, w.z]);
                    }
                    RobotJointKind::Hinge | RobotJointKind::Slide => {
                        out.push(self.joint_value(world, &j.name).map_or(0.0, |s| s.1));
                    }
                    RobotJointKind::Planar => {}
                }
            }
        }
        out
    }

    /// A ball joint's rotation from its rest and its relative angular
    /// velocity in its child's frame — the `ballquat` and `ballangvel`
    /// sensors' readings.
    fn ball(&self, world: &World, name: &str) -> Option<(Quaternion, Vector3)> {
        let (p, c, rest) = self.frames.ball(name)?;
        let (p, c) = (world.body(p)?, world.body(c)?);
        let now = p.rotation().conjugate().multiply(c.rotation());
        Some((
            rest.conjugate().multiply(now).normalize(),
            (c.angular_velocity - p.angular_velocity).apply_quaternion(c.rotation().conjugate()),
        ))
    }

    /// The tree posed now: every dof's world axis, from the frames between
    /// one body's joints (each joint's axis in the frame its predecessors on
    /// the body leave, as `mj_kinematics` places them).
    fn posed(&self, world: &World) -> Posed {
        let base = self.frames.base();
        let qpos = self.qpos(world);
        let mut at = 0usize;
        let n = self.state.bodies.len();
        let (mut dofs, mut frames) = (Vec::new(), Vec::with_capacity(n));
        let mut inertia = Vec::with_capacity(n);
        for (i, node) in self.state.bodies.iter().enumerate() {
            let actual = self.body_frame_now(world, i);
            let mut frame = match node.parent {
                Some(p) => frames[p],
                None => base,
            }
            .compose(&node.pose);
            for j in &node.joints {
                let anchor = frame.transform_point(j.position);
                let axis = j.axis.apply_quaternion(frame.rotation).normalize();
                let rot = |u: Vector3| Spatial {
                    w: u,
                    v: anchor.cross(u),
                };
                match j.kind {
                    RobotJointKind::Free => {
                        let f = actual.unwrap_or(frame);
                        for k in 0..3 {
                            let e = base.transform_vector(
                                [
                                    Vector3::new(1.0, 0.0, 0.0),
                                    Vector3::new(0.0, 1.0, 0.0),
                                    Vector3::new(0.0, 0.0, 1.0),
                                ][k],
                            );
                            dofs.push(Dof {
                                body: i,
                                axis: Spatial {
                                    w: Vector3::ZERO,
                                    v: e,
                                },
                                world_fixed: true,
                            });
                        }
                        for k in 0..3 {
                            let e = [
                                Vector3::new(1.0, 0.0, 0.0),
                                Vector3::new(0.0, 1.0, 0.0),
                                Vector3::new(0.0, 0.0, 1.0),
                            ][k]
                                .apply_quaternion(f.rotation);
                            dofs.push(Dof {
                                body: i,
                                axis: Spatial {
                                    w: e,
                                    v: f.position.cross(e),
                                },
                                world_fixed: false,
                            });
                        }
                        frame = f;
                        at += 7;
                    }
                    RobotJointKind::Ball => {
                        // Its rotation, then its three axes in the child's frame.
                        let q = Quaternion {
                            w: qpos[at],
                            x: qpos[at + 1],
                            y: qpos[at + 2],
                            z: qpos[at + 3],
                        };
                        let turned = frame.rotation.multiply(q).normalize();
                        frame = Pose::new(
                            anchor
                                + (frame.position - anchor)
                                    .apply_quaternion(turned.multiply(frame.rotation.conjugate())),
                            turned,
                        );
                        for k in 0..3 {
                            let e = [
                                Vector3::new(1.0, 0.0, 0.0),
                                Vector3::new(0.0, 1.0, 0.0),
                                Vector3::new(0.0, 0.0, 1.0),
                            ][k]
                                .apply_quaternion(frame.rotation);
                            dofs.push(Dof {
                                body: i,
                                axis: rot(e),
                                world_fixed: false,
                            });
                        }
                        at += 4;
                    }
                    RobotJointKind::Hinge => {
                        dofs.push(Dof {
                            body: i,
                            axis: rot(axis),
                            world_fixed: false,
                        });
                        frame = turn_about(frame, anchor, axis, qpos[at] - j.reference);
                        at += 1;
                    }
                    RobotJointKind::Slide => {
                        dofs.push(Dof {
                            body: i,
                            axis: Spatial {
                                w: Vector3::ZERO,
                                v: axis,
                            },
                            world_fixed: false,
                        });
                        frame = Pose::new(
                            frame.position + axis * (qpos[at] - j.reference),
                            frame.rotation,
                        );
                        at += 1;
                    }
                    RobotJointKind::Planar => {}
                }
            }
            // The world's own placement wins where it can be read (welded
            // and chained bodies included).
            frames.push(actual.unwrap_or(frame));
            inertia.push(self.body_inertia(world, i));
        }
        Posed {
            dofs,
            parents: self.state.bodies.iter().map(|n| n.parent).collect(),
            inertia,
        }
    }

    /// Recursive Newton–Euler: the joint forces that give `qacc` at `qvel`,
    /// gravity included when asked.
    fn rne(&self, posed: &Posed, qvel: &[f32], qacc: &[f32], gravity: Option<Vector3>) -> Vec<f32> {
        let n = posed.parents.len();
        let (mut v, mut a) = (vec![Spatial::default(); n], vec![Spatial::default(); n]);
        let root_acc = Spatial {
            w: Vector3::ZERO,
            v: gravity.map_or(Vector3::ZERO, |g| -g),
        };
        let mut d = 0usize;
        for i in 0..n {
            let (mut vi, mut ai) = match posed.parents[i] {
                Some(p) => (v[p], a[p]),
                None => (Spatial::default(), root_acc),
            };
            while d < posed.dofs.len() && posed.dofs[d].body == i {
                let dof = posed.dofs[d];
                let motion = dof.axis.scale(qvel[d]);
                vi = vi.add(motion);
                // Ṡ = v × S for an axis fixed in the body; a free joint's
                // translations are fixed in the world.
                let dot = if dof.world_fixed {
                    Spatial::default()
                } else {
                    vi.cross_motion(motion)
                };
                ai = ai.add(dof.axis.scale(qacc[d])).add(dot);
                d += 1;
            }
            v[i] = vi;
            a[i] = ai;
        }
        let mut f: Vec<Spatial> = (0..n)
            .map(|i| match posed.inertia[i] {
                Some(inertia) => inertia
                    .apply(a[i])
                    .add(v[i].cross_force(inertia.apply(v[i]))),
                None => Spatial::default(),
            })
            .collect();
        for i in (0..n).rev() {
            if let Some(p) = posed.parents[i] {
                let fi = f[i];
                f[p] = f[p].add(fi);
            }
        }
        posed
            .dofs
            .iter()
            .map(|dof| dof.axis.dot(f[dof.body]))
            .collect()
    }

    /// The joint-space mass matrix `M(q)` (MuJoCo's `qM`, full), `nv × nv`,
    /// row by row.
    pub fn mass_matrix(&self, world: &World) -> Vec<Vec<f32>> {
        let posed = self.posed(world);
        let nv = posed.dofs.len();
        let zero = vec![0.0; nv];
        let mut m = vec![vec![0.0; nv]; nv];
        for k in 0..nv {
            let mut e = vec![0.0; nv];
            e[k] = 1.0;
            let col = self.rne(&posed, &zero, &e, None);
            for (r, x) in col.into_iter().enumerate() {
                m[r][k] = x;
            }
        }
        m
    }

    /// Coriolis, centrifugal and gravitational forces (MuJoCo's
    /// `qfrc_bias`).
    pub fn bias_forces(&self, world: &World) -> Vec<f32> {
        let posed = self.posed(world);
        let qvel = self.qvel(world);
        self.rne(
            &posed,
            &qvel,
            &vec![0.0; posed.dofs.len()],
            Some(world.gravity),
        )
    }

    /// The joints' own springs and dampers (MuJoCo's `qfrc_passive`, less
    /// the medium's).
    pub fn passive_forces(&self, world: &World) -> Vec<f32> {
        let (qpos, qvel) = (self.qpos(world), self.qvel(world));
        let (mut out, mut p) = (Vec::new(), 0usize);
        for j in self.state.bodies.iter().flat_map(|n| &n.joints) {
            match j.kind {
                RobotJointKind::Free => {
                    out.extend([0.0; 6]);
                    p += 7;
                }
                RobotJointKind::Ball => {
                    let d = out.len();
                    out.extend((0..3).map(|k| -j.damping * qvel[d + k]));
                    p += 4;
                }
                RobotJointKind::Hinge | RobotJointKind::Slide => {
                    let d = out.len();
                    out.push(-j.stiffness * (qpos[p] - j.spring_reference) - j.damping * qvel[d]);
                    p += 1;
                }
                RobotJointKind::Planar => {}
            }
        }
        out
    }

    /// MuJoCo's `mj_inverse` without contacts or limits: the joint forces
    /// that, with the joints' springs and dampers, give `qacc` now —
    /// `M·qacc + bias − passive`.
    pub fn inverse_dynamics(&self, world: &World, qacc: &[f32]) -> Vec<f32> {
        let posed = self.posed(world);
        let qvel = self.qvel(world);
        let passive = self.passive_forces(world);
        self.rne(&posed, &qvel, qacc, Some(world.gravity))
            .into_iter()
            .zip(passive)
            .map(|(t, p)| t - p)
            .collect()
    }

    /// The accelerations joint forces `qfrc` give now, without contacts or
    /// limits: `M⁻¹·(qfrc + passive − bias)`.
    pub fn forward_dynamics(&self, world: &World, qfrc: &[f32]) -> Vec<f32> {
        let m = self.mass_matrix(world);
        let bias = self.bias_forces(world);
        let passive = self.passive_forces(world);
        let rhs: Vec<f32> = (0..m.len())
            .map(|k| qfrc.get(k).copied().unwrap_or(0.0) + passive[k] - bias[k])
            .collect();
        solve_spd(&m, &rhs)
    }

    /// The Jacobians of a point on a model body, in the model's frame:
    /// `(jacp, jacr)`, each three rows of `nv` — how the point's velocity
    /// and the body's angular velocity follow `qvel`.
    fn point_jacobian(
        &self,
        world: &World,
        body: usize,
        point: Vector3,
    ) -> (Vec<Vec<f32>>, Vec<Vec<f32>>) {
        let posed = self.posed(world);
        let to_model = self.frames.base().inverse();
        let nv = posed.dofs.len();
        let (mut jacp, mut jacr) = (vec![vec![0.0; nv]; 3], vec![vec![0.0; nv]; 3]);
        // The dofs of `body` and its ancestors.
        let mut chain = vec![false; posed.parents.len()];
        let mut at = Some(body);
        while let Some(b) = at {
            chain[b] = true;
            at = posed.parents[b];
        }
        for (k, dof) in posed.dofs.iter().enumerate() {
            if !chain[dof.body] {
                continue;
            }
            let lin = to_model.transform_vector(dof.axis.v + dof.axis.w.cross(point));
            let ang = to_model.transform_vector(dof.axis.w);
            for (r, (l, a)) in [(lin.x, ang.x), (lin.y, ang.y), (lin.z, ang.z)]
                .into_iter()
                .enumerate()
            {
                jacp[r][k] = l;
                jacr[r][k] = a;
            }
        }
        (jacp, jacr)
    }

    /// MuJoCo's `mj_jacBody`: the Jacobians of a body's frame origin.
    pub fn body_jacobian(&self, world: &World, body: &str) -> Option<Jacobians> {
        let i = self.frames.body_index(body)?;
        let origin = self.body_frame_now(world, i)?.position;
        Some(self.point_jacobian(world, i, origin))
    }

    /// MuJoCo's `mj_jacSite`: the Jacobians of a site.
    pub fn site_jacobian(&self, world: &World, site: &str) -> Option<Jacobians> {
        let (id, local) = self.frames.site(site)?;
        let b = world.body(id)?;
        let point = Pose::new(b.translation(), b.rotation()).transform_point(local.position);
        let i = self.frames.site_body(site)?;
        Some(self.point_jacobian(world, i, point))
    }
}

/// Solve `M x = b` for a symmetric positive-definite `M` (Cholesky, in f64).
fn solve_spd(m: &[Vec<f32>], b: &[f32]) -> Vec<f32> {
    let n = m.len();
    let mut l = vec![vec![0.0f64; n]; n];
    for i in 0..n {
        for j in 0..=i {
            let mut sum = f64::from(m[i][j]);
            for k in 0..j {
                sum -= l[i][k] * l[j][k];
            }
            if i == j {
                l[i][j] = sum.max(1e-12).sqrt();
            } else {
                l[i][j] = sum / l[j][j];
            }
        }
    }
    let mut y = vec![0.0f64; n];
    for i in 0..n {
        let mut sum = f64::from(b[i]);
        for k in 0..i {
            sum -= l[i][k] * y[k];
        }
        y[i] = sum / l[i][i];
    }
    let mut x = vec![0.0f64; n];
    for i in (0..n).rev() {
        let mut sum = y[i];
        for k in i + 1..n {
            sum -= l[k][i] * x[k];
        }
        x[i] = sum / l[i][i];
    }
    x.into_iter().map(|v| v as f32).collect()
}

/// `qpos` moved by `dq` in its tangent space (MuJoCo's `mj_integratePos`
/// with unit time): quaternions turned in their own frame.
pub(super) fn integrate_pos(robot: &SpawnedRobot, qpos: &[f32], dq: &[f32]) -> Vec<f32> {
    let mut out = qpos.to_vec();
    let (mut p, mut v) = (0usize, 0usize);
    let turn = |q: &mut [f32], w: Vector3| {
        let quat = Quaternion {
            w: q[0],
            x: q[1],
            y: q[2],
            z: q[3],
        };
        let angle = w.length();
        let step = if angle > 0.0 {
            Quaternion::from_axis_angle(w * (1.0 / angle), angle)
        } else {
            Quaternion::identity()
        };
        let r = quat.multiply(step).normalize();
        q.copy_from_slice(&[r.w, r.x, r.y, r.z]);
    };
    for j in robot.state.bodies.iter().flat_map(|n| &n.joints) {
        match j.kind {
            RobotJointKind::Free => {
                for k in 0..3 {
                    out[p + k] += dq[v + k];
                }
                turn(
                    &mut out[p + 3..p + 7],
                    Vector3::new(dq[v + 3], dq[v + 4], dq[v + 5]),
                );
                p += 7;
                v += 6;
            }
            RobotJointKind::Ball => {
                turn(
                    &mut out[p..p + 4],
                    Vector3::new(dq[v], dq[v + 1], dq[v + 2]),
                );
                p += 4;
                v += 3;
            }
            RobotJointKind::Hinge | RobotJointKind::Slide => {
                out[p] += dq[v];
                p += 1;
                v += 1;
            }
            RobotJointKind::Planar => {}
        }
    }
    out
}

/// The tangent-space difference `b − a` of two `qpos` (MuJoCo's
/// `mj_differentiatePos` with unit time).
pub(super) fn difference_pos(robot: &SpawnedRobot, b: &[f32], a: &[f32]) -> Vec<f32> {
    let mut out = Vec::new();
    let mut p = 0usize;
    let diff = |qb: &[f32], qa: &[f32]| {
        let (qa, qb) = (
            Quaternion {
                w: qa[0],
                x: qa[1],
                y: qa[2],
                z: qa[3],
            },
            Quaternion {
                w: qb[0],
                x: qb[1],
                y: qb[2],
                z: qb[3],
            },
        );
        let mut d = qa.conjugate().multiply(qb).normalize();
        if d.w < 0.0 {
            d = Quaternion {
                w: -d.w,
                x: -d.x,
                y: -d.y,
                z: -d.z,
            };
        }
        let s = Vector3::new(d.x, d.y, d.z);
        let angle = 2.0 * s.length().atan2(d.w);
        if s.length() > 0.0 {
            s.normalize() * angle
        } else {
            Vector3::ZERO
        }
    };
    for j in robot.state.bodies.iter().flat_map(|n| &n.joints) {
        match j.kind {
            RobotJointKind::Free => {
                out.extend((0..3).map(|k| b[p + k] - a[p + k]));
                let w = diff(&b[p + 3..p + 7], &a[p + 3..p + 7]);
                out.extend([w.x, w.y, w.z]);
                p += 7;
            }
            RobotJointKind::Ball => {
                let w = diff(&b[p..p + 4], &a[p..p + 4]);
                out.extend([w.x, w.y, w.z]);
                p += 4;
            }
            RobotJointKind::Hinge | RobotJointKind::Slide => {
                out.push(b[p] - a[p]);
                p += 1;
            }
            RobotJointKind::Planar => {}
        }
    }
    out
}

/// Finite-difference transition derivatives (MuJoCo's `mjd_transitionFD`):
/// for the state `x = (dq, qvel, act)` and controls `u`, how one step of
/// [`SpawnedRobot::step_fixed`] moves them — `A = ∂x'/∂x`, `B = ∂x'/∂u` —
/// and the sensors — `C = ∂s/∂x`, `D = ∂s/∂u`. Rows by output.
#[derive(Debug, Clone, PartialEq)]
pub struct TransitionDerivatives {
    pub a: Vec<Vec<f32>>,
    pub b: Vec<Vec<f32>>,
    pub c: Vec<Vec<f32>>,
    pub d: Vec<Vec<f32>>,
}

impl SpawnedRobot {
    /// The state as MuJoCo's derivatives see it: `qpos`, `qvel`, the
    /// activations of the actuators with dynamics, and the controls.
    fn activations_with_dynamics(&self) -> Vec<usize> {
        (0..self.actuators.len())
            .filter(|&k| {
                matches!(&self.actuators[k].spec.kind, threers::loaders::robot::ActuatorKind::General(g)
                    if g.dynamics != threers::loaders::robot::ActuatorDynamics::None)
            })
            .collect()
    }

    /// See [`TransitionDerivatives`]. `eps` is the perturbation; `centered`
    /// differences both ways. The world and the robot are left as they were.
    pub fn transition_derivatives(
        &mut self,
        world: &mut World,
        eps: f32,
        centered: bool,
    ) -> TransitionDerivatives {
        let saved_world = world.snapshot();
        let saved_robot = self.clone();
        let qpos0 = self.qpos(world);
        let qvel0 = self.qvel(world);
        let acts = self.activations_with_dynamics();
        let ctrl0: Vec<f32> = self.actuators.iter().map(|a| a.ctrl).collect();
        let names: Vec<String> = self.actuators.iter().map(|a| a.spec.name.clone()).collect();
        let nv = qvel0.len();
        let nx = 2 * nv + acts.len();
        // One step from a perturbed state: the next state's tangent offset
        // from the unperturbed start, its velocities and activations, and the
        // sensors.
        let evaluate = |robot: &mut SpawnedRobot,
                        world: &mut World,
                        dx: &[f32],
                        du: &[f32]|
         -> (Vec<f32>, Vec<f32>) {
            world.restore(&saved_world);
            *robot = saved_robot.clone();
            let qpos = integrate_pos(robot, &qpos0, &dx[..nv]);
            let qvel: Vec<f32> = (0..nv).map(|k| qvel0[k] + dx[nv + k]).collect();
            robot.set_state(world, &qpos, &qvel);
            for (n, &k) in acts.iter().enumerate() {
                robot.act[k] += dx[2 * nv + n];
            }
            for (k, name) in names.iter().enumerate() {
                robot.set_control(world, name, ctrl0[k] + du.get(k).copied().unwrap_or(0.0));
            }
            robot.step_fixed(world);
            let mut x = difference_pos(robot, &robot.qpos(world), &qpos0);
            x.extend(robot.qvel(world));
            x.extend(acts.iter().map(|&k| robot.act[k]));
            (x, robot.sensordata.clone())
        };
        let nu = names.len();
        let (x0, s0) = evaluate(self, world, &vec![0.0; nx], &vec![0.0; nu]);
        let column = |plus: (Vec<f32>, Vec<f32>), minus: Option<(Vec<f32>, Vec<f32>)>| {
            let (dx, ds): (Vec<f32>, Vec<f32>) = match &minus {
                Some(m) => (
                    plus.0
                        .iter()
                        .zip(&m.0)
                        .map(|(p, q)| (p - q) / (2.0 * eps))
                        .collect(),
                    plus.1
                        .iter()
                        .zip(&m.1)
                        .map(|(p, q)| (p - q) / (2.0 * eps))
                        .collect(),
                ),
                None => (
                    plus.0.iter().zip(&x0).map(|(p, q)| (p - q) / eps).collect(),
                    plus.1.iter().zip(&s0).map(|(p, q)| (p - q) / eps).collect(),
                ),
            };
            (dx, ds)
        };
        let (mut a_cols, mut c_cols) = (Vec::new(), Vec::new());
        for k in 0..nx {
            let mut dx = vec![0.0; nx];
            dx[k] = eps;
            let plus = evaluate(self, world, &dx, &vec![0.0; nu]);
            let minus = centered.then(|| {
                dx[k] = -eps;
                evaluate(self, world, &dx, &vec![0.0; nu])
            });
            let (x, s) = column(plus, minus);
            a_cols.push(x);
            c_cols.push(s);
        }
        let (mut b_cols, mut d_cols) = (Vec::new(), Vec::new());
        for k in 0..nu {
            let mut du = vec![0.0; nu];
            du[k] = eps;
            let plus = evaluate(self, world, &vec![0.0; nx], &du);
            let minus = centered.then(|| {
                du[k] = -eps;
                evaluate(self, world, &vec![0.0; nx], &du)
            });
            let (x, s) = column(plus, minus);
            b_cols.push(x);
            d_cols.push(s);
        }
        world.restore(&saved_world);
        *self = saved_robot;
        let rows = |cols: &Vec<Vec<f32>>, n: usize| -> Vec<Vec<f32>> {
            (0..n)
                .map(|r| cols.iter().map(|c| c[r]).collect())
                .collect()
        };
        let ns = s0.len();
        TransitionDerivatives {
            a: rows(&a_cols, nx),
            b: rows(&b_cols, nx),
            c: rows(&c_cols, ns),
            d: rows(&d_cols, ns),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{spawn_robot, RobotOptions};
    use super::*;
    use threers::loaders::robot::{parse_mjcf, NoAssets};

    fn build(doc: &str) -> (World, SpawnedRobot) {
        let model = parse_mjcf(doc, &NoAssets).unwrap();
        let mut world = World::new();
        let robot = spawn_robot(&model, &mut world, None, &RobotOptions::default());
        (world, robot)
    }

    /// Two links on hinges about Y, 1 m and 0.8 m, masses 2 and 1 at their
    /// middles, inertias about Y of 0.2 and 0.1.
    const DOUBLE: &str = r#"<mujoco><worldbody>
      <body name="a"><joint name="q1" axis="0 1 0"/><inertial pos=".5 0 0" mass="2" diaginertia=".05 .2 .2"/>
        <body name="b" pos="1 0 0"><joint name="q2" axis="0 1 0"/><inertial pos=".4 0 0" mass="1" diaginertia=".02 .1 .1"/>
          <site name="tip" pos=".8 0 0"/></body></body></worldbody>
      <sensor><framelinvel name="v" objtype="site" objname="tip"/></sensor></mujoco>"#;

    #[test]
    fn double_pendulum_mass_matrix() {
        let (mut world, mut robot) = build(DOUBLE);
        let q2 = 0.7f32;
        robot.set_state(&mut world, &[0.3, q2], &[0.0, 0.0]);
        let m = robot.mass_matrix(&world);
        let (m1, m2, l1, c1, c2, i1, i2) = (2.0f32, 1.0, 1.0, 0.5, 0.4, 0.2, 0.1);
        let m11 = i1 + i2 + m1 * c1 * c1 + m2 * (l1 * l1 + c2 * c2 + 2.0 * l1 * c2 * q2.cos());
        let m12 = i2 + m2 * (c2 * c2 + l1 * c2 * q2.cos());
        let m22 = i2 + m2 * c2 * c2;
        for (got, want) in [
            (m[0][0], m11),
            (m[0][1], m12),
            (m[1][0], m12),
            (m[1][1], m22),
        ] {
            assert!((got - want).abs() < 1e-4, "{m:?}");
        }
    }

    #[test]
    fn free_body_mass_and_gravity() {
        let (world, robot) = build(
            r#"<mujoco><worldbody><body name="b" pos="0 0 1"><freejoint/>
              <inertial pos="0 0 0" mass="3" diaginertia=".1 .2 .3"/></body></worldbody></mujoco>"#,
        );
        let m = robot.mass_matrix(&world);
        let want = [3.0, 3.0, 3.0, 0.1, 0.2, 0.3];
        for r in 0..6 {
            for c in 0..6 {
                let w = if r == c { want[r] } else { 0.0 };
                assert!((m[r][c] - w).abs() < 1e-4, "{r},{c}: {m:?}");
            }
        }
        let bias = robot.bias_forces(&world);
        assert!(
            (bias[2] - 3.0 * 9.81).abs() < 1e-3 && bias[0].abs() < 1e-5,
            "holds its weight up: {bias:?}"
        );
    }

    /// `qpos` and `qvel` read back what `set_state` wrote, for every kind
    /// of joint.
    #[test]
    fn state_round_trip() {
        let (mut world, mut robot) = build(
            r#"<mujoco><worldbody><body name="root" pos="0 0 1"><freejoint/><geom size=".1"/>
              <body name="ball" pos=".3 0 0"><joint name="b" type="ball"/><geom size=".05"/>
                <body name="hinge" pos=".3 0 0"><joint name="h" axis="0 0 1" ref=".2"/><geom size=".05"/>
                  <body name="slide" pos=".3 0 0"><joint name="s" type="slide" axis="1 0 0"/><geom size=".05"/></body></body></body></body></worldbody></mujoco>"#,
        );
        let half = (0.3f32).sin();
        let qpos = [
            0.1,
            -0.2,
            1.3,
            (0.3f32).cos(),
            half,
            0.0,
            0.0,
            0.9,
            0.0,
            (0.4f32).sin() * 0.0 + 0.4359,
            0.0,
            0.7,
            0.05,
        ];
        // Normalize the ball's quaternion.
        let mut qpos = qpos.to_vec();
        let n = (qpos[7] * qpos[7] + qpos[9] * qpos[9]).sqrt();
        qpos[7] /= n;
        qpos[9] /= n;
        let qvel = [0.3, 0.0, -0.1, 0.2, -0.4, 0.5, 0.1, 0.2, -0.3, 0.6, -0.2];
        robot.set_state(&mut world, &qpos, &qvel);
        let (back_pos, back_vel) = (robot.qpos(&world), robot.qvel(&world));
        for (k, (a, b)) in back_pos.iter().zip(&qpos).enumerate() {
            assert!((a - b).abs() < 1e-4, "qpos {k}: {back_pos:?} vs {qpos:?}");
        }
        for (k, (a, b)) in back_vel.iter().zip(&qvel).enumerate() {
            assert!((a - b).abs() < 1e-4, "qvel {k}: {back_vel:?} vs {qvel:?}");
        }
        assert_eq!(robot.nv(), 11);
    }

    /// The double pendulum: forward dynamics undoes inverse dynamics; at rest
    /// under gravity it agrees with what the world does in a step; moving
    /// without gravity it gives Lagrange's Coriolis terms,
    /// c₂ = m₂·l₁·l_c2·sin q₂·q̇₁², so q̈ = −M⁻¹·c; and the site Jacobian gives
    /// the site's velocity. (The world's own response to velocity comes a
    /// step late — its joints hold at velocity level and the centripetal pull
    /// arrives through drift correction — so it is no yardstick there.)
    #[test]
    fn dynamics_agree_with_the_world() {
        let (mut world, mut robot) = build(DOUBLE);
        world.timestep = 1.0 / 1000.0;
        world.solver_config.velocity_iterations = 50;
        robot.set_state(&mut world, &[0.4, -0.6], &[1.0, -0.5]);
        let qacc = [2.0, -3.0];
        let tau = robot.inverse_dynamics(&world, &qacc);
        let back = robot.forward_dynamics(&world, &tau);
        assert!(
            (back[0] - 2.0).abs() < 1e-3 && (back[1] + 3.0).abs() < 1e-3,
            "{back:?}"
        );

        robot.set_state(&mut world, &[0.4, -0.6], &[0.0, 0.0]);
        let free = robot.forward_dynamics(&world, &[0.0, 0.0]);
        world.step_fixed();
        let after = robot.qvel(&world);
        for k in 0..2 {
            let sim = after[k] / world.timestep;
            assert!(
                (sim - free[k]).abs() < 1e-3 * free[k].abs().max(1.0),
                "{k}: world {sim} vs {}",
                free[k]
            );
        }

        world.gravity = Vector3::ZERO;
        let q2 = -0.6f32;
        let (w1, w2) = (1.0f32, 0.7f32);
        robot.set_state(&mut world, &[0.4, q2], &[w1, w2]);
        let acc = robot.forward_dynamics(&world, &[0.0, 0.0]);
        let m = robot.mass_matrix(&world);
        let h = 1.0 * 1.0 * 0.4 * q2.sin();
        let (c1, c2) = (-h * (2.0 * w1 * w2 + w2 * w2), h * w1 * w1);
        let det = m[0][0] * m[1][1] - m[0][1] * m[1][0];
        // q̈ = −M⁻¹·c.
        let want = [
            (-m[1][1] * c1 + m[0][1] * c2) / det,
            (m[1][0] * c1 - m[0][0] * c2) / det,
        ];
        assert!(
            (acc[0] - want[0]).abs() < 1e-4 && (acc[1] - want[1]).abs() < 1e-4,
            "{acc:?} vs {want:?}"
        );

        robot.set_state(&mut world, &[0.4, -0.6], &[1.0, -0.5]);
        robot.update_sensors(&world);
        let (jacp, _) = robot.site_jacobian(&world, "tip").unwrap();
        let qvel = robot.qvel(&world);
        let v = robot.sensor("v").unwrap();
        for r in 0..3 {
            let jv: f32 = (0..2).map(|k| jacp[r][k] * qvel[k]).sum();
            assert!((jv - v[r]).abs() < 1e-3, "{r}: {jv} vs {v:?}");
        }
    }

    /// A motor on a free-spinning hinge (I = 2): one step of control u
    /// changes the speed by dt·gear·u / I.
    #[test]
    fn transition_derivatives_of_a_motor() {
        let (mut world, mut robot) = build(
            r#"<mujoco><worldbody><body name="b"><joint name="j" axis="0 0 1"/>
              <inertial pos="0 0 0" mass="1" diaginertia="2 2 2"/></body></worldbody>
              <actuator><motor name="m" joint="j" gear="3"/></actuator></mujoco>"#,
        );
        world.gravity = Vector3::ZERO;
        let before = (robot.qpos(&world), world.time());
        let d = robot.transition_derivatives(&mut world, 1e-3, true);
        let dt = world.timestep;
        // x = (dq, qvel): ∂qvel'/∂u = dt·3/2; ∂dq'/∂qvel = dt; ∂qvel'/∂qvel = 1.
        assert!(
            (d.b[1][0] - dt * 1.5).abs() < 1e-3 * dt * 1.5 + 1e-6,
            "{:?}",
            d.b
        );
        assert!((d.a[0][1] - dt).abs() < 1e-3, "{:?}", d.a);
        assert!((d.a[1][1] - 1.0).abs() < 1e-2, "{:?}", d.a);
        assert_eq!((robot.qpos(&world), world.time()), before, "left as it was");
    }

    /// Two hinges on one body are a chain through a massless body, as in
    /// MuJoCo: the second's axis turns with the first.
    #[test]
    fn joints_on_one_body_are_a_chain() {
        let one = r#"<mujoco><worldbody><body name="b"><joint name="x" axis="1 0 0"/><joint name="y" axis="0 1 0"/>
          <inertial pos=".3 .1 .2" mass="2" diaginertia=".1 .2 .3"/></body></worldbody></mujoco>"#;
        let chain = r#"<mujoco><worldbody><body name="a"><joint name="x" axis="1 0 0"/><inertial pos="0 0 0" mass="1e-7" diaginertia="1e-9 1e-9 1e-9"/>
          <body name="b"><joint name="y" axis="0 1 0"/><inertial pos=".3 .1 .2" mass="2" diaginertia=".1 .2 .3"/></body></body></worldbody></mujoco>"#;
        let mut out = Vec::new();
        for doc in [one, chain] {
            let (mut world, mut robot) = build(doc);
            robot.set_state(&mut world, &[0.7, -0.4], &[0.5, 1.2]);
            let (q, v) = (robot.qpos(&world), robot.qvel(&world));
            assert!(
                (q[0] - 0.7).abs() < 1e-4 && (q[1] + 0.4).abs() < 1e-4,
                "{q:?}"
            );
            assert!(
                (v[0] - 0.5).abs() < 1e-4 && (v[1] - 1.2).abs() < 1e-4,
                "rates as set: {v:?}"
            );
            out.push((robot.mass_matrix(&world), robot.bias_forces(&world)));
        }
        for r in 0..2 {
            for c in 0..2 {
                assert!(
                    (out[0].0[r][c] - out[1].0[r][c]).abs() < 1e-4,
                    "{:?} vs {:?}",
                    out[0].0,
                    out[1].0
                );
            }
            assert!(
                (out[0].1[r] - out[1].1[r]).abs() < 1e-3,
                "{:?} vs {:?}",
                out[0].1,
                out[1].1
            );
        }
    }
}
