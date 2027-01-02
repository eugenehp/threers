//! A rig's motion written down: whatever moved the joints, as a clip.
//!
//! Constraints, spring bones, a limb reaching for a goal and simulated hair
//! guides all run as the scene plays, and none of them is in a file.
//! [`bake_clip`] plays the scene and writes where its joints went as plain
//! keys, which the glTF, USD and FBX writers can save and anything can play.
//!
//! ```
//! use threers::rigging::{bake_clip, SpringBones, SpringOptions};
//! use threers::{Object3D, Scene, Vector3};
//!
//! let mut scene = Scene::new();
//! let base = scene.add(Object3D::group());
//! let mut o = Object3D::group();
//! o.position = Vector3::new(0.0, -0.5, 0.0);
//! let tip = scene.add_to(base, o);
//! let mut tail = SpringBones::new();
//! tail.add_chain(&mut scene, &[base, tip], SpringOptions::default())?;
//!
//! // Two seconds of the base shaken, thirty frames a second.
//! let clip = bake_clip(&mut scene, &[base, tip], 2.0, 30.0, |scene, t, dt| {
//!     scene.get_mut(base).unwrap().position.x = (t * 6.0).sin() * 0.2;
//!     tail.step(scene, dt);
//! });
//! assert_eq!(clip.duration, 2.0);
//! # Ok::<(), threers::rigging::RigError>(())
//! ```

use crate::animation::{AnimationClip, KeyframeTrack, TrackTarget};
use crate::core::ObjectId;
use crate::math::{Quaternion, Vector3};
use crate::scene::Scene;

/// Plays a scene for `duration` seconds at `rate` frames a second and
/// returns what `nodes` did as a clip.
///
/// `pose` is called once a frame with the scene, the time, and the seconds
/// since the frame before (nothing on the first): play a clip, solve
/// constraints, step springs, in the order a frame of the program would.
/// Each node then gets a rotation track, a position track if it moved, and
/// a scale track if its scale changed. The scene is left as the last frame
/// has it. Thin the result with
/// [`animation::edit::reduce`](crate::animation::edit::reduce).
pub fn bake_clip(
    scene: &mut Scene,
    nodes: &[ObjectId],
    duration: f32,
    rate: f32,
    mut pose: impl FnMut(&mut Scene, f32, f32),
) -> AnimationClip {
    let ok = rate > 0.0 && rate.is_finite() && duration >= 0.0 && duration.is_finite();
    if !ok {
        return AnimationClip::empty("baked");
    }
    let frames = ((duration * rate).round() as usize).min(1_000_000);
    let nodes: Vec<ObjectId> = (nodes.iter().copied())
        .filter(|&n| scene.get(n).is_some())
        .collect();
    let mut times = Vec::with_capacity(frames + 1);
    let mut all: Vec<Vec<(Vector3, Quaternion, Vector3)>> = vec![Vec::new(); nodes.len()];
    let mut last = 0.0;
    for f in 0..=frames {
        let t = if f == frames {
            duration
        } else {
            f as f32 / rate
        };
        pose(scene, t, t - last);
        last = t;
        times.push(t);
        for (n, &node) in nodes.iter().enumerate() {
            let now = scene.get(node).map(|o| (o.position, o.quaternion, o.scale));
            // One taken out of the scene part way holds where it was.
            let held = all[n].last().copied();
            let one = Vector3::new(1.0, 1.0, 1.0);
            let now = now
                .or(held)
                .unwrap_or((Vector3::ZERO, Quaternion::identity(), one));
            all[n].push(now);
        }
    }
    let mut tracks = Vec::new();
    for (n, &node) in nodes.iter().enumerate() {
        let first = all[n][0];
        // A turn and its negative are one turn: each on the side of the
        // one before, so that playing goes the short way between them.
        let mut turns: Vec<Quaternion> = Vec::with_capacity(all[n].len());
        for &(_, q, _) in &all[n] {
            let flip = turns.last().is_some_and(|l| l.dot(q) < 0.0);
            turns.push(if flip {
                Quaternion::new(-q.x, -q.y, -q.z, -q.w)
            } else {
                q
            });
        }
        let target = TrackTarget::Quaternion;
        tracks.push(KeyframeTrack::quaternion(
            node,
            target,
            times.clone(),
            turns,
        ));
        if all[n].iter().any(|k| k.0 != first.0) {
            let values = all[n].iter().map(|k| k.0).collect();
            let target = TrackTarget::Position;
            tracks.push(KeyframeTrack::vector(node, target, times.clone(), values));
        }
        if all[n].iter().any(|k| k.2 != first.2) {
            let values = all[n].iter().map(|k| k.2).collect();
            let target = TrackTarget::Scale;
            tracks.push(KeyframeTrack::vector(node, target, times.clone(), values));
        }
    }
    AnimationClip::new("baked", duration, tracks)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::animation::edit::{apply_clip, reduce};
    use crate::core::Object3D;
    use crate::rigging::{Constraint, Constraints, SpringBones, SpringOptions, Up};

    fn joint(scene: &mut Scene, parent: Option<ObjectId>, p: [f32; 3]) -> ObjectId {
        let mut o = Object3D::group();
        o.position = Vector3::new(p[0], p[1], p[2]);
        match parent {
            Some(parent) => scene.add_to(parent, o),
            None => scene.add(o),
        }
    }

    fn place(scene: &Scene, id: ObjectId) -> Vector3 {
        let e = scene.get(id).unwrap().matrix_world.elements;
        Vector3::new(e[12], e[13], e[14])
    }

    /// A tail shaken and an eye that follows its tip: played back from the
    /// clip alone, with no springs and no rules, every joint is where it
    /// was at every frame.
    #[test]
    fn a_baked_clip_plays_back_what_the_rig_did() {
        let mut scene = Scene::new();
        let base = joint(&mut scene, None, [0.0, 1.0, 0.0]);
        let mid = joint(&mut scene, Some(base), [0.0, -0.4, 0.0]);
        let tip = joint(&mut scene, Some(mid), [0.0, -0.4, 0.0]);
        let eye = joint(&mut scene, None, [2.0, 1.0, 0.0]);
        let mut tail = SpringBones::new();
        let options = SpringOptions::default();
        tail.add_chain(&mut scene, &[base, mid, tip], options)
            .unwrap();
        let mut rules = Constraints::new();
        rules.add(
            eye,
            Constraint::Aim {
                target: tip,
                axis: Vector3::new(0.0, 0.0, 1.0),
                up_axis: Vector3::new(0.0, 1.0, 0.0),
                up: Up::World(Vector3::new(0.0, 1.0, 0.0)),
            },
        );
        let mut seen: Vec<[Vector3; 4]> = Vec::new();
        let nodes = [base, mid, tip, eye];
        let clip = bake_clip(&mut scene, &nodes, 1.5, 60.0, |scene, t, dt| {
            scene.get_mut(base).unwrap().position.x = (t * 7.0).sin() * 0.3;
            tail.step(scene, dt);
            rules.solve(scene, dt);
            let looks = scene.get(eye).unwrap().quaternion * Vector3::new(0.0, 0.0, 1.0);
            seen.push([
                place(scene, mid),
                place(scene, tip),
                place(scene, base),
                looks,
            ]);
        });
        assert_eq!((clip.duration, seen.len()), (1.5, 91));
        // The tail swung: it is not simply hanging under the base.
        assert!(seen.iter().any(|s| (s[1].x - s[2].x).abs() > 0.05));
        // Rotations for all four; a position only for the one that moved.
        let positions = (clip.tracks.iter())
            .filter(|t| matches!(t.target, TrackTarget::Position))
            .count();
        assert_eq!((clip.tracks.len(), positions), (5, 1));
        let thin = reduce(&clip, 1e-3, 1e-3);
        assert!(thin.tracks[0].times.len() < clip.tracks[0].times.len());
        for (which, by) in [(&clip, 1e-5), (&thin, 6e-3)] {
            for (f, s) in seen.iter().enumerate() {
                apply_clip(&mut scene, which, f as f32 / 60.0);
                scene.update_world();
                let looks = scene.get(eye).unwrap().quaternion * Vector3::new(0.0, 0.0, 1.0);
                let now = [
                    place(&scene, mid),
                    place(&scene, tip),
                    place(&scene, base),
                    looks,
                ];
                for k in 0..4 {
                    assert!((now[k] - s[k]).length() < by, "{f} {k}");
                }
            }
        }
    }

    #[test]
    fn odd_askings_give_an_empty_clip_or_skip_what_is_missing() {
        let mut scene = Scene::new();
        let a = joint(&mut scene, None, [0.0; 3]);
        let mut other = Scene::new();
        let _pad = joint(&mut other, None, [0.0; 3]);
        let stranger = joint(&mut other, None, [0.0; 3]);
        assert!(bake_clip(&mut scene, &[a], 1.0, 0.0, |_, _, _| {})
            .tracks
            .is_empty());
        assert!(bake_clip(&mut scene, &[a], f32::NAN, 30.0, |_, _, _| {})
            .tracks
            .is_empty());
        let clip = bake_clip(&mut scene, &[a, stranger], 0.0, 30.0, |s, _, _| {
            s.get_mut(a).unwrap().scale = Vector3::new(2.0, 2.0, 2.0);
        });
        // One frame, one node; its scale did not change after that frame.
        assert_eq!((clip.tracks.len(), clip.tracks[0].times.len()), (1, 1));
        // A span that is no whole number of frames ends on its end.
        let clip = bake_clip(&mut scene, &[a], 0.26, 10.0, |_, _, _| {});
        assert_eq!(clip.tracks[0].times, [0.0, 0.1, 0.2, 0.26]);
        let clip = bake_clip(&mut scene, &[a], 0.22, 10.0, |_, _, _| {});
        assert_eq!(clip.tracks[0].times, [0.0, 0.1, 0.22]);
    }
}
