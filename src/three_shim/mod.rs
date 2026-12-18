//! The logic behind `web/threejs-shim.js`, in Rust.
//!
//! The shim exposes the three.js r165 `THREE.*` API in the browser. Everything
//! it computes — math, transforms, option parsing, state machines, parsers —
//! lives here as plain Rust with no wasm or JS types, so it builds on every
//! target and is tested natively with `cargo test -p threers three_shim`. The
//! bindings in `src/wasm/shim_*.rs` are thin `#[wasm_bindgen]` wrappers over it,
//! and the JavaScript is left as glue: property storage, argument shapes,
//! browser APIs (DOM, fetch, events, WebAudio, WebXR), and calls into wasm.
//!
//! Numbers are `f64` throughout: the parity tests compare against three.js
//! itself to 1e-12, and three.js computes in doubles. Each function follows
//! three.js's own operation order so the last bits agree.

pub mod animation;

pub mod bounds;
pub mod color;
pub mod controls;
pub mod curves;
pub mod geometry;
pub mod helpers;
pub mod lights;
pub mod loaders;
pub mod materials;
pub mod math;
pub mod misc;
pub mod object3d;
pub mod postfx;

pub mod raycast;
pub mod renderer;
pub mod textures;
