//! Delayed signals (MuJoCo's `delay`, `nsample` and `interp`): an actuator
//! acting on its control from a while ago, a sensor reporting its reading
//! from a while ago. Each keeps its last samples, one per step, as MuJoCo's
//! history buffer does, and is read between them as MuJoCo reads it.

use super::SpawnedRobot;
use crate::world::World;
use std::collections::VecDeque;
use threers::loaders::robot::{ActuatorTarget, Delay, Interp};

/// The last samples of a signal of `dim` numbers.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct History {
    delay: Delay,
    dim: usize,
    samples: VecDeque<(f64, Vec<f32>)>,
}

impl History {
    /// Full of zeros, a step apart up to `now`: before the delay has passed,
    /// the signal reads 0, as MuJoCo's buffer starts.
    pub(super) fn new(delay: Delay, dim: usize, now: f64, step: f64) -> Self {
        let n = delay.samples.max(2);
        let samples = (0..n)
            .map(|i| (now - step * (n - i) as f64, vec![0.0; dim]))
            .collect();
        Self {
            delay,
            dim,
            samples,
        }
    }

    pub(super) fn push(&mut self, time: f64, value: &[f32]) {
        if self.samples.back().is_some_and(|(t, _)| *t >= time) {
            // The same step again: replace it.
            self.samples.pop_back();
        }
        self.samples.push_back((time, value.to_vec()));
        while self.samples.len() > self.delay.samples.max(2) {
            self.samples.pop_front();
        }
    }

    /// The signal `delay` before `now`: held, or between its samples.
    pub(super) fn read(&self, now: f64) -> Vec<f32> {
        let t = now - f64::from(self.delay.seconds);
        let s = &self.samples;
        let (first, last) = (&s[0], &s[s.len() - 1]);
        if t <= first.0 + 1e-12 {
            return first.1.clone();
        }
        if t >= last.0 - 1e-12 {
            return last.1.clone();
        }
        let i = s.iter().position(|(ti, _)| *ti >= t).unwrap_or(s.len() - 1);
        if (s[i].0 - t).abs() < 1e-12 {
            return s[i].1.clone();
        }
        let (lo, hi) = (&s[i - 1], &s[i]);
        let alpha = ((t - lo.0) / (hi.0 - lo.0)) as f32;
        match self.delay.interp {
            Interp::Hold => lo.1.clone(),
            Interp::Linear => (0..self.dim)
                .map(|d| lo.1[d] + alpha * (hi.1[d] - lo.1[d]))
                .collect(),
            Interp::Cubic => {
                // Hermite with finite-differenced Catmull-Rom slopes, flat at
                // the ends, as MuJoCo.
                let (a2, a3) = (alpha * alpha, alpha * alpha * alpha);
                let (h00, h10, h01, h11) = (
                    2.0 * a3 - 3.0 * a2 + 1.0,
                    a3 - 2.0 * a2 + alpha,
                    -2.0 * a3 + 3.0 * a2,
                    a3 - a2,
                );
                let dt = (hi.0 - lo.0) as f32;
                let slope = |k: usize, d: usize| -> f32 {
                    if k == 0 || k + 1 >= s.len() {
                        return 0.0;
                    }
                    (s[k + 1].1[d] - s[k - 1].1[d]) / (s[k + 1].0 - s[k - 1].0) as f32
                };
                (0..self.dim)
                    .map(|d| {
                        h00 * lo.1[d]
                            + h10 * dt * slope(i - 1, d)
                            + h01 * hi.1[d]
                            + h11 * dt * slope(i, d)
                    })
                    .collect()
            }
        }
    }
}

impl SpawnedRobot {
    /// Histories for the delayed actuators and sensors, and the controls as
    /// set.
    pub(super) fn prepare_delays(&mut self, world: &World) {
        let (now, step) = (world.time(), f64::from(world.timestep));
        self.commands = self.actuators.iter().map(|a| a.ctrl).collect();
        self.ctrl_history = self
            .actuators
            .iter()
            .map(|a| (a.spec.delay.seconds > 0.0).then(|| History::new(a.spec.delay, 1, now, step)))
            .collect();
        self.sensor_history = self
            .sensors
            .iter()
            .map(|s| {
                (s.spec.delay.seconds > 0.0)
                    .then(|| History::new(s.spec.delay, s.spec.kind.dim(), now, step))
            })
            .collect();
    }

    /// Whether an actuator's control acts late.
    pub(super) fn delayed(&self, k: usize) -> bool {
        self.ctrl_history.get(k).is_some_and(Option::is_some)
    }

    /// Record this step's controls and act on the delayed ones.
    pub(super) fn advance_delays(&mut self, world: &mut World) {
        let now = world.time();
        for k in 0..self.actuators.len() {
            let Some(h) = self.ctrl_history[k].as_mut() else {
                continue;
            };
            h.push(now, &[self.commands[k]]);
            let value = h.read(now)[0];
            if value == self.actuators[k].ctrl {
                continue;
            }
            self.actuators[k].ctrl = value;
            if self
                .actuator_tendons
                .contains_key(&self.actuators[k].spec.name)
            {
                self.apply_tendon(world, k);
            } else if let ActuatorTarget::Joint(joint) = self.actuators[k].spec.target.clone() {
                self.apply(world, &joint);
            }
        }
    }

    /// Replace each delayed sensor's reading with its reading `delay` ago.
    pub(super) fn delay_sensors(&mut self, now: f64) {
        for k in 0..self.sensors.len() {
            let Some(h) = self.sensor_history.get_mut(k).and_then(Option::as_mut) else {
                continue;
            };
            let (offset, dim) = (self.sensors[k].offset, self.sensors[k].spec.kind.dim());
            let slot = &mut self.sensordata[offset..offset + dim];
            h.push(now, slot);
            slot.copy_from_slice(&h.read(now));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn delay(seconds: f32, samples: usize, interp: Interp) -> Delay {
        Delay {
            seconds,
            samples,
            interp,
        }
    }

    #[test]
    fn reads_between_samples() {
        let mut h = History::new(delay(0.15, 10, Interp::Hold), 1, 0.0, 0.1);
        for (i, v) in [1.0, 2.0, 3.0, 4.0].into_iter().enumerate() {
            h.push(0.1 * (i + 1) as f64, &[v]);
        }
        // At 0.4, 0.15 back is 0.25: held at 0.2's value, or halfway.
        assert_eq!(h.read(0.4), [2.0]);
        let mut l = h.clone();
        l.delay.interp = Interp::Linear;
        assert!((l.read(0.4)[0] - 2.5).abs() < 1e-5);
        // Before the first push, zeros.
        let fresh = History::new(delay(0.15, 10, Interp::Hold), 2, 0.0, 0.1);
        assert_eq!(fresh.read(0.0), [0.0, 0.0]);
        // Cubic through a straight line is the line.
        let mut c = h.clone();
        c.delay.interp = Interp::Cubic;
        assert!((c.read(0.4)[0] - 2.5).abs() < 1e-4, "{:?}", c.read(0.4));
    }
}
