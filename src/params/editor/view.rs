//! The keyframe editor drawn, as threers-ui nodes in the editor's own pixels.

use super::{curves, nth, KeyEditor, KeyRef, Keys, View, NAMES, ROW, RULER};
use crate::ui::{Edges, Length, NodeId, Position, Rgba, Style, TextAlign, Ui};

const fn hex(c: u32) -> Rgba {
    [
        ((c >> 16) & 255) as f32 / 255.0,
        ((c >> 8) & 255) as f32 / 255.0,
        (c & 255) as f32 / 255.0,
        1.0,
    ]
}

const CANVAS: Rgba = hex(0x1c1c1f);
const BAND: Rgba = hex(0x212125);
const CHOSEN: Rgba = hex(0x2f3a4c);
const PANEL: Rgba = hex(0x26262b);
const RULE: Rgba = hex(0x34343a);
const TEXT: Rgba = hex(0xe4e4e8);
const DIM: Rgba = hex(0x8d8d96);
const KEY: Rgba = hex(0xc9c9d2);
const ACCENT: Rgba = hex(0xffb84c);
const HEAD: Rgba = hex(0x4c9bff);
/// A curve's colour by its component: x, y, z, or one alone.
const CURVES: [Rgba; 4] = [hex(0xff6b61), hex(0x6fd36f), hex(0x6aa5ff), hex(0xd9d9e0)];

fn boxed(x: f32, y: f32, w: f32, h: f32) -> Style {
    Style {
        position: Position::Absolute,
        left: Length::Px(x),
        top: Length::Px(y),
        width: Length::Px(w),
        height: Length::Px(h),
        ..Style::default()
    }
}

fn block(ui: &mut Ui, parent: NodeId, (x, y, w, h): (f32, f32, f32, f32), c: Rgba) -> NodeId {
    let mut s = boxed(x, y, w, h);
    s.background = Some(c);
    ui.add_box(parent, s)
}

fn label(ui: &mut Ui, parent: NodeId, (x, y, w): (f32, f32, f32), c: Rgba, text: &str) {
    let mut s = boxed(x, y, w, 16.0);
    s.color = c;
    s.color_set = true;
    s.font_size = 11.0;
    s.font_size_set = true;
    s.text_align = TextAlign::Start;
    s.text_align_set = true;
    s.ellipsis = true;
    s.clip = true;
    let b = ui.add_box(parent, s);
    ui.add_text(b, text);
}

fn value(v: f64) -> String {
    let s = format!("{v:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0" } else { s }.to_string()
}

impl KeyEditor {
    /// The editor as threers-ui nodes under `parent`, filling its
    /// [`viewport`](Self::viewport).
    pub fn build(&self, ui: &mut Ui, parent: NodeId) {
        let [w, h] = self.viewport;
        let mut s = boxed(0.0, 0.0, w, h);
        s.background = Some(CANVAS);
        s.clip = true;
        let root = ui.add_box(parent, s);
        let rows = self.rows();
        let graph = self.view == View::Graph;
        let paint = |ui: &mut Ui, c: Rgba, paths: Vec<String>, stroke: Option<f32>| {
            if paths.is_empty() {
                return;
            }
            let mut s = boxed(0.0, 0.0, w, h);
            s.color = c;
            s.color_set = true;
            ui.add_path(root, s, paths, [0.0, 0.0, w, h], stroke, stroke.is_none());
        };

        // What is behind the keys: the rows, and the lines of the ruler.
        for (i, n) in rows.iter().enumerate().filter(|_| !graph) {
            let y = self.row_y(i);
            if y + ROW < RULER || y > h {
                continue;
            }
            if self.tracks.contains(n) {
                block(ui, root, (NAMES, y, w - NAMES, ROW), CHOSEN);
            } else if i % 2 == 1 {
                block(ui, root, (NAMES, y, w - NAMES, ROW), BAND);
            }
        }
        let ticks = self.ticks();
        for (t, _) in &ticks {
            block(ui, root, (self.x_of(*t), RULER, 1.0, h - RULER), RULE);
        }

        if graph {
            // Level lines, by the ruler's rule.
            let least = 40.0 / self.rise;
            let mut step = 10f64.powf(least.log10().floor());
            for k in [2.0, 2.5, 2.0] {
                if step < least {
                    step *= k;
                }
            }
            let (lo, hi) = (self.value_at(h), self.value_at(RULER));
            let first = (lo / step).ceil();
            for i in 0..=((hi / step).floor() - first).clamp(0.0, 100.0) as i64 {
                let v = (first + i as f64) * step;
                let y = self.y_of(v);
                block(ui, root, (NAMES, y, w - NAMES, 1.0), RULE);
                label(ui, root, (NAMES + 4.0, y - 14.0, 60.0), DIM, &value(v));
            }
        }

        let mut quiet: Vec<String> = Vec::new();
        let mut chosen: Vec<String> = Vec::new();
        let mut arms: Vec<String> = Vec::new();
        let mut knobs: Vec<String> = Vec::new();
        let mut diamond = |p: [f32; 2], on: bool| {
            if p[0] < NAMES - 6.0 || p[0] > w + 6.0 || p[1] < RULER - 6.0 || p[1] > h + 6.0 {
                return;
            }
            let r = 5.0;
            let d = format!(
                "M{} {} L{} {} L{} {} L{} {} Z",
                p[0],
                p[1] - r,
                p[0] + r,
                p[1],
                p[0],
                p[1] + r,
                p[0] - r,
                p[1]
            );
            if on { &mut chosen } else { &mut quiet }.push(d);
        };
        let shown = if graph { self.graphed() } else { rows.clone() };
        for n in &shown {
            let Some(keys) = self.keys(n) else { continue };
            let count = keys.keys().first().map_or(0, |k| curves(&k.value));
            if graph {
                for c in 0..count {
                    let colour = CURVES[if count == 1 { 3 } else { c }];
                    paint(ui, colour, self.curve(keys, c), Some(1.5));
                }
            }
            for k in keys.keys() {
                let r = KeyRef::new(n, k.time);
                let on = self.selection.contains(&r);
                for c in 0..if graph { count } else { 1 } {
                    if let Some(p) = self.place(&r, c) {
                        diamond(p, on);
                    }
                    let (true, Some([a, b])) = (graph, self.handles(&r, c)) else {
                        continue;
                    };
                    let next = keys.keys().iter().find(|q| q.time > k.time);
                    let ends = [
                        self.place(&r, c),
                        next.and_then(|q| self.place(&KeyRef::new(n, q.time), c)),
                    ];
                    for (h, end) in [a, b].into_iter().zip(ends) {
                        let Some(e) = end else { continue };
                        arms.push(format!("M{} {} L{} {}", e[0], e[1], h[0], h[1]));
                        knobs.push(format!(
                            "M{} {} a3.5 3.5 0 1 0 7 0 a3.5 3.5 0 1 0 -7 0 Z",
                            h[0] - 3.5,
                            h[1]
                        ));
                    }
                }
            }
        }
        paint(ui, DIM, arms, Some(1.0));
        paint(ui, TEXT, knobs, None);
        paint(ui, KEY, quiet, None);
        paint(ui, ACCENT, chosen, None);

        if let Some((a, b)) = self.selecting() {
            let (x, y) = (a[0].min(b[0]), a[1].min(b[1]));
            let mut s = boxed(x, y, (a[0] - b[0]).abs(), (a[1] - b[1]).abs());
            s.background = Some([HEAD[0], HEAD[1], HEAD[2], 0.15]);
            s.border = Edges::all(1.0);
            s.border_color = HEAD;
            ui.add_box(root, s);
        }

        // The ruler over the keys that scroll under it, then the playhead.
        block(ui, root, (NAMES, 0.0, w - NAMES, RULER), PANEL);
        for (t, text) in &ticks {
            label(ui, root, (self.x_of(*t) + 4.0, 6.0, 60.0), DIM, text);
        }
        let x = self.x_of(self.time);
        if x >= NAMES - 1.0 {
            block(ui, root, (x - 0.5, 0.0, 1.5, h), HEAD);
            let head = format!(
                "M{} 0 L{} 0 L{} 8 L{x} 14 L{} 8 Z",
                x - 6.0,
                x + 6.0,
                x + 6.0,
                x - 6.0
            );
            paint(ui, HEAD, vec![head], None);
        }

        // The names, and what each comes to at the playhead.
        block(ui, root, (0.0, 0.0, NAMES, h), PANEL);
        for (i, n) in rows.iter().enumerate() {
            let y = self.row_y(i);
            if y + ROW <= RULER || y > h {
                continue;
            }
            let on = self.tracks.contains(n);
            if on {
                block(ui, root, (0.0, y, NAMES, ROW), CHOSEN);
            }
            let c = if on { TEXT } else { KEY };
            label(ui, root, (10.0, y + 4.0, NAMES * 0.5), c, n);
            let now = match self.params.get(n) {
                Some(v) if curves(&v) > 0 => v.components()[..curves(&v)]
                    .iter()
                    .map(|&c| value(c))
                    .collect::<Vec<_>>()
                    .join(" "),
                Some(crate::params::ParamValue::Bool(b)) => b.to_string(),
                _ => String::new(),
            };
            let x = 10.0 + NAMES * 0.5;
            label(ui, root, (x, y + 4.0, NAMES - x - 4.0), DIM, &now);
        }
        block(ui, root, (0.0, 0.0, NAMES, RULER), PANEL);
        let frame = if self.fps > 0.0 {
            format!("  ·  {}", (self.time * self.fps).round())
        } else {
            String::new()
        };
        let clock = format!("{:.2}s{frame}", self.time);
        label(ui, root, (10.0, 6.0, NAMES - 20.0), TEXT, &clock);
        block(ui, root, (NAMES - 1.0, 0.0, 1.0, h), RULE);
    }

    /// One number of a track over the time shown, as lines close enough to
    /// be a curve.
    fn curve(&self, keys: &Keys, component: usize) -> Vec<String> {
        let (from, to) = (self.time_at(NAMES).max(0.0), self.time_at(self.viewport[0]));
        let steps = ((to - from) * self.scale / 3.0).clamp(1.0, 4000.0) as usize;
        let mut times: Vec<f64> = (0..=steps)
            .map(|i| from + (to - from) * i as f64 / steps as f64)
            .collect();
        // The keys themselves, and just before each, for a hold's step.
        for k in keys.keys() {
            if k.time > from && k.time < to {
                times.extend([k.time - 1e-6, k.time]);
            }
        }
        times.sort_by(f64::total_cmp);
        let mut d = String::new();
        for t in times {
            let v = keys.sample(t).and_then(|v| nth(&v, component));
            let Some(v) = v else { continue };
            // Held near the view: far out is all the same to the eye, and
            // not to a renderer.
            let y = self.y_of(v).clamp(-1e4, 1e4);
            let c = if d.is_empty() { 'M' } else { 'L' };
            d += &format!("{c}{:.2} {:.2} ", self.x_of(t), y);
        }
        if d.is_empty() {
            Vec::new()
        } else {
            vec![d]
        }
    }
}
