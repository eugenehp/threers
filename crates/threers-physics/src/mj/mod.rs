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
//! Enabled by the `mujoco` feature (off by default). The parity tests and
//! their references run in the Docker image of `parity/Dockerfile`; see
//! `parity/README.md`.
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
mod broadphase;
mod capstan;
mod ccd;
pub mod collision;
mod collision_flex;
pub mod constraint;
pub mod derivative;
pub mod efm;
mod efm_flex;
pub mod flex;
mod flex_cage;
mod flex_fcm;
pub mod flex_plastic;
pub mod forward;
mod fuse;
pub mod gjk;
pub mod history;
mod inertia;
mod ipc;
pub mod island;
mod lengthrange;
mod libccd;
pub mod math;
pub mod mesh;
pub mod mjb;
pub mod model;
pub mod nonconvex;
mod qhull;
pub mod ray;
pub mod rod;
pub mod rollout;
pub mod sdf;
pub mod sdf_build;
pub mod sensor;
mod setconst;
pub mod skin;
pub mod sleep;
pub mod smooth;
mod snh;
pub mod solver;
pub mod sparse;
pub mod spawn;
mod speculative;
mod sph;
pub mod tendon;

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
    /// What the IPC contacts of the last step pressed each vertex of all
    /// flexes with (below zero: pulled), and for how many steps it has been
    /// in or out of touch (`flexvert_lambda`, `flexvert_conage`).
    pub flexvert_lambda: Vec<f64>,
    pub flexvert_conage: Vec<i32>,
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
    /// Each flex's part of `mjData.plastic`: a twisting 1D rod's per chain
    /// edge its tangent and reference director, then each hinge's unwrapped
    /// reference twist, zero until the first step carries them; then what
    /// has yielded of a flex that yields (see [`flex_plastic`]).
    pub rod_state: Vec<Vec<f64>>,
    /// The joints' and tendons' part of `mjData.plastic`: the rests of
    /// springs that yield, at `plasticadr`.
    pub plastic: Vec<f64>,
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
    /// Equalities, dofs, joints and tendons whose rows sleep this step.
    pub(crate) sleep_skip: [Vec<bool>; 4],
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
    /// Lights' positions and directions (`light_xpos`, `light_xdir`).
    pub light_xpos: Vec<V3>,
    pub light_xdir: Vec<V3>,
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
    /// Frictional bends (`cap_beta`, `cap_weight`, `ten_Jslip`): each one's
    /// exponent, the share of the tendon past it, and how the tendon slips
    /// over it, `ncap × nv`; and each tendon's reference tension
    /// (`ten_tref`).
    pub cap_beta: Vec<f64>,
    /// The tendon of each (`cap_tendonid`).
    pub cap_tendonid: Vec<usize>,
    pub cap_weight: Vec<f64>,
    pub ten_jslip: Vec<f64>,
    pub ten_tref: Vec<f64>,
    /// Each spatial tendon's path (`wrap_xpos`, `wrap_obj`: a geom, −1 a
    /// site, −2 a pulley).
    pub ten_path: Vec<Vec<(V3, i32)>>,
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
    /// Whether the Jacobian is sparse (`mj_isSparse`).
    pub(crate) jac_sparse: bool,
    /// Each row's columns as MuJoCo's sparse Jacobian holds them (its
    /// dof chain, zeros included); empty when dense.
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
            flexvert_lambda: vec![0.0; m.flexes.iter().map(|f| f.vert0.len()).sum()],
            flexvert_conage: vec![0; m.flexes.iter().map(|f| f.vert0.len()).sum()],
            flexvert_xpos: m
                .flexes
                .iter()
                .map(|f| vec![[0.0; 3]; f.vertbody.len()])
                .collect(),
            flexelem_aabb: vec![Vec::new(); m.flexes.len()],
            flexvert_length: vec![Vec::new(); m.flexes.len()],
            flexvert_j: vec![Vec::new(); m.flexes.len()],
            flex_bvh: m
                .flexes
                .iter()
                .map(|f| vec![[0.0; 6]; f.bvh.nodeid.len()])
                .collect(),
            flexedge_length: m.flexes.iter().map(|f| vec![0.0; f.edges.len()]).collect(),
            flexedge_velocity: m.flexes.iter().map(|f| vec![0.0; f.edges.len()]).collect(),
            rod_state: m
                .flexes
                .iter()
                .map(|f| vec![0.0; flex_plastic::state_size(f)])
                .collect(),
            plastic: tendon::reset_plastic(m),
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
            light_xpos: vec![[0.0; 3]; m.lights.len()],
            light_xdir: vec![[0.0; 3]; m.lights.len()],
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
            cap_beta: vec![0.0; m.ncap],
            cap_tendonid: m
                .tendons
                .iter()
                .enumerate()
                .flat_map(|(t, ten)| std::iter::repeat_n(t, ten.capnum))
                .collect(),
            cap_weight: vec![0.0; m.ncap],
            ten_jslip: vec![0.0; m.ncap * nv],
            ten_tref: vec![0.0; nt],
            ten_path: vec![Vec::new(); nt],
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
            jac_sparse: constraint::is_sparse(m),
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
            tendon::plastic_from(m, self, &key.plastic);
            for i in 0..m.nmocap {
                self.mocap_pos[i] = [key.mpos[3 * i], key.mpos[3 * i + 1], key.mpos[3 * i + 2]];
                self.mocap_quat[i] = [
                    key.mquat[4 * i],
                    key.mquat[4 * i + 1],
                    key.mquat[4 * i + 2],
                    key.mquat[4 * i + 3],
                ];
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
        tendon::plastic_from(m, self, &key.plastic);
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

    /// Steps a model as the parity harness (`mujoco-ref`'s `mjref`) does, its
    /// controls sweeping their ranges, and compares the first coordinates with
    /// MuJoCo 4.2.1's.
    fn against_mujoco(xml: &str, steps: usize, ncon: usize, want: &[f64]) {
        let m = load(xml);
        let mut d = Data::new(&m);
        if !m.keyframes.is_empty() {
            d.reset_to_keyframe(&m, 0);
        }
        d.forward(&m);
        for _ in 0..steps {
            for a in &m.actuators {
                for (j, range) in a.ctrlranges.iter().enumerate() {
                    let k = a.ctrladr + j;
                    let w = (2.0 * std::f64::consts::PI * 0.5 * (k + 1) as f64 * d.time).sin();
                    d.ctrl[k] = match range {
                        Some([lo, hi]) => 0.5 * (lo + hi) + 0.5 * (hi - lo) * w,
                        None => w,
                    };
                }
            }
            d.step(&m);
        }
        assert_eq!(d.contacts.len(), ncon);
        for (i, (got, want)) in d.qpos.iter().zip(want).enumerate() {
            assert!((got - want).abs() < 1e-12, "qpos[{i}] {got} vs {want}");
        }
    }

    /// `<dcmotor>` inputs, controllers, inductance, LuGre, cogging, thermal and saturation.
    #[test]
    fn dc_motor_as_mujoco() {
        against_mujoco(
            r#"<mujoco><option integrator="implicit"/>
            <worldbody>
            <body pos="0 0 1"><joint name="j0" axis="0 1 0" damping=".05" armature=".01"/>
            <geom type="capsule" fromto="0 0 0 .2 0 0" size=".02" mass=".3"/></body>
            <body pos="0 0.3 1"><joint name="j1" axis="0 1 0" damping=".05" armature=".01"/>
            <geom type="capsule" fromto="0 0 0 .2 0 0" size=".02" mass=".3"/></body>
            <body pos="0 0.6 1"><joint name="j2" axis="0 1 0" damping=".05" armature=".01"/>
            <geom type="capsule" fromto="0 0 0 .2 0 0" size=".02" mass=".3"/></body>
            <body pos="0 0.8999999999999999 1"><joint name="j3" axis="0 1 0" damping=".05" armature=".01"/>
            <geom type="capsule" fromto="0 0 0 .2 0 0" size=".02" mass=".3"/></body>
            <body pos="0 1.2 1"><joint name="j4" axis="0 1 0" damping=".05" armature=".01"/>
            <geom type="capsule" fromto="0 0 0 .2 0 0" size=".02" mass=".3"/></body>
            <body pos="0 1.5 1"><joint name="j5" axis="0 1 0" damping=".05" armature=".01"/>
            <geom type="capsule" fromto="0 0 0 .2 0 0" size=".02" mass=".3"/></body>
            </worldbody>
            <actuator><dcmotor joint="j0" motorconst="2 2.1" resistance=".5"/><dcmotor joint="j1" motorconst="1" resistance="1" input="pos vel" controller="10 2 5 4 1 8"/><dcmotor joint="j2" motorconst="1" resistance="1" input="pos vel ff" inductance="0 .003" controller="10 1 5 0 1"/><dcmotor joint="j3" motorconst=".05" resistance="2" damping=".001" lugre="1e4 100 .005 .008 .1" cogging=".1 6 .3"/><dcmotor joint="j4" motorconst=".5" resistance="1" inductance=".01" thermal="10 5 .004 25 25 60" saturation=".8 3 12"/><dcmotor joint="j5" motorconst=".5" resistance="1" input="vel ff" controller="0 0 3" saturation=".5 0 0"/></actuator></mujoco>"#,
            100,
            0,
            &[
                0.03563293478528344,
                0.26319051367049434,
                0.37259373659693507,
                0.036110715380029537,
                0.3303951835742352,
                0.10009958040555965,
            ],
        );
    }

    /// The `<orientation>` servo driven by a quaternion.
    #[test]
    fn orientation_servo_as_mujoco() {
        against_mujoco(
            r#"<mujoco>
            <worldbody>
            <body pos="0 0 1"><joint name="b" type="ball" damping=".05"/>
            <geom type="box" size=".1 .15 .05" mass="1" contype="0" conaffinity="0"/><site name="s" pos=".1 0 0" euler="20 30 0"/></body><site name="w" pos="0 0 1"/>
            </worldbody>
            <actuator><orientation joint="b" kp="9" kv="1" input="quat"/></actuator></mujoco>"#,
            100,
            0,
            &[
                0.47317422780962581,
                0.42005917105784557,
                0.52811929906541022,
                0.56634481449168428,
            ],
        );
    }

    /// Tendons' `actuatorfrcrange`, under `implicit`.
    #[test]
    fn tendon_force_range_as_mujoco() {
        against_mujoco(
            r#"<mujoco><option integrator="implicit"/>
            <worldbody><site name="w0" pos="-.1 0 1.2"/>
            <body pos="0 0 1"><joint name="j1" axis="0 1 0" />
            <geom type="capsule" fromto="0 0 0 .3 0 0" size=".03" mass="1" contype="0"/><site name="s1" pos=".2 0 .05"/>
<body pos=".3 0 0"><joint name="j2" axis="0 1 .2" />
            <geom type="capsule" fromto="0 0 0 .3 0 0" size=".03" mass=".5" contype="0"/><site name="s2" pos=".25 0 .04"/></body></body>
            </worldbody>
            <tendon><spatial name="t" actuatorfrcrange="-5 7" damping=".2"><site site="w0"/><site site="s1"/><site site="s2"/></spatial><fixed name="f" actuatorfrcrange="-5 7" damping=".2"><joint joint="j1" coef="1"/><joint joint="j2" coef="-.7"/></fixed></tendon>
            <actuator><motor tendon="t" gear="20" ctrlrange="-1 1"/><position tendon="f" kp="60" kv="2"/><motor joint="j2" gear="3"/></actuator>
            <keyframe><key ctrl=".9 1.2 -.6"/></keyframe></mujoco>"#,
            100,
            0,
            &[0.80269997916830194, 0.015460173466221246],
        );
    }

    /// Muscles' force by velocity, in `implicit`'s derivative.
    #[test]
    fn muscle_implicit_as_mujoco() {
        against_mujoco(
            r#"<mujoco><option integrator="implicit"/>
            <worldbody><site name="w0" pos="-.1 0 1.2"/>
            <body pos="0 0 1"><joint name="j1" axis="0 1 0" damping=".1"/>
            <geom type="capsule" fromto="0 0 0 .3 0 0" size=".03" mass="1" contype="0"/><site name="s1" pos=".2 0 .05"/>
<body pos=".3 0 0"><joint name="j2" axis="0 1 .2" damping=".1"/>
            <geom type="capsule" fromto="0 0 0 .3 0 0" size=".03" mass=".5" contype="0"/><site name="s2" pos=".25 0 .04"/></body></body>
            </worldbody>
            <tendon><spatial name="t" ><site site="w0"/><site site="s1"/><site site="s2"/></spatial><fixed name="f" ><joint joint="j1" coef="1"/><joint joint="j2" coef="-.7"/></fixed></tendon>
            <actuator><muscle tendon="t" lengthrange=".1 .6" force="50" ctrllimited="true" ctrlrange="0 1"/><muscle joint="j2" lengthrange="-2 2" force="20"/></actuator>
            <keyframe><key ctrl=".9 .6"/></keyframe></mujoco>"#,
            100,
            0,
            &[0.6270175266283613, -2.2156359093271036],
        );
    }

    /// `fricmix`, `solmix` and elliptic friction of condim 3, 4 and 6.
    #[test]
    fn mixed_contacts_as_mujoco() {
        against_mujoco(
            r#"<mujoco><option fricmix="min" solmix="series" cone="elliptic"/><default>
            <geom solref=".01 .8" solimp=".8 .95 .002"/></default>
            <worldbody>
            <geom type="plane" size="3 3 .1" friction=".6 .01 .001"/>
<body name="a" pos="0 0 .2"><freejoint/>
            <geom type="box" size=".1 .12 .08" condim="4" friction=".5 .02 .001" mass="1"/></body>
<body name="b" pos=".05 .03 .45" euler="10 20 5"><freejoint/>
            <geom type="box" size=".1 .1 .1" condim="6" friction=".8 .03 .002" mass="2"/></body>
<body name="c" pos=".5 0 .2"><freejoint/>
            <geom type="capsule" size=".05 .1" condim="3" friction=".3" mass=".5"/></body>
<body name="arm" pos="-.6 0 .5"><joint name="j1" axis="0 1 0" range="-40 40" limited="true" frictionloss=".2" damping=".1"/>
            <geom type="capsule" fromto="0 0 0 .3 0 0" size=".03" mass="1"/>
<body pos=".3 0 0"><joint name="j2" axis="0 1 0" range="-90 90" limited="true" armature=".01"/>
            <geom type="capsule" fromto="0 0 0 .3 0 0" size=".03" mass=".5" friction=".9"/></body></body>
            </worldbody></mujoco>"#,
            200,
            4,
            &[
                0.0,
                0.0,
                0.079955781047467728,
                1.0,
                0.0,
                0.0,
                0.0,
                0.84475530488859651,
                0.36667264787730708,
                0.15225663918771906,
                -0.95786514056385219,
                -0.025110272417826911,
                0.064163090314994814,
                -0.2788313909030411,
                0.64110329607418226,
                -0.17232425784166669,
                0.054323069089305315,
                0.52584283192592574,
                0.27529740117091034,
                0.63537927316966758,
                -0.49395732229318312,
                0.69974197538462979,
                -1.3931043605924289,
            ],
        );
    }

    /// A geom's `surfacevel` under elliptic contacts.
    #[test]
    fn surface_velocity_as_mujoco() {
        against_mujoco(
            r#"<mujoco><option cone="elliptic"/>
            <worldbody>
            <geom type="box" pos="0 0 0" surfacevel=".4 .1 0 0 0 .5" size="3 3 .02" friction=".6 .01 .001"/>
<body name="a" pos="0 0 .2"><freejoint/>
            <geom type="box" size=".1 .12 .08" condim="4" friction=".5 .02 .001" mass="1"/></body>
<body name="b" pos=".05 .03 .45" euler="10 20 5"><freejoint/>
            <geom type="box" size=".1 .1 .1" condim="6" friction=".8 .03 .002" mass="2"/></body>
<body name="c" pos=".5 0 .2"><freejoint/>
            <geom type="capsule" size=".05 .1" condim="3" friction=".3" mass=".5"/></body>
<body name="arm" pos="-.6 0 .5"><joint name="j1" axis="0 1 0" range="-40 40" limited="true" frictionloss=".2" damping=".1"/>
            <geom type="capsule" fromto="0 0 0 .3 0 0" size=".03" mass="1"/>
<body pos=".3 0 0"><joint name="j2" axis="0 1 0" range="-90 90" limited="true" armature=".01"/>
            <geom type="capsule" fromto="0 0 0 .3 0 0" size=".03" mass=".5" friction=".9"/></body></body>
            </worldbody></mujoco>"#,
            200,
            6,
            &[
                0.094378582738386077,
                0.032793815675166683,
                0.099889743770474396,
                0.99748294024302564,
                4.1813306620342173e-06,
                5.9927789553479472e-06,
                0.070906867585108238,
                0.3348631852892488,
                0.1656247084216996,
                0.12628253580125937,
                0.70669325556930174,
                0.03817131491598378,
                0.70643988854087891,
                0.0083831455192822438,
                0.49144978216283175,
                -0.0063697259848335798,
                0.079946880884489771,
                0.74152929594650241,
                0.46435737004674377,
                -0.4842275785593973,
                -0.0054943879422300265,
                0.68788974605220998,
                0.40381807222549043,
            ],
        );
    }

    /// `primalnoslip` after the elliptic Newton solver, with `impratio`.
    #[test]
    fn primal_noslip_as_mujoco() {
        against_mujoco(
            r#"<mujoco><option solver="Newton" cone="elliptic" noslip_iterations="5" impratio="3"><flag primalnoslip="enable"/></option>
            <worldbody>
            <geom type="plane" size="3 3 .1" friction=".6 .01 .001"/>
<body name="a" pos="0 0 .2"><freejoint/>
            <geom type="box" size=".1 .12 .08" condim="4" friction=".5 .02 .001" mass="1"/></body>
<body name="b" pos=".05 .03 .45" euler="10 20 5"><freejoint/>
            <geom type="box" size=".1 .1 .1" condim="6" friction=".8 .03 .002" mass="2"/></body>
<body name="c" pos=".5 0 .2"><freejoint/>
            <geom type="capsule" size=".05 .1" condim="3" friction=".3" mass=".5"/></body>
<body name="arm" pos="-.6 0 .5"><joint name="j1" axis="0 1 0" range="-40 40" limited="true" frictionloss=".2" damping=".1"/>
            <geom type="capsule" fromto="0 0 0 .3 0 0" size=".03" mass="1"/>
<body pos=".3 0 0"><joint name="j2" axis="0 1 0" range="-90 90" limited="true" armature=".01"/>
            <geom type="capsule" fromto="0 0 0 .3 0 0" size=".03" mass=".5" friction=".9"/></body></body>
            </worldbody></mujoco>"#,
            200,
            7,
            &[
                0.009592073785046477,
                -1.958028667801015e-18,
                0.07977872006766,
                0.99999984488037752,
                -6.56741946965085e-18,
                0.00055699122194156165,
                -1.7070701632736689e-17,
                0.22676580297449134,
                0.12315366678656746,
                0.11297208154743341,
                0.70677154085084559,
                -0.12377952478283283,
                0.69616172595609704,
                0.022615693703389912,
                0.5,
                0.0,
                0.14963281329361461,
                1.0,
                0.0,
                0.0,
                0.0,
                0.69904883669835649,
                -0.29779232987795529,
            ],
        );
    }

    /// A mesh's `refpos`, `refquat` and `scale`.
    #[test]
    fn mesh_reference_as_mujoco() {
        against_mujoco(
            r#"<mujoco><asset><mesh name="m" vertex="0 0 0 1 0 0 0 1 0 0 0 1 1 1 .3" refpos=".2 .1 -.1" refquat="1 .3 .2 -.4" scale=".2 .3 .25"/></asset>
            <worldbody>
            <geom type="plane" size="3 3 .1"/>
            <body pos="0 0 .6"><freejoint/>
            <geom type="mesh" mesh="m"/></body>
            </worldbody></mujoco>"#,
            200,
            2,
            &[
                0.056034041683987679,
                -0.0087318248547131154,
                0.018370788232375427,
                0.94093363434208421,
                -0.013472761047183894,
                0.33729447313254135,
                -0.026359417061139617,
            ],
        );
    }

    /// Boxes, capsules and spheres on tetrahedra.
    #[test]
    fn tetrahedra_on_geoms_as_mujoco() {
        against_mujoco(
            r#"<mujoco><option solver="Newton"/>
            <worldbody>
            <flexcomp name="b" type="grid" dim="3" count="4 4 3" spacing=".1 .1 .1" pos="0 0 .3" radius=".01" mass="2"><edge equality="true"/><contact selfcollide="none" condim="3"/></flexcomp>
            <geom type="plane" size="3 3 .1"/>
            <body pos="0 0 .75"><freejoint/>
            <geom type="box" size=".08 .1 .05" mass=".4"/></body>
            <body pos=".15 .1 1" euler="20 30 10"><freejoint/>
            <geom type="capsule" size=".04 .1" mass=".3"/></body>
            <body pos="-.12 -.1 .9" euler="15 35 60"><freejoint/>
            <geom type="box" size=".06 .05 .07" mass=".3"/></body>
            <body pos="-.1 .1 1.2"><freejoint/>
            <geom type="sphere" size=".05" mass=".3"/></body>
            </worldbody></mujoco>"#,
            200,
            35,
            &[
                0.00031902613440789305,
                -0.00024171280067158564,
                -0.19278978252029255,
                -0.0014913314317629635,
                0.00084381412151497725,
                -0.19547797334120781,
                -0.0035719281841999377,
                -2.848193962554202e-05,
                -0.19863303865698509,
            ],
        );
    }

    /// An L-shaped shell's empty cells, by winding number.
    #[test]
    fn winding_cells_as_mujoco() {
        against_mujoco(
            r#"<mujoco><option solver="Newton" timestep=".0005"/>
            <worldbody>
            <geom type="plane" size="3 3 .1"/>
            <geom type="sphere" size=".06" pos=".05 .04 .1"/>
            <flexcomp name="f" type="direct" dim="2" dof="trilinear" cellcount="3 3 2" point="0 0 0 0 0.003 0.09 0.004 0.103 0.09 0 0.1 0 0.11 0 0 0.11 0.003 0.09 0.11 0.1 0.002 0.114 0.103 0.092
                0.224 0.103 0.094 0.22 0.1 0.004 0.22 0 0 0.22 0.003 0.09 0.33 0 0 0.33 0.1 0.006 0.334 0.103 0.096 0.33 0.003 0.09
                0.11 0.2 0.004 0.118 0.203 0.094 0.008 0.203 0.09 0 0.2 0 0.11 0.3 0.006 0.122 0.303 0.096 0.012 0.303 0.09 0 0.3 0
                0.118 0.106 0.182 0.11 0.006 0.18 0 0.006 0.18 0.008 0.106 0.18 0.134 0.306 0.186 0.126 0.206 0.184 0.016 0.206 0.18 0.024 0.306 0.18" element="0 1 2 0 2 3 0 4 5 0 5 1 0 3 6 0 6 4 6 7 8 6 8 9
                4 10 11 4 11 5 5 11 8 5 8 7 4 6 9 4 9 10 12 13 14 12 14 15
                9 8 14 9 14 13 10 12 15 10 15 11 11 15 14 11 14 8 10 9 13 10 13 12
                6 16 17 6 17 7 3 2 18 3 18 19 2 7 17 2 17 18 3 19 16 3 16 6
                16 20 21 16 21 17 19 18 22 19 22 23 23 22 21 23 21 20 19 23 20 19 20 16
                5 7 24 5 24 25 1 26 27 1 27 2 2 27 24 2 24 7 1 5 25 1 25 26
                26 25 24 26 24 27 17 21 28 17 28 29 18 30 31 18 31 22 22 31 28 22 28 21
                18 17 29 18 29 30 30 29 28 30 28 31" pos="0 0 .25" radius=".005" mass=".5">
            <elasticity young="2e3" poisson=".2" damping=".01" elastic2d="none"/><contact selfcollide="none"/></flexcomp>
            </worldbody></mujoco>"#,
            300,
            2,
            &[
                -0.00050192731354570524,
                -0.00036627685794800448,
                -0.083046323776147471,
                -4.9186335133227227e-05,
                8.3002740401537365e-05,
                -0.10677871059405711,
                3.2649174538638308e-05,
                6.744548319685456e-05,
                -0.10978808586538362,
            ],
        );
    }

    /// An interpolated shell against itself, by its hierarchy.
    #[test]
    fn shell_self_collision_as_mujoco() {
        against_mujoco(
            r#"<mujoco><option timestep="0.001" tolerance="1e-10" solver="CG"/><size memory="200M"/>
            <worldbody>
            <geom type="plane" size="3 3 .1"/>
            <flexcomp name="a" dim="2" dof="trilinear" mass="0.3" radius="0.003" type="box" count="7 7 5" spacing=".05 .05 .03" cellcount="4 4 3" pos="0 0 .07">
            <elasticity young="2e2" poisson="0.2" thickness="0.005" damping="0.01" elastic2d="both"/><contact selfcollide="bvh"/></flexcomp>
            <body pos="0 0 .25"><freejoint/>
            <geom type="sphere" size=".06" mass="1.5"/></body>
            </worldbody></mujoco>"#,
            150,
            100,
            &[
                0.0013533697642135135,
                0.0017145522795100243,
                -0.0044006505676327272,
                -0.0026350773264481337,
                -0.0019189072913046537,
                -0.031218664652372524,
                -0.00084336100255698342,
                -0.0031997794063083652,
                -0.089346301332586017,
            ],
        );
    }
}
