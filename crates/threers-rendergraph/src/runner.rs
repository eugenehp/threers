//! Running a planned frame, and keeping its textures for the next.

use crate::graph::{one, Context, Desc, Graph, Imported, Usage, Work};
use crate::plan::{plan, GraphError, Part, ResourceId};
use crate::timer::Timer;

/// Frames an unused texture is kept, for graphs that change back and forth.
const KEEP: u64 = 4;

#[derive(PartialEq, Clone, Copy)]
enum Needs {
    Texture(wgpu::TextureUsages),
    Buffer(wgpu::BufferUsages),
}

enum Memory {
    Texture(wgpu::Texture),
    Buffer(wgpu::Buffer),
}

struct Pooled {
    desc: Desc,
    needs: Needs,
    memory: Memory,
    used: u64,
}

/// One pass's time on the GPU.
#[derive(Debug, Clone, PartialEq)]
pub struct PassTime {
    /// The pass.
    pub name: String,
    /// Milliseconds.
    pub ms: f32,
}

/// What the last frame came to.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Report {
    /// The passes that ran, in order.
    pub ran: Vec<String>,
    /// The passes nothing needed.
    pub dropped: Vec<String>,
    /// Transient resources in use, as declared.
    pub transient: usize,
    /// How many physical ones they took.
    pub physical: usize,
    /// Bytes the transient resources would take each on its own.
    pub transient_bytes: u64,
    /// Bytes they take.
    pub physical_bytes: u64,
}

/// Runs graphs, keeping textures and timers between frames. One per renderer.
pub struct Runner {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pool: Vec<Pooled>,
    frame: u64,
    timing: bool,
    timer: Option<Timer>,
    report: Report,
}

impl Runner {
    /// A runner with nothing allocated.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        Self {
            device: device.clone(),
            queue: queue.clone(),
            pool: Vec::new(),
            frame: 0,
            timing: false,
            timer: None,
            report: Report::default(),
        }
    }

    /// Times each raster and compute pass. Needs `TIMESTAMP_QUERY`; without
    /// it [`times`](Self::times) stays empty.
    pub fn set_timing(&mut self, on: bool) {
        self.timing = on;
        if !on {
            self.timer = None;
        }
    }

    /// Each timed pass of a recent frame, a few behind the last.
    pub fn times(&self) -> Vec<PassTime> {
        self.timer.as_ref().map_or_else(Vec::new, |t| {
            t.times
                .iter()
                .map(|(name, ms)| PassTime {
                    name: name.clone(),
                    ms: *ms,
                })
                .collect()
        })
    }

    /// What the last frame ran, dropped and allocated.
    pub fn report(&self) -> &Report {
        &self.report
    }

    /// Plans the graph, runs it and submits it.
    ///
    /// # Errors
    ///
    /// A [`GraphError`] naming the pass at fault, with nothing run. What wgpu
    /// itself refuses is reported the way it reports everything.
    pub fn run(&mut self, graph: Graph<'_>) -> Result<(), GraphError> {
        if let Some(error) = graph.error {
            return Err(error);
        }
        let plan = plan(&graph.resources, &graph.nodes)?;
        self.frame += 1;

        // What each physical resource is put to, by everything that shares it.
        let mut needs: Vec<Option<Needs>> = vec![None; plan.physical.len()];
        let mut last = vec![0; graph.resources.len()];
        for &p in &plan.passes {
            for (u, usage) in graph.nodes[p].uses.iter().zip(&graph.passes[p].usages) {
                last[u.resource.index()] = p;
                let Some(slot) = plan.slots[u.resource.index()] else {
                    continue;
                };
                let need = &mut needs[slot];
                *need = Some(match (*need, *usage) {
                    (Some(Needs::Texture(a)), Usage::Texture(b)) => Needs::Texture(a | b),
                    (Some(Needs::Buffer(a)), Usage::Buffer(b)) => Needs::Buffer(a | b),
                    (_, Usage::Texture(b)) => Needs::Texture(b),
                    (_, Usage::Buffer(b)) => Needs::Buffer(b),
                });
            }
        }
        let mut homes = Vec::with_capacity(plan.physical.len());
        for (id, need) in plan.physical.iter().zip(&needs) {
            let r = &graph.resources[id.index()];
            let need = need.unwrap_or(Needs::Buffer(wgpu::BufferUsages::empty()));
            homes.push(self.take(r.desc, need, &r.name));
        }

        let mut textures: Vec<Option<&wgpu::Texture>> = Vec::with_capacity(graph.resources.len());
        let mut buffers: Vec<Option<&wgpu::Buffer>> = Vec::with_capacity(graph.resources.len());
        for (imported, slot) in graph.imported.iter().zip(&plan.slots) {
            let (texture, buffer) = match (imported, slot) {
                (Some(Imported::Texture(t)), _) => (Some(*t), None),
                (Some(Imported::Buffer(b)), _) => (None, Some(*b)),
                (None, Some(slot)) => match &self.pool[homes[*slot]].memory {
                    Memory::Texture(t) => (Some(t), None),
                    Memory::Buffer(b) => (None, Some(b)),
                },
                (None, None) => (None, None),
            };
            textures.push(texture);
            buffers.push(buffer);
        }

        let size = |id: &ResourceId| match graph.resources[id.index()].desc {
            Desc::Texture(t) => t.bytes(),
            Desc::Buffer(size) => size,
        };
        let transient: Vec<ResourceId> = (0..graph.resources.len())
            .filter(|&r| plan.slots[r].is_some())
            .map(ResourceId::from_index)
            .collect();
        let mut kept = vec![false; graph.nodes.len()];
        plan.passes.iter().for_each(|&p| kept[p] = true);
        let names = |ran: bool| {
            (graph.nodes.iter().zip(&kept))
                .filter(|(_, k)| **k == ran)
                .map(|(n, _)| n.name.clone())
                .collect()
        };
        self.report = Report {
            ran: names(true),
            dropped: names(false),
            transient: transient.len(),
            physical: plan.physical.len(),
            transient_bytes: transient.iter().map(size).sum(),
            physical_bytes: plan.physical.iter().map(size).sum(),
        };

        if self.timing
            && !self
                .timer
                .as_ref()
                .is_some_and(|t| t.fits(plan.passes.len()))
        {
            self.timer = Timer::new(&self.device, &self.queue, plan.passes.len());
        }
        let timed = self.timer.as_mut().is_some_and(Timer::begin);
        let mut timer = self.timer.as_mut().filter(|_| timed);

        let new_encoder = || {
            self.device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("render graph"),
                })
        };
        let mut encoder = new_encoder();
        for (at, pass) in graph.passes.into_iter().enumerate() {
            if !kept[at] {
                continue;
            }
            let node = &graph.nodes[at];
            let context = Context {
                device: &self.device,
                queue: &self.queue,
                node,
                textures: &textures,
                buffers: &buffers,
            };
            match pass.work {
                Work::Raster(run) => {
                    // A transient attachment no later pass uses need never
                    // leave a tile GPU's own memory.
                    let store = |id: ResourceId| {
                        if plan.slots[id.index()].is_some() && last[id.index()] == at {
                            wgpu::StoreOp::Discard
                        } else {
                            wgpu::StoreOp::Store
                        }
                    };
                    let view =
                        |id: ResourceId, part: Part| one(context.texture(id), part.mip, part.layer);
                    let views: Vec<_> = pass
                        .colors
                        .iter()
                        .map(|c| {
                            (
                                view(c.target, c.part),
                                c.resolve.map(|r| view(r, Part::one(0, 0))),
                            )
                        })
                        .collect();
                    let colors: Vec<_> = pass
                        .colors
                        .iter()
                        .zip(&views)
                        .map(|(c, (target, resolve))| {
                            Some(wgpu::RenderPassColorAttachment {
                                view: target,
                                depth_slice: None,
                                resolve_target: resolve.as_ref(),
                                ops: wgpu::Operations {
                                    load: c.clear.map_or(wgpu::LoadOp::Load, wgpu::LoadOp::Clear),
                                    store: store(c.target),
                                },
                            })
                        })
                        .collect();
                    let depth_view = pass.depth.as_ref().map(|d| view(d.target, d.part));
                    let depth = pass.depth.as_ref().zip(depth_view.as_ref()).map(|(d, v)| {
                        let format = context.texture(d.target).format();
                        wgpu::RenderPassDepthStencilAttachment {
                            view: v,
                            depth_ops: (d.write && format.has_depth_aspect()).then(|| {
                                wgpu::Operations {
                                    load: d.clear.map_or(wgpu::LoadOp::Load, wgpu::LoadOp::Clear),
                                    store: store(d.target),
                                }
                            }),
                            stencil_ops: (d.write && format.has_stencil_aspect()).then(|| {
                                wgpu::Operations {
                                    load: d
                                        .clear
                                        .map_or(wgpu::LoadOp::Load, |_| wgpu::LoadOp::Clear(0)),
                                    store: store(d.target),
                                }
                            }),
                        }
                    });
                    let mut rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some(&node.name),
                        color_attachments: &colors,
                        depth_stencil_attachment: depth,
                        timestamp_writes: timer.as_mut().and_then(|t| t.raster(&node.name)),
                        occlusion_query_set: None,
                        multiview_mask: None,
                    });
                    run(&context, &mut rp);
                }
                Work::Compute(run) => {
                    let mut cp = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                        label: Some(&node.name),
                        timestamp_writes: timer.as_mut().and_then(|t| t.compute(&node.name)),
                    });
                    run(&context, &mut cp);
                }
                Work::Encode(run) => {
                    encoder.push_debug_group(&node.name);
                    run(&context, &mut encoder);
                    encoder.pop_debug_group();
                }
                Work::External(run) => {
                    let done = std::mem::replace(&mut encoder, new_encoder());
                    self.queue.submit([done.finish()]);
                    run(&context);
                }
            }
        }
        if let Some(timer) = &timer {
            timer.resolve(&mut encoder);
        }
        self.queue.submit([encoder.finish()]);
        if let Some(timer) = timer {
            timer.end();
        }
        if self.timer.is_some() {
            // Runs the callback of a readback that has finished; waits for
            // nothing.
            let _ = self.device.poll(wgpu::PollType::Poll);
        }
        let frame = self.frame;
        self.pool.retain(|p| frame - p.used <= KEEP);
        Ok(())
    }

    /// A pooled resource this frame has not used yet, made if there is none.
    fn take(&mut self, desc: Desc, needs: Needs, name: &str) -> usize {
        let found = self.pool.iter().position(|p| {
            p.used != self.frame
                && p.desc == desc
                && match (p.needs, needs) {
                    (Needs::Texture(has), Needs::Texture(wants)) => has.contains(wants),
                    (Needs::Buffer(has), Needs::Buffer(wants)) => has.contains(wants),
                    _ => false,
                }
        });
        if let Some(at) = found {
            self.pool[at].used = self.frame;
            return at;
        }
        let memory = match (desc, needs) {
            (Desc::Texture(d), Needs::Texture(usage)) => {
                Memory::Texture(self.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some(name),
                    size: wgpu::Extent3d {
                        width: d.width,
                        height: d.height,
                        depth_or_array_layers: d.layers,
                    },
                    mip_level_count: d.mips,
                    sample_count: d.samples,
                    dimension: wgpu::TextureDimension::D2,
                    format: d.format,
                    usage,
                    view_formats: &[],
                }))
            }
            // `WrongKind` has ruled out a texture put to a buffer's use.
            (desc, needs) => Memory::Buffer(self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(name),
                size: match desc {
                    Desc::Buffer(size) => size,
                    Desc::Texture(_) => 0,
                },
                usage: match needs {
                    Needs::Buffer(usage) => usage,
                    Needs::Texture(_) => wgpu::BufferUsages::empty(),
                },
                mapped_at_creation: false,
            })),
        };
        self.pool.push(Pooled {
            desc,
            needs,
            memory,
            used: self.frame,
        });
        self.pool.len() - 1
    }
}
