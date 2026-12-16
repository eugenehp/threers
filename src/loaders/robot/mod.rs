//! Robot descriptions: URDF and MuJoCo's MJCF, read into one model of bodies,
//! joints, inertia and geometry.
//!
//! The model is a description, not a simulation: it says where each body sits
//! relative to its parent, how it may move against it, what it weighs and what
//! shapes it has, in the file's own units and frame (both formats are Z-up,
//! metres and radians once parsed). `threers-physics` turns one into rigid
//! bodies, joints and scene nodes (`threers_physics::robot`); anything else
//! that wants a robot's structure can read it here.
//!
//! What a format says that the model has no place for — sensors, actuators'
//! transmissions, tendons, URDF `<transmission>` — is not dropped silently:
//! each kind is named once in [`RobotModel::warnings`].

mod mjcf;
mod urdf;
mod visual;
mod writer;
pub use writer::{write_mjcf, MjcfExport};

use crate::core::BufferGeometry;
use crate::math::{Quaternion, Vector3};
use std::sync::Arc;

pub use mjcf::parse_mjcf;
pub use urdf::parse_urdf;

/// A rigid transform: rotate, then translate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    pub position: Vector3,
    pub rotation: Quaternion,
}

impl Default for Pose {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Pose {
    pub const IDENTITY: Self = Self {
        position: Vector3::ZERO,
        rotation: Quaternion {
            x: 0.0,
            y: 0.0,
            z: 0.0,
            w: 1.0,
        },
    };

    pub fn new(position: Vector3, rotation: Quaternion) -> Self {
        Self { position, rotation }
    }

    /// `self` then `local`: the pose `local` is given in, placed by `self`.
    pub fn compose(&self, local: &Pose) -> Pose {
        Pose {
            position: self.transform_point(local.position),
            rotation: self.rotation.multiply(local.rotation).normalize(),
        }
    }

    pub fn transform_point(&self, p: Vector3) -> Vector3 {
        p.apply_quaternion(self.rotation) + self.position
    }

    pub fn transform_vector(&self, v: Vector3) -> Vector3 {
        v.apply_quaternion(self.rotation)
    }

    pub fn inverse(&self) -> Pose {
        let r = self.rotation.conjugate();
        Pose {
            position: (-self.position).apply_quaternion(r),
            rotation: r,
        }
    }
}

/// A robot, or a whole MJCF world: bodies in a tree, each placed relative to
/// its parent.
#[derive(Debug, Clone, Default)]
pub struct RobotModel {
    pub name: String,
    /// Parents come before their children.
    pub bodies: Vec<RobotBody>,
    /// Pairs of bodies (indices into `bodies`) that never collide: MJCF
    /// `<contact><exclude>`. Parent and child are excluded anyway.
    pub excluded_pairs: Vec<(usize, usize)>,
    /// MJCF `<option gravity>`, in the file's frame; `None` for the
    /// format's default (URDF has none to give).
    pub gravity: Option<Vector3>,
    /// MJCF `<option magnetic>`, the global field magnetometers read, in
    /// the file's frame; `None` for MuJoCo's default, `(0, -0.5, 0)`.
    pub magnetic: Option<Vector3>,
    /// MJCF actuators that drive a joint, in file order.
    pub actuators: Vec<RobotActuator>,
    /// MJCF sites: named frames on bodies, where sensors sit.
    pub sites: Vec<RobotSite>,
    /// MJCF sensors this model can read, in file order.
    pub sensors: Vec<RobotSensor>,
    /// MJCF tendons, as paths to measure.
    pub tendons: Vec<RobotTendon>,
    /// MJCF equality constraints.
    pub equalities: Vec<RobotEquality>,
    /// MJCF keyframes: states to reset to.
    pub keyframes: Vec<RobotKeyframe>,
    /// MJCF cameras, in file order.
    pub cameras: Vec<RobotCamera>,
    /// MJCF lights, in file order.
    pub lights: Vec<RobotLight>,
    /// Materials geoms name ([`RobotGeom::material`]): MJCF `<material>`,
    /// URDF `<material>` with a texture.
    pub materials: Vec<RobotMaterial>,
    /// Textures, decoded or generated: MJCF `<texture>`, URDF material
    /// textures.
    pub textures: Vec<RobotTexture>,
    /// The texture MJCF draws behind everything (`type="skybox"`).
    pub skybox: Option<String>,
    /// MJCF `<visual><headlight>`: the light that rides with the viewer.
    pub headlight: Headlight,
    /// MJCF `<option>`: the simulation's settings.
    pub options: ModelOptions,
    /// MJCF `<contact><pair>`s: geom pairs that collide whatever their
    /// filters say, with their own contact settings.
    pub pairs: Vec<ContactPair>,
    /// MJCF `<flexcomp>`s: deformable objects.
    pub flexes: Vec<RobotFlex>,
    /// What the file says that the model has no place for, one line per kind.
    pub warnings: Vec<String>,
}

impl RobotModel {
    /// The material called `name`.
    pub fn material(&self, name: &str) -> Option<&RobotMaterial> {
        self.materials.iter().find(|m| m.name == name)
    }

    /// The texture called `name`.
    pub fn texture(&self, name: &str) -> Option<&RobotTexture> {
        self.textures.iter().find(|t| t.name == name)
    }

    /// The index of the body called `name`.
    pub fn body(&self, name: &str) -> Option<usize> {
        self.bodies.iter().position(|b| b.name == name)
    }

    /// Every body's pose in the model's frame.
    pub fn world_poses(&self) -> Vec<Pose> {
        let mut out: Vec<Pose> = Vec::with_capacity(self.bodies.len());
        for b in &self.bodies {
            let pose = match b.parent {
                Some(p) => out[p].compose(&b.pose),
                None => b.pose,
            };
            out.push(pose);
        }
        out
    }

    fn warn_once(&mut self, line: String) {
        if !self.warnings.contains(&line) {
            self.warnings.push(line);
        }
    }
}

/// One rigid body: a URDF link or an MJCF `<body>` (or the MJCF world, whose
/// geoms are fixed).
#[derive(Debug, Clone, Default)]
pub struct RobotBody {
    pub name: String,
    /// `None` for a body placed in the world.
    pub parent: Option<usize>,
    /// Relative to the parent's frame, or the world's.
    pub pose: Pose,
    /// How this body may move against its parent, applied in order (MJCF
    /// allows several, as `parent → first → … → last → body`). Empty welds it
    /// to the parent — or, for a body with no parent, to the world.
    pub joints: Vec<RobotJoint>,
    /// `None`: take mass from the geoms' volumes and densities.
    pub inertial: Option<Inertial>,
    pub geoms: Vec<RobotGeom>,
    /// MJCF `mocap`: moved by the program, not by physics.
    pub mocap: bool,
    /// The fraction of its weight held up by a force at its centre of mass
    /// (MuJoCo's `gravcomp`).
    pub gravcomp: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RobotJointKind {
    /// Rotation about `axis` (MJCF `hinge`; URDF `revolute`, `continuous`).
    Hinge,
    /// Translation along `axis` (MJCF `slide`; URDF `prismatic`).
    Slide,
    /// Free rotation about `position`.
    Ball,
    /// Six degrees of freedom: the body moves on its own.
    Free,
    /// URDF `planar`: free in the plane normal to `axis`.
    Planar,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RobotJoint {
    pub name: String,
    pub kind: RobotJointKind,
    /// In the child body's frame.
    pub position: Vector3,
    /// Unit, in the child body's frame.
    pub axis: Vector3,
    /// In radians or metres, measured from the joint's reference (`reference`).
    /// A ball joint's is a cone: `.1` is the most it may turn from the
    /// model's pose.
    pub range: Option<(f32, f32)>,
    /// The joint coordinate at the model's pose (MJCF `ref`; 0 for URDF).
    pub reference: f32,
    /// Torque or force per unit of joint speed.
    pub damping: f32,
    /// Torque or force per unit of displacement from `spring_reference`.
    pub stiffness: f32,
    pub spring_reference: f32,
    /// Dry friction (MJCF `frictionloss`, URDF `dynamics friction`).
    pub friction: f32,
}

impl RobotJoint {
    pub fn new(name: impl Into<String>, kind: RobotJointKind) -> Self {
        Self {
            name: name.into(),
            kind,
            position: Vector3::ZERO,
            axis: Vector3::new(0.0, 0.0, 1.0),
            range: None,
            reference: 0.0,
            damping: 0.0,
            stiffness: 0.0,
            spring_reference: 0.0,
            friction: 0.0,
        }
    }
}

/// What an actuator does with its control `ctrl`, in MuJoCo's terms (the
/// joint coordinate `q` scaled by the actuator's `gear`).
#[derive(Debug, Clone, PartialEq)]
pub enum ActuatorKind {
    /// A force or torque of `gear · gain · ctrl` (MJCF `motor`, gain 1; and
    /// `general` with no bias).
    Motor { gain: f32 },
    /// A servo: `kp · (ctrl − q) − kv · q̇` (MJCF `position`, and `general`
    /// with an affine bias of that form).
    Position { kp: f32, kv: f32 },
    /// A velocity servo: `kv · (ctrl − q̇)` (MJCF `velocity`).
    Velocity { kv: f32 },
    /// MuJoCo's general actuator: `force = gain · input + bias`, `input` the
    /// control or (with dynamics) an activation that follows it — muscles,
    /// cylinders, filtered and integrating servos, dampers, adhesion.
    General(Box<GeneralActuator>),
}

/// The parts of MuJoCo's general actuator model.
#[derive(Debug, Clone, PartialEq)]
pub struct GeneralActuator {
    pub dynamics: ActuatorDynamics,
    pub gain: ActuatorGain,
    pub bias: ActuatorBias,
    /// Where the activation is held, when limited.
    pub act_range: Option<(f32, f32)>,
    /// The actuator length's range, a muscle's scale; `None` to derive it
    /// from what it drives.
    pub length_range: Option<(f32, f32)>,
}

/// How the activation follows the control (`act' = f(ctrl, act)`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ActuatorDynamics {
    /// No activation: the control is the input.
    None,
    /// `act' = ctrl`.
    Integrator,
    /// `act' = (ctrl − act) / tau`, stepped by Euler.
    Filter { tau: f32 },
    /// The same, integrated exactly over each step.
    FilterExact { tau: f32 },
    /// MuJoCo's muscle activation (Millard et al. 2013): time constants
    /// that grow and shrink with activation, switched (or blended over
    /// `smoothing`) by whether the control exceeds it.
    Muscle {
        tau_act: f32,
        tau_deact: f32,
        smoothing: f32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ActuatorGain {
    Fixed(f32),
    /// `g₀ + g₁·length + g₂·velocity`.
    Affine([f32; 3]),
    /// The muscle's active force-length-velocity curve.
    Muscle(MuscleParams),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ActuatorBias {
    None,
    /// `b₀ + b₁·length + b₂·velocity`.
    Affine([f32; 3]),
    /// The muscle's passive force.
    Muscle(MuscleParams),
}

/// MuJoCo's muscle parameters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MuscleParams {
    /// The operating range of normalized length (0.75, 1.05).
    pub range: (f32, f32),
    /// Peak active force; negative: `scale / acc0`.
    pub force: f32,
    pub scale: f32,
    /// Normalized lengths where the active force vanishes (0.5, 1.6).
    pub lmin: f32,
    pub lmax: f32,
    /// Shortening velocity at which force vanishes, in optimal lengths per
    /// second (1.5).
    pub vmax: f32,
    /// Passive force at `lmax`, relative to peak (1.3).
    pub fpmax: f32,
    /// Active force when lengthening fast, relative to peak (1.2).
    pub fvmax: f32,
}

impl Default for MuscleParams {
    fn default() -> Self {
        Self {
            range: (0.75, 1.05),
            force: -1.0,
            scale: 200.0,
            lmin: 0.5,
            lmax: 1.6,
            vmax: 1.5,
            fpmax: 1.3,
            fvmax: 1.2,
        }
    }
}

impl MuscleParams {
    /// From MuJoCo's packed `(range[2], force, scale, lmin, lmax, vmax,
    /// fpmax, fvmax)`, missing values defaulted.
    pub fn from_prm(p: &[f32]) -> Self {
        let d = Self::default();
        let at = |i: usize, or: f32| p.get(i).copied().unwrap_or(or);
        Self {
            range: (at(0, d.range.0), at(1, d.range.1)),
            force: at(2, d.force),
            scale: at(3, d.scale),
            lmin: at(4, d.lmin),
            lmax: at(5, d.lmax),
            vmax: at(6, d.vmax),
            fpmax: at(7, d.fpmax),
            fvmax: at(8, d.fvmax),
        }
    }
}

/// What an actuator drives, by name.
#[derive(Debug, Clone, PartialEq)]
pub enum ActuatorTarget {
    Joint(String),
    /// A tendon's length: its force acts along the tendon, positive
    /// lengthening it, as in MuJoCo.
    Tendon(String),
    /// A wrench at a site: force along `gear[0..3]` and torque about
    /// `gear[3..6]`, in the site's frame — or, with a `refsite`, in that
    /// site's frame, as Cartesian control of one site relative to another.
    Site {
        site: String,
        refsite: Option<String>,
        gear: [f32; 6],
    },
    /// Adhesion: pulls the body onto what it touches.
    Body(String),
}

/// An actuator driving a joint or a tendon.
#[derive(Debug, Clone, PartialEq)]
pub struct RobotActuator {
    pub name: String,
    /// What it drives.
    pub target: ActuatorTarget,
    pub kind: ActuatorKind,
    /// Joint coordinates per unit of actuator length (MJCF `gear`'s first
    /// component).
    pub gear: f32,
    /// What `ctrl` is clamped to, when limited.
    pub ctrl_range: Option<(f32, f32)>,
    /// What the actuator's force is clamped to, when limited.
    pub force_range: Option<(f32, f32)>,
    /// What it acts on is its control this long ago.
    pub delay: Delay,
}

/// An MJCF `<key>`: a state, in MuJoCo's layout. `qpos` takes each joint in
/// model order — a free joint's position and quaternion `[w, x, y, z]` (7),
/// a ball's quaternion (4), a hinge's or slide's coordinate (1); `qvel` its
/// velocity (free: linear in the world, angular in the body's frame, 6; ball:
/// in the body's frame, 3; 1). Shorter than the model's, the rest is the
/// model's own pose, and rest.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RobotKeyframe {
    pub name: String,
    pub time: f32,
    pub qpos: Vec<f32>,
    pub qvel: Vec<f32>,
    /// Actuator controls, in the model's actuator order.
    pub ctrl: Vec<f32>,
    /// Activations of the actuators with dynamics, in the model's order.
    pub act: Vec<f32>,
    /// Mocap bodies' positions (3 each) and quaternions (4 each), in order.
    pub mpos: Vec<f32>,
    pub mquat: Vec<f32>,
}

/// An MJCF equality constraint.
#[derive(Debug, Clone, PartialEq)]
pub struct RobotEquality {
    pub name: String,
    pub kind: EqualityKind,
    /// Whether it holds from the start (MJCF `active`).
    pub active: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum EqualityKind {
    /// A point of `body1` (`anchor`, in its frame) held where it is on
    /// `body2` (the world when `None`): a ball joint between them.
    Connect {
        body1: String,
        body2: Option<String>,
        anchor: Vector3,
    },
    /// Two sites held together.
    ConnectSites { site1: String, site2: String },
    /// `body1` held in its pose relative to `body2` (the world when `None`).
    Weld {
        body1: String,
        body2: Option<String>,
        anchor: Vector3,
    },
    /// Two sites' frames held together.
    WeldSites { site1: String, site2: String },
    /// `q₁ − q₁⁰ = Σ polyᵢ · (q₂ − q₂⁰)ⁱ` (`q₂` absent: `q₁ − q₁⁰ = poly₀`),
    /// coordinates from the model's reference.
    Joint {
        joint1: String,
        joint2: Option<String>,
        poly: [f32; 5],
    },
    /// The same of two tendons' lengths.
    Tendon {
        tendon1: String,
        tendon2: Option<String>,
        poly: [f32; 5],
    },
}

/// An MJCF tendon: a length made of joint coordinates or of a path.
#[derive(Debug, Clone, PartialEq)]
pub struct RobotTendon {
    pub name: String,
    pub path: TendonPath,
    /// The length is held in this range, when limited.
    pub range: Option<(f32, f32)>,
    /// A spring along the length, toward `spring_length` (or the length in
    /// the model's pose, when `None`).
    pub stiffness: f32,
    pub damping: f32,
    pub spring_length: Option<f32>,
    /// Dry friction along the length (MJCF `frictionloss`).
    pub friction: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TendonPath {
    /// `<spatial>`: a cable through sites, around geoms, split by pulleys.
    Spatial(Vec<TendonStep>),
    /// `<fixed>`: the sum of joint coordinates times their coefficients.
    Fixed(Vec<(String, f32)>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum TendonStep {
    /// A point the path passes through.
    Site(String),
    /// A sphere or cylinder the path wraps around, passing on `side_site`'s
    /// side when given.
    Geom {
        geom: String,
        side_site: Option<String>,
    },
    /// The path splits into a strand counted `1 / divisor`.
    Pulley { divisor: f32 },
}

/// A named frame on a body (MJCF `<site>`), and the volume a touch sensor
/// there counts contacts in.
#[derive(Debug, Clone, PartialEq)]
pub struct RobotSite {
    pub name: String,
    /// Index into [`RobotModel::bodies`].
    pub body: usize,
    /// In the body's frame.
    pub pose: Pose,
    pub zone: SiteZone,
}

/// A site's volume, in its own frame (capsules and cylinders along Z).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SiteZone {
    Sphere { radius: f32 },
    Capsule { radius: f32, half_length: f32 },
    Cylinder { radius: f32, half_length: f32 },
    Box { half_extents: Vector3 },
    Ellipsoid { radii: Vector3 },
}

impl SiteZone {
    /// Whether `p`, in the site's frame, is inside.
    pub fn contains(&self, p: Vector3) -> bool {
        match *self {
            Self::Sphere { radius } => p.length() <= radius,
            Self::Capsule {
                radius,
                half_length,
            } => {
                let z = p.z.clamp(-half_length, half_length);
                (p - Vector3::new(0.0, 0.0, z)).length() <= radius
            }
            Self::Cylinder {
                radius,
                half_length,
            } => p.z.abs() <= half_length && (p.x * p.x + p.y * p.y).sqrt() <= radius,
            Self::Box { half_extents: h } => {
                p.x.abs() <= h.x && p.y.abs() <= h.y && p.z.abs() <= h.z
            }
            Self::Ellipsoid { radii: r } => {
                let q = |v: f32, r: f32| {
                    if r > 0.0 {
                        (v / r) * (v / r)
                    } else {
                        f32::INFINITY
                    }
                };
                q(p.x, r.x) + q(p.y, r.y) + q(p.z, r.z) <= 1.0
            }
        }
    }
}

/// What a frame sensor reads the frame of. MuJoCo's `body` is the body's
/// inertial frame (centre of mass); `xbody` its own.
#[derive(Debug, Clone, PartialEq)]
pub enum SensorObject {
    Body(String),
    XBody(String),
    Geom(String),
    Site(String),
    Camera(String),
}

/// An MJCF sensor, by what it measures. Vectors and quaternions in the
/// model's frame unless said otherwise; quaternions `[w, x, y, z]`.
#[derive(Debug, Clone, PartialEq)]
pub enum SensorKind {
    /// A hinge's or slide's coordinate (1).
    JointPos(String),
    /// Its velocity (1).
    JointVel(String),
    /// A ball joint's rotation from the model's pose, in the child's frame (4).
    BallQuat(String),
    /// A ball joint's angular velocity, in the child's frame (3).
    BallAngVel(String),
    /// An actuator's length: gear times its joint's coordinate (1).
    ActuatorPos(String),
    /// Its velocity (1).
    ActuatorVel(String),
    /// The force it asks for, in its own units — before the gear (1).
    ActuatorFrc(String),
    FramePos(SensorObject),
    FrameQuat(SensorObject),
    FrameXAxis(SensorObject),
    FrameYAxis(SensorObject),
    FrameZAxis(SensorObject),
    FrameLinVel(SensorObject),
    FrameAngVel(SensorObject),
    /// The centre of mass of a body and everything under it (3).
    SubtreeCom(String),
    /// A site's angular velocity, in the site's frame (3).
    Gyro(String),
    /// A site's linear velocity, in the site's frame (3).
    Velocimeter(String),
    /// A site's linear acceleration less gravity, in the site's frame — at
    /// rest it reads 9.81 up (3).
    Accelerometer(String),
    /// The normal force of the contacts in a site's volume, on its body (1).
    Touch(String),
    /// The force the parent exerts on the subtree rooted at the site's body,
    /// in the site's frame — MuJoCo's `cfrc_int`: at rest, a hanging part
    /// reads its subtree's weight pulling toward the parent (3).
    Force(String),
    /// The torque of that interaction about the site, in the site's frame (3).
    Torque(String),
    /// The distance along the site's +Z to the nearest surface not on the
    /// site's own body, or −1 when there is none (1).
    Rangefinder(String),
    /// The global magnetic field ([`RobotModel::magnetic`]), in the site's
    /// frame (3).
    Magnetometer(String),
    /// Where a site appears in a camera's image, in pixels from its
    /// top-left corner (MuJoCo's `camprojection`).
    CamProjection {
        site: String,
        camera: String,
    },
    /// A tendon's length (1).
    TendonPos(String),
    /// How fast it changes (1).
    TendonVel(String),
    /// Numbers the program writes (`SpawnedRobot::set_user_sensor`), as
    /// MuJoCo's user sensors are filled by its callback (`dim`).
    User {
        dim: usize,
    },
    /// A frame's linear acceleration less gravity — at rest it reads 9.81 up
    /// — in the model's frame (3).
    FrameLinAcc(SensorObject),
    /// A frame's angular acceleration, in the model's frame (3).
    FrameAngAcc(SensorObject),
    /// The velocity of a subtree's centre of mass (3).
    SubtreeLinVel(String),
    /// A subtree's angular momentum about its centre of mass (3).
    SubtreeAngMom(String),
    /// The actuator force on a joint: each actuator's force through its gear
    /// (and a fixed tendon's coefficient) (1).
    JointActuatorFrc(String),
    /// The actuator force along a tendon (1).
    TendonActuatorFrc(String),
    /// A joint's limit: the distance into it while it is violated, else 0 (1).
    JointLimitPos(String),
    /// Its velocity into the limit, while violated (1).
    JointLimitVel(String),
    /// The force the limit holds it with (1).
    JointLimitFrc(String),
    TendonLimitPos(String),
    TendonLimitVel(String),
    TendonLimitFrc(String),
    /// 1 when the object's frame origin is inside the site's volume, else 0.
    InsideSite {
        object: SensorObject,
        site: String,
    },
    /// The signed distance between two geoms (or the nearest pair of two
    /// bodies' geoms), at most `cutoff` (1).
    GeomDist {
        from: GeomSet,
        to: GeomSet,
    },
    /// The unit direction from the first to the second (3).
    GeomNormal {
        from: GeomSet,
        to: GeomSet,
    },
    /// The nearest points, on the first then the second (6).
    GeomFromTo {
        from: GeomSet,
        to: GeomSet,
    },
    /// Potential energy: gravity's and the springs' (1).
    EnergyPotential,
    /// Kinetic energy (1).
    EnergyKinetic,
    /// MuJoCo's `contact` sensor: matching contacts, reduced to `num` slots
    /// of the fields asked for.
    Contact(ContactSpec),
    /// Simulated time (1).
    Clock,
}

impl SensorKind {
    /// How many numbers it reads.
    pub fn dim(&self) -> usize {
        match self {
            Self::BallQuat(_) | Self::FrameQuat(_) => 4,
            Self::BallAngVel(_)
            | Self::FramePos(_)
            | Self::FrameXAxis(_)
            | Self::FrameYAxis(_)
            | Self::FrameZAxis(_)
            | Self::FrameLinVel(_)
            | Self::FrameAngVel(_)
            | Self::SubtreeCom(_)
            | Self::Gyro(_)
            | Self::Velocimeter(_)
            | Self::Accelerometer(_)
            | Self::Force(_)
            | Self::Torque(_)
            | Self::Magnetometer(_)
            | Self::FrameLinAcc(_)
            | Self::FrameAngAcc(_)
            | Self::SubtreeLinVel(_)
            | Self::SubtreeAngMom(_)
            | Self::GeomNormal { .. } => 3,
            Self::CamProjection { .. } => 2,
            Self::GeomFromTo { .. } => 6,
            Self::User { dim } => *dim,
            Self::Contact(c) => c.num * c.slot_size(),
            _ => 1,
        }
    }
}

/// One side of a geom-distance sensor: a geom, or every geom of a body.
#[derive(Debug, Clone, PartialEq)]
pub enum GeomSet {
    Geom(String),
    Body(String),
}

/// How a contact sensor picks contacts and what it reports of each.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ContactSpec {
    pub geom1: Option<String>,
    pub geom2: Option<String>,
    pub body1: Option<String>,
    pub body2: Option<String>,
    pub subtree1: Option<String>,
    pub subtree2: Option<String>,
    /// Contacts whose position is inside this site's volume.
    pub site: Option<String>,
    /// How many contacts (slots) it reports.
    pub num: usize,
    /// Which of `found, force, torque, dist, pos, normal, tangent` each slot
    /// holds (1, 3, 3, 1, 3, 3, 3 numbers), in that order.
    pub data: [bool; 7],
    pub reduce: ContactReduce,
}

impl ContactSpec {
    /// Numbers per slot.
    pub fn slot_size(&self) -> usize {
        const SIZES: [usize; 7] = [1, 3, 3, 1, 3, 3, 3];
        self.data
            .iter()
            .zip(SIZES)
            .filter(|(on, _)| **on)
            .map(|(_, n)| n)
            .sum()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ContactReduce {
    /// The first `num` matched.
    #[default]
    None,
    /// The `num` deepest, shallowest distance first.
    MinDist,
    /// The `num` strongest.
    MaxForce,
    /// One synthetic contact with all their force, at the force-weighted
    /// centroid, in the world's frame.
    NetForce,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RobotSensor {
    pub name: String,
    pub kind: SensorKind,
    /// A frame sensor's reference frame (MJCF `reftype`, `refname`): its
    /// reading is relative to it and in its axes. `None`: the model's frame.
    pub reference: Option<SensorObject>,
    /// Readings are clamped to `±cutoff` when it is positive (not
    /// quaternions) — from above only for touch and rangefinder, whose
    /// readings MuJoCo treats as positive, so a rangefinder's −1 survives —
    /// as MuJoCo clamps them.
    pub cutoff: f32,
    /// It reports its reading this long ago.
    pub delay: Delay,
}

/// Mass and inertia, about the centre of mass.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Inertial {
    pub mass: f32,
    /// Centre of mass, in the body's frame.
    pub center: Vector3,
    /// The inertia tensor about `center`, in the body's frame:
    /// `[ixx, iyy, izz, ixy, ixz, iyz]`.
    pub inertia: [f32; 6],
}

impl Inertial {
    /// A tensor `[ixx, iyy, izz, ixy, ixz, iyz]` given in a frame rotated by
    /// `r`, expressed in the unrotated frame: `R · I · Rᵀ`.
    pub fn rotate_tensor(t: [f32; 6], r: Quaternion) -> [f32; 6] {
        let m = [[t[0], t[3], t[4]], [t[3], t[1], t[5]], [t[4], t[5], t[2]]];
        // Column k of R is R applied to the k-th unit vector.
        let cols = [
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
        ]
        .map(|v| v.apply_quaternion(r));
        let out = |i: usize, j: usize| -> f32 {
            m.iter()
                .zip(&cols)
                .map(|(row, ck)| {
                    row.iter()
                        .zip(&cols)
                        .map(|(&v, cl)| comp(*ck, i) * v * comp(*cl, j))
                        .sum::<f32>()
                })
                .sum()
        };
        [
            out(0, 0),
            out(1, 1),
            out(2, 2),
            out(0, 1),
            out(0, 2),
            out(1, 2),
        ]
    }

    /// The tensor of principal moments `diag` in a frame rotated by `frame`,
    /// expressed in the body's frame.
    pub fn rotated_diagonal(diag: Vector3, frame: Quaternion) -> [f32; 6] {
        let axes = [
            Vector3::new(1.0, 0.0, 0.0).apply_quaternion(frame),
            Vector3::new(0.0, 1.0, 0.0).apply_quaternion(frame),
            Vector3::new(0.0, 0.0, 1.0).apply_quaternion(frame),
        ];
        let d = [diag.x, diag.y, diag.z];
        let c = |a: usize, b: usize| -> f32 {
            (0..3)
                .map(|k| d[k] * comp(axes[k], a) * comp(axes[k], b))
                .sum()
        };
        [c(0, 0), c(1, 1), c(2, 2), c(0, 1), c(0, 2), c(1, 2)]
    }
}

fn comp(v: Vector3, i: usize) -> f32 {
    [v.x, v.y, v.z][i]
}

/// What a geom is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GeomUse {
    pub collision: bool,
    pub visual: bool,
}

#[derive(Debug, Clone)]
pub struct RobotGeom {
    /// The [`RobotMaterial`] it is drawn with, by name: its texture, its
    /// shine. Its colour is already in `rgba`.
    pub material: Option<String>,
    pub name: String,
    pub shape: GeomShape,
    /// In the body's frame.
    pub pose: Pose,
    pub usage: GeomUse,
    /// Linear-light RGBA.
    pub rgba: Option<[f32; 4]>,
    /// How it touches other geoms: filters, friction, softness.
    pub contact: GeomContact,
    /// MuJoCo's ellipsoid fluid model for this geom (`fluidshape="ellipsoid"`):
    /// its blunt drag, slender drag, angular drag, Kutta lift and Magnus
    /// lift coefficients.
    pub fluid: Option<[f32; 5]>,
    /// Sliding friction coefficient.
    pub friction: Option<f32>,
    /// Mass per unit volume, when the body's mass comes from its geoms.
    pub density: Option<f32>,
    /// This geom's mass, when given instead of a density.
    pub mass: Option<f32>,
}

/// A geom's shape, in its own frame. Capsules and cylinders lie along Z, as
/// both formats have them.
#[derive(Debug, Clone)]
pub enum GeomShape {
    Sphere {
        radius: f32,
    },
    /// Two hemispheres joined by a cylinder of length `2 * half_length`.
    Capsule {
        radius: f32,
        half_length: f32,
    },
    Cylinder {
        radius: f32,
        half_length: f32,
    },
    Box {
        half_extents: Vector3,
    },
    Ellipsoid {
        radii: Vector3,
    },
    /// The plane `z = 0` facing +Z; `half_size` is what to draw, zero for
    /// unbounded.
    Plane {
        half_size: (f32, f32),
    },
    /// Triangles, already scaled.
    Mesh {
        geometry: Arc<BufferGeometry>,
    },
    /// Terrain over the geom's XY plane, heights along +Z (MJCF `hfield`).
    HeightField {
        field: Arc<RobotHeightField>,
    },
}

/// An MJCF `<hfield>`: a grid of elevations, as MuJoCo compiles it.
#[derive(Debug, Clone, PartialEq)]
pub struct RobotHeightField {
    pub name: String,
    /// Samples along Y and along X.
    pub nrow: usize,
    pub ncol: usize,
    /// `nrow × ncol` elevations in 0..1, row by row; row 0 at −Y, column 0
    /// at −X (an image's top row is the last, at +Y).
    pub elevation: Vec<f32>,
    /// MuJoCo's `size`: the half-extents in X and Y, the height of
    /// elevation 1, and the depth of the base below 0.
    pub size: [f32; 4],
}

impl RobotHeightField {
    /// The surface's height at sample `(row, col)`.
    pub fn height(&self, row: usize, col: usize) -> f32 {
        self.elevation[row * self.ncol + col] * self.size[2]
    }
}

/// Something a description refers to, by the name the file gives it (a
/// relative path, a `package://` URL): its bytes, or `None` if it cannot be
/// had.
pub trait AssetResolver {
    fn resolve(&self, reference: &str) -> Option<Vec<u8>>;
}

impl<F: Fn(&str) -> Option<Vec<u8>>> AssetResolver for F {
    fn resolve(&self, reference: &str) -> Option<Vec<u8>> {
        self(reference)
    }
}

/// Resolves nothing: a description with no external meshes or includes.
pub struct NoAssets;

impl AssetResolver for NoAssets {
    fn resolve(&self, _: &str) -> Option<Vec<u8>> {
        None
    }
}

/// Files on disk, natively: relative paths against `base`, and
/// `package://name/rest` against each of `packages` as `<dir>/name/rest`
/// (ROS's package path), then against `base`'s ancestors.
#[cfg(not(target_arch = "wasm32"))]
pub struct FileAssets {
    pub base: std::path::PathBuf,
    pub packages: Vec<std::path::PathBuf>,
}

#[cfg(not(target_arch = "wasm32"))]
impl AssetResolver for FileAssets {
    fn resolve(&self, reference: &str) -> Option<Vec<u8>> {
        if let Some(rest) = reference.strip_prefix("package://") {
            let roots = self
                .packages
                .iter()
                .cloned()
                .chain(self.base.ancestors().map(|p| p.to_path_buf()));
            for root in roots {
                if let Ok(bytes) = std::fs::read(root.join(rest)) {
                    return Some(bytes);
                }
            }
            return None;
        }
        let path = reference.strip_prefix("file://").unwrap_or(reference);
        std::fs::read(self.base.join(path)).ok()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum RobotLoadError {
    /// The XML did not parse.
    Xml(String),
    /// The root element is not the format's (`<robot>`, `<mujoco>`).
    NotThisFormat(String),
    /// The file names something it does not define, or a value that cannot
    /// be read.
    Invalid(String),
}

impl std::fmt::Display for RobotLoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Xml(e) => write!(f, "XML: {e}"),
            Self::NotThisFormat(e) => write!(f, "not this format: {e}"),
            Self::Invalid(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for RobotLoadError {}

/// Read a file on disk as URDF or MJCF, by its root element, with meshes and
/// includes resolved next to it (and `package://` against `packages`).
#[cfg(not(target_arch = "wasm32"))]
pub fn load_robot(
    path: impl AsRef<std::path::Path>,
    packages: &[std::path::PathBuf],
) -> Result<RobotModel, RobotLoadError> {
    let path = path.as_ref();
    let text = std::fs::read_to_string(path)
        .map_err(|e| RobotLoadError::Invalid(format!("{}: {e}", path.display())))?;
    let assets = FileAssets {
        base: path
            .parent()
            .unwrap_or(std::path::Path::new("."))
            .to_path_buf(),
        packages: packages.to_vec(),
    };
    parse_robot(&text, &assets)
}

/// URDF or MJCF, told apart by the root element.
pub fn parse_robot(text: &str, assets: &dyn AssetResolver) -> Result<RobotModel, RobotLoadError> {
    let root = super::xml::parse(text).map_err(|e| RobotLoadError::Xml(format!("{e:?}")))?;
    match root.name.as_str() {
        "robot" => urdf::from_element(&root, assets),
        "mujoco" => mjcf::from_element(&root, assets),
        other => Err(RobotLoadError::NotThisFormat(format!(
            "root element <{other}> is neither <robot> (URDF) nor <mujoco> (MJCF)"
        ))),
    }
}

// ---- shared parsing helpers ----

pub(super) fn floats(s: &str) -> Result<Vec<f32>, RobotLoadError> {
    s.split(|c: char| c.is_whitespace() || c == ',')
        .filter(|t| !t.is_empty())
        .map(|t| {
            t.parse::<f32>()
                .map_err(|_| RobotLoadError::Invalid(format!("not a number: {t:?} in {s:?}")))
        })
        .collect()
}

pub(super) fn vec3(s: &str) -> Result<Vector3, RobotLoadError> {
    let v = floats(s)?;
    if v.len() < 3 {
        return Err(RobotLoadError::Invalid(format!(
            "expected 3 numbers, got {s:?}"
        )));
    }
    Ok(Vector3::new(v[0], v[1], v[2]))
}

/// Read a mesh file by its extension: STL (binary or ASCII), OBJ, COLLADA.
pub(super) fn mesh_from_bytes(name: &str, bytes: &[u8]) -> Result<BufferGeometry, RobotLoadError> {
    let lower = name.to_ascii_lowercase();
    let text = || {
        std::str::from_utf8(bytes).map_err(|_| RobotLoadError::Invalid(format!("{name}: not text")))
    };
    if lower.ends_with(".stl") {
        Ok(super::StlLoader::parse(bytes))
    } else if lower.ends_with(".obj") {
        Ok(super::ObjLoader::parse(text()?))
    } else if lower.ends_with(".dae") {
        super::ColladaLoader::parse(text()?)
            .map_err(|e| RobotLoadError::Invalid(format!("{name}: {e:?}")))
    } else {
        Err(RobotLoadError::Invalid(format!(
            "{name}: unsupported mesh format (STL, OBJ and DAE are read)"
        )))
    }
}

/// `geometry` with its positions (and normals, by the inverse) scaled.
pub(super) fn scaled(mut geometry: BufferGeometry, scale: Vector3) -> BufferGeometry {
    if scale == Vector3::ONE {
        return geometry;
    }
    if let Some(p) = geometry.get_attribute("position") {
        let mut a = p.clone();
        for v in a.array.as_chunks_mut::<3>().0 {
            v[0] *= scale.x;
            v[1] *= scale.y;
            v[2] *= scale.z;
        }
        geometry.set_attribute("position", a);
    }
    crate::utils::compute_vertex_normals(&mut geometry);
    geometry.compute_bounding_sphere();
    geometry
}

/// sRGB-encoded components (as both formats write them) to linear light.
pub(super) fn linear_rgba(v: &[f32]) -> [f32; 4] {
    let d = crate::math::srgb::srgb_to_linear_f32;
    [
        d(v[0]),
        d(v.get(1).copied().unwrap_or(0.0)),
        d(v.get(2).copied().unwrap_or(0.0)),
        v.get(3).copied().unwrap_or(1.0),
    ]
}

#[cfg(test)]
mod tests;

/// How a camera or light follows the model (MJCF `mode`).
#[derive(Debug, Clone, PartialEq, Default)]
pub enum CamLightMode {
    /// Fixed to its body.
    #[default]
    Fixed,
    /// Its offset from its body fixed in the world, its orientation too.
    Track,
    /// As `Track`, from the centre of mass of its body's subtree.
    TrackCom,
    /// At its place on its body, turned to look at the named body.
    TargetBody(String),
    /// As `TargetBody`, at that body's subtree's centre of mass.
    TargetBodyCom(String),
}

/// An MJCF `<camera>`: it looks along its −Z with +Y up, as a three.js
/// camera does.
#[derive(Debug, Clone, PartialEq)]
pub struct RobotCamera {
    pub name: String,
    /// Index into [`RobotModel::bodies`].
    pub body: usize,
    /// In the body's frame.
    pub pose: Pose,
    pub mode: CamLightMode,
    /// The vertical field of view in degrees (MuJoCo's default 45); for an
    /// orthographic camera, the height it sees, in metres.
    pub fovy: f32,
    pub orthographic: bool,
    /// Image size in pixels, `(1, 1)` unless given.
    pub resolution: [u32; 2],
    /// Physical intrinsics, when given: focal length and principal point,
    /// with the sensor size they are measured against (MJCF `focal`,
    /// `principal`, `sensorsize`; `focalpixel` and `principalpixel`
    /// converted). They decide the field of view when present.
    pub intrinsics: Option<CameraIntrinsics>,
}

/// A camera's lens and sensor, in length units (MuJoCo's `cam_intrinsic`
/// and `cam_sensorsize`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraIntrinsics {
    pub focal: [f32; 2],
    pub principal: [f32; 2],
    pub sensor_size: [f32; 2],
}

impl RobotCamera {
    /// The vertical field of view in degrees, from the intrinsics when
    /// given (as MuJoCo computes it).
    pub fn fovy_degrees(&self) -> f32 {
        match self.intrinsics {
            Some(i) if i.focal[1] > 0.0 => {
                (2.0 * (0.5 * i.sensor_size[1] / i.focal[1]).atan()).to_degrees()
            }
            _ => self.fovy,
        }
    }

    /// Focal lengths in pixels, MuJoCo's `fx`, `fy`.
    pub fn focal_pixels(&self) -> (f32, f32) {
        match self.intrinsics {
            Some(i) if i.sensor_size[0] > 0.0 && i.sensor_size[1] > 0.0 => (
                i.focal[0] / i.sensor_size[0] * self.resolution[0] as f32,
                i.focal[1] / i.sensor_size[1] * self.resolution[1] as f32,
            ),
            _ => {
                let f = 0.5 / (self.fovy.to_radians() / 2.0).tan() * self.resolution[1] as f32;
                (f, f)
            }
        }
    }
}

/// The shape of a light's beam.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LightKind {
    #[default]
    Spot,
    Directional,
    Point,
}

/// An MJCF `<light>`.
#[derive(Debug, Clone, PartialEq)]
pub struct RobotLight {
    pub name: String,
    /// Index into [`RobotModel::bodies`].
    pub body: usize,
    /// Position and direction in the body's frame.
    pub position: Vector3,
    pub direction: Vector3,
    pub mode: CamLightMode,
    pub kind: LightKind,
    pub cast_shadow: bool,
    pub active: bool,
    /// Constant, linear and quadratic falloff with distance.
    pub attenuation: [f32; 3],
    /// A spot's half-angle, in degrees.
    pub cutoff: f32,
    /// A spot's falloff from its axis.
    pub exponent: f32,
    /// Colours, as the file gives them (sRGB-ish, 0..1).
    pub ambient: [f32; 3],
    pub diffuse: [f32; 3],
    pub specular: [f32; 3],
    /// Physical intensity in candela, when given (MuJoCo's `intensity`;
    /// 0 — the default — for MuJoCo's unitless lighting).
    pub intensity: f32,
    /// How far it reaches, in metres.
    pub range: f32,
}

/// MJCF `<visual><headlight>`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Headlight {
    pub ambient: [f32; 3],
    pub diffuse: [f32; 3],
    pub specular: [f32; 3],
    pub active: bool,
}

impl Default for Headlight {
    fn default() -> Self {
        Self {
            ambient: [0.1; 3],
            diffuse: [0.4; 3],
            specular: [0.5; 3],
            active: true,
        }
    }
}

/// A material: colour, texture and how it shines (MJCF `<material>`).
#[derive(Debug, Clone, PartialEq)]
pub struct RobotMaterial {
    pub name: String,
    /// Linear-light RGBA (MuJoCo's default white).
    pub rgba: [f32; 4],
    /// The [`RobotTexture`] it is printed with, by name.
    pub texture: Option<String>,
    /// How many times the texture repeats across the surface — or, with
    /// `texuniform`, per metre.
    pub texrepeat: [f32; 2],
    pub texuniform: bool,
    /// Glow, as a fraction of its own colour.
    pub emission: f32,
    pub specular: f32,
    pub shininess: f32,
    pub reflectance: f32,
    /// PBR values, when the file gives them (MuJoCo's −1 is `None`).
    pub metallic: Option<f32>,
    pub roughness: Option<f32>,
}

impl Default for RobotMaterial {
    fn default() -> Self {
        Self {
            name: String::new(),
            rgba: [1.0; 4],
            texture: None,
            texrepeat: [1.0, 1.0],
            texuniform: false,
            emission: 0.0,
            specular: 0.5,
            shininess: 0.5,
            reflectance: 0.0,
            metallic: None,
            roughness: None,
        }
    }
}

/// What a texture is wrapped onto.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextureKind {
    /// An image laid on a surface by its texture coordinates.
    TwoD,
    /// Six faces around an object.
    Cube,
    /// Six faces around the world, drawn behind everything.
    Skybox,
}

/// A texture's pixels, 8-bit RGBA from the top-left row, sRGB-encoded.
#[derive(Debug, Clone, PartialEq)]
pub struct RobotTexture {
    pub name: String,
    pub kind: TextureKind,
    /// One face's size.
    pub width: u32,
    pub height: u32,
    /// One face for a 2D texture; six — right, left, up, down, front, back
    /// (MuJoCo's order: +X, −X, +Y, −Y, +Z, −Z) — for a cube or skybox.
    pub faces: Vec<Vec<u8>>,
}

/// MJCF `<option>`: what the file asks of the simulation.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelOptions {
    /// The step, in seconds (MuJoCo's default 2 ms).
    pub timestep: f32,
    pub integrator: Integrator,
    /// Friction cones: pyramidal (MuJoCo's default) or elliptic.
    pub elliptic_cones: bool,
    /// The ratio of frictional to normal impedance (`impratio`).
    pub impratio: f32,
    /// The medium: density and viscosity (both 0 — vacuum — by default),
    /// and the wind through it, in the file's frame.
    pub density: f32,
    pub viscosity: f32,
    pub wind: Vector3,
    /// `<flag>`s, by name, and whether each is on — those the file sets.
    pub flags: Vec<(String, bool)>,
}

impl Default for ModelOptions {
    fn default() -> Self {
        Self {
            timestep: 0.002,
            integrator: Integrator::Euler,
            elliptic_cones: false,
            impratio: 1.0,
            density: 0.0,
            viscosity: 0.0,
            wind: Vector3::ZERO,
            flags: Vec::new(),
        }
    }
}

impl ModelOptions {
    /// Whether a `<flag>` is on: as the file sets it, else MuJoCo's default
    /// (every `disable` flag on, every `enable` flag off).
    pub fn flag(&self, name: &str) -> bool {
        match self.flags.iter().find(|(n, _)| n == name) {
            Some((_, on)) => *on,
            None => !matches!(
                name,
                "override" | "energy" | "fwdinv" | "invdiscrete" | "multiccd" | "island" | "sleep"
            ),
        }
    }
}

/// MuJoCo's integrators.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Integrator {
    /// Semi-implicit Euler.
    #[default]
    Euler,
    RK4,
    /// Implicit in velocity: damping and actuator velocity terms.
    Implicit,
    ImplicitFast,
}

/// How a geom touches others (MuJoCo's contact parameters).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GeomContact {
    /// Collision filter: two geoms collide when either's `contype` shares a
    /// bit with the other's `conaffinity`.
    pub contype: u32,
    pub conaffinity: u32,
    /// Contact dimensionality: 1 frictionless, 3 sliding friction, 4 and
    /// torsional, 6 and rolling.
    pub condim: u32,
    /// Sliding, torsional and rolling friction.
    pub friction: [f32; 3],
    /// Contacts start at this distance; `gap` of it is left untouched.
    pub margin: f32,
    pub gap: f32,
    /// Which of two geoms' parameters a contact takes: the higher's, or —
    /// equal — mixed by `solmix`.
    pub priority: i32,
    pub solmix: f32,
    /// Softness: time constant and damping ratio; impedance curve.
    pub solref: [f32; 2],
    pub solimp: [f32; 5],
}

impl Default for GeomContact {
    fn default() -> Self {
        Self {
            contype: 1,
            conaffinity: 1,
            condim: 3,
            friction: [1.0, 0.005, 0.0001],
            margin: 0.0,
            gap: 0.0,
            priority: 0,
            solmix: 1.0,
            solref: [0.02, 1.0],
            solimp: [0.9, 0.95, 0.001, 0.5, 2.0],
        }
    }
}

/// An MJCF `<contact><pair>`: two geoms that collide whatever their filters
/// and bodies say, with these settings.
#[derive(Debug, Clone, PartialEq)]
pub struct ContactPair {
    pub name: String,
    pub geom1: String,
    pub geom2: String,
    pub condim: u32,
    /// Two sliding, one torsional and two rolling coefficients.
    pub friction: [f32; 5],
    pub margin: f32,
    pub gap: f32,
    pub solref: [f32; 2],
    pub solimp: [f32; 5],
}

/// A signal's delay (MuJoCo's `delay`, `nsample` and `interp`): what an
/// actuator acts on, or a sensor reports, is its value `seconds` ago, read
/// from the last `samples` steps.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Delay {
    pub seconds: f32,
    /// History kept; 0 for none (no delay).
    pub samples: usize,
    pub interp: Interp,
}

/// How a delayed signal is read between samples.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Interp {
    /// The last sample at or before the time.
    #[default]
    Hold,
    Linear,
    Cubic,
}

/// An MJCF `<flexcomp>`: a deformable object of point masses joined by
/// elements — segments (`dim` 1), triangles (2) or tetrahedra (3).
#[derive(Debug, Clone, PartialEq)]
pub struct RobotFlex {
    pub name: String,
    /// The model body it hangs from; its points are in that body's frame.
    pub body: usize,
    pub dim: usize,
    pub points: Vec<Vector3>,
    /// `dim + 1` point indices each.
    pub elements: Vec<Vec<usize>>,
    /// Points welded to the body rather than free.
    pub pinned: Vec<usize>,
    /// The whole object's mass, shared among its points.
    pub mass: f32,
    /// Each point's collision radius.
    pub radius: f32,
    /// `<edge equality="true">`: every edge held at its length.
    pub edge_equality: bool,
    /// `<edge stiffness damping>`: every edge a spring.
    pub edge_stiffness: f32,
    pub edge_damping: f32,
    /// `<elasticity>`: Young's modulus, Poisson's ratio, a shell's
    /// thickness, damping, and `elastic2d` (0 none, 1 bending, 2 stretch, 3
    /// both).
    pub young: f32,
    pub poisson: f32,
    pub thickness: f32,
    pub damping: f32,
    pub elastic2d: u8,
    pub rgba: Option<[f32; 4]>,
    pub material: Option<String>,
    pub contact: GeomContact,
}
