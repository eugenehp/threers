//! The incremental potential's elastic part: a stable neo-Hookean membrane
//! with stiff yarns, and hinge bending. Forces only need the gradient; the
//! energy is there for tests and measurements.

use crate::cloth::{dihedral, wrap_angle};
use crate::math::Vec3;

/// The membrane's stiffnesses, N/m.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Membrane {
    /// Shear modulus of the neo-Hookean sheet.
    pub mu: f32,
    /// Its area modulus.
    pub lambda: f32,
    /// Extra stiffness along the warp and along the weft.
    pub warp: f32,
    pub weft: f32,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Triangle {
    pub v: [u32; 3],
    /// Each corner's shape-function gradient in the weave (1/m).
    pub grad: [[f32; 2]; 3],
    pub area: f32,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Bend {
    pub v: [u32; 4],
    pub rest: f32,
    /// N·m per radian.
    pub k: f32,
}

impl Triangle {
    /// From the rest shape, laid flat without distortion and turned so its
    /// first edge runs the way it does in the weave.
    pub fn new(v: [u32; 3], p: [Vec3; 3], m: [[f32; 2]; 3]) -> Option<Triangle> {
        let (e1, e2) = (p[1] - p[0], p[2] - p[0]);
        let l1 = e1.length();
        let twice = e1.cross(e2).length();
        if l1 < 1e-9 || twice < 1e-14 {
            return None;
        }
        let (dx, dy) = (m[1][0] - m[0][0], m[1][1] - m[0][1]);
        let side = dx * (m[2][1] - m[0][1]) - dy * (m[2][0] - m[0][0]);
        let (s, c) = dy.atan2(dx).sin_cos();
        let q = [e2.dot(e1) / l1, (twice / l1).copysign(side)];
        // the edges as columns in the weave's axes
        let (a, b) = ([l1 * c, l1 * s], [q[0] * c - q[1] * s, q[0] * s + q[1] * c]);
        let det = a[0] * b[1] - a[1] * b[0];
        let g1 = [b[1] / det, -b[0] / det];
        let g2 = [-a[1] / det, a[0] / det];
        Some(Triangle {
            v,
            grad: [[-g1[0] - g2[0], -g1[1] - g2[1]], g1, g2],
            area: 0.5 * twice,
        })
    }

    /// The deformation gradient's columns: where a unit of warp and a unit of
    /// weft have gone.
    #[inline]
    fn deformation(&self, x: &[Vec3]) -> (Vec3, Vec3) {
        let [a, b, c] = self.v.map(|i| x[i as usize]);
        let ([_, g1, g2], e1, e2) = (self.grad, b - a, c - a);
        (e1 * g1[0] + e2 * g2[0], e1 * g1[1] + e2 * g2[1])
    }

    /// `A [μ/2 (tr FᵀF − 2) + λ/2 (J − 1 − μ/λ)² + yarns]`, less its value at
    /// rest.
    #[cfg(test)]
    pub fn energy(&self, m: &Membrane, x: &[Vec3]) -> f64 {
        let (u, w) = self.deformation(x);
        let j = u.cross(w).length();
        let alpha = 1.0 + m.mu / m.lambda;
        let rest = m.mu / m.lambda;
        let (su, sw) = (u.length() - 1.0, w.length() - 1.0);
        let psi = 0.5 * m.mu * (u.length_squared() + w.length_squared() - 2.0)
            + 0.5 * m.lambda * ((j - alpha) * (j - alpha) - rest * rest)
            + 0.5 * (m.warp * su * su + m.weft * sw * sw);
        (psi * self.area) as f64
    }

    pub fn gradient(&self, m: &Membrane, x: &[Vec3]) -> [Vec3; 3] {
        let (u, w) = self.deformation(x);
        let c = u.cross(w);
        let j = c.length();
        let mut pu = u * m.mu;
        let mut pw = w * m.mu;
        if j > 1e-9 {
            let n = c / j;
            let s = m.lambda * (j - 1.0) - m.mu;
            pu += w.cross(n) * s;
            pw += n.cross(u) * s;
        }
        let (lu, lw) = (u.length(), w.length());
        if lu > 1e-9 {
            pu += u * (m.warp * (lu - 1.0) / lu);
        }
        if lw > 1e-9 {
            pw += w * (m.weft * (lw - 1.0) / lw);
        }
        self.grad.map(|g| (pu * g[0] + pw * g[1]) * self.area)
    }
}

impl Bend {
    #[cfg(test)]
    pub fn energy(&self, x: &[Vec3]) -> f64 {
        let [a, b, c, d] = self.v.map(|i| x[i as usize]);
        dihedral(a, b, c, d).map_or(0.0, |(t, _)| {
            let t = wrap_angle(t - self.rest) as f64;
            0.5 * self.k as f64 * t * t
        })
    }
    /// The moment about the hinge, and how the angle changes with each
    /// corner: the gradient is their product.
    #[inline]
    pub fn slope(&self, x: &[Vec3]) -> Option<(f32, [Vec3; 4])> {
        let [a, b, c, d] = self.v;
        let (t, g) = dihedral(x[a as usize], x[b as usize], x[c as usize], x[d as usize])?;
        Some((self.k * wrap_angle(t - self.rest), g))
    }
}
