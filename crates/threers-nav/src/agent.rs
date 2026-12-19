//! One member of a crowd: what it is, what it is doing, and how it gets
//! itself unstuck.

use crate::error::CrowdError;
use crate::links::LinkHop;
use crate::mesh::{NavPoint, PolyId};
use crate::query::PolyPath;
use threers_math::{Vector2, Vector3};

/// An agent of a [`Crowd`](crate::Crowd). Ids of removed agents are not reused for
/// others.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AgentId {
    pub(crate) slot: u32,
    pub(crate) generation: u32,
}

/// What an agent is and how it steers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AgentParams {
    /// The agent is a disc of this radius to other agents. The mesh was
    /// built for a radius of its own, and that one decides how close to
    /// walls the agent's centre comes.
    pub radius: f32,
    /// Agents whose feet are further apart in height than this ignore each
    /// other: the floor above is not a neighbour.
    pub height: f32,
    pub max_speed: f32,
    /// How many seconds ahead a collision with another agent is avoided.
    /// Longer makes agents give way earlier and more smoothly, and makes
    /// dense crowds more timid.
    pub time_horizon: f32,
    /// Agents further away than this are not considered.
    pub neighbour_distance: f32,
    /// At most this many neighbours are considered, nearest first.
    pub max_neighbours: usize,
    /// Within this distance of its target, on the ground plane, the agent
    /// has arrived.
    pub arrival_distance: f32,
    /// How far from the mesh a position given for the agent or its target
    /// may be and still be moved onto it.
    pub snap_distance: f32,
}

impl Default for AgentParams {
    /// A person: radius 0.4, 3.5 units a second, looking 2 seconds and 8
    /// units ahead.
    fn default() -> Self {
        Self {
            radius: 0.4,
            height: 1.8,
            max_speed: 3.5,
            time_horizon: 2.0,
            neighbour_distance: 8.0,
            max_neighbours: 12,
            arrival_distance: 0.05,
            snap_distance: 1.0,
        }
    }
}

impl AgentParams {
    pub(crate) fn validate(&self) -> Result<(), CrowdError> {
        let positive = |v: f32| v.is_finite() && v > 0.0;
        if !positive(self.radius) {
            return Err(CrowdError::InvalidParams("radius must be positive"));
        }
        if !positive(self.height) {
            return Err(CrowdError::InvalidParams("height must be positive"));
        }
        if !positive(self.max_speed) {
            return Err(CrowdError::InvalidParams("max_speed must be positive"));
        }
        if !positive(self.time_horizon) {
            return Err(CrowdError::InvalidParams("time_horizon must be positive"));
        }
        if !positive(self.neighbour_distance) {
            return Err(CrowdError::InvalidParams(
                "neighbour_distance must be positive",
            ));
        }
        if !(self.arrival_distance.is_finite() && self.arrival_distance >= 0.0) {
            return Err(CrowdError::InvalidParams(
                "arrival_distance must not be negative",
            ));
        }
        if !(self.snap_distance.is_finite() && self.snap_distance >= 0.0) {
            return Err(CrowdError::InvalidParams(
                "snap_distance must not be negative",
            ));
        }
        Ok(())
    }
}

/// What an agent is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentState {
    /// It has no target.
    Idle,
    /// It is on its way.
    Moving,
    /// It is within its arrival distance of its target. It still steers
    /// for the target, so it comes back if pushed away.
    Arrived,
    /// It is being carried along an off-mesh link.
    OnLink(LinkHop),
    /// It was pushed out of its corridor and no path leads from where it
    /// is now to its target. It stands still, avoiding others, and tries
    /// again each step.
    Blocked,
}

/// One member of a crowd.
#[derive(Debug, Clone)]
pub struct Agent {
    pub(crate) point: NavPoint,
    pub(crate) velocity: Vector2,
    pub(crate) params: AgentParams,
    pub(crate) target: Option<NavPoint>,
    pub(crate) corridor: PolyPath,
    pub(crate) state: AgentState,
    /// While on a link: where from, where to, and how far along, 0 to 1.
    pub(crate) ride: Option<(NavPoint, NavPoint, f32)>,
    /// Seconds it has been getting nowhere while heading straight for its
    /// next corner.
    pub(crate) stalled: f32,
    /// While sidestepping: the bearing off the straight way, in radians,
    /// and the seconds left of it.
    pub(crate) sidestep: Option<(f32, f32)>,
    /// How many sidesteps it has made, so that each can differ.
    pub(crate) sidesteps: u32,
}

impl Agent {
    pub fn position(&self) -> Vector3 {
        self.point.position
    }

    /// The polygon the agent is on; while on a link, the one it left.
    pub fn polygon(&self) -> PolyId {
        self.point.poly
    }

    /// Its velocity on the ground plane; y is 0.
    pub fn velocity(&self) -> Vector3 {
        Vector3::new(self.velocity.x, 0.0, self.velocity.y)
    }

    pub fn state(&self) -> AgentState {
        self.state
    }

    /// Where it is going, on the mesh.
    pub fn target(&self) -> Option<Vector3> {
        self.target.map(|t| t.position)
    }

    pub fn params(&self) -> &AgentParams {
        &self.params
    }

    /// The polygons between the agent and its target, the agent's first.
    pub fn corridor(&self) -> &PolyPath {
        &self.corridor
    }
}

/// Seconds of getting nowhere before an agent sidesteps.
const STALL_GRACE: f32 = 0.5;
/// Seconds a sidestep lasts.
const SIDESTEP: f32 = 1.0;
/// The lesser bearing of a sidestep, 70 degrees; the greater is twice it.
const BEAR: f32 = 1.22;

impl Agent {
    /// Keeps count of how long the agent has been blocked on the straight
    /// way, and runs its sidesteps.
    ///
    /// Avoidance alone never breaks a symmetric jam. A ring of agents all
    /// pressing for its centre is a stable arch: each is only ever slowed
    /// down, and none may move towards a neighbour that is standing still,
    /// so the ring cannot even turn. Somebody has to give ground. An agent
    /// blocked for half a second heads off for one second at 70 or 140
    /// degrees to one side or the other (some sidle, some back away),
    /// chosen by a hash of the agent and of how many times it has done so,
    /// and then tries the straight way again. The choices differ between
    /// agents and between tries, which is what breaks the symmetry; they
    /// are the same every run.
    pub(crate) fn sidestep_or_stall(&mut self, slot: usize, blocked: bool, dt: f32) {
        if let Some((bearing, left)) = self.sidestep {
            self.sidestep = (left > dt).then_some((bearing, left - dt));
            self.stalled = 0.0;
            return;
        }
        self.stalled = if blocked {
            self.stalled + dt
        } else {
            (self.stalled - 2.0 * dt).max(0.0)
        };
        if self.stalled >= STALL_GRACE {
            let hash = (slot as u32 ^ 0x9E37_79B9)
                .wrapping_mul(0x85EB_CA6B)
                .wrapping_add(self.sidesteps.wrapping_mul(0xC2B2_AE35));
            let hash = (hash ^ (hash >> 15)).wrapping_mul(0x2C1B_3C6D);
            let bearing = [BEAR, -BEAR, 2.0 * BEAR, -2.0 * BEAR][(hash >> 28) as usize & 3];
            self.sidestep = Some((bearing, SIDESTEP));
            self.sidesteps = self.sidesteps.wrapping_add(1);
        }
    }
}
