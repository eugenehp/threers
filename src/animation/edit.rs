//! Clips cut, retimed, looped, joined, mirrored and thinned.
//!
//! A clip from a file or from motion capture is seldom the clip that is
//! wanted: it runs too long, does not come round to where it began, or goes
//! left where right is needed. These make the clip that is, and leave the
//! one given alone.
//!
//! ```
//! use threers::animation::edit::{make_loop, trim};
//! use threers::animation::{AnimationClip, KeyframeTrack, TrackTarget};
//! use threers::{Object3D, Scene, Vector3};
//!
//! let mut scene = Scene::new();
//! let hand = scene.add(Object3D::group());
//! let wave = AnimationClip::new("wave", 3.0, vec![KeyframeTrack::vector(
//!     hand,
//!     TrackTarget::Position,
//!     vec![0.0, 1.0, 2.0, 3.0],
//!     vec![Vector3::ZERO, Vector3::new(0.0, 1.0, 0.0), Vector3::new(0.0, 0.2, 0.0), Vector3::new(0.0, 0.6, 0.0)],
//! )]);
//! // The middle two seconds, made to end where they begin.
//! let cycle = make_loop(&trim(&wave, 0.5, 2.5), 0.5, None);
//! let track = &cycle.tracks[0];
//! assert_eq!(cycle.duration, 2.0);
//! assert_eq!(track.sample_vector(0.0), track.sample_vector(2.0));
//! ```

use super::{AnimationClip, Interpolation, KeyframeTrack, TrackTarget, TrackValues};
use crate::core::ObjectId;
use crate::math::{Color, Quaternion, Vector3};
use crate::scene::Scene;

/// One value of a track.
#[derive(Debug, Clone, Copy)]
enum Value {
    Vector(Vector3),
    Quaternion(Quaternion),
    Color(Color),
    Scalar(f32),
}

fn at(track: &KeyframeTrack, t: f32) -> Option<Value> {
    Some(match &track.values {
        TrackValues::Vector(_) => Value::Vector(track.sample_vector(t)?),
        TrackValues::Quaternion(_) => Value::Quaternion(track.sample_quaternion(t)?),
        TrackValues::Color(_) => Value::Color(track.sample_color(t)?),
        TrackValues::Scalar(_) => Value::Scalar(track.sample_scalar(t)?),
    })
}

fn key(track: &KeyframeTrack, i: usize) -> Value {
    match &track.values {
        TrackValues::Vector(v) => Value::Vector(v[i]),
        TrackValues::Quaternion(v) => Value::Quaternion(v[i]),
        TrackValues::Color(v) => Value::Color(v[i]),
        TrackValues::Scalar(v) => Value::Scalar(v[i]),
    }
}

/// How many keys a track really has: as many as it has both times and
/// values for.
fn count(track: &KeyframeTrack) -> usize {
    let values = match &track.values {
        TrackValues::Vector(v) => v.len(),
        TrackValues::Quaternion(v) => v.len(),
        TrackValues::Color(v) => v.len(),
        TrackValues::Scalar(v) => v.len(),
    };
    values.min(track.times.len())
}

/// A track like `like` with other keys.
fn rebuilt(like: &KeyframeTrack, keys: Vec<(f32, Value)>) -> KeyframeTrack {
    let times = keys.iter().map(|k| k.0).collect();
    let values = match &like.values {
        TrackValues::Vector(_) => TrackValues::Vector(
            (keys.iter())
                .filter_map(|k| match k.1 {
                    Value::Vector(v) => Some(v),
                    _ => None,
                })
                .collect(),
        ),
        TrackValues::Quaternion(_) => TrackValues::Quaternion(
            (keys.iter())
                .filter_map(|k| match k.1 {
                    Value::Quaternion(v) => Some(v),
                    _ => None,
                })
                .collect(),
        ),
        TrackValues::Color(_) => TrackValues::Color(
            (keys.iter())
                .filter_map(|k| match k.1 {
                    Value::Color(v) => Some(v),
                    _ => None,
                })
                .collect(),
        ),
        TrackValues::Scalar(_) => TrackValues::Scalar(
            (keys.iter())
                .filter_map(|k| match k.1 {
                    Value::Scalar(v) => Some(v),
                    _ => None,
                })
                .collect(),
        ),
    };
    KeyframeTrack {
        object: like.object,
        target: like.target,
        times,
        values,
        interpolation: like.interpolation,
    }
}

fn keys(track: &KeyframeTrack) -> Vec<(f32, Value)> {
    (0..count(track))
        .map(|i| (track.times[i], key(track, i)))
        .collect()
}

fn mix(a: Value, b: Value, t: f32) -> Value {
    match (a, b) {
        (Value::Vector(a), Value::Vector(b)) => Value::Vector(a.lerp(b, t)),
        (Value::Quaternion(a), Value::Quaternion(b)) => Value::Quaternion(a.slerp(b, t)),
        (Value::Color(a), Value::Color(b)) => Value::Color(Color::new(
            a.r + (b.r - a.r) * t,
            a.g + (b.g - a.g) * t,
            a.b + (b.b - a.b) * t,
        )),
        (Value::Scalar(a), Value::Scalar(b)) => Value::Scalar(a + (b - a) * t),
        (a, _) => a,
    }
}

/// How far apart two values are: in their own units, or radians.
fn apart(a: Value, b: Value) -> f32 {
    match (a, b) {
        (Value::Vector(a), Value::Vector(b)) => (a - b).length(),
        (Value::Quaternion(a), Value::Quaternion(b)) => {
            // By the sine of half the angle, which is exact where the
            // cosine is too near one to tell small angles apart.
            let d = a.invert() * b;
            2.0 * (d.x * d.x + d.y * d.y + d.z * d.z).sqrt().min(1.0).asin()
        }
        (Value::Color(a), Value::Color(b)) => (a.r - b.r)
            .abs()
            .max((a.g - b.g).abs())
            .max((a.b - b.b).abs()),
        (Value::Scalar(a), Value::Scalar(b)) => (a - b).abs(),
        _ => f32::INFINITY,
    }
}

/// Poses a scene as a clip has it at a time: positions, rotations and
/// scales. Other tracks are a mixer's to apply.
pub fn apply_clip(scene: &mut Scene, clip: &AnimationClip, time: f32) {
    for track in &clip.tracks {
        let Some(o) = scene.get_mut(track.object) else {
            continue;
        };
        match (track.target, at(track, time)) {
            (TrackTarget::Position, Some(Value::Vector(v))) => o.position = v,
            (TrackTarget::Scale, Some(Value::Vector(v))) => o.scale = v,
            (TrackTarget::Quaternion, Some(Value::Quaternion(q))) => o.quaternion = q,
            _ => {}
        }
    }
}

/// The part of a clip from `from` to `to` seconds, starting at nothing.
/// Each track gets a key at both ends with the value it had there.
pub fn trim(clip: &AnimationClip, from: f32, to: f32) -> AnimationClip {
    let (from, to) = (from.max(0.0), to.min(clip.duration).max(from.max(0.0)));
    let tracks = (clip.tracks.iter())
        .map(|track| {
            let mut out: Vec<(f32, Value)> = Vec::new();
            out.extend(at(track, from).map(|v| (0.0, v)));
            out.extend(
                keys(track)
                    .into_iter()
                    .filter(|k| k.0 > from && k.0 < to)
                    .map(|k| (k.0 - from, k.1)),
            );
            if to > from {
                out.extend(at(track, to).map(|v| (to - from, v)));
            }
            rebuilt(track, out)
        })
        .collect();
    AnimationClip::new(clip.name.clone(), to - from, tracks)
}

/// A clip played at another speed: `factor` 2 takes twice as long.
pub fn scale_time(clip: &AnimationClip, factor: f32) -> AnimationClip {
    let factor = if factor > 0.0 && factor.is_finite() {
        factor
    } else {
        1.0
    };
    let mut out = clip.clone();
    out.duration *= factor;
    for t in &mut out.tracks {
        t.times.iter_mut().for_each(|t| *t *= factor);
    }
    out
}

/// A clip played backwards.
pub fn reverse(clip: &AnimationClip) -> AnimationClip {
    let tracks = (clip.tracks.iter())
        .map(|track| {
            let mut all = keys(track);
            all.reverse();
            all.iter_mut().for_each(|k| k.0 = clip.duration - k.0);
            // A held value is held from the key before it.
            if track.interpolation == Interpolation::Step {
                for i in 0..all.len().saturating_sub(1) {
                    all[i].1 = all[i + 1].1;
                }
            }
            rebuilt(track, all)
        })
        .collect();
    AnimationClip::new(clip.name.clone(), clip.duration, tracks)
}

/// A clip with its time bent: `duration` seconds long, showing at each
/// moment the pose the old clip had at `warp(share)` of its own length,
/// where `share` runs from 0 to 1 over the new one. `|s| s * s` starts
/// slowly; `|s| 1.0 - s` runs backwards. Read off `rate` times a second.
pub fn time_warp(
    clip: &AnimationClip,
    duration: f32,
    rate: f32,
    warp: impl Fn(f32) -> f32,
) -> AnimationClip {
    if rate.is_nan() || rate <= 0.0 || duration.is_nan() || duration <= 0.0 {
        return trim(clip, 0.0, 0.0);
    }
    let frames = ((duration * rate).ceil() as usize).clamp(1, 1_000_000);
    let tracks = (clip.tracks.iter())
        .map(|track| {
            let all = (0..=frames)
                .filter_map(|f| {
                    let share = f as f32 / frames as f32;
                    let then = (warp(share) * clip.duration).clamp(0.0, clip.duration);
                    at(track, then).map(|v| (share * duration, v))
                })
                .collect();
            rebuilt(track, all)
        })
        .collect();
    AnimationClip::new(clip.name.clone(), duration, tracks)
}

/// A clip read off `rate` times a second, every track keyed at the same
/// times.
pub fn resample(clip: &AnimationClip, rate: f32) -> AnimationClip {
    time_warp(clip, clip.duration, rate, |s| s)
}

/// What `from` must be changed by to be `to`, `share` of it.
fn towards(from: Value, to: Value, share: f32) -> impl Fn(Value) -> Value {
    move |v| match (from, to, v) {
        (Value::Vector(a), Value::Vector(b), Value::Vector(v)) => {
            Value::Vector(v + (b - a) * share)
        }
        (Value::Quaternion(a), Value::Quaternion(b), Value::Quaternion(v)) => {
            let step = Quaternion::identity().slerp((b * a.invert()).normalize(), share);
            Value::Quaternion((step * v).normalize())
        }
        (Value::Scalar(a), Value::Scalar(b), Value::Scalar(v)) => {
            Value::Scalar(v + (b - a) * share)
        }
        (Value::Color(_), Value::Color(_), v) => mix(v, to, share),
        (_, _, v) => v,
    }
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// A clip that ends in the pose it begins in, so that it can be played
/// round and round. Over its last `blend` seconds each track is eased by
/// what it is short of its first value, so nothing before that changes and
/// nothing jumps.
///
/// `travels`, if given, is an object whose position is left alone: the hips
/// of a walk that goes somewhere, which should go on from where they are
/// each time round and not be pulled back to the start.
pub fn make_loop(clip: &AnimationClip, blend: f32, travels: Option<ObjectId>) -> AnimationClip {
    let blend = blend.clamp(0.0, clip.duration);
    let start = clip.duration - blend;
    let tracks = (clip.tracks.iter())
        .map(|track| {
            let free =
                travels == Some(track.object) && matches!(track.target, TrackTarget::Position);
            let (Some(first), Some(last)) = (at(track, 0.0), at(track, clip.duration)) else {
                return track.clone();
            };
            if free || count(track) < 2 || blend <= 0.0 {
                return track.clone();
            }
            // Keys at the ends of the blend, so that it starts and ends
            // where it should whatever keys there were.
            let mut all = keys(track);
            for t in [start, clip.duration] {
                if !all.iter().any(|k| k.0 == t)
                    && let Some(v) = at(track, t)
                {
                    let i = all.partition_point(|k| k.0 < t);
                    all.insert(i, (t, v));
                }
            }
            for k in all.iter_mut().filter(|k| k.0 > start) {
                let share = smooth((k.0 - start) / blend);
                k.1 = towards(last, first, share)(k.1);
            }
            rebuilt(track, all)
        })
        .collect();
    AnimationClip::new(clip.name.clone(), clip.duration, tracks)
}

fn heading(q: Quaternion) -> f32 {
    let ahead = q * Vector3::new(0.0, 0.0, 1.0);
    ahead.x.atan2(ahead.z)
}

/// One clip and then another, as one: the second taken up where the first
/// leaves off, the two mixed over `blend` seconds.
///
/// `root`, if given, is the object that carries the figure over the ground
/// (its hips). The second clip is then moved and turned about the up axis,
/// +y, so that its root starts where the first's is as the blend begins,
/// facing the same way: a walk that ends anywhere joins a walk that was
/// made at the origin. Heights are kept.
///
/// A track that only one of the clips has holds its value through the
/// other's part. The result is as long as both less the blend.
pub fn stitch(
    a: &AnimationClip,
    b: &AnimationClip,
    blend: f32,
    root: Option<ObjectId>,
) -> AnimationClip {
    let blend = blend.clamp(0.0, a.duration.min(b.duration));
    let join = a.duration - blend;
    let of = |clip: &AnimationClip, object: ObjectId, target: TrackTarget| {
        (clip.tracks.iter()).position(|t| t.object == object && same(t.target, target))
    };
    // Where the second clip's ground is, against the first's.
    let mut turn = Quaternion::identity();
    let mut shift = Vector3::ZERO;
    let mut pivot = Vector3::ZERO;
    if let Some(root) = root {
        let place = |clip: &AnimationClip, t: f32| {
            of(clip, root, TrackTarget::Position).and_then(|i| clip.tracks[i].sample_vector(t))
        };
        let facing = |clip: &AnimationClip, t: f32| {
            of(clip, root, TrackTarget::Quaternion)
                .and_then(|i| clip.tracks[i].sample_quaternion(t))
        };
        if let (Some(qa), Some(qb)) = (facing(a, join), facing(b, 0.0)) {
            let up = Vector3::new(0.0, 1.0, 0.0);
            turn = Quaternion::from_axis_angle(up, heading(qa) - heading(qb));
        }
        if let (Some(pa), Some(pb)) = (place(a, join), place(b, 0.0)) {
            pivot = pb;
            shift = Vector3::new(pa.x - pb.x, 0.0, pa.z - pb.z);
        }
    }
    let moved = |track: &KeyframeTrack, v: Value| match (v, root == Some(track.object)) {
        (Value::Vector(p), true) if matches!(track.target, TrackTarget::Position) => {
            Value::Vector(pivot + turn * (p - pivot) + shift)
        }
        (Value::Quaternion(q), true) if matches!(track.target, TrackTarget::Quaternion) => {
            Value::Quaternion((turn * q).normalize())
        }
        (v, _) => v,
    };
    let mut tracks = Vec::new();
    for ta in &a.tracks {
        let tb = of(b, ta.object, ta.target).map(|i| &b.tracks[i]);
        let mut all: Vec<(f32, Value)> = keys(ta).into_iter().filter(|k| k.0 < join).collect();
        let Some(tb) = tb else {
            // Only in the first: as it was, then held.
            all = keys(ta);
            tracks.push(rebuilt(ta, all));
            continue;
        };
        // Through the blend, at every key either has there and its ends.
        let mut times: Vec<f32> = vec![join, a.duration];
        times.extend(ta.times.iter().filter(|t| **t > join && **t < a.duration));
        times.extend(
            tb.times
                .iter()
                .map(|t| t + join)
                .filter(|t| *t > join && *t < a.duration),
        );
        times.sort_by(f32::total_cmp);
        times.dedup();
        for t in times {
            let (Some(va), Some(vb)) = (at(ta, t), at(tb, t - join)) else {
                continue;
            };
            let share = if blend > 0.0 {
                smooth((t - join) / blend)
            } else {
                1.0
            };
            all.push((t, mix(va, moved(tb, vb), share)));
        }
        all.extend(
            keys(tb)
                .into_iter()
                .filter(|k| k.0 > blend)
                .map(|k| (k.0 + join, moved(tb, k.1))),
        );
        tracks.push(rebuilt(ta, all));
    }
    for tb in &b.tracks {
        if of(a, tb.object, tb.target).is_some() {
            continue;
        }
        // Only in the second: it starts as the blend does.
        let all = keys(tb)
            .into_iter()
            .map(|k| (k.0 + join, moved(tb, k.1)))
            .collect();
        tracks.push(rebuilt(tb, all));
    }
    AnimationClip::new(a.name.clone(), join + b.duration, tracks)
}

fn same(a: TrackTarget, b: TrackTarget) -> bool {
    match (a, b) {
        (TrackTarget::MorphWeight { index: a }, TrackTarget::MorphWeight { index: b }) => a == b,
        _ => std::mem::discriminant(&a) == std::mem::discriminant(&b),
    }
}

/// A clip with left and right changed over: a turn to the left made a turn
/// to the right, a limp moved to the other leg.
///
/// Positions are reflected in x and rotations about it, and each pair of
/// `pairs` (a left joint and its right) take each other's tracks; joints
/// in no pair are on the middle and are reflected in place. This is the
/// mirror of the motion for a skeleton whose rest pose is itself the same
/// on both sides with its joints' axes along the world's, as motion capture
/// and most game skeletons are.
pub fn mirror(clip: &AnimationClip, pairs: &[(ObjectId, ObjectId)]) -> AnimationClip {
    let other = |o: ObjectId| {
        (pairs.iter())
            .find_map(|&(l, r)| (l == o).then_some(r).or((r == o).then_some(l)))
            .unwrap_or(o)
    };
    let tracks = (clip.tracks.iter())
        .map(|track| {
            let all = (keys(track).into_iter())
                .map(|(t, v)| {
                    let v = match (v, track.target) {
                        (Value::Vector(p), TrackTarget::Position) => {
                            Value::Vector(Vector3::new(-p.x, p.y, p.z))
                        }
                        (Value::Quaternion(q), _) => {
                            Value::Quaternion(Quaternion::new(q.x, -q.y, -q.z, q.w))
                        }
                        (v, _) => v,
                    };
                    (t, v)
                })
                .collect();
            let mut out = rebuilt(track, all);
            out.object = other(track.object);
            out
        })
        .collect();
    AnimationClip::new(clip.name.clone(), clip.duration, tracks)
}

/// A clip with the keys left out that say nothing: those that lie within
/// `distance` (for positions, scales and numbers) or `angle` radians (for
/// rotations) of a straight line between the keys kept. A clip baked from
/// a simulation or from motion capture has a key a frame on every joint,
/// and needs a tenth of them. Held tracks are left as they are.
pub fn reduce(clip: &AnimationClip, distance: f32, angle: f32) -> AnimationClip {
    let tracks = (clip.tracks.iter())
        .map(|track| {
            let all = keys(track);
            if all.len() < 3 || track.interpolation == Interpolation::Step {
                return track.clone();
            }
            let within = match track.values {
                TrackValues::Quaternion(_) => angle,
                _ => distance,
            }
            .max(0.0);
            let mut keep = vec![false; all.len()];
            (keep[0], keep[all.len() - 1]) = (true, true);
            let mut spans = vec![(0, all.len() - 1)];
            while let Some((a, b)) = spans.pop() {
                let mut worst = (within, None);
                for i in a + 1..b {
                    let t = (all[i].0 - all[a].0) / (all[b].0 - all[a].0);
                    let off = apart(mix(all[a].1, all[b].1, t), all[i].1);
                    if off > worst.0 {
                        worst = (off, Some(i));
                    }
                }
                if let Some(i) = worst.1 {
                    keep[i] = true;
                    spans.extend([(a, i), (i, b)]);
                }
            }
            let kept = all
                .into_iter()
                .zip(keep)
                .filter(|k| k.1)
                .map(|k| k.0)
                .collect();
            rebuilt(track, kept)
        })
        .collect();
    AnimationClip::new(clip.name.clone(), clip.duration, tracks)
}
