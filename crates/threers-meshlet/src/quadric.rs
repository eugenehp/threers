//! The error quadric of Garland and Heckbert.

use crate::v3::{dot, P3};

/// The sum of weighted squared distances to a set of planes, as the
/// quadratic form `pᵀAp + 2b·p + c`. `a` holds the upper triangle of `A`
/// (xx, xy, xz, yy, yz, zz); `w` is the total weight, which is an area, so
/// `eval(p) / w` is a mean squared distance in world units.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Quadric {
    a: [f64; 6],
    b: [f64; 3],
    c: f64,
    pub w: f64,
}

impl Quadric {
    /// `weight` times the squared distance to the plane through `point` with
    /// unit normal `n`.
    pub fn plane(n: P3, point: P3, weight: f64) -> Self {
        let d = -dot(n, point);
        Self {
            a: [
                weight * n[0] * n[0],
                weight * n[0] * n[1],
                weight * n[0] * n[2],
                weight * n[1] * n[1],
                weight * n[1] * n[2],
                weight * n[2] * n[2],
            ],
            b: [weight * n[0] * d, weight * n[1] * d, weight * n[2] * d],
            c: weight * d * d,
            w: weight,
        }
    }

    pub fn add(&mut self, o: &Self) {
        for i in 0..6 {
            self.a[i] += o.a[i];
        }
        for i in 0..3 {
            self.b[i] += o.b[i];
        }
        self.c += o.c;
        self.w += o.w;
    }

    /// The form's value at `p`. It is a sum of squares, so anything below
    /// zero is rounding and is returned as zero.
    pub fn eval(&self, p: P3) -> f64 {
        let [x, y, z] = p;
        let a = &self.a;
        let v = a[0] * x * x
            + a[3] * y * y
            + a[5] * z * z
            + 2.0 * (a[1] * x * y + a[2] * x * z + a[4] * y * z)
            + 2.0 * dot(self.b, p)
            + self.c;
        v.max(0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::v3::normalize;

    /// A quadric is supposed to be the weighted sum of squared plane
    /// distances; compute that sum directly and compare.
    #[test]
    fn equals_the_sum_of_squared_plane_distances() {
        let planes = [
            (normalize([1.0, 2.0, -0.5]), [0.3, -1.0, 2.0], 1.5),
            (normalize([-0.2, 0.1, 1.0]), [4.0, 0.5, -2.0], 0.25),
            (normalize([0.0, -1.0, 0.3]), [-1.0, -1.0, 0.7], 3.0),
        ];
        let mut q = Quadric::default();
        for (n, p, w) in planes {
            q.add(&Quadric::plane(n, p, w));
        }
        for probe in [[0.0, 0.0, 0.0], [1.0, -2.0, 3.0], [-5.5, 0.25, 0.75]] {
            let direct: f64 = planes
                .iter()
                .map(|(n, p, w)| {
                    let d = dot(*n, [probe[0] - p[0], probe[1] - p[1], probe[2] - p[2]]);
                    w * d * d
                })
                .sum();
            assert!((q.eval(probe) - direct).abs() < 1e-9 * (1.0 + direct));
        }
        assert!((q.w - 4.75).abs() < 1e-12);
    }
}
