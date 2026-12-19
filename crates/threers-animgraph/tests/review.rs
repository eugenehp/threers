//! A second set of checks, written against the specification with inputs
//! the first set does not use: cocircular and nearly collinear blend-space
//! layouts, irregular step sequences, chains with a joint between the IK
//! root and the hinge, and steps that land exactly on marks.

mod common;
use common::*;
use std::f32::consts::{PI, TAU};
use std::sync::Arc;
use threers_animgraph::*;
use threers_math::easing::Easing;
use threers_math::{Quaternion, Rng, Vector2, Vector3};

fn x_of(animator: &Animator) -> f32 {
    animator.pose().joints()[0].translation.x
}

// ---------------------------------------------------------------- blending

#[test]
fn tree_blends_return_a_fully_weighted_input_bit_for_bit() {
    let mut rng = Rng::new(0xB1E4D);
    let sk = Arc::new(Skeleton::flat(6));
    let (pa, pb, pc) = (
        random_pose(&mut rng, 6),
        random_pose(&mut rng, 6),
        random_pose(&mut rng, 6),
    );
    let mut params = Params::new();
    let wa = params.add_float("wa", 1.0).unwrap();
    let wb = params.add_float("wb", 0.0).unwrap();
    let mut tree = BlendTree::new(sk.clone());
    let a = tree.clip(still(pa.clone(), 1.0)).unwrap();
    let b = tree.clip(still(pb.clone(), 0.7)).unwrap();
    let c = tree.clip(still(pc.clone(), 0.4)).unwrap();
    tree.blend(&[
        (a, Weight::Param(wa)),
        (b, Weight::Param(wb)),
        (c, Weight::Constant(0.0)),
    ])
    .unwrap();
    assert_eq!(tree.evaluate(&params, 0.3, true), &pa[..]);
    params.set_float(wa, 0.0).unwrap();
    params.set_float(wb, 0.37).unwrap();
    assert_eq!(tree.evaluate(&params, 5.3, true), &pb[..]);

    // The same pose in every input, by any weights, is that pose.
    let mut tree = BlendTree::new(sk);
    let ids: Vec<NodeId> = (0..4)
        .map(|i| tree.clip(still(pa.clone(), 0.5 + i as f32)).unwrap())
        .collect();
    for _ in 0..50 {
        let inputs: Vec<(NodeId, Weight)> = ids
            .iter()
            .map(|&n| (n, Weight::Constant(rng.range(0.01, 3.0))))
            .collect();
        tree.blend(&inputs).unwrap();
        let out = tree.evaluate(&params, rng.f32() as f64 * 3.0, true);
        for (o, p) in out.iter().zip(&pa) {
            assert!(same_transform(o, p, 2e-6), "{o:?} vs {p:?}");
            assert!(unit_length(o.rotation));
        }
    }
}

#[test]
fn rotation_blends_ignore_the_sign_a_quaternion_is_written_with() {
    let mut rng = Rng::new(77);
    for _ in 0..2000 {
        let a = random_rotation(&mut rng);
        // Within a right angle of a, so that "the short way" is well defined.
        let b = a
            .multiply(Quaternion::from_axis_angle(
                rng.on_sphere(),
                rng.range(0.05, 1.5),
            ))
            .normalize();
        let nb = Quaternion::new(-b.x, -b.y, -b.z, -b.w);
        let t = rng.range(0.05, 0.95);
        let mut plain = Pose::new(1);
        let mut flipped = Pose::new(1);
        let pose = |q| Pose::from_joints(vec![Transform::from_rotation(q)]);
        plain.blend(&[&pose(a), &pose(b)], &[1.0 - t, t]).unwrap();
        flipped
            .blend(&[&pose(a), &pose(nb)], &[1.0 - t, t])
            .unwrap();
        let (p, f) = (plain.joints()[0].rotation, flipped.joints()[0].rotation);
        assert!(unit_length(p) && unit_length(f));
        assert!(same_rotation(p, f, 1e-6));
        // On the short arc: the two parts add up to the whole angle.
        let whole = angle_between(a, b);
        let parts = angle_between(a, f) + angle_between(f, b);
        assert!((parts - whole).abs() < 2e-3, "{parts} vs {whole}");
        // And on the same side of it as slerp, within nlerp's known lag.
        let exact = a.slerp(b, t);
        assert!(angle_between(exact, f) < 0.06 * whole + 1e-3);
    }
}

// --------------------------------------------------------------- 1D + sync

#[test]
fn a_1d_space_keeps_two_gaits_on_one_phase_while_its_parameter_moves() {
    let sk = Arc::new(Skeleton::flat(1));
    let gait = |seconds: f32, height: f32| {
        fn_clip(1, seconds, move |_, phase| {
            Transform::from_translation(Vector3::new((TAU * phase).sin(), height, 0.0))
        })
    };
    let mut params = Params::new();
    let speed = params.add_float("speed", 2.0).unwrap();
    let mut tree = BlendTree::new(sk.clone());
    let walk = tree.clip(gait(1.0, 1.0)).unwrap();
    let run = tree.clip(gait(0.5, 3.0)).unwrap();
    // The same point of the stride in both: a quarter of the way round.
    tree.add_event(walk, 0.25, 1).unwrap();
    tree.add_event(run, 0.125, 2).unwrap();
    tree.blend_1d(speed, &[(1.0, walk), (4.0, run)]).unwrap();
    let mut animator = single_state(sk, params, tree);
    let only = animator.machine(0).unwrap().current_state();

    let mut rng = Rng::new(4242);
    let mut laps = 0.0f64;
    let mut sink = EventBuffer::new(100_000);
    for step in 0..3000 {
        let s = rng.range(1.2, 3.8);
        animator.params_mut().set_float(speed, s).unwrap();
        let dt = if step % 7 == 0 {
            0.0
        } else {
            rng.range(0.0, 0.3)
        };
        animator.update(dt, &mut sink).unwrap();
        let t = (s - 1.0) / 3.0;
        // A lap takes the blend of the two lengths.
        laps += dt as f64 / (1.0 * (1.0 - t) + 0.5 * t) as f64;
        let clock = animator.machine(0).unwrap().laps(only);
        assert!(
            (clock - laps).abs() < 1e-5 * (1.0 + laps),
            "step {step}: {clock} vs {laps}"
        );
        // Both clips are at the same phase, so the blend of their strides is
        // the stride at that phase, whatever the weights.
        let phase = (clock - clock.floor()) as f32;
        let p = animator.pose().joints()[0].translation;
        assert!((p.x - (TAU * phase).sin()).abs() < 2e-4, "step {step}");
        assert!((p.y - (1.0 + 2.0 * t)).abs() < 1e-4, "step {step}");
        // Both feet have come down the same number of times.
        let crossed = (0..).take_while(|&k| k as f64 + 0.25 <= clock).count();
        for id in [1, 2] {
            let seen = sink.events().iter().filter(|e| e.id == id).count();
            assert_eq!(seen, crossed, "step {step} id {id} at {clock}");
        }
    }
    assert_eq!(sink.dropped(), 0);
}

// ---------------------------------------------------------------------- 2D

fn cross2(a: Vector2, b: Vector2, c: Vector2) -> f64 {
    (b.x as f64 - a.x as f64) * (c.y as f64 - a.y as f64)
        - (b.y as f64 - a.y as f64) * (c.x as f64 - a.x as f64)
}

/// How far a point is from the convex hull of some points, by brute force:
/// zero if some triangle of three of them holds it, else the least distance
/// to a segment between two of them.
fn distance_to_hull(points: &[Vector2], q: Vector2) -> f64 {
    let n = points.len();
    for i in 0..n {
        for j in i + 1..n {
            for k in j + 1..n {
                let (a, b, c) = (points[i], points[j], points[k]);
                let (d0, d1, d2) = (cross2(a, b, q), cross2(b, c, q), cross2(c, a, q));
                let inside =
                    (d0 >= 0.0 && d1 >= 0.0 && d2 >= 0.0) || (d0 <= 0.0 && d1 <= 0.0 && d2 <= 0.0);
                if inside && cross2(a, b, c) != 0.0 {
                    return 0.0;
                }
            }
        }
    }
    let mut best = f64::INFINITY;
    for i in 0..n {
        for j in 0..n {
            let (a, b) = (points[i], points[j]);
            let (dx, dy) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
            let len = dx * dx + dy * dy;
            let u = if len > 0.0 {
                (((q.x - a.x) as f64 * dx + (q.y - a.y) as f64 * dy) / len).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let (ex, ey) = (
                a.x as f64 + dx * u - q.x as f64,
                a.y as f64 + dy * u - q.y as f64,
            );
            best = best.min((ex * ex + ey * ey).sqrt());
        }
    }
    best
}

fn layouts() -> Vec<(&'static str, Vec<Vector2>)> {
    let mut out = Vec::new();
    let grid = |n: i32| {
        let mut v = Vec::new();
        for y in 0..n {
            for x in 0..n {
                v.push(Vector2::new(
                    x as f32 - (n - 1) as f32 * 0.5,
                    y as f32 - (n - 1) as f32 * 0.5,
                ));
            }
        }
        v
    };
    out.push((
        "square",
        vec![
            Vector2::new(-1.0, -1.0),
            Vector2::new(1.0, -1.0),
            Vector2::new(1.0, 1.0),
            Vector2::new(-1.0, 1.0),
        ],
    ));
    out.push(("grid 3", grid(3)));
    out.push(("grid 5", grid(5)));
    // The usual directional layout: idle in the middle, eight ways round it.
    let mut ring = vec![Vector2::ZERO];
    for k in 0..8 {
        let a = k as f32 * TAU / 8.0;
        ring.push(Vector2::new(a.cos(), a.sin()));
    }
    out.push(("ring", ring));
    let mut two_rings = vec![Vector2::ZERO];
    for k in 0..8 {
        let a = k as f32 * TAU / 8.0;
        two_rings.push(Vector2::new(a.cos(), a.sin()));
        two_rings.push(Vector2::new(3.0 * a.cos(), 3.0 * a.sin()));
    }
    out.push(("two rings", two_rings));
    out.push((
        "nearly on a line",
        vec![
            Vector2::new(0.0, 0.0),
            Vector2::new(1.0, 0.0),
            Vector2::new(2.0, 0.0),
            Vector2::new(3.0, 1e-3),
        ],
    ));
    out.push((
        "line plus one",
        vec![
            Vector2::new(-2.0, 0.0),
            Vector2::new(-1.0, 0.0),
            Vector2::new(0.0, 0.0),
            Vector2::new(1.0, 0.0),
            Vector2::new(2.0, 0.0),
            Vector2::new(0.0, 1.5),
        ],
    ));
    out.push((
        "slanted line",
        (0..5)
            .map(|i| Vector2::new(i as f32 * 0.5, i as f32 * 0.25))
            .collect(),
    ));
    out.push((
        "pair",
        vec![Vector2::new(-1.0, 2.0), Vector2::new(3.0, -1.0)],
    ));
    let mut rng = Rng::new(909);
    for _ in 0..6 {
        let n = 3 + rng.below(14);
        out.push((
            "random",
            (0..n)
                .map(|_| Vector2::new(rng.range(-3.0, 3.0), rng.range(-3.0, 3.0)))
                .collect(),
        ));
    }
    out
}

#[test]
fn two_d_weights_average_to_the_nearest_point_of_the_hull_on_awkward_layouts() {
    let mut rng = Rng::new(31337);
    for (name, points) in layouts() {
        let space = BlendSpace2D::new(&points).unwrap();
        let n = points.len();
        // Every sample, at its own point, is itself and nothing else.
        for (i, &p) in points.iter().enumerate() {
            let w = space.weights(p);
            for (index, weight) in w {
                if index == i && weight != 0.0 {
                    assert_eq!(weight, 1.0, "{name}: sample {i}");
                } else {
                    assert_eq!(weight, 0.0, "{name}: sample {i} got {w:?}");
                }
            }
            assert_eq!(
                w.iter().map(|x| x.1).sum::<f32>(),
                1.0,
                "{name}: sample {i}"
            );
        }
        for trial in 0..400 {
            let q = if trial % 2 == 0 {
                // A point of the hull: a random mix of three samples.
                let (a, b, c) = (
                    points[rng.below(n)],
                    points[rng.below(n)],
                    points[rng.below(n)],
                );
                let (u, v) = (rng.f32(), rng.f32());
                let (u, v) = if u + v > 1.0 {
                    (1.0 - u, 1.0 - v)
                } else {
                    (u, v)
                };
                Vector2::new(
                    a.x + (b.x - a.x) * u + (c.x - a.x) * v,
                    a.y + (b.y - a.y) * u + (c.y - a.y) * v,
                )
            } else {
                Vector2::new(rng.range(-6.0, 6.0), rng.range(-6.0, 6.0))
            };
            let w = space.weights(q);
            let mut sum = 0.0f64;
            let (mut rx, mut ry) = (0.0f64, 0.0f64);
            for (index, weight) in w {
                assert!((0.0..=1.0).contains(&weight), "{name}: {w:?}");
                assert!(index < n);
                sum += weight as f64;
                rx += weight as f64 * points[index].x as f64;
                ry += weight as f64 * points[index].y as f64;
            }
            assert!((sum - 1.0).abs() < 1e-6, "{name}: sum {sum}");
            // The weighted average of the samples is a point of the hull (the
            // weights are non-negative and add up to one). It is the nearest
            // one to q exactly when it is as near as the hull gets.
            let got = ((rx - q.x as f64).powi(2) + (ry - q.y as f64).powi(2)).sqrt();
            let want = distance_to_hull(&points, q);
            assert!(
                (got - want).abs() < 2e-5,
                "{name}: at {q:?} off by {got}, hull is {want} away, {w:?}"
            );
        }
    }
}

// ----------------------------------------------------------------- machine

/// Three states holding x at 10, 20 and 30, with laps of 0.7, 1.3 and 0.9 s.
///
/// a leaves at 0.6 of a lap (0.42 s) for b over 0.33 s, eased quad-in.
/// b leaves at half a lap (0.65 s after it was entered: 1.07 s) for c over a
/// quarter of its own lap (0.325 s), eased cubic-out.
/// c leaves when two laps are done (1.8 s after it was entered: 2.87 s),
/// at once, for a, which starts 0.3 of a lap in, so reaches its 0.6 again
/// 0.21 s later (3.08 s) and fades to b once more.
fn rondo() -> Animator {
    let sk = Arc::new(Skeleton::flat(1));
    let st = |name: &str, x: f32, lap: f32| {
        State::new(
            name,
            BlendTree::from_clip(sk.clone(), still_x(x, lap)).unwrap(),
        )
    };
    let mut m = StateMachine::new();
    let a = m.add_state(st("a", 10.0, 0.7));
    let b = m.add_state(st("b", 20.0, 1.3));
    let c = m.add_state(st("c", 30.0, 0.9));
    m.add_transition(
        Transition::between(a, b)
            .exit_time(0.6)
            .fade(0.33)
            .curve(Easing::QuadIn),
    )
    .unwrap();
    m.add_transition(
        Transition::between(b, c)
            .exit_time(0.5)
            .fade_time(FadeTime::SourceLaps(0.25))
            .curve(Easing::CubicOut),
    )
    .unwrap();
    m.add_transition(Transition::between(c, a).exit_time(2.0).offset(0.3))
        .unwrap();
    let mut animator = Animator::new(sk, Params::new());
    animator.add_layer(Layer::new(m)).unwrap();
    animator
}

/// The x of [rondo] at a time, and how far the time is from the one instant
/// at which x jumps.
fn rondo_x(t: f64) -> (f32, f64) {
    let quad = |u: f64| u * u;
    let cubic = |u: f64| 1.0 - (1.0 - u).powi(3);
    let x = if t <= 0.42 {
        10.0
    } else if t <= 0.75 {
        10.0 + 10.0 * quad((t - 0.42) / 0.33)
    } else if t <= 1.07 {
        20.0
    } else if t <= 1.395 {
        20.0 + 10.0 * cubic((t - 1.07) / 0.325)
    } else if t <= 2.87 {
        30.0
    } else if t <= 3.08 {
        10.0
    } else if t <= 3.41 {
        10.0 + 10.0 * quad((t - 3.08) / 0.33)
    } else {
        20.0
    };
    (x as f32, (t - 2.87).abs())
}

#[test]
fn a_schedule_of_exit_times_and_fades_is_kept_under_irregular_steps() {
    let mut rng = Rng::new(2024);
    for run in 0..60 {
        let mut animator = rondo();
        let mut time = 0.0f64;
        let largest = [0.004f32, 0.02, 0.11, 0.4, 1.1, 3.6][run % 6];
        while time < 3.6 {
            let dt = if rng.chance(0.1) {
                0.0
            } else {
                rng.range(0.0, largest)
            };
            animator.update(dt, &mut NoEvents).unwrap();
            time += dt as f64;
            if time > 3.7 {
                break;
            }
            let (want, from_jump) = rondo_x(time);
            if from_jump < 1e-4 {
                continue;
            }
            // Near the steep end of a curve an error of 1e-6 s in when a
            // fade began is 1e-4 in x.
            assert!(
                (x_of(&animator) - want).abs() < 5e-4,
                "run {run} at {time}: {} vs {want}",
                x_of(&animator)
            );
        }
    }
}

#[test]
fn an_interrupted_fade_goes_on_from_where_it_had_got_to() {
    // a (10) fades to b (20) over 0.8 s; 0.3 s in, a trigger sends a to c
    // (30) over 0.5 s. The blend then stood at 10 + 10 * 0.375 = 13.75 and
    // is what c is faded in over.
    for rule in [
        Interruption::Source,
        Interruption::SourceThenDestination,
        Interruption::DestinationThenSource,
    ] {
        for dt in [0.05f32, 0.1, 0.3] {
            let sk = Arc::new(Skeleton::flat(1));
            let st = |name: &str, x: f32| {
                State::new(
                    name,
                    BlendTree::from_clip(sk.clone(), still_x(x, 1.0)).unwrap(),
                )
            };
            let mut params = Params::new();
            let go = params.add_trigger("go").unwrap();
            let cut = params.add_trigger("cut").unwrap();
            let mut m = StateMachine::new();
            let a = m.add_state(st("a", 10.0));
            let b = m.add_state(st("b", 20.0));
            let c = m.add_state(st("c", 30.0));
            m.add_transition(
                Transition::between(a, b)
                    .when(Condition::Trigger(go))
                    .fade(0.8)
                    .interruption(rule),
            )
            .unwrap();
            m.add_transition(
                Transition::between(a, c)
                    .when(Condition::Trigger(cut))
                    .fade(0.5),
            )
            .unwrap();
            let mut animator = Animator::new(sk, params);
            animator.add_layer(Layer::new(m)).unwrap();
            animator.params_mut().set_trigger(go).unwrap();
            let steps = (0.3 / dt).round() as usize;
            for _ in 0..steps {
                animator.update(dt, &mut NoEvents).unwrap();
            }
            assert!((x_of(&animator) - 13.75).abs() < 1e-4, "{rule:?} {dt}");
            assert!(!animator.params().bool(go), "the trigger was used");
            animator.params_mut().set_trigger(cut).unwrap();
            // 0.1 s, 0.35 s and 0.6 s after the cut.
            for (step, want) in [
                (0.1f32, 13.75 + 16.25 * 0.2),
                (0.25, 13.75 + 16.25 * 0.7),
                (0.25, 30.0),
            ] {
                animator.update(step, &mut NoEvents).unwrap();
                assert!(
                    (x_of(&animator) - want).abs() < 1e-4,
                    "{rule:?} {dt}: {} vs {want}",
                    x_of(&animator)
                );
            }
            assert_eq!(
                animator.machine(0).unwrap().current_state(),
                c,
                "{rule:?} {dt}"
            );
            assert_eq!(x_of(&animator), 30.0);
        }
    }
}

// ------------------------------------------------------------------ events

#[test]
fn marks_are_counted_once_when_steps_land_exactly_on_them() {
    // Everything here is a multiple of 1/8 s on a 1 s clip, so the clock is
    // exact and steps really do end on the marks.
    let mut rng = Rng::new(555);
    for looping in [true, false] {
        for _ in 0..40 {
            let sk = Arc::new(Skeleton::flat(1));
            let mut tree = BlendTree::new(sk.clone());
            let clip = tree.clip(still_x(0.0, 1.0)).unwrap();
            let marks = [0.0f32, 0.125, 0.5, 0.5, 0.875, 1.0];
            for (id, &time) in marks.iter().enumerate() {
                tree.add_event(clip, time, id as u32).unwrap();
            }
            let mut m = StateMachine::new();
            let only = m.add_state(State::new("only", tree).looping(looping));
            let mut animator = Animator::new(sk, Params::new());
            animator.add_layer(Layer::new(m)).unwrap();
            let mut sink = EventBuffer::new(1 << 16);
            let mut eighths = 0u64;
            for _ in 0..60 {
                let step = [0u64, 0, 1, 1, 2, 3, 4, 7, 8, 9, 16, 61][rng.below(12)];
                animator.update(step as f32 / 8.0, &mut sink).unwrap();
                eighths += step;
                assert_eq!(
                    animator.machine(0).unwrap().laps(only),
                    eighths as f64 / 8.0
                );
                for (id, &time) in marks.iter().enumerate() {
                    // A mark at t is passed at t, 1 + t, 2 + t ... up to now.
                    let at = (time * 8.0) as u64;
                    let laps = if looping { 1000 } else { 1 };
                    // Nothing is passed until time first moves: a mark at
                    // the very start waits for the first step that does.
                    let want = if eighths == 0 {
                        0
                    } else {
                        (0..laps).filter(|k| k * 8 + at <= eighths).count()
                    };
                    let got = sink.events().iter().filter(|e| e.id == id as u32).count();
                    assert_eq!(got, want, "looping {looping}: mark {time} at {eighths}/8");
                }
            }
            // In the order they were passed.
            let mut last = (0u64, 0.0f32);
            let mut lap = 0u64;
            for e in sink.events() {
                if e.time < last.1 {
                    lap += 1;
                }
                assert!((lap, e.time) >= last, "out of order");
                last = (lap, e.time);
            }
        }
    }
}

#[test]
fn events_follow_a_changing_speed_and_any_step() {
    let sk = Arc::new(Skeleton::flat(1));
    let mut params = Params::new();
    let speed = params.add_float("speed", 1.0).unwrap();
    let mut tree = BlendTree::new(sk.clone());
    let clip = tree.clip(still_x(0.0, 0.8)).unwrap();
    let marks = [0.0f32, 0.3, 0.37, 0.8];
    for (id, &time) in marks.iter().enumerate() {
        tree.add_event(clip, time, id as u32).unwrap();
    }
    let mut m = StateMachine::new();
    let only = m.add_state(State::new("only", tree).speed(Weight::Param(speed)));
    let mut animator = Animator::new(sk, params);
    animator.add_layer(Layer::new(m)).unwrap();
    let mut rng = Rng::new(8);
    let mut laps = 0.0f64;
    let mut counts = [0usize; 4];
    let mut sink = EventBuffer::new(4096);
    for step in 0..4000 {
        let s = [0.0f32, 0.25, 1.0, 1.7, 3.0, -1.0][rng.below(6)];
        animator.params_mut().set_float(speed, s).unwrap();
        let dt = match rng.below(5) {
            0 => 0.0,
            1 => rng.range(0.0, 0.002),
            2 => rng.range(0.0, 0.1),
            3 => rng.range(0.0, 2.0),
            _ => rng.range(0.0, 40.0),
        };
        sink.clear();
        animator.update(dt, &mut sink).unwrap();
        laps += dt as f64 * s.max(0.0) as f64 / 0.8f32 as f64;
        let clock = animator.machine(0).unwrap().laps(only);
        assert!((clock - laps).abs() < 1e-9 * (1.0 + laps), "step {step}");
        assert_eq!(sink.dropped(), 0);
        for e in sink.events() {
            counts[e.id as usize] += 1;
            assert_eq!(e.time, marks[e.id as usize]);
            assert_eq!((e.layer, e.state, e.weight), (0, only, 1.0));
        }
        for (id, &time) in marks.iter().enumerate() {
            let phase = time as f64 / 0.8f32 as f64;
            let want = (0..).take_while(|&k| k as f64 + phase <= clock).count();
            assert_eq!(counts[id], want, "step {step}: mark {time} at {clock}");
        }
    }
}

#[test]
fn events_in_a_fade_carry_the_weight_of_their_own_instant_whatever_the_step() {
    // a (1 s, marked at 0.5 s) leaves at 0.75 s for b (0.5 s, marked at its
    // middle) over 1 s, eased quad-in: the weight of b is the square of the
    // fraction of the fade gone by.
    //   0.5 s   a's mark, a alone                                1
    //   1.0 s   b's mark, a quarter of the way in                1/16
    //   1.5 s   a's mark again, three quarters in                1 - 9/16
    //   1.5 s   b's mark                                         9/16
    //   2.0 s   b's mark, the fade over (a has stopped)          1
    let truth = [
        (1u32, 1.0f32),
        (2, 0.0625),
        (1, 0.4375),
        (2, 0.5625),
        (2, 1.0),
    ];
    let mut rng = Rng::new(3);
    for run in 0..40 {
        let sk = Arc::new(Skeleton::flat(1));
        let marked = |seconds: f32, mark: f32, id: u32| {
            let mut tree = BlendTree::new(sk.clone());
            let clip = tree.clip(still_x(0.0, seconds)).unwrap();
            tree.add_event(clip, mark, id).unwrap();
            tree
        };
        let mut m = StateMachine::new();
        let a = m.add_state(State::new("a", marked(1.0, 0.5, 1)));
        let b = m.add_state(State::new("b", marked(0.5, 0.25, 2)));
        m.add_transition(
            Transition::between(a, b)
                .exit_time(0.75)
                .fade(1.0)
                .curve(Easing::QuadIn),
        )
        .unwrap();
        let mut animator = Animator::new(sk, Params::new());
        animator.add_layer(Layer::new(m)).unwrap();
        let mut sink = EventBuffer::new(64);
        let largest = [2.2f32, 0.011, 0.37, 0.9, 0.13][run % 5];
        let mut time = 0.0f64;
        while time < 2.2 {
            let dt = if run < 5 {
                largest
            } else {
                rng.range(0.0, largest)
            };
            // Not past 2.5 s, where b's mark comes round again.
            let dt = dt.min((2.3 - time) as f32);
            animator.update(dt, &mut sink).unwrap();
            time += dt as f64;
        }
        // Within one stretch of an update each state's events come out
        // together, so a's second mark may be reported before b's first:
        // the events are compared state by state, each in its own order.
        for (state, id) in [(a, 1u32), (b, 2)] {
            let got: Vec<f32> = sink
                .events()
                .iter()
                .filter(|e| e.state == state)
                .map(|e| e.weight)
                .collect();
            let want: Vec<f32> = truth.iter().filter(|t| t.0 == id).map(|t| t.1).collect();
            assert_eq!(got.len(), want.len(), "run {run}: {:?}", sink.events());
            for (g, w) in got.iter().zip(&want) {
                assert!((g - w).abs() < 1e-4, "run {run}: {got:?} vs {want:?}");
            }
            assert!(sink
                .events()
                .iter()
                .all(|e| (e.state == state) == (e.id == id)));
        }
    }
}

#[test]
fn every_layer_reports_its_own_events_once() {
    let sk = Arc::new(Skeleton::flat(1));
    let mut animator = Animator::new(sk.clone(), Params::new());
    for (layer, (seconds, mark)) in [(0.7f32, 0.1f32), (0.45, 0.3), (1.9, 1.9)]
        .into_iter()
        .enumerate()
    {
        let mut tree = BlendTree::new(sk.clone());
        let clip = tree.clip(still_x(layer as f32, seconds)).unwrap();
        tree.add_event(clip, mark, 10 + layer as u32).unwrap();
        let mut m = StateMachine::new();
        m.add_state(State::new("only", tree));
        let weight = Weight::Constant(0.25);
        assert_eq!(
            animator.add_layer(Layer::new(m).weight(weight)).unwrap(),
            layer
        );
    }
    let mut rng = Rng::new(12);
    let mut sink = EventBuffer::new(1 << 14);
    let mut time = 0.0f64;
    for _ in 0..500 {
        let dt = rng.range(0.0, 0.6);
        animator.update(dt, &mut sink).unwrap();
        time += dt as f64;
    }
    for (layer, (seconds, mark)) in [(0.7f32, 0.1f32), (0.45, 0.3), (1.9, 1.9)]
        .into_iter()
        .enumerate()
    {
        let laps = animator.machine(layer).unwrap().laps(StateId(0));
        assert!((laps - time / seconds as f64).abs() < 1e-9 * (1.0 + laps));
        let phase = mark as f64 / seconds as f64;
        let want = (0..).take_while(|&k| k as f64 + phase <= laps).count();
        let mine: Vec<&Event> = sink
            .events()
            .iter()
            .filter(|e| e.layer == layer as u32)
            .collect();
        assert_eq!(mine.len(), want, "layer {layer}");
        // The weight is the clip's share of its own layer, not the layer's
        // share of the pose.
        assert!(mine
            .iter()
            .all(|e| e.id == 10 + layer as u32 && e.weight == 1.0));
    }
    assert_eq!(sink.dropped(), 0);
}

#[test]
fn a_masked_node_takes_the_root_step_of_whichever_input_owns_the_root_joint() {
    // The base travels 1 a lap and the overlay 3. Laid over at half weight,
    // the root joint (and so the travel) is the overlay's by half of its
    // mask weight.
    for (mask, per_lap) in [(0.0f32, 1.0f32), (1.0, 2.0), (0.5, 1.5)] {
        let sk = Arc::new(Skeleton::flat(2));
        let travel = |x: f32| {
            fn_clip(
                2,
                1.0,
                move |j, phase| if j == 0 { at_x(x * phase) } else { at_x(7.0) },
            )
        };
        let mut tree = BlendTree::new(sk.clone());
        let base = tree.clip(travel(1.0)).unwrap();
        let over = tree.clip(travel(3.0)).unwrap();
        let m = JointMask::new(vec![mask, 1.0]).unwrap();
        tree.masked(base, over, Weight::Constant(0.5), m).unwrap();
        let mut animator = single_state(sk, Params::new(), tree);
        animator
            .set_root_motion(Some(RootMotion::planar(0)))
            .unwrap();
        let mut rng = Rng::new(5);
        let (mut walked, mut time) = (0.0f64, 0.0f64);
        for _ in 0..300 {
            let dt = rng.range(0.0, 0.7);
            animator.update(dt, &mut NoEvents).unwrap();
            time += dt as f64;
            walked += animator.root_step().translation.x as f64;
            assert!(
                (walked - time * per_lap as f64).abs() < 1e-4 * (1.0 + time),
                "mask {mask}"
            );
            assert!(animator.pose().joints()[0].translation.x.abs() < 1e-5);
        }
    }
}

// ---------------------------------------------------------------------- IK

/// A five-joint chain: a body, a shoulder, a twist joint, an elbow, a wrist.
/// The body is moved, turned and uniformly scaled; every joint is turned.
fn random_limb(rng: &mut Rng) -> Pose {
    let s = rng.range(0.5, 2.0);
    let mut joints = vec![Transform::new(
        Vector3::new(
            rng.range(-3.0, 3.0),
            rng.range(-3.0, 3.0),
            rng.range(-3.0, 3.0),
        ),
        random_rotation(rng),
        Vector3::new(s, s, s),
    )];
    for _ in 0..4 {
        joints.push(Transform::new(
            rng.on_sphere() * rng.range(0.3, 1.5),
            random_rotation(rng),
            Vector3::ONE,
        ));
    }
    Pose::from_joints(joints)
}

#[test]
fn two_bone_ik_reaches_through_a_twist_joint_under_a_moved_scaled_body() {
    let sk = Skeleton::chain(5);
    let ik = TwoBoneIk::new(1, 3, 4, ParamId(0));
    let mut rng = Rng::new(0x1CE);
    let at = |pose: &Pose, j: usize| sk.model_position(pose, j).unwrap();
    for trial in 0..3000 {
        let before = random_limb(&mut rng);
        let (a, b, c) = (at(&before, 1), at(&before, 3), at(&before, 4));
        let (upper, lower) = (b.distance_to(a), c.distance_to(b));
        let reach = upper + lower;
        let nearest = (upper - lower).abs();
        let dir = rng.on_sphere();

        // Reachable: anywhere between the two limits.
        let d = nearest + (reach - nearest) * rng.range(0.001, 0.999);
        let target = a + dir * d;
        let mut pose = before.clone();
        let pole = (trial % 3 == 0).then(|| a + rng.on_sphere() * 4.0);
        ik.solve(&sk, &mut pose, target, pole, 1.0).unwrap();
        let (a2, b2, c2) = (at(&pose, 1), at(&pose, 3), at(&pose, 4));
        assert!(
            c2.distance_to(target) < 1e-4,
            "trial {trial}: missed by {}",
            c2.distance_to(target)
        );
        assert!(a2.distance_to(a) < 1e-5);
        // Bones keep their lengths, and only the two joints were touched.
        assert!((b2.distance_to(a2) - upper).abs() < 1e-4);
        assert!((c2.distance_to(b2) - lower).abs() < 1e-4);
        for j in [0, 2, 4] {
            assert_eq!(pose.joints()[j], before.joints()[j]);
        }
        if let Some(pole) = pole {
            // The hinge is on the pole's side of the line to the target.
            let along = (target - a) * (1.0 / d);
            let off = |p: Vector3| (p - a) - along * (p - a).dot(along);
            let (hinge, toward) = (off(b2), off(pole));
            if hinge.length() > 1e-2 && toward.length() > 1e-2 {
                let cos = hinge.dot(toward) / (hinge.length() * toward.length());
                assert!(cos > 1.0 - 1e-3, "trial {trial}: hinge {cos} off the pole");
            }
        }

        // Out of reach: straight at it.
        let far = a + dir * reach * rng.range(1.001, 5.0);
        let mut pose = before.clone();
        ik.solve(&sk, &mut pose, far, None, 1.0).unwrap();
        let (b3, c3) = (at(&pose, 3), at(&pose, 4));
        assert!(
            c3.distance_to(a + dir * reach) < 1e-4,
            "trial {trial}: {}",
            c3.distance_to(a + dir * reach)
        );
        assert!(b3.distance_to(a + dir * upper) < 1e-4);
    }
}

#[test]
fn look_at_points_its_axis_under_a_turned_parent_and_respects_its_limit() {
    let sk = Skeleton::chain(3);
    let mut rng = Rng::new(0x100C);
    for trial in 0..2000 {
        let before = Pose::from_joints(vec![
            random_transform_uniform(&mut rng),
            Transform::new(rng.on_sphere(), random_rotation(&mut rng), Vector3::ONE),
            Transform::new(rng.on_sphere(), random_rotation(&mut rng), Vector3::ONE),
        ]);
        let axis = rng.on_sphere() * rng.range(0.5, 2.0);
        let origin = sk.model_position(&before, 2).unwrap();
        let target = origin + rng.on_sphere() * rng.range(0.5, 10.0);
        let wanted = (target - origin).normalize();
        let forward = |pose: &Pose| (sk.model_rotation(pose, 2).unwrap() * axis).normalize();
        let was = forward(&before);

        let mut pose = before.clone();
        LookAt::new(2, axis, ParamId(0))
            .solve(&sk, &mut pose, target, 1.0)
            .unwrap();
        assert!(forward(&pose).distance_to(wanted) < 1e-4, "trial {trial}");
        assert!(sk.model_position(&pose, 2).unwrap().distance_to(origin) < 1e-5);

        let limit = rng.range(0.05, 1.0);
        let mut pose = before.clone();
        let look = LookAt {
            max_angle: Some(limit),
            ..LookAt::new(2, axis, ParamId(0))
        };
        look.solve(&sk, &mut pose, target, 1.0).unwrap();
        let now = forward(&pose);
        let whole = was.dot(wanted).clamp(-1.0, 1.0).acos();
        let turned = was.dot(now).clamp(-1.0, 1.0).acos();
        let left = now.dot(wanted).clamp(-1.0, 1.0).acos();
        if whole <= limit {
            assert!(left < 2e-3, "trial {trial}");
        } else if whole < PI - 0.05 {
            // Turned by the limit, straight toward the target.
            assert!(
                (turned - limit).abs() < 2e-3,
                "trial {trial}: {turned} vs {limit}"
            );
            assert!((turned + left - whole).abs() < 4e-3, "trial {trial}");
        }
    }
}

fn random_transform_uniform(rng: &mut Rng) -> Transform {
    let s = rng.range(0.5, 2.0);
    Transform::new(
        Vector3::new(
            rng.range(-2.0, 2.0),
            rng.range(-2.0, 2.0),
            rng.range(-2.0, 2.0),
        ),
        random_rotation(rng),
        Vector3::new(s, s, s),
    )
}

// ------------------------------------------------------------- root motion

#[test]
fn root_steps_through_the_animator_rebuild_the_path_of_a_turning_walk() {
    // Each lap: 2 forward along the heading, turning a quarter turn left as
    // it goes, with a bob in y that stays in the pose.
    let sk = Arc::new(Skeleton::flat(2));
    let root_at = |phase: f32| {
        let yaw = phase * PI * 0.5;
        Transform::new(
            Vector3::new(2.0 * phase * 0.3, (TAU * phase).sin() * 0.1, 2.0 * phase),
            Quaternion::from_axis_angle(Vector3::UP, yaw),
            Vector3::ONE,
        )
    };
    let clip = fn_clip(2, 0.9, move |j, phase| {
        if j == 0 {
            root_at(phase)
        } else {
            Transform::IDENTITY
        }
    });
    for rotation in [RootRotation::Yaw, RootRotation::Full] {
        let mut animator = single_state(
            sk.clone(),
            Params::new(),
            BlendTree::from_clip(sk.clone(), clip.clone()).unwrap(),
        );
        animator
            .set_root_motion(Some(RootMotion {
                joint: 0,
                translation: [true, false, true],
                rotation,
            }))
            .unwrap();
        let mut rng = Rng::new(60);
        // Where the character is: a position and a heading, advanced by hand.
        let (mut position, mut heading) = (Vector3::ZERO, Quaternion::IDENTITY);
        let mut time = 0.0f64;
        for step in 0..400 {
            let dt = [
                0.0,
                rng.range(0.0, 0.05),
                rng.range(0.0, 0.5),
                rng.range(0.0, 4.0),
            ][rng.below(4)];
            animator.update(dt, &mut NoEvents).unwrap();
            time += dt as f64;
            let d = animator.root_step();
            position = position + heading * d.translation;
            heading = heading.multiply(d.rotation).normalize();

            // The same from the clip: whole laps each move by the lap's
            // step, then the part lap.
            let laps = time / 0.9f32 as f64;
            let (whole, part) = (laps.floor() as u32, (laps - laps.floor()) as f32);
            let flat = |t: &Transform| Vector3::new(t.translation.x, 0.0, t.translation.z);
            let (end, now) = (root_at(1.0), root_at(part));
            let (mut p, mut h) = (Vector3::ZERO, Quaternion::IDENTITY);
            for _ in 0..whole {
                p = p + h * flat(&end);
                h = h.multiply(end.rotation).normalize();
            }
            p = p + h * flat(&now);
            h = h.multiply(now.rotation).normalize();
            let slack = 2e-4 * (1.0 + laps as f32);
            assert!(
                position.distance_to(p) < slack,
                "{rotation:?} step {step}: {position:?} vs {p:?}"
            );
            assert!(same_rotation(heading, h, 1e-5), "{rotation:?} step {step}");
            // What stays in the pose: the bob, and no travel.
            let root = animator.pose().joints()[0];
            assert!(
                close(
                    root.translation,
                    Vector3::new(0.0, now.translation.y, 0.0),
                    1e-5
                ),
                "step {step}"
            );
            assert!(same_rotation(root.rotation, Quaternion::IDENTITY, 1e-6));
        }
    }
}

// --------------------------------------------------------------- bad input

#[test]
fn hostile_values_are_errors_or_harmless_never_panics() {
    let sk = Arc::new(Skeleton::chain(4));
    let mut rng = Rng::new(1);
    let mut params = Params::new();
    let f = params.add_float("f", 0.0).unwrap();
    let v = params.add_vector("v", Vector3::ZERO).unwrap();
    let mut tree = BlendTree::new(sk.clone());
    let a = tree.clip(still(random_pose(&mut rng, 4), 1.0)).unwrap();
    let b = tree.clip(still(random_pose(&mut rng, 4), 2.0)).unwrap();
    // A clip that answers with nonsense.
    let c = tree
        .clip(fn_clip(4, 0.5, |_, _| {
            Transform::new(
                Vector3::new(f32::NAN, f32::INFINITY, 0.0),
                Quaternion::new(0.0, 0.0, 0.0, 0.0),
                Vector3::ZERO,
            )
        }))
        .unwrap();
    tree.add_event(a, 0.5, 1).unwrap();
    let one = tree.blend_1d(f, &[(0.0, a), (1.0, b), (2.0, c)]).unwrap();
    let two = tree
        .blend_2d(
            f,
            f,
            &[
                (Vector2::new(0.0, 0.0), a),
                (Vector2::new(1.0, 1.0), b),
                (Vector2::new(2.0, 0.0), c),
            ],
        )
        .unwrap();
    let mix = tree
        .blend(&[(one, Weight::Param(f)), (two, Weight::Constant(1.0))])
        .unwrap();
    let ik = tree.two_bone_ik(mix, TwoBoneIk::new(0, 1, 3, v)).unwrap();
    tree.look_at(ik, LookAt::new(2, Vector3::FORWARD, v))
        .unwrap();
    assert!(tree.set_root(NodeId(99)).is_err());
    assert!(tree.add_event(mix, 0.1, 0).is_err());
    assert!(tree.add_event(a, f32::NAN, 0).is_err());
    assert!(tree.two_bone_ik(mix, TwoBoneIk::new(1, 0, 3, v)).is_err());
    assert!(tree.two_bone_ik(mix, TwoBoneIk::new(0, 1, 9, v)).is_err());

    // Evaluated by hand, against parameters it was never checked with.
    let empty = Params::new();
    for cycles in [
        0.0,
        -3.0,
        0.5,
        1e300,
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
    ] {
        for looping in [false, true] {
            assert_eq!(tree.evaluate(&empty, cycles, looping).len(), 4);
            assert_eq!(tree.evaluate(&params, cycles, looping).len(), 4);
        }
    }
    let tag = EventTag {
        layer: 0,
        state: StateId(0),
        weight: 1.0,
    };
    let mut sink = EventBuffer::new(8);
    let edges = [
        0.0,
        -1.0,
        0.25,
        1.0,
        7.5,
        1e18,
        1e300,
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
    ];
    for from in edges {
        for to in edges {
            for looping in [false, true] {
                let span = Span {
                    from,
                    to,
                    include_from: true,
                    looping,
                };
                tree.advance(&params, span, tag, &mut sink);
                tree.advance(&empty, span, tag, &mut NoEvents);
            }
        }
    }
    assert_eq!(sink.len(), 8);
    assert!(sink.dropped() > 0);

    // Through an animator, with parameters swung to extremes.
    let mut m = StateMachine::new();
    let s = m.add_state(State::new("s", tree).speed(Weight::Param(f)));
    m.add_transition(
        Transition::new(Source::Machine(StateMachine::ROOT), Target::State(s))
            .can_target_self(true)
            .exit_time(0.5)
            .fade(0.1),
    )
    .unwrap();
    let mut animator = Animator::new(sk.clone(), params);
    animator.add_layer(Layer::new(m)).unwrap();
    animator
        .set_root_motion(Some(RootMotion {
            joint: 0,
            translation: [true; 3],
            rotation: RootRotation::Full,
        }))
        .unwrap();
    assert!(animator
        .set_root_motion(Some(RootMotion::planar(4)))
        .is_err());
    for bad in [f32::NAN, f32::INFINITY, -1.0, -0.0001] {
        if bad.is_finite() {
            assert_eq!(animator.update(bad, &mut NoEvents), Err(AnimError::BadStep));
        } else {
            assert_eq!(animator.update(bad, &mut NoEvents), Err(AnimError::BadStep));
            assert!(animator.params_mut().set_float(f, bad).is_err());
            assert!(animator
                .params_mut()
                .set_vector(v, Vector3::new(bad, 0.0, 0.0))
                .is_err());
        }
    }
    let mut sink = EventBuffer::new(4);
    for value in [
        0.0f32,
        1.0,
        -5.0,
        0.5,
        1.5,
        2.0,
        1e30,
        f32::MAX,
        f32::MIN_POSITIVE,
        3.0e-39,
    ] {
        animator.params_mut().set_float(f, value).unwrap();
        animator
            .params_mut()
            .set_vector(v, Vector3::new(value, -value, value))
            .unwrap();
        for dt in [0.0f32, 1e-30, 0.016, 1.0, 1e6, f32::MAX] {
            animator.update(dt, &mut sink).unwrap();
            assert_eq!(animator.pose().len(), 4);
        }
    }
    // Swapped for a parameter set the graph knows nothing of.
    *animator.params_mut() = Params::new();
    animator.update(0.1, &mut sink).unwrap();
}
