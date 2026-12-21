//! Heatmaps, histograms, waterfalls and box plots: each on the plot's own
//! scales and targets, with a readout written ahead for each target.

use std::cell::Cell;
use std::rc::Rc;

use threers_math::{ScaleBand, ScaleLinear};

use super::{
    count_of, css, frame, hex, hide, legend, names, readout, said_of, text_width, tick_texts,
    value_label, value_of, Chart, ChartStyle, Inner, Key, Note, Paint, Place, Series, ValueLabels,
    BOTTOM, PALETTE,
};
use crate::environment::Token;
use crate::i18n::{word, Word};
use crate::style::Rgba;
use crate::tree::{NodeId, Ui};
use crate::{style, Length, Role, Semantics};

mod dist;
mod extra;
pub(super) use dist::{beeswarm, ridgeline, violin};
pub(super) use extra::{bump, candlestick, marimekko};

/// How far in a value axis down the left puts its plot: room for `y`'s
/// widest tick.
fn axis_left(y: &ScaleLinear, count: usize) -> f32 {
    tick_texts(&y.ticks(count))
        .iter()
        .map(|t| text_width(t, 10.0))
        .fold(0.0, f32::max)
        + 10.0
}

/// A plot under `node`, `h` tall, with a value axis down its left from
/// `y`'s ticks: gridlines across, values beside them. The plot, its area
/// inside the axis, and the hidden layer for marks in the area.
fn plot_with_axis(
    ui: &mut Ui,
    node: NodeId,
    width: Option<f32>,
    h: f32,
    y: &ScaleLinear,
    count: usize,
    right: f32,
) -> (NodeId, NodeId, NodeId) {
    let ticks = y.ticks(count);
    let texts = tick_texts(&ticks);
    let left = axis_left(y, count);
    let plot = ui.add_box(node, style! { position: relative; });
    ui.update_style(plot, |s| {
        s.height = Length::Px(h);
        s.width = width.map_or(Length::Percent(100.0), Length::Px);
    });
    for (t, text) in ticks.iter().zip(&texts) {
        let at = y.get(*t).round();
        let line = ui.add_box(
            plot,
            css(&format!(
                "position: absolute; height: 1px; left: {left}px; right: {right}px; top: {at}px"
            )),
        );
        ui.token_style(line, &[("background", Token::Separator)]);
        hide(ui, line);
        let tick = ui.add_box(plot, css(&format!("position: absolute; left: 0px; font-size: 10px; text-align: right; top: {}px; width: {}px", at - 6.0, left - 6.0)));
        ui.token_style(tick, &[("color", Token::SecondaryText)]);
        ui.add_text(tick, text.as_str());
        hide(ui, tick);
    }
    let area = ui.add_box(
        plot,
        css(&format!(
            "position: absolute; top: 0px; bottom: 0px; left: {left}px; right: {right}px"
        )),
    );
    let marks = ui.add_box(
        area,
        style! { position: absolute; top: 0px; bottom: 0px; left: 0px; right: 0px; },
    );
    hide(ui, marks);
    (plot, area, marks)
}

/// The value scale's tick count for a plot `h` tall: one per 32 pixels.
fn tick_count(st: &ChartStyle, h: f32) -> usize {
    if st.ticks == 0 {
        (h / 32.0).round().max(2.0) as usize
    } else {
        st.ticks
    }
}

/// A label along the bottom, centred on `centre` across the area, `span`
/// of it wide.
fn bottom_label(ui: &mut Ui, marks: NodeId, h: f32, centre: f32, span: f32, text: &str) {
    let b = ui.add_box(marks, css(&format!("position: absolute; font-size: 10px; text-align: center; white-space: nowrap; top: {}px", h - BOTTOM + 5.0)));
    ui.update_style(b, |s| {
        s.left = Length::Percent((centre - span / 2.0) * 100.0);
        s.width = Length::Percent(span * 100.0);
    });
    ui.token_style(b, &[("color", Token::SecondaryText)]);
    ui.add_text(b, text);
}

/// A target over `[left, right]` across, the area's height: an item to
/// assistive technology named `name`, the first a Tab stop.
fn column(ui: &mut Ui, area: NodeId, left: f32, right: f32, first: bool, name: String) -> NodeId {
    let c = ui.add_box(
        area,
        style! { position: absolute; top: 0px; bottom: 0px; border-radius: 4px; },
    );
    ui.update_style(c, |s| {
        s.left = Length::Percent(left * 100.0);
        s.width = Length::Percent((right - left) * 100.0);
    });
    ui.set_hover_style(c, "background: rgba(128, 128, 128, 0.10)");
    ui.focus_visible_style(c, "background: rgba(128, 128, 128, 0.14)");
    ui.set_semantics(
        c,
        Semantics::new(Role::ListItem)
            .label(name)
            .tab_index(if first { 0 } else { -1 }),
    );
    c
}

/// A finished chart, its targets each with a readout.
#[allow(clippy::too_many_arguments)]
fn finish(
    node: NodeId,
    tip: NodeId,
    categories: Vec<String>,
    series: &[Series],
    paints: Vec<Paint>,
    st: &ChartStyle,
    columns: Vec<NodeId>,
    at: Vec<(f32, f32, f32)>,
    notes: Vec<Note>,
) -> Chart {
    Chart {
        node,
        inner: Rc::new(Inner {
            categories,
            series: series.to_vec(),
            paints,
            unit: st.unit.clone(),
            kind: st.kind,
            columns,
            place: Place::At { at, notes },
            tip,
            shown: Cell::new(None),
            parts: vec![],
        }),
    }
}

// ── Heatmap ─────────────────────────────────────────────────────────────

/// One hue, light to dark: blue's steps 100 to 700.
const BLUES: [u32; 7] = [
    0xcde2fb, 0x9ec5f4, 0x6da7ec, 0x3987e5, 0x256abf, 0x184f95, 0x0d366b,
];
/// Red's, for values under zero.
const REDS: [u32; 7] = [
    0xfbd5d4, 0xf4a7a5, 0xec7b79, 0xe34948, 0xc4302f, 0x9f2121, 0x7a1414,
];

/// The colour `t` (0 to 1) of the way along `steps`.
fn along(steps: &[u32], t: f32) -> Rgba {
    let t = t.clamp(0.0, 1.0) * (steps.len() - 1) as f32;
    let i = (t.floor() as usize).min(steps.len() - 2);
    let (a, b) = (hex(steps[i]), hex(steps[i + 1]));
    let f = t - i as f32;
    std::array::from_fn(|k| a[k] + (b[k] - a[k]) * f)
}

/// Whether text on `c` should be dark: past the middle of luminance.
fn light(c: Rgba) -> bool {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2] > 0.55
}

/// The categories across, the series down, a cell each.
pub(super) fn heatmap(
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
    let node = frame(ui, parent, st.width, false);
    ui.set_semantics(
        node,
        Semantics::new(Role::List).label(said_of(label, &categories, series)),
    );
    let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
    for k in 0..m {
        for i in 0..n {
            if let Some(v) = value_of(series, k, i) {
                (lo, hi) = (lo.min(v), hi.max(v));
            }
        }
    }
    if !lo.is_finite() {
        (lo, hi) = (0.0, 1.0);
    }
    // Across zero: two hues from a grey middle; else one, light to dark.
    let diverging = lo < 0.0 && hi > 0.0;
    let mag = lo.abs().max(hi.abs()).max(1e-6);
    let colour = |v: f32| -> Rgba {
        if diverging {
            let t = v / mag;
            let mid = hex(0xe9e8e4);
            let (steps, t) = if t >= 0.0 { (&BLUES, t) } else { (&REDS, -t) };
            if t < 1.0 / 7.0 {
                let to = hex(steps[0]);
                let f = t * 7.0;
                std::array::from_fn(|k| mid[k] + (to[k] - mid[k]) * f)
            } else {
                along(steps, (t - 1.0 / 7.0) * 7.0 / 6.0)
            }
        } else {
            along(&BLUES, (v - lo) / (hi - lo).max(1e-6))
        }
    };

    let left = (series
        .iter()
        .map(|s| text_width(&s.name, 11.0))
        .fold(0.0, f32::max)
        + 10.0)
        .min(140.0);
    let (h, top) = (st.height, 2.0);
    let plot = ui.add_box(node, style! { position: relative; });
    ui.update_style(plot, |s| {
        s.height = Length::Px(h);
        s.width = st.width.map_or(Length::Percent(100.0), Length::Px);
    });
    let area = ui.add_box(
        plot,
        css(&format!(
            "position: absolute; top: 0px; bottom: 0px; right: 4px; left: {left}px"
        )),
    );
    let rows = ScaleBand::new(m, [top, h - BOTTOM]);
    let cell_w = st.width.map(|w| (w - left - 4.0) / n.max(1) as f32);
    let rh = rows.bandwidth();
    let (mut columns, mut at, mut notes) = (vec![], vec![], vec![]);
    for (k, s) in series.iter().enumerate() {
        let y = rows.get(k);
        let name = ui.add_box(plot, css(&format!("position: absolute; left: 0px; font-size: 11px; text-align: right; white-space: nowrap; overflow: hidden; top: {}px; width: {}px", y + rh / 2.0 - 7.0, left - 8.0)));
        ui.token_style(name, &[("color", Token::SecondaryText)]);
        ui.add_text(name, s.name.as_str());
        hide(ui, name);
        for (i, cat) in categories.iter().enumerate() {
            let v = value_of(series, k, i);
            let (l, r) = (i as f32 / n as f32, (i + 1) as f32 / n as f32);
            // A cell, 2 pixels of the ground between it and the next.
            let c = ui.add_box(area, css(&format!("position: absolute; border-radius: 2px; display: flex; align-items: center; justify-content: center; font-size: 10px; top: {y}px; height: {}px", rh - 2.0)));
            ui.update_style(c, |st| {
                st.left = Length::Percent(l * 100.0);
                st.width = Length::PercentPlus((r - l) * 100.0, -2.0);
            });
            let said = v.map_or("–".to_string(), |v| value_label(v, &st.unit));
            match v {
                Some(v) => {
                    let fill = colour(v);
                    let ink = if light(fill) { "#0b0b0b" } else { "#ffffff" };
                    ui.update_style(c, |s| s.background = Some(fill));
                    let fits = match st.value_labels {
                        ValueLabels::None => false,
                        ValueLabels::All => true,
                        ValueLabels::Auto => {
                            cell_w.map_or(n <= 10, |w| text_width(&said, 10.0) + 6.0 <= w)
                                && rh >= 14.0
                        }
                    };
                    if fits {
                        let t = ui.add_box(c, css(&format!("color: {ink}")));
                        ui.add_text(t, said.as_str());
                        hide(ui, t);
                    }
                }
                None => ui.token_style(c, &[("background", Token::Separator)]),
            }
            ui.set_hover_style(c, "opacity: 0.82");
            ui.focus_visible_style(c, "opacity: 0.7");
            let head = match (cat.is_empty(), m) {
                (true, _) => s.name.clone(),
                (false, 1) => cat.clone(),
                (false, _) => format!("{cat} · {}", s.name),
            };
            ui.set_semantics(
                c,
                Semantics::new(Role::ListItem)
                    .label(format!("{head}, {said}"))
                    .tab_index(if columns.is_empty() { 0 } else { -1 }),
            );
            columns.push(c);
            at.push((l, r, y));
            notes.push(Note {
                head,
                rows: vec![(None, said, String::new())],
            });
        }
    }
    let marks = ui.add_box(area, style! { position: absolute; top: 0px; bottom: 0px; left: 0px; right: 0px; pointer-events: none; });
    hide(ui, marks);
    let room = cell_w.unwrap_or(320.0 / n.max(1) as f32);
    let widest = categories
        .iter()
        .map(|c| text_width(c, 10.0))
        .fold(0.0, f32::max);
    let every = ((widest + 6.0) / room.max(1.0)).ceil().max(1.0) as usize;
    for (i, c) in categories.iter().enumerate().step_by(every) {
        let span = every as f32 / n as f32;
        bottom_label(ui, marks, h, (i as f32 + 0.5) / n as f32, span, c);
    }
    // The key: the colours, lowest to highest.
    let key = ui.add_box(
        node,
        css(&format!(
            "display: flex; align-items: center; gap: 6px; font-size: 10px; padding-left: {left}px"
        )),
    );
    hide(ui, key);
    let (from, to) = if diverging { (-mag, mag) } else { (lo, hi) };
    let t = ui.add_box(key, style! {});
    ui.token_style(t, &[("color", Token::SecondaryText)]);
    ui.add_text(t, value_label(from, ""));
    let strip = ui.add_box(key, style! { display: flex; });
    for j in 0..12 {
        let v = from + (to - from) * (j as f32 + 0.5) / 12.0;
        let sw = ui.add_box(strip, style! { width: 12px; height: 8px; });
        ui.update_style(sw, |s| s.background = Some(colour(v)));
    }
    let t = ui.add_box(key, style! {});
    ui.token_style(t, &[("color", Token::SecondaryText)]);
    ui.add_text(t, value_label(to, ""));

    let tip = readout(ui, area, top);
    let paints = (0..m).map(|i| Paint::of(series, i)).collect();
    finish(
        node, tip, categories, series, paints, st, columns, at, notes,
    )
}

// ── Histogram ───────────────────────────────────────────────────────────

/// The first series' values counted into bins.
pub(super) fn histogram(
    ui: &mut Ui,
    parent: NodeId,
    label: &str,
    series: &[Series],
    st: &ChartStyle,
) -> Chart {
    let mut values: Vec<f32> = series
        .first()
        .map(|s| s.values.iter().copied().filter(|v| v.is_finite()).collect())
        .unwrap_or_default();
    values.sort_by(f32::total_cmp);
    let node = frame(ui, parent, st.width, false);
    // Bins between round numbers: Sturges' count, the extent rounded out
    // to its ticks (d3's `bin`).
    let (a, b) = match (values.first(), values.last()) {
        (Some(&a), Some(&b)) if b > a => (a, b),
        (Some(&a), _) => (a - 0.5, a + 0.5),
        _ => (0.0, 1.0),
    };
    let count = ((values.len().max(1) as f32).log2().ceil() as usize + 1).max(1);
    // The step from the values' own extent, the edges every step from
    // below the lowest to past the highest, as d3's `bin` takes them.
    let step = threers_math::tick_step(a, b, count);
    let (first, last) = ((a / step).floor() as i64, (b / step).ceil() as i64);
    let last = if last == first { last + 1 } else { last };
    // (exact under 1: `i / 10`, not `i * 0.1`)
    let edge = |i: i64| {
        if step < 1.0 {
            (i as f64 / (1.0 / step as f64).round()) as f32
        } else {
            (i as f64 * step as f64) as f32
        }
    };
    let edges: Vec<f32> = (first..=last).map(edge).collect();
    let xs = ScaleLinear::new([edges[0], edges[edges.len() - 1]], [0.0, 1.0]);
    let bins: Vec<(f32, f32, usize)> = edges
        .windows(2)
        .enumerate()
        .map(|(j, w)| {
            let last = j + 2 == edges.len();
            let n = values
                .iter()
                .filter(|&&v| v >= w[0] && (v < w[1] || (last && v <= w[1])))
                .count();
            (w[0], w[1], n)
        })
        .collect();
    let range =
        |b: &(f32, f32, usize)| format!("{} – {}", value_label(b.0, ""), value_label(b.1, ""));
    let said: Vec<(String, f32)> = bins.iter().map(|b| (range(b), b.2 as f32)).collect();
    ui.set_semantics(
        node,
        Semantics::new(Role::List).label(super::summary(label, &said)),
    );

    let h = st.height;
    let most = bins.iter().map(|b| b.2).max().unwrap_or(1).max(1) as f32;
    let top = if st.value_labels == ValueLabels::None {
        8.0
    } else {
        super::BAR_TOP
    };
    let ycount = tick_count(st, h - top - BOTTOM);
    let y = ScaleLinear::new([0.0, most], [h - BOTTOM, top]).nice(ycount);
    let (_, area, marks) = plot_with_axis(ui, node, st.width, h, &y, ycount, 6.0);
    let paint = if series.is_empty() {
        Paint::Token(Token::Accent)
    } else {
        Paint::of(series, 0)
    };
    let x0 = y.get(0.0).round();
    let (mut columns, mut at, mut notes) = (vec![], vec![], vec![]);
    for (j, bin) in bins.iter().enumerate() {
        let (l, r) = (xs.get(bin.0), xs.get(bin.1));
        let tall = (x0 - y.get(bin.2 as f32)).max(if bin.2 > 0 { 1.0 } else { 0.0 });
        // Touching, a pixel apart: one measure, cut up.
        let bar = ui.add_box(marks, css(&format!("position: absolute; border-radius: 2px 2px 0px 0px; bottom: {}px; height: {tall}px", h - x0)));
        ui.update_style(bar, |s| {
            s.left = Length::Percent(l * 100.0);
            s.width = Length::PercentPlus((r - l) * 100.0, -1.0);
        });
        paint.apply(ui, bar, "background");
        if bin.2 > 0 && st.value_labels != ValueLabels::None && bins.len() <= 16 {
            let t = ui.add_box(
                marks,
                css(&format!(
                    "position: absolute; font-size: 10px; text-align: center; bottom: {}px",
                    h - x0 + tall + 2.0
                )),
            );
            ui.update_style(t, |s| {
                s.left = Length::Percent(l * 100.0);
                s.width = Length::Percent((r - l) * 100.0);
            });
            ui.token_style(t, &[("color", Token::SecondaryText)]);
            ui.add_text(t, bin.2.to_string());
        }
        columns.push(column(
            ui,
            area,
            l,
            r,
            j == 0,
            format!("{}, {}", range(bin), bin.2),
        ));
        at.push((l, r, y.get(bin.2 as f32) - 12.0));
        notes.push(Note {
            head: range(bin),
            rows: vec![(None, bin.2.to_string(), String::new())],
        });
    }
    // The edges along the bottom, as many as have room.
    let room = st.width.unwrap_or(320.0) / bins.len().max(1) as f32;
    let widest = edges
        .iter()
        .map(|e| text_width(&value_label(*e, ""), 10.0))
        .fold(0.0, f32::max);
    let every = ((widest + 8.0) / room.max(1.0)).ceil().max(1.0) as usize;
    for e in edges.iter().step_by(every) {
        bottom_label(ui, marks, h, xs.get(*e), 0.3, &value_label(*e, ""));
    }
    let base = ui.add_box(
        marks,
        css(&format!(
            "position: absolute; left: 0px; right: 0px; height: 1px; top: {x0}px"
        )),
    );
    ui.token_style(base, &[("background", Token::Track)]);
    let tip = readout(ui, area, top);
    let categories = bins.iter().map(range).collect();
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

// ── Waterfall ───────────────────────────────────────────────────────────

/// The first series' values as changes from a running total, the total
/// last.
pub(super) fn waterfall(
    ui: &mut Ui,
    parent: NodeId,
    label: &str,
    categories: &[&str],
    series: &[Series],
    st: &ChartStyle,
) -> Chart {
    let n = count_of(categories, series);
    let mut names = names(categories, n);
    let first = series
        .first()
        .cloned()
        .unwrap_or_else(|| Series::new(label, Vec::<f32>::new()));
    // Each step from and to; the total from zero.
    let mut steps: Vec<(f32, f32, bool)> = vec![];
    let mut run = 0.0;
    for i in 0..n {
        let v = value_of(std::slice::from_ref(&first), 0, i).unwrap_or(0.0);
        steps.push((run, run + v, false));
        run += v;
    }
    if n > 1 {
        steps.push((0.0, run, true));
        names.push(word(Word::ChartTotal));
    }
    let node = frame(ui, parent, st.width, false);
    let said: Vec<(String, f32)> = names
        .iter()
        .zip(&steps)
        .map(|(c, s)| (c.clone(), s.1 - s.0))
        .collect();
    ui.set_semantics(
        node,
        Semantics::new(Role::List).label(super::summary(label, &said)),
    );
    let (mut lo, mut hi) = (0.0f32, 0.0f32);
    for s in &steps {
        (lo, hi) = (lo.min(s.0.min(s.1)), hi.max(s.0.max(s.1)));
    }
    if hi - lo < 1e-6 {
        hi = lo + 1.0;
    }
    let h = st.height;
    let labels = st.value_labels != ValueLabels::None;
    let top = if labels { super::BAR_TOP } else { 8.0 };
    let count = tick_count(st, h - top - BOTTOM);
    let y = ScaleLinear::new([lo, hi], [h - BOTTOM, top]).nice(count);
    let (_, area, marks) = plot_with_axis(ui, node, st.width, h, &y, count, 4.0);
    let gain = Paint::Pair(hex(PALETTE[0].0), hex(PALETTE[0].1));
    let loss = Paint::Pair(hex(PALETTE[7].0), hex(PALETTE[7].1));
    let total = Paint::Pair(hex(0x7d7c77), hex(0x8f8e88));
    let band = ScaleBand::new(steps.len(), [0.0, 1.0])
        .padding_inner(0.25)
        .padding_outer(0.12);
    let (mut columns, mut at, mut notes) = (vec![], vec![], vec![]);
    for (i, &(from, to, is_total)) in steps.iter().enumerate() {
        let b = ui.add_box(marks, style! { position: absolute; top: 0px; bottom: 0px; display: flex; justify-content: center; });
        ui.update_style(b, |s| {
            s.left = Length::Percent(band.get(i) * 100.0);
            s.width = Length::Percent(band.bandwidth() * 100.0);
        });
        let slot = ui.add_box(
            b,
            style! { position: relative; flex-grow: 1; max-width: 32px; },
        );
        let (y0, y1) = (y.get(from).round(), y.get(to).round());
        let bar = ui.add_box(
            slot,
            style! { position: absolute; left: 0px; right: 0px; border-radius: 2px; },
        );
        ui.update_style(bar, |s| {
            s.top = Length::Px(y0.min(y1));
            s.height = Length::Px((y0 - y1).abs().max(1.0));
        });
        let up = to >= from;
        let paint = if is_total {
            total
        } else if up {
            gain
        } else {
            loss
        };
        paint.apply(ui, bar, "background");
        let change = to - from;
        let signed = if is_total {
            value_label(to, &st.unit)
        } else if change > 0.0 {
            format!("+{}", value_label(change, &st.unit))
        } else {
            value_label(change, &st.unit)
        };
        // The change by its end: over a gain, under a loss.
        if labels {
            let l = ui.add_box(slot, style! { position: absolute; left: -24px; right: -24px; font-size: 10px; text-align: center; });
            ui.update_style(l, |s| {
                if up || is_total {
                    s.top = Length::Px(y0.min(y1) - 14.0);
                } else {
                    s.top = Length::Px(y0.max(y1) + 2.0);
                }
            });
            ui.token_style(l, &[("color", Token::SecondaryText)]);
            ui.add_text(l, signed.as_str());
        }
        // A line from its end to where the next starts.
        if i + 1 < steps.len() && !steps[i + 1].2 {
            let c = ui.add_box(
                marks,
                css(&format!("position: absolute; height: 1px; top: {y1}px")),
            );
            ui.update_style(c, |s| {
                s.left = Length::Percent((band.get(i) + band.bandwidth() / 2.0) * 100.0);
                s.width = Length::Percent(band.step() * 100.0);
            });
            ui.token_style(c, &[("background", Token::Track)]);
        }
        let name = &names[i];
        bottom_label(
            ui,
            marks,
            h,
            band.get(i) + band.bandwidth() / 2.0,
            band.step(),
            name,
        );
        let (l, r) = (band.get(i), band.get(i) + band.bandwidth());
        let pad = (band.step() - band.bandwidth()) / 2.0;
        let item = if is_total {
            format!("{name}, {signed}")
        } else {
            format!(
                "{name}, {signed}, {} {}",
                word(Word::ChartTotal),
                value_label(to, &st.unit)
            )
        };
        columns.push(column(ui, area, l - pad, r + pad, i == 0, item));
        at.push((l, r, y0.min(y1)));
        let mut rows = vec![(None, signed.clone(), String::new())];
        if !is_total {
            rows.push((None, value_label(to, &st.unit), word(Word::ChartTotal)));
        }
        notes.push(Note {
            head: name.clone(),
            rows,
        });
    }
    let base = ui.add_box(
        marks,
        css(&format!(
            "position: absolute; left: 0px; right: 0px; height: 1px; top: {}px",
            y.get(0.0).round()
        )),
    );
    ui.token_style(base, &[("background", Token::Track)]);
    let tip = readout(ui, area, top);
    finish(
        node,
        tip,
        names,
        series,
        vec![gain, loss, total],
        st,
        columns,
        at,
        notes,
    )
}

// ── Box plot ────────────────────────────────────────────────────────────

/// A box plot's numbers for one set of values.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct BoxStats {
    pub q1: f32,
    pub median: f32,
    pub q3: f32,
    /// The whiskers' ends: the furthest values within 1.5 boxes.
    pub low: f32,
    pub high: f32,
}

/// The `p` quantile of sorted `v`, between neighbours as d3's `quantile`
/// does (R's type 7).
fn quantile(v: &[f32], p: f32) -> f32 {
    let at = (v.len() - 1) as f32 * p;
    let (i, f) = (at.floor() as usize, at.fract());
    if i + 1 < v.len() {
        v[i] + (v[i + 1] - v[i]) * f
    } else {
        v[i]
    }
}

pub(super) fn stats(values: &[f32]) -> Option<BoxStats> {
    let mut v: Vec<f32> = values.iter().copied().filter(|v| v.is_finite()).collect();
    if v.is_empty() {
        return None;
    }
    v.sort_by(f32::total_cmp);
    let (q1, median, q3) = (quantile(&v, 0.25), quantile(&v, 0.5), quantile(&v, 0.75));
    let reach = 1.5 * (q3 - q1);
    let low = v.iter().copied().find(|&x| x >= q1 - reach).unwrap_or(q1);
    let high = v
        .iter()
        .rev()
        .copied()
        .find(|&x| x <= q3 + reach)
        .unwrap_or(q3);
    Some(BoxStats {
        q1,
        median,
        q3,
        low,
        high,
    })
}

/// Each category's samples, a box per series.
pub(super) fn box_plot(
    ui: &mut Ui,
    parent: NodeId,
    label: &str,
    categories: &[&str],
    series: &[Series],
    st: &ChartStyle,
) -> Chart {
    let sets = |k: usize| series[k].samples.clone().unwrap_or_default();
    let n = series
        .iter()
        .map(|s| s.samples.as_ref().map_or(0, |v| v.len()))
        .max()
        .unwrap_or(0)
        .max(categories.len());
    let categories = names(categories, n);
    let m = series.len();
    let paints: Vec<Paint> = (0..m).map(|i| Paint::of(series, i)).collect();
    let node = frame(ui, parent, st.width, false);
    ui.set_semantics(
        node,
        Semantics::new(Role::List).label(said_of(label, &categories, series)),
    );
    legend(ui, node, series, &paints, Key::Square);
    let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
    for k in 0..m {
        for set in sets(k) {
            for v in set.into_iter().filter(|v| v.is_finite()) {
                (lo, hi) = (lo.min(v), hi.max(v));
            }
        }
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
    let band = ScaleBand::new(n, [0.0, 1.0])
        .padding_inner(0.3)
        .padding_outer(0.15);
    let widest = if m == 1 { 28.0 } else { 18.0 };
    let (mut columns, mut at, mut notes) = (vec![], vec![], vec![]);
    for (i, cat) in categories.iter().enumerate() {
        let b = ui.add_box(marks, style! { position: absolute; top: 0px; bottom: 0px; display: flex; justify-content: center; gap: 4px; });
        ui.update_style(b, |s| {
            s.left = Length::Percent(band.get(i) * 100.0);
            s.width = Length::Percent(band.bandwidth() * 100.0);
        });
        let mut rows = vec![];
        let mut said = vec![];
        let mut box_top = h;
        for k in 0..m {
            let slot = ui.add_box(
                b,
                css(&format!(
                    "position: relative; flex-grow: 1; flex-basis: 0px; max-width: {widest}px"
                )),
            );
            let set = sets(k).get(i).cloned().unwrap_or_default();
            let Some(bs) = stats(&set) else { continue };
            let p = paints[k];
            let (yh, yl, y3, y1, ym) = (
                y.get(bs.high),
                y.get(bs.low),
                y.get(bs.q3),
                y.get(bs.q1),
                y.get(bs.median),
            );
            box_top = box_top.min(yh);
            // The whisker, its caps, the box and the median across it.
            let whisker = ui.add_box(slot, css(&format!("position: absolute; left: 50%; width: 1px; margin-left: -0.5px; top: {yh}px; height: {}px", (yl - yh).max(1.0))));
            p.apply(ui, whisker, "background");
            for cap in [yh, yl] {
                let c = ui.add_box(
                    slot,
                    css(&format!(
                        "position: absolute; left: 25%; right: 25%; height: 1px; top: {cap}px"
                    )),
                );
                p.apply(ui, c, "background");
            }
            let bx = ui.add_box(slot, css(&format!("position: absolute; left: 0px; right: 0px; border-radius: 3px; top: {y3}px; height: {}px", (y1 - y3).max(2.0))));
            p.apply(ui, bx, "background");
            let med = ui.add_box(
                slot,
                css(&format!(
                    "position: absolute; left: 0px; right: 0px; height: 2px; top: {}px",
                    ym - 1.0
                )),
            );
            ui.token_style(med, &[("background", st.surface)]);
            // What lies beyond the whiskers, a ring each.
            let outside: Vec<f32> = set
                .iter()
                .copied()
                .filter(|v| v.is_finite() && (*v < bs.low || *v > bs.high))
                .collect();
            for o in &outside {
                let d = ui.add_box(slot, css(&format!("position: absolute; left: 50%; width: 4px; height: 4px; margin-left: -3px; border-width: 1px; border-radius: 3px; top: {}px", y.get(*o) - 3.0)));
                p.apply(ui, d, "border-color");
                box_top = box_top.min(y.get(*o));
            }
            let key = (m > 1).then_some(p);
            let what = |w: Word| {
                if m > 1 {
                    format!("{} · {}", word(w), series[k].name)
                } else {
                    word(w)
                }
            };
            let range = word(Word::ChartRange)
                .replace("{max}", &value_label(bs.high, &st.unit))
                .replace("{min}", &value_label(bs.low, &st.unit));
            rows.push((
                key,
                value_label(bs.median, &st.unit),
                what(Word::ChartMedian),
            ));
            rows.push((
                None,
                format!(
                    "{} – {}",
                    value_label(bs.q1, ""),
                    value_label(bs.q3, &st.unit)
                ),
                what(Word::ChartMiddleHalf),
            ));
            said.push(format!(
                "{}{} {}, {} {} – {}, {range}",
                if m > 1 {
                    format!("{}: ", series[k].name)
                } else {
                    String::new()
                },
                word(Word::ChartMedian),
                value_label(bs.median, &st.unit),
                word(Word::ChartMiddleHalf),
                value_label(bs.q1, ""),
                value_label(bs.q3, &st.unit),
            ));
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
        let name = if cat.is_empty() {
            said.join("; ")
        } else {
            format!("{cat}: {}", said.join("; "))
        };
        columns.push(column(ui, area, l - pad, r + pad, i == 0, name));
        at.push((l, r, (box_top - 12.0).max(0.0)));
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

// ── Dumbbell ────────────────────────────────────────────────────────────

/// The first two series as a dot each per row, a line between.
pub(super) fn dumbbell(
    ui: &mut Ui,
    parent: NodeId,
    label: &str,
    categories: &[&str],
    series: &[Series],
    st: &ChartStyle,
) -> Chart {
    let series = &series[..series.len().min(2)];
    let n = count_of(categories, series);
    let categories = names(categories, n);
    let paints: Vec<Paint> = (0..series.len()).map(|i| Paint::of(series, i)).collect();
    let node = frame(ui, parent, st.width, false);
    ui.set_semantics(
        node,
        Semantics::new(Role::List).label(said_of(label, &categories, series)),
    );
    legend(ui, node, series, &paints, Key::Dot);
    let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
    for (k, _) in series.iter().enumerate() {
        for i in 0..n {
            if let Some(v) = value_of(series, k, i) {
                (lo, hi) = (lo.min(v), hi.max(v));
            }
        }
    }
    if !lo.is_finite() {
        (lo, hi) = (0.0, 1.0);
    }
    if hi - lo < 1e-6 {
        (lo, hi) = (lo - 1.0, hi + 1.0);
    }
    // (the gap is the point: the scale needs no zero)
    let left = (categories
        .iter()
        .map(|c| text_width(c, 11.0))
        .fold(0.0, f32::max)
        + 10.0)
        .min(160.0);
    let (h, top, right) = (st.height, 4.0, 10.0);
    let area_width = st.width.map(|w| w - left - right);
    let count = if st.ticks == 0 {
        area_width.map_or(5, |w| (w / 70.0).round().max(2.0) as usize)
    } else {
        st.ticks
    };
    let x = ScaleLinear::new([lo, hi], [0.0, 1.0]).nice(count);
    let ticks = x.ticks(count);
    let plot = ui.add_box(node, style! { position: relative; });
    ui.update_style(plot, |s| {
        s.height = Length::Px(h);
        s.width = st.width.map_or(Length::Percent(100.0), Length::Px);
    });
    let area = ui.add_box(
        plot,
        css(&format!(
            "position: absolute; top: 0px; bottom: 0px; left: {left}px; right: {right}px"
        )),
    );
    for (t, text) in ticks.iter().zip(tick_texts(&ticks)) {
        let at = x.get(*t);
        let line = ui.add_box(
            area,
            css(&format!(
                "position: absolute; width: 1px; top: {top}px; height: {}px",
                h - top - BOTTOM
            )),
        );
        ui.update_style(line, |s| s.left = Length::Percent(at * 100.0));
        ui.token_style(line, &[("background", Token::Separator)]);
        hide(ui, line);
        let tick = ui.add_box(
            area,
            css(&format!(
                "position: absolute; width: 60px; font-size: 10px; text-align: center; top: {}px",
                h - BOTTOM + 5.0
            )),
        );
        ui.update_style(tick, |s| s.left = Length::PercentPlus(at * 100.0, -30.0));
        ui.token_style(tick, &[("color", Token::SecondaryText)]);
        ui.add_text(tick, text);
        hide(ui, tick);
    }
    let marks = ui.add_box(
        area,
        style! { position: absolute; top: 0px; bottom: 0px; left: 0px; right: 0px; },
    );
    hide(ui, marks);
    let rows = ScaleBand::new(n, [top, h - BOTTOM]).padding(0.2);
    let want = st.value_labels != ValueLabels::None;
    let (mut columns, mut at, mut notes) = (vec![], vec![], vec![]);
    for (i, cat) in categories.iter().enumerate() {
        let mid = (rows.get(i) + rows.bandwidth() / 2.0).round();
        let vals: Vec<Option<f32>> = (0..series.len()).map(|k| value_of(series, k, i)).collect();
        let xs: Vec<f32> = vals.iter().flatten().map(|v| x.get(*v)).collect();
        let (a, b) = (
            xs.iter().copied().fold(1.0, f32::min),
            xs.iter().copied().fold(0.0, f32::max),
        );
        if xs.len() == 2 {
            let line = ui.add_box(
                marks,
                css(&format!(
                    "position: absolute; height: 2px; top: {}px",
                    mid - 1.0
                )),
            );
            ui.update_style(line, |s| {
                s.left = Length::Percent(a * 100.0);
                s.width = Length::Percent((b - a) * 100.0);
            });
            ui.token_style(line, &[("background", Token::Track)]);
        }
        for (k, v) in vals.iter().enumerate() {
            let Some(v) = *v else { continue };
            let p = x.get(v);
            let d = ui.add_box(marks, css(&format!("position: absolute; width: 8px; height: 8px; margin-left: -6px; border-radius: 6px; border-width: 2px; top: {}px", mid - 6.0)));
            ui.update_style(d, |s| s.left = Length::Percent(p * 100.0));
            ui.token_style(d, &[("border-color", st.surface)]);
            paints[k].apply(ui, d, "background");
            // Its value outside the pair: left of the lower, right of the
            // higher.
            if want {
                let lower = xs.len() == 2 && (p - a).abs() < 1e-6 && (b - a) > 1e-6;
                let t = ui.add_box(
                    marks,
                    css(&format!(
                        "position: absolute; font-size: 10px; white-space: nowrap; top: {}px",
                        mid - 6.0
                    )),
                );
                ui.update_style(t, |s| {
                    if lower {
                        s.right = Length::PercentPlus((1.0 - p) * 100.0, 9.0);
                    } else {
                        s.left = Length::PercentPlus(p * 100.0, 9.0);
                    }
                });
                ui.token_style(t, &[("color", Token::SecondaryText)]);
                ui.add_text(t, value_label(v, ""));
            }
        }
        let name = ui.add_box(plot, css(&format!("position: absolute; left: 0px; font-size: 11px; text-align: right; white-space: nowrap; overflow: hidden; top: {}px; width: {}px", mid - 7.0, left - 8.0)));
        ui.token_style(name, &[("color", Token::SecondaryText)]);
        ui.add_text(name, cat.as_str());
        hide(ui, name);
        // The row, a target.
        let c = ui.add_box(
            area,
            style! { position: absolute; left: -4px; right: 0px; border-radius: 4px; },
        );
        ui.update_style(c, |s| {
            s.top = Length::Px(rows.get(i) - (rows.step() - rows.bandwidth()) / 2.0);
            s.height = Length::Px(rows.step());
        });
        ui.set_hover_style(c, "background: rgba(128, 128, 128, 0.10)");
        ui.focus_visible_style(c, "background: rgba(128, 128, 128, 0.14)");
        ui.set_semantics(
            c,
            Semantics::new(Role::ListItem)
                .label(super::item_name(&categories, series, i, &st.unit))
                .tab_index(if i == 0 { 0 } else { -1 }),
        );
        columns.push(c);
        at.push((a, b, mid - 12.0));
        let mut rows_said: Vec<(Option<Paint>, String, String)> = vals
            .iter()
            .enumerate()
            .filter_map(|(k, v)| {
                Some((
                    Some(paints[k]),
                    value_label((*v)?, &st.unit),
                    series[k].name.clone(),
                ))
            })
            .collect();
        // And the gap, from the first to the second.
        if let [Some(p), Some(q)] = vals[..] {
            let d = q - p;
            let sign = if d > 0.0 { "+" } else { "" };
            rows_said.push((
                None,
                format!("{sign}{}", value_label(d, &st.unit)),
                String::new(),
            ));
        }
        notes.push(Note {
            head: cat.clone(),
            rows: rows_said,
        });
    }
    let tip = readout(ui, area, top);
    finish(
        node, tip, categories, series, paints, st, columns, at, notes,
    )
}

// ── Treemap ─────────────────────────────────────────────────────────────

/// The first series' values as tiles.
pub(super) fn treemap(
    ui: &mut Ui,
    parent: NodeId,
    label: &str,
    categories: &[&str],
    series: &[Series],
    st: &ChartStyle,
) -> Chart {
    let first = series
        .first()
        .cloned()
        .unwrap_or_else(|| Series::new(label, Vec::<f32>::new()));
    let n = first.values.len().max(categories.len());
    let categories = names(categories, n);
    let values: Vec<f32> = (0..n)
        .map(|i| {
            first
                .values
                .get(i)
                .copied()
                .filter(|v| v.is_finite() && *v > 0.0)
                .unwrap_or(0.0)
        })
        .collect();
    let total: f32 = values.iter().sum();
    let most = values.iter().copied().fold(0.0, f32::max).max(1e-6);
    let (w, h) = (st.width.unwrap_or(320.0), st.height);
    let node = frame(ui, parent, Some(w), false);
    let said: Vec<(String, f32)> = categories
        .iter()
        .cloned()
        .zip(values.iter().copied())
        .collect();
    ui.set_semantics(
        node,
        Semantics::new(Role::List).label(super::summary(label, &said)),
    );
    let plot = ui.add_box(node, style! { position: relative; });
    ui.update_style(plot, |s| {
        s.width = Length::Px(w);
        s.height = Length::Px(h);
    });
    let tiles = threers_math::squarify(&values, [0.0, 0.0, w, h]);
    let share = |v: f32| if total > 0.0 { v / total * 100.0 } else { 0.0 };
    let (mut columns, mut at, mut notes) = (vec![], vec![], vec![]);
    for (i, t) in tiles.iter().enumerate() {
        if values[i] <= 0.0 {
            continue;
        }
        // 2 pixels of the ground between tiles; the larger, the darker.
        let fill = along(&BLUES, 0.12 + 0.88 * values[i] / most);
        let ink = if light(fill) { "#0b0b0b" } else { "#ffffff" };
        let tile = ui.add_box(plot, css(&format!("position: absolute; border-radius: 3px; display: flex; flex-direction: column; gap: 1px; padding: 5px 6px; overflow: hidden; left: {}px; top: {}px; width: {}px; height: {}px", t[0], t[1], (t[2] - 2.0).max(0.0), (t[3] - 2.0).max(0.0))));
        ui.update_style(tile, |s| {
            s.background = Some(fill);
            s.box_sizing = crate::BoxSizing::BorderBox;
        });
        ui.set_hover_style(tile, "opacity: 0.85");
        ui.focus_visible_style(tile, "opacity: 0.75");
        let name = &categories[i];
        let v = value_label(values[i], &st.unit);
        let pct = format!("{:.0}%", share(values[i]));
        // Its name, and its value under it, where they fit whole.
        if st.value_labels != ValueLabels::None
            && t[2] - 14.0 >= text_width(name, 11.0)
            && t[3] >= 22.0
        {
            let a = ui.add_box(
                tile,
                css(&format!(
                    "font-size: 11px; font-weight: 600; white-space: nowrap; color: {ink}"
                )),
            );
            ui.add_text(a, name.as_str());
            hide(ui, a);
            if t[3] >= 38.0 && t[2] - 14.0 >= text_width(&v, 10.0) {
                let b = ui.add_box(
                    tile,
                    css(&format!(
                        "font-size: 10px; white-space: nowrap; color: {ink}"
                    )),
                );
                ui.add_text(b, v.as_str());
                hide(ui, b);
            }
        }
        ui.set_semantics(
            tile,
            Semantics::new(Role::ListItem)
                .label(format!("{name}, {v}, {pct}"))
                .tab_index(if columns.is_empty() { 0 } else { -1 }),
        );
        columns.push(tile);
        at.push((t[0] / w, (t[0] + t[2]) / w, t[1] + 4.0));
        notes.push(Note {
            head: name.clone(),
            rows: vec![(None, v, pct)],
        });
    }
    let tip = readout(ui, plot, 0.0);
    let kept: Vec<String> = (0..n)
        .filter(|&i| values[i] > 0.0)
        .map(|i| categories[i].clone())
        .collect();
    let paint = if series.is_empty() {
        Paint::Token(Token::Accent)
    } else {
        Paint::of(series, 0)
    };
    finish(node, tip, kept, series, vec![paint], st, columns, at, notes)
}

/// A row's target across the area, `top` and `tall` in pixels: an item to
/// assistive technology named `name`, the first a Tab stop.
fn row(ui: &mut Ui, area: NodeId, top: f32, tall: f32, first: bool, name: String) -> NodeId {
    let c = ui.add_box(
        area,
        style! { position: absolute; left: -4px; right: 0px; border-radius: 4px; },
    );
    ui.update_style(c, |s| {
        s.top = Length::Px(top);
        s.height = Length::Px(tall);
    });
    ui.set_hover_style(c, "background: rgba(128, 128, 128, 0.10)");
    ui.focus_visible_style(c, "background: rgba(128, 128, 128, 0.14)");
    ui.set_semantics(
        c,
        Semantics::new(Role::ListItem)
            .label(name)
            .tab_index(if first { 0 } else { -1 }),
    );
    c
}

/// A row's name, right-aligned in the margin left of the plot.
fn row_name(ui: &mut Ui, plot: NodeId, mid: f32, left: f32, text: &str) {
    let name = ui.add_box(plot, css(&format!("position: absolute; left: 0px; font-size: 11px; text-align: right; white-space: nowrap; overflow: hidden; top: {}px; width: {}px", mid - 7.0, left - 8.0)));
    ui.token_style(name, &[("color", Token::SecondaryText)]);
    ui.add_text(name, text);
    hide(ui, name);
}

/// A value axis along the bottom of `area` from `x`'s ticks, with
/// gridlines up from it.
fn bottom_axis(ui: &mut Ui, area: NodeId, x: &ScaleLinear, count: usize, h: f32, top: f32) {
    let ticks = x.ticks(count);
    for (t, text) in ticks.iter().zip(tick_texts(&ticks)) {
        let at = x.get(*t);
        let line = ui.add_box(
            area,
            css(&format!(
                "position: absolute; width: 1px; top: {top}px; height: {}px",
                h - top - BOTTOM
            )),
        );
        ui.update_style(line, |s| s.left = Length::Percent(at * 100.0));
        ui.token_style(line, &[("background", Token::Separator)]);
        hide(ui, line);
        let tick = ui.add_box(
            area,
            css(&format!(
                "position: absolute; width: 60px; font-size: 10px; text-align: center; top: {}px",
                h - BOTTOM + 5.0
            )),
        );
        ui.update_style(tick, |s| s.left = Length::PercentPlus(at * 100.0, -30.0));
        ui.token_style(tick, &[("color", Token::SecondaryText)]);
        ui.add_text(tick, text);
        hide(ui, tick);
    }
}

/// A plot as tall as `st` says under `node`, rows' names in a margin
/// `left` wide, and the area right of it.
fn rows_plot(
    ui: &mut Ui,
    node: NodeId,
    st: &ChartStyle,
    left: f32,
    right: f32,
) -> (NodeId, NodeId) {
    let plot = ui.add_box(node, style! { position: relative; });
    ui.update_style(plot, |s| {
        s.height = Length::Px(st.height);
        s.width = st.width.map_or(Length::Percent(100.0), Length::Px);
    });
    let area = ui.add_box(
        plot,
        css(&format!(
            "position: absolute; top: 0px; bottom: 0px; left: {left}px; right: {right}px"
        )),
    );
    (plot, area)
}

fn marks_in(ui: &mut Ui, area: NodeId) -> NodeId {
    let marks = ui.add_box(
        area,
        style! { position: absolute; top: 0px; bottom: 0px; left: 0px; right: 0px; },
    );
    hide(ui, marks);
    marks
}

/// The widest of `names` at 11 pixels, and room, at most 160.
fn name_margin(names: &[String]) -> f32 {
    (names
        .iter()
        .map(|c| text_width(c, 11.0))
        .fold(0.0, f32::max)
        + 10.0)
        .min(160.0)
}

// ── Funnel ──────────────────────────────────────────────────────────────

/// The first series' values as stages, centred.
pub(super) fn funnel(
    ui: &mut Ui,
    parent: NodeId,
    label: &str,
    categories: &[&str],
    series: &[Series],
    st: &ChartStyle,
) -> Chart {
    let first = series
        .first()
        .cloned()
        .unwrap_or_else(|| Series::new(label, Vec::<f32>::new()));
    let n = first.values.len().max(categories.len());
    let categories = names(categories, n);
    let values: Vec<f32> = (0..n)
        .map(|i| {
            first
                .values
                .get(i)
                .copied()
                .filter(|v| v.is_finite())
                .unwrap_or(0.0)
                .max(0.0)
        })
        .collect();
    let node = frame(ui, parent, st.width, false);
    let said: Vec<(String, f32)> = categories
        .iter()
        .cloned()
        .zip(values.iter().copied())
        .collect();
    ui.set_semantics(
        node,
        Semantics::new(Role::List).label(super::summary(label, &said)),
    );
    let most = values.iter().copied().fold(0.0, f32::max).max(1e-6);
    let left = name_margin(&categories);
    // Each stage's share of the one before, at the right.
    let right = 40.0;
    let (plot, area) = rows_plot(ui, node, st, left, right);
    let marks = marks_in(ui, area);
    let h = st.height;
    let rows = ScaleBand::new(n, [0.0, h]).padding_inner(0.12);
    let paint = if series.is_empty() {
        Paint::Token(Token::Accent)
    } else {
        Paint::of(series, 0)
    };
    let pct = |a: f32, b: f32| if b > 0.0 { a / b * 100.0 } else { 0.0 };
    let (mut columns, mut at, mut notes) = (vec![], vec![], vec![]);
    for (i, cat) in categories.iter().enumerate() {
        let (top, tall) = (rows.get(i), rows.bandwidth());
        let mid = top + tall / 2.0;
        let f = values[i] / most;
        let bar = ui.add_box(marks, css(&format!("position: absolute; border-radius: 4px; display: flex; align-items: center; justify-content: center; font-size: 11px; font-weight: 600; top: {top}px; height: {tall}px")));
        ui.update_style(bar, |s| {
            s.left = Length::Percent((1.0 - f) / 2.0 * 100.0);
            s.width = Length::Percent(f * 100.0);
            s.min_width = Length::Px(2.0);
        });
        paint.apply(ui, bar, "background");
        let v = value_label(values[i], &st.unit);
        // Its value on it where it fits whole, else beside it.
        let fits = st
            .width
            .is_some_and(|w| (w - left - right) * f >= text_width(&v, 11.0) + 10.0);
        if st.value_labels != ValueLabels::None {
            if fits {
                let t = ui.add_box(bar, style! {});
                ui.token_style(t, &[("color", Token::OnAccent)]);
                ui.add_text(t, v.as_str());
            } else {
                let t = ui.add_box(
                    marks,
                    css(&format!(
                        "position: absolute; font-size: 10px; top: {}px",
                        mid - 6.0
                    )),
                );
                ui.update_style(t, |s| {
                    s.left = Length::PercentPlus((1.0 + f) / 2.0 * 100.0, 6.0)
                });
                ui.token_style(t, &[("color", Token::SecondaryText)]);
                ui.add_text(t, v.as_str());
            }
        }
        row_name(ui, plot, mid, left, cat);
        let mut rows_said = vec![(None, v.clone(), String::new())];
        if i > 0 {
            let step = format!("{:.0}%", pct(values[i], values[i - 1]));
            let t = ui.add_box(plot, css(&format!("position: absolute; right: 0px; font-size: 10px; text-align: right; top: {}px; width: {}px", mid - 6.0, right - 4.0)));
            ui.token_style(t, &[("color", Token::SecondaryText)]);
            ui.add_text(t, step.as_str());
            hide(ui, t);
            rows_said.push((None, step, format!("{} → {cat}", categories[i - 1])));
            if i > 1 {
                rows_said.push((
                    None,
                    format!("{:.0}%", pct(values[i], values[0])),
                    format!("{} → {cat}", categories[0]),
                ));
            }
        }
        let item = rows_said
            .iter()
            .map(|r| {
                if r.2.is_empty() {
                    r.1.clone()
                } else {
                    format!("{} {}", r.1, r.2)
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        columns.push(row(
            ui,
            area,
            top - rows.step() * 0.06,
            rows.step(),
            i == 0,
            format!("{cat}, {item}"),
        ));
        at.push(((1.0 - f) / 2.0, (1.0 + f) / 2.0, top));
        notes.push(Note {
            head: cat.clone(),
            rows: rows_said,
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

// ── Bullet ──────────────────────────────────────────────────────────────

/// Each category's first series as a bar, its second as a target.
pub(super) fn bullet(
    ui: &mut Ui,
    parent: NodeId,
    label: &str,
    categories: &[&str],
    series: &[Series],
    st: &ChartStyle,
) -> Chart {
    let series = &series[..series.len().min(2)];
    let n = count_of(categories, series);
    let categories = names(categories, n);
    let node = frame(ui, parent, st.width, false);
    ui.set_semantics(
        node,
        Semantics::new(Role::List).label(said_of(label, &categories, series)),
    );
    let value = |k: usize, i: usize| {
        if k < series.len() {
            value_of(series, k, i)
        } else {
            None
        }
    };
    let mut hi = 0.0f32;
    for i in 0..n {
        for k in 0..2 {
            if let Some(v) = value(k, i) {
                hi = hi.max(v);
            }
        }
    }
    let hi = if hi > 0.0 { hi } else { 1.0 };
    let left = name_margin(&categories);
    let right = 10.0;
    let count = if st.ticks == 0 {
        st.width
            .map_or(5, |w| ((w - left - right) / 70.0).round().max(2.0) as usize)
    } else {
        st.ticks
    };
    let x = ScaleLinear::new([0.0, hi], [0.0, 1.0]).nice(count);
    let (plot, area) = rows_plot(ui, node, st, left, right);
    let h = st.height;
    bottom_axis(ui, area, &x, count, h, 4.0);
    let marks = marks_in(ui, area);
    let rows = ScaleBand::new(n, [4.0, h - BOTTOM]).padding(0.25);
    let bar = if series.is_empty() {
        Paint::Token(Token::Accent)
    } else {
        Paint::of(&series[..1], 0)
    };
    let (mut columns, mut at, mut notes) = (vec![], vec![], vec![]);
    for (i, cat) in categories.iter().enumerate() {
        let (top, tall) = (rows.get(i), rows.bandwidth());
        let mid = top + tall / 2.0;
        // The track to the scale's end; the value's bar on it, a third of
        // its height; the target, a mark across it.
        let track = ui.add_box(marks, css(&format!("position: absolute; left: 0px; right: 0px; border-radius: 3px; top: {top}px; height: {tall}px")));
        ui.token_style(track, &[("background", Token::Separator)]);
        let (v, target) = (value(0, i), value(1, i));
        if let Some(v) = v {
            let thin = (tall / 3.0).max(4.0);
            let b = ui.add_box(marks, css(&format!("position: absolute; left: 0px; border-radius: 0px 3px 3px 0px; top: {}px; height: {thin}px", mid - thin / 2.0)));
            ui.update_style(b, |s| s.width = Length::Percent(x.get(v) * 100.0));
            bar.apply(ui, b, "background");
        }
        if let Some(t) = target {
            let mark = ui.add_box(marks, css(&format!("position: absolute; width: 3px; margin-left: -1.5px; border-radius: 1px; top: {}px; height: {}px", top + tall * 0.15, tall * 0.7)));
            ui.update_style(mark, |s| s.left = Length::Percent(x.get(t) * 100.0));
            ui.token_style(mark, &[("background", Token::Text)]);
        }
        row_name(ui, plot, mid, left, cat);
        let mut rows_said = vec![];
        let name = |k: usize| series.get(k).map_or(String::new(), |s| s.name.clone());
        if let Some(v) = v {
            rows_said.push((Some(bar), value_label(v, &st.unit), name(0)));
        }
        if let Some(t) = target {
            rows_said.push((None, value_label(t, &st.unit), name(1)));
        }
        if let (Some(v), Some(t)) = (v, target) {
            let d = v - t;
            let sign = if d > 0.0 { "+" } else { "" };
            rows_said.push((
                None,
                format!("{sign}{}", value_label(d, &st.unit)),
                String::new(),
            ));
        }
        let item = rows_said
            .iter()
            .map(|r| format!("{} {}", r.2, r.1))
            .collect::<Vec<_>>()
            .join(", ");
        columns.push(row(
            ui,
            area,
            top - (rows.step() - tall) / 2.0,
            rows.step(),
            i == 0,
            format!("{cat}: {item}"),
        ));
        let end = v
            .into_iter()
            .chain(target)
            .fold(0.0f32, |m, a| m.max(x.get(a)));
        at.push((0.0, end, top));
        notes.push(Note {
            head: cat.clone(),
            rows: rows_said,
        });
    }
    let tip = readout(ui, area, 0.0);
    finish(
        node,
        tip,
        categories,
        series,
        vec![bar],
        st,
        columns,
        at,
        notes,
    )
}

// ── Range bars ──────────────────────────────────────────────────────────

/// Each series' spans as bars across, a row per category.
pub(super) fn range_bars(
    ui: &mut Ui,
    parent: NodeId,
    label: &str,
    categories: &[&str],
    series: &[Series],
    st: &ChartStyle,
) -> Chart {
    let n = count_of(categories, series);
    let categories = names(categories, n);
    let m = series.len().max(1);
    let paints: Vec<Paint> = (0..series.len()).map(|i| Paint::of(series, i)).collect();
    let span = |k: usize, i: usize| -> Option<(f32, f32)> {
        let a = value_of(series, k, i)?;
        let b = series[k]
            .ends
            .as_ref()
            .and_then(|e| e.get(i).copied())
            .filter(|v| v.is_finite())?;
        Some((a.min(b), a.max(b)))
    };
    let node = frame(ui, parent, st.width, false);
    let said: Vec<String> = (0..n)
        .map(|i| {
            let parts: Vec<String> = (0..series.len())
                .filter_map(|k| {
                    let (a, b) = span(k, i)?;
                    let what = if series.len() > 1 {
                        format!("{} ", series[k].name)
                    } else {
                        String::new()
                    };
                    Some(format!(
                        "{what}{} – {}",
                        value_label(a, ""),
                        value_label(b, &st.unit)
                    ))
                })
                .collect();
            format!("{}: {}", categories[i], parts.join(", "))
        })
        .collect();
    ui.set_semantics(
        node,
        Semantics::new(Role::List).label(format!("{label}. {}.", said.join("; "))),
    );
    legend(ui, node, series, &paints, Key::Square);
    let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
    for k in 0..series.len() {
        for i in 0..n {
            if let Some((a, b)) = span(k, i) {
                (lo, hi) = (lo.min(a), hi.max(b));
            }
        }
    }
    if !lo.is_finite() {
        (lo, hi) = (0.0, 1.0);
    }
    if hi - lo < 1e-6 {
        hi = lo + 1.0;
    }
    let left = name_margin(&categories);
    let right = 10.0;
    let count = if st.ticks == 0 {
        st.width
            .map_or(5, |w| ((w - left - right) / 70.0).round().max(2.0) as usize)
    } else {
        st.ticks
    };
    let x = ScaleLinear::new([lo, hi], [0.0, 1.0]).nice(count);
    let (plot, area) = rows_plot(ui, node, st, left, right);
    let h = st.height;
    bottom_axis(ui, area, &x, count, h, 4.0);
    let marks = marks_in(ui, area);
    let rows = ScaleBand::new(n, [4.0, h - BOTTOM]).padding(0.2);
    let gap = 2.0;
    let thick = ((rows.bandwidth() - gap * (m - 1) as f32) / m as f32).min(if m == 1 {
        20.0
    } else {
        14.0
    });
    let group = thick * m as f32 + gap * (m - 1) as f32;
    let (mut columns, mut at, mut notes) = (vec![], vec![], vec![]);
    for (i, cat) in categories.iter().enumerate() {
        let y0 = rows.get(i) + (rows.bandwidth() - group) / 2.0;
        let mid = rows.get(i) + rows.bandwidth() / 2.0;
        let (mut l, mut r) = (1.0f32, 0.0f32);
        let mut rows_said = vec![];
        for (k, paint) in paints.iter().enumerate() {
            let Some((a, b)) = span(k, i) else { continue };
            let (xa, xb) = (x.get(a), x.get(b));
            (l, r) = (l.min(xa), r.max(xb));
            let bar = ui.add_box(
                marks,
                css(&format!(
                    "position: absolute; border-radius: 4px; top: {}px; height: {thick}px",
                    y0 + k as f32 * (thick + gap)
                )),
            );
            ui.update_style(bar, |s| {
                s.left = Length::Percent(xa * 100.0);
                s.width = Length::Percent((xb - xa) * 100.0);
                s.min_width = Length::Px(2.0);
            });
            paint.apply(ui, bar, "background");
            let key = (series.len() > 1).then_some(*paint);
            let what = if series.len() > 1 {
                series[k].name.clone()
            } else {
                String::new()
            };
            rows_said.push((
                key,
                format!("{} – {}", value_label(a, ""), value_label(b, &st.unit)),
                what,
            ));
            rows_said.push((None, value_label(b - a, &st.unit), "Δ".to_string()));
        }
        row_name(ui, plot, mid, left, cat);
        columns.push(row(
            ui,
            area,
            rows.get(i) - (rows.step() - rows.bandwidth()) / 2.0,
            rows.step(),
            i == 0,
            said[i].clone(),
        ));
        at.push((l.min(r), r, mid - 12.0));
        notes.push(Note {
            head: cat.clone(),
            rows: rows_said,
        });
    }
    let tip = readout(ui, area, 0.0);
    finish(
        node, tip, categories, series, paints, st, columns, at, notes,
    )
}

// ── Radar ───────────────────────────────────────────────────────────────

/// Each category an axis out from a middle, each series a closed shape.
pub(super) fn radar(
    ui: &mut Ui,
    parent: NodeId,
    label: &str,
    categories: &[&str],
    series: &[Series],
    st: &ChartStyle,
) -> Chart {
    let n = count_of(categories, series);
    let categories = names(categories, n);
    let paints: Vec<Paint> = (0..series.len()).map(|i| Paint::of(series, i)).collect();
    let node = frame(ui, parent, st.width, false);
    ui.set_semantics(
        node,
        Semantics::new(Role::List).label(said_of(label, &categories, series)),
    );
    legend(ui, node, series, &paints, Key::Square);
    let mut hi = 0.0f32;
    for k in 0..series.len() {
        for i in 0..n {
            if let Some(v) = value_of(series, k, i) {
                hi = hi.max(v);
            }
        }
    }
    let size = st.height;
    // Room round the ring for the axes' names.
    let pad = 34.0;
    let radius = size / 2.0 - pad;
    let r = ScaleLinear::new([0.0, if hi > 0.0 { hi } else { 1.0 }], [0.0, radius]).nice(4);
    let c = size / 2.0;
    let tau = std::f32::consts::TAU;
    // Clockwise from the top, as d3's radial lines go.
    let point = |i: usize, rad: f32| {
        let a = i as f32 / n.max(1) as f32 * tau;
        (c + rad * a.sin(), c - rad * a.cos())
    };
    let ring = ui.add_box(node, style! { position: relative; flex-shrink: 0; });
    ui.update_style(ring, |s| {
        s.width = Length::Px(size);
        s.height = Length::Px(size);
    });
    let over = |w: f32| super::super::over(w, w);
    // The grid: a polygon at each tick, a spoke for each axis.
    let ticks = r.ticks(4);
    let mut grid = vec![];
    for &t in ticks.iter().filter(|t| **t > 0.0) {
        let rad = r.get(t);
        let mut d = String::new();
        for i in 0..n {
            let (x, y) = point(i, rad);
            d.push_str(&format!("{}{x:.2} {y:.2} ", if i == 0 { "M" } else { "L" }));
        }
        d.push('Z');
        grid.push(d);
    }
    for i in 0..n {
        let (x, y) = point(i, radius);
        grid.push(format!("M{c:.2} {c:.2} L{x:.2} {y:.2}"));
    }
    let g = ui.add_path(
        ring,
        over(size),
        grid,
        [0.0, 0.0, size, size],
        Some(1.0),
        false,
    );
    ui.token_style(g, &[("color", Token::Separator)]);
    hide(ui, g);
    // The outermost ring's value, up the first spoke: the rest follow.
    let texts = tick_texts(&ticks);
    for (t, text) in ticks.iter().zip(texts).rev().take(1) {
        let (_, y) = point(0, r.get(*t));
        let b = ui.add_box(
            ring,
            css(&format!(
                "position: absolute; font-size: 9px; left: {}px; top: {}px",
                c + 3.0,
                y - 6.0
            )),
        );
        ui.token_style(b, &[("color", Token::SecondaryText)]);
        ui.add_text(b, text);
        hide(ui, b);
    }
    // Each axis named past its end, leaning away from the middle.
    for (i, cat) in categories.iter().enumerate() {
        let (x, y) = point(i, radius + 8.0);
        let dx = x - c;
        let (lft, w) = if dx.abs() < 4.0 {
            (x - 40.0, 80.0)
        } else if dx > 0.0 {
            (x, 80.0)
        } else {
            (x - 80.0, 80.0)
        };
        let align = if dx.abs() < 4.0 {
            "center"
        } else if dx > 0.0 {
            "left"
        } else {
            "right"
        };
        let b = ui.add_box(ring, css(&format!("position: absolute; font-size: 10px; white-space: nowrap; text-align: {align}; left: {lft}px; width: {w}px; top: {}px", y - 6.0)));
        ui.token_style(b, &[("color", Token::SecondaryText)]);
        ui.add_text(b, cat.as_str());
        hide(ui, b);
    }
    // Each series' shape, washed inside.
    let mut at = vec![];
    for (k, p) in paints.iter().enumerate() {
        let pts: Vec<Option<(f32, f32)>> = (0..n)
            .map(|i| value_of(series, k, i).map(|v| point(i, r.get(v.max(0.0)))))
            .collect();
        let mut d = String::new();
        for (j, q) in pts.iter().map(|q| q.unwrap_or((c, c))).enumerate() {
            d.push_str(&format!(
                "{}{:.2} {:.2} ",
                if j == 0 { "M" } else { "L" },
                q.0,
                q.1
            ));
        }
        d.push('Z');
        let fill = ui.add_path(
            ring,
            over(size),
            vec![d.clone()],
            [0.0, 0.0, size, size],
            None,
            true,
        );
        p.apply(ui, fill, "color");
        ui.update_style(fill, |s| s.opacity = 0.15);
        hide(ui, fill);
        let line = ui.add_path(
            ring,
            over(size),
            vec![d],
            [0.0, 0.0, size, size],
            Some(2.0),
            false,
        );
        p.apply(ui, line, "color");
        hide(ui, line);
        at.push(pts);
    }
    let dots: Vec<NodeId> = paints
        .iter()
        .map(|p| super::dot(ui, ring, *p, st.surface))
        .collect();
    for &d in &dots {
        hide(ui, d);
    }
    // The axes' names are the targets, from the keyboard; the pointer
    // finds an axis by its angle on the ring.
    let key = ui.add_box(
        node,
        style! { display: flex; flex-wrap: wrap; gap: 2px 4px; font-size: 10px; },
    );
    let mut columns = vec![];
    for i in 0..n {
        let item = ui.add_box(key, style! { padding: 1px 4px; border-radius: 3px; });
        ui.set_hover_style(item, "background: rgba(128, 128, 128, 0.12)");
        ui.focus_visible_style(item, "background: rgba(128, 128, 128, 0.16)");
        ui.set_semantics(
            item,
            Semantics::new(Role::ListItem)
                .label(super::item_name(&categories, series, i, &st.unit))
                .tab_index(if i == 0 { 0 } else { -1 }),
        );
        // (the names are round the ring: these are only targets)
        ui.update_style(item, |s| {
            s.width = Length::Px(1.0);
            s.height = Length::Px(1.0);
            s.opacity = 0.0;
        });
        columns.push(item);
    }
    let tip = readout(ui, ring, 0.0);
    Chart {
        node,
        inner: std::rc::Rc::new(Inner {
            categories,
            series: series.to_vec(),
            paints,
            unit: st.unit.clone(),
            kind: st.kind,
            columns,
            place: Place::Radial {
                ring,
                size,
                radius,
                dots,
                at,
            },
            tip,
            shown: Cell::new(None),
            parts: vec![],
        }),
    }
}

/// Parts of a whole, at most eight: past that the smallest are folded into
/// one, "Other", in its own grey.
fn fold(parts: Vec<(String, f32)>) -> (Vec<(String, f32)>, bool) {
    if parts.len() <= 8 {
        return (parts, false);
    }
    let mut by: Vec<usize> = (0..parts.len()).collect();
    by.sort_by(|&a, &b| parts[b].1.total_cmp(&parts[a].1));
    let mut keep = by[..7].to_vec();
    keep.sort();
    let rest: f32 = by[7..].iter().map(|&i| parts[i].1).sum();
    let mut out: Vec<(String, f32)> = keep.iter().map(|&i| parts[i].clone()).collect();
    out.push((word(Word::ChartOther), rest));
    (out, true)
}

/// Whole shares of `n` for `values`, adding to `n`: each its floor, then
/// one more to the largest remainders (Hamilton's method).
pub(super) fn shares(values: &[f32], n: usize) -> Vec<usize> {
    let total: f32 = values.iter().sum();
    if total <= 0.0 {
        return vec![0; values.len()];
    }
    let exact: Vec<f32> = values.iter().map(|v| v / total * n as f32).collect();
    let mut out: Vec<usize> = exact.iter().map(|e| e.floor() as usize).collect();
    let mut left = n.saturating_sub(out.iter().sum());
    let mut by: Vec<usize> = (0..values.len()).collect();
    by.sort_by(|&a, &b| (exact[b] - exact[b].floor()).total_cmp(&(exact[a] - exact[a].floor())));
    for &i in by.iter().cycle().take(values.len() * 2) {
        if left == 0 {
            break;
        }
        out[i] += 1;
        left -= 1;
    }
    out
}

// ── Waffle ──────────────────────────────────────────────────────────────

/// The first series as shares of a hundred squares.
pub(super) fn waffle(
    ui: &mut Ui,
    parent: NodeId,
    label: &str,
    categories: &[&str],
    series: &[Series],
    st: &ChartStyle,
) -> Chart {
    let first = series
        .first()
        .cloned()
        .unwrap_or_else(|| Series::new(label, Vec::<f32>::new()));
    let n = first.values.len().max(categories.len());
    let raw: Vec<(String, f32)> = (0..n)
        .map(|i| {
            let v = first
                .values
                .get(i)
                .copied()
                .filter(|v| v.is_finite() && *v > 0.0)
                .unwrap_or(0.0);
            (
                categories.get(i).map_or(String::new(), |c| c.to_string()),
                v,
            )
        })
        .collect();
    let (parts, other) = fold(raw);
    let total: f32 = parts.iter().map(|p| p.1).sum();
    let counts = shares(&parts.iter().map(|p| p.1).collect::<Vec<_>>(), 100);
    let paints: Vec<Paint> = (0..parts.len())
        .map(|i| super::slice_paint(i, other && i == parts.len() - 1))
        .collect();
    let node = frame(ui, parent, st.width, true);
    ui.set_semantics(
        node,
        Semantics::new(Role::List).label(super::summary(label, &parts)),
    );
    let size = st.height;
    let gap = 2.0;
    let cell = (size - 9.0 * gap) / 10.0;
    let grid = ui.add_box(node, style! { position: relative; flex-shrink: 0; });
    ui.update_style(grid, |s| {
        s.width = Length::Px(size);
        s.height = Length::Px(size);
    });
    // Row by row from the top left, a category's squares together.
    let mut members: Vec<Vec<NodeId>> = vec![vec![]; parts.len()];
    let mut j = 0;
    for (k, &c) in counts.iter().enumerate() {
        for _ in 0..c {
            let (x, y) = (
                (j % 10) as f32 * (cell + gap),
                (j / 10) as f32 * (cell + gap),
            );
            let sq = ui.add_box(grid, css(&format!("position: absolute; border-radius: 2px; left: {x}px; top: {y}px; width: {cell}px; height: {cell}px")));
            paints[k].apply(ui, sq, "background");
            hide(ui, sq);
            members[k].push(sq);
            j += 1;
        }
    }
    let pct = |v: f32| if total > 0.0 { v / total * 100.0 } else { 0.0 };
    let key = ui.add_box(
        node,
        style! { display: flex; flex-direction: column; gap: 2px; font-size: 12px; },
    );
    let (mut columns, mut at, mut notes) = (vec![], vec![], vec![]);
    for (i, (name, v)) in parts.iter().enumerate() {
        let item = ui.add_box(key, style! { display: flex; align-items: center; gap: 8px; padding: 2px 6px; border-radius: 4px; });
        ui.set_hover_style(item, "background: rgba(128, 128, 128, 0.12)");
        ui.focus_visible_style(item, "background: rgba(128, 128, 128, 0.16)");
        let sw = ui.add_box(
            item,
            style! { width: 10px; height: 10px; border-radius: 2px; flex-shrink: 0; },
        );
        paints[i].apply(ui, sw, "background");
        let t = ui.add_box(item, style! {});
        ui.token_style(t, &[("color", Token::Text)]);
        ui.add_text(t, name.as_str());
        let share = format!("{:.0}%", pct(*v));
        let s = ui.add_box(item, style! {});
        ui.token_style(s, &[("color", Token::SecondaryText)]);
        ui.add_text(s, share.as_str());
        for c in ui.children(item).to_vec() {
            hide(ui, c);
        }
        let value = value_label(*v, &st.unit);
        ui.set_semantics(
            item,
            Semantics::new(Role::ListItem)
                .label(format!("{name}, {value}, {share}"))
                .tab_index(if i == 0 { 0 } else { -1 }),
        );
        columns.push(item);
        at.push((1.0, 1.0, 0.0));
        notes.push(Note {
            head: name.clone(),
            rows: vec![(Some(paints[i]), share, value)],
        });
    }
    let tip = readout(ui, grid, 0.0);
    Chart {
        node,
        inner: Rc::new(Inner {
            categories: parts.iter().map(|p| p.0.clone()).collect(),
            series: series.to_vec(),
            paints,
            unit: st.unit.clone(),
            kind: st.kind,
            columns,
            place: Place::Groups { members, at, notes },
            tip,
            shown: Cell::new(None),
            parts: vec![],
        }),
    }
}

// ── Calendar ────────────────────────────────────────────────────────────

/// A day a square, a week a column.
pub(super) fn calendar(
    ui: &mut Ui,
    parent: NodeId,
    label: &str,
    categories: &[&str],
    series: &[Series],
    st: &ChartStyle,
) -> Chart {
    let first = series
        .first()
        .cloned()
        .unwrap_or_else(|| Series::new(label, Vec::<f32>::new()));
    let days = first.values.len();
    let offset = st.first_weekday % 7;
    let weeks = (days + offset).div_ceil(7).max(1);
    let finite: Vec<f32> = first
        .values
        .iter()
        .copied()
        .filter(|v| v.is_finite())
        .collect();
    let (lo, hi) = (
        finite.iter().copied().fold(f32::INFINITY, f32::min),
        finite.iter().copied().fold(f32::NEG_INFINITY, f32::max),
    );
    let (lo, hi) = if lo.is_finite() {
        (lo.min(0.0), hi)
    } else {
        (0.0, 1.0)
    };
    let node = frame(ui, parent, st.width, false);
    let range = word(Word::ChartRange)
        .replace("{max}", &value_label(hi, &st.unit))
        .replace("{min}", &value_label(lo, &st.unit));
    ui.set_semantics(
        node,
        Semantics::new(Role::List).label(format!("{label}. {range}.")),
    );
    // Squares as big as the height allows, and the width, if it is given;
    // small ones a pixel apart.
    let fit = |gap: f32| {
        let by_h = (st.height - 6.0 * gap) / 7.0;
        st.width
            .map_or(by_h, |w| {
                by_h.min((w - (weeks - 1) as f32 * gap) / weeks as f32)
            })
            .floor()
            .max(3.0)
    };
    let gap = if fit(2.0) < 9.0 { 1.0 } else { 2.0 };
    let cell = fit(gap);
    let (gw, gh) = (weeks as f32 * (cell + gap) - gap, 7.0 * (cell + gap) - gap);
    let grid = ui.add_box(node, style! { position: relative; flex-shrink: 0; });
    ui.update_style(grid, |s| {
        s.width = Length::Px(gw);
        s.height = Length::Px(gh);
    });
    let (mut columns, mut at, mut notes) = (vec![], vec![], vec![]);
    for (d, v) in first.values.iter().enumerate() {
        let slot = d + offset;
        let (x, y) = (
            (slot / 7) as f32 * (cell + gap),
            (slot % 7) as f32 * (cell + gap),
        );
        let sq = ui.add_box(grid, css(&format!("position: absolute; border-radius: 2px; left: {x}px; top: {y}px; width: {cell}px; height: {cell}px")));
        // Nothing, or none: the ground's line colour; the rest one hue.
        match Some(*v).filter(|v| v.is_finite() && *v > lo) {
            Some(v) => {
                let fill = along(&BLUES, 0.1 + 0.9 * (v - lo) / (hi - lo).max(1e-6));
                ui.update_style(sq, |s| s.background = Some(fill));
            }
            None => ui.token_style(sq, &[("background", Token::Separator)]),
        }
        ui.set_hover_style(sq, "opacity: 0.7");
        ui.focus_visible_style(sq, "opacity: 0.6");
        let name = categories
            .get(d)
            .map_or_else(|| format!("{}", d + 1), |c| c.to_string());
        let said = if v.is_finite() {
            value_label(*v, &st.unit)
        } else {
            "–".into()
        };
        ui.set_semantics(
            sq,
            Semantics::new(Role::ListItem)
                .label(format!("{name}, {said}"))
                .tab_index(if d == 0 { 0 } else { -1 }),
        );
        columns.push(sq);
        at.push((x / gw, (x + cell) / gw, y));
        notes.push(Note {
            head: name,
            rows: vec![(None, said, String::new())],
        });
    }
    // The key: from none to the most.
    let key = ui.add_box(
        node,
        style! { display: flex; align-items: center; gap: 6px; font-size: 10px; },
    );
    hide(ui, key);
    let t = ui.add_box(key, style! {});
    ui.token_style(t, &[("color", Token::SecondaryText)]);
    ui.add_text(t, value_label(lo, ""));
    let strip = ui.add_box(key, style! { display: flex; gap: 2px; });
    let empty = ui.add_box(
        strip,
        style! { width: 10px; height: 10px; border-radius: 2px; },
    );
    ui.token_style(empty, &[("background", Token::Separator)]);
    for j in 0..4 {
        let sw = ui.add_box(
            strip,
            style! { width: 10px; height: 10px; border-radius: 2px; },
        );
        ui.update_style(sw, |s| {
            s.background = Some(along(&BLUES, 0.1 + 0.9 * (j as f32 + 1.0) / 4.0))
        });
    }
    let t = ui.add_box(key, style! {});
    ui.token_style(t, &[("color", Token::SecondaryText)]);
    ui.add_text(t, value_label(hi, ""));
    let tip = readout(ui, grid, 0.0);
    let names = (0..days)
        .map(|d| {
            categories
                .get(d)
                .map_or_else(|| format!("{}", d + 1), |c| c.to_string())
        })
        .collect();
    let paint = if series.is_empty() {
        Paint::Token(Token::Accent)
    } else {
        Paint::of(series, 0)
    };
    finish(
        node,
        tip,
        names,
        series,
        vec![paint],
        st,
        columns,
        at,
        notes,
    )
}

/// Targets for categories round a ring, from the keyboard: the pointer
/// finds them by angle. Invisible, a pixel each.
fn ring_targets(
    ui: &mut Ui,
    node: NodeId,
    categories: &[String],
    series: &[Series],
    unit: &str,
) -> Vec<NodeId> {
    let key = ui.add_box(node, style! { display: flex; });
    (0..categories.len())
        .map(|i| {
            let item = ui.add_box(key, style! { width: 1px; height: 1px; opacity: 0; });
            ui.set_semantics(
                item,
                Semantics::new(Role::ListItem)
                    .label(super::item_name(categories, series, i, unit))
                    .tab_index(if i == 0 { 0 } else { -1 }),
            );
            item
        })
        .collect()
}

// ── Rose ────────────────────────────────────────────────────────────────

/// Wedges of one angle, their areas the values, the series stacked out.
pub(super) fn rose(
    ui: &mut Ui,
    parent: NodeId,
    label: &str,
    categories: &[&str],
    series: &[Series],
    st: &ChartStyle,
) -> Chart {
    let n = count_of(categories, series);
    let categories = names(categories, n);
    let paints: Vec<Paint> = (0..series.len()).map(|i| Paint::of(series, i)).collect();
    let node = frame(ui, parent, st.width, false);
    ui.set_semantics(
        node,
        Semantics::new(Role::List).label(said_of(label, &categories, series)),
    );
    legend(ui, node, series, &paints, Key::Square);
    let part = |k: usize, i: usize| value_of(series, k, i).unwrap_or(0.0).max(0.0);
    let most = (0..n)
        .map(|i| (0..series.len()).map(|k| part(k, i)).sum::<f32>())
        .fold(0.0, f32::max)
        .max(1e-6);
    let size = st.height;
    let c = size / 2.0;
    let radius = c - 26.0;
    // d3's `scaleRadial`: an area's radius by the square root.
    let rad = |v: f32| radius * (v / most).max(0.0).sqrt();
    let ring = ui.add_box(node, style! { position: relative; flex-shrink: 0; });
    ui.update_style(ring, |s| {
        s.width = Length::Px(size);
        s.height = Length::Px(size);
    });
    let over = |w: f32| super::super::over(w, w);
    // Rings at round values, the outermost labelled.
    let ticks = ScaleLinear::new([0.0, most], [0.0, 1.0]).nice(3).ticks(3);
    let rings: Vec<String> = ticks
        .iter()
        .filter(|t| **t > 0.0 && **t <= most * 1.0001)
        .map(|&t| super::sector(c, rad(t), rad(t) - 0.01, 0.0, 1.0))
        .collect();
    if !rings.is_empty() {
        let g = ui.add_path(
            ring,
            over(size),
            rings,
            [0.0, 0.0, size, size],
            Some(1.0),
            false,
        );
        ui.token_style(g, &[("color", Token::Separator)]);
        hide(ui, g);
    }
    let pad = 0.004;
    for (i, cat) in categories.iter().enumerate() {
        let (a0, a1) = (
            (i as f32 - 0.5) / n as f32 + pad,
            (i as f32 + 0.5) / n as f32 - pad,
        );
        let mut sum = 0.0;
        for (k, p) in paints.iter().enumerate() {
            let v = part(k, i);
            if v <= 0.0 {
                continue;
            }
            let (r0, r1) = (rad(sum), rad(sum + v));
            sum += v;
            let w = ui.add_path(
                ring,
                over(size),
                vec![super::sector(c, r1, r0, a0, a1)],
                [0.0, 0.0, size, size],
                None,
                true,
            );
            p.apply(ui, w, "color");
            hide(ui, w);
        }
        // Its name past the outermost ring, leaning away from the middle.
        let a = i as f32 / n as f32 * std::f32::consts::TAU;
        let (x, y) = (c + (radius + 10.0) * a.sin(), c - (radius + 10.0) * a.cos());
        let dx = x - c;
        let (lft, align) = if dx.abs() < 4.0 {
            (x - 40.0, "center")
        } else if dx > 0.0 {
            (x, "left")
        } else {
            (x - 80.0, "right")
        };
        let b = ui.add_box(ring, css(&format!("position: absolute; font-size: 10px; white-space: nowrap; width: 80px; text-align: {align}; left: {lft}px; top: {}px", y - 6.0)));
        ui.token_style(b, &[("color", Token::SecondaryText)]);
        ui.add_text(b, cat.as_str());
        hide(ui, b);
    }
    let columns = ring_targets(ui, node, &categories, series, &st.unit);
    let tip = readout(ui, ring, 0.0);
    Chart {
        node,
        inner: Rc::new(Inner {
            categories,
            series: series.to_vec(),
            paints,
            unit: st.unit.clone(),
            kind: st.kind,
            columns,
            place: Place::Radial {
                ring,
                size,
                radius,
                dots: vec![],
                at: vec![],
            },
            tip,
            shown: Cell::new(None),
            parts: vec![],
        }),
    }
}

// ── Slope ───────────────────────────────────────────────────────────────

/// Labels at `ys`, in order, at least `apart` apart: each pushed down off
/// the one above, then the lot back up if the last ran past `floor`.
fn spread(ys: &mut [(usize, f32)], apart: f32, floor: f32) {
    ys.sort_by(|a, b| a.1.total_cmp(&b.1));
    for j in 1..ys.len() {
        if ys[j].1 < ys[j - 1].1 + apart {
            ys[j].1 = ys[j - 1].1 + apart;
        }
    }
    if let Some(last) = ys.last().map(|l| l.1) {
        let over = (last - floor).max(0.0);
        for y in ys.iter_mut() {
            y.1 -= over;
        }
    }
}

/// Each series from its first category's value to its second's.
pub(super) fn slope(
    ui: &mut Ui,
    parent: NodeId,
    label: &str,
    categories: &[&str],
    series: &[Series],
    st: &ChartStyle,
) -> Chart {
    let categories = names(categories, 2);
    let paints: Vec<Paint> = (0..series.len()).map(|i| Paint::of(series, i)).collect();
    let w = st.width.unwrap_or(320.0);
    let h = st.height;
    let node = frame(ui, parent, Some(w), false);
    ui.set_semantics(
        node,
        Semantics::new(Role::List).label(said_of(label, &categories, series)),
    );
    let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
    for k in 0..series.len() {
        for i in 0..2 {
            if let Some(v) = value_of(series, k, i) {
                (lo, hi) = (lo.min(v), hi.max(v));
            }
        }
    }
    if !lo.is_finite() {
        (lo, hi) = (0.0, 1.0);
    }
    if hi - lo < 1e-6 {
        (lo, hi) = (lo - 1.0, hi + 1.0);
    }
    let top = 22.0;
    let y = ScaleLinear::new([lo, hi], [h - 8.0, top + 6.0]);
    let (xa, xb) = (0.3, 0.7);
    let plot = ui.add_box(node, style! { position: relative; });
    ui.update_style(plot, |s| {
        s.width = Length::Px(w);
        s.height = Length::Px(h);
    });
    // The two columns' names, and their lines.
    for (i, x) in [xa, xb].into_iter().enumerate() {
        let t = ui.add_box(plot, css(&format!("position: absolute; top: 0px; width: 100px; font-size: 11px; font-weight: 600; text-align: center; left: {}px", x * w - 50.0)));
        ui.token_style(t, &[("color", Token::Text)]);
        ui.add_text(t, categories[i].as_str());
        hide(ui, t);
        let l = ui.add_box(
            plot,
            css(&format!(
                "position: absolute; width: 1px; top: {top}px; bottom: 0px; left: {}px",
                x * w
            )),
        );
        ui.token_style(l, &[("background", Token::Separator)]);
        hide(ui, l);
    }
    let marks = ui.add_box(
        plot,
        style! { position: absolute; top: 0px; left: 0px; right: 0px; bottom: 0px; },
    );
    hide(ui, marks);
    let pair = |k: usize| Some((value_of(series, k, 0)?, value_of(series, k, 1)?));
    let mut left_at: Vec<(usize, f32)> = vec![];
    let mut right_at: Vec<(usize, f32)> = vec![];
    for (k, p) in paints.iter().enumerate() {
        let Some((a, b)) = pair(k) else { continue };
        let (ya, yb) = (y.get(a), y.get(b));
        let d = format!("M{:.2} {ya:.2} L{:.2} {yb:.2}", xa * w, xb * w);
        let line = ui.add_path(
            marks,
            super::super::over(w, h),
            vec![d],
            [0.0, 0.0, w, h],
            Some(2.0),
            false,
        );
        p.apply(ui, line, "color");
        for (x, yy) in [(xa, ya), (xb, yb)] {
            let dot = super::dot(ui, marks, *p, st.surface);
            ui.update_style(dot, |s| {
                s.display = crate::Display::Block;
                s.left = Length::Px(x * w - 6.0);
                s.top = Length::Px(yy - 6.0);
            });
        }
        left_at.push((k, ya));
        right_at.push((k, yb));
    }
    // Labels by their ends, kept a line apart.
    spread(&mut left_at, 13.0, h - 6.0);
    spread(&mut right_at, 13.0, h - 6.0);
    for &(k, at) in &left_at {
        let (a, _) = pair(k).unwrap_or_default();
        let t = ui.add_box(marks, css(&format!("position: absolute; font-size: 10px; text-align: right; white-space: nowrap; overflow: hidden; left: 0px; top: {}px; width: {}px", at - 6.0, xa * w - 10.0)));
        ui.token_style(t, &[("color", Token::SecondaryText)]);
        ui.add_text(
            t,
            format!("{}  {}", series[k].name, value_label(a, &st.unit)),
        );
    }
    let (mut columns, mut at, mut notes) = (vec![], vec![], vec![]);
    let mut by_series: Vec<(usize, f32)> = right_at.clone();
    by_series.sort_by_key(|r| r.0);
    for (j, &(k, ly)) in by_series.iter().enumerate() {
        let (a, b) = pair(k).unwrap_or_default();
        // The right label is the line's target.
        let t = ui.add_box(plot, css(&format!("position: absolute; font-size: 10px; white-space: nowrap; overflow: hidden; padding: 0px 3px; border-radius: 3px; top: {}px; left: {}px; width: {}px", ly - 7.0, xb * w + 7.0, (1.0 - xb) * w - 8.0)));
        ui.token_style(t, &[("color", Token::SecondaryText)]);
        ui.add_text(
            t,
            format!("{}  {}", value_label(b, &st.unit), series[k].name),
        );
        ui.set_hover_style(t, "background: rgba(128, 128, 128, 0.14)");
        ui.focus_visible_style(t, "background: rgba(128, 128, 128, 0.18)");
        let d = b - a;
        let sign = if d > 0.0 { "+" } else { "" };
        let change = format!("{sign}{}", value_label(d, &st.unit));
        ui.set_semantics(
            t,
            Semantics::new(Role::ListItem)
                .label(format!(
                    "{}: {} {}, {} {}, {change}",
                    series[k].name,
                    categories[0],
                    value_label(a, &st.unit),
                    categories[1],
                    value_label(b, &st.unit)
                ))
                .tab_index(if j == 0 { 0 } else { -1 }),
        );
        columns.push(t);
        at.push((xb, 1.0, ly + 8.0));
        notes.push(Note {
            head: series[k].name.clone(),
            rows: vec![
                (
                    Some(paints[k]),
                    value_label(a, &st.unit),
                    categories[0].clone(),
                ),
                (None, value_label(b, &st.unit), categories[1].clone()),
                (None, change, String::new()),
            ],
        });
    }
    let tip = readout(ui, plot, 0.0);
    finish(
        node, tip, categories, series, paints, st, columns, at, notes,
    )
}

// ── Small multiples ─────────────────────────────────────────────────────

/// A line chart per series on one scale, side by side.
pub(super) fn small_multiples(
    ui: &mut Ui,
    parent: NodeId,
    label: &str,
    categories: &[&str],
    series: &[Series],
    st: &ChartStyle,
) -> Chart {
    let n = count_of(categories, series);
    let names_all = names(categories, n);
    let w = st.width.unwrap_or(320.0);
    let node = frame(ui, parent, Some(w), false);
    ui.set_semantics(
        node,
        Semantics::new(Role::List).label(said_of(label, &names_all, series)),
    );
    // One scale for all, so their heights compare.
    let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
    for (k, s) in series.iter().enumerate() {
        for i in 0..n {
            if let Some(v) = value_of(series, k, i) {
                (lo, hi) = (lo.min(v), hi.max(v));
            }
        }
        if let Some((l, u)) = &s.band {
            for v in l.iter().chain(u).filter(|v| v.is_finite()) {
                (lo, hi) = (lo.min(*v), hi.max(*v));
            }
        }
    }
    let range = if lo.is_finite() { Some((lo, hi)) } else { None };
    let cols = if w >= 480.0 { 3 } else { 2 };
    let gap = 14.0;
    let panel = ((w - gap * (cols - 1) as f32) / cols as f32).floor();
    let grid = ui.add_box(
        node,
        css(&format!(
            "display: flex; flex-wrap: wrap; gap: 12px {gap}px"
        )),
    );
    let mut parts = vec![];
    for (k, s) in series.iter().enumerate() {
        let cell = ui.add_box(
            grid,
            css(&format!(
                "display: flex; flex-direction: column; gap: 2px; width: {panel}px"
            )),
        );
        // Its name, and its last value.
        let head = ui.add_box(
            cell,
            style! { display: flex; justify-content: space-between; font-size: 11px; },
        );
        hide(ui, head);
        let t = ui.add_box(head, style! {});
        ui.token_style(t, &[("color", Token::SecondaryText)]);
        ui.add_text(t, s.name.as_str());
        if let Some(last) = (0..n).rev().find_map(|i| value_of(series, k, i)) {
            let v = ui.add_box(head, style! { font-weight: 600; });
            ui.token_style(v, &[("color", Token::Text)]);
            ui.add_text(v, value_label(last, &st.unit));
        }
        let part = super::chart(
            ui,
            cell,
            &s.name,
            categories,
            std::slice::from_ref(s),
            &ChartStyle {
                kind: super::ChartKind::Lines,
                width: Some(panel),
                height: st.height,
                ticks: 3,
                value_labels: ValueLabels::None,
                range,
                ..st.clone()
            },
        );
        parts.push(part);
    }
    let tip = readout(ui, node, 0.0);
    Chart {
        node,
        inner: Rc::new(Inner {
            categories: names_all,
            series: series.to_vec(),
            paints: vec![],
            unit: st.unit.clone(),
            kind: st.kind,
            columns: vec![],
            place: Place::At {
                at: vec![],
                notes: vec![],
            },
            tip,
            shown: Cell::new(None),
            parts,
        }),
    }
}
