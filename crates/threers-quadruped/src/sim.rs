//! The robot walking under MuJoCo physics: `threers_physics::mj`, the port of
//! MuJoCo's pipeline held bit-exact to MuJoCo by its parity tests.
//!
//! **The rig comes from the CAD.** Each leg's sub-assemblies, by name in the
//! part tree, give its links, and its servo discs give the joint axes:
//!
//! - the hip-rotation servo turns the hip carrier (servos and plates) about
//!   the body's long axis: *roll*;
//! - the upper-leg servo turns the thigh about a lateral axis: *pitch*;
//! - the knee servo, coaxial with it, works the knee through a crank and a
//!   pushrod. The crank, the rod, the thigh and a lever on the shin form a
//!   parallelogram, so the shin keeps the crank's angle: the simulation
//!   needs only a hinge at the knee pivot, and the crank and rod are placed
//!   from the joint angles afterwards, exactly.
//!
//! Each body gets one simple collision shape (a box for the chassis and the
//! hip carriers, capsules for the leg links, a sphere at the rubber foot pad)
//! and a mass; the 542 meshes are only drawn, following their body. Twelve
//! position actuators stand in for the hobby servos (about 1.5 N·m stall).
//!
//! **The controller** is a trot: diagonal legs together, each foot on a
//! stride-and-lift path in its leg's plane, turned into hip and knee angles
//! by two-link inverse kinematics against the CAD's own link lengths.
//!
//! The CAD is Y-up with X forward; MuJoCo is Z-up. The model is built in
//! MuJoCo's frame, `(x, y, z)_cad → (x, −z, y)`, and turned back for drawing.

use std::f64::consts::PI;

use threers::loaders::robot::{parse_mjcf, NoAssets};
use threers::{Matrix4, Quaternion, Vector3};
use threers_physics::mj::{Data, Model};

use crate::robot::Robot;

/// Seconds per physics step.
const TIMESTEP: f64 = 0.002;
/// Trot period, stride length and foot lift, metres and seconds.
const PERIOD: f64 = 0.5;
const STRIDE: f64 = 0.05;
const LIFT: f64 = 0.022;
/// Seconds for the gait to fade in or out.
const RAMP: f64 = 0.4;

type V3 = [f64; 3];

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn v3(v: Vector3) -> V3 {
    [v.x as f64, v.y as f64, v.z as f64]
}

/// CAD (Y-up) to MuJoCo (Z-up).
fn to_mj(p: V3) -> V3 {
    [p[0], -p[2], p[1]]
}

fn fmt(p: V3) -> String {
    format!("{:.6} {:.6} {:.6}", p[0], p[1], p[2])
}

/// Which rigid piece a part moves with.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Link {
    Torso,
    Carrier(usize),
    Thigh(usize),
    Shin(usize),
    /// The knee servo's crank: turns with the knee servo about the hip pitch
    /// axis. Not simulated; placed from the joint angles.
    Crank(usize),
    /// The pushrod: carried by the crank tip, parallel to the thigh.
    Rod(usize),
}

/// One leg's geometry, in CAD coordinates.
struct Leg {
    name: String,
    /// A point on the roll axis (the hip servo disc); the axis is CAD +X.
    roll: V3,
    /// Hip pitch pivot (upper-leg servo disc), knee pivot, foot-pad centre.
    hip: V3,
    knee: V3,
    foot: V3,
    foot_radius: f64,
    /// Crank tip minus hip pivot, at rest.
    crank: V3,
    /// Left side of the body (negative CAD z).
    left: bool,
    /// Trot phase offset, in periods.
    phase: f64,
}

impl Leg {
    fn thigh(&self) -> f64 {
        let d = sub(self.knee, self.hip);
        d[0].hypot(d[1])
    }

    fn shin(&self) -> f64 {
        let d = sub(self.foot, self.knee);
        d[0].hypot(d[1])
    }

    /// Hip-pitch and knee angles (from the CAD pose) that put the foot at
    /// `target`, given relative to the hip pivot in the leg's plane.
    fn ik(&self, target: [f64; 2]) -> (f64, f64) {
        let (l1, l2) = (self.thigh(), self.shin());
        let k0 = sub(self.knee, self.hip);
        let f0 = sub(self.foot, self.hip);
        let a1_0 = k0[1].atan2(k0[0]);
        let a2_0 = (f0[1] - k0[1]).atan2(f0[0] - k0[0]);
        // The knee bends the way the CAD has it.
        let bend = (a1_0 - f0[1].atan2(f0[0])).sin().signum();

        let d = target[0]
            .hypot(target[1])
            .clamp((l1 - l2).abs() + 1e-4, l1 + l2 - 1e-4);
        let at = target[1].atan2(target[0]);
        let alpha = ((l1 * l1 + d * d - l2 * l2) / (2.0 * l1 * d))
            .clamp(-1.0, 1.0)
            .acos();
        let a1 = at + bend * alpha;
        let k = [l1 * a1.cos(), l1 * a1.sin()];
        let a2 = (target[1] - k[1]).atan2(target[0] - k[0]);
        (wrap(a1 - a1_0), wrap((a2 - a1) - (a2_0 - a1_0)))
    }
}

fn wrap(a: f64) -> f64 {
    (a + PI).rem_euclid(2.0 * PI) - PI
}

/// A rigid motion in CAD coordinates: `p ↦ r·p + t`, `r` row-major.
#[derive(Clone, Copy)]
struct Pose {
    r: [f64; 9],
    t: V3,
}

impl Pose {
    fn apply(&self, p: V3) -> V3 {
        let r = &self.r;
        [
            r[0] * p[0] + r[1] * p[1] + r[2] * p[2] + self.t[0],
            r[3] * p[0] + r[4] * p[1] + r[5] * p[2] + self.t[1],
            r[6] * p[0] + r[7] * p[1] + r[8] * p[2] + self.t[2],
        ]
    }

    fn rotate(&self, p: V3) -> V3 {
        let r = &self.r;
        [
            r[0] * p[0] + r[1] * p[1] + r[2] * p[2],
            r[3] * p[0] + r[4] * p[1] + r[5] * p[2],
            r[6] * p[0] + r[7] * p[1] + r[8] * p[2],
        ]
    }

    /// `self ∘ other`.
    fn then_inner(&self, other: &Pose) -> Pose {
        let (a, b) = (&self.r, &other.r);
        let mut r = [0.0; 9];
        for i in 0..3 {
            for j in 0..3 {
                r[i * 3 + j] = (0..3).map(|k| a[i * 3 + k] * b[k * 3 + j]).sum();
            }
        }
        Pose {
            r,
            t: self.apply(other.t),
        }
    }

    /// Rotation by `angle` about the CAD Z axis through `pivot`, then a
    /// translation by `shift`.
    fn about_z(pivot: V3, angle: f64, shift: V3) -> Pose {
        let (s, c) = angle.sin_cos();
        let r = [c, -s, 0.0, s, c, 0.0, 0.0, 0.0, 1.0];
        let rp = Pose { r, t: [0.0; 3] }.rotate(pivot);
        Pose {
            r,
            t: [
                pivot[0] - rp[0] + shift[0],
                pivot[1] - rp[1] + shift[1],
                pivot[2] - rp[2] + shift[2],
            ],
        }
    }

    fn to_object(self) -> (Quaternion, Vector3) {
        let r = self.r.map(|v| v as f32);
        // Column-major, as three.js stores it.
        let m = Matrix4 {
            elements: [
                r[0], r[3], r[6], 0.0, r[1], r[4], r[7], 0.0, r[2], r[5], r[8], 0.0, 0.0, 0.0, 0.0,
                1.0,
            ],
        };
        (
            Quaternion::from_rotation_matrix(&m),
            Vector3::new(self.t[0] as f32, self.t[1] as f32, self.t[2] as f32),
        )
    }
}

pub struct Sim {
    model: Model,
    data: Data,
    legs: Vec<Leg>,
    links: Vec<Link>,
    /// Each simulated body's CAD position at rest (its frame origin): torso,
    /// then carrier, thigh, shin for each leg.
    rest: Vec<V3>,
    /// Height of the floor, CAD y.
    pub floor: f32,
    walking: bool,
    /// Gait amplitude, 0 standing to 1 trotting, easing toward `walking`.
    amp: f64,
    /// −1 (left) … 1 (right).
    turn: f64,
    phase: f64,
    leftover: f64,
}

/// The names this rig reads from the part tree.
mod names {
    pub const HIP_SERVO: &str = "Hip rotation servo";
    pub const CARRIER: &str = "Hip carrier frame";
    pub const KNEE_SERVO: &str = "Knee linkage servo";
    pub const THIGH_SERVO: &str = "Upper leg servo";
    pub const THIGH: &str = "Upper leg link";
    pub const PUSHROD: &str = "Knee pushrod transmission";
    pub const SHIN: &str = "Lower leg and foot";
    pub const COUPLING: &str = "Servo output coupling";
    pub const CRANK: &str = "Knee servo crank";
    pub const ROD: &str = "Knee connecting rod";
}

impl Sim {
    /// The rig and the MuJoCo model for `robot`, or why it cannot be built
    /// (the simulation needs the full part tree).
    pub fn new(robot: &Robot) -> Result<Sim, String> {
        let h = &robot.hierarchy;
        if h.names.len() < 3 {
            return Err("the simulation needs quadruped-hierarchy.json".into());
        }
        let name = |level: usize, part: usize| h.names[level][h.paths[part][level]].as_str();
        let parts = &robot.parts;

        // Legs: the level-1 groups holding a thigh.
        let mut legs = Vec::new();
        let mut leg_of_group = vec![None; h.names[0].len()];
        for g in 0..h.names[0].len() {
            let members: Vec<usize> = (0..parts.len()).filter(|&i| h.paths[i][0] == g).collect();
            if !members.iter().any(|&i| name(1, i) == names::THIGH) {
                continue;
            }
            let find = |group: &str, pick: &dyn Fn(usize) -> bool| -> Result<Vec<usize>, String> {
                let v: Vec<usize> = members
                    .iter()
                    .copied()
                    .filter(|&i| name(1, i) == group && pick(i))
                    .collect();
                if v.is_empty() {
                    Err(format!("{}: nothing found in {group}", h.names[0][g]))
                } else {
                    Ok(v)
                }
            };
            let centre = |v: &[usize]| {
                let s = v.iter().fold([0.0; 3], |a, &i| {
                    let c = v3(parts[i].centre);
                    [a[0] + c[0], a[1] + c[1], a[2] + c[2]]
                });
                let n = v.len() as f64;
                [s[0] / n, s[1] / n, s[2] / n]
            };
            let disc = |i: usize| parts[i].name.contains("Servo_Disc");
            let roll = centre(&find(names::HIP_SERVO, &disc)?);
            let hip = centre(&find(names::THIGH_SERVO, &disc)?);
            let knee = centre(&find(names::SHIN, &|i| {
                let n = &parts[i].name;
                n.contains("Schulterschraube") || n.contains("Thrust_Ball_Bearing")
            })?);
            let pad = find(names::SHIN, &|i| parts[i].material == "rubber")?;
            let foot = centre(&pad);
            let size = parts[pad[0]].hi - parts[pad[0]].lo;
            let tip = centre(&find(names::PUSHROD, &|i| {
                name(2, i) == names::CRANK && parts[i].material == "steel"
            })?);
            leg_of_group[g] = Some(legs.len());
            legs.push(Leg {
                name: h.names[0][g].clone(),
                roll,
                hip,
                knee,
                foot,
                foot_radius: (size.x.min(size.y) * 0.5) as f64,
                crank: sub(tip, hip),
                left: hip[2] < 0.0,
                phase: 0.0,
            });
        }
        if legs.len() != 4 {
            return Err(format!(
                "expected four legs in the part tree, found {}",
                legs.len()
            ));
        }
        // Trot: each front leg moves with the rear leg on the other side.
        for leg in &mut legs {
            let front = leg.hip[0] > 0.0;
            leg.phase = if front == leg.left { 0.0 } else { 0.5 };
        }

        let links: Vec<Link> = (0..parts.len())
            .map(|i| {
                let Some(l) = leg_of_group[h.paths[i][0]] else {
                    return Link::Torso;
                };
                let coupling = name(2, i) == names::COUPLING;
                match name(1, i) {
                    names::HIP_SERVO if coupling => Link::Carrier(l),
                    names::HIP_SERVO => Link::Torso,
                    names::THIGH_SERVO if coupling => Link::Thigh(l),
                    names::KNEE_SERVO if coupling => Link::Crank(l),
                    names::THIGH => Link::Thigh(l),
                    names::PUSHROD if name(2, i) == names::ROD => Link::Rod(l),
                    names::PUSHROD => Link::Crank(l),
                    names::SHIN => Link::Shin(l),
                    // The hip plates, and both servos' housings.
                    names::CARRIER | names::THIGH_SERVO | names::KNEE_SERVO => Link::Carrier(l),
                    _ => Link::Carrier(l),
                }
            })
            .collect();

        // Bounds of what each box-shaped body carries.
        let bounds = |pick: &dyn Fn(Link) -> bool| {
            let mut lo = [f64::MAX; 3];
            let mut hi = [f64::MIN; 3];
            for (p, _) in parts.iter().zip(&links).filter(|(_, l)| pick(**l)) {
                for k in 0..3 {
                    lo[k] = lo[k].min(v3(p.lo)[k]);
                    hi[k] = hi[k].max(v3(p.hi)[k]);
                }
            }
            (lo, hi)
        };
        let (tlo, thi) = bounds(&|l| l == Link::Torso);
        let torso = [0, 1, 2].map(|k| (tlo[k] + thi[k]) * 0.5);
        let floor = legs
            .iter()
            .map(|l| l.foot[1] - l.foot_radius)
            .fold(f64::MAX, f64::min);

        let mut rest = vec![torso];
        let mut bodies = String::new();
        for (l, leg) in legs.iter().enumerate() {
            let (clo, chi) = bounds(&|k| k == Link::Carrier(l));
            let carrier_box = (
                to_mj(sub([0, 1, 2].map(|k| (clo[k] + chi[k]) * 0.5), leg.roll)),
                to_mj([0, 1, 2].map(|k| (chi[k] - clo[k]) * 0.5)).map(f64::abs),
            );
            let thigh = to_mj(sub(leg.knee, leg.hip));
            let shin = to_mj(sub(leg.foot, leg.knee));
            rest.extend([leg.roll, leg.hip, leg.knee]);
            bodies += &format!(
                r#"
      <body name="carrier{l}" pos="{cpos}">
        <joint name="roll{l}" axis="1 0 0" range="-0.5 0.5"/>
        <geom type="box" pos="{bpos}" size="{bsize}" mass="0.13" contype="0" conaffinity="0"/>
        <body name="thigh{l}" pos="{tpos}">
          <joint name="pitch{l}" axis="0 -1 0" range="-1.6 1.6"/>
          <geom type="capsule" fromto="0 0 0 {thigh}" size="0.006" mass="0.03"/>
          <body name="shin{l}" pos="{thigh}">
            <joint name="knee{l}" axis="0 -1 0" range="-2.2 2.2"/>
            <geom type="capsule" fromto="0 0 0 {shin}" size="0.005" mass="0.025"/>
            <geom name="foot{l}" type="sphere" pos="{shin}" size="{r:.4}" mass="0.01" friction="1.2 0.01 0.001"/>
          </body>
        </body>
      </body>"#,
                cpos = fmt(to_mj(sub(leg.roll, torso))),
                bpos = fmt(carrier_box.0),
                bsize = fmt(carrier_box.1),
                tpos = fmt(to_mj(sub(leg.hip, leg.roll))),
                thigh = fmt(thigh),
                shin = fmt(shin),
                r = leg.foot_radius,
            );
        }
        let actuators: String = (0..legs.len())
            .flat_map(|l| ["roll", "pitch", "knee"].map(move |j| (j, l)))
            .map(|(j, l)| {
                format!(
                    r#"    <position joint="{j}{l}" kp="12" kv="0.15" forcerange="-1.5 1.5"/>
"#
                )
            })
            .collect();
        let half = to_mj([0, 1, 2].map(|k| (thi[k] - tlo[k]) * 0.5)).map(f64::abs);
        let xml = format!(
            r#"<mujoco model="quadruped">
  <option timestep="{TIMESTEP}" integrator="implicitfast"/>
  <default>
    <joint damping="0.03" armature="0.002"/>
    <geom contype="0" conaffinity="1" friction="0.8 0.01 0.001"/>
  </default>
  <worldbody>
    <geom name="floor" type="plane" size="0 0 1" pos="0 0 {floor:.6}" contype="1" conaffinity="1"/>
    <body name="torso" pos="{tpos}">
      <freejoint/>
      <geom type="box" size="{half}" mass="0.75"/>{bodies}
    </body>
  </worldbody>
  <actuator>
{actuators}  </actuator>
</mujoco>"#,
            tpos = fmt(to_mj(torso)),
            half = fmt(half),
        );
        let mjcf = parse_mjcf(&xml, &NoAssets).map_err(|e| format!("MJCF: {e:?}"))?;
        let model = Model::compile(&mjcf)?;
        let mut data = Data::new(&model);
        data.forward(&model);
        Ok(Sim {
            model,
            data,
            legs,
            links,
            rest,
            floor: floor as f32,
            walking: false,
            amp: 0.0,
            turn: 0.0,
            phase: 0.0,
            leftover: 0.0,
        })
    }

    pub fn walking(&self) -> bool {
        self.walking
    }

    pub fn set_walking(&mut self, on: bool) {
        self.walking = on;
    }

    pub fn set_turn(&mut self, turn: f32) {
        self.turn = (turn as f64).clamp(-1.0, 1.0);
    }

    /// Back to the CAD pose, standing.
    pub fn reset(&mut self) {
        self.data = Data::new(&self.model);
        self.data.forward(&self.model);
        self.walking = false;
        self.amp = 0.0;
        self.phase = 0.0;
        self.leftover = 0.0;
    }

    pub fn time(&self) -> f64 {
        self.data.time
    }

    /// Advance by `dt` seconds of simulated time, in whole physics steps.
    pub fn advance(&mut self, dt: f32) {
        self.leftover += (dt as f64).min(0.05);
        while self.leftover >= TIMESTEP {
            self.leftover -= TIMESTEP;
            self.control();
            self.data.step(&self.model);
        }
    }

    /// The trot: servo targets for this step.
    fn control(&mut self) {
        let goal = if self.walking { 1.0 } else { 0.0 };
        let ramp = TIMESTEP / RAMP;
        self.amp += (goal - self.amp).clamp(-ramp, ramp);
        if self.amp > 0.0 {
            self.phase = (self.phase + TIMESTEP / PERIOD).fract();
        }
        for (l, leg) in self.legs.iter().enumerate() {
            // Turning shortens the strides on the side turned toward.
            let side = if leg.left { 1.0 } else { -1.0 };
            let stride = STRIDE * self.amp * (1.0 - side * self.turn * 0.8);
            let u = (self.phase + leg.phase).fract();
            let (dx, dy) = if u < 0.5 {
                // Stance: the foot sweeps back along the floor.
                (stride * (0.5 - 2.0 * u), 0.0)
            } else {
                // Swing: forward through the air.
                let s = (u - 0.5) * 2.0;
                let eased = s * s * (3.0 - 2.0 * s);
                (stride * (eased - 0.5), LIFT * self.amp * (PI * s).sin())
            };
            let f = sub(leg.foot, leg.hip);
            let (pitch, knee) = leg.ik([f[0] + dx, f[1] + dy]);
            self.data.ctrl[3 * l] = 0.0;
            self.data.ctrl[3 * l + 1] = pitch;
            self.data.ctrl[3 * l + 2] = knee;
        }
    }

    /// Simulated body `b`'s pose as a motion of its rest pose, in CAD space.
    fn body_pose(&self, b: usize) -> Pose {
        // MuJoCo body index: world is 0, then bodies in the order built.
        let x = self.data.xpos[b + 1];
        let m = self.data.xmat[b + 1];
        // R_cad = Mᵀ R_mj M with M: (x, y, z) ↦ (x, −z, y).
        let r = [
            m[0], m[2], -m[1], //
            m[6], m[8], -m[7], //
            -m[3], -m[5], m[4],
        ];
        let rest = self.rest[b];
        let world = [x[0], x[2], -x[1]];
        let rr = Pose { r, t: [0.0; 3] }.rotate(rest);
        Pose {
            r,
            t: sub(world, rr),
        }
    }

    fn joint(&self, l: usize, j: usize) -> f64 {
        // Free joint first (7 numbers), then roll, pitch, knee per leg.
        self.data.qpos[7 + 3 * l + j]
    }

    fn link_pose(&self, link: Link) -> Pose {
        match link {
            Link::Torso => self.body_pose(0),
            Link::Carrier(l) => self.body_pose(1 + 3 * l),
            Link::Thigh(l) => self.body_pose(2 + 3 * l),
            Link::Shin(l) => self.body_pose(3 + 3 * l),
            Link::Crank(l) => {
                let leg = &self.legs[l];
                let a = self.joint(l, 1) + self.joint(l, 2);
                self.body_pose(1 + 3 * l)
                    .then_inner(&Pose::about_z(leg.hip, a, [0.0; 3]))
            }
            Link::Rod(l) => {
                // Turned with the thigh, shifted as the crank tip moves:
                // (R(θ + k) − R(θ))·crank.
                let leg = &self.legs[l];
                let (th, k) = (self.joint(l, 1), self.joint(l, 2));
                let tip = |a: f64| {
                    let (s, c) = a.sin_cos();
                    [
                        c * leg.crank[0] - s * leg.crank[1],
                        s * leg.crank[0] + c * leg.crank[1],
                        0.0,
                    ]
                };
                let shift = sub(tip(th + k), tip(th));
                self.body_pose(1 + 3 * l)
                    .then_inner(&Pose::about_z(leg.hip, th, shift))
            }
        }
    }

    /// Every part's transform, as rotation and translation of its rest pose.
    pub fn part_poses(&self) -> Vec<(Quaternion, Vector3)> {
        let cache: Vec<(Link, (Quaternion, Vector3))> = {
            let mut seen: Vec<(Link, (Quaternion, Vector3))> = Vec::new();
            for &l in &self.links {
                if !seen.iter().any(|(k, _)| *k == l) {
                    seen.push((l, self.link_pose(l).to_object()));
                }
            }
            seen
        };
        self.links
            .iter()
            .map(|l| cache.iter().find(|(k, _)| k == l).unwrap().1)
            .collect()
    }

    /// The torso's position, CAD space: for the camera to follow.
    pub fn torso(&self) -> Vector3 {
        let x = self.data.xpos[1];
        Vector3::new(x[0] as f32, x[2] as f32, -x[1] as f32)
    }

    /// One line per leg, for a log: its lengths and the stance it starts in.
    pub fn describe(&self) -> Vec<String> {
        self.legs
            .iter()
            .map(|l| {
                format!(
                    "  {}: thigh {:.3} m, shin {:.3} m, foot r {:.4} m, trot phase {}",
                    l.name,
                    l.thigh(),
                    l.shin(),
                    l.foot_radius,
                    l.phase
                )
            })
            .collect()
    }
}
