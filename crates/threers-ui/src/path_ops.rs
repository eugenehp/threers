//! Shape tools for vector paths (a [`NodeKind::Path`]): operations that
//! remake a shape's outline as it is painted, and a repeater that draws it
//! again in copies. Every painter draws the result, since it is path data.
//!
//! - [`PathOp`]s, applied in order: round corners, offset (grow or
//!   shrink), zigzag, wiggle, twist, pucker and bloat, and for a stroked
//!   path a taper or a wave (its line becomes a filled outline whose width
//!   changes along it).
//! - [`Repeater`]: copies, each moved, turned and scaled one step further,
//!   fading from the first to the last.
//! - [`star`] and [`polygon`]: their path data.
//!
//! Every setting is a number of the op (its [`values`](PathOp::values)),
//! animatable on a [`Timeline`](crate::timeline::Timeline) with
//! [`Property::PathOp`](crate::animation::Property::PathOp) and
//! [`Property::Repeater`](crate::animation::Property::Repeater): a wiggle's
//! phase, a zigzag's size, a repeater's copies.
//!
//! ```
//! use threers_ui::path_ops::{self, PathOp, Repeater};
//! use threers_ui::{style, Ui};
//!
//! let mut ui = Ui::new();
//! let root = ui.root();
//! let star = ui.add_path(root, style! { width: 100px; height: 100px; }, vec![path_ops::star(5, 50.0, 22.0, 50.0, 50.0, 0.0)], [0.0, 0.0, 100.0, 100.0], None, true);
//! ui.set_path_ops(star, vec![PathOp::round_corners(4.0), PathOp::wiggle(3.0, 0.08, 0.0, 1.0)]);
//! ui.set_repeater(star, Some(Repeater { copies: 3.0, step: [8.0, 0.0], rotate: 0.2, scale: 0.9, end_opacity: 0.2 }));
//! assert_eq!(ui.path_ops(star).len(), 2);
//! ```
//!
//! Units are the path's own (its view box). Boolean merges of shapes are
//! not here.
//!
//! [`NodeKind::Path`]: crate::NodeKind::Path

use crate::tree::{NodeId, Ui};
use crate::trim::{length, outlines, point, Pt};

/// What a [`PathOp`] does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathOpKind {
    /// Corners sharper than a few degrees rounded: `values[0]` the radius.
    RoundCorners,
    /// Every outline moved out (positive) or in by `values[0]`.
    Offset,
    /// Alternate points pushed out and in: `values` size, ridges (on each
    /// outline), smooth (0 corners, 1 curves).
    Zigzag,
    /// Points moved by smooth noise: `values` size, detail (waves a unit
    /// of length), phase (animate it to make it move), seed.
    Wiggle,
    /// Turned more the farther from a centre: `values` angle (radians at
    /// `radius`), centre x, centre y, radius.
    Twist,
    /// Pulled toward the centre (negative, pucker) or pushed out (bloat)
    /// by `values[0]` of the way, about the shape's own middle.
    PuckerBloat,
    /// A stroke tapered to a point at either end: `values` the start's and
    /// the end's share of the length (0 to 1) that narrows.
    Taper,
    /// A stroke whose width waves: `values` amount (of the width),
    /// wavelength, phase.
    Wave,
}

/// One operation on a path's outline. See the [module docs](self).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PathOp {
    pub kind: PathOpKind,
    /// Its settings, as its [kind](PathOpKind) says.
    pub values: [f32; 4],
}

impl PathOp {
    pub fn round_corners(radius: f32) -> Self {
        Self::new(PathOpKind::RoundCorners, [radius, 0.0, 0.0, 0.0])
    }
    pub fn offset(amount: f32) -> Self {
        Self::new(PathOpKind::Offset, [amount, 0.0, 0.0, 0.0])
    }
    pub fn zigzag(size: f32, ridges: f32, smooth: bool) -> Self {
        Self::new(PathOpKind::Zigzag, [size, ridges, smooth as u8 as f32, 0.0])
    }
    pub fn wiggle(size: f32, detail: f32, phase: f32, seed: f32) -> Self {
        Self::new(PathOpKind::Wiggle, [size, detail, phase, seed])
    }
    pub fn twist(angle: f32, center: [f32; 2], radius: f32) -> Self {
        Self::new(PathOpKind::Twist, [angle, center[0], center[1], radius])
    }
    pub fn pucker_bloat(amount: f32) -> Self {
        Self::new(PathOpKind::PuckerBloat, [amount, 0.0, 0.0, 0.0])
    }
    pub fn taper(start: f32, end: f32) -> Self {
        Self::new(PathOpKind::Taper, [start, end, 0.0, 0.0])
    }
    pub fn wave(amount: f32, wavelength: f32, phase: f32) -> Self {
        Self::new(PathOpKind::Wave, [amount, wavelength, phase, 0.0])
    }
    fn new(kind: PathOpKind, values: [f32; 4]) -> Self {
        Self { kind, values }
    }
}

/// Copies of a path, each one step further than the one before. See the
/// [module docs](self).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Repeater {
    /// How many, the original included (rounded).
    pub copies: f32,
    /// Each copy moved this much from the last.
    pub step: [f32; 2],
    /// Each copy turned this many radians more, about the path's middle.
    pub rotate: f32,
    /// Each copy scaled by this, about the path's middle.
    pub scale: f32,
    /// The last copy's opacity (the first is fully opaque), in between
    /// evenly.
    pub end_opacity: f32,
}

impl Repeater {
    /// Its settings as numbers: copies, step x, step y, rotate, scale, end
    /// opacity ([`Property::Repeater`](crate::animation::Property::Repeater)'s
    /// index).
    pub fn get(&self, i: usize) -> f32 {
        match i {
            0 => self.copies,
            1 => self.step[0],
            2 => self.step[1],
            3 => self.rotate,
            4 => self.scale,
            _ => self.end_opacity,
        }
    }

    pub fn set(&mut self, i: usize, v: f32) {
        match i {
            0 => self.copies = v,
            1 => self.step[0] = v,
            2 => self.step[1] = v,
            3 => self.rotate = v,
            4 => self.scale = v,
            _ => self.end_opacity = v,
        }
    }

    /// Each copy of `d`, first to last, about `centre`, with its opacity.
    pub fn copies(&self, d: &[String], centre: Pt) -> Vec<(Vec<String>, f32)> {
        let n = self.copies.round().max(1.0) as usize;
        (0..n)
            .map(|k| {
                let kf = k as f32;
                let (sin, cos) = (self.rotate * kf).sin_cos();
                let s = self.scale.powf(kf);
                let (dx, dy) = (self.step[0] * kf, self.step[1] * kf);
                let lines = lines_of(d);
                let moved: Vec<Line> = lines
                    .into_iter()
                    .map(|(pts, closed)| {
                        let pts = pts
                            .into_iter()
                            .map(|(x, y)| {
                                let (x, y) = ((x - centre.0) * s, (y - centre.1) * s);
                                (
                                    centre.0 + x * cos - y * sin + dx,
                                    centre.1 + x * sin + y * cos + dy,
                                )
                            })
                            .collect();
                        (pts, closed)
                    })
                    .collect();
                let t = if n > 1 { kf / (n - 1) as f32 } else { 0.0 };
                (write(&moved), 1.0 + (self.end_opacity - 1.0) * t)
            })
            .collect()
    }
}

/// A star's path data: `points` tips at `outer` from `(cx, cy)`, the
/// notches between at `inner`, the first tip `rotation` radians round from
/// straight up.
pub fn star(points: u32, outer: f32, inner: f32, cx: f32, cy: f32, rotation: f32) -> String {
    let n = points.max(2) * 2;
    let pts: Vec<Pt> = (0..n)
        .map(|i| {
            let r = if i % 2 == 0 { outer } else { inner };
            let a = rotation + std::f32::consts::PI * i as f32 / points.max(2) as f32;
            (cx + r * a.sin(), cy - r * a.cos())
        })
        .collect();
    write(&[(pts, true)]).remove(0)
}

/// A regular polygon's path data: `sides` corners at `radius` from
/// `(cx, cy)`, the first `rotation` radians round from straight up.
pub fn polygon(sides: u32, radius: f32, cx: f32, cy: f32, rotation: f32) -> String {
    let n = sides.max(3);
    let pts: Vec<Pt> = (0..n)
        .map(|i| {
            let a = rotation + std::f32::consts::TAU * i as f32 / n as f32;
            (cx + radius * a.sin(), cy - radius * a.cos())
        })
        .collect();
    write(&[(pts, true)]).remove(0)
}

impl Ui {
    /// Remakes path node `id`'s outline with `ops`, in order, as it is
    /// painted (none: as it is).
    pub fn set_path_ops(&mut self, id: NodeId, ops: Vec<PathOp>) {
        if ops.is_empty() {
            self.env.path_ops.remove(&id);
        } else {
            self.env.path_ops.insert(id, ops);
        }
        self.touch_paint();
    }

    pub fn path_ops(&self, id: NodeId) -> &[PathOp] {
        self.env.path_ops.get(&id).map_or(&[], Vec::as_slice)
    }

    /// Draws path node `id` in copies (see [`Repeater`]); `None`, once.
    pub fn set_repeater(&mut self, id: NodeId, repeater: Option<Repeater>) {
        match repeater {
            Some(r) => self.env.repeaters.insert(id, r),
            None => self.env.repeaters.remove(&id),
        };
        self.touch_paint();
    }

    pub fn repeater(&self, id: NodeId) -> Option<Repeater> {
        self.env.repeaters.get(&id).copied()
    }
}

/// A polyline and whether it closes.
pub(crate) type Line = (Vec<Pt>, bool);

/// `d` flattened: every curve followed by short straight pieces (about two
/// units each, at least four a curve).
pub(crate) fn lines_of(d: &[String]) -> Vec<Line> {
    let mut out = Vec::new();
    for p in d {
        let Some(outs) = outlines(p) else { continue };
        for o in outs {
            let mut pts = vec![o.pieces[0][0]];
            for c in &o.pieces {
                // A straight piece (controls on the line) needs no more.
                let straight = is_straight(c);
                let n = if straight {
                    1
                } else {
                    ((length(c) / 2.0).ceil() as usize).clamp(4, 64)
                };
                for k in 1..=n {
                    pts.push(point(c, k as f32 / n as f32));
                }
            }
            if o.closed && pts.len() > 1 {
                let (a, b) = (pts[0], *pts.last().expect("points"));
                if (a.0 - b.0).hypot(a.1 - b.1) < 1e-4 {
                    pts.pop();
                }
            }
            out.push((pts, o.closed));
        }
    }
    out
}

fn is_straight(c: &[Pt; 4]) -> bool {
    let (a, d) = (c[0], c[3]);
    let len = (d.0 - a.0).hypot(d.1 - a.1).max(1e-6);
    let off = |p: Pt| ((d.0 - a.0) * (p.1 - a.1) - (d.1 - a.1) * (p.0 - a.0)).abs() / len;
    off(c[1]) < 1e-3 && off(c[2]) < 1e-3
}

fn fmt(v: f32) -> String {
    let r = (v * 1000.0).round() / 1000.0;
    if r == r.trunc() {
        format!("{}", r as i64)
    } else {
        format!("{r}")
    }
}

/// Polylines as path data, one string each.
fn write(lines: &[Line]) -> Vec<String> {
    lines
        .iter()
        .filter(|(p, _)| p.len() > 1)
        .map(|(pts, closed)| {
            let mut s = format!("M{} {}", fmt(pts[0].0), fmt(pts[0].1));
            for p in &pts[1..] {
                s.push_str(&format!(" L{} {}", fmt(p.0), fmt(p.1)));
            }
            if *closed {
                s.push_str(" Z");
            }
            s
        })
        .collect()
}

/// `d` remade by `ops`, with the stroke and fill to draw it with: a taper
/// or a wave turns a stroke of `stroke` units into a filled outline.
pub fn apply(
    d: &[String],
    ops: &[PathOp],
    stroke: Option<f32>,
    fill: bool,
) -> (Vec<String>, Option<f32>, bool) {
    let mut lines = lines_of(d);
    let (mut stroke, mut fill) = (stroke, fill);
    for op in ops {
        let v = op.values;
        match op.kind {
            PathOpKind::RoundCorners => lines.iter_mut().for_each(|l| round_corners(l, v[0])),
            PathOpKind::Offset => lines.iter_mut().for_each(|l| offset(l, v[0])),
            PathOpKind::Zigzag => {
                for l in lines.iter_mut() {
                    zigzag(l, v[0], v[1].round().max(1.0) as usize, v[2] > 0.5);
                }
            }
            PathOpKind::Wiggle => {
                for (k, l) in lines.iter_mut().enumerate() {
                    resample(l, 3.0);
                    for p in l.0.iter_mut() {
                        let q = (p.0 * v[1], p.1 * v[1]);
                        let seed = v[3] + k as f32 * 7.31;
                        p.0 += v[0] * (noise(q.0 + v[2], q.1 + seed) * 2.0 - 1.0);
                        p.1 += v[0] * (noise(q.0 + 31.7 + seed, q.1 - v[2]) * 2.0 - 1.0);
                    }
                }
            }
            PathOpKind::Twist => {
                let (c, r) = ((v[1], v[2]), v[3].max(1e-3));
                for l in lines.iter_mut() {
                    resample(l, 3.0);
                    for p in l.0.iter_mut() {
                        let (dx, dy) = (p.0 - c.0, p.1 - c.1);
                        let a = v[0] * dx.hypot(dy) / r;
                        let (s, co) = a.sin_cos();
                        *p = (c.0 + dx * co - dy * s, c.1 + dx * s + dy * co);
                    }
                }
            }
            PathOpKind::PuckerBloat => {
                let all: Vec<Pt> = lines.iter().flat_map(|l| l.0.iter().copied()).collect();
                if all.is_empty() {
                    continue;
                }
                let n = all.len() as f32;
                let c = (
                    all.iter().map(|p| p.0).sum::<f32>() / n,
                    all.iter().map(|p| p.1).sum::<f32>() / n,
                );
                // Corners stay; the points between them move.
                for l in lines.iter_mut() {
                    resample(l, 2.0);
                    let m = l.0.len();
                    for i in 0..m {
                        let p = l.0[i];
                        let k = v[0] * edge_middle(&l.0, i, l.1);
                        l.0[i] = (p.0 + (p.0 - c.0) * k, p.1 + (p.1 - c.1) * k);
                    }
                }
            }
            PathOpKind::Taper | PathOpKind::Wave => {
                let Some(w) = stroke else { continue };
                lines = lines
                    .iter()
                    .map(|l| {
                        let mut l = l.clone();
                        resample(&mut l, 2.0);
                        let total = arc_lengths(&l.0, l.1).last().copied().unwrap_or(0.0);
                        let s = arc_lengths(&l.0, false);
                        let width = |at: f32| match op.kind {
                            PathOpKind::Taper => {
                                let u = at / total.max(1e-6);
                                let a = if v[0] > 0.0 { (u / v[0]).min(1.0) } else { 1.0 };
                                let b = if v[1] > 0.0 {
                                    ((1.0 - u) / v[1]).min(1.0)
                                } else {
                                    1.0
                                };
                                w * a.min(b)
                            }
                            _ => {
                                let ph = at / v[1].max(1e-3) * std::f32::consts::TAU + v[2];
                                w * (1.0 + v[0] * ph.sin()).max(0.0)
                            }
                        };
                        let widths: Vec<f32> = s.iter().map(|&at| width(at)).collect();
                        (outline_of(&l.0, &widths), true)
                    })
                    .collect();
                stroke = None;
                fill = true;
            }
        }
    }
    (write(&lines), stroke, fill)
}

/// How far point `i` is from its edge's ends, 0 at a corner and 1 midway
/// (corners being turns of more than 30°).
fn edge_middle(pts: &[Pt], i: usize, closed: bool) -> f32 {
    let n = pts.len();
    let corner = |j: usize| -> bool {
        if !closed && (j == 0 || j + 1 == n) {
            return true;
        }
        let (a, b, c) = (pts[(j + n - 1) % n], pts[j], pts[(j + 1) % n]);
        let (u, v) = ((b.0 - a.0, b.1 - a.1), (c.0 - b.0, c.1 - b.1));
        let cos = (u.0 * v.0 + u.1 * v.1) / (u.0.hypot(u.1) * v.0.hypot(v.1)).max(1e-9);
        cos < 0.866
    };
    let (mut back, mut fwd) = (0, 0);
    while back < n && !corner((i + n - back) % n) {
        back += 1;
    }
    while fwd < n && !corner((i + fwd) % n) {
        fwd += 1;
    }
    let span = (back + fwd).max(1) as f32;
    (2.0 * back.min(fwd) as f32 / span).min(1.0)
}

/// Cumulative length at each point (and back to the start, if `closed`).
fn arc_lengths(pts: &[Pt], closed: bool) -> Vec<f32> {
    let mut out = vec![0.0];
    for w in pts.windows(2) {
        let l = out.last().copied().unwrap_or(0.0);
        out.push(l + (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1));
    }
    if closed && pts.len() > 1 {
        let (a, b) = (pts[pts.len() - 1], pts[0]);
        let l = out.last().copied().unwrap_or(0.0);
        out.push(l + (b.0 - a.0).hypot(b.1 - a.1));
    }
    out
}

/// Points about `spacing` apart along the line, its corners kept.
fn resample(l: &mut Line, spacing: f32) {
    let (pts, closed) = (&l.0, l.1);
    if pts.len() < 2 {
        return;
    }
    let mut out = Vec::new();
    let n = pts.len();
    let edges = if closed { n } else { n - 1 };
    for i in 0..edges {
        let (a, b) = (pts[i], pts[(i + 1) % n]);
        let len = (b.0 - a.0).hypot(b.1 - a.1);
        let k = (len / spacing).ceil().max(1.0) as usize;
        for j in 0..k {
            let t = j as f32 / k as f32;
            out.push((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t));
        }
    }
    if !closed {
        out.push(pts[n - 1]);
    }
    l.0 = out;
}

fn round_corners(l: &mut Line, radius: f32) {
    if radius <= 0.0 || l.0.len() < 3 {
        return;
    }
    let (pts, closed) = (&l.0, l.1);
    let n = pts.len();
    let mut out = Vec::new();
    for i in 0..n {
        let p = pts[i];
        let ends = !closed && (i == 0 || i + 1 == n);
        if ends {
            out.push(p);
            continue;
        }
        let (a, c) = (pts[(i + n - 1) % n], pts[(i + 1) % n]);
        let (u, v) = ((a.0 - p.0, a.1 - p.1), (c.0 - p.0, c.1 - p.1));
        let (lu, lv) = (u.0.hypot(u.1), v.0.hypot(v.1));
        let cos = -(u.0 * v.0 + u.1 * v.1) / (lu * lv).max(1e-9);
        if cos > 0.996 || lu < 1e-6 || lv < 1e-6 {
            out.push(p);
            continue;
        }
        // Cut back along both edges, at most half of each, and curve
        // between the cuts (a quadratic through the corner).
        let r = radius.min(lu / 2.0).min(lv / 2.0);
        let s = (p.0 + u.0 / lu * r, p.1 + u.1 / lu * r);
        let e = (p.0 + v.0 / lv * r, p.1 + v.1 / lv * r);
        for k in 0..=6 {
            let t = k as f32 / 6.0;
            let m = 1.0 - t;
            out.push((
                m * m * s.0 + 2.0 * m * t * p.0 + t * t * e.0,
                m * m * s.1 + 2.0 * m * t * p.1 + t * t * e.1,
            ));
        }
    }
    l.0 = out;
}

/// Twice the signed area: positive when the outline runs clockwise on
/// screen (y down).
fn signed_area(pts: &[Pt]) -> f32 {
    let n = pts.len();
    (0..n)
        .map(|i| {
            let (a, b) = (pts[i], pts[(i + 1) % n]);
            a.0 * b.1 - b.0 * a.1
        })
        .sum()
}

/// Each point's normal, the bisector of its edges', scaled so the offset
/// edges stay `1` away (limited at sharp corners).
fn normals(pts: &[Pt], closed: bool) -> Vec<Pt> {
    let n = pts.len();
    let edge = |i: usize, j: usize| {
        let (a, b) = (pts[i], pts[j]);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let l = dx.hypot(dy).max(1e-9);
        (dy / l, -dx / l)
    };
    (0..n)
        .map(|i| {
            let prev = if i > 0 || closed {
                Some(edge((i + n - 1) % n, i))
            } else {
                None
            };
            let next = if i + 1 < n || closed {
                Some(edge(i, (i + 1) % n))
            } else {
                None
            };
            match (prev, next) {
                (Some(a), Some(b)) => {
                    let m = (a.0 + b.0, a.1 + b.1);
                    let l = m.0.hypot(m.1).max(1e-9);
                    let m = (m.0 / l, m.1 / l);
                    let k = 1.0 / (m.0 * a.0 + m.1 * a.1).max(0.25);
                    (m.0 * k, m.1 * k)
                }
                (Some(a), None) | (None, Some(a)) => a,
                (None, None) => (0.0, 0.0),
            }
        })
        .collect()
}

fn offset(l: &mut Line, amount: f32) {
    if l.0.len() < 2 {
        return;
    }
    // Out is away from the inside: which way that is depends on the
    // outline's direction.
    let sign = if l.1 && signed_area(&l.0) < 0.0 {
        -1.0
    } else {
        1.0
    };
    let ns = normals(&l.0, l.1);
    for (p, n) in l.0.iter_mut().zip(ns) {
        p.0 += n.0 * amount * sign;
        p.1 += n.1 * amount * sign;
    }
}

fn zigzag(l: &mut Line, size: f32, ridges: usize, smooth: bool) {
    let total = *arc_lengths(&l.0, l.1).last().unwrap_or(&0.0);
    if total <= 0.0 {
        return;
    }
    // Points evenly along the line, every other one pushed out.
    let count = 2 * ridges + if l.1 { 0 } else { 1 };
    let mut dense = l.clone();
    resample(&mut dense, (total / (count as f32 * 8.0)).max(0.5));
    let s = arc_lengths(&dense.0, false);
    let ns = normals(&dense.0, dense.1);
    let mut picked = Vec::with_capacity(count);
    let mut j = 0;
    for k in 0..count {
        let at = total * k as f32 / if l.1 { count } else { count - 1 }.max(1) as f32;
        while j + 1 < s.len() && s[j + 1] <= at {
            j += 1;
        }
        let p = dense.0[j.min(dense.0.len() - 1)];
        let n = ns[j.min(ns.len() - 1)];
        let push = if k % 2 == 1 { size } else { -size };
        let push = if !l.1 && (k == 0 || k + 1 == count) {
            0.0
        } else {
            push
        };
        picked.push((p.0 + n.0 * push, p.1 + n.1 * push));
    }
    l.0 = if smooth {
        catmull_rom(&picked, l.1)
    } else {
        picked
    };
}

/// A smooth curve through `pts` (Catmull-Rom), as short pieces.
fn catmull_rom(pts: &[Pt], closed: bool) -> Vec<Pt> {
    let n = pts.len();
    if n < 3 {
        return pts.to_vec();
    }
    let get = |i: isize| -> Pt {
        if closed {
            pts[i.rem_euclid(n as isize) as usize]
        } else {
            pts[i.clamp(0, n as isize - 1) as usize]
        }
    };
    let segs = if closed { n } else { n - 1 };
    let mut out = Vec::new();
    for i in 0..segs as isize {
        let (p0, p1, p2, p3) = (get(i - 1), get(i), get(i + 1), get(i + 2));
        for k in 0..8 {
            let t = k as f32 / 8.0;
            let (t2, t3) = (t * t, t * t * t);
            let f = |a: f32, b: f32, c: f32, d: f32| {
                0.5 * (2.0 * b
                    + (-a + c) * t
                    + (2.0 * a - 5.0 * b + 4.0 * c - d) * t2
                    + (-a + 3.0 * b - 3.0 * c + d) * t3)
            };
            out.push((f(p0.0, p1.0, p2.0, p3.0), f(p0.1, p1.1, p2.1, p3.1)));
        }
    }
    if !closed {
        out.push(pts[n - 1]);
    }
    out
}

/// A filled outline round an open line, `widths[i]` wide at point `i`:
/// one side forward, the other back.
fn outline_of(pts: &[Pt], widths: &[f32]) -> Vec<Pt> {
    let ns = normals(pts, false);
    let mut out: Vec<Pt> = pts
        .iter()
        .zip(&ns)
        .zip(widths)
        .map(|((p, n), w)| (p.0 + n.0 * w / 2.0, p.1 + n.1 * w / 2.0))
        .collect();
    out.extend(
        pts.iter()
            .zip(&ns)
            .zip(widths)
            .rev()
            .map(|((p, n), w)| (p.0 - n.0 * w / 2.0, p.1 - n.1 * w / 2.0)),
    );
    out
}

/// Smooth value noise, 0 to 1.
fn noise(x: f32, y: f32) -> f32 {
    let hash = |i: i32, j: i32| {
        let mut h = (i as u32).wrapping_mul(0x8da6_b343) ^ (j as u32).wrapping_mul(0xd816_3841);
        h = (h ^ (h >> 13)).wrapping_mul(0x5bd1_e995);
        ((h ^ (h >> 15)) & 0xffff) as f32 / 65535.0
    };
    let (xi, yi) = (x.floor() as i32, y.floor() as i32);
    let (fx, fy) = (x - x.floor(), y - y.floor());
    let (u, v) = (fx * fx * (3.0 - 2.0 * fx), fy * fy * (3.0 - 2.0 * fy));
    let a = hash(xi, yi) + (hash(xi + 1, yi) - hash(xi, yi)) * u;
    let b = hash(xi, yi + 1) + (hash(xi + 1, yi + 1) - hash(xi, yi + 1)) * u;
    a + (b - a) * v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pts(d: &str) -> Vec<Pt> {
        lines_of(&[d.to_string()]).remove(0).0
    }

    fn bounds(d: &[String]) -> (f32, f32, f32, f32) {
        let all: Vec<Pt> = d.iter().flat_map(|s| pts(s)).collect();
        all.iter().fold(
            (f32::MAX, f32::MAX, f32::MIN, f32::MIN),
            |(a, b, c, e), p| (a.min(p.0), b.min(p.1), c.max(p.0), e.max(p.1)),
        )
    }

    const SQUARE: &str = "M10 10 L90 10 L90 90 L10 90 Z";

    #[test]
    fn stars_and_polygons_have_their_corners() {
        assert_eq!(pts(&star(5, 50.0, 20.0, 50.0, 50.0, 0.0)).len(), 10);
        let hex = pts(&polygon(6, 40.0, 50.0, 50.0, 0.0));
        assert_eq!(hex.len(), 6);
        assert!(
            (hex[0].1 - 10.0).abs() < 1e-3,
            "the first corner straight up"
        );
    }

    #[test]
    fn offset_grows_a_shape_whichever_way_it_runs() {
        let d = [SQUARE.to_string()];
        let (out, ..) = apply(&d, &[PathOp::offset(5.0)], None, true);
        assert_eq!(bounds(&out), (5.0, 5.0, 95.0, 95.0));
        let reversed = ["M10 10 L10 90 L90 90 L90 10 Z".to_string()];
        let (out, ..) = apply(&reversed, &[PathOp::offset(5.0)], None, true);
        assert_eq!(bounds(&out), (5.0, 5.0, 95.0, 95.0));
        let (out, ..) = apply(&d, &[PathOp::offset(-5.0)], None, true);
        assert_eq!(bounds(&out), (15.0, 15.0, 85.0, 85.0));
    }

    #[test]
    fn rounded_corners_cut_inside_the_corner() {
        let (out, ..) = apply(
            &[SQUARE.to_string()],
            &[PathOp::round_corners(10.0)],
            None,
            true,
        );
        let p = pts(&out[0]);
        assert!(!p.contains(&(10.0, 10.0)), "the corner is gone");
        // The curve passes half way into the corner (a quadratic's middle).
        assert!(p
            .iter()
            .any(|q| (q.0 - 12.5).abs() < 0.1 && (q.1 - 12.5).abs() < 0.1));
    }

    #[test]
    fn zigzag_ridges_alternate_out_and_in() {
        let d = ["M0 50 L100 50".to_string()];
        let (out, ..) = apply(&d, &[PathOp::zigzag(5.0, 4.0, false)], Some(2.0), false);
        let p = pts(&out[0]);
        assert_eq!(p.len(), 9);
        assert_eq!(p[0].1, 50.0);
        assert!((p[1].1 - 50.0).abs() > 4.9 && (p[2].1 - 50.0).abs() > 4.9);
        assert!((p[1].1 - 50.0).signum() != (p[2].1 - 50.0).signum());
    }

    #[test]
    fn a_wiggle_moves_with_its_phase_and_stays_near() {
        let d = [SQUARE.to_string()];
        let a = apply(&d, &[PathOp::wiggle(3.0, 0.1, 0.0, 1.0)], None, true).0;
        let b = apply(&d, &[PathOp::wiggle(3.0, 0.1, 0.5, 1.0)], None, true).0;
        assert_ne!(a, b);
        let (x0, y0, x1, y1) = bounds(&a);
        assert!(x0 >= 7.0 && y0 >= 7.0 && x1 <= 93.0 && y1 <= 93.0);
    }

    #[test]
    fn a_taper_makes_a_stroke_a_pointed_outline() {
        let d = ["M0 50 L100 50".to_string()];
        let (out, stroke, fill) = apply(&d, &[PathOp::taper(0.5, 0.5)], Some(10.0), false);
        assert_eq!((stroke, fill), (None, true));
        let p = pts(&out[0]);
        // Pointed at both ends, full width (5 each side) in the middle.
        assert!((p[0].1 - 50.0).abs() < 0.01);
        let mid = p.iter().map(|q| (q.1 - 50.0).abs()).fold(0.0f32, f32::max);
        assert!((mid - 5.0).abs() < 0.2, "{mid}");
    }

    #[test]
    fn a_repeater_steps_and_fades() {
        let r = Repeater {
            copies: 3.0,
            step: [10.0, 0.0],
            rotate: 0.0,
            scale: 1.0,
            end_opacity: 0.0,
        };
        let copies = r.copies(&[SQUARE.to_string()], (50.0, 50.0));
        assert_eq!(copies.len(), 3);
        assert_eq!(bounds(&copies[2].0).0, 30.0);
        assert_eq!(
            copies.iter().map(|c| c.1).collect::<Vec<_>>(),
            [1.0, 0.5, 0.0]
        );
    }

    #[test]
    fn a_node_draws_its_copies_and_a_timeline_moves_its_tools() {
        use crate::animation::Property;
        use crate::keyframes::Keyframes;
        use crate::scene::Item;
        use crate::timeline::Timeline;
        use threers_math::easing::Easing;
        let mut ui = Ui::new();
        let root = ui.root();
        let n = ui.add_path(
            root,
            crate::style! { width: 100px; height: 100px; color: #ffffff; },
            vec![SQUARE.into()],
            [0.0, 0.0, 100.0, 100.0],
            None,
            true,
        );
        ui.set_path_ops(n, vec![PathOp::offset(0.0)]);
        ui.set_repeater(
            n,
            Some(Repeater {
                copies: 4.0,
                step: [5.0, 0.0],
                rotate: 0.0,
                scale: 1.0,
                end_opacity: 0.25,
            }),
        );
        ui.layout(200.0, 200.0, &mut crate::FixedWidthText(7.0));
        let paths: Vec<f32> = ui
            .scene()
            .items
            .iter()
            .filter_map(|i| match i {
                Item::Path { color, .. } => Some(color[3]),
                _ => None,
            })
            .collect();
        assert_eq!(paths, [1.0, 0.75, 0.5, 0.25]);
        let mut tl = Timeline::new();
        tl.add(
            n,
            0.0,
            Keyframes::new()
                .track_eased(
                    Property::PathOp(0, 0),
                    &[(0.0, 0.0, Easing::Linear), (1.0, 8.0, Easing::Linear)],
                )
                .track_eased(
                    Property::Repeater(0),
                    &[(0.0, 1.0, Easing::Linear), (1.0, 4.0, Easing::Linear)],
                ),
        );
        tl.seek(&mut ui, 0.5);
        assert_eq!(ui.path_ops(n)[0].values[0], 4.0);
        assert_eq!(ui.repeater(n).unwrap().copies, 2.5);
    }
}
