use super::*;
use crate::brep::{Body, Surface};
use crate::materials::Material;
use crate::nurbs::{construct, v3, Continuity, V3};
use crate::params::Params;

/// A block with its upright edges rounded.
fn rounded() -> Part {
    let mut h = History::new(1e-3);
    let mut s = Sketch::new();
    s.polygon(&[[0.0, 0.0], [10.0, 0.0], [10.0, 8.0], [0.0, 8.0]]);
    let s = h.add("s", Feature::sketch(s, Frame::XY));
    h.add("block", Feature::extrude(s, 5.0));
    let part = h.rebuild(&Params::new()).unwrap();
    let upright = |e: &usize| {
        let v = &part.body.edges()[*e].vertices;
        let [a, b] = [v[0], v[v.len() - 1]].map(|v| part.body.vertices()[v]);
        (a[2] - b[2]).abs() > 1.0
    };
    let edges = (0..part.body.edges().len()).filter(upright);
    let edges = edges.map(|e| part.edge_ref(e).unwrap()).collect();
    h.add("round", Feature::fillet(edges, 2.0));
    h.rebuild(&Params::new()).unwrap().clone()
}

#[test]
fn splines_bend_as_the_shapes_they_are() {
    let (o, z) = ([0.5, 0.2, 0.1], [0.0, 0.0, 1.0]);
    let pairs = [
        (
            construct::torus(o, z, 5.0, 1.5),
            Surface::torus(o, z, 5.0, 1.5),
        ),
        (construct::sphere(o, 3.0), Surface::sphere(o, 3.0)),
        (
            construct::cylinder(o, z, 3.0, 4.0),
            Surface::cylinder(o, z, 3.0),
        ),
        (
            construct::cone(o, z, 2.0, 4.0),
            Surface::cone_from_rim(o, z, 2.0, 4.0).unwrap(),
        ),
    ];
    for (spline, exact) in pairs {
        for i in 1..12 {
            for j in 1..12 {
                let (u, v) = spline.param_at(f64::from(i) / 12.0, f64::from(j) / 12.0);
                let p = spline.point(u, v);
                let a = bending(&Surface::nurbs(spline.clone()), u, v).unwrap();
                let (eu, ev) = exact.invert(p).unwrap();
                let mut b = bending(&exact, eu, ev).unwrap();
                if v3::dot(a.normal, b.normal) < 0.0 {
                    let c = b.curvature;
                    b.curvature = [-c[1], -c[0]];
                    b.along.reverse();
                }
                for k in 0..2 {
                    let off = (a.curvature[k] - b.curvature[k]).abs();
                    assert!(off < 1e-9, "{} {:?} {:?}", exact.kind(), a, b);
                }
                let way = v3::add(a.along[0], v3::scale(a.along[1], 0.4));
                assert!((a.towards(way) - b.towards(way)).abs() < 1e-9);
            }
        }
    }
}

#[test]
fn draft_is_told_by_face() {
    let part = rounded();
    let pull = [0.0, 0.0, 2.0];
    let seen = inspect(&part.body, Check::Draft { pull, least: 1.0 }, 0.01).unwrap();
    assert_eq!((seen.most.0, seen.least.0), (90.0, -90.0));
    let upright = seen
        .faces
        .iter()
        .filter(|f| f[0].abs() < 1e-9 && f[1].abs() < 1e-9);
    assert_eq!(upright.count(), 8);
    let mesh = &seen.mesh;
    let n = mesh.get_attribute("position").unwrap().array.len();
    for name in ["normal", "color"] {
        assert_eq!(mesh.get_attribute(name).unwrap().array.len(), n);
    }

    // A cone from below: its side leans out all the way round.
    let cone = Body::cone([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], 3.0, 4.0);
    let seen = inspect(&cone, Check::Draft { pull, least: 5.0 }, 0.01).unwrap();
    let lean = 90.0 - (4.0f64 / 3.0).atan().to_degrees();
    let side = seen.faces.iter().find(|f| f[0] > 0.0).unwrap();
    assert!(
        side.iter().all(|a| (a - lean).abs() < 1e-9),
        "{side:?} {lean}"
    );

    let bad = |c| inspect(&part.body, c, 0.01).unwrap_err();
    bad(Check::Draft {
        pull: [0.0; 3],
        least: 1.0,
    });
    bad(Check::Draft { pull, least: 90.0 });
    bad(Check::Curvature {
        of: Bent::Mean,
        most: 0.0,
    });
}

#[test]
fn curvature_is_told_from_the_outside() {
    let part = rounded();
    let of = |of| inspect(&part.body, Check::Curvature { of, most: 0.5 }, 0.01).unwrap();
    let t = of(Bent::Tightest);
    assert!((t.most.0 - 0.5).abs() < 1e-9 && t.least.0.abs() < 1e-9);
    let g = of(Bent::Gaussian);
    assert!(g.most.0.abs() < 1e-9 && g.least.0.abs() < 1e-9);
    // From inside a hole it is hollow.
    let block = Body::cuboid([10.0; 3]);
    let drill = Body::cylinder([0.0, 0.0, -9.0], [0.0, 0.0, 1.0], 2.0, 18.0);
    let bored = block
        .boolean(&drill, crate::brep::BooleanOp::Difference, 1e-3)
        .unwrap();
    let check = Check::Curvature {
        of: Bent::Mean,
        most: 0.5,
    };
    let seen = inspect(&bored, check, 0.01).unwrap();
    assert!((seen.least.0 + 0.25).abs() < 1e-9 && seen.most.0.abs() < 1e-9);
}

#[test]
fn edges_say_how_smooth_they_are() {
    let part = rounded();
    let mut kinds = [0; 2];
    for e in 0..part.body.edges().len() {
        let j = edge_joint(&part.body, e).unwrap();
        match j.continuity(0.01, 1e-3) {
            Continuity::Position => {
                assert!((j.angle - 90.0).abs() < 1e-6);
                kinds[0] += 1;
            }
            Continuity::Tangent => {
                assert!((j.curvature - 0.5).abs() < 1e-9, "{j:?}");
                kinds[1] += 1;
            }
            Continuity::Curvature => panic!("{j:?}"),
        }
    }
    assert_eq!(kinds, [16, 8]);
    let sheet = Body::sheet(
        &construct::plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        1e-3,
    );
    assert!(edge_joint(&sheet, 0).is_none() && edge_joint(&sheet, 99).is_none());
}

#[test]
fn combs_and_stripes() {
    // Straight, it has no teeth; in a wave they change sides.
    let line = construct::line([0.0; 3], [5.0, 0.0, 0.0]);
    let c = comb(&line, 10, 100.0);
    assert!(c.most.0 < 1e-12 && c.tips().len() == 10);
    let wave: Vec<V3> = (0..60)
        .map(|i| {
            let x = f64::from(i) * 0.1;
            [x, x.sin(), 0.0]
        })
        .collect();
    let (wave, _) = construct::interpolate(&wave, false).unwrap();
    let c = comb(&wave, 200, 0.5);
    let up = c.teeth.iter().filter(|t| t[1][1] > t[0][1] + 0.1).count();
    let down = c.teeth.iter().filter(|t| t[1][1] < t[0][1] - 0.1).count();
    assert!(up > 50 && down > 50);

    let m = zebra(8);
    let t = m.matcap.clone().unwrap();
    let column: Vec<u8> = (0..t.height)
        .map(|y| t.data[((y * t.width + t.width / 2) * 4) as usize])
        .collect();
    let (dark, light) = (
        column.iter().filter(|v| **v < 60).count(),
        column.iter().filter(|v| **v > 200).count(),
    );
    assert!(dark > 100 && light > 100, "{dark} {light}");
    let _: Material = m.into();
}
