//! The scratch buffer the shim's glue and the `src/wasm/shim_*.rs` bindings
//! pass numbers through.
//!
//! A kernel such as `Matrix4.multiply` takes 32 doubles and returns 16. Passing
//! them as arguments or `Vec`s would allocate on every call; instead the glue
//! writes inputs into a `Float64Array` view of this buffer, calls the kernel,
//! and reads the outputs back from the same view. Each binding documents its
//! slot layout. Scalars that fit in a few arguments are passed directly.
//!
//! Inputs always start at slot 0, the receiver first. Results differ by file:
//! `shim_math`'s kernels write their one result over slot 0, while
//! `shim_bounds` writes a changed receiver back at slot 0 and every other
//! result at slot 128 (`shim_bounds::OUT`). Bounds results are often several
//! values (`Ray.distanceSqToSegment`: a distance and two points) or another
//! type than the receiver (`Box3.getBoundingSphere`), and one fixed slot
//! spares the glue from working out where each receiver ends.
//!
//! The JS view (`_shimScratch()` in the shim) is recreated when wasm memory
//! grows, which detaches the old `ArrayBuffer`.

use std::cell::UnsafeCell;
use wasm_bindgen::prelude::*;

/// Doubles in the scratch buffer: two 4×4 matrices and room to spare, or a
/// Triangle/Frustum's worth of inputs.
pub const SCRATCH_LEN: usize = 256;

struct Scratch(UnsafeCell<[f64; SCRATCH_LEN]>);
// Only the shim's glue calls in, and it runs on one thread (the page's or a
// single worker's).
unsafe impl Sync for Scratch {}

static SCRATCH: Scratch = Scratch(UnsafeCell::new([0.0; SCRATCH_LEN]));

/// The scratch buffer, for a binding's body. Bindings never call one another
/// while holding it, so there is one borrow at a time.
#[allow(clippy::mut_from_ref)]
#[inline(always)]
pub(crate) fn scratch() -> &'static mut [f64; SCRATCH_LEN] {
    unsafe { &mut *SCRATCH.0.get() }
}

/// Byte offset of the scratch buffer in wasm memory.
#[wasm_bindgen(js_name = shimScratchPtr)]
pub fn shim_scratch_ptr() -> u32 {
    SCRATCH.0.get() as u32
}

/// Its length in doubles.
#[wasm_bindgen(js_name = shimScratchLen)]
pub fn shim_scratch_len() -> u32 {
    SCRATCH_LEN as u32
}

/// The wasm `Memory`, so the glue can view the buffer however the module was
/// initialised (`init`, `initSync`, a worker).
#[wasm_bindgen(js_name = shimMemory)]
pub fn shim_memory() -> JsValue {
    wasm_bindgen::memory()
}
