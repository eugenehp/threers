//! MuJoCo through its C API, for the parity harness's reference side.

#![allow(non_upper_case_globals, non_camel_case_types, non_snake_case, dead_code, clippy::all)]

pub mod sys {
    #![allow(non_upper_case_globals, non_camel_case_types, non_snake_case, dead_code, improper_ctypes, clippy::all)]
    include!(concat!(env!("OUT_DIR"), "/mujoco.rs"));

    unsafe extern "C" {
        /// Exported by the library, not declared in its header.
        pub fn mjv_updateActiveSkin(m: *const mjModel, d: *const mjData, scn: *mut mjvScene, opt: *const mjvOption);
    }
}

pub mod layout {
    use super::sys::*;
    include!(concat!(env!("OUT_DIR"), "/layout.rs"));
}

use std::ffi::{CStr, CString};
use sys::*;

/// C's `%.{p}g`: `p` significant digits, exponent form outside
/// `[1e-4, 10^p)`, trailing zeros dropped — the goldens' number format.
pub fn g(x: f64, p: usize) -> String {
    if x.is_nan() {
        return if x.is_sign_negative() { "-nan" } else { "nan" }.into();
    }
    if x.is_infinite() {
        return if x < 0.0 { "-inf" } else { "inf" }.into();
    }
    if x == 0.0 {
        return if x.is_sign_negative() { "-0" } else { "0" }.into();
    }
    let strip = |s: String| -> String {
        if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s }
    };
    let e_form = format!("{:.*e}", p - 1, x);
    let (mant, exp) = e_form.split_once('e').unwrap();
    let e: i32 = exp.parse().unwrap();
    if e < -4 || e >= p as i32 {
        format!("{}e{}{:02}", strip(mant.to_string()), if e < 0 { '-' } else { '+' }, e.abs())
    } else {
        strip(format!("{:.*}", (p as i32 - 1 - e) as usize, x))
    }
}

/// `%.17g`.
pub fn g17(x: f64) -> String {
    g(x, 17)
}

/// A slice of `n` values from a MuJoCo array.
///
/// # Safety
/// `p` points at `n` values (or `n` is 0).
pub unsafe fn arr<'a, T>(p: *const T, n: i64) -> &'a [T] {
    if n <= 0 || p.is_null() { &[] } else { unsafe { std::slice::from_raw_parts(p, n as usize) } }
}

/// Load a scene. What MJCF cannot say and the spec can is set from custom
/// numerics before compiling: `flex_viscosity:NAME` (a particle flex's SPH
/// viscosity, `mjsFlex.viscosity`).
pub fn load(path: &str) -> Result<*mut mjModel, String> {
    let mut err = vec![0 as std::os::raw::c_char; 1000];
    let cpath = CString::new(path).unwrap();
    unsafe {
        let spec = mj_parseXML(cpath.as_ptr(), std::ptr::null(), err.as_mut_ptr(), err.len() as i32);
        if spec.is_null() {
            return Err(CStr::from_ptr(err.as_ptr()).to_string_lossy().into_owned());
        }
        let prefix = "flex_viscosity:";
        let mut el = mjs_firstElement(spec, mjOBJ_NUMERIC);
        while !el.is_null() {
            let name = CStr::from_ptr(mjs_getString(mjs_getName(el))).to_string_lossy().into_owned();
            if let Some(flex) = name.strip_prefix(prefix) {
                let cflex = CString::new(flex).unwrap();
                let fl = mjs_findElement(spec, mjOBJ_FLEX, cflex.as_ptr());
                let num = mjs_asNumeric(el);
                let vals = if num.is_null() { std::ptr::null() } else { mjs_getDouble((*num).data, std::ptr::null_mut()) };
                if fl.is_null() || vals.is_null() {
                    mj_deleteSpec(spec);
                    return Err(format!("{name}: no such flex, or no value"));
                }
                (*mjs_asFlex(fl)).viscosity = *vals;
            }
            el = mjs_nextElement(spec, el);
        }
        let m = mj_compile(spec, std::ptr::null());
        if m.is_null() {
            let e = CStr::from_ptr(mjs_getError(spec)).to_string_lossy().into_owned();
            mj_deleteSpec(spec);
            return Err(e);
        }
        mj_deleteSpec(spec);
        Ok(m)
    }
}

/// Actuator `k`'s control at time `t`: a slow sine per actuator, inside its
/// control range when it has one — the formula the Rust side uses.
///
/// # Safety
/// `m` is a live model.
pub unsafe fn parity_ctrl(m: *const mjModel, k: usize, t: f64) -> f64 {
    let s = (2.0 * mjPI * 0.5 * (k as f64 + 1.0) * t).sin();
    unsafe {
        let m = &*m;
        if (*m.actuator_ctrllimited.add(k)) as u8 != 0 {
            let (lo, hi) = (*m.actuator_ctrlrange.add(2 * k), *m.actuator_ctrlrange.add(2 * k + 1));
            return 0.5 * (lo + hi) + 0.5 * (hi - lo) * s;
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::g;

    #[test]
    fn as_c_formats() {
        for (x, want) in [
            (0.1, "0.10000000000000001"),
            (1.0, "1"),
            (-2.5e-7, "-2.4999999999999999e-07"),
            (123456789012345678.0, "1.2345678901234568e+17"),
            (1e-4, "0.0001"),
            (0.0, "0"),
        ] {
            assert_eq!(g(x, 17), want);
        }
        assert_eq!(g(0.1f32 as f64, 9), "0.100000001");
    }
}
