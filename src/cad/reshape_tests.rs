use super::build_tests::{circle, polygon, rect, solid, volume};
use super::*;
use crate::brep::{Body, BooleanOp, Surface};
use std::f64::consts::PI;

const TOL: f64 = 1e-4;

fn block(x: f64, y: f64, z: f64) -> Body {
    extrude(&rect(0.0, 0.0, x, y), &Frame::XY, 0.0, z, 0.0, TOL)
        .unwrap()
        .body
}

/// The face furthest along `way`, by its middle.
fn facing(b: &Body, way: [f64; 3]) -> usize {
    let far = |f: usize| {
        let s = &b.surfaces()[b.faces()[f].surface];
        match s {
            Surface::Plane { origin, normal, .. } => {
                let sign = if b.faces()[f].flipped { -1.0 } else { 1.0 };
                let along = (0..3).map(|k| normal[k] * way[k]).sum::<f64>() * sign;
                if along > 0.99 {
                    (0..3).map(|k| origin[k] * way[k]).sum()
                } else {
                    f64::MIN
                }
            }
            _ => f64::MIN,
        }
    };
    (0..b.faces().len())
        .max_by(|&f, &g| far(f).total_cmp(&far(g)))
        .unwrap()
}

/// The edge whose points are all within reach of the line from `a` to `b`.
fn edge(b: &Body, p: [f64; 3], q: [f64; 3]) -> usize {
    let near = |v: usize, p: [f64; 3]| (0..3).all(|k| (b.vertices()[v][k] - p[k]).abs() < 1e-9);
    (0..b.edges().len())
        .find(|&e| {
            let v = &b.edges()[e].vertices;
            let (s, t) = (v[0], *v.last().unwrap());
            (near(s, p) && near(t, q)) || (near(s, q) && near(t, p))
        })
        .unwrap()
}

fn bored() -> Body {
    let hole = extrude(&circle([2.0, 2.0], 1.0), &Frame::XY, -1.0, 9.0, 0.0, TOL).unwrap();
    block(6.0, 4.0, 2.0)
        .boolean(&hole.body, BooleanOp::Difference, TOL)
        .unwrap()
}

#[test]
fn a_moved_face_takes_its_neighbours_along() {
    let b = block(4.0, 3.0, 2.0);
    let top = facing(&b, [0.0, 0.0, 1.0]);
    let side = facing(&b, [1.0, 0.0, 0.0]);
    solid(&move_faces(&b, &[(top, 1.0)], TOL).unwrap(), 36.0);
    solid(
        &move_faces(&b, &[(top, -0.5), (side, 1.0)], TOL).unwrap(),
        5.0 * 3.0 * 1.5,
    );
    assert!(move_faces(&b, &[(top, -2.5)], TOL).is_err());
    assert!(move_faces(&b, &[(99, 1.0)], TOL).is_err());
    // A hole opens and closes, and goes deeper as the plate grows.
    let b = bored();
    let bore = (0..b.faces().len())
        .find(|&f| matches!(b.surfaces()[b.faces()[f].surface], Surface::Cylinder { .. }))
        .unwrap();
    solid(
        &move_faces(&b, &[(bore, 0.5)], TOL).unwrap(),
        48.0 - 2.0 * PI * 0.25,
    );
    let top = facing(&b, [0.0, 0.0, 1.0]);
    solid(
        &move_faces(&b, &[(bore, -0.5), (top, 1.0)], TOL).unwrap(),
        72.0 - 3.0 * PI * 2.25,
    );
    // Wider than the plate.
    assert!(move_faces(&b, &[(bore, -1.5)], TOL).is_err());
}

#[test]
fn a_leaning_slope_meets_flat_and_round() {
    let a = 5f64.to_radians();
    let b = block(4.0, 3.0, 2.0);
    let sides: Vec<usize> = [
        [1.0, 0.0, 0.0],
        [-1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, -1.0, 0.0],
    ]
    .iter()
    .map(|&w| facing(&b, w))
    .collect();
    let d = 2.0 * a.tan();
    let area = |k: f64| (4.0 - 2.0 * k) * (3.0 - 2.0 * k);
    let v = (area(0.0) + 4.0 * area(d / 2.0) + area(d)) / 3.0;
    let leaned = draft(&b, &sides, &Frame::XY, a, TOL).unwrap();
    solid(&leaned, v);
    // The angle is the one asked for, not one more on top of what is there.
    solid(&draft(&leaned, &sides, &Frame::XY, a, TOL).unwrap(), v);
    solid(&draft(&leaned, &sides, &Frame::XY, 0.0, TOL).unwrap(), 24.0);
    // Standing halfway up instead: as much is added as taken off.
    let mid = draft(&b, &sides[..1], &Frame::XY.offset(1.0), a, TOL).unwrap();
    solid(&mid, 24.0);
    // A shaft becomes a cone, a bore widens.
    let shaft = extrude(&circle([0.0; 2], 1.0), &Frame::XY, 0.0, 2.0, 0.0, TOL)
        .unwrap()
        .body;
    let r = 1.0 - d;
    solid(
        &draft(&shaft, &[2], &Frame::XY, a, TOL).unwrap(),
        2.0 * PI * (1.0 + r + r * r) / 3.0,
    );
    let b = bored();
    let bore = (0..b.faces().len())
        .find(|&f| matches!(b.surfaces()[b.faces()[f].surface], Surface::Cylinder { .. }))
        .unwrap();
    let r = 1.0 + d;
    let v = 48.0 - 2.0 * PI * (1.0 + r + r * r) / 3.0;
    solid(&draft(&b, &[bore], &Frame::XY, a, TOL).unwrap(), v);
    // A top is no wall.
    let top = facing(&b, [0.0, 0.0, 1.0]);
    assert!(draft(&b, &[top], &Frame::XY, a, TOL).is_err());
}

#[test]
fn a_shell_has_walls_of_one_thickness() {
    let b = block(6.0, 5.0, 4.0);
    let top = facing(&b, [0.0, 0.0, 1.0]);
    let bottom = facing(&b, [0.0, 0.0, -1.0]);
    let side = facing(&b, [1.0, 0.0, 0.0]);
    let whole = 120.0;
    let (cup, from) = shell(&b, &[top], 0.5, TOL).unwrap();
    solid(&cup, whole - 5.0 * 4.0 * 3.5);
    assert_eq!(cup.faces().len(), 11);
    assert_eq!(from.len(), 11);
    let (tube, _) = shell(&b, &[top, bottom], 0.5, TOL).unwrap();
    solid(&tube, whole - 5.0 * 4.0 * 4.0);
    // Openings side by side.
    let (corner, from) = shell(&b, &[top, side], 0.5, TOL).unwrap();
    solid(&corner, whole - 5.5 * 4.0 * 3.5);
    assert_eq!(from.len(), corner.faces().len());
    // Walls outside, and nothing open: two skins.
    let (out, _) = shell(&b, &[top], -0.5, TOL).unwrap();
    solid(&out, 7.0 * 6.0 * 4.5 - whole);
    let (closed, _) = shell(&b, &[], 0.5, TOL).unwrap();
    solid(&closed, whole - 5.0 * 4.0 * 3.0);
    assert_eq!(closed.shells().len(), 2);
    assert!(shell(&b, &[top], 2.6, TOL).is_err());
    assert!(shell(&b, &[top], 0.0, TOL).is_err());
}

#[test]
fn a_shell_follows_round_walls_and_rounded_edges() {
    let can = extrude(&circle([0.0; 2], 2.0), &Frame::XY, 0.0, 3.0, 0.0, 1e-3).unwrap();
    let (cup, _) = shell(&can.body, &[1], 0.25, 1e-3).unwrap();
    solid(&cup, 12.0 * PI - 1.75f64.powi(2) * PI * 2.75);
    // A box with rounded uprights and a rounded floor.
    let b = block(6.0, 5.0, 4.0);
    let up: Vec<usize> = [[0.0, 0.0], [6.0, 0.0], [6.0, 5.0], [0.0, 5.0]]
        .iter()
        .map(|p| edge(&b, [p[0], p[1], 0.0], [p[0], p[1], 4.0]))
        .collect();
    let b = b.fillet(&up, 1.0, 1e-3).unwrap();
    let bottom = facing(&b, [0.0, 0.0, -1.0]);
    let rim = b.faces()[bottom].edges[0];
    let b = b.fillet(&[rim], 0.8, 1e-3).unwrap();
    let top = facing(&b, [0.0, 0.0, 1.0]);
    let (cup, _) = shell(&b, &[top], 0.4, 1e-3).unwrap();
    let v = volume(&cup);
    // Between the wall's middle area times its thickness, give or take.
    assert!(v > 0.4 * 80.0 && v < 0.4 * 125.0, "{v}");
    let tori = cup
        .surfaces()
        .iter()
        .filter(|s| matches!(s, Surface::Torus { .. }))
        .count();
    assert_eq!(tori, 8);
}

/// A round whose radius runs from `a` to `b` over `l` takes off the corner
/// left over by a quarter circle, whose area goes as the radius squared.
#[test]
fn a_varying_round_is_a_cone() {
    let b = block(6.0, 4.0, 4.0);
    let e = edge(&b, [0.0, 0.0, 4.0], [6.0, 0.0, 4.0]);
    let first = b.vertices()[b.edges()[e].vertices[0]][0] < 1.0;
    let (r0, r1) = (0.5, 1.5);
    let done = fillet_varying(&b, e, r0, r1, TOL).unwrap();
    let off = (1.0 - PI / 4.0) * 6.0 * (r0 * r0 + r0 * r1 + r1 * r1) / 3.0;
    // The cone meets the ends not quite square, which the quarter circle
    // leaves out; a sharper test follows.
    let got = volume(&done);
    assert!((got - (96.0 - off)).abs() < 0.12, "{got} {}", 96.0 - off);
    assert_eq!(done.faces().len(), 7);
    // It touches both faces along straight lines, `radius` from the edge.
    let x = if first { 0.0 } else { 6.0 };
    let cone = done
        .surfaces()
        .iter()
        .find(|s| matches!(s, Surface::Cone { .. }))
        .unwrap();
    for (d, r) in [(0.0, r0), (3.0, 1.0), (6.0, r1)] {
        let x = f64::abs(x - d);
        assert!(cone.distance([x, 0.0, 4.0 - r]) < 1e-9);
        assert!(cone.distance([x, r, 4.0]) < 1e-9);
        // Tangent: just inside the face is still off the cone.
        assert!(cone.distance([x, 1e-4, 4.0 - r]) < 2e-4);
    }
    // The same both ways round, and as a plain fillet when both are one.
    let back = fillet_varying(&b, e, r1, r0, TOL).unwrap();
    assert!((volume(&back) - got).abs() < 1e-3);
    solid(
        &fillet_varying(&b, e, 1.0, 1.0, TOL).unwrap(),
        96.0 - (1.0 - PI / 4.0) * 6.0,
    );
    for (r0, r1) in [(0.0, 1.0), (1.0, 4.5), (-1.0, 1.0), (f64::NAN, 1.0)] {
        assert!(fillet_varying(&b, e, r0, r1, TOL).is_err());
    }
}

#[test]
fn a_varying_round_fills_an_inner_corner() {
    let l = polygon(&[
        [0.0, 0.0],
        [4.0, 0.0],
        [4.0, 1.0],
        [1.0, 1.0],
        [1.0, 4.0],
        [0.0, 4.0],
    ]);
    let b = extrude(&l, &Frame::XY, 0.0, 5.0, 0.0, TOL).unwrap().body;
    let e = edge(&b, [1.0, 1.0, 0.0], [1.0, 1.0, 5.0]);
    let v = volume(&fillet_varying(&b, e, 0.5, 1.0, TOL).unwrap());
    let on = (1.0 - PI / 4.0) * 5.0 * (0.25 + 0.5 + 1.0) / 3.0;
    assert!((v - 35.0 - on).abs() < 0.05, "{v}");
}
