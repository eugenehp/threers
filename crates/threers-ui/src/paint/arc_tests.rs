use super::*;
use std::f32::consts::{FRAC_PI_2, PI, TAU};

#[test]
fn svg_arcs_are_read_as_circles() {
    // A quarter, clockwise from the top to the right.
    let a = ArcShape::from_svg("M50 10 A40 40 0 0 1 90 50").unwrap();
    assert!(
        (a.cx - 50.0).abs() < 1e-3
            && (a.cy - 50.0).abs() < 1e-3
            && (a.radius - 40.0).abs() < 1e-3,
        "{a:?}"
    );
    assert!(
        a.start.abs() < 1e-4 && (a.sweep - FRAC_PI_2).abs() < 1e-4,
        "{a:?}"
    );
    // The long way round, and anticlockwise.
    let long = ArcShape::from_svg("M50 10 A40 40 0 1 1 10 50").unwrap();
    assert!((long.sweep - 1.5 * PI).abs() < 1e-4, "{long:?}");
    let back = ArcShape::from_svg("M50 10 A40 40 0 0 0 10 50").unwrap();
    assert!((back.sweep + FRAC_PI_2).abs() < 1e-4, "{back:?}");
    // Two halves round one circle: the whole ring.
    let ring = ArcShape::from_svg(
        "M50.000 10.000 A40 40 0 0 1 50.000 90.000 A40 40 0 0 1 50.000 10.000",
    )
    .unwrap();
    assert!((ring.sweep - TAU).abs() < 1e-3);
    // Not an arc: lines, ellipses, a second circle.
    for d in [
        "M0 0 L10 10",
        "M50 10 A40 20 0 0 1 90 50",
        "M50 10 A40 40 0 0 1 90 50 A10 10 0 0 1 80 60",
        "M50 10 A40 40 0 0 1 90 50 L0 0",
        "",
    ] {
        assert_eq!(ArcShape::from_svg(d), None, "{d}");
    }
}

#[test]
fn the_distance_field_has_round_ends_and_a_gap() {
    // The dial: three quarters from bottom left, clockwise.
    let a = ArcShape {
        cx: 0.0,
        cy: 0.0,
        radius: 40.0,
        start: -0.75 * PI,
        sweep: 1.5 * PI,
    };
    let w = 10.0;
    // On the ring, top: inside by half the width.
    assert!((a.distance(w, 0.0, -40.0) + 5.0).abs() < 1e-3);
    // Its edges.
    assert!(a.distance(w, 0.0, -45.0).abs() < 1e-3 && a.distance(w, 0.0, -35.0).abs() < 1e-3);
    // The gap at the bottom: far from it.
    assert!(a.distance(w, 0.0, 40.0) > 20.0);
    // Round ends: just past the start, along the ring, at most half the width out.
    let (ex, ey) = (40.0 * (-0.75 * PI).sin(), -40.0 * (-0.75 * PI).cos());
    assert!(
        (a.distance(w, ex, ey) + 5.0).abs() < 1e-3,
        "the end's centre"
    );
    // A ring: the same everywhere round.
    let ring = ArcShape { sweep: TAU, ..a };
    assert!((ring.distance(w, 0.0, 40.0) + 5.0).abs() < 1e-3);
    // Anticlockwise draws the same as its clockwise twin.
    let twin = ArcShape {
        start: 0.75 * PI,
        sweep: -1.5 * PI,
        ..a
    };
    for (x, y) in [(0.0, -40.0), (30.0, 30.0), (-30.0, 30.0), (5.0, 41.0)] {
        assert!(
            (twin.distance(w, x, y) - a.distance(w, x, y)).abs() < 1e-3,
            "({x}, {y})"
        );
    }
}

#[test]
fn circle_paths_are_painted_as_discs_and_rings() {
    let mut ui = crate::Ui::new();
    let root = ui.root();
    let st = || crate::style! { width: 40px; height: 40px; };
    ui.add_path(
        root,
        st(),
        vec![circle_path(20.0, 20.0, 10.0)],
        [0.0, 0.0, 40.0, 40.0],
        None,
        true,
    );
    ui.add_path(
        root,
        st(),
        vec![circle_path(20.0, 20.0, 15.0)],
        [0.0, 0.0, 40.0, 40.0],
        Some(2.0),
        false,
    );
    ui.layout(200.0, 200.0, &mut crate::FixedWidthText(7.0));
    let mut scene = crate::scene::Scene::default();
    ui.paint(&mut scene.recorder());
    let discs = scene
        .items
        .iter()
        .filter(
            |i| matches!(i, crate::scene::Item::Rect { rx, .. } if (*rx - 10.0).abs() < 1e-3),
        )
        .count();
    let rings: Vec<_> = scene
        .items
        .iter()
        .filter_map(|i| match i {
            crate::scene::Item::Arc { arc, width, .. } => Some((arc.radius, arc.sweep, *width)),
            _ => None,
        })
        .collect();
    assert_eq!(discs, 1);
    assert_eq!(rings, vec![(15.0, std::f32::consts::TAU, 2.0)]);
    assert!(
        !scene
            .items
            .iter()
            .any(|i| matches!(i, crate::scene::Item::Path { .. })),
        "no path left to cut up"
    );
}

#[test]
fn a_gauge_dial_is_painted_as_arcs() {
    use crate::charts::{gauge, GaugeKind};
    let mut ui = crate::Ui::new();
    let root = ui.root();
    let mut g = gauge(&mut ui, root, "Level", 0.0..=100.0, GaugeKind::Circular);
    ui.set_reduce_motion(true);
    g.set(&mut ui, 50.0);
    ui.layout(400.0, 300.0, &mut crate::FixedWidthText(7.0));
    let mut scene = crate::scene::Scene::default();
    ui.paint(&mut scene.recorder());
    let arcs: Vec<_> = scene
        .items
        .iter()
        .filter_map(|i| match i {
            crate::scene::Item::Arc { arc, width, .. } => Some((*arc, *width)),
            _ => None,
        })
        .collect();
    // The track's edge, its middle and the fill, 96 px across: radius 40
    // of 100, 9.6 wide, the middle a pixel in from each side.
    assert_eq!(
        arcs.len(),
        3,
        "{:?}",
        scene
            .items
            .iter()
            .filter(|i| matches!(i, crate::scene::Item::Path { .. }))
            .count()
    );
    assert!(
        (arcs[0].0.radius - 38.4).abs() < 0.01 && (arcs[0].1 - 9.6).abs() < 0.01,
        "{arcs:?}"
    );
    assert!(
        (arcs[1].0.radius - 38.4).abs() < 0.01 && (arcs[1].1 - 7.6).abs() < 0.01,
        "{arcs:?}"
    );
    assert!(
        (arcs[2].0.sweep - 0.75 * PI).abs() < 1e-3,
        "half of three quarters: {arcs:?}"
    );
}
