//! Feet that stay where they stand.
//!
//! Captured motion slides: a foot that should be planted drifts a little
//! every frame, and more once the motion is put on a figure of another
//! size. [`world_path`] reads where a joint goes over a clip,
//! [`contacts`] finds the frames where it is on the ground and still, and
//! [`plant`] holds it in one place through each of them, easing in and out.
//! A [`Constraint::Limb`](super::Constraint::Limb) then brings the leg to
//! the cleaned path.
//!
//! ```
//! use threers::rigging::{contacts, plant, ContactOptions};
//! use threers::Vector3;
//!
//! // A foot that steps, stands for a while drifting a little, and steps.
//! let mut path: Vec<Vector3> = (0..60)
//!     .map(|i| {
//!         let t = i as f32 / 59.0;
//!         let lift = if (0.3..0.7).contains(&t) { 0.0 } else { 0.2 };
//!         Vector3::new(t * 0.02 + if t > 0.7 { t - 0.7 } else { 0.0 }, lift, 0.0)
//!     })
//!     .collect();
//! let up = Vector3::new(0.0, 1.0, 0.0);
//! let down = contacts(&path, 1.0 / 30.0, up, &ContactOptions::default());
//! assert!(down[30] && !down[5]);
//! plant(&mut path, &down, 3);
//! assert_eq!(path[25], path[35]);
//! ```

use crate::animation::{AnimationClip, TrackTarget};
use crate::core::ObjectId;
use crate::math::Vector3;
use crate::scene::Scene;

/// What counts as standing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContactOptions {
    /// How far above the lowest place on its path a joint may be.
    pub height: f32,
    /// How fast it may move, in units a second.
    pub speed: f32,
    /// The fewest frames in a row that count: shorter touches are not
    /// contacts, and shorter gaps in one do not break it.
    pub frames: usize,
}

impl Default for ContactOptions {
    fn default() -> Self {
        ContactOptions {
            height: 0.05,
            speed: 0.3,
            frames: 3,
        }
    }
}

/// Where a joint is in the world at each frame of a clip, `rate` frames a
/// second from its start to its end. The clip is played through the scene,
/// which is left in the clip's last pose.
pub fn world_path(
    scene: &mut Scene,
    clip: &AnimationClip,
    joint: ObjectId,
    rate: f32,
) -> Vec<Vector3> {
    if rate.is_nan() || rate <= 0.0 || !clip.duration.is_finite() {
        return Vec::new();
    }
    let frames = ((clip.duration.max(0.0) * rate).round() as usize).min(1_000_000);
    let mut out = Vec::with_capacity(frames + 1);
    for f in 0..=frames {
        let t = (f as f32 / rate).min(clip.duration.max(0.0));
        for track in &clip.tracks {
            let Some(o) = scene.get_mut(track.object) else {
                continue;
            };
            match track.target {
                TrackTarget::Position => {
                    if let Some(v) = track.sample_vector(t) {
                        o.position = v;
                    }
                }
                TrackTarget::Scale => {
                    if let Some(v) = track.sample_vector(t) {
                        o.scale = v;
                    }
                }
                TrackTarget::Quaternion => {
                    if let Some(q) = track.sample_quaternion(t) {
                        o.quaternion = q;
                    }
                }
                _ => {}
            }
        }
        scene.update_world();
        out.push(super::constraints::place(scene, joint));
    }
    out
}

/// For each frame of a path, whether the joint is standing: near the lowest
/// it goes along `up`, and slow. `dt` is the seconds between frames.
pub fn contacts(path: &[Vector3], dt: f32, up: Vector3, options: &ContactOptions) -> Vec<bool> {
    let up = up.normalize();
    let floor = path.iter().map(|p| p.dot(up)).fold(f32::INFINITY, f32::min);
    let speed = |i: usize| {
        // Over the frames either side, where there are any.
        let (a, b) = (i.saturating_sub(1), (i + 1).min(path.len() - 1));
        if a == b || dt.is_nan() || dt <= 0.0 {
            return 0.0;
        }
        (path[b] - path[a]).length() / ((b - a) as f32 * dt)
    };
    let mut down: Vec<bool> = (0..path.len())
        .map(|i| path[i].dot(up) - floor <= options.height && speed(i) <= options.speed)
        .collect();
    // Gaps too short to be a step are closed, then touches too short to be
    // a stand are dropped.
    for keep in [false, true] {
        let mut i = 0;
        while i < down.len() {
            let start = i;
            while i < down.len() && down[i] == down[start] {
                i += 1;
            }
            let inside = start > 0 && i < down.len();
            let short = i - start < options.frames;
            if down[start] == keep && short && (inside || keep) {
                down[start..i].iter_mut().for_each(|d| *d = !keep);
            }
        }
    }
    down
}

/// Holds a path still through each run of contacts: at the middle of where
/// it was during the run. Over `blend` frames before and after a run the
/// path eases from its own way to the held place and back, so nothing
/// jumps.
pub fn plant(path: &mut [Vector3], contacts: &[bool], blend: usize) {
    let n = path.len().min(contacts.len());
    let was = path[..n].to_vec();
    let mut shift = vec![Vector3::ZERO; n];
    let mut weight = vec![0.0f32; n];
    let mut i = 0;
    while i < n {
        if !contacts[i] {
            i += 1;
            continue;
        }
        let start = i;
        while i < n && contacts[i] {
            i += 1;
        }
        let sum = was[start..i].iter().fold(Vector3::ZERO, |s, p| s + *p);
        let hold = sum * (1.0 / (i - start) as f32);
        for (k, p) in was.iter().enumerate().take(i).skip(start) {
            (shift[k], weight[k]) = (hold - *p, 1.0);
        }
        // Either side, the offset at the run's end fades away.
        for step in 1..=blend {
            let w = 1.0 - step as f32 / (blend + 1) as f32;
            let w = w * w * (3.0 - 2.0 * w);
            if let Some(k) = start
                .checked_sub(step)
                .filter(|&k| !contacts[k] && w > weight[k])
            {
                (shift[k], weight[k]) = ((hold - was[start]) * w, w);
            }
            let k = i - 1 + step;
            if k < n && !contacts[k] && w > weight[k] {
                (shift[k], weight[k]) = ((hold - was[i - 1]) * w, w);
            }
        }
    }
    for k in 0..n {
        path[k] = was[k] + shift[k];
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::animation::KeyframeTrack;
    use crate::core::Object3D;
    use crate::math::Quaternion;

    /// A foot that stands from frame 20 to 39 and from 70 to 89 of 100,
    /// drifting as it stands, and swings over between.
    fn steps() -> Vec<Vector3> {
        (0..100)
            .map(|i| {
                let stand = (20..40).contains(&i) || (70..90).contains(&i);
                let x = match i {
                    0..20 => i as f32 * 0.05,
                    20..40 => 1.0 + (i - 20) as f32 * 0.002,
                    40..70 => 1.04 + (i - 40) as f32 * 0.05,
                    70..90 => 2.54 + (i - 70) as f32 * 0.002,
                    _ => 2.58 + (i - 90) as f32 * 0.05,
                };
                let lift = if stand { 0.0 } else { 0.15 };
                Vector3::new(x, 0.5 + lift, 0.3)
            })
            .collect()
    }

    #[test]
    fn standing_is_found_where_a_foot_is_low_and_slow() {
        let path = steps();
        let up = Vector3::new(0.0, 1.0, 0.0);
        let down = contacts(&path, 1.0 / 30.0, up, &ContactOptions::default());
        for (i, d) in down.iter().enumerate() {
            // A frame at each end of a stand moves fast: its neighbour does.
            let edge = [20, 39, 70, 89].contains(&i);
            let stand = (21..39).contains(&i) || (71..89).contains(&i);
            assert!(edge || *d == stand, "{i}");
        }
        // Low but sliding is not standing; nor is a touch of one frame.
        let slide: Vec<Vector3> = (0..30)
            .map(|i| Vector3::new(i as f32 * 0.1, 0.0, 0.0))
            .collect();
        assert!(contacts(&slide, 1.0 / 30.0, up, &ContactOptions::default())
            .iter()
            .all(|d| !d));
        let mut touch = vec![Vector3::new(0.0, 1.0, 0.0); 30];
        touch[10] = Vector3::ZERO;
        let o = ContactOptions {
            speed: 1e9,
            ..ContactOptions::default()
        };
        assert!(contacts(&touch, 1.0 / 30.0, up, &o).iter().all(|d| !d));
        // A gap of one frame in a stand does not break it.
        let mut still = vec![Vector3::ZERO; 30];
        still[15] = Vector3::new(0.0, 0.2, 0.0);
        still[0] = Vector3::new(0.0, 0.2, 0.0);
        let d = contacts(&still, 1.0 / 30.0, up, &o);
        assert!(d[15] && d[14] && d[29]);
        assert!(contacts(&[], 0.1, up, &o).is_empty());
    }

    #[test]
    fn a_planted_foot_does_not_move_and_nothing_jumps() {
        let mut path = steps();
        let was = path.clone();
        let up = Vector3::new(0.0, 1.0, 0.0);
        let down = contacts(&path, 1.0 / 30.0, up, &ContactOptions::default());
        plant(&mut path, &down, 4);
        let runs = [(21, 39), (71, 89)];
        for (a, b) in runs {
            for i in a..b {
                assert_eq!(path[i], path[a]);
            }
            // Held in the middle of where it drifted.
            assert!((path[a].x - (was[a].x + was[b - 1].x) / 2.0).abs() < 1e-5);
        }
        // Far from a stand the path is untouched, and no frame moves much
        // further than it did.
        assert_eq!(path[5], was[5]);
        assert_eq!(path[55], was[55]);
        for i in 1..100 {
            let (now, then) = (
                (path[i] - path[i - 1]).length(),
                (was[i] - was[i - 1]).length(),
            );
            assert!(now < then + 0.012, "{i}: {now} {then}");
        }
    }

    #[test]
    fn a_path_is_read_off_a_clip() {
        let mut scene = Scene::new();
        let hip = scene.add(Object3D::group());
        let mut o = Object3D::group();
        o.position = Vector3::new(0.0, -1.0, 0.0);
        let foot = scene.add_to(hip, o);
        let z = Vector3::new(0.0, 0.0, 1.0);
        let clip = AnimationClip::new(
            "swing",
            1.0,
            vec![
                KeyframeTrack::vector(
                    hip,
                    TrackTarget::Position,
                    vec![0.0, 1.0],
                    vec![Vector3::ZERO, Vector3::new(2.0, 0.0, 0.0)],
                ),
                KeyframeTrack::quaternion(
                    hip,
                    TrackTarget::Quaternion,
                    vec![0.0, 1.0],
                    vec![
                        Quaternion::identity(),
                        Quaternion::from_axis_angle(z, 1.5707964),
                    ],
                ),
            ],
        );
        let path = world_path(&mut scene, &clip, foot, 10.0);
        assert_eq!(path.len(), 11);
        assert!((path[0] - Vector3::new(0.0, -1.0, 0.0)).length() < 1e-6);
        let half = std::f32::consts::FRAC_PI_4;
        assert!((path[5] - Vector3::new(1.0 + half.sin(), -half.cos(), 0.0)).length() < 1e-5);
        assert!((path[10] - Vector3::new(3.0, 0.0, 0.0)).length() < 1e-5);
        assert!(world_path(&mut scene, &clip, foot, 0.0).is_empty());
    }
}
