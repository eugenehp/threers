//! Running a state machine: advancing clocks, firing transitions, fading.
//!
//! An update is not one step but as many as there are things that happen in
//! it. If a transition's exit time falls 30 ms into a 100 ms update, the
//! source state is advanced 30 ms, the transition fires, and the remaining
//! 70 ms go into the cross-fade; if the fade ends 20 ms before the update
//! does, the last 20 ms are spent in the new state looking for the next
//! transition. So what the machine has done by a given time does not depend
//! on how that time was cut into updates, apart from the instants at which
//! parameters are read: conditions are tested with the values the
//! parameters have when the update is called.

use crate::events::{EventSink, EventTag, Ramp, Span};
use crate::machine::{Condition, Fade, FadeTime, Interruption, StateId, StateMachine};
use crate::params::Params;
use crate::pose::{lerp_slices, Transform};
use crate::root_motion::RootDelta;

/// The most transitions one update will fire. A machine can be wired so that
/// instant transitions chase each other for ever (A to B and B to A, both
/// unconditional); this is where that stops, with time moving on in
/// whichever state it had reached.
const MAX_FIRES: usize = 16;

/// A transition about to fire.
#[derive(Debug, Clone, Copy)]
struct Pick {
    transition: usize,
    /// The state it fires from.
    from: usize,
    /// Seconds until it fires.
    wait: f64,
    /// The exact value the firing state's clock has at that instant, so
    /// that rounding in "wait" cannot leave the clock a hair short of the
    /// exit time and have it found again.
    due: Option<f64>,
}

impl StateMachine {
    /// A state's playback rate in laps per second.
    fn rate(&mut self, state: usize, params: &Params) -> f64 {
        let s = &mut self.states[state];
        let speed = s.speed.value(params);
        let lap = s.tree.duration(params);
        if speed.is_finite() && speed > 0.0 && lap > 0.0 {
            speed as f64 / lap as f64
        } else {
            0.0
        }
    }

    /// How long until a transition's exit time comes round on a state's
    /// clock, and the clock's value then. "None" when it will not within
    /// "budget" seconds.
    ///
    /// Whether it will is asked of the very sum that advances the clock
    /// ("now" plus seconds times rate), not only of the quotient that gives
    /// the wait. The two can disagree by a rounding: the wait a hair over
    /// the budget while the clock, advanced by the budget, lands exactly on
    /// the exit time. Were that step taken without firing, the next update
    /// would find the exit time already behind it and wait a whole lap more.
    fn wait_for(
        &mut self,
        transition: usize,
        state: usize,
        frozen: bool,
        budget: f64,
        params: &Params,
    ) -> Option<(f64, Option<f64>)> {
        let Some(exit) = self.transitions[transition].exit_time else {
            return Some((0.0, None));
        };
        if frozen {
            // The clock it is measured on has stopped.
            return None;
        }
        let exit = exit as f64;
        let now = self.cycles[state];
        let due = if self.states[state].looping && exit <= 1.0 {
            // A point of every lap: the next lap on which it is still ahead.
            // On a state just entered, a point exactly where it starts counts.
            let lap = if self.fresh[state] {
                (now - exit).ceil()
            } else {
                (now - exit).floor() + 1.0
            };
            lap.max(0.0) + exit
        } else {
            exit
        };
        if due <= now {
            return Some((0.0, None));
        }
        let rate = self.rate(state, params);
        if rate <= 0.0 {
            return None;
        }
        let wait = (due - now) / rate;
        (wait <= budget || now + budget * rate >= due).then(|| (wait.min(budget), Some(due)))
    }

    /// The transition that fires soonest within "budget" seconds; among
    /// those firing at the same instant, the first in priority order.
    fn pick(&mut self, params: &Params, budget: f64) -> Option<Pick> {
        // The states whose transitions are live, and whether each is frozen.
        let none = (usize::MAX, false);
        let live = match self.fade {
            None => [(self.current, false), none],
            Some(f) => {
                let (source, destination) = ((f.from, f.frozen), (f.to, false));
                match self.transitions[f.transition].interruption {
                    Interruption::None => [none, none],
                    Interruption::Source => [source, none],
                    Interruption::Destination => [destination, none],
                    Interruption::SourceThenDestination => [source, destination],
                    Interruption::DestinationThenSource => [destination, source],
                }
            }
        };
        let fading = self.fade.map(|f| f.transition);
        let mut best: Option<Pick> = None;
        for (state, frozen) in live {
            if state == usize::MAX {
                continue;
            }
            for slot in 0..self.candidates[state].len() {
                let transition = self.candidates[state][slot] as usize;
                // A fade is not cut short by its own transition.
                if fading == Some(transition) {
                    continue;
                }
                if !self.transitions[transition]
                    .conditions
                    .iter()
                    .all(|c| c.holds(params))
                {
                    continue;
                }
                let Some((wait, due)) = self.wait_for(transition, state, frozen, budget, params)
                else {
                    continue;
                };
                if best.is_none_or(|b| wait < b.wait) {
                    best = Some(Pick {
                        transition,
                        from: state,
                        wait,
                        due,
                    });
                }
                if wait <= 0.0 {
                    return best;
                }
            }
        }
        best
    }

    /// Advances one state's clock over a stretch (its length in seconds and,
    /// when it ends on an exit time, the state and clock value to land on),
    /// reporting its events to "layer".
    fn advance_state<S: EventSink + ?Sized>(
        &mut self,
        state: usize,
        (seconds, land): (f64, Option<(usize, f64)>),
        params: &Params,
        layer: u32,
        ramp: Option<Ramp>,
        sink: &mut S,
    ) -> RootDelta {
        let from = self.cycles[state];
        let mut to = from + seconds * self.rate(state, params);
        if let Some((s, due)) = land
            && s == state
        {
            to = due;
        }
        let to = to.max(from);
        let s = &mut self.states[state];
        let span = Span {
            from,
            to,
            include_from: self.fresh[state],
            looping: s.looping,
        };
        let tag = EventTag {
            layer,
            state: StateId(state as u32),
            weight: 1.0,
        };
        let step = s.tree.advance_ramped(params, span, tag, ramp, sink);
        self.cycles[state] = to;
        self.fresh[state] = false;
        step
    }

    /// Advances everything that is playing by "seconds", during which no
    /// transition fires and no fade ends.
    fn step<S: EventSink + ?Sized>(
        &mut self,
        seconds: f64,
        land: Option<(usize, f64)>,
        params: &Params,
        layer: u32,
        sink: &mut S,
    ) -> RootDelta {
        let stretch = (seconds, land);
        let Some(fade) = self.fade else {
            return self.advance_state(self.current, stretch, params, layer, None, sink);
        };
        let curve = self.transitions[fade.transition].curve;
        let weight_at = |elapsed: f64| curve.apply(fade.progress_at(elapsed)).clamp(0.0, 1.0);
        let end = fade.elapsed + seconds;
        // Events carry the fade's weight at their own instants, not at the
        // end of the stretch they fall in.
        let ramp = |entering: bool| {
            Some(Ramp {
                curve,
                from: fade.progress_at(fade.elapsed),
                to: fade.progress_at(end),
                entering,
            })
        };
        let source = if fade.frozen {
            RootDelta::IDENTITY
        } else {
            self.advance_state(fade.from, stretch, params, layer, ramp(false), sink)
        };
        let destination = self.advance_state(fade.to, stretch, params, layer, ramp(true), sink);
        if let Some(f) = &mut self.fade {
            f.elapsed = end;
        }
        // The travel of a stretch of fade is the two states' travel mixed by
        // the fade's weight over that stretch: its value at the midpoint.
        source.lerp(&destination, weight_at(fade.elapsed + seconds * 0.5))
    }

    /// Starts a transition.
    fn fire(&mut self, pick: Pick, params: &mut Params) {
        let t = pick.transition;
        let target = self.landings[t];
        for c in &self.transitions[t].conditions {
            if let Condition::Trigger(id) = c {
                // Checked to be a trigger when the machine was bound.
                let _ = params.reset_trigger(*id);
            }
        }
        let seconds = match self.transitions[t].fade {
            FadeTime::Seconds(s) => s as f64,
            FadeTime::SourceLaps(laps) => {
                let rate = self.rate(pick.from, params);
                if rate > 0.0 {
                    laps as f64 / rate
                } else {
                    0.0
                }
            }
        };
        if seconds > 0.0 {
            // Fading from a state to itself, or out of a fade already under
            // way, needs something to fade from that will stay put: the pose
            // as it is at this instant.
            let frozen = self.fade.is_some() || target == pick.from;
            if frozen {
                self.blend(params);
                self.snapshot.copy_from_slice(&self.output);
            }
            self.current = pick.from;
            self.fade = Some(Fade {
                transition: t,
                from: pick.from,
                frozen,
                to: target,
                elapsed: 0.0,
                duration: seconds,
            });
        } else {
            self.current = target;
            self.fade = None;
        }
        self.cycles[target] = self.transitions[t].offset as f64;
        self.fresh[target] = true;
    }

    /// Runs the machine for "seconds". Returns the root step of the stretch.
    pub(crate) fn update<S: EventSink + ?Sized>(
        &mut self,
        seconds: f64,
        params: &mut Params,
        layer: u32,
        sink: &mut S,
    ) -> RootDelta {
        if !self.bound || self.states.is_empty() {
            return RootDelta::IDENTITY;
        }
        let mut remaining = seconds;
        let mut total = RootDelta::IDENTITY;
        let mut fired = 0;
        loop {
            let left = self.fade.map(|f| (f.duration - f.elapsed).max(0.0));
            let budget = left.map_or(remaining, |l| l.min(remaining));
            let pick = if fired < MAX_FIRES {
                self.pick(params, budget)
            } else {
                None
            };
            if let Some(pick) = pick {
                if pick.wait > 0.0 {
                    let land = pick.due.map(|due| (pick.from, due));
                    total = total.then(&self.step(pick.wait, land, params, layer, sink));
                    remaining = (remaining - pick.wait).max(0.0);
                }
                self.fire(pick, params);
                fired += 1;
                continue;
            }
            if budget > 0.0 {
                total = total.then(&self.step(budget, None, params, layer, sink));
                remaining -= budget;
            }
            if let Some(f) = self.fade
                && (left.is_some_and(|l| budget >= l) || f.elapsed >= f.duration)
            {
                // The fade ran out: the machine is in the state it entered.
                self.current = f.to;
                self.fade = None;
                continue;
            }
            if remaining <= 0.0 {
                break;
            }
        }
        total
    }

    /// Works out the machine's pose as its clocks now stand, into "output".
    pub(crate) fn blend(&mut self, params: &Params) -> &[Transform] {
        if !self.bound || self.states.is_empty() {
            return &self.output;
        }
        let sample = |machine: &mut Self, state: usize| {
            let (cycles, s) = (machine.cycles[state], &mut machine.states[state]);
            s.tree.evaluate(params, cycles, s.looping);
        };
        match self.fade {
            None => {
                sample(self, self.current);
                self.output
                    .copy_from_slice(self.states[self.current].tree.output());
            }
            Some(fade) => {
                let curve = self.transitions[fade.transition].curve;
                let weight = curve.apply(fade.progress());
                sample(self, fade.to);
                let to = self.states[fade.to].tree.output();
                if fade.frozen {
                    lerp_slices(&mut self.output, &self.snapshot, to, weight);
                } else {
                    sample(self, fade.from);
                    let from = self.states[fade.from].tree.output();
                    let to = self.states[fade.to].tree.output();
                    lerp_slices(&mut self.output, from, to, weight);
                }
            }
        }
        &self.output
    }
}
