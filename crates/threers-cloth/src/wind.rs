//! Wind that gusts: a mean flow, gusts that swell and fade as they travel
//! downstream with it, and turbulence across it.
//!
//! The field is a few travelling waves per component with directions,
//! wavelengths and phases drawn from the seed: smooth in space and time, so
//! neighbouring parts of a flag feel nearly the same air and a gust can be
//! seen running along it, and cheap enough to sample at every triangle every
//! substep. Air acts on the sheet through [`crate::Cloth`]'s aerodynamics:
//! pressure drag on the flow through it and skin friction along it, both
//! quadratic in the air's speed relative to the cloth.

use crate::math::Vec3;

const WAVES: usize = 4;

#[derive(Clone, Debug, PartialEq)]
pub struct Wind {
    /// The mean flow, m/s.
    pub velocity: Vec3,
    /// Gusts as a fraction of the mean speed (0 steady, 0.5 strong).
    pub gust: f32,
    /// Turbulence across the flow, m/s.
    pub turbulence: f32,
    /// The size of a gust, m.
    pub scale: f32,
    /// Density of the air, kg/m³.
    pub air_density: f32,
    waves: [[Wave; WAVES]; 4],
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Wave {
    k: Vec3,
    omega: f32,
    phase: f32,
    amp: f32,
}

/// A small deterministic generator (SplitMix32's finaliser over a counter).
fn hash(seed: u32, i: u32) -> f32 {
    let mut x = seed
        .wrapping_mul(0x9E37_79B9)
        .wrapping_add(i.wrapping_mul(0x85EB_CA6B));
    x ^= x >> 16;
    x = x.wrapping_mul(0x7FEB_352D);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846C_A68B);
    x ^= x >> 16;
    (x >> 8) as f32 / (1u32 << 24) as f32
}

impl Wind {
    /// Still air.
    pub fn calm() -> Wind {
        Wind::new(Vec3::ZERO, 0.0, 0.0, 1.0, 1)
    }

    pub fn new(velocity: Vec3, gust: f32, turbulence: f32, scale: f32, seed: u32) -> Wind {
        let mut waves = [[Wave {
            k: Vec3::ZERO,
            omega: 0.0,
            phase: 0.0,
            amp: 0.0,
        }; WAVES]; 4];
        let mut n = 0;
        for set in waves.iter_mut() {
            for (i, w) in set.iter_mut().enumerate() {
                let mut r = || {
                    n += 1;
                    hash(seed, n)
                };
                // a direction on the sphere, a wavelength within an octave
                // either side of the gust size, amplitudes falling off as
                // the waves get shorter
                let z = 2.0 * r() - 1.0;
                let a = core::f32::consts::TAU * r();
                let s = (1.0 - z * z).max(0.0).sqrt();
                let dir = Vec3::new(s * a.cos(), z, s * a.sin());
                let len = scale.max(1e-3) * (0.5 + 1.5 * r()) / (1.0 + i as f32 * 0.6);
                w.k = dir * (core::f32::consts::TAU / len);
                w.omega = (0.4 + r()) * (1.0 + i as f32 * 0.5);
                w.phase = core::f32::consts::TAU * r();
                w.amp = 1.0 / (1.0 + i as f32);
            }
            let norm: f32 = set.iter().map(|w| w.amp * w.amp).sum::<f32>().sqrt();
            for w in set.iter_mut() {
                w.amp /= norm;
            }
        }
        Wind {
            velocity,
            gust,
            turbulence,
            scale,
            air_density: 1.225,
            waves,
        }
    }

    /// The air's velocity at `p` at time `t`, m/s.
    pub fn sample(&self, p: Vec3, t: f32) -> Vec3 {
        let speed = self.velocity.length();
        if speed == 0.0 && self.turbulence == 0.0 {
            return Vec3::ZERO;
        }
        // the pattern rides downstream with the mean flow
        let q = p - self.velocity * t;
        let field = |set: &[Wave; WAVES]| -> f32 {
            set.iter()
                .map(|w| w.amp * (w.k.dot(q) + w.omega * t + w.phase).sin())
                .sum()
        };
        let g = field(&self.waves[0]);
        let mut v = self.velocity * (1.0 + self.gust * g);
        if self.turbulence > 0.0 {
            let tv = Vec3::new(
                field(&self.waves[1]),
                field(&self.waves[2]),
                field(&self.waves[3]),
            );
            v += tv * self.turbulence;
        }
        v
    }
}

impl Default for Wind {
    fn default() -> Wind {
        Wind::calm()
    }
}
