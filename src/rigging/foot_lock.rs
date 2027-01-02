//! A clip with its feet planted: found, held and reached for in one call.

use super::constraints::{limb, place, set_turn, turn};
use super::contacts::{contacts, plant, ContactOptions};
use crate::animation::edit::apply_clip;
use crate::animation::{AnimationClip, KeyframeTrack, TrackTarget};
use crate::core::ObjectId;
use crate::math::{Quaternion, Vector3};
use crate::scene::Scene;

/// A limb that stands on something: a leg, or an arm of a figure that
/// crawls or leans.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Leg {
    /// The joint that turns it: a hip.
    pub root: ObjectId,
    /// The joint that bends: a knee.
    pub mid: ObjectId,
    /// The joint that is planted: an ankle.
    pub end: ObjectId,
}

/// How feet are found and held.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FootLock {
    /// What counts as standing.
    pub contacts: ContactOptions,
    /// Frames over which a foot eases into and out of a stand.
    pub blend: usize,
    /// Frames a second the clip is read and written at.
    pub rate: f32,
    /// Which way is up, in the world.
    pub up: Vector3,
}

impl Default for FootLock {
    fn default() -> Self {
        FootLock {
            contacts: ContactOptions::default(),
            blend: 4,
            rate: 30.0,
            up: Vector3::new(0.0, 1.0, 0.0),
        }
    }
}

/// A clip with the sliding taken out of its feet.
///
/// The clip is played through the scene. Where a leg's end is low and slow
/// it is held in one place for as long as it stands
/// ([`contacts`](super::contacts()), [`plant`](super::plant)), and the leg
/// is bent to reach that place at every frame, the knee kept in the plane
/// it was in and the foot turned as it was. The result is the clip given
/// with the rotations of each leg's three joints written afresh, a key a
/// frame; thin them with
/// [`animation::edit::reduce`](crate::animation::edit::reduce).
///
/// Only the legs are changed: hips are not lowered for a foot that is
/// planted further off than the leg is long, which then stretches straight
/// towards it. The scene is left in the clip's last pose.
///
/// ```no_run
/// use threers::rigging::{lock_feet, FootLock, Leg};
/// # let (mut scene, walk): (threers::Scene, threers::animation::AnimationClip) = todo!();
/// # let (hip, knee, ankle): (threers::ObjectId, threers::ObjectId, threers::ObjectId) = todo!();
/// let legs = [Leg { root: hip, mid: knee, end: ankle }];
/// let walk = lock_feet(&mut scene, &walk, &legs, &FootLock::default());
/// ```
pub fn lock_feet(
    scene: &mut Scene,
    clip: &AnimationClip,
    legs: &[Leg],
    options: &FootLock,
) -> AnimationClip {
    let there = |s: &Scene, l: &Leg| [l.root, l.mid, l.end].iter().all(|&j| s.get(j).is_some());
    let legs: Vec<Leg> = legs.iter().copied().filter(|l| there(scene, l)).collect();
    let ok = options.rate > 0.0 && options.rate.is_finite() && clip.duration.is_finite();
    if legs.is_empty() || !ok {
        return clip.clone();
    }
    let duration = clip.duration.max(0.0);
    let frames = ((duration * options.rate).round() as usize).min(1_000_000);
    let time = |f: usize| {
        if f == frames {
            duration
        } else {
            f as f32 / options.rate
        }
    };
    // Where each foot goes, as the clip has it.
    let mut paths: Vec<Vec<Vector3>> = vec![Vec::with_capacity(frames + 1); legs.len()];
    for f in 0..=frames {
        apply_clip(scene, clip, time(f));
        scene.update_world();
        for (path, leg) in paths.iter_mut().zip(&legs) {
            path.push(place(scene, leg.end));
        }
    }
    for path in &mut paths {
        let down = contacts(path, 1.0 / options.rate, options.up, &options.contacts);
        plant(path, &down, options.blend);
    }
    // The legs bent to reach them.
    let mut turns: Vec<[Vec<Quaternion>; 3]> = vec![Default::default(); legs.len()];
    // A joint the clip does not turn keeps the turn it has now, and must
    // not keep the one the frame before left it with.
    let local = |s: &Scene, j: ObjectId| s.get(j).map_or(Quaternion::identity(), |o| o.quaternion);
    let rest: Vec<[Quaternion; 3]> = (legs.iter())
        .map(|l| [l.root, l.mid, l.end].map(|j| local(scene, j)))
        .collect();
    for f in 0..=frames {
        for (leg, rest) in legs.iter().zip(&rest) {
            for (joint, q) in [leg.root, leg.mid, leg.end].into_iter().zip(rest) {
                if let Some(o) = scene.get_mut(joint) {
                    o.quaternion = *q;
                }
            }
        }
        apply_clip(scene, clip, time(f));
        scene.update_world();
        for (n, leg) in legs.iter().enumerate() {
            let foot = turn(scene, leg.end);
            limb(scene, leg.root, leg.mid, leg.end, paths[n][f], None);
            set_turn(scene, leg.end, foot);
            for (k, joint) in [leg.root, leg.mid, leg.end].into_iter().enumerate() {
                let q = local(scene, joint);
                let flip = turns[n][k].last().is_some_and(|l| l.dot(q) < 0.0);
                turns[n][k].push(if flip {
                    Quaternion::new(-q.x, -q.y, -q.z, -q.w)
                } else {
                    q
                });
            }
        }
    }
    let times: Vec<f32> = (0..=frames).map(time).collect();
    let mut out = clip.clone();
    for (n, leg) in legs.iter().enumerate() {
        for (k, joint) in [leg.root, leg.mid, leg.end].into_iter().enumerate() {
            out.tracks
                .retain(|t| !(t.object == joint && matches!(t.target, TrackTarget::Quaternion)));
            let values = std::mem::take(&mut turns[n][k]);
            let target = TrackTarget::Quaternion;
            out.tracks.push(KeyframeTrack::quaternion(
                joint,
                target,
                times.clone(),
                values,
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::Object3D;

    fn joint(scene: &mut Scene, parent: Option<ObjectId>, p: [f32; 3]) -> ObjectId {
        let mut o = Object3D::group();
        o.position = Vector3::new(p[0], p[1], p[2]);
        match parent {
            Some(parent) => scene.add_to(parent, o),
            None => scene.add(o),
        }
    }

    /// A figure of hips and one bent leg that glides forward at a steady
    /// height while its foot is meant to stand: the foot slides. Locked, it
    /// stays where it stood, its bones as long as they were.
    #[test]
    fn a_sliding_foot_is_held_where_it_stands() {
        let mut scene = Scene::new();
        let hips = joint(&mut scene, None, [0.0, 0.9, 0.0]);
        let hip = joint(&mut scene, Some(hips), [0.1, 0.0, 0.0]);
        let knee = joint(&mut scene, Some(hip), [0.0, -0.45, 0.12]);
        let ankle = joint(&mut scene, Some(knee), [0.0, -0.45, -0.12]);
        let toe = joint(&mut scene, Some(ankle), [0.0, 0.0, 0.15]);
        // Two seconds: the hips drift 12 cm as the foot "stands", then the
        // leg swings up and forward for the last half second.
        let lift = Quaternion::from_axis_angle(Vector3::new(1.0, 0.0, 0.0), -0.9);
        let clip = AnimationClip::new(
            "slide",
            2.0,
            vec![
                KeyframeTrack::vector(
                    hips,
                    TrackTarget::Position,
                    vec![0.0, 1.5, 2.0],
                    vec![
                        Vector3::new(0.0, 0.9, 0.0),
                        Vector3::new(0.0, 0.9, 0.12),
                        Vector3::new(0.0, 0.9, 0.3),
                    ],
                ),
                KeyframeTrack::quaternion(
                    hip,
                    TrackTarget::Quaternion,
                    vec![0.0, 1.5, 2.0],
                    vec![Quaternion::identity(), Quaternion::identity(), lift],
                ),
            ],
        );
        let leg = Leg {
            root: hip,
            mid: knee,
            end: ankle,
        };
        let options = FootLock {
            rate: 30.0,
            ..FootLock::default()
        };
        let run = |scene: &mut Scene, clip: &AnimationClip| {
            (0..=60)
                .map(|f| {
                    apply_clip(scene, clip, f as f32 / 30.0);
                    scene.update_world();
                    [hip, knee, ankle, toe].map(|j| place(scene, j))
                })
                .collect::<Vec<_>>()
        };
        let before = run(&mut scene, &clip);
        let locked = lock_feet(&mut scene, &clip, &[leg], &options);
        let after = run(&mut scene, &locked);
        // It slid 11 cm over the frames it stood; now it does not move.
        let stood = 2..42;
        let slid = (before[41][2] - before[2][2]).length();
        assert!(slid > 0.1, "{slid}");
        for f in stood {
            assert!((after[f][2] - after[2][2]).length() < 1e-3, "{f}");
        }
        for (f, (b, a)) in before.iter().zip(&after).enumerate() {
            // The hips are as they were, the bones as long, and the foot
            // still points the way it did.
            assert!((a[0] - b[0]).length() < 1e-5);
            for k in 0..3 {
                let (was, now) = ((b[k + 1] - b[k]).length(), (a[k + 1] - a[k]).length());
                assert!((was - now).abs() < 1e-4, "{f} {k}");
            }
            assert!(((a[3] - a[2]) - (b[3] - b[2])).length() < 1e-4, "{f}");
        }
        // In the swing, far from the stand, the leg is the clip's own.
        assert!((after[58][2] - before[58][2]).length() < 1e-4);
        // Nothing jumps between frames.
        for f in 1..=60 {
            let (now, then) = (
                (after[f][2] - after[f - 1][2]).length(),
                (before[f][2] - before[f - 1][2]).length(),
            );
            assert!(now < then + 0.02, "{f}: {now} {then}");
        }
        // No legs, or legs that are not there: the clip as it was.
        assert_eq!(lock_feet(&mut scene, &clip, &[], &options).tracks.len(), 2);
    }
}
