//! WebGL2 shaders translated ahead: the GLSL recording a `glsl-record` build
//! takes, and a `glsl-replay` build installs (`web/build.sh`, GLSL_RECORD=1
//! and GLSL=1; `docs/web.md`). Both need the patched wgpu in `vendor/`, whose
//! features `web/build.sh` turns on beside these.

use wasm_bindgen::prelude::*;

/// Installs a GLSL recording for every WebGL2 renderer made afterwards: a
/// WGSL module in it is not parsed, and each of its pipeline stages compiles
/// the recorded GLSL. A stage it lacks is translated as without one. Returns
/// the number of stages; once per page or worker.
#[cfg(feature = "glsl-replay")]
#[wasm_bindgen(js_name = glslInstallRecording)]
pub fn glsl_install_recording(bytes: &[u8]) -> Result<u32, JsValue> {
    wgpu_hal::recorded::install(bytes)
        .map(|n| n as u32)
        .map_err(JsValue::from_str)
}

/// The GLSL this page's WebGL2 renderers translated since the last call, as
/// records to append to a recording (`web/scripts/record-glsl.mjs`).
#[cfg(feature = "glsl-record")]
#[wasm_bindgen(js_name = glslTakeRecording)]
pub fn glsl_take_recording() -> Vec<u8> {
    wgpu_hal::recorded::take_recording()
}
