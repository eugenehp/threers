# Gaussian splats

Part of the [threers](../README.md) documentation.

`threers::splats` draws 3D Gaussian splats — scenes captured as millions of
coloured, translucent ellipsoids rather than triangles (Kerbl et al., *3D
Gaussian Splatting for Real-Time Radiance Field Rendering*, SIGGRAPH 2023) —
in the scene alongside everything else, on WebGPU, WebGL2, native wgpu and
the Metal renderer. It is behind the opt-in `splats` feature.

| | |
|---|---|
| ![A horned lizard statue, as Gaussian splats](images/splats_lizard.jpg) | ![Raccoons carved in a tree stump, as Gaussian splats](images/splats_raccoon.jpg) |

<sub>Niantic's `.spz` samples (`hornedlizard.spz`, `racoonfamily.spz`, MIT, from
[nianticlabs/spz](https://github.com/nianticlabs/spz)) in `web/splats.html` on
WebGPU.</sub>

```rust
use threers::prelude::*;
use threers::splats::{splat_object, GaussianSplats, SplatOptions};

let splats = GaussianSplats::from_bytes(&std::fs::read("scene.spz")?)?;
let mut scene = Scene::new();
let (object, mut sorter) = splat_object(&splats, &SplatOptions::default())?;
let id = scene.add(object);

// Where to look from: close for a captured scene, all in view for an object.
let (centre, distance) = splats.framing();
let mut camera = PerspectiveCamera::new(50.0, 16.0 / 9.0, distance * 0.003, distance * 500.0);
camera.position = centre + Vector3::new(0.0, 0.15, 1.0).normalize() * distance;
camera.look_at(centre);

// Once a frame, before rendering: back to front for this camera.
sorter.update(&mut scene, id, &camera);
```

## Files

| Format | Reader | Notes |
|---|---|---|
| PLY from the reference trainer | `from_ply` (and `to_ply`) | ASCII or binary of either endianness; spherical harmonics to degree 3 |
| Compressed PLY (SuperSplat, PlayCanvas) | `from_ply` | 256-splat chunks of quantised attributes, decoded as `splat-transform` decodes them |
| Niantic `.spz` | `from_spz` | Versions 1–4: gzip through the crate's own inflate, version 4's zstd through the pure-Rust `ruzstd`; degree-4 harmonics are cut to 3 |
| PlayCanvas SOG | `from_sog` | Versions 2 and 3: a zip of WebP images, read with `image-webp`. The view-dependent colour palette (`shN`) is read, degree 4 cut to 3. Version 3's opacity above 1 is kept to 1 |
| `.splat` | `from_splat` (and `to_splat`) | 32 bytes a splat, no view-dependent colour |

`from_bytes` picks the reader from a file's first bytes. Files keep their own
axes: trainers write `y` down, so turn a PLY, SOG or `.splat` over about `x`
(`object.set_rotation_from_axis_angle(Vector3::new(1.0, 0.0, 0.0), PI)`);
`.spz` is stored `y` up already. The readers are checked against files the
reference tools wrote — splat-transform's `.spz` fixtures (written by the
reference library), Niantic's own samples, one capture PlayCanvas ships
as both `.spz` and compressed PLY, which decode to the same splats, and SOGs
written by hand to the format and by `splat-transform` (see
`real_sogs_agree_with_their_plys` in `tests/splats.rs` for how to make them).

## Drawing

Each splat is projected as the reference rasteriser projects it — the 3D
covariance through the camera's local affine approximation (EWA splatting),
plus a 0.3 px² low-pass — and drawn as a quad reaching only as far as the
splat stays visible: three standard deviations for an opaque one, less for a
faint one, nothing for one that never reaches 1/255. View-dependent colour
(spherical harmonics to degree 3) is evaluated in the splats' own frame, so
the object's transform applies. Splats are depth-tested against opaque
meshes, and `.spz` files trained with Mip-Splatting's antialiasing are drawn
with its opacity compensation.

The colour goes out premultiplied (`Blending::Premultiplied`) and is not
clamped at 1. A splat brighter than white at partial alpha adds what the
reference's float blend adds, where a straight blend would clamp the colour
first.

Against a CPU port of the reference rasteriser's forward pass
(`compare_with_the_reference_rasteriser` in `tests/splats.rs`, given a file),
the GPU picture is within 56–59 dB PSNR on mostly matte captures and 42.6 dB
on Niantic's shiny horned lizard (39.4 before the premultiplied blend). Set
`REF_AA=1` for a capture trained with antialiasing, such as the raccoons.
What is left is mostly the 8-bit target, which clamps at every blend where the
reference clamps once at the end.

## Sorting

Blending needs the splats back to front. `SplatSorter::update` sorts on the
CPU whenever the view direction turns, and uploads only the order. The sort
is its own crate, [`threers-splat-sort`](../crates/threers-splat-sort): a
radix sort over 24-bit depth keys made in SIMD-shaped loops, about 2.5 ms a
million splats natively and 5 in the browser. It is a crate of its own so the
size-optimised wasm profile can still compile it for speed; build the web
package with `SIMD=1` for its keys in `simd128`.

## Groups

`splat_group(&[&a, &b], &options)` draws several splat sets as one object,
sorted together. Separate `splat_object`s are each sorted alone and drawn one
after another, which is right only while they do not overlap on screen. In a
group, sets placed through one another interleave splat by splat. Set `k` is
part `k`, placed within the object by `sorter.set_part_matrix(k, &matrix)`.
Each part's matrix is stored after the splats and uploaded alone. The higher
bands go up at the highest degree any set has, and the others are padded
with zeros.

## Depth

The splats are blended back to front and write no depth, so whatever reads
the depth attachment afterwards sees through them. That includes depth of
field, ambient occlusion and a transparent mesh behind. A twin that writes
it is opt-in, since it costs a second pass:

```rust
scene.add_to(id, sorter.depth_object(0.5));
```

It shares the splats' storage and order, draws after them, and writes each
splat's centre depth wherever its opacity reaches the threshold.

## Budget, edits, picking and shadows

- `sorter.set_budget(Some(n))` draws at most `n` splats, those that matter most
  from the camera: opacity times footprint, over distance squared. They are
  still drawn back to front. Each sort then also ranks them: 7.8 ms a million
  against 2.3 ms for the sort alone. A budget re-sorts when the camera moves
  at all, not only when it turns.
- `sorter.set_edits(&[SplatEdit { .. }])` hides or tints the splats whose
  centres lie in a sphere or an axis-aligned box. With `outside`, it applies to
  those outside the shape instead, which crops. `softness` fades the edit in
  across the boundary. Up to `MAX_SPLAT_EDITS` (4) are applied in order, in the
  object's space, by the vertex stage, so changing them costs a uniform write.
- `splats.raycast(origin, direction, min_alpha)` finds the nearest splat whose
  density peaks on the ray at `min_alpha` or more. It works in the splats'
  space; `sorter.raycast(&mut scene, id, &sets, &ray, min_alpha)` takes a
  world-space ray through the object and parts. Both make one pass over every
  splat, a few milliseconds a million, and skip hidden splats.
- `SplatOptions { cast_shadows: true, .. }` casts shadows from directional and
  spot lights. Each splat's solid core, where its opacity reaches a half, is
  cast as seen from the light. This is wgpu only, and point lights cast none.

## Streaming

A streamed SOG (`lod-meta.json`, which `splat-transform` writes from inputs
tagged with a level each) holds a scene at several levels of detail. Each
leaf of a tree of boxes has a run of splats at each level, and the runs sit
in SOG files laid out as files rather than zipped. Level 0 is the finest.
`SplatStream` draws it at the detail each part needs from the camera:

```rust
use threers::splats::{LodMeta, SplatStream, StreamOptions};

let meta = LodMeta::from_json(&std::fs::read("scene/lod-meta.json")?)?;
let (object, mut stream) = SplatStream::new(meta, StreamOptions::default())?;
let id = scene.add(object);

// Once a frame:
stream.update(&mut scene, id, &camera, viewport_height);
stream.load_wanted(|path| std::fs::read(format!("scene/{path}")))?;
```

For each leaf it picks the coarsest level whose splats lie no more than
`pixel_spacing` pixels apart on screen (default 2). The spacing is the cube
root of the leaf's volume over its splat count, at the leaf's distance.
Leaves out of view draw the coarsest level. If the choice would draw more
than `capacity` splats (default 2 million), the spacing is relaxed until it
fits.

`wanted()` lists the files that choice needs, most wanted first: the
environment and the coarsest level before anything finer, then near leaves
before far ones. Hand each one over with `provide(file, members)`, where
`members` is its `meta.json` and the images `sog_file_names` lists.
`load_wanted` does both from a function that reads a path. Until a leaf's
level arrives, it draws the nearest level it has, so detail sharpens rather
than holes opening. Decoded files neither drawn nor wanted are dropped, least
recently used first, past `cache_splats`.

The splats drawn live in a pool of `capacity` slots on the GPU. A leaf that
changes level is written into a free block of it, so a change uploads only
that leaf. Edits apply as on a splat object (`set_edits`).

To make one, tag each input with its level, finest first:

```sh
splat-transform full.ply -d 240000 quarter.ply
splat-transform full.ply -d 60000 sixteenth.ply
splat-transform -g cpu --lod-chunk-count 32 --lod-chunk-extent 4 \
  full.ply -l 0 quarter.ply -l 1 sixteenth.ply -l 2 out/lod-meta.json
```

`a_real_stream_streams` in `tests/splats.rs` streams one made this way from
the house fly (`THREERS_SPLAT_DATA` holds `fly-lod/`).

## In the browser

From JavaScript, `scene.addSplats(bytes, maxShDegree?, castShadows?)` takes a
file's bytes, any format, and every `renderer.render(...)` sorts for its
camera. `scene.splatFrame(handle)` gives `[x, y, z, distance]` to aim a camera,
and `scene.splatCount()` gives the total.

The rest of the API follows the Rust one:

- `addSplatGroup([bytes, …])` and `setSplatPartMatrix(handle, part, elements)`
- `addSplatDepth(handle, threshold?)`
- `setSplatBudget(handle, n?)`
- `setSplatEdits(handle, floats)`: 13 floats an edit, laid out in its doc comment
- `pickSplat(handle, ox, oy, oz, dx, dy, dz, minAlpha?)`, which returns `[index, part, distance, x, y, z]`

A worker sort of a group takes `splatPartEnds` and `splatViewPlanes` into
`WebSplatSort.setParts` and `sortPlanesInto`.

A streamed SOG goes in with `addSplatStream(lodMetaJson, capacity?,
pixelSpacing?, maxShDegree?)`. Every `render` then updates it for its camera
and canvas. After a render, fetch the files `splatStreamWanted(handle)`
lists: the path comes from `splatStreamPath(handle, file)`, and the images
beside it from `WebScene.splatSogFiles(metaJson)`. Hand them over with
`splatStreamProvide(handle, file, names, bytes)`, or report a failure with
`splatStreamFailed`. `splatStreamState` reports what is drawn and loading.
The viewer streams when `?src=` names a `lod-meta.json`; `?capacity=` and
`?spacing=` set the options.

[`web/splats.html`](../web/splats.html) is a viewer: open a file, drop it on
the page, or link it with `?src=`. Drag to orbit, scroll to zoom. It adapts
its render scale to hold 30+ fps. `?backend=gl` forces WebGL2, `?scale=`
pins the scale, `?bench=<frames>` times an orbit (`&still=1` the GPU alone),
and `?cam=x,y,z,tx,ty,tz` fixes the camera.

```sh
SPLATS=1 WEBGL=1 SIMD=1 ./web/build.sh
python3 -m http.server -d web 8000   # then open /splats.html
```

WebGPU needs a secure context: from another machine over plain HTTP the page
runs on WebGL2.

## Limits and speed

The splats live in a `ShaderMaterial`'s storage, 16 floats a splat. At
wgpu's default 128 MiB binding that is about 2.1 million, and 2²⁴ is the
most in any case. The renderers ask for as large a binding as the adapter
allows (4 GiB on an M4 Pro). `SplatOptions::for_device(renderer.device())`
takes that limit, so the cap is 2²⁴, and `addSplats` uses the WebGPU
device's limit.
On WebGL2 the data comes from a float texture 2048 texels wide, read four
floats at a time (`s0x4`).

Drawing is bound by the pixels the splats cover, so the cheapest speed-up
is to cover fewer. `SplatOptions::max_std_dev` (default 3, as the reference
draws) cuts each quad short, and fades the falloff out at the cut so no rim
shows. `set_max_std_dev` changes it in place. On an M4 Pro at 2560×1440,
against the reference rasteriser:

| Max deviations | Horned lizard | Raccoons | PSNR, lizard / raccoons |
|---|---|---|---|
| 3 | 16–18 ms | 13–14 ms | 42.6 / 43.2 dB |
| 2.83 (√8) | 14.5 ms | 11.9 ms | 40.9 / 41.0 dB |
| 2.5 | 10.8 ms | 10.0 ms | 36.4 / 36.0 dB |
| 2 | 8.1 ms | 7.4 ms | 29.6 / 28.4 dB |

The viewer drops to 2.5 before it lowers its resolution, which costs more
detail for the time it saves, and `?reach=` sets it. Natively, a turning
camera re-sorts each frame (3–6 ms a million) on the thread that renders.
`sorter.sort_in_background(true)` moves the sort to a thread of its own, so
an orbiting frame costs what a still one does, with the order a frame
behind.

Measured in Chrome on an M4 Pro, a million splats: about 5 ms of CPU a frame
while the view turns, none while it is still; 18–24 ms a frame on WebGPU and
23–30 ms on WebGL2 at one pixel per CSS pixel, from close inside the scene.
`examples/splats.rs` renders a file (or a generated million) and, with
`SPLATS_BENCH=<frames>`, times the sort and the frame.
