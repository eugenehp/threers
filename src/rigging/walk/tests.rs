use super::*;
use crate::rigging::Joint;

fn biped() -> Rig {
    Rig::new(vec![
        Joint::new("Hips", None, [0.0, 1.0, 0.0]),
        Joint::new("LeftUpLeg", Some(0), [0.1, 0.9, 0.0]),
        Joint::new("LeftLeg", Some(1), [0.1, 0.5, 0.03]),
        Joint::new("LeftFoot", Some(2), [0.1, 0.1, 0.0]),
        Joint::new("RightUpLeg", Some(0), [-0.1, 0.9, 0.0]),
        Joint::new("RightLeg", Some(4), [-0.1, 0.5, 0.03]),
        Joint::new("RightFoot", Some(5), [-0.1, 0.1, 0.0]),
        Joint::new("Spine", Some(0), [0.0, 1.3, 0.0]),
    ])
    .unwrap()
}

/// Where every joint is with a pose on, by turning each against its parent.
fn posed(rig: &Rig, root: usize, pose: &WalkPose) -> Vec<Vector3> {
    let joints = rig.joints();
    let mut turn = vec![Quaternion::new(0.0, 0.0, 0.0, 1.0); joints.len()];
    let mut at = vec![Vector3::ZERO; joints.len()];
    for (i, j) in joints.iter().enumerate() {
        let own = pose.turns.iter().find(|t| t.0 == i).map(|t| t.1);
        let own = own.unwrap_or(Quaternion::new(0.0, 0.0, 0.0, 1.0));
        match j.parent {
            Some(p) => {
                let offset = v(j.at) - v(joints[p].at);
                at[i] = at[p] + offset.apply_quaternion(turn[p]);
                turn[i] = turn[p].multiply(own);
            }
            None => {
                at[i] = v(j.at);
                turn[i] = own;
            }
        }
        if i == root {
            at[i] = at[i] + pose.root;
        }
    }
    at
}

#[test]
fn feet_stay_where_they_are_set_down() {
    let rig = biped();
    let (root, legs) = rig.walk_legs(Gait::Biped).unwrap();
    let o = WalkOptions::for_legs(&rig, &legs);
    assert!((o.stride - 1.2 * 0.8).abs() < 0.01, "{}", o.stride);
    let frames = 200;
    for leg in &legs {
        let rest = v(rig.joints()[leg.foot].at);
        let mut planted: Option<Vector3> = None;
        let (mut highest, mut stood, mut last) = (0.0f32, 0, None::<Vector3>);
        for i in 0..=frames * 2 {
            let phase = i as f32 / frames as f32;
            let pose = walk_pose(&rig, root, &legs, &o, phase).unwrap();
            let at = posed(&rig, root, &pose);
            let foot = at[leg.foot];
            // The bones keep their lengths.
            let upper = at[leg.lower].distance_to(at[leg.upper]);
            assert!((upper - 0.401).abs() < 2e-3, "{upper}");
            let u = (phase - leg.phase).rem_euclid(1.0);
            if u > 0.01 && u < o.duty - 0.01 {
                // Down: on the ground, and in one place for the whole stand.
                assert!((foot.y - rest.y).abs() < 1e-3, "{phase}: {foot:?}");
                let first = *planted.get_or_insert(foot);
                assert!(
                    foot.distance_to(first) < 2e-3,
                    "{phase}: {foot:?} from {first:?}"
                );
                stood += 1;
            } else {
                planted = None;
                highest = highest.max(foot.y - rest.y);
            }
            // Nothing jumps from one moment to the next.
            if let Some(was) = last {
                assert!(foot.distance_to(was) < 0.05, "{phase}");
            }
            last = Some(foot);
        }
        assert!(stood > frames);
        assert!((highest - o.step_height).abs() < 0.01, "{highest}");
    }
    // The body goes a stride a cycle, and each cycle is the last again.
    let a = walk_pose(&rig, root, &legs, &o, 0.25).unwrap();
    let b = walk_pose(&rig, root, &legs, &o, 1.25).unwrap();
    assert!((b.root - a.root).distance_to(Vector3::new(0.0, 0.0, o.stride)) < 1e-4);
    for (x, y) in a.turns.iter().zip(&b.turns) {
        let same = (x.1.x * y.1.x + x.1.y * y.1.y + x.1.z * y.1.z + x.1.w * y.1.w).abs();
        assert!(same > 1.0 - 1e-4);
    }
}

#[test]
fn in_place_the_ground_goes_by() {
    let rig = biped();
    let (root, legs) = rig.walk_legs(Gait::Biped).unwrap();
    let o = WalkOptions {
        in_place: true,
        bounce: 0.0,
        sway: 0.0,
        ..WalkOptions::for_legs(&rig, &legs)
    };
    let foot = |phase: f32| {
        let pose = walk_pose(&rig, root, &legs, &o, phase).unwrap();
        assert!(pose.root.distance_to(Vector3::new(0.0, -o.crouch, 0.0)) < 1e-6);
        posed(&rig, root, &pose)[legs[0].foot]
    };
    // While it stands the foot goes back as fast as the body would go on.
    let (a, b) = (foot(0.1), foot(0.3));
    assert!(((a.z - b.z) - 0.2 * o.stride).abs() < 2e-3, "{a:?} {b:?}");
    assert!((a.y - b.y).abs() < 1e-3);
    // At rest — no stride, no lift, no crouch — nothing is turned.
    let still = WalkOptions {
        stride: 0.0,
        step_height: 0.0,
        crouch: 0.0,
        ..o
    };
    let pose = walk_pose(&rig, root, &legs, &still, 0.4).unwrap();
    for (joint, turn) in &pose.turns {
        assert!(turn.w.abs() > 1.0 - 1e-5, "joint {joint}: {turn:?}");
    }
}

#[test]
fn gaits_set_feet_down_in_their_order() {
    // How many feet are down at a moment.
    let down = |gait: Gait, phase: f32| {
        let ends: &[bool] = if gait == Gait::Biped {
            &[false]
        } else {
            &[true, false]
        };
        let mut n = 0;
        for &front in ends {
            for left in [true, false] {
                let u = (phase - gait.phase(front, left)).rem_euclid(1.0);
                n += usize::from(u < gait.duty());
            }
        }
        n
    };
    for i in 0..100 {
        let phase = i as f32 / 100.0;
        // A walk always has a foot down, on two legs or four; a trot and a
        // pace have two; a gallop has a moment with none.
        assert!(down(Gait::Biped, phase) >= 1);
        assert!(down(Gait::Walk, phase) >= 2);
        assert_eq!(down(Gait::Trot, phase), 2);
        assert_eq!(down(Gait::Pace, phase), 2);
    }
    assert!((0..100).any(|i| down(Gait::Gallop, i as f32 / 100.0) == 0));
    assert_eq!(Gait::Trot.phase(true, true), Gait::Trot.phase(false, false));
    assert_eq!(Gait::Pace.phase(true, true), Gait::Pace.phase(false, true));
}

#[test]
fn a_clip_keys_the_root_and_the_legs() {
    use crate::animation::TrackValues;
    let rig = biped();
    let (root, legs) = rig.walk_legs(Gait::Biped).unwrap();
    let o = WalkOptions::for_legs(&rig, &legs);
    let mut scene = crate::scene::Scene::new();
    let parent = scene.root;
    let skin = crate::geometries::CylinderGeometry::new(
        0.2,
        0.2,
        1.0,
        8,
        8,
        false,
        0.0,
        std::f32::consts::TAU,
    );
    let material = crate::materials::StandardMaterial::default().into();
    let rigged = rig.add_to(&mut scene, parent, &skin, material).unwrap();
    let clip = walk_clip(&rig, &rigged, root, &legs, &o, "Walk").unwrap();
    assert_eq!((clip.name.as_str(), clip.duration), ("Walk", o.cycle));
    // The root's place, and three joints a leg.
    assert_eq!(clip.tracks.len(), 1 + 6);
    assert_eq!(clip.tracks[0].object, rigged.joints[root]);
    for track in &clip.tracks {
        assert_eq!(track.times.len(), 31);
        assert_eq!(track.times[30], o.cycle);
    }
    let TrackValues::Vector(places) = &clip.tracks[0].values else {
        panic!("the root is not a place");
    };
    // It starts where the joint rests, lowered, and ends a stride on.
    assert!((places[30] - places[0]).distance_to(Vector3::new(0.0, 0.0, o.stride)) < 1e-4);
    assert!((places[0].y - 1.0).abs() < o.crouch + o.bounce + 1e-4);
    for track in &clip.tracks[1..] {
        let TrackValues::Quaternion(turns) = &track.values else {
            panic!("a joint is not a turn");
        };
        // The last key is the first, and no key flips its sign.
        let dot = |a: Quaternion, b: Quaternion| a.x * b.x + a.y * b.y + a.z * b.z + a.w * b.w;
        assert!(dot(turns[0], turns[30]).abs() > 1.0 - 1e-4);
        assert!(turns.windows(2).all(|w| dot(w[0], w[1]) > 0.9));
    }
    // Legs that are no legs are refused.
    let wrong = [WalkLeg {
        upper: 1,
        lower: 3,
        foot: 2,
        phase: 0.0,
    }];
    assert!(walk_pose(&rig, root, &wrong, &o, 0.0).is_err());
    assert!(walk_pose(&rig, 99, &legs, &o, 0.0).is_err());
}
