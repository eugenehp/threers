//! Profiles carried along curves that turn all the way: helices and splines.

use super::build::{check_apart, curve, turn, Built, FaceSource, Frame};
use super::profile::{sample, Profile, Segment, SegmentShape};
use super::sketch::Dim;
use super::CadError;
use crate::brep::{sew, Body, SewOptions};
use crate::nurbs::{construct, v3, NurbsCurve, V3};
use std::f64::consts::{PI, TAU};

/// What a profile is carried along. Its origin runs on the curve.
///
/// ```
/// use threers::brep::Body;
/// use threers::cad::{mass, Along, Combine, Feature, Frame, History, Sketch};
/// use threers::Params;
///
/// // A spring: wire of 1 in a coil of 10 across.
/// let mut wire = Sketch::new();
/// let middle = wire.point([0.0, 0.0]);
/// wire.circle(middle, 0.5);
/// let mut h = History::new(1e-2);
/// let wire = h.add("wire", Feature::sketch(wire, Frame::XY));
/// let along = Along::helix([0.0; 3], [0.0, 0.0, 1.0], 5.0, 2.0, 3.0);
/// h.add("spring", Feature::along(wire, along));
/// let spring = h.rebuild(&Params::new())?;
/// // As long as the helix is, and as thick as the wire.
/// let turn = std::f64::consts::TAU;
/// let long = 3.0 * (turn * 5.0).hypot(2.0);
/// let volume = mass(&spring.body, 1e-3).unwrap().volume;
/// assert!((volume / (long * turn / 8.0) - 1.0).abs() < 0.01);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, PartialEq)]
pub enum Along {
    /// Round an axis and up it. The profile's x is away from the axis.
    Helix {
        about: V3,
        axis: V3,
        /// The way from the axis to where it starts.
        start: V3,
        radius: Dim,
        /// How far up one turn goes.
        pitch: Dim,
        turns: Dim,
        /// How fast it widens as it goes up, as an angle: 0 is none.
        taper: Dim,
        left: bool,
    },
    /// A smooth curve through points, in order. The profile does not roll
    /// about it; its x starts as near `x_hint` as it can.
    Spline { points: Vec<V3>, x_hint: V3 },
}

impl Along {
    /// Right-handed, and as wide at its top as at its bottom.
    pub fn helix(
        about: V3,
        axis: V3,
        radius: impl Into<Dim>,
        pitch: impl Into<Dim>,
        turns: impl Into<Dim>,
    ) -> Along {
        Along::Helix {
            about,
            axis,
            start: construct::perpendicular(axis),
            radius: radius.into(),
            pitch: pitch.into(),
            turns: turns.into(),
            taper: 0.0.into(),
            left: false,
        }
    }

    pub fn spline(points: Vec<V3>) -> Along {
        Along::Spline {
            points,
            x_hint: [1.0, 0.0, 0.0],
        }
    }

    pub(super) fn dims(&self) -> Vec<&Dim> {
        match self {
            Along::Helix {
                radius,
                pitch,
                turns,
                taper,
                ..
            } => vec![radius, pitch, turns, taper],
            Along::Spline { .. } => vec![],
        }
    }
}

fn fail<T>(m: impl Into<String>) -> Result<T, CadError> {
    Err(CadError(m.into()))
}

/// Where the profile is, a share of the way along.
enum Way {
    Helix {
        about: V3,
        axis: V3,
        start: V3,
        radius: f64,
        rise: f64,
        angle: f64,
        widens: f64,
    },
    Spline {
        line: NurbsCurve,
        /// Frames that do not roll, at even parameters.
        frames: Vec<Frame>,
    },
}

impl Way {
    fn new(along: &Along, v: &[f64]) -> Result<Way, CadError> {
        match along {
            Along::Helix {
                about,
                axis,
                start,
                left,
                ..
            } => {
                let &[radius, pitch, turns, taper] = v else {
                    return fail("a helix has four sizes");
                };
                let frame = Frame::facing(*about, *axis, *start)
                    .ok_or_else(|| CadError("the helix has no axis".into()))?;
                if !(turns > 1e-6 && turns < 1e4) {
                    return fail("a helix has turns, and not ten thousand of them");
                }
                if !(pitch.is_finite() && taper.abs() < 0.5 * PI - 1e-6) {
                    return fail("the helix's pitch or taper is none");
                }
                let rise = pitch * turns;
                let widens = rise * taper.tan();
                if !(radius > 0.0 && radius + widens > 0.0) {
                    return fail("the helix has no width");
                }
                Ok(Way::Helix {
                    about: *about,
                    axis: frame.normal(),
                    start: frame.x,
                    radius,
                    rise,
                    angle: if *left { -TAU } else { TAU } * turns,
                    widens,
                })
            }
            Along::Spline { points, x_hint } => {
                if points.windows(2).any(|w| v3::dist(w[0], w[1]) < 1e-12) {
                    return fail("two points of the path are one");
                }
                let bad = |e| CadError(format!("the path is no curve: {e}"));
                let line = construct::smooth_through(points).map_err(bad)?;
                let n = 64 * points.len();
                let mut frames: Vec<Frame> = Vec::with_capacity(n + 1);
                for i in 0..=n {
                    let u = line.param_at(i as f64 / n as f64);
                    let d = line.derivatives(u, 1);
                    let Some(t) = v3::normalize(d[1]) else {
                        return fail("the path stops on its way");
                    };
                    let next = match frames.last() {
                        None => Frame::facing(d[0], t, *x_hint),
                        // Mirrored to the next place, and again to its way.
                        Some(f) => {
                            let over = v3::sub(d[0], f.origin);
                            let flip = |v: V3, by: V3| {
                                let s = v3::dot(by, by);
                                v3::sub(v, v3::scale(by, 2.0 * v3::dot(v, by) / s))
                            };
                            let (x, was) = (flip(f.x, over), flip(f.normal(), over));
                            let by = v3::sub(t, was);
                            let x = match v3::dot(by, by) > 1e-24 {
                                true => flip(x, by),
                                false => x,
                            };
                            Frame::facing(d[0], t, x)
                        }
                    };
                    let next = next.ok_or_else(|| CadError("the path has no direction".into()))?;
                    frames.push(next);
                }
                Ok(Way::Spline { line, frames })
            }
        }
    }

    fn at(&self, t: f64) -> Option<Frame> {
        match self {
            Way::Helix {
                about,
                axis,
                start,
                radius,
                rise,
                angle,
                widens,
            } => {
                let out = turn(*start, *axis, angle * t);
                let r = radius + widens * t;
                let origin = v3::add(
                    *about,
                    v3::add(v3::scale(out, r), v3::scale(*axis, rise * t)),
                );
                let round = v3::scale(v3::cross(*axis, out), r * angle);
                let way = v3::add(round, v3::scale(*axis, *rise));
                // A widening one still has its profile upright.
                Frame::facing(origin, way, out)
            }
            Way::Spline { line, frames } => {
                let n = (frames.len() - 1) as f64;
                let d = line.derivatives(line.param_at(t), 1);
                let near = &frames[(t * n).round() as usize];
                Frame::facing(d[0], d[1], near.x)
            }
        }
    }

    /// How far it turns in all, about.
    fn turning(&self) -> f64 {
        match self {
            Way::Helix { angle, .. } => angle.abs(),
            Way::Spline { frames, .. } => frames
                .windows(2)
                .map(|w| v3::dist(w[0].normal(), w[1].normal()))
                .sum(),
        }
    }
}

/// A profile carried along a curve, its sides spline surfaces that are within
/// `tolerance` of where it goes.
pub(super) fn carry_along(
    profile: &Profile,
    along: &Along,
    values: &[f64],
    tolerance: f64,
) -> Result<Built, CadError> {
    let way = Way::new(along, values)?;
    // No piece of a side turns so far that it comes round to itself.
    let pieces = (way.turning() / (0.75 * PI)).ceil().max(1.0) as usize;
    if let Along::Helix { .. } = along {
        // One turn must clear the next.
        let (wide, turns) = (width(profile), values[2]);
        let up = values[1].hypot(values[1] * values[3].tan());
        if turns > 1.0 && up < wide * (1.0 - 1e-9) {
            return fail("the helix's turns run into each other");
        }
    }
    // A circle is two sides, which meet.
    let halves = |s: &Segment| -> Vec<Segment> {
        match s.shape {
            SegmentShape::Arc {
                center,
                radius,
                start,
                sweep,
            } if s.shape.is_circle() => (0..2)
                .map(|k| Segment {
                    curve: s.curve,
                    shape: SegmentShape::Arc {
                        center,
                        radius,
                        start: start + 0.5 * sweep * k as f64,
                        sweep: 0.5 * sweep,
                    },
                })
                .collect(),
            _ => vec![*s],
        }
    };
    let sides: Vec<(usize, Segment)> = (profile.contours().enumerate())
        .flat_map(|(c, l)| {
            l.iter()
                .flat_map(halves)
                .map(move |s| (c, s))
                .collect::<Vec<_>>()
        })
        .collect();
    let contours = 1 + profile.holes.len();
    let none = || CadError("the path has no direction".into());
    // Twice as many places along it until none between them is out.
    let mut steps = 6;
    let (sheets, sources) = loop {
        let n = pieces * steps;
        let frames = (0..=2 * n)
            .map(|i| way.at(i as f64 / (2 * n) as f64).ok_or_else(none))
            .collect::<Result<Vec<Frame>, _>>()?;
        let (mut sheets, mut sources) = (Vec::new(), Vec::new());
        let mut off = 0.0f64;
        for p in 0..pieces {
            let here = &frames[2 * steps * p..=2 * steps * (p + 1)];
            let params: Vec<f64> = (0..=steps).map(|k| k as f64 / steps as f64).collect();
            for (c, s) in &sides {
                let sections = (0..=steps)
                    .map(|k| curve(&s.shape, &here[2 * k]))
                    .collect::<Result<Vec<NurbsCurve>, _>>()?;
                let made = construct::loft_at(&sections, &params, 3)
                    .map_err(|e| CadError(format!("the path's sides cannot be made: {e}")))?;
                for k in 0..steps {
                    for t in [0.0, 1.0] {
                        let to = here[2 * k + 1].point(s.shape.at(t));
                        let is = made.point(t, (k as f64 + 0.5) / steps as f64);
                        off = off.max(v3::dist(to, is));
                    }
                }
                sheets.push(made);
                sources.push(FaceSource::Side {
                    curve: s.curve,
                    piece: p * contours + c,
                });
            }
        }
        if off <= 0.5 * tolerance {
            break (sheets, sources);
        }
        steps *= 2;
        if steps > 400 {
            return fail("the path cannot be followed so closely");
        }
    };
    let bodies: Vec<Body> = sheets
        .iter()
        .map(|s| Body::sheet(s, 0.25 * tolerance))
        .collect();
    let size = width(profile);
    let body = sew(&bodies, &SewOptions::within(1e-6 * size).capped())
        .and_then(|s| s.solid())
        .map_err(|e| CadError(format!("the path's sides do not close: {e}")))?;
    let start = way.at(0.0).ok_or_else(none)?;
    let faces = (0..body.faces().len())
        .map(|f| {
            let surface = &body.surfaces()[body.faces()[f].surface];
            let side = sheets
                .iter()
                .position(|s| matches!(surface, crate::brep::Surface::Nurbs(n) if **n == *s));
            match side {
                Some(i) => sources[i],
                None if surface.distance(start.origin) < 1e-6 * size
                    && surface.distance(start.point([size, 0.0])) < 1e-6 * size
                    && surface.distance(start.point([0.0, size])) < 1e-6 * size =>
                {
                    FaceSource::Start
                }
                None => FaceSource::End,
            }
        })
        .collect();
    check_apart(&body, tolerance, "the path brings the solid into itself")?;
    Ok(Built { body, faces })
}

/// How far a profile reaches up and down.
fn width(profile: &Profile) -> f64 {
    let mut y = (f64::MAX, f64::MIN);
    for (_, p) in sample(&profile.outer) {
        y = (y.0.min(p[1]), y.1.max(p[1]));
    }
    y.1 - y.0
}
