//! The motion_reel example in a browser: the same scene as
//! `cargo run --example motion_reel` (`examples/motion_reel/reel.rs`,
//! included as it is), posed for whatever time the page asks and drawn by
//! threers' UI pass on WebGPU, or WebGL2 where there is none, with its
//! soundtrack handed to the page to play. `build-web.sh` builds it into
//! `web/pkg-motion-reel/` for `web/examples/motion-reel.html`.

// The example's binary uses all of it; this crate's native build, which
// exists for `cargo check`, uses none.
#[allow(dead_code)]
#[path = "../../../examples/motion_reel/reel.rs"]
mod reel;

#[cfg(target_arch = "wasm32")]
mod web;
