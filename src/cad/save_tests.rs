use super::*;
use crate::brep::{Body, BooleanOp};
use crate::loaders::json;
use crate::params::Params;
use std::f64::consts::PI;

const TOL: f64 = 1e-3;

fn again(h: &History) -> History {
    let src = h.to_json();
    let back = History::from_json(&src).unwrap();
    assert_eq!(back.to_json(), src);
    // `Debug` writes every number in full, and says which zero it is.
    let all = |h: &History| format!("{:?}", h.features().collect::<Vec<_>>());
    assert_eq!(all(&back), all(h));
    back
}

/// Two parts of the same faces, by name, and the same points, to the bit.
fn same(a: &Part, b: &Part) {
    assert_eq!(a.names, b.names);
    let bits = |p: &Part| -> Vec<u64> {
        let points = p.body.vertices().iter().flatten();
        points.map(|v| v.to_bits()).collect()
    };
    assert_eq!(bits(a), bits(b));
    assert_eq!(
        format!("{:?}", a.body.surfaces()),
        format!("{:?}", b.body.surfaces())
    );
}

fn rectangle(w: &str, h: f64) -> Sketch {
    let mut s = Sketch::new();
    let (p, l) = s.polygon(&[[0.0, 0.0], [4.0, 0.1], [4.0, 3.0], [0.1, 3.0]]);
    s.fix(p[0], [0.0, 0.0]);
    s.horizontal(l[0]);
    s.vertical(l[1]);
    s.horizontal(l[2]);
    s.vertical(l[3]);
    s.length(l[0], w);
    s.length(l[1], h);
    s
}

fn disc(x: f64, y: f64, r: f64) -> Sketch {
    let mut s = Sketch::new();
    let c = s.point([x, y]);
    s.circle(c, r);
    s
}

#[test]
fn a_part_read_back_is_the_same_and_goes_on() {
    let mut p = Params::new();
    p.set("w", 6.0).unwrap();
    p.update(0.0).unwrap();
    let mut h = History::new(TOL);
    let a = h.add("outline", Feature::sketch(rectangle("w", 4.0), Frame::XY));
    h.add("block", Feature::extrude(a, 1.0));
    let c = h.add("spot", Feature::sketch(disc(2.0, 2.0, 0.5), Frame::XY));
    let gone = h.add("gone", Feature::cut(c, 0.0, 1.0));
    h.add("hole", Feature::cut(c, -1.0, 2.0));
    h.remove(gone);
    let part = h.rebuild(&p).unwrap();
    let e = (0..part.body.edges().len())
        .find(|&e| {
            let v = &part.body.edges()[e].vertices;
            let at = |q: [f64; 3]| q[0] > 5.9 && q[1] > 3.9;
            v.iter().all(|&i| at(part.body.vertices()[i]))
        })
        .unwrap();
    let e = part.edge_ref(e).unwrap();
    let round = h.add("round", Feature::fillet(vec![e], "w / 10"));
    let first = h.rebuild(&p).unwrap().clone();

    let mut back = again(&h);
    same(&first, back.rebuild(&p).unwrap());

    // Both go on alike: new ids, an early dimension, a feature left out.
    p.set("w", 8.0).unwrap();
    p.update(0.0).unwrap();
    for h in [&mut h, &mut back] {
        let on = h.add("on", Feature::sketch(disc(4.0, 2.0, 0.3), Frame::XY));
        assert!(h.features().filter(|f| f.0 == on).count() == 1 && on != gone);
        h.add("pin", Feature::extrude(on, 3.0));
        h.suppress(round, true);
    }
    let wide = h.rebuild(&p).unwrap().clone();
    same(&wide, back.rebuild(&p).unwrap());
    let mut back = again(&h);
    same(&wide, back.rebuild(&p).unwrap());
    back.suppress(round, false);
    assert!(back.rebuild(&p).unwrap().names.len() > wide.names.len());
}

#[test]
fn solids_brought_in_are_kept_whole() {
    // A cut one, whose loops have points that are no vertices; every kind of
    // round surface; and a loft, which is NURBS.
    let cut = Body::cuboid([2.0; 3])
        .boolean(&Body::sphere([0.0; 3], 1.2), BooleanOp::Difference, TOL)
        .unwrap();
    let mut square = Sketch::new();
    square.polygon(&[[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]]);
    let mut small = Sketch::new();
    small.polygon(&[[-0.5, -0.7], [0.7, -0.5], [0.5, 0.7], [-0.7, 0.5]]);
    let sections = [(square, Frame::XY), (small, Frame::XY.offset(2.0))]
        .map(|(s, f)| (s.profiles().unwrap().remove(0), f));
    let loft = loft(&sections, false, TOL).unwrap().body;
    let nurbs = |s: &crate::brep::Surface| matches!(s, crate::brep::Surface::Nurbs(_));
    assert!(loft.surfaces().iter().any(nurbs));
    for body in [
        cut,
        loft,
        Body::cylinder([0.0; 3], [0.0, 0.0, 1.0], 1.0, 2.0),
        Body::torus([0.0; 3], [0.0, 0.0, 1.0], 2.0, 0.5),
    ] {
        let mut h = History::new(TOL);
        h.add(
            "given",
            Feature::Solid {
                body: Box::new(body),
                combine: Combine::Add,
            },
        );
        let first = h.rebuild(&Params::new()).unwrap().clone();
        let mut back = again(&h);
        let part = back.rebuild(&Params::new()).unwrap();
        same(&first, part);
        let index = |b: &Body| b.tessellate(TOL).0.index.clone();
        assert_eq!(index(&first.body), index(&part.body));
    }
}

/// One of everything, whether or not it could be made.
fn everything() -> History {
    let mut s = Sketch::new();
    let p = [[0.0, -0.0], [1.0, 0.1], [2.5, 1e-300], [1.0 / 3.0, 1e20]].map(|p| s.point(p));
    let (l, m) = (s.line(p[0], p[1]), s.line(p[1], p[2]));
    let (c, a) = (s.circle(p[3], 0.7), s.arc(p[0], p[1], p[2]));
    s.set_construction(m, true);
    s.coincident(p[0], p[1]);
    s.fix(p[2], [-1.0, 2.0]);
    let gone = s.horizontal(l);
    s.remove_constraint(gone);
    s.horizontal(l);
    s.vertical(m);
    s.parallel(l, m);
    s.perpendicular(l, m);
    s.equal(l, m);
    s.on(p[3], a);
    s.midpoint(p[3], l);
    s.tangent(l, c);
    s.symmetric(p[0], p[1], m);
    s.distance(p[0], p[1], "a \"b\" \\ é\n\u{1}");
    s.constrain(Constraint::DistanceX(p[0], p[1], 0.1.into()));
    s.constrain(Constraint::DistanceY(p[0], p[1], (-0.0).into()));
    s.constrain(Constraint::PointLine(p[0], m, 3.0.into()));
    s.radius(c, "r");
    s.angle(l, m, PI);

    let mut h = History::new(0.01);
    let a = h.add("", Feature::sketch(s, Frame::YZ));
    let start = FaceName {
        feature: a,
        part: FacePart::Start,
    };
    let of = |part| FaceName { feature: a, part };
    let side = of(FacePart::Side {
        curve: Sketch::new().curves().next().map_or(l, |c| c.0),
        piece: 7,
    });
    let round = of(FacePart::Between(
        Box::new(start.clone()),
        Box::new(side.clone()),
    ));
    let names = [
        start.clone(),
        side,
        round.clone(),
        of(FacePart::End),
        of(FacePart::Corner),
        of(FacePart::Inside(Box::new(round.clone()))),
        of(FacePart::Given(12)),
        of(FacePart::Copy {
            of: Box::new(round.clone()),
            at: [3, 0, 1],
        }),
        of(FacePart::Hole {
            point: p[2],
            face: HoleFace::Floor,
        }),
    ];
    let mut faces: Vec<FaceRef> = names
        .into_iter()
        .map(|name| FaceRef { name, near: None })
        .collect();
    faces[1].near = Some([0.1, 0.2, 0.3]);
    let edges = vec![
        EdgeRef {
            faces: [start.clone(), round.clone()],
            near: None,
        },
        EdgeRef {
            faces: [round, start],
            near: Some([0.0, 1.0, 0.5]),
        },
    ];
    let on = On::Face {
        face: faces[1].clone(),
        offset: "up".into(),
    };
    let sketch = Sketch::new();
    let across = on.clone();
    let all = Feature::Mirror {
        features: vec![],
        across,
    };
    h.add("mirror", all);
    let around = Layout::around([1.0, 2.0, 3.0], [0.0, 0.0, 1.0], "n");
    h.add("ring", Feature::pattern(vec![a], around));
    let rows = vec![
        Row::new([1.0, 0.0, 0.0], "w", 3.0),
        Row::new([0.0, 1.0, 0.0], 2.0, "n"),
    ];
    h.add("grid", Feature::pattern(vec![a], Layout::Grid(rows)));
    h.add("hole", Feature::hole(a, Hole::blind("d", 2.0).tip(2.0)));
    let points = vec![p[1], p[3]];
    let hole = Hole::through(1.0).counterbore("2 * d", 0.5);
    h.add(
        "bored",
        Feature::Hole {
            sketch: a,
            points,
            hole,
        },
    );
    h.add(
        "sunk",
        Feature::hole(a, Hole::through(1.0).countersink(2.0, "tau / 4")),
    );
    h.add("on a face", Feature::Sketch { sketch, on });
    h.add("cut", Feature::cut(a, "x", 2.0));
    h.add(
        "turn",
        Feature::Revolve {
            sketch: a,
            about: [1.0, 2.0],
            along: [0.0, 1.0],
            angle: "tau / 3".into(),
            combine: Combine::Intersect,
        },
    );
    h.add(
        "pipe",
        Feature::Sweep {
            sketch: a,
            points: vec![[0.0; 3], [0.0, 0.0, 5.0], [3.0, 0.0, 5.0]],
            bend: 0.5.into(),
            x_hint: [1.0, 0.0, -0.0],
            combine: Combine::Add,
        },
    );
    h.add(
        "loft",
        Feature::Loft {
            sketches: vec![a, a],
            smooth: true,
            combine: Combine::Cut,
        },
    );
    h.add("round", Feature::fillet(edges.clone(), "r"));
    h.add(
        "varying",
        Feature::Fillet {
            edges: edges.clone(),
            radius: 1.0.into(),
            to: Some("r".into()),
        },
    );
    let distance = Dim::from(0.25);
    h.add(
        "bevel",
        Feature::Chamfer {
            edges,
            distance: distance.clone(),
        },
    );
    h.add(
        "hollow",
        Feature::Shell {
            open: faces.clone(),
            thickness: 0.1.into(),
        },
    );
    h.add(
        "lean",
        Feature::Draft {
            faces: faces.clone(),
            neutral: Frame::XZ,
            angle: 0.05.into(),
        },
    );
    h.add("move", Feature::MoveFaces { faces, distance });
    h.add(
        "solid",
        Feature::Solid {
            body: Box::new(Body::cylinder([0.0; 3], [0.0, 0.0, 1.0], 1.0, 2.0)),
            combine: Combine::Add,
        },
    );
    h.reorder(a, 3);
    h
}

#[test]
fn every_feature_and_constraint_is_kept() {
    again(&everything());
}

#[test]
fn what_is_wrong_with_a_file_is_said() {
    let good = everything().to_json();
    let bad = |from: &str, to: &str| {
        assert!(good.contains(from), "{from}");
        let e = History::from_json(&good.replacen(from, to, 1));
        e.err().unwrap_or_else(|| panic!("{to} was read")).0
    };
    assert!(bad("\"version\":1", "\"version\":2").contains("version 2"));
    assert!(bad("\"chamfer\"", "\"champfer\"").starts_with("bevel: "));
    assert!(bad("{\"line\":[0,1]}", "{\"line\":[0,4]}").contains("there is no 4 here"));
    assert!(bad("{\"line\":[0,1]}", "{\"line\":[0,0.5]}").contains("0.5"));
    assert!(bad("{\"line\":[0,1]}", "{\"line\":[0,-1]}").contains("-1"));
    assert!(bad("\"radius\":[2,", "\"radius\":[9,").contains("there is no 9 here"));
    assert!(bad("\"tolerance\":0.01", "\"tolerance\":0").contains("tolerance"));
    assert!(bad("\"tolerance\":0.01", "\"tolerance\":1e999").contains("number"));
    assert!(bad("\"id\":2,", "\"id\":1,").contains("another's"));
    assert!(bad("\"id\":2,", "\"id\":9100000000000000,").contains("is no id"));
    assert!(History::from_json("").is_err());
    assert!(History::from_json("[]").is_err());
    let deep = "[".repeat(1_000_000);
    assert!(History::from_json(&deep).unwrap_err().0.contains("deep"));
    let limit = format!("{}{}", "[".repeat(1000), "]".repeat(1000));
    assert!(json::parse(&limit).is_ok());
}

/// Whatever is done to a file, reading it says so or gives a history.
#[test]
fn a_damaged_file_does_no_harm() {
    let good = everything().to_json();
    let mut seed = 7u64;
    let mut random = move |n: usize| {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) as usize % n
    };
    let put = [
        "", "0", "-", "9", "1e9", "null", "[]", "{}", "\"", ",", "]", "\"x\"",
    ];
    let (mut read, mut refused) = (0, 0);
    for _ in 0..3000 {
        let mut s: Vec<char> = good.chars().collect();
        for _ in 0..1 + random(2) {
            let at = random(s.len());
            let end = (at + random(4)).min(s.len());
            s.splice(at..end, put[random(put.len())].chars());
        }
        match History::from_json(&s.into_iter().collect::<String>()) {
            Ok(h) => {
                again(&h);
                read += 1;
            }
            Err(_) => refused += 1,
        }
    }
    assert!(read > 50 && refused > 1000, "{read} {refused}");
}
