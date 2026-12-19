//! What the builder needs to know about the agent and the voxel grid.

use crate::error::BuildError;

/// The agent a mesh is built for, and how finely the level is sampled.
///
/// All lengths are in world units. The mesh that comes out is for one agent
/// size: its edges already sit an agent radius away from walls, so a path's
/// corners can be walked through by the agent's centre.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NavMeshConfig {
    /// Side of a voxel column on the ground plane. Walls are located to
    /// within a cell, so a third to a half of the agent radius is usual:
    /// finer costs memory and time with the square of the ratio, coarser
    /// closes doorways the agent would have fitted through.
    pub cell_size: f32,
    /// Height of a voxel. Step heights and head room are measured in these,
    /// so it wants to be well under `max_climb`; half the cell size is usual.
    pub cell_height: f32,
    /// The agent is a vertical cylinder of this radius. The walkable area is
    /// pulled back from every wall and every drop by at least this much.
    pub agent_radius: f32,
    /// Head room: a floor with less than this above it is not walkable.
    pub agent_height: f32,
    /// The tallest step the agent takes in its stride. Two floors whose
    /// heights differ by no more than this where they meet are joined; a
    /// taller rise is a wall and a taller fall is a ledge.
    pub max_climb: f32,
    /// The steepest ground the agent stands on, in radians from horizontal.
    pub max_slope: f32,
    /// Patches of walkable ground smaller than this, in square world units,
    /// and joined to nothing else are dropped: the tops of crates, the gaps
    /// between furniture.
    pub min_region_area: f32,
    /// How far, in world units, a straightened edge may stand in from the
    /// voxel outline it replaces. The straightening only ever gives ground
    /// up and never takes any from a wall, so this trades walkable area for
    /// fewer polygons. About one cell is usual; 0 keeps every voxel step.
    pub max_edge_error: f32,
    /// The most corners a polygon may have, 3 to 12. Six is Recast's habit:
    /// fewer and larger polygons make the path search cheaper.
    pub max_verts_per_poly: usize,
}

impl Default for NavMeshConfig {
    /// A person about 1.8 units tall and 0.8 wide, on a 0.2-unit grid,
    /// climbing ordinary stairs and 45° slopes.
    fn default() -> Self {
        Self {
            cell_size: 0.2,
            cell_height: 0.1,
            agent_radius: 0.4,
            agent_height: 1.8,
            max_climb: 0.4,
            max_slope: std::f32::consts::FRAC_PI_4,
            min_region_area: 1.0,
            max_edge_error: 0.2,
            max_verts_per_poly: 6,
        }
    }
}

/// The agent's measurements in voxels, as the grid stages use them.
#[derive(Clone, Copy, Debug)]
pub(crate) struct VoxelAgent {
    /// Head room in cells, rounded up: at least this many free cells above
    /// a floor.
    pub height: u32,
    /// Step height in cells, rounded down: a step of exactly this many cells
    /// is taken.
    pub climb: u32,
    /// Islands with fewer cells than this are dropped.
    pub min_region_cells: usize,
}

impl NavMeshConfig {
    /// Checks every setting, so the stages after it can divide by them.
    pub fn validate(&self) -> Result<(), BuildError> {
        let positive = |v: f32| v.is_finite() && v > 0.0;
        let non_negative = |v: f32| v.is_finite() && v >= 0.0;
        if !positive(self.cell_size) {
            return Err(BuildError::InvalidConfig("cell_size must be positive"));
        }
        if !positive(self.cell_height) {
            return Err(BuildError::InvalidConfig("cell_height must be positive"));
        }
        if !non_negative(self.agent_radius) {
            return Err(BuildError::InvalidConfig(
                "agent_radius must not be negative",
            ));
        }
        if !positive(self.agent_height) {
            return Err(BuildError::InvalidConfig("agent_height must be positive"));
        }
        if !non_negative(self.max_climb) {
            return Err(BuildError::InvalidConfig("max_climb must not be negative"));
        }
        if self.max_climb >= self.agent_height {
            return Err(BuildError::InvalidConfig(
                "max_climb must be less than agent_height",
            ));
        }
        if !(self.max_slope.is_finite()
            && self.max_slope >= 0.0
            && self.max_slope < std::f32::consts::FRAC_PI_2)
        {
            return Err(BuildError::InvalidConfig("max_slope must be in [0, pi/2)"));
        }
        if !non_negative(self.min_region_area) {
            return Err(BuildError::InvalidConfig(
                "min_region_area must not be negative",
            ));
        }
        if !non_negative(self.max_edge_error) {
            return Err(BuildError::InvalidConfig(
                "max_edge_error must not be negative",
            ));
        }
        if !(3..=12).contains(&self.max_verts_per_poly) {
            return Err(BuildError::InvalidConfig(
                "max_verts_per_poly must be 3 to 12",
            ));
        }
        if self.agent_radius / self.cell_size > 256.0 {
            return Err(BuildError::InvalidConfig(
                "agent_radius is more than 256 cells",
            ));
        }
        if self.agent_height / self.cell_height > 65536.0 {
            return Err(BuildError::InvalidConfig(
                "agent_height is more than 65536 cells",
            ));
        }
        Ok(())
    }

    /// The agent in cells. The small bias keeps a height that is a whole
    /// number of cells in decimal (0.4 over 0.1) from rounding the wrong way
    /// in binary.
    pub(crate) fn voxel_agent(&self) -> VoxelAgent {
        let height = (self.agent_height / self.cell_height - 1e-3)
            .ceil()
            .max(1.0) as u32;
        let climb = (self.max_climb / self.cell_height + 1e-3).floor().max(0.0) as u32;
        let cells = self.min_region_area / (self.cell_size * self.cell_size);
        VoxelAgent {
            height,
            climb: climb.min(height.saturating_sub(1)),
            min_region_cells: (cells - 1e-3).ceil().max(0.0) as usize,
        }
    }
}
