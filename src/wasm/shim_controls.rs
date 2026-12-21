//! Bindings for `crate::three_shim::controls`: thin wrappers, numbers through
//! `super::shim_abi::scratch()` where a kernel takes or returns more than a few.
#![allow(non_snake_case)]

use crate::three_shim::controls::tools::*;
use wasm_bindgen::prelude::*;

fn v3(a: &[f64]) -> V3 {
    [a[0], a[1], a[2]]
}

/// Flat `[x, y, z, …]` as points.
fn points(flat: &[f64]) -> Vec<V3> {
    flat.chunks_exact(3).map(v3).collect()
}

/// `[px, py, pz, tx, ty, tz, fov]` as a pose.
fn pose(a: &[f64]) -> CamPose {
    CamPose {
        position: v3(a),
        target: v3(&a[3..]),
        fov: a[6],
    }
}

/// `Math.min(1, Math.max(0, t))`.
#[wasm_bindgen]
pub fn shimCamClamp01(t: f64) -> f64 {
    clamp01(t)
}

/// `Math.max(0, x)`.
#[wasm_bindgen]
pub fn shimCamNonNeg(x: f64) -> f64 {
    non_neg(x)
}

#[wasm_bindgen]
pub fn shimCamLerp(a: f64, b: f64, t: f64) -> f64 {
    lerp(a, b, t)
}

/// `speedRamp` for a named ramp (undefined or null: linear).
#[wasm_bindgen]
pub fn shimCamSpeedRamp(
    kind: Option<String>,
    t: f64,
    ease_in: Option<f64>,
    ease_out: Option<f64>,
) -> f64 {
    speed_ramp(kind.as_deref(), t, ease_in, ease_out)
}

/// `_ease` for a named easing.
#[wasm_bindgen]
pub fn shimCamEase(name: Option<String>, t: f64) -> f64 {
    ease(name.as_deref(), t)
}

/// The point at `u` on a curve through flat points.
#[wasm_bindgen]
pub fn shimCamSampleCurve(flat: &[f64], kind: Option<String>, u: f64) -> Vec<f64> {
    sample_curve(&points(flat), CurveKind::from_name(kind.as_deref()), u).to_vec()
}

/// `rebuildArcLength`'s cumulative lengths; the last is the total.
#[wasm_bindgen]
pub fn shimCamArcLengths(flat: &[f64], kind: Option<String>) -> Vec<f64> {
    arc_lengths(&points(flat), CurveKind::from_name(kind.as_deref()))
}

#[wasm_bindgen]
pub fn shimCamArcParameter(lengths: &[f64], total_length: f64, t: f64) -> f64 {
    arc_parameter(lengths, total_length, t)
}

/// `CameraPath.sampleTarget` at arc parameter `u`; `fixed` is `[x, y, z]`
/// or empty.
#[wasm_bindgen]
#[allow(clippy::too_many_arguments)]
pub fn shimCamPathTarget(
    flat: &[f64],
    kind: Option<String>,
    interest: &[f64],
    interest_kind: Option<String>,
    fixed: &[f64],
    look_ahead: f64,
    total_length: f64,
    u: f64,
) -> Vec<f64> {
    let interest = points(interest);
    let what = PathInterest {
        points: &interest,
        kind: CurveKind::from_name(interest_kind.as_deref()),
        fixed_target: (fixed.len() >= 3).then(|| v3(fixed)),
        look_ahead,
    };
    sample_target(
        &points(flat),
        CurveKind::from_name(kind.as_deref()),
        what,
        total_length,
        u,
    )
    .to_vec()
}

/// Two `[pos, target, fov]` poses eased `s` of the way.
#[wasm_bindgen]
pub fn shimCamLerpPose(from: &[f64], to: &[f64], s: f64) -> Vec<f64> {
    let p = pose(from).lerp(&pose(to), s);
    vec![
        p.position[0],
        p.position[1],
        p.position[2],
        p.target[0],
        p.target[1],
        p.target[2],
        p.fov,
    ]
}

/// `[elapsed, u]` after one `CameraAnimator.update`.
#[wasm_bindgen]
pub fn shimCamAnimatorStep(elapsed: f64, duration: f64, dt: f64) -> Vec<f64> {
    let (e, u) = animator_step(elapsed, duration, dt);
    vec![e, u]
}

#[wasm_bindgen]
pub fn shimCamOrbitBy(
    eye: &[f64],
    target: &[f64],
    azimuth: f64,
    elevation: f64,
    radius_delta: f64,
) -> Vec<f64> {
    orbit_by(v3(eye), v3(target), azimuth, elevation, radius_delta).to_vec()
}

#[wasm_bindgen]
pub fn shimCamVertigo(eye: &[f64], target: &[f64], fov0: f64, fov1: f64) -> Vec<f64> {
    vertigo(v3(eye), v3(target), fov0, fov1).to_vec()
}

#[wasm_bindgen]
pub fn shimCamShotsDuration(durations: &[f64]) -> f64 {
    shots_duration(durations)
}

/// `ShotTimeline` time after seeking to `time + dt`.
#[wasm_bindgen]
pub fn shimCamShotsSeek(time: f64, dt: f64, durations: &[f64], looping: bool) -> f64 {
    shots_seek(time + dt, shots_duration(durations), looping)
}

/// `[index, local]` of the shot at `time`.
#[wasm_bindgen]
pub fn shimCamShotAt(durations: &[f64], time: f64) -> Vec<f64> {
    let (i, local) = shot_at(durations, time);
    vec![i as f64, local]
}

#[wasm_bindgen]
pub fn shimCamShotProgress(duration: f64, local: f64) -> f64 {
    shot_progress(duration, local)
}

#[wasm_bindgen]
pub fn shimCamShotBlend(
    shot_duration: f64,
    blend_duration: Option<f64>,
    local: f64,
) -> Option<f64> {
    shot_blend(shot_duration, blend_duration, local)
}

/// `[elapsed, active, u, finished]` after one `Tween.update`.
#[wasm_bindgen]
pub fn shimCamTweenStep(
    elapsed: f64,
    delay: f64,
    duration: f64,
    repeat: f64,
    yoyo: bool,
    dt: f64,
) -> Vec<f64> {
    let s = tween_step(elapsed, delay, duration, repeat, yoyo, dt);
    vec![
        s.elapsed,
        s.active as u8 as f64,
        s.u,
        s.finished as u8 as f64,
    ]
}

#[wasm_bindgen]
pub fn shimCamSpringSettled(value: &[f64], velocity: &[f64], target: &[f64], rest: f64) -> bool {
    spring_settled(value, velocity, target, rest)
}

/// `[value…, velocity…]` after one `Spring.update`.
#[wasm_bindgen]
pub fn shimCamSpringStep(
    value: &[f64],
    velocity: &[f64],
    target: &[f64],
    w: f64,
    z: f64,
    rest: f64,
    dt: f64,
) -> Vec<f64> {
    let (mut x, mut v) = (value.to_vec(), velocity.to_vec());
    spring_step(&mut x, &mut v, target, w, z, rest, dt);
    x.extend(v);
    x
}

#[wasm_bindgen]
pub fn shimCamTimelineEnd(duration: f64, start: f64, track_duration: f64) -> f64 {
    timeline_end(duration, start, track_duration)
}

#[wasm_bindgen]
pub fn shimCamTimelineWrap(time: f64, duration: f64, repeat: f64) -> f64 {
    timeline_wrap(time, duration, repeat)
}

#[wasm_bindgen]
pub fn shimCamTimelineAdvance(elapsed: f64, dt: f64, speed: f64) -> f64 {
    timeline_advance(elapsed, dt, speed)
}

#[wasm_bindgen]
pub fn shimCamTimelineRemap(times: &[f64], values: &[f64], t: f64) -> f64 {
    timeline_remap(times, values, t)
}

#[wasm_bindgen]
pub fn shimCamTimelineProgress(time: f64, start: f64, duration: f64) -> Option<f64> {
    timeline_progress(time, start, duration)
}

#[wasm_bindgen]
pub fn shimCamMarkerOrder(times: &[f64]) -> Vec<u32> {
    marker_order(times).into_iter().map(|i| i as u32).collect()
}

#[wasm_bindgen]
pub fn shimCamMarkerAt(times: &[f64], time: f64) -> Option<u32> {
    marker_at(times, time).map(|i| i as u32)
}

/// `[elapsed, u, weight]` for one step of a `PoseBlend` fade.
#[wasm_bindgen]
pub fn shimCamPoseBlendStep(elapsed: f64, duration: f64, dt: f64) -> Vec<f64> {
    let (e, u, w) = pose_blend_step(elapsed, duration, dt);
    vec![e, u, w]
}

/// `[width, height]` `QuadView` lays its panes out at.
#[wasm_bindgen]
pub fn shimQuadViewSize(
    rw: Option<f64>,
    rh: Option<f64>,
    cw: Option<f64>,
    ch: Option<f64>,
) -> Vec<f64> {
    let renderer = rw.zip(rh);
    quad_view_size(renderer, (cw, ch)).to_vec()
}

// ---- OrbitControls / FirstPersonControls / ArcballControls input ----
// Each DOM event crosses as `(kind, x, y, button, modifiers, deltaY,
// pointerId)`; see `three_shim::controls::orbit` for the codes and flags.

use super::controls::{WebArcballControls, WebFirstPersonControls, WebOrbitControls};
use super::{CameraInner, WebCamera};
use crate::three_shim::controls::orbit::{control_viewport, OrbitSaved, OrbitSettings};

fn int(v: f64) -> i32 {
    if v.is_finite() {
        v as i32
    } else {
        0
    }
}

/// `_controlViewport`: the element's client size, else the window's, else
/// 800×600, at least 1×1.
#[wasm_bindgen(js_name = shimControlViewport)]
pub fn shimControlViewport(
    cw: Option<f64>,
    ch: Option<f64>,
    iw: Option<f64>,
    ih: Option<f64>,
) -> Vec<f64> {
    control_viewport([cw, ch], [iw, ih]).to_vec()
}

#[wasm_bindgen]
impl WebOrbitControls {
    /// The three.js knobs (in `OrbitSettings::from_slice`'s order) and the
    /// element's client size / the window's (`_controlViewport`).
    pub fn configure(
        &mut self,
        settings: &[f64],
        cw: Option<f64>,
        ch: Option<f64>,
        iw: Option<f64>,
        ih: Option<f64>,
    ) {
        self.input.settings = OrbitSettings::from_slice(settings);
        self.input.viewport = control_viewport([cw, ch], [iw, ih]);
        self.input.settings.apply(&mut self.inner);
    }

    /// The element's bounding rect, for zoom-to-cursor.
    #[wasm_bindgen(js_name = setRect)]
    pub fn set_rect(&mut self, left: f64, top: f64, width: f64, height: f64) {
        self.input.rect = [left, top, width, height];
    }

    /// One DOM event; returns the flags the shim acts on (preventDefault,
    /// capture, start, update, release, end).
    #[allow(clippy::too_many_arguments)]
    pub fn input(
        &mut self,
        kind: u32,
        x: f64,
        y: f64,
        button: f64,
        modifiers: u32,
        delta_y: f64,
        pointer_id: f64,
    ) -> u32 {
        self.input
            .input(kind, x, y, int(button), modifiers, delta_y, pointer_id)
    }

    /// Drop every pointer (dispose); the flags to act on.
    pub fn cancel(&mut self) -> u32 {
        self.input.cancel()
    }

    /// Whether the JS camera position / target differ from what the controls
    /// last wrote: a pose set from outside, to reseed the orbit from.
    #[wasm_bindgen(js_name = poseMoved)]
    pub fn pose_moved(&self, px: f64, py: f64, pz: f64, tx: f64, ty: f64, tz: f64) -> bool {
        self.input.pose_moved([px, py, pz, tx, ty, tz])
    }

    /// `update()`: pending input, damping and auto-rotate up to `now`
    /// (`performance.now()`, NaN without one). Whether the camera moved.
    pub fn step(&mut self, camera: &mut WebCamera, now: f64) -> bool {
        match &mut camera.inner {
            CameraInner::Perspective(c) => self.input.step(&mut self.inner, c, now),
            _ => false,
        }
    }

    /// `saveState()`.
    #[wasm_bindgen(js_name = saveState)]
    #[allow(clippy::too_many_arguments)]
    pub fn save_state(&mut self, px: f64, py: f64, pz: f64, tx: f64, ty: f64, tz: f64, zoom: f64) {
        self.input.saved = Some(OrbitSaved {
            position: [px, py, pz],
            target: [tx, ty, tz],
            zoom,
        });
    }

    /// The saved `[position, target, zoom]` `reset()` returns to.
    #[wasm_bindgen(js_name = savedState)]
    pub fn saved_state(&self) -> Option<Vec<f64>> {
        self.input
            .saved
            .map(|s| [s.position.as_slice(), &s.target, &[s.zoom]].concat())
    }
}

#[wasm_bindgen]
impl WebArcballControls {
    /// The element's bounding rect the pointer's NDC is taken over.
    #[wasm_bindgen(js_name = setRect)]
    pub fn set_rect(&mut self, left: f64, top: f64, width: f64, height: f64) {
        self.input.rect = [left, top, width, height];
    }

    /// One DOM event, applied to the camera when `enabled`; whether it was.
    #[allow(clippy::too_many_arguments)]
    pub fn input(
        &mut self,
        camera: &mut WebCamera,
        kind: u32,
        x: f64,
        y: f64,
        button: f64,
        _modifiers: u32,
        delta_y: f64,
        _pointer_id: f64,
        enabled: bool,
    ) -> bool {
        let Some(m) = self.input.input(kind, x, y, int(button), delta_y, enabled) else {
            return false;
        };
        let ev = crate::PointerEvent {
            dx: 0.0,
            dy: 0.0,
            wheel: m.wheel,
            rotating: m.rotating,
            panning: false,
            cursor: (0.0, 0.0),
        };
        match &mut camera.inner {
            CameraInner::Perspective(c) => {
                self.inner.update(m.ndc, ev, c);
                true
            }
            _ => false,
        }
    }

    /// The pointer's last NDC `[x, y]`.
    pub fn ndc(&self) -> Vec<f64> {
        self.input.ndc.to_vec()
    }
}

#[wasm_bindgen]
impl WebFirstPersonControls {
    /// One DOM event (a move's `movementX` / `movementY` as x, y; a key's
    /// `keyCode` as button). A look drag is applied at once when `enabled`;
    /// whether it was.
    #[allow(clippy::too_many_arguments)]
    pub fn input(
        &mut self,
        camera: &mut WebCamera,
        kind: u32,
        x: f64,
        y: f64,
        button: f64,
        _modifiers: u32,
        _delta_y: f64,
        _pointer_id: f64,
        enabled: bool,
    ) -> bool {
        match self.input.input(kind, x, y, int(button), enabled) {
            Some([dx, dy]) => {
                self.inner.move_input = self.input.move_input();
                self.update(camera, dx as f32, dy as f32, 1.0 / 60.0, true);
                true
            }
            None => false,
        }
    }

    /// three.js `update(delta)`: move by the held keys for `delta` seconds
    /// (a 60 Hz frame without one).
    pub fn step(&mut self, camera: &mut WebCamera, delta: Option<f64>) {
        self.inner.move_input = self.input.move_input();
        let dt = delta.filter(|d| d.is_finite()).unwrap_or(1.0 / 60.0);
        self.update(camera, 0.0, 0.0, dt as f32, false);
    }
}
