//! Trim paths: a vector shape (a [`NodeKind::Path`]) drawn only along a
//! stretch of its outline, from [`start`](Trim::start) to
//! [`end`](Trim::end) of its length, moved round it by
//! [`offset`](Trim::offset). Animate `end` from 0 to 1 and a line draws
//! itself; animate `offset` and a dash runs round a ring.
//!
//! The path data is rewritten to the stretch before it is painted, so every
//! painter draws it: lines and curves are cut where the length falls, and
//! arcs and quadratic curves become cubic ones on the way. A stretch that
//! passes the end of a closed outline carries on from its start, unbroken.
//! Each outline (each `M` of each path) is trimmed on its own, as After
//! Effects trims shapes "simultaneously"; [`together`](Trim::together)
//! treats them as one line, in order, as it trims them "individually".
//!
//! ```
//! use threers_ui::trim::Trim;
//! use threers_ui::{style, Ui};
//!
//! let mut ui = Ui::new();
//! let root = ui.root();
//! let tick = ui.add_path(root, style! { width: 24px; height: 24px; }, vec!["M2 12 L9 19 L22 5".into()], [0.0, 0.0, 24.0, 24.0], Some(2.0), false);
//! ui.set_path_trim(tick, Trim { end: 0.5, ..Trim::default() });
//! assert_eq!(ui.path_trim(tick).end, 0.5);
//! ```
//!
//! [`NodeKind::Path`]: crate::NodeKind::Path

use crate::tree::{NodeId, Ui};

/// Which stretch of a shape's outline is drawn, as fractions of its length.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Trim {
    /// Where the stretch starts, 0 to 1.
    pub start: f32,
    /// Where it ends, 0 to 1 (before `start`, the two swap).
    pub end: f32,
    /// How far round both are moved, in turns of the outline: 0.25 moves
    /// the stretch a quarter of the way on.
    pub offset: f32,
    /// Every outline as one line, in order, instead of each on its own.
    pub together: bool,
}

impl Default for Trim {
    /// All of it.
    fn default() -> Self {
        Self {
            start: 0.0,
            end: 1.0,
            offset: 0.0,
            together: false,
        }
    }
}

impl Trim {
    /// Whether it draws the whole outline.
    pub fn is_whole(&self) -> bool {
        let (s, e) = self.span();
        e - s >= 1.0 - 1e-6
    }

    /// Its stretch as `(from, to)`, from in `0..1`, to after it (past 1 where
    /// it wraps round).
    fn span(&self) -> (f32, f32) {
        let (a, b) = (self.start.clamp(0.0, 1.0), self.end.clamp(0.0, 1.0));
        let (a, b) = if a <= b { (a, b) } else { (b, a) };
        let from = (a + self.offset).rem_euclid(1.0);
        (from, from + (b - a))
    }
}

impl Ui {
    /// Draws path node `id` only along a stretch of its outline (see the
    /// [module docs](self)); [`Trim::default`] takes the trim off. A trim
    /// of the whole outline is kept (its offset still counts once its
    /// stretch shrinks) but draws it as it was.
    pub fn set_path_trim(&mut self, id: NodeId, trim: Trim) {
        let trim = (trim != Trim::default()).then_some(trim);
        if self.node(id).trim != trim {
            self.node_mut(id).trim = trim;
            self.touch_paint();
        }
    }

    /// Path node `id`'s trim: all of it unless one was set.
    pub fn path_trim(&self, id: NodeId) -> Trim {
        self.node(id).trim.unwrap_or_default()
    }
}

pub(crate) type Pt = (f32, f32);

/// One cubic curve: from, two controls, to.
pub(crate) type Cubic = [Pt; 4];

/// An outline: cubic pieces end to end, and whether it closes.
#[derive(Debug, Clone)]
pub(crate) struct Outline {
    pub(crate) pieces: Vec<Cubic>,
    pub(crate) closed: bool,
    /// Each piece's length.
    lengths: Vec<f32>,
}

impl Outline {
    fn new(pieces: Vec<Cubic>, closed: bool) -> Self {
        let lengths = pieces.iter().map(length).collect();
        Self {
            pieces,
            closed,
            lengths,
        }
    }

    fn length(&self) -> f32 {
        self.lengths.iter().sum()
    }

    /// The stretch from `a` to `b` along it (lengths, `0 ≤ a ≤ b ≤
    /// length`), as cubic pieces.
    fn stretch(&self, a: f32, b: f32) -> Vec<Cubic> {
        let mut out = Vec::new();
        let mut at = 0.0;
        for (c, &l) in self.pieces.iter().zip(&self.lengths) {
            let (from, to) = (at, at + l);
            at = to;
            if to <= a || from >= b || l <= 0.0 {
                continue;
            }
            let t0 = if a > from {
                param_at(c, a - from, l)
            } else {
                0.0
            };
            let t1 = if b < to {
                param_at(c, b - from, l)
            } else {
                1.0
            };
            out.push(sub_curve(c, t0, t1));
        }
        out
    }
}

/// `d` (SVG path data, one string per path) drawn along `trim`'s stretch
/// only, leaving out paths with nothing left. Paths it cannot read are left
/// whole.
pub fn trim_paths(d: &[String], trim: &Trim) -> Vec<String> {
    let mut out = trim_paths_keeping(d, trim);
    out.retain(|p| !p.trim().is_empty());
    out
}

/// [`trim_paths`], a string for each path in `d`: empty where nothing of it
/// is left.
pub fn trim_paths_keeping(d: &[String], trim: &Trim) -> Vec<String> {
    if trim.is_whole() {
        return d.to_vec();
    }
    let (from, to) = trim.span();
    let parsed: Vec<Option<Vec<Outline>>> = d.iter().map(|p| outlines(p)).collect();
    let mut out = Vec::new();
    if trim.together {
        let total: f32 = parsed.iter().flatten().flatten().map(Outline::length).sum();
        // The stretch, in lengths along all of them, wrapped round once.
        let spans = windows(from, to, total);
        let mut before = 0.0;
        for (p, outlines) in d.iter().zip(&parsed) {
            let Some(outlines) = outlines else {
                out.push(p.clone());
                continue;
            };
            let mut s = String::new();
            for o in outlines {
                let l = o.length();
                let local: Vec<(f32, f32)> = spans
                    .iter()
                    .filter_map(|&(a, b)| {
                        let (a, b) = ((a - before).max(0.0), (b - before).min(l));
                        (b > a).then_some((a, b))
                    })
                    .collect();
                write_spans(&mut s, o, &local);
                before += l;
            }
            out.push(s);
        }
    } else {
        for (p, outlines) in d.iter().zip(&parsed) {
            let Some(outlines) = outlines else {
                out.push(p.clone());
                continue;
            };
            let mut s = String::new();
            for o in outlines {
                write_spans(&mut s, o, &windows(from, to, o.length()));
            }
            out.push(s);
        }
    }
    out
}

/// `from..to` (fractions, `to` past 1 where it wraps) of a line `length`
/// long: one stretch, or two where it wraps round.
fn windows(from: f32, to: f32, length: f32) -> Vec<(f32, f32)> {
    if to <= 1.0 {
        vec![(from * length, to * length)]
    } else {
        vec![(from * length, length), (0.0, (to - 1.0) * length)]
    }
}

/// The stretches `spans` of `o` as path data. On a closed outline a stretch
/// running to its end and one from its start are one line.
fn write_spans(s: &mut String, o: &Outline, spans: &[(f32, f32)]) {
    let l = o.length();
    let joined = o.closed && spans.len() == 2 && spans[0].1 >= l - 1e-4 && spans[1].0 <= 1e-4;
    let mut pen: Option<Pt> = None;
    for (k, &(a, b)) in spans.iter().enumerate() {
        let pieces = o.stretch(a, b);
        let Some(first) = pieces.first() else {
            continue;
        };
        if !(joined && k == 1 && pen.is_some()) {
            s.push_str(&format!("M{} {} ", fmt(first[0].0), fmt(first[0].1)));
        }
        for c in &pieces {
            s.push_str(&format!(
                "C{} {} {} {} {} {} ",
                fmt(c[1].0),
                fmt(c[1].1),
                fmt(c[2].0),
                fmt(c[2].1),
                fmt(c[3].0),
                fmt(c[3].1)
            ));
            pen = Some(c[3]);
        }
    }
}

fn fmt(v: f32) -> String {
    let r = (v * 1000.0).round() / 1000.0;
    if r == r.trunc() {
        format!("{}", r as i64)
    } else {
        format!("{r}")
    }
}

/// A line as a cubic, its controls a third of the way along each end, so
/// its parameter runs evenly along it.
fn line(a: Pt, b: Pt) -> Cubic {
    let at = |t: f32| (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
    [a, at(1.0 / 3.0), at(2.0 / 3.0), b]
}

fn quad(a: Pt, c: Pt, b: Pt) -> Cubic {
    let to = |p: Pt, q: Pt| (p.0 + (q.0 - p.0) * 2.0 / 3.0, p.1 + (q.1 - p.1) * 2.0 / 3.0);
    [a, to(a, c), to(b, c), b]
}

/// The outlines of SVG path data `d`, or `None` where it cannot be read.
pub(crate) fn outlines(d: &str) -> Option<Vec<Outline>> {
    let toks = crate::transform::tokens(d);
    let mut out = Vec::new();
    let mut pieces: Vec<Cubic> = Vec::new();
    let (mut i, mut cmd) = (0, ' ');
    let (mut cur, mut start): (Pt, Pt) = ((0.0, 0.0), (0.0, 0.0));
    // The last control point, for `S` and `T`'s reflections.
    let mut last_cubic: Option<Pt> = None;
    let mut last_quad: Option<Pt> = None;
    let num = |i: &mut usize| -> Option<f32> {
        match toks.get(*i) {
            Some(crate::transform::Tok::Num(n)) => {
                *i += 1;
                Some(*n)
            }
            _ => None,
        }
    };
    let finish = |pieces: &mut Vec<Cubic>, out: &mut Vec<Outline>, closed: bool| {
        if !pieces.is_empty() {
            out.push(Outline::new(std::mem::take(pieces), closed));
        }
    };
    while i < toks.len() {
        if let crate::transform::Tok::Cmd(c) = toks[i] {
            cmd = c;
            i += 1;
        } else if cmd == ' ' {
            return None;
        }
        let rel = cmd.is_ascii_lowercase();
        let base = if rel { cur } else { (0.0, 0.0) };
        let p = |i: &mut usize| -> Option<Pt> { Some((num(i)? + base.0, num(i)? + base.1)) };
        let (mut cubic_control, mut quad_control) = (None, None);
        match cmd.to_ascii_uppercase() {
            'M' => {
                let q = p(&mut i)?;
                finish(&mut pieces, &mut out, false);
                cur = q;
                start = q;
                cmd = if rel { 'l' } else { 'L' };
            }
            'L' => {
                let q = p(&mut i)?;
                pieces.push(line(cur, q));
                cur = q;
            }
            'H' => {
                let x = num(&mut i)?;
                let q = (if rel { cur.0 + x } else { x }, cur.1);
                pieces.push(line(cur, q));
                cur = q;
            }
            'V' => {
                let y = num(&mut i)?;
                let q = (cur.0, if rel { cur.1 + y } else { y });
                pieces.push(line(cur, q));
                cur = q;
            }
            'C' => {
                let (a, b, q) = (p(&mut i)?, p(&mut i)?, p(&mut i)?);
                pieces.push([cur, a, b, q]);
                cubic_control = Some(b);
                cur = q;
            }
            'S' => {
                let (b, q) = (p(&mut i)?, p(&mut i)?);
                let a = last_cubic.map_or(cur, |c| (2.0 * cur.0 - c.0, 2.0 * cur.1 - c.1));
                pieces.push([cur, a, b, q]);
                cubic_control = Some(b);
                cur = q;
            }
            'Q' => {
                let (c, q) = (p(&mut i)?, p(&mut i)?);
                pieces.push(quad(cur, c, q));
                quad_control = Some(c);
                cur = q;
            }
            'T' => {
                let q = p(&mut i)?;
                let c = last_quad.map_or(cur, |c| (2.0 * cur.0 - c.0, 2.0 * cur.1 - c.1));
                pieces.push(quad(cur, c, q));
                quad_control = Some(c);
                cur = q;
            }
            'A' => {
                let (rx, ry, rot, large, sweep) = (
                    num(&mut i)?,
                    num(&mut i)?,
                    num(&mut i)?,
                    num(&mut i)?,
                    num(&mut i)?,
                );
                let q = p(&mut i)?;
                pieces.extend(arc(cur, rx, ry, rot, large != 0.0, sweep != 0.0, q));
                cur = q;
            }
            'Z' => {
                if (cur.0 - start.0).hypot(cur.1 - start.1) > 1e-6 {
                    pieces.push(line(cur, start));
                }
                finish(&mut pieces, &mut out, true);
                cur = start;
            }
            _ => return None,
        }
        last_cubic = cubic_control;
        last_quad = quad_control;
    }
    finish(&mut pieces, &mut out, false);
    Some(out)
}

/// An SVG arc from `a` to `b` as cubic curves, a quarter turn or less each
/// (SVG 1.1, appendix F.6.5 and F.6.6).
fn arc(a: Pt, rx: f32, ry: f32, rot_deg: f32, large: bool, sweep: bool, b: Pt) -> Vec<Cubic> {
    let (mut rx, mut ry) = (rx.abs(), ry.abs());
    if rx < 1e-6 || ry < 1e-6 || (a.0 - b.0).hypot(a.1 - b.1) < 1e-6 {
        return vec![line(a, b)];
    }
    let (sin, cos) = rot_deg.to_radians().sin_cos();
    let (dx, dy) = ((a.0 - b.0) / 2.0, (a.1 - b.1) / 2.0);
    let (x1, y1) = (cos * dx + sin * dy, -sin * dx + cos * dy);
    // Radii too small to reach are scaled up until they do.
    let grow = (x1 * x1) / (rx * rx) + (y1 * y1) / (ry * ry);
    if grow > 1.0 {
        rx *= grow.sqrt();
        ry *= grow.sqrt();
    }
    let num = (rx * rx * ry * ry - rx * rx * y1 * y1 - ry * ry * x1 * x1).max(0.0);
    let den = rx * rx * y1 * y1 + ry * ry * x1 * x1;
    let mut k = (num / den.max(1e-12)).sqrt();
    if large == sweep {
        k = -k;
    }
    let (cx1, cy1) = (k * rx * y1 / ry, -k * ry * x1 / rx);
    let (cx, cy) = (
        cos * cx1 - sin * cy1 + (a.0 + b.0) / 2.0,
        sin * cx1 + cos * cy1 + (a.1 + b.1) / 2.0,
    );
    let angle = |ux: f32, uy: f32, vx: f32, vy: f32| {
        let d = (ux * vx + uy * vy) / (ux.hypot(uy) * vx.hypot(vy)).max(1e-12);
        let s = d.clamp(-1.0, 1.0).acos();
        if ux * vy - uy * vx < 0.0 {
            -s
        } else {
            s
        }
    };
    let (ux, uy) = ((x1 - cx1) / rx, (y1 - cy1) / ry);
    let (vx, vy) = ((-x1 - cx1) / rx, (-y1 - cy1) / ry);
    let theta = angle(1.0, 0.0, ux, uy);
    let mut delta = angle(ux, uy, vx, vy);
    let tau = std::f32::consts::TAU;
    if !sweep && delta > 0.0 {
        delta -= tau;
    } else if sweep && delta < 0.0 {
        delta += tau;
    }
    let n = (delta.abs() / (tau / 4.0)).ceil().max(1.0) as usize;
    let step = delta / n as f32;
    let h = 4.0 / 3.0 * (step / 4.0).tan();
    let at = |t: f32| {
        let (s, c) = t.sin_cos();
        (
            cx + cos * rx * c - sin * ry * s,
            cy + sin * rx * c + cos * ry * s,
        )
    };
    let tangent = |t: f32| {
        let (s, c) = t.sin_cos();
        (-cos * rx * s - sin * ry * c, -sin * rx * s + cos * ry * c)
    };
    (0..n)
        .map(|j| {
            let (t0, t1) = (theta + step * j as f32, theta + step * (j + 1) as f32);
            let (p0, p3) = (
                if j == 0 { a } else { at(t0) },
                if j + 1 == n { b } else { at(t1) },
            );
            let (d0, d1) = (tangent(t0), tangent(t1));
            [
                p0,
                (p0.0 + h * d0.0, p0.1 + h * d0.1),
                (p3.0 - h * d1.0, p3.1 - h * d1.1),
                p3,
            ]
        })
        .collect()
}

/// How finely a curve is followed to measure it.
const STEPS: usize = 32;

pub(crate) fn point(c: &Cubic, t: f32) -> Pt {
    let u = 1.0 - t;
    let (a, b, cc, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
    (
        a * c[0].0 + b * c[1].0 + cc * c[2].0 + d * c[3].0,
        a * c[0].1 + b * c[1].1 + cc * c[2].1 + d * c[3].1,
    )
}

pub(crate) fn length(c: &Cubic) -> f32 {
    let mut l = 0.0;
    let mut prev = c[0];
    for k in 1..=STEPS {
        let p = point(c, k as f32 / STEPS as f32);
        l += (p.0 - prev.0).hypot(p.1 - prev.1);
        prev = p;
    }
    l
}

/// The parameter `s` along `c` (of length `total`).
fn param_at(c: &Cubic, s: f32, total: f32) -> f32 {
    let mut l = 0.0;
    let mut prev = c[0];
    for k in 1..=STEPS {
        let t = k as f32 / STEPS as f32;
        let p = point(c, t);
        let step = (p.0 - prev.0).hypot(p.1 - prev.1);
        if l + step >= s && step > 0.0 {
            return t - (1.0 - (s - l) / step) / STEPS as f32;
        }
        l += step;
        prev = p;
    }
    if total > 0.0 {
        1.0
    } else {
        0.0
    }
}

/// `c` from `t0` to `t1`, as a cubic of its own (de Casteljau).
fn sub_curve(c: &Cubic, t0: f32, t1: f32) -> Cubic {
    let lerp = |a: Pt, b: Pt, t: f32| (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
    // Split at `t`: the part before and the part after.
    let split = |c: &Cubic, t: f32| -> (Cubic, Cubic) {
        let (ab, bc, cd) = (
            lerp(c[0], c[1], t),
            lerp(c[1], c[2], t),
            lerp(c[2], c[3], t),
        );
        let (abc, bcd) = (lerp(ab, bc, t), lerp(bc, cd, t));
        let m = lerp(abc, bcd, t);
        ([c[0], ab, abc, m], [m, bcd, cd, c[3]])
    };
    let head = if t1 < 1.0 { split(c, t1).0 } else { *c };
    if t0 <= 0.0 {
        return head;
    }
    split(&head, (t0 / t1.max(1e-9)).min(1.0)).1
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The points `d` passes through at its pieces' ends.
    fn ends(d: &str) -> Vec<Pt> {
        outlines(d)
            .unwrap()
            .iter()
            .flat_map(|o| std::iter::once(o.pieces[0][0]).chain(o.pieces.iter().map(|c| c[3])))
            .collect()
    }

    fn near(a: Pt, b: Pt) -> bool {
        (a.0 - b.0).abs() < 0.05 && (a.1 - b.1).abs() < 0.05
    }

    #[test]
    fn a_line_is_cut_where_its_length_falls() {
        let d = vec!["M0 0 L100 0 L100 100".to_string()];
        let half = trim_paths(
            &d,
            &Trim {
                end: 0.5,
                ..Trim::default()
            },
        );
        let e = ends(&half[0]);
        assert!(
            near(e[0], (0.0, 0.0)) && near(*e.last().unwrap(), (100.0, 0.0)),
            "{e:?}"
        );
        let middle = trim_paths(
            &d,
            &Trim {
                start: 0.25,
                end: 0.75,
                ..Trim::default()
            },
        );
        let e = ends(&middle[0]);
        assert!(
            near(e[0], (50.0, 0.0)) && near(*e.last().unwrap(), (100.0, 50.0)),
            "{e:?}"
        );
        assert!(trim_paths(
            &d,
            &Trim {
                end: 0.0,
                ..Trim::default()
            }
        )
        .is_empty());
        assert_eq!(trim_paths(&d, &Trim::default()), d, "whole: as it was");
    }

    #[test]
    fn a_closed_outline_wraps_round_unbroken() {
        let square = vec!["M0 0 H100 V100 H0 Z".to_string()];
        // The last quarter and the first: from (0, 100) round to (100, 0).
        let t = Trim {
            end: 0.5,
            offset: 0.75,
            ..Trim::default()
        };
        let out = trim_paths(&square, &t);
        assert_eq!(out[0].matches('M').count(), 1, "one line: {}", out[0]);
        let e = ends(&out[0]);
        assert!(
            near(e[0], (0.0, 100.0)) && near(*e.last().unwrap(), (100.0, 0.0)),
            "{e:?}"
        );
        // Open, it is two pieces.
        let open = vec!["M0 0 H100 V100 H0 V0".to_string()];
        assert_eq!(trim_paths(&open, &t)[0].matches('M').count(), 2);
    }

    #[test]
    fn arcs_and_quadratics_are_measured_as_drawn() {
        // A half circle of radius 50: its middle is its top.
        let arc = vec!["M0 50 A50 50 0 0 1 100 50".to_string()];
        let half = trim_paths(
            &arc,
            &Trim {
                end: 0.5,
                ..Trim::default()
            },
        );
        let e = ends(&half[0]);
        assert!(near(*e.last().unwrap(), (50.0, 0.0)), "{e:?}");
        let o = &outlines(&arc[0]).unwrap()[0];
        assert!(
            (o.length() - 50.0 * std::f32::consts::PI).abs() < 0.05,
            "{}",
            o.length()
        );
        // A symmetric quadratic's middle is on its axis.
        let q = vec!["M0 0 Q50 100 100 0".to_string()];
        let e = ends(
            &trim_paths(
                &q,
                &Trim {
                    end: 0.5,
                    ..Trim::default()
                },
            )[0],
        );
        assert!(near(*e.last().unwrap(), (50.0, 50.0)), "{e:?}");
    }

    #[test]
    fn outlines_trim_each_on_their_own_or_together() {
        let two = vec!["M0 0 H100".to_string(), "M0 10 H100".to_string()];
        let half = Trim {
            end: 0.5,
            ..Trim::default()
        };
        let each = trim_paths(&two, &half);
        assert_eq!(each.len(), 2, "both, half each");
        let together = trim_paths(
            &two,
            &Trim {
                together: true,
                ..half
            },
        );
        assert_eq!(together.len(), 1, "the first whole, the second not begun");
        assert!(near(*ends(&together[0]).last().unwrap(), (100.0, 0.0)));
    }

    #[test]
    fn a_node_draws_its_trimmed_outline() {
        use crate::scene::Item;
        let mut ui = Ui::new();
        let root = ui.root();
        let tick = ui.add_path(
            root,
            crate::style! { width: 100px; height: 100px; },
            vec!["M0 0 L100 0".into()],
            [0.0, 0.0, 100.0, 100.0],
            Some(2.0),
            false,
        );
        ui.layout(200.0, 200.0, &mut crate::FixedWidthText(7.0));
        let drawn = |ui: &Ui| {
            ui.scene()
                .items
                .iter()
                .find_map(|i| match i {
                    Item::Path { d, .. } => Some(d.clone()),
                    _ => None,
                })
                .unwrap_or_default()
        };
        assert_eq!(drawn(&ui), ["M0 0 L100 0"]);
        ui.set_path_trim(
            tick,
            Trim {
                end: 0.25,
                ..Trim::default()
            },
        );
        let d = drawn(&ui);
        assert!(near(*ends(&d[0]).last().unwrap(), (25.0, 0.0)), "{d:?}");
        ui.set_path_trim(tick, Trim::default());
        assert_eq!(drawn(&ui), ["M0 0 L100 0"], "whole again");
        // An offset set while it is whole is kept for when it shrinks.
        use crate::animation::{Property, Value};
        ui.write(tick, Property::TrimOffset, Value::Number(0.5));
        assert_eq!(drawn(&ui), ["M0 0 L100 0"]);
        ui.write(tick, Property::TrimEnd, Value::Number(0.25));
        let d = drawn(&ui);
        assert!(near(ends(&d[0])[0], (50.0, 0.0)), "{d:?}");
    }
}
