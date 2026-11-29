// The whiteboard itself, shared by the native example (`whiteboard.rs`) and
// the browser build (`crates/threers-whiteboard-web`): no window, clock or
// file system in here, so it runs as it is in wasm. The host feeds it
// [`Input`], sets `now`, draws it with `App::draw` and writes or downloads
// what lands in `outbox`.

use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};

use threers::math::Rng;
use threers::overlay::Overlay;
use threers::prelude::*;
use threers::utils::png::encode_png;

const PAPER: u32 = 0xfbfbf8;
const ACCENT: u32 = 0x2b7de9;
const INK: u32 = 0x1e1e1e;
const STROKES: [u32; 5] = [INK, 0xe03131, 0x2f9e44, 0x1971c2, 0xf08c00];
const BACKGROUNDS: [Option<u32>; 5] = [None, Some(0xffc9c9), Some(0xb2f2bb), Some(0xa5d8ff), Some(0xffec99)];
const FILLS: [Fill; 3] = [Fill::Hachure, Fill::CrossHatch, Fill::Solid];
const WIDTHS: [f32; 3] = [1.0, 2.0, 4.0];
const ROUGHNESS: [f32; 3] = [0.0, 1.0, 2.0];
/// Line height as a multiple of the type size.
const LINE: f32 = 1.25;
/// How far an attached arrow stops short of the outline, in board units.
const GAP: f32 = 6.0;
/// The keyword of the PNG chunk an export keeps its board in.
const PNG_KEY: &str = "threers-board";
/// Element canvases larger than this on a side are painted straight onto the
/// overlay each frame instead (zoomed far in, a cache would be all memory).
const MAX_RASTER: u32 = 3000;

/// The keyboard's modifiers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Mods {
    shift: bool,
    control: bool,
    alt: bool,
    /// ⌘ on a Mac.
    meta: bool,
}

/// Input as the board takes it, from a window or a page. Positions are
/// overlay pixels from the top-left.
#[derive(Clone, Debug, PartialEq)]
enum Input {
    Press { x: f32, y: f32, clicks: u32, mods: Mods },
    Move { x: f32, y: f32 },
    Release { x: f32, y: f32 },
    /// A key by its DOM name (`"Backspace"`, `"a"`), with the text it types.
    Key { key: String, text: Option<String>, mods: Mods },
    /// Pixels to scroll, positive `dy` down the board.
    Wheel { dx: f32, dy: f32 },
    /// Zoom by `scale` about `(x, y)`.
    Pinch { scale: f32, x: f32, y: f32 },
}

/// The pointer's shape over the board.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pointer {
    Default,
    Text,
    Hand,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Kind {
    Rectangle,
    Diamond,
    Ellipse,
    Arrow,
    Line,
    Freedraw,
    Text,
}

impl Kind {
    const ALL: [Kind; 7] = [
        Kind::Rectangle,
        Kind::Diamond,
        Kind::Ellipse,
        Kind::Arrow,
        Kind::Line,
        Kind::Freedraw,
        Kind::Text,
    ];

    fn name(self) -> &'static str {
        match self {
            Kind::Rectangle => "rectangle",
            Kind::Diamond => "diamond",
            Kind::Ellipse => "ellipse",
            Kind::Arrow => "arrow",
            Kind::Line => "line",
            Kind::Freedraw => "freedraw",
            Kind::Text => "text",
        }
    }

    fn parse(s: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.name() == s)
    }

    /// Sized by a box: the shapes that hold a label and take an arrow.
    fn is_box(self) -> bool {
        matches!(self, Kind::Rectangle | Kind::Diamond | Kind::Ellipse)
    }

    /// Made of points.
    fn is_path(self) -> bool {
        matches!(self, Kind::Arrow | Kind::Line | Kind::Freedraw)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Fill {
    Hachure,
    CrossHatch,
    Solid,
}

impl Fill {
    fn name(self) -> &'static str {
        match self {
            Fill::Hachure => "hachure",
            Fill::CrossHatch => "cross-hatch",
            Fill::Solid => "solid",
        }
    }

    fn parse(s: &str) -> Option<Fill> {
        FILLS.into_iter().find(|f| f.name() == s)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tool {
    Select,
    Rectangle,
    Diamond,
    Ellipse,
    Arrow,
    Line,
    Freedraw,
    Text,
    Hand,
}

/// The toolbar, in order, with each tool's letter. Its number is its place.
const TOOLS: [(Tool, &str); 9] = [
    (Tool::Select, "v"),
    (Tool::Rectangle, "r"),
    (Tool::Diamond, "d"),
    (Tool::Ellipse, "o"),
    (Tool::Arrow, "a"),
    (Tool::Line, "l"),
    (Tool::Freedraw, "p"),
    (Tool::Text, "t"),
    (Tool::Hand, "h"),
];

impl Tool {
    fn creates(self) -> Option<Kind> {
        Some(match self {
            Tool::Rectangle => Kind::Rectangle,
            Tool::Diamond => Kind::Diamond,
            Tool::Ellipse => Kind::Ellipse,
            Tool::Arrow => Kind::Arrow,
            Tool::Line => Kind::Line,
            Tool::Freedraw => Kind::Freedraw,
            Tool::Text => Kind::Text,
            Tool::Select | Tool::Hand => return None,
        })
    }
}

/// One thing on the board.
#[derive(Clone, Debug, PartialEq)]
struct Element {
    id: u64,
    kind: Kind,
    /// Top-left for a box or text; for a path, what its points are relative to.
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    points: Vec<Vector2>,
    stroke: u32,
    background: Option<u32>,
    fill: Fill,
    stroke_width: f32,
    roughness: f32,
    seed: u64,
    version: u32,
    deleted: bool,
    /// The shapes an arrow's ends are attached to.
    start_bind: Option<u64>,
    end_bind: Option<u64>,
    /// The shape a text is the label of.
    container: Option<u64>,
    text: String,
    font_size: f32,
}

impl Element {
    fn origin(&self) -> Vector2 {
        Vector2::new(self.x, self.y)
    }

    fn start(&self) -> Vector2 {
        self.origin() + self.points[0]
    }

    fn end(&self) -> Vector2 {
        self.origin() + *self.points.last().unwrap()
    }

    /// The axis-aligned box it covers, in board units.
    fn bounds(&self) -> (Vector2, Vector2) {
        if self.kind.is_path() && !self.points.is_empty() {
            let (mut lo, mut hi) = (self.points[0], self.points[0]);
            for p in &self.points {
                lo = Vector2::new(lo.x.min(p.x), lo.y.min(p.y));
                hi = Vector2::new(hi.x.max(p.x), hi.y.max(p.y));
            }
            (self.origin() + lo, self.origin() + hi)
        } else {
            (self.origin(), Vector2::new(self.x + self.w, self.y + self.h))
        }
    }

    fn center(&self) -> Vector2 {
        let (lo, hi) = self.bounds();
        (lo + hi) * 0.5
    }

    /// What its generated strokes depend on. Position is not part of it, so
    /// moving an element keeps both of its caches.
    fn shape_key(&self) -> u64 {
        let mut h = DefaultHasher::new();
        self.kind.hash(&mut h);
        for v in [self.w, self.h, self.stroke_width, self.roughness] {
            v.to_bits().hash(&mut h);
        }
        for p in &self.points {
            (p.x.to_bits(), p.y.to_bits()).hash(&mut h);
        }
        (self.stroke, self.background, self.fill, self.seed).hash(&mut h);
        h.finish()
    }
}

/// What new elements are drawn with, as the panel last set it.
#[derive(Clone, Copy)]
struct Style {
    stroke: u32,
    background: Option<u32>,
    fill: Fill,
    width: f32,
    roughness: f32,
    font_size: f32,
}

// ---------------------------------------------------------------------------
// The hand-drawn look

/// An element's generated geometry, in its own coordinates (its origin at 0).
#[derive(Clone, Debug, PartialEq)]
struct Shape {
    /// Polygons filled solid, in the background colour.
    fills: Vec<Vec<Vector2>>,
    /// Hatch lines, in the background colour at half the stroke weight.
    hatch: Vec<Vec<Vector2>>,
    /// The outline, in the stroke colour.
    strokes: Vec<Vec<Vector2>>,
    lo: Vector2,
    hi: Vector2,
}

fn jitter(rng: &mut Rng, amount: f32) -> Vector2 {
    Vector2::new(rng.range(-amount, amount), rng.range(-amount, amount))
}

/// A line as a hand draws it: its ends wander a little and it bows, and with
/// `double` it is gone over twice, the second time more carefully.
fn rough_line(rng: &mut Rng, a: Vector2, b: Vector2, roughness: f32, double: bool, out: &mut Vec<Vec<Vector2>>) {
    let len = a.distance_to(b);
    if roughness <= 0.0 || len < 1e-3 {
        out.push(vec![a, b]);
        return;
    }
    // A long line wanders proportionally less, or a page-wide one looks drunk.
    let gain = if len < 200.0 {
        1.0
    } else if len > 500.0 {
        0.4
    } else {
        1.0 - (len - 200.0) / 300.0 * 0.6
    };
    let offset = (1.6 * roughness * gain).min(len * 0.2);
    let normal = Vector2::new(a.y - b.y, b.x - a.x) * (1.0 / len);
    for pass in 0..if double { 2 } else { 1 } {
        let o = if pass == 0 { offset } else { offset * 0.6 };
        let a2 = a + jitter(rng, o);
        let b2 = b + jitter(rng, o);
        let bow = rng.range(-1.0, 1.0) * roughness * (len * 0.02).min(8.0);
        let control = a2.lerp(b2, rng.range(0.35, 0.65)) + normal * bow + jitter(rng, o);
        // At least nine points: the overlay files a longer polyline's segments
        // by tile, so a hatch line across a big shape is not a pixel-by-segment
        // loop over its whole bounding box.
        let steps = ((len / 6.0) as usize).clamp(9, 48);
        out.push(
            (0..=steps)
                .map(|i| {
                    let t = i as f32 / steps as f32;
                    let u = 1.0 - t;
                    a2 * (u * u) + control * (2.0 * u * t) + b2 * (t * t)
                })
                .collect(),
        );
    }
}

/// An open Catmull-Rom curve through `points`, `per` samples a span.
fn catmull_rom(points: &[Vector2], per: usize) -> Vec<Vector2> {
    let n = points.len();
    let at = |i: isize| points[i.clamp(0, n as isize - 1) as usize];
    let mut out = Vec::with_capacity(n * per + 1);
    for i in 0..n as isize - 1 {
        let (p0, p1, p2, p3) = (at(i - 1), at(i), at(i + 1), at(i + 2));
        for s in 0..per {
            let t = s as f32 / per as f32;
            let (t2, t3) = (t * t, t * t * t);
            out.push(
                (p1 * 2.0
                    + (p2 - p0) * t
                    + (p0 * 2.0 - p1 * 5.0 + p2 * 4.0 - p3) * t2
                    + (p1 * 3.0 - p0 - p2 * 3.0 + p3) * t3)
                    * 0.5,
            );
        }
    }
    out.push(points[n - 1]);
    out
}

/// An ellipse as a hand draws it: the radius drifts as it goes round, and the
/// end runs past the start instead of meeting it.
fn rough_ellipse(rng: &mut Rng, c: Vector2, rx: f32, ry: f32, roughness: f32, out: &mut Vec<Vec<Vector2>>) {
    let perimeter = std::f32::consts::TAU * ((rx * rx + ry * ry) * 0.5).sqrt();
    let steps = ((perimeter / 16.0) as usize).clamp(10, 56);
    for pass in 0..if roughness > 0.0 { 2 } else { 1 } {
        let start = rng.range(0.0, std::f32::consts::TAU);
        let overshoot = if roughness > 0.0 {
            rng.range(0.1, 0.35) * roughness.min(1.5)
        } else {
            0.0
        };
        let sweep = std::f32::consts::TAU + overshoot;
        let wobble = roughness * if pass == 0 { 1.6 } else { 1.0 };
        let (sx, sy) = (
            1.0 + rng.range(-0.02, 0.02) * roughness,
            1.0 + rng.range(-0.02, 0.02) * roughness,
        );
        let k = ((steps as f32) * sweep / std::f32::consts::TAU).ceil() as usize;
        let controls: Vec<Vector2> = (0..=k)
            .map(|i| {
                let th = start + sweep * i as f32 / k as f32;
                let dr = rng.range(-wobble, wobble);
                Vector2::new(c.x + (rx * sx + dr) * th.cos(), c.y + (ry * sy + dr) * th.sin())
            })
            .collect();
        out.push(catmull_rom(&controls, 4));
    }
}

/// Parallel lines across a polygon at `degrees`, `gap` apart, as segments.
fn hatch_lines(polygon: &[Vector2], degrees: f32, gap: f32) -> Vec<(Vector2, Vector2)> {
    let (s, c) = degrees.to_radians().sin_cos();
    // Turned so the lines are horizontal, scanned, and turned back.
    let turned: Vec<Vector2> = polygon
        .iter()
        .map(|p| Vector2::new(p.x * c + p.y * s, -p.x * s + p.y * c))
        .collect();
    let back = |x: f32, y: f32| Vector2::new(x * c - y * s, x * s + y * c);
    let lo = turned.iter().map(|p| p.y).fold(f32::MAX, f32::min);
    let hi = turned.iter().map(|p| p.y).fold(f32::MIN, f32::max);
    let mut out = Vec::new();
    let mut y = lo + gap * 0.5;
    while y < hi {
        let mut xs: Vec<f32> = Vec::new();
        for i in 0..turned.len() {
            let (p, q) = (turned[i], turned[(i + 1) % turned.len()]);
            if (p.y <= y) != (q.y <= y) {
                xs.push(p.x + (y - p.y) / (q.y - p.y) * (q.x - p.x));
            }
        }
        xs.sort_by(f32::total_cmp);
        for pair in xs.chunks_exact(2) {
            out.push((back(pair[0], y), back(pair[1], y)));
        }
        y += gap;
    }
    out
}

/// Chaikin's corner cutting: a pointer's samples as a smooth stroke.
fn smooth(points: &[Vector2]) -> Vec<Vector2> {
    let mut pts = points.to_vec();
    for _ in 0..2 {
        if pts.len() < 3 {
            break;
        }
        let mut next = vec![pts[0]];
        for w in pts.windows(2) {
            next.push(w[0].lerp(w[1], 0.25));
            next.push(w[0].lerp(w[1], 0.75));
        }
        next.push(*pts.last().unwrap());
        pts = next;
    }
    pts
}

fn build_shape(el: &Element) -> Shape {
    let mut rng = Rng::new(el.seed);
    let r = el.roughness;
    let mut shape = Shape {
        fills: Vec::new(),
        hatch: Vec::new(),
        strokes: Vec::new(),
        lo: Vector2::new(0.0, 0.0),
        hi: Vector2::new(0.0, 0.0),
    };
    let (w, h) = (el.w, el.h);
    let outline: Vec<Vector2> = match el.kind {
        Kind::Rectangle => vec![
            Vector2::new(0.0, 0.0),
            Vector2::new(w, 0.0),
            Vector2::new(w, h),
            Vector2::new(0.0, h),
        ],
        Kind::Diamond => vec![
            Vector2::new(w * 0.5, 0.0),
            Vector2::new(w, h * 0.5),
            Vector2::new(w * 0.5, h),
            Vector2::new(0.0, h * 0.5),
        ],
        Kind::Ellipse => (0..48)
            .map(|i| {
                let th = std::f32::consts::TAU * i as f32 / 48.0;
                Vector2::new(w * 0.5 * (1.0 + th.cos()), h * 0.5 * (1.0 + th.sin()))
            })
            .collect(),
        _ => Vec::new(),
    };
    if el.kind.is_box() {
        if el.background.is_some() {
            match el.fill {
                Fill::Solid => shape.fills.push(outline.clone()),
                Fill::Hachure | Fill::CrossHatch => {
                    let gap = (el.stroke_width * 4.0).max(6.0);
                    let mut lines = hatch_lines(&outline, -41.0, gap);
                    if el.fill == Fill::CrossHatch {
                        lines.extend(hatch_lines(&outline, 49.0, gap));
                    }
                    for (a, b) in lines {
                        rough_line(&mut rng, a, b, r, false, &mut shape.hatch);
                    }
                }
            }
        }
        if el.kind == Kind::Ellipse {
            let c = Vector2::new(w * 0.5, h * 0.5);
            rough_ellipse(&mut rng, c, w * 0.5, h * 0.5, r, &mut shape.strokes);
        } else {
            for i in 0..4 {
                rough_line(&mut rng, outline[i], outline[(i + 1) % 4], r, true, &mut shape.strokes);
            }
        }
    }
    match el.kind {
        Kind::Line | Kind::Arrow => {
            for seg in el.points.windows(2) {
                rough_line(&mut rng, seg[0], seg[1], r, true, &mut shape.strokes);
            }
            let (a, b) = (el.points[el.points.len() - 2], *el.points.last().unwrap());
            let len = a.distance_to(b);
            if el.kind == Kind::Arrow && len > 1e-3 {
                let d = (b - a) * (1.0 / len);
                let size = (12.0 + 2.5 * el.stroke_width).min(len * 0.4);
                for angle in [25f32, -25.0] {
                    let (s, c) = angle.to_radians().sin_cos();
                    let dir = Vector2::new(d.x * c - d.y * s, d.x * s + d.y * c);
                    rough_line(&mut rng, b - dir * size, b, r * 0.6, true, &mut shape.strokes);
                }
            }
        }
        Kind::Freedraw => shape.strokes.push(smooth(&el.points)),
        _ => {}
    }
    let (mut lo, mut hi) = (Vector2::new(f32::MAX, f32::MAX), Vector2::new(f32::MIN, f32::MIN));
    for p in shape.fills.iter().chain(&shape.hatch).chain(&shape.strokes).flatten() {
        lo = Vector2::new(lo.x.min(p.x), lo.y.min(p.y));
        hi = Vector2::new(hi.x.max(p.x), hi.y.max(p.y));
    }
    if lo.x <= hi.x {
        (shape.lo, shape.hi) = (lo, hi);
    }
    shape
}

fn color(hex: u32) -> Color {
    Color::from_hex(hex)
}

/// The weight an element's outline is drawn at, in board units.
fn outline_weight(el: &Element) -> f32 {
    if el.kind == Kind::Freedraw {
        el.stroke_width * 1.6
    } else {
        el.stroke_width
    }
}

/// Paint `shape` with its local origin at `origin` (overlay pixels), `scale`
/// pixels to the board unit.
fn paint_shape(ov: &mut Overlay, el: &Element, shape: &Shape, origin: Vector2, scale: f32) {
    let map = |line: &[Vector2]| -> Vec<Vector2> { line.iter().map(|&p| origin + p * scale).collect() };
    if let Some(bg) = el.background {
        ov.no_stroke();
        ov.fill(color(bg));
        for poly in &shape.fills {
            ov.polygon(&map(poly));
        }
        ov.no_fill();
        ov.stroke(color(bg));
        ov.stroke_weight((el.stroke_width * 0.5 * scale).max(0.75));
        for line in &shape.hatch {
            ov.polyline(&map(line));
        }
    }
    ov.no_fill();
    ov.stroke(color(el.stroke));
    ov.stroke_weight((outline_weight(el) * scale).max(0.75));
    for line in &shape.strokes {
        ov.polyline(&map(line));
    }
}

/// Text with its top-left at `origin`.
fn paint_text(ov: &mut Overlay, el: &Element, origin: Vector2, scale: f32) {
    ov.no_stroke();
    ov.fill(color(el.stroke));
    ov.text_size(el.font_size * scale);
    for (i, line) in el.text.split('\n').enumerate() {
        if !line.is_empty() {
            ov.text(origin.x, origin.y + i as f32 * el.font_size * LINE * scale, line);
        }
    }
}

// ---------------------------------------------------------------------------
// Geometry for hit tests and bindings

fn segment_distance(p: Vector2, a: Vector2, b: Vector2) -> f32 {
    let ab = b - a;
    let t = ((p - a).dot(ab) / ab.length_sq().max(1e-12)).clamp(0.0, 1.0);
    p.distance_to(a + ab * t)
}

/// Signed distance from `p` to a box element's or a text's outline,
/// negative inside.
fn outline_distance(el: &Element, p: Vector2) -> f32 {
    let c = Vector2::new(el.x + el.w * 0.5, el.y + el.h * 0.5);
    let (hw, hh) = ((el.w * 0.5).max(1e-3), (el.h * 0.5).max(1e-3));
    let d = p - c;
    match el.kind {
        Kind::Ellipse => {
            let (nx, ny) = (d.x / hw, d.y / hh);
            ((nx * nx + ny * ny).sqrt() - 1.0) * hw.min(hh)
        }
        Kind::Diamond => {
            let corners = [
                Vector2::new(0.0, -hh),
                Vector2::new(hw, 0.0),
                Vector2::new(0.0, hh),
                Vector2::new(-hw, 0.0),
            ];
            let edge = (0..4)
                .map(|i| segment_distance(d, corners[i], corners[(i + 1) % 4]))
                .fold(f32::MAX, f32::min);
            if d.x.abs() / hw + d.y.abs() / hh <= 1.0 {
                -edge
            } else {
                edge
            }
        }
        _ => {
            let q = Vector2::new(d.x.abs() - hw, d.y.abs() - hh);
            Vector2::new(q.x.max(0.0), q.y.max(0.0)).length() + q.x.max(q.y).min(0.0)
        }
    }
}

/// Where the ray from a shape's centre towards `toward` leaves its outline,
/// `GAP` further on.
fn boundary_point(el: &Element, toward: Vector2) -> Vector2 {
    let c = el.center();
    let v = toward - c;
    let len = v.length();
    if len < 1e-4 {
        return c;
    }
    let d = v * (1.0 / len);
    let (hw, hh) = ((el.w * 0.5).max(1e-3), (el.h * 0.5).max(1e-3));
    let t = match el.kind {
        Kind::Ellipse => 1.0 / ((d.x / hw).powi(2) + (d.y / hh).powi(2)).sqrt(),
        Kind::Diamond => 1.0 / (d.x.abs() / hw + d.y.abs() / hh),
        _ => (hw / d.x.abs().max(1e-6)).min(hh / d.y.abs().max(1e-6)),
    };
    c + d * (t + GAP)
}

// ---------------------------------------------------------------------------
// Files

fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\n', "\\n").replace('\t', "\\t")
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some(other) => out.push(other),
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn opt_id(v: Option<u64>) -> String {
    v.map_or("-".into(), |v| v.to_string())
}

/// One line per element, tab-separated. Rust prints an `f32` as the shortest
/// text that reads back to the same bits, so a save and load is exact.
fn save_text(elements: &[Element]) -> String {
    let mut out = String::from("threers-board 1\n");
    for e in elements.iter().filter(|e| !e.deleted) {
        let points: Vec<String> = e.points.iter().map(|p| format!("{},{}", p.x, p.y)).collect();
        out += &format!(
            "{}\t{}\t{}\t{}\t{}\t{}\t{:06x}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
            e.id,
            e.kind.name(),
            e.x,
            e.y,
            e.w,
            e.h,
            e.stroke,
            e.background.map_or("-".into(), |b| format!("{b:06x}")),
            e.fill.name(),
            e.stroke_width,
            e.roughness,
            e.seed,
            e.version,
            opt_id(e.start_bind),
            opt_id(e.end_bind),
            opt_id(e.container),
            e.font_size,
            points.join(";"),
            escape(&e.text),
        );
    }
    out
}

fn load_text(text: &str) -> Result<Vec<Element>, String> {
    let mut lines = text.lines();
    if lines.next() != Some("threers-board 1") {
        return Err("not a threers board".into());
    }
    let f = |s: &str| s.parse::<f32>().map_err(|e| format!("{s:?}: {e}"));
    let id = |s: &str| -> Result<Option<u64>, String> {
        if s == "-" {
            Ok(None)
        } else {
            s.parse().map(Some).map_err(|e| format!("{s:?}: {e}"))
        }
    };
    let hex = |s: &str| u32::from_str_radix(s, 16).map_err(|e| format!("{s:?}: {e}"));
    let mut out = Vec::new();
    for (n, line) in lines.enumerate().filter(|(_, l)| !l.is_empty()) {
        let c: Vec<&str> = line.split('\t').collect();
        if c.len() != 19 {
            return Err(format!("line {}: {} fields, not 19", n + 2, c.len()));
        }
        let mut points = Vec::new();
        for pair in c[17].split(';').filter(|s| !s.is_empty()) {
            let (x, y) = pair.split_once(',').ok_or(format!("point {pair:?}"))?;
            points.push(Vector2::new(f(x)?, f(y)?));
        }
        let kind = Kind::parse(c[1]).ok_or(format!("kind {:?}", c[1]))?;
        if kind.is_path() && points.len() < 2 {
            return Err(format!("line {}: a {} needs two points", n + 2, c[1]));
        }
        out.push(Element {
            id: c[0].parse().map_err(|e| format!("id: {e}"))?,
            kind,
            x: f(c[2])?,
            y: f(c[3])?,
            w: f(c[4])?,
            h: f(c[5])?,
            stroke: hex(c[6])?,
            background: if c[7] == "-" { None } else { Some(hex(c[7])?) },
            fill: Fill::parse(c[8]).ok_or(format!("fill {:?}", c[8]))?,
            stroke_width: f(c[9])?,
            roughness: f(c[10])?,
            seed: c[11].parse().map_err(|e| format!("seed: {e}"))?,
            version: c[12].parse().map_err(|e| format!("version: {e}"))?,
            deleted: false,
            start_bind: id(c[13])?,
            end_bind: id(c[14])?,
            container: id(c[15])?,
            font_size: f(c[16])?,
            points,
            text: unescape(c[18]),
        });
    }
    Ok(out)
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in bytes {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xedb8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

/// `png` with an uncompressed `iTXt` chunk (UTF-8, unlike `tEXt`) after its
/// header.
fn png_with_text(png: &[u8], key: &str, text: &str) -> Vec<u8> {
    let mut chunk = b"iTXt".to_vec();
    chunk.extend_from_slice(key.as_bytes());
    // keyword terminator, not compressed, method, empty language and translation
    chunk.extend_from_slice(&[0, 0, 0, 0, 0]);
    chunk.extend_from_slice(text.as_bytes());
    let ihdr_end = 8 + 8 + 13 + 4;
    let mut out = png[..ihdr_end].to_vec();
    out.extend_from_slice(&((chunk.len() - 4) as u32).to_be_bytes());
    out.extend_from_slice(&chunk);
    out.extend_from_slice(&crc32(&chunk).to_be_bytes());
    out.extend_from_slice(&png[ihdr_end..]);
    out
}

/// The text of the `iTXt` chunk under `key`, if the PNG has one.
fn png_text(png: &[u8], key: &str) -> Option<String> {
    let mut at = 8;
    while at + 12 <= png.len() {
        let len = u32::from_be_bytes(png[at..at + 4].try_into().ok()?) as usize;
        let kind = &png[at + 4..at + 8];
        let data = png.get(at + 8..at + 8 + len)?;
        if kind == b"iTXt" && data.starts_with(key.as_bytes()) && data.get(key.len()) == Some(&0) {
            let rest = &data[key.len() + 1..];
            // compression flag and method, then two NUL-terminated strings
            if rest.first() != Some(&0) {
                return None;
            }
            let mut fields = rest[2..].splitn(3, |&b| b == 0);
            let (_lang, _translated, body) = (fields.next()?, fields.next()?, fields.next()?);
            return String::from_utf8(body.to_vec()).ok();
        }
        at += 12 + len;
    }
    None
}

/// A board file's elements, or an exported PNG's.
fn load_bytes(name: &str, bytes: &[u8]) -> Result<Vec<Element>, String> {
    let text = if bytes.starts_with(b"\x89PNG") || name.to_lowercase().ends_with(".png") {
        png_text(bytes, PNG_KEY).ok_or("this PNG carries no board")?
    } else {
        String::from_utf8(bytes.to_vec()).map_err(|e| e.to_string())?
    };
    load_text(&text)
}

// ---------------------------------------------------------------------------
// The app

#[derive(Clone, Copy)]
struct View {
    /// The board point at the window's top-left corner.
    scroll: Vector2,
    zoom: f32,
    /// Physical pixels per logical pixel.
    sf: f32,
}

impl View {
    fn scale(&self) -> f32 {
        self.zoom * self.sf
    }

    fn to_screen(&self, p: Vector2) -> Vector2 {
        (p - self.scroll) * self.scale()
    }

    fn to_board(&self, p: Vector2) -> Vector2 {
        self.scroll + p * (1.0 / self.scale())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Handle {
    /// Top-left, top-right, bottom-right, bottom-left.
    Corner(usize),
    Start,
    End,
}

enum Drag {
    None,
    Create { id: u64, origin: Vector2 },
    Move { start: Vector2, originals: Vec<(u64, Vector2)> },
    Resize { handle: Handle, grab: Vector2, original: Element },
    Select { start: Vector2, now: Vector2, before: Vec<u64> },
    Pan { start: Vector2, scroll: Vector2 },
}

struct Editing {
    id: u64,
    /// A byte offset into the text.
    caret: usize,
}

/// An element painted once at one zoom.
struct Raster {
    key: u64,
    scale: f32,
    /// Where the canvas's top-left is, in the element's own coordinates.
    lo: Vector2,
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

#[derive(Clone, Copy, PartialEq)]
enum UiAction {
    Tool(Tool),
    Stroke(u32),
    Background(Option<u32>),
    Fill(Fill),
    Width(f32),
    Rough(f32),
}

struct UiItem {
    rect: [f32; 4],
    action: UiAction,
}

struct UiLayout {
    items: Vec<UiItem>,
    panels: Vec<[f32; 4]>,
    labels: Vec<(f32, f32, &'static str)>,
}

fn inside(rect: [f32; 4], p: Vector2) -> bool {
    p.x >= rect[0] && p.y >= rect[1] && p.x < rect[0] + rect[2] && p.y < rect[1] + rect[3]
}

struct App {
    elements: Vec<Element>,
    next_id: u64,
    seeds: Rng,
    style: Style,
    tool: Tool,
    /// Top-level elements: never a shape's label, which goes with its shape.
    selected: Vec<u64>,
    view: View,
    size: (u32, u32),
    /// Overlay pixels.
    pointer: Vector2,
    drag: Drag,
    editing: Option<Editing>,
    undo: Vec<Vec<Element>>,
    redo: Vec<Vec<Element>>,
    /// The board as the last finished gesture left it.
    committed: Vec<Element>,
    shapes: HashMap<u64, (u64, Shape)>,
    rasters: HashMap<u64, Raster>,
    /// For measuring text without a frame.
    measure: Overlay,
    /// The board file's name; an export is named after it.
    name: String,
    /// Files saved or exported, for the host to write or offer for download.
    outbox: Vec<(String, Vec<u8>)>,
    /// A message and when it was said, in [`now`](Self::now)'s seconds.
    status: Option<(String, f32)>,
    /// Seconds, as the host counts them (no clock in a browser's wasm).
    now: f32,
    /// Bumped whenever the board changes, for a host that autosaves.
    generation: u64,
    centred: bool,
}

impl App {
    fn new(name: &str, seed: u64) -> App {
        App {
            elements: Vec::new(),
            next_id: 1,
            seeds: Rng::new(seed),
            style: Style {
                stroke: INK,
                background: None,
                fill: Fill::Hachure,
                width: 2.0,
                roughness: 1.0,
                font_size: 20.0,
            },
            tool: Tool::Select,
            selected: Vec::new(),
            view: View {
                scroll: Vector2::new(0.0, 0.0),
                zoom: 1.0,
                sf: 1.0,
            },
            size: (960, 720),
            pointer: Vector2::new(0.0, 0.0),
            drag: Drag::None,
            editing: None,
            undo: Vec::new(),
            redo: Vec::new(),
            committed: Vec::new(),
            shapes: HashMap::new(),
            rasters: HashMap::new(),
            measure: Overlay::new(4, 4),
            name: name.to_string(),
            outbox: Vec::new(),
            status: None,
            now: 0.0,
            generation: 0,
            centred: false,
        }
    }

    fn set_elements(&mut self, elements: Vec<Element>) {
        self.next_id = elements.iter().map(|e| e.id + 1).max().unwrap_or(1);
        self.elements = elements;
        self.selected.clear();
        self.layout();
        self.committed = self.elements.clone();
        self.undo.clear();
        self.redo.clear();
        self.generation += 1;
    }

    fn say(&mut self, message: String) {
        self.status = Some((message, self.now));
    }

    /// How long until the board looks different with no input: the caret's
    /// blink, a message going away.
    fn redraw_after(&self) -> Option<f32> {
        if self.editing.is_some() {
            return Some(0.5);
        }
        let (_, at) = self.status.as_ref()?;
        let left = 3.0 - (self.now - at);
        (left > 0.0).then_some(left + 0.05)
    }

    // -- the list ----------------------------------------------------------

    fn index(&self, id: u64) -> Option<usize> {
        self.elements.iter().position(|e| e.id == id && !e.deleted)
    }

    fn get(&self, id: u64) -> Option<&Element> {
        self.index(id).map(|i| &self.elements[i])
    }

    fn get_mut(&mut self, id: u64) -> Option<&mut Element> {
        self.index(id).map(|i| &mut self.elements[i])
    }

    fn label_of(&self, container: u64) -> Option<u64> {
        self.elements
            .iter()
            .find(|e| !e.deleted && e.container == Some(container))
            .map(|e| e.id)
    }

    fn new_element(&mut self, kind: Kind, at: Vector2) -> Element {
        let id = self.next_id;
        self.next_id += 1;
        Element {
            id,
            kind,
            x: at.x,
            y: at.y,
            w: 0.0,
            h: 0.0,
            points: if kind.is_path() {
                vec![Vector2::new(0.0, 0.0); if kind == Kind::Freedraw { 1 } else { 2 }]
            } else {
                Vec::new()
            },
            stroke: self.style.stroke,
            background: self.style.background,
            fill: self.style.fill,
            stroke_width: self.style.width,
            roughness: self.style.roughness,
            seed: self.seeds.next_u64(),
            version: 1,
            deleted: false,
            start_bind: None,
            end_bind: None,
            container: None,
            text: String::new(),
            font_size: self.style.font_size,
        }
    }

    fn add(&mut self, el: Element) -> u64 {
        let id = el.id;
        self.elements.push(el);
        id
    }

    /// The selection plus the labels that go with it, for operations on the
    /// list itself.
    fn selection_with_labels(&self) -> Vec<u64> {
        let mut ids = self.selected.clone();
        ids.extend(self.selected.iter().filter_map(|&id| self.label_of(id)));
        ids
    }

    // -- layout and history ------------------------------------------------

    /// Re-derive what follows from something else: text sizes, labels'
    /// positions, attached arrows' ends. Bumps the version of what moved.
    fn layout(&mut self) {
        let live = |els: &[Element], id: Option<u64>| {
            id.and_then(|id| els.iter().find(|e| e.id == id && !e.deleted).cloned())
        };
        for i in 0..self.elements.len() {
            if self.elements[i].deleted {
                continue;
            }
            let el = self.elements[i].clone();
            let mut next = el.clone();
            if el.kind == Kind::Text {
                self.measure.text_size(el.font_size);
                let lines: Vec<&str> = el.text.split('\n').collect();
                let w = lines
                    .iter()
                    .map(|l| if l.is_empty() { 0.0 } else { self.measure.measure_line(l).0 })
                    .fold(0.0, f32::max);
                next.w = w.max(1.0);
                next.h = lines.len() as f32 * el.font_size * LINE;
                match live(&self.elements, el.container) {
                    Some(c) => {
                        let centre = c.center();
                        next.x = centre.x - next.w * 0.5;
                        next.y = centre.y - next.h * 0.5;
                    }
                    None if el.container.is_some() => next.deleted = true,
                    None => {}
                }
            }
            if el.kind == Kind::Arrow {
                let (a, b) = (live(&self.elements, el.start_bind), live(&self.elements, el.end_bind));
                next.start_bind = a.as_ref().map(|e| e.id);
                next.end_bind = b.as_ref().map(|e| e.id);
                if el.start_bind.is_some() && el.start_bind == el.end_bind {
                    next.end_bind = None;
                }
                let (mut s, mut e) = (el.start(), el.end());
                let toward_start = b.as_ref().map_or(e, |b| b.center());
                let toward_end = a.as_ref().map_or(s, |a| a.center());
                if let Some(a) = &a {
                    s = boundary_point(a, toward_start);
                }
                if let Some(b) = &b.filter(|_| next.end_bind.is_some()) {
                    e = boundary_point(b, toward_end);
                }
                next.x = s.x;
                next.y = s.y;
                next.points = vec![Vector2::new(0.0, 0.0), e - s];
            }
            if next != el {
                next.version += 1;
                self.elements[i] = next;
            }
        }
    }

    /// Close a gesture: one undo step, if it changed anything.
    fn commit(&mut self) {
        self.layout();
        if self.elements != self.committed {
            self.undo
                .push(std::mem::replace(&mut self.committed, self.elements.clone()));
            if self.undo.len() > 200 {
                self.undo.remove(0);
            }
            self.redo.clear();
            self.generation += 1;
        }
    }

    fn step_history(&mut self, back: bool) {
        self.finish_editing();
        let (from, to) = if back {
            (&mut self.undo, &mut self.redo)
        } else {
            (&mut self.redo, &mut self.undo)
        };
        if let Some(state) = from.pop() {
            to.push(std::mem::replace(&mut self.elements, state));
            self.committed = self.elements.clone();
            self.generation += 1;
            let live: Vec<u64> = self.selected.iter().copied().filter(|&id| self.get(id).is_some()).collect();
            self.selected = live;
        }
    }

    // -- hit testing -------------------------------------------------------

    fn tolerance(&self) -> f32 {
        6.0 / self.view.zoom
    }

    fn hits(&self, el: &Element, p: Vector2) -> bool {
        let tol = self.tolerance();
        match el.kind {
            k if k.is_box() => {
                let d = outline_distance(el, p);
                let solid = el.background.is_some() || self.label_of(el.id).is_some();
                if solid {
                    d < tol
                } else {
                    d.abs() < tol + el.stroke_width
                }
            }
            Kind::Text => outline_distance(el, p) < tol,
            _ => {
                let o = el.origin();
                el.points
                    .windows(2)
                    .map(|w| segment_distance(p, o + w[0], o + w[1]))
                    .fold(f32::MAX, f32::min)
                    < tol + outline_weight(el)
            }
        }
    }

    /// The topmost element under `p`; a label answers for its shape.
    fn element_at(&self, p: Vector2) -> Option<u64> {
        for el in self.elements.iter().rev().filter(|e| !e.deleted) {
            if let Some(c) = el.container {
                if outline_distance(el, p) < 0.0 {
                    return Some(c);
                }
            } else if self.hits(el, p) {
                return Some(el.id);
            }
        }
        None
    }

    /// The shape an arrow's end at `p` would attach to.
    fn bind_target(&self, p: Vector2, except: u64) -> Option<u64> {
        let reach = 10.0 / self.view.zoom;
        self.elements
            .iter()
            .rev()
            .filter(|e| !e.deleted && e.id != except && e.container.is_none())
            .filter(|e| e.kind.is_box() || e.kind == Kind::Text)
            .find(|e| outline_distance(e, p) < reach)
            .map(|e| e.id)
    }

    fn handles(&self, el: &Element) -> Vec<(Handle, Vector2)> {
        match el.kind {
            Kind::Arrow | Kind::Line => vec![(Handle::Start, el.start()), (Handle::End, el.end())],
            Kind::Text => Vec::new(),
            _ => {
                let (lo, hi) = el.bounds();
                let pad = 4.0 / self.view.zoom;
                vec![
                    (Handle::Corner(0), Vector2::new(lo.x - pad, lo.y - pad)),
                    (Handle::Corner(1), Vector2::new(hi.x + pad, lo.y - pad)),
                    (Handle::Corner(2), Vector2::new(hi.x + pad, hi.y + pad)),
                    (Handle::Corner(3), Vector2::new(lo.x - pad, hi.y + pad)),
                ]
            }
        }
    }

    fn handle_at(&self, screen: Vector2) -> Option<(Handle, Vector2)> {
        let [id] = self.selected[..] else { return None };
        let el = self.get(id)?;
        self.handles(el)
            .into_iter()
            .find(|(_, at)| self.view.to_screen(*at).distance_to(screen) < 8.0 * self.view.sf)
    }

    // -- input -------------------------------------------------------------

    fn event(&mut self, event: &Input) {
        match event {
            Input::Press { x, y, clicks, mods } => self.press(Vector2::new(*x, *y), *clicks, *mods),
            Input::Move { x, y } => self.drag_to(Vector2::new(*x, *y)),
            Input::Release { x, y } => self.release(Vector2::new(*x, *y)),
            Input::Key { key, text, mods } => self.key(key, text.as_deref(), *mods),
            Input::Wheel { dx, dy } => {
                let s = self.view.scale();
                self.view.scroll = self.view.scroll + Vector2::new(*dx, *dy) * (1.0 / s);
            }
            Input::Pinch { scale, x, y } => self.zoom_at(Vector2::new(*x, *y), *scale),
        }
        self.layout();
    }

    fn zoom_at(&mut self, screen: Vector2, factor: f32) {
        let fixed = self.view.to_board(screen);
        self.view.zoom = (self.view.zoom * factor).clamp(0.1, 8.0);
        self.view.scroll = fixed - screen * (1.0 / self.view.scale());
    }

    fn press(&mut self, screen: Vector2, clicks: u32, mods: Mods) {
        self.pointer = screen;
        let p = self.view.to_board(screen);
        if let Some(edit) = &self.editing {
            let editing_here = self.get(edit.id).is_some_and(|e| outline_distance(e, p) < 0.0);
            if editing_here {
                return;
            }
            self.finish_editing();
        }
        if let Some(action) = self.ui_layout().items.iter().find(|i| inside(i.rect, screen)).map(|i| i.action) {
            self.apply(action);
            return;
        }
        if self.ui_layout().panels.iter().any(|&r| inside(r, screen)) {
            return;
        }
        match self.tool {
            Tool::Hand => {
                self.drag = Drag::Pan {
                    start: screen,
                    scroll: self.view.scroll,
                }
            }
            Tool::Select => self.press_select(screen, p, clicks, mods),
            Tool::Text => {
                self.tool = Tool::Select;
                self.start_text(p, None);
            }
            tool => {
                let kind = tool.creates().unwrap();
                let mut el = self.new_element(kind, p);
                if kind == Kind::Arrow {
                    el.start_bind = self.bind_target(p, 0);
                }
                if kind == Kind::Line || kind == Kind::Arrow || kind == Kind::Freedraw {
                    el.background = None;
                }
                let id = self.add(el);
                self.selected = vec![id];
                self.drag = Drag::Create { id, origin: p };
            }
        }
    }

    fn press_select(&mut self, screen: Vector2, p: Vector2, clicks: u32, mods: Mods) {
        if clicks >= 2 {
            match self.element_at(p).and_then(|id| self.get(id).cloned()) {
                Some(el) if el.kind == Kind::Text => {
                    let caret = el.text.len();
                    self.editing = Some(Editing { id: el.id, caret });
                }
                Some(el) if el.kind.is_box() => self.edit_label(el.id),
                Some(_) => {}
                None => self.start_text(p, None),
            }
            return;
        }
        if let Some((handle, at)) = self.handle_at(screen) {
            let original = self.get(self.selected[0]).unwrap().clone();
            self.drag = Drag::Resize {
                handle,
                grab: at - p,
                original,
            };
            return;
        }
        match self.element_at(p) {
            Some(id) => {
                if mods.shift {
                    if let Some(i) = self.selected.iter().position(|&s| s == id) {
                        self.selected.remove(i);
                        return;
                    }
                    self.selected.push(id);
                } else if !self.selected.contains(&id) {
                    self.selected = vec![id];
                }
                // An arrow dragged without what it is attached to comes loose.
                let selected = self.selected.clone();
                for &id in &selected {
                    if let Some(el) = self.get_mut(id) {
                        if el.start_bind.is_some_and(|b| !selected.contains(&b)) {
                            el.start_bind = None;
                        }
                        if el.end_bind.is_some_and(|b| !selected.contains(&b)) {
                            el.end_bind = None;
                        }
                    }
                }
                let originals = self
                    .selected
                    .iter()
                    .filter_map(|&id| self.get(id).map(|e| (id, e.origin())))
                    .collect();
                self.drag = Drag::Move { start: p, originals };
            }
            None => {
                let before = if mods.shift { self.selected.clone() } else { Vec::new() };
                self.selected = before.clone();
                self.drag = Drag::Select { start: p, now: p, before };
            }
        }
    }

    fn drag_to(&mut self, screen: Vector2) {
        self.pointer = screen;
        let p = self.view.to_board(screen);
        let zoom = self.view.zoom;
        match std::mem::replace(&mut self.drag, Drag::None) {
            Drag::None => {}
            Drag::Create { id, origin } => {
                if let Some(el) = self.get_mut(id) {
                    match el.kind {
                        Kind::Arrow | Kind::Line => el.points[1] = p - origin,
                        Kind::Freedraw => {
                            let local = p - origin;
                            if local.distance_to(*el.points.last().unwrap()) > 1.5 / zoom {
                                el.points.push(local);
                            }
                        }
                        _ => {
                            el.x = origin.x.min(p.x);
                            el.y = origin.y.min(p.y);
                            el.w = (p.x - origin.x).abs();
                            el.h = (p.y - origin.y).abs();
                        }
                    }
                    el.version += 1;
                }
                self.drag = Drag::Create { id, origin };
            }
            Drag::Move { start, originals } => {
                let d = p - start;
                for &(id, o) in &originals {
                    if let Some(el) = self.get_mut(id) {
                        el.x = o.x + d.x;
                        el.y = o.y + d.y;
                        el.version += 1;
                    }
                }
                self.drag = Drag::Move { start, originals };
            }
            Drag::Resize { handle, grab, original } => {
                let target = p + grab;
                if let Some(el) = self.get_mut(original.id) {
                    resize(el, &original, handle, target, 4.0 / zoom);
                }
                self.drag = Drag::Resize { handle, grab, original };
            }
            Drag::Select { start, before, .. } => {
                let (lo, hi) = (
                    Vector2::new(start.x.min(p.x), start.y.min(p.y)),
                    Vector2::new(start.x.max(p.x), start.y.max(p.y)),
                );
                let mut selected = before.clone();
                for el in self.elements.iter().filter(|e| !e.deleted && e.container.is_none()) {
                    let (a, b) = el.bounds();
                    if a.x >= lo.x && a.y >= lo.y && b.x <= hi.x && b.y <= hi.y && !selected.contains(&el.id) {
                        selected.push(el.id);
                    }
                }
                self.selected = selected;
                self.drag = Drag::Select { start, now: p, before };
            }
            Drag::Pan { start, scroll } => {
                self.view.scroll = scroll - (screen - start) * (1.0 / self.view.scale());
                self.drag = Drag::Pan { start, scroll };
            }
        }
    }

    fn release(&mut self, screen: Vector2) {
        self.drag_to(screen);
        let p = self.view.to_board(screen);
        match std::mem::replace(&mut self.drag, Drag::None) {
            Drag::Create { id, .. } => {
                let Some(el) = self.get(id).cloned() else { return };
                let tiny = match el.kind {
                    Kind::Arrow | Kind::Line => el.points[1].length() < 3.0,
                    Kind::Freedraw => el.points.len() < 2,
                    _ => el.w < 3.0 && el.h < 3.0,
                };
                if tiny {
                    // Never committed, so it goes without a trace.
                    self.elements.retain(|e| e.id != id);
                    self.selected.clear();
                    return;
                }
                if el.kind == Kind::Arrow {
                    let end = self.bind_target(p, id);
                    self.get_mut(id).unwrap().end_bind = end;
                }
                if el.kind != Kind::Freedraw {
                    self.tool = Tool::Select;
                }
                self.commit();
            }
            Drag::Resize { handle, original, .. } => {
                if original.kind == Kind::Arrow && matches!(handle, Handle::Start | Handle::End) {
                    let bind = self.bind_target(p, original.id);
                    let el = self.get_mut(original.id).unwrap();
                    if handle == Handle::Start {
                        el.start_bind = bind;
                    } else {
                        el.end_bind = bind;
                    }
                }
                self.commit();
            }
            Drag::Move { .. } => self.commit(),
            _ => {}
        }
    }

    fn key(&mut self, key: &str, text: Option<&str>, mods: Mods) {
        let cmd = mods.meta || mods.control;
        if self.editing.is_some() {
            self.edit_key(key, text, cmd);
            return;
        }
        let k = key.to_lowercase();
        if cmd {
            match k.as_str() {
                "z" if mods.shift => self.step_history(false),
                "z" => self.step_history(true),
                "y" => self.step_history(false),
                "s" => self.save(),
                "e" => self.export(),
                "a" => {
                    self.selected = self
                        .elements
                        .iter()
                        .filter(|e| !e.deleted && e.container.is_none())
                        .map(|e| e.id)
                        .collect();
                }
                "d" => self.duplicate(),
                "0" => self.zoom_at(self.centre(), 1.0 / self.view.zoom),
                "=" | "+" => self.zoom_at(self.centre(), 1.25),
                "-" => self.zoom_at(self.centre(), 0.8),
                _ => {}
            }
            return;
        }
        match key {
            "Backspace" | "Delete" => {
                for id in self.selection_with_labels() {
                    if let Some(el) = self.get_mut(id) {
                        el.deleted = true;
                        el.version += 1;
                    }
                }
                self.selected.clear();
                self.commit();
            }
            "Escape" => {
                self.selected.clear();
                self.tool = Tool::Select;
            }
            "Enter" => {
                if let [id] = self.selected[..] {
                    match self.get(id).map(|e| e.kind) {
                        Some(Kind::Text) => {
                            let caret = self.get(id).unwrap().text.len();
                            self.editing = Some(Editing { id, caret });
                        }
                        Some(k) if k.is_box() => self.edit_label(id),
                        _ => {}
                    }
                }
            }
            "ArrowLeft" | "ArrowRight" | "ArrowUp" | "ArrowDown" => {
                let step = if mods.shift { 10.0 } else { 1.0 };
                let d = match key {
                    "ArrowLeft" => Vector2::new(-step, 0.0),
                    "ArrowRight" => Vector2::new(step, 0.0),
                    "ArrowUp" => Vector2::new(0.0, -step),
                    _ => Vector2::new(0.0, step),
                };
                for id in self.selected.clone() {
                    let el = self.get_mut(id).unwrap();
                    el.x += d.x;
                    el.y += d.y;
                    el.version += 1;
                }
                self.commit();
            }
            "[" | "]" => {
                let moving = self.selection_with_labels();
                let (mut picked, rest): (Vec<Element>, Vec<Element>) =
                    self.elements.drain(..).partition(|e| moving.contains(&e.id));
                self.elements = if key == "]" {
                    let mut all = rest;
                    all.append(&mut picked);
                    all
                } else {
                    picked.extend(rest);
                    picked
                };
                self.commit();
            }
            _ => {
                let index = k.parse::<usize>().ok().filter(|n| (1..=TOOLS.len()).contains(n));
                let tool = index
                    .map(|n| TOOLS[n - 1].0)
                    .or_else(|| TOOLS.iter().find(|(_, letter)| *letter == k).map(|(t, _)| *t));
                if let Some(tool) = tool {
                    self.tool = tool;
                    if tool != Tool::Select {
                        self.selected.clear();
                    }
                }
            }
        }
    }

    fn centre(&self) -> Vector2 {
        Vector2::new(self.size.0 as f32 * 0.5, self.size.1 as f32 * 0.5)
    }

    fn duplicate(&mut self) {
        let ids = self.selection_with_labels();
        let mut map = HashMap::new();
        for &id in &ids {
            map.insert(id, self.next_id);
            self.next_id += 1;
        }
        let offset = 16.0;
        let originals: Vec<Element> = ids.iter().filter_map(|&id| self.get(id).cloned()).collect();
        let copies: Vec<Element> = originals
            .into_iter()
            .map(|mut e| {
                e.id = map[&e.id];
                e.seed = self.seeds.next_u64();
                e.version = 1;
                e.x += offset;
                e.y += offset;
                e.container = e.container.and_then(|c| map.get(&c).copied());
                e.start_bind = e.start_bind.and_then(|c| map.get(&c).copied());
                e.end_bind = e.end_bind.and_then(|c| map.get(&c).copied());
                e
            })
            .collect();
        self.selected = copies.iter().filter(|e| e.container.is_none()).map(|e| e.id).collect();
        self.elements.extend(copies);
        self.commit();
    }

    // -- text --------------------------------------------------------------

    fn start_text(&mut self, at: Vector2, container: Option<u64>) {
        let mut el = self.new_element(Kind::Text, at - Vector2::new(0.0, self.style.font_size * LINE * 0.5));
        el.container = container;
        el.background = None;
        if let Some(c) = container.and_then(|c| self.get(c)) {
            el.stroke = c.stroke;
        }
        let id = self.add(el);
        self.selected = vec![container.unwrap_or(id)];
        self.editing = Some(Editing { id, caret: 0 });
    }

    fn edit_label(&mut self, container: u64) {
        match self.label_of(container) {
            Some(id) => {
                let caret = self.get(id).unwrap().text.len();
                self.editing = Some(Editing { id, caret });
            }
            None => {
                let centre = self.get(container).unwrap().center();
                self.start_text(centre, Some(container));
            }
        }
    }

    fn edit_key(&mut self, key: &str, typed: Option<&str>, cmd: bool) {
        let Some(Editing { id, mut caret }) = self.editing.take() else { return };
        let Some(el) = self.get_mut(id) else { return };
        let text = &mut el.text;
        let prev = |t: &str, at: usize| t[..at].char_indices().last().map_or(0, |(i, _)| i);
        let next = |t: &str, at: usize| t[at..].chars().next().map_or(at, |c| at + c.len_utf8());
        let mut done = false;
        match key {
            "Escape" => done = true,
            "Enter" if cmd => done = true,
            "Enter" => {
                text.insert(caret, '\n');
                caret += 1;
            }
            "Backspace" if caret > 0 => {
                let p = prev(text, caret);
                text.replace_range(p..caret, "");
                caret = p;
            }
            "Delete" if caret < text.len() => {
                let n = next(text, caret);
                text.replace_range(caret..n, "");
            }
            "ArrowLeft" => caret = prev(text, caret),
            "ArrowRight" => caret = next(text, caret),
            _ if !cmd => {
                if let Some(t) = typed {
                    let clean: String = t.chars().filter(|c| !c.is_control()).collect();
                    text.insert_str(caret, &clean);
                    caret += clean.len();
                }
            }
            _ => {}
        }
        el.version += 1;
        self.editing = Some(Editing { id, caret });
        if done {
            self.finish_editing();
        }
    }

    fn finish_editing(&mut self) {
        let Some(Editing { id, .. }) = self.editing.take() else { return };
        if let Some(el) = self.get_mut(id) {
            if el.text.trim().is_empty() {
                el.deleted = true;
                el.version += 1;
            }
        }
        self.commit();
    }

    // -- the panel ---------------------------------------------------------

    /// What the panel shows: the first selected element's style, or the one
    /// new elements get.
    fn current(&self) -> Style {
        let mut s = self.style;
        if let Some(el) = self.selected.first().and_then(|&id| self.get(id)) {
            s.stroke = el.stroke;
            s.background = el.background;
            s.fill = el.fill;
            s.width = el.stroke_width;
            s.roughness = el.roughness;
        }
        s
    }

    fn active(&self, action: UiAction) -> bool {
        let s = self.current();
        match action {
            UiAction::Tool(t) => t == self.tool,
            UiAction::Stroke(c) => s.stroke == c,
            UiAction::Background(b) => s.background == b,
            UiAction::Fill(f) => s.fill == f,
            UiAction::Width(w) => s.width == w,
            UiAction::Rough(r) => s.roughness == r,
        }
    }

    fn apply(&mut self, action: UiAction) {
        if let UiAction::Tool(t) = action {
            self.tool = t;
            if t != Tool::Select {
                self.selected.clear();
            }
            return;
        }
        match action {
            UiAction::Stroke(c) => self.style.stroke = c,
            UiAction::Background(b) => self.style.background = b,
            UiAction::Fill(f) => self.style.fill = f,
            UiAction::Width(w) => self.style.width = w,
            UiAction::Rough(r) => self.style.roughness = r,
            UiAction::Tool(_) => unreachable!(),
        }
        let ids = if matches!(action, UiAction::Stroke(_)) {
            self.selection_with_labels()
        } else {
            self.selected.clone()
        };
        for id in ids {
            let el = self.get_mut(id).unwrap();
            match action {
                UiAction::Stroke(c) => el.stroke = c,
                UiAction::Background(b) if el.kind.is_box() => el.background = b,
                UiAction::Fill(f) => el.fill = f,
                UiAction::Width(w) => el.stroke_width = w,
                UiAction::Rough(r) => el.roughness = r,
                _ => {}
            }
            el.version += 1;
        }
        self.commit();
    }

    fn ui_layout(&self) -> UiLayout {
        let u = self.view.sf;
        let (button, gap, pad) = (36.0 * u, 4.0 * u, 6.0 * u);
        let n = TOOLS.len() as f32;
        let bar_w = n * button + (n - 1.0) * gap + 2.0 * pad;
        let bar = [(self.size.0 as f32 - bar_w) * 0.5, 12.0 * u, bar_w, button + 2.0 * pad];
        let mut items: Vec<UiItem> = TOOLS
            .iter()
            .enumerate()
            .map(|(i, (tool, _))| UiItem {
                rect: [bar[0] + pad + i as f32 * (button + gap), bar[1] + pad, button, button],
                action: UiAction::Tool(*tool),
            })
            .collect();

        let (swatch, sgap, inset) = (26.0 * u, 6.0 * u, 12.0 * u);
        let panel_w = 2.0 * inset + 5.0 * swatch + 4.0 * sgap;
        let (px, mut y) = (12.0 * u, bar[1] + bar[3] + 12.0 * u);
        let top = y;
        y += inset;
        let mut labels = Vec::new();
        let rows: [(&str, Vec<UiAction>); 5] = [
            ("Stroke", STROKES.iter().map(|&c| UiAction::Stroke(c)).collect()),
            ("Background", BACKGROUNDS.iter().map(|&b| UiAction::Background(b)).collect()),
            ("Fill", FILLS.iter().map(|&f| UiAction::Fill(f)).collect()),
            ("Stroke width", WIDTHS.iter().map(|&w| UiAction::Width(w)).collect()),
            ("Roughness", ROUGHNESS.iter().map(|&r| UiAction::Rough(r)).collect()),
        ];
        for (label, actions) in rows {
            labels.push((px + inset, y, label));
            y += 18.0 * u;
            for (i, action) in actions.into_iter().enumerate() {
                items.push(UiItem {
                    rect: [px + inset + i as f32 * (swatch + sgap), y, swatch, swatch],
                    action,
                });
            }
            y += swatch + 12.0 * u;
        }
        let panel = [px, top, panel_w, y - top];
        UiLayout {
            items,
            panels: vec![bar, panel],
            labels,
        }
    }

    // -- files -------------------------------------------------------------

    fn save(&mut self) {
        let text = save_text(&self.elements);
        self.outbox.push((self.name.clone(), text.into_bytes()));
    }

    fn export(&mut self) {
        let stem = self.name.rsplit_once('.').map_or(self.name.as_str(), |(stem, _)| stem);
        let name = format!("{stem}.png");
        match self.render_png() {
            None => self.say("nothing to export".into()),
            Some(png) => self.outbox.push((name, png)),
        }
    }

    /// The board at 2x on paper, with the board itself inside.
    fn render_png(&mut self) -> Option<Vec<u8>> {
        let live: Vec<Element> = self.elements.iter().filter(|e| !e.deleted).cloned().collect();
        let mut lo = Vector2::new(f32::MAX, f32::MAX);
        let mut hi = Vector2::new(f32::MIN, f32::MIN);
        let mut widest_text: f32 = 0.0;
        for el in &live {
            let (a, b) = el.bounds();
            lo = Vector2::new(lo.x.min(a.x), lo.y.min(a.y));
            hi = Vector2::new(hi.x.max(b.x), hi.y.max(b.y));
            if el.kind == Kind::Text {
                widest_text = widest_text.max(el.w);
            }
        }
        if live.is_empty() {
            return None;
        }
        let pad = 32.0;
        let mut scale = 2.0f32;
        let span = (hi - lo) + Vector2::new(2.0 * pad, 2.0 * pad);
        scale = scale.min(8192.0 / span.x.max(span.y));
        // The type wraps lines wider than 80% of the canvas: keep it from
        // wrapping by giving the canvas room.
        let width = (span.x * scale).max(widest_text * scale / 0.75).ceil() as u32;
        let height = (span.y * scale).ceil() as u32;
        let mut ov = Overlay::new(width, height);
        ov.no_stroke();
        ov.fill(color(PAPER));
        ov.rect(0.0, 0.0, width as f32, height as f32);
        let corner = lo - Vector2::new(pad, pad);
        for el in &live {
            let origin = (el.origin() - corner) * scale;
            if el.kind == Kind::Text {
                paint_text(&mut ov, el, origin, scale);
            } else {
                let shape = shape_for(&mut self.shapes, el);
                paint_shape(&mut ov, el, shape, origin, scale);
            }
        }
        let png = encode_png(width, height, ov.pixels());
        Some(png_with_text(&png, PNG_KEY, &save_text(&live)))
    }

    // -- drawing -----------------------------------------------------------

    fn centre_on_content(&mut self) {
        let live: Vec<&Element> = self.elements.iter().filter(|e| !e.deleted).collect();
        if live.is_empty() {
            return;
        }
        let mut lo = Vector2::new(f32::MAX, f32::MAX);
        let mut hi = Vector2::new(f32::MIN, f32::MIN);
        for el in live {
            let (a, b) = el.bounds();
            lo = Vector2::new(lo.x.min(a.x), lo.y.min(a.y));
            hi = Vector2::new(hi.x.max(b.x), hi.y.max(b.y));
        }
        // Centred in what the panel leaves.
        let u = self.view.sf;
        let free_lo = Vector2::new(200.0 * u, 70.0 * u);
        let free_hi = Vector2::new(self.size.0 as f32, self.size.1 as f32 - 30.0 * u);
        let mid_screen = (free_lo + free_hi) * 0.5;
        self.view.scroll = (lo + hi) * 0.5 - mid_screen * (1.0 / self.view.scale());
    }

    fn draw(&mut self, ov: &mut Overlay) {
        let u = self.view.sf;
        let (sw, sh) = (self.size.0 as f32, self.size.1 as f32);
        let view = self.view;
        let scale = view.scale();

        // The board.
        let App {
            elements,
            shapes,
            rasters,
            ..
        } = self;
        for el in elements.iter().filter(|e| !e.deleted) {
            let (lo, hi) = el.bounds();
            let margin = (outline_weight(el) + 8.0) * scale;
            let (a, b) = (view.to_screen(lo), view.to_screen(hi));
            if b.x < -margin || b.y < -margin || a.x > sw + margin || a.y > sh + margin {
                continue;
            }
            if el.kind == Kind::Text {
                paint_text(ov, el, view.to_screen(el.origin()), scale);
                continue;
            }
            let shape = shape_for(shapes, el);
            match raster_for(rasters, el, shape, scale) {
                Some(r) => {
                    let at = view.to_screen(el.origin() + r.lo);
                    ov.image(
                        at.x.round(),
                        at.y.round(),
                        r.width as f32,
                        r.height as f32,
                        &r.rgba,
                        r.width,
                        r.height,
                        1.0,
                        None,
                    );
                }
                None => paint_shape(ov, el, shape, view.to_screen(el.origin()), scale),
            }
        }
        let live: std::collections::HashSet<u64> =
            self.elements.iter().filter(|e| !e.deleted).map(|e| e.id).collect();
        self.shapes.retain(|id, _| live.contains(id));
        self.rasters.retain(|id, _| live.contains(id));

        // The caret.
        if let Some(edit) = &self.editing {
            if let Some(el) = self.get(edit.id) {
                if (self.now * 2.0) as i64 % 2 == 0 {
                    let before = &el.text[..edit.caret];
                    let row = before.matches('\n').count();
                    let line = before.rsplit('\n').next().unwrap_or("");
                    ov.text_size(el.font_size * scale);
                    let dx = if line.is_empty() { 0.0 } else { ov.measure_line(line).0 };
                    let lh = el.font_size * LINE * scale;
                    let at = view.to_screen(el.origin()) + Vector2::new(dx, row as f32 * lh);
                    ov.no_fill();
                    ov.stroke(color(el.stroke));
                    ov.stroke_weight(1.5 * u);
                    ov.line(at.x, at.y + lh * 0.1, at.x, at.y + lh * 0.9);
                }
            }
        }

        // The selection.
        ov.no_fill();
        for &id in &self.selected {
            let Some(el) = self.get(id) else { continue };
            let (lo, hi) = el.bounds();
            let (a, b) = (view.to_screen(lo), view.to_screen(hi));
            ov.stroke(color(ACCENT));
            ov.stroke_weight(1.0 * u);
            ov.no_fill();
            let p = 4.0 * u;
            ov.rect(a.x - p, a.y - p, b.x - a.x + 2.0 * p, b.y - a.y + 2.0 * p);
        }
        if let [id] = self.selected[..] {
            if let Some(el) = self.get(id) {
                for (_, at) in self.handles(el) {
                    let s = view.to_screen(at);
                    ov.fill(Color::WHITE);
                    ov.stroke(color(ACCENT));
                    ov.stroke_weight(1.0 * u);
                    ov.rounded_rect(s.x - 4.0 * u, s.y - 4.0 * u, 8.0 * u, 8.0 * u, 2.0 * u);
                }
            }
        }
        if let Drag::Select { start, now, .. } = &self.drag {
            let (a, b) = (view.to_screen(*start), view.to_screen(*now));
            ov.fill_alpha(color(ACCENT), 0.08);
            ov.stroke(color(ACCENT));
            ov.stroke_weight(1.0 * u);
            ov.rect(a.x.min(b.x), a.y.min(b.y), (a.x - b.x).abs(), (a.y - b.y).abs());
        }
        // What an arrow end would attach to if let go here.
        let attaching = match &self.drag {
            Drag::Create { id, .. } => self.get(*id).filter(|e| e.kind == Kind::Arrow).map(|e| e.id),
            Drag::Resize { original, handle, .. }
                if original.kind == Kind::Arrow && matches!(handle, Handle::Start | Handle::End) =>
            {
                Some(original.id)
            }
            _ => None,
        };
        if let Some(target) = attaching
            .and_then(|id| self.bind_target(view.to_board(self.pointer), id))
            .and_then(|t| self.get(t))
        {
            let (lo, hi) = target.bounds();
            let (a, b) = (view.to_screen(lo), view.to_screen(hi));
            let p = 6.0 * u;
            ov.no_fill();
            ov.stroke_alpha(color(ACCENT), 0.35);
            ov.stroke_weight(4.0 * u);
            ov.rounded_rect(a.x - p, a.y - p, b.x - a.x + 2.0 * p, b.y - a.y + 2.0 * p, 6.0 * u);
        }

        self.draw_ui(ov);
    }

    fn draw_ui(&mut self, ov: &mut Overlay) {
        let u = self.view.sf;
        let layout = self.ui_layout();
        for r in &layout.panels {
            ov.fill_alpha(Color::BLACK, 0.12);
            ov.shadow(r[0], r[1] + 1.0 * u, r[2], r[3], 10.0 * u, 6.0 * u);
            ov.fill(Color::WHITE);
            ov.stroke(color(0xe4e4e0));
            ov.stroke_weight(1.0 * u);
            ov.rounded_rect(r[0], r[1], r[2], r[3], 10.0 * u);
        }
        ov.no_stroke();
        ov.fill(color(0x6b6b6b));
        ov.text_size(12.0 * u);
        for &(x, y, label) in &layout.labels {
            ov.text(x, y, label);
        }
        for (n, item) in layout.items.iter().enumerate() {
            let [x, y, w, h] = item.rect;
            let (cx, cy) = (x + w * 0.5, y + h * 0.5);
            let active = self.active(item.action);
            let hover = inside(item.rect, self.pointer);
            let dark = color(0x3a3a3a);
            match item.action {
                UiAction::Tool(tool) => {
                    if active || hover {
                        ov.no_stroke();
                        ov.fill(color(if active { 0xdde8fb } else { 0xf0f0ee }));
                        ov.rounded_rect(x, y, w, h, 8.0 * u);
                    }
                    tool_icon(ov, tool, cx, cy, 9.0 * u, u, dark);
                    ov.no_stroke();
                    ov.fill(color(0x9a9a9a));
                    ov.text_size(9.0 * u);
                    ov.text_right(x + w - 3.0 * u, y + h - 13.0 * u, &(n + 1).to_string());
                }
                _ => {
                    ov.fill(Color::WHITE);
                    ov.stroke(color(if active { ACCENT } else { 0xdcdcd8 }));
                    ov.stroke_weight(if active { 2.0 } else { 1.0 } * u);
                    ov.rounded_rect(x, y, w, h, 6.0 * u);
                    let k = 7.0 * u;
                    match item.action {
                        UiAction::Stroke(c) => {
                            ov.no_stroke();
                            ov.fill(color(c));
                            ov.rounded_rect(cx - k, cy - k, 2.0 * k, 2.0 * k, 3.0 * u);
                        }
                        UiAction::Background(None) => {
                            ov.no_fill();
                            ov.stroke(color(0xe03131));
                            ov.stroke_weight(1.5 * u);
                            ov.line(cx - k, cy + k, cx + k, cy - k);
                        }
                        UiAction::Background(Some(c)) => {
                            ov.no_stroke();
                            ov.fill(color(c));
                            ov.rounded_rect(cx - k, cy - k, 2.0 * k, 2.0 * k, 3.0 * u);
                        }
                        UiAction::Fill(Fill::Solid) => {
                            ov.no_stroke();
                            ov.fill(dark);
                            ov.rounded_rect(cx - k, cy - k, 2.0 * k, 2.0 * k, 2.0 * u);
                        }
                        UiAction::Fill(f) => {
                            ov.no_fill();
                            ov.stroke(dark);
                            ov.stroke_weight(1.0 * u);
                            let square = [
                                Vector2::new(cx - k, cy - k),
                                Vector2::new(cx + k, cy - k),
                                Vector2::new(cx + k, cy + k),
                                Vector2::new(cx - k, cy + k),
                            ];
                            let mut lines = hatch_lines(&square, -41.0, 3.5 * u);
                            if f == Fill::CrossHatch {
                                lines.extend(hatch_lines(&square, 49.0, 3.5 * u));
                            }
                            for (a, b) in lines {
                                ov.line(a.x, a.y, b.x, b.y);
                            }
                        }
                        UiAction::Width(wt) => {
                            ov.no_fill();
                            ov.stroke(dark);
                            ov.stroke_weight(wt * 1.2 * u);
                            ov.line(cx - k, cy, cx + k, cy);
                        }
                        UiAction::Rough(r) => {
                            ov.no_fill();
                            ov.stroke(dark);
                            ov.stroke_weight(1.5 * u);
                            if r == 0.0 {
                                ov.line(cx - k, cy, cx + k, cy);
                            } else {
                                ov.wavy_line(cx - k, cy, cx + k, r * 1.2 * u, 7.0 * u / r);
                            }
                        }
                        UiAction::Tool(_) => {}
                    }
                }
            }
        }

        // The read-outs along the bottom.
        let (sw, sh) = (self.size.0 as f32, self.size.1 as f32);
        ov.no_stroke();
        ov.text_size(12.0 * u);
        ov.fill(color(0x8a8a8a));
        ov.text(
            14.0 * u,
            sh - 24.0 * u,
            "double-click: label  ·  wheel: pan  ·  pinch, Cmd +/-: zoom  ·  Cmd Z: undo  ·  Cmd S: save  ·  Cmd E: export PNG",
        );
        let count = self.elements.iter().filter(|e| !e.deleted).count();
        ov.text_right(
            sw - 14.0 * u,
            sh - 24.0 * u,
            &format!("{count} elements  ·  {:.0}%", self.view.zoom * 100.0),
        );
        if let Some((message, at)) = &self.status {
            if self.now - at < 3.0 {
                ov.fill(color(0x2f9e44));
                ov.text(14.0 * u, sh - 44.0 * u, message);
            }
        }
    }

    fn cursor(&self) -> Pointer {
        let p = self.view.to_board(self.pointer);
        if self.ui_layout().items.iter().any(|i| inside(i.rect, self.pointer)) {
            return Pointer::Hand;
        }
        match self.tool {
            Tool::Text => Pointer::Text,
            Tool::Select if self.handle_at(self.pointer).is_some() || self.element_at(p).is_some() => {
                Pointer::Hand
            }
            _ => Pointer::Default,
        }
    }

    // -- the demo board ----------------------------------------------------

    fn demo(&mut self) {
        let boxed =|app: &mut App, kind, x, y, w, h, bg, fill, label: &str| {
            app.style.background = bg;
            app.style.fill = fill;
            let mut el = app.new_element(kind, Vector2::new(x, y));
            el.w = w;
            el.h = h;
            let id = app.add(el);
            let mut text = app.new_element(Kind::Text, Vector2::new(x, y));
            text.container = Some(id);
            text.background = None;
            text.text = label.into();
            app.add(text);
            id
        };
        let idea = boxed(self, Kind::Rectangle, 0.0, 120.0, 190.0, 90.0, Some(0xa5d8ff), Fill::Hachure, "An idea");
        let good = boxed(self, Kind::Diamond, 290.0, 95.0, 200.0, 140.0, Some(0xffec99), Fill::CrossHatch, "Good?");
        let ship = boxed(self, Kind::Ellipse, 600.0, 20.0, 190.0, 100.0, Some(0xb2f2bb), Fill::Solid, "Ship it");
        let rework = boxed(self, Kind::Rectangle, 600.0, 230.0, 190.0, 90.0, Some(0xffc9c9), Fill::Hachure, "Rework");
        let arrow = |app: &mut App, from: u64, to: u64| {
            let (a, b) = (app.get(from).unwrap().center(), app.get(to).unwrap().center());
            let mut el = app.new_element(Kind::Arrow, a);
            el.background = None;
            el.points = vec![Vector2::new(0.0, 0.0), b - a];
            el.start_bind = Some(from);
            el.end_bind = Some(to);
            app.add(el);
        };
        arrow(self, idea, good);
        arrow(self, good, ship);
        arrow(self, good, rework);

        self.style.background = None;
        let mut title = self.new_element(Kind::Text, Vector2::new(0.0, -10.0));
        title.text = "Shipping, roughly".into();
        title.font_size = 34.0;
        self.add(title);
        let mut underline = self.new_element(Kind::Freedraw, Vector2::new(0.0, 36.0));
        underline.stroke = 0xe03131;
        underline.points = (0..=60)
            .map(|i| {
                let t = i as f32 / 60.0;
                Vector2::new(t * 280.0, (t * 9.0).sin() * 3.0 + t * 4.0)
            })
            .collect();
        self.add(underline);
        let mut note = self.new_element(Kind::Text, Vector2::new(300.0, 360.0));
        note.text = "drag a shape: its arrows follow\ndouble-click one to change its label".into();
        note.font_size = 16.0;
        note.stroke = 0x868e96;
        self.add(note);
        self.style = App::new("", 0).style;
        let elements = std::mem::take(&mut self.elements);
        self.set_elements(elements);
    }
}

fn shape_for<'a>(cache: &'a mut HashMap<u64, (u64, Shape)>, el: &Element) -> &'a Shape {
    let key = el.shape_key();
    let entry = cache.entry(el.id).or_insert_with(|| (key, build_shape(el)));
    if entry.0 != key {
        *entry = (key, build_shape(el));
    }
    &entry.1
}

/// The element painted on its own canvas at `scale`, repainted only when its
/// shape or the zoom changed; `None` when that canvas would be too big.
fn raster_for<'a>(cache: &'a mut HashMap<u64, Raster>, el: &Element, shape: &Shape, scale: f32) -> Option<&'a Raster> {
    let key = el.shape_key();
    let pad = outline_weight(el) + 3.0;
    let lo = shape.lo - Vector2::new(pad, pad);
    let span = (shape.hi - shape.lo) + Vector2::new(2.0 * pad, 2.0 * pad);
    let (width, height) = ((span.x * scale).ceil() as u32 + 1, (span.y * scale).ceil() as u32 + 1);
    if width > MAX_RASTER || height > MAX_RASTER {
        cache.remove(&el.id);
        return None;
    }
    let fresh = cache.get(&el.id).is_some_and(|r| r.key == key && r.scale == scale);
    if !fresh {
        let mut canvas = Overlay::new(width, height);
        paint_shape(&mut canvas, el, shape, lo * -scale, scale);
        cache.insert(
            el.id,
            Raster {
                key,
                scale,
                lo,
                width,
                height,
                rgba: canvas.pixels().to_vec(),
            },
        );
    }
    cache.get(&el.id)
}

/// Move the dragged handle to `target`.
fn resize(el: &mut Element, original: &Element, handle: Handle, target: Vector2, pad: f32) {
    match handle {
        Handle::Start | Handle::End => {
            let i = if handle == Handle::Start { 0 } else { el.points.len() - 1 };
            if handle == Handle::Start {
                el.start_bind = None;
            } else {
                el.end_bind = None;
            }
            // Keep the other end where it is.
            let (s, e) = (original.start(), original.end());
            let (s, e) = if i == 0 { (target, e) } else { (s, target) };
            el.x = s.x;
            el.y = s.y;
            el.points = vec![Vector2::new(0.0, 0.0), e - s];
        }
        Handle::Corner(c) => {
            let (lo, hi) = original.bounds();
            // The handles sit `pad` outside the box.
            let (lo, hi) = (lo - Vector2::new(pad, pad), hi + Vector2::new(pad, pad));
            let corners = [lo, Vector2::new(hi.x, lo.y), hi, Vector2::new(lo.x, hi.y)];
            let fixed = corners[(c + 2) % 4];
            let a = Vector2::new(fixed.x.min(target.x) + pad, fixed.y.min(target.y) + pad);
            let b = Vector2::new(fixed.x.max(target.x) - pad, fixed.y.max(target.y) - pad);
            let b = Vector2::new(b.x.max(a.x + 1.0), b.y.max(a.y + 1.0));
            if el.kind == Kind::Freedraw {
                let (olo, ohi) = original.bounds();
                let (os, ns) = (ohi - olo, b - a);
                let sx = if os.x > 1e-3 { ns.x / os.x } else { 1.0 };
                let sy = if os.y > 1e-3 { ns.y / os.y } else { 1.0 };
                el.x = a.x;
                el.y = a.y;
                el.points = original
                    .points
                    .iter()
                    .map(|&p| {
                        let w = original.origin() + p - olo;
                        Vector2::new(w.x * sx, w.y * sy)
                    })
                    .collect();
            } else {
                el.x = a.x;
                el.y = a.y;
                el.w = b.x - a.x;
                el.h = b.y - a.y;
            }
        }
    }
    el.version += 1;
}

fn tool_icon(ov: &mut Overlay, tool: Tool, cx: f32, cy: f32, k: f32, u: f32, ink: Color) {
    ov.no_fill();
    ov.stroke(ink);
    ov.stroke_weight(1.6 * u);
    let v = |x: f32, y: f32| Vector2::new(cx + x * k, cy + y * k);
    match tool {
        Tool::Select => {
            ov.fill(ink);
            ov.no_stroke();
            ov.polygon(&[v(-0.5, -0.9), v(0.6, 0.15), v(0.05, 0.2), v(0.35, 0.85), v(0.1, 0.95), v(-0.2, 0.3), v(-0.5, 0.65)]);
        }
        Tool::Rectangle => ov.rounded_rect(cx - k, cy - 0.75 * k, 2.0 * k, 1.5 * k, 2.0 * u),
        Tool::Diamond => ov.polygon(&[v(0.0, -1.0), v(1.0, 0.0), v(0.0, 1.0), v(-1.0, 0.0)]),
        Tool::Ellipse => ov.circle(cx, cy, k),
        Tool::Arrow => {
            ov.line(cx - k, cy + k, cx + k, cy - k);
            ov.polyline(&[v(0.1, -1.0), v(1.0, -1.0), v(1.0, -0.1)]);
        }
        Tool::Line => ov.line(cx - k, cy + 0.6 * k, cx + k, cy - 0.6 * k),
        Tool::Freedraw => ov.wavy_line(cx - k, cy, cx + k, 0.35 * k, 0.9 * k),
        Tool::Text => {
            ov.no_stroke();
            ov.fill(ink);
            ov.text_size(17.0 * u);
            ov.text_centered(cx, cy - 11.0 * u, "A");
        }
        Tool::Hand => {
            ov.line(cx - k, cy, cx + k, cy);
            ov.line(cx, cy - k, cx, cy + k);
            for (a, b, c) in [
                (v(-0.7, -0.3), v(-1.0, 0.0), v(-0.7, 0.3)),
                (v(0.7, -0.3), v(1.0, 0.0), v(0.7, 0.3)),
                (v(-0.3, -0.7), v(0.0, -1.0), v(0.3, -0.7)),
                (v(-0.3, 0.7), v(0.0, 1.0), v(0.3, 0.7)),
            ] {
                ov.polyline(&[a, b, c]);
            }
        }
    }
}
