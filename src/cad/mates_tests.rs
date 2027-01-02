use super::*;
use crate::nurbs::{v3, V3};
use crate::params::Params;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

const X: V3 = [1.0, 0.0, 0.0];
const Y: V3 = [0.0, 1.0, 0.0];
const Z: V3 = [0.0, 0.0, 1.0];

fn params(set: &[(&str, f64)]) -> Params {
    let mut p = Params::new();
    for (name, v) in set {
        put(&mut p, name, *v);
    }
    p
}

fn put(p: &mut Params, name: &str, v: f64) {
    p.set(name, v).unwrap();
    p.update(0.0).unwrap();
}

/// Level, at a point.
fn at(x: f64, y: f64, z: f64) -> Frame {
    Frame {
        origin: [x, y, z],
        ..Frame::XY
    }
}

#[track_caller]
fn near(a: V3, b: V3) {
    assert!(v3::dist(a, b) < 1e-8, "{a:?} for {b:?}");
}

/// Two parts and one mate between plain frames, the second put askew first.
fn pair(kind: MateKind) -> (Assembly, ComponentId, MateId) {
    let mut a = Assembly::new();
    let (p, q) = (a.add_bare("base"), a.add_bare("moving"));
    a.set_pose(q, Pose::turned([0.7, -0.4, 0.9], [1.0, 2.0, 0.5], 0.8));
    let on = at(1.0, 2.0, 3.0);
    let m = a.mate("m", Mate::new(kind, p, on, q, at(0.5, 0.0, 0.0)).flipped());
    (a, q, m)
}

#[test]
fn every_kind_leaves_the_freedom_it_should() {
    let p = params(&[]);
    for (kind, freedom) in [
        (MateKind::Fastened, 0),
        (MateKind::Revolute, 1),
        (MateKind::Slider, 1),
        (MateKind::Cylindrical, 2),
        (MateKind::PinSlot, 2),
        (MateKind::Planar, 3),
        (MateKind::Ball, 3),
        (MateKind::Parallel, 4),
    ] {
        let (mut a, q, m) = pair(kind);
        let found = a.solve(&p).unwrap();
        assert_eq!(found.freedom, freedom, "{kind:?}");
        assert_eq!(found.loose, if freedom > 0 { vec![q] } else { vec![] });
        assert!(found.redundant.is_empty());
        let pose = a.pose(q).unwrap();
        if kind != MateKind::Ball {
            near(pose.vector(Z), Z);
        }
        // What is not free is at 0.
        let d = v3::sub(pose.point([0.5, 0.0, 0.0]), [1.0, 2.0, 3.0]);
        for (k, t) in [Travel::X, Travel::Y, Travel::Z].into_iter().enumerate() {
            let free = kind.free().contains(&t);
            assert!(free || d[k].abs() < 1e-9, "{kind:?} {d:?}");
            assert!((a.travel(m, t).unwrap() - d[k]).abs() < 1e-9);
        }
        // Again, nothing moves.
        a.solve(&p).unwrap();
        near(a.pose(q).unwrap().origin, pose.origin);

        // Everything free held is somewhere in particular.
        let mate = a.edit_mate(m).unwrap();
        for (i, t) in kind.free().iter().enumerate() {
            *mate = mate.clone().hold(*t, 0.3 + i as f64);
        }
        let left = if kind == MateKind::Ball { 3 } else { 0 };
        assert_eq!(a.solve(&p).unwrap().freedom, left);
        for (i, t) in kind.free().iter().enumerate() {
            let v = a.travel(m, *t).unwrap();
            assert!((v - 0.3 - i as f64).abs() < 1e-9, "{kind:?} {t:?} {v}");
        }
    }
}

#[test]
fn faces_meet_unless_flipped() {
    let p = params(&[]);
    for flipped in [false, true] {
        let mut a = Assembly::new();
        let (b, q) = (a.add_bare("a"), a.add_bare("b"));
        let m = Mate::new(MateKind::Fastened, b, at(0.0, 0.0, 1.0), q, Frame::XY);
        let m = m.hold(Travel::Z, 0.25).hold(Travel::Turn, FRAC_PI_2);
        a.mate("m", if flipped { m.flipped() } else { m });
        // Even from exactly the wrong way round.
        a.set_pose(
            q,
            Pose::turned([5.0, 5.0, 5.0], X, if flipped { PI } else { 0.0 }),
        );
        a.solve(&p).unwrap();
        let pose = a.pose(q).unwrap();
        near(pose.origin, [0.0, 0.0, 1.25]);
        near(pose.vector(Z), if flipped { Z } else { [0.0, 0.0, -1.0] });
        near(pose.vector(X), Y);
    }
}

/// A crank of radius 1 at the origin, a rod 3 long and a slider along x.
fn slider_crank() -> (Assembly, [ComponentId; 4], [MateId; 4]) {
    let mut a = Assembly::new();
    let parts = ["frame", "crank", "rod", "piston"].map(|n| a.add_bare(n));
    let [f, c, r, p] = parts;
    a.set_pose(c, Pose::at([0.1, 0.0, 0.0]));
    a.set_pose(r, Pose::at([1.1, 0.1, 0.0]));
    a.set_pose(p, Pose::at([4.2, 0.0, 0.1]));
    let hinge = |p, on, q, to| Mate::new(MateKind::Revolute, p, on, q, to).flipped();
    let along = Frame {
        origin: [0.0; 3],
        x: Y,
        y: Z,
    };
    let mates = [
        a.mate(
            "turn",
            hinge(f, Frame::XY, c, Frame::XY).hold(Travel::Turn, "a"),
        ),
        a.mate("big end", hinge(c, at(1.0, 0.0, 0.0), r, Frame::XY)),
        a.mate("small end", hinge(r, at(3.0, 0.0, 0.0), p, Frame::XY)),
        a.mate(
            "bore",
            Mate::new(MateKind::Slider, f, along, p, along).flipped(),
        ),
    ];
    (a, parts, mates)
}

#[test]
fn a_piston_follows_its_crank() {
    let mut p = params(&[("a", 0.3)]);
    let (mut a, [_, crank, rod, piston], [turn, _, _, bore]) = slider_crank();
    let found = a.solve(&p).unwrap();
    assert_eq!(found.freedom, 0);
    // Several times round, in steps as long as a film's.
    for i in 0..60 {
        let t = 0.3 + 0.35 * i as f64;
        put(&mut p, "a", t);
        assert_eq!(a.solve(&p).unwrap().freedom, 0);
        let x = t.cos() + (9.0 - t.sin().powi(2)).sqrt();
        near(a.pose(piston).unwrap().origin, [x, 0.0, 0.0]);
        near(a.pose(rod).unwrap().origin, [t.cos(), t.sin(), 0.0]);
        assert!((a.travel(turn, Travel::Turn).unwrap() - t).abs() < 1e-8);
        assert!((a.travel(bore, Travel::Z).unwrap() - x).abs() < 1e-8);
    }
    // Let go, it has one way to move, and the piston pulled turns the crank.
    a.edit_mate(turn).unwrap().release(Travel::Turn);
    let found = a.drag(piston, [0.0; 3], [2.5, 4.0, -1.0], &p).unwrap();
    assert_eq!(found.freedom, 1);
    near(a.pose(piston).unwrap().origin, [2.5, 0.0, 0.0]);
    // Further than it goes: as far as it does.
    a.drag(piston, [0.0; 3], [9.0, 0.0, 0.0], &p).unwrap();
    let end = a.pose(piston).unwrap().origin;
    assert!((end[0] - 4.0).abs() < 1e-3, "{end:?}");
    // The crank pin on its circle, nearest to where it is pulled.
    a.drag(crank, X, [-3.0, 3.0, 5.0], &p).unwrap();
    let h = 0.5f64.sqrt();
    let pin = a.pose(crank).unwrap().vector(X);
    assert!(v3::dist(pin, [-h, h, 0.0]) < 1e-4, "{pin:?}");
}

#[test]
fn a_loop_of_hinges_moves_one_way() {
    // Four bars: Grashof's crank and rocker.
    let p = params(&[]);
    let mut a = Assembly::new();
    let [f, c, r, k] = ["frame", "crank", "coupler", "rocker"].map(|n| a.add_bare(n));
    a.set_pose(c, Pose::turned([0.0; 3], Z, 1.0));
    a.set_pose(r, Pose::turned([0.5, 0.8, 0.0], Z, 0.3));
    a.set_pose(k, Pose::turned([4.0, 0.0, 0.0], Z, 1.7));
    let hinge = |p, on, q, to| Mate::new(MateKind::Revolute, p, on, q, to).flipped();
    let on = |x: f64| at(x, 0.0, 0.0);
    let first = a.mate("", hinge(f, on(0.0), c, on(0.0)));
    a.mate("", hinge(c, on(1.0), r, on(0.0)));
    a.mate("", hinge(r, on(3.5), k, on(3.0)));
    a.mate("", hinge(f, on(4.0), k, on(0.0)));
    let found = a.solve(&p).unwrap();
    assert_eq!((found.freedom, found.redundant.len()), (1, 0));
    assert_eq!(found.loose, vec![c, r, k]);
    // The crank all the way round, bit by bit.
    for i in 1..=24 {
        let held = a.edit_mate(first).unwrap();
        *held = held.clone().hold(Travel::Turn, 1.0 + i as f64 * TAU / 24.0);
        a.solve(&p).unwrap();
        let (j, e) = (
            a.pose(c).unwrap().point(X),
            a.pose(k).unwrap().point([3.0, 0.0, 0.0]),
        );
        assert!((v3::dist(j, e) - 3.5).abs() < 1e-8);
        assert!(e[1] > 0.0, "it stays on its side");
    }
    // The same hinge again says nothing new; one elsewhere cannot hold.
    let again = a.mate("", hinge(f, on(0.0), c, on(0.0)));
    assert_eq!(a.solve(&p).unwrap().redundant, vec![again]);
    let before = a.pose(k);
    let wrong = a.mate("wrong", hinge(f, on(9.0), k, on(3.0)));
    match a.solve(&p) {
        Err(AssemblyError::Conflict { mates, .. }) => assert!(mates.contains(&wrong)),
        other => panic!("{other:?}"),
    }
    assert_eq!(a.pose(k), before);
}

#[test]
fn gears_racks_and_screws() {
    let mut p = params(&[("a", 0.0), ("lead", 0.5)]);
    let mut a = Assembly::new();
    let base = a.add_bare("base");
    let hinge = |a: &mut Assembly, x: f64| {
        let part = a.add_bare("wheel");
        a.set_pose(part, Pose::at([x, 0.0, 0.0]));
        let m = Mate::new(MateKind::Revolute, base, at(x, 0.0, 0.0), part, Frame::XY);
        (part, a.mate("", m.flipped()))
    };
    let ((_, one), (_, two), (_, three)) =
        (hinge(&mut a, 0.0), hinge(&mut a, 3.0), hinge(&mut a, 7.0));
    let bar = a.add_bare("bar");
    let slide = Mate::new(MateKind::Slider, base, Frame::YZ, bar, Frame::YZ).flipped();
    let slide = a.mate("", slide);
    let bolt = a.add_bare("bolt");
    let screw = Mate::new(
        MateKind::Cylindrical,
        base,
        at(0.0, 5.0, 0.0),
        bolt,
        Frame::XY,
    );
    let screw = a.mate("", screw.flipped());
    assert_eq!(a.solve(&p).unwrap().freedom, 6);
    a.link(Link::gears(one, 10.0, two, 20.0));
    a.link(Link::gears(two, 20.0, three, 15.0));
    a.link(Link::rack(two, 2.0, slide));
    let lead = a.link(Link::screw(screw, "lead"));
    a.link(Link::new((three, Travel::Turn), (screw, Travel::Turn), 3.0));
    assert_eq!(a.solve(&p).unwrap().freedom, 1);
    let drive = a.edit_mate(one).unwrap();
    *drive = drive.clone().hold(Travel::Turn, "a");
    // Whole turns count, in one leap too.
    for t in [0.5, 2.0, 40.0, -7.0] {
        put(&mut p, "a", t);
        assert_eq!(a.solve(&p).unwrap().freedom, 0);
        let turn = |m| a.travel(m, Travel::Turn).unwrap();
        for (got, want) in [
            (turn(two), -t / 2.0),
            (turn(three), t * 10.0 / 15.0),
            (turn(screw), t * 2.0),
            (a.travel(slide, Travel::Z).unwrap(), -t),
            (a.travel(screw, Travel::Z).unwrap(), t * 2.0 * 0.5 / TAU),
        ] {
            assert!((got - want).abs() < 1e-7, "{got} for {want} at {t}");
        }
    }
    // One wheel cannot turn two ways.
    let odd = a.link(Link::new((one, Travel::Turn), (three, Travel::Turn), 0.6));
    assert!(
        matches!(a.solve(&p), Err(AssemblyError::Conflict { links, .. }) if links.contains(&odd))
    );
    a.remove_link(odd);
    a.edit_link(lead).unwrap().ratio = "nothing".into();
    assert!(matches!(a.solve(&p), Err(AssemblyError::Link(l, _)) if l == lead));
}

#[test]
fn a_limit_stops_it() {
    let p = params(&[("open", 1.2)]);
    let mut a = Assembly::new();
    let (post, door) = (a.add_bare("post"), a.add_bare("door"));
    let m = Mate::new(MateKind::Revolute, post, Frame::XY, door, Frame::XY).flipped();
    let m = a.mate("hinge", m.limit(Travel::Turn, 0.2, "open"));
    // It starts closed further than it may.
    let found = a.solve(&p).unwrap();
    assert_eq!((found.freedom, found.stopped), (1, vec![(m, Travel::Turn)]));
    let turn = |a: &Assembly| a.travel(m, Travel::Turn).unwrap();
    assert!((turn(&a) - 0.2).abs() < 1e-9);
    let edge = [2.0, 0.0, 0.0];
    for (to, stops, at) in [
        ([0.0, 2.0, 0.0], true, 1.2),
        ([-5.0, 0.5, 0.0], true, 1.2),
        ([1.0, 1.0, 0.0], false, PI / 4.0),
        ([1.0, -1.0, 0.0], true, 0.2),
        ([1.0, 1.0, 3.0], false, PI / 4.0),
    ] {
        let found = a.drag(door, edge, to, &p).unwrap();
        assert!((turn(&a) - at).abs() < 1e-4, "{} for {at}", turn(&a));
        assert_eq!(!found.stopped.is_empty(), stops, "{to:?}");
    }
    // Held outside, or a range upside down.
    let hinge = a.edit_mate(m).unwrap();
    *hinge = hinge.clone().hold(Travel::Turn, 2.0);
    assert!(matches!(a.solve(&p), Err(AssemblyError::Mate(_, w)) if w.contains("limits")));
    let hinge = a.edit_mate(m).unwrap();
    *hinge = hinge.clone().limit(Travel::Turn, 2.0, 1.0);
    assert!(matches!(a.solve(&p), Err(AssemblyError::Mate(_, w)) if w.contains("wrong way")));
}

#[test]
fn a_drawer_dragged_along_its_limits() {
    // A plate on a table, kept to a square: along the wall it slides on.
    let p = params(&[]);
    let mut a = Assembly::new();
    let (table, plate) = (a.add_bare("table"), a.add_bare("plate"));
    let m = Mate::new(MateKind::Planar, table, Frame::XY, plate, Frame::XY).flipped();
    let m = m.hold(Travel::Turn, 0.0).limit(Travel::X, 0.0, 2.0);
    a.mate("", m.limit(Travel::Y, 0.0, 2.0));
    for (to, end) in [
        ([5.0, 1.0, 4.0], [2.0, 1.0, 0.0]),
        ([5.0, 1.8, 0.0], [2.0, 1.8, 0.0]),
        ([5.0, 7.0, 0.0], [2.0, 2.0, 0.0]),
        ([0.5, 7.0, 0.0], [0.5, 2.0, 0.0]),
        ([-3.0, 0.4, 0.0], [0.0, 0.4, 0.0]),
    ] {
        a.drag(plate, [0.0; 3], to, &p).unwrap();
        near(a.pose(plate).unwrap().origin, end);
    }
}

#[test]
fn a_long_arm_reaches() {
    // Six hinges, square to one another by turns: a robot's.
    let p = params(&[]);
    let mut a = Assembly::new();
    let mut last = a.add_bare("base");
    let mut on = Frame::XY;
    for i in 0..6 {
        let next = a.add_bare("link");
        a.mate(
            "",
            Mate::new(MateKind::Revolute, last, on, next, Frame::XY).flipped(),
        );
        let end = [1.0, 0.2 * i as f64, 0.3];
        on = Frame {
            origin: end,
            ..if i % 2 == 0 { Frame::XZ } else { Frame::YZ }
        };
        last = next;
    }
    assert_eq!(a.solve(&p).unwrap().freedom, 6);
    let tip = [1.0, 1.0, 0.3];
    for to in [[2.0, 1.0, 1.5], [-1.0, 2.0, 1.0], [0.5, -2.0, 2.0]] {
        a.drag(last, tip, to, &p).unwrap();
        let at = a.pose(last).unwrap().point(tip);
        assert!(v3::dist(at, to) < 1e-6, "{at:?} for {to:?}");
        assert_eq!(a.solve(&p).unwrap().freedom, 6);
    }
}

/// A block with a hole, and a pin for it, by dimension.
fn hole_and_pin() -> (History, History, FeatureId, FeatureId) {
    let mut block = History::new(1e-3);
    let mut s = Sketch::new();
    let (q, l) = s.polygon(&[[0.0, 0.0], [4.0, 0.0], [4.0, 2.0], [0.0, 2.0]]);
    s.fix(q[0], [0.0, 0.0]);
    s.horizontal(l[0]);
    s.vertical(l[1]);
    s.horizontal(l[2]);
    s.vertical(l[3]);
    s.length(l[0], "w");
    s.length(l[1], 2.0);
    let s = block.add("outline", Feature::sketch(s, Frame::XY));
    block.add("block", Feature::extrude(s, 1.0));
    let mut spot = Sketch::new();
    let at = spot.point([3.0, 1.0]);
    spot.constrain(Constraint::Fix(at, [0.0, 1.0]));
    spot.remove_constraint(ConstraintId(0));
    let o = spot.point([0.0, 1.0]);
    spot.fix(o, [0.0, 1.0]);
    spot.constrain(Constraint::DistanceX(o, at, "w - 1".into()));
    spot.constrain(Constraint::Level(o, at));
    let spot = block.add("spot", Feature::sketch(spot, Frame::XY.offset(1.0)));
    let hole = block.add(
        "hole",
        Feature::Hole {
            sketch: spot,
            points: vec![at],
            hole: Hole::through(0.5),
        },
    );
    let mut pin = History::new(1e-3);
    let mut s = Sketch::new();
    let c = s.point([0.0, 0.0]);
    s.circle(c, 0.25);
    let s = pin.add("disc", Feature::sketch(s, Frame::XZ));
    let pin_id = pin.add("pin", Feature::extrude(s, 3.0));
    (block, pin, hole, pin_id)
}

#[test]
fn mates_find_their_faces_in_a_rebuilt_part() {
    let mut p = params(&[("w", 4.0)]);
    let (mut block, mut pin, hole, pin_id) = hole_and_pin();
    let body = block.rebuild(&p).unwrap().clone();
    let peg = pin.rebuild(&p).unwrap().clone();
    let wall = (0..body.names.len())
        .find(|&f| {
            body.names[f].feature == hole
                && matches!(
                    body.names[f].part,
                    FacePart::Hole {
                        face: HoleFace::Wall,
                        ..
                    }
                )
        })
        .unwrap();
    let side = (0..peg.names.len())
        .find(|&f| matches!(peg.names[f].part, FacePart::Side { .. }))
        .unwrap();
    let end = FaceName {
        feature: pin_id,
        part: FacePart::End,
    };
    let end = peg.names.iter().position(|n| *n == end).unwrap();
    // In the hole by its round faces.
    let mut a = Assembly::new();
    let b = a.add("block", body.clone());
    let q = a.add("pin", peg.clone());
    let round = Mate::new(
        MateKind::Cylindrical,
        b,
        body.face_ref(wall).unwrap(),
        q,
        peg.face_ref(side).unwrap(),
    );
    let m = a.mate("in", round);
    assert_eq!(a.solve(&p).unwrap().freedom, 2);
    let axis = a.pose(q).unwrap();
    for t in [0.0, -3.0] {
        let on = axis.point([0.0, t, 0.0]);
        assert!(
            (on[0] - 3.0).abs() < 1e-9 && (on[1] - 1.0).abs() < 1e-9,
            "{on:?}"
        );
    }
    // Then by the rim at the top, the pin's end level with it.
    a.remove_mate(m);
    let rim = body.body.faces()[wall]
        .edges
        .iter()
        .copied()
        .find(|&e| body.body.vertices()[body.body.edges()[e].vertices[0]][2] > 0.9)
        .unwrap();
    let rim = body.edge_ref(rim).unwrap();
    let end = peg.face_ref(end).unwrap();
    a.mate(
        "flush",
        Mate::new(MateKind::Revolute, b, rim, q, end).flipped(),
    );
    a.solve(&p).unwrap();
    let there = a.body(q).unwrap();
    assert!(there.is_valid_solid(1e-3));
    let (lo, hi) = there.vertices().iter().fold((f64::MAX, f64::MIN), |r, v| {
        assert!((v3::dist([v[0], v[1], 0.0], [3.0, 1.0, 0.0]) - 0.25).abs() < 1e-9);
        (r.0.min(v[2]), r.1.max(v[2]))
    });
    assert!((lo + 2.0).abs() < 1e-9 && (hi - 1.0).abs() < 1e-9);
    // A wider block, and the pin goes with its hole.
    put(&mut p, "w", 6.5);
    let wider = block.rebuild(&p).unwrap().clone();
    a.set_part(b, wider);
    a.solve(&p).unwrap();
    let c = mass(&a.body(q).unwrap(), 1e-3).unwrap().center;
    assert!(
        (c[0] - 5.5).abs() < 1e-6 && (c[2] + 0.5).abs() < 1e-6,
        "{c:?}"
    );
    // Without it, the mate says so.
    block.remove(hole);
    a.set_part(b, block.rebuild(&p).unwrap().clone());
    let e = a.solve(&p).unwrap_err().to_string();
    assert!(e.contains("gone") && e.contains("block"), "{e}");
}

#[test]
fn places_on_faces_and_edges() {
    let (mut block, ..) = hole_and_pin();
    let part = block.rebuild(&params(&[("w", 4.0)])).unwrap();
    // Each flat face's place is in the middle of its box, looking out.
    let mut seen = 0;
    for f in 0..part.names.len() {
        let place = part.face_frame(f).unwrap();
        let n = place.normal();
        let k = (0..3)
            .max_by(|&a, &b| n[a].abs().total_cmp(&n[b].abs()))
            .unwrap();
        if matches!(part.names[f].part, FacePart::Hole { .. }) {
            near(place.origin, [3.0, 1.0, 0.5]);
            continue;
        }
        let mut want = [2.0, 1.0, 0.5];
        want[k] = if n[k] > 0.0 { 2.0 * want[k] } else { 0.0 };
        near(place.origin, want);
        seen += 1;
    }
    assert_eq!(seen, 6);
    for e in 0..part.body.edges().len() {
        let place = part.edge_frame(e).unwrap();
        let v = part.body.vertices()[part.body.edges()[e].vertices[0]];
        if part.body.edges()[e].closed {
            near(place.origin, [3.0, 1.0, v[2]]);
            near(
                place.normal(),
                [0.0, 0.0, if v[2] > 0.5 { 1.0 } else { -1.0 }],
            );
        } else {
            let along = v3::cross(v3::sub(v, place.origin), place.normal());
            assert!(v3::norm(along) < 1e-9);
        }
    }
}

#[test]
fn parts_and_mates_come_and_go() {
    let p = params(&[]);
    let (mut a, parts, mates) = slider_crank();
    a.link(Link::rack(mates[1], 1.0, mates[3]));
    assert!(a.remove(parts[3]) && !a.remove(parts[3]));
    assert_eq!(
        (a.components().count(), a.mates().count(), a.links().count()),
        (3, 2, 0)
    );
    assert!(a.pose(parts[3]).is_none() && a.travel(mates[3], Travel::Z).is_none());
    let p2 = params(&[("a", 1.0)]);
    assert_eq!(a.solve(&p2).unwrap().freedom, 1);
    assert!(matches!(a.solve(&p), Err(AssemblyError::Mate(m, _)) if m == mates[0]));
    let itself = a.mate(
        "",
        Mate::new(MateKind::Ball, parts[1], Frame::XY, parts[1], Frame::XY),
    );
    assert!(matches!(a.solve(&p2), Err(AssemblyError::Mate(m, _)) if m == itself));
    a.remove_mate(itself);
    let gone = Mate::new(MateKind::Ball, parts[1], Frame::XY, parts[3], Frame::XY);
    let gone = a.mate("", gone);
    assert!(matches!(a.solve(&p2), Err(AssemblyError::Mate(m, _)) if m == gone));
    a.remove_mate(gone);
    // All free, or none: the mates still hold.
    a.set_fixed(parts[0], false);
    assert_eq!(a.solve(&p2).unwrap().freedom, 7);
    assert!(!a.set_pose(parts[1], Pose::at([f64::NAN; 3])));
    assert_eq!(Assembly::new().solve(&p).unwrap().freedom, 0);
}

#[test]
fn an_assembly_is_saved_and_goes_on() {
    let mut p = params(&[("a", 1.0), ("w", 4.0)]);
    let (mut a, parts, mates) = slider_crank();
    let extra = a.add_bare("extra");
    let spare = a.mate(
        "",
        Mate::new(MateKind::Ball, parts[0], Frame::XZ, extra, Frame::XY),
    );
    a.remove_mate(spare);
    let (mut block, _, hole, _) = hole_and_pin();
    let part = block.rebuild(&p).unwrap().clone();
    let block_id = a.add("block", part.clone());
    let wall = part.names.iter().position(|n| n.feature == hole).unwrap();
    let m = Mate::new(
        MateKind::Cylindrical,
        parts[0],
        at(0.0, 0.0, 5.0),
        block_id,
        part.face_ref(wall).unwrap(),
    );
    let m = m.limit(Travel::Z, -1.0, "w").hold(Travel::Turn, 0.5);
    let on = a.mate("on", m);
    let rim = part.body.faces()[wall].edges[0];
    let rim = part.edge_ref(rim).unwrap();
    a.mate(
        "rim",
        Mate::new(MateKind::Parallel, block_id, rim, extra, Frame::XZ).flipped(),
    );
    a.link(Link::new(
        (mates[1], Travel::Turn),
        (on, Travel::Z),
        "w / 100",
    ));
    a.solve(&p).unwrap();
    let src = a.to_json();
    let mut b = Assembly::from_json(&src).unwrap();
    assert_eq!(b.to_json(), src);
    let e = b.solve(&p).unwrap_err().to_string();
    assert!(e.contains("no solid"), "{e}");
    assert!(b.set_part(block_id, part));
    put(&mut p, "a", 1.4);
    assert_eq!(a.solve(&p).unwrap(), b.solve(&p).unwrap());
    for (id, _) in a.components() {
        assert_eq!(a.pose(id), b.pose(id));
    }
    for (from, to, says) in [
        ("\"version\":1", "\"version\":9", "version 9"),
        ("\"parts\":[0,1]", "\"parts\":[0,99]", "99"),
        ("\"parts\":[0,1]", "\"parts\":[0]", "two parts"),
        ("\"revolute\"", "\"glued\"", "kind of mate"),
        ("\"turn\"]", "\"roll\"]", "roll"),
        ("\"rotation\":[", "\"rotation\":[7,", "4 numbers"),
    ] {
        assert!(src.contains(from), "{from}");
        let e = Assembly::from_json(&src.replacen(from, to, 1)).unwrap_err();
        assert!(e.0.contains(says), "{e}");
    }
    for i in (0..src.len())
        .step_by(7)
        .filter(|&i| src.is_char_boundary(i))
    {
        assert!(Assembly::from_json(&src[..i]).is_err());
    }
}

// Assemblies in assemblies.

/// A base with an arm on a hinge at (1, 0, 0), turned by `bend`.
fn arm() -> (Assembly, [ComponentId; 2], MateId) {
    let mut a = Assembly::new();
    let (base, arm) = (a.add_bare("base"), a.add_bare("arm"));
    let hinge = Mate::new(MateKind::Revolute, base, at(1.0, 0.0, 0.0), arm, Frame::XY);
    let m = a.mate("hinge", hinge.flipped().hold(Travel::Turn, "bend"));
    (a, [base, arm], m)
}

#[test]
fn an_assembly_moves_as_one_part() {
    let mut p = params(&[("bend", FRAC_PI_2)]);
    let (inner, [_, tip], _) = arm();
    let mut a = Assembly::new();
    let floor = a.add_bare("floor");
    let whole = a.add_assembly("arm", inner);
    // The arm's end, 2 along it, fastened to a point of the floor.
    let on = Place::from(at(2.0, 0.0, 0.0)).of(tip);
    a.mate(
        "m",
        Mate::new(MateKind::Fastened, floor, at(5.0, 5.0, 0.0), whole, on).flipped(),
    );
    let found = a.solve(&p).unwrap();
    assert_eq!((found.freedom, found.redundant.len()), (0, 0));
    let end = |a: &Assembly, at: V3| {
        let inner = a.assembly(whole).unwrap().pose(tip).unwrap();
        inner.within(&a.pose(whole).unwrap()).point(at)
    };
    near(end(&a, [2.0, 0.0, 0.0]), [5.0, 5.0, 0.0]);
    // The arm lies along x there, so the base is a quarter turn back.
    near(a.pose(whole).unwrap().vector(Y), X);
    near(a.pose(whole).unwrap().origin, [3.0, 6.0, 0.0]);
    // Bent another way, the base follows.
    put(&mut p, "bend", 0.0);
    a.solve(&p).unwrap();
    near(a.pose(whole).unwrap().origin, [2.0, 5.0, 0.0]);

    // It counts and saves with what is in it.
    let names: Vec<_> = a.parts_list();
    let one = |n: &str| (n.to_string(), 1);
    assert_eq!(names, [one("floor"), one("base"), one("arm")]);
    let json = a.to_json();
    let mut b = Assembly::from_json(&json).unwrap();
    assert_eq!(b.to_json(), json);
    b.solve(&p).unwrap();
    near(end(&b, [2.0, 0.0, 0.0]), [5.0, 5.0, 0.0]);
}

#[test]
fn what_fails_moves_nothing_inside_either() {
    let mut p = params(&[("bend", 0.0)]);
    let (inner, [_, tip], hinge) = arm();
    let mut a = Assembly::new();
    let floor = a.add_bare("floor");
    let whole = a.add_assembly("arm", inner);
    a.set_fixed(whole, true);
    let on = Place::from(at(2.0, 0.0, 0.0)).of(tip);
    let m = Mate::new(MateKind::Fastened, floor, at(3.0, 0.0, 0.0), whole, on);
    let m = a.mate("m", m.flipped());
    a.solve(&p).unwrap();
    put(&mut p, "bend", 1.0);
    let err = a.solve(&p).unwrap_err();
    assert!(matches!(err, AssemblyError::Conflict { ref mates, .. } if mates == &[m]));
    let own = a.assembly(whole).unwrap();
    near(own.pose(tip).unwrap().vector(X), X);
    assert_eq!(own.travel(hinge, Travel::Turn), Some(0.0));

    // What is wrong inside says where.
    let inner = a.edit_assembly(whole).unwrap();
    inner.edit_mate(hinge).unwrap().held = vec![(Travel::Turn, "nothing".into())];
    let err = a.solve(&p).unwrap_err();
    assert!(err.to_string().starts_with("in part 1: mate 0:"), "{err}");
    // A place that is not there.
    a.edit_mate(m).unwrap().places[1] = Place::from(Frame::XY).of(ComponentId(9));
    a.edit_assembly(whole).unwrap().remove_mate(hinge);
    assert!(matches!(a.solve(&p), Err(AssemblyError::Mate(..))));
}

#[test]
fn a_dissolved_one_bends() {
    let p = params(&[("bend", 0.3)]);
    let (mut inner, [base, tip], _) = arm();
    // Something else that is fixed in it.
    let stop = inner.add_bare("stop");
    inner.set_pose(stop, Pose::turned([0.0, 0.0, 4.0], Y, 0.5));
    inner.set_fixed(stop, true);
    let mut a = Assembly::new();
    let floor = a.add_bare("floor");
    let whole = a.add_assembly("arm", inner);
    let turned = Mate::new(
        MateKind::Revolute,
        floor,
        at(1.0, 2.0, 0.0),
        whole,
        at(0.5, 0.0, 0.0),
    );
    a.mate("table", turned.flipped().hold(Travel::Turn, 0.7));
    let grip = a.mate(
        "grip",
        Mate::new(
            MateKind::Parallel,
            floor,
            Frame::XY,
            whole,
            Place::from(Frame::XY).of(tip),
        )
        .flipped(),
    );
    a.solve(&p).unwrap();
    let was = |a: &Assembly, c| {
        let own = a.assembly(whole).unwrap().pose(c).unwrap();
        own.within(&a.pose(whole).unwrap())
    };
    let before = [base, tip, stop].map(|c| was(&a, c));
    let ids = a.dissolve(whole).unwrap();
    assert!(a.pose(whole).is_none() && a.dissolve(floor).is_none());
    let new = |c| ids.iter().find(|i| i.0 == c).unwrap().1;
    let same = |a: &Assembly| {
        for (c, p) in [base, tip, stop].into_iter().zip(before) {
            let q = a.pose(new(c)).unwrap();
            near(q.origin, p.origin);
            near(q.vector(X), p.vector(X));
            near(q.vector(Z), p.vector(Z));
        }
    };
    same(&a);
    assert_eq!(a.solve(&p).unwrap().freedom, 0);
    same(&a);
    assert_eq!(a.edit_mate(grip).unwrap().parts, [floor, new(tip)]);
    // Let go, the hinge turns out here.
    let (hinge, ..) = a.mates().find(|m| m.1 == "hinge").unwrap();
    a.edit_mate(hinge).unwrap().release(Travel::Turn);
    assert_eq!(a.solve(&p).unwrap().freedom, 1);
}

// Faces that touch.

fn turned(points: &[[f64; 2]], tool: Option<f64>) -> Part {
    let mut h = History::new(1e-3);
    let mut s = Sketch::new();
    s.polygon(points);
    let s = h.add("s", Feature::sketch(s, Frame::XY));
    h.add("block", Feature::extrude(s, 4.0));
    if let Some(d) = tool {
        let mut at = Sketch::new();
        at.point([0.0, 0.0]);
        let at = h.add("at", Feature::sketch(at, Frame::XY.offset(4.0)));
        h.add("hole", Feature::hole(at, Hole::through(d)));
    }
    h.rebuild(&Params::new()).unwrap().clone()
}

fn rod(r: f64) -> Part {
    let mut h = History::new(1e-3);
    let mut s = Sketch::new();
    let c = s.point([0.0, 0.0]);
    s.circle(c, r);
    let s = h.add("s", Feature::sketch(s, Frame::XY));
    h.add("rod", Feature::extrude(s, 4.0));
    h.rebuild(&Params::new()).unwrap().clone()
}

fn only(p: &Part, kind: &str) -> FaceRef {
    let is = |f: &usize| p.body.surfaces()[p.body.faces()[*f].surface].kind() == kind;
    let f = (0..p.body.faces().len()).find(is).unwrap();
    p.face_ref(f).unwrap()
}

fn top(p: &Part) -> FaceRef {
    let up = |f: &usize| {
        p.face_frame(*f)
            .is_ok_and(|f| f.normal()[2] > 0.9 && f.origin[2] > 3.9)
    };
    let f = (0..p.body.faces().len()).find(up).unwrap();
    p.face_ref(f).unwrap()
}

const SQUARE: [[f64; 2]; 4] = [[-5.0, -5.0], [5.0, -5.0], [5.0, 5.0], [-5.0, 5.0]];

#[test]
fn round_things_roll_on_flat_ones_and_on_each_other() {
    let p = params(&[]);
    let (block, small, large) = (turned(&SQUARE, None), rod(1.0), rod(2.5));
    let (flat, side) = (top(&block), only(&small, "cylinder"));
    let wide = only(&large, "cylinder");
    let mut a = Assembly::new();
    let table = a.add("table", block);
    let one = a.add("small", small);
    let two = a.add("large", large);
    a.set_pose(one, Pose::turned([0.5, 0.2, 9.0], [1.0, 0.3, 0.2], 1.2));
    a.set_pose(two, Pose::turned([4.0, 1.0, 9.0], [0.8, 0.5, 0.0], 1.4));
    let m = a.mate(
        "lies",
        Mate::new(MateKind::Tangent, table, flat.clone(), one, side.clone()),
    );
    let found = a.solve(&p).unwrap();
    // Two of the six are gone for each; the large one has all.
    assert_eq!((found.freedom, a.travel(m, Travel::Z)), (4 + 6, None));
    let axis = |a: &Assembly, c| {
        let p = a.pose(c).unwrap();
        (p.point([0.0, 0.0, 2.0]), p.vector(Z))
    };
    let (o, z) = axis(&a, one);
    assert!(
        (o[2] - 5.0).abs() < 1e-9 && z[2].abs() < 1e-9,
        "{o:?} {z:?}"
    );
    // The other way round it is the same.
    a.edit_mate(m).unwrap().parts = [one, table];
    a.edit_mate(m).unwrap().places = [side.clone().into(), flat.clone().into()];
    a.set_pose(one, Pose::turned([0.5, 0.2, 9.0], [1.0, 0.3, 0.2], 1.2));
    a.solve(&p).unwrap();
    near(
        axis(&a, one).0,
        [axis(&a, one).0[0], axis(&a, one).0[1], 5.0],
    );

    a.mate(
        "beside",
        Mate::new(MateKind::Tangent, table, flat, two, wide.clone()),
    );
    a.mate("touch", Mate::new(MateKind::Tangent, one, side, two, wide));
    // The second's lean is known twice over, from the table and the first.
    let found = a.solve(&p).unwrap();
    assert_eq!(found.freedom, 6 - 2 + 6 - 2 - 2);
    let ((o, z), (q, w)) = (axis(&a, one), axis(&a, two));
    assert!((v3::dot(z, w).abs() - 1.0).abs() < 1e-9 && (q[2] - 6.5).abs() < 1e-9);
    let d = v3::sub(q, o);
    let apart = v3::norm(v3::sub(d, v3::scale(z, v3::dot(d, z))));
    assert!((apart - 3.5).abs() < 1e-9, "{apart}");
    // Dragged, they stay in touch.
    a.drag(two, [0.0; 3], [9.0, -3.0, 8.0], &p).unwrap();
    assert!((axis(&a, two).0[2] - 6.5).abs() < 1e-9);
}

#[test]
fn a_pin_rolls_in_a_hole_and_a_ball_on_anything() {
    let p = params(&[]);
    let (plate, pin) = (turned(&SQUARE, Some(6.0)), rod(1.0));
    let (hole, side, flat) = (
        only(&plate, "cylinder"),
        only(&pin, "cylinder"),
        top(&plate),
    );
    let mut a = Assembly::new();
    let (b, c) = (a.add("plate", plate.clone()), a.add("pin", pin.clone()));
    a.set_pose(c, Pose::turned([0.5, 0.1, 1.0], X, 0.2));
    let m = a.mate(
        "in",
        Mate::new(MateKind::Tangent, b, hole.clone(), c, side.clone()),
    );
    assert_eq!(a.solve(&p).unwrap().freedom, 3);
    let o = a.pose(c).unwrap().origin;
    assert!((o[0].hypot(o[1]) - 2.0).abs() < 1e-9, "{o:?}");

    let refused = |a: &mut Assembly, mate: Mate, says: &str| {
        *a.edit_mate(m).unwrap() = mate;
        let Err(AssemblyError::Mate(_, why)) = a.solve(&p) else {
            panic!("{says}");
        };
        assert!(why.contains(says), "{why}");
    };
    let new = |on: FaceRef, to: FaceRef| Mate::new(MateKind::Tangent, b, on, c, to);
    refused(&mut a, new(flat.clone(), top(&pin)), "planar");
    refused(&mut a, new(hole.clone(), top(&pin)), "inside of a hole");
    refused(
        &mut a,
        new(hole.clone(), side.clone()).hold(Travel::X, 1.0),
        "no travel",
    );
    refused(
        &mut a,
        Mate::new(MateKind::Tangent, b, Frame::XY, c, side.clone()),
        "faces",
    );
    let fat = rod(4.0);
    let round = only(&fat, "cylinder");
    a.set_part(c, fat);
    refused(&mut a, new(hole.clone(), round), "too large");

    // A ball on the plate, in the hole and on the pin.
    let mut h = History::new(1e-3);
    let mut s = Sketch::new();
    let v = [[0.0, -1.5], [0.0, 1.5], [0.0, 0.0]].map(|q| s.point(q));
    s.line(v[1], v[0]);
    s.arc(v[2], v[0], v[1]);
    let s = h.add("s", Feature::sketch(s, Frame::XY));
    h.add(
        "ball",
        Feature::Revolve {
            sketch: s,
            about: [0.0, 0.0],
            along: [0.0, 1.0],
            angle: TAU.into(),
            combine: Combine::Add,
        },
    );
    let ball = match h.rebuild(&p) {
        Ok(b) => b.clone(),
        Err(e) => panic!("{e:?}"),
    };
    let skin = only(&ball, "sphere");
    for (on, part, free) in [
        (flat, &plate, 5),
        (hole, &plate, 5),
        (side, &pin, 5),
        (skin.clone(), &ball, 5),
    ] {
        let mut a = Assembly::new();
        let (b, c) = (a.add("a", part.clone()), a.add("ball", ball.clone()));
        a.set_pose(c, Pose::turned([1.0, 0.4, 0.3], Y, 0.4));
        a.mate("on", Mate::new(MateKind::Tangent, c, skin.clone(), b, on));
        assert_eq!(a.solve(&p).unwrap().freedom, free);
    }
}
