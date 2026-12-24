//! Back-to-front ordering of Gaussian splats: a stable radix sort of their
//! centres by depth along an axis. See the README for an example.
//!
//! A frame's sort is three sweeps over the splats:
//!
//! 1. **Keys.** Depth along the axis, quantised to 24 bits over the range
//!    the bounding box spans on it (worked out from its corners, so no sweep
//!    is spent finding it). The centres are kept as three separate arrays
//!    and the loop runs over fixed-width chunks with no branches, which the
//!    compiler makes SIMD — NEON, SSE, or wasm `simd128` where enabled.
//! 2. **Low digit.** Both digits' histograms are counted, and then the splats
//!    scattered by their low 12 bits, key and index together.
//! 3. **High digit.** The (key, index) pairs read back in order — no gather
//!    by index — and scattered by their high 12 bits, which leaves the
//!    indices in order.

/// Bits a depth is quantised to.
const BITS: u32 = 24;
/// Bits a pass sorts by.
const RADIX: u32 = BITS / 2;
const BUCKETS: usize = 1 << RADIX;
const MASK: u32 = BUCKETS as u32 - 1;
/// The largest key, as a float.
const MAX: f32 = ((1u32 << BITS) - 1) as f32;
/// Splats the key loop handles at once: wide enough for any SIMD width.
const LANES: usize = 16;

/// Splat centres, kept ready to sort along any axis.
///
/// The centres may be split into parts — consecutive runs, each a set of
/// splats with a transform of its own — and sorted together, each part along
/// its own plane ([`sort_planes`](Self::sort_planes)).
#[derive(Debug, Clone, Default)]
pub struct DepthSort {
    x: Vec<f32>,
    y: Vec<f32>,
    z: Vec<f32>,
    /// The parts, in order: where each ends, and the bounding box of its
    /// finite centres. One part, the whole, unless [`set_parts`](Self::set_parts)
    /// says otherwise.
    parts: Vec<Part>,
    keys: Vec<u32>,
    /// `key << 32 | index`, after the low-digit pass.
    pairs: Vec<u64>,
    order: Vec<u32>,
}

#[derive(Debug, Clone, Copy)]
struct Part {
    end: usize,
    min: [f32; 3],
    max: [f32; 3],
}

impl DepthSort {
    /// Ready to sort `centres`. Its order starts as theirs.
    pub fn new(centres: &[[f32; 3]]) -> Self {
        Self::from_columns(
            centres.iter().map(|p| p[0]).collect(),
            centres.iter().map(|p| p[1]).collect(),
            centres.iter().map(|p| p[2]).collect(),
        )
    }

    /// Ready to sort centres given as three columns of equal length — the
    /// form [`columns`](Self::columns) hands out, to sort on another thread.
    ///
    /// # Panics
    ///
    /// If the columns' lengths differ.
    pub fn from_columns(x: Vec<f32>, y: Vec<f32>, z: Vec<f32>) -> Self {
        assert!(
            x.len() == y.len() && y.len() == z.len(),
            "columns of different lengths"
        );
        let n = x.len();
        let mut s = Self {
            x,
            y,
            z,
            parts: Vec::new(),
            keys: Vec::new(),
            pairs: Vec::new(),
            order: (0..n as u32).collect(),
        };
        s.set_parts(&[n]);
        s
    }

    /// Split the centres into consecutive parts ending (exclusively) at
    /// `ends`, for [`sort_planes`](Self::sort_planes). `[len]` is one part.
    ///
    /// # Panics
    ///
    /// If `ends` is empty, does not rise, or does not end at
    /// [`len`](Self::len).
    pub fn set_parts(&mut self, ends: &[usize]) {
        assert!(
            ends.last() == Some(&self.len()) && ends.windows(2).all(|w| w[0] <= w[1]),
            "parts must rise to the number of centres"
        );
        let mut start = 0;
        self.parts = ends
            .iter()
            .map(|&end| {
                let mut min = [f32::INFINITY; 3];
                let mut max = [f32::NEG_INFINITY; 3];
                for i in start..end {
                    let p = [self.x[i], self.y[i], self.z[i]];
                    if p.iter().all(|v| v.is_finite()) {
                        for k in 0..3 {
                            min[k] = min[k].min(p[k]);
                            max[k] = max[k].max(p[k]);
                        }
                    }
                }
                start = end;
                Part { end, min, max }
            })
            .collect();
    }

    /// How many parts the centres are split into.
    pub fn parts(&self) -> usize {
        self.parts.len()
    }

    /// The centres, as their `x`, `y` and `z` columns.
    pub fn columns(&self) -> [&[f32]; 3] {
        [&self.x, &self.y, &self.z]
    }

    /// How many centres there are.
    pub fn len(&self) -> usize {
        self.x.len()
    }

    pub fn is_empty(&self) -> bool {
        self.x.is_empty()
    }

    /// The last sort's order: indices into the centres.
    pub fn order(&self) -> &[u32] {
        &self.order
    }

    /// The order as floats, which hold indices below 2²⁴ exactly — the form a
    /// shader's float storage takes — into `out`, resized to fit.
    pub fn order_f32(&self, out: &mut Vec<f32>) {
        out.clear();
        out.extend(self.order.iter().map(|&i| i as f32));
    }

    /// Order the centres by ascending `axis · centre`, stably. With the view
    /// axis (row 2 of a model-view matrix, along which view-space z grows
    /// towards the camera) that is farthest first. A centre that is not
    /// finite sorts with the farthest (key 0), and so is drawn first. Every
    /// part is sorted along the same axis.
    pub fn sort(&mut self, axis: [f32; 3]) {
        let planes = vec![[axis[0], axis[1], axis[2], 0.0]; self.parts.len()];
        self.sort_planes(&planes);
    }

    /// Order the centres by ascending `plane · (centre, 1)`, stably, part `k`
    /// by `planes[k]`: with row 2 of each part's model-view matrix, by
    /// view-space z across them all, farthest first. Unlike
    /// [`sort`](Self::sort) the planes' scale matters, since depths from
    /// different parts are compared.
    ///
    /// # Panics
    ///
    /// If there is not one plane a part.
    pub fn sort_planes(&mut self, planes: &[[f32; 4]]) {
        assert_eq!(planes.len(), self.parts.len(), "one plane a part");
        let n = self.len();
        if n == 0 {
            return;
        }
        // The range each part's box spans along its plane: each term at
        // whichever end of the box makes it least, or most.
        let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
        for (part, plane) in self.parts.iter().zip(planes) {
            if part.min[0] > part.max[0] {
                continue; // no finite centres (the box is still inverted)
            }
            let (mut a, mut b) = (plane[3], plane[3]);
            for k in 0..3 {
                let (u, v) = (plane[k] * part.min[k], plane[k] * part.max[k]);
                a += u.min(v);
                b += u.max(v);
            }
            lo = lo.min(a);
            hi = hi.max(b);
        }
        let scale = if hi > lo && (hi - lo).is_finite() {
            MAX / (hi - lo)
        } else {
            0.0
        };
        if !lo.is_finite() {
            lo = 0.0;
        }
        self.keys.resize(n, 0);
        let mut start = 0;
        for k in 0..self.parts.len() {
            let end = self.parts[k].end;
            self.make_keys(start..end, planes[k], lo, scale);
            start = end;
        }

        let mut low = vec![0u32; BUCKETS];
        let mut high = vec![0u32; BUCKETS];
        for &k in &self.keys {
            low[(k & MASK) as usize] += 1;
            high[(k >> RADIX) as usize] += 1;
        }
        exclusive_sums(&mut low);
        exclusive_sums(&mut high);

        self.pairs.resize(n, 0);
        for (i, &k) in self.keys.iter().enumerate() {
            let slot = &mut low[(k & MASK) as usize];
            self.pairs[*slot as usize] = (k as u64) << 32 | i as u64;
            *slot += 1;
        }
        self.order.resize(n, 0);
        for &p in &self.pairs {
            let slot = &mut high[(p >> (32 + RADIX)) as usize];
            self.order[*slot as usize] = p as u32;
            *slot += 1;
        }
    }

    /// `keys[i] = ((plane · (centre_i, 1) − lo) · scale)` clamped to
    /// `0..=MAX` over `range`, a non-finite depth to 0.
    fn make_keys(&mut self, range: std::ops::Range<usize>, plane: [f32; 4], lo: f32, scale: f32) {
        let [ax, ay, az, aw] = plane;
        let key = |x: f32, y: f32, z: f32| {
            let d = ((ax * x + ay * y + az * z + aw) - lo) * scale;
            // Not `clamp`, which keeps a NaN: `max` takes 0 over one. The cast
            // saturates.
            #[allow(clippy::manual_clamp)]
            let k = d.max(0.0).min(MAX) as u32;
            k
        };
        let (kc, kr) = self.keys[range.clone()].as_chunks_mut::<LANES>();
        let (xc, xr) = self.x[range.clone()].as_chunks::<LANES>();
        let (yc, yr) = self.y[range.clone()].as_chunks::<LANES>();
        let (zc, zr) = self.z[range].as_chunks::<LANES>();
        for (((k, x), y), z) in kc.iter_mut().zip(xc).zip(yc).zip(zc) {
            for l in 0..LANES {
                k[l] = key(x[l], y[l], z[l]);
            }
        }
        for (((k, &x), &y), &z) in kr.iter_mut().zip(xr).zip(yr).zip(zr) {
            *k = key(x, y, z);
        }
    }
}

fn exclusive_sums(counts: &mut [u32]) {
    let mut sum = 0;
    for c in counts {
        let here = *c;
        *c = sum;
        sum += here;
    }
}
