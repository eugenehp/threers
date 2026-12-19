//! The navigation mesh itself: convex polygons that know their neighbours.

use crate::error::{MeshError, QueryError};
use crate::geom::{cross_xz, dist_xz, is_finite, segment_param_xz};
use crate::links::{LinkHop, OffMeshLink};
use std::collections::HashMap;
use threers_math::{Box3, Vector3};

/// A polygon of a [`NavMesh`], by its position in the mesh.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PolyId(pub u32);

/// A convex polygon of walkable ground.
#[derive(Debug, Clone, PartialEq)]
pub struct Poly {
    /// Indices into [`NavMesh::vertices`], wound so that, drawing x to the
    /// right and z up, they run counter-clockwise.
    pub vertices: Vec<u32>,
    /// For each edge, from `vertices[i]` to the vertex after it, the polygon
    /// on the other side. `None` is a wall: the edge of the walkable area.
    pub neighbours: Vec<Option<PolyId>>,
}

/// A position known to be on the mesh, with the polygon it is on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NavPoint {
    pub poly: PolyId,
    pub position: Vector3,
}

/// Walkable ground as convex polygons joined edge to edge, with off-mesh
/// links between them.
///
/// Built from level geometry by [`NavMesh::build`] or handed over ready
/// made to [`NavMesh::from_polygons`]. Positions are y-up; the polygons are
/// laid out on the ground plane and may slope and overlap in height (a
/// bridge over a road is two sets of polygons).
#[derive(Debug, Clone)]
pub struct NavMesh {
    pub(crate) vertices: Vec<Vector3>,
    pub(crate) polys: Vec<Poly>,
    /// Ground-plane area of each polygon.
    pub(crate) areas: Vec<f32>,
    pub(crate) bounds: Vec<Box3>,
    pub(crate) links: Vec<OffMeshLink>,
    /// The links that can be taken from each polygon.
    pub(crate) links_from: Vec<Vec<LinkHop>>,
}

impl NavMesh {
    /// A mesh from convex polygons given as lists of vertex indices.
    ///
    /// Either winding is accepted. Two polygons are neighbours when they
    /// use the same two vertex indices for an edge, so vertices must be
    /// shared and not duplicated; a polygon's edge that only passes through
    /// another's corner is a wall on both sides.
    pub fn from_polygons(vertices: Vec<Vector3>, polygons: &[Vec<u32>]) -> Result<Self, MeshError> {
        if let Some(vertex) = vertices.iter().position(|&v| !is_finite(v)) {
            return Err(MeshError::NonFiniteVertex { vertex });
        }
        let mut polys = Vec::with_capacity(polygons.len());
        let mut areas = Vec::with_capacity(polygons.len());
        let mut bounds = Vec::with_capacity(polygons.len());
        for (polygon, indices) in polygons.iter().enumerate() {
            if indices.len() < 3 {
                return Err(MeshError::TooFewVertices { polygon });
            }
            if let Some(&index) = indices.iter().find(|&&i| i as usize >= vertices.len()) {
                return Err(MeshError::VertexOutOfRange { polygon, index });
            }
            let mut indices = indices.clone();
            let n = indices.len();
            let at = |indices: &[u32], i: usize| vertices[indices[i % n] as usize];
            let area2 = |indices: &[u32]| -> f64 {
                (0..n)
                    .map(|i| {
                        let (p, q) = (at(indices, i), at(indices, i + 1));
                        p.x as f64 * q.z as f64 - q.x as f64 * p.z as f64
                    })
                    .sum()
            };
            if area2(&indices) < 0.0 {
                indices.reverse();
            }
            let area = (area2(&indices) * 0.5) as f32;
            let mut perimeter = 0.0;
            let mut convex = true;
            for i in 0..n {
                let (a, b, c) = (at(&indices, i), at(&indices, i + 1), at(&indices, i + 2));
                perimeter += dist_xz(a, b);
                // Straight corners are allowed, and so is the rounding of a
                // corner that was meant to be straight.
                convex &= cross_xz(a, b, c) >= -1e-4 * dist_xz(a, b) * dist_xz(b, c);
            }
            if area <= 1e-9 * perimeter * perimeter || area.is_nan() {
                return Err(MeshError::Degenerate { polygon });
            }
            // Turning the same way at every corner is not enough: a star
            // drawn in one stroke does that, twice round. In a convex
            // polygon every corner is also on the inner side of every edge.
            convex &= (0..n).all(|e| {
                let (a, b) = (at(&indices, e), at(&indices, e + 1));
                (0..n).all(|i| cross_xz(a, b, at(&indices, i)) >= -1e-4 * dist_xz(a, b) * perimeter)
            });
            if !convex {
                return Err(MeshError::NotConvex { polygon });
            }
            let points: Vec<Vector3> = indices.iter().map(|&i| vertices[i as usize]).collect();
            bounds.push(Box3::from_points(&points));
            areas.push(area);
            polys.push(Poly {
                neighbours: vec![None; n],
                vertices: indices,
            });
        }
        let mut edges: HashMap<(u32, u32), (usize, usize)> = HashMap::new();
        for (p, poly) in polys.iter().enumerate() {
            let n = poly.vertices.len();
            for e in 0..n {
                let key = (poly.vertices[e], poly.vertices[(e + 1) % n]);
                if let Some(&(other, _)) = edges.get(&key) {
                    return Err(MeshError::EdgeSharedTwice { polygon: p, other });
                }
                edges.insert(key, (p, e));
            }
        }
        for (&(u, v), &(p, e)) in &edges {
            if let Some(&(q, _)) = edges.get(&(v, u)) {
                polys[p].neighbours[e] = Some(PolyId(q as u32));
            }
        }
        let links_from = vec![Vec::new(); polys.len()];
        Ok(Self {
            vertices,
            polys,
            areas,
            bounds,
            links: Vec::new(),
            links_from,
        })
    }

    pub fn vertices(&self) -> &[Vector3] {
        &self.vertices
    }

    pub fn polygon_count(&self) -> usize {
        self.polys.len()
    }

    /// Every polygon id, in order.
    pub fn polygon_ids(&self) -> impl Iterator<Item = PolyId> + use<> {
        (0..self.polys.len() as u32).map(PolyId)
    }

    pub fn polygon(&self, id: PolyId) -> Option<&Poly> {
        self.polys.get(id.0 as usize)
    }

    /// The corners of a polygon, in its winding order. Empty for an id the
    /// mesh does not have.
    pub fn polygon_points(&self, id: PolyId) -> Vec<Vector3> {
        self.polygon(id).map_or_else(Vec::new, |p| {
            p.vertices
                .iter()
                .map(|&v| self.vertices[v as usize])
                .collect()
        })
    }

    /// The area a polygon covers on the ground plane; 0 for an unknown id.
    pub fn polygon_area(&self, id: PolyId) -> f32 {
        self.areas.get(id.0 as usize).copied().unwrap_or(0.0)
    }

    /// The ground-plane area of the whole mesh.
    pub fn area(&self) -> f32 {
        self.areas.iter().sum()
    }

    /// Every wall: the polygon edges with nothing on the other side, each
    /// with the walkable ground on its left.
    pub fn walls(&self) -> impl Iterator<Item = (Vector3, Vector3)> + '_ {
        self.polys.iter().enumerate().flat_map(move |(p, poly)| {
            (0..poly.vertices.len())
                .filter(|&e| poly.neighbours[e].is_none())
                .map(move |e| self.edge(p, e))
        })
    }

    /// Whether a point is over a polygon, ignoring height.
    pub fn contains(&self, id: PolyId, p: Vector3) -> bool {
        (id.0 as usize) < self.polys.len() && self.contains_within(id.0 as usize, p, 1e-5)
    }

    /// The point of a polygon nearest to `p` on the ground plane, at the
    /// polygon's height there: straight down (or up) from `p` when it is
    /// over the polygon, otherwise on its nearest edge.
    pub fn closest_point_on_polygon(&self, id: PolyId, p: Vector3) -> Result<Vector3, QueryError> {
        let poly = self.index(id)?;
        if !is_finite(p) {
            return Err(QueryError::NonFinite);
        }
        Ok(self.closest_on(poly, p))
    }

    /// The height of a polygon's surface at the ground position of `p`,
    /// which is clamped to the polygon first.
    pub fn height_at(&self, id: PolyId, p: Vector3) -> Result<f32, QueryError> {
        self.closest_point_on_polygon(id, p).map(|q| q.y)
    }

    pub(crate) fn index(&self, id: PolyId) -> Result<usize, QueryError> {
        if (id.0 as usize) < self.polys.len() {
            Ok(id.0 as usize)
        } else {
            Err(QueryError::UnknownPolygon(id))
        }
    }

    pub(crate) fn point(&self, poly: usize, corner: usize) -> Vector3 {
        let vertices = &self.polys[poly].vertices;
        self.vertices[vertices[corner % vertices.len()] as usize]
    }

    /// The two ends of an edge, in winding order.
    pub(crate) fn edge(&self, poly: usize, edge: usize) -> (Vector3, Vector3) {
        (self.point(poly, edge), self.point(poly, edge + 1))
    }

    pub(crate) fn corners(&self, poly: usize) -> usize {
        self.polys[poly].vertices.len()
    }

    /// Inside, or outside by no more than `slack` world units.
    pub(crate) fn contains_within(&self, poly: usize, p: Vector3, slack: f32) -> bool {
        (0..self.corners(poly)).all(|e| {
            let (a, b) = self.edge(poly, e);
            cross_xz(a, b, p) >= -slack * dist_xz(a, b)
        })
    }

    pub(crate) fn closest_on(&self, poly: usize, p: Vector3) -> Vector3 {
        if self.contains_within(poly, p, 0.0)
            && let Some(y) = self.surface_height(poly, p)
        {
            return Vector3::new(p.x, y, p.z);
        }
        let mut best = (f32::INFINITY, self.point(poly, 0));
        for e in 0..self.corners(poly) {
            let (a, b) = self.edge(poly, e);
            let q = a.lerp(b, segment_param_xz(p, a, b));
            let d = crate::geom::dist_xz_sq(p, q);
            if d < best.0 {
                best = (d, q);
            }
        }
        best.1
    }

    /// The height over `p` of the fan of triangles from the polygon's first
    /// corner, if `p` is over one of them.
    fn surface_height(&self, poly: usize, p: Vector3) -> Option<f32> {
        let a = self.point(poly, 0);
        for i in 1..self.corners(poly) - 1 {
            let (b, c) = (self.point(poly, i), self.point(poly, i + 1));
            let whole = cross_xz(a, b, c);
            if whole <= 0.0 {
                continue;
            }
            let (wa, wb, wc) = (
                cross_xz(p, b, c) / whole,
                cross_xz(a, p, c) / whole,
                cross_xz(a, b, p) / whole,
            );
            if wa >= -1e-4 && wb >= -1e-4 && wc >= -1e-4 {
                return Some(wa * a.y + wb * b.y + wc * c.y);
            }
        }
        None
    }

    /// The edge of `from` that leads to `to`.
    pub(crate) fn edge_to(&self, from: usize, to: usize) -> Option<usize> {
        self.polys[from]
            .neighbours
            .iter()
            .position(|&n| n == Some(PolyId(to as u32)))
    }
}
