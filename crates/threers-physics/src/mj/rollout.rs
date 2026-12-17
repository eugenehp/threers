//! Batched stepping, as MuJoCo's `rollout` module does it: many states of
//! one model stepped side by side, each under its own control sequence,
//! every step's state recorded. With the `parallel` feature the batch is
//! spread over threads; the results are the same either way, each rollout
//! being a plain sequence of [`Data::step`]s.

use super::model::Model;
use super::Data;

/// One rollout's record: after each step, `qpos`, `qvel`, `act` and the
/// sensors, each step's values back to back.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Trajectory {
    pub nstep: usize,
    pub time: Vec<f64>,
    pub qpos: Vec<f64>,
    pub qvel: Vec<f64>,
    pub act: Vec<f64>,
    pub sensordata: Vec<f64>,
}

impl Trajectory {
    /// Step `k`'s `qpos`.
    pub fn qpos_at<'a>(&'a self, m: &Model, k: usize) -> &'a [f64] {
        &self.qpos[k * m.nq..(k + 1) * m.nq]
    }

    /// Step `k`'s `qvel`.
    pub fn qvel_at<'a>(&'a self, m: &Model, k: usize) -> &'a [f64] {
        &self.qvel[k * m.nv..(k + 1) * m.nv]
    }

    /// Step `k`'s sensor readings.
    pub fn sensordata_at<'a>(&'a self, m: &Model, k: usize) -> &'a [f64] {
        &self.sensordata[k * m.nsensordata..(k + 1) * m.nsensordata]
    }
}

/// Step one state `nstep` times; `ctrl` holds `nstep × nu` controls (empty
/// to leave the controls as they are; `nu` is [`Model::nu`]).
pub fn rollout_one(m: &Model, d: &mut Data, ctrl: &[f64], nstep: usize) -> Trajectory {
    let nu = m.nu;
    let mut t = Trajectory {
        nstep,
        ..Default::default()
    };
    for k in 0..nstep {
        if !ctrl.is_empty() {
            d.ctrl.copy_from_slice(&ctrl[k * nu..(k + 1) * nu]);
        }
        d.step(m);
        t.time.push(d.time);
        t.qpos.extend_from_slice(&d.qpos);
        t.qvel.extend_from_slice(&d.qvel);
        t.act.extend_from_slice(&d.act);
        t.sensordata.extend_from_slice(&d.sensordata);
    }
    t
}

/// Step every state `nstep` times (`mujoco.rollout.rollout`): `ctrl[i]`
/// is state `i`'s `nstep × nu` controls, or empty. The states are left
/// at their final step.
pub fn rollout(m: &Model, data: &mut [Data], ctrl: &[Vec<f64>], nstep: usize) -> Vec<Trajectory> {
    let none: Vec<f64> = Vec::new();
    let control = |i: usize| ctrl.get(i).unwrap_or(&none).as_slice();
    #[cfg(all(feature = "parallel", not(target_arch = "wasm32")))]
    {
        use rayon::prelude::*;
        data.par_iter_mut()
            .enumerate()
            .map(|(i, d)| rollout_one(m, d, control(i), nstep))
            .collect()
    }
    #[cfg(not(all(feature = "parallel", not(target_arch = "wasm32"))))]
    {
        data.iter_mut()
            .enumerate()
            .map(|(i, d)| rollout_one(m, d, control(i), nstep))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A batch rolls out exactly as its members step one by one.
    #[test]
    fn batch_matches_sequential() {
        let robot = threers::loaders::robot::parse_mjcf(
            r#"<mujoco><worldbody><body pos="0 0 1"><joint name="j" axis="0 1 0"/>
            <geom type="capsule" fromto="0 0 0 0.3 0 0" size="0.03"/></body></worldbody>
            <actuator><motor joint="j" ctrlrange="-1 1"/></actuator></mujoco>"#,
            &threers::loaders::robot::NoAssets,
        )
        .unwrap();
        let m = Model::compile(&robot).unwrap();
        let nstep = 50;
        let ctrl: Vec<Vec<f64>> = (0..4)
            .map(|b| (0..nstep).map(|k| ((k + b) as f64 * 0.1).sin()).collect())
            .collect();
        let mut batch: Vec<Data> = (0..4).map(|_| Data::new(&m)).collect();
        let out = rollout(&m, &mut batch, &ctrl, nstep);
        for b in 0..4 {
            let mut d = Data::new(&m);
            let one = rollout_one(&m, &mut d, &ctrl[b], nstep);
            assert_eq!(one, out[b]);
            assert_eq!(d.qpos, batch[b].qpos);
        }
    }
}
