# Path tracing

Part of the [threers](../README.md) documentation.

# Path tracing (`raytrace`)

`Renderer` draws a scene the way a GPU pipeline does: project the triangles,
shade each fragment from a fixed set of lights, approximate everything else.
Those approximations are what make it run at 60 fps and what make it wrong in
familiar ways — light does not bounce, a mirror cannot show what is behind the
camera, and a glass ball does not bend the room.

`RaytraceRenderer` answers the same question by simulating light transport. It
takes the **same `Scene`** — same materials, same lights, nothing authored twice.

```bash
cargo run --release --example path_trace     --features raytrace,parallel   # Cornell box, CPU
cargo run --release --example path_trace_gpu --features raytrace,parallel   # GPU, timed against the CPU
cargo run --release --example hdri_lighting  --features raytrace,parallel   # image-based lighting
```

```rust
use threers::raytrace::{RaytraceRenderer, RaytraceSettings};

let mut renderer = RaytraceRenderer::new(1920, 1080);
renderer.set_settings(RaytraceSettings::default().with_samples(256));
let rgba = renderer.render_to_rgba(&mut scene, &camera);   // same layout as HeadlessRenderer
std::fs::write("out.png", threers::encode_png(1920, 1080, &rgba))?;
```

Progressive, so a preview refines instead of appearing all at once — the scene is
flattened and its BVH built once, then samples are added to the same film:

```rust
renderer.prepare(&mut scene, &camera);
for _ in 0..20 {
    renderer.accumulate(8)?;
    let preview = renderer.resolve_rgba();   // sharper each time
}
```

**Backends.** `CpuBackend` is the reference — portable, wasm32 included, and the
definition of correct for the module. `gpu::GpuBackend` runs the same integrator
as a wgpu compute kernel over the same scene, and is selected by swapping one
argument:

```rust
use threers::raytrace::gpu::GpuBackend;
let backend = GpuBackend::headless()?;               // or ::with_device(device, queue)
let mut renderer = RaytraceRenderer::with_backend(1920, 1080, Box::new(backend));
```

The kernel is packed for throughput rather than convenience: the whole scene goes
into four storage buffers plus one texture atlas (WebGPU's baseline guarantees
only four storage buffers per stage, and bindless is a native-only
wgpu feature this kernel does not assume), so there is
one bind group for any scene; samples are traced in batches per dispatch, because
a single dispatch that runs for seconds trips the GPU watchdog on every platform;
the film accumulates on the device and is read back once, not once per batch; and
one invocation owns one pixel, so there are no atomics anywhere.

On an Apple M-series integrated GPU the `path_trace_gpu` example runs about
**7× faster** than the rayon-parallel CPU backend at identical settings, and the
two frames agree to four decimal places — which is what the CPU↔GPU test in the
suite checks, along with a white-furnace test on each.

**Ray-tracing hardware** (experimental). `GpuBackend::headless_hardware_rt()`
runs the same kernel with its two traversals answered by wgpu's ray queries
against hardware acceleration structures (a BLAS for the world-space
triangles and one per instanced geometry, a TLAS over them) instead of its
own BVH walk. On an AMD Radeon 780M (RADV, Vulkan) it renders what the BVH
path renders — the same converged mean, 3 pixels in 4096 a rounding apart,
glass, instances and cut-out shadows included (`tests/hardware_rt.rs`), and
the whole GPU suite passes on it (`THREERS_GPU_RT=1`) — but
is not faster there: 0.77× on 400 000 triangles. Discrete RTX hardware is
where it should pay, and is not measured yet. On Apple Silicon (wgpu 30,
macOS 27) it is refused: a one-triangle probe was right, but this kernel
rendered too dark (0.48 against 0.53, even at 1.3× the speed), and with
filtered shadow rays its first dispatch never returned, leaving the GPU busy
until a reboot. `THREERS_GPU_RT=1` puts every
headless backend on it, to run the whole GPU suite against it.

**Image-based lighting.** The usual way to light a realistic render is one
HDRI and no lights at all — `hdri_lighting` does exactly that: no
`DirectionalLight`, no `AmbientLight`, every shadow and highlight and bit of
fill coming out of `scene.environment`. Point it at a real `.hdr` with
`HDRI=studio.hdr`, or let it synthesise a sky with a sun four orders of
magnitude brighter than the blue around it.

```rust
let (pixels, w, h) = HdrLoader::parse_f32(&std::fs::read("studio.hdr")?)?;
scene.environment = Some(Arc::new(PmremGenerator::from_equirect_f32(&pixels, w, h, 256)));
settings.background = BackgroundMode::Environment;   // lit by it *and* seen behind
```

That needs three things to be right, and an HDRI is unforgiving about all
three: the full dynamic range has to reach the integrator (the 8-bit copy
`CubeTexture` keeps for display is Reinhard-compressed, and integrating it caps
the sky at about 1.0), the sun has to be importance-sampled, and the cube faces
have to be read in the orientation they were written in.

**Sampling.** Three strategies, all combined by the power heuristic so none is
trusted where it is poor: the BSDF's own lobes; the lights, including emissive
geometry; and the environment, by a 256×128 density built over its own
brightness.

**Portals and the sky.** A room lit through a window sees the environment
through a small hole, and sampling the whole sky wastes nearly every ray. A
`RectAreaLight` made a portal (`as_portal()`) and placed in the opening gives
no light of its own; it tells the tracer where the environment comes in, and
points inside sample the sky through it. The picture it settles on is the
same, in far fewer samples. A scene's `Sky` material lights the trace as an
environment without being baked first, and `extras::sky::sky_environment`
bakes one to a cube map for the rasteriser.

**Many lights.** Which light a shading point samples is chosen by a light tree
(`RaytraceSettings::light_tree`, on by default; Conty Estevez and Kulla 2018,
as Cycles): a tree over the point, spot and rect lights and the emitting
triangles, each node bounding its lights' positions, power and the directions
they emit in. From each point, a light is reached by choosing at every node
the child likely to give more there — nearer, brighter, facing it — and the
probability of that walk is recomputed for MIS when a BSDF ray hits an
emitter by itself. Directional lights stay outside it. Without it, analytic
lights were picked at random and emitters by their power alone, which in a
scene of thousands of lights sends nearly every shadow ray to one too far
away to matter: on five thousand point lights over a 200-unit city block the
tree's error is 7.6× lower at equal samples (about 58× fewer samples for the
same noise), and 2× on a denser scene of three hundred lights and a hundred
and fifty glowing tiles over a glossy floor. Converged, the two choices
render the same image (`tests/light_tree.rs`, both backends).

**Beams of rays.** The CPU backend traces the camera rays of eight neighbouring
pixels together (`RaytraceSettings::camera_beams`, on by default): they visit
nearly the same nodes of the BVH, so one walk serves them all, each box and
triangle tested against eight rays at once in SIMD. The image is the same to
the bit (`tests/ray_beams.rs`), ties between triangles included. Finding the
camera rays' hits takes 1.5 to 1.7× less time on an M4 Pro; a whole render
gains less, since bounces and shadow rays scatter and are still traced one by
one: 16 to 23 % with direct light only, 7 to 9 % at six bounces. The GPU kernel
traces the 64 pixels of a workgroup side by side, whatever the setting. (A
packet walk like the CPU's, four rays of a pixel to one traversal, was tried
there and was 4 to 18 % slower on a Radeon 780M: the GPU's own SIMD already
does that work.) To trace your own rays this way, a depth scan or a
picking grid, use `RaytraceScene::intersect_rays`, or `intersect_beam` with a
`RayBeam` of up to eight; rays next to each other should run close together.

Underneath all of them, the *numbers* are stratified rather than independent.
Nearly every decision a path makes is two-dimensional — a point on a light, a
direction off a BSDF, a point on the lens — and each one draws a pair from an
Owen-scrambled Sobol (0,2)-sequence, so sixteen samples of a pixel cover the
unit square evenly instead of clumping the way sixteen independent draws do.
Dimensions are allocated in a fixed block per bounce so that the same decision
draws the same dimension on every sample, which is what makes the stratification
worth anything. Measured against a converged reference: 1.5× lower RMS on a
plain area-light scene, 3× on one with an environment, a sun and an emitter —
the latter being roughly nine times the effective samples. That last one is not a refinement — an
HDRI puts most of its energy into a sun about 6·10⁻⁵ of the sphere across, which
a cosine-weighted direction finds roughly once in twenty thousand samples, so
without it an HDRI-lit render is white speckle that does not resolve at any
sample count you would wait for.

**Denoising.** Cycles uses OpenImageDenoise — a pretrained U-Net — which is
not something this crate can ship. What it *can* take from Cycles is the part
that makes any guided denoiser work, and that is how the guide passes are
built: the albedo and normal are not "whatever the first hit was". A mirror's
own colour and normal describe the mirror, not the image in it, and a glass
ball's describe neither the glass nor the room behind it. So the guides follow
the path through specular and transmissive surfaces, carrying their tint, until
they reach something rough enough to describe — Cycles' scheme, thresholds
included.

The reconstruction filter is edge-avoiding À-Trous, but the colour threshold is
the pixel's own accumulated variance rather than a constant: two estimates of
the same value differ by about their combined standard deviation, so dividing
by it asks "is this difference more than noise?" instead of comparing against a
number that is wrong at every sample count but one. Where a pixel has already
converged the filter stands down entirely — there is nothing left to remove and
a smooth gradient is all it could damage.

And the filter's parameters are **fitted, not guessed**. `denoise_fit` renders
a handful of scenes twice — 32 samples and 8192 — and searches the four widths
against that ground truth, judged on a held-out interior:

```bash
cargo run --release --example denoise_fit --features raytrace,parallel
```

Which was worth doing. The hand-picked values it replaced were worse on every
scene tried, and on a smooth area-lit one they were worse than not denoising at
all. Relative error on the held-out scene went 0.096 → 0.084, and on glass
beside rough metal 0.182 → 0.157. `DenoiseParams::fit` is public, so the same
can be done against your own content.

**A trained denoiser** (`--features learned-denoise`) sits beside the fitted
À-Trous filter. It is a U-Net over the same guides — colour, albedo, normal —
trained on pairs this renderer generates itself, so no corpus is collected and
no licence attaches to the result.

Measured against **the OpenImageDenoise library inside Blender.app**, driven at
the settings Cycles sets in `intern/cycles/integrator/denoiser_oidn_base.cpp`
(filter `RT`, hdr on, srgb off, quality `HIGH`) — so the comparison is with what
Blender actually ships, not an approximation of it:

| scored on | ours | Blender's OIDN | |
|---|---|---|---|
| renders of this repo's NEMA 17 and printer | **0.03545** (5.51×) | 0.03720 (5.25×) | 4.7% ahead |
| the furnace test | **0.0125** | 0.0132 | 5.2% ahead |
| Cornell box | 0.0558 | **0.0492** | 13.3% behind |
| Veach MIS | 0.1016 | **0.0919** | 10.6% behind |

Both directions are worth stating. On real machined geometry it is ahead of
what Cycles ships. On the classic demonstration scenes it is behind, and the
per-scene split says why: the training corpus had no tight saturated box and no
frame holding a pinpoint light beside a broad one. Those regimes are in the
generator now.

The **furnace test** is the row to keep. A grey sphere in a uniform emissive
environment must converge to exactly the environment's radiance — the
multiple-scattering series sums to one — so the correct answer is known in
closed form and any structure a denoiser draws there is *provably invented*.
Being ahead on that one says the filter hallucinates less, which is the property
a renderer actually wants and which none of the other numbers measure.

The forward pass is `raytrace::denoise_net`: plain Rust, no dependencies,
`wasm32` included. It is checked against the implementation that trained it
rather than by eye — worst per-pixel disagreement **0.000000**
(`examples/denoise_parity.rs`). Training lives in `rlx-denoise`, which is
GPL-3.0-only and is not linked by this crate.

**In a browser.** `wasm_denoise` splits the work into `plan` / `extract` /
`run` / `merge`, where only `run` is expensive and belongs on a worker; tiles
share no state, so N workers produce the same frame as one
(`tiling_a_frame_matches_denoising_it_whole` asserts exactly that). The module
docs carry the worker wiring.

Measured: ~0.7 s a 128×128 tile at the default widths on one core, ~1.1 s at
`wide`. Four times the parameters costs 1.6× the time, so the kernel is
memory-bound, not compute-bound. A 1080p frame is ~135 tiles, which across
eight workers is **12–19 seconds** — enough to denoise a finished render in the
browser, or to sharpen a progressive one between passes, and **not** an
interactive viewport on its own.

**On the GPU**, `raytrace::denoise_gpu::GpuDenoiser` runs the same network
as one compute kernel, twelve dispatches a tile, with pooling, upsampling
and the skip connections folded into how each convolution reads its input:
0.23 s for a 1080p frame at the wide preset on an M4 Pro (45× one core),
equal to the CPU pass to 2·10⁻⁶ (`tests/denoise_gpu.rs`).
`LearnedDenoiser::use_gpu` switches the renderer's learned denoiser to it,
and the `learned-denoise-gpu` feature does so by default;
`denoise_frame_async` runs it in a browser without blocking.

**Progressive denoising.** `render_progressive` traces in batches and denoises
the accumulated film after each, so a viewport shows a usable image from the
first sample rather than noise until the end — which is what Cycles does, and
Blender's default is to denoise from sample 1. Worth knowing what that buys: on
this content the denoiser at ~4 spp matches a raw render at ~110 spp, about 29×
fewer samples.

**Adaptive sampling** tracks each pixel's own standard error and stops it once
that falls below `adaptive_threshold` (1 % by default). Noise falls as
`1/sqrt(n)`, so the last halving of the error costs three quarters of the
render, and most of an image gets there long before its worst pixels do —
typically 10–40 % of the sample budget goes unspent for an image that is
indistinguishable. It does not bias anything: a pixel that stops early is still
the mean of its own samples, and the film divides by each pixel's own count.
The decision reads only what the pixel has accumulated, so an adaptive render is
still independent of how it was batched. On the CPU the saved samples are saved
time; on the GPU a workgroup runs until its slowest pixel, so the saving only
lands where whole tiles converge. `RaytraceSettings::final_quality()` turns it
off.

**Bounce limits.** `max_bounces` caps a path's length; inside it, as in
Cycles, `diffuse_max_bounces`, `glossy_max_bounces` and
`transmission_max_bounces` cap each kind of scattering (all unlimited by
default — `with_bounce_limits(diffuse, glossy, transmission)` sets them), and
`transparent_max_bounces` the alpha cut-outs a ray may pass, which are not
bounces at all. Transmission is the one glass needs: a solid pane is two, in
and out, so three panes in a row need six before the light behind them
arrives — five, and the pixel stays dark. `tests/glass_bounces.rs` holds both
backends to that, and checks a ray cast reports all six surfaces in order.

**What is simulated:** multi-bounce diffuse and glossy GI; the principled BSDF
(Lambert + anisotropic GGX + rough dielectric transmission + clearcoat + sheen
+ iridescence) with Kulla–Conty energy compensation; random-walk subsurface
scattering; emissive geometry as area lights; `Directional` / `Point` / `Spot`
lights, optionally with an angular or spherical size for soft shadows, and
`RectArea` lights as surfaces (below); `Ambient` and `Hemisphere` lights and
`scene.environment` as importance-sampled image-based lighting; a homogeneous
participating medium (`Scene::medium`), and smoke, fire and clouds as voxel
grids (`Scene::volumes`, below); alpha cutouts whose shadows are
cutout-shaped; Beer–Lambert absorption inside transmissive solids; RGB
dispersion; depth of field; motion blur.

**Spectral.** Transport is RGB by default. `RaytraceSettings::spectral`
makes it spectral, on both backends: each path carries three wavelengths (a
hero and two a third of the visible range on), every colour that enters is
turned into a smooth spectrum (Smits) and evaluated at them, and the result
goes back to RGB through the CIE 1931 matching functions — so dispersion
follows the hero wavelength exactly and metamers part under different
lights. In RGB mode, a smooth dispersive refraction still collapses its path
to one sampled wavelength, so crystal throws a continuous spectrum.

**Caustics by photon mapping.** `RaytraceSettings::caustic_photons` shoots
that many photons from the lights each pass, follows them through glass and
mirrors, and keeps those that land on a diffuse surface; camera paths gather
them there within a radius that shrinks pass by pass (progressive photon
mapping, Knaus and Zwicker), so the caustic sharpens as samples accumulate.
It is what renders a point light or the sun focused by glass, which a path
tracer cannot: under a point light, a glass ball's shadow returns 96 % of
the floor's light with photons (the rest is what the glass reflects) and
67 % without. Under a small area light, where both work, photons at 256
samples agree with an 8192-sample path-traced reference to 2 %
(`tests/caustics.rs`). The path tracer drops exactly the paths the photons
cover, so nothing is counted twice. CPU backend only, not in spectral mode;
biased at any sample count, consistent as passes accumulate.
`with_caustics` is the other route: path-space regularisation, cheaper and
blurrier.

**Displacement.** A displacement map moves vertices, so it shows only as
much detail as the mesh has. The path tracer splits displaced meshes until it
shows, crack-free, either to an edge length in the world
(`RaytraceSettings::displacement_edge`, also splitting where the map bends)
or to an edge length on screen (`dicing_rate`, in pixels, as Cycles's
adaptive subdivision): fine near the camera, coarse far from it, re-diced
when the camera moves. Instanced geometry, one mesh for copies at every
distance, uses the world edge length.

## Smoke, fire and clouds

`Scene::medium` is one density everywhere in a box. A plume of smoke is
thick in its core, wispy at its edges and empty around it, and a flame glows
where it is hot, not where it is dense. `Scene::volumes` holds those as
voxel grids (`grid_volume::GridVolume`), with Cycles's Principled Volume
parameters: a density grid and its scale, a scattering albedo and
anisotropy, and optionally a temperature grid in kelvin that glows as a
black body and a flame grid that glows with a colour. Each grid has its own
resolution; a transform places the unit cube they fill anywhere in the
scene, rotated or not.

```bash
cargo run --release --example volumes --features raytrace,parallel                 # a cloud and a fire
cargo run --release --example volumes --features raytrace,parallel -- explosion.vdb # any OpenVDB file
```

```rust
use threers::grid_volume::{GridVolume, VoxelGrid};

let density = VoxelGrid::from_fn([64, 64, 64], |p| cloud_shape(p));
scene.volumes.push(
    GridVolume::new(density, min_corner, max_corner, 12.0)   // extinction per unit at density 1
        .with_albedo(Vector3::new(0.99, 0.99, 0.99))
        .with_anisotropy(0.6),
);
```

**OpenVDB.** `loaders::vdb::VdbFile` reads the files Houdini, Blender and
EmberGen write, and writes them: float, double and half-float grids and
grids of vectors (velocity), uncompressed, zlib or Blosc (LZ4 or zlib), with
OpenVDB's active-mask compression, on any linear transform.
`file.volume(density_scale)` makes a `GridVolume` of the `density`,
`temperature` and `flame` grids; `file.grid(name)` and
`file.vector_grid(name)` give any one, sparse as stored (`VdbGrid`,
`VdbVectorGrid`: tiles and 8³ leaves). Grids of other types (integers,
points) are skipped and listed in `file.skipped`.

`file.write()` gives a file's bytes, single-precision and active-mask
compressed. `VdbFile::from_volume` makes one of a `GridVolume`,
`Fire::vdb` of a fire (`density`, `temperature`, `fuel` and `vel`),
`VdbGrid::from_dense` of any block of values, and
`VdbGrid::from_node_volume` of a geometry-nodes volume, a signed distance
as a level set; `to_node_volume` brings one back.

Both directions are held to OpenVDB 13: its files, a Blender smoke cache
among them, read voxel for voxel as it reads them, and the files written
here read by it to the same values (`tests/vdb_loader.rs`). The reader is
fuzzed with corrupt files: they are errors, never panics.

**How it is traced.** Delta tracking against a coarse grid of per-brick
maximum densities (8³ voxels a brick), walked by 3D DDA, so empty space costs
one step per brick and a thin wisp is not sampled at the density of the
core. Shadow rays use ratio tracking, which returns a fraction rather than
all or nothing. Emission is integrated over the bricks that can emit, in
front of the path's next event. Several volumes, and the homogeneous
medium, are independent processes along a ray, combined by taking the
earliest collision. All of it is unbiased, and runs the same on the CPU and
the GPU kernel. A constant grid renders the same as `Scene::medium`, and two
overlapping grids of half the density the same again, both to about 1 %
(`tests/grid_volumes.rs`). The two backends agree to 0.3 % on a fireball.

What is not there yet: volumes are not sampled as lights, so a fire lights
its surroundings only through paths that happen to hit it, as in Cycles; a
grid is made dense over its active bounds, four bytes a voxel of its
bounding box; and the raster renderers do not draw voxel volumes.

**Deep output.** `RaytraceRenderer::render_deep(scene, camera, samples)`
keeps every surface a pixel sees at its own depth (`raytrace::deep`): a
compositor slots other renders between them afterwards, and an edge pixel
keeps both its foreground and its background. Flattened, it is the flat
render over a transparent background for the same samples, to 3·10⁻⁷;
`DeepImage::encode_exr` writes an OpenEXR deep scanline file
(`tests/deep_exr.rs`).

**Distributed rendering.** Split one render's samples between machines or
processes: worker `k` of `n`, each tracing `s` samples, sets
`RaytraceSettings::sample_offset = k · s`, renders, and sends
`film_checkpoint().to_bytes()`; the head merges them with
`merge_film_checkpoint` and resolves. Each worker traces its own share of
the same stratified sequence, so the merge is the film one machine tracing
all `n · s` would make — to 5·10⁻⁷ (`tests/distributed_render.rs`). Sharing
by region instead works with `accumulate_region`.

**Network rendering** (`raytrace::farm`, not on wasm) is that with the
machines and the wires, as Cinema 4D's Team Render has it. A
`RenderClient` waits on a port; a `Farm` given the clients' addresses cuts
each frame's samples into shares, hands them to whichever client is free
(and traces some itself), and merges the films. There is no server in the
middle. A still is shared sample by sample, an animation frame by frame
(`Job::share(0)`).

```rust
use threers::raytrace::farm::{Farm, Job, Loaders, RenderClient, Shot};

// Both ends: how an asset of some kind becomes a scene at a time.
let loaders = Loaders::new().with("glb", |bytes, time| -> Result<Shot, String> { load(bytes, time) });

// On each machine that helps:
RenderClient::new(loaders.clone()).secret("studio").serve("0.0.0.0:7333")?;

// On the one that wants the picture:
let farm = Farm::new(loaders).secret("studio").client("10.0.0.12:7333").client("10.0.0.13:7333");
let still = farm.render(&Job::new("glb", bytes, 1920, 1080, 512), 0.0)?;   // still.hdr, still.film
farm.render_frames(&job.share(0), &times, |frame| save(frame))?;
```

The scene travels as an asset — the bytes of a file — that each end turns
into a `Shot` (scene, camera, settings) with the loader for its kind. A
client is sent an asset once and keeps it by its hash. A client that
fails or goes quiet (`patience`) loses its share to the others, and the
render finishes while any machine is left. Share `k` is the same samples
whoever traces it and films merge in sample order, so the picture is the
same bit for bit on one machine or ten, and within 10⁻⁴ of a single
renderer's (`tests/network_render.rs`). Clients trace without adaptive
sampling or denoising; the merged film is denoised once if the shot says
so. Every share loads and builds the scene's BVH on its client the first
time only for the asset, but starts a renderer of its own, so give a
heavy scene few, large shares.

`FarmServer` is a queue over a farm: `submit` jobs, each frame written as
`<name>_<frame>.exr`; `jobs`, `log`, `cancel`, `wait`; and `serve_http`
for a page that lists jobs and the farm's log, cancels them, and takes
uploads (`POST /submit?name=…&kind=…&samples=…&frames=0-47&fps=24` with
the asset as its body; `/status.json`). `cargo run --release --features
raytrace --example network_render -- client|render|queue` is a
command-line client, head and queue for `.glb` files. The secret keeps
stray clients out, not attackers: use it on networks you trust.

**OpenColorIO.** `threers::ocio::OcioConfig` loads a studio's
`config.ocio` and builds processors from a colour space to a display and
view (`display_view`) or to another space (`processor`), to grade a render
the way Blender, Nuke or Maya would. On Blender 5.1's own config, AgX,
Filmic, Standard, False Color, Khronos PBR Neutral and ACES 1.3 SDR on every
display, and every colour space, match PyOpenColorIO 2.5 (`tests/ocio.rs`);
ACES 2.0 and the ACES 1.1 HDR outputs are refused by name.

**Curves.** Line segments are traced as flat crossed ribbons unless
`RaytraceSettings::curves` is set; then each is a round tube met exactly
(`raytrace::curves`), round from every side and with a true silhouette
however thin. A `radius` attribute on the geometry gives each vertex its
thickness, so a strand can taper: `HairStrands::curve_geometry` writes
strands that way. Unlit line materials stay unlit; a lit material shades
the tube as the cylinder it is. Curves are on the CPU backend only: the
GPU kernel leaves them out and says so in its notes.

## Studio controls

What a product photographer does with a studio, the path tracer does with
the same scene — `cargo run --release --example product_shot --features
raytrace,parallel` puts it all together.

**Area lights are surfaces.** A `RectAreaLight` is traced as Cycles traces an
area light: a face a ray can hit. A mirror, chrome or glass shows it — the
strip of light running down a bottle is the reflection of a strip light, and
an analytic light that rays cannot hit leaves a perfect mirror black. It is
seen from its emitting side only, casts no shadow, and is not there from
behind. `shape: AreaShape::Ellipse` makes it a disc; `spread` narrows it as a
softbox's honeycomb grid does (full brightness down the axis, nothing past
half the angle); `map` shades its face — `textures::procedural::softbox_gradient`
gives a softbox's falloff, so a highlight fades instead of ending in a hard
edge. Each light is importance-sampled with the emitting meshes.

**Per-object options**, `Object3D::path_trace` (`PathTraceOptions`), apply to an
object and everything under it that sets none of its own:

- `visibility: RayVisibility` — which rays see it: `camera`, `diffuse`,
  `glossy`, `transmission`, `shadow`. A softbox or bounce card hidden from the
  camera still lights and reflects; a flag seen only by glossy rays cuts a
  reflection without shadowing; a prop with `shadow` off casts none. On a
  light the three lobe flags say what it feeds: `glossy` off is fill without a
  highlight, `diffuse` off a highlight alone.
- `shadow_catcher` — the camera sees through it to what is behind, darkened by
  the share of its direct light the rest of the scene takes. Over
  `BackgroundMode::Transparent` that is a black shadow with alpha, to lay over
  any plate; over a colour or an HDRI it is that, shadowed. Every other ray
  sees an ordinary surface, so the product still reflects the floor and gets
  its bounce. The shadow is the ratio of two direct-light estimates from the
  same samples — the scene in place, then only catchers in place — so the
  two are correlated and the ratio steadies quickly. Reflections of the
  product *in* the catcher are not kept.
- `holdout` — cut out where the camera sees it: alpha 0, no light.
- `light_linking: LightLinking` — on a light or an emitting mesh, the objects it
  lights (`receivers`) and the only ones that shadow it (`blockers`), by name
  or an ancestor's name, as light groups name them. Up to 32 distinct lists
  per scene.

A material drawn by objects with different options becomes one material slot
each, so the options cost nothing where they are not used, and the GPU kernel
needs no binding of its own for them.

**Looks and glare.** `RaytraceSettings::look` grades AgX with Blender's looks
(`AgxLook::MediumHighContrast` and the rest) — contrast about middle grey in
AgX's log encoding, then saturation, with Blender 5.1's numbers, checked
against its OpenColorIO. `glare: Some(Glare { .. })` adds a fog glow round
whatever is brighter than `threshold`, before the tone curve.
`PerspectiveCamera::focus_on(point)` sets the focus distance to a point's
depth along the view axis; with `f_stop` that is a real lens.

**Decals.** `PathTraceOptions::decals` lays pictures over an object's
surfaces as a layer of the surface, not geometry in front of it: where the
texture's alpha covers, its colour, `roughness` and `metalness` replace the
material's and the surface stops transmitting — a paper label on glass is
opaque. `Decal::label(texture, radius, y, height, arc)` wraps one round a
bottle (`DecalProjection::Cylindrical`), unstretched however far round it
goes; `DecalProjection::Planar` projects along a box. A decal never
flickers against its surface, because it is that surface.

**Nested dielectrics.** `PathTraceOptions::priority`: where two volumes
overlap, the higher priority one is what is there. Model a drink a little
larger than the inside of its glass and give the glass the higher priority:
the light crosses glass to liquid at 1.33 / 1.5, with no film of air
between. Every interface between two volumes refracts by their relative
index, priorities or not.

**Caustics.** `with_caustics(0.1)`: once a path has scattered diffusely,
glossy and refracting surfaces are treated as at least that rough
(Kaplanyan and Dachsbacher's path-space regularisation), so light sampling
can connect through them — the bright pattern under a glass converges, and
appears at all from a point light. Biased (softer than the true caustic),
off by default.

**Lens character.** `with_lens(LensEffects::subtle())`: barrel or pincushion
distortion, cos⁴ vignetting, lateral chromatic aberration and grain on the
film before the curve.

**Water.** `geometries::drop_physics::simulate_condensation` grows
condensation instead of scattering it — nucleation, diffusion-limited growth,
merging, and drops heavy enough for the slope running down and clearing a
track — and `drops_to_mesh` makes it irregular refracting caps.
`geometries::crown_splash` builds a frozen crown splash.

**Rounded edges, flakes, wear.** `PathTraceOptions::bevel` rounds the light
on a CAD model's razor edges, as Cycles's Bevel node does: a few probe rays
about each hit find the faces past an edge and blend their normals in.
`flakes: Some(Flakes { .. })` suspends metallic flakes under the clearcoat;
the coat is evaluated in its own frame, so it stays a sharp reflection while
each flake beneath it catches the light at its own angle. `wear: Some(Wear
{ .. })` wears edges through to bare metal and fills crevices with dirt,
from masks measured at each hit — how far the rounded normal turns, how much
short occlusion rays find — broken up by world-space noise.

**Animation and output.** `TemporalFilter` blends each frame of a sequence
with the last, reprojected through the film's positions and clamped to the
frame's own neighbourhood, so a turntable's noise settles instead of boiling.
`render_tiled` renders a print-size frame as independent patches through
the camera's view offset; `encode_frame` finishes the stitched frame so glare
and vignetting span it whole. `compositing::clipping_path` traces an alpha or
ID matte into a vector clipping path for retouchers.

**Measured materials and colour.** `PathTraceOptions::measured` takes a
MERL-format measured BRDF (`MeasuredBrdf::parse_merl`) in place of the
material — a captured paint or fabric as the instrument saw it. `view:
ViewTransform::Aces1SdrVideo` replaces the tone curve with ACES 1.0's SDR
output transform, matching OpenColorIO's to 1e-4. For print, `threers::icc`
reads a press profile and soft-proofs the frame through it, or paints what
the press cannot reach.

**The studio itself**, `extras::studio`: `cyclorama` (a floor that curves into
a wall, no horizon), `softbox` and `strip_light`, `Rig::three_point` and
`Rig::bottle` (named lights, aimed at the subject, exposed so a white card
facing the key reads about `key`), and `flag` / `bounce_card` (hidden from the
camera). `place_highlight` / `aim_highlight` light the way HDR Light Studio
does: pick where on the product the highlight should be and the light goes
where its reflection lands there. `turntable`, `Shot::every_aspect` (1:1,
4:5, 16:9, 9:16 without cropping the subject) and `render_batch` with
`Variant`s render every colourway through every framing; `reference_set`
puts a grey ball, a chrome ball and a ColorChecker in the frame for look
development. Surface wear — `textures::procedural::Imperfections` — bakes smudges,
fingerprints, scratches and dust into a tiling roughness map; a perfectly clean
surface is most of what makes a render look rendered. Materials with no physical reading —
`MeshNormalMaterial`, `MeshToonMaterial`, `ShaderMaterial` — are mapped to the
nearest surface that has one, and every such choice is listed in
`renderer.report().approximated` rather than made silently.

**Translucency and tinted coats.** `PhysicalMaterial::with_translucency(weight,
color)` sends that share of the diffuse light through a thin surface and out of
its far side — paper, a lampshade, a leaf, a label lit from behind — as glTF's
`KHR_materials_diffuse_transmission` does; it adds nothing (half translucent
paper puts half its light out of each side). The glTF loader reads that
extension, its factor and colour textures included, so a downloaded plant's
leaves glow when lit from behind. Some exports carry a viewer's default
translucency colour instead of the leaf's — every leaf tinted (1, 0.37, 0.3),
glowing salmon; `GltfOptions::translucency_from_base_color` takes the colour
from the base colour instead. `GltfOptions::max_texture_size` halves images
over a size as they decode (`GltfLoader::parse_glb_with_options`): a plant
pack's 4K–8K maps at 2048 are a quarter to a sixteenth of the memory. On the
GPU backend every texture shares one atlas of 8192² pages — the layers of a
texture array, as many as the texture budget allows (2 GiB, four pages, by
default; `GpuBackend::with_texture_budget`). Only when a scene's textures
would not fit in those are the largest halved until they do, rather than any
being dropped (`GpuBackend::report` notes how many). `with_clearcoat_tint(color)` makes
the coat a coloured lacquer: what passes through it is absorbed by
`tint^(1/cos)` each way, deeper at grazing angles, as Cycles's coat tint.

**The shadow terminator.** A smooth-shaded low-poly mesh lit from the side
steps its shadow line facet by facet: the shading normal says lit, the flat
triangle shadows it. `RaytraceSettings::shadow_terminator` (0.1, Cycles's
default; 0 is off) lifts each shadow ray near grazing off the facets onto the
curved surface the vertex normals describe (Hanika, *Hacking the Shadow
Terminator*, 2021) and lets that band be lit.

**IES profiles.** `PathTraceOptions::ies` on a point or spot light's object
gives it a real fixture's photometry (`lights::IesProfile::parse` reads
IESNA LM-63, type C): a downlight's scallops on a wall, a spot's hot centre
and soft skirt. The light's intensity is the profile's peak; its axis is a
spot's direction, or a point light's local −Y.

**Data passes.** Beside the light passes (`light_aovs`, light groups, mattes,
Cryptomatte) and the utility passes (`Z`, `Position`, `Normal`),
`RaytraceRenderer::data_passes` takes Cycles's data passes of the prepared
scene, anti-aliased: `AO`, `Shadow`, `UV`, `Vector` (motion since the last
camera move, in pixels), `IndexOB` (`PathTraceOptions::pass_index`),
`IndexMA`, `DiffCol`, `GlossCol`, `TransCol`, `Emit`, `Roughness`,
`Metallic` and `Mist`. `DataPasses::encode_exr` writes them all as layers of
one EXR under those names.
