//! WebGLRenderer, cameras and render targets: size/pixel-ratio/viewport/
//! scissor state, tone mapping and output colour space options, camera
//! projection matrices (`updateProjectionMatrix`, `setViewOffset`, zoom),
//! StereoCamera/CubeCamera/ArrayCamera, and the per-frame render bookkeeping.

use super::math::{m4_invert, m4_make_orthographic, m4_make_perspective, Mat4};

const DEG2RAD: f64 = std::f64::consts::PI / 180.0;
const RAD2DEG: f64 = 180.0 / std::f64::consts::PI;

/// A camera's `view` (from `setViewOffset`), when enabled.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewOffset {
    pub full_width: f64,
    pub full_height: f64,
    pub offset_x: f64,
    pub offset_y: f64,
    pub width: f64,
    pub height: f64,
}

impl ViewOffset {
    /// `[fullWidth, fullHeight, offsetX, offsetY, width, height]`.
    pub fn from_slice(a: &[f64]) -> Self {
        Self {
            full_width: a[0],
            full_height: a[1],
            offset_x: a[2],
            offset_y: a[3],
            width: a[4],
            height: a[5],
        }
    }
}

/// `PerspectiveCamera`'s lens: what `updateProjectionMatrix` reads.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Perspective {
    pub fov: f64,
    pub aspect: f64,
    pub near: f64,
    pub far: f64,
    pub zoom: f64,
    pub film_gauge: f64,
    pub film_offset: f64,
    pub view: Option<ViewOffset>,
}

impl Perspective {
    /// `getFilmWidth`: the film's width, on the longer side for wide aspects.
    pub fn film_width(&self) -> f64 {
        film_width(self.film_gauge, self.aspect)
    }
    /// `getFilmHeight`.
    pub fn film_height(&self) -> f64 {
        film_height(self.film_gauge, self.aspect)
    }
    /// three.js `updateProjectionMatrix`: the frustum with zoom, view offset
    /// and film offset (a skew) applied.
    pub fn projection(&self) -> Mat4 {
        let near = self.near;
        let mut top = near * (DEG2RAD * 0.5 * self.fov).tan() / self.zoom;
        let mut height = 2.0 * top;
        let mut width = self.aspect * height;
        let mut left = -0.5 * width;
        if let Some(v) = self.view {
            left += v.offset_x * width / v.full_width;
            top -= v.offset_y * height / v.full_height;
            width *= v.width / v.full_width;
            height *= v.height / v.full_height;
        }
        if self.film_offset != 0.0 {
            left += near * self.film_offset / self.film_width();
        }
        m4_make_perspective(left, left + width, top, top - height, near, self.far)
    }
}

/// `filmGauge * min(aspect, 1)`.
pub fn film_width(gauge: f64, aspect: f64) -> f64 {
    gauge * aspect.min(1.0)
}

/// `filmGauge / max(aspect, 1)`.
pub fn film_height(gauge: f64, aspect: f64) -> f64 {
    gauge / aspect.max(1.0)
}

/// `setFocalLength`: the vertical fov (degrees) a focal length gives on a film.
pub fn fov_from_focal_length(focal_length: f64, film_height: f64) -> f64 {
    let v_extent_slope = 0.5 * film_height / focal_length;
    RAD2DEG * 2.0 * v_extent_slope.atan()
}

/// `getFocalLength`.
pub fn focal_length(fov: f64, film_height: f64) -> f64 {
    let v_extent_slope = (DEG2RAD * 0.5 * fov).tan();
    0.5 * film_height / v_extent_slope
}

/// `getEffectiveFOV`: the fov with zoom applied.
pub fn effective_fov(fov: f64, zoom: f64) -> f64 {
    RAD2DEG * 2.0 * ((DEG2RAD * 0.5 * fov).tan() / zoom).atan()
}

/// The wasm camera's horizontal lens shift for a film offset: the offset as a
/// fraction of the film gauge (0 without a gauge).
pub fn lens_shift(film_gauge: f64, film_offset: f64) -> f64 {
    if film_gauge != 0.0 && !film_gauge.is_nan() {
        film_offset / film_gauge
    } else {
        0.0
    }
}

/// `OrthographicCamera.updateProjectionMatrix`'s frustum `[left, right, top,
/// bottom]` after zoom and view offset.
pub fn orthographic_frustum(
    left: f64,
    right: f64,
    top: f64,
    bottom: f64,
    zoom: f64,
    view: Option<ViewOffset>,
) -> [f64; 4] {
    let dx = (right - left) / (2.0 * zoom);
    let dy = (top - bottom) / (2.0 * zoom);
    let cx = (right + left) / 2.0;
    let cy = (top + bottom) / 2.0;
    let (mut l, mut r, mut t, mut b) = (cx - dx, cx + dx, cy + dy, cy - dy);
    if let Some(v) = view {
        let scale_w = (right - left) / v.full_width / zoom;
        let scale_h = (top - bottom) / v.full_height / zoom;
        l += scale_w * v.offset_x;
        r = l + scale_w * v.width;
        t -= scale_h * v.offset_y;
        b = t - scale_h * v.height;
    }
    [l, r, t, b]
}

/// The orthographic projection of a frustum from [`orthographic_frustum`].
pub fn orthographic_projection(frustum: [f64; 4], near: f64, far: f64) -> Mat4 {
    m4_make_orthographic(frustum[0], frustum[1], frustum[2], frustum[3], near, far)
}

/// A projection and its inverse, as `projectionMatrix` / `projectionMatrixInverse`.
pub fn with_inverse(m: Mat4) -> [f64; 32] {
    let mut out = [0.0; 32];
    out[..16].copy_from_slice(&m);
    out[16..].copy_from_slice(&m4_invert(&m));
    out
}

/// `StereoCamera.update`: the eyes' positions (left then right), the point
/// both look at and their aspect, from the master camera's eye, forward and
/// up. A forward parallel to up separates the eyes along +x.
pub fn stereo_eyes(
    eye: [f64; 3],
    forward: [f64; 3],
    up: [f64; 3],
    eye_sep: f64,
    aspect: f64,
    stereo_aspect: f64,
) -> [f64; 10] {
    let mut right = [
        forward[1] * up[2] - forward[2] * up[1],
        forward[2] * up[0] - forward[0] * up[2],
        forward[0] * up[1] - forward[1] * up[0],
    ];
    let len_sq = right[0] * right[0] + right[1] * right[1] + right[2] * right[2];
    if len_sq < 1e-10 {
        right = [1.0, 0.0, 0.0];
    } else {
        let len = len_sq.sqrt();
        right = right.map(|c| c / len);
    }
    let half = eye_sep * 0.5;
    let at = |sign: f64, i: usize| eye[i] + right[i] * half * sign;
    let aspect = if aspect == 0.0 || aspect.is_nan() {
        1.0
    } else {
        aspect
    };
    [
        at(-1.0, 0),
        at(-1.0, 1),
        at(-1.0, 2),
        at(1.0, 0),
        at(1.0, 1),
        at(1.0, 2),
        eye[0] + forward[0],
        eye[1] + forward[1],
        eye[2] + forward[2],
        aspect * 0.5 * stereo_aspect,
    ]
}

/// The shim's CubeCamera faces, +X −X +Y −Y +Z −Z: each a look direction
/// then an up, as the wasm `renderToCubeFace` expects them.
pub const CUBE_FACES: [[f64; 6]; 6] = [
    [1.0, 0.0, 0.0, 0.0, -1.0, 0.0],
    [-1.0, 0.0, 0.0, 0.0, -1.0, 0.0],
    [0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
    [0.0, -1.0, 0.0, 0.0, 0.0, -1.0],
    [0.0, 0.0, 1.0, 0.0, -1.0, 0.0],
    [0.0, 0.0, -1.0, 0.0, -1.0, 0.0],
];

/// The point each face camera at `p` looks at, flat `[x, y, z]` per face.
pub fn cube_face_targets(p: [f64; 3]) -> [f64; 18] {
    let mut out = [0.0; 18];
    for (i, f) in CUBE_FACES.iter().enumerate() {
        for k in 0..3 {
            out[i * 3 + k] = p[k] + f[k];
        }
    }
    out
}

/// `WebGLRenderTarget.setSize`'s allocation: whole pixels, at least one.
pub fn render_target_size(width: f64, height: f64) -> [f64; 2] {
    [
        to_int32(width).max(1) as f64,
        to_int32(height).max(1) as f64,
    ]
}

/// JS `x | 0`.
fn to_int32(x: f64) -> i32 {
    if !x.is_finite() {
        return 0;
    }
    x.trunc().rem_euclid(4294967296.0) as u32 as i32
}

/// JS `x >>> 0`.
fn to_uint32(x: f64) -> u32 {
    if !x.is_finite() {
        return 0;
    }
    x.trunc().rem_euclid(4294967296.0) as u32
}

/// The drawing buffer of a CSS size at a pixel ratio: `floor(size × ratio)`.
pub fn drawing_buffer_size(width: f64, height: f64, pixel_ratio: f64) -> [f64; 2] {
    [
        (width * pixel_ratio).floor(),
        (height * pixel_ratio).floor(),
    ]
}

/// `uploadBudget`'s setter: no limit for a missing or non-finite value, else
/// the bytes, at least 0.
pub fn upload_budget(bytes: Option<f64>) -> Option<f64> {
    bytes.filter(|b| b.is_finite()).map(|b| b.max(0.0))
}

/// `bufferPoolBytes`: 64 MiB when never set; a set value as bytes, at least 0
/// (NaN as 0).
pub fn buffer_pool_bytes(bytes: Option<f64>) -> f64 {
    match bytes {
        None => (64 * 1024 * 1024) as f64,
        Some(b) if b.is_nan() => 0.0,
        Some(b) => b.max(0.0),
    }
}

/// `info.render.frame` after one more render.
pub fn next_frame(frame: Option<f64>) -> f64 {
    frame.unwrap_or(0.0) + 1.0
}

/// How long the animation loop lets a frame wait on the GPU, in ms.
pub const FRAME_WAIT_MS: f64 = 250.0;

/// `setAnimationLoop`'s tick: skip this display frame while the GPU is
/// `max_ahead` frames behind, for up to [`FRAME_WAIT_MS`] since the last run.
pub fn skip_frame(now_ms: f64, ran_at_ms: f64, max_ahead: f64, in_flight: f64) -> bool {
    max_ahead > 0.0 && now_ms - ran_at_ms < FRAME_WAIT_MS && in_flight >= max_ahead
}

/// `_stepFur`'s clock from `performance.now()` ms: `[start, now, elapsed,
/// dt]` in seconds, `start` the first call's time and `dt` the step since
/// `last`, clamped to [1/240, 0.1] s so a paused tab does not fling the fur.
pub fn fur_step(now_ms: f64, start: Option<f64>, last: Option<f64>) -> [f64; 4] {
    let now = now_ms / 1000.0;
    let start = start.unwrap_or(now);
    let last = last.unwrap_or(now);
    let dt = (now - last).max(1.0 / 240.0).min(0.1);
    [start, now, now - start, dt]
}

/// The background of `scene.background = null` scenes (`Scene::new`).
pub const DEFAULT_SCENE_BACKGROUND: u32 = 0x111111;

/// `_syncClearBackground` for a scene without a background of its own:
/// `[hex, alpha, fromClearColor]` to set, or `None` to leave it. A set clear
/// colour applies; a scene showing an earlier clear colour goes back to the
/// default, at its own background alpha.
pub fn clear_background(
    clear_set: bool,
    clear_hex: u32,
    clear_alpha: f64,
    from_clear: bool,
    scene_alpha: Option<f64>,
) -> Option<[f64; 3]> {
    if clear_set {
        Some([clear_hex as f64, clear_alpha, 1.0])
    } else if from_clear {
        Some([
            DEFAULT_SCENE_BACKGROUND as f64,
            scene_alpha.unwrap_or(1.0),
            0.0,
        ])
    } else {
        None
    }
}

/// `_clearColorHex` for a number: `0xRRGGBB` as JS `>>> 0` makes it, `None`
/// when not finite.
pub fn clear_color_hex(hex: f64) -> Option<u32> {
    hex.is_finite().then(|| to_uint32(hex))
}

/// `_clearColorHex` for `{ r, g, b }` in 0..1: each byte rounded as JS
/// `Math.round` does and clamped, NaN as 0.
pub fn clear_color_rgb_hex(r: f64, g: f64, b: f64) -> u32 {
    let byte = |v: f64| {
        let x = (v * 255.0 + 0.5).floor();
        if x.is_nan() {
            0
        } else {
            x.clamp(0.0, 255.0) as u32
        }
    };
    (byte(r) << 16) | (byte(g) << 8) | byte(b)
}

/// `setClearColor`'s alpha: a finite number, else 1.
pub fn clear_alpha(alpha: f64) -> f64 {
    if alpha.is_finite() {
        alpha
    } else {
        1.0
    }
}

/// What `scene.environment = env` binds on the wasm scene: the method name.
pub fn environment_method(has_cube: bool, has_map: bool) -> &'static str {
    if has_cube {
        "setEnvironmentCube"
    } else if has_map {
        "setEnvironmentMap"
    } else {
        "clearEnvironment"
    }
}

/// `PMREMGenerator.fromEquirectangular`'s plan: the source size (512×256
/// when the texture does not say) and the cube face size.
pub fn pmrem_equirect_plan(width: Option<f64>, height: Option<f64>) -> [f64; 3] {
    let or = |v: Option<f64>, d: f64| v.filter(|x| *x != 0.0 && !x.is_nan()).unwrap_or(d);
    [or(width, 512.0), or(height, 256.0), 128.0]
}

/// `PMREMGenerator.fromScene`'s cube size: a number, or `{ size }` as r16x
/// passes it; 256 by default.
pub fn pmrem_scene_size(size: Option<f64>) -> f64 {
    size.filter(|s| *s != 0.0 && !s.is_nan()).unwrap_or(256.0)
}

/// JavaScript's `Math.sign`.
fn js_sign(x: f64) -> f64 {
    if x > 0.0 {
        1.0
    } else if x < 0.0 {
        -1.0
    } else {
        x
    }
}

/// three.js `Reflector`'s oblique near plane (Lengyel 2005): projection
/// `p` changed so its near plane is the mirror's plane (`normal` through
/// `point`, in world space) seen from `view`, less `clip_bias`.
pub fn oblique_near_plane(
    p: &Mat4,
    normal: [f64; 3],
    point: [f64; 3],
    view: &Mat4,
    clip_bias: f64,
) -> Mat4 {
    let e = view;
    let [px, py, pz] = normal;
    let pw = -(px * point[0] + py * point[1] + pz * point[2]);
    let mut clip = [
        e[0] * px + e[4] * py + e[8] * pz + e[12] * pw,
        e[1] * px + e[5] * py + e[9] * pz + e[13] * pw,
        e[2] * px + e[6] * py + e[10] * pz + e[14] * pw,
        e[3] * px + e[7] * py + e[11] * pz + e[15] * pw,
    ];
    let q = [
        (js_sign(clip[0]) + p[8]) / p[0],
        (js_sign(clip[1]) + p[9]) / p[5],
        -1.0,
        (1.0 + p[10]) / p[14],
    ];
    let dot = clip[0] * q[0] + clip[1] * q[1] + clip[2] * q[2] + clip[3] * q[3];
    let scale = 2.0 / dot;
    for c in &mut clip {
        *c *= scale;
    }
    let mut out = *p;
    out[2] = clip[0];
    out[6] = clip[1];
    out[10] = clip[2] + 1.0 - clip_bias;
    out[14] = clip[3];
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: &[f64], b: &[f64]) {
        assert_eq!(a.len(), b.len());
        for (i, (x, y)) in a.iter().zip(b).enumerate() {
            assert!(
                (x - y).abs() <= 1e-12 * y.abs().max(1.0),
                "[{i}] {x} vs {y}"
            );
        }
    }

    fn persp(fov: f64, aspect: f64, near: f64, far: f64) -> Perspective {
        Perspective {
            fov,
            aspect,
            near,
            far,
            zoom: 1.0,
            film_gauge: 35.0,
            film_offset: 0.0,
            view: None,
        }
    }

    // Expected values from three.js r165 (`PerspectiveCamera` /
    // `OrthographicCamera` `.projectionMatrix.elements`) in node.

    #[test]
    fn perspective_with_zoom_and_film_offset_matches_three() {
        let p = Perspective {
            zoom: 2.0,
            film_offset: 3.0,
            ..persp(60.0, 1.5, 0.5, 300.0)
        };
        #[rustfmt::skip]
        close(&p.projection(), &[
            2.3094010767585034, 0.0, 0.0, 0.0, 0.0, 3.464101615137755, 0.0, 0.0,
            0.19794866372215747, 0.0, -1.003338898163606, -1.0, 0.0, 0.0, -1.001669449081803, 0.0,
        ]);
    }

    #[test]
    fn perspective_view_offset_matches_three() {
        let view = ViewOffset::from_slice(&[1920.0, 1080.0, 480.0, 270.0, 960.0, 540.0]);
        let p = Perspective {
            view: Some(view),
            ..persp(45.0, 1920.0 / 1080.0, 0.1, 100.0)
        };
        #[rustfmt::skip]
        close(&p.projection(), &[
            2.7159902576697323, 0.0, 0.0, 0.0, 0.0, 4.828427124746191, 0.0, 0.0,
            0.0, 0.0, -1.002002002002002, -1.0, 0.0, 0.0, -0.20020020020020018, 0.0,
        ]);
        close(
            &[
                effective_fov(45.0, 1.0),
                focal_length(45.0, p.film_height()),
            ],
            &[45.0, 23.764914754610157],
        );
        close(&[p.film_width(), p.film_height()], &[35.0, 19.6875]);
        close(
            &[fov_from_focal_length(50.0, p.film_height())],
            &[22.275333337289535],
        );
    }

    #[test]
    fn orthographic_zoom_and_view_offset_match_three() {
        let f = orthographic_frustum(-4.0, 6.0, 3.0, -1.0, 2.0, None);
        #[rustfmt::skip]
        close(&orthographic_projection(f, 0.1, 50.0), &[
            0.4, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0,
            0.0, 0.0, -0.04008016032064128, 0.0, -0.4, -1.0, -1.0040080160320641, 1.0,
        ]);
        let view = ViewOffset::from_slice(&[400.0, 200.0, 100.0, 50.0, 200.0, 100.0]);
        let f = orthographic_frustum(-4.0, 6.0, 3.0, -1.0, 2.0, Some(view));
        #[rustfmt::skip]
        close(&orthographic_projection(f, 0.1, 50.0), &[
            0.8, 0.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0,
            0.0, 0.0, -0.04008016032064128, 0.0, -0.8, -2.0, -1.0040080160320641, 1.0,
        ]);
    }

    #[test]
    fn inverse_undoes_the_projection() {
        let m = with_inverse(persp(50.0, 1.0, 0.1, 2000.0).projection());
        let id = super::super::math::m4_multiply(
            &m[..16].try_into().unwrap(),
            &m[16..].try_into().unwrap(),
        );
        close(
            &id,
            &[
                1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
            ],
        );
    }

    #[test]
    fn stereo_eyes_straddle_the_camera() {
        let e = stereo_eyes(
            [0.0, 1.0, 5.0],
            [0.0, 0.0, -1.0],
            [0.0, 1.0, 0.0],
            0.064,
            2.0,
            1.0,
        );
        close(&e, &[-0.032, 1.0, 5.0, 0.032, 1.0, 5.0, 0.0, 1.0, 4.0, 1.0]);
        // looking straight up: the eyes still separate, along x
        let e = stereo_eyes([0.0; 3], [0.0, 1.0, 0.0], [0.0, 1.0, 0.0], 2.0, 0.0, 1.0);
        close(&e[..6], &[-1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
        assert_eq!(e[9], 0.5);
    }

    #[test]
    fn renderer_bookkeeping() {
        assert_eq!(drawing_buffer_size(301.0, 150.5, 1.5), [451.0, 225.0]);
        assert_eq!(render_target_size(0.4, 37.9), [1.0, 37.0]);
        assert_eq!(upload_budget(Some(-5.0)), Some(0.0));
        assert_eq!(upload_budget(Some(f64::INFINITY)), None);
        assert_eq!(buffer_pool_bytes(None), 67108864.0);
        assert_eq!(buffer_pool_bytes(Some(f64::NAN)), 0.0);
        assert!(skip_frame(1000.0, 900.0, 2.0, 2.0));
        assert!(!skip_frame(1000.0, 700.0, 2.0, 2.0));
        assert!(!skip_frame(1000.0, 900.0, 0.0, 9.0));
        assert_eq!(fur_step(2000.0, None, None), [2.0, 2.0, 0.0, 1.0 / 240.0]);
        assert_eq!(fur_step(5000.0, Some(2.0), Some(4.0)), [2.0, 5.0, 3.0, 0.1]);
        assert_eq!(clear_color_hex(-1.0), Some(0xffff_ffff));
        assert_eq!(clear_color_hex(f64::NAN), None);
        assert_eq!(clear_color_rgb_hex(1.0, 0.5, f64::NAN), 0xff8000);
        assert_eq!(
            clear_background(false, 0, 1.0, true, None),
            Some([DEFAULT_SCENE_BACKGROUND as f64, 1.0, 0.0])
        );
        assert_eq!(clear_background(false, 0, 1.0, false, None), None);
        assert_eq!(environment_method(false, true), "setEnvironmentMap");
        assert_eq!(pmrem_equirect_plan(None, Some(64.0)), [512.0, 64.0, 128.0]);
        assert_eq!(cube_face_targets([1.0, 2.0, 3.0])[15..], [1.0, 2.0, 2.0]);
    }

    #[test]
    fn oblique_near_plane_puts_the_near_plane_on_the_mirror() {
        // A camera at the origin looking down -z, the mirror the plane z = -2.
        let p = m4_make_perspective(-0.1, 0.1, 0.1, -0.1, 0.1, 100.0);
        let view = [
            1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ];
        let o = oblique_near_plane(&p, [0.0, 0.0, 1.0], [0.0, 0.0, -2.0], &view, 0.0);
        // A point on the plane lands on the near plane (NDC z = -1).
        let clip = |x: f64, y: f64, z: f64| {
            let w = o[3] * x + o[7] * y + o[11] * z + o[15];
            (o[2] * x + o[6] * y + o[10] * z + o[14]) / w
        };
        assert!((clip(0.0, 0.0, -2.0) + 1.0).abs() < 1e-12);
        assert!((clip(0.3, -0.2, -2.0) + 1.0).abs() < 1e-12);
        assert_eq!((o[0], o[5], o[8], o[9]), (p[0], p[5], p[8], p[9]));
    }
}
