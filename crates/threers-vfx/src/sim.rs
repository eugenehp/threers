//! The CPU back end: an effect, a seed and a clock.

use crate::effect::{Effect, Init};
use crate::error::{EffectError, StepError};
use crate::schedule::{Batch, SpawnClock};
use crate::step::{spawn_particle, update_particle};
use crate::store::Particles;

/// What one [`Simulation::step`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StepReport {
    /// Births that got a slot.
    pub spawned: u32,
    /// Births that found the effect full and were lost.
    pub dropped: u32,
    /// Particles that died: of age, in a kill volume or on a killing collider.
    /// Counts newborns that did not live to the end of their first frame.
    pub died: u32,
    /// Particles alive when the step ended.
    pub alive: u32,
}

/// An effect running on the CPU.
///
/// Deterministic: the particles after a sequence of steps depend only on the
/// effect, the seed and the sequence of time steps — not on the machine, the
/// thread or the time of day. Which particles are *born*, and what each is
/// born with, does not even depend on the time steps, only on their sum (see
/// [`schedule`](crate::schedule) and [`hash`](crate::hash)).
#[derive(Debug, Clone, PartialEq)]
pub struct Simulation {
    effect: Effect,
    seed: u32,
    clock: SpawnClock,
    particles: Particles,
    emitted: u64,
    dropped: u64,
    /// An age no newborn can reach alive; see [`too_old`].
    too_old: f32,
}

/// An age at which every particle of the effect is certainly dead: just
/// past the longest lifetime its init modules can give. The margin of one
/// part in a million covers `min + (max - min) * u` rounding a hair above
/// `max`.
fn too_old(effect: &Effect) -> f32 {
    let longest = effect
        .init
        .iter()
        .rev()
        .find_map(|m| match *m {
            Init::Lifetime { max, .. } => Some(max),
            _ => None,
        })
        .unwrap_or(1.0);
    longest * 1.000_001 + f32::MIN_POSITIVE
}

/// The first particle of a batch younger than `age` at the frame's end, or
/// the batch's count if none is. Ages only fall along a batch, so this is a
/// bisection.
fn first_younger(batch: &Batch, age: f32) -> u32 {
    let (mut lo, mut hi) = (0, batch.count);
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if batch.age(mid) >= age {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    lo
}

impl Simulation {
    /// An effect at time zero with no particles. The seed is 32 bits because
    /// that is the widest integer WGSL has, and the GPU kernel must be able
    /// to take the same one.
    pub fn new(effect: Effect, seed: u32) -> Result<Self, EffectError> {
        effect.validate()?;
        Ok(Self {
            too_old: too_old(&effect),
            clock: SpawnClock::new(&effect.spawn),
            particles: Particles::with_capacity(effect.capacity),
            effect,
            seed,
            emitted: 0,
            dropped: 0,
        })
    }

    pub fn effect(&self) -> &Effect {
        &self.effect
    }

    pub fn seed(&self) -> u32 {
        self.seed
    }

    /// Seconds simulated so far.
    pub fn time(&self) -> f64 {
        self.clock.time()
    }

    pub fn particles(&self) -> &Particles {
        &self.particles
    }

    /// Births so far, whether or not they found a slot.
    pub fn emitted(&self) -> u64 {
        self.emitted
    }

    /// Births so far lost to a full effect.
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    /// Back to time zero with no particles; the same seed, so the same run.
    pub fn reset(&mut self) {
        self.clock = SpawnClock::new(&self.effect.spawn);
        self.particles.clear();
        self.emitted = 0;
        self.dropped = 0;
    }

    /// Advances the effect by `dt` seconds.
    ///
    /// Living particles take one step of `dt`. Then the births that fall in
    /// the frame are made, each at its own instant, and each newborn takes
    /// one step of its own length to bring it to the frame's end — so a
    /// stream's particles are spread along their path instead of stacked at
    /// the emitter. Slots freed by this frame's deaths are reused by this
    /// frame's births.
    ///
    /// Births too old to be alive by the frame's end are counted as emitted
    /// and died without being simulated, and of the rest a frame tries at
    /// most `capacity`; any beyond that are dropped. Both only matter when
    /// one frame holds more births than the effect has slots.
    pub fn step(&mut self, dt: f32) -> Result<StepReport, StepError> {
        if !dt.is_finite() || dt < 0.0 {
            return Err(StepError::BadTimeStep(dt));
        }
        let plan = self.clock.advance(dt);
        let mut report = StepReport::default();

        for slot in 0..self.particles.high_water() {
            let Some(p) = self.particles.get(slot) else {
                continue;
            };
            let p = update_particle(&self.effect, p, dt, plan.time);
            if p.is_alive() {
                self.particles.replace(slot, &p);
            } else {
                self.particles.remove(slot);
                report.died += 1;
            }
        }

        // Every slot could be offered one birth; a frame tries no more than
        // that, so its cost is bounded by the capacity and not by a count
        // somebody typed into a burst.
        let mut budget = self.particles.capacity();
        for (spawner, batch) in plan.batches.iter().enumerate() {
            self.emitted += batch.count as u64;
            // After a long frame the oldest births have outlived any
            // lifetime the effect can give them. They are counted, not made.
            let stillborn = first_younger(batch, self.too_old);
            report.died = report.died.saturating_add(stillborn);
            for i in stillborn..batch.count {
                if self.particles.is_full() || budget == 0 {
                    let lost = batch.count - i;
                    report.dropped = report.dropped.saturating_add(lost);
                    self.dropped += lost as u64;
                    break;
                }
                budget -= 1;
                let age = batch.age(i);
                let p = spawn_particle(
                    &self.effect,
                    self.seed,
                    spawner as u32,
                    batch.first.wrapping_add(i),
                );
                let p = update_particle(&self.effect, p, age, plan.time + plan.dt - age);
                if self.particles.insert(&p).is_some() {
                    report.spawned += 1;
                } else {
                    report.died = report.died.saturating_add(1);
                }
            }
        }
        report.alive = self.particles.alive();
        Ok(report)
    }
}
