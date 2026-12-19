//! Showing other players' entities smoothly from snapshots that arrive
//! unevenly, by showing them slightly in the past.
//!
//! Snapshots are taken at regular server times but arrive when the network
//! lets them, and some never do. Drawing the newest one as it lands makes
//! everything stutter. Instead the client keeps a few and draws the world as
//! it was a short while ago — a *playhead* moving through server time —
//! blending the two snapshots either side of it. The only question is how
//! far behind to stay: too close and the playhead keeps running off the end
//! of what has arrived; too far and everything is needlessly late.
//!
//! [`InterpolationBuffer`] answers it from what it sees. It tracks how long
//! snapshots take to arrive (as the difference between local time and the
//! snapshot's own time, so the two clocks need not agree), how much that
//! varies, and how far apart consecutive arrivals are in server time, which
//! grows with loss. The delay is the gap between snapshots plus a multiple
//! of each variation. When conditions change the delay follows, and the
//! playhead is moved to it by running a few percent fast or slow, not by
//! jumping.
//!
//! All times here are seconds as `f64`.

use std::collections::VecDeque;
use threers_math::{Quaternion, Vector3};

/// A value that can be blended with another of its kind.
pub trait Interpolate {
    /// `self` at `t = 0`, `other` at `t = 1`.
    fn interpolate(&self, other: &Self, t: f32) -> Self;
}

impl Interpolate for f32 {
    fn interpolate(&self, other: &Self, t: f32) -> Self {
        self + (other - self) * t
    }
}

impl Interpolate for f64 {
    fn interpolate(&self, other: &Self, t: f32) -> Self {
        self + (other - self) * t as f64
    }
}

impl Interpolate for Vector3 {
    fn interpolate(&self, other: &Self, t: f32) -> Self {
        self.lerp(*other, t)
    }
}

impl Interpolate for Quaternion {
    /// Along the shorter arc.
    fn interpolate(&self, other: &Self, t: f32) -> Self {
        self.slerp(*other, t)
    }
}

/// How an [`InterpolationBuffer`] chooses and follows its delay.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InterpolationConfig {
    /// The delay is never under this, in seconds.
    pub min_delay: f64,
    /// Nor over this.
    pub max_delay: f64,
    /// Mean deviations of arrival time to allow for. For delays spread
    /// evenly over a range the mean deviation is a quarter of the range and
    /// the latest arrival is two deviations after the mean, so 4 covers the
    /// latest arrival twice over.
    pub jitter_scale: f64,
    /// Mean deviations of the gap between snapshots to allow for. Loss is
    /// what makes gaps uneven; with one snapshot in ten lost, 4 is enough
    /// to ride over a single missing snapshot without running dry.
    pub gap_scale: f64,
    /// The weight of each new measurement in the running averages. A tenth
    /// means conditions are tracked over roughly the last ten snapshots.
    pub smoothing: f64,
    /// The most the playhead runs fast or slow, as a fraction of real time.
    pub max_rate: f64,
    /// Seconds over which the playhead closes a difference from where it
    /// should be, when that does not need more than `max_rate`.
    pub catch_up_time: f64,
    /// A difference beyond this many seconds is closed by jumping.
    pub snap_distance: f64,
    /// Snapshots held at most.
    pub capacity: usize,
}

impl Default for InterpolationConfig {
    fn default() -> Self {
        Self {
            min_delay: 0.0,
            max_delay: 1.0,
            jitter_scale: 4.0,
            gap_scale: 4.0,
            smoothing: 0.1,
            max_rate: 0.1,
            catch_up_time: 0.5,
            snap_distance: 1.0,
            capacity: 64,
        }
    }
}

/// The two snapshots around the playhead and how far between them it is.
#[derive(Debug, Clone, Copy)]
pub struct Bracket<'a, T> {
    pub from: &'a T,
    pub to: &'a T,
    /// 0 at `from`, 1 at `to`.
    pub t: f32,
    /// The playhead: the server time being shown.
    pub time: f64,
    /// The playhead is past the newest snapshot held, so `from` and `to`
    /// are both that snapshot and the picture is frozen until more arrive.
    pub starved: bool,
}

/// Snapshots of some state `T` by server time, and a playhead through them.
#[derive(Debug, Clone)]
pub struct InterpolationBuffer<T> {
    config: InterpolationConfig,
    /// Ascending by time.
    frames: VecDeque<(f64, T)>,
    /// The newest server time ever pushed.
    newest: Option<f64>,
    /// Running mean of local arrival time minus server time.
    offset: Option<f64>,
    /// Running mean deviation of that.
    jitter: f64,
    /// Running mean of the server-time gap between successive arrivals, and
    /// its mean deviation.
    gap: Option<f64>,
    gap_deviation: f64,
    playhead: Option<f64>,
    last_now: f64,
}

impl<T> InterpolationBuffer<T> {
    pub fn new(config: InterpolationConfig) -> Self {
        Self {
            config,
            frames: VecDeque::new(),
            newest: None,
            offset: None,
            jitter: 0.0,
            gap: None,
            gap_deviation: 0.0,
            playhead: None,
            last_now: 0.0,
        }
    }

    /// Adds the snapshot of server time `time`, received at local time
    /// `now`. One that arrives out of order is slotted into place if the
    /// playhead has not passed it; `false` if it was a repeat, too late, or
    /// not a number.
    pub fn push(&mut self, now: f64, time: f64, value: T) -> bool {
        if !now.is_finite() || !time.is_finite() {
            return false;
        }
        // A repeat of a snapshot still held says nothing new about the link.
        if self.frames.iter().any(|(t, _)| *t == time) {
            return false;
        }
        let a = self.config.smoothing.clamp(0.0, 1.0);
        let sample = now - time;
        match self.offset {
            None => self.offset = Some(sample),
            Some(mean) => {
                self.jitter += a * ((sample - mean).abs() - self.jitter);
                self.offset = Some(mean + a * (sample - mean));
            }
        }
        if let Some(newest) = self.newest
            && time > newest
        {
            let gap = time - newest;
            match self.gap {
                None => self.gap = Some(gap),
                Some(mean) => {
                    self.gap_deviation += a * ((gap - mean).abs() - self.gap_deviation);
                    self.gap = Some(mean + a * (gap - mean));
                }
            }
        }
        self.newest = Some(self.newest.map_or(time, |n| n.max(time)));

        // A snapshot older than one the playhead has already reached can
        // never be shown: there is a closer one behind the playhead already.
        if let (Some(playhead), Some((first, _))) = (self.playhead, self.frames.front())
            && *first <= playhead
            && time <= *first
        {
            return false;
        }
        let at = self.frames.partition_point(|(t, _)| *t < time);
        self.frames.insert(at, (time, value));
        while self.frames.len() > self.config.capacity.max(2) {
            self.frames.pop_front();
        }
        true
    }

    /// How far behind the newest expected snapshot the playhead aims to be,
    /// in seconds: the usual gap between snapshots, plus allowances for
    /// uneven gaps and uneven arrival.
    pub fn delay(&self) -> f64 {
        let c = &self.config;
        let wanted = self.gap.unwrap_or(0.0)
            + c.gap_scale * self.gap_deviation
            + c.jitter_scale * self.jitter;
        wanted.max(c.min_delay).min(c.max_delay.max(c.min_delay))
    }

    /// The running mean deviation of arrival times, in seconds.
    pub fn jitter(&self) -> f64 {
        self.jitter
    }

    /// The server time being shown, once there is one.
    pub fn playhead(&self) -> Option<f64> {
        self.playhead
    }

    /// Snapshots held.
    pub fn len(&self) -> usize {
        self.frames.len()
    }

    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    /// Moves the playhead to local time `now` and gives the server time it
    /// is at. It never moves backwards except to snap. A `now` that is not
    /// a number moves nothing: taken as a time it would make the playhead
    /// one too, for good.
    pub fn advance(&mut self, now: f64) -> Option<f64> {
        if !now.is_finite() {
            return self.playhead;
        }
        let target = now - self.offset? - self.delay();
        let c = &self.config;
        let next = match self.playhead {
            None => target,
            Some(playhead) => {
                let dt = (now - self.last_now).max(0.0);
                let error = target - (playhead + dt);
                if error.abs() > c.snap_distance {
                    target
                } else {
                    let rate = (error / c.catch_up_time.max(1e-6)).clamp(-c.max_rate, c.max_rate);
                    playhead + dt * (1.0 + rate).max(0.0)
                }
            }
        };
        self.playhead = Some(next);
        self.last_now = now;
        Some(next)
    }

    /// Moves the playhead to `now` and finds the snapshots around it.
    /// `None` until a snapshot has been pushed.
    pub fn bracket(&mut self, now: f64) -> Option<Bracket<'_, T>> {
        let time = self.advance(now)?;
        // Keep one snapshot at or before the playhead; older ones are done.
        while self.frames.len() > 1 && self.frames.get(1).is_some_and(|(t, _)| *t <= time) {
            self.frames.pop_front();
        }
        let (first_time, first) = self.frames.front()?;
        let Some((second_time, second)) = self.frames.get(1) else {
            return Some(Bracket {
                from: first,
                to: first,
                t: 0.0,
                time,
                starved: time > *first_time,
            });
        };
        if time <= *first_time {
            // Not yet as far as the oldest snapshot: wait at it.
            return Some(Bracket {
                from: first,
                to: first,
                t: 0.0,
                time,
                starved: false,
            });
        }
        let t = ((time - first_time) / (second_time - first_time)).clamp(0.0, 1.0);
        Some(Bracket {
            from: first,
            to: second,
            t: t as f32,
            time,
            starved: false,
        })
    }

    /// The state at the playhead for local time `now`, blended.
    pub fn sample(&mut self, now: f64) -> Option<T>
    where
        T: Interpolate,
    {
        let bracket = self.bracket(now)?;
        Some(bracket.from.interpolate(bracket.to, bracket.t))
    }
}
