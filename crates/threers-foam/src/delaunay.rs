//! 3D Delaunay tetrahedralisation by incremental insertion (Bowyer–Watson).
//!
//! Points are snapped to an integer grid of ±2²⁰ over their bounding cube so
//! the predicates in [`crate::predicates`] are exact; the snapped positions
//! are the ones the triangulation describes, and [`Delaunay::points`] returns
//! them. Points that land on the same grid node are merged
//! ([`Delaunay::remap`] says into which).
//!
//! Insertion runs in a biased randomised order (BRIO: rounds of doubling size,
//! each sorted along a Morton curve) and locates each point by walking from
//! the last tetrahedron created. All points sit inside one big
//! super-tetrahedron whose four vertices are indices `n..n+4`; tetrahedra
//! touching them are kept so every point has a complete star, and callers
//! skip them where they need only the real hull.

use crate::predicates::{insphere, orient, P};
use crate::vec::V3;

pub const NONE: u32 = u32::MAX;

/// Half-width of the snapping grid. The super-tetrahedron sits at 2²³.
const GRID: f64 = (1 << 20) as f64;
const SUPER: i64 = 1 << 23;

/// Face `i` of a tetrahedron, wound so that vertex `i` is on its positive
/// side: `orient(face, v[i]) > 0`.
pub const FACES: [[usize; 3]; 4] = [[2, 1, 3], [0, 2, 3], [0, 3, 1], [0, 1, 2]];

#[derive(Clone, Copy, Debug)]
pub struct Tet {
    pub v: [u32; 4],
    /// `n[i]` is across the face opposite `v[i]`.
    pub n: [u32; 4],
}

pub struct Delaunay {
    /// Snapped integer coordinates, real points first, then the four
    /// super-vertices.
    ipts: Vec<P>,
    /// World-space position of each (snapped) point.
    points: Vec<V3>,
    /// Real point count; vertices `>= n` are the super-tetrahedron.
    n: usize,
    pub tets: Vec<Tet>,
    alive: Vec<bool>,
    /// For each input point, the vertex it became (itself unless merged).
    remap: Vec<u32>,
    origin: V3,
    scale: f64,
}

impl Delaunay {
    pub fn new(input: &[V3]) -> Delaunay {
        let n = input.len();
        let (mut lo, mut hi) = (V3::splat(f64::INFINITY), V3::splat(f64::NEG_INFINITY));
        for p in input {
            lo = lo.min(*p);
            hi = hi.max(*p);
        }
        if n == 0 {
            lo = V3::ZERO;
            hi = V3::splat(1.0);
        }
        let origin = (lo + hi) * 0.5;
        let half = ((hi - lo).max_elem() * 0.5).max(1e-12);
        let scale = GRID / half;
        let ipts_real: Vec<P> = input
            .iter()
            .map(|p| {
                let q = (*p - origin) * scale;
                [
                    q.0[0].round() as i64,
                    q.0[1].round() as i64,
                    q.0[2].round() as i64,
                ]
            })
            .collect();

        let mut d = Delaunay {
            ipts: ipts_real,
            points: Vec::new(),
            n,
            tets: Vec::new(),
            alive: Vec::new(),
            remap: (0..n as u32).collect(),
            origin,
            scale,
        };
        let s = SUPER;
        // A regular tetrahedron inscribed in the cube ±2²³: its inradius
        // 2²³/√3 clears the ±2²⁰ grid more than four times over.
        d.ipts
            .extend_from_slice(&[[s, s, s], [s, -s, -s], [-s, s, -s], [-s, -s, s]]);
        d.points = d.ipts.iter().map(|p| d.to_world(*p)).collect();
        let (a, b, c, e) = (n as u32, n as u32 + 1, n as u32 + 2, n as u32 + 3);
        let v = if orient(
            d.ipts[a as usize],
            d.ipts[b as usize],
            d.ipts[c as usize],
            d.ipts[e as usize],
        ) > 0
        {
            [a, b, c, e]
        } else {
            [b, a, c, e]
        };
        d.tets.push(Tet { v, n: [NONE; 4] });
        d.alive.push(true);
        d.build();
        d
    }

    fn to_world(&self, p: P) -> V3 {
        V3([p[0] as f64, p[1] as f64, p[2] as f64]) / self.scale + self.origin
    }

    pub fn num_points(&self) -> usize {
        self.n
    }
    /// Snapped positions of the real points.
    pub fn points(&self) -> &[V3] {
        &self.points[..self.n]
    }
    /// Snapped position of any vertex, super-vertices included.
    pub fn vertex(&self, v: u32) -> V3 {
        self.points[v as usize]
    }
    pub fn is_super(&self, v: u32) -> bool {
        v as usize >= self.n
    }
    pub fn remap(&self) -> &[u32] {
        &self.remap
    }
    pub fn is_alive(&self, t: usize) -> bool {
        self.alive[t]
    }
    /// Live tetrahedra with no super-vertex.
    pub fn real_tets(&self) -> impl Iterator<Item = (usize, &Tet)> {
        self.tets
            .iter()
            .enumerate()
            .filter(move |(i, t)| self.alive[*i] && t.v.iter().all(|&v| (v as usize) < self.n))
    }
    /// Live tetrahedra, super ones included.
    pub fn live_tets(&self) -> impl Iterator<Item = (usize, &Tet)> {
        self.tets
            .iter()
            .enumerate()
            .filter(move |(i, _)| self.alive[*i])
    }

    fn build(&mut self) {
        let order = brio_order(&self.ipts[..self.n]);
        // Merge duplicates: a point equal to one already inserted maps to it.
        let mut seen = std::collections::HashMap::with_capacity(self.n);
        let mut stamp = vec![0u32; 0];
        let mut epoch = 0u32;
        let mut last = 0usize;
        let mut cavity: Vec<usize> = Vec::new();
        let mut boundary: Vec<(usize, usize, u32)> = Vec::new();
        let mut free: Vec<usize> = Vec::new();
        let mut edges: Vec<([u32; 2], usize, usize)> = Vec::new();
        let mut rng = 0x9E37_79B9_7F4A_7C15u64;
        for &pi in &order {
            let p = self.ipts[pi];
            if let Some(&first) = seen.get(&p) {
                self.remap[pi] = first;
                continue;
            }
            seen.insert(p, pi as u32);

            let t0 = self.locate(last, p, &mut rng);
            epoch += 1;
            if stamp.len() < self.tets.len() {
                stamp.resize(self.tets.len(), 0);
            }
            cavity.clear();
            cavity.push(t0);
            stamp[t0] = epoch;
            // Grow the cavity over every tetrahedron whose circumsphere holds p,
            // then over any whose face p is coplanar with (which would otherwise
            // seed a flat tetrahedron).
            loop {
                let mut k = 0;
                while k < cavity.len() {
                    let t = cavity[k];
                    k += 1;
                    for i in 0..4 {
                        let nb = self.tets[t].n[i];
                        if nb == NONE || stamp[nb as usize] == epoch {
                            continue;
                        }
                        let v = self.tets[nb as usize].v.map(|v| self.ipts[v as usize]);
                        if insphere(v[0], v[1], v[2], v[3], p) > 0 {
                            stamp[nb as usize] = epoch;
                            cavity.push(nb as usize);
                        }
                    }
                }
                boundary.clear();
                let mut grew = false;
                for ci in 0..cavity.len() {
                    let t = cavity[ci];
                    for i in 0..4 {
                        let nb = self.tets[t].n[i];
                        if nb != NONE && stamp[nb as usize] == epoch {
                            continue;
                        }
                        let f = FACES[i].map(|j| self.ipts[self.tets[t].v[j] as usize]);
                        if orient(f[0], f[1], f[2], p) <= 0 {
                            assert!(nb != NONE, "point outside the super-tetrahedron");
                            stamp[nb as usize] = epoch;
                            cavity.push(nb as usize);
                            grew = true;
                        } else {
                            boundary.push((t, i, nb));
                        }
                    }
                }
                if !grew {
                    break;
                }
            }

            edges.clear();
            let pv = pi as u32;
            for &(t, i, nb) in &boundary {
                let tv = self.tets[t].v;
                let f = FACES[i].map(|j| tv[j]);
                let nt = match free.pop() {
                    Some(s) => s,
                    None => {
                        self.tets.push(Tet {
                            v: [0; 4],
                            n: [NONE; 4],
                        });
                        self.alive.push(false);
                        stamp.push(0);
                        self.tets.len() - 1
                    }
                };
                self.tets[nt] = Tet {
                    v: [f[0], f[1], f[2], pv],
                    n: [NONE, NONE, NONE, nb],
                };
                self.alive[nt] = true;
                if nb != NONE {
                    let back = &mut self.tets[nb as usize].n;
                    for s in back.iter_mut() {
                        if *s == t as u32 {
                            *s = nt as u32;
                        }
                    }
                }
                // Faces opposite f[0], f[1], f[2] share the edge of the other two
                // with p; pair them up.
                for k in 0..3 {
                    let (a, b) = (f[(k + 1) % 3], f[(k + 2) % 3]);
                    let key = if a < b { [a, b] } else { [b, a] };
                    if let Some(pos) = edges.iter().position(|e| e.0 == key) {
                        let (_, ot, ok) = edges.swap_remove(pos);
                        self.tets[nt].n[k] = ot as u32;
                        self.tets[ot].n[ok] = nt as u32;
                    } else {
                        edges.push((key, nt, k));
                    }
                }
                last = nt;
            }
            debug_assert!(edges.is_empty(), "cavity boundary is not a closed surface");
            // Freed only now: a slot reused while the cavity's outside
            // neighbours still pointed at it would take their back-pointers.
            for &t in &cavity {
                self.alive[t] = false;
                free.push(t);
            }
        }
        // Points that reused a duplicate's slot never got a position of their
        // own; snapped positions of the merged ones equal their target's anyway.
        let _ = free;
    }

    fn locate(&self, start: usize, p: P, rng: &mut u64) -> usize {
        let mut t = start;
        if !self.alive[t] {
            t = self.alive.iter().position(|&a| a).unwrap();
        }
        let mut guard = 0usize;
        'walk: loop {
            guard += 1;
            debug_assert!(guard < 10_000_000, "walk did not terminate");
            *rng ^= *rng << 13;
            *rng ^= *rng >> 7;
            *rng ^= *rng << 17;
            let r = (*rng % 4) as usize;
            let tet = self.tets[t];
            for k in 0..4 {
                let i = (k + r) % 4;
                let f = FACES[i].map(|j| self.ipts[tet.v[j] as usize]);
                if orient(f[0], f[1], f[2], p) < 0 {
                    t = tet.n[i] as usize;
                    continue 'walk;
                }
            }
            return t;
        }
    }

    /// Circumcentre of a tetrahedron, in world space.
    pub fn circumcenter(&self, t: usize) -> V3 {
        let v = self.tets[t].v.map(|i| self.points[i as usize]);
        circumcenter(v[0], v[1], v[2], v[3])
    }
}

/// Circumcentre of four points (in f64; exact geometry decided elsewhere).
pub fn circumcenter(a: V3, b: V3, c: V3, d: V3) -> V3 {
    let (u, v, w) = (b - a, c - a, d - a);
    let (lu, lv, lw) = (u.length_sq(), v.length_sq(), w.length_sq());
    let den = 2.0 * u.dot(v.cross(w));
    if den.abs() < 1e-300 {
        return (a + b + c + d) * 0.25;
    }
    a + (v.cross(w) * lu + w.cross(u) * lv + u.cross(v) * lw) / den
}

/// Biased randomised insertion order: shuffle, split into rounds of doubling
/// size, sort each round along a Morton curve.
fn brio_order(p: &[P]) -> Vec<usize> {
    let n = p.len();
    let mut idx: Vec<usize> = (0..n).collect();
    let mut s = 0x2545_F491_4F6C_DD1Du64;
    for i in (1..n).rev() {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        idx.swap(i, (s % (i as u64 + 1)) as usize);
    }
    let morton = |q: P| -> u64 {
        let mut code = 0u64;
        let c = q.map(|x| ((x + (1 << 20)) as u64) & 0x1F_FFFF);
        for b in 0..21 {
            for (k, v) in c.iter().enumerate() {
                code |= ((v >> b) & 1) << (3 * b + k);
            }
        }
        code
    };
    let mut start = 0;
    let mut size = 64.min(n);
    while start < n {
        let end = (start + size).min(n);
        idx[start..end].sort_by_key(|&i| morton(p[i]));
        start = end;
        size *= 2;
    }
    idx
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rand_points(n: usize, seed: u64) -> Vec<V3> {
        let mut s = seed;
        let mut r = || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s >> 11) as f64 / (1u64 << 53) as f64
        };
        (0..n).map(|_| V3::new(r(), r(), r())).collect()
    }

    fn check(d: &Delaunay) {
        // Adjacency is symmetric and every live tetrahedron is right-handed.
        for (t, tet) in d.live_tets() {
            let v = tet.v.map(|i| d.ipts[i as usize]);
            assert_eq!(orient(v[0], v[1], v[2], v[3]), 1, "tet {t} not positive");
            for &nb in &tet.n {
                if nb == NONE {
                    continue;
                }
                assert!(d.alive[nb as usize]);
                assert!(d.tets[nb as usize].n.contains(&(t as u32)));
            }
        }
        // Empty circumspheres: no point is strictly inside any real tet's sphere.
        let pts: Vec<P> = (0..d.n)
            .filter(|&i| d.remap[i] == i as u32)
            .map(|i| d.ipts[i])
            .collect();
        for (_, tet) in d.real_tets() {
            let v = tet.v.map(|i| d.ipts[i as usize]);
            for &q in &pts {
                assert!(insphere(v[0], v[1], v[2], v[3], q) <= 0);
            }
        }
    }

    #[test]
    fn random_points_are_delaunay() {
        let d = Delaunay::new(&rand_points(400, 7));
        check(&d);
        // Volumes of the real tetrahedra add up to the convex hull's, which for
        // 400 uniform points in a unit cube is most of it.
        let vol: f64 = d
            .real_tets()
            .map(|(_, t)| {
                let p = t.v.map(|i| d.points[i as usize]);
                (p[1] - p[0]).dot((p[2] - p[0]).cross(p[3] - p[0])) / 6.0
            })
            .sum();
        assert!(vol > 0.85 && vol <= 1.0 + 1e-9, "hull volume {vol}");
    }

    #[test]
    fn grid_points_degenerate_everywhere() {
        // A cubic lattice: every cell's eight corners are cospherical and
        // every face coplanar with others.
        let mut p = Vec::new();
        for i in 0..6 {
            for j in 0..6 {
                for k in 0..6 {
                    p.push(V3::new(i as f64, j as f64, k as f64));
                }
            }
        }
        p.push(V3::new(2.0, 2.0, 2.0)); // duplicate
        let d = Delaunay::new(&p);
        check(&d);
        assert_eq!(d.remap()[216], d.remap()[2 * 36 + 2 * 6 + 2]);
        let vol: f64 = d
            .real_tets()
            .map(|(_, t)| {
                let p = t.v.map(|i| d.points[i as usize]);
                (p[1] - p[0]).dot((p[2] - p[0]).cross(p[3] - p[0])) / 6.0
            })
            .sum();
        assert!((vol - 125.0).abs() < 1e-6, "lattice hull volume {vol}");
    }
}
