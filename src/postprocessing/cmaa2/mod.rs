//! Intel's CMAA2 (Conservative Morphological Anti-Aliasing 2.3), ported to
//! WGSL from its HLSL — Copyright (c) 2018 Intel Corporation, Apache-2.0;
//! the shader carries the notice and what was changed, and
//! `LICENSE-APACHE` beside it is the license.
//!
//! A post filter like FXAA and SMAA, run as compute passes in Intel's order:
//! edge detection with local contrast adaptation, a pass that writes the
//! next dispatch's size, shape processing (simple L shapes and long Z
//! lines, their blends collected per pixel), another sizing pass, and a
//! deferred apply that averages each touched pixel's blends. It is
//! *conservative*: it changes only what it is confident is a jagged edge,
//! leaving text and texture detail that FXAA blurs.
//!
//! Buffers are sized as Intel's sample sizes them ("99.99% safe"); past
//! that, edges are dropped rather than written out of range.

/// Everything one size of frame needs, rebuilt when the size changes.
struct Sized {
    width: u32,
    height: u32,
    /// Held by the bind group too; kept here to say what group 0 holds.
    _work: wgpu::Buffer,
    indirect: wgpu::Buffer,
    input: wgpu::Texture,
    output: wgpu::Texture,
    bg0: wgpu::BindGroup,
    bg1: wgpu::BindGroup,
}

/// The CMAA2 pipelines, and the working storage for the last size used.
pub(crate) struct Cmaa2 {
    bgl0: wgpu::BindGroupLayout,
    bgl1: wgpu::BindGroupLayout,
    edges: wgpu::ComputePipeline,
    args: wgpu::ComputePipeline,
    process: wgpu::ComputePipeline,
    apply: wgpu::ComputePipeline,
    sized: Option<Sized>,
}

/// `Params` in the shader.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    width: u32,
    height: u32,
    candidates_at: u32,
    candidates_cap: u32,
    locations_at: u32,
    locations_cap: u32,
    heads_at: u32,
    heads_width: u32,
    items_cap: u32,
    edges_width: u32,
    _pad: [u32; 2],
}

/// Control words at the start of `work` (the HLSL's control buffer).
const CONTROL_WORDS: u32 = 16;

impl Cmaa2 {
    /// The pipelines, or `None` on a device without compute storage enough
    /// (WebGL2): four storage buffers and a storage texture a stage.
    pub(crate) fn new(device: &wgpu::Device) -> Option<Self> {
        let limits = device.limits();
        if limits.max_storage_buffers_per_shader_stage < 4
            || limits.max_storage_textures_per_shader_stage < 1
        {
            return None;
        }
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("threers cmaa2"),
            source: wgpu::ShaderSource::Wgsl(include_str!("cmaa2.wgsl").into()),
        });
        let storage = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: false },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let bgl0 = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("threers cmaa2 group 0"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                storage(1),
                storage(2),
                storage(3),
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: wgpu::TextureFormat::Rgba8Unorm,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                    count: None,
                },
            ],
        });
        let bgl1 = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("threers cmaa2 group 1"),
            entries: &[storage(0)],
        });
        let layout0 = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("threers cmaa2"),
            bind_group_layouts: &[Some(&bgl0)],
            immediate_size: 0,
        });
        let layout_args = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("threers cmaa2 args"),
            bind_group_layouts: &[Some(&bgl0), Some(&bgl1)],
            immediate_size: 0,
        });
        let pipeline = |layout, entry| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: Some(layout),
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        Some(Self {
            edges: pipeline(&layout0, "EdgesColor2x2CS"),
            args: pipeline(&layout_args, "ComputeDispatchArgsCS"),
            process: pipeline(&layout0, "ProcessCandidatesCS"),
            apply: pipeline(&layout0, "DeferredColorApply2x2CS"),
            bgl0,
            bgl1,
            sized: None,
        })
    }

    fn ensure(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        if self
            .sized
            .as_ref()
            .is_some_and(|s| (s.width, s.height) == (width, height))
        {
            return;
        }
        // Intel's sizes (vaCMAA2DX11.cpp, the "99.99% safe" set).
        let pixels = width * height;
        let candidates_cap = (pixels / 4).max(1);
        let items_cap = (pixels / 2).max(1);
        let locations_cap = (pixels.div_ceil(6)).max(1);
        let heads_width = width.div_ceil(2);
        let heads = heads_width * height.div_ceil(2);
        let edges_width = width.div_ceil(2);
        let candidates_at = CONTROL_WORDS;
        let locations_at = candidates_at + candidates_cap;
        let heads_at = locations_at + locations_cap;
        let work_words = heads_at + heads;
        let params = Params {
            width,
            height,
            candidates_at,
            candidates_cap,
            locations_at,
            locations_cap,
            heads_at,
            heads_width,
            items_cap,
            edges_width,
            _pad: [0; 2],
        };
        let params = crate::gpu::create_buffer_init(
            &device,
            &wgpu::util::BufferInitDescriptor {
                label: Some("threers cmaa2 params"),
                contents: bytemuck::bytes_of(&params),
                usage: wgpu::BufferUsages::UNIFORM,
            },
        );
        // Counters zero, list heads empty (0xFFFFFFFF), the rest anything.
        let mut init = vec![0u32; work_words as usize];
        init[heads_at as usize..].fill(u32::MAX);
        let work = crate::gpu::create_buffer_init(
            &device,
            &wgpu::util::BufferInitDescriptor {
                label: Some("threers cmaa2 work"),
                contents: bytemuck::cast_slice(&init),
                usage: wgpu::BufferUsages::STORAGE,
            },
        );
        let buffer = |label, size: u64, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage,
                mapped_at_creation: false,
            })
        };
        let edges = buffer(
            "threers cmaa2 edges",
            (edges_width * height) as u64 * 4,
            wgpu::BufferUsages::STORAGE,
        );
        let items = buffer(
            "threers cmaa2 items",
            items_cap as u64 * 8,
            wgpu::BufferUsages::STORAGE,
        );
        let indirect = buffer(
            "threers cmaa2 indirect",
            16,
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::INDIRECT,
        );
        let texture = |label, format, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        // Read through an sRGB view, so as linear (the HLSL's SRV on an sRGB
        // resource); written sRGB-encoded by the shader into a Unorm copy.
        let input = texture(
            "threers cmaa2 input",
            wgpu::TextureFormat::Rgba8UnormSrgb,
            wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        );
        let output = texture(
            "threers cmaa2 output",
            wgpu::TextureFormat::Rgba8Unorm,
            wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST,
        );
        let input_view = input.create_view(&wgpu::TextureViewDescriptor::default());
        let output_view = output.create_view(&wgpu::TextureViewDescriptor::default());
        let bg0 = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("threers cmaa2 group 0"),
            layout: &self.bgl0,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: params.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: work.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: edges.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: items.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(&input_view),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(&output_view),
                },
            ],
        });
        let bg1 = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("threers cmaa2 group 1"),
            layout: &self.bgl1,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: indirect.as_entire_binding(),
            }],
        });
        self.sized = Some(Sized {
            width,
            height,
            _work: work,
            indirect,
            input,
            output,
            bg0,
            bg1,
        });
    }

    /// Run CMAA2 over `frame` in place. `frame` must be 8-bit RGBA (sRGB or
    /// not — its bytes are read as sRGB-encoded either way) with `COPY_SRC`
    /// and `COPY_DST`; anything else is left alone and `false` returned.
    pub(crate) fn apply(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &wgpu::Texture,
    ) -> bool {
        if !matches!(
            frame.format(),
            wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Rgba8UnormSrgb
        ) {
            return false;
        }
        let (w, h) = (frame.width(), frame.height());
        // Positions are packed in 14 bits (`(x << 18) | y`).
        if w >= 1 << 14 || h >= 1 << 14 {
            return false;
        }
        self.ensure(device, w, h);
        let s = self.sized.as_ref().expect("built above");
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("threers cmaa2"),
        });
        // The output starts as the frame: only the pixels CMAA2 blends are
        // written, as the HLSL writes into the colour it read.
        enc.copy_texture_to_texture(frame.as_image_copy(), s.input.as_image_copy(), frame.size());
        enc.copy_texture_to_texture(
            frame.as_image_copy(),
            s.output.as_image_copy(),
            frame.size(),
        );
        // One pass a stage: the sizing passes bind the indirect buffer as
        // storage, and the dispatch it drives must not have it bound so —
        // a new pass starts with no bind groups, where a pipeline change in
        // the same pass would leave group 1 set.
        let mut stage = |label, f: &mut dyn FnMut(&mut wgpu::ComputePass<'_>)| {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some(label),
                timestamp_writes: None,
            });
            pass.set_bind_group(0, &s.bg0, &[]);
            f(&mut pass);
        };
        // Edge detection: each group's 16×16 threads cover 2×2 pixels, 14×14
        // of them (28×28 pixels) written.
        stage("threers cmaa2 edges", &mut |p| {
            p.set_pipeline(&self.edges);
            p.dispatch_workgroups(w.div_ceil(28), h.div_ceil(28), 1);
        });
        // Size the shape pass.
        stage("threers cmaa2 args 1", &mut |p| {
            p.set_pipeline(&self.args);
            p.set_bind_group(1, &s.bg1, &[]);
            p.dispatch_workgroups(2, 1, 1);
        });
        // Shapes.
        stage("threers cmaa2 shapes", &mut |p| {
            p.set_pipeline(&self.process);
            p.dispatch_workgroups_indirect(&s.indirect, 0);
        });
        // Size the apply pass, and clear the counters for next time.
        stage("threers cmaa2 args 2", &mut |p| {
            p.set_pipeline(&self.args);
            p.set_bind_group(1, &s.bg1, &[]);
            p.dispatch_workgroups(1, 2, 1);
        });
        // Average each touched pixel's blends into the output.
        stage("threers cmaa2 apply", &mut |p| {
            p.set_pipeline(&self.apply);
            p.dispatch_workgroups_indirect(&s.indirect, 0);
        });
        enc.copy_texture_to_texture(
            s.output.as_image_copy(),
            frame.as_image_copy(),
            frame.size(),
        );
        queue.submit(Some(enc.finish()));
        true
    }
}
