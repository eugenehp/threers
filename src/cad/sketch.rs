//! A 2D sketch held together by constraints.
//!
//! Points, lines, circles and arcs, and what must be true of them: that two
//! points are one, a line is level, an arc runs tangent into a line, an edge
//! is `width` long. [`Sketch::solve`] moves the points as little as it can
//! until all of it holds, and says how much freedom is left.
//!
//! ```
//! use threers::cad::Sketch;
//! use threers::Params;
//!
//! // A rectangle drawn roughly, then made exact.
//! let mut s = Sketch::new();
//! let p = [[0.1, 0.0], [3.8, 0.2], [4.1, 2.2], [0.0, 1.9]].map(|p| s.point(p));
//! let e = [0, 1, 2, 3].map(|i| s.line(p[i], p[(i + 1) % 4]));
//! s.fix(p[0], [0.0, 0.0]);
//! s.horizontal(e[0]);
//! s.vertical(e[1]);
//! s.horizontal(e[2]);
//! s.vertical(e[3]);
//! s.length(e[0], "width");
//! s.length(e[1], "width / 2");
//!
//! let mut params = Params::new();
//! params.set("width", 4.0)?;
//! let solved = s.solve(&params)?;
//! assert_eq!(solved.freedom, 0);
//! let corner = s.position(p[2]);
//! assert!((corner[0] - 4.0).abs() < 1e-9 && (corner[1] - 2.0).abs() < 1e-9);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

use super::slots::Slots;
use crate::params::Params;

/// A point of a [`Sketch`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PointId(pub(crate) u64);
/// A line, circle or arc of a [`Sketch`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CurveId(pub(crate) u64);
/// A constraint of a [`Sketch`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ConstraintId(pub(crate) u64);

impl PointId {
    pub fn index(self) -> u64 {
        self.0
    }
}
impl CurveId {
    pub fn index(self) -> u64 {
        self.0
    }
}
impl ConstraintId {
    pub fn index(self) -> u64 {
        self.0
    }
}

/// A dimension: a number, or an expression over the [`Params`] a sketch is
/// solved with.
#[derive(Debug, Clone, PartialEq)]
pub enum Dim {
    Value(f64),
    Expr(String),
}

impl Dim {
    /// The number it comes to.
    pub fn value(&self, params: &Params) -> Result<f64, String> {
        match self {
            Dim::Value(v) => Ok(*v),
            Dim::Expr(e) => params
                .evaluate(e)
                .map_err(|e| e.message)?
                .as_number()
                .ok_or_else(|| format!("{e:?} is not a number")),
        }
    }
}

impl From<f64> for Dim {
    fn from(v: f64) -> Self {
        Dim::Value(v)
    }
}
impl From<&str> for Dim {
    fn from(e: &str) -> Self {
        Dim::Expr(e.into())
    }
}
impl From<String> for Dim {
    fn from(e: String) -> Self {
        Dim::Expr(e)
    }
}

/// What a [`CurveId`] is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SketchCurve {
    Line {
        from: PointId,
        to: PointId,
    },
    /// Its radius is [`Sketch::radius_of`].
    Circle {
        center: PointId,
    },
    /// Anticlockwise from `from` to `to`.
    Arc {
        center: PointId,
        from: PointId,
        to: PointId,
    },
}

/// Something that must be true of a sketch. Angles are radians.
#[derive(Debug, Clone, PartialEq)]
pub enum Constraint {
    /// Two points are one.
    Coincident(PointId, PointId),
    Fix(PointId, [f64; 2]),
    /// Two points on a level.
    Level(PointId, PointId),
    /// Two points one above the other.
    Plumb(PointId, PointId),
    Parallel(CurveId, CurveId),
    Perpendicular(CurveId, CurveId),
    /// Two lines of one length, or two circles or arcs of one radius.
    Equal(CurveId, CurveId),
    /// A point on a curve, or on the line or circle it is part of.
    On(PointId, CurveId),
    Midpoint(PointId, CurveId),
    /// A line and a circle or arc, or two of those, touching.
    Tangent(CurveId, CurveId),
    /// Two points mirrored in a line.
    Symmetric(PointId, PointId, CurveId),
    Distance(PointId, PointId, Dim),
    /// How far the second point is to the right of the first.
    DistanceX(PointId, PointId, Dim),
    /// How far the second point is above the first.
    DistanceY(PointId, PointId, Dim),
    /// From a point to a line, on the side it is on.
    PointLine(PointId, CurveId, Dim),
    Radius(CurveId, Dim),
    /// Anticlockwise from the first line's direction to the second's.
    Angle(CurveId, CurveId, Dim),
}

impl Constraint {
    /// The dimension, for those that have one.
    pub fn dim(&self) -> Option<&Dim> {
        match self {
            Constraint::Distance(_, _, d)
            | Constraint::DistanceX(_, _, d)
            | Constraint::DistanceY(_, _, d)
            | Constraint::PointLine(_, _, d)
            | Constraint::Radius(_, d)
            | Constraint::Angle(_, _, d) => Some(d),
            _ => None,
        }
    }

    fn dim_mut(&mut self) -> Option<&mut Dim> {
        match self {
            Constraint::Distance(_, _, d)
            | Constraint::DistanceX(_, _, d)
            | Constraint::DistanceY(_, _, d)
            | Constraint::PointLine(_, _, d)
            | Constraint::Radius(_, d)
            | Constraint::Angle(_, _, d) => Some(d),
            _ => None,
        }
    }
}

/// What solving found.
#[derive(Debug, Clone, PartialEq)]
pub struct Solved {
    /// How many ways the sketch can still move. 0: it is fully defined.
    pub freedom: usize,
    /// Constraints that follow from the ones before them, and could go.
    pub redundant: Vec<ConstraintId>,
    /// Points that can still move.
    pub loose: Vec<PointId>,
}

/// Why a sketch could not be solved. The sketch is left as it was.
#[derive(Debug, Clone, PartialEq)]
pub enum SketchError {
    /// These cannot all be true at once.
    Conflict(Vec<ConstraintId>),
    /// A constraint's dimension could not be worked out, or is one no sketch
    /// can have, such as a negative radius.
    Dimension(ConstraintId, String),
    /// A constraint between things it does not apply to, such as the radius
    /// of a line.
    Misapplied(ConstraintId),
}

impl std::fmt::Display for SketchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SketchError::Conflict(c) => {
                write!(f, "constraints that cannot all hold:")?;
                for c in c {
                    write!(f, " {}", c.0)?;
                }
                Ok(())
            }
            SketchError::Dimension(c, m) => write!(f, "constraint {}: {m}", c.0),
            SketchError::Misapplied(c) => {
                write!(f, "constraint {} does not apply to what it is on", c.0)
            }
        }
    }
}
impl std::error::Error for SketchError {}

/// Points and curves with constraints between them, and dimensions that may
/// be parameters.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Sketch {
    pub(super) points: Slots<[f64; 2]>,
    /// Those of circles, by the curve.
    radii: Slots<f64>,
    curves: Slots<(SketchCurve, bool)>,
    pub(super) constraints: Slots<Constraint>,
}

impl Sketch {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn point(&mut self, at: [f64; 2]) -> PointId {
        PointId(self.points.push(at))
    }

    fn curve_of(&mut self, c: SketchCurve) -> CurveId {
        CurveId(self.curves.push((c, false)))
    }

    pub fn line(&mut self, from: PointId, to: PointId) -> CurveId {
        self.curve_of(SketchCurve::Line { from, to })
    }

    pub fn circle(&mut self, center: PointId, radius: f64) -> CurveId {
        let c = self.curve_of(SketchCurve::Circle { center });
        self.radii.put(c.0, Some(radius));
        c
    }

    /// An arc anticlockwise about `center` from `from` to `to`, which solving
    /// keeps equally far from it.
    pub fn arc(&mut self, center: PointId, from: PointId, to: PointId) -> CurveId {
        self.curve_of(SketchCurve::Arc { center, from, to })
    }

    /// Lines through `at` and back to the start: the points and the lines.
    pub fn polygon(&mut self, at: &[[f64; 2]]) -> (Vec<PointId>, Vec<CurveId>) {
        let p: Vec<PointId> = at.iter().map(|&a| self.point(a)).collect();
        let l = (0..p.len())
            .map(|i| self.line(p[i], p[(i + 1) % p.len()]))
            .collect();
        (p, l)
    }

    /// Makes a curve one that only helps to place others: no part of a
    /// [profile](Sketch::profiles).
    pub fn set_construction(&mut self, curve: CurveId, yes: bool) {
        if let Some(c) = self.curves.get_mut(curve.0) {
            c.1 = yes;
        }
    }

    pub fn is_construction(&self, curve: CurveId) -> bool {
        self.curves.get(curve.0).is_some_and(|c| c.1)
    }

    pub fn constrain(&mut self, c: Constraint) -> ConstraintId {
        ConstraintId(self.constraints.push(c))
    }

    /// Takes a constraint away; the others keep their ids.
    pub fn remove_constraint(&mut self, id: ConstraintId) -> Option<Constraint> {
        self.constraints.take(id.0)
    }

    pub fn constraint(&self, id: ConstraintId) -> Option<&Constraint> {
        self.constraints.get(id.0)
    }

    pub fn constraints(&self) -> impl Iterator<Item = (ConstraintId, &Constraint)> {
        self.constraints.iter().map(|(i, c)| (ConstraintId(i), c))
    }

    /// Gives a dimension another value; whether that constraint has one.
    pub fn set_dim(&mut self, id: ConstraintId, dim: impl Into<Dim>) -> bool {
        match self.constraints.get_mut(id.0).and_then(Constraint::dim_mut) {
            Some(d) => {
                *d = dim.into();
                true
            }
            None => false,
        }
    }

    /// Who makes what is new in it from now on.
    #[cfg(feature = "brep-kernel")]
    pub(super) fn set_site(&mut self, site: u32) {
        self.points.site = site;
        self.curves.site = site;
        self.constraints.site = site;
    }

    /// Puts a curve in by its id, with its radius if it is a circle.
    #[cfg(feature = "brep-kernel")]
    pub(super) fn put_curve(&mut self, id: CurveId, c: SketchCurve, radius: Option<f64>) {
        self.curves.put(id.0, Some((c, false)));
        if radius.is_some() {
            self.radii.put(id.0, radius);
        }
    }

    pub fn has_point(&self, p: PointId) -> bool {
        self.points.has(p.0)
    }
    pub fn has_curve(&self, c: CurveId) -> bool {
        self.curves.has(c.0)
    }
    /// The points with where they are.
    pub fn points(&self) -> impl Iterator<Item = (PointId, [f64; 2])> + '_ {
        self.points.iter().map(|(i, p)| (PointId(i), *p))
    }

    pub fn coincident(&mut self, a: PointId, b: PointId) -> ConstraintId {
        self.constrain(Constraint::Coincident(a, b))
    }
    pub fn fix(&mut self, p: PointId, at: [f64; 2]) -> ConstraintId {
        self.constrain(Constraint::Fix(p, at))
    }
    /// A line's own two points, for the constraints put on a line that are
    /// really on them.
    fn ends(&self, line: CurveId) -> (PointId, PointId) {
        match self.curve(line) {
            SketchCurve::Line { from, to } | SketchCurve::Arc { from, to, .. } => (from, to),
            SketchCurve::Circle { center } => (center, center),
        }
    }
    pub fn horizontal(&mut self, line: CurveId) -> ConstraintId {
        let (a, b) = self.ends(line);
        self.constrain(Constraint::Level(a, b))
    }
    pub fn vertical(&mut self, line: CurveId) -> ConstraintId {
        let (a, b) = self.ends(line);
        self.constrain(Constraint::Plumb(a, b))
    }
    pub fn parallel(&mut self, a: CurveId, b: CurveId) -> ConstraintId {
        self.constrain(Constraint::Parallel(a, b))
    }
    pub fn perpendicular(&mut self, a: CurveId, b: CurveId) -> ConstraintId {
        self.constrain(Constraint::Perpendicular(a, b))
    }
    pub fn equal(&mut self, a: CurveId, b: CurveId) -> ConstraintId {
        self.constrain(Constraint::Equal(a, b))
    }
    pub fn on(&mut self, p: PointId, curve: CurveId) -> ConstraintId {
        self.constrain(Constraint::On(p, curve))
    }
    pub fn midpoint(&mut self, p: PointId, line: CurveId) -> ConstraintId {
        self.constrain(Constraint::Midpoint(p, line))
    }
    pub fn tangent(&mut self, a: CurveId, b: CurveId) -> ConstraintId {
        self.constrain(Constraint::Tangent(a, b))
    }
    pub fn symmetric(&mut self, a: PointId, b: PointId, about: CurveId) -> ConstraintId {
        self.constrain(Constraint::Symmetric(a, b, about))
    }
    pub fn length(&mut self, line: CurveId, d: impl Into<Dim>) -> ConstraintId {
        let (a, b) = self.ends(line);
        self.constrain(Constraint::Distance(a, b, d.into()))
    }
    pub fn distance(&mut self, a: PointId, b: PointId, d: impl Into<Dim>) -> ConstraintId {
        self.constrain(Constraint::Distance(a, b, d.into()))
    }
    pub fn radius(&mut self, curve: CurveId, r: impl Into<Dim>) -> ConstraintId {
        self.constrain(Constraint::Radius(curve, r.into()))
    }
    pub fn angle(&mut self, a: CurveId, b: CurveId, radians: impl Into<Dim>) -> ConstraintId {
        self.constrain(Constraint::Angle(a, b, radians.into()))
    }

    pub fn point_count(&self) -> usize {
        self.points.len()
    }
    pub fn position(&self, p: PointId) -> [f64; 2] {
        *self.points.get(p.0).expect("a point of this sketch")
    }
    pub fn curve(&self, c: CurveId) -> SketchCurve {
        self.curves.get(c.0).expect("a curve of this sketch").0
    }
    pub fn curves(&self) -> impl Iterator<Item = (CurveId, SketchCurve)> + '_ {
        self.curves.iter().map(|(i, c)| (CurveId(i), c.0))
    }
    /// The radius of a circle or an arc.
    pub fn radius_of(&self, c: CurveId) -> Option<f64> {
        match self.curve(c) {
            SketchCurve::Line { .. } => None,
            SketchCurve::Circle { .. } => self.radii.get(c.0).copied(),
            SketchCurve::Arc { center, from, .. } => {
                Some(dist(self.position(center), self.position(from)))
            }
        }
    }

    /// Moves the sketch as little as it can so that every constraint holds,
    /// with dimensions read from `params`.
    ///
    /// Where a sketch has several solutions, a point either side of a line
    /// say, it takes the one near where things are now.
    pub fn solve(&mut self, params: &Params) -> Result<Solved, SketchError> {
        self.settle(params, None)
    }

    /// Takes a point towards `to`, as far as the constraints let it, the rest
    /// following.
    pub fn drag(
        &mut self,
        point: PointId,
        to: [f64; 2],
        params: &Params,
    ) -> Result<Solved, SketchError> {
        self.settle(params, Some((point, to)))
    }

    fn settle(
        &mut self,
        params: &Params,
        drag: Option<(PointId, [f64; 2])>,
    ) -> Result<Solved, SketchError> {
        let system = System::new(self, params)?;
        let mut x = self.numbers();
        // How readily each coordinate moves: the one dragged hardly at all.
        let mut give = vec![1.0; x.len()];
        if let Some((p, to)) = drag {
            let p = self.points.at(p.0).expect("a point of this sketch");
            for k in 0..2 {
                x[2 * p + k] = to[k];
                give[2 * p + k] = 1e-4;
            }
        }
        if !system.solve(&mut x, &give) {
            // A start with no slope to follow, such as everything in one
            // place, is left by stepping aside.
            let start = self.numbers();
            let mut y: Vec<f64> = start
                .iter()
                .enumerate()
                .map(|(i, v)| v + system.scale * 0.01 * (i as f64 * 2.399).sin())
                .collect();
            let even = vec![1.0; y.len()];
            if !system.solve(&mut y, &even) {
                return Err(SketchError::Conflict(system.unmet(&x)));
            }
            x = y;
        }
        let solved = system.analyse(&x);
        let n = self.points.len();
        for ((_, p), x) in self.points.iter_mut().zip(x.chunks(2)) {
            *p = [x[0], x[1]];
        }
        for ((_, r), x) in self.radii.iter_mut().zip(&x[2 * n..]) {
            *r = *x;
        }
        Ok(solved)
    }

    /// Where the points are, and then the radii.
    fn numbers(&self) -> Vec<f64> {
        let points = self.points.values().flatten();
        points.chain(self.radii.values()).copied().collect()
    }
}

pub(crate) fn dist(a: [f64; 2], b: [f64; 2]) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// The most variables one constraint reads: two lines, or two arcs' centres
/// and starts.
const LOCAL: usize = 8;

/// A number and its slope along each variable a constraint reads.
#[derive(Clone, Copy)]
struct Dual {
    v: f64,
    d: [f64; LOCAL],
}

impl Dual {
    fn chain(self, v: f64, slope: f64) -> Dual {
        Dual {
            v,
            d: self.d.map(|d| d * slope),
        }
    }
    fn sqrt(self) -> Dual {
        let r = self.v.sqrt();
        self.chain(r, if r > 0.0 { 0.5 / r } else { 0.0 })
    }
    fn abs(self) -> Dual {
        self.chain(self.v.abs(), if self.v < 0.0 { -1.0 } else { 1.0 })
    }
    fn atan2(self, x: Dual) -> Dual {
        let q = self.v * self.v + x.v * x.v;
        let k = if q > 0.0 { 1.0 / q } else { 0.0 };
        Dual {
            v: self.v.atan2(x.v),
            d: std::array::from_fn(|i| (self.d[i] * x.v - x.d[i] * self.v) * k),
        }
    }
}
impl From<f64> for Dual {
    fn from(v: f64) -> Self {
        Dual { v, d: [0.0; LOCAL] }
    }
}
impl std::ops::Add for Dual {
    type Output = Dual;
    fn add(self, o: Dual) -> Dual {
        Dual {
            v: self.v + o.v,
            d: std::array::from_fn(|i| self.d[i] + o.d[i]),
        }
    }
}
impl std::ops::Sub for Dual {
    type Output = Dual;
    fn sub(self, o: Dual) -> Dual {
        Dual {
            v: self.v - o.v,
            d: std::array::from_fn(|i| self.d[i] - o.d[i]),
        }
    }
}
impl std::ops::Mul for Dual {
    type Output = Dual;
    #[allow(clippy::suspicious_arithmetic_impl)]
    fn mul(self, o: Dual) -> Dual {
        Dual {
            v: self.v * o.v,
            d: std::array::from_fn(|i| self.d[i] * o.v + self.v * o.d[i]),
        }
    }
}
impl std::ops::Div for Dual {
    type Output = Dual;
    fn div(self, o: Dual) -> Dual {
        if o.v == 0.0 {
            return Dual::from(0.0);
        }
        let v = self.v / o.v;
        Dual {
            v,
            d: std::array::from_fn(|i| (self.d[i] - v * o.d[i]) / o.v),
        }
    }
}

type D2 = [Dual; 2];

fn sub(a: D2, b: D2) -> D2 {
    [a[0] - b[0], a[1] - b[1]]
}
fn cross(a: D2, b: D2) -> Dual {
    a[0] * b[1] - a[1] * b[0]
}
fn dot(a: D2, b: D2) -> Dual {
    a[0] * b[0] + a[1] * b[1]
}
/// A length whose slope at zero is along x rather than nowhere, so that two
/// points in one place can still be told to part.
fn norm(a: D2) -> Dual {
    if a[0].v == 0.0 && a[1].v == 0.0 {
        return a[0];
    }
    dot(a, a).sqrt()
}

/// One equation: what it comes to, and its slopes by variable.
struct Row {
    value: f64,
    slopes: Vec<(usize, f64)>,
}

/// A sketch's constraints as equations over its coordinates and radii, all
/// of them lengths: an angle counts as the arc it makes at the sketch's size.
struct System<'a> {
    sketch: &'a Sketch,
    /// Each constraint and its dimension's value.
    constraints: Vec<(ConstraintId, &'a Constraint, f64)>,
    scale: f64,
}

struct Reader<'a> {
    sketch: &'a Sketch,
    x: &'a [f64],
    radii: usize,
    vars: Vec<usize>,
}

impl Reader<'_> {
    fn var(&mut self, i: usize) -> Dual {
        let slot = self.vars.iter().position(|&v| v == i).unwrap_or_else(|| {
            self.vars.push(i);
            self.vars.len() - 1
        });
        let mut d = [0.0; LOCAL];
        d[slot] = 1.0;
        Dual { v: self.x[i], d }
    }
    fn point(&mut self, p: PointId) -> D2 {
        let i = self.sketch.points.at(p.0).expect("a point of this sketch");
        [self.var(2 * i), self.var(2 * i + 1)]
    }
    fn line(&mut self, s: &Sketch, c: CurveId) -> Option<(D2, D2)> {
        match s.curve(c) {
            SketchCurve::Line { from, to } => {
                let a = self.point(from);
                Some((a, sub(self.point(to), a)))
            }
            _ => None,
        }
    }
    /// A circle's or an arc's centre and radius.
    fn round(&mut self, s: &Sketch, c: CurveId) -> Option<(D2, Dual)> {
        match s.curve(c) {
            SketchCurve::Line { .. } => None,
            SketchCurve::Circle { center } => {
                let radius = s.radii.at(c.0)?;
                Some((self.point(center), self.var(self.radii + radius)))
            }
            SketchCurve::Arc { center, from, .. } => {
                let c = self.point(center);
                Some((c, norm(sub(self.point(from), c))))
            }
        }
    }
}

/// `angle` as the nearest turn from a multiple of `period`.
fn wrap(angle: Dual, period: f64) -> Dual {
    let turns = (angle.v / period).round();
    angle - Dual::from(turns * period)
}

impl<'a> System<'a> {
    fn new(sketch: &'a Sketch, params: &Params) -> Result<Self, SketchError> {
        let mut constraints = Vec::new();
        let mut scale: f64 = 0.0;
        for (id, c) in sketch.constraints() {
            let value = match c.dim() {
                None => 0.0,
                Some(d) => {
                    let v = d.value(params).map_err(|m| SketchError::Dimension(id, m))?;
                    let signed = matches!(
                        c,
                        Constraint::Angle(..)
                            | Constraint::DistanceX(..)
                            | Constraint::DistanceY(..)
                    );
                    if !v.is_finite() || (v < 0.0 && !signed) {
                        return Err(SketchError::Dimension(id, format!("it cannot be {v}")));
                    }
                    if matches!(c, Constraint::Radius(..)) && v == 0.0 {
                        return Err(SketchError::Dimension(id, "a radius cannot be 0".into()));
                    }
                    if !matches!(c, Constraint::Angle(..)) {
                        scale = scale.max(v.abs());
                    }
                    v
                }
            };
            constraints.push((id, c, value));
        }
        for k in 0..2 {
            let (lo, hi) = sketch
                .points
                .values()
                .fold((f64::MAX, f64::MIN), |a, p| (a.0.min(p[k]), a.1.max(p[k])));
            scale = scale.max(hi - lo);
        }
        for r in sketch.radii.values() {
            scale = scale.max(r.abs());
        }
        let system = System {
            sketch,
            constraints,
            scale: if scale > 0.0 && scale.is_finite() {
                scale
            } else {
                1.0
            },
        };
        // Each applied once, to find any that does not apply.
        let x = sketch.numbers();
        for (id, c, v) in &system.constraints {
            if system.equations(c, *v, &x).is_none() {
                return Err(SketchError::Misapplied(*id));
            }
        }
        Ok(system)
    }

    /// A constraint as equations that are 0 where it holds.
    fn equations(&self, c: &Constraint, value: f64, x: &[f64]) -> Option<Vec<Row>> {
        let s = self.sketch;
        let mut r = Reader {
            sketch: s,
            x,
            radii: 2 * s.points.len(),
            vars: Vec::with_capacity(LOCAL),
        };
        let l = Dual::from(self.scale);
        let k = Dual::from(value);
        // The angle between two directions as an arc at the sketch's size.
        let turn = |a: D2, b: D2| cross(a, b).atan2(dot(a, b));
        let out: Vec<Dual> = match c {
            Constraint::Coincident(a, b) => sub(r.point(*a), r.point(*b)).to_vec(),
            Constraint::Fix(p, at) => sub(r.point(*p), at.map(Dual::from)).to_vec(),
            Constraint::Level(a, b) => vec![r.point(*b)[1] - r.point(*a)[1]],
            Constraint::Plumb(a, b) => vec![r.point(*b)[0] - r.point(*a)[0]],
            Constraint::Parallel(a, b) => {
                let (a, b) = (r.line(s, *a)?.1, r.line(s, *b)?.1);
                vec![wrap(turn(a, b), std::f64::consts::PI) * l]
            }
            Constraint::Perpendicular(a, b) => {
                let (a, b) = (r.line(s, *a)?.1, r.line(s, *b)?.1);
                let quarter = Dual::from(std::f64::consts::FRAC_PI_2);
                vec![wrap(turn(a, b) - quarter, std::f64::consts::PI) * l]
            }
            Constraint::Equal(a, b) => match (r.line(s, *a), r.line(s, *b)) {
                (Some(a), Some(b)) => vec![norm(a.1) - norm(b.1)],
                (None, None) => vec![r.round(s, *a)?.1 - r.round(s, *b)?.1],
                _ => return None,
            },
            Constraint::On(p, c) => {
                let p = r.point(*p);
                match r.line(s, *c) {
                    Some((a, d)) => vec![cross(d, sub(p, a)) / norm(d)],
                    None => {
                        let (c, radius) = r.round(s, *c)?;
                        vec![norm(sub(p, c)) - radius]
                    }
                }
            }
            Constraint::Midpoint(p, c) => {
                let (a, d) = r.line(s, *c)?;
                let half = Dual::from(0.5);
                let p = r.point(*p);
                sub(p, [a[0] + d[0] * half, a[1] + d[1] * half]).to_vec()
            }
            Constraint::Tangent(a, b) => match (r.line(s, *a), r.line(s, *b)) {
                (Some(_), Some(_)) => return None,
                (Some((p, d)), None) | (None, Some((p, d))) => {
                    let round = if matches!(s.curve(*a), SketchCurve::Line { .. }) {
                        b
                    } else {
                        a
                    };
                    let (c, radius) = r.round(s, *round)?;
                    vec![(cross(d, sub(c, p)) / norm(d)).abs() - radius]
                }
                (None, None) => {
                    let ((c0, r0), (c1, r1)) = (r.round(s, *a)?, r.round(s, *b)?);
                    let apart = norm(sub(c1, c0));
                    // Side by side or one inside the other, whichever is
                    // nearer to so now.
                    let (outside, inside) = (r0 + r1, (r0 - r1).abs());
                    let near = |q: Dual| (apart.v - q.v).abs();
                    vec![
                        apart
                            - if near(outside) <= near(inside) {
                                outside
                            } else {
                                inside
                            },
                    ]
                }
            },
            Constraint::Symmetric(a, b, c) => {
                let (o, d) = r.line(s, *c)?;
                let (a, b) = (r.point(*a), r.point(*b));
                let half = Dual::from(0.5);
                let mid = [(a[0] + b[0]) * half, (a[1] + b[1]) * half];
                let n = norm(d);
                vec![cross(d, sub(mid, o)) / n, dot(d, sub(b, a)) / n]
            }
            Constraint::Distance(a, b, _) => vec![norm(sub(r.point(*b), r.point(*a))) - k],
            Constraint::DistanceX(a, b, _) => vec![r.point(*b)[0] - r.point(*a)[0] - k],
            Constraint::DistanceY(a, b, _) => vec![r.point(*b)[1] - r.point(*a)[1] - k],
            Constraint::PointLine(p, c, _) => {
                let (a, d) = r.line(s, *c)?;
                let p = r.point(*p);
                vec![(cross(d, sub(p, a)) / norm(d)).abs() - k]
            }
            Constraint::Radius(c, _) => vec![r.round(s, *c)?.1 - k],
            Constraint::Angle(a, b, _) => {
                let (a, b) = (r.line(s, *a)?.1, r.line(s, *b)?.1);
                vec![wrap(turn(a, b) - k, std::f64::consts::TAU) * l]
            }
        };
        Some(rows(out, &r.vars))
    }

    /// Every equation at `x`, each with its constraint's place in the list,
    /// or none for an arc's own.
    fn all(&self, x: &[f64]) -> Vec<(Option<usize>, Row)> {
        let mut out = Vec::new();
        // An arc's two ends are equally far from its centre.
        for (c, _) in self.sketch.curves.values() {
            if let SketchCurve::Arc { center, from, to } = c {
                let mut r = Reader {
                    sketch: self.sketch,
                    x,
                    radii: 0,
                    vars: Vec::new(),
                };
                let c = r.point(*center);
                let (a, b) = (r.point(*from), r.point(*to));
                let e = norm(sub(a, c)) - norm(sub(b, c));
                out.extend(rows(vec![e], &r.vars).into_iter().map(|r| (None, r)));
            }
        }
        for (i, (_, c, v)) in self.constraints.iter().enumerate() {
            let rows = self.equations(c, *v, x).unwrap_or_default();
            out.extend(rows.into_iter().map(|r| (Some(i), r)));
        }
        out
    }

    fn tolerance(&self) -> f64 {
        1e-11 * self.scale
    }

    /// Levenberg–Marquardt in its least-movement form,
    /// `Δ = −G Jᵀ (J G Jᵀ + λ)⁻¹ r`: with constraints to spare it is damped
    /// least squares, and with freedom to spare it takes the shortest step,
    /// `G` being how readily each variable moves.
    fn solve(&self, x: &mut [f64], give: &[f64]) -> bool {
        let tolerance = self.tolerance();
        let mut damping = 1e-9;
        let mut rows = self.all(x);
        let cost = |r: &[(Option<usize>, Row)]| r.iter().map(|r| r.1.value.powi(2)).sum::<f64>();
        let worst =
            |r: &[(Option<usize>, Row)]| r.iter().map(|r| r.1.value.abs()).fold(0.0, f64::max);
        for _ in 0..300 {
            if worst(&rows) <= tolerance {
                return true;
            }
            let m = rows.len();
            let mut dense = vec![vec![0.0; x.len()]; m];
            for (d, (_, r)) in dense.iter_mut().zip(&rows) {
                for &(i, s) in &r.slopes {
                    d[i] += s;
                }
            }
            let mut a = vec![vec![0.0; m]; m];
            let mut most: f64 = 0.0;
            for i in 0..m {
                for j in 0..=i {
                    let s: f64 = rows[i]
                        .1
                        .slopes
                        .iter()
                        .map(|&(v, s)| s * give[v] * dense[j][v])
                        .sum();
                    a[i][j] = s;
                }
                most = most.max(a[i][i]);
            }
            let b: Vec<f64> = rows.iter().map(|r| -r.1.value).collect();
            let mut moved = false;
            while damping < 1e12 {
                let Some(y) = cholesky(&a, damping * most.max(1e-12), &b) else {
                    damping *= 10.0;
                    continue;
                };
                let mut next = x.to_vec();
                for (yi, (_, r)) in y.iter().zip(&rows) {
                    for &(v, s) in &r.slopes {
                        next[v] += give[v] * s * yi;
                    }
                }
                let after = self.all(&next);
                if cost(&after) < cost(&rows) {
                    x.copy_from_slice(&next);
                    rows = after;
                    damping = (damping * 0.1).max(1e-13);
                    moved = true;
                    break;
                }
                damping *= 10.0;
            }
            if !moved {
                break;
            }
        }
        // As near as the arithmetic goes, where that is a little further out.
        worst(&rows) <= 1e3 * tolerance
    }

    /// The constraints that do not hold where least squares came to rest.
    fn unmet(&self, x: &[f64]) -> Vec<ConstraintId> {
        let rows = self.all(x);
        let worst = rows.iter().map(|r| r.1.value.abs()).fold(0.0, f64::max);
        let mut out: Vec<ConstraintId> = rows
            .iter()
            .filter(|(_, r)| r.value.abs() > 1e-3 * worst)
            .filter_map(|(c, _)| c.map(|c| self.constraints[c].0))
            .collect();
        out.dedup();
        out
    }

    /// How the equations' slopes leave the sketch free, by orthogonalising
    /// them in the order they were given: one with nothing left once those
    /// before it are taken out says nothing new.
    fn analyse(&self, x: &[f64]) -> Solved {
        let mut basis: Vec<Vec<f64>> = Vec::new();
        let mut spare: Vec<(usize, bool)> = Vec::new();
        for (c, r) in self.all(x) {
            let mut v = vec![0.0; x.len()];
            for (i, s) in r.slopes {
                v[i] += s;
            }
            let before = v.iter().map(|c| c * c).sum::<f64>().sqrt();
            // Twice: once leaves rounding from a near-parallel row behind.
            for _ in 0..2 {
                for b in &basis {
                    let along: f64 = v.iter().zip(b).map(|(a, b)| a * b).sum();
                    v.iter_mut().zip(b).for_each(|(a, b)| *a -= along * b);
                }
            }
            let left = v.iter().map(|c| c * c).sum::<f64>().sqrt();
            let new = left > 1e-7 * before && before > 0.0;
            if new {
                v.iter_mut().for_each(|c| *c /= left);
                basis.push(v);
            }
            if let Some(c) = c {
                spare.push((c, !new));
            }
        }
        // A constraint is redundant when every equation of it is.
        let mut redundant: Vec<ConstraintId> = Vec::new();
        for (i, (id, _, _)) in self.constraints.iter().enumerate() {
            let mut own = spare.iter().filter(|s| s.0 == i).peekable();
            if own.peek().is_some() && own.all(|s| s.1) {
                redundant.push(*id);
            }
        }
        let held = |i: usize| basis.iter().map(|b| b[i] * b[i]).sum::<f64>() > 1.0 - 1e-6;
        Solved {
            freedom: x.len() - basis.len(),
            redundant,
            loose: self
                .sketch
                .points()
                .enumerate()
                .filter(|&(i, _)| !(held(2 * i) && held(2 * i + 1)))
                .map(|(_, p)| p.0)
                .collect(),
        }
    }
}

fn rows(values: Vec<Dual>, vars: &[usize]) -> Vec<Row> {
    values
        .into_iter()
        .map(|q| Row {
            value: q.v,
            slopes: vars.iter().copied().zip(q.d).collect(),
        })
        .collect()
}

/// `(a + λ) y = b` for a symmetric `a` given by its lower half. `None` where
/// it is not positive definite.
#[allow(clippy::needless_range_loop)]
pub(super) fn cholesky(a: &[Vec<f64>], damping: f64, b: &[f64]) -> Option<Vec<f64>> {
    let n = b.len();
    let mut l = vec![vec![0.0; n]; n];
    for i in 0..n {
        for j in 0..=i {
            let mut s = a[i][j] + if i == j { damping } else { 0.0 };
            for k in 0..j {
                s -= l[i][k] * l[j][k];
            }
            if i == j {
                if !(s > 0.0 && s.is_finite()) {
                    return None;
                }
                l[i][i] = s.sqrt();
            } else {
                l[i][j] = s / l[j][j];
            }
        }
    }
    let mut y = b.to_vec();
    for i in 0..n {
        for k in 0..i {
            y[i] -= l[i][k] * y[k];
        }
        y[i] /= l[i][i];
    }
    for i in (0..n).rev() {
        for k in i + 1..n {
            y[i] -= l[k][i] * y[k];
        }
        y[i] /= l[i][i];
    }
    Some(y)
}
