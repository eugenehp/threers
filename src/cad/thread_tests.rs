use super::*;
use crate::nurbs::V3;
use crate::params::Params;
use std::f64::consts::PI;

fn round(r: f64, at: [f64; 2]) -> Sketch {
    let mut s = Sketch::new();
    let c = s.point(at);
    s.circle(c, r);
    s
}

fn square(half: f64) -> Sketch {
    let mut s = Sketch::new();
    let h = half;
    s.polygon(&[[-h, -h], [h, -h], [h, h], [-h, h]]);
    s
}

/// A rod with a head at its lower end, and its shaft's face.
fn bolt(d: f64, long: f64) -> (History, FaceRef) {
    let mut h = History::new(1e-3);
    let s = h.add("head", Feature::sketch(square(d), Frame::XY.offset(-4.0)));
    h.add("head", Feature::extrude(s, 4.0));
    let s = h.add(
        "shaft",
        Feature::sketch(round(d / 2.0, [0.0; 2]), Frame::XY),
    );
    h.add("shaft", Feature::extrude(s, long));
    let part = h.rebuild(&Params::new()).unwrap();
    let side = only(part, "cylinder");
    (h, side)
}

fn only(p: &Part, kind: &str) -> FaceRef {
    let is = |f: &usize| p.body.surfaces()[p.body.faces()[*f].surface].kind() == kind;
    let all: Vec<usize> = (0..p.body.faces().len()).filter(is).collect();
    assert_eq!(all.len(), 1);
    p.face_ref(all[0]).unwrap()
}

/// A block with a hole at its middle, its top at z = 0.
fn nut(hole: Hole, high: f64) -> History {
    let mut h = History::new(1e-3);
    let s = h.add(
        "block",
        Feature::sketch(square(10.0), Frame::XY.offset(-high)),
    );
    h.add("block", Feature::extrude(s, high));
    let mut spot = Sketch::new();
    spot.point([0.0, 0.0]);
    let s = h.add("spot", Feature::sketch(spot, Frame::XY));
    h.add("hole", Feature::hole(s, hole));
    h
}

fn volume(p: &Part) -> f64 {
    assert!(p.body.is_valid_solid(1e-3), "{:?}", p.body.defects(1e-3));
    mass(&p.body, 1e-3).unwrap().volume
}

/// The area of a groove across it, times how far round its middle goes, over
/// the pitch: what it takes for each unit of length.
fn groove(d: f64, p: f64, inside: bool) -> f64 {
    let lean = (PI / 6.0).tan();
    let (wide, deep, narrow_r, sign) = if inside {
        (p / 8.0, 0.5 * p, 0.5 * d, -1.0)
    } else {
        let deep = 0.625 * 0.75f64.sqrt() * p;
        (p / 4.0, deep, 0.5 * d - deep, 1.0)
    };
    let mouth = wide + 2.0 * deep * lean;
    let area = 0.5 * (wide + mouth) * deep;
    let middle = deep / 3.0 * (wide + 2.0 * mouth) / (wide + mouth);
    area * 2.0 * PI * (narrow_r + sign * middle) / p
}

#[test]
fn a_marked_thread_changes_nothing_but_says_so() {
    let (mut h, side) = bolt(8.0, 20.0);
    let plain = volume(h.rebuild(&Params::new()).unwrap());
    let m8 = Thread::metric(8.0).unwrap();
    let id = h.add(
        "thread",
        Feature::thread(vec![side.clone()], m8.clone().length(12.0)),
    );
    let part = h.rebuild(&Params::new()).unwrap().clone();
    assert!((volume(&part) - plain).abs() < 1e-9);
    let [t] = &part.threads[..] else { panic!() };
    assert_eq!((t.name().as_str(), t.inside), ("M8", false));
    // From the free end, not the head's.
    assert_eq!((t.from, t.to), ([0.0, 0.0, 20.0], [0.0, 0.0, 8.0]));
    assert!((t.length() - 12.0).abs() < 1e-9);

    // All along it, it grows with the rod; flipped, it starts at the head.
    *h.edit(id).unwrap() = Feature::Thread {
        faces: vec![side.clone()],
        thread: Thread::new(8.0, 1.0).left(),
        flipped: true,
    };
    let t = h.rebuild(&Params::new()).unwrap().threads[0].clone();
    assert_eq!((t.from, t.to), ([0.0; 3], [0.0, 0.0, 20.0]));
    assert_eq!(t.name(), "M8×1 LH");

    // What does not go on it says why.
    let mut fails = |thread: Thread, says: &str| {
        *h.edit(id).unwrap() = Feature::thread(vec![side.clone()], thread);
        let e = h.rebuild(&Params::new()).unwrap_err().message;
        assert!(e.contains(says), "{e}");
    };
    fails(
        Thread::metric(10.0).unwrap(),
        "the rod is 8 across; this thread needs 10",
    );
    fails(Thread::new(8.0, 5.0), "does not go with");
    fails(m8.clone().length(0.0), "length");
    assert!(Thread::metric(8.5).is_none());
}

#[test]
fn a_tapped_hole_keeps_its_thread_through_copies() {
    let mut h = nut(Hole::tapped(Thread::metric(4.0).unwrap()), 10.0);
    let hole = h.features().last().unwrap().0;
    // Moved off the middle, then two more beside it and all mirrored.
    if let Some(Feature::Sketch { sketch, .. }) = h.edit(FeatureId(2)) {
        let mut s = Sketch::new();
        s.point([-6.0, -6.0]);
        *sketch = s;
    }
    let row = Row::new([1.0, 0.0, 0.0], 6.0, 3.0);
    let row = h.add("row", Feature::pattern(vec![hole], Layout::Grid(vec![row])));
    h.add("mirror", Feature::mirror(vec![hole, row], Frame::XZ));
    let part = h.rebuild(&Params::new()).unwrap().clone();
    assert_eq!(part.threads.len(), 6);
    for t in &part.threads {
        assert!(t.inside && !t.left && (t.length() - 10.0).abs() < 1e-9);
        assert_eq!(t.from[2], 0.0);
        assert!(part.names.contains(&t.face));
    }
    let drilled = 4000.0 - 6.0 * PI * 1.65 * 1.65 * 10.0;
    assert!((volume(&part) - drilled).abs() < 0.2);
    // Saved and read, it is the same.
    let again = History::from_json(&h.to_json())
        .unwrap()
        .rebuild(&Params::new())
        .unwrap()
        .clone();
    assert_eq!(again.threads, part.threads);
}

#[test]
fn a_modelled_thread_is_cut() {
    let (mut h, side) = bolt(8.0, 12.0);
    let plain = 4.0 * 256.0 + PI * 16.0 * 12.0;
    let m8 = Thread::metric(8.0).unwrap().modelled();
    let id = h.add("thread", Feature::thread(vec![side.clone()], m8.clone()));
    let part = h.rebuild(&Params::new()).unwrap().clone();
    let took = plain - volume(&part);
    // It stops 0.6 of a pitch short of the head.
    let most = groove(8.0, 1.25, false) * 12.0;
    assert!(took < most && took > most * 0.9, "{took} of {most}");
    assert!(part
        .names
        .iter()
        .any(|n| matches!(n.part, FacePart::Thread(_))));

    // Turning the other way it takes as much.
    *h.edit(id).unwrap() = Feature::thread(vec![side], m8.clone().left());
    let left = plain - volume(h.rebuild(&Params::new()).unwrap());
    assert!((left - took).abs() < 0.05, "{left} {took}");

    // Right through, all of the hole is threaded.
    let mut h = nut(Hole::tapped(m8), 10.0);
    let part = h.rebuild(&Params::new()).unwrap();
    let whole = 4000.0 - PI * 3.375 * 3.375 * 10.0 - groove(8.0, 1.25, true) * 10.0;
    assert!(
        (volume(part) - whole).abs() < 0.5,
        "{} {whole}",
        volume(part)
    );

    // Cut open through its axis, along the joints of its faces and across
    // them, half is left.
    let on = Frame::XY.offset(-20.0);
    let front = |angle: f64| {
        let (s, c) = angle.sin_cos();
        let corners = [[-20.0, -20.0], [20.0, -20.0], [20.0, 0.0], [-20.0, 0.0]];
        let mut front = Sketch::new();
        front.polygon(&corners.map(|[x, y]: [f64; 2]| [x * c - y * s, x * s + y * c]));
        Feature::sketch(front, on)
    };
    let sketch = h.add("front", front(0.0));
    h.add("open", Feature::cut(sketch, 0.0, 30.0));
    for angle in [0.0, 0.5, 2.32] {
        *h.edit(sketch).unwrap() = front(angle);
        let half = volume(h.rebuild(&Params::new()).unwrap());
        assert!((half - 0.5 * whole).abs() < 0.5, "{half} {whole}");
    }
}

#[test]
fn a_screw_fits_its_own_thread_only() {
    let made = |mut h: History| h.rebuild(&Params::new()).unwrap().clone();
    let m8 = Thread::metric(8.0).unwrap();
    let (mut screw, side) = bolt(8.0, 9.0);
    screw.add("thread", Feature::thread(vec![side], m8.clone()));
    let screw = made(screw);
    let tapped = made(nut(Hole::tapped(m8.clone()), 10.0));
    let fine = made(nut(Hole::tapped(Thread::new(8.0, 1.0)), 10.0));
    let clear = made(nut(Hole::through(9.0), 10.0));
    let own = made(nut(Hole::through(8.0), 10.0));
    // Head up, the shaft down the hole.
    let down = Pose::turned([0.0; 3], [1.0, 0.0, 0.0], PI);
    let of = |nut: &Part, pose: Pose| clashes(&[nut.into(), Shown { part: &screw, pose }], 0.01);
    for nut in [&tapped, &clear, &own] {
        let c = of(nut, down);
        assert!(
            c.is_clear(),
            "{:?} {:?}",
            c.unsure,
            c.found.first().map(|c| (c.depth, c.at))
        );
    }
    let c = of(&fine, down);
    assert_eq!(c.found.len(), 1);
    // The rod is 4 in a hole of 3.5.
    assert!(
        (c.found[0].depth - 0.5).abs() < 0.02,
        "{}",
        c.found[0].depth
    );
    let ring = PI * (16.0 - 12.25) * 9.0;
    assert!(
        (c.found[0].volume - ring).abs() < 0.5,
        "{}",
        c.found[0].volume
    );
    // Aside, its own thread does not help it.
    let aside = Pose {
        origin: [0.5, 0.0, 0.0],
        ..down
    };
    assert_eq!(of(&tapped, aside).found.len(), 1);
    // Sunk into the block by 0.2.
    let sunk = Pose {
        origin: [0.0, 0.0, -0.2],
        ..down
    };
    let c = of(&clear, sunk);
    assert!(
        (c.found[0].depth - 0.2).abs() < 1e-3,
        "{}",
        c.found[0].depth
    );
    // Far from the origin, turned any way, nothing changes.
    let shift: V3 = [900.0, -400.0, 70.0];
    let base = Pose::turned(shift, [1.0, 2.0, 0.5], 1.1);
    let both = |nut, p: Pose| {
        [
            Shown {
                part: nut,
                pose: base,
            },
            Shown {
                part: &screw,
                pose: p.within(&base),
            },
        ]
    };
    assert!(clashes(&both(&tapped, down), 0.01).is_clear());
    let c = clashes(&both(&clear, sunk), 0.01);
    assert!(
        (c.found[0].depth - 0.2).abs() < 1e-3,
        "{} {:?}",
        c.found[0].depth,
        c.found[0].at
    );
}

#[test]
fn one_part_within_another_and_parts_apart() {
    let cube = |s: f64| {
        let mut h = History::new(1e-3);
        let body = Box::new(crate::brep::Body::cuboid([s; 3]));
        h.add(
            "",
            Feature::Solid {
                body,
                combine: Combine::Add,
            },
        );
        h.rebuild(&Params::new()).unwrap().clone()
    };
    let (big, small) = (cube(10.0), cube(2.0));
    let c = clashes(&[(&big).into(), (&small).into()], 0.01);
    assert!((c.found[0].volume - 8.0).abs() < 1e-5);
    let at = |x: f64| Shown {
        part: &small,
        pose: Pose::at([x, 0.0, 0.0]),
    };
    for x in [6.0, 6.005, 9.0] {
        assert!(clashes(&[(&big).into(), at(x)], 0.01).is_clear(), "{x}");
    }
    assert!((clashes(&[(&big).into(), at(5.9)], 0.01).found[0].depth - 0.1).abs() < 1e-3);
    assert_eq!(clashes(&[at(0.0), at(0.0)], 0.01).found.len(), 1);
    assert_eq!(clashes(&[at(0.0), at(9.0)], 0.0).unsure, [[0, 1]]);
}

#[test]
fn a_drawing_shows_threads() {
    let part = nut(Hole::tapped(Thread::metric(8.0).unwrap().length(6.0)), 10.0)
        .rebuild(&Params::new())
        .unwrap()
        .clone();
    let options = ProjectOptions {
        tolerance: 0.01,
        cut: None,
    };
    let long = |p: &Projection| -> f64 {
        let all = p.lines.iter().filter(|l| l.of == LineOf::Thread);
        let len = |l: &ProjectedLine| -> f64 {
            l.points
                .windows(2)
                .map(|w| (w[0][0] - w[1][0]).hypot(w[0][1] - w[1][1]))
                .sum()
        };
        all.map(len).sum()
    };
    // Three quarters of a circle from above; from the side it is in the
    // block, until that is cut open.
    let top = project(&[(&part).into()], &Look::Top.frame(), &options);
    assert!((long(&top) - 1.5 * PI * 4.0).abs() < 0.05, "{}", long(&top));
    let front = project(&[(&part).into()], &Look::Front.frame(), &options);
    assert_eq!(long(&front), 0.0);
    let cut = ProjectOptions {
        cut: Some(1.0),
        ..options
    };
    let open = project(&[(&part).into()], &Look::Front.frame(), &cut);
    assert!(
        (long(&open) - (2.0 * 6.0 + 8.0)).abs() < 0.1,
        "{}",
        long(&open)
    );

    let (mut h, side) = bolt(8.0, 20.0);
    h.add(
        "t",
        Feature::thread(vec![side], Thread::metric(8.0).unwrap()),
    );
    let screw = h.rebuild(&Params::new()).unwrap();
    let front = project(&[screw.into()], &Look::Front.frame(), &options);
    assert!((long(&front) - 40.0).abs() < 0.1, "{}", long(&front));
}
