//! How thick a set of values lies along their axis: a Gaussian kernel
//! density estimate, as violin and ridgeline plots draw (R's `density`,
//! with its default bandwidth, `bw.nrd0`).
//!
//! ```
//! use threers_math::{kde, silverman};
//!
//! let v = [1.0, 2.0, 3.0, 4.0, 5.0];
//! let bw = silverman(&v);
//! assert!((bw - 0.9736).abs() < 1e-3);
//! let at: Vec<f32> = (0..=60).map(|i| -2.0 + i as f32 * 0.2).collect();
//! let d = kde(&v, bw, &at);
//! // Its area is one.
//! let area: f32 = d.iter().sum::<f32>() * 0.2;
//! assert!((area - 1.0).abs() < 1e-2);
//! ```

/// Silverman's rule of thumb for a bandwidth (R's `bw.nrd0`): 0.9 times
/// the lesser of the standard deviation and the middle half's width over
/// 1.34, times n to the minus a fifth. Values that are not finite are
/// left out; under two values, or none spread, 1 or a tenth of the value.
pub fn silverman(values: &[f32]) -> f32 {
    let mut v: Vec<f32> = values.iter().copied().filter(|v| v.is_finite()).collect();
    let n = v.len();
    if n < 2 {
        return v
            .first()
            .map_or(1.0, |x| if *x == 0.0 { 1.0 } else { x.abs() * 0.1 });
    }
    v.sort_by(f32::total_cmp);
    let mean = v.iter().sum::<f32>() / n as f32;
    let sd = (v.iter().map(|x| (x - mean) * (x - mean)).sum::<f32>() / (n - 1) as f32).sqrt();
    let q = |p: f32| {
        let at = (n - 1) as f32 * p;
        let (i, f) = (at.floor() as usize, at.fract());
        if i + 1 < n {
            v[i] + (v[i + 1] - v[i]) * f
        } else {
            v[i]
        }
    };
    let iqr = (q(0.75) - q(0.25)) / 1.34;
    // (as R does: the deviation if the middle half is flat, and so on)
    let lo = match (sd > 0.0, iqr > 0.0) {
        (true, true) => sd.min(iqr),
        (true, false) => sd,
        (false, true) => iqr,
        (false, false) => v[0].abs().max(1.0),
    };
    0.9 * lo * (n as f32).powf(-0.2)
}

/// The density of `values` at each of `at`, from a Gaussian kernel with a
/// standard deviation of `bandwidth`: each value a bell of area 1/n.
pub fn kde(values: &[f32], bandwidth: f32, at: &[f32]) -> Vec<f32> {
    let v: Vec<f32> = values.iter().copied().filter(|v| v.is_finite()).collect();
    if v.is_empty() || bandwidth.is_nan() || bandwidth <= 0.0 {
        return vec![0.0; at.len()];
    }
    let k = 1.0 / (v.len() as f32 * bandwidth * (2.0 * std::f32::consts::PI).sqrt());
    at.iter()
        .map(|&x| {
            v.iter()
                .map(|&s| {
                    let u = (x - s) / bandwidth;
                    (-0.5 * u * u).exp()
                })
                .sum::<f32>()
                * k
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `bw.nrd0`'s formula, worked in f64 (numpy's type-7 percentiles):
    /// sd 2.7903, IQR/1.34 = (8.05 − 3.55)/1.34 = 3.358, so
    /// 0.9 · 2.7903 · 7^−0.2 = 1.70166.
    #[test]
    fn bandwidth_by_silvermans_rule() {
        let bw = silverman(&[2.1, 3.5, 3.6, 4.0, 7.9, 8.2, 9.0]);
        assert!((bw - 1.70166).abs() < 1e-4, "{bw}");
        assert_eq!(silverman(&[]), 1.0);
        assert!((silverman(&[5.0]) - 0.5).abs() < 1e-6);
        assert!(silverman(&[3.0, 3.0, 3.0]) > 0.0);
    }

    #[test]
    fn symmetric_and_peaked_at_one_value() {
        let at = [-1.0, 0.0, 1.0];
        let d = kde(&[0.0], 1.0, &at);
        assert!((d[1] - 0.398_94).abs() < 1e-4);
        assert!((d[0] - d[2]).abs() < 1e-6);
        assert!(d[0] < d[1]);
        assert_eq!(kde(&[], 1.0, &at), vec![0.0; 3]);
        assert_eq!(kde(&[1.0, f32::NAN], 0.0, &at), vec![0.0; 3]);
    }
}
