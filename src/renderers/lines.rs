//! Line drawings of a scene: its outlines, rims, creases and the lines
//! where its objects pass through each other, as strokes.
//!
//! [`LineRenderer`] finds the edges of the scene's meshes that a draughtsman
//! would draw from where the camera is — where a surface turns away
//! ([`LineKind::Silhouette`]), where it ends ([`LineKind::Border`]), where it
//! folds ([`LineKind::Crease`]) and where two objects meet
//! ([`LineKind::Intersection`]) — cuts them where other surfaces hide them,
//! and joins what is left end to end. The [`LineArt`] it gives is polylines
//! in pixels, which [`LineArt::to_svg`] writes with a width, a colour and a
//! dash for each kind: a technical illustration, with its hidden lines
//! dashed if you ask for them.
//!
//! It runs on the CPU and needs no GPU, like [`SvgRenderer`](super::SvgRenderer),
//! and its strokes can go over that renderer's fills
//! ([`LineArt::to_group`]).
//!
//! ```
//! use threers::prelude::*;
//! use threers::renderers::{LineKind, LineRenderer, LineStyles};
//!
//! let mut scene = Scene::new();
//! scene.add(Object3D::mesh(Mesh::new(
//!     BoxGeometry::new(1.0, 1.0, 1.0),
//!     BasicMaterial::new(Color::WHITE).into(),
//! )));
//! let mut camera = PerspectiveCamera::new(40.0, 1.0, 0.1, 100.0);
//! camera.position = Vector3::new(3.0, 2.0, 4.0);
//! camera.look_at(Vector3::ZERO);
//! let art = LineRenderer::new(400, 400).render(&mut scene, &camera);
//! assert!(art.length(LineKind::Silhouette) > 0.0);
//! let svg = art.to_svg(&LineStyles::default());
//! assert!(svg.starts_with("<svg"));
//! ```

use crate::brush::Surface;
use crate::cameras::Camera;
use crate::core::{BufferAttribute, BufferGeometry, ObjectKind};
use crate::math::{Color, Matrix4, Vector2, Vector3};
use crate::scene::Scene;
use crate::utils::format_svg_number as fmt;
use std::collections::HashMap;

/// What a line is there for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum LineKind {
    /// Where a surface turns from facing the camera to facing away.
    Silhouette,
    /// An edge with a face on one side only: the rim of an open surface.
    Border,
    /// An edge whose two faces meet at more than the crease angle.
    Crease,
    /// Where the surfaces of two objects pass through each other.
    Intersection,
}

impl LineKind {
    pub const ALL: [LineKind; 4] = [
        LineKind::Silhouette,
        LineKind::Border,
        LineKind::Crease,
        LineKind::Intersection,
    ];
}

/// Which lines to draw.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LineOptions {
    pub silhouettes: bool,
    pub borders: bool,
    pub creases: bool,
    /// Off by default: it compares every object with every other it touches.
    pub intersections: bool,
    /// The angle between two faces' normals, in radians, past which their
    /// edge is a crease. Default 30°.
    pub crease_angle: f32,
    /// Keep the lines that other surfaces hide, as strokes marked
    /// [`hidden`](Stroke::hidden). Default off.
    pub hidden: bool,
    /// How far apart, in pixels, a line is looked at to see whether it is
    /// hidden. A piece shorter than this between two hidden places can be
    /// missed. Default 2.
    pub step: f32,
}

impl Default for LineOptions {
    fn default() -> Self {
        LineOptions {
            silhouettes: true,
            borders: true,
            creases: true,
            intersections: false,
            crease_angle: 30f32.to_radians(),
            hidden: false,
            step: 2.0,
        }
    }
}

/// One line: its points in pixels, x to the right and y down.
#[derive(Debug, Clone, PartialEq)]
pub struct Stroke {
    pub kind: LineKind,
    /// Behind another surface.
    pub hidden: bool,
    pub points: Vec<Vector2>,
}

impl Stroke {
    pub fn length(&self) -> f32 {
        self.points
            .windows(2)
            .map(|w| (w[1].x - w[0].x).hypot(w[1].y - w[0].y))
            .sum()
    }

    /// Whether it ends where it starts.
    pub fn closed(&self) -> bool {
        let (a, b) = (self.points[0], self.points[self.points.len() - 1]);
        self.points.len() > 2 && (a.x - b.x).hypot(a.y - b.y) < 0.02
    }
}

/// How one kind of line is drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LineStyle {
    pub color: Color,
    pub opacity: f32,
    /// In pixels.
    pub width: f32,
    /// The lengths of a dash and of the gap after it, or a whole line.
    pub dash: Option<[f32; 2]>,
}

impl LineStyle {
    pub const fn new(color: Color, width: f32) -> LineStyle {
        LineStyle {
            color,
            opacity: 1.0,
            width,
            dash: None,
        }
    }

    pub const fn dashed(mut self, dash: f32, gap: f32) -> LineStyle {
        self.dash = Some([dash, gap]);
        self
    }
}

/// How each kind of line is drawn: by default black, the outline twice as
/// wide as the rest, hidden lines thin, grey and dashed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LineStyles {
    pub silhouette: LineStyle,
    pub border: LineStyle,
    pub crease: LineStyle,
    pub intersection: LineStyle,
    /// For every hidden line, whatever its kind.
    pub hidden: LineStyle,
    /// The paper, or none.
    pub background: Option<Color>,
}

impl Default for LineStyles {
    fn default() -> Self {
        let ink = Color::new(0.0, 0.0, 0.0);
        LineStyles {
            silhouette: LineStyle::new(ink, 2.0),
            border: LineStyle::new(ink, 2.0),
            crease: LineStyle::new(ink, 1.0),
            intersection: LineStyle::new(ink, 1.0),
            hidden: LineStyle::new(Color::new(0.5, 0.5, 0.5), 0.75).dashed(4.0, 3.0),
            background: Some(Color::new(1.0, 1.0, 1.0)),
        }
    }
}

impl LineStyles {
    pub fn of(&self, kind: LineKind) -> &LineStyle {
        match kind {
            LineKind::Silhouette => &self.silhouette,
            LineKind::Border => &self.border,
            LineKind::Crease => &self.crease,
            LineKind::Intersection => &self.intersection,
        }
    }
}

/// A scene's lines, as [`LineRenderer::render`] found them.
#[derive(Debug, Clone, PartialEq)]
pub struct LineArt {
    pub width: u32,
    pub height: u32,
    pub strokes: Vec<Stroke>,
}

impl LineArt {
    /// The length in pixels of the lines of a kind that can be seen.
    pub fn length(&self, kind: LineKind) -> f32 {
        let seen = self.strokes.iter().filter(|s| s.kind == kind && !s.hidden);
        seen.map(Stroke::length).sum()
    }

    /// The length in pixels of the hidden lines (kept only with
    /// [`LineOptions::hidden`]).
    pub fn hidden_length(&self) -> f32 {
        let hidden = self.strokes.iter().filter(|s| s.hidden);
        hidden.map(Stroke::length).sum()
    }

    /// The strokes as SVG `<g>` elements, one for each kind there is, hidden
    /// lines first so that the others lie over them: to put into a document
    /// of this size, over its fills.
    pub fn to_group(&self, styles: &LineStyles) -> String {
        let mut out = String::new();
        let mut groups: Vec<(bool, Option<LineKind>)> = vec![(true, None)];
        groups.extend(LineKind::ALL.iter().rev().map(|k| (false, Some(*k))));
        for (hidden, kind) in groups {
            let mine = |s: &&Stroke| s.hidden == hidden && kind.is_none_or(|k| s.kind == k);
            let strokes: Vec<&Stroke> = self.strokes.iter().filter(mine).collect();
            if strokes.is_empty() {
                continue;
            }
            let style = kind.map_or(&styles.hidden, |k| styles.of(k));
            let hex = style.color.to_hex();
            out.push_str(&format!(
                "<g fill=\"none\" stroke=\"#{hex:06x}\" stroke-width=\"{}\" \
                 stroke-linecap=\"round\" stroke-linejoin=\"round\"",
                fmt(style.width, 3)
            ));
            if style.opacity < 1.0 {
                out.push_str(&format!(" stroke-opacity=\"{}\"", fmt(style.opacity, 3)));
            }
            if let Some([dash, gap]) = style.dash {
                out.push_str(&format!(
                    " stroke-dasharray=\"{} {}\"",
                    fmt(dash, 3),
                    fmt(gap, 3)
                ));
            }
            out.push_str(">\n");
            for s in strokes {
                out.push_str("<path d=\"");
                let last = s.points.len() - usize::from(s.closed());
                for (i, p) in s.points[..last].iter().enumerate() {
                    out.push_str(if i == 0 { "M" } else { "L" });
                    out.push_str(&format!("{} {}", fmt(p.x, 2), fmt(p.y, 2)));
                }
                if s.closed() {
                    out.push('Z');
                }
                out.push_str("\"/>\n");
            }
            out.push_str("</g>\n");
        }
        out
    }

    /// A whole SVG document of the strokes.
    pub fn to_svg(&self, styles: &LineStyles) -> String {
        let (w, h) = (self.width, self.height);
        let mut out = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" \
             viewBox=\"0 0 {w} {h}\">\n"
        );
        if let Some(paper) = styles.background {
            out.push_str(&format!(
                "<rect width=\"{w}\" height=\"{h}\" fill=\"#{:06x}\"/>\n",
                paper.to_hex()
            ));
        }
        out.push_str(&self.to_group(styles));
        out.push_str("</svg>\n");
        out
    }
}

/// Draws a scene's lines: see the [module](self).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LineRenderer {
    pub width: u32,
    pub height: u32,
    pub options: LineOptions,
}

/// A piece of a line in the world.
struct Segment {
    kind: LineKind,
    a: Vector3,
    b: Vector3,
}

/// One mesh in the world: its points with those in one place made one, and
/// its triangles.
struct Solid {
    points: Vec<Vector3>,
    triangles: Vec<[u32; 3]>,
    lo: Vector3,
    hi: Vector3,
}

/// How the camera sees: where from, or which way for one without perspective.
struct Eye {
    view: Matrix4,
    projection: Matrix4,
    at: Vector3,
    /// The way it looks, for a camera without perspective.
    along: Option<Vector3>,
    size: (f32, f32),
}

impl Eye {
    /// From a place to the eye.
    fn towards(&self, p: Vector3) -> Vector3 {
        match self.along {
            Some(way) => way * -1.0,
            None => self.at - p,
        }
    }

    /// A place in pixels, or nothing for one behind the eye.
    fn pixel(&self, p: Vector3) -> Option<Vector2> {
        let v = p.apply_matrix4(&self.view);
        if self.along.is_none() && v.z > -1e-5 {
            return None;
        }
        let n = v.apply_matrix4(&self.projection);
        (n.x.is_finite() && n.y.is_finite()).then(|| {
            Vector2::new(
                (n.x + 1.0) * 0.5 * self.size.0,
                (1.0 - n.y) * 0.5 * self.size.1,
            )
        })
    }
}

impl LineRenderer {
    pub fn new(width: u32, height: u32) -> LineRenderer {
        LineRenderer {
            width,
            height,
            options: LineOptions::default(),
        }
    }

    pub fn with_options(mut self, options: LineOptions) -> LineRenderer {
        self.options = options;
        self
    }

    /// The lines of the scene's visible meshes on the camera's layers, as
    /// the camera sees them. Skinned meshes are drawn as they are posed;
    /// instanced meshes, lines, points and sprites are not drawn.
    pub fn render(&self, scene: &mut Scene, camera: &dyn Camera) -> LineArt {
        scene.update_world();
        let o = &self.options;
        let view = camera.view_matrix();
        let projection = camera.projection_matrix();
        let back = view.invert();
        let flat = projection.elements[15] != 0.0;
        let eye = Eye {
            view,
            projection,
            at: camera.position(),
            along: flat.then(|| {
                let e = &back.elements;
                Vector3::new(-e[8], -e[9], -e[10]).normalize()
            }),
            size: (self.width as f32, self.height as f32),
        };
        let solids = solids(scene, camera);
        let mut segments = Vec::new();
        for s in &solids {
            edges(s, &eye, o, &mut segments);
        }
        if o.intersections {
            for (i, a) in solids.iter().enumerate() {
                for b in &solids[i + 1..] {
                    crossings(a, b, &mut segments);
                }
            }
        }
        // Everything there is, to hide lines behind.
        let mut all = Vec::new();
        for s in &solids {
            for t in &s.triangles {
                for &i in t {
                    all.extend(s.points[i as usize].to_array());
                }
            }
        }
        let mut whole = BufferGeometry::new();
        whole.set_attribute("position", BufferAttribute::new(all, 3));
        let cover = Surface::new(&whole).ok();
        let size = solids
            .iter()
            .fold(0.0f32, |m, s| m.max((s.hi - s.lo).length()));
        let seen = |p: Vector3| -> bool {
            let Some(cover) = &cover else { return true };
            let to_eye = eye.towards(p);
            let far = match eye.along {
                Some(_) => size * 4.0 + 1.0,
                None => to_eye.length(),
            };
            let way = to_eye.normalize();
            // From just off the line, so that its own faces do not hide it.
            let lift = 1e-4 * (size + far);
            match cover.cast(p + way * lift, way) {
                Some(hit) => hit.at.distance_to(p) >= far - lift,
                None => true,
            }
        };
        let mut strokes = Vec::new();
        for s in &segments {
            self.cut(s, &eye, &seen, &mut strokes);
        }
        LineArt {
            width: self.width,
            height: self.height,
            strokes: joined(without_doubles(strokes)),
        }
    }

    /// A segment as the pieces of it that are seen and, if they are kept,
    /// those that are hidden.
    fn cut(&self, s: &Segment, eye: &Eye, seen: &dyn Fn(Vector3) -> bool, out: &mut Vec<Stroke>) {
        let (Some(pa), Some(pb)) = (eye.pixel(s.a), eye.pixel(s.b)) else {
            return;
        };
        let long = (pb.x - pa.x).hypot(pb.y - pa.y);
        if long.is_nan() || long < 1e-4 {
            return;
        }
        let (w, h) = eye.size;
        let outside = |p: Vector2| p.x < -1.0 || p.y < -1.0 || p.x > w + 1.0 || p.y > h + 1.0;
        if outside(pa)
            && outside(pb)
            && (pa.x.min(pb.x) > w
                || pa.x.max(pb.x) < 0.0
                || pa.y.min(pb.y) > h
                || pa.y.max(pb.y) < 0.0)
        {
            return;
        }
        let n = ((long / self.options.step.max(0.25)).ceil() as usize).clamp(1, 4096);
        let at = |t: f32| s.a.lerp(s.b, t);
        // Seen, hidden, or off the picture.
        let state = |t: f32| -> Option<bool> {
            let p = at(t);
            eye.pixel(p).filter(|q| !outside(*q)).map(|_| seen(p))
        };
        // A little inside the ends: a corner is where other faces start.
        let inset = 0.5 / n as f32;
        let mut from = 0.0f32;
        let mut now = state(inset);
        let push = |from: f32, to: f32, what: Option<bool>, out: &mut Vec<Stroke>| {
            let Some(seen) = what else { return };
            if to <= from || (!seen && !self.options.hidden) {
                return;
            }
            if let (Some(a), Some(b)) = (eye.pixel(at(from)), eye.pixel(at(to))) {
                out.push(Stroke {
                    kind: s.kind,
                    hidden: !seen,
                    points: vec![a, b],
                });
            }
        };
        for i in 1..=n {
            let t = i as f32 / n as f32;
            let next = state(if i == n { 1.0 - inset } else { t });
            if next != now {
                // Where it changes, to a sixteenth of a step.
                let (mut lo, mut hi) = (((i - 1) as f32 / n as f32).max(inset), t);
                for _ in 0..4 {
                    let mid = 0.5 * (lo + hi);
                    if state(mid) == now {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                let change = 0.5 * (lo + hi);
                push(from, change, now, out);
                from = change;
                now = next;
            }
        }
        push(from, 1.0, now, out);
    }
}

/// The scene's meshes in the world.
fn solids(scene: &Scene, camera: &dyn Camera) -> Vec<Solid> {
    let layers = camera.layers();
    let mut out = Vec::new();
    scene.arena.traverse_visible(scene.root, &mut |_, obj| {
        if !layers.test(&obj.layers) {
            return;
        }
        let geometry = match &obj.kind {
            ObjectKind::Mesh(m) => m.posed_geometry(),
            ObjectKind::SkinnedMesh(m) => m.posed_geometry(&obj.matrix_world),
            _ => return,
        };
        let Some(places) = geometry.positions() else {
            return;
        };
        let places: Vec<[f32; 3]> = places
            .map(|p| p.apply_matrix4(&obj.matrix_world).to_array())
            .collect();
        if places.is_empty() || places.iter().flatten().any(|c| !c.is_finite()) {
            return;
        }
        let (of, first) = crate::utils::weld::weld(&places);
        let points: Vec<Vector3> = first
            .iter()
            .map(|&i| {
                let [x, y, z] = places[i as usize];
                Vector3::new(x, y, z)
            })
            .collect();
        let triangles: Vec<[u32; 3]> = (0..geometry.triangle_count())
            .map(|t| geometry.triangle(t))
            .filter(|t| t.iter().all(|&i| (i as usize) < of.len()))
            .map(|t| t.map(|i| of[i as usize]))
            .filter(|t| t[0] != t[1] && t[1] != t[2] && t[2] != t[0])
            .collect();
        if triangles.is_empty() {
            return;
        }
        let (lo, hi) = points.iter().fold((points[0], points[0]), |(lo, hi), p| {
            (lo.min(*p), hi.max(*p))
        });
        out.push(Solid {
            points,
            triangles,
            lo,
            hi,
        });
    });
    out
}

/// The edges of a mesh that are lines from where the eye is.
fn edges(s: &Solid, eye: &Eye, o: &LineOptions, out: &mut Vec<Segment>) {
    let normal = |t: &[u32; 3]| {
        let [a, b, c] = t.map(|i| s.points[i as usize]);
        (b - a).cross(c - a)
    };
    let normals: Vec<Vector3> = s.triangles.iter().map(normal).collect();
    let facing: Vec<bool> = s
        .triangles
        .iter()
        .zip(&normals)
        .map(|(t, n)| n.dot(eye.towards(s.points[t[0] as usize])) > 0.0)
        .collect();
    let mut at: HashMap<[u32; 2], Vec<u32>> = HashMap::new();
    for (i, t) in s.triangles.iter().enumerate() {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            at.entry([a.min(b), a.max(b)]).or_default().push(i as u32);
        }
    }
    let mut all: Vec<(&[u32; 2], &Vec<u32>)> = at.iter().collect();
    all.sort_unstable();
    let fold = o.crease_angle.cos();
    for (e, faces) in all {
        let kind = match faces.as_slice() {
            [_] => o.borders.then_some(LineKind::Border),
            [f, g] => {
                let (f, g) = (*f as usize, *g as usize);
                let (n, m) = (normals[f].normalize(), normals[g].normalize());
                if o.silhouettes && facing[f] != facing[g] {
                    Some(LineKind::Silhouette)
                } else if o.creases && n.dot(m) < fold {
                    Some(LineKind::Crease)
                } else {
                    None
                }
            }
            // More faces than two meet: a fold of some kind.
            _ => o.creases.then_some(LineKind::Crease),
        };
        if let Some(kind) = kind {
            out.push(Segment {
                kind,
                a: s.points[e[0] as usize],
                b: s.points[e[1] as usize],
            });
        }
    }
}

/// Where the triangles of two meshes pass through each other.
fn crossings(a: &Solid, b: &Solid, out: &mut Vec<Segment>) {
    let apart = |lo: Vector3, hi: Vector3, lo2: Vector3, hi2: Vector3| {
        lo.x > hi2.x || lo.y > hi2.y || lo.z > hi2.z || hi.x < lo2.x || hi.y < lo2.y || hi.z < lo2.z
    };
    if apart(a.lo, a.hi, b.lo, b.hi) {
        return;
    }
    let corners = |s: &Solid, t: &[u32; 3]| t.map(|i| s.points[i as usize]);
    let bounds = |c: &[Vector3; 3]| (c[0].min(c[1]).min(c[2]), c[0].max(c[1]).max(c[2]));
    // The second mesh's triangles by the cells of a grid they reach.
    let wide = (b.hi - b.lo).length().max(1e-20);
    let cell = wide / (b.triangles.len() as f32).cbrt().clamp(1.0, 64.0);
    let cell_of = |p: Vector3| {
        let q = (p - b.lo) * (1.0 / cell);
        [q.x.floor() as i32, q.y.floor() as i32, q.z.floor() as i32]
    };
    let mut grid: HashMap<[i32; 3], Vec<u32>> = HashMap::new();
    let each_cell = |lo: Vector3, hi: Vector3, f: &mut dyn FnMut([i32; 3])| {
        let (l, h) = (cell_of(lo), cell_of(hi));
        for x in l[0]..=h[0] {
            for y in l[1]..=h[1] {
                for z in l[2]..=h[2] {
                    f([x, y, z]);
                }
            }
        }
    };
    for (i, t) in b.triangles.iter().enumerate() {
        let (lo, hi) = bounds(&corners(b, t));
        each_cell(lo, hi, &mut |c| grid.entry(c).or_default().push(i as u32));
    }
    for t in &a.triangles {
        let ca = corners(a, t);
        let (lo, hi) = bounds(&ca);
        if apart(lo, hi, b.lo, b.hi) {
            continue;
        }
        let mut near: Vec<u32> = Vec::new();
        each_cell(lo.max(b.lo), hi.min(b.hi), &mut |c| {
            near.extend(grid.get(&c).into_iter().flatten())
        });
        near.sort_unstable();
        near.dedup();
        for i in near {
            let cb = corners(b, &b.triangles[i as usize]);
            let (lo2, hi2) = bounds(&cb);
            if apart(lo, hi, lo2, hi2) {
                continue;
            }
            if let Some((p, q)) = triangle_crossing(&ca, &cb) {
                out.push(Segment {
                    kind: LineKind::Intersection,
                    a: p,
                    b: q,
                });
            }
        }
    }
}

/// The piece of a line that two triangles share, where they pass through
/// each other; none for triangles in one plane.
fn triangle_crossing(a: &[Vector3; 3], b: &[Vector3; 3]) -> Option<(Vector3, Vector3)> {
    let plane = |t: &[Vector3; 3]| {
        let n = (t[1] - t[0]).cross(t[2] - t[0]);
        (n, n.dot(t[0]))
    };
    let (na, da) = plane(a);
    let (nb, db) = plane(b);
    let way = na.cross(nb);
    if way.length_sq() <= 1e-12 * na.length_sq() * nb.length_sq() {
        return None;
    }
    // Where a triangle's rim crosses the other's plane, along the line.
    let span = |t: &[Vector3; 3], n: Vector3, d: f32| -> Option<(f32, f32)> {
        let side = t.map(|p| n.dot(p) - d);
        let mut at = Vec::with_capacity(2);
        for k in 0..3 {
            let (i, j) = (k, (k + 1) % 3);
            if (side[i] < 0.0) != (side[j] < 0.0) {
                let s = side[i] / (side[i] - side[j]);
                at.push(way.dot(t[i].lerp(t[j], s)));
            }
        }
        (at.len() == 2).then(|| (at[0].min(at[1]), at[0].max(at[1])))
    };
    let (a0, a1) = span(a, nb, db)?;
    let (b0, b1) = span(b, na, da)?;
    let (lo, hi) = (a0.max(b0), a1.min(b1));
    if hi <= lo {
        return None;
    }
    // A place on both planes, and from it along the line.
    let len = way.length_sq();
    let base = (nb.cross(way) * da + way.cross(na) * db) * (1.0 / len);
    let on = |s: f32| base + way * ((s - way.dot(base)) / len);
    Some((on(lo), on(hi)))
}

/// Two-point strokes without the pieces that lie under another in the
/// picture: a line is drawn once. What is seen stays over what is hidden,
/// an outline over a rim over a crease over an intersection.
fn without_doubles(strokes: Vec<Stroke>) -> Vec<Stroke> {
    /// How near, in pixels, two lines are one.
    const NEAR: f32 = 0.25;
    const CELL: f32 = 16.0;
    let rank = |i: usize| (strokes[i].hidden, strokes[i].kind, i);
    let cells = |s: &Stroke| {
        let (a, b) = (s.points[0], s.points[1]);
        let at = |v: f32| (v / CELL).floor() as i32;
        let (x0, x1) = (at(a.x.min(b.x) - NEAR), at(a.x.max(b.x) + NEAR));
        let (y0, y1) = (at(a.y.min(b.y) - NEAR), at(a.y.max(b.y) + NEAR));
        (x0..=x1).flat_map(move |x| (y0..=y1).map(move |y| (x, y)))
    };
    let mut grid: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
    for (i, s) in strokes.iter().enumerate() {
        for c in cells(s) {
            grid.entry(c).or_default().push(i);
        }
    }
    let mut out = Vec::with_capacity(strokes.len());
    for (i, s) in strokes.iter().enumerate() {
        let (a, b) = (s.points[0], s.points[1]);
        let mut over: Vec<usize> = cells(s)
            .flat_map(|c| grid.get(&c).into_iter().flatten().copied())
            .filter(|&j| rank(j) < rank(i))
            .collect();
        over.sort_unstable();
        over.dedup();
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let long = dx.hypot(dy);
        // The parts of this stroke, 0 to 1 along it, that others cover.
        let mut covered: Vec<(f32, f32)> = Vec::new();
        for j in over {
            let (c, d) = (strokes[j].points[0], strokes[j].points[1]);
            let (ex, ey) = (d.x - c.x, d.y - c.y);
            let other = ex.hypot(ey);
            if other < 1e-6 || long < 1e-6 {
                continue;
            }
            let off = |p: Vector2| ((p.x - c.x) * ey - (p.y - c.y) * ex).abs() / other;
            if off(a) > NEAR || off(b) > NEAR {
                continue;
            }
            // The other's ends along this one.
            let along = |p: Vector2| ((p.x - a.x) * dx + (p.y - a.y) * dy) / (long * long);
            let (t0, t1) = (along(c), along(d));
            // Cut where the other ends, so that what is left meets it.
            let (lo, hi) = (t0.min(t1).max(0.0), t0.max(t1).min(1.0));
            if hi > lo {
                covered.push((lo, hi));
            }
        }
        covered.sort_by(|x, y| x.0.total_cmp(&y.0));
        let mut from = 0.0f32;
        let mut keep = |from: f32, to: f32| {
            if (to - from) * long > NEAR {
                let at = |t: f32| Vector2::new(a.x + dx * t, a.y + dy * t);
                out.push(Stroke {
                    kind: s.kind,
                    hidden: s.hidden,
                    points: vec![at(from), at(to)],
                });
            }
        };
        for (lo, hi) in covered {
            if lo > from {
                keep(from, lo);
            }
            from = from.max(hi);
        }
        if from < 1.0 {
            keep(from, 1.0);
        }
    }
    out
}

/// Strokes joined end to end where two of a kind meet and no third does.
fn joined(strokes: Vec<Stroke>) -> Vec<Stroke> {
    type Key = (LineKind, bool, i32, i32);
    let key = |s: &Stroke, p: Vector2| -> Key {
        (
            s.kind,
            s.hidden,
            (p.x * 50.0).round() as i32,
            (p.y * 50.0).round() as i32,
        )
    };
    let ends = |s: &Stroke| [key(s, s.points[0]), key(s, s.points[s.points.len() - 1])];
    let mut at: HashMap<Key, Vec<usize>> = HashMap::new();
    for (i, s) in strokes.iter().enumerate() {
        for k in ends(s) {
            at.entry(k).or_default().push(i);
        }
    }
    let mut used = vec![false; strokes.len()];
    let mut out = Vec::new();
    // The other stroke at an end, where there is just one.
    let next = |k: &Key, me: usize, used: &[bool]| -> Option<usize> {
        let there = at.get(k)?;
        match there.as_slice() {
            [a, b] if a != b => Some(if *a == me { *b } else { *a }).filter(|o| !used[*o]),
            _ => None,
        }
    };
    for start in 0..strokes.len() {
        if used[start] {
            continue;
        }
        used[start] = true;
        let mut points = strokes[start].points.clone();
        // On from its end, then back from its start.
        for _ in 0..2 {
            let mut me = start;
            loop {
                let end = key(&strokes[start], points[points.len() - 1]);
                let Some(other) = next(&end, me, &used) else {
                    break;
                };
                used[other] = true;
                let more = &strokes[other].points;
                if ends(&strokes[other])[0] == end {
                    points.extend_from_slice(&more[1..]);
                } else {
                    points.extend(more[..more.len() - 1].iter().rev());
                }
                me = other;
            }
            points.reverse();
        }
        out.push(Stroke {
            kind: strokes[start].kind,
            hidden: strokes[start].hidden,
            points,
        });
    }
    out
}

#[cfg(test)]
mod tests;
