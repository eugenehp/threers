//! The generated kernel run on a GPU, held to the CPU simulation particle by
//! particle. Skipped where there is no adapter.

mod common;

use common::*;
use std::collections::BTreeMap;
use threers_vfx::gpu::{self, COUNTERS_SIZE, PARTICLE_SIZE};
use threers_vfx::*;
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

/// Living particles by identity: which slot a birth lands in is a race.
fn by_identity(particles: impl Iterator<Item = Particle>) -> BTreeMap<(u32, u32), Particle> {
    let mut map = BTreeMap::new();
    for p in particles.filter(Particle::is_alive) {
        assert!(
            map.insert((p.tag, p.index), p).is_none(),
            "born twice: {p:?}"
        );
    }
    map
}

fn worst_difference(a: &Particle, b: &Particle) -> f32 {
    let values = |p: &Particle| {
        let mut v = vec![p.age, p.lifetime, p.size, p.base_size];
        v.extend([p.position.x, p.position.y, p.position.z]);
        v.extend([p.velocity.x, p.velocity.y, p.velocity.z]);
        v.extend(p.color);
        v.extend(p.base_color);
        v
    };
    values(a)
        .iter()
        .zip(values(b))
        .map(|(x, y)| (x - y).abs() / (1.0 + x.abs().max(y.abs())))
        .fold(0.0, f32::max)
}

/// Runs `effect` for `frames` on both. With `reseed` the GPU starts every
/// frame from the CPU's particles, which holds each single step to the CPU's;
/// without, it runs on its own buffer throughout.
fn compare(effect: Effect, frames: u32, reseed: bool, tolerance: f32) {
    let Some((device, queue)) = device() else {
        return;
    };
    const SEED: u32 = 99;
    let kernel = gpu::compile(&effect).expect("compiles");
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl(kernel.source.as_str().into()),
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: None,
        layout: None,
        module: &module,
        entry_point: Some(kernel.entry_point),
        compilation_options: Default::default(),
        cache: None,
    });
    let empty = vec![0u8; kernel.particle_buffer_size() as usize];
    let particles = buffer(&device, &empty, wgpu::BufferUsages::STORAGE);
    let mut clock = SpawnClock::new(&effect.spawn);
    let mut cpu = Simulation::new(effect, SEED).expect("a valid effect");

    let mut most = 0;
    for frame in 0..frames {
        // Frames of unequal length, as a game's are.
        let dt = [1.0 / 60.0, 1.0 / 30.0, 0.011][frame as usize % 3];
        if reseed {
            let bytes: Vec<u8> = (0..kernel.capacity)
                .flat_map(|slot| {
                    let p = cpu.particles().get(slot).unwrap_or(Particle::DEAD);
                    gpu::particle_bytes(&p)
                })
                .collect();
            queue.write_buffer(&particles, 0, &bytes);
        }
        let plan = clock.advance(dt);
        let params = buffer(
            &device,
            &kernel.params(&plan, SEED),
            wgpu::BufferUsages::UNIFORM,
        );
        let counters = buffer(&device, &[0; COUNTERS_SIZE], wgpu::BufferUsages::STORAGE);
        let entry = |binding, resource| wgpu::BindGroupEntry { binding, resource };
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                entry(0, params.as_entire_binding()),
                entry(1, particles.as_entire_binding()),
                entry(2, counters.as_entire_binding()),
            ],
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups(kernel.workgroups(), 1, 1);
        }
        queue.submit([encoder.finish()]);

        let report = cpu.step(dt).expect("steps");
        assert_eq!(
            report.dropped, 0,
            "the comparison needs room for every birth"
        );
        let bytes = read(&device, &queue, &particles);
        let on_gpu = by_identity(
            bytes
                .chunks(PARTICLE_SIZE)
                .map(|b| gpu::particle_from_bytes(b).expect("whole particles")),
        );
        let on_cpu = by_identity(cpu.particles().iter().map(|(_, p)| p));
        let (_, alive) = gpu::counters_from_bytes(&read(&device, &queue, &counters)).unwrap();
        assert_eq!(
            alive as usize,
            on_gpu.len(),
            "frame {frame}: the alive count"
        );
        assert_eq!(
            on_gpu.keys().collect::<Vec<_>>(),
            on_cpu.keys().collect::<Vec<_>>(),
            "frame {frame}: who is alive"
        );
        for (id, p) in &on_cpu {
            let off = worst_difference(p, &on_gpu[id]);
            assert!(
                off <= tolerance,
                "frame {frame}, {id:?}: off by {off}\ncpu {p:?}\ngpu {:?}",
                on_gpu[id]
            );
        }
        most = most.max(on_cpu.len());
    }
    assert!(most > 50, "only {most} particles were ever alive");
}

/// Every update module at once, one step at a time.
#[test]
fn each_step_of_every_module_matches_the_cpu() {
    compare(kitchen_sink(), 60, true, 1e-3);
}

/// A fountain left to run: births, flight and deaths over several lifetimes.
#[test]
fn an_effect_left_to_run_stays_with_the_cpu() {
    let effect = Effect {
        capacity: 512,
        spawn: vec![spawns()[0]],
        init: vec![
            Init::Position(shapes()[1]),
            Init::Velocity(velocities()[2]),
            Init::Lifetime { min: 0.5, max: 1.2 },
        ],
        update: vec![
            Update::Gravity(v(0.0, -9.8, 0.0)),
            Update::Drag {
                linear: 0.4,
                quadratic: 0.0,
            },
        ],
        render: Render::default(),
    };
    compare(effect, 150, false, 1e-3);
}
