//! IES photometric profiles (IESNA LM-63): how a real fixture's light falls
//! off with angle — the scallops a downlight throws on a wall, a spot's hot
//! centre and soft skirt, a bare bulb's dark cap. Lighting designers and
//! manufacturers publish one per fixture; Cycles and Arnold read them, and so
//! does the path tracer here, on a point or spot light's object
//! ([`crate::core::PathTraceOptions::ies`]).
//!
//! Only type C photometry (vertical angles from the nadir, horizontal round
//! it) — what nearly every architectural and product fixture uses. The
//! profile is resampled at load to a regular grid, [`IesProfile::THETA`] ×
//! [`IesProfile::PHI`], which the CPU and GPU both look up bilinearly, and
//! normalised to its peak: the light's own intensity is the peak candela.

/// A parsed IES profile, resampled.
#[derive(Debug, Clone, PartialEq)]
pub struct IesProfile {
    /// Relative intensity, peak 1, `PHI` rows of `THETA`: row `j` is the
    /// horizontal angle `j · 360 / (PHI - 1)`°, column `i` the vertical
    /// angle `i · 180 / (THETA - 1)`° from the nadir (the light's axis).
    pub table: Vec<f32>,
    /// The peak, candela, before normalising (times the file's multiplier).
    pub peak_candela: f32,
}

/// Why a profile did not parse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IesError(pub String);

impl std::fmt::Display for IesError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "IES profile: {}", self.0)
    }
}

impl std::error::Error for IesError {}

impl IesProfile {
    /// Vertical samples: one a degree, nadir to zenith.
    pub const THETA: usize = 181;
    /// Horizontal samples: one every 5°, 0 and 360 both.
    pub const PHI: usize = 73;

    /// Parse LM-63 text (any of the 1986, 1991, 1995 and 2002 revisions).
    pub fn parse(text: &str) -> Result<Self, IesError> {
        let err = |m: &str| IesError(m.to_string());
        // Keywords and headers run to the TILT line; numbers follow.
        let tilt_at = text.find("TILT=").ok_or_else(|| err("no TILT line"))?;
        let rest = &text[tilt_at..];
        let line_end = rest.find('\n').unwrap_or(rest.len());
        let tilt = rest[5..line_end].trim();
        let mut numbers = rest[line_end..]
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|t| !t.is_empty())
            .map(|t| {
                t.parse::<f32>()
                    .map_err(|_| IesError(format!("not a number: {t:?}")))
            });
        let mut next = || numbers.next().ok_or_else(|| err("ends early"))?;
        if tilt == "INCLUDE" {
            // Lamp-to-luminaire geometry, then the tilt table: skipped.
            let _geometry = next()?;
            let n = next()? as usize;
            for _ in 0..2 * n {
                next()?;
            }
        } else if tilt != "NONE" {
            return Err(err("TILT=<file> needs a second file; not supported"));
        }
        let _lamps = next()?;
        let _lumens = next()?;
        let multiplier = next()?;
        let n_vertical = next()? as usize;
        let n_horizontal = next()? as usize;
        let photometric_type = next()? as u32;
        let _units = next()?;
        for _ in 0..3 {
            next()?; // width, length, height
        }
        let ballast = next()?;
        let _future = next()?;
        let _watts = next()?;
        if photometric_type != 1 {
            return Err(err("only type C photometry is supported"));
        }
        if n_vertical < 2 || n_horizontal < 1 {
            return Err(err("too few angles"));
        }
        let vertical: Vec<f32> = (0..n_vertical).map(|_| next()).collect::<Result<_, _>>()?;
        let horizontal: Vec<f32> = (0..n_horizontal)
            .map(|_| next())
            .collect::<Result<_, _>>()?;
        let mut candela = Vec::with_capacity(n_vertical * n_horizontal);
        for _ in 0..n_vertical * n_horizontal {
            candela.push(next()? * multiplier * ballast.max(0.0));
        }
        if vertical.windows(2).any(|w| w[1] <= w[0]) || horizontal.windows(2).any(|w| w[1] <= w[0])
        {
            return Err(err("angles must increase"));
        }
        Ok(Self::resample(&vertical, &horizontal, &candela))
    }

    /// A profile from type C samples (`candela[h * vertical.len() + v]`,
    /// degrees), resampled and normalised. The horizontal angles' last value
    /// says the symmetry: 0 (round the axis), 90 (each quadrant alike), 180
    /// (the two halves mirrored) or 360 (none).
    pub fn resample(vertical: &[f32], horizontal: &[f32], candela: &[f32]) -> Self {
        let nv = vertical.len();
        let last_h = *horizontal.last().unwrap_or(&0.0);
        // Candela at (vertical, horizontal) degrees, by the file's samples.
        let at = |theta: f32, phi: f32| -> f32 {
            if theta < vertical[0] || theta > vertical[nv - 1] {
                return 0.0;
            }
            // Fold phi into the range the file covers.
            let mut phi = phi.rem_euclid(360.0);
            if last_h <= 0.0 {
                phi = 0.0;
            } else if last_h <= 90.0 {
                if phi > 180.0 {
                    phi = 360.0 - phi;
                }
                if phi > 90.0 {
                    phi = 180.0 - phi;
                }
            } else if last_h <= 180.0 && phi > 180.0 {
                phi = 360.0 - phi;
            }
            let bracket = |xs: &[f32], x: f32| -> (usize, f32) {
                if xs.len() == 1 {
                    return (0, 0.0);
                }
                let i = xs.partition_point(|&a| a <= x).clamp(1, xs.len() - 1) - 1;
                let t = ((x - xs[i]) / (xs[i + 1] - xs[i])).clamp(0.0, 1.0);
                (i, t)
            };
            let (vi, vt) = bracket(vertical, theta);
            let (hi, ht) = bracket(horizontal, phi);
            let h1 = (hi + 1).min(horizontal.len() - 1);
            let c = |h: usize, v: usize| candela[h * nv + v];
            let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
            let v1 = (vi + 1).min(nv - 1);
            lerp(
                lerp(c(hi, vi), c(hi, v1), vt),
                lerp(c(h1, vi), c(h1, v1), vt),
                ht,
            )
        };
        let mut table = Vec::with_capacity(Self::THETA * Self::PHI);
        for j in 0..Self::PHI {
            let phi = j as f32 * 360.0 / (Self::PHI - 1) as f32;
            for i in 0..Self::THETA {
                let theta = i as f32 * 180.0 / (Self::THETA - 1) as f32;
                table.push(at(theta, phi).max(0.0));
            }
        }
        let peak = table.iter().copied().fold(0.0f32, f32::max);
        if peak > 0.0 {
            for v in &mut table {
                *v /= peak;
            }
        }
        Self {
            table,
            peak_candela: peak,
        }
    }

    /// Relative intensity, 0..1, at `theta` radians from the axis and `phi`
    /// radians round it — bilinear in the resampled grid, as the GPU's.
    pub fn eval(&self, theta: f32, phi: f32) -> f32 {
        ies_lookup(&self.table, theta, phi)
    }
}

/// The lookup [`IesProfile::eval`] and the path tracer share: `table` as
/// [`IesProfile::table`].
pub fn ies_lookup(table: &[f32], theta: f32, phi: f32) -> f32 {
    let (nt, np) = (IesProfile::THETA, IesProfile::PHI);
    let x = (theta.to_degrees().clamp(0.0, 180.0)) / 180.0 * (nt - 1) as f32;
    let y = (phi.to_degrees().rem_euclid(360.0)) / 360.0 * (np - 1) as f32;
    let (i, j) = ((x as usize).min(nt - 2), (y as usize).min(np - 2));
    let (tx, ty) = (x - i as f32, y - j as f32);
    let c = |a: usize, b: usize| table[b * nt + a];
    let top = c(i, j) + (c(i + 1, j) - c(i, j)) * tx;
    let bottom = c(i, j + 1) + (c(i + 1, j + 1) - c(i, j + 1)) * tx;
    top + (bottom - top) * ty
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A downlight: symmetric round its axis, 1000 cd straight down falling
    /// to nothing at 60°.
    const DOWNLIGHT: &str = "IESNA:LM-63-2002
[TEST] threers test
[MANUFAC] none
TILT=NONE
1 1000 1 5 1 1 2 0.1 0.1 0
1 1 20
0 15 30 45 60
0
1000 900 600 250 0
";

    #[test]
    fn a_downlight_parses_and_falls_off_with_angle() {
        let p = IesProfile::parse(DOWNLIGHT).unwrap();
        assert_eq!(p.peak_candela, 1000.0);
        let deg = |d: f32| d.to_radians();
        assert!((p.eval(0.0, 0.0) - 1.0).abs() < 1e-6);
        assert!((p.eval(deg(30.0), 0.0) - 0.6).abs() < 1e-3);
        // Midway, linearly: 22.5° between 0.9 and 0.6.
        assert!((p.eval(deg(22.5), deg(123.0)) - 0.75).abs() < 0.01);
        // Round the axis alike; nothing past the last angle.
        assert!((p.eval(deg(45.0), deg(77.0)) - p.eval(deg(45.0), 0.0)).abs() < 1e-6);
        assert_eq!(p.eval(deg(90.0), 0.0), 0.0);
        assert_eq!(p.eval(deg(170.0), 0.0), 0.0);
    }

    #[test]
    fn quadrant_symmetry_mirrors_into_every_quadrant() {
        // Brighter towards 0° than 90° round the axis.
        let p = IesProfile::resample(&[0.0, 90.0], &[0.0, 90.0], &[100.0, 100.0, 50.0, 50.0]);
        let deg = |d: f32| d.to_radians();
        let a = p.eval(deg(45.0), deg(0.0));
        assert!((a - 1.0).abs() < 1e-5);
        for phi in [180.0, 360.0] {
            assert!((p.eval(deg(45.0), deg(phi)) - a).abs() < 1e-5, "{phi}");
        }
        for phi in [90.0, 270.0] {
            assert!((p.eval(deg(45.0), deg(phi)) - 0.5).abs() < 1e-5, "{phi}");
        }
    }

    #[test]
    fn bad_files_say_why() {
        assert!(IesProfile::parse("no tilt").is_err());
        assert!(IesProfile::parse("TILT=NONE\n1 1000 1 5").is_err());
    }
}
