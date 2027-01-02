//! The closed outlines a sketch draws.

use super::sketch::{dist, Constraint, CurveId, PointId, Sketch, SketchCurve};
use std::collections::HashMap;
use std::f64::consts::TAU;

/// One side of an outline.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Segment {
    /// The sketch curve it is, which names the face it makes.
    pub curve: CurveId,
    pub shape: SegmentShape,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SegmentShape {
    Line {
        from: [f64; 2],
        to: [f64; 2],
    },
    /// From angle `start`, turning by `sweep`: positive is anticlockwise, and
    /// a whole turn is a circle.
    Arc {
        center: [f64; 2],
        radius: f64,
        start: f64,
        sweep: f64,
    },
}

impl SegmentShape {
    /// The point a share `t` (0 to 1) of the way along.
    pub fn at(&self, t: f64) -> [f64; 2] {
        match *self {
            SegmentShape::Line { from, to } => [
                from[0] + (to[0] - from[0]) * t,
                from[1] + (to[1] - from[1]) * t,
            ],
            SegmentShape::Arc {
                center,
                radius,
                start,
                sweep,
            } => {
                let (s, c) = (start + sweep * t).sin_cos();
                [center[0] + radius * c, center[1] + radius * s]
            }
        }
    }

    pub fn is_circle(&self) -> bool {
        matches!(self, SegmentShape::Arc { sweep, .. } if sweep.abs() >= TAU - 1e-12)
    }

    pub fn reversed(&self) -> SegmentShape {
        match *self {
            SegmentShape::Line { from, to } => SegmentShape::Line { from: to, to: from },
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
        }
    }

    pub fn length(&self) -> f64 {
        match *self {
            SegmentShape::Line { from, to } => dist(from, to),
            SegmentShape::Arc { radius, sweep, .. } => radius * sweep.abs(),
        }
    }

    /// Its part of twice the area to its left about the origin, exactly.
    fn twice_area(&self) -> f64 {
        let (a, b) = (self.at(0.0), self.at(1.0));
        let chord = a[0] * b[1] - a[1] * b[0];
        match *self {
            SegmentShape::Line { .. } => chord,
            // The sliver between the arc and its chord.
            SegmentShape::Arc { radius, sweep, .. } => {
                chord + radius * radius * (sweep - sweep.sin())
            }
        }
    }
}

/// A region: an outline anticlockwise and the holes in it clockwise, so the
/// region is on the left of every segment.
#[derive(Debug, Clone, PartialEq)]
pub struct Profile {
    pub outer: Vec<Segment>,
    pub holes: Vec<Vec<Segment>>,
}

impl Profile {
    /// Its outlines, the outer first.
    pub fn contours(&self) -> impl Iterator<Item = &Vec<Segment>> {
        std::iter::once(&self.outer).chain(&self.holes)
    }

    pub fn area(&self) -> f64 {
        self.contours().map(|c| area(c)).sum()
    }
}

/// Signed: positive anticlockwise.
fn area(contour: &[Segment]) -> f64 {
    contour.iter().map(|s| s.shape.twice_area()).sum::<f64>() / 2.0
}

/// Why a sketch has no profiles.
#[derive(Debug, Clone, PartialEq)]
pub enum ProfileError {
    /// Nothing closed, or nothing at all.
    Empty,
    /// An outline stops here.
    Open([f64; 2]),
    /// More than two curves meet here.
    Branching([f64; 2]),
    /// Two outlines, or two parts of one, cross.
    Crossing(CurveId, CurveId),
}

impl std::fmt::Display for ProfileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ProfileError::Empty => write!(f, "the sketch has no closed outline"),
            ProfileError::Open(p) => write!(f, "an outline is open at {}, {}", p[0], p[1]),
            ProfileError::Branching(p) => {
                write!(f, "more than two curves meet at {}, {}", p[0], p[1])
            }
            ProfileError::Crossing(a, b) => {
                write!(f, "curves {} and {} cross", a.index(), b.index())
            }
        }
    }
}
impl std::error::Error for ProfileError {}

impl Sketch {
    /// The regions its curves close off, construction ones aside. One inside
    /// another is a hole in it; one inside that is a region again.
    pub fn profiles(&self) -> Result<Vec<Profile>, ProfileError> {
        let mut contours = self.contours()?;
        if contours.is_empty() {
            return Err(ProfileError::Empty);
        }
        let outlines: Vec<Outline> = contours.iter().map(|c| sample(c)).collect();
        check_crossings(&outlines)?;
        // How many others each is inside.
        let depth: Vec<usize> = (0..contours.len())
            .map(|i| {
                let p = outlines[i][0].1;
                (0..contours.len())
                    .filter(|&j| j != i && inside(p, &outlines[j]))
                    .count()
            })
            .collect();
        for (i, c) in contours.iter_mut().enumerate() {
            let out = depth[i].is_multiple_of(2);
            if (area(c) > 0.0) != out {
                c.reverse();
                c.iter_mut().for_each(|s| s.shape = s.shape.reversed());
            }
        }
        let mut profiles = Vec::new();
        for i in (0..contours.len()).filter(|&i| depth[i].is_multiple_of(2)) {
            let holes = (0..contours.len())
                .filter(|&j| depth[j] == depth[i] + 1 && inside(outlines[j][0].1, &outlines[i]))
                .map(|j| contours[j].clone())
                .collect();
            profiles.push(Profile {
                outer: contours[i].clone(),
                holes,
            });
        }
        Ok(profiles)
    }

    /// Its one open line, in the way its first curve was drawn.
    #[cfg(feature = "brep-kernel")]
    pub(super) fn chain(&self) -> Result<Vec<Segment>, String> {
        let mut rest: Vec<Segment> = Vec::new();
        for (curve, c) in self.curves().filter(|c| !self.is_construction(c.0)) {
            let shape = match c {
                SketchCurve::Line { from, to } => SegmentShape::Line {
                    from: self.position(from),
                    to: self.position(to),
                },
                SketchCurve::Arc { center, from, to } => {
                    let (c, a, b) = (
                        self.position(center),
                        self.position(from),
                        self.position(to),
                    );
                    let angle = |p: [f64; 2]| (p[1] - c[1]).atan2(p[0] - c[0]);
                    SegmentShape::Arc {
                        center: c,
                        radius: dist(c, a),
                        start: angle(a),
                        sweep: (angle(b) - angle(a)).rem_euclid(TAU),
                    }
                }
                SketchCurve::Circle { .. } => return Err("a rib's line is open".into()),
            };
            rest.push(Segment { curve, shape });
        }
        if rest.is_empty() {
            return Err("the sketch has no line for a rib".into());
        }
        let size: f64 = rest.iter().map(|s| s.shape.length()).sum();
        let meets = |a: [f64; 2], b: [f64; 2]| dist(a, b) <= 1e-9 * size;
        let mut line = vec![rest.remove(0)];
        while !rest.is_empty() {
            let (a, b) = (line[0].shape.at(0.0), line[line.len() - 1].shape.at(1.0));
            let next = rest.iter().enumerate().find_map(|(i, s)| {
                let (p, q) = (s.shape.at(0.0), s.shape.at(1.0));
                Some(match () {
                    _ if meets(b, p) => (i, true, false),
                    _ if meets(b, q) => (i, true, true),
                    _ if meets(a, q) => (i, false, false),
                    _ if meets(a, p) => (i, false, true),
                    _ => return None,
                })
            });
            let Some((i, end, turned)) = next else {
                return Err("a rib is made from one line, and there are more".into());
            };
            let mut s = rest.remove(i);
            if turned {
                s.shape = s.shape.reversed();
            }
            match end {
                true => line.push(s),
                false => line.insert(0, s),
            }
        }
        if meets(line[0].shape.at(0.0), line[line.len() - 1].shape.at(1.0)) {
            return Err("a rib's line is open".into());
        }
        Ok(line)
    }

    /// Curves joined end to end into loops, whichever way round.
    fn contours(&self) -> Result<Vec<Vec<Segment>>, ProfileError> {
        // Points that are one: by constraint, or by being in one place.
        let n = self.point_count();
        let spots: Vec<[f64; 2]> = self.points().map(|p| p.1).collect();
        let place = |p: PointId| self.points.at(p.0).expect("a point of this sketch");
        let mut root: Vec<usize> = (0..n).collect();
        fn find(root: &mut [usize], mut i: usize) -> usize {
            while root[i] != i {
                root[i] = root[root[i]];
                i = root[i];
            }
            i
        }
        for (_, c) in self.constraints() {
            if let Constraint::Coincident(a, b) = c {
                let (a, b) = (find(&mut root, place(*a)), find(&mut root, place(*b)));
                root[a] = b;
            }
        }
        let at = |i: usize| spots[i];
        let size = (0..n).map(|i| dist(at(0), at(i))).fold(0.0, f64::max);
        let mut by_x: Vec<usize> = (0..n).collect();
        by_x.sort_by(|&a, &b| at(a)[0].total_cmp(&at(b)[0]));
        for (k, &i) in by_x.iter().enumerate() {
            for &j in &by_x[k + 1..] {
                if at(j)[0] - at(i)[0] > 1e-9 * size {
                    break;
                }
                if dist(at(i), at(j)) <= 1e-9 * size {
                    let (a, b) = (find(&mut root, i), find(&mut root, j));
                    root[a] = b;
                }
            }
        }

        let mut loops = Vec::new();
        // Each open curve, as its two ends and its shape.
        let mut parts: Vec<(usize, usize, Segment)> = Vec::new();
        for (curve, c) in self.curves() {
            if self.is_construction(curve) {
                continue;
            }
            match c {
                SketchCurve::Line { from, to } => {
                    let shape = SegmentShape::Line {
                        from: at(place(from)),
                        to: at(place(to)),
                    };
                    let (a, b) = (find(&mut root, place(from)), find(&mut root, place(to)));
                    if a != b {
                        parts.push((a, b, Segment { curve, shape }));
                    }
                }
                SketchCurve::Arc { center, from, to } => {
                    let (c, a, b) = (at(place(center)), at(place(from)), at(place(to)));
                    let angle = |p: [f64; 2]| (p[1] - c[1]).atan2(p[0] - c[0]);
                    let start = angle(a);
                    let mut sweep = (angle(b) - start).rem_euclid(TAU);
                    let (ia, ib) = (find(&mut root, place(from)), find(&mut root, place(to)));
                    if ia == ib {
                        sweep = TAU;
                    }
                    let shape = SegmentShape::Arc {
                        center: c,
                        radius: dist(c, a),
                        start,
                        sweep,
                    };
                    if ia == ib {
                        loops.push(vec![Segment { curve, shape }]);
                    } else {
                        parts.push((ia, ib, Segment { curve, shape }));
                    }
                }
                SketchCurve::Circle { center, .. } => {
                    let shape = SegmentShape::Arc {
                        center: at(place(center)),
                        radius: self.radius_of(curve).unwrap_or(0.0).abs(),
                        start: 0.0,
                        sweep: TAU,
                    };
                    loops.push(vec![Segment { curve, shape }]);
                }
            }
        }

        let mut meet: HashMap<usize, Vec<usize>> = HashMap::new();
        for (i, p) in parts.iter().enumerate() {
            meet.entry(p.0).or_default().push(i);
            meet.entry(p.1).or_default().push(i);
        }
        let mut nodes: Vec<(&usize, &Vec<usize>)> = meet.iter().collect();
        nodes.sort();
        for (&node, here) in nodes {
            match here.len() {
                1 => return Err(ProfileError::Open(at(node))),
                2 => {}
                _ => return Err(ProfileError::Branching(at(node))),
            }
        }
        let mut used = vec![false; parts.len()];
        for first in 0..parts.len() {
            if used[first] {
                continue;
            }
            let (start, mut end, seg) = parts[first];
            used[first] = true;
            let mut ring = vec![seg];
            while end != start {
                let next = meet[&end].iter().copied().find(|&i| !used[i]);
                let Some(i) = next else {
                    return Err(ProfileError::Open(at(end)));
                };
                used[i] = true;
                let (a, b, mut seg) = parts[i];
                if a == end {
                    end = b;
                } else {
                    seg.shape = seg.shape.reversed();
                    end = a;
                }
                ring.push(seg);
            }
            loops.push(ring);
        }
        Ok(loops)
    }
}

/// A loop as a polygon, each point with the curve that leaves it.
type Outline = Vec<(CurveId, [f64; 2])>;

/// Arcs in steps of a few degrees.
pub(super) fn sample(contour: &[Segment]) -> Outline {
    let mut out = Vec::new();
    for s in contour {
        let n = match s.shape {
            SegmentShape::Line { .. } => 1,
            SegmentShape::Arc { sweep, .. } => (sweep.abs() / 0.05).ceil().max(2.0) as usize,
        };
        out.extend((0..n).map(|i| (s.curve, s.shape.at(i as f64 / n as f64))));
    }
    out
}

fn inside(p: [f64; 2], polygon: &[(CurveId, [f64; 2])]) -> bool {
    let mut odd = false;
    for i in 0..polygon.len() {
        let (a, b) = (polygon[i].1, polygon[(i + 1) % polygon.len()].1);
        if (a[1] > p[1]) != (b[1] > p[1])
            && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0]
        {
            odd = !odd;
        }
    }
    odd
}

pub(super) fn check_crossings(outlines: &[Outline]) -> Result<(), ProfileError> {
    // Every side of every outline, from left to right.
    type Side = ([f64; 2], [f64; 2], CurveId, (usize, usize));
    let mut sides: Vec<Side> = Vec::new();
    for (o, pts) in outlines.iter().enumerate() {
        for i in 0..pts.len() {
            sides.push((pts[i].1, pts[(i + 1) % pts.len()].1, pts[i].0, (o, i)));
        }
    }
    let low = |s: &Side| s.0[0].min(s.1[0]);
    sides.sort_by(|a, b| low(a).total_cmp(&low(b)));
    let turn = |a: [f64; 2], b: [f64; 2], c: [f64; 2]| {
        (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
    };
    for (k, s) in sides.iter().enumerate() {
        for t in &sides[k + 1..] {
            if low(t) > s.0[0].max(s.1[0]) {
                break;
            }
            let ((o, i), (p, j)) = (s.3, t.3);
            let n = outlines[o].len();
            if o == p && ((i + 1) % n == j || (j + 1) % n == i) {
                continue;
            }
            let (d1, d2) = (turn(s.0, s.1, t.0), turn(s.0, s.1, t.1));
            let (d3, d4) = (turn(t.0, t.1, s.0), turn(t.0, t.1, s.1));
            if d1 * d2 < 0.0 && d3 * d4 < 0.0 {
                return Err(ProfileError::Crossing(s.2, t.2));
            }
        }
    }
    Ok(())
}
