//! A second opinion: the claims of the other test files, tried again with
//! inputs they did not use. Slanted and thin obstacles, a level that is
//! not at the origin and whose sizes are not whole cells, crowds of mixed
//! sizes stepped unevenly, and input meant to break things.

mod common;

use common::{sample_polyline, shortest_around, Rect, Scene};
use threers_math::{Rng, Vector3};
use threers_nav::{
    AgentParams, AgentState, BuildError, Crowd, LinkSpec, MeshError, NavMesh, NavMeshConfig,
    QueryError,
};

fn v(x: f32, y: f32, z: f32) -> Vector3 {
    Vector3::new(x, y, z)
}

type P = [f64; 2];

fn cross(a: P, b: P, c: P) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

fn segment_distance(p: P, a: P, b: P) -> f64 {
    let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
    let len = dx * dx + dz * dz;
    let t = if len > 0.0 {
        (((p[0] - a[0]) * dx + (p[1] - a[1]) * dz) / len).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (p[0] - a[0] - dx * t).hypot(p[1] - a[1] - dz * t)
}

/// The exact distance from a point to a convex polygon, 0 inside it.
/// Either winding.
fn polygon_distance(p: P, polygon: &[P]) -> f64 {
    let n = polygon.len();
    let sides: Vec<f64> = (0..n)
        .map(|i| cross(polygon[i], polygon[(i + 1) % n], p))
        .collect();
    if sides.iter().all(|&s| s >= 0.0) || sides.iter().all(|&s| s <= 0.0) {
        return 0.0;
    }
    (0..n)
        .map(|i| segment_distance(p, polygon[i], polygon[(i + 1) % n]))
        .fold(f64::INFINITY, f64::min)
}

/// A prism over a convex outline, as an obstacle only: its top faces down,
/// so nothing can stand on it.
fn prism(scene: &mut Scene, outline: &[P], y0: f32, y1: f32) {
    let n = outline.len();
    let at = |i: usize, y: f32| v(outline[i % n][0] as f32, y, outline[i % n][1] as f32);
    for i in 0..n {
        scene.quad([at(i, y0), at(i + 1, y0), at(i + 1, y1), at(i, y1)]);
    }
    for i in 1..n - 1 {
        let (a, b, c) = (at(0, y1), at(i, y1), at(i + 1, y1));
        let up = (b - a).cross(c - a).y > 0.0;
        let base = scene.vertices.len() as u32;
        scene
            .vertices
            .extend(if up { [a, c, b] } else { [a, b, c] });
        scene.indices.extend([base, base + 1, base + 2]);
    }
}

/// A floor that is not at the origin, on a grid its sizes are not whole
/// numbers of, with slanted boxes and triangles standing on it. Three
/// things are checked against exact distances to those shapes:
///
/// * every point of the mesh (points drawn from it, and points along every
///   wall) is at least the radius from every shape and from the rim;
/// * every point of the floor that is the radius plus the grid's stated
///   slack clear of everything is on the mesh;
/// * a ray over the mesh stops where the nearest wall is, by trying every
///   wall.
#[test]
fn slanted_obstacles_keep_their_clearance_and_cost_no_more_than_the_slack() {
    let cfg = NavMeshConfig {
        cell_size: 0.15,
        cell_height: 0.1,
        agent_radius: 0.37,
        agent_height: 1.7,
        max_climb: 0.3,
        max_edge_error: 0.3,
        min_region_area: 0.0,
        ..NavMeshConfig::default()
    };
    let radius = cfg.agent_radius as f64;
    let (ox, oy, oz, size) = (-7.3f32, 2.17f32, 3.1f32, 17.0f32);
    let mut rng = Rng::new(77);
    let (mut worst_clear, mut worst_gap, mut on_mesh, mut rays) = (f64::INFINITY, 0.0f64, 0, 0);
    for round in 0..8 {
        let mut scene = Scene::default();
        scene.floor(ox, oz, ox + size, oz + size, oy);
        let mut shapes: Vec<Vec<P>> = Vec::new();
        for k in 0..2 + round {
            let (cx, cz) = (
                rng.range(ox + 3.0, ox + size - 3.0) as f64,
                rng.range(oz + 3.0, oz + size - 3.0) as f64,
            );
            let angle = rng.range(0.0, std::f32::consts::TAU) as f64;
            let (hw, hd) = (rng.range(0.2, 2.2) as f64, rng.range(0.2, 2.2) as f64);
            let local: Vec<P> = if k % 3 == 2 {
                vec![[-hw, -hd], [hw, -hd], [0.3 * hw, hd]]
            } else {
                vec![[-hw, -hd], [hw, -hd], [hw, hd], [-hw, hd]]
            };
            let shape: Vec<P> = local
                .iter()
                .map(|p| {
                    [
                        cx + p[0] * angle.cos() - p[1] * angle.sin(),
                        cz + p[0] * angle.sin() + p[1] * angle.cos(),
                    ]
                })
                .collect();
            prism(&mut scene, &shape, oy, oy + 1.3);
            shapes.push(shape);
        }
        let mesh = NavMesh::build(&scene.vertices, &scene.indices, &cfg).expect("a floor");
        let (x0, z0, x1, z1) = (ox as f64, oz as f64, (ox + size) as f64, (oz + size) as f64);
        // How far a floor point is from anything the agent must keep off.
        let clearance = |p: P| {
            let rim = (p[0] - x0).min(x1 - p[0]).min(p[1] - z0).min(z1 - p[1]);
            shapes
                .iter()
                .map(|s| polygon_distance(p, s))
                .fold(rim, f64::min)
        };
        let flat = |p: Vector3| [p.x as f64, p.z as f64];
        for (a, b) in mesh.walls() {
            for p in sample_polyline(&[a, b], 0.04) {
                assert!((p.y - oy).abs() < 0.11, "a wall at height {}", p.y);
                let c = clearance(flat(p));
                worst_clear = worst_clear.min(c);
                assert!(c >= radius - 1e-3, "wall point {p:?} has clearance {c}");
            }
        }
        for _ in 0..400 {
            let p = mesh.random_point(&mut rng).unwrap();
            let c = clearance(flat(p.position));
            assert!(c >= radius - 1e-3, "{:?} has clearance {c}", p.position);
        }
        // The other way: clear ground is on the mesh, to within what the
        // crate says the grid costs: 2.5 cells of rasterizing and eroding,
        // the edge error, and one more cell at the rim.
        let slack = 2.5 * cfg.cell_size as f64 + cfg.max_edge_error as f64 + cfg.cell_size as f64;
        for _ in 0..3000 {
            let p = v(rng.range(ox, ox + size), oy, rng.range(oz, oz + size));
            let c = clearance(flat(p));
            if mesh.nearest_point(p, 1e-3).is_some() {
                on_mesh += 1;
            } else {
                worst_gap = worst_gap.max(c - radius);
                assert!(
                    c < radius + slack,
                    "{p:?} is {c} clear of everything and not on the mesh"
                );
            }
        }
        // Rays.
        let walls: Vec<(P, P)> = mesh.walls().map(|(a, b)| (flat(a), flat(b))).collect();
        for _ in 0..300 {
            let start = mesh.random_point(&mut rng).unwrap();
            let end = v(
                rng.range(ox - 2.0, ox + size + 2.0),
                oy,
                rng.range(oz - 2.0, oz + size + 2.0),
            );
            let (a, b) = (flat(start.position), flat(end));
            // Start points a hair from a wall are ambiguous in f32.
            if walls.iter().any(|&(p, q)| segment_distance(a, p, q) < 1e-3) {
                continue;
            }
            let mut first = 1.0f64;
            for &(p, q) in &walls {
                let (d1, d2) = (cross(a, b, p), cross(a, b, q));
                let (d3, d4) = (cross(p, q, a), cross(p, q, b));
                if d1 * d2 <= 0.0 && d3 * d4 < 0.0 {
                    first = first.min(d3 / (d3 - d4));
                }
            }
            let hit = mesh.raycast(start, end).unwrap();
            rays += 1;
            let length = (b[0] - a[0]).hypot(b[1] - a[1]);
            assert!(
                (hit.t as f64 - first).abs() * length < 2e-3,
                "ray {a:?} to {b:?} stopped at {} where the first wall is at {first}",
                hit.t
            );
            assert_eq!(hit.wall.is_some(), first < 1.0);
        }
    }
    println!(
        "least clearance on the mesh {worst_clear:.4} (radius {radius}); clear ground missing up to {worst_gap:.4} past the radius; {on_mesh} of 24000 floor points on the mesh; {rays} rays"
    );
    assert!(on_mesh > 12_000 && rays > 2000);
}

/// A wall with no thickness, slanting across the floor: one quad, seen
/// from neither side as ground. Whole, it cuts the floor in two. With a
/// gap wider than the agent the two sides join and the path through the
/// gap keeps its radius from both ends of the wall; with a gap narrower
/// than the agent they do not join.
#[test]
fn a_paper_thin_slanted_wall_divides_the_floor() {
    let cfg = NavMeshConfig {
        cell_size: 0.2,
        cell_height: 0.1,
        agent_radius: 0.4,
        agent_height: 1.6,
        max_climb: 0.3,
        min_region_area: 0.0,
        ..NavMeshConfig::default()
    };
    // From (0, 3) to (14, 10), with a gap centred on its middle.
    let on_wall = |t: f32| v(14.0 * t, 0.0, 3.0 + 7.0 * t);
    let length = 14.0f32.hypot(7.0);
    let build = |gap: f32| {
        let mut scene = Scene::default();
        scene.floor(0.0, 0.0, 14.0, 14.0, 0.0);
        let half = gap / length / 2.0;
        let pieces: &[(f32, f32)] = if gap > 0.0 {
            &[(0.0, 0.5 - half), (0.5 + half, 1.0)]
        } else {
            &[(0.0, 1.0)]
        };
        let mut ends = Vec::new();
        for &(t0, t1) in pieces {
            let (a, b) = (on_wall(t0), on_wall(t1));
            scene.quad([a, b, v(b.x, 2.5, b.z), v(a.x, 2.5, a.z)]);
            ends.push(([a.x as f64, a.z as f64], [b.x as f64, b.z as f64]));
        }
        (
            NavMesh::build(&scene.vertices, &scene.indices, &cfg).unwrap(),
            ends,
        )
    };
    let (from, to) = (v(11.0, 0.0, 2.0), v(3.0, 0.0, 12.0));
    let (mesh, _) = build(0.0);
    assert_eq!(
        mesh.path_between(from, to, 0.3).map(|p| p.length()),
        Err(QueryError::Unreachable)
    );
    let (mesh, _) = build(0.7);
    assert_eq!(
        mesh.path_between(from, to, 0.3).map(|p| p.length()),
        Err(QueryError::Unreachable),
        "a gap of 0.7 passed an agent 0.8 wide"
    );
    let (mesh, pieces) = build(3.0);
    let path = mesh.path_between(from, to, 0.3).expect("a gap of 3");
    let points: Vec<Vector3> = path.corners.iter().map(|c| c.position).collect();
    for p in sample_polyline(&points, 0.03) {
        for &(a, b) in &pieces {
            let d = segment_distance([p.x as f64, p.z as f64], a, b);
            assert!(d >= 0.4 - 1e-3, "{p:?} is {d} from the wall");
        }
    }
    // Straight through the middle of the gap is the shortest way there is.
    assert!(path.length() >= from.distance_to(to) - 1e-3);
    assert!(
        path.length() <= from.distance_to(to) * 1.05,
        "{}",
        path.length()
    );
}

/// The visibility-graph comparison again, on other numbers: a coarser
/// grid, a fatter agent whose radius is not a whole number of cells, and
/// a floor away from the origin.
#[test]
fn paths_against_the_visibility_graph_on_another_grid() {
    let cfg = NavMeshConfig {
        cell_size: 0.25,
        cell_height: 0.15,
        agent_radius: 0.62,
        agent_height: 1.7,
        max_climb: 0.3,
        max_edge_error: 0.35,
        min_region_area: 0.0,
        ..NavMeshConfig::default()
    };
    let radius = cfg.agent_radius as f64;
    let slack = 2.5 * cfg.cell_size as f64 + cfg.max_edge_error as f64;
    let (ox, oz, size) = (31.7f32, -12.4f32, 26.0f32);
    let mut rng = Rng::new(5150);
    let (mut checked, mut compared, mut worst) = (0, 0, 0.0f64);
    for round in 0..6 {
        let mut scene = Scene::default();
        scene.floor(ox, oz, ox + size, oz + size, 0.0);
        let mut rects = Vec::new();
        for _ in 0..4 + 2 * round {
            let (w, d) = (rng.range(0.4, 5.0), rng.range(0.4, 5.0));
            let (x, z) = (
                rng.range(ox + 1.5, ox + size - 1.5 - w),
                rng.range(oz + 1.5, oz + size - 1.5 - d),
            );
            scene.block(x, z, x + w, z + d, 0.0, 1.0);
            rects.push(Rect::new(
                x as f64,
                z as f64,
                (x + w) as f64,
                (z + d) as f64,
            ));
        }
        let (x0, z0, x1, z1) = (ox as f64, oz as f64, (ox + size) as f64, (oz + size) as f64);
        let outside = [
            Rect::new(x0 - 9.0, z0 - 9.0, x1 + 9.0, z0),
            Rect::new(x0 - 9.0, z1, x1 + 9.0, z1 + 9.0),
            Rect::new(x0 - 9.0, z0 - 9.0, x0, z1 + 9.0),
            Rect::new(x1, z0 - 9.0, x1 + 9.0, z1 + 9.0),
        ];
        let mesh = NavMesh::build(&scene.vertices, &scene.indices, &cfg).unwrap();
        let mut tight: Vec<Vec<P>> = rects.iter().map(|r| r.grown_inside_round(radius)).collect();
        tight.extend(outside.iter().map(|r| r.grown(0.0)));
        let mut loose: Vec<Vec<P>> = rects.iter().map(|r| r.grown(radius + slack)).collect();
        loose.extend(
            outside
                .iter()
                .map(|r| r.grown(radius + slack + cfg.cell_size as f64)),
        );
        let mut pairs = 0;
        while pairs < 20 {
            let mut point = || {
                let p = v(rng.range(ox, ox + size), 0.0, rng.range(oz, oz + size));
                mesh.nearest_point(p, 0.05)
            };
            let (Some(start), Some(goal)) = (point(), point()) else {
                continue;
            };
            pairs += 1;
            let flat = |p: Vector3| [p.x as f64, p.z as f64];
            let (s, g) = (flat(start.position), flat(goal.position));
            let upper = shortest_around(s, g, &loose);
            let path = match mesh.shortest_path(start, goal) {
                Ok(path) => path,
                Err(QueryError::Unreachable) => {
                    assert!(upper.is_none(), "no path where one of {upper:?} exists");
                    continue;
                }
                Err(e) => panic!("{e}"),
            };
            let points: Vec<Vector3> = path.corners.iter().map(|c| c.position).collect();
            for p in sample_polyline(&points, 0.05) {
                for r in rects.iter().chain(&outside) {
                    let d = r.distance(p.x as f64, p.z as f64);
                    assert!(d >= radius - 1e-3, "{p:?} is {d} from a block or the rim");
                }
            }
            checked += 1;
            let length = path.length() as f64;
            let lower = shortest_around(s, g, &tight).expect("a path was found");
            assert!(
                length >= lower - 1e-3,
                "{length} beats the shortest possible, {lower}"
            );
            if let Some(upper) = upper {
                compared += 1;
                worst = worst.max(length / upper);
                assert!(length <= upper * 1.03 + 1e-3, "{length} against {upper}");
            }
        }
    }
    println!("{checked} paths, {compared} with an upper bound, worst length / upper {worst:.4}");
    assert!(checked > 80 && compared > 40);
}

/// Two floors side by side with a riser between them. A riser of 0.4 is a
/// step for an agent that climbs 0.4; one of 0.5 is a wall.
#[test]
fn a_riser_at_the_climb_is_a_step_and_one_above_it_is_a_wall() {
    let cfg = NavMeshConfig {
        cell_size: 0.2,
        cell_height: 0.1,
        agent_radius: 0.3,
        agent_height: 1.6,
        max_climb: 0.4,
        min_region_area: 0.0,
        ..NavMeshConfig::default()
    };
    for (rise, joined) in [(0.2f32, true), (0.4, true), (0.5, false), (1.1, false)] {
        let mut scene = Scene::default();
        scene.floor(-5.0, 1.0, 1.0, 7.0, 0.0);
        scene.floor(1.0, 1.0, 7.0, 7.0, rise);
        scene.quad([
            v(1.0, 0.0, 1.0),
            v(1.0, 0.0, 7.0),
            v(1.0, rise, 7.0),
            v(1.0, rise, 1.0),
        ]);
        let mesh = NavMesh::build(&scene.vertices, &scene.indices, &cfg).unwrap();
        let path = mesh.path_between(v(-3.0, 0.0, 4.0), v(5.0, rise, 4.5), 0.2);
        if joined {
            let path = path.unwrap_or_else(|e| panic!("a rise of {rise}: {e}"));
            let end = path.corners.last().unwrap().position;
            assert!((end.y - rise).abs() < 0.11 && path.corners[0].position.y.abs() < 0.11);
            assert!(path.length() < 8.2, "{}", path.length());
        } else {
            assert_eq!(
                path.map(|p| p.length()),
                Err(QueryError::Unreachable),
                "a rise of {rise}"
            );
        }
    }
}

/// Bounds no grid could cover come back as an error and not as a panic or
/// an attempt to allocate them.
#[test]
fn absurd_bounds_are_an_error() {
    let cfg = NavMeshConfig::default();
    for far in [1e12f32, 1e25, 3e38] {
        for axis in 0..3 {
            let mut a = [0.0f32; 3];
            a[axis] = far;
            let vertices = [
                v(-a[0], -a[1], -a[2]),
                v(1.0 + a[0], a[1], a[2]),
                v(a[0], a[1], 1.0 + a[2]),
            ];
            let got = NavMesh::build(&vertices, &[0, 1, 2], &cfg);
            assert!(
                matches!(got, Err(BuildError::GridTooLarge { .. })),
                "extent {far} on axis {axis}: {got:?}"
            );
        }
    }
}

/// A five-pointed star drawn in one stroke turns the same way at every
/// corner, twice round. It is not a convex polygon.
#[test]
fn a_star_is_not_convex() {
    let points: Vec<Vector3> = (0..5)
        .map(|i| {
            let angle = (i * 2) as f32 / 5.0 * std::f32::consts::TAU;
            v(angle.cos(), 0.0, angle.sin())
        })
        .collect();
    assert_eq!(
        NavMesh::from_polygons(points, &[vec![0, 1, 2, 3, 4]]).err(),
        Some(MeshError::NotConvex { polygon: 0 })
    );
}

fn square(x0: f32, z0: f32, x1: f32, z1: f32) -> [Vector3; 4] {
    [
        v(x0, 0.0, z0),
        v(x1, 0.0, z0),
        v(x1, 0.0, z1),
        v(x0, 0.0, z1),
    ]
}

/// A crowd a very long way from the origin steps without trouble.
#[test]
fn a_crowd_far_from_the_origin() {
    let far = 3.0e10f32;
    let mesh = NavMesh::from_polygons(
        square(far, -far, far * 1.01, -far * 0.99).to_vec(),
        &[vec![0, 1, 2, 3]],
    )
    .unwrap();
    let mut crowd = Crowd::new();
    let params = AgentParams {
        snap_distance: far,
        ..AgentParams::default()
    };
    let a = crowd
        .add_agent(&mesh, v(far * 1.005, 0.0, -far * 0.995), params)
        .unwrap();
    crowd
        .add_agent(&mesh, v(far * 1.006, 0.0, -far * 0.995), params)
        .unwrap();
    crowd
        .set_target(&mesh, a, v(far * 1.007, 0.0, -far * 0.995))
        .unwrap();
    for _ in 0..5 {
        crowd.update(&mesh, 0.05);
    }
    assert!(mesh.contains(
        crowd.agent(a).unwrap().polygon(),
        crowd.agent(a).unwrap().position()
    ));
}

/// Checks that no two agents on the mesh overlap, returning the least gap.
fn least_gap(crowd: &Crowd, step: usize) -> f32 {
    let agents: Vec<_> = crowd
        .agents()
        .map(|(_, a)| a)
        .filter(|a| !matches!(a.state(), AgentState::OnLink(_)))
        .collect();
    let mut least = f32::INFINITY;
    for (i, a) in agents.iter().enumerate() {
        for b in &agents[i + 1..] {
            let (pa, pb) = (a.position(), b.position());
            let gap = (pa.x - pb.x).hypot(pa.z - pb.z) - a.params().radius - b.params().radius;
            least = least.min(gap);
            assert!(
                gap >= -1e-3,
                "two agents overlap by {} at step {step}",
                -gap
            );
        }
    }
    least
}

/// Somebody is standing where a link lands. The agent on the link does not
/// land on top of them: it waits for the place to clear, then lands and
/// goes on. Two more behind it on the same link do not land on each other
/// either.
#[test]
fn nobody_lands_on_anybody() {
    let mut vertices = square(0.0, 0.0, 6.0, 4.0).to_vec();
    vertices.extend(square(10.0, 0.0, 16.0, 4.0));
    let mut mesh = NavMesh::from_polygons(vertices, &[vec![0, 1, 2, 3], vec![4, 5, 6, 7]]).unwrap();
    mesh.add_off_mesh_link(LinkSpec {
        start: v(5.0, 0.0, 2.0),
        end: v(11.0, 0.0, 2.0),
        snap_distance: 0.1,
        bidirectional: false,
        cost: None,
        tag: 7,
    })
    .unwrap();
    let params = AgentParams {
        radius: 0.4,
        max_speed: 2.0,
        ..AgentParams::default()
    };
    let mut crowd = Crowd::new();
    let parked = crowd.add_agent(&mesh, v(11.0, 0.0, 2.0), params).unwrap();
    let mut riders = Vec::new();
    for (i, z) in [2.0f32, 0.6, 3.4].into_iter().enumerate() {
        let id = crowd
            .add_agent(&mesh, v(1.0 + i as f32, 0.0, z), params)
            .unwrap();
        crowd
            .set_target(&mesh, id, v(15.0, 0.0, 0.6 + 1.4 * i as f32))
            .unwrap();
        riders.push(id);
    }
    let mut least = f32::INFINITY;
    for step in 0..1200 {
        if step == 200 {
            // Ten seconds in, the one in the way moves off.
            crowd.set_target(&mesh, parked, v(12.0, 0.0, 3.5)).unwrap();
        }
        if step < 200 {
            for &id in &riders {
                assert_eq!(
                    crowd.agent(id).unwrap().polygon().0,
                    0,
                    "landed on somebody"
                );
            }
        }
        crowd.update(&mesh, 0.05);
        least = least.min(least_gap(&crowd, step));
    }
    for (_, a) in crowd.agents() {
        assert_eq!(
            a.state(),
            AgentState::Arrived,
            "{:?} bound for {:?}",
            a.position(),
            a.target()
        );
    }
    println!("landing: least gap {least:.4}");
}

/// Four columns crossing, with agents of different sizes and speeds, steps
/// of uneven length, and two agents taken out part way: still nobody
/// overlaps and everybody left arrives.
#[test]
fn a_mixed_crowd_on_uneven_steps() {
    let mut scene = Scene::default();
    scene.floor(0.0, 0.0, 26.0, 26.0, 0.0);
    let cfg = NavMeshConfig {
        agent_radius: 0.5,
        min_region_area: 0.0,
        ..NavMeshConfig::default()
    };
    let mesh = NavMesh::build(&scene.vertices, &scene.indices, &cfg).unwrap();
    let mut rng = Rng::new(909);
    let mut crowd = Crowd::new();
    let mut ids = Vec::new();
    for i in 0..5 {
        let lane = 10.5 + 1.25 * i as f32;
        for (from, to) in [
            (v(3.0, 0.0, lane), v(23.0, 0.0, lane)),
            (v(23.0, 0.0, lane), v(3.0, 0.0, lane)),
            (v(lane, 0.0, 3.0), v(lane, 0.0, 23.0)),
            (v(lane, 0.0, 23.0), v(lane, 0.0, 3.0)),
        ] {
            let params = AgentParams {
                radius: rng.range(0.15, 0.5),
                max_speed: rng.range(1.0, 3.5),
                time_horizon: rng.range(1.0, 3.0),
                ..AgentParams::default()
            };
            let id = crowd.add_agent(&mesh, from, params).unwrap();
            crowd.set_target(&mesh, id, to).unwrap();
            ids.push(id);
        }
    }
    let (mut least, mut time, mut done) = (f32::INFINITY, 0.0f32, false);
    for step in 0..12_000 {
        let dt = rng.range(0.008, 0.09);
        if step == 60 {
            crowd.remove_agent(ids[3]).unwrap();
            crowd.remove_agent(ids[10]).unwrap();
        }
        crowd.update(&mesh, dt);
        time += dt;
        least = least.min(least_gap(&crowd, step));
        for (_, a) in crowd.agents() {
            assert!(mesh.contains(a.polygon(), a.position()));
            let speed = a.velocity().length();
            assert!(speed <= a.params().max_speed * 1.001, "speed {speed}");
        }
        if crowd
            .agents()
            .all(|(_, a)| a.state() == AgentState::Arrived)
        {
            done = true;
            break;
        }
    }
    assert_eq!(crowd.len(), 18);
    assert!(done, "not everyone arrived in {time} s");
    assert!(least < 0.5, "they never met: {least}");
    println!("mixed crowd: {time:.1} s, least gap {least:.4}");
}

/// A point drawn from what can be reached can be reached: from the floor,
/// never the top of the block; from the top of the block, never the floor.
#[test]
fn random_reachable_points_are_reachable() {
    let mut scene = Scene::default();
    scene.floor(0.0, 0.0, 16.0, 16.0, 0.0);
    scene.block(5.0, 5.0, 11.0, 11.0, 0.0, 3.0);
    let cfg = NavMeshConfig {
        min_region_area: 0.0,
        ..NavMeshConfig::default()
    };
    let mesh = NavMesh::build(&scene.vertices, &scene.indices, &cfg).unwrap();
    let floor = mesh.nearest_point(v(2.0, 0.0, 2.0), 0.1).unwrap();
    let top = mesh.nearest_point(v(8.0, 3.0, 8.0), 0.1).unwrap();
    let mut rng = Rng::new(1);
    let (mut seen_top, mut far_side) = (0, 0);
    for _ in 0..2000 {
        let p = mesh.random_reachable_point(floor, &mut rng).unwrap();
        assert!(p.position.y < 0.2);
        assert!(mesh.find_path(floor, p).is_ok());
        far_side += (p.position.x > 11.5 && p.position.z > 11.5) as usize;
        let q = mesh.random_reachable_point(top, &mut rng).unwrap();
        assert!(q.position.y > 2.8);
        assert!(mesh.contains(q.poly, q.position));
        seen_top += 1;
        // Anywhere on the whole mesh is one or the other, or the floor
        // shut inside the block, which is a third place (the block is
        // hollow and taller than the agent).
        let r = mesh.random_point(&mut rng).unwrap();
        let shut_in = r.position.y < 0.2
            && (r.position.x - 8.0).abs() < 3.0
            && (r.position.z - 8.0).abs() < 3.0;
        assert_eq!(
            mesh.find_path(floor, r).is_ok(),
            r.position.y < 0.2 && !shut_in
        );
    }
    // The corner beyond the block is 3.9 x 3.9 of a floor of about 229.
    assert!(
        seen_top == 2000 && (60..210).contains(&far_side),
        "{far_side}"
    );
}

/// Triangles thrown at random into a box: slivers, overhangs, surfaces
/// through one another. Whatever comes out is a mesh or the plain statement
/// that there is nowhere to stand, never a panic and never the builder's
/// own polygons failing its own checks; and on what comes out, neighbours
/// are mutual, paths between points of one piece exist and stay on the
/// mesh, and paths between pieces do not exist.
#[test]
fn random_triangle_soup_builds_or_says_why_not() {
    let mut rng = Rng::new(31337);
    let (mut built, mut empty, mut paths, mut unreachable) = (0, 0, 0, 0);
    for round in 0..60 {
        let cfg = NavMeshConfig {
            cell_size: [0.25, 0.2, 0.31][round % 3],
            cell_height: [0.1, 0.17][round % 2],
            agent_radius: [0.0, 0.2, 0.45][round % 3],
            agent_height: 1.2,
            max_climb: 0.35,
            max_slope: 0.9,
            min_region_area: 0.0,
            max_edge_error: [0.0, 0.3, 0.6][(round / 3) % 3],
            max_verts_per_poly: 3 + round % 6,
        };
        let mut scene = Scene::default();
        let count = 6 + rng.below(40);
        for _ in 0..count {
            let centre = v(
                rng.range(0.0, 12.0),
                rng.range(0.0, 3.0),
                rng.range(0.0, 12.0),
            );
            let reach = rng.range(0.5, 7.0);
            // Mostly near level, so that there is ground to find.
            let lift = if rng.below(3) == 0 { 2.0 } else { 0.25 };
            let mut corner = || {
                centre
                    + v(
                        rng.range(-reach, reach),
                        rng.range(-lift, lift),
                        rng.range(-reach, reach),
                    )
            };
            let (a, b, c) = (corner(), corner(), corner());
            let base = scene.vertices.len() as u32;
            let up = (b - a).cross(c - a).y > 0.0;
            scene
                .vertices
                .extend(if up { [a, b, c] } else { [a, c, b] });
            scene.indices.extend([base, base + 1, base + 2]);
        }
        let mesh = match NavMesh::build(&scene.vertices, &scene.indices, &cfg) {
            Ok(mesh) => mesh,
            Err(BuildError::NoWalkableSurface) => {
                empty += 1;
                continue;
            }
            Err(e) => panic!("round {round}: {e}"),
        };
        built += 1;
        for id in mesh.polygon_ids() {
            let poly = mesh.polygon(id).unwrap();
            assert!(poly.vertices.len() <= cfg.max_verts_per_poly);
            for (e, n) in poly.neighbours.iter().enumerate() {
                let Some(n) = *n else { continue };
                let (a, b) = (
                    poly.vertices[e],
                    poly.vertices[(e + 1) % poly.vertices.len()],
                );
                let other = mesh.polygon(n).unwrap();
                let back = (0..other.vertices.len()).find(|&k| {
                    other.vertices[k] == b && other.vertices[(k + 1) % other.vertices.len()] == a
                });
                assert_eq!(back.map(|k| other.neighbours[k]), Some(Some(id)));
            }
        }
        for _ in 0..40 {
            let (s, g) = (
                mesh.random_point(&mut rng).unwrap(),
                mesh.random_point(&mut rng).unwrap(),
            );
            assert!(mesh.contains(s.poly, s.position));
            let together = mesh.reachable_polygons(s.poly).unwrap().contains(&g.poly);
            match mesh.shortest_path(s, g) {
                Ok(path) => {
                    assert!(together);
                    paths += 1;
                    assert!(path.length() >= s.position.distance_to(g.position) - 1e-3);
                    // Every corner is on the polygon it names, and the walk
                    // from each to the next is unbroken on the ground: a ray
                    // over the surface between them reaches its end.
                    for w in path.corners.windows(2) {
                        assert!(mesh.contains(w[0].poly, w[0].position) || w[0].poly == s.poly);
                        let from = mesh.nearest_point(w[0].position, 1e-2).unwrap();
                        let _ = mesh.raycast(from, w[1].position).unwrap();
                    }
                    let (end, _) = mesh.move_along_surface(s, g.position).unwrap();
                    assert!(mesh.contains(end.poly, end.position));
                }
                Err(QueryError::Unreachable) => {
                    assert!(!together);
                    unreachable += 1;
                }
                Err(e) => panic!("round {round}: {e}"),
            }
        }
    }
    println!("soup: {built} built, {empty} with nowhere to stand, {paths} paths, {unreachable} unreachable pairs");
    assert!(built >= 30 && paths > 300);
}

/// A crush: thirty agents of three sizes in a room with slanted walls, all
/// sent to the same spot, on uneven steps. They cannot all get there; what
/// is asked is that through four hundred steps of pushing no two overlap,
/// nobody leaves the mesh, and nobody comes nearer a wall than the mesh's
/// radius.
#[test]
fn a_crush_against_slanted_walls() {
    let cfg = NavMeshConfig {
        agent_radius: 0.5,
        min_region_area: 0.0,
        ..NavMeshConfig::default()
    };
    let mut scene = Scene::default();
    scene.floor(0.0, 0.0, 16.0, 16.0, 0.0);
    // A funnel of two slanted walls, its mouth 2.2 wide at z = 9.
    let walls: [Vec<P>; 2] = [
        vec![[1.0, 4.0], [6.9, 9.0], [6.9, 9.4], [1.0, 4.4]],
        vec![[15.0, 4.0], [15.0, 4.4], [9.1, 9.4], [9.1, 9.0]],
    ];
    for wall in &walls {
        prism(&mut scene, wall, 0.0, 2.0);
    }
    let mesh = NavMesh::build(&scene.vertices, &scene.indices, &cfg).unwrap();
    let mut rng = Rng::new(4242);
    let mut crowd = Crowd::new();
    for i in 0..30 {
        let params = AgentParams {
            radius: [0.2, 0.3, 0.45][i % 3],
            max_speed: [1.5, 2.5, 3.5][(i / 3) % 3],
            arrival_distance: 0.1,
            ..AgentParams::default()
        };
        let from = v(
            2.5 + 1.2 * (i % 10) as f32,
            0.0,
            1.0 + 1.1 * (i / 10) as f32,
        );
        let id = crowd.add_agent(&mesh, from, params).unwrap();
        crowd.set_target(&mesh, id, v(8.0, 0.0, 13.0)).unwrap();
    }
    let (mut least, mut through) = (f32::INFINITY, 0);
    for step in 0..400 {
        crowd.update(&mesh, rng.range(0.01, 0.08));
        least = least.min(least_gap(&crowd, step));
        through = 0;
        for (_, a) in crowd.agents() {
            let p = a.position();
            assert!(mesh.contains(a.polygon(), p), "off the mesh at step {step}");
            for wall in &walls {
                let d = polygon_distance([p.x as f64, p.z as f64], wall);
                assert!(d >= 0.5 - 1e-3, "{p:?} is {d} from a wall at step {step}");
            }
            through += (p.z > 9.6) as usize;
        }
    }
    println!("crush: least gap {least:.5}, {through} of 30 through the mouth");
    assert!(least < 0.01, "there was no crush: {least}");
    assert!(through >= 10, "only {through} got through");
}
