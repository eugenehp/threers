//! Keys made from anything, thinned, and angles that do not jump.

use super::keys::{Ease, Key, Keys};
use super::value::ParamValue;

/// How far apart two values of one type are: the largest difference of
/// their numbers, or the angle between two rotations.
fn apart(a: &ParamValue, b: &ParamValue) -> f64 {
    match (a, b) {
        (ParamValue::Bool(a), ParamValue::Bool(b)) => f64::from(a != b),
        (ParamValue::Rotation(a), ParamValue::Rotation(b)) => {
            let dot: f64 = a.iter().zip(b).map(|(a, b)| a * b).sum();
            2.0 * dot.abs().min(1.0).acos()
        }
        _ => (a.components().iter().zip(b.components()))
            .fold(0.0, |m: f64, (a, b)| m.max((a - b).abs())),
    }
}

impl Keys {
    /// Keys read off anything that has a value at a time: an expression, a
    /// simulation, a constraint, a clip played through a rig. One key every
    /// `1 / rate` seconds from `from` to `to`, both ends included, going
    /// straight from each to the next (a yes or no holds). Samples that are
    /// `None` are left out.
    ///
    /// ```
    /// use threers::params::Keys;
    ///
    /// let swing = Keys::bake(0.0, 2.0, 30.0, |t| Some((t * 3.0).sin().into()));
    /// assert_eq!(swing.keys().len(), 61);
    /// // Most of them say nothing the others do not.
    /// assert!(swing.reduced(0.01).keys().len() < 30);
    /// ```
    pub fn bake(
        from: f64,
        to: f64,
        rate: f64,
        mut value: impl FnMut(f64) -> Option<ParamValue>,
    ) -> Keys {
        let mut keys = Keys::new();
        if !(rate > 0.0 && from.is_finite() && to.is_finite() && to >= from) {
            return keys;
        }
        let steps = (((to - from) * rate).round() as usize).min(10_000_000);
        for i in 0..=steps {
            // The last lands on `to` itself.
            let time = if i == steps {
                to
            } else {
                from + i as f64 / rate
            };
            if let Some(value) = value(time) {
                let ease = match value {
                    ParamValue::Bool(_) => Ease::Hold,
                    _ => Ease::Linear,
                };
                keys.insert(Key { time, value, ease });
            }
        }
        keys
    }

    /// These keys read off at a steady rate, eases and all, as plain keys.
    pub fn baked(&self, from: f64, to: f64, rate: f64) -> Keys {
        let mut out = Keys::bake(from, to, rate, |t| self.sample(t));
        (out.before, out.after) = (self.before, self.after);
        out
    }

    /// The fewest of these keys that, joined by straight lines, stay within
    /// `tolerance` of the curve: for keys baked from motion capture or a
    /// simulation, most of which say nothing. The first and last are kept.
    /// `tolerance` is in the value's own units, and radians for a rotation.
    ///
    /// Where the keys have eases the curve is followed between them too, so
    /// a smooth ease comes out as the few straight pieces that stay near it.
    pub fn reduced(&self, tolerance: f64) -> Keys {
        let keys = self.keys();
        if keys.len() < 3 {
            return self.clone();
        }
        // The curve, at its keys and inside whatever is not a straight line.
        let mut curve: Vec<(f64, ParamValue)> = Vec::new();
        for pair in keys.windows(2) {
            curve.push((pair[0].time, pair[0].value));
            if !matches!(pair[0].ease, Ease::Linear | Ease::Hold) {
                for i in 1..32 {
                    let t = pair[0].time + (pair[1].time - pair[0].time) * i as f64 / 32.0;
                    if let Some(v) = self.sample(t) {
                        curve.push((t, v));
                    }
                }
            }
        }
        let last = keys[keys.len() - 1];
        curve.push((last.time, last.value));
        // A held key's step cannot be drawn by a line: keep both its ends.
        let mut keep = vec![false; curve.len()];
        (keep[0], keep[curve.len() - 1]) = (true, true);
        let mut held = Vec::new();
        for (i, c) in curve.iter().enumerate() {
            let key = keys.iter().find(|k| k.time == c.0);
            let steps =
                key.is_some_and(|k| k.ease == Ease::Hold) || matches!(c.1, ParamValue::Bool(_));
            if steps {
                keep[i] = true;
                held.push(c.0);
                if i + 1 < curve.len() {
                    keep[i + 1] = true;
                }
            }
        }
        let tolerance = tolerance.max(0.0);
        let mut spans = vec![(0, curve.len() - 1)];
        while let Some((a, b)) = spans.pop() {
            if let Some(mid) = (a + 1..b).find(|&i| keep[i]) {
                spans.extend([(a, mid), (mid, b)]);
                continue;
            }
            let (ta, tb) = (curve[a].0, curve[b].0);
            let mut worst = (tolerance, None);
            for i in a + 1..b {
                let t = (curve[i].0 - ta) / (tb - ta);
                let line = curve[a].1.mix(&curve[b].1, t).unwrap_or(curve[a].1);
                let off = apart(&line, &curve[i].1);
                if off > worst.0 {
                    worst = (off, Some(i));
                }
            }
            if let Some(i) = worst.1 {
                keep[i] = true;
                spans.extend([(a, i), (i, b)]);
            }
        }
        let mut out = Keys::new();
        (out.before, out.after) = (self.before, self.after);
        let mut under: Option<Key> = None;
        for (i, &(time, value)) in curve.iter().enumerate() {
            if !keep[i] {
                continue;
            }
            let ease = if held.contains(&time) {
                Ease::Hold
            } else {
                Ease::Linear
            };
            // A held key that holds what is already held says nothing.
            let again = under.is_some_and(|u| u.ease == Ease::Hold && u.value == value);
            if again && ease == Ease::Hold && i + 1 < curve.len() {
                continue;
            }
            let key = Key { time, value, ease };
            out.insert(key);
            under = Some(key);
        }
        out
    }

    /// Keys whose values are three angles (radians, turned about x, then y,
    /// then z: three.js's default order), with each key rewritten as the
    /// same turn in the numbers nearest the key before. See
    /// [`euler_filter`]. Keys of another type come back as they are.
    pub fn euler_filtered(&self) -> Keys {
        let mut angles: Vec<[f64; 3]> = Vec::new();
        for k in self.keys() {
            match k.value {
                ParamValue::Vector(v) => angles.push(v),
                _ => return self.clone(),
            }
        }
        euler_filter(&mut angles);
        let mut out = Keys::new();
        (out.before, out.after) = (self.before, self.after);
        for (k, v) in self.keys().iter().zip(angles) {
            out.insert(Key {
                value: ParamValue::Vector(v),
                ..*k
            });
        }
        out
    }
}

/// Takes the jumps out of a run of Euler angles.
///
/// One turn can be written as many triples of angles: any of them a whole
/// turn more or less, or the other way round the middle axis. Angles read
/// off a rotation come out in one range, so a steady spin jumps from +π to
/// −π and a curve drawn through the keys swings the wrong way between
/// them. This rewrites each triple as the same turn in the numbers nearest
/// the triple before it. Radians; the flip is right for any order of axes.
///
/// ```
/// use threers::params::euler_filter;
///
/// let mut spin = [[0.0, 0.0, 3.0], [0.0, 0.0, -3.0]];
/// euler_filter(&mut spin);
/// assert!((spin[1][2] - (std::f64::consts::TAU - 3.0)).abs() < 1e-12);
/// ```
pub fn euler_filter(angles: &mut [[f64; 3]]) {
    use std::f64::consts::{PI, TAU};
    let near = |a: f64, to: f64| a + ((to - a) / TAU).round() * TAU;
    for i in 1..angles.len() {
        let (was, now) = (angles[i - 1], angles[i]);
        let plain = [0, 1, 2].map(|k| near(now[k], was[k]));
        let other = [now[0] + PI, PI - now[1], now[2] + PI];
        let other = [0, 1, 2].map(|k| near(other[k], was[k]));
        let far = |c: &[f64; 3]| (0..3).map(|k| (c[k] - was[k]).abs()).sum::<f64>();
        angles[i] = if far(&other) < far(&plain) {
            other
        } else {
            plain
        };
    }
}
