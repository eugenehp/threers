//! A body from faces that name their edges and which way round they go.
//!
//! Files of other kernels say so of each face, and nothing of where its surface
//! closes on itself: a pipe has a ring at either end and no seam, a cap one ring
//! and no pole. Which side of a ring the face is on follows from its direction,
//! with the face to the left of it seen from outside. Seams are put in here.

use super::body::{Edge, Face, TrimLoop};
use super::sew::{outline, poles_of};
use super::{Body, Surface};
use crate::nurbs::{v3, V3};
use std::f64::consts::{PI, TAU};

/// A face of a [`Net`].
pub(crate) struct Patch {
    pub surface: Surface,
    /// Whether its outside is against the surface's normal.
    pub flipped: bool,
    /// Its rings of edges, each with whether it goes along it.
    pub rings: Vec<Vec<(usize, bool)>>,
}

/// Faces and the edges they share.
#[derive(Default)]
pub(crate) struct Net {
    pub vertices: Vec<V3>,
    /// The vertices of each edge in a row, its first again at the end where it
    /// is closed.
    pub edges: Vec<Vec<usize>>,
    pub patches: Vec<Patch>,
}

/// A way round in the parameters of a surface, by vertex.
type Path = Vec<(usize, [f64; 2])>;

struct Ring {
    path: Path,
    /// How often it goes round each way.
    round: [i32; 2],
}

/// The body, and which patches could not be part of it and why.
pub(crate) fn assemble(mut net: Net, tolerance: f64) -> (Body, Vec<(usize, String)>) {
    let (mut surfaces, mut faces, mut bad) = (Vec::new(), Vec::new(), Vec::new());
    let patches = std::mem::take(&mut net.patches);
    for p in &patches {
        if matches!(p.surface, Surface::Nurbs(_)) {
            net.divide_straight(p);
        }
    }
    for p in &patches {
        net.cut_at_seams(p);
    }
    let mut users: Vec<Vec<usize>> = vec![Vec::new(); net.edges.len()];
    for (i, p) in patches.iter().enumerate() {
        match net.regions(p, tolerance) {
            Ok(regions) => {
                let s = surfaces.len();
                surfaces.push(p.surface.clone());
                for (loops, seams) in regions {
                    let on: std::collections::HashSet<usize> = loops
                        .iter()
                        .flat_map(|l| l.vertices.iter().copied())
                        .collect();
                    let mut edges: Vec<usize> = (p.rings.iter().flatten())
                        .map(|e| e.0)
                        .filter(|&e| net.edges[e].iter().all(|v| on.contains(v)))
                        .collect();
                    edges.extend(seams);
                    edges.sort();
                    edges.dedup();
                    users.resize(net.edges.len(), Vec::new());
                    edges.iter().for_each(|&e| users[e].push(s));
                    let of = |k: usize| {
                        let all = loops[0].uv.iter().map(|q| q[k]);
                        all.fold((f64::MAX, f64::MIN), |m, x| (m.0.min(x), m.1.max(x)))
                    };
                    faces.push(Face {
                        surface: s,
                        edges,
                        flipped: p.flipped,
                        u_range: of(0),
                        v_range: of(1),
                        u_wraps: false,
                        v_wraps: false,
                        loops: Some(loops),
                    });
                }
            }
            Err(why) => bad.push((i, why)),
        }
    }
    users.resize(net.edges.len(), Vec::new());
    let edges = (net.edges.into_iter().zip(&users))
        .map(|(vertices, by)| Edge {
            surfaces: (
                by.first().copied().unwrap_or(0),
                by.last().copied().unwrap_or(0),
            ),
            closed: vertices.len() > 2 && vertices.first() == vertices.last(),
            vertices,
        })
        .collect();
    (Body::from_parts(surfaces, net.vertices, edges, faces), bad)
}

impl Net {
    /// Puts points on the straight edges of a spline. It bends beside them,
    /// and a triangle as long as the edge would leave it.
    fn divide_straight(&mut self, p: &Patch) {
        for (e, _) in p.rings.iter().flatten() {
            let &[a, b] = &self.edges[*e][..] else {
                continue;
            };
            let (p, q) = (self.vertices[a], self.vertices[b]);
            let first = self.vertices.len();
            self.vertices.extend(between(p, q));
            let run = [a].into_iter().chain(first..self.vertices.len());
            self.edges[*e] = run.chain([b]).collect();
        }
    }

    /// A vertex wherever an edge goes over the seam of a spline that closes on
    /// itself: its parameters end there.
    fn cut_at_seams(&mut self, p: &Patch) {
        let Surface::Nurbs(s) = &p.surface else {
            return;
        };
        let (cu, cv) = p.surface.closure();
        let ends = [s.domain_u(), s.domain_v()];
        for k in 0..2 {
            let Some(span) = [cu, cv][k] else { continue };
            for &(e, _) in p.rings.iter().flatten() {
                let mut i = 0;
                while i + 1 < self.edges[e].len() {
                    let (a, b) = (self.edges[e][i], self.edges[e][i + 1]);
                    i += 1;
                    let at = |v: usize| p.surface.invert(self.vertices[v]);
                    let (Some(a), Some(b)) = (at(a), at(b)) else {
                        continue;
                    };
                    let (a, b) = ([a.0, a.1], [b.0, b.1]);
                    let (lo, hi) = ends[k];
                    let edge = 1e-7 * span;
                    let on = |x: f64| x - lo < edge || hi - x < edge;
                    if (a[k] - b[k]).abs() <= 0.5 * span || on(a[k]) || on(b[k]) {
                        continue;
                    }
                    // How far along the step the seam is.
                    let (out, back) = if a[k] > b[k] {
                        (hi - a[k], b[k] - lo)
                    } else {
                        (a[k] - lo, hi - b[k])
                    };
                    let t = out / (out + back);
                    let mut q = [0, 1].map(|j| a[j] + (b[j] - a[j]) * t);
                    q[k] = lo;
                    self.vertices.push(s.point(q[0], q[1]));
                    let new = self.vertices.len() - 1;
                    self.edges[e].insert(i, new);
                    i += 1;
                }
            }
        }
    }

    /// The outlines of a patch, with the face to their left, and the seams put
    /// in for each.
    #[allow(clippy::type_complexity)]
    fn regions(
        &mut self,
        p: &Patch,
        tolerance: f64,
    ) -> Result<Vec<(Vec<TrimLoop>, Vec<usize>)>, String> {
        let s = &p.surface;
        let mut rings = Vec::new();
        for r in &p.rings {
            let mut walk: Vec<usize> = Vec::new();
            for &(e, along) in r {
                let run = self.edges.get(e).ok_or("an edge of it is missing")?;
                let n = run.len();
                for i in 0..n {
                    let v = run[if along { i } else { n - 1 - i }];
                    if walk.last() != Some(&v) {
                        walk.push(v);
                    }
                }
            }
            if walk.len() > 1 && walk.first() == walk.last() {
                walk.pop();
            }
            // One point, where a pole is: put in again below.
            if walk.len() < 2 {
                continue;
            }
            if p.flipped {
                walk.reverse();
            }
            rings.push(self.laid_out(s, walk, tolerance)?);
        }
        let period = closure(s);
        let (mut bands, mut plain): (Vec<Ring>, Vec<Ring>) =
            rings.into_iter().partition(|r| r.round != [0, 0]);
        // What is enclosed, and what is left out.
        let flat: Vec<Path> = plain.iter().map(|r| r.path.clone()).collect();
        let (mut outer, mut holes) = (Vec::<(Path, Vec<usize>)>::new(), Vec::<Path>::new());
        for r in plain.drain(..) {
            if area(&r.path) > 0.0 {
                outer.push((r.path, Vec::new()));
            } else {
                holes.push(r.path);
            }
        }
        if !bands.is_empty() {
            let k = usize::from(bands[0].round[0] == 0);
            let fine = |r: &Ring| r.round[k].abs() == 1 && r.round[1 - k] == 0;
            if !bands.iter().all(fine) {
                return Err("a ring that winds round its surface both ways".into());
            }
            outer.extend(self.bands(s, k, &mut bands, &flat, tolerance)?);
        } else if outer.is_empty() {
            outer.push(self.all_of(s, &flat, tolerance)?);
        }
        let mut out: Vec<(Vec<TrimLoop>, Vec<usize>)> = (outer.into_iter())
            .map(|(path, seams)| (vec![as_loop(path)], seams))
            .collect();
        for hole in holes {
            let q = hole[0].1;
            // On the turn that the outline is on.
            let shift = |by: [f64; 2]| {
                let to = [q[0] + by[0], q[1] + by[1]];
                move |l: &TrimLoop| inside(&l.uv, to)
            };
            let turns = |k: usize| match period[k] {
                Some(t) => vec![0.0, t, -t, 2.0 * t, -2.0 * t],
                None => vec![0.0],
            };
            let found = turns(0)
                .into_iter()
                .flat_map(|a| turns(1).into_iter().map(move |b| [a, b]))
                .find_map(|by| {
                    let f = shift(by);
                    out.iter().position(|o| f(&o.0[0])).map(|i| (i, by))
                });
            let (i, by) = found.ok_or("a hole that is outside its outline")?;
            let moved = hole
                .into_iter()
                .map(|(v, q)| (v, [q[0] + by[0], q[1] + by[1]]));
            out[i].0.push(as_loop(moved.collect()));
        }
        // A spline has nothing past its seam.
        if let Surface::Nurbs(n) = s {
            let ends = [n.domain_u(), n.domain_v()];
            for l in out.iter_mut().flat_map(|o| &mut o.0) {
                for k in 0..2 {
                    let (lo, hi) = ends[k];
                    let edge = 1e-6 * (hi - lo);
                    let least = l.uv.iter().map(|q| q[k]).fold(f64::MAX, f64::min);
                    let by = period[k].map_or(0.0, |t| t * ((lo - least) / t - 1e-6).ceil());
                    for q in &mut l.uv {
                        q[k] += by;
                        if q[k] < lo - edge || q[k] > hi + edge {
                            return Err("an outline over the seam of a spline".into());
                        }
                        q[k] = q[k].clamp(lo, hi);
                    }
                }
            }
        }
        for (loops, _) in &out {
            if loops.iter().any(TrimLoop::is_degenerate) {
                return Err("an outline around nothing".into());
            }
        }
        Ok(out)
    }

    /// A ring in the parameters, going on where it goes round.
    fn laid_out(&self, s: &Surface, mut walk: Vec<usize>, tolerance: f64) -> Result<Ring, String> {
        let period = closure(s);
        let poles: Vec<V3> = poles_of(s).collect();
        let pole = |v: usize| {
            let p = self.vertices[v];
            poles.iter().any(|q| v3::dist(p, *q) <= 0.1 * tolerance)
        };
        let from = (walk.iter().position(|&v| !pole(v))).ok_or("a ring of poles")?;
        // A spline's ring starts at the seam where it meets it.
        let from = match s {
            Surface::Nurbs(n) => {
                let ends = [n.domain_u(), n.domain_v()];
                let seam = |v: usize| {
                    let Some(q) = s.invert(self.vertices[v]) else {
                        return false;
                    };
                    (0..2).any(|k| {
                        let (lo, hi) = ends[k];
                        let x = [q.0, q.1][k];
                        period[k].is_some() && (x - lo).min(hi - x) < 1e-7 * (hi - lo)
                    })
                };
                (walk.iter().position(|&v| seam(v))).unwrap_or(from)
            }
            _ => from,
        };
        walk.rotate_left(from);
        let mut path: Path = Vec::with_capacity(walk.len());
        // Where it came up to a pole, and how high that is.
        let mut up: Option<(usize, [f64; 2])> = None;
        for &v in walk.iter().chain(&walk[..1]) {
            let p = self.vertices[v];
            let off = s.distance(p);
            if off > 10.0 * tolerance {
                return Err(format!("its outline is {off} off its surface"));
            }
            let last = path.last().map(|l| l.1);
            let fold = |x: f64, k: usize, near: f64| match period[k] {
                Some(t) => x - t * ((x - near) / t).round(),
                None => x,
            };
            let q = match last {
                None => s.invert(p),
                Some(l) => {
                    let mut at = l;
                    if let Surface::Nurbs(n) = s {
                        let ends = [n.domain_u(), n.domain_v()];
                        for k in 0..2 {
                            at[k] = fold(at[k], k, 0.5 * (ends[k].0 + ends[k].1));
                        }
                    }
                    s.invert_beside(p, (at[0], at[1]))
                }
            };
            let q = q.ok_or("its outline is not on its surface")?;
            let mut q = [q.0, q.1];
            if let Some(l) = last {
                q = [fold(q[0], 0, l[0]), fold(q[1], 1, l[1])];
            }
            if pole(v) {
                let l = last.ok_or("a ring of poles")?;
                up = Some((v, [l[0], q[1]]));
                continue;
            }
            if let Some((w, top)) = up.take() {
                // Over a pole the face is below and to the left: back in u at
                // the top, on in u at the bottom.
                let high = q[1] < top[1];
                let mut by = (q[0] - top[0]).rem_euclid(TAU);
                if by < 1e-7 {
                    by += TAU;
                }
                if high {
                    by = if TAU - by < 1e-7 { -TAU } else { by - TAU };
                }
                for i in 0..=3 {
                    path.push((w, [top[0] + by * f64::from(i) / 3.0, top[1]]));
                }
                q[0] = top[0] + by;
            }
            path.push((v, q));
        }
        let end = path.pop().ok_or("a ring of nothing")?.1;
        let turns =
            |k: usize| period[k].map_or(0, |t| ((end[k] - path[0].1[k]) / t).round() as i32);
        let round = [turns(0), turns(1)];
        Ok(Ring { path, round })
    }

    /// Outlines from rings that go all the way round in parameter `k`: each
    /// with the next one above it, or with the end of the surface.
    fn bands(
        &mut self,
        s: &Surface,
        k: usize,
        rings: &mut Vec<Ring>,
        others: &[Path],
        tolerance: f64,
    ) -> Result<Vec<(Path, Vec<usize>)>, String> {
        let m = 1 - k;
        let period = closure(s);
        let turn = period[k].ok_or("a ring round a surface that is not")?;
        // To the left is up in v of one that goes on in u, and down in u of one
        // that goes on in v.
        let up = |r: &Ring| (r.round[k] > 0) == (k == 0);
        let high = |r: &Ring| r.path.iter().map(|q| q.1[m]).sum::<f64>() / r.path.len() as f64;
        let (low, mut tops): (Vec<Ring>, Vec<Ring>) = rings.drain(..).partition(up);
        let mut out = Vec::new();
        for a in low {
            let above = |b: &Ring| match period[m] {
                Some(t) => (high(b) - high(&a)).rem_euclid(t),
                None => high(b) - high(&a),
            };
            let next = (tops.iter().enumerate())
                .filter(|(_, b)| above(b) > 0.0)
                .min_by(|x, y| above(x.1).total_cmp(&above(y.1)))
                .map(|(i, _)| i);
            match next {
                Some(i) => {
                    let mut b = tops.remove(i);
                    if let Some(t) = period[m] {
                        let by = t * ((high(&a) + above(&b) - high(&b)) / t).round();
                        b.path.iter_mut().for_each(|q| q.1[m] += by);
                    }
                    out.push(self.joined(s, k, turn, &a, &b, others, tolerance)?);
                }
                None => out.push(self.capped(s, k, turn, &a, true, others, tolerance)?),
            }
        }
        for b in tops {
            out.push(self.capped(s, k, turn, &b, false, others, tolerance)?);
        }
        Ok(out)
    }

    /// A line in the parameters as an edge, and its places between the ends.
    fn seam(
        &mut self,
        s: &Surface,
        a: (usize, [f64; 2]),
        b: (usize, [f64; 2]),
        tolerance: f64,
    ) -> (usize, Path) {
        let at = |t: f64| [0, 1].map(|k| a.1[k] + (b.1[k] - a.1[k]) * t);
        let point = |t: f64| {
            let q = at(t);
            s.point(q[0], q[1])
        };
        let mut n = 1;
        while n < 512 {
            let off = (0..n).any(|i| {
                let t = |x: f64| (i as f64 + x) / n as f64;
                let (p, q) = (point(t(0.0)), point(t(1.0)));
                let d = v3::sub(q, p);
                let l = v3::dot(d, d).max(f64::MIN_POSITIVE);
                [0.25, 0.5, 0.75].iter().any(|&x| {
                    let c = v3::sub(point(t(x)), p);
                    let along = v3::scale(d, (v3::dot(c, d) / l).clamp(0.0, 1.0));
                    v3::dist(c, along) > tolerance
                })
            });
            if !off {
                break;
            }
            n *= 2;
        }
        let mut between = Vec::new();
        for i in 1..n {
            let t = i as f64 / n as f64;
            self.vertices.push(point(t));
            between.push((self.vertices.len() - 1, at(t)));
        }
        let mut run = vec![a.0];
        run.extend(between.iter().map(|b| b.0));
        run.push(b.0);
        self.edges.push(run);
        (self.edges.len() - 1, between)
    }

    /// The outline between two rings that go round opposite ways.
    #[allow(clippy::too_many_arguments)]
    fn joined(
        &mut self,
        s: &Surface,
        k: usize,
        turn: f64,
        a: &Ring,
        b: &Ring,
        others: &[Path],
        tolerance: f64,
    ) -> Result<(Path, Vec<usize>), String> {
        let by = turn * f64::from(a.round[k]);
        let fold = |x: f64, near: f64| x - turn * ((x - near) / turn).round();
        let seamed = matches!(s, Surface::Nurbs(_));
        let tries = if seamed { 1 } else { a.path.len().min(64) };
        let mut lines: Vec<Vec<[f64; 2]>> = others.iter().map(|o| places(o, None)).collect();
        for r in [a, b] {
            let end = [0, 1].map(|j| {
                let t = if j == k { turn } else { 0.0 };
                r.path[0].1[j] + t * f64::from(r.round[k])
            });
            lines.push(places(&r.path, Some(end)));
        }
        for t in 0..tries {
            let i = t * a.path.len() / tries;
            let from = a.path[i].1;
            let Some(j) = (0..b.path.len()).min_by(|&x, &y| {
                let far = |j: usize| (fold(b.path[j].1[k], from[k]) - from[k]).abs();
                far(x).total_cmp(&far(y))
            }) else {
                break;
            };
            // The seam, seen where the first ring starts.
            let mut to = b.path[j].1;
            to[k] = fold(to[k], from[k]);
            if crosses(from, to, &lines, k, turn) {
                continue;
            }
            let (e, line) = self.seam(s, (a.path[i].0, from), (b.path[j].0, to), tolerance);
            let on = |q: [f64; 2], x: f64| {
                let mut q = q;
                q[k] += x;
                q
            };
            let mut path = rolled(&a.path, i, k, by);
            path.extend(line.iter().map(|&(v, q)| (v, on(q, by))));
            let shift = to[k] + by - b.path[j].1[k];
            let back = rolled(&b.path, j, k, -by);
            path.extend(back.into_iter().map(|(v, q)| (v, on(q, shift))));
            path.extend(line.into_iter().rev());
            return Ok((path, vec![e]));
        }
        Err("no way from one of its rings to the next".into())
    }

    /// The outline between a ring and the end of the surface above or below it,
    /// where that is one point.
    #[allow(clippy::too_many_arguments)]
    fn capped(
        &mut self,
        s: &Surface,
        k: usize,
        turn: f64,
        a: &Ring,
        above: bool,
        others: &[Path],
        tolerance: f64,
    ) -> Result<(Path, Vec<usize>), String> {
        let end = match s {
            Surface::Sphere { .. } => Some(if above { 0.5 * PI } else { -0.5 * PI }),
            Surface::Cone { .. } if !above => Some(0.0),
            Surface::Nurbs(n) => {
                let (d, e) = (n.domain_u(), n.domain_v());
                let (own, other) = if k == 0 { (d, e) } else { (e, d) };
                let x = if above { other.1 } else { other.0 };
                let at = |t: f64| {
                    let y = own.0 + (own.1 - own.0) * t;
                    if k == 0 {
                        n.point(y, x)
                    } else {
                        n.point(x, y)
                    }
                };
                let one = (1..8).all(|i| v3::dist(at(0.0), at(f64::from(i) / 8.0)) <= tolerance);
                one.then_some(x)
            }
            _ => None,
        };
        let end = end.ok_or("a ring round a surface that goes on without an end")?;
        let m = 1 - k;
        let by = turn * f64::from(a.round[k]);
        let lines: Vec<Vec<[f64; 2]>> = others.iter().map(|o| places(o, None)).collect();
        let seamed = matches!(s, Surface::Nurbs(_));
        let tries = if seamed { 1 } else { a.path.len().min(64) };
        for t in 0..tries {
            let i = t * a.path.len() / tries;
            let from = a.path[i].1;
            let mut to = from;
            to[m] = end;
            if crosses(from, to, &lines, k, turn) {
                continue;
            }
            self.vertices.push(s.point(to[0], to[1]));
            let pole = self.vertices.len() - 1;
            let (e, line) = self.seam(s, (a.path[i].0, from), (pole, to), tolerance);
            let on = |mut q: [f64; 2], x: f64| {
                q[k] += x;
                q
            };
            let mut path = rolled(&a.path, i, k, by);
            path.extend(line.iter().map(|&(v, q)| (v, on(q, by))));
            path.extend((0..=3).map(|i| (pole, on(to, by * (1.0 - f64::from(i) / 3.0)))));
            path.extend(line.into_iter().rev());
            return Ok((path, vec![e]));
        }
        Err("no way from its ring to the end of its surface".into())
    }

    /// The outline of a whole surface that closes on itself.
    fn all_of(
        &mut self,
        s: &Surface,
        others: &[Path],
        tolerance: f64,
    ) -> Result<(Path, Vec<usize>), String> {
        let open = "a face with no outline, on a surface that is not closed";
        let [pu, pv] = closure(s);
        let turn = pu.ok_or(open)?;
        let lines: Vec<Vec<[f64; 2]>> = others.iter().map(|o| places(o, None)).collect();
        let (from, to, tries) = match s {
            Surface::Sphere { .. } => (-0.5 * PI, 0.5 * PI, 64),
            Surface::Torus { .. } => (0.0, TAU, 64),
            Surface::Nurbs(n) => (n.domain_v().0, n.domain_v().1, 1),
            _ => return Err(open.into()),
        };
        let start = match s {
            Surface::Nurbs(n) => n.domain_u().0,
            _ => 0.0,
        };
        for t in 0..tries {
            let step = turn * f64::from(t) / f64::from(tries);
            let u = start + step;
            // For a torus both of its seams move.
            let low = from + if pv.is_some() && tries > 1 { step } else { 0.0 };
            let (a, b) = ([u, low], [u, low + to - from]);
            let across = [u + turn, low];
            if crosses(a, b, &lines, 0, turn)
                || (pv.is_some() && crosses(a, across, &lines, 0, turn))
            {
                continue;
            }
            let end = |x: f64| {
                let first = s.point(start, x);
                let q = |i: i32| s.point(start + turn * f64::from(i) / 8.0, x);
                (1..8).all(|i| v3::dist(q(i), first) <= 0.1 * tolerance)
            };
            self.vertices.push(s.point(u, low));
            let one = self.vertices.len() - 1;
            let on = |v: (usize, [f64; 2]), x: f64, y: f64| (v.0, [v.1[0] + x, v.1[1] + y]);
            if pv.is_some() {
                let high = to - from;
                let (e, side) = self.seam(s, (one, a), (one, b), tolerance);
                let (f, base) = self.seam(s, (one, a), (one, across), tolerance);
                let mut path = vec![(one, a)];
                path.extend(&base);
                path.push((one, across));
                path.extend(side.iter().map(|&v| on(v, turn, 0.0)));
                path.push((one, [across[0], b[1]]));
                path.extend(base.iter().rev().map(|&v| on(v, 0.0, high)));
                path.push((one, b));
                path.extend(side.iter().rev());
                return Ok((path, vec![e, f]));
            }
            if !(end(from) && end(to)) {
                return Err(open.into());
            }
            self.vertices.push(s.point(u, to));
            let two = self.vertices.len() - 1;
            let (e, side) = self.seam(s, (one, a), (two, b), tolerance);
            let row = |v: usize, q: [f64; 2], way: f64| {
                (0..=3).map(move |i| (v, [q[0] + way * turn * f64::from(i) / 3.0, q[1]]))
            };
            let mut path: Path = row(one, a, 1.0).collect();
            path.extend(side.iter().map(|&v| on(v, turn, 0.0)));
            path.extend(row(two, [u + turn, to], -1.0));
            path.extend(side.iter().rev());
            return Ok((path, vec![e]));
        }
        Err("no way round the holes in it".into())
    }
}

/// Points along a straight edge that a spline ends at, without its own ends.
pub(crate) fn between(p: V3, q: V3) -> impl Iterator<Item = V3> {
    const PARTS: usize = 32;
    (1..PARTS).map(move |k| {
        let t = k as f64 / PARTS as f64;
        [0, 1, 2].map(|k| p[k] + (q[k] - p[k]) * t)
    })
}

fn closure(s: &Surface) -> [Option<f64>; 2] {
    let (u, v) = s.closure();
    [u, v]
}

/// A ring from one of its places, all the way round and there again.
fn rolled(path: &Path, from: usize, k: usize, by: f64) -> Path {
    let n = path.len();
    (0..=n)
        .map(|i| {
            let (v, mut q) = path[(from + i) % n];
            if from + i >= n {
                q[k] += by;
            }
            (v, q)
        })
        .collect()
}

fn places(path: &Path, end: Option<[f64; 2]>) -> Vec<[f64; 2]> {
    let mut out: Vec<[f64; 2]> = path.iter().map(|q| q.1).collect();
    out.push(end.unwrap_or(out[0]));
    out
}

/// Whether a line crosses any of some others, on any turn of parameter `k`.
/// Where it only ends on one it does not.
fn crosses(a: [f64; 2], b: [f64; 2], lines: &[Vec<[f64; 2]>], k: usize, turn: f64) -> bool {
    let side = |p: [f64; 2], q: [f64; 2], r: [f64; 2]| {
        (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0])
    };
    let size = (b[0] - a[0]).hypot(b[1] - a[1]);
    lines.iter().any(|l| {
        l.windows(2).any(|w| {
            let near = ((w[0][k] - a[k]) / turn).round();
            [-1.0, 0.0, 1.0].iter().any(|t| {
                let on = |mut q: [f64; 2]| {
                    q[k] -= turn * (near + t);
                    q
                };
                let (c, d) = (on(w[0]), on(w[1]));
                let small = 1e-9 * size * (size + (d[0] - c[0]).hypot(d[1] - c[1]));
                let (p, q) = (side(a, b, c), side(a, b, d));
                let (r, s) = (side(c, d, a), side(c, d, b));
                if [r, s].iter().any(|x| x.abs() <= small) {
                    return false;
                }
                p * q <= 0.0 && r * s < 0.0
            })
        })
    })
}

fn area(path: &Path) -> f64 {
    let n = path.len();
    let turn = |i: usize| {
        let (a, b) = (path[i].1, path[(i + 1) % n].1);
        a[0] * b[1] - a[1] * b[0]
    };
    (0..n).map(turn).sum()
}

fn inside(ring: &[[f64; 2]], p: [f64; 2]) -> bool {
    let n = ring.len();
    (0..n).fold(false, |is, i| {
        let (a, b) = (ring[i], ring[(i + 1) % n]);
        let over = (a[1] > p[1]) != (b[1] > p[1]);
        is != (over && p[0] < a[0] + (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]))
    })
}

fn as_loop(path: Path) -> TrimLoop {
    let (v, uv) = path.into_iter().unzip();
    outline(v, uv)
}
