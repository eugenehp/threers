//! Values driven by a pose: corrective shapes, and anything else that
//! should follow a joint.
//!
//! A [`PoseDriver`] is given some poses and what a set of values should be
//! at each, and gives the values for any pose between or beyond them. The
//! values are whatever they are used for: the weights of shapes sculpted to
//! fix a shoulder at those poses, a muscle's bulge, a door's opening for a
//! handle's turn. With one number for a pose and [`Kernel::Linear`] it is a
//! driven key: straight lines between the values given.
//!
//! ```
//! use threers::rigging::{Kernel, PoseDriver};
//!
//! // A bulge that is full at a right angle and half gone when straight.
//! let driver = PoseDriver::new(&[vec![0.0], vec![1.5708]], &[vec![0.5], vec![1.0]], Kernel::Linear)?;
//! assert!((driver.eval(&[0.7854])[0] - 0.75).abs() < 1e-9);
//! # Ok::<(), threers::rigging::RigError>(())
//! ```
//!
//! Between poses the values are a sum of bumps, one centred on each pose
//! (radial basis functions), sized so that the sum is exact at every pose.

use super::{fail, RigError};
use crate::math::Quaternion;

/// The shape of the bump round each pose, over the distance from it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kernel {
    /// The distance itself: straight lines between poses on one number, and
    /// the plainest blend on several. On one number the first and last
    /// values hold beyond the poses.
    Linear,
    /// A bell of this width: smooth, and each pose's values fade within a
    /// few widths of it, to nothing far from every pose.
    Gaussian(f64),
    /// `d³`: smooth through the poses, as a bent strip of wood is.
    Cubic,
}

impl Kernel {
    fn at(self, d: f64) -> f64 {
        match self {
            Kernel::Linear => d,
            Kernel::Gaussian(width) => (-(d / width) * (d / width)).exp(),
            Kernel::Cubic => d * d * d,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Measure {
    /// Straight, between lists of numbers.
    Straight,
    /// The angle between two turns, `x, y, z, w` each.
    Turn,
}

/// Values given at some poses, and found for any other.
#[derive(Debug, Clone, PartialEq)]
pub struct PoseDriver {
    pub(super) poses: Vec<Vec<f64>>,
    /// One row a pose, one column a value.
    pub(super) shares: Vec<Vec<f64>>,
    /// A constant and a slope along each number of a pose, for the kernels
    /// that need them.
    pub(super) trend: Vec<Vec<f64>>,
    pub(super) kernel: Kernel,
    pub(super) measure: Measure,
}

impl PoseDriver {
    /// From `poses`, each a list of numbers of one length (an angle; a
    /// joint's three; several joints' together), and the `values` wanted at
    /// each, each list of one length too.
    pub fn new(
        poses: &[Vec<f64>],
        values: &[Vec<f64>],
        kernel: Kernel,
    ) -> Result<PoseDriver, RigError> {
        PoseDriver::build(poses.to_vec(), values, kernel, Measure::Straight)
    }

    /// From a joint's rotations: the distance between two poses is the angle
    /// between them, so it does not matter how the turn is written down.
    /// Evaluate with [`eval_rotation`](Self::eval_rotation).
    pub fn rotations(
        poses: &[Quaternion],
        values: &[Vec<f64>],
        kernel: Kernel,
    ) -> Result<PoseDriver, RigError> {
        let poses = poses.iter().map(|q| four(*q)).collect();
        PoseDriver::build(poses, values, kernel, Measure::Turn)
    }

    fn build(
        poses: Vec<Vec<f64>>,
        values: &[Vec<f64>],
        kernel: Kernel,
        measure: Measure,
    ) -> Result<PoseDriver, RigError> {
        let n = poses.len();
        if n == 0 || values.len() != n {
            return fail("a driver needs poses, and values for each");
        }
        let (dims, outs) = (poses[0].len(), values[0].len());
        if dims == 0 || poses.iter().any(|p| p.len() != dims) {
            return fail("the poses are not all of one length");
        }
        if values.iter().any(|v| v.len() != outs) {
            return fail("the values are not all of one length");
        }
        let finite = |rows: &[Vec<f64>]| rows.iter().flatten().all(|c| c.is_finite());
        if !finite(&poses) || !finite(values) {
            return fail("a pose or a value is no number");
        }
        if let Kernel::Gaussian(w) = kernel
            && !(w > 0.0 && w.is_finite())
        {
            return fail("a bell needs a width above nothing");
        }
        // A bell stands alone. The others are only sure to give an answer
        // with a trend under them: a constant, and for the cubic a slope
        // (which turns have none of).
        let extra = match (kernel, measure) {
            (Kernel::Gaussian(_), _) => 0,
            (Kernel::Cubic, Measure::Straight) if n > dims => 1 + dims,
            _ => 1,
        };
        let mut driver = PoseDriver {
            poses,
            shares: Vec::new(),
            trend: Vec::new(),
            kernel,
            measure,
        };
        // Poses all in one line have no slope across it: then a constant alone.
        let mut solved = None;
        for extra in [extra, 1.min(extra)] {
            let size = n + extra;
            let mut m = vec![vec![0.0; size]; size];
            for i in 0..n {
                for j in 0..n {
                    m[i][j] = kernel.at(driver.apart(&driver.poses[i], &driver.poses[j]));
                }
                for k in 0..extra {
                    let p = if k == 0 { 1.0 } else { driver.poses[i][k - 1] };
                    (m[i][n + k], m[n + k][i]) = (p, p);
                }
            }
            let mut right = vec![vec![0.0; outs]; size];
            right[..n].clone_from_slice(values);
            solved = solve(m, right);
            if solved.is_some() {
                break;
            }
        }
        let Some(solved) = solved else {
            return fail("two of the poses are the same, or they cannot be told apart");
        };
        driver.trend = solved[n..].to_vec();
        driver.shares = solved[..n].to_vec();
        Ok(driver)
    }

    fn apart(&self, a: &[f64], b: &[f64]) -> f64 {
        let dot: f64 = a.iter().zip(b).map(|(a, b)| a * b).sum();
        match self.measure {
            Measure::Straight => {
                let d2: f64 = a.iter().zip(b).map(|(a, b)| (a - b) * (a - b)).sum();
                d2.sqrt()
            }
            Measure::Turn => 2.0 * dot.abs().min(1.0).acos(),
        }
    }

    /// How many numbers a pose is, and how many values come of it.
    pub fn sizes(&self) -> (usize, usize) {
        (self.poses[0].len(), self.shares[0].len())
    }

    /// The values at a pose. One with too few numbers is filled with zeros.
    pub fn eval(&self, pose: &[f64]) -> Vec<f64> {
        let mut at = pose.to_vec();
        at.resize(self.poses[0].len(), 0.0);
        let mut out = vec![0.0; self.shares[0].len()];
        for (p, row) in self.poses.iter().zip(&self.shares) {
            let k = self.kernel.at(self.apart(p, &at));
            out.iter_mut().zip(row).for_each(|(o, s)| *o += s * k);
        }
        for (k, row) in self.trend.iter().enumerate() {
            let p = if k == 0 { 1.0 } else { at[k - 1] };
            out.iter_mut().zip(row).for_each(|(o, s)| *o += s * p);
        }
        out
    }

    /// The values at a rotation, for a driver made by
    /// [`rotations`](Self::rotations).
    pub fn eval_rotation(&self, pose: Quaternion) -> Vec<f64> {
        self.eval(&four(pose))
    }
}

fn four(q: Quaternion) -> Vec<f64> {
    let q = q.normalize();
    vec![q.x as f64, q.y as f64, q.z as f64, q.w as f64]
}

/// `m x = right` for each column of `right`, or `None` if `m` has no
/// inverse.
fn solve(mut m: Vec<Vec<f64>>, mut right: Vec<Vec<f64>>) -> Option<Vec<Vec<f64>>> {
    let n = m.len();
    let size = (m.iter().flatten()).fold(0.0f64, |s, c| s.max(c.abs()));
    for c in 0..n {
        let pivot = (c..n).max_by(|&a, &b| m[a][c].abs().total_cmp(&m[b][c].abs()))?;
        if m[pivot][c].is_nan() || m[pivot][c].abs() <= 1e-11 * size.max(1e-300) {
            return None;
        }
        m.swap(c, pivot);
        right.swap(c, pivot);
        for r in 0..n {
            if r == c || m[r][c] == 0.0 {
                continue;
            }
            let f = m[r][c] / m[c][c];
            for k in c..n {
                m[r][k] -= f * m[c][k];
            }
            for k in 0..right[r].len() {
                right[r][k] -= f * right[c][k];
            }
        }
    }
    for r in 0..n {
        let d = m[r][r];
        right[r].iter_mut().for_each(|v| *v /= d);
    }
    Some(right)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Vector3;

    #[test]
    fn a_driven_key_is_straight_lines_between_its_keys() {
        let poses = [vec![0.0], vec![1.0], vec![3.0], vec![4.0]];
        let values = [
            vec![0.0, 5.0],
            vec![2.0, 5.0],
            vec![-2.0, 1.0],
            vec![0.0, 1.0],
        ];
        let driver = PoseDriver::new(&poses, &values, Kernel::Linear).unwrap();
        let lines = |x: f64| {
            let x = x.clamp(0.0, 4.0);
            let k = poses.iter().rposition(|p| p[0] <= x).unwrap().min(2);
            let t = (x - poses[k][0]) / (poses[k + 1][0] - poses[k][0]);
            [0, 1].map(|c| values[k][c] + (values[k + 1][c] - values[k][c]) * t)
        };
        for i in -40..=120 {
            let x = i as f64 * 0.05;
            let (got, want) = (driver.eval(&[x]), lines(x));
            assert!((got[0] - want[0]).abs() < 1e-9 && (got[1] - want[1]).abs() < 1e-9);
        }
        assert_eq!(driver.sizes(), (1, 2));
    }

    #[test]
    fn every_kernel_is_exact_at_its_poses() {
        let poses: Vec<Vec<f64>> = (0..9)
            .map(|i| {
                let a = i as f64;
                vec![(a * 1.3).sin(), (a * 0.7).cos() * 2.0, a * 0.25 - 1.0]
            })
            .collect();
        let values: Vec<Vec<f64>> = (0..9).map(|i| vec![(i * i) as f64, -(i as f64)]).collect();
        for kernel in [Kernel::Linear, Kernel::Gaussian(1.2), Kernel::Cubic] {
            let driver = PoseDriver::new(&poses, &values, kernel).unwrap();
            for (p, v) in poses.iter().zip(&values) {
                let got = driver.eval(p);
                assert!((got[0] - v[0]).abs() < 1e-6 && (got[1] - v[1]).abs() < 1e-6);
            }
        }
    }

    /// Values that are a plane over the poses are found again as that plane
    /// by the cubic, which has a slope to put under its bumps.
    #[test]
    fn a_cubic_finds_a_plane_again() {
        let poses: Vec<Vec<f64>> = (0..7)
            .map(|i| vec![(i as f64 * 2.1).sin(), (i as f64 * 1.7).cos()])
            .collect();
        let plane = |p: &[f64]| 3.0 - 2.0 * p[0] + 0.5 * p[1];
        let values: Vec<Vec<f64>> = poses.iter().map(|p| vec![plane(p)]).collect();
        let driver = PoseDriver::new(&poses, &values, Kernel::Cubic).unwrap();
        for at in [[0.3, -0.2], [2.0, 2.0], [-5.0, 1.0]] {
            assert!((driver.eval(&at)[0] - plane(&at)).abs() < 1e-8);
        }
    }

    #[test]
    fn a_rotation_counts_the_same_however_it_is_written() {
        let x = Vector3::new(1.0, 0.0, 0.0);
        let z = Vector3::new(0.0, 0.0, 1.0);
        let poses = [
            Quaternion::identity(),
            Quaternion::from_axis_angle(x, 1.5),
            Quaternion::from_axis_angle(z, 1.5),
        ];
        let values = [vec![0.0, 0.0], vec![1.0, 0.0], vec![0.0, 1.0]];
        for kernel in [Kernel::Gaussian(1.0), Kernel::Linear] {
            let driver = PoseDriver::rotations(&poses, &values, kernel).unwrap();
            let q = Quaternion::from_axis_angle(x, 1.5);
            let minus = Quaternion::new(-q.x, -q.y, -q.z, -q.w);
            let (a, b) = (driver.eval_rotation(q), driver.eval_rotation(minus));
            assert!((a[0] - 1.0).abs() < 1e-6 && a[1].abs() < 1e-6);
            assert!((a[0] - b[0]).abs() < 1e-12 && (a[1] - b[1]).abs() < 1e-12);
            // Part of the way to a pose, its shape is part on and the other off.
            let part = driver.eval_rotation(Quaternion::from_axis_angle(x, 0.75));
            assert!(
                part[0] > 0.2 && part[0] < 0.8 && part[1].abs() < 0.2,
                "{part:?}"
            );
        }
    }

    #[test]
    fn poses_that_cannot_be_told_apart_are_refused() {
        let twice = [vec![1.0, 2.0], vec![1.0, 2.0]];
        let values = [vec![0.0], vec![1.0]];
        assert!(PoseDriver::new(&twice, &values, Kernel::Gaussian(1.0)).is_err());
        assert!(PoseDriver::new(&twice[..1], &values, Kernel::Linear).is_err());
        assert!(PoseDriver::new(&[vec![0.0], vec![1.0, 2.0]], &values, Kernel::Linear).is_err());
        assert!(PoseDriver::new(&[vec![0.0], vec![1.0]], &values, Kernel::Gaussian(0.0)).is_err());
        // One pose alone holds its values everywhere.
        let one = PoseDriver::new(&[vec![3.0]], &[vec![7.0]], Kernel::Linear).unwrap();
        assert!((one.eval(&[-40.0])[0] - 7.0).abs() < 1e-9);
    }
}
