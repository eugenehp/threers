//! Blend spaces: weights against their defining properties and brute force.

mod common;
use common::*;
use std::f32::consts::TAU;
use std::sync::Arc;
use threers_animgraph::*;
use threers_math::{convex_hull, Rng, Vector2, Vector3};

#[test]
fn one_d_weights_average_back_to_the_value() {
    let thresholds = [-1.0f32, 0.0, 0.5, 2.0, 7.0];
    let mut rng = Rng::new(11);
    for _ in 0..1000 {
        let v = rng.range(-3.0, 9.0);
        let (a, b, t) = blend_1d(&thresholds, v);
        assert!((0.0..=1.0).contains(&t));
        assert!(b == a || b == a + 1);
        let back = thresholds[a] * (1.0 - t) + thresholds[b] * t;
        assert!((back - v.clamp(-1.0, 7.0)).abs() < 1e-5, "{v} gave {back}");
    }
    // On a threshold: that sample alone.
    for (i, &th) in thresholds.iter().enumerate() {
        let (a, b, t) = blend_1d(&thresholds, th);
        assert!((a == i && t == 0.0) || (b == i && t == 1.0));
    }
    assert_eq!(blend_1d(&[3.0], 10.0), (0, 0, 0.0));
    assert_eq!(blend_1d(&thresholds, f32::NAN).0, 0);
}

/// The nearest point to p of a convex polygon given by its corners in
/// order, found edge by edge; p itself when it is inside.
fn nearest_on_hull(hull: &[Vector2], p: Vector2) -> Vector2 {
    let n = hull.len();
    let mut side = 0.0f32;
    let mut inside = true;
    let mut best = (f32::INFINITY, p);
    for i in 0..n {
        let (a, b) = (hull[i], hull[(i + 1) % n]);
        let cross = (b - a).cross(p - a);
        if cross != 0.0 {
            if side != 0.0 && cross.signum() != side {
                inside = false;
            }
            side = cross.signum();
        }
        let u = ((p - a).dot(b - a) / (b - a).length_sq()).clamp(0.0, 1.0);
        let q = a + (b - a) * u;
        if q.distance_to(p) < best.0 {
            best = (q.distance_to(p), q);
        }
    }
    if inside {
        p
    } else {
        best.1
    }
}

#[test]
fn two_d_weights_are_barycentric_and_clamp_to_the_hull() {
    let mut rng = Rng::new(12);
    for _ in 0..40 {
        let n = 3 + rng.below(12);
        let points: Vec<Vector2> = (0..n)
            .map(|_| Vector2::new(rng.range(-1.0, 1.0), rng.range(-1.0, 1.0)))
            .collect();
        let space = BlendSpace2D::new(&points).unwrap();
        let hull: Vec<Vector2> = convex_hull(&points)
            .iter()
            .map(|&i| points[i as usize])
            .collect();
        assert!(hull.len() >= 3);

        for _ in 0..200 {
            // Twice the spread of the samples: about three in four are outside.
            let p = Vector2::new(rng.range(-2.0, 2.0), rng.range(-2.0, 2.0));
            let w = space.weights(p);
            let mut sum = 0.0;
            let mut back = Vector2::ZERO;
            for (i, weight) in w {
                assert!(weight >= 0.0, "negative weight {weight}");
                assert!(i < n);
                sum += weight;
                back = back + points[i] * weight;
            }
            assert!((sum - 1.0).abs() < 1e-6, "weights sum to {sum}");
            // The point the weights stand for is in the hull, and no point
            // of the hull is nearer to the one asked for. (Compared by
            // distance and not by position: seen from far away, the points
            // of the hull within rounding of the nearest are many.)
            let expected = nearest_on_hull(&hull, p);
            assert!(
                nearest_on_hull(&hull, back).distance_to(back) < 1e-5,
                "{back:?} is outside"
            );
            assert!(
                back.distance_to(p) <= expected.distance_to(p) + 1e-5,
                "{p:?}: weights give {back:?}, nearest point of the hull is {expected:?}"
            );
            if expected == p {
                assert!(back.distance_to(p) < 1e-5);
            }
        }
        // At a sample: that sample, exactly and alone.
        for (i, &p) in points.iter().enumerate() {
            let w = space.weights(p);
            let on: Vec<_> = w.iter().filter(|(_, weight)| *weight != 0.0).collect();
            assert_eq!(on, vec![&(i, 1.0)], "at sample {i}");
        }
    }
}

#[test]
fn degenerate_sample_sets() {
    // One sample: always it.
    let one = BlendSpace2D::new(&[Vector2::new(2.0, 3.0)]).unwrap();
    assert_eq!(one.weights(Vector2::new(-5.0, 9.0))[0], (0, 1.0));
    // Samples on a line, out of order: blended along the line, clamped at
    // its ends, and from off the line by the nearest point on it.
    let line = [
        Vector2::new(2.0, 2.0),
        Vector2::new(0.0, 0.0),
        Vector2::new(1.0, 1.0),
    ];
    let space = BlendSpace2D::new(&line).unwrap();
    assert!(space.triangles().is_empty());
    let back = |p: Vector2| {
        space
            .weights(p)
            .iter()
            .fold(Vector2::ZERO, |acc, &(i, w)| acc + line[i] * w)
    };
    assert!(back(Vector2::new(0.5, 0.5)).distance_to(Vector2::new(0.5, 0.5)) < 1e-6);
    assert!(back(Vector2::new(2.0, 1.0)).distance_to(Vector2::new(1.5, 1.5)) < 1e-6);
    assert!(back(Vector2::new(9.0, 9.0)).distance_to(Vector2::new(2.0, 2.0)) < 1e-6);
    assert!(back(Vector2::new(-1.0, 0.0)).distance_to(Vector2::new(0.0, 0.0)) < 1e-6);
    // A point that is not a point: the first sample, not a panic.
    assert_eq!(space.weights(Vector2::new(f32::NAN, 0.0))[0], (0, 1.0));

    assert_eq!(BlendSpace2D::new(&[]).unwrap_err(), AnimError::Empty);
    assert_eq!(
        BlendSpace2D::new(&[Vector2::ZERO, Vector2::ONE, Vector2::ZERO]).unwrap_err(),
        AnimError::DuplicateSample {
            first: 0,
            second: 2
        }
    );
    assert!(BlendSpace2D::new(&[Vector2::new(f32::INFINITY, 0.0)]).is_err());
}

#[test]
fn two_d_node_reproduces_a_sample_exactly_at_its_point() {
    let mut rng = Rng::new(13);
    let joints = 5;
    let skeleton = Arc::new(Skeleton::flat(joints));
    let mut params = Params::new();
    let px = params.add_float("x", 0.0).unwrap();
    let py = params.add_float("y", 0.0).unwrap();
    let points = [
        Vector2::new(0.0, 0.0),
        Vector2::new(0.0, 1.0),
        Vector2::new(1.0, 0.0),
        Vector2::new(0.0, -1.0),
        Vector2::new(-1.0, 0.0),
        Vector2::new(0.7, 0.8),
    ];
    let poses: Vec<Vec<Transform>> = points
        .iter()
        .map(|_| random_pose(&mut rng, joints))
        .collect();
    let mut tree = BlendTree::new(skeleton);
    let mut samples = Vec::new();
    for (p, pose) in points.iter().zip(&poses) {
        samples.push((*p, tree.clip(still(pose.clone(), 1.0)).unwrap()));
    }
    tree.blend_2d(px, py, &samples).unwrap();
    for (p, pose) in points.iter().zip(&poses) {
        params.set_float(px, p.x).unwrap();
        params.set_float(py, p.y).unwrap();
        assert_eq!(tree.evaluate(&params, 0.0, true), &pose[..]);
    }
    // Between samples the translation is the barycentric mix: the weights
    // are linear in the point, so along the segment from the centre sample
    // to the sample at (1, 0) the pose is the straight mix of the two.
    params.set_float(px, 0.25).unwrap();
    params.set_float(py, 0.0).unwrap();
    let out = tree.evaluate(&params, 0.0, true).to_vec();
    for j in 0..joints {
        let expected = poses[0][j].translation.lerp(poses[2][j].translation, 0.25);
        assert!(close(out[j].translation, expected, 1e-5));
        assert!(unit_length(out[j].rotation));
    }
    // Far outside: the nearest sample on the hull.
    params.set_float(px, -50.0).unwrap();
    assert_eq!(tree.evaluate(&params, 0.0, true), &poses[4][..]);
}

/// A foot that is on the ground for the first half of every lap and lifts
/// in a sine arc for the second, at whatever length the lap has.
fn stride(duration: f32, height: f32) -> Arc<dyn ClipSource> {
    fn_clip(1, duration, move |_, phase| {
        let lift = if phase < 0.5 {
            0.0
        } else {
            height * (TAU * (phase - 0.5)).sin().abs()
        };
        Transform::from_translation(Vector3::new(0.0, lift, 0.0))
    })
}

#[test]
fn one_d_blend_keeps_clips_of_different_lengths_in_step() {
    let skeleton = Arc::new(Skeleton::flat(1));
    for blend in [0.0f32, 0.3, 0.5, 0.9, 1.0] {
        let mut params = Params::new();
        let speed = params.add_float("speed", blend * 3.0 + 1.0).unwrap();
        let mut tree = BlendTree::new(skeleton.clone());
        // A 1.0 s walk at speed 1 and a 0.6 s run at speed 4.
        let walk = tree.clip(stride(1.0, 0.1)).unwrap();
        let run = tree.clip(stride(0.6, 0.3)).unwrap();
        tree.add_event(walk, 0.5, 1).unwrap(); // toe-off, half way round each
        tree.add_event(run, 0.3, 2).unwrap();
        tree.blend_1d(speed, &[(1.0, walk), (4.0, run)]).unwrap();
        // A lap of the blend lasts the blend of the two laps.
        let lap = 1.0 * (1.0 - blend) + 0.6 * blend;
        assert!((tree.duration(&params) - lap).abs() < 1e-6);

        let mut animator = single_state(skeleton.clone(), params, tree);
        let mut events = EventBuffer::new(8);
        let dt = 1.0 / 240.0f32;
        let mut time = 0.0f64;
        let mut toe_offs = 0;
        for _ in 0..2000 {
            events.clear();
            animator.update(dt, &mut events).unwrap();
            time += dt as f64;
            let phase = (time / lap as f64).fract() as f32;
            let y = animator.pose().joints()[0].translation.y;
            // Both feet are down for the same half of the lap, so the blend
            // is down for it too; were the clips out of step, one would be
            // in the air while the other was down and the blend would float.
            let height = 0.1 * (1.0 - blend) + 0.3 * blend;
            let expected = if phase < 0.5 {
                0.0
            } else {
                height * (TAU * (phase - 0.5)).sin().abs()
            };
            assert!(
                (y - expected).abs() < 2e-3,
                "blend {blend} t {time}: {y} vs {expected}"
            );
            // Both clips lift off in the very same update.
            let ids: Vec<u32> = events.events().iter().map(|e| e.id).collect();
            let expected_ids: &[u32] = match blend {
                0.0 => &[1],
                1.0 => &[2],
                _ => &[1, 2],
            };
            if !ids.is_empty() {
                assert_eq!(ids, expected_ids);
                toe_offs += 1;
            }
        }
        // One toe-off per lap: at half a lap, a lap and a half, and so on.
        let expected = (time / lap as f64 + 0.5).floor() as i32;
        assert_eq!(toe_offs, expected, "blend {blend}");
        let _ = speed;
    }
}

#[test]
fn blend_space_nodes_check_their_inputs() {
    let skeleton = Arc::new(Skeleton::flat(1));
    let mut params = Params::new();
    let speed = params.add_float("speed", 0.0).unwrap();
    let flag = params.add_bool("flag", false).unwrap();
    let mut tree = BlendTree::new(skeleton);
    let a = tree.clip(still_x(0.0, 1.0)).unwrap();
    let b = tree.clip(still_x(1.0, 1.0)).unwrap();
    assert_eq!(
        tree.blend_1d(speed, &[(1.0, a), (1.0, b)]).unwrap_err(),
        AnimError::ThresholdOrder { index: 1 }
    );
    assert_eq!(tree.blend_1d(speed, &[]).unwrap_err(), AnimError::Empty);
    // A bool is not a number to blend by: caught when checked against the
    // parameters.
    tree.blend_1d(flag, &[(0.0, a), (1.0, b)]).unwrap();
    assert_eq!(
        tree.check_params(&params).unwrap_err(),
        AnimError::ParamType {
            id: flag,
            expected: ParamKind::Float,
            found: ParamKind::Bool
        }
    );
    assert_eq!(
        tree.check_params(&Params::new()).unwrap_err(),
        AnimError::UnknownParam { id: flag }
    );
}
