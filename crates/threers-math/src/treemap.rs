//! Rectangles whose areas are values, as near square as they go: d3's
//! `treemapSquarify` (Bruls, Huizing and van Wijk), at the golden ratio.
//!
//! ```
//! use threers_math::squarify;
//!
//! let tiles = squarify(&[6.0, 6.0, 4.0, 3.0, 2.0, 2.0, 1.0], [0.0, 0.0, 6.0, 4.0]);
//! let area: f32 = tiles.iter().map(|t| t[2] * t[3]).sum();
//! assert!((area - 24.0).abs() < 1e-3);
//! // Each tile's area is its share of the whole.
//! assert!((tiles[0][2] * tiles[0][3] - 6.0).abs() < 1e-3);
//! ```

/// `values`' tiles in `[x, y, width, height]`, each `[x, y, width, height]`
/// with an area in proportion to its value, laid out largest first in rows
/// that keep them near square; returned in `values`' order. Values that are
/// not positive get no area.
pub fn squarify(values: &[f32], rect: [f32; 4]) -> Vec<[f32; 4]> {
    let mut order: Vec<usize> = (0..values.len()).collect();
    // (NaN, infinite and negative values take no room)
    let v = |i: usize| {
        if values[i].is_finite() {
            values[i].max(0.0)
        } else {
            0.0
        }
    };
    order.sort_by(|&a, &b| v(b).total_cmp(&v(a)));
    let mut out = vec![[rect[0], rect[1], 0.0, 0.0]; values.len()];
    let (mut x0, mut y0) = (rect[0], rect[1]);
    let (x1, y1) = (rect[0] + rect[2], rect[1] + rect[3]);
    let mut value: f32 = order.iter().map(|&i| v(i)).sum();
    let ratio = (1.0 + 5f32.sqrt()) / 2.0;
    let n = order.len();
    let (mut i0, mut i1) = (0, 0);
    while i0 < n {
        let (dx, dy) = (x1 - x0, y1 - y0);
        // The next tile with a value.
        let mut sum;
        loop {
            sum = v(order[i1]);
            i1 += 1;
            if sum > 0.0 || i1 >= n {
                break;
            }
        }
        if sum <= 0.0 {
            break;
        }
        let (mut lo, mut hi) = (sum, sum);
        let alpha = (dy / dx).max(dx / dy) / (value * ratio);
        let mut beta = sum * sum * alpha;
        let mut best = (hi / beta).max(beta / lo);
        // More in this row while that keeps them as square, or squarer.
        while i1 < n {
            let next = v(order[i1]);
            let s = sum + next;
            let (l, h) = (lo.min(next), hi.max(next));
            beta = s * s * alpha;
            let worse = (h / beta).max(beta / l);
            if worse > best {
                break;
            }
            (sum, lo, hi, best) = (s, l, h, worse);
            i1 += 1;
        }
        // The row: across the top of what is left if that is taller than
        // wide (d3's dice), else down its left (slice).
        let share = if value > 0.0 { sum / value } else { 1.0 };
        let row = &order[i0..i1];
        if dx < dy {
            let h = dy * share;
            let mut x = x0;
            for &i in row {
                let w = if sum > 0.0 { dx * v(i) / sum } else { 0.0 };
                out[i] = [x, y0, w, h];
                x += w;
            }
            y0 += h;
        } else {
            let w = dx * share;
            let mut y = y0;
            for &i in row {
                let h = if sum > 0.0 { dy * v(i) / sum } else { 0.0 };
                out[i] = [x0, y, w, h];
                y += h;
            }
            x0 += w;
        }
        value -= sum;
        i0 = i1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Bruls et al.'s example, which d3's tests use: 6, 6, 4, 3, 2, 2, 1 in
    /// a 6 × 4 box.
    #[test]
    fn the_papers_example() {
        let t = squarify(&[6.0, 6.0, 4.0, 3.0, 2.0, 2.0, 1.0], [0.0, 0.0, 6.0, 4.0]);
        let want = [
            [0.0, 0.0, 3.0, 2.0],
            [0.0, 2.0, 3.0, 2.0],
            [3.0, 0.0, 1.714, 2.333],
            [4.714, 0.0, 1.286, 2.333],
            // (the rest, 3 × 1.667, is wider than tall: down its left)
            [3.0, 2.333, 2.4, 0.833],
            [3.0, 3.167, 2.4, 0.833],
            [5.4, 2.333, 0.6, 1.667],
        ];
        for (got, want) in t.iter().zip(want) {
            for k in 0..4 {
                assert!((got[k] - want[k]).abs() < 2e-3, "{got:?} vs {want:?}");
            }
        }
    }

    #[test]
    fn order_zeros_and_nothing() {
        let t = squarify(&[1.0, 0.0, 3.0, f32::NAN], [0.0, 0.0, 4.0, 1.0]);
        assert!(
            (t[2][2] * t[2][3] - 3.0).abs() < 1e-4,
            "in the values' order"
        );
        assert_eq!(t[1][2] * t[1][3], 0.0);
        assert_eq!(t[3][2] * t[3][3], 0.0);
        assert!(squarify(&[], [0.0, 0.0, 1.0, 1.0]).is_empty());
        assert_eq!(squarify(&[0.0], [0.0, 0.0, 1.0, 1.0])[0][2], 0.0);
    }
}
