//! Copies of a solid elsewhere, turned or mirrored, and the drills for holes.

use super::build::{self, turn, Frame};
use super::history::Part;
use super::profile::{Profile, Segment, SegmentShape};
use super::sketch::{CurveId, Dim};
use super::thread::Thread;
use super::CadError;
use crate::brep::{Body, Surface};
use crate::nurbs::{v3, NurbsSurface, V3};
use std::f64::consts::{PI, TAU};

/// The most copies of one pattern.
const MOST: usize = 10_000;

/// Copies in a line: `count` of them with the first, each `spacing` further
/// along `along`.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub along: V3,
    pub spacing: Dim,
    pub count: Dim,
}

impl Row {
    pub fn new(along: V3, spacing: impl Into<Dim>, count: impl Into<Dim>) -> Row {
        Row {
            along,
            spacing: spacing.into(),
            count: count.into(),
        }
    }
}

/// Where the copies of a pattern go. What is repeated is counted, so that a
/// `count` of 1 adds nothing.
#[derive(Debug, Clone, PartialEq)]
pub enum Layout {
    /// Rows of rows, up to three.
    Grid(Vec<Row>),
    /// Turned about the line through `about` along `axis`, `step` radians
    /// from each to the next.
    Round {
        about: V3,
        axis: V3,
        step: Dim,
        count: Dim,
    },
}

impl Layout {
    /// `count` evenly all the way round.
    pub fn around(about: V3, axis: V3, count: impl Into<Dim>) -> Layout {
        let count = count.into();
        let step = match &count {
            Dim::Value(n) => Dim::Value(TAU / n),
            Dim::Expr(n) => Dim::Expr(format!("tau / ({n})")),
        };
        Layout::Round {
            about,
            axis,
            step,
            count,
        }
    }

    pub(super) fn dims(&self) -> Vec<&Dim> {
        match self {
            Layout::Grid(rows) => rows.iter().flat_map(|r| [&r.spacing, &r.count]).collect(),
            Layout::Round { step, count, .. } => vec![step, count],
        }
    }

    /// The places but the first, with which along each row they are;
    /// `values` are the dimensions' as [`Self::dims`] has them.
    pub(super) fn places(&self, values: &[f64]) -> Result<Vec<([usize; 3], Rigid)>, CadError> {
        let whole = |n: f64| {
            if n >= 1.0 && n.fract() == 0.0 && n <= MOST as f64 {
                Ok(n as usize)
            } else {
                Err(CadError(format!(
                    "a pattern has a whole number of copies up to {MOST}, not {n}"
                )))
            }
        };
        let direction = |v: V3| {
            v3::normalize(v).ok_or_else(|| CadError("a pattern's direction is nothing".into()))
        };
        match self {
            Layout::Grid(rows) => {
                if rows.is_empty() || rows.len() > 3 {
                    return Err(CadError("a pattern has one to three rows".into()));
                }
                let mut out = vec![([0; 3], [0.0; 3])];
                for (k, r) in rows.iter().enumerate() {
                    let (spacing, count) = (values[2 * k], whole(values[2 * k + 1])?);
                    let d = direction(r.along)?;
                    if count > 1 && !(spacing.is_finite() && spacing != 0.0) {
                        return Err(CadError("the copies are in one place".into()));
                    }
                    if out.len() * count > MOST {
                        return Err(CadError(format!("more than {MOST} copies")));
                    }
                    out = (0..count)
                        .flat_map(|i| {
                            let by = v3::scale(d, spacing * i as f64);
                            out.iter().map(move |&(mut at, from)| {
                                at[k] = i;
                                (at, v3::add(from, by))
                            })
                        })
                        .collect();
                }
                let all = out.into_iter().skip(1);
                Ok(all.map(|(at, by)| (at, Rigid::shift(by))).collect())
            }
            Layout::Round { about, axis, .. } => {
                let (step, count) = (values[0], whole(values[1])?);
                let axis = direction(*axis)?;
                let all_round = (count - 1) as f64 * step.abs() > TAU - 1e-9;
                if count > 1 && (!step.is_finite() || step == 0.0 || all_round) {
                    return Err(CadError(
                        "the copies are in one place, or go round more than once".into(),
                    ));
                }
                Ok((1..count)
                    .map(|i| ([i, 0, 0], Rigid::turn(*about, axis, step * i as f64)))
                    .collect())
            }
        }
    }
}

/// A move that changes no size: a shift, a turn or a mirroring.
#[derive(Debug, Clone)]
pub(super) struct Rigid {
    /// Where the axes go.
    axes: [V3; 3],
    /// Where the origin goes.
    origin: V3,
    pub(super) mirrors: bool,
}

const AXES: [V3; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

impl Rigid {
    /// Turned so that the axes go to `axes`, then moved.
    pub(super) fn to(axes: [V3; 3], origin: V3) -> Rigid {
        Rigid {
            axes,
            origin,
            mirrors: false,
        }
    }

    fn shift(by: V3) -> Rigid {
        Rigid {
            axes: AXES,
            origin: by,
            mirrors: false,
        }
    }

    /// About the line through `about` along a unit vector.
    fn turn(about: V3, axis: V3, angle: f64) -> Rigid {
        let back = turn(v3::scale(about, -1.0), axis, angle);
        Rigid {
            axes: AXES.map(|a| turn(a, axis, angle)),
            origin: v3::add(about, back),
            mirrors: false,
        }
    }

    pub(super) fn mirror(plane: &Frame) -> Result<Rigid, CadError> {
        let n = v3::normalize(plane.normal())
            .ok_or_else(|| CadError("the mirror has no direction".into()))?;
        let across = |v: V3| v3::sub(v, v3::scale(n, 2.0 * v3::dot(v, n)));
        Ok(Rigid {
            axes: AXES.map(across),
            origin: v3::scale(n, 2.0 * v3::dot(plane.origin, n)),
            mirrors: true,
        })
    }

    fn vector(&self, v: V3) -> V3 {
        let [x, y, z] = self.axes;
        let xy = v3::add(v3::scale(x, v[0]), v3::scale(y, v[1]));
        v3::add(xy, v3::scale(z, v[2]))
    }

    pub(super) fn point(&self, p: V3) -> V3 {
        v3::add(self.vector(p), self.origin)
    }

    /// Mirrored, a surface but a spline has its `u` run the other way: its
    /// frame stays right-handed.
    fn surface(&self, s: &Surface) -> Result<Surface, CadError> {
        let mut s = s.clone();
        match &mut s {
            Surface::Plane {
                origin: at,
                normal: axis,
                x_dir,
            } => {
                *at = self.point(*at);
                *axis = self.vector(*axis);
                *x_dir = self.vector(*x_dir);
                if self.mirrors {
                    *x_dir = v3::scale(*x_dir, -1.0);
                }
            }
            Surface::Cylinder {
                origin: at,
                axis,
                x_dir,
                ..
            }
            | Surface::Sphere {
                center: at,
                axis,
                x_dir,
                ..
            }
            | Surface::Cone {
                apex: at,
                axis,
                x_dir,
                ..
            }
            | Surface::Torus {
                center: at,
                axis,
                x_dir,
                ..
            } => {
                *at = self.point(*at);
                *axis = self.vector(*axis);
                *x_dir = self.vector(*x_dir);
            }
            Surface::Nurbs(n) => {
                let control = n.homogeneous().iter().map(|h| {
                    let p = self.vector([h[0], h[1], h[2]]);
                    let p = v3::add(p, v3::scale(self.origin, h[3]));
                    [p[0], p[1], p[2], h[3]]
                });
                **n = NurbsSurface::from_homogeneous(
                    n.degree_u(),
                    n.degree_v(),
                    n.knots_u().to_vec(),
                    n.knots_v().to_vec(),
                    n.n_u(),
                    n.n_v(),
                    control.collect(),
                )
                .map_err(|e| CadError(e.to_string()))?;
            }
        }
        Ok(s)
    }

    pub(super) fn body(&self, body: &Body) -> Result<Body, CadError> {
        let surfaces = body.surfaces().iter().map(|s| self.surface(s));
        let mut faces = body.faces().to_vec();
        for f in faces.iter_mut().filter(|_| self.mirrors) {
            if matches!(body.surfaces()[f.surface], Surface::Nurbs(_)) {
                // Its parameters are as they were, and its normal is not.
                f.flipped = !f.flipped;
                continue;
            }
            f.u_range = (-f.u_range.1, -f.u_range.0);
            for l in f.loops.iter_mut().flatten() {
                l.uv.iter_mut().for_each(|p| p[0] = -p[0]);
                // The other way round, to be outlines and holes still.
                l.vertices.resize(l.uv.len(), usize::MAX);
                l.uv.reverse();
                l.vertices.reverse();
            }
        }
        Ok(Body::from_parts(
            surfaces.collect::<Result<_, _>>()?,
            body.vertices().iter().map(|&p| self.point(p)).collect(),
            body.edges().to_vec(),
            faces,
        ))
    }
}

/// The box a solid is in: of its surface, which can reach further than its
/// vertices.
pub(super) fn extent(body: &Body, tolerance: f64) -> (V3, V3) {
    let (g, _) = body.tessellate(tolerance);
    let mut b = ([f64::MAX; 3], [f64::MIN; 3]);
    for p in g.positions().into_iter().flatten() {
        for (k, c) in [p.x, p.y, p.z].into_iter().enumerate() {
            b.0[k] = b.0[k].min(c as f64 - tolerance);
            b.1[k] = b.1[k].max(c as f64 + tolerance);
        }
    }
    b
}

/// Solids in groups whose members are clear of one another.
pub(super) fn apart(parts: Vec<Part>, tolerance: f64) -> Vec<Vec<Part>> {
    type Box3 = (V3, V3);
    let mut out: Vec<(Vec<Box3>, Vec<Part>)> = Vec::new();
    let clear = |a: &Box3, b: &Box3| (0..3).any(|k| a.1[k] < b.0[k] || b.1[k] < a.0[k]);
    for p in parts {
        let b = extent(&p.body, tolerance);
        match out.iter_mut().find(|g| g.0.iter().all(|c| clear(&b, c))) {
            Some(g) => {
                g.0.push(b);
                g.1.push(p);
            }
            None => out.push((vec![b], vec![p])),
        }
    }
    out.into_iter().map(|g| g.1).collect()
}

/// A drilled hole, square to its sketch and away from the sketch's normal: on
/// a face, into the solid.
#[derive(Debug, Clone, PartialEq)]
pub struct Hole {
    pub diameter: Dim,
    /// To the end of the full diameter. `None` is right through.
    pub depth: Option<Dim>,
    /// The angle across the point a drill leaves at the bottom, 118° for a
    /// common one. `None` is a flat bottom.
    pub tip: Option<Dim>,
    pub mouth: Mouth,
    /// On its wall.
    pub thread: Option<Thread>,
}

/// How a hole begins.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Mouth {
    #[default]
    Plain,
    /// A wider cylinder first, for a screw's head.
    Counterbore { diameter: Dim, depth: Dim },
    /// A cone first, `diameter` wide at the top and `angle` across.
    Countersink { diameter: Dim, angle: Dim },
}

/// Which face of a hole.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum HoleFace {
    /// Its flat top, there only if the sketch is inside the solid.
    Top,
    /// The counterbore's or countersink's side.
    Mouth,
    /// The counterbore's floor.
    Floor,
    Wall,
    /// The bottom, flat or a drill's point.
    Bottom,
}

impl HoleFace {
    pub(super) const ALL: [HoleFace; 5] = [
        HoleFace::Top,
        HoleFace::Mouth,
        HoleFace::Floor,
        HoleFace::Wall,
        HoleFace::Bottom,
    ];
}

impl Hole {
    pub fn through(diameter: impl Into<Dim>) -> Hole {
        Hole {
            diameter: diameter.into(),
            depth: None,
            tip: None,
            mouth: Mouth::Plain,
            thread: None,
        }
    }

    /// Drilled for a thread and threaded, right through; see
    /// [`depth`](Self::depth) for one that is not.
    ///
    /// ```
    /// use threers::cad::{Hole, Thread};
    ///
    /// let mut hole = Hole::tapped(Thread::metric(8.0).unwrap().length(12.0));
    /// hole.depth = Some(16.0.into());
    /// assert_eq!(hole.diameter, 6.75.into());
    /// ```
    pub fn tapped(thread: Thread) -> Hole {
        Hole {
            thread: Some(thread.clone()),
            ..Hole::through(thread.drill())
        }
    }

    pub fn blind(diameter: impl Into<Dim>, depth: impl Into<Dim>) -> Hole {
        Hole {
            depth: Some(depth.into()),
            ..Hole::through(diameter)
        }
    }

    pub fn tip(mut self, angle: impl Into<Dim>) -> Hole {
        self.tip = Some(angle.into());
        self
    }

    pub fn counterbore(mut self, diameter: impl Into<Dim>, depth: impl Into<Dim>) -> Hole {
        self.mouth = Mouth::Counterbore {
            diameter: diameter.into(),
            depth: depth.into(),
        };
        self
    }

    pub fn countersink(mut self, diameter: impl Into<Dim>, angle: impl Into<Dim>) -> Hole {
        self.mouth = Mouth::Countersink {
            diameter: diameter.into(),
            angle: angle.into(),
        };
        self
    }

    pub(super) fn dims(&self) -> Vec<&Dim> {
        let mut out = vec![&self.diameter];
        match &self.mouth {
            Mouth::Plain => {}
            Mouth::Counterbore { diameter, depth } => out.extend([diameter, depth]),
            Mouth::Countersink { diameter, angle } => out.extend([diameter, angle]),
        }
        out.extend(&self.depth);
        out.extend(&self.tip);
        out.extend(self.thread.iter().flat_map(Thread::dims));
        out
    }

    /// What drilling at `at` takes away, and which face each of its faces
    /// makes. `values` are the dimensions' as [`Self::dims`] has them, and
    /// `through` how deep is right through.
    pub(super) fn drill(
        &self,
        at: V3,
        plane: &Frame,
        values: &[f64],
        through: f64,
        tolerance: f64,
    ) -> Result<(Body, Vec<HoleFace>), CadError> {
        let fail = |m: &str| Err(CadError(format!("the hole's {m}")));
        let above_0 = |v: f64| v.is_finite() && v > 0.0;
        let angle = |v: f64| v > 0.0 && v < PI;
        let mut next = values.iter().copied();
        let mut value = || next.next().unwrap_or(f64::NAN);
        let r = value() / 2.0;
        if !above_0(r) {
            return fail("diameter is not above 0");
        }
        // Down one side, as distance from the middle and depth.
        let mut side = vec![[0.0, 0.0]];
        let mut faces = vec![HoleFace::Top];
        let mut from = 0.0;
        if self.mouth != Mouth::Plain {
            let (wide, second) = (value() / 2.0, value());
            if !(wide.is_finite() && wide > r) {
                return fail("mouth is no wider than the hole");
            }
            side.push([wide, 0.0]);
            faces.push(HoleFace::Mouth);
            if let Mouth::Counterbore { .. } = self.mouth {
                if !above_0(second) {
                    return fail("counterbore has no depth");
                }
                from = second;
                side.push([wide, from]);
                faces.push(HoleFace::Floor);
            } else {
                if !angle(second) {
                    return fail("countersink is not between 0 and 180° across");
                }
                from = (wide - r) / (second / 2.0).tan();
            }
        }
        side.push([r, from]);
        faces.push(HoleFace::Wall);
        let depth = match self.depth {
            Some(_) => value(),
            None => through.max(2.0 * from),
        };
        if !(depth.is_finite() && depth > from) {
            return fail("depth is not below its mouth");
        }
        side.push([r, depth]);
        faces.push(HoleFace::Bottom);
        let mut end = depth;
        if self.tip.is_some() && self.depth.is_some() {
            let tip = value();
            if !angle(tip) {
                return fail("point is not between 0 and 180° across");
            }
            end += r / (tip / 2.0).tan();
        }
        side.push([0.0, end]);
        let n = side.len();
        let outer = (0..n)
            .map(|i| Segment {
                curve: CurveId(i as u64),
                shape: SegmentShape::Line {
                    from: side[i],
                    to: side[(i + 1) % n],
                },
            })
            .collect();
        let half = Profile {
            outer,
            holes: Vec::new(),
        };
        let frame = Frame {
            origin: at,
            x: plane.x,
            y: v3::scale(plane.normal(), -1.0),
        };
        let built = build::revolve(&half, &frame, [0.0; 2], [0.0, 1.0], TAU, tolerance)?;
        let names = built.faces.iter().map(|f| match f {
            build::FaceSource::Side { curve, .. } => faces.get(curve.0 as usize).copied(),
            _ => None,
        });
        let names = names.collect::<Option<_>>();
        let names = names.ok_or_else(|| CadError("a hole's face came from nowhere".into()))?;
        Ok((built.body, names))
    }
}
