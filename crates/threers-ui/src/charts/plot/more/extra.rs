//! Ranks, mosaics and prices: bump charts, Marimekko charts and
//! candlesticks.

use super::*;
use crate::charts::plot::dot;

// ── Bump ────────────────────────────────────────────────────────────────

/// Each series' place in each category, 0 the highest; `None` where it
/// has no value. Ties go to the series first given.
pub(in crate::charts::plot) fn ranks(series: &[Series], n: usize) -> Vec<Vec<Option<usize>>> {
    let mut out = vec![vec![None; n]; series.len()];
    // `i` is a column, across every series at once.
    #[allow(clippy::needless_range_loop)]
    for i in 0..n {
        let mut here: Vec<(usize, f32)> = (0..series.len())
            .filter_map(|k| Some((k, value_of(series, k, i)?)))
            .collect();
        here.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        for (r, (k, _)) in here.into_iter().enumerate() {
            out[k][i] = Some(r);
        }
    }
    out
}

/// Each series' rank across the categories, curve to curve.
pub(in crate::charts::plot) fn bump(
    ui: &mut Ui,
    parent: NodeId,
    label: &str,
    categories: &[&str],
    series: &[Series],
    st: &ChartStyle,
) -> Chart {
    let n = count_of(categories, series);
    let categories = names(categories, n);
    let m = series.len();
    let paints: Vec<Paint> = (0..m).map(|i| Paint::of(series, i)).collect();
    let w = st.width.unwrap_or(320.0);
    let h = st.height;
    let node = frame(ui, parent, Some(w), false);
    ui.set_semantics(
        node,
        Semantics::new(Role::List).label(said_of(label, &categories, series)),
    );
    legend(ui, node, series, &paints, Key::Line);
    let ranked = ranks(series, n);
    let names_of: Vec<String> = series.iter().map(|s| s.name.clone()).collect();
    let (left, right) = (24.0, name_margin(&names_of) + 4.0);
    let aw = w - left - right;
    let top = 6.0;
    let rows = m.max(1) as f32;
    let row_y = |r: usize| top + (r as f32 + 0.5) * (h - BOTTOM - top) / rows;
    let col_x = |i: usize| (i as f32 + 0.5) / n.max(1) as f32;
    let plot = ui.add_box(node, style! { position: relative; });
    ui.update_style(plot, |s| {
        s.width = Length::Px(w);
        s.height = Length::Px(h);
    });
    // The ranks down the left, a faint line across at each.
    for r in 0..m {
        let t = ui.add_box(plot, css(&format!("position: absolute; left: 0px; font-size: 10px; text-align: right; width: {}px; top: {}px", left - 10.0, row_y(r) - 6.0)));
        ui.token_style(t, &[("color", Token::SecondaryText)]);
        ui.add_text(t, (r + 1).to_string());
        hide(ui, t);
    }
    let area = ui.add_box(
        plot,
        css(&format!(
            "position: absolute; top: 0px; bottom: 0px; left: {left}px; right: {right}px"
        )),
    );
    let marks = marks_in(ui, area);
    let over = super::super::super::over(aw, h);
    for (k, p) in paints.iter().enumerate() {
        // From each rank to the next as d3's `curveBumpX` goes: level out
        // of one, level into the other, the turn halfway.
        let mut d = String::new();
        let mut prev: Option<(f32, f32)> = None;
        for (i, &r) in ranked[k].iter().enumerate().take(n) {
            let Some(r) = r else {
                prev = None;
                continue;
            };
            let (x, y) = (col_x(i) * aw, row_y(r));
            match prev {
                Some((x0, y0)) => {
                    let mx = (x0 + x) / 2.0;
                    d.push_str(&format!("C{mx:.2} {y0:.2} {mx:.2} {y:.2} {x:.2} {y:.2} "));
                }
                None => d.push_str(&format!("M{x:.2} {y:.2} ")),
            }
            prev = Some((x, y));
        }
        if d.is_empty() {
            continue;
        }
        // A wide line of the surface's colour under each keeps the one it
        // crosses over apart from the one under.
        let halo = ui.add_path(
            marks,
            over.clone(),
            vec![d.clone()],
            [0.0, 0.0, aw, h],
            Some(6.0),
            false,
        );
        ui.token_style(halo, &[("color", st.surface)]);
        let line = ui.add_path(
            marks,
            over.clone(),
            vec![d],
            [0.0, 0.0, aw, h],
            Some(2.5),
            false,
        );
        p.apply(ui, line, "color");
        for (i, &r) in ranked[k].iter().enumerate().take(n) {
            let Some(r) = r else { continue };
            let dt = dot(ui, marks, *p, st.surface);
            ui.update_style(dt, |s| {
                s.display = crate::Display::Block;
                s.left = Length::Px(col_x(i) * aw - 6.0);
                s.top = Length::Px(row_y(r) - 6.0);
            });
        }
        // Its name by its last rank.
        if let Some((i, r)) = (0..n).rev().find_map(|i| ranked[k][i].map(|r| (i, r))) {
            let t = ui.add_box(plot, css(&format!("position: absolute; font-size: 10px; white-space: nowrap; overflow: hidden; left: {}px; width: {}px; top: {}px", left + col_x(i) * aw + 10.0, right + (1.0 - col_x(i)) * aw - 10.0, row_y(r) - 6.0)));
            ui.token_style(t, &[("color", Token::SecondaryText)]);
            ui.add_text(t, series[k].name.as_str());
            hide(ui, t);
        }
    }
    let (mut columns, mut at, mut notes) = (vec![], vec![], vec![]);
    for (i, cat) in categories.iter().enumerate() {
        bottom_label(ui, marks, h, col_x(i), 1.0 / n as f32, cat);
        let mut order: Vec<(usize, usize)> =
            (0..m).filter_map(|k| Some((ranked[k][i]?, k))).collect();
        order.sort();
        let rows: Vec<(Option<Paint>, String, String)> = order
            .iter()
            .map(|&(r, k)| {
                let v = value_of(series, k, i).unwrap_or(0.0);
                (
                    Some(paints[k]),
                    format!("{}.", r + 1),
                    format!("{} · {}", series[k].name, value_label(v, &st.unit)),
                )
            })
            .collect();
        let said: Vec<String> = order
            .iter()
            .map(|&(r, k)| {
                format!(
                    "{}. {} {}",
                    r + 1,
                    series[k].name,
                    value_label(value_of(series, k, i).unwrap_or(0.0), &st.unit)
                )
            })
            .collect();
        let name = if cat.is_empty() {
            said.join(", ")
        } else {
            format!("{cat}: {}", said.join(", "))
        };
        let (l, r) = (i as f32 / n as f32, (i + 1) as f32 / n as f32);
        columns.push(column(ui, area, l, r, i == 0, name));
        at.push((col_x(i), col_x(i), top));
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

// ── Marimekko ───────────────────────────────────────────────────────────

/// Ink that reads on `c`: near black on a light colour, white on a dark.
fn ink_on(c: Rgba) -> &'static str {
    if light(c) {
        "rgba(20, 20, 20, 0.88)"
    } else {
        "rgba(255, 255, 255, 0.95)"
    }
}

/// Each category a column as wide as its total, the series its shares.
pub(in crate::charts::plot) fn marimekko(
    ui: &mut Ui,
    parent: NodeId,
    label: &str,
    categories: &[&str],
    series: &[Series],
    st: &ChartStyle,
) -> Chart {
    let n = count_of(categories, series);
    let categories = names(categories, n);
    let m = series.len();
    // (one series is one colour; give it the palette's first so its
    // labels' ink can be chosen)
    let paints: Vec<Paint> = (0..m)
        .map(|k| match Paint::of(series, k) {
            Paint::Token(_) => Paint::Pair(hex(PALETTE[0].0), hex(PALETTE[0].1)),
            p => p,
        })
        .collect();
    let node = frame(ui, parent, st.width, false);
    ui.set_semantics(
        node,
        Semantics::new(Role::List).label(said_of(label, &categories, series)),
    );
    legend(ui, node, series, &paints, Key::Square);
    let part = |k: usize, i: usize| value_of(series, k, i).unwrap_or(0.0).max(0.0);
    let totals: Vec<f32> = (0..n).map(|i| (0..m).map(|k| part(k, i)).sum()).collect();
    let grand: f32 = totals.iter().sum();
    let h = st.height;
    let top = 8.0;
    let count = tick_count(st, h - top - BOTTOM).min(5);
    let y = ScaleLinear::new([0.0, 100.0], [h - BOTTOM, top]);
    let (_, area, marks) = plot_with_axis(ui, node, st.width, h, &y, count, 4.0);
    let tall = h - BOTTOM - top;
    let wide = st.width.unwrap_or(400.0) - 40.0;
    let pct = |f: f32| format!("{:.0}%", f * 100.0);
    let (mut columns, mut at, mut notes) = (vec![], vec![], vec![]);
    let mut from = 0.0;
    for (i, cat) in categories.iter().enumerate() {
        let share = if grand > 0.0 {
            totals[i] / grand
        } else {
            1.0 / n as f32
        };
        let (l, r) = (from, from + share);
        from = r;
        // Two pixels between columns, and between the tiles in each.
        let col = ui.add_box(
            marks,
            css(&format!(
                "position: absolute; top: {top}px; height: {tall}px"
            )),
        );
        ui.update_style(col, |s| {
            s.left = Length::Percent(l * 100.0);
            s.width = Length::PercentPlus(share * 100.0, -2.0);
        });
        let mut below = 0.0;
        let (mut rows, mut said) = (vec![], vec![]);
        for (k, p) in paints.iter().enumerate() {
            let v = part(k, i);
            let f = if totals[i] > 0.0 { v / totals[i] } else { 0.0 };
            if f > 0.0 {
                let t = ui.add_box(col, css(&format!("position: absolute; left: 0px; right: 0px; border-radius: 2px; display: flex; align-items: center; justify-content: center; font-size: 10px; overflow: hidden; bottom: {}px; height: {}px", below * tall, (f * tall - 2.0).max(1.0))));
                p.apply(ui, t, "background");
                if f * tall >= 16.0 && share * wide >= 30.0 {
                    if let Paint::Pair(lc, dc) = p {
                        ui.appearance_style(
                            t,
                            crate::states::Appearance::Light,
                            &format!("color: {}", ink_on(*lc)),
                        );
                        ui.appearance_style(
                            t,
                            crate::states::Appearance::Dark,
                            &format!("color: {}", ink_on(*dc)),
                        );
                    }
                    ui.add_text(t, pct(f));
                }
            }
            below += f;
            let what = if m > 1 {
                format!("{} · {}", series[k].name, pct(f))
            } else {
                pct(f)
            };
            rows.push(((m > 1).then_some(*p), value_label(v, &st.unit), what));
            said.push(format!(
                "{} {}, {}",
                series[k].name,
                value_label(v, &st.unit),
                pct(f)
            ));
        }
        bottom_label(ui, marks, h, (l + r) / 2.0, share.max(0.06), cat);
        let head = format!(
            "{cat} · {} {} ({})",
            word(Word::ChartTotal),
            value_label(totals[i], &st.unit),
            pct(share)
        );
        let name = format!(
            "{cat}, {} {}, {}: {}",
            word(Word::ChartTotal),
            value_label(totals[i], &st.unit),
            pct(share),
            said.join(", ")
        );
        columns.push(column(ui, area, l, r, i == 0, name));
        at.push((l, r, top));
        notes.push(Note { head, rows });
    }
    let tip = readout(ui, area, top);
    finish(
        node, tip, categories, series, paints, st, columns, at, notes,
    )
}

// ── Candlestick ─────────────────────────────────────────────────────────

/// The first series' prices, a candle each.
pub(in crate::charts::plot) fn candlestick(
    ui: &mut Ui,
    parent: NodeId,
    label: &str,
    categories: &[&str],
    series: &[Series],
    st: &ChartStyle,
) -> Chart {
    let series = &series[..series.len().min(1)];
    let prices: Vec<[f32; 4]> = series
        .first()
        .and_then(|s| s.ohlc.clone())
        .unwrap_or_default();
    let n = count_of(categories, series).max(prices.len());
    let categories = names(categories, n);
    let candle = |i: usize| {
        prices
            .get(i)
            .copied()
            .filter(|p| p.iter().all(|v| v.is_finite()))
    };
    let node = frame(ui, parent, st.width, false);
    ui.set_semantics(
        node,
        Semantics::new(Role::List).label(said_of(label, &categories, series)),
    );
    let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
    for p in (0..n).filter_map(candle) {
        (lo, hi) = (lo.min(p[2].min(p[1])), hi.max(p[1].max(p[2])));
    }
    if !lo.is_finite() {
        (lo, hi) = (0.0, 1.0);
    }
    if hi - lo < 1e-6 {
        (lo, hi) = (lo - 1.0, hi + 1.0);
    }
    let h = st.height;
    let top = 8.0;
    let count = tick_count(st, h - top - BOTTOM);
    let y = ScaleLinear::new([lo, hi], [h - BOTTOM, top]).nice(count);
    let (_, area, marks) = plot_with_axis(ui, node, st.width, h, &y, count, 4.0);
    // Rising and falling as a waterfall's gains and losses.
    let rise = Paint::Pair(hex(PALETTE[0].0), hex(PALETTE[0].1));
    let fall = Paint::Pair(hex(PALETTE[7].0), hex(PALETTE[7].1));
    let band = ScaleBand::new(n, [0.0, 1.0])
        .padding_inner(0.3)
        .padding_outer(0.15);
    // The categories along the bottom, as many as have room.
    let room = st.width.unwrap_or(320.0) / n.max(1) as f32;
    let widest = categories
        .iter()
        .map(|c| text_width(c, 10.0))
        .fold(0.0, f32::max);
    let every = ((widest + 8.0) / room.max(1.0)).ceil().max(1.0) as usize;
    let (mut columns, mut at, mut notes) = (vec![], vec![], vec![]);
    for (i, cat) in categories.iter().enumerate() {
        let (l, r) = (band.get(i), band.get(i) + band.bandwidth());
        let pad = (band.step() - band.bandwidth()) / 2.0;
        if i % every == 0 {
            bottom_label(ui, marks, h, (l + r) / 2.0, band.step() * every as f32, cat);
        }
        let Some([o, hh, lw, c]) = candle(i) else {
            columns.push(column(ui, area, l - pad, r + pad, i == 0, cat.clone()));
            at.push((l, r, top));
            notes.push(Note {
                head: cat.clone(),
                rows: vec![],
            });
            continue;
        };
        let b = ui.add_box(marks, style! { position: absolute; top: 0px; bottom: 0px; display: flex; justify-content: center; });
        ui.update_style(b, |s| {
            s.left = Length::Percent(l * 100.0);
            s.width = Length::Percent(band.bandwidth() * 100.0);
        });
        let slot = ui.add_box(
            b,
            style! { position: relative; flex-grow: 1; max-width: 14px; },
        );
        let p = if c >= o { rise } else { fall };
        let (yh, yl) = (y.get(hh.max(lw)), y.get(hh.min(lw)));
        let wick = ui.add_box(slot, css(&format!("position: absolute; left: 50%; width: 1px; margin-left: -0.5px; top: {yh}px; height: {}px", (yl - yh).max(1.0))));
        p.apply(ui, wick, "background");
        let (y0, y1) = (y.get(o), y.get(c));
        let body = ui.add_box(slot, css(&format!("position: absolute; left: 0px; right: 0px; border-radius: 1px; top: {}px; height: {}px", y0.min(y1), (y0 - y1).abs().max(1.0))));
        p.apply(ui, body, "background");
        let change = c - o;
        let signed = if change > 0.0 {
            format!("+{}", value_label(change, &st.unit))
        } else {
            value_label(change, &st.unit)
        };
        let rel = if o != 0.0 {
            format!(
                " ({}{:.1}%)",
                if change > 0.0 { "+" } else { "" },
                change / o * 100.0
            )
        } else {
            String::new()
        };
        let rows = vec![
            (Some(p), value_label(c, &st.unit), word(Word::ChartClose)),
            (None, format!("{signed}{rel}"), String::new()),
            (None, value_label(o, &st.unit), word(Word::ChartOpen)),
            (None, value_label(hh, &st.unit), word(Word::ChartHigh)),
            (None, value_label(lw, &st.unit), word(Word::ChartLow)),
        ];
        let name = format!(
            "{cat}: {} {}, {} {}, {} {}, {} {}, {signed}",
            word(Word::ChartOpen),
            value_label(o, &st.unit),
            word(Word::ChartHigh),
            value_label(hh, &st.unit),
            word(Word::ChartLow),
            value_label(lw, &st.unit),
            word(Word::ChartClose),
            value_label(c, &st.unit),
        );
        columns.push(column(ui, area, l - pad, r + pad, i == 0, name));
        at.push((l, r, (yh - 12.0).max(0.0)));
        notes.push(Note {
            head: cat.clone(),
            rows,
        });
    }
    let tip = readout(ui, area, top);
    finish(
        node,
        tip,
        categories,
        series,
        vec![rise, fall],
        st,
        columns,
        at,
        notes,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranks_highest_first_ties_in_order() {
        let s = [
            Series::new("a", [3.0, 1.0, f32::NAN]),
            Series::new("b", [5.0, 1.0, 2.0]),
            Series::new("c", [4.0, 9.0, 1.0]),
        ];
        let r = ranks(&s, 3);
        assert_eq!(r[0], vec![Some(2), Some(1), None]);
        assert_eq!(r[1], vec![Some(0), Some(2), Some(0)]);
        assert_eq!(r[2], vec![Some(1), Some(0), Some(1)]);
    }
}
