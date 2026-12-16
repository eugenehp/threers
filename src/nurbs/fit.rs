//! Least-squares curve approximation — fit a B-spline *near* a run of points
//! rather than through them.
//!
//! [`construct::interpolate`](super::construct::interpolate) puts every input
//! point on the curve, which is right for shared boundary vertices and wrong for
//! measured data: a traced neurite, a GPS track or a scanned edge has noise that
//! interpolation dutifully reproduces, and it spends one span per point. The
//! functions here go the other way — few control points, the curve passing
//! within a tolerance — which is what compression and smoothing want.
//!
//! Choices, and why:
//!
//! * **End points are pinned.** The first and last control points equal the
//!   first and last data points (Piegl & Tiller A9.7), so fitted runs that share
//!   an end point — the branches of a tree, the pieces of a split polyline — stay
//!   joined without a constraint between fits.
//! * **Knots are clamped and uniform** ([`uniform_clamped_knots`]). The knot
//!   vector is then a function of `(degree, n_ctrl)` alone, so a stored curve is
//!   its control points and nothing else. Knots averaged from the data
//!   parameters (P&T eq. 9.69) fit a little better but must be stored.
//! * **Normal equations, banded.** `NᵀN` has bandwidth `degree`, so the solve is
//!   `O(n_ctrl · degree²)`: fitting a few thousand control points is a
//!   few-millisecond job, where a dense solve would be cubic.
//! * **A weak pull toward the chord.** A knot span that no data parameter falls
//!   in leaves its control point undetermined. Each interior control point is
//!   tied, with a weight ~1e-9 of the data term, to the chord between the pinned
//!   ends at its Greville abscissa: invisible when the system is well posed, and
//!   a sensible answer (the straight line) where it is not — where a plain ridge
//!   would pull the point toward the origin.

use super::basis::{basis_funcs_fixed, find_span, uniform_clamped_knots};
use super::v3;
use super::{NurbsCurve, NurbsError, V3};

/// Weight of the chord prior relative to the mean diagonal of `NᵀN`.
const CHORD_PRIOR: f64 = 1e-9;

/// Chord-length parameters in `[0, 1]`, one per point. Coincident points share a
/// parameter; an all-coincident run falls back to uniform spacing.
pub fn chord_params(points: &[V3]) -> Vec<f64> {
    let n = points.len();
    let mut d = vec![0.0; n];
    for i in 1..n {
        d[i] = d[i - 1] + v3::dist(points[i - 1], points[i]);
    }
    let total = d.last().copied().unwrap_or(0.0);
    if total > 0.0 {
        d.iter_mut().for_each(|x| *x /= total);
    } else if n > 1 {
        d.iter_mut()
            .enumerate()
            .for_each(|(i, x)| *x = i as f64 / (n - 1) as f64);
    }
    d
}

/// The non-zero basis functions of each parameter: `(first control index,
/// values)` — `degree + 1` values starting at `first`.
struct Rows {
    first: Vec<usize>,
    vals: Vec<[f64; 16]>,
}

impl Rows {
    fn new(params: &[f64], degree: usize, n_ctrl: usize, knots: &[f64]) -> Self {
        let mut first = Vec::with_capacity(params.len());
        let mut vals = Vec::with_capacity(params.len());
        for &u in params {
            let span = find_span(degree, n_ctrl, knots, u);
            first.push(span - degree);
            vals.push(
                basis_funcs_fixed(span, u, degree, knots).expect("degree < 16 checked by caller"),
            );
        }
        Self { first, vals }
    }

    fn eval(&self, r: usize, degree: usize, ctrl: &[V3]) -> V3 {
        let mut p = [0.0; 3];
        for j in 0..=degree {
            p = v3::add(p, v3::scale(ctrl[self.first[r] + j], self.vals[r][j]));
        }
        p
    }
}

/// Fit a clamped, uniform-knot, degree-`degree` B-spline with `n_ctrl` control
/// points to `points` at the given parameters, in the least-squares sense, with
/// both end points interpolated.
///
/// `params` must be non-decreasing in `[0, 1]` with `params[0] = 0` and
/// `params[last] = 1` (see [`chord_params`]).
pub fn approximate(
    points: &[V3],
    params: &[f64],
    degree: usize,
    n_ctrl: usize,
) -> Result<NurbsCurve, NurbsError> {
    let ctrl = approximate_ctrl(
        points,
        params,
        degree,
        n_ctrl,
        &Rows::new(
            params,
            degree,
            n_ctrl,
            &uniform_clamped_knots(degree, n_ctrl),
        ),
    )?;
    NurbsCurve::new(degree, uniform_clamped_knots(degree, n_ctrl), &ctrl, None)
}

fn approximate_ctrl(
    points: &[V3],
    params: &[f64],
    degree: usize,
    n_ctrl: usize,
    rows: &Rows,
) -> Result<Vec<V3>, NurbsError> {
    check(points, params, degree, n_ctrl)?;
    let (a, b) = (points[0], points[points.len() - 1]);
    let k = n_ctrl - 2; // unknowns: control points 1 ..= n_ctrl-2
    let mut ctrl = vec![a; n_ctrl];
    ctrl[n_ctrl - 1] = b;
    if k == 0 {
        return Ok(ctrl);
    }
    let p = degree;
    // lower band of NᵀN: band[i][d] = A[i][i-d], d = 0..=p
    let mut band = vec![[0.0f64; 16]; k];
    let mut rhs = vec![[0.0f64; 3]; k];
    for r in 1..points.len() - 1 {
        let (f, v) = (rows.first[r], &rows.vals[r]);
        // residual after the pinned end points
        let mut res = points[r];
        for (j, &vj) in v.iter().enumerate().take(p + 1) {
            if f + j == 0 {
                res = v3::sub(res, v3::scale(a, vj));
            } else if f + j == n_ctrl - 1 {
                res = v3::sub(res, v3::scale(b, vj));
            }
        }
        for j in 0..=p {
            let ci = f + j;
            if ci == 0 || ci == n_ctrl - 1 {
                continue;
            }
            let i = ci - 1;
            rhs[i] = v3::add(rhs[i], v3::scale(res, v[j]));
            for jj in 0..=j {
                let cj = f + jj;
                if cj == 0 || cj == n_ctrl - 1 {
                    continue;
                }
                band[i][ci - cj] += v[j] * v[jj];
            }
        }
    }
    // chord prior at the Greville abscissae
    let knots = uniform_clamped_knots(degree, n_ctrl);
    let mean_diag = band.iter().map(|r| r[0]).sum::<f64>() / k as f64;
    let lambda = CHORD_PRIOR * mean_diag.max(1.0);
    for i in 0..k {
        let c = i + 1;
        let g = knots[c + 1..=c + p].iter().sum::<f64>() / p as f64;
        band[i][0] += lambda;
        rhs[i] = v3::add(
            rhs[i],
            v3::scale(v3::add(a, v3::scale(v3::sub(b, a), g)), lambda),
        );
    }
    let x = solve_banded_spd(band, rhs, p).ok_or(NurbsError::Incompatible(
        "normal equations are not positive definite",
    ))?;
    ctrl[1..=k].copy_from_slice(&x);
    Ok(ctrl)
}

fn check(points: &[V3], params: &[f64], degree: usize, n_ctrl: usize) -> Result<(), NurbsError> {
    if degree == 0 || degree >= 16 || n_ctrl <= degree {
        return Err(NurbsError::DegreeTooHigh { degree, n_ctrl });
    }
    if points.len() < 2 || params.len() != points.len() {
        return Err(NurbsError::Underdetermined {
            points: points.len(),
            n_ctrl,
        });
    }
    Ok(())
}

/// Cholesky on a symmetric positive-definite band matrix (lower band, width
/// `p`), then forward and back substitution — three right-hand sides at once.
fn solve_banded_spd(
    mut l: Vec<[f64; 16]>,
    mut y: Vec<[f64; 3]>,
    p: usize,
) -> Option<Vec<[f64; 3]>> {
    let k = l.len();
    for j in 0..k {
        // L[j][j]² = A[j][j] − Σ of the row's off-diagonal squares (band offsets 1..=p)
        let s = l[j][0] - l[j][1..=p.min(j)].iter().map(|x| x * x).sum::<f64>();
        if s.is_nan() || s <= 0.0 {
            return None;
        }
        let djj = s.sqrt();
        l[j][0] = djj;
        // L[i][j] for i in j+1 ..= j+p
        for i in j + 1..(j + p + 1).min(k) {
            let d = i - j;
            let mut s = l[i][d];
            // Σ_t L[i][t]·L[j][t] over t < j within both bands
            for t in (i.saturating_sub(p))..j {
                s -= l[i][i - t] * l[j][j - t];
            }
            l[i][d] = s / djj;
        }
    }
    // L z = y
    for i in 0..k {
        for t in i.saturating_sub(p)..i {
            let c = l[i][i - t];
            y[i] = v3::sub(y[i], v3::scale(y[t], c));
        }
        y[i] = v3::scale(y[i], 1.0 / l[i][0]);
    }
    // Lᵀ x = z
    for i in (0..k).rev() {
        for t in i + 1..(i + p + 1).min(k) {
            let c = l[t][t - i];
            y[i] = v3::sub(y[i], v3::scale(y[t], c));
        }
        y[i] = v3::scale(y[i], 1.0 / l[i][0]);
    }
    Some(y)
}

/// Parameters halfway between neighbouring points, and the polyline there.
pub fn midpoints(points: &[V3], params: &[f64]) -> (Vec<f64>, Vec<V3>) {
    params
        .windows(2)
        .zip(points.windows(2))
        .filter(|(u, _)| u[1] > u[0])
        .map(|(u, q)| (0.5 * (u[0] + u[1]), v3::scale(v3::add(q[0], q[1]), 0.5)))
        .unzip()
}

/// The polyline through `points` at chord parameter `u`, interpolating linearly.
pub fn polyline_at(points: &[V3], params: &[f64], u: f64) -> V3 {
    let i = params
        .partition_point(|&t| t <= u)
        .clamp(1, params.len() - 1);
    let (u0, u1) = (params[i - 1], params[i]);
    let f = if u1 > u0 {
        ((u - u0) / (u1 - u0)).clamp(0.0, 1.0)
    } else {
        0.0
    };
    v3::add(
        points[i - 1],
        v3::scale(v3::sub(points[i], points[i - 1]), f),
    )
}

/// A fit that meets a tolerance.
#[derive(Debug, Clone)]
pub struct ToleranceFit {
    pub curve: NurbsCurve,
    /// Parameter of each input point on `curve`.
    pub params: Vec<f64>,
    /// Largest distance found between the curve and the input polyline at the
    /// same parameter (see [`approximate_within`] for where it is checked).
    pub max_error: f64,
}

/// The fewest control points (from `degree + 1` up to `max_ctrl`) for which
/// the fitted curve stays within `tol` of the input polyline. `Ok(None)` when
/// `max_ctrl` is not enough.
///
/// The search doubles the number of free control points until a fit passes,
/// then bisects. That assumes the error falls as control points are added —
/// true in practice for least squares on nested-ish knot vectors, not
/// guaranteed, so the result is the fewest *found*, within a factor of two of
/// the true minimum in the worst case.
///
/// The error is checked against the polyline at the same chord-length
/// parameter — an upper bound on the point-to-curve distance — at every input
/// point, **halfway between neighbouring points**, and at the middle of every
/// knot span. The last two matter: with nearly as many control points as data
/// points a least-squares spline can pass every point and still swing far off
/// between them, and a check at the data alone reports that fit as perfect.
pub fn approximate_within(
    points: &[V3],
    degree: usize,
    tol: f64,
    max_ctrl: usize,
) -> Result<Option<ToleranceFit>, NurbsError> {
    let params = chord_params(points);
    let (mid_u, mid_ref) = midpoints(points, &params);
    let try_fit = |n_ctrl: usize| -> Result<(Vec<V3>, f64), NurbsError> {
        let knots = uniform_clamped_knots(degree, n_ctrl);
        let rows = Rows::new(&params, degree, n_ctrl, &knots);
        let ctrl = approximate_ctrl(points, &params, degree, n_ctrl, &rows)?;
        let at = |u: f64| -> V3 {
            let span = find_span(degree, n_ctrl, &knots, u);
            let b = basis_funcs_fixed(span, u, degree, &knots).expect("degree < 16");
            (0..=degree).fold([0.0; 3], |p, j| {
                v3::add(p, v3::scale(ctrl[span - degree + j], b[j]))
            })
        };
        let mut err = (0..points.len())
            .map(|r| v3::dist(rows.eval(r, degree, &ctrl), points[r]))
            .fold(0.0, f64::max);
        if err <= tol {
            err = mid_u
                .iter()
                .zip(&mid_ref)
                .map(|(&u, &q)| v3::dist(at(u), q))
                .fold(err, f64::max);
        }
        if err <= tol {
            for w in knots[degree..=n_ctrl].windows(2).filter(|w| w[1] > w[0]) {
                let u = 0.5 * (w[0] + w[1]);
                err = err.max(v3::dist(at(u), polyline_at(points, &params, u)));
            }
        }
        Ok((ctrl, err))
    };
    let min_ctrl = degree + 1;
    // free control points beyond the minimum: 0, 1, 2, 4, 8, …
    let mut lo: Option<usize> = None; // largest count known to fail
    let mut hi: Option<(usize, Vec<V3>, f64)> = None;
    let mut extra = 0;
    while min_ctrl + extra <= max_ctrl {
        let (ctrl, err) = try_fit(min_ctrl + extra)?;
        if err <= tol {
            hi = Some((min_ctrl + extra, ctrl, err));
            break;
        }
        lo = Some(min_ctrl + extra);
        extra = if extra == 0 { 1 } else { 2 * extra };
    }
    let Some(mut hi) = hi else { return Ok(None) };
    let mut lo = lo.map_or(min_ctrl as i64 - 1, |l| l as i64);
    while hi.0 as i64 - lo > 1 {
        let mid = ((lo + hi.0 as i64) / 2) as usize;
        let (ctrl, err) = try_fit(mid)?;
        if err <= tol {
            hi = (mid, ctrl, err);
        } else {
            lo = mid as i64;
        }
    }
    let (n_ctrl, ctrl, max_error) = hi;
    Ok(Some(ToleranceFit {
        curve: NurbsCurve::new(degree, uniform_clamped_knots(degree, n_ctrl), &ctrl, None)?,
        params,
        max_error,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wiggle(n: usize) -> Vec<V3> {
        (0..n)
            .map(|i| {
                let s = i as f64 / (n - 1) as f64;
                [10.0 * s, (6.0 * s).sin(), 0.3 * (17.0 * s).cos()]
            })
            .collect()
    }

    #[test]
    fn reproduces_a_spline_exactly() {
        // data sampled from a cubic with 7 control points is fitted back exactly
        let ctrl: Vec<V3> = (0..7)
            .map(|i| [i as f64, ((i * 3) % 5) as f64, (i * i % 4) as f64])
            .collect();
        let truth = NurbsCurve::new(3, uniform_clamped_knots(3, 7), &ctrl, None).unwrap();
        let params: Vec<f64> = (0..200).map(|i| i as f64 / 199.0).collect();
        let pts: Vec<V3> = params.iter().map(|&u| truth.point(u)).collect();
        let fit = approximate(&pts, &params, 3, 7).unwrap();
        for i in 0..7 {
            assert!(v3::dist(fit.control_point(i), ctrl[i]) < 1e-7, "ctrl {i}");
        }
    }

    #[test]
    fn end_points_are_pinned() {
        let pts = wiggle(150);
        let fit = approximate(&pts, &chord_params(&pts), 3, 6).unwrap();
        assert!(v3::dist(fit.point(0.0), pts[0]) < 1e-12);
        assert!(v3::dist(fit.point(1.0), pts[149]) < 1e-12);
    }

    #[test]
    fn within_meets_tolerance_and_is_minimal_among_tried() {
        let pts = wiggle(400);
        for tol in [0.5, 0.1, 0.01, 0.001] {
            let f = approximate_within(&pts, 3, tol, 300)
                .unwrap()
                .expect("reachable");
            assert!(f.max_error <= tol);
            for (p, &u) in pts.iter().zip(&f.params) {
                assert!(v3::dist(f.curve.point(u), *p) <= tol + 1e-12);
            }
            // one fewer control point fails (or is below the minimum)
            let n = f.curve.n_control();
            if n > 4 {
                let g = approximate(&pts, &f.params, 3, n - 1).unwrap();
                let err = pts
                    .iter()
                    .zip(&f.params)
                    .map(|(p, &u)| v3::dist(g.point(u), *p))
                    .fold(0.0, f64::max);
                assert!(err > tol, "tol {tol}: {} control points also pass", n - 1);
            }
        }
    }

    #[test]
    fn within_rejects_fits_that_swing_between_points() {
        // a short, sharply bent run with a tolerance far below its bend: the only
        // way to "pass" every point is a spline that overshoots between them
        let pts: Vec<V3> = (0..12)
            .map(|i| {
                let s = i as f64;
                [s, if i % 2 == 0 { 0.0 } else { 0.8 }, 0.1 * s * s]
            })
            .collect();
        if let Some(f) = approximate_within(&pts, 3, 0.01, 11).unwrap() {
            let (mu, mref) = midpoints(&pts, &f.params);
            for (u, q) in mu.iter().zip(&mref) {
                assert!(
                    v3::dist(f.curve.point(*u), *q) <= 0.01 + 1e-12,
                    "swing at u={u}"
                );
            }
            let dense = (0..=1000).map(|i| i as f64 / 1000.0);
            for u in dense {
                assert!(
                    v3::dist(f.curve.point(u), polyline_at(&pts, &f.params, u)) < 0.5,
                    "u={u}"
                );
            }
        }
    }

    #[test]
    fn polyline_at_interpolates() {
        let pts = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 2.0, 0.0]];
        let params = chord_params(&pts);
        assert_eq!(polyline_at(&pts, &params, 0.0), pts[0]);
        assert_eq!(polyline_at(&pts, &params, 1.0), pts[2]);
        let q = polyline_at(&pts, &params, 0.5); // 1.5 of 3 units along
        assert!(v3::dist(q, [1.0, 0.5, 0.0]) < 1e-12);
    }

    #[test]
    fn empty_spans_fall_back_to_the_chord() {
        // all data in the first half: control points governing the second half
        // are undetermined by data and must sit on the chord, not at the origin
        let pts: Vec<V3> = (0..=20).map(|i| [100.0 + i as f64, 50.0, 50.0]).collect();
        let mut params: Vec<f64> = (0..=20).map(|i| 0.4 * i as f64 / 20.0).collect();
        params[20] = 1.0;
        let fit = approximate(&pts, &params, 3, 12).unwrap();
        for i in 0..12 {
            let c = fit.control_point(i);
            assert!(
                (c[1] - 50.0).abs() < 1e-3 && (c[2] - 50.0).abs() < 1e-3,
                "ctrl {i} = {c:?}"
            );
        }
    }

    #[test]
    fn banded_solve_matches_dense() {
        // random SPD band matrix, p = 3
        let k = 40;
        let p = 3;
        let mut s = 7u64;
        let mut r = || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s % 1000) as f64 / 1000.0
        };
        let mut dense = vec![vec![0.0; k]; k];
        for i in 0..k {
            for d in 1..=p.min(i) {
                let v = r() - 0.5;
                dense[i][i - d] = v;
                dense[i - d][i] = v;
            }
            dense[i][i] = 4.0 + r();
        }
        let band: Vec<[f64; 16]> = (0..k)
            .map(|i| {
                let mut b = [0.0; 16];
                for d in 0..=p.min(i) {
                    b[d] = dense[i][i - d];
                }
                b
            })
            .collect();
        let xs: Vec<[f64; 3]> = (0..k).map(|_| [r(), r(), r()]).collect();
        let y: Vec<[f64; 3]> = (0..k)
            .map(|i| std::array::from_fn(|c| (0..k).map(|j| dense[i][j] * xs[j][c]).sum()))
            .collect();
        let got = solve_banded_spd(band, y, p).unwrap();
        for i in 0..k {
            assert!(v3::dist(got[i], xs[i]) < 1e-10);
        }
    }
}
