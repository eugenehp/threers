//! Curves over a particle's life: a scalar [`Curve`] and a colour
//! [`Gradient`], both piecewise linear between keys.
//!
//! Piecewise linear and nothing else, on purpose: the GPU back end unrolls a
//! curve into one comparison and one interpolation per key, and that code has
//! to compute what [`Curve::sample`] computes. An eased segment is a few more
//! keys.

use crate::error::Problem;

/// A scalar over normalised life, 0 at birth and 1 at death.
///
/// Keys are `(time, value)` in non-decreasing time. Before the first key the
/// curve holds the first value and after the last the last; two keys at the
/// same time make a step.
#[derive(Debug, Clone, PartialEq)]
pub struct Curve {
    pub keys: Vec<(f32, f32)>,
}

impl Curve {
    /// The same value throughout.
    pub fn constant(value: f32) -> Self {
        Self {
            keys: vec![(0.0, value)],
        }
    }

    /// A straight line from `from` at birth to `to` at death.
    pub fn linear(from: f32, to: f32) -> Self {
        Self {
            keys: vec![(0.0, from), (1.0, to)],
        }
    }

    /// The value at `t`. A curve with no keys is 1 everywhere, so a
    /// description that was never validated still multiplies by nothing.
    pub fn sample(&self, t: f32) -> f32 {
        let Some(&(t0, v0)) = self.keys.first() else {
            return 1.0;
        };
        if t <= t0 {
            return v0;
        }
        for w in self.keys.windows(2) {
            let ((ta, va), (tb, vb)) = (w[0], w[1]);
            if t < tb {
                return va + (vb - va) * ((t - ta) / (tb - ta));
            }
        }
        self.keys[self.keys.len() - 1].1
    }

    pub(crate) fn check(&self) -> Result<(), Problem> {
        check_keys(self.keys.iter().map(|k| (k.0, [k.1, 0.0, 0.0, 0.0])))
    }
}

/// A colour over normalised life: RGBA keys, interpolated channel by channel.
/// The same rules as [`Curve`].
#[derive(Debug, Clone, PartialEq)]
pub struct Gradient {
    pub keys: Vec<(f32, [f32; 4])>,
}

impl Gradient {
    /// The same colour throughout.
    pub fn constant(color: [f32; 4]) -> Self {
        Self {
            keys: vec![(0.0, color)],
        }
    }

    /// From `from` at birth to `to` at death.
    pub fn linear(from: [f32; 4], to: [f32; 4]) -> Self {
        Self {
            keys: vec![(0.0, from), (1.0, to)],
        }
    }

    /// The colour at `t`; opaque white for a gradient with no keys.
    pub fn sample(&self, t: f32) -> [f32; 4] {
        let Some(&(t0, c0)) = self.keys.first() else {
            return [1.0; 4];
        };
        if t <= t0 {
            return c0;
        }
        for w in self.keys.windows(2) {
            let ((ta, ca), (tb, cb)) = (w[0], w[1]);
            if t < tb {
                let u = (t - ta) / (tb - ta);
                return std::array::from_fn(|k| ca[k] + (cb[k] - ca[k]) * u);
            }
        }
        self.keys[self.keys.len() - 1].1
    }

    pub(crate) fn check(&self) -> Result<(), Problem> {
        check_keys(self.keys.iter().copied())
    }
}

fn check_keys(keys: impl Iterator<Item = (f32, [f32; 4])>) -> Result<(), Problem> {
    let mut last: Option<f32> = None;
    for (t, v) in keys {
        if !t.is_finite() || v.iter().any(|c| !c.is_finite()) {
            return Err(Problem::NonFinite);
        }
        if last.is_some_and(|l| t < l) {
            return Err(Problem::Unsorted);
        }
        last = Some(t);
    }
    if last.is_none() {
        Err(Problem::Empty)
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_curve_passes_through_its_keys_and_holds_its_ends() {
        let c = Curve {
            keys: vec![(0.25, 2.0), (0.5, 4.0), (0.75, -1.0)],
        };
        assert_eq!(c.sample(0.0), 2.0);
        assert_eq!(c.sample(0.25), 2.0);
        assert_eq!(c.sample(0.5), 4.0);
        assert_eq!(c.sample(0.75), -1.0);
        assert_eq!(c.sample(2.0), -1.0);
        // Halfway along each segment is the mean of its ends.
        assert!((c.sample(0.375) - 3.0).abs() < 1e-6);
        assert!((c.sample(0.625) - 1.5).abs() < 1e-6);
    }

    #[test]
    fn two_keys_at_one_time_are_a_step() {
        let c = Curve {
            keys: vec![(0.0, 1.0), (0.5, 1.0), (0.5, 3.0), (1.0, 3.0)],
        };
        assert_eq!(c.sample(0.4999), 1.0);
        assert_eq!(c.sample(0.5), 3.0);
        assert_eq!(c.sample(0.9), 3.0);
    }

    #[test]
    fn a_gradient_is_four_curves() {
        let g = Gradient {
            keys: vec![
                (0.0, [1.0, 0.0, 0.5, 1.0]),
                (0.5, [0.0, 1.0, 0.5, 0.5]),
                (1.0, [0.0, 0.0, 0.0, 0.0]),
            ],
        };
        for k in 0..4 {
            let c = Curve {
                keys: g.keys.iter().map(|&(t, v)| (t, v[k])).collect(),
            };
            for i in 0..=40 {
                let t = i as f32 / 40.0;
                assert_eq!(g.sample(t)[k], c.sample(t));
            }
        }
    }

    #[test]
    fn bad_keys_are_named() {
        assert_eq!(Curve { keys: vec![] }.check(), Err(Problem::Empty));
        assert_eq!(
            Curve {
                keys: vec![(0.5, 1.0), (0.2, 1.0)]
            }
            .check(),
            Err(Problem::Unsorted)
        );
        assert_eq!(
            Curve {
                keys: vec![(0.5, f32::NAN)]
            }
            .check(),
            Err(Problem::NonFinite)
        );
        assert_eq!(
            Gradient {
                keys: vec![(0.0, [0.0, f32::INFINITY, 0.0, 0.0])]
            }
            .check(),
            Err(Problem::NonFinite)
        );
        assert_eq!(Curve::linear(0.0, 1.0).check(), Ok(()));
    }
}
