//! Procedural meshes and ground-truth checks shared by the tests.
//!
//! Nothing here uses the crate's own geometry code: the point of these
//! helpers is to be a second opinion.
#![allow(dead_code)]

use std::collections::HashMap;
use threers_math::Rng;

pub struct TestMesh {
    pub name: &'static str,
    pub positions: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
    /// Whether the surface has no boundary.
    pub closed: bool,
}

impl TestMesh {
    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }
}

/// A unit sphere of latitude rings, with a single vertex at each pole and
/// no seam: a closed surface of genus 0.
pub fn sphere(rings: usize, segments: usize) -> TestMesh {
    let mut positions = vec![[0.0, 1.0, 0.0]];
    for r in 1..rings {
        let phi = std::f32::consts::PI * r as f32 / rings as f32;
        for s in 0..segments {
            let theta = std::f32::consts::TAU * s as f32 / segments as f32;
            positions.push([phi.sin() * theta.cos(), phi.cos(), phi.sin() * theta.sin()]);
        }
    }
    positions.push([0.0, -1.0, 0.0]);
    let at = |r: usize, s: usize| (1 + (r - 1) * segments + s % segments) as u32;
    let south = (positions.len() - 1) as u32;
    let mut indices = Vec::new();
    for s in 0..segments {
        indices.extend_from_slice(&[0, at(1, s + 1), at(1, s)]);
        indices.extend_from_slice(&[south, at(rings - 1, s), at(rings - 1, s + 1)]);
    }
    for r in 1..rings - 1 {
        for s in 0..segments {
            indices.extend_from_slice(&[at(r, s), at(r, s + 1), at(r + 1, s)]);
            indices.extend_from_slice(&[at(r, s + 1), at(r + 1, s + 1), at(r + 1, s)]);
        }
    }
    TestMesh {
        name: "sphere",
        positions,
        indices,
        closed: true,
    }
}

/// A torus: closed, genus 1, with both signs of curvature.
pub fn torus(major: usize, minor: usize, big: f32, small: f32) -> TestMesh {
    let mut positions = Vec::new();
    for i in 0..major {
        let u = std::f32::consts::TAU * i as f32 / major as f32;
        for j in 0..minor {
            let v = std::f32::consts::TAU * j as f32 / minor as f32;
            let r = big + small * v.cos();
            positions.push([r * u.cos(), small * v.sin(), r * u.sin()]);
        }
    }
    let at = |i: usize, j: usize| ((i % major) * minor + j % minor) as u32;
    let mut indices = Vec::new();
    for i in 0..major {
        for j in 0..minor {
            indices.extend_from_slice(&[at(i, j), at(i, j + 1), at(i + 1, j)]);
            indices.extend_from_slice(&[at(i, j + 1), at(i + 1, j + 1), at(i + 1, j)]);
        }
    }
    TestMesh {
        name: "torus",
        positions,
        indices,
        closed: true,
    }
}

/// A square terrain of n × n cells: smooth hills with noise on every vertex
/// about a third of a cell high, so no two neighbouring triangles are
/// coplanar. Open along its four sides.
pub fn heightfield(n: usize, seed: u64) -> TestMesh {
    let mut rng = Rng::new(seed);
    let mut positions = Vec::new();
    let cell = 2.0 / n as f32;
    for j in 0..=n {
        for i in 0..=n {
            let (x, z) = (i as f32 * cell - 1.0, j as f32 * cell - 1.0);
            let hills = 0.25 * (3.1 * x).sin() * (2.3 * z).cos() + 0.1 * (7.0 * x + 2.0 * z).sin();
            positions.push([x, hills + rng.range(-0.35, 0.35) * cell, z]);
        }
    }
    let at = |i: usize, j: usize| (j * (n + 1) + i) as u32;
    let mut indices = Vec::new();
    for j in 0..n {
        for i in 0..n {
            indices.extend_from_slice(&[at(i, j), at(i, j + 1), at(i + 1, j)]);
            indices.extend_from_slice(&[at(i + 1, j), at(i, j + 1), at(i + 1, j + 1)]);
        }
    }
    TestMesh {
        name: "heightfield",
        positions,
        indices,
        closed: false,
    }
}

/// A tube with a wavy wall and no caps: open, with two separate boundary
/// loops.
pub fn open_tube(around: usize, along: usize) -> TestMesh {
    let mut positions = Vec::new();
    for j in 0..=along {
        let y = 3.0 * j as f32 / along as f32 - 1.5;
        for i in 0..around {
            let a = std::f32::consts::TAU * i as f32 / around as f32;
            let r = 1.0 + 0.15 * (4.0 * y).sin() + 0.08 * (5.0 * a).cos();
            positions.push([r * a.cos(), y, r * a.sin()]);
        }
    }
    let at = |i: usize, j: usize| (j * around + i % around) as u32;
    let mut indices = Vec::new();
    for j in 0..along {
        for i in 0..around {
            indices.extend_from_slice(&[at(i, j), at(i, j + 1), at(i + 1, j)]);
            indices.extend_from_slice(&[at(i + 1, j), at(i, j + 1), at(i + 1, j + 1)]);
        }
    }
    TestMesh {
        name: "open tube",
        positions,
        indices,
        closed: false,
    }
}

/// The four meshes every property is checked on.
pub fn standard_meshes() -> Vec<TestMesh> {
    vec![
        sphere(40, 64),
        torus(72, 36, 1.0, 0.4),
        heightfield(56, 17),
        open_tube(64, 40),
    ]
}

/// One id per distinct position, so that edges can be compared by where
/// they are rather than by which vertex records name them.
pub fn weld(positions: &[[f32; 3]]) -> Vec<u32> {
    let mut ids: HashMap<[u32; 3], u32> = HashMap::new();
    positions
        .iter()
        .map(|p| {
            let key = [
                (p[0] + 0.0).to_bits(),
                (p[1] + 0.0).to_bits(),
                (p[2] + 0.0).to_bits(),
            ];
            let next = ids.len() as u32;
            *ids.entry(key).or_insert(next)
        })
        .collect()
}

/// How many times each directed edge (by position id) is used.
pub fn directed_edges(indices: &[u32], weld: &[u32]) -> HashMap<(u32, u32), u32> {
    let mut edges = HashMap::new();
    for t in indices.as_chunks::<3>().0 {
        for k in 0..3 {
            let e = (weld[t[k] as usize], weld[t[(k + 1) % 3] as usize]);
            *edges.entry(e).or_insert(0) += 1;
        }
    }
    edges
}

/// The undirected edges used by exactly one triangle, each as (low, high).
/// Panics if any edge is used by more than two triangles, or twice in the
/// same direction — either means two sheets of surface in one place.
pub fn boundary_edges(indices: &[u32], weld: &[u32], context: &str) -> Vec<(u32, u32)> {
    let directed = directed_edges(indices, weld);
    let mut boundary = Vec::new();
    for (&(a, b), &n) in &directed {
        assert_eq!(
            n, 1,
            "{context}: an edge is used {n} times in one direction (overlapping surface)"
        );
        if !directed.contains_key(&(b, a)) {
            boundary.push((a.min(b), a.max(b)));
        }
    }
    boundary.sort_unstable();
    boundary
}

/// The number of closed loops a set of edges forms. Panics unless every
/// vertex on them has exactly two of the edges, which is what a set of
/// simple closed curves looks like; given that, the loops are the connected
/// components.
pub fn loop_count(edges: &[(u32, u32)], context: &str) -> usize {
    let mut at: HashMap<u32, Vec<u32>> = HashMap::new();
    for &(a, b) in edges {
        at.entry(a).or_default().push(b);
        at.entry(b).or_default().push(a);
    }
    for (v, n) in &at {
        assert_eq!(
            n.len(),
            2,
            "{context}: boundary vertex {v} has {} boundary edges",
            n.len()
        );
    }
    let mut seen: HashMap<u32, ()> = HashMap::new();
    let mut loops = 0;
    for &start in at.keys() {
        if seen.contains_key(&start) {
            continue;
        }
        loops += 1;
        let mut todo = vec![start];
        while let Some(v) = todo.pop() {
            if seen.insert(v, ()).is_none() {
                todo.extend(at[&v].iter().copied());
            }
        }
    }
    loops
}

/// A unit sphere as a texture-mapped mesh would have it: the column of
/// vertices at longitude 0 is duplicated so u can run from 0 to 1, and each
/// pole has one vertex per segment. Returns the mesh and its (u, v) pairs.
pub fn sphere_with_seam(rings: usize, segments: usize) -> (TestMesh, Vec<f32>) {
    let mut positions = Vec::new();
    let mut uv = Vec::new();
    for r in 0..=rings {
        let phi = std::f32::consts::PI * r as f32 / rings as f32;
        for s in 0..=segments {
            // Longitude from the segment number modulo the count, so the
            // two columns of the seam get bit-identical positions.
            let theta = std::f32::consts::TAU * (s % segments) as f32 / segments as f32;
            let ring = if r == 0 || r == rings { 0.0 } else { phi.sin() };
            let y = if r == 0 {
                1.0
            } else if r == rings {
                -1.0
            } else {
                phi.cos()
            };
            positions.push([ring * theta.cos(), y, ring * theta.sin()]);
            uv.extend_from_slice(&[s as f32 / segments as f32, r as f32 / rings as f32]);
        }
    }
    let at = |r: usize, s: usize| (r * (segments + 1) + s) as u32;
    let mut indices = Vec::new();
    for r in 0..rings {
        for s in 0..segments {
            if r > 0 {
                indices.extend_from_slice(&[at(r, s), at(r, s + 1), at(r + 1, s)]);
            }
            if r + 1 < rings {
                indices.extend_from_slice(&[at(r, s + 1), at(r + 1, s + 1), at(r + 1, s)]);
            }
        }
    }
    (
        TestMesh {
            name: "seamed sphere",
            positions,
            indices,
            closed: true,
        },
        uv,
    )
}

/// `count` small closed blobs (octahedra subdivided once and pushed out to
/// spheres) scattered in a box: a mesh in many pieces.
pub fn islands(count: usize, seed: u64) -> TestMesh {
    let mut rng = Rng::new(seed);
    let base: [[f32; 3]; 6] = [
        [1.0, 0.0, 0.0],
        [-1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, -1.0, 0.0],
        [0.0, 0.0, 1.0],
        [0.0, 0.0, -1.0],
    ];
    let faces = [
        [0, 2, 4],
        [2, 1, 4],
        [1, 3, 4],
        [3, 0, 4],
        [2, 0, 5],
        [1, 2, 5],
        [3, 1, 5],
        [0, 3, 5],
    ];
    let mut positions = Vec::new();
    let mut indices = Vec::new();
    for _ in 0..count {
        let centre = [
            rng.range(-4.0, 4.0),
            rng.range(-4.0, 4.0),
            rng.range(-4.0, 4.0),
        ];
        let radius = rng.range(0.1, 0.3);
        let first = positions.len() as u32;
        let mut local: Vec<[f32; 3]> = base.to_vec();
        let mut midpoints: HashMap<(u32, u32), u32> = HashMap::new();
        let mut tris = Vec::new();
        for f in faces {
            let mut mid = |a: u32, b: u32| {
                *midpoints.entry((a.min(b), a.max(b))).or_insert_with(|| {
                    let (p, q) = (local[a as usize], local[b as usize]);
                    let m = [p[0] + q[0], p[1] + q[1], p[2] + q[2]];
                    let l = (m[0] * m[0] + m[1] * m[1] + m[2] * m[2]).sqrt();
                    local.push([m[0] / l, m[1] / l, m[2] / l]);
                    local.len() as u32 - 1
                })
            };
            let (ab, bc, ca) = (mid(f[0], f[1]), mid(f[1], f[2]), mid(f[2], f[0]));
            tris.extend_from_slice(&[[f[0], ab, ca], [ab, f[1], bc], [ca, bc, f[2]], [ab, bc, ca]]);
        }
        for p in &local {
            positions.push([
                centre[0] + radius * p[0],
                centre[1] + radius * p[1],
                centre[2] + radius * p[2],
            ]);
        }
        for t in tris {
            indices.extend_from_slice(&[first + t[0], first + t[1], first + t[2]]);
        }
    }
    TestMesh {
        name: "islands",
        positions,
        indices,
        closed: true,
    }
}

/// Eyes and thresholds that between them ask for every kind of cut: from
/// inside the mesh's bounds to far outside, from a twentieth of a pixel to
/// hundreds of pixels, with and without a near plane, and a few
/// orthographic.
pub fn random_views(count: usize, seed: u64) -> Vec<threers_meshlet::View> {
    use threers_meshlet::View;
    let mut rng = Rng::new(seed);
    (0..count)
        .map(|i| {
            let distance = 0.05 * 400f32.powf(rng.f32());
            let eye = rng.on_sphere() * distance;
            let threshold = 0.05 * 10000f32.powf(rng.f32());
            if i % 7 == 6 {
                View::orthographic(eye, 0.2 * 50f32.powf(rng.f32()), 1080.0, threshold)
            } else {
                let near = if i % 3 == 0 { 0.0 } else { 0.01 };
                View::perspective(eye, rng.range(0.3, 1.6), 1080.0, near, threshold)
            }
        })
        .collect()
}

type V = [f64; 3];
fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V, b: V) -> V {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
pub fn to64(p: [f32; 3]) -> V {
    [p[0] as f64, p[1] as f64, p[2] as f64]
}

fn segment_distance_sq(p: V, a: V, b: V) -> f64 {
    let ab = sub(b, a);
    let l2 = dot(ab, ab);
    let t = if l2 > 0.0 {
        (dot(sub(p, a), ab) / l2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let q = [a[0] + t * ab[0], a[1] + t * ab[1], a[2] + t * ab[2]];
    dot(sub(p, q), sub(p, q))
}

/// The distance from a point to a triangle, the plain way: if the point's
/// projection onto the plane is inside the triangle, the distance to the
/// plane; otherwise the least distance to the three sides.
pub fn point_triangle_distance(p: V, t: &[V; 3]) -> f64 {
    let n = cross(sub(t[1], t[0]), sub(t[2], t[0]));
    let n2 = dot(n, n);
    if n2 > 0.0 {
        let inside = (0..3).all(|k| {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            dot(cross(sub(b, a), sub(p, a)), n) >= 0.0
        });
        if inside {
            return dot(sub(p, t[0]), n).abs() / n2.sqrt();
        }
    }
    (0..3)
        .map(|k| segment_distance_sq(p, t[k], t[(k + 1) % 3]))
        .fold(f64::INFINITY, f64::min)
        .sqrt()
}

/// A triangle soup with a ball around each triangle, for brute-force
/// nearest-surface queries that skip triangles too far to matter.
pub struct Surface {
    tris: Vec<[V; 3]>,
    balls: Vec<(V, f64)>,
}

impl Surface {
    pub fn new(positions: &[[f32; 3]], indices: &[u32]) -> Self {
        let tris: Vec<[V; 3]> = indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|t| {
                [
                    to64(positions[t[0] as usize]),
                    to64(positions[t[1] as usize]),
                    to64(positions[t[2] as usize]),
                ]
            })
            .collect();
        let balls = tris
            .iter()
            .map(|t| {
                let c = [0, 1, 2].map(|k| (t[0][k] + t[1][k] + t[2][k]) / 3.0);
                let r = t
                    .iter()
                    .map(|p| dot(sub(*p, c), sub(*p, c)).sqrt())
                    .fold(0.0, f64::max);
                (c, r)
            })
            .collect();
        Self { tris, balls }
    }

    pub fn triangles(&self) -> &[[V; 3]] {
        &self.tris
    }

    /// The distance from `p` to the nearest triangle. Every triangle is
    /// considered; one is skipped only when its ball is already further
    /// than the best found.
    pub fn distance(&self, p: V) -> f64 {
        let mut best = f64::INFINITY;
        for (t, (c, r)) in self.tris.iter().zip(&self.balls) {
            let d = sub(p, *c);
            if dot(d, d).sqrt() - r < best {
                best = best.min(point_triangle_distance(p, t));
            }
        }
        best
    }

    /// A point chosen uniformly inside triangle `i`.
    pub fn sample(&self, i: usize, rng: &mut Rng) -> V {
        let (mut u, mut v) = (rng.f32() as f64, rng.f32() as f64);
        if u + v > 1.0 {
            u = 1.0 - u;
            v = 1.0 - v;
        }
        let t = &self.tris[i];
        [0, 1, 2].map(|k| t[0][k] + u * (t[1][k] - t[0][k]) + v * (t[2][k] - t[0][k]))
    }
}
