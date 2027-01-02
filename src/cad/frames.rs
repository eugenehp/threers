//! Frames of bars cut from stock, and the list to cut them by.

use super::build::{extrude, Frame};
use super::history::Part;
use super::profile::{Profile, Segment, SegmentShape};
use super::sketch::CurveId;
use super::CadError;
use crate::brep::{Body, BooleanOp};
use crate::nurbs::{v3, V3};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

type V2 = [f64; 2];

/// What a bar is cut from. Sizes are in the units of the frame; the standard
/// ones are in millimetres.
#[derive(Debug, Clone, PartialEq)]
pub enum Stock {
    /// A hollow section, or a solid bar if `wall` is 0. Hollow ones have
    /// corners as cold-formed tube does, rounded by twice the wall.
    Box { wide: f64, high: f64, wall: f64 },
    /// A tube, or a solid bar if `wall` is 0.
    Round { across: f64, wall: f64 },
    /// Equal or unequal angle, its corner at the lower left. Corners are sharp.
    Angle { wide: f64, high: f64, thick: f64 },
    /// A channel, open to the right. Corners are sharp.
    Channel {
        high: f64,
        wide: f64,
        web: f64,
        flange: f64,
    },
    /// An I or H beam, rounded where the web meets the flanges.
    Beam {
        high: f64,
        wide: f64,
        web: f64,
        flange: f64,
        root: f64,
    },
    /// Any outline, its bar running through the origin.
    Own { name: String, profile: Profile },
}

/// Beams by name: high, wide, web, flange and root.
const BEAMS: [(&str, [f64; 5]); 17] = [
    ("IPE 80", [80.0, 46.0, 3.8, 5.2, 5.0]),
    ("IPE 100", [100.0, 55.0, 4.1, 5.7, 7.0]),
    ("IPE 120", [120.0, 64.0, 4.4, 6.3, 7.0]),
    ("IPE 140", [140.0, 73.0, 4.7, 6.9, 7.0]),
    ("IPE 160", [160.0, 82.0, 5.0, 7.4, 9.0]),
    ("IPE 180", [180.0, 91.0, 5.3, 8.0, 9.0]),
    ("IPE 200", [200.0, 100.0, 5.6, 8.5, 12.0]),
    ("IPE 220", [220.0, 110.0, 5.9, 9.2, 12.0]),
    ("IPE 240", [240.0, 120.0, 6.2, 9.8, 15.0]),
    ("IPE 270", [270.0, 135.0, 6.6, 10.2, 15.0]),
    ("IPE 300", [300.0, 150.0, 7.1, 10.7, 15.0]),
    ("HEA 100", [96.0, 100.0, 5.0, 8.0, 12.0]),
    ("HEA 120", [114.0, 120.0, 5.0, 8.0, 12.0]),
    ("HEA 140", [133.0, 140.0, 5.5, 8.5, 12.0]),
    ("HEA 160", [152.0, 160.0, 6.0, 9.0, 15.0]),
    ("HEA 180", [171.0, 180.0, 6.0, 9.5, 15.0]),
    ("HEA 200", [190.0, 200.0, 6.5, 10.0, 18.0]),
];

fn fail<T>(m: impl Into<String>) -> Result<T, CadError> {
    Err(CadError(m.into()))
}

impl Stock {
    /// By what it is called: `"IPE 200"` and `"HEA 120"` as EN 10365 has them,
    /// square and rectangular tube as `"SHS 40x3"` and `"RHS 60x40x3"`, round
    /// tube as `"CHS 48.3x3.2"`, angle as `"L 50x30x5"`, and flat and round bar
    /// as `"FLAT 50x8"` and `"BAR 12"`.
    pub fn named(name: &str) -> Option<Stock> {
        let name = name.trim().to_ascii_uppercase();
        let (kind, sizes) = name.split_at(name.find(|c: char| c.is_ascii_digit())?);
        let kind = kind.trim();
        let tidy = format!("{kind} {sizes}");
        if let Some((_, [high, wide, web, flange, root])) = BEAMS.iter().find(|b| b.0 == tidy) {
            return Some(Stock::Beam {
                high: *high,
                wide: *wide,
                web: *web,
                flange: *flange,
                root: *root,
            });
        }
        let sizes: Option<Vec<f64>> = sizes.split('X').map(|s| s.trim().parse().ok()).collect();
        let stock = match (kind, &sizes?[..]) {
            ("SHS", &[a, wall]) => Stock::Box {
                wide: a,
                high: a,
                wall,
            },
            ("SHS" | "RHS", &[high, wide, wall]) => Stock::Box { wide, high, wall },
            ("CHS", &[across, wall]) => Stock::Round { across, wall },
            ("L", &[high, wide, thick]) => Stock::Angle { wide, high, thick },
            ("FLAT", &[wide, high]) => Stock::Box {
                wide,
                high,
                wall: 0.0,
            },
            ("BAR", &[across]) => Stock::Round { across, wall: 0.0 },
            _ => return None,
        };
        stock.profile().ok().map(|_| stock)
    }

    /// The name to cut it by.
    pub fn name(&self) -> String {
        match self {
            Stock::Box { wide, high, wall } if *wall == 0.0 => format!("FLAT {wide}x{high}"),
            Stock::Box { wide, high, wall } if wide == high => format!("SHS {wide}x{wall}"),
            Stock::Box { wide, high, wall } => format!("RHS {high}x{wide}x{wall}"),
            Stock::Round { across, wall } if *wall == 0.0 => format!("BAR {across}"),
            Stock::Round { across, wall } => format!("CHS {across}x{wall}"),
            Stock::Angle { wide, high, thick } => format!("L {high}x{wide}x{thick}"),
            Stock::Channel {
                high,
                wide,
                web,
                flange,
            } => format!("C {high}x{wide}x{web}x{flange}"),
            Stock::Beam {
                high,
                wide,
                web,
                flange,
                root,
            } => {
                let all = [*high, *wide, *web, *flange, *root];
                BEAMS.iter().find(|b| b.1 == all).map_or_else(
                    || format!("I {high}x{wide}x{web}x{flange}"),
                    |b| b.0.to_string(),
                )
            }
            Stock::Own { name, .. } => name.clone(),
        }
    }

    /// Its outline, about the middle of its height and width.
    pub fn profile(&self) -> Result<Profile, CadError> {
        let positive = |sizes: &[f64]| sizes.iter().all(|s| *s > 0.0 && s.is_finite());
        let no = || fail(format!("no bar has the sizes of {}", self.name()));
        Ok(match *self {
            Stock::Box { wide, high, wall } => {
                let least = wide.min(high);
                if !positive(&[wide, high]) || !(0.0..0.25 * least).contains(&wall) {
                    return no();
                }
                let (w, h) = (0.5 * wide, 0.5 * high);
                let outer = rounded([w, h], 2.0 * wall, 0);
                let holes = match wall > 0.0 {
                    true => vec![backwards(rounded([w - wall, h - wall], wall, 8))],
                    false => vec![],
                };
                Profile { outer, holes }
            }
            Stock::Round { across, wall } => {
                let r = 0.5 * across;
                if !positive(&[across]) || !(0.0..r).contains(&wall) {
                    return no();
                }
                let ring = |r: f64, k: usize, sweep: f64| {
                    vec![Segment {
                        curve: CurveId(k as u64),
                        shape: SegmentShape::Arc {
                            center: [0.0; 2],
                            radius: r,
                            start: 0.0,
                            sweep,
                        },
                    }]
                };
                let holes = match wall > 0.0 {
                    true => vec![ring(r - wall, 1, -TAU)],
                    false => vec![],
                };
                Profile {
                    outer: ring(r, 0, TAU),
                    holes,
                }
            }
            Stock::Angle { wide, high, thick } => {
                if !positive(&[wide, high, thick]) || thick >= wide.min(high) {
                    return no();
                }
                let (w, h, t) = (0.5 * wide, 0.5 * high, thick);
                sharp(&[
                    [-w, -h],
                    [w, -h],
                    [w, t - h],
                    [t - w, t - h],
                    [t - w, h],
                    [-w, h],
                ])
            }
            Stock::Channel {
                high,
                wide,
                web,
                flange,
            } => {
                if !positive(&[high, wide, web, flange]) || web >= wide || 2.0 * flange >= high {
                    return no();
                }
                let (w, h) = (0.5 * wide, 0.5 * high);
                sharp(&[
                    [-w, -h],
                    [w, -h],
                    [w, flange - h],
                    [web - w, flange - h],
                    [web - w, h - flange],
                    [w, h - flange],
                    [w, h],
                    [-w, h],
                ])
            }
            Stock::Beam {
                high,
                wide,
                web,
                flange,
                root,
            } => {
                let room = (0.5 * (wide - web)).min(0.5 * high - flange);
                if !positive(&[high, wide, web, flange]) || !(root >= 0.0 && root < room) {
                    return no();
                }
                let (w, h, s, f, r) = (0.5 * wide, 0.5 * high, 0.5 * web, flange, root);
                let mut shapes = Vec::new();
                for side in [1.0, -1.0] {
                    // Up the right side, then down the left: the same turned
                    // half round.
                    let p = |x: f64, y: f64| [side * x, side * y];
                    let l = |a: V2, b: V2| SegmentShape::Line { from: a, to: b };
                    let arc = |c: V2, start: f64| SegmentShape::Arc {
                        center: c,
                        radius: r,
                        start: start + if side < 0.0 { PI } else { 0.0 },
                        sweep: -FRAC_PI_2,
                    };
                    shapes.push(l(p(-w, -h), p(w, -h)));
                    shapes.push(l(p(w, -h), p(w, f - h)));
                    shapes.push(l(p(w, f - h), p(s + r, f - h)));
                    if r > 0.0 {
                        shapes.push(arc(p(s + r, f - h + r), -FRAC_PI_2));
                    }
                    shapes.push(l(p(s, f - h + r), p(s, h - f - r)));
                    if r > 0.0 {
                        shapes.push(arc(p(s + r, h - f - r), PI));
                    }
                    shapes.push(l(p(s + r, h - f), p(w, h - f)));
                    shapes.push(l(p(w, h - f), p(w, h)));
                }
                Profile {
                    outer: numbered(shapes, 0),
                    holes: vec![],
                }
            }
            Stock::Own { ref profile, .. } => profile.clone(),
        })
    }
}

fn numbered(shapes: Vec<SegmentShape>, first: usize) -> Vec<Segment> {
    let on = |(k, shape)| Segment {
        curve: CurveId((first + k) as u64),
        shape,
    };
    shapes.into_iter().enumerate().map(on).collect()
}

fn sharp(points: &[V2]) -> Profile {
    let n = points.len();
    let line = |i: usize| SegmentShape::Line {
        from: points[i],
        to: points[(i + 1) % n],
    };
    Profile {
        outer: numbered((0..n).map(line).collect(), 0),
        holes: vec![],
    }
}

/// A rectangle with rounded corners, anticlockwise.
fn rounded([w, h]: V2, r: f64, first: usize) -> Vec<Segment> {
    let corners = [[w, -h], [w, h], [-w, h], [-w, -h]];
    let ways = [[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0]];
    let mut out = Vec::new();
    for k in 0..4 {
        let (c, d, e) = (corners[k], ways[k], ways[(k + 1) % 4]);
        let b = corners[(k + 3) % 4];
        let from = [b[0] + d[0] * r, b[1] + d[1] * r];
        let to = [c[0] - d[0] * r, c[1] - d[1] * r];
        out.push(SegmentShape::Line { from, to });
        if r > 0.0 {
            out.push(SegmentShape::Arc {
                center: [to[0] + e[0] * r, to[1] + e[1] * r],
                radius: r,
                start: FRAC_PI_2 * (k as f64 - 1.0),
                sweep: FRAC_PI_2,
            });
        }
    }
    numbered(out, first)
}

fn backwards(mut ring: Vec<Segment>) -> Vec<Segment> {
    ring.reverse();
    ring.iter_mut().for_each(|s| s.shape = s.shape.reversed());
    ring
}

/// A bar between two points.
#[derive(Debug, Clone, PartialEq)]
pub struct Bar {
    pub name: String,
    pub from: V3,
    pub to: V3,
    pub stock: Stock,
    /// Where the height of its outline points, as near as square to it goes.
    pub up: V3,
}

/// How two bars that end at one point meet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Corner {
    /// Both cut to half the angle between them.
    #[default]
    Mitre,
    /// The bar that comes first runs to the far side of the other, which
    /// stops at it.
    Butt,
}

/// Bars that meet, cut to fit: a mitre or a butt where two end at one point,
/// and where one ends at the middle of another, it stops at its side. Where
/// more than two end at one point, each stops at those before it.
///
/// ```
/// use threers::cad::{Corner, FrameDesign, Stock};
///
/// // A square of tube, with a bar across.
/// let tube = Stock::named("SHS 40x3").unwrap();
/// let mut f = FrameDesign::new(Corner::Mitre);
/// let p = [[0.0, 0.0, 0.0], [600.0, 0.0, 0.0], [600.0, 400.0, 0.0], [0.0, 400.0, 0.0]];
/// for i in 0..4 {
///     f.bar("side", p[i], p[(i + 1) % 4], tube.clone());
/// }
/// f.bar("middle", [300.0, 0.0, 0.0], [300.0, 400.0, 0.0], tube);
/// let made = f.build(1e-2)?;
///
/// let list = made.cut_list(0.1);
/// assert_eq!(list.len(), 3);
/// // The two long ones, with a mitre of 45 degrees at each end.
/// assert_eq!((list[0].count, list[0].length.round()), (2, 640.0));
/// assert!((list[0].cuts[0].to_degrees() - 45.0).abs() < 1e-6);
/// // The one across fits between the sides.
/// assert_eq!((list[2].count, list[2].length.round()), (1, 360.0));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FrameDesign {
    pub bars: Vec<Bar>,
    pub corner: Corner,
    /// Corners that are other than the rest, by where they are.
    pub others: Vec<(V3, Corner)>,
}

/// A bar cut to fit.
#[derive(Debug, Clone)]
pub struct CutBar {
    pub name: String,
    pub stock: String,
    /// How long a piece of stock it takes, cut square.
    pub length: f64,
    /// How far each end is from square, in radians. One cut to go round a
    /// tube is as far as it would be from the tube's side.
    pub cuts: [f64; 2],
    pub body: Body,
}

/// What [`FrameDesign::build`] made.
#[derive(Debug, Clone, Default)]
pub struct BuiltFrame {
    /// In the order of the design.
    pub bars: Vec<CutBar>,
}

/// A line of a cut list.
#[derive(Debug, Clone, PartialEq)]
pub struct CutLine {
    pub stock: String,
    pub length: f64,
    /// The greater first.
    pub cuts: [f64; 2],
    pub count: usize,
    /// Of the bars, each once.
    pub names: Vec<String>,
}

/// What stops a bar at an end.
enum Stop {
    /// Square there.
    Free(f64),
    /// By a plane: a point of it and the way out of the bar.
    Plane(V3, V3),
    /// By a round bar.
    Round(usize),
}

struct Laid {
    way: V3,
    long: f64,
    frame: Frame,
    profile: Profile,
}

impl Laid {
    /// How far its outline reaches some way.
    fn reach(&self, way: V3) -> f64 {
        let d = [v3::dot(self.frame.x, way), v3::dot(self.frame.y, way)];
        let l = d[0].hypot(d[1]);
        let mut most = f64::MIN;
        for s in &self.profile.outer {
            let p = s.shape.at(0.0);
            most = most.max(p[0] * d[0] + p[1] * d[1]);
            if let SegmentShape::Arc {
                center,
                radius,
                start,
                sweep,
            } = s.shape
            {
                // Where it faces that way, if it does.
                let a = (d[1]).atan2(d[0]);
                let on = match sweep >= 0.0 {
                    true => (a - start).rem_euclid(TAU) <= sweep,
                    false => (start - a).rem_euclid(TAU) <= -sweep,
                };
                if on {
                    most = most.max(center[0] * d[0] + center[1] * d[1] + radius * l);
                }
            }
        }
        most
    }
}

impl FrameDesign {
    pub fn new(corner: Corner) -> FrameDesign {
        FrameDesign {
            corner,
            ..Default::default()
        }
    }

    /// A bar with its outline's height along z, or along y if it is upright.
    pub fn bar(&mut self, name: &str, from: V3, to: V3, stock: Stock) -> &mut Bar {
        let way = v3::sub(to, from);
        let steep = way[2].abs() > 0.99 * v3::norm(way);
        self.bars.push(Bar {
            name: name.into(),
            from,
            to,
            stock,
            up: if steep {
                [0.0, 1.0, 0.0]
            } else {
                [0.0, 0.0, 1.0]
            },
        });
        let last = self.bars.len() - 1;
        &mut self.bars[last]
    }

    /// Cuts every bar. Curved ends are followed within `tolerance`.
    pub fn build(&self, tolerance: f64) -> Result<BuiltFrame, CadError> {
        let bars = self.bars.iter().map(|b| {
            let d = v3::sub(b.to, b.from);
            let long = v3::norm(d);
            let none = || CadError(format!("{:?} has no length", b.name));
            let way = v3::normalize(d).ok_or_else(none)?;
            let side = v3::cross(b.up, way);
            let frame = (v3::norm(side) > 1e-9)
                .then(|| Frame::facing(b.from, way, side))
                .flatten()
                .ok_or_else(|| CadError(format!("{:?} runs the way its height does", b.name)))?;
            let profile = b.stock.profile()?;
            Ok(Laid {
                way,
                long,
                frame,
                profile,
            })
        });
        let bars = bars.collect::<Result<Vec<Laid>, CadError>>()?;
        let near = tolerance.max(1e-6);
        let mut out = BuiltFrame::default();
        for i in 0..bars.len() {
            let stops = [self.stop(&bars, i, 0, near)?, self.stop(&bars, i, 1, near)?];
            out.bars.push(self.cut(&bars, i, stops, tolerance)?);
        }
        Ok(out)
    }

    fn end(&self, i: usize, end: usize) -> V3 {
        [self.bars[i].from, self.bars[i].to][end]
    }

    fn stop(&self, bars: &[Laid], i: usize, end: usize, near: f64) -> Result<Stop, CadError> {
        let p = self.end(i, end);
        // Away from the joint, along this one.
        let away = |j: usize, e: usize| v3::scale(bars[j].way, if e == 0 { 1.0 } else { -1.0 });
        let mine = away(i, end);
        // Those that end here, and those that go past.
        let mut ends = Vec::new();
        let mut past = Vec::new();
        for j in (0..bars.len()).filter(|&j| j != i) {
            if let Some(e) = (0..2).find(|&e| v3::dist(self.end(j, e), p) <= near) {
                ends.push((j, e));
                continue;
            }
            let along = v3::dot(v3::sub(p, self.bars[j].from), bars[j].way);
            let on = v3::add(self.bars[j].from, v3::scale(bars[j].way, along));
            if along > 0.0 && along < bars[j].long && v3::dist(on, p) <= near {
                past.push(j);
            }
        }
        // At the side of another that runs on.
        let beside = |j: usize| -> Result<Stop, CadError> {
            let w = bars[j].way;
            let out = v3::sub(mine, v3::scale(w, v3::dot(mine, w)));
            let Some(out) = v3::normalize(out).filter(|_| v3::norm(out) > 1e-3) else {
                let (a, b) = (&self.bars[i].name, &self.bars[j].name);
                return fail(format!("{a:?} and {b:?} run the same way where they meet"));
            };
            if let Stock::Round { .. } = self.bars[j].stock {
                return Ok(Stop::Round(j));
            }
            let at = v3::add(p, v3::scale(out, bars[j].reach(out)));
            Ok(Stop::Plane(at, v3::scale(out, -1.0)))
        };
        if let Some(&j) = past.first() {
            return beside(j);
        }
        let corner = self.others.iter().find(|o| v3::dist(o.0, p) <= near);
        let corner = corner.map_or(self.corner, |o| o.1);
        let others: Vec<(usize, usize)> = ends;
        match (others.as_slice(), corner) {
            ([], _) => Ok(Stop::Free(0.0)),
            (&[(j, e)], Corner::Mitre) => {
                let theirs = away(j, e);
                let n = v3::sub(theirs, mine);
                match v3::normalize(n).filter(|_| v3::norm(n) > 1e-3) {
                    Some(n) => Ok(Stop::Plane(p, n)),
                    None => fail(format!(
                        "{:?} and {:?} lie on each other",
                        self.bars[i].name, self.bars[j].name
                    )),
                }
            }
            (all, _) => match all.iter().find(|o| o.0 < i) {
                Some(&(j, _)) => beside(j),
                // The first runs on over the next.
                None => {
                    let (j, _) = all[0];
                    let past = v3::scale(mine, -1.0);
                    let across = v3::dot(past, bars[j].way).abs() < 1e-6;
                    Ok(Stop::Free(match across {
                        true => bars[j].reach(past),
                        false => 0.0,
                    }))
                }
            },
        }
    }

    fn cut(
        &self,
        bars: &[Laid],
        i: usize,
        stops: [Stop; 2],
        tolerance: f64,
    ) -> Result<CutBar, CadError> {
        let b = &bars[i];
        let name = &self.bars[i].name;
        let wide = (0..8)
            .map(|k| {
                let (s, c) = (k as f64 * TAU / 8.0).sin_cos();
                b.reach(v3::add(v3::scale(b.frame.x, c), v3::scale(b.frame.y, s)))
            })
            .fold(0.0, f64::max);
        let square = |s: &Stop| match s {
            Stop::Free(more) => *more,
            // So far that the cut is all in it.
            Stop::Plane(at, out) => {
                let lean = v3::dot(*out, b.way).abs().max(1e-3);
                let p = v3::norm(v3::sub(*at, b.frame.origin)).min(v3::dist(
                    *at,
                    v3::add(b.frame.origin, v3::scale(b.way, b.long)),
                ));
                p + 2.0 * wide / lean + wide
            }
            Stop::Round(_) => 0.0,
        };
        let more = [square(&stops[0]), square(&stops[1])];
        let made = extrude(
            &b.profile,
            &b.frame,
            -more[0],
            b.long + more[1],
            0.0,
            tolerance,
        )?;
        let mut body = made.body;
        let mut cuts = [0.0; 2];
        for (k, stop) in stops.iter().enumerate() {
            let outward = v3::scale(b.way, if k == 0 { -1.0 } else { 1.0 });
            let tool = match stop {
                Stop::Free(_) => continue,
                Stop::Plane(at, out) => {
                    if v3::dot(*out, outward) < 1e-3 {
                        return fail(format!("{name:?} is cut along itself"));
                    }
                    cuts[k] = v3::dot(*out, outward).min(1.0).acos();
                    let far = 4.0 * (b.long + more[0] + more[1] + wide);
                    let f = Frame::facing(*at, *out, b.frame.x);
                    let f = f.ok_or_else(|| CadError("a cut has no direction".into()))?;
                    let h = 0.5 * far;
                    let p = sharp(&[[-h, -h], [h, -h], [h, h], [-h, h]]);
                    extrude(&p, &f, 0.0, far, 0.0, tolerance)?.body
                }
                Stop::Round(j) => {
                    let o = &bars[*j];
                    let lean = v3::dot(o.way, outward);
                    cuts[k] = lean.abs().min(1.0).asin();
                    let solid = Profile {
                        outer: o.profile.outer.clone(),
                        holes: vec![],
                    };
                    let past = 2.0 * wide;
                    extrude(&solid, &o.frame, -past, o.long + past, 0.0, tolerance)?.body
                }
            };
            body = body
                .boolean(&tool, BooleanOp::Difference, tolerance)
                .map_err(|e| CadError(format!("{name:?} cannot be cut: {e:?}")))?;
            // Of what is left, the bar and not what is beyond the cut.
            let all = super::rib::pieces(&Part::from(body), tolerance);
            let middle = v3::add(b.frame.origin, v3::scale(b.way, 0.5 * b.long));
            let off = |p: &Part| {
                let v = p.body.vertices().iter();
                let t: Vec<f64> = v.map(|&v| v3::dot(v3::sub(v, middle), b.way)).collect();
                let lo = t.iter().copied().fold(f64::MAX, f64::min);
                let hi = t.iter().copied().fold(f64::MIN, f64::max);
                (lo.max(0.0)).max((-hi).max(0.0))
            };
            let best = all.into_iter().min_by(|p, q| off(p).total_cmp(&off(q)));
            body = match best {
                Some(p) => p.body,
                None => return fail(format!("nothing is left of {name:?}")),
            };
        }
        let along = (body.vertices().iter()).map(|&v| v3::dot(v3::sub(v, b.frame.origin), b.way));
        let (lo, hi) = along.fold((f64::MAX, f64::MIN), |(l, h), t| (l.min(t), h.max(t)));
        Ok(CutBar {
            name: name.clone(),
            stock: self.bars[i].stock.name(),
            length: hi - lo,
            cuts,
            body,
        })
    }
}

impl BuiltFrame {
    /// Bars that are the same to within `tolerance`, counted: by stock in the
    /// order it comes up, the longest first.
    pub fn cut_list(&self, tolerance: f64) -> Vec<CutLine> {
        let mut out: Vec<CutLine> = Vec::new();
        for b in &self.bars {
            let mut cuts = b.cuts;
            cuts.sort_by(|a, b| b.total_cmp(a));
            let same = |l: &&mut CutLine| {
                l.stock == b.stock
                    && (l.length - b.length).abs() <= tolerance
                    && (0..2).all(|k| (l.cuts[k] - cuts[k]).abs() <= 1e-4)
            };
            match out.iter_mut().find(same) {
                Some(l) => {
                    l.count += 1;
                    if !l.names.contains(&b.name) {
                        l.names.push(b.name.clone());
                    }
                }
                None => out.push(CutLine {
                    stock: b.stock.clone(),
                    length: b.length,
                    cuts,
                    count: 1,
                    names: vec![b.name.clone()],
                }),
            }
        }
        let first = |s: &str| self.bars.iter().position(|b| b.stock == s);
        out.sort_by(|a, b| {
            let by = first(&a.stock).cmp(&first(&b.stock));
            by.then(b.length.total_cmp(&a.length))
        });
        out
    }

    /// How to cut one stock from bars of a length, a saw's `kerf` lost at each
    /// cut: for each bar, the lengths that come from it. The longest are
    /// placed first, each where it leaves least; that is close to the fewest
    /// bars, and not proven to be.
    pub fn bars_of(&self, stock: &str, bar: f64, kerf: f64) -> Result<Vec<Vec<f64>>, CadError> {
        let of = self.bars.iter().filter(|b| b.stock == stock);
        let mut lengths: Vec<f64> = of.map(|b| b.length).collect();
        lengths.sort_by(|a, b| b.total_cmp(a));
        let mut out: Vec<(f64, Vec<f64>)> = Vec::new();
        for l in lengths {
            if l > bar * (1.0 + 1e-12) {
                return fail(format!("a piece of {l} does not fit a bar of {bar}"));
            }
            let fits = (out.iter_mut()).filter(|b| b.0 >= l - 1e-9 * bar);
            match fits.min_by(|a, b| a.0.total_cmp(&b.0)) {
                Some(b) => {
                    b.0 -= l + kerf;
                    b.1.push(l);
                }
                None => out.push((bar - l - kerf, vec![l])),
            }
        }
        Ok(out.into_iter().map(|b| b.1).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::super::mass;
    use super::*;

    #[test]
    fn stock_has_the_areas_of_its_tables() {
        // In square centimetres, from EN 10365 and EN 10219.
        for (name, area) in [
            ("IPE 80", 7.64),
            ("IPE 200", 28.5),
            ("ipe300", 53.8),
            ("HEA 200", 53.8),
            ("SHS 40x3", 4.21),
            ("RHS 60x40x3", 5.41),
            ("CHS 48.3x3.2", 4.53),
        ] {
            let p = Stock::named(name).unwrap().profile().unwrap();
            let is = p.area() / 100.0;
            assert!((is / area - 1.0).abs() < 4e-3, "{name} {is}");
        }
        let l = Stock::named("L 50x30x5").unwrap();
        assert_eq!(l.profile().unwrap().area(), 375.0);
        assert_eq!(l.name(), "L 50x30x5");
        assert_eq!(Stock::named("IPE 200").unwrap().name(), "IPE 200");
        assert!(Stock::named("IPE 201").is_none());
        assert!(Stock::named("SHS 40x30").is_none());
    }

    fn volume(b: &CutBar) -> f64 {
        assert!(b.body.is_valid_solid(1e-2), "{}", b.name);
        mass(&b.body, 1e-3).unwrap().volume
    }

    #[test]
    fn bars_meet_as_they_are_told() {
        let bar = Stock::named("FLAT 10x10").unwrap();
        let mut f = FrameDesign::new(Corner::Mitre);
        let p = [[0.0, 0.0, 0.0], [100.0, 0.0, 0.0], [100.0, 50.0, 0.0]];
        f.bar("a", p[0], p[1], bar.clone());
        f.bar("b", p[1], p[2], bar.clone());
        let made = f.build(1e-3).unwrap();
        // A mitre takes as much from the middle line as it adds.
        assert!((volume(&made.bars[0]) - 10000.0).abs() < 1e-6);
        assert!((made.bars[0].length - 105.0).abs() < 1e-9);
        assert!((made.bars[0].cuts[1] - FRAC_PI_2 / 2.0).abs() < 1e-9);
        f.corner = Corner::Butt;
        let made = f.build(1e-3).unwrap();
        assert!((volume(&made.bars[0]) - 10500.0).abs() < 1e-6);
        assert!((volume(&made.bars[1]) - 4500.0).abs() < 1e-6);
        // Three in a corner: each clear of the ones before.
        f.bar("c", p[1], [100.0, 0.0, 40.0], bar);
        let made = f.build(1e-3).unwrap();
        assert!((volume(&made.bars[2]) - 3500.0).abs() < 1e-6);
    }

    #[test]
    fn a_tube_is_cut_to_go_round_another() {
        let tube = Stock::named("CHS 40x3").unwrap();
        let mut f = FrameDesign::new(Corner::Mitre);
        f.bar("long", [-100.0, 0.0, 0.0], [100.0, 0.0, 0.0], tube.clone());
        f.bar(
            "post",
            [0.0; 3],
            [0.0, 0.0, 80.0],
            Stock::named("CHS 30x3").unwrap(),
        );
        let made = f.build(1e-3).unwrap();
        let post = &made.bars[1];
        // From the lowest that the long one's round side is under it.
        let low = (20.0f64 * 20.0 - 15.0 * 15.0).sqrt();
        assert!((post.length - (80.0 - low)).abs() < 2e-2, "{}", post.length);
        let v = volume(post);
        assert!(v < PI * (225.0 - 144.0) * (80.0 - low) && v > PI * 81.0 * 60.0);
        let bars = made.bars_of("CHS 40x3", 250.0, 2.0).unwrap();
        assert_eq!(bars, [[200.0]]);
        assert!(made.bars_of("CHS 40x3", 150.0, 2.0).is_err());
    }
}
