//! What one agent wants each step, and keeping its corridor true to where
//! it has got to.

use crate::agent::{Agent, AgentState};
use crate::funnel::CornerKind;
use crate::geom::{dist_xz, segment_param_xz};
use crate::links::LinkHop;
use crate::mesh::{NavMesh, NavPoint, PolyId};
use crate::orca::Line;
use crate::query::PolyPath;
use threers_math::Vector2;

/// What step 1 decides for an agent.
pub(crate) enum Intent {
    /// Head this way, at most this fast.
    Steer(Vector2),
    /// Start along this link.
    Ride(LinkHop, NavPoint, NavPoint),
}

/// Step 1 for one agent: which way it wants to go.
pub(crate) fn intent(mesh: &NavMesh, agent: &mut Agent, slot: usize, dt: f32) -> Intent {
    let Some(target) = agent.target else {
        agent.state = AgentState::Idle;
        return Intent::Steer(Vector2::ZERO);
    };
    let here = agent.point.position;
    if agent.corridor.polys.first() != Some(&agent.point.poly) || agent.state == AgentState::Blocked
    {
        replan(mesh, agent);
    }
    if agent.state == AgentState::Blocked {
        return Intent::Steer(Vector2::ZERO);
    }
    let corners = match mesh.string_pull(here, target.position, &agent.corridor) {
        Ok(corners) => corners,
        Err(_) => {
            agent.state = AgentState::Blocked;
            return Intent::Steer(Vector2::ZERO);
        }
    };
    let arrived = agent.corridor.hops.iter().all(Option::is_none)
        && dist_xz(here, target.position) <= agent.params.arrival_distance;
    agent.state = if arrived {
        AgentState::Arrived
    } else {
        AgentState::Moving
    };

    // The first corner worth walking to. A link's start within a step's
    // reach is taken.
    let step = agent.params.max_speed * dt;
    for corner in &corners[1..] {
        let away = dist_xz(here, corner.position);
        if let CornerKind::LinkStart(hop) = corner.kind
            && away <= step.max(1e-3)
            && let Some((leave, land)) = mesh.hop_ends(hop)
        {
            return Intent::Ride(hop, leave, land);
        }
        if away <= 1e-4 {
            continue;
        }
        // Full speed, except into the last corner, where the agent takes
        // just the speed that lands it there this step.
        let stops_here = matches!(corner.kind, CornerKind::End | CornerKind::LinkStart(_));
        let speed = if stops_here {
            agent.params.max_speed.min(away / dt)
        } else {
            agent.params.max_speed
        };
        let direction =
            Vector2::new(corner.position.x - here.x, corner.position.z - here.z) * (1.0 / away);
        // Agents set exactly head-on would each wait for the other to
        // choose a side. A turn of a few thousandths of a radian, different
        // for each agent and the same every run, breaks the tie.
        let jitter = ((slot as f32 * 0.618_034).fract() - 0.5) * 0.01;
        let bear = agent.sidestep.map_or(0.0, |(bearing, _)| bearing);
        let (sin, cos) = (jitter + bear).sin_cos();
        let direction = Vector2::new(
            direction.x * cos - direction.y * sin,
            direction.x * sin + direction.y * cos,
        );
        return Intent::Steer(direction * speed);
    }
    Intent::Steer(Vector2::ZERO)
}

/// The half-planes that keep an agent from heading through the mesh's edge
/// in the next few steps.
///
/// A wall at distance d along its inward normal n allows velocities with
/// v . n >= -d / horizon. It only applies while the agent is beside the
/// wall, between its two ends: past an end, the agent is rounding a corner
/// and the ground behind the wall's line is open to it.
pub(crate) fn wall_lines(mesh: &NavMesh, agent: &Agent, dt: f32, lines: &mut Vec<Line>) {
    let here = agent.point.position;
    let horizon = (2.0 * dt).max(0.1);
    let range = agent.params.max_speed * horizon + 1e-3;
    let start = agent.point.poly.0 as usize;
    let mut seen = vec![start];
    let mut next = 0;
    while next < seen.len() {
        let poly = seen[next];
        next += 1;
        for e in 0..mesh.corners(poly) {
            let (a, b) = mesh.edge(poly, e);
            let length = dist_xz(a, b);
            if length <= 0.0 {
                continue;
            }
            let t = segment_param_xz(here, a, b);
            let nearest = a.lerp(b, t);
            if dist_xz(here, nearest) > range {
                continue;
            }
            match mesh.polys[poly].neighbours[e] {
                Some(n) => {
                    if !seen.contains(&(n.0 as usize)) && seen.len() < 64 {
                        seen.push(n.0 as usize);
                    }
                }
                None => {
                    let margin = 1e-3 / length;
                    if t <= margin || t >= 1.0 - margin {
                        continue;
                    }
                    let normal = Vector2::new(-(b.z - a.z) / length, (b.x - a.x) / length);
                    let d = (here.x - a.x) * normal.x + (here.z - a.z) * normal.y;
                    lines.push(Line {
                        point: normal * (-d.max(0.0) / horizon),
                        direction: Vector2::new(normal.y, -normal.x),
                    });
                }
            }
        }
    }
}

/// Brings a corridor up to date with the polygons just crossed: the last
/// of them becomes its first polygon. `false` if the agent has left the
/// corridor altogether.
///
/// The corridor polygon furthest along that was crossed is where the old
/// corridor is rejoined; what was crossed after it leads back to it, and
/// what came before it in the corridor is behind the agent now.
pub(crate) fn follow(corridor: &mut PolyPath, visited: &[PolyId]) -> bool {
    let Some(&now) = visited.last() else {
        return false;
    };
    if corridor.polys.first() == Some(&now) {
        return true;
    }
    for i in (0..corridor.polys.len()).rev() {
        let Some(j) = visited.iter().rposition(|&v| v == corridor.polys[i]) else {
            continue;
        };
        let back = visited[j + 1..].iter().rev().copied();
        let extra = visited.len() - 1 - j;
        let polys: Vec<PolyId> = back.chain(corridor.polys[i..].iter().copied()).collect();
        let hops: Vec<Option<LinkHop>> = std::iter::repeat_n(None, extra)
            .chain(corridor.hops[i..].iter().copied())
            .collect();
        *corridor = PolyPath { polys, hops };
        return true;
    }
    false
}

/// Finds the agent a new corridor from where it stands.
pub(crate) fn replan(mesh: &NavMesh, agent: &mut Agent) {
    let Some(target) = agent.target else { return };
    match mesh.find_path(agent.point, target) {
        Ok(corridor) => {
            agent.corridor = corridor;
            agent.state = AgentState::Moving;
        }
        Err(_) => {
            agent.corridor = PolyPath {
                polys: vec![agent.point.poly],
                hops: Vec::new(),
            };
            agent.state = AgentState::Blocked;
        }
    }
}

/// Puts an agent down at the end of the link it was riding. Its corridor
/// already starts there, unless its target was taken away or changed for
/// one that cannot be reached from where it lands.
pub(crate) fn land_from_link(mesh: &NavMesh, agent: &mut Agent, land: NavPoint) {
    agent.ride = None;
    agent.point = land;
    agent.velocity = Vector2::ZERO;
    if agent.target.is_none() {
        agent.state = AgentState::Idle;
        agent.corridor = PolyPath {
            polys: vec![land.poly],
            hops: Vec::new(),
        };
    } else if agent.corridor.polys.first() == Some(&land.poly) {
        agent.state = AgentState::Moving;
    } else {
        replan(mesh, agent);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_corridor_follows_the_agent() {
        let p = |ids: &[u32]| ids.iter().map(|&i| PolyId(i)).collect::<Vec<_>>();
        let path = |ids: &[u32]| PolyPath {
            polys: p(ids),
            hops: vec![None; ids.len() - 1],
        };
        // Forward along it.
        let mut c = path(&[1, 2, 3, 4]);
        assert!(follow(&mut c, &p(&[1, 2, 3])));
        assert_eq!(c, path(&[3, 4]));
        // Off to one side and on: the way back is put in front.
        let mut c = path(&[1, 2, 3, 4]);
        assert!(follow(&mut c, &p(&[1, 2, 7, 8])));
        assert_eq!(c, path(&[8, 7, 2, 3, 4]));
        // Pushed back into a polygon already left.
        let mut c = path(&[3, 4]);
        assert!(follow(&mut c, &p(&[3, 2])));
        assert_eq!(c, path(&[2, 3, 4]));
        // Somewhere the corridor never was, without crossing it.
        let mut c = path(&[3, 4]);
        assert!(!follow(&mut c, &p(&[9, 8])));
    }
}
