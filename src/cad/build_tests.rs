use super::*;
use crate::brep::{Body, BooleanOp, Surface};
use crate::params::Params;
use std::f64::consts::PI;

const TOL: f64 = 1e-4;

/// A solid's volume from its triangles, once it is seen to be closed.
#[track_caller]
pub(super) fn volume(body: &Body) -> f64 {
    assert!(body.is_valid_solid(TOL), "{:?}", body.defects(TOL));
    let (mesh, report) = body.tessellate(TOL);
    assert!(
        report.is_closed() && report.carried_through == 0,
        "{report:?}"
    );
    let pos = &mesh.get_attribute("position").unwrap().array;
    let idx = mesh.index.as_ref().unwrap();
    let v = |i: u32| [0, 1, 2].map(|k| pos[i as usize * 3 + k] as f64);
    idx.as_chunks::<3>()
        .0
        .iter()
        .map(|t| {
            let (a, b, c) = (v(t[0]), v(t[1]), v(t[2]));
            (a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0])
                + a[2] * (b[0] * c[1] - b[1] * c[0]))
                / 6.0
        })
        .sum()
}

#[track_caller]
pub(super) fn solid(body: &Body, expected: f64) {
    let got = volume(body);
    // What the triangles leave out, a few times the tolerance over a ball.
    assert!(
        (got - expected).abs() <= expected * 2e-3,
        "volume {got}, expected {expected}"
    );
}

fn kinds(body: &Body) -> Vec<&'static str> {
    let mut k: Vec<_> = body
        .faces()
        .iter()
        .map(|f| body.surfaces()[f.surface].kind())
        .collect();
    k.sort();
    k
}

pub(super) fn circle(c: [f64; 2], r: f64) -> Profile {
    let mut s = Sketch::new();
    let c = s.point(c);
    s.circle(c, r);
    s.profiles().unwrap().remove(0)
}

pub(super) fn polygon(p: &[[f64; 2]]) -> Profile {
    let mut s = Sketch::new();
    s.polygon(p);
    s.profiles().unwrap().remove(0)
}

pub(super) fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Profile {
    polygon(&[[x0, y0], [x1, y0], [x1, y1], [x0, y1]])
}

/// A slot of half-width 1 and centres 4 apart, with a round hole.
fn slot() -> Profile {
    let mut s = Sketch::new();
    let c = [[0.0, 0.0], [4.0, 0.0]].map(|p| s.point(p));
    let p = [[0.0, -1.0], [4.0, -1.0], [4.0, 1.0], [0.0, 1.0]].map(|p| s.point(p));
    s.line(p[0], p[1]);
    s.arc(c[1], p[1], p[2]);
    s.line(p[2], p[3]);
    s.arc(c[0], p[3], p[0]);
    s.circle(c[0], 0.5);
    s.solve(&Params::new()).unwrap();
    s.profiles().unwrap().remove(0)
}

/// A half disk, its corners sharp.
fn half_disk(r: f64) -> Profile {
    let mut s = Sketch::new();
    let c = s.point([0.0, 0.0]);
    let (a, b) = (s.point([r, 0.0]), s.point([-r, 0.0]));
    s.arc(c, a, b);
    s.line(b, a);
    s.profiles().unwrap().remove(0)
}

#[test]
fn an_extrusion_has_true_cylinders() {
    let b = extrude(&slot(), &Frame::XY, 0.0, 3.0, 0.0, TOL).unwrap();
    let area = PI + 8.0 - 0.25 * PI;
    solid(&b.body, area * 3.0);
    let k = kinds(&b.body);
    assert_eq!(k.iter().filter(|k| **k == "cylinder").count(), 3, "{k:?}");
    assert_eq!(b.faces.len(), b.body.faces().len());
    assert_eq!(
        (b.faces[0], b.faces[1]),
        (FaceSource::Start, FaceSource::End)
    );
    // On another plane, both ways from it, and downwards.
    for (from, to) in [(-1.0, 2.0), (0.0, -3.0)] {
        for f in [Frame::XZ, Frame::YZ, Frame::XY.offset(7.0)] {
            solid(
                &extrude(&slot(), &f, from, to, 0.0, TOL).unwrap().body,
                area * 3.0,
            );
        }
    }
}

#[test]
fn a_draft_leans_planes_and_makes_cones() {
    let a = 10f64.to_radians();
    let b = extrude(&rect(-2.0, -1.0, 2.0, 1.0), &Frame::XY, 0.0, 2.0, a, TOL).unwrap();
    let d = 2.0 * a.tan();
    let area = |k: f64| (4.0 - 2.0 * k) * (2.0 - 2.0 * k);
    solid(&b.body, (area(0.0) + 4.0 * area(d / 2.0) + area(d)) / 3.0);
    // Holes widen as the outside narrows, and rounds stay smooth.
    let b = extrude(&slot(), &Frame::XY, 0.0, 1.0, a, TOL).unwrap();
    let d = a.tan();
    let area = |k: f64| PI * (1.0 - k).powi(2) + 8.0 * (1.0 - k) - PI * (0.5 + k).powi(2);
    solid(&b.body, (area(0.0) + 4.0 * area(d / 2.0) + area(d)) / 6.0);
    assert_eq!(kinds(&b.body).iter().filter(|k| **k == "cone").count(), 3);
    // A sharp corner between a flat and a round is a curve. The segment's
    // area at a chord `h` from the centre of a circle of radius `r`:
    let b = extrude(&half_disk(2.0), &Frame::XY, 0.0, 1.0, a, TOL).unwrap();
    let cap = |k: f64| {
        let (r, h) = (2.0 - k, k);
        r * r * (h / r).acos() - h * (r * r - h * h).sqrt()
    };
    let n = 200;
    let exact: f64 = (0..n)
        .map(|i| cap(a.tan() * (i as f64 + 0.5) / n as f64) / n as f64)
        .sum();
    solid(&b.body, exact);
    // Too much of it closes the shape.
    assert!(extrude(&rect(0.0, 0.0, 4.0, 1.0), &Frame::XY, 0.0, 4.0, a, TOL).is_err());
    assert!(extrude(&slot(), &Frame::XY, 0.0, 4.0, a, TOL).is_err());
}

#[test]
fn a_whole_turn_makes_every_round_surface() {
    let turn = |p: &Profile| revolve(p, &Frame::XY, [0.0, 0.0], [0.0, 1.0], TAU, TOL);
    const TAU: f64 = 2.0 * PI;
    // Off the axis: a ring. On it: a disk, whose axis side makes no face.
    let b = turn(&rect(1.0, 0.0, 2.0, 1.0)).unwrap();
    solid(&b.body, 3.0 * PI);
    assert_eq!(b.body.faces().len(), 4);
    let b = turn(&rect(0.0, 0.0, 2.0, 1.0)).unwrap();
    solid(&b.body, 4.0 * PI);
    assert_eq!(b.body.faces().len(), 3);
    // On the other side of the axis, and turned backwards.
    solid(&turn(&rect(-2.0, 0.0, -1.0, 1.0)).unwrap().body, 3.0 * PI);
    let back = revolve(
        &rect(1.0, 0.0, 2.0, 1.0),
        &Frame::XY,
        [0.0; 2],
        [0.0, 1.0],
        -TAU,
        TOL,
    );
    solid(&back.unwrap().body, 3.0 * PI);
    // A cone up to its tip.
    let b = turn(&polygon(&[[0.0, 0.0], [1.0, 0.0], [0.0, 2.0]])).unwrap();
    solid(&b.body, 2.0 * PI / 3.0);
    assert_eq!(kinds(&b.body), ["cone", "plane"]);
    // A doughnut from a circle, and a ball from half of one.
    solid(&turn(&circle([3.0, 0.0], 1.0)).unwrap().body, 6.0 * PI * PI);
    let ball = revolve(&half_disk(1.5), &Frame::XY, [0.0; 2], [1.0, 0.0], TAU, TOL).unwrap();
    solid(&ball.body, 4.0 / 3.0 * PI * 1.5f64.powi(3));
    assert_eq!(kinds(&ball.body), ["sphere"]);
    assert!(turn(&rect(-1.0, 0.0, 1.0, 1.0)).is_err());
}

#[test]
fn a_part_turn_is_closed_by_flat_ends() {
    let part =
        |p: &Profile, a: f64| revolve(p, &Frame::XY, [0.0, 0.0], [0.0, 1.0], a, TOL).unwrap();
    for a in [0.3, PI / 2.0, PI, 5.0, -2.0] {
        let share = a.abs() / (2.0 * PI);
        solid(&part(&rect(1.0, 0.0, 2.0, 1.0), a).body, 3.0 * PI * share);
        solid(
            &part(&circle([3.0, 0.0], 1.0), a).body,
            6.0 * PI * PI * share,
        );
        // Touching the axis: a wedge of a disk, of a cone and of a ball.
        solid(&part(&rect(0.0, 0.0, 2.0, 1.0), a).body, 4.0 * PI * share);
        let cone = polygon(&[[0.0, 0.0], [1.0, 0.0], [0.0, 2.0]]);
        solid(&part(&cone, a).body, 2.0 * PI / 3.0 * share);
        let ball = revolve(&half_disk(1.5), &Frame::XY, [0.0; 2], [1.0, 0.0], a, TOL).unwrap();
        solid(&ball.body, 4.0 / 3.0 * PI * 1.5f64.powi(3) * share);
    }
}

#[test]
fn a_sweep_follows_straights_and_bends() {
    let points = [
        [0.0, 0.0, 0.0],
        [5.0, 0.0, 0.0],
        [5.0, 5.0, 0.0],
        [5.0, 5.0, 6.0],
    ];
    let path = Path::bent(&points, 1.5).unwrap();
    assert_eq!(path.pieces().len(), 5);
    let length = 16.0 - 4.0 * 1.5 + 2.0 * 1.5 * PI / 2.0;
    let tube = {
        let mut s = Sketch::new();
        let c = s.point([0.0, 0.0]);
        s.circle(c, 0.5);
        s.circle(c, 0.3);
        s.profiles().unwrap().remove(0)
    };
    let b = sweep(&tube, &path, [0.0, 0.0, 1.0], TOL).unwrap();
    // Pappus: a profile centred on the path sweeps area times length.
    solid(&b.body, PI * (0.25 - 0.09) * length);
    let k = kinds(&b.body);
    assert_eq!(k.iter().filter(|k| **k == "torus").count(), 4, "{k:?}");
    let bar = rect(-0.4, -0.2, 0.4, 0.2);
    solid(
        &sweep(&bar, &path, [0.0, 0.0, 1.0], TOL).unwrap().body,
        0.32 * length,
    );
    // A bend tighter than the profile is thick.
    assert!(sweep(&circle([0.0; 2], 2.0), &path, [0.0, 0.0, 1.0], TOL).is_err());
    assert!(Path::bent(&points, 3.0).is_err());
    assert!(Path::bent(&points, 0.0).is_err());
    assert!(Path::bent(&points[..1], 1.0).is_err());
}

#[test]
fn a_sweep_that_runs_into_itself_is_refused() {
    let back = Path::bent(
        &[
            [0.0; 3],
            [6.0, 0.0, 0.0],
            [6.0, 3.0, 0.0],
            [3.0, 3.0, 0.0],
            [3.0, -4.0, 0.0],
        ],
        1.0,
    )
    .unwrap();
    assert!(sweep(&circle([0.0; 2], 0.5), &back, [0.0, 0.0, 1.0], TOL).is_err());
}

#[test]
fn a_loft_joins_unlike_sections() {
    let square = |r: f64| rect(-r, -r, r, r);
    // A frustum of a pyramid has flat sides and an exact volume.
    let b = loft(
        &[
            (square(2.0), Frame::XY),
            (square(1.0), Frame::XY.offset(3.0)),
        ],
        false,
        1e-3,
    )
    .unwrap();
    solid(&b.body, 3.0 / 3.0 * (16.0 + 4.0 + 8.0));
    assert_eq!(kinds(&b.body), ["plane"; 6]);
    // Circle to circle: a cone's frustum.
    let b = loft(
        &[
            (circle([0.0; 2], 2.0), Frame::XY),
            (circle([0.0; 2], 1.0), Frame::XY.offset(3.0)),
        ],
        false,
        1e-3,
    )
    .unwrap();
    solid(&b.body, PI * 7.0);
    // Square to circle: between them the section is their mean, by share.
    let b = loft(
        &[
            (square(1.0), Frame::XY),
            (circle([0.0; 2], 1.0), Frame::XY.offset(2.0)),
        ],
        false,
        1e-3,
    )
    .unwrap();
    let v = volume(&b.body);
    assert!(v > 2.0 * PI && v < 8.0, "{v}");
}

#[test]
fn a_smooth_loft_goes_through_every_section() {
    let at = |r: f64, z: f64| (circle([0.0; 2], r), Frame::XY.offset(z));
    let sections = [at(1.0, 0.0), at(1.6, 1.0), at(1.2, 2.5), at(0.8, 3.0)];
    let b = loft(&sections, true, 1e-3).unwrap();
    volume(&b.body);
    assert_eq!(b.body.faces().len(), 4);
    for (r, z) in [(1.6, 1.0), (1.2, 2.5)] {
        let on = b.body.surfaces().iter().map(|s| s.distance([0.0, r, z]));
        assert!(on.fold(f64::MAX, f64::min) < 1e-9);
    }
    // Straight from each to the next instead.
    let b = loft(&sections, false, 1e-3).unwrap();
    let frustum = |a: f64, b: f64, h: f64| PI * h * (a * a + a * b + b * b) / 3.0;
    solid(
        &b.body,
        frustum(1.0, 1.6, 1.0) + frustum(1.6, 1.2, 1.5) + frustum(1.2, 0.8, 0.5),
    );
}

#[test]
fn built_solids_take_booleans_and_fillets() {
    let plate = extrude(&rect(-3.0, -3.0, 3.0, 3.0), &Frame::XY, 0.0, 1.0, 0.0, TOL).unwrap();
    let hole = extrude(&circle([0.5, 0.0], 1.0), &Frame::XY, -1.0, 2.0, 0.0, TOL).unwrap();
    let cut = plate
        .body
        .boolean(&hole.body, BooleanOp::Difference, TOL)
        .unwrap();
    solid(&cut, 36.0 - PI);
    let rim = (0..cut.edges().len())
        .find(|&e| {
            let e = &cut.edges()[e];
            e.closed && cut.vertices()[e.vertices[0]][2] > 0.5
        })
        .unwrap();
    let done = cut.fillet(&[rim], 0.25, TOL).unwrap();
    assert!(done
        .surfaces()
        .iter()
        .any(|s| matches!(s, Surface::Torus { .. })));
    volume(&done);
}
