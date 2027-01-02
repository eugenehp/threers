use super::*;
use crate::brep::BooleanOp;
use crate::nurbs::construct::{cylinder, extrude, interpolate, line, loft, plane, sphere, torus};
use crate::nurbs::{blend, network, BlendOptions, Side};
use std::f64::consts::PI;

const FINE: f64 = 1e-3;

fn volume(b: &Body) -> f64 {
    let (mesh, report) = b.tessellate(FINE);
    assert!(
        report.is_closed() && report.carried_through == 0,
        "{report:?}"
    );
    let p = &mesh.get_attribute("position").unwrap().array;
    let at = |i: u32| [0, 1, 2].map(|k| f64::from(p[3 * i as usize + k]));
    let index = mesh.index.as_ref().unwrap();
    let all = index.as_chunks::<3>().0.iter();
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

#[track_caller]
fn sound(b: &Body) {
    let bad = b.defects(1e-6);
    assert!(b.is_valid_solid(1e-6), "{bad:?}");
}

fn flat(o: V3, x: V3, y: V3) -> Body {
    Body::sheet(&plane(o, x, y), FINE)
}

/// A box's six sides, facing any way.
fn sides(w: f64, d: f64, h: f64) -> Vec<Body> {
    let (x, y, z) = ([w, 0.0, 0.0], [0.0, d, 0.0], [0.0, 0.0, h]);
    vec![
        flat([0.0; 3], x, y),
        flat(z, x, y),
        flat([0.0; 3], x, z),
        flat(y, z, x),
        flat([0.0; 3], y, z),
        flat(x, y, z),
    ]
}

#[test]
fn six_sheets_make_a_box() {
    let b = sew(&sides(3.0, 2.0, 1.0), &SewOptions::within(1e-6)).unwrap();
    assert!(b.is_solid() && b.gap < 1e-12);
    let b = b.solid().unwrap();
    assert_eq!(
        (b.faces().len(), b.edges().len(), b.vertices().len()),
        (6, 12, 8)
    );
    sound(&b);
    close(volume(&b), 6.0, 1e-6);
    // One left out.
    let five = sew(&sides(3.0, 2.0, 1.0)[..5], &SewOptions::within(1e-6)).unwrap();
    assert_eq!(five.open.len(), 4);
    assert!(matches!(five.solid(), Err(SewError::Open { edges: 4, .. })));
    let capped = SewOptions::within(1e-6).capped();
    let b = sew(&sides(3.0, 2.0, 1.0)[..5], &capped)
        .unwrap()
        .solid()
        .unwrap();
    close(volume(&b), 6.0, 1e-6);
}

#[test]
fn a_long_edge_takes_several_short_ones() {
    let mut s = sides(3.0, 2.0, 1.0);
    // The top in three, whose corners come to no corner of the walls'.
    s.remove(1);
    let top = |x: f64, y: f64, w: f64, d: f64| flat([x, y, 1.0], [w, 0.0, 0.0], [0.0, d, 0.0]);
    s.extend([
        top(0.0, 0.0, 1.2, 2.0),
        top(1.2, 0.0, 1.8, 0.7),
        top(1.2, 0.7, 1.8, 1.3),
    ]);
    let b = sew(&s, &SewOptions::within(1e-6)).unwrap().solid().unwrap();
    assert_eq!(b.faces().len(), 8);
    sound(&b);
    close(volume(&b), 6.0, 1e-6);
}

#[test]
fn what_is_a_little_apart_is_joined_and_how_far_is_told() {
    let mut s = sides(3.0, 2.0, 1.0);
    s[1] = flat([0.001, 0.0, 1.002], [3.0, 0.0, 0.0], [0.0, 2.0, 0.0]);
    let b = sew(&s, &SewOptions::within(1e-2)).unwrap();
    assert!(b.is_solid() && b.gap > 1.9e-3 && b.gap < 4e-3, "{}", b.gap);
    close(volume(&b.body), 6.006, 0.01);
    let left = sew(&s, &SewOptions::within(1e-4)).unwrap();
    assert_eq!(left.open.len(), 8);
}

#[test]
fn a_pipe_with_a_freeform_bend_is_a_solid_to_cut() {
    let a = cylinder([0.0; 3], [0.0, 0.0, 1.0], 1.0, 2.0);
    let b = cylinder([1.5, 0.0, 5.0], [0.0, 0.0, 1.0], 0.6, 2.0);
    let between = blend(&a, Side::VHigh, &b, Side::VLow, &BlendOptions::default()).unwrap();
    let area = PI * 2.0 + PI * 0.36 * 2.0;
    let pieces = [&a, &between, &b].map(|s| Body::sheet(s, FINE));
    let capped = SewOptions::within(1e-6).capped();
    let solid = sew(&pieces, &capped).unwrap().solid().unwrap();
    sound(&solid);
    let whole = volume(&solid);
    // Between the two, the bend is as wide as something from 0.6 to 1.
    let bend = whole - area;
    assert!(bend > PI * 0.36 * 3.0 && bend < PI * 3.0, "{bend}");

    // The same with solids for the pipes, less the ends that meet the bend.
    let flat_end = |b: &Body, z: f64| {
        let is = |f: &usize| match b.surfaces()[b.faces()[*f].surface] {
            Surface::Plane { origin, .. } => (origin[2] - z).abs() < 1e-9,
            _ => false,
        };
        (0..b.faces().len()).find(is).unwrap()
    };
    let mut lower = Body::cylinder([0.0; 3], [0.0, 0.0, 1.0], 1.0, 2.0);
    let mut upper = Body::cylinder([1.5, 0.0, 5.0], [0.0, 0.0, 1.0], 0.6, 2.0);
    lower.refine_edges(FINE);
    upper.refine_edges(FINE);
    let lower = lower.without(&[flat_end(&lower, 2.0)]);
    let upper = upper.without(&[flat_end(&upper, 5.0)]);
    let joined = sew(
        &[lower, Body::sheet(&between, FINE), upper],
        &SewOptions::within(1e-6),
    );
    let joined = joined.unwrap().solid().unwrap();
    assert_eq!(joined.faces().len(), 5);
    sound(&joined);
    close(volume(&joined), whole, 0.02);

    // Cut across the bend, and bored along the lower pipe.
    let slab = Body::cuboid([10.0, 10.0, 2.0])
        .translated([0.0, 0.0, 3.0])
        .unwrap();
    for solid in [&solid, &joined] {
        let middle = solid.boolean(&slab, BooleanOp::Intersection, FINE).unwrap();
        let rest = solid.boolean(&slab, BooleanOp::Difference, FINE).unwrap();
        close(volume(&middle) + volume(&rest), whole, 0.03);
        assert!(volume(&middle) > 1.0);
    }
}

#[test]
fn a_dome_of_curves_with_a_flat_floor() {
    let height = |x: f64, y: f64| 1.0 - 0.3 * (x * x + y * y);
    let line = |f: &dyn Fn(f64) -> V3| {
        let p: Vec<_> = (0..17).map(|i| f(i as f64 / 8.0 - 1.0)).collect();
        interpolate(&p, false).unwrap().0
    };
    let at = [-1.0, -0.4, 0.3, 1.0];
    let us = at.map(|y| line(&|x| [x, y, height(x, y)]));
    let vs = at.map(|x| line(&|y| [x, y, height(x, y)]));
    let dome = network(&us, &vs, 1e-4).unwrap();
    // Walls straight down from its sides, by the curves themselves.
    let mut sheets = vec![Body::sheet(&dome, FINE)];
    for c in [&us[0], &us[3], &vs[0], &vs[3]] {
        let down: Vec<V3> = (0..=40)
            .map(|i| c.point(c.param_at(i as f64 / 40.0)))
            .collect();
        let (top, _) = interpolate(&down, false).unwrap();
        let floor = line_at(&down, 0.0);
        sheets.push(Body::sheet(
            &crate::nurbs::construct::ruled(&floor, &top).unwrap(),
            FINE,
        ));
    }
    let sewn = sew(&sheets, &SewOptions::within(2e-3).capped()).unwrap();
    assert!(sewn.is_solid(), "{:?}", sewn.open);
    assert_eq!(sewn.body.faces().len(), 6);
    // The whole square of 4, less 0.3 (x² + y²) over it.
    close(volume(&sewn.body), 4.0 - 0.3 * 8.0 / 3.0, 0.01);
}

fn line_at(p: &[V3], z: f64) -> NurbsCurve {
    line(
        [p[0][0], p[0][1], z],
        [p[p.len() - 1][0], p[p.len() - 1][1], z],
    )
}

#[test]
fn surfaces_that_close_on_themselves() {
    let ring = Body::sheet(&torus([0.0; 3], [0.0, 0.0, 1.0], 2.0, 0.5), FINE);
    let ball = Body::sheet(&sphere([0.0; 3], 1.0), FINE);
    for (b, v) in [(ring, 2.0 * PI * PI * 2.0 * 0.25), (ball, 4.0 / 3.0 * PI)] {
        let one = sew(&[b], &SewOptions::within(1e-6))
            .unwrap()
            .solid()
            .unwrap();
        close(volume(&one), v, 0.02 * v);
    }
    // Two seams that are a quarter apart.
    let turned = {
        let c = crate::nurbs::construct::circle(
            [0.0, 0.0, 1.0],
            [0.0, 1.0, 0.0],
            [-1.0, 0.0, 0.0],
            1.0,
        );
        extrude(&c, [0.0, 0.0, 1.0])
    };
    let lower = cylinder([0.0; 3], [0.0, 0.0, 1.0], 1.0, 1.0);
    let sheets = [lower, turned].map(|s| Body::sheet(&s, FINE));
    let b = sew(&sheets, &SewOptions::within(1e-6).capped())
        .unwrap()
        .solid()
        .unwrap();
    assert_eq!(b.faces().len(), 4);
    sound(&b);
    close(volume(&b), 2.0 * PI, 0.02);
}

#[test]
fn a_band_whose_rim_comes_in_parts() {
    // A whole round wall under one in two halves.
    let mut lower = Body::cylinder([0.0; 3], [0.0, 0.0, 1.0], 1.0, 1.0);
    lower.refine_edges(FINE);
    let top = (0..lower.faces().len()).find(|&f| {
        matches!(lower.surfaces()[lower.faces()[f].surface], Surface::Plane { origin, .. } if origin[2] > 0.5)
    });
    let lower = lower.without(&[top.unwrap()]);
    let half = |from: f64| {
        let c = crate::nurbs::construct::arc(
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            1.0,
            from,
            from + PI,
        );
        Body::sheet(&extrude(&c, [0.0, 0.0, 1.0]), FINE)
    };
    let b = sew(
        &[lower, half(0.4), half(0.4 + PI)],
        &SewOptions::within(1e-6).capped(),
    );
    let b = b.unwrap().solid().unwrap();
    assert_eq!(b.faces().len(), 5);
    sound(&b);
    close(volume(&b), 2.0 * PI, 0.02);
}

#[test]
fn half_a_ball_on_a_wall_in_parts() {
    // A round cap whose one rim meets two half walls.
    let mut ball = Body::sphere([0.0; 3], 1.0);
    ball.refine_edges(FINE);
    let below = Body::cuboid([4.0, 4.0, 2.0])
        .translated([0.0, 0.0, -1.0])
        .unwrap();
    let dome = ball.boolean(&below, BooleanOp::Difference, FINE).unwrap();
    let floor = (0..dome.faces().len())
        .find(|&f| dome.surfaces()[dome.faces()[f].surface].kind() == "plane");
    let dome = dome.without(&[floor.unwrap()]);
    let half = |from: f64| {
        let c = crate::nurbs::construct::arc(
            [0.0, 0.0, -1.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            1.0,
            from,
            from + PI,
        );
        Body::sheet(&extrude(&c, [0.0, 0.0, 1.0]), FINE)
    };
    let b = sew(
        &[dome, half(0.4), half(0.4 + PI)],
        &SewOptions::within(1e-6).capped(),
    );
    let b = b.unwrap().solid().unwrap();
    assert_eq!(b.faces().len(), 4);
    sound(&b);
    close(volume(&b), PI + 2.0 / 3.0 * PI, 0.02);
}

#[test]
fn a_hollow_faces_inwards_and_a_flat_ring_has_its_hole() {
    let mut inner = Vec::new();
    for s in sides(1.0, 1.0, 1.0) {
        inner.push(s.translated([1.0, 0.5, 0.5]).unwrap());
    }
    let mut all = sides(3.0, 2.0, 2.0);
    all.extend(inner);
    let b = sew(&all, &SewOptions::within(1e-6))
        .unwrap()
        .solid()
        .unwrap();
    close(volume(&b), 11.0, 1e-6);

    // A pipe with thickness: both ends are rings.
    let wall = |r: f64| Body::sheet(&cylinder([0.0; 3], [0.0, 0.0, 1.0], r, 3.0), FINE);
    let b = sew(&[wall(1.0), wall(0.8)], &SewOptions::within(1e-6).capped());
    let b = b.unwrap().solid().unwrap();
    assert_eq!(b.faces().len(), 4);
    close(volume(&b), 3.0 * PI * 0.36, 0.02);
}

#[test]
fn a_trimmed_lid_on_a_freeform_wall() {
    // A sheet that curves one way, with a round piece cut from it by the rim
    // of a wall that runs up to it.
    let lift = |x: f64| 2.0 + 0.2 * x * x;
    let p: Vec<V3> = (0..=20)
        .map(|i| i as f64 / 5.0 - 2.0)
        .map(|x| [x, -2.0, lift(x)])
        .collect();
    let (c, _) = interpolate(&p, false).unwrap();
    let lid = extrude(&c, [0.0, 4.0, 0.0]);
    let rim = |z: &dyn Fn(f64) -> f64| {
        let p: Vec<V3> = (0..=64)
            .map(|i| (i % 64) as f64 * PI / 32.0)
            .map(|a| [a.cos(), a.sin(), z(a.cos())])
            .collect();
        interpolate(&p, true).unwrap().0
    };
    let (top, bottom) = (rim(&lift), rim(&|_| 0.0));
    let wall = loft(&[bottom.clone(), top.clone()], 1).unwrap();
    let lid = Surface::nurbs(lid);
    let hole =
        crate::nurbs::construct::circle([5.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], 0.2);
    assert!(matches!(
        Body::trimmed_sheet(lid.clone(), &[vec![top.clone()], vec![hole]], FINE),
        Err(SewError::Off(_))
    ));
    assert!(matches!(
        Body::trimmed_sheet(
            lid.clone(),
            &[vec![line([0.0, 0.0, 2.0], [0.0, 1.0, 2.0])]],
            FINE
        ),
        Err(SewError::Outline(0))
    ));
    let lid = Body::trimmed_sheet(lid, &[vec![top]], FINE).unwrap();
    let sewn = sew(
        &[Body::sheet(&wall, FINE), lid],
        &SewOptions::within(3e-3).capped(),
    )
    .unwrap();
    assert!(sewn.is_solid(), "{:?}", sewn.open);
    // 2 + 0.2 x² over a unit circle.
    close(volume(&sewn.body), 2.0 * PI + 0.2 * PI / 4.0, 0.02);
}

#[test]
fn what_cannot_be_sewn_says_why() {
    let within = SewOptions::within(1e-6);
    assert_eq!(sew(&[], &within).unwrap_err(), SewError::Empty);
    assert_eq!(
        sew(&[], &SewOptions::within(0.0)).unwrap_err(),
        SewError::Size(0.0)
    );
    let (x, y) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    let three = [y, [0.0, -1.0, 0.0], [0.0, 0.0, 1.0]].map(|way| flat([0.0; 3], x, way));
    assert!(matches!(sew(&three, &within), Err(SewError::Crowded(_))));
    // A strip with half a twist, in pieces.
    let n = 12;
    let end = |i: usize| {
        let a = i as f64 * 2.0 * PI / n as f64;
        let (r, z) = (0.4 * (a / 2.0).cos(), 0.4 * (a / 2.0).sin());
        [-1.0, 1.0].map(|s| [(2.0 + s * r) * a.cos(), (2.0 + s * r) * a.sin(), s * z])
    };
    let strip: Vec<Body> = (0..n)
        .map(|i| {
            let ([a, b], [c, d]) = (end(i), end(i + 1));
            let s = crate::nurbs::construct::ruled(&line(a, b), &line(c, d)).unwrap();
            Body::sheet(&s, FINE)
        })
        .collect();
    assert_eq!(sew(&strip, &within).unwrap_err(), SewError::OneSided);
    assert_eq!(
        sew(&strip[..n - 1], &within).unwrap().open.len(),
        2 * (n - 1) + 2
    );
}

fn bent_pipe() -> Body {
    let a = cylinder([0.0; 3], [0.0, 0.0, 1.0], 1.0, 2.0);
    let b = cylinder([1.5, 0.0, 5.0], [0.0, 0.0, 1.0], 0.6, 2.0);
    let between = blend(&a, Side::VHigh, &b, Side::VLow, &BlendOptions::default()).unwrap();
    let pieces = [&a, &between, &b].map(|s| Body::sheet(s, FINE));
    let sewn = sew(&pieces, &SewOptions::within(1e-6).capped());
    sewn.unwrap().solid().unwrap()
}

#[cfg(feature = "step")]
#[test]
fn a_sewn_solid_goes_through_step() {
    let solid = bent_pipe();
    let (text, report) = crate::step::export(&solid, "pipe", FINE);
    assert!(report.skipped.is_empty(), "{report:?}");
    let (back, report) = crate::step::import(&text, FINE).unwrap();
    assert!(report.is_complete(), "{report:?}");
    assert_eq!(back.faces().len(), 5);
    sound(&back);
    close(volume(&back), volume(&solid), 0.02);

    // Closed both ways, with a pole, and with two.
    let cone = crate::nurbs::construct::cone([0.0; 3], [0.0, 0.0, 1.0], 1.0, 2.0);
    let ring = torus([0.0; 3], [0.0, 0.0, 1.0], 2.0, 0.5);
    let one = |s: &NurbsSurface| {
        let one = sew(&[Body::sheet(s, FINE)], &SewOptions::within(1e-6).capped());
        one.unwrap().solid().unwrap()
    };
    for s in [ring, cone, sphere([0.0; 3], 1.0)] {
        let one = one(&s);
        let (text, report) = crate::step::export(&one, "one", FINE);
        assert!(report.skipped.is_empty(), "{report:?}");
        let (back, _) = crate::step::import(&text, FINE).unwrap();
        close(volume(&back), volume(&one), 0.02);
    }
}

#[test]
fn a_sewn_solid_is_a_step_of_a_history() {
    use crate::cad::{Combine, Feature, Frame, History, Sketch};
    use crate::Params;
    let solid = bent_pipe();
    let whole = volume(&solid);
    let mut h = History::new(FINE);
    let body = Box::new(solid);
    h.add(
        "pipe",
        Feature::Solid {
            body,
            combine: Combine::Add,
        },
    );
    // A foot under it.
    let mut s = Sketch::new();
    s.polygon(&[[-2.0, -2.0], [2.0, -2.0], [2.0, 2.0], [-2.0, 2.0]]);
    let s = h.add("foot", Feature::sketch(s, Frame::XY.offset(-0.5)));
    h.add("block", Feature::extrude(s, 0.5));
    let v = volume(&h.rebuild(&Params::new()).unwrap().body);
    close(v, whole + 8.0, 0.03);
    let mut h = History::from_json(&h.to_json()).unwrap();
    // Bored from below up into the bend.
    let mut round = Sketch::new();
    let m = round.point([0.0, 0.0]);
    round.circle(m, 0.4);
    let round = h.add("round", Feature::sketch(round, Frame::XY));
    h.add("bore", Feature::cut(round, -1.0, 3.0));
    let made = h.rebuild(&Params::new()).unwrap();
    close(volume(&made.body), v - PI * 0.16 * 3.5, 0.05);
}

#[test]
fn a_subdivision_surface_is_a_solid() {
    use crate::geometries::subdivision::{Cage, SubdivisionOptions};
    let cube = Cage {
        positions: (0..8u32)
            .map(|i| [i & 1, i >> 1 & 1, i >> 2].map(|b| b as f32 * 2.0 - 1.0))
            .collect(),
        counts: vec![4; 6],
        indices: vec![
            0, 2, 3, 1, 4, 5, 7, 6, 0, 1, 5, 4, 2, 6, 7, 3, 0, 4, 6, 2, 1, 3, 7, 5,
        ],
    };
    let options = SubdivisionOptions {
        creases: vec![(0, 1), (1, 3), (3, 2), (2, 0)],
        ..Default::default()
    };
    let all = crate::nurbs::from_subdivision(&cube, &options, 1e-3).unwrap();
    let sheets: Vec<Body> = all.iter().map(|s| Body::sheet(s, 1e-3)).collect();
    let solid = sew(&sheets, &SewOptions::within(1e-3))
        .unwrap()
        .solid()
        .unwrap();
    assert_eq!(solid.faces().len(), 6);
    assert!(solid.is_valid_solid(1e-3));
}
