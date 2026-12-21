//! A hull from a part's extreme points in a hundred-odd directions is close
//! to the whole hull, with far fewer points to collide against.

use threers_physics::prelude::*;

#[test]
fn a_simplified_hull_is_close_and_small() {
    // A dense sphere of radius 1: thousands of points on it.
    let mut points = Vec::new();
    for i in 0..80 {
        for j in 0..80 {
            let (t, p) = (
                std::f32::consts::PI * i as f32 / 79.0,
                std::f32::consts::TAU * j as f32 / 80.0,
            );
            points.push(Vector3::new(t.sin() * p.cos(), t.cos(), t.sin() * p.sin()));
        }
    }
    let Shape::ConvexHull(full) = Shape::convex_hull(&points).unwrap() else {
        panic!()
    };
    let Shape::ConvexHull(small) = Shape::convex_hull_simplified(&points, 128).unwrap() else {
        panic!()
    };
    assert!(small.vertices.len() <= 128 && small.vertices.len() * 10 < full.vertices.len());
    // Every direction's reach within a few percent of the radius.
    for k in 0..200 {
        let a = k as f32 * 2.399;
        let y = 1.0 - 2.0 * (k as f32 + 0.5) / 200.0;
        let r = (1.0 - y * y).sqrt();
        let d = Vector3::new(r * a.cos(), y, r * a.sin());
        let reach = small
            .vertices
            .iter()
            .map(|v| v.dot(d))
            .fold(f32::MIN, f32::max);
        assert!(reach > 0.95, "only {reach} in {d:?}");
    }
}
