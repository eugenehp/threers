//! Two-bone IK and look-at, against the geometry they promise.

mod common;
use common::*;
use std::sync::Arc;
use threers_animgraph::*;
use threers_math::{Quaternion, Rng, Vector3};

/// A body joint, then shoulder, elbow, wrist and a finger, with a twist
/// joint between elbow and wrist: 0 body, 1 shoulder, 2 elbow, 3 forearm
/// twist, 4 wrist, 5 finger.
fn arm() -> Skeleton {
    Skeleton::new(vec![None, Some(0), Some(1), Some(2), Some(3), Some(4)]).unwrap()
}

const SHOULDER: usize = 1;
const ELBOW: usize = 2;
const WRIST: usize = 4;

/// A random arm pose: every joint turned at random, bones of random
/// lengths, the body moved, turned and uniformly scaled.
fn random_arm(rng: &mut Rng) -> Pose {
    let mut joints = Vec::new();
    for j in 0..6 {
        let scale = if j == 0 { rng.range(0.6, 1.6) } else { 1.0 };
        joints.push(Transform::new(
            Vector3::new(
                rng.range(-0.3, 0.3),
                rng.range(0.2, 0.8),
                rng.range(-0.3, 0.3),
            ),
            random_rotation(rng),
            Vector3::ONE * scale,
        ));
    }
    Pose::from_joints(joints)
}

fn positions(sk: &Skeleton, pose: &Pose) -> (Vector3, Vector3, Vector3) {
    (
        sk.model_position(pose, SHOULDER).unwrap(),
        sk.model_position(pose, ELBOW).unwrap(),
        sk.model_position(pose, WRIST).unwrap(),
    )
}

#[test]
fn reaches_every_reachable_target() {
    let sk = arm();
    let ik = TwoBoneIk::new(SHOULDER, ELBOW, WRIST, ParamId(0));
    let mut rng = Rng::new(21);
    for trial in 0..500 {
        let mut pose = random_arm(&mut rng);
        let before = pose.clone();
        let (a, b, c) = positions(&sk, &pose);
        let (upper, lower) = (a.distance_to(b), b.distance_to(c));
        // Anywhere in the shell the wrist can reach, edges included now and then.
        let (near, far) = ((upper - lower).abs(), upper + lower);
        let distance = match trial % 10 {
            0 => far,
            1 => near.max(0.01),
            _ => rng.range(near + 0.01 * far, 0.99 * far),
        };
        let target = a + rng.on_sphere() * distance;
        ik.solve(&sk, &mut pose, target, None, 1.0).unwrap();
        let (a2, b2, c2) = positions(&sk, &pose);
        assert!(
            c2.distance_to(target) < 1e-4,
            "trial {trial}: wrist {c2:?}, target {target:?}, off by {}",
            c2.distance_to(target)
        );
        // The shoulder stays put and the bones keep their lengths.
        assert!(a2.distance_to(a) < 1e-6);
        assert!((a2.distance_to(b2) - upper).abs() < 1e-5);
        assert!((b2.distance_to(c2) - lower).abs() < 1e-5);
        // Only the shoulder's and the elbow's rotations were touched.
        for j in 0..6 {
            let (now, was) = (pose.joints()[j], before.joints()[j]);
            assert_eq!(now.translation, was.translation);
            assert_eq!(now.scale, was.scale);
            if j != SHOULDER && j != ELBOW {
                assert_eq!(now.rotation, was.rotation);
            }
            assert!(unit_length(now.rotation));
        }
    }
}

#[test]
fn points_straight_at_what_it_cannot_reach() {
    let sk = arm();
    let ik = TwoBoneIk::new(SHOULDER, ELBOW, WRIST, ParamId(0));
    let mut rng = Rng::new(22);
    for _ in 0..200 {
        let mut pose = random_arm(&mut rng);
        let (a, b, c) = positions(&sk, &pose);
        let (upper, lower) = (a.distance_to(b), b.distance_to(c));
        let dir = rng.on_sphere();
        let target = a + dir * (upper + lower) * rng.range(1.05, 20.0);
        ik.solve(&sk, &mut pose, target, None, 1.0).unwrap();
        let (_, b2, c2) = positions(&sk, &pose);
        // Elbow and wrist both on the line to the target, at the bones' lengths.
        assert!(b2.distance_to(a + dir * upper) < 1e-4);
        assert!(c2.distance_to(a + dir * (upper + lower)) < 1e-4);
    }
}

#[test]
fn the_elbow_bends_toward_the_pole() {
    let sk = arm();
    let ik = TwoBoneIk::new(SHOULDER, ELBOW, WRIST, ParamId(0));
    let mut rng = Rng::new(23);
    for _ in 0..200 {
        let mut pose = random_arm(&mut rng);
        let (a, b, c) = positions(&sk, &pose);
        let reach = a.distance_to(b) + b.distance_to(c);
        let near = (a.distance_to(b) - b.distance_to(c)).abs();
        let dir = rng.on_sphere();
        let target = a + dir * rng.range(near + 0.1 * reach, 0.9 * reach);
        let pole = a + rng.on_sphere() * 3.0;
        // The pole's side of the line from shoulder to target.
        let side = (pole - a) - dir * (pole - a).dot(dir);
        if side.length() < 0.3 {
            continue;
        }
        ik.solve(&sk, &mut pose, target, Some(pole), 1.0).unwrap();
        let (_, b2, c2) = positions(&sk, &pose);
        assert!(c2.distance_to(target) < 1e-4);
        let elbow = (b2 - a) - dir * (b2 - a).dot(dir);
        // In the plane of shoulder, target and pole, on the pole's side.
        assert!(elbow.dot(side) > 0.0);
        assert!(elbow.cross(side).length() < 1e-4 * side.length());
    }
}

#[test]
fn stretch_reaches_further_up_to_its_limit() {
    let sk = arm();
    let mut ik = TwoBoneIk::new(SHOULDER, ELBOW, WRIST, ParamId(0));
    ik.max_stretch = 1.5;
    let mut rng = Rng::new(24);
    for _ in 0..200 {
        let mut pose = random_arm(&mut rng);
        let (a, b, c) = positions(&sk, &pose);
        let reach = a.distance_to(b) + b.distance_to(c);
        let dir = rng.on_sphere();
        // Within the stretch: reached.
        let mut near = pose.clone();
        let target = a + dir * reach * rng.range(1.02, 1.48);
        ik.solve(&sk, &mut near, target, None, 1.0).unwrap();
        assert!(sk.model_position(&near, WRIST).unwrap().distance_to(target) < 1e-4);
        // Beyond it: straight, at one and a half times the arm's length.
        let target = a + dir * reach * 4.0;
        ik.solve(&sk, &mut pose, target, None, 1.0).unwrap();
        let wrist = sk.model_position(&pose, WRIST).unwrap();
        assert!(wrist.distance_to(a + dir * reach * 1.5) < 2e-4);
    }
}

#[test]
fn weight_scales_the_solve_and_bad_chains_are_refused() {
    let sk = arm();
    let ik = TwoBoneIk::new(SHOULDER, ELBOW, WRIST, ParamId(0));
    let mut rng = Rng::new(25);
    let pose = random_arm(&mut rng);
    let target = Vector3::new(0.3, 0.9, 0.2);
    let mut none = pose.clone();
    ik.solve(&sk, &mut none, target, None, 0.0).unwrap();
    assert_eq!(none, pose);
    // More weight, nearer the target.
    let gap = |w: f32| {
        let mut p = pose.clone();
        ik.solve(&sk, &mut p, target, None, w).unwrap();
        sk.model_position(&p, WRIST).unwrap().distance_to(target)
    };
    assert!(gap(0.0) > gap(0.5) && gap(0.5) > gap(1.0));
    // A target that is not a point leaves the pose alone.
    let mut odd = pose.clone();
    ik.solve(&sk, &mut odd, Vector3::new(f32::NAN, 0.0, 0.0), None, 1.0)
        .unwrap();
    assert_eq!(odd, pose);

    let backwards = TwoBoneIk::new(WRIST, ELBOW, SHOULDER, ParamId(0));
    assert_eq!(
        backwards
            .solve(&sk, &mut pose.clone(), target, None, 1.0)
            .unwrap_err(),
        AnimError::NotAncestor {
            ancestor: WRIST,
            joint: ELBOW
        }
    );
    let missing = TwoBoneIk::new(SHOULDER, ELBOW, 17, ParamId(0));
    assert_eq!(
        missing
            .solve(&sk, &mut pose.clone(), target, None, 1.0)
            .unwrap_err(),
        AnimError::JointOutOfRange {
            joint: 17,
            joints: 6
        }
    );
    assert_eq!(
        ik.solve(&sk, &mut Pose::new(2), target, None, 1.0)
            .unwrap_err(),
        AnimError::JointCount {
            expected: 6,
            found: 2
        }
    );
}

#[test]
fn look_at_points_the_axis_at_the_target() {
    let sk = arm();
    let mut rng = Rng::new(26);
    for _ in 0..300 {
        let mut pose = random_arm(&mut rng);
        let joint = 1 + rng.below(5);
        let axis = rng.on_sphere();
        let origin = sk.model_position(&pose, joint).unwrap();
        let target = origin + rng.on_sphere() * rng.range(0.5, 5.0);
        let wanted = (target - origin).normalize();
        let was = sk.model_rotation(&pose, joint).unwrap() * axis;

        // Limited: turned by exactly the limit, toward the target.
        let limit = 0.3;
        let apart = was.dot(wanted).clamp(-1.0, 1.0).acos();
        let mut limited = pose.clone();
        let mut look = LookAt::new(joint, axis, ParamId(0));
        look.max_angle = Some(limit);
        look.solve(&sk, &mut limited, target, 1.0).unwrap();
        let now = sk.model_rotation(&limited, joint).unwrap() * axis;
        if apart > limit + 0.01 && apart < 3.0 {
            assert!((was.dot(now).clamp(-1.0, 1.0).acos() - limit).abs() < 1e-3);
            assert!((now.dot(wanted).clamp(-1.0, 1.0).acos() - (apart - limit)).abs() < 1e-3);
        }

        // Unlimited: all the way.
        look.max_angle = None;
        look.solve(&sk, &mut pose, target, 1.0).unwrap();
        let now = sk.model_rotation(&pose, joint).unwrap() * axis;
        assert!(now.distance_to(wanted) < 1e-4, "{now:?} vs {wanted:?}");
        // The joint has not moved, so it is still looking from the same place.
        assert!(sk.model_position(&pose, joint).unwrap().distance_to(origin) < 1e-6);
    }
    let look = LookAt::new(1, Vector3::ZERO, ParamId(0));
    assert!(look
        .solve(&sk, &mut Pose::new(6), Vector3::UP, 1.0)
        .is_err());
}

#[test]
fn as_nodes_and_as_post_processes_they_read_their_targets_from_parameters() {
    let sk = Arc::new(arm());
    let mut rng = Rng::new(27);
    let pose = random_arm(&mut rng);
    let (a, b, c) = positions(&sk, &pose);
    let reach = a.distance_to(b) + b.distance_to(c);
    let target = a + Vector3::new(0.6, 0.0, 0.8) * (0.7 * reach);
    let sight = Vector3::new(3.0, 2.0, -1.0);

    let mut params = Params::new();
    let hand = params.add_vector("hand", target).unwrap();
    let eye = params.add_vector("eye", sight).unwrap();
    let amount = params.add_float("amount", 1.0).unwrap();
    let mut ik = TwoBoneIk::new(SHOULDER, ELBOW, WRIST, hand);
    ik.weight = Weight::Param(amount);
    let look = LookAt::new(5, Vector3::FORWARD, eye);

    // In a tree.
    let mut tree = BlendTree::new(sk.clone());
    let clip = tree.clip(still(pose.joints().to_vec(), 1.0)).unwrap();
    let solved = tree.two_bone_ik(clip, ik).unwrap();
    tree.look_at(solved, look).unwrap();
    tree.check_params(&params).unwrap();
    let mut out = Pose::new(6);
    tree.evaluate_into(&params, 0.0, true, &mut out).unwrap();
    assert!(sk.model_position(&out, WRIST).unwrap().distance_to(target) < 1e-4);
    let finger = sk.model_position(&out, 5).unwrap();
    let facing = sk.model_rotation(&out, 5).unwrap() * Vector3::FORWARD;
    assert!(facing.distance_to((sight - finger).normalize()) < 1e-4);

    // After the layers of an animator: the same pose.
    let mut machine = StateMachine::new();
    let plain = BlendTree::from_clip(sk.clone(), still(pose.joints().to_vec(), 1.0)).unwrap();
    machine.add_state(State::new("pose", plain));
    let mut animator = Animator::new(sk.clone(), params);
    animator.add_layer(Layer::new(machine)).unwrap();
    animator.add_post(PostProcess::TwoBoneIk(ik)).unwrap();
    animator.add_post(PostProcess::LookAt(look)).unwrap();
    animator.update(0.1, &mut NoEvents).unwrap();
    assert_eq!(animator.pose(), &out);
    // The weight parameter turns the IK off; the look-at still applies.
    animator.params_mut().set_float(amount, 0.0).unwrap();
    animator.update(0.1, &mut NoEvents).unwrap();
    for j in 0..5 {
        assert_eq!(animator.pose().joints()[j], pose.joints()[j]);
    }
    // A target of the wrong type is refused when the node is added.
    let wrong = TwoBoneIk::new(SHOULDER, ELBOW, WRIST, amount);
    assert_eq!(
        animator
            .add_post(PostProcess::TwoBoneIk(wrong))
            .unwrap_err(),
        AnimError::ParamType {
            id: amount,
            expected: ParamKind::Vector,
            found: ParamKind::Float
        }
    );
    let _ = Quaternion::IDENTITY;
}
