//! An Opus encoder: CELT (Opus's music and general-audio mode), fullband,
//! 20 ms frames at 48 kHz, constant bitrate, mono or stereo. What it writes
//! is plain Opus that any decoder plays (browsers, libopus, this crate's own
//! [`Decoder`](super::Decoder)).
//!
//! It makes the simplest choices the format allows and spends its bits on
//! the signal: long MDCT blocks only (no transient switching), no pitch
//! postfilter, no time-frequency changes, the default spreading and
//! allocation trim, and stereo coded as two channels side by side (dual
//! stereo). What it codes is decided by exactly the integer rules the decoder
//! reads them by (the allocation, the band splits, the pulse caches), mirrored
//! from [`celt`](super::celt); how it measures the signal (the transform, the
//! energies, the pulse search) follows libopus.
//!
//! ```
//! use threers_codec::opus::encoder::Encoder;
//! use threers_codec::opus::Decoder;
//!
//! let tone: Vec<f32> = (0..9600).map(|i| (i as f32 * 0.0576).sin() * 0.5).collect();
//! let mut enc = Encoder::new(1, 64_000).unwrap();
//! let mut packets = enc.push(&[&tone]);
//! packets.extend(enc.finish());
//! let mut dec = Decoder::new(&enc.head()).unwrap();
//! let mut out = 0;
//! for p in &packets {
//!     out += dec.decode(Some(p)).unwrap()[0].len();
//! }
//! assert!(out >= 9600);
//! ```

use super::celt::{
    bits2pulses, celt_cos, celt_log2tan, compute_qn, pulses2bits, pvq_u, round_mul16, MAX_BANDS,
};
use super::rc::ilog;
use super::tab::*;

/// Samples a channel in one frame (20 ms at 48 kHz).
pub const FRAME: usize = 960;
const OVERLAP: usize = 120;
/// `LM`: 960 = 120 << 3.
const SIZE: usize = 3;
const MAX_FINE_BITS: i32 = 8;
const FINE_OFFSET: i32 = 21;
const VECTORS: i32 = 11;
const ALLOC_STEPS: i32 = 6;
const QTHETA_OFFSET: i32 = 4;
const QTHETA_OFFSET_TWOPHASE: i32 = 16;
const SPREAD_NORMAL: i32 = 2;
/// The pre-emphasis the decoder's de-emphasis undoes.
const EMPH: f32 = 0.850_006_1;
/// From the transform's sums to the decoder's coefficient scale: its
/// inverse MDCT gives back N/2 of what goes in, at 1/32768 (the sign of
/// the decoder's scale is its basis's, not the signal's).
const MDCT_SCALE: f32 = 65536.0 / FRAME as f32;

// ------------------------------------------------------------------ range coder

const SYM_BITS: u32 = 8;
const SYM_MAX: u32 = 255;
const CODE_TOP: u32 = 1 << 31;
const CODE_BOT: u32 = CODE_TOP >> SYM_BITS;
const CODE_SHIFT: u32 = 32 - SYM_BITS - 1;

/// libopus's range encoder (`entenc.c`), into a frame of fixed size: the
/// range-coded symbols from the front, raw bits from the back.
pub struct RangeEncoder {
    buf: Vec<u8>,
    offs: usize,
    end_offs: usize,
    end_window: u32,
    nend_bits: i32,
    nbits_total: i32,
    rng: u32,
    val: u32,
    rem: i32,
    ext: u32,
    error: bool,
}

impl RangeEncoder {
    /// A frame of `size` bytes.
    pub fn new(size: usize) -> Self {
        Self {
            buf: vec![0; size],
            offs: 0,
            end_offs: 0,
            end_window: 0,
            nend_bits: 0,
            nbits_total: 33,
            rng: CODE_TOP,
            val: 0,
            rem: -1,
            ext: 0,
            error: false,
        }
    }

    fn write_byte(&mut self, v: u32) {
        if self.offs + self.end_offs >= self.buf.len() {
            self.error = true;
            return;
        }
        self.buf[self.offs] = v as u8;
        self.offs += 1;
    }

    fn write_byte_at_end(&mut self, v: u32) {
        if self.offs + self.end_offs >= self.buf.len() {
            self.error = true;
            return;
        }
        self.end_offs += 1;
        let at = self.buf.len() - self.end_offs;
        self.buf[at] = v as u8;
    }

    fn carry_out(&mut self, c: u32) {
        if c != SYM_MAX {
            let carry = c >> SYM_BITS;
            if self.rem >= 0 {
                self.write_byte(self.rem as u32 + carry);
            }
            if self.ext > 0 {
                let sym = (SYM_MAX + carry) & SYM_MAX;
                for _ in 0..self.ext {
                    self.write_byte(sym);
                }
                self.ext = 0;
            }
            self.rem = (c & SYM_MAX) as i32;
        } else {
            self.ext += 1;
        }
    }

    fn normalize(&mut self) {
        while self.rng <= CODE_BOT {
            self.carry_out(self.val >> CODE_SHIFT);
            self.val = (self.val << SYM_BITS) & (CODE_TOP - 1);
            self.rng <<= SYM_BITS;
            self.nbits_total += SYM_BITS as i32;
        }
    }

    /// The symbol `[fl, fh)` out of `ft`.
    pub fn encode(&mut self, fl: u32, fh: u32, ft: u32) {
        let r = self.rng / ft;
        if fl > 0 {
            self.val += self.rng - r * (ft - fl);
            self.rng = r * (fh - fl);
        } else {
            self.rng -= r * (ft - fh);
        }
        self.normalize();
    }

    fn encode_bin(&mut self, fl: u32, fh: u32, bits: u32) {
        let r = self.rng >> bits;
        if fl > 0 {
            self.val += self.rng - r * ((1 << bits) - fl);
            self.rng = r * (fh - fl);
        } else {
            self.rng -= r * ((1 << bits) - fh);
        }
        self.normalize();
    }

    /// A bit that is 1 with probability `1 / 2^logp`.
    pub fn bit_logp(&mut self, v: bool, logp: u32) {
        let r = self.rng;
        let s = r >> logp;
        let r = r - s;
        if v {
            self.val += r;
        }
        self.rng = if v { s } else { r };
        self.normalize();
    }

    /// Symbol `k` of a cumulative table `cdf` (its total first), as the
    /// decoder's `dec_cdf` reads it.
    pub fn cdf(&mut self, k: usize, cdf: &[u16]) {
        let total = cdf[0] as u32;
        let c = &cdf[1..];
        let low = if k > 0 { c[k - 1] as u32 } else { 0 };
        self.encode(low, c[k] as u32, total);
    }

    /// `fl`, uniformly out of `ft`.
    pub fn uint(&mut self, fl: u32, ft: u32) {
        let ft = ft - 1;
        let ftb = ilog(ft);
        if ftb > 8 {
            let shift = ftb - 8;
            let ft1 = (ft >> shift) + 1;
            let fl1 = fl >> shift;
            self.encode(fl1, fl1 + 1, ft1);
            self.bits(fl & ((1 << shift) - 1), shift);
        } else {
            self.encode(fl, fl + 1, ft + 1);
        }
    }

    /// `bits` raw bits, from the end of the frame.
    pub fn bits(&mut self, fl: u32, bits: u32) {
        let mut window = self.end_window;
        let mut used = self.nend_bits;
        if used + bits as i32 > 32 {
            loop {
                self.write_byte_at_end(window & SYM_MAX);
                window >>= SYM_BITS;
                used -= SYM_BITS as i32;
                if used < SYM_BITS as i32 {
                    break;
                }
            }
        }
        window |= fl << used;
        used += bits as i32;
        self.end_window = window;
        self.nend_bits = used;
        self.nbits_total += bits as i32;
    }

    /// `k` out of `0..=qn` with a triangular distribution (a band split's
    /// angle).
    fn uint_tri(&mut self, k: u32, qn: u32) {
        let total = ((qn >> 1) + 1) * ((qn >> 1) + 1);
        let (fl, fs) = if k <= qn >> 1 {
            ((k * (k + 1)) >> 1, k + 1)
        } else {
            (total - (((qn + 1 - k) * (qn + 2 - k)) >> 1), qn + 1 - k)
        };
        self.encode(fl, fl + fs, total);
    }

    /// `value` with a Laplace distribution (`fs` the probability of 0,
    /// `decay` how fast it falls), clamped to what the model can code: the
    /// value coded.
    fn laplace(&mut self, value: i32, fs: u32, decay: i32) -> i32 {
        let mut value = value;
        let mut fl = 0u32;
        let mut fs = fs;
        if value != 0 {
            let s = -((value < 0) as i32);
            let val = (value + s) ^ s;
            fl = fs;
            fs = (((32768 - 32 - fs) as i64 * (16384 - decay) as i64) >> 15) as u32;
            let mut i = 1;
            while fs > 0 && i < val {
                fs *= 2;
                fl += fs + 2;
                fs = ((fs as i64 * decay as i64) >> 15) as u32;
                i += 1;
            }
            if fs == 0 {
                let ndi_max = (32768 - fl) as i32;
                let ndi_max = (ndi_max - s) >> 1;
                let di = (val - i).min(ndi_max - 1);
                fl += (2 * di + 1 + s) as u32;
                fs = 1.min(32768 - fl);
                value = (i + di + s) ^ s;
            } else {
                fs += 1;
                if s == 0 {
                    fl += fs;
                }
            }
        }
        self.encode_bin(fl, fl + fs, 15);
        value
    }

    /// Bits used so far, rounded up.
    pub fn tell(&self) -> i32 {
        self.nbits_total - ilog(self.rng) as i32
    }

    /// Bits used so far, in eighths.
    pub fn tell_frac(&self) -> i32 {
        let nbits = self.nbits_total << 3;
        let mut l = ilog(self.rng);
        let mut r = self.rng >> (l - 16);
        for _ in 0..3 {
            r = (r * r) >> 15;
            let b = r >> 16;
            l = (l << 1) | b;
            r >>= b;
        }
        nbits - l as i32
    }

    /// The finished frame; `Err` when what was coded did not fit.
    pub fn done(mut self) -> Result<Vec<u8>, String> {
        let mut l = 32 - ilog(self.rng) as i32;
        let mut msk = (CODE_TOP - 1) >> l;
        let mut end = (self.val + msk) & !msk;
        if (end | msk) as u64 >= self.val as u64 + self.rng as u64 {
            l += 1;
            msk >>= 1;
            end = (self.val + msk) & !msk;
        }
        while l > 0 {
            self.carry_out(end >> CODE_SHIFT);
            end = (end << SYM_BITS) & (CODE_TOP - 1);
            l -= SYM_BITS as i32;
        }
        if self.rem >= 0 || self.ext > 0 {
            self.carry_out(0);
        }
        let mut window = self.end_window;
        let mut used = self.nend_bits;
        while used >= SYM_BITS as i32 {
            self.write_byte_at_end(window & SYM_MAX);
            window >>= SYM_BITS;
            used -= SYM_BITS as i32;
        }
        if !self.error {
            let (offs, end_offs, len) = (self.offs, self.end_offs, self.buf.len());
            self.buf[offs..len - end_offs]
                .iter_mut()
                .for_each(|b| *b = 0);
            if used > 0 {
                if end_offs >= len {
                    self.error = true;
                } else {
                    let l = -l;
                    if offs + end_offs >= len && l < used {
                        window &= (1 << l) - 1;
                        self.error = true;
                    }
                    self.buf[len - end_offs - 1] |= window as u8;
                }
            }
        }
        if self.error {
            return Err("the frame overflowed its size".into());
        }
        Ok(self.buf)
    }
}

// ------------------------------------------------------------------ transform

/// The forward MDCT's basis over the frame's support (`OVERLAP + FRAME`
/// samples, windowed), `[sample][coefficient]`.
fn basis() -> &'static [f32] {
    static TABLE: std::sync::OnceLock<Vec<f32>> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        let n = FRAME as f64;
        let zeros = (FRAME - OVERLAP) / 2;
        let support = FRAME + OVERLAP;
        let mut t = vec![0f32; support * FRAME];
        for m in 0..support {
            let w = window(m) as f64;
            let at = (m + zeros) as f64 + 0.5 + n / 2.0;
            for k in 0..FRAME {
                let c = (std::f64::consts::PI / n * at * (k as f64 + 0.5)).cos();
                t[m * FRAME + k] = (w * c * MDCT_SCALE as f64) as f32;
            }
        }
        t
    })
}

/// The analysis window at sample `m` of the support: CELT's rise over the
/// first `OVERLAP`, flat, its fall over the last.
fn window(m: usize) -> f32 {
    let rise = &CELT_WINDOW_PADDED[8..8 + OVERLAP];
    if m < OVERLAP {
        rise[m]
    } else if m < FRAME {
        1.0
    } else {
        rise[FRAME + OVERLAP - 1 - m]
    }
}

/// The MDCT of `support` (`OVERLAP + FRAME` samples) into `out`.
fn mdct(support: &[f32], out: &mut [f32]) {
    let t = basis();
    out.iter_mut().for_each(|v| *v = 0.0);
    for (m, &s) in support.iter().enumerate() {
        if s == 0.0 {
            continue;
        }
        let row = &t[m * FRAME..(m + 1) * FRAME];
        for (o, b) in out.iter_mut().zip(row) {
            *o += s * b;
        }
    }
}

// ------------------------------------------------------------------ PVQ

/// The pulses (`|y|` summing to `k`) pointing most nearly along `x`
/// (libopus's `op_pvq_search`).
fn pvq_search(x: &[f32], k: i32) -> Vec<i32> {
    let n = x.len();
    let mut xa: Vec<f32> = x.iter().map(|v| v.abs()).collect();
    let mut y = vec![0i32; n];
    let mut sum: f32 = xa.iter().sum();
    let mut left = k;
    let (mut xy, mut yy) = (0f32, 0f32);
    if k > (n >> 1) as i32 {
        if !(sum > 1e-15 && sum < 64.0) {
            xa.iter_mut().for_each(|v| *v = 0.0);
            xa[0] = 1.0;
            sum = 1.0;
        }
        let rcp = (k as f32 + 0.8) / sum;
        for j in 0..n {
            y[j] = (rcp * xa[j]).floor() as i32;
            yy += (y[j] * y[j]) as f32;
            xy += xa[j] * y[j] as f32;
            left -= y[j];
        }
    }
    if left > n as i32 + 3 {
        let t = left as f32;
        yy += t * t + t * y[0] as f32;
        y[0] += left;
        left = 0;
    }
    for _ in 0..left {
        yy += 1.0;
        let mut best = 0;
        let mut best_num = {
            let r = xy + xa[0];
            r * r
        };
        let mut best_den = yy + 2.0 * y[0] as f32;
        for j in 1..n {
            let r = xy + xa[j];
            let num = r * r;
            let den = yy + 2.0 * y[j] as f32;
            if best_den * num > den * best_num {
                best_den = den;
                best_num = num;
                best = j;
            }
        }
        xy += xa[best];
        yy += 2.0 * y[best] as f32;
        y[best] += 1;
    }
    for j in 0..n {
        if x[j] < 0.0 {
            y[j] = -y[j];
        }
    }
    y
}

/// The index of pulses `y` among all with as many (`icwrs`): what the
/// decoder's `cwrsi` turns back into them.
fn icwrs(y: &[i32]) -> u32 {
    let n = y.len();
    let mut j = n - 1;
    let mut i = (y[j] < 0) as u32;
    let mut k = y[j].unsigned_abs();
    loop {
        j -= 1;
        i += pvq_u((n - j) as u32, k);
        k += y[j].unsigned_abs();
        if y[j] < 0 {
            i += pvq_u((n - j) as u32, k + 1);
        }
        if j == 0 {
            break;
        }
    }
    i
}

fn rotate(x: &mut [f32], stride: usize, c: f32, s: f32) {
    let len = x.len();
    if len <= stride {
        return;
    }
    for i in 0..len - stride {
        let (x1, x2) = (x[i], x[i + stride]);
        x[i + stride] = c * x2 + s * x1;
        x[i] = c * x1 - s * x2;
    }
    let mut i = len as isize - 2 * stride as isize - 1;
    while i >= 0 {
        let k = i as usize;
        let (x1, x2) = (x[k], x[k + stride]);
        x[k + stride] = c * x2 + s * x1;
        x[k] = c * x1 - s * x2;
        i -= 1;
    }
}

/// The spreading rotation the decoder undoes after it places the pulses,
/// over `stride` interleaved blocks.
fn exp_rotation(x: &mut [f32], stride: usize, k: i32, spread: i32) {
    let len = x.len();
    if 2 * k as usize >= len || spread == 0 {
        return;
    }
    let factor = [15, 10, 5][(spread - 1) as usize];
    let gain = len as f32 / (len as i32 + factor * k) as f32;
    let theta = std::f32::consts::FRAC_PI_4 * gain * gain;
    let (s, c) = theta.sin_cos();
    let mut stride2 = 0;
    if len >= 8 * stride {
        stride2 = 1;
        while (stride2 * stride2 + stride2) * stride + (stride >> 2) < len {
            stride2 += 1;
        }
    }
    let part = len / stride;
    for i in 0..stride {
        let seg = &mut x[i * part..(i + 1) * part];
        rotate(seg, 1, c, -s);
        if stride2 != 0 {
            rotate(seg, stride2, s, -c);
        }
    }
}

/// One level of the Haar transform across `stride` interleaved blocks.
fn haar1(x: &mut [f32], n0: usize, stride: usize) {
    let n0 = n0 >> 1;
    let r = std::f32::consts::FRAC_1_SQRT_2;
    for i in 0..stride {
        for j in 0..n0 {
            let (a, b) = (stride * (2 * j) + i, stride * (2 * j + 1) + i);
            let (x0, x1) = (x[a], x[b]);
            x[a] = (x0 + x1) * r;
            x[b] = (x0 - x1) * r;
        }
    }
}

/// Interleaved blocks laid out one after another (in the Hadamard order
/// for short blocks), as the decoder lays them out before it codes them.
fn deinterleave_hadamard(x: &mut [f32], n0: usize, stride: usize, hadamard: bool) {
    let order = &CELT_HADAMARD_ORDER[if hadamard { stride - 2 } else { 30 }..];
    let n = n0 * stride;
    let mut tmp = vec![0f32; n];
    for i in 0..stride {
        for j in 0..n0 {
            tmp[order[i] as usize * n0 + j] = x[j * stride + i];
        }
    }
    x[..n].copy_from_slice(&tmp);
}

/// The angle (0 to 16384 for a quarter turn) between `x` and `y`'s sizes,
/// or for a stereo pair between its mid's and its side's.
fn stereo_itheta(x: &[f32], y: &[f32], stereo: bool) -> i32 {
    let (mut emid, mut eside) = (1e-15f32, 1e-15f32);
    for (a, b) in x.iter().zip(y) {
        if stereo {
            let (m, s) = (a + b, a - b);
            emid += m * m;
            eside += s * s;
        } else {
            emid += a * a;
            eside += b * b;
        }
    }
    (0.5 + 16384.0 * std::f32::consts::FRAC_2_PI * eside.sqrt().atan2(emid.sqrt())).floor() as i32
}

/// Left and right into mid (in `x`) and side (in `y`).
fn stereo_split(x: &mut [f32], y: &mut [f32]) {
    let r = std::f32::consts::FRAC_1_SQRT_2;
    for (a, b) in x.iter_mut().zip(y.iter_mut()) {
        let (l, rr) = (r * *a, r * *b);
        *a = l + rr;
        *b = rr - l;
    }
}

/// Left and right into one shape (in `x`), weighted by their energies.
fn intensity_stereo(x: &mut [f32], y: &[f32], left: f32, right: f32) {
    let norm = 1e-15 + (left * left + right * right).sqrt();
    let (a1, a2) = (left / norm, right / norm);
    for (a, b) in x.iter_mut().zip(y) {
        *a = a1 * *a + a2 * b;
    }
}

/// Whether coding the channels apart (dual stereo) beats mid and side for
/// these shapes (libopus's `stereo_analysis`: L1 norms over the low bands).
fn prefers_dual(left: &[f32], right: &[f32]) -> bool {
    let (mut lr, mut ms) = (1e-15f32, 1e-15f32);
    let end = (CELT_FREQ_BANDS[13] as usize) << SIZE;
    for j in 0..end {
        let (l, r) = (left[j], right[j]);
        lr += l.abs() + r.abs();
        ms += (l + r).abs() + (l - r).abs();
    }
    let ms = ms * std::f32::consts::FRAC_1_SQRT_2;
    let thetas = 13.0;
    let width = ((CELT_FREQ_BANDS[13] as usize) << (SIZE + 1)) as f32;
    (width + thetas) * ms > width * lr
}

/// The band from which stereo is intensity only, at `bitrate` (libopus's
/// thresholds, kb/s for each band; past the last, none is).
fn intensity_band(bitrate: u32) -> usize {
    const THRESHOLDS: [u32; 21] = [
        1, 2, 3, 4, 5, 6, 7, 8, 16, 24, 36, 44, 50, 56, 62, 67, 72, 79, 88, 106, 134,
    ];
    let kbps = bitrate / 1000;
    THRESHOLDS.iter().position(|&t| kbps < t).unwrap_or(21)
}

/// Whether `support` (a frame and the overlap before it, pre-emphasised)
/// has an onset sharp enough that long blocks would smear it into the
/// silence before (pre-echo): a stretch of 60 samples much louder, after
/// high-passing, than what came before it with its masking.
fn transient(support: &[f32]) -> bool {
    const PART: usize = 60;
    let mut prev = 0f32;
    let energies: Vec<f32> = support
        .chunks(PART)
        .map(|c| {
            c.iter()
                .map(|&v| {
                    let d = v - prev;
                    prev = v;
                    d * d
                })
                .sum::<f32>()
        })
        .collect();
    let mut background = energies[0];
    for &e in &energies[1..] {
        // Loud enough to hear (-50 dB a sample), and 10 dB over the masking.
        if e > 1e-5 * PART as f32 && e > 10.0 * background {
            return true;
        }
        background = e.max(background * 0.6);
    }
    false
}

/// Short blocks: the frame's eight MDCTs of 120 coefficients, each over
/// its 240 samples, interleaved (coefficient `k` of block `j` at `k * 8 +
/// j`), as the decoder reads them.
fn mdct_short(support: &[f32], out: &mut [f32]) {
    static TABLE: std::sync::OnceLock<Vec<f32>> = std::sync::OnceLock::new();
    const N: usize = OVERLAP;
    let t = TABLE.get_or_init(|| {
        let n = N as f64;
        let rise = &CELT_WINDOW_PADDED[8..8 + OVERLAP];
        let scale = 65536.0 / n;
        let mut t = vec![0f32; 2 * N * N];
        for m in 0..2 * N {
            let w = if m < N { rise[m] } else { rise[2 * N - 1 - m] } as f64;
            let at = m as f64 + 0.5 + n / 2.0;
            for k in 0..N {
                let c = (std::f64::consts::PI / n * at * (k as f64 + 0.5)).cos();
                t[m * N + k] = (w * c * scale) as f32;
            }
        }
        t
    });
    let blocks = FRAME / N;
    out.iter_mut().for_each(|v| *v = 0.0);
    for j in 0..blocks {
        for (m, &s) in support[j * N..j * N + 2 * N].iter().enumerate() {
            if s == 0.0 {
                continue;
            }
            let row = &t[m * N..(m + 1) * N];
            for (k, b) in row.iter().enumerate() {
                out[k * blocks + j] += s * b;
            }
        }
    }
}

// ------------------------------------------------------------------ CELT

/// The CELT encoder for one stream of one or two channels.
pub struct Celt {
    channels: usize,
    /// The last `OVERLAP` pre-emphasised samples of each channel.
    overlap: [Vec<f32>; 2],
    /// The last input sample of each channel, for the pre-emphasis.
    emph: [f32; 2],
    /// Each channel's band energies as the decoder has them.
    energy: [[f32; MAX_BANDS]; 2],
    frames: u64,
    /// Bits a second, all channels: where intensity stereo starts.
    bitrate: u32,
    /// Short blocks every frame (tests).
    force_transient: bool,
    /// Long blocks every frame (tests).
    force_long: bool,
    /// The channels coded apart wherever they can be (tests).
    force_dual: bool,

    framebits: i32,
    transient: bool,
    /// Short blocks a frame: 8 when transient, else 1.
    blocks: usize,
    tf_change: [i32; MAX_BANDS],
    /// Each channel's band energies, linear, as measured.
    band_e: [[f32; MAX_BANDS]; 2],
    remaining: i32,
    remaining2: i32,
    coded_bands: usize,
    intensity_stereo: usize,
    dual_stereo: bool,
    anticollapse_needed: i32,
    caps: [i32; MAX_BANDS],
    fine_bits: [i32; MAX_BANDS],
    fine_priority: [i32; MAX_BANDS],
    pulses: [i32; MAX_BANDS],
}

impl Celt {
    pub fn new(channels: usize) -> Self {
        Self {
            channels,
            overlap: [vec![0.0; OVERLAP], vec![0.0; OVERLAP]],
            emph: [0.0; 2],
            energy: [[0.0; MAX_BANDS]; 2],
            frames: 0,
            bitrate: 128_000,
            force_transient: false,
            force_long: false,
            force_dual: false,
            framebits: 0,
            transient: false,
            blocks: 1,
            tf_change: [0; MAX_BANDS],
            band_e: [[0.0; MAX_BANDS]; 2],
            remaining: 0,
            remaining2: 0,
            coded_bands: 0,
            intensity_stereo: 0,
            dual_stereo: false,
            anticollapse_needed: 0,
            caps: [0; MAX_BANDS],
            fine_bits: [0; MAX_BANDS],
            fine_priority: [0; MAX_BANDS],
            pulses: [0; MAX_BANDS],
        }
    }

    fn normc(&self, bits: i32) -> i32 {
        (bits << (self.channels - 1) << SIZE) >> 2
    }

    /// One frame of `FRAME` samples a channel, coded in `nbytes` bytes.
    pub fn encode_frame(&mut self, pcm: &[&[f32]], nbytes: usize) -> Result<Vec<u8>, String> {
        let ch = self.channels;
        // Pre-emphasis, then the transform over the last frame's tail and
        // this frame.
        let mut supports = Vec::with_capacity(ch);
        for c in 0..ch {
            let mut support = Vec::with_capacity(OVERLAP + FRAME);
            support.extend_from_slice(&self.overlap[c]);
            for &s in &pcm[c][..FRAME] {
                support.push(s - EMPH * self.emph[c]);
                self.emph[c] = s;
            }
            self.overlap[c].copy_from_slice(&support[FRAME..]);
            supports.push(support);
        }
        // Short blocks where an onset would smear into what is before it.
        self.transient =
            !self.force_long && (self.force_transient || supports.iter().any(|s| transient(s)));
        self.blocks = if self.transient { FRAME / OVERLAP } else { 1 };
        let mut coeffs = vec![vec![0f32; FRAME]; ch];
        for c in 0..ch {
            if self.transient {
                mdct_short(&supports[c], &mut coeffs[c]);
            } else {
                mdct(&supports[c], &mut coeffs[c]);
            }
        }
        let mut rc = RangeEncoder::new(nbytes);
        self.framebits = nbytes as i32 * 8;
        // Not silent; no postfilter; transient or not (written where the
        // decoder reads them, by its own tests of the budget).
        let mut consumed = rc.tell();
        if consumed == 1 {
            rc.bit_logp(false, 15);
        }
        if consumed + 16 <= self.framebits {
            rc.bit_logp(false, 1);
            consumed = rc.tell();
        }
        if consumed + 3 <= self.framebits {
            rc.bit_logp(self.transient, 3);
        } else if self.transient {
            // Too few bits to say so: long blocks after all.
            self.transient = false;
            self.blocks = 1;
            for c in 0..ch {
                mdct(&supports[c], &mut coeffs[c]);
            }
        }

        // Each band's energy (log2, less its mean) and shape (unit length).
        let mut target = [[0f32; MAX_BANDS]; 2];
        let mut shapes = vec![vec![0f32; FRAME]; ch];
        for c in 0..ch {
            for i in 0..MAX_BANDS {
                let (a, b) = (
                    (CELT_FREQ_BANDS[i] as usize) << SIZE,
                    (CELT_FREQ_BANDS[i + 1] as usize) << SIZE,
                );
                let e = (1e-27f32 + coeffs[c][a..b].iter().map(|v| v * v).sum::<f32>()).sqrt();
                self.band_e[c][i] = e;
                target[c][i] = e.log2() - CELT_MEAN_ENERGY[i];
                for j in a..b {
                    shapes[c][j] = coeffs[c][j] / e;
                }
            }
        }

        let mut error = self.coarse_energy(&mut rc, &target);
        self.tf_changes(&mut rc);
        self.bitalloc(&mut rc, &shapes, &target);
        self.fine_energy(&mut rc, &mut error);
        self.quant_bands(&mut rc, &shapes);
        if self.anticollapse_needed != 0 {
            // No noise filling for collapsed short blocks.
            rc.bits(0, 1);
        }
        self.final_energy(&mut rc, &mut error);
        if ch == 1 {
            self.energy[1] = self.energy[0];
        }
        self.frames += 1;
        rc.done()
    }

    fn coarse_energy(
        &mut self,
        rc: &mut RangeEncoder,
        target: &[[f32; MAX_BANDS]; 2],
    ) -> [[f32; MAX_BANDS]; 2] {
        let mut alpha = [29440.0f32, 26112.0, 21248.0, 16384.0][SIZE] / 32768.0;
        let mut beta = 1.0 - [30147.0f32, 22282.0, 12124.0, 6554.0][SIZE] / 32768.0;
        let mut intra = 0;
        if rc.tell() + 3 <= self.framebits {
            // Intra (predicted from nothing before) the first frame only.
            let first = self.frames == 0;
            rc.bit_logp(first, 3);
            if first {
                intra = 1;
                alpha = 0.0;
                beta = 1.0 - 4915.0 / 32768.0;
            }
        }
        let model = &CELT_COARSE_ENERGY_DIST[SIZE][intra];
        let mut prev = [0f32; 2];
        let mut error = [[0f32; MAX_BANDS]; 2];
        for i in 0..MAX_BANDS {
            for c in 0..self.channels {
                let x = target[c][i];
                let old = self.energy[c][i].max(-9.0);
                let pred = old * alpha + prev[c];
                let mut qi = (x - pred + 0.5).floor() as i32;
                // Keep the budget for the bands still to come.
                let tell = rc.tell();
                let bits_left =
                    self.framebits - tell - 3 * self.channels as i32 * (MAX_BANDS - i) as i32;
                if i != 0 && bits_left < 30 {
                    if bits_left < 24 {
                        qi = qi.min(1);
                    }
                    if bits_left < 16 {
                        qi = qi.max(-1);
                    }
                }
                let available = self.framebits - tell;
                if available >= 15 {
                    let k = i.min(20) << 1;
                    qi = rc.laplace(qi, (model[k] as u32) << 7, (model[k + 1] as i32) << 6);
                } else if available >= 2 {
                    qi = qi.clamp(-1, 1);
                    rc.cdf(
                        ((2 * qi) ^ -((qi < 0) as i32)) as usize,
                        &CELT_MODEL_ENERGY_SMALL,
                    );
                } else if available >= 1 {
                    qi = qi.min(0);
                    rc.bit_logp(qi < 0, 1);
                } else {
                    qi = -1;
                }
                let e = old * alpha + prev[c] + qi as f32;
                self.energy[c][i] = e;
                prev[c] += beta * qi as f32;
                error[c][i] = x - e;
            }
        }
        error
    }

    /// Every band at one resolution: a long frame's own, or a transient
    /// frame's short blocks (resolution 1, the table's time end).
    fn tf_changes(&mut self, rc: &mut RangeEncoder) {
        let want = self.transient as i32;
        let mut bits = if self.transient { 2 } else { 4 };
        let mut consumed = rc.tell();
        let tf_select_bit = (consumed + bits < self.framebits) as i32;
        let mut diff = 0;
        let mut changed = 0;
        let mut res = [0i32; MAX_BANDS];
        for r in res.iter_mut() {
            if consumed + bits + tf_select_bit <= self.framebits {
                rc.bit_logp(diff != want, bits as u32);
                diff = want;
                consumed = rc.tell();
                changed |= diff;
            }
            *r = diff;
            bits = if self.transient { 4 } else { 5 };
        }
        let t = &CELT_TF_SELECT[SIZE][self.transient as usize];
        if tf_select_bit != 0 && t[0][changed as usize] != t[1][changed as usize] {
            rc.bit_logp(false, 1);
        }
        for i in 0..MAX_BANDS {
            self.tf_change[i] = t[0][res[i] as usize] as i32;
        }
    }

    /// Quanta of extra bits for each band that stands out above the
    /// spectrum's envelope (a tone, a formant): libopus's `dynalloc_analysis`,
    /// its follower from both sides and its boost per width, held to a third
    /// of the frame.
    fn boosts(&self, target: &[[f32; MAX_BANDS]; 2]) -> [i32; MAX_BANDS] {
        let mut out = [0i32; MAX_BANDS];
        let mut excess = [0f32; MAX_BANDS];
        for c in 0..self.channels {
            let e = &target[c];
            let mut f = [0f32; MAX_BANDS];
            f[0] = e[0];
            let mut last = 0;
            for i in 1..MAX_BANDS {
                if e[i] > e[i - 1] + 0.5 {
                    last = i;
                }
                f[i] = (f[i - 1] + 1.5).min(e[i]);
            }
            for i in (0..last).rev() {
                f[i] = f[i].min((f[i + 1] + 2.0).min(e[i]));
            }
            for i in 0..MAX_BANDS {
                excess[i] = excess[i].max((e[i] - f[i]).max(0.0));
            }
        }
        let budget = (self.framebits << 3) / 3;
        let mut total = 0;
        for i in 0..MAX_BANDS {
            let follower = excess[i].min(4.0);
            if follower < 1.0 {
                continue;
            }
            let width = (self.channels << SIZE) as i32 * CELT_FREQ_RANGE[i] as i32;
            let (count, bits) = if width < 6 {
                let b = follower as i32;
                (b, (b * width) << 3)
            } else if width > 48 {
                let b = (follower * 8.0) as i32;
                (b, ((b * width) << 3) / 8)
            } else {
                let b = (follower * width as f32 / 6.0) as i32;
                (b, (b * 6) << 3)
            };
            if total + bits > budget {
                break;
            }
            total += bits;
            out[i] = count;
        }
        out
    }

    /// The allocation's tilt toward low or high bands (5 is none), by the
    /// spectrum's own slope (libopus's `alloc_trim_analysis`, its tilt term).
    fn trim(&self, target: &[[f32; MAX_BANDS]; 2]) -> i32 {
        let end = MAX_BANDS as i32;
        let mut diff = 0f32;
        for c in 0..self.channels {
            for i in 0..(end - 1) as usize {
                diff += target[c][i] * (2 + 2 * i as i32 - end) as f32;
            }
        }
        diff /= (self.channels as i32 * (end - 1)) as f32;
        // (no extra tilt for transient frames: taking bits from the high
        // bands there let pre-echo back in, 50 times more of it)
        let trim = 5.0 - ((diff + 1.0) / 6.0).clamp(-2.0, 2.0);
        ((trim + 0.5).floor() as i32).clamp(0, 10)
    }

    /// The decoder's `ff_celt_bitalloc`, choosing as it goes: no boosts, the
    /// default trim, no band skipped, and stereo as two channels (dual)
    /// where there are the bits to say so.
    fn bitalloc(
        &mut self,
        rc: &mut RangeEncoder,
        shapes: &[Vec<f32>],
        target: &[[f32; MAX_BANDS]; 2],
    ) {
        let ch = self.channels as i32;
        let size = SIZE as i32;
        let (start, end) = (0usize, MAX_BANDS);
        let mut skip_startband = start;
        let mut skip_bit = 0;
        let mut intensitystereo_bit = 0;
        let mut dualstereo_bit = 0;
        let mut dynalloc = 6;
        let mut extrabits = 0;
        let mut boost = [0i32; MAX_BANDS];
        let wanted = self.boosts(target);
        let mut trim_offset = [0i32; MAX_BANDS];
        let mut threshold = [0i32; MAX_BANDS];
        let mut bits1 = [0i32; MAX_BANDS];
        let mut bits2 = [0i32; MAX_BANDS];
        let fr = |i: usize| CELT_FREQ_RANGE[i] as i32;
        let fb = |i: usize| CELT_FREQ_BANDS[i] as i32;

        if rc.tell() + 4 <= self.framebits {
            rc.cdf(SPREAD_NORMAL as usize, &CELT_MODEL_SPREAD);
        }
        for i in 0..MAX_BANDS {
            self.caps[i] =
                self.normc((CELT_STATIC_CAPS[SIZE][self.channels - 1][i] as i32 + 64) * fr(i));
        }
        let mut tbits_8ths = self.framebits << 3;
        for i in start..end {
            // A boost of `wanted[i]` quanta, one bit a quantum, as the
            // decoder reads it.
            let mut quanta = fr(i) << (ch - 1) << size;
            quanta = (quanta << 3).min((6 << 3).max(quanta));
            let mut b_dynalloc = dynalloc;
            let mut given = 0;
            while rc.tell_frac() + (b_dynalloc << 3) < tbits_8ths && boost[i] < self.caps[i] {
                let more = given < wanted[i];
                rc.bit_logp(more, b_dynalloc as u32);
                if !more {
                    break;
                }
                boost[i] += quanta;
                tbits_8ths -= quanta;
                b_dynalloc = 1;
                given += 1;
            }
            if boost[i] != 0 {
                dynalloc = (dynalloc - 1).max(2);
            }
        }
        let alloc_trim = self.trim(target);
        if rc.tell_frac() + (6 << 3) <= tbits_8ths {
            rc.cdf(alloc_trim as usize, &CELT_MODEL_ALLOC_TRIM);
        }
        tbits_8ths = (self.framebits << 3) - rc.tell_frac() - 1;
        self.anticollapse_needed = 0;
        if self.transient && size >= 2 && tbits_8ths >= ((size + 2) << 3) {
            self.anticollapse_needed = 1 << 3;
        }
        tbits_8ths -= self.anticollapse_needed;
        if tbits_8ths >= 1 << 3 {
            skip_bit = 1 << 3;
        }
        tbits_8ths -= skip_bit;
        if ch == 2 {
            intensitystereo_bit = CELT_LOG2_FRAC[end - start] as i32;
            if intensitystereo_bit <= tbits_8ths {
                tbits_8ths -= intensitystereo_bit;
                if tbits_8ths >= 1 << 3 {
                    dualstereo_bit = 1 << 3;
                    tbits_8ths -= 1 << 3;
                }
            } else {
                intensitystereo_bit = 0;
            }
        }
        for i in start..end {
            let trim = alloc_trim - 5 - size;
            let band = fr(i) * (end as i32 - i as i32 - 1);
            let duration = size + 3;
            let scale = duration + ch - 1;
            threshold[i] = ((3 * fr(i)) << duration >> 4).max(ch << 3);
            trim_offset[i] = (trim * (band << scale)) >> 6;
            if fr(i) << size == 1 {
                trim_offset[i] -= ch << 3;
            }
        }
        let mut low = 1;
        let mut high = VECTORS - 1;
        while low <= high {
            let center = (low + high) >> 1;
            let mut done = false;
            let mut total = 0;
            for i in (start..end).rev() {
                let mut bandbits = self.normc(fr(i) * CELT_STATIC_ALLOC[center as usize][i] as i32);
                if bandbits != 0 {
                    bandbits = (bandbits + trim_offset[i]).max(0);
                }
                bandbits += boost[i];
                if bandbits >= threshold[i] || done {
                    done = true;
                    total += bandbits.min(self.caps[i]);
                } else if bandbits >= ch << 3 {
                    total += ch << 3;
                }
            }
            if total > tbits_8ths {
                high = center - 1;
            } else {
                low = center + 1;
            }
        }
        high = low;
        low -= 1;
        for i in start..end {
            bits1[i] = self.normc(fr(i) * CELT_STATIC_ALLOC[low as usize][i] as i32);
            bits2[i] = if high >= VECTORS {
                self.caps[i]
            } else {
                self.normc(fr(i) * CELT_STATIC_ALLOC[high as usize][i] as i32)
            };
            if bits1[i] != 0 {
                bits1[i] = (bits1[i] + trim_offset[i]).max(0);
            }
            if bits2[i] != 0 {
                bits2[i] = (bits2[i] + trim_offset[i]).max(0);
            }
            if low != 0 {
                bits1[i] += boost[i];
            }
            bits2[i] += boost[i];
            if boost[i] != 0 {
                skip_startband = i;
            }
            bits2[i] = (bits2[i] - bits1[i]).max(0);
        }
        let mut low = 0;
        let mut high = 1 << ALLOC_STEPS;
        for _ in 0..ALLOC_STEPS {
            let center = (low + high) >> 1;
            let mut done = false;
            let mut total = 0;
            for j in (start..end).rev() {
                let bandbits = bits1[j] + ((center * bits2[j]) >> ALLOC_STEPS);
                if bandbits >= threshold[j] || done {
                    done = true;
                    total += bandbits.min(self.caps[j]);
                } else if bandbits >= ch << 3 {
                    total += ch << 3;
                }
            }
            if total > tbits_8ths {
                high = center;
            } else {
                low = center;
            }
        }
        let mut done = false;
        let mut total = 0;
        for i in (start..end).rev() {
            let mut bandbits = bits1[i] + ((low * bits2[i]) >> ALLOC_STEPS);
            if bandbits >= threshold[i] || done {
                done = true;
            } else {
                bandbits = if bandbits >= ch << 3 { ch << 3 } else { 0 };
            }
            bandbits = bandbits.min(self.caps[i]);
            self.pulses[i] = bandbits;
            total += bandbits;
        }
        self.coded_bands = end;
        loop {
            let j = self.coded_bands - 1;
            if j == skip_startband {
                tbits_8ths += skip_bit;
                break;
            }
            let mut remaining = tbits_8ths - total;
            let bandbits = remaining / (fb(j + 1) - fb(start));
            remaining -= bandbits * (fb(j + 1) - fb(start));
            let mut allocation = self.pulses[j] + bandbits * fr(j);
            allocation += (remaining - (fb(j) - fb(start))).max(0);
            if allocation >= threshold[j].max((ch + 1) << 3) {
                // Keep it: no band is skipped.
                rc.bit_logp(true, 1);
                break;
            }
            total -= self.pulses[j];
            if intensitystereo_bit != 0 {
                total -= intensitystereo_bit;
                intensitystereo_bit = CELT_LOG2_FRAC[j - start] as i32;
                total += intensitystereo_bit;
            }
            self.pulses[j] = if allocation >= ch << 3 { ch << 3 } else { 0 };
            total += self.pulses[j];
            self.coded_bands -= 1;
        }
        // Stereo: mid and side, intensity only from the band the bitrate
        // affords, and the channels coded apart (dual) where they have
        // little in common.
        self.intensity_stereo = 0;
        self.dual_stereo = false;
        if intensitystereo_bit != 0 {
            let at = intensity_band(self.bitrate).clamp(start, self.coded_bands);
            rc.uint((at - start) as u32, (self.coded_bands + 1 - start) as u32);
            self.intensity_stereo = at;
        }
        if self.intensity_stereo <= start {
            tbits_8ths += dualstereo_bit;
        } else if dualstereo_bit != 0 {
            let dual = self.force_dual || prefers_dual(&shapes[0], &shapes[1]);
            rc.bit_logp(dual, 1);
            self.dual_stereo = dual;
        }
        let mut remaining = tbits_8ths - total;
        let bandbits = remaining / (fb(self.coded_bands) - fb(start));
        remaining -= bandbits * (fb(self.coded_bands) - fb(start));
        for i in start..self.coded_bands {
            let bits = remaining.min(fr(i));
            self.pulses[i] += bits + bandbits * fr(i);
            remaining -= bits;
        }
        let mut i = start;
        while i < self.coded_bands {
            let n = fr(i) << size;
            let prev_extra = extrabits;
            self.pulses[i] += extrabits;
            if n > 1 {
                extrabits = (self.pulses[i] - self.caps[i]).max(0);
                self.pulses[i] -= extrabits;
                let dof = n * ch
                    + (ch == 2 && n > 2 && !self.dual_stereo && i < self.intensity_stereo) as i32;
                let temp = dof * (CELT_LOG_FREQ_RANGE[i] as i32 + (size << 3));
                let mut offset = (temp >> 1) - dof * FINE_OFFSET;
                if n == 2 {
                    offset += dof << 1;
                }
                if self.pulses[i] + offset < 2 * (dof << 3) {
                    offset += temp >> 2;
                } else if self.pulses[i] + offset < 3 * (dof << 3) {
                    offset += temp >> 3;
                }
                let fine_bits = (self.pulses[i] + offset + (dof << 2)) / (dof << 3);
                let max_bits = ((self.pulses[i] >> 3) >> (ch - 1)).clamp(0, MAX_FINE_BITS);
                self.fine_bits[i] = fine_bits.clamp(0, max_bits);
                self.fine_priority[i] =
                    (self.fine_bits[i] * (dof << 3) >= self.pulses[i] + offset) as i32;
                self.pulses[i] -= self.fine_bits[i] << (ch - 1) << 3;
            } else {
                extrabits = (self.pulses[i] - (ch << 3)).max(0);
                self.pulses[i] -= extrabits;
                self.fine_bits[i] = 0;
                self.fine_priority[i] = 1;
            }
            if extrabits > 0 {
                let mut fineextra = (extrabits >> (ch + 2)).min(MAX_FINE_BITS - self.fine_bits[i]);
                self.fine_bits[i] += fineextra;
                fineextra <<= ch + 2;
                self.fine_priority[i] = (fineextra >= extrabits - prev_extra) as i32;
                extrabits -= fineextra;
            }
            i += 1;
        }
        self.remaining = extrabits;
        while i < end {
            self.fine_bits[i] = self.pulses[i] >> (ch - 1) >> 3;
            self.pulses[i] = 0;
            self.fine_priority[i] = (self.fine_bits[i] < 1) as i32;
            i += 1;
        }
    }

    fn fine_energy(&mut self, rc: &mut RangeEncoder, error: &mut [[f32; MAX_BANDS]; 2]) {
        for i in 0..MAX_BANDS {
            let fb = self.fine_bits[i];
            if fb == 0 {
                continue;
            }
            let frac = 1i32 << fb;
            for c in 0..self.channels {
                let q2 = ((error[c][i] + 0.5) * frac as f32).floor() as i32;
                let q2 = q2.clamp(0, frac - 1);
                rc.bits(q2 as u32, fb as u32);
                let offset = (q2 as f32 + 0.5) * (1i32 << (14 - fb)) as f32 / 16384.0 - 0.5;
                self.energy[c][i] += offset;
                error[c][i] -= offset;
            }
        }
    }

    fn final_energy(&mut self, rc: &mut RangeEncoder, error: &mut [[f32; MAX_BANDS]; 2]) {
        let mut bits_left = self.framebits - rc.tell();
        for priority in 0..2 {
            let mut i = 0;
            while i < MAX_BANDS && bits_left >= self.channels as i32 {
                if self.fine_priority[i] != priority || self.fine_bits[i] >= MAX_FINE_BITS {
                    i += 1;
                    continue;
                }
                for c in 0..self.channels {
                    let q2 = (error[c][i] >= 0.0) as i32;
                    rc.bits(q2 as u32, 1);
                    let offset =
                        (q2 as f32 - 0.5) * (1i32 << (14 - self.fine_bits[i] - 1)) as f32 / 16384.0;
                    self.energy[c][i] += offset;
                    error[c][i] -= offset;
                    bits_left -= 1;
                }
                i += 1;
            }
        }
    }

    /// The decoder's `quant_bands`: each band's share of the bits, as it
    /// works them out, and the band coded with them.
    fn quant_bands(&mut self, rc: &mut RangeEncoder, shapes: &[Vec<f32>]) {
        let totalbits = (self.framebits << 3) - self.anticollapse_needed;
        let start = 0usize;
        let blocks = self.blocks as u32;
        for i in start..MAX_BANDS {
            let a = (CELT_FREQ_BANDS[i] as usize) << SIZE;
            let n = (CELT_FREQ_RANGE[i] as usize) << SIZE;
            let consumed = rc.tell_frac();
            let mut b = 0;
            if i != start {
                self.remaining -= consumed;
            }
            self.remaining2 = totalbits - consumed - 1;
            if i < self.coded_bands {
                let curr_balance = self.remaining / 3.min(self.coded_bands as i32 - i as i32);
                b = (self.remaining2 + 1)
                    .min(self.pulses[i] + curr_balance)
                    .clamp(0, (1 << 14) - 1);
            }
            if self.dual_stereo && i == self.intensity_stereo {
                self.dual_stereo = false;
            }
            let mut x = shapes[0][a..a + n].to_vec();
            if self.channels == 1 {
                self.quant_band(rc, i, &mut x, None, b, blocks, SIZE as i32, 0);
            } else {
                let mut y = shapes[1][a..a + n].to_vec();
                if self.dual_stereo {
                    self.quant_band(rc, i, &mut x, None, b >> 1, blocks, SIZE as i32, 0);
                    self.quant_band(rc, i, &mut y, None, b >> 1, blocks, SIZE as i32, 0);
                } else {
                    self.quant_band(rc, i, &mut x, Some(&mut y), b, blocks, SIZE as i32, 0);
                }
            }
            self.remaining += self.pulses[i] + consumed;
        }
    }

    /// `quant_band_template(..., quant = 1)`: what the decoder reads for a
    /// band, in its order, with `x` (and for a stereo pair `y`) transformed
    /// as the decoder's own layout has them before it codes them.
    fn quant_band(
        &mut self,
        rc: &mut RangeEncoder,
        band: usize,
        x: &mut [f32],
        y: Option<&mut [f32]>,
        b: i32,
        blocks: u32,
        duration: i32,
        level: i32,
    ) {
        let n0 = x.len();
        let mut n = n0;
        let stereo = y.is_some();
        let (mut b, mut blocks, mut duration) = (b, blocks, duration);
        let mut n_b = n / blocks as usize;
        let mut b0 = blocks;
        let longblocks = b0 == 1;
        if n == 1 {
            let mut signs = vec![x[0]];
            if let Some(y) = &y {
                signs.push(y[0]);
            }
            for v in signs {
                if self.remaining2 >= 1 << 3 {
                    rc.bits((v < 0.0) as u32, 1);
                    self.remaining2 -= 1 << 3;
                }
            }
            return;
        }
        if !stereo && level == 0 {
            // A band's own time-frequency resolution: blocks recombined, or
            // split further, as the decoder does to it.
            let mut tf_change = self.tf_change[band];
            let recombine = tf_change.max(0);
            for k in 0..recombine {
                haar1(x, n >> k, 1 << k);
            }
            blocks >>= recombine;
            n_b <<= recombine;
            while n_b & 1 == 0 && tf_change < 0 {
                haar1(x, n_b, blocks as usize);
                blocks <<= 1;
                n_b >>= 1;
                tf_change += 1;
            }
            b0 = blocks;
            if b0 > 1 {
                deinterleave_hadamard(x, n_b >> recombine, (b0 << recombine) as usize, longblocks);
            }
        }
        let cache_at = CELT_CACHE_INDEX[(duration + 1) as usize * MAX_BANDS + band] as usize;
        let cache = &CELT_CACHE_BITS[cache_at..];
        let mono_split =
            !stereo && duration >= 0 && b > cache[cache[0] as usize] as i32 + 12 && n > 2;
        if mono_split {
            n >>= 1;
            duration -= 1;
            blocks = (blocks + 1) >> 1;
        }
        if !(stereo || mono_split) {
            // A leaf: the pulses it can afford, and where they go.
            let mut q = bits2pulses(cache, b);
            let mut curr_bits = pulses2bits(cache, q);
            self.remaining2 -= curr_bits;
            while self.remaining2 < 0 && q > 0 {
                self.remaining2 += curr_bits;
                q -= 1;
                curr_bits = pulses2bits(cache, q);
                self.remaining2 -= curr_bits;
            }
            if q != 0 {
                let k = if q < 8 {
                    q
                } else {
                    (8 + (q & 7)) << ((q >> 3) - 1)
                };
                exp_rotation(x, blocks as usize, k, SPREAD_NORMAL);
                let pulses = pvq_search(x, k);
                let (n, k) = (n as u32, k as u32);
                rc.uint(icwrs(&pulses), pvq_u(n, k) + pvq_u(n, k + 1));
            }
            return;
        }

        // Two halves (or a stereo pair) and the angle between them.
        let (first, second): (&mut [f32], &mut [f32]) = match y {
            Some(y) => (x, y),
            None => x.split_at_mut(n),
        };
        let pulse_cap = CELT_LOG_FREQ_RANGE[band] as i32 + duration * 8;
        let offset = (pulse_cap >> 1)
            - if stereo && n == 2 {
                QTHETA_OFFSET_TWOPHASE
            } else {
                QTHETA_OFFSET
            };
        let qn = if stereo && band >= self.intensity_stereo {
            1
        } else {
            compute_qn(n as i32, b, offset, pulse_cap, stereo)
        };
        let mut itheta = stereo_itheta(first, second, stereo);
        let tell = rc.tell_frac();
        if qn != 1 {
            let q = ((itheta * qn + 8192) >> 14).clamp(0, qn);
            if stereo && n > 2 {
                // The stepped distribution: angles near 0 three times as likely.
                let (x0, p0) = (qn / 2, 3);
                let ft = p0 * (x0 + 1) + x0;
                let (fl, fh) = if q <= x0 {
                    (p0 * q, p0 * (q + 1))
                } else {
                    ((q - 1 - x0) + (x0 + 1) * p0, (q - x0) + (x0 + 1) * p0)
                };
                rc.encode(fl as u32, fh as u32, ft as u32);
            } else if stereo || b0 > 1 {
                rc.uint(q as u32, (qn + 1) as u32);
            } else {
                rc.uint_tri(q as u32, qn as u32);
            }
            itheta = q * 16384 / qn;
            if stereo {
                if itheta == 0 {
                    let (l, r) = (self.band_e[0][band], self.band_e[1][band]);
                    intensity_stereo(first, second, l, r);
                } else {
                    stereo_split(first, second);
                }
            }
        } else if stereo {
            // Intensity: out of phase is said with a bit, then one shape.
            let inv = itheta > 8192;
            if inv {
                second.iter_mut().for_each(|v| *v = -*v);
            }
            let (l, r) = (self.band_e[0][band], self.band_e[1][band]);
            intensity_stereo(first, second, l, r);
            if b > 2 << 3 && self.remaining2 > 2 << 3 {
                rc.bit_logp(inv, 2);
            }
            itheta = 0;
        }
        let qalloc = rc.tell_frac() - tell;
        b -= qalloc;
        let mut delta = if itheta == 0 {
            -16384
        } else if itheta == 16384 {
            16384
        } else {
            let imid = celt_cos(itheta as i16) as i32;
            let iside = celt_cos((16384 - itheta) as i16) as i32;
            round_mul16(((n as i32) - 1) << 7, celt_log2tan(iside, imid))
        };

        if n == 2 && stereo {
            let sbits = if itheta != 0 && itheta != 16384 {
                1 << 3
            } else {
                0
            };
            let mbits = b - sbits;
            self.remaining2 -= qalloc + sbits;
            let c = itheta > 8192;
            let (x2, y2) = if c { (second, first) } else { (first, second) };
            if sbits != 0 {
                let sign = x2[0] * y2[1] - x2[1] * y2[0] < 0.0;
                rc.bits(sign as u32, 1);
            }
            self.quant_band(rc, band, x2, None, mbits, blocks, duration, level);
            return;
        }
        if b0 > 1 && !stereo && itheta & 0x3fff != 0 {
            if itheta > 8192 {
                delta -= delta >> (4 - duration);
            } else {
                delta = 0.min(delta + (((n as i32) << 3) >> (5 - duration)));
            }
        }
        let mut mbits = ((b - delta) / 2).clamp(0, b);
        let mut sbits = b - mbits;
        self.remaining2 -= qalloc;
        let next_level = if stereo { 0 } else { level + 1 };
        let mut rebalance = self.remaining2;
        if mbits >= sbits {
            self.quant_band(rc, band, first, None, mbits, blocks, duration, next_level);
            rebalance = mbits - (rebalance - self.remaining2);
            if rebalance > 3 << 3 && itheta != 0 {
                sbits += rebalance - (3 << 3);
            }
            self.quant_band(rc, band, second, None, sbits, blocks, duration, next_level);
        } else {
            self.quant_band(rc, band, second, None, sbits, blocks, duration, next_level);
            rebalance = sbits - (rebalance - self.remaining2);
            if rebalance > 3 << 3 && itheta != 16384 {
                mbits += rebalance - (3 << 3);
            }
            self.quant_band(rc, band, first, None, mbits, blocks, duration, next_level);
        }
    }
}

// ------------------------------------------------------------------ Opus

/// An Opus encoder: 48 kHz in, CELT packets of 20 ms out, at a constant
/// bitrate. See the [module docs](self).
pub struct Encoder {
    channels: usize,
    celt: Celt,
    /// Bytes a packet (its table-of-contents byte included).
    packet_bytes: usize,
    pending: [Vec<f32>; 2],
    /// Samples a channel pushed so far.
    pushed: u64,
}

/// Samples a channel the decoder's output runs behind the input (the
/// transform's overlap, half before the frame): the `pre_skip` of the
/// stream's header.
pub const DELAY: usize = OVERLAP;

impl Encoder {
    /// `channels` (1 or 2) at `bitrate` bits a second, all channels
    /// together (kept between 6 and 510 kb/s a channel... and 1275 bytes a
    /// packet, Opus's largest).
    pub fn new(channels: usize, bitrate: u32) -> Result<Self, String> {
        if channels != 1 && channels != 2 {
            return Err(format!(
                "{channels} channels: Opus streams here are mono or stereo"
            ));
        }
        let bytes = (bitrate as usize / 400).clamp(15 * channels, 1275);
        let mut celt = Celt::new(channels);
        celt.bitrate = (bytes * 400) as u32;
        Ok(Self {
            channels,
            celt,
            packet_bytes: bytes,
            pending: [Vec::new(), Vec::new()],
            pushed: 0,
        })
    }

    pub fn channels(&self) -> usize {
        self.channels
    }

    /// The bitrate packets come out at.
    pub fn bitrate(&self) -> u32 {
        (self.packet_bytes * 400) as u32
    }

    /// The `OpusHead` a container carries (Ogg's first page, Matroska's
    /// `CodecPrivate`): version 1, the channels, [`DELAY`] samples to skip,
    /// 48 kHz, no gain, channel mapping family 0.
    pub fn head(&self) -> Vec<u8> {
        let mut h = b"OpusHead".to_vec();
        h.push(1);
        h.push(self.channels as u8);
        h.extend_from_slice(&(DELAY as u16).to_le_bytes());
        h.extend_from_slice(&48_000u32.to_le_bytes());
        h.extend_from_slice(&0i16.to_le_bytes());
        h.push(0);
        h
    }

    /// Adds samples (48 kHz, one slice per channel, equal lengths) and
    /// returns the packets for every frame now complete.
    pub fn push(&mut self, planar: &[&[f32]]) -> Vec<Vec<u8>> {
        for c in 0..self.channels {
            let src = planar.get(c).or(planar.first()).copied().unwrap_or(&[]);
            self.pending[c].extend_from_slice(src);
        }
        self.pushed += planar.first().map_or(0, |p| p.len()) as u64;
        let mut packets = Vec::new();
        while self.pending[0].len() >= FRAME {
            packets.push(self.frame());
        }
        packets
    }

    /// Ends the stream: what is left, padded with silence, and enough more
    /// for the delay to come out. Returns those packets.
    pub fn finish(&mut self) -> Vec<Vec<u8>> {
        let mut packets = Vec::new();
        let owed = self.pending[0].len() + DELAY;
        let frames = owed.div_ceil(FRAME);
        for c in 0..self.channels {
            self.pending[c].resize(frames * FRAME, 0.0);
        }
        for _ in 0..frames {
            packets.push(self.frame());
        }
        packets
    }

    /// Samples a channel pushed so far: with [`DELAY`], the stream's length.
    pub fn samples(&self) -> u64 {
        self.pushed
    }

    fn frame(&mut self) -> Vec<u8> {
        let pcm: Vec<Vec<f32>> = (0..self.channels)
            .map(|c| self.pending[c].drain(..FRAME).collect())
            .collect();
        let refs: Vec<&[f32]> = pcm.iter().map(Vec::as_slice).collect();
        // CELT only, fullband, 20 ms (configuration 31), one frame.
        let toc = (31u8 << 3) | (((self.channels == 2) as u8) << 2);
        let body = self
            .celt
            .encode_frame(&refs, self.packet_bytes - 1)
            .unwrap_or_else(|_| vec![0; self.packet_bytes - 1]);
        let mut packet = Vec::with_capacity(self.packet_bytes);
        packet.push(toc);
        packet.extend_from_slice(&body);
        packet
    }
}

/// Sound encoded as Opus, with what a container needs to carry it.
#[derive(Debug, Clone)]
pub struct Encoded {
    /// The `OpusHead`.
    pub head: Vec<u8>,
    /// Packets of 20 ms.
    pub packets: Vec<Vec<u8>>,
    pub channels: u8,
    /// Samples (48 kHz) to skip at the start: [`DELAY`].
    pub pre_skip: u32,
    /// The sound's length, samples a channel at 48 kHz.
    pub samples: u64,
    /// Samples of the last packet past the end, to trim.
    pub padding: u32,
}

impl Encoded {
    /// As an Ogg Opus file (`.opus`).
    pub fn to_ogg(&self) -> Vec<u8> {
        crate::ogg::write_opus(&self.head, &self.packets, self.pre_skip, self.samples)
    }
}

/// `pcm` (any rate; one channel stays mono, more are taken as their first
/// two) as Opus at `bitrate` bits a second, resampled to 48 kHz first if it
/// is not.
pub fn encode(pcm: &crate::pcm::Pcm, bitrate: u32) -> Result<Encoded, String> {
    let channels: Vec<Vec<f32>> = pcm.channels.iter().take(2).cloned().collect();
    if channels.is_empty() {
        return Err("no channels".into());
    }
    let channels = if pcm.sample_rate == 48_000 {
        channels
    } else {
        crate::mix::resample(&channels, pcm.sample_rate, 48_000)
    };
    let mut enc = Encoder::new(channels.len(), bitrate)?;
    let refs: Vec<&[f32]> = channels.iter().map(Vec::as_slice).collect();
    let mut packets = enc.push(&refs);
    packets.extend(enc.finish());
    let samples = channels[0].len() as u64;
    let padding = (packets.len() as u64 * FRAME as u64).saturating_sub(DELAY as u64 + samples);
    Ok(Encoded {
        head: enc.head(),
        packets,
        channels: channels.len() as u8,
        pre_skip: DELAY as u32,
        samples,
        padding: padding as u32,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::opus::Decoder;

    fn tone(hz: f32, amp: f32, n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| (i as f32 * hz * std::f32::consts::TAU / 48_000.0).sin() * amp)
            .collect()
    }

    /// `pcm` through the encoder and this crate's decoder, `pre_skip`
    /// dropped as a player drops it.
    fn round_trip(pcm: &[Vec<f32>], bitrate: u32) -> Vec<Vec<f32>> {
        round_trip_with(pcm, bitrate, |_| {})
    }

    fn round_trip_with(
        pcm: &[Vec<f32>],
        bitrate: u32,
        set: impl FnOnce(&mut Encoder),
    ) -> Vec<Vec<f32>> {
        let mut enc = Encoder::new(pcm.len(), bitrate).unwrap();
        set(&mut enc);
        let refs: Vec<&[f32]> = pcm.iter().map(Vec::as_slice).collect();
        let mut packets = enc.push(&refs);
        packets.extend(enc.finish());
        for p in &packets {
            assert_eq!(p.len(), enc.packet_bytes, "constant bitrate");
        }
        let mut dec = Decoder::new(&enc.head()).unwrap();
        let mut out = vec![Vec::new(); pcm.len()];
        for p in &packets {
            let d = dec.decode(Some(p)).unwrap();
            for (o, c) in out.iter_mut().zip(d) {
                o.extend(c);
            }
        }
        for o in &mut out {
            o.drain(..DELAY.min(o.len()));
            o.truncate(pcm[0].len());
        }
        out
    }

    fn snr(a: &[f32], b: &[f32]) -> f32 {
        let signal: f32 = a.iter().map(|v| v * v).sum();
        let noise: f32 = a.iter().zip(b).map(|(x, y)| (x - y) * (x - y)).sum();
        10.0 * (signal / noise.max(1e-20)).log10()
    }

    #[test]
    fn the_range_coder_reads_back() {
        use crate::opus::rc::Rc;
        let mut e = RangeEncoder::new(64);
        e.bit_logp(true, 3);
        e.uint(1234, 5000);
        e.bits(5, 3);
        e.cdf(2, &CELT_MODEL_SPREAD);
        let v = e.laplace(-4, 72 << 7, 127 << 6);
        e.uint_tri(5, 8);
        let tell = e.tell();
        let frame = e.done().unwrap();
        let mut d = Rc::new(&frame, frame.len());
        d.raw_init(frame.len(), frame.len() as u32);
        assert_eq!(d.dec_log(3), 1);
        assert_eq!(d.dec_uint(5000), 1234);
        assert_eq!(d.get_raw(3), 5);
        assert_eq!(d.dec_cdf(&CELT_MODEL_SPREAD), 2);
        assert_eq!(d.dec_laplace(72 << 7, 127 << 6), v);
        assert_eq!(d.dec_uint_tri(8), 5);
        assert_eq!(d.tell() as i32, tell);
    }

    #[test]
    fn pulses_index_and_back() {
        for y in [vec![3, -1, 0, 2], vec![0, 0, -5, 0, 1, 0], vec![1, -1]] {
            let k: u32 = y.iter().map(|v: &i32| v.unsigned_abs()).sum();
            let n = y.len() as u32;
            let i = icwrs(&y);
            assert!(i < pvq_u(n, k) + pvq_u(n, k + 1));
            let mut back = vec![0; y.len()];
            crate::opus::celt::cwrsi_for_tests(n, k, i, &mut back);
            assert_eq!(back, y);
        }
    }

    #[test]
    fn a_tone_comes_back() {
        let a = tone(440.0, 0.5, 48_000);
        let out = round_trip(std::slice::from_ref(&a), 96_000);
        let s = snr(&a[4800..], &out[0][4800..]);
        assert!(s > 35.0, "SNR {s:.1} dB");
    }

    #[test]
    fn stereo_keeps_its_sides_apart() {
        let (l, r) = (tone(330.0, 0.4, 48_000), tone(1250.0, 0.3, 48_000));
        let out = round_trip(&[l.clone(), r.clone()], 160_000);
        let (sl, sr) = (
            snr(&l[4800..], &out[0][4800..]),
            snr(&r[4800..], &out[1][4800..]),
        );
        assert!(sl > 22.0 && sr > 16.0, "SNR {sl:.1} / {sr:.1} dB");
    }

    #[test]
    fn low_bitrates_still_fit() {
        let a = tone(1000.0, 0.8, 9600);
        for bitrate in [6_000, 12_000, 24_000] {
            let out = round_trip(&[a.clone(), a.clone()], bitrate);
            assert_eq!(out[0].len(), 9600, "{bitrate}");
        }
    }

    #[test]
    fn an_opus_file_plays_back_through_our_ogg_reader() {
        let pcm = crate::pcm::Pcm {
            sample_rate: 44_100,
            channels: vec![tone(440.0 * 48_000.0 / 44_100.0, 0.5, 44_100)],
        };
        let enc = encode(&pcm, 64_000).unwrap();
        assert_eq!(enc.samples, 48_000, "resampled to 48 kHz");
        let file = enc.to_ogg();
        let (packets, granule) = crate::ogg::packets(&file).unwrap();
        assert_eq!(granule as u64, DELAY as u64 + 48_000);
        let mut dec = Decoder::new(&packets[0].data).unwrap();
        let mut out = Vec::new();
        for p in &packets[2..] {
            out.extend(dec.decode(Some(&p.data)).unwrap().remove(0));
        }
        let out = &out[DELAY..DELAY + 48_000];
        let a = tone(440.0, 0.5, 48_000);
        let s = snr(&a[4800..44_000], &out[4800..44_000]);
        assert!(s > 15.0, "SNR {s:.1} dB");
    }

    #[test]
    fn webm_carries_the_sound_beside_the_pictures() {
        use crate::webm::{mux_webm_av, WebmAudio, WebmCodec, WebmFrame, WebmParams};
        let frame = crate::hevc::Yuv420Frame::new(64, 48);
        let (data, _) = crate::vp9::encode_intra_frame(&frame);
        let frames: Vec<WebmFrame> = (0..30)
            .map(|i| WebmFrame {
                data: &data,
                alpha: None,
                timecode: i * 1000 / 30,
                keyframe: true,
            })
            .collect();
        let (l, r) = (tone(330.0, 0.4, 48_000), tone(990.0, 0.3, 48_000));
        let enc = encode(
            &crate::pcm::Pcm {
                sample_rate: 48_000,
                channels: vec![l.clone(), r.clone()],
            },
            128_000,
        )
        .unwrap();
        let audio = WebmAudio {
            head: &enc.head,
            channels: enc.channels,
            pre_skip: enc.pre_skip,
            packets: &enc.packets,
            padding: enc.padding,
        };
        let params = WebmParams {
            width: 64,
            height: 48,
            codec: WebmCodec::Vp9,
            timecode_scale_ns: 1_000_000,
            frames: &frames,
        };
        let file = mux_webm_av(&params, Some(&audio), None);
        let sound = crate::opus::decode_webm(&file).expect("its sound decodes");
        assert_eq!(sound.planes.len(), 2);
        assert_eq!(
            sound.planes[0].len(),
            48_000,
            "pre-skip and padding trimmed"
        );
        let sl = snr(&l[4800..44_000], &sound.planes[0][4800..44_000]);
        let sr = snr(&r[4800..44_000], &sound.planes[1][4800..44_000]);
        assert!(sl > 15.0 && sr > 12.0, "SNR {sl:.1} / {sr:.1} dB");
        // And the pictures are still there.
        let mut pictures = 0;
        crate::decode::decode_video(&file, |_, _| {
            pictures += 1;
            Ok(())
        })
        .unwrap();
        assert_eq!(pictures, 30);
    }

    #[test]
    fn short_blocks_carry_a_tone_as_long_ones_do() {
        // Every frame forced short: the short transform's scale and place
        // must match the decoder's, or the tone would not come back.
        let a = tone(440.0, 0.5, 48_000);
        let out = round_trip_with(std::slice::from_ref(&a), 96_000, |e| {
            e.celt.force_transient = true
        });
        let s = snr(&a[4800..], &out[0][4800..]);
        assert!(s > 15.0, "SNR {s:.1} dB");
    }

    /// Energy in the 10 ms before a click, after it is coded.
    fn pre_echo(force_long: bool) -> f32 {
        let mut click = vec![0f32; 48_000];
        // An onset in the middle of a frame (frame 20 starts at 19200).
        for (i, v) in click[19_680..20_160].iter_mut().enumerate() {
            *v = (i as f32 * 0.3).sin() * 0.8 * (-(i as f32) / 200.0).exp();
        }
        let out = round_trip_with(std::slice::from_ref(&click), 64_000, |e| {
            if force_long {
                e.celt.force_long = true;
            }
        });
        out[0][19_200..19_660].iter().map(|v| v * v).sum()
    }

    #[test]
    fn short_blocks_keep_an_onset_from_smearing_before_it() {
        let (short, long) = (pre_echo(false), pre_echo(true));
        assert!(
            short * 100.0 < long,
            "pre-echo {short:.2e} with short blocks, {long:.2e} without"
        );
    }

    #[test]
    fn correlated_stereo_is_coded_as_mid_and_side() {
        // Nearly the same in both ears: mid and side spend the bits on one
        // signal, where coding the channels apart spends them twice.
        let l = tone(440.0, 0.5, 48_000);
        let r: Vec<f32> = l
            .iter()
            .zip(tone(1300.0, 0.02, 48_000))
            .map(|(a, b)| 0.9 * a + b)
            .collect();
        let joint = round_trip(&[l.clone(), r.clone()], 64_000);
        let dual = round_trip_with(&[l.clone(), r.clone()], 64_000, |e| {
            e.celt.force_dual = true
        });
        let j = snr(&l[4800..], &joint[0][4800..]);
        let d = snr(&l[4800..], &dual[0][4800..]);
        assert!(j > d + 3.0 && j > 32.0, "joint {j:.1} dB, dual {d:.1} dB");
    }
}
