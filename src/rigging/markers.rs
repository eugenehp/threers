//! A skeleton's motion from markers: what a motion capture stage records,
//! turned into what a character plays.
//!
//! A stage sees dots, three or more stuck to each part of a body. Each
//! part is rigid, so where its dots are says where it is and how it is
//! turned: the best fit of the part's dots to where they were seen (Horn
//! 1987). [`solve_markers`] does that for every part at every frame and
//! writes an [`AnimationClip`] for the skeleton's joints. Read the markers
//! with [`C3d`](crate::loaders::c3d::C3d).
//!
//! ```no_run
//! use threers::loaders::c3d::{fill_gaps, C3d};
//! use threers::rigging::{solve_markers, Segment};
//! # let (mut scene, pelvis, thigh): (threers::Scene, threers::ObjectId, threers::ObjectId) = todo!();
//! let take = C3d::parse(&std::fs::read("walk.c3d")?)?;
//! let mut frames = take.marker_frames(1.0);
//! fill_gaps(&mut frames, 10);
//! let named = |names: &[&str]| -> Vec<usize> {
//!     names.iter().filter_map(|n| take.marker(n)).collect()
//! };
//! // With the skeleton standing as the subject stood in the first frame:
//! let parts = [
//!     Segment::from_pose(&scene, pelvis, &named(&["LASI", "RASI", "LPSI", "RPSI"]), &frames[0]),
//!     Segment::from_pose(&scene, thigh, &named(&["RTHI", "RKNE", "RASI"]), &frames[0]),
//! ];
//! let walk = solve_markers(&mut scene, &frames, take.rate, &parts);
//! # let _ = walk;
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

use super::constraints::{set_place, set_turn, world};
use crate::animation::{AnimationClip, KeyframeTrack, TrackTarget};
use crate::core::ObjectId;
use crate::math::{Quaternion, Vector3};
use crate::scene::Scene;

/// One rigid part of a body: a joint of the skeleton, and the markers
/// stuck to it.
#[derive(Debug, Clone, PartialEq)]
pub struct Segment {
    pub joint: ObjectId,
    /// Each marker's number, and where it is in the joint's own space.
    pub markers: Vec<(usize, Vector3)>,
}

impl Segment {
    /// A part whose markers are where `frame` has them, with the skeleton
    /// posed as the subject was then: the stand at the start of a take.
    /// Markers not seen in that frame are left out. Update the scene's
    /// world matrices first.
    pub fn from_pose(
        scene: &Scene,
        joint: ObjectId,
        markers: &[usize],
        frame: &[Option<Vector3>],
    ) -> Segment {
        let back = world(scene, joint).invert();
        let markers = (markers.iter())
            .filter_map(|&m| Some((m, frame.get(m).copied()??.apply_matrix4(&back))))
            .collect();
        Segment { joint, markers }
    }
}

/// The largest eigenvalue's vector of a symmetric 4 by 4 matrix, by
/// Jacobi's turns.
fn top_vector(mut a: [[f64; 4]; 4]) -> [f64; 4] {
    let mut v = [[0.0f64; 4]; 4];
    (0..4).for_each(|i| v[i][i] = 1.0);
    for _ in 0..32 {
        let off: f64 = (0..4)
            .flat_map(|i| (i + 1..4).map(move |j| (i, j)))
            .map(|(i, j)| a[i][j] * a[i][j])
            .sum();
        if off < 1e-30 {
            break;
        }
        for p in 0..4 {
            for q in p + 1..4 {
                if a[p][q].abs() < 1e-300 {
                    continue;
                }
                let theta = (a[q][q] - a[p][p]) / (2.0 * a[p][q]);
                let t = theta.signum() / (theta.abs() + (theta * theta + 1.0).sqrt());
                let t = if theta == 0.0 { 1.0 } else { t };
                let c = 1.0 / (t * t + 1.0).sqrt();
                let s = t * c;
                for k in 0..4 {
                    let (akp, akq) = (a[k][p], a[k][q]);
                    (a[k][p], a[k][q]) = (c * akp - s * akq, s * akp + c * akq);
                }
                for k in 0..4 {
                    let (apk, aqk) = (a[p][k], a[q][k]);
                    (a[p][k], a[q][k]) = (c * apk - s * aqk, s * apk + c * aqk);
                }
                for row in &mut v {
                    let (vp, vq) = (row[p], row[q]);
                    (row[p], row[q]) = (c * vp - s * vq, s * vp + c * vq);
                }
            }
        }
    }
    let top = (0..4)
        .max_by(|&i, &j| a[i][i].total_cmp(&a[j][j]))
        .unwrap_or(0);
    [v[0][top], v[1][top], v[2][top], v[3][top]]
}

/// The turn and the move that take `from` to `to` most nearly, or `None`
/// if the points do not say: fewer than three, or all on one line.
pub(super) fn fit(from: &[Vector3], to: &[Vector3]) -> Option<(Quaternion, Vector3)> {
    let n = from.len().min(to.len());
    if n < 3 {
        return None;
    }
    let mean = |p: &[Vector3]| p[..n].iter().fold(Vector3::ZERO, |a, b| a + *b) * (1.0 / n as f32);
    let (ca, cb) = (mean(from), mean(to));
    if !(ca.length_sq().is_finite() && cb.length_sq().is_finite()) {
        return None;
    }
    // On a line, any turn about it fits as well as another.
    let spread = from[..n]
        .iter()
        .map(|p| (*p - ca).length_sq())
        .fold(0.0, f32::max);
    let far = (from[..n].iter())
        .max_by(|a, b| (**a - ca).length_sq().total_cmp(&(**b - ca).length_sq()))?;
    let line = *far - ca;
    let wide = from[..n]
        .iter()
        .map(|p| (*p - ca).cross(line).length())
        .fold(0.0, f32::max);
    if spread <= 0.0 || wide < 1e-3 * spread {
        return None;
    }
    let mut s = [[0.0f64; 3]; 3];
    for (a, b) in from[..n].iter().zip(&to[..n]) {
        let (a, b) = ((*a - ca).to_array(), (*b - cb).to_array());
        for i in 0..3 {
            for j in 0..3 {
                s[i][j] += a[i] as f64 * b[j] as f64;
            }
        }
    }
    let m = [
        [
            s[0][0] + s[1][1] + s[2][2],
            s[1][2] - s[2][1],
            s[2][0] - s[0][2],
            s[0][1] - s[1][0],
        ],
        [
            s[1][2] - s[2][1],
            s[0][0] - s[1][1] - s[2][2],
            s[0][1] + s[1][0],
            s[2][0] + s[0][2],
        ],
        [
            s[2][0] - s[0][2],
            s[0][1] + s[1][0],
            -s[0][0] + s[1][1] - s[2][2],
            s[1][2] + s[2][1],
        ],
        [
            s[0][1] - s[1][0],
            s[2][0] + s[0][2],
            s[1][2] + s[2][1],
            -s[0][0] - s[1][1] + s[2][2],
        ],
    ];
    let [w, x, y, z] = top_vector(m);
    let q = Quaternion::new(x as f32, y as f32, z as f32, w as f32).normalize();
    if !(q.x + q.y + q.z + q.w).is_finite() {
        return None;
    }
    Some((q, cb - q * ca))
}

/// A skeleton's motion from its markers.
///
/// `frames` holds, for each frame, where each marker was, or `None` where
/// it was not seen; `rate` is frames a second. Each [`Segment`] is fitted
/// to its markers in each frame. A part with no part above it in the
/// skeleton is moved and turned; one under another is only turned, so
/// bones keep the skeleton's own lengths and a skeleton of other
/// proportions than the subject still follows. Where a part has fewer
/// than three of its markers in a frame, or has them all on a line, its
/// turn is taken from the frames either side.
///
/// The clip has a rotation track for every part that was ever found, and
/// a position track for those that are moved. The scene is left in the
/// last frame's pose.
pub fn solve_markers(
    scene: &mut Scene,
    frames: &[Vec<Option<Vector3>>],
    rate: f32,
    segments: &[Segment],
) -> AnimationClip {
    let rate = if rate.is_finite() && rate > 0.0 {
        rate
    } else {
        30.0
    };
    let duration = frames.len().saturating_sub(1) as f32 / rate;
    scene.update_world();
    // Parents before children.
    let depth = |scene: &Scene, mut j: ObjectId| {
        let mut d = 0;
        while let Some(p) = scene.get(j).and_then(|o| o.parent) {
            (j, d) = (p, d + 1);
        }
        d
    };
    let mut parts: Vec<&Segment> = Vec::new();
    for s in segments {
        if scene.get(s.joint).is_some() && !parts.iter().any(|p| p.joint == s.joint) {
            parts.push(s);
        }
    }
    parts.sort_by_key(|s| depth(scene, s.joint));
    // Each part's place and turn in the world at each frame, where found.
    let mut fits: Vec<Vec<Option<(Quaternion, Vector3)>>> = Vec::with_capacity(parts.len());
    for part in &parts {
        let mut found = Vec::with_capacity(frames.len());
        for frame in frames {
            let (mut own, mut seen) = (Vec::new(), Vec::new());
            for &(m, at) in &part.markers {
                if let Some(Some(p)) = frame.get(m) {
                    if p.length_sq().is_finite() && at.length_sq().is_finite() {
                        own.push(at);
                        seen.push(*p);
                    }
                }
            }
            found.push(fit(&own, &seen));
        }
        // What was not found, from what was on either side.
        let known: Vec<usize> = (0..found.len()).filter(|&f| found[f].is_some()).collect();
        for f in 0..found.len() {
            if found[f].is_some() || known.is_empty() {
                continue;
            }
            let next = known.partition_point(|&k| k < f);
            let before = next.checked_sub(1).map(|i| known[i]);
            let after = known.get(next).copied();
            found[f] = match (before.and_then(|b| found[b]), after.and_then(|a| found[a])) {
                (Some(a), Some(b)) => {
                    let (from, to) = (before.unwrap_or(0), after.unwrap_or(0));
                    let t = (f - from) as f32 / (to - from) as f32;
                    Some((a.0.slerp(b.0, t), a.1.lerp(b.1, t)))
                }
                (one, other) => one.or(other),
            };
        }
        fits.push(found);
    }
    let is_under = |scene: &Scene, joint: ObjectId, parts: &[&Segment], fits: &[Vec<Option<_>>]| {
        let mut at = scene.get(joint).and_then(|o| o.parent);
        while let Some(p) = at {
            let found = |(s, f): (&&Segment, &Vec<Option<(Quaternion, Vector3)>>)| {
                s.joint == p && f.iter().any(Option::is_some)
            };
            if parts.iter().zip(fits).any(found) {
                return true;
            }
            at = scene.get(p).and_then(|o| o.parent);
        }
        false
    };
    let moved: Vec<bool> = (parts.iter())
        .map(|s| !is_under(scene, s.joint, &parts, &fits))
        .collect();
    let mut turns: Vec<Vec<Quaternion>> = vec![Vec::with_capacity(frames.len()); parts.len()];
    let mut places: Vec<Vec<Vector3>> = vec![Vec::new(); parts.len()];
    for f in 0..frames.len() {
        for (n, part) in parts.iter().enumerate() {
            let Some((q, at)) = fits[n][f] else { continue };
            if moved[n] {
                set_place(scene, part.joint, at);
            }
            set_turn(scene, part.joint, q);
            let Some(o) = scene.get(part.joint) else {
                continue;
            };
            let q = o.quaternion;
            let flip = turns[n].last().is_some_and(|l| l.dot(q) < 0.0);
            turns[n].push(if flip {
                Quaternion::new(-q.x, -q.y, -q.z, -q.w)
            } else {
                q
            });
            if moved[n] {
                places[n].push(o.position);
            }
        }
    }
    let times: Vec<f32> = (0..frames.len()).map(|f| f as f32 / rate).collect();
    let mut tracks = Vec::new();
    for (n, part) in parts.iter().enumerate() {
        if turns[n].len() != times.len() || times.is_empty() {
            continue;
        }
        if moved[n] {
            let at = std::mem::take(&mut places[n]);
            tracks.push(KeyframeTrack::vector(
                part.joint,
                TrackTarget::Position,
                times.clone(),
                at,
            ));
        }
        let q = std::mem::take(&mut turns[n]);
        tracks.push(KeyframeTrack::quaternion(
            part.joint,
            TrackTarget::Quaternion,
            times.clone(),
            q,
        ));
    }
    AnimationClip::new("markers", duration, tracks)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::animation::edit::apply_clip;
    use crate::core::Object3D;
    use crate::rigging::constraints::{place, turn};

    fn joint(scene: &mut Scene, parent: Option<ObjectId>, p: [f32; 3]) -> ObjectId {
        let mut o = Object3D::group();
        o.position = Vector3::new(p[0], p[1], p[2]);
        match parent {
            Some(parent) => scene.add_to(parent, o),
            None => scene.add(o),
        }
    }

    fn v(p: [f32; 3]) -> Vector3 {
        Vector3::new(p[0], p[1], p[2])
    }

    #[test]
    fn the_best_fit_of_points_is_the_turn_and_move_that_made_them() {
        let from: Vec<Vector3> = [
            [0.0, 0.0, 0.0],
            [0.3, 0.0, 0.1],
            [0.0, 0.2, 0.0],
            [0.1, 0.1, -0.2],
        ]
        .map(v)
        .to_vec();
        for (angles, shift) in [
            ([0.3, -1.1, 0.7], [1.0, 2.0, 3.0]),
            ([0.0, 0.0, 0.0], [0.0, 0.0, 0.0]),
            ([3.1, 0.2, -2.9], [-5.0, 0.5, 9.0]),
            ([0.0, std::f32::consts::PI, 0.0], [0.0, 1.0, 0.0]),
        ] {
            let q = Quaternion::from_euler_xyz(angles[0], angles[1], angles[2]).normalize();
            let to: Vec<Vector3> = from.iter().map(|p| q * *p + v(shift)).collect();
            let (got, moved) = fit(&from, &to).unwrap();
            assert!(got.dot(q).abs() > 0.999999, "{got:?} {q:?}");
            assert!((moved - v(shift)).length() < 1e-5);
            // Three are enough.
            assert!(fit(&from[..3], &to[..3]).unwrap().0.dot(q).abs() > 0.999999);
        }
        // Two, or three on a line, do not say.
        assert!(fit(&from[..2], &from[..2]).is_none());
        let line = [[0.0, 0.0, 0.0], [1.0, 1.0, 0.0], [3.0, 3.0, 0.0]].map(v);
        assert!(fit(&line, &line).is_none());
        assert!(fit(&[Vector3::ZERO; 3], &from[..3]).is_none());
        let nan = [v([f32::NAN, 0.0, 0.0]), from[1], from[2]];
        assert!(fit(&nan, &from[..3]).is_none());
    }

    struct Take {
        scene: Scene,
        joints: [ObjectId; 4],
        /// Where each marker is on its joint.
        stuck: Vec<(usize, Vector3)>,
        /// The markers at each frame, and each joint's place and turn.
        frames: Vec<Vec<Option<Vector3>>>,
        truth: Vec<[(Vector3, Quaternion); 4]>,
    }

    /// A body, an arm of two bones and a head, with markers on each, moved
    /// for a second at 60 frames by a motion made up here.
    fn take() -> Take {
        let mut scene = Scene::new();
        let body = joint(&mut scene, None, [0.0, 1.0, 0.0]);
        let upper = joint(&mut scene, Some(body), [0.2, 0.4, 0.0]);
        let lower = joint(&mut scene, Some(upper), [0.3, 0.0, 0.0]);
        let head = joint(&mut scene, Some(body), [0.0, 0.6, 0.0]);
        let joints = [body, upper, lower, head];
        let offsets = [
            [0.1, 0.0, 0.1],
            [-0.1, 0.05, 0.1],
            [0.0, 0.2, -0.1],
            [0.05, -0.1, -0.12],
        ];
        // Four markers a joint: marker 4j+k is on joint j.
        let stuck: Vec<(usize, Vector3)> = (0..4)
            .flat_map(|j| (0..4).map(move |k| (j, v(offsets[k]) * (1.0 - 0.15 * j as f32))))
            .collect();
        let (mut frames, mut truth) = (Vec::new(), Vec::new());
        for f in 0..=60 {
            let t = f as f32 / 60.0;
            let set = |scene: &mut Scene, j: ObjectId, e: [f32; 3]| {
                scene.get_mut(j).unwrap().quaternion = Quaternion::from_euler_xyz(e[0], e[1], e[2]);
            };
            scene.get_mut(body).unwrap().position =
                Vector3::new(0.5 * t, 1.0 + 0.1 * (6.0 * t).sin(), -0.3 * t);
            set(&mut scene, body, [0.2 * t, 1.5 * t, 0.0]);
            set(&mut scene, upper, [0.0, 0.4 * (5.0 * t).sin(), -1.0 * t]);
            set(&mut scene, lower, [0.0, -1.2 * t, 0.3 * t]);
            set(&mut scene, head, [0.5 * (4.0 * t).sin(), 0.8 * t, 0.0]);
            scene.update_world();
            frames.push(
                (stuck.iter())
                    .map(|&(j, at)| Some(at.apply_matrix4(&world(&scene, joints[j]))))
                    .collect(),
            );
            truth.push(joints.map(|j| (place(&scene, j), turn(&scene, j))));
        }
        Take {
            scene,
            joints,
            stuck,
            frames,
            truth,
        }
    }

    fn parts(t: &Take) -> Vec<Segment> {
        (0..4)
            .map(|j| Segment {
                joint: t.joints[j],
                markers: (t.stuck.iter().enumerate())
                    .filter(|(_, s)| s.0 == j)
                    .map(|(m, s)| (m, s.1))
                    .collect(),
            })
            .collect()
    }

    /// The largest miss of any joint's place, and of its turn in radians.
    fn miss(
        t: &mut Take,
        clip: &AnimationClip,
        frames: std::ops::RangeInclusive<usize>,
    ) -> (f32, f32) {
        let (mut far, mut off) = (0.0f32, 0.0f32);
        for f in frames {
            apply_clip(&mut t.scene, clip, f as f32 / 60.0);
            t.scene.update_world();
            for (j, &id) in t.joints.iter().enumerate() {
                far = far.max((place(&t.scene, id) - t.truth[f][j].0).length());
                let same = turn(&t.scene, id).dot(t.truth[f][j].1).abs().min(1.0);
                off = off.max(2.0 * same.acos());
            }
        }
        (far, off)
    }

    #[test]
    fn markers_give_back_the_motion_that_moved_them() {
        let mut t = take();
        let parts = parts(&t);
        let frames = t.frames.clone();
        // From a scene left in some other pose.
        for &j in &t.joints {
            t.scene.get_mut(j).unwrap().quaternion = Quaternion::from_euler_xyz(1.0, 2.0, 3.0);
        }
        let clip = solve_markers(&mut t.scene, &frames, 60.0, &parts);
        // The body is moved and turned; the rest only turned.
        assert_eq!(clip.tracks.len(), 5);
        assert!((clip.duration - 1.0).abs() < 1e-6);
        let moves = |c: &AnimationClip| {
            (c.tracks.iter())
                .filter(|k| matches!(k.target, TrackTarget::Position))
                .map(|k| k.object)
                .collect::<Vec<_>>()
        };
        assert_eq!(moves(&clip), [t.joints[0]]);
        let (far, off) = miss(&mut t, &clip, 0..=60);
        assert!(far < 1e-4 && off < 2e-3, "{far} {off}");
        // The order the parts are given in does not matter, nor a part
        // given twice, nor one whose joint is gone.
        let mut shuffled = parts.clone();
        shuffled.reverse();
        shuffled.push(parts[1].clone());
        let again = solve_markers(&mut t.scene, &frames, 60.0, &shuffled);
        let (far, off) = miss(&mut t, &again, 0..=60);
        assert!(far < 1e-4 && off < 2e-3, "{far} {off}");
    }

    #[test]
    fn lost_markers_are_bridged_and_parts_stand_alone() {
        let mut t = take();
        let parts = parts(&t);
        let mut frames = t.frames.clone();
        // The forearm (markers 8 to 11) keeps one marker for frames 20 to
        // 24, and the head (12 to 15) one of four throughout.
        for frame in &mut frames[20..25] {
            frame[8] = None;
            frame[9] = None;
            frame[10] = None;
        }
        frames.iter_mut().for_each(|f| f[13] = None);
        let clip = solve_markers(&mut t.scene, &frames, 60.0, &parts);
        assert_eq!(clip.tracks.len(), 5);
        // Exact where it was seen, and near through the gap.
        let (far, off) = miss(&mut t, &clip, 0..=19);
        assert!(far < 1e-4 && off < 2e-3, "{far} {off}");
        let (far, off) = miss(&mut t, &clip, 20..=24);
        assert!(far < 0.02 && off < 0.08 && off > 1e-4, "{far} {off}");
        // The arm alone, with no body found: its first joint is what moves.
        let arm = solve_markers(&mut t.scene, &t.frames.clone(), 60.0, &parts[1..3]);
        assert_eq!(arm.tracks.len(), 3);
        assert_eq!(arm.tracks[0].object, t.joints[1]);
        assert!(matches!(arm.tracks[0].target, TrackTarget::Position));
        // A part never seen has no track; nothing at all is an empty clip.
        let mut blind = t.frames.clone();
        blind
            .iter_mut()
            .for_each(|f| (12..16).for_each(|m| f[m] = None));
        assert_eq!(
            solve_markers(&mut t.scene, &blind, 60.0, &parts)
                .tracks
                .len(),
            4
        );
        assert!(solve_markers(&mut t.scene, &[], 60.0, &parts)
            .tracks
            .is_empty());
        assert!(
            solve_markers(&mut t.scene, &t.frames.clone(), f32::NAN, &[])
                .tracks
                .is_empty()
        );
        let short: Vec<Vec<Option<Vector3>>> = vec![vec![None; 2]; 3];
        assert!(solve_markers(&mut t.scene, &short, 60.0, &parts)
            .tracks
            .is_empty());
    }

    /// Parts made from a standing frame, as a take is set up: markers
    /// where they were seen with the skeleton posed to match.
    #[test]
    fn parts_are_read_off_a_standing_frame() {
        let mut t = take();
        let frames = t.frames.clone();
        // Pose the skeleton as it was in the first frame.
        for (j, &id) in t.joints.iter().enumerate() {
            let (at, q) = t.truth[0][j];
            set_place(&mut t.scene, id, at);
            set_turn(&mut t.scene, id, q);
        }
        let mut first = frames[0].clone();
        first[5] = None;
        let parts: Vec<Segment> = (0..4)
            .map(|j| {
                Segment::from_pose(
                    &t.scene,
                    t.joints[j],
                    &[4 * j, 4 * j + 1, 4 * j + 2, 4 * j + 3, 99],
                    &first,
                )
            })
            .collect();
        assert_eq!(
            parts.iter().map(|p| p.markers.len()).collect::<Vec<_>>(),
            [4, 3, 4, 4]
        );
        for (m, at) in &parts[2].markers {
            assert!((*at - t.stuck[*m].1).length() < 1e-5);
        }
        let clip = solve_markers(&mut t.scene, &frames, 60.0, &parts);
        let (far, off) = miss(&mut t, &clip, 0..=60);
        assert!(far < 2e-4 && off < 3e-3, "{far} {off}");
    }
}
