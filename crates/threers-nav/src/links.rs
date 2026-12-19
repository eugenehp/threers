//! Off-mesh links: ways between two points of the mesh that are not walked
//! (a jump down, a ladder, a teleporter). To the path search a link is one
//! more edge of the polygon graph; to whatever moves the agent it is a pair
//! of points and a tag saying what to play between them.

use crate::error::LinkError;
use crate::geom::is_finite;
use crate::mesh::{NavMesh, NavPoint};
use threers_math::Vector3;

/// An off-mesh link of a [`NavMesh`], by the order it was added in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LinkId(pub u32);

/// A link to add.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LinkSpec {
    pub start: Vector3,
    pub end: Vector3,
    /// How far each end may be from the mesh and still be attached, to the
    /// nearest point of it. A ladder's top is rarely modelled exactly on
    /// the floor.
    pub snap_distance: f32,
    /// Whether it can be taken from the end back to the start. A ladder
    /// can; a jump down cannot.
    pub bidirectional: bool,
    /// What taking the link costs the path search, in the units of walked
    /// distance. `None` is the straight distance between its ends, as if
    /// walked; more makes the search prefer the stairs.
    pub cost: Option<f32>,
    /// Anything the caller wants back when a path uses the link: which
    /// animation, which door.
    pub tag: u32,
}

/// A link attached to the mesh.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OffMeshLink {
    /// Where it leaves the mesh, snapped onto it.
    pub start: NavPoint,
    /// Where it lands.
    pub end: NavPoint,
    pub bidirectional: bool,
    pub cost: f32,
    pub tag: u32,
}

/// One use of a link in a path: which link, and which way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LinkHop {
    pub link: LinkId,
    /// Taken from its end to its start.
    pub reversed: bool,
}

impl NavMesh {
    /// Attaches a link. Both ends must be within the snap distance of the
    /// mesh.
    pub fn add_off_mesh_link(&mut self, spec: LinkSpec) -> Result<LinkId, LinkError> {
        if !is_finite(spec.start) || !is_finite(spec.end) {
            return Err(LinkError::InvalidValue("an end is not finite"));
        }
        if !(spec.snap_distance.is_finite() && spec.snap_distance >= 0.0) {
            return Err(LinkError::InvalidValue(
                "snap_distance must be finite and not negative",
            ));
        }
        if spec.cost.is_some_and(|c| !(c.is_finite() && c >= 0.0)) {
            return Err(LinkError::InvalidValue(
                "cost must be finite and not negative",
            ));
        }
        let start = self
            .nearest_point(spec.start, spec.snap_distance)
            .ok_or(LinkError::StartOffMesh)?;
        let end = self
            .nearest_point(spec.end, spec.snap_distance)
            .ok_or(LinkError::EndOffMesh)?;
        let cost = spec
            .cost
            .unwrap_or_else(|| start.position.distance_to(end.position));
        let id = LinkId(self.links.len() as u32);
        self.links.push(OffMeshLink {
            start,
            end,
            bidirectional: spec.bidirectional,
            cost,
            tag: spec.tag,
        });
        self.links_from[start.poly.0 as usize].push(LinkHop {
            link: id,
            reversed: false,
        });
        if spec.bidirectional {
            self.links_from[end.poly.0 as usize].push(LinkHop {
                link: id,
                reversed: true,
            });
        }
        Ok(id)
    }

    pub fn off_mesh_links(&self) -> &[OffMeshLink] {
        &self.links
    }

    pub fn off_mesh_link(&self, id: LinkId) -> Option<&OffMeshLink> {
        self.links.get(id.0 as usize)
    }

    /// Where a hop leaves the mesh and where it lands, or `None` for a
    /// link the mesh does not have or a one-way link taken backwards.
    pub fn hop_ends(&self, hop: LinkHop) -> Option<(NavPoint, NavPoint)> {
        let link = self.off_mesh_link(hop.link)?;
        match (hop.reversed, link.bidirectional) {
            (false, _) => Some((link.start, link.end)),
            (true, true) => Some((link.end, link.start)),
            (true, false) => None,
        }
    }
}
