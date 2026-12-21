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

mod attach;
mod conflict;
mod document;
pub mod sdf_plugin;
pub use sdf_plugin::{SdfPlugin, SdfShape};
mod gauge;
mod inertia;
mod mjcf;
mod procedural;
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
    /// The same pose in double precision — position, then the quaternion
    /// `[w, x, y, z]` — when it was read straight from the file, for
    /// engines that need the file's numbers rather than their `f32`s.
    pub exact: Option<[f64; 7]>,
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
        exact: Some([0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0]),
    };

    pub fn new(position: Vector3, rotation: Quaternion) -> Self {
        Self {
            position,
            rotation,
            exact: None,
        }
    }

    /// `self` then `local`: the pose `local` is given in, placed by `self`.
    pub fn compose(&self, local: &Pose) -> Pose {
        Pose {
            position: self.transform_point(local.position),
            rotation: self.rotation.multiply(local.rotation).normalize(),
            exact: None,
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
            exact: None,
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
    /// The same by name, for an `<exclude>` that names a body a flexcomp
    /// makes.
    pub excluded_names: Vec<(String, String)>,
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
    /// MJCF `<skin>`s: meshes whose vertices follow bodies.
    pub skins: Vec<RobotSkin>,
    /// What the file says that the model has no place for, one line per kind.
    pub warnings: Vec<String>,
    /// Which of those would change how MuJoCo simulates the model: the
    /// MuJoCo engine refuses it rather than move it differently.
    pub unsupported: Vec<String>,
    /// MJCF `<compiler settotalmass>`, when positive.
    pub settotalmass: f64,
    /// `<compiler fusestatic>`: bodies with no joints fused with their
    /// parents, but those `fuse_referenced` names (what refers to a body
    /// by name).
    pub fusestatic: bool,
    pub fuse_referenced: Vec<String>,
    /// MJCF `<compiler discardvisual>`: geoms that touch nothing count for
    /// their body's mass and are then left out of the simulation.
    pub discardvisual: bool,
    /// The geoms MJCF `<tuple>`s name, which it keeps.
    pub tuple_geoms: Vec<String>,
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

    /// A warning of something the MuJoCo engine then refuses.
    fn refuse(&mut self, line: String) {
        if !self.unsupported.contains(&line) {
            self.unsupported.push(line.clone());
        }
        self.warn_once(line);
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
    /// The orientation of the inertia's principal axes, when the file fixes
    /// it (an `<inertial>` with `diaginertia`, or a body whose mass is one
    /// geom's: that geom's); `None` for MuJoCo's eigen-decomposition.
    pub inertial_frame: Option<Quaternion>,
    /// Whether `inertial` was worked out from the geoms (MJCF, no
    /// `<inertial>` or `inertiafromgeom="true"`).
    pub inertia_from_geoms: bool,
    /// MJCF `sleep`: the tree's sleep policy, on its root body — `auto`
    /// (empty), `never`, `allowed` or `init`.
    pub sleep: String,
    /// Its numbers beyond single precision, and its `<inertial>`.
    pub exact: Exact,
    pub inertial_exact: Option<Box<InertialExact>>,
    pub compile: BodyCompile,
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

/// An element's numbers that single precision cannot hold, in double: each
/// by the `f32` the model has in its place. A field the program changes no
/// longer matches, so what it was changed to counts.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Exact(Vec<(f32, f64)>);

impl Exact {
    /// From attributes' texts.
    pub(super) fn of<'a>(texts: impl IntoIterator<Item = &'a String>) -> Self {
        let mut out = Self::default();
        for t in texts {
            for x in t.split(|c: char| c.is_whitespace() || c == ',') {
                if let Ok(x) = x.parse::<f64>()
                    && x.is_finite()
                    && (x as f32).is_finite()
                {
                    out.put(x as f32, x);
                }
            }
        }
        // A number its `f32` gives back needs no entry, unless the `f32` is
        // another's too: [`clash`](Self::clash) is to see both.
        let all = out.0.clone();
        out.0.retain(|(k, v)| {
            k.to_string().parse() != Ok(*v)
                || all
                    .iter()
                    .any(|(j, w)| j.abs() == k.abs() && w.abs() != v.abs())
        });
        out
    }

    /// Of numbers whose `f32`s stand for them.
    pub fn numbers(v: &[f64]) -> Self {
        let mut out = Self::default();
        for &x in v
            .iter()
            .filter(|x| (**x as f32).to_string().parse() != Ok(**x))
        {
            out.put(x as f32, x);
        }
        out
    }

    /// The number `x` stands for is `v`.
    pub fn put(&mut self, x: f32, v: f64) {
        if x != 0.0 && self.get(x) != Some(v) {
            self.0.push((x, v));
        }
    }

    /// The number `x` stands for, when it is not just its decimal.
    pub fn get(&self, x: f32) -> Option<f64> {
        self.0.iter().find_map(|&(k, v)| match () {
            _ if k == x => Some(v),
            _ if k == -x => Some(-v),
            _ => None,
        })
    }

    pub(super) fn extend(&mut self, other: Exact) {
        for (k, v) in other.0 {
            self.put(k, v);
        }
    }

    /// Two different numbers of the element that are the same `f32`, which
    /// one can then not stand for.
    pub fn clash(&self) -> Option<(f64, f64)> {
        self.0.iter().enumerate().find_map(|(i, a)| {
            let b = self.0[..i].iter().find(|b| b.0.abs() == a.0.abs())?;
            (b.1.abs() != a.1.abs()).then_some((b.1, a.1))
        })
    }
}

/// An `<inertial>` in double precision.
#[derive(Debug, Clone, PartialEq)]
pub struct InertialExact {
    /// What it was read into: the body's inertial, unless it was changed.
    pub of: Inertial,
    pub mass: f64,
    /// Its frame in the body: position, then quaternion (w first).
    pub pose: [f64; 7],
    /// In that frame: the diagonal, or `[xx, yy, zz, xy, xz, yz]` when
    /// `full`.
    pub inertia: [f64; 6],
    pub full: bool,
}

/// What MJCF's `<compiler>` asks of a body's mass and frame.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct BodyCompile {
    /// The least mass and principal moment (`boundmass`, `boundinertia`).
    pub boundmass: f64,
    pub boundinertia: f64,
    /// Moments no body could have become their mean (`balanceinertia`)
    /// instead of an error.
    pub balanceinertia: bool,
    /// Its one free joint is at its centre of mass, along its principal
    /// axes (`alignfree`, or the joint's `align`).
    pub align: bool,
    /// Its inertial is inferred from its geoms (`InfersInertial`): always
    /// under `inertiafromgeom="true"` (`always`), or with no `<inertial>`
    /// under `"auto"`.
    pub infers: bool,
    pub infers_always: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RobotJoint {
    pub name: String,
    pub kind: RobotJointKind,
    /// In the child body's frame.
    pub position: Vector3,
    /// The position in double precision, when the loader has it.
    pub position_exact: Option<[f64; 3]>,
    /// Unit, in the child body's frame.
    pub axis: Vector3,
    /// The axis in double precision, when the loader works it out (a
    /// flexcomp's radial slider).
    pub axis_exact: Option<[f64; 3]>,
    /// In radians or metres, measured from the joint's reference (`reference`).
    /// A ball joint's is a cone: `.1` is the most it may turn from the
    /// model's pose.
    pub range: Option<(f32, f32)>,
    /// The joint coordinate at the model's pose (MJCF `ref`; 0 for URDF).
    pub reference: f32,
    /// Torque or force per unit of joint speed.
    pub damping: f32,
    /// The damper's higher terms: `b₂|v|`, `b₃v²` added to `damping`
    /// (MJCF `damping`'s second and third numbers).
    pub damping_poly: [f32; 2],
    /// Torque or force per unit of displacement from `spring_reference`.
    pub stiffness: f32,
    /// The spring's higher terms (MJCF `stiffness`'s second and third numbers).
    pub stiffness_poly: [f32; 2],
    /// A spring and damper set by how they move the joint's inertia: a time
    /// constant and a damping ratio (MJCF `springdamper`); they replace
    /// `stiffness` and `damping`.
    pub spring_damper: Option<(f32, f32)>,
    pub spring_reference: f32,
    /// Dry friction (MJCF `frictionloss`, URDF `dynamics friction`).
    pub friction: f32,
    /// Inertia added to the joint's coordinate (MJCF `armature`): a rotor's,
    /// seen through its gearbox.
    pub armature: f32,
    /// The limit engages this far before it is reached (MJCF `margin`).
    pub margin: f32,
    /// How soft the limit is (`solreflimit`, `solimplimit`) and the dry
    /// friction (`solreffriction`, `solimpfriction`).
    pub limit_softness: Softness,
    pub friction_softness: Softness,
    /// The body-level gravity compensation reaching this joint is applied
    /// as an actuator force instead of a passive one (MJCF
    /// `actuatorgravcomp`).
    pub actuator_gravcomp: bool,
    /// The total actuator force on the joint is clamped to this (MJCF
    /// `actuatorfrcrange`, when limited; hinge and slide joints only).
    pub actuator_force_range: Option<(f32, f32)>,
    /// The spring gives this far before its rest moves (MJCF
    /// `springyield`; 0: never).
    pub spring_yield: f64,
    /// Its numbers beyond single precision.
    pub exact: Exact,
}

impl RobotJoint {
    pub fn new(name: impl Into<String>, kind: RobotJointKind) -> Self {
        Self {
            name: name.into(),
            kind,
            position: Vector3::ZERO,
            position_exact: None,
            axis: Vector3::new(0.0, 0.0, 1.0),
            axis_exact: None,
            range: None,
            reference: 0.0,
            damping: 0.0,
            damping_poly: [0.0; 2],
            stiffness: 0.0,
            stiffness_poly: [0.0; 2],
            spring_damper: None,
            spring_reference: 0.0,
            friction: 0.0,
            armature: 0.0,
            margin: 0.0,
            limit_softness: Softness::default(),
            friction_softness: Softness::default(),
            actuator_gravcomp: false,
            actuator_force_range: None,
            spring_yield: 0.0,
            exact: Exact::default(),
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
    /// Left to a program (`dyntype="user"`, MuJoCo's `mjcb_act_dyn`): the
    /// activation holds without one.
    User,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ActuatorGain {
    Fixed(f32),
    /// `g₀ + g₁·length + g₂·velocity`.
    Affine([f32; 3]),
    /// The muscle's active force-length-velocity curve.
    Muscle(MuscleParams),
    /// Left to a program (`mjcb_act_gain`): 1 without one.
    User,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ActuatorBias {
    None,
    /// `b₀ + b₁·length + b₂·velocity`.
    Affine([f32; 3]),
    /// The muscle's passive force.
    Muscle(MuscleParams),
    /// Left to a program (`mjcb_act_bias`): 0 without one.
    User,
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
    /// A joint whose ball or free wrench is in its parent's frame rather
    /// than the joint's own (MJCF `jointinparent`; a hinge or slide is as
    /// `Joint`).
    JointInParent(String),
    /// A slider-crank: a rod of length `rod` from the crank site to a
    /// slider moving along `slider`'s z axis; the length is the slider's
    /// travel (MJCF `cranksite`, `slidersite`, `cranklength`).
    SliderCrank {
        crank: String,
        slider: String,
        rod: f32,
    },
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
    /// MJCF `gear` whole: a ball joint's 3D and a free joint's 6D wrench
    /// gear (the first component is `gear`).
    pub gear_full: [f32; 6],
    /// Its group (MJCF `group`), which `actuatorgroupdisable` can switch off.
    pub group: i32,
    /// What `ctrl` is clamped to, when limited.
    pub ctrl_range: Option<(f32, f32)>,
    /// What the actuator's force is clamped to, when limited.
    pub force_range: Option<(f32, f32)>,
    /// What it acts on is its control this long ago.
    pub delay: Delay,
    /// MuJoCo's `mujoco.pid` actuator plugin, when this is one (its `kind`
    /// is then a general actuator of no force, its dynamics the plugin's
    /// input filter).
    pub pid: Option<PidPlugin>,
    /// An actuator in MuJoCo's own terms (the built-in `<pid>` servo, the
    /// `<dcmotor>`), for a simulator that models them; `kind` is then the
    /// nearest simple actuator.
    pub native: Option<Box<NativeActuator>>,
    /// A `<general>`'s `dynprm`, `gainprm` and `biasprm` in double
    /// precision, as far as the file gives them, when single precision
    /// cannot hold them all.
    pub prm_exact: Option<Box<[Vec<f64>; 3]>>,
    /// Its other numbers beyond single precision.
    pub exact: Exact,
    /// Its force from the activation after this step's update (`actearly`).
    pub actearly: bool,
    /// Damping it adds to its joint or tendon: linear, then the polynomial's
    /// higher terms (`damping`); and armature (`armature`). Both scale with
    /// the gear squared.
    pub damping: [f32; 3],
    pub armature: f32,
    /// A position-like servo's damping as a ratio of critical (`dampratio`),
    /// worked out from the inertia it drives; overrides `kv`.
    pub dampratio: Option<f32>,
    /// `inheritrange`: the setpoint's range is this fraction of the joint's
    /// or tendon's, about its middle (`ctrl_range` holds it worked out in
    /// single precision).
    pub inheritrange: Option<f32>,
}

/// MuJoCo's dynamics, gain and bias types for actuators it models beyond
/// the general shapes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeKind {
    /// `<pid>`: position, velocity and feed-forward inputs; integral and
    /// slew-rate states (`mjGAIN_PID`, `mjDYN_PID`).
    Pid,
    /// `<dcmotor>`: voltage (or a built-in controller's setpoint) in; current,
    /// temperature, friction-bristle and controller states
    /// (`mjGAIN_DCMOTOR`, `mjDYN_DCMOTOR`, `mjBIAS_DCMOTOR`).
    DcMotor,
    /// `<orientation>`: a geodesic servo turning a ball joint, or a site
    /// relative to another, toward a target orientation given as an
    /// exponential map (3 controls) or a quaternion (4); three torques out
    /// (`mjGAIN_SO3`, `mjBIAS_SO3`, `mjTRN_SO3`).
    So3,
}

/// An actuator in MuJoCo's parameters (`dynprm`, `gainprm`, `biasprm`, as
/// the compiler's `mjs_setToPID` and `mjs_setToDCMotor` lay them out).
#[derive(Debug, Clone, PartialEq)]
pub struct NativeActuator {
    pub kind: NativeKind,
    pub dynprm: [f64; 10],
    pub gainprm: [f64; 10],
    pub biasprm: [f64; 10],
    /// Activation states.
    pub actdim: usize,
    /// Which inputs (bits: 1 position, 2 velocity, 4 feed-forward, 8
    /// voltage; 16 a DC motor with none).
    pub ctrlspec: u8,
    /// Each input's range, when limited; empty for an actuator without any.
    pub ctrlranges: Vec<Option<(f64, f64)>>,
    /// The force range its parameters set (a DC motor's `saturation`).
    pub forcerange: Option<(f64, f64)>,
}

/// An MJCF `<skin>`: a surface whose vertices are bound to bodies (bones),
/// each vertex a weighted mix of where its bones carry it from their bind
/// poses. As the file gives it, in single precision.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RobotSkin {
    pub name: String,
    pub material: Option<String>,
    /// Linear-light RGBA.
    pub rgba: [f32; 4],
    /// Pushed out along the vertex normals by this much.
    pub inflate: f32,
    pub group: i32,
    pub vertices: Vec<[f32; 3]>,
    pub texcoord: Vec<[f32; 2]>,
    pub faces: Vec<[u32; 3]>,
    pub bones: Vec<SkinBone>,
}

/// One bone of a [`RobotSkin`]: its body, the body's pose the vertices are
/// given in, and the vertices it moves with their weights.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SkinBone {
    pub body: String,
    pub bindpos: [f32; 3],
    pub bindquat: [f32; 4],
    pub vertid: Vec<u32>,
    pub vertweight: Vec<f32>,
}

/// The `mujoco.pid` actuator plugin's settings: gains, the integral's
/// force limit, the control's rate limit.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PidPlugin {
    pub kp: f64,
    pub ki: f64,
    pub kd: f64,
    pub imax: Option<f64>,
    pub slewmax: Option<f64>,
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
    /// The yielding springs' and flexes' rests (MJCF `plastic`).
    pub plastic: Vec<f64>,
    /// The same in double precision, and what an attached file's keyframe
    /// gives.
    pub exact: Option<Box<KeyframeExact>>,
}

/// How an MJCF geom is placed, in double precision: its own pose or
/// `fromto` within the `<frame>`s it stands in, and those frames in the
/// body's, to be applied after a mesh's own frame as MuJoCo's compiler does.
/// Poses are a position and a quaternion `[w, x, y, z]`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct GeomExact {
    pub pose: Option<[f64; 7]>,
    pub fromto: Option<[f64; 6]>,
    pub frame: Option<[f64; 7]>,
}

/// A keyframe's numbers in double precision. One an attached MJCF file
/// brought (`<attach>`) has them by joint, mocap body and actuator, since
/// only the compiled model has their places; what it does not give is the
/// model's own pose, and rest.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct KeyframeExact {
    pub time: f64,
    pub qpos: Vec<f64>,
    pub qvel: Vec<f64>,
    pub ctrl: Vec<f64>,
    pub act: Vec<f64>,
    pub mpos: Vec<f64>,
    pub mquat: Vec<f64>,
    /// Joint name, its `qpos` and `qvel` (either may be empty or short).
    pub joints: Vec<(String, Vec<f64>, Vec<f64>)>,
    /// Mocap body name, its position and quaternion.
    pub mocap: Vec<(String, Vec<f64>, Vec<f64>)>,
    /// Actuator index, its controls.
    pub actuators: Vec<(usize, Vec<f64>)>,
}

/// An MJCF equality constraint.
#[derive(Debug, Clone, PartialEq)]
pub struct RobotEquality {
    pub name: String,
    pub kind: EqualityKind,
    /// Whether it holds from the start (MJCF `active`).
    pub active: bool,
    pub softness: Softness,
    /// A weld's pose of `body2` in `body1`: position, then quaternion, all
    /// zero for the model's own pose (MJCF `relpose`).
    pub relpose: [f32; 7],
    /// How a weld weighs its turning against its sliding (MJCF
    /// `torquescale`).
    pub torque_scale: f32,
    /// Its numbers beyond single precision.
    pub exact: Exact,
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
    /// A flex's edges held at their lengths (`kind` 1, `<flex>`), its
    /// vertex-based form (2, `<flexvert>`), or one interpolated cell's
    /// strain (3, `<flexstrain>` at `cell`).
    Flex {
        flex: String,
        kind: u8,
        cell: [f64; 3],
    },
}

/// An MJCF tendon: a length made of joint coordinates or of a path.
#[derive(Debug, Clone, PartialEq)]
pub struct RobotTendon {
    pub name: String,
    pub path: TendonPath,
    /// The length is held in this range, when limited.
    pub range: Option<(f32, f32)>,
    /// A spring along the length, slack within `spring_length`'s two ends
    /// and toward them outside (or toward the length in the model's pose,
    /// when `None`).
    pub stiffness: f32,
    pub damping: f32,
    /// The spring's and damper's higher terms, after the linear one
    /// (`stiffness` and `damping`'s second and third numbers).
    pub stiffness_poly: [f32; 2],
    pub damping_poly: [f32; 2],
    pub spring_length: Option<[f32; 2]>,
    /// The spring gives this far before its rest moves (`springyield`).
    pub spring_yield: f64,
    /// The belt friction at each step of a spatial path (MJCF `capstan`),
    /// empty when there is none.
    pub capstan: Vec<f64>,
    /// Whose tension the tendon's force is, with belt friction
    /// (`tensionref`): 0 the mean, 1 the first segment's, 2 the last's.
    pub tension_ref: u8,
    /// Dry friction along the length (MJCF `frictionloss`).
    pub friction: f32,
    /// Inertia along the length (MJCF `armature`).
    pub armature: f32,
    /// The limit engages this far before it is reached.
    pub margin: f32,
    /// The total force its actuators may put on it (`actuatorfrcrange`),
    /// when limited.
    pub actuator_force_range: Option<(f32, f32)>,
    pub limit_softness: Softness,
    pub friction_softness: Softness,
    /// Its numbers beyond single precision, its path's among them.
    pub exact: Exact,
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
    /// A cylinder the path is wound on, anchored to it at the site before
    /// (MJCF `turns`, around it in the model's pose).
    Spool { geom: String, turns: f64 },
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
    /// Its size beyond single precision.
    pub exact: Exact,
    /// A mesh site's mesh (`type="mesh"`), as the file gives it; its volume
    /// is the mesh's convex hull.
    pub mesh: Option<Arc<MeshSource>>,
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
    /// Rays from a site, or one through each pixel of a camera's image, row
    /// by row: the [`RAY_FIELDS`] whose bits are set.
    Rays {
        object: SensorObject,
        fields: u8,
    },
    /// MuJoCo's `touch_grid` plugin: the forces on a site's body by where
    /// they come from, seen from the site along −z.
    TouchGrid {
        site: String,
        size: [usize; 2],
        fov: [f64; 2],
        gamma: f64,
        channels: usize,
    },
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
    /// 1 when the object's frame origin is inside the site's volume, else 0;
    /// `enclosed`, how far the object's shape reaches out of the volume (a
    /// lower bound on the directed Hausdorff distance: positive, not
    /// enclosed).
    InsideSite {
        object: SensorObject,
        site: String,
        enclosed: bool,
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
    /// MuJoCo's `tactile` sensor: a taxel at each vertex of `mesh`, placed
    /// by `geom`'s frame, reading how deep it sits in what the geom's body
    /// touches, and its two tangential slip speeds (3 × vertices).
    Tactile {
        geom: String,
        mesh: String,
        source: Option<Arc<MeshSource>>,
    },
}

/// What a ray sensor reports of each ray, in this order (MJCF
/// `rangefinder`'s `data`).
pub const RAY_FIELDS: [(&str, usize); 6] = [
    ("dist", 1),
    ("dir", 3),
    ("origin", 3),
    ("point", 3),
    ("normal", 3),
    ("depth", 1),
];

impl SensorKind {
    /// The geoms it names.
    pub fn geoms(&self) -> Vec<&str> {
        let mut out = Vec::new();
        match self {
            Self::FramePos(o)
            | Self::FrameQuat(o)
            | Self::FrameXAxis(o)
            | Self::FrameYAxis(o)
            | Self::FrameZAxis(o)
            | Self::FrameLinVel(o)
            | Self::FrameAngVel(o)
            | Self::FrameLinAcc(o)
            | Self::FrameAngAcc(o)
            | Self::InsideSite { object: o, .. } => {
                if let SensorObject::Geom(n) = o {
                    out.push(n.as_str());
                }
            }
            Self::GeomDist { from, to }
            | Self::GeomNormal { from, to }
            | Self::GeomFromTo { from, to } => {
                for g in [from, to] {
                    if let GeomSet::Geom(n) = g {
                        out.push(n);
                    }
                }
            }
            Self::Tactile { geom, .. } => out.push(geom),
            Self::Contact(c) => out.extend(
                [&c.geom1, &c.geom2]
                    .into_iter()
                    .flatten()
                    .map(String::as_str),
            ),
            _ => {}
        }
        out
    }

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
            // A camera's is this times its pixels.
            Self::Rays { fields, .. } => RAY_FIELDS
                .iter()
                .enumerate()
                .filter(|(k, _)| fields & (1 << k) != 0)
                .map(|(_, f)| f.1)
                .sum(),
            Self::TouchGrid { size, channels, .. } => size[0] * size[1] * channels,
            Self::Tactile { source, .. } => 3 * source.as_ref().map_or(0, |m| m.vertices.len()),
            _ => 1,
        }
    }
}

/// One side of a geom-distance sensor: a geom, or every geom of a body.
#[derive(Debug, Clone, PartialEq)]
pub enum GeomSet {
    Geom(String),
    Body(String),
    /// A site's volume (MuJoCo's `site1`/`site2`).
    Site(String),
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
    /// Which of `found, force, torque, dist, pos, normal, tangent, linvel,
    /// angvel` each slot holds (1, 3, 3, 1, 3, 3, 3, 3, 3 numbers), in that
    /// order.
    pub data: [bool; 9],
    pub reduce: ContactReduce,
}

impl ContactSpec {
    /// Numbers per slot.
    pub fn slot_size(&self) -> usize {
        const SIZES: [usize; 9] = [1, 3, 3, 1, 3, 3, 3, 3, 3];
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
    /// It reads only every `interval[0]` seconds (offset by the phase
    /// `interval[1]`), holding its reading between (MJCF `interval`).
    pub interval: [f32; 2],
    /// Its numbers beyond single precision.
    pub exact: Exact,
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
    /// MJCF `surfacevel`: its surface's velocity in its own frame, linear
    /// then angular, as a conveyor's or a turntable's.
    pub surfacevel: [f64; 6],
    /// Sliding friction coefficient.
    pub friction: Option<f32>,
    /// Mass per unit volume, when the body's mass comes from its geoms.
    pub density: Option<f32>,
    /// This geom's mass, when given instead of a density.
    pub mass: Option<f32>,
    /// MJCF `fromto` in the body's frame, when the geom was placed by it.
    pub fromto: Option<[f32; 6]>,
    /// Its placement in double precision, as the file writes it.
    pub exact: Option<GeomExact>,
    /// Its other numbers beyond single precision.
    pub numbers: Exact,
    /// A primitive fitted to `mesh` (MJCF `mesh` on a geom that is none).
    pub fit: Option<MeshFit>,
    /// MJCF `shellinertia`: its mass on its surface, not through its volume.
    pub shell_inertia: bool,
    /// Whether its mass counts toward its body's (its group is in the
    /// compiler's `inertiagrouprange`).
    pub counts_for_mass: bool,
    /// A mesh geom's mesh as the file gives it, for a simulator that
    /// processes meshes itself, as MuJoCo's compiler does.
    pub mesh: Option<Arc<MeshSource>>,
    /// MJCF `type="sdf"`: the mesh collides through its signed distance
    /// field rather than as its convex hull.
    pub sdf: bool,
    /// An `sdf` geom's distance-field plugin, when the field is a function.
    pub sdf_plugin: Option<SdfPlugin>,
}

/// How a primitive geom is fitted to its mesh.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MeshFit {
    /// To the mesh's box (`fitaabb`), not to the box of its inertia.
    pub aabb: bool,
    /// MJCF `fitscale`.
    pub scale: f64,
}

/// Where a mesh's mass is (MJCF `<mesh inertia=...>`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MeshInertia {
    /// Through its volume, each face's pyramid counted positive.
    #[default]
    Legacy,
    /// Through its volume, which its faces must enclose outward.
    Exact,
    /// Through its convex hull's volume.
    Convex,
    /// On its surface.
    Shell,
}

/// A mesh as its file gives it: single-precision vertices before any
/// scaling, triangles (none for a `vertex`-only mesh, whose hull is its
/// surface), and the asset's `scale`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MeshSource {
    pub vertices: Vec<[f32; 3]>,
    pub faces: Vec<[u32; 3]>,
    /// The asset's `scale`, in double precision as MuJoCo reads it.
    pub scale: [f64; 3],
    /// The asset's `refpos` and `refquat`, when given: the frame, in the
    /// file's, the vertices are taken to before they are scaled.
    pub reference: Option<([f64; 3], [f64; 4])>,
    /// Keep the vertices' own frame rather than moving them to their
    /// centre of mass and principal axes (a mesh made from a distance
    /// field, whose function is in that frame).
    pub keep_frame: bool,
    /// Where its mass is.
    pub inertia: MeshInertia,
    /// Normals as the file gave them (`normal`, or a built-in mesh's),
    /// three numbers each; a tactile taxel's frame is three of them
    /// (normal, then two tangents) when there are three per vertex.
    pub normals: Vec<[f32; 3]>,
    /// The most vertices its convex hull may have (`maxhullvert`).
    pub max_hull_vert: Option<usize>,
}

impl MeshSource {
    /// The vertices and triangles of `geometry` (indexed or not), repeated
    /// vertices merged as MuJoCo merges them when it reads a file.
    pub fn from_geometry(geometry: &BufferGeometry, scale: [f64; 3]) -> Self {
        let Some(p) = geometry.get_attribute("position") else {
            return Self {
                scale,
                ..Default::default()
            };
        };
        let raw: Vec<[f32; 3]> = p.array.as_chunks::<3>().0.to_vec();
        let index: Vec<u32> = match &geometry.index {
            Some(i) => i.clone(),
            None => (0..raw.len() as u32).collect(),
        };
        let mut seen: std::collections::HashMap<[u32; 3], u32> = std::collections::HashMap::new();
        let mut vertices = Vec::new();
        let mut remap = Vec::with_capacity(raw.len());
        for v in &raw {
            let key = v.map(f32::to_bits);
            let id = *seen.entry(key).or_insert_with(|| {
                vertices.push(*v);
                vertices.len() as u32 - 1
            });
            remap.push(id);
        }
        let faces = index
            .as_chunks::<3>()
            .0
            .iter()
            .map(|t| t.map(|i| remap[i as usize]))
            .collect();
        Self {
            vertices,
            faces,
            scale,
            ..Default::default()
        }
    }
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
    /// `size` beyond single precision.
    pub exact: Exact,
}

impl RobotHeightField {
    /// `size` in double precision.
    pub fn sizes(&self) -> [f64; 4] {
        self.size.map(|x| {
            self.exact
                .get(x)
                .unwrap_or_else(|| x.to_string().parse().unwrap_or(x as f64))
        })
    }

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
    let root = document::parse(text)?;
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

/// The same in double precision.
pub(super) fn doubles(s: &str) -> Result<Vec<f64>, RobotLoadError> {
    s.split(|c: char| c.is_whitespace() || c == ',')
        .filter(|t| !t.is_empty())
        .map(|t| {
            t.parse::<f64>()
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

/// What MuJoCo's OBJ decoder (tinyobj) reads of a file: its vertices and
/// texture coordinates in file order, coordinates read as doubles and kept
/// as floats, and its first shape's triangles, each corner a vertex and the
/// texture coordinate it names. A quad is split along its shorter diagonal.
struct ObjData {
    verts: Vec<[f32; 3]>,
    uv: Vec<[f32; 2]>,
    faces: Vec<[(u32, Option<usize>); 3]>,
}

fn obj_read(text: &str) -> ObjData {
    let mut verts: Vec<[f32; 3]> = Vec::new();
    let mut uv: Vec<[f32; 2]> = Vec::new();
    let mut polys: Vec<Vec<(u32, Option<usize>)>> = Vec::new();
    let mut segments: Vec<[(u32, Option<usize>); 3]> = Vec::new();
    let mut done = false;
    for line in text.lines() {
        let mut it = line.split_whitespace();
        match it.next() {
            Some("v") => {
                let c: Vec<f32> = it
                    .take(3)
                    .map(|t| t.parse::<f64>().unwrap_or(0.0) as f32)
                    .collect();
                if c.len() == 3 {
                    verts.push([c[0], c[1], c[2]]);
                }
            }
            Some("vt") => {
                let mut c = || it.next().and_then(|t| t.parse::<f64>().ok()).unwrap_or(0.0) as f32;
                uv.push([c(), c()]);
            }
            Some("o") | Some("g") => {
                if !polys.is_empty() || !segments.is_empty() {
                    done = true;
                }
            }
            Some(kind @ ("f" | "l")) if !done => {
                // An index counts from one, or back from the last so far.
                let at = |t: &str, n: usize| -> Option<i64> {
                    let i = t.parse::<i64>().ok()?;
                    Some(if i < 0 { n as i64 + i } else { i - 1 })
                };
                let corners: Vec<(u32, Option<usize>)> = it
                    .filter_map(|t| {
                        let mut parts = t.split('/');
                        let v = at(parts.next()?, verts.len())? as u32;
                        let t = parts.next().and_then(|t| at(t, uv.len()));
                        Some((v, t.and_then(|k| usize::try_from(k).ok())))
                    })
                    .collect();
                if kind == "f" {
                    polys.push(corners);
                } else {
                    // A line's segments are triangles with an end twice.
                    segments.extend(
                        corners
                            .windows(2)
                            .map(|w| [w[0].0, w[1].0, w[1].0].map(|v| (v, None))),
                    );
                }
            }
            _ => {}
        }
    }
    let mut faces = Vec::new();
    for p in &polys {
        let length = |a: usize, b: usize| -> Option<f32> {
            let (a, b) = (verts.get(p[a].0 as usize)?, verts.get(p[b].0 as usize)?);
            let e = [0, 1, 2].map(|k| b[k] - a[k]);
            Some(e[0] * e[0] + e[1] * e[1] + e[2] * e[2])
        };
        if p.len() == 4 && length(0, 2) >= length(1, 3) {
            faces.extend([[p[0], p[1], p[3]], [p[1], p[2], p[3]]]);
        } else if p.len() >= 3 {
            faces.push([p[0], p[1], p[2]]);
            if p.len() == 4 {
                faces.push([p[0], p[2], p[3]]);
            }
        }
    }
    if polys.is_empty() {
        faces = segments;
    }
    ObjData { verts, uv, faces }
}

/// An OBJ file's vertices and triangles, as `ObjData` has them.
pub(super) fn obj_raw(text: &str) -> (Vec<[f32; 3]>, Vec<[u32; 3]>) {
    let o = obj_read(text);
    (o.verts, o.faces.iter().map(|f| f.map(|c| c.0)).collect())
}

/// An OBJ file's texture coordinates, the second upside down as the decoder
/// turns it, and the one of each corner of its triangles in turn; nothing
/// when some corner has none.
pub(super) fn obj_texcoord(text: &str) -> (Vec<[f32; 2]>, Vec<usize>) {
    let o = obj_read(text);
    let n = o.uv.len();
    let corners = o
        .faces
        .iter()
        .flatten()
        .map(|c| c.1.filter(|&k| k < n))
        .collect::<Option<Vec<_>>>();
    match corners {
        Some(c) if n > 0 => (o.uv.iter().map(|t| [t[0], 1.0 - t[1]]).collect(), c),
        _ => Default::default(),
    }
}

/// The vertices and triangles of a MuJoCo `.msh` file (`mjCMesh::LoadMSH`):
/// four counts (vertices, normals, texture coordinates, triangles), then
/// each in turn.
pub(super) fn msh_raw(
    name: &str,
    bytes: &[u8],
) -> Result<(Vec<[f32; 3]>, Vec<[u32; 3]>), RobotLoadError> {
    let bad = |why: &str| RobotLoadError::Invalid(format!("{name}: {why}"));
    if bytes.starts_with(b"$MeshFormat") {
        return Err(bad(
            "a GMSH file is read by a flexcomp only, not as a mesh asset",
        ));
    }
    let word = |k: usize| -> Option<[u8; 4]> { bytes.get(4 * k..4 * k + 4)?.try_into().ok() };
    let count = |k: usize| {
        word(k)
            .map(i32::from_le_bytes)
            .ok_or_else(|| bad("missing header in MSH file"))
    };
    let (nv, nn, nt, nf) = (count(0)?, count(1)?, count(2)?, count(3)?);
    if nv < 4 || nf < 0 || nn < 0 || nt < 0 || (nn > 0 && nn != nv) || (nt > 0 && nt != nv) {
        return Err(bad("invalid sizes in MSH file"));
    }
    let [nv, nn, nt, nf] = [nv, nn, nt, nf].map(|n| n as usize);
    if bytes.len() != 4 * (4 + 3 * nv + 3 * nn + 2 * nt + 3 * nf) {
        return Err(bad("unexpected file size in MSH file"));
    }
    let three = |at: usize| [0, 1, 2].map(|k| word(at + k).expect("within the size just checked"));
    let verts = (0..nv)
        .map(|i| three(4 + 3 * i).map(f32::from_le_bytes))
        .collect();
    let first = 4 + 3 * nv + 3 * nn + 2 * nt;
    let faces: Vec<[u32; 3]> = (0..nf)
        .map(|i| three(first + 3 * i).map(u32::from_le_bytes))
        .collect();
    if faces.iter().flatten().any(|&v| v as usize >= nv) {
        return Err(bad("a face names a vertex that does not exist"));
    }
    Ok((verts, faces))
}

/// The vertices and triangles as the file lists them, for the formats
/// whose vertices MuJoCo keeps in file order.
pub(super) fn listed(
    name: &str,
    bytes: &[u8],
) -> Result<Option<(Vec<[f32; 3]>, Vec<[u32; 3]>)>, RobotLoadError> {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".obj") {
        let text = std::str::from_utf8(bytes)
            .map_err(|_| RobotLoadError::Invalid(format!("{name}: not text")))?;
        Ok(Some(obj_raw(text)))
    } else if lower.ends_with(".msh") {
        msh_raw(name, bytes).map(Some)
    } else {
        Ok(None)
    }
}

/// Vertices merged as MuJoCo's `ProcessVertices` merges them: each
/// distinct one where it first appears in the list, the faces renumbered.
pub(super) fn merge_repeated(
    verts: &[[f32; 3]],
    faces: &[[u32; 3]],
) -> (Vec<[f32; 3]>, Vec<[u32; 3]>) {
    let mut seen: std::collections::HashMap<[u32; 3], u32> = std::collections::HashMap::new();
    let mut out = Vec::new();
    let mut remap = Vec::with_capacity(verts.len());
    for v in verts {
        // Float equality: a zero of either sign is one key.
        let key = v.map(|x| if x == 0.0 { 0u32 } else { x.to_bits() });
        let id = *seen.entry(key).or_insert_with(|| {
            out.push(*v);
            (out.len() - 1) as u32
        });
        remap.push(id);
    }
    let faces = faces.iter().map(|f| f.map(|k| remap[k as usize])).collect();
    (out, faces)
}

/// Read a mesh file by its extension: STL (binary or ASCII), OBJ, MuJoCo's
/// MSH, COLLADA.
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
    } else if lower.ends_with(".msh") {
        let (v, f) = msh_raw(name, bytes)?;
        // Each vertex's normal from the triangles about it, by area.
        let mut normals = vec![Vector3::ZERO; v.len()];
        let at = |i: u32| Vector3::new(v[i as usize][0], v[i as usize][1], v[i as usize][2]);
        for t in &f {
            let n = (at(t[1]) - at(t[0])).cross(at(t[2]) - at(t[0]));
            for &i in t {
                normals[i as usize] = normals[i as usize] + n;
            }
        }
        let normals: Vec<f32> = normals
            .iter()
            .flat_map(|n| {
                let n = n.normalize();
                [n.x, n.y, n.z]
            })
            .collect();
        let mut g = BufferGeometry::new();
        g.set_attribute(
            "position",
            crate::core::BufferAttribute::new(v.into_flattened(), 3),
        );
        g.set_attribute("normal", crate::core::BufferAttribute::new(normals, 3));
        if !f.is_empty() {
            g.set_index(f.into_flattened());
        }
        Ok(g)
    } else {
        Err(RobotLoadError::Invalid(format!(
            "{name}: unsupported mesh format (STL, OBJ, MSH and DAE are read)"
        )))
    }
}

/// `geometry` in the frame a mesh asset's `refpos` and `refquat` give.
pub(super) fn referred(
    mut geometry: BufferGeometry,
    reference: Option<([f64; 3], [f64; 4])>,
) -> BufferGeometry {
    let Some((pos, q)) = reference else {
        return geometry;
    };
    if let Some(p) = geometry.get_attribute("position") {
        let mut a = p.clone();
        let len = q.iter().map(|x| x * x).sum::<f64>().sqrt();
        // The inverse rotation, by two cross products.
        let (w, u) = (q[0] / len, [-q[1] / len, -q[2] / len, -q[3] / len]);
        let cross = |a: [f64; 3], b: [f64; 3]| {
            [
                a[1] * b[2] - a[2] * b[1],
                a[2] * b[0] - a[0] * b[2],
                a[0] * b[1] - a[1] * b[0],
            ]
        };
        for v in a.array.as_chunks_mut::<3>().0 {
            let p = [0, 1, 2].map(|k| v[k] as f64 - pos[k]);
            let t = cross(u, p).map(|x| 2.0 * x);
            let c = cross(u, t);
            *v = [0, 1, 2].map(|k| (p[k] + w * t[k] + c[k]) as f32);
        }
        geometry.set_attribute("position", a);
    }
    crate::utils::compute_vertex_normals(&mut geometry);
    geometry.compute_bounding_sphere();
    geometry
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
    /// Position and direction in double precision, the direction as the
    /// file gives it turned by its frames (the compiler normalizes it).
    pub exact: Option<[f64; 6]>,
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
    /// Its numbers beyond single precision, gravity and the magnetic flux
    /// among them.
    pub exact: Exact,
    /// How muscles' length ranges are measured.
    pub length_range: LengthRangeOptions,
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
    /// The constraint solver and how hard it works: MuJoCo's `solver`,
    /// `iterations`, `tolerance`, `ls_iterations`, `ls_tolerance`,
    /// `noslip_iterations` and `noslip_tolerance`.
    pub solver: SolverKind,
    pub iterations: usize,
    pub tolerance: f32,
    pub ls_iterations: usize,
    pub ls_tolerance: f32,
    pub noslip_iterations: usize,
    pub noslip_tolerance: f32,
    /// How slowly a tree must move to fall asleep (`sleep_tolerance`).
    pub sleep_tolerance: f32,
    /// The convex collider's tolerance and iteration cap (`ccd_tolerance`,
    /// `ccd_iterations`).
    pub ccd_tolerance: f32,
    pub ccd_iterations: usize,
    /// Signed-distance collisions: descent steps, and starting points
    /// (`sdf_iterations`, `sdf_initpoints`).
    pub sdf_iterations: usize,
    pub sdf_initpoints: usize,
    /// The `override` flag's values: every contact's margin, softness and
    /// friction.
    pub o_margin: f32,
    pub o_softness: Softness,
    pub o_friction: [f32; 5],
    /// Actuator groups switched off (`actuatorgroupdisable`), one bit each.
    pub disableactuator: u32,
    /// How two geoms' frictions and softness make their contact's.
    pub fricmix: FrictionMix,
    pub solmix: SoftnessMix,
    /// The constraint Jacobian's storage, which orders MuJoCo's sums.
    pub jacobian: JacobianKind,
}

/// How a contact's friction follows from its geoms' (`fricmix`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FrictionMix {
    #[default]
    Max,
    Geometric,
    Min,
}

/// How a contact's `solref` and `solimp` follow from its geoms'
/// (`solmix`): averaged, or as springs in series.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SoftnessMix {
    #[default]
    Average,
    Series,
}

/// MuJoCo's `jacobian`: sparse from 60 degrees of freedom on, unless said.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum JacobianKind {
    Dense,
    Sparse,
    #[default]
    Auto,
}

/// MuJoCo's constraint solvers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SolverKind {
    /// Projected Gauss-Seidel, on the dual.
    PGS,
    /// Conjugate gradient, on the primal.
    CG,
    /// Newton's method, on the primal.
    #[default]
    Newton,
}

/// Which actuators' length ranges are measured (`mjtLRMode`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LengthRangeMode {
    None,
    Muscle,
    MuscleUser,
    All,
}

/// How muscles' length ranges are measured when the file does not give
/// them (MJCF `<compiler><lengthrange>`).
#[derive(Debug, Clone, PartialEq)]
pub struct LengthRangeOptions {
    pub mode: LengthRangeMode,
    /// Keep a range the actuator gives.
    pub useexisting: bool,
    /// Take the joint's or tendon's limits as the range.
    pub uselimit: bool,
    pub accel: f64,
    pub maxforce: f64,
    pub timeconst: f64,
    pub timestep: f64,
    pub inttotal: f64,
    pub interval: f64,
    pub tolrange: f64,
}

impl Default for LengthRangeOptions {
    fn default() -> Self {
        Self {
            mode: LengthRangeMode::Muscle,
            useexisting: true,
            uselimit: false,
            accel: 20.0,
            maxforce: 0.0,
            timeconst: 1.0,
            timestep: 0.01,
            inttotal: 10.0,
            interval: 2.0,
            tolrange: 0.05,
        }
    }
}

impl Default for ModelOptions {
    fn default() -> Self {
        Self {
            timestep: 0.002,
            exact: Exact::default(),
            length_range: LengthRangeOptions::default(),
            integrator: Integrator::Euler,
            elliptic_cones: false,
            impratio: 1.0,
            density: 0.0,
            viscosity: 0.0,
            wind: Vector3::ZERO,
            flags: Vec::new(),
            solver: SolverKind::Newton,
            iterations: 100,
            tolerance: 1e-8,
            ls_iterations: 50,
            ls_tolerance: 0.01,
            noslip_iterations: 0,
            noslip_tolerance: 1e-6,
            ccd_tolerance: 1e-6,
            sleep_tolerance: 1e-3,
            ccd_iterations: 35,
            sdf_iterations: 10,
            sdf_initpoints: 40,
            disableactuator: 0,
            fricmix: FrictionMix::Max,
            solmix: SoftnessMix::Average,
            jacobian: JacobianKind::Auto,
            o_margin: 0.0,
            o_softness: Softness::default(),
            o_friction: [1.0, 1.0, 0.005, 0.0001, 0.0001],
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
                "override"
                    | "energy"
                    | "fwdinv"
                    | "invdiscrete"
                    | "sleep"
                    | "diagexact"
                    | "ipc"
                    | "speculative"
                    | "primalnoslip"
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
    /// The discrete step map (MuJoCo 4): the constraint solve and the
    /// implicit velocity update in one, in the effective metric
    /// `M + h·D + h²·K`.
    Discrete,
}

/// MuJoCo's constraint softness: `solref` (a time constant and damping
/// ratio, or — negative — a stiffness and damping) and `solimp` (the
/// impedance curve).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Softness {
    pub solref: [f32; 2],
    pub solimp: [f32; 5],
}

impl Default for Softness {
    fn default() -> Self {
        Self {
            solref: [0.02, 1.0],
            solimp: [0.9, 0.95, 0.001, 0.5, 2.0],
        }
    }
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
    /// MJCF `adhesion`: a constant pull along the contact normal, kept up
    /// across the gap.
    pub adhesion: f32,
    /// Which of two geoms' parameters a contact takes: the higher's, or —
    /// equal — the mix of both ([`ModelOptions::fricmix`] and
    /// [`ModelOptions::solmix`]).
    pub priority: i32,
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
            adhesion: 0.0,
            priority: 0,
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
    pub adhesion: f32,
    pub solref: [f32; 2],
    pub solimp: [f32; 5],
    /// The frictional rows' own `solref` (MJCF `solreffriction`); zeros
    /// for the normal's.
    pub solreffriction: [f32; 2],
    /// Its numbers beyond single precision.
    pub exact: Exact,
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
    /// The same flexcomp in MuJoCo's double precision, for an engine that
    /// builds it as MuJoCo's compiler does.
    pub exact: Option<Box<FlexExact>>,
}

/// A `<flexcomp>` in double precision: its points in the parent body's
/// frame (placed and scaled as MuJoCo places them), and the numbers the
/// compiler reads.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FlexExact {
    pub points: Vec<[f64; 3]>,
    pub mass: f64,
    pub inertiabox: f64,
    pub radius: f64,
    /// `dof`: 0 full (three slides per point), 1 radial, 2 planar (`2d`).
    pub dof: u8,
    pub rigid: bool,
    pub young: f64,
    pub poisson: f64,
    pub thickness: f64,
    pub damping: f64,
    /// `<elasticity>`'s shear modulus, a 1D rod's torsion's or a cloth's in
    /// the axes of its texture coordinates (0: from Young's modulus and
    /// Poisson's ratio); a rod's cross-section (0 a circle of the flex's
    /// radius, 1 a box) and the box's half-sizes.
    pub shear: f64,
    pub section: u8,
    pub sectionsize: [f64; 2],
    /// `yield`: the strains past which stretching and bending no longer
    /// spring back (0: never).
    pub stressyield: [f64; 2],
    /// `<contact>`'s `adhesion` (a stress) and the side of a cloth that
    /// sticks (`adhesionside`: 0 both, 1 the positive, 2 the negative),
    /// which only the contacts by IPC (`ipc`) feel.
    pub adhesion: f64,
    pub adhesionside: u8,
    pub ipc: bool,
    /// A particle flex's SPH fluid viscosity (MuJoCo's `mjsFlex.viscosity`):
    /// set by a program, MJCF having no attribute for it.
    pub viscosity: f64,
    pub edge_stiffness: f64,
    pub edge_damping: f64,
    /// `<edge equality>`: 0 none, 1 every edge, 2 the vertex-based form.
    pub edge_equality: u8,
    pub edge_solref: [f64; 2],
    pub edge_solimp: [f64; 5],
    /// Contact parameters in double precision.
    pub friction: [f64; 3],
    pub solref: [f64; 2],
    pub solimp: [f64; 5],
    pub margin: f64,
    pub gap: f64,
    /// `selfcollide`: 0 none, 1 narrow, 2 bvh, 3 sap, 4 auto; `internal`.
    pub selfcollide: u8,
    pub internal: bool,
    /// `activelayers`: a solid's element layers, from its surface in, that
    /// collide.
    pub activelayers: i32,
    /// How many of the parent's child bodies come before the flexcomp:
    /// its point bodies go there among them, as MuJoCo adds them.
    pub bodies_before: usize,
    /// A `direct` flexcomp: its points unused by any element are dropped.
    pub direct: bool,
    /// `cellcount`: the interpolation grid's cells along each axis
    /// (`trilinear` and `quadratic` dofs).
    pub cellcount: [i32; 3],
    /// A raw `<deformable><flex>`: its vertices' bodies (one, or one per
    /// vertex), existing bodies rather than ones made for it; `points` are
    /// the vertices in those bodies' frames.
    pub raw_bodies: Vec<usize>,
    /// An interpolated raw flex's node bodies (`node`), in grid order, and
    /// each node's offset in its body (`nodecoord`; empty when none).
    pub raw_nodes: Vec<usize>,
    pub raw_node: Vec<[f64; 3]>,
    /// A cloth's texture coordinates, and the one of each corner of its
    /// triangles in turn.
    pub texcoord: Vec<[f32; 2]>,
    pub elemtexcoord: Vec<usize>,
    /// Its edge equality comes from an `<equality>` element naming it,
    /// placed among the file's, not made with it.
    pub explicit_eq: bool,
}
