//! The network of the Neural Deformable Optimizer (Zhou et al. 2026, arXiv
//! 2612.31513): from each vertex's gradient and a short history of gradients
//! and moves, one step of message passing, a direction per vertex and one
//! step length for the sheet. Plain loops, no dependencies.

/// Iterations of history the network sees.
pub const HISTORY: usize = 3;
/// Channels per vertex: this gradient, the last ones, the last moves.
pub const FEATURES: usize = 3 + 6 * HISTORY;

/// The most the logarithm of the step length changes by in one iteration. The
/// bound is smooth and part of the network, so training feels it: past a hard
/// one, the push for a longer step would never let up.
pub(crate) const LONGER: f32 = 2.0;

/// Weight arrays in a network.
pub(crate) const PARAMS: usize = 18;

const MAGIC: &[u8; 4] = b"NeDO";

/// The network's weights, row-major `inputs × outputs`, in the order of
/// [`NedoNet::layout`].
#[derive(Clone, Debug, PartialEq)]
pub struct NedoNet {
    width: usize,
    pub(crate) params: Vec<Vec<f32>>,
}

/// Work space for [`NedoNet::forward`].
#[derive(Clone, Debug, Default)]
pub(crate) struct Scratch {
    v: Vec<f32>,
    v2: Vec<f32>,
}

#[inline]
fn silu(x: f32) -> f32 {
    x * sigmoid(x)
}

/// `1 / (1 + e⁻ˣ)`, by a polynomial for the exponential that vectorises
/// (relative error under 1e-6).
#[inline]
fn sigmoid(x: f32) -> f32 {
    let t = (-x).clamp(-87.0, 87.0) * std::f32::consts::LOG2_E;
    let k = (t + 0.5).floor();
    let f = (t - k) * std::f32::consts::LN_2;
    let p = 1.0
        + f * (1.0
            + f * (0.5
                + f * (1.0 / 6.0 + f * (1.0 / 24.0 + f * (1.0 / 120.0 + f * (1.0 / 720.0))))));
    let e = p * f32::from_bits(((k as i32 + 127) << 23) as u32);
    1.0 / (1.0 + e)
}

/// `out = b + x W`.
#[inline]
fn linear(x: &[f32], w: &[f32], b: &[f32], out: &mut [f32]) {
    let n = out.len();
    out.copy_from_slice(&b[..n]);
    let mut rows = w.chunks_exact(4 * n);
    let (xs, last) = x.as_chunks::<4>();
    for (r, x) in (&mut rows).zip(xs) {
        let (r0, r) = r.split_at(n);
        let (r1, r) = r.split_at(n);
        let (r2, r3) = r.split_at(n);
        for i in 0..n {
            out[i] += x[0] * r0[i] + x[1] * r1[i] + x[2] * r2[i] + x[3] * r3[i];
        }
    }
    for (r, x) in rows.remainder().chunks_exact(n).zip(last) {
        for i in 0..n {
            out[i] += x * r[i];
        }
    }
}

fn layer_norm(x: &[f32], g: &[f32], b: &[f32], out: &mut [f32]) {
    let n = x.len() as f32;
    let mean = x.iter().sum::<f32>() / n;
    let var = x.iter().map(|v| (v - mean) * (v - mean)).sum::<f32>() / n;
    let s = 1.0 / (var + 1e-5).sqrt();
    for i in 0..x.len() {
        out[i] = (x[i] - mean) * s * g[i] + b[i];
    }
}

/// Runs `f(first vertex, rows)` over `out`, `stride` values a vertex, across
/// threads when there are enough vertices to be worth it.
fn rows(out: &mut [f32], stride: usize, f: impl Fn(usize, &mut [f32]) + Sync + Send) {
    #[cfg(feature = "parallel")]
    if out.len() > 256 * stride {
        use rayon::prelude::*;
        out.par_chunks_mut(64 * stride)
            .enumerate()
            .for_each(|(c, o)| f(64 * c, o));
        return;
    }
    let _ = stride;
    f(0, out);
}

impl NedoNet {
    /// Each parameter's name and shape.
    pub fn layout(width: usize) -> [(&'static str, [usize; 2]); PARAMS] {
        let w = width;
        [
            ("enc1_w", [FEATURES, w]),
            ("enc1_b", [1, w]),
            ("enc2_w", [w, w]),
            ("enc2_b", [1, w]),
            ("agg_ln_g", [1, w]),
            ("agg_ln_b", [1, w]),
            ("agg1_w", [w, 4 * w]),
            ("agg1_b", [1, 4 * w]),
            ("agg2_w", [4 * w, w]),
            ("agg2_b", [1, w]),
            ("dir_ln_g", [1, w]),
            ("dir_ln_b", [1, w]),
            ("dir1_w", [w, w]),
            ("dir1_b", [1, w]),
            ("dir2_w", [w, 3]),
            ("scale1_w", [w, w]),
            ("scale1_b", [1, w]),
            ("scale2_w", [w, 1]),
        ]
    }

    pub fn width(&self) -> usize {
        self.width
    }
    pub fn parameter_count(&self) -> usize {
        self.params.iter().map(Vec::len).sum()
    }

    /// A network to train: small random weights, starting out near zero
    /// moves.
    pub fn random(width: usize, seed: u64) -> NedoNet {
        let mut s = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let mut uniform = move || {
            s ^= s >> 12;
            s ^= s << 25;
            s ^= s >> 27;
            (s.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 40) as f32 / (1u32 << 24) as f32
        };
        let params = Self::layout(width)
            .iter()
            .map(|(name, [m, n])| {
                let gain = match *name {
                    "dir2_w" => 0.1,
                    "scale2_w" => 0.01,
                    _ => 1.0,
                };
                (0..m * n)
                    .map(|_| match *name {
                        n if n.ends_with("ln_g") => 1.0,
                        n if n.ends_with("_b") => 0.0,
                        _ => (2.0 * uniform() - 1.0) * gain * (3.0 / *m as f32).sqrt(),
                    })
                    .collect()
            })
            .collect();
        NedoNet { width, params }
    }

    /// The weights as a file: a header, then half floats.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        out.extend((self.width as u32).to_le_bytes());
        for v in self.params.iter().flatten() {
            out.extend(to_half(*v).to_le_bytes());
        }
        out
    }
    pub fn from_bytes(bytes: &[u8]) -> Option<NedoNet> {
        let width = u32::from_le_bytes(bytes.get(4..8)?.try_into().ok()?) as usize;
        if &bytes[..4] != MAGIC || width == 0 || width > 1024 {
            return None;
        }
        let mut data = bytes[8..].as_chunks::<2>().0.iter();
        let params: Vec<Vec<f32>> = Self::layout(width)
            .iter()
            .map(|(_, [m, n])| {
                data.by_ref()
                    .take(m * n)
                    .map(|b| from_half(u16::from_le_bytes(*b)))
                    .collect()
            })
            .collect();
        let whole = data.next().is_none()
            && Self::layout(width)
                .iter()
                .zip(&params)
                .all(|((_, [m, n]), p)| p.len() == m * n && p.iter().all(|v| v.is_finite()));
        whole.then_some(NedoNet { width, params })
    }

    /// Directions (three a vertex) into `dir`; returns the logarithm of the
    /// step length's change. `feat` holds [`FEATURES`] a vertex; vertex `i`'s
    /// neighbours are `nbr[start[i]..start[i + 1]]`; only vertices with
    /// `free` set count toward the sheet's mean.
    pub(crate) fn forward(
        &self,
        feat: &[f32],
        start: &[u32],
        nbr: &[u32],
        free: &[bool],
        s: &mut Scratch,
        dir: &mut Vec<f32>,
    ) -> f32 {
        let w = self.width;
        let n = free.len();
        let p = &self.params;
        s.v.resize(n * w, 0.0);
        rows(&mut s.v, w, |i0, out| {
            let mut h = vec![0.0; w];
            for (k, o) in out.chunks_exact_mut(w).enumerate() {
                let i = i0 + k;
                linear(
                    &feat[i * FEATURES..(i + 1) * FEATURES],
                    &p[0],
                    &p[1],
                    &mut h,
                );
                h.iter_mut().for_each(|v| *v = silu(*v));
                linear(&h, &p[2], &p[3], o);
            }
        });
        // the new latent and the direction, side by side
        let stride = w + 3;
        s.v2.resize(n * stride, 0.0);
        let v = &s.v;
        rows(&mut s.v2, stride, |i0, out| {
            let mut m = vec![0.0; w];
            let mut l = vec![0.0; w];
            let mut h = vec![0.0; 4 * w];
            for (k, o) in out.chunks_exact_mut(stride).enumerate() {
                let i = i0 + k;
                let near = &nbr[start[i] as usize..start[i + 1] as usize];
                m.fill(0.0);
                for &j in near {
                    let vj = &v[j as usize * w..(j as usize + 1) * w];
                    for (m, v) in m.iter_mut().zip(vj) {
                        *m += v;
                    }
                }
                let inv = 1.0 / near.len().max(1) as f32;
                m.iter_mut().for_each(|v| *v *= inv);
                layer_norm(&m, &p[4], &p[5], &mut l);
                linear(&l, &p[6], &p[7], &mut h);
                h.iter_mut().for_each(|v| *v = silu(*v));
                let (o, d) = o.split_at_mut(w);
                linear(&h, &p[8], &p[9], o);
                for (o, v) in o.iter_mut().zip(&v[i * w..(i + 1) * w]) {
                    *o += v;
                }
                layer_norm(o, &p[10], &p[11], &mut l);
                linear(&l, &p[12], &p[13], &mut m);
                m.iter_mut().for_each(|v| *v = silu(*v));
                linear(&m, &p[14], &[0.0; 3], d);
            }
        });
        let mut mean = vec![0.0f32; w];
        dir.clear();
        for (o, &f) in s.v2.chunks_exact(stride).zip(free) {
            if f {
                for (m, v) in mean.iter_mut().zip(o) {
                    *m += v;
                }
            }
            dir.extend_from_slice(&o[w..]);
        }
        let inv = 1.0 / free.iter().filter(|f| **f).count().max(1) as f32;
        mean.iter_mut().for_each(|v| *v *= inv);
        let mut h = vec![0.0; w];
        linear(&mean, &p[15], &p[16], &mut h);
        h.iter_mut().for_each(|v| *v = silu(*v));
        let mut l = [0.0];
        linear(&h, &p[17], &[0.0], &mut l);
        LONGER * (l[0] / LONGER).tanh()
    }
}

pub(crate) fn to_half(v: f32) -> u16 {
    let b = v.to_bits();
    let sign = (b >> 16 & 0x8000) as u16;
    let a = f32::from_bits(b & 0x7fff_ffff);
    if a >= 65_520.0 {
        return sign | 0x7c00;
    }
    if a < 6.103_515_6e-5 {
        // subnormal halves are multiples of 2⁻²⁴
        return sign | (a * 16_777_216.0).round_ties_even() as u16;
    }
    let b = a.to_bits();
    let r = b + 0xfff + (b >> 13 & 1);
    sign | ((r >> 13) - (112 << 10)) as u16
}

pub(crate) fn from_half(h: u16) -> f32 {
    let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let (e, m) = ((h >> 10 & 31) as u32, (h & 1023) as u32);
    sign * match e {
        0 => m as f32 / 16_777_216.0,
        31 => f32::INFINITY,
        _ => f32::from_bits((e + 112) << 23 | m << 13),
    }
}
