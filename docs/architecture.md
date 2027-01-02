# Project layout and architecture

Part of the [threers](../README.md) documentation.

## Project layout

```
src/                 Rust library (scene graph, renderer, loaders, …)
  gpu.rs             Device acquisition + the limits a renderer needs asked for
  renderer/          wgpu pipelines, post-fx, headless offscreen
    light_clusters.rs  Which lights reach which part of the view
    virtual_shadow.rs  Which pages of a virtual shadow map a view needs, and which are stale
    renderer/occlusion.rs  What hides what (`occlusion`), over threers-cull
  meshlet_lod.rs     Level of detail across one mesh (`meshlet`), over threers-meshlet
  virtual_texture.rs Virtual textures on the GPU (`virtual_texture`), over threers-vt
  profiler.rs        CPU scopes and GPU pass times per frame, as a Chrome trace
  renderer/graph.rs  The renderer as a render-graph pass (`graph`), over threers-rendergraph
    fullscreen.rs    Fullscreen passes: targets, ping-pong pairs, vertex stage
    readback.rs      Pixels off the device: row padding and half floats
    colorspace.rs    The sRGB transfer function in WGSL, for shaders
  metal/             Metal backend (`metal`, macOS/iOS) — objc runtime, MSL, headless + CAMetalLayer
  metal/visionos/    visionOS (`visionos`) — CompositorServices frame loop, ARKit world tracking
  prelude.rs         `use threers::prelude::*`
  materials/         PBR + ShaderMaterial
  csg/               Rust CSG (`bvh-csg`) — Evaluator, Brush, hierarchy
  mesh_bvh/          Rust BVH (`mesh-bvh`)
  openscad/          OpenSCAD front end (`openscad`) — scad interpreter, Solid/scad! DSL
  exact_csg/         Watertight mesh-arrangement CSG kernel (curved∧curved)
  fluid/             2D fluid simulation (`fluid`) — solver passes, WGSL, browser shell
  rlx/               RLX bridge (`rlx`, `rlx-geo`) — tensors, graph runner, Delaunay
  wasm.rs            #[wasm_bindgen] exports (web only)
web/
  threejs-shim.js    THREE-compatible JS API over wasm
  openscad-*.html    OpenSCAD playground / gallery / assemblies
  fluid.html         The fluid simulation, with its knobs (`FLUID=1 web/build.sh`)
  csg/               JS three-bvh-csg port (loaded when BVH_CSG=1)
  connectome/        Connectome node-cloud viewer (page + viewer.js)
  robot-arm/         Scrubbable player for the robot cell
  physics-bench/     Physics benchmark UI
  mesh-bvh-*.js      mesh-bvh addon / stub
  pkg/               wasm-pack output (threers.js, threers_bg.wasm)
  post-build.sh      Patches wasm glue for Safari; generates .d.ts
crates/
  threers-codec/     Pure-Rust media codecs: video encoders and decoders, audio, containers (`native-codec`, `native-decode`)
  threers-window/    Windows, input and the event loop on each system; a view in a SwiftUI app
  threers-video/     Video on meshes and frame-sequence export, over threers-codec
  threers-meshlet/   Meshlets and a cluster LOD hierarchy (virtual geometry, CPU side)
  threers-rendergraph/ Frames as passes: ordering, dropping unneeded passes, transient memory shared, per-pass GPU times
  threers-vt/        Virtual texture bookkeeping: pages, atlas cache, page table, feedback, WGSL
  threers-editor/    A level editor inside a threers-ecs game: gizmo, inspector, undo, save
  threers-android-demo/ A threers-ecs game packaged as an Android app
  threers-cull/      Scene BVH, frustum and software occlusion culling, LOD selection, instancing batches
  threers-vfx/       Particle effects as module graphs: CPU simulation and a WGSL compute kernel
  threers-cook/      Cooked asset packs: content-addressed chunks, dependency graph, incremental cooks
  threers-nav/       Navigation meshes, path queries and crowd steering
  threers-net/       Replication: channels, delta snapshots, prediction and rollback
  threers-animgraph/ Animation state machines and blend trees
  threers-physics/   Rigid bodies, joints, queries, IK, swept CCD, vehicles, tendons
  threers-probe/     Screen-space neural GI from a G-buffer and lighting probes
  threers-continuum/ Tendon-driven continuum robots: elastic-hinge rods, cables
  threers-mechanism-tour/  Twelve .scad mechanisms, assembled and checked
  threers-animation/ Easing, tweens, springs, timelines, ragdoll blending
  threers-ecs/       Game layer over the scene graph: ECS, fixed-step App, input, audio
  threers-hop/       The `hop` example as a browser package
  threers-js/        npm / Deno / Node ESM publish root (THREE shim + wasm)
  threers-node/      npm native Node addon (napi-rs; per-arch @threers/node-*)
  threers-py/        PyPI publish root (PyO3 / maturin)
  threers-ocean/     Ocean-water demo, as a browser package
  threers-physics-bench/  Browser benchmark (six scenes)
  threers-robot-arm/ Pick-and-place cell + inverse-dynamics sizing
  threers-connectome/  Both fly connectomes as a browser node cloud + tree reader
tests/               Integration tests (rendering, loaders, CAD, UI, …) + parity/
examples/            Native demos (cube, headless_video, shader_material, …)
scripts/             CI helpers (test sharding, skip gates), release checks, smoke tests
CHANGELOG.md         Release history
```

## Architecture

```
┌─────────────────────────────────────────────────────────┐
│  Browser: three.js app code (or parity scene HTML)      │
│       ↓ import                                            │
│  web/threejs-shim.js  ──►  wasm WebRenderer / WebScene  │
│  (+ optional mesh-bvh / bvh-csg addons)                 │
└──────────────────────────────┬──────────────────────────┘
                               ↓
┌──────────────────────────────────────────────────────────┐
│  Rust: Scene → Renderer (wgpu) → surface or RenderTarget │
│        Materials / lights / post-fx (EffectComposer)     │
│        Optional: MeshBvh, CsgEvaluator                   │
│        Optional: HeadlessRenderer → video / native-codec │
└──────────────────────────────────────────────────────────┘
```

- **Native path**: `Renderer::new(device, queue, format)` → `render()` / `render_to()`; or `HeadlessRenderer` for offscreen RGBA.
- **Web path**: `WebRenderer` owns the wgpu surface for a `<canvas>`; render targets and post-fx are registered by integer id across the JS boundary.
- **Post-fx**: A single WGSL module (`src/renderer/shader.rs`) switches on `effect_kind` (copy, FXAA, glitch, bloom, …). The JS `EffectComposer` mirrors three.js pass order. A `Pass` is normally a *description* — a name and a fragment shader the composer compiles and runs — and `DrawPass` is the escape hatch for something that owns GPU state and draws itself, which is how a simulation joins the chain rather than wrapping it.
- **Shared GPU utilities**: `gpu::GpuContext` opens a device with the limits the renderer needs (two binding counts the downlevel defaults set too low); `renderer::fullscreen` is the targets, ping-pong pairs, vertex stage and draw call that every screen-space effect was writing for itself; `renderer::readback` is the one half-float decoder and the one row-padding fix; `renderer::colorspace` is the sRGB curve as a WGSL prelude. New effects should reach for these rather than growing a ninth copy.
- **CSG**: Rust `CsgEvaluator` for native/tests; browser parity scenes use the JS port under `web/csg/` with wasm BVH for splits.
- **Codecs**: `native-codec` encodes/decodes in-process; `threers-video` exports every codec in-process too (H.264, HEVC, VP9, GIF, APNG, AAC sound), with no ffmpeg anywhere at run time. ffmpeg appears only in tests, as a reference decoder.

## Development

| Task | Command |
|------|---------|
| Native check | `cargo build` |
| With CSG | `cargo build --features bvh-csg` |
| Codecs | `cargo build --features native-codec` |
| Video export and video on meshes | `cargo build -p threers-video` |
| CSG unit/parity tests | `cargo test --features bvh-csg --lib csg` |
| Codec crate (all suites) | `cargo test -p threers-codec --all-features --release` |
| GIF codec tests | `cargo test -p threers-codec --lib gif --test gif` |
| H.264 codec tests | `cargo test -p threers-codec --test h264_ffmpeg --test h264_animation_parity` |
| H.264 wgpu GPU | `cargo test --features native-codec --test h264_gpu` |
| H.264 Metal GPU | `cargo test --features "metal,native-codec" --test h264_metal` |
| Planet tests (incl. GPU) | `cargo test --features planet --lib planet --test planet_render` |
| Fluid tests | `cargo test --features fluid --lib fluid::` |
| Shared GPU utilities | `cargo test --lib -- gpu:: renderer::fullscreen renderer::readback renderer::colorspace` |
| Fluid in a browser | `FEATURES=fluid,webgl TEST=fluid_webgl scripts/wasm-browser-test.sh` |
| RLX bridge tests | `cargo test --features "rlx,rlx-geo" --lib rlx:: --test rlx_bridge` |
| The core alone | `cargo build --no-default-features` (no GPU, no other threers crate: `log`, `slotmap` and `web-time` only) |
| The renderer alone | `cargo build --no-default-features --features render` |
| Wasm release | `wasm-pack build --target web --out-dir web/pkg && bash web/post-build.sh` |
| Feature wasm | `BVH_CSG=1` / `MESH_BVH=1` / `NATIVE_CODEC=1 web/build.sh` |
| Physics tests | `cargo test -p threers-physics -p threers-animation` |
| Robot cell | `cargo run -p threers-robot-arm --example console` |
| Robot cell (wasm player) | `crates/threers-robot-arm/build.sh` |
| Parity scenes | `cd tests/parity && node generate-scenes.js` |
| Rust scene snippets (parity UI Rust tab) | `cd tests/parity && node generate-rust-scenes.js` |
| Regenerate shim types | `node web/scripts/generate-shim-types.mjs` (also runs in post-build) |
| Docs | `cargo doc --features native-codec --open` |
| Release versions | `./scripts/release-versions.sh` |
| Release build/pack | `./scripts/release-all.sh pack` — npm mini+full, node, PyPI wheel |
| Release publish | `PUBLISH=1 ./scripts/release-all.sh publish` — see [docs/releasing.md](releasing.md) |
