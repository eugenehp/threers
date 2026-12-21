//! Delays (`delay`, `nsample`, `interp`): actuators that act on their
//! control as it was a while ago, sensors that report what they read a
//! while ago. Each keeps a ring of timestamped samples in `Data::history`,
//! laid out as MuJoCo lays it out — `[user, cursor, times(n), values(n·dim)]`
//! — written once a step (`mj_advance`) and read, interpolated or held,
//! at `time - delay` (`mju_historyRead`).

use super::model::Model;
use super::Data;

const MINVAL: f64 = 1e-15;

fn phys(cursor: usize, n: usize, logical: usize) -> usize {
    (cursor + 1 + logical) % n
}

/// The logical index `i` with `times[i-1] < t <= times[i]`; 0 before the
/// oldest, `n` after the newest (`historyFindIndex`).
fn find(times: &[f64], n: usize, cursor: usize, t: f64) -> usize {
    if t <= times[phys(cursor, n, 0)] {
        return 0;
    }
    if t > times[phys(cursor, n, n - 1)] {
        return n;
    }
    let (mut lo, mut hi) = (0usize, n - 1);
    while hi - lo > 1 {
        let mid = (lo + hi) / 2;
        if times[phys(cursor, n, mid)] < t {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    hi
}

/// The value slot a sample at `t` goes in (`mju_historyInsert`).
pub fn insert(buf: &mut [f64], n: usize, dim: usize, t: f64) -> usize {
    let mut cursor = buf[1] as usize;
    let (head, values) = buf.split_at_mut(2 + n);
    let times = &mut head[2..];
    let i = find(times, n, cursor, t);
    if i < n {
        let p = phys(cursor, n, i);
        if (t - times[p]).abs() < MINVAL {
            return 2 + n + p * dim;
        }
    }
    if i == 0 {
        let p = phys(cursor, n, 0);
        times[p] = t;
        return 2 + n + p * dim;
    }
    if i == n {
        cursor = (cursor + 1) % n;
        head[1] = cursor as f64;
        head[2 + cursor] = t;
        return 2 + n + cursor * dim;
    }
    for j in 0..i - 1 {
        let src = phys(cursor, n, j + 1);
        let dst = phys(cursor, n, j);
        times[dst] = times[src];
        for k in 0..dim {
            values[dst * dim + k] = values[src * dim + k];
        }
    }
    let p = phys(cursor, n, i - 1);
    times[p] = t;
    2 + n + p * dim
}

/// The value at `t`: held (`interp` 0), linear (1) or a cubic spline (2)
/// between samples, the ends held (`mju_historyRead`).
pub fn read(buf: &[f64], n: usize, dim: usize, t: f64, interp: u8) -> Vec<f64> {
    let cursor = buf[1] as usize;
    let times = &buf[2..2 + n];
    let values = &buf[2 + n..];
    let at = |p: usize| values[p * dim..(p + 1) * dim].to_vec();
    let oldest = phys(cursor, n, 0);
    let newest = phys(cursor, n, n - 1);
    if t <= times[oldest] + MINVAL {
        return at(oldest);
    }
    if t >= times[newest] - MINVAL {
        return at(newest);
    }
    let i = find(times, n, cursor, t);
    let hi = phys(cursor, n, i);
    if (t - times[hi]).abs() < MINVAL {
        return at(hi);
    }
    let lo = phys(cursor, n, i - 1);
    if interp == 0 {
        return at(lo);
    }
    let dt = times[hi] - times[lo];
    let alpha = (t - times[lo]) / dt;
    let mut res = vec![0.0; dim];
    if interp == 1 {
        for k in 0..dim {
            res[k] = values[lo * dim + k] + alpha * (values[hi * dim + k] - values[lo * dim + k]);
        }
        return res;
    }
    let a2 = alpha * alpha;
    let a3 = a2 * alpha;
    let h00 = 2.0 * a3 - 3.0 * a2 + 1.0;
    let h10 = a3 - 2.0 * a2 + alpha;
    let h01 = -2.0 * a3 + 3.0 * a2;
    let h11 = a3 - a2;
    for k in 0..dim {
        let mut m_lo = 0.0;
        if i > 1 {
            let prev = phys(cursor, n, i - 2);
            m_lo = (values[hi * dim + k] - values[prev * dim + k]) / (times[hi] - times[prev]);
        }
        let mut m_hi = 0.0;
        if i < n - 1 {
            let next = phys(cursor, n, i + 1);
            m_hi = (values[next * dim + k] - values[lo * dim + k]) / (times[next] - times[lo]);
        }
        res[k] = h00 * values[lo * dim + k]
            + h10 * dt * m_lo
            + h01 * values[hi * dim + k]
            + h11 * dt * m_hi;
    }
    res
}

/// Fresh buffers (`mj_resetData`): zeros at `-n·dt … -dt`.
pub fn reset(m: &Model, d: &mut Data) {
    d.history = vec![0.0; m.nhistory];
    let dt = m.opt.timestep;
    let init = |h: &mut Vec<f64>, adr: usize, n: usize| {
        h[adr] = -dt;
        h[adr + 1] = (n - 1) as f64;
        for j in 0..n {
            h[adr + 2 + j] = -((n - j) as f64) * dt;
        }
    };
    for a in &m.actuators {
        if let Some(adr) = a.historyadr {
            init(&mut d.history, adr, a.nsample);
        }
    }
    for s in &m.sensors {
        if let Some(adr) = s.historyadr {
            init(&mut d.history, adr, s.nsample);
            // Sampled at an interval: the last reading's time, and samples a
            // period apart on the step grid.
            let [period, phase] = s.interval;
            if period > 0.0 {
                let n = s.nsample;
                let t0 = if phase == 0.0 { -period } else { phase };
                d.history[adr] = t0;
                for j in 0..n {
                    let t = t0 - (n - 1 - j) as f64 * period;
                    d.history[adr + 2 + j] = (t / dt).ceil() * dt;
                }
            }
        }
    }
    // An actuator's user slot starts at zero.
    for a in &m.actuators {
        if let Some(adr) = a.historyadr {
            d.history[adr] = 0.0;
        }
    }
}

/// This step's samples (`mj_advance`): each delayed actuator's control,
/// each delayed sensor's fresh reading.
pub fn advance(m: &Model, d: &mut Data) {
    for a in &m.actuators {
        let Some(adr) = a.historyadr else { continue };
        let n = a.nsample;
        let dim = a.ctrlnum;
        let slot = insert(&mut d.history[adr..adr + 2 + n + n * dim], n, dim, d.time);
        for k in 0..dim {
            d.history[adr + slot + k] = d.ctrl[a.ctrladr + k];
        }
    }
    for s in &m.sensors {
        let Some(adr) = s.historyadr else { continue };
        let n = s.nsample;
        let len = 2 + n + n * s.dim;
        let interval = s.interval[0];
        if interval > 0.0 {
            if d.history[adr] + interval > d.time {
                continue;
            }
            d.history[adr] += interval;
        }
        let slot = insert(&mut d.history[adr..adr + len], n, s.dim, d.time);
        let src = if s.delay > 0.0 {
            &d.sensor_fresh
        } else {
            &d.sensordata
        };
        let v = src[s.adr..s.adr + s.dim].to_vec();
        d.history[adr + slot..adr + slot + s.dim].copy_from_slice(&v);
    }
}

impl Data {
    /// What actuator `i` reads as its controls now, when delayed
    /// (`mj_readCtrl`).
    pub fn delayed_ctrl(&self, m: &Model, i: usize) -> Option<Vec<f64>> {
        let a = &m.actuators[i];
        if a.delay <= 0.0 {
            return None;
        }
        let adr = a.historyadr?;
        let (n, dim) = (a.nsample, a.ctrlnum);
        let buf = &self.history[adr..adr + 2 + n + n * dim];
        Some(read(buf, n, dim, self.time - a.delay, a.interp))
    }
}
