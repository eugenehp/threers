use super::*;
use crate::brep::Body;
use crate::Params;
use std::f64::consts::{PI, TAU};

fn volume(h: &mut History) -> f64 {
    let p = h.rebuild(&Params::new()).unwrap();
    assert!(p.body.is_valid_solid(1e-2));
    mass(&p.body, 1e-3).unwrap().volume
}

fn solid(body: Body) -> Feature {
    Feature::Solid {
        body: Box::new(body),
        combine: Combine::Add,
    }
}

fn square(a: f64) -> Sketch {
    let mut s = Sketch::new();
    s.polygon(&[[-a, -a], [a, -a], [a, a], [-a, a]]);
    s
}

#[test]
fn a_profile_follows_a_spline() {
    let mut h = History::new(1e-3);
    // A tube, along a curve that is not in one plane.
    let mut s = Sketch::new();
    let o = s.point([0.0, 0.0]);
    s.circle(o, 1.0);
    s.circle(o, 0.6);
    let s = h.add("ring", Feature::sketch(s, Frame::XY));
    let path = vec![
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 6.0],
        [5.0, 2.0, 10.0],
        [12.0, 0.0, 9.0],
    ];
    let line = crate::nurbs::construct::smooth_through(&path).unwrap();
    let long: f64 = (0..2000)
        .map(|i| {
            let at = |i: usize| line.point(line.param_at(i as f64 / 2000.0));
            crate::nurbs::v3::dist(at(i), at(i + 1))
        })
        .sum();
    h.add("tube", Feature::along(s, Along::spline(path)));
    // Pappus: what is round the curve's middle has its length.
    let v = volume(&mut h);
    let want = long * PI * (1.0 - 0.36);
    assert!((v / want - 1.0).abs() < 2e-3, "{v} {want}");
    let names = &h.rebuild(&Params::new()).unwrap().names;
    let of = |p: FacePart| names.iter().filter(|n| n.part == p).count();
    assert_eq!((of(FacePart::Start), of(FacePart::End)), (1, 1));
}

#[test]
fn a_helix_cuts_a_groove() {
    let mut h = History::new(2e-3);
    let rod = Body::cylinder([0.0; 3], [0.0, 0.0, 1.0], 5.0, 20.0);
    h.add("rod", solid(rod));
    let s = h.add("tool", Feature::sketch(square(0.5), Frame::XY));
    let mut along = Along::helix([0.0, 0.0, 5.0], [0.0, 0.0, 1.0], 5.0, 4.0, 2.25);
    if let Along::Helix { left, .. } = &mut along {
        *left = true;
    }
    h.add(
        "groove",
        Feature::Along {
            sketch: s,
            along,
            combine: Combine::Cut,
        },
    );
    let v = PI * 25.0 * 20.0 - volume(&mut h);
    let long = 2.25 * (TAU * 5.0).hypot(4.0);
    // Half of the tool is in the rod, and a little less for the bend.
    assert!(v > 0.47 * long && v < 0.52 * long, "{v} {long}");
}

#[test]
fn what_cannot_go_along_says_so() {
    let no = |along: Along| {
        let mut h = History::new(1e-2);
        let s = h.add("s", Feature::sketch(square(1.0), Frame::XY));
        h.add("along", Feature::along(s, along));
        h.rebuild(&Params::new()).unwrap_err().message
    };
    let z = [0.0, 0.0, 1.0];
    assert!(no(Along::helix([0.0; 3], z, 5.0, 1.0, 3.0)).contains("turns run into"));
    assert!(no(Along::helix([0.0; 3], z, 0.0, 4.0, 3.0)).contains("no width"));
    assert!(no(Along::helix([0.0; 3], [0.0; 3], 5.0, 4.0, 3.0)).contains("no axis"));
    assert!(no(Along::spline(vec![[0.0; 3]])).contains("no curve"));
}

/// Two walls at a right angle, 10 wide.
fn corner() -> History {
    let mut h = History::new(1e-3);
    let mut s = Sketch::new();
    s.polygon(&[
        [0.0, 0.0],
        [20.0, 0.0],
        [20.0, 2.0],
        [2.0, 2.0],
        [2.0, 20.0],
        [0.0, 20.0],
    ]);
    let s = h.add("angle", Feature::sketch(s, Frame::XZ));
    h.add("walls", Feature::extrude(s, 10.0));
    h
}

#[test]
fn a_rib_fills_to_the_solid() {
    let mut h = corner();
    let before = volume(&mut h);
    let mut s = Sketch::new();
    // Short of both walls, which it runs on to.
    let (a, b) = (s.point([10.0, 5.0]), s.point([5.0, 10.0]));
    s.line(a, b);
    let s = h.add("line", Feature::sketch(s, Frame::XZ.offset(5.0)));
    let rib = h.add("rib", Feature::rib(s, 1.0));
    let message = h.rebuild(&Params::new()).map(|_| ()).map_err(|e| e.message);
    let other = if message.is_err() {
        true
    } else {
        let v = volume(&mut h) - before;
        assert!((v - 0.5 * 11.0 * 11.0).abs() < 1e-3, "{v}");
        false
    };
    if let Some(Feature::Rib { flipped, .. }) = h.edit(rib) {
        *flipped = true;
    }
    if other {
        let v = volume(&mut h) - before;
        assert!((v - 0.5 * 11.0 * 11.0).abs() < 1e-3, "{v}");
    } else {
        let e = h.rebuild(&Params::new()).unwrap_err();
        assert!(e.message.contains("does not close"), "{e}");
    }
    // It is kept in a file like the rest.
    let again = History::from_json(&h.to_json()).unwrap();
    assert_eq!(again.to_json(), h.to_json());
}

#[test]
fn a_bent_rib_follows_its_line() {
    let mut h = corner();
    let before = volume(&mut h);
    let mut s = Sketch::new();
    let p = [[2.0, 12.0], [6.0, 8.0], [12.0, 2.0]].map(|p| s.point(p));
    let o = s.point([12.0, 12.0]);
    let _ = o;
    s.line(p[0], p[1]);
    s.line(p[1], p[2]);
    let s = h.add("line", Feature::sketch(s, Frame::XZ.offset(4.0)));
    h.add(
        "rib",
        Feature::Rib {
            sketch: s,
            thickness: 2.0.into(),
            flipped: true,
        },
    );
    let v = volume(&mut h) - before;
    assert!((v - 2.0 * 0.5 * 10.0 * 10.0).abs() < 1e-3, "{v}");
}

#[test]
fn letters_are_cut_and_raised() {
    for (by, sign) in [((-0.5, 0.0), -1.0), ((0.0, 0.5), 1.0)] {
        let mut h = History::new(5e-3);
        h.add("plate", solid(Body::cuboid([60.0, 20.0, 4.0])));
        let before = volume(&mut h);
        let mut s = Sketch::new();
        s.text("Rig 8", &Lettering::new(12.0, [-20.0, -4.0]));
        let area: f64 = s.profiles().unwrap().iter().map(Profile::area).sum();
        assert_eq!(s.profiles().unwrap().len(), 5);
        let s = h.add("name", Feature::sketch(s, Frame::XY.offset(2.0)));
        h.add(
            "letters",
            Feature::Extrude {
                sketch: s,
                from: by.0.into(),
                to: by.1.into(),
                draft: 0.0.into(),
                combine: if sign > 0.0 {
                    Combine::Add
                } else {
                    Combine::Cut
                },
            },
        );
        let v = volume(&mut h) - before;
        assert!((v - sign * 0.5 * area).abs() < 0.02 * area, "{v} {area}");
    }
}
/// Holes whose sides are in one line, which a triangulation can run together.
#[test]
fn a_dot_over_its_stem_leaves_no_gap() {
    let mut h = History::new(1e-3);
    h.add("plate", solid(Body::cuboid([10.0, 10.0, 2.0])));
    let mut s = Sketch::new();
    for x in [-3.0, 0.0, 3.0] {
        for (y, z) in [(-3.0, 1.0), (1.5, 3.0)] {
            s.polygon(&[[x, y], [x + 1.0, y], [x + 1.0, z], [x, z]]);
        }
    }
    let s = h.add("s", Feature::sketch(s, Frame::XY.offset(1.0)));
    h.add("cut", Feature::cut(s, -0.5, 1.0));
    let v = volume(&mut h);
    assert!((v - (200.0 - 0.5 * 3.0 * 5.5)).abs() < 1e-9, "{v}");
}
