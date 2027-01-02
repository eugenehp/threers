//! Tracing several rays at once: a beam of up to [`BEAM_WIDTH`] rays walks a
//! BVH together, testing each node's box and each triangle against all of
//! them in one go.
//!
//! Neighbouring camera rays visit nearly the same nodes, so walking the tree
//! once for eight of them fetches each node once instead of eight times, and
//! the arithmetic, laid out one array per component, is what the compiler
//! turns into SIMD. It pays only for rays that stay together: a beam visits
//! every node *any* of its rays needs, so rays going separate ways are better
//! traced one by one.
//!
//! The answer is the one [`RaytraceScene::intersect`] gives, bit for bit. Each
//! lane runs the same arithmetic in the same order; what can differ is the
//! order the tree is walked in, which decides between two surfaces at the same
//! distance (an edge two triangles share). A ray whose two nearest hits are
//! that close is traced again on its own.

use crate::math::Vector3;

use super::bvh::{inv_dir, Node, RtBvh, RtHit, MAX_DEPTH, NO_INSTANCE};
use super::scene::{transform_direction, RaytraceScene};

/// Rays a [`RayBeam`] holds: two NEON or SSE registers, one AVX.
pub const BEAM_WIDTH: usize = 8;

type Lanes = [f32; BEAM_WIDTH];

/// Hits closer together than this, relative to their distance, are a tie.
const TIE: f32 = 4e-6;
/// How far past the nearest hit so far a box may start and still be entered,
/// so that a tie is seen whichever of its surfaces is met first. Wider than
/// [`TIE`], for the rounding in the box test.
const SLACK: f32 = 1e-5;

/// Up to [`BEAM_WIDTH`] rays to trace together. They may start anywhere and
/// point anywhere; the closer they run, the more is saved.
#[derive(Debug, Clone, Copy)]
pub struct RayBeam {
    o: [Lanes; 3],
    d: [Lanes; 3],
    inv: [Lanes; 3],
    len: usize,
}

impl Default for RayBeam {
    fn default() -> Self {
        Self::new()
    }
}

impl RayBeam {
    pub fn new() -> Self {
        Self {
            o: [[0.0; BEAM_WIDTH]; 3],
            d: [[0.0; BEAM_WIDTH]; 3],
            inv: [[0.0; BEAM_WIDTH]; 3],
            len: 0,
        }
    }

    /// Add a ray. Returns `false`, leaving the beam as it was, when it is full.
    pub fn push(&mut self, origin: Vector3, dir: Vector3) -> bool {
        if self.len == BEAM_WIDTH {
            return false;
        }
        self.set(self.len, origin, dir);
        self.len += 1;
        true
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Ray `i`'s origin and direction.
    pub fn ray(&self, i: usize) -> (Vector3, Vector3) {
        assert!(i < self.len, "ray {i} of a beam of {}", self.len);
        self.lane(i)
    }

    fn lane(&self, i: usize) -> (Vector3, Vector3) {
        let at = |v: &[Lanes; 3]| Vector3::new(v[0][i], v[1][i], v[2][i]);
        (at(&self.o), at(&self.d))
    }

    fn set(&mut self, i: usize, origin: Vector3, dir: Vector3) {
        let inv = inv_dir(dir);
        for (a, (o, d)) in [(origin.x, dir.x), (origin.y, dir.y), (origin.z, dir.z)]
            .into_iter()
            .enumerate()
        {
            self.o[a][i] = o;
            self.d[a][i] = d;
            self.inv[a][i] = inv[a];
        }
    }

    /// One bit per ray held.
    fn mask(&self) -> u32 {
        (1u32 << self.len) - 1
    }
}

/// The nearest hit of each ray so far.
struct Closest {
    t: Lanes,
    /// `t` with [`SLACK`]: what boxes are culled against.
    reach: Lanes,
    hits: [Option<RtHit>; BEAM_WIDTH],
    /// Rays whose nearest two hits are a [`TIE`].
    tied: u32,
}

impl Closest {
    fn new(t_max: f32) -> Self {
        Self {
            t: [t_max; BEAM_WIDTH],
            reach: [t_max; BEAM_WIDTH],
            hits: [None; BEAM_WIDTH],
            tied: 0,
        }
    }

    fn offer(&mut self, i: usize, hit: RtHit) {
        let old = self.t[i];
        let tie = self.hits[i].is_some() && (hit.t - old).abs() <= old.abs() * TIE;
        if hit.t < old {
            self.t[i] = hit.t;
            self.reach[i] = hit.t + hit.t.abs() * SLACK;
            self.hits[i] = Some(hit);
            self.tied &= !(1 << i);
        }
        self.tied |= (tie as u32) << i;
    }
}

/// Where each ray enters the node's box, `INFINITY` where it misses:
/// `bvh::slab`, a lane at a time.
#[inline(always)]
fn slab(node: &Node, beam: &RayBeam, t_min: f32, reach: &Lanes) -> Lanes {
    let mut near = [t_min; BEAM_WIDTH];
    let mut far = *reach;
    for a in 0..3 {
        let (min, max) = (node.min[a], node.max[a]);
        let (o, inv) = (&beam.o[a], &beam.inv[a]);
        for i in 0..BEAM_WIDTH {
            let t0 = (min - o[i]) * inv[i];
            let t1 = (max - o[i]) * inv[i];
            let lo = if t0 <= t1 { t0 } else { t1 };
            let hi = if t0 <= t1 { t1 } else { t0 };
            near[i] = if lo > near[i] { lo } else { near[i] };
            far[i] = if hi < far[i] { hi } else { far[i] };
        }
    }
    for i in 0..BEAM_WIDTH {
        near[i] = if near[i] > far[i] {
            f32::INFINITY
        } else {
            near[i]
        };
    }
    near
}

/// The lanes for which `test` holds, as bits.
#[inline(always)]
fn bits(test: impl Fn(usize) -> bool) -> u32 {
    let mut m = 0;
    for i in 0..BEAM_WIDTH {
        m |= (test(i) as u32) << i;
    }
    m
}

/// `bvh::intersect_triangle`, a lane at a time: distances and barycentrics,
/// and which lanes hit at `t_min` or past it (not yet compared with a far
/// limit). The operations and their order are the scalar test's, so the
/// numbers are too.
#[inline(always)]
fn triangle(tri: &[Vector3; 3], beam: &RayBeam, t_min: f32) -> (u32, Lanes, Lanes, Lanes) {
    let e1 = tri[1] - tri[0];
    let e2 = tri[2] - tri[0];
    let v0 = tri[0];
    let ([ox, oy, oz], [dx, dy, dz]) = (&beam.o, &beam.d);
    let (mut t, mut u, mut v) = ([0.0; BEAM_WIDTH], [0.0; BEAM_WIDTH], [0.0; BEAM_WIDTH]);
    let mut hit = [0u32; BEAM_WIDTH];
    for i in 0..BEAM_WIDTH {
        let px = dy[i] * e2.z - dz[i] * e2.y;
        let py = dz[i] * e2.x - dx[i] * e2.z;
        let pz = dx[i] * e2.y - dy[i] * e2.x;
        let det = e1.x * px + e1.y * py + e1.z * pz;
        let inv_det = 1.0 / det;
        let (tx, ty, tz) = (ox[i] - v0.x, oy[i] - v0.y, oz[i] - v0.z);
        u[i] = (tx * px + ty * py + tz * pz) * inv_det;
        let qx = ty * e1.z - tz * e1.y;
        let qy = tz * e1.x - tx * e1.z;
        let qz = tx * e1.y - ty * e1.x;
        v[i] = (dx[i] * qx + dy[i] * qy + dz[i] * qz) * inv_det;
        t[i] = (e2.x * qx + e2.y * qy + e2.z * qz) * inv_det;
        // `&`, not `&&`: a branch here would keep the loop scalar.
        hit[i] = ((det.abs() >= 1e-12)
            & (u[i] >= -1e-7)
            & (u[i] <= 1.0 + 1e-7)
            & (v[i] >= -1e-7)
            & (u[i] + v[i] <= 1.0 + 1e-7)
            & (t[i] >= t_min)) as u32;
    }
    (bits(|i| hit[i] != 0), t, u, v)
}

impl RtBvh {
    /// Walk the tree with the rays of `mask`, handing each leaf primitive and
    /// the rays that reach it to `leaf`. Nearer subtrees first, by majority.
    #[inline(always)]
    fn visit_beam(
        &self,
        beam: &RayBeam,
        mask: u32,
        t_min: f32,
        best: &mut Closest,
        mut leaf: impl FnMut(u32, u32, &mut Closest),
    ) {
        if self.order.is_empty() || mask == 0 {
            return;
        }
        let mut stack = [(0u32, 0u32); MAX_DEPTH as usize * 2 + 8];
        let mut sp = 0usize;
        let (mut node, mut mask) = (0u32, mask);
        loop {
            let n = &self.nodes[node as usize];
            if n.count > 0 {
                let first = n.left_or_first as usize;
                for &p in &self.order[first..first + n.count as usize] {
                    leaf(p, mask, best);
                }
            } else {
                let (left, right) = (n.left_or_first, n.left_or_first + 1);
                let dl = slab(&self.nodes[left as usize], beam, t_min, &best.reach);
                let dr = slab(&self.nodes[right as usize], beam, t_min, &best.reach);
                let ml = mask & bits(|i| dl[i] < f32::INFINITY);
                let mr = mask & bits(|i| dr[i] < f32::INFINITY);
                let left_first = mask & (ml | mr) & bits(|i| dl[i] <= dr[i]);
                let (near, far) = if 2 * left_first.count_ones() >= (ml | mr).count_ones() {
                    ((left, ml), (right, mr))
                } else {
                    ((right, mr), (left, ml))
                };
                if far.1 != 0 && sp < stack.len() {
                    stack[sp] = far;
                    sp += 1;
                }
                if near.1 != 0 {
                    (node, mask) = near;
                    continue;
                }
            }
            if sp == 0 {
                return;
            }
            sp -= 1;
            (node, mask) = stack[sp];
        }
    }

    /// Improve `best` with this tree's triangles, `tri_offset` added to their
    /// indices and marked as hit through `instance`.
    fn closest_beam(
        &self,
        tris: &[[Vector3; 3]],
        beam: &RayBeam,
        mask: u32,
        t_min: f32,
        (tri_offset, instance): (u32, u32),
        best: &mut Closest,
    ) {
        self.visit_beam(beam, mask, t_min, best, |tri, mask, best| {
            let (hit, t, u, v) = triangle(&tris[tri as usize], beam, t_min);
            let mut hit = hit & mask;
            while hit != 0 {
                let i = hit.trailing_zeros() as usize;
                hit &= hit - 1;
                best.offer(
                    i,
                    RtHit {
                        t: t[i],
                        triangle: tri + tri_offset,
                        u: u[i],
                        v: v[i],
                        instance,
                    },
                );
            }
        });
    }
}

impl RaytraceScene {
    /// The closest hit of every ray of `beam` in `[t_min, t_max)`: what
    /// [`Self::intersect`] returns for each, found in one walk. Entries past
    /// `beam.len()` are `None`.
    pub fn intersect_beam(
        &self,
        beam: &RayBeam,
        t_min: f32,
        t_max: f32,
    ) -> [Option<RtHit>; BEAM_WIDTH] {
        let mut best = Closest::new(t_max);
        let flat = &self.tris[..self.flat_count as usize];
        let all = beam.mask();
        self.bvh
            .closest_beam(flat, beam, all, t_min, (0, NO_INSTANCE), &mut best);
        if !self.instances.is_empty() {
            self.tlas
                .visit_beam(beam, all, t_min, &mut best, |i, mask, best| {
                    let inst = &self.instances[i as usize];
                    let blas = &self.blases[inst.blas as usize];
                    let tris = &self.tris[blas.first as usize..(blas.first + blas.count) as usize];
                    let mut local = *beam;
                    for k in 0..beam.len {
                        let (o, d) = beam.lane(k);
                        local.set(
                            k,
                            o.apply_matrix4(&inst.inv),
                            transform_direction(&inst.inv, d),
                        );
                    }
                    blas.bvh
                        .closest_beam(tris, &local, mask, t_min, (blas.first, i), best);
                });
        }
        let mut tied = best.tied;
        while tied != 0 {
            let i = tied.trailing_zeros() as usize;
            tied &= tied - 1;
            let (o, d) = beam.lane(i);
            best.hits[i] = self.intersect(o, d, t_min, t_max);
        }
        if !self.curves.is_empty() {
            for k in 0..beam.len {
                let (o, d) = beam.lane(k);
                let far = best.hits[k].map_or(t_max, |h| h.t);
                if let Some(hit) = self.curve_hit(o, d, t_min, far) {
                    best.hits[k] = Some(hit);
                }
            }
        }
        best.hits
    }

    /// The closest hit of each of `rays` (origin, direction) in
    /// `[t_min, t_max)`, in order, traced [`BEAM_WIDTH`] at a time. Rays next
    /// to each other in the slice should run close together.
    pub fn intersect_rays(
        &self,
        rays: &[(Vector3, Vector3)],
        t_min: f32,
        t_max: f32,
    ) -> Vec<Option<RtHit>> {
        let mut out = Vec::with_capacity(rays.len());
        for chunk in rays.chunks(BEAM_WIDTH) {
            let mut beam = RayBeam::new();
            for &(o, d) in chunk {
                beam.push(o, d);
            }
            out.extend_from_slice(&self.intersect_beam(&beam, t_min, t_max)[..chunk.len()]);
        }
        out
    }
}
