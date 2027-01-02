//! Tolerance frames: how far a shape may be from true, in boxes.

use super::sheet::{width, Drawing, LineKind, Sheet};
use std::f64::consts::TAU;

type V2 = [f64; 2];

/// What a [`Tolerance`] is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Characteristic {
    Straightness,
    Flatness,
    Circularity,
    Cylindricity,
    LineProfile,
    SurfaceProfile,
    Angularity,
    Perpendicularity,
    Parallelism,
    Position,
    Concentricity,
    Symmetry,
    CircularRunout,
    TotalRunout,
}

/// At which size of a hole or a pin a tolerance or a datum counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Condition {
    /// Whatever its size.
    #[default]
    Any,
    /// Where there is the most material left, Ⓜ.
    Most,
    /// Where there is the least, Ⓛ.
    Least,
}

/// One row of a tolerance frame.
///
/// ```
/// use threers::cad::{Characteristic, Condition, Tolerance};
///
/// // A hole's place to within 0.1 around, from A and then from B.
/// let place = Tolerance::new(Characteristic::Position, 0.1)
///     .around()
///     .at(Condition::Most)
///     .datum("A")
///     .datum("B");
/// assert!(place.check().is_ok());
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct Tolerance {
    pub of: Characteristic,
    /// How wide the zone is, in the model's units.
    pub zone: f64,
    /// The zone is round, ⌀.
    pub round: bool,
    pub condition: Condition,
    /// What it is measured from, the first first.
    pub datums: Vec<(String, Condition)>,
}

/// A drawn sign, in a square from 0 to 1.
struct Sign {
    lines: Vec<Vec<V2>>,
    /// By middle and radius.
    circles: Vec<(V2, f64)>,
    /// By where they start and what they point at.
    arrows: Vec<[V2; 2]>,
}

impl Characteristic {
    pub const ALL: [Characteristic; 14] = [
        Characteristic::Straightness,
        Characteristic::Flatness,
        Characteristic::Circularity,
        Characteristic::Cylindricity,
        Characteristic::LineProfile,
        Characteristic::SurfaceProfile,
        Characteristic::Angularity,
        Characteristic::Perpendicularity,
        Characteristic::Parallelism,
        Characteristic::Position,
        Characteristic::Concentricity,
        Characteristic::Symmetry,
        Characteristic::CircularRunout,
        Characteristic::TotalRunout,
    ];

    /// The least and most datums it goes with.
    fn datums(self) -> (usize, usize) {
        use Characteristic::*;
        match self {
            Straightness | Flatness | Circularity | Cylindricity => (0, 0),
            LineProfile | SurfaceProfile | Position => (0, 3),
            _ => (1, 3),
        }
    }

    /// Of an axis, whose zone can be round.
    fn of_axis(self) -> bool {
        use Characteristic::*;
        matches!(
            self,
            Straightness | Angularity | Perpendicularity | Parallelism | Position | Concentricity
        )
    }

    /// What it is drawn as.
    fn sign(self) -> Sign {
        use Characteristic::*;
        let (mut lines, mut circles, mut arrows) = (Vec::new(), Vec::new(), Vec::new());
        let mid = [0.5, 0.5];
        let run = |x: f64| [[x, 0.1], [x + 0.45, 0.9]];
        // A bow over a line or a face.
        let bow = || -> Vec<V2> {
            let at = |i: usize| {
                let a = i as f64 / 24.0 * TAU / 2.0;
                [0.5 + 0.45 * a.cos(), 0.25 + 0.5 * a.sin()]
            };
            (0..=24).map(at).collect()
        };
        match self {
            Straightness => lines.push(vec![[0.05, 0.5], [0.95, 0.5]]),
            Flatness => lines.push(vec![
                [0.0, 0.2],
                [0.7, 0.2],
                [1.0, 0.8],
                [0.3, 0.8],
                [0.0, 0.2],
            ]),
            Circularity => circles.push((mid, 0.42)),
            Cylindricity => {
                circles.push((mid, 0.28));
                lines.push(vec![[0.0, 0.1], [0.4, 0.9]]);
                lines.push(vec![[0.6, 0.1], [1.0, 0.9]]);
            }
            LineProfile => lines.push(bow()),
            SurfaceProfile => {
                let mut b = bow();
                b.push([0.95, 0.25]);
                lines.push(b);
            }
            Angularity => lines.push(vec![[0.9, 0.8], [0.05, 0.15], [0.95, 0.15]]),
            Perpendicularity => {
                lines.push(vec![[0.05, 0.1], [0.95, 0.1]]);
                lines.push(vec![[0.5, 0.1], [0.5, 0.95]]);
            }
            Parallelism => {
                lines.push(vec![[0.1, 0.1], [0.55, 0.9]]);
                lines.push(vec![[0.45, 0.1], [0.9, 0.9]]);
            }
            Position => {
                circles.push((mid, 0.3));
                lines.push(vec![[0.0, 0.5], [1.0, 0.5]]);
                lines.push(vec![[0.5, 0.0], [0.5, 1.0]]);
            }
            Concentricity => circles.extend([(mid, 0.42), (mid, 0.22)]),
            Symmetry => {
                lines.push(vec![[0.0, 0.5], [1.0, 0.5]]);
                lines.push(vec![[0.2, 0.75], [0.8, 0.75]]);
                lines.push(vec![[0.2, 0.25], [0.8, 0.25]]);
            }
            CircularRunout => arrows.push(run(0.25)),
            TotalRunout => {
                arrows.extend([run(0.05), run(0.5)]);
                lines.push(vec![[0.05, 0.1], [0.5, 0.1]]);
            }
        }
        Sign {
            lines,
            circles,
            arrows,
        }
    }
}

impl Condition {
    fn letter(self) -> Option<&'static str> {
        match self {
            Condition::Any => None,
            Condition::Most => Some("M"),
            Condition::Least => Some("L"),
        }
    }
}

impl Tolerance {
    pub fn new(of: Characteristic, zone: f64) -> Tolerance {
        Tolerance {
            of,
            zone,
            round: false,
            condition: Condition::Any,
            datums: Vec::new(),
        }
    }

    /// With a round zone.
    pub fn around(mut self) -> Tolerance {
        self.round = true;
        self
    }

    pub fn at(mut self, condition: Condition) -> Tolerance {
        self.condition = condition;
        self
    }

    /// Measured from a datum, after those before it.
    pub fn datum(self, datum: &str) -> Tolerance {
        self.datum_at(datum, Condition::Any)
    }

    pub fn datum_at(mut self, datum: &str, condition: Condition) -> Tolerance {
        self.datums.push((datum.into(), condition));
        self
    }

    /// Whether it can mean anything, or why not.
    pub fn check(&self) -> Result<(), String> {
        let of = self.of;
        if !(self.zone > 0.0 && self.zone.is_finite()) {
            return Err(format!("a zone cannot be {} wide", self.zone));
        }
        let (least, most) = of.datums();
        let n = self.datums.len();
        if n > most {
            return Err(match most {
                0 => format!("{of:?} is measured from nothing"),
                _ => "there are more than three datums".into(),
            });
        }
        if n < least {
            return Err(format!("{of:?} has to be measured from a datum"));
        }
        for (i, (name, _)) in self.datums.iter().enumerate() {
            if name.is_empty() || self.datums[..i].iter().any(|d| d.0 == *name) {
                return Err(format!("the datum {name:?} says nothing"));
            }
        }
        if self.round && !of.of_axis() {
            return Err(format!("{of:?} has no round zone"));
        }
        if self.condition != Condition::Any && !of.of_axis() && of != Characteristic::Symmetry {
            return Err(format!("{of:?} does not go by a size"));
        }
        Ok(())
    }

    /// Draws it with the middle of its left edge at `end`, or of its right.
    pub(super) fn draw(
        &self,
        end: V2,
        left: bool,
        sheet: &Sheet,
        out: &mut Drawing,
    ) -> Result<(), String> {
        self.check()?;
        let h = sheet.lettering;
        let zone = sheet.style.length(self.zone);
        if !zone.contains(|c: char| c.is_ascii_digit() && c != '0') {
            return Err("its zone is 0 to as many places as the sheet writes".into());
        }
        let zone = format!("{}{zone}", if self.round { "⌀" } else { "" });
        let ringed = 1.5 * h;
        let mut cells = vec![(zone, self.condition)];
        cells.extend(self.datums.iter().cloned());
        let wide = |(text, at): &(String, Condition)| {
            let ring = at.letter().map_or(0.0, |_| ringed + 0.2 * h);
            (width(text, h) + h + ring).max(2.0 * h)
        };
        let whole = 2.0 * h + cells.iter().map(wide).sum::<f64>();
        let mut x = if left { end[0] - whole } else { end[0] };
        let y = end[1] - h;
        out.boxed([x, y], [2.0 * h, 2.0 * h]);
        let size = 1.4 * h;
        let on = |p: V2| [x + h + (p[0] - 0.5) * size, end[1] + (p[1] - 0.5) * size];
        let sign = self.of.sign();
        for l in sign.lines {
            out.stroke(l.into_iter().map(on).collect());
        }
        for (c, r) in sign.circles {
            out.circle(on(c), r * size);
        }
        for a in sign.arrows {
            let [from, to] = a.map(on);
            let l = (to[0] - from[0]).hypot(to[1] - from[1]);
            let u = [(to[0] - from[0]) / l, (to[1] - from[1]) / l];
            let head = 0.4 * size;
            out.stroke(vec![from, [to[0] - u[0] * head, to[1] - u[1] * head]]);
            out.arrow(to, u, head);
        }
        x += 2.0 * h;
        for c in &cells {
            let w = wide(c);
            out.boxed([x, y], [w, 2.0 * h]);
            let ring = c.1.letter();
            let over = ring.map_or(0.0, |_| ringed + 0.2 * h);
            let base = end[1] - 0.36 * h;
            out.text(
                [x + (w - over) / 2.0, base],
                h,
                0.0,
                c.0.clone(),
                LineKind::Dimension,
            );
            if let Some(letter) = ring {
                let at = [x + w - 0.3 * h - ringed / 2.0, end[1]];
                out.circle(at, ringed / 2.0);
                let small = 0.8 * h;
                let at = [at[0], at[1] - 0.36 * small];
                out.text(at, small, 0.0, letter.into(), LineKind::Dimension);
            }
            x += w;
        }
        Ok(())
    }
}
