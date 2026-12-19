//! Many agents on one mesh, each following its path and keeping clear of
//! the others.
//!
//! Every step, each agent:
//!
//! 1. pulls the string through its *corridor* (the polygons its path
//!    crosses) from where it stands, and wants to head for the first
//!    corner at full speed;
//! 2. turns that into the nearest velocity that will not bring it into
//!    contact with a neighbour within its time horizon (optimal
//!    reciprocal collision avoidance), nor through a wall;
//! 3. moves, stopping short of touching anyone (which the avoidance makes
//!    rare, and a crush makes necessary), sliding along the mesh's edge if
//!    pushed against it, and trims or extends its corridor by the polygons
//!    it crossed.
//!
//! An agent that reaches the start of an off-mesh link in its path is
//! carried along the link in a straight line at its full speed, and takes
//! no part in avoidance while it is carried: what a jump or a ladder looks
//! like is the caller's business. It lands only when nobody on the mesh is
//! standing where it would come down, and waits at the link's end until
//! then; an agent left standing on a landing for good holds up everyone
//! behind it.
//!
//! "No two agents overlap" is a promise about agents on the mesh that did
//! not overlap to begin with: `add_agent` puts an agent where it is told
//! to, on top of another if that is where.

use crate::agent::{Agent, AgentId, AgentParams, AgentState};
use crate::contact::{pair_contact, SKIN};
use crate::error::CrowdError;
use crate::geom::{dist_xz, is_finite};
use crate::mesh::{NavMesh, NavPoint, PolyId};
use crate::orca::{avoidance_line, solve, Line};
use crate::query::PolyPath;
use crate::steer::{follow, intent, land_from_link, replan, wall_lines, Intent};
use std::collections::HashMap;
use threers_math::{Vector2, Vector3};

/// Which agents started the step in each cell of the neighbour grid.
type Grid = HashMap<(i64, i64), Vec<usize>>;

/// The radius avoidance steers by, as a multiple of the true one.
const PERSONAL_SPACE: f32 = 1.05;

/// A set of agents steering round each other on a mesh.
///
/// The crowd does not hold the mesh: it is passed to each call, and must be
/// the same mesh throughout (polygon ids are kept between calls).
#[derive(Debug, Clone, Default)]
pub struct Crowd {
    slots: Vec<(u32, Option<Agent>)>,
}

impl Crowd {
    pub fn new() -> Self {
        Self::default()
    }

    /// Puts an agent on the mesh at the point of it nearest `position`.
    pub fn add_agent(
        &mut self,
        mesh: &NavMesh,
        position: Vector3,
        params: AgentParams,
    ) -> Result<AgentId, CrowdError> {
        params.validate()?;
        if !is_finite(position) {
            return Err(CrowdError::OffMesh);
        }
        let point = mesh
            .nearest_point(position, params.snap_distance)
            .ok_or(CrowdError::OffMesh)?;
        let agent = Agent {
            point,
            velocity: Vector2::ZERO,
            params,
            target: None,
            corridor: PolyPath {
                polys: vec![point.poly],
                hops: Vec::new(),
            },
            state: AgentState::Idle,
            ride: None,
            stalled: 0.0,
            sidestep: None,
            sidesteps: 0,
        };
        let slot = match self.slots.iter().position(|(_, a)| a.is_none()) {
            Some(slot) => slot,
            None => {
                self.slots.push((0, None));
                self.slots.len() - 1
            }
        };
        self.slots[slot].1 = Some(agent);
        Ok(AgentId {
            slot: slot as u32,
            generation: self.slots[slot].0,
        })
    }

    pub fn remove_agent(&mut self, id: AgentId) -> Result<(), CrowdError> {
        self.agent_mut(id)?;
        let slot = &mut self.slots[id.slot as usize];
        slot.1 = None;
        slot.0 += 1;
        Ok(())
    }

    pub fn agent(&self, id: AgentId) -> Option<&Agent> {
        let (generation, agent) = self.slots.get(id.slot as usize)?;
        agent.as_ref().filter(|_| *generation == id.generation)
    }

    fn agent_mut(&mut self, id: AgentId) -> Result<&mut Agent, CrowdError> {
        let (generation, agent) = self
            .slots
            .get_mut(id.slot as usize)
            .ok_or(CrowdError::UnknownAgent)?;
        agent
            .as_mut()
            .filter(|_| *generation == id.generation)
            .ok_or(CrowdError::UnknownAgent)
    }

    /// Every agent with its id.
    pub fn agents(&self) -> impl Iterator<Item = (AgentId, &Agent)> + '_ {
        self.slots
            .iter()
            .enumerate()
            .filter_map(|(slot, (generation, agent))| {
                agent.as_ref().map(|a| {
                    (
                        AgentId {
                            slot: slot as u32,
                            generation: *generation,
                        },
                        a,
                    )
                })
            })
    }

    pub fn len(&self) -> usize {
        self.slots.iter().filter(|(_, a)| a.is_some()).count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Sends an agent to the point of the mesh nearest `target`. The path
    /// is found now; if there is none the agent keeps what it was doing and
    /// the error says why.
    pub fn set_target(
        &mut self,
        mesh: &NavMesh,
        id: AgentId,
        target: Vector3,
    ) -> Result<(), CrowdError> {
        let agent = self.agent_mut(id)?;
        if !is_finite(target) {
            return Err(CrowdError::OffMesh);
        }
        let target = mesh
            .nearest_point(target, agent.params.snap_distance)
            .ok_or(CrowdError::OffMesh)?;
        // An agent on a link plans from where it will land.
        let from = agent.ride.map_or(agent.point, |(_, land, _)| land);
        let corridor = mesh.find_path(from, target)?;
        agent.target = Some(target);
        agent.corridor = corridor;
        // One on a link takes the corridor up when it lands.
        if agent.ride.is_none() {
            agent.state = AgentState::Moving;
        }
        Ok(())
    }

    /// Stops an agent where it is. One on a link finishes the link first.
    pub fn clear_target(&mut self, id: AgentId) -> Result<(), CrowdError> {
        let agent = self.agent_mut(id)?;
        agent.target = None;
        if agent.ride.is_none() {
            agent.state = AgentState::Idle;
            agent.corridor = PolyPath {
                polys: vec![agent.point.poly],
                hops: Vec::new(),
            };
        }
        Ok(())
    }

    /// Advances every agent by `dt` seconds. Does nothing unless `dt` is
    /// positive and finite.
    pub fn update(&mut self, mesh: &NavMesh, dt: f32) {
        if !(dt.is_finite() && dt > 0.0) {
            return;
        }
        // 1. What each agent wants.
        let mut wanted: Vec<Option<Vector2>> = vec![None; self.slots.len()];
        for (slot, (_, agent)) in self.slots.iter_mut().enumerate() {
            let Some(agent) = agent else { continue };
            if agent.ride.is_some() {
                continue;
            }
            match intent(mesh, agent, slot, dt) {
                Intent::Steer(v) => wanted[slot] = Some(v),
                Intent::Ride(hop, leave, land) => {
                    // The corridor from here on is the one to take up on
                    // landing: it loses everything up to the hop.
                    if let Some(i) = agent.corridor.hops.iter().position(|&h| h == Some(hop)) {
                        agent.corridor.polys.drain(..=i);
                        agent.corridor.hops.drain(..=i);
                    }
                    agent.ride = Some((leave, land, 0.0));
                    agent.state = AgentState::OnLink(hop);
                    agent.velocity = Vector2::ZERO;
                }
            }
        }

        // 2. What each may have, all decided from the same moment.
        // The grid's cells are wide enough that everyone an agent could
        // see, or could touch during this step even after both have moved,
        // was in its own cell or one of the eight round it at the step's
        // start.
        let cell = self
            .slots
            .iter()
            .filter_map(|(_, a)| a.as_ref())
            .map(|a| {
                a.params
                    .neighbour_distance
                    .max(2.0 * a.params.radius + 4.0 * a.params.max_speed * dt)
            })
            .fold(1e-3f32, f32::max);
        // A float too large for the integer becomes the largest integer,
        // and the neighbouring cells are found by saturating sums, so a
        // mesh absurdly far from the origin only costs some sharpness.
        let key = |p: Vector3| ((p.x / cell).floor() as i64, (p.z / cell).floor() as i64);
        let mut grid: Grid = HashMap::new();
        for (slot, want) in wanted.iter().enumerate() {
            if want.is_some()
                && let Some(agent) = &self.slots[slot].1
            {
                grid.entry(key(agent.point.position))
                    .or_default()
                    .push(slot);
            }
        }
        let mut chosen: Vec<Option<Vector2>> = vec![None; self.slots.len()];
        let mut near: Vec<(f32, usize)> = Vec::new();
        let mut lines: Vec<Line> = Vec::new();
        for (slot, want) in wanted.iter().enumerate() {
            let (Some(want), Some(agent)) = (*want, &self.slots[slot].1) else {
                continue;
            };
            let here = agent.point.position;
            lines.clear();
            wall_lines(mesh, agent, dt, &mut lines);
            let hard = lines.len();

            near.clear();
            for other in self.touchable(&grid, key(here), slot) {
                if let Some(b) = &self.slots[other].1 {
                    let d = dist_xz(here, b.point.position);
                    if d <= agent.params.neighbour_distance {
                        near.push((d, other));
                    }
                }
            }
            near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            for &(_, other) in near.iter().take(agent.params.max_neighbours) {
                let Some(b) = &self.slots[other].1 else {
                    continue;
                };
                let offset = Vector2::new(b.point.position.x - here.x, b.point.position.z - here.z);
                // Avoidance aims to keep discs a twentieth of their radii
                // apart, so that the hard stop below, which acts at
                // contact, is seldom what holds them.
                let radius = (agent.params.radius + b.params.radius) * PERSONAL_SPACE;
                lines.push(avoidance_line(
                    offset,
                    agent.velocity,
                    b.velocity,
                    radius,
                    agent.params.time_horizon,
                    dt,
                ));
            }
            chosen[slot] = Some(solve(&lines, hard, agent.params.max_speed, want));
        }

        // 3. Move. The avoidance above keeps agents apart when its
        // constraints can all be met. In a crush they cannot, and then this
        // does: every agent's move is cut back to the moment before its
        // disc would first touch another's, with everyone moving at once.
        let n = self.slots.len();
        let mut share = vec![1.0f32; n];
        let mut pairs: Vec<(usize, usize, f32)> = Vec::new();
        for slot in 0..n {
            let (Some(_), Some(agent)) = (chosen[slot], &self.slots[slot].1) else {
                continue;
            };
            for other in self.touchable(&grid, key(agent.point.position), slot) {
                if other > slot
                    && chosen[other].is_some()
                    && let Some(b) = &self.slots[other].1
                {
                    pairs.push((slot, other, agent.params.radius + b.params.radius));
                }
            }
        }
        let flat = |slot: usize| {
            self.slots[slot].1.as_ref().map_or(Vector2::ZERO, |a| {
                Vector2::new(a.point.position.x, a.point.position.z)
            })
        };
        let step = |slot: usize| chosen[slot].map_or(Vector2::ZERO, |v| v * dt);
        // Cutting one move back can bring a third agent into contact with
        // the one that now stops early, so the pairs are gone over until
        // nothing changes; after a few rounds, whoever is still in contact
        // does not move at all, which always settles.
        for round in 0.. {
            let mut changed = false;
            for &(i, j, radius) in &pairs {
                let (ei, ej) = (step(i), step(j));
                let Some(t) = pair_contact(flat(i) - flat(j), ei, share[i], ej, share[j], radius)
                else {
                    continue;
                };
                let t = if round < 6 {
                    (t - SKIN / (ei - ej).length().max(1e-9)).max(0.0)
                } else {
                    0.0
                };
                for k in [i, j] {
                    if share[k] > t {
                        share[k] = t;
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
        }
        let mut moved: Vec<Option<(NavPoint, Vec<PolyId>)>> = vec![None; n];
        for slot in 0..n {
            let (Some(_), Some(agent)) = (chosen[slot], &self.slots[slot].1) else {
                continue;
            };
            let (from, by) = (agent.point, step(slot) * share[slot]);
            let to = Vector3::new(
                from.position.x + by.x,
                from.position.y,
                from.position.z + by.y,
            );
            moved[slot] = mesh.move_along_surface(from, to).ok();
        }
        // Sliding along a wall bends a move away from the straight line
        // that was checked. Whoever ends up overlapping someone they were
        // clear of goes back to where they started, and so on until nobody
        // does; everyone back where they started is the worst case, and
        // overlaps nobody.
        loop {
            let mut undone = false;
            for &(i, j, radius) in &pairs {
                let end = |slot: usize| {
                    moved[slot].as_ref().map_or(flat(slot), |(p, _)| {
                        Vector2::new(p.position.x, p.position.z)
                    })
                };
                let (before, after) = ((flat(i) - flat(j)).length(), (end(i) - end(j)).length());
                if after < radius && after < before {
                    undone |= moved[i].is_some() || moved[j].is_some();
                    moved[i] = None;
                    moved[j] = None;
                }
            }
            if !undone {
                break;
            }
        }
        for (slot, moved) in moved.into_iter().enumerate() {
            let (Some(v), Some(agent)) = (chosen[slot], &mut self.slots[slot].1) else {
                continue;
            };
            agent.velocity = v;
            // Blocked: wanting to go at a fair pace and making less than a
            // fifth of the distance in the direction wanted.
            let want = wanted[slot].map_or(0.0, |w| w.length());
            let made = match (wanted[slot], &moved) {
                (Some(w), Some((point, _))) if want > 0.0 => {
                    ((point.position.x - agent.point.position.x) * w.x
                        + (point.position.z - agent.point.position.z) * w.y)
                        / want
                }
                _ => 0.0,
            };
            let blocked = want >= 0.1 * agent.params.max_speed && made < 0.2 * want * dt;
            agent.sidestep_or_stall(slot, blocked, dt);
            if let Some((point, visited)) = moved {
                agent.point = point;
                if !follow(&mut agent.corridor, &visited) {
                    replan(mesh, agent);
                }
            }
            // The state is as of the end of the step: an agent pushed off
            // its target by this move has not arrived.
            if let (Some(target), AgentState::Moving | AgentState::Arrived) =
                (agent.target, agent.state)
            {
                let there = agent.corridor.hops.iter().all(Option::is_none)
                    && dist_xz(agent.point.position, target.position)
                        <= agent.params.arrival_distance;
                agent.state = if there {
                    AgentState::Arrived
                } else {
                    AgentState::Moving
                };
            }
        }
        // 4. Links. Riders are taken one at a time, after everyone on the
        // mesh has moved, so that each landing sees who is standing where
        // it would come down, the rider that landed a moment ago included.
        for slot in 0..n {
            let Some((leave, land, t)) = self.slots[slot].1.as_ref().and_then(|a| a.ride) else {
                continue;
            };
            let clear = self.landing_is_clear(slot, land);
            let Some(agent) = &mut self.slots[slot].1 else {
                continue;
            };
            let length = leave.position.distance_to(land.position);
            let t = if length > 0.0 {
                t + agent.params.max_speed * dt / length
            } else {
                1.0
            };
            if t < 1.0 {
                agent.ride = Some((leave, land, t));
                agent.point.position = leave.position.lerp(land.position, t);
            } else if clear {
                land_from_link(mesh, agent, land);
            }
            // Otherwise it waits where it is, a step short of the link's
            // end, for the place to clear.
        }
    }

    /// Whether `slot`'s agent, put down at `land`, would overlap nobody
    /// who is on the mesh.
    fn landing_is_clear(&self, slot: usize, land: NavPoint) -> bool {
        let Some(agent) = &self.slots[slot].1 else {
            return false;
        };
        self.slots.iter().enumerate().all(|(other, (_, b))| {
            let Some(b) = b else { return true };
            other == slot
                || b.ride.is_some()
                || (land.position.y - b.point.position.y).abs()
                    >= agent.params.height.max(b.params.height)
                || dist_xz(land.position, b.point.position)
                    >= agent.params.radius + b.params.radius + SKIN
        })
    }

    /// Every other agent that `slot`'s agent could touch this step: those
    /// on the mesh, at about its height, in the grid cells round it.
    fn touchable(&self, grid: &Grid, (kx, kz): (i64, i64), slot: usize) -> Vec<usize> {
        let mut out = Vec::new();
        let Some(agent) = &self.slots[slot].1 else {
            return out;
        };
        let round = |k: i64| {
            let mut cells = vec![k.saturating_sub(1), k, k.saturating_add(1)];
            cells.dedup();
            cells
        };
        for cz in round(kz) {
            for cx in round(kx) {
                for &other in grid.get(&(cx, cz)).map_or(&[][..], |v| v) {
                    let Some(b) = &self.slots[other].1 else {
                        continue;
                    };
                    let apart = (agent.point.position.y - b.point.position.y).abs();
                    if other != slot && apart < agent.params.height.max(b.params.height) {
                        out.push(other);
                    }
                }
            }
        }
        out
    }
}
