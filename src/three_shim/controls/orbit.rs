//! OrbitControls / MapControls, FirstPersonControls and ArcballControls as
//! three.js r165 decides their input: which pointers are tracked, what a
//! button or a one- or two-finger touch starts (rotate, pan, dolly, pinch),
//! keyboard panning, wheel zoom (toward the cursor), the frame clock behind
//! damping, the saved state `reset` returns to, and when `start` / `end` /
//! `change` fire. The shim's JS passes each DOM event in as numbers
//! `(kind, x, y, button, modifiers, deltaY, pointerId)` and acts on the
//! [`flag`]s it gets back: it keeps the listeners, pointer capture and the
//! event dispatch.

use crate::cameras::PerspectiveCamera;
use crate::controls::{OrbitControls, PointerEvent};
use crate::math::{Vector2, Vector3};

/// The `kind` of an input event.
pub mod kind {
    pub const POINTER_DOWN: u32 = 0;
    pub const POINTER_MOVE: u32 = 1;
    pub const POINTER_UP: u32 = 2;
    pub const POINTER_CANCEL: u32 = 3;
    /// `button` carries the wheel's `deltaMode`.
    pub const WHEEL: u32 = 4;
    /// `button` carries the key's `keyCode`.
    pub const KEY_DOWN: u32 = 5;
    pub const KEY_UP: u32 = 6;
}

/// The `modifiers` bits of an input event.
pub mod modifier {
    pub const CTRL: u32 = 1;
    pub const META: u32 = 2;
    pub const SHIFT: u32 = 4;
    /// `pointerType === 'touch'`.
    pub const TOUCH: u32 = 8;
}

/// What the JS does after an input event, in this order.
pub mod flag {
    /// `event.preventDefault()`.
    pub const PREVENT: u32 = 1;
    /// `setPointerCapture(pointerId)` and follow moves / ups on the document.
    pub const CAPTURE: u32 = 2;
    /// Dispatch `start`.
    pub const START: u32 = 4;
    /// Call `update()` (which dispatches `change` when the camera moved).
    pub const UPDATE: u32 = 8;
    /// `releasePointerCapture(pointerId)` and stop following the document.
    pub const RELEASE: u32 = 16;
    /// Dispatch `end`.
    pub const END: u32 = 32;
}

/// three.js `MOUSE` actions (`mouseButtons`) and `TOUCH` (`touches`).
const ROTATE: i32 = 0;
const DOLLY: i32 = 1;
const PAN: i32 = 2;
const TOUCH_ROTATE: i32 = 0;
const TOUCH_PAN: i32 = 1;
const TOUCH_DOLLY_PAN: i32 = 2;
const TOUCH_DOLLY_ROTATE: i32 = 3;

const KEY_LEFT: i32 = 37;
const KEY_UP: i32 = 38;
const KEY_RIGHT: i32 = 39;
const KEY_BOTTOM: i32 = 40;

/// A number from JS as a flag: `undefined` (NaN) takes `default`.
fn truthy(v: f64, default: bool) -> bool {
    if v.is_nan() {
        default
    } else {
        v != 0.0
    }
}

fn or(v: f64, default: f64) -> f64 {
    if v.is_nan() {
        default
    } else {
        v
    }
}

fn action(v: f64) -> i32 {
    if v.is_finite() {
        v as i32
    } else {
        -1
    }
}

/// The element's size as `_controlViewport` takes it: the client size, else
/// the window's, else 800×600, at least 1×1.
pub fn control_viewport(client: [Option<f64>; 2], window: [Option<f64>; 2]) -> [f64; 2] {
    let pick = |c: Option<f64>, w: Option<f64>, d: f64| {
        let nz = |v: Option<f64>| v.filter(|v| *v != 0.0 && !v.is_nan());
        nz(c).or(w.filter(|v| !v.is_nan())).unwrap_or(d).max(1.0)
    };
    [
        pick(client[0], window[0], 800.0),
        pick(client[1], window[1], 600.0),
    ]
}

/// three.js OrbitControls' public knobs, in the order the shim passes them
/// (see [`OrbitSettings::from_slice`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OrbitSettings {
    pub enabled: bool,
    pub enable_rotate: bool,
    pub enable_zoom: bool,
    pub enable_pan: bool,
    pub enable_damping: bool,
    pub damping_factor: f64,
    pub auto_rotate: bool,
    /// three.js units: 2.0 is a turn every 30 s at 60 fps.
    pub auto_rotate_speed: f64,
    pub min_distance: f64,
    pub max_distance: f64,
    pub min_polar_angle: f64,
    pub max_polar_angle: f64,
    pub min_azimuth_angle: f64,
    pub max_azimuth_angle: f64,
    pub rotate_speed: f64,
    pub zoom_speed: f64,
    pub pan_speed: f64,
    pub screen_space_panning: bool,
    pub zoom_to_cursor: bool,
    pub key_pan_speed: f64,
    /// `mouseButtons` LEFT, MIDDLE, RIGHT (`MOUSE.ROTATE` / `DOLLY` / `PAN`).
    pub mouse_buttons: [i32; 3],
    /// `touches` ONE, TWO (`TOUCH.ROTATE` / `PAN` / `DOLLY_PAN` / `DOLLY_ROTATE`).
    pub touches: [i32; 2],
}

impl Default for OrbitSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            enable_rotate: true,
            enable_zoom: true,
            enable_pan: true,
            enable_damping: false,
            damping_factor: 0.05,
            auto_rotate: false,
            auto_rotate_speed: 2.0,
            min_distance: 0.1,
            max_distance: f64::INFINITY,
            min_polar_angle: 0.0,
            max_polar_angle: std::f64::consts::PI,
            min_azimuth_angle: f64::NEG_INFINITY,
            max_azimuth_angle: f64::INFINITY,
            rotate_speed: 1.0,
            zoom_speed: 1.0,
            pan_speed: 1.0,
            screen_space_panning: true,
            zoom_to_cursor: false,
            key_pan_speed: 7.0,
            mouse_buttons: [ROTATE, DOLLY, PAN],
            touches: [TOUCH_ROTATE, TOUCH_DOLLY_PAN],
        }
    }
}

impl OrbitSettings {
    /// From `[enabled, enableRotate, enableZoom, enablePan, enableDamping,
    /// dampingFactor, autoRotate, autoRotateSpeed, minDistance, maxDistance,
    /// minPolarAngle, maxPolarAngle, minAzimuthAngle, maxAzimuthAngle,
    /// rotateSpeed, zoomSpeed, panSpeed, screenSpacePanning, zoomToCursor,
    /// keyPanSpeed, mouseButtons.LEFT, .MIDDLE, .RIGHT, touches.ONE, .TWO]`;
    /// missing or `undefined` (NaN) entries keep three.js's defaults.
    pub fn from_slice(s: &[f64]) -> Self {
        let d = Self::default();
        let at = |i: usize| s.get(i).copied().unwrap_or(f64::NAN);
        let b = |i: usize, def: bool| truthy(at(i), def);
        let n = |i: usize, def: f64| or(at(i), def);
        let a = |i: usize, def: i32| {
            if at(i).is_nan() && s.len() <= i {
                def
            } else {
                action(at(i))
            }
        };
        Self {
            enabled: b(0, d.enabled),
            enable_rotate: b(1, d.enable_rotate),
            enable_zoom: b(2, d.enable_zoom),
            enable_pan: b(3, d.enable_pan),
            enable_damping: b(4, d.enable_damping),
            damping_factor: n(5, d.damping_factor),
            auto_rotate: b(6, d.auto_rotate),
            auto_rotate_speed: n(7, d.auto_rotate_speed),
            min_distance: n(8, d.min_distance),
            max_distance: n(9, d.max_distance),
            min_polar_angle: n(10, d.min_polar_angle),
            max_polar_angle: n(11, d.max_polar_angle),
            min_azimuth_angle: n(12, d.min_azimuth_angle),
            max_azimuth_angle: n(13, d.max_azimuth_angle),
            rotate_speed: n(14, d.rotate_speed),
            zoom_speed: n(15, d.zoom_speed),
            pan_speed: n(16, d.pan_speed),
            screen_space_panning: b(17, d.screen_space_panning),
            zoom_to_cursor: b(18, d.zoom_to_cursor),
            key_pan_speed: n(19, d.key_pan_speed),
            mouse_buttons: [a(20, ROTATE), a(21, DOLLY), a(22, PAN)],
            touches: [a(23, TOUCH_ROTATE), a(24, TOUCH_DOLLY_PAN)],
        }
    }

    /// Onto the orbit state: an infinite `maxDistance` is 1e6, distances
    /// are ordered, and `autoRotateSpeed` becomes radians per second.
    pub fn apply(&self, c: &mut OrbitControls) {
        let max_d = if self.max_distance.is_finite() {
            self.max_distance
        } else {
            1e6
        };
        c.min_distance = self.min_distance.max(0.0) as f32;
        c.max_distance = self.min_distance.max(max_d) as f32;
        c.min_polar_angle = self.min_polar_angle as f32;
        c.max_polar_angle = self.max_polar_angle as f32;
        c.min_azimuth_angle = self.min_azimuth_angle as f32;
        c.max_azimuth_angle = self.max_azimuth_angle as f32;
        c.rotate_speed = self.rotate_speed as f32;
        c.zoom_speed = self.zoom_speed as f32;
        c.pan_speed = self.pan_speed as f32;
        c.enable_damping = self.enable_damping;
        c.damping = self.damping_factor.clamp(0.0, 1.0) as f32;
        c.auto_rotate = self.auto_rotate;
        c.auto_rotate_speed = (self.auto_rotate_speed * std::f64::consts::PI / 30.0) as f32;
        c.screen_space_panning = self.screen_space_panning;
        c.zoom_to_cursor = self.zoom_to_cursor;
    }
}

/// What a gesture does, as three.js's `_STATE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Gesture {
    None,
    Rotate,
    Dolly,
    Pan,
    TouchRotate,
    TouchPan,
    TouchDollyPan,
    TouchDollyRotate,
}

/// Input to the orbit not yet applied by [`OrbitInput::step`].
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct OrbitMotion {
    pub dx: f64,
    pub dy: f64,
    pub wheel: f64,
    pub rotating: bool,
    pub panning: bool,
    /// Pointer NDC for zoom-to-cursor.
    pub cursor: [f64; 2],
}

/// The pose `saveState` keeps: position, target, zoom.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OrbitSaved {
    pub position: [f64; 3],
    pub target: [f64; 3],
    pub zoom: f64,
}

/// OrbitControls' input state: pointers, the gesture, pending motion, the
/// frame clock and the pose last handed to JS.
#[derive(Debug, Clone)]
pub struct OrbitInput {
    pub settings: OrbitSettings,
    /// The element's size (see [`control_viewport`]).
    pub viewport: [f64; 2],
    /// The element's bounding rect `[left, top, width, height]`, for the
    /// wheel's cursor position.
    pub rect: [f64; 4],
    /// Tracked pointers `(id, x, y)`, in press order.
    pointers: Vec<(f64, f64, f64)>,
    gesture: Gesture,
    /// The rotate / pan start (a pointer, or two fingers' centre).
    start: [f64; 2],
    /// The two fingers' distance at the last move.
    pinch: f64,
    pending: OrbitMotion,
    last_time: Option<f64>,
    synced: Option<[f64; 6]>,
    pub saved: Option<OrbitSaved>,
}

impl Default for OrbitInput {
    fn default() -> Self {
        Self {
            settings: OrbitSettings::default(),
            viewport: [800.0, 600.0],
            rect: [0.0, 0.0, 0.0, 0.0],
            pointers: Vec::new(),
            gesture: Gesture::None,
            start: [0.0; 2],
            pinch: 0.0,
            pending: OrbitMotion::default(),
            last_time: None,
            synced: None,
            saved: None,
        }
    }
}

impl OrbitInput {
    pub fn new() -> Self {
        Self::default()
    }

    /// The tracked pointer count.
    pub fn pointer_count(&self) -> usize {
        self.pointers.len()
    }

    /// Input waiting for the next [`step`](Self::step).
    pub fn pending(&self) -> OrbitMotion {
        self.pending
    }

    /// Whether a camera position / target read from JS differs from what
    /// the controls last wrote (an outside move to reseed the orbit from).
    pub fn pose_moved(&self, pose: [f64; 6]) -> bool {
        self.synced != Some(pose)
    }

    /// One DOM event; returns the [`flag`]s the JS acts on.
    #[allow(clippy::too_many_arguments)]
    pub fn input(
        &mut self,
        kind: u32,
        x: f64,
        y: f64,
        button: i32,
        modifiers: u32,
        delta_y: f64,
        pointer_id: f64,
    ) -> u32 {
        let touch = modifiers & modifier::TOUCH != 0;
        let swap = modifiers & (modifier::CTRL | modifier::META | modifier::SHIFT) != 0;
        match kind {
            kind::POINTER_DOWN => self.pointer_down(x, y, button, touch, swap, pointer_id),
            kind::POINTER_MOVE => self.pointer_move(x, y, touch, pointer_id),
            kind::POINTER_UP | kind::POINTER_CANCEL => self.pointer_up(pointer_id),
            kind::WHEEL => self.wheel(x, y, button, modifiers & modifier::CTRL != 0, delta_y),
            kind::KEY_DOWN => self.key_down(button, swap),
            _ => 0,
        }
    }

    fn track(&mut self, id: f64, x: f64, y: f64) {
        match self.pointers.iter_mut().find(|p| p.0 == id) {
            Some(p) => (p.1, p.2) = (x, y),
            None => self.pointers.push((id, x, y)),
        }
    }

    /// One finger's position, or two fingers' centre.
    fn centre(&self) -> [f64; 2] {
        match self.pointers.as_slice() {
            [a] => [a.1, a.2],
            [a, b, ..] => [(a.1 + b.1) * 0.5, (a.2 + b.2) * 0.5],
            [] => self.start,
        }
    }

    fn spread(&self) -> f64 {
        match self.pointers.as_slice() {
            [a, b, ..] => (a.1 - b.1).hypot(a.2 - b.2),
            _ => 0.0,
        }
    }

    fn pointer_down(
        &mut self,
        x: f64,
        y: f64,
        button: i32,
        touch: bool,
        swap: bool,
        id: f64,
    ) -> u32 {
        let s = self.settings;
        if !s.enabled || self.pointers.iter().any(|p| p.0 == id) {
            return 0;
        }
        let mut flags = 0;
        if self.pointers.is_empty() {
            flags |= flag::CAPTURE;
        }
        self.pointers.push((id, x, y));
        self.gesture = if touch {
            self.touch_gesture()
        } else {
            Self::mouse_gesture(&s, button, swap)
        };
        self.start = self.centre();
        self.pinch = self.spread();
        if self.gesture != Gesture::None {
            flags |= flag::PREVENT | flag::START;
        }
        flags
    }

    /// three.js `onMouseDown`: the button's action, with ctrl / meta / shift
    /// swapping rotate and pan.
    fn mouse_gesture(s: &OrbitSettings, button: i32, swap: bool) -> Gesture {
        let action = match button {
            0..=2 => s.mouse_buttons[button as usize],
            _ => -1,
        };
        match (action, swap) {
            (DOLLY, _) if s.enable_zoom => Gesture::Dolly,
            (ROTATE, false) | (PAN, true) if s.enable_rotate => Gesture::Rotate,
            (ROTATE, true) | (PAN, false) if s.enable_pan => Gesture::Pan,
            _ => Gesture::None,
        }
    }

    /// three.js `onTouchStart`: one finger takes `touches.ONE`, two `touches.TWO`.
    fn touch_gesture(&self) -> Gesture {
        let s = &self.settings;
        match self.pointers.len() {
            1 => match s.touches[0] {
                TOUCH_ROTATE if s.enable_rotate => Gesture::TouchRotate,
                TOUCH_PAN if s.enable_pan => Gesture::TouchPan,
                _ => Gesture::None,
            },
            2 => match s.touches[1] {
                TOUCH_DOLLY_PAN if s.enable_zoom || s.enable_pan => Gesture::TouchDollyPan,
                TOUCH_DOLLY_ROTATE if s.enable_zoom || s.enable_rotate => Gesture::TouchDollyRotate,
                _ => Gesture::None,
            },
            _ => Gesture::None,
        }
    }

    fn pointer_move(&mut self, x: f64, y: f64, touch: bool, id: f64) -> u32 {
        let s = self.settings;
        if !s.enabled || !self.pointers.iter().any(|p| p.0 == id) {
            return 0;
        }
        self.track(id, x, y);
        let c = self.centre();
        let (dx, dy) = (c[0] - self.start[0], c[1] - self.start[1]);
        self.start = c;
        let p = &mut self.pending;
        let mut moved = false;
        let mut drag = |rotate: bool, enabled: bool| {
            if enabled && (dx != 0.0 || dy != 0.0) {
                p.dx += dx;
                p.dy += dy;
                p.rotating |= rotate;
                p.panning |= !rotate;
                moved = true;
            }
        };
        match self.gesture {
            Gesture::Rotate | Gesture::TouchRotate => drag(true, s.enable_rotate),
            Gesture::Pan | Gesture::TouchPan => drag(false, s.enable_pan),
            Gesture::TouchDollyPan => drag(false, s.enable_pan),
            Gesture::TouchDollyRotate => drag(true, s.enable_rotate),
            Gesture::Dolly if s.enable_zoom && dy != 0.0 => {
                // three.js `getZoomScale`: 5% per 100 px, dragging down
                // dollies out.
                p.wheel -= dy * 0.5;
                moved = true;
            }
            _ => {}
        }
        if touch
            && matches!(
                self.gesture,
                Gesture::TouchDollyPan | Gesture::TouchDollyRotate
            )
        {
            let spread = self.spread();
            if s.enable_zoom
                && self.pinch > 0.0
                && spread > 0.0
                && spread != self.pinch
                && s.zoom_speed != 0.0
            {
                // The radius scales by (start / end)^zoomSpeed: fingers
                // spreading zoom in. As a wheel: factor = 1 − wheel·0.001·zoomSpeed.
                // Pinch steps compose by multiplying their factors.
                let k = 0.001 * s.zoom_speed;
                let factor =
                    (1.0 - self.pending.wheel * k) * (self.pinch / spread).powf(s.zoom_speed);
                self.pending.wheel = (1.0 - factor) / k;
                self.pending.cursor = self.ndc(c);
                moved = true;
            }
            self.pinch = spread;
        }
        if moved {
            flag::UPDATE
        } else {
            0
        }
    }

    fn pointer_up(&mut self, id: f64) -> u32 {
        let Some(i) = self.pointers.iter().position(|p| p.0 == id) else {
            return 0;
        };
        let was_touch = matches!(
            self.gesture,
            Gesture::TouchRotate
                | Gesture::TouchPan
                | Gesture::TouchDollyPan
                | Gesture::TouchDollyRotate
        );
        self.pointers.remove(i);
        match self.pointers.len() {
            0 => {
                self.gesture = Gesture::None;
                flag::RELEASE | flag::END
            }
            1 if was_touch => {
                // three.js restarts the gesture from the finger left.
                self.gesture = self.touch_gesture();
                self.start = self.centre();
                self.pinch = 0.0;
                if self.gesture != Gesture::None {
                    flag::START
                } else {
                    0
                }
            }
            _ => 0,
        }
    }

    /// Drop every pointer (dispose): RELEASE and END when a gesture was live.
    pub fn cancel(&mut self) -> u32 {
        let live = !self.pointers.is_empty();
        self.pointers.clear();
        self.gesture = Gesture::None;
        if live {
            flag::RELEASE | flag::END
        } else {
            0
        }
    }

    fn ndc(&self, client: [f64; 2]) -> [f64; 2] {
        let [l, t, w, h] = self.rect;
        if w > 0.0 && h > 0.0 {
            super::gizmo::pointer_ndc(client, [l, t], [w, h])
        } else {
            [0.0, 0.0]
        }
    }

    /// three.js `onMouseWheel`: only between gestures; lines and pages to
    /// pixels, and a ctrl-wheel (a trackpad pinch) ten times stronger.
    fn wheel(&mut self, x: f64, y: f64, delta_mode: i32, ctrl: bool, delta_y: f64) -> u32 {
        let s = self.settings;
        if !s.enabled || !s.enable_zoom || self.gesture != Gesture::None {
            return 0;
        }
        let mut d = match delta_mode {
            1 => delta_y * 16.0,
            2 => delta_y * 100.0,
            _ => delta_y,
        };
        if ctrl {
            d *= 10.0;
        }
        // `PointerEvent::wheel` > 0 dollies in; three.js dollies out on a
        // positive deltaY (scrolling down), as a drag down does.
        self.pending.wheel -= d;
        self.pending.cursor = self.ndc([x, y]);
        flag::PREVENT | flag::START | flag::UPDATE | flag::END
    }

    /// three.js `_handleKeyDown` (after `listenToKeyEvents`): arrows pan by
    /// `keyPanSpeed` pixels, or with ctrl / meta / shift rotate a pixel's worth.
    fn key_down(&mut self, key: i32, swap: bool) -> u32 {
        let s = self.settings;
        if !s.enabled || !s.enable_pan {
            return 0;
        }
        let (dx, dy) = match key {
            KEY_UP => (0.0, 1.0),
            KEY_BOTTOM => (0.0, -1.0),
            KEY_LEFT => (1.0, 0.0),
            KEY_RIGHT => (-1.0, 0.0),
            _ => return 0,
        };
        let p = &mut self.pending;
        if swap {
            if !s.enable_rotate {
                return 0;
            }
            p.dx += dx;
            p.dy += dy;
            p.rotating = true;
        } else {
            p.dx += dx * s.key_pan_speed;
            p.dy += dy * s.key_pan_speed;
            p.panning = true;
        }
        flag::PREVENT | flag::UPDATE
    }

    /// `update()`: the pending input plus damping and auto-rotate for the
    /// time since the last call (`now` in ms, `performance.now()`; NaN is a
    /// 60 Hz frame), clamped to 0.1 s. Returns whether the camera moved.
    pub fn step(
        &mut self,
        controls: &mut OrbitControls,
        camera: &mut PerspectiveCamera,
        now: f64,
    ) -> bool {
        self.settings.apply(controls);
        let now = if now.is_finite() {
            now
        } else {
            self.last_time.unwrap_or(0.0) + 1000.0 / 60.0
        };
        let dt = match self.last_time {
            Some(t) => ((now - t) / 1000.0).clamp(0.0, 0.1),
            None => 0.0,
        };
        self.last_time = Some(now);
        let dt = if dt > 0.0 { dt } else { 1.0 / 60.0 };
        let before = (camera.position, camera.target);
        let m = std::mem::take(&mut self.pending);
        let ev = PointerEvent {
            dx: m.dx as f32,
            dy: m.dy as f32,
            wheel: m.wheel as f32,
            rotating: m.rotating,
            panning: m.panning,
            cursor: (m.cursor[0] as f32, m.cursor[1] as f32),
        };
        let [w, h] = self.viewport;
        controls.update_dt(ev, camera, (w as f32, h as f32), dt as f32);
        self.synced = Some(Self::pose_of(camera));
        (camera.position, camera.target) != before
    }

    fn pose_of(camera: &PerspectiveCamera) -> [f64; 6] {
        let (p, t) = (camera.position, camera.target);
        [p.x, p.y, p.z, t.x, t.y, t.z].map(f64::from)
    }
}

/// ArcballControls' input: the rotating flag and the pointer's NDC over the
/// element's rect.
#[derive(Debug, Clone, Copy, Default)]
pub struct ArcballInput {
    pub rotating: bool,
    pub ndc: [f64; 2],
    /// `[left, top, width, height]`.
    pub rect: [f64; 4],
}

/// An arcball update to apply: the pointer's NDC, the wheel and whether it
/// rotates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ArcballMotion {
    pub ndc: Vector2,
    pub wheel: f32,
    pub rotating: bool,
}

impl ArcballInput {
    /// One DOM event: a press with the primary button starts rotating, a
    /// press or a move while rotating re-reads the NDC, the wheel zooms at
    /// the last NDC. Returns the update to apply when `enabled`.
    pub fn input(
        &mut self,
        kind: u32,
        x: f64,
        y: f64,
        button: i32,
        delta_y: f64,
        enabled: bool,
    ) -> Option<ArcballMotion> {
        match kind {
            kind::POINTER_DOWN | kind::POINTER_MOVE => {
                if kind == kind::POINTER_DOWN && button == 0 {
                    self.rotating = true;
                }
                if kind == kind::POINTER_MOVE && !self.rotating {
                    return None;
                }
                let [l, t, w, h] = self.rect;
                self.ndc = super::gizmo::pointer_ndc([x, y], [l, t], [w, h]);
                enabled.then(|| self.motion(0.0))
            }
            kind::POINTER_UP | kind::POINTER_CANCEL => {
                self.rotating = false;
                None
            }
            kind::WHEEL => enabled.then(|| ArcballMotion {
                rotating: false,
                ..self.motion(delta_y)
            }),
            _ => None,
        }
    }

    fn motion(&self, wheel: f64) -> ArcballMotion {
        ArcballMotion {
            ndc: Vector2::new(self.ndc[0] as f32, self.ndc[1] as f32),
            wheel: wheel as f32,
            rotating: self.rotating,
        }
    }
}

/// FirstPersonControls' input: the held keys and the look drag.
#[derive(Debug, Clone, Copy, Default)]
pub struct FirstPersonInput {
    pub looking: bool,
    /// Held: forward (W / ↑), back (S / ↓), left (A / ←), right (D / →).
    keys: [bool; 4],
}

impl FirstPersonInput {
    /// One DOM event (`x`, `y` are a move's `movementX` / `movementY`, `button` a
    /// key's `keyCode`). Returns a look delta to apply now, when `enabled`.
    pub fn input(
        &mut self,
        kind: u32,
        x: f64,
        y: f64,
        button: i32,
        enabled: bool,
    ) -> Option<[f64; 2]> {
        let slot = |code: i32| match code {
            87 | 38 => Some(0),
            83 | 40 => Some(1),
            65 | 37 => Some(2),
            68 | 39 => Some(3),
            _ => None,
        };
        match kind {
            kind::POINTER_DOWN => self.looking = true,
            kind::POINTER_UP | kind::POINTER_CANCEL => self.looking = false,
            kind::POINTER_MOVE if enabled && self.looking => return Some([x, y]),
            kind::KEY_DOWN | kind::KEY_UP => {
                if let Some(i) = slot(button) {
                    self.keys[i] = kind == kind::KEY_DOWN;
                }
            }
            _ => {}
        }
        None
    }

    /// The move input `(forward, right, up)` the held keys ask for.
    pub fn move_input(&self) -> Vector3 {
        let k = |i: usize| if self.keys[i] { 1.0 } else { 0.0 };
        Vector3::new(k(0) - k(1), k(3) - k(2), 0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn camera() -> PerspectiveCamera {
        let mut c = PerspectiveCamera::new(50.0, 1.0, 0.1, 100.0);
        c.position = Vector3::new(0.0, 0.0, 5.0);
        c.target = Vector3::ZERO;
        c
    }

    fn azimuth(c: &PerspectiveCamera) -> f64 {
        let o = c.position - c.target;
        f64::from(o.x).atan2(f64::from(o.z))
    }

    const MOUSE: u32 = 0;
    const TOUCH: u32 = modifier::TOUCH;

    #[test]
    fn a_damped_drag_eases_out_to_the_undamped_turn() {
        let drag = |damped: bool| {
            let mut cam = camera();
            let mut orbit = OrbitControls::new(&cam);
            let mut input = OrbitInput::new();
            input.settings.enable_damping = damped;
            input.settings.damping_factor = 0.1;
            input.viewport = [400.0, 400.0];
            let mut t = 0.0;
            assert_eq!(
                input.input(kind::POINTER_DOWN, 100.0, 100.0, 0, MOUSE, 0.0, 1.0),
                flag::CAPTURE | flag::PREVENT | flag::START
            );
            let f = input.input(kind::POINTER_MOVE, 140.0, 100.0, 0, MOUSE, 0.0, 1.0);
            assert_eq!(f, flag::UPDATE);
            assert!(input.step(&mut orbit, &mut cam, t));
            let first = azimuth(&cam);
            assert_eq!(
                input.input(kind::POINTER_UP, 140.0, 100.0, 0, MOUSE, 0.0, 1.0),
                flag::RELEASE | flag::END
            );
            // Released: a damped orbit keeps turning, each frame less.
            let mut steps = vec![first];
            for _ in 0..400 {
                t += 1000.0 / 60.0;
                input.step(&mut orbit, &mut cam, t);
                steps.push(azimuth(&cam));
            }
            (steps, input)
        };
        let (still, _) = drag(false);
        let (eased, input) = drag(true);
        assert!(
            still.windows(2).all(|w| w[0] == w[1]),
            "an undamped orbit stops with the pointer"
        );
        let d: Vec<f64> = eased.windows(2).map(|w| (w[1] - w[0]).abs()).collect();
        assert!(
            d[0] > 0.0 && d[1] < d[0] && d[10] < d[1],
            "decays: {:?}",
            &d[..3]
        );
        assert!(
            eased[0].abs() < still[0].abs() * 0.2,
            "the first frame takes a tenth"
        );
        let (a, b) = (*eased.last().unwrap(), *still.last().unwrap());
        assert!(
            (a - b).abs() < 1e-3,
            "the eased total {a} is the drag's {b}"
        );
        assert_eq!(input.pending(), OrbitMotion::default());
    }

    #[test]
    fn a_pinch_dollies_and_pans_then_hands_over_to_one_finger() {
        let mut cam = camera();
        let mut orbit = OrbitControls::new(&cam);
        let mut input = OrbitInput::new();
        input.viewport = [400.0, 400.0];
        input.rect = [0.0, 0.0, 400.0, 400.0];
        // The first finger rotates and captures; the second turns it into a
        // dolly-pan without capturing or starting twice the listeners.
        let f = input.input(kind::POINTER_DOWN, 150.0, 200.0, 0, TOUCH, 0.0, 1.0);
        assert_eq!(f, flag::CAPTURE | flag::PREVENT | flag::START);
        let f = input.input(kind::POINTER_DOWN, 250.0, 200.0, 0, TOUCH, 0.0, 2.0);
        assert_eq!(f, flag::PREVENT | flag::START);
        assert_eq!(input.pointer_count(), 2);
        // An untracked pointer's move is not this gesture's.
        assert_eq!(
            input.input(kind::POINTER_MOVE, 0.0, 0.0, 0, TOUCH, 0.0, 9.0),
            0
        );
        // Spread symmetrically to twice the distance: zoom in, no pan.
        let r0 = (cam.position - cam.target).length();
        input.input(kind::POINTER_MOVE, 100.0, 200.0, 0, TOUCH, 0.0, 1.0);
        assert_eq!(
            input.input(kind::POINTER_MOVE, 300.0, 200.0, 0, TOUCH, 0.0, 2.0),
            flag::UPDATE
        );
        let m = input.pending();
        assert!(m.panning && m.wheel > 0.0, "{m:?}");
        assert!(input.step(&mut orbit, &mut cam, 0.0));
        let r1 = (cam.position - cam.target).length();
        assert!((r1 / r0 - 0.5).abs() < 1e-4, "radius {r0} → {r1}");
        assert!(
            cam.target.length() < 1e-5,
            "a centred spread does not pan: {:?}",
            cam.target
        );
        // Both fingers move up: the centre pans, the distance holds.
        input.input(kind::POINTER_MOVE, 100.0, 150.0, 0, TOUCH, 0.0, 1.0);
        input.input(kind::POINTER_MOVE, 300.0, 150.0, 0, TOUCH, 0.0, 2.0);
        let m = input.pending();
        assert_eq!((m.dx, m.dy), (0.0, -50.0));
        assert!(m.wheel.abs() < 1e-9, "the distance holds: {}", m.wheel);
        input.step(&mut orbit, &mut cam, 16.0);
        assert!(
            cam.target.y < 0.0,
            "dragging up moves the view down: {:?}",
            cam.target
        );
        // Lifting one finger restarts a one-finger rotate (three.js
        // dispatches `start` again); lifting the last ends.
        assert_eq!(
            input.input(kind::POINTER_UP, 300.0, 150.0, 0, TOUCH, 0.0, 2.0),
            flag::START
        );
        input.input(kind::POINTER_MOVE, 130.0, 150.0, 0, TOUCH, 0.0, 1.0);
        let m = input.pending();
        assert!(m.rotating && !m.panning && m.dx == 30.0, "{m:?}");
        input.step(&mut orbit, &mut cam, 32.0);
        assert_eq!(
            input.input(kind::POINTER_UP, 130.0, 150.0, 0, TOUCH, 0.0, 1.0),
            flag::RELEASE | flag::END
        );
        assert_eq!(input.pointer_count(), 0);
    }

    #[test]
    fn buttons_modifiers_wheel_and_keys_decide_as_three_does() {
        let mut input = OrbitInput::new();
        let swap = modifier::SHIFT;
        input.input(kind::POINTER_DOWN, 0.0, 0.0, 0, swap, 0.0, 1.0);
        input.input(kind::POINTER_MOVE, 5.0, 0.0, 0, swap, 0.0, 1.0);
        assert!(input.pending().panning, "shift-left pans");
        // The wheel waits for the gesture to end.
        assert_eq!(input.input(kind::WHEEL, 0.0, 0.0, 0, 0, 100.0, 0.0), 0);
        input.input(kind::POINTER_UP, 5.0, 0.0, 0, 0, 0.0, 1.0);
        input.pending = OrbitMotion::default();
        let f = input.input(kind::WHEEL, 0.0, 0.0, 1, 0, 3.0, 0.0);
        assert_eq!(f, flag::PREVENT | flag::START | flag::UPDATE | flag::END);
        assert_eq!(
            input.pending().wheel,
            -48.0,
            "lines are 16 px, and down dollies out"
        );
        input.pending = OrbitMotion::default();
        // MapControls: left pans; a disabled pan starts nothing.
        input.settings.mouse_buttons = [PAN, DOLLY, ROTATE];
        input.settings.enable_pan = false;
        assert_eq!(
            input.input(kind::POINTER_DOWN, 0.0, 0.0, 0, 0, 0.0, 3.0),
            flag::CAPTURE
        );
        assert_eq!(
            input.input(kind::POINTER_UP, 0.0, 0.0, 0, 0, 0.0, 3.0),
            flag::RELEASE | flag::END
        );
        input.settings.enable_pan = true;
        assert_eq!(
            input.input(kind::KEY_DOWN, 0.0, 0.0, KEY_UP, 0, 0.0, 0.0),
            flag::PREVENT | flag::UPDATE
        );
        assert_eq!((input.pending().dy, input.pending().panning), (7.0, true));
        assert_eq!(input.input(kind::KEY_DOWN, 0.0, 0.0, 65, 0, 0.0, 0.0), 0);
        input.settings.enabled = false;
        assert_eq!(input.input(kind::POINTER_DOWN, 0.0, 0.0, 0, 0, 0.0, 4.0), 0);
    }

    #[test]
    fn scrolling_down_dollies_out_as_three_does() {
        // three.js r165: a positive deltaY dollies out, a negative one in,
        // in pixels, lines and pages, and as a ctrl-wheel trackpad pinch.
        let distance = |delta_mode: i32, ctrl: bool, delta_y: f64| {
            let mut cam = camera();
            let mut orbit = OrbitControls::new(&cam);
            let mut input = OrbitInput::new();
            input.viewport = [400.0, 400.0];
            let before = (cam.position - cam.target).length();
            let modifiers = if ctrl { modifier::CTRL } else { 0 };
            input.input(
                kind::WHEEL,
                200.0,
                200.0,
                delta_mode,
                modifiers,
                delta_y,
                0.0,
            );
            assert!(input.step(&mut orbit, &mut cam, 0.0));
            (cam.position - cam.target).length() - before
        };
        for (mode, ctrl, dy) in [
            (0, false, 100.0),
            (1, false, 3.0),
            (2, false, 0.5),
            (0, true, 4.0),
        ] {
            assert!(
                distance(mode, ctrl, dy) > 0.0,
                "deltaMode {mode} ctrl {ctrl}: down dollies out"
            );
            assert!(
                distance(mode, ctrl, -dy) < 0.0,
                "deltaMode {mode} ctrl {ctrl}: up dollies in"
            );
        }
    }

    #[test]
    fn settings_and_viewport_fall_back_as_the_shim_did() {
        let s = OrbitSettings::from_slice(&[
            1.0,
            1.0,
            1.0,
            1.0,
            1.0,
            f64::NAN,
            0.0,
            2.0,
            -1.0,
            f64::INFINITY,
        ]);
        assert_eq!(s.damping_factor, 0.05);
        let mut c = OrbitControls::new(&camera());
        s.apply(&mut c);
        assert_eq!((c.min_distance, c.max_distance), (0.0, 1e6));
        assert!((c.auto_rotate_speed - std::f32::consts::PI / 15.0).abs() < 1e-6);
        assert_eq!(
            control_viewport([Some(0.0), None], [Some(1024.0), None]),
            [1024.0, 600.0]
        );
        assert_eq!(
            control_viewport([Some(0.5), Some(300.0)], [None, None]),
            [1.0, 300.0]
        );
    }

    #[test]
    fn first_person_keys_and_arcball_ndc() {
        let mut fp = FirstPersonInput::default();
        fp.input(kind::KEY_DOWN, 0.0, 0.0, 87, true);
        fp.input(kind::KEY_DOWN, 0.0, 0.0, 37, true);
        assert_eq!(fp.move_input(), Vector3::new(1.0, -1.0, 0.0));
        assert_eq!(fp.input(kind::POINTER_MOVE, 3.0, 4.0, 0, true), None);
        fp.input(kind::POINTER_DOWN, 0.0, 0.0, 0, true);
        assert_eq!(
            fp.input(kind::POINTER_MOVE, 3.0, 4.0, 0, true),
            Some([3.0, 4.0])
        );
        let mut ab = ArcballInput {
            rect: [10.0, 20.0, 200.0, 100.0],
            ..Default::default()
        };
        let m = ab
            .input(kind::POINTER_DOWN, 60.0, 45.0, 0, 0.0, true)
            .unwrap();
        assert_eq!((ab.ndc, m.rotating), ([-0.5, 0.5], true));
        assert!(ab
            .input(kind::POINTER_MOVE, 70.0, 45.0, 0, 0.0, false)
            .is_none());
        assert!(
            (ab.ndc[0] + 0.4).abs() < 1e-12 && ab.ndc[1] == 0.5,
            "{:?}",
            ab.ndc
        );
        ab.input(kind::POINTER_UP, 0.0, 0.0, 0, 0.0, true);
        assert!(ab
            .input(kind::POINTER_MOVE, 0.0, 0.0, 0, 0.0, true)
            .is_none());
        assert!(
            !ab.input(kind::WHEEL, 0.0, 0.0, 0, 120.0, true)
                .unwrap()
                .rotating
        );
    }
}
