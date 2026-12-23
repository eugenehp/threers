# Headless render and video export

Part of the [threers](../README.md) documentation.

# Headless render & video export

Native-only. `HeadlessRenderer` owns the wgpu device and an offscreen target; `export_video` encodes RGBA frames in-process, every codec threers' own (or the platform's hardware HEVC), with sound and captions; nothing is spawned.

## Antialiasing

Pick a level once on the builder and render with `render_antialiased`, which
does the level's accumulation and any post filter and reads back at the
output size:

```rust
use threers::{Antialias, HeadlessRenderer};

let mut hr = HeadlessRenderer::builder()
    .size(1920, 1080)
    .antialias(Antialias::High)
    .build()?;
let rgba = hr.render_antialiased(&mut scene, &camera); // 1920×1080 RGBA8
```

| Level    | What it does                                    | Scene draws |
|----------|-------------------------------------------------|-------------|
| `Off`    | one sample a pixel                              | 1           |
| `Fast`   | 4× MSAA                                         | 1           |
| `High`   | 4× MSAA at 3× supersampling, 2× if memory is short | 1        |
| `Best`   | `High` + 8 jittered samples averaged            | 8           |
| `Custom` | `{ supersample, msaa, samples }`, each chosen   | `samples`   |
| `Ssaa { level }` | three.js `SSAARenderPass`: `2^level` jittered draws | `2^level` |
| `Taa`    | three.js `TAARenderPass` with `accumulate`, over calls | 1 a call |
| `Temporal` | motion-vector TAA (`TemporalAaPass`), for animation | ~3 a frame |

The last three run three.js's post-processing passes through the composer,
with an `OutputPass` so the colours match the plain frame
(`Ssaa { level: 0 }` is it, to the byte). The temporal two keep their
history between calls: call `render_antialiased` once a frame and
`reset_temporal()` at a cut. `Taa` settles a still view (3.85 on the checks
after 32 calls) and smears anything moving (37.2 on the sliding box);
`Temporal` follows motion by a velocity prepass of every mesh, half the
error of no antialiasing while moving.

`High` takes 3× when the frame — about 40 bytes a supersampled pixel —
fits `antialias_memory` (default 2 GiB, `.antialias_memory(bytes)`) and the
device's largest texture: 1080p and 1440p get 3×, 4K gets 2×. Then it asks
the GPU: the 3× targets, with headroom, are allocated inside an
out-of-memory error scope, and if that fails it takes 2×.
`render_size()` says which. An explicit `.supersample(n)` after it wins.

Measured with limited RAM on a Radeon 780M (integrated, 2 GiB carve-out,
the rest from system memory), with a balloon process holding the rest of
the machine's memory: from 8 GB free down to 2 GB, 1080p and 1440p at 3×
cost what they cost with 40 GB free, and 4K at 2× likewise. The one frame
that did not fit was 4K at 3× with about 2 GB free, which crashed with
wgpu's out-of-memory error when forced — the default budget never chooses
it, and with a budget raised far enough to, the probe took 2× instead at
1.5 GB free. A cgroup memory cap does not model this: GPU memory is not
charged to it, and the same 3 GB frame ran unchanged under a 300 MB cap.

| `TemporalUpscale { scale }` | FSR 2-style: drawn at `scale`, rebuilt over frames | ~3 a frame |
| `SmaaT2x` | SMAA 1x on each frame, two jitter positions, half-and-half history | ~3 a frame |

`.post_aa(PostAa::Fxaa | PostAa::Smaa | PostAa::Cmaa2)` adds a morphological filter over
the finished frame (`postprocessing::PostAaFilter`, the same kernels as the
composer's passes): a few full-screen passes, no scene draw.

**Use `High`.** A large scene costs per object, not per pixel, so anything
that resolves more samples inside one draw is close to free there, and
anything that draws the scene again costs a whole frame per sample.
`cargo run --release --example aa_cost_large -- 200 5000 20000` measures
every technique; on an M4 Pro at 1920×1080, with error against a
1,024-sample reference in 8-bit steps at 256×256:

| Technique            | 200 ms | 5k ms | 20k ms | edges | texture | thin |
|----------------------|-------:|------:|-------:|------:|--------:|-----:|
| off                  |    7.8 |  22.6 |   95.1 |  0.97 |   21.42 | 20.46 |
| fxaa                 |   12.5 |  25.0 |   82.6 |  0.74 |   10.10 | 15.33 |
| smaa                 |   13.2 |  33.1 |   92.9 |  0.64 |   16.16 | 19.23 |
| msaa4 (`Fast`)       |    3.0 |  21.4 |   87.8 |  0.44 |   21.40 | 10.52 |
| msaa4+smaa           |   15.5 |  30.2 |   94.1 |  0.40 |   16.15 |  9.66 |
| ssaa2                |    6.6 |  25.3 |   85.3 |  0.11 |    5.97 |  4.47 |
| ssaa3                |   11.3 |  29.4 |   95.8 |  0.07 |    4.11 |  2.16 |
| msaa4+ssaa2          |    6.7 |  25.0 |   89.6 |  0.06 |    5.95 |  1.90 |
| msaa4+ssaa2+fxaa     |    8.8 |  27.5 |   92.4 |  0.79 |    6.47 |  9.76 |
| msaa4+ssaa2+smaa     |   23.2 |  37.6 |   96.9 |  0.06 |    5.60 |  3.40 |
| msaa4+ssaa3 (`High`) |    9.9 |  32.6 |   97.2 |  0.03 |    4.07 |  0.90 |
| accum8               |   64.6 |  93.4 |  253.1 |  0.35 |    5.32 |  7.97 |
| msaa4+accum8         |   73.2 | 102.0 |  243.1 |  0.10 |    5.27 |  3.01 |
| msaa4+ssaa2+accum8 (`Best`) | 182.7 | 271.7 | 392.7 | 0.09 | 1.69 | 1.40 |

`edges` is a tilted box, `texture` a receding plane of one-texel checks with
no mipmaps, `thin` a fan of wires thinner than a pixel. The GPU was busy
with other work throughout (100% utilisation from other processes), so the
times are ±15% at best and the 200-mesh column, which is GPU-bound, is the
noisiest; the error columns are exact.

### Post filters: CMAA2

`PostAa::Cmaa2` is Intel's CMAA2 2.3, ported to WGSL from its HLSL
(Apache-2.0; `NOTICE`, `src/postprocessing/cmaa2/`): compute passes that
blend only L shapes and long Z lines they are confident of. It is the best
and cheapest of the post filters — edges 0.30 against FXAA's 0.74 and SMAA's
0.64, half SMAA's error while moving — and the most conservative: on fine
texture it moves pixels 2.4× less than FXAA (`tests/antialias_levels.rs`).
Compute only (not WebGL2), 8-bit frames. Its blends are appended with
atomics, so their summation order, and the last bit of a few pixels, varies
run to run, as in Intel's.

`Antialias::SmaaT2x` is SMAA T2x: `TemporalAaPass` with `smaa` on,
`jitterCount` 2 (a quarter pixel each way along a diagonal) and `feedback`
0.5. On a still edge 0.99 against SMAA 1x's 1.29; on a moving box 0.67
against no antialiasing's 1.21 (`tests/antialias_levels.rs`). S2x and SMAA
4x need the composer's scene draw multisampled, which its half-float frames
do not allow; `Fast` with `PostAa::Smaa` is the spatial equivalent.

### Upscaling

Drawing below the output size and scaling up, at 256×256 from 128×128
(`examples/aa_upscale.rs`, error against a supersampled reference):

| Method | still | moving |
|---|---:|---:|
| native, full size | 5.32 | 5.28 |
| bilinear stretch | 9.54 | 9.49 |
| `Antialias::TemporalUpscale { scale: 0.5 }` | 5.52 | 6.73 |
| MetalFX spatial (`metalfx` feature) | 9.37 | 9.27 |

`TemporalUpscale` gets within 4% of the full-size frame on a still view at a
quarter of the shading, so an FSR 2 port would duplicate it. It saves
pixels, not draws — its velocity prepass draws the scene again, so on 20,000
meshes it costs about three scene draws — and its history clipping drops
wires thinner than a low-res pixel. Use it where pixels are the cost.

MetalFX (`metal::MetalUpscale::MetalFx` on the Metal headless renderer's
`render_scale`, behind the `metalfx` feature) replaces the bilinear stretch
with Apple's spatial scaler: 16% closer to the full-size frame than the
stretch on wires and texture (`tests/metalfx_upscale.rs`), but a spatial
scaler cannot bring back detail the frame never drew.

`metal::MetalUpscale::MetalFxTemporal` is Apple's temporal scaler: each
frame drawn a sub-pixel off (Halton, eight positions), its depth kept and a
camera-motion texture made from it, rebuilt into a history at the output
size. Motion is the camera's alone, so it is for scenes where only the
camera moves; it needs MSAA off and no supersampling, and falls back to the
spatial scaler otherwise. Against a 4× supersampled full-size frame
(`tests/metalfx_upscale.rs`, half resolution each way):

| Camera | bilinear | spatial | temporal |
|---|---:|---:|---:|
| still | 5.47 | 5.27 | 2.70 |
| slow orbit | 4.94 | 4.89 | 4.05 |
| fast orbit | 5.03 | 5.17 | 5.28 |

The signs MetalFX expects were measured, not assumed: the jitter it wants is
the negation of the one drawn with (the other three combinations scored
8.7–14), and the motion is pixels from now to then. The main pass's depth is
otherwise left unstored on Metal; read, it was NaN, which is why the path
stores it for these frames.

### Pixel filter for accumulation

`.pixel_filter(PixelFilter::BlackmanHarris { width: 1.5 })` spreads
accumulated samples as Cycles does — importance-sampled from the window,
each sample weighted equally — instead of over the pixel's square.
Measured on wires panning a quarter pixel a frame (`examples/aa_filters.rs`):
at 8 samples it is noisier and shimmers more than the box (5.54 against
4.87); at 16, 7% less shimmer at the same noise, with a softer picture. The
box stays the default.

### More samples per pixel in one draw

`HeadlessBuilder::msaa_samples(8)` (or `Antialias::Custom { msaa: 8, .. }`)
draws MSAA with eight samples where the adapter supports eight for the
colour format and `Depth32Float`; otherwise four, said on stderr. On a
Radeon 780M (Vulkan) the edge came out 0.763 against 4×'s 0.900; wgpu's
Metal backend on an M4 Pro does not offer 8 for `Rgba8UnormSrgb`, so there
it is 4×. Native only — WebGPU allows 1 and 4.

`HeadlessBuilder::sample_shading(true)` (`RendererOptions::sample_shading`)
runs the main shader once per MSAA sample, its inputs interpolated at each
sample, so textures and lighting resolve as supersampling resolves them from
one draw: the one-texel checks under 4× MSAA went from 21.5 to 7.2 (2×
supersampling: 6.0). Material-variant pipelines (maps outside the shared
layout) still shade per pixel. Native only.

### Temporal disocclusion

`disocclusion` on `TemporalAaPass` drops history where last frame's depth
says the surface was hidden then (camera motion only), which the colour clip
keeps whenever the two colours are alike. A small gain — 0.9% on a pole
panning across a checker wall — and none on a still view, so it is off by
default (`tests/temporal_disocclusion.rs`). A thin-feature mask (wider clip
on one-pixel ridges, after FSR's lock) was tried and measured no change on
wires thinner than a pixel; it is not in.

### Learned temporal

`Antialias::Learned` is `Temporal` with a trained network steering the
resolve (`TemporalAaPass`'s `learned`). A hand-written resolve makes the same
three choices for every pixel — how much of the new frame to take, how hard
to clip the history to the colours around it, how to rebuild a pixel from a
sample that is not at its centre. The network makes them per pixel: a blend,
a clip width and a 3×3 reconstruction filter, from the new frame, the
history fetched where the pixel was (at the nearest depth of a 3×3, as the
hand-written resolve does), where there is no history, a depth mismatch for
disocclusion, and the jitter. It only steers: the output is always a convex
filter of the frame blended with a clipped history, so it cannot paint
detail that is not there. It is experimental: better than `Temporal` on
every score below, but it costs more than `Temporal` itself.

In the gallery (`examples/aa_gallery.rs`, 2026-12-11; † timed while other
work had the M4 Pro's GPU, 90–97% busy):

| 1920×1080 | ms a frame (M4 Pro / Radeon 780M) | error | flicker | edges | texture | thin | moving |
|---|---|---|---|---|---|---|---|
| `Temporal` | 27.6† / 33.6 | 4.31 | 3.67 | 0.53 | 2.24 | 14.16 | 0.31 |
| `Learned` | 39.2† / 60.0 | 3.78 | 3.32 | 0.43 | 1.83 | 12.49 | 0.37 |

On held-out CAD parts (`out/aa_dataset3/test.bin`, content nothing was
trained or selected on), error 0.671 → 0.624 and flicker 0.446 → 0.393
against `Temporal`'s resolve; in the renderer (`tests/learned_taa.rs`), a
sliding box 0.174 → 0.167 and sub-pixel wires under a turning camera
17.64 → 16.98.

The cost on an idle M4 Pro with one mesh, so the anti-aliasing is most of
the frame: no anti-aliasing 2.6 ms, `Temporal` 10.1, `Learned` 21.7 —
about 7 ms of network (eight compute passes at half and quarter
resolution) and 4 of resolve, which runs the network's full-resolution
filter branch per pixel. `learnedEvery` 2 runs the network every other
frame and reuses its choices in between: a frame without it costs about
15 ms, so about 18 on average, and in the gallery error goes 3.78 → 4.01
and flicker 3.32 → 3.23 — still ahead of `Temporal` on both. Reusing them
for longer does not hold: never rerunning it flickers at 7.38.
It runs where compute does — native and WebGPU — up to 1920×1080 at sizes
divisible by 4, in 115 MiB of scratch; WebGL2, the Metal backend and larger
frames get `Temporal`.

What was tried, each judged in the gallery against `Temporal`:

| change | result |
|---|---|
| tiled convolutions through workgroup memory, two pixels a thread | network 118 → 6.8 ms, same output |
| more varied training scenes (creeping and still cameras, fine mipmapped texture) | error 4.49 → 4.00, flicker 4.97 → 3.89 |
| a full-resolution filter branch | error 4.05 → 3.53 |
| a heavier flicker term (1.0) | flicker 3.88 → 3.36, error up |
| objects sliding in front of the scene in the training data | the moving-box test passes (0.206 → 0.167); error 4.10 → 3.78 |
| training through four frames of the network's own history | worse at equal compute |
| half the channels; features at quarter resolution | lost too much quality |
| 16-bit floats in the convolutions | 7% slower on the M4 Pro |

How it was made, and how to make it again:

1. **Data**: `cargo run --release --example aa_dataset` (with `SEQS=4`)
   renders sequences of jittered one-sample frames with their depth, the
   renderer's own motion and a 4× SSAA + 4× MSAA + 16-sample reference:
   orbiting, creeping and still cameras, and in a third of them an object
   sliding across in front. It is split by source — procedural scenes and
   loaders.gl's glTF models to train, luma.gl's and gallery-like scenes to
   choose checkpoints, OCCT's STL parts to report — and refuses to run
   unless the jitter's direction checks out against depth and warping along
   the motion rebuilds both a moving camera's frame and a sliding object.
2. **Training**: `rlx-taa train --lite --dilate --full-kernel --flicker 1.0`
   (rlx-models) steps each sequence frame by frame, the network's own output
   becoming the next frame's history, against the reference and a flicker
   term.
3. **Export**: `scripts/export-learned-taa.sh best.weights` turns the
   network into WGSL with `rlx-shader` (rlx), reading the frame size from a
   uniform, and writes the filter branch's weights beside it. The per-pixel
   resolve is one fragment shader here, transcribed from
   `rlx_taa::compose_full_kernel`, which a test holds to the trained network;
   the gallery's scores for an export match the trainer's own export of the
   same weights exactly.

### Frozen scenes

`set_frozen(true)` (on `HeadlessRenderer`, `Renderer` and `Window`)
promises the scene will not change until it is set back: each frame then
draws from a recording of the first, with only the camera's matrices new —
the per-object work and the encoding of every draw skipped. The recording is
made with frustum culling off, so any camera can use it. Orbiting a static
grid at 1920×1080 with 4× MSAA (`examples/frozen_orbit.rs`, ms a frame):

| Meshes | full | frozen | `Temporal` full | `Temporal` frozen |
|---:|---:|---:|---:|---:|
| 5,000 (M4 Pro) | 12.9 | 4.9 | 83.4 | 18.7 |
| 20,000 (M4 Pro) | 64.2 | 25.1 | 410.6 | 46.7 |
| 5,000 (Radeon 780M) | 14.3 | 4.3 | 82.3 | 22.5 |
| 20,000 (Radeon 780M) | 74.4 | 15.8 | 324.8 | 41.8 |

Frozen, the temporal levels also take their motion from depth
(`staticScene` on `TemporalAaPass` and `TemporalUpscalePass`) instead of
drawing the scene a second time for a velocity prepass — exact when only the
camera moves, and no worse than the prepass against a supersampled reference
(`tests/frozen_scene.rs`). Frames the recording cannot stand for — glass,
blended transparency, transmission, custom shaders, viewports, temporal AA
in the renderer, shadows fitted to the view — draw in full as before.
Breaking the promise draws the scene as it was; set it again after a change.

### Live windows and the browser

`Window::set_antialias(Antialias)` and, in the browser,
`renderer.antialiasLevel = 'off' | 'fast' | 'high'` (wasm `setAntialias`)
take the one setting for a live frame. A window or canvas draws straight to
its surface, so there is no supersampling or still-frame averaging: `Fast`
is 4× MSAA, `High` and above 4× MSAA with the renderer's temporal AA. The
native Metal backend has no temporal pass and takes the MSAA alone.
`tests/web_antialias` checks the canvas in Chrome on WebGL2 and WebGPU.

### Accumulation replays its first sample

`render_accumulated` records the first sample's main pass into a
`wgpu::RenderBundle` and, for every later sample, rewrites only the jittered
camera matrices and executes the bundle — skipping the scene walk, the draw
list, the per-mesh uploads and the encoding of every draw, which is nearly
all of a large scene's frame. Same machine, same run, 8 samples:

| Technique      | 5k, full | 5k, replay | 20k, full | 20k, replay |
|----------------|---------:|-----------:|----------:|------------:|
| accum8         |    191.2 |       93.4 |     660.7 |       253.1 |
| msaa4+accum8   |    154.1 |      102.0 |     578.7 |       243.1 |
| `Best`         |    242.2 |      271.7 |     597.3 |       392.7 |

`Best` gains least because its samples are bound by pixels — 2× supersampled
and multisampled, each resolved and averaged — rather than by objects.

Only frames whose main pass is their one camera-dependent pass replay —
blended transparency included, since under jitter its back-to-front order
cannot change, so its pass is recorded too: no `Oit` or `Refract` glass,
transmission, custom shaders, viewports or scissors, or temporal AA. Anything else draws every sample in full, as
before. The picture is the same either way (`tests/accumulation_replay.rs`
compares the two across both camera types, MSAA and supersampling, and
checks that glass falls back); `set_accumulation_replay(false)` turns it
off, and `AA_REPLAY=0` does the same for the benchmark.

What it says:

- Every single-draw technique costs about the same on a big scene, so pick
  by quality: 4× MSAA at 3× supersampling is the best single draw on edges
  and thin geometry, which is why `High` takes it where memory allows. On a
  small, pixel-bound scene it costs 1.3–2× the 2× version.
- FXAA and SMAA are for when nothing else is possible. Each is worse than
  plain supersampling on every scene, and FXAA on top of a resolved frame
  blurs edges that were already right (msaa4+ssaa2: 0.06 → 0.79 with FXAA). SMAA
  mostly leaves resolved edges alone, but smears sub-pixel wires.
- Only accumulation settles shading aliasing past what supersampling
  reaches — `Best` is 3.5× closer than `High` on the checks — and it is the
  one route that costs a frame per sample. Use it for stills of small and
  medium scenes. `Best` stays at 2× supersampling: its eight samples are
  pixel-bound, and 3× would cost 2.25× as much for each.

The individual controls are still there — `supersample`, `set_msaa`,
`render_accumulated` — and `antialias` only sets the first two, so a later
`.supersample(n)` overrides the level's. MSAA falls back to FXAA where a
backend cannot multisample a pass (`tests/glass_antialiasing.rs`). `post_aa`
is skipped, with a note on stderr, when bloom, SSAO, depth of field, film
or shutter is set, since that readback resolves the frame itself.

## Pipeline initialization

Applications that own their wgpu device can choose when the main renderer's
pipelines are compiled. `Renderer::new` creates the initial pipeline catalogue
eagerly. `Renderer::new_lazy` retains those descriptors and creates each pipeline
on first use, sharing the result across cloned handles and subsequent draws:

```rust
let mut renderer = threers::Renderer::new_lazy(
    device.clone(), queue.clone(), color_format, width, height,
);
```

Both constructors create the shader modules, layouts, default textures and
other renderer resources. Lazy initialization preserves the rendering paths,
material state and sample counts; it does not disable wgpu validation. Initial
pipeline validation errors and driver compilation can occur on the first draw
instead of during construction. Runtime custom-shader creation still validates
its pipeline immediately.

For interactive applications, render representative scenes and wait for their
GPU submissions to complete on the render worker before marking the viewport
ready. Warm the material types, target formats and sample counts the application
uses. A later draw can still need a different pipeline, so measure constructor
plus completed first-use frames rather than constructor time alone.

`HeadlessRenderer::builder()` continues to use eager initialization. The lazy
entry point is an explicit choice on `Renderer`, and does not change existing
callers.

The GPU regression tests compare eager and lazy pixels, exercise material-state
variants, and check mixed color-target blending and pipeline cache identity:

```bash
cargo test --test lazy_initialization -- --nocapture
cargo test --lib renderer::pipeline_state::tests
```

To build the deferred pipelines before the first frame — on worker threads, a
few per idle frame, or by drawing a representative scene — and to keep the
compiled pipelines between runs, see [Embedding in a desktop app](embedding.md).

## Video export

Video export is the [`threers-video`](../crates/threers-video) crate, on top of `threers`.

```bash
cargo run --release -p threers-video --example headless_video   # H.264 demo
```

Per-format examples (optional `--out PATH`):

| Example | Run with | Output |
|---------|----------|--------|
| `export_h264` | `-p threers-video` | `.mp4` (native H.264) |
| `export_hevc` | `-p threers-video` | `.mp4` (native HEVC) |
| `export_hevc_vt` | `-p threers-video` | `.mp4` (hardware HEVC where there is one) |
| `export_vp9` | `-p threers-video` | `.webm` opaque |
| `export_vp9_alpha` | `-p threers-video` | `.webm` + alpha |
| `export_gif` | `-p threers-video` | `.gif` |
| `export_apng` | `-p threers-video` | animated PNG |
| `export_webm_native` | `--features native-codec` | `.webm` pure-Rust VP9, from `threers` alone |

```bash
cargo run --release -p threers-video --example export_gif
cargo run --release -p threers-video --example export_vp9 -- --out /tmp/cube.webm
```

```rust
// Cargo.toml: threers = "0.1.8", threers-video = "0.1.8"
use threers::HeadlessRenderer;
use threers_video::{export_video, VideoCodec, VideoOptions};

let mut hr = HeadlessRenderer::builder().size(1280, 720).build().unwrap();
let opts = VideoOptions::new("out.mp4").fps(30).codec(VideoCodec::H264);
// export_video(w, h, frame_count, &opts, |i| { /* advance scene */; hr.render_to_rgba(...) })
```

GIF / APNG:

```rust
// threers-video, as above
let opts = VideoOptions::new("out.gif")
    .fps(12)
    .codec(VideoCodec::Gif)
    .transparent(true)
    .gif_colors(128);
```

Browser-friendly bytes API (also used from wasm):

```rust
// features = ["native-codec"]
use threers::{encode_animation_rgba, AnimationEncodeOptions, BrowserCodec};
let bytes = encode_animation_rgba(
    &AnimationEncodeOptions {
        width: 320, height: 240, fps: 15,
        codec: BrowserCodec::Webm,
        transparent: false,
        gif_colors: 256,
    },
    frames, // Vec<Vec<u8>> of RGBA
).unwrap();
```

## Choosing the GPU, and NVIDIA on Linux

On a machine with several adapters, `THREERS_GPU=nvidia` (or `cuda`), `amd`
(or `rocm`) picks that vendor's; the renderer logs the one it got
(`gpu  NVIDIA GeForce RTX 3080 Ti Laptop GPU (Vulkan, DiscreteGpu)`). NVIDIA
cards are driven through Vulkan; there is no CUDA code path.

The native suite passes on an RTX 3080 Ti (Linux, driver 595.99.02) with one
condition: run GPU tests one at a time.

```bash
THREERS_GPU=nvidia RUST_TEST_THREADS=1 cargo test --release --features raytrace
```

Run in parallel, a test binary whose tests each create a renderer hangs now
and then — 7 runs in 30 for the 13-test `quad_view`, none in 30 serially, both
with the GPU otherwise fully loaded. A finished test thread spins in the
driver's thread-exit cleanup while the others wait on a lock inside it.
Sharing one `wgpu::Instance` across the renderers did not help. It takes
several devices on several threads at once, which an application rarely has.

Tests that compare exact bytes or depth ties with Apple's GPU allow for what
NVIDIA does differently and legitimately: a value exactly halfway between two
8-bit levels rounds the other way (alpha 0.5 is 127 rather than 128), and
which of two surfaces a depth tie keeps changes once the driver has
recompiled the shaders in the background.
