# Web (browser)

Part of the [threers](../README.md) documentation.

Build the wasm package and serve the repo root (or use the parity server below):

```bash
# Default (no mesh-bvh / CSG addon)
wasm-pack build --target web --out-dir web/pkg && bash web/post-build.sh

# Or via the feature build scripts:
MESH_BVH=1 web/build.sh          # mesh-bvh addon
BVH_CSG=1 web/build.sh           # CSG addon (implies mesh-bvh)
NATIVE_CODEC=1 web/build.sh      # GIF/APNG/WebM/MP4 browser export bindings
OPENSCAD=1 web/build.sh          # OpenSCAD front end (scad_geometry/scadExport)
```

**Colour output.** Chrome's WebGPU canvas is `bgra8unorm`, not an sRGB
format, so the hardware does not encode on write. threers handles it in the
shader: tone mapping and the sRGB encode happen in the fragment stage whenever
the target is a plain `Unorm` format. The same rule covers marks and post
effects, and blending and MSAA resolves happen on the encoded bytes, as
three.js's do on its 8-bit canvas. An sRGB canvas or render target is encoded
by the hardware instead, and never twice. Configure the canvas with
`navigator.gpu.getPreferredCanvasFormat()` and leave colour management to
threers. `Color` values are linear, as in three.js with colour management on.

## Running the demos locally

Every page under `web/` (the [examples gallery](https://threers.dev/examples/)
and the demos it links) is served by the parity harness's server, from the
repository root:

```bash
cd tests/parity && node server.js
# open http://localhost:8087/examples/ (the landing page is /web/)
```

It also listens on the LAN and prints the addresses (`HOST=127.0.0.1` keeps it
local). Over plain http there, browsers allow WebGL2 but not WebGPU or
WebCodecs, so:

```bash
HTTPS=1 node server.js
```

serves https with a certificate made for localhost and the LAN addresses: from
mkcert when it is installed (run `mkcert -install` once, and install mkcert's
`rootCA.pem` on phones), else self-signed (browsers warn once); or give your own
with `CERT=… KEY=…`. A demo with a wasm of its own needs that wasm built first:
`web/build-site.sh` builds them all.

## Large scenes: backends, workers, uploads and memory

These are for pages that stream a lot of geometry in and out, such as map
tiles, city blocks or a level's rooms. Each one replaces a workaround that
such pages otherwise write against the shim's internals.

**Choosing the backend.** `WebGLRenderer.create(canvas, { backend })` takes
`'auto'` (the default: WebGPU, else WebGL2 where the build has it),
`'webgpu'` or `'webgl2'`. `'webgl2'` picks the fallback on a browser that has
WebGPU, for a test or a device whose WebGPU misbehaves, without hiding
`navigator.gpu`. It needs a `WEBGL=1` build. That build serves both backends
from one wasm, at the size cost noted in `web/build.sh`. With `'auto'`, a
WebGPU adapter that then fails to give a device has already claimed the canvas,
because a canvas hands out one kind of context for its whole life. The
renderer then replaces the canvas with a fresh copy in the page and retries on
WebGL2. `renderer.domElement` is the new canvas. Pass `fallback: false` to get
the error instead. `renderer.backend` is `'webgpu'` or `'gl'`, and
`renderer.supportsCompute` says whether compute passes run there.

**In a worker.** Pass an `OffscreenCanvas` from `transferControlToOffscreen()`
to `create`, in a module worker, and the page's thread does no rendering. The
worker has no layout, so size it with `renderer.setSize(w, h, false)`. With
`'auto'` a worker cannot replace its canvas, so a failed WebGPU start throws.
Start the page over with `backend: 'webgl2'`.

**MSAA.** `antialias: true` sets 4×. `renderer.msaa` reads it (1 or 4) and
sets it at any time.

**First frames without stalls.** `renderer.compile(scene, camera)` builds the
pipelines every material in the scene needs, custom `ShaderMaterial`s
included, and uploads the scene's geometry and textures. It does this by
drawing the scene once off screen, in the canvas's format and MSAA, with
frustum culling off. Nothing reaches the canvas. With `create(canvas, { lazy:
true })` the renderer returns sooner and builds even its built-in pipelines on
first use. `await renderer.compileAsync(scene, camera)` builds them all and
waits for validation. Without `lazy`, WebGL2 starts lazy anyway, because there
every shader compiles synchronously, and slowly in Safari: building all the
built-ins took 16 s there. On WebGL2 `compileAsync` builds only what the scene
draws.

**When something breaks.** A Rust panic makes every pending `create`, loader
parse and `compileAsync` reject (the error has `panic: true`), and later calls
throw at once. `threersPanic()` returns the trap, or `null`. The wasm cannot run
again in that page or worker: start a new worker, or reload. If the browser
takes the WebGPU device (a GPU reset, a driver update), the shim logs it and
dispatches `threers:devicelost` on `globalThis`, with `{ reason, message }` as
`detail`. Nothing draws on that device again, so start a new renderer, in a new
worker if the old one is in use.

**Safari.** Safari gives a page WebGPU only in a secure context (https, or
`localhost`). On plain http on a LAN address it falls back to WebGL2, which
starts far more slowly there. A worker's `OffscreenCanvas` works in Safari.
Playwright's WebKit build draws nothing from one, so test workers in Safari
itself (`safaridriver`).

**WebGL2 shaders translated ahead (optional).** On WebGL2, naga parses each
WGSL module and writes GLSL for each pipeline stage at run time. That was most
of a WebGL2 `create`, and slow in Safari. A build can ship that GLSL instead:

```sh
GLSL_RECORD=1 ./web/build.sh            # a build that records what it translates
node web/scripts/record-glsl.mjs        # each example page, in WebGL2 → web/glsl/threers_glsl.bin
GLSL=1 ./web/build.sh                   # ships it as pkg/threers_glsl.bin
```

The site (`web/build-site.sh`) builds with the recording when
`web/glsl/threers_glsl.bin` exists. The Pages build fetches it from the
`site-media` release (`bash web/scripts/site-media.sh upload glsl` publishes
it). Record it on a Mac in a real browser, not on a runner's software GL, and
again after shaders change. Stages a recording lacks are translated in the
browser, as with no recording at all. The examples draw in workers, so
`record-glsl.mjs` opens them with `?gl=1`.

`initThreers` fetches `threers_glsl.bin` from beside the wasm, in parallel
with the wasm, and installs it before any renderer is made. `{ glsl: url }`
names another file and `{ glsl: false }` skips it. A WGSL module in the
recording is never parsed, and each recorded stage goes straight to the
browser's GL compiler. Anything not recorded is translated at run time, as
without a recording. That covers a module the pages never made, a stage with
another pipeline layout or other constants, a browser whose GL reports other
capabilities, and a shader changed since the recording. Record again after
changing shaders. The recording is a per-build artifact, kept out of git
(`/web/glsl/`). Both builds turn on features of the patched wgpu in `vendor/`
(see vendor/README.md), so the `glsl-record` and `glsl-replay` Cargo features
work only through `web/build.sh`. `GLSL_RECORD=1 GLSL=1` records only what
the recording lacked: run the script with `APPEND=1` to add to it.
`build-dual.sh` applies `GLSL=1` to the WebGL2 half only.

A program made only of recorded stages is also compiled and linked without
waiting for either. Its status checks and uniform lookups happen when it is
first drawn. Meanwhile the browser compiles programs in parallel
(`KHR_parallel_shader_compile`, which Safari and Chrome both have). Recorded GLSL
compiled when it was recorded, so failure there is unlikely. If it does fail, the
error is logged at first draw instead of rejecting the pipeline, and the draw
shows nothing. Programs with any translated stage are checked when they are
made, as before.

With a recording, an eager renderer becomes the quick start on WebGL2:
`create` only starts the built-ins compiling, and `await
renderer.compileAsync(scene, camera)` waits for the browser to finish them by
polling between frames (`glslPendingCompiles()`), then builds the scene's own.
The page keeps animating meanwhile. A recording build (`GLSL_RECORD=1`) starts
WebGL2 renderers eager by default, so the recording covers the built-ins as
well as what each page draws.

Measured on an M4 Pro (mini, a lit scene with shadows, recorded in the same
browser). The frames were identical byte for byte, and no stage missed the
recording. Times are in ms; "held" is the longest the page's thread was
blocked during `compileAsync`:

| WebGL2                                     | without          | with           |
| ------------------------------------------ | ---------------- | -------------- |
| Safari 27.2, eager, `compileAsync` (held)  | 2730 + 104 (104) | 45 + 384 (59)  |
| Safari 27.2, eager, then render            | 2730 + 65        | 44 + 298       |
| Safari 27.2, `lazy`, `compileAsync` (held) | 90 + 75 (75)     | 32 + 54 (54)   |
| Chrome (headless), eager, `compileAsync`   | 2850 + 102 (102) | 48 + 578 (210) |
| Chrome (headless), `lazy`, `compileAsync`  | 84 + 77 (77)     | 25 + 58 (58)   |

An eager first render without `compileAsync` waits only for the programs it
draws; the rest keep compiling on the browser's threads. In Chrome, the first
uniform lookup after the compiles waits for its GPU process to catch up, which
is the one 200 ms hold.

**Spreading uploads over frames.** A mesh's GPU buffers are made the first
time it is drawn. Many new meshes in one frame stall that frame.
`renderer.uploadBudget = bytes` caps the new geometry one render uploads (64
bytes a vertex, 4 an index). A mesh past the cap is left out of that frame and
drawn once a later render uploads it. The first new mesh of a render always
goes, and a mesh already on the GPU is never held back. While
`renderer.deferredUploads` is above zero, keep rendering. `null` (the default)
uploads everything at once. `create(canvas, { uploadBudget })` sets it up
front.

```js
renderer.uploadBudget = 8 << 20;           // about 130k vertices a frame
function frame() {
  renderer.render(scene, camera);
  if (renderer.deferredUploads > 0 || moving) requestAnimationFrame(frame);
}
```

**Freeing memory.** As in three.js, `geometry.dispose()` and
`texture.dispose()` free the GPU copy straight away, on every renderer. Both
dispatch `dispose`. Without them, a removed mesh's buffers are only freed after
the renderer's cache retention (two seconds of frames). A disposed geometry
also lets go of its wasm build when its arrays can make it again. Drawn again,
it is uploaded again. A removed mesh's scene node is freed when the
`Mesh` object is garbage-collected. `renderer.info.memory` counts what is on
the GPU, and `renderer.dispose()` frees the renderer.

**Keeping no page copy.** `BufferAttribute` keeps the array it is given, typed
as given, so a `Uint32Array` index stays exact. Its wasm copy is made only when
the geometry is drawn. To drop the page's copy of a mesh that will not change,
use three.js's `onUpload`:

```js
function disposeArray() { this.array = null; }
geometry.setAttribute('position', new THREE.BufferAttribute(pos, 3).onUpload(disposeArray));
geometry.setIndex(new THREE.BufferAttribute(idx, 1).onUpload(disposeArray));
```

The mesh keeps drawing from its wasm build, which raycasting and bounds also
read. Give an attribute a new array (and `needsUpdate`) to change it.

**Which meshes upload first.** Under a budget, `mesh.uploadPriority`
(default 0, higher first) orders new meshes, then whether they are in view,
then scene order. Give ground tiles a higher priority than the buildings on
them, and no hole opens where a tile was replaced.

**Reusing buffers.** When a geometry changes (`needsUpdate` on an attribute)
or is disposed, its GPU buffers go to a pool. The next upload of about the
same size writes into one of them instead of allocating a new one. This helps
a mesh rebuilt every frame (moving water, traffic) and tiles streamed in as
others stream out. The pool is capped at 64 MiB by default
(`renderer.bufferPoolBytes`); 0 frees buffers outright.
`renderer.info.memory.bufferPool` shows `{ bytes, reused }`, and
`info.memory.geometryBytes` the GPU memory the scene's geometry takes.

**One upload for several renderers.** Renderers on one device share what they
upload for a geometry (its buffers, uv sets, morph targets and skinning) and
the buffer pool, so a scene drawn by several at once is uploaded once.
`renderer.shareGeometry = false` makes a renderer upload for itself.

**Half the vertex memory.** `geometry.compactVertices = true` uploads a
geometry at 36 bytes a vertex instead of 64. Positions and UVs stay 32-bit
floats. Normals become 16-bit, and vertex colours and tangents 8-bit, so an
HDR vertex colour is clamped to 0..1. The GPU unpacks the formats for the
shaders, so every material draws the geometry unchanged, `ShaderMaterial`
included, on WebGPU and WebGL2. Use it for large static meshes, where GPU
memory is what runs out. A `gpu_writable` geometry, which a compute pass
writes, keeps the full layout.

**Removed objects.** An object taken out of a scene, and not put back by the
next render, loses its node in the scene's wasm graph at that render. Its
geometry's wasm copy goes when nothing else holds it. A move (`add` to another
parent, `attach`) keeps the node.

**Two builds, one loader.** WebGL2 support makes the wasm larger (5.35 to
7.03 MiB for mini on 0.1.8; 1.73 to 2.26 MB brotli), and one wasm cannot load
that backend later.
`web/scripts/build-dual.sh OUT_DIR` builds both side by side, and
`threers-loader.js` picks one at run time, so browsers with WebGPU never fetch
the WebGL2 one:

```js
import { createRenderer } from './threers-loader.js';
const { THREE, renderer } = await createRenderer(canvas, { antialias: true });
```

It falls back to the WebGL2 build when WebGPU is missing or fails to start.
`loadThreers()` starts the download before there is a canvas.

**A renderer in a worker, with calls.** `worker-renderer.js` handles the page
side and the worker side: handing over the canvas, forwarding resizes, frame
pacing in step with the page (the worker's own frames when the page goes
quiet), calls that resolve with the handler's result or error, and events
back to the page.

```js
// page
const view = await startWorkerRenderer(canvas, new URL('./view-worker.js', import.meta.url));
await view.call('loadTile', [id, bytes], [bytes.buffer]);
// view-worker.js
serveRenderer(async ({ canvas, width, height }) => {
  await initThreers();
  const renderer = await THREE.WebGLRenderer.create(canvas);
  // …scene, camera…
  return { renderer, camera, frame() { renderer.render(scene, camera); }, handlers: { loadTile(id, bytes) { /* … */ } } };
});
```

**Pages draw in a worker.** Every page on the site that draws hands its canvas
to a worker (`web/demo-host.js`). The wasm, the scene and every frame stay off
the page's thread, so scrolling, clicks and the page's own work never wait on
the renderer. A new page starts from the scaffold:

```sh
node web/scripts/new-demo.mjs examples/spinning-box   # web/examples/spinning-box.html + spinning-box-demo.js
node web/scripts/new-demo.mjs my-app/                 # web/my-app/index.html + app.js
```

Each page has two parts:

- **The page** is HTML and CSS plus one call. It names the canvases the worker
  takes:

  ```html
  <canvas id="c"></canvas>
  <script type="module">
    import { runDemo } from '../demo-host.js';
    runDemo(new URL('./spinning-box-demo.js', import.meta.url), { canvas: '#c' });
  </script>
  ```

- **The module** holds the scene. It reaches the page through `host`, which is
  the real page when the module runs there and a bridge to it in a worker:

  ```js
  import THREE, { initThreers } from '../threejs-shim.js';
  import { host } from '../demo-host.js';
  const { document, window } = host;
  const canvas = document.getElementById('c');      // an OffscreenCanvas in a worker
  document.getElementById('speed').addEventListener('input', (e) => { speed = +e.target.value; });
  ```

A page script, or a Rust app whose wasm uses `web_sys`, can keep `window` and
`document` as globals. Move the inline script into a module of its own, then
call `runDemo(url, { canvas: '#c', globals: true })`. The worker then has
`window`, `document` and the DOM classes wasm-bindgen checks against, all
standing in for the page. Most of the Rust apps run this way unchanged: the
ocean, pool, FEM, whiteboard, ui-demo, swipe and OpenSCAD pages.

In the worker, a canvas also stands in for its element. It keeps its size,
style, pointer, wheel and key events, so `OrbitControls` and the other
controls work on it unchanged. The bridge carries:

- **Elements by id:** what they held when the page started or with their last
  event (value, checked, text, dataset, selection, size), property and style
  writes, classes, attributes, children and listeners. Selectors and media
  queries written as string literals in the module are found in its source.
  Pass others in `select` and `media`.
- **Window and document APIs:** `document.createElement`, `window` events,
  `matchMedia`, `location`, `history` and `localStorage` (a copy, written
  back). `getComputedStyle` returns the root's CSS custom properties.
  `document.activeElement`, and `clipboardData` in copy, cut and paste events.
- **`ResizeObserver` and `IntersectionObserver`.**
- **Things a worker cannot do for itself:**
  - `host.download(blob, name)`
  - `host.copyText(text)` and `host.readText()`
  - `await host.cssVar('--x')`
  - `host.sound(channels, rate)`, a buffer the page plays (motion-reel)
- **What only the page can do:**
  - the page's `handlers`, reached with `host.send`/`host.call` (jelly plays
    its sounds this way);
  - in the other direction, a function the module registers with
    `host.handle(name, fn)`, which the page runs with
    `(await runDemo(…)).call(name, …args)`.

  The node editor (`geometry-nodes/`) works this way. Its DOM-heavy editor
  stays on the page and sends each graph to its 3D view, which runs in the
  worker.

A read the bridge does not carry throws, naming the element and property.
Reads are of the page as it was last told: a worker cannot wait on the page.

The module counts as started, so the page no longer falls back, once it has
run, including its top-level awaits. To avoid top-level await (Safari 14
cannot parse it), a module can export `ready`, a promise, instead. The Rust
apps' page scripts do this.

Without OffscreenCanvas, or when the module fails while starting in the
worker, the same module runs on the page, with `host` the real page.
`?worker=0` forces that, and `?gl=1` gives the worker WebGL2.
`globalThis.__threersDemo` reports which one ran (`{ inWorker, why }`). Test
hooks the worker sets on `window.__…` are also set on the page, with functions
as async stand-ins.

`node web/scripts/check-workers.mjs` (run in CI) fails when a page draws on
the page's thread without a reason recorded in its `ON_PAGE` list. The list
holds WebXR, SVG output, video frames, real three.js through an import map,
and test pages.

Over plain http, Safari has no WebGPU but draws WebGL2 in the worker. Over
https or localhost, Safari and Chrome use WebGPU there.

**A gzipped wasm.** A static host that serves `threers_bg.wasm.gz` as plain
bytes (no `Content-Encoding`) can still be used directly:
`initThreers('/pkg/threers_bg.wasm.gz')` unpacks it as it streams in. For
another URL, use `initThreers({ module_or_path: url, gzip: true })`.

## ShaderMaterial from JavaScript

`new THREE.ShaderMaterial({ fragment, vertex?, uniforms?, storage0?, storage1?,
storage2?, side?, transparent? })` takes WGSL, not GLSL. It is compiled against
the renderer's preamble, which is documented in full in
`src/materials/shader_material.rs`. In short:

- `fragment` defines `@fragment fn fs_main(in: VsOut) -> @location(0) vec4<f32>`.
  `VsOut` carries `world_pos`, `world_normal`, `uv`, `view_z`, `vertex_color`,
  `local_pos`, `uv12`, `uv3` and the rest.
- `vertex`, optional, defines `@vertex fn vs_custom(in: VsIn,
  @builtin(vertex_index) vi: u32) -> VsOut`. Start from `standard_vertex(in)`
  and change what you need.
- `uniforms` is a `Float32Array` of up to 64 floats, read as
  `u_data.data[i]` (thirty-two `vec4`s, 128 floats). Update it with `setUniforms(array)`.
- `storage0..2` are float arrays, read as `s0(i)`, `s1(i)`, `s2(i)`. These
  work on WebGPU and WebGL2 alike; on WebGL2 they are a texture underneath, so
  do not read `u_s0` directly. `setStorage(slot, array)` replaces one, and
  `setStorageRange(slot, offset, array)` uploads only a range.
- `frame` holds the camera (`frame.camera_position`), lights and fog. `mesh`
  holds the model and normal matrices.
- `dpdx` and `dpdy` work in the fragment stage, so a mesh can leave its
  normals out and derive flat face normals there.

One material shared by many meshes is uploaded once. A setter call reaches
every mesh drawing it. `material.validate()` checks the WGSL with no GPU and
reports errors against your own lines, in a native build; in the browser (and
in Node over the wasm) there is no WGSL compiler, so it always returns `null`.

**Named uniforms.** Pass three.js's object form and read the values by name:

```js
const material = new THREE.ShaderMaterial({
  uniforms: { time: { value: 0 }, tint: { value: new THREE.Color(0xff8844) } },
  fragment: /* wgsl */ `
    @fragment
    fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
      let u = uniforms();
      let c = u.tint * (0.5 + 0.5 * sin(u.time));
      return vec4<f32>(framebuffer_encode(apply_tone_mapping(c)), 1.0);
    }`,
});
renderer.setAnimationLoop((t) => {
  material.uniforms.time.value = t / 1000;   // reaches the shader on this render
  renderer.render(scene, camera);
});
```

The fields are laid out in the 64-float block as a WGSL uniform struct would
be, and a generated `struct Uniforms` and `fn uniforms()` (appended after
your source, so error lines stay yours; `material.uniformsWgsl` shows it) read
them back. A number or boolean is an `f32`; `Vector2/3/4`, `Color` (linear
r, g, b), `Quaternion`, `Matrix3` and `Matrix4` are the matching WGSL types; an
array of one to four numbers an `f32` or vector. Each render writes the
current `.value`s, uploading only when one changed. Textures and anything past
64 floats are left out with a console warning. The names are fixed when the
material is made; to address the block by hand, pass a `Float32Array` as
before. From Rust: `ShaderMaterial::with_uniforms(UniformLayout::new(..)?)`
and `set_named_uniform`.

**Helpers.** Every custom shader can call these from the preamble, on WebGPU,
WebGL2 and the Metal backend alike:

| Function | Gives |
|---|---|
| `threers_hash13(p: vec3f) -> f32`, `threers_hash33(p) -> vec3f` | hash in [0, 1), no trigonometry, so the same on every GPU |
| `threers_noise3(p) -> f32` | value noise in [0, 1] |
| `threers_fbm3(p, octaves: i32) -> f32` | fractal noise, normalised to [0, 1] |
| `threers_blackbody(kelvin) -> vec3f` | a blackbody's colour, linear sRGB, brightest channel 1 (1667–25000 K) |
| `threers_view_ray(world_pos) -> vec3f` | the camera's ray through a point (perspective or orthographic) |
| `threers_fullscreen_vertex(vi: u32) -> VsOut` | the background stage, below |

**Backgrounds.** `new THREE.ShaderBackground({ fragment, uniforms })` (or a
material made with `background: true`) draws one triangle over the whole view
at the far plane, behind every other object whatever the draw order, never
culled. The fragment runs once a pixel: `threers_view_ray(in.world_pos)` is
the pixel's ray and `in.uv` its place on screen, (0, 0) bottom left. Skies,
procedural backdrops and ray-marched scenes go here, without a large sphere
around the camera. From Rust: `ShaderMaterial::background(fragment)` drawn
with `ShaderMaterial::fullscreen_geometry()`.

A background that ray-marches can draw at a fraction of the resolution:
`new THREE.ShaderBackground({ resolution: 0.5, fragment, uniforms })` draws
into a half-float target of half the drawing buffer's width and height and
scales it up, a quarter of the pixels. The material is
`background.backgroundMaterial`; `background.material` is the upscale.

**Textures and volumes.** `textures: [t0, t1, t2, t3]` (or
`setTexture(slot, texture)`) binds `u_tex0`..`u_tex3`, sampled with `u_samp`
(linear, repeating, mipmapped where the texture is): images, canvases,
`DataTexture`s and render-target textures. `volumes: [v0, v1]` binds
`Data3DTexture`s as `u_vol0` / `u_vol1`, sampled with `u_vol_samp`, which
clamps unless the first volume has `wrapS = RepeatWrapping`.

**Checking a shader in the browser.** `await material.validateAsync()`
compiles the module with the browser's own WGSL compiler and resolves to the
error against your lines, `fragment line 4, column 20: unresolved value
'nope'`, or `null`. Without WebGPU it is `validate()`.

**Tone mapping.** End a fragment with
`framebuffer_encode(apply_tone_mapping(colour))` and it follows
`renderer.toneMapping` and `toneMappingExposure` as built-in materials do
(three.js's constants; `toneMapped: false` opts out). There is no need for a
shader to carry its own ACES curve.

**Fitting the sun's shadow to the view.** `light.shadow.fitView = metres` is
a threers addition. Above 0, it fits a `DirectionalLight`'s shadow camera to
the part of the view frustum within that distance, recomputed every frame, so
the shadow map follows the camera across a large scene. `shadow.camera.far`
then sets how far beyond the view, toward the sun, casters are still drawn.

**OpenSCAD in the browser** (after `OPENSCAD=1` build): the live playground
[`web/openscad-playground.html`](../web/openscad-playground.html) parses `.scad` code
to a watertight mesh and renders it with WebGPU, with STL/OBJ/OFF/3MF/GLB download.
See also the demo gallery and the parametric 3D-printer / NEMA-17 assemblies
(`web/openscad-gallery.html`, `web/openscad-printer.html`, `web/nema17.html`).

**Fur and hair in the browser**: [`web/examples/fur.html`](../web/examples/fur.html)
draws a furry ball, a head of hair and a furry torus with `THREE.Fur` and
`THREE.Hair`, in a wind you set with a slider, casting shadows; drag over a
coat to stroke it. `?gl=1` forces WebGL2. See [Materials](materials.md#fur).

![The fur demo on WebGPU](images/fur_demo.jpg)

**Time smear**: [`web/examples/time-smear.html`](../web/examples/time-smear.html)
captures a short clip with `THREE.TimeSmear.capture` and runs
`threers::time_smear` over it in wasm: moving things echo at other moments in
time, before they arrive as well as after. Look, strength, reach, rotation and
work width are live controls; `?gl=1` forces WebGL2. The capture uses an sRGB
render target — a plain one reads back linear light, as three.js's does. See
[Time smear](time-smear.md).

**Gaussian splats**: [`web/splats.html`](../web/splats.html) — a viewer for captured scenes: drop or link a trainer's PLY, a compressed PLY, an `.spz`, a SOG or a `.splat`, drag to orbit. `scene.addSplats(bytes)` from your own page; build with `SPLATS=1 WEBGL=1 SIMD=1 ./web/build.sh`. See [Gaussian splats](splats.md).

**Gummy jelly**: [`web/examples/jelly.html`](../web/examples/jelly.html)
is a set of gummy creatures you can pull apart — a jellyfish, a gecko, a
starfish, an octopus, a sea slug, a gummy worm, a gummy bear and a salamander
(`?creature=`, or keys 1–8; `?` lists the rest). Grab a tentacle, an arm, a tail or an ear
and pull: it flushes as the glue nears its limit, tears, twitches on the
table, and a bud grows back from the stump. Each creature is a few
[`THREE.SDF`](sdf.md#from-javascript) fields (`creatures.js`) on a
[`THREE.SoftBody`](softbody.md#in-the-browser) — XPBD in wasm, skinning too,
all of it [in a worker](softbody.md#off-the-main-thread).
The gel is a `MeshPhysicalMaterial` in `refract` mode, with eyes, gonads and
bellies as opaque surfaces inside it. The solver is a Rust port of Dream
Meridian's [Axolotl Jelly](https://github.com/saulfloresjr/axolotl-jelly)
(MIT), whose sounds the page also uses.

![A gummy jellyfish, octopus, gecko and bear in the browser](images/gummy_jelly.jpg)

**One scene, every backend**: [`web/examples/parity.html`](../web/examples/parity.html)
draws the scene of `cargo run --example backend_parity` through the shim,
number for number, on WebGPU or (`?gl=1`) WebGL2, so a browser frame can be
held against a native one ([WebGL2](webgl.md#state-of-it) has the four side
by side).

**Export video in the browser** (after `NATIVE_CODEC=1` build): open
[`web/examples/export-video.html`](../web/examples/export-video.html) — render frames, encode GIF/APNG/WebM/MP4 in-process, download the file. No ffmpeg.

JS/TS API (`native-codec` wasm) — prefer `VideoExporter`:

```js
import {
  initThreers,
  VideoExporter,
  assertVideoExportAvailable,
} from '/web/threejs-shim.js';

await initThreers('/web/pkg/threers_bg.wasm');
assertVideoExportAvailable();

const result = await VideoExporter.from(renderer, scene, camera)
  .gif({ transparent: true })
  .fps(15)
  .parallel(3) // pipeline GPU readbacks (1–8)
  .frames(30)
  .update((i, n) => { cube.rotation.y = (i / n) * Math.PI * 2; })
  .onProgress(({ message }) => console.log(message))
  .download('cube');
// or events:
// exporter.on(VideoExportEvent.Progress, (e) => …)
// exporter.on(VideoExportEvent.Complete, ({ detail }) => …)
```

Trace progress with events:

```js
exporter
  .on(VideoExportEvent.Progress, (e) => console.log(e.message, e.ratio))
  .on(VideoExportEvent.Complete, ({ detail }) => console.log(detail.result.summary));
```

Rust (same event model via callbacks):

```rust
use threers::{VideoCodec, VideoExporter, VideoExportEvent};

VideoExporter::new("out/cube.gif")
    .size(320, 240)
    .frames(45)
    .fps(15)
    .codec(VideoCodec::Gif)
    .on_progress(|p| eprintln!("{}", p.message))
    .on_event(|ev| {
        if let VideoExportEvent::Complete { output, .. } = ev {
            eprintln!("wrote {output}");
        }
    })
    .export(|i| { /* return RGBA for frame i */ vec![] })?;
```

Shorthands: `.gif()`, `.apng()`, `.webm({ alpha: true })`, `.mp4()`. Format strings like `"webm-alpha"` and `"h264"` work via `.format(...)` / `parseVideoFormat`. Filenames need no extension (`"cube"` → `"cube.gif"`). Scene size defaults to the canvas; WebM sizes snap to multiples of 8, MP4 to even dimensions. `.parallel(N)` overlaps render + async pixel readback across N targets. `.worker(true)` streams frames into a Web Worker (`video-export-worker.js`) while capture continues.

Buffer-only: `VideoExporter.encode(frames, { width, height, format, … })` or `encodeVideoFramesInWorker(...)` from `/web/video-export.js`.

Headless check (needs Chromium + `NATIVE_CODEC=1` wasm):

```bash
NATIVE_CODEC=1 web/build.sh
cd web && npm run test:video-export
```

Then load `web/examples/index.html` or any page that imports `/web/threejs-shim.js` and calls `initThreers('/web/pkg/threers_bg.wasm')`.

```javascript
import THREE, { initThreers } from '/web/threejs-shim.js';

await initThreers('/web/pkg/threers_bg.wasm');
const renderer = await THREE.WebGLRenderer.create(document.querySelector('canvas'), { antialias: true });
// … same patterns as three.js
```

CSG in the browser (after `BVH_CSG=1` build):

```javascript
import { installBvhCsg, Brush, Evaluator, ADDITION } from '/web/bvh-csg-addon.js';
installBvhCsg(THREE);
```

## Physically based optics, progressive stills and EXR

Three of threers's own passes and an exporter for images that should look
photographed rather than rendered:

```js
const composer = new THREE.EffectComposer(renderer);
const still = new THREE.AccumulatePass(scene, camera, { maxSamples: 1024 });
composer.addPass(still);                         // in place of a RenderPass
composer.addPass(new THREE.GlarePass({ blades: 6, size: 2.5, scatter: 0.02 }));
composer.addPass(new THREE.OutputPass());

camera.fStop = 8; camera.shutterSpeed = 1 / 125; camera.iso = 200;
renderer.toneMappingExposure = sceneNitsPerUnit * camera.getExposure();

// Later, once `still.samples` is high enough:
const bytes = await new THREE.EXRExporter().parse(renderer, still.renderTarget, {
    colorSpace: 'acescg',
});
```

- **`AccumulatePass(scene, camera, { jitter, maxSamples, autoReset })`** draws
  the scene once a frame, a sub-pixel off each time, into a running mean in
  32-bit floats. A still keeps improving for thousands of samples. Anything
  else that varies per frame averages too: let a shader read a frame counter
  to pick a point on a lens, or set its `time` to a random instant within the
  shutter, and the mean has depth of field or motion blur. Call `reset()` when
  something other than the camera changes the picture; the camera is watched
  for you.
- **`GlarePass({ intensity, size, blades, rotation, obstruction, vanes,
  vaneWidth, spectral, scatter, resolution })`** convolves the frame with the
  aperture's diffraction pattern through an FFT. Every pixel diffracts in
  proportion to its brightness, so only what is very bright throws visible
  rings and spikes. `size` is the radius of the first dark ring at 550 nm, in
  frame pixels; `intensity` 1 adds the light the aperture really scatters
  outside that ring. Changing an aperture parameter rebuilds the kernel on the
  CPU (about 50 ms natively at the default resolution of 512).
- **`EXRExporter`** writes three.js's EXR. threers adds `colorSpace: 'acescg'`
  (converted primaries, recorded in the file), `layers` (render passes as
  `name.R`, `name.G`, … from more targets, or from RGBA pixels already read
  back) and `dataLayers` (passes such as depth left unconverted).
- **`PerspectiveCamera.fStop`, `.shutterSpeed`, `.iso`** with `getEv100()`,
  `getExposure()` (cd/m² to linear, 1 at sensor saturation) and
  `getApertureRadius()` (millimetres). They do not change the render by
  themselves; feed `getExposure()` to `renderer.toneMappingExposure`.
- **`new THREE.DataTexture(data, w, h, THREE.RGBAFormat, THREE.HalfFloatType)`**
  (a `Uint16Array`, or `FloatType` with a `Float32Array`) is a linear HDR
  texture, mipmapped like any other — a sky with real stars in it.

Both passes run on every backend. On the native Metal backend they go
through the shared post-fx shader instead of their own pipelines:
`AccumulatePass` keeps its mean in 32-bit targets, and `GlarePass` runs its
FFT over 32-bit grids, within 1/255 of the wgpu result.
