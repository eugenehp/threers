//! When particles are born: turning spawn modules and a frame's time span
//! into numbered births with exact ages.
//!
//! The naive emitter adds `rate * dt` to a counter each frame and spawns the
//! whole part, all at the frame's end. Its particles come out in clumps, one
//! clump per frame, and a fast emitter at a low frame rate draws a dotted
//! line. Here every particle has a birth *time* that does not depend on the
//! frames at all — particle `j` of a rate module is born at
//! `start + (j + 1) / rate` — and a frame simply collects the births that fall
//! inside it, each with the age it has reached by the frame's end. The
//! simulation then ages each newborn by that much, so a stream is evenly
//! spaced at any frame rate, and cutting the same span of time into
//! different frames produces the same particles.
//!
//! Time is kept in `f64`: an `f32` clock loses a sixtieth of a second's
//! resolution within days. The same [`FramePlan`] drives both back ends —
//! the CPU simulation walks it, and [`gpu::params_bytes`](crate::gpu::params_bytes)
//! packs it into the uniform buffer the compute kernel reads.

use crate::effect::Spawn;

/// The births of one spawn module in one frame: `count` particles numbered
/// from `first`, in groups of `group` that share a birth time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Batch {
    /// The number of the first particle, among all this module has made.
    pub first: u32,
    pub count: u32,
    /// How many consecutive particles share an age: 1 for a stream, the
    /// burst's size for a burst. Never 0.
    pub group: u32,
    /// The age, at the frame's end, of the first group.
    pub age0: f32,
    /// Added to the age for each later group; zero or negative, since later
    /// particles are younger.
    pub age_step: f32,
}

impl Batch {
    /// No births.
    pub const EMPTY: Self = Self {
        first: 0,
        count: 0,
        group: 1,
        age0: 0.0,
        age_step: 0.0,
    };

    /// The age at the frame's end of the batch's `i`-th particle, from 0.
    pub fn age(&self, i: u32) -> f32 {
        (self.age0 + (i / self.group) as f32 * self.age_step).max(0.0)
    }
}

/// What one frame has to do: its time span and each spawn module's births.
#[derive(Debug, Clone, PartialEq)]
pub struct FramePlan {
    /// Seconds since the effect started, at the frame's start.
    pub time: f32,
    /// The frame's length in seconds.
    pub dt: f32,
    /// One per spawn module, in the effect's order.
    pub batches: Vec<Batch>,
}

impl FramePlan {
    /// All the frame's births, saturating at `u32::MAX`.
    pub fn total(&self) -> u32 {
        self.batches
            .iter()
            .fold(0u32, |sum, b| sum.saturating_add(b.count))
    }
}

/// The spawn modules' clock: remembers the time and how far each module has
/// got.
#[derive(Debug, Clone, PartialEq)]
pub struct SpawnClock {
    spawners: Vec<Spawn>,
    time: f64,
    /// Per module: particles made so far for a rate, cycles fired for a burst.
    done: Vec<u64>,
}

impl SpawnClock {
    /// A clock at time zero. The modules are taken as valid — see
    /// [`Effect::validate`](crate::Effect::validate); invalid ones (a
    /// negative rate, a NaN) simply never spawn.
    pub fn new(spawners: &[Spawn]) -> Self {
        Self {
            spawners: spawners.to_vec(),
            time: 0.0,
            done: vec![0; spawners.len()],
        }
    }

    /// Seconds since the effect started.
    pub fn time(&self) -> f64 {
        self.time
    }

    /// Particles made so far by module `spawner`, dropped ones included.
    pub fn emitted(&self, spawner: usize) -> u64 {
        match (self.spawners.get(spawner), self.done.get(spawner)) {
            (Some(Spawn::Rate { .. }), Some(&n)) => n,
            (Some(Spawn::Burst { count, .. }), Some(&n)) => n.saturating_mul(*count as u64),
            _ => 0,
        }
    }

    /// Moves the clock on by `dt` seconds and returns the births that fall
    /// in the span just covered, its end included and its start not. A `dt`
    /// that is not a positive number moves nothing, but still collects
    /// births due exactly now — a burst at time zero fires on the first
    /// call whatever its `dt`.
    pub fn advance(&mut self, dt: f32) -> FramePlan {
        let dt = if dt.is_finite() && dt > 0.0 { dt } else { 0.0 };
        let start = self.time;
        let end = start + dt as f64;
        self.time = end;
        let batches = self
            .spawners
            .iter()
            .zip(&mut self.done)
            .map(|(s, done)| batch(s, done, end))
            .collect();
        FramePlan {
            time: start as f32,
            dt,
            batches,
        }
    }
}

/// The births of one module up to time `end` that `done` does not already
/// count; advances `done` past them.
fn batch(spawner: &Spawn, done: &mut u64, end: f64) -> Batch {
    match *spawner {
        Spawn::Rate {
            rate,
            start,
            duration,
        } => {
            let (rate, start) = (rate as f64, start as f64);
            let mut on = (end - start).max(0.0);
            if let Some(d) = duration {
                on = on.min(d as f64);
            }
            // NaN and negatives come out of the cast as 0.
            let target = (rate * on).floor() as u64;
            let count = target.saturating_sub(*done).min(u32::MAX as u64);
            if count == 0 {
                return Batch::EMPTY;
            }
            let first_birth = start + (*done + 1) as f64 / rate;
            let b = Batch {
                first: *done as u32,
                count: count as u32,
                group: 1,
                age0: (end - first_birth) as f32,
                age_step: -(1.0 / rate) as f32,
            };
            *done += count;
            b
        }
        Spawn::Burst {
            time,
            count,
            interval,
            cycles,
        } => {
            let (time, interval) = (time as f64, interval as f64);
            // Not "end < time": a NaN must fall on the side that does nothing.
            if count == 0 || end.partial_cmp(&time).is_none_or(|o| o.is_lt()) {
                return Batch::EMPTY;
            }
            let mut fired = if cycles == 1 || interval.partial_cmp(&0.0).is_none_or(|o| o.is_le()) {
                1
            } else {
                ((end - time) / interval).floor() as u64 + 1
            };
            if cycles != 0 {
                fired = fired.min(cycles as u64);
            }
            let new_cycles = fired.saturating_sub(*done);
            let particles = new_cycles.saturating_mul(count as u64).min(u32::MAX as u64);
            if particles == 0 {
                return Batch::EMPTY;
            }
            let b = Batch {
                first: done.wrapping_mul(count as u64) as u32,
                count: particles as u32,
                group: count,
                age0: (end - (time + *done as f64 * interval)) as f32,
                age_step: -interval as f32,
            };
            *done = fired;
            b
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every birth of a plan as (particle number, birth time).
    fn births(plan: &FramePlan, spawner: usize) -> Vec<(u32, f64)> {
        let b = plan.batches[spawner];
        let end = plan.time as f64 + plan.dt as f64;
        (0..b.count)
            .map(|i| (b.first + i, end - b.age(i) as f64))
            .collect()
    }

    #[test]
    fn a_stream_is_born_at_multiples_of_its_period() {
        // 7 a second for a second and a quarter, in frames of an eighth
        // (exact in binary, so the clock has no rounding of its own).
        let mut clock = SpawnClock::new(&[Spawn::Rate {
            rate: 7.0,
            start: 0.25,
            duration: None,
        }]);
        let mut all = Vec::new();
        for _ in 0..10 {
            all.extend(births(&clock.advance(0.125), 0));
        }
        // On for 1.0 s: floor(7 * 1.0) = 7 particles, at 0.25 + (j + 1) / 7.
        assert_eq!(all.len(), 7);
        for (j, &(index, t)) in all.iter().enumerate() {
            assert_eq!(index, j as u32);
            assert!(
                (t - (0.25 + (j + 1) as f64 / 7.0)).abs() < 1e-6,
                "particle {j} born at {t}"
            );
        }
        assert_eq!(clock.emitted(0), 7);
    }

    #[test]
    fn a_duration_turns_the_stream_off() {
        let mut clock = SpawnClock::new(&[Spawn::Rate {
            rate: 100.0,
            start: 1.0,
            duration: Some(0.5),
        }]);
        let total: u32 = (0..40).map(|_| clock.advance(0.125).total()).sum();
        assert_eq!(total, 50);
    }

    #[test]
    fn bursts_fire_on_time_and_stop_after_their_cycles() {
        let spawn = [Spawn::Burst {
            time: 0.5,
            count: 3,
            interval: 0.25,
            cycles: 4,
        }];
        let mut clock = SpawnClock::new(&spawn);
        let mut all = Vec::new();
        for _ in 0..16 {
            all.extend(births(&clock.advance(0.125), 0));
        }
        let expected: Vec<(u32, f64)> = (0..12).map(|i| (i, 0.5 + (i / 3) as f64 * 0.25)).collect();
        assert_eq!(all, expected);

        // One long frame over all four cycles gives the same births.
        let mut clock = SpawnClock::new(&spawn);
        assert_eq!(births(&clock.advance(2.0), 0), expected);
    }

    #[test]
    fn a_burst_at_time_zero_fires_once_on_the_first_step() {
        let mut clock = SpawnClock::new(&[Spawn::Burst {
            time: 0.0,
            count: 10,
            interval: 0.0,
            cycles: 1,
        }]);
        assert_eq!(clock.advance(0.0).total(), 10);
        assert_eq!(clock.advance(0.0).total(), 0);
        assert_eq!(clock.advance(1.0).total(), 0);
    }

    #[test]
    fn an_endless_burst_keeps_firing() {
        let mut clock = SpawnClock::new(&[Spawn::Burst {
            time: 0.0,
            count: 2,
            interval: 0.5,
            cycles: 0,
        }]);
        // Cycles at 0, 0.5, ..., 10.0: twenty-one of them.
        assert_eq!(clock.advance(10.0).total(), 42);
        assert_eq!(clock.emitted(0), 42);
    }

    #[test]
    fn unusable_modules_and_steps_spawn_nothing() {
        let mut clock = SpawnClock::new(&[
            Spawn::Rate {
                rate: f32::NAN,
                start: 0.0,
                duration: None,
            },
            Spawn::Rate {
                rate: -5.0,
                start: 0.0,
                duration: None,
            },
            Spawn::Rate {
                rate: 10.0,
                start: f32::NAN,
                duration: None,
            },
            Spawn::Burst {
                time: f32::NAN,
                count: 4,
                interval: 1.0,
                cycles: 0,
            },
        ]);
        assert_eq!(clock.advance(1.0).total(), 0);
        assert_eq!(clock.advance(f32::NAN).total(), 0);
        assert_eq!(clock.advance(-1.0).total(), 0);
        assert_eq!(clock.time(), 1.0);
    }

    #[test]
    fn an_absurd_rate_saturates_instead_of_overflowing() {
        let mut clock = SpawnClock::new(&[Spawn::Rate {
            rate: 3.0e38,
            start: 0.0,
            duration: None,
        }]);
        assert_eq!(clock.advance(1.0).total(), u32::MAX);
    }
}
