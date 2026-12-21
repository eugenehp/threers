//! Bloom as a graph, with no window: what ran, what memory it shared and what
//! each pass cost.
//!
//! ```text
//! cargo run --release -p threers-rendergraph --example bloom
//! ```

use threers_rendergraph::{Graph, ResourceId, Runner, TextureDesc};
use wgpu::TextureFormat::Rgba16Float;

const SIZE: (u32, u32) = (1280, 720);

const SHADER: &str = "
@group(0) @binding(0) var a: texture_2d<f32>;
@group(0) @binding(1) var b: texture_2d<f32>;
@group(0) @binding(2) var smooth_: sampler;
struct Out { @builtin(position) at: vec4f, @location(0) uv: vec2f }
@vertex fn vs(@builtin(vertex_index) i: u32) -> Out {
    let uv = vec2f(f32(i & 1u), f32(i >> 1u)) * 2.0;
    return Out(vec4f(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0), uv);
}
// A few lamps on a dark wall.
@fragment fn scene(in: Out) -> @location(0) vec4f {
    let cell = fract(in.uv * vec2f(8.0, 4.5)) - 0.5;
    return vec4f(select(vec3f(0.05), vec3f(8.0, 5.0, 2.0), length(cell) < 0.1), 1.0);
}
@fragment fn bright(in: Out) -> @location(0) vec4f {
    return max(textureSample(a, smooth_, in.uv) - 1.0, vec4f(0.0));
}
@fragment fn shrink(in: Out) -> @location(0) vec4f {
    let d = 0.5 / vec2f(textureDimensions(a));
    return 0.25 * (textureSample(a, smooth_, in.uv + d) + textureSample(a, smooth_, in.uv - d)
        + textureSample(a, smooth_, in.uv + vec2f(d.x, -d.y))
        + textureSample(a, smooth_, in.uv + vec2f(-d.x, d.y)));
}
@fragment fn add(in: Out) -> @location(0) vec4f {
    return textureSample(a, smooth_, in.uv) + 0.6 * textureSample(b, smooth_, in.uv);
}
";

struct Passes {
    device: wgpu::Device,
    layout: wgpu::BindGroupLayout,
    pipelines: wgpu::PipelineLayout,
    module: wgpu::ShaderModule,
    sampler: wgpu::Sampler,
}

impl Passes {
    /// A fullscreen pass from one or two textures to another.
    fn add<'a>(
        &'a self,
        g: &mut Graph<'a>,
        entry: &'static str,
        from: &[ResourceId],
        to: ResourceId,
    ) {
        let pipeline = self
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(entry),
                // The scene samples nothing, so its layout is its own (empty).
                layout: if from.is_empty() {
                    None
                } else {
                    Some(&self.pipelines)
                },
                vertex: wgpu::VertexState {
                    module: &self.module,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &self.module,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(Rgba16Float.into())],
                }),
                multiview_mask: None,
                cache: None,
            });
        let from = from.to_vec();
        let mut pass = g.pass(entry);
        for &id in &from {
            pass = pass.samples(id);
        }
        pass.color(to, Some(wgpu::Color::BLACK))
            .raster(move |ctx, rp| {
                rp.set_pipeline(&pipeline);
                if let (Some(&a), Some(&b)) = (from.first(), from.last()) {
                    let (a, b) = (ctx.view(a), ctx.view(b));
                    let group = ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: None,
                        layout: &self.layout,
                        entries: &[
                            wgpu::BindGroupEntry {
                                binding: 0,
                                resource: wgpu::BindingResource::TextureView(&a),
                            },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: wgpu::BindingResource::TextureView(&b),
                            },
                            wgpu::BindGroupEntry {
                                binding: 2,
                                resource: wgpu::BindingResource::Sampler(&self.sampler),
                            },
                        ],
                    });
                    rp.set_bind_group(0, &group, &[]);
                }
                rp.draw(0..3, 0..1);
            });
    }
}

fn main() {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
        eprintln!("no GPU adapter");
        return;
    };
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        required_features: adapter.features() & wgpu::Features::TIMESTAMP_QUERY,
        ..Default::default()
    }))
    .expect("a device");
    let texture = |binding| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    };
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: None,
        entries: &[
            texture(0),
            texture(1),
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
        ],
    });
    let passes = Passes {
        pipelines: device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        }),
        module: device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        }),
        sampler: device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        }),
        layout,
        device: device.clone(),
    };
    let screen = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("screen"),
        size: wgpu::Extent3d {
            width: SIZE.0,
            height: SIZE.1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: Rgba16Float,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });

    let mut runner = Runner::new(&device, &queue);
    runner.set_timing(true);
    for _ in 0..4 {
        let mut g = Graph::new();
        let out = g.import_texture("screen", &screen);
        let at = |level: u32| TextureDesc::new(SIZE.0 >> level, SIZE.1 >> level, Rgba16Float);
        let scene = g.texture("scene", at(0));
        passes.add(&mut g, "scene", &[], scene);
        let mut small = vec![g.texture("bright", at(1))];
        passes.add(&mut g, "bright", &[scene], small[0]);
        for level in 2..6 {
            let next = g.texture("smaller", at(level));
            passes.add(&mut g, "shrink", &[small[level as usize - 2]], next);
            small.push(next);
        }
        // Back up: each size adds the one below it.
        let mut glow = small[4];
        for level in (0..4).rev() {
            let wider = g.texture("wider", at(level as u32 + 1));
            passes.add(&mut g, "add", &[small[level], glow], wider);
            glow = wider;
        }
        passes.add(&mut g, "add", &[scene, glow], out);
        runner.run(g).expect("a sound graph");
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("the queue drains");
    }

    let report = runner.report();
    println!(
        "{} passes, {} transient textures in {}: {:.1} MB where {:.1} MB were declared",
        report.ran.len(),
        report.transient,
        report.physical,
        report.physical_bytes as f64 / 1e6,
        report.transient_bytes as f64 / 1e6,
    );
    for time in runner.times() {
        println!("{:>8.3} ms  {}", time.ms, time.name);
    }
}
