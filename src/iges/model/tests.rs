use super::*;
use crate::iges::Directory;

fn entity(kind: i64, form: i64, p: &[f64]) -> Entity {
    Entity {
        directory: Directory::new(kind, form),
        params: p.iter().map(|x| Param::Real(*x)).collect(),
    }
}

fn volume(b: &Body) -> f64 {
    crate::cad::mass(b, 1e-3).unwrap().volume
}

/// Files another kernel wrote, and how big it says they are.
#[test]
fn files_of_another_kernel_come_as_solids() {
    let Ok(dir) = std::env::var("THREERS_IGES") else {
        eprintln!("skipped: THREERS_IGES names no directory");
        return;
    };
    let truth = std::fs::read_to_string(format!("{dir}/truth.txt")).unwrap();
    let mut bad = 0;
    for t in truth.lines() {
        let t: Vec<&str> = t.split(' ').collect();
        let (name, want, count) = (t[0], t[1].parse::<f64>().unwrap(), t[2]);
        let text = std::fs::read(format!("{dir}/{name}.igs")).unwrap();
        let m = read(&String::from_utf8_lossy(&text), 1e-3).unwrap();
        let got: f64 = m
            .bodies
            .iter()
            .filter(|b| b.solid)
            .map(|b| volume(&b.body))
            .sum();
        let faces: usize = m.bodies.iter().map(|b| b.body.faces().len()).sum();
        let fine = (got - want).abs() < 2e-3 * want && m.skipped.is_empty();
        if fine {
            continue;
        }
        bad += 1;
        eprintln!(
            "{name}: {got} of {want}, {faces} faces of {}, {:?} {:?}",
            count,
            m.skipped,
            m.bodies.iter().map(|b| b.solid).collect::<Vec<_>>()
        );
    }
    assert_eq!(bad, 0);
}

fn at(i: usize) -> Param {
    Param::Int(crate::iges::de_pointer(i))
}

fn of(entities: Vec<Entity>) -> IgesModel {
    let file = IgesFile {
        entities,
        ..Default::default()
    };
    model(&file, 1e-4)
}

/// Kept small: a ball cut flat, as a solid and as trimmed surfaces.
#[test]
fn a_cut_ball_closes_over_its_pole() {
    for text in [
        include_str!("fixtures/cap_solid.igs"),
        include_str!("fixtures/cap_faces.igs"),
    ] {
        let m = read(text, 1e-3).unwrap();
        assert_eq!((m.bodies.len(), m.skipped.len()), (1, 0), "{:?}", m.skipped);
        assert!(m.bodies[0].solid);
        assert!((volume(&m.bodies[0].body) - 10.602875).abs() < 0.01);
        assert_eq!(m.unit_mm, Some(1.0));
    }
}

#[test]
fn conics_go_where_their_equation_says() {
    // x²/4 + y² = 1, a quarter; y = x² from -1 to 2; x y = 1 from 2 to 1/2.
    let ellipse = [0.25, 0.0, 1.0, 0.0, 0.0, -1.0, 3.0, 2.0, 0.0, 0.0, 1.0];
    let parabola = [1.0, 0.0, 0.0, 0.0, -1.0, 0.0, 3.0, -1.0, 1.0, 2.0, 4.0];
    let hyperbola = [0.0, 1.0, 0.0, 0.0, 0.0, -1.0, 3.0, 2.0, 0.5, 0.5, 2.0];
    for c in [ellipse, parabola, hyperbola] {
        let m = of(vec![entity(104, 0, &c)]);
        assert!(m.skipped.is_empty(), "{:?}", m.skipped);
        let curve = &m.curves[0];
        let (a, b) = curve.domain();
        assert!(v3::dist(curve.point(a), [c[7], c[8], 3.0]) < 1e-9);
        assert!(v3::dist(curve.point(b), [c[9], c[10], 3.0]) < 1e-9);
        for k in 0..=20 {
            let p = curve.point(a + (b - a) * k as f64 / 20.0);
            let q = c[0] * p[0] * p[0] + c[1] * p[0] * p[1] + c[2] * p[1] * p[1];
            let off = q + c[3] * p[0] + c[4] * p[1] + c[5];
            assert!(off.abs() < 1e-9, "{off}");
        }
    }
}

#[test]
fn a_cubic_in_powers_is_the_same_curve() {
    // x = t, y = t³ over [0, 1] and then a straight line over [1, 3].
    let mut p = vec![3.0, 1.0, 3.0, 2.0, 0.0, 1.0, 3.0];
    p.extend([0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0]);
    p.extend([1.0, 1.0, 0.0, 0.0, 1.0, 3.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
    p.extend([0.0; 12]);
    let m = of(vec![entity(112, 0, &p)]);
    let c = &m.curves[0];
    assert!(v3::dist(c.point(0.5), [0.5, 0.125, 0.0]) < 1e-12);
    assert!(v3::dist(c.point(2.0), [2.0, 4.0, 0.0]) < 1e-12);
}

#[test]
fn a_patch_in_powers_is_the_same_surface() {
    // x = s, y = t, z = s t² over [0, 2] by [0, 1].
    let mut p = vec![3.0, 1.0, 1.0, 1.0, 0.0, 2.0, 0.0, 1.0];
    let mut c = [0.0; 48];
    c[1] = 1.0;
    c[16 + 4] = 1.0;
    c[32 + 8 + 1] = 1.0;
    p.extend(c);
    p.extend([0.0; 48 * 3]);
    let file = IgesFile {
        entities: vec![entity(114, 0, &p)],
        ..Default::default()
    };
    let r = Reader {
        file: &file,
        tolerance: 1e-4,
    };
    let s = r.skin(0, &Move::NONE, 0).unwrap().spline.unwrap();
    for (u, v) in [(0.0, 0.0), (1.3, 0.4), (2.0, 1.0)] {
        assert!(v3::dist(s.point(u, v), [u, v, u * v * v]) < 1e-12);
    }
}

#[test]
fn transformations_and_copies_put_things_in_place() {
    // A line, turned a quarter and shifted, in a subfigure put at (0, 0, 5).
    let turn = [0.0, -1.0, 0.0, 10.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];
    let mut line = entity(110, 0, &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    line.directory.transform = crate::iges::de_pointer(0);
    line.directory.status[1] = 1;
    let mut figure = entity(308, 0, &[]);
    figure.params = vec![
        Param::Int(0),
        Param::Text("leg".into()),
        Param::Int(1),
        at(1),
    ];
    let mut put = entity(408, 0, &[]);
    put.params = vec![at(2)];
    put.params.extend([0.0, 0.0, 5.0, 1.0].map(Param::Real));
    let m = of(vec![entity(124, 0, &turn), line, figure, put]);
    assert_eq!(m.curves.len(), 1, "{:?}", m.skipped);
    assert!(v3::dist(m.curves[0].point(1.0), [10.0, 1.0, 5.0]) < 1e-12);
}

#[test]
fn what_is_not_read_says_so_and_nonsense_does_not_panic() {
    let m = of(vec![
        entity(212, 0, &[1.0]),
        entity(126, 0, &[1e9, 3.0]),
        entity(100, 0, &[0.0; 7]),
        entity(144, 0, &[1.0, 1.0]),
    ]);
    assert_eq!(m.skipped.len(), 4);
    assert!(m.skipped[0].why.contains("212"));
    // One that is made of itself.
    let mut own = entity(102, 0, &[]);
    own.params = vec![Param::Int(1), at(0)];
    assert_eq!(of(vec![own]).skipped.len(), 1);
}
