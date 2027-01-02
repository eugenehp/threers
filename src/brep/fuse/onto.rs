//! Curves put onto a body: projected along a way, or pulled to the nearest
//! place.

use super::*;
use crate::nurbs::{approximate_within, NurbsCurve};

/// Why a curve could not be put onto a body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OntoError(pub String);

impl std::fmt::Display for OntoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for OntoError {}

/// A stretch of a curve on one face of a body.
#[derive(Debug, Clone)]
pub struct OnFace {
    pub face: usize,
    pub curve: NurbsCurve,
    /// The stretch of the first curve that it comes from, in its parameters.
    pub from: (f64, f64),
}

/// Which of the places that a projected curve goes through a body at are kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Through {
    /// The first that it comes to.
    #[default]
    First,
    /// All, on the near side and the far one.
    All,
}

#[derive(Debug, Clone, Copy)]
struct Hit {
    face: usize,
    at: V3,
    uv: (f64, f64),
    /// How far along the way, or how far off.
    far: f64,
    /// Whether it goes in there.
    into: bool,
}

/// How a place on the curve gets to the body.
enum Way {
    Along(V3),
    Nearest,
}

struct Target<'a> {
    patches: Vec<Patch>,
    edges: Vec<Vec<V3>>,
    /// Triangles to find the first guesses in, and their faces.
    mesh: Vec<([V3; 3], usize)>,
    way: Way,
    curve: &'a NurbsCurve,
    tolerance: f64,
    size: f64,
}

impl Target<'_> {
    /// Where the line from a place meets a face, sought from `near`.
    fn meet(&self, p: V3, d: V3, face: usize, near: V3, uv: Option<(f64, f64)>) -> Option<Hit> {
        let s = &self.patches[face].surface;
        let (mut q, mut uv) = (near, uv);
        for _ in 0..50 {
            let (at, _, n) = s.foot(q, uv)?;
            let n = n?;
            let on = s.point(at.0, at.1);
            let slope = v3::dot(d, n);
            if slope.abs() < 1e-9 {
                return None;
            }
            let far = v3::dot(v3::sub(on, p), n) / slope;
            let next = v3::add(p, v3::scale(d, far));
            if v3::dist(next, p) > 100.0 * self.size {
                return None;
            }
            let moved = v3::dist(next, q);
            (q, uv) = (next, Some(at));
            if moved < 1e-3 * self.tolerance {
                let out = if self.patches[face].flipped {
                    -1.0
                } else {
                    1.0
                };
                let off = v3::dist(s.point(at.0, at.1), q);
                let fine = off <= 0.1 * self.tolerance;
                let hold = fine && self.patches[face].holds(q, 1e-2 * self.tolerance);
                return hold.then_some(Hit {
                    face,
                    at: q,
                    uv: at,
                    far,
                    into: slope * out < 0.0,
                });
            }
        }
        None
    }

    /// The nearest place on a face, where it is not on its edge.
    fn foot(&self, p: V3, face: usize, uv: Option<(f64, f64)>) -> Option<Hit> {
        let patch = &self.patches[face];
        let (at, _, _) = patch.surface.foot(p, uv)?;
        let q = patch.surface.point(at.0, at.1);
        patch.holds(q, 1e-2 * self.tolerance).then_some(Hit {
            face,
            at: q,
            uv: at,
            far: v3::dist(p, q),
            into: true,
        })
    }

    /// Everywhere a place on the curve gets to.
    fn hits(&self, t: f64, last: &[Hit]) -> Vec<Hit> {
        let p = self.curve.point(t);
        let d = match self.way {
            Way::Along(d) => d,
            Way::Nearest => {
                let edge = (self.edges.iter())
                    .map(|e| to_polyline(p, e))
                    .fold(f64::MAX, f64::min);
                let near = |f: usize| last.iter().find(|h| h.face == f).map(|h| h.uv);
                let best = (0..self.patches.len())
                    .filter(|&f| {
                        let (lo, hi) = (self.patches[f].lo, self.patches[f].hi);
                        let off = [0, 1, 2].map(|k| (lo[k] - p[k]).max(p[k] - hi[k]).max(0.0));
                        v3::norm(off) <= edge + self.tolerance
                    })
                    .filter_map(|f| self.foot(p, f, near(f)))
                    .min_by(|a, b| a.far.total_cmp(&b.far));
                // Nearer to an edge than to any face's inside it goes along
                // that, which is no curve of its own.
                return best
                    .filter(|b| b.far <= edge + self.tolerance)
                    .into_iter()
                    .collect();
            }
        };
        let mut out: Vec<Hit> = Vec::new();
        let mut keep = |h: Option<Hit>| {
            if let Some(h) = h
                && !out
                    .iter()
                    .any(|o| o.face == h.face && v3::dist(o.at, h.at) < self.tolerance)
            {
                out.push(h);
            }
        };
        for (c, face) in &self.mesh {
            let (e, f) = (v3::sub(c[1], c[0]), v3::sub(c[2], c[0]));
            let h = v3::cross(d, f);
            let det = v3::dot(e, h);
            if det == 0.0 {
                continue;
            }
            let s = v3::sub(p, c[0]);
            let u = v3::dot(s, h) / det;
            // A little over its edges: the face bends out between them.
            if !(-0.1..=1.1).contains(&u) {
                continue;
            }
            let g = v3::cross(s, e);
            let v = v3::dot(d, g) / det;
            if v < -0.1 || u + v > 1.1 {
                continue;
            }
            let q = v3::add(p, v3::scale(d, v3::dot(f, g) / det));
            keep(self.meet(p, d, *face, q, None));
        }
        for h in last {
            keep(self.meet(p, d, h.face, h.at, Some(h.uv)));
        }
        out.sort_by(|a, b| a.far.total_cmp(&b.far));
        out
    }

    /// The same place a little further along the curve.
    fn follow(&self, t: f64, last: &Hit, reach: f64) -> Option<Hit> {
        let p = self.curve.point(t);
        let h = match self.way {
            Way::Along(d) => self.meet(p, d, last.face, last.at, Some(last.uv)),
            Way::Nearest => self
                .hits(t, &[*last])
                .into_iter()
                .find(|h| h.face == last.face),
        }?;
        (h.into == last.into && v3::dist(h.at, last.at) <= reach).then_some(h)
    }

    /// A place as far from one as from another. Where the curve is past the
    /// side of the body that is not half way between their parameters.
    fn halfway(&self, a: &(f64, Hit), b: &(f64, Hit)) -> Option<(f64, Hit)> {
        let (mut lo, mut hi) = (a.0, b.0);
        let mut best = None;
        for _ in 0..40 {
            let m = 0.5 * (lo + hi);
            if m <= lo || m >= hi {
                break;
            }
            let h = (self.follow(m, &a.1, f64::INFINITY))
                .or_else(|| self.follow(m, &b.1, f64::INFINITY))?;
            best = Some((m, h));
            let (l, r) = (v3::dist(h.at, a.1.at), v3::dist(h.at, b.1.at));
            if l > 2.0 * r {
                hi = m;
            } else if r > 2.0 * l {
                lo = m;
            } else {
                break;
            }
        }
        best
    }
}

type Strand = Vec<(f64, Hit)>;

/// A curve put onto a body, a stretch for each face it gets to.
fn onto(
    curve: &NurbsCurve,
    body: &Body,
    way: Way,
    through: Through,
    tolerance: f64,
) -> Result<Vec<OnFace>, OntoError> {
    let fail = |m: &str| Err(OntoError(m.into()));
    if !(tolerance > 0.0 && tolerance.is_finite()) {
        return fail("the tolerance is no size");
    }
    let patches = patches(body, tolerance)
        .ok_or_else(|| OntoError("a face of the body has no outline to keep to".into()))?;
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for p in &patches {
        for k in 0..3 {
            lo[k] = lo[k].min(p.lo[k]);
            hi[k] = hi[k].max(p.hi[k]);
        }
    }
    let size = v3::dist(lo, hi);
    let mut mesh = Vec::new();
    if matches!(way, Way::Along(_)) {
        let (g, _, faces) = body.tessellate_shaded_faces((size * 2e-3).max(tolerance), 3.2);
        for (t, face) in faces.iter().enumerate() {
            let c = g.triangle(t).map(|i| {
                let a = &g.get_attribute("position").unwrap().array;
                let i = i as usize * 3;
                [a[i], a[i + 1], a[i + 2]].map(f64::from)
            });
            mesh.push((c, *face as usize));
        }
    }
    let run = |e: &Edge| e.vertices.iter().map(|&v| body.vertices()[v]).collect();
    let target = Target {
        patches,
        edges: body.edges().iter().map(run).collect(),
        mesh,
        way,
        curve,
        tolerance,
        size,
    };
    // A curve with corners is as many as it has smooth parts.
    let breaks = curve.breakpoints();
    let (a, b) = (breaks[0], breaks[breaks.len() - 1]);
    let little = 1e-7 * (b - a);
    let mut stops = vec![a];
    for &t in &breaks[1..breaks.len() - 1] {
        let (l, r) = (curve.tangent(t - little), curve.tangent(t + little));
        if !matches!((l, r), (Some(l), Some(r)) if v3::dist(l, r) < 1e-3) {
            stops.push(t);
        }
    }
    stops.push(b);
    let mut out = Vec::new();
    for w in stops.windows(2) {
        // Just inside the corners, so that each has one way on.
        let spans = breaks.iter().filter(|t| **t > w[0] && **t < w[1]).count() + 1;
        let long: f64 = (0..64)
            .map(|i| {
                let t = |i: usize| w[0] + (w[1] - w[0]) * i as f64 / 64.0;
                v3::dist(curve.point(t(i)), curve.point(t(i + 1)))
            })
            .sum();
        let n = (16 * spans)
            .max((long / size * 200.0) as usize)
            .clamp(48, 2000);
        out.extend(strands(&target, (w[0], w[1]), n, long / n as f64, through));
    }
    out.iter().map(|s| stretch(&target, s)).collect()
}

/// What hangs together on each face between two parameters.
fn strands(t: &Target, d: (f64, f64), n: usize, step: f64, through: Through) -> Vec<Strand> {
    let at = |i: usize| d.0 + (d.1 - d.0) * i as f64 / n as f64;
    let reach = 20.0 * step + t.tolerance;
    let mut open: Vec<Strand> = Vec::new();
    let mut done: Vec<Strand> = Vec::new();
    let mut last: Vec<Hit> = Vec::new();
    let keep = |mut h: Vec<Hit>| {
        if through == Through::First && matches!(t.way, Way::Along(_)) {
            h.retain(|h| h.far >= -t.tolerance);
            // Where faces meet both have it.
            let first = h.first().map_or(0.0, |h| h.far);
            h.retain(|h| h.far <= first + t.tolerance);
        }
        h
    };
    for i in 0..=n {
        let mut hits = keep(t.hits(at(i), &last));
        last.clone_from(&hits);
        let mut next = Vec::new();
        for mut s in open {
            let (_, h) = s[s.len() - 1];
            let beside = (0..hits.len())
                .filter(|&k| hits[k].face == h.face && hits[k].into == h.into)
                .filter(|&k| v3::dist(hits[k].at, h.at) <= reach)
                .min_by(|&a, &b| v3::dist(hits[a].at, h.at).total_cmp(&v3::dist(hits[b].at, h.at)));
            match beside {
                Some(k) => {
                    s.push((at(i), hits.swap_remove(k)));
                    next.push(s);
                }
                None => {
                    let to = last_of(t, &s[s.len() - 1], at(i), reach, &keep);
                    s.extend(to);
                    done.push(s);
                }
            }
        }
        for h in hits {
            let mut s: Strand = vec![(at(i), h)];
            if i > 0 {
                let from = last_of(t, &s[0], at(i - 1), reach, &keep);
                s.splice(0..0, from);
            }
            next.push(s);
        }
        open = next;
    }
    done.extend(open);
    // A touch at a corner is no stretch.
    done.retain(|s| {
        let far = |p: &(f64, Hit)| v3::dist(p.1.at, s[0].1.at);
        s.iter().map(far).fold(0.0, f64::max) > 2.0 * t.tolerance
    });
    done.sort_by(|a, b| {
        let key = |s: &Strand| (s[0].0, s[0].1.far);
        key(a).partial_cmp(&key(b)).unwrap()
    });
    done
}

/// The last place that a strand gets to on the way to where it is no more.
fn last_of(
    t: &Target,
    from: &(f64, Hit),
    to: f64,
    reach: f64,
    keep: &dyn Fn(Vec<Hit>) -> Vec<Hit>,
) -> Option<(f64, Hit)> {
    let (mut good, mut bad) = (*from, to);
    for _ in 0..60 {
        let m = 0.5 * (good.0 + bad);
        if m == good.0 || m == bad {
            break;
        }
        let h = t.follow(m, &good.1, reach).filter(|h| {
            // Nothing else has come before it.
            let first = keep(t.hits(m, &[*h]));
            first.iter().any(|f| v3::dist(f.at, h.at) <= t.tolerance)
        });
        match h {
            Some(h) => good = (m, h),
            None => bad = m,
        }
    }
    (good.0 != from.0).then_some(good)
}

/// A cubic through places however far each is from the next, and the
/// parameters they are at.
fn smooth(p: &[V3]) -> Option<(NurbsCurve, Vec<f64>)> {
    let n = p.len();
    let mut at = vec![0.0];
    for w in p.windows(2) {
        at.push(at[at.len() - 1] + v3::dist(w[0], w[1]));
    }
    let rise = |i: usize| v3::scale(v3::sub(p[i + 1], p[i]), 1.0 / (at[i + 1] - at[i]));
    let inner = |i: usize| {
        let (a, b) = (at[i] - at[i - 1], at[i + 1] - at[i]);
        let s = v3::add(v3::scale(rise(i - 1), b), v3::scale(rise(i), a));
        v3::scale(s, 1.0 / (a + b))
    };
    let slope = |i: usize| match i {
        0 => v3::sub(v3::scale(rise(0), 2.0), inner(1)),
        i if i == n - 1 => v3::sub(v3::scale(rise(n - 2), 2.0), inner(n - 2)),
        i => inner(i),
    };
    let mut control = vec![p[0]];
    let mut knots = vec![0.0; 4];
    for i in 0..n - 1 {
        let h = (at[i + 1] - at[i]) / 3.0;
        control.push(v3::add(p[i], v3::scale(slope(i), h)));
        control.push(v3::sub(p[i + 1], v3::scale(slope(i + 1), h)));
        control.push(p[i + 1]);
        knots.extend([at[i + 1]; 3]);
    }
    knots.push(at[n - 1]);
    Some((NurbsCurve::new(3, knots, &control, None).ok()?, at))
}

/// The curve of a strand, with more places looked up until it follows it.
fn stretch(t: &Target, s: &Strand) -> Result<OnFace, OntoError> {
    let mut s = s.clone();
    for _ in 0..40 {
        let points: Vec<V3> = s.iter().map(|p| p.1.at).collect();
        if s.len() >= 4 {
            let (c, at) = smooth(&points)
                .ok_or_else(|| OntoError("two places on a stretch are one".into()))?;
            let mut more: Vec<(f64, Hit)> = Vec::new();
            for (i, w) in s.windows(2).enumerate() {
                let Some((m, h)) = t.halfway(&w[0], &w[1]) else {
                    continue;
                };
                let d = (at[i], at[i + 1]);
                let part: Vec<V3> = (0..=32)
                    .map(|k| c.point(d.0 + (d.1 - d.0) * k as f64 / 32.0))
                    .collect();
                let off = to_polyline(h.at, &part);
                if off > 0.25 * t.tolerance {
                    more.push((m, h));
                }
            }
            if more.is_empty() {
                let most = (points.len() / 2).max(8);
                let curve = match approximate_within(&points, 3, 0.25 * t.tolerance, most) {
                    Ok(Some(f)) => f.curve,
                    _ => c,
                };
                return Ok(OnFace {
                    face: s[0].1.face,
                    curve,
                    from: (s[0].0, s[s.len() - 1].0),
                });
            }
            s.extend(more);
        } else {
            let more: Vec<_> = (s.windows(2))
                .filter_map(|w| t.halfway(&w[0], &w[1]))
                .collect();
            if more.is_empty() {
                break;
            }
            s.extend(more);
        }
        s.sort_by(|a, b| a.0.total_cmp(&b.0));
    }
    let p = s[0].1.at;
    Err(OntoError(format!(
        "the curve cannot be followed near {p:?}"
    )))
}

/// A curve projected onto a body along `way`, as the shadow it throws, a
/// stretch for each face, along the curve.
///
/// With [`Through::First`] only what the curve comes to first, going along
/// `way`; with [`Through::All`] what is behind the curve too. The stretches are
/// on the faces, and follow the projection, to within `tolerance`.
///
/// ```
/// use threers::brep::{project_onto, Body, Through};
/// use threers::nurbs::construct::line;
///
/// let ball = Body::sphere([0.0; 3], 2.0);
/// let over = line([-3.0, 1.0, 5.0], [3.0, 1.0, 5.0]);
/// let on = project_onto(&over, &ball, [0.0, 0.0, -1.0], Through::First, 1e-4)?;
/// assert_eq!(on.len(), 1);
/// let middle = on[0].curve.point(on[0].curve.param_at(0.5));
/// assert!((middle[2] - 3.0f64.sqrt()).abs() < 1e-3);
/// # Ok::<(), threers::brep::OntoError>(())
/// ```
pub fn project_onto(
    curve: &NurbsCurve,
    body: &Body,
    way: V3,
    through: Through,
    tolerance: f64,
) -> Result<Vec<OnFace>, OntoError> {
    let Some(way) = v3::normalize(way) else {
        return Err(OntoError("there is no way to project along".into()));
    };
    onto(curve, body, Way::Along(way), through, tolerance)
}

/// A curve pulled to the nearest places on a body, a stretch for each face,
/// along the curve.
///
/// Where the nearest place is on an edge rather than on a face there is no
/// stretch.
pub fn pull_onto(
    curve: &NurbsCurve,
    body: &Body,
    tolerance: f64,
) -> Result<Vec<OnFace>, OntoError> {
    onto(curve, body, Way::Nearest, Through::All, tolerance)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nurbs::construct::{circle, interpolate, line};

    fn along(c: &NurbsCurve) -> Vec<V3> {
        (0..=50)
            .map(|i| c.point(c.param_at(i as f64 / 50.0)))
            .collect()
    }

    #[test]
    fn a_line_over_a_ball_lands_on_both_sides() {
        let ball = Body::sphere([0.0; 3], 2.0);
        let over = line([-3.0, 1.0, 5.0], [3.0, 1.0, 5.0]);
        let on = project_onto(&over, &ball, [0.0, 0.0, -2.0], Through::All, 1e-4).unwrap();
        assert!(on.len() >= 2, "{}", on.len());
        let mut least = f64::MAX;
        for o in &on {
            for p in along(&o.curve) {
                assert!(
                    (v3::norm(p) - 2.0).abs() < 1e-4 && (p[1] - 1.0).abs() < 1e-4,
                    "{p:?}"
                );
                least = least.min(p[0]);
            }
        }
        // Right up to where it goes past the ball.
        assert!((least + 3.0f64.sqrt()).abs() < 1e-3, "{least}");
    }

    #[test]
    fn a_ring_onto_a_box_goes_over_its_edges() {
        let cube = Body::cuboid([2.0, 2.0, 2.0]);
        let mid = cube
            .vertices()
            .iter()
            .fold([0.0; 3], |s, p| v3::add(s, v3::scale(*p, 0.125)));
        // Across the edge between the top and a side, from the corner's way.
        let c = circle(
            v3::add(mid, [3.0, 0.0, 3.0]),
            [0.0, 1.0, 0.0],
            [1.0, 0.0, -1.0].map(|x| x * 0.5f64.sqrt()),
            0.5,
        );
        let on = project_onto(&c, &cube, [-1.0, 0.0, -1.0], Through::First, 1e-4).unwrap();
        let faces: HashSet<usize> = on.iter().map(|o| o.face).collect();
        assert_eq!(faces.len(), 2);
        // Whole, end to end.
        let mut ends: Vec<V3> = Vec::new();
        for o in &on {
            let p = along(&o.curve);
            ends.extend([p[0], p[50]]);
            for p in p {
                let d = v3::sub(p, mid);
                assert!((d[0].max(d[2]) - 1.0).abs() < 1e-4, "{d:?}");
            }
        }
        for e in &ends {
            let near = ends.iter().filter(|f| v3::dist(*e, **f) < 1e-3).count();
            assert!(near >= 2, "{e:?}");
        }
    }

    #[test]
    fn holes_and_corners_part_a_curve() {
        let plate = Body::plate_with_hole([4.0, 4.0, 1.0], 0.5).unwrap();
        let mid = {
            let n = plate.vertices().len() as f64;
            plate
                .vertices()
                .iter()
                .fold([0.0; 3], |s, p| v3::add(s, v3::scale(*p, 1.0 / n)))
        };
        let c = line(
            v3::add(mid, [-1.5, 0.0, 9.0]),
            v3::add(mid, [1.5, 0.0, 9.0]),
        );
        let on = project_onto(&c, &plate, [0.0, 0.0, -1.0], Through::First, 1e-4).unwrap();
        assert_eq!(on.len(), 2);
        let end = on[0].curve.point(on[0].curve.domain().1);
        assert!((end[0] - mid[0] + 0.5).abs() < 2e-3, "{end:?}");
        // A bend in it makes two of it.
        let bent = NurbsCurve::new(
            1,
            vec![0.0, 0.0, 1.0, 2.0, 2.0],
            &[[-1.5, 1.0, 9.0], [0.0, 1.5, 9.0], [1.5, 1.0, 9.0]].map(|p| v3::add(p, mid)),
            None,
        )
        .unwrap();
        let on = project_onto(&bent, &plate, [0.0, 0.0, -1.0], Through::First, 1e-4).unwrap();
        assert_eq!(on.len(), 2);
        let corner = on[0].curve.point(on[0].curve.domain().1);
        assert!(v3::dist([corner[0], corner[1], 0.0], [mid[0], mid[1] + 1.5, 0.0]) < 1e-3);
    }

    #[test]
    fn pulled_curves_are_nearest() {
        let tube = Body::cylinder([0.0, 0.0, -5.0], [0.0, 0.0, 1.0], 1.0, 10.0);
        let p: Vec<V3> = (0..30)
            .map(|i| {
                let t = i as f64 / 29.0;
                [2.0 + t, t, 3.0 * t - 1.0]
            })
            .collect();
        let c = interpolate(&p, false).unwrap().0;
        let on = pull_onto(&c, &tube, 1e-4).unwrap();
        assert_eq!(on.len(), 1);
        for q in along(&on[0].curve) {
            assert!((q[0].hypot(q[1]) - 1.0).abs() < 1e-4);
        }
        let end = on[0].curve.point(on[0].curve.domain().1);
        let l = 3.0f64.hypot(1.0);
        assert!(v3::dist(end, [3.0 / l, 1.0 / l, 2.0]) < 1e-3, "{end:?}");
        // On a spline too.
        let wavy: Vec<NurbsCurve> = (0..4)
            .map(|j| {
                let p: Vec<V3> = (0..9)
                    .map(|i| [i as f64, 2.0 * j as f64, (i as f64 + j as f64).sin() * 0.4])
                    .collect();
                interpolate(&p, false).unwrap().0
            })
            .collect();
        let s = crate::nurbs::loft(&wavy, 3).unwrap();
        let sheet = Body::sheet(&s, 1e-4);
        let over = line([1.0, 1.0, 2.0], [7.0, 5.0, 2.0]);
        let down = project_onto(&over, &sheet, [0.0, 0.0, -1.0], Through::First, 1e-4).unwrap();
        assert_eq!(down.len(), 1);
        let on = Surface::nurbs(s);
        for (i, q) in along(&down[0].curve).into_iter().enumerate() {
            assert!(on.distance(q) < 1e-4, "{i} {}", on.distance(q));
            assert!(((q[1] - 1.0) * 6.0 - (q[0] - 1.0) * 4.0).abs() < 1e-3);
        }
    }
}
