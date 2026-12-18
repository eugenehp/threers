//! A joint-space engine: MuJoCo's pipeline, ported.
//!
//! The rest of this crate simulates bodies in their own coordinates and
//! holds joints together with constraints. MuJoCo simulates in joint
//! coordinates — `qpos`, `qvel` — with the mass matrix from composite rigid
//! bodies, bias forces from recursive Newton-Euler, and every contact,
//! limit, equality and dry friction a soft constraint in one convex
//! problem solved at once. This module is that pipeline, function for
//! function after MuJoCo's C (`engine_core_smooth.c`, `engine_forward.c`,
//! `engine_core_constraint.c`, `engine_solver.c`, `engine_collision_*.c`,
//! `engine_sensor.c`), in double precision, so a model stepped here follows
//! MuJoCo's trajectory: `tests/parity.rs` holds it to MuJoCo's own runs.
//!
//! ```no_run
//! use threers::loaders::robot::{parse_mjcf, NoAssets};
//! use threers_physics::mj::{Data, Model};
//!
//! let robot = parse_mjcf("<mujoco>…</mujoco>", &NoAssets).unwrap();
//! let model = Model::compile(&robot).unwrap();
//! let mut data = Data::new(&model);
//! for _ in 0..500 {
//!     data.step(&model);
//! }
//! println!("{:?}", data.qpos);
//! ```

pub mod api;
pub mod collision;
pub mod constraint;
pub mod derivative;
pub mod efm;
pub mod mjb;
pub mod flex;
pub mod forward;
pub mod gjk;
pub mod history;
mod inertia;
pub mod island;
pub mod math;
pub mod mesh;
pub mod model;
pub mod rollout;
pub mod sdf;
pub mod sdf_build;
pub mod sensor;
mod setconst;
pub mod sleep;
pub mod smooth;
pub mod solver;
pub mod sparse;
pub mod spawn;

pub use constraint::Contact;
pub use model::Model;
pub use spawn::MjRobot;

use math::*;
use model::JointType;

/// The state and everything computed from it (MuJoCo's `mjData`).
#[derive(Debug, Clone)]
pub struct Data {
    pub time: f64,
    pub qpos: Vec<f64>,
    pub qvel: Vec<f64>,
    pub act: Vec<f64>,
    pub ctrl: Vec<f64>,
    pub qacc: Vec<f64>,
    pub qacc_warmstart: Vec<f64>,
    pub mocap_pos: Vec<V3>,
    pub mocap_quat: Vec<Q4>,
    /// Forces applied in joint space, and per body (force, torque) at its
    /// centre of mass, in the world frame.
    pub qfrc_applied: Vec<f64>,
    pub xfrc_applied: Vec<[f64; 6]>,
    pub eq_active: Vec<bool>,
    /// Delays' samples (`history`), and delayed sensors' current readings.
    pub history: Vec<f64>,
    /// Flexes' vertex positions, edge lengths and velocities, and edge
    /// Jacobian rows (`nv` each).
    pub flexvert_xpos: Vec<Vec<V3>>,
    /// Each flex element's box and the flex hierarchy's boxes, `[center,
    /// half-size]` (`flexelem_aabb`, `bvh_aabb_dyn`).
    pub flexelem_aabb: Vec<Vec<[f64; 6]>>,
    pub flex_bvh: Vec<Vec<[f64; 6]>>,
    pub flexedge_length: Vec<Vec<f64>>,
    /// The vertex constraint's invariants and Jacobians (two rows per
    /// vertex, `nv` wide).
    pub flexvert_length: Vec<Vec<[f64; 2]>>,
    pub flexvert_j: Vec<Vec<f64>>,
    pub flexedge_velocity: Vec<Vec<f64>>,
    pub flexedge_j: Vec<Vec<f64>>,
    /// Bad states `step` found and reset from (`mj_checkPos`, …).
    pub warnings: Vec<api::BadState>,
    pub sensor_fresh: Vec<f64>,
    /// Sleep (`engine_sleep.c`): each tree's `tree_asleep` (see
    /// [`sleep`]), whether it is awake, how many are, each body's state;
    /// and the last step's constraint islands.
    pub tree_asleep: Vec<i32>,
    pub tree_awake: Vec<bool>,
    pub ntree_awake: usize,
    pub body_awake: Vec<sleep::State>,
    pub islands: Option<island::Islands>,
    /// The implicit effective metric of this step (`efm_*`), when on.
    pub efm: Option<Box<efm::Efm>>,
    /// Equalities, dofs and joints whose rows sleep this step.
    pub(crate) sleep_skip: [Vec<bool>; 3],
    pub sensordata: Vec<f64>,
    /// Potential and kinetic energy (`energy`), and whether each is this
    /// step's (`flg_energypos`, `flg_energyvel`): worked out lazily, as
    /// MuJoCo does, so a sensor read before its stage sees the last.
    pub energy: [f64; 2],
    pub flg_energypos: bool,
    pub flg_energyvel: bool,

    pub xpos: Vec<V3>,
    pub xquat: Vec<Q4>,
    pub xmat: Vec<M3>,
    pub xipos: Vec<V3>,
    pub ximat: Vec<M3>,
    pub xanchor: Vec<V3>,
    pub xaxis: Vec<V3>,
    pub geom_xpos: Vec<V3>,
    pub geom_xmat: Vec<M3>,
    pub site_xpos: Vec<V3>,
    pub site_xmat: Vec<M3>,
    /// Cameras' frames (`cam_xpos`, `cam_xmat`).
    pub cam_xpos: Vec<V3>,
    pub cam_xmat: Vec<M3>,
    pub subtree_com: Vec<V3>,
    pub cinert: Vec<[f64; 10]>,
    pub crb: Vec<[f64; 10]>,
    pub cdof: Vec<S6>,
    pub cdof_dot: Vec<S6>,
    pub cvel: Vec<S6>,
    pub cacc: Vec<S6>,
    pub cfrc_int: Vec<S6>,
    pub cfrc_ext: Vec<S6>,
    pub subtree_linvel: Vec<V3>,
    pub subtree_angmom: Vec<V3>,
    /// The mass matrix, dense `nv × nv` (zero off MuJoCo's sparsity), and
    /// its `L'·D·L` factor: `L` in the strict lower part, `1/D` apart, and
    /// each row's columns (the dofs' ancestors, in this problem's indices).
    pub m: Vec<f64>,
    pub qld: Vec<f64>,
    pub qld_diaginv: Vec<f64>,
    pub m_rows: Vec<Vec<usize>>,
    pub ten_length: Vec<f64>,
    pub ten_velocity: Vec<f64>,
    /// Tendon Jacobians, `ntendon × nv`.
    pub ten_j: Vec<f64>,
    pub actuator_length: Vec<f64>,
    pub actuator_velocity: Vec<f64>,
    pub actuator_force: Vec<f64>,
    /// Actuator moment arms, `nu × nv`.
    pub actuator_moment: Vec<f64>,
    pub act_dot: Vec<f64>,
    pub qfrc_bias: Vec<f64>,
    pub qfrc_spring: Vec<f64>,
    pub qfrc_damper: Vec<f64>,
    pub qfrc_gravcomp: Vec<f64>,
    pub qfrc_fluid: Vec<f64>,
    pub qfrc_passive: Vec<f64>,
    pub qfrc_actuator: Vec<f64>,
    pub qfrc_smooth: Vec<f64>,
    pub qacc_smooth: Vec<f64>,
    pub qfrc_constraint: Vec<f64>,
    /// What inverse dynamics found: the force that makes `qacc`.
    pub qfrc_inverse: Vec<f64>,

    pub contacts: Vec<Contact>,
    pub ne: usize,
    pub nf: usize,
    pub nl: usize,
    pub efc_type: Vec<constraint::EfcType>,
    pub efc_id: Vec<usize>,
    /// Constraint Jacobian, `nefc × nv`.
    pub efc_j: Vec<f64>,
    /// Each row's columns as MuJoCo's sparse Jacobian holds them (its
    /// dof chain, zeros included), when the model is sparse (`nv >= 60`);
    /// empty when dense.
    pub efc_cols: Vec<Vec<usize>>,
    pub efc_pos: Vec<f64>,
    pub efc_margin: Vec<f64>,
    pub efc_frictionloss: Vec<f64>,
    pub efc_diag_approx: Vec<f64>,
    pub efc_r: Vec<f64>,
    pub efc_d: Vec<f64>,
    pub efc_kbip: Vec<[f64; 4]>,
    pub efc_vel: Vec<f64>,
    pub efc_aref: Vec<f64>,
    pub efc_b: Vec<f64>,
    pub efc_force: Vec<f64>,
    pub efc_state: Vec<constraint::EfcState>,
    pub solver_niter: usize,
}

impl Data {
    /// Fresh data at the model's pose, at rest (`mj_makeData`).
    pub fn new(m: &Model) -> Data {
        let mut d = Data::new_plain(m);
        history::reset(m, &mut d);
        sleep::reset(m, &mut d);
        d
    }

    /// The state at the model's pose, sleep arrays not yet set from the
    /// model's policies (the compiler's own scratch state).
    pub(crate) fn new_plain(m: &Model) -> Data {
        let (nb, nj, ng, ns, nv, _nactuator, nt) = (
            m.bodies.len(),
            m.joints.len(),
            m.geoms.len(),
            m.sites.len(),
            m.nv,
            m.actuators.len(),
            m.tendons.len(),
        );
        let ident = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
        let mut d = Data {
            time: 0.0,
            qpos: m.qpos0.clone(),
            qvel: vec![0.0; nv],
            act: vec![0.0; m.na],
            ctrl: vec![0.0; m.nu],
            qacc: vec![0.0; nv],
            qacc_warmstart: vec![0.0; nv],
            mocap_pos: Vec::new(),
            mocap_quat: Vec::new(),
            qfrc_applied: vec![0.0; nv],
            xfrc_applied: vec![[0.0; 6]; nb],
            eq_active: m.equalities.iter().map(|e| e.active0).collect(),
            history: Vec::new(),
            flexvert_xpos: m
                .flexes
                .iter()
                .map(|f| vec![[0.0; 3]; f.vertbody.len()])
                .collect(),
            flexelem_aabb: vec![Vec::new(); m.flexes.len()],
            flexvert_length: vec![Vec::new(); m.flexes.len()],
            flexvert_j: vec![Vec::new(); m.flexes.len()],
            flex_bvh: vec![Vec::new(); m.flexes.len()],
            flexedge_length: m.flexes.iter().map(|f| vec![0.0; f.edges.len()]).collect(),
            flexedge_velocity: m.flexes.iter().map(|f| vec![0.0; f.edges.len()]).collect(),
            flexedge_j: m
                .flexes
                .iter()
                .map(|f| vec![0.0; f.edges.len() * m.nv])
                .collect(),
            warnings: Vec::new(),
            sensor_fresh: vec![0.0; m.nsensordata],
            tree_asleep: vec![sleep::AWAKE; m.tree_dofadr.len()],
            tree_awake: vec![true; m.tree_dofadr.len()],
            ntree_awake: m.tree_dofadr.len(),
            body_awake: vec![sleep::State::Awake; nb],
            islands: None,
            sleep_skip: Default::default(),
            sensordata: vec![0.0; m.nsensordata],
            energy: [0.0; 2],
            flg_energypos: false,
            flg_energyvel: false,
            xpos: vec![[0.0; 3]; nb],
            xquat: vec![[1.0, 0.0, 0.0, 0.0]; nb],
            xmat: vec![ident; nb],
            xipos: vec![[0.0; 3]; nb],
            ximat: vec![ident; nb],
            xanchor: vec![[0.0; 3]; nj],
            xaxis: vec![[0.0; 3]; nj],
            geom_xpos: vec![[0.0; 3]; ng],
            geom_xmat: vec![ident; ng],
            site_xpos: vec![[0.0; 3]; ns],
            site_xmat: vec![ident; ns],
            cam_xpos: vec![[0.0; 3]; m.cameras.len()],
            cam_xmat: vec![ident; m.cameras.len()],
            subtree_com: vec![[0.0; 3]; nb],
            cinert: vec![[0.0; 10]; nb],
            crb: vec![[0.0; 10]; nb],
            cdof: vec![[0.0; 6]; nv],
            cdof_dot: vec![[0.0; 6]; nv],
            cvel: vec![[0.0; 6]; nb],
            cacc: vec![[0.0; 6]; nb],
            cfrc_int: vec![[0.0; 6]; nb],
            cfrc_ext: vec![[0.0; 6]; nb],
            subtree_linvel: vec![[0.0; 3]; nb],
            subtree_angmom: vec![[0.0; 3]; nb],
            m: vec![0.0; nv * nv],
            qld: vec![0.0; nv * nv],
            qld_diaginv: vec![0.0; nv],
            m_rows: m.dof_ancestors.clone(),
            ten_length: vec![0.0; nt],
            ten_velocity: vec![0.0; nt],
            ten_j: vec![0.0; nt * nv],
            actuator_length: vec![0.0; m.nout],
            actuator_velocity: vec![0.0; m.nout],
            actuator_force: vec![0.0; m.nout],
            actuator_moment: vec![0.0; m.nout * nv],
            act_dot: vec![0.0; m.na],
            qfrc_bias: vec![0.0; nv],
            qfrc_spring: vec![0.0; nv],
            qfrc_damper: vec![0.0; nv],
            qfrc_gravcomp: vec![0.0; nv],
            qfrc_fluid: vec![0.0; nv],
            qfrc_passive: vec![0.0; nv],
            qfrc_actuator: vec![0.0; nv],
            qfrc_smooth: vec![0.0; nv],
            qacc_smooth: vec![0.0; nv],
            qfrc_constraint: vec![0.0; nv],
            qfrc_inverse: vec![0.0; nv],
            contacts: Vec::new(),
            ne: 0,
            nf: 0,
            nl: 0,
            efc_type: Vec::new(),
            efc_id: Vec::new(),
            efc_j: Vec::new(),
            efc_cols: Vec::new(),
            efm: None,
            efc_pos: Vec::new(),
            efc_margin: Vec::new(),
            efc_frictionloss: Vec::new(),
            efc_diag_approx: Vec::new(),
            efc_r: Vec::new(),
            efc_d: Vec::new(),
            efc_kbip: Vec::new(),
            efc_vel: Vec::new(),
            efc_aref: Vec::new(),
            efc_b: Vec::new(),
            efc_force: Vec::new(),
            efc_state: Vec::new(),
            solver_niter: 0,
        };
        for b in &m.bodies {
            if b.mocapid.is_some() {
                d.mocap_pos.push(b.pos);
                d.mocap_quat.push(b.quat);
            }
        }
        d
    }

    /// Back to the model's pose, at rest (`mj_resetData`).
    pub fn reset(&mut self, m: &Model) {
        *self = Data::new(m);
    }

    /// To a keyframe by its index (`mj_resetDataKeyframe`); `false` if
    /// there is none.
    pub fn reset_to_keyframe(&mut self, m: &Model, k: usize) -> bool {
        // A compiled model's keyframe, as MuJoCo copies it
        // (`mj_resetDataKeyframe`).
        if let Some(key) = m.keyframes_exact.get(k) {
            self.reset(m);
            self.time = key.time;
            self.qpos[..m.nq].copy_from_slice(&key.qpos[..m.nq]);
            self.qvel[..m.nv].copy_from_slice(&key.qvel[..m.nv]);
            self.act[..m.na].copy_from_slice(&key.act[..m.na]);
            let nu = self.ctrl.len().min(key.ctrl.len());
            self.ctrl[..nu].copy_from_slice(&key.ctrl[..nu]);
            for i in 0..m.nmocap {
                self.mocap_pos[i] = [key.mpos[3 * i], key.mpos[3 * i + 1], key.mpos[3 * i + 2]];
                self.mocap_quat[i] =
                    [key.mquat[4 * i], key.mquat[4 * i + 1], key.mquat[4 * i + 2], key.mquat[4 * i + 3]];
            }
            return true;
        }
        let Some(key) = m.keyframes.get(k) else {
            return false;
        };
        self.reset(m);
        let ff = model::f;
        self.time = ff(key.time);
        for (i, x) in key.qpos.iter().enumerate().take(m.nq) {
            self.qpos[i] = ff(*x);
        }
        // MuJoCo normalizes the keyframe's quaternions when it compiles.
        for j in &m.joints {
            let a = match j.ty {
                JointType::Free => j.qposadr + 3,
                JointType::Ball => j.qposadr,
                _ => continue,
            };
            let mut q = [
                self.qpos[a],
                self.qpos[a + 1],
                self.qpos[a + 2],
                self.qpos[a + 3],
            ];
            quat_normalize(&mut q);
            self.qpos[a..a + 4].copy_from_slice(&q);
        }
        for (i, x) in key.qvel.iter().enumerate().take(m.nv) {
            self.qvel[i] = ff(*x);
        }
        for (i, x) in key.ctrl.iter().enumerate().take(self.ctrl.len()) {
            self.ctrl[i] = ff(*x);
        }
        for (i, x) in key.act.iter().enumerate().take(m.na) {
            self.act[i] = ff(*x);
        }
        for (k, p) in key.mpos.chunks_exact(3).enumerate().take(m.nmocap) {
            self.mocap_pos[k] = [ff(p[0]), ff(p[1]), ff(p[2])];
        }
        for (k, q) in key.mquat.chunks_exact(4).enumerate().take(m.nmocap) {
            self.mocap_quat[k] = [ff(q[0]), ff(q[1]), ff(q[2]), ff(q[3])];
        }
        true
    }

    /// Advance one step (`mj_step`).
    pub fn step(&mut self, m: &Model) {
        forward::step(m, self);
    }

    /// The first half of [`Data::step`] (`mj_step1`): position and
    /// velocity stages, for controls that read them.
    pub fn step1(&mut self, m: &Model) {
        forward::step1(m, self);
    }

    /// The second half (`mj_step2`): forces, accelerations, integration.
    pub fn step2(&mut self, m: &Model) {
        forward::step2(m, self);
    }

    /// Inverse dynamics (`mj_inverse`): `qfrc_inverse` from `qacc`.
    pub fn inverse(&mut self, m: &Model) {
        forward::inverse(m, self);
    }

    /// Compute everything from the state without advancing (`mj_forward`).
    pub fn forward(&mut self, m: &Model) {
        forward::forward(m, self);
    }

    /// A sensor's reading, by name.
    pub fn sensor<'a>(&'a self, m: &Model, name: &str) -> Option<&'a [f64]> {
        let s = &m.sensors[m.sensor(name)?];
        Some(&self.sensordata[s.adr..s.adr + s.dim])
    }
}

/// Integrate positions by velocities over `dt`, quaternions on the sphere
/// (`mj_integratePos`).
pub fn integrate_pos(m: &Model, qpos: &mut [f64], qvel: &[f64], dt: f64) {
    for j in &m.joints {
        let (mut p, mut v) = (j.qposadr, j.dofadr);
        match j.ty {
            JointType::Free | JointType::Ball => {
                if j.ty == JointType::Free {
                    for k in 0..3 {
                        qpos[p + k] += dt * qvel[v + k];
                    }
                    p += 3;
                    v += 3;
                }
                let mut q = [qpos[p], qpos[p + 1], qpos[p + 2], qpos[p + 3]];
                quat_integrate(&mut q, [qvel[v], qvel[v + 1], qvel[v + 2]], dt);
                qpos[p..p + 4].copy_from_slice(&q);
            }
            JointType::Hinge | JointType::Slide => qpos[p] += dt * qvel[v],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use threers::loaders::robot::{parse_mjcf, NoAssets};

    fn load(xml: &str) -> Model {
        Model::compile(&parse_mjcf(xml, &NoAssets).unwrap()).unwrap()
    }

    /// RNE with the acceleration is `M·qacc + bias`: the two ways to the
    /// mass matrix agree.
    #[test]
    fn rne_agrees_with_crb() {
        let m = load(
            r#"<mujoco><worldbody><body pos="0 0 1"><joint axis="0 1 0"/><geom size=".1" fromto="0 0 0 .3 0 0" type="capsule"/>
            <body pos=".3 0 0"><joint type="ball"/><geom type="box" size=".1 .05 .02" pos=".1 0 0"/></body></body></worldbody></mujoco>"#,
        );
        let mut d = Data::new(&m);
        d.qpos = vec![0.4, 0.9, 0.1, 0.3, 0.2];
        d.qvel = vec![0.5, -1.0, 0.3, 2.0];
        d.forward(&m);
        let bias = smooth::rne(&m, &d, false);
        for k in 0..m.nv {
            let mut dd = d.clone();
            dd.qacc = vec![0.0; m.nv];
            dd.qacc[k] = 1.0;
            let full = smooth::rne(&m, &dd, true);
            for r in 0..m.nv {
                let got = full[r] - bias[r];
                assert!(
                    (got - d.m[r * m.nv + k]).abs() < 1e-12,
                    "M[{r},{k}] {got} vs {}",
                    d.m[r * m.nv + k]
                );
            }
        }
    }

    /// A pendulum swings with the period of `I/(m g l)`'s small-angle law.
    /// `step1` then `step2` is `step`, bit for bit, under Euler.
    #[test]
    fn split_step_matches_step() {
        let xml = r#"<mujoco><worldbody><body pos="0 0 1"><joint type="hinge" axis="0 1 0" damping="0.1"/>
            <geom type="capsule" fromto="0 0 0 0.3 0 0" size="0.05"/></body>
            <body pos="0.5 0 0.3"><freejoint/><geom type="box" size="0.1 0.1 0.1"/></body>
            <geom type="plane" size="2 2 0.1"/></worldbody></mujoco>"#;
        let m = load(xml);
        let (mut a, mut b) = (Data::new(&m), Data::new(&m));
        for _ in 0..300 {
            a.step(&m);
            b.step1(&m);
            b.step2(&m);
        }
        assert_eq!(a.qpos, b.qpos);
        assert_eq!(a.qvel, b.qvel);
    }

    #[test]
    fn pendulum_period() {
        let m = load(
            r#"<mujoco><option timestep="0.0005" integrator="RK4"/><worldbody><body pos="0 0 1"><joint axis="0 1 0"/>
            <geom type="sphere" size=".01" pos="0 0 -1" mass="1"/></body></worldbody>
            <keyframe><key qpos="0.01"/></keyframe></mujoco>"#,
        );
        let mut d = Data::new(&m);
        d.reset_to_keyframe(&m, 0);
        let mut last = d.qvel[0];
        let mut crossings = Vec::new();
        while d.time < 5.0 {
            d.step(&m);
            if last < 0.0 && d.qvel[0] >= 0.0 {
                crossings.push(d.time);
            }
            last = d.qvel[0];
        }
        let period = crossings[1] - crossings[0];
        let i: f64 = 1.0 + 0.4 * 1e-4;
        let want = 2.0 * std::f64::consts::PI * (i / 9.81f64).sqrt();
        assert!((period - want).abs() < 2e-3, "{period} vs {want}");
    }
}
