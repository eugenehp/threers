//! The implicit solver as WebGPU compute: [`GpuCloth`].
//!
//! Everything a time step does runs on the GPU — the gradient, the network,
//! gathering contact pairs on hashed grids, and Divide and Truncate — in one
//! command buffer a frame ([`GpuCloth::step`]), or in short ones that leave
//! the GPU to others in between ([`GpuCloth::begin`] and
//! [`GpuCloth::slice`]), as a page that draws needs. The CPU uploads where pins and colliders are going
//! and the wind, and reads back positions and velocities.
//!
//! It is the CPU's algorithm with the same guarantee, not its bits: forces
//! are summed in another order, pairs are gathered on a fixed schedule (at
//! the start of a time step and every few iterations) rather than when a
//! vertex has used up its bound, and the air acts on all triangles at once.
//!
//! [`Solver::Nedo`](crate::Solver::Nedo) only: the conjugate gradient needs a
//! line search. Reading back is asynchronous in a browser, where the cloth
//! shows the frame before.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use bytemuck::{Pod, Zeroable};

use super::net::NedoNet;
use super::{default_net, obstacles, Implicit, Obstacle};
use crate::{Cloth, Pose, Shape, Vec3};

const MAX_OBSTACLES: usize = 16;
/// `s`'s sections, a vector a particle each (see the shader).
const SECTIONS: usize = 14;
/// Iterations between gatherings of contact pairs.
const REGATHER: u32 = 5;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuPose {
    p: [f32; 4],
    axes: [[f32; 4]; 3],
}
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuObstacle {
    size: [f32; 4],
    kind: [f32; 4],
    a: GpuPose,
    b: GpuPose,
}
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Params {
    n: u32,
    tris: u32,
    edges: u32,
    verts: u32,
    node_at: u32,
    near_at: u32,
    corner_at: u32,
    hinge_at: u32,
    tri_at: u32,
    bend_at: u32,
    edge_at: u32,
    vert_at: u32,
    rest_at: u32,
    wind_at: u32,
    hold_at: u32,
    pair_cap: u32,
    tri_head: u32,
    tri_next: u32,
    edge_head: u32,
    edge_next: u32,
    pair_head: u32,
    pair_next: u32,
    tri_mask: u32,
    edge_mask: u32,
    h: f32,
    t: f32,
    self_on: u32,
    obstacles: u32,
    mu: f32,
    lambda: f32,
    warp: f32,
    weft: f32,
    contact_r: f32,
    contact_k: f32,
    collider_r: f32,
    collider_k: f32,
    friction: f32,
    slip: f32,
    spacing: f32,
    density: f32,
    gravity: [f32; 4],
    air: [f32; 4],
    ob: [GpuObstacle; MAX_OBSTACLES],
}

fn v4(v: Vec3) -> [f32; 4] {
    [v.x, v.y, v.z, 0.0]
}
fn gpu_pose(p: &Pose) -> GpuPose {
    GpuPose {
        p: v4(p.position),
        axes: [v4(p.frame.x), v4(p.frame.y), v4(p.frame.z)],
    }
}
fn gpu_obstacle(o: &Obstacle) -> GpuObstacle {
    let (kind, size) = match o.shape {
        Shape::Plane { normal } => (0.0, v4(normal.normalize_or_zero())),
        Shape::Sphere { radius } => (1.0, [radius, 0.0, 0.0, 0.0]),
        Shape::Capsule {
            half_length,
            radius,
        } => (2.0, [half_length, radius, 0.0, 0.0]),
        Shape::Cylinder {
            radius,
            half_height,
            rounding,
        } => (3.0, [radius, half_height, rounding, 0.0]),
        Shape::Box { half, rounding } => (4.0, [half.x, half.y, half.z, rounding]),
    };
    GpuObstacle {
        size,
        kind: [kind, o.friction, 0.0, 0.0],
        a: gpu_pose(&o.from),
        b: gpu_pose(&o.to),
    }
}

const PASSES: [&str; 17] = [
    "gradient",
    "total_gradient",
    "encode",
    "aggregate",
    "next_scale",
    "cut_move",
    "advance",
    "forces",
    "begin",
    "choose_query",
    "cut_start",
    "start",
    "finish",
    "clear",
    "measure",
    "insert",
    "pair_triangles",
];
const PAIR_EDGES: &str = "pair_edges";

/// The compiled passes, for one width of network: shared by every cloth.
pub struct GpuPipelines {
    device: Arc<wgpu::Device>,
    queue: Arc<wgpu::Queue>,
    layout: wgpu::BindGroupLayout,
    passes: Vec<(&'static str, wgpu::ComputePipeline)>,
    width: usize,
}

impl GpuPipelines {
    /// `None` for a network whose width is not a multiple of four, or too
    /// wide for a workgroup.
    pub fn new(
        device: Arc<wgpu::Device>,
        queue: Arc<wgpu::Queue>,
        width: usize,
    ) -> Option<GpuPipelines> {
        let most = device.limits().max_compute_invocations_per_workgroup as usize;
        if !width.is_multiple_of(4) || width > most {
            return None;
        }
        let source = format!(
            "const W4: u32 = {}u;\nconst WIDE: u32 = {width}u;\n{}",
            width / 4,
            include_str!("gpu.wgsl")
        );
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("cloth"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let entry =
            |binding: u32, ty: wgpu::BufferBindingType, dynamic: bool| wgpu::BindGroupLayoutEntry {
                binding,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty,
                    has_dynamic_offset: dynamic,
                    min_binding_size: None,
                },
                count: None,
            };
        let read = wgpu::BufferBindingType::Storage { read_only: true };
        let write = wgpu::BufferBindingType::Storage { read_only: false };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("cloth"),
            entries: &[
                entry(0, wgpu::BufferBindingType::Uniform, true),
                entry(1, read, false),
                entry(2, read, false),
                entry(3, write, false),
                entry(4, write, false),
                entry(5, write, false),
                entry(6, write, false),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("cloth"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let passes = PASSES
            .into_iter()
            .chain([PAIR_EDGES])
            .map(|name| {
                let p = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: Some(name),
                    layout: Some(&pipeline_layout),
                    module: &module,
                    entry_point: Some(name),
                    compilation_options: Default::default(),
                    cache: None,
                });
                (name, p)
            })
            .collect();
        Some(GpuPipelines {
            device,
            queue,
            layout,
            passes,
            width,
        })
    }

    #[cfg(test)]
    pub(crate) fn wait(&self) {
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
    }
}

/// A frame under way: which time step, and how many of its iterations are in.
#[derive(Clone, Copy)]
struct Job {
    steps: u32,
    step: u32,
    /// `None` before the time step's start.
    iteration: Option<u32>,
}

struct Pending {
    epoch: u64,
    ready: Arc<AtomicBool>,
}

/// A [`Cloth`] stepped on a GPU. Call [`step`](Self::step) in place of
/// [`Cloth::step`]; changes to the cloth in between — pins, colliders,
/// fabric, a reset — are picked up.
pub struct GpuCloth {
    pipes: Arc<GpuPipelines>,
    net: Arc<NedoNet>,
    /// What the buffers were built from.
    built: Implicit,
    edits: u32,
    params: Params,
    uniform: wgpu::Buffer,
    stride: u32,
    slots: u32,
    mesh: wgpu::Buffer,
    state: wgpu::Buffer,
    bind: wgpu::BindGroup,
    staging: [wgpu::Buffer; 2],
    pending: [Option<Pending>; 2],
    next: usize,
    epoch: u64,
    job: Option<Job>,
    /// Whether to wait for each frame's result (native, tests), or take it up
    /// when it is there (a browser).
    pub wait: bool,
}

fn put_corners(
    words: &mut Vec<u32>,
    n: usize,
    of: impl Iterator<Item = (u32, u32)> + Clone,
) -> u32 {
    let at = words.len() as u32;
    let mut start = vec![0u32; n + 1];
    for (i, _) in of.clone() {
        start[i as usize + 1] += 1;
    }
    for i in 0..n {
        start[i + 1] += start[i];
    }
    let mut fill = start.clone();
    let mut refs = vec![0u32; start[n] as usize];
    for (i, r) in of {
        refs[fill[i as usize] as usize] = r;
        fill[i as usize] += 1;
    }
    // offsets count from the section's start
    words.extend(start.iter().map(|s| s + n as u32 + 1));
    words.extend(refs);
    at
}

impl GpuCloth {
    /// `None` when `net`'s width does not match the pipelines'.
    pub fn new(pipes: Arc<GpuPipelines>, cloth: &Cloth) -> Option<GpuCloth> {
        let net = cloth.net().unwrap_or_else(default_net);
        if net.width() != pipes.width {
            return None;
        }
        Some(Self::build(pipes, net, cloth))
    }

    fn build(pipes: Arc<GpuPipelines>, net: Arc<NedoNet>, cloth: &Cloth) -> GpuCloth {
        let built = cloth.build_implicit();
        let d = &pipes.device;
        let sheet = &built.sheet;
        let n = sheet.mass.len();
        let mut words: Vec<u32> = Vec::new();
        let node_at = 0;
        for m in &sheet.mass {
            words.extend([m.to_bits(), 0]);
        }
        let near_at = words.len() as u32;
        words.extend(sheet.start.iter().map(|s| s + n as u32 + 1));
        words.extend(&sheet.nbr);
        let corners = |k: usize, v: &[u32]| {
            v.iter()
                .enumerate()
                .map(|(c, &i)| (i, (4 * k + c) as u32))
                .collect::<Vec<_>>()
        };
        let tri_corners: Vec<_> = sheet
            .tris
            .iter()
            .enumerate()
            .flat_map(|(k, t)| corners(k, &t.v))
            .collect();
        let corner_at = put_corners(&mut words, n, tri_corners.iter().copied());
        let bend_corners: Vec<_> = sheet
            .bends
            .iter()
            .enumerate()
            .flat_map(|(k, b)| corners(k, &b.v))
            .collect();
        let hinge_at = put_corners(&mut words, n, bend_corners.iter().copied());
        let tri_at = words.len() as u32;
        for t in &sheet.tris {
            words.extend(t.v);
            words.extend(
                [
                    t.grad[1][0],
                    t.grad[1][1],
                    t.grad[2][0],
                    t.grad[2][1],
                    t.area,
                ]
                .map(f32::to_bits),
            );
        }
        let bend_at = words.len() as u32;
        for b in &sheet.bends {
            words.extend(b.v);
            words.extend([b.rest.to_bits(), b.k.to_bits()]);
        }
        let edge_at = words.len() as u32;
        words.extend(built.contact.edges.iter().flatten());
        let vert_at = words.len() as u32;
        words.extend(&built.contact.verts);
        let rest_at = words.len() as u32;
        words.extend(
            cloth
                .rest_positions()
                .iter()
                .flat_map(|p| p.to_array().map(f32::to_bits)),
        );
        // written every frame
        let wind_at = words.len() as u32;
        words.extend(std::iter::repeat_n(0, 3 * sheet.tris.len()));
        let hold_at = words.len() as u32;
        words.extend(std::iter::repeat_n(0, 8 * n));

        let (tris, edges) = (sheet.tris.len(), built.contact.edges.len());
        let tri_heads = (2 * tris).next_power_of_two().max(2);
        let edge_heads = (2 * edges).next_power_of_two().max(2);
        let pair_cap = 64 * n;
        let tri_head = 8u32;
        let tri_next = tri_head + tri_heads as u32;
        let edge_head = tri_next + tris as u32;
        let edge_next = edge_head + edge_heads as u32;
        let pair_head = edge_next + edges as u32;
        let pair_next = pair_head + n as u32;
        let at_words = pair_next + 4 * pair_cap as u32;

        let m = &sheet.membrane;
        let s = &sheet.settings;
        let zero = GpuPose::zeroed();
        let params = Params {
            n: n as u32,
            tris: tris as u32,
            edges: edges as u32,
            verts: built.contact.verts.len() as u32,
            node_at,
            near_at,
            corner_at,
            hinge_at,
            tri_at,
            bend_at,
            edge_at,
            vert_at,
            rest_at,
            wind_at,
            hold_at,
            pair_cap: pair_cap as u32,
            tri_head,
            tri_next,
            edge_head,
            edge_next,
            pair_head,
            pair_next,
            tri_mask: tri_heads as u32 - 1,
            edge_mask: edge_heads as u32 - 1,
            h: 0.0,
            t: 0.0,
            self_on: sheet.self_collision as u32,
            obstacles: 0,
            mu: m.mu,
            lambda: m.lambda,
            warp: m.warp,
            weft: m.weft,
            contact_r: s.contact_radius,
            contact_k: s.contact_stiffness,
            collider_r: s.collider_radius,
            collider_k: s.collider_stiffness,
            friction: sheet.fabric.friction,
            slip: s.friction_speed,
            spacing: sheet.spacing,
            density: sheet.fabric.density,
            gravity: [0.0; 4],
            air: [0.0; 4],
            ob: [GpuObstacle {
                size: [0.0; 4],
                kind: [0.0; 4],
                a: zero,
                b: zero,
            }; MAX_OBSTACLES],
        };

        let buffer = |label: &str, size: usize, usage: wgpu::BufferUsages| {
            d.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: size.max(16) as u64,
                usage: usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let storage = wgpu::BufferUsages::STORAGE;
        let w4 = pipes.width / 4;
        let stride = (std::mem::size_of::<Params>() as u32)
            .next_multiple_of(d.limits().min_uniform_buffer_offset_alignment.max(16));
        let slots = 16;
        let uniform = buffer(
            "cloth parameters",
            (stride * slots) as usize,
            wgpu::BufferUsages::UNIFORM,
        );
        let mesh = buffer("cloth mesh", 4 * words.len(), storage);
        pipes
            .queue
            .write_buffer(&mesh, 0, bytemuck::cast_slice(&words));
        let table = weight_table(&net);
        let weights = buffer("cloth network", 16 * table.len(), storage);
        pipes
            .queue
            .write_buffer(&weights, 0, bytemuck::cast_slice(&table));
        let state = buffer(
            "cloth state",
            16 * (SECTIONS * n + 2),
            storage | wgpu::BufferUsages::COPY_SRC,
        );
        let latents = buffer("cloth latents", 16 * w4 * (2 * n), storage);
        let pairs = buffer("cloth pairs", 28 * pair_cap, storage);
        let at = buffer("cloth lists", 4 * at_words as usize, storage);
        let bind = d.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("cloth"),
            layout: &pipes.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &uniform,
                        offset: 0,
                        size: wgpu::BufferSize::new(std::mem::size_of::<Params>() as u64),
                    }),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: mesh.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: weights.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: state.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: latents.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: pairs.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: at.as_entire_binding(),
                },
            ],
        });
        let staging =
            std::array::from_fn(|_| buffer("cloth readback", 32 * n, wgpu::BufferUsages::MAP_READ));
        let mut out = GpuCloth {
            pipes: pipes.clone(),
            net,
            built,
            edits: cloth.edits(),
            params,
            uniform,
            stride,
            slots,
            mesh,
            state,
            bind,
            staging,
            pending: [None, None],
            next: 0,
            epoch: 0,
            job: None,
            wait: !cfg!(target_arch = "wasm32"),
        };
        out.upload(cloth);
        out
    }

    /// Positions and velocities from the cloth, and no history.
    fn upload(&mut self, cloth: &Cloth) {
        let n = self.params.n as usize;
        let mut s = vec![[0f32; 4]; SECTIONS * n + 2];
        for i in 0..n {
            s[i] = v4(cloth.positions()[i]);
            s[n + i] = v4(cloth.velocities()[i]);
            s[2 * n + i] = s[n + i];
        }
        s[SECTIONS * n] = [0.0, 1.0, 0.0, 0.0];
        self.pipes
            .queue
            .write_buffer(&self.state, 0, bytemuck::cast_slice(&s));
        self.edits = cloth.edits();
        self.epoch += 1;
    }

    /// Follows changes made to the cloth since the last frame.
    fn sync(&mut self, cloth: &Cloth) {
        let s = &self.built.sheet;
        let same = self.built.topology == cloth.topology_version()
            && s.fabric == *cloth.fabric()
            && s.settings == cloth.settings.implicit
            && s.self_collision == cloth.settings.self_collision
            && self.net == cloth.net().unwrap_or_else(default_net);
        if !same {
            let net = cloth.net().unwrap_or_else(default_net);
            if net.width() == self.pipes.width {
                let wait = self.wait;
                *self = Self::build(self.pipes.clone(), net, cloth);
                self.wait = wait;
            }
        } else if self.edits != cloth.edits() {
            self.upload(cloth);
        }
    }

    /// Whether results of the last frames are still on their way: a caller
    /// that steps on regardless piles up work the GPU has no time for.
    pub fn busy(&self) -> bool {
        self.pending
            .iter()
            .all(|p| p.as_ref().is_some_and(|p| !p.ready.load(Ordering::Acquire)))
    }

    /// Advances by `dt` seconds.
    pub fn step(&mut self, cloth: &mut Cloth, dt: f32) {
        if !self.wait {
            self.collect(cloth);
        }
        if !self.begin(cloth, dt) {
            return;
        }
        self.slice(u32::MAX, || {});
        if self.wait {
            let _ = self.pipes.device.poll(wgpu::PollType::wait_indefinitely());
            self.collect(cloth);
        }
    }

    /// Starts a frame of `dt` seconds, for [`slice`](Self::slice) to run;
    /// whether there is one to run. A frame not yet finished is given up.
    pub fn begin(&mut self, cloth: &mut Cloth, dt: f32) -> bool {
        self.job = None;
        let dt = dt.min(cloth.settings.max_step);
        if dt <= 0.0 {
            return false;
        }
        self.sync(cloth);
        let set = cloth.settings.implicit;
        let steps = ((dt / set.step.max(1e-5) - 1e-3).ceil().max(1.0) as u32).min(self.slots);
        let h = dt / steps as f32;
        let queue = self.pipes.queue.clone();

        // where the held particles go this frame
        let mut hold = vec![[0u32; 8]; self.params.n as usize];
        for (i, from, to) in cloth.held() {
            let (a, b) = (
                from.to_array().map(f32::to_bits),
                to.to_array().map(f32::to_bits),
            );
            hold[i as usize] = [a[0], a[1], a[2], 0, b[0], b[1], b[2], 1];
        }
        let section = |at: u32| 4 * at as u64;
        queue.write_buffer(
            &self.mesh,
            section(self.params.hold_at),
            bytemuck::cast_slice(&hold),
        );
        let mut p = self.params;
        p.gravity = v4(cloth.settings.gravity);
        if cloth.settings.aerodynamics {
            let wind = cloth.air(cloth.time() + 0.5 * dt);
            queue.write_buffer(&self.mesh, section(p.wind_at), bytemuck::cast_slice(&wind));
            let half = 0.5 * cloth.settings.wind.air_density;
            p.air = [
                half * cloth.fabric().drag,
                half * cloth.fabric().skin_drag,
                1.0,
                0.0,
            ];
        }
        p.h = h;
        p.air[3] = self.built.sheet.softness(h);
        let mut obs = Vec::new();
        for s in 0..steps {
            let (t0, t1) = (s as f32 / steps as f32, (s + 1) as f32 / steps as f32);
            obstacles(cloth.colliders(), cloth.fabric(), t0, t1, &mut obs);
            obs.truncate(MAX_OBSTACLES);
            p.t = t1;
            p.obstacles = obs.len() as u32;
            for (a, b) in p.ob.iter_mut().zip(&obs) {
                *a = gpu_obstacle(b);
            }
            queue.write_buffer(
                &self.uniform,
                (s * self.stride) as u64,
                bytemuck::bytes_of(&p),
            );
        }

        self.job = Some(Job {
            steps,
            step: 0,
            iteration: None,
        });
        cloth.arrive(dt);
        true
    }

    /// Submits about `most` iterations of the frame begun, and calls `done`
    /// when the GPU has finished them; submit the next then, and not before.
    /// Returns whether that was the frame's last slice: once it is done,
    /// [`collect`](Self::collect) has the result.
    pub fn slice(&mut self, most: u32, done: impl FnOnce() + Send + 'static) -> bool {
        let Some(mut job) = self.job.take() else {
            done();
            return true;
        };
        let p = self.params;
        let iterations = self.built.sheet.settings.iterations.max(1);
        let mut enc = self
            .pipes
            .device
            .create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_compute_pass(&Default::default());
            let n = p.n;
            let each = n.div_ceil(64);
            let mut left = most.max(1);
            while job.step < job.steps && left > 0 {
                pass.set_bind_group(0, &self.bind, &[job.step * self.stride]);
                let mut run = |name: &str, groups: u32| {
                    let (_, pipe) = self
                        .pipes
                        .passes
                        .iter()
                        .find(|(k, _)| *k == name)
                        .expect("a pass");
                    pass.set_pipeline(pipe);
                    pass.dispatch_workgroups(groups.min(65535), groups.div_ceil(65535).max(1), 1);
                };
                let gather = |run: &mut dyn FnMut(&str, u32)| {
                    if p.self_on != 0 {
                        // the pairs' own links need no clearing
                        run("clear", p.pair_next.max(n).div_ceil(64));
                        run("measure", p.tris.max(p.edges).div_ceil(64));
                        run("insert", p.tris.max(p.edges).div_ceil(64));
                        run("pair_triangles", p.verts.div_ceil(64));
                        run(PAIR_EDGES, p.edges.div_ceil(64));
                    }
                };
                // the start of a time step counts as an iteration: it
                // costs more than one
                let mut k = job.iteration.unwrap_or_else(|| {
                    run("forces", each);
                    run("begin", each);
                    run("choose_query", 1);
                    gather(&mut run);
                    run("cut_start", each);
                    run("start", each);
                    left -= 1;
                    0
                });
                while k < iterations && left > 0 {
                    if k.is_multiple_of(REGATHER) {
                        gather(&mut run);
                    }
                    run("gradient", each);
                    run("total_gradient", 1);
                    run("encode", n);
                    run("aggregate", n);
                    run("next_scale", 1);
                    run("cut_move", each);
                    run("advance", each + 1);
                    k += 1;
                    left -= 1;
                }
                job.iteration = Some(k);
                if k == iterations {
                    run("finish", each);
                    job.step += 1;
                    job.iteration = None;
                }
            }
        }
        let last = job.step == job.steps;
        // read back, unless both buffers are still on their way
        let slot = self.next;
        let read = last && self.pending[slot].is_none();
        if read {
            enc.copy_buffer_to_buffer(&self.state, 0, &self.staging[slot], 0, 32 * p.n as u64);
        }
        self.pipes.queue.submit([enc.finish()]);
        if !last {
            self.job = Some(job);
        }
        if read {
            let ready = Arc::new(AtomicBool::new(false));
            let flag = ready.clone();
            self.staging[slot]
                .slice(..)
                .map_async(wgpu::MapMode::Read, move |r| {
                    if r.is_ok() {
                        flag.store(true, Ordering::Release);
                    }
                    done();
                });
            self.pending[slot] = Some(Pending {
                epoch: self.epoch,
                ready,
            });
            self.next = 1 - slot;
        } else {
            self.pipes.queue.on_submitted_work_done(done);
        }
        last
    }

    /// Takes up results that have arrived, oldest first.
    pub fn collect(&mut self, cloth: &mut Cloth) {
        for slot in [self.next, 1 - self.next] {
            let Some(p) = &self.pending[slot] else {
                continue;
            };
            if !p.ready.load(Ordering::Acquire) {
                continue;
            }
            let current = p.epoch == self.epoch && self.edits == cloth.edits();
            self.pending[slot] = None;
            if current {
                let n = self.params.n as usize;
                if let Ok(view) = self.staging[slot].slice(..).get_mapped_range() {
                    let v: Vec<[f32; 4]> = bytemuck::pod_collect_to_vec(&view[..]);
                    let at = |i: usize| Vec3::new(v[i][0], v[i][1], v[i][2]);
                    if (0..2 * n).all(|i| at(i).is_finite()) {
                        cloth.take(n, at);
                    }
                }
            }
            self.staging[slot].unmap();
        }
    }
}

/// The weights as the shader reads them: rows of whole vectors.
fn weight_table(net: &NedoNet) -> Vec<[f32; 4]> {
    let mut out = Vec::new();
    for ((name, [m, n]), p) in NedoNet::layout(net.width()).iter().zip(&net.params) {
        // a column is a row of its own
        let n = if *name == "scale2_w" { *m } else { *n };
        for row in p.chunks_exact(n) {
            for c in row.chunks(4) {
                let mut v = [0.0; 4];
                v[..c.len()].copy_from_slice(c);
                out.push(v);
            }
        }
    }
    out
}
