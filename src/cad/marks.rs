//! Marks on a drawing: welds, how smooth a face is to be, and tables of holes.

use super::build::Frame;
use super::holes::{holes, FoundHole};
use super::project::Shown;
use super::sheet::{width, Drawing, LineKind, Sheet};
use crate::nurbs::v3;
use std::f64::consts::{FRAC_PI_2, PI};

type V2 = [f64; 2];

/// How two parts are welded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WeldKind {
    /// In the corner between them.
    Fillet,
    /// Edge to edge, cut square.
    Square,
    /// Edge to edge, both bevelled.
    V,
    /// Edge to edge, one bevelled.
    Bevel,
    U,
    J,
    /// In a hole or a slot of one.
    Plug,
    Spot,
    Seam,
    /// A run laid along the root from behind.
    Back,
}

/// The weld on one side of a joint.
#[derive(Debug, Clone, PartialEq)]
pub struct Bead {
    pub kind: WeldKind,
    /// Written before the sign: `a5`, `z7`.
    pub size: String,
    /// Written after it: `3×50 (100)`.
    pub length: String,
}

impl Bead {
    pub fn new(kind: WeldKind, size: &str) -> Bead {
        Bead {
            kind,
            size: size.into(),
            length: String::new(),
        }
    }
}

/// A weld as ISO 2553 draws it: on a line for the side the arrow is on, and
/// on a dashed one under it for the other side. A weld on both sides has the
/// one line.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Weld {
    pub near: Option<Bead>,
    pub far: Option<Bead>,
    /// All the way round.
    pub round: bool,
    /// Made on site.
    pub site: bool,
    /// What is written at the tail: how it is made, say `135`.
    pub process: String,
}

/// How a surface is to be made so smooth.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Removal {
    #[default]
    Any,
    /// Something has to be taken off: milled, turned, ground.
    Needed,
    /// Nothing may be: it stays as it was cast or rolled.
    Barred,
}

/// The sign for how smooth a surface is, as ISO 1302 draws it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Finish {
    pub removal: Removal,
    /// `Ra 1.6`.
    pub says: String,
    /// Which way the marks of the tool go: `=`, `⊥`, `X`, `M`, `C`, `R`.
    pub lay: String,
    /// Every surface round the outline.
    pub round: bool,
}

/// A curve of a sign, its foot on the line and 1 high.
fn signs(kind: WeldKind) -> Vec<Vec<V2>> {
    let arc = |c: V2, r: f64, from: f64, sweep: f64| -> Vec<V2> {
        (0..=16)
            .map(|i| from + sweep * f64::from(i) / 16.0)
            .map(|a| [c[0] + r * a.cos(), c[1] + r * a.sin()])
            .collect()
    };
    match kind {
        WeldKind::Fillet => vec![vec![[-0.5, 0.0], [-0.5, 1.0], [0.5, 0.0]]],
        WeldKind::Square => vec![vec![[-0.2, 0.0], [-0.2, 1.0]], vec![[0.2, 0.0], [0.2, 1.0]]],
        WeldKind::V => vec![vec![[-0.55, 1.0], [0.0, 0.0], [0.55, 1.0]]],
        WeldKind::Bevel => vec![vec![[-0.3, 1.0], [-0.3, 0.0], [0.4, 1.0]]],
        WeldKind::U => vec![vec![[0.0, 0.0], [0.0, 0.4]], arc([0.0, 0.9], 0.5, PI, PI)],
        WeldKind::J => vec![
            vec![[-0.2, 0.0], [-0.2, 1.0]],
            arc([-0.2, 0.9], 0.5, -FRAC_PI_2, FRAC_PI_2),
        ],
        WeldKind::Plug => vec![vec![[-0.6, 0.0], [-0.6, 0.6], [0.6, 0.6], [0.6, 0.0]]],
        WeldKind::Spot => vec![arc([0.0, 0.0], 0.45, 0.0, 2.0 * PI)],
        WeldKind::Seam => vec![
            arc([0.0, 0.0], 0.45, 0.0, 2.0 * PI),
            vec![[-0.7, 0.15], [0.7, 0.15]],
            vec![[-0.7, -0.15], [0.7, -0.15]],
        ],
        WeldKind::Back => vec![arc([0.0, 0.0], 0.5, 0.0, PI)],
    }
}

impl Weld {
    /// On a line from `end`, to the left of it or to the right.
    pub(super) fn draw(
        &self,
        end: V2,
        left: bool,
        sheet: &Sheet,
        out: &mut Drawing,
    ) -> Result<(), String> {
        let h = sheet.lettering;
        let beads = [self.near.as_ref(), self.far.as_ref()];
        if beads.iter().all(Option::is_none) {
            return Err("it has a weld on neither side".into());
        }
        // Room for the sizes, the sign and the lengths.
        let room =
            |f: &dyn Fn(&Bead) -> f64| beads.iter().flatten().map(|b| f(b)).fold(0.0, f64::max);
        let before = room(&|b| width(&b.size, h)) + h;
        let after = room(&|b| width(&b.length, h)) + h;
        let sign = 1.5 * h;
        let long = before + sign + after;
        let x0 = if left { end[0] - long } else { end[0] };
        let y = end[1];
        out.stroke(vec![[x0, y], [x0 + long, y]]);
        let middle = x0 + before + 0.5 * sign;
        let both = self.near.is_some() && self.far.is_some();
        let below = if both { y } else { y - 0.45 * h };
        if !both {
            // Dashes of its own, as a line of this kind is drawn whole.
            let n = (long / (0.9 * h)).ceil().max(3.0) as usize;
            for i in 0..n {
                let at = |t: f64| x0 + long * (i as f64 + t) / n as f64;
                out.stroke(vec![[at(0.15), below], [at(0.85), below]]);
            }
        }
        for (bead, base, way) in [(beads[0], y, 1.0), (beads[1], below, -1.0)] {
            let Some(b) = bead else { continue };
            for l in signs(b.kind) {
                let on = l.into_iter();
                let on = on.map(|p| [middle + p[0] * sign * 0.8, base + way * p[1] * sign * 0.8]);
                out.stroke(on.collect());
            }
            let base = if way > 0.0 {
                base + 0.3 * h
            } else {
                base - 1.1 * h
            };
            for (text, at) in [
                (
                    &b.size,
                    middle - 0.5 * sign - 0.2 * h - 0.5 * width(&b.size, h),
                ),
                (
                    &b.length,
                    middle + 0.5 * sign + 0.2 * h + 0.5 * width(&b.length, h),
                ),
            ] {
                out.text([at, base], h, 0.0, text.clone(), LineKind::Dimension);
            }
        }
        if self.round {
            out.circle(end, 0.45 * h);
        }
        if self.site {
            let top = [end[0], end[1] + 2.4 * h];
            out.stroke(vec![end, top]);
            out.arrows.push([
                top,
                [top[0] + 1.2 * h, top[1] - 0.45 * h],
                [top[0], top[1] - 0.9 * h],
            ]);
        }
        if !self.process.is_empty() {
            let (tail, way) = if left { (x0, -1.0) } else { (x0 + long, 1.0) };
            for up in [-1.0, 1.0] {
                out.stroke(vec![[tail, y], [tail + way * h, y + up * h]]);
            }
            let at = tail + way * (1.2 * h + 0.5 * width(&self.process, h));
            let text = self.process.clone();
            out.text([at, y - 0.36 * h], h, 0.0, text, LineKind::Dimension);
        }
        Ok(())
    }
}

impl Finish {
    /// Standing on `tip`.
    pub(super) fn draw(&self, tip: V2, sheet: &Sheet, out: &mut Drawing) {
        let h = sheet.lettering;
        let at = |x: f64, y: f64| [tip[0] + x * h, tip[1] + y * h];
        let lean = (PI / 3.0).tan();
        let (low, high) = (1.4, 2.9);
        out.stroke(vec![
            at(-low / lean, low),
            at(0.0, 0.0),
            at(high / lean, high),
        ]);
        match self.removal {
            Removal::Any => {}
            Removal::Needed => out.stroke(vec![at(-low / lean, low), at(low / lean, low)]),
            Removal::Barred => out.circle(at(0.0, 0.66 * low), 0.33 * low * h),
        }
        if !self.says.is_empty() {
            let w = width(&self.says, h) / h;
            let x = high / lean;
            out.stroke(vec![at(x, high), at(x + w + 0.4, high)]);
            let p = at(x + 0.3 + 0.5 * w, high - 1.25);
            out.text(p, h, 0.0, self.says.clone(), LineKind::Dimension);
        }
        if !self.lay.is_empty() {
            let w = width(&self.lay, h) / h;
            let p = at(0.75 + 0.5 * w, 0.05);
            out.text(p, h, 0.0, self.lay.clone(), LineKind::Dimension);
        }
        if self.round {
            out.circle(at(high / lean, high), 0.3 * h);
        }
    }
}

/// Holes seen from a side by what they are: each size a letter, each hole of
/// it a number, and where it is from `origin` in the view.
pub(super) fn seen_holes(s: &Shown, look: &Frame, sheet: &Sheet) -> Vec<(String, FoundHole)> {
    let fine = 1e-3 * super::reshape::size_of(s.part.body.vertices());
    let n = look.normal();
    let mut found: Vec<(String, FoundHole)> = Vec::new();
    for mut h in holes(s.part, fine) {
        let way = v3::dot(s.pose.vector(h.axis), n);
        if way.abs() < 1.0 - 1e-9 || (way < 0.0 && !h.through) {
            continue;
        }
        if way < 0.0 {
            // Seen from its other end.
            let deep: f64 = h.steps.iter().map(|s| s.depth()).sum();
            h.at = v3::sub(h.at, v3::scale(h.axis, deep));
            h.axis = v3::scale(h.axis, -1.0);
            h.steps.reverse();
            for s in &mut h.steps {
                if let super::holes::HoleStep::Cone { from, to, .. } = s {
                    std::mem::swap(from, to);
                }
            }
        }
        found.push((h.says(&sheet.style), h));
    }
    let at = |h: &FoundHole| {
        let d = v3::sub(s.pose.point(h.at), look.origin);
        [v3::dot(d, look.x), v3::dot(d, look.y)]
    };
    // The smallest first, then along x and y.
    found.sort_by(|(p, a), (q, b)| {
        let (x, y) = (at(a), at(b));
        let near = |a: f64, b: f64| {
            if (a - b).abs() < fine {
                std::cmp::Ordering::Equal
            } else {
                a.total_cmp(&b)
            }
        };
        near(a.diameter, b.diameter)
            .then_with(|| p.cmp(q))
            .then_with(|| near(x[0], y[0]))
            .then_with(|| near(x[1], y[1]))
    });
    found
}

/// `A`, `B` … `Z`, `AA`.
pub(super) fn letters(mut n: usize) -> String {
    let mut s = Vec::new();
    loop {
        s.insert(0, b'A' + (n % 26) as u8);
        if n < 26 {
            break;
        }
        n = n / 26 - 1;
    }
    s.into_iter().map(char::from).collect()
}
