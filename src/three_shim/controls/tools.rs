//! Cinematic camera and motion helpers: `speedRamp` and the easing tables,
//! `CameraPath`'s curve sampling and arc-length table, `CameraAnimator`'s
//! orbit / vertigo / fly steps, `ShotTimeline`'s shot scheduling, `Tween`,
//! `Spring`, `Timeline`, `PoseBlend`, and `QuadView`'s layout size.
//!
//! The JS classes keep their public fields and their objects; they pass
//! numbers here and build `Vector3`s from what comes back. User callbacks
//! (a ramp or easing given as a function, `onUpdate`, a time-remap function)
//! stay in JS and are called there with the values computed here.

/// A point or direction.
pub type V3 = [f64; 3];

/// JS `Math.max(a, b)`: NaN wins, and +0 beats -0.
pub fn js_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a > b || (a == b && b.is_sign_negative()) {
        a
    } else {
        b
    }
}

/// JS `Math.min(a, b)`: NaN wins, and -0 beats +0.
pub fn js_min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a < b || (a == b && a.is_sign_negative()) {
        a
    } else {
        b
    }
}

/// `Math.min(1, Math.max(0, t))`.
pub fn clamp01(t: f64) -> f64 {
    js_min(1.0, js_max(0.0, t))
}

/// `Math.max(0, x)`.
pub fn non_neg(x: f64) -> f64 {
    js_max(0.0, x)
}

/// `a + (b - a) * t`, as `_lerpScalar` and `Vector3.lerpVectors` compute it.
pub fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

fn lerp3(a: V3, b: V3, t: f64) -> V3 {
    [
        lerp(a[0], b[0], t),
        lerp(a[1], b[1], t),
        lerp(a[2], b[2], t),
    ]
}

fn sub3(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn length3(v: V3) -> f64 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

/// `Vector3.normalize`: divide by the length, or by 1 for a zero vector.
fn normalize3(v: V3) -> V3 {
    let len = length3(v);
    let s = 1.0 / if len == 0.0 || len.is_nan() { 1.0 } else { len };
    [v[0] * s, v[1] * s, v[2] * s]
}

/// The camera helpers' easing table (`_CAM_EASINGS`), or None for a name
/// it lacks.
pub fn cam_easing(kind: &str, t: f64) -> Option<f64> {
    Some(match kind {
        "linear" => t,
        "quadIn" => t * t,
        "quadOut" => t * (2.0 - t),
        "cubicIn" => t * t * t,
        "cubicOut" => 1.0 - (1.0 - t).powf(3.0),
        "cubicInOut" => cubic_in_out(t),
        "smooth" => smooth(t),
        "smootherstep" => smootherstep(t),
        _ => return None,
    })
}

fn cubic_in_out(t: f64) -> f64 {
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powf(3.0) / 2.0
    }
}

fn smooth(t: f64) -> f64 {
    t * t * (3.0 - 2.0 * t)
}

fn smootherstep(t: f64) -> f64 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

/// `speedRamp(kind, t, { easeIn, easeOut })` for a named ramp (None is
/// linear): `t` clamped to 0..1 and shaped. `inOut` / `ramp` ease in over
/// `easeIn`, cruise, and ease out over `easeOut`; an unknown name is
/// `cubicInOut`.
pub fn speed_ramp(kind: Option<&str>, t: f64, ease_in: Option<f64>, ease_out: Option<f64>) -> f64 {
    let t = clamp01(t);
    match kind {
        None | Some("linear") => t,
        Some("smooth") => smooth(t),
        Some("smoother" | "smootherstep") => smootherstep(t),
        Some("inOut" | "ramp") => {
            let a = clamp01(ease_in.unwrap_or(0.25));
            let b = js_min(1.0 - a, non_neg(ease_out.unwrap_or(0.25)));
            let mid = 1.0 - a - b;
            if t <= a {
                if a <= 1e-8 {
                    return 0.0;
                }
                return a * smooth(t / a);
            }
            if t >= 1.0 - b {
                if b <= 1e-8 {
                    return 1.0;
                }
                let u = (t - (1.0 - b)) / b;
                return a + mid + b * smooth(u);
            }
            a + mid * ((t - a) / js_max(1e-8, mid))
        }
        Some(name) => cam_easing(name, t).unwrap_or_else(|| cubic_in_out(t)),
    }
}

/// The motion primitives' easing table (`_EASING_FNS`), or None for a name
/// it lacks.
pub fn easing(name: &str, t: f64) -> Option<f64> {
    Some(match name {
        "linear" => t,
        "quadIn" => t * t,
        "quadOut" => t * (2.0 - t),
        "quadInOut" => {
            if t < 0.5 {
                2.0 * t * t
            } else {
                -1.0 + (4.0 - 2.0 * t) * t
            }
        }
        "cubicIn" => t * t * t,
        "cubicOut" => {
            let u = 1.0 - t;
            1.0 - u * u * u
        }
        "cubicInOut" => cubic_in_out(t),
        "smooth" => smooth(t),
        "smoother" => smootherstep(t),
        "backOut" => {
            let c = 1.70158;
            let u = t - 1.0;
            1.0 + u * u * ((c + 1.0) * u + c)
        }
        _ => return None,
    })
}

/// `_ease(name, t)` for a named easing: `t` clamped, an unknown name linear.
pub fn ease(name: Option<&str>, t: f64) -> f64 {
    let t = clamp01(t);
    name.and_then(|n| easing(n, t)).unwrap_or(t)
}

/// How a `CameraPath` interpolates its points.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CurveKind {
    Linear,
    Bezier,
    /// Catmull-Rom through every point: the default, and any unknown name.
    Catmull,
}

impl CurveKind {
    pub fn from_name(name: Option<&str>) -> Self {
        match name {
            Some("bezier") => Self::Bezier,
            Some("linear") => Self::Linear,
            _ => Self::Catmull,
        }
    }
}

fn sample_linear(points: &[V3], u: f64) -> V3 {
    let n = (points.len() - 1) as f64;
    let f = u * n;
    let i = js_min(n - 1.0, f.floor());
    let t = f - i;
    let i = i as usize;
    lerp3(points[i], points[i + 1], t)
}

fn sample_bezier(points: &[V3], u: f64) -> V3 {
    let segments = ((points.len() - 1) / 3) as f64;
    if segments <= 0.0 {
        return sample_linear(points, u);
    }
    let f = u * segments;
    let s = js_min(segments - 1.0, f.floor());
    let t = f - s;
    let i = s as usize * 3;
    let (p0, c0, c1, p1) = (points[i], points[i + 1], points[i + 2], points[i + 3]);
    let omt = 1.0 - t;
    let axis = |k: usize| {
        omt * omt * omt * p0[k]
            + 3.0 * omt * omt * t * c0[k]
            + 3.0 * omt * t * t * c1[k]
            + t * t * t * p1[k]
    };
    [axis(0), axis(1), axis(2)]
}

fn sample_catmull(points: &[V3], u: f64) -> V3 {
    let last = points.len() - 1;
    let n = last as f64;
    let f = u * n;
    let i = js_min(n - 1.0, f.floor());
    let t = f - i;
    let i = i as usize;
    let p0 = points[i.saturating_sub(1)];
    let p1 = points[i];
    let p2 = points[last.min(i + 1)];
    let p3 = points[last.min(i + 2)];
    let t2 = t * t;
    let t3 = t2 * t;
    let axis = |k: usize| {
        (-0.5 * t3 + t2 - 0.5 * t) * p0[k]
            + (1.5 * t3 - 2.5 * t2 + 1.0) * p1[k]
            + (-1.5 * t3 + 2.0 * t2 + 0.5 * t) * p2[k]
            + (0.5 * t3 - 0.5 * t2) * p3[k]
    };
    [axis(0), axis(1), axis(2)]
}

/// The point at `u` (clamped to 0..1) along `points`: the origin for none,
/// the point itself for one.
pub fn sample_curve(points: &[V3], kind: CurveKind, u: f64) -> V3 {
    match points.len() {
        0 => return [0.0; 3],
        1 => return points[0],
        _ => {}
    }
    // A NaN `u` would index out of range below; the JS reads `undefined`
    // there and yields NaN coordinates.
    let u = clamp01(u);
    if u.is_nan() {
        return [f64::NAN; 3];
    }
    match kind {
        CurveKind::Bezier => sample_bezier(points, u),
        CurveKind::Linear => sample_linear(points, u),
        CurveKind::Catmull => sample_catmull(points, u),
    }
}

/// Samples `rebuildArcLength` takes along the curve.
pub const ARC_SAMPLES: usize = 64;

/// Cumulative chord lengths at `ARC_SAMPLES` + 1 even parameter steps
/// (`[0]` for fewer than two points); the last is the total length.
pub fn arc_lengths(points: &[V3], kind: CurveKind) -> Vec<f64> {
    let mut lengths = vec![0.0];
    if points.len() < 2 {
        return lengths;
    }
    let mut prev = sample_curve(points, kind, 0.0);
    let mut acc = 0.0;
    for i in 1..=ARC_SAMPLES {
        let p = sample_curve(points, kind, i as f64 / ARC_SAMPLES as f64);
        acc += length3(sub3(p, prev));
        lengths.push(acc);
        prev = p;
    }
    lengths
}

/// The curve parameter a fraction `t` of the way along by arc length.
pub fn arc_parameter(lengths: &[f64], total_length: f64, t: f64) -> f64 {
    if lengths.len() < 2 || total_length <= 1e-8 {
        return t;
    }
    let want = t * total_length;
    let (mut lo, mut hi) = (0, lengths.len() - 1);
    while lo + 1 < hi {
        let mid = (lo + hi) >> 1;
        if lengths[mid] < want {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let (l0, l1) = (lengths[lo], lengths[hi]);
    let local = (want - l0) / js_max(1e-8, l1 - l0);
    let last = (lengths.len() - 1) as f64;
    let u0 = lo as f64 / last;
    let u1 = hi as f64 / last;
    u0 + (u1 - u0) * local
}

/// What a `CameraPath` looks at besides its eye curve.
#[derive(Debug, Clone, Copy)]
pub struct PathInterest<'a> {
    /// An interest curve, used when it has two or more points.
    pub points: &'a [V3],
    pub kind: CurveKind,
    pub fixed_target: Option<V3>,
    /// World units ahead along the eye curve.
    pub look_ahead: f64,
}

/// `CameraPath.sampleTarget` at arc parameter `u`: the interest curve, else
/// the fixed target, else a point `look_ahead` ahead on the eye curve, else
/// one unit along the curve's direction.
pub fn sample_target(
    eye_points: &[V3],
    eye_kind: CurveKind,
    interest: PathInterest,
    total_length: f64,
    u: f64,
) -> V3 {
    if interest.points.len() >= 2 {
        return sample_curve(interest.points, interest.kind, u);
    }
    if let Some(t) = interest.fixed_target {
        return t;
    }
    if interest.look_ahead > 0.0 && total_length > 1e-6 {
        let ahead = js_min(1.0, u + interest.look_ahead / total_length);
        return sample_curve(eye_points, eye_kind, ahead);
    }
    let eye = sample_curve(eye_points, eye_kind, u);
    let next = sample_curve(eye_points, eye_kind, js_min(1.0, u + 0.01));
    let dir = sub3(next, eye);
    if dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2] < 1e-10 {
        return [eye[0] + 0.0, eye[1] + 0.0, eye[2] + -1.0];
    }
    let d = normalize3(dir);
    [eye[0] + d[0], eye[1] + d[1], eye[2] + d[2]]
}

/// A camera pose: position, look-at target, vertical fov in degrees.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CamPose {
    pub position: V3,
    pub target: V3,
    pub fov: f64,
}

impl CamPose {
    /// Position, target and fov eased `s` of the way to `to`.
    pub fn lerp(&self, to: &CamPose, s: f64) -> CamPose {
        CamPose {
            position: lerp3(self.position, to.position, s),
            target: lerp3(self.target, to.target, s),
            fov: self.fov + (to.fov - self.fov) * s,
        }
    }
}

/// `CameraAnimator.update`'s clock: elapsed time after `dt` (negative steps
/// ignored) and the progress through `duration`, 1 when it is zero.
pub fn animator_step(elapsed: f64, duration: f64, dt: f64) -> (f64, f64) {
    let elapsed = elapsed + non_neg(dt);
    let u = if duration <= 0.0 {
        1.0
    } else {
        js_min(1.0, elapsed / duration)
    };
    (elapsed, u)
}

/// `CameraAnimator.orbitBy`'s destination: the eye moved on the sphere about
/// `target` by azimuth / elevation (radians, elevation kept off the poles)
/// and its radius changed by `radius_delta`.
pub fn orbit_by(eye: V3, target: V3, azimuth: f64, elevation: f64, radius_delta: f64) -> V3 {
    let off = sub3(eye, target);
    let r0 = js_max(1e-4, length3(off));
    let phi0 = js_min(1.0, js_max(-1.0, off[1] / r0)).acos();
    let theta0 = off[0].atan2(off[2]);
    let r1 = js_max(1e-4, r0 + radius_delta);
    let phi1 = js_min(std::f64::consts::PI - 1e-3, js_max(1e-3, phi0 + elevation));
    let theta1 = theta0 + azimuth;
    [
        target[0] + r1 * phi1.sin() * theta1.sin(),
        target[1] + r1 * phi1.cos(),
        target[2] + r1 * phi1.sin() * theta1.cos(),
    ]
}

/// `CameraAnimator.vertigo`'s destination: the eye moved along the view axis
/// so that going from `fov0` to `fov1` keeps the subject's framing.
pub fn vertigo(eye: V3, target: V3, fov0: f64, fov1: f64) -> V3 {
    let dist0 = js_max(1e-4, length3(sub3(eye, target)));
    let half0 = (fov0 * std::f64::consts::PI) / 360.0;
    let half1 = (fov1 * std::f64::consts::PI) / 360.0;
    let dist1 = dist0 * half0.tan() / js_max(1e-6, half1.tan());
    let dir = normalize3(sub3(eye, target));
    [
        target[0] + dir[0] * dist1,
        target[1] + dir[1] * dist1,
        target[2] + dir[2] * dist1,
    ]
}

/// `ShotTimeline.duration`: the shots' durations summed, a missing (NaN) or
/// negative one counting 0.
pub fn shots_duration(durations: &[f64]) -> f64 {
    durations
        .iter()
        .fold(0.0, |s, &d| s + non_neg(if d.is_nan() { 0.0 } else { d }))
}

/// `ShotTimeline.seek`: `time` clamped to the timeline, or wrapped when
/// looping; 0 for an empty one.
pub fn shots_seek(time: f64, total: f64, looping: bool) -> f64 {
    if total <= 0.0 {
        return 0.0;
    }
    let t = non_neg(time);
    if looping {
        t % total
    } else {
        js_min(total, t)
    }
}

/// The shot playing at `time` and the time into it; the last shot holds past
/// the end, and (0, 0) when there are none.
pub fn shot_at(durations: &[f64], time: f64) -> (usize, f64) {
    let mut acc = 0.0;
    for (i, &d) in durations.iter().enumerate() {
        let end = acc + d;
        if time < end || i + 1 == durations.len() {
            return (i, non_neg(time - acc));
        }
        acc = end;
    }
    (0, 0.0)
}

/// Progress through a shot of `duration` at `local` seconds into it.
pub fn shot_progress(duration: f64, local: f64) -> f64 {
    if duration <= 0.0 {
        1.0
    } else {
        js_min(1.0, js_max(0.0, local / duration))
    }
}

/// A blend transition's raw progress `local` seconds into a shot, before its
/// ramp; None once the blend (default 0.5 s, at most the shot) is over.
pub fn shot_blend(shot_duration: f64, blend_duration: Option<f64>, local: f64) -> Option<f64> {
    let dur = js_min(shot_duration, non_neg(blend_duration.unwrap_or(0.5)));
    (dur > 0.0 && local < dur).then(|| local / dur)
}

/// One `Tween.update`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TweenStep {
    pub elapsed: f64,
    /// False while still in the delay: nothing to update.
    pub active: bool,
    /// Progress through the current cycle before easing, reversed on yoyo's
    /// odd cycles.
    pub u: f64,
    pub finished: bool,
}

/// `Tween.update(dt)`'s clock: `repeat` extra cycles (infinite allowed),
/// after `delay`.
pub fn tween_step(
    elapsed: f64,
    delay: f64,
    duration: f64,
    repeat: f64,
    yoyo: bool,
    dt: f64,
) -> TweenStep {
    let elapsed = elapsed + non_neg(dt);
    let active = elapsed - delay;
    if active < 0.0 {
        return TweenStep {
            elapsed,
            active: false,
            u: 0.0,
            finished: false,
        };
    }
    let dur = if duration == 0.0 || duration.is_nan() {
        1e-8
    } else {
        duration
    };
    let mut cycle = (active / dur).floor();
    let mut u = (active % dur) / dur;
    let max_cycles = repeat + 1.0;
    let mut finished = false;
    if cycle >= max_cycles {
        u = 1.0;
        finished = true;
        cycle = max_cycles - 1.0;
    }
    if yoyo && cycle % 2.0 == 1.0 {
        u = 1.0 - u;
    }
    TweenStep {
        elapsed,
        active: true,
        u,
        finished,
    }
}

/// Whether a spring is at rest: within `rest` of its target and slower than
/// `rest`. One component compares absolute values, more compare lengths.
pub fn spring_settled(value: &[f64], velocity: &[f64], target: &[f64], rest: f64) -> bool {
    let norm = |v: &mut dyn Iterator<Item = f64>| -> f64 {
        let v: Vec<f64> = v.collect();
        if v.len() == 1 {
            v[0].abs()
        } else {
            v.iter().fold(0.0, |s, x| s + x * x).sqrt()
        }
    };
    let d = norm(&mut value.iter().zip(target).map(|(v, t)| v - t));
    let v = norm(&mut velocity.iter().copied());
    d < rest && v < rest
}

/// `Spring.update(dt)`: one semi-implicit Euler step of a damped spring
/// (angular frequency `w`, damping ratio `z`) towards `target`, snapping to
/// it at rest. Value and velocity are updated in place; a non-finite or
/// non-positive `dt` changes nothing.
pub fn spring_step(
    value: &mut [f64],
    velocity: &mut [f64],
    target: &[f64],
    w: f64,
    z: f64,
    rest: f64,
    dt: f64,
) {
    if !dt.is_finite() || dt <= 0.0 {
        return;
    }
    for k in 0..value.len() {
        let x = value[k] - target[k];
        let a = -2.0 * z * w * velocity[k] - w * w * x;
        velocity[k] += a * dt;
        value[k] += velocity[k] * dt;
    }
    if spring_settled(value, velocity, target, rest) {
        value.copy_from_slice(target);
        velocity.fill(0.0);
    }
}

/// `Timeline.add`'s new overall duration.
pub fn timeline_end(duration: f64, start: f64, track_duration: f64) -> f64 {
    js_max(duration, start + track_duration)
}

/// `Timeline.seek`'s local time: wrapped when repeating forever, else
/// clamped to the timeline (untouched when it is empty).
pub fn timeline_wrap(time: f64, duration: f64, repeat: f64) -> f64 {
    if duration <= 0.0 {
        return time;
    }
    if repeat == f64::INFINITY {
        ((time % duration) + duration) % duration
    } else {
        js_min(duration, js_max(0.0, time))
    }
}

/// `Timeline.update`'s seek time.
pub fn timeline_advance(elapsed: f64, dt: f64, speed: f64) -> f64 {
    elapsed + dt * speed
}

/// A piecewise-linear time remap through `(times[i], values[i])` samples,
/// held flat past either end; `t` itself with no samples.
pub fn timeline_remap(times: &[f64], values: &[f64], t: f64) -> f64 {
    let n = times.len().min(values.len());
    if n == 0 {
        return t;
    }
    if t <= times[0] {
        return values[0];
    }
    if t >= times[n - 1] {
        return values[n - 1];
    }
    for i in 0..n - 1 {
        if t >= times[i] && t <= times[i + 1] {
            let span = times[i + 1] - times[i];
            let span = if span == 0.0 || span.is_nan() {
                1.0
            } else {
                span
            };
            let u = (t - times[i]) / span;
            return values[i] + (values[i + 1] - values[i]) * u;
        }
    }
    t
}

/// A track's progress at `time` before easing, clamped; None for a track
/// without duration (whose progress is 0).
pub fn timeline_progress(time: f64, start: f64, duration: f64) -> Option<f64> {
    if duration <= 0.0 {
        return None;
    }
    Some(clamp01((time - start) / duration))
}

/// The stable order that sorts markers by time, as `Array.prototype.sort`
/// with `(a, b) => a.time - b.time` leaves them.
pub fn marker_order(times: &[f64]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..times.len()).collect();
    // Insertion sort: stable, and an inconsistent (NaN) comparison cannot
    // make it panic.
    for i in 1..order.len() {
        let mut j = i;
        while j > 0 && times[order[j - 1]] - times[order[j]] > 0.0 {
            order.swap(j - 1, j);
            j -= 1;
        }
    }
    order
}

/// The last marker (by sorted time) at or before `time`.
pub fn marker_at(times: &[f64], time: f64) -> Option<usize> {
    let mut hit = None;
    for (i, &t) in times.iter().enumerate() {
        if t <= time {
            hit = Some(i);
        } else {
            break;
        }
    }
    hit
}

/// One `PoseBlend.update` during a fade: elapsed time, raw progress and the
/// `cubicInOut`-eased weight.
pub fn pose_blend_step(elapsed: f64, duration: f64, dt: f64) -> (f64, f64, f64) {
    let elapsed = elapsed + dt;
    let u = if duration <= 0.0 {
        1.0
    } else {
        js_min(1.0, elapsed / duration)
    };
    (elapsed, u, ease(Some("cubicInOut"), u))
}

/// `QuadView`'s layout size: the renderer's when it has a positive one, else
/// the element's CSS size (a missing or zero side counting 1).
pub fn quad_view_size(
    renderer: Option<(f64, f64)>,
    client: (Option<f64>, Option<f64>),
) -> [f64; 2] {
    if let Some((w, h)) = renderer {
        if w > 0.0 && h > 0.0 {
            return [w, h];
        }
    }
    let side = |v: Option<f64>| {
        let v = v.unwrap_or(0.0);
        js_max(1.0, if v == 0.0 || v.is_nan() { 1.0 } else { v })
    };
    [side(client.0), side(client.1)]
}

#[cfg(test)]
mod tests {
    use super::*;

    const EPS: f64 = 1e-12;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() <= EPS
    }

    #[test]
    fn easing_curves_hit_their_endpoints() {
        for name in [
            "linear",
            "quadIn",
            "quadOut",
            "quadInOut",
            "cubicIn",
            "cubicOut",
            "cubicInOut",
            "smooth",
            "smoother",
            "backOut",
        ] {
            assert!(close(easing(name, 0.0).unwrap(), 0.0), "{name}(0)");
            assert!(close(easing(name, 1.0).unwrap(), 1.0), "{name}(1)");
        }
        for name in [
            "linear",
            "quadIn",
            "quadOut",
            "cubicIn",
            "cubicOut",
            "cubicInOut",
            "smooth",
            "smootherstep",
        ] {
            assert!(close(cam_easing(name, 0.0).unwrap(), 0.0), "cam {name}(0)");
            assert!(close(cam_easing(name, 1.0).unwrap(), 1.0), "cam {name}(1)");
        }
    }

    #[test]
    fn easing_curves_match_their_formulas() {
        assert_eq!(easing("quadIn", 0.5), Some(0.25));
        assert_eq!(easing("quadOut", 0.5), Some(0.75));
        assert_eq!(easing("quadInOut", 0.25), Some(0.125));
        assert_eq!(easing("cubicInOut", 0.25), Some(0.0625));
        assert_eq!(easing("smooth", 0.5), Some(0.5));
        assert_eq!(easing("smoother", 0.5), Some(0.5));
        // backOut overshoots before settling at 1.
        assert!(easing("backOut", 0.6).unwrap() > 1.0);
        assert_eq!(easing("nope", 0.5), None);
        // `_ease` clamps and falls back to linear.
        assert_eq!(ease(Some("quadIn"), 2.0), 1.0);
        assert_eq!(ease(Some("nope"), 0.3), 0.3);
        assert_eq!(ease(None, -1.0), 0.0);
    }

    #[test]
    fn speed_ramp_shapes() {
        assert_eq!(speed_ramp(None, 0.3, None, None), 0.3);
        assert_eq!(speed_ramp(Some("linear"), 1.5, None, None), 1.0);
        assert_eq!(speed_ramp(Some("smoother"), 0.5, None, None), 0.5);
        // Unknown names are cubicInOut.
        assert_eq!(speed_ramp(Some("??"), 0.25, None, None), 0.0625);
        // inOut cruises at constant speed between the ease segments.
        let a = speed_ramp(Some("inOut"), 0.4, Some(0.2), Some(0.3));
        let b = speed_ramp(Some("inOut"), 0.5, Some(0.2), Some(0.3));
        let c = speed_ramp(Some("inOut"), 0.6, Some(0.2), Some(0.3));
        assert!(close(b - a, c - b) && close(b - a, 0.1));
        assert_eq!(speed_ramp(Some("ramp"), 0.0, None, None), 0.0);
        assert!(close(speed_ramp(Some("ramp"), 1.0, None, None), 1.0));
        assert_eq!(speed_ramp(Some("inOut"), 0.0, Some(0.0), Some(0.0)), 0.0);
        assert!(close(
            speed_ramp(Some("inOut"), 0.5, Some(0.0), Some(0.0)),
            0.5
        ));
        // Monotone.
        let mut prev = 0.0;
        for i in 0..=100 {
            let s = speed_ramp(Some("inOut"), i as f64 / 100.0, Some(0.25), Some(0.25));
            assert!(s >= prev - EPS);
            prev = s;
        }
    }

    #[test]
    fn curves_pass_through_their_points() {
        let pts = [
            [0.0, 0.0, 0.0],
            [1.0, 2.0, 0.0],
            [3.0, 2.0, 1.0],
            [4.0, 0.0, 0.0],
        ];
        for kind in [CurveKind::Linear, CurveKind::Catmull] {
            assert_eq!(sample_curve(&pts, kind, 0.0), pts[0]);
            assert_eq!(sample_curve(&pts, kind, 1.0 / 3.0), pts[1]);
            assert_eq!(sample_curve(&pts, kind, 1.0), pts[3]);
        }
        // A cubic Bézier passes through its ends, not its controls.
        assert_eq!(sample_curve(&pts, CurveKind::Bezier, 0.0), pts[0]);
        assert_eq!(sample_curve(&pts, CurveKind::Bezier, 1.0), pts[3]);
        assert_eq!(
            sample_curve(&pts, CurveKind::Bezier, 0.5),
            [2.0, 1.5, 0.375]
        );
        assert_eq!(
            sample_curve(&pts[..2], CurveKind::Linear, 0.5),
            [0.5, 1.0, 0.0]
        );
        assert_eq!(sample_curve(&[], CurveKind::Linear, 0.5), [0.0; 3]);
        assert_eq!(sample_curve(&pts[1..2], CurveKind::Catmull, 0.5), pts[1]);
        assert_eq!(CurveKind::from_name(Some("bezier")), CurveKind::Bezier);
        assert_eq!(CurveKind::from_name(None), CurveKind::Catmull);
    }

    #[test]
    fn arc_length_reparameterises_evenly() {
        // Two segments of length 1 and 3: half the length lies in the second.
        let pts = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [4.0, 0.0, 0.0]];
        let lengths = arc_lengths(&pts, CurveKind::Linear);
        assert_eq!(lengths.len(), ARC_SAMPLES + 1);
        let total = *lengths.last().unwrap();
        assert!(close(total, 4.0));
        let u = arc_parameter(&lengths, total, 0.5);
        assert!(close(sample_curve(&pts, CurveKind::Linear, u)[0], 2.0));
        assert_eq!(arc_lengths(&pts[..1], CurveKind::Linear), vec![0.0]);
        assert_eq!(arc_parameter(&[0.0], 0.0, 0.7), 0.7);
    }

    #[test]
    fn path_targets() {
        let pts = [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0]];
        let none = PathInterest {
            points: &[],
            kind: CurveKind::Catmull,
            fixed_target: None,
            look_ahead: 2.0,
        };
        assert_eq!(
            sample_target(&pts, CurveKind::Linear, none, 10.0, 0.5),
            [7.0, 0.0, 0.0]
        );
        let fixed = PathInterest {
            fixed_target: Some([1.0, 2.0, 3.0]),
            ..none
        };
        assert_eq!(
            sample_target(&pts, CurveKind::Linear, fixed, 10.0, 0.5),
            [1.0, 2.0, 3.0]
        );
        let tangent = PathInterest {
            look_ahead: 0.0,
            ..none
        };
        let t = sample_target(&pts, CurveKind::Linear, tangent, 10.0, 0.5);
        assert!(close(t[0], 6.0) && t[1] == 0.0);
        // At the end the direction vanishes: look down -z.
        assert_eq!(
            sample_target(&pts, CurveKind::Linear, tangent, 10.0, 1.0),
            [10.0, 0.0, -1.0]
        );
        let curve = [[0.0, 5.0, 0.0], [0.0, 7.0, 0.0]];
        let along = PathInterest {
            points: &curve,
            kind: CurveKind::Linear,
            ..none
        };
        assert_eq!(
            sample_target(&pts, CurveKind::Linear, along, 10.0, 0.5),
            [0.0, 6.0, 0.0]
        );
    }

    #[test]
    fn orbit_and_vertigo_keep_their_invariants() {
        let tgt = [1.0, 2.0, 3.0];
        let eye = [1.0, 2.0, 8.0];
        let p = orbit_by(eye, tgt, std::f64::consts::FRAC_PI_2, 0.0, 1.0);
        assert!(
            close(p[0], 7.0) && close(p[1], 2.0) && close(p[2], 3.0),
            "{p:?}"
        );
        // Framing: distance * tan(fov / 2) is kept.
        let v = vertigo(eye, tgt, 60.0, 30.0);
        let d = length3(sub3(v, tgt));
        assert!(close(
            d * (15f64).to_radians().tan(),
            5.0 * (30f64).to_radians().tan()
        ));
        assert!(close(v[0], 1.0) && close(v[1], 2.0) && v[2] > 8.0);
    }

    #[test]
    fn animator_clock() {
        assert_eq!(animator_step(0.0, 2.0, 0.5), (0.5, 0.25));
        assert_eq!(animator_step(1.5, 2.0, 1.0), (2.5, 1.0));
        assert_eq!(animator_step(0.0, 2.0, -1.0), (0.0, 0.0));
        assert_eq!(animator_step(0.0, 0.0, 0.1).1, 1.0);
        let a = CamPose {
            position: [0.0; 3],
            target: [1.0; 3],
            fov: 40.0,
        };
        let b = CamPose {
            position: [2.0; 3],
            target: [3.0; 3],
            fov: 60.0,
        };
        assert_eq!(
            a.lerp(&b, 0.5),
            CamPose {
                position: [1.0; 3],
                target: [2.0; 3],
                fov: 50.0
            }
        );
    }

    #[test]
    fn shot_scheduling() {
        let d = [1.0, 2.0, 0.5];
        assert_eq!(shots_duration(&d), 3.5);
        assert_eq!(shots_duration(&[1.0, f64::NAN, -2.0]), 1.0);
        assert_eq!(shot_at(&d, 0.0), (0, 0.0));
        assert_eq!(shot_at(&d, 1.0), (1, 0.0));
        assert_eq!(shot_at(&d, 3.25), (2, 0.25));
        // The last shot holds past the end.
        assert_eq!(shot_at(&d, 9.0), (2, 6.0));
        assert_eq!(shot_at(&[], 1.0), (0, 0.0));
        assert_eq!(shots_seek(4.0, 3.5, true), 0.5);
        assert_eq!(shots_seek(4.0, 3.5, false), 3.5);
        assert_eq!(shots_seek(-1.0, 3.5, true), 0.0);
        assert_eq!(shots_seek(2.0, 0.0, true), 0.0);
        assert_eq!(shot_progress(2.0, 0.5), 0.25);
        assert_eq!(shot_progress(0.0, 0.5), 1.0);
        assert_eq!(shot_blend(2.0, None, 0.25), Some(0.5));
        assert_eq!(shot_blend(2.0, Some(1.0), 1.0), None);
        assert_eq!(shot_blend(0.2, Some(1.0), 0.1), Some(0.5));
        assert_eq!(shot_blend(2.0, Some(0.0), 0.0), None);
    }

    #[test]
    fn tween_cycles_delay_and_yoyo() {
        let s = tween_step(0.0, 0.5, 1.0, 0.0, false, 0.25);
        assert!(!s.active && s.elapsed == 0.25);
        let s = tween_step(0.25, 0.5, 1.0, 0.0, false, 0.5);
        assert!(s.active && !s.finished && close(s.u, 0.25));
        let s = tween_step(0.75, 0.5, 1.0, 0.0, false, 2.0);
        assert!(s.finished && s.u == 1.0);
        // Yoyo plays the second cycle backwards.
        let s = tween_step(0.0, 0.0, 1.0, 1.0, true, 1.25);
        assert!(!s.finished && close(s.u, 0.75));
        let s = tween_step(0.0, 0.0, 1.0, 1.0, true, 5.0);
        assert!(s.finished && s.u == 0.0);
        // Infinite repeats never finish.
        let s = tween_step(0.0, 0.0, 1.0, f64::INFINITY, false, 1e6 + 0.5);
        assert!(!s.finished && close(s.u, 0.5));
        assert_eq!(tween_step(0.0, 0.0, 1.0, 0.0, false, -3.0).elapsed, 0.0);
    }

    #[test]
    fn spring_integration_converges_and_snaps() {
        // Critically damped: no overshoot, settles exactly on the target.
        let (mut x, mut v) = ([0.0], [0.0]);
        let mut max = 0.0f64;
        for _ in 0..2000 {
            spring_step(&mut x, &mut v, &[1.0], 8.0, 1.0, 1e-3, 1.0 / 120.0);
            max = max.max(x[0]);
        }
        assert_eq!((x, v), ([1.0], [0.0]));
        assert!(max <= 1.0 + 1e-9, "overshot to {max}");
        // One step by hand: a = -2zwv - w²x, v += a dt, x += v dt.
        let (mut x, mut v) = ([2.0, 0.0, 0.0], [1.0, 0.0, 0.0]);
        spring_step(&mut x, &mut v, &[0.0; 3], 4.0, 0.5, 1e-3, 0.1);
        let a = -2.0 * 0.5 * 4.0 * 1.0 - 16.0 * 2.0;
        assert_eq!(v[0], 1.0 + a * 0.1);
        assert_eq!(x[0], 2.0 + (1.0 + a * 0.1) * 0.1);
        // Underdamped overshoots.
        let (mut x, mut v) = ([0.0], [0.0]);
        let mut max = 0.0f64;
        for _ in 0..200 {
            spring_step(&mut x, &mut v, &[1.0], 8.0, 0.2, 1e-3, 1.0 / 120.0);
            max = max.max(x[0]);
        }
        assert!(max > 1.2);
        // Bad steps change nothing.
        let (mut x, mut v) = ([0.0], [0.0]);
        spring_step(&mut x, &mut v, &[1.0], 8.0, 1.0, 1e-3, f64::NAN);
        spring_step(&mut x, &mut v, &[1.0], 8.0, 1.0, 1e-3, 0.0);
        assert_eq!(x, [0.0]);
        assert!(spring_settled(
            &[1.0, 0.0, 0.0],
            &[0.0; 3],
            &[1.0, 0.0005, 0.0],
            1e-3
        ));
        assert!(!spring_settled(&[1.0], &[0.01], &[1.0], 1e-3));
    }

    #[test]
    fn timeline_scheduling() {
        assert_eq!(timeline_end(2.0, 1.0, 3.0), 4.0);
        assert_eq!(timeline_end(5.0, 1.0, 3.0), 5.0);
        assert_eq!(timeline_wrap(5.0, 4.0, 0.0), 4.0);
        assert_eq!(timeline_wrap(-1.0, 4.0, 0.0), 0.0);
        assert_eq!(timeline_wrap(5.0, 4.0, f64::INFINITY), 1.0);
        assert_eq!(timeline_wrap(-1.0, 4.0, f64::INFINITY), 3.0);
        assert_eq!(timeline_wrap(-1.0, 0.0, 0.0), -1.0);
        assert_eq!(timeline_advance(1.0, 0.5, 2.0), 2.0);
        assert_eq!(timeline_progress(1.5, 1.0, 2.0), Some(0.25));
        assert_eq!(timeline_progress(0.0, 1.0, 2.0), Some(0.0));
        assert_eq!(timeline_progress(9.0, 1.0, 2.0), Some(1.0));
        assert_eq!(timeline_progress(1.0, 1.0, 0.0), None);
        let (t, v) = ([0.0, 1.0, 3.0], [0.0, 2.0, 2.5]);
        assert_eq!(timeline_remap(&t, &v, -1.0), 0.0);
        assert_eq!(timeline_remap(&t, &v, 0.5), 1.0);
        assert_eq!(timeline_remap(&t, &v, 2.0), 2.25);
        assert_eq!(timeline_remap(&t, &v, 4.0), 2.5);
        assert_eq!(timeline_remap(&[], &[], 4.0), 4.0);
        assert_eq!(marker_order(&[2.0, 0.5, 2.0, 1.0]), vec![1, 3, 0, 2]);
        assert_eq!(marker_at(&[0.5, 1.0, 2.0], 1.5), Some(1));
        assert_eq!(marker_at(&[0.5, 1.0, 2.0], 0.1), None);
        assert_eq!(marker_at(&[0.5, 1.0, 2.0], 2.0), Some(2));
    }

    #[test]
    fn pose_blend_fades_with_cubic_in_out() {
        let (e, u, w) = pose_blend_step(0.0, 0.5, 0.125);
        assert_eq!((e, u), (0.125, 0.25));
        assert_eq!(w, 0.0625);
        assert_eq!(pose_blend_step(0.4, 0.5, 0.5).1, 1.0);
        assert_eq!(pose_blend_step(0.0, 0.0, 0.0).2, 1.0);
    }

    #[test]
    fn quad_view_layout_size() {
        assert_eq!(
            quad_view_size(Some((800.0, 600.0)), (Some(200.0), Some(100.0))),
            [800.0, 600.0]
        );
        assert_eq!(
            quad_view_size(Some((0.0, 600.0)), (Some(200.0), Some(100.0))),
            [200.0, 100.0]
        );
        assert_eq!(quad_view_size(None, (Some(0.0), None)), [1.0, 1.0]);
        assert_eq!(
            quad_view_size(None, (Some(0.5), Some(f64::NAN))),
            [1.0, 1.0]
        );
    }
}
