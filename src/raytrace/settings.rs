//! Everything the tracer is told before it starts: how many samples, how deep
//! to follow a path, what the camera's lens does, and what an escaping ray sees.

use std::sync::atomic::{AtomicU64, Ordering};

use web_time::SystemTime;

use crate::core::Layers;
use crate::math::{AgxLook, ToneMapping};

/// How the film's linear light becomes a picture: by `tone_mapping` and
/// `look` (the default), or by a standard output transform in their place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ViewTransform {
    /// [`RaytraceSettings::tone_mapping`] with its [`AgxLook`].
    #[default]
    Curve,
    /// ACES 1.0's output transform for SDR video — the RRT and the
    /// Rec. 709 100-nit, dim-surround ODT — as a pipeline graded under
    /// "ACES 1.x sRGB" expects; held to OpenColorIO's built-in transform to
    /// 1e-4 ([`crate::math::aces::aces_1_sdr_video`]).
    Aces1SdrVideo,
}

/// What a camera ray that hits nothing returns.
///
/// three.js keeps `scene.background` and `scene.environment` separate — one is
/// what you see behind the subject, the other is what lights it — and so does
/// this. Changing the mode never changes the lighting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum BackgroundMode {
    /// `scene.background`, at `scene.background_alpha`.
    #[default]
    Color,
    /// `scene.environment`, so the reflections and the backdrop agree. Falls
    /// back to the colour when the scene has no environment.
    Environment,
    /// Alpha 0, no radiance — the subject on a clear plate, for compositing.
    Transparent,
}

/// Which quantity the film reports. The extra channels are the ones a denoiser
/// needs, and they are free: the tracer already knows all three at the first
/// hit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Aov {
    /// Path-traced radiance — the actual render.
    #[default]
    Beauty,
    /// Base colour at the first hit, unlit. Noise-free.
    Albedo,
    /// Shading normal at the first hit, mapped to `0.5 * n + 0.5`.
    Normal,
    /// Distance from the camera to the first hit, normalised over the scene's
    /// depth range.
    Depth,
}

impl Aov {
    pub fn label(self) -> &'static str {
        match self {
            Self::Beauty => "beauty",
            Self::Albedo => "albedo",
            Self::Normal => "normal",
            Self::Depth => "depth",
        }
    }
}

/// The most [`RaytraceSettings::light_groups`] a render keeps.
pub const MAX_LIGHT_GROUPS: usize = 8;
/// The most [`RaytraceSettings::mattes`] a render keeps.
pub const MAX_MATTES: usize = 8;

/// A light-path AOV: one part of the beauty pass, split by how the light got
/// to the camera, as V-Ray's and Cycles's render elements split it. The seven
/// sum to the beauty pass exactly, so each can be graded, denoised or have
/// its fireflies fixed on its own and the frame put back together.
///
/// *Direct* is light reaching the first surface the camera sees straight from
/// an emitter; *indirect* is everything that bounced on the way. Which lobe it
/// counts under is the first surface's: what its BSDF scattered towards the
/// camera — diffuse (with sheen and subsurface), glossy (specular and
/// clearcoat) or transmission.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LightAov {
    /// Emitters, the background and fog the camera sees directly.
    Emission,
    DiffuseDirect,
    DiffuseIndirect,
    GlossyDirect,
    GlossyIndirect,
    TransmissionDirect,
    TransmissionIndirect,
}

impl LightAov {
    /// Every one, in the order the film stores them.
    pub const ALL: [LightAov; 7] = [
        LightAov::Emission,
        LightAov::DiffuseDirect,
        LightAov::DiffuseIndirect,
        LightAov::GlossyDirect,
        LightAov::GlossyIndirect,
        LightAov::TransmissionDirect,
        LightAov::TransmissionIndirect,
    ];

    /// Its index in [`Self::ALL`].
    pub fn index(self) -> usize {
        self as usize
    }

    /// The layer name an EXR gets it under (Cycles's pass names).
    pub fn label(self) -> &'static str {
        match self {
            Self::Emission => "Emit",
            Self::DiffuseDirect => "DiffDir",
            Self::DiffuseIndirect => "DiffInd",
            Self::GlossyDirect => "GlossDir",
            Self::GlossyIndirect => "GlossInd",
            Self::TransmissionDirect => "TransDir",
            Self::TransmissionIndirect => "TransInd",
        }
    }
}

/// Path tracer configuration.
///
/// The defaults are a preview: 32 samples, 6 bounces, denoiser on. That
/// resolves a lit interior in seconds rather than minutes and is what you want
/// while framing a shot. For a final frame raise `samples_per_pixel` — noise
/// falls as `1/sqrt(n)`, so four times the samples is half the noise — and turn
/// the denoiser off if you would rather not have it smooth over fine detail.
#[derive(Debug, Clone)]
pub struct RaytraceSettings {
    /// Paths traced per pixel.
    pub samples_per_pixel: u32,
    /// Hard ceiling on path length. 0 gives direct camera visibility only (no
    /// shading at all); 1 is direct lighting; every step above that adds a
    /// bounce of indirect light.
    pub max_bounces: u32,
    /// Bounces taken before Russian roulette may kill a path. Roulette is
    /// unbiased but noisy, and killing paths that have barely started shows up
    /// as speckle in the shadows.
    pub min_bounces: u32,
    /// How many purely transparent surfaces (alpha < 1) a ray may pass through.
    /// These do not count as bounces — foliage cards would exhaust a path
    /// budget on the first leaf otherwise.
    pub transparent_max_bounces: u32,
    /// Per-kind limits inside `max_bounces`, as Cycles has them: how many
    /// times a path may scatter off a diffuse lobe, off a glossy one (mirror,
    /// rough specular, clear coat), and *through* a surface. A solid pane of
    /// glass is two transmissions, in and out, so glass seen through glass
    /// through glass needs six; too few and the far panes go black. All
    /// unlimited (`u32::MAX`) by default, which leaves `max_bounces` alone in
    /// charge.
    pub diffuse_max_bounces: u32,
    pub glossy_max_bounces: u32,
    pub transmission_max_bounces: u32,
    /// Ceiling on the radiance a single *indirect* sample may contribute. A
    /// path that finds a bright light through a near-specular chain lands a
    /// value thousands of times the mean, and one such sample is a permanent
    /// white dot. Clamping biases the result slightly darker in exchange for
    /// removing it. 0 disables.
    pub clamp_indirect: f32,
    /// Same, for directly-visible light. Usually left at 0: clamping direct
    /// light dims the lights themselves.
    pub clamp_direct: f32,
    /// How far a secondary ray is pushed off the surface it starts from, to
    /// stop it re-hitting that surface through floating-point error. In world
    /// units; raise it if a large scene shows shadow acne.
    pub ray_epsilon: f32,
    /// Seed for the sample sequence. Two renders with the same seed, settings
    /// and scene are identical, whatever the thread count.
    pub seed: u64,
    /// Applied when the film is converted to 8-bit. Path-traced output is
    /// genuinely high dynamic range, so [`ToneMapping::AcesFilmic`] is the
    /// default here — unlike the raster renderer, which defaults to none to
    /// match three.js.
    pub tone_mapping: ToneMapping,
    /// Linear exposure multiplier applied before the tone curve.
    pub exposure: f32,
    /// A look graded before the curve when `tone_mapping` is
    /// [`ToneMapping::AgX`] — Blender's AgX looks. Ignored by the others.
    pub look: AgxLook,
    /// Glow round what is brighter than white, added to the film before the
    /// tone curve ([`Glare`](super::Glare)). `None` (the default) for none.
    pub glare: Option<super::Glare>,
    /// The view transform from linear light to the picture
    /// ([`ViewTransform`]); exposure applies before it either way.
    pub view: ViewTransform,
    /// Distortion, vignetting, chromatic aberration and grain, applied to
    /// the film after glare and before the tone curve
    /// ([`LensEffects`](super::LensEffects)). All zero (the default) is none.
    pub lens: super::LensEffects,
    /// What a camera ray that escapes the scene returns.
    pub background: BackgroundMode,
    /// Multiplier on the environment map's contribution to lighting *and*
    /// background.
    pub environment_intensity: f32,
    /// Angular *radius* of every directional light's disc, in radians. 0 keeps
    /// them mathematically parallel and their shadows hard. The real sun is
    /// 0.00465; anything up to ~0.1 reads as an overcast sky.
    pub sun_angular_radius: f32,
    /// World-space radius given to every point and spot light, turning them
    /// from delta sources into spheres with penumbrae. 0 keeps them point-like.
    pub light_radius: f32,
    /// Lens radius in world units. 0 is a pinhole — everything in focus.
    pub aperture: f32,
    /// Distance to the focal plane. 0 focuses on whatever the centre of the
    /// frame hits, and on the far plane if that is nothing.
    pub focus_distance: f32,
    /// Stop sampling a pixel once its estimate's relative standard error falls
    /// below this. 0 disables, and every pixel takes the full budget.
    ///
    /// Noise falls as `1/sqrt(n)`, so the last halving of the error costs three
    /// quarters of the render — and most of an image reaches any given error
    /// long before its worst pixels do. Spending the budget where the number is
    /// still high is typically a third to a half off the wall clock for an
    /// image that is indistinguishable.
    ///
    /// The film divides by each pixel's own count, so a pixel that stops early
    /// is still the mean of its own samples — but the decision to stop is made
    /// from those samples, and light that arrives rarely and strongly (a
    /// subsurface walk through a thick object, a small light's caustic) can be
    /// missed by every sample a pixel took before it stopped: such light comes
    /// out too dark. A pixel that hit geometry and shows no variance is held to
    /// [`zero_variance_floor`](Self::zero_variance_floor) samples for this
    /// reason; for reference images use [`final_quality`](Self::final_quality),
    /// which does not sample adaptively.
    pub adaptive_threshold: f32,
    /// Samples a pixel must take before its error estimate is trusted. Below a
    /// dozen or so the sample variance is itself too noisy to threshold on, and
    /// a pixel that happened to draw similar values twice would stop
    /// immediately.
    pub adaptive_min_samples: u32,
    /// Run the AOV-guided denoiser over the accumulated film before output.
    pub denoise: bool,
    /// Which channel [`crate::raytrace::RaytraceRenderer::render_to_rgba`]
    /// writes. The AOVs are diagnostics — [`Aov::Beauty`] is the render.
    pub aov: Aov,
    /// Shutter interval as a fraction of the frame (`0..=1`). Each sample jitters
    /// the camera within this window for motion blur. `0` disables.
    pub motion_blur_shutter: f32,
    /// The order the CPU backend spends an adaptive batch in when
    /// [`Self::camera_beams`] is off: pixels at random rather than one after
    /// another. The film is the same either way, a pixel taking at most the
    /// batch's samples and stopping once converged, so beams and the GPU
    /// kernel ignore it. To put work only where noise remains, use
    /// [`super::RaytraceRenderer::accumulate_unconverged_tiles`].
    pub sample_redistribution: bool,
    /// Only lights whose layers intersect this mask are collected.
    pub light_layers: Layers,
    /// Attempt one refractive/reflection hop on shadow rays through glass, so
    /// caustic-like paths can reach diffuse surfaces (approximate, biased).
    pub caustic_glass_shadows: bool,
    /// Caustics by path-space regularisation (Kaplanyan and Dachsbacher
    /// 2013): once a path has scattered off something diffuse, every glossy
    /// and refracting surface it meets is treated as at least this rough. A
    /// mirror or a pane of glass seen from the floor then has a lobe a light
    /// sample can land in, so the light it focuses — the bright pattern
    /// under a glass, the glint off a ring onto the table — converges
    /// instead of staying as scattered fireflies, and does so from point
    /// lights too, which no unbiased path from a diffuse surface can find.
    /// Biased: the caustic is a little softer than the true one, more so the
    /// larger this is. 0.05–0.2 is the useful range; 0 (the default) is off
    /// and leaves the estimate unbiased.
    pub caustic_roughness: f32,
    /// Shadow-terminator geometry offset (Hanika, *Hacking the Shadow
    /// Terminator*, Ray Tracing Gems II, 2021, as Cycles's per-object
    /// "Geometry Offset"): a shadow ray from a smooth-shaded low-poly mesh
    /// leaves from the curved surface its vertex normals describe, not the
    /// flat triangle, so the light's terminator follows the smooth shading
    /// instead of stepping facet by facet. Applied to rays leaving within
    /// about this much (in `n·l`) of grazing; 0 is off. 0.1, the default, is
    /// Cycles's.
    pub shadow_terminator: f32,
    /// Keep what a shadow catcher reflects: the product's reflection in a
    /// glossy floor, and the light it bounces onto it, added over the plate
    /// with the shadow. Each camera sample at a catcher then either passes
    /// through (the shadow, as without this) or scatters off the catcher and
    /// counts only if it lands on a real object — never the sky or another
    /// catcher. Off by default: the catcher keeps only shadows.
    pub catcher_reflections: bool,
    /// Spectral light transport: each path carries three wavelengths (a
    /// hero and two a third of the visible range on), every colour that
    /// enters — surfaces, lights, the sky, absorption, fog — is turned into
    /// a smooth spectrum (Smits's method) and evaluated at them, and the
    /// result goes back to RGB through the CIE 1931 matching functions.
    /// What it changes: dispersion follows the hero wavelength exactly, and
    /// colours that only match under some light (metamers) stop matching
    /// under others, as they would in a photograph. Off by default, when
    /// transport is RGB; noisier by a little in saturated colours.
    pub spectral: bool,
    /// Pick lights by a light tree ([`super::light_tree`]): by how much each
    /// is likely to give the point being shaded — near, bright, facing it —
    /// rather than by its power alone (emitting meshes) or at random
    /// (analytic lights). What makes a scene with hundreds or thousands of
    /// lights render; on by default, as in Cycles. Off, the old global
    /// choice: the same image, with the noise of that choice.
    pub light_tree: bool,
    /// Trace line segments as round curves ([`super::curves`]): each a tube
    /// a ray meets exactly, `line_width` across or as thick as the
    /// geometry's `radius` attribute says at each vertex, round from every
    /// side and joined without gaps. Hair and fine wire are then what they
    /// are, at a box a segment and not a dozen triangles. Off by default:
    /// lines are then two crossed flat ribbons, as before. CPU backend
    /// only: the GPU kernel does not draw curves, and says so in its notes.
    pub curves: bool,
    /// Trace neighbouring pixels' camera rays together, eight to a beam
    /// ([`super::RayBeam`]), rather than one at a time. The image is the same
    /// either way; this is only how fast the first hit is found. The CPU
    /// backend's: the GPU always traces a workgroup's 64 pixels together.
    /// On by default, except on wasm
    /// built without SIMD, where a beam has nothing to run on.
    pub camera_beams: bool,
    /// Caustics by photon mapping ([`super::photons`]): photons shot from
    /// the lights each pass, through glass and mirrors onto what is behind
    /// them — the focused light a path tracer renders as speckle or, from a
    /// point light or the sun, not at all. 0 (the default) is off; 100 000
    /// to a million a pass is the usual range. Biased at any sample count
    /// and consistent as passes accumulate (the gather radius shrinks). CPU
    /// backend only, and not in spectral mode; [`Self::caustic_roughness`]
    /// should stay 0 beside it.
    pub caustic_photons: u32,
    /// Where this renderer's sample indices start: distributed rendering.
    /// Worker `k` of `n`, each tracing `s` samples, sets `k · s`; their films
    /// merged ([`super::RaytraceRenderer::merge_film_checkpoint`]) are then
    /// the film one machine tracing `n · s` would have made — the same
    /// stratified sequence, split, rather than `n` copies of its first `s`.
    pub sample_offset: u32,
    /// The photon gather radius of the first pass, world units; 0 picks one
    /// from the scene's size.
    pub caustic_photon_radius: f32,
    /// Displacement finer than the mesh: where a material has a
    /// `displacement_map`, split its geometry until the map's detail shows —
    /// edges at most eight times this long, and shorter where the surface
    /// bends more than a quarter of it between their ends (world units) —
    /// and displace it on the CPU with normals from the moved surface (see
    /// [`crate::geometries::tessellate_for_displacement`]). 0 (the default)
    /// moves the mesh's own vertices only, as the raster renderers do.
    pub displacement_edge: f32,
    /// Displacement diced by the view, as Cycles's adaptive subdivision: split
    /// a displaced mesh until each edge covers at most this many pixels from
    /// the camera — fine near it, coarse far away. What is off screen is
    /// diced as if it were on it (Cycles dices it coarser), bounded by the
    /// tessellator's four-million-triangle cap. Cycles's default is 1; 0
    /// (the default here) leaves it to `displacement_edge`. The scene is re-diced when the
    /// camera moves. Instanced geometry, shared by copies at many distances,
    /// keeps to `displacement_edge`.
    pub dicing_rate: f32,
    /// Light groups (Cycles's, V-Ray's light selects): one pass each for
    /// the light that came from the lights and emitting meshes with these
    /// object names — or under an object with one — direct and bounced, all
    /// lobes; read with
    /// [`crate::raytrace::RaytraceRenderer::resolve_light_group`]. So a key
    /// and a rim can be balanced after the render. At most
    /// [`MAX_LIGHT_GROUPS`]; light from nothing named (and the sky) is in
    /// none.
    pub light_groups: Vec<String>,
    /// ID mattes: for each of these object names, the share of each pixel's
    /// samples whose first visible surface belongs to that object or one
    /// under it — an antialiased matte to cut it out with in a compositor.
    /// Read with [`crate::raytrace::RaytraceRenderer::resolve_matte`]. At most
    /// [`MAX_MATTES`].
    pub mattes: Vec<String>,
    /// Accumulate the [`LightAov`]s beside the beauty pass (read them with
    /// [`crate::raytrace::RaytraceRenderer::resolve_light_aov`]). Off by
    /// default: they cost 84 bytes a pixel and a little time per sample.
    pub light_aovs: bool,
    /// Write the utility passes a compositor works with into
    /// [`crate::raytrace::RaytraceRenderer::encode_exr`]: `Z` (distance from
    /// the camera plane), `P` (world position) and `N` (world normal) as full
    /// floats, and `albedo`, all of the first visible surface. They come from
    /// what the film keeps for the denoiser anyway, so they cost nothing to
    /// render.
    pub utility_passes: bool,
    /// Accumulate Cryptomatte IDs: per pixel, which objects its samples
    /// first saw and how much of it each covers, by object (the nearest
    /// named object) and by asset (the outermost named one). Written into
    /// [`crate::raytrace::RaytraceRenderer::encode_exr`] as `CryptoObject00`…
    /// and `CryptoAsset00`… with their manifests, for a compositor's
    /// Cryptomatte node to pick mattes from after the render. 32 floats a
    /// pixel.
    pub cryptomatte: bool,
}

impl RaytraceSettings {
    /// What the film keeps beside the beauty pass for these settings.
    pub fn extra_layout(&self) -> super::film::ExtraLayout {
        super::film::ExtraLayout {
            light_aovs: self.light_aovs,
            light_groups: self.light_groups.len().min(MAX_LIGHT_GROUPS),
            mattes: self.mattes.len().min(MAX_MATTES),
            cryptomatte: self.cryptomatte,
            spectral: self.spectral,
        }
    }
}

impl Default for RaytraceSettings {
    fn default() -> Self {
        Self {
            samples_per_pixel: 32,
            max_bounces: 6,
            min_bounces: 3,
            transparent_max_bounces: 8,
            diffuse_max_bounces: u32::MAX,
            glossy_max_bounces: u32::MAX,
            transmission_max_bounces: u32::MAX,
            clamp_indirect: 10.0,
            clamp_direct: 0.0,
            ray_epsilon: 1e-4,
            seed: 0x5eed_1234_abcd_0001,
            tone_mapping: ToneMapping::AcesFilmic,
            exposure: 1.0,
            look: AgxLook::None,
            glare: None,
            view: ViewTransform::Curve,
            lens: super::LensEffects::default(),
            background: BackgroundMode::Color,
            environment_intensity: 1.0,
            sun_angular_radius: 0.0,
            light_radius: 0.0,
            aperture: 0.0,
            focus_distance: 0.0,
            adaptive_threshold: 0.01,
            adaptive_min_samples: 16,
            denoise: true,
            aov: Aov::Beauty,
            motion_blur_shutter: 0.0,
            sample_redistribution: true,
            light_layers: {
                let mut l = Layers::default();
                l.enable_all();
                l
            },
            caustic_glass_shadows: false,
            caustic_roughness: 0.0,
            shadow_terminator: 0.1,
            catcher_reflections: false,
            spectral: false,
            light_tree: true,
            curves: false,
            camera_beams: cfg!(any(not(target_arch = "wasm32"), target_feature = "simd128")),
            caustic_photons: 0,
            sample_offset: 0,
            caustic_photon_radius: 0.0,
            light_aovs: false,
            utility_passes: false,
            cryptomatte: false,
            displacement_edge: 0.0,
            dicing_rate: 0.0,
            light_groups: Vec::new(),
            mattes: Vec::new(),
        }
    }
}

impl RaytraceSettings {
    /// Fast and noisy — for framing, not for output.
    pub fn preview() -> Self {
        Self {
            samples_per_pixel: 16,
            max_bounces: 4,
            denoise: true,
            ..Self::default()
        }
    }

    /// Converged, denoiser off, no indirect clamp, every pixel taking its full
    /// budget: the reference image, and the one to compare against when you
    /// want to know what the approximations cost you.
    pub fn final_quality() -> Self {
        Self {
            samples_per_pixel: 512,
            max_bounces: 12,
            min_bounces: 4,
            clamp_indirect: 0.0,
            adaptive_threshold: 0.0,
            denoise: false,
            ..Self::default()
        }
    }

    /// Samples a pixel that hit geometry takes before zero variance counts as
    /// converged: a quarter of the budget, and at least four times
    /// [`adaptive_min_samples`](Self::adaptive_min_samples). Light that a
    /// pixel's samples catch one time in `k` is missed entirely by `n` of them
    /// with chance `e^{−n/k}`; a quarter of the budget keeps that small for
    /// anything the full budget would resolve, at the cost of more samples on
    /// pixels that are truly black.
    pub fn zero_variance_floor(&self) -> u32 {
        (self.samples_per_pixel / 4).max(self.adaptive_min_samples.max(2).saturating_mul(4))
    }

    pub fn with_samples(mut self, n: u32) -> Self {
        self.samples_per_pixel = n.max(1);
        self
    }

    /// Per-kind bounce limits: diffuse, glossy and transmission (see
    /// [`transmission_max_bounces`](Self::transmission_max_bounces)).
    pub fn with_bounce_limits(mut self, diffuse: u32, glossy: u32, transmission: u32) -> Self {
        self.diffuse_max_bounces = diffuse;
        self.glossy_max_bounces = glossy;
        self.transmission_max_bounces = transmission;
        self
    }

    pub fn with_bounces(mut self, n: u32) -> Self {
        self.max_bounces = n;
        self.min_bounces = self.min_bounces.min(n);
        self
    }

    pub fn with_background(mut self, mode: BackgroundMode) -> Self {
        self.background = mode;
        self
    }

    pub fn with_tone_mapping(mut self, mode: ToneMapping, exposure: f32) -> Self {
        self.tone_mapping = mode;
        self.exposure = exposure;
        self
    }

    /// Linear exposure multiplier applied before the tone curve.
    /// AgX with `look` — Blender's Filmic successor and its contrast looks,
    /// the usual grade for a product shot.
    pub fn with_agx_look(mut self, look: AgxLook) -> Self {
        self.tone_mapping = ToneMapping::AgX;
        self.look = look;
        self
    }

    /// With [`lens`](Self::lens) set.
    pub fn with_lens(mut self, lens: super::LensEffects) -> Self {
        self.lens = lens;
        self
    }

    /// With [`glare`](Self::glare) set.
    pub fn with_glare(mut self, glare: super::Glare) -> Self {
        self.glare = Some(glare);
        self
    }

    pub fn with_exposure(mut self, exposure: f32) -> Self {
        self.exposure = exposure.max(0.0);
        self
    }

    /// Depth of field. `aperture` is the lens radius in world units — larger
    /// blurs more — and `focus_distance` is where the plane of sharp focus
    /// sits.
    pub fn with_depth_of_field(mut self, aperture: f32, focus_distance: f32) -> Self {
        self.aperture = aperture.max(0.0);
        self.focus_distance = focus_distance.max(0.0);
        self
    }

    /// Stop pixels once their relative standard error drops below `threshold`.
    /// Pass 0 to give every pixel the full sample budget.
    pub fn with_adaptive(mut self, threshold: f32) -> Self {
        self.adaptive_threshold = threshold.max(0.0);
        self
    }

    pub fn with_denoise(mut self, on: bool) -> Self {
        self.denoise = on;
        self
    }

    pub fn with_seed(mut self, seed: u64) -> Self {
        self.seed = seed;
        self
    }

    /// Clamp indirect path throughput (`0` disables). Larger values allow more
    /// fireflies through; smaller values bias the image darker/smoother.
    pub fn with_clamp_indirect(mut self, clamp: f32) -> Self {
        self.clamp_indirect = clamp.max(0.0);
        self
    }

    pub fn with_clamp_direct(mut self, clamp: f32) -> Self {
        self.clamp_direct = clamp.max(0.0);
        self
    }

    /// Use an unpredictable sample sequence for this render.
    pub fn with_random_seed(self) -> Self {
        self.with_seed(Self::random_seed())
    }

    /// A fresh seed for one render. Quality of the randomness does not matter —
    /// only that successive calls differ.
    pub fn random_seed() -> u64 {
        static SALT: AtomicU64 = AtomicU64::new(0x5eed_0000_0000_0001);
        let t = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0);
        let n = SALT.fetch_add(1, Ordering::Relaxed);
        splitmix64(t ^ n.rotate_left(17))
    }

    /// Parse a seed from CLI or env: decimal integer, `0x…` hex, or `random`.
    pub fn parse_seed(s: &str) -> Option<u64> {
        let s = s.trim();
        if s.eq_ignore_ascii_case("random") {
            return Some(Self::random_seed());
        }
        if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
            return u64::from_str_radix(hex, 16).ok();
        }
        s.parse().ok()
    }

    pub fn with_aov(mut self, aov: Aov) -> Self {
        self.aov = aov;
        self
    }

    pub fn with_motion_blur(mut self, shutter: f32) -> Self {
        self.motion_blur_shutter = shutter.clamp(0.0, 1.0);
        self
    }

    pub fn with_light_layers(mut self, layers: Layers) -> Self {
        self.light_layers = layers;
        self
    }

    /// With [`caustic_roughness`](Self::caustic_roughness) set.
    pub fn with_caustics(mut self, roughness: f32) -> Self {
        self.caustic_roughness = roughness.max(0.0);
        self
    }

    pub fn with_caustic_glass_shadows(mut self, on: bool) -> Self {
        self.caustic_glass_shadows = on;
        self
    }

    pub fn with_sample_redistribution(mut self, on: bool) -> Self {
        self.sample_redistribution = on;
        self
    }

    pub fn with_adaptive_min_samples(mut self, n: u32) -> Self {
        self.adaptive_min_samples = n.max(1);
        self
    }

    /// Soft shadows: give directional lights an angular radius and point/spot
    /// lights a world-space one.
    pub fn with_soft_shadows(mut self, sun_angular_radius: f32, light_radius: f32) -> Self {
        self.sun_angular_radius = sun_angular_radius.max(0.0);
        self.light_radius = light_radius.max(0.0);
        self
    }
}

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E3779B97F4A7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D049BB133111EB);
    x ^ (x >> 31)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builders_compose() {
        let s = RaytraceSettings::default()
            .with_samples(64)
            .with_bounces(2)
            .with_depth_of_field(0.05, 7.0)
            .with_denoise(false);
        assert_eq!(s.samples_per_pixel, 64);
        assert_eq!(s.max_bounces, 2);
        // min_bounces must not outrun max_bounces, or roulette never runs.
        assert!(s.min_bounces <= s.max_bounces);
        assert_eq!(s.aperture, 0.05);
        assert!(!s.denoise);
    }

    #[test]
    fn zero_samples_is_clamped_up() {
        assert_eq!(
            RaytraceSettings::default()
                .with_samples(0)
                .samples_per_pixel,
            1
        );
    }

    #[test]
    fn final_quality_drops_every_approximation() {
        let s = RaytraceSettings::final_quality();
        assert_eq!(s.clamp_indirect, 0.0);
        assert_eq!(
            s.adaptive_threshold, 0.0,
            "a reference render must not stop early"
        );
        assert!(!s.denoise);
    }

    #[test]
    fn adaptive_can_be_turned_off() {
        assert_eq!(
            RaytraceSettings::default()
                .with_adaptive(0.0)
                .adaptive_threshold,
            0.0
        );
        assert!(RaytraceSettings::default().adaptive_threshold > 0.0);
    }

    #[test]
    fn parse_seed_accepts_random_and_integers() {
        assert!(RaytraceSettings::parse_seed("random").is_some());
        assert!(RaytraceSettings::parse_seed("RANDOM").is_some());
        assert_eq!(RaytraceSettings::parse_seed("42"), Some(42));
        assert_eq!(RaytraceSettings::parse_seed("0x2a"), Some(42));
    }

    #[test]
    fn random_seed_usually_changes() {
        let a = RaytraceSettings::random_seed();
        let b = RaytraceSettings::random_seed();
        assert_ne!(a, b);
    }
}
