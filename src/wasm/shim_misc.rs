//! Bindings for `crate::three_shim::misc`: thin wrappers, numbers through
//! `super::shim_abi::scratch()` where a kernel takes or returns more than a few.

use crate::three_shim::misc as m;
use wasm_bindgen::prelude::*;

/// `imageVisibility(values, width, height)`: an image's visibility amplitude
/// (`crate::utils::fft::image_visibility`), `n × n` with zero frequency at the
/// centre, `n` from [`shim_image_visibility_grid`].
#[wasm_bindgen(js_name = shimImageVisibility)]
pub fn shim_image_visibility(values: &[f32], width: u32, height: u32) -> Vec<f32> {
    crate::utils::fft::image_visibility(values, width as usize, height as usize).1
}

/// The grid side `imageVisibility` transforms a `width × height` image on.
#[wasm_bindgen(js_name = shimImageVisibilityGrid)]
pub fn shim_image_visibility_grid(width: u32, height: u32) -> u32 {
    crate::utils::fft::visibility_grid(width as usize, height as usize) as u32
}

/// `ImprovedNoise.noise(x, y, z)`.
#[wasm_bindgen(js_name = shimImprovedNoise)]
pub fn shim_improved_noise(x: f64, y: f64, z: f64) -> f64 {
    m::improved_noise(x, y, z)
}

/// `SimplexNoise(r)`'s permutation from 256 draws of `r.random()`.
#[wasm_bindgen(js_name = shimSimplexPermutation)]
pub fn shim_simplex_permutation(randoms: &[f64]) -> Vec<u8> {
    m::simplex_permutation(randoms)
}

/// `captureSceneFrames`' `[fps, frameCount]` from its options (each `| 0`,
/// `duration` a number or 0).
#[wasm_bindgen(js_name = shimCaptureFrames)]
pub fn shim_capture_frames(fps: f64, frame_count: f64, frames: f64, duration: f64) -> Vec<f64> {
    let (fps, n) = m::capture_frames(fps, frame_count, frames, duration);
    vec![fps, n]
}

/// The frames a capture keeps in flight: `concurrency` (a number, or
/// undefined), `parallel` when it is a number, whether `parallel` is set.
#[wasm_bindgen(js_name = shimCaptureConcurrency)]
pub fn shim_capture_concurrency(
    concurrency: Option<f64>,
    parallel_number: Option<f64>,
    parallel: bool,
    frame_count: f64,
) -> f64 {
    m::capture_concurrency(concurrency, parallel_number, parallel, frame_count)
}

/// `transparentCornerPunch`'s square side (`punch_true` for `true`).
#[wasm_bindgen(js_name = shimCornerPunchSize)]
pub fn shim_corner_punch_size(punch_true: bool, punch: f64, width: f64, height: f64) -> f64 {
    m::corner_punch_size(punch_true, punch, width, height)
}

/// A frame with its corner square made transparent.
#[wasm_bindgen(js_name = shimPunchCorner)]
pub fn shim_punch_corner(rgba: &[u8], width: usize, size: usize) -> Vec<u8> {
    m::punch_corner(rgba, width, size)
}

/// `AudioAnalyser.getAverageFrequency()`.
#[wasm_bindgen(js_name = shimAverage)]
pub fn shim_average(data: &[u8]) -> f64 {
    m::average(data)
}

/// `Candle`'s default seed from a draw of `Math.random()`.
#[wasm_bindgen(js_name = shimCandleSeed)]
pub fn shim_candle_seed(random: f64) -> f64 {
    m::candle_seed(random)
}

/// `SVGRenderer.info.render`'s `[faces, vertices]` for a document.
#[wasm_bindgen(js_name = shimSvgRenderInfo)]
pub fn shim_svg_render_info(markup: &str) -> Vec<u32> {
    m::svg_render_info(markup).to_vec()
}
