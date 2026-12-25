//! Bindings for `crate::three_shim::renderer`: thin wrappers, numbers through
//! `super::shim_abi::scratch()` where a kernel takes or returns more than a few.

use crate::three_shim::renderer as r;
use wasm_bindgen::prelude::*;

/// `view` as `[fullWidth, fullHeight, offsetX, offsetY, width, height]`, or
/// empty when there is none or it is disabled.
fn view(a: &[f64]) -> Option<r::ViewOffset> {
    (a.len() >= 6).then(|| r::ViewOffset::from_slice(a))
}

/// `PerspectiveCamera.updateProjectionMatrix`: `projectionMatrix` then its
/// inverse, then the wasm camera's lens shift (33 numbers).
#[wasm_bindgen(js_name = shimPerspectiveProjection)]
#[allow(clippy::too_many_arguments)]
pub fn shim_perspective_projection(
    fov: f64,
    aspect: f64,
    near: f64,
    far: f64,
    zoom: f64,
    film_gauge: f64,
    film_offset: f64,
    view_offset: &[f64],
) -> Vec<f64> {
    let p = r::Perspective {
        fov,
        aspect,
        near,
        far,
        zoom,
        film_gauge,
        film_offset,
        view: view(view_offset),
    };
    let mut out = r::with_inverse(p.projection()).to_vec();
    out.push(r::lens_shift(film_gauge, film_offset));
    out
}

/// `OrthographicCamera.updateProjectionMatrix`: `projectionMatrix`, its
/// inverse, then the frustum `[left, right, top, bottom]` (36 numbers).
#[wasm_bindgen(js_name = shimOrthographicProjection)]
#[allow(clippy::too_many_arguments)]
pub fn shim_orthographic_projection(
    left: f64,
    right: f64,
    top: f64,
    bottom: f64,
    near: f64,
    far: f64,
    zoom: f64,
    view_offset: &[f64],
) -> Vec<f64> {
    let f = r::orthographic_frustum(left, right, top, bottom, zoom, view(view_offset));
    let mut out = r::with_inverse(r::orthographic_projection(f, near, far)).to_vec();
    out.extend_from_slice(&f);
    out
}

/// `setViewOffset`'s aspect.
#[wasm_bindgen(js_name = shimViewAspect)]
pub fn shim_view_aspect(full_width: f64, full_height: f64) -> f64 {
    full_width / full_height
}

#[wasm_bindgen(js_name = shimFilmWidth)]
pub fn shim_film_width(gauge: f64, aspect: f64) -> f64 {
    r::film_width(gauge, aspect)
}

#[wasm_bindgen(js_name = shimFilmHeight)]
pub fn shim_film_height(gauge: f64, aspect: f64) -> f64 {
    r::film_height(gauge, aspect)
}

#[wasm_bindgen(js_name = shimFovFromFocalLength)]
pub fn shim_fov_from_focal_length(focal_length: f64, film_height: f64) -> f64 {
    r::fov_from_focal_length(focal_length, film_height)
}

#[wasm_bindgen(js_name = shimFocalLength)]
pub fn shim_focal_length(fov: f64, film_height: f64) -> f64 {
    r::focal_length(fov, film_height)
}

/// `camera.getEv100()`: the exposure value at ISO 100 of an f-number,
/// shutter time (seconds) and ISO.
#[wasm_bindgen(js_name = shimEv100)]
pub fn shim_ev100(f_number: f32, shutter: f32, iso: f32) -> f32 {
    crate::cameras::exposure::ev100(f_number, shutter, iso)
}

/// `camera.getExposure()`: scene luminance (cd/m²) to the image's linear
/// value, 1 where the sensor saturates.
#[wasm_bindgen(js_name = shimExposure)]
pub fn shim_exposure(f_number: f32, shutter: f32, iso: f32) -> f32 {
    crate::cameras::exposure::exposure(f_number, shutter, iso)
}

/// `camera.getApertureRadius()`: f / 2N, in the focal length's units.
#[wasm_bindgen(js_name = shimApertureRadius)]
pub fn shim_aperture_radius(focal_length: f32, f_number: f32) -> f32 {
    crate::cameras::exposure::aperture_radius(focal_length, f_number)
}

#[wasm_bindgen(js_name = shimEffectiveFov)]
pub fn shim_effective_fov(fov: f64, zoom: f64) -> f64 {
    r::effective_fov(fov, zoom)
}

/// `StereoCamera.update`: `[left eye xyz, right eye xyz, target xyz, aspect]`.
#[wasm_bindgen(js_name = shimStereoEyes)]
pub fn shim_stereo_eyes(
    eye: &[f64],
    forward: &[f64],
    up: &[f64],
    eye_sep: f64,
    aspect: f64,
    stereo_aspect: f64,
) -> Vec<f64> {
    let v = |a: &[f64]| [a[0], a[1], a[2]];
    r::stereo_eyes(v(eye), v(forward), v(up), eye_sep, aspect, stereo_aspect).to_vec()
}

/// The CubeCamera faces: per face a look direction then an up (36 numbers).
#[wasm_bindgen(js_name = shimCubeCameraFaces)]
pub fn shim_cube_camera_faces() -> Vec<f64> {
    r::CUBE_FACES.concat()
}

/// The look-at point of face `face` (0..6, +X −X +Y −Y +Z −Z) from `(x, y, z)`.
#[wasm_bindgen(js_name = shimCubeFaceTarget)]
pub fn shim_cube_face_target(x: f64, y: f64, z: f64, face: usize) -> Vec<f64> {
    r::cube_face_targets([x, y, z])
        .chunks_exact(3)
        .nth(face)
        .map_or_else(Vec::new, <[f64]>::to_vec)
}

#[wasm_bindgen(js_name = shimRenderTargetSize)]
pub fn shim_render_target_size(width: f64, height: f64) -> Vec<f64> {
    r::render_target_size(width, height).to_vec()
}

#[wasm_bindgen(js_name = shimDrawingBufferSize)]
pub fn shim_drawing_buffer_size(width: f64, height: f64, pixel_ratio: f64) -> Vec<f64> {
    r::drawing_buffer_size(width, height, pixel_ratio).to_vec()
}

#[wasm_bindgen(js_name = shimUploadBudget)]
pub fn shim_upload_budget(bytes: Option<f64>) -> Option<f64> {
    r::upload_budget(bytes)
}

#[wasm_bindgen(js_name = shimBufferPoolBytes)]
pub fn shim_buffer_pool_bytes(bytes: Option<f64>) -> f64 {
    r::buffer_pool_bytes(bytes)
}

#[wasm_bindgen(js_name = shimNextFrame)]
pub fn shim_next_frame(frame: Option<f64>) -> f64 {
    r::next_frame(frame)
}

#[wasm_bindgen(js_name = shimSkipFrame)]
pub fn shim_skip_frame(now_ms: f64, ran_at_ms: f64, max_ahead: f64, in_flight: f64) -> bool {
    r::skip_frame(now_ms, ran_at_ms, max_ahead, in_flight)
}

/// `_stepFur`'s clock: `[start, now, elapsed, dt]` seconds.
#[wasm_bindgen(js_name = shimFurStep)]
pub fn shim_fur_step(now_ms: f64, start: Option<f64>, last: Option<f64>) -> Vec<f64> {
    r::fur_step(now_ms, start, last).to_vec()
}

/// `_syncClearBackground`: `[hex, alpha, fromClearColor]`, or empty to leave
/// the scene as it is.
#[wasm_bindgen(js_name = shimClearBackground)]
pub fn shim_clear_background(
    clear_set: bool,
    clear_hex: u32,
    clear_alpha: f64,
    from_clear: bool,
    scene_alpha: Option<f64>,
) -> Vec<f64> {
    r::clear_background(clear_set, clear_hex, clear_alpha, from_clear, scene_alpha)
        .map_or_else(Vec::new, |p| p.to_vec())
}

#[wasm_bindgen(js_name = shimClearColorHex)]
pub fn shim_clear_color_hex(hex: f64) -> Option<u32> {
    r::clear_color_hex(hex)
}

#[wasm_bindgen(js_name = shimClearColorRgbHex)]
pub fn shim_clear_color_rgb_hex(red: f64, green: f64, blue: f64) -> u32 {
    r::clear_color_rgb_hex(red, green, blue)
}

#[wasm_bindgen(js_name = shimClearAlpha)]
pub fn shim_clear_alpha(alpha: f64) -> f64 {
    r::clear_alpha(alpha)
}

#[wasm_bindgen(js_name = shimEnvironmentMethod)]
pub fn shim_environment_method(has_cube: bool, has_map: bool) -> String {
    r::environment_method(has_cube, has_map).to_string()
}

/// `[width, height, faceSize]`.
#[wasm_bindgen(js_name = shimPmremEquirectPlan)]
pub fn shim_pmrem_equirect_plan(width: Option<f64>, height: Option<f64>) -> Vec<f64> {
    r::pmrem_equirect_plan(width, height).to_vec()
}

#[wasm_bindgen(js_name = shimPmremSceneSize)]
pub fn shim_pmrem_scene_size(size: Option<f64>) -> f64 {
    r::pmrem_scene_size(size)
}

/// `Reflector`'s oblique near plane: the projection at scratch 0..16, the
/// view matrix at 16..32, the plane's normal at 32..35 and a point on it at
/// 35..38; the changed projection comes back at 0..16.
#[wasm_bindgen(js_name = shimObliqueNearPlane)]
pub fn shim_oblique_near_plane(clip_bias: f64) {
    let s = super::shim_abi::scratch();
    let p: [f64; 16] = s[..16].try_into().unwrap();
    let view: [f64; 16] = s[16..32].try_into().unwrap();
    let normal = [s[32], s[33], s[34]];
    let point = [s[35], s[36], s[37]];
    s[..16].copy_from_slice(&r::oblique_near_plane(&p, normal, point, &view, clip_bias));
}
