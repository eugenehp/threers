//! A trimmed face of any surface as triangles: grid points spaced by how the
//! surface bends, joined with the points along its edges.

use super::net::Net;
use super::Surface;
use crate::curves::shapes::earcut;
use crate::exact_csg::predicates::orient2d;
use crate::nurbs::{v3, V3};
use std::collections::HashMap;

/// A face's outlines: each point's vertex, if it is one, and its parameters.
pub(crate) type Rings = Vec<Vec<(Option<usize>, [f64; 2])>>;

/// A face filled in.
#[derive(Default)]
pub(crate) struct Patch {
    pub points: Vec<PatchPoint>,
    /// Turning left in the surface's parameters.
    pub tris: Vec<[usize; 3]>,
    /// Whether no outline crossed itself or another. The triangles of a face
    /// where one did are only right if it was filled with `mend`.
    pub whole: bool,
}

pub(crate) struct PatchPoint {
    /// The vertex given for it, if any.
    pub vertex: Option<usize>,
    pub at: V3,
    /// The surface's.
    pub normal: V3,
}

#[derive(Clone, Copy)]
struct Corner {
    vertex: Option<usize>,
    at: V3,
}

/// The most grid points of one face.
const MOST: usize = 60_000;

/// One of a face's parameters, cut where the surface bends: a step of this
/// scale is as long as may be flat.
struct Steps(Vec<f64>);

impl Steps {
    /// Cuts of `range` such that along each of `lines` the surface is within
    /// `tolerance` of the chords between them.
    fn new(
        range: (f64, f64),
        lines: &[f64],
        tolerance: f64,
        at: impl Fn(f64, f64) -> V3,
        breaks: &[f64],
    ) -> Steps {
        let mut cuts = vec![range.0];
        let least = 1e-9 * (range.1 - range.0);
        for &b in breaks {
            if b > cuts[cuts.len() - 1] + least && b < range.1 - least {
                cuts.push(b);
            }
        }
        cuts.push(range.1);
        let mut out = vec![range.0];
        let flat = |a: f64, b: f64| {
            lines.iter().all(|&o| {
                let (p, q) = (at(a, o), at(b, o));
                [0.25, 0.5, 0.75].iter().all(|s| {
                    let r = v3::sub(at(a + (b - a) * s, o), p);
                    let d = v3::sub(q, p);
                    let l = v3::dot(d, d);
                    let t = if l > 0.0 { v3::dot(r, d) / l } else { 0.0 };
                    v3::norm(v3::sub(r, v3::scale(d, t.clamp(0.0, 1.0)))) <= tolerance
                })
            })
        };
        for w in cuts.windows(2) {
            let mut todo = vec![(w[0], w[1], 0)];
            while let Some((a, b, depth)) = todo.pop() {
                if depth < 8 && !flat(a, b) {
                    let m = 0.5 * (a + b);
                    todo.push((m, b, depth + 1));
                    todo.push((a, m, depth + 1));
                } else {
                    out.push(b);
                }
            }
        }
        Steps(out)
    }

    /// Where a parameter is, counted in steps; beyond either end, on at the
    /// last step's rate.
    fn count(&self, t: f64) -> f64 {
        let s = &self.0;
        let i = s.partition_point(|&x| x <= t).clamp(1, s.len() - 1) - 1;
        i as f64 + (t - s[i]) / (s[i + 1] - s[i])
    }

    fn back(&self, c: f64) -> f64 {
        let s = &self.0;
        let i = (c.floor().max(0.0) as usize).min(s.len() - 2);
        s[i] + (s[i + 1] - s[i]) * (c - i as f64)
    }
}

/// Fills what is inside an odd number of `rings`, `place` saying where
/// vertices are. With `mend`, outlines that cross get a point more where
/// they do.
pub(crate) fn fill(
    s: &Surface,
    mut rings: Rings,
    place: impl Fn(usize) -> V3,
    tolerance: f64,
    mend: bool,
) -> Patch {
    let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
    for q in rings.iter().flatten() {
        for k in 0..2 {
            lo[k] = lo[k].min(q.1[k]);
            hi[k] = hi[k].max(q.1[k]);
        }
    }
    if !(0..2).all(|k| hi[k] > lo[k]) {
        return Patch {
            whole: true,
            ..Patch::default()
        };
    }
    let lines = |k: usize| [0.02, 0.25, 0.5, 0.75, 0.98].map(|t| lo[k] + (hi[k] - lo[k]) * t);
    let breaks = match s {
        Surface::Nurbs(s) => [s.breakpoints_u(), s.breakpoints_v()],
        _ => [Vec::new(), Vec::new()],
    };
    let steps = [
        Steps::new(
            (lo[0], hi[0]),
            &lines(1),
            tolerance,
            |t, o| s.point(t, o),
            &breaks[0],
        ),
        Steps::new(
            (lo[1], hi[1]),
            &lines(0),
            tolerance,
            |t, o| s.point(o, t),
            &breaks[1],
        ),
    ];
    let to = |q: [f64; 2]| [0, 1].map(|k| steps[k].count(q[k]));
    let from = |c: [f64; 2]| [0, 1].map(|k| steps[k].back(c[k]));

    // Where a side is one point it still has a length here, cut like the
    // rest.
    for ring in &mut rings {
        let mut cut = Vec::with_capacity(ring.len());
        for (i, &(v, q)) in ring.iter().enumerate() {
            let (w, r) = ring[(i + 1) % ring.len()];
            cut.push((v, q));
            if v.is_some() && v == w {
                let (a, b) = (to(q), to(r));
                let m = (b[0] - a[0]).abs().max((b[1] - a[1]).abs()).ceil() as usize;
                for j in 1..m.min(1000) {
                    let t = j as f64 / m as f64;
                    cut.push((v, from([0, 1].map(|k| a[k] + (b[k] - a[k]) * t))));
                }
            }
        }
        *ring = cut;
    }

    // The points: the edges', each place once, then the grid's.
    let mut at: Vec<[f64; 2]> = Vec::new();
    let mut whose: Vec<Option<Corner>> = Vec::new();
    let mut found: HashMap<(i64, i64), usize> = HashMap::new();
    let mut sides: Vec<[usize; 2]> = Vec::new();
    let mut outline: Vec<Vec<usize>> = Vec::new();
    for ring in &rings {
        let mut ids: Vec<usize> = Vec::with_capacity(ring.len());
        for &(v, q) in ring {
            let c = to(q);
            let key = ((c[0] * 1e7).round() as i64, (c[1] * 1e7).round() as i64);
            let i = *found.entry(key).or_insert_with(|| {
                at.push(c);
                whose.push(Some(Corner {
                    vertex: v,
                    at: v.map_or_else(|| s.point(q[0], q[1]), &place),
                }));
                at.len() - 1
            });
            if ids.last() != Some(&i) {
                ids.push(i);
            }
        }
        while ids.len() > 1 && ids.first() == ids.last() {
            ids.pop();
        }
        if ids.len() > 2 {
            sides.extend((0..ids.len()).map(|i| [ids[i], ids[(i + 1) % ids.len()]]));
            outline.push(ids);
        }
    }
    if outline.is_empty() {
        return Patch {
            whole: true,
            ..Patch::default()
        };
    }
    let edge = at.len();
    if !matches!(s, Surface::Plane { .. }) {
        grid(&steps, &sides, &mut at);
    }
    whose.resize(at.len(), None);

    let mut tris = Net::new(&at, edge, &sides).and_then(|n| n.inside());
    // An outline that crosses itself has a point more where it does: on the
    // chord, so that nothing shows there.
    let mut added: HashMap<usize, V3> = HashMap::new();
    if tris.is_none() && mend {
        whose.truncate(edge);
        at.truncate(edge);
        for _ in 0..4 {
            let place = |i: usize| whose[i].map_or_else(|| added[&i], |c: Corner| c.at);
            let Some(new) = crossings(&mut sides, &mut at, place) else {
                break;
            };
            for (i, p) in new {
                added.insert(i, p);
            }
            whose.resize(at.len(), None);
        }
        let edge = at.len();
        grid(&steps, &sides, &mut at);
        whose.resize(at.len(), None);
        tris = Net::new(&at, edge, &sides).and_then(|n| n.inside());
    }
    let whole = tris.is_some();
    let tris = tris.unwrap_or_else(|| {
        // The outline crosses itself, by less than can be seen or not at
        // all well made: filled as it is.
        whose.truncate(edge);
        let area = |r: &Vec<usize>| {
            let turn = |i: usize| {
                let (a, b) = (at[r[i]], at[r[(i + 1) % r.len()]]);
                a[0] * b[1] - a[1] * b[0]
            };
            (0..r.len()).map(turn).sum::<f64>()
        };
        outline.sort_by(|a, b| area(b).abs().total_cmp(&area(a).abs()));
        let ids: Vec<usize> = outline.iter().flatten().copied().collect();
        let flat: Vec<f64> = ids.iter().flat_map(|&i| at[i]).collect();
        let mut starts = Vec::new();
        let mut len = 0;
        for r in &outline {
            if len > 0 {
                starts.push(len);
            }
            len += r.len();
        }
        let found = earcut::triangulate(&flat, &starts, 2);
        let mut out = Vec::new();
        for t in found.as_chunks::<3>().0 {
            let t = t.map(|i| ids[i as usize]);
            let [a, b, c] = t.map(|i| at[i]);
            let turn = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
            out.push(if turn < 0.0 { [t[0], t[2], t[1]] } else { t });
        }
        out
    });

    let middle = from([0, 1].map(|k| 0.5 * steps[k].0.len() as f64));
    let points = whose.iter().enumerate().map(|(i, w)| {
        let q = from(at[i]);
        // At a pole, the normal from a little way in.
        let normal = s.normal(q[0], q[1]).or_else(|| {
            let r = [0, 1].map(|k| q[k] + (middle[k] - q[k]) * 1e-4);
            s.normal(r[0], r[1])
        });
        PatchPoint {
            vertex: w.and_then(|w| w.vertex),
            at: match (w, added.get(&i)) {
                (Some(c), _) => c.at,
                (None, Some(&p)) => p,
                _ => s.point(q[0], q[1]),
            },
            normal: normal.unwrap_or([0.0, 0.0, 1.0]),
        }
    });
    let points: Vec<PatchPoint> = points.collect();
    // At one point, nothing.
    let same = |a: usize, b: usize| {
        let v = points[a].vertex;
        v.is_some() && v == points[b].vertex
    };
    let flat = |t: &[usize; 3]| same(t[0], t[1]) || same(t[1], t[2]) || same(t[2], t[0]);
    let tris = tris.into_iter().filter(|t| !flat(t)).collect();
    Patch {
        points,
        tris,
        whole,
    }
}

/// Cuts the sides that cross where they do: the new points, each between the
/// ends of a side. `None` if no two cross.
fn crossings(
    sides: &mut Vec<[usize; 2]>,
    at: &mut Vec<[f64; 2]>,
    place: impl Fn(usize) -> V3,
) -> Option<Vec<(usize, V3)>> {
    let mut new = Vec::new();
    let mut cut = vec![false; sides.len()];
    let mut out = Vec::new();
    for i in 0..sides.len() {
        for j in 0..i {
            if cut[i] || cut[j] {
                continue;
            }
            let ([a, b], [c, d]) = (sides[i], sides[j]);
            let turn = |a: usize, b: usize, c: usize| orient2d(at[a], at[b], at[c]);
            let (tc, td) = (turn(a, b, c), turn(a, b, d));
            let (ta, tb) = (turn(c, d, a), turn(c, d, b));
            if tc * td >= 0.0 || ta * tb >= 0.0 {
                continue;
            }
            let t = ta / (ta - tb);
            let between = |p: f64, q: f64| p + (q - p) * t;
            let m = at.len();
            at.push([0, 1].map(|k| between(at[a][k], at[b][k])));
            let (p, q) = (place(a), place(b));
            new.push((m, [0, 1, 2].map(|k| between(p[k], q[k]))));
            out.extend([[a, m], [m, b], [c, m], [m, d]]);
            (cut[i], cut[j]) = (true, true);
        }
    }
    let kept = sides.iter().zip(&cut).filter(|(_, cut)| !**cut);
    out.extend(kept.map(|(s, _)| *s));
    *sides = out;
    (!new.is_empty()).then_some(new)
}

/// Adds the grid's points that are inside the outline and not close by it.
fn grid(steps: &[Steps; 2], sides: &[[usize; 2]], at: &mut Vec<[f64; 2]>) {
    let edge: Vec<[[f64; 2]; 2]> = sides.iter().map(|s| s.map(|i| at[i])).collect();
    let (nu, nv) = (steps[0].0.len(), steps[1].0.len());
    // Every so many of them, where that would be more than can be joined.
    let every = ((nu * nv) as f64 / MOST as f64).sqrt().ceil().max(1.0) as usize;
    for j in (1..nv.saturating_sub(1)).step_by(every) {
        let v = j as f64;
        let mut hits: Vec<f64> = edge
            .iter()
            .filter(|[a, b]| (a[1] > v) != (b[1] > v))
            .map(|[a, b]| a[0] + (b[0] - a[0]) * (v - a[1]) / (b[1] - a[1]))
            .collect();
        hits.sort_by(f64::total_cmp);
        let near: Vec<&[[f64; 2]; 2]> = edge
            .iter()
            .filter(|[a, b]| a[1].min(b[1]) < v + 0.4 && a[1].max(b[1]) > v - 0.4)
            .collect();
        for w in hits.as_chunks::<2>().0 {
            let from = (w[0].max(0.0) as usize).div_ceil(every) * every;
            for i in (from.max(every)..nu - 1).step_by(every) {
                let u = i as f64;
                if u <= w[0] {
                    continue;
                }
                if u >= w[1] {
                    break;
                }
                let clear = near.iter().all(|[a, b]| {
                    let d = [b[0] - a[0], b[1] - a[1]];
                    let l = d[0] * d[0] + d[1] * d[1];
                    let t = ((u - a[0]) * d[0] + (v - a[1]) * d[1]) / l.max(1e-300);
                    let t = t.clamp(0.0, 1.0);
                    (u - a[0] - d[0] * t).hypot(v - a[1] - d[1] * t) > 0.4
                });
                if clear {
                    at.push([u, v]);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::brep::body::{Edge, Face, TrimLoop};
    use crate::brep::{Body, Surface};
    use crate::nurbs::{construct, v3, V3};
    use std::f64::consts::TAU;

    /// A sheet: one face of a tube of radius 1 and height 2, as a spline that
    /// closes on itself, inside `rings` given by parameters. Points in one
    /// place are one vertex.
    fn sheet(rings: &[Vec<[f64; 2]>]) -> (f64, usize) {
        let tube = construct::cylinder([0.0; 3], [0.0, 0.0, 1.0], 1.0, 2.0);
        let s = Surface::Nurbs(Box::new(tube));
        let (mut vertices, mut edges, mut loops) = (Vec::<V3>::new(), Vec::new(), Vec::new());
        for uv in rings {
            let mut ids = Vec::new();
            for q in uv {
                let p = s.point(q[0], q[1]);
                let found = vertices.iter().position(|&v| v3::dist(v, p) < 1e-9);
                ids.push(found.unwrap_or_else(|| {
                    vertices.push(p);
                    vertices.len() - 1
                }));
            }
            let turn = |i: usize| {
                let (a, b) = (uv[i], uv[(i + 1) % uv.len()]);
                (a[0] * b[1] - a[1] * b[0]) / 2.0
            };
            loops.push(TrimLoop {
                vertices: ids.clone(),
                uv: uv.clone(),
                area: (0..uv.len()).map(turn).sum(),
            });
            ids.push(ids[0]);
            edges.push(Edge {
                surfaces: (0, 0),
                vertices: ids,
                closed: true,
            });
        }
        let face = Face {
            surface: 0,
            edges: (0..edges.len()).collect(),
            flipped: false,
            u_range: (0.0, 1.0),
            v_range: (0.0, 1.0),
            u_wraps: false,
            v_wraps: false,
            loops: Some(loops),
        };
        let body = Body::from_parts(vec![s], vertices, edges, vec![face]);
        let (g, report) = body.tessellate(1e-4);
        assert_eq!(report.carried_through, 0);
        let p: Vec<V3> = g
            .positions()
            .unwrap()
            .map(|p| [p.x, p.y, p.z].map(f64::from))
            .collect();
        let area = |t: &[u32; 3]| {
            let [a, b, c] = t.map(|i| p[i as usize]);
            v3::norm(v3::cross(v3::sub(b, a), v3::sub(c, a))) / 2.0
        };
        let index = g.index.as_ref().unwrap().as_chunks::<3>().0;
        (index.iter().map(area).sum(), report.boundary_edges)
    }

    /// Along `n` even steps, at the height `v` says.
    fn along(n: usize, v: impl Fn(f64) -> f64) -> Vec<[f64; 2]> {
        let at = |i: usize| i as f64 / n as f64;
        (0..=n).map(|i| [at(i), v(at(i))]).collect()
    }

    #[test]
    fn a_long_thin_strip_that_closes() {
        // 0.004 high in waves once round, 1500 times as long.
        let wave = |u: f64| 0.5 + 0.3 * (2.0 * TAU * u).sin();
        let n = 800;
        let mut ring = along(n, wave);
        ring.extend(along(n, |u| wave(u) + 0.002).into_iter().rev());
        let (area, open) = sheet(&[ring]);
        assert!((area / (0.004 * TAU) - 1.0).abs() < 0.01, "{area}");
        // Its two sides, and its ends as one.
        assert_eq!(open, 2 * n);
    }

    #[test]
    fn a_whole_tube_with_a_seam_and_a_hole() {
        let n = 128;
        let mut ring = along(n, |_| 0.0);
        ring.extend(along(n, |_| 1.0).into_iter().rev());
        let (area, open) = sheet(&[ring.clone()]);
        assert!((area / (2.0 * TAU) - 1.0).abs() < 1e-3, "{area}");
        assert_eq!(open, 2 * n);

        // A quarter of the way round is a quarter of `u`, and exact there.
        let hole = [[0.25, 0.25], [0.25, 0.75], [0.5, 0.75], [0.5, 0.25]];
        let side = |a: [f64; 2], b: [f64; 2]| {
            (0..32).map(move |i| [0, 1].map(|k| a[k] + (b[k] - a[k]) * i as f64 / 32.0))
        };
        let hole: Vec<_> = (0..4)
            .flat_map(|i| side(hole[i], hole[(i + 1) % 4]))
            .collect();
        let (area, open) = sheet(&[ring, hole]);
        assert!(
            (area / (2.0 * TAU - TAU / 4.0) - 1.0).abs() < 1e-3,
            "{area}"
        );
        assert_eq!(open, 2 * n + 128);
    }
}
