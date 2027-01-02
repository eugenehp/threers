use super::value::{normalized, ParamValue};
use crate::animation::{Interpolation, KeyframeTrack, TrackValues};
use crate::easing::Easing;

/// How a value goes from one key to the next.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Ease {
    /// Stays at the key's value until the next one.
    Hold,
    #[default]
    Linear,
    /// A curve through the keys with no corner at them: a cubic whose slope
    /// at each key is that between its neighbours. Like any such curve it
    /// can pass a little beyond the keys' values.
    Smooth,
    /// CSS's `cubic-bezier(x1, y1, x2, y2)`, which is also a motion
    /// designer's pair of handles: `x` is time and `y` the way to the next
    /// value, both 0 to 1 (`y` may go past, to overshoot).
    Bezier(f64, f64, f64, f64),
    /// One of the named curves.
    Curve(Easing),
}

/// What a value does before its first key, or after its last.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Extrapolate {
    /// Stays at that key's value.
    #[default]
    Hold,
    /// The keys again and again.
    Repeat,
    /// The keys, then the same backwards.
    PingPong,
    /// The keys again, each time carrying on from where the last ended: what
    /// keeps a wheel turning. Numbers, vectors and colors; other types
    /// repeat.
    Offset,
}

/// A value at a time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Key {
    /// Seconds.
    pub time: f64,
    pub value: ParamValue,
    /// How it goes from here to the next key.
    pub ease: Ease,
}

/// A parameter's keyframes, in order of time.
///
/// ```
/// use threers::params::{Ease, Extrapolate, Keys};
///
/// let k = Keys::new().key(0.0, 0.0).eased(1.0, 10.0, Ease::Hold).key(2.0, 4.0);
/// assert_eq!(k.sample(0.5), Some(5.0.into()));
/// assert_eq!(k.sample(1.9), Some(10.0.into()));
///
/// let turning = Keys::new().key(0.0, 0.0).key(1.0, 90.0).after(Extrapolate::Offset);
/// assert_eq!(turning.sample(2.5), Some(225.0.into()));
/// ```
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Keys {
    keys: Vec<Key>,
    pub before: Extrapolate,
    pub after: Extrapolate,
}

impl Keys {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a key, going linearly to the next.
    pub fn key(self, time: f64, value: impl Into<ParamValue>) -> Self {
        self.eased(time, value, Ease::Linear)
    }

    /// Adds a key, going to the next as `ease` says.
    pub fn eased(mut self, time: f64, value: impl Into<ParamValue>, ease: Ease) -> Self {
        self.insert(Key {
            time,
            value: value.into(),
            ease,
        });
        self
    }

    pub fn before(mut self, how: Extrapolate) -> Self {
        self.before = how;
        self
    }

    pub fn after(mut self, how: Extrapolate) -> Self {
        self.after = how;
        self
    }

    /// Puts a key in its place, in place of any at the same time.
    pub fn insert(&mut self, key: Key) {
        let at = self.keys.partition_point(|k| k.time < key.time);
        match self.keys.get_mut(at) {
            Some(k) if k.time == key.time => *k = key,
            _ => self.keys.insert(at, key),
        }
    }

    /// Removes the key at `index`, if there is one.
    pub fn remove(&mut self, index: usize) -> Option<Key> {
        (index < self.keys.len()).then(|| self.keys.remove(index))
    }

    pub fn keys(&self) -> &[Key] {
        &self.keys
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    /// The keys of a [`KeyframeTrack`], without its target: what a loaded
    /// clip gives one property, to drive anything with. `None` for a track
    /// with no keys.
    pub fn from_track(track: &KeyframeTrack) -> Option<Self> {
        let values: Vec<ParamValue> = match &track.values {
            TrackValues::Vector(v) => v.iter().map(|&v| v.into()).collect(),
            TrackValues::Quaternion(v) => v.iter().map(|&v| v.into()).collect(),
            TrackValues::Color(v) => v.iter().map(|&v| v.into()).collect(),
            TrackValues::Scalar(v) => v.iter().map(|&v| v.into()).collect(),
        };
        let ease = match track.interpolation {
            Interpolation::Step => Ease::Hold,
            // (a track's own cubic is linear)
            Interpolation::Linear | Interpolation::Cubic => Ease::Linear,
        };
        let mut keys = Keys::new();
        for (&time, value) in track.times.iter().zip(values) {
            keys.insert(Key {
                time: time as f64,
                value,
                ease,
            });
        }
        (!keys.is_empty()).then_some(keys)
    }

    /// Why these cannot be a parameter's, if they cannot.
    pub(crate) fn check(&self) -> Result<(), String> {
        let Some(first) = self.keys.first() else {
            return Err("there are no keys".into());
        };
        for k in &self.keys {
            if !k.time.is_finite() || !k.value.is_finite() {
                return Err(format!("the key at {} is not finite", k.time));
            }
            if k.value.kind() != first.value.kind() {
                return Err(format!(
                    "the key at {} is a {}, and the first a {}",
                    k.time,
                    k.value.kind(),
                    first.value.kind()
                ));
            }
            if let Ease::Bezier(x1, y1, x2, y2) = k.ease
                && !((0.0..=1.0).contains(&x1)
                    && (0.0..=1.0).contains(&x2)
                    && y1.is_finite()
                    && y2.is_finite())
            {
                return Err(format!(
                    "the key at {} has a Bezier handle whose time is outside 0 to 1",
                    k.time
                ));
            }
        }
        Ok(())
    }

    /// The value at `time`; `None` when there are no keys.
    pub fn sample(&self, time: f64) -> Option<ParamValue> {
        let (first, last) = (self.keys.first()?, self.keys.last()?);
        let span = last.time - first.time;
        let how = if time < first.time {
            self.before
        } else if time > last.time {
            self.after
        } else {
            return self.within(time);
        };
        if span <= 0.0 || how == Extrapolate::Hold {
            return self.within(time);
        }
        let round = ((time - first.time) / span).floor();
        let into = (time - first.time - round * span).clamp(0.0, span);
        match how {
            Extrapolate::PingPong if round.rem_euclid(2.0) == 1.0 => self.within(last.time - into),
            Extrapolate::Offset => {
                let v = self.within(first.time + into)?;
                if matches!(v, ParamValue::Bool(_) | ParamValue::Rotation(_)) {
                    return Some(v);
                }
                let (a, b) = (first.value.components(), last.value.components());
                let mut c = [0.0; 4];
                for (i, x) in v.components().iter().enumerate() {
                    c[i] = x + (b[i] - a[i]) * round;
                }
                Some(v.with_components(&c))
            }
            _ => self.within(first.time + into),
        }
    }

    /// The value at a time held to the keys' own span.
    fn within(&self, time: f64) -> Option<ParamValue> {
        // The key at or before `time`, and the one after.
        let next = self.keys.partition_point(|k| k.time <= time);
        let Some(a) = next.checked_sub(1).map(|i| &self.keys[i]) else {
            return self.keys.first().map(|k| k.value);
        };
        let Some(b) = self.keys.get(next) else {
            return Some(a.value);
        };
        let t = (time - a.time) / (b.time - a.time);
        let t = match a.ease {
            Ease::Hold => 0.0,
            Ease::Linear => t,
            Ease::Bezier(x1, y1, x2, y2) => bezier(x1, y1, x2, y2, t),
            Ease::Curve(e) => e.apply(t as f32) as f64,
            Ease::Smooth => return Some(self.smooth(next - 1, t)),
        };
        if t == 0.0 {
            return Some(a.value);
        }
        a.value.mix(&b.value, t)
    }

    /// Cubic Hermite between keys `i` and `i + 1`.
    fn smooth(&self, i: usize, t: f64) -> ParamValue {
        let a = &self.keys[i];
        if matches!(a.value, ParamValue::Bool(_)) {
            return a.value;
        }
        // Rotations as four numbers, each on the side its neighbour is on.
        let near = |k: &Key| -> [f64; 4] {
            let mut c = [0.0; 4];
            let v = k.value.components();
            c[..v.len()].copy_from_slice(v);
            if matches!(a.value, ParamValue::Rotation(_)) {
                let dot: f64 = c.iter().zip(a.value.components()).map(|(x, y)| x * y).sum();
                if dot < 0.0 {
                    c = c.map(|x| -x);
                }
            }
            c
        };
        let slope = |j: usize| -> [f64; 4] {
            let (l, r) = (
                &self.keys[j.saturating_sub(1)],
                &self.keys[(j + 1).min(self.keys.len() - 1)],
            );
            let (vl, vr) = (near(l), near(r));
            std::array::from_fn(|c| (vr[c] - vl[c]) / (r.time - l.time))
        };
        let b = &self.keys[i + 1];
        let h = b.time - a.time;
        let (p0, p1, m0, m1) = (near(a), near(b), slope(i), slope(i + 1));
        let (t2, t3) = (t * t, t * t * t);
        let c: [f64; 4] = std::array::from_fn(|c| {
            (2.0 * t3 - 3.0 * t2 + 1.0) * p0[c]
                + (t3 - 2.0 * t2 + t) * h * m0[c]
                + (3.0 * t2 - 2.0 * t3) * p1[c]
                + (t3 - t2) * h * m1[c]
        });
        match a.value {
            ParamValue::Rotation(_) => ParamValue::Rotation(normalized(c)),
            v => v.with_components(&c),
        }
    }
}

/// `y` where the curve's `x` is `t`. `x` rises throughout for handles within
/// 0 to 1, so halving finds it however steep the curve.
fn bezier(x1: f64, y1: f64, x2: f64, y2: f64, t: f64) -> f64 {
    let at = |a: f64, b: f64, s: f64| {
        let r = 1.0 - s;
        3.0 * r * r * s * a + 3.0 * r * s * s * b + s * s * s
    };
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..48 {
        let mid = 0.5 * (lo + hi);
        if at(x1, x2, mid) < t {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    at(y1, y2, 0.5 * (lo + hi))
}
