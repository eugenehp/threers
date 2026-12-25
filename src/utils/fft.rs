//! A radix-2 fast Fourier transform, and an image's Fourier amplitudes.
//!
//! [`fft`] and [`fft2`] are the transforms the glare pass builds its kernel
//! with. [`image_visibility`] is what an interferometer measures of an
//! image: by the van Cittert–Zernike theorem each baseline samples the
//! image's Fourier transform (its "visibility") at a spatial frequency set
//! by the baseline's length over the wavelength. A ring's visibility
//! amplitude rings in turn, with nulls spaced by the inverse of its
//! diameter — the signature the Event Horizon Telescope fits its ring
//! sizes with, and a thin photon ring's the one a space baseline would see
//! (Johnson et al. 2020).

use std::f64::consts::PI;

/// An in-place radix-2 FFT of `data` (length a power of two); `inverse`
/// flips the sign and does not scale.
pub fn fft(data: &mut [(f64, f64)], inverse: bool) {
    let n = data.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            data.swap(i, j);
        }
    }
    let sign = if inverse { 1.0 } else { -1.0 };
    let mut len = 2;
    while len <= n {
        let ang = sign * 2.0 * PI / len as f64;
        let (wr, wi) = (ang.cos(), ang.sin());
        for start in (0..n).step_by(len) {
            let (mut cr, mut ci) = (1.0, 0.0);
            for k in 0..len / 2 {
                let (ar, ai) = data[start + k];
                let (br, bi) = data[start + k + len / 2];
                let (tr, ti) = (br * cr - bi * ci, br * ci + bi * cr);
                data[start + k] = (ar + tr, ai + ti);
                data[start + k + len / 2] = (ar - tr, ai - ti);
                let ncr = cr * wr - ci * wi;
                ci = cr * wi + ci * wr;
                cr = ncr;
            }
        }
        len <<= 1;
    }
}

/// A 2-D FFT of an `n × n` row-major grid, rows then columns.
pub fn fft2(data: &mut [(f64, f64)], n: usize, inverse: bool) {
    for row in data.chunks_mut(n) {
        fft(row, inverse);
    }
    let mut col = vec![(0.0, 0.0); n];
    for x in 0..n {
        for y in 0..n {
            col[y] = data[y * n + x];
        }
        fft(&mut col, inverse);
        for y in 0..n {
            data[y * n + x] = col[y];
        }
    }
}

/// The largest grid [`image_visibility`] transforms on (a side).
pub const MAX_VISIBILITY_GRID: usize = 1024;

/// The side of the square grid [`image_visibility`] transforms a
/// `width × height` image on: the next power of two at least twice its
/// larger side, at most [`MAX_VISIBILITY_GRID`].
pub fn visibility_grid(width: usize, height: usize) -> usize {
    (2 * width.max(height).max(1))
        .next_power_of_two()
        .clamp(2, MAX_VISIBILITY_GRID)
}

/// The visibility amplitude of a `width × height` row-major image of
/// intensities: the image centred in a zero-padded square grid of side `n`
/// (the next power of two at least twice its larger side, so the
/// frequencies are sampled twice as finely as the image alone gives, up to
/// [`MAX_VISIBILITY_GRID`]), transformed, as `|V| / |V(0)|` with zero
/// frequency at the grid's centre (`n / 2, n / 2`). Grid cell `k` from the
/// centre is `k / n` cycles a pixel. Returns `n` and the `n × n` amplitudes;
/// all zero for an image with no light.
pub fn image_visibility(values: &[f32], width: usize, height: usize) -> (usize, Vec<f32>) {
    let side = width.max(height).max(1);
    let n = visibility_grid(width, height);
    // A larger image than the grid holds is sampled down into it.
    let step = side.div_ceil(n / 2).max(1);
    let (w, h) = (width.div_ceil(step), height.div_ceil(step));
    let mut grid = vec![(0.0, 0.0); n * n];
    let (ox, oy) = ((n - w) / 2, (n - h) / 2);
    for y in 0..h {
        for x in 0..w {
            let mut sum = 0.0;
            for sy in 0..step {
                for sx in 0..step {
                    let (px, py) = (x * step + sx, y * step + sy);
                    if px < width && py < height {
                        let v = values.get(py * width + px).copied().unwrap_or(0.0);
                        if v.is_finite() {
                            sum += v as f64;
                        }
                    }
                }
            }
            grid[(oy + y) * n + ox + x] = (sum, 0.0);
        }
    }
    fft2(&mut grid, n, false);
    let zero = grid[0].0.hypot(grid[0].1);
    let mut out = vec![0.0f32; n * n];
    if zero > 0.0 {
        let half = n / 2;
        for v in 0..n {
            for u in 0..n {
                let (re, im) = grid[v * n + u];
                // fftshift: zero frequency to the centre.
                let (su, sv) = ((u + half) % n, (v + half) % n);
                out[sv * n + su] = (re.hypot(im) / zero) as f32;
            }
        }
    }
    (n, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A thin ring of diameter d pixels: |V| along a baseline is |J0(π d q)|
    /// (q in cycles a pixel), whose first null is at q = 2.405 / (π d).
    #[test]
    fn a_rings_first_null_is_where_bessel_puts_it() {
        let (w, d) = (128usize, 40.0f64);
        let mut img = vec![0.0f32; w * w];
        for y in 0..w {
            for x in 0..w {
                let r = ((x as f64 - 63.5).powi(2) + (y as f64 - 63.5).powi(2)).sqrt();
                img[y * w + x] = (-0.5 * ((r - d / 2.0) / 0.7).powi(2)).exp() as f32;
            }
        }
        let (n, vis) = image_visibility(&img, w, w);
        assert_eq!(n, 256);
        assert!((vis[n / 2 * n + n / 2] - 1.0).abs() < 1e-6, "|V(0)| = 1");
        // The first minimum along +u.
        let row = &vis[n / 2 * n + n / 2..n / 2 * n + n];
        let k = (1..row.len() - 1)
            .find(|&k| row[k] < row[k - 1] && row[k] <= row[k + 1])
            .unwrap();
        let want = 2.405 / (PI * d) * n as f64;
        assert!(
            (k as f64 - want).abs() <= 1.0,
            "first null at cell {k}, Bessel puts it at {want:.1}"
        );
    }

    #[test]
    fn a_dark_image_has_no_visibility() {
        let (n, vis) = image_visibility(&[0.0; 16], 4, 4);
        assert_eq!(n, 8);
        assert!(vis.iter().all(|&v| v == 0.0));
    }
}
