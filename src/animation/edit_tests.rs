use super::edit::*;
use super::*;
use crate::core::{Object3D, ObjectId};
use crate::math::{Quaternion, Vector3};
use crate::scene::Scene;

fn v(x: f32, y: f32, z: f32) -> Vector3 {
    Vector3::new(x, y, z)
}

fn near(a: Vector3, b: Vector3) {
    assert!((a - b).length() < 1e-5, "{a:?} {b:?}");
}

fn turn(y: f32) -> Quaternion {
    Quaternion::from_axis_angle(v(0.0, 1.0, 0.0), y)
}

fn two(scene: &mut Scene) -> (ObjectId, ObjectId) {
    (scene.add(Object3D::group()), scene.add(Object3D::group()))
}

/// Hips that walk along +z turning as they go, and a hand that waves.
fn walk(hips: ObjectId, hand: ObjectId) -> AnimationClip {
    let times = vec![0.0, 1.0, 2.0, 4.0];
    AnimationClip::new(
        "walk",
        4.0,
        vec![
            KeyframeTrack::vector(
                hips,
                TrackTarget::Position,
                times.clone(),
                vec![
                    v(0.0, 1.0, 0.0),
                    v(0.0, 1.1, 1.0),
                    v(0.5, 1.0, 2.0),
                    v(2.0, 1.2, 3.0),
                ],
            ),
            KeyframeTrack::quaternion(
                hips,
                TrackTarget::Quaternion,
                vec![0.0, 2.0, 4.0],
                vec![turn(0.0), turn(0.4), turn(1.2)],
            ),
            KeyframeTrack::scalar(hand, TrackTarget::Scalar, times, vec![0.0, 3.0, -1.0, 5.0]),
        ],
    )
}

#[test]
fn a_trimmed_clip_is_the_old_one_between_its_ends() {
    let mut scene = Scene::new();
    let (hips, hand) = two(&mut scene);
    let clip = walk(hips, hand);
    let cut = trim(&clip, 0.5, 3.0);
    assert_eq!(cut.duration, 2.5);
    assert_eq!(cut.tracks[0].times, [0.0, 0.5, 1.5, 2.5]);
    assert_eq!(cut.tracks[1].times, [0.0, 1.5, 2.5]);
    for i in 0..=50 {
        let t = i as f32 * 0.05;
        near(
            cut.tracks[0].sample_vector(t).unwrap(),
            clip.tracks[0].sample_vector(t + 0.5).unwrap(),
        );
        let (a, b) = (
            cut.tracks[1].sample_quaternion(t).unwrap(),
            clip.tracks[1].sample_quaternion(t + 0.5).unwrap(),
        );
        assert!(a.dot(b).abs() > 0.999999);
        let (a, b) = (
            cut.tracks[2].sample_scalar(t).unwrap(),
            clip.tracks[2].sample_scalar(t + 0.5).unwrap(),
        );
        assert!((a - b).abs() < 1e-5);
    }
    // Ends outside the clip are brought in; nothing of it is one pose.
    assert_eq!(trim(&clip, -3.0, 99.0).duration, 4.0);
    let still = trim(&clip, 1.0, 1.0);
    assert_eq!((still.duration, still.tracks[0].times.len()), (0.0, 1));
}

#[test]
fn time_is_scaled_turned_round_and_bent() {
    let mut scene = Scene::new();
    let (hips, hand) = two(&mut scene);
    let clip = walk(hips, hand);
    let slow = scale_time(&clip, 2.5);
    assert_eq!(slow.duration, 10.0);
    near(slow.tracks[0].sample_vector(2.5).unwrap(), v(0.0, 1.1, 1.0));
    assert_eq!(scale_time(&clip, -1.0).duration, 4.0);
    let back = reverse(&clip);
    for i in 0..=40 {
        let t = i as f32 * 0.1;
        near(
            back.tracks[0].sample_vector(t).unwrap(),
            clip.tracks[0].sample_vector(4.0 - t).unwrap(),
        );
    }
    assert!(back.tracks[0].times.windows(2).all(|w| w[0] < w[1]));
    // Twice round backwards and forwards in three seconds.
    let bent = time_warp(&clip, 3.0, 40.0, |s| 1.0 - (2.0 * s - 1.0).abs());
    assert_eq!(bent.duration, 3.0);
    near(bent.tracks[0].sample_vector(0.0).unwrap(), v(0.0, 1.0, 0.0));
    near(bent.tracks[0].sample_vector(1.5).unwrap(), v(2.0, 1.2, 3.0));
    near(bent.tracks[0].sample_vector(3.0).unwrap(), v(0.0, 1.0, 0.0));
    near(
        bent.tracks[0].sample_vector(0.75).unwrap(),
        v(0.5, 1.0, 2.0),
    );
    let even = resample(&clip, 10.0);
    assert_eq!(even.tracks[1].times.len(), 41);
    assert!(time_warp(&clip, 0.0, 10.0, |s| s).tracks[0].times.len() <= 1);
}

#[test]
fn a_looped_clip_ends_as_it_begins_and_is_the_same_before_its_blend() {
    let mut scene = Scene::new();
    let (hips, hand) = two(&mut scene);
    let clip = walk(hips, hand);
    let round = make_loop(&clip, 1.5, None);
    assert_eq!(round.duration, 4.0);
    near(
        round.tracks[0].sample_vector(4.0).unwrap(),
        v(0.0, 1.0, 0.0),
    );
    let (a, b) = (
        round.tracks[1].sample_quaternion(4.0).unwrap(),
        round.tracks[1].sample_quaternion(0.0).unwrap(),
    );
    assert!(a.dot(b).abs() > 0.999999);
    assert!((round.tracks[2].sample_scalar(4.0).unwrap() - 0.0).abs() < 1e-6);
    for i in 0..=25 {
        let t = i as f32 * 0.1;
        near(
            round.tracks[0].sample_vector(t).unwrap(),
            clip.tracks[0].sample_vector(t).unwrap(),
        );
    }
    // Nothing jumps on the way: each step is small.
    let mut last = round.tracks[0].sample_vector(2.5).unwrap();
    for i in 1..=150 {
        let now = round.tracks[0]
            .sample_vector(2.5 + i as f32 * 0.01)
            .unwrap();
        assert!((now - last).length() < 0.08);
        last = now;
    }
    // Hips that travel keep their way, and still turn back to face as at first.
    let going = make_loop(&clip, 1.5, Some(hips));
    near(
        going.tracks[0].sample_vector(4.0).unwrap(),
        v(2.0, 1.2, 3.0),
    );
    let end = going.tracks[1].sample_quaternion(4.0).unwrap();
    assert!(end.dot(turn(0.0)).abs() > 0.999999);
}

#[test]
fn two_clips_join_where_the_first_leaves_off() {
    let mut scene = Scene::new();
    let (hips, hand) = two(&mut scene);
    let clip = walk(hips, hand);
    let both = stitch(&clip, &clip, 1.0, Some(hips));
    assert_eq!(both.duration, 7.0);
    // Before the blend it is the first clip.
    near(both.tracks[0].sample_vector(2.0).unwrap(), v(0.5, 1.0, 2.0));
    // After it, the second: moved to where the first was at three seconds
    // and turned by how it faced there, 0.8 radians.
    let from = clip.tracks[0].sample_vector(3.0).unwrap();
    let way = turn(0.8);
    for (t, then) in [(4.0f32, 1.0f32), (5.0, 2.0), (7.0, 4.0)] {
        let p = clip.tracks[0].sample_vector(then).unwrap() - v(0.0, 1.0, 0.0);
        let want = v(from.x, 1.0, from.z) + way * p;
        near(both.tracks[0].sample_vector(t).unwrap(), want);
        let q = both.tracks[1].sample_quaternion(t).unwrap();
        let want = way * clip.tracks[1].sample_quaternion(then).unwrap();
        assert!(q.dot(want).abs() > 0.99999);
    }
    // Through the blend nothing jumps.
    let mut last = both.tracks[0].sample_vector(2.9).unwrap();
    for i in 1..=120 {
        let now = both.tracks[0].sample_vector(2.9 + i as f32 * 0.01).unwrap();
        assert!((now - last).length() < 0.03, "{i}");
        last = now;
    }
    // Without a root the second plays where it was made.
    let plain = stitch(&clip, &clip, 1.0, None);
    near(
        plain.tracks[0].sample_vector(7.0).unwrap(),
        v(2.0, 1.2, 3.0),
    );
    // A track only one clip has is kept.
    let mut wave = clip.clone();
    wave.tracks.truncate(2);
    let joined = stitch(&wave, &clip, 0.5, None);
    assert_eq!(joined.tracks.len(), 3);
    assert!((joined.tracks[2].sample_scalar(4.5).unwrap() - 3.0).abs() < 1e-5);
    let joined = stitch(&clip, &wave, 0.5, None);
    assert_eq!(joined.tracks.len(), 3);
}

#[test]
fn a_mirrored_clip_is_the_motion_in_a_mirror() {
    // A hip with a leg either side, each with a foot below it; the left leg
    // swings forward and out, the hips turn and lean.
    let build = || {
        let mut scene = Scene::new();
        let hips = scene.add(Object3D::group());
        let mut side = |x: f32| {
            let mut leg = Object3D::group();
            leg.position = v(x, 0.0, 0.0);
            let leg = scene.add_to(hips, leg);
            let mut foot = Object3D::group();
            foot.position = v(0.0, -1.0, 0.0);
            (leg, scene.add_to(leg, foot))
        };
        let (left, right) = (side(0.2), side(-0.2));
        (scene, hips, left, right)
    };
    let (mut scene, hips, left, right) = build();
    let q = |x: f32, y: f32, z: f32| Quaternion::from_euler_xyz(x, y, z).normalize();
    let clip = AnimationClip::new(
        "step",
        1.0,
        vec![
            KeyframeTrack::vector(
                hips,
                TrackTarget::Position,
                vec![0.0, 1.0],
                vec![v(0.0, 1.0, 0.0), v(0.3, 1.1, 0.5)],
            ),
            KeyframeTrack::quaternion(
                hips,
                TrackTarget::Quaternion,
                vec![0.0, 1.0],
                vec![q(0.0, 0.0, 0.0), q(0.1, 0.5, -0.2)],
            ),
            KeyframeTrack::quaternion(
                left.0,
                TrackTarget::Quaternion,
                vec![0.0, 1.0],
                vec![q(0.0, 0.0, 0.0), q(-0.7, 0.2, 0.3)],
            ),
        ],
    );
    let other = mirror(&clip, &[(left.0, right.0), (left.1, right.1)]);
    assert_eq!(other.tracks[2].object, right.0);
    assert_eq!(other.tracks[0].object, hips);
    let (mut there, ..) = build();
    let place = |s: &Scene, id: ObjectId| {
        let e = s.get(id).unwrap().matrix_world.elements;
        v(e[12], e[13], e[14])
    };
    for i in 0..=10 {
        let t = i as f32 * 0.1;
        apply_clip(&mut scene, &clip, t);
        apply_clip(&mut there, &other, t);
        scene.update_world();
        there.update_world();
        // Every joint is where its opposite is in the mirror.
        for (a, b) in [
            (hips, hips),
            (left.0, right.0),
            (left.1, right.1),
            (right.1, left.1),
        ] {
            let p = place(&scene, a);
            near(place(&there, b), v(-p.x, p.y, p.z));
        }
    }
    // Mirrored twice, it is the clip.
    let back = mirror(&other, &[(left.0, right.0), (left.1, right.1)]);
    assert_eq!(back.tracks[2].object, left.0);
    near(back.tracks[0].sample_vector(1.0).unwrap(), v(0.3, 1.1, 0.5));
}

#[test]
fn keys_that_say_nothing_are_left_out_of_a_clip() {
    let mut scene = Scene::new();
    let (hips, hand) = two(&mut scene);
    let dense = resample(&walk(hips, hand), 60.0);
    assert_eq!(dense.tracks[0].times.len(), 241);
    let thin = reduce(&dense, 1e-4, 1e-4);
    // Straight runs between four keys, and a turn between three.
    assert_eq!(thin.tracks[0].times, [0.0, 1.0, 2.0, 4.0]);
    assert_eq!(thin.tracks[1].times, [0.0, 2.0, 4.0]);
    assert_eq!(thin.tracks[2].times.len(), 4);
    // A curve is kept to within what was asked.
    let swing = time_warp(&walk(hips, hand), 4.0, 60.0, |s| s * s * (3.0 - 2.0 * s));
    let thin = reduce(&swing, 0.01, 0.01);
    assert!(
        thin.tracks[0].times.len() < 60,
        "{}",
        thin.tracks[0].times.len()
    );
    for &t in &swing.tracks[0].times {
        let off =
            thin.tracks[0].sample_vector(t).unwrap() - swing.tracks[0].sample_vector(t).unwrap();
        assert!(off.length() <= 0.01 + 1e-5);
        let (a, b) = (
            thin.tracks[1].sample_quaternion(t).unwrap(),
            swing.tracks[1].sample_quaternion(t).unwrap(),
        );
        assert!(2.0 * a.dot(b).abs().min(1.0).acos() <= 0.01 + 2e-3);
    }
}
