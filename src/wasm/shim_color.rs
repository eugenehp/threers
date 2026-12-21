//! Bindings for `crate::three_shim::color`: thin wrappers, numbers through
//! `super::shim_abi::scratch()` where a kernel takes or returns more than a few.

use std::cell::Cell;

use wasm_bindgen::prelude::*;

use super::shim_abi::scratch;
use crate::three_shim::color::{self as k, Management, Space};

thread_local! {
    /// `ColorManagement`'s `enabled` and `workingColorSpace`.
    static CM: Cell<Management> = Cell::new(Management::default());
}

fn cm() -> Management {
    CM.with(Cell::get)
}

/// A colour-space argument: `undefined`, `null`, `''` and unknown names
/// convert nothing.
fn space(s: Option<String>) -> Option<Space> {
    s.as_deref().and_then(Space::parse)
}

/// Results go to scratch slots 0..3.
fn out(c: [f64; 3]) {
    scratch()[..3].copy_from_slice(&c);
}

/// A setter's result, and its warning on `console.warn` as three.js prints it.
fn out_warned((c, warning): k::Parsed) {
    out(c);
    if let Some(w) = warning {
        web_sys::console::warn_1(&w.into());
    }
}

/// `ColorManagement.enabled = on`.
#[wasm_bindgen(js_name = shimColorManagementSetEnabled)]
pub fn color_management_set_enabled(on: bool) {
    CM.with(|c| {
        c.set(Management {
            enabled: on,
            ..c.get()
        })
    });
}

/// `ColorManagement.workingColorSpace = name`; throws on anything but the
/// linear spaces.
#[wasm_bindgen(js_name = shimColorManagementSetWorking)]
pub fn color_management_set_working(name: &str) -> Result<(), JsError> {
    let mut m = cm();
    m.set_working(name).map_err(|e| JsError::new(&e))?;
    CM.with(|c| c.set(m));
    Ok(())
}

/// `ColorManagement.getPrimaries` / `getTransfer` (`transfer` true).
#[wasm_bindgen(js_name = shimColorSpaceInfo)]
pub fn color_space_info(name: &str, transfer: bool) -> Result<String, JsError> {
    if transfer && name.is_empty() {
        return Ok("linear".into());
    }
    let s = Space::parse(name)
        .ok_or_else(|| JsError::new(&format!("Unknown color space \"{name}\"")))?;
    Ok(if transfer {
        s.transfer()
    } else {
        s.primaries()
    }
    .into())
}

/// `ColorManagement.convert` of `(r, g, b)` → slots 0..3.
#[wasm_bindgen(js_name = shimColorConvert)]
pub fn color_convert(r: f64, g: f64, b: f64, source: Option<String>, target: Option<String>) {
    out(cm().convert([r, g, b], space(source), space(target)));
}

/// `toWorkingColorSpace` (`to_working`) or `fromWorkingColorSpace` → slots 0..3.
#[wasm_bindgen(js_name = shimColorWorking)]
pub fn color_working(r: f64, g: f64, b: f64, cs: Option<String>, to_working: bool) {
    let m = cm();
    out(if to_working {
        m.to_working([r, g, b], space(cs))
    } else {
        m.from_working([r, g, b], space(cs))
    });
}

/// `SRGBToLinear` (`to_linear`) or `LinearToSRGB` per channel → slots 0..3.
#[wasm_bindgen(js_name = shimColorTransfer)]
pub fn color_transfer(r: f64, g: f64, b: f64, to_linear: bool) {
    out([r, g, b].map(if to_linear {
        k::srgb_to_linear
    } else {
        k::linear_to_srgb
    }));
}

/// `Color.setHex` → slots 0..3.
#[wasm_bindgen(js_name = shimColorSetHex)]
pub fn color_set_hex(hex: f64, cs: Option<String>) {
    out(k::set_hex(&cm(), hex, space(cs)));
}

/// `Color.setHSL` → slots 0..3.
#[wasm_bindgen(js_name = shimColorSetHSL)]
pub fn color_set_hsl(h: f64, s: f64, l: f64, cs: Option<String>) {
    out(k::set_hsl(&cm(), h, s, l, space(cs)));
}

/// `Color.setStyle` on the colour `(r, g, b)` → slots 0..3 (unchanged when
/// nothing parsed), warning as three.js does.
#[wasm_bindgen(js_name = shimColorSetStyle)]
pub fn color_set_style(style: &str, r: f64, g: f64, b: f64, cs: Option<String>) {
    out_warned(k::set_style(&cm(), [r, g, b], style, space(cs)));
}

/// `Color.setColorName` on the colour `(r, g, b)` → slots 0..3.
#[wasm_bindgen(js_name = shimColorSetColorName)]
pub fn color_set_color_name(name: &str, r: f64, g: f64, b: f64, cs: Option<String>) {
    out_warned(k::set_color_name(&cm(), [r, g, b], name, space(cs)));
}

/// `Color.getHex`.
#[wasm_bindgen(js_name = shimColorGetHex)]
pub fn color_get_hex(r: f64, g: f64, b: f64, cs: Option<String>) -> f64 {
    k::get_hex(&cm(), [r, g, b], space(cs))
}

/// `Color.getHexString`.
#[wasm_bindgen(js_name = shimColorGetHexString)]
pub fn color_get_hex_string(r: f64, g: f64, b: f64, cs: Option<String>) -> String {
    k::get_hex_string(&cm(), [r, g, b], space(cs))
}

/// `Color.getStyle`; a `null` space prints as three.js would.
#[wasm_bindgen(js_name = shimColorGetStyle)]
pub fn color_get_style(r: f64, g: f64, b: f64, cs: Option<String>) -> String {
    k::get_style(&cm(), [r, g, b], cs.as_deref().unwrap_or("null"))
}

/// `Color.getHSL` → `h, s, l` in slots 0..3.
#[wasm_bindgen(js_name = shimColorGetHSL)]
pub fn color_get_hsl(r: f64, g: f64, b: f64, cs: Option<String>) {
    out(k::get_hsl(&cm(), [r, g, b], space(cs)));
}

/// `Color.offsetHSL` → slots 0..3.
#[wasm_bindgen(js_name = shimColorOffsetHSL)]
pub fn color_offset_hsl(r: f64, g: f64, b: f64, h: f64, s: f64, l: f64) {
    out(k::offset_hsl(&cm(), [r, g, b], h, s, l));
}

/// `Color.lerpHSL` → slots 0..3.
#[wasm_bindgen(js_name = shimColorLerpHSL)]
pub fn color_lerp_hsl(r: f64, g: f64, b: f64, r2: f64, g2: f64, b2: f64, alpha: f64) {
    out(k::lerp_hsl(&cm(), [r, g, b], [r2, g2, b2], alpha));
}

/// `Color.lerp` / `lerpColors` → slots 0..3.
#[wasm_bindgen(js_name = shimColorLerp)]
pub fn color_lerp(r: f64, g: f64, b: f64, r2: f64, g2: f64, b2: f64, alpha: f64) {
    out(k::lerp([r, g, b], [r2, g2, b2], alpha));
}

/// Channel-wise `a op b` → slots 0..3: `op` 0 add, 1 sub (floored at 0),
/// 2 multiply.
#[wasm_bindgen(js_name = shimColorCombine)]
pub fn color_combine(r: f64, g: f64, b: f64, r2: f64, g2: f64, b2: f64, op: u32) {
    let (a, c) = ([r, g, b], [r2, g2, b2]);
    out(match op {
        0 => k::add(a, c),
        1 => k::sub(a, c),
        _ => k::multiply(a, c),
    });
}

/// `Color.addScalar` (`multiply` false) / `multiplyScalar` → slots 0..3.
#[wasm_bindgen(js_name = shimColorScalar)]
pub fn color_scalar(r: f64, g: f64, b: f64, s: f64, multiply: bool) {
    out(if multiply {
        k::multiply_scalar([r, g, b], s)
    } else {
        k::add_scalar([r, g, b], s)
    });
}

/// `Color.applyMatrix3`: the matrix's `elements` in slots 0..9 → slots 0..3.
#[wasm_bindgen(js_name = shimColorApplyMatrix3)]
pub fn color_apply_matrix3(r: f64, g: f64, b: f64) {
    let s = scratch();
    let e: [f64; 9] = std::array::from_fn(|i| s[i]);
    out(k::apply_matrix3([r, g, b], &e));
}

/// `Color.NAMES`: a plain object of name → hex.
#[wasm_bindgen(js_name = shimColorNames)]
pub fn color_names() -> js_sys::Object {
    let o = js_sys::Object::new();
    for (name, hex) in k::NAMES {
        let _ = js_sys::Reflect::set(&o, &JsValue::from_str(name), &JsValue::from(*hex));
    }
    o
}
