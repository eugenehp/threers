//! Graphs run on a GPU, with pixels read back. Skipped where there is no
//! adapter.

use threers_rendergraph::{Access, Graph, GraphError, Part, Runner, TextureDesc};
use wgpu::TextureFormat::Rgba16Float;

const W: u32 = 64;
const H: u32 = 48;

fn device() -> Option<(wgpu::Device, wgpu::Queue)> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
        eprintln!("skipping: no GPU adapter");
        return None;
    };
    Some(
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features: adapter.features() & wgpu::Features::TIMESTAMP_QUERY,
            ..Default::default()
        }))
        .expect("a device"),
    )
}

/// A fullscreen pass: `body` gives the colour at `p`, with `a` to read.
fn pipeline(device: &wgpu::Device, body: &str) -> wgpu::RenderPipeline {
    let source = format!(
        "@group(0) @binding(0) var a: texture_2d<f32>;
        @vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {{
            return vec4f(f32(i & 1u) * 4.0 - 1.0, f32(i >> 1u) * 4.0 - 1.0, 0.0, 1.0);
        }}
        @fragment fn fs(@builtin(position) at: vec4f) -> @location(0) vec4f {{
            let p = vec2i(at.xy);
            {body}
        }}"
    );
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: None,
        layout: None,
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs"),
            compilation_options: Default::default(),
            targets: &[Some(Rgba16Float.into())],
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn bind(
    device: &wgpu::Device,
    pipeline: &wgpu::RenderPipeline,
    view: &wgpu::TextureView,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::TextureView(view),
        }],
    })
}

fn screen(device: &wgpu::Device) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("screen"),
        size: wgpu::Extent3d {
            width: W,
            height: H,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: Rgba16Float,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    })
}

fn half_to_f32(h: u16) -> f32 {
    let (e, m) = ((h >> 10) & 31, (h & 1023) as f32);
    let v = match e {
        0 => m * 2f32.powi(-24),
        _ => (1.0 + m / 1024.0) * 2f32.powi(e as i32 - 15),
    };
    if h >> 15 == 1 {
        -v
    } else {
        v
    }
}

/// The red channel, row by row, copied out by the graph itself.
fn red(device: &wgpu::Device, buffer: &wgpu::Buffer) -> Vec<f32> {
    buffer
        .slice(..)
        .map_async(wgpu::MapMode::Read, |r| r.expect("mapped"));
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("the queue drains");
    let bytes = buffer
        .slice(..)
        .get_mapped_range()
        .expect("mapped")
        .to_vec();
    buffer.unmap();
    (0..(W * H) as usize)
        .map(|i| {
            let at = (i / W as usize) * 512 + (i % W as usize) * 8;
            half_to_f32(u16::from_le_bytes([bytes[at], bytes[at + 1]]))
        })
        .collect()
}

#[test]
fn a_chain_shares_two_textures_and_draws_the_right_thing() {
    let Some((device, queue)) = device() else {
        return;
    };
    let screen = screen(&device);
    let out = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: 512 * u64::from(H),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let start = pipeline(&device, "return vec4f(f32(p.x) + 100.0 * f32(p.y)) / 8.0;");
    // Not idempotent, so a pass skipped, repeated or fed the wrong texture
    // shows.
    let step = pipeline(&device, "return textureLoad(a, p, 0) * 0.5 + 1.0;");
    let mut runner = Runner::new(&device, &queue);
    runner.set_timing(true);
    let desc = TextureDesc::new(W, H, Rgba16Float);

    for _ in 0..3 {
        let mut g = Graph::new();
        let target = g.import_texture("screen", &screen);
        let buffer = g.import_buffer("out", &out);
        let mut from = g.texture("start", desc);
        let clear = Some(wgpu::Color::BLACK);
        let start = &start;
        let step = &step;
        g.pass("start").color(from, clear).raster(move |_, pass| {
            pass.set_pipeline(start);
            pass.draw(0..3, 0..1);
        });
        let unused = g.texture("unused", desc);
        g.pass("nobody asked")
            .samples(from)
            .color(unused, clear)
            .raster(|_, _| {
                panic!("dropped passes do not run");
            });
        for i in 0..5 {
            let to = if i == 4 {
                target
            } else {
                g.texture("step", desc)
            };
            g.pass(&format!("step {i}"))
                .samples(from)
                .color(to, clear)
                .raster(move |ctx, pass| {
                    pass.set_pipeline(step);
                    pass.set_bind_group(0, &bind(ctx.device, step, &ctx.view(from)), &[]);
                    pass.draw(0..3, 0..1);
                });
            from = to;
        }
        g.pass("read back")
            .copies_from(target)
            .copies_to(buffer)
            .encode(move |ctx, encoder| {
                encoder.copy_texture_to_buffer(
                    ctx.texture(target).as_image_copy(),
                    wgpu::TexelCopyBufferInfo {
                        buffer: ctx.buffer(buffer),
                        layout: wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(512),
                            rows_per_image: None,
                        },
                    },
                    ctx.texture(target).size(),
                );
            });
        runner.run(g).expect("a sound graph");

        let report = runner.report();
        assert_eq!(report.dropped, ["nobody asked"]);
        assert_eq!((report.transient, report.physical), (5, 2));
        assert_eq!(report.physical_bytes, 2 * u64::from(W * H * 8));
        for (i, v) in red(&device, &out).into_iter().enumerate() {
            let mut want = ((i as u32 % W) as f32 + 100.0 * (i as u32 / W) as f32) / 8.0;
            for _ in 0..5 {
                want = want * 0.5 + 1.0;
            }
            assert!(
                (v - want).abs() <= 2e-3 * want.abs() + 1e-3,
                "pixel {i}: {v}, {want}"
            );
        }
    }
    if device.features().contains(wgpu::Features::TIMESTAMP_QUERY) {
        let names: Vec<String> = runner.times().into_iter().map(|t| t.name).collect();
        assert_eq!(
            names,
            ["start", "step 0", "step 1", "step 2", "step 3", "step 4"]
        );
        assert!(runner
            .times()
            .iter()
            .all(|t| t.ms >= 0.0 && t.ms < 60_000.0));
    } else {
        eprintln!("skipping the times: no TIMESTAMP_QUERY");
    }
}

/// Multisampled drawing, depth kept between passes, mips each filled from the
/// one above, and a submit of one's own in the middle: wgpu's validation is
/// the judge of the usages and views.
#[test]
fn the_rest_of_the_attachments_pass_validation() {
    let Some((device, queue)) = device() else {
        return;
    };
    let screen = screen(&device);
    let errors = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let mut runner = Runner::new(&device, &queue);
    let step = pipeline(&device, "return textureLoad(a, p * 2, 0);");
    let step = &step;
    let ran = std::cell::Cell::new(false);
    let clear = Some(wgpu::Color::BLACK);

    let mut g = Graph::new();
    let target = g.import_texture("screen", &screen);
    let ms = g.texture("msaa", TextureDesc::new(W, H, Rgba16Float).samples(4));
    let depth = g.texture(
        "depth",
        TextureDesc::new(W, H, wgpu::TextureFormat::Depth24PlusStencil8).samples(4),
    );
    let chain = g.texture("chain", TextureDesc::new(W, H, Rgba16Float).mips(4));
    g.pass("opaque")
        .color(ms, clear)
        .depth(depth, Some(1.0))
        .raster(|_, _| {});
    g.pass("glass")
        .color(ms, None)
        .resolve(chain)
        .depth_test(depth)
        .raster(|_, _| {});
    let flag = &ran;
    g.pass("elsewhere").keep().external(move |ctx| {
        ctx.queue.submit([]);
        flag.set(true);
    });
    for mip in 1..4 {
        g.pass("mip")
            .samples_part(chain, Part::mip(mip - 1))
            .color_part(chain, Part::one(mip, 0), clear)
            .raster(move |ctx, pass| {
                let above = ctx.view_of(chain, mip - 1, 0);
                pass.set_pipeline(step);
                pass.set_bind_group(0, &bind(ctx.device, step, &above), &[]);
                pass.draw(0..3, 0..1);
            });
    }
    g.pass("out")
        .samples(chain)
        .color(target, clear)
        .raster(|ctx, _| {
            assert_eq!(ctx.texture(chain).mip_level_count(), 4);
        });
    runner.run(g).expect("a sound graph");
    assert!(ran.get());
    assert_eq!(runner.report().ran.len(), 7);
    if let Some(error) = pollster::block_on(errors.pop()) {
        panic!("{error}");
    }

    // A buffer drawn to is refused before wgpu sees it.
    let mut g = Graph::new();
    let buffer = g.buffer("numbers", 64);
    g.pass("fill")
        .storage(buffer, Access::Replace)
        .compute(|_, _| {});
    g.pass("bad").color(buffer, clear).raster(|_, _| {});
    assert!(matches!(runner.run(g), Err(GraphError::WrongKind { .. })));
}
