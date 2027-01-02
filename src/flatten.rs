//! Curved surfaces laid flat, as a pattern to cut from sheet: metal, card,
//! cloth, veneer.
//!
//! What can be unrolled, a cylinder or a cone, comes out as it is, to
//! rounding. What cannot, a dome, has to stretch in one place and squeeze in
//! another; [`flatten`] spreads that as evenly as it can and says how much
//! there is, so that one can tell whether the material will take it.

use crate::exporters::{DxfDocument, DxfUnits, SvgDocument, SvgStyle, SvgUnit};
use std::collections::{BinaryHeap, HashMap};

type V3 = [f64; 3];
type V2 = [f64; 2];

/// How to [`flatten`].
#[derive(Debug, Clone, PartialEq)]
pub struct FlattenOptions {
    /// Edges to cut open first, as pairs of points: where a tube is to be
    /// slit, say.
    pub seams: Vec<[usize; 2]>,
    /// How much stretch to put up with before cutting from one edge of a tube
    /// to the other, as a share: 0.01 is 1 %. Nothing is cut by itself where
    /// this is infinite.
    pub cut_above: f64,
}

impl Default for FlattenOptions {
    fn default() -> Self {
        Self {
            seams: Vec::new(),
            cut_above: 0.01,
        }
    }
}

/// Why a surface could not be flattened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlattenError {
    Empty,
    /// It is in several pieces; flatten each by itself.
    Pieces(usize),
    /// It has no edge to open it from: it needs seams.
    Closed,
    /// It has a handle or a twist that its seams do not open.
    Handle,
    /// An edge has three faces or more, or two that face opposite ways.
    NotASurface,
}

impl std::fmt::Display for FlattenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FlattenError::Empty => write!(f, "there is nothing to flatten"),
            FlattenError::Pieces(n) => write!(f, "it is in {n} pieces; flatten each by itself"),
            FlattenError::Closed => write!(f, "it is closed all round: it needs a seam to open it"),
            FlattenError::Handle => write!(f, "it goes round in a way its seams do not open"),
            FlattenError::NotASurface => write!(f, "more than two faces share an edge"),
        }
    }
}
impl std::error::Error for FlattenError {}

/// A surface laid flat, in its own units.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Pattern {
    pub points: Vec<V2>,
    /// Counter-clockwise, in the order the surface had them.
    pub triangles: Vec<[usize; 3]>,
    /// The point of the surface each point is; one on a seam is there twice.
    pub from: Vec<usize>,
    /// What to cut, as closed rings of points: the outside first, and
    /// counter-clockwise, then the holes, clockwise.
    pub outlines: Vec<Vec<usize>>,
    /// The least and the most that any place is longer in the pattern than on
    /// the surface: both 1 for what unrolls. Less than 1 is where the
    /// material has to stretch when it is put in shape.
    pub stretch: [f64; 2],
    /// The pattern's area over the surface's.
    pub area: f64,
    /// Parts of it lie over others, so that it cannot be cut in one.
    pub overlaps: bool,
}

/// Lays a surface of triangles flat.
///
/// ```
/// use threers::flatten::{flatten, FlattenOptions};
///
/// // A strip bent at a right angle.
/// let points = [
///     [0.0, 0.0, 0.0], [0.0, 1.0, 0.0],
///     [2.0, 0.0, 0.0], [2.0, 1.0, 0.0],
///     [2.0, 0.0, 3.0], [2.0, 1.0, 3.0],
/// ];
/// let triangles = [[0, 2, 1], [1, 2, 3], [2, 4, 3], [3, 4, 5]];
/// let flat = flatten(&points, &triangles, &FlattenOptions::default())?;
/// let far = |a: usize, b: usize| {
///     let (p, q) = (flat.points[a], flat.points[b]);
///     (p[0] - q[0]).hypot(p[1] - q[1])
/// };
/// assert!((far(0, 4) - 5.0).abs() < 1e-9);
/// # Ok::<(), threers::flatten::FlattenError>(())
/// ```
pub fn flatten(
    points: &[V3],
    triangles: &[[usize; 3]],
    options: &FlattenOptions,
) -> Result<Pattern, FlattenError> {
    flatten_with(points, triangles, options, &|a, b| {
        apart(points[a], points[b])
    })
}

/// The same with the length of each edge given by its two points: along a
/// true surface that the triangles only come near.
pub fn flatten_with(
    points: &[V3],
    triangles: &[[usize; 3]],
    options: &FlattenOptions,
    length: &dyn Fn(usize, usize) -> f64,
) -> Result<Pattern, FlattenError> {
    let mut lengths: HashMap<[usize; 2], f64> = HashMap::new();
    let mut far = |a: usize, b: usize| {
        let k = [a.min(b), a.max(b)];
        *lengths.entry(k).or_insert_with(|| length(k[0], k[1]))
    };
    let mut tris: Vec<[usize; 3]> = Vec::new();
    let mut shapes: Vec<[V2; 3]> = Vec::new();
    let inside = |t: &[usize; 3]| t.iter().all(|&i| i < points.len());
    for &t in triangles.iter().filter(|t| inside(t)) {
        let l = [far(t[0], t[1]), far(t[1], t[2]), far(t[2], t[0])];
        if t[0] == t[1] || t[1] == t[2] || t[2] == t[0] {
            continue;
        }
        tris.push(t);
        shapes.push(laid(l));
    }
    if tris.is_empty() {
        return Err(FlattenError::Empty);
    }
    let mut seams: Vec<[usize; 2]> = options.seams.clone();
    let mut best: Option<Pattern> = None;
    // Each cut makes two edges of a tube one.
    for _ in 0..64 {
        let (cut, from) = opened(&tris, &seams, points.len())?;
        let rings = rings(&cut)?;
        let pieces = pieces(&cut, from.len());
        if pieces > 1 {
            return Err(FlattenError::Pieces(pieces));
        }
        if rings.is_empty() {
            return Err(FlattenError::Closed);
        }
        let edges = (3 * cut.len() + rings.iter().map(Vec::len).sum::<usize>()) / 2;
        let round = from.len() as i64 - edges as i64 + cut.len() as i64;
        if round + rings.len() as i64 != 2 {
            return Err(FlattenError::Handle);
        }
        let many = rings.len() > 1;
        let flat = pattern(&cut, &shapes, from, rings);
        let worst = |p: &Pattern| (p.stretch[1] - 1.0).max(1.0 - p.stretch[0]);
        let bad = worst(&flat) > options.cut_above;
        let better = best.as_ref().is_none_or(|b| worst(&flat) < worst(b));
        // From whichever ring is nearest to another.
        let next = (many && bad)
            .then(|| shortest(&cut, &shapes, &flat))
            .flatten()
            .map(|way| {
                let on = |i: usize| flat.from[way[i]];
                (1..way.len())
                    .map(|i| [on(i - 1), on(i)])
                    .collect::<Vec<_>>()
            });
        if better {
            best = Some(flat);
        }
        match next {
            Some(more) => seams.extend(more),
            None => break,
        }
    }
    best.ok_or(FlattenError::Closed)
}

fn apart(a: V3, b: V3) -> f64 {
    [0, 1, 2]
        .map(|k| (a[k] - b[k]).powi(2))
        .iter()
        .sum::<f64>()
        .sqrt()
}

/// A triangle by its three sides' lengths, the first along x.
fn laid([a, b, c]: [f64; 3]) -> [V2; 3] {
    if a <= 0.0 {
        return [[0.0; 2], [0.0; 2], [c, 0.0]];
    }
    let x = (a * a + c * c - b * b) / (2.0 * a);
    let y = (c * c - x * x).max(0.0).sqrt();
    [[0.0, 0.0], [a, 0.0], [x, y]]
}

/// The triangles with their seams open, and what each point was. Pieces that
/// only touch at a point come apart there.
pub(crate) fn opened(
    tris: &[[usize; 3]],
    seams: &[[usize; 2]],
    count: usize,
) -> Result<(Vec<[usize; 3]>, Vec<usize>), FlattenError> {
    let key = |a: usize, b: usize| [a.min(b), a.max(b)];
    let cut: std::collections::HashSet<[usize; 2]> =
        seams.iter().map(|s| key(s[0], s[1])).collect();
    let mut beside: HashMap<[usize; 2], Vec<(usize, usize)>> = HashMap::new();
    for (t, tri) in tris.iter().enumerate() {
        for k in 0..3 {
            let own = beside.entry(key(tri[k], tri[(k + 1) % 3])).or_default();
            own.push((t, k));
        }
    }
    // Corners that stay together are one point.
    let mut parent: Vec<usize> = (0..3 * tris.len()).collect();
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    for (e, own) in &beside {
        match own[..] {
            [_] => {}
            [(s, i), (t, j)] => {
                if tris[s][i] == tris[t][j] {
                    return Err(FlattenError::NotASurface);
                }
                if !cut.contains(e) {
                    for (a, b) in [
                        (3 * s + i, 3 * t + (j + 1) % 3),
                        (3 * s + (i + 1) % 3, 3 * t + j),
                    ] {
                        let (a, b) = (root(&mut parent, a), root(&mut parent, b));
                        let (a, b) = (a.min(b), a.max(b));
                        parent[b] = a;
                    }
                }
            }
            _ => return Err(FlattenError::NotASurface),
        }
    }
    // The first of each keeps its order, so that nothing changes uncut.
    let mut number = vec![usize::MAX; parent.len()];
    let mut firsts: Vec<(usize, usize)> = Vec::new();
    for c in 0..parent.len() {
        if root(&mut parent, c) == c {
            firsts.push((tris[c / 3][c % 3], c));
        }
    }
    firsts.sort_unstable();
    debug_assert!(firsts.iter().all(|f| f.0 < count));
    for (i, f) in firsts.iter().enumerate() {
        number[f.1] = i;
    }
    let out = (0..tris.len())
        .map(|t| [0, 1, 2].map(|k| number[root(&mut parent, 3 * t + k)]))
        .collect();
    Ok((out, firsts.into_iter().map(|f| f.0).collect()))
}

/// The open edges, end to end.
fn rings(tris: &[[usize; 3]]) -> Result<Vec<Vec<usize>>, FlattenError> {
    let mut edges = std::collections::HashSet::new();
    for t in tris {
        for k in 0..3 {
            edges.insert((t[k], t[(k + 1) % 3]));
        }
    }
    let mut next: HashMap<usize, usize> = HashMap::new();
    for &(a, b) in edges.iter().filter(|e| !edges.contains(&(e.1, e.0))) {
        // Points were told apart, so each is on one ring once.
        if next.insert(a, b).is_some() {
            return Err(FlattenError::NotASurface);
        }
    }
    let mut starts: Vec<usize> = next.keys().copied().collect();
    starts.sort_unstable();
    let mut out = Vec::new();
    for s in starts {
        let mut ring = Vec::new();
        let mut at = s;
        while let Some(n) = next.remove(&at) {
            ring.push(at);
            at = n;
        }
        if !ring.is_empty() {
            out.push(ring);
        }
    }
    Ok(out)
}

fn pieces(tris: &[[usize; 3]], count: usize) -> usize {
    let mut on: Vec<Vec<usize>> = vec![Vec::new(); count];
    for t in tris {
        for k in 0..3 {
            on[t[k]].push(t[(k + 1) % 3]);
            on[t[(k + 1) % 3]].push(t[k]);
        }
    }
    let mut seen = vec![false; count];
    let mut pieces = 0;
    for s in 0..count {
        if std::mem::replace(&mut seen[s], true) {
            continue;
        }
        pieces += 1;
        let mut stack = vec![s];
        while let Some(i) = stack.pop() {
            for &j in &on[i] {
                if !std::mem::replace(&mut seen[j], true) {
                    stack.push(j);
                }
            }
        }
    }
    pieces
}

/// The shortest way along edges from one ring to any other.
fn shortest(tris: &[[usize; 3]], shapes: &[[V2; 3]], flat: &Pattern) -> Option<Vec<usize>> {
    let n = flat.points.len();
    let mut on: Vec<Vec<(usize, f64)>> = vec![Vec::new(); n];
    for (t, s) in tris.iter().zip(shapes) {
        for k in 0..3 {
            let m = (k + 1) % 3;
            let l = (s[k][0] - s[m][0]).hypot(s[k][1] - s[m][1]);
            on[t[k]].push((t[m], l));
            on[t[m]].push((t[k], l));
        }
    }
    let mut ring = vec![usize::MAX; n];
    for (i, r) in flat.outlines.iter().enumerate() {
        r.iter().for_each(|&p| ring[p] = i);
    }
    let mut far = vec![f64::MAX; n];
    let mut back = vec![usize::MAX; n];
    // Least first, by the bits of what is never below 0.
    let mut heap = BinaryHeap::new();
    for &p in &flat.outlines[0] {
        far[p] = 0.0;
        heap.push((std::cmp::Reverse(0u64), p));
    }
    while let Some((std::cmp::Reverse(d), i)) = heap.pop() {
        let d = f64::from_bits(d);
        if d > far[i] {
            continue;
        }
        if ring[i] != usize::MAX && ring[i] != 0 {
            let mut way = vec![i];
            while ring[way[way.len() - 1]] != 0 {
                way.push(back[way[way.len() - 1]]);
            }
            return Some(way);
        }
        for &(j, l) in &on[i] {
            // Not along the ring it starts on.
            if d + l < far[j] {
                far[j] = d + l;
                back[j] = i;
                heap.push((std::cmp::Reverse((d + l).to_bits()), j));
            }
        }
    }
    None
}

/// Lays an open piece out flat.
fn pattern(
    tris: &[[usize; 3]],
    shapes: &[[V2; 3]],
    from: Vec<usize>,
    mut outlines: Vec<Vec<usize>>,
) -> Pattern {
    let n = from.len();
    let sheet = Sheet::new(tris, shapes, n);
    // Rolled out triangle by triangle: right at once, if it can be.
    let rolled = sheet.rolled();
    let mut points = rolled.clone();
    if sheet
        .stretch(&points)
        .iter()
        .any(|s| (s - 1.0).abs() > 1e-9)
    {
        let conformal = sheet.settled(sheet.conformal(&rolled));
        let rolled = sheet.settled(rolled);
        points = if sheet.strain(&conformal) <= sheet.strain(&rolled) {
            conformal
        } else {
            rolled
        };
    }
    sheet.straighten(&mut points);
    let ring_area = |r: &Vec<usize>, p: &[V2]| {
        let each = (0..r.len()).map(|i| {
            let (a, b) = (p[r[i]], p[r[(i + 1) % r.len()]]);
            0.5 * (a[0] * b[1] - a[1] * b[0])
        });
        each.sum::<f64>()
    };
    outlines.sort_by(|a, b| ring_area(b, &points).total_cmp(&ring_area(a, &points)));
    let flat: f64 = outlines.iter().map(|r| ring_area(r, &points)).sum();
    let mut p = Pattern {
        stretch: sheet.stretch(&points),
        area: flat / sheet.areas.iter().sum::<f64>().max(f64::MIN_POSITIVE),
        points,
        triangles: tris.to_vec(),
        from,
        outlines,
        overlaps: false,
    };
    p.overlaps = p.crosses();
    p
}

/// Triangles with the shapes they are to keep.
struct Sheet<'a> {
    tris: &'a [[usize; 3]],
    shapes: &'a [[V2; 3]],
    areas: Vec<f64>,
    /// How firmly each side holds its ends as the shape has them.
    hold: Vec<[f64; 3]>,
    n: usize,
}

impl<'a> Sheet<'a> {
    fn new(tris: &'a [[usize; 3]], shapes: &'a [[V2; 3]], n: usize) -> Self {
        let area = |s: &[V2; 3]| 0.5 * s[1][0] * s[2][1];
        let areas: Vec<f64> = shapes.iter().map(area).collect();
        let mean = areas.iter().sum::<f64>() / areas.len() as f64;
        let hold = shapes.iter().zip(&areas).map(|(s, a)| {
            // A sliver has no say, rather than all of it.
            if *a <= 1e-9 * mean {
                return [0.0; 3];
            }
            // Half the cotangent of the corner across from each side.
            [2, 0, 1].map(|k| {
                let (p, q, r) = (s[k], s[(k + 1) % 3], s[(k + 2) % 3]);
                let (u, v) = ([q[0] - p[0], q[1] - p[1]], [r[0] - p[0], r[1] - p[1]]);
                0.5 * (u[0] * v[0] + u[1] * v[1]) / (2.0 * a)
            })
        });
        Sheet {
            tris,
            shapes,
            hold: hold.collect(),
            areas,
            n,
        }
    }

    /// Each triangle beside one already down, the largest joins first.
    fn rolled(&self) -> Vec<V2> {
        let mut beside: HashMap<[usize; 2], Vec<usize>> = HashMap::new();
        for (t, tri) in self.tris.iter().enumerate() {
            for k in 0..3 {
                let (a, b) = (tri[k], tri[(k + 1) % 3]);
                beside.entry([a.min(b), a.max(b)]).or_default().push(t);
            }
        }
        let mut out: Vec<Option<V2>> = vec![None; self.n];
        let big = |t: usize| (self.areas[t].to_bits(), std::cmp::Reverse(t));
        let first = (0..self.tris.len()).max_by_key(|&t| big(t)).unwrap_or(0);
        for k in 0..3 {
            out[self.tris[first][k]] = Some(self.shapes[first][k]);
        }
        let mut down = vec![false; self.tris.len()];
        down[first] = true;
        let mut heap = BinaryHeap::new();
        let reach = |t: usize, heap: &mut BinaryHeap<_>, down: &mut Vec<bool>| {
            for k in 0..3 {
                let (a, b) = (self.tris[t][k], self.tris[t][(k + 1) % 3]);
                for &s in &beside[&[a.min(b), a.max(b)]] {
                    if !std::mem::replace(&mut down[s], true) {
                        heap.push((big(s), s, t));
                    }
                }
            }
        };
        reach(first, &mut heap, &mut down);
        while let Some((_, t, by)) = heap.pop() {
            let tri = self.tris[t];
            let shared = (0..3).find(|&k| {
                let (a, b) = (tri[k], tri[(k + 1) % 3]);
                self.tris[by].contains(&a) && self.tris[by].contains(&b)
            });
            if let Some(k) = shared {
                let m = (k + 1) % 3;
                let far = (k + 2) % 3;
                if out[tri[far]].is_none()
                    && let (Some(p), Some(q)) = (out[tri[k]], out[tri[m]])
                {
                    let s = &self.shapes[t];
                    let (u, w) = (sub(s[m], s[k]), sub(s[far], s[k]));
                    let l = u[0] * u[0] + u[1] * u[1];
                    let (x, y) = if l > 0.0 {
                        (
                            (w[0] * u[0] + w[1] * u[1]) / l,
                            (u[0] * w[1] - u[1] * w[0]) / l,
                        )
                    } else {
                        (0.0, 0.0)
                    };
                    let v = sub(q, p);
                    out[tri[far]] = Some([p[0] + v[0] * x - v[1] * y, p[1] + v[1] * x + v[0] * y]);
                }
            }
            reach(t, &mut heap, &mut down);
        }
        out.into_iter().map(|p| p.unwrap_or([0.0; 2])).collect()
    }

    /// The flat shape with every angle as near its own as can be, of the size
    /// the surface is.
    fn conformal(&self, start: &[V2]) -> Vec<V2> {
        // Two points far apart stay, or it would shrink to one.
        let far = |from: V2| {
            let off = |i: &usize| {
                let d = sub(start[*i], from);
                d[0] * d[0] + d[1] * d[1]
            };
            (0..self.n)
                .max_by(|a, b| off(a).total_cmp(&off(b)))
                .unwrap_or(0)
        };
        let a = far(start[0]);
        let b = far(start[a]);
        let apply = |x: &[V2], out: &mut Vec<V2>| {
            self.spread(x, out);
            for t in self.tris {
                for k in 0..3 {
                    let (i, j) = (t[k], t[(k + 1) % 3]);
                    // The area is what makes it more than no shape at all.
                    out[i][0] -= 0.5 * x[j][1];
                    out[i][1] += 0.5 * x[j][0];
                    out[j][0] += 0.5 * x[i][1];
                    out[j][1] -= 0.5 * x[i][0];
                }
            }
        };
        let mut x = start.to_vec();
        self.descend(&mut x, None, &[a, b], &apply, 4 * self.n.min(5000));
        let area = |p: &[V2]| {
            let each = self.tris.iter().map(|t| {
                let (u, v) = (sub(p[t[1]], p[t[0]]), sub(p[t[2]], p[t[0]]));
                0.5 * (u[0] * v[1] - u[1] * v[0])
            });
            each.sum::<f64>()
        };
        let k = self.areas.iter().sum::<f64>() / area(&x).abs().max(f64::MIN_POSITIVE);
        x.iter_mut().for_each(|p| *p = p.map(|c| c * k.sqrt()));
        x
    }

    /// What each point is pulled by when the sides hold.
    fn spread(&self, x: &[V2], out: &mut Vec<V2>) {
        out.clear();
        out.resize(self.n, [0.0; 2]);
        for (t, h) in self.tris.iter().zip(&self.hold) {
            for k in 0..3 {
                let (i, j) = (t[k], t[(k + 1) % 3]);
                let d = sub(x[i], x[j]).map(|c| c * h[k]);
                out[i] = [out[i][0] + d[0], out[i][1] + d[1]];
                out[j] = [out[j][0] - d[0], out[j][1] - d[1]];
            }
        }
    }

    /// Conjugate gradients towards `apply(x) = b`, some points kept.
    fn descend(
        &self,
        x: &mut [V2],
        b: Option<&[V2]>,
        kept: &[usize],
        apply: &dyn Fn(&[V2], &mut Vec<V2>),
        most: usize,
    ) {
        let mut weight = vec![0.0; self.n];
        for (t, h) in self.tris.iter().zip(&self.hold) {
            for k in 0..3 {
                weight[t[k]] += h[k];
                weight[t[(k + 1) % 3]] += h[k];
            }
        }
        let even = |r: &[V2]| -> Vec<V2> {
            r.iter()
                .zip(&weight)
                .map(|(r, w)| if *w > 0.0 { r.map(|c| c / w) } else { *r })
                .collect()
        };
        let dot = |a: &[V2], b: &[V2]| -> f64 {
            a.iter()
                .zip(b)
                .map(|(a, b)| a[0] * b[0] + a[1] * b[1])
                .sum()
        };
        let mut own = Vec::new();
        apply(x, &mut own);
        let zero = vec![[0.0; 2]; self.n];
        let b = b.unwrap_or(&zero);
        let mut r: Vec<V2> = b.iter().zip(&own).map(|(b, a)| sub(*b, *a)).collect();
        kept.iter().for_each(|&k| r[k] = [0.0; 2]);
        let mut z = even(&r);
        let mut p = z.clone();
        let mut rz = dot(&r, &z);
        let done = rz * 1e-24;
        for _ in 0..most {
            if rz <= done || rz <= 0.0 {
                break;
            }
            apply(&p, &mut own);
            kept.iter().for_each(|&k| own[k] = [0.0; 2]);
            let pap = dot(&p, &own);
            if pap <= 0.0 {
                break;
            }
            let a = rz / pap;
            for i in 0..self.n {
                for c in 0..2 {
                    x[i][c] += a * p[i][c];
                    r[i][c] -= a * own[i][c];
                }
            }
            z = even(&r);
            let next = dot(&r, &z);
            let by = next / rz;
            rz = next;
            for i in 0..self.n {
                p[i] = [z[i][0] + by * p[i][0], z[i][1] + by * p[i][1]];
            }
        }
    }

    /// Lets go: each triangle turned to fit, then the points between them
    /// all, until it lies still.
    fn settled(&self, mut x: Vec<V2>) -> Vec<V2> {
        let mut before = self.strain(&x);
        for _ in 0..300 {
            let mut pull = vec![[0.0; 2]; self.n];
            for ((t, s), h) in self.tris.iter().zip(self.shapes).zip(&self.hold) {
                let (c, n) = self.turn(t, s, h, &x);
                for k in 0..3 {
                    let m = (k + 1) % 3;
                    let d = sub(s[k], s[m]);
                    let d = [(d[0] * c - d[1] * n) * h[k], (d[0] * n + d[1] * c) * h[k]];
                    for c in 0..2 {
                        pull[t[k]][c] += d[c];
                        pull[t[m]][c] -= d[c];
                    }
                }
            }
            self.descend(&mut x, Some(&pull), &[0], &|x, o| self.spread(x, o), 200);
            let now = self.strain(&x);
            if now >= before * (1.0 - 1e-5) {
                break;
            }
            before = now;
        }
        x
    }

    /// The turn, as cosine and sine, that brings a triangle nearest to where
    /// its points are.
    fn turn(&self, t: &[usize; 3], s: &[V2; 3], h: &[f64; 3], x: &[V2]) -> (f64, f64) {
        let (mut c, mut n) = (0.0, 0.0);
        for k in 0..3 {
            let m = (k + 1) % 3;
            let (d, e) = (sub(s[k], s[m]), sub(x[t[k]], x[t[m]]));
            c += h[k] * (d[0] * e[0] + d[1] * e[1]);
            n += h[k] * (d[0] * e[1] - d[1] * e[0]);
        }
        let l = c.hypot(n);
        if l > 0.0 {
            (c / l, n / l)
        } else {
            (1.0, 0.0)
        }
    }

    /// How far it is from keeping every triangle's shape.
    fn strain(&self, x: &[V2]) -> f64 {
        let mut sum = 0.0;
        for ((t, s), h) in self.tris.iter().zip(self.shapes).zip(&self.hold) {
            let (c, n) = self.turn(t, s, h, x);
            for k in 0..3 {
                let m = (k + 1) % 3;
                let (d, e) = (sub(s[k], s[m]), sub(x[t[k]], x[t[m]]));
                let off = [e[0] - d[0] * c + d[1] * n, e[1] - d[0] * n - d[1] * c];
                sum += h[k] * (off[0] * off[0] + off[1] * off[1]);
            }
        }
        sum
    }

    /// The least and most that lengths change anywhere, slivers aside.
    fn stretch(&self, x: &[V2]) -> [f64; 2] {
        let mean = self.areas.iter().sum::<f64>() / self.areas.len() as f64;
        let mut out = [f64::MAX, 0.0];
        for ((t, s), a) in self.tris.iter().zip(self.shapes).zip(&self.areas) {
            if *a <= 1e-6 * mean {
                continue;
            }
            let (u, v) = (sub(x[t[1]], x[t[0]]), sub(x[t[2]], x[t[0]]));
            // The map from the shape, by its two columns.
            let p = u.map(|c| c / s[1][0]);
            let q = [0, 1].map(|c| (v[c] - p[c] * s[2][0]) / s[2][1]);
            let (e, f, g) = (
                p[0] * p[0] + p[1] * p[1],
                p[0] * q[0] + p[1] * q[1],
                q[0] * q[0] + q[1] * q[1],
            );
            let (mid, off) = (0.5 * (e + g), (0.25 * (e - g).powi(2) + f * f).sqrt());
            let turned = p[0] * q[1] - p[1] * q[0] < 0.0;
            let least = (mid - off).max(0.0).sqrt();
            // One on its back is worse than any squeeze.
            out[0] = out[0].min(if turned { -least } else { least });
            out[1] = out[1].max((mid + off).sqrt());
        }
        if out[0] == f64::MAX {
            return [1.0; 2];
        }
        out
    }

    /// Turned to lie along x where it is longest, and moved to start at 0.
    fn straighten(&self, x: &mut [V2]) {
        let n = x.len() as f64;
        let mid = [0, 1].map(|c| x.iter().map(|p| p[c]).sum::<f64>() / n);
        let (mut a, mut b, mut c) = (0.0, 0.0, 0.0);
        for p in x.iter() {
            let d = sub(*p, mid);
            a += d[0] * d[0];
            b += d[0] * d[1];
            c += d[1] * d[1];
        }
        let (s, k) = (0.5 * (2.0 * b).atan2(a - c)).sin_cos();
        for p in x.iter_mut() {
            *p = [p[0] * k + p[1] * s, p[1] * k - p[0] * s];
        }
        let lo = [0, 1].map(|c| x.iter().map(|p| p[c]).fold(f64::MAX, f64::min));
        x.iter_mut().for_each(|p| *p = sub(*p, lo));
    }
}

fn sub(a: V2, b: V2) -> V2 {
    [a[0] - b[0], a[1] - b[1]]
}

impl Pattern {
    /// Whether the outlines cross themselves or each other, or a triangle
    /// lies on its back.
    fn crosses(&self) -> bool {
        if self.stretch[0] <= 0.0 {
            return true;
        }
        let mut sides: Vec<[usize; 2]> = Vec::new();
        for r in &self.outlines {
            sides.extend((0..r.len()).map(|i| [r[i], r[(i + 1) % r.len()]]));
        }
        // By where each begins along x.
        let span = |s: &[usize; 2]| {
            let (a, b) = (self.points[s[0]][0], self.points[s[1]][0]);
            (a.min(b), a.max(b))
        };
        sides.sort_by(|a, b| span(a).0.total_cmp(&span(b).0));
        let side = |a: V2, b: V2, c: V2| {
            let (u, v) = (sub(b, a), sub(c, a));
            u[0] * v[1] - u[1] * v[0]
        };
        for (i, s) in sides.iter().enumerate() {
            let (a, b) = (self.points[s[0]], self.points[s[1]]);
            for t in sides[i + 1..].iter().take_while(|t| span(t).0 <= span(s).1) {
                if s.iter().any(|p| t.contains(p)) {
                    continue;
                }
                let (c, d) = (self.points[t[0]], self.points[t[1]]);
                // The two edges of a cut just touch, which is not across.
                if side(a, b, c) * side(a, b, d) < 0.0 && side(c, d, a) * side(c, d, b) < 0.0 {
                    let deep = side(a, b, c).abs().min(side(a, b, d).abs());
                    let l = sub(a, b)[0].hypot(sub(a, b)[1]);
                    if deep > 1e-7 * l * l {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// Width and height.
    pub fn size(&self) -> V2 {
        let most = |c: usize| self.points.iter().map(|p| p[c]).fold(0.0, f64::max);
        [most(0), most(1)]
    }

    fn ring(&self, r: &[usize]) -> Vec<V2> {
        r.iter().map(|&i| self.points[i]).collect()
    }

    /// The lines to cut, on a layer `CUT`.
    pub fn to_dxf(&self, units: DxfUnits) -> DxfDocument {
        let mut doc = DxfDocument::new(units);
        doc.layer("CUT", 1);
        for r in &self.outlines {
            doc.polyline_2d("CUT", &self.ring(r), true);
        }
        doc
    }

    /// The lines to cut at full size, with `margin` around them.
    pub fn to_svg(&self, unit: SvgUnit, margin: f64) -> SvgDocument {
        let [w, h] = self.size();
        let mut doc = SvgDocument::new(w + 2.0 * margin, h + 2.0 * margin, unit);
        let fine = 0.001 * w.max(h);
        for r in &self.outlines {
            let p: Vec<V2> = self.ring(r);
            let p: Vec<V2> = p
                .iter()
                .map(|p| [p[0] + margin, h + margin - p[1]])
                .collect();
            doc.polyline(&p, true, SvgStyle::stroke([0, 0, 0], fine));
        }
        doc
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::{PI, TAU};

    /// A grid, `wrap` joining its first column to one past its last.
    fn grid(
        n: usize,
        m: usize,
        wrap: bool,
        f: impl Fn(f64, f64) -> V3,
    ) -> (Vec<V3>, Vec<[usize; 3]>) {
        let columns = if wrap { n } else { n + 1 };
        let p = (0..columns * (m + 1)).map(|k| {
            let (i, j) = (k % columns, k / columns);
            f(i as f64 / n as f64, j as f64 / m as f64)
        });
        let at = |i: usize, j: usize| i % columns + j * columns;
        let mut t = Vec::new();
        for i in 0..n {
            for j in 0..m {
                t.push([at(i, j), at(i + 1, j), at(i + 1, j + 1)]);
                t.push([at(i, j), at(i + 1, j + 1), at(i, j + 1)]);
            }
        }
        (p.collect(), t)
    }

    fn even(p: &Pattern) -> bool {
        (p.stretch[0] - 1.0).abs() < 1e-7 && (p.stretch[1] - 1.0).abs() < 1e-7
    }

    #[test]
    fn a_tube_is_slit_and_unrolls() {
        let on = |a: f64, z: f64| [2.0 * (TAU * a).cos(), 2.0 * (TAU * a).sin(), 5.0 * z];
        let (p, t) = grid(24, 4, true, on);
        let arc = |a: usize, b: usize| {
            let turn = (p[a][1].atan2(p[a][0]) - p[b][1].atan2(p[b][0])).rem_euclid(TAU);
            (2.0 * turn.min(TAU - turn)).hypot(p[a][2] - p[b][2])
        };
        let f = flatten_with(&p, &t, &FlattenOptions::default(), &arc).unwrap();
        assert!(even(&f) && !f.overlaps, "{:?}", f.stretch);
        assert_eq!((f.outlines.len(), f.points.len()), (1, p.len() + 5));
        assert!((f.size()[0] - 2.0 * TAU).abs() < 1e-9);
        assert!((f.size()[1] - 5.0).abs() < 1e-9);
        assert!((f.area - 1.0).abs() < 1e-9);
        for (i, q) in f.from.iter().enumerate() {
            assert!(*q < p.len() && f.points[i][0] >= 0.0);
        }
        // Slit where it is told to be.
        let seam: Vec<[usize; 2]> = (0..4).map(|j| [24 * j + 7, 24 * j + 31]).collect();
        let o = FlattenOptions {
            seams: seam.clone(),
            ..Default::default()
        };
        let f = flatten_with(&p, &t, &o, &arc).unwrap();
        for s in seam {
            assert_eq!(f.from.iter().filter(|q| **q == s[0]).count(), 2);
        }
    }

    #[test]
    fn a_cone_is_a_sector() {
        let (r, h) = (3.0f64, 4.0f64);
        // Cut off near the top, so that it is a tube.
        let on = |a: f64, z: f64| {
            let k = r * (1.0 - 0.8 * z);
            [k * (TAU * a).cos(), k * (TAU * a).sin(), h * 0.8 * z]
        };
        let (p, t) = grid(90, 3, true, on);
        let f = flatten(&p, &t, &FlattenOptions::default()).unwrap();
        assert!(even(&f) && !f.overlaps, "{:?}", f.stretch);
        let long: f64 = {
            let o = &f.outlines[0];
            (0..o.len())
                .map(|i| {
                    let d = sub(f.points[o[i]], f.points[o[(i + 1) % o.len()]]);
                    d[0].hypot(d[1])
                })
                .sum()
        };
        // Both rims and the two sides of the cut.
        assert!((long - (TAU * r * 1.2 + 2.0 * 4.0)).abs() < 0.02, "{long}");
    }

    #[test]
    fn a_sheet_with_a_hole_is_left_whole() {
        let bend = |x: f64, y: f64| [2.0 * (x / 2.0).sin(), y, 2.0 * (1.0 - (x / 2.0).cos())];
        let (p, mut t) = grid(20, 20, false, |x, y| bend(3.0 * x, 3.0 * y));
        t.retain(|t| {
            let c = |i: usize| (i % 21, i / 21);
            !t.iter()
                .all(|&i| (7..=12).contains(&c(i).0) && (7..=12).contains(&c(i).1))
        });
        // Points no triangle uses are left out.
        let f = flatten(&p, &t, &FlattenOptions::default()).unwrap();
        assert!(even(&f) && !f.overlaps);
        assert_eq!(f.outlines.len(), 2);
        let area = |r: &Vec<usize>| {
            let p = f.ring(r);
            (0..p.len())
                .map(|i| {
                    let (a, b) = (p[i], p[(i + 1) % p.len()]);
                    0.5 * (a[0] * b[1] - a[1] * b[0])
                })
                .sum::<f64>()
        };
        assert!(area(&f.outlines[0]) > 8.9 && area(&f.outlines[1]) < -0.5);
    }

    #[test]
    fn a_dome_says_how_much_it_stretches() {
        let mut worst = 0.0;
        for wide in [0.2f64, 0.5, 1.0] {
            let on = |x: f64, y: f64| {
                let (a, b) = (wide * (2.0 * x - 1.0), wide * (2.0 * y - 1.0));
                let l = (1.0 + a * a + b * b).sqrt();
                [a / l, b / l, 1.0 / l]
            };
            let (p, t) = grid(24, 24, false, on);
            let f = flatten(&p, &t, &FlattenOptions::default()).unwrap();
            let s = (f.stretch[1] - 1.0).max(1.0 - f.stretch[0]);
            assert!(
                s > worst && f.stretch[0] < 1.0 && f.stretch[1] > 1.0,
                "{:?}",
                f.stretch
            );
            // No worse than a projection straight through would be.
            assert!(s < 0.7 * wide * wide, "{wide} {s}");
            assert!((f.area - 1.0).abs() < 0.05 && !f.overlaps);
            worst = s;
        }
        assert!(worst > 0.05);
    }

    #[test]
    fn what_cannot_lie_flat_is_refused() {
        let o = FlattenOptions::default();
        assert_eq!(flatten(&[], &[], &o), Err(FlattenError::Empty));
        let p = [[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let shell = [[0, 2, 1], [0, 1, 3], [1, 2, 3], [0, 3, 2]];
        assert_eq!(flatten(&p, &shell, &o), Err(FlattenError::Closed));
        // Cut along three edges it opens.
        let seams = FlattenOptions {
            seams: vec![[0, 1], [0, 2], [0, 3]],
            ..o.clone()
        };
        let f = flatten(&p, &shell, &seams).unwrap();
        assert!(even(&f) && !f.overlaps && f.points.len() == 6);
        let ring = |a: f64, b: f64| {
            let (s, c) = (TAU * a).sin_cos();
            let k = 3.0 + (TAU * b).cos();
            [k * c, k * s, (TAU * b).sin()]
        };
        let (q, t) = grid(12, 12, true, ring);
        // Both rows at the ends are one, so it closes as a ring does.
        let joined: Vec<[usize; 3]> = t.iter().map(|t| t.map(|i| i % 144)).collect();
        assert_eq!(flatten(&q[..144], &joined, &o), Err(FlattenError::Closed));
        assert_eq!(
            flatten(&p, &[shell[0], shell[0]], &o),
            Err(FlattenError::NotASurface)
        );
        let two: Vec<V3> = (0..6).map(|i| [i as f64, (i % 2) as f64, 0.0]).collect();
        let t = [[0, 2, 1], [3, 5, 4]];
        assert_eq!(flatten(&two, &t, &o), Err(FlattenError::Pieces(2)));
    }

    #[test]
    fn a_spiral_over_itself_is_told() {
        // A flat ring that goes round one and a quarter times.
        let on = |a: f64, r: f64| {
            let (s, c) = (1.25 * TAU * a).sin_cos();
            [(1.0 + r) * c, (1.0 + r) * s, 0.3 * a]
        };
        let (p, t) = grid(60, 2, false, on);
        let f = flatten(&p, &t, &FlattenOptions::default()).unwrap();
        assert!(f.overlaps);
        let on = |a: f64, r: f64| {
            let (s, c) = (0.75 * TAU * a).sin_cos();
            [(1.0 + r) * c, (1.0 + r) * s, 0.0]
        };
        let (p, t) = grid(60, 2, false, on);
        let f = flatten(&p, &t, &FlattenOptions::default()).unwrap();
        assert!(!f.overlaps && even(&f));
        assert!((f.area - 1.0).abs() < 1e-9 && PI > 0.0);
        let dxf = crate::exporters::write_dxf(&f.to_dxf(DxfUnits::Millimeters));
        assert!(dxf.contains("CUT"));
    }
}
