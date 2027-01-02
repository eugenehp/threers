use super::*;
use crate::cameras::{Camera, OrthographicCamera, PerspectiveCamera};
use crate::core::{Mesh, Object3D};
use crate::geometries::{BoxGeometry, TorusGeometry};
use crate::materials::{BasicMaterial, Material};
use crate::math::{Color, Matrix4, Vector3};
use crate::Scene;

const SIZE: (u32, u32) = (800, 600);

fn near(a: [f64; 3], b: [f64; 3], within: f64) {
    let d = (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f64>().sqrt();
    assert!(d <= within, "{a:?} is not {b:?}");
}

fn camera() -> PerspectiveCamera {
    let mut c = PerspectiveCamera::new(45.0, 800.0 / 600.0, 0.1, 100.0);
    c.position = Vector3::new(4.0, 3.0, 6.0);
    c.look_at(Vector3::ZERO);
    c
}

/// Where a point is on the screen.
fn at(c: &dyn Camera, p: [f32; 3]) -> (f32, f32) {
    let s = c
        .world_to_screen(Vector3::new(p[0], p[1], p[2]), SIZE.0, SIZE.1)
        .unwrap();
    (s.x, s.y)
}

fn boxed() -> SnapSet {
    let mut s = SnapSet::new();
    s.add_mesh(&BoxGeometry::new(2.0, 2.0, 2.0), &Matrix4::identity(), 0.3);
    s
}

#[test]
fn a_pointer_finds_corners_middles_edges_and_faces() {
    let (s, c, o) = (boxed(), camera(), SnapOptions::default());
    let pick = |p: [f32; 3], off: (f32, f32)| {
        let q = at(&c, p);
        s.pick(&c, SIZE, (q.0 + off.0, q.1 + off.1), &o)
    };
    let v = pick([1.0, 1.0, 1.0], (3.0, -4.0)).unwrap();
    assert_eq!(v.kind, SnapKind::Vertex);
    near(v.point, [1.0; 3], 1e-9);
    let m = pick([1.0, 0.0, 1.0], (4.0, 0.0)).unwrap();
    assert_eq!(m.kind, SnapKind::Midpoint);
    near(m.point, [1.0, 0.0, 1.0], 1e-9);
    // Along an edge the point is where the pointer is, perspective and all.
    let e = pick([1.0, 0.5, 1.0], (0.0, 0.0)).unwrap();
    assert_eq!(e.kind, SnapKind::Edge);
    near(e.point, [1.0, 0.5, 1.0], 1e-4);
    let f = pick([0.3, 0.4, 1.0], (0.0, 0.0)).unwrap();
    assert_eq!(f.kind, SnapKind::Face);
    near(f.point, [0.3, 0.4, 1.0], 1e-4);
    near(f.normal.unwrap(), [0.0, 0.0, 1.0], 1e-9);
    assert!(s.pick(&c, SIZE, (5.0, 5.0), &o).is_none());
    assert!(s.pick(&c, (0, 0), (5.0, 5.0), &o).is_none());
}

#[test]
fn what_is_behind_is_not_picked_unless_asked() {
    let (s, c) = (boxed(), camera());
    // The far corner, hidden by the box.
    let q = at(&c, [-1.0, -1.0, -1.0]);
    let seen = s.pick(&c, SIZE, q, &SnapOptions::default()).unwrap();
    assert_eq!(seen.kind, SnapKind::Face);
    let through = SnapOptions {
        through: true,
        ..Default::default()
    };
    let hidden = s.pick(&c, SIZE, q, &through).unwrap();
    assert_eq!(hidden.kind, SnapKind::Vertex);
    near(hidden.point, [-1.0; 3], 1e-9);
}

#[test]
fn empty_space_offers_axes_then_the_grid() {
    let mut c = OrthographicCamera::new(-8.0, 8.0, 6.0, -6.0, 0.1, 50.0);
    c.position = Vector3::new(0.0, 0.0, 20.0);
    c.look_at(Vector3::ZERO);
    let s = SnapSet::new();
    let o = SnapOptions {
        from: Some([1.0, 1.0, 0.0]),
        grid: Some(([[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], 0.5)),
        ..Default::default()
    };
    let q = at(&c, [5.3, 1.05, 0.0]);
    let a = s.pick(&c, SIZE, q, &o).unwrap();
    assert_eq!(a.kind, SnapKind::Axis(0));
    near(a.point, [5.3, 1.0, 0.0], 0.02);
    let g = s.pick(&c, SIZE, at(&c, [3.2, 4.1, 0.0]), &o).unwrap();
    assert_eq!(g.kind, SnapKind::Grid);
    near(g.point, [3.0, 4.0, 0.0], 1e-6);
}

#[test]
fn two_clicks_measure() {
    let (s, c, o) = (boxed(), camera(), SnapOptions::default());
    let pick = |p| s.pick(&c, SIZE, at(&c, p), &o).unwrap();
    let mut t = MeasureTool::new();
    assert!(t.shown().is_none());
    assert!(t.clicked(pick([1.0, 1.0, 1.0])).is_none());
    assert_eq!(t.from(), Some([1.0; 3]));
    t.moved(Some(pick([1.0, -1.0, 1.0])));
    assert_eq!(t.shown().unwrap().text(&DimensionStyle::default()), "2");
    let r = t.clicked(pick([-1.0, 1.0, 1.0])).unwrap();
    assert_eq!((r.distance, r.delta), (2.0, [-2.0, 0.0, 0.0]));
    assert!(t.from().is_none());
    assert!(t.clicked(pick([1.0, 1.0, 1.0])).is_none());
    assert!(t.result().is_none());
}

#[test]
fn dimensions_say_and_draw_what_they_measure() {
    let mut style = DimensionStyle {
        unit: (25.4, "mm".into()),
        ..Default::default()
    };
    let a = Dimension::Along {
        from: [0.0, 0.0, 0.0],
        to: [3.0, 4.0, 0.0],
        along: [-2.0, 0.0, 0.0],
        offset: [0.0, 5.0, 0.0],
    };
    assert_eq!(a.text(&style), "76.2 mm");
    let d = a.draw(&style);
    near(d.at, [1.5, 9.0, 0.0], 1e-12);
    // Two lines out and the one between; two heads of two triangles.
    assert_eq!((d.lines.len(), d.arrows.len()), (3, 4));
    near(d.lines[2][0], [0.0, 9.0, 0.0], 1e-12);
    near(d.lines[2][1], [3.0, 9.0, 0.0], 1e-12);
    style = DimensionStyle {
        trim: false,
        ..Default::default()
    };
    let angle = Dimension::Angle {
        corner: [1.0, 0.0, 0.0],
        from: [2.0, 0.0, 0.0],
        to: [1.0, 0.0, 5.0],
        radius: 1.0,
    };
    assert_eq!(angle.text(&style), "90.00°");
    for l in &angle.draw(&style).lines {
        for p in l {
            assert!(p[1].abs() < 1e-12 && p[2] >= -1e-12);
        }
    }
    let r = |radius| Dimension::Diameter {
        center: [0.0; 3],
        radius,
        towards: [0.0, 1.0, 0.0],
    };
    assert_eq!(r(1.25).text(&DimensionStyle::default()), "⌀2.5");
    // Nothing breaks where there is nothing to measure.
    let zero = Dimension::Linear {
        from: [1.0; 3],
        to: [1.0; 3],
        offset: [0.0; 3],
    };
    assert_eq!(zero.draw(&DimensionStyle::default()).text, "0");
    let o = d.object(Color::WHITE, false);
    let g = match o.kind {
        crate::core::ObjectKind::LineSegments(l) => l.geometry,
        _ => panic!(),
    };
    assert_eq!(g.positions().unwrap().count(), 2 * (3 + 4 * 9));
}

#[test]
fn a_cut_is_filled_and_measured() {
    let id = Matrix4::identity();
    let b = BoxGeometry::new(2.0, 3.0, 4.0);
    for (o, n, area) in [
        ([0.0, 0.0, 0.5], [0.0, 0.0, 1.0], 6.0),
        ([0.0, 0.0, 0.5], [0.0, 0.0, -3.0], 6.0),
        ([0.9, 0.0, 0.0], [1.0, 0.0, 0.0], 12.0),
        ([0.0; 3], [1.0, 0.0, 1.0], 6.0 * 2f64.sqrt()),
        ([0.0, 0.0, 9.0], [0.0, 0.0, 1.0], 0.0),
        ([0.0; 3], [0.0; 3], 0.0),
    ] {
        let c = cut(&b, &id, o, n);
        assert!((c.area - area).abs() < 1e-5, "{} {area}", c.area);
        assert_eq!(c.outlines.len(), (area > 0.0) as usize);
        let cap: f64 = c
            .cap
            .iter()
            .map(|t| {
                let e = |k: usize| [0, 1, 2].map(|i| t[k][i] - t[0][i]);
                let (a, b) = (e(1), e(2));
                let x = [
                    a[1] * b[2] - a[2] * b[1],
                    a[2] * b[0] - a[0] * b[2],
                    a[0] * b[1] - a[1] * b[0],
                ];
                // Facing what was cut away.
                assert!((0..3).map(|i| x[i] * n[i]).sum::<f64>() < 0.0);
                x.iter().map(|c| c * c).sum::<f64>().sqrt() / 2.0
            })
            .sum();
        assert!((cap - area).abs() < 1e-5);
    }
    // Through its own corners and along its own faces.
    for z in [-2.0, 2.0] {
        for n in [1.0, -1.0] {
            let c = cut(&b, &id, [0.0, 0.0, z], [0.0, 0.0, n]);
            assert!(c.area.abs() < 1e-5 || (c.area - 6.0).abs() < 1e-5);
        }
    }
    // A ring cut flat has a hole, cut upright two disks.
    let t = TorusGeometry::new(3.0, 1.0, 48, 96, std::f32::consts::TAU);
    let flat = cut(&t, &id, [0.0, 0.0, 0.01], [0.0, 0.0, 1.0]);
    assert_eq!(flat.outlines.len(), 2);
    assert!((flat.area / (12.0 * std::f64::consts::PI) - 1.0).abs() < 0.01);
    let up = cut(&t, &id, [0.0; 3], [0.02, 1.0, 0.0]);
    assert_eq!(up.outlines.len(), 2);
    assert!((up.area / (2.0 * std::f64::consts::PI) - 1.0).abs() < 0.01);
}

#[test]
fn hatching_stays_inside_the_cut() {
    let id = Matrix4::identity();
    let t = TorusGeometry::new(3.0, 1.0, 48, 96, std::f32::consts::TAU);
    let c = cut(&t, &id, [0.0, 0.0, 0.01], [0.0, 0.0, -1.0]);
    let h = c.hatch(0.1, 0.7);
    // Lines a spacing apart cover the area between them.
    let length: f64 = h
        .iter()
        .map(|l| {
            (0..3)
                .map(|k| (l[0][k] - l[1][k]).powi(2))
                .sum::<f64>()
                .sqrt()
        })
        .sum();
    assert!((length * 0.1 / c.area - 1.0).abs() < 0.01);
    for l in &h {
        let m = [0, 1, 2].map(|k| (l[0][k] + l[1][k]) / 2.0);
        assert!(m[0].hypot(m[1]) > 1.9 && (m[2] - 0.01).abs() < 1e-6);
    }
    assert!(c.hatch(0.0, 0.0).is_empty() && Cut::default().hatch(1.0, 0.0).is_empty());
}

#[test]
fn a_section_follows_its_part_and_goes_away() {
    let mut scene = Scene::new();
    let m = || Material::Basic(BasicMaterial::new(Color::WHITE));
    let part = scene.add(Object3D::mesh(Mesh::new(
        BoxGeometry::new(2.0, 2.0, 2.0),
        m(),
    )));
    let count = |s: &Scene| {
        let mut n = 0;
        s.arena.traverse(s.root, &mut |_, _| n += 1);
        n
    };
    let before = count(&scene);
    let mut s = SectionView::new(&[part], m());
    assert!((s.set(&mut scene, [0.0; 3], [0.0, 0.0, -1.0]) - 4.0).abs() < 1e-6);
    scene.arena.get_mut(part).unwrap().scale.x = 2.0;
    assert!((s.set(&mut scene, [0.0; 3], [0.0, 0.0, -1.0]) - 8.0).abs() < 1e-6);
    assert_eq!(count(&scene), before + 1);
    let plane = scene.arena.get(part).unwrap().clip_plane.unwrap();
    assert!(plane.normal.z < 0.0);
    s.clear(&mut scene);
    assert_eq!(count(&scene), before);
    assert!(scene.arena.get(part).unwrap().clip_plane.is_none());
}

#[cfg(feature = "brep-kernel")]
#[test]
fn a_solid_is_picked_and_measured_by_its_own_parts() {
    use super::build_tests::{circle, rect};
    use crate::brep::BooleanOp;
    use std::f64::consts::PI;
    let tol = 1e-4;
    let plate = extrude(&rect(-3.0, -2.0, 3.0, 2.0), &Frame::XY, 0.0, 1.0, 0.0, tol).unwrap();
    let hole = extrude(&circle([1.0, 0.0], 0.5), &Frame::XY, -1.0, 2.0, 0.0, tol).unwrap();
    let b = plate
        .body
        .boolean(&hole.body, BooleanOp::Difference, tol)
        .unwrap();
    let mut s = SnapSet::new();
    s.add_body(&b, tol);
    let mut c = PerspectiveCamera::new(45.0, 800.0 / 600.0, 0.1, 100.0);
    c.position = Vector3::new(1.0, -4.0, 9.0);
    c.look_at(Vector3::ZERO);
    let hit = s
        .pick(&c, SIZE, at(&c, [1.0, 0.0, 1.0]), &SnapOptions::default())
        .unwrap();
    assert_eq!(hit.kind, SnapKind::Center);
    near(hit.point, [1.0, 0.0, 1.0], 1e-6);
    let size = edge_size(&b, hit.edge.unwrap(), tol).unwrap();
    assert!((size.length - PI).abs() < 1e-9);
    assert!((size.circle.unwrap().2 - 0.5).abs() < 1e-9);
    let top = s
        .pick(&c, SIZE, at(&c, [-1.0, 0.5, 1.0]), &SnapOptions::default())
        .unwrap();
    assert_eq!(top.kind, SnapKind::Face);
    let f = top.face.unwrap();
    assert!((face_area(&b, f, tol).unwrap() - (24.0 - PI / 4.0)).abs() < 1e-2);
    let m = mass(&b, tol).unwrap();
    let v = 24.0 - PI / 4.0;
    assert!((m.volume - v).abs() < 1e-2);
    near(m.center, [-PI / 4.0 / v, 0.0, 0.5], 1e-3);
    let apart = |a: usize| (0..b.faces().len()).filter_map(move |g| faces_apart(&b, a, g));
    let all: Vec<Apart> = apart(f).collect();
    assert!(all.contains(&Apart::Parallel(1.0)));
    let square = |a: &Apart| matches!(a, Apart::Angle(x) if (x - PI / 2.0).abs() < 1e-9);
    assert_eq!(all.iter().filter(|a| square(a)).count(), 4);
}
