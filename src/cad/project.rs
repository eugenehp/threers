//! A solid as a drawing shows it: its edges and the outlines of its round
//! faces seen from one side, those behind something told from those in front.

use super::build::Frame;
use super::history::Part;
use super::mates::Pose;
use super::section::cut;
use super::snap::{circle_of, triangles};
use super::thread::Threaded;
use crate::brep::Surface;
use crate::math::Matrix4;
use crate::nurbs::{v3, V3};
use std::collections::{HashMap, HashSet};
use std::f64::consts::{FRAC_PI_2, PI};

type V2 = [f64; 2];

/// A solid to draw, and where it is.
#[derive(Debug, Clone, Copy)]
pub struct Shown<'a> {
    pub part: &'a Part,
    pub pose: Pose,
}

impl<'a> From<&'a Part> for Shown<'a> {
    fn from(part: &'a Part) -> Self {
        Shown {
            part,
            pose: Pose::default(),
        }
    }
}

/// What a line of a [`Projection`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LineOf {
    /// An edge, or where a round face turns away.
    Visible,
    /// The same behind something.
    Hidden,
    /// Where two faces run smoothly into each other, in front only.
    Smooth,
    /// The bottom of a thread that is marked and not cut: three quarters of a
    /// circle seen along it, a line on each side seen from the side. In front
    /// only.
    Thread,
}

/// A line of a [`Projection`].
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectedLine {
    pub of: LineOf,
    pub points: Vec<V2>,
    /// The centre and radius of the circle it is on, for a circular edge seen
    /// square on.
    pub round: Option<(V2, f64)>,
}

/// The middle of a full round hole or boss.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Axis {
    /// Seen along it: a point, and the radius around.
    End { at: V2, radius: f64, hidden: bool },
    /// Seen from the side, from one end to the other.
    Side { from: V2, to: V2, hidden: bool },
}

impl Axis {
    /// All of what it is the middle of is behind something.
    pub fn is_hidden(&self) -> bool {
        match self {
            Axis::End { hidden, .. } | Axis::Side { hidden, .. } => *hidden,
        }
    }
}

/// What [`project`] draws, in the frame's x and y and the model's units.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Projection {
    pub lines: Vec<ProjectedLine>,
    pub hatch: Vec<[V2; 2]>,
    pub axes: Vec<Axis>,
    /// The least and most of x and y, `None` where nothing is seen.
    pub bounds: Option<(V2, V2)>,
}

/// How to [`project`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProjectOptions {
    /// How far a line may be from the true curve.
    pub tolerance: f64,
    /// Cuts away what is in front of the frame's plane, the cut hatched with
    /// lines so far apart.
    pub cut: Option<f64>,
}

/// Draws solids seen against `look`'s normal, its x to the right and its y
/// up.
///
/// An edge is drawn from the solid itself, so a circle is one; what hides it
/// is the solid divided to `tolerance`. Lines that fall on one another are
/// drawn once.
pub fn project(shown: &[Shown], look: &Frame, options: &ProjectOptions) -> Projection {
    let mut out = Projection::default();
    let tol = options.tolerance;
    let Some(look) = Frame::facing(look.origin, look.normal(), look.x) else {
        return out;
    };
    if !(tol > 0.0 && tol.is_finite()) {
        return out;
    }
    let mut curves: Vec<Curve> = Vec::new();
    let mut walls: Vec<[V3; 3]> = Vec::new();
    let mut axes: Vec<(Axis, Key)> = Vec::new();
    for (k, s) in shown.iter().enumerate() {
        gather(
            s,
            k,
            &look,
            options,
            &mut curves,
            &mut walls,
            &mut axes,
            &mut out,
        );
    }
    let all = curves
        .iter()
        .flat_map(|c| &c.points)
        .chain(walls.iter().flatten());
    let bounds = all.fold(None, |b: Option<(V2, V2)>, p| {
        let (lo, hi) = b.unwrap_or(([p[0], p[1]], [p[0], p[1]]));
        Some((
            [lo[0].min(p[0]), lo[1].min(p[1])],
            [hi[0].max(p[0]), hi[1].max(p[1])],
        ))
    });
    let Some((lo, hi)) = bounds else { return out };
    out.bounds = bounds;
    let size = (hi[0] - lo[0]).max(hi[1] - lo[1]).max(tol);
    let walls = Walls::new(&walls, lo, size, tol);

    // What is in front, then what is behind where that is not drawn over it.
    let mut seen: HashSet<Key> = HashSet::new();
    let mut before: Vec<(&Curve, f64, Vec<V2>)> = Vec::new();
    let mut behind = Vec::new();
    for c in &curves {
        let Some(path) = Flat::new(&c.points, 1e-9 * size) else {
            continue;
        };
        let hidden = tidy(walls.hide(&c.points, &path), path.length, 2.0 * tol);
        for (a, b) in others(&hidden, path.length) {
            // Less may be a far rim's chords beside a near one's.
            if b - a > 0.1 * path.length {
                seen.extend(&c.faces);
            }
            before.push((c, b - a, path.piece(a, b)));
        }
        if !matches!(c.of, LineOf::Smooth | LineOf::Thread) {
            behind.extend(hidden.into_iter().map(|(a, b)| (c, path.piece(a, b))));
        }
    }
    // The longest first, so that scraps fall on what they are scraps of.
    before.sort_by(|a, b| {
        let smooth = |c: &Curve| matches!(c.of, LineOf::Smooth | LineOf::Thread);
        smooth(a.0).cmp(&smooth(b.0)).then(b.1.total_cmp(&a.1))
    });
    let mut drawn = Drawn::new(lo, size, tol);
    for (c, _, points) in before {
        if drawn.covers(&points) {
            continue;
        }
        drawn.add(&points);
        out.lines.push(ProjectedLine {
            of: c.of,
            points,
            round: c.round,
        });
    }
    for (c, points) in behind {
        let Some(path) = Flat::new(&points, 1e-9 * size) else {
            continue;
        };
        let over = tidy(drawn.over(&points, &path), path.length, 4.0 * tol);
        for (a, b) in others(&over, path.length) {
            let points = path.piece(a, b);
            drawn.add(&points);
            out.lines.push(ProjectedLine {
                of: LineOf::Hidden,
                points,
                round: c.round,
            });
        }
    }
    out.axes = merged(
        axes.into_iter()
            .map(|(a, face)| a.told(!seen.contains(&face))),
        tol,
    );
    out
}

/// A round face, by its part's number and its own, seen along its axis or
/// not.
type Key = (usize, usize, bool);

struct Curve {
    of: LineOf,
    /// The round faces it shows are there: its own, or those whose rim it is.
    faces: Vec<Key>,
    /// In the view's x and y, z towards the eye.
    points: Vec<V3>,
    round: Option<(V2, f64)>,
}

#[allow(clippy::too_many_arguments)]
fn gather(
    s: &Shown,
    number: usize,
    look: &Frame,
    options: &ProjectOptions,
    curves: &mut Vec<Curve>,
    walls: &mut Vec<[V3; 3]>,
    axes: &mut Vec<(Axis, Key)>,
    out: &mut Projection,
) {
    let tol = options.tolerance;
    let body = &s.part.body;
    // The view brought to the part, so that the part stays as it is.
    let look = s.pose.undone(look);
    let n = look.normal();
    let to = |p: V3| {
        let d = v3::sub(p, look.origin);
        [v3::dot(d, look.x), v3::dot(d, look.y), v3::dot(d, n)]
    };
    let (mesh, _, face_of) = body.tessellate_faces(tol);
    let tris = triangles(&mesh, &Matrix4::identity());
    let size = body
        .vertices()
        .iter()
        .flatten()
        .fold(0.0f64, |a, c| a.max(c.abs()));
    let cut_at = options.cut.map(|_| 1e-7 * size);
    let mut add = |of: LineOf, faces: &[Key], points: Vec<V3>, round| {
        for points in kept(points, cut_at) {
            curves.push(Curve {
                of,
                faces: faces.to_vec(),
                points,
                round,
            });
        }
    };

    if let Some(spacing) = options.cut {
        let c = cut(&mesh, &Matrix4::identity(), look.origin, v3::scale(n, -1.0));
        for ring in &c.outlines {
            let mut points: Vec<V3> = ring.iter().map(|&p| flat(to(p))).collect();
            points.push(points[0]);
            add(LineOf::Visible, &[], points, None);
        }
        walls.extend(c.cap.iter().map(|t| t.map(|p| flat(to(p)))));
        let turn = if number.is_multiple_of(2) { 1.0 } else { 3.0 };
        let turn = turn * std::f64::consts::FRAC_PI_4;
        let spacing = spacing * [1.0, 1.0, 0.7, 0.7][number % 4];
        let along = v3::add(v3::scale(look.x, turn.cos()), v3::scale(look.y, turn.sin()));
        let lines = c.hatch(spacing, c.angle_of(along));
        let two = |p: V3| {
            let p = to(p);
            [p[0], p[1]]
        };
        out.hatch.extend(lines.iter().map(|l| l.map(two)));
    }
    for (t, _) in &tris {
        clipped(t.map(to), cut_at.is_some(), walls);
    }

    // The solid's own edges.
    let mut beside: Vec<Vec<usize>> = vec![Vec::new(); body.edges().len()];
    for (f, face) in body.faces().iter().enumerate() {
        face.edges.iter().for_each(|&e| beside[e].push(f));
    }
    let normal = |f: usize, p: V3| {
        let face = &body.faces()[f];
        let surface = &body.surfaces()[face.surface];
        let (u, v) = surface.invert(p)?;
        let m = v3::normalize(surface.normal(u, v)?)?;
        Some(if face.flipped { v3::scale(m, -1.0) } else { m })
    };
    for (i, e) in body.edges().iter().enumerate() {
        let points: Vec<V3> = e.vertices.iter().map(|&v| body.vertices()[v]).collect();
        let mut of = LineOf::Visible;
        if let [a, b] = beside[i][..] {
            // A seam is no edge.
            if a == b {
                continue;
            }
            let step = (points.len() / 4).max(1);
            let two = points
                .iter()
                .step_by(step)
                .map(|&p| (normal(a, p), normal(b, p)));
            let two: Vec<_> = two.collect();
            let smooth = two
                .iter()
                .all(|t| matches!(t, (Some(a), Some(b)) if v3::dot(*a, *b) > 1.0 - 1e-6));
            // One where both faces turn away is their outline as well.
            let turns = two
                .iter()
                .all(|t| t.0.is_some_and(|a| v3::dot(a, n).abs() < 1e-6));
            if smooth && !turns {
                of = LineOf::Smooth;
            }
        }
        let round = circle_of(&points, 1e-6 * size.max(tol))
            .filter(|c| v3::dot(c.1, n).abs() > 1.0 - 1e-9)
            .map(|(c, _, r)| {
                let c = to(c);
                ([c[0], c[1]], r)
            });
        let rims: Vec<Key> = beside[i].iter().map(|&f| (number, f, true)).collect();
        add(of, &rims, points.into_iter().map(to).collect(), round);
    }

    for (f, line) in outlines(&tris, &face_of, s.part, n, &normal) {
        add(
            LineOf::Visible,
            &[(number, f, false)],
            line.into_iter().map(to).collect(),
            None,
        );
    }

    for t in s.part.threads.iter().filter(|t| !t.modelled) {
        for line in marks(t, n, tol) {
            let line = line.into_iter().map(to).collect();
            add(LineOf::Thread, &[], line, None);
        }
    }

    for (f, face) in body.faces().iter().enumerate() {
        let Surface::Cylinder {
            origin,
            axis,
            radius,
            ..
        } = body.surfaces()[face.surface]
        else {
            continue;
        };
        let rim = |&e: &usize| {
            body.edges()[e].closed
                && beside[e]
                    .iter()
                    .any(|&f| body.faces()[f].surface != face.surface)
        };
        if !(face.u_wraps || face.edges.iter().any(rim)) {
            continue;
        }
        let along = face
            .edges
            .iter()
            .flat_map(|&e| &body.edges()[e].vertices)
            .map(|&v| v3::dot(v3::sub(body.vertices()[v], origin), axis));
        let (lo, hi) = along.fold((f64::MAX, f64::MIN), |a, t| (a.0.min(t), a.1.max(t)));
        if lo >= hi {
            continue;
        }
        let [a, b] = [lo, hi].map(|t| to(v3::add(origin, v3::scale(axis, t))));
        // In front of the cut, it is gone.
        if cut_at.is_some_and(|e| a[2].min(b[2]) > e) {
            continue;
        }
        let end = v3::dot(axis, n).abs();
        if end > 1.0 - 1e-9 {
            let at = [a[0], a[1]];
            axes.push((
                Axis::End {
                    at,
                    radius,
                    hidden: true,
                },
                (number, f, true),
            ));
        } else if end < 1e-6 {
            let (from, to) = ([a[0], a[1]], [b[0], b[1]]);
            // One the cut goes through is in the open.
            let hidden = !(cut_at.is_some() && a[2].abs() <= tol);
            axes.push((Axis::Side { from, to, hidden }, (number, f, false)));
        }
    }
}

/// The lines that stand for a thread seen against `n`, on the solid's surface
/// where that is in front of them.
fn marks(t: &Threaded, n: V3, tolerance: f64) -> Vec<Vec<V3>> {
    let Some(axis) = v3::normalize(v3::sub(t.to, t.from)) else {
        return Vec::new();
    };
    let r = t.depth_radius();
    let along = v3::dot(axis, n);
    if along.abs() > 1.0 - 1e-9 {
        // Seen at the end nearer to the eye.
        let at = if along < 0.0 { t.from } else { t.to };
        let x = crate::nurbs::construct::perpendicular(n);
        let y = v3::cross(n, x);
        let n = ((FRAC_PI_2 * 3.0) / (8.0 * tolerance / r).sqrt().min(0.3)).ceil() as usize;
        let on = |i: usize| {
            let (s, c) = (0.2 + 3.0 * FRAC_PI_2 * i as f64 / n as f64).sin_cos();
            v3::add(at, v3::add(v3::scale(x, r * c), v3::scale(y, r * s)))
        };
        return vec![(0..=n).map(on).collect()];
    }
    let Some(across) = v3::normalize(v3::cross(axis, n)).filter(|_| along.abs() < 1e-6) else {
        // Aslant, there is no usual way to show one.
        return Vec::new();
    };
    // On a rod, up to its surface; in a hole, where a cut shows it.
    let up = if t.inside {
        0.0
    } else {
        (0.25 * t.diameter * t.diameter - r * r).max(0.0).sqrt()
    };
    let line = |side: f64| {
        let by = v3::add(v3::scale(across, side * r), v3::scale(n, up));
        [t.from, t.to].map(|p| v3::add(p, by)).to_vec()
    };
    let mut out = vec![line(1.0), line(-1.0)];
    if !t.whole {
        let far = 0.5 * t.diameter;
        let end = |side: f64| v3::add(t.to, v3::scale(across, side * far));
        let mut stop = vec![end(-1.0), end(1.0)];
        if !t.inside {
            stop = (0..=16)
                .map(|i| {
                    let (s, c) = (PI * f64::from(i) / 16.0).sin_cos();
                    let by = v3::add(v3::scale(across, far * c), v3::scale(n, far * s));
                    v3::add(t.to, by)
                })
                .collect();
        }
        out.push(stop);
    }
    out
}

fn flat(p: V3) -> V3 {
    [p[0], p[1], 0.0]
}

/// The pieces of a line not in front of the cut.
fn kept(points: Vec<V3>, cut: Option<f64>) -> Vec<Vec<V3>> {
    let Some(within) = cut else {
        return vec![points];
    };
    let mut out: Vec<Vec<V3>> = Vec::new();
    let mut open = false;
    let there = |p: V3| p[2] <= within;
    for (i, &p) in points.iter().enumerate() {
        if i > 0 && there(points[i - 1]) != there(p) {
            let a = points[i - 1];
            let t = a[2] / (a[2] - p[2]);
            let mid = flat(v3::add(a, v3::scale(v3::sub(p, a), t.clamp(0.0, 1.0))));
            if !open {
                out.push(Vec::new());
            }
            if let Some(l) = out.last_mut() {
                l.push(mid);
            }
            open = !open;
        }
        if there(p) {
            if !open {
                out.push(Vec::new());
                open = true;
            }
            if let Some(l) = out.last_mut() {
                l.push(p);
            }
        }
    }
    out
}

/// What of a triangle is not in front of the cut.
fn clipped(t: [V3; 3], cut: bool, out: &mut Vec<[V3; 3]>) {
    if !cut || t.iter().all(|p| p[2] <= 0.0) {
        out.push(t);
        return;
    }
    let mut ring: Vec<V3> = Vec::with_capacity(4);
    for i in 0..3 {
        let (a, b) = (t[i], t[(i + 1) % 3]);
        if a[2] <= 0.0 {
            ring.push(a);
        }
        if (a[2] <= 0.0) != (b[2] <= 0.0) {
            ring.push(v3::add(a, v3::scale(v3::sub(b, a), a[2] / (a[2] - b[2]))));
        }
    }
    for i in 2..ring.len() {
        out.push([ring[0], ring[i - 1], ring[i]]);
    }
}

type Bits = [u64; 3];

/// Where round faces turn away from a viewer looking against `n`.
fn outlines(
    tris: &[([V3; 3], usize)],
    face_of: &[u32],
    part: &Part,
    n: V3,
    normal: &dyn Fn(usize, V3) -> Option<V3>,
) -> Vec<(usize, Vec<V3>)> {
    let body = &part.body;
    let bits = |p: V3| p.map(|c| (c + 0.0).to_bits());
    let mut facing: HashMap<(usize, Bits), Option<f64>> = HashMap::new();
    type End = (usize, Bits, Bits);
    let mut pieces: Vec<[(End, V3); 2]> = Vec::new();
    for (t, i) in tris {
        let f = face_of[*i] as usize;
        let surface = &body.surfaces()[body.faces()[f].surface];
        if matches!(surface, Surface::Plane { .. }) {
            continue;
        }
        let mut side = |p: V3| {
            *facing.entry((f, bits(p))).or_insert_with(|| {
                let d = v3::dot(normal(f, p)?, n);
                // Square to the view but for rounding is neither side.
                Some(if d.abs() < 1e-6 { 0.0 } else { d })
            })
        };
        let [Some(a), Some(b), Some(c)] = t.map(&mut side) else {
            continue;
        };
        let s = [a, b, c];
        let mut ends = Vec::with_capacity(2);
        for k in 0..3 {
            let m = (k + 1) % 3;
            if (s[k] >= 0.0) == (s[m] >= 0.0) {
                continue;
            }
            // Always from the same end, so that neighbours agree.
            let (k, m) = if bits(t[k]) <= bits(t[m]) {
                (k, m)
            } else {
                (m, k)
            };
            let p = v3::add(t[k], v3::scale(v3::sub(t[m], t[k]), s[k] / (s[k] - s[m])));
            // Out from the triangle to the face itself.
            let p = surface.invert(p).map_or(p, |(u, v)| surface.point(u, v));
            ends.push(((f, bits(t[k]), bits(t[m])), p));
        }
        if let [a, b] = ends[..] {
            pieces.push([a, b]);
        }
    }
    // End to end.
    let mut at: HashMap<End, Vec<usize>> = HashMap::new();
    for (i, p) in pieces.iter().enumerate() {
        p.iter().for_each(|e| at.entry(e.0).or_default().push(i));
    }
    let mut used = vec![false; pieces.len()];
    let mut out = Vec::new();
    for i in 0..pieces.len() {
        if used[i] {
            continue;
        }
        used[i] = true;
        let [a, b] = pieces[i];
        let mut halves = [vec![a.1], vec![b.1]];
        for (half, mut end) in halves.iter_mut().zip([a.0, b.0]) {
            while let Some(&j) = at[&end].iter().find(|&&j| !used[j]) {
                used[j] = true;
                let [p, q] = pieces[j];
                let next = if p.0 == end { q } else { p };
                half.push(next.1);
                end = next.0;
            }
        }
        let [mut line, rest] = halves;
        line.reverse();
        line.extend(rest);
        out.push((a.0 .0, line));
    }
    out
}

/// A line as seen, by how far along it.
struct Flat {
    points: Vec<V2>,
    /// How far along each point is.
    at: Vec<f64>,
    length: f64,
}

impl Flat {
    fn new<const N: usize>(p: &[[f64; N]], least: f64) -> Option<Flat> {
        let points: Vec<V2> = p.iter().map(|p| [p[0], p[1]]).collect();
        let mut at = vec![0.0; points.len()];
        for i in 1..points.len() {
            at[i] = at[i - 1] + apart(points[i - 1], points[i]);
        }
        let length = *at.last()?;
        (length > least).then_some(Flat { points, at, length })
    }

    fn piece(&self, a: f64, b: f64) -> Vec<V2> {
        let on = |s: f64| {
            let i = self
                .at
                .partition_point(|&t| t < s)
                .clamp(1, self.at.len() - 1);
            let (lo, hi) = (self.at[i - 1], self.at[i]);
            let t = if hi > lo { (s - lo) / (hi - lo) } else { 0.0 };
            lerp(self.points[i - 1], self.points[i], t.clamp(0.0, 1.0))
        };
        let mut out = vec![on(a)];
        let inside = self.points.iter().zip(&self.at);
        out.extend(inside.filter(|p| *p.1 > a && *p.1 < b).map(|p| *p.0));
        out.push(on(b));
        out.dedup();
        out
    }
}

fn apart(a: V2, b: V2) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

fn lerp(a: V2, b: V2, t: f64) -> V2 {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

/// Stretches in order and joined, with none shorter than `least`, nor a gap.
fn tidy(mut v: Vec<(f64, f64)>, length: f64, least: f64) -> Vec<(f64, f64)> {
    let least = least.min(length / 2.0);
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<(f64, f64)> = Vec::new();
    for (a, b) in v {
        match out.last_mut() {
            Some(l) if a - l.1 <= least => l.1 = l.1.max(b),
            _ => out.push((a, b)),
        }
    }
    for s in &mut out {
        if s.0 <= least {
            s.0 = 0.0;
        }
        if s.1 >= length - least {
            s.1 = length;
        }
    }
    out.retain(|s| s.1 - s.0 > least);
    out
}

/// The rest of the line.
fn others(v: &[(f64, f64)], length: f64) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    let mut from = 0.0;
    for &(a, b) in v {
        if a > from {
            out.push((from, a));
        }
        from = b;
    }
    if from < length {
        out.push((from, length));
    }
    out
}

/// Where along 0 to 1 every `a + b t` is at least 0.
fn while_all(f: &[(f64, f64)]) -> Option<(f64, f64)> {
    let (mut lo, mut hi) = (0.0f64, 1.0f64);
    for &(a, b) in f {
        if b == 0.0 {
            if a < 0.0 {
                return None;
            }
        } else if b > 0.0 {
            lo = lo.max(-a / b);
        } else {
            hi = hi.min(-a / b);
        }
    }
    (lo < hi).then_some((lo, hi))
}

/// Things by where they are on a grid.
struct Grid {
    lo: V2,
    step: f64,
    n: usize,
    cells: Vec<Vec<u32>>,
}

impl Grid {
    fn new(lo: V2, size: f64, count: usize) -> Grid {
        let n = ((count as f64).sqrt() as usize).clamp(1, 256);
        Grid {
            lo,
            step: size * (1.0 + 1e-9) / n as f64,
            n,
            cells: vec![Vec::new(); n * n],
        }
    }

    fn cells(&self, lo: V2, hi: V2) -> impl Iterator<Item = usize> + use<> {
        let c = |v: f64, k: usize| {
            (((v - self.lo[k]) / self.step).floor().max(0.0) as usize).min(self.n - 1)
        };
        let (x, y, n) = (c(lo[0], 0)..=c(hi[0], 0), c(lo[1], 1)..=c(hi[1], 1), self.n);
        y.flat_map(move |y| x.clone().map(move |x| y * n + x))
    }

    fn add(&mut self, i: usize, lo: V2, hi: V2) {
        for c in self.cells(lo, hi) {
            self.cells[c].push(i as u32);
        }
    }

    /// What is in the cells along a line, once each.
    fn near(&self, a: V2, b: V2, by: f64, out: &mut Vec<u32>) {
        out.clear();
        let steps = ((apart(a, b) / self.step).ceil() as usize).max(1);
        for i in 0..steps {
            let p = lerp(a, b, i as f64 / steps as f64);
            let q = lerp(a, b, (i + 1) as f64 / steps as f64);
            let lo = [p[0].min(q[0]) - by, p[1].min(q[1]) - by];
            let hi = [p[0].max(q[0]) + by, p[1].max(q[1]) + by];
            for c in self.cells(lo, hi) {
                out.extend(&self.cells[c]);
            }
        }
        out.sort_unstable();
        out.dedup();
    }
}

struct Wall {
    /// Each side as `a x + b y + c`, at least 0 inside.
    sides: [V3; 3],
    /// The plane, z of its normal towards the eye.
    normal: V3,
    at: f64,
}

/// The triangles that can hide things.
struct Walls {
    walls: Vec<Wall>,
    grid: Grid,
    /// How far behind a wall a thing is to be hidden by it.
    behind: f64,
    reach: f64,
}

impl Walls {
    fn new(tris: &[[V3; 3]], lo: V2, size: f64, tol: f64) -> Walls {
        // Neighbours overlap by a rounding, so that nothing shows between.
        let reach = 1e-6 * size;
        let mut grid = Grid::new(lo, size, tris.len());
        let mut walls = Vec::new();
        for t in tris {
            let m = v3::cross(v3::sub(t[1], t[0]), v3::sub(t[2], t[0]));
            let Some(m) = v3::normalize(m) else { continue };
            // Edge on, it hides nothing.
            if m[2].abs() < 1e-5 {
                continue;
            }
            let sign = m[2].signum();
            let mut sides = [[0.0; 3]; 3];
            let mut least = f64::MAX;
            for k in 0..3 {
                let (a, b, c) = (t[k], t[(k + 1) % 3], t[(k + 2) % 3]);
                let l = (b[0] - a[0]).hypot(b[1] - a[1]).max(f64::MIN_POSITIVE);
                let w = [-(b[1] - a[1]) * sign / l, (b[0] - a[0]) * sign / l];
                sides[k] = [w[0], w[1], -(w[0] * a[0] + w[1] * a[1])];
                least = least.min(w[0] * c[0] + w[1] * c[1] + sides[k][2]);
            }
            // A sliver made wider would be much longer too.
            if least > 20.0 * reach {
                sides.iter_mut().for_each(|s| s[2] += reach);
            }
            let normal = v3::scale(m, sign);
            let [x, y] = [0, 1].map(|k| t.map(|p| p[k]));
            let least = |v: [f64; 3]| v.into_iter().fold(f64::MAX, f64::min);
            let most = |v: [f64; 3]| v.into_iter().fold(f64::MIN, f64::max);
            grid.add(
                walls.len(),
                [least(x) - reach, least(y) - reach],
                [most(x) + reach, most(y) + reach],
            );
            walls.push(Wall {
                sides,
                normal,
                at: v3::dot(normal, t[0]),
            });
        }
        Walls {
            walls,
            grid,
            behind: 4.0 * tol,
            reach,
        }
    }

    /// The stretches of a line that are behind something.
    fn hide(&self, points: &[V3], path: &Flat) -> Vec<(f64, f64)> {
        let mut out = Vec::new();
        let mut near = Vec::new();
        for i in 1..points.len() {
            let (p, q) = (points[i - 1], points[i]);
            let (from, to) = (path.at[i - 1], path.at[i]);
            if to <= from {
                continue;
            }
            self.grid
                .near([p[0], p[1]], [q[0], q[1]], self.reach, &mut near);
            for &w in &near {
                let w = &self.walls[w as usize];
                let line = |f: &dyn Fn(V3) -> f64| (f(p), f(q) - f(p));
                let [a, b, c] = w.sides.map(|s| line(&|p| s[0] * p[0] + s[1] * p[1] + s[2]));
                let d = line(&|p| w.at - v3::dot(w.normal, p) - self.behind);
                if let Some((s, t)) = while_all(&[a, b, c, d]) {
                    out.push((from + (to - from) * s, from + (to - from) * t));
                }
            }
        }
        out
    }
}

/// The lines drawn so far.
struct Drawn {
    lines: Vec<[V2; 2]>,
    grid: Grid,
    within: f64,
}

impl Drawn {
    fn new(lo: V2, size: f64, tol: f64) -> Drawn {
        Drawn {
            lines: Vec::new(),
            grid: Grid::new(lo, size, 4096),
            within: 2.0 * tol,
        }
    }

    fn add(&mut self, points: &[V2]) {
        for w in points.windows(2) {
            let (a, b) = (w[0], w[1]);
            let lo = [a[0].min(b[0]), a[1].min(b[1])];
            let hi = [a[0].max(b[0]), a[1].max(b[1])];
            self.grid.add(self.lines.len(), lo, hi);
            self.lines.push([a, b]);
        }
    }

    /// The stretches of a line that fall on ones drawn.
    fn over(&self, points: &[V2], path: &Flat) -> Vec<(f64, f64)> {
        let mut out = Vec::new();
        let mut near = Vec::new();
        for i in 1..points.len() {
            let (p, q) = (points[i - 1], points[i]);
            let l = apart(p, q);
            if l == 0.0 {
                continue;
            }
            self.grid.near(p, q, self.within, &mut near);
            for &k in &near {
                let [a, b] = self.lines[k as usize];
                let m = apart(a, b);
                if m == 0.0 {
                    continue;
                }
                let u = [(b[0] - a[0]) / m, (b[1] - a[1]) / m];
                let across = |p: V2| (p[0] - a[0]) * -u[1] + (p[1] - a[1]) * u[0];
                let along = |p: V2| (p[0] - a[0]) * u[0] + (p[1] - a[1]) * u[1];
                let (c, dc) = (across(p), across(q) - across(p));
                if dc.abs() > 0.1 * l {
                    continue;
                }
                let (s, ds) = (along(p), along(q) - along(p));
                let w = self.within;
                let inside = [(w - c, -dc), (w + c, dc), (s + w, ds), (m + w - s, -ds)];
                if let Some((s, t)) = while_all(&inside) {
                    let (from, to) = (path.at[i - 1], path.at[i]);
                    out.push((from + (to - from) * s, from + (to - from) * t));
                }
            }
        }
        out
    }

    fn covers(&self, points: &[V2]) -> bool {
        let Some(path) = Flat::new(points, 0.0) else {
            return true;
        };
        let over = tidy(self.over(points, &path), path.length, self.within);
        others(&over, path.length).is_empty()
    }
}

/// Each middle once: the widest of those about a point, and one line for
/// those on it.
fn merged(all: impl Iterator<Item = Axis>, tol: f64) -> Vec<Axis> {
    let mut out: Vec<Axis> = Vec::new();
    for mut a in all {
        // Taken out and joined for as long as one fits.
        while let Some((i, j)) = out
            .iter()
            .enumerate()
            .find_map(|(i, b)| Some((i, joined(&a, b, tol)?)))
        {
            out.swap_remove(i);
            a = j;
        }
        out.push(a);
    }
    out
}

impl Axis {
    /// Hidden only if it was, and is.
    fn told(mut self, is: bool) -> Axis {
        match &mut self {
            Axis::End { hidden, .. } | Axis::Side { hidden, .. } => *hidden &= is,
        }
        self
    }
}

fn joined(a: &Axis, b: &Axis, tol: f64) -> Option<Axis> {
    let hidden = a.is_hidden() && b.is_hidden();
    match (*a, *b) {
        (
            Axis::End { at, radius, .. },
            Axis::End {
                at: p, radius: r, ..
            },
        ) => (apart(at, p) <= tol).then_some(Axis::End {
            at,
            radius: radius.max(r),
            hidden,
        }),
        (Axis::Side { from, to, .. }, Axis::Side { from: p, to: q, .. }) => {
            let l = apart(from, to);
            let u = [(to[0] - from[0]) / l, (to[1] - from[1]) / l];
            let d = |p: V2| [p[0] - from[0], p[1] - from[1]];
            let off = |p: V2| (d(p)[0] * -u[1] + d(p)[1] * u[0]).abs();
            let on = |p: V2| d(p)[0] * u[0] + d(p)[1] * u[1];
            let (lo, hi) = (on(p).min(on(q)), on(p).max(on(q)));
            let one = off(p) <= tol && off(q) <= tol && lo <= l + tol && hi >= -tol;
            one.then(|| Axis::Side {
                from: lerp(from, to, lo.min(0.0) / l),
                to: lerp(from, to, hi.max(l) / l),
                hidden,
            })
        }
        _ => None,
    }
}
