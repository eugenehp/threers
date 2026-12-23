//! The pool example in a browser: the same physics and game as
//! `cargo run --example pool` (`examples/pool/physics.rs` and
//! `examples/pool/game.rs`, included as they are), on a canvas through WebGPU,
//! or WebGL2 where there is none. `web/pool/build.sh` builds it into
//! `web/pkg-pool/` for `web/pool/index.html`.

// The example's binary uses all of both; this crate's native build, which
// exists for `cargo check` and the tests, uses none of the game.
#[allow(dead_code)]
#[path = "../../../examples/pool/physics.rs"]
mod physics;

#[allow(dead_code)]
#[path = "../../../examples/pool/game.rs"]
mod game;

#[cfg(target_arch = "wasm32")]
mod web;
