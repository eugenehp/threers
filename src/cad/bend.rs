//! Sheet metal: flanges bent up from the end of a sheet.

use super::build::{extrude, Built, FaceSource, Frame};
use super::history::EdgeRef;
use super::profile::{Profile, Segment, SegmentShape};
use super::reshape::edge_faces;
use super::sketch::{CurveId, Dim};
use super::CadError;
use crate::brep::{Body, Surface};
use crate::nurbs::{v3, V3};
use std::f64::consts::{FRAC_PI_2, PI};

/// Walls bent up along edges of a sheet: a flat solid of one thickness, which
/// they take theirs from.
///
/// An edge is one along the end of the sheet, on the face that the wall bends
/// towards. The bend starts there and goes outwards, so the sheet stays as
/// wide as it was drawn, and walls on edges side by side do not meet. A wall
/// has ends of its own to bend another up from.
///
/// [`unfold`](super::unfold) lays it all flat to cut.
///
/// ```
/// use threers::cad::{unfold, Feature, Flange, Frame, History, Sketch};
/// use threers::Params;
///
/// // A plate 60 by 40 and 2 thick, with a wall up one side.
/// let mut s = Sketch::new();
/// s.polygon(&[[0.0, 0.0], [60.0, 0.0], [60.0, 40.0], [0.0, 40.0]]);
/// let mut h = History::new(1e-3);
/// let s = h.add("outline", Feature::sketch(s, Frame::XY));
/// h.add("plate", Feature::extrude(s, 2.0));
/// let part = h.rebuild(&Params::new())?;
/// // The edge at the top of the end at x = 60.
/// let edge = (0..part.body.edges().len())
///     .find(|&e| {
///         let mut v = part.body.edges()[e].vertices.iter().map(|&v| part.body.vertices()[v]);
///         v.all(|p| p[0] == 60.0 && p[2] == 2.0)
///     })
///     .and_then(|e| part.edge_ref(e))
///     .unwrap();
/// h.add("wall", Feature::Flange(Flange::new(vec![edge], 20.0, 3.0)));
/// let part = h.rebuild(&Params::new())?;
///
/// // From the plate's top face; the middle of the metal keeps its length.
/// let top = (0..part.body.faces().len())
///     .find(|&f| part.body.vertices()[part.body.edges()[part.body.faces()[f].edges[0]].vertices[0]][2] == 2.0)
///     .unwrap();
/// let flat = unfold(&part.body, top, 0.5, 1e-3)?;
/// let bend = std::f64::consts::FRAC_PI_2 * (3.0 + 0.5 * 2.0);
/// assert!((flat.area - 40.0 * (60.0 + bend + 20.0)).abs() < 1e-6);
/// assert_eq!(flat.bends.len(), 1);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct Flange {
    pub edges: Vec<EdgeRef>,
    /// Of the flat part, from where the bend ends.
    pub length: Dim,
    /// Of the bend on its inner side.
    pub radius: Dim,
    /// How far it is bent, in radians: up to half a turn, which is a hem.
    pub angle: Dim,
    /// How far short of the edge it stops, to the left and to the right as
    /// seen from outside.
    /// Where another wall of this flange joins, an end has none.
    pub insets: [Dim; 2],
    /// What the walls on edges side by side do.
    pub corners: Corners,
    /// Cut into the sheet beside each end that is inset, so that it does not
    /// tear there as it bends.
    pub relief: Option<Relief>,
}

/// Walls of one flange at a corner of the sheet.
///
/// At one that goes in, two walls cannot be closed up: laid flat they are on
/// the same metal. Unless it is [`Open`](Self::Open), each is cut back there
/// by the line that halves the corner in the flat sheet, with `gap` left for
/// the cut, and its bend ends square where that line does.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Corners {
    /// Each is as wide as its edge, and a square is left open between them.
    #[default]
    Open,
    /// The flat part of both goes on until `gap` is left between their inner
    /// corners. Their ends are cut square through the sheet, as a cutter
    /// does, and lean with the walls.
    Meet { gap: Dim },
    /// The wall that comes to the corner goes on past the other's outer face,
    /// which ends `gap` short of it. Going round clockwise, as seen from the
    /// side they are bent towards, that is the wall before the corner.
    Over { gap: Dim },
}

/// A slot beside the end of a bend.
#[derive(Debug, Clone, PartialEq)]
pub struct Relief {
    /// Along the edge, and no more than the inset there.
    pub width: Dim,
    /// Into the sheet, from the edge.
    pub depth: Dim,
    /// It ends in half a circle rather than square.
    pub round: bool,
}

impl Flange {
    /// Square to the sheet and as wide as the edge.
    pub fn new(edges: Vec<EdgeRef>, length: impl Into<Dim>, radius: impl Into<Dim>) -> Flange {
        Flange {
            edges,
            length: length.into(),
            radius: radius.into(),
            angle: FRAC_PI_2.into(),
            insets: [0.0.into(), 0.0.into()],
            corners: Corners::Open,
            relief: None,
        }
    }

    pub fn corners(mut self, corners: Corners) -> Flange {
        self.corners = corners;
        self
    }

    /// With square slots beside ends that are inset.
    pub fn relief(mut self, width: impl Into<Dim>, depth: impl Into<Dim>) -> Flange {
        self.relief = Some(Relief {
            width: width.into(),
            depth: depth.into(),
            round: false,
        });
        self
    }

    pub fn angle(mut self, angle: impl Into<Dim>) -> Flange {
        self.angle = angle.into();
        self
    }

    pub fn insets(mut self, left: impl Into<Dim>, right: impl Into<Dim>) -> Flange {
        self.insets = [left.into(), right.into()];
        self
    }

    pub(super) fn dims(&self) -> Vec<&Dim> {
        let [left, right] = &self.insets;
        let mut all = vec![&self.length, &self.radius, &self.angle, left, right];
        match &self.corners {
            Corners::Open => {}
            Corners::Meet { gap } | Corners::Over { gap } => all.push(gap),
        }
        if let Some(r) = &self.relief {
            all.extend([&r.width, &r.depth]);
        }
        all
    }
}

/// The curves of a flange's outline by number, which name its faces.
pub(super) const ENDS: [usize; 2] = [6, 7];

fn fail<T>(m: impl Into<String>) -> Result<T, CadError> {
    Err(CadError(m.into()))
}

/// A flange worked out: the walls by edge, and the slots to cut first.
pub(super) struct Bent {
    pub walls: Vec<Vec<Built>>,
    pub slots: Vec<Built>,
}

/// How a wall's flat part ends on one side: so far along the edge, and so much
/// more for each unit up it.
type Side = [f64; 2];

/// The walls on some edges, with their dimensions as [`Flange::dims`] has
/// them.
pub(super) fn walls(
    flange: &Flange,
    body: &Body,
    edges: &[usize],
    values: &[f64],
    tolerance: f64,
) -> Result<Bent, CadError> {
    let (&[length, radius, angle, left, right], more) = values
        .split_first_chunk()
        .ok_or_else(|| CadError("a flange has five sizes".into()))?;
    if !(length >= 0.0 && length.is_finite()) {
        return fail("the flange's length is below 0");
    }
    if !(radius > 0.0 && radius.is_finite()) {
        return fail("a bend needs a radius above 0");
    }
    if !(angle > 1e-4 && angle <= PI + 1e-9) {
        return fail("a bend is from 0 to half a turn");
    }
    let (gap, slot) = match flange.corners {
        Corners::Open => (None, more),
        _ => (Some(more[0]), &more[1..]),
    };
    if gap.is_some_and(|g| !(g > tolerance && g.is_finite())) {
        return fail("walls that meet need a gap between them, or they are one");
    }
    let ends = edges.iter().map(|&e| End::of(body, e, tolerance));
    let ends: Vec<End> = ends.collect::<Result<_, _>>()?;
    let bend = Turned { radius, angle };
    // The wall that goes on from each one's far end.
    let after = |i: usize| -> Option<usize> {
        gap?;
        let (p, up) = (ends[i].far(), ends[i].frame.y);
        (0..ends.len()).find(|&j| {
            let turn = v3::cross(ends[i].frame.normal(), ends[j].frame.normal());
            j != i
                && v3::dist(ends[j].frame.origin, p) <= tolerance
                && v3::dot(ends[j].frame.y, up) > 1.0 - 1e-9
                && v3::norm(turn) > 1e-6
        })
    };
    let next: Vec<Option<usize>> = (0..ends.len()).map(after).collect();
    let mut out = Bent {
        walls: Vec::new(),
        slots: Vec::new(),
    };
    for (i, end) in ends.iter().enumerate() {
        let before = (0..ends.len()).find(|&j| next[j] == Some(i));
        let from = if before.is_some() { 0.0 } else { right };
        let to = end.wide - if next[i].is_some() { 0.0 } else { left };
        if !(left >= 0.0 && right >= 0.0 && to - from > tolerance) {
            return fail("the flange's insets leave nothing of it");
        }
        let (mut from, mut to) = (from, to);
        let mut back: [Option<f64>; 2] = [None; 2];
        if let Some(gap) = gap {
            if let Some([cut, lean]) = before.and_then(|j| bend.inward(&ends[j], end, gap)) {
                (from, back[0]) = (cut, Some(lean));
            }
            if let Some([cut, lean]) = next[i].and_then(|j| bend.inward(end, &ends[j], gap)) {
                (to, back[1]) = (end.wide - cut, Some(-lean));
            }
            if to - from <= tolerance {
                return fail("corners that go in leave nothing of a wall between them");
            }
        }
        let (mut low, mut high): (Side, Side) = ([from, 0.0], [to, 0.0]);
        if let Some(gap) = gap
            && length > tolerance
        {
            if let Some(lean) = back[0] {
                low[1] = lean;
            } else if let Some(j) = before {
                low = bend.joined(&ends[j], end, &flange.corners, gap)?[1];
            }
            if let Some(lean) = back[1] {
                high[1] = lean;
            } else if let Some(j) = next[i] {
                high = bend.joined(end, &ends[j], &flange.corners, gap)?[0];
            }
        }
        let wide = |h: f64| high[0] + high[1] * h - low[0] - low[1] * h;
        if wide(0.0) <= tolerance || wide(length) <= tolerance {
            return fail("the walls beside one leave nothing of it before its length is out");
        }
        if (low, high) == ([from, 0.0], [to, 0.0]) {
            out.walls
                .push(vec![bend.wall(end, length, from, to, tolerance)?]);
        } else {
            out.walls.push(vec![
                bend.wall(end, 0.0, from, to, tolerance)?,
                bend.plate(end, length, low, high, tolerance)?,
            ]);
        }
        if let (Some(r), &[width, depth]) = (&flange.relief, slot) {
            for (at, way, inset) in [(from, -1.0, from), (to, 1.0, end.wide - to)] {
                if inset > tolerance {
                    out.slots
                        .push(end.slot(r.round, [at, way], width, depth, inset, tolerance)?);
                }
            }
        }
    }
    Ok(out)
}

/// How a wall is bent.
struct Turned {
    radius: f64,
    angle: f64,
}

impl Turned {
    /// Out from the edge and up from it: so far from the bend's middle at its
    /// end, and `along` the flat part.
    fn out(&self, far: f64, along: f64) -> [f64; 2] {
        let (s, c) = self.angle.sin_cos();
        [far * s + along * c, self.radius - far * c + along * s]
    }

    /// Bend and flat part in one.
    fn wall(
        &self,
        end: &End,
        length: f64,
        from: f64,
        to: f64,
        tolerance: f64,
    ) -> Result<Built, CadError> {
        let (r, t, angle) = (self.radius, end.thick, self.angle);
        let centre = [0.0, r];
        let out = |far, along| self.out(far, along);
        let line = |from, to| SegmentShape::Line { from, to };
        let mut outline = vec![
            (0, line([0.0, 0.0], [0.0, -t])),
            (
                1,
                SegmentShape::Arc {
                    center: centre,
                    radius: r + t,
                    start: -FRAC_PI_2,
                    sweep: angle,
                },
            ),
        ];
        let long = length > tolerance;
        if long {
            outline.push((2, line(out(r + t, 0.0), out(r + t, length))));
        }
        outline.push((3, line(out(r + t, length), out(r, length))));
        if long {
            outline.push((4, line(out(r, length), out(r, 0.0))));
        }
        outline.push((
            5,
            SegmentShape::Arc {
                center: centre,
                radius: r,
                start: angle - FRAC_PI_2,
                sweep: -angle,
            },
        ));
        let built = extrude(&profile(outline), &end.frame, from, to, 0.0, tolerance)?;
        Ok(named(built, ENDS[0], ENDS[1]))
    }

    /// A flat part alone, its ends leaning.
    fn plate(
        &self,
        end: &End,
        length: f64,
        low: Side,
        high: Side,
        tolerance: f64,
    ) -> Result<Built, CadError> {
        let at = |s: Side, h: f64| [s[0] + s[1] * h, h];
        let corners = [
            at(low, 0.0),
            at(high, 0.0),
            at(high, length),
            at(low, length),
        ];
        // Its foot, which goes, then as a whole wall's faces are named.
        let outline = [8, ENDS[1], 3, ENDS[0]].into_iter().enumerate();
        let outline = outline.map(|(k, curve)| {
            let (from, to) = (corners[k], corners[(k + 1) % 4]);
            (curve, SegmentShape::Line { from, to })
        });
        let on = end.at(self.out(self.radius, 0.0), 0.0);
        let w = v3::sub(end.at(self.out(self.radius, 1.0), 0.0), on);
        let along = end.frame.normal();
        let frame = Frame::facing(on, v3::cross(along, w), along)
            .ok_or_else(|| CadError("a wall has no direction".into()))?;
        let built = extrude(
            &profile(outline.collect()),
            &frame,
            -end.thick,
            0.0,
            0.0,
            tolerance,
        )?;
        Ok(named(built, 2, 4))
    }

    /// How far from a corner that goes in, from `a` to `b`, the bends stop,
    /// and how much further the walls for each unit up them. `None` at one
    /// that sticks out.
    fn inward(&self, a: &End, b: &End, gap: f64) -> Option<[f64; 2]> {
        let (u, v) = (a.frame.normal(), b.frame.normal());
        let turn = v3::dot(v3::cross(u, v), a.frame.y).atan2(v3::dot(u, v));
        if turn <= 0.0 {
            return None;
        }
        let (s, c) = (0.5 * turn).sin_cos();
        // The flat sheet is never longer than the bend's outer side.
        let bend = self.angle * (self.radius + a.thick);
        Some([bend * s / c + 0.5 * gap / c, s / c])
    }

    /// Where the flat parts of two walls stop at the corner from `a` to `b`:
    /// the far end of the one, and the near end of the other.
    fn joined(&self, a: &End, b: &End, how: &Corners, gap: f64) -> Result<[Side; 2], CadError> {
        let (u, v) = (a.frame.normal(), b.frame.normal());
        let up = a.frame.y;
        let corner = b.frame.origin;
        // Square to a wall, out of the tray, and how far out its faces are.
        let facing = |e: &End| {
            let (s, c) = self.angle.sin_cos();
            v3::sub(v3::scale(e.frame.x, s), v3::scale(up, c))
        };
        let face = |e: &End, far: f64| {
            let p = e.at(self.out(far, 0.0), 0.0);
            v3::dot(facing(e), v3::sub(p, corner))
        };
        // A wall up to a plane, its normal towards it, from the corner.
        let until = |e: &End, n: V3, off: f64, last: bool| -> Result<Side, CadError> {
            let run = v3::dot(e.frame.normal(), n);
            if run.abs() < 1e-3 {
                return fail("the walls are bent too far to meet");
            }
            let of = |far: f64| -> Side {
                let p = e.at(self.out(far, 0.0), 0.0);
                let w = v3::sub(e.at(self.out(far, 1.0), 0.0), p);
                [
                    (off - v3::dot(n, v3::sub(p, corner))) / run,
                    -v3::dot(n, w) / run,
                ]
            };
            let (p, q) = (of(self.radius), of(self.radius + e.thick));
            Ok(if (p[0] < q[0]) == last { p } else { q })
        };
        match how {
            Corners::Over { .. } => Ok([
                until(a, facing(b), face(b, self.radius + b.thick), true)?,
                until(b, facing(a), face(a, self.radius) - gap, false)?,
            ]),
            _ => {
                let n = v3::normalize(v3::add(u, v))
                    .ok_or_else(|| CadError("the sheet has no corner there".into()))?;
                Ok([
                    until(a, n, -0.5 * gap, true)?,
                    until(b, n, 0.5 * gap, false)?,
                ])
            }
        }
    }
}

fn profile(outline: Vec<(usize, SegmentShape)>) -> Profile {
    let outer = outline.into_iter().map(|(k, shape)| Segment {
        curve: CurveId(k as u64),
        shape,
    });
    Profile {
        outer: outer.collect(),
        holes: Vec::new(),
    }
}

/// With numbers for its two ends too.
fn named(mut built: Built, start: usize, end: usize) -> Built {
    for s in &mut built.faces {
        let curve = match *s {
            FaceSource::Start => CurveId(start as u64),
            FaceSource::End => CurveId(end as u64),
            FaceSource::Side { curve, .. } => curve,
        };
        *s = FaceSource::Side { curve, piece: 0 };
    }
    built
}

/// The end of a sheet along an edge.
struct End {
    /// Across it: out, and up from the face it is bent towards.
    frame: Frame,
    thick: f64,
    wide: f64,
}

impl End {
    fn far(&self) -> V3 {
        v3::add(self.frame.origin, v3::scale(self.frame.normal(), self.wide))
    }

    /// So far out and up from the edge, and along it.
    fn at(&self, p: [f64; 2], along: f64) -> V3 {
        let p = self.frame.point(p);
        v3::add(p, v3::scale(self.frame.normal(), along))
    }

    /// A slot from `at` along the edge, to one side of it.
    fn slot(
        &self,
        round: bool,
        [at, way]: [f64; 2],
        width: f64,
        depth: f64,
        inset: f64,
        tolerance: f64,
    ) -> Result<Built, CadError> {
        if !(width > tolerance && depth > tolerance && width.is_finite() && depth.is_finite()) {
            return fail("a relief needs a width and a depth");
        }
        if width > inset + tolerance {
            return fail("a relief is no wider than the flange's inset");
        }
        let deep = if round { depth - 0.5 * width } else { depth };
        if deep <= tolerance {
            return fail("a round relief is deeper than half its width");
        }
        // Along the edge, and into the sheet.
        let (lo, hi) = if way > 0.0 {
            (at, at + width)
        } else {
            (at - width, at)
        };
        let line = |from, to| SegmentShape::Line { from, to };
        let bottom = if round {
            SegmentShape::Arc {
                center: [0.5 * (lo + hi), deep],
                radius: 0.5 * width,
                start: 0.0,
                sweep: PI,
            }
        } else {
            line([hi, deep], [lo, deep])
        };
        let outline = vec![
            (9, line([lo, 0.0], [hi, 0.0])),
            (10, line([hi, 0.0], [hi, deep])),
            (11, bottom),
            (12, line([lo, deep], [lo, 0.0])),
        ];
        let f = &self.frame;
        let frame = Frame::facing(f.origin, v3::scale(f.y, -1.0), f.normal())
            .ok_or_else(|| CadError("an edge has no direction".into()))?;
        let built = extrude(&profile(outline), &frame, 0.0, self.thick, 0.0, tolerance)?;
        Ok(named(built, 13, 14))
    }

    fn of(body: &Body, edge: usize, tolerance: f64) -> Result<End, CadError> {
        let no = || CadError("a flange needs a straight edge at the end of a flat sheet".into());
        let uses = edge_faces(body);
        let &[a, b] = &uses[edge][..] else {
            return Err(no());
        };
        let run = &body.edges()[edge].vertices;
        let run: Vec<V3> = run.iter().map(|&v| body.vertices()[v]).collect();
        let (p, q) = (run[0], run[run.len() - 1]);
        let way = v3::normalize(v3::sub(q, p)).ok_or_else(no)?;
        let size = v3::dist(p, q);
        let off = |x: V3| v3::norm(v3::cross(v3::sub(x, p), way));
        if run.iter().any(|x| off(*x) > 1e-7 * size) {
            return Err(no());
        }
        let facing = |f: usize| {
            let f = &body.faces()[f];
            let Surface::Plane { normal, .. } = body.surfaces()[f.surface] else {
                return None;
            };
            Some(if f.flipped {
                v3::scale(normal, -1.0)
            } else {
                normal
            })
        };
        let (na, nb) = (facing(a).ok_or_else(no)?, facing(b).ok_or_else(no)?);
        if v3::dot(na, nb).abs() > 1e-6 {
            return Err(no());
        }
        // How far each reaches from the edge: the end is the narrow one.
        let reach = |f: usize, into: V3| {
            let v = body.faces()[f].edges.iter();
            let v = v.flat_map(|&e| &body.edges()[e].vertices);
            v.map(|&v| v3::dot(v3::sub(body.vertices()[v], p), into))
                .fold(0.0, f64::max)
        };
        let (ra, rb) = (reach(a, v3::scale(nb, -1.0)), reach(b, v3::scale(na, -1.0)));
        let (side, up, out, thick) = if ra < rb {
            (a, nb, na, ra)
        } else {
            (b, na, nb, rb)
        };
        // Under it the sheet's other face, as far down everywhere.
        let under = body.faces()[side].edges.iter().any(|&e| {
            uses[e].iter().filter(|&&f| f != side).any(|&f| {
                let deep = v3::dot(v3::sub(p, body.vertices()[body.edges()[e].vertices[0]]), up);
                facing(f).is_some_and(|n| v3::dot(n, up) < -1.0 + 1e-9)
                    && (deep - thick).abs() <= tolerance
            })
        });
        // An edge shorter than that is one through the sheet.
        if !under || thick <= tolerance || thick > size {
            return Err(no());
        }
        let along = v3::cross(out, up);
        let from = if v3::dot(way, along) > 0.0 { p } else { q };
        let frame = Frame::facing(from, along, out).ok_or_else(no)?;
        Ok(End {
            frame,
            thick,
            wide: size,
        })
    }
}
