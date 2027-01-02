# threers

A drop-in **three.js replacement** for Rust and the browser, on
[wgpu](https://github.com/gfx-rs/wgpu). One Rust core runs natively, headless,
and as WebAssembly on WebGPU or WebGL2. A JavaScript shim exposes the `THREE.*`
API, so existing three.js code runs with an import change.

[![crates.io](https://img.shields.io/crates/v/threers.svg)](https://crates.io/crates/threers)
[![docs.rs](https://docs.rs/threers/badge.svg)](https://docs.rs/threers)
[![demos](https://img.shields.io/badge/demos-live-2ea44f)](https://threers.dev/examples/)
· **0.1.8** · [Changelog](CHANGELOG.md) · MIT AND Apache-2.0

**[Live demos](https://threers.dev/examples/)** ·
[Quick start](#quick-start) ·
[What's in it](#whats-in-it) ·
[Anti-aliasing](#anti-aliasing) ·
[Crates and features](#crates-and-features) ·
[Examples](#examples) ·
[Documentation](#documentation)

<a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/dart_frog.jpg" width="820" alt="A red poison dart frog with blue legs on a mossy branch among out-of-focus leaves, path traced"></a>
<br><sub>A poison dart frog from generated assets only: path traced with subsurface skin and a shallow depth of field, then graded with the frog keyed out by its Cryptomatte ID (<code>dart_frog</code>).</sub>

## Quick start

### Rust

`cargo add threers`, then render a frame to a PNG with no window:

```rust
use threers::prelude::*;

fn main() {
    let mut scene = Scene::new();
    scene.add(Object3D::mesh(Mesh::new(
        BoxGeometry::new(1.0, 1.0, 1.0),
        Material::Standard(StandardMaterial::new(Color::from_hex(0xff8844))),
    )));
    let mut sun = DirectionalLight::new(Color::WHITE, 3.0);
    sun.direction = Vector3::new(-1.0, -2.0, -1.5).normalize();
    scene.add_light(sun);
    scene.add_light(AmbientLight::new(Color::WHITE, 0.4));

    let mut camera = PerspectiveCamera::new(50.0, 16.0 / 9.0, 0.1, 100.0);
    camera.position = Vector3::new(3.0, 2.0, 4.0);
    camera.look_at(Vector3::ZERO);

    let mut renderer = HeadlessRenderer::builder().size(1280, 720).build().unwrap();
    renderer.set_msaa(4); // antialiasing: off by default, as in three.js
    let rgba = renderer.render_to_rgba(&mut scene, &camera);
    std::fs::write("cube.png", threers::encode_png(1280, 720, &rgba)).unwrap();
}
```

### Browser

`npm i @threers/threers`, and keep writing three.js:

```js
import THREE, { initThreers } from '@threers/threers';

await initThreers();
const renderer = await THREE.WebGLRenderer.create(canvas, { antialias: true });
const scene = new THREE.Scene();
scene.add(new THREE.Mesh(
  new THREE.BoxGeometry(1, 1, 1),
  new THREE.MeshStandardMaterial({ color: 0xff8844 }),
));
scene.add(new THREE.DirectionalLight(0xffffff, 3));
scene.add(new THREE.AmbientLight(0xffffff, 0.4));
const camera = new THREE.PerspectiveCamera(50, 16 / 9, 0.1, 100);
camera.position.set(3, 2, 4);
camera.lookAt(0, 0, 0);
renderer.render(scene, camera);
```

The shader does its own tone mapping and output encoding, because Chrome's
WebGPU canvas is `bgra8unorm` rather than sRGB. Use the canvas's preferred
format and leave colour to threers ([Web](docs/web.md)).

### Python and Node

See [docs/bindings.md](docs/bindings.md).

## What's in it

The core is always on: scene graph, geometry, PBR materials, lights and
shadows, custom WGSL, post-processing, controls, animation, and loaders for
glTF, OBJ, STL, PLY, FBX, Collada, HDR and EXR. Everything below is a
self-contained subsystem; a Cargo feature it needs is in brackets.

### Rendering

| | |
|---|---|
| [Materials](docs/materials.md) | Clearcoat, transmission, dispersion, anisotropy, sheen, iridescence; HDR pipeline, IBL, area lights; [bounced light](docs/materials.md#bounced-light) from path-traced probes |
| [Path tracing](docs/path-tracing.md) (`raytrace`) | Global illumination, refraction, depth of field, smoke, fire and clouds (OpenVDB), on CPU and GPU, with denoising |
| [Fur and hair](docs/materials.md#fur) | Shell fur and strand hair on static or skinned meshes: wind, drag, inertia, shadows, MSAA per strand. `THREE.Fur`, `THREE.Hair` |
| [Gaussian splats](docs/splats.md) (`splats`) | Millions of splats drawn with the scene on WebGPU, WebGL2 and Metal; PLY, compressed PLY, `.spz`, SOG, `.splat`; groups, streaming level of detail, a budget, edits, picking, depth and shadows; checked against the reference rasteriser. `scene.addSplats` |
| [Planets](docs/planets.md) (`planet`) | Atmospheres, starfields, Earth from NASA imagery |
| [Interactive effects](docs/fx.md) | Glossy liquids that react to the pointer on buttons and any shape (`Venom`, `Gloss`) |
| [Time smear](docs/time-smear.md) | Echoes in time over a rendered or decoded clip, streamed into the video exporters, on wgpu or Metal. `THREE.TimeSmear` |
| [Anti-aliasing](#anti-aliasing) | One call picks a level from 26 measured methods |

### Simulation

| | |
|---|---|
| [Particles, snow and sand](docs/particles.md) | Emitters with drag, turbulence and buoyancy; snow and sand that pile up, drift and form dunes; black-body fire and smoke; GPU weather. `THREE.Particles`, `THREE.SandBed`, `THREE.DesertSky` |
| [Soft bodies](docs/softbody.md) | Gummy creatures that tear and grow back: XPBD on tetrahedral lattices from SDF shapes, on the CPU or as WebGPU compute. `THREE.SoftBody` |
| [Cloth](docs/cloth.md) | Woven and knitted fabric from measured properties: stiff along the yarns and soft on the bias, Peirce-calibrated bending, wind, friction, self-collision and tearing. Ten presets, chiffon to leather. `WebCloth` |
| [Fluid](docs/fluid.md) (`fluid`, `metal-fluid`) | 2D and 3D fluids as render passes, so they run on WebGL2 too, and on Metal alone |
| [Physics](docs/physics.md) | Rigid bodies in `threers-physics` |
| [Pool](docs/pool.md) | Eight-ball with ball physics from Dr. Dave's technical proofs: squirt, throw, spin transfer, draw off the cushion, checked against the proofs' numbers; in a window or the browser, by mouse or touch |
| [Finite and boundary elements](docs/fem.md) | `threers-fem`: tetrahedral meshing; stress, natural frequencies and heat by FEM; capacitance and acoustics by BEM; from Rust, the browser, Python and Node |

### Geometry and CAD

| | |
|---|---|
| [Geometry nodes](docs/geometry_nodes.md) | Blender-style procedural geometry, about 215 nodes: fields, texture graphs, SDF modelling, erosion, MoGraph, fracturing, volumes, curves, text, UV unwrapping, simulation zones; node trees as JSON, also from JavaScript |
| [SDF](docs/sdf.md) | Exact 2D/3D signed distance fields with smooth operators, ray marching and meshing, the same in WGSL |
| [Mesh BVH and CSG](docs/mesh-bvh-csg.md) (`mesh-bvh`, `bvh-csg`) | Accelerated raycasts, and booleans with three-bvh-csg parity |
| [OpenSCAD](docs/openscad.md) (`openscad`) | `.scad` front end, `Solid` DSL, watertight exact-CSG kernel |
| [Parts by dimension](docs/cad.md) (`brep-kernel`, `three-dm`, `iges`, `sat`, `dwg`) | Constrained sketches, exact solids with a feature history, assemblies held by mates, dimensioned drawing sheets, screw threads, clash checks, surface checks, sheet metal, flat patterns, frames, moulds, milling paths, nesting, versions with branches and merges, snapping, dimensions and sections, Rhino `.3dm`, IGES, SAT and DWG import, SAT and DWG export; solids and their files in Python, Node and the browser too |
| [NURBS, B-rep, STEP](docs/brep-nurbs-plan.md) (`nurbs`, `brep`, `step`) | Exact curved surfaces, sewn into solids, analytic booleans, ISO 10303-21 |
| [Lattices](docs/lattices.md) · [Kirigami](docs/kirigami.md) | 44 lattice generators (TPMS, struts, textiles, infill, foams, grown grains) with physical properties and print checks; foldable sheets |

### Data, media and interchange

| | |
|---|---|
| [Colour](docs/colors.md) | OkLCh, CIELAB, HSV and more, every CSS Color 4 string, ColorBrewer and Tableau schemes, d3-style scales |
| [Marks](docs/marks.md) | Map data layers from points to heatmaps and tiles; `f64` precision, GPU filtering and picking, `MapView` and globe controls |
| [RLX](docs/rlx.md) (`rlx`, `rlx-geo`) | Tensors and learned grading |
| [USD](docs/usd.md) (`usd`) · [glTF](docs/gltf.md) · [Draco](docs/draco.md) · [KTX2](docs/ktx2.md) · [Alembic](docs/alembic.md) | Interchange, read and written where the format allows |
| [Video](docs/codecs.md) ([`threers-video`](crates/threers-video); `native-codec`, `native-decode`, `gif`, `nvidia`, `vaapi`) | [Video on meshes](docs/codecs.md#video-on-a-mesh) up to 8K with sound. Pure-Rust GIF, APNG, WebM, H.264 and HEVC encoders; H.264/HEVC/VP9/AV1 and AAC/MP3/Opus/Vorbis/FLAC decoders ([`threers-codec`](crates/threers-codec)); VideoToolbox, NVENC/NVDEC and VAAPI |
| [Captions](docs/captions.md) · [SVG](docs/svg.md) | SRT/WebVTT; vector output |

### Platforms and apps

| | |
|---|---|
| [Web](docs/web.md) · [WebGL2](docs/webgl.md) (`webgl`) | WebAssembly on WebGPU, or WebGL2 where WebGPU is missing |
| [Headless](docs/headless-render.md) | Offscreen rendering to RGBA with no window or display; choosing the GPU |
| [Windows](docs/windows.md) (`sketch`) | Windows, input and the event loop on macOS, iOS, visionOS, Windows, Linux and Android; a threers view in a SwiftUI app. [From winit](docs/from-winit.md): what changed and how to move |
| [Desktop apps](docs/desktop-apps.md) (`sketch`) | Sidebars, toolbars, dialogs, menus, the Dock and the taskbar, notifications and screen readers from Rust, on macOS, Windows and Linux, and a program that installs itself as an app |
| [Embedding](docs/embedding.md) | Viewports on an app's own windows (Tauri, Wry, tao, winit, raw handles); pipelines warmed on worker threads and cached between runs |
| [Deploying](docs/deploying.md) | A static site for Vercel, GitHub Pages, Netlify or Cloudflare |
| [Metal and visionOS](docs/apple-platforms.md) (`metal`, `visionos`) | A second renderer on Metal, and the CompositorServices loop |
| [Android](docs/android.md) (`android`) | Window, game layer, touch and scripts through NativeActivity; [`threers-android-demo`](crates/threers-android-demo) as a template. Compile-checked, not yet run on a device |
| [XR](docs/xr.md) (`xr`, `xr-visionos`) | Any scene per eye, UI panels, controllers, hands and look-and-pinch, on WebXR and Apple Vision Pro |
| [Games](docs/ecs.md) · [tutorial](docs/ecs-tutorial.md) | `threers-ecs`: entities, components and parallel systems over the scene graph; input, sound, physics, cars, rewind and replays |

## Anti-aliasing

One call picks a level: `HeadlessRenderer::builder().antialias(Antialias::High)`,
then `render_antialiased` each frame.

- **`Fast`** (MSAA 4×) fixes geometry edges at almost no cost; add CMAA2
  (`post_aa(PostAa::Cmaa2)`) to take a further 38% off the error.
- **`High`** (SSAA 3× + MSAA 4×) is the best single frame; **`Best`** adds 16
  jittered samples for stills.
- **Fine texture needs shading samples:** MSAA does nothing for it;
  `sample_shading(true)` takes the texture error from 7.53 to 2.69 in one draw.
- **Temporal methods are judged on motion:** three.js's TAA is excellent on a
  still view and the worst here once things move. Temporal AA, SMAA T2x and the
  upscalers follow motion.

Underneath are 26 methods: post filters, MSAA 4× and 8× with optional
per-sample shading, supersampling, accumulation, three.js's SSAA and TAA
passes, temporal AA, SMAA T2x, an experimental learned temporal resolve,
temporal upscaling, and MetalFX on Apple. [`examples/aa_gallery.rs`](examples/aa_gallery.rs)
renders one scene with each and opens a page to compare them:

```sh
cargo run --release --example aa_gallery --features metalfx
```

<details>
<summary><b>All 26 methods: cost, error and flicker</b></summary>

2026-12-11, Apple M4 Pro, with a Radeon 780M (Vulkan) beside it. **Cost** is
the median ms a frame of 7, readback taken out, on 2,000 shadow-casting boxes;
† marks a method timed while other work had the GPU (34–97% busy), whose cost
reads high. **Error** is the mean absolute difference from a reference (SSAA
4× + MSAA 4× + 64 jittered samples) in 8-bit steps, averaged over four 256×256
scenes: a tilted box (edges), a receding mipmapped checker (texture), sub-pixel
wires (thin), and a box sliding across the frame (moving). **Flicker** is how
far each frame-to-frame change departs from the reference's while the camera
creeps a quarter pixel a frame. Lower is better everywhere. In **bold**: the
methods nothing else beats on both speed and error.

| Method | Kind | ms 1080p M4 Pro | ms 4K M4 Pro | ms 1080p 780M | Error | Flicker | Edges | Texture | Thin | Moving |
|---|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|
| Method | Kind | ms 1080p M4 Pro | ms 4K M4 Pro | ms 1080p 780M | Error | Flicker | Edges | Texture | Thin | Moving |
|---|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|
| **MetalFX spatial ½** | upscaling | 8.5† | 8.6† | — | 5.99 | 7.77 | 0.94 | 2.34 | 20.08 | 0.60 |
| **MetalFX temporal ½** | upscaling | 9.5 | 11.0 | — | 5.20 | 3.81 | 0.69 | 2.23 | 17.13 | 0.75 |
| Off | none | 9.6 | 10.6 | 8.0 | 7.40 | 7.34 | 0.97 | 7.56 | 20.46 | 0.60 |
| **MSAA 4×** | MSAA | 10.6 | 10.4 | 8.9 | 4.69 | 6.93 | 0.44 | 7.53 | 10.52 | 0.27 |
| **MSAA 4× + CMAA2** | MSAA | 11.3 | 12.5 | 10.6 | 2.92 | 6.65 | 0.21 | 5.71 | 5.63 | 0.13 |
| **SSAA 2×** | supersampling | 11.4 | 16.7 | 16.9 | 1.41 | 3.19 | 0.11 | 1.00 | 4.47 | 0.07 |
| MSAA 8× | MSAA | 11.8 | 12.9 | 9.5 | 4.69 | 6.93 | 0.44 | 7.53 | 10.52 | 0.27 |
| CMAA2 | post filter | 11.8† | 13.9† | 9.2 | 5.88 | 7.14 | 0.30 | 5.72 | 17.31 | 0.19 |
| **High** | supersampling | 12.3 | 16.9 | 28.2 | 0.41 | 1.62 | 0.04 | 0.68 | 0.90 | 0.02 |
| FXAA | post filter | 12.5 | 21.6 | 11.2 | 5.36 | 6.02 | 0.74 | 4.90 | 15.33 | 0.46 |
| MSAA 4× per-sample shading | MSAA | 14.2 | 20.6 | 15.6 | 3.48 | 5.10 | 0.44 | 2.69 | 10.52 | 0.27 |
| SSAA 3× | supersampling | 15.6 | 30.8 | 26.3 | 0.75 | 1.76 | 0.07 | 0.72 | 2.16 | 0.04 |
| SMAA | post filter | 17.1 | 48.8 | 16.7 | 6.63 | 10.85 | 0.64 | 6.26 | 19.23 | 0.40 |
| MSAA 4× + SMAA | MSAA | 18.2 | 48.9 | 17.9 | 4.14 | 10.53 | 0.40 | 6.24 | 9.66 | 0.24 |
| three.js TAA | three.js pass | 20.2 | 70.1 | 16.6 | 11.70 | 3.50 | 0.34 | 2.28 | 7.00 | 37.19 |
| Accumulate 8 | accumulation | 23.2 | 30.4 | 28.6 | 2.82 | 4.02 | 0.35 | 2.73 | 7.97 | 0.22 |
| High + SMAA | supersampling | 24.3 | 59.2 | 29.7 | 0.81 | 4.47 | 0.04 | 0.82 | 2.37 | 0.02 |
| MSAA 4× + accumulate 8 | accumulation | 24.5 | 35.2 | 30.9 | 1.46 | 3.56 | 0.10 | 2.68 | 3.01 | 0.06 |
| Best, Blackman-Harris | accumulation | 34.4 | 92.9 | 53.9 | 0.76 | 1.25 | 0.14 | 0.67 | 2.13 | 0.09 |
| Temporal upscale ½ | upscaling | 35.6† | 62.5† | 34.5 | 5.18 | 4.56 | 0.37 | 1.86 | 17.79 | 0.71 |
| Temporal | temporal | 36.0 | 63.4 | 33.7 | 4.31 | 3.67 | 0.53 | 2.24 | 14.16 | 0.31 |
| Best | accumulation | 36.1 | 96.9 | 53.9 | 0.53 | 1.09 | 0.09 | 0.55 | 1.40 | 0.06 |
| three.js SSAA level 2 | three.js pass | 37.4 | 88.5 | 25.5 | 3.48 | 5.12 | 0.43 | 2.69 | 10.52 | 0.27 |
| Learned temporal | temporal | 39.2† | 55.5†‡ | 60.0 | 3.78 | 3.32 | 0.43 | 1.83 | 12.49 | 0.37 |
| SMAA T2x | temporal | 46.8† | 98.1† | 40.3 | 5.01 | 10.11 | 0.49 | 4.20 | 15.02 | 0.35 |
| three.js SSAA level 4 | three.js pass | 133.0 | 283.7 | 75.5 | 2.33 | 2.98 | 0.30 | 2.06 | 6.76 | 0.19 |

- Per-sample shading on the unmipmapped worst case takes the texture error
  from 21.4 to 6.3. three.js's TAA scores 37.2 on the moving box; Temporal AA,
  SMAA T2x and the upscalers 0.2–0.8.
- **The learned resolve is experimental:** a trained network steering
  `Temporal`'s resolve per pixel has 12% less error and 10% less flicker in
  the gallery, and 7% and 12% less on held-out CAD parts, but costs 11–26 ms
  a frame more at 1080p (‡ above 1920×1080 it is `Temporal`); see
  [headless rendering](docs/headless-render.md), "Learned temporal".
- MSAA 8× runs as 4× on the M4 Pro (wgpu's Metal backend has no 8 samples for
  this format); on the 780M it takes the error from 4.58 to 3.91.

</details>

## Crates and features

The core builds on its own. With `default-features = false` you get math, the
scene graph, geometry, materials and loaders, with no GPU stack; `render` adds
the renderer. Bundles turn on related features together: `cad`, `media`, `gi`,
`apple`, `full` (native) and `wasm-full` (browser). The full table is in the
[crate docs](https://docs.rs/threers), the long form in
[docs/features.md](docs/features.md).

| Layer | Crates that stand alone |
|---|---|
| Underneath | [`threers-math`](crates/threers-math), [`threers-captions`](crates/threers-captions), [`threers-audio`](crates/threers-audio), [`threers-codec`](crates/threers-codec), [`threers-splat-sort`](crates/threers-splat-sort), [`threers-ui`](crates/threers-ui) |
| On top | [`threers-video`](crates/threers-video), `threers-physics`, `threers-animation`, `threers-ecs`, `threers-fem` |
| Beside `threers-ui` | [`threers-swipe`](crates/threers-swipe): gesture typing for the on-screen keyboard (the `swipe` feature), trained on FUTO's MIT swipe corpus, English weights included |

## Examples

### In the browser

Every demo runs live on **[threers.dev](https://threers.dev/)**, built from `main`.

| Demo | What it shows |
|---|---|
| [Gummy creatures](https://threers.dev/web/examples/jelly.html) | Creatures you can pull apart that grow back: `THREE.SDF` fields meshed in wasm on an XPBD soft body (`THREE.SoftBody`), drawn as refracting gel |
| [Fur](https://threers.dev/web/examples/fur.html) | `THREE.Fur` and `THREE.Hair` |
| [Particles](https://threers.dev/web/examples/particles.html) · [Dunes](https://threers.dev/web/examples/dunes.html) | `THREE.Particles`, `THREE.SandBed`, `THREE.DesertSky` |
| [Time smear](https://threers.dev/web/examples/time-smear.html) | `THREE.TimeSmear` |
| [Gaussian splats](https://threers.dev/web/splats.html) | A splat viewer for PLY, compressed PLY, `.spz` and `.splat` |
| [Finite elements](https://threers.dev/web/fem/) | `threers-fem` in the browser |
| [Gesture typing](https://threers.dev/web/swipe-demo/) | Draw words across the on-screen keyboard ([`threers-swipe`](crates/threers-swipe)) |
| [Pool](https://threers.dev/web/pool/) | Eight-ball with english, follow and draw, by mouse or touch, on WebGPU or WebGL2 ([physics](docs/pool.md)) |
| [Whiteboard](https://threers.dev/web/whiteboard/) | Hand-drawn shapes, arrows and labels on a 2D canvas, no WebGPU needed; PNG, SVG and PDF exports that open again |

The [gallery](https://threers.dev/examples/) has many more: materials,
controls, OpenSCAD, geometry nodes, ocean, fluid, WebXR and the three.js parity
tests. To build the site locally: `web/build-site.sh`.

| | | | |
|---|---|---|---|
| <a href="https://threers.dev/web/examples/jelly.html?creature=jellyfish"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/gummy_jellyfish.jpg" width="180" alt="gummy jellyfish"></a> | <a href="https://threers.dev/web/examples/jelly.html?creature=octopus"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/gummy_octopus.jpg" width="180" alt="gummy octopus"></a> | <a href="https://threers.dev/web/examples/jelly.html?creature=gecko"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/gummy_gecko.jpg" width="180" alt="gummy gecko"></a> | <a href="https://threers.dev/web/examples/jelly.html?creature=bear"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/gummy_bear.jpg" width="180" alt="gummy bear"></a> |

### Native

101 examples render a picture, all headless, so they run the same on a laptop
and in CI. Each is listed in [docs/examples.md](docs/examples.md) with the
command that makes it; click a picture to get there.

<table>
<tr><th colspan="6" align="left">Path tracing</th></tr>
<tr>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/dart_frog.jpg" width="112" alt="dart_frog"></a><br><sub><code>dart_frog</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/product_shot.jpg" width="112" alt="product_shot"></a><br><sub><code>product_shot</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/raspberry.jpg" width="112" alt="raspberry"></a><br><sub><code>raspberry</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/jade_render.jpg" width="112" alt="jade_render"></a><br><sub><code>jade_render</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/path_trace.jpg" width="112" alt="path_trace"></a><br><sub><code>path_trace</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/path_trace_gpu.jpg" width="112" alt="path_trace_gpu"></a><br><sub><code>path_trace_gpu</code></sub></td>
</tr>
<tr>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/viewport_path_trace.jpg" width="112" alt="viewport_path_trace"></a><br><sub><code>viewport_</code><br><code>path_trace</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/progressive_denoise.jpg" width="112" alt="progressive_denoise"></a><br><sub><code>progressive_</code><br><code>denoise</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/denoise_compare.jpg" width="112" alt="denoise_compare"></a><br><sub><code>denoise_compare</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/denoise_ab.jpg" width="112" alt="denoise_ab"></a><br><sub><code>denoise_ab</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/hdri_lighting.jpg" width="112" alt="hdri_lighting"></a><br><sub><code>hdri_lighting</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/glass_modes.jpg" width="112" alt="glass_modes"></a><br><sub><code>glass_modes</code></sub></td>
</tr>
<tr><th colspan="6" align="left">Materials, lighting and post-processing</th></tr>
<tr>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/material_chart.jpg" width="112" alt="material_chart"></a><br><sub><code>material_chart</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/neon_logo.jpg" width="112" alt="neon_logo"></a><br><sub><code>neon_logo</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/spacecraft_render.jpg" width="112" alt="spacecraft_render"></a><br><sub><code>spacecraft_</code><br><code>render</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/retrofuturism.jpg" width="112" alt="retrofuturism"></a><br><sub><code>retrofuturism</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/shadow_types.jpg" width="112" alt="shadow_types"></a><br><sub><code>shadow_types</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/god_rays.jpg" width="112" alt="god_rays"></a><br><sub><code>god_rays</code></sub></td>
</tr>
<tr>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/postfx_chain.jpg" width="112" alt="postfx_chain"></a><br><sub><code>postfx_chain</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/camera_effects.jpg" width="112" alt="camera_effects"></a><br><sub><code>camera_effects</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/lighting_and_style.jpg" width="112" alt="lighting_and_style"></a><br><sub><code>lighting_</code><br><code>and_style</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/lens_and_looks.jpg" width="112" alt="lens_and_looks"></a><br><sub><code>lens_and_looks</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/looks_and_weather.jpg" width="112" alt="looks_and_weather"></a><br><sub><code>looks_and_</code><br><code>weather</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/skinned_animation.jpg" width="112" alt="skinned_animation"></a><br><sub><code>skinned_</code><br><code>animation</code></sub></td>
</tr>
<tr><th colspan="6" align="left">Renderers and views</th></tr>
<tr>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/backend_parity.jpg" width="112" alt="backend_parity"></a><br><sub><code>backend_parity</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/metal_headless.jpg" width="112" alt="metal_headless"></a><br><sub><code>metal_headless</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/metal_stereo.jpg" width="112" alt="metal_stereo"></a><br><sub><code>metal_stereo</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/quad_view.jpg" width="112" alt="quad_view"></a><br><sub><code>quad_view</code></sub></td>
</tr>
<tr><th colspan="6" align="left">Fur, particles and simulation</th></tr>
<tr>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/fur.jpg" width="112" alt="fur"></a><br><sub><code>fur</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/fur_closeup.jpg" width="112" alt="fur_closeup"></a><br><sub><code>fur_closeup</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/fur_motion.jpg" width="112" alt="fur_motion"></a><br><sub><code>fur_motion</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/fur_stroke.jpg" width="112" alt="fur_stroke"></a><br><sub><code>fur_stroke</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/hair.jpg" width="112" alt="hair"></a><br><sub><code>hair</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/particles.jpg" width="112" alt="particles"></a><br><sub><code>particles</code></sub></td>
</tr>
<tr>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/campfire.jpg" width="112" alt="campfire"></a><br><sub><code>campfire</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/snow.jpg" width="112" alt="snow"></a><br><sub><code>snow</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/sand.jpg" width="112" alt="sand"></a><br><sub><code>sand</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/dunes.jpg" width="112" alt="dunes"></a><br><sub><code>dunes</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/ocean_water.jpg" width="112" alt="ocean_water"></a><br><sub><code>ocean_water</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/fluid_render.jpg" width="112" alt="fluid_render"></a><br><sub><code>fluid_render</code></sub></td>
</tr>
<tr>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/fluid3d.jpg" width="112" alt="fluid3d"></a><br><sub><code>fluid3d</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/tower_collapse.jpg" width="112" alt="tower_collapse"></a><br><sub><code>tower_collapse</code></sub></td>
</tr>
<tr><th colspan="6" align="left">Gaussian splats</th></tr>
<tr>
<td align="center" valign="top"><a href="docs/splats.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/splats.jpg" width="112" alt="splats"></a><br><sub><code>splats</code></sub></td>
<td align="center" valign="top"><a href="docs/splats.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/splats_lizard.jpg" width="112" alt="Gaussian splats: a horned lizard statue"></a><br><sub><code>splats</code> · hornedlizard.spz</sub></td>
<td align="center" valign="top"><a href="docs/splats.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/splats_raccoon.jpg" width="112" alt="Gaussian splats: raccoons carved in a stump"></a><br><sub><code>splats</code> · racoonfamily.spz</sub></td>
</tr>
<tr><th colspan="6" align="left">Planets</th></tr>
<tr>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/realistic_earth.jpg" width="112" alt="realistic_earth"></a><br><sub><code>realistic_earth</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/earth_sun_flare.jpg" width="112" alt="earth_sun_flare"></a><br><sub><code>earth_sun_flare</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/pole_probe.jpg" width="112" alt="pole_probe"></a><br><sub><code>pole_probe</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/starfield_probe.jpg" width="112" alt="starfield_probe"></a><br><sub><code>starfield_probe</code></sub></td>
</tr>
<tr><th colspan="6" align="left">Geometry nodes</th></tr>
<tr>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/geometry_nodes.jpg" width="112" alt="geometry_nodes"></a><br><sub><code>geometry_nodes</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/geometry_nodes_gallery.jpg" width="112" alt="geometry_nodes_gallery"></a><br><sub><code>geometry_</code><br><code>nodes_gallery</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/geometry_nodes_textures.jpg" width="112" alt="geometry_nodes_textures"></a><br><sub><code>geometry_</code><br><code>nodes_textures</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/geometry_nodes_zones.jpg" width="112" alt="geometry_nodes_zones"></a><br><sub><code>geometry_</code><br><code>nodes_zones</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/geometry_nodes_volumes.jpg" width="112" alt="geometry_nodes_volumes"></a><br><sub><code>geometry_</code><br><code>nodes_volumes</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/geometry_nodes_baked.jpg" width="112" alt="geometry_nodes_baked"></a><br><sub><code>geometry_</code><br><code>nodes_baked</code></sub></td>
</tr>
<tr>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/geometry_nodes_interact.jpg" width="112" alt="geometry_nodes_interact"></a><br><sub><code>geometry_</code><br><code>nodes_interact</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/geometry_nodes_volume_sorting.jpg" width="112" alt="geometry_nodes_volume_sorting"></a><br><sub><code>geometry_nodes_</code><br><code>volume_sorting</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/geometry_nodes_vfx.jpg" width="112" alt="geometry_nodes_vfx"></a><br><sub><code>geometry_</code><br><code>nodes_vfx</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/geometry_nodes_houdini.jpg" width="112" alt="geometry_nodes_houdini"></a><br><sub><code>geometry_</code><br><code>nodes_houdini</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/geometry_nodes_mograph.jpg" width="112" alt="geometry_nodes_mograph"></a><br><sub><code>geometry_</code><br><code>nodes_mograph</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/geometry_nodes_studio.jpg" width="112" alt="geometry_nodes_studio"></a><br><sub><code>geometry_</code><br><code>nodes_studio</code></sub></td>
</tr>
<tr><th colspan="6" align="left">Lattices, origami and kirigami</th></tr>
<tr>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/lattice.jpg" width="112" alt="lattice"></a><br><sub><code>lattice</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/lattice_shapes.jpg" width="112" alt="lattice_shapes"></a><br><sub><code>lattice_shapes</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/lattice_foams.jpg" width="112" alt="lattice_foams"></a><br><sub><code>lattice_foams</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/lattice_scale_rich.jpg" width="112" alt="lattice_scale_rich"></a><br><sub><code>lattice_</code><br><code>scale_rich</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/lattice_textiles.jpg" width="112" alt="lattice_textiles"></a><br><sub><code>lattice_textiles</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/lattice_engineering.jpg" width="112" alt="lattice_engineering"></a><br><sub><code>lattice_</code><br><code>engineering</code></sub></td>
</tr>
<tr>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/lattice_print.jpg" width="112" alt="lattice_print"></a><br><sub><code>lattice_print</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/cuboct.jpg" width="112" alt="cuboct"></a><br><sub><code>cuboct</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/origami.jpg" width="112" alt="origami"></a><br><sub><code>origami</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/origami_gallery.jpg" width="112" alt="origami_gallery"></a><br><sub><code>origami_gallery</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/origami_miura.jpg" width="112" alt="origami_miura"></a><br><sub><code>origami_miura</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/origami_twist.jpg" width="112" alt="origami_twist"></a><br><sub><code>origami_twist</code></sub></td>
</tr>
<tr>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/kirigami.jpg" width="112" alt="kirigami"></a><br><sub><code>kirigami</code></sub></td>
</tr>
<tr><th colspan="6" align="left">CAD, interchange and vector</th></tr>
<tr>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/openscad_render.jpg" width="112" alt="openscad_render"></a><br><sub><code>openscad_render</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/openscad_gallery.jpg" width="112" alt="openscad_gallery"></a><br><sub><code>openscad_gallery</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/scad_profile.jpg" width="112" alt="scad_profile"></a><br><sub><code>scad_profile</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/nema17.jpg" width="112" alt="nema17"></a><br><sub><code>nema17</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/printer_assembly.jpg" width="112" alt="printer_assembly"></a><br><sub><code>printer_assembly</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/ik_servo_demo.jpg" width="112" alt="ik_servo_demo"></a><br><sub><code>ik_servo_demo</code></sub></td>
</tr>
<tr>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/usd_stage.jpg" width="112" alt="usd_stage"></a><br><sub><code>usd_stage</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/svg_gallery.jpg" width="112" alt="svg_gallery"></a><br><sub><code>svg_gallery</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/volume_slices.jpg" width="112" alt="volume_slices"></a><br><sub><code>volume_slices</code></sub></td>
</tr>
<tr><th colspan="6" align="left">Data and maps</th></tr>
<tr>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/data_charts.jpg" width="112" alt="data_charts"></a><br><sub><code>data_charts</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/map_demo.jpg" width="112" alt="map_demo"></a><br><sub><code>map_demo</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/marks_map.jpg" width="112" alt="marks_map"></a><br><sub><code>marks_map</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/simcity_render.jpg" width="112" alt="simcity_render"></a><br><sub><code>simcity_render</code></sub></td>
</tr>
<tr><th colspan="6" align="left">Learned processing (RLX)</th></tr>
<tr>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/rlx_conv_postfx.jpg" width="112" alt="rlx_conv_postfx"></a><br><sub><code>rlx_conv_postfx</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/rlx_fit_grade.jpg" width="112" alt="rlx_fit_grade"></a><br><sub><code>rlx_fit_grade</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/rlx_frame_filter.jpg" width="112" alt="rlx_frame_filter"></a><br><sub><code>rlx_frame_filter</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/rlx_palette.jpg" width="112" alt="rlx_palette"></a><br><sub><code>rlx_palette</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/rlx_mesh_smooth.jpg" width="112" alt="rlx_mesh_smooth"></a><br><sub><code>rlx_mesh_smooth</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/rlx_geo_terrain.jpg" width="112" alt="rlx_geo_terrain"></a><br><sub><code>rlx_geo_terrain</code></sub></td>
</tr>
<tr>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/rlx_geo_refine.jpg" width="112" alt="rlx_geo_refine"></a><br><sub><code>rlx_geo_refine</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/rlx_geo_erosion.jpg" width="112" alt="rlx_geo_erosion"></a><br><sub><code>rlx_geo_erosion</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/rlx_geo_materials.jpg" width="112" alt="rlx_geo_materials"></a><br><sub><code>rlx_geo_</code><br><code>materials</code></sub></td>
</tr>
<tr><th colspan="6" align="left">UI and interactive effects</th></tr>
<tr>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/ui_panel.jpg" width="112" alt="ui_panel"></a><br><sub><code>ui_panel</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/venom_button.jpg" width="112" alt="venom_button"></a><br><sub><code>venom_button</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/venom_gallery.jpg" width="112" alt="venom_gallery"></a><br><sub><code>venom_gallery</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/captions_render.jpg" width="112" alt="captions_render"></a><br><sub><code>captions_render</code></sub></td>
<td align="center" valign="top"><a href="docs/examples.md"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/whiteboard.jpg" width="112" alt="A hand-drawn-style whiteboard: a flowchart of sketchy shapes with hatched fills, arrows and labels"></a><br><sub><code>whiteboard</code></sub></td>
<td align="center" valign="top"><a href="crates/threers-swipe"><img src="https://raw.githubusercontent.com/eugenehp/threers/main/docs/images/swipe_typing.gif" width="112" alt="Gesture typing on the on-screen keyboard: Hello how are you today, each word drawn across the keys"></a><br><sub><code>swipe-demo</code> · gesture typing</sub></td>
</tr>
</table>

The splat captures are Niantic's `.spz` samples (MIT, from
[nianticlabs/spz](https://github.com/nianticlabs/spz)). Interactive examples
open a window:

```sh
cargo run --release --example map_demo --features captions
cargo run --release --example marks_map
cargo run --release --example venom_button
cargo run --release --example pool
cargo run --release --features ui,font --example whiteboard
```

The rest of [`examples/`](examples/) export video or print numbers.

## Documentation

Start with [getting started](docs/getting-started.md). Every guide is in
[`docs/`](docs/), and on [threers.dev/docs](https://threers.dev/docs/), and
stands alone. Besides the ones linked above:

- **Overview:** [architecture](docs/architecture.md) · [parity with three.js](docs/parity.md) · [features](docs/features.md)
- **Interaction:** [controls](docs/controls.md) · [on-screen keyboard](docs/virtual-keyboard.md)
- **Animation:** [animation](docs/animation.md) · [parameters](docs/parameters.md) · [camera animation](docs/camera-animation.md) · [scroll video](docs/scroll-video.md)
- **Assets:** [texture formats](docs/texture-formats.md) · [codec benchmark](docs/codec-benchmark.md)
- **Project:** [releasing](docs/releasing.md)

## License

MIT, except `src/postprocessing/cmaa2/`, a port of Intel's CMAA2 under the
Apache License 2.0 (its `LICENSE-APACHE`; see [`NOTICE`](NOTICE)). Together:
`MIT AND Apache-2.0`.
