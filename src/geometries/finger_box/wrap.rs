//! A strip bent round a rounded rectangle: where each point of the flat strip
//! ends up once it is bent.

use std::f64::consts::{FRAC_PI_2, PI};

use super::hinge::{plan_hinge, HingeInput, HingePlan};
use super::{difference, finger_count, rect_ring, EPS};

/// Where through the board the strip keeps its length when bent, from the
/// outside face: a kerf-cut hinge bends about its middle.
const NEUTRAL: f64 = 0.5;

/// A strip of board bent into the walls of a box `2 hw × 2 hd` with corners
/// of outside radius `radius`, standing from `y0` to `y1`.
///
/// The flat strip's `x` runs along the middle of the board, starting at the
/// middle of the back wall and going round past the right, the front and the
/// left. It is `seam` longer than the way round: the two ends overlap by that
/// much and are cut as combs that close into each other. `d` measures into
/// the board from its outside face.
#[derive(Clone, Debug, PartialEq)]
pub struct Wrap {
    pub hw: f64,
    pub hd: f64,
    pub radius: f64,
    pub thickness: f64,
    pub y0: f64,
    pub y1: f64,
    pub seam: f64,
}

/// A piece of the way round.
enum Seg {
    Straight {
        start: [f64; 2],
        dir: [f64; 2],
        out: [f64; 2],
    },
    Arc {
        centre: [f64; 2],
        theta0: f64,
    },
}

impl Wrap {
    /// Radius of the layer that keeps its length.
    pub fn neutral_radius(&self) -> f64 {
        self.radius - NEUTRAL * self.thickness
    }

    /// Length of one corner along that layer.
    pub fn arc_length(&self) -> f64 {
        FRAC_PI_2 * self.neutral_radius()
    }

    fn lengths(&self) -> [f64; 9] {
        let (sx, sz, a) = (
            self.hw - self.radius,
            self.hd - self.radius,
            self.arc_length(),
        );
        [sx, a, 2.0 * sz, a, 2.0 * sx, a, 2.0 * sz, a, sx]
    }

    /// Where each of the nine pieces starts along the strip, and the way
    /// round at the end: back (right half), corner, right, corner, front,
    /// corner, left, corner, back (left half).
    pub fn segment_starts(&self) -> [f64; 10] {
        let mut s = [0.0; 10];
        for (k, l) in self.lengths().iter().enumerate() {
            s[k + 1] = s[k] + l;
        }
        s
    }

    /// The way round along the middle of the board.
    pub fn perimeter(&self) -> f64 {
        self.segment_starts()[9]
    }

    /// Length of the flat strip, the comb joint included.
    pub fn length(&self) -> f64 {
        self.perimeter() + self.seam
    }

    /// Where the four corners start along the strip.
    pub fn arc_starts(&self) -> [f64; 4] {
        let s = self.segment_starts();
        [s[1], s[3], s[5], s[7]]
    }

    fn seg(&self, k: usize) -> Seg {
        let (hw, hd, r) = (self.hw, self.hd, self.radius);
        let (sx, sz) = (hw - r, hd - r);
        let straight = |start, dir, out| Seg::Straight { start, dir, out };
        let arc = |centre, theta0| Seg::Arc { centre, theta0 };
        match k {
            0 => straight([0.0, -hd], [1.0, 0.0], [0.0, -1.0]),
            1 => arc([sx, -sz], -FRAC_PI_2),
            2 => straight([hw, -sz], [0.0, 1.0], [1.0, 0.0]),
            3 => arc([sx, sz], 0.0),
            4 => straight([sx, hd], [-1.0, 0.0], [0.0, 1.0]),
            5 => arc([-sx, sz], FRAC_PI_2),
            6 => straight([-hw, sz], [0.0, -1.0], [-1.0, 0.0]),
            7 => arc([-sx, -sz], PI),
            _ => straight([-sx, -hd], [1.0, 0.0], [0.0, -1.0]),
        }
    }

    /// The piece a point along the strip lies on, and how far into it.
    fn locate(&self, x: f64) -> (usize, f64) {
        let s = self.segment_starts();
        let x = x.rem_euclid(s[9].max(EPS));
        let k = (0..9).rev().find(|&k| x >= s[k]).unwrap_or(0);
        (k, x - s[k])
    }

    /// Where the strip's `(x, y)`, `d` into the board from its outside
    /// face, stands once bent.
    pub fn world(&self, x: f64, y: f64, d: f64) -> [f64; 3] {
        let (k, t) = self.locate(x);
        match self.seg(k) {
            Seg::Straight { start, dir, out } => [
                start[0] + dir[0] * t - out[0] * d,
                y,
                start[1] + dir[1] * t - out[1] * d,
            ],
            Seg::Arc { centre, theta0 } => {
                let a = theta0 + t / self.neutral_radius().max(EPS);
                let rho = self.radius - d;
                [centre[0] + rho * a.cos(), y, centre[1] + rho * a.sin()]
            }
        }
    }

    /// Unit vector along the strip, the way `x` grows, at `x`.
    pub fn tangent(&self, x: f64) -> [f64; 3] {
        let (k, t) = self.locate(x);
        match self.seg(k) {
            Seg::Straight { dir, .. } => [dir[0], 0.0, dir[1]],
            Seg::Arc { theta0, .. } => {
                let a = theta0 + t / self.neutral_radius().max(EPS);
                [-a.sin(), 0.0, a.cos()]
            }
        }
    }

    /// Unit vector out of the box through the strip at `x`.
    pub fn outward(&self, x: f64) -> [f64; 3] {
        let (k, t) = self.locate(x);
        match self.seg(k) {
            Seg::Straight { out, .. } => [out[0], 0.0, out[1]],
            Seg::Arc { theta0, .. } => {
                let a = theta0 + t / self.neutral_radius().max(EPS);
                [a.cos(), 0.0, a.sin()]
            }
        }
    }

    /// Where a mesh of the strip needs vertices to follow the bends: where
    /// each piece starts, every few millimetres round each corner, the end of
    /// the way round and the end of the strip.
    pub fn breakpoints(&self) -> Vec<f64> {
        let s = self.segment_starts();
        let mut out = Vec::new();
        for k in 0..9 {
            out.push(s[k]);
            if k % 2 == 1 {
                let len = s[k + 1] - s[k];
                let n = ((len / 2.5).ceil() as usize).clamp(6, 24);
                out.extend((1..n).map(|i| s[k] + len * i as f64 / n as f64));
            }
        }
        out.push(s[9]);
        out.push(self.length());
        out.dedup_by(|a, b| (*a - *b).abs() < EPS);
        out
    }

    /// The flat strip's outline: a long rectangle whose two ends are combs.
    /// Across its height the joint is cut into an odd number of bands; the
    /// start keeps the even ones, the end the odd ones, so the two close
    /// into each other where they overlap.
    pub fn flat_outline(&self, finger: f64) -> Vec<[f64; 2]> {
        let (p, l) = (self.perimeter(), self.length());
        let n = finger_count(self.y1 - self.y0, finger).max(3);
        let band = (self.y1 - self.y0) / n as f64;
        let mut notches = Vec::new();
        for i in 0..n {
            let (a, b) = (self.y0 + band * i as f64, self.y0 + band * (i + 1) as f64);
            // A band reaching the strip's edge is cut a little past it.
            let (a, b) = (
                if i == 0 { a - 1.0 } else { a },
                if i + 1 == n { b + 1.0 } else { b },
            );
            if i % 2 == 1 {
                notches.push(rect_ring([-1.0, a], [self.seam, b]));
            } else {
                notches.push(rect_ring([p, a], [l + 1.0, b]));
            }
        }
        let rect = rect_ring([0.0, self.y0], [l, self.y1]);
        difference(std::slice::from_ref(&rect), &notches)
            .into_iter()
            .next()
            .map_or(rect, |r| r.outer)
    }

    /// The living hinge for one corner, with `kerf` and the wood's
    /// allowable shear strain.
    pub fn hinge(&self, kerf: f64, shear_strain: f64) -> HingePlan {
        let t = self.thickness;
        plan_hinge(&HingeInput {
            kerf,
            shear_strain,
            ..HingeInput::new(self.neutral_radius(), FRAC_PI_2, t, self.y1 - self.y0)
        })
    }

    /// The strip part way bent: the corners bend in turn as `bend` goes from
    /// 0, flat, to 1, the box. The back's right half stays where it is.
    pub fn bent(&self, bend: f64) -> BentPath<'_> {
        let b = bend.clamp(0.0, 1.0);
        let mut angles = [0.0; 4];
        for (k, a) in angles.iter_mut().enumerate() {
            *a = (4.0 * b - k as f64).clamp(0.0, 1.0) * FRAC_PI_2;
        }
        self.bent_by(angles)
    }

    /// The strip with each corner, in order round from the back right,
    /// turned through its angle, radians.
    ///
    /// A living hinge bends without stretching along its middle, so each
    /// corner keeps its length there and its radius is that length over the
    /// angle: a corner turned half way is twice as wide a curve.
    pub fn bent_by(&self, angles: [f64; 4]) -> BentPath<'_> {
        let lengths = self.lengths();
        let mut starts = [([0.0; 2], 0.0); 10];
        let mut p = [0.0, -self.hd + NEUTRAL * self.thickness];
        let mut heading = 0.0f64;
        for (k, &len) in lengths.iter().enumerate() {
            starts[k] = (p, heading);
            let a = if k % 2 == 1 { angles[k / 2] } else { 0.0 };
            (p, heading) = advance(p, heading, len, a);
        }
        starts[9] = (p, heading);
        BentPath {
            wrap: self,
            starts,
            angles,
            seg: self.segment_starts(),
        }
    }
}

/// Where the middle of the board gets to along `len` from `p` heading
/// `heading`, turning through `angle` on the way: the point and the heading.
fn advance(p: [f64; 2], heading: f64, len: f64, angle: f64) -> ([f64; 2], f64) {
    let dir = [heading.cos(), heading.sin()];
    if angle.abs() < 1e-9 {
        return ([p[0] + dir[0] * len, p[1] + dir[1] * len], heading);
    }
    let rho = len / angle;
    // Turning towards the inside, which is to the left going round.
    let inward = [-dir[1], dir[0]];
    let c = [p[0] + inward[0] * rho, p[1] + inward[1] * rho];
    let (s, co) = angle.sin_cos();
    let r = [p[0] - c[0], p[1] - c[1]];
    (
        [c[0] + r[0] * co - r[1] * s, c[1] + r[0] * s + r[1] * co],
        heading + angle,
    )
}

/// A strip part way bent ([`Wrap::bent`]): where its points are.
pub struct BentPath<'a> {
    wrap: &'a Wrap,
    /// Middle of the board and heading where each piece starts, and where
    /// the way round ends.
    starts: [([f64; 2], f64); 10],
    angles: [f64; 4],
    seg: [f64; 10],
}

impl BentPath<'_> {
    /// The middle of the board and its heading at `x` along the strip.
    fn at(&self, x: f64) -> ([f64; 2], f64) {
        let s = &self.seg;
        let k = (0..9).rev().find(|&k| x >= s[k]).unwrap_or(0);
        let (k, start) = if x >= s[9] { (9, s[9]) } else { (k, s[k]) };
        let (p, heading) = self.starts[k];
        let angle = if k % 2 == 1 && k < 9 {
            self.angles[k / 2] * (x - start) / (s[k + 1] - s[k]).max(EPS)
        } else {
            0.0
        };
        advance(p, heading, x - start, angle)
    }

    /// Where the strip's `(x, y)`, `d` into the board from its outside
    /// face, is.
    pub fn world(&self, x: f64, y: f64, d: f64) -> [f64; 3] {
        let (p, h) = self.at(x);
        let off = d - NEUTRAL * self.wrap.thickness;
        [p[0] - h.sin() * off, y, p[1] + h.cos() * off]
    }

    /// Unit vector along the strip at `x`.
    pub fn tangent(&self, x: f64) -> [f64; 3] {
        let h = self.at(x).1;
        [h.cos(), 0.0, h.sin()]
    }

    /// Unit vector out through the strip's outside face at `x`.
    pub fn outward(&self, x: f64) -> [f64; 3] {
        let h = self.at(x).1;
        [h.sin(), 0.0, -h.cos()]
    }
}
