use super::build_tests::{solid, volume};
use super::*;
use crate::brep::Body;
use crate::params::Params;
use std::f64::consts::PI;

const TOL: f64 = 1e-3;

/// A rectangle from the origin, `w` by `h`.
fn rectangle(w: &str, h: &str) -> Sketch {
    let mut s = Sketch::new();
    let (p, l) = s.polygon(&[[0.0, 0.0], [3.0, 0.0], [3.0, 2.0], [0.0, 2.0]]);
    s.fix(p[0], [0.0, 0.0]);
    s.horizontal(l[0]);
    s.vertical(l[1]);
    s.horizontal(l[2]);
    s.vertical(l[3]);
    s.length(l[0], w);
    s.length(l[1], h);
    s
}

fn hole(x: &str, y: &str, r: &str) -> Sketch {
    let mut s = Sketch::new();
    let o = s.point([0.0, 0.0]);
    let c = s.point([1.0, 1.0]);
    s.fix(o, [0.0, 0.0]);
    s.constrain(Constraint::DistanceX(o, c, x.into()));
    s.constrain(Constraint::DistanceY(o, c, y.into()));
    let k = s.circle(c, 0.5);
    s.radius(k, r);
    s
}

fn params(set: &[(&str, f64)]) -> Params {
    let mut p = Params::new();
    for (n, v) in set {
        p.set(n, *v).unwrap();
    }
    p.update(0.0).unwrap();
    p
}

fn put(p: &mut Params, name: &str, v: f64) {
    p.set(name, v).unwrap();
    p.update(0.0).unwrap();
}

/// The first edge whose every point passes.
fn edge(b: &Body, keep: impl Fn([f64; 3]) -> bool) -> usize {
    (0..b.edges().len())
        .find(|&e| b.edges()[e].vertices.iter().all(|&v| keep(b.vertices()[v])))
        .unwrap()
}

/// A plate with a hole through it and a rounded upright edge.
fn plate() -> (History, Params, [FeatureId; 5]) {
    let p = params(&[
        ("w", 6.0),
        ("d", 4.0),
        ("h", 1.0),
        ("r", 0.5),
        ("round", 0.6),
    ]);
    let mut m = History::new(TOL);
    let a = m.add("outline", Feature::sketch(rectangle("w", "d"), Frame::XY));
    let b = m.add("block", Feature::extrude(a, "h"));
    let c = m.add(
        "spot",
        Feature::sketch(hole("w / 2", "d / 2", "r"), Frame::XY),
    );
    let d = m.add("hole", Feature::cut(c, -1.0, "h + 1"));
    let part = m.rebuild(&p).unwrap();
    let e = edge(&part.body, |q| q[0] > 5.9 && q[1] > 3.9);
    let e = part.edge_ref(e).unwrap();
    assert!(e.near.is_none());
    let e = m.add("round", Feature::fillet(vec![e], "round"));
    (m, p, [a, b, c, d, e])
}

fn plate_volume(w: f64, d: f64, h: f64, r: f64, round: f64) -> f64 {
    h * (w * d - PI * r * r - round * round * (1.0 - PI / 4.0))
}

#[test]
fn an_early_dimension_changes_and_the_later_features_follow() {
    let (mut m, mut p, _) = plate();
    solid(
        &m.rebuild(&p).unwrap().body,
        plate_volume(6.0, 4.0, 1.0, 0.5, 0.6),
    );
    put(&mut p, "w", 9.0);
    let part = m.rebuild(&p).unwrap();
    solid(&part.body, plate_volume(9.0, 4.0, 1.0, 0.5, 0.6));
    // The round is still at the far corner.
    edge(&part.body, |q| {
        (q[0] - 8.4).abs() < 1e-9 && (q[1] - 4.0).abs() < 1e-9
    });
    put(&mut p, "h", 2.5);
    put(&mut p, "r", 1.2);
    put(&mut p, "round", 1.0);
    solid(
        &m.rebuild(&p).unwrap().body,
        plate_volume(9.0, 4.0, 2.5, 1.2, 1.0),
    );
}

#[test]
fn only_what_changed_is_done_again() {
    let (mut m, mut p, ids) = plate();
    m.rebuild(&p).unwrap();
    let of = |m: &History, id| m.after(id).unwrap() as *const Part;
    let (block, round) = (of(&m, ids[1]), of(&m, ids[4]));
    m.rebuild(&p).unwrap();
    assert_eq!(of(&m, ids[4]), round);
    put(&mut p, "r", 0.7);
    let part = m.rebuild(&p).unwrap();
    solid(&part.body, plate_volume(6.0, 4.0, 1.0, 0.7, 0.6));
    assert_eq!(of(&m, ids[1]), block);
}

#[test]
fn features_come_and_go() {
    let (mut m, p, ids) = plate();
    m.suppress(ids[3], true);
    solid(
        &m.rebuild(&p).unwrap().body,
        plate_volume(6.0, 4.0, 1.0, 0.0, 0.6),
    );
    m.suppress(ids[3], false);
    m.remove(ids[4]).unwrap();
    solid(
        &m.rebuild(&p).unwrap().body,
        plate_volume(6.0, 4.0, 1.0, 0.5, 0.0),
    );
    match m.edit(ids[1]).unwrap() {
        Feature::Extrude { to, .. } => *to = 2.0.into(),
        _ => panic!(),
    }
    solid(
        &m.rebuild(&p).unwrap().body,
        plate_volume(6.0, 4.0, 2.0, 0.5, 0.0),
    );
    // The cut before what it cuts.
    m.reorder(ids[3], 0);
    let e = m.rebuild(&p).unwrap_err();
    assert_eq!((e.feature, e.name.as_str()), (ids[3], "hole"));
}

#[test]
fn a_failure_names_its_feature_and_passes() {
    let (mut m, mut p, ids) = plate();
    m.rebuild(&p).unwrap();
    // Too large a round, then a hole through the side, then a sketch that
    // cannot be, then a dimension there is not.
    put(&mut p, "round", 5.0);
    assert_eq!(m.rebuild(&p).unwrap_err().feature, ids[4]);
    assert!(m.after(ids[3]).is_some() && m.after(ids[4]).is_none());
    put(&mut p, "round", 0.6);
    put(&mut p, "r", -1.0);
    assert_eq!(m.rebuild(&p).unwrap_err().feature, ids[2]);
    put(&mut p, "r", 0.5);
    solid(
        &m.rebuild(&p).unwrap().body,
        plate_volume(6.0, 4.0, 1.0, 0.5, 0.6),
    );
    p.remove("h");
    assert_eq!(m.rebuild(&p).unwrap_err().feature, ids[1]);
    assert!(History::new(TOL).rebuild(&p).is_err());
}

#[test]
fn a_sketch_on_a_face_rides_on_it() {
    let mut p = params(&[("w", 6.0), ("d", 4.0), ("h", 1.0), ("boss", 0.8)]);
    let mut m = History::new(TOL);
    let a = m.add("outline", Feature::sketch(rectangle("w", "d"), Frame::XY));
    let b = m.add("block", Feature::extrude(a, "h"));
    let top = FaceRef {
        name: FaceName {
            feature: b,
            part: FacePart::End,
        },
        near: None,
    };
    let on = On::Face {
        face: top.clone(),
        offset: 0.0.into(),
    };
    let s = m.add(
        "spot",
        Feature::Sketch {
            sketch: hole("2", "2", "boss"),
            on,
        },
    );
    let boss = m.add("boss", Feature::extrude(s, 3.0));
    // The boss's foot, by what it is between.
    let side = |part: &Part| {
        part.names
            .iter()
            .find(|n| n.feature == boss && matches!(n.part, FacePart::Side { .. }))
            .unwrap()
            .clone()
    };
    let foot = {
        let part = m.rebuild(&p).unwrap();
        solid(&part.body, 24.0 + 3.0 * PI * 0.64);
        EdgeRef {
            faces: [side(part), top.name.clone()],
            near: None,
        }
    };
    m.add("foot", Feature::fillet(vec![foot], 0.25));
    let v = volume(&m.rebuild(&p).unwrap().body);
    put(&mut p, "h", 2.0);
    let part = m.rebuild(&p).unwrap();
    assert!((volume(&part.body) - v - 24.0).abs() < 0.05);
    let highest = part
        .body
        .vertices()
        .iter()
        .map(|q| q[2])
        .fold(0.0, f64::max);
    assert!((highest - 5.0).abs() < 1e-9);
}

#[test]
fn a_shelled_box_keeps_its_names() {
    let mut p = params(&[("w", 6.0), ("d", 4.0), ("h", 3.0), ("t", 0.25)]);
    let mut m = History::new(TOL);
    let a = m.add("outline", Feature::sketch(rectangle("w", "d"), Frame::XY));
    let b = m.add("block", Feature::extrude(a, "h"));
    let of = |part| FaceName { feature: b, part };
    let top = FaceRef {
        name: of(FacePart::End),
        near: None,
    };
    let c = m.add(
        "hollow",
        Feature::Shell {
            open: vec![top],
            thickness: "t".into(),
        },
    );
    let part = m.rebuild(&p).unwrap();
    assert_eq!(part.body.faces().len(), 11);
    // Round the hollow's floor corner to one wall.
    let floor = FaceName {
        feature: c,
        part: FacePart::Inside(Box::new(of(FacePart::Start))),
    };
    let f = part.names.iter().position(|n| *n == floor).unwrap();
    let e = part.body.faces()[f].edges[0];
    let e = part.edge_ref(e).unwrap();
    m.add("ease", Feature::fillet(vec![e], 0.2));
    assert_eq!(m.rebuild(&p).unwrap().body.faces().len(), 12);
    put(&mut p, "t", 0.5);
    put(&mut p, "w", 8.0);
    let part = m.rebuild(&p).unwrap();
    let v = 96.0 - 7.0 * 3.0 * 2.5;
    let got = volume(&part.body);
    assert!(got > v && got < v + 0.1, "{got} {v}");
}

/// A face cut in two has one name twice; where it was picked tells which.
#[test]
fn twins_are_told_apart_by_where_they_are() {
    let mut p = params(&[("w", 6.0), ("d", 4.0), ("h", 1.0)]);
    let mut m = History::new(TOL);
    let a = m.add("outline", Feature::sketch(rectangle("w", "d"), Frame::XY));
    m.add("block", Feature::extrude(a, "h"));
    let mut s = Sketch::new();
    s.polygon(&[[2.0, -1.0], [3.0, -1.0], [3.0, 2.0], [2.0, 2.0]]);
    let n = m.add("slot", Feature::sketch(s, Frame::XY));
    m.add("notch", Feature::cut(n, -1.0, "h + 1"));
    let part = m.rebuild(&p).unwrap();
    // The front face's top edge, either side of the notch.
    let e = edge(&part.body, |q| {
        q[1].abs() < 1e-9 && q[0] > 2.9 && q[2] > 0.9
    });
    let r = part.edge_ref(e).unwrap();
    assert!(r.near.is_some());
    let plain = volume(&part.body);
    m.add(
        "bevel",
        Feature::Chamfer {
            edges: vec![r],
            distance: 0.2.into(),
        },
    );
    let v = volume(&m.rebuild(&p).unwrap().body);
    assert!((plain - v - 3.0 * 0.02).abs() < 1e-3, "{}", plain - v);
    put(&mut p, "w", 7.0);
    let v = volume(&m.rebuild(&p).unwrap().body);
    assert!((plain + 4.0 - v - 4.0 * 0.02).abs() < 2e-3);
}

#[test]
fn every_kind_of_solid_can_take_part() {
    let p = params(&[]);
    let mut m = History::new(TOL);
    let mut s = Sketch::new();
    s.polygon(&[[1.0, 0.0], [3.0, 0.0], [3.0, 1.0], [1.0, 1.0]]);
    let ring = m.add("ring", Feature::sketch(s, Frame::XZ));
    m.add(
        "turn",
        Feature::Revolve {
            sketch: ring,
            about: [0.0, 0.0],
            along: [0.0, 1.0],
            angle: "tau".into(),
            combine: Combine::Add,
        },
    );
    solid(&m.rebuild(&p).unwrap().body, 8.0 * PI);
    m.add(
        "core",
        Feature::Solid {
            body: Box::new(Body::cuboid([10.0, 10.0, 1.0])),
            combine: Combine::Intersect,
        },
    );
    solid(&m.rebuild(&p).unwrap().body, 4.0 * PI);
    let mut two = Sketch::new();
    for x in [0.0, 5.0] {
        let c = two.point([x, 0.0]);
        two.circle(c, 0.5);
    }
    let mut m = History::new(1e-4);
    let a = m.add("two", Feature::sketch(two, Frame::XY));
    m.add("pins", Feature::extrude(a, 2.0));
    let part = m.rebuild(&p).unwrap();
    assert_eq!(part.body.shells().len(), 2);
    solid(&part.body, PI);
}

#[test]
fn a_spline_face_is_rounded_to_a_flat_one() {
    // A loft from a square to a smaller, higher one and on: its sides bend.
    let p = params(&[("r", 0.2)]);
    let mut m = History::new(TOL);
    let sizes = [(4.0, 0.0), (2.6, 1.5), (3.4, 3.0)];
    let outlines: Vec<FeatureId> = (sizes.iter())
        .map(|&(w, z)| {
            let mut s = Sketch::new();
            let h = w * 0.5;
            s.polygon(&[[-h, -h], [h, -h], [h, h], [-h, h]]);
            m.add("outline", Feature::sketch(s, Frame::XY.offset(z)))
        })
        .collect();
    m.add(
        "vase",
        Feature::Loft {
            sketches: outlines,
            smooth: true,
            combine: Combine::Add,
        },
    );
    let part = m.rebuild(&p).unwrap().clone();
    let was = volume(&part.body);
    let e = edge(&part.body, |q| q[2] > 2.99 && q[1] > 1.69);
    let r = part.edge_ref(e).unwrap();
    m.add("round", Feature::fillet(vec![r], "r"));
    let round = m.rebuild(&p).unwrap();
    assert_eq!(round.body.faces().len(), part.body.faces().len() + 1);
    let off = was - volume(&round.body);
    assert!(off > 0.005 && off < 0.08, "{off}");
    assert!(matches!(
        round.names.last().unwrap().part,
        FacePart::Between(..)
    ));
}
