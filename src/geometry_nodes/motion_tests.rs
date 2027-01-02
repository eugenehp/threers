//! Spline Wrap, Jiggle, Collision and Wind; the effectors that need time or
//! another geometry; the Tracer.

use super::geometry::{Column, Geometry, Instances};
use super::mograph::{DelayMode, DELAY_VELOCITY};
use super::{nodes, Axis, Change, Field, NodeTree, Socket};
use crate::math::{Matrix4, Vector3};

fn v(x: f32, y: f32, z: f32) -> Vector3 {
    Vector3::new(x, y, z)
}

fn places(g: &Geometry) -> Vec<Vector3> {
    if let Some(i) = &g.instances {
        return i
            .transforms
            .iter()
            .map(|m| v(m.elements[12], m.elements[13], m.elements[14]))
            .collect();
    }
    super::sample::all_positions(g)
}

fn one() -> Field {
    Field::from(1.0)
}

/// `n` clones of nothing, a unit apart along x.
fn clones(n: usize) -> Geometry {
    let transforms: Vec<Matrix4> = (0..n)
        .map(|i| Matrix4::translation(v(i as f32, 0.0, 0.0)))
        .collect();
    Geometry::from_instances(Instances {
        references: vec![std::sync::Arc::new(Geometry::default())],
        reference_index: vec![0; n].into(),
        transforms: transforms.into(),
        ..Default::default()
    })
}

#[test]
fn spline_wrap_lays_an_axis_along_a_curve() {
    // A unit line on x, on a straight curve four long up z: stretched four
    // times, with what was off the axis as far off the curve.
    let line = nodes::mesh_line(5, v(0.0, 0.25, 0.0), v(0.25, 0.0, 0.0));
    let rail = nodes::curve_line(v(2.0, 0.0, 0.0), v(2.0, 0.0, 4.0));
    let out = places(&nodes::spline_wrap(&line, &rail, Axis::X, 0.0, 1.0, &one()));
    for (i, p) in out.iter().enumerate() {
        assert!((p.z - i as f32).abs() < 1e-4, "{p:?}");
        // The line is its own middle across the axis, so it is on the curve.
        assert!((p.x - 2.0).abs() < 1e-4 && p.y.abs() < 1e-4, "{p:?}");
    }
    // A grid keeps its width across the curve.
    let strip = nodes::mesh_grid(1.0, 0.4, 9, 3);
    let wrapped = places(&nodes::spline_wrap(
        &strip,
        &rail,
        Axis::X,
        0.0,
        1.0,
        &one(),
    ));
    let far = wrapped
        .iter()
        .map(|p| ((p.x - 2.0).powi(2) + p.y * p.y).sqrt())
        .fold(0.0, f32::max);
    assert!((far - 0.2).abs() < 1e-4, "{far}");

    // Round a circle: every point of the axis is on it, evenly.
    let ring = nodes::curve_circle(128, 3.0);
    let line = nodes::mesh_line(9, Vector3::ZERO, v(0.125, 0.0, 0.0));
    let round = places(&nodes::spline_wrap(&line, &ring, Axis::X, 0.0, 1.0, &one()));
    for p in &round {
        assert!((p.length() - 3.0).abs() < 0.01, "{p:?}");
    }
    // The whole length: the last point is back on the first.
    assert!(round[0].distance_to(round[8]) < 0.01);
    let step = round[0].distance_to(round[1]);
    for w in round.windows(2) {
        assert!((w[0].distance_to(w[1]) - step).abs() < 0.01);
    }
    // Half the length with an offset: from a quarter to three quarters.
    let half = places(&nodes::spline_wrap(
        &line,
        &ring,
        Axis::X,
        0.25,
        0.5,
        &one(),
    ));
    assert!((half[0].distance_to(half[8]) - 6.0).abs() < 0.02);
    // No factor, no change; no curve, no change.
    let none = nodes::spline_wrap(&line, &ring, Axis::X, 0.0, 1.0, &Field::from(0.0));
    assert_eq!(places(&none), places(&line));
    let lost = nodes::spline_wrap(&line, &Geometry::default(), Axis::X, 0.0, 1.0, &one());
    assert_eq!(places(&lost), places(&line));
}

#[test]
fn jiggle_lags_overshoots_and_settles() {
    let at = |x: f32| nodes::mesh_line(3, v(x, 0.0, 0.0), v(0.0, 1.0, 0.0));
    // The first frame is at rest where it is.
    let mut state = nodes::jiggle(&at(0.0), &Geometry::default(), 80.0, 2.0, 0.02, &one());
    assert_eq!(places(&state), places(&at(0.0)));
    // The shape jumps a unit: the points follow, pass it, and come to rest.
    let (mut first, mut most) = (0.0, 0.0f32);
    for step in 0..600 {
        state = nodes::jiggle(&at(1.0), &state, 80.0, 2.0, 0.02, &one());
        let x = places(&state)[1].x;
        if step == 0 {
            first = x;
        }
        most = most.max(x);
    }
    assert!(first > 0.0 && first < 0.5, "{first}");
    assert!(most > 1.2, "{most}");
    for p in places(&state) {
        assert!((p.x - 1.0).abs() < 1e-3, "{p:?}");
    }
    let speed = state
        .mesh
        .as_ref()
        .unwrap()
        .point_attributes
        .get("jiggle_velocity");
    assert!(matches!(speed, Some(Column::Vector(s)) if s.len() == 3));
    // Heavily damped, it never passes.
    let mut slow = nodes::jiggle(&at(0.0), &Geometry::default(), 80.0, 40.0, 0.02, &one());
    let mut most = 0.0f32;
    for _ in 0..600 {
        slow = nodes::jiggle(&at(1.0), &slow, 80.0, 40.0, 0.02, &one());
        most = most.max(places(&slow)[1].x);
    }
    assert!(most <= 1.0 + 1e-4 && most > 0.99, "{most}");
    // A factor of nothing holds the points in their places.
    let held = nodes::jiggle(&at(1.0), &at(0.0), 80.0, 2.0, 0.02, &Field::from(0.0));
    assert_eq!(places(&held), places(&at(1.0)));
    // A long frame is as steady as short ones.
    let long = nodes::jiggle(&at(1.0), &at(0.0), 4000.0, 1.0, 1.0, &one());
    assert!(places(&long)
        .iter()
        .all(|p| p.x.is_finite() && p.x.abs() < 3.0));
}

#[test]
fn collision_moves_what_is_inside_out() {
    let cube = nodes::mesh_cube(v(2.0, 2.0, 2.0));
    let line = nodes::mesh_line(41, v(-2.0, 0.3, 0.2), v(0.1, 0.0, 0.0));
    let before = places(&line);
    let after = places(&nodes::collision(&line, &cube, 0.0, &one()));
    let out = |p: &Vector3| p.x.abs().max(p.y.abs()).max(p.z.abs());
    for (a, b) in before.iter().zip(&after) {
        if out(a) >= 1.0 {
            assert!(a.distance_to(*b) < 1e-5);
        } else {
            assert!((out(b) - 1.0).abs() < 1e-4, "{a:?} to {b:?}");
            // To the nearest face: the top, or a side where that is nearer.
            let side = 1.0 - a.x.abs() < 0.7;
            assert_eq!((b.y - 1.0).abs() < 1e-4, !side, "{a:?} to {b:?}");
        }
    }
    // With a gap, nothing is nearer than it.
    let apart = places(&nodes::collision(&line, &cube, 0.25, &one()));
    for (a, b) in before.iter().zip(&apart) {
        if out(a) < 1.0 {
            assert!((out(b) - 1.25).abs() < 1e-4, "{a:?} to {b:?}");
        }
        assert!(out(b) > 1.25 - 1e-4);
    }
    let none = nodes::collision(&line, &Geometry::default(), 0.0, &one());
    assert_eq!(places(&none), before);
    // A collider wound inside out does the same, to points on it too.
    let inside_out = nodes::flip_faces(&cube, &one());
    let on = nodes::mesh_line(5, v(-0.4, 1.0, 0.1), v(0.2, 0.0, 0.0));
    for collider in [&cube, &inside_out] {
        let same = places(&nodes::collision(&line, collider, 0.25, &one()));
        for (a, b) in apart.iter().zip(&same) {
            assert!(a.distance_to(*b) < 1e-5, "{a:?} and {b:?}");
        }
        for p in places(&nodes::collision(&on, collider, 0.25, &one())) {
            assert!((p.y - 1.25).abs() < 1e-4, "{p:?}");
        }
    }
}

#[test]
fn wind_ripples_a_flag_from_its_pole() {
    let flag = nodes::mesh_grid(2.0, 1.0, 21, 5);
    let before = places(&flag);
    let blow = |time: f32, turbulence: f32| {
        places(&nodes::wind(
            &flag,
            v(0.0, 0.0, 1.0),
            Axis::X,
            0.2,
            0.5,
            1.0,
            time,
            turbulence,
            true,
            &one(),
        ))
    };
    let now = blow(0.3, 0.0);
    let mut most = 0.0f32;
    for (a, b) in before.iter().zip(&now) {
        // Only along the wind's way, and not at the pole.
        assert!((a.x - b.x).abs() < 1e-6 && (a.y - b.y).abs() < 1e-6);
        let grow = (a.x + 1.0) / 2.0;
        assert!((b.z - a.z).abs() <= 0.2 * grow + 1e-5);
        most = most.max((b.z - a.z).abs());
    }
    assert!(most > 0.1);
    // A wave comes round again after one of its periods, and not before.
    let (later, same) = (blow(0.8, 0.0), blow(1.3, 0.0));
    assert!(now
        .iter()
        .zip(&later)
        .any(|(a, b)| (a.z - b.z).abs() > 0.05));
    assert!(now.iter().zip(&same).all(|(a, b)| (a.z - b.z).abs() < 1e-3));
    // Turbulence differs across the flag.
    let rough = blow(0.3, 1.0);
    assert!(rough
        .iter()
        .zip(&now)
        .any(|(a, b)| (a.z - b.z).abs() > 0.02));
}

#[test]
fn effectors_of_time_and_of_other_geometry() {
    let c = clones(4);
    let step = Change {
        position: v(0.0, 1.5, 0.0),
        ..Default::default()
    };
    let later = places(&nodes::time_effector(&c, &step, 2.0, &one()));
    assert!(later.iter().all(|p| (p.y - 3.0).abs() < 1e-5));

    let source = nodes::mesh_line(2, v(0.0, 5.0, 0.0), v(0.0, 0.0, 1.0));
    let all = places(&nodes::inheritance_effector(&c, &source, &one()));
    assert_eq!(all[0], v(0.0, 5.0, 0.0));
    assert_eq!(all[1], v(0.0, 5.0, 1.0));
    assert_eq!(all[2], v(0.0, 5.0, 0.0));
    let half = places(&nodes::inheritance_effector(&c, &source, &Field::from(0.5)));
    assert!(half[3].distance_to(v(1.5, 2.5, 0.5)) < 1e-5);
    // Turn and size come too.
    let turned = clones(1);
    let mut big = clones(1);
    big.instances.as_mut().unwrap().transforms = vec![Matrix4::scale(v(2.0, 3.0, 4.0))].into();
    let took = nodes::inheritance_effector(&turned, &big, &one());
    let (_, _, s) = took.instances.unwrap().transforms[0].decompose();
    assert!(s.distance_to(v(2.0, 3.0, 4.0)) < 1e-5);
}

#[test]
fn a_tone_is_loud_in_its_band_and_moves_its_clones() {
    // 64 turns in 1024 samples: bin 64 of 512, the sixth of nine bands
    // (each twice the pitch of the last).
    let tone: Vec<f32> = (0..1024)
        .map(|i| (std::f32::consts::TAU * 64.0 * i as f32 / 1024.0).sin())
        .collect();
    let bands = nodes::spectrum(&tone, 9);
    assert_eq!(bands.len(), 9);
    let loud = bands.iter().cloned().fold(0.0, f32::max);
    assert!((loud - 1.0).abs() < 0.05, "{bands:?}");
    assert_eq!(bands.iter().position(|b| *b == loud), Some(6));
    for (i, b) in bands.iter().enumerate() {
        assert!(i.abs_diff(6) <= 1 || *b < 0.01, "{bands:?}");
    }
    assert!(nodes::spectrum(&[0.0; 512], 4).iter().all(|b| *b == 0.0));

    let up = Change {
        position: v(0.0, 2.0, 0.0),
        ..Default::default()
    };
    let moved = places(&nodes::sound_effector(
        &clones(5),
        &up,
        &[0.0, 1.0, 0.0],
        &one(),
    ));
    let heights: Vec<f32> = moved.iter().map(|p| p.y).collect();
    assert_eq!(heights, vec![0.0, 1.0, 2.0, 1.0, 0.0]);
    // As points for a tree, they say the same.
    let points = nodes::spectrum_points(&[0.0, 1.0, 0.0]);
    let src = r#"{"nodes": [
        {"id": "s", "type": "SoundEffector", "inputs": {"Instances": {"group": "Clones"}, "Spectrum": {"group": "Spectrum"}, "Position": [0, 2, 0]}}
    ], "outputs": [{"name": "Instances", "node": "s"}]}"#;
    let tree = NodeTree::from_json(src).unwrap();
    let mut inputs = std::collections::BTreeMap::new();
    inputs.insert("Clones".to_string(), Socket::Geometry(Box::new(clones(5))));
    inputs.insert("Spectrum".to_string(), Socket::Geometry(Box::new(points)));
    let out = tree.evaluate_group(&inputs).unwrap();
    let Socket::Geometry(g) = &out[0].1 else {
        panic!("no geometry");
    };
    let heights: Vec<f32> = places(g).iter().map(|p| p.y).collect();
    assert_eq!(heights, vec![0.0, 1.0, 2.0, 1.0, 0.0]);
}

#[test]
fn delayed_clones_catch_up() {
    let (from, to) = (clones(3), {
        let mut g = clones(3);
        for m in g.instances.as_mut().unwrap().transforms.iter_mut() {
            m.elements[13] = 1.0;
        }
        g
    });
    // Half the gap in `amount` seconds.
    let half = nodes::delay_effector(&to, &from, DelayMode::Blend, 0.5, 0.5, &one());
    assert!(places(&half).iter().all(|p| (p.y - 0.5).abs() < 1e-5));
    let quarter = nodes::delay_effector(&to, &half, DelayMode::Blend, 0.5, 0.5, &one());
    assert!(places(&quarter).iter().all(|p| (p.y - 0.75).abs() < 1e-5));
    // Two frames of half the time come to the same.
    let a = nodes::delay_effector(&to, &from, DelayMode::Blend, 0.5, 0.25, &one());
    let b = nodes::delay_effector(&to, &a, DelayMode::Blend, 0.5, 0.25, &one());
    assert!(places(&b).iter().all(|p| (p.y - 0.5).abs() < 1e-4));
    // No strength, no lag; no fitting state, no lag.
    let now = nodes::delay_effector(&to, &from, DelayMode::Blend, 0.5, 0.1, &Field::from(0.0));
    assert_eq!(places(&now), places(&to));
    let fresh = nodes::delay_effector(&to, &clones(2), DelayMode::Blend, 0.5, 0.1, &one());
    assert_eq!(places(&fresh), places(&to));

    // A spring passes its place and comes back to it.
    let mut state = from.clone();
    let mut most = 0.0f32;
    for _ in 0..400 {
        state = nodes::delay_effector(&to, &state, DelayMode::Spring, 0.5, 0.02, &one());
        most = most.max(places(&state)[0].y);
    }
    assert!(most > 1.1, "{most}");
    assert!(places(&state).iter().all(|p| (p.y - 1.0).abs() < 1e-3));
    let speeds = state
        .instances
        .as_ref()
        .unwrap()
        .attributes
        .get(DELAY_VELOCITY);
    assert!(matches!(speeds, Some(Column::Vector(s)) if s.len() == 3));
}

#[test]
fn the_tracer_draws_where_things_have_been() {
    let at = |t: f32| nodes::mesh_line(2, v(t, 0.0, 0.0), v(0.0, 1.0, 0.0));
    let mut trail = Geometry::default();
    for step in 0..5 {
        trail = nodes::tracer(&at(step as f32), &trail, 3);
        let c = trail.curves.as_ref().unwrap();
        assert_eq!(c.curves_len(), 2);
        assert_eq!(c.points(0).len(), (step + 1).min(3));
    }
    let c = trail.curves.as_ref().unwrap();
    let first: Vec<f32> = c.positions[c.points(0)].iter().map(|p| p.x).collect();
    assert_eq!(first, vec![2.0, 3.0, 4.0]);
    assert_eq!(c.positions[c.points(1)][2], v(4.0, 1.0, 0.0));
    // Clones are traced by their places; another count starts again.
    let again = nodes::tracer(&clones(3), &trail, 3);
    let c = again.curves.as_ref().unwrap();
    assert_eq!((c.curves_len(), c.positions.len()), (3, 3));
}

#[test]
fn a_simulation_zone_keeps_their_state() {
    // Clones that step a unit up x every frame, a tracer behind them and a
    // delay between: the delayed clones are behind the stepping ones.
    let src = r#"{
  "groups": {"Follow": {"nodes": [
    {"id": "dot", "type": "MeshLine", "inputs": {"Count": 1}},
    {"id": "row", "type": "Cloner", "inputs": {"Mode": "Linear", "Clones": {"node": "dot"}, "Count": 3, "Offset": [0, 1, 0]}},
    {"id": "go", "type": "TimeEffector", "inputs": {"Instances": {"node": "row"}, "Position": [1, 0, 0], "Time": {"group": "Frame"}}},
    {"id": "lag", "type": "DelayEffector", "inputs": {"Instances": {"node": "go"}, "Previous": {"group": "Geometry"}, "Amount": 0.1, "Delta Time": {"group": "Delta Time"}}},
    {"id": "path", "type": "Tracer", "inputs": {"Geometry": {"node": "lag"}, "Previous": {"group": "Trail"}, "Length": 4}}
  ], "outputs": [{"name": "Geometry", "node": "lag"}, {"name": "Trail", "node": "path"}]}},
  "nodes": [
    {"id": "sim", "type": "Simulation", "inputs": {"Body": "Follow"}},
    {"id": "both", "type": "JoinGeometry", "inputs": {"Geometry": [{"node": "sim"}, {"node": "sim", "socket": "Trail"}]}}
  ],
  "output": {"node": "both"}
}"#;
    let mut sim = NodeTree::from_json(src).unwrap().simulator();
    let mut last = Geometry::default();
    for _ in 0..6 {
        last = sim.step(0.1).unwrap();
    }
    let inst = last.instances.as_ref().unwrap();
    assert_eq!(inst.len(), 3);
    let x = inst.transforms[0].elements[12];
    let frame = sim.frame() as f32;
    assert!(x > frame - 2.5 && x < frame - 0.5, "{x} at frame {frame}");
    let c = last.curves.as_ref().unwrap();
    assert_eq!((c.curves_len(), c.points(0).len()), (3, 4));
    // The trail ends where the clones are.
    assert!((c.positions[c.points(0)][3].x - x).abs() < 1e-5);
}
