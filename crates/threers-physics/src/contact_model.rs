//! MuJoCo's contact model, for colliders that ask for it: contact
//! dimensionality (frictionless, sliding, torsional and rolling friction),
//! soft contacts by `solref` and `solimp`, and how two colliders' settings
//! combine (`priority`, `solmix`).
//!
//! A soft contact does not stop penetration outright. Each step, MuJoCo
//! drives the contact's normal velocity toward a reference — a damped spring
//! on the penetration, from `solref` (time constant and damping ratio, or
//! stiffness and damping) — and blends that with the velocity the contact
//! would otherwise have by the impedance `d`, a number in (0, 1) that
//! `solimp` makes a function of the penetration. In impulse form that is
//! Catto's soft step: `Δλ = d·m·(v_ref − v) − (1 − d)·λ`.

/// One collider's contact settings (MuJoCo's geom `condim`, `friction`,
/// `solref`, `solimp`, `priority` and `solmix`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContactModel {
    /// 1 frictionless; 3 sliding friction; 4 and torsional; 6 and rolling.
    pub condim: u8,
    /// Sliding, torsional and rolling friction coefficients.
    pub friction: [f32; 3],
    /// Time constant and damping ratio (both positive), or stiffness and
    /// damping (both negative).
    pub solref: [f32; 2],
    /// The impedance at no penetration and at `width`, `width`, the
    /// midpoint and power of the curve between.
    pub solimp: [f32; 5],
    pub priority: i32,
    pub solmix: f32,
}

impl Default for ContactModel {
    /// MuJoCo's defaults.
    fn default() -> Self {
        Self {
            condim: 3,
            friction: [1.0, 0.005, 0.0001],
            solref: [0.02, 1.0],
            solimp: [0.9, 0.95, 0.001, 0.5, 2.0],
            priority: 0,
            solmix: 1.0,
        }
    }
}

/// The settings a contact between two colliders uses: their models
/// combined, or an explicit pair's.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContactParams {
    pub condim: u8,
    /// Two sliding, one torsional and two rolling coefficients.
    pub friction: [f32; 5],
    pub solref: [f32; 2],
    pub solimp: [f32; 5],
}

impl ContactModel {
    /// MuJoCo's `mj_contactParam`: the higher priority's settings; at equal
    /// priority the larger `condim` and frictions, `solref` and `solimp`
    /// mixed by `solmix` (the smaller of each for direct `solref`s).
    pub fn combine(&self, other: &Self) -> ContactParams {
        let (condim, fri, solref, solimp) = if self.priority > other.priority {
            (self.condim, self.friction, self.solref, self.solimp)
        } else if self.priority < other.priority {
            (other.condim, other.friction, other.solref, other.solimp)
        } else {
            let tiny = f32::MIN_POSITIVE;
            let mix = match (self.solmix >= tiny, other.solmix >= tiny) {
                (true, true) => self.solmix / (self.solmix + other.solmix),
                (false, false) => 0.5,
                (false, true) => 0.0,
                (true, false) => 1.0,
            };
            let solref = if self.solref[0] > 0.0 && other.solref[0] > 0.0 {
                [0, 1].map(|i| mix * self.solref[i] + (1.0 - mix) * other.solref[i])
            } else {
                [0, 1].map(|i| self.solref[i].min(other.solref[i]))
            };
            let solimp =
                [0, 1, 2, 3, 4].map(|i| mix * self.solimp[i] + (1.0 - mix) * other.solimp[i]);
            let fri = [0, 1, 2].map(|i| self.friction[i].max(other.friction[i]));
            (self.condim.max(other.condim), fri, solref, solimp)
        };
        ContactParams {
            condim,
            friction: [fri[0], fri[0], fri[1], fri[2], fri[2]],
            solref,
            solimp,
        }
    }
}

/// The limits MuJoCo holds impedance in.
const MIN_IMP: f32 = 0.0001;
const MAX_IMP: f32 = 0.9999;

impl ContactParams {
    /// `solimp` held where MuJoCo holds it.
    fn solimp(&self) -> [f32; 5] {
        let s = self.solimp;
        [
            s[0].clamp(MIN_IMP, MAX_IMP),
            s[1].clamp(MIN_IMP, MAX_IMP),
            s[2].max(0.0),
            s[3].clamp(MIN_IMP, MAX_IMP),
            s[4].max(1.0),
        ]
    }

    /// MuJoCo's impedance at penetration `depth` (its `pos − margin` is
    /// `−depth`).
    pub fn impedance(&self, depth: f32) -> f32 {
        let s = self.solimp();
        if s[0] == s[1] || s[2] <= f32::MIN_POSITIVE {
            return 0.5 * (s[0] + s[1]);
        }
        let x = (depth / s[2]).abs();
        if x >= 1.0 || x <= 0.0 {
            return if x >= 1.0 { s[1] } else { s[0] };
        }
        let p = s[4];
        let y = if p == 1.0 {
            x
        } else if x <= s[3] {
            x.powf(p) / s[3].powf(p - 1.0)
        } else {
            1.0 - (1.0 - x).powf(p) / (1.0 - s[3]).powf(p - 1.0)
        };
        s[0] + y * (s[1] - s[0])
    }

    /// The reference's stiffness `K` and damping `B` (MuJoCo's `KBIP`), the
    /// time constant held to at least two steps of `dt`.
    pub fn stiffness_and_damping(&self, dt: f32) -> (f32, f32) {
        let s = self.solimp();
        let mut r = self.solref;
        if (r[0] > 0.0) != (r[1] > 0.0) {
            // Mixed formats: MuJoCo's default instead.
            r = [0.02, 1.0];
        }
        if r[0] > 0.0 {
            r[0] = r[0].max(2.0 * dt);
        }
        let tiny = f32::MIN_POSITIVE;
        let k = if r[0] > 0.0 {
            1.0 / (s[1] * s[1] * r[0] * r[0] * r[1] * r[1]).max(tiny)
        } else {
            -r[0] / (s[1] * s[1]).max(tiny)
        };
        let b = if r[1] > 0.0 {
            2.0 / (s[1] * r[0]).max(tiny)
        } else {
            -r[1] / s[1].max(tiny)
        };
        (k, b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combining_follows_mujoco() {
        let a = ContactModel {
            friction: [0.5, 0.01, 0.0],
            solref: [0.02, 1.0],
            solmix: 3.0,
            ..Default::default()
        };
        let b = ContactModel {
            condim: 6,
            friction: [0.8, 0.0, 0.002],
            solref: [0.06, 0.5],
            solmix: 1.0,
            ..Default::default()
        };
        let p = a.combine(&b);
        assert_eq!(p.condim, 6);
        assert_eq!(p.friction, [0.8, 0.8, 0.01, 0.002, 0.002]);
        // Mixed 3 : 1.
        assert!(
            (p.solref[0] - 0.03).abs() < 1e-6 && (p.solref[1] - 0.875).abs() < 1e-6,
            "{:?}",
            p.solref
        );
        let boss = ContactModel {
            priority: 1,
            condim: 1,
            ..a
        };
        assert_eq!(boss.combine(&b).condim, 1, "priority wins");
        assert_eq!(b.combine(&boss).friction[0], 0.5);
    }

    #[test]
    fn impedance_curve() {
        let p = ContactParams {
            condim: 3,
            friction: [1.0; 5],
            solref: [0.02, 1.0],
            solimp: [0.9, 0.95, 0.001, 0.5, 2.0],
        };
        assert!((p.impedance(0.0) - 0.9).abs() < 1e-6);
        assert!((p.impedance(0.002) - 0.95).abs() < 1e-6);
        // At the midpoint, halfway.
        assert!((p.impedance(0.0005) - 0.925).abs() < 1e-6);
        // A quarter of the way: a·x² with a = 1 / 0.5.
        assert!((p.impedance(0.00025) - (0.9 + 2.0 * 0.0625 * 0.05)).abs() < 1e-6);
        let (k, b) = p.stiffness_and_damping(0.002);
        assert!((k - 1.0 / (0.95f32 * 0.95 * 0.0004)).abs() < 1e-1, "{k}");
        assert!((b - 2.0 / (0.95 * 0.02)).abs() < 1e-3, "{b}");
        // Held to two steps.
        let (k_safe, _) = p.stiffness_and_damping(0.05);
        assert!(
            (k_safe - 1.0 / (0.95f32 * 0.95 * 0.01)).abs() < 1e-2,
            "{k_safe}"
        );
    }
}
