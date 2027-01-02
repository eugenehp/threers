use super::*;
use crate::brep::Body;
use crate::nurbs::V3;
use crate::params::Params;
use std::f64::consts::{FRAC_PI_2, PI};

const TOL: f64 = 1e-3;

/// A plate 60 by 40, 2 thick.
fn plate() -> History {
    let mut s = Sketch::new();
    s.polygon(&[[0.0, 0.0], [60.0, 0.0], [60.0, 40.0], [0.0, 40.0]]);
    let mut h = History::new(TOL);
    let s = h.add("outline", Feature::sketch(s, Frame::XY));
    h.add("plate", Feature::extrude(s, 2.0));
    h
}

fn made(h: &mut History) -> Part {
    h.rebuild(&Params::new()).unwrap().clone()
}

/// The edge all of whose points are as `on` says.
fn edge(p: &Part, on: impl Fn(V3) -> bool) -> EdgeRef {
    let b = &p.body;
    let is = |e: &usize| b.edges()[*e].vertices.iter().all(|&v| on(b.vertices()[v]));
    let all: Vec<usize> = (0..b.edges().len()).filter(is).collect();
    assert_eq!(all.len(), 1);
    p.edge_ref(all[0]).unwrap()
}

fn face(b: &Body, on: impl Fn(V3) -> bool) -> usize {
    let is = |f: &usize| {
        let mut v = b.faces()[*f]
            .edges
            .iter()
            .flat_map(|&e| &b.edges()[e].vertices);
        v.all(|&v| on(b.vertices()[v]))
    };
    let all: Vec<usize> = (0..b.faces().len()).filter(is).collect();
    assert_eq!(all.len(), 1);
    all[0]
}

fn at(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-7
}

fn super_at(a: f64, b: f64) -> bool {
    at(a, b)
}

fn close(a: f64, b: f64, by: f64) {
    assert!((a - b).abs() <= by, "{a} is not {b}");
}

fn volume(p: &Part) -> f64 {
    assert!(p.body.is_valid_solid(TOL), "{:?}", p.body.defects(TOL));
    mass(&p.body, 1e-3).unwrap().volume
}

fn flange(edges: Vec<EdgeRef>, length: f64) -> Flange {
    Flange::new(edges, length, 3.0)
}

/// How much is in a bend, for each unit along it.
fn ring(angle: f64) -> f64 {
    0.5 * angle * (25.0 - 9.0)
}

#[test]
fn a_tray_folds_and_unfolds() {
    let mut h = plate();
    let p = made(&mut h);
    let edges = vec![
        edge(&p, |v| v[0] == 60.0 && v[2] == 2.0),
        edge(&p, |v| v[1] == 40.0 && v[2] == 2.0),
        edge(&p, |v| v[0] == 0.0 && v[2] == 2.0),
        edge(&p, |v| v[1] == 0.0 && v[2] == 2.0),
    ];
    h.add("walls", Feature::Flange(flange(edges, 15.0)));
    let p = made(&mut h);
    let long = 2.0 * (60.0 + 40.0);
    close(volume(&p), 4800.0 + long * (ring(FRAC_PI_2) + 30.0), 0.5);
    let top = face(&p.body, |v| at(v[2], 2.0));
    let flat = unfold(&p.body, top, 0.4, TOL).unwrap();
    let bend = FRAC_PI_2 * (3.0 + 0.4 * 2.0);
    close(flat.area, 2400.0 + long * (bend + 15.0), 1e-6);
    let [w, d] = flat.size();
    close(w, 60.0 + 2.0 * (bend + 15.0), 1e-6);
    close(d, 40.0 + 2.0 * (bend + 15.0), 1e-6);
    // A cross: twelve lines, those over a bend being one.
    assert_eq!((flat.outlines.len(), flat.outlines[0].len()), (1, 12));
    assert_eq!(flat.bends.len(), 4);
    for b in &flat.bends {
        assert!(b.up && b.says() == "up 90° R3", "{}", b.says());
        close(b.width, bend, 1e-9);
    }
    // From below the bends go down, and take the same.
    let under = face(&p.body, |v| at(v[2], 0.0));
    let back = unfold(&p.body, under, 0.4, TOL).unwrap();
    close(back.area, flat.area, 1e-6);
    assert!(back.bends.iter().all(|b| !b.up && at(b.bend.radius, 3.0)));

    let dxf = flat.to_dxf();
    let count = |l: &str| dxf.entities.iter().filter(|e| e.layer() == l).count();
    assert_eq!(
        [count("CUT"), count("BEND_UP"), count("BEND_DOWN")],
        [12, 4, 0]
    );
    assert_eq!(flat.to_svg(5.0).children.len(), 5);

    // Saved and read it is the same.
    let mut again = History::from_json(&h.to_json()).unwrap();
    close(volume(&made(&mut again)), volume(&p), 1e-9);
}

#[test]
fn bends_on_bends_and_holes_come_along() {
    let mut h = plate();
    let p = made(&mut h);
    let e = edge(&p, |v| v[0] == 60.0 && v[2] == 2.0);
    // Less than the edge, and slanting.
    let wall = flange(vec![e], 20.0).insets(4.0, 10.0).angle(PI / 3.0);
    h.add("wall", Feature::Flange(wall));
    let p = made(&mut h);
    close(volume(&p), 4800.0 + 26.0 * (ring(PI / 3.0) + 40.0), 0.3);
    // Seen from x beyond it, left is at y = 0.
    let far = p.body.vertices().iter().filter(|v| v[0] > 61.0);
    let (lo, hi) = far.fold((99.0, 0.0), |r: (f64, f64), v| {
        (r.0.min(v[1]), r.1.max(v[1]))
    });
    assert!(at(lo, 4.0) && at(hi, 30.0), "{lo} {hi}");

    // A lip out from its end, turned the other way: on its outer side.
    let (s, c) = (PI / 3.0).sin_cos();
    let out = |far: f64, on: f64| [60.0 + far * s + on * c, 5.0 - far * c + on * s];
    let tip = out(5.0, 20.0);
    let e = edge(&p, |v| at(v[0], tip[0]) && at(v[2], tip[1]));
    h.add("lip", Feature::Flange(flange(vec![e], 8.0).angle(PI / 3.0)));
    let p = made(&mut h);
    let whole = 4800.0 + 26.0 * (2.0 * ring(PI / 3.0) + 40.0 + 16.0);
    close(volume(&p), whole, 0.5);

    // A hole through the plate, and one through the wall's bend, from above.
    let mut s = Sketch::new();
    let a = s.point([20.0, 20.0]);
    s.circle(a, 4.0);
    let b = s.point([61.5, 17.0]);
    s.circle(b, 3.0);
    let s = h.add("holes", Feature::sketch(s, Frame::XY));
    h.add("drill", Feature::cut(s, -5.0, 9.0));
    let p = made(&mut h);
    let top = face(&p.body, |v| at(v[2], 2.0));
    let flat = unfold(&p.body, top, 0.5, TOL).unwrap();
    assert_eq!(flat.outlines.len(), 3);
    assert_eq!(flat.bends.iter().map(|b| b.up).collect::<Vec<_>>().len(), 2);
    assert!(flat.bends.iter().any(|b| b.up) && flat.bends.iter().any(|b| !b.up));
    let bend = PI / 3.0 * 4.0;
    let sheet = 2400.0 + 26.0 * (2.0 * bend + 28.0);
    // The hole in the bend is longer flat than from above: by what the wall
    // rises there, and by the bend's middle being further out.
    let n = 200_000;
    let strips = (0..n).map(|i| {
        let x = -3.0 + 6.0 * (f64::from(i) + 0.5) / f64::from(n);
        let out = 61.5 + x - 60.0;
        let steep = if out < 0.0 {
            1.0
        } else if out < 3.0 * (PI / 3.0).sin() {
            4.0 / (9.0 - out * out).sqrt()
        } else {
            2.0
        };
        2.0 * (9.0 - x * x).sqrt() * steep * 6.0 / f64::from(n)
    });
    close(flat.area, sheet - PI * 16.0 - strips.sum::<f64>(), 0.05);
    let round = |c: &FlatCurve| matches!(c, FlatCurve::Arc { radius, sweep, .. } if at(*radius, 4.0) && at(sweep.abs(), 2.0 * PI));
    assert!(flat.outlines.iter().flatten().any(round));
    assert!(flat
        .outlines
        .iter()
        .flatten()
        .any(|c| matches!(c, FlatCurve::Path(_))));

    // By a table.
    let table = |b: &Bend| b.from_deduction(1.5);
    let by = unfold_by(&p.body, top, &table, TOL).unwrap();
    let each = 10.0 * (PI / 6.0).tan() - 1.5;
    for b in &by.bends {
        close(b.width, each, 1e-3);
    }
}

#[test]
fn a_hem_lies_over_the_sheet() {
    let mut h = plate();
    let p = made(&mut h);
    let e = edge(&p, |v| v[1] == 0.0 && v[2] == 2.0);
    let hem = Flange::new(vec![e], 10.0, 0.5).angle(PI);
    h.add("hem", Feature::Flange(hem));
    let p = made(&mut h);
    let bend = 0.5 * PI * (6.25 - 0.25);
    close(volume(&p), 4800.0 + 60.0 * (bend + 20.0), 0.5);
    let under = face(&p.body, |v| at(v[2], 0.0));
    let flat = unfold(&p.body, under, 0.4, TOL).unwrap();
    close(flat.area, 60.0 * (40.0 + PI * 1.3 + 10.0), 1e-6);
}

#[test]
fn what_is_no_sheet_says_why() {
    let mut h = plate();
    let p = made(&mut h);
    let top = face(&p.body, |v| v[2] == 2.0);
    let e = edge(&p, |v| v[0] == 60.0 && v[2] == 2.0);
    let upright = edge(&p, |v| v[0] == 60.0 && v[1] == 40.0);
    let id = h.add("wall", Feature::Flange(flange(vec![e.clone()], 20.0)));
    let mut fails = |f: Flange, says: &str| {
        *h.edit(id).unwrap() = Feature::Flange(f);
        let e = h.rebuild(&Params::new()).unwrap_err().message;
        assert!(e.contains(says), "{e}");
    };
    fails(flange(vec![upright], 20.0), "straight edge");
    fails(flange(vec![e.clone()], 20.0).insets(30.0, 10.0), "nothing");
    fails(flange(vec![e.clone()], 20.0).angle(4.0), "half a turn");
    fails(Flange::new(vec![e.clone()], 20.0, 0.0), "radius");
    fails(flange(vec![e], -1.0), "length");
    // A sheet is unfolded from a flat face of its own.
    assert!(unfold(&p.body, 99, 0.4, TOL).is_err());
    assert!(unfold(&p.body, top, 1.4, TOL).is_err());
    let rod = Body::cylinder([0.0; 3], [0.0, 0.0, 1.0], 5.0, 9.0);
    let side = (0..3).find(|&f| rod.surfaces()[rod.faces()[f].surface].kind() == "cylinder");
    assert!(unfold(&rod, side.unwrap(), 0.4, TOL).is_err());

    // A pipe with flat sides closes on itself.
    let mut s = Sketch::new();
    for (r, half) in [(5.0, 10.0), (3.0, 10.0)] {
        let p = [[-half, -r], [half, -r], [half, r], [-half, r]].map(|p| s.point(p));
        s.line(p[0], p[1]);
        s.line(p[2], p[3]);
        let c = [[half, 0.0], [-half, 0.0]].map(|p| s.point(p));
        s.arc(c[0], p[1], p[2]);
        s.arc(c[1], p[3], p[0]);
    }
    let mut h = History::new(TOL);
    let s = h.add("s", Feature::sketch(s, Frame::XY));
    h.add("pipe", Feature::extrude(s, 7.0));
    let p = made(&mut h);
    let side = face(&p.body, |v| at(v[1], 5.0));
    let e = unfold(&p.body, side, 0.4, TOL).unwrap_err().0;
    assert!(e.contains("closes on itself"), "{e}");

    // Two thicknesses.
    let mut h = plate();
    let p = made(&mut h);
    let e = edge(&p, |v| v[0] == 60.0 && v[2] == 2.0);
    h.add("wall", Feature::Flange(flange(vec![e], 20.0)));
    let p = made(&mut h);
    let outer = face(&p.body, |v| at(v[0], 65.0));
    let faces = vec![p.face_ref(outer).unwrap()];
    let thicker = h.add(
        "thicker",
        Feature::MoveFaces {
            faces,
            distance: 0.0.into(),
        },
    );
    let top = face(&p.body, |v| at(v[2], 2.0));
    let ok = unfold(&p.body, top, 0.4, TOL).unwrap();
    assert_eq!(ok.bends.len(), 1);
    let mut s = Sketch::new();
    s.polygon(&[[64.0, 0.0], [67.0, 0.0], [67.0, 40.0], [64.0, 40.0]]);
    let s = h.add("s", Feature::sketch(s, Frame::XY));
    h.remove(thicker);
    let mut pad = Feature::extrude(s, 25.0);
    if let Feature::Extrude { from, .. } = &mut pad {
        *from = 5.0.into();
    }
    h.add("pad", pad);
    let p = made(&mut h);
    let top = face(&p.body, |v| at(v[2], 2.0));
    let e = unfold(&p.body, top, 0.4, TOL).unwrap_err().0;
    assert!(e.contains("thick"), "{e}");
}

/// A plate with walls up all round, and what its flat sheet is.
fn tray(corners: Corners, angle: f64) -> (History, Part) {
    let mut h = plate();
    let p = made(&mut h);
    let edges = vec![
        edge(&p, |v| v[0] == 60.0 && v[2] == 2.0),
        edge(&p, |v| v[1] == 40.0 && v[2] == 2.0),
        edge(&p, |v| v[0] == 0.0 && v[2] == 2.0),
        edge(&p, |v| v[1] == 0.0 && v[2] == 2.0),
    ];
    let f = flange(edges, 15.0).angle(angle).corners(corners);
    h.add("walls", Feature::Flange(f));
    let p = made(&mut h);
    (h, p)
}

#[test]
fn walls_meet_at_corners() {
    let gap = 0.4;
    let meet = Corners::Meet { gap: gap.into() };
    let (h, p) = tray(meet, FRAC_PI_2);
    // The flat part goes on by the bend's radius, and half a gap less.
    let on = 3.0 - 0.5 * gap * 2f64.sqrt();
    let long = 200.0;
    let more = 8.0 * on * 15.0;
    close(
        volume(&p),
        4800.0 + long * (ring(FRAC_PI_2) + 30.0) + 2.0 * more,
        0.5,
    );
    let top = face(&p.body, |v| at(v[2], 2.0));
    let flat = unfold(&p.body, top, 0.4, TOL).unwrap();
    let bend = FRAC_PI_2 * (3.0 + 0.4 * 2.0);
    close(flat.area, 2400.0 + long * (bend + 15.0) + more, 1e-6);
    assert_eq!((flat.outlines.len(), flat.bends.len()), (1, 4));
    let mut again = History::from_json(&h.to_json()).unwrap();
    close(volume(&made(&mut again)), volume(&p), 1e-9);

    // Leaning out they go on further the higher they are, leaning in less.
    for angle in [PI / 3.0, 2.0 * PI / 3.0] {
        let (_, p) = tray(Corners::Meet { gap: gap.into() }, angle);
        let top = face(&p.body, |v| at(v[2], 2.0));
        let flat = unfold(&p.body, top, 0.4, TOL).unwrap();
        // The narrower of the two faces decides.
        let foot = 3.0 * angle.sin();
        let mean = foot + 0.5 * 15.0 * angle.cos() - 0.5 * gap * 2f64.sqrt();
        let bend = angle * (3.0 + 0.4 * 2.0);
        let area = 2400.0 + long * (bend + 15.0) + 8.0 * 15.0 * mean;
        close(flat.area, area, 1e-6);
        let inner = mass(&p.body, TOL).unwrap().volume;
        close(
            inner,
            4800.0 + long * (ring(angle) + 30.0) + 2.0 * 8.0 * 15.0 * mean,
            0.5,
        );
    }

    // One over the other.
    let (_, p) = tray(Corners::Over { gap: gap.into() }, FRAC_PI_2);
    let top = face(&p.body, |v| at(v[2], 2.0));
    let flat = unfold(&p.body, top, 0.4, TOL).unwrap();
    let more = 4.0 * 15.0 * (5.0 + 3.0 - gap);
    close(flat.area, 2400.0 + long * (bend + 15.0) + more, 1e-6);
    volume(&p);
}

#[test]
fn walls_at_a_corner_that_goes_in_keep_clear() {
    // An L with walls along the two edges of its inner corner at (30, 20).
    let mut h = History::new(TOL);
    let mut s = Sketch::new();
    s.polygon(&[
        [0.0, 0.0],
        [60.0, 0.0],
        [60.0, 20.0],
        [30.0, 20.0],
        [30.0, 50.0],
        [0.0, 50.0],
    ]);
    let s = h.add("outline", Feature::sketch(s, Frame::XY));
    h.add("plate", Feature::extrude(s, 2.0));
    let p = made(&mut h);
    let edges = vec![
        edge(&p, |v| v[1] == 20.0 && v[2] == 2.0),
        edge(&p, |v| v[0] == 30.0 && v[2] == 2.0),
    ];
    for angle in [FRAC_PI_2, PI / 3.0] {
        let f = flange(edges.clone(), 10.0)
            .angle(angle)
            .corners(Corners::Meet { gap: 0.4.into() });
        let mut h = h.clone();
        h.add("walls", Feature::Flange(f));
        let p = made(&mut h);
        let top = face(&p.body, |v| at(v[2], 2.0));
        let flat = unfold(&p.body, top, 0.4, TOL).unwrap();
        assert_eq!((flat.outlines.len(), flat.bends.len()), (1, 2));
        // Each wall is cut back by the bend's outer length and half the gap,
        // and then by as much as it is high.
        let back = angle * 5.0 + 0.2 * 2f64.sqrt();
        let bend = angle * (3.0 + 0.4 * 2.0);
        let wall = (30.0 - back) * (bend + 10.0) - 50.0;
        close(flat.area, 60.0 * 20.0 + 30.0 * 30.0 + 2.0 * wall, 1e-6);
        assert_eq!(super::rib::pieces(&p, TOL).len(), 1);
    }
}

#[test]
fn slots_are_cut_beside_a_bend() {
    for round in [false, true] {
        let mut h = plate();
        let p = made(&mut h);
        let e = edge(&p, |v| v[0] == 60.0 && v[2] == 2.0);
        let mut f = flange(vec![e], 20.0).insets(10.0, 2.0).relief(2.0, 3.0);
        f.relief.as_mut().unwrap().round = round;
        if round {
            f.insets = [10.0.into(), 4.0.into()];
        }
        let wide = if round { 26.0 } else { 28.0 };
        h.add("wall", Feature::Flange(f));
        let p = made(&mut h);
        let slot = if round { 4.0 + PI / 2.0 } else { 6.0 };
        let sheet = 4800.0 + wide * (ring(FRAC_PI_2) + 40.0) - 4.0 * slot;
        close(volume(&p), sheet, 0.3);
        let top = face(&p.body, |v| at(v[2], 2.0));
        let flat = unfold(&p.body, top, 0.4, TOL).unwrap();
        let bend = FRAC_PI_2 * 3.8;
        close(flat.area, 2400.0 - 2.0 * slot + wide * (bend + 20.0), 1e-3);
        let mut again = History::from_json(&h.to_json()).unwrap();
        close(volume(&made(&mut again)), volume(&p), 1e-9);
    }
}

#[test]
fn shapes_are_pressed_and_marked() {
    let lean = 0.5;
    for height in [6.0, -6.0] {
        let mut h = plate();
        let p = made(&mut h);
        let e = edge(&p, |v| v[0] == 60.0 && v[2] == 2.0);
        h.add("wall", Feature::Flange(flange(vec![e], 20.0)));
        // A dimple and a louvre, drawn on the top face.
        let mut s = Sketch::new();
        let c = s.point([15.0, 20.0]);
        s.circle(c, 8.0);
        let (_, sides) = s.polygon(&[[30.0, 5.0], [55.0, 5.0], [55.0, 30.0], [30.0, 30.0]]);
        let s = h.add("s", Feature::sketch(s, Frame::XY.offset(2.0)));
        let mut f = Feature::form(s, height, lean);
        if let Feature::Form { open, .. } = &mut f {
            open.push(sides[0]);
        }
        h.add("press", f);
        let p = made(&mut h);
        let whole = volume(&p);

        let slope = f64::tan(lean);
        // What is in a cone or a pyramid that leans in from a size.
        let cone = |r: f64, tall: f64| {
            let q = r - tall * slope;
            PI * tall * (r * r + r * q + q * q) / 3.0
        };
        let block = |a: f64, tall: f64| {
            let b = a - 2.0 * tall * slope;
            tall * (a * a + a * b + b * b) / 3.0
        };
        // The hollow's size at the face it goes in by.
        let foot = |r: f64| r - (2.0 / f64::sin(lean) - 2.0) * slope;
        let dimple = cone(8.0, 6.0) - cone(foot(8.0), 6.0);
        let hood = block(25.0, 6.0) - block(2.0 * foot(12.5), 6.0);
        // The open side: a wall 2 thick less, over the sheet.
        let up = 4.0;
        let at = |z: f64| 2.0 * foot(12.5) - 2.0 * (2.0 + z) * slope;
        let wall = 2.0 / f64::cos(lean) * up * 0.5 * (at(0.0) + at(up));
        let bent = 4800.0 + 40.0 * (ring(FRAC_PI_2) + 40.0);
        close(whole, bent + dimple + hood - wall, 0.6);

        let on_top = |f: usize| {
            let edges = &p.body.faces()[f].edges;
            let mut v = edges.iter().flat_map(|&e| &p.body.edges()[e].vertices);
            !p.names[f].is_formed() && v.all(|&v| super_at(p.body.vertices()[v][2], 2.0))
        };
        let tops: Vec<usize> = (0..p.names.len()).filter(|&f| on_top(f)).collect();
        let &[top] = &tops[..] else {
            panic!("{tops:?}")
        };
        let flat = p.unfold(top, 0.4, TOL).unwrap();
        assert_eq!((flat.outlines.len(), flat.forms.len()), (1, 2));
        close(flat.area, 40.0 * (60.0 + FRAC_PI_2 * 3.8 + 20.0), 1e-6);
        for f in &flat.forms {
            assert!(
                (f.up, super_at(f.height, 6.0)) == (height > 0.0, true),
                "{}",
                f.says()
            );
        }
        // A body alone has holes there.
        let bare = unfold(&p.body, top, 0.4, TOL).unwrap();
        assert!(bare.outlines.len() == 3 && bare.forms.is_empty());
        let dxf = flat.to_dxf();
        assert!(dxf.entities.iter().any(|e| e.layer() == "FORM"));
        let mut again = History::from_json(&h.to_json()).unwrap();
        close(volume(&made(&mut again)), whole, 1e-9);
    }
    // Over the sheet's end there is nothing to press.
    let mut h = plate();
    let mut s = Sketch::new();
    let c = s.point([58.0, 20.0]);
    s.circle(c, 8.0);
    let s = h.add("s", Feature::sketch(s, Frame::XY.offset(2.0)));
    h.add("press", Feature::form(s, 6.0, lean));
    let e = h.rebuild(&Params::new()).unwrap_err().message;
    assert!(e.contains("sheet"), "{e}");
}
