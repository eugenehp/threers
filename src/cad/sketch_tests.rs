use super::sketch::dist;
use super::*;
use crate::params::Params;
use std::f64::consts::PI;

fn near(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-8, "{a} is not {b}");
}

fn none() -> Params {
    Params::new()
}

/// Lines, arcs at the ends, all tangent: two numbers define it.
fn slot(s: &mut Sketch) -> [CurveId; 4] {
    let c = [[0.1, 0.0], [5.2, 0.3]].map(|p| s.point(p));
    let p = [[0.0, -1.1], [5.0, -0.8], [5.1, 1.2], [0.2, 0.9]].map(|p| s.point(p));
    let bottom = s.line(p[0], p[1]);
    let right = s.arc(c[1], p[1], p[2]);
    let top = s.line(p[2], p[3]);
    let left = s.arc(c[0], p[3], p[0]);
    for (l, a) in [(bottom, right), (top, right), (top, left), (bottom, left)] {
        s.tangent(l, a);
    }
    s.fix(c[0], [0.0, 0.0]);
    s.horizontal(bottom);
    s.radius(left, "r");
    s.equal(left, right);
    s.distance(c[0], c[1], "len");
    [bottom, right, top, left]
}

#[test]
fn a_slot_follows_its_dimensions() {
    let mut s = Sketch::new();
    let [_, right, ..] = slot(&mut s);
    let mut p = Params::new();
    for (r, len) in [(1.0, 5.0), (0.25, 5.0), (2.0, 9.0), (1.0, 5.0)] {
        p.set("r", r).unwrap();
        p.set("len", len).unwrap();
        let solved = s.solve(&p).unwrap();
        assert_eq!(solved.freedom, 0, "{solved:?}");
        assert!(solved.loose.is_empty());
        near(s.radius_of(right).unwrap(), r);
        let profiles = s.profiles().unwrap();
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].outer.len(), 4);
        near(profiles[0].area(), PI * r * r + 2.0 * r * len);
    }
}

#[test]
fn freedom_counts_what_is_left_to_say() {
    let mut s = Sketch::new();
    let (p, l) = s.polygon(&[[0.0, 0.0], [3.0, 0.2], [2.9, 2.0], [0.1, 2.1]]);
    let freedom = |s: &mut Sketch| s.solve(&none()).unwrap().freedom;
    assert_eq!(freedom(&mut s), 8);
    s.fix(p[0], [0.0, 0.0]);
    assert_eq!(freedom(&mut s), 6);
    s.horizontal(l[0]);
    s.vertical(l[1]);
    s.parallel(l[0], l[2]);
    s.perpendicular(l[2], l[3]);
    assert_eq!(freedom(&mut s), 2);
    s.length(l[0], 4.0);
    let solved = s.solve(&none()).unwrap();
    assert_eq!(solved.freedom, 1);
    assert_eq!(solved.loose, vec![p[2], p[3]]);
    // Opposite sides are already equal: this adds nothing.
    let extra = s.equal(l[0], l[2]);
    let solved = s.solve(&none()).unwrap();
    assert_eq!((solved.freedom, solved.redundant), (1, vec![extra]));
    let square = s.equal(l[0], l[1]);
    assert_eq!(freedom(&mut s), 0);
    near(s.position(p[2])[1], 4.0);
    s.remove_constraint(square);
    assert_eq!(freedom(&mut s), 1);
}

#[test]
fn what_cannot_hold_is_named_and_changes_nothing() {
    let mut s = Sketch::new();
    let (p, l) = s.polygon(&[[0.0, 0.0], [3.0, 0.0], [0.0, 2.0]]);
    let unrelated = s.fix(p[0], [0.0, 0.0]);
    let a = s.length(l[0], 1.0);
    let b = s.length(l[1], 1.0);
    let c = s.length(l[2], 5.0);
    let before = s.clone();
    match s.solve(&none()) {
        Err(SketchError::Conflict(found)) => {
            assert_eq!(found, vec![a, b, c]);
            assert!(!found.contains(&unrelated));
        }
        r => panic!("{r:?}"),
    }
    assert_eq!(s, before);
    s.set_dim(c, 1.5);
    s.solve(&none()).unwrap();
    near(dist(s.position(p[0]), s.position(p[2])), 1.5);
}

#[test]
fn dimensions_no_sketch_can_have_are_refused() {
    let mut s = Sketch::new();
    let c = s.point([0.0, 0.0]);
    let circle = s.circle(c, 1.0);
    let d = s.point([1.0, 0.0]);
    let line = s.line(c, d);
    for bad in ["-1", "0", "1 / 0", "nope", "(", "vec(1, 2, 3)"] {
        let id = s.radius(circle, bad);
        assert!(
            matches!(s.solve(&none()), Err(SketchError::Dimension(i, _)) if i == id),
            "{bad}"
        );
        s.remove_constraint(id);
    }
    let id = s.radius(line, 1.0);
    assert_eq!(s.solve(&none()), Err(SketchError::Misapplied(id)));
}

#[test]
fn every_constraint_holds_once_solved() {
    let mut s = Sketch::new();
    let p: Vec<PointId> = (0..12)
        .map(|i| s.point([(i as f64 * 1.7).sin() * 4.0, (i as f64 * 2.3).cos() * 3.0]))
        .collect();
    let axis = s.line(p[0], p[1]);
    let l1 = s.line(p[2], p[3]);
    let l2 = s.line(p[4], p[5]);
    let c1 = s.circle(p[6], 1.0);
    let c2 = s.circle(p[7], 0.7);
    s.fix(p[0], [0.0, 0.0]);
    s.vertical(axis);
    s.length(axis, 5.0);
    s.symmetric(p[2], p[4], axis);
    s.symmetric(p[3], p[5], axis);
    s.angle(l1, axis, PI / 6.0);
    s.tangent(c1, l1);
    s.tangent(c1, c2);
    s.equal(c1, c2);
    s.radius(c1, 0.5);
    s.midpoint(p[8], l1);
    s.on(p[9], c2);
    s.on(p[10], l2);
    s.constrain(Constraint::PointLine(p[11], axis, 2.0.into()));
    s.constrain(Constraint::DistanceX(p[8], p[10], 1.0.into()));
    s.constrain(Constraint::DistanceY(p[8], p[10], (-0.5).into()));
    s.solve(&none()).unwrap();
    let at = |i: usize| s.position(p[i]);
    near(at(1)[0], 0.0);
    near(at(2)[0], -at(4)[0]);
    near(at(2)[1], at(4)[1]);
    near(at(3)[0], -at(5)[0]);
    let turn = |a: [f64; 2], b: [f64; 2]| (b[1] - a[1]).atan2(b[0] - a[0]);
    let between = turn(at(0), at(1)) - turn(at(2), at(3)) - PI / 6.0;
    near(between.sin(), 0.0);
    assert!(between.cos() > 0.0);
    let off = |q: [f64; 2], a: [f64; 2], b: [f64; 2]| {
        ((b[0] - a[0]) * (q[1] - a[1]) - (b[1] - a[1]) * (q[0] - a[0])).abs() / dist(a, b)
    };
    near(off(at(6), at(2), at(3)), 0.5);
    let apart = dist(at(6), at(7));
    assert!((apart - 1.0).abs() < 1e-8 || apart < 1e-8, "{apart}");
    near(at(8)[0], (at(2)[0] + at(3)[0]) / 2.0);
    near(dist(at(9), at(7)), 0.5);
    near(off(at(10), at(4), at(5)), 0.0);
    near(at(11)[0].abs(), 2.0);
    near(at(10)[0] - at(8)[0], 1.0);
    near(at(10)[1] - at(8)[1], -0.5);
}

#[test]
fn a_dragged_point_goes_where_it_can() {
    let mut s = Sketch::new();
    let (c, q) = (s.point([0.0, 0.0]), s.point([1.0, 0.0]));
    let far = s.point([7.0, 7.0]);
    s.fix(c, [0.0, 0.0]);
    s.distance(c, q, 2.0);
    s.drag(q, [3.0, 3.0], &none()).unwrap();
    let r = 2f64.sqrt();
    near(s.position(q)[0], r);
    near(s.position(q)[1], r);
    // What it is not tied to stays.
    assert_eq!(s.position(far), [7.0, 7.0]);
}

#[test]
fn points_all_in_one_place_still_part() {
    let mut s = Sketch::new();
    let p = [0; 3].map(|_| s.point([1.0, 1.0]));
    let l = [0, 1, 2].map(|i| s.line(p[i], p[(i + 1) % 3]));
    for l in l {
        s.length(l, 2.0);
    }
    s.solve(&none()).unwrap();
    for i in 0..3 {
        near(dist(s.position(p[i]), s.position(p[(i + 1) % 3])), 2.0);
    }
}

#[test]
fn sizes_far_from_one_solve_as_well() {
    for size in [1e-6, 1e6] {
        let mut s = Sketch::new();
        let at = [[0.0, 0.0], [3.0, 0.2], [2.9, 2.0], [0.1, 2.1]].map(|p| p.map(|c| c * size));
        let (p, l) = s.polygon(&at);
        s.fix(p[0], [0.0, 0.0]);
        s.horizontal(l[0]);
        s.perpendicular(l[0], l[1]);
        s.perpendicular(l[1], l[2]);
        s.perpendicular(l[2], l[3]);
        s.length(l[0], 4.0 * size);
        s.length(l[1], size);
        assert_eq!(s.solve(&none()).unwrap().freedom, 0);
        near(s.position(p[2])[0] / size, 4.0);
        near(s.position(p[2])[1] / size, 1.0);
    }
}

#[test]
fn outlines_nest_into_regions_and_holes() {
    let mut s = Sketch::new();
    // A plate with a hole, an island in the hole, drawn both ways round.
    s.polygon(&[[0.0, 0.0], [0.0, 10.0], [10.0, 10.0], [10.0, 0.0]]);
    let c = s.point([5.0, 5.0]);
    s.circle(c, 3.0);
    s.polygon(&[[4.0, 4.0], [6.0, 4.0], [6.0, 6.0], [4.0, 6.0]]);
    // Beside it.
    let d = s.point([20.0, 0.0]);
    s.circle(d, 1.0);
    let p = s.profiles().unwrap();
    let mut areas: Vec<(f64, usize)> = p.iter().map(|p| (p.area(), p.holes.len())).collect();
    areas.sort_by(|a, b| b.0.total_cmp(&a.0));
    near(areas[0].0, 100.0 - 9.0 * PI);
    near(areas[1].0, 4.0);
    near(areas[2].0, PI);
    let holes: Vec<usize> = areas.iter().map(|a| a.1).collect();
    assert_eq!(holes, [1, 0, 0]);
}

#[test]
fn outlines_that_are_not_ones_say_where() {
    let mut s = Sketch::new();
    assert_eq!(s.profiles(), Err(ProfileError::Empty));
    let p = [[0.0, 0.0], [2.0, 0.0], [2.0, 2.0]].map(|p| s.point(p));
    s.line(p[0], p[1]);
    s.line(p[1], p[2]);
    assert!(matches!(s.profiles(), Err(ProfileError::Open(_))));
    let close = s.line(p[2], p[0]);
    s.profiles().unwrap();
    let q = s.point([5.0, 5.0]);
    let tail = s.line(p[2], q);
    assert!(matches!(
        s.profiles(),
        Err(ProfileError::Branching(_) | ProfileError::Open(_))
    ));
    s.set_construction(tail, true);
    s.profiles().unwrap();
    let c = s.point([1.0, 1.0]);
    let circle = s.circle(c, 0.5);
    match s.profiles() {
        Err(ProfileError::Crossing(a, b)) => {
            assert!(
                [a, b].contains(&circle) && [a, b].contains(&close),
                "{a:?} {b:?}"
            )
        }
        r => panic!("{r:?}"),
    }
}

/// Ends joined by a constraint, rather than by sharing a point, close up.
#[test]
fn coincident_ends_join() {
    let mut s = Sketch::new();
    let at = [
        [0.0, 0.0],
        [1.0, 0.1],
        [1.0, 0.0],
        [0.9, 1.0],
        [1.0, 1.0],
        [0.0, 0.1],
    ];
    let p = at.map(|p| s.point(p));
    for i in 0..3 {
        s.line(p[2 * i], p[2 * i + 1]);
        s.coincident(p[2 * i + 1], p[(2 * i + 2) % 6]);
    }
    s.solve(&none()).unwrap();
    assert_eq!(s.profiles().unwrap()[0].outer.len(), 3);
}
