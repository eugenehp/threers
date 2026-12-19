//! Level geometry for the tests, and the ground truth they are held to:
//! exact distances to rectangles, and exact shortest paths among convex
//! polygons by visibility graph. None of it uses the crate under test.
#![allow(dead_code)]

use threers_math::Vector3;

/// A triangle soup.
#[derive(Default)]
pub struct Scene {
    pub vertices: Vec<Vector3>,
    pub indices: Vec<u32>,
}

impl Scene {
    /// A quad whose front is seen with its corners counter-clockwise.
    pub fn quad(&mut self, corners: [Vector3; 4]) {
        let base = self.vertices.len() as u32;
        self.vertices.extend(corners);
        self.indices
            .extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }

    /// A horizontal rectangle facing up.
    pub fn floor(&mut self, x0: f32, z0: f32, x1: f32, z1: f32, y: f32) {
        self.quad([
            Vector3::new(x0, y, z0),
            Vector3::new(x0, y, z1),
            Vector3::new(x1, y, z1),
            Vector3::new(x1, y, z0),
        ]);
    }

    /// A closed box, every face outward.
    pub fn block(&mut self, x0: f32, z0: f32, x1: f32, z1: f32, y0: f32, y1: f32) {
        let v = Vector3::new;
        self.floor(x0, z0, x1, z1, y1);
        self.quad([v(x0, y0, z0), v(x1, y0, z0), v(x1, y0, z1), v(x0, y0, z1)]);
        self.quad([v(x0, y0, z0), v(x0, y1, z0), v(x1, y1, z0), v(x1, y0, z0)]);
        self.quad([v(x1, y0, z1), v(x1, y1, z1), v(x0, y1, z1), v(x0, y0, z1)]);
        self.quad([v(x0, y0, z1), v(x0, y1, z1), v(x0, y1, z0), v(x0, y0, z0)]);
        self.quad([v(x1, y0, z0), v(x1, y1, z0), v(x1, y1, z1), v(x1, y0, z1)]);
    }
}

/// An axis-aligned rectangle on the ground.
#[derive(Clone, Copy, Debug)]
pub struct Rect {
    pub x0: f64,
    pub z0: f64,
    pub x1: f64,
    pub z1: f64,
}

impl Rect {
    pub fn new(x0: f64, z0: f64, x1: f64, z1: f64) -> Self {
        Self { x0, z0, x1, z1 }
    }

    /// The distance from a point to the rectangle; 0 inside it.
    pub fn distance(&self, x: f64, z: f64) -> f64 {
        let dx = (self.x0 - x).max(x - self.x1).max(0.0);
        let dz = (self.z0 - z).max(z - self.z1).max(0.0);
        dx.hypot(dz)
    }

    /// Grown by `by` on every side, corners square: contains every point
    /// within `by` of the rectangle.
    pub fn grown(&self, by: f64) -> Vec<[f64; 2]> {
        let (x0, z0, x1, z1) = (self.x0 - by, self.z0 - by, self.x1 + by, self.z1 + by);
        vec![[x0, z0], [x1, z0], [x1, z1], [x0, z1]]
    }

    /// The octagon whose corners are where the rounded corners of the
    /// rectangle grown by `by` begin and end: every point of it is within
    /// `by` of the rectangle.
    pub fn grown_inside_round(&self, by: f64) -> Vec<[f64; 2]> {
        let Rect { x0, z0, x1, z1 } = *self;
        vec![
            [x0, z0 - by],
            [x1, z0 - by],
            [x1 + by, z0],
            [x1 + by, z1],
            [x1, z1 + by],
            [x0, z1 + by],
            [x0 - by, z1],
            [x0 - by, z0],
        ]
    }
}

fn cross(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

/// Whether the segment passes through the inside of a convex,
/// counter-clockwise polygon. Running along its boundary or touching a
/// corner is not passing through.
pub fn passes_through(a: [f64; 2], b: [f64; 2], polygon: &[[f64; 2]]) -> bool {
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    let n = polygon.len();
    for i in 0..n {
        let (p, q) = (polygon[i], polygon[(i + 1) % n]);
        // Inside is where the cross product is positive.
        let (ca, cb) = (cross(p, q, a), cross(p, q, b));
        if ca <= 0.0 && cb <= 0.0 {
            return false;
        }
        if ca < 0.0 {
            t0 = t0.max(ca / (ca - cb));
        } else if cb < 0.0 {
            t1 = t1.min(ca / (ca - cb));
        }
    }
    if t1 - t0 <= 1e-9 {
        return false;
    }
    let t = (t0 + t1) * 0.5;
    let m = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
    (0..n).all(|i| {
        let (p, q) = (polygon[i], polygon[(i + 1) % n]);
        cross(p, q, m) > 1e-9 * (q[0] - p[0]).hypot(q[1] - p[1])
    })
}

/// The length of the shortest path from `start` to `goal` that does not
/// pass through the inside of any of the convex polygons, or `None` if
/// there is none.
///
/// Such a path is straight between polygon corners, so it is a shortest
/// path in the graph of start, goal and every corner, with an edge wherever
/// two of them see each other. Dijkstra over all of it, nothing pruned.
pub fn shortest_around(start: [f64; 2], goal: [f64; 2], polygons: &[Vec<[f64; 2]>]) -> Option<f64> {
    let mut nodes = vec![start, goal];
    nodes.extend(polygons.iter().flatten().copied());
    let n = nodes.len();
    let sees = |i: usize, j: usize| {
        !polygons
            .iter()
            .any(|p| passes_through(nodes[i], nodes[j], p))
    };
    let mut dist = vec![f64::INFINITY; n];
    let mut done = vec![false; n];
    dist[0] = 0.0;
    loop {
        let next = (0..n)
            .filter(|&i| !done[i] && dist[i].is_finite())
            .min_by(|&i, &j| dist[i].total_cmp(&dist[j]))?;
        if next == 1 {
            return Some(dist[1]);
        }
        done[next] = true;
        for j in 0..n {
            if !done[j] && sees(next, j) {
                let d =
                    dist[next] + (nodes[j][0] - nodes[next][0]).hypot(nodes[j][1] - nodes[next][1]);
                dist[j] = dist[j].min(d);
            }
        }
    }
}

/// Points along a polyline no more than `step` apart, ends included.
pub fn sample_polyline(points: &[Vector3], step: f32) -> Vec<Vector3> {
    let mut out = Vec::new();
    for w in points.windows(2) {
        let pieces = (w[0].distance_to(w[1]) / step).ceil().max(1.0) as usize;
        out.extend((0..pieces).map(|i| w[0].lerp(w[1], i as f32 / pieces as f32)));
    }
    out.extend(points.last());
    out
}
