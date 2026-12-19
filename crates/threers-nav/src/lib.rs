//! Navigation meshes: where an agent can walk, as convex polygons, built
//! from level geometry, with the queries and the crowd steering that go
//! with them. In the manner of Recast and Detour, written from scratch and
//! with no dependencies beyond `threers-math`.
//!
//! # Building
//!
//! [`NavMesh::build`] takes a triangle soup and a [`NavMeshConfig`]
//! describing the agent (radius, height, the step it climbs, the slope it
//! stands on) and goes through the stages Recast made standard:
//!
//! 1. rasterize the triangles into a voxel heightfield of solid spans;
//! 2. decide which span tops are ground: shallow enough, with head room,
//!    not a ledge, and counting low obstacles as steps;
//! 3. pull the ground back from walls and drops by the agent's radius;
//! 4. partition what is left into regions with no holes (the monotone
//!    partition);
//! 5. trace each region's outline and straighten it;
//! 6. triangulate, merge the triangles into convex polygons, and join
//!    polygons that share an edge.
//!
//! Two stages are stricter than Recast's. The erosion measures true
//! distance between cells and not a chamfer approximation, and the
//! straightening only ever cuts ground off, never adds any; together they
//! make the radius a guarantee and not an average: on the ground plane, no
//! point of the mesh is nearer than the agent's radius to anything that
//! blocks it.
//!
//! # Queries
//!
//! On a [`NavMesh`]: [`nearest_point`](NavMesh::nearest_point),
//! [`find_path`](NavMesh::find_path) (A* over polygons),
//! [`string_pull`](NavMesh::string_pull) (the funnel algorithm, giving the
//! corners of the shortest path through those polygons),
//! [`shortest_path`](NavMesh::shortest_path) (the two together),
//! [`raycast`](NavMesh::raycast) and
//! [`move_along_surface`](NavMesh::move_along_surface) (straight lines over
//! the surface), [`random_point`](NavMesh::random_point) and
//! [`random_reachable_point`](NavMesh::random_reachable_point).
//! [`add_off_mesh_link`](NavMesh::add_off_mesh_link) joins two points of
//! the mesh by something that is not walking, and the path search treats
//! it as one more edge.
//!
//! # Crowds
//!
//! A [`Crowd`] moves many agents at once: each follows its path, they
//! avoid one another by optimal reciprocal collision avoidance, and no two
//! ever overlap.
//!
//! # Example
//!
//! ```
//! use threers_math::Vector3;
//! use threers_nav::{NavMesh, NavMeshConfig};
//!
//! // A 20 x 20 floor, two triangles wound counter-clockwise seen from above.
//! let v = Vector3::new;
//! let vertices = [v(0.0, 0.0, 0.0), v(0.0, 0.0, 20.0), v(20.0, 0.0, 20.0), v(20.0, 0.0, 0.0)];
//! let mesh = NavMesh::build(&vertices, &[0, 1, 2, 0, 2, 3], &NavMeshConfig::default())?;
//!
//! let path = mesh.path_between(v(2.0, 0.0, 2.0), v(18.0, 0.0, 15.0), 0.5)?;
//! // Nothing in the way: a start, an end, and the straight line between.
//! assert_eq!(path.corners.len(), 2);
//! assert!((path.length() - 16.0f32.hypot(13.0)).abs() < 1e-3);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # What is not here
//!
//! The mesh is built in one piece: no tiles, no rebuilding part of it when
//! a door closes. Polygons carry no area types or per-agent costs. There
//! is no detail mesh, so the height of a point on a polygon is interpolated
//! from the polygon's corners and can be out by up to the agent's climb
//! where the ground steps.

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeExample;

mod agent;
mod build;
mod compact;
mod config;
mod contact;
mod contour;
mod crowd;
mod erode;
mod error;
mod filter;
mod funnel;
mod geom;
mod heightfield;
mod links;
mod mesh;
mod orca;
mod polymesh;
mod query;
mod raycast;
mod region;
mod sample;
mod steer;

pub use agent::{Agent, AgentId, AgentParams, AgentState};
pub use config::NavMeshConfig;
pub use crowd::Crowd;
pub use error::{BuildError, CrowdError, LinkError, MeshError, QueryError};
pub use funnel::{Corner, CornerKind, Path};
pub use links::{LinkHop, LinkId, LinkSpec, OffMeshLink};
pub use mesh::{NavMesh, NavPoint, Poly, PolyId};
pub use query::PolyPath;
pub use raycast::RayHit;
