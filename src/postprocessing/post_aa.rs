//! Morphological antialiasing over a finished frame: FXAA and SMAA as filters
//! on a texture, outside an [`EffectComposer`](super::EffectComposer).
//!
//! The composer's [`SmaaPass`](super::SmaaPass) and `FXAAShader` pass run
//! inside a chain that drew the scene itself. A headless frame is already
//! drawn — and possibly multisampled, supersampled and accumulated — so these
//! take the texture it ended in and rewrite it in place, with the same kernels
//! and SMAA tables the passes use.
//!
//! Neither draws the scene: the cost is a few full-screen passes at the
//! texture's size, the same on 20 meshes as on 20,000.

use super::context::kinds;
use super::target::{ensure, Target, INTERMEDIATE_FORMAT};
use super::PostBackend;
use crate::renderer::{PostFxNoise, PostFxOp, PostFxOutput, Renderer};

/// Which filter [`PostAaFilter::apply`] runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PostAa {
    /// Leave the frame alone.
    #[default]
    None,
    /// FXAA 3.11 (three.js `FXAAShader`): one pass, blurs along luma edges.
    Fxaa,
    /// SMAA 1x (three.js `SMAAPass`): edge detection, blending weights from
    /// the area and search tables, neighbourhood blend. Three passes; keeps
    /// texture detail FXAA softens.
    Smaa,
    /// Intel's CMAA2 2.3 (Conservative Morphological AA), ported from its
    /// HLSL: compute passes that blend only what they are confident is a
    /// jagged edge — L shapes and long Z lines — and leave text and texture
    /// detail alone. Needs compute and storage textures (not WebGL2); 8-bit
    /// frames only.
    Cmaa2,
}

/// The scratch targets a [`PostAa`] filter needs, kept between frames.
#[derive(Debug, Default)]
pub struct PostAaFilter {
    /// The frame copied out, which the filter reads.
    src: Option<Target>,
    /// What the filter writes, copied back over the frame.
    out: Option<Target>,
    edges: Option<Target>,
    weights: Option<Target>,
    area: Option<Target>,
    search: Option<Target>,
    /// CMAA2's pipelines and working storage; `Some(None)` once the device
    /// turned out not to run it.
    cmaa2: Option<Option<super::cmaa2::Cmaa2>>,
}

impl std::fmt::Debug for super::cmaa2::Cmaa2 {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Cmaa2")
    }
}

impl PostAaFilter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Run `method` over `texture` in place.
    ///
    /// `texture` must be `COPY_SRC | COPY_DST` in an 8-bit RGBA format or
    /// `Rgba16Float`; anything else is left as it is and `false` returned.
    /// SMAA reads and writes through the targets' sRGB views, as the
    /// composer does, so it works on linear values; FXAA works on the stored
    /// bytes, as three.js runs it over a canvas. A flat area comes back byte
    /// for byte either way.
    pub fn apply(
        &mut self,
        renderer: &mut Renderer,
        method: PostAa,
        texture: &wgpu::Texture,
    ) -> bool {
        if method == PostAa::None {
            return true;
        }
        let format = match texture.format() {
            wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Rgba8UnormSrgb => {
                wgpu::TextureFormat::Rgba8Unorm
            }
            wgpu::TextureFormat::Rgba16Float => wgpu::TextureFormat::Rgba16Float,
            _ => return false,
        };
        if method == PostAa::Cmaa2 {
            let device = renderer.device_arc();
            let queue = renderer.queue_arc();
            let cmaa2 = self
                .cmaa2
                .get_or_insert_with(|| super::cmaa2::Cmaa2::new(&device));
            return match cmaa2 {
                Some(c) => c.apply(&device, &queue, texture),
                None => {
                    static SAID: std::sync::Once = std::sync::Once::new();
                    SAID.call_once(|| {
                        eprintln!("threers: CMAA2 needs compute storage this device lacks; skipped")
                    });
                    false
                }
            };
        }
        if method == PostAa::Fxaa {
            // On the stored bytes, as three.js runs FXAA over its canvas: the
            // renderer's own fallback FXAA already does that. Through these
            // targets it would read linear values, and an edge that was
            // already antialiased came back with a dark rim inside it.
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            renderer.fxaa_texture(texture, &view);
            return true;
        }
        let (w, h) = (texture.width(), texture.height());
        let src = ensure(&mut self.src, renderer, w, h, format);
        let out = ensure(&mut self.out, renderer, w, h, format);
        copy(renderer, texture, &src.render_target().color_texture);
        match method {
            PostAa::None => {}
            PostAa::Fxaa | PostAa::Cmaa2 => unreachable!("handled above"),
            PostAa::Smaa => {
                if self.area.is_none() || self.search.is_none() {
                    let (aw, ah, area, sw, sh, search) = super::passes::smaa_tables();
                    let a = ensure(&mut self.area, renderer, *aw, *ah, INTERMEDIATE_FORMAT);
                    PostBackend::upload_render_target_f16(renderer, a.id(), area);
                    let s = ensure(&mut self.search, renderer, *sw, *sh, INTERMEDIATE_FORMAT);
                    PostBackend::upload_render_target_f16(renderer, s.id(), search);
                }
                let (Some(area), Some(search)) = (self.area.clone(), self.search.clone()) else {
                    return false;
                };
                let edges = ensure(&mut self.edges, renderer, w, h, INTERMEDIATE_FORMAT);
                let weights = ensure(&mut self.weights, renderer, w, h, INTERMEDIATE_FORMAT);
                renderer.run_postfx(
                    &PostFxOp::new(kinds::SMAA_EDGES, src.id()),
                    PostFxOutput::Target(edges.id()),
                );
                let mut op = PostFxOp::new(kinds::SMAA_WEIGHTS, edges.id());
                op.depth = area.id();
                op.linear_aux = true;
                op.noise = PostFxNoise::Color(search.id());
                renderer.run_postfx(&op, PostFxOutput::Target(weights.id()));
                let mut op = PostFxOp::new(kinds::SMAA_BLEND, src.id());
                op.normal = weights.id();
                renderer.run_postfx(&op, PostFxOutput::Target(out.id()));
            }
        }
        copy(renderer, &out.render_target().color_texture, texture);
        true
    }
}

/// Copy all of `from` over `to`: the same size, formats differing at most in
/// their sRGB suffix.
fn copy(renderer: &Renderer, from: &wgpu::Texture, to: &wgpu::Texture) {
    let device = renderer.device_arc();
    let queue = renderer.queue_arc();
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("threers post aa copy"),
    });
    enc.copy_texture_to_texture(from.as_image_copy(), to.as_image_copy(), from.size());
    queue.submit(Some(enc.finish()));
}
