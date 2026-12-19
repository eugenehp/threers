//! Crowds: nobody overlaps anybody, and everybody gets there.

mod common;

use common::{Rect, Scene};
use threers_math::Vector3;
use threers_nav::{
    AgentId, AgentParams, AgentState, Crowd, CrowdError, LinkSpec, NavMesh, NavMeshConfig,
    QueryError,
};

const RADIUS: f32 = 0.3;
const DT: f32 = 0.05;

fn config() -> NavMeshConfig {
    NavMeshConfig {
        cell_size: 0.2,
        cell_height: 0.1,
        agent_radius: 0.4,
        agent_height: 1.6,
        max_climb: 0.3,
        min_region_area: 0.0,
        ..NavMeshConfig::default()
    }
}

fn params() -> AgentParams {
    AgentParams {
        radius: RADIUS,
        max_speed: 2.0,
        ..AgentParams::default()
    }
}

fn v(x: f32, y: f32, z: f32) -> Vector3 {
    Vector3::new(x, y, z)
}

/// Steps the crowd until every agent has arrived or `seconds` have passed,
/// checking after every step that no two discs overlap by more than a
/// thousandth of a unit and that every agent is on its polygon. Returns
/// the time taken and the smallest gap between two discs seen.
fn run(
    crowd: &mut Crowd,
    mesh: &NavMesh,
    seconds: f32,
    mut each_step: impl FnMut(&Crowd),
) -> (f32, f32) {
    let mut closest = f32::INFINITY;
    let steps = (seconds / DT) as usize;
    for step in 0..steps {
        crowd.update(mesh, DT);
        let agents: Vec<_> = crowd.agents().map(|(_, a)| a).collect();
        for (i, a) in agents.iter().enumerate() {
            if !matches!(a.state(), AgentState::OnLink(_)) {
                assert!(
                    mesh.contains(a.polygon(), a.position()),
                    "agent {i} is off its polygon at step {step}"
                );
            }
            for (j, b) in agents.iter().enumerate().skip(i + 1) {
                if matches!(a.state(), AgentState::OnLink(_))
                    || matches!(b.state(), AgentState::OnLink(_))
                {
                    continue;
                }
                let (pa, pb) = (a.position(), b.position());
                let gap = (pa.x - pb.x).hypot(pa.z - pb.z) - a.params().radius - b.params().radius;
                closest = closest.min(gap);
                assert!(
                    gap >= -1e-3,
                    "agents {i} and {j} overlap by {} at step {step}",
                    -gap
                );
            }
        }
        each_step(crowd);
        if agents.iter().all(|a| a.state() == AgentState::Arrived) {
            return ((step + 1) as f32 * DT, closest);
        }
    }
    let late: Vec<_> = crowd
        .agents()
        .filter(|(_, a)| a.state() != AgentState::Arrived)
        .map(|(_, a)| (a.position(), a.target(), a.state()))
        .collect();
    panic!(
        "{} agents have not arrived after {seconds} s: {late:?}",
        late.len()
    );
}

fn open_floor() -> NavMesh {
    let mut scene = Scene::default();
    scene.floor(0.0, 0.0, 24.0, 24.0, 0.0);
    NavMesh::build(&scene.vertices, &scene.indices, &config()).unwrap()
}

fn send(crowd: &mut Crowd, mesh: &NavMesh, from: Vector3, to: Vector3) -> AgentId {
    let id = crowd.add_agent(mesh, from, params()).unwrap();
    crowd.set_target(mesh, id, to).unwrap();
    id
}

fn assert_all_at_targets(crowd: &Crowd) {
    for (_, a) in crowd.agents() {
        let (p, t) = (a.position(), a.target().unwrap());
        assert!((p.x - t.x).hypot(p.z - t.z) <= a.params().arrival_distance + 1e-4);
    }
}

/// Four columns of five cross at the middle of an open floor: west to
/// east, east to west, south to north and north to south, each agent
/// bound for the place an agent opposite started from.
#[test]
fn four_columns_cross() {
    let mesh = open_floor();
    let mut crowd = Crowd::new();
    for i in 0..5 {
        let lane = 10.0 + i as f32;
        send(&mut crowd, &mesh, v(3.0, 0.0, lane), v(21.0, 0.0, lane));
        send(&mut crowd, &mesh, v(21.0, 0.0, lane), v(3.0, 0.0, lane));
        send(&mut crowd, &mesh, v(lane, 0.0, 3.0), v(lane, 0.0, 21.0));
        send(&mut crowd, &mesh, v(lane, 0.0, 21.0), v(lane, 0.0, 3.0));
    }
    assert_eq!(crowd.len(), 20);
    let (time, closest) = run(&mut crowd, &mesh, 120.0, |_| {});
    assert_all_at_targets(&crowd);
    // Unhindered the walk is 18 units at 2 a second: 9 s.
    println!("four columns: {time:.1} s, closest approach {closest:.4}");
    assert!(time >= 9.0 && closest < 1.0, "they did meet");
}

/// Sixteen agents on a circle, each bound for the point opposite: every
/// path passes through the centre.
#[test]
fn a_circle_swaps_through_its_centre() {
    let mesh = open_floor();
    let mut crowd = Crowd::new();
    for i in 0..16 {
        let angle = i as f32 / 16.0 * std::f32::consts::TAU;
        let (x, z) = (8.0 * angle.cos(), 8.0 * angle.sin());
        send(
            &mut crowd,
            &mesh,
            v(12.0 + x, 0.0, 12.0 + z),
            v(12.0 - x, 0.0, 12.0 - z),
        );
    }
    let (time, closest) = run(&mut crowd, &mesh, 120.0, |_| {});
    assert_all_at_targets(&crowd);
    println!("circle: {time:.1} s, closest approach {closest:.4}");
    assert!(time >= 8.0);
}

/// Sixty agents on a circle, far-sighted (5 seconds) and so prone to slow
/// down together into a ring round the centre, which is a jam that
/// avoidance alone does not break.
#[test]
fn a_dense_circle_does_not_jam() {
    let mesh = open_floor();
    let mut crowd = Crowd::new();
    for i in 0..60 {
        let angle = i as f32 / 60.0 * std::f32::consts::TAU;
        let (x, z) = (10.0 * angle.cos(), 10.0 * angle.sin());
        let id = crowd
            .add_agent(
                &mesh,
                v(12.0 + x, 0.0, 12.0 + z),
                AgentParams {
                    time_horizon: 5.0,
                    ..params()
                },
            )
            .unwrap();
        crowd
            .set_target(&mesh, id, v(12.0 - x, 0.0, 12.0 - z))
            .unwrap();
    }
    let (time, closest) = run(&mut crowd, &mesh, 240.0, |_| {});
    assert_all_at_targets(&crowd);
    println!("dense circle: {time:.1} s, closest approach {closest:.4}");
}

/// Two groups of four swap sides of a wall through one doorway 3 wide.
/// Besides not overlapping each other, no agent's centre comes within the
/// mesh's radius of the wall.
#[test]
fn two_groups_swap_through_a_doorway() {
    let mut scene = Scene::default();
    scene.floor(0.0, 0.0, 24.0, 12.0, 0.0);
    scene.block(11.8, 0.0, 12.2, 4.5, 0.0, 2.0);
    scene.block(11.8, 7.5, 12.2, 12.0, 0.0, 2.0);
    let walls = [
        Rect::new(11.8, 0.0, 12.2, 4.5),
        Rect::new(11.8, 7.5, 12.2, 12.0),
    ];
    let mesh = NavMesh::build(&scene.vertices, &scene.indices, &config()).unwrap();
    let mut crowd = Crowd::new();
    for i in 0..4 {
        let lane = 2.0 + 2.5 * i as f32;
        send(&mut crowd, &mesh, v(4.0, 0.0, lane), v(20.0, 0.0, lane));
        send(&mut crowd, &mesh, v(20.0, 0.0, lane), v(4.0, 0.0, lane));
    }
    let mut crossed = [false; 8];
    let (time, closest) = run(&mut crowd, &mesh, 180.0, |crowd| {
        for (i, (_, a)) in crowd.agents().enumerate() {
            let p = a.position();
            for wall in &walls {
                let d = wall.distance(p.x as f64, p.z as f64);
                assert!(d >= 0.4 - 1e-3, "agent {i} is {d} from the wall");
            }
            crossed[i] |= (p.x - 12.0).abs() < 0.2 && p.z > 4.5 && p.z < 7.5;
        }
    });
    assert_all_at_targets(&crowd);
    assert!(
        crossed.iter().all(|&c| c),
        "everyone went through the doorway"
    );
    println!("doorway: {time:.1} s, closest approach {closest:.4}");
}

/// An agent sent to the top of a block walks to the ladder, is carried up
/// it, and walks on to its target.
#[test]
fn an_agent_takes_a_link() {
    let mut scene = Scene::default();
    scene.floor(0.0, 0.0, 16.0, 16.0, 0.0);
    scene.block(5.0, 5.0, 11.0, 11.0, 0.0, 3.0);
    let mut mesh = NavMesh::build(&scene.vertices, &scene.indices, &config()).unwrap();
    let mut crowd = Crowd::new();
    let id = crowd.add_agent(&mesh, v(1.0, 0.0, 8.0), params()).unwrap();
    // No way up yet: the agent is told so and stays idle.
    assert_eq!(
        crowd.set_target(&mesh, id, v(9.0, 3.0, 9.0)),
        Err(CrowdError::Query(QueryError::Unreachable))
    );
    assert_eq!(crowd.agent(id).unwrap().state(), AgentState::Idle);
    let ladder = mesh
        .add_off_mesh_link(LinkSpec {
            start: v(4.0, 0.0, 8.0),
            end: v(6.2, 3.0, 8.0),
            snap_distance: 0.5,
            bidirectional: false,
            cost: None,
            tag: 0,
        })
        .unwrap();
    crowd.set_target(&mesh, id, v(9.0, 3.0, 9.0)).unwrap();
    let mut rode = 0;
    let (time, _) = run(&mut crowd, &mesh, 60.0, |crowd| {
        if let AgentState::OnLink(hop) = crowd.agent(id).unwrap().state() {
            assert_eq!(hop.link, ladder);
            rode += 1;
        }
    });
    let agent = crowd.agent(id).unwrap();
    assert!(
        (agent.position().y - 3.0).abs() < 1e-3
            && agent.position().distance_to(v(9.0, 3.0, 9.0)) < 0.06
    );
    // The ladder is 3.7 long, so 1.85 s at 2 a second: 37 steps or so.
    assert!((30..45).contains(&rode), "{rode} steps on the ladder");
    // 3 to the ladder, 3.7 up it, about 3 more: under 6 s in all.
    assert!(time > 4.0 && time < 6.5, "took {time} s");
}

#[test]
fn bad_instructions_are_errors() {
    let mesh = open_floor();
    let mut crowd = Crowd::new();
    assert!(crowd.is_empty());
    for bad in [
        AgentParams {
            radius: 0.0,
            ..params()
        },
        AgentParams {
            max_speed: f32::NAN,
            ..params()
        },
        AgentParams {
            time_horizon: -1.0,
            ..params()
        },
    ] {
        assert!(matches!(
            crowd.add_agent(&mesh, v(5.0, 0.0, 5.0), bad),
            Err(CrowdError::InvalidParams(_))
        ));
    }
    assert_eq!(
        crowd.add_agent(&mesh, v(5.0, 50.0, 5.0), params()),
        Err(CrowdError::OffMesh)
    );
    let id = crowd.add_agent(&mesh, v(5.0, 0.0, 5.0), params()).unwrap();
    assert_eq!(
        crowd.set_target(&mesh, id, v(5.0, 90.0, 5.0)),
        Err(CrowdError::OffMesh)
    );
    // An idle agent stays where it is.
    crowd.update(&mesh, DT);
    crowd.update(&mesh, f32::NAN);
    assert_eq!(crowd.agent(id).unwrap().position(), v(5.0, 0.0, 5.0));
    // A cleared target stops it.
    crowd.set_target(&mesh, id, v(15.0, 0.0, 5.0)).unwrap();
    for _ in 0..10 {
        crowd.update(&mesh, DT);
    }
    let moved = crowd.agent(id).unwrap().position();
    assert!((moved.x - 6.0).abs() < 0.01, "ten steps of 0.1: {moved:?}");
    crowd.clear_target(id).unwrap();
    crowd.update(&mesh, DT);
    crowd.update(&mesh, DT);
    assert_eq!(crowd.agent(id).unwrap().state(), AgentState::Idle);
    assert!(crowd.agent(id).unwrap().position().distance_to(moved) < 1e-4);
    crowd.remove_agent(id).unwrap();
    assert!(crowd.agent(id).is_none());
    assert_eq!(crowd.remove_agent(id), Err(CrowdError::UnknownAgent));
    assert_eq!(
        crowd.set_target(&mesh, id, v(1.0, 0.0, 1.0)),
        Err(CrowdError::UnknownAgent)
    );
    // The slot is reused under a new id; the old id stays dead.
    let again = crowd.add_agent(&mesh, v(5.0, 0.0, 5.0), params()).unwrap();
    assert_ne!(again, id);
    assert!(crowd.agent(id).is_none() && crowd.agent(again).is_some());
}
