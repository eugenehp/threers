//! qhull's quickhull as MuJoCo runs it on a mesh (`qhull Qt`, three
//! dimensions, libqhull_r 8.1): the same initial simplex, the same
//! furthest-point order, the same merges of coplanar and concave facets,
//! the same triangulation of what they merge into, and so the same facet,
//! vertex and neighbour lists — the hull's triangles, their rotation and
//! the order of its vertices come out as `mjCMesh::MakeGraph` reads them.
//! Functions keep qhull's names. Where qhull gives up, or would restart
//! from a narrow hull, `None`.

type V3 = [f64; 3];

const NONE: usize = usize::MAX;
/// `qh_DUPLICATEridge`, `qh_MERGEridge`: marks in a facet's neighbours for
/// a ridge that more than two facets share.
const DUPLICATE_RIDGE: usize = usize::MAX - 1;
const MERGE_RIDGE: usize = usize::MAX - 2;

const DIM: usize = 3;

/// A hull as `MakeGraph` walks it.
pub struct Hull {
    /// qhull's vertex list: the point of each vertex.
    pub vertices: Vec<usize>,
    /// Each vertex's facets (`vertex->neighbors`), as indices in `facets`.
    pub neighbors: Vec<Vec<usize>>,
    /// qhull's facet list: each facet's points in the order of its vertex
    /// set, and its `toporient`.
    pub facets: Vec<([usize; 3], bool)>,
}

/// `facetT`.
#[derive(Default)]
struct Facet {
    prev: usize,
    next: usize,
    /// By decreasing vertex id; of a simplicial facet, neighbour `i` is
    /// across from vertex `i`.
    vertices: Vec<usize>,
    neighbors: Vec<usize>,
    ridges: Vec<usize>,
    /// Whether `ridges` was ever made.
    ridged: bool,
    toporient: bool,
    simplicial: bool,
    visible: bool,
    newfacet: bool,
    flipped: bool,
    seen: bool,
    coplanarhorizon: bool,
    mergehorizon: bool,
    dupridge: bool,
    mergeridge: bool,
    mergeridge2: bool,
    cycledone: bool,
    tested: bool,
    newmerge: bool,
    degenerate: bool,
    redundant: bool,
    keepcentrum: bool,
    tricoplanar: bool,
    visitid: u32,
    normal: Option<V3>,
    offset: f64,
    center: Option<V3>,
    furthestdist: f64,
    maxoutside: f64,
    nummerge: usize,
    /// Points outside the facet, the furthest last.
    outside: Vec<usize>,
    /// Points near or inside it, the furthest last.
    coplanar: Vec<usize>,
    /// `facet->f`: `replace` of a visible facet, `samecycle` of a new
    /// facet on a coplanar horizon, `newcycle` of that horizon,
    /// `trivisible` and `triowner` of a tricoplanar one.
    f: usize,
}

/// `vertexT`.
#[derive(Default)]
struct Vertex {
    prev: usize,
    next: usize,
    point: usize,
    neighbors: Vec<usize>,
    visitid: u32,
    seen: bool,
    newfacet: bool,
    deleted: bool,
    delridge: bool,
    partitioned: bool,
}

/// `ridgeT`: the edge between two facets, by decreasing vertex id.
struct Ridge {
    vertices: Vec<usize>,
    top: usize,
    bottom: usize,
    nonconvex: bool,
    tested: bool,
    simplicialtop: bool,
    simplicialbot: bool,
}

/// `mergeType`, in qhull's order: merges are sorted by it.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum MergeType {
    Coplanar,
    Concave,
    ConcaveCoplanar,
    Flip,
    DupRidge,
    Degen,
    Redundant,
    Mirror,
    CoplanarHorizon,
}

/// `mergeT` of two facets.
#[derive(Clone, Copy)]
struct Merge {
    distance: f64,
    facet1: usize,
    facet2: usize,
    ty: MergeType,
}

/// `mergeT` of two vertices (`MRGvertices`), over the ridges that are
/// duplicates of each other.
#[derive(Clone, Copy)]
struct VertexMerge {
    distance: f64,
    vertex1: usize,
    vertex2: usize,
    ridge1: usize,
    ridge2: usize,
}

struct Qh<'a> {
    p: &'a [V3],
    facets: Vec<Facet>,
    verts: Vec<Vertex>,
    ridges: Vec<Ridge>,
    facet_list: usize,
    facet_tail: usize,
    facet_next: usize,
    newfacet_list: usize,
    visible_list: usize,
    vertex_list: usize,
    vertex_tail: usize,
    newvertex_list: usize,
    num_facets: usize,
    num_visible: usize,
    first_newfacet: usize,
    visit_id: u32,
    vertex_visit: u32,
    /// `Ztotmerge`.
    totmerge: usize,
    vertexneighbors: bool,
    distround: f64,
    onemerge: f64,
    nearinside: f64,
    widefacet: f64,
    centrum_radius: f64,
    minvisible: f64,
    maxcoplanar: f64,
    minoutside: f64,
    /// `MAXoutside`, `max_outside`, `min_vertex`: how far points have been
    /// allowed outside a facet, and vertices inside one.
    maxoutside: f64,
    max_outside: f64,
    min_vertex: f64,
    mindenom: f64,
    mindenom_1_2: f64,
    mindenom_2: f64,
    nearzero: [f64; 3],
    interior: V3,
    findbestnew: bool,
    findbest_notsharp: bool,
    repart_facetid: usize,
    coplanarfacetset: Vec<usize>,
    del_vertices: Vec<usize>,
    facet_mergeset: Vec<Merge>,
    degen_mergeset: Vec<Merge>,
    vertex_mergeset: Vec<VertexMerge>,
}

/// `qh_qhull` on `p`, `qh_triangulate`, then the lists `MakeGraph` reads.
///
/// With `max_vertices` the hull stops growing at that many, the furthest of
/// all the outside points taken each time (`Q9 TAn`).
pub fn qhull(p: &[V3], max_vertices: Option<usize>) -> Option<Hull> {
    let mut q = Qh::initbuild(p)?;
    q.buildhull(max_vertices)?;
    q.triangulate()?;
    q.make_vertexneighbors();
    let mut facets = Vec::new();
    let mut index = vec![NONE; q.facets.len()];
    let mut f = q.facet_list;
    while f != q.facet_tail {
        let fc = &q.facets[f];
        index[f] = facets.len();
        let v: [usize; 3] = fc.vertices.as_slice().try_into().ok()?;
        facets.push((v.map(|v| q.verts[v].point), fc.toporient));
        f = fc.next;
    }
    let mut vertices = Vec::new();
    let mut neighbors = Vec::new();
    let mut v = q.vertex_list;
    while v != q.vertex_tail {
        vertices.push(q.verts[v].point);
        let nb: Vec<usize> = q.verts[v].neighbors.iter().map(|&f| index[f]).collect();
        if nb.contains(&NONE) {
            return None;
        }
        neighbors.push(nb);
        v = q.verts[v].next;
    }
    Some(Hull {
        vertices,
        neighbors,
        facets,
    })
}

/// qhull's `det2_`.
fn det2(a1: f64, a2: f64, b1: f64, b2: f64) -> f64 {
    a1 * b2 - a2 * b1
}

/// `fmax_` and `fmin_`.
fn fmax(a: f64, b: f64) -> f64 {
    if a < b {
        b
    } else {
        a
    }
}
fn fmin(a: f64, b: f64) -> f64 {
    if a > b {
        b
    } else {
        a
    }
}

/// `qh_setdel`: the last element takes the removed one's place.
fn setdel(set: &mut Vec<usize>, e: usize) -> bool {
    match set.iter().position(|&x| x == e) {
        Some(i) => {
            set.swap_remove(i);
            true
        }
        None => false,
    }
}

/// `qh_setdelsorted`.
fn setdelsorted(set: &mut Vec<usize>, e: usize) {
    if let Some(i) = set.iter().position(|&x| x == e) {
        set.remove(i);
    }
}

/// `qh_setreplace`.
fn setreplace(set: &mut [usize], old: usize, new: usize) -> Option<()> {
    *set.iter_mut().find(|x| **x == old)? = new;
    Some(())
}

/// `qh_setunique`.
fn setunique(set: &mut Vec<usize>, e: usize) {
    if !set.contains(&e) {
        set.push(e);
    }
}

/// `qh_setnew_delnthsorted`.
fn without_nth(set: &[usize], nth: usize) -> Vec<usize> {
    let mut s = set.to_vec();
    s.remove(nth);
    s
}

/// `qh_setequal_except`: the same set but for one element of each.
fn setequal_except(a: &[usize], skip_a: usize, b: &[usize], skip_b: usize) -> bool {
    let at = |s: &[usize], i: usize| s.get(i).copied().unwrap_or(NONE);
    let (mut i, mut j, mut skip) = (0, 0, 0);
    loop {
        if at(a, i) == skip_a {
            skip += 1;
            i += 1;
        }
        if at(b, j) == skip_b {
            skip += 1;
            j += 1;
        }
        if at(a, i) == NONE {
            break;
        }
        if at(a, i) != at(b, j) {
            return false;
        }
        i += 1;
        j += 1;
    }
    skip == 2 && at(b, j) == NONE
}

/// `qh_matchvertices`: whether `b` holds the vertices of `a` without its
/// `skip_a`th (the apex, first in both, aside); which of `b` is the odd one,
/// and whether the two ridges have the same order.
fn matchvertices(a: &[usize], skip_a: usize, b: &[usize]) -> Option<(usize, bool)> {
    let mut skip_b = None;
    let mut j = 1;
    for (i, &e) in a.iter().enumerate().skip(1) {
        if i == skip_a {
            continue;
        }
        loop {
            let found = *b.get(j)? == e;
            j += 1;
            if found {
                break;
            }
            if skip_b.is_some() {
                return None;
            }
            skip_b = Some(j - 1);
        }
    }
    let skip_b = skip_b.unwrap_or(j);
    Some((skip_b, (skip_a & 1) == (skip_b & 1)))
}

impl<'a> Qh<'a> {
    fn newfacet(&mut self) -> usize {
        self.facets.push(Facet {
            prev: NONE,
            next: NONE,
            f: NONE,
            maxoutside: self.distround,
            simplicial: true,
            newfacet: true,
            ..Default::default()
        });
        self.facets.len() - 1
    }

    fn newvertex(&mut self, point: usize) -> usize {
        self.verts.push(Vertex {
            prev: NONE,
            next: NONE,
            point,
            ..Default::default()
        });
        self.verts.len() - 1
    }

    /// `otherfacet_`.
    fn otherfacet(&self, r: usize, f: usize) -> usize {
        let r = &self.ridges[r];
        if r.top == f {
            r.bottom
        } else {
            r.top
        }
    }

    fn addridge(&mut self, f: usize, r: usize) {
        self.facets[f].ridges.push(r);
        self.facets[f].ridged = true;
    }

    /// The facets of a list from `f` on, as it stands (`FORALLfacet_`).
    fn facetsfrom(&self, mut f: usize) -> Vec<usize> {
        let mut out = Vec::new();
        while f != NONE && self.facets[f].next != NONE {
            out.push(f);
            f = self.facets[f].next;
        }
        out
    }

    /// `FORALLvisible_facets`.
    fn visiblefacets(&self) -> Vec<usize> {
        let mut out = Vec::new();
        let mut f = self.visible_list;
        while f != NONE && self.facets[f].visible {
            out.push(f);
            f = self.facets[f].next;
        }
        out
    }

    /// `FORALLvertex_(qh.newvertex_list)`.
    fn newvertexlist(&self) -> Vec<usize> {
        let mut out = Vec::new();
        let mut v = self.newvertex_list;
        while v != NONE && self.verts[v].next != NONE {
            out.push(v);
            v = self.verts[v].next;
        }
        out
    }

    fn appendfacet(&mut self, f: usize) {
        let tail = self.facet_tail;
        if tail == self.newfacet_list {
            self.newfacet_list = f;
            if tail == self.visible_list {
                self.visible_list = f;
            }
        }
        if tail == self.facet_next {
            self.facet_next = f;
        }
        let prev = self.facets[tail].prev;
        self.facets[f].prev = prev;
        self.facets[f].next = tail;
        if prev != NONE {
            self.facets[prev].next = f;
        } else {
            self.facet_list = f;
        }
        self.facets[tail].prev = f;
        self.num_facets += 1;
    }

    fn removefacet(&mut self, f: usize) {
        let (next, prev) = (self.facets[f].next, self.facets[f].prev);
        if f == self.newfacet_list {
            self.newfacet_list = next;
        }
        if f == self.facet_next {
            self.facet_next = next;
        }
        if f == self.visible_list {
            self.visible_list = next;
        }
        if prev != NONE {
            self.facets[prev].next = next;
            self.facets[next].prev = prev;
        } else {
            self.facet_list = next;
            self.facets[next].prev = NONE;
        }
        self.num_facets -= 1;
    }

    /// `qh_prependfacet`: `f` before `list`; the caller makes it the list.
    fn prependfacet(&mut self, f: usize, list: usize) {
        let prev = self.facets[list].prev;
        self.facets[f].prev = prev;
        if prev != NONE {
            self.facets[prev].next = f;
        }
        self.facets[list].prev = f;
        self.facets[f].next = list;
        if self.facet_list == list {
            self.facet_list = f;
        }
        if self.facet_next == list {
            self.facet_next = f;
        }
        self.num_facets += 1;
    }

    /// `qh_willdelete`: `f` to the front of the visible facets.
    fn willdelete(&mut self, f: usize, replace: usize) -> Option<()> {
        if self.visible_list == NONE && self.newfacet_list != NONE {
            return None;
        }
        self.removefacet(f);
        let list = if self.visible_list == NONE {
            self.facet_tail
        } else {
            self.visible_list
        };
        self.prependfacet(f, list);
        self.visible_list = f;
        self.num_visible += 1;
        let fc = &mut self.facets[f];
        fc.visible = true;
        fc.f = replace;
        fc.ridges.clear();
        fc.neighbors.clear();
        Some(())
    }

    /// `qh_getreplacement`.
    fn getreplacement(&self, visible: usize) -> usize {
        let mut f = visible;
        while f != NONE && self.facets[f].visible {
            f = self.facets[f].f;
        }
        f
    }

    fn appendvertex(&mut self, v: usize) {
        let tail = self.vertex_tail;
        if tail == self.newvertex_list {
            self.newvertex_list = v;
        }
        self.verts[v].newfacet = true;
        let prev = self.verts[tail].prev;
        self.verts[v].prev = prev;
        self.verts[v].next = tail;
        if prev != NONE {
            self.verts[prev].next = v;
        } else {
            self.vertex_list = v;
        }
        self.verts[tail].prev = v;
    }

    fn removevertex(&mut self, v: usize) {
        let (next, prev) = (self.verts[v].next, self.verts[v].prev);
        if v == self.newvertex_list {
            self.newvertex_list = next;
        }
        if prev != NONE {
            self.verts[prev].next = next;
            self.verts[next].prev = prev;
        } else {
            self.vertex_list = next;
            self.verts[next].prev = NONE;
        }
    }

    fn pt(&self, v: usize) -> V3 {
        self.p[self.verts[v].point]
    }

    fn distplane(&self, pt: V3, f: usize) -> f64 {
        let n = self.facets[f].normal.unwrap_or([0.0; 3]);
        self.facets[f].offset + pt[0] * n[0] + pt[1] * n[1] + pt[2] * n[2]
    }

    /// `qh_divzero`: `None` for a division by as good as zero.
    fn divzero(numer: f64, denom: f64, mindenom1: f64) -> Option<f64> {
        if numer < mindenom1 && numer > -mindenom1 {
            return (numer.abs() < denom.abs()).then(|| numer / denom);
        }
        let temp = denom / numer;
        (temp > mindenom1 || temp < -mindenom1).then(|| numer / denom)
    }

    /// `qh_normalize2`.
    fn normalize2(&self, n: &mut V3, toporient: bool) {
        let mut norm = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        if norm > self.mindenom {
            if !toporient {
                norm = -norm;
            }
            n[0] /= norm;
            n[1] /= norm;
            n[2] /= norm;
        } else if norm == 0.0 {
            *n = [(1.0f64 / 3.0).sqrt(); 3];
        } else {
            if !toporient {
                norm = -norm;
            }
            for k in 0..3 {
                match Self::divzero(n[k], norm, f64::MIN_POSITIVE) {
                    Some(x) => n[k] = x,
                    None => {
                        // qh_maxabsval
                        let (mut m, mut max) = (0, -f64::MAX);
                        for i in 0..3 {
                            if n[i].abs() > max {
                                max = n[i].abs();
                                m = i;
                            }
                        }
                        let s = if n[m] * norm >= 0.0 { 1.0 } else { -1.0 };
                        *n = [0.0; 3];
                        n[m] = s;
                        return;
                    }
                }
            }
        }
    }

    /// `qh_setfacetplane`: through `qh_sethyperplane_det`, or Gaussian
    /// elimination where a vertex is left off its plane.
    fn setfacetplane(&mut self, f: usize) {
        let vs = &self.facets[f].vertices;
        let rows = [self.pt(vs[0]), self.pt(vs[1]), self.pt(vs[2])];
        let same = [false, vs[1] == vs[0], vs[2] == vs[0]];
        let toporient = self.facets[f].toporient;
        let point0 = rows[0];
        let d = |a: usize, b: usize, k: usize| rows[a][k] - rows[b][k];
        let mut n = [
            det2(d(2, 0, 1), d(2, 0, 2), d(1, 0, 1), d(1, 0, 2)),
            det2(d(1, 0, 0), d(1, 0, 2), d(2, 0, 0), d(2, 0, 2)),
            det2(d(2, 0, 0), d(2, 0, 1), d(1, 0, 0), d(1, 0, 1)),
        ];
        self.normalize2(&mut n, toporient);
        let mut offset = -(point0[0] * n[0] + point0[1] * n[1] + point0[2] * n[2]);
        let mut nearzero = false;
        for i in [2, 1] {
            if same[i] {
                continue;
            }
            let pt = rows[i];
            let dist = offset + (pt[0] * n[0] + pt[1] * n[1] + pt[2] * n[2]);
            if dist > self.distround || dist < -self.distround {
                nearzero = true;
                break;
            }
        }
        if nearzero {
            let mut m = Vec::new();
            for i in 1..3 {
                if !same[i] {
                    m.push([d(i, 0, 0), d(i, 0, 1), d(i, 0, 2)]);
                }
            }
            m.resize(2, [0.0; 3]);
            (n, offset) = self.sethyperplane_gauss([m[0], m[1]], point0, toporient, &mut nearzero);
        }
        self.facets[f].normal = Some(n);
        self.facets[f].offset = offset;
        if nearzero {
            self.orientoutside(f);
        }
        self.checkflipped(f);
    }

    /// `qh_sethyperplane_gauss`: `qh_gausselim`, `qh_backnormal`.
    fn sethyperplane_gauss(
        &self,
        mut rows: [V3; 2],
        point0: V3,
        toporient: bool,
        nearzero: &mut bool,
    ) -> (V3, f64) {
        let mut sign = toporient;
        *nearzero = false;
        for k in 0..2 {
            let mut pivot_abs = rows[k][k].abs();
            let mut pivoti = k;
            for i in k + 1..2 {
                let temp = rows[i][k].abs();
                if temp > pivot_abs {
                    pivot_abs = temp;
                    pivoti = i;
                }
            }
            if pivoti != k {
                rows.swap(pivoti, k);
                sign = !sign;
            }
            if pivot_abs <= self.nearzero[k] {
                *nearzero = true;
                if pivot_abs == 0.0 {
                    continue;
                }
            }
            for i in k + 1..2 {
                let n = rows[i][k] / rows[k][k];
                for j in k + 1..3 {
                    rows[i][j] -= n * rows[k][j];
                }
            }
        }
        for k in 0..2 {
            if rows[k][k] < 0.0 {
                sign = !sign;
            }
        }
        // qh_backnormal
        let last = if sign { -1.0 } else { 1.0 };
        let mut n = [0.0, 0.0, last];
        for i in (0..2).rev() {
            n[i] = 0.0;
            for j in i + 1..3 {
                n[i] -= rows[i][j] * n[j];
            }
            let diagonal = rows[i][i];
            if diagonal.abs() > self.mindenom_2 {
                n[i] /= diagonal;
            } else {
                match Self::divzero(n[i], diagonal, self.mindenom_1_2) {
                    Some(x) => n[i] = x,
                    None => {
                        *nearzero = true;
                        n[i] = last;
                        for x in n.iter_mut().skip(i + 1) {
                            *x = 0.0;
                        }
                    }
                }
            }
        }
        self.normalize2(&mut n, true);
        let mut offset = -(point0[0] * n[0]);
        offset -= point0[1] * n[1];
        offset -= point0[2] * n[2];
        (n, offset)
    }

    /// `qh_orientoutside`.
    fn orientoutside(&mut self, f: usize) {
        if self.distplane(self.interior, f) > 0.0 {
            let fc = &mut self.facets[f];
            fc.normal = fc.normal.map(|n| n.map(|x| -x));
            fc.offset = -fc.offset;
        }
    }

    /// `qh_checkflipped(facet, NULL, qh_ALL)`: whether the interior point is
    /// clearly behind `f`.
    fn checkflipped(&mut self, f: usize) -> bool {
        if self.facets[f].flipped {
            return false;
        }
        if self.distplane(self.interior, f) >= -self.distround {
            self.facets[f].flipped = true;
            return false;
        }
        true
    }

    /// `qh_getangle`.
    fn getangle(&self, a: usize, b: usize) -> f64 {
        let (a, b) = (
            self.facets[a].normal.unwrap_or([0.0; 3]),
            self.facets[b].normal.unwrap_or([0.0; 3]),
        );
        let mut angle = 0.0;
        for k in 0..3 {
            angle += a[k] * b[k];
        }
        angle
    }

    /// `qh_getcenter`.
    fn getcenter(&self, vertices: &[usize]) -> V3 {
        let mut c = [0.0; 3];
        for k in 0..3 {
            for &v in vertices {
                c[k] += self.pt(v)[k];
            }
            c[k] /= vertices.len() as f64;
        }
        c
    }

    /// `qh_getcentrum`, kept in the facet.
    fn centrum(&mut self, f: usize) -> V3 {
        if let Some(c) = self.facets[f].center {
            return c;
        }
        let c = self.getcenter(&self.facets[f].vertices);
        let dist = self.distplane(c, f);
        let n = self.facets[f].normal.unwrap_or([0.0; 3]);
        let c = [c[0] - dist * n[0], c[1] - dist * n[1], c[2] - dist * n[2]];
        self.facets[f].center = Some(c);
        c
    }

    /// `qh_getdistance`: the greatest distance of `f`'s other vertices from
    /// `neighbor`'s plane, with the least and the greatest signed.
    fn getdistance(&self, f: usize, neighbor: usize) -> (f64, f64, f64) {
        let (mut mind, mut maxd) = (0.0, 0.0);
        for &v in &self.facets[f].vertices {
            if !self.facets[neighbor].vertices.contains(&v) {
                let dist = self.distplane(self.pt(v), neighbor);
                if dist < mind {
                    mind = dist;
                } else if dist > maxd {
                    maxd = dist;
                }
            }
        }
        (if maxd > -mind { maxd } else { -mind }, mind, maxd)
    }

    /// `qh_vertex_bestdist2`: the closest two of `vertices`.
    fn vertex_bestdist2(&self, vertices: &[usize]) -> (f64, usize, usize) {
        let (mut bestdist, mut best, mut best2) = (f64::MAX, NONE, NONE);
        for (i, &v) in vertices.iter().enumerate() {
            for &w in &vertices[i + 1..] {
                let (a, b) = (self.pt(v), self.pt(w));
                let mut dist = 0.0;
                for k in 0..3 {
                    let diff = a[k] - b[k];
                    dist += diff * diff;
                }
                if dist < bestdist {
                    bestdist = dist;
                    best = v;
                    best2 = w;
                }
            }
        }
        (bestdist.sqrt(), best, best2)
    }

    /// `qh_detsimplex`: the determinant of the first `dim` simplex points
    /// about `apex`, in their first `dim` coordinates.
    fn detsimplex(
        &self,
        apex: usize,
        simplex: &[usize],
        dim: usize,
        nearzero_tol: &[f64; 3],
    ) -> (f64, bool) {
        let a = self.p[apex];
        let r = |i: usize, k: usize| self.p[simplex[i]][k] - a[k];
        if dim == 2 {
            let det = det2(r(0, 0), r(0, 1), r(1, 0), r(1, 1));
            (det, det.abs() < 10.0 * nearzero_tol[1])
        } else {
            let det = r(0, 0) * det2(r(1, 1), r(1, 2), r(2, 1), r(2, 2))
                - r(1, 0) * det2(r(0, 1), r(0, 2), r(2, 1), r(2, 2))
                + r(2, 0) * det2(r(0, 1), r(0, 2), r(1, 1), r(1, 2));
            (det, det.abs() < 10.0 * nearzero_tol[2])
        }
    }

    /// `qh_initbuild`: `qh_maxmin`, `qh_detroundoff`, `qh_maxsimplex`,
    /// `qh_initialhull`, `qh_partitionall`, `qh_furthestnext`.
    fn initbuild(p: &'a [V3]) -> Option<Self> {
        let n = p.len();
        // qh_maxmin
        let mut maxabs = 0.0f64;
        let mut maxwidth = -f64::MAX;
        let mut maxsum = 0.0f64;
        let mut nearzero = [0.0; 3];
        let mut maxpoints = Vec::with_capacity(6);
        for k in 0..3 {
            let (mut minimum, mut maximum) = (0usize, 0usize);
            for i in 0..n {
                if p[maximum][k] < p[i][k] {
                    maximum = i;
                } else if p[minimum][k] > p[i][k] {
                    minimum = i;
                }
            }
            let (hi, lo) = (p[maximum][k], -p[minimum][k]);
            let maxcoord = if hi > lo { hi } else { lo };
            let width = p[maximum][k] - p[minimum][k];
            if maxwidth < width {
                maxwidth = width;
            }
            if maxabs < maxcoord {
                maxabs = maxcoord;
            }
            maxsum += maxcoord;
            maxpoints.push(minimum);
            maxpoints.push(maximum);
            nearzero[k] = 80.0 * maxsum * f64::EPSILON;
        }
        // qh_detroundoff, with qhull's defaults under merging
        let mut maxdistsum = 3.0f64.sqrt() * maxabs;
        if maxdistsum > maxsum {
            maxdistsum = maxsum;
        }
        let distround = f64::EPSILON * (3.0 * maxdistsum * 1.01 + maxabs);
        let premerge_centrum = 2.0 * distround;
        let minvisible = premerge_centrum;
        let minoutside = 2.0 * minvisible;
        let mut onemerge = 3.0f64.sqrt() * maxwidth * 0.0 + distround;
        onemerge = fmax(onemerge, 3.0 * premerge_centrum + distround);
        let mindenom_1_2 = (f64::MIN_POSITIVE * 3.0).sqrt();
        let mut q = Qh {
            p,
            facets: Vec::new(),
            verts: Vec::new(),
            ridges: Vec::new(),
            facet_list: 0,
            facet_tail: 0,
            facet_next: NONE,
            newfacet_list: 0,
            visible_list: NONE,
            vertex_list: 0,
            vertex_tail: 0,
            newvertex_list: 0,
            num_facets: 0,
            num_visible: 0,
            first_newfacet: 0,
            visit_id: 0,
            vertex_visit: 0,
            totmerge: 0,
            vertexneighbors: false,
            distround,
            onemerge,
            nearinside: onemerge * 5.0,
            widefacet: fmax(fmax(minoutside, 6.0 * minvisible), 6.0 * minvisible),
            centrum_radius: premerge_centrum,
            minvisible,
            maxcoplanar: minvisible,
            minoutside,
            maxoutside: 0.0,
            max_outside: 0.0,
            min_vertex: -distround,
            mindenom: f64::MIN_POSITIVE * maxabs,
            mindenom_1_2,
            mindenom_2: mindenom_1_2 * maxabs,
            nearzero,
            interior: [0.0; 3],
            findbestnew: false,
            findbest_notsharp: false,
            repart_facetid: 0,
            coplanarfacetset: Vec::new(),
            del_vertices: Vec::new(),
            facet_mergeset: Vec::new(),
            degen_mergeset: Vec::new(),
            vertex_mergeset: Vec::new(),
        };
        q.detmaxoutside();
        if !(maxwidth > 0.0) {
            return None;
        }
        q.newfacet();
        q.newvertex(NONE);

        // qh_maxsimplex(dim 3, maxpoints, points, &simplex)
        let mut simplex: Vec<usize> = Vec::with_capacity(4);
        let (mut maxcoord, mut mincoord) = (-f64::MAX, f64::MAX);
        let (mut maxx, mut minx) = (NONE, NONE);
        for &pt in &maxpoints {
            if maxcoord < p[pt][0] {
                maxcoord = p[pt][0];
                maxx = pt;
            }
            if mincoord > p[pt][0] {
                mincoord = p[pt][0];
                minx = pt;
            }
        }
        let mut maxdet = maxcoord - mincoord;
        simplex.push(minx);
        if maxx != minx {
            simplex.push(maxx);
        }
        if simplex.len() < 2 {
            return None;
        }
        let mut maxnearzero = false;
        for i in 2..4 {
            let prevdet = maxdet;
            let mut maxpoint = NONE;
            maxdet = -1.0;
            for &pt in &maxpoints {
                if !simplex.contains(&pt) && pt != maxpoint {
                    let (det, nz) = q.detsimplex(pt, &simplex, i, &nearzero);
                    let det = det.abs();
                    if det > maxdet {
                        maxdet = det;
                        maxpoint = pt;
                        maxnearzero = nz;
                    }
                }
            }
            let mut maybe_falsenarrow = false;
            let targetdet = prevdet * maxwidth;
            let mindet = 10.0 * 1.0e-3 * targetdet;
            if maxdet > 0.0 {
                let ratio = maxdet / targetdet;
                if ratio < 1.0e-3 {
                    maybe_falsenarrow = true;
                }
            }
            if maxpoint == NONE || maxnearzero || maybe_falsenarrow {
                for pt in 0..n {
                    if !maxpoints.contains(&pt) && !simplex.contains(&pt) {
                        let (det, nz) = q.detsimplex(pt, &simplex, i, &nearzero);
                        let det = det.abs();
                        if det > maxdet {
                            maxdet = det;
                            maxpoint = pt;
                            maxnearzero = nz;
                            if !maxnearzero && maxdet > mindet {
                                break;
                            }
                        }
                    }
                }
            }
            if maxpoint == NONE {
                return None;
            }
            simplex.push(maxpoint);
        }

        // qh_initialvertices: the simplex by decreasing vertex id.
        let mut vertices = vec![NONE; 4];
        for (k, &pt) in simplex.iter().enumerate() {
            vertices[3 - k] = q.newvertex(pt);
        }
        // qh_createsimplex
        let mut toporient = true;
        let mut created = [NONE; 4];
        for i in 0..4 {
            let f = q.newfacet();
            q.facets[f].vertices = without_nth(&vertices, i);
            q.facets[f].toporient = toporient;
            q.appendfacet(f);
            q.appendvertex(vertices[i]);
            created[i] = f;
            toporient = !toporient;
        }
        for i in 0..4 {
            q.facets[created[i]].neighbors = without_nth(&created, i);
        }
        // qh_initialhull
        q.resetlists(true);
        q.facet_next = q.facet_list;
        q.interior = q.getcenter(&vertices);
        let first = q.facet_list;
        q.setfacetplane(first);
        q.facets[first].flipped = false;
        if q.distplane(q.interior, first) > q.distround {
            for &f in &created {
                q.facets[f].toporient = !q.facets[f].toporient;
            }
            q.setfacetplane(first);
        }
        for &f in &created {
            if f != first {
                q.setfacetplane(f);
            }
        }
        for &f in &created {
            q.facets[f].flipped = false;
            if q.distplane(q.interior, f) > q.distround {
                for &g in &created {
                    q.facets[g].flipped = false;
                    q.facets[g].toporient = !q.facets[g].toporient;
                    q.orientoutside(g);
                }
                break;
            }
        }
        let mut minangle = f64::MAX;
        for &f in &created {
            if !q.checkflipped(f) {
                return None;
            }
            for i in 0..3 {
                minangle = fmin(minangle, q.getangle(f, q.facets[f].neighbors[i]));
            }
        }
        // a narrow hull, which qhull builds by other rules
        if minangle < -0.99999999 {
            return None;
        }

        // qh_partitionall
        let mut pointset: Vec<usize> = (0..n).filter(|i| !simplex.contains(i)).collect();
        let distoutside = q.distoutside();
        for f in q.facetsfrom(q.facet_list) {
            let mut bestpoint = NONE;
            let mut bestdist = -f64::MAX;
            let mut kept = Vec::with_capacity(pointset.len());
            for &pt in &pointset {
                let dist = q.distplane(p[pt], f);
                if dist < distoutside {
                    kept.push(pt);
                } else if bestpoint == NONE {
                    bestpoint = pt;
                    bestdist = dist;
                } else if dist > bestdist {
                    q.facets[f].outside.push(bestpoint);
                    bestpoint = pt;
                    bestdist = dist;
                } else {
                    q.facets[f].outside.push(pt);
                }
            }
            if bestpoint != NONE {
                q.facets[f].outside.push(bestpoint);
                q.facets[f].furthestdist = bestdist;
            }
            pointset = kept;
        }
        q.findbestnew = true;
        for pt in pointset {
            q.partitionpoint(pt, q.facet_list)?;
        }
        q.findbestnew = false;
        q.resetlists(true);
        q.facet_next = q.facet_list;
        // qh_furthestnext
        let mut best = NONE;
        let mut bestdist = -f64::MAX;
        for f in q.facetsfrom(q.facet_list) {
            if !q.facets[f].outside.is_empty() && q.facets[f].furthestdist > bestdist {
                best = f;
                bestdist = q.facets[f].furthestdist;
            }
        }
        if best != NONE {
            q.removefacet(best);
            q.prependfacet(best, q.facet_next);
            q.facet_next = best;
        }
        Some(q)
    }

    /// `qh_detmaxoutside`.
    fn detmaxoutside(&mut self) {
        self.maxoutside = fmax(
            fmax(self.max_outside, self.onemerge + self.distround),
            self.minoutside,
        );
    }

    /// `qh_USEfindbestnew`, as a factor.
    fn wide(&self) -> f64 {
        if self.totmerge > 50 {
            2.0
        } else {
            1.0
        }
    }

    /// `qh_DISToutside`, with merging on.
    fn distoutside(&self) -> f64 {
        self.wide() * fmax(2.0 * self.minoutside, self.max_outside)
    }

    /// `qh_resetlists(qh, stats, resetVisible)`.
    fn resetlists(&mut self, reset_visible: bool) {
        for v in self.newvertexlist() {
            self.verts[v].newfacet = false;
        }
        self.newvertex_list = NONE;
        self.first_newfacet = 0;
        for f in self.facetsfrom(self.newfacet_list) {
            self.facets[f].newfacet = false;
            self.facets[f].dupridge = false;
        }
        self.newfacet_list = NONE;
        if reset_visible {
            for f in self.visiblefacets() {
                self.facets[f].f = NONE;
                self.facets[f].visible = false;
            }
            self.num_visible = 0;
        }
        self.visible_list = NONE;
    }

    /// `qh_findbesthorizon(!qh_IScheckmax, ...)`.
    fn findbesthorizon(&mut self, pt: usize, start: usize, bestdist: &mut f64) -> usize {
        let mut best = start;
        let mut nextfacet = NONE;
        self.visit_id += 1;
        let visitid = self.visit_id;
        let searchdist = self.wide()
            * (self.max_outside + 2.0 * self.distround + fmax(self.minvisible, self.maxcoplanar));
        let mut minsearch = *bestdist - searchdist;
        let mut size = 0usize;
        self.facets[start].visitid = visitid;
        let mut facet = start;
        loop {
            for i in 0..self.facets[facet].neighbors.len() {
                let nb = self.facets[facet].neighbors[i];
                if self.facets[nb].visitid == visitid {
                    continue;
                }
                self.facets[nb].visitid = visitid;
                if !self.facets[nb].flipped {
                    let dist = self.distplane(self.p[pt], nb);
                    if dist > *bestdist {
                        minsearch = dist - searchdist;
                        if dist > *bestdist + searchdist {
                            size = 0;
                        }
                        best = nb;
                        *bestdist = dist;
                    } else if dist < minsearch {
                        continue;
                    }
                }
                if nextfacet != NONE {
                    if size == 0 {
                        self.coplanarfacetset.clear();
                    }
                    size += 1;
                    self.coplanarfacetset.push(nextfacet);
                }
                nextfacet = nb;
            }
            facet = nextfacet;
            if facet != NONE {
                nextfacet = NONE;
            } else if size == 0 {
                break;
            } else {
                size -= 1;
                if size == 0 {
                    facet = self.coplanarfacetset[0];
                    self.coplanarfacetset.clear();
                } else {
                    facet = self.coplanarfacetset.pop().unwrap();
                }
            }
        }
        best
    }

    /// `qh_findbestnew`: the new facet the point is furthest above, its
    /// distance, and whether that is outside.
    fn findbestnew(
        &mut self,
        pt: usize,
        start: usize,
        bestoutside: bool,
    ) -> Option<(usize, f64, bool)> {
        if start == NONE || self.facets[start].next == NONE {
            return None;
        }
        let mut bestdist = -f64::MAX / 2.0;
        let mut best = NONE;
        self.visit_id += 1;
        let visitid = self.visit_id;
        let distoutside = self.distoutside();
        for i in 0..2 {
            let mut f = if i == 0 { start } else { self.newfacet_list };
            while f != NONE && self.facets[f].next != NONE {
                if f == start && i == 1 {
                    break;
                }
                self.facets[f].visitid = visitid;
                if !self.facets[f].flipped {
                    let dist = self.distplane(self.p[pt], f);
                    if dist > bestdist {
                        best = f;
                        if !bestoutside && dist >= distoutside {
                            return Some((best, dist, true));
                        }
                        bestdist = dist;
                    }
                }
                f = self.facets[f].next;
            }
        }
        let from = if best != NONE { best } else { start };
        let best = self.findbesthorizon(pt, from, &mut bestdist);
        Some((best, bestdist, !(bestdist < self.minoutside)))
    }

    /// `qh_sharpnewfacets`.
    fn sharpnewfacets(&self) -> bool {
        let above = |f: usize| self.facets[f].normal.unwrap_or([0.0; 3]).map(|x| x > 0.0);
        let quadrant = above(self.newfacet_list);
        self.facetsfrom(self.newfacet_list)
            .into_iter()
            .any(|f| above(f) != quadrant)
    }

    /// `qh_findbest`: from `start`, uphill to the facet the point is
    /// furthest above, over the new facets only or over all.
    fn findbest(
        &mut self,
        pt: usize,
        start: usize,
        bestoutside: bool,
        isnewfacets: bool,
    ) -> Option<(usize, f64, bool)> {
        let mut bestdist = -f64::MAX / 2.0;
        let mut best = NONE;
        self.visit_id += 1;
        let visitid = self.visit_id;
        if !self.facets[start].flipped {
            let dist = self.distplane(self.p[pt], start);
            if !bestoutside && dist >= self.minoutside {
                return Some((start, dist, true));
            }
            bestdist = dist;
            best = start;
        }
        self.facets[start].visitid = visitid;
        let mut facet = start;
        let mut lastfacet = start;
        while facet != NONE {
            lastfacet = facet;
            let mut switched = NONE;
            for i in 0..self.facets[facet].neighbors.len() {
                let nb = self.facets[facet].neighbors[i];
                let fc = &mut self.facets[nb];
                if (!fc.newfacet && isnewfacets) || fc.visitid == visitid {
                    continue;
                }
                fc.visitid = visitid;
                if !fc.flipped {
                    let dist = self.distplane(self.p[pt], nb);
                    if dist > bestdist {
                        if !bestoutside && dist >= self.minoutside {
                            return Some((nb, dist, true));
                        }
                        best = nb;
                        bestdist = dist;
                        switched = nb;
                        break;
                    }
                }
            }
            facet = switched;
        }
        let mut isoutside = true;
        let mut testhorizon = true;
        if isnewfacets {
            if best == NONE {
                (best, bestdist, isoutside) =
                    self.findbestnew(pt, self.newfacet_list, bestoutside)?;
                testhorizon = false;
            } else if !self.findbest_notsharp && bestdist < -self.distround {
                if self.sharpnewfacets() {
                    (best, bestdist, isoutside) = self.findbestnew(pt, best, bestoutside)?;
                    testhorizon = false;
                    self.findbestnew = true;
                } else {
                    self.findbest_notsharp = true;
                }
            }
        }
        if best == NONE {
            // qh_findbestlower
            bestdist = -f64::MAX / 2.0;
            for &nb in &self.facets[lastfacet].neighbors {
                if !self.facets[nb].flipped {
                    let dist = self.distplane(self.p[pt], nb);
                    if dist > bestdist {
                        best = nb;
                        bestdist = dist;
                    }
                }
            }
            if best == NONE {
                return None;
            }
        }
        if testhorizon {
            best = self.findbesthorizon(pt, best, &mut bestdist);
        }
        if bestdist < self.minoutside {
            isoutside = false;
        }
        Some((best, bestdist, isoutside))
    }

    /// `qh_partitionpoint`: `pt` to the outside or coplanar set of the facet
    /// it is furthest above.
    fn partitionpoint(&mut self, pt: usize, facet: usize) -> Option<()> {
        let (best, bestdist, isoutside) = if self.findbestnew {
            self.findbestnew(pt, facet, false)?
        } else {
            self.findbest(pt, facet, false, true)?
        };
        if self.facets[best].visible {
            return None;
        }
        if isoutside {
            let fc = &mut self.facets[best];
            let isnewoutside = fc.outside.is_empty();
            if isnewoutside || fc.furthestdist < bestdist {
                fc.outside.push(pt);
                fc.furthestdist = bestdist;
            } else {
                let at = fc.outside.len() - 1;
                fc.outside.insert(at, pt);
            }
            if isnewoutside && self.facet_next != best {
                if self.facets[best].newfacet {
                    if self.facets[self.facet_next].newfacet {
                        self.facet_next = self.newfacet_list;
                    }
                } else {
                    self.removefacet(best);
                    self.appendfacet(best);
                    if self.newfacet_list != NONE {
                        self.facets[best].newfacet = true;
                    }
                }
            }
        } else if bestdist >= -self.maxcoplanar || bestdist >= -self.nearinside {
            self.partitioncoplanar(pt, best, Some(bestdist), self.findbestnew)?;
        }
        Some(())
    }

    /// `qh_partitioncoplanar`: `pt` to the coplanar set of a facet, or back
    /// to the outside sets when merges have left it clearly outside.
    fn partitioncoplanar(
        &mut self,
        pt: usize,
        facet: usize,
        dist: Option<f64>,
        allnew: bool,
    ) -> Option<()> {
        let (best, bestdist) = match dist {
            None => {
                let (best, bestdist, _) = if allnew {
                    self.findbestnew(pt, facet, true)?
                } else {
                    self.findbest(pt, facet, true, false)?
                };
                if bestdist < -self.nearinside {
                    self.repart_facetid = 0;
                    return Some(());
                }
                (best, bestdist)
            }
            Some(d) => (facet, d),
        };
        if self.facets[best].visible {
            return None;
        }
        if bestdist > self.max_outside {
            let mut repartition =
                dist.is_none() && facet != best && self.getangle(facet, best) < 0.0;
            if !repartition && bestdist > self.maxoutside * 30.0 {
                if facet == best {
                    if facet == self.repart_facetid {
                        return None;
                    }
                    self.repart_facetid = facet;
                }
                repartition = true;
            }
            if repartition {
                let old = self.findbestnew;
                self.findbestnew = false;
                self.partitionpoint(pt, best)?;
                self.findbestnew = old;
                self.repart_facetid = 0;
                return Some(());
            }
            self.repart_facetid = 0;
            self.max_outside = bestdist;
        }
        match self.facets[best].coplanar.last() {
            Some(&old) if !(self.distplane(self.p[old], best) < bestdist) => {
                let at = self.facets[best].coplanar.len() - 1;
                self.facets[best].coplanar.insert(at, pt);
            }
            _ => self.facets[best].coplanar.push(pt),
        }
        Some(())
    }

    /// `qh_partitionvisible(!qh_ALL)`: the points of deleted facets, and
    /// deleted vertices, to the new facets.
    fn partitionvisible(&mut self) -> Option<()> {
        let mut visible = self.visible_list;
        while visible != NONE && self.facets[visible].visible {
            let outside = std::mem::take(&mut self.facets[visible].outside);
            let coplanar = std::mem::take(&mut self.facets[visible].coplanar);
            if !outside.is_empty() || !coplanar.is_empty() {
                let mut newfacet = self.getreplacement(visible);
                if newfacet == NONE {
                    newfacet = self.newfacet_list;
                }
                if newfacet == NONE || self.facets[newfacet].next == NONE {
                    return None;
                }
                for pt in outside {
                    self.partitionpoint(pt, newfacet)?;
                }
                for pt in coplanar {
                    self.partitioncoplanar(pt, newfacet, None, self.findbestnew)?;
                }
            }
            visible = self.facets[visible].next;
        }
        for i in 0..self.del_vertices.len() {
            let v = self.del_vertices[i];
            if !self.verts[v].partitioned {
                if self.newfacet_list == NONE || self.newfacet_list == self.facet_tail {
                    return None;
                }
                self.partitioncoplanar(self.verts[v].point, self.newfacet_list, None, true)?;
                self.verts[v].partitioned = true;
            }
        }
        Some(())
    }

    /// `qh_deletevisible`.
    fn deletevisible(&mut self) {
        for f in self.visiblefacets() {
            self.removefacet(f);
        }
        self.num_visible = 0;
        for v in std::mem::take(&mut self.del_vertices) {
            self.removevertex(v);
        }
    }

    /// `qh_buildhull`: `qh_nextfurthest` and `qh_addpoint` until no point
    /// is outside.
    fn buildhull(&mut self, max_vertices: Option<usize>) -> Option<()> {
        self.facet_next = self.facet_list;
        while self.facet_next != self.facet_tail {
            let mut f = self.facet_next;
            if self.facets[f].outside.is_empty() {
                self.facet_next = self.facets[f].next;
                continue;
            }
            if let Some(most) = max_vertices {
                self.furthestnext();
                f = self.facet_next;
                let mut n = 0;
                let mut v = self.vertex_list;
                while v != self.vertex_tail {
                    n += 1;
                    v = self.verts[v].next;
                }
                if n >= most {
                    break;
                }
            }
            let furthest = self.facets[f].outside.pop()?;
            self.addpoint(furthest, f)?;
        }
        Some(())
    }

    /// `qh_furthestnext`: the facet with the furthest outside point is
    /// looked at next.
    fn furthestnext(&mut self) {
        let mut best = NONE;
        let mut bestdist = -f64::MAX;
        let mut f = self.facet_list;
        while f != self.facet_tail {
            let fc = &self.facets[f];
            if !fc.outside.is_empty() && fc.furthestdist > bestdist {
                best = f;
                bestdist = fc.furthestdist;
            }
            f = fc.next;
        }
        if best != NONE {
            self.removefacet(best);
            self.prependfacet(best, self.facet_next);
            self.facet_next = best;
        }
    }

    /// `qh_findhorizon`: the facets visible from the point, and which of
    /// those around them it is coplanar with.
    fn findhorizon(&mut self, pt: V3, facet: usize) -> Option<()> {
        self.removefacet(facet);
        self.appendfacet(facet);
        self.num_visible = 1;
        self.visible_list = facet;
        self.facets[facet].visible = true;
        self.facets[facet].f = NONE;
        self.visit_id += 1;
        let mut numhorizon = 0;
        let mut visible = self.visible_list;
        while visible != NONE && self.facets[visible].visible {
            if self.facets[visible].neighbors.is_empty() {
                return None;
            }
            self.facets[visible].visitid = self.visit_id;
            for i in 0..self.facets[visible].neighbors.len() {
                let nb = self.facets[visible].neighbors[i];
                if self.facets[nb].visitid == self.visit_id {
                    continue;
                }
                self.facets[nb].visitid = self.visit_id;
                let dist = self.distplane(pt, nb);
                if dist > self.minvisible {
                    self.removefacet(nb);
                    self.appendfacet(nb);
                    self.facets[nb].visible = true;
                    self.facets[nb].f = NONE;
                    self.num_visible += 1;
                } else {
                    if dist >= -self.maxcoplanar {
                        self.facets[nb].coplanarhorizon = true;
                        if dist > 0.0 {
                            self.max_outside = fmax(self.max_outside, dist);
                            self.facets[nb].maxoutside = fmax(self.facets[nb].maxoutside, dist);
                        } else {
                            self.min_vertex = fmin(self.min_vertex, dist);
                        }
                    } else {
                        self.facets[nb].coplanarhorizon = false;
                    }
                    numhorizon += 1;
                }
            }
            visible = self.facets[visible].next;
        }
        (numhorizon > 0).then_some(())
    }

    /// `qh_makenewfacet`.
    fn makenewfacet(&mut self, vertices: Vec<usize>, toporient: bool, horizon: usize) -> usize {
        self.newvertices(&vertices);
        let f = self.newfacet();
        self.facets[f].vertices = vertices;
        self.facets[f].toporient = toporient;
        self.facets[f].neighbors.push(horizon);
        self.appendfacet(f);
        f
    }

    /// `qh_newvertices`: the vertices to the end of the list, as new.
    fn newvertices(&mut self, vertices: &[usize]) {
        for &v in vertices {
            if !self.verts[v].newfacet {
                self.removevertex(v);
                self.appendvertex(v);
            }
        }
    }

    /// `qh_makenew_nonsimplicial`: a new facet on each of `visible`'s
    /// horizon ridges; the last made.
    fn makenew_nonsimplicial(&mut self, visible: usize, apex: usize) -> Option<usize> {
        let mut made = NONE;
        for r in self.facets[visible].ridges.clone() {
            let nb = self.otherfacet(r, visible);
            if !self.facets[nb].visible {
                let toporient = self.ridges[r].top == visible;
                let mut vertices = vec![apex];
                vertices.extend_from_slice(&self.ridges[r].vertices);
                let nf = self.makenewfacet(vertices, toporient, nb);
                made = nf;
                if self.facets[nb].coplanarhorizon {
                    self.facets[nf].mergehorizon = true;
                    if !self.facets[nb].seen {
                        self.facets[nf].f = nf;
                        self.facets[nb].f = nf;
                    } else {
                        let same = self.facets[nb].f;
                        self.facets[nf].f = self.facets[same].f;
                        self.facets[same].f = nf;
                    }
                }
                if self.facets[nb].seen {
                    if self.facets[nb].simplicial {
                        return None;
                    }
                    self.facets[nb].neighbors.push(nf);
                } else {
                    setreplace(&mut self.facets[nb].neighbors, visible, nf)?;
                }
                if self.facets[nb].simplicial {
                    setdel(&mut self.facets[nb].ridges, r);
                } else {
                    self.addridge(nf, r);
                    let ridge = &mut self.ridges[r];
                    if toporient {
                        ridge.top = nf;
                        ridge.simplicialtop = true;
                    } else {
                        ridge.bottom = nf;
                        ridge.simplicialbot = true;
                    }
                }
            }
            self.facets[nb].seen = true;
        }
        Some(made)
    }

    /// `qh_makenew_simplicial`.
    fn makenew_simplicial(&mut self, visible: usize, apex: usize) -> Option<usize> {
        let mut made = NONE;
        for nb in self.facets[visible].neighbors.clone() {
            if self.facets[nb].seen || self.facets[nb].visible {
                continue;
            }
            let horizonskip = self.facets[nb]
                .neighbors
                .iter()
                .position(|&x| x == visible)?;
            let mut vertices = vec![apex];
            vertices.extend(without_nth(&self.facets[nb].vertices, horizonskip));
            let toporient = self.facets[nb].toporient == (horizonskip & 1 == 1);
            let nf = self.makenewfacet(vertices, toporient, nb);
            made = nf;
            if self.facets[nb].coplanarhorizon {
                self.facets[nf].f = nf;
                self.facets[nf].mergehorizon = true;
            }
            self.facets[nb].neighbors[horizonskip] = nf;
        }
        Some(made)
    }

    /// `qh_makenewfacets`: the cone from the point to the horizon.
    fn makenewfacets(&mut self, pt: usize) -> Option<()> {
        self.newfacet_list = self.facet_tail;
        self.newvertex_list = self.vertex_tail;
        let apex = self.newvertex(pt);
        self.appendvertex(apex);
        self.visit_id += 1;
        // both are carried from one visible facet to the next
        let (mut newfacet, mut newfacet2) = (NONE, NONE);
        let mut visible = self.visible_list;
        while visible != NONE && self.facets[visible].visible {
            for i in 0..self.facets[visible].neighbors.len() {
                let nb = self.facets[visible].neighbors[i];
                self.facets[nb].seen = false;
            }
            if self.facets[visible].ridged {
                self.facets[visible].visitid = self.visit_id;
                newfacet2 = self.makenew_nonsimplicial(visible, apex)?;
            }
            if self.facets[visible].simplicial {
                newfacet = self.makenew_simplicial(visible, apex)?;
            }
            if newfacet2 != NONE {
                newfacet = newfacet2;
            }
            if newfacet != NONE {
                self.facets[visible].f = newfacet;
            }
            self.facets[visible].ridges.clear();
            self.facets[visible].neighbors.clear();
            visible = self.facets[visible].next;
        }
        Some(())
    }

    /// Where the hash of a new facet's ridge starts (`qh_gethash`, over the
    /// vertices' ids rather than their addresses).
    fn gethash(&self, f: usize, skip: usize, size: usize) -> usize {
        let v = &self.facets[f].vertices;
        (v[1] + v[2] - v[skip]) % size
    }

    /// `qh_addhash`.
    fn addhash(table: &mut [usize], f: usize, hash: usize) {
        let mut scan = hash;
        while table[scan] != NONE && table[scan] != f {
            scan = (scan + 1) % table.len();
        }
        table[scan] = f;
    }

    /// `qh_matchnewfacets`: the new facets that share the ridge of the apex
    /// and a horizon vertex made neighbours.
    fn matchnewfacets(&mut self) -> Option<()> {
        let new = self.facetsfrom(self.newfacet_list);
        for &f in &new {
            self.facets[f].neighbors.resize(1, NONE);
            self.facets[f].neighbors.resize(DIM, NONE);
        }
        let mut size = ((new.len() * (DIM - 1) + 1) * 2) | 1;
        while size % 3 == 0 || size % 5 == 0 {
            size += 2;
        }
        let mut table = vec![NONE; size];
        let mut hashcount = 0i64;
        for &f in &new {
            if !self.facets[f].simplicial {
                return None;
            }
            for skip in 1..DIM {
                self.matchneighbor(f, skip, &mut table, &mut hashcount)?;
            }
        }
        if hashcount != 0 {
            for &f in &new {
                if self.facets[f].dupridge {
                    for i in 0..DIM {
                        if self.facets[f].neighbors[i] == DUPLICATE_RIDGE {
                            self.matchdupridge(f, i, &table, &mut hashcount)?;
                        }
                    }
                }
            }
        }
        (hashcount == 0).then_some(())
    }

    /// `qh_matchneighbor`.
    fn matchneighbor(
        &mut self,
        newfacet: usize,
        newskip: usize,
        table: &mut [usize],
        hashcount: &mut i64,
    ) -> Option<()> {
        let mut newfound = false;
        let hash = self.gethash(newfacet, newskip, table.len());
        let mut scan = hash;
        while table[scan] != NONE {
            let facet = table[scan];
            scan = (scan + 1) % table.len();
            if facet == newfacet {
                newfound = true;
                continue;
            }
            let Some((skip, same)) = matchvertices(
                &self.facets[newfacet].vertices,
                newskip,
                &self.facets[facet].vertices,
            ) else {
                continue;
            };
            let ismatch = same == (self.facets[newfacet].toporient ^ self.facets[facet].toporient);
            let matchfacet = self.facets[facet].neighbors[skip];
            if ismatch && matchfacet == NONE {
                self.facets[facet].neighbors[skip] = newfacet;
                self.facets[newfacet].neighbors[newskip] = facet;
                *hashcount -= 1;
                return Some(());
            }
            self.facets[newfacet].neighbors[newskip] = DUPLICATE_RIDGE;
            self.facets[newfacet].dupridge = true;
            Self::addhash(table, newfacet, hash);
            *hashcount += 1;
            if matchfacet != DUPLICATE_RIDGE {
                self.facets[facet].neighbors[skip] = DUPLICATE_RIDGE;
                self.facets[facet].dupridge = true;
                if matchfacet != NONE {
                    setreplace(
                        &mut self.facets[matchfacet].neighbors,
                        facet,
                        DUPLICATE_RIDGE,
                    )?;
                    self.facets[matchfacet].dupridge = true;
                    Self::addhash(table, matchfacet, hash);
                    *hashcount += 2;
                }
            }
            return Some(());
        }
        if !newfound {
            table[scan] = newfacet;
        }
        *hashcount += 1;
        Some(())
    }

    /// `qh_matchdupridge`: of the facets around a ridge shared by more than
    /// two, the pair to keep as neighbours; the others are to merge.
    fn matchdupridge(
        &mut self,
        atfacet: usize,
        atskip: usize,
        table: &[usize],
        hashcount: &mut i64,
    ) -> Option<()> {
        // (facet, skip, newfacet, newskip)
        let mut maxmatch: Option<(usize, usize, usize, usize)> = None;
        let mut good: Option<(usize, usize, usize, usize)> = None;
        let mut goodmatch2 = false;
        let (mut maxdist, mut gooddist) = (-f64::MAX, 0.0);
        let maxgood = 50.0 * (self.onemerge + self.distround);
        let hash = self.gethash(atfacet, atskip, table.len());
        let mut isduplicate = false;
        for makematch in [false, true] {
            self.visit_id += 1;
            let (mut newfacet, mut newskip) = (atfacet, atskip);
            while newfacet != NONE {
                let (mut nextfacet, mut nextskip) = (NONE, 0);
                self.facets[newfacet].visitid = self.visit_id;
                let mut scan = hash;
                while table[scan] != NONE {
                    let facet = table[scan];
                    scan = (scan + 1) % table.len();
                    if !self.facets[facet].dupridge || self.facets[facet].visitid == self.visit_id {
                        continue;
                    }
                    let Some((skip, same)) = matchvertices(
                        &self.facets[newfacet].vertices,
                        newskip,
                        &self.facets[facet].vertices,
                    ) else {
                        continue;
                    };
                    if self.facets[newfacet].vertices[newskip] == self.facets[facet].vertices[skip]
                    {
                        isduplicate = true;
                    }
                    let ismatch =
                        same == (self.facets[newfacet].toporient ^ self.facets[facet].toporient);
                    if self.facets[facet].neighbors[skip] != DUPLICATE_RIDGE {
                        if !makematch {
                            return None;
                        }
                    } else if !ismatch {
                        nextfacet = facet;
                        nextskip = skip;
                    } else if self.facets[newfacet].neighbors[newskip] == DUPLICATE_RIDGE {
                        if makematch {
                            if self.facets[newfacet].tricoplanar {
                                self.facets[facet].neighbors[skip] = newfacet;
                                self.facets[newfacet].neighbors[newskip] = facet;
                            } else if let (Some(g), true) = (good, goodmatch2) {
                                self.facets[g.2].neighbors[g.3] = MERGE_RIDGE;
                                self.facets[facet].neighbors[skip] = newfacet;
                                self.facets[newfacet].neighbors[newskip] = facet;
                                goodmatch2 = false;
                            } else {
                                self.facets[facet].neighbors[skip] = newfacet;
                                self.facets[newfacet].neighbors[newskip] = MERGE_RIDGE;
                            }
                            *hashcount -= 2;
                            continue;
                        }
                        for f in [facet, newfacet] {
                            if self.facets[f].normal.is_none() {
                                self.setfacetplane(f);
                            }
                        }
                        let mut dupdist = self.getdistance(facet, newfacet).0;
                        let dupdist2 = self.getdistance(newfacet, facet).0;
                        let (ff, nf) = (self.facets[facet].flipped, self.facets[newfacet].flipped);
                        let fwd = (facet, skip, newfacet, newskip);
                        let back = (newfacet, newskip, facet, skip);
                        let goodflipped = good.map(|g| self.facets[g.0].flipped);
                        if isduplicate {
                            good = None;
                            maxdist = fmin(dupdist, dupdist2);
                            maxmatch = Some(fwd);
                            break;
                        } else if ff && !nf && dupdist < maxgood {
                            if goodflipped != Some(true) || dupdist < gooddist {
                                good = Some(fwd);
                                gooddist = dupdist;
                            }
                        } else if nf && !ff && dupdist2 < maxgood {
                            if goodflipped != Some(true) || dupdist2 < gooddist {
                                good = Some(back);
                                gooddist = dupdist2;
                            }
                        } else if dupdist < maxgood && (!nf || ff) {
                            if good.is_none() || (goodflipped == Some(false) && dupdist < gooddist)
                            {
                                good = Some(fwd);
                                gooddist = dupdist;
                            }
                        } else if dupdist2 < maxgood && (!ff || nf) {
                            if good.is_none() || (goodflipped == Some(false) && dupdist2 < gooddist)
                            {
                                good = Some(back);
                                gooddist = dupdist2;
                            }
                        } else if good.is_none() {
                            if !nf || ff {
                                dupdist = fmin(dupdist, dupdist2);
                            }
                            if dupdist > maxdist {
                                maxdist = dupdist;
                                maxmatch = Some(fwd);
                            }
                        }
                    }
                }
                if makematch && self.facets[newfacet].neighbors[newskip] == DUPLICATE_RIDGE {
                    return None;
                }
                newfacet = nextfacet;
                newskip = nextskip;
            }
            if !makematch {
                goodmatch2 = good.is_some();
                let (a, askip, b, bskip) = good.or(maxmatch)?;
                self.facets[a].neighbors[askip] = b;
                self.facets[b].neighbors[bskip] = a;
                *hashcount -= 2;
            }
        }
        Some(())
    }

    /// `qh_update_vertexneighbors_cone`, and `qh_update_vertexneighbors`
    /// (`cone` false): visible facets off the vertices' neighbours, new ones
    /// on, and vertices left without a facet deleted.
    fn update_vertexneighbors(&mut self, cone: bool) {
        let visiblefacets = self.visiblefacets();
        if self.vertexneighbors {
            for v in self.newvertexlist() {
                let mut nbs = std::mem::take(&mut self.verts[v].neighbors);
                if cone {
                    let mut i = 0;
                    while i < nbs.len() {
                        if self.facets[nbs[i]].visible {
                            nbs.swap_remove(i);
                        } else {
                            i += 1;
                        }
                    }
                } else {
                    nbs.retain(|&f| !self.facets[f].visible);
                }
                self.verts[v].neighbors = nbs;
            }
            for f in self.facetsfrom(self.newfacet_list) {
                for &v in &self.facets[f].vertices {
                    if cone || (self.first_newfacet != 0 && f >= self.first_newfacet) {
                        self.verts[v].neighbors.push(f);
                    } else {
                        setunique(&mut self.verts[v].neighbors, f);
                    }
                }
            }
        }
        for f in visiblefacets {
            for i in 0..self.facets[f].vertices.len() {
                let v = self.facets[f].vertices[i];
                if self.verts[v].newfacet || self.verts[v].deleted {
                    continue;
                }
                if self.vertexneighbors
                    && self.verts[v]
                        .neighbors
                        .iter()
                        .any(|&n| !self.facets[n].visible)
                {
                    setdel(&mut self.verts[v].neighbors, f);
                } else {
                    self.verts[v].deleted = true;
                    self.del_vertices.push(v);
                }
            }
        }
    }

    /// `qh_vertexneighbors`.
    fn make_vertexneighbors(&mut self) {
        if self.vertexneighbors {
            return;
        }
        for v in &mut self.verts {
            v.neighbors.clear();
        }
        for f in self.facetsfrom(self.facet_list) {
            if !self.facets[f].visible {
                for &v in &self.facets[f].vertices {
                    self.verts[v].neighbors.push(f);
                }
            }
        }
        self.vertexneighbors = true;
    }

    /// `qh_addpoint`.
    fn addpoint(&mut self, furthest: usize, facet: usize) -> Option<()> {
        self.detmaxoutside();
        self.findhorizon(self.p[furthest], facet)?;
        // qh_buildcone
        self.first_newfacet = self.facets.len();
        self.makenewfacets(furthest)?;
        self.matchnewfacets()?;
        for f in self.facetsfrom(self.newfacet_list) {
            if !self.facets[f].mergehorizon {
                self.setfacetplane(f);
            }
        }
        self.update_vertexneighbors(true);
        self.findbestnew = false;
        self.premerge()?;
        self.findbestnew = self.totmerge > 50
            || self
                .facetsfrom(self.newfacet_list)
                .iter()
                .any(|&f| !self.facets[f].simplicial);
        self.partitionvisible()?;
        self.findbestnew = false;
        self.findbest_notsharp = false;
        self.deletevisible();
        self.resetlists(true);
        self.all_vertexmerges()?;
        self.freemergesets()
    }

    /// `qh_freemergesets`, which must be empty.
    fn freemergesets(&self) -> Option<()> {
        (self.facet_mergeset.is_empty()
            && self.degen_mergeset.is_empty()
            && self.vertex_mergeset.is_empty())
        .then_some(())
    }

    /// `qh_checkzero(!qh_ALL)`: whether the cone is simplicial and clearly
    /// convex, so that nothing merges.
    fn checkzero(&self) -> bool {
        let new = self.facetsfrom(self.newfacet_list);
        for &f in &new {
            let fc = &self.facets[f];
            if !self.facets[fc.neighbors[0]].simplicial
                || fc.flipped
                || fc.dupridge
                || fc.normal.is_none()
            {
                return false;
            }
        }
        for &f in &new {
            let fc = &self.facets[f];
            for i in 1..fc.neighbors.len() {
                if self.distplane(self.pt(fc.vertices[i]), fc.neighbors[i]) >= -2.0 * self.distround
                {
                    return false;
                }
            }
            // the horizon's first vertex that is not on the ridge
            for &v in &self.facets[fc.neighbors[0]].vertices {
                if !fc.vertices[1..].contains(&v) {
                    if self.distplane(self.pt(v), f) >= -2.0 * self.distround {
                        return false;
                    }
                    break;
                }
            }
        }
        true
    }

    /// `qh_premerge`: the new facets merged with their horizon and with
    /// each other until all are clearly convex.
    fn premerge(&mut self) -> Option<()> {
        if self.checkzero() {
            return Some(());
        }
        let mut othermerge = false;
        self.mark_dupridges()?;
        self.mergecycle_all(&mut othermerge)?;
        self.forcedmerges(&mut othermerge)?;
        self.flippedmerges(&mut othermerge)?;
        // qh_getmergeset_initial
        self.visit_id += 1;
        for f in self.facetsfrom(self.newfacet_list) {
            self.facets[f].visitid = self.visit_id;
            for nb in self.facets[f].neighbors.clone() {
                if self.facets[nb].visitid != self.visit_id && self.test_appendmerge(f, nb)? {
                    let r = self.facets[nb]
                        .ridges
                        .iter()
                        .copied()
                        .find(|&r| self.otherfacet(r, nb) == f);
                    if let Some(r) = r {
                        self.ridges[r].nonconvex = true;
                    }
                }
            }
            self.facets[f].tested = true;
            for &r in &self.facets[f].ridges {
                self.ridges[r].tested = true;
            }
        }
        self.sort_mergeset();
        self.all_merges(othermerge)
    }

    /// `qh_compare_facetmerge` under glibc's `qsort`, which keeps the order
    /// of merges that compare equal.
    fn sort_mergeset(&mut self) {
        self.facet_mergeset
            .sort_by(|a, b| b.ty.cmp(&a.ty).then(b.distance.total_cmp(&a.distance)));
    }

    /// `qh_getmergeset`: the merges of facets not tested yet.
    fn getmergeset(&mut self) -> Option<()> {
        self.visit_id += 1;
        for f in self.facetsfrom(self.newfacet_list) {
            if self.facets[f].tested {
                continue;
            }
            self.facets[f].visitid = self.visit_id;
            for i in 0..self.facets[f].neighbors.len() {
                let nb = self.facets[f].neighbors[i];
                self.facets[nb].seen = false;
            }
            for r in self.facets[f].ridges.clone() {
                if self.ridges[r].tested && !self.ridges[r].nonconvex {
                    continue;
                }
                let nb = self.otherfacet(r, f);
                if self.facets[nb].seen {
                    self.ridges[r].tested = true;
                    self.ridges[r].nonconvex = false;
                } else if self.facets[nb].visitid != self.visit_id {
                    self.facets[nb].seen = true;
                    self.ridges[r].nonconvex = self.test_appendmerge(f, nb)?;
                    self.ridges[r].tested = true;
                }
            }
            self.facets[f].tested = true;
        }
        self.sort_mergeset();
        Some(())
    }

    /// `qh_test_appendmerge`, `qh_test_centrum_merge`: whether the ridge
    /// between two facets is convex, by each one's centrum and the other's
    /// plane; a merge is noted if not.
    fn test_appendmerge(&mut self, f: usize, nb: usize) -> Option<bool> {
        let (mut isconcave, mut iscoplanar) = (false, false);
        let c = self.centrum(f);
        let dist = self.distplane(c, nb);
        if dist > self.centrum_radius {
            isconcave = true;
        } else if dist >= -self.centrum_radius {
            iscoplanar = true;
        }
        let c = self.centrum(nb);
        let dist2 = self.distplane(c, f);
        if dist2 > self.centrum_radius {
            isconcave = true;
        } else if !iscoplanar && dist2 >= -self.centrum_radius {
            iscoplanar = true;
        }
        if !isconcave && !iscoplanar {
            return Some(false);
        }
        if isconcave && iscoplanar {
            if dist > dist2 {
                self.appendmergeset(f, nb, MergeType::ConcaveCoplanar, dist)?;
            } else {
                self.appendmergeset(nb, f, MergeType::ConcaveCoplanar, dist2)?;
            }
        } else if isconcave {
            self.appendmergeset(f, nb, MergeType::Concave, fmax(dist, dist2))?;
        } else {
            self.appendmergeset(f, nb, MergeType::Coplanar, fmin(dist.abs(), dist2.abs()))?;
        }
        Some(true)
    }

    /// `qh_appendmergeset`.
    fn appendmergeset(&mut self, f: usize, nb: usize, ty: MergeType, distance: f64) -> Option<()> {
        if (self.facets[f].redundant && ty != MergeType::Mirror) || self.facets[nb].redundant {
            return Some(());
        }
        if self.facets[f].degenerate && ty == MergeType::Degen {
            return Some(());
        }
        if self.facets[nb].flipped && !self.facets[f].flipped && ty != MergeType::DupRidge {
            return None;
        }
        let merge = Merge {
            distance,
            facet1: f,
            facet2: nb,
            ty,
        };
        match ty {
            MergeType::Degen => {
                self.facets[f].degenerate = true;
                if self
                    .degen_mergeset
                    .last()
                    .is_none_or(|m| m.ty == MergeType::Degen)
                {
                    self.degen_mergeset.push(merge);
                } else {
                    self.degen_mergeset.insert(0, merge);
                }
            }
            MergeType::Redundant => {
                self.facets[f].redundant = true;
                self.degen_mergeset.push(merge);
            }
            MergeType::Mirror => {
                if self.facets[f].redundant || self.facets[f].vertices != self.facets[nb].vertices {
                    return None;
                }
                self.facets[f].redundant = true;
                self.facets[nb].redundant = true;
                self.degen_mergeset.push(merge);
            }
            _ => self.facet_mergeset.push(merge),
        }
        Some(())
    }

    /// `qh_all_merges(othermerge, False)`.
    fn all_merges(&mut self, mut othermerge: bool) -> Option<()> {
        let mut wasmerge;
        loop {
            wasmerge = false;
            while !self.facet_mergeset.is_empty() || !self.degen_mergeset.is_empty() {
                if !self.degen_mergeset.is_empty() {
                    self.merge_degenredundant()?;
                    wasmerge = true;
                }
                while let Some(m) = self.facet_mergeset.pop() {
                    let (f1, f2) = (&self.facets[m.facet1], &self.facets[m.facet2]);
                    if f1.visible || f2.visible {
                        continue;
                    }
                    // MERGEindependent
                    if m.ty == MergeType::Coplanar
                        && ((!f1.tested && f1.newfacet) || (!f2.tested && f2.newfacet))
                    {
                        continue;
                    }
                    self.merge_nonconvex(m.facet1, m.facet2, m.ty)?;
                    self.merge_degenredundant()?;
                    wasmerge = true;
                }
                self.getmergeset()?;
            }
            if self.vertexneighbors && (wasmerge || othermerge) {
                wasmerge = false;
                othermerge = false;
                if self.reducevertices()? {
                    self.getmergeset()?;
                    continue;
                }
            }
            break;
        }
        if wasmerge || othermerge {
            for f in self.facetsfrom(self.newfacet_list) {
                self.facets[f].newmerge = false;
            }
        }
        Some(())
    }

    /// `qh_findbestneighbor`, `qh_findbest_test`: the neighbour `f` would
    /// stand out of least, with the distances `(dist, mindist, maxdist)`.
    fn findbestneighbor(&mut self, f: usize) -> Option<(usize, f64, f64, f64)> {
        let size = self.facets[f].vertices.len();
        let center = (size > 2 * DIM + 20).then(|| self.centrum(f));
        let mut best = (NONE, f64::MAX, 0.0, 0.0);
        let test = |q: &Self, best: &mut (usize, f64, f64, f64), nb: usize| {
            if q.facets[f].flipped
                && q.facets[nb].flipped
                && best.0 != NONE
                && !q.facets[best.0].flipped
            {
                return;
            }
            let (dist, mindist, maxdist) = match center {
                Some(c) => {
                    let dist = q.distplane(c, nb) * DIM as f64;
                    if dist < 0.0 {
                        (-dist, dist, 0.0)
                    } else {
                        (dist, 0.0, dist)
                    }
                }
                None => q.getdistance(f, nb),
            };
            if dist < best.1 {
                *best = (nb, dist, mindist, maxdist);
            }
        };
        if size > DIM + 15 {
            for &r in &self.facets[f].ridges {
                if self.ridges[r].nonconvex {
                    test(self, &mut best, self.otherfacet(r, f));
                }
            }
        }
        if best.0 == NONE {
            for &nb in &self.facets[f].neighbors {
                test(self, &mut best, nb);
            }
        }
        if best.0 == NONE {
            return None;
        }
        if center.is_some() {
            let (_, mindist, maxdist) = self.getdistance(f, best.0);
            best.2 = mindist;
            best.3 = maxdist;
        }
        Some(best)
    }

    /// `qh_merge_nonconvex`.
    fn merge_nonconvex(&mut self, facet1: usize, facet2: usize, ty: MergeType) -> Option<()> {
        let (facet1, facet2) = if self.facets[facet1].newfacet {
            (facet1, facet2)
        } else {
            (facet2, facet1)
        };
        let a = self.findbestneighbor(facet1)?;
        let b = self.findbestneighbor(facet2)?;
        let (merging, best) = if a.1 < b.1 { (facet1, a) } else { (facet2, b) };
        self.mergefacet(merging, best.0, ty, Some((best.2, best.3)), false)
    }

    /// `qh_merge_degenredundant`: facets whose vertices are another's, or
    /// with fewer than three neighbours, merged; how many.
    fn merge_degenredundant(&mut self) -> Option<usize> {
        let mut nummerges = 0;
        while let Some(m) = self.degen_mergeset.pop() {
            let f1 = m.facet1;
            if self.facets[f1].visible {
                continue;
            }
            self.facets[f1].degenerate = false;
            self.facets[f1].redundant = false;
            if m.ty == MergeType::Redundant {
                let f3 = self.getreplacement(m.facet2);
                if f3 == NONE {
                    return None;
                }
                if f1 == f3 {
                    continue;
                }
                self.mergefacet(f1, f3, m.ty, None, false)?;
                nummerges += 1;
            } else {
                let size = self.facets[f1].neighbors.len();
                if size == 0 {
                    self.willdelete(f1, NONE)?;
                    for i in 0..self.facets[f1].vertices.len() {
                        let v = self.facets[f1].vertices[i];
                        setdel(&mut self.verts[v].neighbors, f1);
                        if self.verts[v].neighbors.is_empty() {
                            self.verts[v].deleted = true;
                            self.del_vertices.push(v);
                        }
                    }
                    nummerges += 1;
                } else if size < DIM {
                    let best = self.findbestneighbor(f1)?;
                    self.mergefacet(f1, best.0, m.ty, Some((best.2, best.3)), false)?;
                    nummerges += 1;
                }
            }
        }
        Some(nummerges)
    }

    /// `qh_mark_dupridges(newfacet_list, qh_ALL)`.
    fn mark_dupridges(&mut self) -> Option<()> {
        let new = self.facetsfrom(self.newfacet_list);
        for &f in &new {
            self.facets[f].mergeridge2 = false;
            self.facets[f].mergeridge = false;
        }
        let mut nummerge = 0;
        for &f in &new {
            if !self.facets[f].dupridge {
                continue;
            }
            for nb in self.facets[f].neighbors.clone() {
                if nb == MERGE_RIDGE {
                    self.facets[f].mergeridge = true;
                    continue;
                }
                if self.facets[nb].dupridge {
                    let lost = !self.facets[nb].neighbors.contains(&f);
                    if lost || self.facets[f].vertices == self.facets[nb].vertices {
                        self.appendmergeset(f, nb, MergeType::DupRidge, 0.0)?;
                        self.facets[f].mergeridge2 = true;
                        self.facets[f].mergeridge = true;
                        nummerge += 1;
                        if !lost {
                            break;
                        }
                    }
                }
            }
        }
        if nummerge == 0 {
            return Some(());
        }
        for &f in &new {
            if self.facets[f].mergeridge && !self.facets[f].mergeridge2 {
                self.makeridges(f);
            }
        }
        for i in 0..self.facet_mergeset.len() {
            let m = self.facet_mergeset[i];
            if m.ty == MergeType::DupRidge {
                if self.facets[m.facet2].mergeridge2
                    && self.facets[m.facet2].neighbors.contains(&m.facet1)
                {
                    return None;
                }
                self.facets[m.facet2].neighbors.push(m.facet1);
                self.makeridges(m.facet1);
            }
        }
        Some(())
    }

    /// `qh_makeridges`: a simplicial facet given its ridges, to take merges.
    fn makeridges(&mut self, f: usize) {
        if !self.facets[f].simplicial {
            return;
        }
        self.facets[f].simplicial = false;
        let neighbors = self.facets[f].neighbors.clone();
        let mergeridge = neighbors.contains(&MERGE_RIDGE);
        for &nb in &neighbors {
            if nb != MERGE_RIDGE {
                self.facets[nb].seen = false;
            }
        }
        for r in self.facets[f].ridges.clone() {
            let o = self.otherfacet(r, f);
            self.facets[o].seen = true;
        }
        for (i, &nb) in neighbors.iter().enumerate() {
            if nb == MERGE_RIDGE || self.facets[nb].seen {
                continue;
            }
            let toporient = self.facets[f].toporient ^ (i & 1 == 1);
            let simplicial = self.facets[nb].simplicial;
            self.ridges.push(Ridge {
                vertices: without_nth(&self.facets[f].vertices, i),
                top: if toporient { f } else { nb },
                bottom: if toporient { nb } else { f },
                nonconvex: false,
                tested: self.facets[f].tested && !mergeridge,
                simplicialtop: toporient || simplicial,
                simplicialbot: !toporient || simplicial,
            });
            let r = self.ridges.len() - 1;
            self.addridge(f, r);
            self.addridge(nb, r);
        }
        while setdel(&mut self.facets[f].neighbors, MERGE_RIDGE) {}
    }

    /// `qh_mergecycle_all`: the new facets on a coplanar horizon merged
    /// into it, all of one horizon facet at once.
    fn mergecycle_all(&mut self, wasmerge: &mut bool) -> Option<()> {
        let mut cycles = 0;
        let mut facet = self.newfacet_list;
        while facet != NONE && self.facets[facet].next != NONE {
            let mut nextfacet = self.facets[facet].next;
            if self.facets[facet].normal.is_some() {
                facet = nextfacet;
                continue;
            }
            if !self.facets[facet].mergehorizon {
                return None;
            }
            let horizon = self.facets[facet].neighbors[0];
            if self.facets[facet].f == facet {
                for i in 1..self.facets[facet].vertices.len() {
                    let v = self.facets[facet].vertices[i];
                    self.verts[v].delridge = true;
                }
                self.facets[horizon].f = NONE;
                self.mergefacet(facet, horizon, MergeType::CoplanarHorizon, None, true)?;
            } else {
                let mut facets = 0;
                let mut prev = facet;
                let mut same = self.facets[facet].f;
                while same != NONE {
                    let nextsame = self.facets[same].f;
                    if self.facets[same].cycledone || self.facets[same].visible {
                        return None;
                    }
                    self.facets[same].cycledone = true;
                    if self.facets[same].normal.is_some() {
                        self.facets[prev].f = nextsame;
                        self.facets[same].f = NONE;
                    } else {
                        prev = same;
                        facets += 1;
                    }
                    same = if same == facet { NONE } else { nextsame };
                }
                while nextfacet != NONE && self.facets[nextfacet].cycledone {
                    nextfacet = self.facets[nextfacet].next;
                }
                self.facets[horizon].f = NONE;
                self.mergecycle(facet, horizon)?;
                self.facets[horizon].nummerge = (self.facets[horizon].nummerge + facets).min(511);
            }
            cycles += 1;
            facet = nextfacet;
        }
        if cycles > 0 {
            for f in self.facetsfrom(self.newfacet_list) {
                if self.facets[f].coplanarhorizon {
                    self.test_redundant_neighbors(f)?;
                    self.facets[f].coplanarhorizon = false;
                }
            }
            self.merge_degenredundant()?;
            *wasmerge = true;
        }
        Some(())
    }

    /// `FORALLsame_cycle_`.
    fn samecycle(&self, samecycle: usize) -> Vec<usize> {
        let mut out = Vec::new();
        let mut same = self.facets[samecycle].f;
        while same != NONE {
            out.push(same);
            same = if same == samecycle {
                NONE
            } else {
                self.facets[same].f
            };
        }
        out
    }

    /// `qh_mergecycle`.
    fn mergecycle(&mut self, samecycle: usize, newfacet: usize) -> Option<()> {
        self.totmerge += 1;
        self.make_vertexneighbors();
        let apex = self.facets[samecycle].vertices[0];
        self.makeridges(newfacet);
        let cycle = self.samecycle(samecycle);
        self.mergecycle_neighbors(&cycle, newfacet)?;
        self.mergecycle_ridges(&cycle, newfacet)?;
        self.mergecycle_vneighbors(&cycle, apex, newfacet);
        if self.facets[newfacet].vertices.first() != Some(&apex) {
            self.facets[newfacet].vertices.insert(0, apex);
        }
        if !self.facets[newfacet].newfacet {
            let v = self.facets[newfacet].vertices.clone();
            self.newvertices(&v);
        }
        // qh_mergecycle_facets
        self.removefacet(newfacet);
        self.appendfacet(newfacet);
        self.facets[newfacet].newfacet = true;
        self.facets[newfacet].simplicial = false;
        self.facets[newfacet].newmerge = true;
        for same in cycle {
            self.willdelete(same, newfacet)?;
        }
        if self.facets[newfacet].vertices.len() <= DIM + 5 {
            self.facets[newfacet].center = None;
        }
        Some(())
    }

    fn mergecycle_neighbors(&mut self, cycle: &[usize], newfacet: usize) -> Option<()> {
        self.visit_id += 1;
        let samevisitid = self.visit_id;
        for &same in cycle {
            if self.facets[same].visitid == samevisitid || self.facets[same].visible {
                return None;
            }
            self.facets[same].visitid = samevisitid;
        }
        self.visit_id += 1;
        let visitid = self.visit_id;
        self.facets[newfacet].visitid = visitid;
        let mut nbs = std::mem::take(&mut self.facets[newfacet].neighbors);
        nbs.retain(|&nb| self.facets[nb].visitid != samevisitid);
        for &nb in &nbs {
            self.facets[nb].visitid = visitid;
        }
        self.facets[newfacet].neighbors = nbs;
        for &same in cycle {
            for nb in self.facets[same].neighbors.clone() {
                if self.facets[nb].visitid == samevisitid {
                    continue;
                }
                let first = self.facets[nb].visitid != visitid;
                if self.facets[nb].simplicial {
                    if first {
                        self.facets[newfacet].neighbors.push(nb);
                        setreplace(&mut self.facets[nb].neighbors, same, newfacet)?;
                        self.facets[nb].visitid = visitid;
                        for &r in &self.facets[nb].ridges {
                            let r = &mut self.ridges[r];
                            if r.top == same {
                                r.top = newfacet;
                                break;
                            } else if r.bottom == same {
                                r.bottom = newfacet;
                                break;
                            }
                        }
                    } else {
                        self.makeridges(nb);
                        setdel(&mut self.facets[nb].neighbors, same);
                    }
                } else {
                    setdel(&mut self.facets[nb].neighbors, same);
                    if first {
                        self.facets[nb].neighbors.push(newfacet);
                        self.facets[newfacet].neighbors.push(nb);
                        self.facets[nb].visitid = visitid;
                    }
                }
            }
        }
        Some(())
    }

    fn mergecycle_ridges(&mut self, cycle: &[usize], newfacet: usize) -> Option<()> {
        let samevisitid = self.visit_id - 1;
        let mut kept = std::mem::take(&mut self.facets[newfacet].ridges);
        kept.retain(|&r| self.facets[self.otherfacet(r, newfacet)].visitid != samevisitid);
        self.facets[newfacet].ridges = kept;
        for &same in cycle {
            for r in std::mem::take(&mut self.facets[same].ridges) {
                let ridge = &mut self.ridges[r];
                let nb;
                if ridge.top == same {
                    ridge.top = newfacet;
                    nb = ridge.bottom;
                } else if ridge.bottom == same {
                    ridge.bottom = newfacet;
                    nb = ridge.top;
                } else if ridge.top == newfacet || ridge.bottom == newfacet {
                    self.addridge(newfacet, r);
                    continue;
                } else {
                    return None;
                }
                if nb == newfacet {
                    continue;
                }
                if self.facets[nb].visitid == samevisitid {
                    setdel(&mut self.facets[nb].ridges, r);
                } else {
                    self.addridge(newfacet, r);
                }
            }
            if !self.facets[same].simplicial {
                continue;
            }
            for (i, nb) in self.facets[same].neighbors.clone().into_iter().enumerate() {
                if self.facets[nb].visitid != samevisitid && self.facets[nb].simplicial {
                    let toporient = self.facets[same].toporient ^ (i & 1 == 1);
                    self.ridges.push(Ridge {
                        vertices: without_nth(&self.facets[same].vertices, i),
                        top: if toporient { newfacet } else { nb },
                        bottom: if toporient { nb } else { newfacet },
                        nonconvex: false,
                        tested: false,
                        simplicialtop: !toporient,
                        simplicialbot: toporient,
                    });
                    let r = self.ridges.len() - 1;
                    self.addridge(newfacet, r);
                    self.addridge(nb, r);
                }
            }
        }
        Some(())
    }

    fn mergecycle_vneighbors(&mut self, cycle: &[usize], apex: usize, newfacet: usize) {
        let mergeid = self.visit_id - 1;
        self.facets[newfacet].visitid = mergeid;
        // qh_basevertices, then the apex
        self.vertex_visit += 1;
        self.verts[apex].visitid = self.vertex_visit;
        let mut vertices = Vec::new();
        for &same in cycle {
            if self.facets[same].mergeridge {
                continue;
            }
            for &v in &self.facets[same].vertices {
                if self.verts[v].visitid != self.vertex_visit {
                    self.verts[v].visitid = self.vertex_visit;
                    self.verts[v].seen = false;
                    vertices.push(v);
                }
            }
        }
        vertices.push(apex);
        for v in vertices {
            let facets = &self.facets;
            let vert = &mut self.verts[v];
            vert.delridge = true;
            vert.neighbors.retain(|&nb| facets[nb].visitid != mergeid);
            vert.neighbors.push(newfacet);
            if vert.neighbors.len() < 2 {
                vert.deleted = true;
                setdelsorted(&mut self.facets[newfacet].vertices, v);
                self.del_vertices.push(v);
            }
        }
    }

    /// The merges of `facet_mergeset` that a pass leaves for the next are
    /// put back after those it made.
    fn put_back(&mut self, others: Vec<Merge>, keep: impl Fn(&Self, &Merge) -> bool) {
        for m in others {
            if keep(self, &m) {
                self.facet_mergeset.push(m);
            }
        }
    }

    /// `qh_forcedmerges`: the facets of ridges shared by more than two.
    fn forcedmerges(&mut self, wasmerge: &mut bool) -> Option<()> {
        let others = std::mem::take(&mut self.facet_mergeset);
        let (mut merged_any, mut wasdupridge) = (false, false);
        let close = 50.0 * (self.onemerge + self.distround);
        for &m in &others {
            if m.ty != MergeType::DupRidge {
                continue;
            }
            wasdupridge = true;
            let facet1 = self.getreplacement(m.facet1);
            let facet2 = self.getreplacement(m.facet2);
            if facet1 == facet2 {
                continue;
            }
            if facet1 == NONE || facet2 == NONE || !self.facets[facet2].neighbors.contains(&facet1)
            {
                return None;
            }
            let a = self.getdistance(facet1, facet2);
            let b = self.getdistance(facet2, facet1);
            self.check_dupridge(facet1, fmin(a.0, b.0))?;
            let (flip1, flip2) = (self.facets[facet1].flipped, self.facets[facet2].flipped);
            let second = if a.0 < b.0 {
                flip2 && !flip1 && b.0 < close
            } else {
                !(flip1 && !flip2 && a.0 < close)
            };
            let (merging, merged, d) = if second {
                (facet2, facet1, b)
            } else {
                (facet1, facet2, a)
            };
            self.mergefacet(merging, merged, m.ty, Some((d.1, d.2)), false)?;
            self.merge_degenredundant()?;
            merged_any = true;
        }
        self.put_back(others, |_, m| m.ty != MergeType::DupRidge);
        if wasdupridge {
            for f in self.facetsfrom(self.newfacet_list) {
                if self.facets[f].dupridge {
                    self.facets[f].dupridge = false;
                    self.facets[f].mergeridge = false;
                    self.facets[f].mergeridge2 = false;
                    if self.facets[f].neighbors.len() < DIM {
                        self.appendmergeset(f, f, MergeType::Degen, 0.0)?;
                    }
                }
            }
            self.merge_degenredundant()?;
        }
        if merged_any {
            *wasmerge = true;
        }
        Some(())
    }

    /// `qh_check_dupridge`: a merge too wide to make is qhull's failure.
    fn check_dupridge(&self, facet1: usize, mergedist: f64) -> Option<()> {
        let outerplane = fmax(self.max_outside, self.distround) + self.distround;
        let innerplane = self.min_vertex - self.distround;
        let mut prevdist = fmax(outerplane, innerplane);
        prevdist = fmax(prevdist, self.onemerge + self.distround);
        prevdist = fmax(prevdist, self.minoutside + self.distround);
        let _ = facet1;
        (mergedist / prevdist <= 100.0).then_some(())
    }

    /// `qh_flippedmerges`.
    fn flippedmerges(&mut self, wasmerge: &mut bool) -> Option<()> {
        for f in self.facetsfrom(self.newfacet_list) {
            if self.facets[f].flipped && !self.facets[f].visible {
                self.appendmergeset(f, f, MergeType::Flip, 0.0)?;
            }
        }
        let others = std::mem::take(&mut self.facet_mergeset);
        let mut merged_any = false;
        for &m in &others {
            if m.ty != MergeType::Flip || self.facets[m.facet1].visible {
                continue;
            }
            let best = self.findbestneighbor(m.facet1)?;
            self.mergefacet(m.facet1, best.0, m.ty, Some((best.2, best.3)), false)?;
            merged_any = true;
        }
        self.put_back(others, |q, m| {
            !q.facets[m.facet1].visible && !q.facets[m.facet2].visible
        });
        self.merge_degenredundant()?;
        if merged_any {
            *wasmerge = true;
        }
        Some(())
    }

    /// `qh_mergefacet`: `f1` into `f2`, which keeps its plane.
    fn mergefacet(
        &mut self,
        f1: usize,
        f2: usize,
        ty: MergeType,
        dists: Option<(f64, f64)>,
        mergeapex: bool,
    ) -> Option<()> {
        if self.facets[f2].tricoplanar {
            return None;
        }
        self.totmerge += 1;
        if let Some((mindist, maxdist)) = dists {
            let wide = fmax(
                fmax(100.0 * self.onemerge, self.facets[f1].maxoutside),
                self.facets[f2].maxoutside,
            );
            if maxdist > wide || -mindist > wide {
                return None;
            }
        }
        if f1 == f2 || self.facets[f1].visible || self.facets[f2].visible {
            return None;
        }
        if self.num_facets <= self.num_visible + DIM + 1 {
            return None;
        }
        self.make_vertexneighbors();
        self.makeridges(f1);
        self.makeridges(f2);
        if let Some((mindist, maxdist)) = dists {
            self.max_outside = fmax(self.max_outside, maxdist);
            self.min_vertex = fmin(self.min_vertex, mindist);
            let fc = &mut self.facets[f2];
            fc.maxoutside = fmax(fc.maxoutside, maxdist);
            if maxdist > self.widefacet || mindist < -self.widefacet {
                fc.keepcentrum = true;
            }
        }
        self.facets[f2].nummerge =
            (self.facets[f1].nummerge + self.facets[f2].nummerge + 1).min(511);
        self.facets[f2].newmerge = true;
        self.facets[f2].dupridge = false;
        self.updatetested(f1, f2);
        if self.facets[f1].vertices.len() == DIM {
            self.mergesimplex(f1, f2, mergeapex)?;
        } else {
            let before = self.facets[f2].vertices.clone();
            self.mergeneighbors(f1, f2)?;
            self.mergevertices(f1, f2);
            self.mergeridges(f1, f2);
            // qh_mergevertex_neighbors
            for v in self.facets[f1].vertices.clone() {
                if before.contains(&v) {
                    self.dropneighbor(v, f1, f2);
                } else {
                    setreplace(&mut self.verts[v].neighbors, f1, f2)?;
                }
            }
            if !self.facets[f2].newfacet {
                let v = self.facets[f2].vertices.clone();
                self.newvertices(&v);
            }
        }
        self.removefacet(f2);
        self.appendfacet(f2);
        self.facets[f2].newfacet = true;
        self.facets[f2].tested = false;
        if ty != MergeType::CoplanarHorizon {
            self.test_redundant_neighbors(f2)?;
            self.test_degen_neighbors(f1)?;
            self.degen_redundant_facet(f2)?;
        }
        self.willdelete(f1, f2)
    }

    /// `f1` off a vertex's facets; `qh_mergevertex_del` where only one is
    /// left.
    fn dropneighbor(&mut self, v: usize, f1: usize, f2: usize) {
        setdel(&mut self.verts[v].neighbors, f1);
        if self.verts[v].neighbors.len() < 2 {
            setdelsorted(&mut self.facets[f2].vertices, v);
            self.verts[v].deleted = true;
            self.del_vertices.push(v);
        }
    }

    /// `qh_updatetested`.
    fn updatetested(&mut self, f1: usize, f2: usize) {
        self.facets[f2].tested = false;
        for &r in &self.facets[f1].ridges {
            self.ridges[r].tested = false;
        }
        if self.facets[f2].center.is_none() {
            return;
        }
        let size = self.facets[f2].vertices.len();
        if !self.facets[f2].keepcentrum {
            if size > DIM + 5 {
                self.facets[f2].keepcentrum = true;
            }
        } else if size == DIM {
            self.facets[f2].keepcentrum = false;
        }
        if !self.facets[f2].keepcentrum {
            self.facets[f2].center = None;
            for &r in &self.facets[f2].ridges {
                self.ridges[r].tested = false;
            }
        }
    }

    /// The end of a merged facet's ridge with `o`, a neighbour of both
    /// (`qh_mergeneighbors`, `qh_mergesimplex`): `f1` leaves its neighbours,
    /// which keep their first.
    fn dropshared(&mut self, o: usize, f1: usize, f2: usize) -> Option<()> {
        self.makeridges(o);
        if self.facets[o].neighbors.first() == Some(&f1) {
            setdel(&mut self.facets[o].neighbors, f2);
            setreplace(&mut self.facets[o].neighbors, f1, f2)
        } else {
            setdel(&mut self.facets[o].neighbors, f1);
            Some(())
        }
    }

    /// `qh_mergeneighbors`.
    fn mergeneighbors(&mut self, f1: usize, f2: usize) -> Option<()> {
        self.visit_id += 1;
        for i in 0..self.facets[f2].neighbors.len() {
            let nb = self.facets[f2].neighbors[i];
            self.facets[nb].visitid = self.visit_id;
        }
        for nb in self.facets[f1].neighbors.clone() {
            if self.facets[nb].visitid == self.visit_id {
                self.dropshared(nb, f1, f2)?;
            } else if nb != f2 {
                self.facets[f2].neighbors.push(nb);
                setreplace(&mut self.facets[nb].neighbors, f1, f2)?;
            }
        }
        setdel(&mut self.facets[f1].neighbors, f2);
        setdel(&mut self.facets[f2].neighbors, f1);
        Some(())
    }

    /// `qh_mergevertices`: the union, by decreasing id.
    fn mergevertices(&mut self, f1: usize, f2: usize) {
        let (a, b) = (&self.facets[f1].vertices, &self.facets[f2].vertices);
        let mut merged = Vec::with_capacity(a.len() + b.len());
        let mut j = 0;
        for &v in a {
            while j < b.len() && b[j] > v {
                merged.push(b[j]);
                j += 1;
            }
            if j < b.len() && b[j] == v {
                j += 1;
            }
            merged.push(v);
        }
        merged.extend_from_slice(&b[j..]);
        self.facets[f2].vertices = merged;
    }

    /// `qh_mergeridges`.
    fn mergeridges(&mut self, f1: usize, f2: usize) {
        let mut i = 0;
        while i < self.facets[f2].ridges.len() {
            let r = self.facets[f2].ridges[i];
            if self.ridges[r].top == f1 || self.ridges[r].bottom == f1 {
                self.delridge_merge(r);
            } else {
                i += 1;
            }
        }
        for r in self.facets[f1].ridges.clone() {
            self.moveridge(r, f1, f2);
            self.addridge(f2, r);
        }
    }

    /// A ridge of `f1` made `f2`'s, no longer of a simplicial facet.
    fn moveridge(&mut self, r: usize, f1: usize, f2: usize) {
        let ridge = &mut self.ridges[r];
        if ridge.top == f1 {
            ridge.top = f2;
            ridge.simplicialtop = false;
        } else {
            ridge.bottom = f2;
            ridge.simplicialbot = false;
        }
    }

    /// `qh_delridge_merge`: a ridge between merged facets deleted.
    fn delridge_merge(&mut self, r: usize) {
        if self.ridges[r].nonconvex {
            self.copynonconvex(r);
        }
        for &v in &self.ridges[r].vertices {
            self.verts[v].delridge = true;
        }
        let mut i = 0;
        while i < self.vertex_mergeset.len() {
            let m = self.vertex_mergeset[i];
            if m.ridge1 == r || m.ridge2 == r {
                self.vertex_mergeset.swap_remove(i);
            } else {
                i += 1;
            }
        }
        let (top, bottom) = (self.ridges[r].top, self.ridges[r].bottom);
        setdel(&mut self.facets[top].ridges, r);
        setdel(&mut self.facets[bottom].ridges, r);
    }

    /// `qh_copynonconvex`.
    fn copynonconvex(&mut self, at: usize) {
        let (f, other) = (self.ridges[at].top, self.ridges[at].bottom);
        self.ridges[at].nonconvex = false;
        for &r in &self.facets[f].ridges {
            if r != at && (self.ridges[r].top == other || self.ridges[r].bottom == other) {
                self.ridges[r].nonconvex = true;
                break;
            }
        }
    }

    /// `qh_mergesimplex`: a facet of three vertices into `f2`, its vertex
    /// off the ridge between them (or the apex) added.
    fn mergesimplex(&mut self, f1: usize, f2: usize, mergeapex: bool) -> Option<()> {
        let vertices = self.facets[f1].vertices.clone();
        let opposite;
        let mut isnew = false;
        if mergeapex {
            opposite = vertices[0];
            if !self.facets[f2].newfacet {
                let v = self.facets[f2].vertices.clone();
                self.newvertices(&v);
            }
            if self.facets[f2].vertices.first() != Some(&opposite) {
                self.facets[f2].vertices.insert(0, opposite);
                isnew = true;
            }
        } else {
            let shared = self.facets[f1]
                .ridges
                .iter()
                .copied()
                .find(|&r| self.otherfacet(r, f1) == f2);
            let on: Vec<usize> = shared.map_or(Vec::new(), |r| self.ridges[r].vertices.clone());
            for &v in &on {
                self.verts[v].delridge = true;
            }
            opposite = vertices.iter().copied().find(|v| !on.contains(v))?;
            isnew = self.addfacetvertex(f2, opposite);
            if !self.facets[f2].newfacet {
                let v = self.facets[f2].vertices.clone();
                self.newvertices(&v);
            } else {
                self.newvertices(&[opposite]);
            }
        }
        for &v in &vertices {
            if v == opposite && isnew {
                setreplace(&mut self.verts[v].neighbors, f1, f2)?;
            } else {
                self.dropneighbor(v, f1, f2);
            }
        }
        self.visit_id += 1;
        for i in 0..self.facets[f2].neighbors.len() {
            let nb = self.facets[f2].neighbors[i];
            self.facets[nb].visitid = self.visit_id;
        }
        let mut i = 0;
        while i < self.facets[f1].ridges.len() {
            let r = self.facets[f1].ridges[i];
            i += 1;
            let o = self.otherfacet(r, f1);
            if o == f2 {
                self.delridge_merge(r);
                i -= 1;
                setdel(&mut self.facets[f2].neighbors, f1);
            } else if self.facets[o].dupridge && !self.facets[o].neighbors.contains(&f1) {
                return None;
            } else {
                self.addridge(f2, r);
                if self.facets[o].visitid != self.visit_id {
                    self.facets[f2].neighbors.push(o);
                    setreplace(&mut self.facets[o].neighbors, f1, f2)?;
                    self.facets[o].visitid = self.visit_id;
                } else {
                    self.dropshared(o, f1, f2)?;
                }
                self.moveridge(r, f1, f2);
            }
        }
        Some(())
    }

    /// `qh_addfacetvertex`.
    fn addfacetvertex(&mut self, f: usize, v: usize) -> bool {
        let set = &mut self.facets[f].vertices;
        let at = set.iter().position(|&x| x <= v).unwrap_or(set.len());
        if set.get(at) == Some(&v) {
            return false;
        }
        set.insert(at, v);
        true
    }

    /// Whether all of `f`'s vertices are `g`'s.
    fn within(&self, f: usize, g: usize) -> bool {
        self.facets[f]
            .vertices
            .iter()
            .all(|v| self.facets[g].vertices.contains(v))
    }

    /// `qh_degen_redundant_facet`.
    fn degen_redundant_facet(&mut self, f: usize) -> Option<()> {
        if self.facets[f].flipped {
            return Some(());
        }
        for nb in self.facets[f].neighbors.clone() {
            if self.facets[nb].flipped {
                continue;
            }
            if self.facets[nb].visible {
                return None;
            }
            if self.within(f, nb) {
                return self.appendmergeset(f, nb, MergeType::Redundant, 0.0);
            }
        }
        if self.facets[f].neighbors.len() < DIM {
            self.appendmergeset(f, f, MergeType::Degen, 0.0)?;
        }
        Some(())
    }

    /// `qh_test_degen_neighbors`.
    fn test_degen_neighbors(&mut self, f: usize) -> Option<()> {
        for nb in self.facets[f].neighbors.clone() {
            let n = &self.facets[nb];
            if n.visible {
                return None;
            }
            if !(n.degenerate || n.redundant || n.dupridge) && n.neighbors.len() < DIM {
                self.appendmergeset(nb, nb, MergeType::Degen, 0.0)?;
            }
        }
        Some(())
    }

    /// `qh_test_redundant_neighbors`.
    fn test_redundant_neighbors(&mut self, f: usize) -> Option<()> {
        if self.facets[f].neighbors.len() < DIM {
            return self.appendmergeset(f, f, MergeType::Degen, 0.0);
        }
        for nb in self.facets[f].neighbors.clone() {
            let n = &self.facets[nb];
            if n.visible {
                return None;
            }
            if n.degenerate || n.redundant || n.dupridge || (self.facets[f].flipped && !n.flipped) {
                continue;
            }
            if self.within(nb, f) {
                self.appendmergeset(nb, f, MergeType::Redundant, 0.0)?;
            }
        }
        Some(())
    }

    /// `qh_reducevertices`: merged facets rid of vertices that are on none of
    /// their ridges or that only two facets share; whether any merged.
    fn reducevertices(&mut self) -> Option<bool> {
        let mut degenredun = self.merge_degenredundant()? > 0;
        'restart: loop {
            let mut f = self.newfacet_list;
            while f != NONE && self.facets[f].next != NONE {
                if self.facets[f].newmerge && self.remove_extravertices(f) {
                    self.degen_redundant_facet(f)?;
                    if self.merge_degenredundant()? > 0 {
                        degenredun = true;
                        continue 'restart;
                    }
                }
                f = self.facets[f].next;
            }
            let mut f = self.newfacet_list;
            while f != NONE && self.facets[f].next != NONE {
                if self.facets[f].newmerge {
                    self.facets[f].newmerge = false;
                    let mut i = 0;
                    while i < self.facets[f].vertices.len() {
                        let v = self.facets[f].vertices[i];
                        i += 1;
                        if self.verts[v].delridge && self.rename_sharedvertex(v, f)? {
                            if self.merge_degenredundant()? > 0 {
                                degenredun = true;
                                continue 'restart;
                            }
                            i -= 1;
                        }
                    }
                }
                f = self.facets[f].next;
            }
            break;
        }
        for v in self.newvertexlist() {
            if !self.verts[v].deleted {
                self.verts[v].delridge = false;
            }
        }
        Some(degenredun)
    }

    /// `qh_remove_extravertices`.
    fn remove_extravertices(&mut self, f: usize) -> bool {
        if self.facets[f].simplicial {
            return false;
        }
        for i in 0..self.facets[f].vertices.len() {
            let v = self.facets[f].vertices[i];
            self.verts[v].seen = false;
        }
        for &r in &self.facets[f].ridges {
            for &v in &self.ridges[r].vertices {
                self.verts[v].seen = true;
            }
        }
        let extra: Vec<usize> = self.facets[f]
            .vertices
            .iter()
            .copied()
            .filter(|&v| !self.verts[v].seen)
            .collect();
        for &v in &extra {
            setdelsorted(&mut self.facets[f].vertices, v);
            setdel(&mut self.verts[v].neighbors, f);
            if self.verts[v].neighbors.is_empty() {
                self.verts[v].deleted = true;
                self.del_vertices.push(v);
            }
        }
        !extra.is_empty()
    }

    /// `qh_rename_sharedvertex`: a vertex of only two facets renamed to
    /// another that both have, where no ridge would be duplicated.
    fn rename_sharedvertex(&mut self, v: usize, f: usize) -> Option<bool> {
        if self.verts[v].neighbors.len() != 2 {
            return Some(false);
        }
        let mut other = self.verts[v].neighbors[0];
        if other == f {
            other = self.verts[v].neighbors[1];
        }
        self.visit_id += 1;
        self.facets[other].visitid = self.visit_id;
        // qh_vertexridges_facet
        let ridges: Vec<usize> = self.facets[f]
            .ridges
            .iter()
            .copied()
            .filter(|&r| {
                self.facets[self.otherfacet(r, f)].visitid == self.visit_id
                    && self.ridges[r].vertices.contains(&v)
            })
            .collect();
        self.facets[f].visitid = self.visit_id - 1;
        // qh_vertexintersect_new
        let mut vertices: Vec<usize> = self.facets[f]
            .vertices
            .iter()
            .copied()
            .filter(|x| self.facets[other].vertices.contains(x))
            .collect();
        setdel(&mut vertices, v);
        match self.find_newvertex(v, vertices, &ridges) {
            Some(new) => {
                self.renamevertex(v, new, &ridges, Some((f, other)))?;
                Some(true)
            }
            None => Some(false),
        }
    }

    /// `qh_vertexridges(vertex, allneighbors)`.
    fn vertexridges(&mut self, v: usize, allneighbors: bool) -> Vec<usize> {
        self.visit_id += 2;
        let nbs = self.verts[v].neighbors.clone();
        for &nb in &nbs {
            self.facets[nb].visitid = self.visit_id;
        }
        let mut out = Vec::new();
        for (i, &nb) in nbs.iter().enumerate() {
            if i + 1 < nbs.len() || allneighbors {
                for &r in &self.facets[nb].ridges {
                    if self.facets[self.otherfacet(r, nb)].visitid == self.visit_id
                        && self.ridges[r].vertices.contains(&v)
                    {
                        out.push(r);
                    }
                }
                self.facets[nb].visitid = self.visit_id - 1;
            }
        }
        out
    }

    /// `qh_find_newvertex`: of `vertices`, one to stand for `old` in
    /// `ridges` without making a ridge there is already.
    fn find_newvertex(
        &mut self,
        old: usize,
        mut vertices: Vec<usize>,
        ridges: &[usize],
    ) -> Option<usize> {
        for &v in &vertices {
            let n = ridges
                .iter()
                .filter(|&&r| self.ridges[r].vertices.contains(&v))
                .count();
            self.verts[v].visitid = n as u32;
        }
        let mut i = 0;
        while i < vertices.len() {
            if self.verts[vertices[i]].visitid == 0 {
                vertices.swap_remove(i);
            } else {
                i += 1;
            }
        }
        self.vertex_visit = self.vertex_visit.max(ridges.len() as u32);
        vertices.sort_by_key(|&v| self.verts[v].visitid);
        vertices.into_iter().find(|&v| {
            self.vertexridges(v, false).into_iter().all(|r| {
                !ridges.iter().any(|&a| {
                    a != r
                        && setequal_except(
                            &self.ridges[r].vertices,
                            v,
                            &self.ridges[a].vertices,
                            old,
                        )
                })
            })
        })
    }

    /// `qh_renamevertex`.
    fn renamevertex(
        &mut self,
        old: usize,
        new: usize,
        ridges: &[usize],
        facets: Option<(usize, usize)>,
    ) -> Option<()> {
        for &r in ridges {
            if self.renameridgevertex(r, old, new)? {
                let small = |f: usize| {
                    let fc = &self.facets[f];
                    fc.vertices.len() < DIM
                        || (fc.vertices.len() == DIM
                            && !fc.simplicial
                            && fc.vertices.contains(&new))
                };
                if !small(self.ridges[r].top) && !small(self.ridges[r].bottom) {
                    self.maybe_duplicateridge(r);
                }
            }
        }
        match facets {
            None => {
                let mut i = 0;
                while i < self.verts[old].neighbors.len() {
                    let nb = self.verts[old].neighbors[i];
                    i += 1;
                    if self.facets[nb].simplicial {
                        self.degen_redundant_facet(nb)?;
                    } else {
                        self.maydropneighbor(nb)?;
                        setdelsorted(&mut self.facets[nb].vertices, old);
                        if self.remove_extravertices(nb) {
                            i -= 1;
                        }
                        self.degen_redundant_facet(nb)?;
                        self.test_redundant_neighbors(nb)?;
                        self.test_degen_neighbors(nb)?;
                    }
                }
                self.delvertex(old);
            }
            Some((f, other)) => {
                if self.verts[old].neighbors.len() == 2 {
                    for nb in self.verts[old].neighbors.clone() {
                        setdelsorted(&mut self.facets[nb].vertices, old);
                        self.degen_redundant_facet(nb)?;
                    }
                    self.delvertex(old);
                } else {
                    setdelsorted(&mut self.facets[f].vertices, old);
                    setdel(&mut self.verts[old].neighbors, f);
                    if self.remove_extravertices(other) {
                        self.degen_redundant_facet(other)?;
                    }
                }
                self.degen_redundant_facet(f)?;
            }
        }
        Some(())
    }

    fn delvertex(&mut self, v: usize) {
        if !self.verts[v].deleted {
            self.verts[v].deleted = true;
            self.del_vertices.push(v);
        }
    }

    /// `qh_renameridgevertex`: false if the ridge had `new` too, and goes.
    fn renameridgevertex(&mut self, r: usize, old: usize, new: usize) -> Option<bool> {
        let oldnth = self.ridges[r].vertices.iter().position(|&v| v == old)?;
        self.ridges[r].vertices.remove(oldnth);
        let set = &self.ridges[r].vertices;
        let nth = set.iter().position(|&v| v <= new).unwrap_or(set.len());
        if set.get(nth) == Some(&new) {
            self.delridge_merge(r);
            return Some(false);
        }
        let ridge = &mut self.ridges[r];
        ridge.vertices.insert(nth, new);
        ridge.simplicialtop = false;
        ridge.simplicialbot = false;
        if oldnth.abs_diff(nth) % 2 == 1 {
            std::mem::swap(&mut ridge.top, &mut ridge.bottom);
        }
        Some(true)
    }

    /// `qh_maybe_duplicateridge`: a renamed ridge like another of a merged
    /// facet has its closer vertices merged.
    fn maybe_duplicateridge(&mut self, at: usize) {
        for f in [self.ridges[at].top, self.ridges[at].bottom] {
            if self.facets[f].simplicial || self.facets[f].nummerge == 0 {
                continue;
            }
            for &r in &self.facets[f].ridges {
                if r != at && self.ridges[r].vertices == self.ridges[at].vertices {
                    let (distance, vertex2, vertex1) =
                        self.vertex_bestdist2(&self.ridges[r].vertices);
                    self.vertex_mergeset.push(VertexMerge {
                        distance,
                        vertex1,
                        vertex2,
                        ridge1: at,
                        ridge2: r,
                    });
                }
            }
        }
    }

    /// `qh_maydropneighbor`: neighbours without a ridge left dropped.
    fn maydropneighbor(&mut self, f: usize) -> Option<()> {
        self.visit_id += 1;
        for i in 0..self.facets[f].ridges.len() {
            let r = self.facets[f].ridges[i];
            for x in [self.ridges[r].top, self.ridges[r].bottom] {
                self.facets[x].visitid = self.visit_id;
            }
        }
        let mut i = 0;
        while i < self.facets[f].neighbors.len() {
            let nb = self.facets[f].neighbors[i];
            i += 1;
            if self.facets[nb].visible {
                return None;
            }
            if self.facets[nb].visitid != self.visit_id {
                if self.facets[nb].simplicial {
                    return None;
                }
                setdel(&mut self.facets[nb].neighbors, f);
                if self.facets[nb].neighbors.len() < DIM {
                    self.appendmergeset(nb, nb, MergeType::Degen, 0.0)?;
                }
                setdel(&mut self.facets[f].neighbors, nb);
                i -= 1;
            }
        }
        if self.facets[f].neighbors.len() < DIM {
            self.appendmergeset(f, f, MergeType::Degen, 0.0)?;
        }
        Some(())
    }

    /// `qh_all_vertexmerges`: pinched vertices merged until there are none,
    /// and the facets that leaves nonconvex.
    fn all_vertexmerges(&mut self) -> Option<()> {
        while !self.vertex_mergeset.is_empty() {
            // qh_merge_pinchedvertices
            self.make_vertexneighbors();
            self.visible_list = self.facet_tail;
            self.newfacet_list = self.facet_tail;
            self.newvertex_list = self.vertex_tail;
            while let Some(m) = self.next_vertexmerge()? {
                self.rename_adjacentvertex(m.vertex1, m.vertex2)?;
                self.merge_degenredundant()?;
            }
            self.update_vertexneighbors(false);
            self.getmergeset()?;
            self.all_merges(true)?;
            self.partitionvisible()?;
            self.deletevisible();
            self.resetlists(true);
        }
        Some(())
    }

    /// `qh_next_vertexmerge`: the closest pair whose vertices both stand.
    fn next_vertexmerge(&mut self) -> Option<Option<VertexMerge>> {
        let mut i = 0;
        let mut best = NONE;
        let mut bestdist = f64::MAX;
        while i < self.vertex_mergeset.len() {
            let m = self.vertex_mergeset[i];
            if self.verts[m.vertex1].deleted || self.verts[m.vertex2].deleted {
                self.vertex_mergeset.swap_remove(i);
                continue;
            }
            if m.distance < bestdist {
                bestdist = m.distance;
                best = i;
            }
            i += 1;
        }
        if best == NONE {
            return Some(None);
        }
        // qh_WIDEpinched
        if bestdist / self.onemerge > 100.0 {
            return None;
        }
        Some(Some(self.vertex_mergeset.swap_remove(best)))
    }

    /// `qh_rename_adjacentvertex`.
    fn rename_adjacentvertex(&mut self, old: usize, new: usize) -> Option<()> {
        self.totmerge += 1;
        if self.verts[old].deleted || self.verts[new].deleted {
            return Some(());
        }
        if self.verts[old].neighbors.is_empty() || self.verts[new].neighbors.is_empty() {
            return None;
        }
        for nb in self.verts[old].neighbors.clone() {
            if self.facets[nb].simplicial {
                if self.facets[nb].vertices.contains(&new) {
                    self.makeridges(nb);
                } else {
                    self.replacefacetvertex(nb, old, new)?;
                    setunique(&mut self.verts[new].neighbors, nb);
                    let v = self.facets[nb].vertices.clone();
                    self.newvertices(&v);
                }
            }
        }
        let ridges = self.vertexridges(old, true);
        for nb in self.verts[old].neighbors.clone() {
            if !self.facets[nb].simplicial {
                self.addfacetvertex(nb, new);
                setunique(&mut self.verts[new].neighbors, nb);
                let v = self.facets[nb].vertices.clone();
                self.newvertices(&v);
                if self.newfacet_list == self.facet_tail {
                    self.removefacet(nb);
                    self.appendfacet(nb);
                    self.facets[nb].newfacet = true;
                }
            }
        }
        self.renamevertex(old, new, &ridges, None)?;
        if self.verts[old].deleted && !self.verts[old].partitioned {
            let (mut maxdist, mut maxfacet) = (-f64::MAX, NONE);
            for &nb in &self.verts[new].neighbors {
                if !self.facets[nb].visible {
                    let dist = self.distplane(self.pt(old), nb);
                    if dist > maxdist {
                        maxdist = dist;
                        maxfacet = nb;
                    }
                }
            }
            if maxfacet == NONE {
                return None;
            }
            self.partitioncoplanar(self.verts[old].point, maxfacet, None, false)?;
            self.verts[old].partitioned = true;
        }
        Some(())
    }

    /// `qh_replacefacetvertex`.
    fn replacefacetvertex(&mut self, f: usize, old: usize, new: usize) -> Option<()> {
        let fc = &mut self.facets[f];
        let old_i = fc.vertices.iter().position(|&v| v == old)?;
        let mut new_i = fc
            .vertices
            .iter()
            .position(|&v| v < new)
            .unwrap_or(fc.vertices.len());
        if old_i < new_i {
            new_i -= 1;
        }
        if old_i & 1 != new_i & 1 {
            fc.toporient = !fc.toporient;
        }
        fc.vertices.remove(old_i);
        fc.vertices.insert(new_i, new);
        let nb = fc.neighbors.remove(old_i);
        fc.neighbors.insert(new_i, nb);
        Some(())
    }

    /// `qh_triangulate`: merged facets split into triangles from their first
    /// vertex, at the end of the facet list.
    fn triangulate(&mut self) -> Option<()> {
        self.visit_id += 1;
        self.newvertex_list = self.vertex_tail;
        let mut first = NONE;
        let mut first_vertex = NONE;
        let mut f = self.facet_list;
        while f != NONE && self.facets[f].next != NONE {
            let next = self.facets[f].next;
            if !self.facets[f].visible && !self.facets[f].simplicial {
                if first == NONE {
                    first = f;
                }
                self.triangulate_facet(f, &mut first_vertex)?;
            }
            f = next;
        }
        // Null facets, whose first two vertices are the same.
        let mut f = first;
        while f != NONE && self.facets[f].next != NONE {
            let next = self.facets[f].next;
            if !self.facets[f].visible {
                if !self.facets[f].ridges.is_empty() {
                    return None;
                }
                if self.facets[f].vertices[0] == self.facets[f].vertices[1] {
                    let (a, b) = (self.facets[f].neighbors[0], self.facets[f].neighbors[1]);
                    self.triangulate_link(f, a, f, b)?;
                    self.willdelete(f, NONE)?;
                }
            }
            f = next;
        }
        // Mirrored facets, with the same vertices.
        self.visible_list = self.facet_tail;
        while let Some(m) = self.degen_mergeset.pop() {
            if m.ty == MergeType::Mirror {
                self.triangulate_mirror(m.facet1, m.facet2)?;
            }
        }
        self.freemergesets()?;
        self.newvertex_list = first_vertex;
        self.visible_list = NONE;
        self.update_vertexneighbors(false);
        self.resetlists(false);
        self.triangulate_owners(first)
    }

    /// The end of `qh_triangulate`: which triangle stands for the facet it
    /// came of, and that facet deleted.
    fn triangulate_owners(&mut self, first: usize) -> Option<()> {
        for f in self.facetsfrom(first) {
            if !self.facets[f].tricoplanar || self.facets[f].visible {
                continue;
            }
            let origin = |nb: usize| {
                if self.facets[nb].tricoplanar {
                    self.facets[nb].f
                } else {
                    nb
                }
            };
            let nbs = &self.facets[f].neighbors;
            if nbs[1..].iter().any(|&nb| origin(nb) == origin(nbs[0])) {
                self.facets[f].degenerate = true;
            }
        }
        let (mut owner, mut visible) = (NONE, NONE);
        let mut f = first;
        while f != NONE && self.facets[f].next != NONE {
            let mut next = self.facets[f].next;
            if self.facets[f].visible {
                if self.facets[f].tricoplanar {
                    self.removefacet(f);
                } else {
                    if visible != NONE && owner == NONE {
                        self.removefacet(visible);
                    }
                    visible = f;
                    owner = NONE;
                }
            } else if self.facets[f].tricoplanar {
                if visible == NONE || self.facets[f].f != visible {
                    return None;
                }
                if owner != NONE {
                    self.facets[f].f = owner;
                } else if !self.facets[f].degenerate {
                    owner = f;
                    next = self.facets[visible].next;
                    self.facets[f].keepcentrum = true;
                    self.removefacet(visible);
                }
            }
            self.facets[f].degenerate = false;
            f = next;
        }
        if visible != NONE && owner == NONE {
            self.removefacet(visible);
        }
        Some(())
    }

    /// `qh_triangulate_facet`.
    fn triangulate_facet(&mut self, f: usize, first_vertex: &mut usize) -> Option<()> {
        self.first_newfacet = self.facets.len();
        for i in 0..self.facets[f].neighbors.len() {
            let nb = self.facets[f].neighbors[i];
            self.facets[nb].seen = false;
            self.facets[nb].coplanarhorizon = false;
        }
        self.visible_list = self.facet_tail;
        self.newfacet_list = self.facet_tail;
        self.facets[f].visitid = self.visit_id;
        let apex = self.facets[f].vertices[0];
        self.makenew_nonsimplicial(f, apex)?;
        self.willdelete(f, NONE)?;
        let (normal, center, offset, maxoutside) = {
            let fc = &self.facets[f];
            (fc.normal, fc.center, fc.offset, fc.maxoutside)
        };
        for n in self.facetsfrom(self.newfacet_list) {
            let fc = &mut self.facets[n];
            fc.tricoplanar = true;
            fc.f = f;
            fc.degenerate = false;
            fc.keepcentrum = false;
            fc.normal = normal;
            fc.center = center;
            fc.offset = offset;
            fc.maxoutside = maxoutside;
        }
        self.matchnewfacets()?;
        if *first_vertex == NONE {
            *first_vertex = self.newvertex_list;
        }
        self.newvertex_list = NONE;
        self.visible_list = NONE;
        self.update_vertexneighbors(false);
        self.resetlists(false);
        Some(())
    }

    /// `qh_triangulate_link`: `a` and `b` neighbours in place of `olda` and
    /// `oldb`; if they were already, they mirror each other.
    fn triangulate_link(&mut self, olda: usize, a: usize, oldb: usize, b: usize) -> Option<()> {
        let mirrored = self.facets[a].neighbors.contains(&b);
        if mirrored != self.facets[b].neighbors.contains(&a) {
            return None;
        }
        if mirrored
            && !(self.facets[a].redundant && self.facets[b].redundant && self.hasmirror(a, b))
        {
            self.appendmergeset(a, b, MergeType::Mirror, 0.0)?;
        }
        setreplace(&mut self.facets[b].neighbors, oldb, a)?;
        setreplace(&mut self.facets[a].neighbors, olda, b)
    }

    /// `qh_hasmerge(degen_mergeset, MRGmirror, ...)`.
    fn hasmirror(&self, a: usize, b: usize) -> bool {
        self.degen_mergeset.iter().any(|m| {
            m.ty == MergeType::Mirror
                && ((m.facet1, m.facet2) == (a, b) || (m.facet1, m.facet2) == (b, a))
        })
    }

    /// `qh_triangulate_mirror`.
    fn triangulate_mirror(&mut self, a: usize, b: usize) -> Option<()> {
        for i in 0..self.facets[a].neighbors.len() {
            let (na, nb) = (self.facets[a].neighbors[i], self.facets[b].neighbors[i]);
            if na == b && nb == a {
                continue;
            }
            if self.facets[na].redundant && self.facets[nb].redundant && self.hasmirror(na, nb) {
                continue;
            }
            if self.facets[na].visible && self.facets[nb].visible {
                continue;
            }
            self.triangulate_link(a, na, b, nb)?;
        }
        self.willdelete(a, NONE)?;
        self.willdelete(b, NONE)
    }
}
