//! Sheets trimmed where they cross, and the spaces they close off.
//!
//! Sheets that run on past each other enclose a solid as surely as ones that
//! meet at their edges, only nobody has cut them there yet. [`enclose`] does:
//! every face of every sheet is cut by those of the others, and the pieces that
//! bound a space make its solid. What hangs over bounds nothing and is gone.
//!
//! # How a space is found
//!
//! Each piece has two sides. Going round an edge, the side of one piece that
//! faces the next looks onto the same space as the side of the next facing back,
//! so a walk round every edge joins the sides that see each other. A piece that
//! ends at an edge by itself sees its own back there, and once its two sides are
//! one it separates nothing, nor does anything that hangs on it: there is no
//! trimming of what is loose, it drops out. The sides left make shells, one for
//! each space and one for what is outside.

use super::*;
use crate::nurbs::{v3, V3};

/// Which face, of which of the sheets given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct At {
    pub sheet: usize,
    pub face: usize,
}

impl std::fmt::Display for At {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "face {} of sheet {}", self.face, self.sheet)
    }
}

/// Why sheets could not be cut by each other, or enclose nothing.
#[derive(Debug, Clone, PartialEq)]
pub enum EncloseError {
    Empty,
    /// The tolerance is no size.
    Size(f64),
    /// A sheet with a face that cannot be laid out flat in its parameters.
    Layout(usize),
    /// Two that touch without crossing, somewhere inside both.
    Tangent(At, At),
    /// Two that lie on each other.
    Overlap(At, At),
    /// The line along which two cross was lost before it came to an edge.
    Lost(At, At),
    /// A face that could not be cut, or filled.
    Face(At),
    /// No space is closed off: somewhere the sheets do not reach each other.
    Nothing,
    /// There are only so many spaces.
    Space(usize),
    /// The pieces chosen make no proper body, as two spaces that meet only
    /// along a line do not.
    Body(Declined),
}

impl std::fmt::Display for EncloseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        use EncloseError::*;
        match self {
            Empty => write!(f, "there are no sheets"),
            Size(s) => write!(f, "a tolerance cannot be {s}"),
            Layout(i) => write!(f, "a face of sheet {i} cannot be laid out"),
            Tangent(a, b) => write!(f, "{a} and {b} touch without crossing"),
            Overlap(a, b) => write!(f, "{a} and {b} lie on each other"),
            Lost(a, b) => write!(f, "where {a} and {b} cross could not be followed"),
            Face(a) => write!(f, "{a} could not be cut"),
            Nothing => write!(f, "the sheets close off no space: they leave a way out"),
            Space(n) => write!(f, "there are only {n} spaces"),
            Body(d) => write!(f, "the pieces make no proper body: {d:?}"),
        }
    }
}
impl std::error::Error for EncloseError {}

/// The spaces some sheets close off, the largest first.
pub struct Enclosed {
    work: Work,
    /// The space on the front and on the back of each piece.
    onto: Vec<[Option<usize>; 2]>,
    volumes: Vec<f64>,
}

impl Enclosed {
    /// How many there are.
    pub fn spaces(&self) -> usize {
        self.volumes.len()
    }

    /// About how large each is.
    pub fn volumes(&self) -> &[f64] {
        &self.volumes
    }

    /// Everything enclosed as one solid, without the walls between.
    pub fn solid(&self) -> Result<Body, EncloseError> {
        self.space(&(0..self.spaces()).collect::<Vec<_>>())
    }

    /// Some of the spaces as one solid, without the walls between them.
    pub fn space(&self, which: &[usize]) -> Result<Body, EncloseError> {
        let n = self.spaces();
        if which.is_empty() || which.iter().any(|&i| i >= n) {
            return Err(EncloseError::Space(n));
        }
        let mut kept = Vec::new();
        for (piece, onto) in self.work.pieces.iter().zip(&self.onto) {
            let [front, back] = onto.map(|s| s.is_some_and(|s| which.contains(&s)));
            if front != back {
                // Out is away from the space.
                kept.push(Kept {
                    patch: piece.patch,
                    flip: self.work.patches[piece.patch].flipped ^ front,
                    rings: piece.cell.rings.clone(),
                });
            }
        }
        self.work
            .body(kept, Sheets::Closed)
            .map_err(EncloseError::Body)
    }
}

/// Cuts sheets where they cross and finds the spaces they close off.
///
/// The sheets may run past each other, meet at their edges or stop at another;
/// what hangs over is left out. Points within `tolerance` of each other are one,
/// and curves are followed within it, so sheets made with [`Body::sheet`] want
/// the same.
///
/// The faces of one sheet are taken to meet each other only at its edges.
///
/// ```
/// use threers::brep::{enclose, Body};
/// use threers::nurbs::construct::{cylinder, plane};
///
/// // A tube and two sheets right through it.
/// let tube = cylinder([0.0, 0.0, -2.0], [0.0, 0.0, 1.0], 1.0, 4.0);
/// let low = plane([-3.0, -3.0, -1.0], [6.0, 0.0, 0.0], [0.0, 6.0, 0.0]);
/// let high = plane([-3.0, -3.0, 0.5], [6.0, 0.0, 1.0], [0.0, 6.0, 0.0]);
/// let sheets = [tube, low, high].map(|s| Body::sheet(&s, 1e-3));
/// let solid = enclose(&sheets, 1e-3)?.solid()?;
/// assert_eq!(solid.faces().len(), 3);
/// assert!(solid.is_valid_solid(1e-3));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn enclose(sheets: &[Body], tolerance: f64) -> Result<Enclosed, EncloseError> {
    let mut work = Work::new(sheets, tolerance)?;
    work.cut(|_| true)?;
    work.lone()?;
    work.spaces()
}

impl Body {
    /// This sheet cut where `others` cross it: a body for each part, open along
    /// the cuts. One nothing cuts through comes back as it is, in one part.
    pub fn split(&self, others: &[Body], tolerance: f64) -> Result<Vec<Body>, EncloseError> {
        let mut sheets = vec![self.clone()];
        sheets.extend_from_slice(others);
        let mut work = Work::new(&sheets, tolerance)?;
        work.cut(|sheet| sheet == 0)?;
        work.parts()
    }
}

struct Piece {
    patch: usize,
    cell: Cell,
}

struct Work {
    patches: Vec<Patch>,
    at: Vec<At>,
    origins: Origins,
    pool: Pool,
    pieces: Vec<Piece>,
    tolerance: f64,
    size: f64,
}

/// A piece going along a side: which, in the direction of the side or against
/// it, and that stretch in its parameters.
#[derive(Clone, Copy)]
struct Use {
    piece: usize,
    along: bool,
    uv: [P2; 2],
}

fn find(g: &mut [usize], mut x: usize) -> usize {
    while g[x] != x {
        g[x] = g[g[x]];
        x = g[x];
    }
    x
}

fn join(g: &mut [usize], a: usize, b: usize) {
    let (a, b) = (find(g, a), find(g, b));
    g[a] = b;
}

/// A body whose flat splines are planes, which the kernel knows more about.
fn plain(body: &Body) -> Body {
    let mut surfaces = body.surfaces().to_vec();
    let mut faces = body.faces().to_vec();
    let mut edges = body.edges().to_vec();
    for f in &mut faces {
        let Surface::Nurbs(n) = &body.surfaces()[f.surface] else {
            continue;
        };
        let (nu, nv) = (n.n_u(), n.n_v());
        let net: Vec<V3> = (0..nu * nv)
            .map(|i| n.control_point(i / nv, i % nv))
            .collect();
        let far = |p: V3| {
            let at = |a: &&V3, b: &&V3| v3::dist(p, **a).total_cmp(&v3::dist(p, **b));
            net.iter().max_by(at).copied().unwrap_or(p)
        };
        let a = far(net[0]);
        let b = far(a);
        let size = v3::dist(a, b);
        let Some(x) = v3::normalize(v3::sub(b, a)) else {
            continue;
        };
        let across = |p: V3| {
            let d = v3::sub(p, a);
            v3::sub(d, v3::scale(x, v3::dot(d, x)))
        };
        let by = |p: &&V3, q: &&V3| v3::norm(across(**p)).total_cmp(&v3::norm(across(**q)));
        let Some(y) = net.iter().max_by(by).map(|p| across(*p)) else {
            continue;
        };
        let Some(normal) = v3::normalize(v3::cross(x, y)).filter(|_| v3::norm(y) > 1e-9 * size)
        else {
            continue;
        };
        let level = |p: &V3| v3::dot(v3::sub(*p, a), normal).abs() <= 1e-10 * size;
        if !net.iter().all(level) {
            continue;
        }
        // Its outline without a seam, which a flat face has none of.
        let once = |e: &usize| f.edges.iter().filter(|x| *x == e).count() == 1;
        let own: Vec<usize> = f.edges.iter().copied().filter(once).collect();
        if own.is_empty() {
            continue;
        }
        let plane = Surface::plane(a, normal);
        let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        for &v in own.iter().flat_map(|&e| &body.edges()[e].vertices) {
            let (u, v) = plane.invert(body.vertices()[v]).unwrap_or_default();
            for (k, x) in [u, v].into_iter().enumerate() {
                (lo[k], hi[k]) = (lo[k].min(x), hi[k].max(x));
            }
        }
        surfaces.push(plane);
        let (old, new) = (f.surface, surfaces.len() - 1);
        for &e in &own {
            let s = &mut edges[e].surfaces;
            if s.0 == s.1 {
                *s = (new, new);
            } else if s.0 == old {
                s.0 = new;
            } else {
                s.1 = new;
            }
        }
        *f = Face {
            surface: new,
            edges: own,
            flipped: f.flipped,
            u_range: (lo[0], hi[0]),
            v_range: (lo[1], hi[1]),
            u_wraps: false,
            v_wraps: false,
            loops: None,
        };
    }
    Body::from_parts(surfaces, body.vertices().to_vec(), edges, faces)
}

/// The stretches of `f`'s outline that lie on `g`. Where one only goes through
/// the other it is on it for a moment, which is none.
fn resting(f: &Patch, g: &Patch, tolerance: f64) -> Vec<Vec<V3>> {
    let near = |p: V3| (0..3).all(|k| p[k] >= g.lo[k] - tolerance && p[k] <= g.hi[k] + tolerance);
    let on = |p: V3| {
        near(p)
            && match g.plane {
                Some((o, n)) => v3::dot(n, v3::sub(p, o)).abs() <= tolerance,
                None => g
                    .uv(p)
                    .is_some_and(|q| v3::dist(g.point(q), p) <= tolerance),
            }
            && g.holds(p, tolerance)
    };
    let size = (0..3).map(|k| g.hi[k] - g.lo[k]).fold(0.0, f64::max);
    let step = (0.02 * size).max(8.0 * tolerance);
    let mut out = Vec::new();
    for ring in &f.rings3 {
        let n = ring.len();
        let mut runs: Vec<Vec<V3>> = Vec::new();
        let mut run: Vec<V3> = Vec::new();
        let first = on(ring[0]);
        let mut before = (ring[0], first);
        if first {
            run.push(ring[0]);
        }
        let mut whole = first;
        for i in 0..n {
            let (a, b) = (ring[i], ring[(i + 1) % n]);
            let cuts = ((v3::dist(a, b) / step).ceil() as usize).clamp(1, 256);
            for j in 1..=cuts {
                let p = if j == cuts {
                    b
                } else {
                    lerp3(a, b, j as f64 / cuts as f64)
                };
                let here = on(p);
                if here != before.1 {
                    whole = false;
                    let (mut x, mut y) = (before.0, p);
                    for _ in 0..50 {
                        let m = lerp3(x, y, 0.5);
                        if on(m) == before.1 {
                            x = m;
                        } else {
                            y = m;
                        }
                    }
                    // Not a hair round the corner, where it is still within
                    // the tolerance of the other's edge.
                    let slight = |p: V3, q: V3| v3::dist(p, q) <= 4.0 * tolerance;
                    if here {
                        if !(slight(y, b) && on(b)) {
                            run.push(y);
                        }
                    } else {
                        if !run.last().is_some_and(|p| slight(*p, x)) {
                            run.push(x);
                        }
                        runs.push(std::mem::take(&mut run));
                    }
                }
                if here && j == cuts {
                    run.push(b);
                }
                before = (p, here);
            }
        }
        if run.len() > 1 {
            runs.push(run);
        }
        if first && !whole && runs.len() > 1 {
            // It began in the middle of one.
            let mut last = runs.pop().unwrap_or_default();
            last.extend(runs[0].iter().skip(1));
            runs[0] = last;
        }
        for r in runs {
            let long: f64 = r.windows(2).map(|w| v3::dist(w[0], w[1])).sum();
            if r.len() < 2 || long < 32.0 * tolerance && !whole {
                continue;
            }
            let along = g.rings3.iter().find_map(|g| along_ring(&r, g, tolerance));
            out.push(along.unwrap_or(r));
        }
    }
    out
}

/// The points of a curve that it takes to stay within `off` of it. A traced one
/// has many more, and where it runs into another those close together weld to it
/// one after the other, each a little further away.
fn thinned(run: &[V3], off: f64) -> Vec<V3> {
    let mut keep = vec![false; run.len()];
    let last = run.len() - 1;
    (keep[0], keep[last], keep[last / 2]) = (true, true, true);
    let mut todo = vec![(0, last / 2), (last / 2, last)];
    while let Some((a, b)) = todo.pop() {
        let far = |i: &usize| to_polyline(run[*i], &[run[a], run[b]]);
        let most = (a + 1..b).max_by(|i, j| far(i).total_cmp(&far(j)));
        if let Some(m) = most.filter(|m| far(m) > off) {
            keep[m] = true;
            todo.extend([(a, m), (m, b)]);
        }
    }
    let all = run.iter().zip(keep);
    all.filter(|(_, k)| *k).map(|(p, _)| *p).collect()
}

impl Work {
    fn new(sheets: &[Body], tolerance: f64) -> Result<Work, EncloseError> {
        if !(tolerance > 0.0 && tolerance.is_finite()) {
            return Err(EncloseError::Size(tolerance));
        }
        // Where two run into each other a point can be off by two welds and a
        // little: at a third, that is within what was asked for.
        let tolerance = tolerance / 3.0;
        let sheets: Vec<Body> = sheets.iter().map(|b| plain(&b.off_seams())).collect();
        if sheets.iter().all(|b| b.faces().is_empty()) {
            return Err(EncloseError::Empty);
        }
        let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for p in sheets.iter().flat_map(|b| b.vertices()) {
            for k in 0..3 {
                (lo[k], hi[k]) = (lo[k].min(p[k]), hi[k].max(p[k]));
            }
        }
        let size = (0..3).map(|k| hi[k] - lo[k]).fold(tolerance, f64::max);
        let mut fine = sheets.clone();
        for (i, b) in fine.iter_mut().enumerate() {
            if is_flat(b) {
                continue;
            }
            b.refine_edges(tolerance * 0.25);
            for (_, other) in sheets.iter().enumerate().filter(|(j, _)| *j != i) {
                b.meet(other, tolerance);
            }
        }
        let (mut all, mut at) = (Vec::new(), Vec::new());
        for (sheet, b) in fine.iter().enumerate() {
            let own = patches(b, tolerance).ok_or(EncloseError::Layout(sheet))?;
            at.extend((0..own.len()).map(|face| At { sheet, face }));
            all.extend(own);
        }
        let origins = Origins::of(&fine.iter().collect::<Vec<_>>(), tolerance);
        let mut pool = Pool::new(tolerance);
        for p in all.iter().flat_map(|f| f.rings3.iter().flatten()) {
            pool.id(*p);
        }
        Ok(Work {
            patches: all,
            at,
            origins,
            pool,
            pieces: Vec::new(),
            tolerance,
            size,
        })
    }

    /// The curves along which two faces cut each other.
    fn meeting(&self, i: usize, j: usize) -> Result<Vec<Vec<V3>>, EncloseError> {
        let (f, g, tolerance) = (&self.patches[i], &self.patches[j], self.tolerance);
        let (a, b) = (self.at[i], self.at[j]);
        if !boxes_meet((f.lo, f.hi), (g.lo, g.hi), tolerance) {
            return Ok(Vec::new());
        }
        let mut cuts = resting(f, g, tolerance);
        cuts.extend(resting(g, f, tolerance));
        let curves = if f.plane.is_some() && g.plane.is_some() {
            match plane_section(f, g, tolerance) {
                Section::Cuts(c, _) => {
                    cuts.extend(c);
                    return Ok(cuts);
                }
                _ => return Ok(cuts),
            }
        } else {
            match ssi(&f.surface, &g.surface) {
                SsiResult::Disjoint | SsiResult::Coincident { .. } => return Ok(cuts),
                SsiResult::Curves(c) => c,
                SsiResult::Unknown => {
                    let lo = [0, 1, 2].map(|k| f.lo[k].max(g.lo[k]));
                    let hi = [0, 1, 2].map(|k| f.hi[k].min(g.hi[k]));
                    march(&f.surface, &g.surface, (lo, hi), tolerance * 0.25)
                }
            }
        };
        let lo = [0, 1, 2].map(|k| f.lo[k].max(g.lo[k]));
        let hi = [0, 1, 2].map(|k| f.hi[k].min(g.hi[k]));
        let strip = self.strip();
        let rests = cuts.clone();
        let beside = |run: &[V3], far: f64| {
            let off = |p: &V3| {
                let each = rests.iter().map(|r| to_polyline(*p, r));
                each.fold(f64::INFINITY, f64::min)
            };
            run.iter().all(|p| off(p) <= far)
        };
        for c in &curves {
            let Some((pts, closed)) = polyline(c, lo, hi, tolerance) else {
                continue;
            };
            let pts = f.with_seams(pts, closed, &g.surface, tolerance);
            let pts = g.with_seams(pts, closed, &f.surface, tolerance);
            for run in clip(&pts, closed, f, g, tolerance) {
                if beside(&run, 4.0 * tolerance) {
                    continue;
                }
                match touch(&run, f, g) {
                    Touch::Crosses => {}
                    _ if beside(&run, strip) => continue,
                    // Resting on each other along a line cuts neither.
                    Touch::AllAlong => continue,
                    Touch::Somewhere if nested(&run, f, g, tolerance).is_some() => continue,
                    Touch::Somewhere => return Err(EncloseError::Tangent(a, b)),
                }
                let n = run.len() - 1;
                let shut = v3::dist(run[0], run[n]) <= tolerance;
                let ends = [run[0], run[n]];
                let stops = |p: V3| {
                    [f, g].iter().any(|x| {
                        x.uv(p).is_some_and(|q| {
                            let q = x.images(q).into_iter();
                            q.map(|q| ring_distance(&x.rings2, q))
                                .fold(f64::INFINITY, f64::min)
                                <= 4.0 * tolerance
                        })
                    })
                };
                if !shut && !ends.into_iter().all(stops) {
                    return Err(EncloseError::Lost(a, b));
                }
                cuts.push(thinned(&run, 0.1 * tolerance));
            }
        }
        Ok(cuts)
    }

    /// Cuts the faces of the sheets asked for by those of all the others.
    fn cut(&mut self, wanted: impl Fn(usize) -> bool) -> Result<(), EncloseError> {
        let n = self.patches.len();
        let mut cuts: Vec<Vec<Vec<V3>>> = vec![Vec::new(); n];
        for i in 0..n {
            for j in i + 1..n {
                let (a, b) = (self.at[i].sheet, self.at[j].sheet);
                if a == b || !(wanted(a) || wanted(b)) {
                    continue;
                }
                for c in self.meeting(i, j)? {
                    cuts[i].push(c.clone());
                    cuts[j].push(c);
                }
            }
        }
        for (i, cuts) in cuts.iter().enumerate() {
            if !wanted(self.at[i].sheet) {
                continue;
            }
            let own = cells(
                &self.patches[i],
                i,
                cuts,
                &mut self.pool,
                true,
                self.tolerance,
            )
            .map_err(|_| EncloseError::Face(self.at[i]))?;
            if own.is_empty() {
                return Err(EncloseError::Face(self.at[i]));
            }
            let own = own.into_iter().map(|cell| Piece { patch: i, cell });
            self.pieces.extend(own);
        }
        Ok(())
    }

    /// Which pieces go along each side, with every side cut at every point on
    /// it, by its two points.
    fn sides(&self) -> HashMap<(usize, usize), Vec<Use>> {
        let slits = |p: &'_ Piece| p.cell.slits.clone();
        let own: Vec<Vec<[Node; 2]>> = self.pieces.iter().map(slits).collect();
        let rings = self.pieces.iter().zip(&own).flat_map(|(p, s)| {
            let rings = p.cell.rings.iter().map(|r| r.as_slice());
            rings.chain(s.iter().map(|s| s.as_slice()))
        });
        let splitter = Splitter::new(rings.clone(), &self.pool.points, self.tolerance, true);
        let mut out: HashMap<(usize, usize), Vec<Use>> = HashMap::new();
        for (piece, (p, slits)) in self.pieces.iter().zip(&own).enumerate() {
            // A slit is gone along on both its sides.
            let rings = p.cell.rings.iter().map(|r| r.as_slice());
            for ring in rings.chain(slits.iter().map(|s| s.as_slice())) {
                let ring = splitter.split(ring);
                for (k, a) in ring.iter().enumerate() {
                    let b = ring[(k + 1) % ring.len()];
                    if a.point == b.point {
                        continue;
                    }
                    let key = (a.point.min(b.point), a.point.max(b.point));
                    out.entry(key).or_default().push(Use {
                        piece,
                        along: a.point < b.point,
                        uv: [a.uv, b.uv],
                    });
                }
            }
        }
        out
    }

    /// Leaves one of two pieces that are the same, where flat sheets lie on
    /// each other, and refuses those that only overlap.
    fn lone(&mut self) -> Result<(), EncloseError> {
        let mut around: Vec<Vec<(usize, usize)>> = vec![Vec::new(); self.pieces.len()];
        for (key, uses) in self.sides() {
            uses.iter().for_each(|u| around[u.piece].push(key));
        }
        around.iter_mut().for_each(|a| a.sort_unstable());
        let mut gone = vec![false; self.pieces.len()];
        for i in 0..self.pieces.len() {
            let probe = self.pieces[i].cell.probe;
            let at = self.at[self.pieces[i].patch];
            for (j, f) in self.patches.iter().enumerate() {
                let t = self.tolerance;
                let out = (0..3).any(|k| probe[k] < f.lo[k] - t || probe[k] > f.hi[k] + t);
                if gone[i] || out || self.at[j].sheet == at.sheet || !f.interior(probe, t) {
                    continue;
                }
                let twin =
                    |k: &usize| *k != i && self.pieces[*k].patch == j && around[*k] == around[i];
                match (0..self.pieces.len()).find(twin) {
                    Some(k) => gone[i] = !gone[k],
                    // Its twin, once dropped, leaves nothing to be on.
                    None => return Err(EncloseError::Overlap(at, self.at[j])),
                }
            }
        }
        let mut gone = gone.into_iter();
        self.pieces.retain(|_| !gone.next().unwrap_or(false));
        Ok(())
    }

    /// Which way a piece goes off from a side, `h` along it, as an angle about
    /// the side.
    fn angle(&self, u: &Use, frame: [V3; 2], h: f64) -> Option<f64> {
        let piece = &self.pieces[u.piece];
        let f = &self.patches[piece.patch];
        let [a, b] = u.uv;
        let d = sub2(b, a);
        let l = len2(d);
        if l <= 0.0 {
            return None;
        }
        let left = [-d[1] / l, d[0] / l];
        let m = [0, 1].map(|k| 0.5 * (a[k] + b[k]));
        let from = f.point(m);
        let rings: Vec<Vec<P2>> = piece
            .cell
            .rings
            .iter()
            .map(|r| r.iter().map(|n| n.uv).collect())
            .collect();
        // No further than the piece goes.
        let mut h = h;
        for _ in 0..12 {
            let q = [m[0] + left[0] * h, m[1] + left[1] * h];
            if in_rings(&rings, q) {
                break;
            }
            h *= 0.5;
        }
        let q = [m[0] + left[0] * h, m[1] + left[1] * h];
        let w = v3::sub(f.point(q), from);
        let (x, y) = (v3::dot(w, frame[0]), v3::dot(w, frame[1]));
        (x.hypot(y) > 1e-3 * h).then(|| y.atan2(x))
    }

    /// How far from where two faces touch they are still together.
    fn strip(&self) -> f64 {
        (8.0 * self.tolerance * self.size).sqrt()
    }

    /// The pieces at a side in order round it. None where two that run into each
    /// other there are not told apart and the side is short: they part along the
    /// longer ones beside it, which say it better.
    fn round(&self, key: (usize, usize), uses: &[Use]) -> Result<Option<Vec<Use>>, EncloseError> {
        use std::f64::consts::{PI, TAU};
        if uses.len() < 3 {
            return Ok(Some(uses.to_vec()));
        }
        let face = |u: &Use| self.at[self.pieces[u.piece].patch];
        let failed = || EncloseError::Face(face(&uses[0]));
        let pts = &self.pool.points;
        let axis = v3::normalize(v3::sub(pts[key.1], pts[key.0])).ok_or_else(failed)?;
        let x = v3::normalize(crate::nurbs::construct::perpendicular(axis)).ok_or_else(failed)?;
        let frame = [x, v3::cross(axis, x)];
        let mut list = Vec::with_capacity(uses.len());
        for u in uses {
            match self.angle(u, frame, 1e-5 * self.size) {
                Some(a) => list.push((a, *u)),
                None if v3::dist(pts[key.0], pts[key.1]) <= self.strip() => return Ok(None),
                None => return Err(failed()),
            }
        }
        list.sort_by(|a, b| a.0.total_cmp(&b.0));
        // From behind the widest gap, so that none that go off together are
        // parted by where the angles start.
        let n = list.len();
        let gap = |i: usize| (list[i].0 - list[(i + n - 1) % n].0).rem_euclid(TAU);
        let start = (0..n).max_by(|&a, &b| gap(a).total_cmp(&gap(b)));
        list.rotate_left(start.unwrap_or(0));
        // Those that leave the same way are told apart by how they bend.
        let far = 4.0 * (self.tolerance * self.size).sqrt();
        let mut i = 0;
        while i < n {
            let mut j = i + 1;
            while j < n && (list[j].0 - list[j - 1].0).rem_euclid(TAU) < 0.02 {
                j += 1;
            }
            if j > i + 1 {
                let base = list[i].0;
                let mut bent = Vec::with_capacity(j - i);
                for (_, u) in &list[i..j] {
                    let a = self.angle(u, frame, far).ok_or_else(failed)?;
                    bent.push(((a - base + PI).rem_euclid(TAU) - PI, *u));
                }
                bent.sort_by(|a, b| a.0.total_cmp(&b.0));
                if let Some(w) = bent.windows(2).find(|w| w[1].0 - w[0].0 < 1e-3) {
                    if v3::dist(pts[key.0], pts[key.1]) <= self.strip() {
                        return Ok(None);
                    }
                    return Err(EncloseError::Tangent(face(&w[0].1), face(&w[1].1)));
                }
                for (to, (_, u)) in list[i..j].iter_mut().zip(bent) {
                    to.1 = u;
                }
            }
            i = j;
        }
        Ok(Some(list.into_iter().map(|l| l.1).collect()))
    }

    /// Joins the sides of the pieces that look onto the same space.
    fn spaces(self) -> Result<Enclosed, EncloseError> {
        let n = self.pieces.len();
        let sides = self.sides();
        let mut keys: Vec<(usize, usize)> = sides.keys().copied().collect();
        keys.sort_unstable();
        // Along a curve where the same pieces meet, its longest stretch speaks
        // for all: a short one says little of which way anything goes.
        let who = |k: &(usize, usize)| {
            let mut w: Vec<usize> = sides[k].iter().map(|u| u.piece).collect();
            w.sort_unstable();
            w
        };
        let mut curves: Vec<usize> = (0..keys.len()).collect();
        let mut at: HashMap<(usize, Vec<usize>), usize> = HashMap::new();
        for (i, k) in keys.iter().enumerate() {
            let who = who(k);
            for p in [k.0, k.1] {
                match at.get(&(p, who.clone())) {
                    Some(&j) => join(&mut curves, i, j),
                    None => {
                        at.insert((p, who.clone()), i);
                    }
                }
            }
        }
        let long = |i: usize| v3::dist(self.pool.points[keys[i].0], self.pool.points[keys[i].1]);
        let mut best: HashMap<usize, usize> = HashMap::new();
        for i in 0..keys.len() {
            let c = find(&mut curves, i);
            let b = best.entry(c).or_insert(i);
            if long(i) > long(*b) {
                *b = i;
            }
        }
        // Piece i has its front at 2i and its back at 2i + 1. The front is on
        // the left of a side it goes along, seen from the way the angles turn.
        let mut group: Vec<usize> = (0..2 * n).collect();
        let mut together: Vec<usize> = (0..n).collect();
        let mut chosen: Vec<usize> = best.into_values().collect();
        chosen.sort_unstable();
        for i in chosen {
            let Some(list) = self.round(keys[i], &sides[&keys[i]])? else {
                continue;
            };
            for (k, u) in list.iter().enumerate() {
                let v = list[(k + 1) % list.len()];
                let ahead = 2 * u.piece + usize::from(!u.along);
                let back = 2 * v.piece + usize::from(v.along);
                join(&mut group, ahead, back);
                join(&mut together, u.piece, v.piece);
            }
        }
        let mut shells: Vec<Vec<(usize, bool)>> = Vec::new();
        let mut number: HashMap<usize, usize> = HashMap::new();
        for i in 0..n {
            let [front, back] = [2 * i, 2 * i + 1].map(|x| find(&mut group, x));
            if front == back {
                continue;
            }
            for (g, front) in [(front, true), (back, false)] {
                let s = *number.entry(g).or_insert_with(|| {
                    shells.push(Vec::new());
                    shells.len() - 1
                });
                shells[s].push((i, front));
            }
        }
        if shells.is_empty() {
            return Err(EncloseError::Nothing);
        }
        let mut meshes: Vec<Vec<[V3; 3]>> = vec![Vec::new(); n];
        for &(i, _) in shells.iter().flatten() {
            if meshes[i].is_empty() {
                meshes[i] = self.mesh(i)?;
            }
        }
        let volume = |s: &Vec<(usize, bool)>| -> f64 {
            let o = self.pieces[s[0].0].cell.probe;
            let of = |i: usize| -> f64 {
                let one = |t: &[V3; 3]| {
                    let [a, b, c] = t.map(|p| v3::sub(p, o));
                    v3::dot(a, v3::cross(b, c)) / 6.0
                };
                meshes[i].iter().map(one).sum()
            };
            s.iter()
                .map(|&(i, front)| if front { -of(i) } else { of(i) })
                .sum()
        };
        let sizes: Vec<f64> = shells.iter().map(volume).collect();
        let mut order: Vec<usize> = (0..shells.len()).filter(|&s| sizes[s] > 0.0).collect();
        order.sort_by(|&a, &b| sizes[b].total_cmp(&sizes[a]));
        let mut volumes: Vec<f64> = order.iter().map(|&s| sizes[s]).collect();
        let mut onto = vec![[None; 2]; n];
        for (space, &s) in order.iter().enumerate() {
            for &(i, front) in &shells[s] {
                onto[i][usize::from(!front)] = Some(space);
            }
        }
        // Seen from outside, a shell is a hollow in the smallest space round it.
        for s in (0..shells.len()).filter(|&s| sizes[s] <= 0.0) {
            let (first, _) = shells[s][0];
            let own = find(&mut together, first);
            let p = self.pieces[first].cell.probe;
            let round = (0..order.len()).rev().find(|&k| {
                let shell = &shells[order[k]];
                let tris: Vec<[V3; 3]> = shell
                    .iter()
                    .flat_map(|&(i, _)| meshes[i].iter().copied())
                    .collect();
                find(&mut together, shell[0].0) != own && point_in_mesh(&tris, p)
            });
            if let Some(k) = round {
                volumes[k] += sizes[s];
                for &(i, front) in &shells[s] {
                    onto[i][usize::from(!front)] = Some(k);
                }
            }
        }
        if volumes.is_empty() {
            return Err(EncloseError::Nothing);
        }
        // The hollows may have changed which is the largest.
        let mut order: Vec<usize> = (0..volumes.len()).collect();
        order.sort_by(|&a, &b| volumes[b].total_cmp(&volumes[a]));
        let mut rank = vec![0; order.len()];
        for (r, &s) in order.iter().enumerate() {
            rank[s] = r;
        }
        for s in onto.iter_mut().flatten().flatten() {
            *s = rank[*s];
        }
        volumes.sort_by(|a, b| b.total_cmp(a));
        Ok(Enclosed {
            work: self,
            onto,
            volumes,
        })
    }

    /// A piece as triangles that turn to its front.
    fn mesh(&self, i: usize) -> Result<Vec<[V3; 3]>, EncloseError> {
        let piece = &self.pieces[i];
        let f = &self.patches[piece.patch];
        let failed = || EncloseError::Face(self.at[piece.patch]);
        let kept = Kept {
            patch: piece.patch,
            flip: f.flipped,
            rings: piece.cell.rings.clone(),
        };
        let body = self.body(vec![kept], Sheets::Open).map_err(|_| failed())?;
        let (mesh, report) = body.tessellate(self.tolerance.max(1e-4 * self.size));
        let (Some(p), Some(index)) = (mesh.get_attribute("position"), &mesh.index) else {
            return Err(failed());
        };
        if report.carried_through > 0 || report.triangles == 0 {
            return Err(failed());
        }
        let at = |v: u32| [0, 1, 2].map(|k| f64::from(p.array[3 * v as usize + k]));
        let all = index.as_chunks::<3>().0.iter();
        let mut tris: Vec<[V3; 3]> = all.map(|t| t.map(at)).collect();
        // By the largest of them, whose own normal is the surest.
        let normal = |t: &[V3; 3]| v3::cross(v3::sub(t[1], t[0]), v3::sub(t[2], t[0]));
        let size = |t: &&[V3; 3]| v3::norm(normal(t));
        let large = tris.iter().max_by(|a, b| size(a).total_cmp(&size(b)));
        let large = large.ok_or_else(failed)?;
        let middle = v3::scale(v3::add(v3::add(large[0], large[1]), large[2]), 1.0 / 3.0);
        let there = f
            .uv(middle)
            .and_then(|q| f.surface.normal(q[0] / f.scale[0], q[1] / f.scale[1]));
        if v3::dot(there.ok_or_else(failed)?, normal(large)) < 0.0 {
            tris.iter_mut().for_each(|t| t.swap(1, 2));
        }
        Ok(tris)
    }

    /// Pieces as a body, those of one face that nothing parts any more as one.
    fn body(&self, kept: Vec<Kept>, how: Sheets) -> Result<Body, Declined> {
        let all: Vec<&Patch> = self.patches.iter().collect();
        let kept = self.healed(kept);
        let kept = rejoin_seams(&all, kept, self.tolerance);
        assemble(
            &all,
            kept,
            &self.pool,
            &self.origins,
            Some(how),
            self.tolerance,
        )
    }

    fn healed(&self, kept: Vec<Kept>) -> Vec<Kept> {
        let rings = kept
            .iter()
            .flat_map(|k| k.rings.iter().map(|r| r.as_slice()));
        let splitter = Splitter::new(rings, &self.pool.points, self.tolerance, true);
        let mut uses: HashMap<(usize, usize), usize> = HashMap::new();
        let steps = |ring: &[Node]| -> Vec<(usize, usize)> {
            let ring = splitter.split(ring);
            let n = ring.len();
            (0..n)
                .map(|i| (ring[i].point, ring[(i + 1) % n].point))
                .map(|(a, b)| (a.min(b), a.max(b)))
                .collect()
        };
        for r in kept.iter().flat_map(|k| &k.rings) {
            steps(r)
                .into_iter()
                .for_each(|s| *uses.entry(s).or_default() += 1);
        }
        // Sides two pieces of a face have the opposite way, and nobody else.
        let place = |n: &Node| {
            let q = n.uv.map(|x| (x + 0.0).to_bits());
            (n.point, q[0], q[1])
        };
        let mut sides = HashMap::new();
        for (k, piece) in kept.iter().enumerate() {
            for (r, ring) in piece.rings.iter().enumerate() {
                for i in 0..ring.len() {
                    let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
                    sides.insert((piece.patch, piece.flip, place(&a), place(&b)), (k, r, i));
                }
            }
        }
        let mut group: Vec<usize> = (0..kept.len()).collect();
        let mut gone: HashSet<SideAt> = HashSet::new();
        for (&(patch, flip, a, b), &at) in &sides {
            let Some(&other) = sides.get(&(patch, flip, b, a)) else {
                continue;
            };
            let (k, r, i) = at;
            let ring = &kept[k].rings[r];
            let side = [ring[i], ring[(i + 1) % ring.len()]];
            if steps(&side).iter().all(|s| uses[s] == 2) {
                gone.insert(at);
                join(&mut group, k, other.0);
            }
        }
        if gone.is_empty() {
            return kept;
        }
        let mut out: Vec<Kept> = Vec::new();
        let mut merged: HashMap<usize, Vec<usize>> = HashMap::new();
        for k in 0..kept.len() {
            merged.entry(find(&mut group, k)).or_default().push(k);
        }
        let mut merged: Vec<Vec<usize>> = merged.into_values().collect();
        merged.sort_unstable();
        for list in merged {
            let mut left: Vec<(Node, Node)> = Vec::new();
            for &k in &list {
                for (r, ring) in kept[k].rings.iter().enumerate() {
                    let n = ring.len();
                    let own = (0..n).filter(|&i| !gone.contains(&(k, r, i)));
                    left.extend(own.map(|i| (ring[i], ring[(i + 1) % n])));
                }
            }
            let mut from: HashMap<_, Vec<usize>> = HashMap::new();
            for (i, s) in left.iter().enumerate() {
                from.entry(place(&s.0)).or_default().push(i);
            }
            let turn = |a: &Node, b: &Node| {
                let d = sub2(b.uv, a.uv);
                d[1].atan2(d[0])
            };
            let mut used = vec![false; left.len()];
            let mut rings: Vec<Vec<Node>> = Vec::new();
            for start in 0..left.len() {
                let mut ring = Vec::new();
                let mut at = Some(start);
                while let Some(i) = at.filter(|&i| !used[i]) {
                    used[i] = true;
                    let (a, b) = left[i];
                    ring.push(a);
                    // The next to the right of the way back.
                    let back = turn(&b, &a);
                    let sharp = |j: &usize| {
                        let t = (back - turn(&left[*j].0, &left[*j].1))
                            .rem_euclid(std::f64::consts::TAU);
                        if t < 1e-12 {
                            std::f64::consts::TAU
                        } else {
                            t
                        }
                    };
                    let next = from.get(&place(&b)).into_iter().flatten().copied();
                    at = next
                        .filter(|&j| !used[j])
                        .min_by(|a, b| sharp(a).total_cmp(&sharp(b)));
                }
                if ring.len() >= 3 {
                    rings.push(ring);
                }
            }
            let area = |r: &Vec<Node>| signed_area(&r.iter().map(|n| n.uv).collect::<Vec<_>>());
            rings.sort_by(|a, b| area(b).total_cmp(&area(a)));
            out.push(Kept {
                patch: kept[list[0]].patch,
                flip: kept[list[0]].flip,
                rings,
            });
        }
        out
    }

    /// The pieces of the first sheet, those that no cut parts together.
    fn parts(self) -> Result<Vec<Body>, EncloseError> {
        let mut group: Vec<usize> = (0..self.pieces.len()).collect();
        for uses in self.sides().values() {
            for (i, a) in uses.iter().enumerate() {
                for b in &uses[i + 1..] {
                    // Two of one face at one place in it are parted by a cut;
                    // at two places it is where the face meets itself.
                    let one = self.pieces[a.piece].patch == self.pieces[b.piece].patch;
                    let off = |p: P2, q: P2| len2(sub2(p, q)) > 8.0 * self.tolerance;
                    let [p, q] = [a, b].map(|u| if u.along { u.uv } else { [u.uv[1], u.uv[0]] });
                    if !one || off(p[0], q[0]) || off(p[1], q[1]) {
                        join(&mut group, a.piece, b.piece);
                    }
                }
            }
        }
        let mut parts: Vec<Vec<Kept>> = Vec::new();
        let mut number: HashMap<usize, usize> = HashMap::new();
        for (i, p) in self.pieces.iter().enumerate() {
            let g = find(&mut group, i);
            let part = *number.entry(g).or_insert_with(|| {
                parts.push(Vec::new());
                parts.len() - 1
            });
            parts[part].push(Kept {
                patch: p.patch,
                flip: false,
                rings: p.cell.rings.clone(),
            });
        }
        let all = parts.into_iter();
        all.map(|k| self.body(k, Sheets::Open).map_err(EncloseError::Body))
            .collect()
    }
}

#[cfg(test)]
#[path = "enclose_tests.rs"]
mod tests;
