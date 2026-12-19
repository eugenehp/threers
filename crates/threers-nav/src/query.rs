//! Finding things on the mesh: the nearest point of it, and the polygons to
//! cross to get from one point to another.

use crate::error::QueryError;
use crate::geom::{cross_xz, dist_xz_sq, is_finite};
use crate::links::LinkHop;
use crate::mesh::{NavMesh, NavPoint, PolyId};
use std::cmp::Ordering;
use std::collections::BinaryHeap;
use threers_math::Vector3;

/// The polygons a path crosses, in order, and how it gets from each to the
/// next.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PolyPath {
    pub polys: Vec<PolyId>,
    /// One entry per step, so one shorter than `polys`: `None` where the
    /// path walks across the edge the two polygons share, the hop where it
    /// takes an off-mesh link.
    pub hops: Vec<Option<LinkHop>>,
}

/// An entry of the search's queue: a polygon and the path cost it was
/// queued with, ordered so the heap gives the lowest estimate first.
struct Queued {
    estimate: f32,
    cost: f32,
    poly: u32,
}

impl PartialEq for Queued {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}
impl Eq for Queued {}
impl PartialOrd for Queued {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Queued {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .estimate
            .total_cmp(&self.estimate)
            .then(other.poly.cmp(&self.poly))
    }
}

/// The point of the edge a to b through which the walk from `from` to
/// `goal` is shortest.
///
/// If the two are on opposite sides of the edge's line that is where the
/// straight line between them crosses it; if on the same side, where the
/// line to the goal's mirror image does. Both come to dividing the edge in
/// the ratio of the two distances from the line, and when that falls off
/// either end of the edge the nearer end is the answer, the length being
/// convex along the edge.
fn crossing_point(from: Vector3, goal: Vector3, a: Vector3, b: Vector3) -> Vector3 {
    let len_sq = dist_xz_sq(a, b);
    if len_sq <= 0.0 {
        return a;
    }
    let along = |p: Vector3| ((p.x - a.x) * (b.x - a.x) + (p.z - a.z) * (b.z - a.z)) / len_sq;
    let (off_from, off_goal) = (cross_xz(a, b, from).abs(), cross_xz(a, b, goal).abs());
    let (t_from, t_goal) = (along(from), along(goal));
    let t = if off_from + off_goal > 0.0 {
        t_from + (t_goal - t_from) * off_from / (off_from + off_goal)
    } else {
        t_from
    };
    a.lerp(b, t.clamp(0.0, 1.0))
}

impl NavMesh {
    /// The point of the mesh nearest to `p`, if one is within
    /// `max_distance`.
    ///
    /// Each polygon offers its point nearest on the ground plane, and they
    /// are ranked by straight-line distance, height included: a point on an
    /// upper floor snaps to the upper floor. Every polygon whose bounding
    /// box is near enough is examined.
    pub fn nearest_point(&self, p: Vector3, max_distance: f32) -> Option<NavPoint> {
        if !is_finite(p) || max_distance.is_nan() || max_distance < 0.0 {
            return None;
        }
        let mut best: Option<(f32, NavPoint)> = None;
        for poly in 0..self.polys.len() {
            let limit = best.map_or(max_distance, |(d, _)| d);
            if self.bounds[poly].distance_to_point(p) > limit {
                continue;
            }
            let q = self.closest_on(poly, p);
            let d = p.distance_to(q);
            if d <= limit && best.is_none_or(|(nearest, _)| d < nearest) {
                best = Some((
                    d,
                    NavPoint {
                        poly: PolyId(poly as u32),
                        position: q,
                    },
                ));
            }
        }
        best.map(|(_, point)| point)
    }

    /// The polygons to cross from `start` to `goal`, by A*.
    ///
    /// The search runs over polygons. Each polygon reached is given the
    /// point on the edge it was entered by through which the way from the
    /// point before it to the goal is shortest, and costs are the distances
    /// between those points; the estimate of what remains is the straight
    /// distance to the goal, which never overestimates. Off-mesh links are
    /// edges from the polygon they start on to the one they land on, at the
    /// walk to the link plus the link's cost.
    ///
    /// The polygons found are the corridor of a short path, not always of
    /// the shortest: entry points are placed for each step alone.
    /// [`NavMesh::string_pull`] then finds the shortest path inside the
    /// corridor exactly.
    ///
    /// `QueryError::Unreachable` when the goal's polygon cannot be reached.
    pub fn find_path(&self, start: NavPoint, goal: NavPoint) -> Result<PolyPath, QueryError> {
        let (first, last) = (self.index(start.poly)?, self.index(goal.poly)?);
        if !is_finite(start.position) || !is_finite(goal.position) {
            return Err(QueryError::NonFinite);
        }
        const UNSEEN: u32 = u32::MAX;
        let n = self.polys.len();
        let mut cost = vec![f32::INFINITY; n];
        let mut entry = vec![Vector3::ZERO; n];
        let mut parent = vec![UNSEEN; n];
        let mut hop: Vec<Option<LinkHop>> = vec![None; n];
        let mut done = vec![false; n];
        let mut queue = BinaryHeap::new();
        cost[first] = 0.0;
        entry[first] = start.position;
        queue.push(Queued {
            estimate: start.position.distance_to(goal.position),
            cost: 0.0,
            poly: first as u32,
        });
        while let Some(Queued {
            cost: queued_cost,
            poly,
            ..
        }) = queue.pop()
        {
            let poly = poly as usize;
            if done[poly] || queued_cost > cost[poly] {
                continue;
            }
            done[poly] = true;
            if poly == last {
                break;
            }
            let here = entry[poly];
            let mut reach = |to: usize,
                             at: Vector3,
                             step: f32,
                             by: Option<LinkHop>,
                             queue: &mut BinaryHeap<Queued>| {
                let total = cost[poly] + step;
                if !done[to] && total < cost[to] {
                    cost[to] = total;
                    entry[to] = at;
                    parent[to] = poly as u32;
                    hop[to] = by;
                    queue.push(Queued {
                        estimate: total + at.distance_to(goal.position),
                        cost: total,
                        poly: to as u32,
                    });
                }
            };
            for e in 0..self.corners(poly) {
                if let Some(next) = self.polys[poly].neighbours[e] {
                    let (a, b) = self.edge(poly, e);
                    let at = crossing_point(here, goal.position, a, b);
                    reach(next.0 as usize, at, here.distance_to(at), None, &mut queue);
                }
            }
            for &link_hop in &self.links_from[poly] {
                if let Some((from, to)) = self.hop_ends(link_hop) {
                    let step =
                        here.distance_to(from.position) + self.links[link_hop.link.0 as usize].cost;
                    reach(
                        to.poly.0 as usize,
                        to.position,
                        step,
                        Some(link_hop),
                        &mut queue,
                    );
                }
            }
        }
        if !done[last] {
            return Err(QueryError::Unreachable);
        }
        let mut path = PolyPath {
            polys: vec![PolyId(last as u32)],
            hops: Vec::new(),
        };
        let mut at = last;
        while at != first {
            path.hops.push(hop[at]);
            at = parent[at] as usize;
            path.polys.push(PolyId(at as u32));
        }
        path.polys.reverse();
        path.hops.reverse();
        Ok(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The crossing point against a dense scan of the edge.
    #[test]
    fn crossing_point_minimizes_the_two_leg_length() {
        let mut rng = threers_math::Rng::new(4);
        for _ in 0..500 {
            let mut p = || Vector3::new(rng.range(-5.0, 5.0), 0.0, rng.range(-5.0, 5.0));
            let (from, goal, a, b) = (p(), p(), p(), p());
            let at = crossing_point(from, goal, a, b);
            let length = |q: Vector3| from.distance_to(q) + q.distance_to(goal);
            let best = (0..=2000)
                .map(|i| length(a.lerp(b, i as f32 / 2000.0)))
                .fold(f32::INFINITY, f32::min);
            assert!(length(at) <= best + 1e-4, "{} against {best}", length(at));
        }
    }
}
