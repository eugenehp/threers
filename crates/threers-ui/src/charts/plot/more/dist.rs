//! How values spread: violins, beeswarms and ridgelines, from each
//! category's samples.

use threers_math::{kde, silverman};

use super::*;
use crate::charts::plot::dot;

/// The finite values of series `k`'s samples in category `i`, sorted.
fn set_of(series: &[Series], k: usize, i: usize) -> Vec<f32> {
    let mut v: Vec<f32> = series[k]
        .samples
        .as_ref()
        .and_then(|s| s.get(i))
        .map(|s| s.iter().copied().filter(|x| x.is_finite()).collect())
        .unwrap_or_default();
    v.sort_by(f32::total_cmp);
    v
}

/// How many categories of samples: the most any series has, or names given.
fn sets_count(categories: &[&str], series: &[Series]) -> usize {
    series
        .iter()
        .map(|s| s.samples.as_ref().map_or(0, |v| v.len()))
        .max()
        .unwrap_or(0)
        .max(categories.len())
}

/// The lowest and highest of all samples, spread out if they are one.
fn extent(series: &[Series], n: usize) -> (f32, f32) {
    let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
    for k in 0..series.len() {
        for i in 0..n {
            let s = set_of(series, k, i);
            if let (Some(a), Some(b)) = (s.first(), s.last()) {
                (lo, hi) = (lo.min(*a), hi.max(*b));
            }
        }
    }
    if !lo.is_finite() {
        return (0.0, 1.0);
    }
    if hi - lo < 1e-6 {
        return (lo - 1.0, hi + 1.0);
    }
    (lo, hi)
}

/// A set's readout rows and what it says to assistive technology: its
/// median, middle half and count, named for its series if there are
/// several.
fn spread_told(
    bs: &BoxStats,
    count: usize,
    series: &[Series],
    k: usize,
    paint: Paint,
    unit: &str,
) -> (Vec<(Option<Paint>, String, String)>, String) {
    let m = series.len();
    let what = |w: Word| {
        if m > 1 {
            format!("{} · {}", word(w), series[k].name)
        } else {
            word(w)
        }
    };
    let half = format!("{} – {}", value_label(bs.q1, ""), value_label(bs.q3, unit));
    let rows = vec![
        (
            (m > 1).then_some(paint),
            value_label(bs.median, unit),
            what(Word::ChartMedian),
        ),
        (None, half.clone(), what(Word::ChartMiddleHalf)),
        (None, count.to_string(), "n".to_string()),
    ];
    let said = format!(
        "{}{} {}, {} {half}, n {count}",
        if m > 1 {
            format!("{}: ", series[k].name)
        } else {
            String::new()
        },
        word(Word::ChartMedian),
        value_label(bs.median, unit),
        word(Word::ChartMiddleHalf),
    );
    (rows, said)
}

/// A category's name with what its sets say, for assistive technology.
fn item(cat: &str, said: &[String]) -> String {
    if cat.is_empty() {
        said.join("; ")
    } else {
        format!("{cat}: {}", said.join("; "))
    }
}

// ── Violin ──────────────────────────────────────────────────────────────

/// Where a violin is drawn along its axis: this many points, from its
/// lowest value to its highest (trimmed there, as ggplot's are).
const VIOLIN_STEPS: usize = 48;

/// Each category's samples as mirrored densities, a slot per series.
pub(in crate::charts::plot) fn violin(
    ui: &mut Ui,
    parent: NodeId,
    label: &str,
    categories: &[&str],
    series: &[Series],
    st: &ChartStyle,
) -> Chart {
    let n = sets_count(categories, series);
    let categories = names(categories, n);
    let m = series.len();
    let paints: Vec<Paint> = (0..m).map(|i| Paint::of(series, i)).collect();
    let node = frame(ui, parent, st.width, false);
    ui.set_semantics(
        node,
        Semantics::new(Role::List).label(said_of(label, &categories, series)),
    );
    legend(ui, node, series, &paints, Key::Square);
    let (lo, hi) = extent(series, n);
    let h = st.height;
    let top = 8.0;
    let count = tick_count(st, h - top - BOTTOM);
    let y = ScaleLinear::new([lo, hi], [h - BOTTOM, top]).nice(count);
    // Each set's density, all on one scale: a fatter violin has more there.
    // Per set and column: the density's samples and values, if any.
    type Shape = Option<(Vec<f32>, Vec<f32>)>;
    let shapes: Vec<Vec<Shape>> = (0..m)
        .map(|k| {
            (0..n)
                .map(|i| {
                    let s = set_of(series, k, i);
                    let (a, b) = (*s.first()?, *s.last()?);
                    if b - a < 1e-9 {
                        return None;
                    }
                    let at: Vec<f32> = (0..VIOLIN_STEPS)
                        .map(|j| a + (b - a) * j as f32 / (VIOLIN_STEPS - 1) as f32)
                        .collect();
                    let d = kde(&s, silverman(&s), &at);
                    Some((at, d))
                })
                .collect()
        })
        .collect();
    let most = shapes
        .iter()
        .flatten()
        .flatten()
        .flat_map(|(_, d)| d.iter().copied())
        .fold(0.0f32, f32::max)
        .max(1e-12);
    let (_, area, marks) = plot_with_axis(ui, node, st.width, h, &y, count, 4.0);
    let band = ScaleBand::new(n, [0.0, 1.0])
        .padding_inner(0.2)
        .padding_outer(0.1);
    let widest = if m == 1 { 64.0 } else { 36.0 };
    let (mut columns, mut at, mut notes) = (vec![], vec![], vec![]);
    for (i, cat) in categories.iter().enumerate() {
        let b = ui.add_box(marks, style! { position: absolute; top: 0px; bottom: 0px; display: flex; justify-content: center; gap: 4px; });
        ui.update_style(b, |s| {
            s.left = Length::Percent(band.get(i) * 100.0);
            s.width = Length::Percent(band.bandwidth() * 100.0);
        });
        let (mut rows, mut said) = (vec![], vec![]);
        let mut shape_top = h;
        for (k, p) in paints.iter().enumerate() {
            let slot = ui.add_box(
                b,
                css(&format!(
                    "position: relative; flex-grow: 1; flex-basis: 0px; max-width: {widest}px"
                )),
            );
            let set = set_of(series, k, i);
            let Some(bs) = stats(&set) else { continue };
            // The shape, as wide as the slot at its densest: its right
            // side down, its left back up (one fill: it stretches).
            if let Some((xs, d)) = &shapes[k][i] {
                let mut path = String::new();
                for (j, (x, dd)) in xs.iter().zip(d).enumerate() {
                    path.push_str(&format!(
                        "{}{:.4} {:.2} ",
                        if j == 0 { "M" } else { "L" },
                        dd / most,
                        y.get(*x)
                    ));
                }
                for (x, dd) in xs.iter().zip(d).rev() {
                    path.push_str(&format!("L{:.4} {:.2} ", -dd / most, y.get(*x)));
                }
                path.push('Z');
                let shape = ui.add_path(
                    slot,
                    css(&format!(
                        "position: absolute; left: 0px; top: 0px; width: 100%; height: {h}px"
                    )),
                    vec![path],
                    [-1.0, 0.0, 2.0, h],
                    None,
                    true,
                );
                p.apply(ui, shape, "color");
                shape_top = shape_top.min(y.get(xs[xs.len() - 1]));
            } else {
                // (one value, or all the same: a line across)
                let l = ui.add_box(slot, css(&format!("position: absolute; left: 0px; right: 0px; height: 2px; border-radius: 1px; top: {}px", y.get(bs.median) - 1.0)));
                p.apply(ui, l, "background");
                shape_top = shape_top.min(y.get(bs.median));
            }
            // The middle half, and the median on it.
            let (y3, y1, ym) = (y.get(bs.q3), y.get(bs.q1), y.get(bs.median));
            let mid = ui.add_box(slot, css(&format!("position: absolute; left: 50%; width: 4px; margin-left: -2px; border-radius: 2px; top: {y3}px; height: {}px", (y1 - y3).max(2.0))));
            ui.token_style(mid, &[("background", st.surface)]);
            let med = dot(ui, slot, *p, st.surface);
            ui.update_style(med, |s| {
                s.display = crate::Display::Block;
                s.left = Length::PercentPlus(50.0, -6.0);
                s.top = Length::Px(ym - 6.0);
            });
            let (r, s) = spread_told(&bs, set.len(), series, k, *p, &st.unit);
            rows.extend(r);
            said.push(s);
        }
        bottom_label(
            ui,
            marks,
            h,
            band.get(i) + band.bandwidth() / 2.0,
            band.step(),
            cat,
        );
        let (l, r) = (band.get(i), band.get(i) + band.bandwidth());
        let pad = (band.step() - band.bandwidth()) / 2.0;
        columns.push(column(ui, area, l - pad, r + pad, i == 0, item(cat, &said)));
        at.push((l, r, (shape_top - 12.0).max(0.0)));
        notes.push(Note {
            head: cat.clone(),
            rows,
        });
    }
    let tip = readout(ui, area, top);
    finish(
        node, tip, categories, series, paints, st, columns, at, notes,
    )
}

// ── Beeswarm ────────────────────────────────────────────────────────────

/// How far aside each of `ys` (pixels down) goes so that circles of
/// radius `r` there do not overlap: the nearest to the middle that is
/// clear of those placed before, lowest value first (Bostock's dodge).
pub(in crate::charts::plot) fn dodge(ys: &[f32], r: f32) -> Vec<f32> {
    let mut order: Vec<usize> = (0..ys.len()).collect();
    order.sort_by(|&a, &b| ys[b].total_cmp(&ys[a]));
    let mut xs = vec![0.0f32; ys.len()];
    let mut placed: Vec<(f32, f32)> = vec![];
    let d2 = 4.0 * r * r;
    for (j, &i) in order.iter().enumerate() {
        let y = ys[i];
        // (placed lowest first: those close enough to touch are the last few)
        let near: Vec<(f32, f32)> = placed
            .iter()
            .rev()
            .take_while(|p| (p.1 - y).abs() < 2.0 * r)
            .copied()
            .collect();
        let mut cands = vec![0.0f32];
        for p in &near {
            let dy = p.1 - y;
            let dx = (d2 - dy * dy).max(0.0).sqrt();
            cands.push(p.0 + dx);
            cands.push(p.0 - dx);
        }
        // Nearest the middle first; ties to each side in turn.
        let side = if j % 2 == 0 { 1.0 } else { -1.0 };
        cands.sort_by(|a, b| {
            a.abs()
                .total_cmp(&b.abs())
                .then((b * side).total_cmp(&(a * side)))
        });
        let clear = |x: f32| {
            near.iter()
                .all(|p| (p.0 - x).powi(2) + (p.1 - y).powi(2) >= d2 - 1e-3)
        };
        let x = cands.into_iter().find(|&x| clear(x)).unwrap_or(0.0);
        xs[i] = x;
        placed.push((x, y));
    }
    xs
}

/// Each category's samples as dots, swarmed aside, a slot per series.
pub(in crate::charts::plot) fn beeswarm(
    ui: &mut Ui,
    parent: NodeId,
    label: &str,
    categories: &[&str],
    series: &[Series],
    st: &ChartStyle,
) -> Chart {
    let n = sets_count(categories, series);
    let categories = names(categories, n);
    let m = series.len();
    let paints: Vec<Paint> = (0..m).map(|i| Paint::of(series, i)).collect();
    let w = st.width.unwrap_or(320.0);
    let node = frame(ui, parent, Some(w), false);
    ui.set_semantics(
        node,
        Semantics::new(Role::List).label(said_of(label, &categories, series)),
    );
    legend(ui, node, series, &paints, Key::Dot);
    let (lo, hi) = extent(series, n);
    let h = st.height;
    let top = 8.0;
    let count = tick_count(st, h - top - BOTTOM);
    let y = ScaleLinear::new([lo, hi], [h - BOTTOM, top]).nice(count);
    let right = 4.0;
    let aw = w - axis_left(&y, count) - right;
    let (_, area, marks) = plot_with_axis(ui, node, Some(w), h, &y, count, right);
    let band = ScaleBand::new(n, [0.0, 1.0])
        .padding_inner(0.1)
        .padding_outer(0.05);
    let half = band.bandwidth() * aw / m.max(1) as f32 / 2.0;
    // One size for every dot: as big as lets the fullest swarm fit.
    let swarms = |r: f32| -> Vec<Vec<Vec<f32>>> {
        (0..m)
            .map(|k| {
                (0..n)
                    .map(|i| {
                        dodge(
                            &set_of(series, k, i)
                                .iter()
                                .map(|v| y.get(*v))
                                .collect::<Vec<_>>(),
                            r,
                        )
                    })
                    .collect()
            })
            .collect()
    };
    // (no smaller than 6 pixels across: past that, the fullest swarm's
    // widest rows are held to its slot and overlap)
    let mut r = 4.5f32;
    let mut xs = swarms(r);
    while r > 3.0 && xs.iter().flatten().flatten().any(|x| x.abs() + r > half) {
        r -= 0.5;
        xs = swarms(r);
    }
    let reach = (half - r).max(0.0);
    for x in xs.iter_mut().flatten().flatten() {
        *x = x.clamp(-reach, reach);
    }
    // (its ring outside it: all told 2r across)
    let size = 2.0 * r - 2.0;
    let (mut columns, mut at, mut notes) = (vec![], vec![], vec![]);
    for (i, cat) in categories.iter().enumerate() {
        let (mut rows, mut said) = (vec![], vec![]);
        let mut highest = h;
        for (k, p) in paints.iter().enumerate() {
            let set = set_of(series, k, i);
            let Some(bs) = stats(&set) else { continue };
            let cx = (band.get(i) + band.bandwidth() * (k as f32 + 0.5) / m as f32) * aw;
            for (v, dx) in set.iter().zip(&xs[k][i]) {
                let yy = y.get(*v);
                highest = highest.min(yy);
                let d = ui.add_box(marks, css(&format!("position: absolute; border-width: 1px; width: {size}px; height: {size}px; border-radius: {r}px; left: {}px; top: {}px", cx + dx - r, yy - r)));
                p.apply(ui, d, "background");
                ui.token_style(d, &[("border-color", st.surface)]);
            }
            // The median, a line across the swarm.
            let spread = xs[k][i].iter().fold(0.0f32, |a, x| a.max(x.abs())) + r + 3.0;
            let med = ui.add_box(marks, css(&format!("position: absolute; height: 2px; border-radius: 1px; left: {}px; width: {}px; top: {}px", cx - spread, 2.0 * spread, y.get(bs.median) - 1.0)));
            ui.token_style(med, &[("background", Token::Text)]);
            let (rs, s) = spread_told(&bs, set.len(), series, k, *p, &st.unit);
            rows.extend(rs);
            said.push(s);
        }
        bottom_label(
            ui,
            marks,
            h,
            band.get(i) + band.bandwidth() / 2.0,
            band.step(),
            cat,
        );
        let (l, rr) = (band.get(i), band.get(i) + band.bandwidth());
        let pad = (band.step() - band.bandwidth()) / 2.0;
        columns.push(column(
            ui,
            area,
            l - pad,
            rr + pad,
            i == 0,
            item(cat, &said),
        ));
        at.push((l, rr, (highest - 12.0).max(0.0)));
        notes.push(Note {
            head: cat.clone(),
            rows,
        });
    }
    let tip = readout(ui, area, top);
    finish(
        node, tip, categories, series, paints, st, columns, at, notes,
    )
}

// ── Ridgeline ───────────────────────────────────────────────────────────

/// How far each ridge may rise over the row above: its tallest peak is
/// this many rows high.
const RIDGE_RISE: f32 = 1.8;

/// The first series' samples a density each, a row per category.
pub(in crate::charts::plot) fn ridgeline(
    ui: &mut Ui,
    parent: NodeId,
    label: &str,
    categories: &[&str],
    series: &[Series],
    st: &ChartStyle,
) -> Chart {
    let series = &series[..series.len().min(1)];
    let n = sets_count(categories, series);
    let categories = names(categories, n);
    let paint = if series.is_empty() {
        Paint::Token(Token::Accent)
    } else {
        Paint::of(series, 0)
    };
    let w = st.width.unwrap_or(320.0);
    let node = frame(ui, parent, Some(w), false);
    ui.set_semantics(
        node,
        Semantics::new(Role::List).label(said_of(label, &categories, series)),
    );
    let sets: Vec<Vec<f32>> = (0..n)
        .map(|i| {
            if series.is_empty() {
                vec![]
            } else {
                set_of(series, 0, i)
            }
        })
        .collect();
    let bws: Vec<f32> = sets.iter().map(|s| silverman(s)).collect();
    // The axis past each set's ends by two bandwidths, where its tails
    // have all but gone.
    let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
    for (s, bw) in sets.iter().zip(&bws) {
        if let (Some(a), Some(b)) = (s.first(), s.last()) {
            (lo, hi) = (lo.min(a - 2.0 * bw), hi.max(b + 2.0 * bw));
        }
    }
    if !lo.is_finite() {
        (lo, hi) = (0.0, 1.0);
    }
    let left = name_margin(&categories);
    let right = 10.0;
    let aw = w - left - right;
    let count = if st.ticks == 0 {
        (aw / 70.0).round().max(2.0) as usize
    } else {
        st.ticks
    };
    let x = ScaleLinear::new([lo, hi], [0.0, 1.0]).nice(count);
    let [d0, d1] = x.domain();
    let h = st.height;
    let top = 4.0;
    let (plot, area) = rows_plot(
        ui,
        node,
        &ChartStyle {
            width: Some(w),
            ..st.clone()
        },
        left,
        right,
    );
    bottom_axis(ui, area, &x, count, h, top);
    let marks = marks_in(ui, area);
    // Rows a step apart, the first's peak room to rise.
    let step = (h - BOTTOM - 2.0 - top) / ((n.max(1) - 1) as f32 + RIDGE_RISE);
    let base = |i: usize| top + RIDGE_RISE * step + i as f32 * step;
    const STEPS: usize = 64;
    let curves: Vec<Option<(Vec<f32>, Vec<f32>)>> = sets
        .iter()
        .zip(&bws)
        .map(|(s, bw)| {
            let (a, b) = (*s.first()?, *s.last()?);
            let (a, b) = ((a - 2.0 * bw).max(d0), (b + 2.0 * bw).min(d1));
            let at: Vec<f32> = (0..STEPS)
                .map(|j| a + (b - a) * j as f32 / (STEPS - 1) as f32)
                .collect();
            let d = kde(s, *bw, &at);
            Some((at, d))
        })
        .collect();
    let most = curves
        .iter()
        .flatten()
        .flat_map(|(_, d)| d.iter().copied())
        .fold(0.0f32, f32::max)
        .max(1e-12);
    let rise = |d: f32| d / most * RIDGE_RISE * step;
    let over = super::super::super::over(aw, h);
    let (mut columns, mut at, mut notes) = (vec![], vec![], vec![]);
    for (i, cat) in categories.iter().enumerate() {
        let y0 = base(i);
        let line = ui.add_box(
            marks,
            css(&format!(
                "position: absolute; left: 0px; right: 0px; height: 1px; top: {}px",
                y0.round()
            )),
        );
        ui.token_style(line, &[("background", Token::Separator)]);
        row_name(ui, plot, y0 - 6.0, left, cat);
        let Some(bs) = stats(&sets[i]) else {
            columns.push(row(ui, area, y0 - step, step, i == 0, cat.clone()));
            at.push((0.0, 0.0, y0 - step));
            notes.push(Note {
                head: cat.clone(),
                rows: vec![],
            });
            continue;
        };
        let mut peak = y0;
        if let Some((xs, d)) = &curves[i] {
            // Each ridge over the one behind it, a line of the surface's
            // colour along its top keeping them apart.
            let pts: Vec<(f32, f32)> = xs
                .iter()
                .zip(d)
                .map(|(v, dd)| (x.get(*v) * aw, y0 - rise(*dd)))
                .collect();
            peak = pts.iter().map(|p| p.1).fold(y0, f32::min);
            let mut edge = String::new();
            for (j, (px, py)) in pts.iter().enumerate() {
                edge.push_str(&format!(
                    "{}{px:.2} {py:.2} ",
                    if j == 0 { "M" } else { "L" }
                ));
            }
            let fill = format!(
                "{edge}L{:.2} {y0:.2} L{:.2} {y0:.2} Z",
                pts[pts.len() - 1].0,
                pts[0].0
            );
            let f = ui.add_path(
                marks,
                over.clone(),
                vec![fill],
                [0.0, 0.0, aw, h],
                None,
                true,
            );
            paint.apply(ui, f, "color");
            let e = ui.add_path(
                marks,
                over.clone(),
                vec![edge],
                [0.0, 0.0, aw, h],
                Some(1.5),
                false,
            );
            ui.token_style(e, &[("color", st.surface)]);
            // The median, up from the row to the curve.
            let dm = kde(&sets[i], bws[i], &[bs.median])[0];
            let xm = x.get(bs.median) * aw;
            let m = format!("M{xm:.2} {y0:.2} L{xm:.2} {:.2}", y0 - rise(dm));
            let ml = ui.add_path(
                marks,
                over.clone(),
                vec![m],
                [0.0, 0.0, aw, h],
                Some(1.5),
                false,
            );
            ui.token_style(ml, &[("color", st.surface)]);
        }
        let (rows, said) = spread_told(&bs, sets[i].len(), series, 0, paint, &st.unit);
        columns.push(row(
            ui,
            area,
            y0 - step,
            step,
            i == 0,
            item(cat, std::slice::from_ref(&said)),
        ));
        let (l, r) = (x.get(sets[i][0]), x.get(sets[i][sets[i].len() - 1]));
        at.push((l, r, (peak - 4.0).max(0.0)));
        notes.push(Note {
            head: cat.clone(),
            rows,
        });
    }
    let tip = readout(ui, area, 0.0);
    finish(
        node,
        tip,
        categories,
        series,
        vec![paint],
        st,
        columns,
        at,
        notes,
    )
}

#[cfg(test)]
mod tests {
    use super::dodge;

    #[test]
    fn dodged_dots_never_overlap() {
        let ys: Vec<f32> = (0..60)
            .map(|i| 100.0 + ((i * 37) % 23) as f32 * 0.7)
            .collect();
        let r = 4.0;
        let xs = dodge(&ys, r);
        for a in 0..ys.len() {
            for b in a + 1..ys.len() {
                let d = ((xs[a] - xs[b]).powi(2) + (ys[a] - ys[b]).powi(2)).sqrt();
                assert!(d >= 2.0 * r - 1e-2, "{a} and {b} {d} apart");
            }
        }
        // Spread both ways, and no further than they must.
        assert!(xs.iter().any(|x| *x > 0.0) && xs.iter().any(|x| *x < 0.0));
        let apart = [0.0, 10.0, 20.0];
        assert_eq!(dodge(&apart, r), vec![0.0; 3]);
    }
}
