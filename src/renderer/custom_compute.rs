//! `ShaderMaterial` compute passes ([`ShaderCompute`]): compiled once a
//! source, and run once a frame for each object drawn with the material,
//! before the frame's passes draw it.
//!
//! The module is the custom shaders' preamble (so `frame`, `mesh` and their
//! structs are the ones the vertex stage sees) and `u_data`, followed by the
//! material's own source, which declares the three storage slots
//! read-write itself.

use std::collections::HashMap;

use crate::materials::ShaderCompute;

fn entire(binding: u32, b: &wgpu::Buffer) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding,
        resource: b.as_entire_binding(),
    }
}

/// A compiled [`ShaderCompute`]: its layouts and a pipeline an entry.
pub(crate) struct CompiledCompute {
    frame_layout: wgpu::BindGroupLayout,
    object_layout: wgpu::BindGroupLayout,
    pipelines: HashMap<String, wgpu::ComputePipeline>,
}

/// Compiled computes by source hash; `None` for one that would not compile,
/// so it is reported once.
#[derive(Default)]
pub(crate) struct ComputeCache {
    compiled: HashMap<u64, Option<CompiledCompute>>,
}

fn hash_of(c: &ShaderCompute) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    c.source.hash(&mut h);
    for p in &c.passes {
        p.entry.hash(&mut h);
    }
    h.finish()
}

/// The module a [`ShaderCompute`] compiles to.
pub(crate) fn compute_module_source(user: &str) -> String {
    let source = super::shader::legacy_shader_source();
    let preamble = source.split("@fragment").next().unwrap_or(source);
    format!(
        "{preamble}\nstruct ThreersUserData {{ data: array<vec4<f32>, 32>, }};\n\
         @group(1) @binding(1) var<uniform> u_data: ThreersUserData;\n{user}\n"
    )
}

impl ComputeCache {
    fn compile(
        device: &wgpu::Device,
        c: &ShaderCompute,
        frame_size: u64,
        mesh_size: u64,
    ) -> Result<CompiledCompute, String> {
        let uniform = |binding: u32, size: u64| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: wgpu::BufferSize::new(size),
            },
            count: None,
        };
        let storage = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: false },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let frame_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("threers compute frame"),
            entries: &[uniform(0, frame_size)],
        });
        let object_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("threers compute object"),
            entries: &[
                uniform(0, mesh_size),
                uniform(1, (crate::materials::USER_DATA_SLOTS * 16) as u64),
                storage(2),
                storage(3),
                storage(4),
                storage(5),
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("threers compute"),
            bind_group_layouts: &[Some(&frame_layout), Some(&object_layout)],
            immediate_size: 0,
        });
        let source = compute_module_source(&c.source);
        // Errors as lines of the material's own source.
        let preamble_lines = source.lines().count() - c.source.lines().count() - 1;
        super::renderer::validate_custom_shader(&source, preamble_lines)?;
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("threers material compute"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let mut pipelines = HashMap::new();
        for p in &c.passes {
            if pipelines.contains_key(&p.entry) {
                continue;
            }
            let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(&p.entry),
                layout: Some(&layout),
                module: &module,
                entry_point: Some(&p.entry),
                compilation_options: Default::default(),
                cache: None,
            });
            pipelines.insert(p.entry.clone(), pipeline);
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(e) = pollster::block_on(scope.pop()) {
            return Err(e.to_string());
        }
        #[cfg(target_arch = "wasm32")]
        drop(scope);
        Ok(CompiledCompute {
            frame_layout,
            object_layout,
            pipelines,
        })
    }

    /// Run `c` for one object: `frame` the frame uniform, `mesh` the
    /// object's slice of the mesh arena, `uniform` and `storage` the
    /// material's buffers. Compiles on first use; logs and skips one that
    /// will not compile.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn run(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        c: &ShaderCompute,
        frame: &wgpu::Buffer,
        frame_size: u64,
        mesh: (&wgpu::Buffer, u64, u64),
        uniform: &wgpu::Buffer,
        storage: &[wgpu::Buffer; 3],
    ) {
        let compiled = self.compiled.entry(hash_of(c)).or_insert_with(|| {
            match Self::compile(device, c, frame_size, mesh.2) {
                Ok(c) => Some(c),
                Err(e) => {
                    log::error!("shader material compute failed to compile:\n{e}");
                    None
                }
            }
        });
        let Some(compiled) = compiled else {
            return;
        };
        let frame_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("threers compute frame"),
            layout: &compiled.frame_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: frame,
                    offset: 0,
                    size: wgpu::BufferSize::new(frame_size),
                }),
            }],
        });
        let object_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("threers compute object"),
            layout: &compiled.object_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: mesh.0,
                        offset: mesh.1,
                        size: wgpu::BufferSize::new(mesh.2),
                    }),
                },
                entire(1, uniform),
                entire(2, &storage[0]),
                entire(3, &storage[1]),
                entire(4, &storage[2]),
                entire(5, &storage[1]),
            ],
        });
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("threers material compute"),
            timestamp_writes: None,
        });
        pass.set_bind_group(0, &frame_bg, &[]);
        pass.set_bind_group(1, &object_bg, &[]);
        for p in &c.passes {
            if let Some(pipeline) = compiled.pipelines.get(&p.entry) {
                pass.set_pipeline(pipeline);
                let [x, y, z] = p.workgroups;
                if x > 0 && y > 0 && z > 0 {
                    pass.dispatch_workgroups(x, y, z);
                }
            }
        }
    }
}
