//! Shapes a punch presses out of a sheet: dimples, beads and louvres.

use super::build::{extrude, Built, Frame};
use super::history::{FaceName, FacePart, FeatureId, Part};
use super::profile::{Profile, SegmentShape};
use super::repeat::Rigid;
use super::sketch::CurveId;
use super::CadError;
use crate::nurbs::{v3, V3};

fn fail<T>(m: impl Into<String>) -> Result<T, CadError> {
    Err(CadError(m.into()))
}

/// What to add to a sheet and then to take away from it.
pub(super) struct Formed {
    pub out: Part,
    pub hollows: Vec<Part>,
}

/// How thick the sheet is under each point, all the same.
fn thickness(part: &Part, points: &[V3], up: V3, tolerance: f64) -> Result<f64, CadError> {
    let tris = part.body.solid_triangles(tolerance);
    let mut thick: Option<f64> = None;
    for p in points {
        // What is under it, with which way each looks.
        let mut met: Vec<(f64, bool)> = Vec::new();
        for [a, b, c] in &tris {
            let n = v3::cross(v3::sub(*b, *a), v3::sub(*c, *a));
            let d = v3::dot(n, up);
            if d.abs() <= 1e-9 * v3::norm(n) {
                continue;
            }
            let t = v3::dot(n, v3::sub(*a, *p)) / d;
            let q = v3::add(*p, v3::scale(up, t));
            let within = [(a, b), (b, c), (c, a)]
                .iter()
                .all(|(a, b)| v3::dot(v3::cross(v3::sub(**b, **a), v3::sub(q, **a)), n) >= 0.0);
            if within && t <= tolerance {
                met.push((-t, d > 0.0));
            }
        }
        let top = met.iter().any(|m| m.0.abs() <= tolerance && m.1);
        let under = met
            .iter()
            .filter(|m| m.0 > tolerance)
            .min_by(|a, b| a.0.total_cmp(&b.0));
        let (true, Some(&(deep, false))) = (top, under) else {
            return fail(format!(
                "the shape to form is not all on the face of a sheet: not at {p:.3?}"
            ));
        };
        match thick {
            Some(t) if (t - deep).abs() > 2.0 * tolerance => {
                return fail(format!(
                    "the sheet to form is {t:.4} thick in one place and {deep:.4} in another"
                ));
            }
            _ => thick = Some(deep),
        }
    }
    thick.ok_or_else(|| CadError("there is nothing to form".into()))
}

/// Presses an outline out of a sheet by `height`, above its plane or, below
/// 0, under it, the walls leaning by `draft` and as thick as the sheet. Sides
/// on the straight curves `open` are left open.
#[allow(clippy::too_many_arguments)]
pub(super) fn form(
    part: &Part,
    profile: &Profile,
    frame: &Frame,
    height: f64,
    draft: f64,
    open: &[CurveId],
    id: FeatureId,
    tolerance: f64,
) -> Result<Formed, CadError> {
    if !(height.abs() > tolerance && height.is_finite()) {
        return fail("a formed shape needs a height");
    }
    if !(0.01..1.55).contains(&draft) {
        return fail("the walls of a formed shape lean by more than 0 and less than a right angle");
    }
    if !profile.holes.is_empty() {
        return fail("a formed shape has one outline");
    }
    let up = frame.normal();
    let edge = profile.outer.iter().flat_map(|s| {
        [0.0, 0.25, 0.5, 0.75]
            .map(|t| s.shape.at(t))
            .map(|p| frame.point(p))
    });
    let t = thickness(part, &edge.collect::<Vec<_>>(), up, tolerance)?;
    let d = height.signum();
    let tall = height.abs();
    // From the side of the sheet it is pressed out of, leaning in from there.
    let base = if d > 0.0 { *frame } else { frame.offset(-t) };
    let out = extrude(profile, &base, 0.0, height, d * draft, tolerance)?;
    let named = |b: Built, inside: bool| {
        let name = |s: &super::FaceSource| FaceName {
            feature: id,
            part: FacePart::Formed {
                curve: match *s {
                    super::FaceSource::Side { curve, .. } => Some(curve),
                    _ => None,
                },
                inside,
            },
        };
        Part {
            names: b.faces.iter().map(name).collect(),
            body: b.body,
            threads: Vec::new(),
        }
    };
    // The same walls so much further in that they are `t` thick.
    let down = t / draft.sin();
    let hollow = |from: f64| {
        let foot = base.offset(-d * down);
        let (from, to) = (d * (down + from), d * (down + tall - t));
        extrude(profile, &foot, from, to, d * draft, tolerance)
            .map_err(|e| CadError(format!("the formed shape has no room inside: {}", e.0)))
    };
    let first = named(hollow(-t)?, true);
    let mut hollows = vec![first];
    for c in open {
        let side = profile.outer.iter().find(|s| s.curve == *c);
        let Some(SegmentShape::Line { from, to }) = side.map(|s| s.shape) else {
            return fail(format!(
                "the side {} to leave open is not a straight one",
                c.0
            ));
        };
        if tall <= t + tolerance {
            return fail("a shape no higher than the sheet is thick does not open");
        }
        let run = [to[0] - from[0], to[1] - from[1]];
        let l = run[0].hypot(run[1]);
        // The outline goes anticlockwise.
        let out = [run[1] / l, -run[0] / l];
        let across = |p: [f64; 2]| p[0] * out[0] + p[1] * out[1];
        let points = profile.outer.iter().flat_map(|s| {
            let n = 16;
            (0..n).map(move |i| s.shape.at(f64::from(i) / f64::from(n)))
        });
        let (lo, hi) = points.fold((f64::MAX, f64::MIN), |r, p| {
            (r.0.min(across(p)), r.1.max(across(p)))
        });
        // The wall leans as the hollow does: as far as it is thick there.
        let by = t / draft.cos();
        if by > 0.9 * (hi - lo - 2.0 * (tall * draft.tan() + by)) {
            return fail("the formed shape is too narrow for its height to be left open");
        }
        let move_by = v3::sub(
            base.point([out[0] * by, out[1] * by]),
            base.point([0.0, 0.0]),
        );
        let mut mouth = named(hollow(0.0)?, true);
        mouth.body = Rigid::to([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], move_by)
            .body(&mouth.body)?;
        hollows.push(mouth);
    }
    Ok(Formed {
        out: named(out, false),
        hollows,
    })
}

impl FaceName {
    /// It is of a shape pressed out of a sheet, a copy of one, or a round on
    /// one.
    pub(super) fn is_formed(&self) -> bool {
        match &self.part {
            FacePart::Formed { .. } => true,
            FacePart::Copy { of, .. } | FacePart::Inside(of) => of.is_formed(),
            FacePart::Between(a, b) => a.is_formed() || b.is_formed(),
            _ => false,
        }
    }
}
