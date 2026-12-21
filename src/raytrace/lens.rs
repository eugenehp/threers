//! What a real lens and sensor do to a picture that a pinhole does not:
//! barrel or pincushion distortion, the corners darkening, colours drifting
//! apart towards the edge, and grain — applied to the film, in linear light,
//! before the tone curve, as a photograph gets them.

/// Lens and sensor character ([`RaytraceSettings::lens`](super::RaytraceSettings::lens)).
/// Every field at 0 leaves the picture alone.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LensEffects {
    /// Radial distortion: positive is barrel (straight lines bow out, as a
    /// wide lens), negative pincushion (as a long one). 0.02–0.08 is a real
    /// lens's. The frame is scaled so its corners stay filled.
    pub distortion: f32,
    /// Natural vignetting: how much the corners darken, 0 to 1, by the
    /// cos⁴ law's shape.
    pub vignette: f32,
    /// Lateral chromatic aberration: red is magnified and blue shrunk by
    /// this fraction at the frame's edge, so contrasty edges towards the
    /// corners fringe. 0.001–0.004 is a real lens's.
    pub chromatic: f32,
    /// Film grain's strength, as a fraction of each pixel's brightness
    /// (shot noise is proportional; it shows in the midtones). Seeded, so a
    /// frame has the same grain each time.
    pub grain: f32,
}

impl LensEffects {
    /// A modest, real-looking lens: a touch of each.
    pub fn subtle() -> Self {
        Self {
            distortion: 0.015,
            vignette: 0.25,
            chromatic: 0.0015,
            grain: 0.015,
        }
    }

    pub fn is_identity(&self) -> bool {
        self.distortion == 0.0 && self.vignette == 0.0 && self.chromatic == 0.0 && self.grain == 0.0
    }

    /// The effects on linear RGBA `hdr`, `width × height`, top row first.
    pub fn apply(&self, hdr: &[f32], width: u32, height: u32) -> Vec<f32> {
        if self.is_identity() || width == 0 || height == 0 {
            return hdr.to_vec();
        }
        let (w, h) = (width as f32, height as f32);
        // Radius 1 at the frame's corner.
        let half_diag = (w * w + h * h).sqrt() * 0.5;
        let k = self.distortion;
        // Scale so a corner maps inside the frame: the distortion at r = 1.
        let fill = 1.0 / (1.0 + k.max(0.0));
        let sample = |x: f32, y: f32, c: usize| -> f32 {
            let x = x.clamp(0.0, w - 1.0);
            let y = y.clamp(0.0, h - 1.0);
            let (x0, y0) = (x.floor() as u32, y.floor() as u32);
            let (x1, y1) = ((x0 + 1).min(width - 1), (y0 + 1).min(height - 1));
            let (tx, ty) = (x - x0 as f32, y - y0 as f32);
            let at = |xx: u32, yy: u32| hdr[((yy * width + xx) * 4) as usize + c];
            let top = at(x0, y0) * (1.0 - tx) + at(x1, y0) * tx;
            let bottom = at(x0, y1) * (1.0 - tx) + at(x1, y1) * tx;
            top * (1.0 - ty) + bottom * ty
        };
        let mut out = vec![0.0f32; hdr.len()];
        let mut state = 0x853c_49e6_748f_ea9bu64;
        for py in 0..height {
            for px in 0..width {
                let (dx, dy) = (
                    (px as f32 + 0.5 - w * 0.5) / half_diag,
                    (py as f32 + 0.5 - h * 0.5) / half_diag,
                );
                let r2 = dx * dx + dy * dy;
                let i = ((py * width + px) * 4) as usize;
                // Where each channel comes from: distorted, then scaled
                // apart for the aberration.
                let warp = (1.0 + k * r2) * if k > 0.0 { fill } else { 1.0 };
                for (c, scale) in [
                    (0usize, 1.0 + self.chromatic),
                    (1, 1.0),
                    (2, 1.0 - self.chromatic),
                ] {
                    let m = warp * scale;
                    let sx = w * 0.5 + dx * half_diag * m - 0.5;
                    let sy = h * 0.5 + dy * half_diag * m - 0.5;
                    out[i + c] = sample(sx, sy, c);
                }
                out[i + 3] = hdr[i + 3];
                // cos⁴ of the angle off axis, for a lens about as wide as the
                // frame's diagonal, mixed in by `vignette`.
                let cos2 = 1.0 / (1.0 + r2);
                let v = 1.0 - self.vignette * (1.0 - cos2 * cos2);
                for c in 0..3 {
                    out[i + c] *= v;
                }
                if self.grain > 0.0 {
                    // Two uniforms to a Gaussian-ish: their sum, centred.
                    let mut next = || {
                        state = state
                            .wrapping_mul(6364136223846793005)
                            .wrapping_add(1442695040888963407);
                        ((state >> 40) as f32 + 0.5) / (1u64 << 24) as f32
                    };
                    let g = (next() + next() + next() - 1.5) * 2.0 * self.grain;
                    let l = 0.2126 * out[i] + 0.7152 * out[i + 1] + 0.0722 * out[i + 2];
                    let n = g * l.max(0.0).sqrt().min(1.0);
                    for c in 0..3 {
                        out[i + c] = (out[i + c] * (1.0 + n)).max(0.0);
                    }
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_set_is_nothing_changed() {
        let img: Vec<f32> = (0..16 * 9 * 4).map(|i| i as f32 * 0.01).collect();
        assert_eq!(LensEffects::default().apply(&img, 16, 9), img);
    }

    #[test]
    fn vignetting_darkens_the_corners_not_the_centre() {
        let (w, h) = (33u32, 21u32);
        let img = vec![1.0f32; (w * h * 4) as usize];
        let out = LensEffects {
            vignette: 0.5,
            ..Default::default()
        }
        .apply(&img, w, h);
        let at = |x: u32, y: u32| out[((y * w + x) * 4) as usize];
        assert!((at(16, 10) - 1.0).abs() < 0.01);
        assert!(at(0, 0) < 0.85 && at(0, 0) > 0.5, "{}", at(0, 0));
    }

    #[test]
    fn chromatic_aberration_splits_an_edge_towards_the_corner() {
        let (w, h) = (64u32, 64u32);
        // An edge three quarters of the way across, where the aberration
        // (radial, so nothing at the centre) has room to show.
        let img: Vec<f32> = (0..w * h)
            .flat_map(|i| {
                if i % w >= w * 3 / 4 {
                    [1.0, 1.0, 1.0, 1.0]
                } else {
                    [0.0, 0.0, 0.0, 1.0]
                }
            })
            .collect();
        let out = LensEffects {
            chromatic: 0.02,
            ..Default::default()
        }
        .apply(&img, w, h);
        // Near the top of the edge, red is pulled from further out than blue.
        let row = 2u32;
        let channel = |c: usize| {
            (0..w)
                .map(|x| out[((row * w + x) * 4) as usize + c])
                .sum::<f32>()
        };
        assert!(
            (channel(0) - channel(2)).abs() > 0.1,
            "red and blue should differ: {} {}",
            channel(0),
            channel(2)
        );
    }

    #[test]
    fn barrel_distortion_keeps_the_frame_filled() {
        let (w, h) = (40u32, 30u32);
        let img = vec![1.0f32; (w * h * 4) as usize];
        let out = LensEffects {
            distortion: 0.1,
            ..Default::default()
        }
        .apply(&img, w, h);
        assert!(out.iter().all(|v| (*v - 1.0).abs() < 1e-5));
    }
}
