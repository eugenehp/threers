//! Queries against brute force on built meshes.

mod common;

use common::Scene;
use threers_math::{Rng, Vector3};
use threers_nav::{CornerKind, LinkError, LinkSpec, NavMesh, NavMeshConfig, NavPoint, QueryError};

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

fn v(x: f32, y: f32, z: f32) -> Vector3 {
    Vector3::new(x, y, z)
}

/// A 20 x 20 floor with a dozen low blocks. The blocks' tops are ground
/// too, but small enough to fall under the minimum island size, so the
/// mesh is the floor alone and flat.
fn cluttered() -> NavMesh {
    let mut rng = Rng::new(99);
    let mut scene = Scene::default();
    scene.floor(0.0, 0.0, 20.0, 20.0, 0.0);
    for _ in 0..12 {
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
    let mesh = NavMesh::build(
        &scene.vertices,
        &scene.indices,
        &NavMeshConfig {
            min_region_area: 9.0,
            ..config()
        },
    )
    .unwrap();
    assert!(mesh.vertices().iter().all(|p| p.y.abs() < 1e-4));
    mesh
}

/// Where along a to b it first meets the segment p to q, in doubles.
fn segment_hit(a: Vector3, b: Vector3, p: Vector3, q: Vector3) -> Option<f64> {
    let (ax, az, bx, bz) = (a.x as f64, a.z as f64, b.x as f64, b.z as f64);
    let (px, pz, qx, qz) = (p.x as f64, p.z as f64, q.x as f64, q.z as f64);
    let denominator = (bx - ax) * (qz - pz) - (bz - az) * (qx - px);
    if denominator.abs() < 1e-12 {
        return None;
    }
    let t = ((px - ax) * (qz - pz) - (pz - az) * (qx - px)) / denominator;
    let s = ((px - ax) * (bz - az) - (pz - az) * (bx - ax)) / denominator;
    ((0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&s)).then_some(t)
}

fn point_segment_distance(p: Vector3, a: Vector3, b: Vector3) -> f64 {
    let (px, pz) = (p.x as f64 - a.x as f64, p.z as f64 - a.z as f64);
    let (ex, ez) = (b.x as f64 - a.x as f64, b.z as f64 - a.z as f64);
    let t = ((px * ex + pz * ez) / (ex * ex + ez * ez)).clamp(0.0, 1.0);
    (px - ex * t).hypot(pz - ez * t)
}

/// A ray over the surface stops at the first wall it meets, and the walls
/// are the edges with no neighbour: so the answer is the nearest crossing
/// of the ray with any of them, found by trying them all.
#[test]
fn raycast_stops_at_the_first_wall() {
    let mesh = cluttered();
    let walls: Vec<(Vector3, Vector3)> = mesh.walls().collect();
    let mut rng = Rng::new(3);
    let (mut hits, mut clear) = (0, 0);
    for _ in 0..3000 {
        let start = mesh.random_point(&mut rng).unwrap();
        let end = v(rng.range(-2.0, 22.0), 0.0, rng.range(-2.0, 22.0));
        // A start within rounding of a wall can be on either side of it.
        if walls
            .iter()
            .any(|&(a, b)| point_segment_distance(start.position, a, b) < 1e-3)
        {
            continue;
        }
        let expected = walls
            .iter()
            .filter_map(|&(a, b)| segment_hit(start.position, end, a, b))
            .fold(1.0f64, f64::min);
        let hit = mesh.raycast(start, end).unwrap();
        assert!(
            (hit.t as f64 - expected).abs() < 1e-3,
            "stopped at {} and the first wall is at {expected}",
            hit.t
        );
        assert_eq!(hit.wall.is_some(), expected < 1.0);
        assert!(mesh.contains(hit.poly, hit.position) || hit.wall.is_some());
        let along = start
            .position
            .lerp(v(end.x, start.position.y, end.z), hit.t);
        assert!((hit.position.x - along.x).abs() < 1e-3 && (hit.position.z - along.z).abs() < 1e-3);
        assert_eq!(hit.visited.first(), Some(&start.poly));
        assert_eq!(hit.visited.last(), Some(&hit.poly));
        if let Some(n) = hit.normal() {
            // The wall faces the ray.
            assert!(n.x * (end.x - start.position.x) + n.z * (end.z - start.position.z) <= 1e-4);
            hits += 1;
        } else {
            clear += 1;
        }
    }
    assert!(hits > 500 && clear > 300, "{hits} hits, {clear} clear");
}

/// The nearest point of a flat mesh to any point is the point itself if a
/// polygon is under it, and otherwise the nearest point of the nearest
/// wall, the walls being the whole outline.
#[test]
fn nearest_point_is_nearest() {
    let mesh = cluttered();
    let walls: Vec<(Vector3, Vector3)> = mesh.walls().collect();
    let mut rng = Rng::new(31);
    let mut outside = 0;
    for _ in 0..3000 {
        let p = v(rng.range(-3.0, 23.0), 0.0, rng.range(-3.0, 23.0));
        let on_mesh = mesh.polygon_ids().any(|id| mesh.contains(id, p));
        let expected = if on_mesh {
            0.0
        } else {
            walls
                .iter()
                .map(|&(a, b)| point_segment_distance(p, a, b))
                .fold(f64::INFINITY, f64::min)
        };
        let found = mesh.nearest_point(p, 100.0).unwrap();
        assert!((p.distance_to(found.position) as f64 - expected).abs() < 1e-3);
        assert!(mesh.contains(found.poly, found.position) || !on_mesh);
        // And not found when the search stops short of it.
        if expected > 0.01 {
            outside += 1;
            assert!(mesh.nearest_point(p, expected as f32 * 0.9).is_none());
        }
    }
    assert!(outside > 500);
    assert!(mesh.nearest_point(v(f32::NAN, 0.0, 0.0), 1.0).is_none());
}

/// Of two floors one above the other, the nearest point is on the floor
/// nearer in height.
#[test]
fn nearest_point_minds_the_height() {
    let mut scene = Scene::default();
    scene.floor(0.0, 0.0, 10.0, 10.0, 0.0);
    scene.floor(0.0, 0.0, 10.0, 10.0, 4.0);
    let mesh = NavMesh::build(&scene.vertices, &scene.indices, &config()).unwrap();
    assert!(
        mesh.nearest_point(v(5.0, 1.0, 5.0), 9.0)
            .unwrap()
            .position
            .y
            .abs()
            < 1e-3
    );
    assert!(
        (mesh
            .nearest_point(v(5.0, 3.5, 5.0), 9.0)
            .unwrap()
            .position
            .y
            - 4.0)
            .abs()
            < 1e-3
    );
    let upper = mesh.nearest_point(v(5.0, 4.0, 5.0), 0.1).unwrap();
    let lower = mesh.nearest_point(v(5.0, 0.0, 5.0), 0.1).unwrap();
    assert_eq!(
        mesh.find_path(lower, upper).unwrap_err(),
        QueryError::Unreachable
    );
}

/// Random points are uniform by area: on an empty square floor, each cell
/// of a 5 x 5 grid over the mesh gets its twenty-fifth of 50 000 points to
/// within 10%, where the standard deviation of the count is about 2%.
#[test]
fn random_points_are_uniform() {
    let mut scene = Scene::default();
    scene.floor(0.0, 0.0, 12.0, 12.0, 0.0);
    // A triangle limit, so the fan and the area weighting both matter.
    let cfg = NavMeshConfig {
        max_verts_per_poly: 3,
        ..config()
    };
    let mesh = NavMesh::build(&scene.vertices, &scene.indices, &cfg).unwrap();
    // 60 cells, less the rim and two for the radius on each side: 0.6 to 11.4.
    let (lo, side) = (0.6f32, 10.8f32);
    let mut counts = [0usize; 25];
    let mut rng = Rng::new(8);
    let start = mesh.nearest_point(v(6.0, 0.0, 6.0), 0.1).unwrap();
    for i in 0..50_000 {
        let p = if i % 2 == 0 {
            mesh.random_point(&mut rng).unwrap()
        } else {
            mesh.random_reachable_point(start, &mut rng).unwrap()
        };
        assert!(mesh.contains(p.poly, p.position));
        let (cx, cz) = (
            (p.position.x - lo) / side * 5.0,
            (p.position.z - lo) / side * 5.0,
        );
        assert!(
            (0.0..5.0).contains(&cx) && (0.0..5.0).contains(&cz),
            "{:?} is off the mesh",
            p.position
        );
        counts[cx as usize + cz as usize * 5] += 1;
    }
    for count in counts {
        assert!(
            (1800..=2200).contains(&count),
            "{count} of 50000 in one twenty-fifth"
        );
    }
}

/// Moving a point towards somewhere off the mesh leaves it on the mesh, as
/// far along as sliding on the walls takes it. On a square that is the
/// target clamped to the square.
#[test]
fn moving_along_the_surface_slides_on_walls() {
    let mut scene = Scene::default();
    scene.floor(0.0, 0.0, 12.0, 12.0, 0.0);
    let mesh = NavMesh::build(&scene.vertices, &scene.indices, &config()).unwrap();
    let mut rng = Rng::new(12);
    for _ in 0..500 {
        let start = mesh.random_point(&mut rng).unwrap();
        let target = v(rng.range(-6.0, 18.0), 0.0, rng.range(-6.0, 18.0));
        let (end, visited) = mesh.move_along_surface(start, target).unwrap();
        let clamped = v(target.x.clamp(0.6, 11.4), 0.0, target.z.clamp(0.6, 11.4));
        assert!(
            end.position.distance_to(clamped) < 2e-3,
            "{:?} and not {clamped:?}",
            end.position
        );
        assert!(mesh.contains(end.poly, end.position));
        assert_eq!(visited.last(), Some(&end.poly));
    }
}

/// A floor and the top of a block 3 high, 6 x 6, in its middle.
fn island() -> (NavMesh, NavPoint, NavPoint) {
    let mut scene = Scene::default();
    scene.floor(0.0, 0.0, 16.0, 16.0, 0.0);
    scene.block(5.0, 5.0, 11.0, 11.0, 0.0, 3.0);
    let mesh = NavMesh::build(&scene.vertices, &scene.indices, &config()).unwrap();
    let floor = mesh.nearest_point(v(1.0, 0.0, 8.0), 0.1).unwrap();
    let top = mesh.nearest_point(v(8.0, 3.0, 8.0), 0.1).unwrap();
    (mesh, floor, top)
}

/// A one-way link up onto an island makes the island reachable and not
/// the floor from it; the path walks to the link, takes it, and walks on.
/// Making it two-way opens the way back.
#[test]
fn an_off_mesh_link_is_an_edge_of_the_graph() {
    let (mut mesh, floor, top) = island();
    assert_eq!(
        mesh.shortest_path(floor, top).unwrap_err(),
        QueryError::Unreachable
    );
    let spec = LinkSpec {
        start: v(4.0, 0.0, 8.0),
        end: v(6.2, 3.0, 8.0),
        snap_distance: 0.5,
        bidirectional: false,
        cost: None,
        tag: 7,
    };
    let ladder = mesh.add_off_mesh_link(spec).unwrap();
    let link = *mesh.off_mesh_link(ladder).unwrap();
    assert_eq!(link.tag, 7);
    assert!(link.start.position.y.abs() < 1e-3 && (link.end.position.y - 3.0).abs() < 1e-3);

    let path = mesh.shortest_path(floor, top).expect("up the ladder");
    let kinds: Vec<CornerKind> = path.corners.iter().map(|c| c.kind).collect();
    let hop = threers_nav::LinkHop {
        link: ladder,
        reversed: false,
    };
    assert_eq!(
        kinds,
        vec![
            CornerKind::Start,
            CornerKind::LinkStart(hop),
            CornerKind::LinkEnd(hop),
            CornerKind::End
        ]
    );
    assert_eq!(path.corners[1].position, link.start.position);
    assert_eq!(path.corners[2].position, link.end.position);
    let exact = floor.position.distance_to(link.start.position)
        + link.start.position.distance_to(link.end.position)
        + link.end.position.distance_to(top.position);
    assert!((path.length() - exact).abs() < 1e-4);
    assert_eq!(path.polys.hops.iter().flatten().count(), 1);
    assert!(mesh
        .reachable_polygons(floor.poly)
        .unwrap()
        .contains(&top.poly));
    // One way only.
    assert_eq!(
        mesh.shortest_path(top, floor).unwrap_err(),
        QueryError::Unreachable
    );
    assert!(!mesh
        .reachable_polygons(top.poly)
        .unwrap()
        .contains(&floor.poly));

    let back = mesh
        .add_off_mesh_link(LinkSpec {
            bidirectional: true,
            start: v(12.0, 0.0, 8.0),
            end: v(10.0, 3.0, 8.0),
            ..spec
        })
        .unwrap();
    let down = mesh
        .shortest_path(top, floor)
        .expect("down the other ladder");
    let hop = threers_nav::LinkHop {
        link: back,
        reversed: true,
    };
    assert!(down
        .corners
        .iter()
        .any(|c| c.kind == CornerKind::LinkStart(hop)));

    // Ends that are nowhere near the mesh.
    let lost = LinkSpec {
        start: v(8.0, 9.0, 8.0),
        ..spec
    };
    assert_eq!(mesh.add_off_mesh_link(lost), Err(LinkError::StartOffMesh));
    let lost = LinkSpec {
        end: v(40.0, 0.0, 8.0),
        ..spec
    };
    assert_eq!(mesh.add_off_mesh_link(lost), Err(LinkError::EndOffMesh));
    assert!(matches!(
        mesh.add_off_mesh_link(LinkSpec {
            cost: Some(-1.0),
            ..spec
        }),
        Err(LinkError::InvalidValue(_))
    ));
}

/// A link is taken when it is cheaper than walking and not when it is
/// dearer: a shortcut across a long wall, with the walk round the wall's
/// end as the other way.
#[test]
fn a_link_is_weighed_against_walking() {
    let mut scene = Scene::default();
    scene.floor(0.0, 0.0, 20.0, 10.0, 0.0);
    scene.block(0.0, 4.8, 16.0, 5.2, 0.0, 1.0);
    let mut mesh = NavMesh::build(&scene.vertices, &scene.indices, &config()).unwrap();
    let (a, b) = (
        mesh.nearest_point(v(2.0, 0.0, 2.0), 0.1).unwrap(),
        mesh.nearest_point(v(2.0, 0.0, 8.0), 0.1).unwrap(),
    );
    let walked = mesh.shortest_path(a, b).unwrap().length();
    // Out to the wall's end at x = 16 and back: twice 14 and some.
    assert!(walked > 28.0 && walked < 32.0, "walked {walked}");
    let vault = LinkSpec {
        start: v(2.0, 0.0, 4.0),
        end: v(2.0, 0.0, 6.0),
        snap_distance: 0.3,
        bidirectional: true,
        cost: Some(100.0),
        tag: 0,
    };
    mesh.add_off_mesh_link(vault).unwrap();
    let dear = mesh.shortest_path(a, b).unwrap();
    assert!(dear.polys.hops.iter().all(Option::is_none) && (dear.length() - walked).abs() < 1e-4);
    mesh.add_off_mesh_link(LinkSpec {
        cost: Some(3.0),
        ..vault
    })
    .unwrap();
    let cheap = mesh.shortest_path(a, b).unwrap();
    assert_eq!(cheap.polys.hops.iter().flatten().count(), 1);
    assert!(
        (cheap.length() - 6.0).abs() < 0.2,
        "length {}",
        cheap.length()
    );
}

#[test]
fn bad_queries_are_errors() {
    let (mesh, floor, _) = island();
    let nowhere = NavPoint {
        poly: threers_nav::PolyId(9999),
        position: floor.position,
    };
    assert_eq!(
        mesh.find_path(nowhere, floor).unwrap_err(),
        QueryError::UnknownPolygon(nowhere.poly)
    );
    assert_eq!(
        mesh.raycast(nowhere, floor.position).unwrap_err(),
        QueryError::UnknownPolygon(nowhere.poly)
    );
    let nan = NavPoint {
        poly: floor.poly,
        position: v(f32::NAN, 0.0, 0.0),
    };
    assert_eq!(
        mesh.find_path(nan, floor).unwrap_err(),
        QueryError::NonFinite
    );
    assert_eq!(
        mesh.raycast(floor, nan.position).unwrap_err(),
        QueryError::NonFinite
    );
    assert_eq!(
        mesh.path_between(v(8.0, 50.0, 8.0), floor.position, 1.0)
            .unwrap_err(),
        QueryError::OffMesh
    );
    let broken = threers_nav::PolyPath {
        polys: vec![],
        hops: vec![],
    };
    assert!(matches!(
        mesh.string_pull(floor.position, floor.position, &broken),
        Err(QueryError::BrokenPath { .. })
    ));
    // A hand-made mesh that is not one.
    let square = vec![
        v(0.0, 0.0, 0.0),
        v(1.0, 0.0, 0.0),
        v(1.0, 0.0, 1.0),
        v(0.0, 0.0, 1.0),
        v(0.2, 0.0, 0.2),
    ];
    assert!(NavMesh::from_polygons(square.clone(), &[vec![0, 1, 2, 3]]).is_ok());
    assert!(NavMesh::from_polygons(square.clone(), &[vec![3, 2, 1, 0]]).is_ok());
    assert_eq!(
        NavMesh::from_polygons(square.clone(), &[vec![0, 1]]).unwrap_err(),
        threers_nav::MeshError::TooFewVertices { polygon: 0 }
    );
    assert_eq!(
        NavMesh::from_polygons(square.clone(), &[vec![0, 1, 4, 3]]).unwrap_err(),
        threers_nav::MeshError::NotConvex { polygon: 0 }
    );
    assert_eq!(
        NavMesh::from_polygons(square.clone(), &[vec![0, 1, 9]]).unwrap_err(),
        threers_nav::MeshError::VertexOutOfRange {
            polygon: 0,
            index: 9
        }
    );
    assert_eq!(
        NavMesh::from_polygons(square, &[vec![0, 1, 2], vec![0, 1, 3]]).unwrap_err(),
        threers_nav::MeshError::EdgeSharedTwice {
            polygon: 1,
            other: 0
        }
    );
}
