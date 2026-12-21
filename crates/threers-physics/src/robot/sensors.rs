//! MJCF sensors, read off the world: [`SpawnedRobot::update_sensors`] fills
//! [`SpawnedRobot::sensordata`] as MuJoCo fills `data.sensordata`.
//!
//! Readings are in MuJoCo's terms, so a controller written against MuJoCo
//! reads the same numbers: positions, directions and velocities in the
//! model's frame (Z-up, whatever [`RobotOptions::base`] placed it at), a
//! site's gyro, velocimeter and accelerometer in the site's own frame, joint
//! coordinates as the model counts them.

use super::{Drive, Slot, SpawnedRobot};
use crate::body::BodyId;
use crate::gjk::{closest_points, Proximity, ShapeProxy, SupportMap};
use crate::math::{orthonormal_basis, Mat3};
use crate::query::QueryFilter;
use crate::shape::Shape;
use crate::tendon::{
    joint_coordinate, CoordinateTerm, JointCoordinate, Tendon, TendonId, TendonKind, TendonNode,
};
use crate::world::World;
use std::collections::HashMap;
use threers::loaders::robot::{
    ActuatorTarget, CamLightMode, ContactReduce, ContactSpec, GeomSet, GeomShape, Inertial, Pose,
    RobotJointKind, RobotModel, RobotSensor, SensorKind, SensorObject, SiteZone, TendonPath,
    TendonStep,
};
use threers::math::{Quaternion, Ray, Vector3};

/// A sensor, and where its numbers are in [`SpawnedRobot::sensordata`].
#[derive(Debug, Clone, PartialEq)]
pub struct Sensor {
    pub spec: RobotSensor,
    pub offset: usize,
    /// The accelerometer's last site velocity (world frame), when, and the
    /// acceleration it gave.
    previous: Option<(f64, Vector3, Vector3)>,
    /// What a force or torque sensor sums.
    wrench: Option<Box<Wrench>>,
}

/// A subtree, for the force between it and its parent: Newton–Euler over its
/// masses, less the contacts it has with everything else.
#[derive(Debug, Clone, PartialEq)]
struct Wrench {
    terms: Vec<Term>,
    /// The subtree's colliders: each rigid body's all, or only these.
    members: Vec<(BodyId, Option<Vec<u32>>)>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Term {
    /// A rigid body wholly in the subtree, with its own mass.
    Whole(BodyId),
    /// A model body welded into a rigid body outside the subtree: its own
    /// inertial, moving with that body (its frame in the body's).
    Part {
        body: BodyId,
        local: Pose,
        inertial: Inertial,
    },
}

/// A rigid body's velocities at the last sensor update, and the
/// accelerations differencing them gave.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(super) struct Motion {
    time: f64,
    velocity: Vector3,
    spin: Vector3,
    acceleration: Vector3,
    angular_acceleration: Vector3,
}

impl Sensor {
    pub fn dim(&self) -> usize {
        self.spec.kind.dim()
    }
}

/// A mass in a subtree: one the file gives (its centre in its rigid body's
/// frame), or a rigid body's own, for bodies whose mass came from their geoms.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Mass {
    /// Its inertia tensor about `center`, in the rigid body's frame.
    Given {
        body: BodyId,
        center: Vector3,
        mass: f32,
        inertia: [f32; 6],
    },
    Body(BodyId),
}

/// Where each named thing of the model is on this world's rigid bodies.
#[derive(Debug, Clone, Default)]
pub(super) struct Frames {
    /// The model's frame in the world.
    base: Pose,
    /// Body frame in its rigid body's frame, and its centre of mass in its
    /// own frame.
    bodies: HashMap<String, (BodyId, Pose, Vector3)>,
    geoms: HashMap<String, (BodyId, Pose)>,
    sites: HashMap<String, (BodyId, Pose, SiteZone)>,
    /// The masses of each body's subtree.
    subtrees: HashMap<String, Vec<Mass>>,
    /// Ball joints: parent, child, and the child's rotation in the parent's
    /// frame at the model's pose.
    balls: HashMap<String, (BodyId, BodyId, Quaternion)>,
    /// Each site's model body.
    site_body: HashMap<String, usize>,
    /// The model's tree: each body's parent, carrier, rigid body, frame in
    /// that body, and inertial.
    parents: Vec<Option<usize>>,
    carrier: Vec<usize>,
    body_ids: Vec<Option<BodyId>>,
    locals: Vec<Pose>,
    inertials: Vec<Option<Inertial>>,
    /// Each rigid body's colliders' model bodies, in collider order.
    collider_owners: HashMap<BodyId, Vec<usize>>,
    /// The global magnetic field, in the world's frame.
    magnetic: Vector3,
    /// Tendons, by name, as built to be measured.
    tendons: HashMap<String, Measured>,
    /// Each rigid body's colliders' geom names, in collider order.
    collider_geoms: HashMap<BodyId, Vec<String>>,
    /// Hinges' and slides' ranges, by joint, as the model counts them.
    joint_ranges: HashMap<String, (f32, f32)>,
    /// Each limited tendon's limit, as this world's tendon, and its range.
    tendon_limits: HashMap<String, (TendonId, (f32, f32))>,
    /// The tendons that are springs, for the potential energy.
    tendon_springs: Vec<TendonId>,
    /// Model bodies by name.
    body_index: HashMap<String, usize>,
    /// Every rigid body of the robot, once.
    all_bodies: Vec<BodyId>,
    /// The model body each joint is on.
    joint_body: HashMap<String, usize>,
    /// Cameras fixed to their bodies: the rigid body and the camera's frame
    /// in it, for frame sensors.
    cameras: HashMap<String, (BodyId, Pose)>,
}

/// A tendon to measure: a path on this world's bodies (never added to the
/// world, so it pulls on nothing), or joint coordinates and coefficients.
#[derive(Debug, Clone, PartialEq)]
enum Measured {
    Spatial(Tendon),
    Fixed(Vec<(String, f32)>),
}

impl Frames {
    /// `poses`: each model body in the world; `carrier`: the model body whose
    /// rigid body carries it; `body_of`: that rigid body.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn build(
        model: &RobotModel,
        world: &World,
        base: Pose,
        poses: &[Pose],
        carrier: &[usize],
        body_of: &[Option<BodyId>],
        collider_owners: HashMap<BodyId, Vec<usize>>,
        collider_geoms: HashMap<BodyId, Vec<String>>,
    ) -> Self {
        let mut f = Frames {
            base,
            parents: model.bodies.iter().map(|b| b.parent).collect(),
            carrier: carrier.to_vec(),
            body_ids: body_of.to_vec(),
            locals: (0..model.bodies.len())
                .map(|i| poses[carrier[i]].inverse().compose(&poses[i]))
                .collect(),
            inertials: model.bodies.iter().map(|b| b.inertial).collect(),
            collider_owners,
            collider_geoms,
            joint_ranges: model
                .bodies
                .iter()
                .flat_map(|b| &b.joints)
                .filter(|j| matches!(j.kind, RobotJointKind::Hinge | RobotJointKind::Slide))
                .filter_map(|j| Some((j.name.clone(), j.range?)))
                .collect(),
            body_index: model
                .bodies
                .iter()
                .enumerate()
                .map(|(i, b)| (b.name.clone(), i))
                .collect(),
            joint_body: model
                .bodies
                .iter()
                .enumerate()
                .flat_map(|(i, b)| b.joints.iter().map(move |j| (j.name.clone(), i)))
                .collect(),
            all_bodies: {
                let mut ids: Vec<BodyId> = body_of.iter().flatten().copied().collect();
                ids.sort();
                ids.dedup();
                ids
            },
            magnetic: base.transform_vector(model.magnetic.unwrap_or(Vector3::new(0.0, -0.5, 0.0))),
            cameras: model
                .cameras
                .iter()
                .filter(|c| c.mode == CamLightMode::Fixed)
                .filter_map(|c| {
                    let local = poses[carrier[c.body]].inverse().compose(&poses[c.body]);
                    Some((c.name.clone(), (body_of[c.body]?, local.compose(&c.pose))))
                })
                .collect(),
            ..Default::default()
        };
        for (i, b) in model.bodies.iter().enumerate() {
            let Some(id) = body_of[i] else { continue };
            let local = poses[carrier[i]].inverse().compose(&poses[i]);
            // The centre of mass: the file's, or (for a body carrying itself)
            // the rigid body's.
            let com = match b.inertial {
                Some(m) => m.center,
                None if carrier[i] == i => world
                    .body(id)
                    .map(|r| poses[i].inverse().transform_point(r.world_center_of_mass()))
                    .unwrap_or(Vector3::ZERO),
                None => Vector3::ZERO,
            };
            f.bodies.insert(b.name.clone(), (id, local, com));
            for g in &b.geoms {
                f.geoms.insert(g.name.clone(), (id, local.compose(&g.pose)));
            }
            if let [joint] = b.joints.as_slice()
                && joint.kind == threers::loaders::robot::RobotJointKind::Ball
                && let Some(pi) = b.parent
                && let Some(parent) = body_of[pi]
            {
                let rest = poses[carrier[pi]]
                    .rotation
                    .conjugate()
                    .multiply(poses[i].rotation)
                    .normalize();
                f.balls.insert(joint.name.clone(), (parent, id, rest));
            }
        }
        for s in &model.sites {
            if let Some(id) = body_of[s.body] {
                let local = poses[carrier[s.body]].inverse().compose(&poses[s.body]);
                f.sites
                    .insert(s.name.clone(), (id, local.compose(&s.pose), s.zone));
                f.site_body.insert(s.name.clone(), s.body);
            }
        }
        // A rigid body whose members give no inertial took its mass from its
        // geoms; the file's masses are used everywhere else — fixed bodies'
        // too, which the world gives none.
        let given = |c: usize| {
            (0..model.bodies.len())
                .any(|k| carrier[k] == c && model.bodies[k].inertial.is_some_and(|m| m.mass > 0.0))
        };
        for (i, b) in model.bodies.iter().enumerate() {
            let mut masses: Vec<Mass> = Vec::new();
            for k in (0..model.bodies.len()).filter(|&k| descends(model, k, i)) {
                let Some(id) = body_of[k] else { continue };
                match model.bodies[k].inertial {
                    Some(m) if m.mass > 0.0 => {
                        let local = poses[carrier[k]].inverse().compose(&poses[k]);
                        masses.push(Mass::Given {
                            body: id,
                            center: local.transform_point(m.center),
                            mass: m.mass,
                            inertia: Inertial::rotate_tensor(m.inertia, local.rotation),
                        });
                    }
                    _ if carrier[k] == k && !given(k) => masses.push(Mass::Body(id)),
                    _ => {}
                }
            }
            f.subtrees.insert(b.name.clone(), masses);
        }
        f
    }

    /// The rigid bodies a joint moves: those of the subtree of the body it
    /// is on.
    pub(super) fn bodies_moved_by(&self, joint: &str) -> Vec<BodyId> {
        let Some(&root) = self.joint_body.get(joint) else {
            return Vec::new();
        };
        let mut ids: Vec<BodyId> = (0..self.parents.len())
            .filter(|&k| self.in_subtree(k, root))
            .filter_map(|k| self.body_ids[k])
            .collect();
        ids.sort();
        ids.dedup();
        ids
    }

    pub(super) fn joint_range(&self, joint: &str) -> Option<(f32, f32)> {
        self.joint_ranges.get(joint).copied()
    }

    pub(super) fn tendon_range(&self, tendon: &str) -> Option<(f32, f32)> {
        self.tendon_limits.get(tendon).map(|(_, r)| *r)
    }

    /// A site's rigid body and its frame there.
    pub(super) fn site(&self, name: &str) -> Option<(BodyId, Pose)> {
        self.sites.get(name).map(|&(id, local, _)| (id, local))
    }

    /// A model body's rigid body and index.
    pub(super) fn body_named(&self, name: &str) -> Option<(BodyId, usize)> {
        let &i = self.body_index.get(name)?;
        Some((self.body_ids[i]?, i))
    }

    /// The model body a collider came from.
    pub(super) fn collider_owner(&self, body: BodyId, collider: usize) -> Option<usize> {
        self.owner(body, collider).map(|(i, _)| i)
    }

    pub(super) fn add_tendon_limit(&mut self, name: &str, id: TendonId, range: (f32, f32)) {
        self.tendon_limits.insert(name.to_string(), (id, range));
    }

    pub(super) fn add_tendon_spring(&mut self, id: TendonId) {
        self.tendon_springs.push(id);
    }

    /// A geom's collider: its rigid body and index there.
    pub(super) fn collider(&self, geom: &str) -> Option<(BodyId, usize)> {
        self.collider_geoms
            .iter()
            .find_map(|(id, names)| Some((*id, names.iter().position(|n| n == geom)?)))
    }

    /// A geom set's colliders.
    fn colliders(&self, set: &GeomSet) -> Vec<(BodyId, usize)> {
        match set {
            GeomSet::Geom(g) => self.collider(g).into_iter().collect(),
            // Sites are not colliders here.
            GeomSet::Site(_) => Vec::new(),
            GeomSet::Body(b) => {
                let Some(&i) = self.body_index.get(b) else {
                    return Vec::new();
                };
                self.collider_owners
                    .iter()
                    .flat_map(|(id, owners)| {
                        owners
                            .iter()
                            .enumerate()
                            .filter(move |(_, o)| **o == i)
                            .map(move |(k, _)| (*id, k))
                    })
                    .collect()
            }
        }
    }

    /// The model body and geom a collider came from.
    fn owner(&self, body: BodyId, collider: usize) -> Option<(usize, &str)> {
        let i = *self.collider_owners.get(&body)?.get(collider)?;
        let g = self.collider_geoms.get(&body)?.get(collider)?;
        Some((i, g.as_str()))
    }

    fn in_subtree(&self, mut k: usize, root: usize) -> bool {
        loop {
            if k == root {
                return true;
            }
            match self.parents[k] {
                Some(p) => k = p,
                None => return false,
            }
        }
    }

    /// What a force or torque sensor at `site` sums, and the model bodies
    /// whose mass it cannot know (welded parts with no inertial).
    fn wrench(&self, site: &str) -> Option<(Wrench, Vec<usize>)> {
        let root = *self.site_body.get(site)?;
        let mut terms = Vec::new();
        let mut members: Vec<(BodyId, Option<Vec<u32>>)> = Vec::new();
        let mut unknown = Vec::new();
        for k in (0..self.parents.len()).filter(|&k| self.in_subtree(k, root)) {
            let Some(id) = self.body_ids[k] else { continue };
            let c = self.carrier[k];
            if c == k {
                // Its welded parts are its descendants, so in the subtree too.
                terms.push(Term::Whole(id));
                members.push((id, None));
            } else if !self.in_subtree(c, root) {
                match self.inertials[k] {
                    Some(inertial) if inertial.mass > 0.0 => terms.push(Term::Part {
                        body: id,
                        local: self.locals[k],
                        inertial,
                    }),
                    _ => unknown.push(k),
                }
                let mine: Vec<u32> = self
                    .collider_owners
                    .get(&id)
                    .map(|o| {
                        o.iter()
                            .enumerate()
                            .filter(|&(_, &owner)| owner == k)
                            .map(|(i, _)| i as u32)
                            .collect()
                    })
                    .unwrap_or_default();
                match members.iter_mut().find(|(b, _)| *b == id) {
                    Some((_, Some(list))) => list.extend(mine),
                    Some((_, None)) => {}
                    None => members.push((id, Some(mine))),
                }
            }
        }
        Some((Wrench { terms, members }, unknown))
    }

    fn object(&self, o: &SensorObject) -> Option<(BodyId, Pose, Option<Vector3>)> {
        match o {
            SensorObject::Body(n) => self.bodies.get(n).map(|&(id, p, com)| (id, p, Some(com))),
            SensorObject::XBody(n) => self.bodies.get(n).map(|&(id, p, _)| (id, p, None)),
            SensorObject::Geom(n) => self.geoms.get(n).map(|&(id, p)| (id, p, None)),
            SensorObject::Site(n) => self.sites.get(n).map(|&(id, p, _)| (id, p, None)),
            SensorObject::Camera(n) => self.cameras.get(n).map(|&(id, p)| (id, p, None)),
        }
    }

    /// A ball joint's parent and child rigid bodies and the child's rest
    /// rotation in the parent's frame.
    pub(super) fn ball(&self, joint: &str) -> Option<(BodyId, BodyId, Quaternion)> {
        self.balls.get(joint).copied()
    }

    /// The model body a joint is on.
    pub(super) fn joint_body_of(&self, joint: &str) -> Option<usize> {
        self.joint_body.get(joint).copied()
    }

    /// The model body a site is on.
    pub(super) fn site_body(&self, site: &str) -> Option<usize> {
        self.site_body.get(site).copied()
    }

    /// Model body `i`'s own `<inertial>`, if the file gives one.
    pub(super) fn inertial(&self, i: usize) -> Option<Inertial> {
        self.inertials.get(i).copied().flatten()
    }

    /// The model's frame in the world.
    pub(super) fn base(&self) -> Pose {
        self.base
    }

    /// Model body `i`'s rigid body and its frame in that body's frame.
    pub(super) fn model_body(&self, i: usize) -> Option<(BodyId, Pose)> {
        Some((self.body_ids.get(i).copied()??, *self.locals.get(i)?))
    }

    /// The model body whose rigid body carries model body `i`.
    pub(super) fn carrier_of(&self, i: usize) -> Option<usize> {
        self.carrier.get(i).copied()
    }

    /// The model body each of a rigid body's colliders came from.
    pub(super) fn collider_owners_of(&self, id: BodyId) -> &[usize] {
        self.collider_owners.get(&id).map_or(&[], |v| v.as_slice())
    }

    /// The model body called `name`.
    pub(super) fn body_index(&self, name: &str) -> Option<usize> {
        self.body_index.get(name).copied()
    }

    /// The centre of mass of the subtree rooted at the body called `body`,
    /// in the world.
    pub(super) fn subtree_com(&self, world: &World, body: &str) -> Option<Vector3> {
        let (mut mass, mut sum) = (0.0f32, Vector3::ZERO);
        for m in self.subtrees.get(body)? {
            let (at, m) = match *m {
                Mass::Given {
                    body, center, mass, ..
                } => match world_pose(world, body) {
                    Some(p) => (p.transform_point(center), mass),
                    None => continue,
                },
                Mass::Body(id) => match world.body(id) {
                    Some(b) => (b.world_center_of_mass(), b.mass()),
                    None => continue,
                },
            };
            mass += m;
            sum = sum + at * m;
        }
        (mass > 0.0).then(|| sum * (1.0 / mass))
    }
}

/// Whether model body `k` is `root` or under it.
fn descends(model: &RobotModel, mut k: usize, root: usize) -> bool {
    loop {
        if k == root {
            return true;
        }
        match model.bodies[k].parent {
            Some(p) => k = p,
            None => return false,
        }
    }
}

fn world_pose(world: &World, id: BodyId) -> Option<Pose> {
    let b = world.body(id)?;
    Some(Pose::new(b.translation(), b.rotation()))
}

fn quat(q: Quaternion) -> [f32; 4] {
    [q.w, q.x, q.y, q.z]
}

fn vec(v: Vector3) -> [f32; 4] {
    [v.x, v.y, v.z, 0.0]
}

/// The signed distance between two colliders, and the nearest point on each
/// (negative and the deepest points, overlapping). A half-space (a plane) is
/// measured to the other's point that reaches furthest into it.
fn geom_distance(
    world: &World,
    a: (BodyId, usize),
    b: (BodyId, usize),
) -> Option<(f32, Vector3, Vector3)> {
    let side = |(id, k): (BodyId, usize)| -> Option<(Shape, crate::math::Isometry)> {
        let body = world.body(id)?;
        let c = body.colliders().get(k)?;
        Some((c.shape.clone(), c.world_transform(&body.position)))
    };
    let ((sa, ia), (sb, ib)) = (side(a)?, side(b)?);
    let plane = |s: &Shape, i: &crate::math::Isometry| match s {
        Shape::HalfSpace { normal } => {
            Some((i.translation, i.transform_vector(*normal).normalize()))
        }
        _ => None,
    };
    match (plane(&sa, &ia), plane(&sb, &ib)) {
        (Some(_), Some(_)) => None,
        (Some((o, n)), None) => {
            let other = ShapeProxy::new(&sb, &ib)?;
            let deepest = other.support(-n);
            let d = n.dot(deepest - o);
            Some((d, deepest - n * d, deepest))
        }
        (None, Some((o, n))) => {
            let other = ShapeProxy::new(&sa, &ia)?;
            let deepest = other.support(-n);
            let d = n.dot(deepest - o);
            Some((d, deepest, deepest - n * d))
        }
        (None, None) => {
            let (pa, pb) = (ShapeProxy::new(&sa, &ia)?, ShapeProxy::new(&sb, &ib)?);
            match closest_points(&pa, &pb) {
                Proximity::Separated {
                    distance,
                    point_a,
                    point_b,
                    ..
                } => Some((distance, point_a, point_b)),
                Proximity::Penetrating {
                    depth,
                    point_a,
                    point_b,
                    ..
                } => Some((-depth, point_a, point_b)),
                Proximity::Failed => None,
            }
        }
    }
}

/// `t` as a matrix (`[ixx, iyy, izz, ixy, ixz, iyz]`).
fn tensor(t: [f32; 6]) -> Mat3 {
    Mat3 {
        m: [t[0], t[3], t[4], t[3], t[1], t[5], t[4], t[5], t[2]],
    }
}

pub(super) fn coordinate_of(slot: Slot) -> JointCoordinate {
    match slot {
        Slot::Axial => JointCoordinate::Axial,
        Slot::Angular(k) => JointCoordinate::Angular(k),
        Slot::Linear(k) => JointCoordinate::Linear(k),
    }
}

/// A model joint's coordinate and velocity, as the model counts them: the
/// solver's own reading of the joint ([`joint_coordinate`]), so what a
/// sensor reads is what a limit or a tendon holds.
pub(super) fn joint_state(world: &World, d: &Drive) -> Option<(f32, f32)> {
    let (ours, jacobian) = joint_coordinate(
        world.joints(),
        world.bodies(),
        d.joint,
        coordinate_of(d.slot),
    )?;
    let rate: f32 = jacobian
        .iter()
        .filter_map(|(id, lin, ang)| {
            let b = world.body(*id)?;
            Some(lin.dot(b.linear_velocity) + ang.dot(b.angular_velocity))
        })
        .sum();
    Some(((ours - d.shift) * d.sign, rate * d.sign))
}

impl SpawnedRobot {
    /// Difference every rigid body a force or torque sensor reads, over the
    /// simulated time since the last update. A second update at the same time
    /// keeps the accelerations it had.
    fn refresh_motion(&mut self, world: &World) {
        let now = world.time();
        let mut ids: Vec<BodyId> = self
            .sensors
            .iter()
            .filter_map(|s| s.wrench.as_ref())
            .flat_map(|w| {
                w.terms.iter().map(|t| match *t {
                    Term::Whole(id) | Term::Part { body: id, .. } => id,
                })
            })
            .collect();
        for sensor in &self.sensors {
            if let SensorKind::FrameLinAcc(o) | SensorKind::FrameAngAcc(o) = &sensor.spec.kind
                && let Some((id, _, _)) = self.frames.object(o)
            {
                ids.push(id);
            }
        }
        ids.sort();
        ids.dedup();
        for id in ids {
            let Some(b) = world.body(id) else { continue };
            let (v, w) = (b.linear_velocity, b.angular_velocity);
            let next = match self.motion.get(&id) {
                Some(m) if m.time == now => *m,
                Some(m) if m.time < now => {
                    let dt = (now - m.time) as f32;
                    Motion {
                        time: now,
                        velocity: v,
                        spin: w,
                        acceleration: (v - m.velocity) * (1.0 / dt),
                        angular_acceleration: (w - m.spin) * (1.0 / dt),
                    }
                }
                _ => Motion {
                    time: now,
                    velocity: v,
                    spin: w,
                    ..Default::default()
                },
            };
            self.motion.insert(id, next);
        }
    }

    /// The force and torque (about `p`) the parent exerts on a subtree, in
    /// the world's frame.
    fn interaction(
        &self,
        world: &World,
        w: &Wrench,
        p: Vector3,
        contact_dt: f32,
    ) -> (Vector3, Vector3) {
        let g = world.gravity;
        let (mut force, mut torque) = (Vector3::ZERO, Vector3::ZERO);
        for term in &w.terms {
            let (m, c, a, alpha, spin, inertia) = match *term {
                Term::Whole(id) => {
                    let (Some(b), Some(mo)) = (world.body(id), self.motion.get(&id)) else {
                        continue;
                    };
                    if !b.is_dynamic() {
                        continue;
                    }
                    let inertia = b.world_inv_inertia().inverse();
                    (
                        b.mass(),
                        b.world_center_of_mass(),
                        mo.acceleration,
                        mo.angular_acceleration,
                        b.angular_velocity,
                        inertia,
                    )
                }
                Term::Part {
                    body,
                    local,
                    inertial,
                } => {
                    let (Some(b), Some(mo)) = (world.body(body), self.motion.get(&body)) else {
                        continue;
                    };
                    let pose = Pose::new(b.translation(), b.rotation()).compose(&local);
                    let c = pose.transform_point(inertial.center);
                    // A point on the rigid body: its acceleration, rotation included.
                    let r = c - b.world_center_of_mass();
                    let w = b.angular_velocity;
                    let a =
                        mo.acceleration + mo.angular_acceleration.cross(r) + w.cross(w.cross(r));
                    let inertia = tensor(Inertial::rotate_tensor(inertial.inertia, pose.rotation));
                    (inertial.mass, c, a, mo.angular_acceleration, w, inertia)
                }
            };
            let f = (a - g) * m;
            force = force + f;
            torque = torque
                + inertia.mul_vec(alpha)
                + spin.cross(inertia.mul_vec(spin))
                + (c - p).cross(f);
        }
        // The contacts between the subtree and the rest push on it from outside.
        let member = |body: BodyId, collider: u32| {
            w.members
                .iter()
                .any(|(b, list)| *b == body && list.as_ref().is_none_or(|l| l.contains(&collider)))
        };
        for m in world
            .contacts()
            .iter()
            .filter(|m| m.touching && !m.is_sensor)
        {
            let in_a = member(m.key.body_a, m.key.collider_a);
            let in_b = member(m.key.body_b, m.key.collider_b);
            if in_a == in_b {
                continue;
            }
            let (t1, t2) = orthonormal_basis(m.normal);
            for pt in &m.points {
                // The impulse on `a`, as the solver applies it; `b` gets the opposite.
                let impulse = m.normal * pt.normal_impulse
                    + t1 * pt.tangent_impulse[0]
                    + t2 * pt.tangent_impulse[1];
                let (f, x) = if in_a {
                    (impulse * (1.0 / contact_dt), pt.point_a)
                } else {
                    (impulse * (-1.0 / contact_dt), pt.point_b)
                };
                force = force - f;
                torque = torque - (x - p).cross(f);
            }
        }
        (force, torque)
    }

    /// Read every sensor into [`Self::sensordata`]. Call it after stepping,
    /// once per step for an accelerometer, which differentiates its site's
    /// velocity over the simulated time between calls (it reads gravity
    /// alone on the first call).
    pub fn update_sensors(&mut self, world: &World) {
        let contact_dt = world.timestep / world.substeps.max(1) as f32;
        let to_model = self.frames.base.inverse();
        self.refresh_motion(world);
        for k in 0..self.sensors.len() {
            let mut v = [0.0f32; 4];
            // Readings longer than four numbers, or none at all (a user
            // sensor keeps what the program wrote).
            let mut long: Option<Vec<f32>> = None;
            let kind = self.sensors[k].spec.kind.clone();
            let reference = self.sensors[k].spec.reference.clone();
            match &kind {
                SensorKind::JointPos(j) | SensorKind::JointVel(j) => {
                    if let Some((q, qd)) = self.joint_value(world, j) {
                        v[0] = if matches!(kind, SensorKind::JointPos(_)) {
                            q
                        } else {
                            qd
                        };
                    }
                }
                SensorKind::BallQuat(j) | SensorKind::BallAngVel(j) => {
                    if let Some(&(p, c, rest)) = self.frames.balls.get(j)
                        && let (Some(p), Some(c)) = (world.body(p), world.body(c))
                    {
                        v = match kind {
                            SensorKind::BallQuat(_) => {
                                let now = p.rotation().conjugate().multiply(c.rotation());
                                quat(rest.conjugate().multiply(now).normalize())
                            }
                            _ => vec((c.angular_velocity - p.angular_velocity)
                                .apply_quaternion(c.rotation().conjugate())),
                        };
                    }
                }
                SensorKind::ActuatorPos(a)
                | SensorKind::ActuatorVel(a)
                | SensorKind::ActuatorFrc(a) => {
                    if let Some(i) = self.actuators.iter().position(|x| x.spec.name == *a)
                        && let Some((len, vel, force)) = self.actuator_output(world, i)
                    {
                        v[0] = match kind {
                            SensorKind::ActuatorPos(_) => len,
                            SensorKind::ActuatorVel(_) => vel,
                            _ => force,
                        };
                    }
                }
                SensorKind::FramePos(o)
                | SensorKind::FrameQuat(o)
                | SensorKind::FrameXAxis(o)
                | SensorKind::FrameYAxis(o)
                | SensorKind::FrameZAxis(o)
                | SensorKind::FrameLinVel(o)
                | SensorKind::FrameAngVel(o) => {
                    if let Some((id, local, com)) = self.frames.object(o)
                        && let Some(carrier) = world_pose(world, id)
                    {
                        let w = carrier.compose(&local);
                        let point = w.transform_point(com.unwrap_or(Vector3::ZERO));
                        let body = world.body(id).unwrap();
                        // Relative to a reference frame: its position, turn and
                        // motion taken out, in its axes (MuJoCo's `reftype`).
                        let refer = reference.as_ref().and_then(|r| {
                            let (rid, rlocal, rcom) = self.frames.object(r)?;
                            let rw = world_pose(world, rid)?.compose(&rlocal);
                            let at = rw.transform_point(rcom.unwrap_or(Vector3::ZERO));
                            let rb = world.body(rid)?;
                            Some((
                                Pose::new(at, rw.rotation),
                                rb.velocity_at_point(at),
                                rb.angular_velocity,
                            ))
                        });
                        if let Some((rf, rv, rw)) = refer {
                            let into = rf.rotation.conjugate();
                            let rel = |x: Vector3| vec(x.apply_quaternion(into));
                            v = match kind {
                                SensorKind::FramePos(_) => rel(point - rf.position),
                                SensorKind::FrameQuat(_) => {
                                    quat(into.multiply(w.rotation).normalize())
                                }
                                SensorKind::FrameXAxis(_) => {
                                    rel(w.transform_vector(Vector3::new(1.0, 0.0, 0.0)))
                                }
                                SensorKind::FrameYAxis(_) => {
                                    rel(w.transform_vector(Vector3::new(0.0, 1.0, 0.0)))
                                }
                                SensorKind::FrameZAxis(_) => {
                                    rel(w.transform_vector(Vector3::new(0.0, 0.0, 1.0)))
                                }
                                SensorKind::FrameLinVel(_) => rel(body.velocity_at_point(point)
                                    - rv
                                    - rw.cross(point - rf.position)),
                                _ => rel(body.angular_velocity - rw),
                            };
                            long = Some(v[..self.sensors[k].dim()].to_vec());
                        }
                        let axis =
                            |e: Vector3| vec(to_model.transform_vector(w.transform_vector(e)));
                        v = match kind {
                            SensorKind::FramePos(_) => vec(to_model.transform_point(point)),
                            SensorKind::FrameQuat(_) => {
                                quat(to_model.rotation.multiply(w.rotation).normalize())
                            }
                            SensorKind::FrameXAxis(_) => axis(Vector3::new(1.0, 0.0, 0.0)),
                            SensorKind::FrameYAxis(_) => axis(Vector3::new(0.0, 1.0, 0.0)),
                            SensorKind::FrameZAxis(_) => axis(Vector3::new(0.0, 0.0, 1.0)),
                            SensorKind::FrameLinVel(_) => {
                                vec(to_model.transform_vector(body.velocity_at_point(point)))
                            }
                            _ => vec(to_model.transform_vector(body.angular_velocity)),
                        };
                    }
                }
                SensorKind::SubtreeCom(b) => {
                    if let Some(com) = self.frames.subtree_com(world, b) {
                        v = vec(to_model.transform_point(com));
                    }
                }
                SensorKind::Gyro(s) | SensorKind::Velocimeter(s) | SensorKind::Accelerometer(s) => {
                    if let Some(&(id, local, _)) = self.frames.sites.get(s)
                        && let Some(carrier) = world_pose(world, id)
                    {
                        let w = carrier.compose(&local);
                        let body = world.body(id).unwrap();
                        let into_site = w.rotation.conjugate();
                        let velocity = body.velocity_at_point(w.position);
                        v = match kind {
                            SensorKind::Gyro(_) => {
                                vec(body.angular_velocity.apply_quaternion(into_site))
                            }
                            SensorKind::Velocimeter(_) => vec(velocity.apply_quaternion(into_site)),
                            _ => {
                                let now = world.time();
                                let acceleration = match self.sensors[k].previous {
                                    Some((t, before, _)) if now > t => {
                                        (velocity - before) * (1.0 / (now - t) as f32)
                                    }
                                    Some((t, _, kept)) if now == t => kept,
                                    _ => Vector3::ZERO,
                                };
                                self.sensors[k].previous = Some((now, velocity, acceleration));
                                vec((acceleration - world.gravity).apply_quaternion(into_site))
                            }
                        };
                    }
                }
                SensorKind::Touch(s) => {
                    if let Some(&(id, local, zone)) = self.frames.sites.get(s)
                        && let Some(carrier) = world_pose(world, id)
                    {
                        let inv = carrier.compose(&local).inverse();
                        let mut force = 0.0;
                        for m in world
                            .contacts()
                            .iter()
                            .filter(|m| m.touching && !m.is_sensor)
                        {
                            let on_a = m.key.body_a == id;
                            if !on_a && m.key.body_b != id {
                                continue;
                            }
                            for p in &m.points {
                                let at = if on_a { p.point_a } else { p.point_b };
                                if zone.contains(inv.transform_point(at)) {
                                    force += p.normal_impulse / contact_dt;
                                }
                            }
                        }
                        v[0] = force;
                    }
                }
                SensorKind::Force(s) | SensorKind::Torque(s) => {
                    if let (Some(w), Some(&(id, local, _))) =
                        (self.sensors[k].wrench.as_deref(), self.frames.sites.get(s))
                        && let Some(carrier) = world_pose(world, id)
                    {
                        let site = carrier.compose(&local);
                        let (force, torque) = self.interaction(world, w, site.position, contact_dt);
                        let reading = if matches!(kind, SensorKind::Force(_)) {
                            force
                        } else {
                            torque
                        };
                        v = vec(reading.apply_quaternion(site.rotation.conjugate()));
                    }
                }
                SensorKind::Rangefinder(s) => {
                    v[0] = -1.0;
                    if let Some(&(id, local, _)) = self.frames.sites.get(s)
                        && let Some(carrier) = world_pose(world, id)
                    {
                        // Along the site's +Z, past the site's own body only:
                        // parts welded into the same rigid body are hit.
                        let site = carrier.compose(&local);
                        let ray = Ray::new(
                            site.position,
                            site.transform_vector(Vector3::new(0.0, 0.0, 1.0)),
                        );
                        let own = self.frames.site_body.get(s).copied();
                        let owners = self.frames.collider_owners.get(&id);
                        let nearest = world
                            .raycast_all(&ray, f32::INFINITY, QueryFilter::default())
                            .into_iter()
                            .filter(|h| {
                                !(h.body == id
                                    && owners.and_then(|o| o.get(h.collider)).copied() == own)
                            })
                            .map(|h| h.toi)
                            .fold(f32::INFINITY, f32::min);
                        if nearest.is_finite() {
                            v[0] = nearest;
                        }
                    }
                }
                SensorKind::Magnetometer(s) => {
                    if let Some(&(id, local, _)) = self.frames.sites.get(s)
                        && let Some(carrier) = world_pose(world, id)
                    {
                        let site = carrier.compose(&local);
                        v = vec(self
                            .frames
                            .magnetic
                            .apply_quaternion(site.rotation.conjugate()));
                    }
                }
                SensorKind::CamProjection { site, camera } => {
                    if let Some(&(id, local, _)) = self.frames.sites.get(site)
                        && let Some(carrier) = world_pose(world, id)
                        && let Some(p) = self.camera_projection(
                            world,
                            camera,
                            carrier.transform_point(local.position),
                        )
                    {
                        v[0] = p[0];
                        v[1] = p[1];
                    }
                }
                SensorKind::TendonPos(t) | SensorKind::TendonVel(t) => {
                    if let Some((len, rate)) = self.tendon_state(world, t) {
                        v[0] = if matches!(kind, SensorKind::TendonPos(_)) {
                            len
                        } else {
                            rate
                        };
                    }
                }
                SensorKind::User { .. } => {
                    // Written by the program; nothing to read.
                    continue;
                }
                SensorKind::FrameLinAcc(o) | SensorKind::FrameAngAcc(o) => {
                    if let Some((id, local, com)) = self.frames.object(o)
                        && let Some(carrier) = world_pose(world, id)
                        && let (Some(b), Some(mo)) = (world.body(id), self.motion.get(&id))
                    {
                        let point = carrier
                            .compose(&local)
                            .transform_point(com.unwrap_or(Vector3::ZERO));
                        let r = point - b.world_center_of_mass();
                        let w = b.angular_velocity;
                        v = if matches!(kind, SensorKind::FrameLinAcc(_)) {
                            let a = mo.acceleration
                                + mo.angular_acceleration.cross(r)
                                + w.cross(w.cross(r));
                            vec(to_model.transform_vector(a - world.gravity))
                        } else {
                            vec(to_model.transform_vector(mo.angular_acceleration))
                        };
                    }
                }
                SensorKind::SubtreeLinVel(b) | SensorKind::SubtreeAngMom(b) => {
                    if let Some(masses) = self.frames.subtrees.get(b) {
                        // Each mass: (m, centre, velocity, spin, inertia about its centre).
                        let mut parts = Vec::new();
                        for m in masses {
                            match *m {
                                Mass::Given {
                                    body,
                                    center,
                                    mass,
                                    inertia,
                                } => {
                                    let (Some(p), Some(rb)) =
                                        (world_pose(world, body), world.body(body))
                                    else {
                                        continue;
                                    };
                                    let c = p.transform_point(center);
                                    let tensor =
                                        tensor(Inertial::rotate_tensor(inertia, p.rotation));
                                    parts.push((
                                        mass,
                                        c,
                                        rb.velocity_at_point(c),
                                        rb.angular_velocity,
                                        tensor,
                                    ));
                                }
                                Mass::Body(id) => {
                                    let Some(rb) = world.body(id) else { continue };
                                    if !rb.is_dynamic() {
                                        continue;
                                    }
                                    let c = rb.world_center_of_mass();
                                    parts.push((
                                        rb.mass(),
                                        c,
                                        rb.linear_velocity,
                                        rb.angular_velocity,
                                        rb.world_inv_inertia().inverse(),
                                    ));
                                }
                            }
                        }
                        let mass: f32 = parts.iter().map(|p| p.0).sum();
                        if mass > 0.0 {
                            let com = parts.iter().fold(Vector3::ZERO, |a, p| a + p.1 * p.0)
                                * (1.0 / mass);
                            let vel = parts.iter().fold(Vector3::ZERO, |a, p| a + p.2 * p.0)
                                * (1.0 / mass);
                            v = if matches!(kind, SensorKind::SubtreeLinVel(_)) {
                                vec(to_model.transform_vector(vel))
                            } else {
                                let l = parts.iter().fold(Vector3::ZERO, |a, (m, c, pv, w, i)| {
                                    a + i.mul_vec(*w) + (*c - com).cross((*pv - vel) * *m)
                                });
                                vec(to_model.transform_vector(l))
                            };
                        }
                    }
                }
                SensorKind::JointActuatorFrc(j) => {
                    v[0] = self.joint_actuator_force(world, j);
                }
                SensorKind::TendonActuatorFrc(t) => {
                    v[0] = (0..self.actuators.len())
                        .filter(|&i| {
                            self.actuators[i].spec.target == ActuatorTarget::Tendon(t.clone())
                        })
                        .filter_map(|i| {
                            Some(self.actuators[i].spec.gear * self.actuator_output(world, i)?.2)
                        })
                        .sum();
                }
                SensorKind::JointLimitPos(j)
                | SensorKind::JointLimitVel(j)
                | SensorKind::JointLimitFrc(j) => {
                    if let (Some(&(lo, hi)), Some(d)) =
                        (self.frames.joint_ranges.get(j), self.drives.get(j))
                        && let Some((q, qd)) = joint_state(world, d)
                    {
                        // MuJoCo's limit row: the distance into the nearer end,
                        // read while that end is violated.
                        let (dist, rate) = if q - lo <= hi - q {
                            (q - lo, qd)
                        } else {
                            (hi - q, -qd)
                        };
                        v[0] = match kind {
                            SensorKind::JointLimitPos(_) => dist.min(0.0),
                            SensorKind::JointLimitVel(_) => {
                                if dist < 0.0 {
                                    rate
                                } else {
                                    0.0
                                }
                            }
                            _ => world
                                .joint(d.joint)
                                .filter(|_| d.slot == Slot::Axial)
                                .map_or(0.0, |jt| jt.limit_impulse.abs() / contact_dt),
                        };
                    }
                }
                SensorKind::TendonLimitPos(t)
                | SensorKind::TendonLimitVel(t)
                | SensorKind::TendonLimitFrc(t) => {
                    if let Some(&(id, (lo, hi))) = self.frames.tendon_limits.get(t)
                        && let Some((len, rate)) = self.tendon_state(world, t)
                    {
                        let (dist, r) = if len - lo <= hi - len {
                            (len - lo, rate)
                        } else {
                            (hi - len, -rate)
                        };
                        v[0] = match kind {
                            SensorKind::TendonLimitPos(_) => dist.min(0.0),
                            SensorKind::TendonLimitVel(_) => {
                                if dist < 0.0 {
                                    r
                                } else {
                                    0.0
                                }
                            }
                            _ => world
                                .tendon(id)
                                .map_or(0.0, |td| td.impulse.abs() / contact_dt),
                        };
                    }
                }
                SensorKind::InsideSite { object, site, .. } => {
                    if let Some((id, local, com)) = self.frames.object(object)
                        && let Some(carrier) = world_pose(world, id)
                        && let Some(&(sid, slocal, zone)) = self.frames.sites.get(site)
                        && let Some(scarrier) = world_pose(world, sid)
                    {
                        let point = carrier
                            .compose(&local)
                            .transform_point(com.unwrap_or(Vector3::ZERO));
                        let inside = scarrier.compose(&slocal).inverse().transform_point(point);
                        v[0] = if zone.contains(inside) { 1.0 } else { 0.0 };
                    }
                }
                SensorKind::GeomDist { from, to }
                | SensorKind::GeomNormal { from, to }
                | SensorKind::GeomFromTo { from, to } => {
                    let cutoff = self.sensors[k].spec.cutoff;
                    let (mut dist, mut fromto) = (cutoff, [0.0f32; 6]);
                    for a in self.frames.colliders(from) {
                        for b in self.frames.colliders(to) {
                            if let Some((d, pa, pb)) = geom_distance(world, a, b)
                                && d < dist
                            {
                                dist = d;
                                let (pa, pb) =
                                    (to_model.transform_point(pa), to_model.transform_point(pb));
                                fromto = [pa.x, pa.y, pa.z, pb.x, pb.y, pb.z];
                            }
                        }
                    }
                    long = Some(match kind {
                        SensorKind::GeomDist { .. } => vec![dist],
                        SensorKind::GeomNormal { .. } => {
                            let n = Vector3::new(
                                fromto[3] - fromto[0],
                                fromto[4] - fromto[1],
                                fromto[5] - fromto[2],
                            );
                            let n = if n.length() > 0.0 { n.normalize() } else { n };
                            vec![n.x, n.y, n.z]
                        }
                        _ => fromto.to_vec(),
                    });
                }
                SensorKind::EnergyKinetic => {
                    v[0] = self
                        .frames
                        .all_bodies
                        .iter()
                        .filter_map(|&id| world.body(id))
                        .filter(|b| b.is_dynamic())
                        .map(|b| {
                            let w = b.angular_velocity;
                            0.5 * b.mass() * b.linear_velocity.dot(b.linear_velocity)
                                + 0.5 * w.dot(b.world_inv_inertia().inverse().mul_vec(w))
                        })
                        .sum();
                }
                SensorKind::EnergyPotential => {
                    let g = to_model.transform_vector(world.gravity);
                    let gravity: f32 = self
                        .frames
                        .all_bodies
                        .iter()
                        .filter_map(|&id| world.body(id))
                        .filter(|b| b.is_dynamic())
                        .map(|b| {
                            -b.mass() * g.dot(to_model.transform_point(b.world_center_of_mass()))
                        })
                        .sum();
                    let joints: f32 = self
                        .drives
                        .values()
                        .filter(|d| d.spring.0 > 0.0)
                        .filter_map(|d| {
                            let (q, _) = joint_state(world, d)?;
                            let ours = d.shift + d.sign * q;
                            Some(0.5 * d.spring.0 * (ours - d.spring.1).powi(2))
                        })
                        .sum();
                    let tendons: f32 = self
                        .frames
                        .tendon_springs
                        .iter()
                        .filter_map(|&id| {
                            let t = world.tendon(id)?;
                            let TendonKind::Spring {
                                rest_length,
                                stiffness,
                                ..
                            } = t.kind
                            else {
                                return None;
                            };
                            let len = world.tendon_length(id)?;
                            Some(0.5 * stiffness * (len - rest_length).powi(2))
                        })
                        .sum();
                    v[0] = gravity + joints + tendons;
                }
                SensorKind::Contact(spec) => {
                    long = Some(self.contact_reading(world, spec, contact_dt));
                }
                SensorKind::Clock => v[0] = world.time() as f32,
                // Taxels need signed-distance queries; only the joint-space
                // engine reads them.
                SensorKind::Tactile { .. }
                | SensorKind::Rays { .. }
                | SensorKind::TouchGrid { .. } => {}
            }

            let sensor = &self.sensors[k];
            let (offset, dim, cutoff) = (sensor.offset, sensor.dim(), sensor.spec.cutoff);
            // Quaternions, and readings with a cutoff of their own meaning (a
            // geom distance's range, a contact's), are not clamped.
            let unclamped = matches!(
                kind,
                SensorKind::FrameQuat(_)
                    | SensorKind::BallQuat(_)
                    | SensorKind::Contact(_)
                    | SensorKind::GeomDist { .. }
                    | SensorKind::GeomNormal { .. }
                    | SensorKind::GeomFromTo { .. }
                    | SensorKind::InsideSite { .. }
            );
            let quaternion = unclamped;
            // MuJoCo's positive readings are cut off from above only.
            let positive = matches!(kind, SensorKind::Touch(_) | SensorKind::Rangefinder(_));
            let reading: &[f32] = long.as_deref().unwrap_or(&v);
            for (slot, &x) in self.sensordata[offset..offset + dim]
                .iter_mut()
                .zip(reading)
            {
                *slot = if cutoff > 0.0 && positive {
                    x.min(cutoff)
                } else if cutoff > 0.0 && !quaternion {
                    x.clamp(-cutoff, cutoff)
                } else {
                    x
                };
            }
        }
        self.delay_sensors(world.time());
    }

    /// Write a user sensor's numbers — MuJoCo fills these from its sensor
    /// callback; here the program does. `false` if there is no such user
    /// sensor; extra numbers are dropped.
    pub fn set_user_sensor(&mut self, name: &str, values: &[f32]) -> bool {
        let Some(s) = self
            .sensors
            .iter()
            .find(|s| s.spec.name == name && matches!(s.spec.kind, SensorKind::User { .. }))
        else {
            return false;
        };
        let (offset, dim) = (s.offset, s.dim());
        for (slot, x) in self.sensordata[offset..offset + dim].iter_mut().zip(values) {
            *slot = *x;
        }
        true
    }

    /// The actuator force on a joint, in its coordinate: each actuator on it
    /// through its gear, and each on a fixed tendon through it through the
    /// tendon's coefficient too.
    fn joint_actuator_force(&self, world: &World, joint: &str) -> f32 {
        (0..self.actuators.len())
            .filter_map(|i| {
                let a = &self.actuators[i];
                let coef = match &a.spec.target {
                    ActuatorTarget::Joint(j) if j == joint => 1.0,
                    ActuatorTarget::Tendon(t) => {
                        self.fixed_terms(t)?.iter().find(|(j, _)| j == joint)?.1
                    }
                    _ => return None,
                };
                Some(coef * a.spec.gear * self.actuator_output(world, i)?.2)
            })
            .sum()
    }

    /// MuJoCo's contact sensor: match, reduce to `num` slots, extract.
    fn contact_reading(&self, world: &World, spec: &ContactSpec, contact_dt: f32) -> Vec<f32> {
        let to_model = self.frames.base.inverse();
        let body = |name: &Option<String>| {
            name.as_ref()
                .and_then(|n| self.frames.body_index.get(n).copied())
        };
        let (b1, b2, s1, s2) = (
            body(&spec.body1),
            body(&spec.body2),
            body(&spec.subtree1),
            body(&spec.subtree2),
        );
        let first = |(owner, geom): (usize, &str)| {
            spec.geom1.as_deref().is_none_or(|g| g == geom)
                && b1.is_none_or(|b| b == owner)
                && s1.is_none_or(|s| self.frames.in_subtree(owner, s))
        };
        let second = |(owner, geom): (usize, &str)| {
            spec.geom2.as_deref().is_none_or(|g| g == geom)
                && b2.is_none_or(|b| b == owner)
                && s2.is_none_or(|s| self.frames.in_subtree(owner, s))
        };
        let zone = spec.site.as_ref().and_then(|s| {
            let &(id, local, zone) = self.frames.sites.get(s)?;
            Some((world_pose(world, id)?.compose(&local).inverse(), zone))
        });
        // Each matched contact: (position, normal from the first to the
        // second, force on the second in the world, distance, the second's
        // linear and angular velocity there less the first's).
        type Matched = (Vector3, Vector3, Vector3, f32, [Vector3; 2]);
        let mut matched: Vec<Matched> = Vec::new();
        let moves = spec.data[7] || spec.data[8];
        let motion = |id, at: Vector3| {
            world.body(id).map_or([Vector3::ZERO; 2], |b| {
                [b.velocity_at_point(at), b.angular_velocity]
            })
        };
        for m in world
            .contacts()
            .iter()
            .filter(|m| m.touching && !m.is_sensor)
        {
            let (Some(a), Some(b)) = (
                self.frames.owner(m.key.body_a, m.key.collider_a as usize),
                self.frames.owner(m.key.body_b, m.key.collider_b as usize),
            ) else {
                continue;
            };
            // Oriented first → second; this engine's normal runs b → a.
            let a_first = if first(a) && second(b) {
                true
            } else if first(b) && second(a) {
                false
            } else {
                continue;
            };
            let (t1, t2) = orthonormal_basis(m.normal);
            for p in &m.points {
                let at = (p.point_a + p.point_b) * 0.5;
                if let Some((inv, zone)) = &zone
                    && !zone.contains(inv.transform_point(at))
                {
                    continue;
                }
                let on_a = (m.normal * p.normal_impulse
                    + t1 * p.tangent_impulse[0]
                    + t2 * p.tangent_impulse[1])
                    * (1.0 / contact_dt);
                let (normal, force) = if a_first {
                    (-m.normal, -on_a)
                } else {
                    (m.normal, on_a)
                };
                let mut velocity = [Vector3::ZERO; 2];
                if moves {
                    let (a, b) = (motion(m.key.body_a, at), motion(m.key.body_b, at));
                    let sign = if a_first { 1.0 } else { -1.0 };
                    velocity = [0, 1].map(|k| (b[k] - a[k]) * sign);
                }
                matched.push((at, normal, force, -p.depth, velocity));
            }
        }
        let size = spec.slot_size();
        let mut out = vec![0.0f32; spec.num * size];
        if matched.is_empty() {
            return out;
        }
        let found = matched.len() as f32;
        let put = |slot: &mut [f32],
                   pos: Vector3,
                   normal: Vector3,
                   tangent: Vector3,
                   force: [f32; 3],
                   dist: f32,
                   velocity: [[f32; 3]; 2]| {
            let mut i = 0;
            let mut push = |x: &[f32]| {
                slot[i..i + x.len()].copy_from_slice(x);
                i += x.len();
            };
            let v3 = |v: Vector3| [v.x, v.y, v.z];
            if spec.data[0] {
                push(&[found]);
            }
            if spec.data[1] {
                push(&force);
            }
            if spec.data[2] {
                push(&[0.0; 3]);
            }
            if spec.data[3] {
                push(&[dist]);
            }
            if spec.data[4] {
                push(&v3(to_model.transform_point(pos)));
            }
            if spec.data[5] {
                push(&v3(normal));
            }
            if spec.data[6] {
                push(&v3(tangent));
            }
            if spec.data[7] {
                push(&velocity[0]);
            }
            if spec.data[8] {
                push(&velocity[1]);
            }
        };
        if spec.reduce == ContactReduce::NetForce {
            // One synthetic contact: all the force and its moment, at the
            // force-weighted centroid, in the world's (the model's) frame.
            let weight: f32 = matched.iter().map(|c| c.2.length()).sum();
            let at = matched
                .iter()
                .fold(Vector3::ZERO, |a, c| a + c.0 * c.2.length())
                * (1.0 / weight.max(1e-12));
            let force = matched.iter().fold(Vector3::ZERO, |a, c| a + c.2);
            let torque = matched
                .iter()
                .fold(Vector3::ZERO, |a, c| a + (c.0 - at).cross(c.2));
            let (f, t) = (
                to_model.transform_vector(force),
                to_model.transform_vector(torque),
            );
            if size > 0 {
                put(
                    &mut out[..size],
                    at,
                    Vector3::new(1.0, 0.0, 0.0),
                    Vector3::new(0.0, 1.0, 0.0),
                    [f.x, f.y, f.z],
                    0.0,
                    [[0.0; 3]; 2],
                );
                if spec.data[2] {
                    let start = usize::from(spec.data[0]) + if spec.data[1] { 3 } else { 0 };
                    out[start..start + 3].copy_from_slice(&[t.x, t.y, t.z]);
                }
            }
            return out;
        }
        match spec.reduce {
            ContactReduce::MinDist => matched.sort_by(|x, y| x.3.total_cmp(&y.3)),
            ContactReduce::MaxForce => {
                matched.sort_by(|x, y| y.2.length().total_cmp(&x.2.length()))
            }
            _ => {}
        }
        for (slot, (at, normal, force, dist, velocity)) in
            out.chunks_mut(size.max(1)).zip(&matched).take(spec.num)
        {
            // The force and the velocities in the contact's frame: along the
            // normal, then its tangents.
            let n = to_model.transform_vector(*normal);
            let (t1, t2) = orthonormal_basis(*normal);
            let local = |v: Vector3| [v.dot(*normal), v.dot(t1), v.dot(t2)];
            put(
                slot,
                *at,
                n,
                to_model.transform_vector(t1),
                local(*force),
                *dist,
                velocity.map(local),
            );
        }
        out
    }

    /// Forget the velocities the accelerometer and force and torque sensors
    /// difference: after a jump to a new state, the next reading starts
    /// fresh instead of seeing the jump as an acceleration.
    pub(super) fn forget_motion(&mut self) {
        self.motion.clear();
        for s in &mut self.sensors {
            s.previous = None;
        }
    }

    /// A sensor's last reading, by name.
    pub fn sensor(&self, name: &str) -> Option<&[f32]> {
        let s = self.sensors.iter().find(|s| s.spec.name == name)?;
        Some(&self.sensordata[s.offset..s.offset + s.dim()])
    }

    /// The model's sensors whose targets this build has, laid out in
    /// `sensordata` in file order; the rest named in the warnings.
    /// Build each tendon a sensor could read; those naming what this build
    /// does not have are named in the warnings.
    pub(super) fn build_tendons(&mut self, model: &RobotModel) {
        for t in &model.tendons {
            let built = match &t.path {
                TendonPath::Fixed(terms) => terms
                    .iter()
                    .all(|(j, _)| self.drives.contains_key(j))
                    .then(|| Measured::Fixed(terms.clone())),
                TendonPath::Spatial(steps) => self.spatial(model, steps).map(|path| {
                    let mut tendon = Tendon::new(Vec::new());
                    tendon.path = path;
                    Measured::Spatial(tendon)
                }),
            };
            match built {
                Some(m) => {
                    self.frames.tendons.insert(t.name.clone(), m);
                }
                None => {
                    let line = format!(
                        "robot: tendon {:?} names a site, wrapping geom or hinge/slide joint this build does not have",
                        t.name
                    );
                    if !self.warnings.contains(&line) {
                        self.warnings.push(line);
                    }
                }
            }
        }
    }

    /// A model tendon as one of this world's tendons, slack, pushing as well
    /// as pulling: its path, or its joint coordinates (each counted the way
    /// the model counts it — `q = sign · (ours − shift)` — so the length is
    /// the model's).
    pub(super) fn physical_tendon(&self, name: &str) -> Option<Tendon> {
        let mut t = match self.frames.tendons.get(name)? {
            Measured::Spatial(t) => t.clone(),
            Measured::Fixed(terms) => self.coupling(terms, 0.0)?,
        };
        t.pushes = true;
        Some(t)
    }

    /// A coupling of model joints whose length is `constant + Σ c · q`, `q`
    /// as the model counts it (`sign · (ours − shift)`, folded into each
    /// coefficient and the offset). `None` if a joint is not a hinge or slide
    /// here.
    pub(super) fn coupling(&self, terms: &[(String, f32)], constant: f32) -> Option<Tendon> {
        let (mut out, mut offset) = (Vec::with_capacity(terms.len()), constant);
        for (j, coef) in terms {
            let d = self.drives.get(j)?;
            out.push(CoordinateTerm {
                joint: d.joint,
                coordinate: coordinate_of(d.slot),
                coefficient: coef * d.sign,
            });
            offset -= coef * d.sign * d.shift;
        }
        Some(Tendon::coupling(out, offset))
    }

    /// The hinges and slides that can change a spatial tendon's length:
    /// those on the bodies its path touches and their ancestors.
    pub(super) fn spatial_tendon_joints(&self, name: &str) -> Vec<String> {
        let Some(Measured::Spatial(t)) = self.frames.tendons.get(name) else {
            return Vec::new();
        };
        let touched: Vec<BodyId> = t.bodies().collect();
        let mut chain = std::collections::HashSet::new();
        for (k, id) in self.frames.body_ids.iter().enumerate() {
            if id.is_some_and(|id| touched.contains(&id)) {
                let mut at = Some(k);
                while let Some(b) = at {
                    if !chain.insert(b) {
                        break;
                    }
                    at = self.frames.parents[b];
                }
            }
        }
        let mut joints: Vec<String> = self
            .frames
            .joint_body
            .iter()
            .filter(|(j, b)| chain.contains(*b) && self.drives.contains_key(*j))
            .map(|(j, _)| j.clone())
            .collect();
        joints.sort();
        joints
    }

    /// A fixed tendon's joints and coefficients.
    pub(super) fn fixed_terms(&self, name: &str) -> Option<&[(String, f32)]> {
        match self.frames.tendons.get(name)? {
            Measured::Fixed(terms) => Some(terms),
            Measured::Spatial(_) => None,
        }
    }

    /// A spatial tendon's path on the rigid bodies: sites as via points,
    /// spheres and cylinders as obstacles (passing on a side site's side,
    /// on whichever body it is), pulleys as strands.
    fn spatial(&self, model: &RobotModel, steps: &[TendonStep]) -> Option<Vec<TendonNode>> {
        let shape = |name: &str| {
            model
                .bodies
                .iter()
                .flat_map(|b| &b.geoms)
                .find(|g| g.name == name)
                .map(|g| g.shape.clone())
        };
        let mut path = Vec::with_capacity(steps.len());
        for step in steps {
            path.push(match step {
                TendonStep::Site(s) => {
                    let &(body, local, _) = self.frames.sites.get(s)?;
                    TendonNode::via(body, local.position)
                }
                TendonStep::Geom { geom, side_site } => {
                    let &(body, local) = self.frames.geoms.get(geom)?;
                    let node = match shape(geom)? {
                        GeomShape::Sphere { radius } => {
                            TendonNode::sphere(body, local.position, radius)
                        }
                        GeomShape::Cylinder { radius, .. } => TendonNode::cylinder(
                            body,
                            local.position,
                            local.transform_vector(Vector3::new(0.0, 0.0, 1.0)),
                            radius,
                        ),
                        _ => return None,
                    };
                    match side_site {
                        Some(side) => {
                            let &(side_body, side_local, _) = self.frames.sites.get(side)?;
                            if side_body == body {
                                node.with_side(side_local.position)
                            } else {
                                // Followed on its own body as that moves.
                                node.with_side_on(side_body, side_local.position)
                            }
                        }
                        None => node,
                    }
                }
                // Winding on a drum is the joint-space engine's.
                TendonStep::Spool { .. } => return None,
                TendonStep::Pulley { divisor } => TendonNode::pulley(*divisor),
            });
        }
        Some(path)
    }

    /// A tendon's length and how fast it changes. A path's rate is each
    /// straight run's direction against the velocities of its ends' bodies,
    /// as the solver measures it: wrapping a rigid obstacle adds no length
    /// as the two move together.
    pub(super) fn tendon_state(&self, world: &World, name: &str) -> Option<(f32, f32)> {
        match self.frames.tendons.get(name)? {
            Measured::Fixed(terms) => {
                let (mut len, mut rate) = (0.0, 0.0);
                for (j, coef) in terms {
                    let (q, qd) = joint_state(world, self.drives.get(j)?)?;
                    len += coef * q;
                    rate += coef * qd;
                }
                Some((len, rate))
            }
            Measured::Spatial(tendon) => {
                let path = tendon.resolve(world.bodies());
                let rate = path
                    .segments
                    .iter()
                    .filter_map(|s| {
                        let (a, b) = (world.body(s.a_body)?, world.body(s.b_body)?);
                        let along = (s.b - s.a).normalize();
                        Some(
                            along.dot(b.velocity_at_point(s.b) - a.velocity_at_point(s.a))
                                / s.divisor,
                        )
                    })
                    .sum();
                Some((path.length, rate))
            }
        }
    }

    pub(super) fn add_sensors(&mut self, model: &RobotModel) {
        for spec in &model.sensors {
            let known = match &spec.kind {
                SensorKind::JointPos(j) | SensorKind::JointVel(j) => self.drives.contains_key(j),
                SensorKind::BallQuat(j) | SensorKind::BallAngVel(j) => {
                    self.frames.balls.contains_key(j)
                }
                SensorKind::ActuatorPos(a)
                | SensorKind::ActuatorVel(a)
                | SensorKind::ActuatorFrc(a) => self.actuators.iter().any(|x| x.spec.name == *a),
                SensorKind::FramePos(o)
                | SensorKind::FrameQuat(o)
                | SensorKind::FrameXAxis(o)
                | SensorKind::FrameYAxis(o)
                | SensorKind::FrameZAxis(o)
                | SensorKind::FrameLinVel(o)
                | SensorKind::FrameAngVel(o) => self.frames.object(o).is_some(),
                SensorKind::SubtreeCom(b) => self.frames.subtrees.contains_key(b),
                SensorKind::Gyro(s)
                | SensorKind::Velocimeter(s)
                | SensorKind::Accelerometer(s)
                | SensorKind::Touch(s)
                | SensorKind::Force(s)
                | SensorKind::Torque(s)
                | SensorKind::Rangefinder(s)
                | SensorKind::Magnetometer(s) => self.frames.sites.contains_key(s),
                SensorKind::TendonPos(t) | SensorKind::TendonVel(t) => {
                    self.frames.tendons.contains_key(t)
                }
                // Read by the joint-space engine only.
                SensorKind::Rays { .. } | SensorKind::TouchGrid { .. } => false,
                SensorKind::User { .. }
                | SensorKind::EnergyKinetic
                | SensorKind::EnergyPotential => true,
                SensorKind::FrameLinAcc(o) | SensorKind::FrameAngAcc(o) => {
                    self.frames.object(o).is_some()
                }
                SensorKind::SubtreeLinVel(b) | SensorKind::SubtreeAngMom(b) => {
                    self.frames.subtrees.contains_key(b)
                }
                SensorKind::JointActuatorFrc(j) => self.drives.contains_key(j),
                SensorKind::TendonActuatorFrc(t) => self.frames.tendons.contains_key(t),
                SensorKind::JointLimitPos(j)
                | SensorKind::JointLimitVel(j)
                | SensorKind::JointLimitFrc(j) => {
                    self.frames.joint_ranges.contains_key(j) && self.drives.contains_key(j)
                }
                SensorKind::TendonLimitPos(t)
                | SensorKind::TendonLimitVel(t)
                | SensorKind::TendonLimitFrc(t) => self.frames.tendon_limits.contains_key(t),
                // (The enclosed form is the joint-space engine's alone.)
                SensorKind::InsideSite {
                    object,
                    site,
                    enclosed,
                } => {
                    !enclosed
                        && self.frames.object(object).is_some()
                        && self.frames.sites.contains_key(site)
                }
                SensorKind::GeomDist { from, to }
                | SensorKind::GeomNormal { from, to }
                | SensorKind::GeomFromTo { from, to } => {
                    !self.frames.colliders(from).is_empty() && !self.frames.colliders(to).is_empty()
                }
                SensorKind::Contact(c) => {
                    let geoms = [&c.geom1, &c.geom2]
                        .into_iter()
                        .flatten()
                        .all(|g| self.frames.collider(g).is_some());
                    let bodies = [&c.body1, &c.body2, &c.subtree1, &c.subtree2]
                        .into_iter()
                        .flatten()
                        .all(|b| self.frames.body_index.contains_key(b));
                    geoms
                        && bodies
                        && c.site
                            .as_ref()
                            .is_none_or(|s| self.frames.sites.contains_key(s))
                }
                SensorKind::CamProjection { site, camera } => {
                    self.frames.sites.contains_key(site) && self.has_camera(camera)
                }
                SensorKind::Clock => true,
                SensorKind::Tactile { .. } => false,
            };
            let known = known
                && spec
                    .reference
                    .as_ref()
                    .is_none_or(|r| self.frames.object(r).is_some());
            if !known {
                let line = format!(
                    "robot: sensor {:?} reads something this build does not have; left out",
                    spec.name
                );
                if !self.warnings.contains(&line) {
                    self.warnings.push(line);
                }
                continue;
            }
            let wrench = match &spec.kind {
                SensorKind::Force(s) | SensorKind::Torque(s) => {
                    let (w, unknown) = self.frames.wrench(s).expect("a known site");
                    for k in unknown {
                        let line = format!(
                            "robot: sensor {:?} leaves out body {:?}, welded on with no inertial to weigh it",
                            spec.name, model.bodies[k].name
                        );
                        if !self.warnings.contains(&line) {
                            self.warnings.push(line);
                        }
                    }
                    Some(Box::new(w))
                }
                _ => None,
            };
            let offset = self.sensordata.len();
            self.sensordata.resize(offset + spec.kind.dim(), 0.0);
            self.sensors.push(Sensor {
                spec: spec.clone(),
                offset,
                previous: None,
                wrench,
            });
        }
    }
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
        (world, robot)
    }

    fn run(world: &mut World, robot: &mut SpawnedRobot, steps: usize) {
        for _ in 0..steps {
            world.step_fixed();
            robot.update_sensors(world);
        }
    }

    fn near(a: &[f32], b: &[f32], tol: f32) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() <= tol)
    }

    /// A 1 kg·m² rotor turned a quarter at rest, under 2 N·m: the joint reads
    /// as the model counts it, from 0 — θ = t², ω = 2t.
    #[test]
    fn joint_actuator_and_clock() {
        let (mut world, mut robot) = build(
            r#"<mujoco><worldbody><body name="base"><geom type="box" size=".1 .1 .1"/>
              <body name="rotor" euler="0 0 90"><joint name="j" axis="0 0 1"/>
                <inertial pos="0 0 0" mass="1" diaginertia="1 1 1"/></body></body></worldbody>
              <actuator><motor name="m" joint="j" gear="4"/></actuator>
              <sensor><jointpos name="q" joint="j"/><jointvel name="qd" joint="j"/>
                <actuatorpos name="len" actuator="m"/><actuatorfrc name="f" actuator="m" cutoff="0.4"/>
                <clock name="t"/><jointpos name="gone" joint="nothing"/></sensor></mujoco>"#,
            false,
        );
        assert_eq!(robot.sensor("q").unwrap(), [0.0], "0 at the model's pose");
        assert!(robot.sensor("gone").is_none());
        assert!(robot.warnings.iter().any(|w| w.contains("\"gone\"")));
        robot.set_control(&mut world, "m", 0.5);
        run(&mut world, &mut robot, 60);
        let t = world.time() as f32;
        assert!((t - 1.0).abs() < 1e-4 && near(robot.sensor("t").unwrap(), &[t], 1e-4));
        let q = robot.sensor("q").unwrap()[0];
        assert!((q - t * t).abs() < 0.03, "θ = t²: {q}");
        assert!((robot.sensor("qd").unwrap()[0] - 2.0 * t).abs() < 0.05);
        assert!(
            (robot.sensor("len").unwrap()[0] - 4.0 * q).abs() < 1e-4,
            "gear · q"
        );
        assert_eq!(robot.sensor("f").unwrap(), [0.4], "0.5, cut off at 0.4");
    }

    /// A box falls from 2 m onto a floor, site on its bottom face: in free
    /// fall the accelerometer reads nothing and the box drops as the
    /// integrator moves it (in the model's Z-up frame); at rest it reads g up, and the bottom feels its
    /// weight while the top feels nothing.
    #[test]
    fn falling_and_resting() {
        let (mut world, mut robot) = build(
            r#"<mujoco><worldbody><geom type="plane" size="0 0 1"/>
              <body name="box" pos="0 0 2"><freejoint/><inertial pos="0 0 0" mass="3" diaginertia=".1 .1 .1"/>
                <geom type="box" size=".2 .2 .2" mass="3"/>
                <site name="bottom" type="box" size=".25 .25 .02" pos="0 0 -.2"/>
                <site name="top" type="box" size=".25 .25 .02" pos="0 0 .2"/></body></worldbody>
              <sensor><accelerometer name="acc" site="bottom"/><velocimeter name="vel" site="bottom"/>
                <gyro name="gyro" site="bottom"/><framepos name="pos" objtype="xbody" objname="box"/>
                <touch name="floor" site="bottom"/><touch name="air" site="top"/></sensor></mujoco>"#,
            true,
        );
        let g = 9.81;
        run(&mut world, &mut robot, 30);
        let t = world.time() as f32;
        assert!(
            near(robot.sensor("acc").unwrap(), &[0.0, 0.0, 0.0], 0.05),
            "free fall: {:?}",
            robot.sensor("acc")
        );
        assert!(near(
            robot.sensor("vel").unwrap(),
            &[0.0, 0.0, -g * t],
            0.02
        ));
        // ½gt², as semi-implicit Euler sums it over n steps: g·dt²·n(n+1)/2.
        let (n, dt) = (30.0, world.timestep);
        let z = robot.sensor("pos").unwrap()[2];
        assert!(
            (z - (2.0 - g * dt * dt * n * (n + 1.0) / 2.0)).abs() < 1e-4,
            "{z}"
        );
        assert!(near(robot.sensor("gyro").unwrap(), &[0.0, 0.0, 0.0], 1e-4));

        run(&mut world, &mut robot, 240);
        assert!(
            near(robot.sensor("acc").unwrap(), &[0.0, 0.0, g], 0.05),
            "at rest: {:?}",
            robot.sensor("acc")
        );
        let weight = robot.sensor("floor").unwrap()[0];
        assert!((weight - 3.0 * g).abs() < 0.5, "m·g: {weight}");
        assert_eq!(robot.sensor("air").unwrap(), [0.0]);
    }

    /// Frame sensors in the model's frame; the subtree's centre of mass; a
    /// ball joint's rotation and spin in the child's frame.
    #[test]
    fn frames_subtrees_and_balls() {
        let (mut world, mut robot) = build(
            r#"<mujoco><worldbody><body name="a" pos="1 0 0" euler="0 0 90">
                <inertial pos="0 0 0" mass="1" diaginertia=".1 .1 .1"/>
                <body name="b" pos="2 0 0"><joint name="ball" type="ball"/>
                  <inertial pos="0 0 0" mass="3" diaginertia=".1 .1 .1"/></body></body></worldbody>
              <sensor><framepos name="bp" objtype="xbody" objname="b"/><framexaxis name="ax" objtype="xbody" objname="a"/>
                <framequat name="aq" objtype="xbody" objname="a"/><subtreecom name="com" body="a"/>
                <ballquat name="bq" joint="ball"/><ballangvel name="bw" joint="ball"/></sensor></mujoco>"#,
            false,
        );
        // b is 2 along a's X, which a's quarter turn points along +Y.
        assert!(
            near(robot.sensor("bp").unwrap(), &[1.0, 2.0, 0.0], 1e-5),
            "{:?}",
            robot.sensor("bp")
        );
        assert!(near(robot.sensor("ax").unwrap(), &[0.0, 1.0, 0.0], 1e-5));
        let h = std::f32::consts::FRAC_1_SQRT_2;
        assert!(
            near(robot.sensor("aq").unwrap(), &[h, 0.0, 0.0, h], 1e-5),
            "{:?}",
            robot.sensor("aq")
        );
        // (1·(1,0,0) + 3·(1,2,0)) / 4
        assert!(near(robot.sensor("com").unwrap(), &[1.0, 1.5, 0.0], 1e-5));
        assert!(near(
            robot.sensor("bq").unwrap(),
            &[1.0, 0.0, 0.0, 0.0],
            1e-5
        ));

        // Spin b about the world's up — the model's Z, b's Z too.
        let b = robot.bodies["b"];
        world
            .body_mut(b)
            .unwrap()
            .set_angular_velocity(Vector3::new(0.0, 1.0, 0.0));
        robot.update_sensors(&world);
        assert!(
            near(robot.sensor("bw").unwrap(), &[0.0, 0.0, 1.0], 1e-5),
            "{:?}",
            robot.sensor("bw")
        );
    }

    /// A 2 kg arm welded to a fixed base, its centre 0.5 m out along X: at
    /// its root the base holds up its weight and the moment of it, as
    /// MuJoCo's `cfrc_int` reads — no motion needed, all from the inertial.
    #[test]
    fn force_and_torque_on_a_cantilever() {
        let (mut world, mut robot) = build(
            r#"<mujoco><worldbody><body name="base"><geom type="box" size=".1 .1 .1"/>
              <body name="arm" pos=".1 0 0"><inertial pos=".5 0 0" mass="2" diaginertia=".01 .1 .1"/>
                <site name="root"/></body></body></worldbody>
              <sensor><force name="f" site="root"/><torque name="t" site="root"/></sensor></mujoco>"#,
            true,
        );
        run(&mut world, &mut robot, 2);
        let (m, g, l) = (2.0, 9.81, 0.5);
        assert!(
            near(robot.sensor("f").unwrap(), &[0.0, 0.0, m * g], 1e-3),
            "{:?}",
            robot.sensor("f")
        );
        assert!(
            near(robot.sensor("t").unwrap(), &[0.0, -m * g * l, 0.0], 1e-3),
            "{:?}",
            robot.sensor("t")
        );
    }

    /// A pendulum hanging at rest on its hinge: the parent holds up its
    /// weight, with no moment about the hinge.
    #[test]
    fn force_on_a_hanging_pendulum() {
        let (mut world, mut robot) = build(
            r#"<mujoco><worldbody><body name="base"><geom type="box" size=".1 .1 .1"/>
              <body name="bob" pos="0 0 -1"><joint name="j" axis="0 1 0" pos="0 0 1"/>
                <inertial pos="0 0 0" mass="3" diaginertia=".01 .01 .01"/>
                <site name="pivot" pos="0 0 1"/></body></body></worldbody>
              <sensor><force name="f" site="pivot"/><torque name="t" site="pivot"/></sensor></mujoco>"#,
            true,
        );
        run(&mut world, &mut robot, 120);
        assert!(
            near(robot.sensor("f").unwrap(), &[0.0, 0.0, 3.0 * 9.81], 0.05),
            "{:?}",
            robot.sensor("f")
        );
        assert!(
            near(robot.sensor("t").unwrap(), &[0.0, 0.0, 0.0], 0.05),
            "{:?}",
            robot.sensor("t")
        );
    }

    /// A box resting on the floor is held up by the contact, not by a
    /// parent: what its parent (the world) exerts on it is nothing.
    #[test]
    fn a_free_body_on_the_floor_reads_no_interaction() {
        let (mut world, mut robot) = build(
            r#"<mujoco><worldbody><geom type="plane" size="0 0 1"/>
              <body name="box" pos="0 0 .3"><freejoint/><inertial pos="0 0 0" mass="3" diaginertia=".1 .1 .1"/>
                <geom type="box" size=".2 .2 .2" mass="3"/><site name="s"/></body></worldbody>
              <sensor><force name="f" site="s"/><accelerometer name="acc" site="s"/></sensor></mujoco>"#,
            true,
        );
        run(&mut world, &mut robot, 240);
        assert!(
            near(robot.sensor("f").unwrap(), &[0.0, 0.0, 0.0], 0.3),
            "{:?}",
            robot.sensor("f")
        );
        // A second update at the same time keeps the accelerometer's reading.
        let before = robot.sensor("acc").unwrap().to_vec();
        robot.update_sensors(&world);
        assert_eq!(robot.sensor("acc").unwrap(), before);
    }

    /// A rotor spun up by a 2 N·m motor: the torque its parent exerts on it
    /// about the axis is the motor's, I·α.
    #[test]
    fn torque_on_a_driven_rotor() {
        let (mut world, mut robot) = build(
            r#"<mujoco><worldbody><body name="base"><geom type="box" size=".1 .1 .1"/>
              <body name="rotor"><joint name="j" axis="0 0 1"/>
                <inertial pos="0 0 0" mass="1" diaginertia="1 1 1"/><site name="hub"/></body></body></worldbody>
              <actuator><motor name="m" joint="j" gear="4"/></actuator>
              <sensor><torque name="t" site="hub"/></sensor></mujoco>"#,
            false,
        );
        robot.set_control(&mut world, "m", 0.5);
        run(&mut world, &mut robot, 30);
        let t = robot.sensor("t").unwrap();
        assert!((t[2] - 2.0).abs() < 0.05, "I·α = 2 N·m: {t:?}");
    }

    /// A box held 2 m up, its underside at 1.8 m, over a floor; a fin is
    /// welded on top of it (another model body, the same rigid body).
    #[test]
    fn rangefinders() {
        let (mut world, mut robot) = build(
            r#"<mujoco><worldbody><geom type="plane" size="0 0 1"/>
              <body name="box" pos="0 0 2"><geom type="box" size=".2 .2 .2"/>
                <site name="down" pos="0 0 -.2" zaxis="0 0 -1"/>
                <site name="up" pos="0 0 0"/>
                <site name="side" pos="0 0 0" zaxis="1 0 0"/>
                <body name="fin" pos="0 0 .5"><geom type="box" size=".05 .05 .1"/></body></body></worldbody>
              <sensor><rangefinder name="floor" site="down"/><rangefinder name="cut" site="down" cutoff="1"/>
                <rangefinder name="fin" site="up"/><rangefinder name="sky" site="side" cutoff="0.5"/></sensor></mujoco>"#,
            false,
        );
        // Read at spawn, before any step.
        assert!(
            near(robot.sensor("floor").unwrap(), &[1.8], 1e-4),
            "{:?}",
            robot.sensor("floor")
        );
        assert_eq!(robot.sensor("cut").unwrap(), [1.0], "cut off from above");
        // From inside the box: past its own body, to the fin's underside at 0.4.
        assert!(
            near(robot.sensor("fin").unwrap(), &[0.4], 1e-4),
            "{:?}",
            robot.sensor("fin")
        );
        // Nothing that way: −1, which a cutoff leaves alone.
        assert_eq!(robot.sensor("sky").unwrap(), [-1.0]);

        // It follows the body: lowered 0.5 m, the floor is 0.5 m nearer.
        let id = robot.bodies["box"];
        let at = world.body(id).unwrap().translation();
        world
            .body_mut(id)
            .unwrap()
            .set_translation(at - Vector3::new(0.0, 0.5, 0.0));
        world.step_fixed();
        robot.update_sensors(&world);
        assert!(
            near(robot.sensor("floor").unwrap(), &[1.3], 1e-3),
            "{:?}",
            robot.sensor("floor")
        );
    }

    /// A compass reads the field in its site's frame: MuJoCo's default
    /// `(0, -0.5, 0)` on an unturned site; turned a quarter about Z, the
    /// field's −Y lies along the site's +X. A model's own field is used.
    #[test]
    fn magnetometers() {
        let doc = |option: &str| {
            format!(
                r#"<mujoco>{option}<worldbody><body name="b"><geom size=".1"/>
                  <site name="flat"/><site name="turned" euler="0 0 90"/></body></worldbody>
                  <sensor><magnetometer name="a" site="flat"/><magnetometer name="b" site="turned"/></sensor></mujoco>"#
            )
        };
        let (_, robot) = build(&doc(""), false);
        assert!(
            near(robot.sensor("a").unwrap(), &[0.0, -0.5, 0.0], 1e-6),
            "{:?}",
            robot.sensor("a")
        );
        assert!(
            near(robot.sensor("b").unwrap(), &[-0.5, 0.0, 0.0], 1e-6),
            "{:?}",
            robot.sensor("b")
        );
        let (_, robot) = build(&doc(r#"<option magnetic="0.3 0 -0.4"/>"#), false);
        assert!(near(robot.sensor("a").unwrap(), &[0.3, 0.0, -0.4], 1e-6));
        assert!(near(robot.sensor("b").unwrap(), &[0.0, -0.3, -0.4], 1e-6));
    }

    /// A fixed tendon is its joints' coordinates times their coefficients.
    #[test]
    fn a_fixed_tendon() {
        let (mut world, mut robot) = build(
            r#"<mujoco><worldbody><body name="base"><geom type="box" size=".1 .1 .1"/>
              <body name="rotor"><joint name="j" axis="0 0 1"/><joint name="s" type="slide" axis="1 0 0"/>
                <inertial pos="0 0 0" mass="1" diaginertia="1 1 1"/></body></body></worldbody>
              <tendon><fixed name="mix"><joint joint="j" coef="2"/><joint joint="s" coef="-0.5"/></fixed></tendon>
              <actuator><motor name="spin" joint="j" gear="2"/><velocity name="push" joint="s" kv="50"/></actuator>
              <sensor><jointpos name="q" joint="j"/><jointpos name="x" joint="s"/><jointvel name="qd" joint="j"/>
                <jointvel name="xd" joint="s"/><tendonpos name="len" tendon="mix"/><tendonvel name="rate" tendon="mix"/></sensor></mujoco>"#,
            false,
        );
        robot.set_control(&mut world, "spin", 0.5);
        robot.set_control(&mut world, "push", 0.3);
        run(&mut world, &mut robot, 40);
        let r = |n: &str| robot.sensor(n).unwrap()[0];
        assert!(
            r("q") > 0.1 && r("x") > 0.05,
            "both moved: {} {}",
            r("q"),
            r("x")
        );
        assert!((r("len") - (2.0 * r("q") - 0.5 * r("x"))).abs() < 1e-5);
        assert!((r("rate") - (2.0 * r("qd") - 0.5 * r("xd"))).abs() < 1e-5);
    }

    /// A cable from a fixed site to one on a slider moving away at 0.5 m/s:
    /// its length grows, and its rate is the slider's speed.
    #[test]
    fn a_straight_cable() {
        let (mut world, mut robot) = build(
            r#"<mujoco><worldbody><site name="anchor"/>
              <body name="slider" pos="1 0 0"><joint name="s" type="slide" axis="1 0 0"/>
                <inertial pos="0 0 0" mass="1" diaginertia=".1 .1 .1"/><site name="eye"/></body></worldbody>
              <tendon><spatial name="cable"><site site="anchor"/><site site="eye"/></spatial></tendon>
              <actuator><velocity name="v" joint="s" kv="100"/></actuator>
              <sensor><tendonpos name="len" tendon="cable"/><tendonvel name="rate" tendon="cable"/>
                <jointpos name="x" joint="s"/></sensor></mujoco>"#,
            false,
        );
        assert!(near(robot.sensor("len").unwrap(), &[1.0], 1e-5));
        robot.set_control(&mut world, "v", 0.5);
        run(&mut world, &mut robot, 60);
        let x = robot.sensor("x").unwrap()[0];
        assert!(
            near(robot.sensor("len").unwrap(), &[1.0 + x], 1e-4),
            "{:?} vs {x}",
            robot.sensor("len")
        );
        assert!(
            near(robot.sensor("rate").unwrap(), &[0.5], 0.01),
            "{:?}",
            robot.sensor("rate")
        );
    }

    /// A cable from (−2, 0, 0) to (2, 0, 0) around a unit sphere at the
    /// origin runs two tangents of √3 and an arc of π/3; a pulley then adds a
    /// 4 m strand counted half.
    #[test]
    fn a_cable_around_a_sphere_and_a_pulley() {
        let (_, robot) = build(
            r#"<mujoco><worldbody><geom name="ball" size="1"/>
              <site name="a" pos="-2 0 0"/><site name="b" pos="2 0 0"/><site name="over" pos="0 0 2"/>
              <site name="c" pos="0 0 5"/><site name="d" pos="0 0 1"/></worldbody>
              <tendon><spatial name="cable"><site site="a"/><geom geom="ball" sidesite="over"/><site site="b"/>
                <pulley divisor="2"/><site site="c"/><site site="d"/></spatial>
                <spatial name="lost"><site site="nowhere"/></spatial></tendon>
              <sensor><tendonpos name="len" tendon="cable"/><tendonpos name="gone" tendon="lost"/></sensor></mujoco>"#,
            false,
        );
        let want = 2.0 * 3f32.sqrt() + std::f32::consts::PI / 3.0 + 4.0 / 2.0;
        assert!(
            near(robot.sensor("len").unwrap(), &[want], 1e-3),
            "{:?} vs {want}",
            robot.sensor("len")
        );
        assert!(robot.sensor("gone").is_none());
        assert!(robot.warnings.iter().any(|w| w.contains("\"lost\"")));
    }

    /// Frame sensors relative to another frame: b at (1, 2, 0) seen from a
    /// at (1, 0, 0) turned a quarter, a spinning at 1 rad/s and b still.
    #[test]
    fn frame_sensors_relative_to_another_frame() {
        let (mut world, mut robot) = build(
            r#"<mujoco><worldbody>
              <body name="a" pos="1 0 0" euler="0 0 90"><freejoint/><inertial pos="0 0 0" mass="1" diaginertia="1 1 1"/></body>
              <body name="b" pos="1 2 0"><freejoint/><inertial pos="0 0 0" mass="1" diaginertia="1 1 1"/></body></worldbody>
              <sensor><framepos name="p" objtype="xbody" objname="b" reftype="xbody" refname="a"/>
                <framequat name="q" objtype="xbody" objname="b" reftype="xbody" refname="a"/>
                <framelinvel name="v" objtype="xbody" objname="b" reftype="xbody" refname="a"/>
                <frameangvel name="w" objtype="xbody" objname="b" reftype="xbody" refname="a"/></sensor></mujoco>"#,
            false,
        );
        // The model's +Z is this world's +Y.
        world
            .body_mut(robot.bodies["a"])
            .unwrap()
            .set_angular_velocity(Vector3::new(0.0, 1.0, 0.0));
        robot.update_sensors(&world);
        let h = std::f32::consts::FRAC_1_SQRT_2;
        assert!(
            near(robot.sensor("p").unwrap(), &[2.0, 0.0, 0.0], 1e-5),
            "{:?}",
            robot.sensor("p")
        );
        assert!(
            near(robot.sensor("q").unwrap(), &[h, 0.0, 0.0, -h], 1e-5),
            "{:?}",
            robot.sensor("q")
        );
        assert!(
            near(robot.sensor("v").unwrap(), &[0.0, -2.0, 0.0], 1e-5),
            "{:?}",
            robot.sensor("v")
        );
        assert!(
            near(robot.sensor("w").unwrap(), &[0.0, 0.0, -1.0], 1e-5),
            "{:?}",
            robot.sensor("w")
        );
    }

    /// User sensors hold what the program writes; frame accelerations read
    /// gravity taken out (nothing in free fall) and a rotor's spin-up.
    #[test]
    fn user_and_frame_acceleration() {
        let (mut world, mut robot) = build(
            r#"<mujoco><worldbody>
              <body name="ball" pos="0 0 5"><freejoint/><inertial pos="0 0 0" mass="1" diaginertia="1 1 1"/></body>
              <body name="base" pos="3 0 0"><geom type="box" size=".1 .1 .1"/>
                <body name="rotor"><joint name="j" axis="0 0 1"/><inertial pos="0 0 0" mass="1" diaginertia="1 1 1"/></body></body>
              </worldbody>
              <actuator><motor name="m" joint="j" gear="4"/></actuator>
              <sensor><user name="u" dim="2"/><framelinacc name="fall" objtype="xbody" objname="ball"/>
                <frameangacc name="spin" objtype="xbody" objname="rotor"/></sensor></mujoco>"#,
            true,
        );
        assert!(robot.set_user_sensor("u", &[3.0, 4.0]));
        assert!(!robot.set_user_sensor("fall", &[1.0]), "not a user sensor");
        robot.set_control(&mut world, "m", 0.5);
        run(&mut world, &mut robot, 10);
        assert_eq!(
            robot.sensor("u").unwrap(),
            [3.0, 4.0],
            "kept through updates"
        );
        assert!(
            near(robot.sensor("fall").unwrap(), &[0.0, 0.0, 0.0], 0.05),
            "{:?}",
            robot.sensor("fall")
        );
        assert!(
            near(robot.sensor("spin").unwrap(), &[0.0, 0.0, 2.0], 0.05),
            "{:?}",
            robot.sensor("spin")
        );
    }

    /// A subtree's velocity is its momentum over its mass; its angular
    /// momentum, I·ω about its centre.
    #[test]
    fn subtree_velocity_and_momentum() {
        let (mut world, mut robot) = build(
            r#"<mujoco><worldbody>
              <body name="root" pos="0 0 1"><freejoint/><inertial pos="0 0 0" mass="1" diaginertia="1 1 1"/>
                <body name="car"><joint name="s" type="slide" axis="1 0 0"/><inertial pos="0 0 0" mass="3" diaginertia=".1 .1 .1"/></body></body>
              <body name="top" pos="5 0 1"><freejoint/><inertial pos="0 0 0" mass="2" diaginertia="1 2 3"/></body></worldbody>
              <sensor><subtreelinvel name="v" body="root"/><subtreeangmom name="l" body="top"/></sensor></mujoco>"#,
            false,
        );
        world
            .body_mut(robot.bodies["car"])
            .unwrap()
            .set_linear_velocity(Vector3::new(0.4, 0.0, 0.0));
        world
            .body_mut(robot.bodies["top"])
            .unwrap()
            .set_angular_velocity(Vector3::new(0.0, 1.0, 0.0));
        robot.update_sensors(&world);
        assert!(
            near(robot.sensor("v").unwrap(), &[0.3, 0.0, 0.0], 1e-5),
            "{:?}",
            robot.sensor("v")
        );
        assert!(
            near(robot.sensor("l").unwrap(), &[0.0, 0.0, 3.0], 1e-4),
            "{:?}",
            robot.sensor("l")
        );
    }

    /// Actuator forces at a joint and along a tendon; a limit's force when
    /// a motor holds the joint against it.
    #[test]
    fn actuator_and_limit_forces() {
        let (mut world, mut robot) = build(
            r#"<mujoco><worldbody><body name="base"><geom type="box" size=".1 .1 .1"/>
              <body name="rotor"><joint name="j" axis="0 0 1"/><inertial pos="0 0 0" mass="1" diaginertia="1 1 1"/></body>
              <body name="car" pos="0 2 0"><joint name="s" type="slide" axis="1 0 0" range="0 0.1"/>
                <inertial pos="0 0 0" mass="1" diaginertia=".1 .1 .1"/></body></body></worldbody>
              <tendon><fixed name="half"><joint joint="j" coef="0.5"/></fixed></tendon>
              <actuator><motor name="m" joint="j" gear="4"/><motor name="t" tendon="half" gear="2"/><motor name="push" joint="s"/></actuator>
              <sensor><jointactuatorfrc name="jf" joint="j"/><tendonactuatorfrc name="tf" tendon="half"/>
                <jointlimitfrc name="lf" joint="s"/><jointlimitpos name="lp" joint="s"/></sensor></mujoco>"#,
            false,
        );
        robot.set_control(&mut world, "m", 0.5);
        robot.set_control(&mut world, "t", 1.5);
        robot.set_control(&mut world, "push", 3.0);
        run(&mut world, &mut robot, 60);
        // 4·0.5 at the joint, plus the tendon's 2·1.5 through its 0.5.
        assert!(near(robot.sensor("tf").unwrap(), &[3.0], 1e-5));
        assert!(
            near(robot.sensor("jf").unwrap(), &[2.0 + 0.5 * 3.0], 1e-5),
            "{:?}",
            robot.sensor("jf")
        );
        assert!(
            near(robot.sensor("lf").unwrap(), &[3.0], 0.05),
            "held with 3 N: {:?}",
            robot.sensor("lf")
        );
        assert!(robot.sensor("lp").unwrap()[0] <= 0.0);
    }

    /// Inside a site, and the distances between geoms: to a plane, between
    /// spheres, and no further than the cutoff.
    #[test]
    fn inside_site_and_geom_distance() {
        let (_, robot) = build(
            r#"<mujoco><worldbody><geom name="floor" type="plane" size="0 0 1"/>
              <site name="box" type="box" size="1 1 1"/>
              <body name="in" pos="0.5 0 0"><geom name="a" size="0.1"/></body>
              <body name="out" pos="0 0 1.5"><geom name="b" size="0.3"/></body>
              <body name="far" pos="0 0 3"><geom name="c" size="0.5"/></body></worldbody>
              <sensor><insidesite name="yes" objtype="xbody" objname="in" site="box"/>
                <insidesite name="no" objtype="xbody" objname="out" site="box"/>
                <geomdist name="toplane" geom1="b" geom2="floor" cutoff="10"/>
                <geomfromto name="ft" geom1="b" geom2="floor" cutoff="10"/>
                <geomnormal name="n" geom1="b" geom2="floor" cutoff="10"/>
                <geomdist name="balls" body1="out" body2="far" cutoff="10"/>
                <geomfromto name="ft2" geom1="floor" geom2="b" cutoff="10"/>
                <geomdist name="cut" geom1="b" geom2="c" cutoff="0.5"/></sensor></mujoco>"#,
            false,
        );
        assert_eq!(robot.sensor("yes").unwrap(), [1.0]);
        assert_eq!(robot.sensor("no").unwrap(), [0.0]);
        assert!(
            near(robot.sensor("toplane").unwrap(), &[1.2], 1e-4),
            "{:?}",
            robot.sensor("toplane")
        );
        assert!(
            near(
                robot.sensor("ft").unwrap(),
                &[0.0, 0.0, 1.2, 0.0, 0.0, 0.0],
                1e-4
            ),
            "{:?}",
            robot.sensor("ft")
        );
        assert!(near(robot.sensor("n").unwrap(), &[0.0, 0.0, -1.0], 1e-4));
        assert!(
            near(robot.sensor("balls").unwrap(), &[1.5 - 0.8], 1e-3),
            "{:?}",
            robot.sensor("balls")
        );
        // The plane first: the same, from it.
        assert!(
            near(
                robot.sensor("ft2").unwrap(),
                &[0.0, 0.0, 0.0, 0.0, 0.0, 1.2],
                1e-4
            ),
            "{:?}",
            robot.sensor("ft2")
        );
        assert_eq!(
            robot.sensor("cut").unwrap(),
            [0.5],
            "farther than the cutoff"
        );
    }

    /// Energies: m·g·h and a spring's ½·k·q² potential, ½·m·v² kinetic.
    #[test]
    fn energies() {
        let (mut world, mut robot) = build(
            r#"<mujoco><worldbody>
              <body name="ball" pos="0 0 2"><freejoint/><inertial pos="0 0 0" mass="3" diaginertia="1 1 1"/></body>
              <body name="base" pos="5 0 0"><geom type="box" size=".1 .1 .1"/>
                <body name="arm"><joint name="h" axis="0 0 1" stiffness="4"/><inertial pos="0 0 0" mass="1" diaginertia="1 1 1"/></body></body>
              </worldbody>
              <keyframe><key name="bent" qpos="0 0 2 1 0 0 0 0.5"/></keyframe>
              <sensor><e_potential name="pe"/><e_kinetic name="ke"/></sensor></mujoco>"#,
            true,
        );
        robot.reset_to_keyframe(&mut world, "bent");
        world
            .body_mut(robot.bodies["ball"])
            .unwrap()
            .set_linear_velocity(Vector3::new(1.0, 0.0, 0.0));
        robot.update_sensors(&world);
        // The arm's mass sits at height 0; the ball's at 2.
        let pe = 3.0 * 9.81 * 2.0 + 0.5 * 4.0 * 0.25;
        assert!(
            near(robot.sensor("pe").unwrap(), &[pe], 1e-3),
            "{:?} vs {pe}",
            robot.sensor("pe")
        );
        assert!(
            near(robot.sensor("ke").unwrap(), &[1.5], 1e-4),
            "{:?}",
            robot.sensor("ke")
        );
    }

    /// A contact sensor on a box resting on the floor: four contacts, their
    /// normal forces summing to its weight; reduced to one, the net force on
    /// the floor, straight down.
    #[test]
    fn contact_sensor() {
        let (mut world, mut robot) = build(
            r#"<mujoco><worldbody><geom name="floor" type="plane" size="0 0 1"/>
              <body name="box" pos="0 0 .25"><freejoint/><inertial pos="0 0 0" mass="2" diaginertia=".1 .1 .1"/>
                <geom name="g" type="box" size=".2 .2 .2" mass="2"/></body></worldbody>
              <sensor><contact name="each" body1="box" geom2="floor" num="4" data="found force dist"/>
                <contact name="net" body1="box" geom2="floor" data="found force" reduce="netforce"/>
                <contact name="none" geom1="floor" geom2="floor"/></sensor></mujoco>"#,
            true,
        );
        run(&mut world, &mut robot, 120);
        let each = robot.sensor("each").unwrap();
        let mg = 2.0 * 9.81;
        let normal: f32 = each.chunks(5).map(|c| c[1]).sum();
        assert!(each.chunks(5).all(|c| c[0] == 4.0), "four found: {each:?}");
        assert!((normal - mg).abs() < 0.3, "weight: {normal}");
        assert!(
            each.chunks(5).all(|c| c[4].abs() < 0.01),
            "barely in: {each:?}"
        );
        assert!(
            near(robot.sensor("net").unwrap(), &[4.0, 0.0, 0.0, -mg], 0.3),
            "{:?}",
            robot.sensor("net")
        );
        assert_eq!(robot.sensor("none").unwrap(), [0.0]);
    }

    /// Simulated time advances a timestep per fixed step and rewinds with a
    /// snapshot.
    #[test]
    fn world_time() {
        let mut world = World::new();
        world.step_fixed();
        let saved = world.snapshot();
        world.step_fixed();
        assert!((world.time() - 2.0 * f64::from(world.timestep)).abs() < 1e-9);
        assert!(world.restore(&saved));
        assert!((world.time() - f64::from(world.timestep)).abs() < 1e-9);
    }
}
