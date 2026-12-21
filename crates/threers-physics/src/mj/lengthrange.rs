//! Muscles' length ranges (`engine_lengthrange.c`): what the file does not
//! give is measured, pulling the model along each muscle's moment arm one
//! way and then the other until its length settles.

use super::math::*;
use super::model::*;
use super::{smooth, Data};
use threers::loaders::robot::{LengthRangeMode, LengthRangeOptions};

/// Every actuator's length range that has to be worked out
/// (`mjCModel::LengthRange`).
pub fn set_length_ranges(m: &mut Model, opt: &LengthRangeOptions) -> Result<(), String> {
    let wanted = |a: &Actuator| match opt.mode {
        LengthRangeMode::None => false,
        LengthRangeMode::Muscle | LengthRangeMode::MuscleUser => {
            matches!(a.gain, Gain::Muscle(_)) || matches!(a.bias, Bias::Muscle(_))
        }
        LengthRangeMode::All => true,
    };
    let todo: Vec<usize> = (0..m.actuators.len())
        .filter(|&i| {
            let a = &m.actuators[i];
            wanted(a) && !(opt.useexisting && a.lengthrange[0] < a.lengthrange[1])
        })
        .collect();
    if todo.is_empty() {
        return Ok(());
    }
    // Only joint and tendon limits and equalities hold the model.
    let saved = m.opt.clone();
    let o = &mut m.opt;
    for on in [
        &mut o.constraint,
        &mut o.equality,
        &mut o.limit,
        &mut o.clampctrl,
        &mut o.warmstart,
        &mut o.filterparent,
        &mut o.refsafe,
        &mut o.sensor,
        &mut o.eulerdamp,
        &mut o.autoreset,
        &mut o.nativeccd,
        &mut o.multiccd,
        &mut o.island,
    ] {
        *on = true;
    }
    for off in [
        &mut o.frictionloss,
        &mut o.contact,
        &mut o.spring,
        &mut o.damper,
        &mut o.gravity_on,
        &mut o.actuation,
    ] {
        *off = false;
    }
    if opt.timestep > 0.0 {
        o.timestep = opt.timestep;
    }
    let found: Result<Vec<_>, String> = todo
        .iter()
        .map(|&i| length_range(m, i, opt).map(|r| (i, r)))
        .collect();
    m.opt = saved;
    for (i, r) in found? {
        m.actuators[i].lengthrange = r;
    }
    Ok(())
}

/// One actuator's range (`mj_setLengthRange`).
fn length_range(m: &Model, index: usize, opt: &LengthRangeOptions) -> Result<[f64; 2], String> {
    if opt.uselimit {
        match m.actuators[index].trn {
            Trn::Joint(j) | Trn::JointInParent(j) if m.joints[j].limited => {
                return Ok(m.joints[j].range);
            }
            Trn::Tendon(t) if m.tendons[t].limited => return Ok(m.tendons[t].range),
            _ => {}
        }
    }
    let (mut lmin, mut lmax) = ([0.0; 2], [0.0; 2]);
    for side in 0..2 {
        let mut d = Data::new(m);
        let mut updated = false;
        while d.time < opt.inttotal {
            let len = eval(m, &mut d, index, side, opt);
            if d.time == 0.0 {
                return Err(format!(
                    "Unstable lengthrange simulation in actuator {index}"
                ));
            }
            if d.time > opt.inttotal - opt.interval {
                if len < lmin[side] || !updated {
                    lmin[side] = len;
                }
                if len > lmax[side] || !updated {
                    lmax[side] = len;
                }
                updated = true;
            }
        }
    }
    let range = [lmin[0], lmax[1]];
    let dif = range[1] - range[0];
    if dif <= 0.0 {
        return Err(format!(
            "Invalid lengthrange ({}, {}) in actuator {index}",
            range[0], range[1]
        ));
    }
    for side in 0..2 {
        if lmax[side] - lmin[side] > opt.tolrange * dif {
            return Err(format!(
                "Lengthrange computation did not converge in actuator {index}: eval ({}, {}), range ({}, {})",
                lmin[side], lmax[side], range[0], range[1]
            ));
        }
    }
    Ok(range)
}

/// One step pulling an actuator's length toward an end of its range, and
/// the length before it (`evalAct`).
fn eval(m: &Model, d: &mut Data, index: usize, side: usize, opt: &LengthRangeOptions) -> f64 {
    let nv = m.nv;
    let out = m.actuators[index].outadr;
    let slow = (-m.opt.timestep / opt.timeconst.max(0.01)).exp();
    for v in d.qvel.iter_mut() {
        *v *= slow;
    }
    d.step1(m);
    let moment = d.actuator_moment[out * nv..(out + 1) * nv].to_vec();
    let mut acc = moment.clone();
    smooth::solve_m(m, d, &mut acc);
    // The force that accelerates the model at `accel`.
    let nrm = mj_dot(&acc, &acc, nv).sqrt();
    let scale = (2.0 * side as f64 - 1.0) * opt.accel / nrm.max(MINVAL);
    for (q, x) in d.qfrc_applied.iter_mut().zip(&moment) {
        *q = x * scale;
    }
    let nrm = mj_dot(&d.qfrc_applied, &d.qfrc_applied, nv).sqrt();
    if opt.maxforce > 0.0 && nrm > opt.maxforce {
        let s = opt.maxforce / nrm.max(MINVAL);
        for q in d.qfrc_applied.iter_mut() {
            *q *= s;
        }
    }
    d.step2(m);
    d.actuator_length[out]
}
