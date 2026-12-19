//! String pulling: the shortest path inside a corridor of polygons.
//!
//! The corridor is a sequence of *portals*, the edges shared by consecutive
//! polygons. The funnel algorithm (Lee and Preparata's, in the form Mikko
//! Mononen made standard) keeps the widest wedge from the last corner that
//! still passes through every portal seen so far. Each new portal can only
//! narrow the wedge; when one of its ends would cross over the wedge's
//! other side, that other side's end is a corner of the path, and the
//! funnel starts again from there. The result is the taut string from start
//! to end inside the corridor: exactly the shortest path on the ground
//! plane that stays in those polygons.

use crate::error::QueryError;
use crate::geom::{cross_xz, dist_xz_sq, is_finite};
use crate::links::LinkHop;
use crate::mesh::{NavMesh, NavPoint, PolyId};
use crate::query::PolyPath;
use threers_math::Vector3;

/// What happens at a corner of a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CornerKind {
    /// Where the path begins.
    Start,
    /// The path bends round a vertex of the mesh.
    Turn,
    /// The path leaves the mesh here by an off-mesh link; the next corner
    /// is its `LinkEnd`.
    LinkStart(LinkHop),
    /// The path lands back on the mesh.
    LinkEnd(LinkHop),
    /// Where the path ends.
    End,
}

/// A point at which a path changes direction, or leaves or rejoins the
/// mesh.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Corner {
    pub position: Vector3,
    /// A polygon the corner is on: the one the path is entering.
    pub poly: PolyId,
    pub kind: CornerKind,
}

/// A path: straight walks between consecutive corners, except from a
/// `LinkStart` to its `LinkEnd`.
#[derive(Debug, Clone, PartialEq)]
pub struct Path {
    pub corners: Vec<Corner>,
    /// The polygons the path was pulled through.
    pub polys: PolyPath,
}

impl Path {
    /// The length walked, on the ground plane and in height both, with each
    /// off-mesh link counted as the straight line between its ends.
    pub fn length(&self) -> f32 {
        self.corners
            .windows(2)
            .map(|w| w[0].position.distance_to(w[1].position))
            .sum()
    }
}

/// The corners of the taut string from `start` to `end` through
/// `portals`, each given as its (left, right) end when crossed, not
/// counting the start and end themselves. With each corner comes the index
/// of the portal it is an end of.
pub(crate) fn funnel(
    start: Vector3,
    end: Vector3,
    portals: &[(Vector3, Vector3)],
) -> Vec<(Vector3, usize)> {
    let same = |a: Vector3, b: Vector3| dist_xz_sq(a, b) <= 1e-12;
    let portal = |i: usize| {
        if i < portals.len() {
            portals[i]
        } else {
            (end, end)
        }
    };
    let mut out = Vec::new();
    let (mut apex, mut left, mut right) = (start, start, start);
    let (mut left_at, mut right_at) = (0usize, 0usize);
    let mut i = 0;
    // Every restart moves the apex at least one portal on, and between
    // restarts the scan only goes forward; the bound is that, squared.
    let mut budget = (portals.len() + 2) * (portals.len() + 2) + 8;
    while i <= portals.len() && budget > 0 {
        budget -= 1;
        let (new_left, new_right) = portal(i);
        // The right side moves left (inward), or stays.
        if cross_xz(apex, right, new_right) >= 0.0 {
            if same(apex, right) || cross_xz(apex, left, new_right) < 0.0 {
                right = new_right;
                right_at = i;
            } else {
                // It has crossed the left side: the left end is a corner.
                if !same(left, end) {
                    out.push((left, left_at));
                }
                apex = left;
                right = apex;
                right_at = left_at;
                i = left_at + 1;
                continue;
            }
        }
        if cross_xz(apex, left, new_left) <= 0.0 {
            if same(apex, left) || cross_xz(apex, right, new_left) > 0.0 {
                left = new_left;
                left_at = i;
            } else {
                if !same(right, end) {
                    out.push((right, right_at));
                }
                apex = right;
                left = apex;
                left_at = right_at;
                i = right_at + 1;
                continue;
            }
        }
        i += 1;
    }
    out.dedup_by(|b, a| same(a.0, b.0));
    if out.first().is_some_and(|c| same(c.0, start)) {
        out.remove(0);
    }
    out
}

impl NavMesh {
    /// The corners of the shortest path from `start` to `end` that stays
    /// in the polygons of `path`, from a `Start` corner to an `End`
    /// corner.
    ///
    /// `start` should be on the path's first polygon and `end` on its last.
    /// Where the path takes an off-mesh link, the string is pulled to the
    /// link's start, and again from where it lands.
    pub fn string_pull(
        &self,
        start: Vector3,
        end: Vector3,
        path: &PolyPath,
    ) -> Result<Vec<Corner>, QueryError> {
        if !is_finite(start) || !is_finite(end) {
            return Err(QueryError::NonFinite);
        }
        if path.polys.is_empty() || path.hops.len() + 1 != path.polys.len() {
            return Err(QueryError::BrokenPath { step: 0 });
        }
        for &id in &path.polys {
            self.index(id)?;
        }
        let mut corners = vec![Corner {
            position: start,
            poly: path.polys[0],
            kind: CornerKind::Start,
        }];
        let mut from = start;
        let mut first = 0;
        for (step, hop) in path.hops.iter().enumerate() {
            let Some(hop) = *hop else { continue };
            let ends = self
                .hop_ends(hop)
                .filter(|(a, b)| a.poly == path.polys[step] && b.poly == path.polys[step + 1]);
            let Some((leave, land)) = ends else {
                return Err(QueryError::BrokenPath { step });
            };
            self.pull_run(
                from,
                leave.position,
                &path.polys[first..=step],
                first,
                &mut corners,
            )?;
            corners.push(Corner {
                position: leave.position,
                poly: leave.poly,
                kind: CornerKind::LinkStart(hop),
            });
            corners.push(Corner {
                position: land.position,
                poly: land.poly,
                kind: CornerKind::LinkEnd(hop),
            });
            from = land.position;
            first = step + 1;
        }
        self.pull_run(from, end, &path.polys[first..], first, &mut corners)?;
        corners.push(Corner {
            position: end,
            poly: path.polys[path.polys.len() - 1],
            kind: CornerKind::End,
        });
        Ok(corners)
    }

    /// The turns of one walked stretch of a path.
    fn pull_run(
        &self,
        from: Vector3,
        to: Vector3,
        polys: &[PolyId],
        offset: usize,
        corners: &mut Vec<Corner>,
    ) -> Result<(), QueryError> {
        let mut portals = Vec::with_capacity(polys.len());
        for (i, pair) in polys.windows(2).enumerate() {
            let (here, next) = (pair[0].0 as usize, pair[1].0 as usize);
            let edge = self
                .edge_to(here, next)
                .ok_or(QueryError::BrokenPath { step: offset + i })?;
            // The inside of a polygon is on the left of its edges, so going
            // out through one, its end is on the left and its start on the
            // right.
            let (a, b) = self.edge(here, edge);
            portals.push((b, a));
        }
        for (position, portal) in funnel(from, to, &portals) {
            corners.push(Corner {
                position,
                poly: polys[portal + 1],
                kind: CornerKind::Turn,
            });
        }
        Ok(())
    }

    /// The shortest path through the corridor A* finds between two points
    /// of the mesh: [`find_path`](Self::find_path), then
    /// [`string_pull`](Self::string_pull).
    pub fn shortest_path(&self, start: NavPoint, goal: NavPoint) -> Result<Path, QueryError> {
        let polys = self.find_path(start, goal)?;
        let corners = self.string_pull(start.position, goal.position, &polys)?;
        Ok(Path { corners, polys })
    }

    /// [`shortest_path`](Self::shortest_path) between two positions that
    /// need not be exactly on the mesh: each is first moved to the nearest
    /// point of it within `snap_distance`, and `QueryError::OffMesh` says
    /// there was none.
    pub fn path_between(
        &self,
        start: Vector3,
        goal: Vector3,
        snap_distance: f32,
    ) -> Result<Path, QueryError> {
        if !is_finite(start) || !is_finite(goal) {
            return Err(QueryError::NonFinite);
        }
        let start = self
            .nearest_point(start, snap_distance)
            .ok_or(QueryError::OffMesh)?;
        let goal = self
            .nearest_point(goal, snap_distance)
            .ok_or(QueryError::OffMesh)?;
        self.shortest_path(start, goal)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f32, z: f32) -> Vector3 {
        Vector3::new(x, 0.0, z)
    }

    /// An L-shaped room of three squares: round the inside corner, the
    /// string touches exactly that corner.
    #[test]
    fn the_string_bends_at_the_inside_corner() {
        let vertices = vec![
            v(0.0, 0.0),
            v(1.0, 0.0),
            v(2.0, 0.0),
            v(0.0, 1.0),
            v(1.0, 1.0),
            v(2.0, 1.0),
            v(0.0, 2.0),
            v(1.0, 2.0),
        ];
        let mesh = NavMesh::from_polygons(
            vertices,
            &[vec![0, 1, 4, 3], vec![1, 2, 5, 4], vec![3, 4, 7, 6]],
        )
        .unwrap();
        let start = mesh.nearest_point(v(1.9, 0.1), 0.1).unwrap();
        let goal = mesh.nearest_point(v(0.9, 1.9), 0.1).unwrap();
        let path = mesh.shortest_path(start, goal).unwrap();
        let points: Vec<Vector3> = path.corners.iter().map(|c| c.position).collect();
        assert_eq!(points, vec![v(1.9, 0.1), v(1.0, 1.0), v(0.9, 1.9)]);
        assert_eq!(path.polys.polys, vec![PolyId(1), PolyId(0), PolyId(2)]);
        let exact = v(1.9, 0.1).distance_to(v(1.0, 1.0)) + v(1.0, 1.0).distance_to(v(0.9, 1.9));
        assert!((path.length() - exact).abs() < 1e-6);
        // Within sight of each other there is no corner at all.
        let goal = mesh.nearest_point(v(0.1, 0.9), 0.1).unwrap();
        assert_eq!(mesh.shortest_path(start, goal).unwrap().corners.len(), 2);
    }

    /// A zigzag of portals against brute force: the string's length equals
    /// the shortest of all paths that cross each portal at one of 41 evenly
    /// spaced points, to within what that spacing can cost.
    #[test]
    fn the_string_is_the_shortest_way_through_the_portals() {
        let mut rng = threers_math::Rng::new(8);
        for _ in 0..200 {
            let count = 1 + rng.below(6);
            let portals: Vec<(Vector3, Vector3)> = (0..count)
                .map(|i| {
                    let z = 1.0 + i as f32;
                    let centre = rng.range(-2.0, 2.0);
                    let half = rng.range(0.1, 1.5);
                    // Walking towards +z, drawn up the page with x to the
                    // right, the left hand is at the lower x.
                    (v(centre - half, z), v(centre + half, z))
                })
                .collect();
            let start = v(rng.range(-2.0, 2.0), 0.0);
            let end = v(rng.range(-2.0, 2.0), count as f32 + 1.0);
            let mut points = vec![start];
            points.extend(funnel(start, end, &portals).into_iter().map(|c| c.0));
            points.push(end);
            let pulled: f32 = points.windows(2).map(|w| w[0].distance_to(w[1])).sum();

            const STEPS: usize = 40;
            let mut best = vec![0.0f32; 1];
            let mut previous = vec![start];
            for &(l, r) in &portals {
                let here: Vec<Vector3> = (0..=STEPS)
                    .map(|i| l.lerp(r, i as f32 / STEPS as f32))
                    .collect();
                best = here
                    .iter()
                    .map(|&q| {
                        previous
                            .iter()
                            .zip(&best)
                            .map(|(&p, &d)| d + p.distance_to(q))
                            .fold(f32::INFINITY, f32::min)
                    })
                    .collect();
                previous = here;
            }
            let brute = previous
                .iter()
                .zip(&best)
                .map(|(&p, &d)| d + p.distance_to(end))
                .fold(f32::INFINITY, f32::min);
            assert!(
                pulled <= brute + 1e-4,
                "pulled {pulled}, brute force {brute}"
            );
            assert!(
                pulled >= brute - 0.02,
                "pulled {pulled}, brute force {brute}"
            );
        }
    }
}
