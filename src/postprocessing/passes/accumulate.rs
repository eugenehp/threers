//! AccumulatePass, threers's own: progressive rendering — one jittered
//! sample of the scene a frame, averaged into a 32-bit float mean for as
//! long as nothing moves.

use super::basic::{out, Uniforms};
use super::common::one_scene;
use crate::math::Color;
use crate::postprocessing::context::{kinds, Dest, Fx, PassContext, SceneDraw};
use crate::postprocessing::params::ParamValue;
use crate::postprocessing::pass::{pass_common, Pass, PassState};
use crate::postprocessing::target::{ensure, Target, INTERMEDIATE_FORMAT};
use crate::renderer::PostFxBlend;

/// The radical inverse of `i` in `base`: the Halton sequence.
fn halton(mut i: u32, base: u32) -> f32 {
    let (mut f, mut r) = (1.0f32, 0.0f32);
    while i > 0 {
        f /= base as f32;
        r += f * (i % base) as f32;
        i /= base;
    }
    r
}

const MEAN_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Float;

/// How far (relative) a camera matrix element may drift from where the mean
/// began before `autoReset` starts over: about a hundredth of a pixel's
/// angle at 1080p.
const CAMERA_TOLERANCE: f32 = 1e-5;

const MEAN_WGSL: &str = r#"
@group(0) @binding(0) var sample_tex: texture_2d<f32>;
@group(0) @binding(1) var mean_tex: texture_2d<f32>;
@group(0) @binding(2) var<uniform> weight: vec4<f32>;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

// mean += (sample − mean) / n. A sample that is not finite leaves the
// mean as it was rather than poisoning every later frame.
@fragment
fn add(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let c = vec2<u32>(pos.xy);
    let s = textureLoad(sample_tex, c, 0);
    let m = textureLoad(mean_tex, c, 0);
    let finite = all(abs(s) < vec4<f32>(3.0e38));
    return select(m, m + (s - m) * weight.x, finite);
}

@fragment
fn resolve(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    return textureLoad(mean_tex, vec2<u32>(pos.xy), 0);
}
"#;

struct MeanGpu {
    size: (u32, u32),
    views: [wgpu::TextureView; 2],
    layout: wgpu::BindGroupLayout,
    add: wgpu::RenderPipeline,
    resolve: wgpu::RenderPipeline,
    /// One weight buffer per pipeline: the add and the resolve are recorded
    /// in one encoder, and `write_buffer` lands before the whole submit.
    weight: wgpu::Buffer,
    zero: wgpu::Buffer,
}

impl std::fmt::Debug for MeanGpu {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MeanGpu").field("size", &self.size).finish()
    }
}

impl MeanGpu {
    fn new(device: &wgpu::Device, (w, h): (u32, u32)) -> Self {
        let view = |label| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width: w,
                        height: h,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: MEAN_FORMAT,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
                .create_view(&Default::default())
        };
        let texture = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("threers accumulate pass"),
            entries: &[
                texture(0),
                texture(1),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(16),
                    },
                    count: None,
                },
            ],
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("threers accumulate pass"),
            source: wgpu::ShaderSource::Wgsl(MEAN_WGSL.into()),
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("threers accumulate pass"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |entry: &str, format| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("threers accumulate pass"),
                layout: Some(&pl),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let buffer = |label| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: 16,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        Self {
            size: (w, h),
            views: [
                view("threers accumulate mean a"),
                view("threers accumulate mean b"),
            ],
            add: pipeline("add", MEAN_FORMAT),
            resolve: pipeline("resolve", INTERMEDIATE_FORMAT),
            layout,
            weight: buffer("threers accumulate weight"),
            zero: buffer("threers accumulate resolve"),
        }
    }

    fn bind(
        &self,
        device: &wgpu::Device,
        sample: &wgpu::TextureView,
        mean: &wgpu::TextureView,
        weight: &wgpu::Buffer,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("threers accumulate pass"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(sample),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(mean),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: weight.as_entire_binding(),
                },
            ],
        })
    }

    /// Fold `sample` in as sample `n` (1-based) — reading mean `from`,
    /// writing the other — and resolve the new mean into `out`.
    fn step(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        sample: Option<&wgpu::TextureView>,
        n: u32,
        from: usize,
        out: &wgpu::TextureView,
    ) {
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("threers accumulate pass"),
        });
        let draw = |enc: &mut wgpu::CommandEncoder,
                    pipeline: &wgpu::RenderPipeline,
                    bind: &wgpu::BindGroup,
                    target: &wgpu::TextureView| {
            let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("threers accumulate pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            rp.set_pipeline(pipeline);
            rp.set_bind_group(0, bind, &[]);
            rp.draw(0..3, 0..1);
        };
        let mut mean = from;
        if let Some(sample) = sample {
            let w = 1.0 / n.max(1) as f32;
            let mut bytes = [0u8; 16];
            bytes[..4].copy_from_slice(&w.to_le_bytes());
            queue.write_buffer(&self.weight, 0, &bytes);
            let bind = self.bind(device, sample, &self.views[from], &self.weight);
            draw(&mut enc, &self.add, &bind, &self.views[1 - from]);
            mean = 1 - from;
        }
        // The resolve reads only the mean; the sample slot needs a view
        // that is not the attachment, and the other mean is one.
        let bind = self.bind(device, &self.views[1 - mean], &self.views[mean], &self.zero);
        draw(&mut enc, &self.resolve, &bind, out);
        queue.submit([enc.finish()]);
    }
}

/// Progressive rendering, threers's own, in place of a RenderPass: the
/// scene drawn once a frame, `jitter`ed a sub-pixel off (a Halton (2, 3)
/// sequence), and averaged into a mean kept in 32-bit floats, so it goes on
/// converging past the thousands of samples where a half-float history
/// stops changing. Whatever else varies per frame — a shader's own random
/// numbers, a camera moved within a shutter interval, a lens sampled over
/// its aperture — averages out too: motion blur and depth of field, by
/// sampling. `samples` (read-only) counts what is in the mean; at
/// `maxSamples` (0: no limit) it stops drawing the scene and holds the
/// image. With `autoReset` it starts over when the camera moves or its
/// projection changes; anything else that changes the picture calls
/// `reset()`. The output is the mean, linear, before tone mapping. On WebGPU
/// and native wgpu the mean is updated by its own pipelines, which skip a
/// sample that is not finite; on the Metal backend, through the post-fx
/// shader into 32-bit targets, without that check.
#[derive(Debug)]
pub struct AccumulatePass {
    pub state: PassState,
    pub scene: usize,
    pub camera: usize,
    pub props: Uniforms,
    samples: u32,
    which: usize,
    last_camera: Option<[f32; 32]>,
    frame: Option<Target>,
    out: Option<Target>,
    gpu: Option<MeanGpu>,
    /// The mean on a backend without raw wgpu (Metal): two 32-bit targets
    /// in turn, updated through the post-fx shader.
    means: [Option<Target>; 2],
}

impl AccumulatePass {
    pub fn new(scene: usize, camera: usize) -> Self {
        use ParamValue::*;
        Self {
            state: PassState::default(),
            scene,
            camera,
            props: Uniforms::from_defaults(vec![
                ("jitter", Bool(true)),
                ("maxSamples", Int(0)),
                ("autoReset", Bool(true)),
            ]),
            samples: 0,
            which: 0,
            last_camera: None,
            frame: None,
            out: None,
            gpu: None,
            means: [None, None],
        }
    }

    /// Start over: the next frame is the mean's first sample.
    pub fn reset(&mut self) {
        self.samples = 0;
    }

    /// How many samples the mean holds.
    pub fn samples(&self) -> u32 {
        self.samples
    }

    /// The mean as of the last frame: linear, half-float, the composer's
    /// size. `None` before the first frame.
    pub fn output(&self) -> Option<&Target> {
        self.out.as_ref()
    }

    /// The sub-pixel offset of sample `i`, in pixels, centred on 0.
    pub fn jitter(i: u32) -> (f32, f32) {
        (halton(i + 1, 2) - 0.5, halton(i + 1, 3) - 0.5)
    }
}

impl Pass for AccumulatePass {
    pass_common!("AccumulatePass");
    one_scene!();

    fn params(&self) -> Vec<crate::postprocessing::ParamInfo> {
        let mut p = super::common::prop_infos(&self.props);
        p.push(crate::postprocessing::ParamInfo::prop(
            "samples",
            crate::postprocessing::ParamKind::Int,
        ));
        p
    }

    fn get(&self, name: &str) -> Option<ParamValue> {
        if name == "samples" {
            return Some(ParamValue::Int(self.samples as i32));
        }
        self.props.0.get(name).cloned()
    }

    fn set(&mut self, name: &str, value: ParamValue) -> bool {
        // `samples` is read-only; assigning 0 is a reset.
        if name == "samples" {
            if value.as_f32() == Some(0.0) {
                self.reset();
            }
            return value.as_f32().is_some();
        }
        self.props.set(name, value)
    }

    fn set_size(&mut self, _width: u32, _height: u32) {
        self.reset();
    }

    fn render(
        &mut self,
        ctx: &mut PassContext<'_, '_>,
        write: &Target,
        read: &Target,
        _d: f32,
        _m: bool,
    ) {
        let (w, h) = read.size();
        let (scene, camera) = (self.scene, self.camera);
        let draw = move |jitter: Option<(f32, f32)>| SceneDraw {
            scene,
            camera,
            view_offset: jitter,
            ..SceneDraw::default()
        };
        // Against the camera when the mean began, within a tolerance: damped
        // controls creep by ever smaller amounts long after they look still,
        // and an exact comparison would never let a still begin.
        if let Some(cam) = ctx
            .camera(self.camera)
            .filter(|_| self.props.b("autoReset"))
        {
            let mut now = [0.0f32; 32];
            now[..16].copy_from_slice(&cam.view_matrix().elements);
            now[16..].copy_from_slice(&cam.projection_matrix().elements);
            let moved = self.last_camera.is_none_or(|then| {
                then.iter()
                    .zip(&now)
                    .any(|(a, b)| (a - b).abs() > CAMERA_TOLERANCE * (1.0 + a.abs()))
            });
            if moved {
                self.last_camera = Some(now);
                self.reset();
            }
        }
        let max = self.props.f("maxSamples").round().max(0.0) as u32;
        let more = max == 0 || self.samples < max;
        let out_t = ctx.target(&mut self.out, w, h);
        let frame = ctx.target(&mut self.frame, w, h);
        if more {
            let jitter = self.props.b("jitter").then(|| Self::jitter(self.samples));
            ctx.render_scene(Dest::Target(&frame), &draw(jitter));
        }
        if ctx.renderer.wgpu().is_none() {
            // Metal: mean ← mix(mean, sample, 1 / n), in the post-fx shader's
            // transition kind, from one 32-bit target into the other.
            let means = [
                ensure(&mut self.means[0], ctx.renderer, w, h, MEAN_FORMAT),
                ensure(&mut self.means[1], ctx.renderer, w, h, MEAN_FORMAT),
            ];
            if more {
                self.samples += 1;
                let weight = 1.0 / self.samples as f32;
                // The first sample is copied, not mixed in: a fresh 32-bit
                // target's memory can hold NaNs, and NaN × 0 stays NaN.
                let fx = if self.samples == 1 {
                    Fx::copy(&frame, 1.0)
                } else {
                    Fx::new(kinds::TRANSITION)
                        .input(&frame)
                        .normal(&means[self.which])
                        .p2([weight, 0.0, 0.0, 0.0])
                };
                ctx.fx(
                    fx.blend(PostFxBlend::Overwrite),
                    Dest::Target(&means[1 - self.which]),
                );
                self.which = 1 - self.which;
            }
            ctx.fx(
                Fx::copy(&means[self.which], 1.0).blend(PostFxBlend::Overwrite),
                Dest::Target(&out_t),
            );
        } else {
            self.step_wgpu(ctx, &frame, &out_t, more, (w, h));
        }
        let dest = out(&self.state, write);
        if self.state.clear && !self.state.render_to_screen {
            ctx.clear(dest, Color::BLACK, 0.0);
        }
        ctx.fx(Fx::copy(&out_t, 1.0).blend(PostFxBlend::Overwrite), dest);
    }
}

impl AccumulatePass {
    /// The mean's update on wgpu: raw pipelines over the 32-bit targets.
    fn step_wgpu(
        &mut self,
        ctx: &mut PassContext<'_, '_>,
        frame: &Target,
        out_t: &Target,
        more: bool,
        (w, h): (u32, u32),
    ) {
        let renderer = ctx.renderer.wgpu().expect("the wgpu backend");
        let (device, queue) = {
            let (d, q) = renderer.gpu();
            (d.clone(), q.clone())
        };
        if self.gpu.as_ref().map(|g| g.size) != Some((w, h)) {
            self.gpu = Some(MeanGpu::new(&device, (w, h)));
            self.samples = 0;
        }
        let (Some(frame_rt), Some(out_rt)) =
            (frame.wgpu_render_target(), out_t.wgpu_render_target())
        else {
            return;
        };
        let gpu = self.gpu.as_ref().expect("made above");
        if more {
            self.samples += 1;
            gpu.step(
                &device,
                &queue,
                Some(&frame_rt.color_view),
                self.samples,
                self.which,
                &out_rt.color_view,
            );
            self.which = 1 - self.which;
        } else {
            gpu.step(
                &device,
                &queue,
                None,
                self.samples,
                self.which,
                &out_rt.color_view,
            );
        }
    }
}
