//! Bindings for `crate::three_shim::helpers`: thin wrappers, numbers through
//! `super::shim_abi::scratch()` where a kernel takes or returns more than a few.

use super::shim_abi::scratch;
use crate::three_shim::helpers as h;
use wasm_bindgen::prelude::*;

/// `ArrowHelper`'s head length and width, at scratch 0 and 1.
#[wasm_bindgen(js_name = shimArrowHead)]
pub fn shim_arrow_head(length: f64, head_length: Option<f64>, head_width: Option<f64>) {
    scratch()[..2].copy_from_slice(&h::arrow_head(length, head_length, head_width));
}
