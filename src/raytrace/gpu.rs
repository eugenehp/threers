//! The wgpu compute backend: the same path tracer, as a kernel.
//!
//! # What makes it fast
//!
//! **One bind group, four storage buffers.** WebGPU's baseline guarantees only
//! four storage buffers per stage, and a scene needs a dozen arrays. They are
//! packed into `nodes` / `data` / `idx` / `accum` and addressed through offsets
//! in the uniform block. That keeps the pipeline valid on any device wgpu will
//! create — including one handed over from
//! [`HeadlessRenderer`](crate::HeadlessRenderer), which asks for downlevel
//! limits — and it means the bind group is built once per scene rather than per
//! draw.
//!
//! **One texture.** Every decoded map is shelf-packed into one `rgba16float`
//! atlas — the layers of a texture array, a page at a time, up to the
//! texture budget ([`GpuBackend::with_texture_budget`]) — along with the six
//! environment faces, and each material carries the sub-rectangle it owns
//! (its page in the rectangle's x). Only once the pages are full are the
//! largest textures halved. Per-material texture bindings would need
//! binding arrays, which wgpu exposes only as a native-only feature and WebGPU
//! does not guarantee at all; an atlas gets the same result with one binding, no
//! rebinding between materials, and one code path on both targets.
//!
//! **Batched dispatches.** Samples are traced `samples_per_dispatch` at a time
//! rather than all at once. A single dispatch that runs for seconds trips the
//! GPU watchdog on Windows and macOS alike and takes the whole process with it;
//! batches of a few tens of milliseconds keep the device responsive, let a
//! progressive render show intermediate results, and cost one command
//! submission each.
//!
//! **Accumulate on the device.** The film lives in a storage buffer. Full-frame
//! traces read back immediately; tile/region traces defer readback until
//! [`GpuBackend::sync_film`](crate::raytrace::gpu::GpuBackend::sync_film) (called automatically from
//! [`RaytraceRenderer::resolve_rgba`](super::RaytraceRenderer::resolve_rgba) and friends).
//!
//! **One pixel per invocation, 8×8 workgroups.** No atomics: the only thread
//! that writes a pixel's accumulator is the one that owns it. 8×8 keeps
//! neighbouring pixels — whose rays go the same way and touch the same BVH
//! nodes — in the same workgroup.
//!
//! # Differences from the CPU backend
//!
//! The estimator is identical, but the random number generator is not, so the
//! two produce different *noise* from the same seed. They converge to the same
//! image; a per-pixel comparison at low sample counts will not match, and the
//! tests compare converged means instead.
//!
//! A texture's `rotation` is applied in the kernel (offset and repeat are too).
//! Any texture too large for an atlas page falls back to its material's
//! constant.
//! Both are reported by [`crate::raytrace::gpu::GpuBackend::report`].

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use crate::math::Vector3;
use crate::textures::TextureWrap;

use super::backend::{RaytraceBackend, RaytraceError};
use super::bsdf::ggx_albedo_table;
use super::camera::RtCamera;
use super::film::{Film, Pixel};
use super::scene::{RaytraceScene, RtLight, RtMaterial};
use super::settings::{BackgroundMode, RaytraceSettings};
use crate::textures::CpuTexture;

/// Floats per material record in the `data` buffer.
const MAT_STRIDE: usize = 142;
/// Floats per analytic light.
const LIGHT_STRIDE: usize = 32;
/// Floats a decal (`RaytraceScene::decals`), as `DECAL_STRIDE` in the kernel.
const DECAL_STRIDE: usize = 36;
/// Floats per triangle: 3 positions, 3 normals, 3 UVs.
/// Floats per triangle in the packed scene buffer.
///
/// 9 position + 9 normal + 6 uv + 9 colour. MUST match `TRI_STRIDE` in
/// `pathtrace.wgsl`; the two index the same buffer and a mismatch reads
/// neighbouring triangles' data as geometry.
const TRI_STRIDE: usize = 33;
/// Floats per emissive entry: area, cumulative weight, and the copy it stands
/// for (as bits; `NO_INSTANCE` for a world-space triangle). The instanced
/// geometries' emitters follow the entries at the same stride, their
/// cumulative weight within their geometry in the middle float.
const EMIT_STRIDE: usize = 3;
/// Floats per pixel in the accumulation buffer.
const ACCUM_STRIDE: usize = 14;
/// Side of the texture atlas when the device allows it. Packing and upload
/// clamp to [`GpuCaps::atlas_side`] on downlevel / WebGL2 / shared devices.
const ATLAS_SIZE: u32 = 8192;
/// Gutter between packed textures, so bilinear taps at a rectangle's edge
/// cannot reach its neighbour.
const ATLAS_PAD: u32 = 2;

/// A rectangle's page rides in its x: `page · ATLAS_PAGE_STRIDE + x`. MUST
/// match `ATLAS_PAGE_STRIDE` in pathtrace.wgsl; more than any atlas side.
const ATLAS_PAGE_STRIDE: u32 = 16384;
/// Pages the encoding has room for, exactly in f32.
const ATLAS_MAX_PAGES: u32 = 64;

/// GPU memory the texture atlas may take by default: 2 GiB, four 8192²
/// `rgba16float` pages. In wasm one page, as before pages: each is packed in
/// 512 MB of the module's own memory first, and wasm32 has four gigabytes in
/// all.
#[cfg(not(target_arch = "wasm32"))]
pub const DEFAULT_TEXTURE_BUDGET: u64 = 2 << 30;
#[cfg(target_arch = "wasm32")]
pub const DEFAULT_TEXTURE_BUDGET: u64 = 512 << 20;

/// Device limits that matter to the path-tracer kernel, derived once from the
/// [`wgpu::Device`] so packing and uploads fail with a clear message instead of
/// a validation error halfway through a progressive render.
#[derive(Debug, Clone, Copy)]
pub struct GpuCaps {
    /// `max_storage_buffer_binding_size` from the device.
    pub max_storage_binding: u64,
    /// `max_buffer_size` — total alloc including staging copies.
    pub max_buffer_size: u64,
    /// `max_texture_dimension_2d`.
    pub max_texture_2d: u32,
    /// `max_uniform_buffer_binding_size`.
    pub max_uniform_binding: u64,
    /// Shelf atlas side actually used (≤ `ATLAS_SIZE` and ≤ `max_texture_2d`).
    pub atlas_side: u32,
    /// Pages of `atlas_side²` the atlas may grow to (layers of one texture
    /// array): [`DEFAULT_TEXTURE_BUDGET`] over a page's size, at most
    /// `max_texture_array_layers`; [`GpuBackend::with_texture_budget`]
    /// changes it. Textures are shrunk only once these are full.
    pub atlas_pages: u32,
    /// Maximum film pixels the accum buffer may cover.
    pub max_accum_pixels: u64,
}

impl GpuCaps {
    pub fn from_device(device: &wgpu::Device) -> Self {
        Self::from_limits(&device.limits())
    }

    pub fn from_limits(limits: &wgpu::Limits) -> Self {
        let max_storage_binding = limits.max_storage_buffer_binding_size;
        let max_buffer_size = limits.max_buffer_size;
        let max_texture_2d = limits.max_texture_dimension_2d;
        let max_uniform_binding = limits.max_uniform_buffer_binding_size;

        // rgba16f scratch is 8 bytes/texel. Keep CPU packing under ~128 MiB on
        // downlevel devices unless storage headroom clearly allows more.
        let scratch_budget = max_storage_binding.min(512 << 20);
        let side_from_storage = isqrt_u64(scratch_budget / 8) as u32;
        let atlas_side = ATLAS_SIZE
            .min(max_texture_2d)
            .min(side_from_storage)
            .max(256);

        let accum_stride = (ACCUM_STRIDE * 4) as u64;
        let max_accum_pixels =
            (max_storage_binding / accum_stride).min(max_buffer_size / accum_stride);

        let mut caps = Self {
            max_storage_binding,
            max_buffer_size,
            max_texture_2d,
            max_uniform_binding,
            atlas_side,
            atlas_pages: 1,
            max_accum_pixels,
        };
        caps.set_texture_budget(DEFAULT_TEXTURE_BUDGET, limits.max_texture_array_layers);
        caps
    }

    /// Size the atlas to `bytes` of `rgba16float` pages, at least one and at
    /// most `max_layers`.
    fn set_texture_budget(&mut self, bytes: u64, max_layers: u32) {
        let page = self.atlas_side as u64 * self.atlas_side as u64 * 8;
        self.atlas_pages =
            ((bytes / page.max(1)) as u32).clamp(1, max_layers.clamp(1, ATLAS_MAX_PAGES));
    }

    fn kernel_uniform_bytes() -> u64 {
        std::mem::size_of::<Uniforms>() as u64
    }

    /// Whether this device can run the compiled kernel at all.
    pub fn validate_kernel(&self) -> Result<(), RaytraceError> {
        let uniform = Self::kernel_uniform_bytes();
        if uniform > self.max_uniform_binding {
            return Err(RaytraceError::TooLarge(format!(
                "path-tracer uniforms are {} KB but this device allows {} KB per uniform binding",
                uniform / 1024,
                self.max_uniform_binding / 1024
            )));
        }
        if self.max_accum_pixels == 0 {
            return Err(RaytraceError::TooLarge(
                "device storage-buffer limits are too small for the path-tracer film".into(),
            ));
        }
        Ok(())
    }

    pub fn check_storage(&self, bytes: u64, label: &str) -> Result<(), RaytraceError> {
        if bytes > self.max_storage_binding {
            return Err(RaytraceError::TooLarge(format!(
                "{label} is {} MB but this device's storage-buffer binding limit is {} MB",
                bytes / (1 << 20),
                self.max_storage_binding / (1 << 20)
            )));
        }
        if bytes > self.max_buffer_size {
            return Err(RaytraceError::TooLarge(format!(
                "{label} is {} MB but this device's max buffer size is {} MB",
                bytes / (1 << 20),
                self.max_buffer_size / (1 << 20)
            )));
        }
        Ok(())
    }

    pub fn check_film(&self, width: u32, height: u32) -> Result<(), RaytraceError> {
        let pixels = width as u64 * height as u64;
        if pixels > self.max_accum_pixels {
            let side = isqrt_u64(self.max_accum_pixels) as u32;
            return Err(RaytraceError::TooLarge(format!(
                "film {width}×{height} ({} Mpx) exceeds this device's {} Mpx accum limit (~{side}×{side} max)",
                pixels / 1_000_000,
                self.max_accum_pixels / 1_000_000
            )));
        }
        Ok(())
    }

    pub fn check_texture_upload(&self, width: u32, height: u32) -> Result<(), RaytraceError> {
        if width > self.max_texture_2d || height > self.max_texture_2d {
            return Err(RaytraceError::TooLarge(format!(
                "atlas upload {width}×{height} exceeds max_texture_dimension_2d ({})",
                self.max_texture_2d
            )));
        }
        Ok(())
    }

    /// Largest square film side the accum buffer can cover on this device.
    pub fn max_film_side(&self) -> u32 {
        isqrt_u64(self.max_accum_pixels).max(1) as u32
    }

    /// Shrink a requested film size to fit [`Self::max_accum_pixels`], preserving
    /// aspect ratio when possible.
    pub fn clamp_film_size(&self, width: u32, height: u32) -> (u32, u32) {
        let mut w = width.max(1);
        let mut h = height.max(1);
        if self.check_film(w, h).is_ok() {
            return (w, h);
        }
        let max_side = self.max_film_side();
        let scale = (max_side as f64 / w.max(h) as f64).min(1.0);
        w = ((w as f64 * scale).floor() as u32).max(1);
        h = ((h as f64 * scale).floor() as u32).max(1);
        while w > 1 && h > 1 && self.check_film(w, h).is_err() {
            if w >= h {
                w -= 1;
            } else {
                h -= 1;
            }
        }
        (w, h)
    }
}

fn isqrt_u64(n: u64) -> u64 {
    if n == 0 {
        return 0;
    }
    let mut x = n;
    let mut y = x.div_ceil(2);
    while y < x {
        x = y;
        y = (x + n / x) / 2;
    }
    x
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Uniforms {
    cam_pos: [f32; 4],
    cam_right: [f32; 4],
    cam_up: [f32; 4],
    cam_forward: [f32; 4],
    inv_view: [f32; 16],
    inv_proj: [f32; 16],
    background: [f32; 4],
    ambient: [f32; 4],
    dims: [u32; 4],
    counts: [u32; 4],
    data_offsets: [u32; 4],
    idx_offsets: [u32; 4],
    params: [f32; 4],
    adaptive: [f32; 4],
    limits: [u32; 4],
    flags: [u32; 4],
    env_offsets: [u32; 4],
    env_dims: [u32; 4],
    env_rect: [[f32; 4]; 6],
    hemi: [[f32; 4]; 12],
    /// Previous-frame camera for motion blur. Valid when `params[3] > 0`.
    motion_inv_view: [f32; 16],
    motion_inv_proj: [f32; 16],
    motion_prev: [f32; 4],
    motion_prev_right: [f32; 4],
    motion_prev_up: [f32; 4],
    motion_prev_forward: [f32; 4],
    /// Pixel clip: x, y, width, height. Width `0` means the full frame.
    clip: [u32; 4],
    /// x = scene scale, y = sample redistribution flag, z = diaphragm blades,
    /// w = anamorphic squeeze.
    render_params: [f32; 4],
    /// rgb + mode (`0` off, `1` linear, `2` exp2).
    fog_color: [f32; 4],
    /// Fog near, far, density; the shadow-terminator offset
    /// (`RaytraceSettings::shadow_terminator`).
    fog_params: [f32; 4],
    albedo_lut: [[f32; 4]; 256],
    /// Diffuse, glossy, transmission bounce limits (`RaytraceSettings`).
    bounce_limits: [u32; 4],
    /// Into `idx`: each triangle's Cryptomatte entry, the entries' IDs (two
    /// a entry, object then asset, as float bits); 1 when the film keeps
    /// Cryptomatte ranks; 1 when the tables are there.
    crypto: [u32; 4],
    /// `Scene::medium`: density (0 for none), anisotropy, 1 if
    /// bounded; albedo; the box's corners.
    medium: [f32; 4],
    medium_albedo: [f32; 4],
    medium_min: [f32; 4],
    medium_max: [f32; 4],
    /// `Scene::volumes`: how many, where their headers start in `data`
    /// (`VOL_STRIDE` each), emission points per segment, unused.
    volumes: [u32; 4],
    /// The light trees (`RaytraceSettings::light_tree`): 1 if on, where
    /// their header is in `data` (`pack_light_trees`), how many analytic
    /// lights are in the tree, how many are distant.
    light_tree: [u32; 4],
}

/// The packed scene, ready to upload.
struct Packed {
    nodes: Vec<f32>,
    data: Vec<f32>,
    idx: Vec<u32>,
    tri_base: u32,
    /// Into `data`: the instances (`INSTANCE_STRIDE` floats each, after a
    /// four-float header); and how many.
    instance_base: u32,
    instance_count: u32,
    emissive_base: u32,
    material_base: u32,
    light_base: u32,
    order_base: u32,
    tri_material_base: u32,
    emissive_slot_base: u32,
    emissive_tri_base: u32,
    crypto_base: u32,
    atlas: Atlas,
    env_func_base: u32,
    env_cond_base: u32,
    env_marg_base: u32,
    env_dist_width: u32,
    env_dist_height: u32,
    env_dist_total: f32,
    env_rect: [[f32; 4]; 6],
    env_packed: bool,
    hemi: [[f32; 4]; 12],
    hemi_count: u32,
    volume_base: u32,
    light_tree_base: u32,
    notes: Vec<String>,
}

/// Device resources for one scene. Dropped and rebuilt when the scene changes.
struct SceneResources {
    bind_group: wgpu::BindGroup,
    /// The hardware acceleration structures, with ray queries
    /// ([`GpuBackend::headless_hardware_rt`]); kept alive with the bind group
    /// that names the TLAS.
    accel: Option<Accel>,
    accum: wgpu::Buffer,
    /// Floats of light-path AOV sums after the pixels in `accum`
    /// (`LIGHT_STRIDE_AOV` a pixel), 0 when the film keeps none.
    light_len: usize,
    uniform: wgpu::Buffer,
    /// The packed scene: BVH nodes, geometry, indices, texture atlas.
    ///
    /// Held separately from the bind group so a film resize can rebuild the
    /// accumulator and rebind without repacking. Before this they were reachable
    /// only through the bind group, so dropping it to resize threw the BVH away
    /// with it.
    node_buf: wgpu::Buffer,
    data_buf: wgpu::Buffer,
    idx_buf: wgpu::Buffer,
    atlas_view: wgpu::TextureView,
    /// Identity of the SCENE — deliberately not of the film.
    ///
    /// The film size used to be folded in here, so changing resolution looked
    /// like a changed scene and forced a full repack. The resolution ladder
    /// changes it twice per session, and packing is the most expensive step in
    /// the whole path (~228 ms at 1280x800 against ~110 ms to trace a sample).
    signature: (usize, usize),
    /// Film dimensions these accumulator-sized resources were built for.
    film_size: (u32, u32),
    accum_len: usize,
    /// Sample count the device accumulator holds, when it is known to match the
    /// host film. `None` forces a re-upload.
    accum_samples: Option<u32>,
}

/// A path tracer that runs on the GPU.
pub struct GpuBackend {
    device: Arc<wgpu::Device>,
    queue: Arc<wgpu::Queue>,
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::ComputePipeline,
    resources: Option<SceneResources>,
    /// Where each packed array starts, recomputed with the resources.
    offsets: Option<Offsets>,
    /// Samples traced per dispatch.
    samples_per_dispatch: u32,
    /// Skip readback after region traces; [`Self::sync_film`] pulls once.
    defer_readback: bool,
    /// Device accumulator is ahead of the host [`Film`] pixel buffers.
    readback_pending: bool,
    caps: GpuCaps,
    notes: Vec<String>,
    /// How many times the scene has been packed and its BVH built.
    ///
    /// Exposed because "did that resize repack the scene?" is otherwise
    /// invisible, and it is the single most expensive thing this backend does.
    packs: usize,
    /// Tracing through hardware acceleration structures (ray queries).
    ray_query: bool,
}

impl std::fmt::Debug for GpuBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GpuBackend")
            .field("samples_per_dispatch", &self.samples_per_dispatch)
            .field("prepared", &self.resources.is_some())
            .finish()
    }
}

impl GpuBackend {
    /// Acquire an adapter and build a device of our own. Blocking; native only.
    ///
    /// On `wasm32`, use `Self::headless_browser` instead.
    pub fn headless() -> Result<Self, RaytraceError> {
        #[cfg(target_arch = "wasm32")]
        {
            Err(RaytraceError::NoDevice(
                "GpuBackend::headless is blocking and native-only; use headless_browser()".into(),
            ))
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            Self::headless_sync()
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn headless_sync() -> Result<Self, RaytraceError> {
        // `THREERS_GPU_RT=1`: every headless backend on the ray-tracing
        // hardware, so the whole GPU suite can run against it.
        if std::env::var_os("THREERS_GPU_RT").is_some_and(|v| v != "0") {
            return Self::headless_hardware_rt();
        }
        // No `Default` for `InstanceDescriptor` in wgpu 30: a display handle is
        // either present or deliberately absent, and this path is headless.
        let mut instance_desc = wgpu::InstanceDescriptor::new_without_display_handle();
        instance_desc.backends = wgpu::Backends::PRIMARY;
        let instance = wgpu::Instance::new(instance_desc);
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        }))
        .map_err(|e| RaytraceError::NoDevice(format!("no wgpu adapter: {e}")))?;

        // Ask for exactly what this adapter has. The kernel's own needs are
        // modest — four storage buffers and a 4K texture — but a large scene
        // needs the adapter's real buffer-size limit, not the conservative
        // default, and there is no portability to protect here: this device is
        // used on this adapter and nowhere else.
        let limits = adapter.limits();
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("threers path tracer"),
            required_features: wgpu::Features::empty(),
            required_limits: Self::request_limits(&limits),
            ..Default::default()
        }))
        .map_err(|e| RaytraceError::NoDevice(format!("request_device failed: {e:?}")))?;

        Ok(Self::with_device(Arc::new(device), Arc::new(queue)))
    }

    /// Acquire a WebGPU adapter in the browser. Async; wasm only.
    #[cfg(target_arch = "wasm32")]
    pub async fn headless_browser() -> Result<Self, RaytraceError> {
        let mut instance_desc = wgpu::InstanceDescriptor::new_without_display_handle();
        instance_desc.backends = wgpu::Backends::BROWSER_WEBGPU;
        let instance = wgpu::Instance::new(instance_desc);
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: None,
                force_fallback_adapter: false,
                apply_limit_buckets: false,
            })
            .await
            .map_err(|e| RaytraceError::NoDevice(format!("no wgpu adapter: {e}")))?;
        let limits = adapter.limits();
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("threers path tracer"),
                required_features: wgpu::Features::empty(),
                required_limits: Self::request_limits(&limits),
                ..Default::default()
            })
            .await
            .map_err(|e| RaytraceError::NoDevice(format!("request_device failed: {e:?}")))?;
        Ok(Self::with_device(Arc::new(device), Arc::new(queue)))
    }

    /// The device and queue this backend runs on.
    ///
    /// For building further backends on the same device — batch work that
    /// renders many scenes wants one adapter for the run, not one per scene,
    /// and [`Self::headless`] acquires a new device every time it is called.
    /// How many times this backend has packed a scene and built its BVH.
    pub fn packs(&self) -> usize {
        self.packs
    }

    pub fn device_and_queue(&self) -> (Arc<wgpu::Device>, Arc<wgpu::Queue>) {
        (Arc::clone(&self.device), Arc::clone(&self.queue))
    }

    /// Build on an existing device — the one from
    /// [`HeadlessRenderer::device`](crate::HeadlessRenderer::device), or a
    /// window's.
    pub fn with_device(device: Arc<wgpu::Device>, queue: Arc<wgpu::Queue>) -> Self {
        // A device that can make ray queries traces through the hardware's
        // acceleration structures; any other, through the kernel's own BVH.
        let ray_query = device
            .features()
            .contains(wgpu::Features::EXPERIMENTAL_RAY_QUERY);
        let source: Cow<'static, str> = if ray_query {
            Cow::Owned(ray_query_source(crate::wgsl!(include_str!(
                "pathtrace.wgsl"
            ))))
        } else {
            Cow::Borrowed(crate::wgsl!(include_str!("pathtrace.wgsl")))
        };
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("threers pathtrace"),
            source: wgpu::ShaderSource::Wgsl(source),
        });

        let storage = |binding: u32, read_only: bool| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("threers pathtrace layout"),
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
                storage(1, true),
                storage(2, true),
                storage(3, true),
                storage(4, false),
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 6,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::AccelerationStructure {
                        vertex_return: false,
                    },
                    count: None,
                },
            ][..if ray_query { 7 } else { 6 }],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("threers pathtrace pipeline layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("threers pathtrace"),
            layout: Some(&pipeline_layout),
            module: &shader,
            entry_point: Some("trace"),
            compilation_options: Default::default(),
            cache: None,
        });

        let caps = GpuCaps::from_device(&device);
        Self {
            device,
            queue,
            layout,
            pipeline,
            resources: None,
            offsets: None,
            samples_per_dispatch: 4,
            defer_readback: true,
            readback_pending: false,
            caps,
            notes: Vec::new(),
            packs: 0,
            ray_query,
        }
    }

    /// As [`Self::headless`], tracing with the GPU's ray-tracing hardware
    /// (Vulkan or DirectX ray queries, Metal ray tracing) through wgpu's
    /// experimental ray queries, instead of the kernel's own BVH walk: the
    /// same integrator and the same image. An error where the adapter has no
    /// ray queries — and on Apple GPUs, where wgpu 30's Metal ray queries
    /// rendered this kernel too dark and could hang the GPU. Native only.
    /// Experimental; on RADV it is checked against the BVH path in
    /// `tests/hardware_rt.rs`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn headless_hardware_rt() -> Result<Self, RaytraceError> {
        // On Apple Silicon (wgpu 30, macOS 27) the kernel's ray queries
        // rendered too dark, and with filtered shadow rays hung the GPU
        // until a reboot, while a one-triangle probe was fine. Refused there
        // rather than risk it.
        if cfg!(target_os = "macos") {
            return Err(RaytraceError::NoDevice(
                "ray queries are not used on Apple GPUs: wgpu 30's Metal path rendered wrongly and hung the GPU".into(),
            ));
        }
        let mut instance_desc = wgpu::InstanceDescriptor::new_without_display_handle();
        instance_desc.backends = wgpu::Backends::PRIMARY;
        let instance = wgpu::Instance::new(instance_desc);
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        }))
        .map_err(|e| RaytraceError::NoDevice(format!("no wgpu adapter: {e}")))?;
        if !adapter
            .features()
            .contains(wgpu::Features::EXPERIMENTAL_RAY_QUERY)
        {
            return Err(RaytraceError::NoDevice(
                "this adapter has no ray queries".into(),
            ));
        }
        let limits = adapter.limits();
        let (device, queue) = pollster::block_on(
            adapter.request_device(&wgpu::DeviceDescriptor {
                label: Some("threers path tracer (ray queries)"),
                required_features: wgpu::Features::EXPERIMENTAL_RAY_QUERY,
                required_limits: Self::request_limits(&limits)
                    .using_minimum_supported_acceleration_structure_values(),
                // SAFETY: wgpu marks ray queries experimental: bugs in its
                // implementation may be undefined behaviour. Opted into here
                // only, by name, and checked against the BVH path in tests.
                experimental_features: unsafe { wgpu::ExperimentalFeatures::enabled() },
                ..Default::default()
            }),
        )
        .map_err(|e| RaytraceError::NoDevice(format!("request_device failed: {e:?}")))?;
        Ok(Self::with_device(Arc::new(device), Arc::new(queue)))
    }

    /// Whether this backend traces through hardware acceleration structures.
    pub fn uses_hardware_rt(&self) -> bool {
        self.ray_query
    }

    /// Limits the path tracer will respect on this device.
    pub fn caps(&self) -> GpuCaps {
        self.caps
    }

    /// GPU memory the texture atlas may use, in bytes
    /// ([`DEFAULT_TEXTURE_BUDGET`] by default): pages of `atlas_side²`
    /// `rgba16float` texels. Textures are shrunk only once the pages are
    /// full. Takes effect at the next scene upload.
    pub fn with_texture_budget(mut self, bytes: u64) -> Self {
        let layers = self.device.limits().max_texture_array_layers;
        self.caps.set_texture_budget(bytes, layers);
        self.resources = None;
        self
    }

    /// A smaller atlas page than the device allows, so tests can overflow
    /// one with a few small textures.
    #[doc(hidden)]
    pub fn with_atlas_side(mut self, side: u32, pages: u32) -> Self {
        self.caps.atlas_side = side.clamp(256, self.caps.atlas_side);
        self.caps.atlas_pages = pages.clamp(1, ATLAS_MAX_PAGES);
        self.resources = None;
        self
    }

    /// Merge downlevel portability floors with whatever the adapter can actually
    /// do. wgpu/WASM/WebGL2 share a conservative baseline; Metal/CUDA stacks
    /// behind the same wgpu surface usually expose the adapter maximum.
    fn request_limits(adapter: &wgpu::Limits) -> wgpu::Limits {
        let mut limits = wgpu::Limits::downlevel_defaults().using_resolution(adapter.clone());
        limits.max_storage_buffer_binding_size = adapter.max_storage_buffer_binding_size;
        limits.max_buffer_size = adapter.max_buffer_size;
        limits.max_uniform_buffer_binding_size = adapter
            .max_uniform_buffer_binding_size
            .max(limits.max_uniform_buffer_binding_size);
        limits.max_compute_workgroup_size_x = adapter
            .max_compute_workgroup_size_x
            .max(limits.max_compute_workgroup_size_x);
        limits.max_compute_workgroup_size_y = adapter
            .max_compute_workgroup_size_y
            .max(limits.max_compute_workgroup_size_y);
        limits
    }

    /// Samples traced per dispatch. Larger amortises submission overhead;
    /// smaller keeps each dispatch short enough not to trip the GPU watchdog on
    /// a heavy scene. The default of 4 is safe for anything.
    pub fn with_samples_per_dispatch(mut self, n: u32) -> Self {
        self.samples_per_dispatch = n.max(1);
        self
    }

    /// Samples traced per compute dispatch (GPU watchdog batching).
    pub fn set_samples_per_dispatch(&mut self, n: u32) {
        self.samples_per_dispatch = n.max(1);
    }

    pub fn samples_per_dispatch(&self) -> u32 {
        self.samples_per_dispatch
    }

    /// When `true` (default), [`Self::render_regions`] skips readback until
    /// [`Self::sync_film`]. Full-frame [`RaytraceBackend::render`] always syncs.
    pub fn set_defer_readback(&mut self, on: bool) {
        self.defer_readback = on;
    }

    pub fn defer_readback(&self) -> bool {
        self.defer_readback
    }

    /// Whether the device accumulator has samples not yet copied to `film`.
    pub fn readback_pending(&self) -> bool {
        self.readback_pending
    }

    /// Whether scene BVH buffers are already resident on the device.
    pub fn scene_on_device(&self) -> bool {
        self.resources.is_some()
    }

    /// Drop deferred readback and force the next trace to re-seed the device
    /// accum buffer from the host `film`, without repacking scene geometry.
    pub fn reset_accum(&mut self) {
        self.readback_pending = false;
        if let Some(res) = self.resources.as_mut() {
            res.accum_samples = None;
        }
    }

    /// Copy the full device film into `film` when a deferred region trace ran.
    pub fn sync_film(&mut self, film: &mut Film) -> Result<(), RaytraceError> {
        if !self.readback_pending {
            return Ok(());
        }
        let Some(res) = self.resources.as_ref() else {
            return Err(RaytraceError::NoDevice("scene was not prepared".into()));
        };
        readback_full(&self.device, &self.queue, &res.accum, film)?;
        readback_light(&self.device, &self.queue, &res.accum, res.accum_len, film)?;
        self.readback_pending = false;
        Ok(())
    }

    /// Awaited twin of [`Self::sync_film`], for wasm where a blocking map
    /// deadlocks.
    #[cfg(target_arch = "wasm32")]
    pub async fn sync_film_async(&mut self, film: &mut Film) -> Result<(), RaytraceError> {
        if !self.readback_pending {
            return Ok(());
        }
        let Some(res) = self.resources.as_ref() else {
            return Err(RaytraceError::NoDevice("scene was not prepared".into()));
        };
        readback_full_async(&self.device, &self.queue, &res.accum, film).await?;
        let n = film.extra().len();
        if n > 0 {
            let staging =
                copy_light_to_staging(&self.device, &self.queue, &res.accum, res.accum_len, n);
            let values = map_staging_f32_async(&self.device, &staging).await?;
            film.extra_mut().copy_from_slice(&values[..n]);
        }
        self.readback_pending = false;
        Ok(())
    }

    /// What the packing could not carry over — a texture that did not fit the
    /// atlas.
    pub fn report(&self) -> &[String] {
        &self.notes
    }

    pub fn device(&self) -> &Arc<wgpu::Device> {
        &self.device
    }

    pub fn queue(&self) -> &Arc<wgpu::Queue> {
        &self.queue
    }

    /// Build (or reuse) the device-side scene.
    /// Rebuild only the film-sized resources, reusing the packed scene.
    ///
    /// Saves repacking and rebuilding the BVH when only the resolution changed.
    fn resize_film(&mut self, film: &Film) -> Result<(), RaytraceError> {
        let Some(old) = self.resources.take() else {
            return Err(RaytraceError::NoDevice("scene was not prepared".into()));
        };
        let light_len = light_len_for(film);
        let accum_len = film.width() as usize * film.height() as usize * ACCUM_STRIDE;
        self.caps.check_film(film.width(), film.height())?;
        self.caps
            .check_storage(((accum_len + light_len) * 4) as u64, "film accum")?;

        let accum = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("pathtrace accum"),
            size: ((accum_len + light_len) * 4) as u64,
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("pathtrace bind group"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: old.uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: old.node_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: old.data_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: old.idx_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: accum.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(&old.atlas_view),
                },
            ]
            .into_iter()
            .chain(old.accel.as_ref().map(|a| wgpu::BindGroupEntry {
                binding: 6,
                resource: wgpu::BindingResource::AccelerationStructure(&a.tlas),
            }))
            .collect::<Vec<_>>(),
        });
        self.resources = Some(SceneResources {
            bind_group,
            accum,
            light_len,
            film_size: (film.width(), film.height()),
            accum_len,
            // The new accumulator is empty, so the host film must be re-uploaded.
            accum_samples: None,
            ..old
        });
        self.readback_pending = false;
        Ok(())
    }

    fn ensure_resources(
        &mut self,
        scene: &RaytraceScene,
        film: &Film,
    ) -> Result<(), RaytraceError> {
        // Cheap identity for "is this the same scene as last time". It is not a
        // hash of the contents: the contract is that a changed scene arrives
        // through `invalidate`, which `RaytraceRenderer::prepare` always calls.
        // This only has to catch the case of a caller driving the backend
        // directly and forgetting.
        let signature = (
            scene.tris.len(),
            scene.materials.len() << 20 | scene.lights.len() << 8 | scene.emissive.len().min(255),
        );
        let film_size = (film.width(), film.height());
        let light_len = light_len_for(film);
        if let Some(r) = &self.resources {
            if r.signature == signature && r.film_size == film_size && r.light_len == light_len {
                return Ok(());
            }
            // Same scene, different film: rebuild only what the film sizes and
            // rebind. The packed geometry and its BVH are reused as they are.
            if r.signature == signature {
                return self.resize_film(film);
            }
        }

        let packed = pack_scene(scene, self.caps);
        self.packs += 1;
        self.notes = packed.notes.clone();

        self.caps.validate_kernel()?;

        let nodes_bytes = (packed.nodes.len() * 4) as u64;
        let data_bytes = (packed.data.len() * 4) as u64;
        let idx_bytes = (packed.idx.len() * 4) as u64;
        self.caps.check_storage(nodes_bytes, "BVH nodes")?;
        self.caps.check_storage(data_bytes, "scene geometry")?;
        self.caps.check_storage(idx_bytes, "scene indices")?;
        self.caps.check_film(film.width(), film.height())?;

        let accum_len = film.width() as usize * film.height() as usize * ACCUM_STRIDE;
        let accum_bytes = ((accum_len + light_len) * 4) as u64;
        self.caps.check_storage(accum_bytes, "film accum")?;

        let mk = |label: &str, contents: &[u8], usage: wgpu::BufferUsages| {
            crate::gpu::create_buffer_init(
                &self.device,
                &wgpu::util::BufferInitDescriptor {
                    label: Some(label),
                    contents,
                    usage,
                },
            )
        };
        // An empty storage buffer is invalid, so every array gets at least one
        // element; the kernel guards on the counts in the uniform anyway.
        let nodes = if packed.nodes.is_empty() {
            vec![0.0f32; 8]
        } else {
            packed.nodes
        };
        let data = if packed.data.is_empty() {
            vec![0.0f32; 4]
        } else {
            packed.data
        };
        let idx = if packed.idx.is_empty() {
            vec![0u32; 4]
        } else {
            packed.idx
        };

        let node_buf = mk(
            "pathtrace nodes",
            bytemuck::cast_slice(&nodes),
            wgpu::BufferUsages::STORAGE,
        );
        let data_buf = mk(
            "pathtrace data",
            bytemuck::cast_slice(&data),
            wgpu::BufferUsages::STORAGE,
        );
        let idx_buf = mk(
            "pathtrace idx",
            bytemuck::cast_slice(&idx),
            wgpu::BufferUsages::STORAGE,
        );

        let accum = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("pathtrace accum"),
            size: accum_bytes,
            // COPY_DST as well as COPY_SRC: the film may already hold samples
            // from an earlier batch, and those are written in before tracing.
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let uniform = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("pathtrace uniforms"),
            size: std::mem::size_of::<Uniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let atlas_view = packed.atlas.upload(&self.device, &self.queue, self.caps);
        let (node_buf, data_buf, idx_buf) = (node_buf, data_buf, idx_buf);
        let accel = if self.ray_query {
            Some(build_accel(&self.device, &self.queue, scene)?)
        } else {
            None
        };

        let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("pathtrace bind group"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: node_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: data_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: idx_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: accum.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(&atlas_view),
                },
            ]
            .into_iter()
            .chain(accel.as_ref().map(|a| wgpu::BindGroupEntry {
                binding: 6,
                resource: wgpu::BindingResource::AccelerationStructure(&a.tlas),
            }))
            .collect::<Vec<_>>(),
        });

        self.resources = Some(SceneResources {
            bind_group,
            accel,
            accum,
            light_len,
            uniform,
            node_buf,
            data_buf,
            idx_buf,
            atlas_view,
            signature,
            film_size,
            accum_len,
            accum_samples: None,
        });
        // The offsets and rects computed during packing are needed at dispatch
        // time; stash them alongside the buffers.
        self.offsets = Some(Offsets {
            tri_base: packed.tri_base,
            emissive_base: packed.emissive_base,
            material_base: packed.material_base,
            light_base: packed.light_base,
            order_base: packed.order_base,
            tri_material_base: packed.tri_material_base,
            emissive_slot_base: packed.emissive_slot_base,
            emissive_tri_base: packed.emissive_tri_base,
            crypto_base: packed.crypto_base,
            crypto_on: !scene.tri_crypto.is_empty(),
            env_func_base: packed.env_func_base,
            env_cond_base: packed.env_cond_base,
            env_marg_base: packed.env_marg_base,
            env_dist_width: packed.env_dist_width,
            env_dist_height: packed.env_dist_height,
            env_dist_total: packed.env_dist_total,
            env_rect: packed.env_rect,
            env_packed: packed.env_packed,
            hemi: packed.hemi,
            hemi_count: packed.hemi_count,
            instance_base: packed.instance_base,
            instance_count: packed.instance_count,
            volume_base: packed.volume_base,
            light_tree_base: packed.light_tree_base,
        });
        Ok(())
    }
}

/// Where each array starts inside the packed buffers.
#[derive(Clone, Copy)]
struct Offsets {
    tri_base: u32,
    instance_base: u32,
    instance_count: u32,
    emissive_base: u32,
    material_base: u32,
    light_base: u32,
    order_base: u32,
    tri_material_base: u32,
    emissive_slot_base: u32,
    emissive_tri_base: u32,
    crypto_base: u32,
    crypto_on: bool,
    env_func_base: u32,
    env_cond_base: u32,
    env_marg_base: u32,
    env_dist_width: u32,
    env_dist_height: u32,
    env_dist_total: f32,
    env_rect: [[f32; 4]; 6],
    env_packed: bool,
    hemi: [[f32; 4]; 12],
    hemi_count: u32,
    volume_base: u32,
    light_tree_base: u32,
}

impl RaytraceBackend for GpuBackend {
    fn name(&self) -> &'static str {
        "gpu"
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn invalidate(&mut self) {
        self.resources = None;
        self.offsets = None;
        self.readback_pending = false;
    }

    fn gpu_caps(&self) -> Option<GpuCaps> {
        Some(self.caps)
    }

    fn render(
        &mut self,
        scene: &RaytraceScene,
        camera: &RtCamera,
        settings: &RaytraceSettings,
        film: &mut Film,
        first_sample: u32,
        samples: u32,
    ) -> Result<(), RaytraceError> {
        if settings.caustic_photons > 0 {
            const NOTE: &str =
                "caustic photons are CPU-only; the GPU path-traces caustics as before";
            if !self.notes.iter().any(|n| n == NOTE) {
                self.notes.push(NOTE.into());
            }
        }
        self.render_clipped(scene, camera, settings, film, first_sample, samples, None)
    }
}

impl GpuBackend {
    /// Trace only pixels inside `rect`. Untouched pixels keep their accumulators.
    pub fn render_rect(
        &mut self,
        scene: &RaytraceScene,
        camera: &RtCamera,
        settings: &RaytraceSettings,
        film: &mut Film,
        first_sample: u32,
        samples: u32,
        rect: super::RenderRect,
    ) -> Result<(), RaytraceError> {
        self.render_regions(
            scene,
            camera,
            settings,
            film,
            first_sample,
            samples,
            std::slice::from_ref(&rect),
        )
    }

    /// Trace several disjoint regions in one GPU submission.
    pub fn render_regions(
        &mut self,
        scene: &RaytraceScene,
        camera: &RtCamera,
        settings: &RaytraceSettings,
        film: &mut Film,
        first_sample: u32,
        samples: u32,
        regions: &[super::RenderRect],
    ) -> Result<(), RaytraceError> {
        if samples == 0 || regions.is_empty() {
            return Ok(());
        }
        self.trace_regions(
            scene,
            camera,
            settings,
            film,
            first_sample,
            samples,
            ReadbackScope::Regions(regions),
        )
    }

    fn render_clipped(
        &mut self,
        scene: &RaytraceScene,
        camera: &RtCamera,
        settings: &RaytraceSettings,
        film: &mut Film,
        first_sample: u32,
        samples: u32,
        clip: Option<super::RenderRect>,
    ) -> Result<(), RaytraceError> {
        if samples == 0 {
            return Ok(());
        }
        match clip {
            None => self.trace_regions(
                scene,
                camera,
                settings,
                film,
                first_sample,
                samples,
                ReadbackScope::Full,
            ),
            Some(r) => self.render_regions(
                scene,
                camera,
                settings,
                film,
                first_sample,
                samples,
                std::slice::from_ref(&r),
            ),
        }
    }

    fn trace_regions(
        &mut self,
        scene: &RaytraceScene,
        camera: &RtCamera,
        settings: &RaytraceSettings,
        film: &mut Film,
        first_sample: u32,
        samples: u32,
        scope: ReadbackScope<'_>,
    ) -> Result<(), RaytraceError> {
        self.ensure_resources(scene, film)?;
        let (Some(res), Some(off)) = (self.resources.as_ref(), self.offsets) else {
            return Err(RaytraceError::NoDevice("scene was not prepared".into()));
        };

        if res.accum_samples != Some(film.samples()) {
            let mut seed_accum = vec![0.0f32; res.accum_len];
            for (i, p) in film.pixels().iter().enumerate() {
                let b = i * ACCUM_STRIDE;
                seed_accum[b] = p.color[0];
                seed_accum[b + 1] = p.color[1];
                seed_accum[b + 2] = p.color[2];
                seed_accum[b + 3] = p.alpha;
                seed_accum[b + 4] = p.albedo[0];
                seed_accum[b + 5] = p.albedo[1];
                seed_accum[b + 6] = p.albedo[2];
                seed_accum[b + 7] = p.normal[0];
                seed_accum[b + 8] = p.normal[1];
                seed_accum[b + 9] = p.normal[2];
                seed_accum[b + 10] = p.depth;
                seed_accum[b + 11] = p.depth_samples as f32;
                seed_accum[b + 12] = p.samples as f32;
                seed_accum[b + 13] = p.lum_sq;
            }
            self.queue
                .write_buffer(&res.accum, 0, bytemuck::cast_slice(&seed_accum));
            if !film.extra().is_empty() {
                self.queue.write_buffer(
                    &res.accum,
                    (res.accum_len * 4) as u64,
                    bytemuck::cast_slice(film.extra()),
                );
            }
        }

        let epsilon = super::integrator::ray_epsilon(scene, settings);
        let clip_for_uniforms = match scope {
            ReadbackScope::Full => None,
            ReadbackScope::Regions(regions) if regions.len() == 1 => Some(regions[0]),
            ReadbackScope::Regions(_) => None,
        };
        let mut uniforms = build_uniforms(
            scene,
            camera,
            settings,
            film,
            &off,
            epsilon,
            clip_for_uniforms,
        );

        let mut done = 0u32;
        while done < samples {
            let batch = self.samples_per_dispatch.min(samples - done);
            uniforms.dims[2] = first_sample + done;
            uniforms.dims[3] = batch;

            match scope {
                ReadbackScope::Full => {
                    self.queue
                        .write_buffer(&res.uniform, 0, bytemuck::bytes_of(&uniforms));
                    let mut encoder =
                        self.device
                            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                                label: Some("pathtrace batch"),
                            });
                    let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                        label: Some("pathtrace"),
                        timestamp_writes: None,
                    });
                    pass.set_pipeline(&self.pipeline);
                    pass.set_bind_group(0, &res.bind_group, &[]);
                    pass.dispatch_workgroups(
                        film.width().div_ceil(8),
                        film.height().div_ceil(8),
                        1,
                    );
                    drop(pass);
                    self.queue.submit(Some(encoder.finish()));
                }
                ReadbackScope::Regions(regions) => {
                    for region in regions {
                        uniforms.clip = [region.x, region.y, region.width, region.height];
                        self.queue
                            .write_buffer(&res.uniform, 0, bytemuck::bytes_of(&uniforms));
                        let mut encoder =
                            self.device
                                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                                    label: Some("pathtrace batch"),
                                });
                        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                            label: Some("pathtrace region"),
                            timestamp_writes: None,
                        });
                        pass.set_pipeline(&self.pipeline);
                        pass.set_bind_group(0, &res.bind_group, &[]);
                        pass.dispatch_workgroups(
                            region.width.div_ceil(8),
                            region.height.div_ceil(8),
                            1,
                        );
                        drop(pass);
                        self.queue.submit(Some(encoder.finish()));
                    }
                }
            }
            done += batch;
        }

        // Region scope defers; full scope reads back synchronously from inside
        // `render`, and native callers rely on the film being populated when it
        // returns — 14 tests assert exactly that.
        //
        // On wasm that synchronous readback is fatal rather than merely eager:
        // a blocking buffer map can never complete in a browser, so a
        // full-frame trace hangs before it ever reaches the readback code that
        // was made awaitable. There, full scope defers too and
        // `sync_film_async` completes it — it reads the whole accumulator, so
        // it is the right completion for either scope.
        let defer = self.defer_readback
            && (cfg!(target_arch = "wasm32") || matches!(scope, ReadbackScope::Regions(_)));
        if defer {
            self.readback_pending = true;
        } else {
            readback_film(&self.device, &self.queue, &res.accum, film, scope)?;
            readback_light(&self.device, &self.queue, &res.accum, res.accum_len, film)?;
            self.readback_pending = false;
        }

        film.advance(samples);
        if let Some(res) = self.resources.as_mut() {
            res.accum_samples = Some(film.samples());
        }
        Ok(())
    }
}

enum ReadbackScope<'a> {
    Full,
    Regions(&'a [super::RenderRect]),
}

fn apply_accum_pixel(p: &mut Pixel, values: &[f32], b: usize) {
    p.color = [values[b], values[b + 1], values[b + 2]];
    p.alpha = values[b + 3];
    p.albedo = [values[b + 4], values[b + 5], values[b + 6]];
    p.normal = [values[b + 7], values[b + 8], values[b + 9]];
    p.depth = values[b + 10];
    p.depth_samples = values[b + 11] as u32;
    p.samples = values[b + 12] as u32;
    p.lum_sq = values[b + 13];
}

/// Floats of light-path AOV sums `accum` holds after the pixels: none when
/// the film keeps none. After rather than in each pixel's record, so every
/// path that reads or writes the records is untouched; and in `accum` rather
/// than a buffer of their own because a downlevel device has four storage
/// buffers a stage and the kernel uses them all.
fn light_len_for(film: &Film) -> usize {
    film.pixels().len() * film.extras().stride()
}

/// The light-path AOV sums, from `accum_len` floats into `accum`, copied to a
/// mappable buffer.
fn copy_light_to_staging(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    accum: &wgpu::Buffer,
    accum_len: usize,
    floats: usize,
) -> wgpu::Buffer {
    let bytes = (floats * 4) as u64;
    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("pathtrace light-path AOV readback"),
        size: bytes.max(4),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("pathtrace light-path AOV readback"),
    });
    encoder.copy_buffer_to_buffer(accum, (accum_len * 4) as u64, &staging, 0, bytes);
    queue.submit(Some(encoder.finish()));
    staging
}

/// The light-path AOV sums into the film, whole — the parts are read back
/// with every readback, whatever its scope, which costs a copy of the buffer
/// but keeps the region paths untouched. Nothing when the film keeps none.
fn readback_light(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    accum: &wgpu::Buffer,
    accum_len: usize,
    film: &mut Film,
) -> Result<(), RaytraceError> {
    let n = film.extra().len();
    if n == 0 {
        return Ok(());
    }
    let staging = copy_light_to_staging(device, queue, accum, accum_len, n);
    let values = map_staging_f32(device, &staging)?;
    film.extra_mut().copy_from_slice(&values[..n]);
    Ok(())
}

fn readback_film(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    accum: &wgpu::Buffer,
    film: &mut Film,
    scope: ReadbackScope<'_>,
) -> Result<(), RaytraceError> {
    let fw = film.width();
    match scope {
        ReadbackScope::Full => readback_full(device, queue, accum, film),
        ReadbackScope::Regions(regions) if regions.len() == 1 => {
            readback_one_region(device, queue, accum, film, fw, regions[0])
        }
        ReadbackScope::Regions(regions) => {
            readback_many_regions(device, queue, accum, film, fw, regions)
        }
    }
}

/// Copy the whole accumulator into a fresh mappable buffer.
///
/// Shared by the blocking and awaited readbacks so the two cannot drift in how
/// they stage the copy — only in how they wait for it.
fn copy_accum_to_staging(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    accum: &wgpu::Buffer,
    film: &Film,
) -> (wgpu::Buffer, usize) {
    let count = film.pixels().len();
    let staging_bytes = (count * ACCUM_STRIDE * 4) as u64;
    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("pathtrace readback"),
        size: staging_bytes.max(4),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("pathtrace readback"),
    });
    encoder.copy_buffer_to_buffer(accum, 0, &staging, 0, staging_bytes);
    queue.submit(Some(encoder.finish()));
    (staging, count)
}

fn readback_full(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    accum: &wgpu::Buffer,
    film: &mut Film,
) -> Result<(), RaytraceError> {
    let (staging, _) = copy_accum_to_staging(device, queue, accum, film);
    let values = map_staging_f32(device, &staging)?;
    for (i, p) in film.pixels_mut().iter_mut().enumerate() {
        apply_accum_pixel(p, &values, i * ACCUM_STRIDE);
    }
    Ok(())
}

/// Async twin of [`readback_full`]. Kept beside it so the two cannot drift.
#[cfg(target_arch = "wasm32")]
async fn readback_full_async(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    accum: &wgpu::Buffer,
    film: &mut Film,
) -> Result<(), RaytraceError> {
    let (staging, count) = copy_accum_to_staging(device, queue, accum, film);
    let values = map_staging_f32_async(device, &staging).await?;
    for i in 0..count {
        apply_accum_pixel(&mut film.pixels_mut()[i], &values, i * ACCUM_STRIDE);
    }
    Ok(())
}

fn readback_one_region(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    accum: &wgpu::Buffer,
    film: &mut Film,
    fw: u32,
    r: super::RenderRect,
) -> Result<(), RaytraceError> {
    let row_bytes = r.width as u64 * ACCUM_STRIDE as u64 * 4;
    let staging_bytes = row_bytes * r.height as u64;
    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("pathtrace readback"),
        size: staging_bytes.max(4),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("pathtrace readback"),
    });
    for row in 0..r.height {
        let src = ((r.y + row) * fw + r.x) as u64 * ACCUM_STRIDE as u64 * 4;
        let dst = row as u64 * row_bytes;
        encoder.copy_buffer_to_buffer(accum, src, &staging, dst, row_bytes);
    }
    queue.submit(Some(encoder.finish()));
    let values = map_staging_f32(device, &staging)?;
    let row_floats = (row_bytes / 4) as usize;
    for row in 0..r.height {
        for col in 0..r.width {
            let staging_base = row as usize * row_floats + col as usize * ACCUM_STRIDE;
            let idx = (r.y + row) as usize * fw as usize + (r.x + col) as usize;
            apply_accum_pixel(&mut film.pixels_mut()[idx], &values, staging_base);
        }
    }
    Ok(())
}

fn readback_many_regions(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    accum: &wgpu::Buffer,
    film: &mut Film,
    fw: u32,
    regions: &[super::RenderRect],
) -> Result<(), RaytraceError> {
    let mut layouts = Vec::with_capacity(regions.len());
    let mut staging_bytes = 0u64;
    for r in regions {
        let row_bytes = r.width as u64 * ACCUM_STRIDE as u64 * 4;
        layouts.push((*r, staging_bytes, row_bytes));
        staging_bytes += row_bytes * r.height as u64;
    }
    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("pathtrace readback"),
        size: staging_bytes.max(4),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("pathtrace readback"),
    });
    for (r, base, row_bytes) in &layouts {
        for row in 0..r.height {
            let src = ((r.y + row) * fw + r.x) as u64 * ACCUM_STRIDE as u64 * 4;
            let dst = *base + row as u64 * *row_bytes;
            encoder.copy_buffer_to_buffer(accum, src, &staging, dst, *row_bytes);
        }
    }
    queue.submit(Some(encoder.finish()));
    let values = map_staging_f32(device, &staging)?;
    for (r, base, row_bytes) in layouts {
        let row_floats = (row_bytes / 4) as usize;
        let base = base as usize / 4;
        for row in 0..r.height {
            for col in 0..r.width {
                let staging_base = base + row as usize * row_floats + col as usize * ACCUM_STRIDE;
                let idx = (r.y + row) as usize * fw as usize + (r.x + col) as usize;
                apply_accum_pixel(&mut film.pixels_mut()[idx], &values, staging_base);
            }
        }
    }
    Ok(())
}

/// Await a buffer mapping instead of blocking on it.
///
/// The blocking form cannot work in a browser: `poll` returns immediately
/// there and the map callback is delivered by the JS event loop, which a
/// blocked thread is holding — so a synchronous readback deadlocks outright.
/// Awaiting hands control back so the callback can arrive.
#[cfg(target_arch = "wasm32")]
async fn map_staging_f32_async(
    device: &wgpu::Device,
    staging: &wgpu::Buffer,
) -> Result<Vec<f32>, RaytraceError> {
    let slice = staging.slice(..);
    let (tx, rx) = futures_channel::oneshot::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    // Still polled: on wasm this submits the work rather than waiting for it.
    let _ = device.poll(wgpu::PollType::Poll);
    match rx.await {
        Ok(Ok(())) => {}
        other => {
            return Err(RaytraceError::DeviceLost(format!(
                "readback failed: {other:?}"
            )))
        }
    }
    let mapped = slice.get_mapped_range().expect("buffer range is mapped");
    let values: Vec<f32> = bytemuck::cast_slice(&mapped).to_vec();
    drop(mapped);
    staging.unmap();
    Ok(values)
}

fn map_staging_f32(
    device: &wgpu::Device,
    staging: &wgpu::Buffer,
) -> Result<Vec<f32>, RaytraceError> {
    let slice = staging.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    match rx.recv() {
        Ok(Ok(())) => {}
        other => {
            return Err(RaytraceError::DeviceLost(format!(
                "readback failed: {other:?}"
            )))
        }
    }
    let mapped = slice.get_mapped_range().expect("buffer range is mapped");
    let values: Vec<f32> = bytemuck::cast_slice(&mapped).to_vec();
    drop(mapped);
    staging.unmap();
    Ok(values)
}

fn build_uniforms(
    scene: &RaytraceScene,
    camera: &RtCamera,
    settings: &RaytraceSettings,
    film: &Film,
    off: &Offsets,
    epsilon: f32,
    clip: Option<super::RenderRect>,
) -> Uniforms {
    let inv_view = camera.inv_view_matrix();
    let inv_proj = camera.inv_proj_matrix();
    let pos = camera.position();
    let right = camera.right();
    let up = camera.up();
    let fwd = camera.forward();

    let mut lut = [[0.0f32; 4]; 256];
    for (i, v) in ggx_albedo_table().iter().enumerate() {
        lut[i / 4][i % 4] = *v;
    }

    let mut flags = 0u32;
    // The scene having an environment is not enough — it also has to have made
    // it into the atlas.
    if scene.world.has_environment() && off.env_packed {
        flags |= 1;
    }
    if scene.shadows_all_opaque {
        flags |= 2;
    }
    // Some surface casts no shadow, or some light has blockers: shadow rays
    // ask each surface they meet.
    if scene.shadows_filtered {
        flags |= 16;
    }
    // Shadow catchers keep their reflections (`catcher_reflections`).
    if settings.catcher_reflections {
        flags |= 32;
    }
    // Spectral transport (`spectral`).
    if settings.spectral {
        flags |= 64;
    }
    // Biased glass-shadow caustic hops (matches CPU visibility).
    if settings.caustic_glass_shadows {
        flags |= 4;
    }
    // Light-path AOVs, when the film has room for them.
    let extras = film.extras();
    if extras.light_aovs {
        flags |= 8;
    }

    let motion_fields = motion_uniforms(camera);
    let motion_shutter = if camera.motion_shutter() > 0.0 && camera.motion_previous().is_some() {
        camera.motion_shutter()
    } else {
        0.0
    };
    let clip_arr = match clip {
        Some(r) => [r.x, r.y, r.width, r.height],
        None => [0, 0, 0, 0],
    };
    let redistribute = settings.sample_redistribution && settings.adaptive_threshold > 0.0;

    Uniforms {
        cam_pos: [
            pos.x,
            pos.y,
            pos.z,
            if camera.is_perspective() { 1.0 } else { 0.0 },
        ],
        // The *resolved* aperture, not the setting: a camera carrying an
        // f-stop has one even when the settings do not.
        cam_right: [right.x, right.y, right.z, camera.aperture()],
        cam_up: [up.x, up.y, up.z, camera.focus_distance()],
        cam_forward: [fwd.x, fwd.y, fwd.z, epsilon],
        inv_view: inv_view.elements,
        inv_proj: inv_proj.elements,
        background: [
            scene.world.background.x,
            scene.world.background.y,
            scene.world.background.z,
            scene.world.background_alpha,
        ],
        ambient: [
            scene.world.ambient.x,
            scene.world.ambient.y,
            scene.world.ambient.z,
            scene.world.environment_intensity,
        ],
        dims: [film.width(), film.height(), 0, 0],
        counts: [
            scene.tris.len() as u32,
            scene.materials.len() as u32,
            scene.lights.len() as u32,
            scene.emissive.len() as u32,
        ],
        data_offsets: [
            off.tri_base,
            off.emissive_base,
            off.material_base,
            off.light_base,
        ],
        idx_offsets: [
            off.order_base,
            off.tri_material_base,
            off.emissive_slot_base,
            off.emissive_tri_base,
        ],
        params: [
            settings.clamp_direct,
            settings.clamp_indirect,
            off.env_dist_total,
            motion_shutter,
        ],
        adaptive: [
            settings.adaptive_threshold,
            settings.adaptive_min_samples as f32,
            settings.caustic_roughness,
            settings.zero_variance_floor() as f32,
        ],
        limits: [
            settings.max_bounces,
            settings.min_bounces,
            settings.transparent_max_bounces,
            match settings.background {
                BackgroundMode::Color => 0,
                BackgroundMode::Environment => 1,
                BackgroundMode::Transparent => 2,
            },
        ],
        flags: [
            settings.seed as u32,
            (settings.seed >> 32) as u32,
            off.hemi_count,
            flags,
        ],
        env_offsets: [
            off.env_func_base,
            off.env_cond_base,
            off.env_marg_base,
            off.instance_base,
        ],
        env_dims: [
            off.env_dist_width,
            off.env_dist_height,
            // Only usable when the environment itself made it into the atlas —
            // importance-sampling a sky the kernel cannot read would aim every
            // sample at radiance of zero.
            u32::from(off.env_dist_width > 0 && (flags & 1) != 0),
            // Instances (`instance_base` above); 0 for none.
            off.instance_count,
        ],
        env_rect: off.env_rect,
        hemi: off.hemi,
        motion_inv_view: motion_fields.0,
        motion_inv_proj: motion_fields.1,
        motion_prev: motion_fields.2,
        motion_prev_right: motion_fields.3,
        motion_prev_up: motion_fields.4,
        motion_prev_forward: motion_fields.5,
        clip: clip_arr,
        render_params: [
            scene.scale(),
            if redistribute { 1.0 } else { 0.0 },
            // The iris, so the GPU shapes its bokeh the way the CPU does.
            camera.lens().blades as f32,
            camera.lens().anamorphic,
        ],
        fog_color: [
            scene.world.fog_color.x,
            scene.world.fog_color.y,
            scene.world.fog_color.z,
            scene.world.fog_mode as f32,
        ],
        fog_params: [
            scene.world.fog_near,
            scene.world.fog_far,
            scene.world.fog_density,
            settings.shadow_terminator,
        ],
        albedo_lut: lut,
        bounce_limits: [
            settings.diffuse_max_bounces,
            settings.glossy_max_bounces,
            settings.transmission_max_bounces,
            // The light groups and mattes the film keeps.
            extras.light_groups as u32 | (extras.mattes as u32) << 8,
        ],
        crypto: [
            off.crypto_base,
            off.crypto_base + scene.tris.len() as u32,
            extras.cryptomatte as u32,
            off.crypto_on as u32,
        ],
        medium: scene.medium.map_or([0.0; 4], |m| {
            [
                m.density.max(0.0),
                m.anisotropy,
                m.bounds.is_some() as u32 as f32,
                0.0,
            ]
        }),
        medium_albedo: scene
            .medium
            .map_or([0.0; 4], |m| [m.albedo.x, m.albedo.y, m.albedo.z, 0.0]),
        medium_min: scene
            .medium
            .and_then(|m| m.bounds)
            .map_or([0.0; 4], |(lo, _)| [lo.x, lo.y, lo.z, 0.0]),
        medium_max: scene
            .medium
            .and_then(|m| m.bounds)
            .map_or([0.0; 4], |(_, hi)| [hi.x, hi.y, hi.z, 0.0]),
        volumes: [
            scene.volumes.len() as u32,
            off.volume_base,
            super::integrator::VOLUME_EMISSION_SAMPLES,
            0,
        ],
        light_tree: [
            scene.use_light_tree as u32,
            off.light_tree_base,
            scene.tree_lights.len() as u32,
            scene.distant_lights.len() as u32,
        ],
    }
}

/// Two matrices and four vectors: the previous view-projection, the current
/// one, and the shutter's origin and direction deltas.
type MotionUniforms = ([f32; 16], [f32; 16], [f32; 4], [f32; 4], [f32; 4], [f32; 4]);

fn motion_uniforms(camera: &RtCamera) -> MotionUniforms {
    let Some(prev) = camera.motion_previous() else {
        return ([0.0; 16], [0.0; 16], [0.0; 4], [0.0; 4], [0.0; 4], [0.0; 4]);
    };
    if camera.motion_shutter() <= 0.0 {
        return ([0.0; 16], [0.0; 16], [0.0; 4], [0.0; 4], [0.0; 4], [0.0; 4]);
    }
    let p = prev.position();
    (
        prev.inv_view_matrix().elements,
        prev.inv_proj_matrix().elements,
        [p.x, p.y, p.z, if prev.is_perspective() { 1.0 } else { 0.0 }],
        [prev.right().x, prev.right().y, prev.right().z, 0.0],
        [prev.up().x, prev.up().y, prev.up().z, 0.0],
        [prev.forward().x, prev.forward().y, prev.forward().z, 0.0],
    )
}

// ------------------------------------------------------------------- packing

/// Shelf packer for the texture atlas. Textures arrive in no useful order, so
/// they are packed as they come into rows whose height is set by the first
/// texture in each — simple, and within a few percent of optimal for the
/// power-of-two sizes textures actually are.
struct Atlas {
    side: u32,
    /// Pages packed so far, each `side²` texels of rgba16f; the last is the
    /// one shelves are going into.
    pages: Vec<Vec<u16>>,
    max_pages: u32,
    shelf_x: u32,
    shelf_y: u32,
    shelf_height: u32,
    /// Rightmost column and lowest row any shelf on any page reached, so the
    /// upload can be cropped.
    used_width: u32,
    used_height: u32,
    /// Rectangles already packed, by `Arc` identity — a map shared by twenty
    /// materials is copied in once, as it is decoded once.
    placed: HashMap<usize, [f32; 4]>,
    /// How much each texture is shrunk going in (a power of two; 1 for not
    /// at all), by `Arc` identity: [`Atlas::plan`]'s budget.
    steps: HashMap<usize, u32>,
}

impl Atlas {
    fn new(side: u32, max_pages: u32) -> Self {
        Self {
            side: side.max(256),
            pages: Vec::new(),
            max_pages: max_pages.max(1),
            shelf_x: 0,
            shelf_y: 0,
            shelf_height: 0,
            used_width: 0,
            used_height: 0,
            placed: HashMap::new(),
            steps: HashMap::new(),
        }
    }

    /// As [`Self::insert`], but returns the existing rectangle when this exact
    /// texture has already been packed.
    /// Fit `textures` (each once) and `reserved` texels besides into the
    /// atlas: while they would not fit — at 60% of its pages' area, for what
    /// shelf packing wastes — the largest is halved, so a scene with more texture
    /// than the atlas holds keeps every texture at a lower resolution rather
    /// than dropping some (a plant pack's twenty 4K maps). Returns how many
    /// were shrunk.
    fn plan<'t>(
        &mut self,
        textures: impl IntoIterator<Item = &'t Arc<CpuTexture>>,
        reserved: u64,
    ) -> usize {
        let mut entries: Vec<(usize, u32, u32, u32)> = Vec::new();
        for t in textures {
            let key = Arc::as_ptr(t) as usize;
            if !entries.iter().any(|e| e.0 == key) {
                entries.push((key, t.width(), t.height(), 1));
            }
        }
        let side = self.side as u64;
        let budget = side * side * self.max_pages as u64 * 6 / 10;
        let area = |e: &(usize, u32, u32, u32)| {
            (e.1.div_ceil(e.3) + ATLAS_PAD) as u64 * (e.2.div_ceil(e.3) + ATLAS_PAD) as u64
        };
        // Wider or taller than the atlas never fits.
        for e in &mut entries {
            while e.1.div_ceil(e.3) > self.side || e.2.div_ceil(e.3) > self.side {
                e.3 *= 2;
            }
        }
        while reserved + entries.iter().map(area).sum::<u64>() > budget {
            let Some(e) = entries
                .iter_mut()
                .filter(|e| e.1.div_ceil(e.3).max(e.2.div_ceil(e.3)) > 64)
                .max_by_key(|e| area(e))
            else {
                break;
            };
            e.3 *= 2;
        }
        let shrunk = entries.iter().filter(|e| e.3 > 1).count();
        self.steps = entries
            .into_iter()
            .filter(|e| e.3 > 1)
            .map(|e| (e.0, e.3))
            .collect();
        shrunk
    }

    fn insert_shared(&mut self, tex: &Arc<CpuTexture>) -> Option<[f32; 4]> {
        let key = Arc::as_ptr(tex) as usize;
        if let Some(rect) = self.placed.get(&key) {
            return Some(*rect);
        }
        let step = self.steps.get(&key).copied().unwrap_or(1);
        let rect = self.insert_scaled(tex, step)?;
        self.placed.insert(key, rect);
        Some(rect)
    }

    fn ensure_allocated(&mut self) {
        if self.pages.is_empty() {
            self.pages
                .push(vec![0u16; (self.side * self.side * 4) as usize]);
        }
    }

    /// Move on to a fresh page, if there is room for one.
    fn next_page(&mut self) -> bool {
        if self.pages.is_empty() || self.pages.len() as u32 >= self.max_pages {
            return false;
        }
        self.pages
            .push(vec![0u16; (self.side * self.side * 4) as usize]);
        self.shelf_x = 0;
        self.shelf_y = 0;
        self.shelf_height = 0;
        true
    }

    /// Copy a decoded texture in and return its rectangle, or `None` if it does
    /// not fit.
    fn insert(&mut self, tex: &CpuTexture) -> Option<[f32; 4]> {
        self.insert_scaled(tex, 1)
    }

    /// [`Self::insert`], each side shrunk `step` times (a box filter over
    /// `step × step` texels, in linear).
    fn insert_scaled(&mut self, tex: &CpuTexture, step: u32) -> Option<[f32; 4]> {
        let step = step.max(1);
        let (tw, th) = (tex.width(), tex.height());
        let (w, h) = (tw.div_ceil(step), th.div_ceil(step));
        if w == 0 || h == 0 || w > self.side || h > self.side {
            return None;
        }
        self.ensure_allocated();
        if self.shelf_x + w + ATLAS_PAD > self.side {
            self.shelf_y += self.shelf_height + ATLAS_PAD;
            self.shelf_x = 0;
            self.shelf_height = 0;
        }
        if self.shelf_y + h > self.side && !self.next_page() {
            return None;
        }
        let page = self.pages.len() - 1;
        let (x0, y0) = (self.shelf_x, self.shelf_y);
        let flip = tex.flips_y();
        for y in 0..h {
            // `flip_y` is baked in here, so the kernel never has to know about
            // it — one branch removed from the innermost sampling path.
            let src_y = if flip { h - 1 - y } else { y };
            for x in 0..w {
                let c = if step == 1 {
                    tex.texel_at(x, src_y)
                } else {
                    let mut sum = [0.0f32; 4];
                    let mut n = 0.0f32;
                    for yy in src_y * step..((src_y + 1) * step).min(th) {
                        for xx in x * step..((x + 1) * step).min(tw) {
                            let t = tex.texel_at(xx, yy);
                            for k in 0..4 {
                                sum[k] += t[k];
                            }
                            n += 1.0;
                        }
                    }
                    sum.map(|v| v / n.max(1.0))
                };
                let d = (((y0 + y) * self.side + x0 + x) * 4) as usize;
                for (dst, v) in self.pages[page][d..d + 4].iter_mut().zip(c) {
                    // Clamped to the largest finite half. An HDR environment
                    // can legitimately hold values past this, and letting one
                    // become an infinity would put a NaN into the film on the
                    // first ray that found it — permanently, since the film is
                    // a running sum.
                    *dst =
                        crate::renderer::gpu_texture::f32_to_f16_bits(v.clamp(-65504.0, 65504.0));
                }
            }
        }
        self.shelf_x += w + ATLAS_PAD;
        self.used_width = self.used_width.max(x0 + w);
        self.shelf_height = self.shelf_height.max(h);
        self.used_height = self.used_height.max(y0 + h);
        let x = page as u32 * ATLAS_PAGE_STRIDE + x0;
        Some([x as f32, y0 as f32, w as f32, h as f32])
    }

    /// Crop to what was packed and upload.
    ///
    /// The binding has to exist even for a scene with no textures at all, but
    /// it does not have to be 4096² — that is 134 MB of `rgba16float` allocated,
    /// zeroed and pushed across the bus to be sampled zero times. Packing runs
    /// at full width so the shelf arithmetic stays simple; only the upload is
    /// cropped, and since rectangles are measured from the origin they stay
    /// valid.
    fn upload(
        self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        caps: GpuCaps,
    ) -> wgpu::TextureView {
        let used_w = self.used_width.max(1);
        let used_h = self.used_height.max(1);
        let fits = caps.check_texture_upload(used_w, used_h).is_ok();
        let (w, h) = if fits && !self.pages.is_empty() {
            (used_w, used_h)
        } else {
            (1, 1)
        };
        let layers = if fits {
            self.pages.len().max(1) as u32
        } else {
            1
        };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("pathtrace atlas"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: layers,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        // A page at a time, each cropped to the rows and columns any page
        // used: the rectangles are measured from each page's origin, so
        // they stay valid.
        for layer in 0..layers {
            let mut pixels = vec![0u16; (w * h * 4) as usize];
            if let Some(page) = self.pages.get(layer as usize).filter(|_| fits) {
                for y in 0..h {
                    let src = (y * self.side * 4) as usize;
                    let dst = (y * w * 4) as usize;
                    let n = (w * 4) as usize;
                    pixels[dst..dst + n].copy_from_slice(&page[src..src + n]);
                }
            }
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: 0,
                        z: layer,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                bytemuck::cast_slice(&pixels),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(w * 8),
                    rows_per_image: Some(h),
                },
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
        }
        texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        })
    }
}

fn wrap_code(w: TextureWrap) -> u32 {
    match w {
        TextureWrap::ClampToEdge => 0,
        TextureWrap::Repeat => 1,
        TextureWrap::MirroredRepeat => 2,
    }
}

/// Flatten the scene into the four device buffers.
fn pack_scene(scene: &RaytraceScene, caps: GpuCaps) -> Packed {
    let n_tris = scene.tris.len();
    let mut atlas = Atlas::new(caps.atlas_side, caps.atlas_pages);
    let mut notes: Vec<String> = Vec::new();
    if caps.atlas_side < ATLAS_SIZE {
        notes.push(format!(
            "atlas capped at {}² texels (device max texture {}); oversized maps use material constants",
            caps.atlas_side, caps.max_texture_2d
        ));
    }

    // --- nodes: two vec4 each, with the child links bitcast into `w`. The
    // world-space tree first, then each instanced geometry's, then the tree
    // over the instances — each moved to where it lands, its child links by
    // its first node and its leaves by where its order lands in `idx`.
    let mut tree_bases: Vec<(u32, u32)> = Vec::new(); // (node, order) per BLAS
    let (mut node_at, mut order_at) = (
        scene.bvh.node_count() as u32,
        scene.bvh.order().len() as u32,
    );
    for b in &scene.blases {
        tree_bases.push((node_at, order_at));
        node_at += b.bvh.node_count() as u32;
        order_at += b.bvh.order().len() as u32;
    }
    let (tlas_node, tlas_order) = (node_at, order_at);
    let mut nodes = Vec::with_capacity((tlas_node as usize + scene.tlas.node_count()) * 8);
    let mut push_tree = |bvh: &super::bvh::RtBvh, node_base: u32, order_base: u32| {
        for i in 0..bvh.node_count() {
            let n = bvh.node(i);
            let link = if n.count > 0 {
                n.left_or_first + order_base
            } else {
                n.left_or_first + node_base
            };
            nodes.extend_from_slice(&[
                n.min[0],
                n.min[1],
                n.min[2],
                f32::from_bits(link),
                n.max[0],
                n.max[1],
                n.max[2],
                f32::from_bits(n.count),
            ]);
        }
    };
    push_tree(&scene.bvh, 0, 0);
    for (b, &(node_base, order_base)) in scene.blases.iter().zip(&tree_bases) {
        push_tree(&b.bvh, node_base, order_base);
    }
    if !scene.instances.is_empty() {
        push_tree(&scene.tlas, tlas_node, tlas_order);
    }

    // --- data: triangles, then emissive, then materials, then lights.
    let mut data: Vec<f32> = Vec::with_capacity(n_tris * TRI_STRIDE + 4096);
    let tri_base = 0u32;
    for (i, t) in scene.tris.iter().enumerate() {
        let sh = &scene.shading[i];
        for v in t {
            data.extend_from_slice(&[v.x, v.y, v.z]);
        }
        for n in &sh.normals {
            data.extend_from_slice(&[n.x, n.y, n.z]);
        }
        for uv in &sh.uvs {
            data.extend_from_slice(&[uv.x, uv.y]);
        }
        for c in &sh.colors {
            data.extend_from_slice(&[c.x, c.y, c.z]);
        }
    }

    let emissive_base = data.len() as u32;
    for e in &scene.emissive.tris {
        let start = data.len();
        data.resize(start + EMIT_STRIDE, 0.0);
        data[start] = e.area;
        data[start + 1] = e.cdf;
        data[start + 2] = f32::from_bits(e.instance);
    }
    for l in &scene.emissive.local {
        let start = data.len();
        data.resize(start + EMIT_STRIDE, 0.0);
        data[start + 1] = l.cdf;
    }

    // Budget the atlas before anything goes in: every map, cookie and
    // decal, with the environment's faces reserved.
    {
        let maps: Vec<Arc<CpuTexture>> = scene
            .materials
            .iter()
            .flat_map(|m| material_maps(m).into_iter().flatten())
            .chain(scene.cookies.iter().cloned())
            .chain(scene.decals.iter().map(|d| d.texture.clone()))
            .collect();
        let reserved = scene.world.env_faces().map_or(0, |f| {
            f.iter()
                .map(|t| (t.width() + ATLAS_PAD) as u64 * (t.height() + ATLAS_PAD) as u64)
                .sum()
        });
        let shrunk = atlas.plan(&maps, reserved);
        if shrunk > 0 {
            notes.push(format!(
                "{shrunk} of {} textures shrunk to fit the {}² texture atlas",
                maps.len(),
                atlas.side
            ));
        }
    }

    let material_base = data.len() as u32;
    for (mi, m) in scene.materials.iter().enumerate() {
        let start = data.len();
        data.resize(start + MAT_STRIDE, 0.0);
        let s = &mut data[start..start + MAT_STRIDE];
        s[0] = m.base_color.x;
        s[1] = m.base_color.y;
        s[2] = m.base_color.z;
        s[3] = m.opacity;
        s[4] = m.emission.x;
        s[5] = m.emission.y;
        s[6] = m.emission.z;
        s[7] = m.alpha_test;
        s[8] = m.roughness;
        s[9] = m.metallic;
        s[10] = m.transmission;
        s[11] = m.ior;
        s[12] = m.attenuation_color.x;
        s[13] = m.attenuation_color.y;
        s[14] = m.attenuation_color.z;
        s[15] = m.attenuation_distance;
        s[16] = m.clearcoat;
        s[17] = m.clearcoat_roughness;
        s[18] = m.specular_tint.x;
        s[19] = m.specular_tint.y;
        s[20] = m.specular_tint.z;
        s[21] = m.anisotropy;
        s[22] = m.anisotropy_rotation;
        s[23] = if m.unlit { 1.0 } else { 0.0 };
        s[24] = m.sheen;
        s[25] = m.sheen_color.x;
        s[26] = m.sheen_color.y;
        s[27] = m.sheen_color.z;
        s[28] = m.sheen_roughness;
        s[29] = m.iridescence;
        s[30] = m.iridescence_ior;
        s[31] = m.iridescence_thickness;
        s[32] = m.dispersion;
        s[33] = m.subsurface;
        s[34] = m.subsurface_radius.x;
        s[35] = m.subsurface_radius.y;
        s[84] = m.subsurface_radius.z;
        s[85] = if m.thin_walled { 1.0 } else { 0.0 };
        s[81] = m.normal_scale.x;
        s[82] = m.normal_scale.y;
        // Ray visibility (bits 0–4), shadow catcher, holdout, area light, then
        // the emitter's receiver and blocker sets — 24 bits, exact in an f32;
        // the sets the surface belongs to as raw bits; an area light's spread.
        s[86] = (m.visibility as u32
            | (m.shadow_catcher as u32) << 5
            | (m.holdout as u32) << 6
            | (m.area_light as u32) << 7
            | (m.link_receivers as u32) << 8
            | (m.link_blockers as u32) << 16) as f32;
        s[87] = f32::from_bits(m.link_membership);
        s[88] = m.spread;
        // Its decals: first and count among those packed after the lights.
        s[89] = m.decals.0 as f32;
        s[90] = m.decals.1 as f32;
        s[91] = m.priority as f32;
        s[92] = m.bevel;
        // Flakes: colour, size, coverage (0 none), spread, roughness.
        write3(s, 93, m.flake_color);
        s[96] = m.flake_size;
        s[97] = m.flake_coverage;
        s[98] = m.flake_spread;
        s[99] = m.flake_roughness;
        // Wear by shape, its 15 numbers as `RtMaterial::wear` keeps them.
        s[100..115].copy_from_slice(&m.wear);
        // A measured table: where it lands in `data`, filled in below once
        // the tables are placed; none until then.
        s[115] = f32::from_bits(u32::MAX);
        // The coat's tint, then translucency and its colour.
        write3(s, 116, m.clearcoat_tint);
        s[119] = m.diffuse_transmission;
        write3(s, 120, m.diffuse_transmission_color);

        // Wrap modes, two bits an axis: the first five maps' in 83, the
        // translucency maps' in 141 (an f32 holds 24 bits exactly).
        let mut wrap_bits = 0u32;
        let mut wrap_bits_2 = 0u32;
        for (slot, tex) in material_maps(m).iter().enumerate() {
            let Some(tex) = tex else { continue };
            let o = map_at(slot);
            match atlas.insert_shared(tex) {
                Some(rect) => {
                    s[o..o + 4].copy_from_slice(&rect);
                    let (offset, repeat, rotation) = tex.uv_transform();
                    s[o + 4] = offset.x;
                    s[o + 5] = offset.y;
                    s[o + 6] = repeat.x;
                    s[o + 7] = repeat.y;
                    s[o + 8] = rotation;
                    let (wrap_s, wrap_t) = tex.wrap_modes();
                    let (bits, k) = if slot < 5 { (&mut wrap_bits, slot) } else { (&mut wrap_bits_2, slot - 5) };
                    *bits |= wrap_code(wrap_s) << (k * 2);
                    *bits |= wrap_code(wrap_t) << (10 + k * 2);
                }
                None => notes.push(format!(
                    "material {mi}, map {slot}: {}x{} does not fit the atlas; the constant is used instead",
                    tex.width(),
                    tex.height()
                )),
            }
        }
        s[83] = wrap_bits as f32;
        s[141] = wrap_bits_2 as f32;
    }

    let light_base = data.len() as u32;
    for (li, l) in scene.lights.iter().enumerate() {
        let start = data.len();
        data.resize(start + LIGHT_STRIDE, 0.0);
        let s = &mut data[start..start + LIGHT_STRIDE];
        // Its light group (`RaytraceScene::light_groups`), 255 for none.
        s[30] = scene.light_groups.get(li).copied().unwrap_or(255) as f32;
        // Its receiver and blocker sets and visibility (`light_links`).
        let link = scene.light_links.get(li).copied().unwrap_or_default();
        s[31] = (link.receivers as u32
            | (link.blockers as u32) << 8
            | (link.visibility as u32) << 16) as f32;
        // Its IES table's place in `data`, filled in once the tables are
        // placed; none until then.
        s[19] = f32::from_bits(u32::MAX);
        match *l {
            RtLight::Directional {
                direction,
                radiance,
                angular_radius,
            } => {
                s[0] = 0.0;
                write3(s, 1, direction);
                write3(s, 4, radiance);
                s[7] = angular_radius;
            }
            RtLight::Point {
                position,
                intensity,
                radius,
                distance,
                decay,
            } => {
                s[0] = 1.0;
                write3(s, 1, position);
                write3(s, 4, intensity);
                s[7] = radius;
                s[11] = distance;
                s[15] = decay;
            }
            RtLight::Spot {
                position,
                direction,
                intensity,
                radius,
                distance,
                decay,
                cos_outer,
                cos_inner,
                cookie,
            } => {
                s[0] = 2.0;
                write3(s, 1, position);
                write3(s, 4, intensity);
                s[7] = radius;
                write3(s, 8, direction);
                s[11] = distance;
                s[15] = decay;
                s[16] = cos_outer;
                s[17] = cos_inner;
                // The cookie: projection at 12–14 and 18, then a map slot laid
                // out as a material's (rect, offset, repeat, rotation) at
                // 20–28 and its wrap bits at 29. No rect is no cookie.
                if let Some(c) = cookie
                    && let Some(tex) = scene.cookies.get(c.texture as usize)
                {
                    match atlas.insert_shared(tex) {
                        Some(rect) => {
                            write3(s, 12, c.right);
                            s[18] = c.inv_tan;
                            s[20..24].copy_from_slice(&rect);
                            let (offset, repeat, rotation) = tex.uv_transform();
                            s[24] = offset.x;
                            s[25] = offset.y;
                            s[26] = repeat.x;
                            s[27] = repeat.y;
                            s[28] = rotation;
                            let (wrap_s, wrap_t) = tex.wrap_modes();
                            s[29] = (wrap_code(wrap_s) | (wrap_code(wrap_t) << 2)) as f32;
                        }
                        None => notes.push(format!(
                            "spot light cookie {}x{} does not fit the atlas; the light is drawn without it",
                            tex.width(),
                            tex.height()
                        )),
                    }
                }
            }
            RtLight::Rect {
                position,
                right,
                up,
                radiance,
            } => {
                s[0] = 3.0;
                write3(s, 1, position);
                write3(s, 4, radiance);
                write3(s, 8, right);
                write3(s, 12, up);
            }
        }
    }

    // --- the decals, straight after the lights, where the kernel finds them
    // (`decal_base`): the world-to-box matrix's three rows, the box's +z and
    // whether it wraps, its +x and the arc, opacity, roughness, metalness and
    // the facing cosine, then the texture as a cookie's slot is laid out.
    for d in &scene.decals {
        let start = data.len();
        data.resize(start + DECAL_STRIDE, 0.0);
        let s = &mut data[start..start + DECAL_STRIDE];
        let e = &d.inv.elements;
        for r in 0..3 {
            for c in 0..4 {
                s[r * 4 + c] = e[c * 4 + r];
            }
        }
        write3(s, 12, d.axis);
        s[15] = if d.arc.is_some() { 1.0 } else { 0.0 };
        write3(s, 16, d.right);
        s[19] = d.arc.unwrap_or(0.0);
        s[20] = d.opacity;
        s[21] = d.roughness;
        s[22] = d.metallic;
        s[23] = d.cos_max;
        match atlas.insert_shared(&d.texture) {
            Some(rect) => {
                s[24..28].copy_from_slice(&rect);
                let (offset, repeat, rotation) = d.texture.uv_transform();
                s[28] = offset.x;
                s[29] = offset.y;
                s[30] = repeat.x;
                s[31] = repeat.y;
                s[32] = rotation;
                let (wrap_s, wrap_t) = d.texture.wrap_modes();
                s[33] = (wrap_code(wrap_s) | (wrap_code(wrap_t) << 2)) as f32;
            }
            None => notes.push(format!(
                "decal {}x{} does not fit the atlas; it is left out",
                d.texture.width(),
                d.texture.height()
            )),
        }
    }

    // --- measured BRDF tables, each once, and the materials pointed at them.
    let mut table_at: Vec<u32> = Vec::with_capacity(scene.measured.len());
    for t in &scene.measured {
        table_at.push(data.len() as u32);
        data.extend_from_slice(&t.table);
    }
    for (mi, m) in scene.materials.iter().enumerate() {
        if let Some(&at) = table_at.get((m.measured as usize).wrapping_sub(1)) {
            data[material_base as usize + mi * MAT_STRIDE + 115] = f32::from_bits(at);
        }
    }

    // --- IES tables, each once, and the lights pointed at them: the table's
    // place at 19, and the axis at 8–10 (a spot's direction is already there).
    let mut ies_at: Vec<u32> = Vec::with_capacity(scene.ies.len());
    for p in &scene.ies {
        ies_at.push(data.len() as u32);
        data.extend_from_slice(&p.table);
    }
    for (li, profile) in scene.light_profiles.iter().enumerate() {
        if let Some((k, axis)) = profile
            && let Some(&at) = ies_at.get(*k as usize)
        {
            let s = light_base as usize + li * LIGHT_STRIDE;
            data[s + 19] = f32::from_bits(at);
            data[s + 8] = axis.x;
            data[s + 9] = axis.y;
            data[s + 10] = axis.z;
        }
    }

    // --- the environment's sampling distribution. Only the CDFs and the
    // function are uploaded; the per-row integrals exist to *build* the
    // marginal CDF and are not read again.
    let mut env_func_base = 0u32;
    let mut env_cond_base = 0u32;
    let mut env_marg_base = 0u32;
    let mut env_dist_width = 0u32;
    let mut env_dist_height = 0u32;
    let mut env_dist_total = 0.0f32;
    if let Some(dist) = scene.world.env_distribution() {
        let (func, cond, _row, marg) = dist.arrays();
        env_func_base = data.len() as u32;
        data.extend_from_slice(func);
        env_cond_base = data.len() as u32;
        data.extend_from_slice(cond);
        env_marg_base = data.len() as u32;
        data.extend_from_slice(marg);
        env_dist_width = dist.width() as u32;
        env_dist_height = dist.height() as u32;
        env_dist_total = dist.total();
    }

    // --- voxel volumes.
    let volume_base = pack_volumes(&scene.volumes, &mut data);
    // --- light trees.
    let light_tree_base = pack_light_trees(scene, &mut data);

    // --- idx: order, per-triangle material, emissive slot, emissive triangle.
    let order_base = 0u32;
    let mut idx: Vec<u32> = Vec::with_capacity(n_tris * 3 + scene.emissive.len());
    idx.extend_from_slice(scene.bvh.order());
    // Each instanced geometry's order, as global triangle numbers; then the
    // instance tree's, as instance numbers.
    for b in &scene.blases {
        idx.extend(b.bvh.order().iter().map(|&t| t + b.first));
    }
    if !scene.instances.is_empty() {
        idx.extend_from_slice(scene.tlas.order());
    }
    let tri_material_base = idx.len() as u32;
    // The material in the low 16 bits; the triangle's light group and matte
    // (`RaytraceScene::tri_tags`) above them.
    idx.extend(scene.shading.iter().enumerate().map(|(i, s)| {
        let tag = scene
            .tri_tags
            .get(i)
            .copied()
            .unwrap_or(super::scene::NO_TAG) as u32;
        (s.material & 0xffff) | (tag << 16)
    }));
    let emissive_slot_base = idx.len() as u32;
    // The scene already keeps this mapping; searching the emitter list per
    // triangle would be O(triangles x emitters), which on a scene with a
    // hundred thousand triangles and a thousand emitters is a hundred million
    // comparisons for a table that already exists.
    if scene.emissive.slots().len() == n_tris {
        idx.extend_from_slice(scene.emissive.slots());
    } else {
        idx.resize(idx.len() + n_tris, u32::MAX);
    }
    let emissive_tri_base = idx.len() as u32;
    idx.extend(scene.emissive.tris.iter().map(|e| e.triangle));
    idx.extend(scene.emissive.local.iter().map(|l| l.triangle));
    // Each triangle's Cryptomatte entry, then each entry's two IDs.
    let crypto_base = idx.len() as u32;
    if !scene.tri_crypto.is_empty() {
        idx.extend((0..n_tris).map(|i| {
            scene
                .tri_crypto
                .get(i)
                .copied()
                .unwrap_or(super::scene::NO_CRYPTO)
        }));
        idx.extend(
            scene
                .crypto_ids
                .iter()
                .flat_map(|ids| ids.map(f32::to_bits)),
        );
    }

    // --- environment, packed into the same atlas.
    let mut env_rect = [[0.0f32; 4]; 6];
    // All six faces or none. A missing rectangle reads as a full-white sample,
    // so a partial pack would light the scene from a white sky rather than
    // dropping the environment — the loud failure of the two.
    let mut env_packed = false;
    if let Some(faces) = scene.world.env_faces() {
        env_packed = true;
        for (i, face) in faces.iter().enumerate() {
            match atlas.insert(face) {
                Some(rect) => env_rect[i] = rect,
                None => env_packed = false,
            }
        }
        if !env_packed {
            env_rect = [[0.0f32; 4]; 6];
            notes.push(
                "environment map does not fit the texture atlas; the GPU backend renders no environment"
                    .into(),
            );
        }
    }

    let mut hemi = [[0.0f32; 4]; 12];
    let hemi_count = scene.world.hemispheres.len().min(4);
    for (i, h) in scene.world.hemispheres.iter().take(4).enumerate() {
        hemi[i * 3] = [h.sky.x, h.sky.y, h.sky.z, 0.0];
        hemi[i * 3 + 1] = [h.ground.x, h.ground.y, h.ground.z, 0.0];
        hemi[i * 3 + 2] = [h.up.x, h.up.y, h.up.z, 0.0];
    }
    if scene.world.hemispheres.len() > 4 {
        notes.push(format!(
            "{} hemisphere lights; the GPU kernel carries 4",
            scene.world.hemispheres.len()
        ));
    }

    // --- instances: a header (the instance tree's root, how many triangles
    // are in world space), then each instance's world and inverse transforms
    // as three rows of four, its geometry's root node and its tint.
    let instance_base = data.len() as u32;
    if !scene.instances.is_empty() {
        data.extend_from_slice(&[
            f32::from_bits(tlas_node),
            f32::from_bits(scene.flat_count),
            0.0,
            0.0,
        ]);
        let rows = |m: &crate::math::Matrix4| {
            let e = &m.elements;
            [
                e[0], e[4], e[8], e[12], e[1], e[5], e[9], e[13], e[2], e[6], e[10], e[14],
            ]
        };
        for (k, inst) in scene.instances.iter().enumerate() {
            let c = scene.emissive.copies[k];
            data.extend_from_slice(&rows(&inst.world));
            data.extend_from_slice(&rows(&inst.inv));
            data.extend_from_slice(&[
                f32::from_bits(tree_bases[inst.blas as usize].0),
                inst.color.x,
                inst.color.y,
                inst.color.z,
                // Its emitter entry, and its geometry's emitters.
                f32::from_bits(c.entry),
                f32::from_bits(c.first),
                f32::from_bits(c.count),
                0.0,
            ]);
        }
    }

    Packed {
        nodes,
        data,
        idx,
        tri_base,
        instance_base,
        instance_count: scene.instances.len() as u32,
        emissive_base,
        material_base,
        light_base,
        order_base,
        tri_material_base,
        emissive_slot_base,
        emissive_tri_base,
        crypto_base,
        atlas,
        env_func_base,
        env_cond_base,
        env_marg_base,
        env_dist_width,
        env_dist_height,
        env_dist_total,
        env_rect,
        env_packed,
        hemi,
        hemi_count: hemi_count as u32,
        volume_base,
        light_tree_base,
        notes,
    }
}

/// Floats a light-tree node takes in `data`; MUST match `LT_STRIDE` in
/// pathtrace.wgsl.
const LT_STRIDE: usize = 16;

/// Append the light trees to `data`; returns where their header is. Header
/// (as bits): the analytic tree's nodes, `tree_lights`, `distant_lights`, the
/// emitter tree's nodes, each emitter entry's leaf. A node: min, max,
/// energy, cone axis, `θo`, `θe`, then (as bits) its right child and item
/// (`u32::MAX` for none) and parent.
fn pack_light_trees(scene: &RaytraceScene, data: &mut Vec<f32>) -> u32 {
    let base = data.len() as u32;
    data.resize(data.len() + 8, 0.0);
    let bits = f32::from_bits;
    let nodes = |data: &mut Vec<f32>, tree: &super::light_tree::LightTree| {
        let at = data.len() as u32;
        data.reserve(tree.nodes.len() * LT_STRIDE);
        for n in &tree.nodes {
            data.extend_from_slice(&[
                n.min.x,
                n.min.y,
                n.min.z,
                n.max.x,
                n.max.y,
                n.max.z,
                n.energy,
                n.cone.axis.x,
                n.cone.axis.y,
                n.cone.axis.z,
                n.cone.theta_o,
                n.cone.theta_e,
                bits(n.right),
                bits(n.item),
                bits(n.parent),
                0.0,
            ]);
        }
        at
    };
    let analytic = nodes(data, &scene.light_tree);
    let tree_lights = data.len() as u32;
    data.extend(scene.tree_lights.iter().map(|&i| bits(i)));
    let distant = data.len() as u32;
    data.extend(scene.distant_lights.iter().map(|&i| bits(i)));
    let emissive = nodes(data, &scene.emissive_tree);
    let leaves = data.len() as u32;
    data.extend(scene.emissive_tree.leaf_of.iter().map(|&i| bits(i)));
    let h = base as usize;
    data[h..h + 5].copy_from_slice(&[
        bits(analytic),
        bits(tree_lights),
        bits(distant),
        bits(emissive),
        bits(leaves),
    ]);
    data[h + 5] = bits(scene.light_tree.nodes.len() as u32);
    data[h + 6] = bits(scene.emissive_tree.nodes.len() as u32);
    base
}

/// Floats a voxel volume's header takes in `data`; MUST match `VOL_STRIDE`
/// in pathtrace.wgsl.
const VOL_STRIDE: usize = 40;

/// Append `scene.volumes` to `data`, headers first (`VOL_STRIDE` each), then
/// each one's grids, majorants and emitting-brick flags; returns where the
/// headers start. Header: world-to-voxel rows (12), density dims and brick
/// counts (as bits), density scale, albedo, anisotropy, emission colour
/// times strength, black-body intensity, then the offsets of the density,
/// majorant, flag, emission and temperature arrays (as bits, `u32::MAX`
/// for none) with the latter two's dims, and whether any brick emits.
fn pack_volumes(volumes: &[super::volumes::RtVolume], data: &mut Vec<f32>) -> u32 {
    let base = data.len() as u32;
    data.resize(data.len() + volumes.len() * VOL_STRIDE, 0.0);
    let bits = |v: u32| f32::from_bits(v);
    for (k, v) in volumes.iter().enumerate() {
        let push = |data: &mut Vec<f32>, values: &[f32]| {
            let at = data.len() as u32;
            data.extend_from_slice(values);
            at
        };
        let density_at = push(data, &v.volume.density.values);
        let majorant_at = push(data, &v.majorant);
        let flags: Vec<f32> = v.emits.iter().map(|&e| e as u32 as f32).collect();
        let emits_at = push(data, &flags);
        let grid = |data: &mut Vec<f32>,
                    g: &Option<Arc<crate::grid_volume::VoxelGrid>>,
                    on: bool| match g {
            Some(g) if on => (push(data, &g.values), g.dims),
            _ => (u32::MAX, [1, 1, 1]),
        };
        let vol = &v.volume;
        let (emission_at, emission_dims) = grid(data, &vol.emission, vol.emission_strength > 0.0);
        let (temperature_at, temperature_dims) =
            grid(data, &vol.temperature, vol.blackbody_intensity > 0.0);
        let h = &mut data[base as usize + k * VOL_STRIDE..base as usize + (k + 1) * VOL_STRIDE];
        let e = &v.to_voxel.elements;
        for r in 0..3 {
            for c in 0..4 {
                h[r * 4 + c] = e[c * 4 + r];
            }
        }
        let d = vol.density.dims;
        h[12..15].copy_from_slice(&[bits(d[0]), bits(d[1]), bits(d[2])]);
        h[15..18].copy_from_slice(&[bits(v.bricks[0]), bits(v.bricks[1]), bits(v.bricks[2])]);
        h[18] = vol.density_scale.max(0.0);
        h[19..22].copy_from_slice(&[vol.albedo.x, vol.albedo.y, vol.albedo.z]);
        h[22] = vol.anisotropy;
        let ec = vol.emission_color * vol.emission_strength;
        h[23..26].copy_from_slice(&[ec.x, ec.y, ec.z]);
        h[26] = vol.blackbody_intensity;
        h[27] = bits(density_at);
        h[28] = bits(majorant_at);
        h[29] = bits(emits_at);
        h[30] = bits(emission_at);
        h[31..34].copy_from_slice(&[
            bits(emission_dims[0]),
            bits(emission_dims[1]),
            bits(emission_dims[2]),
        ]);
        h[34] = bits(temperature_at);
        h[35..38].copy_from_slice(&[
            bits(temperature_dims[0]),
            bits(temperature_dims[1]),
            bits(temperature_dims[2]),
        ]);
        h[38] = v.emits() as u32 as f32;
    }
    base
}

/// The five map slots, in the order the kernel indexes them.
fn material_maps(m: &RtMaterial) -> [Option<Arc<CpuTexture>>; 7] {
    [
        m.base_color_map.clone(),
        m.roughness_map.clone(),
        m.metallic_map.clone(),
        m.emissive_map.clone(),
        m.normal_map.clone(),
        m.diffuse_transmission_map.clone(),
        m.diffuse_transmission_color_map.clone(),
    ]
}

/// Where map slot `slot` starts in a material: the first five at 36, the
/// translucency maps (5, 6) at 123, nine floats each (the kernel's
/// `map_at`).
fn map_at(slot: usize) -> usize {
    if slot < 5 {
        36 + slot * 9
    } else {
        123 + (slot - 5) * 9
    }
}

fn write3(s: &mut [f32], at: usize, v: Vector3) {
    s[at] = v.x;
    s[at + 1] = v.y;
    s[at + 2] = v.z;
}

/// Hardware acceleration structures for a scene: a BLAS for the world-space
/// triangles and one for each instanced geometry, and the TLAS over them —
/// the world-space BLAS first (when there are any), then the scene's
/// instances in order, each instance's custom index its first triangle.
struct Accel {
    tlas: wgpu::Tlas,
    _blases: Vec<wgpu::Blas>,
    _vertices: wgpu::Buffer,
}

fn build_accel(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    scene: &RaytraceScene,
) -> Result<Accel, RaytraceError> {
    let positions: Vec<f32> = scene
        .tris
        .iter()
        .flat_map(|t| t.iter().flat_map(|p| [p.x, p.y, p.z]))
        .collect();
    let vertices = crate::gpu::create_buffer_init(
        &device,
        &wgpu::util::BufferInitDescriptor {
            label: Some("pathtrace BLAS vertices"),
            contents: bytemuck::cast_slice(if positions.is_empty() {
                &[0.0f32; 9][..]
            } else {
                &positions[..]
            }),
            usage: wgpu::BufferUsages::BLAS_INPUT,
        },
    );
    // (first triangle, count) of each BLAS: world space, then each geometry.
    let mut ranges: Vec<(u32, u32)> = Vec::new();
    if scene.flat_count > 0 {
        ranges.push((0, scene.flat_count));
    }
    let geometry_first = ranges.len();
    for b in &scene.blases {
        if b.count == 0 {
            return Err(RaytraceError::NoDevice(
                "an empty instanced geometry; ray queries need triangles".into(),
            ));
        }
        ranges.push((b.first, b.count));
    }
    let sizes: Vec<wgpu::BlasTriangleGeometrySizeDescriptor> = ranges
        .iter()
        .map(|&(_, count)| wgpu::BlasTriangleGeometrySizeDescriptor {
            vertex_format: wgpu::VertexFormat::Float32x3,
            vertex_count: count * 3,
            index_format: None,
            index_count: None,
            flags: wgpu::AccelerationStructureGeometryFlags::OPAQUE,
        })
        .collect();
    let blases: Vec<wgpu::Blas> = sizes
        .iter()
        .map(|size| {
            device.create_blas(
                &wgpu::CreateBlasDescriptor {
                    label: Some("pathtrace BLAS"),
                    flags: wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE,
                    update_mode: wgpu::AccelerationStructureUpdateMode::Build,
                },
                wgpu::BlasGeometrySizeDescriptors::Triangles {
                    descriptors: vec![size.clone()],
                },
            )
        })
        .collect();
    let instances = (scene.flat_count > 0) as usize + scene.instances.len();
    let mut tlas = device.create_tlas(&wgpu::CreateTlasDescriptor {
        label: Some("pathtrace TLAS"),
        max_instances: instances.max(1) as u32,
        flags: wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE,
        update_mode: wgpu::AccelerationStructureUpdateMode::Build,
    });
    let identity = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];
    let mut slot = 0usize;
    if scene.flat_count > 0 {
        tlas[0] = Some(wgpu::TlasInstance::new(&blases[0], identity, 0, 0xff));
        slot = 1;
    }
    for inst in &scene.instances {
        let b = geometry_first + inst.blas as usize;
        let e = &inst.world.elements;
        let rows = [
            e[0], e[4], e[8], e[12], e[1], e[5], e[9], e[13], e[2], e[6], e[10], e[14],
        ];
        let first = ranges[b].0;
        if first >= 1 << 24 {
            return Err(RaytraceError::NoDevice(
                "more triangles than a TLAS custom index can address".into(),
            ));
        }
        tlas[slot] = Some(wgpu::TlasInstance::new(&blases[b], rows, first, 0xff));
        slot += 1;
    }
    let entries: Vec<wgpu::BlasBuildEntry> = blases
        .iter()
        .zip(&sizes)
        .zip(&ranges)
        .map(|((blas, size), &(first, _))| wgpu::BlasBuildEntry {
            blas,
            geometry: wgpu::BlasGeometries::TriangleGeometries(vec![wgpu::BlasTriangleGeometry {
                size,
                vertex_buffer: &vertices,
                first_vertex: first * 3,
                vertex_stride: 12,
                index_buffer: None,
                first_index: None,
                transform_buffer: None,
                transform_buffer_offset: None,
            }]),
        })
        .collect();
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("pathtrace AS build"),
    });
    enc.build_acceleration_structures(entries.iter(), std::iter::once(&tlas));
    queue.submit([enc.finish()]);
    drop(entries);
    Ok(Accel {
        tlas,
        _blases: blases,
        _vertices: vertices,
    })
}

/// The kernel with its two traversals answered by ray queries against the
/// TLAS (binding 6) instead of its own BVH walk; everything else as it is.
fn ray_query_source(src: &str) -> String {
    let mut s = String::with_capacity(src.len() + 4096);
    s.push_str("enable wgpu_ray_query;\n");
    s.push_str(
        &src.replace("fn trace_closest(", "fn trace_closest_bvh(")
            .replace("fn trace_any(", "fn trace_any_bvh("),
    );
    s.push_str(RAY_QUERY_TRAVERSAL);
    s
}

const RAY_QUERY_TRAVERSAL: &str = r#"
// ---------------------------------------------------------------- ray queries
@group(0) @binding(6) var tlas: acceleration_structure;

// The TLAS's first instance is the world-space triangles when there are any.
fn rq_instance(index: u32) -> u32 {
    if (flat_count() > 0u) {
        if (index == 0u) {
            return NO_INSTANCE;
        }
        return index - 1u;
    }
    return index;
}

fn trace_closest(o: vec3<f32>, d: vec3<f32>, t_min: f32, t_max: f32) -> Hit {
    var best: Hit;
    best.hit = false;
    best.t = t_max;
    best.tri = 0u;
    best.u = 0.0;
    best.v = 0.0;
    best.inst = NO_INSTANCE;
    var rq: ray_query;
    rayQueryInitialize(&rq, tlas, RayDesc(RAY_FLAG_FORCE_OPAQUE, 0xffu, t_min, t_max, o, d));
    rayQueryProceed(&rq);
    let it = rayQueryGetCommittedIntersection(&rq);
    if (it.kind != RAY_QUERY_INTERSECTION_NONE) {
        best.hit = true;
        best.t = it.t;
        best.tri = it.instance_custom_data + it.primitive_index;
        best.u = it.barycentrics.x;
        best.v = it.barycentrics.y;
        best.inst = rq_instance(it.instance_index);
    }
    return best;
}

// Candidates a shadow ray looks at before it gives up and counts itself
// blocked: a guard against a driver that keeps offering them.
const RQ_MAX_CANDIDATES: u32 = 1024u;

// Anything between that blocks this shadow ray (`shadow_blocks` judges each
// candidate, as the BVH walk's leaves do).
fn trace_any(o: vec3<f32>, d: vec3<f32>, t_min: f32, t_max: f32) -> bool {
    var rq: ray_query;
    if ((shadow_query & 0x200u) == 0u) {
        // Every surface blocks (`shadow_blocks` would say yes to all): the
        // hardware's own opaque any-hit, stopping at the first.
        rayQueryInitialize(&rq, tlas, RayDesc(RAY_FLAG_FORCE_OPAQUE | RAY_FLAG_TERMINATE_ON_FIRST_HIT, 0xffu, t_min, t_max, o, d));
        rayQueryProceed(&rq);
        return rayQueryGetCommittedIntersection(&rq).kind != RAY_QUERY_INTERSECTION_NONE;
    }
    rayQueryInitialize(&rq, tlas, RayDesc(RAY_FLAG_FORCE_NO_OPAQUE, 0xffu, t_min, t_max, o, d));
    var seen = 0u;
    while (rayQueryProceed(&rq)) {
        seen = seen + 1u;
        let c = rayQueryGetCandidateIntersection(&rq);
        if (seen > RQ_MAX_CANDIDATES || shadow_blocks(c.instance_custom_data + c.primitive_index)) {
            rayQueryConfirmIntersection(&rq);
            rayQueryTerminate(&rq);
        }
    }
    return rayQueryGetCommittedIntersection(&rq).kind != RAY_QUERY_INTERSECTION_NONE;
}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_atlas_over_budget_shrinks_textures_instead_of_dropping_them() {
        // Twelve 512² textures into a 1024² atlas: three times what it holds.
        let textures: Vec<Arc<CpuTexture>> = (0..12)
            .map(|k| {
                Arc::new(
                    CpuTexture::from_linear_f32(
                        512,
                        512,
                        vec![k as f32 / 12.0; 512 * 512 * 4],
                        true,
                    )
                    .unwrap(),
                )
            })
            .collect();
        let mut unplanned = Atlas::new(1024, 1);
        let dropped = textures
            .iter()
            .filter(|t| unplanned.insert_shared(t).is_none())
            .count();
        assert!(dropped > 0, "without a plan some do not fit");
        let mut atlas = Atlas::new(1024, 1);
        let shrunk = atlas.plan(&textures, 0);
        assert!(shrunk > 0);
        for (k, t) in textures.iter().enumerate() {
            let rect = atlas
                .insert_shared(t)
                .unwrap_or_else(|| panic!("texture {k} dropped"));
            assert!(rect[2] >= 128.0, "texture {k} shrunk too far: {rect:?}");
        }
        // A shrunk texture keeps its colour: a box filter of a flat field.
        let rect = atlas.insert_shared(&textures[6]).unwrap();
        let (x, y) = (rect[0] as u32 + 3, rect[1] as u32 + 3);
        let v = crate::renderer::gpu_texture::f16_bits_to_f32(
            atlas.pages[0][((y * atlas.side + x) * 4) as usize],
        );
        assert!((v - 0.5).abs() < 1e-3, "{v}");
    }

    /// With room for more pages, textures that overflow one go onto the
    /// next at full size, each rectangle's page in its x.
    #[test]
    fn an_atlas_with_pages_keeps_textures_whole() {
        let textures: Vec<Arc<CpuTexture>> = (0..8)
            .map(|k| {
                Arc::new(
                    CpuTexture::from_linear_f32(
                        500,
                        500,
                        vec![k as f32 / 8.0; 500 * 500 * 4],
                        true,
                    )
                    .unwrap(),
                )
            })
            .collect();
        let mut atlas = Atlas::new(1024, 4);
        assert_eq!(
            atlas.plan(&textures, 0),
            0,
            "nothing needs shrinking across four pages"
        );
        for (k, t) in textures.iter().enumerate() {
            let rect = atlas.insert_shared(t).unwrap();
            assert_eq!((rect[2], rect[3]), (500.0, 500.0), "texture {k}");
            let page = (rect[0] as u32 / ATLAS_PAGE_STRIDE) as usize;
            let (x, y) = (rect[0] as u32 % ATLAS_PAGE_STRIDE + 7, rect[1] as u32 + 7);
            let v = crate::renderer::gpu_texture::f16_bits_to_f32(
                atlas.pages[page][((y * atlas.side + x) * 4) as usize],
            );
            assert!(
                (v - k as f32 / 8.0).abs() < 1e-3,
                "texture {k} on page {page}: {v}"
            );
        }
        assert!(atlas.pages.len() >= 2, "{} pages", atlas.pages.len());
    }
    use crate::cameras::PerspectiveCamera;
    use crate::core::{Mesh, Object3D};
    use crate::geometries::{BoxGeometry, PlaneGeometry, SphereGeometry};
    use crate::lights::{AmbientLight, DirectionalLight};
    use crate::materials::{Material, StandardMaterial};
    use crate::math::Color;
    use crate::raytrace::backend::CpuBackend;
    use crate::raytrace::camera::RtCamera;
    use crate::raytrace::film::Film;
    use crate::raytrace::scene::RaytraceScene;
    use crate::raytrace::settings::RaytraceSettings;
    use crate::scene::Scene;

    /// Machines without a usable adapter (CI containers, mostly) skip rather
    /// than fail — but a machine that *has* one must not silently skip, so the
    /// reason is printed.
    fn backend() -> Option<GpuBackend> {
        match GpuBackend::headless() {
            Ok(b) => Some(b),
            Err(e) => {
                eprintln!("skipping GPU test: {e}");
                None
            }
        }
    }

    fn camera() -> PerspectiveCamera {
        let mut c = PerspectiveCamera::new(50.0, 1.0, 0.1, 100.0);
        c.position = Vector3::new(2.5, 2.0, 4.0);
        c.target = Vector3::ZERO;
        c
    }

    fn lit_box_scene() -> Scene {
        let mut scene = Scene::new();
        scene.background = Color::new(0.05, 0.06, 0.09);
        scene.add(Object3D::mesh(Mesh::new(
            BoxGeometry::new(2.0, 2.0, 2.0),
            Material::Standard(StandardMaterial::new(Color::new(0.75, 0.35, 0.2))),
        )));
        let mut floor = Object3D::mesh(Mesh::new(
            PlaneGeometry::new(20.0, 20.0),
            Material::Standard(StandardMaterial::new(Color::new(0.6, 0.6, 0.6))),
        ));
        floor.position = Vector3::new(0.0, -1.0, 0.0);
        floor.rotate_x(-std::f32::consts::FRAC_PI_2);
        scene.add(floor);
        let mut sun = Object3D::light(DirectionalLight::new(Color::WHITE, 2.5));
        sun.position = Vector3::new(3.0, 6.0, 4.0);
        scene.add(sun);
        scene.add_light(AmbientLight::new(Color::new(0.4, 0.5, 0.7), 0.3));
        scene
    }

    fn mean_channel(hdr: &[f32], c: usize) -> f32 {
        let mut sum = 0.0f64;
        let mut n = 0usize;
        for px in hdr.as_chunks::<4>().0 {
            sum += px[c] as f64;
            n += 1;
        }
        (sum / n.max(1) as f64) as f32
    }

    #[test]
    fn the_kernel_compiles_and_runs() {
        let Some(mut gpu) = backend() else { return };
        let mut scene = Scene::new();
        scene.background = Color::new(0.25, 0.5, 0.75);
        let settings = RaytraceSettings::default()
            .with_samples(2)
            .with_denoise(false);
        let rt = RaytraceScene::build(&mut scene, &settings);
        let cam = RtCamera::new(&camera(), &settings);
        let mut film = Film::new(16, 16);
        gpu.render(&rt, &cam, &settings, &mut film, 0, 2).unwrap();
        let hdr = film.resolve_hdr();
        // An empty scene is the background, exactly.
        assert!((hdr[0] - 0.25).abs() < 2e-3, "{:?}", &hdr[..4]);
        assert!((hdr[1] - 0.5).abs() < 2e-3);
        assert!((hdr[2] - 0.75).abs() < 2e-3);
        assert!((hdr[3] - 1.0).abs() < 1e-4);
    }

    /// The furnace test again, this time on the device: a Lambertian of albedo
    /// `a` under uniform radiance `L` must render at `a·L`.
    #[test]
    fn gpu_furnace_test() {
        let Some(mut gpu) = backend() else { return };
        let mut scene = Scene::new();
        scene.background = Color::BLACK;
        scene.add(Object3D::mesh(Mesh::new(
            PlaneGeometry::new(50.0, 50.0),
            Material::Standard(StandardMaterial::new(Color::new(0.6, 0.6, 0.6))),
        )));
        scene.add_light(AmbientLight::new(Color::WHITE, 1.0));

        let settings = RaytraceSettings {
            samples_per_pixel: 256,
            max_bounces: 1,
            min_bounces: 1,
            clamp_indirect: 0.0,
            denoise: false,
            ..Default::default()
        };
        let rt = RaytraceScene::build(&mut scene, &settings);
        let mut cam = PerspectiveCamera::new(50.0, 1.0, 0.1, 100.0);
        cam.position = Vector3::new(0.0, 0.0, 4.0);
        cam.target = Vector3::ZERO;
        let rtc = RtCamera::new(&cam, &settings);
        let mut film = Film::new(16, 16);
        gpu.render(&rt, &rtc, &settings, &mut film, 0, 256).unwrap();
        let hdr = film.resolve_hdr();
        let i = (8 * 16 + 8) * 4;
        assert!((hdr[i] - 0.6).abs() < 0.03, "expected 0.6, got {}", hdr[i]);
    }

    /// The whole point of a second backend: it has to agree with the first.
    /// Compared as converged means over the frame, because the two use
    /// different random sequences and so produce different noise.
    #[test]
    fn gpu_and_cpu_agree_on_a_lit_scene() {
        let Some(mut gpu) = backend() else { return };
        let mut scene = lit_box_scene();
        let settings = RaytraceSettings {
            samples_per_pixel: 96,
            max_bounces: 4,
            min_bounces: 4,
            clamp_indirect: 0.0,
            denoise: false,
            ..Default::default()
        };
        let rt = RaytraceScene::build(&mut scene, &settings);
        let cam = RtCamera::new(&camera(), &settings);

        let mut gpu_film = Film::new(48, 48);
        gpu.render(&rt, &cam, &settings, &mut gpu_film, 0, 96)
            .unwrap();
        let mut cpu_film = Film::new(48, 48);
        CpuBackend::new()
            .render(&rt, &cam, &settings, &mut cpu_film, 0, 96)
            .unwrap();

        let g = gpu_film.resolve_hdr();
        let c = cpu_film.resolve_hdr();
        for channel in 0..3 {
            let gm = mean_channel(&g, channel);
            let cm = mean_channel(&c, channel);
            assert!(gm > 0.01, "channel {channel} rendered black on the GPU");
            assert!(
                (gm - cm).abs() < 0.06 * cm.max(0.05),
                "channel {channel}: gpu mean {gm}, cpu mean {cm}"
            );
        }

        // And the two must agree on the structure, not just the average: the
        // per-pixel difference has to be small where the image is smooth.
        let mut worst = 0.0f32;
        for (a, b) in g.as_chunks::<4>().0.iter().zip(c.as_chunks::<4>().0) {
            worst = worst.max((a[0] - b[0]).abs());
        }
        assert!(worst < 0.6, "worst per-pixel red difference {worst}");
    }

    #[test]
    fn gpu_handles_emissive_geometry_and_glass() {
        let Some(mut gpu) = backend() else { return };
        let mut scene = Scene::new();
        scene.background = Color::BLACK;
        let mut emitter = StandardMaterial::new(Color::BLACK);
        emitter.emissive = Color::WHITE;
        emitter.emissive_intensity = 12.0;
        let mut panel = Object3D::mesh(Mesh::new(
            PlaneGeometry::new(2.0, 2.0),
            Material::Standard(emitter),
        ));
        panel.position = Vector3::new(0.0, 0.0, 3.0);
        panel.rotate_y(std::f32::consts::PI);
        scene.add(panel);

        let mut glass = crate::materials::PhysicalMaterial::new(Color::WHITE);
        glass.transmission = 1.0;
        glass.roughness = 0.05;
        glass.ior = 1.5;
        scene.add(Object3D::mesh(Mesh::new(
            SphereGeometry::new(0.8, 24, 16),
            Material::Physical(glass),
        )));
        let mut wall = Object3D::mesh(Mesh::new(
            PlaneGeometry::new(20.0, 20.0),
            Material::Standard(StandardMaterial::new(Color::new(0.7, 0.7, 0.7))),
        ));
        wall.position = Vector3::new(0.0, 0.0, -3.0);
        scene.add(wall);

        let settings = RaytraceSettings {
            samples_per_pixel: 32,
            max_bounces: 6,
            denoise: false,
            ..Default::default()
        };
        let rt = RaytraceScene::build(&mut scene, &settings);
        assert!(!rt.emissive.is_empty());
        let mut cam = PerspectiveCamera::new(50.0, 1.0, 0.1, 100.0);
        cam.position = Vector3::new(0.0, 0.0, 6.0);
        cam.target = Vector3::ZERO;
        let rtc = RtCamera::new(&cam, &settings);
        let mut film = Film::new(32, 32);
        gpu.render(&rt, &rtc, &settings, &mut film, 0, 32).unwrap();
        let hdr = film.resolve_hdr();
        assert!(
            hdr.iter().all(|v| v.is_finite() && *v >= 0.0),
            "non-finite output"
        );
        assert!(mean_channel(&hdr, 0) > 0.005, "the emitter lit nothing");
    }

    /// Batching must not change the result, and the film has to survive being
    /// added to across calls.
    #[test]
    fn gpu_accumulation_is_additive() {
        let Some(mut gpu) = backend() else { return };
        let mut scene = lit_box_scene();
        let settings = RaytraceSettings {
            samples_per_pixel: 32,
            max_bounces: 3,
            denoise: false,
            ..Default::default()
        };
        let rt = RaytraceScene::build(&mut scene, &settings);
        let cam = RtCamera::new(&camera(), &settings);

        let mut one = Film::new(24, 24);
        gpu.render(&rt, &cam, &settings, &mut one, 0, 32).unwrap();

        let mut split = Film::new(24, 24);
        gpu.render(&rt, &cam, &settings, &mut split, 0, 12).unwrap();
        gpu.render(&rt, &cam, &settings, &mut split, 12, 20)
            .unwrap();
        assert_eq!(split.samples(), 32);

        let a = one.resolve_hdr();
        let b = split.resolve_hdr();
        for (i, (x, y)) in a.iter().zip(b.iter()).enumerate() {
            assert!(
                (x - y).abs() < 1e-4,
                "channel {i}: {x} vs {y} — batching changed the sample sequence"
            );
        }
    }

    /// The kernel must handle the glass interface the same way the CPU does —
    /// the relative index flips on the way out, and getting that wrong costs a
    /// factor of eta^4.
    #[test]
    fn gpu_clear_glass_passes_light_through() {
        let Some(mut gpu) = backend() else { return };
        let build = |with_ball: bool| {
            let mut scene = Scene::new();
            scene.background = Color::BLACK;
            let mut em = StandardMaterial::new(Color::BLACK);
            em.emissive = Color::WHITE;
            em.emissive_intensity = 4.0;
            let mut wall = Object3D::mesh(Mesh::new(
                PlaneGeometry::new(20.0, 20.0),
                Material::Standard(em),
            ));
            wall.position = Vector3::new(0.0, 0.0, -4.0);
            scene.add(wall);
            if with_ball {
                let mut glass = crate::materials::PhysicalMaterial::new(Color::WHITE);
                glass.transmission = 1.0;
                glass.roughness = 0.0;
                glass.ior = 1.52;
                scene.add(Object3D::mesh(Mesh::new(
                    SphereGeometry::new(1.0, 48, 32),
                    Material::Physical(glass),
                )));
            }
            scene
        };
        let settings = RaytraceSettings {
            samples_per_pixel: 64,
            max_bounces: 12,
            min_bounces: 8,
            clamp_indirect: 0.0,
            denoise: false,
            ..Default::default()
        };
        let mut cam = PerspectiveCamera::new(50.0, 1.0, 0.1, 100.0);
        cam.position = Vector3::new(0.0, 0.0, 5.0);
        cam.target = Vector3::ZERO;

        let mut centre = |with_ball: bool| {
            let mut scene = build(with_ball);
            let rt = RaytraceScene::build(&mut scene, &settings);
            let rtc = RtCamera::new(&cam, &settings);
            let mut film = Film::new(32, 32);
            gpu.render(&rt, &rtc, &settings, &mut film, 0, 64).unwrap();
            film.resolve_hdr()[(16 * 32 + 16) * 4]
        };
        let clear = centre(false);
        let through_glass = centre(true);
        assert!(
            (clear - 4.0).abs() < 0.02,
            "backdrop should read 4.0, got {clear}"
        );
        assert!(
            through_glass > 0.85 * clear,
            "glass passed only {through_glass} of {clear}"
        );
    }

    #[test]
    fn a_transparent_background_reaches_the_film() {
        let Some(mut gpu) = backend() else { return };
        let mut scene = Scene::new();
        let settings = RaytraceSettings::default()
            .with_samples(4)
            .with_denoise(false)
            .with_background(BackgroundMode::Transparent);
        let rt = RaytraceScene::build(&mut scene, &settings);
        let cam = RtCamera::new(&camera(), &settings);
        let mut film = Film::new(8, 8);
        gpu.render(&rt, &cam, &settings, &mut film, 0, 4).unwrap();
        assert_eq!(film.resolve_hdr()[3], 0.0);
    }

    /// A checkerboard albedo map, which only reaches the kernel through the
    /// texture atlas — sub-rectangle addressing, per-axis wrapping and manual
    /// bilinear filtering all at once.
    #[test]
    fn gpu_matches_cpu_on_a_textured_surface() {
        let Some(mut gpu) = backend() else { return };
        let build = || {
            let mut scene = Scene::new();
            scene.background = Color::BLACK;
            let n = 8u32;
            let mut px = vec![0u8; (n * n * 4) as usize];
            for y in 0..n {
                for x in 0..n {
                    let on = (x + y) % 2 == 0;
                    let i = ((y * n + x) * 4) as usize;
                    px[i] = if on { 230 } else { 30 };
                    px[i + 1] = if on { 60 } else { 200 };
                    px[i + 2] = 90;
                    px[i + 3] = 255;
                }
            }
            let mut tex = crate::textures::Texture::new(
                n,
                n,
                crate::textures::TextureFormat::Rgba8UnormSrgb,
                px,
            );
            tex.wrap_s = crate::textures::TextureWrap::Repeat;
            tex.wrap_t = crate::textures::TextureWrap::Repeat;
            tex.mag_filter = crate::textures::TextureFilter::Linear;
            tex.repeat = crate::math::Vector2::new(3.0, 3.0);
            tex.flip_y = false;
            let mut m = StandardMaterial::new(Color::WHITE);
            m.map = Some(std::sync::Arc::new(tex));
            m.roughness = 0.8;
            scene.add(Object3D::mesh(Mesh::new(
                PlaneGeometry::new(6.0, 6.0),
                Material::Standard(m),
            )));
            scene.add_light(AmbientLight::new(Color::WHITE, 1.0));
            scene
        };
        let settings = RaytraceSettings {
            samples_per_pixel: 64,
            max_bounces: 2,
            denoise: false,
            ..Default::default()
        };
        let mut cam = PerspectiveCamera::new(50.0, 1.0, 0.1, 100.0);
        cam.position = Vector3::new(0.0, 0.0, 5.0);
        cam.target = Vector3::ZERO;

        let mut scene = build();
        let rt = RaytraceScene::build(&mut scene, &settings);
        assert!(
            rt.shadows_all_opaque,
            "an opaque map must keep the fast path"
        );
        let rtc = RtCamera::new(&cam, &settings);

        let mut g = Film::new(48, 48);
        gpu.render(&rt, &rtc, &settings, &mut g, 0, 64).unwrap();
        let mut c = Film::new(48, 48);
        CpuBackend::new()
            .render(&rt, &rtc, &settings, &mut c, 0, 64)
            .unwrap();

        let (gh, ch) = (g.resolve_hdr(), c.resolve_hdr());
        for channel in 0..3 {
            let (gm, cm) = (mean_channel(&gh, channel), mean_channel(&ch, channel));
            assert!(gm > 0.01, "channel {channel} came out black on the GPU");
            assert!(
                (gm - cm).abs() < 0.03 * cm.max(0.05),
                "channel {channel}: gpu {gm}, cpu {cm} — the atlas is not sampling like the CPU"
            );
        }
        // The checker has to survive: a constant image would mean the atlas
        // returned one texel, or white.
        let reds: Vec<f32> = gh.as_chunks::<4>().0.iter().map(|p| p[0]).collect();
        let spread = reds.iter().cloned().fold(0.0f32, f32::max)
            - reds.iter().cloned().fold(f32::MAX, f32::min);
        assert!(
            spread > 0.15,
            "the texture flattened to a constant ({spread})"
        );
    }

    /// An environment map, which reaches the kernel through the same atlas plus
    /// the cube direction mapping. The failure this guards is loud: an
    /// environment that does not pack used to sample as full white.
    #[test]
    fn gpu_matches_cpu_with_an_environment_map() {
        let Some(mut gpu) = backend() else { return };
        let size = 8u32;
        let mut faces: [Vec<u8>; 6] = Default::default();
        // A distinct constant per face, so a mis-mapped direction shows up as a
        // wrong colour rather than as noise.
        let tints: [[u8; 3]; 6] = [
            [220, 40, 40],
            [40, 220, 40],
            [40, 40, 220],
            [220, 220, 40],
            [220, 40, 220],
            [40, 220, 220],
        ];
        for (f, tint) in faces.iter_mut().zip(tints) {
            let mut px = vec![255u8; (size * size * 4) as usize];
            for p in px.as_chunks_mut::<4>().0 {
                p[0] = tint[0];
                p[1] = tint[1];
                p[2] = tint[2];
            }
            *f = px;
        }
        let cube = std::sync::Arc::new(crate::textures::CubeTexture::new(
            size,
            crate::textures::TextureFormat::Rgba8Unorm,
            faces,
        ));

        let mut scene = Scene::new();
        scene.background = Color::BLACK;
        scene.environment = Some(cube);
        scene.add(Object3D::mesh(Mesh::new(
            SphereGeometry::new(1.2, 32, 24),
            Material::Standard(StandardMaterial::new(Color::new(0.8, 0.8, 0.8))),
        )));

        let settings = RaytraceSettings {
            samples_per_pixel: 96,
            max_bounces: 2,
            denoise: false,
            background: BackgroundMode::Environment,
            ..Default::default()
        };
        let rt = RaytraceScene::build(&mut scene, &settings);
        assert!(rt.world.has_environment(), "the cube should have decoded");
        let mut cam = PerspectiveCamera::new(50.0, 1.0, 0.1, 100.0);
        cam.position = Vector3::new(0.0, 0.0, 4.0);
        cam.target = Vector3::ZERO;
        let rtc = RtCamera::new(&cam, &settings);

        let mut g = Film::new(40, 40);
        gpu.render(&rt, &rtc, &settings, &mut g, 0, 192).unwrap();
        let mut c = Film::new(40, 40);
        CpuBackend::new()
            .render(&rt, &rtc, &settings, &mut c, 0, 96)
            .unwrap();

        let (gh, ch) = (g.resolve_hdr(), c.resolve_hdr());
        for channel in 0..3 {
            let (gm, cm) = (mean_channel(&gh, channel), mean_channel(&ch, channel));
            assert!(
                (gm - cm).abs() < 0.04 * cm.max(0.05),
                "channel {channel}: gpu {gm}, cpu {cm} — cube mapping disagrees"
            );
            // White would be the symptom of an environment that failed to pack.
            assert!(
                gm < 0.95,
                "channel {channel} reads {gm}: suspiciously white"
            );
        }
    }

    /// The kernel has to importance-sample the environment the same way the CPU
    /// does. A sun this small is found about once in eight hundred cosine-
    /// weighted samples, so a kernel that skipped the distribution would come
    /// back visibly darker at this budget and the means would not match.
    #[test]
    fn gpu_importance_samples_the_environment() {
        let Some(mut gpu) = backend() else { return };
        use crate::raytrace::backend::sun::{sun_scene, sun_settings};

        let mut cam = PerspectiveCamera::new(50.0, 1.0, 0.1, 100.0);
        cam.position = Vector3::new(0.0, 0.0, 5.0);
        cam.target = Vector3::ZERO;

        let settings = sun_settings(64);
        let mut scene = sun_scene();
        let rt = RaytraceScene::build(&mut scene, &settings);
        assert!(rt.world.env_distribution().is_some());
        let rtc = RtCamera::new(&cam, &settings);

        let mut g = Film::new(24, 24);
        gpu.render(&rt, &rtc, &settings, &mut g, 0, 64).unwrap();
        let mut c = Film::new(24, 24);
        CpuBackend::new()
            .render(&rt, &rtc, &settings, &mut c, 0, 64)
            .unwrap();

        let (gm, cm) = (
            mean_channel(&g.resolve_hdr(), 0),
            mean_channel(&c.resolve_hdr(), 0),
        );
        assert!(cm > 0.02, "the reference is not lit ({cm})");
        assert!(
            (gm - cm).abs() < 0.08 * cm,
            "gpu {gm} vs cpu {cm} — the kernel is not sampling the sun"
        );
    }

    /// The kernel's stopping rule has to be the CPU's stopping rule, or the two
    /// backends spend different budgets and diverge as they converge.
    #[test]
    fn gpu_adaptive_sampling_matches_the_cpu() {
        let Some(mut gpu) = backend() else { return };
        let mut scene = lit_box_scene();
        let settings = RaytraceSettings {
            samples_per_pixel: 128,
            max_bounces: 3,
            adaptive_threshold: 0.02,
            adaptive_min_samples: 16,
            denoise: false,
            ..Default::default()
        };
        let rt = RaytraceScene::build(&mut scene, &settings);
        let cam = RtCamera::new(&camera(), &settings);

        let mut g = Film::new(32, 32);
        gpu.render(&rt, &cam, &settings, &mut g, 0, 128).unwrap();
        let mut c = Film::new(32, 32);
        CpuBackend::new()
            .render(&rt, &cam, &settings, &mut c, 0, 128)
            .unwrap();

        let (g_lo, g_hi) = g.sample_range();
        let (c_lo, c_hi) = c.sample_range();
        assert!(g_lo < 128, "the kernel stopped nothing ({g_lo}..{g_hi})");
        assert!(c_lo < 128, "the CPU stopped nothing ({c_lo}..{c_hi})");

        let total = |f: &Film| {
            f.resolve_sample_counts()
                .iter()
                .map(|&n| n as f64)
                .sum::<f64>()
        };
        let (gt, ct) = (total(&g), total(&c));
        assert!(
            (gt - ct).abs() < 0.2 * ct,
            "budgets diverged: gpu {gt}, cpu {ct}"
        );

        let gm = mean_channel(&g.resolve_hdr(), 0);
        let cm = mean_channel(&c.resolve_hdr(), 0);
        assert!(
            (gm - cm).abs() < 0.05 * cm.max(0.02),
            "gpu {gm} vs cpu {cm}"
        );
    }

    /// Sample redistribution within an 8×8 workgroup must converge at least
    /// as many pixels as uniform adaptive sampling on the same mixed scene.
    #[test]
    fn gpu_sample_redistribution_improves_convergence() {
        let Some(mut gpu) = backend() else { return };
        let build = || {
            let mut scene = Scene::new();
            scene.background = Color::new(0.05, 0.05, 0.06);
            scene.add(Object3D::mesh(crate::core::Mesh::new(
                PlaneGeometry::new(20.0, 20.0),
                Material::Standard(StandardMaterial::new(Color::new(0.75, 0.75, 0.75))),
            )));
            scene.add(Object3D::mesh(crate::core::Mesh::new(
                BoxGeometry::new(0.4, 0.4, 0.4),
                Material::Standard(StandardMaterial::new(Color::new(0.9, 0.1, 0.1))),
            )));
            scene.add_light(AmbientLight::new(Color::WHITE, 0.4));
            scene
        };
        let mut render = |redistribute: bool| {
            let settings = RaytraceSettings {
                samples_per_pixel: 64,
                max_bounces: 3,
                adaptive_threshold: 0.05,
                adaptive_min_samples: 4,
                sample_redistribution: redistribute,
                denoise: false,
                ..Default::default()
            };
            let mut scene = build();
            let rt = RaytraceScene::build(&mut scene, &settings);
            let cam = RtCamera::new(&camera(), &settings);
            let mut film = Film::new(32, 32);
            gpu.render(&rt, &cam, &settings, &mut film, 0, 64).unwrap();
            let converged = film
                .pixels()
                .iter()
                .filter(|p| {
                    p.is_converged_with_floor(
                        settings.adaptive_threshold,
                        settings.adaptive_min_samples,
                        settings.zero_variance_floor(),
                    )
                })
                .count();
            converged as f32 / film.pixels().len() as f32
        };
        let (conv_off, conv_on) = (render(false), render(true));
        assert!(
            conv_on >= conv_off,
            "gpu redistribution: {conv_on} vs {conv_off} converged fraction"
        );
    }

    /// Welford M₂ on the GPU must track the CPU or adaptive budgets diverge.
    #[test]
    fn gpu_welford_variance_tracks_the_cpu() {
        let Some(mut gpu) = backend() else { return };
        let mut scene = lit_box_scene();
        let settings = RaytraceSettings {
            samples_per_pixel: 64,
            max_bounces: 3,
            adaptive_threshold: 0.02,
            adaptive_min_samples: 8,
            denoise: false,
            ..Default::default()
        };
        let rt = RaytraceScene::build(&mut scene, &settings);
        let cam = RtCamera::new(&camera(), &settings);

        let mut g = Film::new(24, 24);
        gpu.render(&rt, &cam, &settings, &mut g, 0, 64).unwrap();
        let mut c = Film::new(24, 24);
        CpuBackend::new()
            .render(&rt, &cam, &settings, &mut c, 0, 64)
            .unwrap();

        let gv: f64 = g
            .resolve_variance()
            .iter()
            .filter(|v| v.is_finite())
            .map(|v| *v as f64)
            .sum();
        let cv: f64 = c
            .resolve_variance()
            .iter()
            .filter(|v| v.is_finite())
            .map(|v| *v as f64)
            .sum();
        assert!(gv > 0.0 && cv > 0.0);
        assert!(
            (gv - cv).abs() < 0.35 * cv.max(gv),
            "variance totals diverged: gpu {gv}, cpu {cv}"
        );
    }

    /// Both backends have to map a direction to the same cube texel, on every
    /// face.
    ///
    /// Rendered with nothing in the scene and the environment as the
    /// background, so a camera ray goes straight to the sky and back: no
    /// scattering, no light sampling, almost no noise, and the comparison is
    /// per pixel rather than per tile. Six camera directions cover all six
    /// faces — an object in the scene only ever exposes the two or three faces
    /// it happens to face, which is how a mis-mapped face survives an
    /// end-to-end test.
    #[test]
    fn gpu_and_cpu_map_the_cube_the_same_way() {
        let Some(mut gpu) = backend() else { return };
        // A sky that encodes the *direction* at each texel, as `0.5 + 0.5 * d`.
        //
        // Not longitude and latitude: those are discontinuous — longitude at
        // the ±pi seam, which is exactly where a frame pointed at -X sits, and
        // both of them at the poles, which is where the ±Y frames sit. A
        // discontinuity there makes a sub-pixel difference in jitter read as a
        // large difference in value, and the test fails on its own encoding
        // rather than on anything the renderer did. The direction itself is
        // smooth over the whole sphere and still identifies every texel.
        let (w, h) = (256u32, 128u32);
        let mut src = vec![0.0f32; (w * h * 4) as usize];
        for y in 0..h {
            let theta = (y as f32 + 0.5) / h as f32 * std::f32::consts::PI;
            for x in 0..w {
                let phi = ((x as f32 + 0.5) / w as f32 - 0.5) * 2.0 * std::f32::consts::PI;
                let d = Vector3::new(
                    theta.sin() * phi.cos(),
                    theta.cos(),
                    theta.sin() * phi.sin(),
                );
                let i = ((y * w + x) * 4) as usize;
                src[i] = 0.5 + 0.5 * d.x;
                src[i + 1] = 0.5 + 0.5 * d.y;
                src[i + 2] = 0.5 + 0.5 * d.z;
                src[i + 3] = 1.0;
            }
        }
        let cube = crate::extras::PmremGenerator::from_equirect_f32(&src, w, h, 128);
        let mut scene = Scene::new();
        scene.environment = Some(std::sync::Arc::new(cube));

        let settings = RaytraceSettings {
            samples_per_pixel: 4,
            max_bounces: 0,
            background: BackgroundMode::Environment,
            adaptive_threshold: 0.0,
            denoise: false,
            ..Default::default()
        };
        let rt = RaytraceScene::build(&mut scene, &settings);

        for (i, target) in [
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(-1.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(0.0, -1.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(0.0, 0.0, -1.0),
        ]
        .into_iter()
        .enumerate()
        {
            let mut cam = PerspectiveCamera::new(60.0, 1.0, 0.1, 100.0);
            cam.position = Vector3::ZERO;
            cam.target = target;
            // Looking straight up or down, the default up-vector is degenerate.
            cam.up = if target.y.abs() > 0.9 {
                Vector3::new(0.0, 0.0, 1.0)
            } else {
                Vector3::new(0.0, 1.0, 0.0)
            };
            let rtc = RtCamera::new(&cam, &settings);

            let mut g = Film::new(24, 24);
            gpu.render(&rt, &rtc, &settings, &mut g, 0, 4).unwrap();
            let mut c = Film::new(24, 24);
            CpuBackend::new()
                .render(&rt, &rtc, &settings, &mut c, 0, 4)
                .unwrap();

            let (gh, ch) = (g.resolve_hdr(), c.resolve_hdr());
            let mut worst = 0.0f32;
            for (a, b) in gh.as_chunks::<4>().0.iter().zip(ch.as_chunks::<4>().0) {
                for k in 0..3 {
                    worst = worst.max((a[k] - b[k]).abs());
                }
            }
            assert!(
                worst < 0.03,
                "looking at {target:?} (face {i}): worst channel difference {worst} \
                 — the two backends disagree about where the sky is"
            );
        }
    }

    /// An HDR environment with a *directional* feature in it, so a within-face
    /// rotation cannot hide.
    ///
    /// The per-face-constant test above cannot see an orientation error at all:
    /// rotating a constant face leaves it constant. This one encodes longitude
    /// and latitude into the sky and puts a bright sun in it, so the kernel and
    /// the CPU have to agree on *where* the sky is, not just which face it is
    /// on — and on its dynamic range, which only survives if both read the HDR
    /// faces rather than the tone-mapped display copy.
    #[test]
    fn gpu_matches_cpu_on_an_hdr_environment() {
        let Some(mut gpu) = backend() else { return };
        let (w, h) = (256u32, 128u32);
        let sun = Vector3::new(0.55, 0.62, 0.56).normalize();
        let mut src = vec![0.0f32; (w * h * 4) as usize];
        for y in 0..h {
            let v = (y as f32 + 0.5) / h as f32;
            let theta = v * std::f32::consts::PI;
            for x in 0..w {
                let u = (x as f32 + 0.5) / w as f32;
                let phi = (u - 0.5) * 2.0 * std::f32::consts::PI;
                let d = Vector3::new(
                    theta.sin() * phi.cos(),
                    theta.cos(),
                    theta.sin() * phi.sin(),
                );
                let i = ((y * w + x) * 4) as usize;
                let c = if d.dot(sun) > 0.06f32.cos() {
                    [400.0, 380.0, 350.0]
                } else {
                    // A gradient, so the two backends must agree on direction.
                    [0.2 + 0.6 * u, 0.25 + 0.5 * v, 0.6]
                };
                src[i] = c[0];
                src[i + 1] = c[1];
                src[i + 2] = c[2];
                src[i + 3] = 1.0;
            }
        }
        let cube = crate::extras::PmremGenerator::from_equirect_f32(&src, w, h, 64);

        let mut scene = Scene::new();
        scene.environment = Some(std::sync::Arc::new(cube));
        // A near-mirror, not a diffuse ball. A diffuse surface *integrates* the
        // sky over its whole hemisphere, which washes a rearranged face out of
        // the result — the test would then pass with the cube mapping wrong. A
        // sharp metal images the sky instead, so where it is matters. Roughness
        // is 0.08 rather than 0 so the lobe stays non-delta and next-event
        // estimation still runs.
        let mut m = StandardMaterial::new(Color::new(0.95, 0.95, 0.95));
        m.roughness = 0.08;
        m.metalness = 1.0;
        scene.add(Object3D::mesh(Mesh::new(
            SphereGeometry::new(1.2, 48, 32),
            Material::Standard(m),
        )));

        let settings = RaytraceSettings {
            samples_per_pixel: 192,
            max_bounces: 2,
            clamp_indirect: 0.0,
            background: BackgroundMode::Environment,
            // Adaptive stopping would give the two backends different budgets
            // per pixel, which is a second source of difference on top of the
            // one being measured.
            adaptive_threshold: 0.0,
            denoise: false,
            ..Default::default()
        };
        let rt = RaytraceScene::build(&mut scene, &settings);
        assert!(rt.world.env_distribution().is_some());
        // The HDR faces have to have survived the trip.
        let peak = rt.world.lighting_radiance(sun);
        assert!(
            peak.x > 300.0,
            "the sun read back at {} — clamped somewhere",
            peak.x
        );

        // Two viewpoints, because one only shows part of the cube: the
        // background is whatever face the camera looks at and the reflection is
        // whatever the sphere faces. A single angle leaves two faces untested,
        // and a mapping error on those would go unseen.
        for (i, eye) in [Vector3::new(0.0, 0.0, 4.5), Vector3::new(4.5, 0.6, 0.0)]
            .into_iter()
            .enumerate()
        {
            let mut cam = PerspectiveCamera::new(70.0, 1.0, 0.1, 100.0);
            cam.position = eye;
            cam.target = Vector3::ZERO;
            let rtc = RtCamera::new(&cam, &settings);

            let mut g = Film::new(40, 40);
            gpu.render(&rt, &rtc, &settings, &mut g, 0, 192).unwrap();
            let mut c = Film::new(40, 40);
            CpuBackend::new()
                .render(&rt, &rtc, &settings, &mut c, 0, 192)
                .unwrap();

            let (gh, ch) = (g.resolve_hdr(), c.resolve_hdr());
            for channel in 0..3 {
                let (gm, cm) = (mean_channel(&gh, channel), mean_channel(&ch, channel));
                assert!(cm > 0.05, "view {i} channel {channel} is not lit ({cm})");
                assert!(
                    (gm - cm).abs() < 0.05 * cm,
                    "view {i} channel {channel}: gpu {gm}, cpu {cm} — the two disagree about the sky"
                );
            }

            // Spatially, not just on average: a rotated face moves the sky
            // around without changing its total much. Compared as 4x4 tile
            // means over all three channels — red encodes longitude and green
            // latitude, so one channel alone leaves an axis untested — because
            // a per-pixel comparison at this sample count is dominated by the
            // two backends' different random sequences where the sun reflects.
            let tile_means = |v: &[f32], channel: usize| {
                let mut tiles = [[0.0f64; 4]; 4];
                let mut counts = [[0u32; 4]; 4];
                for (p, px) in v.as_chunks::<4>().0.iter().enumerate() {
                    let (x, y) = (p % 40, p / 40);
                    let (tx, ty) = (x * 4 / 40, y * 4 / 40);
                    tiles[ty][tx] += px[channel] as f64;
                    counts[ty][tx] += 1;
                }
                let mut out = [[0.0f64; 4]; 4];
                for y in 0..4 {
                    for x in 0..4 {
                        out[y][x] = tiles[y][x] / counts[y][x].max(1) as f64;
                    }
                }
                out
            };
            for channel in 0..3 {
                let (gt, ct) = (tile_means(&gh, channel), tile_means(&ch, channel));
                for y in 0..4 {
                    for x in 0..4 {
                        assert!(
                            // Loose enough for the Monte-Carlo difference
                            // between two different random sequences where a
                            // 400:1 sun reflects; a mis-mapped face moves a
                            // tile by a third, which is well clear of it.
                            (gt[y][x] - ct[y][x]).abs() < 0.18 * ct[y][x].max(0.05),
                            "view {i} channel {channel}, tile ({x},{y}): gpu {:.4} vs cpu {:.4} \
                             — the sky is in different places",
                            gt[y][x],
                            ct[y][x]
                        );
                    }
                }
            }
        }
    }

    /// The kernel's sampler has to be stratified too, or the GPU quietly needs
    /// several times the samples the CPU does for the same image.
    #[test]
    fn gpu_converges_as_fast_as_the_cpu_at_low_sample_counts() {
        let Some(mut gpu) = backend() else { return };
        use crate::raytrace::backend::sun::{
            area_light_camera, area_light_scene, area_light_settings,
        };

        let reference = {
            let settings = area_light_settings(1024);
            let mut scene = area_light_scene();
            let rt = RaytraceScene::build(&mut scene, &settings);
            let rtc = RtCamera::new(&area_light_camera(), &settings);
            let mut film = Film::new(24, 24);
            CpuBackend::new()
                .render(&rt, &rtc, &settings, &mut film, 0, 1024)
                .unwrap();
            film.resolve_hdr()
        };

        let settings = area_light_settings(16);
        let mut scene = area_light_scene();
        let rt = RaytraceScene::build(&mut scene, &settings);
        let rtc = RtCamera::new(&area_light_camera(), &settings);
        let mut film = Film::new(24, 24);
        gpu.render(&rt, &rtc, &settings, &mut film, 0, 16).unwrap();
        let quick = film.resolve_hdr();

        let mut sse = 0.0f64;
        let mut mean = 0.0f64;
        let mut n = 0usize;
        for (a, b) in quick
            .as_chunks::<4>()
            .0
            .iter()
            .zip(reference.as_chunks::<4>().0)
        {
            for k in 0..3 {
                let d = (a[k] - b[k]) as f64;
                sse += d * d;
                mean += b[k] as f64;
                n += 1;
            }
        }
        let rms = (sse / n as f64).sqrt();
        let mean = mean / n as f64;
        assert!(mean > 0.05, "the scene is not lit ({mean})");
        assert!(
            rms < 0.048 * mean,
            "16 GPU samples are {:.1}% off converged — the kernel's sampler is not stratified",
            100.0 * rms / mean
        );
    }

    /// The guide passes are computed in both backends and consumed by the
    /// denoiser, so they have to agree. They are also the channels a caller
    /// would hand to an external denoiser, which makes a silent divergence
    /// between the two especially unhelpful.
    #[test]
    fn gpu_and_cpu_agree_on_the_denoiser_guides() {
        let Some(mut gpu) = backend() else { return };
        let mut scene = lit_box_scene();
        // A mirror, so the guides have to follow a specular bounce rather than
        // stopping at the first hit — the case the two could disagree on.
        let mut mirror = StandardMaterial::new(Color::new(0.9, 0.9, 0.95));
        mirror.roughness = 0.03;
        mirror.metalness = 1.0;
        let mut ball = Object3D::mesh(Mesh::new(
            SphereGeometry::new(0.9, 32, 24),
            Material::Standard(mirror),
        ));
        ball.position = Vector3::new(0.0, 0.9, 1.5);
        scene.add(ball);

        let settings = RaytraceSettings {
            samples_per_pixel: 64,
            max_bounces: 3,
            adaptive_threshold: 0.0,
            denoise: false,
            ..Default::default()
        };
        let rt = RaytraceScene::build(&mut scene, &settings);
        let cam = RtCamera::new(&camera(), &settings);

        let mut g = Film::new(32, 32);
        gpu.render(&rt, &cam, &settings, &mut g, 0, 64).unwrap();
        let mut c = Film::new(32, 32);
        CpuBackend::new()
            .render(&rt, &cam, &settings, &mut c, 0, 64)
            .unwrap();

        let (ga, ca) = (g.resolve_albedo(), c.resolve_albedo());
        let mean =
            |v: &[[f32; 3]]| v.iter().map(|p| p[0] as f64).sum::<f64>() / v.len().max(1) as f64;
        let (gm, cm) = (mean(&ga), mean(&ca));
        assert!(cm > 0.02, "the albedo guide is empty ({cm})");
        assert!(
            (gm - cm).abs() < 0.06 * cm,
            "albedo guide: gpu {gm:.4} vs cpu {cm:.4}"
        );

        // Normals are unit vectors, so their mean length says whether the two
        // backends agree about direction and not merely about magnitude.
        let (gn, cn) = (g.resolve_normal(), c.resolve_normal());
        let mut worst = 0.0f32;
        for (a, b) in gn.iter().zip(cn.iter()) {
            let dot = a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
            // Both zero is agreement; otherwise they must point the same way.
            let len_a = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
            let len_b = (b[0] * b[0] + b[1] * b[1] + b[2] * b[2]).sqrt();
            if len_a > 0.1 && len_b > 0.1 {
                worst = worst.max(1.0 - dot);
            }
        }
        assert!(worst < 0.25, "normal guides diverge by {worst} (1 - cos)");
    }

    #[test]
    fn the_renderer_drives_the_gpu_backend() {
        let Some(gpu) = backend() else { return };
        let mut scene = lit_box_scene();
        let cam = camera();
        let mut r = super::super::RaytraceRenderer::with_backend(32, 32, Box::new(gpu));
        r.set_settings(
            RaytraceSettings::default()
                .with_samples(8)
                .with_denoise(false),
        );
        assert_eq!(r.backend_name(), "gpu");
        let rgba = r.render_to_rgba(&mut scene, &cam);
        assert_eq!(rgba.len(), 32 * 32 * 4);
        assert!(
            rgba.as_chunks::<4>().0.iter().any(|p| p[0] > 8),
            "image is black"
        );
    }

    /// Reproducibility on the GPU: batching must not change which random
    /// sequence each pixel sees, or a progressive render flickers.
    #[test]
    fn gpu_batching_does_not_change_the_result() {
        let Some(mut one_gpu) = backend() else { return };
        let Some(mut split_gpu) = backend() else {
            return;
        };
        let mut scene = lit_box_scene();
        let settings = RaytraceSettings {
            samples_per_pixel: 8,
            max_bounces: 3,
            denoise: false,
            adaptive_threshold: 0.0,
            ..Default::default()
        };
        let cam = camera();
        let rt = super::super::RaytraceScene::build(&mut scene, &settings);
        let rtc = super::super::RtCamera::new(&cam, &settings);

        let mut one = super::super::Film::new(12, 12);
        one_gpu
            .render(&rt, &rtc, &settings, &mut one, 0, 8)
            .unwrap();

        let mut split = super::super::Film::new(12, 12);
        split_gpu = split_gpu.with_samples_per_dispatch(3);
        split_gpu
            .render(&rt, &rtc, &settings, &mut split, 0, 3)
            .unwrap();
        split_gpu
            .render(&rt, &rtc, &settings, &mut split, 3, 5)
            .unwrap();

        let a = one.resolve_hdr();
        let b = split.resolve_hdr();
        for (i, (x, y)) in a.iter().zip(b.iter()).enumerate() {
            assert!((x - y).abs() < 1e-5, "pixel value {i}: {x} vs {y}");
        }
    }

    #[test]
    fn gpu_render_rect_only_updates_the_requested_region() {
        let Some(mut gpu) = backend() else { return };
        let mut scene = Scene::new();
        scene.background = Color::new(0.2, 0.3, 0.4);
        let settings = RaytraceSettings {
            samples_per_pixel: 4,
            adaptive_threshold: 0.0,
            sample_redistribution: false,
            denoise: false,
            ..Default::default()
        };
        let rt = RaytraceScene::build(&mut scene, &settings);
        let cam = RtCamera::new(&camera(), &settings);
        let mut film = Film::new(16, 16);
        gpu.render_rect(
            &rt,
            &cam,
            &settings,
            &mut film,
            0,
            4,
            super::super::RenderRect {
                x: 2,
                y: 3,
                width: 4,
                height: 2,
            },
        )
        .unwrap();
        gpu.sync_film(&mut film).unwrap();
        let outside = 0;
        let inside = (3 * 16 + 2) as usize;
        assert_eq!(film.pixels()[outside].samples, 0);
        assert_eq!(film.pixels()[inside].samples, 4);
    }

    #[test]
    fn gpu_batched_regions_trace_every_requested_pixel() {
        let Some(mut gpu) = backend() else { return };
        let mut scene = Scene::new();
        scene.background = Color::new(0.2, 0.3, 0.4);
        let settings = RaytraceSettings {
            samples_per_pixel: 4,
            adaptive_threshold: 0.0,
            sample_redistribution: false,
            denoise: false,
            ..Default::default()
        };
        let rt = RaytraceScene::build(&mut scene, &settings);
        let cam = RtCamera::new(&camera(), &settings);
        let rects = [
            super::super::RenderRect {
                x: 0,
                y: 0,
                width: 8,
                height: 8,
            },
            super::super::RenderRect {
                x: 8,
                y: 8,
                width: 8,
                height: 8,
            },
        ];
        let mut film = Film::new(16, 16);
        gpu.render_regions(&rt, &cam, &settings, &mut film, 0, 4, &rects)
            .unwrap();
        gpu.sync_film(&mut film).unwrap();
        assert_eq!(film.samples(), 4);
        assert_eq!(film.pixels()[0].samples, 4);
        assert_eq!(film.pixels()[15 * 16 + 15].samples, 4);
        assert_eq!(film.pixels()[8].samples, 0);
    }

    #[test]
    fn caps_respect_downlevel_defaults() {
        let limits = wgpu::Limits::downlevel_defaults();
        let caps = GpuCaps::from_limits(&limits);
        assert!(caps.atlas_side <= limits.max_texture_dimension_2d);
        assert!(caps.atlas_side <= ATLAS_SIZE);
        assert!(caps.max_accum_pixels > 0);
        caps.validate_kernel()
            .expect("downlevel should fit uniforms");
    }

    #[test]
    fn caps_check_film_rejects_oversized_accum() {
        let limits = wgpu::Limits {
            max_storage_buffer_binding_size: ACCUM_STRIDE as u64 * 4 * 1024,
            max_buffer_size: ACCUM_STRIDE as u64 * 4 * 1024,
            ..wgpu::Limits::downlevel_defaults()
        };
        let caps = GpuCaps::from_limits(&limits);
        assert!(caps.check_film(64, 64).is_err());
        assert!(caps.check_film(32, 32).is_ok());
    }

    #[test]
    fn clamp_film_size_fits_accum_and_preserves_aspect() {
        let limits = wgpu::Limits {
            max_storage_buffer_binding_size: ACCUM_STRIDE as u64 * 4 * 4096,
            max_buffer_size: ACCUM_STRIDE as u64 * 4 * 4096,
            ..wgpu::Limits::downlevel_defaults()
        };
        let caps = GpuCaps::from_limits(&limits);
        let (w, h) = caps.clamp_film_size(8192, 4096);
        assert!(caps.check_film(w, h).is_ok());
        assert!((w as f64 / h as f64 - 2.0).abs() < 0.05);
    }

    #[test]
    fn reset_accum_keeps_scene_on_device() {
        let Some(mut gpu) = backend() else {
            return;
        };
        let mut scene = lit_box_scene();
        let flat = RaytraceScene::build(&mut scene, &RaytraceSettings::default());
        let cam = RtCamera::new(&camera(), &RaytraceSettings::default());
        let mut film = Film::new(16, 16);
        gpu.render(&flat, &cam, &RaytraceSettings::default(), &mut film, 0, 1)
            .unwrap();
        assert!(gpu.scene_on_device());
        gpu.reset_accum();
        assert!(gpu.scene_on_device());
        gpu.invalidate();
        assert!(!gpu.scene_on_device());
    }

    #[test]
    fn renderer_clamps_oversized_gpu_film() {
        let Some(gpu) = backend() else { return };
        let caps = gpu.caps();
        let mut r = super::super::RaytraceRenderer::with_backend(1, 1, Box::new(gpu));
        let huge = caps.max_film_side().saturating_mul(4).max(4096);
        let (w, h) = r.set_size(huge, huge / 2);
        assert!(r.check_film_size(w, h).is_ok());
        assert!(w <= caps.max_film_side());
    }
}

#[cfg(test)]
mod resize_cache_tests {
    use super::*;
    use crate::raytrace::{RaytraceRenderer, RaytraceSettings};
    use crate::{BoxGeometry, Color, Mesh, Object3D, Scene, StandardMaterial};

    fn scene() -> Scene {
        let mut s = Scene::new();
        s.add(Object3D::mesh(Mesh::new(
            BoxGeometry::new(1.0, 1.0, 1.0),
            StandardMaterial::new(Color::WHITE).into(),
        )));
        s
    }

    #[test]
    fn resizing_the_film_does_not_repack_the_scene() {
        // Packing builds the BVH and is the most expensive step in the path —
        // ~228 ms at 1280x800 against ~110 ms to trace a sample. The film size
        // used to be part of the cache key, so every resolution change repacked
        // geometry that had not moved.
        let Ok(backend) = GpuBackend::headless() else {
            eprintln!("no GPU; skipping");
            return;
        };
        let mut sc = scene();
        let cam = crate::PerspectiveCamera::new(45.0, 1.0, 0.1, 100.0);
        let mut rt = RaytraceRenderer::with_backend(64, 64, Box::new(backend));
        rt.set_settings(RaytraceSettings {
            samples_per_pixel: 1,
            ..Default::default()
        });

        // `prepare_if_changed`, not `prepare`: the latter rebuilds
        // unconditionally and calls `invalidate` itself, which is correct for
        // "the scene changed" and is not what a resize is. This mirrors what
        // the interactive path does.
        rt.prepare_if_changed(&mut sc, &cam);
        let _ = rt.accumulate(1);
        let after_first = packs_of(&mut rt);
        assert_eq!(after_first, 1, "first prepare should pack once");

        rt.set_size(32, 32);
        rt.prepare_if_changed(&mut sc, &cam);
        let _ = rt.accumulate(1);
        assert_eq!(
            packs_of(&mut rt),
            after_first,
            "resizing the film repacked the scene"
        );
    }

    fn packs_of(rt: &mut RaytraceRenderer) -> usize {
        rt.gpu_packs().unwrap_or(0)
    }
}
