//! Ribs: a line thickened as far as the solid.

use super::build::{extrude, Built, Frame};
use super::history::{FaceName, FacePart, FeatureId, Part};
use super::profile::{Profile, Segment, SegmentShape};
use super::reshape::size_of;
use super::sketch::CurveId;
use super::CadError;
use crate::brep::Body;
use crate::nurbs::{v3, V3};

fn fail<T>(m: impl Into<String>) -> Result<T, CadError> {
    Err(CadError(m.into()))
}

/// The sides that are only there to close the slab, far away.
const FAR: u64 = u64::MAX - 8;

/// The line run on both ways and closed far off on one side, as a slab.
pub(super) fn slab(
    part: &Part,
    line: &[Segment],
    frame: &Frame,
    thickness: f64,
    flipped: bool,
    tolerance: f64,
) -> Result<Built, CadError> {
    if !(thickness > tolerance && thickness.is_finite()) {
        return fail("a rib needs a thickness");
    }
    if line.is_empty() {
        return fail("the sketch has no line for a rib");
    }
    let mut line = line.to_vec();
    if flipped {
        line.reverse();
        line.iter_mut().for_each(|s| s.shape = s.shape.reversed());
    }
    let way = |s: &SegmentShape, t: f64| {
        let e = 1e-4;
        let (a, b) = (s.at(t - e * t), s.at(t + e * (1.0 - t)));
        let d = [b[0] - a[0], b[1] - a[1]];
        let l = d[0].hypot(d[1]);
        [d[0] / l, d[1] / l]
    };
    let (s, e) = (line[0].shape, line[line.len() - 1].shape);
    let (p, q) = (s.at(0.0), e.at(1.0));
    let (u, v) = (way(&s, 0.0), way(&e, 1.0));
    let chord = [q[0] - p[0], q[1] - p[1]];
    let long = chord[0].hypot(chord[1]);
    if long < tolerance {
        return fail("a rib's line is open");
    }
    // Further than anything there is.
    let off = (part.body.vertices().iter()).map(|&x| v3::dist(x, frame.point(p)));
    let far = 2.0 * (off.fold(0.0, f64::max) + long + size_of(part.body.vertices()));
    let left = [-chord[1] / long * far, chord[0] / long * far];
    let a = [p[0] - u[0] * far, p[1] - u[1] * far];
    let b = [q[0] + v[0] * far, q[1] + v[1] * far];
    let (c, d) = (
        [b[0] + left[0], b[1] + left[1]],
        [a[0] + left[0], a[1] + left[1]],
    );
    let run = |from, to, curve| Segment {
        curve: CurveId(curve),
        shape: SegmentShape::Line { from, to },
    };
    // A straight end runs on as one side.
    let mut outline = Vec::new();
    match line[0].shape {
        SegmentShape::Line { to, .. } => line[0].shape = SegmentShape::Line { from: a, to },
        _ => outline.push(run(a, p, line[0].curve.0)),
    }
    let n = line.len() - 1;
    let on = match line[n].shape {
        SegmentShape::Line { from, .. } => {
            line[n].shape = SegmentShape::Line { from, to: b };
            None
        }
        _ => Some(run(q, b, line[n].curve.0)),
    };
    outline.extend(line);
    outline.extend(on);
    outline.extend([run(b, c, FAR), run(c, d, FAR + 1), run(d, a, FAR + 2)]);
    let profile = Profile {
        outer: outline,
        holes: Vec::new(),
    };
    let outlines = [super::profile::sample(&profile.outer)];
    super::profile::check_crossings(&outlines)
        .map_err(|_| CadError("the line turns too far to run on to the solid".into()))?;
    extrude(
        &profile,
        frame,
        -0.5 * thickness,
        0.5 * thickness,
        0.0,
        tolerance,
    )
}

/// The pieces that have the line on them and nothing far away.
pub(super) fn closed_off(
    left: &Part,
    id: FeatureId,
    tolerance: f64,
) -> Result<Vec<Part>, CadError> {
    let curve = |n: &FaceName| match n.part {
        FacePart::Side { curve, .. } if n.feature == id => Some(curve.0),
        _ => None,
    };
    let kept: Vec<Part> = pieces(left, tolerance)
        .into_iter()
        .filter(|p| {
            p.names.iter().any(|n| curve(n).is_some_and(|c| c < FAR))
                && !p.names.iter().any(|n| curve(n).is_some_and(|c| c >= FAR))
        })
        .collect();
    if kept.is_empty() {
        return fail("the solid does not close the rib off on that side of its line");
    }
    Ok(kept)
}

/// A mesh's signed volume.
pub(super) fn volume(tris: &[[V3; 3]]) -> f64 {
    let Some(about) = tris.first().map(|t| t[0]) else {
        return 0.0;
    };
    let of = |t: &[V3; 3]| {
        let [a, b, c] = t.map(|p| v3::sub(p, about));
        v3::dot(a, v3::cross(b, c)) / 6.0
    };
    tris.iter().map(of).sum()
}

/// The solids that a body is made of, each with the hollows in it.
pub(super) fn pieces(part: &Part, tolerance: f64) -> Vec<Part> {
    let shells = part.body.shells();
    if shells.len() < 2 {
        return vec![part.clone()];
    }
    let only = |faces: &[usize]| -> (Body, Vec<FaceName>) {
        let rest: Vec<usize> = (0..part.names.len())
            .filter(|f| !faces.contains(f))
            .collect();
        let names = (0..part.names.len()).filter(|f| faces.contains(f));
        (
            part.body.without(&rest),
            names.map(|f| part.names[f].clone()).collect(),
        )
    };
    let size = size_of(part.body.vertices());
    let meshes: Vec<Vec<[V3; 3]>> = shells
        .iter()
        .map(|s| only(&s.faces).0.solid_triangles(tolerance.max(1e-3 * size)))
        .collect();
    let volumes: Vec<f64> = meshes.iter().map(|m| volume(m)).collect();
    // A hollow is in the smallest solid round it.
    let mut groups: Vec<Vec<usize>> = shells.iter().map(|s| s.faces.clone()).collect();
    for i in (0..shells.len()).filter(|&i| volumes[i] < 0.0) {
        let p = part.body.edges()[part.body.faces()[shells[i].faces[0]]
            .edges
            .first()
            .copied()
            .unwrap_or(0)]
        .vertices[0];
        let p = part.body.vertices()[p];
        let round = (0..shells.len())
            .filter(|&j| {
                volumes[j] > -volumes[i] && crate::brep::boolean::point_in_mesh(&meshes[j], p)
            })
            .min_by(|&a, &b| volumes[a].total_cmp(&volumes[b]));
        if let Some(j) = round {
            let faces = std::mem::take(&mut groups[i]);
            groups[j].extend(faces);
        }
    }
    groups
        .iter()
        .filter(|g| !g.is_empty())
        .map(|g| {
            let (body, names) = only(g);
            let threads = part.threads.iter().filter(|t| names.contains(&t.face));
            Part {
                threads: threads.cloned().collect(),
                body,
                names,
            }
        })
        .collect()
}
