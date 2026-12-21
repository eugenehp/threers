//! A [`RobotModel`] compiled into MuJoCo's arrays: bodies in tree order
//! after the world, joints and their degrees of freedom, geoms, sites,
//! tendons, actuators, equalities, sensors, and the constants MuJoCo's
//! `mj_setConst` works out at the model's pose (`qpos0`).

use super::math::*;
use std::sync::Arc;
use threers::loaders::robot::{
    ActuatorBias, ActuatorDynamics, ActuatorGain, ActuatorKind, ActuatorTarget, EqualityKind,
    Exact, FrictionMix, GeomExact, GeomSet, GeomShape, Inertial, InertialExact, Integrator,
    JacobianKind, RobotJointKind, RobotModel, SensorKind, SensorObject, SiteZone, Softness,
    SoftnessMix, SolverKind, TendonPath, TendonStep,
};
use threers::math::{Quaternion, Vector3};

/// An `f32` from the loader as the decimal it was written as.
pub(crate) fn f(x: f32) -> f64 {
    if x.is_finite() {
        format!("{x}").parse().unwrap_or(x as f64)
    } else {
        x as f64
    }
}

/// An angle the loader turned to radians in `f32`: when the value was
/// written as a short decimal of degrees, that decimal's radians in double
/// precision; else the `f32` as written.
pub(crate) fn fa(x: f32) -> f64 {
    let written = format!("{x}");
    let digits = |s: &str| {
        s.chars().filter(|c| c.is_ascii_digit()).count()
            - s.trim_start_matches(['-', '0', '.']).len().min(0)
    };
    let significant = |s: &str| {
        s.trim_start_matches('-')
            .trim_start_matches(['0', '.'])
            .chars()
            .filter(|c| c.is_ascii_digit())
            .count()
    };
    let _ = digits;
    if significant(&written) <= 6 {
        return f(x);
    }
    let deg = x as f64 * 180.0 / std::f64::consts::PI;
    for places in 0..=4 {
        let scale = 10f64.powi(places);
        let r = (deg * scale).round() / scale;
        let rad = r * (std::f64::consts::PI / 180.0);
        if (rad as f32) == x {
            return rad;
        }
    }
    f(x)
}

/// The compiler's `mjuu_normvec`: divided by the norm, left alone within
/// `mjEPS` of unit length.
pub(crate) fn uu_normvec(v: &mut V3) -> f64 {
    let nrm = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
    if nrm < 1e-14 {
        return 0.0;
    }
    let nrm = nrm.sqrt();
    if (nrm - 1.0).abs() > 1e-14 {
        for x in v.iter_mut() {
            *x /= nrm;
        }
    }
    nrm
}

fn v3(v: Vector3) -> V3 {
    [f(v.x), f(v.y), f(v.z)]
}

/// A pose's position and quaternion: the file's own numbers when the
/// loader kept them, else its `f32`s.
pub(super) fn pose64(p: &threers::loaders::robot::Pose) -> (V3, Q4) {
    match p.exact {
        // Already normalized as MuJoCo normalizes it.
        Some(e) => ([e[0], e[1], e[2]], [e[3], e[4], e[5], e[6]]),
        None => (v3(p.position), q4(p.rotation)),
    }
}

fn q4(q: Quaternion) -> Q4 {
    let mut out = [f(q.w), f(q.x), f(q.y), f(q.z)];
    normvec(&mut out);
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JointType {
    Free,
    Ball,
    Slide,
    Hinge,
}

impl JointType {
    pub fn nq(self) -> usize {
        match self {
            Self::Free => 7,
            Self::Ball => 4,
            _ => 1,
        }
    }

    pub fn nv(self) -> usize {
        match self {
            Self::Free => 6,
            Self::Ball => 3,
            _ => 1,
        }
    }
}

/// MuJoCo's geom types, in its order (collision functions are looked up by
/// the lower type first).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum GeomType {
    Plane = 0,
    HField = 1,
    Sphere = 2,
    Capsule = 3,
    Ellipsoid = 4,
    Cylinder = 5,
    Box = 6,
    Mesh = 7,
    /// A mesh colliding through its signed-distance octree (`mjGEOM_SDF`).
    Sdf = 8,
}

/// The softness of a constraint: `solref` and `solimp`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sol {
    pub solref: [f64; 2],
    pub solimp: [f64; 5],
}

impl Default for Sol {
    fn default() -> Self {
        Self {
            solref: [0.02, 1.0],
            solimp: [0.9, 0.95, 0.001, 0.5, 2.0],
        }
    }
}

impl Sol {
    /// With the element's numbers beyond single precision.
    fn exact(s: Softness, e: &Exact) -> Self {
        let f = |x: f32| e.get(x).unwrap_or_else(|| f(x));
        Self {
            solref: s.solref.map(f),
            solimp: s.solimp.map(f),
        }
    }
}

impl From<Softness> for Sol {
    fn from(s: Softness) -> Self {
        Self {
            solref: s.solref.map(f),
            solimp: s.solimp.map(f),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Body {
    pub name: String,
    pub parent: usize,
    pub rootid: usize,
    pub weldid: usize,
    pub pos: V3,
    pub quat: Q4,
    pub ipos: V3,
    pub iquat: Q4,
    pub mass: f64,
    pub inertia: V3,
    pub jntadr: usize,
    pub jntnum: usize,
    pub dofadr: usize,
    pub dofnum: usize,
    pub mocapid: Option<usize>,
    pub gravcomp: f64,
    pub subtreemass: f64,
    /// Translation and rotation inverse weights at `qpos0`.
    pub invweight0: [f64; 2],
    pub contype: u32,
    pub conaffinity: u32,
}

#[derive(Debug, Clone)]
pub struct Joint {
    pub name: String,
    pub ty: JointType,
    pub body: usize,
    pub qposadr: usize,
    pub dofadr: usize,
    pub pos: V3,
    pub axis: V3,
    pub limited: bool,
    pub range: [f64; 2],
    pub margin: f64,
    pub stiffness: f64,
    /// The spring's higher terms (`jnt_stiffnesspoly`).
    pub stiffness_poly: [f64; 2],
    pub limit: Sol,
    /// Gravity compensation reaches this joint through `qfrc_actuator`
    /// instead of `qfrc_passive` (`jnt_actgravcomp`).
    pub actgravcomp: bool,
    /// The clamp on the joint's total actuator force
    /// (`jnt_actfrclimited`, `jnt_actfrcrange`).
    pub actfrclimited: bool,
    pub actfrcrange: [f64; 2],
    /// The stretch its spring's rest follows past (`jnt_springyield`), and
    /// where that rest is in [`Data::plastic`](super::Data::plastic).
    pub springyield: f64,
    pub plasticadr: Option<usize>,
    /// An actuator on it has damping or armature of its own
    /// (`jnt_actuatorid`).
    pub actuator_passive: bool,
}

#[derive(Debug, Clone)]
pub struct Dof {
    pub body: usize,
    pub jnt: usize,
    pub parent: Option<usize>,
    pub armature: f64,
    pub damping: f64,
    /// The damper's higher terms (`dof_dampingpoly`).
    pub damping_poly: [f64; 2],
    pub frictionloss: f64,
    pub friction: Sol,
    pub invweight0: f64,
}

#[derive(Debug, Clone)]
pub struct Geom {
    pub name: String,
    pub ty: GeomType,
    /// An `sdf` geom's distance function, when a plugin gives it.
    pub sdf_plugin: Option<threers::loaders::robot::SdfPlugin>,
    pub body: usize,
    pub pos: V3,
    pub quat: Q4,
    pub size: V3,
    pub rbound: f64,
    pub contype: u32,
    pub conaffinity: u32,
    pub condim: usize,
    pub priority: i32,
    pub sol: Sol,
    pub friction: V3,
    pub margin: f64,
    pub gap: f64,
    /// A constant pull along its contacts' normals (`geom_adhesion`).
    pub adhesion: f64,
    /// Its surface's velocity in its frame, linear then angular
    /// (`geom_surfacevel`).
    pub surfacevel: [f64; 6],
    /// A mesh geom's mesh, compiled as MuJoCo compiles it (the geom's
    /// frame has taken in the mesh's own).
    pub mesh: Option<Arc<super::mesh::MeshData>>,
    /// The fluid model's coefficients, for `fluidshape="ellipsoid"`.
    pub fluid: Option<[f64; 5]>,
    /// A height field's samples.
    /// Wholly transparent, which rays pass through.
    pub invisible: bool,
    pub hfield: Option<Arc<threers::loaders::robot::RobotHeightField>>,
    /// MuJoCo's own box around the geom (`geom_aabb`: centre, half-sizes,
    /// in its frame), when the model came compiled (an MJB file).
    pub aabb: Option<[f64; 6]>,
}

impl Geom {
    /// The semi-axes of the ellipsoid the fluid model takes the geom for
    /// (`mju_geomSemiAxes`).
    pub fn semi_axes(&self) -> V3 {
        let s = self.size;
        match self.ty {
            GeomType::Sphere => [s[0]; 3],
            GeomType::Capsule => [s[0], s[0], s[1] + s[0]],
            GeomType::Cylinder => [s[0], s[0], s[1]],
            _ => s,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Site {
    pub name: String,
    pub body: usize,
    pub pos: V3,
    pub quat: Q4,
    pub zone: SiteZone,
    /// The zone's numbers beyond single precision.
    pub exact: Exact,
    /// A mesh site's mesh (`site_dataid`): its volume the convex hull, in
    /// the mesh's frame within the site's.
    pub mesh: Option<Arc<super::mesh::MeshData>>,
}

#[derive(Debug, Clone)]
pub enum Wrap {
    Joint {
        dof: usize,
        qposadr: usize,
        coef: f64,
    },
    Site(usize),
    Geom {
        geom: usize,
        side: Option<usize>,
    },
    /// A cylinder the tendon winds on, anchored at the site before: its
    /// winding angle at `qpos0` in its hinge's sense.
    Spool {
        geom: usize,
        wind: f64,
    },
    Pulley(f64),
}

/// Which tension the tendon's own force is, when friction makes it differ
/// along the path (`mjtTendonRef`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TensionRef {
    #[default]
    Mean,
    First,
    Last,
}

#[derive(Debug, Clone)]
pub struct Tendon {
    pub name: String,
    pub spatial: bool,
    pub wraps: Vec<Wrap>,
    pub limited: bool,
    pub range: [f64; 2],
    pub margin: f64,
    pub stiffness: f64,
    pub damping: f64,
    /// The spring's and damper's higher terms (`tendon_stiffnesspoly`,
    /// `tendon_dampingpoly`).
    pub stiffness_poly: [f64; 2],
    pub damping_poly: [f64; 2],
    pub frictionloss: f64,
    pub armature: f64,
    /// The spring's dead band: rest when the length is between these.
    pub lengthspring: [f64; 2],
    /// The actuators' total force on it, when limited
    /// (`tendon_actfrcrange`).
    pub actfrcrange: Option<[f64; 2]>,
    pub limit: Sol,
    pub friction: Sol,
    pub length0: f64,
    pub invweight0: f64,
    /// Belt friction (`wrap_capstan`), a coefficient per step of the path
    /// (empty without any), its bends' count and first place in the
    /// capstan arrays, and which segment's tension `ten_J` pulls with.
    pub capstan: Vec<f64>,
    pub capnum: usize,
    pub capadr: usize,
    pub tensionref: TensionRef,
    /// The spring's yield (`tendon_springyield`), and where its rest
    /// lengths are in [`Data::plastic`](super::Data::plastic).
    pub springyield: f64,
    pub plasticadr: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Trn {
    Joint(usize),
    /// A joint whose ball or free wrench is in the parent's frame
    /// (`mjTRN_JOINTINPARENT`).
    JointInParent(usize),
    /// A slider-crank (`mjTRN_SLIDERCRANK`): the crank site, the slider
    /// site (moving along its z axis), the rod's length.
    SliderCrank {
        crank: usize,
        slider: usize,
        rod: f64,
    },
    Tendon(usize),
    Site {
        site: usize,
        refsite: Option<usize>,
    },
    Body(usize),
    /// A ball joint's orientation, as an exponential map (`mjTRN_SO3`).
    So3Joint(usize),
    /// A site's orientation relative to another's (`mjTRN_SO3`).
    So3Site {
        site: usize,
        refsite: usize,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Dyn {
    None,
    Integrator,
    Filter(f64),
    FilterExact(f64),
    Muscle([f64; 3]),
    /// The built-in PID's states, slew then integral (`mjDYN_PID`; `dynprm`).
    Pid([f64; 10]),
    /// A DC motor's states (`mjDYN_DCMOTOR`; `dynprm`).
    DcMotor([f64; 10]),
    /// A program's (`mjDYN_USER`, [`Model::callbacks`]); held without one.
    User,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Gain {
    Fixed(f64),
    Affine([f64; 3]),
    Muscle([f64; 9]),
    /// The built-in PID: its integral gain first (`mjGAIN_PID`; `gainprm`).
    Pid([f64; 10]),
    /// A DC motor's electrical model (`mjGAIN_DCMOTOR`; `gainprm`).
    DcMotor([f64; 10]),
    /// The geodesic servo's stiffness (`mjGAIN_SO3`).
    So3(f64),
    /// A program's (`mjGAIN_USER`); 1 without one.
    User,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Bias {
    None,
    Affine([f64; 3]),
    Muscle([f64; 9]),
    /// A DC motor's back-EMF, cogging and friction (`mjBIAS_DCMOTOR`; `biasprm`).
    DcMotor([f64; 10]),
    /// The geodesic servo's constant and damping (`mjBIAS_SO3`; `biasprm[0..3]`).
    So3([f64; 3]),
    /// A program's (`mjBIAS_USER`); 0 without one.
    User,
}

#[derive(Debug, Clone)]
pub struct Actuator {
    pub name: String,
    /// Its group, which `disableactuator` can switch off.
    pub group: i32,
    pub trn: Trn,
    pub gear: [f64; 6],
    pub dynamics: Dyn,
    pub gain: Gain,
    pub bias: Bias,
    pub ctrlrange: Option<[f64; 2]>,
    pub forcerange: Option<[f64; 2]>,
    pub actrange: Option<[f64; 2]>,
    /// Its controls in `ctrl` (`actuator_ctrladr`, `actuator_ctrlnum`), the
    /// built-in PID's inputs (bits: position, velocity, feed-forward), and
    /// each control's range (the first is `ctrlrange`).
    pub ctrladr: usize,
    pub ctrlnum: usize,
    pub ctrlspec: u8,
    pub ctrlranges: Vec<Option<[f64; 2]>>,
    /// Its outputs in the actuator length, velocity, moment and force
    /// arrays (`actuator_outadr`, `actuator_outnum`): three for an SO(3)
    /// servo, one otherwise.
    pub outadr: usize,
    pub outnum: usize,
    /// Each output's `length0` and `acc0`.
    pub length0s: Vec<f64>,
    pub acc0s: Vec<f64>,
    /// Its first activation, when it has dynamics, and how many.
    pub actadr: Option<usize>,
    pub actnum: usize,
    /// Its force from the activation after this step (`actearly`).
    pub actearly: bool,
    /// It acts on its control this long ago, kept in `nsample` samples at
    /// `historyadr` and read held, linear or cubic (`interp` 0, 1, 2).
    pub delay: f64,
    pub nsample: usize,
    pub interp: u8,
    pub historyadr: Option<usize>,
    /// MuJoCo's `mujoco.pid` plugin, and the first of its activation slots
    /// (the integral, then the last control), ahead of `actadr`'s.
    pub pid: Option<threers::loaders::robot::PidPlugin>,
    pub pid_adr: usize,
    pub lengthrange: [f64; 2],
    pub acc0: f64,
    pub length0: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EqType {
    Connect,
    Weld,
    Joint,
    Tendon,
    /// Every non-rigid edge of a flex held at its length (`mjEQ_FLEX`).
    Flex,
    /// A cloth's vertices' strain invariants held at zero (`mjEQ_FLEXVERT`).
    FlexVert,
    /// One element of an interpolated flex held to its rest shape, mode by
    /// mode (`mjEQ_FLEXSTRAIN`; `data` its cell, or its face then -1).
    FlexStrain,
}

#[derive(Debug, Clone)]
pub struct Equality {
    pub name: String,
    pub ty: EqType,
    /// Bodies, sites (when `sites`), joints or tendons; `obj2` may be the
    /// world (body 0) or, for joints and tendons, absent.
    pub obj1: usize,
    pub obj2: Option<usize>,
    pub sites: bool,
    /// MuJoCo's `eq_data`: anchors, relative pose, polynomial, torque
    /// scale, and whether `mj_setConst` works out a weld's relative pose.
    pub data: [f64; 12],
    pub sol: Sol,
    pub active0: bool,
}

#[derive(Debug, Clone)]
pub struct Pair {
    /// The frictional rows' `solref`; zeros for the normal's.
    pub solreffriction: [f64; 2],
    pub geom1: usize,
    pub geom2: usize,
    pub condim: usize,
    pub friction: [f64; 5],
    pub margin: f64,
    pub gap: f64,
    pub adhesion: f64,
    pub sol: Sol,
}

/// What a sensor's frame or object is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Obj {
    /// A body's inertial frame (MuJoCo's `body`).
    Body(usize),
    /// A body's own frame (`xbody`).
    XBody(usize),
    Geom(usize),
    Site(usize),
    Camera(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stage {
    Pos,
    Vel,
    Acc,
}

/// One side of a distance sensor: a geom, or a site's volume
/// (`mj_objectDistance`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DistObj {
    Geom(usize),
    Site(usize),
}

#[derive(Debug, Clone)]
pub enum SensorType {
    JointPos(usize),
    JointVel(usize),
    BallQuat(usize),
    BallAngVel(usize),
    ActuatorPos(usize),
    ActuatorVel(usize),
    ActuatorFrc(usize),
    JointActuatorFrc(usize),
    TendonActuatorFrc(usize),
    TendonPos(usize),
    TendonVel(usize),
    FramePos(Obj),
    FrameQuat(Obj),
    FrameAxis(Obj, usize),
    FrameLinVel(Obj),
    FrameAngVel(Obj),
    FrameLinAcc(Obj),
    FrameAngAcc(Obj),
    SubtreeCom(usize),
    SubtreeLinVel(usize),
    SubtreeAngMom(usize),
    Gyro(usize),
    Velocimeter(usize),
    Accelerometer(usize),
    Force(usize),
    Torque(usize),
    Touch(usize),
    Magnetometer(usize),
    Rangefinder(usize),
    /// A site's ray, or a camera's, a pixel each: the bits of
    /// `mjtRayDataField` it reports.
    Rays(Obj, u8),
    /// The `touch_grid` plugin's: a site, the grid's size, its field of view
    /// in degrees, how far it bunches at the middle, and its channels.
    TouchGrid(usize, [usize; 2], [f64; 2], f64, usize),
    JointLimitPos(usize),
    JointLimitVel(usize),
    JointLimitFrc(usize),
    TendonLimitPos(usize),
    TendonLimitVel(usize),
    TendonLimitFrc(usize),
    GeomDist(Vec<DistObj>, Vec<DistObj>, f64),
    /// 1 when the object's position is inside the site's volume, else 0.
    /// The object, the site, and whether the enclosed form (`intprm[0]`).
    InsideSite(Obj, usize, bool),
    /// A site's position on a camera's image, in pixels (2).
    CamProjection(usize, usize),
    GeomNormal(Vec<DistObj>, Vec<DistObj>, f64),
    GeomFromTo(Vec<DistObj>, Vec<DistObj>, f64),
    EnergyPotential,
    EnergyKinetic,
    Clock,
    /// MuJoCo's contact sensor: contacts matching both objects (either
    /// may be absent), up to `num` slots of the fields `data` selects
    /// (found, force, torque, dist, pos, normal, tangent, linvel,
    /// angvel), reduced by
    /// `reduce` (0 none, 1 mindist, 2 maxforce, 3 netforce).
    Contact {
        obj1: Option<ContactObj>,
        obj2: Option<ContactObj>,
        data: [bool; 9],
        num: usize,
        reduce: u8,
    },
    /// Taxels at a mesh's vertices (in its own frame), placed by a geom.
    Tactile {
        geom: usize,
        taxels: Arc<Vec<[f32; 3]>>,
        /// Each taxel's frame — normal, then the two tangents the slip
        /// channels read — when the mesh has three normals per vertex, and
        /// the mesh's principal-frame rotation they are turned by.
        frames: Option<Arc<Vec<[f32; 3]>>>,
        quat: Q4,
    },
    User,
}

/// What a contact sensor matches a contact's side against.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContactObj {
    Geom(usize),
    Body(usize),
    /// A body and everything below it.
    Subtree(usize),
    /// Contacts whose position is inside the site's volume.
    Site(usize),
}

#[derive(Debug, Clone)]
pub struct Sensor {
    pub name: String,
    pub ty: SensorType,
    pub reference: Option<Obj>,
    pub dim: usize,
    pub adr: usize,
    pub stage: Stage,
    pub cutoff: f64,
    /// It reports its reading this long ago, from `nsample` samples at
    /// `historyadr` (see [`Actuator::delay`]); it reads only every
    /// `interval[0]` seconds, phase `interval[1]`.
    pub delay: f64,
    pub interval: [f64; 2],
    pub nsample: usize,
    pub interp: u8,
    pub historyadr: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cone {
    Pyramidal,
    Elliptic,
}

#[derive(Debug, Clone)]
pub struct Options {
    pub timestep: f64,
    pub gravity: V3,
    pub wind: V3,
    pub magnetic: V3,
    pub density: f64,
    pub viscosity: f64,
    pub integrator: Integrator,
    pub cone: Cone,
    pub impratio: f64,
    pub solver: SolverKind,
    pub iterations: usize,
    pub tolerance: f64,
    pub ls_iterations: usize,
    pub ls_tolerance: f64,
    pub noslip_iterations: usize,
    pub noslip_tolerance: f64,
    pub ccd_tolerance: f64,
    pub ccd_iterations: usize,
    pub sdf_iterations: usize,
    pub sdf_initpoints: usize,
    /// Actuator groups switched off, one bit each (`disableactuator`).
    pub disableactuator: u32,
    /// How two geoms' frictions and softness make their contact's.
    pub fricmix: FrictionMix,
    pub solmix: SoftnessMix,
    pub jacobian: JacobianKind,
    pub o_margin: f64,
    pub o_sol: Sol,
    pub o_friction: [f64; 5],
    /// `<flag>`s: which of MuJoCo's stages are on.
    pub constraint: bool,
    pub equality: bool,
    pub frictionloss: bool,
    pub limit: bool,
    pub contact: bool,
    pub spring: bool,
    pub damper: bool,
    pub gravity_on: bool,
    pub clampctrl: bool,
    pub warmstart: bool,
    pub filterparent: bool,
    /// Bodies of several geoms meet through their trees.
    pub midphase: bool,
    pub actuation: bool,
    pub refsafe: bool,
    pub sensor: bool,
    pub eulerdamp: bool,
    pub override_contacts: bool,
    pub energy: bool,
    pub nativeccd: bool,
    pub multiccd: bool,
    pub island: bool,
    pub sleep: bool,
    pub sleep_tolerance: f64,
    pub invdiscrete: bool,
    /// The rows' diagonal worked out rather than estimated.
    pub diagexact: bool,
    /// Contacts ahead of a fast geom, before it can pass through another.
    pub speculative: bool,
    pub fwdinv: bool,
    /// Reset a state gone bad.
    pub autoreset: bool,
    /// The noslip pass on the primal, after CG and Newton.
    pub primalnoslip: bool,
    /// Every flex's contacts by the IPC step (`flag ipc`, deprecated for
    /// the flexes' own `ipc`).
    pub ipc: bool,
}

/// A camera (`cam_*`): its body and frame there, how it moves
/// (`cam_mode`: 0 fixed, 1 track, 2 trackcom, 3 targetbody, 4
/// targetbodycom) and what it projects with; the reference offsets
/// `set_const` records (`cam_pos0`, `cam_poscom0`, `cam_mat0`).
#[derive(Debug, Clone)]
pub struct Camera {
    pub name: String,
    pub body: usize,
    pub pos: V3,
    pub quat: Q4,
    pub mode: u8,
    pub target: Option<usize>,
    pub fovy: f64,
    pub resolution: [i32; 2],
    pub orthographic: bool,
    pub intrinsic: [f32; 4],
    pub sensorsize: [f32; 2],
    pub pos0: V3,
    pub poscom0: V3,
    pub mat0: M3,
}

/// A keyframe as MuJoCo keeps it (`key_*`).
#[derive(Debug, Clone, Default)]
pub struct KeyExact {
    pub time: f64,
    pub qpos: Vec<f64>,
    pub qvel: Vec<f64>,
    pub act: Vec<f64>,
    pub ctrl: Vec<f64>,
    pub mpos: Vec<f64>,
    pub mquat: Vec<f64>,
    pub plastic: Vec<f64>,
}

/// A program's actuator dynamics, gain and bias, for actuators of the
/// `user` types (MuJoCo's `mjcb_act_dyn`, `mjcb_act_gain`, `mjcb_act_bias`):
/// each given the model, the data and the actuator. The dynamics' value is
/// the activation's rate when the actuator has one activation; with more it
/// writes `act_dot` itself. Without one, as in MuJoCo, the activation holds,
/// the gain is 1 and the bias 0.
#[derive(Clone, Default)]
pub struct ActCallbacks {
    pub dynamics: Option<Arc<dyn Fn(&Model, &mut super::Data, usize) -> f64 + Send + Sync>>,
    pub gain: Option<Arc<dyn Fn(&Model, &super::Data, usize) -> f64 + Send + Sync>>,
    pub bias: Option<Arc<dyn Fn(&Model, &super::Data, usize) -> f64 + Send + Sync>>,
}

impl std::fmt::Debug for ActCallbacks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ActCallbacks")
            .field("dynamics", &self.dynamics.is_some())
            .field("gain", &self.gain.is_some())
            .field("bias", &self.bias.is_some())
            .finish()
    }
}

/// A skin (`skin_*`): vertices bound to bodies' poses, its weights
/// normalized per vertex and its bind quaternions unit, as compiled.
#[derive(Debug, Clone)]
pub struct Skin {
    pub name: String,
    pub group: i32,
    pub rgba: [f32; 4],
    pub inflate: f32,
    pub vert: Vec<[f32; 3]>,
    pub texcoord: Vec<[f32; 2]>,
    pub face: Vec<[usize; 3]>,
    pub bones: Vec<SkinBone>,
}

/// A skin's bone: its body, bind pose and weighted vertices.
#[derive(Debug, Clone)]
pub struct SkinBone {
    pub body: usize,
    pub bindpos: [f32; 3],
    pub bindquat: [f32; 4],
    pub vertid: Vec<usize>,
    pub vertweight: Vec<f32>,
}

/// A light on a body (`light_*`), its frame kept as a camera's is.
#[derive(Debug, Clone)]
pub struct Light {
    pub name: String,
    pub body: usize,
    pub target: Option<usize>,
    /// `mjtCamLight`: fixed, track, trackcom, targetbody, targetbodycom.
    pub mode: u8,
    pub directional: bool,
    pub castshadow: bool,
    pub active: bool,
    pub pos: V3,
    pub dir: V3,
    /// Offsets and direction at the reference pose (`light_pos0`,
    /// `light_poscom0`, `light_dir0`).
    pub pos0: V3,
    pub poscom0: V3,
    pub dir0: V3,
    pub attenuation: [f32; 3],
    pub cutoff: f32,
    pub exponent: f32,
    pub ambient: [f32; 3],
    pub diffuse: [f32; 3],
    pub specular: [f32; 3],
    pub intensity: f32,
    pub range: f32,
}

/// A compiled model.
#[derive(Debug, Clone)]
pub struct Model {
    /// What a program computes for `user` actuators.
    pub callbacks: ActCallbacks,
    /// Each body's geoms' hierarchy (`body_bvhadr`), empty without
    /// colliding geoms.
    pub body_bvh: Vec<super::sdf_build::Bvh>,
    /// What of the discrete integrator's metric is fixed with the model.
    pub efm: Option<super::efm::EfmConst>,
    pub nq: usize,
    pub nv: usize,
    pub na: usize,
    /// Controls (`nu`): an actuator may take several.
    pub nu: usize,
    /// Actuator force outputs (`nout`).
    pub nout: usize,
    /// The delays' history buffers' total length (`nhistory`).
    pub nhistory: usize,
    /// Frictional bends of all tendons (`ncap`).
    pub ncap: usize,
    /// The joints' and tendons' part of `nplastic`.
    pub nplastic: usize,
    pub nmocap: usize,
    pub nsensordata: usize,
    pub bodies: Vec<Body>,
    pub joints: Vec<Joint>,
    pub dofs: Vec<Dof>,
    pub geoms: Vec<Geom>,
    pub sites: Vec<Site>,
    pub cameras: Vec<Camera>,
    /// Lights (`light_*`): drawn, not simulated, but placed by
    /// `mj_camlight` as MuJoCo places them.
    pub lights: Vec<Light>,
    /// Skins, for drawing (`skin::vertices`).
    pub skins: Vec<Skin>,
    pub tendons: Vec<Tendon>,
    pub actuators: Vec<Actuator>,
    pub equalities: Vec<Equality>,
    pub pairs: Vec<Pair>,
    /// Body pairs (sorted) that never collide.
    pub excludes: Vec<(usize, usize)>,
    pub sensors: Vec<Sensor>,
    pub qpos0: Vec<f64>,
    pub qpos_spring: Vec<f64>,
    pub opt: Options,
    /// Mean diagonal of the mass matrix at `qpos0`: the solver's scale.
    pub meaninertia: f64,
    /// Kinematic trees: each dof's, each body's (none for bodies welded to
    /// the world), and each tree's dofs.
    pub dof_treeid: Vec<usize>,
    pub body_treeid: Vec<Option<usize>>,
    pub tree_dofadr: Vec<usize>,
    pub tree_dofnum: Vec<usize>,
    /// The mass matrix's sparsity, as MuJoCo lays it out: each dof's
    /// ancestors, none for a dof of a "simple" body (whose block of the
    /// mass matrix is diagonal).
    pub dof_ancestors: Vec<Vec<usize>>,
    /// MuJoCo's `body_simple`: 0, 1 (diagonal mass-matrix block), or 2
    /// (that, and moved by slides alone).
    pub body_simple: Vec<u8>,
    /// MuJoCo's `body_sameframe`, `geom_sameframe` and `site_sameframe`
    /// (`mjtSameFrame`: 0 none, 1 body, 2 inertia, 3 body's rotation,
    /// 4 inertia's rotation), as `mj_setConst` classifies them: the frames
    /// kinematics copies instead of computing.
    pub body_sameframe: Vec<u8>,
    pub geom_sameframe: Vec<u8>,
    pub site_sameframe: Vec<u8>,
    /// The velocity derivative's sparsity (`D_colind`): each dof's chain
    /// of ancestors, itself and descendants, sorted.
    pub dof_d_rows: Vec<Vec<usize>>,
    /// Sleeping (`engine_sleep.c`): each tree's policy (MuJoCo's
    /// `mjtSleepPolicy`), its bodies, each dof's length scale for the
    /// velocity test (`dof_length`), and the trees each tendon spans.
    pub tree_sleep_policy: Vec<u8>,
    /// A simple body's dofs' fixed mass-matrix diagonal, worked out at
    /// `qpos0` (`dof_M0`).
    pub dof_m0: Vec<f64>,
    pub tree_bodyadr: Vec<usize>,
    pub tree_bodynum: Vec<usize>,
    pub dof_length: Vec<f64>,
    pub tendon_trees: Vec<Vec<usize>>,
    /// The dofs each tendon's Jacobian has columns for, zero or not
    /// (`ten_J_colind`).
    pub ten_cols: Vec<Vec<usize>>,
    /// Each robot-model body's index here.
    pub body_of: Vec<usize>,
    pub keyframes: Vec<threers::loaders::robot::RobotKeyframe>,
    /// The keyframes in double precision, when the model came compiled
    /// (an MJB file); `reset_to_keyframe` prefers them.
    pub keyframes_exact: Vec<KeyExact>,
    /// Flexes (deformables).
    pub flexes: Vec<super::flex::Flex>,
    /// What the compiler could not carry over.
    pub warnings: Vec<String>,
}

/// What a spatial tendon's path may be (`mjCTendon::Compile`,
/// `CheckChainGeom`, `CheckSpoolGeom`): the checks the port's own paths
/// rely on.
#[allow(clippy::too_many_arguments)]
fn check_path(
    name: &str,
    wraps: &[Wrap],
    capstan: &[f64],
    armature: f64,
    bodies: &[Body],
    joints: &[Joint],
    geoms: &[Geom],
    sites: &[Site],
) -> Result<(), String> {
    let err = |what: String| Err(format!("tendon {name:?}: {what}"));
    let n = wraps.len();
    let mut nbend = 0;
    for (i, &mu) in capstan.iter().enumerate() {
        if !(0.0..=1e10).contains(&mu) {
            return err(format!("capstan must be in [0, 1e10] (pos {i})"));
        }
        if mu > 0.0 {
            match wraps[i] {
                Wrap::Spool { .. } => {
                    return err(format!("capstan is not supported on spool wraps (pos {i})"));
                }
                Wrap::Site(_) | Wrap::Geom { .. } => {}
                _ => {
                    return err(format!(
                        "capstan is only supported on site and geom wraps (pos {i})"
                    ));
                }
            }
            if i == 0 || i + 1 == n {
                return err(format!("capstan cannot be set on path endpoints (pos {i})"));
            }
            nbend += 1;
        }
    }
    if nbend > 8 {
        return err("at most 8 frictional bends supported per tendon".into());
    }
    if nbend > 0 && wraps.iter().any(|w| matches!(w, Wrap::Pulley(_))) {
        return err("pulley is not supported with capstan friction".into());
    }
    let plain = |i: usize| matches!(wraps.get(i), Some(Wrap::Geom { .. }));
    for i in 0..n {
        let (geom, spool) = match wraps[i] {
            Wrap::Geom { geom, .. } => (geom, false),
            Wrap::Spool { geom, .. } => (geom, true),
            _ => continue,
        };
        let prev = i > 0 && matches!(wraps[i - 1], Wrap::Geom { .. } | Wrap::Spool { .. });
        let site = |i: usize| matches!(wraps.get(i), Some(Wrap::Site(_)));
        if i == 0 || (!prev && !site(i - 1)) || (!plain(i + 1) && !site(i + 1)) {
            return err(format!("geom at pos {i} not bracketed by sites"));
        }
        if armature > 0.0 {
            return err("geom wrapping not supported by tendon armature".into());
        }
        if spool && prev {
            return err(format!(
                "geom at pos {i} has turns, it cannot follow another geom"
            ));
        }
        // In a chain only cylinders wrap, on the side of a site.
        if (prev || plain(i + 1)) && geoms[geom].ty != GeomType::Cylinder {
            return err(format!(
                "geom at pos {i} is in a wrapping chain, which only supports cylinders"
            ));
        }
        if (prev || plain(i + 1)) && matches!(wraps[i], Wrap::Geom { side: None, .. }) {
            return err(format!(
                "geom at pos {i} is in a wrapping chain and needs a sidesite"
            ));
        }
        if spool {
            let b = geoms[geom].body;
            if geoms[geom].ty != GeomType::Cylinder {
                return err(format!("geom at pos {i} has turns but is not a cylinder"));
            }
            if !matches!(wraps[i - 1], Wrap::Site(s) if sites[s].body == b) {
                return err(format!(
                    "geom at pos {i} has turns, the site before it must be in the body of the geom"
                ));
            }
            let (adr, num) = (bodies[b].jntadr, bodies[b].jntnum);
            if num == 0 || joints[adr + num - 1].ty != JointType::Hinge {
                return err(format!(
                    "geom at pos {i} has turns, the last joint of its body must be a hinge"
                ));
            }
        }
    }
    Ok(())
}

impl Model {
    pub fn body(&self, name: &str) -> Option<usize> {
        self.bodies.iter().position(|b| b.name == name)
    }

    pub fn joint(&self, name: &str) -> Option<usize> {
        self.joints.iter().position(|j| j.name == name)
    }

    pub fn geom(&self, name: &str) -> Option<usize> {
        self.geoms.iter().position(|g| g.name == name)
    }

    pub fn site(&self, name: &str) -> Option<usize> {
        self.sites.iter().position(|s| s.name == name)
    }

    pub fn tendon(&self, name: &str) -> Option<usize> {
        self.tendons.iter().position(|t| t.name == name)
    }

    pub fn actuator(&self, name: &str) -> Option<usize> {
        self.actuators.iter().position(|a| a.name == name)
    }

    pub fn sensor(&self, name: &str) -> Option<usize> {
        self.sensors.iter().position(|s| s.name == name)
    }

    /// Whether actuator `i`'s group is switched off (`mj_actuatorDisabled`).
    pub fn actuator_disabled(&self, i: usize) -> bool {
        let g = self.actuators[i].group;
        (0..=30).contains(&g) && self.opt.disableactuator & (1 << g) != 0
    }

    /// Compile `model`. What MuJoCo has and this engine does not is named
    /// in [`Model::warnings`]; what cannot be compiled at all is an error.
    pub fn compile(model: &RobotModel) -> Result<Model, String> {
        // Static bodies fused with their parents (`fusestatic`).
        if model.fusestatic {
            return Model::compile(&super::fuse::fuse_static(model)?);
        }
        // Flexcomps become vertex bodies first, as MuJoCo's compiler makes them.
        let (expanded, flex_plans) = super::flex::expand(model);
        let model = &expanded;
        let mut warnings = Vec::new();
        let opt = options(model);
        if !model.unsupported.is_empty() {
            return Err(model.unsupported.join("; "));
        }
        clashes(model)?;

        // ---- bodies: the world first, then the file's in tree order
        let mut bodies = vec![Body {
            name: "world".into(),
            parent: 0,
            rootid: 0,
            weldid: 0,
            pos: [0.0; 3],
            quat: [1.0, 0.0, 0.0, 0.0],
            ipos: [0.0; 3],
            iquat: [1.0, 0.0, 0.0, 0.0],
            mass: 0.0,
            inertia: [0.0; 3],
            jntadr: 0,
            jntnum: 0,
            dofadr: 0,
            dofnum: 0,
            mocapid: None,
            gravcomp: 0.0,
            subtreemass: 0.0,
            invweight0: [0.0; 2],
            contype: 0,
            conaffinity: 0,
        }];
        let mut body_of = vec![0usize; model.bodies.len()];
        let mut joints = Vec::new();
        let mut spring_dampers: Vec<(usize, f64, f64)> = Vec::new();
        let mut dofs: Vec<Dof> = Vec::new();
        let mut qpos0 = Vec::new();
        let mut qpos_spring = Vec::new();
        // Yielding springs' rests, joints' first (`nplastic`).
        let mut nplastic = 0;
        let mut nmocap = 0;
        // The last dof of each body's chain, for dof parents.
        let mut last_dof: Vec<Option<usize>> = vec![None];
        for (ri, rb) in model.bodies.iter().enumerate() {
            let is_world = rb.parent.is_none() && rb.name == "world" && rb.joints.is_empty();
            if is_world {
                body_of[ri] = 0;
                continue;
            }
            let parent = rb.parent.map_or(0, |p| body_of[p]);
            let me = bodies.len();
            body_of[ri] = me;
            let (pos, quat) = pose64(&rb.pose);
            // A body with no inertia has its frame in its parent for an
            // inertial frame, as the compiler leaves it.
            let (ipos, iquat, mass, inertia) = match rb.inertial {
                Some(i) => match rb.inertial_exact.as_deref() {
                    Some(e) if e.of == i => inertial(e, rb.compile.boundinertia)
                        .map_err(|w| format!("body {:?}: {w}", rb.name))?,
                    _ => principal(&i, rb.inertial_frame),
                },
                None => (pos, quat, 0.0, [0.0; 3]),
            };
            let jntadr = joints.len();
            let dofadr = dofs.len();
            let mut parent_dof = last_dof[parent];
            for j in &rb.joints {
                let f = |x: f32| j.exact.get(x).unwrap_or_else(|| f(x));
                let fa = |x: f32| j.exact.get(x).unwrap_or_else(|| fa(x));
                let sol = |s| Sol::exact(s, &j.exact);
                let ty = match j.kind {
                    RobotJointKind::Free => JointType::Free,
                    RobotJointKind::Ball => JointType::Ball,
                    RobotJointKind::Slide => JointType::Slide,
                    RobotJointKind::Hinge => JointType::Hinge,
                    RobotJointKind::Planar => {
                        warnings.push(format!(
                            "joint {:?}: planar joints are not MuJoCo's; left fixed",
                            j.name
                        ));
                        continue;
                    }
                };
                if ty == JointType::Free && parent != 0 {
                    return Err(format!(
                        "free joint {:?} is not on a child of the world",
                        j.name
                    ));
                }
                let jid = joints.len();
                let qposadr = qpos0.len();
                match ty {
                    JointType::Free => {
                        qpos0.extend([pos[0], pos[1], pos[2], quat[0], quat[1], quat[2], quat[3]]);
                        qpos_spring
                            .extend([pos[0], pos[1], pos[2], quat[0], quat[1], quat[2], quat[3]]);
                    }
                    JointType::Ball => {
                        qpos0.extend([1.0, 0.0, 0.0, 0.0]);
                        qpos_spring.extend([1.0, 0.0, 0.0, 0.0]);
                    }
                    JointType::Hinge => {
                        qpos0.push(fa(j.reference));
                        qpos_spring.push(fa(j.spring_reference));
                    }
                    JointType::Slide => {
                        qpos0.push(f(j.reference));
                        qpos_spring.push(f(j.spring_reference));
                    }
                }
                let mut axis = j.axis_exact.unwrap_or_else(|| v3(j.axis));
                if ty == JointType::Ball || ty == JointType::Free {
                    axis = [0.0, 0.0, 1.0];
                }
                uu_normvec(&mut axis);
                if let Some((time, ratio)) = j.spring_damper {
                    spring_dampers.push((joints.len(), f(time), f(ratio)));
                }
                joints.push(Joint {
                    name: j.name.clone(),
                    ty,
                    body: me,
                    qposadr,
                    dofadr: dofs.len(),
                    pos: j.position_exact.unwrap_or_else(|| v3(j.position)),
                    axis,
                    limited: j.range.is_some() && ty != JointType::Free,
                    range: match ty {
                        JointType::Hinge | JointType::Ball => {
                            j.range.map_or([0.0; 2], |(a, b)| [fa(a), fa(b)])
                        }
                        _ => j.range.map_or([0.0; 2], |(a, b)| [f(a), f(b)]),
                    },
                    margin: f(j.margin),
                    stiffness: f(j.stiffness),
                    stiffness_poly: j.stiffness_poly.map(f),
                    limit: sol(j.limit_softness),
                    actgravcomp: j.actuator_gravcomp,
                    actfrclimited: j.actuator_force_range.is_some(),
                    actfrcrange: j
                        .actuator_force_range
                        .map_or([0.0; 2], |(a, b)| [f(a), f(b)]),
                    springyield: j.spring_yield,
                    plasticadr: (j.spring_yield > 0.0).then(|| {
                        nplastic += ty.nq();
                        nplastic - ty.nq()
                    }),
                    actuator_passive: false,
                });
                for _ in 0..ty.nv() {
                    let id = dofs.len();
                    dofs.push(Dof {
                        body: me,
                        jnt: jid,
                        parent: parent_dof,
                        armature: f(j.armature),
                        damping: f(j.damping),
                        damping_poly: j.damping_poly.map(f),
                        frictionloss: f(j.friction),
                        friction: sol(j.friction_softness),
                        invweight0: 0.0,
                    });
                    parent_dof = Some(id);
                }
            }
            last_dof.push(parent_dof);
            let jntnum = joints.len() - jntadr;
            let dofnum = dofs.len() - dofadr;
            let mocapid = (rb.mocap && parent == 0 && jntnum == 0).then(|| {
                nmocap += 1;
                nmocap - 1
            });
            let rootid = if parent == 0 {
                me
            } else {
                bodies[parent].rootid
            };
            let weldid = if jntnum > 0 || mocapid.is_some() {
                me
            } else {
                bodies[parent].weldid
            };
            if mass <= MINVAL && dofnum > 0 {
                warnings.push(format!("body {:?} moves but has no mass", rb.name));
            }
            bodies.push(Body {
                name: rb.name.clone(),
                parent,
                rootid,
                weldid,
                pos,
                quat,
                ipos,
                iquat,
                mass,
                inertia,
                jntadr,
                jntnum,
                dofadr,
                dofnum,
                mocapid,
                gravcomp: rb.exact.get(rb.gravcomp).unwrap_or_else(|| f(rb.gravcomp)),
                subtreemass: 0.0,
                invweight0: [0.0; 2],
                contype: 0,
                conaffinity: 0,
            });
        }
        // Flex vertex bodies: a share of the flex's mass, a small inertia
        // box, at the body's own frame.
        for p in &flex_plans {
            for (k, rb) in (p.first_body..p.first_body + p.nbody).enumerate() {
                let b = &mut bodies[body_of[rb]];
                let (mass, inertia) = p
                    .masses
                    .get(k)
                    .copied()
                    .unwrap_or((p.bodymass, p.bodyinertia));
                b.mass = mass;
                b.inertia = [inertia; 3];
                b.ipos = [0.0; 3];
                b.iquat = [1.0, 0.0, 0.0, 0.0];
            }
            // A rod's twist bodies: next to no mass, the edge's polar
            // moment about every axis.
            for &rb in &p.twist {
                let b = &mut bodies[body_of[rb]];
                b.mass = 1e-9;
                b.inertia = [p.twist_inertia; 3];
                b.ipos = [0.0; 3];
                b.iquat = [1.0, 0.0, 0.0, 0.0];
            }
        }
        for b in bodies.iter_mut() {
            b.subtreemass = b.mass;
        }
        for i in (1..bodies.len()).rev() {
            let (p, s) = (bodies[i].parent, bodies[i].subtreemass);
            bodies[p].subtreemass += s;
        }

        // ---- geoms, in body order
        let mut geoms = Vec::new();
        // Each mesh compiled once, however many geoms use it.
        let mut meshes: std::collections::HashMap<
            usize,
            Result<Arc<super::mesh::MeshData>, String>,
        > = std::collections::HashMap::new();
        // Each geom's mass inputs, for bodies whose mass is their geoms'.
        let mut mass_inputs: Vec<(usize, Option<f64>, f64, bool, bool)> = Vec::new();
        let mut order: Vec<usize> = (0..model.bodies.len()).collect();
        order.sort_by_key(|&i| body_of[i]);
        // Meshes an `sdf` geom uses get their octree (`needsdf`).
        let needsdf: std::collections::HashSet<usize> = model
            .bodies
            .iter()
            .flat_map(|b| &b.geoms)
            .filter(|g| g.sdf && g.sdf_plugin.is_none())
            .filter_map(|g| g.mesh.as_ref().map(|m| Arc::as_ptr(m) as usize))
            .collect();
        for &ri in &order {
            let rb = &model.bodies[ri];
            let b = body_of[ri];
            for g in &rb.geoms {
                let f = |x: f32| g.numbers.get(x).unwrap_or_else(|| f(x));
                let v3 = |v: Vector3| [f(v.x), f(v.y), f(v.z)];
                let (mut pos, mut quat) = match g.exact {
                    // Within its frames: they come last.
                    Some(GeomExact { pose: Some(e), .. }) => {
                        ([e[0], e[1], e[2]], [e[3], e[4], e[5], e[6]])
                    }
                    _ => pose64(&g.pose),
                };
                let (ty, mut size, mesh) = match &g.shape {
                    GeomShape::Sphere { radius } => {
                        (GeomType::Sphere, [f(*radius), 0.0, 0.0], None)
                    }
                    GeomShape::Capsule {
                        radius,
                        half_length,
                    } => (GeomType::Capsule, [f(*radius), f(*half_length), 0.0], None),
                    GeomShape::Cylinder {
                        radius,
                        half_length,
                    } => (GeomType::Cylinder, [f(*radius), f(*half_length), 0.0], None),
                    GeomShape::Box { half_extents } => (GeomType::Box, v3(*half_extents), None),
                    GeomShape::Ellipsoid { radii } => (GeomType::Ellipsoid, v3(*radii), None),
                    GeomShape::Plane { half_size } => {
                        (GeomType::Plane, [f(half_size.0), f(half_size.1), 0.0], None)
                    }
                    GeomShape::Mesh { geometry } => {
                        let source = g.mesh.clone().unwrap_or_else(|| {
                            Arc::new(threers::loaders::robot::MeshSource::from_geometry(
                                geometry, [1.0; 3],
                            ))
                        });
                        let key = Arc::as_ptr(&source) as usize;
                        let mesh = meshes
                            .entry(key)
                            .or_insert_with(|| {
                                super::mesh::process(&source, needsdf.contains(&key)).map(Arc::new)
                            })
                            .clone();
                        // One that only shows may be anything.
                        let mesh = match mesh {
                            Ok(m) => Some(m),
                            Err(why) if g.usage.collision || g.sdf => {
                                return Err(format!("geom {:?}: {why}", g.name));
                            }
                            Err(why) => {
                                warnings.push(format!("geom {:?}: {why}", g.name));
                                None
                            }
                        };
                        let ty = if g.sdf { GeomType::Sdf } else { GeomType::Mesh };
                        // Its box's farther sides.
                        let size =
                            mesh.as_ref()
                                .map_or([0.0; 3], |m: &Arc<super::mesh::MeshData>| {
                                    [0, 1, 2].map(|k| m.aamm[k].abs().max(m.aamm[k + 3].abs()))
                                });
                        (ty, size, mesh)
                    }
                    GeomShape::HeightField { field } => {
                        let s = field.sizes();
                        (
                            GeomType::HField,
                            [s[0], s[1], 0.25 * s[2] + 0.5 * s[3]],
                            None,
                        )
                    }
                };
                // The mesh's frame joins the geom's (`mjuu_frameaccum`), a
                // primitive fitted to a mesh standing where the mesh would
                // (`mjCMesh::FitGeom`).
                let mut surfacevel = g.surfacevel;
                let joined = match (&mesh, g.fit, &g.mesh) {
                    (Some(mesh), ..) => Some((mesh.pos, mesh.quat)),
                    (None, Some(fit), Some(source)) => {
                        let key = Arc::as_ptr(source) as usize;
                        let mesh = meshes
                            .entry(key)
                            .or_insert_with(|| {
                                super::mesh::process(source, needsdf.contains(&key)).map(Arc::new)
                            })
                            .clone()
                            .map_err(|why| format!("geom {:?}: {why}", g.name))?;
                        let centre = fit_geom(ty, &mesh, fit.aabb, &mut size);
                        size = size.map(|x| x * fit.scale);
                        Some((add(rot_vec_quat(centre, mesh.quat), mesh.pos), mesh.quat))
                    }
                    _ => None,
                };
                if let Some((at, q)) = joined {
                    pos = add(pos, mat_vec(&user_quat_to_mat(quat), at));
                    quat = user_mul_quat(quat, q);
                    // The surface velocity is told in the joint frame.
                    if surfacevel != [0.0; 6] {
                        let (v, w) = surfacevel.split_at_mut(3);
                        let (v, w): (&mut V3, &mut V3) =
                            (v.try_into().unwrap(), w.try_into().unwrap());
                        // The velocity at the mesh's origin (`v += w × pos`),
                        // both then turned into its axes.
                        *v = add(*v, cross(*w, at));
                        let inv = [q[0], -q[1], -q[2], -q[3]];
                        *v = rot_vec_quat(*v, inv);
                        *w = rot_vec_quat(*w, inv);
                    }
                }
                // `fromto` again in double precision, as MuJoCo places it.
                if let Some(ft) = g.fromto
                    && matches!(
                        ty,
                        GeomType::Capsule
                            | GeomType::Cylinder
                            | GeomType::Box
                            | GeomType::Ellipsoid
                    )
                {
                    let ft = g.exact.and_then(|e| e.fromto).unwrap_or_else(|| ft.map(f));
                    let mut vec = [ft[0] - ft[3], ft[1] - ft[4], ft[2] - ft[5]];
                    size[1] = normvec(&mut vec) / 2.0;
                    if matches!(ty, GeomType::Box | GeomType::Ellipsoid) {
                        size[2] = size[1];
                        size[1] = size[0];
                    }
                    pos = [
                        (ft[0] + ft[3]) / 2.0,
                        (ft[1] + ft[4]) / 2.0,
                        (ft[2] + ft[5]) / 2.0,
                    ];
                    quat = user_z2quat(vec);
                }
                if let Some(fr) = g.exact.and_then(|e| e.frame) {
                    let q = [fr[3], fr[4], fr[5], fr[6]];
                    pos = add([fr[0], fr[1], fr[2]], mat_vec(&user_quat_to_mat(q), pos));
                    quat = user_mul_quat(q, quat);
                }
                let rbound = match ty {
                    GeomType::Sphere => size[0],
                    GeomType::Capsule => size[0] + size[1],
                    GeomType::Cylinder => (size[0] * size[0] + size[1] * size[1]).sqrt(),
                    GeomType::Box => norm(size),
                    GeomType::Ellipsoid => size[0].max(size[1]).max(size[2]),
                    // MuJoCo bounds a mesh by its box's half-diagonal.
                    GeomType::Mesh | GeomType::Sdf => mesh.as_ref().map_or(0.0, |m| {
                        let a = m.aamm;
                        norm([0, 1, 2].map(|k| a[k].abs().max(a[k + 3].abs())))
                    }),
                    GeomType::HField => match &g.shape {
                        GeomShape::HeightField { field } => {
                            let s = field.sizes();
                            (s[0] * s[0] + s[1] * s[1] + (s[2] * s[2]).max(s[3] * s[3])).sqrt()
                        }
                        _ => 0.0,
                    },
                    GeomType::Plane => 0.0,
                };
                let c = &g.contact;
                geoms.push(Geom {
                    name: g.name.clone(),
                    ty,
                    body: b,
                    pos,
                    quat,
                    size,
                    rbound,
                    contype: c.contype,
                    conaffinity: c.conaffinity,
                    condim: c.condim.clamp(1, 6) as usize,
                    priority: c.priority,
                    sol: Sol {
                        solref: c.solref.map(f),
                        solimp: c.solimp.map(f),
                    },
                    friction: c.friction.map(f),
                    margin: f(c.margin),
                    gap: f(c.gap),
                    adhesion: f(c.adhesion),
                    surfacevel,
                    sdf_plugin: g.sdf_plugin.clone(),
                    mesh,
                    fluid: g.fluid.map(|c| c.map(f)),
                    // The material's colour, when it has one.
                    invisible: g
                        .material
                        .as_ref()
                        .and_then(|n| model.materials.iter().find(|m| m.name == *n))
                        .map(|m| m.rgba[3])
                        .or(g.rgba.map(|c| c[3]))
                        == Some(0.0),
                    hfield: match &g.shape {
                        GeomShape::HeightField { field } => Some(field.clone()),
                        _ => None,
                    },
                    aabb: None,
                });
                bodies[b].contype |= c.contype;
                bodies[b].conaffinity |= c.conaffinity;
                mass_inputs.push((
                    ri,
                    g.mass.map(f),
                    g.density.map_or(1000.0, f),
                    g.shell_inertia,
                    g.counts_for_mass,
                ));
            }
        }

        // Bodies whose mass is their geoms': again in double precision.
        for (ri, rb) in model.bodies.iter().enumerate() {
            let b = body_of[ri];
            if !rb.inertia_from_geoms || b == 0 {
                continue;
            }
            let mut parts = Vec::new();
            let mut exact = true;
            for (g, &(owner, mass, density, shell, counts)) in geoms.iter().zip(&mass_inputs) {
                if owner != ri || !counts {
                    continue;
                }
                match super::inertia::geom_mass(g, mass, density, shell) {
                    Some((m, i)) => parts.push((m, i, g.pos, g.quat)),
                    None if g.ty == GeomType::Plane => {}
                    None => exact = false,
                }
            }
            if exact && let Some((ipos, iquat, mass, inertia)) = super::inertia::from_geoms(&parts)
            {
                let body = &mut bodies[b];
                body.ipos = ipos;
                body.iquat = iquat;
                body.mass = mass;
                body.inertia = inertia;
            }
        }
        // The compiler's bounds, then its alignment of free bodies, as it
        // makes each body (`mjCBody::Compile`).
        let mut aligned: std::collections::HashMap<usize, (V3, Q4)> = Default::default();
        for (ri, rb) in model.bodies.iter().enumerate() {
            let (b, c) = (body_of[ri], &rb.compile);
            if b == 0 {
                continue;
            }
            let body = &mut bodies[b];
            body.mass = body.mass.max(c.boundmass);
            body.inertia = body.inertia.map(|i| i.max(c.boundinertia));
            let [x, y, z] = body.inertia;
            if rb.inertial_exact.is_some() && (x + y < z || x + z < y || y + z < x) {
                if !c.balanceinertia {
                    return Err(format!(
                        "body {:?}: inertia must satisfy A + B >= C; use 'balanceinertia' to fix",
                        rb.name
                    ));
                }
                body.inertia = [(x + y + z) / 3.0; 3];
            }
            if !c.align || bodies.iter().skip(1).any(|o| o.parent == b) {
                continue;
            }
            let body = &mut bodies[b];
            let (ipos, iquat) = (body.ipos, body.iquat);
            body.pos = add(body.pos, mat_vec(&user_quat_to_mat(body.quat), ipos));
            body.quat = user_mul_quat(body.quat, iquat);
            let back = mat_t_vec(&user_quat_to_mat(iquat), ipos).map(|x| -x);
            let back = (back, [iquat[0], -iquat[1], -iquat[2], -iquat[3]]);
            body.ipos = [0.0; 3];
            body.iquat = [1.0, 0.0, 0.0, 0.0];
            let (p, q) = (body.pos, body.quat);
            let adr: usize = joints[body.jntadr].qposadr;
            for qpos in [&mut qpos0, &mut qpos_spring] {
                qpos[adr..adr + 7].copy_from_slice(&[p[0], p[1], p[2], q[0], q[1], q[2], q[3]]);
            }
            for g in geoms.iter_mut().filter(|g: &&mut Geom| g.body == b) {
                (g.pos, g.quat) = frame_child(back, (g.pos, g.quat));
            }
            aligned.insert(b, back);
        }
        // `settotalmass`: everything in proportion (`mj_setTotalmass`).
        if model.settotalmass > 0.0 {
            let mut total = 0.0;
            for b in &bodies[1..] {
                total += b.mass;
            }
            let by = MINVAL.max(model.settotalmass / MINVAL.max(total));
            for b in &mut bodies[1..] {
                b.mass *= by;
                b.inertia = b.inertia.map(|i| i * by);
            }
        }
        if model.discardvisual {
            discard_visual(model, &mut geoms, &mut bodies);
        }
        for b in bodies.iter_mut() {
            b.subtreemass = b.mass;
        }
        for i in (1..bodies.len()).rev() {
            let (p, s) = (bodies[i].parent, bodies[i].subtreemass);
            bodies[p].subtreemass += s;
        }

        // ---- sites
        let placed = |b: usize, pose: (V3, Q4)| match aligned.get(&b) {
            Some(&back) => frame_child(back, pose),
            None => pose,
        };
        let mut sites: Vec<Site> = Vec::new();
        for s in &model.sites {
            let mesh = match &s.mesh {
                Some(source) => {
                    let key = Arc::as_ptr(source) as usize;
                    let mesh = meshes
                        .entry(key)
                        .or_insert_with(|| super::mesh::process(source, false).map(Arc::new))
                        .clone();
                    Some(mesh.map_err(|why| format!("site {:?}: {why}", s.name))?)
                }
                None => None,
            };
            sites.push(Site {
                name: s.name.clone(),
                body: body_of[s.body],
                pos: placed(body_of[s.body], pose64(&s.pose)).0,
                quat: placed(body_of[s.body], pose64(&s.pose)).1,
                zone: s.zone,
                exact: s.exact.clone(),
                mesh,
            });
        }
        let site_id = |n: &str| sites.iter().position(|s| s.name == n);

        // ---- skins: weights normalized per vertex, bind quaternions unit
        // (`mjCSkin::Compile`)
        let mut skins: Vec<Skin> = Vec::new();
        for s in &model.skins {
            let nvert = s.vertices.len();
            let mut vw = vec![0.0f32; nvert];
            let mut bones = Vec::new();
            for b in &s.bones {
                let body = model
                    .bodies
                    .iter()
                    .position(|x| x.name == b.body)
                    .map(|i| body_of[i])
                    .ok_or_else(|| format!("skin {:?}: unknown body {:?}", s.name, b.body))?;
                if b.vertid.len() != b.vertweight.len() || b.vertid.is_empty() {
                    return Err(format!(
                        "skin {:?}: vertid and vertweight must have same non-zero size",
                        s.name
                    ));
                }
                for (&v, &w) in b.vertid.iter().zip(&b.vertweight) {
                    let v = v as usize;
                    if v >= nvert {
                        return Err(format!("skin {:?}: vertid {v} out of range", s.name));
                    }
                    vw[v] += w;
                }
                let mut q = b.bindquat.map(|x| x as f64);
                let n2 = q.iter().map(|x| x * x).sum::<f64>();
                if n2 >= 1e-14 {
                    let n = n2.sqrt();
                    if (n - 1.0).abs() > 1e-14 {
                        q = q.map(|x| x / n);
                    }
                }
                bones.push(SkinBone {
                    body,
                    bindpos: b.bindpos,
                    bindquat: q.map(|x| x as f32),
                    vertid: b.vertid.iter().map(|&v| v as usize).collect(),
                    vertweight: b.vertweight.clone(),
                });
            }
            if let Some(i) = vw.iter().position(|w| (*w as f64) <= MINVAL) {
                return Err(format!(
                    "skin {:?}: vertex {i} must have positive total weight",
                    s.name
                ));
            }
            for b in &mut bones {
                for (v, w) in b.vertid.iter().zip(b.vertweight.iter_mut()) {
                    *w /= vw[*v];
                }
            }
            skins.push(Skin {
                name: s.name.clone(),
                group: s.group,
                rgba: s.rgba,
                inflate: s.inflate,
                vert: s.vertices.clone(),
                texcoord: s.texcoord.clone(),
                face: s.faces.iter().map(|f| f.map(|x| x as usize)).collect(),
                bones,
            });
        }

        // ---- lights
        let lights: Vec<Light> = model
            .lights
            .iter()
            .map(|l| {
                use threers::loaders::robot::{CamLightMode as M, LightKind};
                let e = l.exact.unwrap_or_else(|| {
                    let (p, d) = (l.position, l.direction);
                    [f(p.x), f(p.y), f(p.z), f(d.x), f(d.y), f(d.z)]
                });
                let body = body_of[l.body];
                let named = |n: &String| {
                    model
                        .bodies
                        .iter()
                        .position(|b| &b.name == n)
                        .map(|i| body_of[i])
                };
                let (mode, target) = match &l.mode {
                    M::Fixed => (0, None),
                    M::Track => (1, None),
                    M::TrackCom => (2, None),
                    M::TargetBody(n) => (3, named(n)),
                    M::TargetBodyCom(n) => (4, named(n)),
                };
                Light {
                    name: l.name.clone(),
                    body,
                    target,
                    mode,
                    directional: matches!(l.kind, LightKind::Directional),
                    castshadow: l.cast_shadow,
                    active: l.active,
                    pos: [e[0], e[1], e[2]],
                    // (`mjuu_normvec`.)
                    dir: {
                        let d = [e[3], e[4], e[5]];
                        let n = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
                        if (n - 1.0).abs() > 1e-14 {
                            d.map(|x| x / n)
                        } else {
                            d
                        }
                    },
                    pos0: [0.0; 3],
                    poscom0: [0.0; 3],
                    dir0: [0.0; 3],
                    attenuation: l.attenuation,
                    cutoff: l.cutoff,
                    exponent: l.exponent,
                    ambient: l.ambient,
                    diffuse: l.diffuse,
                    specular: l.specular,
                    intensity: l.intensity,
                    range: l.range,
                }
            })
            .collect();

        // ---- cameras
        let cameras: Vec<Camera> = model
            .cameras
            .iter()
            .map(|c| {
                use threers::loaders::robot::CamLightMode as M;
                let target = |n: &String| bodies.iter().position(|b| b.name == *n);
                let (mode, target) = match &c.mode {
                    M::Fixed => (0, None),
                    M::Track => (1, None),
                    M::TrackCom => (2, None),
                    M::TargetBody(n) => (3, target(n)),
                    M::TargetBodyCom(n) => (4, target(n)),
                };
                let (pos, quat) = placed(body_of[c.body], pose64(&c.pose));
                let (intrinsic, sensorsize) = match &c.intrinsics {
                    Some(i) => (
                        [i.focal[0], i.focal[1], i.principal[0], i.principal[1]],
                        i.sensor_size,
                    ),
                    None => ([0.01, 0.01, 0.0, 0.0], [0.0; 2]),
                };
                Camera {
                    name: c.name.clone(),
                    body: body_of[c.body],
                    pos,
                    quat,
                    mode,
                    target,
                    fovy: f(c.fovy),
                    resolution: [c.resolution[0] as i32, c.resolution[1] as i32],
                    orthographic: c.orthographic,
                    intrinsic,
                    sensorsize,
                    pos0: [0.0; 3],
                    poscom0: [0.0; 3],
                    mat0: [0.0; 9],
                }
            })
            .collect();
        let camera_id = |n: &str| cameras.iter().position(|c| c.name == n);
        let body_id = |n: &str| bodies.iter().position(|b| b.name == n);
        let joint_id = |n: &str| joints.iter().position(|j: &Joint| j.name == n);
        let geom_id = |n: &str| geoms.iter().position(|g: &Geom| g.name == n);

        // ---- tendons
        let mut tendons = Vec::new();
        let mut ncap = 0;
        for t in &model.tendons {
            let f = |x: f32| t.exact.get(x).unwrap_or_else(|| f(x));
            let (spatial, wraps) = match &t.path {
                TendonPath::Fixed(terms) => {
                    let mut w = Vec::new();
                    for (name, coef) in terms {
                        let Some(j) = joint_id(name) else {
                            return Err(format!(
                                "tendon {:?} names joint {name:?}, which there is not",
                                t.name
                            ));
                        };
                        w.push(Wrap::Joint {
                            dof: joints[j].dofadr,
                            qposadr: joints[j].qposadr,
                            coef: f(*coef),
                        });
                    }
                    (false, w)
                }
                TendonPath::Spatial(steps) => {
                    let mut w = Vec::new();
                    for s in steps {
                        w.push(match s {
                            TendonStep::Site(n) => Wrap::Site(
                                site_id(n)
                                    .ok_or_else(|| format!("tendon {:?}: no site {n:?}", t.name))?,
                            ),
                            TendonStep::Geom { geom, side_site } => Wrap::Geom {
                                geom: geom_id(geom).ok_or_else(|| {
                                    format!("tendon {:?}: no geom {geom:?}", t.name)
                                })?,
                                side: side_site.as_deref().and_then(site_id),
                            },
                            TendonStep::Spool { geom, turns } => Wrap::Spool {
                                geom: geom_id(geom).ok_or_else(|| {
                                    format!("tendon {:?}: no geom {geom:?}", t.name)
                                })?,
                                // Refined at `qpos0` by `set_const`.
                                wind: 2.0 * std::f64::consts::PI * turns,
                            },
                            TendonStep::Pulley { divisor } => Wrap::Pulley(f(*divisor)),
                        });
                    }
                    (true, w)
                }
            };
            check_path(
                &t.name,
                &wraps,
                &t.capstan,
                f(t.armature),
                &bodies,
                &joints,
                &geoms,
                &sites,
            )?;
            let capnum = t.capstan.iter().filter(|c| **c > 0.0).count();
            ncap += capnum;
            tendons.push(Tendon {
                name: t.name.clone(),
                spatial,
                capstan: if t.capstan.is_empty() {
                    vec![0.0; wraps.len()]
                } else {
                    t.capstan.clone()
                },
                capnum,
                capadr: ncap - capnum,
                tensionref: match t.tension_ref {
                    1 => TensionRef::First,
                    2 => TensionRef::Last,
                    _ => TensionRef::Mean,
                },
                springyield: t.spring_yield,
                plasticadr: (t.spring_yield > 0.0).then(|| {
                    nplastic += 2;
                    nplastic - 2
                }),
                wraps,
                limited: t.range.is_some(),
                range: t.range.map_or([0.0; 2], |(a, b)| [f(a), f(b)]),
                margin: f(t.margin),
                stiffness: f(t.stiffness),
                damping: f(t.damping),
                stiffness_poly: t.stiffness_poly.map(f),
                damping_poly: t.damping_poly.map(f),
                frictionloss: f(t.friction),
                armature: f(t.armature),
                actfrcrange: t.actuator_force_range.map(|(a, b)| [f(a), f(b)]),
                lengthspring: t.spring_length.map_or([-1.0, -1.0], |l| l.map(f)),
                limit: Sol::exact(t.limit_softness, &t.exact),
                friction: Sol::exact(t.friction_softness, &t.exact),
                length0: 0.0,
                invweight0: 0.0,
            });
        }
        let tendon_id = |n: &str| tendons.iter().position(|t: &Tendon| t.name == n);

        // ---- actuators
        let mut actuators = Vec::new();
        let mut na = 0;
        let mut nu = 0;
        let mut nout = 0;
        for a in &model.actuators {
            let f = |x: f32| a.exact.get(x).unwrap_or_else(|| f(x));
            let mut gear = [f(a.gear), 0.0, 0.0, 0.0, 0.0, 0.0];
            let trn = match &a.target {
                ActuatorTarget::Joint(n) => {
                    // A ball's or free joint's wrench gear is whole.
                    gear = a.gear_full.map(f);
                    Trn::Joint(
                        joint_id(n)
                            .ok_or_else(|| format!("actuator {:?}: no joint {n:?}", a.name))?,
                    )
                }
                ActuatorTarget::JointInParent(n) => {
                    gear = a.gear_full.map(f);
                    Trn::JointInParent(
                        joint_id(n)
                            .ok_or_else(|| format!("actuator {:?}: no joint {n:?}", a.name))?,
                    )
                }
                ActuatorTarget::SliderCrank { crank, slider, rod } => Trn::SliderCrank {
                    crank: site_id(crank)
                        .ok_or_else(|| format!("actuator {:?}: no site {crank:?}", a.name))?,
                    slider: site_id(slider)
                        .ok_or_else(|| format!("actuator {:?}: no site {slider:?}", a.name))?,
                    rod: f(*rod),
                },
                ActuatorTarget::Tendon(n) => Trn::Tendon(
                    tendon_id(n)
                        .ok_or_else(|| format!("actuator {:?}: no tendon {n:?}", a.name))?,
                ),
                ActuatorTarget::Site {
                    site,
                    refsite,
                    gear: g,
                } => {
                    gear = g.map(f);
                    Trn::Site {
                        site: site_id(site)
                            .ok_or_else(|| format!("actuator {:?}: no site {site:?}", a.name))?,
                        refsite: refsite.as_deref().and_then(site_id),
                    }
                }
                ActuatorTarget::Body(n) => Trn::Body(
                    body_id(n).ok_or_else(|| format!("actuator {:?}: no body {n:?}", a.name))?,
                ),
            };
            let (dynamics, gain, bias, actrange, lengthrange) = match &a.kind {
                ActuatorKind::Motor { gain } => {
                    (Dyn::None, Gain::Fixed(f(*gain)), Bias::None, None, None)
                }
                ActuatorKind::Position { kp, kv } => (
                    Dyn::None,
                    Gain::Fixed(f(*kp)),
                    // A damping ratio rides as a positive `biasprm[2]` until
                    // `set_const` turns it into damping.
                    Bias::Affine([0.0, -f(*kp), a.dampratio.map_or(-f(*kv), f)]),
                    None,
                    None,
                ),
                ActuatorKind::Velocity { kv } => (
                    Dyn::None,
                    Gain::Fixed(f(*kv)),
                    Bias::Affine([0.0, 0.0, -f(*kv)]),
                    None,
                    None,
                ),
                ActuatorKind::General(g) => {
                    let dynamics = match g.dynamics {
                        ActuatorDynamics::None => Dyn::None,
                        ActuatorDynamics::Integrator => Dyn::Integrator,
                        ActuatorDynamics::Filter { tau } => Dyn::Filter(f(tau)),
                        ActuatorDynamics::FilterExact { tau } => Dyn::FilterExact(f(tau)),
                        ActuatorDynamics::Muscle {
                            tau_act,
                            tau_deact,
                            smoothing,
                        } => Dyn::Muscle([f(tau_act), f(tau_deact), f(smoothing)]),
                        ActuatorDynamics::User => Dyn::User,
                    };
                    let muscle = |p: &threers::loaders::robot::MuscleParams| {
                        [
                            f(p.range.0),
                            f(p.range.1),
                            f(p.force),
                            f(p.scale),
                            f(p.lmin),
                            f(p.lmax),
                            f(p.vmax),
                            f(p.fpmax),
                            f(p.fvmax),
                        ]
                    };
                    let gain = match &g.gain {
                        ActuatorGain::Fixed(x) => Gain::Fixed(f(*x)),
                        ActuatorGain::Affine(p) => Gain::Affine(p.map(f)),
                        ActuatorGain::Muscle(p) => Gain::Muscle(muscle(p)),
                        ActuatorGain::User => Gain::User,
                    };
                    let bias = match &g.bias {
                        ActuatorBias::None => Bias::None,
                        ActuatorBias::Affine(p) => Bias::Affine(p.map(f)),
                        ActuatorBias::Muscle(p) => Bias::Muscle(muscle(p)),
                        ActuatorBias::User => Bias::User,
                    };
                    (
                        dynamics,
                        gain,
                        bias,
                        g.act_range.map(|(a, b)| [f(a), f(b)]),
                        g.length_range.map(|(a, b)| [f(a), f(b)]),
                    )
                }
            };
            // A `<general>`'s numbers as the file writes them.
            let (mut dynamics, mut gain, mut bias) = (dynamics, gain, bias);
            if let Some(prm) = a.prm_exact.as_deref() {
                let put = |to: &mut [f64], from: &[f64]| {
                    for (x, e) in to.iter_mut().zip(from) {
                        if (*e - *x).abs() <= 2e-6 * x.abs() {
                            *x = *e;
                        }
                    }
                };
                match &mut dynamics {
                    Dyn::Filter(x) | Dyn::FilterExact(x) => put(std::slice::from_mut(x), &prm[0]),
                    Dyn::Muscle(p) => put(p, &prm[0]),
                    _ => {}
                }
                match &mut gain {
                    Gain::Fixed(x) => put(std::slice::from_mut(x), &prm[1]),
                    Gain::Affine(p) => put(p, &prm[1]),
                    Gain::Muscle(p) => put(p, &prm[1]),
                    _ => {}
                }
                match &mut bias {
                    Bias::Affine(p) => put(p, &prm[2]),
                    Bias::Muscle(p) => put(p, &prm[2]),
                    _ => {}
                }
            }
            // MuJoCo's own PID servo and DC motor, in its parameters.
            let (dynamics, gain, bias) = match a.native.as_deref() {
                Some(n) => match n.kind {
                    threers::loaders::robot::NativeKind::Pid => (
                        if n.actdim > 0 {
                            Dyn::Pid(n.dynprm)
                        } else {
                            Dyn::None
                        },
                        Gain::Pid(n.gainprm),
                        Bias::Affine([n.biasprm[0], n.biasprm[1], n.biasprm[2]]),
                    ),
                    threers::loaders::robot::NativeKind::DcMotor => (
                        Dyn::DcMotor(n.dynprm),
                        Gain::DcMotor(n.gainprm),
                        Bias::DcMotor(n.biasprm),
                    ),
                    threers::loaders::robot::NativeKind::So3 => (
                        Dyn::None,
                        Gain::So3(n.gainprm[0]),
                        Bias::So3([n.biasprm[0], n.biasprm[1], n.biasprm[2]]),
                    ),
                },
                None => {
                    // `dampratio` on a filtered or integrating servo.
                    let bias = match (bias, a.dampratio) {
                        (Bias::Affine(mut p), Some(r)) => {
                            p[2] = f(r);
                            Bias::Affine(p)
                        }
                        (b, _) => b,
                    };
                    (dynamics, gain, bias)
                }
            };
            let ctrlnum = a.native.as_ref().map_or(1, |n| n.ctrlranges.len());
            let ctrlranges: Vec<Option<[f64; 2]>> = match a.native.as_deref() {
                Some(n) => n
                    .ctrlranges
                    .iter()
                    .map(|r| r.map(|(a, b)| [a, b]))
                    .collect(),
                None => vec![a.ctrl_range.map(|(a, b)| [f(a), f(b)])],
            };
            // `inheritrange`, in double precision from the target's range.
            let mut ctrlranges = ctrlranges;
            let mut actrange = actrange;
            if let Some(scale) = a.inheritrange {
                let target = match trn {
                    Trn::Joint(j) => Some(joints[j].range),
                    Trn::Tendon(t) => Some(tendons[t].range),
                    _ => None,
                };
                if let Some(r) = target {
                    let mean = 0.5 * (r[1] + r[0]);
                    let radius = 0.5 * (r[1] - r[0]) * f(scale);
                    let range = Some([mean - radius, mean + radius]);
                    if dynamics == Dyn::Integrator {
                        actrange = range;
                    } else {
                        ctrlranges[0] = range;
                    }
                }
            }
            // An SO(3) servo turns a ball joint or a site against its
            // reference.
            let so3 = matches!(gain, Gain::So3(_));
            let trn = match (so3, trn) {
                (true, Trn::Joint(j)) => Trn::So3Joint(j),
                (
                    true,
                    Trn::Site {
                        site,
                        refsite: Some(r),
                    },
                ) => Trn::So3Site { site, refsite: r },
                (true, _) => {
                    return Err(format!(
                        "actuator {:?}: an orientation servo needs a ball joint or a site and refsite",
                        a.name
                    ));
                }
                (false, t) => t,
            };
            let outnum = if so3 { 3 } else { 1 };
            let outadr = nout;
            nout += outnum;
            let ctrladr = nu;
            nu += ctrlnum;
            let pid_adr = na;
            if let Some(p) = &a.pid {
                na += (p.ki != 0.0) as usize + p.slewmax.is_some() as usize;
            }
            let actnum = match (&dynamics, a.native.as_deref()) {
                (Dyn::None, _) => 0,
                (_, Some(n)) => n.actdim,
                _ => 1,
            };
            let actadr = (actnum > 0).then(|| {
                na += actnum;
                na - actnum
            });
            // Muscles' ranges the file does not give are measured once the
            // model is whole (`set_length_ranges`).
            let lengthrange = lengthrange.unwrap_or([0.0, 0.0]);
            actuators.push(Actuator {
                name: a.name.clone(),
                group: a.group,
                trn,
                gear,
                dynamics,
                gain,
                bias,
                ctrlrange: ctrlranges.first().copied().flatten(),
                forcerange: match a.native.as_ref().and_then(|n| n.forcerange) {
                    Some((a, b)) => Some([a, b]),
                    None => a.force_range.map(|(a, b)| [f(a), f(b)]),
                },
                actrange: if matches!(dynamics, Dyn::DcMotor(_)) {
                    None
                } else {
                    actrange
                },
                ctrladr,
                ctrlnum,
                outadr,
                outnum,
                length0s: vec![0.0; outnum],
                acc0s: vec![0.0; outnum],
                ctrlspec: a.native.as_ref().map_or(0, |n| n.ctrlspec),
                ctrlranges,
                actadr,
                actnum,
                actearly: a.actearly,
                delay: f(a.delay.seconds),
                nsample: a.delay.samples,
                interp: a.delay.interp as u8,
                historyadr: None,
                pid: a.pid,
                pid_adr,
                lengthrange,
                acc0: 0.0,
                length0: 0.0,
            });
        }

        // ---- equalities
        let mut equalities = Vec::new();
        let flexes = super::flex::compile(model, &flex_plans, &body_of);
        for e in &model.equalities {
            let f = |x: f32| e.exact.get(x).unwrap_or_else(|| f(x));
            let v3 = |v: Vector3| [f(v.x), f(v.y), f(v.z)];
            let mut data = [0.0; 12];
            data[10] = 1.0;
            let body_or_world = |n: &Option<String>| -> Result<usize, String> {
                match n {
                    None => Ok(0),
                    Some(n) => {
                        body_id(n).ok_or_else(|| format!("equality {:?}: no body {n:?}", e.name))
                    }
                }
            };
            let (ty, obj1, obj2, sites) = match &e.kind {
                EqualityKind::Flex { flex, kind, cell } => {
                    if *kind == 3 {
                        data[..3].copy_from_slice(cell);
                    }
                    let fi = flexes
                        .iter()
                        .position(|f| f.name == *flex)
                        .ok_or_else(|| format!("equality {:?}: no flex {flex:?}", e.name))?;
                    let ty = match kind {
                        1 => EqType::Flex,
                        2 => EqType::FlexVert,
                        _ => EqType::FlexStrain,
                    };
                    (ty, fi, None, false)
                }
                EqualityKind::Connect {
                    body1,
                    body2,
                    anchor,
                } => {
                    let b1 = body_or_world(&Some(body1.clone()))?;
                    let a = v3(*anchor);
                    data[..3].copy_from_slice(&a);
                    (EqType::Connect, b1, Some(body_or_world(body2)?), false)
                }
                EqualityKind::ConnectSites { site1, site2 } => (
                    EqType::Connect,
                    site_id(site1)
                        .ok_or_else(|| format!("equality {:?}: no site {site1:?}", e.name))?,
                    Some(
                        site_id(site2)
                            .ok_or_else(|| format!("equality {:?}: no site {site2:?}", e.name))?,
                    ),
                    true,
                ),
                EqualityKind::Weld {
                    body1,
                    body2,
                    anchor,
                } => {
                    let b1 = body_or_world(&Some(body1.clone()))?;
                    let a = v3(*anchor);
                    data[..3].copy_from_slice(&a);
                    data[3..10].copy_from_slice(&e.relpose.map(f));
                    data[10] = f(e.torque_scale);
                    // No relative pose, a zero quaternion: the model's own.
                    let mut q: Q4 = [data[6], data[7], data[8], data[9]];
                    if q == [0.0; 4] {
                        data[11] = 1.0;
                    } else if normvec(&mut q) == 0.0 {
                        data[6..10].copy_from_slice(&[1.0, 0.0, 0.0, 0.0]);
                    } else {
                        data[6..10].copy_from_slice(&q);
                    }
                    (EqType::Weld, b1, Some(body_or_world(body2)?), false)
                }
                EqualityKind::WeldSites { site1, site2 } => {
                    data[10] = f(e.torque_scale);
                    let site = |n: &String| {
                        site_id(n).ok_or_else(|| format!("equality {:?}: no site {n:?}", e.name))
                    };
                    (EqType::Weld, site(site1)?, Some(site(site2)?), true)
                }
                EqualityKind::Joint {
                    joint1,
                    joint2,
                    poly,
                } => {
                    data[..5].copy_from_slice(&poly.map(f));
                    (
                        EqType::Joint,
                        joint_id(joint1)
                            .ok_or_else(|| format!("equality {:?}: no joint {joint1:?}", e.name))?,
                        match joint2 {
                            Some(n) => {
                                Some(joint_id(n).ok_or_else(|| {
                                    format!("equality {:?}: no joint {n:?}", e.name)
                                })?)
                            }
                            None => None,
                        },
                        false,
                    )
                }
                EqualityKind::Tendon {
                    tendon1,
                    tendon2,
                    poly,
                } => {
                    data[..5].copy_from_slice(&poly.map(f));
                    (
                        EqType::Tendon,
                        tendon_id(tendon1).ok_or_else(|| {
                            format!("equality {:?}: no tendon {tendon1:?}", e.name)
                        })?,
                        match tendon2 {
                            Some(n) => Some(tendon_id(n).ok_or_else(|| {
                                format!("equality {:?}: no tendon {n:?}", e.name)
                            })?),
                            None => None,
                        },
                        false,
                    )
                }
            };
            equalities.push(Equality {
                name: e.name.clone(),
                ty,
                obj1,
                obj2,
                sites,
                data,
                sol: Sol::exact(e.softness, &e.exact),
                active0: e.active,
            });
        }
        // A flexcomp's `<edge equality>`, after the file's own: the reader
        // takes the `<equality>` sections before the bodies.
        for (fi, f) in flexes.iter().enumerate() {
            // Strain: one per element, a shell's faces or a solid's
            // non-empty cells.
            if f.edge_equality == 3 && f.order > 0 && !f.rigid && !f.exact.explicit_eq {
                let [cx, cy, cz] = f.cellnum;
                let elems: Vec<[f64; 3]> = if f.shell {
                    (0..2 * (cy * cz + cx * cz + cx * cy))
                        .map(|fe| [fe as f64, -1.0, -1.0])
                        .collect()
                } else {
                    let mut v = Vec::new();
                    for ci in 0..cx {
                        for cj in 0..cy {
                            for ck in 0..cz {
                                let e = ci * cy * cz + cj * cz + ck;
                                if f.cell_empty.get(e).copied().unwrap_or(false) {
                                    continue;
                                }
                                v.push([ci as f64, cj as f64, ck as f64]);
                            }
                        }
                    }
                    v
                };
                for el in elems {
                    let mut data = [0.0; 12];
                    data[..3].copy_from_slice(&el);
                    data[10] = 1.0;
                    equalities.push(Equality {
                        name: String::new(),
                        ty: EqType::FlexStrain,
                        obj1: fi,
                        obj2: None,
                        sites: false,
                        data,
                        sol: Sol {
                            solref: f.exact.edge_solref,
                            solimp: f.exact.edge_solimp,
                        },
                        active0: true,
                    });
                }
                continue;
            }
            if (f.edge_equality == 1 || f.edge_equality == 2) && !f.rigid && !f.exact.explicit_eq {
                let mut data = [0.0; 12];
                data[10] = 1.0;
                equalities.push(Equality {
                    name: String::new(),
                    ty: if f.edge_equality == 1 {
                        EqType::Flex
                    } else {
                        EqType::FlexVert
                    },
                    obj1: fi,
                    obj2: None,
                    sites: false,
                    data,
                    sol: Sol {
                        solref: f.exact.edge_solref,
                        solimp: f.exact.edge_solimp,
                    },
                    active0: true,
                });
            }
        }

        // ---- explicit pairs and exclusions
        let mut pairs = Vec::new();
        for p in &model.pairs {
            let f = |x: f32| p.exact.get(x).unwrap_or_else(|| f(x));
            let (Some(g1), Some(g2)) = (geom_id(&p.geom1), geom_id(&p.geom2)) else {
                return Err(format!("pair {:?} names a geom there is not", p.name));
            };
            pairs.push(Pair {
                solreffriction: p.solreffriction.map(f),
                geom1: g1,
                geom2: g2,
                condim: p.condim.clamp(1, 6) as usize,
                friction: p.friction.map(f),
                margin: f(p.margin),
                gap: f(p.gap),
                adhesion: f(p.adhesion),
                sol: Sol {
                    solref: p.solref.map(f),
                    solimp: p.solimp.map(f),
                },
            });
        }
        let mut excludes: Vec<(usize, usize)> = model
            .excluded_pairs
            .iter()
            .map(|&(a, b)| {
                let (a, b) = (body_of[a], body_of[b]);
                (a.min(b), a.max(b))
            })
            .collect();
        for (a, b) in &model.excluded_names {
            let id =
                |n: &String| body_id(n).ok_or_else(|| format!("<exclude>: body '{n}' not found"));
            let (a, b) = (id(a)?, id(b)?);
            excludes.push((a.min(b), a.max(b)));
        }

        // ---- sensors
        let mut sensors = Vec::new();
        let mut adr = 0;
        for s in &model.sensors {
            let f = |x: f32| s.exact.get(x).unwrap_or_else(|| f(x));
            let obj = |o: &SensorObject| -> Option<Obj> {
                Some(match o {
                    SensorObject::Body(n) => Obj::Body(body_id(n)?),
                    SensorObject::XBody(n) => Obj::XBody(body_id(n)?),
                    SensorObject::Geom(n) => Obj::Geom(geom_id(n)?),
                    SensorObject::Site(n) => Obj::Site(site_id(n)?),
                    SensorObject::Camera(n) => Obj::Camera(camera_id(n)?),
                })
            };
            let set = |g: &GeomSet| -> Option<Vec<DistObj>> {
                match g {
                    GeomSet::Geom(n) => Some(vec![DistObj::Geom(geom_id(n)?)]),
                    GeomSet::Body(n) => {
                        let b = body_id(n)?;
                        Some(
                            (0..geoms.len())
                                .filter(|&i| geoms[i].body == b)
                                .map(DistObj::Geom)
                                .collect(),
                        )
                    }
                    GeomSet::Site(n) => Some(vec![DistObj::Site(site_id(n)?)]),
                }
            };
            let cutoff = f(s.cutoff);
            let ty = (|| -> Option<(SensorType, Stage)> {
                use SensorKind as K;
                use SensorType as T;
                use Stage::*;
                let act = |n: &str| actuators.iter().position(|a: &Actuator| a.name == n);
                Some(match &s.kind {
                    K::JointPos(n) => (T::JointPos(joint_id(n)?), Pos),
                    K::JointVel(n) => (T::JointVel(joint_id(n)?), Vel),
                    K::BallQuat(n) => (T::BallQuat(joint_id(n)?), Pos),
                    K::BallAngVel(n) => (T::BallAngVel(joint_id(n)?), Vel),
                    K::ActuatorPos(n) => (T::ActuatorPos(act(n)?), Pos),
                    K::ActuatorVel(n) => (T::ActuatorVel(act(n)?), Vel),
                    K::ActuatorFrc(n) => (T::ActuatorFrc(act(n)?), Acc),
                    K::JointActuatorFrc(n) => (T::JointActuatorFrc(joint_id(n)?), Acc),
                    K::TendonActuatorFrc(n) => (T::TendonActuatorFrc(tendon_id(n)?), Acc),
                    K::TendonPos(n) => (T::TendonPos(tendon_id(n)?), Pos),
                    K::TendonVel(n) => (T::TendonVel(tendon_id(n)?), Vel),
                    K::FramePos(o) => (T::FramePos(obj(o)?), Pos),
                    K::FrameQuat(o) => (T::FrameQuat(obj(o)?), Pos),
                    K::FrameXAxis(o) => (T::FrameAxis(obj(o)?, 0), Pos),
                    K::FrameYAxis(o) => (T::FrameAxis(obj(o)?, 1), Pos),
                    K::FrameZAxis(o) => (T::FrameAxis(obj(o)?, 2), Pos),
                    K::FrameLinVel(o) => (T::FrameLinVel(obj(o)?), Vel),
                    K::FrameAngVel(o) => (T::FrameAngVel(obj(o)?), Vel),
                    K::FrameLinAcc(o) => (T::FrameLinAcc(obj(o)?), Acc),
                    K::FrameAngAcc(o) => (T::FrameAngAcc(obj(o)?), Acc),
                    K::SubtreeCom(n) => (T::SubtreeCom(body_id(n)?), Pos),
                    K::SubtreeLinVel(n) => (T::SubtreeLinVel(body_id(n)?), Vel),
                    K::SubtreeAngMom(n) => (T::SubtreeAngMom(body_id(n)?), Vel),
                    K::Gyro(n) => (T::Gyro(site_id(n)?), Vel),
                    K::Velocimeter(n) => (T::Velocimeter(site_id(n)?), Vel),
                    K::Accelerometer(n) => (T::Accelerometer(site_id(n)?), Acc),
                    K::Force(n) => (T::Force(site_id(n)?), Acc),
                    K::Torque(n) => (T::Torque(site_id(n)?), Acc),
                    K::Touch(n) => (T::Touch(site_id(n)?), Acc),
                    K::Magnetometer(n) => (T::Magnetometer(site_id(n)?), Pos),
                    K::Rays { object, fields } => (T::Rays(obj(object)?, *fields), Pos),
                    K::TouchGrid {
                        site,
                        size,
                        fov,
                        gamma,
                        channels,
                    } => (
                        T::TouchGrid(site_id(site)?, *size, *fov, *gamma, *channels),
                        Acc,
                    ),
                    K::Rangefinder(n) => (T::Rangefinder(site_id(n)?), Pos),
                    K::JointLimitPos(n) => (T::JointLimitPos(joint_id(n)?), Pos),
                    K::JointLimitVel(n) => (T::JointLimitVel(joint_id(n)?), Vel),
                    K::JointLimitFrc(n) => (T::JointLimitFrc(joint_id(n)?), Acc),
                    K::TendonLimitPos(n) => (T::TendonLimitPos(tendon_id(n)?), Pos),
                    K::TendonLimitVel(n) => (T::TendonLimitVel(tendon_id(n)?), Vel),
                    K::TendonLimitFrc(n) => (T::TendonLimitFrc(tendon_id(n)?), Acc),
                    K::GeomDist { from, to } => (T::GeomDist(set(from)?, set(to)?, cutoff), Pos),
                    K::GeomNormal { from, to } => {
                        (T::GeomNormal(set(from)?, set(to)?, cutoff), Pos)
                    }
                    K::GeomFromTo { from, to } => {
                        (T::GeomFromTo(set(from)?, set(to)?, cutoff), Pos)
                    }
                    K::EnergyPotential => (T::EnergyPotential, Pos),
                    K::CamProjection { site, camera } => {
                        (T::CamProjection(site_id(site)?, camera_id(camera)?), Pos)
                    }
                    K::InsideSite {
                        object,
                        site,
                        enclosed,
                    } => (T::InsideSite(obj(object)?, site_id(site)?, *enclosed), Pos),
                    // Read in the position stage, as MuJoCo reads it (a step late
                    // with `energy` on).
                    K::EnergyKinetic => (T::EnergyKinetic, Pos),
                    K::Clock => (T::Clock, Pos),
                    K::User { .. } => (T::User, Acc),
                    K::Contact(c) => {
                        use threers::loaders::robot::ContactReduce as R;
                        let first = if let Some(n) = &c.site {
                            Some(ContactObj::Site(site_id(n)?))
                        } else if let Some(n) = &c.geom1 {
                            Some(ContactObj::Geom(geom_id(n)?))
                        } else if let Some(n) = &c.body1 {
                            Some(ContactObj::Body(body_id(n)?))
                        } else if let Some(n) = &c.subtree1 {
                            Some(ContactObj::Subtree(body_id(n)?))
                        } else {
                            None
                        };
                        let second = if let Some(n) = &c.geom2 {
                            Some(ContactObj::Geom(geom_id(n)?))
                        } else if let Some(n) = &c.body2 {
                            Some(ContactObj::Body(body_id(n)?))
                        } else if let Some(n) = &c.subtree2 {
                            Some(ContactObj::Subtree(body_id(n)?))
                        } else {
                            None
                        };
                        (
                            T::Contact {
                                obj1: first,
                                obj2: second,
                                data: c.data,
                                num: c.num,
                                reduce: match c.reduce {
                                    R::None => 0,
                                    R::MinDist => 1,
                                    R::MaxForce => 2,
                                    R::NetForce => 3,
                                },
                            },
                            // `mjCSensor::Compile`: the stage follows what
                            // is asked for. Forces (the force and torque
                            // fields, the maxforce and netforce reductions)
                            // exist after the solver, velocities in the
                            // velocity stage; the rest is known once the
                            // contacts are.
                            if c.data[1]
                                || c.data[2]
                                || matches!(c.reduce, R::MaxForce | R::NetForce)
                            {
                                Acc
                            } else if c.data[7] || c.data[8] {
                                Vel
                            } else {
                                Pos
                            },
                        )
                    }
                    K::Tactile { geom, source, .. } => {
                        let md = super::mesh::process(source.as_ref()?, false).ok()?;
                        let frames =
                            (md.normal.len() == 3 * md.vert.len()).then(|| Arc::new(md.normal));
                        (
                            T::Tactile {
                                geom: geom_id(geom)?,
                                taxels: Arc::new(md.vert),
                                frames,
                                quat: md.quat,
                            },
                            Vel,
                        )
                    }
                })
            })();
            // An actuator sensor reads every output (three for an SO(3) servo).
            let dim = match (&ty, &s.kind) {
                (
                    Some((
                        SensorType::ActuatorPos(a)
                        | SensorType::ActuatorVel(a)
                        | SensorType::ActuatorFrc(a),
                        _,
                    )),
                    _,
                ) => actuators[*a].outnum,
                (Some((SensorType::Rays(Obj::Camera(c), _), _)), _) => {
                    let [w, h] = cameras[*c].resolution;
                    s.kind.dim() * (w * h).max(0) as usize
                }
                _ => s.kind.dim(),
            };
            // The enclosed `insidesite` takes compact convex shapes alone.
            if let Some((SensorType::InsideSite(o, _, true), _)) = &ty {
                let compact = |g: usize| {
                    matches!(
                        geoms[g].ty,
                        GeomType::Sphere
                            | GeomType::Capsule
                            | GeomType::Ellipsoid
                            | GeomType::Cylinder
                            | GeomType::Box
                            | GeomType::Mesh
                    )
                };
                let in_subtree = |mut b: usize, root: usize| loop {
                    if b == root {
                        break true;
                    }
                    if b == 0 {
                        break false;
                    }
                    b = bodies[b].parent;
                };
                let bad = match *o {
                    Obj::Camera(_) => {
                        Some("camera is not supported in enclosed insidesite sensor".to_string())
                    }
                    Obj::Geom(g) if !compact(g) => Some(format!(
                        "geom {:?} in enclosed insidesite sensor must be a compact convex shape",
                        geoms[g].name
                    )),
                    Obj::Body(b) | Obj::XBody(b) => {
                        let mine: Vec<usize> = (0..geoms.len())
                            .filter(|&g| {
                                if matches!(o, Obj::Body(_)) {
                                    geoms[g].body == b
                                } else {
                                    in_subtree(geoms[g].body, b)
                                }
                            })
                            .collect();
                        if let Some(&g) = mine.iter().find(|&&g| !compact(g)) {
                            Some(format!("geom {:?} in enclosed insidesite sensor must be a compact convex shape", geoms[g].name))
                        } else if mine.is_empty() {
                            Some(format!("body {:?} in enclosed insidesite sensor must have at least one geom", bodies[b].name))
                        } else {
                            None
                        }
                    }
                    _ => None,
                };
                if let Some(why) = bad {
                    return Err(format!("sensor {:?}: {why}", s.name));
                }
            }
            if let SensorKind::GeomDist { from, to }
            | SensorKind::GeomNormal { from, to }
            | SensorKind::GeomFromTo { from, to } = &s.kind
                && [from, to].iter().any(|g| {
                    matches!(g, GeomSet::Geom(n)
                        if geom_id(n).is_some_and(|i| geoms[i].ty == GeomType::HField))
                })
            {
                return Err(format!(
                    "sensor {:?}: height fields are not supported in geom distance sensors",
                    s.name
                ));
            }
            match ty {
                Some((ty, stage)) => {
                    sensors.push(Sensor {
                        name: s.name.clone(),
                        ty,
                        reference: s.reference.as_ref().and_then(obj),
                        dim,
                        adr,
                        stage,
                        cutoff,
                        delay: f(s.delay.seconds),
                        interval: s.interval.map(f),
                        nsample: s.delay.samples,
                        interp: s.delay.interp as u8,
                        historyadr: None,
                    });
                }
                None => {
                    return Err(format!(
                        "sensor {:?} ({:?}): what it reads is not in the model",
                        s.name, s.kind
                    ));
                }
            }
            adr += dim;
        }

        let nq = qpos0.len();
        let nv = dofs.len();
        let mut m = Model {
            body_bvh: Vec::new(),
            efm: None,
            nq,
            nv,
            na,
            nu,
            nout,
            nhistory: 0,
            ncap,
            nplastic,
            nmocap,
            nsensordata: adr,
            bodies,
            joints,
            dofs,
            geoms,
            sites,
            cameras,
            lights,
            skins,
            tendons,
            actuators,
            equalities,
            pairs,
            excludes,
            sensors,
            qpos0,
            qpos_spring,
            opt,
            meaninertia: 1.0,
            dof_treeid: Vec::new(),
            body_treeid: Vec::new(),
            tree_dofadr: Vec::new(),
            tree_dofnum: Vec::new(),
            dof_ancestors: Vec::new(),
            body_simple: Vec::new(),
            body_sameframe: Vec::new(),
            geom_sameframe: Vec::new(),
            site_sameframe: Vec::new(),
            dof_d_rows: Vec::new(),
            tree_sleep_policy: Vec::new(),
            dof_m0: Vec::new(),
            tree_bodyadr: Vec::new(),
            tree_bodynum: Vec::new(),
            dof_length: Vec::new(),
            tendon_trees: Vec::new(),
            ten_cols: Vec::new(),
            body_of,
            keyframes: model.keyframes.clone(),
            keyframes_exact: Vec::new(),
            flexes,
            warnings,
            callbacks: ActCallbacks::default(),
        };
        finish(&mut m, Some(model));
        super::setconst::set_const(&mut m);
        m.keyframes_exact = model
            .keyframes
            .iter()
            .map(|k| keyframe(&m, k))
            .collect::<Result<_, _>>()?;
        if let Some(e) = m.flexes.iter().find_map(|f| f.error.clone()) {
            return Err(e);
        }
        super::efm::check(&m)?;
        super::ipc::check(&m)?;
        // Flex elasticity under implicit and implicitfast needs the
        // discrete integrator's metric (`mj_checkDiscrete`'s engine error).
        if matches!(
            m.opt.integrator,
            Integrator::Implicit | Integrator::ImplicitFast
        ) && m.flexes.iter().any(|f| f.stiff_possible())
        {
            return Err("flex elasticity is no longer integrated implicitly under integrator='implicit' \
                        and 'implicitfast': set integrator='discrete', or 'Euler' with a small timestep"
                .to_string());
        }
        // `AutoSpringDamper`: joints sprung by a time constant, against the
        // inertia they carry at the model's pose.
        for (j, time, ratio) in spring_dampers {
            let (adr, n) = (m.joints[j].dofadr, m.joints[j].ty.nv());
            let mut inertia = 0.0;
            for i in adr..adr + n {
                inertia += m.dofs[i].invweight0;
            }
            inertia = n as f64 / inertia.max(1e-15);
            m.joints[j].stiffness = inertia / (time * time * ratio * ratio).max(1e-15);
            let damping = 2.0 * inertia / time.max(1e-15);
            for i in adr..adr + n {
                m.dofs[i].damping = damping;
            }
        }
        super::lengthrange::set_length_ranges(&mut m, &model.options.length_range)?;
        Ok(m)
    }
}

/// A keyframe laid out for the compiled model (`mjCModel::ResolveKeyframes`,
/// `ExpandKeyframe`, `mjCKey::Compile`): what it does not give is the
/// model's own pose, and rest.
fn keyframe(m: &Model, key: &threers::loaders::robot::RobotKeyframe) -> Result<KeyExact, String> {
    let from = |v: &[f32]| v.iter().map(|x| f(*x)).collect::<Vec<f64>>();
    let given = match &key.exact {
        Some(e) => (**e).clone(),
        None => threers::loaders::robot::KeyframeExact {
            time: f(key.time),
            qpos: from(&key.qpos),
            qvel: from(&key.qvel),
            ctrl: from(&key.ctrl),
            act: from(&key.act),
            mpos: from(&key.mpos),
            mquat: from(&key.mquat),
            ..Default::default()
        },
    };
    let mut out = KeyExact {
        time: given.time,
        qpos: m.qpos0.clone(),
        qvel: vec![0.0; m.nv],
        act: vec![0.0; m.na],
        ctrl: vec![0.0; m.nu],
        mpos: vec![0.0; 3 * m.nmocap],
        mquat: vec![0.0; 4 * m.nmocap],
        plastic: key.plastic.clone(),
    };
    for b in &m.bodies {
        if let Some(i) = b.mocapid {
            out.mpos[3 * i..3 * i + 3].copy_from_slice(&b.pos);
            out.mquat[4 * i..4 * i + 4].copy_from_slice(&b.quat);
        }
    }
    let put = |to: &mut [f64], from: &[f64]| {
        for (a, b) in to.iter_mut().zip(from) {
            *a = *b;
        }
    };
    put(&mut out.qpos, &given.qpos);
    put(&mut out.qvel, &given.qvel);
    put(&mut out.act, &given.act);
    put(&mut out.ctrl, &given.ctrl);
    put(&mut out.mpos, &given.mpos);
    put(&mut out.mquat, &given.mquat);
    for (name, qpos, qvel) in &given.joints {
        let j = m
            .joint(name)
            .ok_or_else(|| format!("keyframe {:?}: no joint {name:?}", key.name))?;
        let j = &m.joints[j];
        put(&mut out.qpos[j.qposadr..j.qposadr + j.ty.nq()], qpos);
        put(&mut out.qvel[j.dofadr..j.dofadr + j.ty.nv()], qvel);
    }
    for (name, pos, quat) in &given.mocap {
        let i = m
            .body(name)
            .and_then(|b| m.bodies[b].mocapid)
            .ok_or_else(|| format!("keyframe {:?}: no mocap body {name:?}", key.name))?;
        put(&mut out.mpos[3 * i..3 * i + 3], pos);
        put(&mut out.mquat[4 * i..4 * i + 4], quat);
    }
    for (i, ctrl) in &given.actuators {
        let a = &m.actuators[*i];
        let end = a.ctrladr + a.ctrlranges.len();
        put(&mut out.ctrl[a.ctrladr..end], ctrl);
    }
    let unit = |q: &mut [f64]| {
        normvec::<4>(q.try_into().expect("a quaternion"));
    };
    for j in &m.joints {
        let a = match j.ty {
            JointType::Free => j.qposadr + 3,
            JointType::Ball => j.qposadr,
            _ => continue,
        };
        unit(&mut out.qpos[a..a + 4]);
    }
    for q in out.mquat.chunks_exact_mut(4) {
        unit(q);
    }
    Ok(out)
}

/// What every model works out from its compiled parts, however it was
/// compiled: its trees, the mass matrix's sparsity, delay buffers and the
/// bodies' geom hierarchies. `robot` is the file it came from, for the
/// sleep policies and the actuators' armature and damping; an MJB model
/// carries those already.
pub(crate) fn finish(m: &mut Model, robot: Option<&RobotModel>) {
    // Trees: a dof with no parent starts one.
    for i in 0..m.nv {
        if m.dofs[i].parent.is_none() {
            m.tree_dofadr.push(i);
            m.tree_dofnum.push(0);
        }
        let t = m.tree_dofadr.len() - 1;
        m.tree_dofnum[t] += 1;
        m.dof_treeid.push(t);
    }
    m.body_treeid = (0..m.bodies.len())
        .map(|i| {
            let w = &m.bodies[m.bodies[i].weldid];
            (w.dofnum > 0).then(|| m.dof_treeid[w.dofadr])
        })
        .collect();
    let (simple, ancestors) = mass_sparsity(m);
    m.body_simple = simple;
    m.dof_ancestors = ancestors;
    let mut drows: Vec<Vec<usize>> = (0..m.nv).map(|i| vec![i]).collect();
    for i in 0..m.nv {
        let mut j = m.dofs[i].parent;
        while let Some(k) = j {
            drows[i].push(k);
            drows[k].push(i);
            j = m.dofs[k].parent;
        }
    }
    for r in &mut drows {
        r.sort_unstable();
    }
    m.dof_d_rows = drows;
    match robot {
        Some(model) => sleep_policy(m, model),
        None => {}
    }
    // Delays' history buffers: actuators', then sensors'.
    let mut adr = 0;
    for a in &mut m.actuators {
        if a.nsample > 0 {
            a.historyadr = Some(adr);
            adr += 2 + a.nsample + a.nsample * a.ctrlnum;
        }
    }
    for s in &mut m.sensors {
        if s.nsample > 0 {
            s.historyadr = Some(adr);
            adr += 2 + s.nsample + s.nsample * s.dim;
        }
    }
    m.nhistory = adr;
    if let Some(model) = robot {
        fold_actuator_passive(m, model);
    }
    m.body_bvh = (0..m.bodies.len())
        .map(|b| {
            let geoms: Vec<_> = (0..m.geoms.len())
                .filter(|&g| {
                    let geom = &m.geoms[g];
                    geom.body == b && (geom.contype != 0 || geom.conaffinity != 0)
                })
                .map(|g| {
                    (
                        g,
                        m.geoms[g].pos,
                        m.geoms[g].quat,
                        super::sdf::geom_aabb(m, g),
                    )
                })
                .collect();
            let body = &m.bodies[b];
            super::sdf_build::body_bvh(body.ipos, body.iquat, &geoms)
        })
        .collect();
}

/// An inertial as MuJoCo keeps it: centre, principal frame, mass, moments.
/// Actuators' `armature` and `damping` on what they drive, scaled by the
/// gear squared, added to the joint's or tendon's own as MuJoCo adds them
/// each step (`mj_actuatorArmature`, `mj_actuatorDamping`).
fn fold_actuator_passive(m: &mut Model, robot: &RobotModel) {
    let each: Vec<(f64, [f64; 3])> = robot
        .actuators
        .iter()
        .map(|ra| (f(ra.armature), ra.damping.map(f)))
        .collect();
    fold_actuator_passive_with(m, &each);
}

/// The fold itself, from each actuator's armature and damping (constant,
/// then the polynomial's two terms).
pub(crate) fn fold_actuator_passive_with(m: &mut Model, each: &[(f64, [f64; 3])]) {
    let n = m.actuators.len();
    let mut armature = vec![None::<f64>; m.joints.len()];
    let mut damping = vec![None::<(f64, [f64; 2])>; m.joints.len()];
    let mut ten_arm = vec![None::<f64>; m.tendons.len()];
    let mut ten_damp = vec![None::<(f64, [f64; 2])>; m.tendons.len()];
    for k in 0..n {
        let (ra_arm, ra_damp) = each[k];
        let a = &m.actuators[k];
        let g2 = a.gear[0] * a.gear[0];
        let arm = ra_arm * g2;
        let damp = ra_damp[0] * g2;
        let poly = [ra_damp[1] * g2, ra_damp[2] * g2];
        match a.trn {
            Trn::Joint(j) | Trn::JointInParent(j) => {
                m.joints[j].actuator_passive |= ra_arm != 0.0 || ra_damp != [0.0; 3];
                armature[j] = Some(armature[j].map_or(arm, |x| x + arm));
                damping[j] = Some(match damping[j] {
                    None => (damp, poly),
                    Some((d0, p)) => (d0 + damp, [p[0] + poly[0], p[1] + poly[1]]),
                });
            }
            Trn::Tendon(t) => {
                ten_arm[t] = Some(ten_arm[t].map_or(arm, |x| x + arm));
                ten_damp[t] = Some(match ten_damp[t] {
                    None => (damp, poly),
                    Some((d0, p)) => (d0 + damp, [p[0] + poly[0], p[1] + poly[1]]),
                });
            }
            _ => {}
        }
    }
    for (j, joint) in m.joints.iter().enumerate() {
        let num = joint.ty.nv();
        for i in joint.dofadr..joint.dofadr + num {
            if let Some(x) = armature[j] {
                m.dofs[i].armature += x;
            }
            if let Some((x, p)) = damping[j] {
                m.dofs[i].damping += x;
                m.dofs[i].damping_poly[0] += p[0];
                m.dofs[i].damping_poly[1] += p[1];
            }
        }
    }
    for (t, ten) in m.tendons.iter_mut().enumerate() {
        if let Some(x) = ten_arm[t] {
            ten.armature += x;
        }
        if let Some((x, p)) = ten_damp[t] {
            ten.damping += x;
            ten.damping_poly[0] += p[0];
            ten.damping_poly[1] += p[1];
        }
    }
}

/// The trees each tendon's path touches, in its order (`tendon_treeid`).
pub(super) fn set_tendon_trees(m: &mut Model) {
    let wrap_tree = |m: &Model, w: &Wrap| -> Option<usize> {
        let body = match w {
            Wrap::Joint { dof, .. } => m.dofs[*dof].body,
            Wrap::Site(s) => m.sites[*s].body,
            Wrap::Geom { geom, .. } | Wrap::Spool { geom, .. } => m.geoms[*geom].body,
            Wrap::Pulley(_) => return None,
        };
        m.body_treeid[body]
    };
    m.tendon_trees = m
        .tendons
        .iter()
        .map(|t| {
            let mut trees = Vec::new();
            for w in &t.wraps {
                if let Some(tr) = wrap_tree(m, w)
                    && !trees.contains(&tr)
                {
                    trees.push(tr);
                }
            }
            trees
        })
        .collect();
}

/// MuJoCo's sleep policies: the compiler's `auto` — never for trees an
/// actuator drives or a springy tendon ties to another — or the root
/// body's own; and each tree's bodies, each tendon's trees.
fn sleep_policy(m: &mut Model, robot: &RobotModel) {
    const AUTO: u8 = 0;
    const AUTO_NEVER: u8 = 1;
    const AUTO_ALLOWED: u8 = 2;
    let ntree = m.tree_dofadr.len();
    let nb = m.bodies.len();
    m.tree_bodyadr = vec![0; ntree];
    m.tree_bodynum = vec![0; ntree];
    let mut current: Option<usize> = None;
    for i in 1..nb {
        if let Some(t) = m.body_treeid[i] {
            if current.is_none_or(|c| t > c) {
                m.tree_bodyadr[t] = i;
                current = Some(t);
            }
            m.tree_bodynum[t] += 1;
        }
    }
    let mut policy = vec![AUTO; ntree];
    for (ri, rb) in robot.bodies.iter().enumerate() {
        let b = m.body_of[ri];
        let Some(t) = m.body_treeid.get(b).copied().flatten() else {
            continue;
        };
        policy[t] = match rb.sleep.as_str() {
            "never" => 3,
            "allowed" => 4,
            "init" => 5,
            _ => continue,
        };
    }
    set_tendon_trees(m);
    let never = |policy: &mut Vec<u8>, t: Option<usize>| {
        if let Some(t) = t
            && policy[t] == AUTO
        {
            policy[t] = AUTO_NEVER;
        }
    };
    for a in &m.actuators {
        match a.trn {
            Trn::Joint(j) | Trn::JointInParent(j) => {
                never(&mut policy, m.body_treeid[m.joints[j].body])
            }
            Trn::SliderCrank { crank, slider, .. } => {
                never(&mut policy, m.body_treeid[m.sites[crank].body]);
                never(&mut policy, m.body_treeid[m.sites[slider].body]);
            }
            Trn::Site { site, refsite } => {
                never(&mut policy, m.body_treeid[m.sites[site].body]);
                if let Some(r) = refsite {
                    never(&mut policy, m.body_treeid[m.sites[r].body]);
                }
            }
            Trn::Body(b) => never(&mut policy, m.body_treeid[b]),
            Trn::So3Joint(j) => never(&mut policy, m.body_treeid[m.joints[j].body]),
            Trn::So3Site { site, refsite } => {
                never(&mut policy, m.body_treeid[m.sites[site].body]);
                never(&mut policy, m.body_treeid[m.sites[refsite].body]);
            }
            Trn::Tendon(t) => {
                for &tr in &m.tendon_trees[t] {
                    never(&mut policy, Some(tr));
                }
            }
        }
    }
    for (i, t) in m.tendons.iter().enumerate() {
        let trees = &m.tendon_trees[i];
        let actuated = m
            .actuators
            .iter()
            .any(|a| matches!(a.trn, Trn::Tendon(k) if k == i));
        if trees.len() < 2
            || (trees.len() == 2
                && t.stiffness == 0.0
                && t.stiffness_poly == [0.0; 2]
                && t.damping == 0.0
                && t.damping_poly == [0.0; 2]
                && !actuated)
        {
            continue;
        }
        for &tr in trees {
            never(&mut policy, Some(tr));
        }
    }
    // A flex neither an equality nor the metric holds never sleeps on its
    // own.
    for (fi, f) in m.flexes.iter().enumerate() {
        if f.edge_equality != 0 || f.possible() {
            continue;
        }
        for b in super::sleep::flex_bodies(m, fi) {
            never(&mut policy, m.body_treeid[b]);
        }
    }
    for p in &mut policy {
        if *p == AUTO {
            *p = AUTO_ALLOWED;
        }
    }
    m.tree_sleep_policy = policy;
}

/// MuJoCo's `body_simple` and `dof_simplenum`, and from them each dof's
/// row of the mass matrix: its ancestors, or none for a dof of a body
/// whose inertial frame is its own, whose joints sit at its origin along
/// its axes, and that is a root (or hangs from a fixed child of the
/// world) with no children.
fn mass_sparsity(m: &Model) -> (Vec<u8>, Vec<Vec<usize>>) {
    const EPS: f64 = 1e-6;
    let nb = m.bodies.len();
    let null_pose = |pos: V3, q: Q4| {
        pos.iter().all(|x| x.abs() < EPS)
            && ((q[0] - 1.0).abs() < EPS
                && q[1].abs() < EPS
                && q[2].abs() < EPS
                && q[3].abs() < EPS
                || (q[0] + 1.0).abs() < EPS
                    && q[1].abs() < EPS
                    && q[2].abs() < EPS
                    && q[3].abs() < EPS)
    };
    let mut simple = vec![false; nb];
    for i in 1..nb {
        let b = &m.bodies[i];
        let p = b.parent;
        simple[i] = null_pose(b.ipos, b.iquat)
            && (b.rootid == i || (m.bodies[p].parent == 0 && m.bodies[p].dofnum == 0));
    }
    for i in 1..nb {
        if m.bodies[i].parent > 0 {
            simple[m.bodies[i].parent] = false;
        }
        let b = &m.bodies[i];
        let mut rotfound = false;
        for j in b.jntadr..b.jntadr + b.jntnum {
            let jt = &m.joints[j];
            let aligned = jt.axis.iter().filter(|x| x.abs() > 1e-14).count() == 1;
            if rotfound
                || !jt.pos.iter().all(|x| x.abs() < EPS)
                || (matches!(jt.ty, JointType::Hinge | JointType::Slide) && !aligned)
            {
                simple[i] = false;
            }
            if matches!(jt.ty, JointType::Ball | JointType::Hinge) {
                rotfound = true;
            }
        }
    }
    // Simple level 2: slides alone.
    let mut level: Vec<u8> = (0..nb)
        .map(|i| {
            let b = &m.bodies[i];
            if !simple[i] {
                0
            } else if b.dofnum > 0
                && (b.jntadr..b.jntadr + b.jntnum).all(|j| m.joints[j].ty == JointType::Slide)
            {
                2
            } else {
                1
            }
        })
        .collect();
    for t in m.tendons.iter().filter(|t| t.armature != 0.0) {
        for w in &t.wraps {
            match w {
                Wrap::Site(s) => simple[m.sites[*s].body] = false,
                Wrap::Geom { geom, .. } | Wrap::Spool { geom, .. } => {
                    simple[m.geoms[*geom].body] = false
                }
                _ => {}
            }
        }
    }
    for i in 0..nb {
        if !simple[i] {
            level[i] = 0;
        }
    }
    let nv = m.nv;
    let mut simplenum = vec![0usize; nv];
    let mut count = 0;
    for i in (0..nv).rev() {
        count = if simple[m.dofs[i].body] { count + 1 } else { 0 };
        simplenum[i] = count;
    }
    let rows = (0..nv)
        .map(|i| {
            if simplenum[i] > 0 {
                return Vec::new();
            }
            let mut chain = Vec::new();
            let mut j = m.dofs[i].parent;
            while let Some(k) = j {
                chain.push(k);
                j = m.dofs[k].parent;
            }
            chain.reverse();
            chain
        })
        .collect();
    (level, rows)
}

/// Two numbers of an element no single `f32` tells apart.
fn clashes(model: &RobotModel) -> Result<(), String> {
    let bodies = model.bodies.iter();
    let all = bodies
        .clone()
        .flat_map(|b| b.joints.iter().map(|j| (&j.name, &j.exact)))
        .chain(bodies.flat_map(|b| b.geoms.iter().map(|g| (&g.name, &g.numbers))))
        .chain(model.actuators.iter().map(|a| (&a.name, &a.exact)))
        .chain(model.tendons.iter().map(|t| (&t.name, &t.exact)))
        .chain(model.equalities.iter().map(|e| (&e.name, &e.exact)))
        .chain(model.pairs.iter().map(|p| (&p.name, &p.exact)))
        .chain(model.sensors.iter().map(|s| (&s.name, &s.exact)))
        .chain(model.sites.iter().map(|s| (&s.name, &s.exact)))
        .chain([(&model.name, &model.options.exact)]);
    for (name, exact) in all {
        if let Some((a, b)) = exact.clash() {
            return Err(format!(
                "{name:?}: {a} and {b} in one element are the same in single precision"
            ));
        }
    }
    Ok(())
}

/// `mjuu_frameaccumChild`.
pub(super) fn frame_child(frame: (V3, Q4), child: (V3, Q4)) -> (V3, Q4) {
    (
        add(frame.0, mat_vec(&user_quat_to_mat(frame.1), child.0)),
        user_mul_quat(frame.1, child.1),
    )
}

/// A primitive's size fitted to a mesh, and its centre in the mesh's frame
/// (`mjCMesh::FitGeom`).
fn fit_geom(ty: GeomType, mesh: &super::mesh::MeshData, aabb: bool, size: &mut V3) -> V3 {
    if !aabb {
        let b = mesh.boxsz;
        *size = match ty {
            GeomType::Sphere => [(b[0] + b[1] + b[2]) / 3.0, 0.0, 0.0],
            GeomType::Capsule => {
                let r = (b[0] + b[1]) / 2.0;
                [r, (b[2] - r / 2.0).max(0.0), 0.0]
            }
            GeomType::Cylinder => [(b[0] + b[1]) / 2.0, b[2], 0.0],
            _ => b,
        };
        return [0.0; 3];
    }
    let a = mesh.aamm;
    let centre = [0, 1, 2].map(|k| (a[k] + a[k + 3]) / 2.0);
    let s = [0, 1, 2].map(|k| a[k + 3] - centre[k]);
    *size = match ty {
        GeomType::Sphere => [s[0].max(s[1]).max(s[2]), 0.0, 0.0],
        GeomType::Capsule => [s[0].max(s[1]), s[2] - s[0].max(s[1]), 0.0],
        GeomType::Cylinder => [s[0].max(s[1]), s[2], 0.0],
        _ => s,
    };
    centre
}

/// `discardvisual`: what collides, has fluid forces or is named by another
/// element stays.
fn discard_visual(model: &RobotModel, geoms: &mut Vec<Geom>, bodies: &mut [Body]) {
    let mut named: std::collections::HashSet<&str> = Default::default();
    for p in &model.pairs {
        named.extend([p.geom1.as_str(), p.geom2.as_str()]);
    }
    for t in &model.tendons {
        if let TendonPath::Spatial(steps) = &t.path {
            for s in steps {
                if let TendonStep::Geom { geom, .. } | TendonStep::Spool { geom, .. } = s {
                    named.insert(geom);
                }
            }
        }
    }
    named.extend(model.tuple_geoms.iter().map(String::as_str));
    for s in &model.sensors {
        named.extend(s.kind.geoms());
        if let Some(SensorObject::Geom(g)) = &s.reference {
            named.insert(g);
        }
    }
    geoms.retain(|g| {
        g.contype != 0 || g.conaffinity != 0 || g.fluid.is_some() || named.contains(g.name.as_str())
    });
    for b in bodies.iter_mut() {
        (b.contype, b.conaffinity) = (0, 0);
    }
    for g in geoms.iter() {
        bodies[g.body].contype |= g.contype;
        bodies[g.body].conaffinity |= g.conaffinity;
    }
}

/// An `<inertial>` as the compiler takes it: a diagonal in its frame, or a
/// full tensor turned into the body's and decomposed.
/// Moments below `bound`, the compiler's least, are raised later.
fn inertial(e: &InertialExact, bound: f64) -> Result<(V3, Q4, f64, V3), String> {
    let pos = [e.pose[0], e.pose[1], e.pose[2]];
    let quat = [e.pose[3], e.pose[4], e.pose[5], e.pose[6]];
    let t = e.inertia;
    if !e.full {
        return Ok((pos, quat, e.mass, [t[0], t[1], t[2]]));
    }
    let full = [t[0], t[3], t[4], t[3], t[1], t[5], t[4], t[5], t[2]];
    // `mjuu_mulRMRT`.
    let r = user_quat_to_mat(quat);
    let rm = mat_mul(&r, &full);
    let at = |i: usize, j: usize| {
        rm[3 * i] * r[3 * j] + rm[3 * i + 1] * r[3 * j + 1] + rm[3 * i + 2] * r[3 * j + 2]
    };
    let (xy, xz, yz) = (at(0, 1), at(0, 2), at(1, 2));
    let (moments, quat) = eig3(&[at(0, 0), xy, xz, xy, at(1, 1), yz, xz, yz, at(2, 2)]);
    if moments[2] < 1e-14 && (bound <= 0.0 || moments[2] < -1e-14 * moments[0].max(1.0)) {
        return Err("inertia must have positive eigenvalues".into());
    }
    Ok((pos, quat, e.mass, moments))
}

fn principal(i: &Inertial, frame: Option<Quaternion>) -> (V3, Q4, f64, V3) {
    let t = i.inertia.map(f);
    let full = [t[0], t[3], t[4], t[3], t[1], t[5], t[4], t[5], t[2]];
    let (moments, quat) = match frame {
        Some(q) => {
            let q = q4(q);
            let r = user_quat_to_mat(q);
            let d = mat_mul(&mat_t_mul(&r, &full), &r);
            ([d[0], d[4], d[8]], q)
        }
        None => eig3(&full),
    };
    (v3(i.center), quat, f(i.mass), moments)
}

fn options(model: &RobotModel) -> Options {
    let o = &model.options;
    let f = |x: f32| o.exact.get(x).unwrap_or_else(|| f(x));
    let v3 = |v: Vector3| [f(v.x), f(v.y), f(v.z)];
    Options {
        timestep: f(o.timestep),
        gravity: model.gravity.map_or([0.0, 0.0, -9.81], v3),
        wind: v3(o.wind),
        magnetic: model.magnetic.map_or([0.0, -0.5, 0.0], v3),
        density: f(o.density),
        viscosity: f(o.viscosity),
        integrator: o.integrator,
        cone: if o.elliptic_cones {
            Cone::Elliptic
        } else {
            Cone::Pyramidal
        },
        impratio: f(o.impratio),
        solver: o.solver,
        iterations: o.iterations,
        tolerance: f(o.tolerance),
        ls_iterations: o.ls_iterations,
        ls_tolerance: f(o.ls_tolerance),
        noslip_iterations: o.noslip_iterations,
        noslip_tolerance: f(o.noslip_tolerance),
        ccd_tolerance: f(o.ccd_tolerance),
        ccd_iterations: o.ccd_iterations,
        sdf_iterations: o.sdf_iterations,
        sdf_initpoints: o.sdf_initpoints,
        disableactuator: o.disableactuator,
        fricmix: o.fricmix,
        solmix: o.solmix,
        jacobian: o.jacobian,
        o_margin: f(o.o_margin),
        o_sol: Sol::exact(o.o_softness, &o.exact),
        o_friction: o.o_friction.map(f),
        constraint: o.flag("constraint"),
        equality: o.flag("equality"),
        frictionloss: o.flag("frictionloss"),
        limit: o.flag("limit"),
        contact: o.flag("contact"),
        spring: o.flag("spring") && o.flag("passive"),
        damper: o.flag("damper") && o.flag("passive"),
        gravity_on: o.flag("gravity"),
        clampctrl: o.flag("clampctrl"),
        warmstart: o.flag("warmstart"),
        filterparent: o.flag("filterparent"),
        midphase: o.flag("midphase"),
        actuation: o.flag("actuation"),
        refsafe: o.flag("refsafe"),
        sensor: o.flag("sensor"),
        eulerdamp: o.flag("eulerdamp"),
        override_contacts: o.flag("override"),
        energy: o.flag("energy"),
        nativeccd: o.flag("nativeccd"),
        multiccd: o.flag("multiccd"),
        island: o.flag("island"),
        sleep: o.flag("sleep"),
        sleep_tolerance: f(o.sleep_tolerance),
        invdiscrete: o.flag("invdiscrete"),
        diagexact: o.flag("diagexact"),
        speculative: o.flag("speculative"),
        fwdinv: o.flag("fwdinv"),
        autoreset: o.flag("autoreset"),
        primalnoslip: o.flag("primalnoslip"),
        ipc: o.flag("ipc"),
    }
}
