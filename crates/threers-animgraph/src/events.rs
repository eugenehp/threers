//! Events: marks on a clip's timeline that are reported as playback passes them.
//!
//! The rule is that a mark is reported once for every time playback crosses
//! it, whatever the size of the steps playback is advanced by. A footstep at
//! 0.3 s of a 1 s loop advanced by 10 s in one step is ten footsteps, the
//! same ten that a thousand steps of 10 ms report.
//!
//! That is done by counting, not by comparing "before" and "after" times.
//! Playback position is kept in laps ("cycles"), and never wraps: 2.25 is a
//! quarter of the way round the third lap. A mark at phase e of the clip is
//! crossed at cycles e, 1 + e, 2 + e and so on, so the number of crossings in
//! the interval from c0 (not included) to c1 (included) is
//! floor(c1 - e) - floor(c0 - e). Each update ends where the next begins, so
//! over any run of updates these counts telescope to the count for the whole
//! run: nothing is reported twice and nothing is missed, by construction.

use crate::machine::StateId;
use threers_math::easing::Easing;

/// A mark on a clip, as kept by the clip's node: its phase (0 at the start
/// of the clip, 1 at its end) and the id it reports.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ClipEvent {
    pub phase: f64,
    pub id: u32,
}

/// One crossing of a mark.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Event {
    /// The id the mark was given.
    pub id: u32,
    /// The layer whose state machine was playing the clip.
    pub layer: u32,
    /// The state that was playing it.
    pub state: StateId,
    /// The mark's time in its clip, in seconds.
    pub time: f32,
    /// How much the clip counted toward the layer's pose when the mark was
    /// crossed: its weight in its blend tree times its state's share of a
    /// cross-fade. A footstep from a clip at weight 0.05 may not be worth a
    /// sound; that is for the listener to decide.
    pub weight: f32,
}

/// Where events go.
pub trait EventSink {
    /// Whether another event would be taken. When not, the events that would
    /// have followed in the same batch are counted and passed to
    /// [overflow](Self::overflow) instead of being produced one by one, so a
    /// sink that is full (or not listening) costs nothing however many
    /// crossings a long step holds.
    fn wants_more(&self) -> bool;

    /// Takes one event.
    fn emit(&mut self, event: Event);

    /// Told how many events were not offered because
    /// [wants_more](Self::wants_more) said no.
    fn overflow(&mut self, _dropped: u64) {}
}

/// A sink that listens to nothing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NoEvents;

impl EventSink for NoEvents {
    fn wants_more(&self) -> bool {
        false
    }

    fn emit(&mut self, _event: Event) {}
}

/// A queue of events with a fixed capacity, set when it is made, so that
/// filling it never allocates. Events past the capacity are counted, not
/// kept.
#[derive(Debug, Clone, PartialEq)]
pub struct EventBuffer {
    events: Vec<Event>,
    capacity: usize,
    dropped: u64,
}

impl EventBuffer {
    pub fn new(capacity: usize) -> Self {
        Self {
            events: Vec::with_capacity(capacity),
            capacity,
            dropped: 0,
        }
    }

    /// The events taken since the last [clear](Self::clear), in the order
    /// they were produced.
    pub fn events(&self) -> &[Event] {
        &self.events
    }

    /// How many events since the last clear did not fit.
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    pub fn len(&self) -> usize {
        self.events.len()
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    pub fn clear(&mut self) {
        self.events.clear();
        self.dropped = 0;
    }
}

impl EventSink for EventBuffer {
    fn wants_more(&self) -> bool {
        self.events.len() < self.capacity
    }

    fn emit(&mut self, event: Event) {
        if self.events.len() < self.capacity {
            self.events.push(event);
        } else {
            self.dropped = self.dropped.saturating_add(1);
        }
    }

    fn overflow(&mut self, dropped: u64) {
        self.dropped = self.dropped.saturating_add(dropped);
    }
}

/// What an advance of a clip is attributed to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EventTag {
    pub layer: u32,
    pub state: StateId,
    /// The share of the layer's pose the tree being advanced has.
    pub weight: f32,
}

/// How a state's share of its layer's pose changes over a span, when the
/// span is a stretch of a cross-fade.
///
/// A long update can hold a whole fade, and a mark crossed a tenth of the
/// way into it was crossed while its state had a tenth of the pose, not the
/// share the state has when the update ends. So the weight an event carries
/// is worked out for the instant of its own crossing: the clock runs evenly
/// over a span, so how far through the span the crossing is, is how far
/// between "from" and "to" the fade had got.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Ramp {
    pub curve: Easing,
    /// The fraction of the fade's time gone by at the span's two ends.
    pub from: f32,
    pub to: f32,
    /// Whether the state is the one being entered (its share is the curve)
    /// or the one being left (its share is what the curve leaves).
    pub entering: bool,
}

impl Ramp {
    /// The state's share at a point of the span, "along" running 0 to 1.
    fn share(&self, along: f64) -> f32 {
        let progress = self.from + (self.to - self.from) * along.clamp(0.0, 1.0) as f32;
        let weight = self.curve.apply(progress).clamp(0.0, 1.0);
        if self.entering {
            weight
        } else {
            1.0 - weight
        }
    }
}

/// A stretch of playback, in cycles.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Span {
    /// Where playback was.
    pub from: f64,
    /// Where it is now: not before "from".
    pub to: f64,
    /// Whether a mark exactly at "from" counts as crossed. True only for the
    /// first advance after playback starts, so that a mark at the very point
    /// of entry is reported once, and never again by the step that follows.
    pub include_from: bool,
    /// Whether the clip repeats. One that does not is crossed on its first
    /// lap only.
    pub looping: bool,
}

impl Span {
    /// The laps on which a mark at "phase" is crossed in this span: first
    /// and last, both included; "None" when it is not crossed.
    fn laps(&self, phase: f64) -> Option<(u64, u64)> {
        let first = if self.include_from {
            (self.from - phase).ceil()
        } else {
            (self.from - phase).floor() + 1.0
        }
        .max(0.0);
        let mut last = (self.to - phase).floor();
        if !self.looping {
            last = last.min(0.0);
        }
        // The casts saturate, and NaN fails the comparison.
        (last >= first).then_some((first as u64, last as u64))
    }
}

/// Reports every crossing of a clip's marks in a span, lap by lap and within
/// a lap in time order. "events" is sorted by phase. With a "ramp", each
/// event's weight is the tag's times the ramp's at the crossing.
pub(crate) fn emit_crossings<S: EventSink + ?Sized>(
    events: &[ClipEvent],
    span: Span,
    duration: f32,
    tag: EventTag,
    ramp: Option<Ramp>,
    sink: &mut S,
) {
    let length = span.to - span.from;
    let mut total = 0u64;
    let mut range: Option<(u64, u64)> = None;
    for e in events {
        if let Some((a, b)) = span.laps(e.phase) {
            total = total.saturating_add((b - a).saturating_add(1));
            range = Some(range.map_or((a, b), |(lo, hi)| (lo.min(a), hi.max(b))));
        }
    }
    let Some((lo, hi)) = range else { return };
    let mut sent = 0u64;
    for lap in lo..=hi {
        for e in events {
            let Some((a, b)) = span.laps(e.phase) else {
                continue;
            };
            if lap < a || lap > b {
                continue;
            }
            if !sink.wants_more() {
                sink.overflow(total - sent);
                return;
            }
            let weight = match ramp {
                // A span of no length (a state standing still) is all at
                // its start.
                Some(r) if length > 0.0 => {
                    tag.weight * r.share((lap as f64 + e.phase - span.from) / length)
                }
                Some(r) => tag.weight * r.share(0.0),
                None => tag.weight,
            };
            sink.emit(Event {
                id: e.id,
                layer: tag.layer,
                state: tag.state,
                time: (e.phase * duration as f64) as f32,
                weight,
            });
            sent += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(span: Span, phase: f64) -> u64 {
        span.laps(phase).map_or(0, |(a, b)| b - a + 1)
    }

    /// The count against a brute-force walk over laps.
    #[test]
    fn crossings_match_enumeration() {
        let phases = [0.0, 0.1, 0.5, 0.999, 1.0];
        let bounds = [0.0, 0.05, 0.1, 0.5, 1.0, 1.1, 2.0, 2.5, 7.25, 30.0];
        for &phase in &phases {
            for (i, &from) in bounds.iter().enumerate() {
                for &to in &bounds[i..] {
                    for include_from in [false, true] {
                        for looping in [false, true] {
                            let span = Span {
                                from,
                                to,
                                include_from,
                                looping,
                            };
                            let laps = if looping { 40 } else { 1 };
                            let brute = (0..laps)
                                .filter(|&k| {
                                    let x = k as f64 + phase;
                                    x <= to && (x > from || (include_from && x == from))
                                })
                                .count() as u64;
                            assert_eq!(count(span, phase), brute, "{span:?} phase {phase}");
                        }
                    }
                }
            }
        }
    }
}
