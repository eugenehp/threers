//! `TemporalAaPass`'s learned resolve: a small network, trained by
//! `rlx-taa` (rlx-models) on sequences from `examples/aa_dataset.rs`, that
//! steers the temporal resolve per pixel — how much of the new frame to take,
//! how hard to clip the history — instead of one blend and one clip for the
//! whole frame. It runs as a WGSL module exported by `rlx-shader` (the
//! `net.*` files here: the shader, its dispatch manifest and its weights), so
//! nothing of RLX is linked.
//!
//! Three steps a frame, all on the GPU:
//!
//! 1. **pack** (compute): the jittered frame and the gathered history
//!    (`kinds::TAA_GATHER`: the history where each pixel was, and a depth cue)
//!    into the network's planar inputs, display-encoded as it was trained —
//!    averaged to half resolution for a lite network;
//! 2. the network's passes, in the manifest's order, for this frame's size
//!    (the export reads it from a uniform): its heads only, at half or full
//!    resolution, so none of its tensors is the frame's size times its
//!    channels;
//! 3. **compose** (a fullscreen draw): the resolve the heads steer —
//!    `rlx_taa::compose`, transcribed — decoded back to linear, into the
//!    history target.
//!
//! It declines — and the pass uses its hand-written resolve — on a device
//! without the storage buffers it needs, past the export's largest size, or
//! at a size not divisible by 4 (the network pools twice).

use std::sync::Arc;

const NET_WGSL: &str = include_str!("net.wgsl");
const NET_MANIFEST: &str = include_str!("net.json");
const NET_WEIGHTS: &[u8] = include_bytes!("net.weights");
/// The full-resolution filter branch, for networks that have one
/// (`rlx_taa::compose_full_kernel`): `RTC1`, frame pixels a feature, the
/// decoder's width, then the branch's weights. Empty otherwise.
const NET_COMPOSE: &[u8] = include_bytes!("net.compose");

/// What the manifest says, as this runner needs it.
struct Manifest {
    passes: Vec<(String, u32)>,
    arena_len: usize,
    max: [u32; 2],
    workgroup: u32,
    /// A half-resolution `features` input (lite), at this offset.
    features: Option<u32>,
    /// Full-resolution inputs — colour, history, no-history, cues — when the
    /// network has them (all but a plain lite one).
    full: Option<[u32; 4]>,
    /// The size uniform's scale: 2 where the first input is the features.
    input_scale: u32,
    /// Frame pixels a head texel: alpha and gamma, then the kernel.
    head_scale: [u32; 2],
    /// Frame pixels a feature (2, or 4 for a quarter-resolution network).
    feature_scale: u32,
    /// The decoder's width, where the filter is computed in compose from
    /// `NET_COMPOSE` (its features are then output 2).
    branch: Option<u32>,
    /// Output offsets: alpha, gamma, kernel (`u32::MAX` without one).
    outputs: [u32; 3],
}

fn manifest() -> Option<Manifest> {
    let v = crate::loaders::json::parse(NET_MANIFEST).ok()?;
    let slot = |list: &str, name: &str| -> Option<u32> {
        v.get(list)?
            .as_array()?
            .iter()
            .find(|s| s.get("name").and_then(|n| n.as_str()) == Some(name))?
            .get("offset")?
            .as_u64()
            .map(|o| o as u32)
    };
    let max = v.get("dynamic_size")?.get("max")?.as_array()?;
    let features = slot("inputs", "features");
    // Frame pixels a feature: the features' height against the frame's.
    let input_height = |name: &str| -> Option<u32> {
        v.get("inputs")?
            .as_array()?
            .iter()
            .find(|s| s.get("name").and_then(|n| n.as_str()) == Some(name))?
            .get("shape")?
            .as_array()?
            .get(2)?
            .as_u64()
            .map(|h| h as u32)
    };
    let full = match slot("inputs", "color") {
        Some(c) => Some([
            c,
            slot("inputs", "history")?,
            slot("inputs", "no_history")?,
            slot("inputs", "cues")?,
        ]),
        None => None,
    };
    features.or(full.map(|f| f[0]))?;
    // A full-resolution filter branch: its header says the feature scale.
    let branch = (NET_COMPOSE.len() >= 12 && &NET_COMPOSE[..4] == b"RTC1").then(|| {
        let u = |i: usize| {
            u32::from_le_bytes([
                NET_COMPOSE[i],
                NET_COMPOSE[i + 1],
                NET_COMPOSE[i + 2],
                NET_COMPOSE[i + 3],
            ])
        };
        (u(4), u(8))
    });
    let frame_h = match (
        full.is_some(),
        input_height("color"),
        input_height("features"),
    ) {
        (false, _, Some(fh)) if branch.is_some() => fh * branch.map_or(2, |b| b.0),
        (true, Some(h), _) => h,
        // Only the half-resolution lite network exports features alone (a
        // quarter one needs `full_kernel`, whose full inputs give the size).
        (false, _, Some(fh)) => fh * 2,
        _ => return None,
    };
    let feature_scale = input_height("features").map_or(1, |fh| frame_h / fh.max(1));
    let input_scale = if full.is_some() { 1 } else { feature_scale };
    let outputs = v.get("outputs")?.as_array()?;
    let height = |k: usize| -> Option<u32> {
        outputs
            .get(k)?
            .get("shape")?
            .as_array()?
            .get(2)?
            .as_u64()
            .map(|v| v as u32)
    };
    let head_scale = [
        frame_h / height(0)?.max(1),
        height(2).map_or(1, |k| frame_h / k.max(1)),
    ];
    Some(Manifest {
        passes: v
            .get("passes")?
            .as_array()?
            .iter()
            .map(|p| {
                Some((
                    p.get("entry")?.as_str()?.to_string(),
                    p.get("invocations")?.as_u64()? as u32,
                ))
            })
            .collect::<Option<_>>()?,
        arena_len: v.get("arena_len")?.as_u64()? as usize,
        max: [max.first()?.as_u64()? as u32, max.get(1)?.as_u64()? as u32],
        workgroup: v.get("workgroup_size")?.as_u64()? as u32,
        features,
        full,
        input_scale,
        head_scale,
        feature_scale,
        branch: branch.map(|b| b.1),
        // By name, or — a graph through JSON keeps no output names — in
        // `rlx_taa::Net::heads`'s order: alpha, gamma, then the kernel.
        outputs: {
            let list = v.get("outputs")?.as_array()?;
            let at = |k: usize| {
                list.get(k)
                    .and_then(|o| o.get("offset")?.as_u64())
                    .map(|o| o as u32)
            };
            [
                slot("outputs", "alpha").or_else(|| at(0))?,
                slot("outputs", "gamma").or_else(|| at(1))?,
                slot("outputs", "kernel")
                    .or_else(|| at(2))
                    .unwrap_or(u32::MAX),
            ]
        },
    })
}

/// Shared by both shaders: the uniform, and the display encoding the
/// training frames were stored in — carried on past 1 by the same curve, so
/// HDR survives the round trip.
const COMMON: &str = r#"
struct Glue {
    size: vec2<u32>,
    jitter: vec2<f32>,
    inputs: vec4<u32>,
    outputs: vec4<u32>,
    // x: frame pixels an alpha/gamma texel, y: a kernel texel; z: where
    // the features go; w: frame pixels a feature
    head: vec4<u32>,
};

fn encode(x: f32) -> f32 {
    let v = max(x, 0.0);
    return select(1.055 * pow(v, 1.0 / 2.4) - 0.055, v * 12.92, v <= 0.0031308);
}
fn decode(s: f32) -> f32 {
    let v = max(s, 0.0);
    return select(pow((v + 0.055) / 1.055, 2.4), v / 12.92, v <= 0.04045);
}

// The network's view of a pixel: its colour and history, display-encoded;
// no-history; the depth cue (both 1 where there is no history).
struct Seen {
    color: vec3<f32>,
    history: vec3<f32>,
    none: f32,
    cue: f32,
};

fn seen(p: vec2<i32>) -> Seen {
    let c = textureLoad(frame_tex, p, 0).rgb;
    let g = textureLoad(gather_tex, p, 0);
    let none = g.a > 1.5;
    let h = select(g.rgb, c, none);
    var s: Seen;
    s.color = vec3<f32>(encode(c.r), encode(c.g), encode(c.b));
    s.history = vec3<f32>(encode(h.r), encode(h.g), encode(h.b));
    s.none = select(0.0, 1.0, none);
    s.cue = select(clamp(g.a, 0.0, 1.0), 1.0, none);
    return s;
}
"#;

const PACK: &str = r#"
@group(0) @binding(0) var frame_tex: texture_2d<f32>;
@group(0) @binding(1) var gather_tex: texture_2d<f32>;
@group(0) @binding(2) var<storage, read_write> arena: array<f32>;
@group(0) @binding(3) var<uniform> glue: Glue;

// The full network's four inputs, planar at full resolution.
@compute @workgroup_size(8, 8)
fn pack_full(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= glue.size.x || id.y >= glue.size.y) {
        return;
    }
    let px = glue.size.x * glue.size.y;
    let i = id.y * glue.size.x + id.x;
    let s = seen(vec2<i32>(id.xy));
    for (var k = 0u; k < 3u; k++) {
        arena[glue.inputs.x + k * px + i] = s.color[k];
        arena[glue.inputs.y + k * px + i] = s.history[k];
    }
    arena[glue.inputs.z + i] = s.none;
    arena[glue.inputs.w + i] = s.cue;
    arena[glue.inputs.w + px + i] = glue.jitter.x;
    arena[glue.inputs.w + 2u * px + i] = glue.jitter.y;
}

// Lite: the ten input channels averaged over scale × scale (2, or 4 for a
// quarter-resolution network).
@compute @workgroup_size(8, 8)
fn pack_lite(@builtin(global_invocation_id) id: vec3<u32>) {
    let scale = glue.head.w;
    let half = glue.size / scale;
    if (id.x >= half.x || id.y >= half.y) {
        return;
    }
    let hp = half.x * half.y;
    let i = id.y * half.x + id.x;
    var f: array<f32, 8>;
    for (var dy = 0; dy < i32(scale); dy++) {
        for (var dx = 0; dx < i32(scale); dx++) {
            let s = seen(vec2<i32>(id.xy * scale) + vec2<i32>(dx, dy));
            f[0] += s.color.r; f[1] += s.color.g; f[2] += s.color.b;
            f[3] += s.history.r; f[4] += s.history.g; f[5] += s.history.b;
            f[6] += s.none; f[7] += s.cue;
        }
    }
    let area = 1.0 / f32(scale * scale);
    for (var k = 0u; k < 8u; k++) {
        arena[glue.head.z + k * hp + i] = f[k] * area;
    }
    arena[glue.head.z + 8u * hp + i] = glue.jitter.x;
    arena[glue.head.z + 9u * hp + i] = glue.jitter.y;
}
"#;

/// `rlx_taa::compose`, per pixel: the resolve the exported heads steer.
const COMPOSE: &str = r#"
@group(0) @binding(0) var<storage, read> arena: array<f32>;
@group(0) @binding(1) var<uniform> glue: Glue;
@group(0) @binding(2) var frame_tex: texture_2d<f32>;
@group(0) @binding(3) var gather_tex: texture_2d<f32>;
// The full-resolution filter branch's weights: fk0 (8 × 10 × 3 × 3), its
// bias, head_k (9 × (8 + DECODER)), its bias. Unused without BRANCH.
@group(0) @binding(4) var<storage, read> branch: array<f32>;

// fk0's weights for outputs j0..j0+3 at input channel c and tap (ky·3+kx).
fn w4(j0: u32, c: u32, tap: u32) -> vec4<f32> {
    return vec4<f32>(
        branch[((j0 * 10u) + c) * 9u + tap],
        branch[(((j0 + 1u) * 10u) + c) * 9u + tap],
        branch[(((j0 + 2u) * 10u) + c) * 9u + tap],
        branch[(((j0 + 3u) * 10u) + c) * 9u + tap],
    );
}

// rlx_taa::compose_full_kernel's logit t: head_k over the eight branch
// features (fa, fb, after ReLU) and the decoder's at the texel, clamped.
fn branch_logit(t: u32, fa: vec4<f32>, fb: vec4<f32>, dec: u32, hp: u32, hi: u32) -> f32 {
    let head = 728u;
    let row = head + t * (8u + DECODER);
    var acc = branch[head + 9u * (8u + DECODER) + t];
    acc += dot(vec4<f32>(branch[row], branch[row + 1u], branch[row + 2u], branch[row + 3u]), fa);
    acc += dot(vec4<f32>(branch[row + 4u], branch[row + 5u], branch[row + 6u], branch[row + 7u]), fb);
    for (var m = 0u; m < DECODER; m++) {
        acc += branch[row + 8u + m] * arena[dec + m * hp + hi];
    }
    return clamp(acc, -8.0, 8.0);
}

@vertex
fn vs(@builtin(vertex_index) v: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32((v << 1u) & 2u), f32(v & 2u));
    return vec4<f32>(p * 2.0 - vec2<f32>(1.0), 0.0, 1.0);
}

@fragment
fn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let p = vec2<i32>(pos.xy);
    let size = vec2<i32>(glue.size);
    let scale = glue.head.x;
    let hw = glue.size.x / scale;
    let hi = (u32(p.y) / scale) * hw + u32(p.x) / scale;
    let ks = glue.head.y;
    let kw = glue.size.x / ks;
    let kp = kw * (glue.size.y / ks);
    let ki = (u32(p.y) / ks) * kw + u32(p.x) / ks;
    let here = seen(p);
    let a = max(arena[glue.outputs.x + hi], here.none);
    let g = 0.75 + 2.25 * arena[glue.outputs.y + hi];
    let kernel = glue.outputs.z != 0xffffffffu;
    // A full-resolution filter, computed here from the branch: fk0 over the
    // 3 × 3 of ten inputs (zero outside the frame), each neighbour read once.
    var taps: array<f32, 9>;
    if (BRANCH) {
        var fa = vec4<f32>(branch[720u], branch[721u], branch[722u], branch[723u]);
        var fb = vec4<f32>(branch[724u], branch[725u], branch[726u], branch[727u]);
        for (var ky = 0; ky < 3; ky++) {
            for (var kx = 0; kx < 3; kx++) {
                let q = p + vec2<i32>(kx - 1, ky - 1);
                if (any(q < vec2<i32>(0)) || any(q >= size)) {
                    continue;
                }
                let s = seen(q);
                let tap = u32(ky * 3 + kx);
                fa += s.color.r * w4(0u, 0u, tap); fb += s.color.r * w4(4u, 0u, tap);
                fa += s.color.g * w4(0u, 1u, tap); fb += s.color.g * w4(4u, 1u, tap);
                fa += s.color.b * w4(0u, 2u, tap); fb += s.color.b * w4(4u, 2u, tap);
                fa += s.history.r * w4(0u, 3u, tap); fb += s.history.r * w4(4u, 3u, tap);
                fa += s.history.g * w4(0u, 4u, tap); fb += s.history.g * w4(4u, 4u, tap);
                fa += s.history.b * w4(0u, 5u, tap); fb += s.history.b * w4(4u, 5u, tap);
                fa += s.none * w4(0u, 6u, tap); fb += s.none * w4(4u, 6u, tap);
                fa += s.cue * w4(0u, 7u, tap); fb += s.cue * w4(4u, 7u, tap);
                fa += glue.jitter.x * w4(0u, 8u, tap); fb += glue.jitter.x * w4(4u, 8u, tap);
                fa += glue.jitter.y * w4(0u, 9u, tap); fb += glue.jitter.y * w4(4u, 9u, tap);
            }
        }
        fa = max(fa, vec4<f32>(0.0));
        fb = max(fb, vec4<f32>(0.0));
        let dec_plane = hw * (glue.size.y / scale);
        var total = 0.0;
        for (var t = 0u; t < 9u; t++) {
            taps[t] = exp(branch_logit(t, fa, fb, glue.outputs.z, dec_plane, hi));
            total += taps[t];
        }
        for (var t = 0u; t < 9u; t++) {
            taps[t] /= total;
        }
    }
    var s1 = vec3<f32>(0.0);
    var s2 = vec3<f32>(0.0);
    var n = 0.0;
    var rebuilt = vec3<f32>(0.0);
    for (var dy = -1; dy <= 1; dy++) {
        for (var dx = -1; dx <= 1; dx++) {
            let q = p + vec2<i32>(dx, dy);
            if (any(q < vec2<i32>(0)) || any(q >= size)) {
                // Zero padding: the tap adds nothing, and is not counted.
                continue;
            }
            let c = seen(q).color;
            s1 += c;
            s2 += c * c;
            n += 1.0;
            let tap = u32((dy + 1) * 3 + dx + 1);
            if (BRANCH) {
                rebuilt += taps[tap] * c;
            } else if (kernel) {
                rebuilt += arena[glue.outputs.z + tap * kp + ki] * c;
            }
        }
    }
    if (!kernel) {
        rebuilt = here.color;
    }
    let mu = s1 / n;
    let sd = sqrt(max(s2 / n - mu * mu, vec3<f32>(0.0)) + vec3<f32>(1e-6));
    let clipped = max(min(here.history, mu + g * sd), mu - g * sd);
    let out = clipped + a * (rebuilt - clipped);
    let alpha = textureLoad(frame_tex, p, 0).a;
    return vec4<f32>(decode(out.r), decode(out.g), decode(out.b), alpha);
}
"#;

pub(crate) struct LearnedTaa {
    m: Manifest,
    passes: Vec<wgpu::ComputePipeline>,
    net_bg: wgpu::BindGroup,
    size: wgpu::Buffer,
    glue: wgpu::Buffer,
    arena: wgpu::Buffer,
    /// `pack_lite` and/or `pack_full`, as the network has those inputs.
    pack: Vec<(wgpu::ComputePipeline, bool)>,
    pack_bgl: wgpu::BindGroupLayout,
    compose_bgl: wgpu::BindGroupLayout,
    compose_layout: wgpu::PipelineLayout,
    compose_module: wgpu::ShaderModule,
    compose: Vec<(wgpu::TextureFormat, wgpu::RenderPipeline)>,
    /// The filter branch's weights (a stand-in without one).
    branch: wgpu::Buffer,
    /// Run the network one frame in `every`; the frames between reuse its
    /// per-pixel parameters, which stay in the arena (`learnedEvery`).
    every: u64,
    frames: u64,
    /// The size the parameters in the arena are for.
    last: (u32, u32),
}

impl std::fmt::Debug for LearnedTaa {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LearnedTaa")
            .field("passes", &self.passes.len())
            .field("lite", &self.m.features.is_some())
            .field("largest", &self.largest())
            .finish()
    }
}

fn storage(
    binding: u32,
    read_only: bool,
    visibility: wgpu::ShaderStages,
) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn uniform(binding: u32, visibility: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn texture(binding: u32, visibility: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: false },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

impl LearnedTaa {
    /// The network on `device`, or `None` where it cannot run there.
    pub(crate) fn new(device: &wgpu::Device) -> Option<Self> {
        let m = manifest()?;
        let limits = device.limits();
        let arena_bytes = (m.arena_len * 4) as u64;
        if limits.max_storage_buffers_per_shader_stage < 2
            || arena_bytes > limits.max_storage_buffer_binding_size
            || arena_bytes > limits.max_buffer_size
            || NET_WEIGHTS.len() as u64 > limits.max_storage_buffer_binding_size
        {
            return None;
        }
        let compute = wgpu::ShaderStages::COMPUTE;
        let net_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("threers learned taa net"),
            entries: &[
                storage(0, true, compute),
                storage(1, false, compute),
                uniform(2, compute),
            ],
        });
        let net_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("threers learned taa net"),
            bind_group_layouts: &[Some(&net_bgl)],
            immediate_size: 0,
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("threers learned taa net"),
            source: wgpu::ShaderSource::Wgsl(NET_WGSL.into()),
        });
        let passes = m
            .passes
            .iter()
            .map(|(entry, _)| {
                device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: Some(entry),
                    layout: Some(&net_layout),
                    module: &module,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    cache: None,
                })
            })
            .collect();
        let weights = crate::gpu::create_buffer_init(
            &device,
            &wgpu::util::BufferInitDescriptor {
                label: Some("threers learned taa weights"),
                contents: NET_WEIGHTS,
                usage: wgpu::BufferUsages::STORAGE,
            },
        );
        let arena = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("threers learned taa arena"),
            size: arena_bytes.max(16),
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        let uniform_buffer = |label, size| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let size = uniform_buffer("threers learned taa size", 16);
        let glue = uniform_buffer("threers learned taa glue", 64);
        let net_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("threers learned taa net"),
            layout: &net_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: weights.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: arena.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: size.as_entire_binding(),
                },
            ],
        });
        let pack_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("threers learned taa pack"),
            entries: &[
                texture(0, compute),
                texture(1, compute),
                storage(2, false, compute),
                uniform(3, compute),
            ],
        });
        let pack_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("threers learned taa pack"),
            source: wgpu::ShaderSource::Wgsl(format!("{COMMON}{PACK}").into()),
        });
        let pack_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("threers learned taa pack"),
            bind_group_layouts: &[Some(&pack_bgl)],
            immediate_size: 0,
        });
        let pack = [
            ("pack_lite", m.features.is_some(), true),
            ("pack_full", m.full.is_some(), false),
        ]
        .into_iter()
        .filter(|&(_, present, _)| present)
        .map(|(entry, _, half)| {
            let p = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: Some(&pack_layout),
                module: &pack_module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            });
            (p, half)
        })
        .collect();
        let fragment = wgpu::ShaderStages::FRAGMENT;
        let compose_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("threers learned taa compose"),
            entries: &[
                storage(0, true, fragment),
                uniform(1, fragment),
                texture(2, fragment),
                texture(3, fragment),
                storage(4, true, fragment),
            ],
        });
        let compose_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("threers learned taa compose"),
            bind_group_layouts: &[Some(&compose_bgl)],
            immediate_size: 0,
        });
        let compose_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("threers learned taa compose"),
            source: wgpu::ShaderSource::Wgsl(
                format!(
                    "const BRANCH: bool = {};\nconst DECODER: u32 = {}u;\n{COMMON}{COMPOSE}",
                    m.branch.is_some(),
                    m.branch.unwrap_or(1)
                )
                .into(),
            ),
        });
        Some(Self {
            m,
            passes,
            net_bg,
            size,
            glue,
            arena,
            pack,
            pack_bgl,
            compose_bgl,
            compose_layout,
            compose_module,
            compose: Vec::new(),
            branch: crate::gpu::create_buffer_init(
                &device,
                &wgpu::util::BufferInitDescriptor {
                    label: Some("threers learned taa branch"),
                    contents: if NET_COMPOSE.len() > 12 {
                        &NET_COMPOSE[12..]
                    } else {
                        &[0; 16]
                    },
                    usage: wgpu::BufferUsages::STORAGE,
                },
            ),
            every: 1,
            frames: 0,
            last: (0, 0),
        })
    }

    /// The size uniform's scale: the frame, or half of it where the first
    /// input is the half-resolution features.
    fn scale(&self) -> u32 {
        self.m.input_scale
    }

    /// The largest frame the export runs.
    pub(crate) fn largest(&self) -> [u32; 2] {
        [self.m.max[0] * self.scale(), self.m.max[1] * self.scale()]
    }

    /// Whether a frame of this size runs here: within the export, and
    /// divisible by every pooling (the network halves twice).
    pub(crate) fn fits(&self, w: u32, h: u32) -> bool {
        let [mw, mh] = self.largest();
        w <= mw && h <= mh && w.is_multiple_of(4) && h.is_multiple_of(4)
    }

    fn compose_pipeline(
        &mut self,
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
    ) -> wgpu::RenderPipeline {
        if let Some((_, p)) = self.compose.iter().find(|(f, _)| *f == format) {
            return p.clone();
        }
        let p = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("threers learned taa compose"),
            layout: Some(&self.compose_layout),
            vertex: wgpu::VertexState {
                module: &self.compose_module,
                entry_point: Some("vs"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &self.compose_module,
                entry_point: Some("fs"),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        self.compose.push((format, p.clone()));
        p
    }

    /// Resolve this frame into `out`: `frame` is the jittered frame,
    /// `gather` what `TAA_GATHER` fetched from the history; `jitter` in
    /// pixels, as the frame was drawn with. The caller checks [`fits`](Self::fits).
    #[allow(clippy::too_many_arguments)]
    /// Run the network one frame in `every` (at least 1).
    pub(crate) fn set_every(&mut self, every: u64) {
        self.every = every.max(1);
    }

    pub(crate) fn resolve(
        &mut self,
        device: &Arc<wgpu::Device>,
        queue: &Arc<wgpu::Queue>,
        frame: &wgpu::Texture,
        gather: &wgpu::Texture,
        out: &wgpu::Texture,
        (w, h): (u32, u32),
        jitter: (f32, f32),
        fresh: bool,
    ) {
        // The network this frame, or the parameters it left last time: on
        // every `every`th frame, at a new size, and after a cut.
        let run_net = fresh || self.last != (w, h) || self.frames.is_multiple_of(self.every);
        self.frames += 1;
        self.last = (w, h);
        let scale = self.scale();
        let (nw, nh) = (w / scale, h / scale);
        queue.write_buffer(
            &self.size,
            0,
            &[nw.to_le_bytes(), nh.to_le_bytes(), [0; 4], [0; 4]].concat(),
        );
        let m = &self.m;
        let full = m.full.unwrap_or([0; 4]);
        let words: [u32; 16] = [
            w,
            h,
            jitter.0.to_bits(),
            jitter.1.to_bits(),
            full[0],
            full[1],
            full[2],
            full[3],
            m.outputs[0],
            m.outputs[1],
            m.outputs[2],
            0,
            m.head_scale[0],
            m.head_scale[1],
            m.features.unwrap_or(0),
            m.feature_scale,
        ];
        let mut glue: Vec<u8> = words.iter().flat_map(|v| v.to_le_bytes()).collect();
        glue.resize(64, 0);
        queue.write_buffer(&self.glue, 0, &glue);
        let view = |t: &wgpu::Texture| t.create_view(&wgpu::TextureViewDescriptor::default());
        let (frame_view, gather_view) = (view(frame), view(gather));
        let tex = |b, v| wgpu::BindGroupEntry {
            binding: b,
            resource: wgpu::BindingResource::TextureView(v),
        };
        let pack_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("threers learned taa pack"),
            layout: &self.pack_bgl,
            entries: &[
                tex(0, &frame_view),
                tex(1, &gather_view),
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.arena.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: self.glue.as_entire_binding(),
                },
            ],
        });
        let compose_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("threers learned taa compose"),
            layout: &self.compose_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.arena.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: self.glue.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: self.branch.as_entire_binding(),
                },
                tex(2, &frame_view),
                tex(3, &gather_view),
            ],
        });
        // A pass's invocations scale with the input's area: every tensor is
        // the input's size or a power-of-two fraction of it, and both the
        // export's largest size and this one divide by every pooling.
        let area = |inv: u32| -> u32 {
            let scaled =
                inv as u64 * (nw as u64 * nh as u64) / (m.max[0] as u64 * m.max[1] as u64).max(1);
            (scaled.max(1) as u32).min(inv.max(1))
        };
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("threers learned taa"),
        });
        {
            let mut cp = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("threers learned taa"),
                timestamp_writes: None,
            });
            cp.set_bind_group(0, &pack_bg, &[]);
            for (pipeline, half) in self.pack.iter().filter(|_| run_net) {
                let (pw, ph) = if *half {
                    (w / m.feature_scale, h / m.feature_scale)
                } else {
                    (w, h)
                };
                cp.set_pipeline(pipeline);
                cp.dispatch_workgroups(pw.div_ceil(8), ph.div_ceil(8), 1);
            }
            cp.set_bind_group(0, &self.net_bg, &[]);
            for (pipeline, (_, inv)) in self.passes.iter().zip(&m.passes).filter(|_| run_net) {
                let groups = area(*inv).div_ceil(m.workgroup).max(1);
                let gx = groups.min(65535);
                cp.set_pipeline(pipeline);
                cp.dispatch_workgroups(gx, groups.div_ceil(gx), 1);
            }
        }
        let pipeline = self.compose_pipeline(device, out.format());
        let out_view = view(out);
        {
            let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("threers learned taa compose"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &out_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            rp.set_pipeline(&pipeline);
            rp.set_bind_group(0, &compose_bg, &[]);
            rp.draw(0..3, 0..1);
        }
        queue.submit([enc.finish()]);
    }
}
