//! Glare: the glow a lens and sensor put round anything very bright — a
//! specular highlight on chrome, a softbox seen in glass. Blender's Glare
//! node (*Fog Glow*), for the film rather than a compositor: what is brighter
//! than a threshold spreads into a wide, long-tailed halo and is added back,
//! in linear light, before the tone curve.

use crate::compositing::Plate;

/// How much glare ([`RaytraceSettings::glare`](super::RaytraceSettings::glare)).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Glare {
    /// Linear luminance above which a pixel glows; only the excess does.
    /// Above 1 so that only what is brighter than white glows.
    pub threshold: f32,
    /// How much of the halo is added back.
    pub strength: f32,
    /// How far it reaches, as a fraction of the frame's diagonal.
    pub size: f32,
}

impl Default for Glare {
    /// A subtle bloom on highlights only.
    fn default() -> Self {
        Self {
            threshold: 1.0,
            strength: 0.15,
            size: 0.06,
        }
    }
}

impl Glare {
    /// Add the glare to linear RGBA `hdr` (`width × height`, alpha kept).
    ///
    /// The halo is four Gaussians, each twice as wide as the last and
    /// weighted half as much, which together fall off like a lens's veiling
    /// glare rather than one Gaussian's sharp edge. The wide ones are blurred
    /// at reduced resolution, so a halo a fifth of the frame across costs
    /// about what a small one does.
    pub fn apply(&self, hdr: &mut [f32], width: u32, height: u32) {
        if self.strength <= 0.0 || self.size <= 0.0 || width == 0 || height == 0 {
            return;
        }
        let mut bright = vec![0.0f32; hdr.len()];
        let mut any = false;
        for (b, p) in bright.chunks_mut(4).zip(hdr.chunks(4)) {
            let l = 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2];
            if l > self.threshold && l.is_finite() {
                let k = (l - self.threshold) / l;
                b[0] = p[0] * k;
                b[1] = p[1] * k;
                b[2] = p[2] * k;
                any = true;
            }
        }
        if !any {
            return;
        }
        let diagonal = ((width * width + height * height) as f32).sqrt();
        let widest = self.size * diagonal;
        let mut halo = vec![0.0f32; hdr.len()];
        let mut total = 0.0f32;
        for k in 0..4 {
            let sigma = widest / (1u32 << (3 - k)) as f32;
            let weight = 1.0 / (1u32 << k) as f32;
            if sigma < 0.5 {
                continue;
            }
            // About three texels of blur at the reduced size.
            let factor = ((sigma / 3.0).floor() as u32).clamp(1, width.min(height).max(1));
            let blurred = blur_reduced(&bright, width, height, sigma, factor);
            for (h, b) in halo.iter_mut().zip(&blurred) {
                *h += b * weight;
            }
            total += weight;
        }
        if total <= 0.0 {
            return;
        }
        let gain = self.strength / total;
        for (p, h) in hdr.chunks_mut(4).zip(halo.chunks(4)) {
            p[0] += h[0] * gain;
            p[1] += h[1] * gain;
            p[2] += h[2] * gain;
        }
    }
}

/// A Gaussian blur of `sigma` pixels, done on an image box-reduced by
/// `factor` and stretched back bilinearly.
fn blur_reduced(src: &[f32], width: u32, height: u32, sigma: f32, factor: u32) -> Vec<f32> {
    if factor <= 1 {
        return Plate::from_rgba(width, height, src.to_vec())
            .blur(sigma)
            .rgba;
    }
    let (w, h) = (width.div_ceil(factor), height.div_ceil(factor));
    let mut small = vec![0.0f32; (w * h * 4) as usize];
    let mut counts = vec![0.0f32; (w * h) as usize];
    for y in 0..height {
        for x in 0..width {
            let (sx, sy) = (x / factor, y / factor);
            let s = (sy * w + sx) as usize;
            let i = ((y * width + x) * 4) as usize;
            for c in 0..4 {
                small[s * 4 + c] += src[i + c];
            }
            counts[s] += 1.0;
        }
    }
    for (p, n) in small.chunks_mut(4).zip(&counts) {
        for v in p {
            *v /= n.max(1.0);
        }
    }
    let small = Plate::from_rgba(w, h, small)
        .blur(sigma / factor as f32)
        .rgba;
    let mut out = vec![0.0f32; src.len()];
    for y in 0..height {
        for x in 0..width {
            // The reduced texel centres sit at (k + 0.5) · factor.
            let fx = ((x as f32 + 0.5) / factor as f32 - 0.5).clamp(0.0, (w - 1) as f32);
            let fy = ((y as f32 + 0.5) / factor as f32 - 0.5).clamp(0.0, (h - 1) as f32);
            let (x0, y0) = (fx.floor() as u32, fy.floor() as u32);
            let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
            let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
            let at = |xx: u32, yy: u32, c: usize| small[((yy * w + xx) * 4) as usize + c];
            let i = ((y * width + x) * 4) as usize;
            for c in 0..4 {
                let top = at(x0, y0, c) * (1.0 - tx) + at(x1, y0, c) * tx;
                let bottom = at(x0, y1, c) * (1.0 - tx) + at(x1, y1, c) * tx;
                out[i + c] = top * (1.0 - ty) + bottom * ty;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_is_brighter_than_the_threshold_glows() {
        let (w, h) = (64u32, 48u32);
        let mut img = vec![0.5f32; (w * h * 4) as usize];
        let before = img.clone();
        Glare::default().apply(&mut img, w, h);
        assert_eq!(img, before, "nothing above the threshold, nothing added");

        // One very bright pixel: its neighbours brighten, falling with
        // distance, and the energy added is about strength × its excess.
        let mut img = vec![0.0f32; (w * h * 4) as usize];
        let centre = ((24 * w + 32) * 4) as usize;
        img[centre..centre + 3].copy_from_slice(&[101.0, 101.0, 101.0]);
        let g = Glare {
            threshold: 1.0,
            strength: 0.5,
            size: 0.1,
        };
        g.apply(&mut img, w, h);
        let at = |x: u32, y: u32| img[((y * w + x) * 4) as usize];
        assert!(at(34, 24) > at(40, 24) && at(40, 24) > at(50, 24) && at(50, 24) > 0.0);
        let added: f32 = img.chunks(4).map(|p| p[0]).sum::<f32>() - 101.0;
        assert!((added - 50.0).abs() < 5.0, "added {added}");
    }
}
