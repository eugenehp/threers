use super::repeat::Rigid;
use super::*;
use crate::brep::{Body, BooleanOp};
use crate::params::Params;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

const TOL: f64 = 1e-3;
const UP: [f64; 3] = [0.0, 0.0, 1.0];

fn params(set: &[(&str, f64)]) -> Params {
    let mut p = Params::new();
    for (name, v) in set {
        p.set(name, *v).unwrap();
    }
    p.update(0.0).unwrap();
    p
}

fn outline(at: &[[f64; 2]]) -> Sketch {
    let mut s = Sketch::new();
    s.polygon(at);
    s
}

fn dots(at: &[[f64; 2]]) -> Sketch {
    let mut s = Sketch::new();
    for p in at {
        s.point(*p);
    }
    s
}

fn disc(x: f64, y: f64, r: f64) -> Sketch {
    let mut s = Sketch::new();
    let c = s.point([x, y]);
    s.circle(c, r);
    s
}

/// A closed solid of this volume.
#[track_caller]
fn solid(b: &Body, volume: f64) {
    assert!(b.is_valid_solid(TOL), "{:?}", b.defects(TOL));
    let (_, report) = b.tessellate(TOL);
    assert_eq!((report.boundary_edges, report.carried_through), (0, 0));
    let v = mass(b, TOL).unwrap().volume;
    assert!((v / volume - 1.0).abs() < 2e-3, "{v} for {volume}");
}

/// 10 by 6, 2 high, from the ground up.
fn plate() -> (History, FeatureId) {
    let mut h = History::new(TOL);
    let s = outline(&[[0.0, 0.0], [10.0, 0.0], [10.0, 6.0], [0.0, 6.0]]);
    let s = h.add("outline", Feature::sketch(s, Frame::XY));
    let block = h.add("plate", Feature::extrude(s, 2.0));
    (h, block)
}

const PLATE: f64 = 120.0;

fn failure(h: &mut History) -> String {
    h.rebuild(&params(&[])).unwrap_err().message
}

#[test]
fn holes_of_every_kind() {
    let r = 0.4;
    let round = PI * r * r;
    let four = [[2.0, 2.0], [8.0, 2.0], [8.0, 4.0], [2.0, 4.0]];
    let tip = 118f64.to_radians();
    let sink: f64 = 0.9 - r;
    let kinds = [
        (Hole::through(0.8), round * 2.0, 1),
        (Hole::blind(0.8, 1.2), round * 1.2, 2),
        (
            Hole::blind(0.8, 1.2).tip(tip),
            round * (1.2 + r / (tip / 2.0).tan() / 3.0),
            2,
        ),
        (
            Hole::through(0.8).counterbore(1.8, 0.5),
            round * 1.5 + PI * 0.81 * 0.5,
            3,
        ),
        (
            Hole::through(0.8).countersink(1.8, FRAC_PI_2),
            round * (2.0 - sink) + PI * sink * (0.81 + 0.9 * r + r * r) / 3.0,
            2,
        ),
    ];
    for (hole, volume, faces) in kinds {
        let (mut h, _) = plate();
        let p = params(&[]);
        let part = h.rebuild(&p).unwrap();
        // On the top face, however it is found.
        let top = (0..6)
            .find(|&f| {
                let on = &part.body.faces()[f].edges;
                let on = on.iter().flat_map(|&e| &part.body.edges()[e].vertices);
                on.clone().all(|&v| part.body.vertices()[v][2] > 1.9)
            })
            .unwrap();
        let face = part.face_ref(top).unwrap();
        let sketch = dots(&four);
        let on = On::Face {
            face,
            offset: 0.0.into(),
        };
        let s = h.add("spots", Feature::Sketch { sketch, on });
        let id = h.add("holes", Feature::hole(s, hole.clone()));
        let part = h.rebuild(&p).unwrap();
        solid(&part.body, PLATE - 4.0 * volume);
        assert_eq!(part.body.faces().len(), 6 + 4 * faces, "{hole:?}");
        let walls = part.names.iter().filter(|n| {
            n.feature == id
                && matches!(n.part, FacePart::Hole { face, .. } if face == HoleFace::Wall)
        });
        assert_eq!(walls.count(), 4);
    }
}

#[test]
fn a_hole_is_where_its_points_are() {
    let (mut h, _) = plate();
    // A corner of a triangle is of a curve; the point beside it is not.
    let mut s = outline(&[[4.0, 2.0], [6.0, 2.0], [5.0, 4.0]]);
    let own = s.point([2.0, 3.0]);
    let id = h.add("spots", Feature::sketch(s, Frame::XY.offset(2.0)));
    let hole = h.add("hole", Feature::hole(id, Hole::through("d")));
    let p = params(&[("d", 1.0)]);
    solid(&h.rebuild(&p).unwrap().body, PLATE - PI * 0.5);
    // The same by name, and two of the corners.
    let corner = Sketch::new().point([0.0; 2]);
    if let Some(Feature::Hole { points, .. }) = h.edit(hole) {
        *points = vec![own, corner];
    }
    let part = h.rebuild(&p).unwrap();
    solid(&part.body, PLATE - PI);
    assert!(part.names.contains(&FaceName {
        feature: hole,
        part: FacePart::Hole {
            point: own,
            face: HoleFace::Wall
        }
    }));

    if let Some(Feature::Hole { points, .. }) = h.edit(hole) {
        points.clear();
    }
    if let Some(Feature::Sketch { sketch, .. }) = h.edit(id) {
        *sketch = dots(&[[2.0, 3.0], [20.0, 3.0]]);
    }
    let e = h.rebuild(&p).unwrap_err();
    assert!(e.message.contains("point 1 misses"), "{e}");
    let bad = [
        (Hole::through(0.0), "diameter"),
        (Hole::blind(1.0, -1.0), "depth"),
        (Hole::through(1.0).counterbore(0.9, 0.5), "mouth"),
        (Hole::blind(1.0, 0.4).counterbore(2.0, 0.5), "depth"),
        (Hole::through(1.0).countersink(2.0, PI), "countersink"),
        (Hole::blind(1.0, 1.0).tip(0.0), "point"),
    ];
    for (kind, says) in bad {
        if let Some(Feature::Hole { hole, points, .. }) = h.edit(hole) {
            *hole = kind;
            *points = vec![corner];
        }
        let e = failure(&mut h);
        assert!(e.contains(says), "{e}");
    }
}

#[test]
fn a_pattern_follows_its_count() {
    let (mut h, _) = plate();
    let s = h.add(
        "spot",
        Feature::sketch(dots(&[[1.0, 1.0]]), Frame::XY.offset(2.0)),
    );
    let hole = h.add("hole", Feature::hole(s, Hole::through(0.6)));
    let boss = h.add(
        "peg outline",
        Feature::sketch(disc(1.0, 2.0, 0.3), Frame::XY),
    );
    let boss = h.add("peg", Feature::extrude(boss, 3.0));
    let rows = vec![
        Row::new([1.0, 0.0, 0.0], 1.5, "across"),
        Row::new([0.0, 2.0, 0.0], 2.0, "up"),
    ];
    let both = Feature::pattern(vec![hole, boss], Layout::Grid(rows));
    let pattern = h.add("pattern", both);
    let each = PI * 0.09;
    let of = |n: f64| PLATE - n * each * 2.0 + n * each;
    let mut p = params(&[("across", 6.0), ("up", 2.0)]);
    let part = h.rebuild(&p).unwrap();
    solid(&part.body, of(12.0));

    // The rim of the third peg of the second row, rounded, is still it when
    // there are fewer.
    let end = FaceName {
        feature: pattern,
        part: FacePart::Copy {
            of: Box::new(FaceName {
                feature: boss,
                part: FacePart::End,
            }),
            at: [2, 1, 0],
        },
    };
    let face = part.names.iter().position(|n| *n == end).unwrap();
    let rim = part.edge_ref(part.body.faces()[face].edges[0]).unwrap();
    h.add("round", Feature::fillet(vec![rim], 0.1));
    let round = |h: &mut History, p: &Params| {
        let part = h.rebuild(p).unwrap();
        assert!(part.body.is_valid_solid(TOL));
        let torus = |s: &&crate::brep::Surface| matches!(s, crate::brep::Surface::Torus { .. });
        let s = part.body.surfaces().iter().find(torus).cloned();
        match s.unwrap() {
            crate::brep::Surface::Torus { center, .. } => center,
            _ => unreachable!(),
        }
    };
    let at = round(&mut h, &p);
    p.set("across", 4.0).unwrap();
    p.update(0.0).unwrap();
    for c in [at, round(&mut h, &p)] {
        assert!(
            (c[0] - 4.0).abs() < 1e-9 && (c[1] - 4.0).abs() < 1e-9,
            "{c:?}"
        );
    }
    p.set("across", 2.0).unwrap();
    p.update(0.0).unwrap();
    assert!(h.rebuild(&p).unwrap_err().message.contains("is gone"));
    p.set("across", 2.5).unwrap();
    p.update(0.0).unwrap();
    assert!(h.rebuild(&p).unwrap_err().message.contains("whole number"));
}

#[test]
fn round_a_flange() {
    let p = params(&[("n", 6.0)]);
    let mut h = History::new(TOL);
    let s = h.add("outline", Feature::sketch(disc(1.0, 2.0, 5.0), Frame::XY));
    h.add("disc", Feature::extrude(s, 1.0));
    let s = h.add(
        "spot",
        Feature::sketch(dots(&[[4.5, 2.0]]), Frame::XY.offset(1.0)),
    );
    let hole = h.add(
        "hole",
        Feature::hole(s, Hole::through(1.0).counterbore(1.6, 0.3)),
    );
    let round = Layout::around([1.0, 2.0, 7.0], [0.0, 0.0, 3.0], "n");
    let ring = h.add("ring", Feature::pattern(vec![hole], round));
    let each = PI * (0.25 * 0.7 + 0.64 * 0.3);
    solid(&h.rebuild(&p).unwrap().body, PI * 25.0 - 6.0 * each);
    // A pattern stands for its copies: these fall between the others, but for
    // the one that would be the first's.
    let between = Layout::Round {
        about: [1.0, 2.0, 0.0],
        axis: UP,
        step: (PI / 6.0).into(),
        count: 2.0.into(),
    };
    let more = h.add("more", Feature::pattern(vec![ring], between.clone()));
    solid(&h.rebuild(&p).unwrap().body, PI * 25.0 - 11.0 * each);
    *h.edit(more).unwrap() = Feature::pattern(vec![hole, ring], between);
    solid(&h.rebuild(&p).unwrap().body, PI * 25.0 - 12.0 * each);
}

#[test]
fn copies_that_touch_or_overlap() {
    for (spacing, volume) in [(2.0, 40.0), (1.5, 32.0), (3.0, 40.0)] {
        let mut h = History::new(TOL);
        let s = outline(&[[0.0, 0.0], [2.0, 0.0], [2.0, 2.0], [0.0, 2.0]]);
        let s = h.add("outline", Feature::sketch(s, Frame::XY));
        h.add("block", Feature::extrude(s, 2.0));
        let row = Row::new([1.0, 0.0, 0.0], spacing, 5.0);
        h.add("row", Feature::pattern(vec![], Layout::Grid(vec![row])));
        let part = h.rebuild(&params(&[])).unwrap();
        solid(&part.body, volume);
        assert_eq!(part.body.shells().len(), if spacing > 2.0 { 5 } else { 1 });
    }
}

#[test]
fn half_a_part_and_its_mirror() {
    let p = params(&[]);
    // A bracket's half against the plane x = 0, with a slanted side, a round
    // edge and a hole off to one side.
    let mut h = History::new(TOL);
    let s = outline(&[[0.0, 0.0], [5.0, 0.0], [4.0, 3.0], [0.0, 3.0]]);
    let s = h.add("outline", Feature::sketch(s, Frame::XY));
    h.add("half", Feature::extrude(s, 1.0));
    let s = h.add(
        "spot",
        Feature::sketch(dots(&[[3.0, 1.0]]), Frame::XY.offset(1.0)),
    );
    let sunk = Hole::through(0.6).countersink(1.2, FRAC_PI_2);
    h.add("hole", Feature::hole(s, sunk));
    let part = h.rebuild(&p).unwrap();
    let e = (0..part.body.edges().len())
        .find(|&e| {
            let v = &part.body.edges()[e].vertices;
            v.iter().all(|&v| part.body.vertices()[v][0] > 4.9)
        })
        .unwrap();
    let e = part.edge_ref(e).unwrap();
    h.add("round", Feature::fillet(vec![e], 0.5));
    let half = mass(&h.rebuild(&p).unwrap().body, TOL).unwrap();
    h.add("mirror", Feature::mirror(vec![], Frame::YZ));
    let part = h.rebuild(&p).unwrap();
    solid(&part.body, 2.0 * half.volume);
    assert_eq!(part.body.shells().len(), 1);
    let c = mass(&part.body, TOL).unwrap().center;
    assert!(
        c[0].abs() < 1e-4 && (c[1] - half.center[1]).abs() < 1e-4,
        "{c:?}"
    );

    // About a face of its own: twice as wide, and joined there.
    let s = outline(&[[0.0, 0.0], [5.0, 0.0], [5.0, 3.0], [0.0, 3.0]]);
    let mut h = History::new(TOL);
    let s = h.add("outline", Feature::sketch(s, Frame::XY));
    h.add("half", Feature::extrude(s, 1.0));
    let part = h.rebuild(&p).unwrap();
    let side = (0..6)
        .find(|&f| {
            let on = part.body.faces()[f].edges.iter();
            on.flat_map(|&e| &part.body.edges()[e].vertices)
                .all(|&v| part.body.vertices()[v][0] > 4.9)
        })
        .unwrap();
    let across = On::Face {
        face: part.face_ref(side).unwrap(),
        offset: 1.0.into(),
    };
    let features = vec![];
    h.add("mirror", Feature::Mirror { features, across });
    let part = h.rebuild(&p).unwrap();
    solid(&part.body, 30.0);
    let far = part
        .body
        .vertices()
        .iter()
        .map(|v| v[0])
        .fold(0.0, f64::max);
    assert!((far - 12.0).abs() < 1e-9);
}

/// How far a vertex is from where its face's loops say it is.
fn stray(b: &Body) -> f64 {
    let mut most: f64 = 0.0;
    for (i, f) in b.faces().iter().enumerate() {
        let s = &b.surfaces()[f.surface];
        for l in b.face_loops(i) {
            for (&v, q) in l.vertices.iter().zip(&l.uv) {
                if let Some(p) = b.vertices().get(v) {
                    most = most.max(crate::nurbs::v3::dist(*p, s.point(q[0], q[1])));
                }
            }
        }
    }
    most
}

#[test]
fn every_surface_can_be_mirrored_and_turned() {
    let z = |s: Sketch, h: f64| (s.profiles().unwrap().remove(0), Frame::XY.offset(h));
    let sections = [
        z(
            outline(&[[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]]),
            0.0,
        ),
        z(
            outline(&[[-0.5, -0.7], [0.7, -0.5], [0.5, 0.7], [-0.7, 0.5]]),
            2.0,
        ),
    ];
    let cut = |a: &Body, b: &Body| a.boolean(b, BooleanOp::Difference, TOL).unwrap();
    let ball = Body::sphere([0.3, 0.0, 0.0], 1.2);
    let bodies = [
        ("box", Body::cuboid([1.0, 2.0, 3.0])),
        ("cylinder", Body::cylinder([1.0, 0.0, 0.0], UP, 1.0, 2.0)),
        (
            "cone",
            Body::cone([1.0, 0.0, 0.0], [0.0, 0.6, 0.8], 1.0, 2.0),
        ),
        ("ball", ball.clone()),
        (
            "ring",
            Body::torus([0.0, 1.0, 0.0], [0.6, 0.0, 0.8], 2.0, 0.5),
        ),
        ("loft", loft(&sections, false, TOL).unwrap().body),
        ("cut box", cut(&Body::cuboid([2.0; 3]), &ball)),
        (
            "bored ball",
            cut(&ball, &Body::cylinder([0.4, 0.1, -3.0], UP, 0.5, 6.0)),
        ),
    ];
    let slant = Frame::facing([0.3, -0.2, 0.5], [1.0, 2.0, -0.5], [0.0, 0.0, 1.0]).unwrap();
    let round = Layout::Round {
        about: [1.0, 2.0, 3.0],
        axis: [1.0, 1.0, 0.2],
        step: 0.7.into(),
        count: 2.0.into(),
    };
    let turned = round.places(&[0.7, 2.0]).unwrap().remove(0).1;
    for (name, body) in bodies {
        let before = mass(&body, TOL).unwrap();
        for by in [
            Rigid::mirror(&Frame::YZ).unwrap(),
            Rigid::mirror(&slant).unwrap(),
            turned.clone(),
        ] {
            let there = by.body(&body).unwrap();
            println!("{name}");
            solid(&there, before.volume);
            // Its loops say where its vertices are as well as they did.
            assert!((stray(&there) - stray(&body)).abs() < 1e-9, "{name}");
            // Mirroring twice is where it was.
            if by.mirrors {
                let back = by.body(&there).unwrap();
                for (a, b) in back.vertices().iter().zip(body.vertices()) {
                    assert!(crate::nurbs::v3::dist(*a, *b) < 1e-12);
                }
                solid(&back, before.volume);
            }
            // And it can be worked on.
            let c = mass(&there, TOL).unwrap().center;
            let bite = Body::cuboid([0.3; 3]);
            let bite = bite
                .translated(c.map(|c| (c * 64.0).round() / 64.0))
                .unwrap();
            if name != "ring" && name != "bored ball" {
                match there.boolean(&bite, BooleanOp::Difference, TOL) {
                    Ok(b) => assert!(b.is_valid_solid(TOL), "{name}"),
                    Err(e) => assert!(
                        body.boolean(&bite, BooleanOp::Difference, TOL).is_err(),
                        "{name}: {e:?}"
                    ),
                }
            }
        }
    }
}

#[test]
fn what_cannot_be_repeated_is_said() {
    let (mut h, block) = plate();
    let outline = h.features().next().unwrap().0;
    let row = |n: f64, by: f64| Layout::Grid(vec![Row::new([1.0, 0.0, 0.0], by, n)]);
    let id = h.add("pattern", Feature::pattern(vec![outline], row(2.0, 1.0)));
    assert!(failure(&mut h).contains("cannot be repeated"));
    let flat = Layout::Grid(vec![Row::new([0.0; 3], 1.0, 2.0)]);
    let over = Layout::Round {
        about: [0.0; 3],
        axis: UP,
        step: (TAU / 4.0).into(),
        count: 5.0.into(),
    };
    for (layout, says) in [
        (row(0.0, 1.0), "whole number"),
        (row(1e9, 1.0), "whole number"),
        (row(3.0, 0.0), "one place"),
        (row(3.0, f64::NAN), "one place"),
        (flat, "direction"),
        (Layout::Grid(vec![]), "one to three rows"),
        (over, "more than once"),
    ] {
        *h.edit(id).unwrap() = Feature::pattern(vec![block], layout);
        let e = failure(&mut h);
        assert!(e.contains(says), "{e}");
    }
    // One is the thing itself.
    *h.edit(id).unwrap() = Feature::pattern(vec![block], row(1.0, 0.0));
    solid(&h.rebuild(&params(&[])).unwrap().body, PLATE);
    h.suppress(block, true);
    assert!(h.rebuild(&params(&[])).is_err());
    let mut h = History::new(TOL);
    let s = h.add("dots", Feature::sketch(dots(&[[0.0; 2]]), Frame::XY));
    h.add("block", Feature::extrude(s, 1.0));
    assert!(failure(&mut h).contains("no closed outline"));
}

#[test]
fn a_pattern_repeats_a_round_with_what_it_is_on() {
    let (mut h, plate) = plate();
    let peg = h.add(
        "peg outline",
        Feature::sketch(disc(1.5, 1.5, 0.5), Frame::XY),
    );
    let peg = h.add("peg", Feature::extrude(peg, 3.0));
    let p = params(&[]);
    let part = h.rebuild(&p).unwrap();
    let named = |part: &Part, feature: FeatureId, end: FacePart| {
        let name = FaceName { feature, part: end };
        part.names.iter().position(|n| *n == name).unwrap()
    };
    // The rim of its top, and its foot on the plate: an edge between a face
    // of the peg and one of the plate, which is not copied.
    let top = named(part, peg, FacePart::End);
    let rim = part.edge_ref(part.body.faces()[top].edges[0]).unwrap();
    let ground = named(part, plate, FacePart::End);
    let foot = (0..part.body.edges().len())
        .find(|&e| {
            let on = |f: usize| part.body.faces()[f].edges.contains(&e);
            on(ground)
                && part
                    .names
                    .iter()
                    .enumerate()
                    .any(|(f, n)| n.feature == peg && on(f))
        })
        .unwrap();
    let foot = part.edge_ref(foot).unwrap();
    let round = h.add("round", Feature::fillet(vec![rim], 0.2));
    let bevel = h.add(
        "foot",
        Feature::Chamfer {
            edges: vec![foot],
            distance: 0.15.into(),
        },
    );
    let one = mass(&h.rebuild(&p).unwrap().body, TOL).unwrap().volume;
    assert!(one > PLATE && one < PLATE + PI * 0.25 + 0.1, "{one}");

    // A round alone has nothing to be on.
    let row = || Layout::Grid(vec![Row::new([1.0, 0.0, 0.0], 2.0, 4.0)]);
    let alone = h.add("alone", Feature::pattern(vec![round], row()));
    assert!(failure(&mut h).contains("with the solid it is on"));
    h.suppress(alone, true);

    // With the peg, each copy has its own: four pegs, each rounded above
    // and bevelled at its foot.
    h.add("row", Feature::pattern(vec![peg, round, bevel], row()));
    let part = h.rebuild(&p).unwrap();
    solid(&part.body, PLATE + 4.0 * (one - PLATE));
    let count = |what: fn(&crate::brep::Surface) -> bool| {
        let used: std::collections::BTreeSet<usize> =
            part.body.faces().iter().map(|f| f.surface).collect();
        used.iter()
            .filter(|&&s| what(&part.body.surfaces()[s]))
            .count()
    };
    assert_eq!(
        count(|s| matches!(s, crate::brep::Surface::Torus { .. })),
        4
    );
    assert_eq!(count(|s| matches!(s, crate::brep::Surface::Cone { .. })), 4);

    // And mirrored: the same on the other side of the plate's middle.
    let middle = Frame::XZ.offset(-3.0);
    assert_eq!(middle.origin, [0.0, 3.0, 0.0]);
    h.add(
        "other side",
        Feature::mirror(vec![peg, round, bevel], middle),
    );
    let part = h.rebuild(&p).unwrap();
    solid(&part.body, PLATE + 5.0 * (one - PLATE));
    let tori: std::collections::BTreeSet<usize> = part
        .body
        .faces()
        .iter()
        .map(|f| f.surface)
        .filter(|&s| matches!(part.body.surfaces()[s], crate::brep::Surface::Torus { .. }))
        .collect();
    assert_eq!(tori.len(), 5);
}
