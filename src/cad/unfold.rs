//! Bent sheet laid flat.

use super::reshape::{edge_faces, size_of};
use super::snap::{circle_of, triangles};
use super::{CadError, Part};
use crate::brep::{Body, Surface};
use crate::exporters::{
    DxfDocument, DxfEntity, DxfLayer, DxfLineType, DxfUnits, SvgDocument, SvgStyle, SvgUnit,
};
use crate::math::Matrix4;
use crate::nurbs::{v3, V3};
use std::collections::{HashMap, HashSet};
use std::f64::consts::TAU;

type V2 = [f64; 2];

/// A bend as a brake makes it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bend {
    /// How far it is bent, in radians, from 0 for a flat sheet.
    pub angle: f64,
    /// On its inner side.
    pub radius: f64,
    pub thickness: f64,
}

impl Bend {
    /// How much sheet goes into it: the length of an arc that share `k` of the
    /// thickness in from the inner side.
    pub fn allowance(&self, k: f64) -> f64 {
        self.angle * (self.radius + k * self.thickness)
    }

    /// The allowance for a deduction from a table: what is taken off the two
    /// outside lengths, each measured to where the outer faces would meet.
    pub fn from_deduction(&self, deduction: f64) -> f64 {
        2.0 * (self.radius + self.thickness) * (0.5 * self.angle).tan() - deduction
    }
}

/// A line to bend along.
#[derive(Debug, Clone, PartialEq)]
pub struct BendLine {
    /// Its ends, along the middle of the bend.
    pub line: [V2; 2],
    pub bend: Bend,
    /// Towards the viewer, who looks at the face that was laid down.
    pub up: bool,
    /// Across the line, how much of the flat sheet is bent.
    pub width: f64,
}

/// A shape to press out of the flat sheet: a dimple or a louvre, say, of
/// [`Feature::Form`](super::Feature::Form). It is not cut and takes no sheet.
#[derive(Debug, Clone, PartialEq)]
pub struct FlatForm {
    /// Where it leaves the face that was laid down.
    pub outline: Vec<FlatCurve>,
    /// Towards the viewer.
    pub up: bool,
    /// How far it stands out of the sheet.
    pub height: f64,
}

impl FlatForm {
    /// `"form up 4"`.
    pub fn says(&self) -> String {
        let way = if self.up { "up" } else { "down" };
        format!("form {way} {}", short(self.height))
    }
}

fn short(v: f64) -> String {
    let s = format!("{v:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// A piece of a flat outline.
#[derive(Debug, Clone, PartialEq)]
pub enum FlatCurve {
    Line([V2; 2]),
    /// From an angle, turning by `sweep`: positive is anticlockwise.
    Arc {
        center: V2,
        radius: f64,
        start: f64,
        sweep: f64,
    },
    /// What is neither, point by point: the rim of a hole through a bend.
    Path(Vec<V2>),
}

impl FlatCurve {
    pub fn from(&self) -> V2 {
        match self {
            FlatCurve::Line(l) => l[0],
            FlatCurve::Arc { .. } => self.points(1.0)[0],
            FlatCurve::Path(p) => p[0],
        }
    }

    pub fn to(&self) -> V2 {
        match self {
            FlatCurve::Line(l) => l[1],
            FlatCurve::Arc { .. } => *self.points(1.0).last().unwrap(),
            FlatCurve::Path(p) => p[p.len() - 1],
        }
    }

    /// Along it, within `tolerance`.
    pub fn points(&self, tolerance: f64) -> Vec<V2> {
        match self {
            FlatCurve::Line(l) => l.to_vec(),
            FlatCurve::Path(p) => p.clone(),
            FlatCurve::Arc {
                center,
                radius,
                start,
                sweep,
            } => {
                let step = (8.0 * tolerance / radius).sqrt().clamp(1e-3, 0.5);
                let n = (sweep.abs() / step).ceil().max(1.0) as usize;
                (0..=n)
                    .map(|i| {
                        let (s, c) = (start + sweep * i as f64 / n as f64).sin_cos();
                        [center[0] + radius * c, center[1] + radius * s]
                    })
                    .collect()
            }
        }
    }

    pub fn length(&self) -> f64 {
        match self {
            FlatCurve::Arc { radius, sweep, .. } => radius * sweep.abs(),
            _ => self.points(1.0).windows(2).map(|w| apart(w[0], w[1])).sum(),
        }
    }

    fn turned(self) -> FlatCurve {
        match self {
            FlatCurve::Line([a, b]) => FlatCurve::Line([b, a]),
            FlatCurve::Arc {
                center,
                radius,
                start,
                sweep,
            } => FlatCurve::Arc {
                center,
                radius,
                start: start + sweep,
                sweep: -sweep,
            },
            FlatCurve::Path(mut p) => {
                p.reverse();
                FlatCurve::Path(p)
            }
        }
    }

    /// Its part of twice the area to its left about the origin.
    fn twice_area(&self) -> f64 {
        let cross = |a: V2, b: V2| a[0] * b[1] - a[1] * b[0];
        match self {
            FlatCurve::Arc { radius, sweep, .. } => {
                cross(self.from(), self.to()) + radius * radius * (sweep - sweep.sin())
            }
            _ => self.points(1.0).windows(2).map(|w| cross(w[0], w[1])).sum(),
        }
    }

    fn moved(self, by: V2) -> FlatCurve {
        let go = |p: V2| [p[0] + by[0], p[1] + by[1]];
        match self {
            FlatCurve::Line(l) => FlatCurve::Line(l.map(go)),
            FlatCurve::Path(p) => FlatCurve::Path(p.into_iter().map(go).collect()),
            FlatCurve::Arc {
                center,
                radius,
                start,
                sweep,
            } => FlatCurve::Arc {
                center: go(center),
                radius,
                start,
                sweep,
            },
        }
    }
}

/// A bent sheet laid flat, as [`unfold`] makes it.
#[derive(Debug, Clone, PartialEq)]
pub struct FlatSheet {
    /// The outside anticlockwise, then the holes clockwise, each head to tail.
    /// The lowest corner of the box round it is at the origin.
    pub outlines: Vec<Vec<FlatCurve>>,
    pub bends: Vec<BendLine>,
    /// Shapes to press out of it, of a [`Part`] that knows them.
    pub forms: Vec<FlatForm>,
    pub thickness: f64,
    pub area: f64,
}

impl FlatSheet {
    /// How wide and how high.
    pub fn size(&self) -> V2 {
        let mut size = [0.0f64; 2];
        for p in self.outlines.iter().flatten().flat_map(|c| c.points(1e-3)) {
            size = [size[0].max(p[0]), size[1].max(p[1])];
        }
        size
    }

    /// How far a cutter goes round it all.
    pub fn cut_length(&self) -> f64 {
        self.outlines.iter().flatten().map(FlatCurve::length).sum()
    }

    /// In millimetres, for a cutter and a brake: what to cut on the layer
    /// `CUT` and what to bend on `BEND_UP` and `BEND_DOWN`, each bend with its
    /// angle and radius. What to press is on `FORM`.
    pub fn to_dxf(&self) -> DxfDocument {
        let mut doc = DxfDocument::new(DxfUnits::Millimeters);
        for (name, color, line_type) in [
            ("CUT", 7, DxfLineType::Continuous),
            ("BEND_UP", 5, DxfLineType::Center),
            ("BEND_DOWN", 1, DxfLineType::Dashed),
            ("FORM", 6, DxfLineType::Dashed),
            ("NOTES", 3, DxfLineType::Continuous),
        ] {
            doc.layers.push(DxfLayer {
                name: name.into(),
                color,
                line_type,
            });
        }
        let cut = self.outlines.iter().flatten().map(|c| ("CUT", c));
        let press = self.forms.iter().flat_map(|f| &f.outline);
        for (layer, c) in cut.chain(press.map(|c| ("FORM", c))) {
            match c {
                FlatCurve::Line([a, b]) => {
                    doc.line(layer, *a, *b);
                }
                FlatCurve::Path(p) => {
                    let closed = p.len() > 3 && p[0] == p[p.len() - 1];
                    doc.polyline_2d(layer, &p[..p.len() - usize::from(closed)], closed);
                }
                FlatCurve::Arc {
                    center,
                    radius,
                    start,
                    sweep,
                } => {
                    if sweep.abs() >= TAU - 1e-9 {
                        doc.circle(layer, *center, *radius);
                        continue;
                    }
                    let (from, to) = if *sweep > 0.0 {
                        (*start, start + sweep)
                    } else {
                        (start + sweep, *start)
                    };
                    doc.arc(layer, *center, *radius, from.to_degrees(), to.to_degrees());
                }
            }
        }
        let [w, h] = self.size();
        for f in &self.forms {
            let points = f.outline.iter().map(FlatCurve::from);
            let n = f.outline.len().max(1) as f64;
            let at = points.fold([0.0; 3], |a, p| [a[0] + p[0] / n, a[1] + p[1] / n, 0.0]);
            doc.add(DxfEntity::Text {
                layer: "NOTES".into(),
                at,
                height: 0.02 * w.max(h),
                angle: 0.0,
                text: f.says(),
            });
        }
        for b in &self.bends {
            let layer = if b.up { "BEND_UP" } else { "BEND_DOWN" };
            doc.line(layer, b.line[0], b.line[1]);
            let (at, angle) = b.note();
            doc.add(DxfEntity::Text {
                layer: "NOTES".into(),
                at: [at[0], at[1], 0.0],
                height: 0.02 * w.max(h),
                angle: angle.to_degrees(),
                text: b.says(),
            });
        }
        doc
    }

    /// In millimetres and full size, `margin` left free round it.
    pub fn to_svg(&self, margin: f64) -> SvgDocument {
        let [w, h] = self.size();
        let mut doc = SvgDocument::new(w + 2.0 * margin, h + 2.0 * margin, SvgUnit::Millimeters);
        let place = |p: V2| [p[0] + margin, h + margin - p[1]];
        let fine = 1e-3 * w.max(h);
        for b in &self.bends {
            let color = if b.up { [0, 70, 200] } else { [200, 40, 20] };
            let style = SvgStyle::stroke(color, 0.25).with_dash(&[4.0, 1.5]);
            doc.polyline(&b.line.map(place), false, style);
        }
        for c in self.forms.iter().flat_map(|f| &f.outline) {
            let p: Vec<V2> = c.points(fine).into_iter().map(place).collect();
            let style = SvgStyle::stroke([150, 0, 150], 0.25).with_dash(&[2.0, 1.0]);
            doc.polyline(&p, false, style);
        }
        for o in &self.outlines {
            let mut p: Vec<V2> = Vec::new();
            for c in o {
                let mut c = c.points(fine);
                c.pop();
                p.extend(c.into_iter().map(place));
            }
            doc.polyline(&p, true, SvgStyle::stroke([0, 0, 0], 0.35));
        }
        doc
    }
}

impl BendLine {
    /// `"up 90° R3"`.
    pub fn says(&self) -> String {
        let way = if self.up { "up" } else { "down" };
        let angle = short(self.bend.angle.to_degrees());
        format!("{way} {angle}° R{}", short(self.bend.radius))
    }

    /// Where to write that, and how it is turned.
    fn note(&self) -> (V2, f64) {
        let [a, b] = self.line;
        let mut angle = (b[1] - a[1]).atan2(b[0] - a[0]);
        if angle.cos() < -1e-9 {
            angle += std::f64::consts::PI;
        }
        let (s, c) = angle.sin_cos();
        let up = 0.02 * apart(a, b);
        let middle = [0.5 * (a[0] + b[0]), 0.5 * (a[1] + b[1])];
        ([middle[0] - s * up, middle[1] + c * up], angle)
    }
}

fn apart(a: V2, b: V2) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

fn fail<T>(m: impl Into<String>) -> Result<T, CadError> {
    Err(CadError(m.into()))
}

/// Lays a bent sheet flat, from the flat face `face` on. Each bend takes what
/// an arc that share `k` of the thickness in from its inner side is long: 0.33
/// for tight bends to 0.5 for wide ones, or what the shop has measured.
///
/// The sheet may come from anywhere, from [`Flange`](super::Flange)s or a
/// file: what counts is that it is of one thickness, of flat faces and round
/// bends that run smoothly into each other, and that it does not close on
/// itself. Holes come along, through a bend too. Otherwise the error says
/// where it is not so.
pub fn unfold(body: &Body, face: usize, k: f64, tolerance: f64) -> Result<FlatSheet, CadError> {
    if !(0.0..=1.0).contains(&k) {
        return fail("the share of the thickness is from 0 to 1");
    }
    unfold_by(body, face, &|b| b.allowance(k), tolerance)
}

/// The same with how much sheet goes into each bend as a table says.
///
/// ```
/// use threers::cad::Bend;
///
/// let b = Bend { angle: std::f64::consts::FRAC_PI_2, radius: 3.0, thickness: 2.0 };
/// // A deduction of 4.1 from two lengths measured to the corner.
/// assert!((b.from_deduction(4.1) - 5.9).abs() < 1e-12);
/// ```
pub fn unfold_by(
    body: &Body,
    face: usize,
    allowance: &dyn Fn(&Bend) -> f64,
    tolerance: f64,
) -> Result<FlatSheet, CadError> {
    lay(body, face, allowance, tolerance, &[])
}

impl Part {
    /// [`unfold`], with the shapes pressed out of the sheet marked where a
    /// body alone would show them as holes.
    pub fn unfold(&self, face: usize, k: f64, tolerance: f64) -> Result<FlatSheet, CadError> {
        if !(0.0..=1.0).contains(&k) {
            return fail("the share of the thickness is from 0 to 1");
        }
        self.unfold_by(face, &|b| b.allowance(k), tolerance)
    }

    /// As [`unfold_by`].
    pub fn unfold_by(
        &self,
        face: usize,
        allowance: &dyn Fn(&Bend) -> f64,
        tolerance: f64,
    ) -> Result<FlatSheet, CadError> {
        let formed: Vec<bool> = self.names.iter().map(|n| n.is_formed()).collect();
        if formed.get(face) == Some(&true) {
            return fail("the face to start from is one of a formed shape");
        }
        lay(&self.body, face, allowance, tolerance, &formed)
    }
}

fn lay(
    body: &Body,
    face: usize,
    allowance: &dyn Fn(&Bend) -> f64,
    tolerance: f64,
    formed: &[bool],
) -> Result<FlatSheet, CadError> {
    if !(tolerance > 0.0 && tolerance.is_finite()) {
        return fail("the tolerance is not above 0");
    }
    if face >= body.faces().len() {
        return fail(format!("there is no face {face}"));
    }
    let mut body = body.clone();
    body.refine_edges(tolerance);
    let mut work = Work::new(&body, tolerance)?;
    work.formed = formed;
    work.lay(face)?;
    work.walk(face, allowance)?;
    work.finish()
}

/// Where a face goes.
#[derive(Clone, Copy)]
enum Laid {
    Flat {
        from: V3,
        x: V3,
        y: V3,
        to: V2,
        /// Where `x` goes; `y` goes a quarter turn on.
        way: V2,
    },
    Round {
        /// A point on the line it starts at, on the axis; the axis; and the
        /// directions out to that line and on round it.
        axis: [V3; 2],
        out: V3,
        on: V3,
        /// The line, where the axis' way goes, and which way it unrolls.
        to: V2,
        way: V2,
        across: V2,
        /// Sheet for each radian.
        rate: f64,
    },
}

fn quarter(a: V2) -> V2 {
    [-a[1], a[0]]
}

fn along(p: V2, a: V2, s: f64, b: V2, t: f64) -> V2 {
    [p[0] + a[0] * s + b[0] * t, p[1] + a[1] * s + b[1] * t]
}

impl Laid {
    fn place(&self, p: V3) -> V2 {
        match self {
            Laid::Flat {
                from,
                x,
                y,
                to,
                way,
            } => {
                let d = v3::sub(p, *from);
                along(*to, *way, v3::dot(d, *x), quarter(*way), v3::dot(d, *y))
            }
            Laid::Round {
                axis,
                out,
                on,
                to,
                way,
                across,
                rate,
            } => {
                let d = v3::sub(p, axis[0]);
                let turn = self.turn(d, *out, *on);
                along(*to, *way, v3::dot(d, axis[1]), *across, turn * rate)
            }
        }
    }

    /// How far round from the start: a bend is less than a whole turn, and
    /// begins at 0.
    fn turn(&self, d: V3, out: V3, on: V3) -> f64 {
        let a = v3::dot(d, on).atan2(v3::dot(d, out));
        if a < -0.05 {
            a + TAU
        } else {
            a
        }
    }
}

struct Work<'a> {
    body: &'a Body,
    tolerance: f64,
    size: f64,
    uses: Vec<Vec<usize>>,
    /// A point well inside each face.
    middles: Vec<V3>,
    tris: Vec<[V3; 3]>,
    thickness: f64,
    laid: HashMap<usize, Laid>,
    bends: Vec<BendLine>,
    /// Faces of shapes pressed out of it, as far as that is known.
    formed: &'a [bool],
}

impl<'a> Work<'a> {
    fn new(body: &'a Body, tolerance: f64) -> Result<Work<'a>, CadError> {
        let (mesh, _, face_of) = body.tessellate_faces(tolerance);
        let all = triangles(&mesh, &Matrix4::identity());
        let mut largest = vec![0.0; body.faces().len()];
        let mut middles = vec![[f64::NAN; 3]; body.faces().len()];
        for (t, i) in &all {
            let f = face_of[*i] as usize;
            let area = v3::norm(v3::cross(v3::sub(t[1], t[0]), v3::sub(t[2], t[0])));
            if area > largest[f] {
                largest[f] = area;
                let m = v3::scale(v3::add(t[0], v3::add(t[1], t[2])), 1.0 / 3.0);
                let s = &body.surfaces()[body.faces()[f].surface];
                middles[f] = s.invert(m).map_or(m, |(u, v)| s.point(u, v));
            }
        }
        Ok(Work {
            size: size_of(body.vertices()),
            uses: edge_faces(body),
            tris: all.into_iter().map(|(t, _)| t).collect(),
            middles,
            thickness: 0.0,
            laid: HashMap::new(),
            bends: Vec::new(),
            formed: &[],
            body,
            tolerance,
        })
    }

    fn surface(&self, f: usize) -> &Surface {
        &self.body.surfaces()[self.body.faces()[f].surface]
    }

    /// Out of the solid.
    fn normal(&self, f: usize, p: V3) -> Option<V3> {
        let s = self.surface(f);
        let n = s.invert(p).and_then(|(u, v)| s.normal(u, v))?;
        Some(if self.body.faces()[f].flipped {
            v3::scale(n, -1.0)
        } else {
            n
        })
    }

    /// How thick the solid is under a face.
    fn thick(&self, f: usize) -> Option<f64> {
        let p = self.middles[f];
        let n = self.normal(f, p)?;
        let through = self.tris.iter().filter_map(|[a, b, c]| {
            let m = v3::cross(v3::sub(*b, *a), v3::sub(*c, *a));
            let down = -v3::dot(m, n);
            if down <= 1e-9 * v3::norm(m) {
                return None;
            }
            let far = v3::dot(m, v3::sub(*a, p)) / down;
            let q = v3::sub(p, v3::scale(n, far));
            let within = [(a, b), (b, c), (c, a)]
                .iter()
                .all(|(a, b)| v3::dot(v3::cross(v3::sub(**b, **a), v3::sub(q, **a)), m) >= 0.0);
            (far > self.tolerance && within).then_some(far)
        });
        through.min_by(f64::total_cmp)
    }

    /// The first face, as it is seen from outside.
    fn lay(&mut self, f: usize) -> Result<(), CadError> {
        if !matches!(self.surface(f), Surface::Plane { .. }) {
            return fail("the face to start from is not flat");
        }
        let none = || CadError("the face to start from has no inside".into());
        self.thickness = self.thick(f).ok_or_else(none)?;
        let p = self.middles[f];
        let n = self.normal(f, p).ok_or_else(none)?;
        // Along its longest straight edge.
        let edges = self.body.faces()[f].edges.iter();
        let ends = edges.map(|&e| {
            let v = &self.body.edges()[e].vertices;
            let [a, b] = [v[0], v[v.len() - 1]].map(|v| self.body.vertices()[v]);
            v3::sub(b, a)
        });
        let longest = ends.max_by(|a, b| v3::norm(*a).total_cmp(&v3::norm(*b)));
        let mut x = longest.and_then(v3::normalize);
        if let Some(x) = &mut x
            && x.iter().fold(
                0.0,
                |m: f64, c| if c.abs() > m.abs() + 1e-9 { *c } else { m },
            ) < 0.0
        {
            *x = v3::scale(*x, -1.0);
        }
        let x = x.unwrap_or_else(|| crate::nurbs::construct::perpendicular(n));
        self.laid.insert(
            f,
            Laid::Flat {
                from: p,
                x,
                y: v3::cross(n, x),
                to: [0.0; 2],
                way: [1.0, 0.0],
            },
        );
        Ok(())
    }

    /// From face to face over the edges they run smoothly across.
    fn walk(&mut self, first: usize, allowance: &dyn Fn(&Bend) -> f64) -> Result<(), CadError> {
        let mut todo = vec![first];
        while let Some(f) = todo.pop() {
            for &e in &self.body.faces()[f].edges {
                let Some(&g) = self.uses[e].iter().find(|&&g| g != f) else {
                    continue;
                };
                if self.is_formed(g) {
                    continue;
                }
                let run: Vec<V3> = self.run(e);
                let middle = run[run.len() / 2];
                let (Some(a), Some(b)) = (self.normal(f, middle), self.normal(g, middle)) else {
                    continue;
                };
                if v3::dist(a, b) > 1e-4 {
                    continue;
                }
                let laid = self.laid[&f];
                if let Some(there) = self.laid.get(&g) {
                    // Come to by another way, it has to be in the same place.
                    let off = run.iter().map(|p| apart(laid.place(*p), there.place(*p)));
                    if off.fold(0.0, f64::max) > 4.0 * self.tolerance {
                        return fail(format!(
                            "the sheet closes on itself at {middle:.3?}: cut it open there first"
                        ));
                    }
                    continue;
                }
                let made = self.next(laid, g, &run, b, allowance)?;
                self.laid.insert(g, made);
                todo.push(g);
            }
        }
        Ok(())
    }

    fn is_formed(&self, f: usize) -> bool {
        self.formed.get(f) == Some(&true)
    }

    /// The shapes that leave the laid faces.
    fn forms(&self) -> Vec<FlatForm> {
        let mut seen: HashSet<usize> = HashSet::new();
        let mut out = Vec::new();
        for first in 0..self.formed.len() {
            if !self.is_formed(first) || !seen.insert(first) {
                continue;
            }
            // All of it, and where it starts from.
            let mut todo = vec![first];
            let (mut rim, mut points) = (Vec::new(), Vec::new());
            // Its two sides are one where it is open, the far one the sheet
            // further on.
            let mut open = false;
            while let Some(f) = todo.pop() {
                for &e in &self.body.faces()[f].edges {
                    points.extend(self.run(e));
                    for &g in &self.uses[e] {
                        if self.is_formed(g) {
                            if seen.insert(g) {
                                todo.push(g);
                            }
                        } else if self.laid.contains_key(&g) {
                            rim.push((e, g));
                        } else {
                            open = true;
                        }
                    }
                }
            }
            rim.sort_unstable();
            rim.dedup();
            let Some(&(e, on)) = rim.first() else {
                continue;
            };
            let p = self.run(e)[0];
            let Some(n) = self.normal(on, p) else {
                continue;
            };
            let far = points.iter().map(|q| v3::dot(v3::sub(*q, p), n));
            let far = far.fold(0.0, |a: f64, b| if b.abs() > a.abs() { b } else { a });
            let curves = rim
                .iter()
                .map(|(e, g)| self.flat_curve(&self.laid[g], &self.run(*e)));
            let mut curves: Vec<FlatCurve> = curves.collect();
            // Head to tail, where it can be.
            for i in 1..curves.len() {
                let end = curves[i - 1].to();
                let near = (i..curves.len())
                    .flat_map(|j| [(j, false), (j, true)])
                    .map(|(j, t)| {
                        let c = &curves[j];
                        (apart(if t { c.to() } else { c.from() }, end), j, t)
                    })
                    .min_by(|a, b| a.0.total_cmp(&b.0));
                if let Some((_, j, turned)) = near {
                    curves.swap(i, j);
                    if turned {
                        curves[i] = curves[i].clone().turned();
                    }
                }
            }
            out.push(FlatForm {
                outline: curves,
                up: far > 0.0,
                height: if open && far < 0.0 {
                    -far - self.thickness
                } else {
                    far.abs()
                },
            });
        }
        out
    }

    fn run(&self, e: usize) -> Vec<V3> {
        let v = &self.body.edges()[e].vertices;
        v.iter().map(|&v| self.body.vertices()[v]).collect()
    }

    /// Lays a face beside one that is laid, along the edge between them.
    fn next(
        &mut self,
        laid: Laid,
        g: usize,
        run: &[V3],
        n: V3,
        allowance: &dyn Fn(&Bend) -> f64,
    ) -> Result<Laid, CadError> {
        let middle = run[run.len() / 2];
        let deep = self.thick(g).unwrap_or(0.0);
        if (deep - self.thickness).abs() > 0.01 * self.thickness + 4.0 * self.tolerance {
            return fail(format!(
                "the sheet is {:.4} thick, and {deep:.4} at {:.3?}",
                self.thickness, self.middles[g]
            ));
        }
        let (p, q) = (run[0], run[run.len() - 1]);
        let straight = v3::normalize(v3::sub(q, p)).filter(|w| {
            let off = |x: &V3| v3::norm(v3::cross(v3::sub(*x, p), *w));
            run.iter().all(|x| off(x) <= 1e-7 * self.size)
        });
        // A part of the same face goes on as it was.
        let same = match (&laid, self.surface(g)) {
            (Laid::Flat { .. }, Surface::Plane { .. }) => true,
            (
                Laid::Round { axis, out, .. },
                Surface::Cylinder {
                    origin,
                    axis: a,
                    radius,
                    ..
                },
            ) => {
                let d = v3::sub(*origin, axis[0]);
                v3::norm(v3::cross(*a, axis[1])) < 1e-9
                    && v3::norm(v3::cross(d, axis[1])) < 1e-7 * self.size
                    && (v3::norm(*out) - radius).abs() < 1e-7 * self.size
            }
            _ => false,
        };
        if same {
            return Ok(laid);
        }
        let Some(way) = straight else {
            return fail(format!("the edge at {middle:.3?} is none to bend along"));
        };
        let (at, end) = (laid.place(p), laid.place(q));
        let l = apart(at, end);
        let to_way = [(end[0] - at[0]) / l, (end[1] - at[1]) / l];
        // Into the new face, on the sheet and in the flat, where the faces
        // look at the viewer.
        let mut into = v3::cross(n, way);
        let mut across = quarter(to_way);
        let side = v3::dot(v3::sub(self.middles[g], p), into);
        let start = |c: V3| {
            v3::normalize(v3::sub(
                p,
                v3::add(c, v3::scale(way, v3::dot(v3::sub(p, c), way))),
            ))
        };
        match *self.surface(g) {
            Surface::Plane { .. } => Ok(Laid::Flat {
                from: p,
                x: way,
                y: v3::cross(n, way),
                to: at,
                way: to_way,
            }),
            Surface::Cylinder {
                origin,
                axis,
                radius,
                ..
            } => {
                // Short edges say where they are, and little of which way.
                if v3::norm(v3::cross(axis, way)) > 1e-4 {
                    return fail(format!("the edge at {middle:.3?} is none to bend along"));
                }
                let way = v3::scale(axis, v3::dot(axis, way).signum());
                let hollow = self.body.faces()[g].flipped;
                // Round it, the way to the middle of the face is not the way
                // over the edge once it is bent far. The side of the edge its
                // own points are on nearby is.
                let near = self.beside(g, p, way, into, radius).unwrap_or(side);
                if near < 0.0 {
                    into = v3::scale(into, -1.0);
                    across = [-across[0], -across[1]];
                }
                let foot = v3::add(origin, v3::scale(axis, v3::dot(v3::sub(p, origin), axis)));
                let out = start(foot).ok_or_else(|| CadError("a bend has no radius".into()))?;
                let mut laid = Laid::Round {
                    axis: [foot, way],
                    out: v3::scale(out, radius),
                    on: v3::scale(into, radius),
                    to: at,
                    way: to_way,
                    across,
                    rate: 1.0,
                };
                let turn = |p: V3| {
                    let Laid::Round { axis, out, on, .. } = &laid else {
                        return 0.0;
                    };
                    laid.turn(v3::sub(p, axis[0]), *out, *on)
                };
                let mut angle: f64 = 0.0;
                let mut span = (f64::MAX, f64::MIN);
                for &e in &self.body.faces()[g].edges {
                    for p in self.run(e) {
                        angle = angle.max(turn(p));
                        let s = v3::dot(v3::sub(p, foot), way);
                        span = (span.0.min(s), span.1.max(s));
                    }
                }
                let inner = if hollow {
                    radius
                } else {
                    radius - self.thickness
                };
                if angle < 1e-6 || inner < -self.tolerance {
                    return fail(format!("there is no bend to make at {middle:.3?}"));
                }
                let bend = Bend {
                    angle,
                    radius: inner.max(0.0),
                    thickness: self.thickness,
                };
                let width = allowance(&bend);
                if !(width > 0.0 && width.is_finite()) {
                    return fail(format!(
                        "a bend at {middle:.3?} would take {width} of sheet"
                    ));
                }
                if let Laid::Round { rate, .. } = &mut laid {
                    *rate = width / angle;
                }
                let line = [span.0, span.1].map(|s| along(at, to_way, s, across, 0.5 * width));
                self.bends.push(BendLine {
                    line,
                    bend,
                    up: hollow,
                    width,
                });
                Ok(laid)
            }
            _ => fail(format!(
                "the face at {:.3?} is neither flat nor a round bend",
                self.middles[g]
            )),
        }
    }

    /// Which side of a line at `p` a round face is on: above 0 along `into`.
    /// Its points up to an eighth of a turn away say so, the furthest of those
    /// for being the least in doubt.
    fn beside(&self, g: usize, p: V3, way: V3, into: V3, radius: f64) -> Option<f64> {
        let mut best: Option<(f64, f64)> = None;
        for &e in &self.body.faces()[g].edges {
            for q in self.run(e) {
                let d = v3::sub(q, p);
                let off = v3::sub(d, v3::scale(way, v3::dot(d, way)));
                let far = v3::norm(off);
                if far <= 0.75 * radius && best.is_none_or(|n| far > n.0) {
                    best = Some((far, v3::dot(off, into)));
                }
            }
        }
        best.filter(|b| b.0 > 4.0 * self.tolerance).map(|b| b.1)
    }

    /// The edges where the laid faces end, put together.
    fn finish(self) -> Result<FlatSheet, CadError> {
        let forms = self.forms();
        let mut curves: Vec<FlatCurve> = Vec::new();
        let mut done: HashSet<usize> = HashSet::new();
        let mut faces: Vec<_> = self.laid.keys().copied().collect();
        faces.sort_unstable();
        for f in faces {
            let laid = &self.laid[&f];
            for &e in &self.body.faces()[f].edges {
                let inner = self.uses[e].len() > 1
                    && self.uses[e].iter().all(|g| self.laid.contains_key(g));
                let pressed = self.uses[e].iter().any(|g| self.is_formed(*g));
                if inner || pressed || !done.insert(e) {
                    continue;
                }
                curves.push(self.flat_curve(laid, &self.run(e)));
            }
        }
        let within = 1e-6 * self.size + 2.0 * self.tolerance;
        let mut outlines = Vec::new();
        while let Some(first) = curves.pop() {
            let mut ring = vec![first];
            while apart(ring[ring.len() - 1].to(), ring[0].from()) > within {
                let end = ring[ring.len() - 1].to();
                let next = (0..curves.len()).find_map(|i| {
                    let c = &curves[i];
                    if apart(c.from(), end) <= within {
                        Some((i, false))
                    } else {
                        (apart(c.to(), end) <= within).then_some((i, true))
                    }
                });
                let Some((i, turned)) = next else {
                    return fail(format!("the flat outline is open at {end:.3?}"));
                };
                let c = curves.swap_remove(i);
                ring.push(if turned { c.turned() } else { c });
            }
            outlines.push(joined(ring, within));
        }
        // The outside is the largest.
        let area = |o: &Vec<FlatCurve>| 0.5 * o.iter().map(FlatCurve::twice_area).sum::<f64>();
        outlines.sort_by(|a, b| area(b).abs().total_cmp(&area(a).abs()));
        for (i, o) in outlines.iter_mut().enumerate() {
            if (area(o) > 0.0) != (i == 0) {
                o.reverse();
                let all = std::mem::take(o);
                *o = all.into_iter().map(FlatCurve::turned).collect();
            }
        }
        if let Some(p) = lapped(&outlines, self.tolerance, within) {
            return fail(format!("flat, the sheet laps over itself at {p:.3?}"));
        }
        let total = outlines.iter().map(area).sum();
        let mut low = [f64::MAX; 2];
        for p in outlines
            .iter()
            .flatten()
            .flat_map(|c| c.points(self.tolerance))
        {
            low = [low[0].min(p[0]), low[1].min(p[1])];
        }
        let by = low.map(|c| -c);
        let go = |p: V2| [p[0] + by[0], p[1] + by[1]];
        let move_all = |o: Vec<FlatCurve>| o.into_iter().map(|c| c.moved(by)).collect();
        let mut bends: Vec<BendLine> = Vec::new();
        for mut b in self.bends {
            b.line = b.line.map(go);
            // One bend in pieces, on either side of a hole, is one yet.
            let one = bends.iter_mut().find(|c| {
                let l = apart(c.line[0], c.line[1]).max(1e-300);
                let way = [
                    (c.line[1][0] - c.line[0][0]) / l,
                    (c.line[1][1] - c.line[0][1]) / l,
                ];
                let off = |p: V2| {
                    let d = [p[0] - c.line[0][0], p[1] - c.line[0][1]];
                    (way[0] * d[1] - way[1] * d[0]).abs()
                };
                c.up == b.up
                    && (c.bend.angle - b.bend.angle).abs() < 1e-6
                    && (c.bend.radius - b.bend.radius).abs() < within
                    && b.line.iter().all(|p| off(*p) < within)
            });
            match one {
                Some(c) => {
                    let ends = [c.line[0], c.line[1], b.line[0], b.line[1]];
                    let mut widest = (0.0, c.line);
                    for p in ends {
                        for q in ends {
                            if apart(p, q) > widest.0 {
                                widest = (apart(p, q), [p, q]);
                            }
                        }
                    }
                    c.line = widest.1;
                }
                None => bends.push(b),
            }
        }
        Ok(FlatSheet {
            outlines: outlines.into_iter().map(move_all).collect(),
            bends,
            forms: forms
                .into_iter()
                .map(|mut f| {
                    f.outline = f.outline.into_iter().map(|c| c.moved(by)).collect();
                    f
                })
                .collect(),
            thickness: self.thickness,
            area: total,
        })
    }

    fn flat_curve(&self, laid: &Laid, run: &[V3]) -> FlatCurve {
        let p: Vec<V2> = run.iter().map(|p| laid.place(*p)).collect();
        let (a, b) = (p[0], p[p.len() - 1]);
        let l = apart(a, b);
        let fine = 1e-7 * self.size;
        let off =
            |q: &V2| ((b[0] - a[0]) * (q[1] - a[1]) - (b[1] - a[1]) * (q[0] - a[0])).abs() / l;
        if l > fine && p.iter().all(|q| off(q) <= fine) {
            return FlatCurve::Line([a, b]);
        }
        if let Laid::Flat { .. } = laid
            && let Some((c, _, radius)) = circle_of(run, 1e-6 * self.size)
        {
            let center = laid.place(c);
            let angle = |p: V2| (p[1] - center[1]).atan2(p[0] - center[0]);
            let start = angle(a);
            // As far as it goes by its points, which are close enough not to
            // skip half a turn.
            let sweep = p.windows(2).map(|w| {
                let d = angle(w[1]) - angle(w[0]);
                d - TAU * (d / TAU).round()
            });
            let sweep: f64 = sweep.sum();
            return FlatCurve::Arc {
                center,
                radius,
                start,
                sweep,
            };
        }
        FlatCurve::Path(p)
    }
}

/// A ring with lines that run on into each other made one.
fn joined(ring: Vec<FlatCurve>, within: f64) -> Vec<FlatCurve> {
    let mut out: Vec<FlatCurve> = Vec::new();
    let one = |a: &FlatCurve, b: &FlatCurve| -> Option<FlatCurve> {
        let (FlatCurve::Line([p, q]), FlatCurve::Line([_, r])) = (a, b) else {
            return None;
        };
        let l = apart(*p, *r);
        let off =
            ((r[0] - p[0]) * (q[1] - p[1]) - (r[1] - p[1]) * (q[0] - p[0])).abs() / l.max(1e-300);
        let on = (r[0] - q[0]) * (q[0] - p[0]) + (r[1] - q[1]) * (q[1] - p[1]) > 0.0;
        (off <= within && on).then_some(FlatCurve::Line([*p, *r]))
    };
    for c in ring {
        match out.last().and_then(|l| one(l, &c)) {
            Some(j) => *out.last_mut().unwrap() = j,
            None => out.push(c),
        }
    }
    while out.len() > 2
        && let Some(j) = one(&out[out.len() - 1], &out[0])
    {
        out.pop();
        out[0] = j;
    }
    out
}

/// Where outlines cross each other or themselves, or one is not within the
/// first.
fn lapped(outlines: &[Vec<FlatCurve>], tolerance: f64, within: f64) -> Option<V2> {
    let mut steps: Vec<([V2; 2], usize, usize, usize)> = Vec::new();
    for (k, o) in outlines.iter().enumerate() {
        let mut p: Vec<V2> = Vec::new();
        for c in o {
            let mut c = c.points(tolerance);
            c.pop();
            p.extend(c);
        }
        let n = p.len();
        steps.extend((0..n).map(|i| ([p[i], p[(i + 1) % n]], k, i, n)));
    }
    let low = |s: &[V2; 2], k: usize| s[0][k].min(s[1][k]);
    let high = |s: &[V2; 2], k: usize| s[0][k].max(s[1][k]);
    steps.sort_by(|a, b| low(&a.0, 0).total_cmp(&low(&b.0, 0)));
    let side = |s: &[V2; 2], p: V2| {
        let d = [s[1][0] - s[0][0], s[1][1] - s[0][1]];
        (d[0] * (p[1] - s[0][1]) - d[1] * (p[0] - s[0][0])) / d[0].hypot(d[1]).max(1e-300)
    };
    for (i, (s, k, a, n)) in steps.iter().enumerate() {
        for (t, m, b, _) in &steps[i + 1..] {
            if low(t, 0) > high(s, 0) {
                break;
            }
            let beside = k == m && ((a + 1) % n == *b || (b + 1) % n == *a);
            if beside || low(t, 1) > high(s, 1) || low(s, 1) > high(t, 1) {
                continue;
            }
            let (p, q) = (side(s, t[0]), side(s, t[1]));
            let (u, v) = (side(t, s[0]), side(t, s[1]));
            // Ends that only touch do not cross.
            let through = |a: f64, b: f64| a.min(b) < -within && a.max(b) > within;
            if through(p, q) && through(u, v) {
                return Some(t[0]);
            }
        }
    }
    let ring = |k: usize| steps.iter().filter(move |s| s.1 == k).map(|s| s.0);
    (1..outlines.len()).find_map(|k| {
        let p = outlines[k][0].from();
        let crossed = ring(0).filter(|s| {
            (s[0][1] > p[1]) != (s[1][1] > p[1])
                && p[0] < s[0][0] + (p[1] - s[0][1]) / (s[1][1] - s[0][1]) * (s[1][0] - s[0][0])
        });
        (crossed.count() % 2 == 0).then_some(p)
    })
}
