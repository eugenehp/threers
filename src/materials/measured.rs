//! Measured materials: a BRDF captured from a real sample rather than set by
//! hand — the MERL database's 100 materials (Matusik, Pfister, Brand and
//! McMillan 2003) and anything stored as they store it.
//!
//! A MERL file is the BRDF tabulated over Rusinkiewicz's half/difference
//! angles: 90 half-angle steps (spaced by their square root, so the
//! specular peak is finely sampled), 90 difference-angle steps and 180
//! difference-azimuth steps, three colour channels, as 64-bit floats. The
//! table is reflection only, isotropic, and already the BRDF's value (no
//! cosine). It is read here exactly as MERL's reference reader
//! (`BRDFRead.cpp`) indexes it.

use crate::math::Vector3;

/// Steps of the half angle, the difference angle and the difference
/// azimuth.
pub const MERL_DIMS: [usize; 3] = [90, 90, 180];

/// A tabulated, isotropic BRDF.
#[derive(Debug, Clone, PartialEq)]
pub struct MeasuredBrdf {
    /// `MERL_DIMS` product × 3, red block, green block, blue block, already
    /// scaled to BRDF values; negative entries (unmeasured) are 0.
    pub table: Vec<f32>,
}

impl MeasuredBrdf {
    /// Read a MERL `.binary`: three 32-bit sizes, then the doubles.
    pub fn parse_merl(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() < 12 {
            return Err("too short for a MERL header".into());
        }
        let dim = |k: usize| {
            i32::from_le_bytes([
                bytes[k * 4],
                bytes[k * 4 + 1],
                bytes[k * 4 + 2],
                bytes[k * 4 + 3],
            ])
        };
        let dims = [dim(0), dim(1), dim(2)];
        if dims != [90, 90, 180] {
            return Err(format!("MERL sizes {dims:?}, expected [90, 90, 180]"));
        }
        let n = MERL_DIMS.iter().product::<usize>();
        let want = 12 + n * 3 * 8;
        if bytes.len() < want {
            return Err(format!("MERL table is {} bytes, needs {want}", bytes.len()));
        }
        const SCALE: [f64; 3] = [1.0 / 1500.0, 1.15 / 1500.0, 1.66 / 1500.0];
        let mut table = Vec::with_capacity(n * 3);
        for (c, scale) in SCALE.iter().enumerate() {
            for i in 0..n {
                let at = 12 + (c * n + i) * 8;
                let v = f64::from_le_bytes(bytes[at..at + 8].try_into().unwrap());
                table.push((v * scale).max(0.0) as f32);
            }
        }
        Ok(Self { table })
    }

    /// The table as MERL would write it, for tests and tools: `f` gives the
    /// BRDF's linear RGB at each (half, difference, azimuth) cell.
    pub fn to_merl(&self) -> Vec<u8> {
        let n = MERL_DIMS.iter().product::<usize>();
        let mut out = Vec::with_capacity(12 + n * 24);
        for d in MERL_DIMS {
            out.extend_from_slice(&(d as i32).to_le_bytes());
        }
        const SCALE: [f64; 3] = [1.0 / 1500.0, 1.15 / 1500.0, 1.66 / 1500.0];
        for c in 0..3 {
            for i in 0..n {
                out.extend_from_slice(&(self.table[c * n + i] as f64 / SCALE[c]).to_le_bytes());
            }
        }
        out
    }

    /// A table of a constant BRDF: Lambertian of linear albedo `albedo`.
    pub fn lambertian(albedo: Vector3) -> Self {
        let n = MERL_DIMS.iter().product::<usize>();
        let mut table = Vec::with_capacity(n * 3);
        for a in [albedo.x, albedo.y, albedo.z] {
            table.extend(std::iter::repeat_n(a / std::f32::consts::PI, n));
        }
        Self { table }
    }

    /// The BRDF for directions `wo`, `wi` in the surface's frame (z the
    /// normal); zero below the surface.
    pub fn eval(&self, wo: Vector3, wi: Vector3) -> Vector3 {
        if wo.z <= 0.0 || wi.z <= 0.0 {
            return Vector3::ZERO;
        }
        let i = merl_index(wo, wi);
        let n = MERL_DIMS.iter().product::<usize>();
        Vector3::new(self.table[i], self.table[i + n], self.table[i + 2 * n])
    }
}

/// The table cell for a pair of directions, as `BRDFRead.cpp` finds it.
pub fn merl_index(wi: Vector3, wo: Vector3) -> usize {
    let half = (wi + wo).normalize();
    let theta_h = half.z.clamp(-1.0, 1.0).acos();
    let phi_h = half.y.atan2(half.x);
    // `wi` turned into the half vector's frame: the difference vector.
    let rotate = |v: Vector3, axis: Vector3, angle: f32| {
        let (s, c) = angle.sin_cos();
        v * c + axis * (axis.dot(v) * (1.0 - c)) + axis.cross(v) * s
    };
    let tmp = rotate(wi, Vector3::new(0.0, 0.0, 1.0), -phi_h);
    let diff = rotate(tmp, Vector3::new(0.0, 1.0, 0.0), -theta_h);
    let theta_d = diff.z.clamp(-1.0, 1.0).acos();
    let mut phi_d = diff.y.atan2(diff.x);
    let half_pi = std::f32::consts::FRAC_PI_2;
    let ih = if theta_h <= 0.0 {
        0
    } else {
        (((theta_h / half_pi * 90.0) * 90.0).sqrt() as usize).min(89)
    };
    let id = ((theta_d / half_pi * 90.0) as usize).min(89);
    // Reciprocity: the azimuth folds into 0..π.
    if phi_d < 0.0 {
        phi_d += std::f32::consts::PI;
    }
    let ip = ((phi_d / std::f32::consts::PI * 180.0) as usize).min(179);
    ip + id * 180 + ih * 180 * 90
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lambertian_table_round_trips_through_the_merl_format() {
        let t = MeasuredBrdf::lambertian(Vector3::new(0.5, 0.25, 0.125));
        let back = MeasuredBrdf::parse_merl(&t.to_merl()).expect("parse");
        let f = back.eval(
            Vector3::new(0.3, 0.1, 0.95).normalize(),
            Vector3::new(-0.5, 0.2, 0.8).normalize(),
        );
        assert!(
            (f.x - 0.5 / std::f32::consts::PI).abs() < 1e-6
                && (f.z - 0.125 / std::f32::consts::PI).abs() < 1e-6,
            "{f:?}"
        );
        assert!(MeasuredBrdf::parse_merl(&[0; 8]).is_err());
    }

    #[test]
    fn the_index_follows_merl_s_layout() {
        let n = Vector3::new(0.0, 0.0, 1.0);
        // Both along the normal: every angle zero, the first cell.
        assert_eq!(merl_index(n, n), 0);
        // A mirror pair 50.5° off the normal: half along it, difference
        // 50.5° → half index 0, difference index 50 (clear of a cell edge).
        let t = 50.5f32.to_radians();
        let a = Vector3::new(t.sin(), 0.0, t.cos());
        let b = Vector3::new(-t.sin(), 0.0, t.cos());
        let i = merl_index(a, b);
        assert_eq!(i / (180 * 90), 0);
        assert_eq!((i / 180) % 90, 50);
        // Reciprocity: swapping the directions lands in the same cell.
        let (u, v) = (
            Vector3::new(0.3, 0.4, 0.866).normalize(),
            Vector3::new(-0.2, 0.1, 0.97).normalize(),
        );
        let (p, q) = (merl_index(u, v), merl_index(v, u));
        assert_eq!(p / 180, q / 180);
    }
}
