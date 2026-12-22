//! The trained denoiser ([`Denoiser`]) on the GPU: the same network, the same
//! tiles, through one compute kernel (`denoise_gpu.wgsl`).
//!
//! The CPU forward pass takes about 0.7 s a 128×128 tile on one core — a
//! finished render, not a viewport. Here each of the twelve convolutions is
//! one dispatch over the tile, four output channels to an invocation, with
//! pooling, upsampling and the skip concatenations folded into how each
//! convolution reads its input, so the only memory traffic is the
//! convolutions' own. An invocation computes sixteen output channels of one
//! pixel, so each input tap is read once for all of them. Two storage buffers (the weights and an arena for the
//! activations), within WebGPU's baseline everywhere.
//!
//! Tiles are cut by the same [`TilePlan`] and merged by the same
//! [`Denoiser::merge_tile`] as the CPU path, so the two produce the same frame
//! to float rounding — what `gpu_and_cpu_denoise_the_same` checks.
//!
//! ```no_run
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! use threers::raytrace::denoise_net::{Denoiser, TilePlan};
//! use threers::raytrace::denoise_gpu::GpuDenoiser;
//! let net = Denoiser::open("weights.bin")?;
//! let gpu = GpuDenoiser::headless(&net)?;
//! # let (input, w, h) = (vec![0.0f32; 9 * 64 * 64], 64, 64);
//! let plan = TilePlan::new(w, h, 256, 32);
//! let denoised = gpu.denoise_frame(&input, w, h, &plan)?;
//! # Ok(()) }
//! ```

use super::denoise_net::{DenoiseError, Denoiser, TilePlan, Widths, OUT_CHANNELS, TILE_MULTIPLE};
use std::sync::Arc;

/// Bytes between one dispatch's parameters and the next in the uniform
/// buffer: WebGPU's minimum dynamic-offset alignment.
const PARAM_STRIDE: u64 = 256;
const NO_RESIDUAL: u32 = u32::MAX;

#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    w: u32,
    h: u32,
    in_a: u32,
    in_b: u32,
    out_ch: u32,
    mode_a: u32,
    relu: u32,
    residual: u32,
    off_a: u32,
    off_b: u32,
    off_out: u32,
    off_w: u32,
}

/// Where each activation of a `w × h` tile lives in the arena, in floats.
#[derive(Debug, Clone, Copy)]
struct Layout {
    input: u32,
    enc0: u32,
    enc1: u32,
    enc2: u32,
    enc3: u32,
    mid: u32,
    u3: u32,
    d3: u32,
    u2: u32,
    d2: u32,
    u1: u32,
    d1: u32,
    out: u32,
    total: u64,
}

impl Layout {
    fn new(inputs: usize, wd: Widths, w: usize, h: usize) -> Self {
        let (p0, p1, p2, p3) = (w * h, w * h / 4, w * h / 16, w * h / 64);
        let mut at = 0u64;
        let mut take = |n: usize| {
            let o = at as u32;
            at += n as u64;
            o
        };
        Self {
            input: take(inputs * p0),
            enc0: take(wd.level0 * p0),
            enc1: take(wd.level1 * p1),
            enc2: take(wd.level2 * p2),
            enc3: take(wd.level3 * p3),
            mid: take(wd.level3 * p3),
            u3: take(wd.level2 * p2),
            d3: take(wd.level2 * p2),
            u2: take(wd.level1 * p1),
            d2: take(wd.level1 * p1),
            u1: take(wd.level0 * p0),
            d1: take(wd.level0 * p0),
            out: take(OUT_CHANNELS * p0),
            total: at,
        }
    }
}

/// [`Denoiser`] on a wgpu device.
pub struct GpuDenoiser {
    device: Arc<wgpu::Device>,
    queue: Arc<wgpu::Queue>,
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    weights: wgpu::Buffer,
    /// Each convolution's weights' offset in `weights` (in vec4s), and its
    /// output and input channels.
    convs: Vec<(u32, usize, usize)>,
    widths: Widths,
    inputs: usize,
    net: Arc<Denoiser>,
}

impl std::fmt::Debug for GpuDenoiser {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GpuDenoiser")
            .field("widths", &self.widths)
            .field("inputs", &self.inputs)
            .finish()
    }
}

impl GpuDenoiser {
    /// The network on `device`. The weights are uploaded once.
    pub fn new(net: &Denoiser, device: Arc<wgpu::Device>, queue: Arc<wgpu::Queue>) -> Self {
        // Transposed for the kernel: input channel, tap, then output
        // channels padded to 16, four to a vec4 — so the sixteen outputs an
        // invocation computes read their weights for a tap as four loads.
        let mut flat: Vec<f32> = Vec::with_capacity(net.parameter_count() * 2);
        let mut convs = Vec::new();
        for (out_ch, in_ch, w) in net.conv_weights() {
            let padded = out_ch.div_ceil(16) * 16;
            convs.push(((flat.len() / 4) as u32, out_ch, in_ch));
            for ic in 0..in_ch {
                for tap in 0..9 {
                    for oc in 0..padded {
                        flat.push(if oc < out_ch {
                            w[(oc * in_ch + ic) * 9 + tap]
                        } else {
                            0.0
                        });
                    }
                }
            }
        }
        let weights = crate::gpu::create_buffer_init(
            &device,
            &wgpu::util::BufferInitDescriptor {
                label: Some("denoiser weights"),
                contents: bytemuck::cast_slice(&flat),
                usage: wgpu::BufferUsages::STORAGE,
            },
        );
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("denoiser"),
            source: wgpu::ShaderSource::Wgsl(include_str!("denoise_gpu.wgsl").into()),
        });
        let entry = |binding: u32, ty: wgpu::BindingType| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty,
            count: None,
        };
        let storage = |read_only: bool| wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only },
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("denoiser"),
            entries: &[
                entry(
                    0,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: wgpu::BufferSize::new(
                            std::mem::size_of::<Params>() as u64
                        ),
                    },
                ),
                entry(1, storage(true)),
                entry(2, storage(false)),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("denoiser"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("denoiser conv"),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some("conv"),
            compilation_options: Default::default(),
            cache: None,
        });
        Self {
            device,
            queue,
            pipeline,
            layout,
            weights,
            convs,
            widths: net.widths(),
            inputs: net.inputs(),
            net: Arc::new(net.clone()),
        }
    }

    /// On a headless device of its own. Native only.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn headless(net: &Denoiser) -> Result<Self, super::RaytraceError> {
        let backend = super::gpu::GpuBackend::headless()?;
        Ok(Self::new(
            net,
            backend.device().clone(),
            backend.queue().clone(),
        ))
    }

    /// The twelve dispatches' parameters for a `w × h` tile laid out as `l`.
    fn params(&self, l: &Layout, w: u32, h: u32) -> [Params; 12] {
        let wd = self.widths;
        let (w1, h1, w2, h2, w3, h3) = (w / 2, h / 2, w / 4, h / 4, w / 8, h / 8);
        let c = |i: usize| self.convs[i];
        let p = |i: usize,
                 w: u32,
                 h: u32,
                 a: (u32, usize, u32),
                 b: Option<(u32, usize)>,
                 out: u32,
                 relu: bool| {
            let (off_w, out_ch, _) = c(i);
            Params {
                w,
                h,
                in_a: a.1 as u32,
                in_b: b.map_or(0, |b| b.1 as u32),
                out_ch: out_ch as u32,
                mode_a: a.2,
                relu: relu as u32,
                residual: NO_RESIDUAL,
                off_a: a.0,
                off_b: b.map_or(0, |b| b.0),
                off_out: out,
                off_w,
            }
        };
        let mut out = [
            p(0, w, h, (l.input, self.inputs, 0), None, l.enc0, true),
            p(1, w1, h1, (l.enc0, wd.level0, 1), None, l.enc1, true),
            p(2, w2, h2, (l.enc1, wd.level1, 1), None, l.enc2, true),
            p(3, w3, h3, (l.enc2, wd.level2, 1), None, l.enc3, true),
            p(4, w3, h3, (l.enc3, wd.level3, 0), None, l.mid, true),
            p(5, w2, h2, (l.mid, wd.level3, 2), None, l.u3, true),
            p(
                6,
                w2,
                h2,
                (l.u3, wd.level2, 0),
                Some((l.enc2, wd.level2)),
                l.d3,
                true,
            ),
            p(7, w1, h1, (l.d3, wd.level2, 2), None, l.u2, true),
            p(
                8,
                w1,
                h1,
                (l.u2, wd.level1, 0),
                Some((l.enc1, wd.level1)),
                l.d2,
                true,
            ),
            p(9, w, h, (l.d2, wd.level1, 2), None, l.u1, true),
            p(
                10,
                w,
                h,
                (l.u1, wd.level0, 0),
                Some((l.enc0, wd.level0)),
                l.d1,
                true,
            ),
            p(11, w, h, (l.d1, wd.level0, 0), None, l.out, false),
        ];
        // The output is a correction to the colour it was given.
        out[11].residual = l.input;
        out
    }

    /// Denoise a whole frame tile by tile, as [`Denoiser::denoise_frame`].
    /// Blocks until done; native only.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn denoise_frame(
        &self,
        input: &[f32],
        frame_width: usize,
        frame_height: usize,
        plan: &TilePlan,
    ) -> Result<Vec<f32>, DenoiseError> {
        pollster::block_on(self.denoise_frame_async(input, frame_width, frame_height, plan))
    }

    /// [`Self::denoise_frame`] without blocking: what a browser needs, where
    /// waiting on the GPU would hang the page.
    pub async fn denoise_frame_async(
        &self,
        input: &[f32],
        frame_width: usize,
        frame_height: usize,
        plan: &TilePlan,
    ) -> Result<Vec<f32>, DenoiseError> {
        let wanted = self.inputs * frame_width * frame_height;
        if input.len() != wanted {
            return Err(DenoiseError::BadInputLength {
                wanted,
                got: input.len(),
            });
        }
        let patches: Vec<(Vec<f32>, usize, usize)> = plan
            .tiles
            .iter()
            .map(|t| self.net.extract_tile(input, frame_width, frame_height, t))
            .collect();
        let refs: Vec<(&[f32], usize, usize)> =
            patches.iter().map(|(p, w, h)| (&p[..], *w, *h)).collect();
        let outs = self.denoise_batch_async(&refs).await?;
        let mut frame = vec![0.0; OUT_CHANNELS * frame_width * frame_height];
        for ((tile, out), (_, pw, _)) in plan.tiles.iter().zip(&outs).zip(&patches) {
            self.net
                .merge_tile(out, *pw, tile, &mut frame, frame_width, frame_height);
        }
        Ok(frame)
    }

    /// One tile, as [`Denoiser::denoise`]. Blocks; native only.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn denoise(
        &self,
        input: &[f32],
        width: usize,
        height: usize,
    ) -> Result<Vec<f32>, DenoiseError> {
        Ok(self
            .denoise_batch(&[(input, width, height)])?
            .pop()
            .unwrap())
    }

    /// Several tiles — `(input, width, height)` each, as
    /// [`Denoiser::denoise`] takes them — in one submission each and one
    /// readback for all. Blocks; native only.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn denoise_batch(
        &self,
        tiles: &[(&[f32], usize, usize)],
    ) -> Result<Vec<Vec<f32>>, DenoiseError> {
        pollster::block_on(self.denoise_batch_async(tiles))
    }

    /// [`Self::denoise_batch`] without blocking.
    pub async fn denoise_batch_async(
        &self,
        tiles: &[(&[f32], usize, usize)],
    ) -> Result<Vec<Vec<f32>>, DenoiseError> {
        for &(input, w, h) in tiles {
            if w == 0
                || h == 0
                || !w.is_multiple_of(TILE_MULTIPLE)
                || !h.is_multiple_of(TILE_MULTIPLE)
            {
                return Err(DenoiseError::BadTileSize {
                    width: w,
                    height: h,
                });
            }
            let wanted = self.inputs * w * h;
            if input.len() != wanted {
                return Err(DenoiseError::BadInputLength {
                    wanted,
                    got: input.len(),
                });
            }
        }
        if tiles.is_empty() {
            return Ok(Vec::new());
        }
        // One arena and one parameter block, sized for the largest tile.
        let biggest = tiles
            .iter()
            .map(|&(_, w, h)| Layout::new(self.inputs, self.widths, w, h).total)
            .max()
            .unwrap();
        let arena = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("denoiser arena"),
            size: biggest * 4,
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_DST
                | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let uniforms = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("denoiser params"),
            size: PARAM_STRIDE * 12,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        // Every tile's output lands in one readback buffer, one slot a tile.
        let sizes: Vec<u64> = tiles
            .iter()
            .map(|&(_, w, h)| (OUT_CHANNELS * w * h * 4) as u64)
            .collect();
        let slots: Vec<u64> = sizes
            .iter()
            .scan(0u64, |at, &n| {
                let o = *at;
                *at += n;
                Some(o)
            })
            .collect();
        let readback = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("denoiser readback"),
            size: slots.last().unwrap() + sizes.last().unwrap(),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("denoiser"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &uniforms,
                        offset: 0,
                        size: wgpu::BufferSize::new(std::mem::size_of::<Params>() as u64),
                    }),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: self.weights.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: arena.as_entire_binding(),
                },
            ],
        });

        for (&(input, pw, ph), &slot) in tiles.iter().zip(&slots) {
            let l = Layout::new(self.inputs, self.widths, pw, ph);
            let params = self.params(&l, pw as u32, ph as u32);
            let mut block = vec![0u8; (PARAM_STRIDE * 12) as usize];
            for (i, p) in params.iter().enumerate() {
                let at = i * PARAM_STRIDE as usize;
                block[at..at + std::mem::size_of::<Params>()]
                    .copy_from_slice(bytemuck::bytes_of(p));
            }
            // Queued writes land before the next submission, in order: this
            // tile's input and parameters, then its dispatches.
            self.queue.write_buffer(&uniforms, 0, &block);
            self.queue
                .write_buffer(&arena, 0, bytemuck::cast_slice(input));
            let mut enc = self
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("denoise tile"),
                });
            {
                let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("denoise"),
                    timestamp_writes: None,
                });
                pass.set_pipeline(&self.pipeline);
                for (i, p) in params.iter().enumerate() {
                    pass.set_bind_group(0, &bind, &[(i as u64 * PARAM_STRIDE) as u32]);
                    pass.dispatch_workgroups(
                        p.w.div_ceil(8),
                        p.h.div_ceil(8),
                        p.out_ch.div_ceil(16),
                    );
                }
            }
            enc.copy_buffer_to_buffer(
                &arena,
                l.out as u64 * 4,
                &readback,
                slot,
                (OUT_CHANNELS * pw * ph * 4) as u64,
            );
            self.queue.submit([enc.finish()]);
        }

        let slice = readback.slice(..);
        // Natively the wait below runs the callback before it returns; in a
        // browser nothing may block, so the result is awaited instead.
        #[cfg(not(target_arch = "wasm32"))]
        let mapped_ok = {
            let (tx, rx) = std::sync::mpsc::channel();
            slice.map_async(wgpu::MapMode::Read, move |r| {
                let _ = tx.send(r);
            });
            let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
            rx.recv()
                .map_err(|e| format!("{e:?}"))
                .and_then(|r| r.map_err(|e| format!("{e:?}")))
        };
        #[cfg(target_arch = "wasm32")]
        let mapped_ok = {
            let (tx, rx) = futures_channel::oneshot::channel();
            slice.map_async(wgpu::MapMode::Read, move |r| {
                let _ = tx.send(r);
            });
            let _ = self.device.poll(wgpu::PollType::Poll);
            rx.await
                .map_err(|e| format!("{e:?}"))
                .and_then(|r| r.map_err(|e| format!("{e:?}")))
        };
        if let Err(e) = mapped_ok {
            return Err(DenoiseError::Unsupported(format!(
                "GPU readback failed: {e}"
            )));
        }
        let mapped = slice.get_mapped_range().expect("buffer range is mapped");
        let all: &[f32] = bytemuck::cast_slice(&mapped);
        let outs = slots
            .iter()
            .zip(&sizes)
            .map(|(&slot, &n)| all[(slot / 4) as usize..((slot + n) / 4) as usize].to_vec())
            .collect();
        drop(mapped);
        readback.unmap();
        Ok(outs)
    }
}
