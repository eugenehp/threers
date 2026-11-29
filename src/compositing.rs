//! Compositing render passes, the operations a VFX artist takes a
//! multi-layer EXR into Nuke for: pull layers out of the file, grade each,
//! sum them back, cut objects out by a matte or a Cryptomatte ID, defocus by
//! depth, and lay one image over another.
//!
//! A [`Plate`] is linear, premultiplied RGBA `f32`, as the path tracer
//! writes and as Nuke works. Each operation returns a new plate.
//!
//! ```no_run
//! use threers::compositing::{Grade, Plate};
//! let exr = std::fs::read("out/light_aovs.exr").unwrap();
//! // Warm the reflections, lift the bounce light, keep the rest.
//! let glossy = Plate::from_exr(&exr, "GlossDir").unwrap().plus(&Plate::from_exr(&exr, "GlossInd").unwrap());
//! let bounce = Plate::from_exr(&exr, "DiffInd").unwrap();
//! let rest = ["Emit", "DiffDir", "TransDir", "TransInd"]
//!     .iter()
//!     .map(|l| Plate::from_exr(&exr, l).unwrap())
//!     .reduce(|a, b| a.plus(&b))
//!     .unwrap();
//! let graded = glossy
//!     .grade(&Grade { gain: [1.25, 1.1, 0.85], ..Default::default() })
//!     .plus(&bounce.grade(&Grade { gain: [1.6; 3], ..Default::default() }))
//!     .plus(&rest);
//! std::fs::write("out/regraded.png", threers::encode_png(graded.width, graded.height, &graded.to_srgb8(1.0))).unwrap();
//! ```

use crate::loaders::ExrLoader;

/// A linear, premultiplied RGBA image.
#[derive(Debug, Clone, PartialEq)]
pub struct Plate {
    pub width: u32,
    pub height: u32,
    /// `width × height × 4`, top row first.
    pub rgba: Vec<f32>,
}

/// Nuke's Grade, per channel: `(x - blackpoint) / (whitepoint - blackpoint)`,
/// then `lift` raises the blacks and `gain` the whites, then `multiply`,
/// `offset` and `gamma`. Alpha is left alone.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Grade {
    pub blackpoint: [f32; 3],
    pub whitepoint: [f32; 3],
    pub lift: [f32; 3],
    pub gain: [f32; 3],
    pub multiply: [f32; 3],
    pub offset: [f32; 3],
    pub gamma: [f32; 3],
}

impl Default for Grade {
    fn default() -> Self {
        Self {
            blackpoint: [0.0; 3],
            whitepoint: [1.0; 3],
            lift: [0.0; 3],
            gain: [1.0; 3],
            multiply: [1.0; 3],
            offset: [0.0; 3],
            gamma: [1.0; 3],
        }
    }
}

impl Grade {
    /// The grade of one value in channel `c`.
    pub fn apply(&self, c: usize, x: f32) -> f32 {
        let span = self.whitepoint[c] - self.blackpoint[c];
        let a = self.multiply[c] * (self.gain[c] - self.lift[c]) / if span.abs() > 1e-12 { span } else { 1e-12 };
        let b = self.offset[c] + self.lift[c] - a * self.blackpoint[c];
        let y = a * x + b;
        let g = self.gamma[c];
        // Nuke leaves negatives as they are under a gamma.
        if g != 1.0 && y > 0.0 { y.powf(1.0 / g) } else { y }
    }
}

impl Plate {
    pub fn new(width: u32, height: u32) -> Self {
        Self { width, height, rgba: vec![0.0; (width * height * 4) as usize] }
    }

    pub fn from_rgba(width: u32, height: u32, rgba: Vec<f32>) -> Self {
        assert_eq!(rgba.len(), (width * height * 4) as usize, "a plate is width × height × 4");
        Self { width, height, rgba }
    }

    /// Layer `layer` of an EXR (`""` for the plain `R`, `G`, `B`, `A`), at
    /// full precision.
    pub fn from_exr(bytes: &[u8], layer: &str) -> Result<Self, String> {
        let (w, h, v) = ExrLoader::parse_layer_f32(bytes, layer).map_err(|e| format!("layer {layer:?}: {e:?}"))?;
        Ok(Self::from_rgba(w, h, v))
    }

    fn zip(&self, b: &Plate, f: impl Fn(&[f32], &[f32]) -> [f32; 4]) -> Plate {
        assert_eq!((self.width, self.height), (b.width, b.height), "plates of different sizes");
        let rgba = self.rgba.chunks(4).zip(b.rgba.chunks(4)).flat_map(|(x, y)| f(x, y)).collect();
        Plate::from_rgba(self.width, self.height, rgba)
    }

    /// `self + b`, alpha too: summing passes back into a beauty.
    pub fn plus(&self, b: &Plate) -> Plate {
        self.zip(b, |x, y| [x[0] + y[0], x[1] + y[1], x[2] + y[2], x[3] + y[3]])
    }

    /// `self - b`.
    pub fn minus(&self, b: &Plate) -> Plate {
        self.zip(b, |x, y| [x[0] - y[0], x[1] - y[1], x[2] - y[2], x[3] - y[3]])
    }

    /// `self × b`, per channel.
    pub fn multiply(&self, b: &Plate) -> Plate {
        self.zip(b, |x, y| [x[0] * y[0], x[1] * y[1], x[2] * y[2], x[3] * y[3]])
    }

    /// `self` over `b` (premultiplied): `self + b × (1 - self.alpha)`.
    pub fn over(&self, b: &Plate) -> Plate {
        self.zip(b, |x, y| {
            let k = 1.0 - x[3];
            [x[0] + y[0] * k, x[1] + y[1] * k, x[2] + y[2] * k, x[3] + y[3] * k]
        })
    }

    /// Screen: `1 - (1 - self)(1 - b)` on colour, as Nuke does for glows.
    pub fn screen(&self, b: &Plate) -> Plate {
        self.zip(b, |x, y| {
            let s = |a: f32, c: f32| a + c - a * c;
            [s(x[0], y[0]), s(x[1], y[1]), s(x[2], y[2]), s(x[3], y[3])]
        })
    }

    /// Nuke's Keymix: `self` where `mask` is 1, `b` where 0, mixed between.
    /// `mask` is one value a pixel.
    pub fn keymix(&self, b: &Plate, mask: &[f32]) -> Plate {
        assert_eq!(mask.len(), (self.width * self.height) as usize, "a mask is one value a pixel");
        let mut out = b.clone();
        for (i, &m) in mask.iter().enumerate() {
            let m = m.clamp(0.0, 1.0);
            for c in 0..4 {
                out.rgba[i * 4 + c] = b.rgba[i * 4 + c] + (self.rgba[i * 4 + c] - b.rgba[i * 4 + c]) * m;
            }
        }
        out
    }

    /// The grade, on colour; alpha kept. On premultiplied colour, as Nuke's
    /// Grade without unpremult.
    pub fn grade(&self, grade: &Grade) -> Plate {
        let mut out = self.clone();
        for p in out.rgba.chunks_mut(4) {
            for c in 0..3 {
                p[c] = grade.apply(c, p[c]);
            }
        }
        out
    }

    /// Saturation about Rec. 709 luminance: 0 grey, 1 as it is.
    pub fn saturation(&self, amount: f32) -> Plate {
        let mut out = self.clone();
        for p in out.rgba.chunks_mut(4) {
            let l = 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2];
            for c in 0..3 {
                p[c] = l + (p[c] - l) * amount;
            }
        }
        out
    }

    /// Multiply colour and alpha by a mask: a cut-out.
    pub fn cut(&self, mask: &[f32]) -> Plate {
        let mut out = self.clone();
        for (p, &m) in out.rgba.chunks_mut(4).zip(mask) {
            for v in p.iter_mut() {
                *v *= m;
            }
        }
        out
    }

    /// Defocus by depth, as Nuke's ZDefocus does in its simplest mode: each
    /// pixel spread over a disc of radius `scale × |1/focus − 1/z|` pixels
    /// (the thin lens's circle of confusion, up to its constant), at most
    /// `max_radius`. `z` is a value a pixel, distance from the camera plane
    /// (the EXR's `Z`); infinite is the far background.
    ///
    /// A scatter: a pixel's light is shared evenly over its disc (the part in
    /// the frame), so light is kept, and a sharp pixel in front of a blurred
    /// one stays sharp. A pass over every disc: for previews and stills, not
    /// for large radii on large frames.
    pub fn defocus(&self, z: &[f32], focus: f32, scale: f32, max_radius: f32) -> Plate {
        let (w, h) = (self.width as i32, self.height as i32);
        assert_eq!(z.len(), (w * h) as usize, "a depth a pixel");
        let mut sum = vec![0.0f32; self.rgba.len()];
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) as usize;
                let inv = if z[i].is_finite() && z[i] > 0.0 { 1.0 / z[i] } else { 0.0 };
                let r = (scale * (1.0 / focus.max(1e-6) - inv).abs()).min(max_radius);
                let ri = r.ceil() as i32;
                // The disc's pixels inside the frame, for each one's share:
                // light that would fall off the edge stays in.
                let mut taps = 0.0f32;
                for dy in -ri..=ri {
                    for dx in -ri..=ri {
                        let (tx, ty) = (x + dx, y + dy);
                        if tx >= 0 && ty >= 0 && tx < w && ty < h {
                            taps += disc(dx, dy, r);
                        }
                    }
                }
                let share = 1.0 / taps.max(1.0);
                for dy in -ri..=ri {
                    for dx in -ri..=ri {
                        let k = disc(dx, dy, r) * share;
                        let (tx, ty) = (x + dx, y + dy);
                        if k == 0.0 || tx < 0 || ty < 0 || tx >= w || ty >= h {
                            continue;
                        }
                        let j = (ty * w + tx) as usize;
                        for c in 0..4 {
                            sum[j * 4 + c] += self.rgba[i * 4 + c] * k;
                        }
                    }
                }
            }
        }
        Plate::from_rgba(self.width, self.height, sum)
    }

    /// Display bytes: `exposure` times, clipped to 1, sRGB-encoded, alpha
    /// kept linear.
    pub fn to_srgb8(&self, exposure: f32) -> Vec<u8> {
        let enc = |c: f32| {
            let c = (c * exposure).clamp(0.0, 1.0);
            let s = if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 };
            (s * 255.0).round() as u8
        };
        self.rgba
            .chunks(4)
            .flat_map(|p| [enc(p[0]), enc(p[1]), enc(p[2]), (p[3].clamp(0.0, 1.0) * 255.0).round() as u8])
            .collect()
    }
}

/// A pixel's share of a disc of radius `r` (at least the centre pixel).
fn disc(dx: i32, dy: i32, r: f32) -> f32 {
    if dx == 0 && dy == 0 {
        return 1.0;
    }
    let d = ((dx * dx + dy * dy) as f32).sqrt();
    (r + 0.5 - d).clamp(0.0, 1.0)
}

/// The matte for Cryptomatte ID `id` from an EXR's layers `prefix00`,
/// `prefix01`, … (`"CryptoObject"`): per pixel, the coverage of every rank
/// holding that ID. With [`crate::raytrace::cryptomatte::crypto_id`] for
/// the ID of a name.
pub fn cryptomatte_matte(bytes: &[u8], prefix: &str, id: f32) -> Result<Vec<f32>, String> {
    let mut matte: Option<Vec<f32>> = None;
    for layer in 0.. {
        let name = format!("{prefix}{layer:02}");
        let Ok((w, h, v)) = ExrLoader::parse_layer_f32(bytes, &name) else { break };
        let m = matte.get_or_insert_with(|| vec![0.0; (w * h) as usize]);
        for (i, p) in v.chunks(4).enumerate() {
            for (rank_id, cov) in [(p[0], p[1]), (p[2], p[3])] {
                if rank_id.to_bits() == id.to_bits() {
                    m[i] += cov;
                }
            }
        }
    }
    matte.ok_or_else(|| format!("no {prefix}00 layer"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(w: u32, h: u32, c: [f32; 4]) -> Plate {
        Plate::from_rgba(w, h, c.repeat((w * h) as usize))
    }

    #[test]
    fn a_default_grade_changes_nothing_and_gain_scales_whites() {
        let p = flat(2, 2, [0.2, 0.5, 2.0, 1.0]);
        assert_eq!(p.grade(&Grade::default()), p);
        let g = Grade { gain: [2.0, 1.0, 0.5], ..Default::default() };
        let out = p.grade(&g);
        assert_eq!(&out.rgba[..4], &[0.4, 0.5, 1.0, 1.0]);
        // Lift raises black and leaves white.
        let l = Grade { lift: [0.1; 3], ..Default::default() };
        assert!((l.apply(0, 0.0) - 0.1).abs() < 1e-6 && (l.apply(0, 1.0) - 1.0).abs() < 1e-6);
        // Blackpoint and whitepoint map to 0 and 1.
        let bw = Grade { blackpoint: [0.2; 3], whitepoint: [0.6; 3], ..Default::default() };
        assert!(bw.apply(1, 0.2).abs() < 1e-6 && (bw.apply(1, 0.6) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn over_keymix_and_plus() {
        let a = flat(1, 1, [0.5, 0.0, 0.0, 0.5]);
        let b = flat(1, 1, [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(a.over(&b).rgba, vec![0.5, 0.0, 0.5, 1.0]);
        assert_eq!(a.plus(&b).rgba, vec![0.5, 0.0, 1.0, 1.5]);
        assert_eq!(a.keymix(&b, &[0.25]).rgba, vec![0.125, 0.0, 0.75, 0.875]);
    }

    /// Defocus keeps the light, leaves the focal plane sharp, and spreads a
    /// point off it over a disc of the expected size.
    #[test]
    fn defocus_spreads_off_focus_points_and_keeps_light() {
        let (w, h) = (41u32, 41u32);
        let mut p = Plate::new(w, h);
        let centre = ((20 * w + 20) * 4) as usize;
        p.rgba[centre..centre + 4].copy_from_slice(&[1.0, 1.0, 1.0, 1.0]);
        let total = |q: &Plate| q.rgba.iter().step_by(4).sum::<f32>();
        // In focus: unchanged.
        let sharp = p.defocus(&vec![5.0; (w * h) as usize], 5.0, 100.0, 20.0);
        assert!((sharp.rgba[centre] - 1.0).abs() < 1e-6);
        // At z 10, focus 5: radius 100 × (1/5 − 1/10) = 10 pixels.
        let soft = p.defocus(&vec![10.0; (w * h) as usize], 5.0, 100.0, 20.0);
        assert!((total(&soft) - 1.0).abs() < 1e-4, "light {}", total(&soft));
        let at = |x: u32, y: u32| soft.rgba[((y * w + x) * 4) as usize];
        assert!(at(20 + 9, 20) > 0.0 && at(20 + 12, 20) == 0.0, "radius wrong: {} {}", at(29, 20), at(32, 20));
        assert!((at(20, 20) - at(20, 25)).abs() < 1e-6, "not an even disc");
    }
}
