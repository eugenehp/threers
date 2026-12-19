//! Root motion against closed forms, and determinism.

mod common;
use common::*;
use std::f32::consts::FRAC_PI_2;
use std::sync::Arc;
use threers_animgraph::*;
use threers_math::{Quaternion, Rng, Vector3};

/// A two-joint clip whose root walks "stride" along z each lap while
/// bobbing in y, and whose second joint swings.
fn walk(duration: f32, stride: f32) -> Arc<dyn ClipSource> {
    fn_clip(2, duration, move |joint, phase| {
        if joint == 0 {
            let bob = 0.05 * (std::f32::consts::TAU * phase).sin();
            Transform::from_translation(Vector3::new(0.0, 1.0 + bob, stride * phase))
        } else {
            Transform::from_rotation(Quaternion::from_axis_angle(Vector3::RIGHT, phase))
        }
    })
}

#[test]
fn the_steps_add_up_to_the_distance_walked() {
    let skeleton = Arc::new(Skeleton::chain(2));
    for dt in [1.0f32 / 60.0, 0.1, 0.7, 3.3, 12.0] {
        let tree = BlendTree::from_clip(skeleton.clone(), walk(0.8, 1.2)).unwrap();
        let mut animator = single_state(skeleton.clone(), Params::new(), tree);
        animator
            .set_root_motion(Some(RootMotion::planar(0)))
            .unwrap();
        let mut travelled = RootDelta::IDENTITY;
        let mut time = 0.0f64;
        while time < 24.0 {
            animator.update(dt, &mut NoEvents).unwrap();
            time += dt as f64;
            travelled = travelled.then(&animator.root_step());
            let root = animator.pose().joints()[0];
            // The travel is out of the pose; the bob is still in it.
            assert_eq!(root.translation.x, 0.0);
            assert_eq!(root.translation.z, 0.0);
            let phase = (time / 0.8f32 as f64).fract() as f32;
            let bob = 1.0 + 0.05 * (std::f32::consts::TAU * phase).sin();
            assert!((root.translation.y - bob).abs() < 1e-3);
        }
        // 1.2 per 0.8 s lap is 1.5 a second, through every wrap.
        let expected = 1.5 * time as f32;
        assert!(
            (travelled.translation.z - expected).abs() < 2e-3 * expected.max(1.0),
            "dt {dt}: walked {} of {expected}",
            travelled.translation.z
        );
        assert_eq!(travelled.translation.x, 0.0);
        assert_eq!(travelled.translation.y, 0.0);
    }
    // With root motion off nothing is taken out and nothing reported.
    let tree = BlendTree::from_clip(skeleton.clone(), walk(0.8, 1.2)).unwrap();
    let mut animator = single_state(skeleton, Params::new(), tree);
    animator.update(0.4, &mut NoEvents).unwrap();
    assert_eq!(animator.root_step(), RootDelta::IDENTITY);
    assert!((animator.pose().joints()[0].translation.z - 0.6).abs() < 1e-6);
}

/// A lap that goes one unit forward while turning a quarter turn to the
/// left: four laps walk the outline of a square and come back.
fn corner() -> Arc<dyn ClipSource> {
    fn_clip(1, 1.0, |_, phase| {
        Transform::new(
            Vector3::new(0.0, 0.0, phase),
            Quaternion::from_axis_angle(Vector3::UP, FRAC_PI_2 * phase),
            Vector3::ONE,
        )
    })
}

#[test]
fn turning_root_motion_walks_a_square() {
    let clip = corner();
    let rm = RootMotion {
        joint: 0,
        translation: [true, false, true],
        rotation: RootRotation::Yaw,
    };
    // One lap: a unit forward, a quarter turn.
    let lap = rm.delta(clip.as_ref(), 0.0, 1.0, true);
    assert!(close(lap.translation, Vector3::new(0.0, 0.0, 1.0), 1e-6));
    assert!(same_rotation(
        lap.rotation,
        Quaternion::from_axis_angle(Vector3::UP, FRAC_PI_2),
        1e-6
    ));
    // Two laps: forward one, turn, forward one (now along x), turn.
    let two = rm.delta(clip.as_ref(), 0.0, 2.0, true);
    assert!(close(two.translation, Vector3::new(1.0, 0.0, 1.0), 1e-5));
    // Four laps, or four thousand: back at the start, facing as at the start.
    for laps in [4.0, 4000.0] {
        let round = rm.delta(clip.as_ref(), 0.0, laps, true);
        assert!(
            close(round.translation, Vector3::ZERO, 1e-3),
            "{laps}: {round:?}"
        );
        assert!(same_rotation(round.rotation, Quaternion::IDENTITY, 1e-5));
    }
    // A clip that does not loop stops at its end.
    let once = rm.delta(clip.as_ref(), 0.25, 9.0, false);
    assert!(close(
        once.point(Vector3::ZERO),
        rm.delta(clip.as_ref(), 0.25, 1.0, true).translation,
        1e-6
    ));
    assert_eq!(rm.delta(clip.as_ref(), 0.5, 0.5, true), RootDelta::IDENTITY);
    assert!(close(
        rm.delta_seconds(clip.as_ref(), 0.0, 2.0, true).translation,
        two.translation,
        1e-6
    ));

    // However an interval is cut up, its pieces chain to the whole.
    let mut rng = Rng::new(31);
    for _ in 0..200 {
        let from = rng.range(0.0, 3.0) as f64;
        let to = from + rng.range(0.0, 6.0) as f64;
        let whole = rm.delta(clip.as_ref(), from, to, true);
        let mut chained = RootDelta::IDENTITY;
        let mut at = from;
        while at < to {
            let next = (at + rng.range(0.01, 2.5) as f64).min(to);
            chained = chained.then(&rm.delta(clip.as_ref(), at, next, true));
            at = next;
        }
        assert!(close(chained.translation, whole.translation, 1e-4));
        assert!(same_rotation(chained.rotation, whole.rotation, 1e-5));
    }
}

/// The part taken out, followed by the part left in, is the root as it was.
#[test]
fn motion_and_residual_compose_back_to_the_root() {
    let mut rng = Rng::new(32);
    for trial in 0..300 {
        let root = random_transform(&mut rng);
        let rm = RootMotion {
            joint: 0,
            translation: [trial % 2 == 0, trial % 3 == 0, trial % 5 != 0],
            rotation: [RootRotation::None, RootRotation::Yaw, RootRotation::Full][trial % 3],
        };
        let motion = rm.motion_part(&root);
        let residual = rm.residual(&root);
        let back = Transform {
            translation: motion.point(residual.translation),
            rotation: motion.rotation.multiply(residual.rotation),
            scale: residual.scale,
        };
        assert!(same_transform(&back, &root, 1e-5));
        // The heading is a turn about the vertical and nothing else, and
        // what is left has no heading: its own twist about y is nil.
        if rm.rotation == RootRotation::Yaw {
            assert_eq!((motion.rotation.x, motion.rotation.z), (0.0, 0.0));
            let left = residual.rotation;
            assert!(left.y.abs() < 1e-5 * (1.0 + left.w.abs()) || left.w.abs() < 1e-3);
        }
        // An undone step is no step.
        let none = motion.then(&motion.inverse());
        assert!(close(none.translation, Vector3::ZERO, 1e-5));
        assert!(same_rotation(none.rotation, Quaternion::IDENTITY, 1e-6));
    }
}

#[test]
fn blended_clips_travel_at_the_blended_speed() {
    let skeleton = Arc::new(Skeleton::chain(2));
    let mut params = Params::new();
    let speed = params.add_float("speed", 0.5).unwrap();
    let mut tree = BlendTree::new(skeleton.clone());
    // A walk of 1 a lap, laps of 1 s; a run of 4 a lap, laps of 0.5 s.
    let a = tree.clip(walk(1.0, 1.0)).unwrap();
    let b = tree.clip(walk(0.5, 4.0)).unwrap();
    tree.blend_1d(speed, &[(0.0, a), (1.0, b)]).unwrap();
    let mut animator = single_state(skeleton, params, tree);
    animator
        .set_root_motion(Some(RootMotion::planar(0)))
        .unwrap();
    let mut z = 0.0;
    for _ in 0..300 {
        animator.update(0.02, &mut NoEvents).unwrap();
        z += animator.root_step().translation.z;
    }
    // Half and half: 2.5 a lap, laps of 0.75 s, for 6 s.
    assert!((z - 6.0 * 2.5 / 0.75).abs() < 1e-2, "{z}");
}

#[test]
fn root_motion_through_a_cross_fade_is_the_weighted_travel() {
    let skeleton = Arc::new(Skeleton::chain(2));
    let mut params = Params::new();
    let go = params.add_bool("go", true).unwrap();
    let mut m = StateMachine::new();
    // Standing still, then walking at 2 a second, over a 1 s linear fade.
    let stand = m.add_state(State::new(
        "stand",
        BlendTree::from_clip(skeleton.clone(), walk(1.0, 0.0)).unwrap(),
    ));
    let go_state = m.add_state(State::new(
        "walk",
        BlendTree::from_clip(skeleton.clone(), walk(1.0, 2.0)).unwrap(),
    ));
    m.add_transition(
        Transition::between(stand, go_state)
            .when(Condition::Bool(go, true))
            .fade(1.0),
    )
    .unwrap();
    for dt in [0.01f32, 0.1, 0.5, 2.0] {
        let mut animator = Animator::new(skeleton.clone(), params.clone());
        animator.add_layer(Layer::new(m.clone())).unwrap();
        animator
            .set_root_motion(Some(RootMotion::planar(0)))
            .unwrap();
        let mut z = 0.0;
        for _ in 0..((2.0 / dt).round() as usize) {
            animator.update(dt, &mut NoEvents).unwrap();
            z += animator.root_step().translation.z;
        }
        // Speed ramps from 0 to 2 over the first second (1 unit, the
        // integral of 2t), then holds at 2 for the second (2 units).
        assert!((z - 3.0).abs() < 1e-3, "dt {dt}: {z}");
    }
}

fn bits(pose: &Pose) -> Vec<u32> {
    pose.joints()
        .iter()
        .flat_map(|t| {
            let (p, q, s) = (t.translation, t.rotation, t.scale);
            [p.x, p.y, p.z, q.x, q.y, q.z, q.w, s.x, s.y, s.z]
        })
        .map(f32::to_bits)
        .collect()
}

/// A graph with a bit of everything, driven by a fixed script.
fn busy(seed: u64) -> (Vec<Vec<u32>>, Vec<Event>, Vec<[u32; 7]>) {
    let joints = 6;
    let skeleton = Arc::new(Skeleton::chain(joints));
    let mut rng = Rng::new(seed);
    let mut params = Params::new();
    let speed = params.add_float("speed", 0.0).unwrap();
    let turn = params.add_float("turn", 0.0).unwrap();
    let jump = params.add_trigger("jump").unwrap();
    let lean = params.add_float("lean", 0.3).unwrap();
    let hand = params
        .add_vector("hand", Vector3::new(0.5, 1.0, 0.5))
        .unwrap();

    let mut moving = |duration: f32| -> Arc<dyn ClipSource> {
        let (a, b) = (random_pose(&mut rng, joints), random_pose(&mut rng, joints));
        fn_clip(joints, duration, move |j, phase| {
            a[j].lerp(&b[j], (phase * 2.0 - 1.0).abs())
        })
    };
    let mut locomotion = BlendTree::new(skeleton.clone());
    let mut samples = Vec::new();
    for (i, p) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (-1.0, 0.3), (0.4, -1.0)]
        .iter()
        .enumerate()
    {
        let node = locomotion.clip(moving(0.6 + 0.2 * i as f32)).unwrap();
        locomotion
            .add_event(node, 0.1 * (i + 1) as f32, i as u32)
            .unwrap();
        samples.push((threers_math::Vector2::new(p.0, p.1), node));
    }
    let space = locomotion.blend_2d(speed, turn, &samples).unwrap();
    let delta = AdditiveClip::from_frame(moving(1.3), 0.0);
    let delta = locomotion.clip(Arc::new(delta)).unwrap();
    let leaned = locomotion
        .additive(space, delta, Weight::Param(lean), None)
        .unwrap();
    locomotion
        .two_bone_ik(leaned, TwoBoneIk::new(1, 2, 4, hand))
        .unwrap();
    let mut air = BlendTree::new(skeleton.clone());
    let node = air.clip(moving(0.5)).unwrap();
    air.add_event(node, 0.5, 100).unwrap();

    let mut m = StateMachine::new();
    let ground = m.add_state(State::new("ground", locomotion));
    let jumping = m.add_state(State::new("jump", air).looping(false));
    m.add_transition(
        Transition::between(ground, jumping)
            .when(Condition::Trigger(jump))
            .fade(0.15)
            .curve(threers_math::easing::Easing::SineInOut),
    )
    .unwrap();
    m.add_transition(
        Transition::between(jumping, ground)
            .exit_time(0.8)
            .fade(0.2),
    )
    .unwrap();
    let mut animator = Animator::new(skeleton, params);
    animator.add_layer(Layer::new(m)).unwrap();
    animator
        .set_root_motion(Some(RootMotion::planar(0)))
        .unwrap();

    let mut script = Rng::new(99);
    let mut poses = Vec::new();
    let mut events = Vec::new();
    let mut steps = Vec::new();
    let mut buffer = EventBuffer::new(64);
    for frame in 0..400 {
        animator
            .params_mut()
            .set_float(speed, script.range(-1.5, 1.5))
            .unwrap();
        animator
            .params_mut()
            .set_float(turn, script.range(-1.5, 1.5))
            .unwrap();
        if frame % 37 == 5 {
            animator.params_mut().set_trigger(jump).unwrap();
        }
        buffer.clear();
        animator
            .update(script.range(0.0, 0.2), &mut buffer)
            .unwrap();
        poses.push(bits(animator.pose()));
        events.extend_from_slice(buffer.events());
        let s = animator.root_step();
        let (t, r) = (s.translation, s.rotation);
        steps.push([t.x, t.y, t.z, r.x, r.y, r.z, r.w].map(f32::to_bits));
        for joint in animator.pose().joints() {
            assert!(unit_length(joint.rotation));
            assert!(joint.translation.length().is_finite());
        }
    }
    (poses, events, steps)
}

#[test]
fn the_same_graph_driven_the_same_way_gives_the_same_bits() {
    let first = busy(5);
    let second = busy(5);
    assert!(first.0 == second.0, "poses differ");
    assert_eq!(first.1, second.1);
    assert_eq!(first.2, second.2);
    // It did something: both states' events were seen.
    assert!(first.1.iter().any(|e| e.id == 100));
    assert!(first.1.iter().any(|e| e.id < 5));
    // And a different graph gives different poses, so the comparison above
    // is not comparing constants.
    assert!(busy(6).0 != first.0);
}
