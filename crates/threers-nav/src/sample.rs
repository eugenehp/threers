//! Random points of the mesh.

use crate::error::QueryError;
use crate::mesh::{NavMesh, NavPoint, PolyId};
use threers_math::{Rng, Vector3};

impl NavMesh {
    /// A point drawn uniformly, by ground area, from the whole mesh,
    /// reachable or not. `None` for a mesh with no polygons.
    pub fn random_point(&self, rng: &mut Rng) -> Option<NavPoint> {
        let all: Vec<usize> = (0..self.polys.len()).collect();
        self.random_point_among(&all, rng)
    }

    /// A point drawn uniformly, by ground area, from everything that can
    /// be reached from `start` by walking and by off-mesh links taken in
    /// the direction they allow.
    pub fn random_reachable_point(
        &self,
        start: NavPoint,
        rng: &mut Rng,
    ) -> Result<NavPoint, QueryError> {
        let reachable = self.reachable_from(self.index(start.poly)?);
        // The start's own polygon is always there to draw from.
        self.random_point_among(&reachable, rng)
            .ok_or(QueryError::UnknownPolygon(start.poly))
    }

    /// Every polygon that can be reached from `start`, itself included.
    pub fn reachable_polygons(&self, start: PolyId) -> Result<Vec<PolyId>, QueryError> {
        Ok(self
            .reachable_from(self.index(start)?)
            .into_iter()
            .map(|p| PolyId(p as u32))
            .collect())
    }

    fn reachable_from(&self, start: usize) -> Vec<usize> {
        let mut seen = vec![false; self.polys.len()];
        seen[start] = true;
        let mut order = vec![start];
        let mut next = 0;
        while next < order.len() {
            let poly = order[next];
            next += 1;
            let walked = self.polys[poly]
                .neighbours
                .iter()
                .flatten()
                .map(|n| n.0 as usize);
            let linked = self.links_from[poly]
                .iter()
                .filter_map(|&hop| self.hop_ends(hop))
                .map(|(_, to)| to.poly.0 as usize);
            for to in walked.chain(linked) {
                if !seen[to] {
                    seen[to] = true;
                    order.push(to);
                }
            }
        }
        order
    }

    /// A polygon chosen in proportion to its area, then a triangle of its
    /// fan likewise, then a point uniform in the triangle.
    fn random_point_among(&self, polys: &[usize], rng: &mut Rng) -> Option<NavPoint> {
        let total: f32 = polys.iter().map(|&p| self.areas[p]).sum();
        let mut pick = rng.f32() * total;
        let mut poly = *polys.last()?;
        for &p in polys {
            if pick < self.areas[p] {
                poly = p;
                break;
            }
            pick -= self.areas[p];
        }
        let a = self.point(poly, 0);
        let fan = |i: usize| (self.point(poly, i), self.point(poly, i + 1));
        let area = |i: usize| crate::geom::cross_xz(a, fan(i).0, fan(i).1).max(0.0);
        let count = self.corners(poly);
        let mut pick = rng.f32() * (1..count - 1).map(area).sum::<f32>();
        let mut triangle = count - 2;
        for i in 1..count - 1 {
            if pick < area(i) {
                triangle = i;
                break;
            }
            pick -= area(i);
        }
        let (b, c) = fan(triangle);
        // The square root makes the density uniform: without it points
        // crowd towards a.
        let (r, s) = (rng.f32().sqrt(), rng.f32());
        let position: Vector3 = a * (1.0 - r) + b * (r * (1.0 - s)) + c * (r * s);
        Some(NavPoint {
            poly: PolyId(poly as u32),
            position,
        })
    }
}
