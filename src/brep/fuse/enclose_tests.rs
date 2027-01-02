use super::*;
use crate::brep::{sew, SewOptions};
use crate::nurbs::construct::{cylinder, extrude, interpolate, plane, sphere};
use crate::nurbs::NurbsSurface;
use std::f64::consts::PI;

const FINE: f64 = 1e-3;

fn volume(b: &Body) -> f64 {
    assert!(b.is_valid_solid(FINE), "{:?}", b.defects(FINE));
    let (mesh, report) = b.tessellate(FINE);
    assert!(
        report.is_closed() && report.carried_through == 0,
        "{report:?}"
    );
    let p = &mesh.get_attribute("position").unwrap().array;
    let at = |i: u32| [0, 1, 2].map(|k| f64::from(p[3 * i as usize + k]));
    let all = mesh.index.as_ref().unwrap().as_chunks::<3>().0.iter();
    all.map(|t| {
        let [a, b, c] = t.map(at);
        v3::dot(a, v3::cross(b, c)) / 6.0
    })
    .sum()
}

#[track_caller]
fn close(a: f64, b: f64, within: f64) {
    assert!((a - b).abs() <= within, "{a} for {b}");
}

fn sheet(s: &NurbsSurface) -> Body {
    Body::sheet(s, FINE)
}

/// A flat sheet about a point, `x` and `y` to either side.
fn flat(o: V3, x: V3, y: V3) -> Body {
    let corner = v3::sub(v3::sub(o, x), y);
    sheet(&plane(corner, v3::scale(x, 2.0), v3::scale(y, 2.0)))
}

/// The six planes of a box, each much too large.
fn planes(size: V3, over: f64) -> Vec<Body> {
    let mut out = Vec::new();
    for k in 0..3 {
        let (mut x, mut y) = ([0.0; 3], [0.0; 3]);
        x[(k + 1) % 3] = over;
        y[(k + 2) % 3] = over;
        for end in [0.0, size[k]] {
            let mut o = size.map(|s| s / 2.0);
            o[k] = end;
            out.push(flat(o, x, y));
        }
    }
    out
}

/// A sheet that waves along x about a height.
fn wave(z: f64, by: f64) -> Body {
    let p: Vec<V3> = (0..=32)
        .map(|i| i as f64 / 4.0 - 4.0)
        .map(|x| [x, -4.0, z + by * x.sin()])
        .collect();
    let (c, _) = interpolate(&p, false).unwrap();
    sheet(&extrude(&c, [0.0, 8.0, 0.0]))
}

#[test]
fn six_large_planes_enclose_a_box() {
    let all = enclose(&planes([3.0, 2.0, 1.0], 9.0), FINE).unwrap();
    assert_eq!(all.spaces(), 1);
    close(all.volumes()[0], 6.0, 1e-6);
    let b = all.solid().unwrap();
    assert_eq!(
        (b.faces().len(), b.edges().len(), b.vertices().len()),
        (6, 12, 8)
    );
    close(volume(&b), 6.0, 1e-6);
    let five = enclose(&planes([3.0, 2.0, 1.0], 9.0)[..5], FINE);
    assert_eq!(five.err(), Some(EncloseError::Nothing));
}

#[test]
fn a_wall_inside_makes_two_spaces_and_none_in_the_whole() {
    let mut s = planes([3.0, 2.0, 1.0], 9.0);
    s.push(flat([1.0, 1.0, 0.5], [0.0, 5.0, 0.0], [0.0, 0.0, 5.0]));
    let all = enclose(&s, FINE).unwrap();
    assert_eq!(all.spaces(), 2);
    close(volume(&all.space(&[0]).unwrap()), 4.0, 1e-6);
    close(volume(&all.space(&[1]).unwrap()), 2.0, 1e-6);
    let whole = all.solid().unwrap();
    assert_eq!((whole.faces().len(), whole.edges().len()), (6, 12));
    close(volume(&whole), 6.0, 1e-6);
    assert_eq!(all.space(&[2]).err(), Some(EncloseError::Space(2)));
    // One that ends inside parts nothing.
    s.pop();
    s.push(flat([1.0, 1.0, 0.5], [0.0, 0.5, 0.0], [0.0, 0.0, 0.8]));
    let all = enclose(&s, FINE).unwrap();
    assert_eq!(all.spaces(), 1);
    close(volume(&all.solid().unwrap()), 6.0, 1e-6);
}

#[test]
fn a_tube_between_two_waves() {
    let tube = sheet(&cylinder([0.0, 0.0, -3.0], [0.0, 0.0, 1.0], 1.0, 6.0));
    let all = enclose(&[tube, wave(-1.0, 0.2), wave(1.0, 0.3)], FINE).unwrap();
    let b = all.solid().unwrap();
    assert_eq!(b.faces().len(), 3);
    // The waves are odd in x: as much above as below.
    close(volume(&b), 2.0 * PI, 0.01);
    // Which can be cut like any other.
    let slab = Body::cuboid([9.0, 9.0, 0.5]);
    let cut = b.boolean(&slab, BooleanOp::Difference, FINE).unwrap();
    close(volume(&cut), 1.5 * PI, 0.01);
}

#[test]
fn two_freeform_sheets_that_cross_enclose_a_lens() {
    let dome = |sign: f64| {
        let line = |f: &dyn Fn(f64) -> V3| {
            let p: Vec<V3> = (0..17).map(|i| f(i as f64 / 4.0 - 2.0)).collect();
            interpolate(&p, false).unwrap().0
        };
        let z = |x: f64, y: f64| sign * (1.0 - 0.5 * (x * x + y * y));
        let at = [-2.0, -0.7, 0.6, 2.0];
        let us = at.map(|y| line(&|x| [x, y, z(x, y)]));
        let vs = at.map(|x| line(&|y| [x, y, z(x, y)]));
        sheet(&crate::nurbs::network(&us, &vs, 1e-3).unwrap())
    };
    let b = enclose(&[dome(1.0), dome(-1.0)], FINE)
        .unwrap()
        .solid()
        .unwrap();
    assert_eq!(b.faces().len(), 2);
    // Two caps of a paraboloid, each half its cylinder.
    close(volume(&b), 2.0 * PI, 0.01);
}

#[test]
fn a_ball_a_plane_goes_through_is_two_spaces() {
    let mid = flat([0.0, 0.0, 0.5], [2.0, 0.0, 0.0], [0.0, 2.0, 0.0]);
    let cap = PI * 0.25 * 2.5 / 3.0;
    let whole = 4.0 / 3.0 * PI;
    for ball in [sheet(&sphere([0.0; 3], 1.0)), Body::sphere([0.0; 3], 1.0)] {
        let all = enclose(&[ball, mid.clone()], FINE).unwrap();
        assert_eq!(all.spaces(), 2);
        close(volume(&all.space(&[0]).unwrap()), whole - cap, 0.01);
        close(volume(&all.space(&[1]).unwrap()), cap, 0.01);
        let one = all.solid().unwrap();
        close(volume(&one), whole, 0.01);
    }
}

#[test]
fn a_box_within_is_a_hollow_and_a_space() {
    let mut s = planes([4.0, 4.0, 4.0], 9.0);
    s.push(Body::cuboid([1.0; 3]).translated([2.0; 3]).unwrap());
    let all = enclose(&s, FINE).unwrap();
    assert_eq!(all.spaces(), 2);
    close(all.volumes()[0], 63.0, 1e-6);
    close(volume(&all.space(&[0]).unwrap()), 63.0, 1e-6);
    close(volume(&all.space(&[1]).unwrap()), 1.0, 1e-6);
    close(volume(&all.solid().unwrap()), 64.0, 1e-6);
}

#[test]
fn a_rounding_that_only_touches_the_sheets_it_joins() {
    // A floor and a wall that run on past a quarter round between them: the
    // space is what lies between it and the corner.
    let c = crate::nurbs::construct::arc(
        [1.0, 0.0, 1.0],
        [-1.0, 0.0, 0.0],
        [0.0, 0.0, -1.0],
        1.0,
        0.0,
        PI / 2.0,
    );
    let round = sheet(&extrude(&c, [0.0, 2.0, 0.0]));
    let floor = flat([1.0, 1.0, 0.0], [3.0, 0.0, 0.0], [0.0, 3.0, 0.0]);
    let wall = flat([0.0, 1.0, 1.0], [0.0, 3.0, 0.0], [0.0, 0.0, 3.0]);
    let ends = [0.5, 1.5].map(|y| flat([1.0, y, 1.0], [3.0, 0.0, 0.0], [0.0, 0.0, 3.0]));
    let [a, b] = ends;
    let all = enclose(&[floor, wall, round, a, b], FINE).unwrap();
    assert_eq!(all.spaces(), 1);
    let b = all.solid().unwrap();
    assert_eq!(b.faces().len(), 5);
    close(volume(&b), 1.0 - PI / 4.0, 2e-3);
}

#[test]
fn sheets_on_each_other() {
    let mut s = planes([3.0, 2.0, 1.0], 9.0);
    // The same floor again, only smaller.
    s.push(flat([1.5, 1.0, 0.0], [4.0, 0.0, 0.0], [0.0, 4.0, 0.0]));
    let b = enclose(&s, FINE).unwrap().solid().unwrap();
    close(volume(&b), 6.0, 1e-6);
    let same = [wave(0.0, 0.3), wave(0.0, 0.3)];
    let refused = enclose(&same, FINE).err().unwrap();
    assert!(matches!(
        refused,
        EncloseError::Nothing | EncloseError::Overlap(..) | EncloseError::Tangent(..)
    ));
}

#[test]
fn a_sheet_split_where_others_cross_it() {
    let tube = sheet(&cylinder([0.0, 0.0, -3.0], [0.0, 0.0, 1.0], 1.0, 6.0));
    let (low, high) = (wave(-1.0, 0.2), wave(1.0, 0.3));
    let parts = tube.split(&[low.clone(), high.clone()], FINE).unwrap();
    assert_eq!(parts.len(), 3);
    // The middle one and the discs out of the waves, sewn by hand.
    let on = |b: &Body, z: f64, r: f64| {
        let p = b.vertices().iter();
        let z_in = p.clone().all(|p| (p[2] - z).abs() < 1.5);
        z_in && p.clone().all(|p| p[0].hypot(p[1]) < r + 0.01)
    };
    let pick = |parts: Vec<Body>, z: f64| {
        let mut own = parts.into_iter().filter(|b| on(b, z, 1.0));
        let one = own.next().unwrap();
        assert!(own.next().is_none());
        one
    };
    let discs = [(low, -1.0), (high, 1.0)].map(|(w, z)| {
        let parts = w.split(std::slice::from_ref(&tube), FINE).unwrap();
        assert_eq!(parts.len(), 2);
        pick(parts, z)
    });
    let [a, b] = discs;
    let sewn = sew(&[a, pick(parts, 0.0), b], &SewOptions::within(2.0 * FINE)).unwrap();
    close(volume(&sewn.solid().unwrap()), 2.0 * PI, 0.01);
    let whole = tube.split(
        &[flat([5.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0])],
        FINE,
    );
    assert_eq!(whole.unwrap().len(), 1);
}

#[test]
fn what_cannot_be_enclosed_says_why() {
    let why = |s: &[Body], t: f64| enclose(s, t).err().unwrap();
    assert_eq!(why(&[], FINE), EncloseError::Empty);
    assert_eq!(why(&[wave(0.0, 0.1)], 0.0), EncloseError::Size(0.0));
    assert_eq!(why(&[wave(0.0, 0.1)], FINE), EncloseError::Nothing);
}

#[test]
fn a_blend_between_two_pipes_closed_by_sheets_across() {
    use crate::nurbs::{blend, BlendOptions, Side};
    let a = cylinder([0.0; 3], [0.0, 0.0, 1.0], 1.0, 2.0);
    let b = cylinder([1.5, 0.0, 5.0], [0.0, 0.0, 1.0], 0.6, 2.0);
    let between = blend(&a, Side::VHigh, &b, Side::VLow, &BlendOptions::default()).unwrap();
    let mut s: Vec<Body> = [&a, &between, &b].map(sheet).to_vec();
    let sewn = sew(&s, &SewOptions::within(1e-6).capped()).unwrap();
    let whole = volume(&sewn.solid().unwrap());
    // Half a unit off either end.
    s.push(wave(0.5, 0.0));
    s.push(flat([0.0, 0.0, 6.5], [4.0, 0.0, 0.0], [0.0, 4.0, 0.0]));
    let all = enclose(&s, FINE).unwrap();
    assert_eq!(all.spaces(), 1);
    let b = all.solid().unwrap();
    assert_eq!(b.faces().len(), 5);
    close(volume(&b), whole - 0.5 * PI - 0.5 * PI * 0.36, 0.02);
}

#[test]
fn any_size_and_place() {
    for (k, by) in [(1e-2, 0.0), (1e3, 0.0), (1.0, 500.0)] {
        let at = |p: V3| v3::add(v3::scale(p, k), [by; 3]);
        let tube = cylinder(at([0.0, 0.0, -2.0]), [0.0, 0.0, 1.0], k, 4.0 * k);
        let low = plane(
            at([-3.0, -3.0, -1.0]),
            [6.0 * k, 0.0, 0.0],
            [0.0, 6.0 * k, 0.0],
        );
        let high = plane(
            at([-3.0, -3.0, 0.5]),
            [6.0 * k, 0.0, k],
            [0.0, 6.0 * k, 0.0],
        );
        let sheets = [tube, low, high].map(|s| Body::sheet(&s, FINE * k));
        let all = enclose(&sheets, FINE * k).unwrap();
        close(all.volumes()[0] / k.powi(3), 2.0 * PI, 0.02);
        assert!(all.solid().unwrap().is_valid_solid(FINE * k));
    }
}

#[test]
fn an_enclosed_solid_is_a_step_of_a_history() {
    use crate::cad::{Combine, Feature, Frame, History, Sketch};
    use crate::Params;
    let tube = sheet(&cylinder([0.0, 0.0, -3.0], [0.0, 0.0, 1.0], 1.0, 6.0));
    let all = enclose(&[tube, wave(-1.0, 0.2), wave(1.0, 0.3)], FINE).unwrap();
    let body = Box::new(all.solid().unwrap());
    let mut h = History::new(FINE);
    h.add(
        "lens",
        Feature::Solid {
            body,
            combine: Combine::Add,
        },
    );
    let mut s = Sketch::new();
    let m = s.point([0.0, 0.0]);
    s.circle(m, 0.4);
    let s = h.add("round", Feature::sketch(s, Frame::XY));
    h.add("bore", Feature::cut(s, -3.0, 3.0));
    let mut h = History::from_json(&h.to_json()).unwrap();
    let made = h.rebuild(&Params::new()).unwrap();
    close(volume(&made.body), 2.0 * PI * 0.84, 0.01);
}
