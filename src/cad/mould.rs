//! Mould tools: where a part parts, and the two halves that make it.

use super::build::{extrude, Frame};
use super::history::{Combine, FaceName, FacePart, FeatureId, History, Part};
use super::profile::{Profile, Segment, SegmentShape};
use super::rib::pieces;
use super::sketch::CurveId;
use super::CadError;
use crate::brep::Body;
use crate::math::Matrix4;
use crate::nurbs::{v3, V3};

/// Which way a face looks, seen along the way a mould opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Facing {
    /// Towards the half that lifts off.
    Up,
    Down,
    /// Stretch it: without draft, it drags as the mould opens.
    Wall,
    /// Some of it up and some of it down.
    Both,
}

/// How a part's faces lie to the way a mould opens.
#[derive(Debug, Clone, Default)]
pub struct Parting {
    /// One for each face.
    pub faces: Vec<Facing>,
    /// For each face, the least angle between it and the way of opening, in
    /// radians: its draft. 0 for one that looks both ways.
    pub draft: Vec<f64>,
    /// The lines between what looks up and what does not, and between what
    /// looks down and what does not: edges, and lines across round faces.
    pub lines: Vec<Vec<V3>>,
}

fn fail<T>(m: impl Into<String>) -> Result<T, CadError> {
    Err(CadError(m.into()))
}

/// A turn of less than this from upright is upright.
const UPRIGHT: f64 = 1e-4;

/// Looks at a part along `pull`, the way a mould opens.
///
/// ```
/// use threers::brep::Body;
/// use threers::cad::{parting, Facing};
///
/// let ball = Body::sphere([0.0; 3], 5.0);
/// let p = parting(&ball, [0.0, 0.0, 1.0], 1e-3).unwrap();
/// assert_eq!(p.faces, [Facing::Both]);
/// // It parts round its middle.
/// assert!(p.lines.iter().flatten().all(|p| p[2].abs() < 0.1));
/// ```
pub fn parting(body: &Body, pull: V3, tolerance: f64) -> Result<Parting, CadError> {
    let up = v3::normalize(pull).ok_or_else(|| CadError("a mould opens some way".into()))?;
    let mut fine = body.clone();
    fine.refine_edges(tolerance);
    let (mesh, _, of) = fine.tessellate_faces(tolerance);
    let (Some(p), Some(index)) = (mesh.get_attribute("position"), mesh.index.as_ref()) else {
        return fail("the part has no surface");
    };
    let at = |i: u32| [0, 1, 2].map(|k| p.array[i as usize * 3 + k] as f64);
    // How far each corner looks up, by the face's own surface.
    let looks = |f: usize, p: V3| -> Option<f64> {
        let face = &body.faces()[f];
        let s = &body.surfaces()[face.surface];
        let n = s.invert(p).and_then(|(u, v)| s.normal(u, v))?;
        Some(v3::dot(n, up) * if face.flipped { -1.0 } else { 1.0 })
    };
    let n = body.faces().len();
    let mut span = vec![(f64::MAX, f64::MIN); n];
    let mut lines = Vec::new();
    for (t, &f) in index.as_chunks::<3>().0.iter().zip(&of) {
        let f = f as usize;
        let c = t.map(at);
        let d = c.map(|p| looks(f, p));
        for d in d.iter().flatten() {
            span[f] = (span[f].0.min(*d), span[f].1.max(*d));
        }
        // Where it turns from up to down.
        if let [Some(a), Some(b), Some(e)] = d {
            let d = [a, b, e];
            let cross: Vec<V3> = (0..3)
                .filter_map(|k| {
                    let (i, j) = (k, (k + 1) % 3);
                    let up = |x: f64| x > 0.0;
                    (up(d[i]) != up(d[j]) && (d[i] - d[j]).abs() > UPRIGHT).then(|| {
                        let t = d[i] / (d[i] - d[j]);
                        v3::add(c[i], v3::scale(v3::sub(c[j], c[i]), t))
                    })
                })
                .collect();
            if let [a, b] = cross[..] {
                lines.push((f, vec![a, b]));
            }
        }
    }
    let faces: Vec<Facing> = span
        .iter()
        .map(|&(lo, hi)| match (lo < -UPRIGHT, hi > UPRIGHT) {
            (true, true) => Facing::Both,
            (true, false) => Facing::Down,
            (false, true) => Facing::Up,
            (false, false) => Facing::Wall,
        })
        .collect();
    let draft = (span.iter().zip(&faces))
        .map(|(&(lo, hi), f)| match f {
            Facing::Both | Facing::Wall => 0.0,
            _ => lo.abs().min(hi.abs()).min(1.0).asin(),
        })
        .collect();
    let mut out: Vec<Vec<V3>> = lines
        .into_iter()
        .filter(|l| faces[l.0] == Facing::Both)
        .map(|l| l.1)
        .collect();
    for (e, uses) in super::reshape::edge_faces(body).iter().enumerate() {
        let &[a, b] = &uses[..] else { continue };
        let middle = {
            let v = &body.edges()[e].vertices;
            body.vertices()[v[v.len() / 2]]
        };
        // A face that looks both ways looks one at this edge.
        let side = |f: usize| match faces[f] {
            Facing::Both => match looks(f, middle).unwrap_or(0.0) {
                d if d > UPRIGHT => Facing::Up,
                d if d < -UPRIGHT => Facing::Down,
                _ => Facing::Wall,
            },
            other => other,
        };
        if side(a) != side(b) {
            let v = body.edges()[e].vertices.iter();
            out.push(v.map(|&v| body.vertices()[v]).collect());
        }
    }
    Ok(Parting {
        faces,
        draft,
        lines: chained(out, 1e-6 * super::reshape::size_of(body.vertices())),
    })
}

/// Short lines end to end as long ones.
fn chained(mut rest: Vec<Vec<V3>>, within: f64) -> Vec<Vec<V3>> {
    let mut out = Vec::new();
    while let Some(mut line) = rest.pop() {
        loop {
            let (a, b) = (line[0], line[line.len() - 1]);
            if line.len() > 2 && v3::dist(a, b) <= within {
                break;
            }
            let meets = |p: V3, q: V3| v3::dist(p, q) <= within;
            let Some(i) = rest.iter().position(|l| {
                let (p, q) = (l[0], l[l.len() - 1]);
                meets(b, p) || meets(b, q) || meets(a, p) || meets(a, q)
            }) else {
                break;
            };
            let mut l = rest.swap_remove(i);
            if meets(b, l[l.len() - 1]) || meets(a, l[0]) {
                l.reverse();
            }
            if meets(b, l[0]) {
                line.extend(&l[1..]);
            } else {
                l.pop();
                l.extend(line);
                line = l;
            }
        }
        out.push(line);
    }
    out
}

/// What a mould is made to.
#[derive(Debug, Clone, PartialEq)]
pub struct MouldOptions {
    /// The way the cavity lifts off.
    pub pull: V3,
    /// How much of the block there is beyond the part: at its sides, above it
    /// and below it.
    pub margins: [f64; 3],
    /// How much the part shrinks as it cools, as a share of its size: it is
    /// made that much larger.
    pub shrink: f64,
    /// How far along `pull` from the origin the halves meet, on the part as it
    /// is given. `None` tries the heights of the part's parting lines, the
    /// lowest first.
    pub height: Option<f64>,
    /// The ways in which parts of the mould may slide out to the side before
    /// it opens, for what would hold it otherwise. With none an undercut is
    /// refused; for a groove all round give two that are opposite.
    pub slides: Vec<V3>,
    /// The ways in which lifters may go: up with the part as it is pushed
    /// out of the core, and leaning to one side, so that they come out of
    /// what holds the core from inside the part. Each leans from the pull by
    /// more than nothing and less than a right angle.
    pub lifters: Vec<V3>,
    /// Where the halves meet, if that is not in a plane.
    pub line: Option<PartingLine>,
}

/// Where the halves of a mould meet, seen from the side: a line of straight
/// stretches and arcs, the same all the way across the mould.
///
/// Its points are `[along, up]`: how far along [`across`](Self::across) from
/// the origin, and how far along the pull. It goes on level from its first
/// point to one side of the block and from its last point to the other, and
/// never turns back: above each place along it there is one height.
#[derive(Debug, Clone, PartialEq)]
pub struct PartingLine {
    /// The way the line runs, seen from above. What of it is along the pull
    /// does not count.
    pub across: V3,
    pub from: [f64; 2],
    pub then: Vec<Stretch>,
}

/// The next stretch of a [`PartingLine`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Stretch {
    /// Straight to a point.
    To([f64; 2]),
    /// Round an arc through a point to another.
    Arc { through: [f64; 2], to: [f64; 2] },
}

impl MouldOptions {
    /// Opening along `pull`, with a block `margin` larger all round.
    pub fn new(pull: V3, margin: f64) -> MouldOptions {
        MouldOptions {
            pull,
            margins: [margin; 3],
            shrink: 0.0,
            height: None,
            slides: Vec::new(),
            lifters: Vec::new(),
            line: None,
        }
    }
}

/// A part of a mould that comes out to the side before it opens.
#[derive(Debug, Clone)]
pub struct Slide {
    pub body: Body,
    /// The way it goes, of length 1.
    pub way: V3,
    /// It is a lifter: it goes this way through the core while the part is
    /// pushed out, and so sideways out of the part.
    pub lifts: bool,
}

/// The two halves of a mould, and what slides out of them.
#[derive(Debug, Clone)]
pub struct Mould {
    /// The half that lifts off.
    pub cavity: Body,
    /// The half that stays, with all that is under the part.
    pub core: Body,
    /// The part as it is in the mould: larger by what it shrinks.
    pub part: Body,
    /// Where they meet, along the pull, but for steps; with a
    /// [`PartingLine`], where that starts.
    pub height: f64,
    pub slides: Vec<Slide>,
}

/// Cuts a block into the two halves of a mould for a part.
///
/// The halves meet in a plane outside the part, with flat steps up or down
/// from it where the part needs them; inside the part they meet wherever its
/// holes need them to. Each half must come off in a straight line. What would
/// hold them, an undercut, is made by a slide if
/// [`slides`](MouldOptions::slides) has a way for it, or by a lifter if
/// [`lifters`](MouldOptions::lifters) has, and otherwise refused: the error
/// says which faces it is. With a [`line`](MouldOptions::line) the halves
/// meet along that and not in a plane.
///
/// ```
/// use threers::brep::{Body, BooleanOp};
/// use threers::cad::{mass, mould, MouldOptions};
///
/// // A cup, open downwards.
/// let outer = Body::cylinder([0.0; 3], [0.0, 0.0, 1.0], 10.0, 20.0);
/// let inner = Body::cylinder([0.0, 0.0, -1.0], [0.0, 0.0, 1.0], 8.0, 19.0);
/// let cup = outer.boolean(&inner, BooleanOp::Difference, 1e-2).unwrap();
///
/// let m = mould(&cup, &MouldOptions::new([0.0, 0.0, 1.0], 5.0), 1e-2)?;
/// // They meet at the rim, and the core fills the cup.
/// assert!(m.height.abs() < 1e-6);
/// let volume = |b| mass(b, 1e-2).unwrap().volume;
/// let core = 30.0 * 30.0 * 5.0 + std::f64::consts::PI * 64.0 * 18.0;
/// assert!((volume(&m.core) / core - 1.0).abs() < 1e-3);
/// // All that is not mould is part.
/// let block = 30.0 * 30.0 * 30.0;
/// assert!(((volume(&m.core) + volume(&m.cavity) + volume(&cup)) / block - 1.0).abs() < 1e-3);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn mould(part: &Body, o: &MouldOptions, tolerance: f64) -> Result<Mould, CadError> {
    if !(o.shrink > -0.5 && o.shrink < 1.0) {
        return fail("a part shrinks by a share of its size");
    }
    if o.margins.iter().any(|m| !(*m > tolerance && m.is_finite())) {
        return fail("a mould's block is larger than the part all round");
    }
    let grow = 1.0 + o.shrink;
    let part = match grow == 1.0 {
        true => part.clone(),
        false => {
            let mut m = Matrix4::identity();
            for k in 0..3 {
                m.elements[k * 5] = grow as f32;
            }
            let none = || CadError("the part cannot be made larger".into());
            part.transform(&m).ok_or_else(none)?
        }
    };
    let lines = parting(&part, o.pull, tolerance)?;
    let hint = crate::nurbs::construct::perpendicular(o.pull);
    let hint = match o.pull {
        [x, y, _] if x == 0.0 && y == 0.0 => [1.0, 0.0, 0.0],
        _ => hint,
    };
    // A line that is not flat runs along the block's own x.
    let hint = o.line.as_ref().map_or(hint, |l| l.across);
    if o.line.is_some()
        && v3::normalize(v3::cross(o.pull, hint)).is_none_or(|_| v3::norm(hint) < 1e-12)
    {
        return fail("a parting line runs across the way the mould opens");
    }
    let frame = Frame::facing([0.0; 3], o.pull, hint)
        .ok_or_else(|| CadError("a mould opens some way".into()))?;
    let up = frame.normal();
    let (lo, hi) = super::repeat::extent(&part, tolerance);
    // The part's box, seen along the pull.
    let mut fine = part.clone();
    fine.refine_edges(tolerance);
    let tris = fine.solid_triangles(tolerance);
    let mut b = ([f64::MAX; 3], [f64::MIN; 3]);
    for p in tris.iter().flatten() {
        let q = [v3::dot(*p, frame.x), v3::dot(*p, frame.y), v3::dot(*p, up)];
        for k in 0..3 {
            b.0[k] = b.0[k].min(q[k]);
            b.1[k] = b.1[k].max(q[k]);
        }
    }
    let size = v3::dist(lo, hi);
    if tris.is_empty() {
        return fail("the part is not closed");
    }
    let [side, above, below] = o.margins;
    let heights: Vec<f64> = match o.height {
        Some(h) => vec![h * grow],
        None => {
            // Lines in one plane, and the part's own bottom.
            let mut h: Vec<f64> = (lines.lines.iter())
                .filter_map(|l| {
                    let t = l.iter().map(|p| v3::dot(*p, up));
                    let (lo, hi) = t.fold((f64::MAX, f64::MIN), |(a, b), t| (a.min(t), b.max(t)));
                    (hi - lo <= tolerance.max(1e-6 * size)).then_some(0.5 * (lo + hi))
                })
                .chain([b.0[2]])
                .collect();
            h.sort_by(f64::total_cmp);
            h.dedup_by(|a, b| (*a - *b).abs() <= tolerance.max(1e-6 * size));
            h
        }
    };
    let (x0, x1) = (b.0[0] - side, b.1[0] + side);
    let (y0, y1) = (b.0[1] - side, b.1[1] + side);
    let slab = |from: f64, to: f64| -> Result<Part, CadError> {
        let c = [[x0, y0], [x1, y0], [x1, y1], [x0, y1]];
        let outer = (0..4).map(|k| Segment {
            curve: CurveId(k as u64),
            shape: SegmentShape::Line {
                from: c[k],
                to: c[(k + 1) % 4],
            },
        });
        let p = Profile {
            outer: outer.collect(),
            holes: vec![],
        };
        let mut block = Part::from(extrude(&p, &frame, from, to, 0.0, tolerance)?.body);
        block.names.iter_mut().for_each(|n| n.feature = BLOCK);
        Ok(block)
    };
    let work = History::new(tolerance);
    let whole = Part::from(part.clone());
    let mut first = None;
    if let Some(line) = &o.line {
        let line = Curve::new(line, grow, tolerance)?;
        let (least, most) = line.heights();
        let low = (b.0[2] - below).min(least - below);
        let high = (b.1[2] + above).max(most + above);
        // Seen from the side: x along the line, y along the pull.
        let mut sideways = Frame::facing([0.0; 3], v3::cross(frame.x, up), frame.x)
            .ok_or_else(|| CadError("a mould opens some way".into()))?;
        sideways.y = up;
        let deep = v3::dot(sideways.normal(), frame.y);
        let (near, far) = ((y0 * deep).min(y1 * deep), (y0 * deep).max(y1 * deep));
        let mut halves = Vec::new();
        for upper in [true, false] {
            let p = line.half([x0, x1], [low, high], upper)?;
            let mut half = Part::from(extrude(&p, &sideways, near, far, 0.0, tolerance)?.body);
            half.names.iter_mut().for_each(|n| n.feature = BLOCK);
            halves.push(half);
        }
        let halves: [Part; 2] = halves.try_into().expect("there are two");
        let shop = Shop {
            work: &work,
            part: &whole,
            frame: &frame,
            block: ([x0, y0, low], [x1, y1, high]),
            margin: side,
            slides: &o.slides,
            lifters: &o.lifters,
            tolerance,
        };
        let ([cavity, core], slides) = shop.mould(halves)?;
        return Ok(Mould {
            cavity: cavity.body,
            core: core.body,
            part,
            height: line.from[1] / grow,
            slides,
        });
    }
    for h in heights {
        let low = (b.0[2] - below).min(h - below);
        let high = (b.1[2] + above).max(h + above);
        let halves = [slab(h, high)?, slab(low, h)?];
        let box_ = ([x0, y0, low], [x1, y1, high]);
        let shop = Shop {
            work: &work,
            part: &whole,
            frame: &frame,
            block: box_,
            margin: side,
            slides: &o.slides,
            lifters: &o.lifters,
            tolerance,
        };
        match shop.mould(halves) {
            Ok(([cavity, core], slides)) => {
                return Ok(Mould {
                    cavity: cavity.body,
                    core: core.body,
                    part,
                    height: h / grow,
                    slides,
                })
            }
            Err(e) => {
                first.get_or_insert(e);
            }
        }
    }
    Err(first.unwrap_or_else(|| CadError("the part does not part in one plane".into())))
}

const BLOCK: FeatureId = FeatureId(1);

/// Is a point in the solid that triangles close? By how often a line from it
/// goes through them.
fn inside(tris: &[[V3; 3]], p: V3) -> bool {
    // Not along anything a mould is likely to be built along.
    let d = [0.5377, 0.2718, 0.7981];
    let mut odd = false;
    for t in tris {
        let (e1, e2) = (v3::sub(t[1], t[0]), v3::sub(t[2], t[0]));
        let h = v3::cross(d, e2);
        let a = v3::dot(e1, h);
        if a.abs() < 1e-14 {
            continue;
        }
        let s = v3::sub(p, t[0]);
        let u = v3::dot(s, h) / a;
        let q = v3::cross(s, e1);
        let v = v3::dot(d, q) / a;
        if u >= 0.0 && v >= 0.0 && u + v <= 1.0 && v3::dot(e2, q) / a > 0.0 {
            odd = !odd;
        }
    }
    odd
}

/// A parting line as its stretches, each from where the last ended.
struct Curve {
    from: [f64; 2],
    shapes: Vec<SegmentShape>,
}

impl Curve {
    fn new(line: &PartingLine, grow: f64, tolerance: f64) -> Result<Curve, CadError> {
        let scaled = |p: [f64; 2]| [p[0] * grow, p[1] * grow];
        let from = scaled(line.from);
        let mut at = from;
        let mut shapes = Vec::new();
        let sound = |p: [f64; 2]| p[0].is_finite() && p[1].is_finite();
        if !sound(from) {
            return fail("a parting line starts somewhere");
        }
        for step in &line.then {
            let (shape, to) = match *step {
                Stretch::To(to) => (
                    SegmentShape::Line {
                        from: at,
                        to: scaled(to),
                    },
                    scaled(to),
                ),
                Stretch::Arc { through, to } => {
                    let (m, to) = (scaled(through), scaled(to));
                    // The circle through the three.
                    let (a, b) = ([m[0] - at[0], m[1] - at[1]], [to[0] - at[0], to[1] - at[1]]);
                    let d = 2.0 * (a[0] * b[1] - a[1] * b[0]);
                    if !sound(m)
                        || !sound(to)
                        || d.abs() < 1e-12 * (1.0 + a[0].hypot(a[1]) * b[0].hypot(b[1]))
                    {
                        return fail(
                            "an arc of a parting line goes through three points not in a row",
                        );
                    }
                    let (la, lb) = (a[0] * a[0] + a[1] * a[1], b[0] * b[0] + b[1] * b[1]);
                    let center = [
                        at[0] + (b[1] * la - a[1] * lb) / d,
                        at[1] + (a[0] * lb - b[0] * la) / d,
                    ];
                    let angle = |p: [f64; 2]| (p[1] - center[1]).atan2(p[0] - center[0]);
                    let start = angle(at);
                    let tau = std::f64::consts::TAU;
                    // Anticlockwise if the middle point comes first that way.
                    let (mid, end) = (
                        (angle(m) - start).rem_euclid(tau),
                        (angle(to) - start).rem_euclid(tau),
                    );
                    let sweep = if mid < end { end } else { end - tau };
                    let radius = (at[0] - center[0]).hypot(at[1] - center[1]);
                    (
                        SegmentShape::Arc {
                            center,
                            radius,
                            start,
                            sweep,
                        },
                        to,
                    )
                }
            };
            if !sound(to) || (to[0] - at[0]).hypot(to[1] - at[1]) <= tolerance {
                return fail("a stretch of a parting line has no length");
            }
            // Never back: the halves come apart along the pull.
            let mut last = at[0];
            for i in 1..=32 {
                let x = shape.at(i as f64 / 32.0)[0];
                if x < last - tolerance {
                    return fail("a parting line turns back: the halves would hold each other");
                }
                last = x;
            }
            shapes.push(shape);
            at = to;
        }
        Ok(Curve { from, shapes })
    }

    fn end(&self) -> [f64; 2] {
        self.shapes.last().map_or(self.from, |s| s.at(1.0))
    }

    /// The lowest and the highest it gets.
    fn heights(&self) -> (f64, f64) {
        let mut all = vec![self.from[1]];
        for s in &self.shapes {
            all.extend((1..=32).map(|i| s.at(i as f64 / 32.0)[1]));
        }
        let least = all.iter().copied().fold(f64::MAX, f64::min);
        (least, all.iter().copied().fold(f64::MIN, f64::max))
    }

    /// What of a block is above the line, or below it, seen from the side.
    fn half(
        &self,
        [x0, x1]: [f64; 2],
        [low, high]: [f64; 2],
        upper: bool,
    ) -> Result<Profile, CadError> {
        let end = self.end();
        if self.from[0] < x0 || end[0] > x1 {
            return fail("the parting line goes out of the block: give it a wider margin");
        }
        let line = |from: [f64; 2], to: [f64; 2]| SegmentShape::Line { from, to };
        // From one side of the block to the other.
        let mut along = Vec::new();
        if self.from[0] > x0 {
            along.push(line([x0, self.from[1]], self.from));
        }
        along.extend(self.shapes.iter().copied());
        if end[0] < x1 {
            along.push(line(end, [x1, end[1]]));
        }
        let (first, last) = ([x0, self.from[1]], [x1, end[1]]);
        let mut shapes = Vec::new();
        if upper {
            shapes.extend(along);
            shapes.extend([
                line(last, [x1, high]),
                line([x1, high], [x0, high]),
                line([x0, high], first),
            ]);
        } else {
            shapes.extend([
                line(first, [x0, low]),
                line([x0, low], [x1, low]),
                line([x1, low], last),
            ]);
            // Back along it.
            shapes.extend(along.into_iter().rev().map(|s| match s {
                SegmentShape::Line { from, to } => line(to, from),
                SegmentShape::Arc {
                    center,
                    radius,
                    start,
                    sweep,
                } => SegmentShape::Arc {
                    center,
                    radius,
                    start: start + sweep,
                    sweep: -sweep,
                },
            }));
        }
        let outer = shapes.into_iter().enumerate().map(|(k, shape)| Segment {
            curve: CurveId(k as u64),
            shape,
        });
        Ok(Profile {
            outer: outer.collect(),
            holes: vec![],
        })
    }
}

/// Why the halves do not come off: faces of the part, each with the half it
/// holds; or something else.
enum Held {
    By(Vec<(usize, usize)>),
    Other(CadError),
}

impl From<CadError> for Held {
    fn from(e: CadError) -> Held {
        Held::Other(e)
    }
}

/// What a mould is made from.
struct Shop<'a> {
    work: &'a History,
    part: &'a Part,
    frame: &'a Frame,
    /// In the frame, its normal last.
    block: (V3, V3),
    margin: f64,
    slides: &'a [V3],
    lifters: &'a [V3],
    tolerance: f64,
}

/// A slide, and what was cut out with it that is none of it.
struct Slid {
    slide: Slide,
    rest: Vec<Part>,
}

impl Shop<'_> {
    fn mould(&self, halves: [Part; 2]) -> Result<([Part; 2], Vec<Slide>), CadError> {
        let mut halves = halves;
        let mut slides: Vec<Slide> = Vec::new();
        let mut rest: Vec<Part> = Vec::new();
        let mut held = match self.sorted(&halves, &rest) {
            Ok(made) => return Ok((made, slides)),
            Err(Held::Other(e)) => return Err(e),
            Err(Held::By(all)) => all,
        };
        // One group of faces after another, as long as there are fewer then.
        'next: loop {
            let now = halves.clone();
            for (half, group) in self.groups(&held) {
                for try_ in self.ways(&now, half, &group) {
                    let Ok((h, more)) = try_ else { continue };
                    let mut all = rest.clone();
                    let mut new = Vec::new();
                    for s in more {
                        all.extend(s.rest);
                        new.push(s.slide);
                    }
                    let left = match self.sorted(&h, &all) {
                        Ok(made) => {
                            slides.extend(new);
                            return Ok((made, slides));
                        }
                        Err(Held::By(left)) => left,
                        Err(Held::Other(_)) => continue,
                    };
                    if left.len() < held.len() {
                        (halves, rest, held) = (h, all, left);
                        slides.extend(new);
                        continue 'next;
                    }
                }
            }
            let mut faces: Vec<usize> = held.iter().map(|h| h.1).collect();
            faces.sort_unstable();
            faces.dedup();
            return fail(format!(
                "the part holds the mould: an undercut that no slide frees, at faces {faces:?}"
            ));
        }
    }

    /// Faces that hold one half and are side by side.
    fn groups(&self, held: &[(usize, usize)]) -> Vec<(usize, Vec<usize>)> {
        let mut rest = held.to_vec();
        rest.sort_unstable();
        rest.dedup();
        let pairs = super::reshape::edge_faces(&self.part.body);
        let mut out = Vec::new();
        while let Some((half, f)) = rest.pop() {
            let mut group = vec![f];
            let mut k = 0;
            while k < group.len() {
                let f = group[k];
                for u in pairs.iter().filter(|u| u.contains(&f)) {
                    for f in u {
                        if let Some(i) = rest.iter().position(|r| r == &(half, *f)) {
                            group.push(rest.remove(i).1);
                        }
                    }
                }
                k += 1;
            }
            out.push((half, group));
        }
        out
    }

    /// Where some faces are, along three directions.
    fn span(&self, faces: &[usize], axes: [V3; 3]) -> (V3, V3) {
        let mut body = self.part.body.clone();
        body.refine_edges(self.tolerance);
        let (mesh, _, of) = body.tessellate_faces(self.tolerance);
        let mut b = ([f64::MAX; 3], [f64::MIN; 3]);
        if let (Some(p), Some(index)) = (mesh.get_attribute("position"), mesh.index.as_ref()) {
            for (t, f) in index.as_chunks::<3>().0.iter().zip(&of) {
                if !faces.contains(&(*f as usize)) {
                    continue;
                }
                for &i in t {
                    let q = [0, 1, 2].map(|k| p.array[i as usize * 3 + k] as f64);
                    for k in 0..3 {
                        let v = v3::dot(q, axes[k]);
                        b.0[k] = b.0[k].min(v);
                        b.1[k] = b.1[k].max(v);
                    }
                }
            }
        }
        b
    }

    /// A box along a frame's directions, from a height to another.
    fn prism(&self, on: &Frame, lo: V3, hi: V3) -> Result<Part, CadError> {
        let c = [
            [lo[0], lo[1]],
            [hi[0], lo[1]],
            [hi[0], hi[1]],
            [lo[0], hi[1]],
        ];
        let outer = (0..4).map(|k| Segment {
            curve: CurveId(k as u64),
            shape: SegmentShape::Line {
                from: c[k],
                to: c[(k + 1) % 4],
            },
        });
        let p = Profile {
            outer: outer.collect(),
            holes: vec![],
        };
        let built = extrude(&p, on, lo[2], hi[2], 0.0, self.tolerance)?;
        let mut out = Part::from(built.body);
        out.names.iter_mut().for_each(|n| n.feature = BLOCK);
        Ok(out)
    }

    /// The halves as they could be for some faces to hold neither: with a step
    /// between them there, or with slides.
    #[allow(clippy::type_complexity)]
    fn ways<'b>(
        &'b self,
        halves: &'b [Part; 2],
        half: usize,
        group: &'b [usize],
    ) -> impl Iterator<Item = Result<([Part; 2], Vec<Slid>), CadError>> + 'b {
        let sizes = [0.5, 0.05, 0.0].map(|k| k * self.margin);
        let steps = sizes.into_iter().map(move |m| {
            let h = self.step(halves, half, group, m)?;
            Ok((h, Vec::new()))
        });
        let opposite = |a: &V3, b: &V3| {
            let (a, b) = (v3::normalize(*a), v3::normalize(*b));
            a.zip(b).is_some_and(|(a, b)| v3::dot(a, b) < -1.0 + 1e-9)
        };
        let all = self.slides;
        let slides = sizes.into_iter().flat_map(move |m| {
            let one = all.iter().map(move |d| vec![(*d, false)]);
            let two = all.iter().enumerate().flat_map(move |(i, a)| {
                let after = all[i + 1..].iter().filter(move |b| opposite(a, b));
                after.map(|b| vec![(*a, true), (*b, true)])
            });
            one.chain(two)
                .map(move |ways| self.slid(halves, group, &ways, m))
        });
        let lifters = sizes.into_iter().flat_map(move |m| {
            // They are for what holds the core.
            let ways = self.lifters.iter().filter(move |_| half == 1);
            ways.map(move |way| self.lifted(halves, group, *way, m))
        });
        steps.chain(slides).chain(lifters)
    }

    /// The core with room for a lifter that goes one way through it, and the
    /// lifter: the steel at some faces, all the way down and out of the core.
    fn lifted(
        &self,
        halves: &[Part; 2],
        group: &[usize],
        way: V3,
        margin: f64,
    ) -> Result<([Part; 2], Vec<Slid>), CadError> {
        let up = self.frame.normal();
        let way = v3::normalize(way).ok_or_else(|| CadError("a lifter goes some way".into()))?;
        let rise = v3::dot(way, up);
        let side = v3::normalize(v3::sub(way, v3::scale(up, rise)));
        let Some(side) = side.filter(|_| rise > 1e-3 && rise < 1.0 - 1e-6) else {
            return fail("a lifter goes up with the part, leaning to one side");
        };
        let on = Frame::facing([0.0; 3], way, v3::cross(up, way))
            .ok_or_else(|| CadError("a lifter leans to one side".into()))?;
        let (mut lo, mut hi) = self.span(group, [on.x, on.y, way]);
        for k in 0..2 {
            lo[k] -= margin;
            hi[k] += margin;
        }
        // Right through the block, both ways.
        let (b0, b1) = self.block;
        let f = self.frame;
        let along = (0..8).map(|c| {
            let q: V3 = [0, 1, 2].map(|k| if c >> k & 1 == 0 { b0[k] } else { b1[k] });
            v3::dot(v3::add(f.point([q[0], q[1]]), v3::scale(up, q[2])), way)
        });
        let (least, most) = along.fold((f64::MAX, f64::MIN), |r, v| (r.0.min(v), r.1.max(v)));
        (lo[2], hi[2]) = (least - self.margin, most + self.margin);
        if (0..2).any(|k| hi[k] - lo[k] <= self.tolerance) {
            return fail("there is no room for a lifter");
        }
        let prism = self.prism(&on, lo, hi)?;
        let mut halves = halves.clone();
        let own = self
            .work
            .combine(Some(&halves[1]), prism.clone(), Combine::Intersect)?;
        halves[1] = self.work.combine(Some(&halves[1]), prism, Combine::Cut)?;
        let left = self
            .work
            .combine(Some(&own), self.part.clone(), Combine::Cut)?;
        let mut lifter = None;
        let mut rest = Vec::new();
        for p in pieces(&left, self.tolerance) {
            // The one at those faces, which the part lets go of sideways.
            let at = p.names.iter().any(|n| {
                n.feature != BLOCK && matches!(n.part, FacePart::Given(i) if group.contains(&i))
            });
            let free = at && self.holds(&p, side)?.0.is_empty();
            // And which goes down to where it is pushed from.
            let v = p.body.vertices().iter().map(|v| v3::dot(*v, up));
            let down = v.fold(f64::MAX, f64::min) < b0[2] + self.tolerance;
            if free && down && lifter.is_none() {
                lifter = Some(p);
            } else {
                rest.push(p);
            }
        }
        let lifter =
            lifter.ok_or_else(|| CadError("a lifter does not come out of the part".into()))?;
        let slide = Slide {
            body: lifter.body,
            way,
            lifts: true,
        };
        Ok((halves, vec![Slid { slide, rest }]))
    }

    /// The one half's metal beside some faces given to the other.
    fn step(
        &self,
        halves: &[Part; 2],
        half: usize,
        group: &[usize],
        margin: f64,
    ) -> Result<[Part; 2], CadError> {
        let f = self.frame;
        let (lo, hi) = self.span(group, [f.x, f.y, f.normal()]);
        let (b0, b1) = self.block;
        let mut lo = [
            (lo[0] - margin).max(b0[0]),
            (lo[1] - margin).max(b0[1]),
            lo[2],
        ];
        let mut hi = [
            (hi[0] + margin).min(b1[0]),
            (hi[1] + margin).min(b1[1]),
            hi[2],
        ];
        if half == 0 {
            lo[2] = b0[2];
        } else {
            hi[2] = b1[2];
        }
        if (0..3).any(|k| hi[k] - lo[k] <= self.tolerance) {
            return fail("there is no room for a step");
        }
        let p = self.prism(f, lo, hi)?;
        let less = self
            .work
            .combine(Some(&halves[half]), p.clone(), Combine::Cut)?;
        let more = self
            .work
            .combine(Some(&halves[1 - half]), p, Combine::Add)?;
        Ok(if half == 0 {
            [less, more]
        } else {
            [more, less]
        })
    }

    /// The halves with room for slides that come out some ways; two, if there
    /// are two, that meet in the middle of the faces.
    fn slid(
        &self,
        halves: &[Part; 2],
        group: &[usize],
        ways: &[(V3, bool)],
        margin: f64,
    ) -> Result<([Part; 2], Vec<Slid>), CadError> {
        let mut halves = halves.clone();
        let mut out = Vec::new();
        let up = self.frame.normal();
        for (way, half) in ways {
            let way =
                v3::normalize(*way).ok_or_else(|| CadError("a slide goes some way".into()))?;
            let across = v3::cross(up, way);
            let on = Frame::facing([0.0; 3], way, across)
                .filter(|_| v3::norm(across) > 1e-6)
                .ok_or_else(|| CadError("a slide goes to the side".into()))?;
            let (mut lo, mut hi) = self.span(group, [on.x, on.y, way]);
            for k in 0..2 {
                lo[k] -= margin;
                hi[k] += margin;
            }
            if *half {
                lo[2] = 0.5 * (lo[2] + hi[2]);
            }
            // Out of the block, whichever way it lies.
            let (b0, b1) = self.block;
            let f = self.frame;
            let far = (0..8).map(|c| {
                let q: V3 = [0, 1, 2].map(|k| if c >> k & 1 == 0 { b0[k] } else { b1[k] });
                let p = v3::add(f.point([q[0], q[1]]), v3::scale(up, q[2]));
                v3::dot(p, way)
            });
            let far = far.fold(f64::MIN, f64::max);
            let straight = [f.x, f.y]
                .iter()
                .any(|a| v3::dot(*a, way).abs() > 1.0 - 1e-9);
            hi[2] = if straight { far } else { far + self.margin };
            if (0..3).any(|k| hi[k] - lo[k] <= self.tolerance) {
                return fail("there is no room for a slide");
            }
            let prism = self.prism(&on, lo, hi)?;
            // What of it is in the block.
            let mut inside: Option<Part> = None;
            for h in &mut halves {
                let Ok(own) = self
                    .work
                    .combine(Some(h), prism.clone(), Combine::Intersect)
                else {
                    continue;
                };
                *h = self.work.combine(Some(h), prism.clone(), Combine::Cut)?;
                inside = Some(match inside {
                    Some(i) => self.work.combine(Some(&i), own, Combine::Add)?,
                    None => own,
                });
            }
            let inside = inside.ok_or_else(|| CadError("a slide misses the block".into()))?;
            let left = self
                .work
                .combine(Some(&inside), self.part.clone(), Combine::Cut)?;
            let mut slide = None;
            let mut rest = Vec::new();
            for p in pieces(&left, self.tolerance) {
                let v = p.body.vertices().iter().map(|v| v3::dot(*v, way));
                let outer = v.fold(f64::MIN, f64::max) > far - self.margin;
                let (bad, _) = self.holds(&p, way)?;
                let free = bad.is_empty();
                if outer && free && slide.is_none() {
                    slide = Some(p);
                } else {
                    rest.push(p);
                }
            }
            let slide = slide.ok_or_else(|| CadError("a slide is held itself".into()))?;
            out.push(Slid {
                slide: Slide {
                    body: slide.body,
                    way,
                    lifts: false,
                },
                rest,
            });
        }
        Ok((halves, out))
    }

    /// The part's faces that hold a piece as it goes one way, and the other.
    fn holds(&self, piece: &Part, way: V3) -> Result<(Vec<usize>, Vec<usize>), CadError> {
        let looks = parting(&piece.body, way, self.tolerance)?;
        let (mut there, mut back) = (Vec::new(), Vec::new());
        for (n, f) in piece.names.iter().zip(&looks.faces) {
            let FaceName {
                feature,
                part: FacePart::Given(i),
            } = n
            else {
                continue;
            };
            if *feature == BLOCK {
                continue;
            }
            // The steel's own faces on the part.
            if matches!(f, Facing::Up | Facing::Both) {
                there.push(*i);
            }
            if matches!(f, Facing::Down | Facing::Both) {
                back.push(*i);
            }
        }
        Ok((there, back))
    }

    /// What is left of each half of the block beside the part, each piece with
    /// the half that it can come off with.
    fn sorted(&self, halves: &[Part; 2], rest: &[Part]) -> Result<[Part; 2], Held> {
        let up = self.frame.normal();
        // For the cavity, and for the core.
        let mut out: [Vec<Part>; 2] = [Vec::new(), Vec::new()];
        let mut held: Vec<(usize, usize)> = Vec::new();
        let mut all: Vec<(usize, Part)> = Vec::new();
        for (k, half) in halves.iter().enumerate() {
            let left = self
                .work
                .combine(Some(half), self.part.clone(), Combine::Cut)?;
            all.extend(pieces(&left, self.tolerance).into_iter().map(|p| (k, p)));
        }
        all.extend(rest.iter().map(|p| (1, p.clone())));
        for (k, p) in all {
            let (up, down) = self.holds(&p, up)?;
            // Walls alone come off either way.
            let by = [up, down];
            match [by[0].is_empty(), by[1].is_empty()] {
                [false, false] => held.extend(by[k].iter().map(|f| (k, *f))),
                can if can[k] => out[k].push(p),
                _ => out[1 - k].push(p),
            }
        }
        if !held.is_empty() {
            return Err(Held::By(held));
        }
        let mut made = Vec::new();
        for all in out {
            let mut it = all.into_iter();
            let Some(mut now) = it.next() else {
                return Err(CadError("one half of the mould is nothing".into()).into());
            };
            for p in it {
                now = self.work.combine(Some(&now), p, Combine::Add)?;
            }
            if pieces(&now, self.tolerance).len() > 1 {
                return Err(CadError("a half of the mould is in pieces".into()).into());
            }
            made.push(now);
        }
        let made: [Part; 2] = made
            .try_into()
            .map_err(|_| Held::Other(CadError("a mould has two halves".into())))?;
        // By where the steel is, not by what its faces are called: a face
        // of the part that lies in the plane the halves meet in is hidden
        // in that. Steel beside a face must not have to go through it.
        let mut body = self.part.body.clone();
        body.refine_edges(self.tolerance);
        let (mesh, _, of) = body.tessellate_faces(self.tolerance);
        let steel: Vec<Vec<[V3; 3]>> = made
            .iter()
            .map(|h| h.body.solid_triangles(self.tolerance))
            .collect();
        let looks = parting(&self.part.body, up, self.tolerance)?;
        let mut held = Vec::new();
        if let (Some(p), Some(index)) = (mesh.get_attribute("position"), mesh.index.as_ref()) {
            let at = |i: u32| [0, 1, 2].map(|k| p.array[i as usize * 3 + k] as f64);
            for (t, f) in index.as_chunks::<3>().0.iter().zip(&of) {
                let t = t.map(at);
                let n = v3::cross(v3::sub(t[1], t[0]), v3::sub(t[2], t[0]));
                let Some(n) = v3::normalize(n) else { continue };
                // Which way the face looks is known from the face: a
                // triangle of a round wall leans a little either way. Only
                // on a face that looks both ways does the triangle say.
                let lean = v3::dot(n, up);
                let above = match looks.faces.get(*f as usize) {
                    Some(Facing::Up) => true,
                    Some(Facing::Down) => false,
                    Some(Facing::Both) if lean.abs() > 0.02 => lean > 0.0,
                    _ => continue,
                };
                let mid = v3::scale(v3::add(v3::add(t[0], t[1]), t[2]), 1.0 / 3.0);
                let out = v3::add(mid, v3::scale(n, 20.0 * self.tolerance));
                // The cavity goes up and the core down.
                let k = usize::from(above);
                if inside(&steel[k], out) {
                    held.push((k, *f as usize));
                }
            }
        }
        if !held.is_empty() {
            held.sort_unstable();
            held.dedup();
            return Err(Held::By(held));
        }
        Ok(made)
    }
}

#[cfg(test)]
mod tests {
    use super::super::mass;
    use super::*;
    use crate::brep::BooleanOp;

    #[test]
    fn a_round_cup_parts_at_its_rim() {
        let outer = Body::cylinder([0.0; 3], [0.0, 0.0, 1.0], 10.0, 20.0);
        let inner = Body::cylinder([0.0, 0.0, -1.0], [0.0, 0.0, 1.0], 8.0, 19.0);
        let cup = outer.boolean(&inner, BooleanOp::Difference, 1e-2).unwrap();
        let m = mould(&cup, &MouldOptions::new([0.0, 0.0, 1.0], 5.0), 1e-2).unwrap();
        assert!(m.height.abs() < 1e-6);
        let volume = |b| mass(b, 1e-2).unwrap().volume;
        let core = 30.0 * 30.0 * 5.0 + std::f64::consts::PI * 64.0 * 18.0;
        assert!((volume(&m.core) / core - 1.0).abs() < 1e-3);
    }

    const Z: V3 = [0.0, 0.0, 1.0];

    fn volume(b: &Body) -> f64 {
        mass(b, 1e-3).unwrap().volume
    }

    fn cut(a: &Body, b: &Body) -> Body {
        a.boolean(b, BooleanOp::Difference, 1e-3).unwrap()
    }

    #[test]
    fn a_plate_with_a_hole_has_a_pin_through_it() {
        let plate = Body::plate_with_hole([20.0, 20.0, 4.0], 3.0).unwrap();
        let m = mould(&plate, &MouldOptions::new(Z, 5.0), 1e-3).unwrap();
        let all = volume(&m.cavity) + volume(&m.core) + volume(&plate);
        assert!((all - 30.0 * 30.0 * 14.0).abs() < 1.0, "{all}");
        assert!(m.cavity.is_valid_solid(1e-3) && m.core.is_valid_solid(1e-3));
    }

    #[test]
    fn a_ball_parts_at_its_middle() {
        let ball = Body::sphere([0.0, 0.0, 7.0], 5.0);
        let mut o = MouldOptions::new(Z, 3.0);
        o.shrink = 0.02;
        let m = mould(&ball, &o, 1e-3).unwrap();
        assert!((m.height - 7.0).abs() < 2e-3, "{}", m.height);
        assert!((volume(&m.cavity) - volume(&m.core)).abs() < 1.0);
        let grown = volume(&m.part) / volume(&ball);
        assert!((grown - 1.02f64.powi(3)).abs() < 1e-3);
    }

    #[test]
    fn an_undercut_is_refused_with_its_faces() {
        let block = Body::cuboid([10.0, 10.0, 10.0]);
        let across = Body::cylinder([-10.0, 0.0, 0.0], [1.0, 0.0, 0.0], 2.0, 20.0);
        let part = cut(&block, &across);
        let e = mould(&part, &MouldOptions::new(Z, 3.0), 1e-3).unwrap_err();
        assert!(e.0.contains("undercut"), "{e}");
        // Opened along the hole there is none.
        let m = mould(&part, &MouldOptions::new([1.0, 0.0, 0.0], 3.0), 1e-3);
        assert!(m.is_ok(), "{:?}", m.err());
    }

    /// That all there is beside the part is mould, and each of it a solid.
    fn whole(m: &Mould, block: f64) {
        let mut all = volume(&m.cavity) + volume(&m.core) + volume(&m.part);
        all += m.slides.iter().map(|s| volume(&s.body)).sum::<f64>();
        assert!((all / block - 1.0).abs() < 1e-3, "{all} {block}");
        let slides = m.slides.iter().map(|s| &s.body);
        for b in [&m.cavity, &m.core].into_iter().chain(slides) {
            assert!(b.is_valid_solid(1e-3));
        }
    }

    #[test]
    fn a_step_is_followed() {
        // Two blocks side by side, one of them higher up.
        let low = Body::cuboid([10.0, 10.0, 6.0]);
        let high = Body::cuboid([10.0, 10.0, 6.0]).translated([10.0, 0.0, 4.0]);
        let part = low.boolean(&high.unwrap(), BooleanOp::Union, 1e-3).unwrap();
        let m = mould(&part, &MouldOptions::new(Z, 4.0), 1e-3).unwrap();
        whole(&m, 28.0 * 18.0 * 18.0);
        // A bridge, which the core fills from below and around.
        let under = Body::cuboid([6.0, 20.0, 6.0]).translated([0.0, 0.0, -3.0]);
        let part = cut(&Body::cuboid([20.0, 8.0, 8.0]), &under.unwrap());
        let m = mould(&part, &MouldOptions::new(Z, 4.0), 1e-3).unwrap();
        whole(&m, 28.0 * 16.0 * 16.0);
    }

    #[test]
    fn slides_make_what_would_hold_the_mould() {
        let block = Body::cuboid([10.0, 10.0, 10.0]);
        let across = Body::cylinder([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], 2.0, 20.0);
        let part = cut(&block, &across);
        let mut o = MouldOptions::new(Z, 4.0);
        // The hole is open to one side only.
        o.slides = vec![[-1.0, 0.0, 0.0]];
        assert!(mould(&part, &o, 1e-3).is_err());
        o.slides.push([1.0, 0.0, 0.0]);
        let m = mould(&part, &o, 1e-3).unwrap();
        assert_eq!(m.slides.len(), 1);
        assert_eq!(m.slides[0].way, [1.0, 0.0, 0.0]);
        whole(&m, 18.0 * 18.0 * 18.0);
        // A spool: a slide from each side.
        let core = Body::cylinder([0.0, 0.0, -3.0], Z, 3.0, 6.0);
        let plate = |z: f64| Body::cylinder([0.0, 0.0, z], Z, 6.0, 2.0);
        let part = core.boolean(&plate(-5.0), BooleanOp::Union, 1e-3).unwrap();
        let part = part.boolean(&plate(3.0), BooleanOp::Union, 1e-3).unwrap();
        let m = mould(&part, &o, 1e-3).unwrap();
        assert_eq!(m.slides.len(), 2);
        whole(&m, 20.0 * 20.0 * 18.0);
    }

    /// A strip bent round a quarter of a circle and more: one end up, the
    /// other far lower.
    fn strip() -> Body {
        let on = |r: f64, a: f64| [r * a.cos(), r * a.sin()];
        let (low, high) = (0.35f64, std::f64::consts::FRAC_PI_2);
        let shapes = [
            SegmentShape::Arc {
                center: [0.0; 2],
                radius: 30.0,
                start: low,
                sweep: high - low,
            },
            SegmentShape::Line {
                from: on(30.0, high),
                to: on(27.0, high),
            },
            SegmentShape::Arc {
                center: [0.0; 2],
                radius: 27.0,
                start: high,
                sweep: low - high,
            },
            SegmentShape::Line {
                from: on(27.0, low),
                to: on(30.0, low),
            },
        ];
        let outer = shapes.into_iter().enumerate().map(|(k, shape)| Segment {
            curve: CurveId(k as u64),
            shape,
        });
        let p = Profile {
            outer: outer.collect(),
            holes: vec![],
        };
        // Seen from the side: x along x, y up.
        let side = Frame {
            origin: [0.0; 3],
            x: [1.0, 0.0, 0.0],
            y: Z,
        };
        extrude(&p, &side, -10.0, 10.0, 0.0, 1e-3).unwrap().body
    }

    #[test]
    fn halves_meet_along_a_curve() {
        let part = strip();
        let on = |r: f64, a: f64| [r * a.cos(), r * a.sin()];
        let (low, high) = (0.35f64, std::f64::consts::FRAC_PI_2);
        // Through the middle of the strip's thickness, and at its low end
        // out along the end's face: that looks down, and is the core's.
        let line = PartingLine {
            across: [1.0, 0.0, 0.0],
            from: on(28.5, high),
            then: vec![
                Stretch::Arc {
                    through: on(28.5, 0.5 * (low + high)),
                    to: on(28.5, low),
                },
                Stretch::To(on(30.0, low)),
            ],
        };
        let mut o = MouldOptions::new(Z, 5.0);
        o.line = Some(line.clone());
        let m = mould(&part, &o, 1e-3).unwrap();
        assert!(m.slides.is_empty());
        assert!((m.height - 28.5).abs() < 1e-9);
        // The block is as wide as the part and the margins, and as high as
        // the part and the line ask.
        let wide = 30.0 * low.cos() + 10.0;
        let tall = 30.0 - 27.0 * low.sin() + 10.0;
        whole(&m, wide * 30.0 * tall);
        // The core stands up under the strip, far above where a flat mould
        // would part at the strip's low end.
        let top = m
            .core
            .vertices()
            .iter()
            .map(|v| v[2])
            .fold(f64::MIN, f64::max);
        assert!(top > 28.0, "{top}");
        // A line that turns back would lock the halves together.
        let mut back = line.clone();
        back.then.push(Stretch::To([20.0, 5.0]));
        o.line = Some(back);
        let e = mould(&part, &o, 1e-3).unwrap_err();
        assert!(e.0.contains("turns back"), "{e}");
        // And one that puts steel of the cavity under the strip is refused.
        o.line = Some(PartingLine {
            across: [1.0, 0.0, 0.0],
            from: [0.0, 5.0],
            then: vec![Stretch::To([20.0, 5.0])],
        });
        assert!(mould(&part, &o, 1e-3).is_err());
    }

    #[test]
    fn a_lifter_frees_a_catch_inside_a_cup() {
        // A cup, open downwards, with a catch on the inside of one wall.
        let outer = Body::cuboid([30.0, 30.0, 20.0]);
        let inner = Body::cuboid([26.0, 26.0, 19.0])
            .translated([0.0, 0.0, -1.5])
            .unwrap();
        let cup = cut(&outer, &inner);
        let catch = Body::cuboid([2.0, 10.0, 2.0])
            .translated([12.0, 0.0, -9.0])
            .unwrap();
        let part = cup.boolean(&catch, BooleanOp::Union, 1e-3).unwrap();
        let mut o = MouldOptions::new(Z, 5.0);
        // Nothing gets at it from outside.
        o.slides = vec![[1.0, 0.0, 0.0], [-1.0, 0.0, 0.0]];
        let e = mould(&part, &o, 1e-3).unwrap_err();
        assert!(e.0.contains("undercut"), "{e}");
        // A lifter that leans away from that wall does.
        let lean = 0.2f64;
        o.lifters = vec![[-lean.sin(), 0.0, lean.cos()]];
        let m = mould(&part, &o, 1e-3).unwrap();
        assert_eq!(m.slides.len(), 1);
        let lifter = &m.slides[0];
        assert!(lifter.lifts && (lifter.way[2] - lean.cos()).abs() < 1e-9);
        whole(&m, 40.0 * 40.0 * 30.0);
        // It is at the catch, and goes down through the core to its foot.
        let (lo, hi) = super::super::repeat::extent(&lifter.body, 1e-3);
        assert!(hi[0] > 11.0 && hi[2] > -8.0, "{hi:?}");
        assert!((lo[2] + 15.0).abs() < 0.01, "{lo:?}");
        // One that leans towards the wall stays caught.
        o.lifters = vec![[lean.sin(), 0.0, lean.cos()]];
        assert!(mould(&part, &o, 1e-3).is_err());
        // And one that goes straight up is no lifter.
        o.lifters = vec![Z];
        assert!(mould(&part, &o, 1e-3).is_err());
    }

    #[test]
    fn faces_look_up_down_and_along() {
        let p = parting(&Body::frustum([0.0; 3], Z, 5.0, 4.0, 10.0), Z, 1e-3).unwrap();
        let of = |f: Facing| p.faces.iter().filter(|x| **x == f).count();
        assert_eq!((of(Facing::Up), of(Facing::Down)), (2, 1));
        let slant = (0.1f64).atan();
        assert!(p.draft.iter().any(|d| (d - slant).abs() < 1e-6));
        assert_eq!(p.lines.len(), 1);
        assert!(p.lines[0].iter().all(|p| p[2].abs() < 1e-9));
    }
}
