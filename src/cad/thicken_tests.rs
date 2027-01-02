use super::*;
use crate::brep::{sew, Body, SewOptions, Surface};
use crate::nurbs::{construct, NurbsCurve, NurbsSurface, V3};
use std::f64::consts::PI;

const TOL: f64 = 1e-3;

fn volume(b: &Body) -> f64 {
    assert!(b.is_valid_solid(TOL), "{:?}", b.defects(TOL));
    mass(b, 2e-4).unwrap().volume
}

fn close(a: f64, b: f64, by: f64) {
    assert!((a - b).abs() <= by, "{a} is not {b}");
}

/// A curve near points, with no jump in curvature.
fn smooth(p: &[V3]) -> NurbsCurve {
    let knots = crate::nurbs::uniform_clamped_knots(3, p.len());
    NurbsCurve::new(3, knots, p, None).unwrap()
}

/// A sheet over 6 by 4 with a bump in it.
fn bump() -> NurbsSurface {
    let rows: Vec<_> = (0..6)
        .map(|j| {
            let y = f64::from(j) * 0.8;
            let p: Vec<V3> = (0..=6)
                .map(|i| {
                    let x = f64::from(i);
                    let (u, v) = (x / 6.0, y / 4.0);
                    [
                        x,
                        y,
                        1.2 * (PI * u).sin().powi(2) * (PI * v).sin().powi(2) + 0.1 * x,
                    ]
                })
                .collect();
            smooth(&p)
        })
        .collect();
    construct::loft(&rows, 3).unwrap()
}

/// What a sheet thickened by `t` on one side holds: its area, and what its
/// bends add to that.
fn expected(s: &NurbsSurface, t: f64) -> f64 {
    let n = 160;
    let (u, v) = (s.domain_u(), s.domain_v());
    let (hu, hv) = ((u.1 - u.0) / f64::from(n), (v.1 - v.0) / f64::from(n));
    let surface = Surface::nurbs(s.clone());
    let mut sum = 0.0;
    for i in 0..n {
        for j in 0..n {
            let (a, b) = (
                u.0 + hu * (f64::from(i) + 0.5),
                v.0 + hv * (f64::from(j) + 0.5),
            );
            let d = s.derivatives_fixed(a, b, 1);
            let area = crate::nurbs::v3::norm(crate::nurbs::v3::cross(d[1][0], d[0][1]));
            let k = bending(&surface, a, b).unwrap();
            sum += area * hu * hv * (t + k.mean() * t * t + k.gaussian() * t * t * t / 3.0);
        }
    }
    sum
}

#[test]
fn a_free_sheet_has_the_thickness_asked_for() {
    let s = bump();
    let sheet = Body::sheet(&s, TOL);
    for (front, back) in [(0.2, 0.0), (0.0, 0.2), (0.1, 0.15)] {
        let solid = thicken(&sheet, front, back, TOL).unwrap();
        assert_eq!(solid.faces().len(), 6);
        let right = expected(&s, front) - expected(&s, -back);
        close(volume(&solid), right, 0.02);
    }
    let e = thicken(&sheet, 5.0, 0.0, TOL).unwrap_err().0;
    assert!(e.contains("radius"), "{e}");
    assert!(thicken(&sheet, 0.0, 0.0, TOL).is_err());
    assert!(thicken(&sheet, 1e-3, 0.0, TOL).is_err());
}

#[test]
fn flat_and_round_sheets_stay_exact() {
    let plate = Body::cuboid([4.0, 3.0, 2.0]);
    // A box without its lid: its walls and corners go out with it.
    let top = (0..6).find(|&f| {
        let f = &plate.faces()[f];
        let mut z = f.edges.iter().flat_map(|&e| &plate.edges()[e].vertices);
        z.all(|&v| plate.vertices()[v][2] > 0.9)
    });
    let tray = plate.without(&[top.unwrap()]);
    let out = thicken(&tray, 0.25, 0.0, TOL).unwrap();
    close(volume(&out), 4.5 * 3.5 * 2.25 - 24.0, 1e-6);
    let inside = thicken(&tray, 0.0, 0.25, TOL).unwrap();
    close(volume(&inside), 24.0 - 3.5 * 2.5 * 1.75, 1e-6);
    let planes = |b: &Body| {
        b.surfaces()
            .iter()
            .all(|s| matches!(s, Surface::Plane { .. }))
    };
    assert!(planes(&out) && planes(&inside));

    // A cup from a rod, and a pipe.
    let rod = Body::cylinder([0.0; 3], [0.0, 0.0, 1.0], 2.0, 5.0);
    let flat = |b: &Body, z: f64| {
        (0..b.faces().len())
            .find(|&f| {
                let on = |e: &usize| b.vertices()[b.edges()[*e].vertices[0]][2] == z;
                b.faces()[f].edges.iter().all(on)
            })
            .unwrap()
    };
    let (low, high) = (flat(&rod, 0.0), flat(&rod, 5.0));
    let cup = thicken(&rod.without(&[high]), 0.0, 0.5, TOL).unwrap();
    close(volume(&cup), PI * (4.0 * 5.0 - 2.25 * 4.5), 0.05);
    let pipe = thicken(&rod.without(&[low, high]), 0.5, 0.0, TOL).unwrap();
    close(volume(&pipe), PI * (6.25 - 4.0) * 5.0, 0.05);
    let e = thicken(&rod, 0.5, 0.0, TOL).unwrap_err().0;
    assert!(e.contains("closed"), "{e}");
    let e = thicken(&rod.without(&[high]), 0.0, 2.5, TOL).unwrap_err().0;
    assert!(!e.is_empty());

    // A round plate is closed by a round wall.
    let disc = thicken(
        &rod.without(&(0..3).filter(|f| *f != low).collect::<Vec<_>>()),
        0.5,
        0.0,
        TOL,
    );
    let disc = disc.unwrap();
    close(volume(&disc), PI * 4.0 * 0.5, 0.02);
    let round =
        |s: &&Surface| matches!(s, Surface::Cylinder { radius, .. } if (radius - 2.0).abs() < 1e-9);
    assert_eq!(disc.surfaces().iter().filter(round).count(), 1);
}

#[test]
fn sheets_sewn_smoothly_go_out_as_one() {
    // The bump cut in two along the middle, sewn again.
    let half = |a: f64, b: f64| {
        let rows: Vec<_> = (0..=8)
            .map(|j| {
                let y = f64::from(j) * 0.5;
                let p: Vec<V3> = (0..=16)
                    .map(|i| {
                        let x = a + (b - a) * f64::from(i) / 16.0;
                        // Level along x by the middle, on both sides of it.
                        let up = 0.4 * ((x - 3.0).abs() - 0.8).max(0.0).powi(2);
                        [x, y, up + 0.2 * (y - 2.0).powi(2)]
                    })
                    .collect();
                smooth(&p)
            })
            .collect();
        Body::sheet(&construct::loft(&rows, 3).unwrap(), TOL)
    };
    let sheet = sew(&[half(0.0, 3.0), half(3.0, 6.0)], &SewOptions::within(TOL))
        .unwrap()
        .body;
    let solid = thicken(&sheet, 0.3, 0.0, 5e-3).unwrap();
    assert_eq!(solid.faces().len(), 2 + 2 + 6);
    assert!(solid.is_valid_solid(5e-3));
}

#[test]
fn a_tube_and_a_solid_go_out() {
    let ball = Body::sphere([0.0; 3], 2.0);
    close(
        volume(&offset_body(&ball, 0.5, TOL).unwrap()),
        4.0 / 3.0 * PI * 2.5f64.powi(3),
        0.1,
    );
    let cube = offset_body(&Body::cuboid([2.0; 3]), -0.25, TOL).unwrap();
    close(volume(&cube), 1.5f64.powi(3), 1e-9);
    assert!(offset_body(&Body::cuboid([2.0; 3]), -1.5, TOL).is_err());

    // A spline tube is thickened with a round rim at both ends.
    let tube = construct::cylinder([0.0; 3], [0.0, 0.0, 1.0], 2.0, 3.0);
    let sheet = Body::sheet(&tube, TOL);
    let pipe = thicken(&sheet, 0.5, 0.0, TOL)
        .or_else(|_| thicken(&sheet, 0.0, 0.5, TOL))
        .unwrap();
    let v = volume(&pipe);
    let (out, inside) = (PI * 2.25 * 3.0, PI * 1.75 * 3.0);
    assert!((v - out).abs() < 0.05 || (v - inside).abs() < 0.05, "{v}");

    // Past itself: the arms of a hairpin meet.
    let p: Vec<V3> = (0..=24)
        .map(|i| {
            let t = PI * f64::from(i) / 24.0;
            [3.0 * t.sin(), -0.6 * t.cos() * (1.0 + 0.6 * t.sin()), 0.0]
        })
        .collect();
    let pin = smooth(&p);
    let sheet = Body::sheet(&construct::extrude(&pin, [0.0, 0.0, 1.0]), TOL);
    let both = [
        thicken(&sheet, 0.7, 0.0, TOL),
        thicken(&sheet, 0.0, 0.7, TOL),
    ];
    assert_eq!(both.iter().filter(|b| b.is_err()).count(), 1);
}
