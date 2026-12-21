//! The compute shader run on a GPU, held to the CPU reference object by object
//! and to per-pixel ground truth. Skipped where there is no adapter.

mod common;

use common::{random_box, random_camera, truly_visible, Volume};
use threers_cull::{
    cull_reference, CullUniforms, DepthBuffer, DrawIndexedIndirect, HzbPyramid, ObjectBounds,
    CULL_ENTRY_POINT, CULL_SHADER, CULL_WORKGROUP_SIZE,
};
use threers_math::{Rng, Sphere};
use wgpu::util::DeviceExt;

/// A device, or `None` on a machine with no adapter, where the test is
/// skipped with a note.
fn device() -> Option<(wgpu::Device, wgpu::Queue)> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = pollster::block_on(instance.request_adapter(&Default::default()));
    let Ok(adapter) = adapter else {
        eprintln!("skipping: no GPU adapter");
        return None;
    };
    Some(pollster::block_on(adapter.request_device(&Default::default())).expect("a device"))
}

fn buffer(device: &wgpu::Device, contents: &[u8], usage: wgpu::BufferUsages) -> wgpu::Buffer {
    let usage = usage | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC;
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: None,
        contents,
        usage,
    })
}

/// The whole of a buffer, after everything submitted so far.
fn read(device: &wgpu::Device, queue: &wgpu::Queue, from: &wgpu::Buffer) -> Vec<u8> {
    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: from.size(),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_buffer_to_buffer(from, 0, &staging, 0, from.size());
    queue.submit([encoder.finish()]);
    staging
        .slice(..)
        .map_async(wgpu::MapMode::Read, |r| r.expect("mapped"));
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("the queue drains");
    staging
        .slice(..)
        .get_mapped_range()
        .expect("mapped")
        .to_vec()
}

/// The pyramid as the texture the shader's header asks for.
fn upload(device: &wgpu::Device, queue: &wgpu::Queue, pyramid: &HzbPyramid) -> wgpu::TextureView {
    let (width, height) = pyramid.texture_size();
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: pyramid.level_count(),
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R32Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    for mip in 0..pyramid.level_count() {
        let (width, height, texels) = pyramid.texture_level(mip).expect("a level per mip");
        let bytes: Vec<u8> = texels.iter().flat_map(|t| t.to_le_bytes()).collect();
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: mip,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
    }
    texture.create_view(&Default::default())
}

#[test]
fn the_shader_culls_what_the_reference_culls() {
    let Some((device, queue)) = device() else {
        return;
    };
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl(CULL_SHADER.into()),
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: None,
        layout: None,
        module: &module,
        entry_point: Some(CULL_ENTRY_POINT),
        compilation_options: Default::default(),
        cache: None,
    });

    let mut rng = Rng::new(87);
    let (w, h) = (80u32, 50u32);
    let (mut total, mut culled, mut differ) = (0usize, 0usize, 0usize);
    for scene in 0..24u32 {
        let (_, view_proj) = random_camera(&mut rng, 10.0, w as f32 / h as f32);
        let mut depth = DepthBuffer::new(w, h).unwrap();
        for _ in 0..3 {
            let mut slab = random_box(&mut rng, 10.0, 10.0);
            slab.max.y = slab.min.y + 0.3;
            depth.rasterize_box(&view_proj, &slab);
        }
        let pyramid = HzbPyramid::build(&depth, scene % 3);
        // More than one workgroup, and not a whole number of them.
        let volumes: Vec<Volume> = (0..150)
            .map(|i| {
                let b = random_box(&mut rng, 10.0, 1.5);
                if i % 2 == 0 {
                    Volume::Box(b)
                } else {
                    Volume::Sphere(Sphere::new(b.min, rng.range(0.0, 1.0)))
                }
            })
            .collect();
        let objects: Vec<ObjectBounds> = volumes
            .iter()
            .map(|v| match v {
                Volume::Box(b) => ObjectBounds::Box(*b),
                Volume::Sphere(s) => ObjectBounds::Sphere(*s),
            })
            .collect();
        let templates: Vec<DrawIndexedIndirect> = (0..objects.len() as u32)
            .map(|i| DrawIndexedIndirect {
                index_count: 3 * (i + 1),
                instance_count: 1 + i % 3,
                first_index: 100 * i,
                base_vertex: i as i32 - 20,
                first_instance: i,
            })
            .collect();
        let uniforms = CullUniforms::new(&view_proj, &pyramid, objects.len() as u32);

        let storage = wgpu::BufferUsages::STORAGE;
        let uniform = buffer(&device, &uniforms.to_bytes(), wgpu::BufferUsages::UNIFORM);
        let bounds = buffer(&device, &ObjectBounds::pack(&objects), storage);
        let template = buffer(&device, &DrawIndexedIndirect::pack(&templates), storage);
        // Not zero, so a draw the shader never wrote is seen.
        let junk = vec![0xAB; templates.len() * DrawIndexedIndirect::SIZE];
        let out = buffer(&device, &junk, storage);
        let count = buffer(&device, &[0; 4], storage);
        let view = upload(&device, &queue, &pyramid);
        let entry = |binding, resource| wgpu::BindGroupEntry { binding, resource };
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                entry(0, uniform.as_entire_binding()),
                entry(1, bounds.as_entire_binding()),
                entry(2, template.as_entire_binding()),
                entry(3, out.as_entire_binding()),
                entry(4, wgpu::BindingResource::TextureView(&view)),
                entry(5, count.as_entire_binding()),
            ],
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups((objects.len() as u32).div_ceil(CULL_WORKGROUP_SIZE), 1, 1);
        }
        queue.submit([encoder.finish()]);

        let draws = read(&device, &queue, &out);
        let visible = read(&device, &queue, &count);
        let reference = cull_reference(&uniforms, &objects, &templates, &pyramid).unwrap();
        let mut survivors = 0;
        for (i, drawn) in draws.chunks(DrawIndexedIndirect::SIZE).enumerate() {
            let kept = drawn == templates[i].to_bytes();
            let zeroed = DrawIndexedIndirect {
                instance_count: 0,
                ..templates[i]
            };
            assert!(
                kept || drawn == zeroed.to_bytes(),
                "scene {scene}, object {i}: neither its template nor its template zeroed"
            );
            assert!(
                kept || !truly_visible(&depth, &view_proj, &volumes[i]),
                "scene {scene}: {:?} is visible and the GPU culled it",
                volumes[i]
            );
            survivors += u32::from(kept);
            total += 1;
            culled += usize::from(!kept);
            differ += usize::from(kept != (reference[i].instance_count != 0));
        }
        assert_eq!(visible, survivors.to_le_bytes(), "the visible count");
    }
    assert!(
        culled > total / 4 && culled < total,
        "{culled} of {total} culled"
    );
    // A GPU may round a bound that grazes a plane or a texel the other way.
    assert!(
        differ * 500 <= total,
        "{differ} of {total} decided differently"
    );
}
