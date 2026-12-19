//! Blending poses: against closed forms and exact identities.

mod common;
use common::*;
use std::sync::Arc;
use threers_animgraph::*;
use threers_math::{Quaternion, Rng, Vector3};

#[test]
fn blending_a_pose_with_itself_changes_nothing() {
    let mut rng = Rng::new(1);
    for _ in 0..50 {
        let pose = Pose::from_joints(random_pose(&mut rng, 12));
        let mut out = Pose::new(12);
        let (wa, wb) = (rng.range(0.01, 1.0), rng.range(0.01, 1.0));
        out.blend(&[&pose, &pose], &[wa, wb]).unwrap();
        for (o, p) in out.joints().iter().zip(pose.joints()) {
            assert!(same_transform(o, p, 1e-5), "{o:?} vs {p:?}");
            assert!(unit_length(o.rotation));
        }
        // And a three-way blend of the same pose written with both signs.
        let mut flipped = pose.clone();
        for t in flipped.joints_mut() {
            let q = t.rotation;
            t.rotation = Quaternion::new(-q.x, -q.y, -q.z, -q.w);
        }
        out.blend(&[&pose, &flipped, &pose], &[0.2, 0.5, 0.3])
            .unwrap();
        for (o, p) in out.joints().iter().zip(pose.joints()) {
            assert!(same_transform(o, p, 1e-5));
        }
    }
}

#[test]
fn a_weight_of_one_returns_that_pose_bit_for_bit() {
    let mut rng = Rng::new(2);
    let a = Pose::from_joints(random_pose(&mut rng, 9));
    let b = Pose::from_joints(random_pose(&mut rng, 9));
    let mut out = Pose::new(9);
    out.blend(&[&a, &b], &[1.0, 0.0]).unwrap();
    assert_eq!(out, a);
    out.blend(&[&a, &b], &[0.0, 1.0]).unwrap();
    assert_eq!(out, b);
    // Unnormalised weights: all of the weight on one pose is still that pose.
    out.blend(&[&a, &b], &[3.5, 0.0]).unwrap();
    assert_eq!(out, a);
    out.lerp(&a, &b, 0.0).unwrap();
    assert_eq!(out, a);
    out.lerp(&a, &b, 1.0).unwrap();
    assert_eq!(out, b);

    // The same through a blend node of a tree.
    let skeleton = Arc::new(Skeleton::flat(9));
    let mut params = Params::new();
    let wa = params.add_float("a", 1.0).unwrap();
    let wb = params.add_float("b", 0.0).unwrap();
    let mut tree = BlendTree::new(skeleton);
    let na = tree.clip(still(a.joints().to_vec(), 1.0)).unwrap();
    let nb = tree.clip(still(b.joints().to_vec(), 2.0)).unwrap();
    tree.blend(&[(na, Weight::Param(wa)), (nb, Weight::Param(wb))])
        .unwrap();
    assert_eq!(tree.evaluate(&params, 0.3, true), a.joints());
    params.set_float(wa, 0.0).unwrap();
    params.set_float(wb, 0.25).unwrap();
    assert_eq!(tree.evaluate(&params, 0.3, true), b.joints());
    // Every weight zero: the first input, whole.
    params.set_float(wb, 0.0).unwrap();
    assert_eq!(tree.evaluate(&params, 0.3, true), a.joints());
}

#[test]
fn quaternion_blends_are_unit_and_take_the_short_way() {
    let mut rng = Rng::new(3);
    for trial in 0..500 {
        let a = random_rotation(&mut rng);
        let mut b = random_rotation(&mut rng);
        if trial % 2 == 0 {
            // The same rotation, written on the far side of the sphere.
            b = Quaternion::new(-b.x, -b.y, -b.z, -b.w);
        }
        let apart = angle_between(a, b);
        for t in [0.1, 0.25, 0.5, 0.75, 0.9] {
            let q = nlerp(a, b, t);
            assert!(unit_length(q), "{q:?}");
            // On the short arc every point is no further from either end
            // than the ends are from each other; on the long arc the middle
            // is further from both.
            assert!(angle_between(a, q) <= apart + 1e-3);
            assert!(angle_between(q, b) <= apart + 1e-3);
            // The angles from the two ends add up to the whole arc: the
            // blend is on the great arc between them, not off to a side.
            assert!((angle_between(a, q) + angle_between(q, b) - apart).abs() < 2e-3);
        }
        // Halfway, a normalised lerp and a slerp are the same rotation.
        assert!(same_rotation(nlerp(a, b, 0.5), a.slerp(b, 0.5), 1e-5));

        // The pose blend does the same.
        let pa = Pose::from_joints(vec![Transform::from_rotation(a)]);
        let pb = Pose::from_joints(vec![Transform::from_rotation(b)]);
        let mut out = Pose::new(1);
        out.blend(&[&pa, &pb], &[1.0, 1.0]).unwrap();
        assert!(unit_length(out.joints()[0].rotation));
        assert!(same_rotation(
            out.joints()[0].rotation,
            a.slerp(b, 0.5),
            1e-5
        ));
    }
}

/// Rotations about one axis by angles within a half turn of each other blend
/// to a rotation about that axis by the angle of the weighted sum of the
/// half-angle unit vectors: a closed form for any number of inputs.
#[test]
fn n_way_blend_matches_the_closed_form() {
    let mut rng = Rng::new(4);
    for _ in 0..100 {
        let n = 2 + rng.below(5);
        let axis = rng.on_sphere();
        let mut poses = Vec::new();
        let mut weights = Vec::new();
        let (mut sx, mut sy, mut total) = (0.0f64, 0.0f64, 0.0f64);
        let mut mean = [0.0f64; 3];
        for _ in 0..n {
            let angle = rng.range(-1.2, 1.2);
            let w = rng.range(0.05, 1.0);
            let t = Vector3::new(
                rng.range(-3.0, 3.0),
                rng.range(-3.0, 3.0),
                rng.range(-3.0, 3.0),
            );
            sx += w as f64 * (angle as f64 / 2.0).cos();
            sy += w as f64 * (angle as f64 / 2.0).sin();
            total += w as f64;
            for (m, v) in mean.iter_mut().zip(t.to_array()) {
                *m += w as f64 * v as f64;
            }
            poses.push(Pose::from_joints(vec![Transform::new(
                t,
                Quaternion::from_axis_angle(axis, angle),
                Vector3::ONE,
            )]));
            weights.push(w);
        }
        let refs: Vec<&Pose> = poses.iter().collect();
        let mut out = Pose::new(1);
        out.blend(&refs, &weights).unwrap();
        let got = out.joints()[0];
        let expected = Quaternion::from_axis_angle(axis, (2.0 * sy.atan2(sx)) as f32);
        assert!(same_rotation(got.rotation, expected, 1e-5));
        assert!(unit_length(got.rotation));
        let mean = Vector3::new(
            (mean[0] / total) as f32,
            (mean[1] / total) as f32,
            (mean[2] / total) as f32,
        );
        assert!(close(got.translation, mean, 1e-5));
        assert!(close(got.scale, Vector3::ONE, 1e-5));
    }
}

#[test]
fn additive_delta_round_trips_and_scales() {
    let mut rng = Rng::new(5);
    let reference = Pose::from_joints(random_pose(&mut rng, 8));
    let target = Pose::from_joints(random_pose(&mut rng, 8));
    let mut delta = Pose::new(8);
    delta.delta(&reference, &target).unwrap();

    // The whole delta on the reference is the target.
    let mut out = reference.clone();
    out.add(&delta, 1.0, None).unwrap();
    for (o, t) in out.joints().iter().zip(target.joints()) {
        assert!(same_transform(o, t, 1e-4), "{o:?} vs {t:?}");
    }
    // None of it is the reference, untouched.
    let mut out = reference.clone();
    out.add(&delta, 0.0, None).unwrap();
    assert_eq!(out, reference);
    // Half of it moves the translation half way.
    let mut out = reference.clone();
    out.add(&delta, 0.5, None).unwrap();
    for ((o, r), t) in out
        .joints()
        .iter()
        .zip(reference.joints())
        .zip(target.joints())
    {
        assert!(close(
            o.translation,
            r.translation.lerp(t.translation, 0.5),
            1e-5
        ));
        assert!(unit_length(o.rotation));
    }
    // Under a mask only the masked joints move.
    let mask = JointMask::from_joints(8, &[2, 5]).unwrap();
    let mut out = reference.clone();
    out.add(&delta, 1.0, Some(&mask)).unwrap();
    for j in 0..8 {
        if j == 2 || j == 5 {
            assert!(same_transform(&out.joints()[j], &target.joints()[j], 1e-4));
        } else {
            assert_eq!(out.joints()[j], reference.joints()[j]);
        }
    }
}

#[test]
fn additive_and_masked_nodes() {
    let mut rng = Rng::new(6);
    let joints = 6;
    let skeleton = Arc::new(Skeleton::chain(joints));
    let base = random_pose(&mut rng, joints);
    let lean = random_pose(&mut rng, joints);
    let wave = random_pose(&mut rng, joints);
    let mut params = Params::new();
    let amount = params.add_float("amount", 1.0).unwrap();

    // A lean authored over "base", laid back over "base": the lean itself.
    let mut tree = BlendTree::new(skeleton.clone());
    let nb = tree.clip(still(base.clone(), 1.0)).unwrap();
    let delta =
        AdditiveClip::new(still(lean.clone(), 1.0), base.clone()).expect("matching joint counts");
    let nd = tree.clip(Arc::new(delta)).unwrap();
    tree.additive(nb, nd, Weight::Param(amount), None).unwrap();
    for (o, l) in tree.evaluate(&params, 0.0, true).iter().zip(&lean) {
        assert!(same_transform(o, l, 1e-4));
    }
    params.set_float(amount, 0.0).unwrap();
    assert_eq!(tree.evaluate(&params, 0.0, true), &base[..]);

    // A wave masked to joint 3 and below: those joints are the wave's, the
    // rest the base's, exactly.
    params.set_float(amount, 1.0).unwrap();
    let mask = skeleton.subtree_mask(3).unwrap();
    assert_eq!(mask.weights(), &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
    let mut tree = BlendTree::new(skeleton.clone());
    let nb = tree.clip(still(base.clone(), 1.0)).unwrap();
    let nw = tree.clip(still(wave.clone(), 1.0)).unwrap();
    tree.masked(nb, nw, Weight::Param(amount), mask).unwrap();
    let out = tree.evaluate(&params, 0.0, true).to_vec();
    assert_eq!(&out[..3], &base[..3]);
    assert_eq!(&out[3..], &wave[3..]);
    // At half weight the masked joints are half way.
    params.set_float(amount, 0.5).unwrap();
    let out = tree.evaluate(&params, 0.0, true).to_vec();
    assert_eq!(&out[..3], &base[..3]);
    for j in 3..joints {
        assert!(close(
            out[j].translation,
            base[j].translation.lerp(wave[j].translation, 0.5),
            1e-5
        ));
        assert!(same_rotation(
            out[j].rotation,
            base[j].rotation.slerp(wave[j].rotation, 0.5),
            1e-5
        ));
    }
}

#[test]
fn layers_blend_by_weight_and_mask() {
    let joints = 4;
    let skeleton = Arc::new(Skeleton::chain(joints));
    let mut rng = Rng::new(7);
    let legs = random_pose(&mut rng, joints);
    let arms = random_pose(&mut rng, joints);
    let mut params = Params::new();
    let weight = params.add_float("upper", 1.0).unwrap();
    let machine = |pose: &Vec<Transform>| {
        let mut m = StateMachine::new();
        let tree = BlendTree::from_clip(skeleton.clone(), still(pose.clone(), 1.0)).unwrap();
        m.add_state(State::new("s", tree));
        m
    };
    let mut animator = Animator::new(skeleton.clone(), params);
    animator.add_layer(Layer::new(machine(&legs))).unwrap();
    let mask = JointMask::new(vec![0.0, 0.0, 1.0, 0.5]).unwrap();
    animator
        .add_layer(
            Layer::new(machine(&arms))
                .weight(Weight::Param(weight))
                .mask(mask),
        )
        .unwrap();
    animator.update(0.1, &mut NoEvents).unwrap();
    let out = animator.pose().joints().to_vec();
    assert_eq!(&out[..2], &legs[..2]);
    assert_eq!(out[2], arms[2]);
    assert!(close(
        out[3].translation,
        legs[3].translation.lerp(arms[3].translation, 0.5),
        1e-5
    ));
    animator.params_mut().set_float(weight, 0.0).unwrap();
    animator.update(0.1, &mut NoEvents).unwrap();
    assert_eq!(animator.pose().joints(), &legs[..]);
}

#[test]
fn an_additive_layer_lays_its_deltas_over_the_layers_below() {
    let joints = 4;
    let skeleton = Arc::new(Skeleton::chain(joints));
    let mut rng = Rng::new(8);
    let base = random_pose(&mut rng, joints);
    let reference = random_pose(&mut rng, joints);
    let leaning = random_pose(&mut rng, joints);
    let mut params = Params::new();
    let amount = params.add_float("amount", 1.0).unwrap();
    let mut lower = StateMachine::new();
    lower.add_state(State::new(
        "base",
        BlendTree::from_clip(skeleton.clone(), still(base.clone(), 1.0)).unwrap(),
    ));
    let delta = AdditiveClip::new(still(leaning.clone(), 1.0), reference.clone()).unwrap();
    let mut upper = StateMachine::new();
    upper.add_state(State::new(
        "lean",
        BlendTree::from_clip(skeleton.clone(), Arc::new(delta)).unwrap(),
    ));
    let mut animator = Animator::new(skeleton, params);
    animator.add_layer(Layer::new(lower)).unwrap();
    animator
        .add_layer(
            Layer::new(upper)
                .mode(LayerMode::Additive)
                .weight(Weight::Param(amount)),
        )
        .unwrap();
    animator.update(0.1, &mut NoEvents).unwrap();
    // What the pose arithmetic gives for the same delta over the same base.
    let mut d = Pose::new(joints);
    d.delta(
        &Pose::from_joints(reference.clone()),
        &Pose::from_joints(leaning.clone()),
    )
    .unwrap();
    let mut expected = Pose::from_joints(base.clone());
    expected.add(&d, 1.0, None).unwrap();
    for j in 0..joints {
        let got = animator.pose().joints()[j];
        assert!(same_transform(&got, &expected.joints()[j], 1e-5));
        // The offset between reference and lean, moved onto the base.
        let offset = leaning[j].translation - reference[j].translation;
        assert!(close(got.translation, base[j].translation + offset, 1e-5));
        let turn = reference[j]
            .rotation
            .conjugate()
            .multiply(leaning[j].rotation);
        assert!(same_rotation(
            got.rotation,
            base[j].rotation.multiply(turn),
            1e-5
        ));
    }
    animator.params_mut().set_float(amount, 0.0).unwrap();
    animator.update(0.1, &mut NoEvents).unwrap();
    assert_eq!(animator.pose().joints(), &base[..]);
}

#[test]
fn keyframe_clip_interpolates_and_holds_its_ends() {
    let q = |deg: f32| Quaternion::from_axis_angle(Vector3::UP, deg.to_radians());
    let key = |t: f32, x: f32, deg: f32| {
        Key::new(
            t,
            Transform::new(Vector3::new(x, 0.0, 0.0), q(deg), Vector3::ONE),
        )
    };
    let clip = KeyframeClip::new(2, 2.0)
        .unwrap()
        .with_track(0, vec![key(0.5, 1.0, 0.0), key(1.5, 3.0, 90.0)])
        .unwrap();
    // Before the first key and after the last, the key itself.
    assert_eq!(clip.sample_joint(0, 0.0).translation.x, 1.0);
    assert_eq!(clip.sample_joint(0, 2.0).translation.x, 3.0);
    // Between them, a straight line and a steady turn.
    let mid = clip.sample_joint(0, 0.75);
    assert!((mid.translation.x - 1.5).abs() < 1e-6);
    assert!(same_rotation(mid.rotation, q(22.5), 1e-6));
    // A joint with no keys, and a joint that is not there, sit at identity.
    assert_eq!(clip.sample_joint(1, 1.0), Transform::IDENTITY);
    assert_eq!(clip.sample_joint(7, 1.0), Transform::IDENTITY);
    // Looping wraps the time.
    let mut a = [Transform::IDENTITY; 2];
    let mut b = [Transform::IDENTITY; 2];
    clip.sample_looping(2.75, &mut a);
    clip.sample(0.75, &mut b);
    assert_eq!(a, b);
    assert_eq!(wrap_time(-0.25, 2.0), 1.75);

    // What a clip refuses.
    assert_eq!(
        KeyframeClip::new(1, 0.0).unwrap_err(),
        AnimError::BadDuration
    );
    let mut clip = KeyframeClip::new(1, 1.0).unwrap();
    assert_eq!(
        clip.set_track(0, vec![key(0.5, 0.0, 0.0), key(0.5, 1.0, 0.0)])
            .unwrap_err(),
        AnimError::KeyOrder { index: 1 }
    );
    assert_eq!(
        clip.set_track(0, vec![key(1.5, 0.0, 0.0)]).unwrap_err(),
        AnimError::KeyOrder { index: 0 }
    );
    assert_eq!(
        clip.set_track(3, vec![]).unwrap_err(),
        AnimError::JointOutOfRange {
            joint: 3,
            joints: 1
        }
    );
    assert!(matches!(
        clip.set_track(0, vec![key(f32::NAN, 0.0, 0.0)]),
        Err(AnimError::NonFinite { .. })
    ));
}

#[test]
fn mismatched_inputs_are_errors_not_panics() {
    let a = Pose::new(3);
    let b = Pose::new(4);
    let mut out = Pose::new(3);
    assert_eq!(
        out.blend(&[&a, &b], &[0.5, 0.5]).unwrap_err(),
        AnimError::JointCount {
            expected: 3,
            found: 4
        }
    );
    assert_eq!(
        out.blend(&[&a], &[0.5, 0.5]).unwrap_err(),
        AnimError::WeightCount {
            expected: 1,
            found: 2
        }
    );
    assert_eq!(
        out.blend(&[&a, &a], &[0.0, -1.0]).unwrap_err(),
        AnimError::ZeroWeights
    );
    assert_eq!(out.blend(&[], &[]).unwrap_err(), AnimError::Empty);
    assert!(JointMask::new(vec![f32::NAN]).is_err());
    assert_eq!(
        Skeleton::new(vec![Some(1), None]).unwrap_err(),
        AnimError::ParentOrder { joint: 0 }
    );

    let skeleton = Arc::new(Skeleton::flat(3));
    let mut tree = BlendTree::new(skeleton);
    assert_eq!(
        tree.clip(still_x(0.0, 1.0)).unwrap_err(),
        AnimError::JointCount {
            expected: 3,
            found: 1
        }
    );
    assert_eq!(tree.blend(&[]).unwrap_err(), AnimError::Empty);
    assert_eq!(
        tree.blend(&[(NodeId(5), Weight::Constant(1.0))])
            .unwrap_err(),
        AnimError::UnknownNode { node: 5 }
    );
    // Errors print.
    assert!(!AnimError::ZeroWeights.to_string().is_empty());
}
