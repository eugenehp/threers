use super::*;
use crate::geometry_nodes::{nodes, Compare, NodeTree};
use std::sync::Arc;

fn v(x: f32, y: f32, z: f32) -> Vector3 {
    Vector3::new(x, y, z)
}

fn mesh(g: &Geometry) -> &Mesh {
    g.mesh.as_ref().unwrap()
}

fn area(m: &Mesh) -> f32 {
    m.face_areas().iter().sum()
}

/// Every edge of a closed mesh has a face on each side, going opposite ways.
fn closed(m: &Mesh) -> bool {
    let mut ways: HashMap<(u32, u32), usize> = HashMap::new();
    for f in 0..m.faces_len() {
        let face = m.face(f);
        for i in 0..face.len() {
            *ways
                .entry((face[i], face[(i + 1) % face.len()]))
                .or_default() += 1;
        }
    }
    ways.iter()
        .all(|(&(a, b), &n)| n == 1 && ways.get(&(b, a)) == Some(&1))
}

fn volume(m: &Mesh) -> f32 {
    let mut sum = 0.0;
    for f in 0..m.faces_len() {
        let face = m.face(f);
        for i in 1..face.len() - 1 {
            let [a, b, c] = [face[0], face[i], face[i + 1]].map(|i| m.positions[i as usize]);
            sum += a.dot(b.cross(c)) / 6.0;
        }
    }
    sum
}

/// The edges whose two ends `f` says yes to.
fn edges_where(m: &Mesh, f: impl Fn(Vector3, Vector3) -> bool) -> Field {
    let picked: Vec<bool> = m
        .edges()
        .iter()
        .map(|e| f(m.positions[e[0] as usize], m.positions[e[1] as usize]))
        .collect();
    assert!(picked.iter().any(|p| *p), "no such edge");
    // By edge number: true for the first that is picked, else the next.
    let mut field = Field::from(false);
    for (i, _) in picked.iter().enumerate().filter(|p| *p.1) {
        let this = Field::compare(Compare::Equal, Field::Index, Field::from(i as i32));
        field = Field::Switch(Arc::new(this), Arc::new(Field::from(true)), Arc::new(field));
    }
    field
}

#[test]
fn a_knife_cuts_a_cube_and_keeps_it_closed() {
    let cube = nodes::mesh_cube(v(2.0, 2.0, 2.0));
    let before = mesh(&cube);
    let cut = nodes::knife(
        &cube,
        v(0.25, 0.0, 0.0),
        v(1.0, 0.0, 0.0),
        &Field::from(true),
    );
    let m = mesh(&cut);
    // Four faces cross the plane: four more faces, four new points.
    assert_eq!(m.faces_len(), before.faces_len() + 4);
    assert_eq!(m.positions.len(), before.positions.len() + 4);
    assert!(closed(m));
    assert!((volume(m) - 8.0).abs() < 1e-4 && (area(m) - 24.0).abs() < 1e-4);
    let Some(Column::Bool(marks)) = m.point_attributes.get("cut") else {
        panic!("no marks");
    };
    for (p, on) in m.positions.iter().zip(marks.iter()) {
        assert_eq!(*on, (p.x - 0.25).abs() < 1e-6, "{p:?}");
    }
    // No face lies on both sides now.
    for f in 0..m.faces_len() {
        let xs: Vec<f32> = m
            .face(f)
            .iter()
            .map(|&i| m.positions[i as usize].x - 0.25)
            .collect();
        assert!(xs.iter().all(|x| *x >= -1e-6) || xs.iter().all(|x| *x <= 1e-6));
    }
    // Only the top selected: it alone is cut, and its neighbours take the
    // points into their edges, so the cube is still closed.
    let top = Field::compare(
        Compare::Greater,
        Field::Separate(Arc::new(Field::Normal), 1),
        Field::from(0.5),
    );
    let one = nodes::knife(&cube, v(0.25, 0.0, 0.0), v(1.0, 0.0, 0.0), &top);
    let m = mesh(&one);
    assert_eq!(m.faces_len(), before.faces_len() + 1);
    assert_eq!(m.positions.len(), before.positions.len() + 2);
    assert!(closed(m));
    assert!((volume(m) - 8.0).abs() < 1e-4);
    // A plane that misses changes nothing.
    let miss = nodes::knife(
        &cube,
        v(5.0, 0.0, 0.0),
        v(1.0, 0.0, 0.0),
        &Field::from(true),
    );
    assert_eq!(mesh(&miss).faces_len(), before.faces_len());
}

#[test]
fn a_knife_mixes_attributes_at_the_cut() {
    let mut grid = nodes::mesh_grid(2.0, 2.0, 2, 2);
    let m = grid.mesh.as_mut().unwrap();
    let heat: Vec<f32> = m.positions.iter().map(|p| p.x * 10.0).collect();
    m.point_attributes
        .insert("heat".into(), Column::Float(heat.into()));
    m.face_attributes
        .insert("id".into(), Column::Int(vec![7].into()));
    let cut = nodes::knife(
        &grid,
        v(0.5, 0.0, 0.0),
        v(1.0, 0.0, 0.0),
        &Field::from(true),
    );
    let m = mesh(&cut);
    assert_eq!(m.faces_len(), 2);
    let Some(Column::Float(heat)) = m.point_attributes.get("heat") else {
        panic!("no heat");
    };
    for (p, h) in m.positions.iter().zip(heat.iter()) {
        assert!((p.x * 10.0 - h).abs() < 1e-4);
    }
    assert_eq!(
        m.face_attributes.get("id"),
        Some(&Column::Int(vec![7, 7].into()))
    );
}

#[test]
fn a_loop_cut_goes_round_a_cube() {
    let cube = nodes::mesh_cube(v(2.0, 2.0, 2.0));
    let before = mesh(&cube);
    // One of the four edges along x: its ring is all four.
    let seed = edges_where(before, |a, b| {
        a.y > 0.0 && b.y > 0.0 && a.z > 0.0 && b.z > 0.0
    });
    let cut = nodes::loop_cut(&cube, &seed, 1, 0.25);
    let m = mesh(&cut);
    assert_eq!(m.positions.len(), 12);
    assert_eq!(m.faces_len(), 10);
    assert!(closed(m));
    assert!((volume(m) - 8.0).abs() < 1e-4);
    assert!((0..m.faces_len()).all(|f| m.face(f).len() == 4));
    // The new loop is in one plane, a quarter of the way along.
    let new: Vec<f32> = m.positions[8..].iter().map(|p| p.x).collect();
    assert!(new.iter().all(|x| (x - new[0]).abs() < 1e-6), "{new:?}");
    assert!((new[0].abs() - 0.5).abs() < 1e-6, "{new:?}");
    // Three cuts: four rings of four quads, evenly.
    let many = nodes::loop_cut(&cube, &seed, 3, 0.5);
    let m = mesh(&many);
    assert_eq!((m.positions.len(), m.faces_len()), (20, 18));
    assert!(closed(m));
    let mut xs: Vec<i32> = m.positions[8..]
        .iter()
        .map(|p| (p.x * 100.0).round() as i32)
        .collect();
    xs.sort_unstable();
    xs.dedup();
    assert_eq!(xs, vec![-50, 0, 50]);
}

#[test]
fn a_loop_cut_stops_at_what_is_no_quad() {
    // Two quads side by side and a triangle on the end of them.
    let m = Mesh::new(
        vec![
            v(0.0, 0.0, 0.0),
            v(1.0, 0.0, 0.0),
            v(2.0, 0.0, 0.0),
            v(0.0, 1.0, 0.0),
            v(1.0, 1.0, 0.0),
            v(2.0, 1.0, 0.0),
            v(3.0, 0.5, 0.0),
        ],
        &[vec![0, 1, 4, 3], vec![1, 2, 5, 4], vec![2, 6, 5]],
    );
    let g = Geometry::from_mesh(m.clone());
    let seed = edges_where(&m, |a, b| a.x == 0.0 && b.x == 0.0);
    let cut = nodes::loop_cut(&g, &seed, 1, 0.5);
    let out = mesh(&cut);
    // Three edges cut, each quad in two, and the triangle with a fourth point.
    assert_eq!(out.positions.len(), 10);
    assert_eq!(out.faces_len(), 5);
    let sizes: Vec<usize> = (0..5).map(|f| out.face(f).len()).collect();
    assert_eq!(sizes, vec![4, 4, 4, 4, 4]);
    assert!((area(out) - area(&m)).abs() < 1e-5);
    assert!(out.positions[7..].iter().all(|p| (p.y - 0.5).abs() < 1e-6));
}

#[test]
fn an_edge_slides_towards_its_neighbours() {
    // Three by three points: the middle row slides.
    let grid = nodes::mesh_grid(2.0, 2.0, 3, 3);
    let m = mesh(&grid);
    let across = |p: Vector3| p.dot(v(0.0, 1.0, 0.0)) + p.dot(v(0.0, 0.0, 1.0));
    let row = edges_where(m, |a, b| across(a).abs() < 1e-6 && across(b).abs() < 1e-6);
    let slid = nodes::edge_slide(&grid, &row, 0.5);
    let back = nodes::edge_slide(&grid, &row, -0.5);
    let (s, b) = (mesh(&slid), mesh(&back));
    let mut moved = 0;
    for i in 0..m.positions.len() {
        let (p, q, r) = (m.positions[i], s.positions[i], b.positions[i]);
        if across(p).abs() < 1e-6 {
            // Half of the way to the next row, one way and the other.
            assert!((q.distance_to(p) - 0.5).abs() < 1e-5, "{p:?} to {q:?}");
            assert!((q + r).distance_to(p * 2.0) < 1e-5);
            moved += 1;
        } else {
            assert_eq!((p, p), (q, r));
        }
    }
    assert_eq!(moved, 3);
    assert!((area(s) - area(m)).abs() < 1e-5);
    assert_eq!(s.corner_verts, m.corner_verts);
}

#[test]
fn a_bridge_joins_two_rims() {
    // A tube without its caps, cut in two rings apart: bridged, a tube again.
    let ring = |y: f32| -> Vec<Vector3> {
        (0..8)
            .map(|i| {
                let a = i as f32 * std::f32::consts::TAU / 8.0;
                v(a.cos(), y, a.sin())
            })
            .collect()
    };
    let mut points = Vec::new();
    for y in [0.0, 1.0, 3.0, 4.0] {
        points.extend(ring(y));
    }
    let mut faces = Vec::new();
    for base in [0u32, 16] {
        for i in 0..8 {
            let j = (i + 1) % 8;
            faces.push(vec![base + i, base + 8 + i, base + 8 + j, base + j]);
        }
    }
    let m = Mesh::new(points, &faces);
    let g = Geometry::from_mesh(m.clone());
    let rims = edges_where(&m, |a, b| {
        (a.y == 1.0 && b.y == 1.0) || (a.y == 3.0 && b.y == 3.0)
    });
    let joined = nodes::bridge(&g, &rims, 1, 0).unwrap();
    let out = mesh(&joined);
    assert_eq!((out.positions.len(), out.faces_len()), (32, 24));
    // The band's faces go the way the tube's do: every edge between two
    // faces is gone along once each way.
    let mut ways: HashMap<(u32, u32), usize> = HashMap::new();
    for f in 0..out.faces_len() {
        let face = out.face(f);
        for i in 0..4 {
            *ways.entry((face[i], face[(i + 1) % 4])).or_default() += 1;
        }
    }
    assert!(ways.values().all(|n| *n == 1));
    let open = ways
        .keys()
        .filter(|(a, b)| !ways.contains_key(&(*b, *a)))
        .count();
    assert_eq!(open, 16);
    // Straight across: the band is as wide as the gap, all round.
    let side = 2.0 * (std::f32::consts::PI / 8.0).sin();
    assert!((area(out) - area(&m) - 8.0 * side * 2.0).abs() < 1e-4);
    let Some(Column::Bool(marks)) = out.face_attributes.get("bridge") else {
        panic!("no marks");
    };
    assert_eq!(marks.iter().filter(|b| **b).count(), 8);
    // Three segments: two more rings of points.
    let fine = nodes::bridge(&g, &rims, 3, 0).unwrap();
    let out = mesh(&fine);
    assert_eq!((out.positions.len(), out.faces_len()), (48, 40));
    assert!((area(out) - area(&m) - 8.0 * side * 2.0).abs() < 1e-4);
    // Twisted by two points, the band is another: a waist, not a tube.
    let twisted = nodes::bridge(&g, &rims, 1, 2).unwrap();
    assert_eq!(mesh(&twisted).faces_len(), 24);
    assert!((area(mesh(&twisted)) - area(&m) - 8.0 * side * 2.0).abs() > 0.05);
    // One rim is not two.
    let one = edges_where(&m, |a, b| a.y == 1.0 && b.y == 1.0);
    assert!(nodes::bridge(&g, &one, 1, 0)
        .unwrap_err()
        .contains("two rims"));
}

#[test]
fn the_edits_are_nodes() {
    let src = r#"{"nodes": [
        {"id": "cube", "type": "MeshCube", "inputs": {"Size": [2, 2, 2]}},
        {"id": "cut", "type": "Knife", "inputs": {"Mesh": {"node": "cube"}, "Origin": [0.25, 0, 0], "Normal": [1, 0, 0]}},
        {"id": "ring", "type": "LoopCut", "inputs": {"Mesh": {"node": "cut"}, "Selection": {"node": "cut", "socket": "Cut"}, "Cuts": 1}},
        {"id": "slid", "type": "EdgeSlide", "inputs": {"Mesh": {"node": "ring"}, "Selection": {"node": "ring", "socket": "Cut"}, "Amount": 0.25}}
    ], "output": {"node": "slid"}}"#;
    let g = NodeTree::from_json(src).unwrap().evaluate().unwrap();
    let m = mesh(&g);
    assert!(closed(m));
    assert!((volume(m) - 8.0).abs() < 1e-3);
    assert!(m.faces_len() >= 10);
}
