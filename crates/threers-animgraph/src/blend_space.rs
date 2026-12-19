//! Blend spaces: turning one or two parameters into weights over samples.
//!
//! A blend space places each of its motions at a point (a walk at speed 1.4,
//! a run at 4; or strafes spread over a plane of forward and sideways speed)
//! and, for the parameter value asked for, gives the few nearest motions
//! weights that add up to one and that average, by those weights, back to
//! the value asked for. That last property is the point: blending motions
//! placed at speeds 1.4 and 4 by the weights for 3 gives a motion that
//! travels at about 3.

use crate::error::AnimError;
use threers_math::{delaunay, Vector2};

/// The two samples a value falls between on a line of thresholds, and how
/// far it is from the first toward the second. Values outside the thresholds
/// take the nearest end. "thresholds" must increase and not be empty.
pub fn blend_1d(thresholds: &[f32], value: f32) -> (usize, usize, f32) {
    let last = thresholds.len().saturating_sub(1);
    // The first threshold above the value; NaN lands on the first sample.
    let upper = thresholds.partition_point(|&t| t <= value);
    if upper == 0 {
        return (0, 0, 0.0);
    }
    if upper > last {
        return (last, last, 0.0);
    }
    let (a, b) = (thresholds[upper - 1], thresholds[upper]);
    (upper - 1, upper, (value - a) / (b - a))
}

/// Up to three samples and their weights: non-negative, adding up to one.
/// Unused slots have weight zero.
pub type Weights2D = [(usize, f32); 3];

/// Sample points in a plane, triangulated, ready to give weights for any
/// point of the plane.
///
/// Inside the triangulation a point gets the barycentric weights of the
/// triangle it is in, which are the only weights over those three samples
/// that average back to the point. The triangulation is Delaunay, which of
/// all triangulations keeps triangles the least thin, so that a point is
/// blended from samples that are near it. Outside, the point is first moved
/// to the nearest point of the triangulation's outline, the convex hull of
/// the samples, and gets the weights of that point: there is no extrapolating
/// motions, so asking for more than the fastest sample gives the fastest
/// sample.
///
/// Samples that all lie on one line have no triangles; they are treated as
/// a chain of segments along the line. A single sample always has weight one.
#[derive(Debug, Clone, PartialEq)]
pub struct BlendSpace2D {
    points: Vec<[f64; 2]>,
    triangles: Vec<[u32; 3]>,
    /// The segments a point outside every triangle is clamped onto: the
    /// triangulation's outline, or the chain through collinear samples.
    edges: Vec<[u32; 2]>,
}

/// How far below zero a barycentric weight may be for the point still to
/// count as inside the triangle: a few ulps of rounding on an edge shared by
/// two triangles must not send the point to the outline search.
const INSIDE: f64 = -1e-9;

fn orient(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

impl BlendSpace2D {
    /// Triangulates the samples. No two may coincide.
    pub fn new(points: &[Vector2]) -> Result<Self, AnimError> {
        if points.is_empty() {
            return Err(AnimError::Empty);
        }
        if points.iter().any(|p| !(p.x.is_finite() && p.y.is_finite())) {
            return Err(AnimError::NonFinite {
                what: "blend space sample",
            });
        }
        for (second, p) in points.iter().enumerate() {
            if let Some(first) = points[..second].iter().position(|q| q == p) {
                return Err(AnimError::DuplicateSample { first, second });
            }
        }
        let pts: Vec<[f64; 2]> = points.iter().map(|p| [p.x as f64, p.y as f64]).collect();
        let triangles: Vec<[u32; 3]> = delaunay(points)
            .into_iter()
            .filter(|t| {
                t.iter().all(|&i| (i as usize) < pts.len())
                    && orient(pts[t[0] as usize], pts[t[1] as usize], pts[t[2] as usize]) > 0.0
            })
            .collect();
        let edges = if triangles.is_empty() {
            Self::chain(&pts)
        } else {
            Self::outline(&triangles)
        };
        Ok(Self {
            points: pts,
            triangles,
            edges,
        })
    }

    /// Collinear samples, joined in order along their line.
    fn chain(pts: &[[f64; 2]]) -> Vec<[u32; 2]> {
        let mut order: Vec<u32> = (0..pts.len() as u32).collect();
        // Along a line, sorting by x and then y is sorting along the line.
        order.sort_by(|&a, &b| {
            let (p, q) = (pts[a as usize], pts[b as usize]);
            p[0].total_cmp(&q[0]).then(p[1].total_cmp(&q[1]))
        });
        order.windows(2).map(|w| [w[0], w[1]]).collect()
    }

    /// The edges that belong to one triangle only.
    fn outline(triangles: &[[u32; 3]]) -> Vec<[u32; 2]> {
        let sides = |t: &[u32; 3]| [[t[0], t[1]], [t[1], t[2]], [t[2], t[0]]];
        let mut edges = Vec::new();
        for (i, t) in triangles.iter().enumerate() {
            for [a, b] in sides(t) {
                let shared = triangles.iter().enumerate().any(|(j, u)| {
                    j != i
                        && sides(u)
                            .iter()
                            .any(|&[c, d]| (c, d) == (b, a) || (c, d) == (a, b))
                });
                if !shared {
                    edges.push([a, b]);
                }
            }
        }
        edges
    }

    pub fn len(&self) -> usize {
        self.points.len()
    }

    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    /// The triangles, as indices into the samples, counter-clockwise.
    pub fn triangles(&self) -> &[[u32; 3]] {
        &self.triangles
    }

    /// The weights for a point of the plane. A point that is not finite gets
    /// the first sample.
    pub fn weights(&self, at: Vector2) -> Weights2D {
        let mut out: Weights2D = [(0, 0.0); 3];
        if !(at.x.is_finite() && at.y.is_finite()) || self.points.len() == 1 {
            out[0] = (0, 1.0);
            return out;
        }
        let p = [at.x as f64, at.y as f64];
        // The triangle the point is deepest inside: the one whose smallest
        // barycentric weight is largest. On a shared edge either neighbour
        // gives the same blend.
        let mut best: Option<(f64, [u32; 3], [f64; 3])> = None;
        for t in &self.triangles {
            let [a, b, c] = t.map(|i| self.points[i as usize]);
            let area = orient(a, b, c);
            // Each weight is the share of the triangle's area on the far side
            // of the point from that corner. Written so that at a corner the
            // numerator is the very expression of the denominator, and the
            // weight is exactly one.
            let w = [
                orient(p, b, c) / area,
                orient(a, p, c) / area,
                orient(a, b, p) / area,
            ];
            let least = w[0].min(w[1]).min(w[2]);
            if best.is_none_or(|(l, _, _)| least > l) {
                best = Some((least, *t, w));
            }
        }
        if let Some((least, t, w)) = best
            && least >= INSIDE
        {
            let w = w.map(|v| v.max(0.0));
            let sum = w[0] + w[1] + w[2];
            for k in 0..3 {
                out[k] = (t[k] as usize, (w[k] / sum) as f32);
            }
            return out;
        }
        // Outside: the nearest point of the outline.
        let mut nearest = (f64::INFINITY, [0u32; 2], 0.0f64);
        for &[i, j] in &self.edges {
            let (a, b) = (self.points[i as usize], self.points[j as usize]);
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let u =
                (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
            let (qx, qy) = (a[0] + dx * u - p[0], a[1] + dy * u - p[1]);
            let d = qx * qx + qy * qy;
            if d < nearest.0 {
                nearest = (d, [i, j], u);
            }
        }
        let (_, [i, j], u) = nearest;
        out[0] = (i as usize, (1.0 - u) as f32);
        out[1] = (j as usize, u as f32);
        out
    }
}
