//! Paths on a flat floor with rectangular obstacles, against exact shortest
//! paths.

mod common;

use common::{sample_polyline, shortest_around, Rect, Scene};
use threers_math::{Rng, Vector3};
use threers_nav::{NavMesh, NavMeshConfig, QueryError};

const SIZE: f32 = 24.0;

fn config() -> NavMeshConfig {
    NavMeshConfig {
        cell_size: 0.2,
        cell_height: 0.2,
        agent_radius: 0.5,
        agent_height: 1.6,
        max_climb: 0.4,
        max_edge_error: 0.2,
        min_region_area: 0.0,
        ..NavMeshConfig::default()
    }
}

/// A square floor with `count` random blocks on it, some overlapping.
fn level(rng: &mut Rng, count: usize) -> (Scene, Vec<Rect>) {
    let mut scene = Scene::default();
    scene.floor(0.0, 0.0, SIZE, SIZE, 0.0);
    let mut rects = Vec::new();
    for _ in 0..count {
        let (w, d) = (rng.range(0.6, 6.0), rng.range(0.6, 6.0));
        let (x, z) = (
            rng.range(1.0, SIZE - 1.0 - w),
            rng.range(1.0, SIZE - 1.0 - d),
        );
        // Lower than the agent is tall, so the hollow inside is not ground.
        scene.block(x, z, x + w, z + d, 0.0, 1.2);
        rects.push(Rect::new(
            x as f64,
            z as f64,
            (x + w) as f64,
            (z + d) as f64,
        ));
    }
    (scene, rects)
}

/// The four strips of nothing round the floor, as rectangles.
fn outside() -> [Rect; 4] {
    let s = SIZE as f64;
    [
        Rect::new(-9.0, -9.0, s + 9.0, 0.0),
        Rect::new(-9.0, s, s + 9.0, s + 9.0),
        Rect::new(-9.0, -9.0, 0.0, s + 9.0),
        Rect::new(s, -9.0, s + 9.0, s + 9.0),
    ]
}

/// For random pairs of points on random levels:
///
/// * no point of the path is within the agent's radius of a block, or off
///   the floor;
/// * the path is no shorter than the exact shortest path round the blocks
///   grown by the radius (taken as the octagons inside their rounded
///   outlines, so the bound is safe);
/// * where the level leaves room, it is no more than 3% longer than the
///   exact shortest path round the blocks grown by the radius plus what
///   the grid can cost: 2.5 cells of rasterization and erosion, the edge
///   error, and one more cell at the floor's rim for the ledge.
#[test]
fn paths_clear_obstacles_and_are_nearly_shortest() {
    let cfg = config();
    let radius = cfg.agent_radius as f64;
    let slack = 2.5 * cfg.cell_size as f64 + cfg.max_edge_error as f64;
    let rim = slack + cfg.cell_size as f64;
    let mut rng = Rng::new(2024);
    let (mut worst_low, mut worst_high, mut compared, mut checked) = (f64::INFINITY, 0.0f64, 0, 0);
    let (mut longest_over_lower, mut total_over_lower) = (0.0f64, 0.0f64);
    for round in 0..10 {
        let (scene, rects) = level(&mut rng, 3 + round);
        let mesh = NavMesh::build(&scene.vertices, &scene.indices, &cfg).expect("a floor");
        let mut tight: Vec<Vec<[f64; 2]>> =
            rects.iter().map(|r| r.grown_inside_round(radius)).collect();
        tight.extend(outside().iter().map(|r| r.grown(0.0)));
        let mut loose: Vec<Vec<[f64; 2]>> = rects.iter().map(|r| r.grown(radius + slack)).collect();
        loose.extend(outside().iter().map(|r| r.grown(radius + rim)));

        let mut pairs = 0;
        while pairs < 25 {
            let mut point = || {
                let p = Vector3::new(rng.range(0.0, SIZE), 0.0, rng.range(0.0, SIZE));
                mesh.nearest_point(p, 0.05)
            };
            let (Some(start), Some(goal)) = (point(), point()) else {
                continue;
            };
            pairs += 1;
            let (s, g) = (
                [start.position.x as f64, start.position.z as f64],
                [goal.position.x as f64, goal.position.z as f64],
            );
            let lower = shortest_around(s, g, &tight);
            let upper = shortest_around(s, g, &loose);
            let path = match mesh.shortest_path(start, goal) {
                Ok(path) => path,
                Err(QueryError::Unreachable) => {
                    assert!(
                        upper.is_none(),
                        "no path found where one of length {upper:?} exists"
                    );
                    continue;
                }
                Err(e) => panic!("{e}"),
            };
            let points: Vec<Vector3> = path.corners.iter().map(|c| c.position).collect();
            for p in sample_polyline(&points, 0.05) {
                let (x, z) = (p.x as f64, p.z as f64);
                for r in &rects {
                    assert!(
                        r.distance(x, z) >= radius - 1e-4,
                        "{p:?} is {} from a block",
                        r.distance(x, z)
                    );
                }
                assert!(
                    outside().iter().all(|r| r.distance(x, z) > 0.0),
                    "{p:?} is off the floor"
                );
            }
            checked += 1;
            let length = path.length() as f64;
            let lower = lower.expect("the mesh found a path, so one exists");
            assert!(
                length >= lower - 1e-3,
                "path of {length} is shorter than the shortest possible, {lower}"
            );
            worst_low = worst_low.min(length / lower.max(1e-9));
            longest_over_lower = longest_over_lower.max(length / lower.max(1e-9));
            total_over_lower += length / lower.max(1e-9);
            if let Some(upper) = upper {
                compared += 1;
                worst_high = worst_high.max(length / upper);
                assert!(
                    length <= upper * 1.03 + 1e-3,
                    "path of {length} against a shortest of {upper}"
                );
            }
        }
    }
    println!("{checked} paths, {compared} with an upper bound; length / lower >= {worst_low:.4}, length / upper <= {worst_high:.4}");
    println!(
        "length / lower: mean {:.4}, worst {longest_over_lower:.4}",
        total_over_lower / checked as f64
    );
    assert!(
        compared > 100,
        "only {compared} pairs had room for the upper bound"
    );
}

/// Whether two segments cross at a point inside both.
fn crosses(a: [f64; 2], b: [f64; 2], p: [f64; 2], q: [f64; 2]) -> bool {
    let side = |s: [f64; 2], t: [f64; 2], u: [f64; 2]| {
        (t[0] - s[0]) * (u[1] - s[1]) - (t[1] - s[1]) * (u[0] - s[0])
    };
    let (d1, d2, d3, d4) = (side(a, b, p), side(a, b, q), side(p, q, a), side(p, q, b));
    let eps = 1e-9;
    ((d1 > eps && d2 < -eps) || (d1 < -eps && d2 > eps))
        && ((d3 > eps && d4 < -eps) || (d3 < -eps && d4 > eps))
}

/// How good the corridor A* picks is, measured on the mesh itself: the
/// exact shortest path over the mesh is the shortest path in the
/// visibility graph of the start, the goal and the ends of the mesh's
/// walls, where two points see each other if the segment between them
/// crosses no wall and stays over the mesh. That graph is built here by
/// trying every pair against every wall.
///
/// No path the crate returns may be shorter than that, and they should
/// seldom be longer: A* places one point per polygon, so it can prefer a
/// corridor that is slightly worse than the best. The bound asserted, 6%
/// at worst and 0.5% on average, is what these levels show with some room;
/// it is a measurement and not a guarantee.
#[test]
fn paths_are_nearly_the_shortest_the_mesh_allows() {
    let cfg = config();
    let mut rng = Rng::new(404);
    let (mut worst, mut total, mut count, mut exact) = (1.0f64, 0.0f64, 0usize, 0usize);
    for round in 0..5 {
        let (scene, _) = level(&mut rng, 4 + 2 * round);
        let mesh = NavMesh::build(&scene.vertices, &scene.indices, &cfg).unwrap();
        let flat = |p: Vector3| [p.x as f64, p.z as f64];
        let walls: Vec<([f64; 2], [f64; 2])> =
            mesh.walls().map(|(a, b)| (flat(a), flat(b))).collect();
        let mut nodes: Vec<[f64; 2]> = Vec::new();
        for &(a, b) in &walls {
            for p in [a, b] {
                if !nodes.contains(&p) {
                    nodes.push(p);
                }
            }
        }
        let sees = |a: [f64; 2], b: [f64; 2]| {
            if walls.iter().any(|&(p, q)| crosses(a, b, p, q)) {
                return false;
            }
            // Through a wall's end and into what the wall encloses crosses
            // nothing; points along the way being off the mesh gives it away.
            (1..16).all(|i| {
                let t = i as f64 / 16.0;
                let m = Vector3::new(
                    (a[0] + (b[0] - a[0]) * t) as f32,
                    0.0,
                    (a[1] + (b[1] - a[1]) * t) as f32,
                );
                mesh.nearest_point(m, 2e-3).is_some()
            })
        };
        let n = nodes.len();
        let mut graph = vec![f64::INFINITY; n * n];
        for i in 0..n {
            for j in i + 1..n {
                if sees(nodes[i], nodes[j]) {
                    let d = (nodes[i][0] - nodes[j][0]).hypot(nodes[i][1] - nodes[j][1]);
                    graph[i * n + j] = d;
                    graph[j * n + i] = d;
                }
            }
        }
        let mut pairs = 0;
        while pairs < 30 {
            let (Some(start), Some(goal)) =
                (mesh.random_point(&mut rng), mesh.random_point(&mut rng))
            else {
                continue;
            };
            // The tops of the blocks are mesh too, each an island.
            if start.position.y > 0.5 || goal.position.y > 0.5 {
                continue;
            }
            pairs += 1;
            let (s, g) = (flat(start.position), flat(goal.position));
            let dist = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).hypot(a[1] - b[1]);
            // Dijkstra from the start over the wall ends, then to the goal.
            let mut best = if sees(s, g) {
                dist(s, g)
            } else {
                f64::INFINITY
            };
            let mut d: Vec<f64> = nodes
                .iter()
                .map(|&p| {
                    if sees(s, p) {
                        dist(s, p)
                    } else {
                        f64::INFINITY
                    }
                })
                .collect();
            let mut done = vec![false; n];
            while let Some(i) = (0..n)
                .filter(|&i| !done[i] && d[i].is_finite())
                .min_by(|&i, &j| d[i].total_cmp(&d[j]))
            {
                done[i] = true;
                if d[i] >= best {
                    break;
                }
                if sees(nodes[i], g) {
                    best = best.min(d[i] + dist(nodes[i], g));
                }
                for j in 0..n {
                    d[j] = d[j].min(d[i] + graph[i * n + j]);
                }
            }
            let path = mesh
                .shortest_path(start, goal)
                .expect("the floor is one piece");
            let length = path.length() as f64;
            assert!(
                best.is_finite(),
                "the visibility graph finds no way where the mesh does"
            );
            assert!(
                length >= best - 1e-3,
                "a path of {length} where the shortest possible is {best}"
            );
            let ratio = length / best.max(1e-9);
            assert!(
                ratio <= 1.06,
                "a path of {length} where the shortest is {best}"
            );
            worst = worst.max(ratio);
            total += ratio;
            count += 1;
            exact += (ratio < 1.0 + 1e-4) as usize;
        }
    }
    let mean = total / count as f64;
    println!("{count} paths against the exact shortest on the mesh: mean {mean:.5}, worst {worst:.5}, {exact} exact");
    assert!(
        mean <= 1.005,
        "paths are {mean} times the shortest on average"
    );
}
