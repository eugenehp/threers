//! Compositing render passes, the operations a VFX artist takes a
//! multi-layer EXR into Nuke for: pull layers out of the file, grade each,
//! sum them back, cut objects out by a matte or a Cryptomatte ID, defocus by
//! depth, and lay one image over another — with Nuke's Merge operations
//! (min, max, difference, divide, overlay, soft light, in, out, atop),
//! premultiplying, Gaussian blur, glow, and erode and dilate for mattes.
//!
//! With the `rlx` feature, convolution by FFT on rlx: any point-spread
//! function ([`Psf`]: Gaussian, an aperture's disc or polygon, a lens's
//! bloom with diffraction spikes) at a cost that does not grow with its
//! size — `Plate::convolve`, a convolution bloom
//! (`Plate::fft_bloom`), and a layered ZDefocus (`Plate::zdefocus`)
//! that keeps a sharp subject clean of the blurred background behind it.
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
        let a = self.multiply[c] * (self.gain[c] - self.lift[c])
            / if span.abs() > 1e-12 { span } else { 1e-12 };
        let b = self.offset[c] + self.lift[c] - a * self.blackpoint[c];
        let y = a * x + b;
        let g = self.gamma[c];
        // Nuke leaves negatives as they are under a gamma.
        if g != 1.0 && y > 0.0 {
            y.powf(1.0 / g)
        } else {
            y
        }
    }
}

impl Plate {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            rgba: vec![0.0; (width * height * 4) as usize],
        }
    }

    pub fn from_rgba(width: u32, height: u32, rgba: Vec<f32>) -> Self {
        assert_eq!(
            rgba.len(),
            (width * height * 4) as usize,
            "a plate is width × height × 4"
        );
        Self {
            width,
            height,
            rgba,
        }
    }

    /// Layer `layer` of an EXR (`""` for the plain `R`, `G`, `B`, `A`), at
    /// full precision.
    pub fn from_exr(bytes: &[u8], layer: &str) -> Result<Self, String> {
        let (w, h, v) = ExrLoader::parse_layer_f32(bytes, layer)
            .map_err(|e| format!("layer {layer:?}: {e:?}"))?;
        Ok(Self::from_rgba(w, h, v))
    }

    fn zip(&self, b: &Plate, f: impl Fn(&[f32], &[f32]) -> [f32; 4]) -> Plate {
        assert_eq!(
            (self.width, self.height),
            (b.width, b.height),
            "plates of different sizes"
        );
        let rgba = self
            .rgba
            .chunks(4)
            .zip(b.rgba.chunks(4))
            .flat_map(|(x, y)| f(x, y))
            .collect();
        Plate::from_rgba(self.width, self.height, rgba)
    }

    /// `self + b`, alpha too: summing passes back into a beauty.
    pub fn plus(&self, b: &Plate) -> Plate {
        self.zip(b, |x, y| {
            [x[0] + y[0], x[1] + y[1], x[2] + y[2], x[3] + y[3]]
        })
    }

    /// `self - b`.
    pub fn minus(&self, b: &Plate) -> Plate {
        self.zip(b, |x, y| {
            [x[0] - y[0], x[1] - y[1], x[2] - y[2], x[3] - y[3]]
        })
    }

    /// `self × b`, per channel.
    pub fn multiply(&self, b: &Plate) -> Plate {
        self.zip(b, |x, y| {
            [x[0] * y[0], x[1] * y[1], x[2] * y[2], x[3] * y[3]]
        })
    }

    /// `self` over `b` (premultiplied): `self + b × (1 - self.alpha)`.
    pub fn over(&self, b: &Plate) -> Plate {
        self.zip(b, |x, y| {
            let k = 1.0 - x[3];
            [
                x[0] + y[0] * k,
                x[1] + y[1] * k,
                x[2] + y[2] * k,
                x[3] + y[3] * k,
            ]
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
        assert_eq!(
            mask.len(),
            (self.width * self.height) as usize,
            "a mask is one value a pixel"
        );
        let mut out = b.clone();
        for (i, &m) in mask.iter().enumerate() {
            let m = m.clamp(0.0, 1.0);
            for c in 0..4 {
                out.rgba[i * 4 + c] =
                    b.rgba[i * 4 + c] + (self.rgba[i * 4 + c] - b.rgba[i * 4 + c]) * m;
            }
        }
        out
    }

    /// The grade, on colour; alpha kept. On premultiplied colour, as Nuke's
    /// Grade without unpremult.
    pub fn grade(&self, grade: &Grade) -> Plate {
        let mut out = self.clone();
        for p in out.rgba.chunks_mut(4) {
            for (c, v) in p.iter_mut().take(3).enumerate() {
                *v = grade.apply(c, *v);
            }
        }
        out
    }

    /// Saturation about Rec. 709 luminance: 0 grey, 1 as it is.
    pub fn saturation(&self, amount: f32) -> Plate {
        let mut out = self.clone();
        for p in out.rgba.chunks_mut(4) {
            let l = 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2];
            for v in &mut p[..3] {
                *v = l + (*v - l) * amount;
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
                let inv = if z[i].is_finite() && z[i] > 0.0 {
                    1.0 / z[i]
                } else {
                    0.0
                };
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
            let s = if c <= 0.003_130_8 {
                c * 12.92
            } else {
                1.055 * c.powf(1.0 / 2.4) - 0.055
            };
            (s * 255.0).round() as u8
        };
        self.rgba
            .chunks(4)
            .flat_map(|p| {
                [
                    enc(p[0]),
                    enc(p[1]),
                    enc(p[2]),
                    (p[3].clamp(0.0, 1.0) * 255.0).round() as u8,
                ]
            })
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

// ---------------------------------------------------------------------------
// More of Nuke's Merge, mattes, blur and glow — everywhere.

/// Nuke's Merge operations beyond plus, minus, multiply, over and screen,
/// premultiplied as Nuke's are.
impl Plate {
    /// Per channel, the smaller.
    pub fn min(&self, b: &Plate) -> Plate {
        self.zip(b, |x, y| {
            [
                x[0].min(y[0]),
                x[1].min(y[1]),
                x[2].min(y[2]),
                x[3].min(y[3]),
            ]
        })
    }

    /// Per channel, the larger.
    pub fn max(&self, b: &Plate) -> Plate {
        self.zip(b, |x, y| {
            [
                x[0].max(y[0]),
                x[1].max(y[1]),
                x[2].max(y[2]),
                x[3].max(y[3]),
            ]
        })
    }

    /// `|self − b|`, alpha `self + b − self·b`: what changed between two
    /// renders.
    pub fn difference(&self, b: &Plate) -> Plate {
        self.zip(b, |x, y| {
            [
                (x[0] - y[0]).abs(),
                (x[1] - y[1]).abs(),
                (x[2] - y[2]).abs(),
                x[3] + y[3] - x[3] * y[3],
            ]
        })
    }

    /// `self / b`, 0 where `b` is not positive (Nuke's divide).
    pub fn divide(&self, b: &Plate) -> Plate {
        let d = |a: f32, c: f32| if c > 0.0 { a / c } else { 0.0 };
        self.zip(b, |x, y| {
            [d(x[0], y[0]), d(x[1], y[1]), d(x[2], y[2]), d(x[3], y[3])]
        })
    }

    /// Overlay, `self` the top: multiply where `b` is under 0.5, screen
    /// above.
    pub fn overlay(&self, b: &Plate) -> Plate {
        let o = |a: f32, c: f32| {
            if c <= 0.5 {
                2.0 * a * c
            } else {
                1.0 - 2.0 * (1.0 - a) * (1.0 - c)
            }
        };
        self.zip(b, |x, y| {
            [
                o(x[0], y[0]),
                o(x[1], y[1]),
                o(x[2], y[2]),
                x[3] + y[3] - x[3] * y[3],
            ]
        })
    }

    /// Soft light, `self` the top (the W3C formula): a gentle overlay.
    pub fn soft_light(&self, b: &Plate) -> Plate {
        let s = |a: f32, c: f32| {
            if a <= 0.5 {
                c - (1.0 - 2.0 * a) * c * (1.0 - c)
            } else {
                let d = if c <= 0.25 {
                    ((16.0 * c - 12.0) * c + 4.0) * c
                } else {
                    c.max(0.0).sqrt()
                };
                c + (2.0 * a - 1.0) * (d - c)
            }
        };
        self.zip(b, |x, y| {
            [
                s(x[0], y[0]),
                s(x[1], y[1]),
                s(x[2], y[2]),
                x[3] + y[3] - x[3] * y[3],
            ]
        })
    }

    /// Porter–Duff in: `self` where `b` is, `self × b.alpha`.
    pub fn inside(&self, b: &Plate) -> Plate {
        self.zip(b, |x, y| {
            [x[0] * y[3], x[1] * y[3], x[2] * y[3], x[3] * y[3]]
        })
    }

    /// Porter–Duff out: `self` where `b` is not, `self × (1 − b.alpha)`.
    pub fn outside(&self, b: &Plate) -> Plate {
        self.zip(b, |x, y| {
            let k = 1.0 - y[3];
            [x[0] * k, x[1] * k, x[2] * k, x[3] * k]
        })
    }

    /// Porter–Duff atop: `self` over `b`, only where `b` is.
    pub fn atop(&self, b: &Plate) -> Plate {
        self.zip(b, |x, y| {
            let k = 1.0 - x[3];
            [
                x[0] * y[3] + y[0] * k,
                x[1] * y[3] + y[1] * k,
                x[2] * y[3] + y[2] * k,
                y[3],
            ]
        })
    }

    /// Colour times alpha: straight to premultiplied.
    pub fn premultiply(&self) -> Plate {
        let mut out = self.clone();
        for p in out.rgba.chunks_mut(4) {
            for c in 0..3 {
                p[c] *= p[3];
            }
        }
        out
    }

    /// Colour over alpha where alpha is positive: premultiplied to straight,
    /// for a grade that must not darken soft edges.
    pub fn unpremultiply(&self) -> Plate {
        let mut out = self.clone();
        for p in out.rgba.chunks_mut(4) {
            if p[3] > 0.0 {
                for c in 0..3 {
                    p[c] /= p[3];
                }
            }
        }
        out
    }

    /// A Gaussian blur of `sigma` pixels, all four channels, separable: a
    /// pass along rows then one down columns, each to three sigma. Edges
    /// clamp, so the frame's border does not darken.
    pub fn blur(&self, sigma: f32) -> Plate {
        if sigma <= 0.0 {
            return self.clone();
        }
        let r = (sigma * 3.0).ceil() as i32;
        let taps: Vec<f32> = (-r..=r)
            .map(|i| (-(i * i) as f32 / (2.0 * sigma * sigma)).exp())
            .collect();
        let total: f32 = taps.iter().sum();
        let taps: Vec<f32> = taps.iter().map(|t| t / total).collect();
        let (w, h) = (self.width as i32, self.height as i32);
        let pass = |src: &[f32], horizontal: bool| -> Vec<f32> {
            let mut dst = vec![0.0f32; src.len()];
            for y in 0..h {
                for x in 0..w {
                    let mut acc = [0.0f32; 4];
                    for (k, t) in taps.iter().enumerate() {
                        let o = k as i32 - r;
                        let (sx, sy) = if horizontal {
                            ((x + o).clamp(0, w - 1), y)
                        } else {
                            (x, (y + o).clamp(0, h - 1))
                        };
                        let j = ((sy * w + sx) * 4) as usize;
                        for c in 0..4 {
                            acc[c] += src[j + c] * t;
                        }
                    }
                    let i = ((y * w + x) * 4) as usize;
                    dst[i..i + 4].copy_from_slice(&acc);
                }
            }
            dst
        };
        let rows = pass(&self.rgba, true);
        Plate::from_rgba(self.width, self.height, pass(&rows, false))
    }

    /// A glow: what is brighter than `threshold` (by luminance, the excess
    /// kept in proportion), blurred `sigma` pixels and added back by `gain`.
    pub fn glow(&self, threshold: f32, sigma: f32, gain: f32) -> Plate {
        let mut bright = self.clone();
        for p in bright.rgba.chunks_mut(4) {
            let l = 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2];
            let k = if l > threshold {
                (l - threshold) / l.max(1e-6)
            } else {
                0.0
            };
            for v in &mut p[..3] {
                *v *= k;
            }
            p[3] = 0.0;
        }
        let halo = bright.blur(sigma);
        self.zip(&halo, |x, y| {
            [
                x[0] + y[0] * gain,
                x[1] + y[1] * gain,
                x[2] + y[2] * gain,
                x[3],
            ]
        })
    }
}

/// A matte eroded by `radius` pixels: each value the smallest within a disc
/// of that radius — the edge pulled in, as Nuke's Erode (filter) does.
pub fn erode(mask: &[f32], width: u32, height: u32, radius: f32) -> Vec<f32> {
    morph(mask, width, height, radius, f32::min, f32::INFINITY)
}

/// A matte dilated by `radius` pixels: each value the largest within a disc.
pub fn dilate(mask: &[f32], width: u32, height: u32, radius: f32) -> Vec<f32> {
    morph(mask, width, height, radius, f32::max, f32::NEG_INFINITY)
}

fn morph(
    mask: &[f32],
    width: u32,
    height: u32,
    radius: f32,
    pick: fn(f32, f32) -> f32,
    start: f32,
) -> Vec<f32> {
    assert_eq!(
        mask.len(),
        (width * height) as usize,
        "a matte is one value a pixel"
    );
    let (w, h) = (width as i32, height as i32);
    let r = radius.max(0.0);
    let ri = r.ceil() as i32;
    let mut out = vec![0.0f32; mask.len()];
    for y in 0..h {
        for x in 0..w {
            let mut v = start;
            for dy in -ri..=ri {
                for dx in -ri..=ri {
                    if ((dx * dx + dy * dy) as f32) > r * r + 1e-3 {
                        continue;
                    }
                    let (sx, sy) = (x + dx, y + dy);
                    if sx >= 0 && sy >= 0 && sx < w && sy < h {
                        v = pick(v, mask[(sy * w + sx) as usize]);
                    }
                }
            }
            out[(y * w + x) as usize] = v;
        }
    }
    out
}

/// A point-spread function: the shape one point of light spreads into, for
/// `FftConvolver` and `Plate::convolve` (`rlx` feature). Odd-sized, centred, summing to
/// 1 (light kept).
#[derive(Debug, Clone, PartialEq)]
pub struct Psf {
    /// Odd: the centre is pixel `(size / 2, size / 2)`.
    pub size: u32,
    pub weights: Vec<f32>,
}

impl Psf {
    fn from_fn(radius: u32, f: impl Fn(f32, f32) -> f32) -> Self {
        let size = radius * 2 + 1;
        let c = radius as f32;
        let mut weights: Vec<f32> = (0..size * size)
            .map(|i| f((i % size) as f32 - c, (i / size) as f32 - c).max(0.0))
            .collect();
        let total: f32 = weights.iter().sum();
        if total > 0.0 {
            for w in &mut weights {
                *w /= total;
            }
        } else {
            weights[(size * size / 2) as usize] = 1.0;
        }
        Self { size, weights }
    }

    /// A Gaussian of `sigma` pixels, out to three sigma.
    pub fn gaussian(sigma: f32) -> Self {
        let s = sigma.max(1e-3);
        Self::from_fn((s * 3.0).ceil() as u32, |x, y| {
            (-(x * x + y * y) / (2.0 * s * s)).exp()
        })
    }

    /// A lens aperture `radius` pixels across: a disc, or with `blades` of 3
    /// and up the polygon they leave, turned by `rotation` radians — the
    /// shape out-of-focus light takes. Antialiased at its edge.
    pub fn aperture(radius: f32, blades: u32, rotation: f32) -> Self {
        let r = radius.max(0.5);
        Self::from_fn(r.ceil() as u32 + 1, move |x, y| {
            let d = (x * x + y * y).sqrt();
            let edge = if blades >= 3 {
                let seg = std::f32::consts::TAU / blades as f32;
                let a = y.atan2(x) - rotation;
                let local = a - seg * (a / seg).floor() - seg * 0.5;
                r * (seg * 0.5).cos() / local.cos()
            } else {
                r
            };
            (edge + 0.5 - d).clamp(0.0, 1.0)
        })
    }

    /// A physically shaped bloom out to `radius` pixels: a tight core, the
    /// long `1 / r²` tail light scattered in the lens has, and `spikes`
    /// diffraction spikes (0 none) of `spike_gain` — what a bright light
    /// looks like through real glass.
    pub fn bloom(radius: u32, spikes: u32, spike_gain: f32) -> Self {
        Self::from_fn(radius, move |x, y| {
            let d2 = x * x + y * y;
            let core = (-d2 / 2.0).exp();
            let tail = 0.02 / (1.0 + d2 * 0.25);
            let mut spike = 0.0;
            if spikes > 0 {
                let a = y.atan2(x);
                let d = d2.sqrt();
                for k in 0..spikes {
                    let s = k as f32 * std::f32::consts::TAU / spikes as f32;
                    let off = (a - s).sin().abs() * d;
                    spike += (-off * off * 2.0).exp() * (-d / radius.max(1) as f32 * 3.0).exp();
                }
            }
            core + tail + spike * spike_gain * 0.01
        })
    }
}

/// A 2D FFT convolution with one point-spread function, on rlx's FFT: the
/// graphs compiled once for plates of one size, and the kernel's spectrum
/// kept, so each [`apply`](Self::apply) is a forward transform, a product
/// and an inverse. Linear, not circular: the plate is padded to a power of
/// two past the kernel's reach, so nothing wraps from one edge to the other.
/// Light beyond the frame's edge is lost, as in a real lens.
#[cfg(feature = "rlx")]
pub struct FftConvolver {
    width: u32,
    height: u32,
    rows: usize,
    cols: usize,
    forward: crate::rlx::GraphRunner,
    inverse: crate::rlx::GraphRunner,
    spectrum: Vec<f32>,
    radius: usize,
}

#[cfg(feature = "rlx")]
impl FftConvolver {
    /// For plates `width × height`, on `device` (`crate::rlx::preferred_device()`).
    pub fn new(width: u32, height: u32, psf: &Psf, device: ::rlx::Device) -> Self {
        let radius = (psf.size / 2) as usize;
        let rows = (height as usize + radius * 2).next_power_of_two();
        let cols = (width as usize + radius * 2).next_power_of_two();
        let graph = |channels: usize, inverse: bool| {
            let mut g = ::rlx::Graph::new(if inverse { "ifft2" } else { "fft2" });
            let x = g.input(
                "x",
                ::rlx::Shape::new(&[channels, rows, cols], ::rlx::DType::C64),
            );
            let y = g.fftn(x, &[1, 2], inverse);
            g.set_outputs(vec![y]);
            g
        };
        let mut kernel_fft = crate::rlx::GraphRunner::new(graph(1, false), device);
        // The kernel wrapped about the origin, so the product convolves it
        // centred.
        let mut k = vec![0.0f32; rows * cols * 2];
        let s = psf.size as usize;
        for ky in 0..s {
            for kx in 0..s {
                let y = (ky as isize - radius as isize).rem_euclid(rows as isize) as usize;
                let x = (kx as isize - radius as isize).rem_euclid(cols as isize) as usize;
                k[(y * cols + x) * 2] = psf.weights[ky * s + kx];
            }
        }
        let spectrum = kernel_fft.run_flat(&[("x", &k)]).remove(0);
        Self {
            width,
            height,
            rows,
            cols,
            forward: crate::rlx::GraphRunner::new(graph(4, false), device),
            inverse: crate::rlx::GraphRunner::new(graph(4, true), device),
            spectrum,
            radius,
        }
    }

    /// `plate` convolved, all four channels.
    pub fn apply(&mut self, plate: &Plate) -> Plate {
        assert_eq!(
            (plate.width, plate.height),
            (self.width, self.height),
            "a convolver is for one size"
        );
        let (rows, cols, r) = (self.rows, self.cols, self.radius);
        let plane = rows * cols;
        // Four complex planes, the plate placed `radius` in so its blur has
        // room on every side.
        let mut x = vec![0.0f32; 4 * plane * 2];
        for py in 0..self.height as usize {
            for px in 0..self.width as usize {
                let src = (py * self.width as usize + px) * 4;
                for c in 0..4 {
                    x[(c * plane + (py + r) * cols + px + r) * 2] = plate.rgba[src + c];
                }
            }
        }
        let mut f = self.forward.run_flat(&[("x", &x)]).remove(0);
        for c in 0..4 {
            for i in 0..plane {
                let j = (c * plane + i) * 2;
                let (a, b) = (f[j], f[j + 1]);
                let (kr, ki) = (self.spectrum[i * 2], self.spectrum[i * 2 + 1]);
                f[j] = a * kr - b * ki;
                f[j + 1] = a * ki + b * kr;
            }
        }
        let y = self.inverse.run_flat(&[("x", &f)]).remove(0);
        // rlx's inverse is unnormalised: divide by the transform's size.
        let scale = 1.0 / plane as f32;
        let mut out = Plate::new(self.width, self.height);
        for py in 0..self.height as usize {
            for px in 0..self.width as usize {
                let dst = (py * self.width as usize + px) * 4;
                for c in 0..4 {
                    out.rgba[dst + c] = y[(c * plane + (py + r) * cols + px + r) * 2] * scale;
                }
            }
        }
        out
    }
}

#[cfg(feature = "rlx")]
impl Plate {
    /// Convolved with `psf` by FFT on rlx — any kernel, at a cost that does
    /// not grow with its size. For many plates of one size, keep an
    /// [`FftConvolver`].
    pub fn convolve(&self, psf: &Psf) -> Plate {
        FftConvolver::new(self.width, self.height, psf, crate::rlx::preferred_device()).apply(self)
    }

    /// A convolution bloom: what is over `threshold` (by luminance, the
    /// excess kept) spread by `psf` — [`Psf::bloom`] for a lens's own — and
    /// added back by `gain`.
    pub fn fft_bloom(&self, threshold: f32, psf: &Psf, gain: f32) -> Plate {
        let mut bright = self.clone();
        for p in bright.rgba.chunks_mut(4) {
            let l = 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2];
            let k = if l > threshold {
                (l - threshold) / l.max(1e-6)
            } else {
                0.0
            };
            for v in &mut p[..3] {
                *v *= k;
            }
            p[3] = 0.0;
        }
        let halo = bright.convolve(psf);
        self.zip(&halo, |x, y| {
            [
                x[0] + y[0] * gain,
                x[1] + y[1] * gain,
                x[2] + y[2] * gain,
                x[3],
            ]
        })
    }

    /// Defocus by depth in `layers` bands, as Nuke's ZDefocus does in its
    /// layered mode: depth is cut into bands evenly spaced in `1/z` (so each
    /// has one circle of confusion, `scale × |1/focus − 1/z|` pixels, at
    /// most `max_radius`), each band blurred by an aperture of that size
    /// (`blades`, 0 for round) by FFT, and the bands laid over one another
    /// from the back. A blurred foreground spreads over what is behind it
    /// and the background never bleeds onto a sharp subject — where
    /// [`defocus`](Self::defocus), a scatter, costs a disc per pixel.
    pub fn zdefocus(
        &self,
        z: &[f32],
        focus: f32,
        scale: f32,
        max_radius: f32,
        layers: u32,
        blades: u32,
    ) -> Plate {
        assert_eq!(
            z.len(),
            (self.width * self.height) as usize,
            "a depth a pixel"
        );
        let inv: Vec<f32> = z
            .iter()
            .map(|&d| {
                if d.is_finite() && d > 0.0 {
                    1.0 / d
                } else {
                    0.0
                }
            })
            .collect();
        let (lo, hi) = inv
            .iter()
            .fold((f32::INFINITY, f32::NEG_INFINITY), |(a, b), &v| {
                (a.min(v), b.max(v))
            });
        let n = layers.max(1) as usize;
        let span = (hi - lo).max(1e-9);
        let band_of = |v: f32| (((v - lo) / span) * n as f32).floor().min(n as f32 - 1.0) as usize;
        let device = crate::rlx::preferred_device();
        let mut out = Plate::new(self.width, self.height);
        // Back (small 1/z) to front.
        for band in 0..n {
            let mut layer = Plate::new(self.width, self.height);
            let (mut sum, mut count) = (0.0f64, 0usize);
            for (i, &v) in inv.iter().enumerate() {
                if band_of(v) == band {
                    layer.rgba[i * 4..i * 4 + 4].copy_from_slice(&self.rgba[i * 4..i * 4 + 4]);
                    sum += v as f64;
                    count += 1;
                }
            }
            if count == 0 {
                continue;
            }
            // The band's circle from the depths actually in it, not its
            // middle: a subject in focus at a band's edge stays sharp.
            let mean = (sum / count as f64) as f32;
            let r = (scale * (1.0 / focus.max(1e-6) - mean).abs()).min(max_radius);
            let blurred = if r < 0.5 {
                layer
            } else {
                FftConvolver::new(
                    self.width,
                    self.height,
                    &Psf::aperture(r, blades, 0.0),
                    device,
                )
                .apply(&layer)
            };
            out = blurred.over(&out);
        }
        out
    }
}

/// The matte for Cryptomatte ID `id` from an EXR's layers `prefix00`,
/// `prefix01`, … (`"CryptoObject"`): per pixel, the coverage of every rank
/// holding that ID. With `raytrace::cryptomatte::crypto_id` for
/// the ID of a name.
pub fn cryptomatte_matte(bytes: &[u8], prefix: &str, id: f32) -> Result<Vec<f32>, String> {
    let mut matte: Option<Vec<f32>> = None;
    for layer in 0.. {
        let name = format!("{prefix}{layer:02}");
        let Ok((w, h, v)) = ExrLoader::parse_layer_f32(bytes, &name) else {
            break;
        };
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
        let g = Grade {
            gain: [2.0, 1.0, 0.5],
            ..Default::default()
        };
        let out = p.grade(&g);
        assert_eq!(&out.rgba[..4], &[0.4, 0.5, 1.0, 1.0]);
        // Lift raises black and leaves white.
        let l = Grade {
            lift: [0.1; 3],
            ..Default::default()
        };
        assert!((l.apply(0, 0.0) - 0.1).abs() < 1e-6 && (l.apply(0, 1.0) - 1.0).abs() < 1e-6);
        // Blackpoint and whitepoint map to 0 and 1.
        let bw = Grade {
            blackpoint: [0.2; 3],
            whitepoint: [0.6; 3],
            ..Default::default()
        };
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
        assert!(
            at(20 + 9, 20) > 0.0 && at(20 + 12, 20) == 0.0,
            "radius wrong: {} {}",
            at(29, 20),
            at(32, 20)
        );
        assert!((at(20, 20) - at(20, 25)).abs() < 1e-6, "not an even disc");
    }

    /// The merges against hand-worked values.
    #[test]
    fn merges_premultiply_and_porter_duff() {
        let a = flat(1, 1, [0.6, 0.2, 0.0, 0.8]);
        let b = flat(1, 1, [0.3, 0.4, 1.0, 0.5]);
        assert_eq!(a.min(&b).rgba, vec![0.3, 0.2, 0.0, 0.5]);
        assert_eq!(a.max(&b).rgba, vec![0.6, 0.4, 1.0, 0.8]);
        let d = a.difference(&b).rgba;
        assert!((d[0] - 0.3).abs() < 1e-6 && (d[3] - 0.9).abs() < 1e-6);
        assert_eq!(a.inside(&b).rgba, vec![0.3, 0.1, 0.0, 0.4]);
        let o = a.outside(&b).rgba;
        assert!((o[0] - 0.3).abs() < 1e-6 && (o[3] - 0.4).abs() < 1e-6);
        let at = a.atop(&b).rgba;
        assert!((at[0] - (0.6 * 0.5 + 0.3 * 0.2)).abs() < 1e-6 && (at[3] - 0.5).abs() < 1e-6);
        // Overlay and soft light leave mid-grey over mid-grey alone.
        let g = flat(1, 1, [0.5, 0.5, 0.5, 1.0]);
        assert!((g.overlay(&g).rgba[0] - 0.5).abs() < 1e-6);
        assert!((g.soft_light(&g).rgba[0] - 0.5).abs() < 1e-6);
        // Unpremultiply undoes premultiply where alpha is positive.
        let s = flat(1, 1, [0.4, 0.2, 0.1, 0.5]);
        let back = s.premultiply().unpremultiply().rgba;
        assert!(back.iter().zip(&s.rgba).all(|(x, y)| (x - y).abs() < 1e-6));
    }

    /// Blur keeps light and spreads a point; glow brightens around a hot
    /// pixel and leaves a frame under the threshold alone; erode and dilate
    /// move a matte's edge by their radius.
    #[test]
    fn blur_glow_erode_dilate() {
        let (w, h) = (21u32, 21u32);
        let mut p = Plate::new(w, h);
        let centre = ((10 * w + 10) * 4) as usize;
        p.rgba[centre..centre + 4].copy_from_slice(&[4.0, 4.0, 4.0, 1.0]);
        let total = |q: &Plate| q.rgba.iter().step_by(4).sum::<f32>();
        let b = p.blur(2.0);
        assert!(
            (total(&b) - 4.0).abs() < 1e-3,
            "blur lost light: {}",
            total(&b)
        );
        assert!(
            b.rgba[centre] < 1.0 && b.rgba[centre + 8] > 0.0,
            "blur did not spread"
        );
        let gl = p.glow(1.0, 2.0, 1.0);
        assert!(gl.rgba[centre + 8] > 0.0, "no glow beside the hot pixel");
        let dim = flat(3, 3, [0.5, 0.5, 0.5, 1.0]);
        assert_eq!(dim.glow(1.0, 2.0, 1.0), dim, "glow under the threshold");
        let mut m = vec![0.0f32; (w * h) as usize];
        for y in 5..16 {
            for x in 5..16 {
                m[(y * w + x) as usize] = 1.0;
            }
        }
        let e = erode(&m, w, h, 2.0);
        assert!(
            e[(10 * w + 6) as usize] == 0.0 && e[(10 * w + 7) as usize] == 1.0,
            "erode by 2"
        );
        let d = dilate(&m, w, h, 2.0);
        assert!(
            d[(10 * w + 3) as usize] == 1.0 && d[(10 * w + 2) as usize] == 0.0,
            "dilate by 2"
        );
    }

    /// Point-spread functions keep light and take their shape: an aperture
    /// of six blades is narrower across its flats than across its corners.
    #[test]
    fn psfs_sum_to_one_and_take_their_shape() {
        for psf in [
            Psf::gaussian(2.0),
            Psf::aperture(6.0, 0, 0.0),
            Psf::aperture(6.0, 6, 0.0),
            Psf::bloom(16, 6, 1.0),
        ] {
            let s: f32 = psf.weights.iter().sum();
            assert!((s - 1.0).abs() < 1e-4, "a PSF sums to {s}");
            assert_eq!(psf.size % 2, 1);
        }
        let hex = Psf::aperture(8.0, 6, 0.0);
        let c = (hex.size / 2) as i32;
        let at = |x: i32, y: i32| hex.weights[((c + y) * hex.size as i32 + c + x) as usize];
        // Corners on the x axis (rotation 0): reach 8 along x, cos 30° × 8
        // ≈ 6.9 along y.
        assert!(
            at(8, 0) > 0.0 && at(0, 8) == 0.0,
            "the hexagon's corners: {} {}",
            at(8, 0),
            at(0, 8)
        );
    }

    /// The FFT convolution on rlx matches a direct convolution of the same
    /// kernel, edges included (linear, not wrapped).
    #[cfg(feature = "rlx")]
    #[test]
    fn fft_convolution_matches_direct() {
        let (w, h) = (24u32, 17u32);
        let mut p = Plate::new(w, h);
        for (i, v) in p.rgba.iter_mut().enumerate() {
            *v = ((i * 7919) % 101) as f32 / 101.0;
        }
        let psf = Psf::aperture(3.0, 5, 0.3);
        let fft = p.convolve(&psf);
        let r = (psf.size / 2) as i32;
        let mut worst = 0.0f32;
        for y in 0..h as i32 {
            for x in 0..w as i32 {
                for c in 0..4 {
                    let mut acc = 0.0;
                    for ky in -r..=r {
                        for kx in -r..=r {
                            let (sx, sy) = (x - kx, y - ky);
                            if sx >= 0 && sy >= 0 && sx < w as i32 && sy < h as i32 {
                                let k = psf.weights[((ky + r) * psf.size as i32 + kx + r) as usize];
                                acc += k * p.rgba[((sy * w as i32 + sx) * 4 + c) as usize];
                            }
                        }
                    }
                    let got = fft.rgba[((y * w as i32 + x) * 4 + c) as usize];
                    worst = worst.max((got - acc).abs());
                }
            }
        }
        assert!(worst < 1e-4, "FFT and direct convolution differ by {worst}");
    }

    /// Layered ZDefocus: the plane in focus stays sharp, a point behind it
    /// spreads to its circle, and a blurred foreground spreads over the
    /// background while the sharp subject is not blurred by what is behind.
    #[cfg(feature = "rlx")]
    #[test]
    fn layered_zdefocus_orders_by_depth() {
        let (w, h) = (41u32, 41u32);
        let mut p = flat(w, h, [0.0, 0.0, 0.0, 1.0]);
        let mut z = vec![10.0f32; (w * h) as usize];
        // A sharp white bar at the focus distance down the middle.
        for y in 0..h {
            for x in 18..23 {
                let i = (y * w + x) as usize;
                p.rgba[i * 4..i * 4 + 4].copy_from_slice(&[1.0, 1.0, 1.0, 1.0]);
                z[i] = 5.0;
            }
        }
        let out = p.zdefocus(&z, 5.0, 100.0, 12.0, 8, 0);
        let at = |x: u32, y: u32| out.rgba[((y * w + x) * 4) as usize];
        assert!(
            (at(20, 20) - 1.0).abs() < 1e-3,
            "the focal plane blurred: {}",
            at(20, 20)
        );
        assert!(
            at(17, 20) < 0.02,
            "the black background bled onto the sharp bar's edge: {}",
            at(17, 20)
        );
        // Now the bar in front, out of focus: it spreads over the background.
        for v in z.iter_mut().filter(|v| **v == 5.0) {
            *v = 2.0;
        }
        let front = p.zdefocus(&z, 10.0, 100.0, 12.0, 8, 0);
        let f = |x: u32| front.rgba[((20 * w + x) * 4) as usize];
        assert!(
            f(12) > 0.05,
            "the blurred foreground did not spread: {}",
            f(12)
        );
    }
}

/// A clipping path for a retoucher: the outlines of where `matte` (`width ×
/// height`, top row first — an alpha channel, an ID matte, a Cryptomatte
/// pull) crosses `threshold`, as closed contours in pixel coordinates, the
/// edge placed to a fraction of a pixel by interpolating the matte. Holes
/// come out as contours of their own, wound the other way.
pub fn matte_contours(
    matte: &[f32],
    width: u32,
    height: u32,
    threshold: f32,
) -> Vec<Vec<[f32; 2]>> {
    let (w, h) = (width as i64, height as i64);
    // Outside the frame is clear, so every contour closes.
    let at = |x: i64, y: i64| {
        if x < 0 || y < 0 || x >= w || y >= h {
            0.0
        } else {
            matte[(y * w + x) as usize]
        }
    };
    // Each cell between four pixel centres gives up to two segments, from
    // edge to edge, oriented with the inside on their left.
    let mut next: std::collections::HashMap<(i64, i64, u8), (i64, i64, u8)> =
        std::collections::HashMap::new();
    let mut points: std::collections::HashMap<(i64, i64, u8), [f32; 2]> =
        std::collections::HashMap::new();
    for y in -1..h {
        for x in -1..w {
            let v = [at(x, y), at(x + 1, y), at(x + 1, y + 1), at(x, y + 1)];
            let inside = v.map(|a| a >= threshold);
            let case = inside
                .iter()
                .enumerate()
                .fold(0u8, |c, (i, &b)| c | ((b as u8) << i));
            if case == 0 || case == 15 {
                continue;
            }
            // Edge e: 0 top (between corners 0 and 1), 1 right, 2 bottom,
            // 3 left — keyed by the cell and edge it lies on, shared with
            // the neighbouring cell.
            let key = |e: u8| match e {
                0 => (x, y, 0),
                1 => (x + 1, y, 1),
                2 => (x, y + 1, 0),
                _ => (x, y, 1),
            };
            let pos = |e: u8| {
                let (a, b) = [(0usize, 1usize), (1, 2), (3, 2), (0, 3)][e as usize];
                let t = ((threshold - v[a]) / (v[b] - v[a])).clamp(0.0, 1.0);
                let corner = |i: usize| [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]][i];
                let (pa, pb) = (corner(a), corner(b));
                [
                    x as f32 + 0.5 + pa[0] + (pb[0] - pa[0]) * t,
                    y as f32 + 0.5 + pa[1] + (pb[1] - pa[1]) * t,
                ]
            };
            // Segments as (from edge, to edge), inside on the left.
            let segs: &[(u8, u8)] = match case {
                1 => &[(3, 0)],
                2 => &[(0, 1)],
                3 => &[(3, 1)],
                4 => &[(1, 2)],
                5 => &[(3, 2), (1, 0)],
                6 => &[(0, 2)],
                7 => &[(3, 2)],
                8 => &[(2, 3)],
                9 => &[(2, 0)],
                10 => &[(0, 3), (2, 1)],
                11 => &[(2, 1)],
                12 => &[(1, 3)],
                13 => &[(1, 0)],
                _ => &[(0, 3)],
            };
            for &(a, b) in segs {
                // Orient by geometry, not by the table: the inside corner
                // nearest the segment must be on its left (y down, so a
                // positive cross product).
                let (pa, pb) = (pos(a), pos(b));
                let corner = |i: usize| {
                    [
                        x as f32 + 0.5 + [0.0, 1.0, 1.0, 0.0][i],
                        y as f32 + 0.5 + [0.0, 0.0, 1.0, 1.0][i],
                    ]
                };
                let mid = [(pa[0] + pb[0]) * 0.5, (pa[1] + pb[1]) * 0.5];
                let c = (0..4)
                    .filter(|&i| inside[i])
                    .min_by(|&i, &j| {
                        let d = |k: usize| {
                            (corner(k)[0] - mid[0]).powi(2) + (corner(k)[1] - mid[1]).powi(2)
                        };
                        d(i).partial_cmp(&d(j)).unwrap_or(std::cmp::Ordering::Equal)
                    })
                    .map(corner)
                    .unwrap_or(mid);
                let cross = (pb[0] - pa[0]) * (c[1] - pa[1]) - (pb[1] - pa[1]) * (c[0] - pa[0]);
                let (a, b) = if cross >= 0.0 { (a, b) } else { (b, a) };
                points.insert(key(a), pos(a));
                points.insert(key(b), pos(b));
                next.insert(key(a), key(b));
            }
        }
    }
    let mut out = Vec::new();
    while let Some(&start) = next.keys().next() {
        let mut contour = Vec::new();
        let mut k = start;
        while let Some(n) = next.remove(&k) {
            contour.push(points[&k]);
            k = n;
            if k == start {
                break;
            }
        }
        if contour.len() >= 3 {
            out.push(contour);
        }
    }
    out
}

/// Douglas–Peucker: the fewest of `points` (a closed contour) that stay
/// within `tolerance` of it.
pub fn simplify_contour(points: &[[f32; 2]], tolerance: f32) -> Vec<[f32; 2]> {
    fn dp(p: &[[f32; 2]], tol: f32, keep: &mut [bool], lo: usize, hi: usize) {
        if hi <= lo + 1 {
            return;
        }
        let (a, b) = (p[lo], p[hi]);
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let len = (dx * dx + dy * dy).sqrt().max(1e-9);
        let (mut far, mut at) = (0.0f32, lo);
        for (i, q) in p.iter().enumerate().take(hi).skip(lo + 1) {
            let d = ((q[0] - a[0]) * dy - (q[1] - a[1]) * dx).abs() / len;
            if d > far {
                far = d;
                at = i;
            }
        }
        if far > tol {
            keep[at] = true;
            dp(p, tol, keep, lo, at);
            dp(p, tol, keep, at, hi);
        }
    }
    if points.len() < 4 {
        return points.to_vec();
    }
    // Split the loop at its two most distant points so neither half is closed.
    let far = (1..points.len())
        .max_by(|&i, &j| {
            let d = |k: usize| {
                (points[k][0] - points[0][0]).powi(2) + (points[k][1] - points[0][1]).powi(2)
            };
            d(i).partial_cmp(&d(j)).unwrap_or(std::cmp::Ordering::Equal)
        })
        .unwrap_or(1);
    let mut ring = points.to_vec();
    ring.push(points[0]);
    let mut keep = vec![false; ring.len()];
    keep[0] = true;
    keep[far] = true;
    keep[ring.len() - 1] = true;
    dp(&ring, tolerance, &mut keep, 0, far);
    dp(&ring, tolerance, &mut keep, far, ring.len() - 1);
    ring.pop();
    keep.pop();
    ring.into_iter()
        .zip(keep)
        .filter(|(_, k)| *k)
        .map(|(p, _)| p)
        .collect()
}

/// [`matte_contours`], simplified to `tolerance` pixels, as one SVG path
/// (`d`, nonzero fill) — the vector clipping path a retouching team asks for
/// beside the render. Wrap it with [`clipping_path_svg`] for a file.
pub fn clipping_path(
    matte: &[f32],
    width: u32,
    height: u32,
    threshold: f32,
    tolerance: f32,
) -> String {
    let mut d = String::new();
    for contour in matte_contours(matte, width, height, threshold) {
        let c = simplify_contour(&contour, tolerance);
        if c.len() < 3 {
            continue;
        }
        for (i, p) in c.iter().enumerate() {
            d.push_str(&format!(
                "{}{:.2} {:.2} ",
                if i == 0 { "M" } else { "L" },
                p[0],
                p[1]
            ));
        }
        d.push_str("Z ");
    }
    d.trim_end().to_string()
}

/// A whole SVG document holding `path` over a `width × height` frame.
pub fn clipping_path_svg(path: &str, width: u32, height: u32) -> String {
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"{height}\" viewBox=\"0 0 {width} {height}\">\n  <path id=\"clip\" fill-rule=\"nonzero\" d=\"{path}\"/>\n</svg>\n"
    )
}

#[cfg(test)]
mod clipping_tests {
    use super::*;

    #[test]
    fn a_disc_s_clipping_path_is_its_circle() {
        let (w, h) = (64u32, 48u32);
        let (cx, cy, r) = (30.0f32, 22.0f32, 15.0f32);
        // An antialiased disc.
        let matte: Vec<f32> = (0..w * h)
            .map(|i| {
                let (x, y) = ((i % w) as f32 + 0.5, (i / w) as f32 + 0.5);
                (r + 0.5 - ((x - cx).powi(2) + (y - cy).powi(2)).sqrt()).clamp(0.0, 1.0)
            })
            .collect();
        let contours = matte_contours(&matte, w, h, 0.5);
        assert_eq!(contours.len(), 1);
        for p in &contours[0] {
            let d = ((p[0] - cx).powi(2) + (p[1] - cy).powi(2)).sqrt();
            assert!((d - r).abs() < 0.2, "{p:?} is {d} from the centre");
        }
        let simple = simplify_contour(&contours[0], 0.25);
        assert!(
            simple.len() < contours[0].len() && simple.len() > 12,
            "{} points",
            simple.len()
        );
        let path = clipping_path(&matte, w, h, 0.5, 0.25);
        assert!(path.starts_with('M') && path.ends_with('Z'));
    }

    #[test]
    fn a_ring_gives_an_outline_and_a_hole() {
        let (w, h) = (40u32, 40u32);
        let matte: Vec<f32> = (0..w * h)
            .map(|i| {
                let (x, y) = ((i % w) as f32 + 0.5 - 20.0, (i / w) as f32 + 0.5 - 20.0);
                let d = (x * x + y * y).sqrt();
                if d < 15.0 && d > 7.0 {
                    1.0
                } else {
                    0.0
                }
            })
            .collect();
        assert_eq!(matte_contours(&matte, w, h, 0.5).len(), 2);
    }
}
