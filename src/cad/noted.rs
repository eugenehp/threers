//! Notes as they stand in space: lines and filled outlines on a plane.

use super::build::Frame;
use super::dimension::DimensionStyle;
use super::sheet::{width, Drawing, LineKind, Sheet};
use super::tolerance::Tolerance;
use super::CadError;
use crate::brep::Body;
use crate::nurbs::{v3, V3};

type V2 = [f64; 2];

/// What a note is drawn with: lines, and areas that are filled.
///
/// Letters are areas, each with the rings of its outline: a ring inside
/// another is a hole.
///
/// ```
/// use threers::cad::{Characteristic, DimensionStyle, Frame, Strokes, Tolerance};
///
/// // A frame 2 high that stands on the plane of x and z, with an arrow down
/// // to a point of the part.
/// let flat = Tolerance::new(Characteristic::Flatness, 0.05);
/// let plane = Frame { origin: [0.0, 0.0, 10.0], ..Frame::XZ };
/// let to = Some([0.0, 0.0, 4.0]);
/// let drawn = Strokes::frame(&flat, &plane, to, 2.0, &DimensionStyle::default())?;
/// assert!(drawn.lines.len() > 2 && !drawn.filled.is_empty());
/// # Ok::<(), threers::cad::CadError>(())
/// ```
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Strokes {
    pub lines: Vec<Vec<V3>>,
    pub filled: Vec<Vec<Vec<V3>>>,
}

fn sheet(height: f64, style: &DimensionStyle) -> Result<Sheet, CadError> {
    if !(height > 0.0 && height.is_finite()) {
        return Err(CadError(format!("letters cannot be {height} high")));
    }
    let mut s = Sheet::new([0.0, 0.0]);
    s.lettering = height;
    s.style = DimensionStyle {
        size: 1.5 * height,
        ..style.clone()
    };
    Ok(s)
}

/// Where a point is on a plane, by its foot there.
fn on(plane: &Frame, p: V3) -> V2 {
    let d = v3::sub(p, plane.origin);
    [v3::dot(d, plane.x), v3::dot(d, plane.y)]
}

fn toward(a: V2, b: V2) -> Option<V2> {
    let l = (b[0] - a[0]).hypot(b[1] - a[1]);
    (l > 1e-12).then(|| [(b[0] - a[0]) / l, (b[1] - a[1]) / l])
}

impl Strokes {
    /// A tolerance frame as high as two `height`s, the middle of its near end
    /// at the plane's origin, and an arrow from there to the foot of `to` on
    /// the plane.
    pub fn frame(
        tolerance: &Tolerance,
        plane: &Frame,
        to: Option<V3>,
        height: f64,
        style: &DimensionStyle,
    ) -> Result<Strokes, CadError> {
        let sheet = sheet(height, style)?;
        let mut d = Drawing::default();
        let to = to.map(|p| on(plane, p));
        // Away from what it points at.
        let left = to.is_some_and(|q| q[0] > 0.0);
        tolerance
            .draw([0.0, 0.0], left, &sheet, &mut d)
            .map_err(CadError)?;
        if let Some(q) = to {
            lead(&mut d, [0.0, 0.0], q, sheet.style.size);
        }
        Ok(lift(&d, plane))
    }

    /// A datum's letter in its box, around the plane's origin, and its
    /// triangle on the foot of `to`.
    pub fn datum(
        name: &str,
        plane: &Frame,
        to: Option<V3>,
        height: f64,
    ) -> Result<Strokes, CadError> {
        let h = sheet(height, &DimensionStyle::default())?.lettering;
        if name.is_empty() {
            return Err(CadError("a datum has no name".into()));
        }
        let mut d = Drawing::default();
        let half = [h.max(0.5 * width(name, h) + 0.4 * h), h];
        d.boxed([-half[0], -h], [2.0 * half[0], 2.0 * h]);
        d.text([0.0, -0.36 * h], h, 0.0, name.into(), LineKind::Dimension);
        if let Some(q) = to.map(|p| on(plane, p))
            && let Some(u) = toward(q, [0.0, 0.0])
        {
            let e = [-u[1], u[0]];
            let tip = [q[0] + 0.9 * h * u[0], q[1] + 0.9 * h * u[1]];
            let side = |s: f64| [q[0] + s * 0.55 * h * e[0], q[1] + s * 0.55 * h * e[1]];
            d.arrows.push([tip, side(1.0), side(-1.0)]);
            // Its line stops at the box.
            let reach = [0, 1].map(|k| half[k] / u[k].abs().max(1e-12));
            let reach = reach[0].min(reach[1]);
            let stop = [-reach * u[0], -reach * u[1]];
            if (stop[0] - tip[0]) * u[0] + (stop[1] - tip[1]) * u[1] > 0.0 {
                d.stroke(vec![tip, stop]);
            }
        }
        Ok(lift(&d, plane))
    }

    /// Words on a line, the middle of it at the plane's origin, and an arrow
    /// from the line's nearer end to the foot of `to`.
    pub fn text(
        text: &str,
        plane: &Frame,
        to: Option<V3>,
        height: f64,
    ) -> Result<Strokes, CadError> {
        let sheet = sheet(height, &DimensionStyle::default())?;
        let h = height;
        let mut d = Drawing::default();
        d.text([0.0, 0.0], h, 0.0, text.into(), LineKind::Dimension);
        if let Some(q) = to.map(|p| on(plane, p)) {
            let half = 0.5 * wide(text, h) + 0.3 * h;
            let y = -0.4 * h;
            d.stroke(vec![[-half, y], [half, y]]);
            let from = [if q[0] > 0.0 { half } else { -half }, y];
            lead(&mut d, from, q, sheet.style.size);
        }
        Ok(lift(&d, plane))
    }

    /// The length of its lines and of the rings of what is filled.
    pub fn length(&self) -> f64 {
        let along = |p: &Vec<V3>, closed: bool| {
            let open: f64 = p.windows(2).map(|w| v3::norm(v3::sub(w[1], w[0]))).sum();
            match (closed, p.first(), p.last()) {
                (true, Some(a), Some(b)) => open + v3::norm(v3::sub(*b, *a)),
                _ => open,
            }
        };
        let lines: f64 = self.lines.iter().map(|l| along(l, false)).sum();
        let rings = self.filled.iter().flatten();
        lines + rings.map(|r| along(r, true)).sum::<f64>()
    }

    /// The least and the most of its points, or `None` if it has none.
    pub fn bounds(&self) -> Option<[V3; 2]> {
        let all = self.lines.iter().chain(self.filled.iter().flatten());
        let mut all = all.flatten();
        let first = *all.next()?;
        Some(all.fold([first, first], |[lo, hi], p| {
            [
                [0, 1, 2].map(|k| lo[k].min(p[k])),
                [0, 1, 2].map(|k| hi[k].max(p[k])),
            ]
        }))
    }
}

/// For each face of a solid, a point in the middle of it and the way it faces
/// there: `None` for a face that no triangle was made of.
pub(crate) fn spots(body: &Body) -> Vec<Option<(V3, V3)>> {
    let size = body.vertices().iter().flatten();
    let size = size.fold(0.0f64, |a, c| a.max(c.abs()));
    let (mesh, _, of) = body.tessellate_faces((1e-3 * size).max(1e-9));
    let all = super::snap::triangles(&mesh, &crate::math::Matrix4::identity());
    let n = body.faces().len();
    // The middle of each face's triangles, by their areas.
    let mut sum = vec![([0.0; 3], 0.0); n];
    let mid = |t: &[V3; 3]| v3::scale(v3::add(v3::add(t[0], t[1]), t[2]), 1.0 / 3.0);
    let normal = |t: &[V3; 3]| v3::cross(v3::sub(t[1], t[0]), v3::sub(t[2], t[0]));
    for (t, i) in &all {
        let Some(s) = of.get(*i).and_then(|f| sum.get_mut(*f as usize)) else {
            continue;
        };
        let area = 0.5 * v3::norm(normal(t));
        s.0 = v3::add(s.0, v3::scale(mid(t), area));
        s.1 += area;
    }
    // And the triangle nearest to it, which is on the face.
    let mut out: Vec<Option<(V3, V3, f64)>> = vec![None; n];
    for (t, i) in &all {
        let Some(f) = of.get(*i).map(|f| *f as usize).filter(|f| *f < n) else {
            continue;
        };
        let Some(way) = v3::normalize(normal(t)) else {
            continue;
        };
        if sum[f].1 <= 0.0 {
            continue;
        }
        let far = v3::norm(v3::sub(mid(t), v3::scale(sum[f].0, 1.0 / sum[f].1)));
        if out[f].is_none_or(|o| far < o.2) {
            out[f] = Some((mid(t), way, far));
        }
    }
    out.into_iter().map(|o| o.map(|o| (o.0, o.1))).collect()
}

/// A line from one point to another with an arrowhead there.
fn lead(d: &mut Drawing, from: V2, to: V2, size: f64) {
    let Some(u) = toward(from, to) else { return };
    let far = (to[0] - from[0]).hypot(to[1] - from[1]);
    let size = size.min(0.5 * far);
    d.arrow(to, u, size);
    d.stroke(vec![from, [to[0] - u[0] * size, to[1] - u[1] * size]]);
}

/// How wide the letters of a text are, their capitals `height` high.
fn wide(text: &str, height: f64) -> f64 {
    let font = crate::exporters::fonts::bundled();
    let font = &font.ttf;
    let k = EM * height / font.units_per_em.max(1) as f64;
    let each = text.chars().filter_map(|c| font.glyph_id(c));
    each.map(|g| font.advance(g) as f64 * k).sum()
}

/// An em in heights of a capital.
const EM: f64 = 1.37;

fn lift(d: &Drawing, plane: &Frame) -> Strokes {
    let up = |p: V2| {
        let along = v3::add(v3::scale(plane.x, p[0]), v3::scale(plane.y, p[1]));
        v3::add(plane.origin, along)
    };
    let mut out = Strokes::default();
    for l in &d.lines {
        out.lines.push(l.points.iter().map(|p| up(*p)).collect());
    }
    for a in &d.arrows {
        out.filled.push(vec![a.iter().map(|p| up(*p)).collect()]);
    }
    let font = crate::exporters::fonts::bundled();
    let font = &font.ttf;
    for t in &d.texts {
        let k = EM * t.height / font.units_per_em.max(1) as f64;
        // No wider than the room that was left for it.
        let room = width(&t.text, t.height) + 0.6 * t.height;
        let whole = wide(&t.text, t.height);
        let squeeze = if whole > room { room / whole } else { 1.0 };
        let (sin, cos) = t.angle.sin_cos();
        let mut pen = -0.5 * whole * squeeze;
        for c in t.text.chars() {
            let known = font.cmap.contains_key(&(c as u32));
            let Some(g) = font.glyph_id(c) else { continue };
            let step = font.advance(g) as f64 * k * squeeze;
            let place = |x: f64, y: f64| {
                let q = [pen + x * squeeze, y];
                up([
                    t.at[0] + q[0] * cos - q[1] * sin,
                    t.at[1] + q[0] * sin + q[1] * cos,
                ])
            };
            if c == '⌀' && !known {
                // A ring with a stroke through it.
                let (r, m) = (0.36 * t.height, 0.5 * step / squeeze);
                let ring = (0..=24).map(|i| {
                    let a = i as f64 * std::f64::consts::TAU / 24.0;
                    place(m + r * a.cos(), 0.5 * t.height + r * a.sin())
                });
                out.lines.push(ring.collect());
                let end = |s: f64| place(m + s * 0.8 * r, (0.5 + s * 0.62) * t.height);
                out.lines.push(vec![end(-1.0), end(1.0)]);
                pen += step;
                continue;
            }
            let mut rings: Vec<Vec<V3>> = Vec::new();
            for (new, a, b, c) in font.outline_segments(g) {
                let p = |v: crate::math::Vector2| [v.x as f64 * k, v.y as f64 * k];
                let (a, c) = (p(a), p(c));
                if new || rings.is_empty() {
                    rings.push(vec![place(a[0], a[1])]);
                }
                let Some(ring) = rings.last_mut() else {
                    continue;
                };
                match b.map(p) {
                    None => ring.push(place(c[0], c[1])),
                    Some(b) => {
                        for i in 1..=4 {
                            let s = i as f64 / 4.0;
                            let at = |k: usize| {
                                (1.0 - s) * (1.0 - s) * a[k]
                                    + 2.0 * s * (1.0 - s) * b[k]
                                    + s * s * c[k]
                            };
                            ring.push(place(at(0), at(1)));
                        }
                    }
                }
            }
            for r in &mut rings {
                // Each ends where it began, which is not said twice.
                if r.len() > 1 && r.first() == r.last() {
                    r.pop();
                }
            }
            rings.retain(|r| r.len() > 2);
            if !rings.is_empty() {
                out.filled.push(rings);
            }
            pen += step;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cad::{Characteristic, Condition};

    #[test]
    fn a_frame_stands_on_its_plane() {
        let t = Tolerance::new(Characteristic::Position, 0.1)
            .around()
            .at(Condition::Most)
            .datum("A")
            .datum("B");
        let plane = Frame {
            origin: [1.0, 2.0, 3.0],
            ..Frame::XZ
        };
        let style = DimensionStyle::default();
        let to = [1.0, 2.0, -4.0];
        let s = Strokes::frame(&t, &plane, Some(to), 2.0, &style).unwrap();
        let [lo, hi] = s.bounds().unwrap();
        // All of it at the plane's y, four high, and down to what it is about.
        assert!(lo[1] == 2.0 && hi[1] == 2.0);
        assert!((hi[2] - 5.0).abs() < 1e-9 && (lo[2] + 4.0).abs() < 1e-9);
        assert!((lo[0] - 1.0).abs() < 0.6 && hi[0] > 9.0 && hi[0] < 30.0);
        // Its sign, "0.1", M, A and B, the diameter sign and an arrowhead.
        assert!(s.filled.len() >= 7, "{}", s.filled.len());
        let zero = s.filled.iter().filter(|a| a.len() == 2).count();
        assert!(zero >= 2, "letters with a hole: {zero}");
        // To the right of what it is about, it ends there.
        let s = Strokes::frame(&t, &plane, Some([3.0, 2.0, -4.0]), 2.0, &style).unwrap();
        let [lo, hi] = s.bounds().unwrap();
        assert!((hi[0] - 3.0).abs() < 0.6 && lo[0] < -5.0);
        assert!(Strokes::frame(&t, &plane, None, 0.0, &style).is_err());
        let bad = Tolerance::new(Characteristic::Flatness, 0.1).datum("A");
        assert!(Strokes::frame(&bad, &plane, None, 2.0, &style).is_err());
    }

    #[test]
    fn a_datum_and_words_are_drawn() {
        let plane = Frame::XY;
        let d = Strokes::datum("A", &plane, Some([0.0, -10.0, 0.0]), 2.0).unwrap();
        // A box, a line, a triangle and a letter with a hole.
        assert_eq!((d.lines.len(), d.filled.len()), (2, 2));
        let [lo, hi] = d.bounds().unwrap();
        assert!((lo[1] + 10.0).abs() < 1e-9 && (hi[1] - 2.0).abs() < 1e-9);
        assert!(Strokes::datum("", &plane, None, 2.0).is_err());
        let w = Strokes::text("R6 ±0.1", &plane, Some([20.0, -5.0, 0.0]), 2.0).unwrap();
        assert_eq!(w.filled.len(), 7);
        let [lo, hi] = w.bounds().unwrap();
        assert!(lo[0] < -4.0 && lo[0] > -9.0 && (hi[0] - 20.0).abs() < 1e-9);
        // Capitals are as high as was asked.
        // After the arrowhead, its first letter.
        let r = &w.filled[1];
        let top = r.iter().flatten().map(|p| p[1]).fold(f64::MIN, f64::max);
        assert!((top - 2.0).abs() < 0.1, "{top}");
        assert!(w.length() > 40.0);
    }
}
