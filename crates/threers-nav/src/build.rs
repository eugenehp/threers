//! From a triangle soup to a navigation mesh: the stages in order.

use crate::compact::OpenField;
use crate::config::NavMeshConfig;
use crate::contour::build_contours;
use crate::erode::erode;
use crate::error::BuildError;
use crate::filter::{filter_ledges, filter_low_ceilings, filter_low_obstacles};
use crate::geom::is_finite;
use crate::heightfield::Heightfield;
use crate::mesh::NavMesh;
use crate::polymesh::build_polymesh;
use crate::region::build_regions;
use threers_math::Vector3;

/// The most cells the ground grid may have: 64 million, about 2 GB of
/// columns at worst. A level that needs more wants a larger cell size, or
/// cutting into tiles, which this builder does not do.
const MAX_CELLS: u64 = 1 << 26;
/// The most cells high the grid may be, which keeps heights well inside
/// the 32-bit integers they are stored in.
const MAX_HEIGHT: u64 = 1 << 24;

impl NavMesh {
    /// Builds the mesh an agent of the configured size can walk on from the
    /// level's triangles.
    ///
    /// `indices` are triples into `vertices`, y is up, and a triangle is
    /// ground only when its front faces up: wound counter-clockwise seen
    /// from above, as three.js winds front faces, and no steeper than
    /// `max_slope`. Every triangle is an obstacle whichever way it faces.
    ///
    /// The stages: rasterize into voxel spans; mark which span tops can be
    /// stood on (slope, kerbs, ledges, head room); pull the walkable area
    /// back from walls by the agent's radius; cut it into regions; outline
    /// and straighten them; triangulate and merge into convex polygons.
    ///
    /// What the result promises, on the ground plane: no point of the mesh
    /// is closer than the agent's radius to geometry the agent cannot walk
    /// over at that spot, and the mesh reaches to within about two and a
    /// half cells plus `max_edge_error` of where an exact answer would.
    pub fn build(
        vertices: &[Vector3],
        indices: &[u32],
        config: &NavMeshConfig,
    ) -> Result<Self, BuildError> {
        config.validate()?;
        if indices.is_empty() {
            return Err(BuildError::NoTriangles);
        }
        if !indices.len().is_multiple_of(3) {
            return Err(BuildError::IndexCount(indices.len()));
        }
        if let Some(&index) = indices.iter().find(|&&i| i as usize >= vertices.len()) {
            return Err(BuildError::IndexOutOfRange {
                index,
                vertices: vertices.len(),
            });
        }
        if let Some(vertex) = vertices.iter().position(|&v| !is_finite(v)) {
            return Err(BuildError::NonFiniteVertex { vertex });
        }
        let (cs, ch) = (config.cell_size, config.cell_height);
        let agent = config.voxel_agent();

        // Only vertices that triangles use count towards the bounds.
        let (mut min, mut max) = (
            Vector3::ONE * f32::INFINITY,
            Vector3::ONE * f32::NEG_INFINITY,
        );
        for &i in indices {
            min = min.min(vertices[i as usize]);
            max = max.max(vertices[i as usize]);
        }
        let cells = |extent: f32, size: f32| ((extent / size) as f64 - 1e-4).ceil().max(1.0) as u64;
        let (width, depth, height) = (
            cells(max.x - min.x, cs),
            cells(max.z - min.z, cs),
            // Two more: one below the lowest vertex and one of slack above
            // the highest. Saturating, because an extent no grid could hold
            // has already filled the integer.
            cells(max.y - min.y, ch).saturating_add(2),
        );
        if width.saturating_mul(depth) > MAX_CELLS || height > MAX_HEIGHT {
            return Err(BuildError::GridTooLarge {
                width,
                depth,
                height,
            });
        }
        // One cell of height below the lowest vertex, so the lowest floor
        // is a span with a bottom.
        let origin = Vector3::new(min.x, min.y - ch, min.z);
        let mut hf = Heightfield::new(origin, width as usize, depth as usize, cs, ch);
        let min_up = config.max_slope.cos();
        for &[ia, ib, ic] in indices.as_chunks::<3>().0 {
            let (a, b, c) = (
                vertices[ia as usize],
                vertices[ib as usize],
                vertices[ic as usize],
            );
            let normal = (b - a).cross(c - a);
            let length = normal.length();
            // The thousandth lets a slope of exactly the limit through.
            let walkable = length > 0.0 && normal.y >= (min_up - 1e-3) * length;
            hf.rasterize_triangle(a, b, c, walkable, agent.climb);
        }
        filter_low_obstacles(&mut hf, agent.climb);
        filter_ledges(&mut hf, agent.height, agent.climb);
        filter_low_ceilings(&mut hf, agent.height);

        let mut field = OpenField::build(&hf, agent.height, agent.climb);
        drop(hf);
        erode(
            &mut field,
            config.agent_radius / cs,
            agent.height,
            agent.climb,
        );
        let (regions, count) = build_regions(&field, agent.min_region_cells);
        // Heights are held to half the agent's climb along outlines and
        // across merged polygons: tight enough that a floor and the ramp
        // off it are told apart, loose enough that a flight of steps is one
        // slope.
        let bend = (agent.climb / 2).max(1);
        let contours = build_contours(&field, &regions, count, config.max_edge_error / cs, bend);
        let weld = (agent.climb as i32).max(1);
        let polymesh = build_polymesh(&contours, config.max_verts_per_poly, weld, bend as f64);
        if polymesh.polygons.is_empty() {
            return Err(BuildError::NoWalkableSurface);
        }
        let world = polymesh
            .vertices
            .iter()
            .map(|v| {
                Vector3::new(
                    origin.x + v[0] as f32 * cs,
                    origin.y + v[1] as f32 * ch,
                    origin.z + v[2] as f32 * cs,
                )
            })
            .collect();
        Ok(Self::from_polygons(world, &polymesh.polygons)?)
    }
}
