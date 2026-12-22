# threers and three.js

Part of the [threers](../README.md) documentation.

threers is not a fork of three.js and does not run it: it is a renderer and
engine written in Rust, with a JavaScript shim that offers three.js's API
(`THREE.Scene`, `THREE.Mesh`, `THREE.MeshPhysicalMaterial`, the loaders, the
controls) over it. This page is what that means in practice, and when each is
the better choice.

## The short version

Choose **three.js** for a web page where the browser is the only target, the
download should be as small as it can be, and the add-ons and answers of a
large community matter most.

Choose **threers** when the same scene has to render outside the browser too
(a native app, a server with no window, a test suite, Python or Node), or when
the work needs what three.js leaves to separate projects: path tracing,
physics, CAD, video encoding.

## Measured against three.js

- **Pixels.** The [parity compare](parity.md) renders 126 scenes twice, with
  three.js r165 and with threers in the browser, side by side and diffed. It is
  [live on the site](https://threers.dev/tests/parity/).
- **Booleans.** threers' mesh CSG replays every evaluation the bvh-csg scenes
  make and is held to three-bvh-csg 0.0.16's own result: the same triangles,
  area and volume ([mesh BVH and CSG](mesh-bvh-csg.md)).
- **One scene, two browser backends.** WebGPU and WebGL2 render the scene of
  the native `backend_parity` test number for number
  ([the demo](https://threers.dev/web/examples/parity.html)).

## What threers adds

Each of these is part of threers itself; with three.js they are separate
libraries, or not available:

| | three.js | threers |
|---|---|---|
| Runs natively and headless, no browser | No (a browser, or Node with a WebGL shim) | Yes: Metal, Vulkan, DirectX 12, or headless to RGBA ([headless](headless-render.md)) |
| Languages | JavaScript, TypeScript | Rust, JavaScript, TypeScript, Python, Node ([bindings](bindings.md)) |
| Path tracing | Third-party (three-gpu-pathtracer) | Built in, CPU and GPU, with denoising ([path tracing](path-tracing.md)) |
| Gaussian splats | Third-party | Built in, WebGPU, WebGL2 and Metal ([splats](splats.md)) |
| Physics, soft bodies, fluids | Third-party engines | Built in ([physics](physics.md), [soft bodies](softbody.md), [fluid](fluid.md)) |
| CAD | — | OpenSCAD, exact booleans, NURBS, B-rep, STEP ([OpenSCAD](openscad.md)) |
| Finite elements | — | Stress, vibration, heat, acoustics ([FEM](fem.md)) |
| Video out | Not part of three.js (the browser's MediaRecorder) | Pure-Rust GIF, APNG, WebM, H.264, HEVC encoders and decoders ([codecs](codecs.md)) |
| Geometry nodes | — | About 215 nodes ([geometry nodes](geometry_nodes.md)) |
| Apple Vision Pro | Through WebXR in a browser | Native as well ([Apple platforms](apple-platforms.md), [XR](xr.md)); Android is compile-checked, not yet run on a device ([Android](android.md)) |

## Where three.js is ahead

- **Maturity and community.** three.js has been in wide use since 2010; its
  examples, add-ons, tutorials and answers are far more numerous.
- **Download size.** three.js is JavaScript the browser already knows how to
  run. threers is WebAssembly: the smallest build is about 1.6 MB over the wire
  and the full one about 3.6 MB, before any of your own code.
- **API coverage.** The shim covers the parts of three.js the parity scenes and
  demos use, which is most of the everyday API, but not every class and add-on.
  The [features](features.md) page lists what is there.
- **Browser support without WebGPU.** three.js's WebGL2 renderer is its main
  one; threers is built for WebGPU, and its WebGL2 fallback is a build option
  that adds to the download.

## Moving three.js code over

Install the package and change the import:

```js
// import * as THREE from 'three';
import THREE, { initThreers } from '@threers/threers';

await initThreers();
const renderer = await THREE.WebGLRenderer.create(canvas, { antialias: true });
```

Two differences to know about: the renderer is created with `await`, because
WebGPU starts asynchronously; and threers does its own tone mapping and colour
output, so leave the canvas format to it ([web](web.md)). Try it in the
[playground](https://threers.dev/web/playground/).
