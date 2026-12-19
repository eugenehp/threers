//! Straight lines over the surface: how far one goes before a wall, and
//! moving a point along the mesh so that it slides on the walls it meets.

use crate::error::QueryError;
use crate::geom::{dist_xz, is_finite};
use crate::mesh::{NavMesh, NavPoint, PolyId};
use threers_math::Vector3;

/// Where a ray over the surface stopped.
#[derive(Debug, Clone, PartialEq)]
pub struct RayHit {
    /// How far along the ray, 0 to 1, it got: 1 if it reached its end.
    pub t: f32,
    /// Where it stopped, on the surface.
    pub position: Vector3,
    /// The polygon it stopped on.
    pub poly: PolyId,
    /// The wall it stopped at, as the wall's two ends with the walkable
    /// ground on the left; `None` if it reached its end.
    pub wall: Option<(Vector3, Vector3)>,
    /// Every polygon it passed over, first to last.
    pub visited: Vec<PolyId>,
}

impl RayHit {
    /// The unit normal of the wall that was hit, on the ground plane and
    /// pointing back into the walkable area.
    pub fn normal(&self) -> Option<Vector3> {
        self.wall
            .map(|(a, b)| Vector3::new(-(b.z - a.z), 0.0, b.x - a.x).normalize())
    }
}

impl NavMesh {
    /// Follows the straight line from `start` towards `end` on the ground
    /// plane, from polygon to neighbouring polygon, until it reaches `end`
    /// or an edge with no neighbour.
    ///
    /// The ray is a line of sight for something walking: it follows the
    /// surface up and down slopes and steps, and what stops it is the edge
    /// of the walkable area. Off-mesh links are not followed. `end`'s
    /// height is ignored.
    pub fn raycast(&self, start: NavPoint, end: Vector3) -> Result<RayHit, QueryError> {
        let mut poly = self.index(start.poly)?;
        if !is_finite(start.position) || !is_finite(end) {
            return Err(QueryError::NonFinite);
        }
        let from = start.position;
        // In double precision: the choice between two edges reached at the
        // same moment turns on differences that single precision loses.
        let (fx, fz) = (from.x as f64, from.z as f64);
        let (dx, dz) = (end.x as f64 - fx, end.z as f64 - fz);
        let at = |t: f64| Vector3::new((fx + dx * t) as f32, from.y, (fz + dz * t) as f32);
        // Vertices are single precision, so three of them meant to be in
        // one straight line miss it by about a ten-millionth of their
        // size. Two edges are reached "at the same moment" when the ray is
        // within a hundred times that of both.
        let tolerance = 1e-5 * (1.0 + fx.abs().max(fz.abs()) + dx.hypot(dz));
        // An edge's start and direction, its length, the start's signed
        // distance from its line times that length (positive inside), and
        // what that gains per unit of t.
        let line = |poly: usize, e: usize| {
            let (a, b) = self.edge(poly, e);
            let (ax, az) = (a.x as f64, a.z as f64);
            let (ex, ez) = (b.x as f64 - ax, b.z as f64 - az);
            let offset = ex * (fz - az) - ez * (fx - ax);
            let gain = ex * dz - ez * dx;
            (ax, az, ex, ez, ex.hypot(ez), offset, gain)
        };
        let mut visited = vec![start.poly];
        let mut t = 0.0f64;
        // A straight line passes over a convex polygon once; the bound
        // only guards against a mesh whose neighbours are inconsistent.
        for _ in 0..=self.polys.len() {
            // When the ray leaves this polygon: the first moment it is
            // behind the line of any edge it is heading out through. Edges
            // it is heading in through are ignored, so a start that
            // rounding put a hair outside its polygon does no harm.
            let mut leaves = f64::INFINITY;
            for e in 0..self.corners(poly) {
                let (.., length, offset, gain) = line(poly, e);
                if length > 0.0 && gain < 0.0 {
                    leaves = leaves.min((offset / -gain).max(t));
                }
            }
            if leaves >= 1.0 {
                return Ok(RayHit {
                    t: 1.0,
                    position: self.closest_on(poly, at(1.0)),
                    poly: PolyId(poly as u32),
                    wall: None,
                    visited,
                });
            }
            // Which edge it leaves by. A polygon can have several edges in
            // one straight line (where three polygons meet), and two edges
            // meet at every corner; the ray reaches the lines of all of
            // those at once, to within rounding. The edge it passes
            // through is the one whose span holds the crossing point, so
            // of the edges whose lines the ray has reached, the one the
            // crossing point is least far off the end of is taken.
            let crossing = (fx + dx * leaves, fz + dz * leaves);
            let mut exit: Option<(f64, f64, usize)> = None;
            for e in 0..self.corners(poly) {
                let (ax, az, ex, ez, length, offset, gain) = line(poly, e);
                if length <= 0.0 || gain >= 0.0 || offset + gain * leaves > tolerance * length {
                    continue;
                }
                let along = ((crossing.0 - ax) * ex + (crossing.1 - az) * ez) / length;
                let outside = (-along).max(along - length);
                let outside = if outside <= tolerance { 0.0 } else { outside };
                let reach = offset / -gain;
                if exit.is_none_or(|(least, first, _)| {
                    outside < least || (outside == least && reach < first)
                }) {
                    exit = Some((outside, reach, e));
                }
            }
            let Some((_, _, e)) = exit else { break };
            t = leaves;
            match self.polys[poly].neighbours[e] {
                Some(next) => {
                    poly = next.0 as usize;
                    visited.push(next);
                }
                None => {
                    return Ok(RayHit {
                        t: t as f32,
                        position: self.closest_on(poly, at(t)),
                        poly: PolyId(poly as u32),
                        wall: Some(self.edge(poly, e)),
                        visited,
                    });
                }
            }
        }
        Ok(RayHit {
            t: t as f32,
            position: self.closest_on(poly, at(t)),
            poly: PolyId(poly as u32),
            wall: None,
            visited,
        })
    }

    /// Moves a point of the mesh towards `target` in a straight line on the
    /// ground plane, sliding along any wall in the way, and returns where
    /// it ends up with the polygons it passed over.
    ///
    /// On meeting a wall the rest of the move is projected onto the wall's
    /// direction and continued, up to four times (a corner between two
    /// walls takes two). The point never leaves the mesh.
    pub fn move_along_surface(
        &self,
        start: NavPoint,
        target: Vector3,
    ) -> Result<(NavPoint, Vec<PolyId>), QueryError> {
        self.index(start.poly)?;
        if !is_finite(start.position) || !is_finite(target) {
            return Err(QueryError::NonFinite);
        }
        let mut at = start;
        let mut target = target;
        let mut visited = vec![start.poly];
        for _ in 0..4 {
            let hit = self.raycast(at, target)?;
            for &id in &hit.visited[1..] {
                if visited.last() != Some(&id) {
                    visited.push(id);
                }
            }
            at = NavPoint {
                poly: hit.poly,
                position: hit.position,
            };
            let Some((a, b)) = hit.wall else { break };
            let length = dist_xz(a, b);
            if length <= 0.0 {
                break;
            }
            // What is left of the move, along the wall.
            let (ux, uz) = ((b.x - a.x) / length, (b.z - a.z) / length);
            let along = (target.x - at.position.x) * ux + (target.z - at.position.z) * uz;
            if along.abs() <= 1e-6 {
                break;
            }
            // Start the slide a hair inside the wall, or rounding decides
            // whether the next ray is already through it.
            let nudge = 1e-4f32.min(length * 0.01);
            let inside = Vector3::new(
                at.position.x - uz * nudge,
                at.position.y,
                at.position.z + ux * nudge,
            );
            if self.contains_within(hit.poly.0 as usize, inside, 0.0) {
                at.position = self.closest_on(hit.poly.0 as usize, inside);
            }
            target = Vector3::new(
                at.position.x + ux * along,
                target.y,
                at.position.z + uz * along,
            );
        }
        Ok((at, visited))
    }
}
