//! What the builder makes of small levels whose answer is known.

mod common;

use common::Scene;
use threers_math::{Rng, Vector3};
use threers_nav::{BuildError, NavMesh, NavMeshConfig, QueryError};

fn config() -> NavMeshConfig {
    NavMeshConfig {
        cell_size: 0.2,
        cell_height: 0.05,
        agent_radius: 0.4,
        agent_height: 1.6,
        max_climb: 0.3,
        max_slope: 45f32.to_radians(),
        min_region_area: 0.0,
        max_edge_error: 0.2,
        max_verts_per_poly: 6,
    }
}

fn v(x: f32, y: f32, z: f32) -> Vector3 {
    Vector3::new(x, y, z)
}

fn path(mesh: &NavMesh, from: Vector3, to: Vector3) -> Result<threers_nav::Path, QueryError> {
    mesh.path_between(from, to, 0.3)
}

/// A 20 x 20 floor on a 0.2 grid is 100 cells a side. The rim cell is a
/// ledge, and the radius of 0.4 takes the two cells inside it, so 94 cells
/// a side are left: 18.8 squared, exactly, as one convex polygon's worth
/// of rectangle.
#[test]
fn an_empty_floor_is_the_floor_less_its_margin() {
    let mut scene = Scene::default();
    scene.floor(-10.0, -10.0, 10.0, 10.0, 3.0);
    let mesh = NavMesh::build(&scene.vertices, &scene.indices, &config()).unwrap();
    assert!(
        (mesh.area() - 18.8 * 18.8).abs() < 1e-2,
        "area {}",
        mesh.area()
    );
    for p in mesh.vertices() {
        assert!(
            (p.y - 3.0).abs() < 1e-4,
            "the mesh is at the floor's height, not {}",
            p.y
        );
        assert!(p.x.abs() <= 9.4 + 1e-4 && p.z.abs() <= 9.4 + 1e-4);
    }
    // Every wall is on the square's outline.
    for (a, b) in mesh.walls() {
        for p in [a, b] {
            assert!((p.x.abs() - 9.4).abs() < 1e-4 || (p.z.abs() - 9.4).abs() < 1e-4);
        }
    }
    let total: f32 = mesh.walls().map(|(a, b)| a.distance_to(b)).sum();
    assert!(
        (total - 4.0 * 18.8).abs() < 1e-3,
        "outline of length {total}"
    );
}

/// Every polygon is convex and within the corner limit, and being
/// neighbours is mutual and across the same two vertices.
#[test]
fn polygons_are_convex_and_neighbours_are_mutual() {
    let mut rng = Rng::new(77);
    let mut scene = Scene::default();
    scene.floor(0.0, 0.0, 20.0, 20.0, 0.0);
    for _ in 0..8 {
        let (x, z) = (rng.range(1.0, 16.0), rng.range(1.0, 16.0));
        scene.block(
            x,
            z,
            x + rng.range(0.5, 3.0),
            z + rng.range(0.5, 3.0),
            0.0,
            1.0,
        );
    }
    for max_verts in [3, 4, 6, 12] {
        let cfg = NavMeshConfig {
            max_verts_per_poly: max_verts,
            ..config()
        };
        let mesh = NavMesh::build(&scene.vertices, &scene.indices, &cfg).unwrap();
        for id in mesh.polygon_ids() {
            let poly = mesh.polygon(id).unwrap();
            let n = poly.vertices.len();
            assert!(n >= 3 && n <= max_verts);
            let points = mesh.polygon_points(id);
            for i in 0..n {
                let (a, b, c) = (points[i], points[(i + 1) % n], points[(i + 2) % n]);
                let turn = (b.x - a.x) * (c.z - b.z) - (b.z - a.z) * (c.x - b.x);
                assert!(turn >= -1e-4, "a reflex corner");
                if let Some(other) = poly.neighbours[i] {
                    let theirs = mesh.polygon(other).unwrap();
                    let m = theirs.vertices.len();
                    let back = (0..m)
                        .find(|&j| theirs.neighbours[j] == Some(id))
                        .expect("neighbours are mutual");
                    assert_eq!(
                        (theirs.vertices[back], theirs.vertices[(back + 1) % m]),
                        (poly.vertices[(i + 1) % n], poly.vertices[i])
                    );
                }
            }
        }
    }
}

/// A floor, a platform 1.5 above it, and between them five steps each 0.25
/// high and 0.6 deep.
fn staircase(with_steps: bool) -> Scene {
    let mut scene = Scene::default();
    scene.floor(0.0, 0.0, 9.0, 8.0, 0.0);
    scene.block(9.0, 0.0, 15.0, 8.0, 0.0, 1.5);
    if with_steps {
        for i in 0..5 {
            let x = 6.0 + 0.6 * i as f32;
            scene.block(x, 2.0, x + 0.6, 6.0, 0.0, 0.25 * (i + 1) as f32);
        }
    }
    scene
}

/// Steps of 0.25 are climbed by an agent that climbs 0.3, and the path
/// rises from the floor to the platform. The same agent with no steps
/// faces a 1.5 wall; and an agent that climbs only 0.2 cannot take the
/// steps either. Both get an error, not a path.
#[test]
fn stairs_within_the_climb_connect_and_a_wall_does_not() {
    let (low, high) = (v(1.0, 0.0, 4.0), v(13.0, 1.5, 4.0));
    let stairs = staircase(true);
    let mesh = NavMesh::build(&stairs.vertices, &stairs.indices, &config()).unwrap();
    let up = path(&mesh, low, high).expect("the stairs connect the floors");
    // Heights are interpolated across each polygon from its corners, and a
    // corner at the foot of a step takes the step's height, so a height
    // read near steps is good to the climb and no better.
    assert!(up.corners[0].position.y.abs() <= 0.3);
    assert!((up.corners.last().unwrap().position.y - 1.5).abs() <= 0.3);
    // It is a walk of at least the straight distance and not much more.
    assert!(
        up.length() >= 12.0 && up.length() < 13.5,
        "length {}",
        up.length()
    );
    let down = path(&mesh, high, low).expect("and back down");
    assert!((down.length() - up.length()).abs() < 0.5);

    let wall = staircase(false);
    let mesh = NavMesh::build(&wall.vertices, &wall.indices, &config()).unwrap();
    assert_eq!(path(&mesh, low, high).unwrap_err(), QueryError::Unreachable);

    let timid = NavMeshConfig {
        max_climb: 0.2,
        ..config()
    };
    let mesh = NavMesh::build(&stairs.vertices, &stairs.indices, &timid).unwrap();
    assert_eq!(path(&mesh, low, high).unwrap_err(), QueryError::Unreachable);
}

/// A kerb 0.25 high across the whole floor is walked over by an agent
/// that climbs 0.3; a wall 0.5 high cuts the floor in two.
#[test]
fn a_kerb_is_crossed_and_a_low_wall_is_not() {
    for (height, crossed) in [(0.25, true), (0.5, false)] {
        let mut scene = Scene::default();
        scene.floor(0.0, 0.0, 12.0, 8.0, 0.0);
        scene.block(5.8, 0.0, 6.2, 8.0, 0.0, height);
        let mesh = NavMesh::build(&scene.vertices, &scene.indices, &config()).unwrap();
        let result = path(&mesh, v(2.0, 0.0, 4.0), v(10.0, 0.0, 4.0));
        if crossed {
            let length = result.expect("the kerb is stepped over").length();
            // Straight across, up 0.25 and down again.
            assert!((8.0..8.6).contains(&length), "length {length}");
        } else {
            assert_eq!(result.unwrap_err(), QueryError::Unreachable);
        }
    }
}

/// A ramp rising 3 over a run of 5.2 (30 degrees) is ground for an agent
/// that stands on 45 degrees; one rising 3 over 1.73 (60 degrees) is not.
#[test]
fn a_ramp_within_the_slope_connects_and_a_steep_one_does_not() {
    for (run, connects) in [(5.2, true), (1.73, false)] {
        let mut scene = Scene::default();
        scene.floor(0.0, 0.0, 6.0, 6.0, 0.0);
        scene.floor(6.0 + run, 0.0, 14.0 + run, 6.0, 3.0);
        scene.quad([
            v(6.0, 0.0, 1.0),
            v(6.0, 0.0, 5.0),
            v(6.0 + run, 3.0, 5.0),
            v(6.0 + run, 3.0, 1.0),
        ]);
        let mesh = NavMesh::build(&scene.vertices, &scene.indices, &config()).unwrap();
        let result = path(&mesh, v(2.0, 0.0, 3.0), v(10.0 + run, 3.0, 3.0));
        if connects {
            let path = result.expect("the ramp is ground");
            assert!((path.corners.last().unwrap().position.y - 3.0).abs() < 1e-3);
        } else {
            assert_eq!(result.unwrap_err(), QueryError::Unreachable);
        }
    }
}

/// Under a slab 1.0 above the floor an agent 1.6 tall does not fit: no
/// point of the mesh is under the slab, or within the radius of its edge.
/// Raise the slab to 2.0 and the floor under it is ground like the rest.
#[test]
fn a_low_ceiling_closes_the_floor_under_it() {
    for (clearance, open) in [(1.0, false), (2.0, true)] {
        let mut scene = Scene::default();
        scene.floor(0.0, 0.0, 12.0, 12.0, 0.0);
        scene.block(4.0, 4.0, 8.0, 8.0, clearance, clearance + 0.2);
        let mesh = NavMesh::build(&scene.vertices, &scene.indices, &config()).unwrap();
        let slab = common::Rect::new(4.0, 4.0, 8.0, 8.0);
        let mut rng = Rng::new(1);
        let mut under = 0;
        for _ in 0..4000 {
            let p = mesh.random_point(&mut rng).unwrap().position;
            if p.y > 0.5 {
                continue; // on top of the slab
            }
            let d = slab.distance(p.x as f64, p.z as f64);
            if open {
                under += (d == 0.0) as usize;
            } else {
                assert!(d >= 0.4 - 1e-4, "{p:?} is {d} from the slab");
            }
        }
        assert_eq!(under > 200, open);
    }
}

/// The top of a tall block is ground, but not ground that can be reached.
#[test]
fn an_island_is_an_error_not_a_path() {
    let mut scene = Scene::default();
    scene.floor(0.0, 0.0, 16.0, 16.0, 0.0);
    scene.block(5.0, 5.0, 11.0, 11.0, 0.0, 3.0);
    let mesh = NavMesh::build(&scene.vertices, &scene.indices, &config()).unwrap();
    let floor = mesh
        .nearest_point(v(2.0, 0.0, 2.0), 0.1)
        .expect("the floor");
    let top = mesh
        .nearest_point(v(8.0, 3.0, 8.0), 0.1)
        .expect("the top of the block");
    assert!((top.position.y - 3.0).abs() < 1e-3);
    assert_eq!(
        mesh.shortest_path(floor, top).unwrap_err(),
        QueryError::Unreachable
    );
    assert_eq!(
        mesh.shortest_path(top, floor).unwrap_err(),
        QueryError::Unreachable
    );
    assert_eq!(
        mesh.find_path(floor, top).unwrap_err(),
        QueryError::Unreachable
    );
    // Round the block on the floor is fine.
    let far = mesh.nearest_point(v(14.0, 0.0, 14.0), 0.1).unwrap();
    let round = mesh.shortest_path(floor, far).unwrap();
    // Straight to the block's corner grown by the radius, at about
    // (11.4, 4.6), and on: 9.75 + 9.75 if the corner is cut round, and up
    // to three cells further out on the grid.
    assert!(
        round.length() > 19.4 && round.length() < 20.2,
        "length {}",
        round.length()
    );
    // Nothing reachable from the floor is on the island, and the other way.
    let reachable = mesh.reachable_polygons(floor.poly).unwrap();
    assert!(!reachable.contains(&top.poly));
    let mut rng = Rng::new(5);
    for _ in 0..500 {
        let p = mesh.random_reachable_point(floor, &mut rng).unwrap();
        assert!(p.position.y.abs() < 1e-3 && reachable.contains(&p.poly));
        let q = mesh.random_reachable_point(top, &mut rng).unwrap();
        assert!((q.position.y - 3.0).abs() < 1e-3);
    }
    // With a minimum island size above the top's area, the top is dropped.
    let cfg = NavMeshConfig {
        min_region_area: 30.0,
        ..config()
    };
    let mesh = NavMesh::build(&scene.vertices, &scene.indices, &cfg).unwrap();
    assert!(mesh.nearest_point(v(8.0, 3.0, 8.0), 0.5).is_none());
}

/// A ground floor, and an upper floor at 3 over its eastern half, joined
/// by a ramp from the west. Under the upper floor and on it are different
/// places: the way from one to the other is out from under, up the ramp
/// and back, and the point nearest a position is on the floor nearer in
/// height.
#[test]
fn floors_over_floors_are_separate_ground() {
    let mut scene = Scene::default();
    scene.floor(0.0, 0.0, 20.0, 20.0, 0.0);
    scene.block(10.0, 0.0, 20.0, 20.0, 2.8, 3.0);
    scene.quad([
        v(2.0, 0.0, 8.0),
        v(2.0, 0.0, 12.0),
        v(10.0, 3.0, 12.0),
        v(10.0, 3.0, 8.0),
    ]);
    let mesh = NavMesh::build(&scene.vertices, &scene.indices, &config()).unwrap();
    let below = mesh.nearest_point(v(15.0, 0.2, 15.0), 0.5).unwrap();
    let above = mesh.nearest_point(v(15.0, 2.9, 15.0), 0.5).unwrap();
    assert!(below.position.y.abs() < 1e-3 && (above.position.y - 3.0).abs() < 1e-3);
    assert_ne!(below.poly, above.poly);
    let path = mesh.shortest_path(below, above).expect("up the ramp");
    // West to the foot of the ramp at x = 2, up its 8.5 of slope, and east
    // again: at least 13 + 8.5 + 5, and the detour to the ramp's line.
    assert!(
        path.length() > 27.0 && path.length() < 34.0,
        "length {}",
        path.length()
    );
    let west = path
        .corners
        .iter()
        .map(|c| c.position.x)
        .fold(f32::INFINITY, f32::min);
    assert!(
        west < 3.0,
        "the path turns at x = {west}, short of the ramp's foot"
    );
    // A ray along the ground floor passes under the upper one.
    let hit = mesh.raycast(below, v(15.0, 0.0, 5.0)).unwrap();
    assert!(hit.t == 1.0 && hit.position.y.abs() < 1e-3);

    // Heights: every point of the mesh is at the height of the ground
    // floor, the upper floor, or, over the ramp's footprint, the ramp
    // there, to within half the climb (the bend an outline or a polygon
    // may hide) and one cell of height.
    let mut rng = Rng::new(1);
    let mut worst = 0.0f32;
    for _ in 0..20_000 {
        let p = mesh.random_point(&mut rng).unwrap().position;
        let mut error = p.y.abs().min((p.y - 3.0).abs());
        if p.x > 2.0 && p.x < 10.0 && p.z > 8.0 && p.z < 12.0 {
            error = error.min((p.y - (p.x - 2.0) * 3.0 / 8.0).abs());
        }
        worst = worst.max(error);
    }
    assert!(
        worst <= 0.15 + 0.05,
        "a point of the mesh is {worst} from the ground"
    );
}

#[test]
fn bad_input_is_an_error() {
    let mut scene = Scene::default();
    scene.floor(0.0, 0.0, 10.0, 10.0, 0.0);
    let cfg = config();
    let build = |vertices: &[Vector3], indices: &[u32], cfg: &NavMeshConfig| {
        NavMesh::build(vertices, indices, cfg).map(|_| ())
    };
    assert_eq!(
        build(&scene.vertices, &[], &cfg),
        Err(BuildError::NoTriangles)
    );
    assert_eq!(
        build(&scene.vertices, &[0, 1], &cfg),
        Err(BuildError::IndexCount(2))
    );
    assert_eq!(
        build(&scene.vertices, &[0, 1, 9], &cfg),
        Err(BuildError::IndexOutOfRange {
            index: 9,
            vertices: 4
        })
    );
    let mut broken = scene.vertices.clone();
    broken[2].y = f32::NAN;
    assert_eq!(
        build(&broken, &scene.indices, &cfg),
        Err(BuildError::NonFiniteVertex { vertex: 2 })
    );
    for bad in [
        NavMeshConfig {
            cell_size: 0.0,
            ..cfg
        },
        NavMeshConfig {
            cell_height: f32::NAN,
            ..cfg
        },
        NavMeshConfig {
            agent_radius: -1.0,
            ..cfg
        },
        NavMeshConfig {
            max_climb: 2.0,
            ..cfg
        },
        NavMeshConfig {
            max_slope: 2.0,
            ..cfg
        },
        NavMeshConfig {
            max_verts_per_poly: 2,
            ..cfg
        },
    ] {
        assert!(matches!(
            build(&scene.vertices, &scene.indices, &bad),
            Err(BuildError::InvalidConfig(_))
        ));
    }
    let mut vast = Scene::default();
    vast.floor(0.0, 0.0, 5000.0, 5000.0, 0.0);
    assert!(matches!(
        build(&vast.vertices, &vast.indices, &cfg),
        Err(BuildError::GridTooLarge { .. })
    ));
    // A wall and nothing else; and a floor facing down.
    let wall = [v(0.0, 0.0, 0.0), v(5.0, 0.0, 0.0), v(5.0, 5.0, 0.0)];
    assert_eq!(
        build(&wall, &[0, 1, 2], &cfg),
        Err(BuildError::NoWalkableSurface)
    );
    let flipped: Vec<u32> = scene
        .indices
        .chunks(3)
        .flat_map(|t| [t[0], t[2], t[1]])
        .collect();
    assert_eq!(
        build(&scene.vertices, &flipped, &cfg),
        Err(BuildError::NoWalkableSurface)
    );
    // A floor narrower than the agent.
    let mut strip = Scene::default();
    strip.floor(0.0, 0.0, 10.0, 0.6, 0.0);
    assert_eq!(
        build(&strip.vertices, &strip.indices, &cfg),
        Err(BuildError::NoWalkableSurface)
    );
}
