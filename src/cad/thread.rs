//! Screw threads: marked on a round face, as a drawing shows them, or cut.

use super::build::turn;
use super::history::{FaceName, FacePart, FeatureId, Part};
use super::sketch::Dim;
use super::CadError;
use crate::brep::{sew, Body, SewOptions, Surface};
use crate::nurbs::construct::{interpolate, perpendicular, ruled};
use crate::nurbs::{v3, V3};
use std::f64::consts::TAU;

/// A 60° screw thread, metric or in inches.
///
/// It is marked on its face and leaves the solid as it is, which is what a
/// drawing, a list of parts and a machine shop want. [`modelled`](Self::modelled)
/// cuts it, for a picture or a 3D print.
///
/// ```
/// use threers::cad::Thread;
///
/// let m8 = Thread::metric(8.0).unwrap();
/// assert_eq!(m8.pitch, 1.25.into());
/// // ¼-20: 20 turns an inch, in millimetres.
/// let quarter = Thread::new(6.35, 25.4 / 20.0);
/// assert!(quarter.length.is_none());
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct Thread {
    /// Across the crests of the screw.
    pub diameter: Dim,
    /// From one turn to the next.
    pub pitch: Dim,
    /// `None` is all of the face.
    pub length: Option<Dim>,
    pub left: bool,
    /// Cut into the solid rather than marked on it.
    pub modelled: bool,
}

/// The coarse pitches of ISO 261, by diameter.
const COARSE: [(f64, f64); 34] = [
    (1.0, 0.25),
    (1.2, 0.25),
    (1.4, 0.3),
    (1.6, 0.35),
    (1.8, 0.35),
    (2.0, 0.4),
    (2.5, 0.45),
    (3.0, 0.5),
    (3.5, 0.6),
    (4.0, 0.7),
    (5.0, 0.8),
    (6.0, 1.0),
    (7.0, 1.0),
    (8.0, 1.25),
    (10.0, 1.5),
    (12.0, 1.75),
    (14.0, 2.0),
    (16.0, 2.0),
    (18.0, 2.5),
    (20.0, 2.5),
    (22.0, 2.5),
    (24.0, 3.0),
    (27.0, 3.0),
    (30.0, 3.5),
    (33.0, 3.5),
    (36.0, 4.0),
    (39.0, 4.0),
    (42.0, 4.5),
    (45.0, 4.5),
    (48.0, 5.0),
    (52.0, 5.0),
    (56.0, 5.5),
    (60.0, 5.5),
    (64.0, 6.0),
];

fn coarse(diameter: f64) -> Option<f64> {
    let mut all = COARSE.iter();
    all.find(|c| (c.0 - diameter).abs() < 1e-9).map(|c| c.1)
}

impl Thread {
    pub fn new(diameter: impl Into<Dim>, pitch: impl Into<Dim>) -> Thread {
        Thread {
            diameter: diameter.into(),
            pitch: pitch.into(),
            length: None,
            left: false,
            modelled: false,
        }
    }

    /// The common metric thread of a size from M1 to M64, `8.0` for M8;
    /// `None` for one that is not in the standard.
    pub fn metric(size: f64) -> Option<Thread> {
        Some(Thread::new(size, coarse(size)?))
    }

    /// Only so far along: from a hole's mouth, or from the end of a rod.
    pub fn length(mut self, length: impl Into<Dim>) -> Thread {
        self.length = Some(length.into());
        self
    }

    /// Turning the other way.
    pub fn left(mut self) -> Thread {
        self.left = true;
        self
    }

    pub fn modelled(mut self) -> Thread {
        self.modelled = true;
        self
    }

    /// What to drill for it: the diameter less the pitch.
    pub(super) fn drill(&self) -> Dim {
        match (&self.diameter, &self.pitch) {
            (Dim::Value(d), Dim::Value(p)) => Dim::Value(d - p),
            (d, p) => {
                let text = |d: &Dim| match d {
                    Dim::Value(v) => format!("{v}"),
                    Dim::Expr(e) => format!("({e})"),
                };
                Dim::Expr(format!("{} - {}", text(d), text(p)))
            }
        }
    }

    pub(super) fn dims(&self) -> Vec<&Dim> {
        let mut out = vec![&self.diameter, &self.pitch];
        out.extend(&self.length);
        out
    }

    /// The thread on a face, with the dimensions as [`dims`](Self::dims) has
    /// them. It starts at the open end of the face nearer to `start`, or at
    /// the other one if `flipped`.
    pub(super) fn on(
        &self,
        part: &Part,
        face: usize,
        values: &[f64],
        start: Option<V3>,
        flipped: bool,
    ) -> Result<Threaded, CadError> {
        let fail = |m: String| Err(CadError(m));
        let (&[d, p], length) = (&values[..2], values.get(2).copied()) else {
            return fail("a thread has a diameter and a pitch".into());
        };
        if !(d > 0.0 && d.is_finite() && p > 0.0 && p < 0.5 * d) {
            return fail("the thread's pitch does not go with its diameter".into());
        }
        if length.is_some_and(|l| !(l > 0.0 && l.is_finite())) {
            return fail("the thread's length is not above 0".into());
        }
        let round = Round::of(part, face)?;
        let r = round.radius;
        let (least, most, what) = if round.inside {
            (0.5 * d - 0.65 * p, 0.5 * d - 0.3 * p, "hole")
        } else {
            (0.5 * d - 0.1 * p, 0.5 * d + 1e-3 * p, "rod")
        };
        if !(r >= least - 1e-9 * d && r <= most + 1e-9 * d) {
            let right = if round.inside { d - p } else { d };
            return fail(format!(
                "the {what} is {} across; this thread needs {}",
                shown(2.0 * r),
                shown(right)
            ));
        }
        let [low, high] = round.ends;
        let mut from_low = match start {
            Some(s) => v3::dist(s, low.0) <= v3::dist(s, high.0),
            None => low.1 || !high.1,
        };
        from_low ^= flipped;
        let ((from, open), (to, far)) = if from_low { (low, high) } else { (high, low) };
        let all = v3::dist(from, to);
        let mut out = Threaded {
            face: part.names[face].clone(),
            diameter: d,
            pitch: p,
            left: self.left,
            modelled: self.modelled,
            inside: round.inside,
            from,
            to,
            whole: true,
        };
        if let Some(l) = length.filter(|l| *l < all * (1.0 - 1e-9)) {
            out.to = v3::add(from, v3::scale(v3::sub(to, from), l / all));
            out.whole = false;
        }
        if self.modelled && !open && !far {
            return fail("the face has no open end for a thread to start at".into());
        }
        Ok(out)
    }
}

fn shown(v: f64) -> String {
    let s = format!("{v:.3}");
    s.trim_end_matches('0').trim_end_matches('.').into()
}

/// A round face to thread: its radius, whether it is a hole's, and its two
/// ends, each with whether it is open.
struct Round {
    radius: f64,
    inside: bool,
    ends: [(V3, bool); 2],
}

impl Round {
    fn of(part: &Part, face: usize) -> Result<Round, CadError> {
        let body = &part.body;
        let f = &body.faces()[face];
        let Surface::Cylinder {
            origin,
            axis,
            radius,
            ..
        } = body.surfaces()[f.surface]
        else {
            return Err(CadError("a thread needs a cylinder".into()));
        };
        let (mut lo, mut hi) = ((f64::MAX, 0), (f64::MIN, 0));
        for &e in &f.edges {
            for &v in &body.edges()[e].vertices {
                let t = v3::dot(v3::sub(body.vertices()[v], origin), axis);
                if t < lo.0 {
                    lo = (t, e);
                }
                if t > hi.0 {
                    hi = (t, e);
                }
            }
        }
        if lo.0 >= hi.0 {
            return Err(CadError("a thread needs a cylinder with two ends".into()));
        }
        let end = |(t, edge): (f64, usize), way: f64| {
            // Open where the next face looks away from this one.
            let at = body.vertices()[body.edges()[edge].vertices[0]];
            let mut others = (0..body.faces().len())
                .filter(|&g| g != face && body.faces()[g].edges.contains(&edge));
            let open = others.any(|g| {
                let g = &body.faces()[g];
                let s = &body.surfaces()[g.surface];
                let n = s.invert(at).and_then(|(u, v)| s.normal(u, v));
                let out = if g.flipped { -way } else { way };
                n.is_some_and(|n| v3::dot(n, axis) * out > 0.1)
            });
            (v3::add(origin, v3::scale(axis, t)), open)
        };
        Ok(Round {
            radius,
            inside: f.flipped,
            ends: [end(lo, -1.0), end(hi, 1.0)],
        })
    }
}

/// A thread on a part.
#[derive(Debug, Clone, PartialEq)]
pub struct Threaded {
    pub face: FaceName,
    pub diameter: f64,
    pub pitch: f64,
    pub left: bool,
    /// It is cut into the solid.
    pub modelled: bool,
    /// Of a hole rather than a rod.
    pub inside: bool,
    /// Where it starts and stops, on its axis.
    pub from: V3,
    pub to: V3,
    /// It goes along all of its face.
    pub(super) whole: bool,
}

impl Threaded {
    /// `M8` for a common metric one, `M8×1` for another pitch, with `LH`
    /// after one that turns left.
    pub fn name(&self) -> String {
        let mut s = format!("M{}", shown(self.diameter));
        if coarse(self.diameter).is_none_or(|p| (p - self.pitch).abs() > 1e-9) {
            s += &format!("×{}", shown(self.pitch));
        }
        if self.left {
            s += " LH";
        }
        s
    }

    pub fn length(&self) -> f64 {
        v3::dist(self.from, self.to)
    }

    /// The radius a drawing shows beside the face's own: the bottom of the
    /// groove.
    pub fn depth_radius(&self) -> f64 {
        0.5 * self.diameter
            - if self.inside {
                0.0
            } else {
                0.6134 * self.pitch
            }
    }

    /// The groove as a solid to take away from `part`, its faces named after
    /// the threaded one.
    pub(super) fn groove(
        &self,
        part: &Part,
        id: FeatureId,
        tolerance: f64,
    ) -> Result<Part, CadError> {
        let face = part.names.iter().position(|n| *n == self.face);
        let face = face.ok_or_else(|| CadError("the thread's face is gone".into()))?;
        let round = Round::of(part, face)?;
        let p = self.pitch;
        let axis = v3::normalize(v3::sub(self.to, self.from))
            .ok_or_else(|| CadError("the thread has no length".into()))?;
        let open = |at: V3| {
            let mut ends = round.ends.iter();
            ends.any(|e| e.1 && v3::dist(e.0, at) < 1e-6 * self.diameter)
        };
        // The groove's middle runs a turn out of an open end, and stops short
        // of a closed one so as not to cut what is there.
        let start = if open(self.from) { -p } else { 0.6 * p };
        let end = self.length()
            + match (self.whole, open(self.to)) {
                (true, true) => p,
                (true, false) => -0.6 * p,
                _ => 0.0,
            };
        if end - start < 0.25 * p {
            return Err(CadError("the thread is shorter than its pitch".into()));
        }
        // Half as wide as a flank is high, times this, more at each side.
        let lean = (TAU / 12.0).tan();
        let top = 0.5 * self.diameter;
        // Its bottom, and a little past the face it opens in.
        let (bottom, bottom_half, mouth) = if self.inside {
            (top, p / 16.0, round.radius - 0.05 * p)
        } else {
            let mouth = round.radius + 0.05 * p;
            (top - 0.625 * 0.75f64.sqrt() * p, p / 8.0, mouth)
        };
        let mouth_half = bottom_half + (mouth - bottom).abs() * lean;
        let mut corners = [
            [bottom, -bottom_half],
            [mouth, -mouth_half],
            [mouth, mouth_half],
            [bottom, bottom_half],
        ];
        if self.left {
            corners.reverse();
        }
        // Its pieces join at an odd angle, away from where one cuts a part
        // open: through the axis along x, y or halfway between.
        let x = turn(perpendicular(axis), axis, 0.31);
        let y = v3::cross(axis, x);
        let hand = if self.left { -1.0 } else { 1.0 };
        let helix = |[r, z]: [f64; 2], a: f64, b: f64| {
            // A cubic through points so far apart is off by this at most.
            let step = (384.0 * 0.05 * tolerance / r).powf(0.25).clamp(0.05, 0.4);
            let n = (((b - a) / step).ceil() as usize).max(4);
            let points: Vec<V3> = (0..=n)
                .map(|i| {
                    let t = a + (b - a) * i as f64 / n as f64;
                    let (s, c) = (hand * t).sin_cos();
                    let out = v3::add(v3::scale(x, r * c), v3::scale(y, r * s));
                    let along = start + p * t / TAU + z;
                    v3::add(v3::add(self.from, out), v3::scale(axis, along))
                })
                .collect();
            interpolate(&points, false).map(|c| c.0)
        };
        let whole = (end - start) / p * TAU;
        let turns = (whole / TAU).ceil().max(1.0) as usize;
        let mut sheets = Vec::new();
        for t in 0..turns {
            let at = |t: usize| whole * t as f64 / turns as f64;
            let lines = corners.map(|c| helix(c, at(t), at(t + 1)));
            for k in 0..4 {
                let made = match (&lines[k], &lines[(k + 1) % 4]) {
                    (Ok(a), Ok(b)) => ruled(a, b),
                    (Err(e), _) | (_, Err(e)) => Err(e.clone()),
                };
                let s = made.map_err(|e| CadError(e.to_string()))?;
                sheets.push(Body::sheet(&s, 0.25 * tolerance));
            }
        }
        let body = sew(&sheets, &SewOptions::within(1e-7 * self.diameter).capped())
            .and_then(|s| s.solid())
            .map_err(|e| CadError(format!("the thread could not be made: {e}")))?;
        let name = FaceName {
            feature: id,
            part: FacePart::Thread(Box::new(self.face.clone())),
        };
        let names = vec![name; body.faces().len()];
        Ok(Part {
            body,
            names,
            threads: Vec::new(),
        })
    }
}

impl Part {
    /// Threads brought up to the faces as they are now: those whose face is
    /// gone go too, and one that goes all along its face still does.
    pub(super) fn settle_threads(&mut self) {
        let mut out: Vec<Threaded> = Vec::new();
        for t in std::mem::take(&mut self.threads) {
            // A cut one has its face in pieces, and stays where it was cut.
            if t.modelled {
                if self.names.contains(&t.face) && !out.contains(&t) {
                    out.push(t);
                }
                continue;
            }
            for f in (0..self.names.len()).filter(|&f| self.names[f] == t.face) {
                let mut t = t.clone();
                if t.whole {
                    let Ok(round) = Round::of(self, f) else {
                        continue;
                    };
                    let ends = round.ends.map(|e| e.0);
                    let same = v3::dot(v3::sub(ends[1], ends[0]), v3::sub(t.to, t.from)) >= 0.0;
                    [t.from, t.to] = if same { ends } else { [ends[1], ends[0]] };
                }
                if !out.contains(&t) {
                    out.push(t);
                }
            }
        }
        self.threads = out;
    }
}
