//! The data passes a compositor reads beside the beauty — Cycles's view-layer
//! passes that are not light: ambient occlusion, the shadow ratio, UVs,
//! motion vectors, object and material indices, each lobe's colour,
//! emission, roughness, metalness and mist.
//!
//! They are properties of the first surface the camera sees, so they do not
//! need the path tracer's bounces or its backend: [`DataPasses::render`]
//! casts its own camera rays into the scene the renderer prepared, several a
//! pixel (anti-aliased, as Cycles's are — an edge pixel is the mean of what
//! its samples hit), on the CPU and in parallel. The light passes (direct,
//! indirect, by lobe) and light groups are the film's, as before
//! ([`super::LightAov`]); `Z`, `Position`, `Normal` and the denoiser's albedo
//! are [`super::UtilityPasses`].

use crate::math::{Vector2, Vector3};

use super::camera::RtCamera;
use super::integrator::{FirstHit, Integrator, Scratch};
use super::sampler::Rng;
use super::scene::RaytraceScene;
use super::settings::RaytraceSettings;

/// One data pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DataPass {
    /// The share of the hemisphere open within
    /// [`DataPassOptions::ao_distance`]: 1 open, 0 enclosed. `AO`.
    AmbientOcclusion,
    /// The direct light arriving over what would arrive with nothing in the
    /// way: 1 lit, 0 in full shadow. `Shadow`.
    Shadow,
    /// Texture coordinates, u and v in red and green. `UV`.
    Uv,
    /// Screen-space motion since the previous camera, in pixels, x right and
    /// y down, in red and green (Cycles's `Vector`, which a compositor's
    /// vector blur reads). Zero without a previous camera. `Vector`.
    Vector,
    /// The object's [`crate::core::PathTraceOptions::pass_index`]. `IndexOB`.
    ObjectIndex,
    /// The material slot, one number per distinct surface. `IndexMA`.
    MaterialIndex,
    /// What the diffuse lobe multiplies its light by. `DiffCol`.
    DiffuseColor,
    /// The specular reflectance at normal incidence. `GlossCol`.
    GlossyColor,
    /// What refraction and translucency multiply their light by. `TransCol`.
    TransmissionColor,
    /// Emitted radiance, unlit. `Emit`.
    Emission,
    /// Roughness, as the BSDF got it (maps applied). `Roughness`.
    Roughness,
    /// Metalness, likewise. `Metallic`.
    Metallic,
    /// Distance fog for compositing: 0 at [`DataPassOptions::mist_start`],
    /// 1 past `mist_start + mist_depth`, 1 for the background. `Mist`.
    Mist,
}

impl DataPass {
    /// Every one.
    pub const ALL: [DataPass; 13] = [
        DataPass::AmbientOcclusion,
        DataPass::Shadow,
        DataPass::Uv,
        DataPass::Vector,
        DataPass::ObjectIndex,
        DataPass::MaterialIndex,
        DataPass::DiffuseColor,
        DataPass::GlossyColor,
        DataPass::TransmissionColor,
        DataPass::Emission,
        DataPass::Roughness,
        DataPass::Metallic,
        DataPass::Mist,
    ];

    /// The layer name an EXR gets it under (Cycles's).
    pub fn label(self) -> &'static str {
        match self {
            Self::AmbientOcclusion => "AO",
            Self::Shadow => "Shadow",
            Self::Uv => "UV",
            Self::Vector => "Vector",
            Self::ObjectIndex => "IndexOB",
            Self::MaterialIndex => "IndexMA",
            Self::DiffuseColor => "DiffCol",
            Self::GlossyColor => "GlossCol",
            Self::TransmissionColor => "TransCol",
            Self::Emission => "Emit",
            Self::Roughness => "Roughness",
            Self::Metallic => "Metallic",
            Self::Mist => "Mist",
        }
    }

    /// The value at a hit, RGB; `None` is the background.
    fn value(self, hit: Option<&FirstHit>, motion: Vector2, options: &DataPassOptions) -> Vector3 {
        let grey = |v: f32| Vector3::new(v, v, v);
        let Some(h) = hit else {
            return match self {
                // Nothing in the way: open, unshadowed, all mist.
                Self::AmbientOcclusion | Self::Shadow | Self::Mist => grey(1.0),
                _ => Vector3::ZERO,
            };
        };
        match self {
            Self::AmbientOcclusion => grey(h.ao),
            Self::Shadow => grey(h.shadow),
            Self::Uv => Vector3::new(h.uv.x, h.uv.y, 0.0),
            Self::Vector => Vector3::new(motion.x, motion.y, 0.0),
            Self::ObjectIndex => grey(h.pass_index as f32),
            Self::MaterialIndex => grey(h.material as f32),
            Self::DiffuseColor => h.diffuse_color,
            Self::GlossyColor => h.glossy_color,
            Self::TransmissionColor => h.transmission_color,
            Self::Emission => h.emission,
            Self::Roughness => grey(h.roughness),
            Self::Metallic => grey(h.metallic),
            Self::Mist => grey(options.mist_falloff.apply(
                ((h.distance - options.mist_start) / options.mist_depth.max(1e-9)).clamp(0.0, 1.0),
            )),
        }
    }

    /// Whether a pixel's samples average (most), or keep the nearest
    /// sample's (indices, which mean nothing between two objects).
    fn averages(self) -> bool {
        !matches!(self, Self::ObjectIndex | Self::MaterialIndex)
    }
}

/// How mist thickens with distance, as Cycles's `Falloff`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MistFalloff {
    /// t²: thin near, closing in fast.
    #[default]
    Quadratic,
    Linear,
    /// √t: thick soon after the start.
    InverseQuadratic,
}

impl MistFalloff {
    fn apply(self, t: f32) -> f32 {
        match self {
            Self::Quadratic => t * t,
            Self::Linear => t,
            Self::InverseQuadratic => t.sqrt(),
        }
    }
}

/// How the data passes are taken.
#[derive(Debug, Clone, PartialEq)]
pub struct DataPassOptions {
    /// Camera rays a pixel, on a stratified grid (rounded down to a square).
    pub samples: u32,
    /// Ambient occlusion's reach, world units: geometry further than this
    /// does not occlude. Cycles's default is 1 m.
    pub ao_distance: f32,
    /// AO rays per camera ray.
    pub ao_rays: u32,
    /// Light samples per camera ray for the shadow pass (each samples every
    /// light once, and the emitters once).
    pub shadow_samples: u32,
    /// Where mist begins, and over how far it reaches full, world units.
    pub mist_start: f32,
    pub mist_depth: f32,
    pub mist_falloff: MistFalloff,
}

impl Default for DataPassOptions {
    fn default() -> Self {
        Self {
            samples: 16,
            ao_distance: 1.0,
            ao_rays: 8,
            shadow_samples: 4,
            mist_start: 5.0,
            mist_depth: 25.0,
            mist_falloff: MistFalloff::Quadratic,
        }
    }
}

/// Data passes for a frame: each linear RGBA, row by row from the top, alpha
/// the share of the pixel's samples that hit a surface.
#[derive(Debug, Clone)]
pub struct DataPasses {
    pub width: u32,
    pub height: u32,
    pub passes: Vec<(DataPass, Vec<f32>)>,
}

impl DataPasses {
    /// Take `passes` of the scene through `camera`, `width × height`.
    /// `previous` is the camera a frame earlier, for [`DataPass::Vector`].
    pub fn render(
        scene: &RaytraceScene,
        settings: &RaytraceSettings,
        camera: &RtCamera,
        previous: Option<&RtCamera>,
        width: u32,
        height: u32,
        passes: &[DataPass],
        options: &DataPassOptions,
    ) -> Self {
        let integrator = Integrator::new(scene, settings);
        let grid = (options.samples.max(1) as f32).sqrt().floor().max(1.0) as u32;
        let needs_ao = passes.contains(&DataPass::AmbientOcclusion);
        let needs_shadow = passes.contains(&DataPass::Shadow);
        let ao = if needs_ao {
            (options.ao_distance, options.ao_rays.max(1))
        } else {
            (0.0, 0)
        };
        let shadow = if needs_shadow {
            options.shadow_samples.max(1)
        } else {
            0
        };
        // Where a world point was a frame ago, in this frame's pixels.
        let view_proj = |c: &RtCamera| {
            c.inv_proj_matrix()
                .invert()
                .multiply(&c.inv_view_matrix().invert())
        };
        let previous_view_proj = previous.map(view_proj);
        let current_view_proj = view_proj(camera);
        let to_pixel = |vp: &crate::math::Matrix4, p: Vector3| {
            let c = p.apply_matrix4(vp);
            Vector2::new(
                (c.x * 0.5 + 0.5) * width as f32,
                (0.5 - c.y * 0.5) * height as f32,
            )
        };

        let n = passes.len();
        let row = |y: u32, scratch: &mut Scratch| -> Vec<f32> {
            let mut out = vec![0.0f32; width as usize * n * 4];
            for x in 0..width {
                let mut sums = vec![Vector3::ZERO; n];
                let mut nearest: Option<(f32, FirstHit)> = None;
                let mut hits = 0u32;
                let mut rng = Rng::for_sample(x, y, 0, settings.seed ^ 0xda7a);
                for k in 0..grid * grid {
                    let jitter = (
                        ((k % grid) as f32 + rng.next_f32()) / grid as f32,
                        ((k / grid) as f32 + rng.next_f32()) / grid as f32,
                    );
                    let (o, d) = camera.pixel_ray(x, y, width, height, jitter, (0.5, 0.5), 0.5);
                    let hit = integrator.first_hit(o, d, ao, shadow, &mut rng, scratch);
                    let motion = match (&hit, &previous_view_proj) {
                        (Some(h), Some(prev)) => {
                            to_pixel(&current_view_proj, h.position) - to_pixel(prev, h.position)
                        }
                        _ => Vector2::ZERO,
                    };
                    for (s, pass) in sums.iter_mut().zip(passes) {
                        *s = *s + pass.value(hit.as_ref(), motion, options);
                    }
                    if let Some(h) = hit {
                        hits += 1;
                        if nearest.is_none_or(|(t, _)| h.distance < t) {
                            nearest = Some((h.distance, h));
                        }
                    }
                }
                let count = (grid * grid) as f32;
                for (i, pass) in passes.iter().enumerate() {
                    let v = if pass.averages() {
                        sums[i] * (1.0 / count)
                    } else {
                        pass.value(nearest.as_ref().map(|(_, h)| h), Vector2::ZERO, options)
                    };
                    let at = (i * width as usize + x as usize) * 4;
                    out[at..at + 4].copy_from_slice(&[v.x, v.y, v.z, hits as f32 / count]);
                }
            }
            out
        };

        #[cfg(feature = "parallel")]
        let rows: Vec<Vec<f32>> = {
            use rayon::prelude::*;
            (0..height)
                .into_par_iter()
                .map_init(Scratch::default, |scratch, y| row(y, scratch))
                .collect()
        };
        #[cfg(not(feature = "parallel"))]
        let rows: Vec<Vec<f32>> = {
            let mut scratch = Scratch::default();
            (0..height).map(|y| row(y, &mut scratch)).collect()
        };

        let row_floats = width as usize * 4;
        let passes = passes
            .iter()
            .enumerate()
            .map(|(i, &pass)| {
                let mut image = Vec::with_capacity(row_floats * height as usize);
                for r in &rows {
                    image.extend_from_slice(&r[i * row_floats..(i + 1) * row_floats]);
                }
                (pass, image)
            })
            .collect();
        Self {
            width,
            height,
            passes,
        }
    }

    /// One pass's image, if taken.
    pub fn get(&self, pass: DataPass) -> Option<&[f32]> {
        self.passes
            .iter()
            .find(|(p, _)| *p == pass)
            .map(|(_, v)| v.as_slice())
    }

    /// Every pass as a layer of one EXR, under its Cycles name.
    pub fn encode_exr(&self) -> Result<Vec<u8>, String> {
        let layers: Vec<(&str, &[f32])> = self
            .passes
            .iter()
            .map(|(p, v)| (p.label(), v.as_slice()))
            .collect();
        super::encode_exr_layers(self.width, self.height, &layers)
    }
}
