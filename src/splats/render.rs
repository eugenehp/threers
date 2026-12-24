//! Drawing splats: a [`ShaderMaterial`] that projects each one as EWA
//! splatting does, on an [`InstancedMesh`] of quads, and the sort that orders
//! them.

use std::sync::Arc;

use super::{covariance, sh_rest_coefficients, GaussianSplats, SplatError};
use crate::cameras::Camera;
use crate::core::{BufferAttribute, BufferGeometry, InstancedMesh, Object3D, ObjectId};
use crate::materials::{Blending, Material, ShaderMaterial};
use crate::math::{Color, Matrix4, Vector3};
use crate::scene::Scene;

/// Splats one instance draws. The geometry is this many quads; splat `k` of
/// instance `i` is the `i * SPLATS_PER_INSTANCE + k`th in the sorted order.
/// One instance per splat would cost the renderer's per-instance matrix and
/// tint — 112 bytes, twice the splat itself — a million times over.
pub const SPLATS_PER_INSTANCE: u32 = 128;

/// Floats a splat takes in storage slot 0, as four `vec4`s: centre and
/// opacity; the covariance's `xx xy xz yy`; its `yz zz` and colour's red and
/// green; blue, the part of a group it belongs to, whether it is drawn with
/// Mip-Splatting's compensation, and one unused. After the last splat come
/// the parts' matrices, one stride each. Fours, because WebGL2 reads storage out of a
/// float texture a texel at a time, and `s0x4` takes a texel at once where
/// thirteen `s0` calls fetched thirteen.
pub(crate) const STRIDE: usize = 16;

/// wgpu's default `max_storage_buffer_binding_size`, which is what the
/// renderer asks for: the most any one storage slot may hold.
pub const DEFAULT_MAX_STORAGE_BYTES: u64 = 128 << 20;

/// How splats are drawn.
#[derive(Debug, Clone, PartialEq)]
pub struct SplatOptions {
    /// The highest spherical-harmonic degree uploaded and evaluated (0..=3).
    /// Lower costs memory and vertex time and loses view-dependent colour.
    pub max_sh_degree: u32,
    /// Scales every splat's opacity.
    pub opacity: f32,
    /// Mip-Splatting's opacity compensation: keep a splat's total energy
    /// when the screen-space low-pass widens it, so small splats fade
    /// rather than bloat. Right for scenes trained with it (Mip-Splatting,
    /// gsplat's `antialiased` mode); the reference trainer was not, and its
    /// scenes look thinner with it. On for every splat set whose
    /// [`GaussianSplats::antialiased`](super::GaussianSplats::antialiased)
    /// is, whatever this says.
    pub antialiased: bool,
    /// The largest a splat's quad may reach from its centre, in pixels: a
    /// guard against a near, huge splat filling the screen.
    pub max_screen_radius: f32,
    /// How far a splat's quad reaches from its centre, in standard
    /// deviations, at most: 3 (the default) as the reference rasteriser
    /// draws. Below 3, each splat's falloff is rescaled to fade out exactly
    /// at the edge, so there is no hard rim, and far fewer pixels are
    /// covered: drawing is bound by them, and 2 took a frame of a captured
    /// scene from 14 ms to 8. `8f32.sqrt()` (2.83) to 2 look much the same.
    pub max_std_dev: f32,
    /// The most one storage slot may hold, in bytes: the device's
    /// `max_storage_buffer_binding_size`. Splats that do not fit are an
    /// error: 16 floats a splat in one slot (and 16 for each set of a
    /// [`splat_group`]), and at degree 1, 2 and 3, 4, 12 and 16 in another —
    /// about 2.1 million splats at the default, at any degree.
    pub max_storage_bytes: u64,
    /// Cast shadows from directional and spot lights: each splat's solid
    /// core (where its opacity reaches a half), seen from the light. Costs
    /// a pass over the splats for each shadow map. Point lights cast none.
    pub cast_shadows: bool,
    /// Project and sort the splats on the GPU, in compute passes before the
    /// draw, rather than per vertex and on the CPU: each splat's footprint
    /// and colour worked out once rather than at all four corners, only the
    /// splats in view sorted, and nothing uploaded when the camera turns.
    /// [`for_device`](Self::for_device) turns it on for a wgpu device with
    /// storage buffers. Only for the wgpu renderers with storage buffers
    /// (WebGPU, native wgpu): WebGL2 and the Metal backend run no compute,
    /// and would draw nothing. A budget does not apply. Storage slot 1 then
    /// holds about 85 bytes a splat, and a material it would not fit
    /// [`max_storage_bytes`](Self::max_storage_bytes) is made without it.
    pub gpu_sort: bool,
}

impl Default for SplatOptions {
    fn default() -> Self {
        Self {
            max_sh_degree: 3,
            opacity: 1.0,
            antialiased: false,
            max_screen_radius: 1024.0,
            max_std_dev: 3.0,
            max_storage_bytes: DEFAULT_MAX_STORAGE_BYTES,
            cast_shadows: false,
            gpu_sort: false,
        }
    }
}

impl SplatOptions {
    /// The defaults, with [`gpu_sort`](Self::gpu_sort) on where `device` can
    /// run it, and [`max_storage_bytes`](Self::max_storage_bytes) what
    /// `device` binds — the renderers ask for as much as the adapter allows,
    /// commonly gigabytes, where the default assumes wgpu's 128 MiB floor
    /// (about 2.1 million splats).
    #[cfg(feature = "render")]
    pub fn for_device(device: &wgpu::Device) -> Self {
        Self {
            max_storage_bytes: device.limits().max_storage_buffer_binding_size,
            gpu_sort: crate::renderer::caps::supports_storage_buffers(device)
                && crate::renderer::caps::limits_support_compute(&device.limits()),
            ..Default::default()
        }
    }
}

/// A region of a splat object to hide or recolour
/// ([`SplatSorter::set_edits`]): every splat whose centre lies in
/// [`shape`](Self::shape) — or outside it, with [`outside`](Self::outside) —
/// fading over [`softness`](Self::softness) at the boundary.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SplatEdit {
    pub shape: SplatShape,
    pub action: SplatAction,
    /// Whether the edit applies outside the shape rather than in it: a box
    /// that hides outside crops the scene to the box.
    pub outside: bool,
    /// The distance across the boundary over which the edit fades in, in
    /// the object's units; 0 is a hard edge.
    pub softness: f32,
}

/// Where a [`SplatEdit`] applies, in the splat object's own space (a
/// group's parts placed by their matrices).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SplatShape {
    Sphere {
        centre: Vector3,
        radius: f32,
    },
    /// An axis-aligned box.
    Box {
        centre: Vector3,
        half_size: Vector3,
    },
}

/// What a [`SplatEdit`] does to the splats it covers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SplatAction {
    /// Leave them out: not drawn, and not picked by
    /// [`SplatSorter::raycast`].
    Hide,
    /// Mix their colour towards `color` (display space, as the splats'
    /// own) by `amount`, 0..1.
    Tint { color: Color, amount: f32 },
}

/// Edits a splat object holds at once.
pub const MAX_SPLAT_EDITS: usize = 4;

/// The uniform slot the first edit starts at; each takes three.
const EDIT_SLOT: usize = 2;

/// The uniform slot of the edge fade.
const EDGE_FADE_SLOT: usize = 14;

/// The fade that brings a splat cut at `max_std_dev` deviations down to
/// the faintest drawn alpha (1/255) at the cut rather than ending there
/// with a rim: for peak opacity `α`, `f = max(α·x - y, 0)`, and the
/// fragment draws `(α + f)·g - f` where the Gaussian is `g`. With `e` the
/// Gaussian at the cut, `x = e/(1 - e)` and `y = (1/255)/(1 - e)`: that is
/// α at the centre and 1/255 at the cut. Nothing (zeros) at 3, the
/// reference's own cut.
fn edge_fade(max_std_dev: f32) -> [f32; 4] {
    let r = max_std_dev.clamp(0.5, 3.0);
    if r >= 3.0 {
        return [0.0; 4];
    }
    let e = (-0.5 * r * r).exp();
    [e / (1.0 - e), (1.0 / 255.0) / (1.0 - e), 0.0, 0.0]
}

/// `edits` into `material`'s uniform block, where the vertex stage reads
/// them; slots past them cleared.
/// `max_std_dev` into `material`'s uniform block: the reach and its fade.
pub(crate) fn write_max_std_dev(material: &ShaderMaterial, max_std_dev: f32) {
    material.set_data_floats(3, &[max_std_dev.clamp(0.5, 3.0)]);
    material.set_data_floats(EDGE_FADE_SLOT * 4, &edge_fade(max_std_dev));
}

pub(crate) fn write_edits(material: &ShaderMaterial, edits: &[SplatEdit]) {
    let mut floats = [0.0f32; MAX_SPLAT_EDITS * 12];
    for (k, e) in edits.iter().enumerate().take(MAX_SPLAT_EDITS) {
        for (j, slot) in e.slots().iter().enumerate() {
            floats[k * 12 + j * 4..][..4].copy_from_slice(slot);
        }
    }
    material.set_data_floats(EDIT_SLOT * 4, &floats);
}

impl SplatEdit {
    /// How much the edit applies at `p`: 1 well inside (or outside, for an
    /// outside edit), 0 well clear, a ramp across the softness between —
    /// what the vertex stage works out for each splat's centre.
    pub fn weight(&self, p: Vector3) -> f32 {
        let mut d = match self.shape {
            SplatShape::Sphere { centre, radius } => (p - centre).length() - radius,
            SplatShape::Box { centre, half_size } => {
                let q = p - centre;
                let k = Vector3::new(
                    q.x.abs() - half_size.x,
                    q.y.abs() - half_size.y,
                    q.z.abs() - half_size.z,
                );
                let out = Vector3::new(k.x.max(0.0), k.y.max(0.0), k.z.max(0.0)).length();
                out + k.x.max(k.y.max(k.z)).min(0.0)
            }
        };
        if self.outside {
            d = -d;
        }
        if self.softness > 0.0 {
            (0.5 - d / self.softness).clamp(0.0, 1.0)
        } else if d <= 0.0 {
            1.0
        } else {
            0.0
        }
    }

    /// The three `vec4`s the shader reads: the shape's centre and kind (1
    /// sphere, 2 box, negated outside); its size (the radius, or the half
    /// size) and softness; the tint and its amount, or -1 to hide.
    fn slots(&self) -> [[f32; 4]; 3] {
        let (centre, size, kind) = match self.shape {
            SplatShape::Sphere { centre, radius } => (centre, [radius, 0.0, 0.0], 1.0),
            SplatShape::Box { centre, half_size } => {
                (centre, [half_size.x, half_size.y, half_size.z], 2.0)
            }
        };
        let kind = if self.outside { -kind } else { kind };
        let action = match self.action {
            SplatAction::Hide => [0.0, 0.0, 0.0, -1.0],
            SplatAction::Tint { color, amount } => {
                [color.r, color.g, color.b, amount.clamp(0.0, 1.0)]
            }
        };
        [
            [centre.x, centre.y, centre.z, kind],
            [size[0], size[1], size[2], self.softness.max(0.0)],
            action,
        ]
    }
}

/// Floats a splat takes in storage slot 2 at `degree`: a scale, then one per
/// coefficient (see [`pack_sh`]), padded to whole `vec4`s.
pub(crate) fn sh_stride(degree: u32) -> usize {
    match sh_rest_coefficients(degree) {
        0 => 0,
        n => (n + 1).next_multiple_of(4),
    }
}

/// The higher bands, packed: per splat the largest coefficient's magnitude
/// `m`, then each coefficient's red, green and blue quantised to bytes over
/// `-m..=m` and stored as the integer `r << 16 | g << 8 | b`, which an `f32`
/// holds exactly. A coefficient is off by at most `m / 255` — finer than the
/// fixed-range bytes compressed splat formats store — at a third of the
/// floats.
fn pack_sh(rest: &[f32], degree: u32) -> Vec<f32> {
    let n = sh_rest_coefficients(degree);
    if n == 0 {
        return Vec::new();
    }
    let stride = sh_stride(degree);
    let mut out = Vec::with_capacity(rest.len() / (n * 3) * stride);
    for splat in rest.chunks_exact(n * 3) {
        let m = splat.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        out.push(m);
        let q = |v: f32| {
            if m > 0.0 {
                ((v / m) * 127.5 + 127.5).round().clamp(0.0, 255.0) as u32
            } else {
                128
            }
        };
        for c in splat.as_chunks::<3>().0 {
            out.push((q(c[0]) << 16 | q(c[1]) << 8 | q(c[2])) as f32);
        }
        out.extend(std::iter::repeat_n(0.0, stride - (n + 1)));
    }
    out
}

/// The material [`splat_object`] draws `splats` with: their data in its
/// storage, the shader below, transparent and double-sided. The draw order
/// (slot 1) starts as the splats' own; a [`SplatSorter`] made from the same
/// material replaces it.
///
/// Fails if `splats` fails [`validate`](GaussianSplats::validate), holds more
/// than 2²⁴ splats (the order is stored as exact `f32`s), or more than fit in
/// [`SplatOptions::max_storage_bytes`].
pub fn splat_material(
    splats: &GaussianSplats,
    options: &SplatOptions,
) -> Result<ShaderMaterial, SplatError> {
    splat_group_material(&[splats], options)
}

/// The material [`splat_group`] draws `sets` with: [`splat_material`]'s for
/// all of them at once, set `k` drawn through part matrix `k` (the identity
/// to begin with; [`SplatSorter::set_part_matrix`] moves it). The higher
/// bands go up at the highest degree any set has (capped as
/// [`SplatOptions::max_sh_degree`] says), a set with fewer padded with zeros.
///
/// Fails as [`splat_material`] does, for the sets together, or for no sets.
pub fn splat_group_material(
    sets: &[&GaussianSplats],
    options: &SplatOptions,
) -> Result<ShaderMaterial, SplatError> {
    if sets.is_empty() {
        return Err(SplatError::new("a splat group of no sets"));
    }
    for s in sets {
        s.validate()?;
    }
    let n: usize = sets.iter().map(|s| s.len()).sum();
    let parts = sets.len();
    check_capacity(n, parts, options)?;
    let degree = sets
        .iter()
        .map(|s| s.sh_degree)
        .max()
        .unwrap_or(0)
        .min(options.max_sh_degree);
    let mut data = Vec::with_capacity((n + parts) * STRIDE);
    let mut sh = Vec::with_capacity(n * sh_stride(degree));
    for (part, splats) in sets.iter().enumerate() {
        let (d, b) = splat_rows(splats, 0..splats.len(), degree, part, options);
        data.extend(d);
        sh.extend(b);
    }
    for _ in 0..parts {
        data.extend_from_slice(&Matrix4::identity().elements);
    }
    debug_assert_eq!(sh.len(), n * sh_stride(degree));
    Ok(material_for(n, parts, degree, options, data, sh))
}

/// Fails if `n` splats in `parts` parts cannot be drawn: more than a sort
/// order indexes, or than one storage slot holds.
pub(crate) fn check_capacity(
    n: usize,
    parts: usize,
    options: &SplatOptions,
) -> Result<(), SplatError> {
    if n > 1 << 24 {
        return Err(SplatError::new(format!(
            "{n} splats is past the 2^24 a sort order can index"
        )));
    }
    // The bands never take more than slot 0 does, so they fit if it did.
    let bytes = ((n + parts) * STRIDE * 4) as u64;
    if bytes > options.max_storage_bytes {
        return Err(SplatError::new(format!(
            "{n} splats take {bytes} bytes, past the {}-byte storage limit",
            options.max_storage_bytes
        )));
    }
    Ok(())
}

/// Splats `range` of `splats` as storage slots 0 and 2 hold them: [`STRIDE`]
/// floats each in part `part`, and their bands packed at `degree` (cut or
/// padded with zeros to it).
pub(crate) fn splat_rows(
    splats: &GaussianSplats,
    range: std::ops::Range<usize>,
    degree: u32,
    part: usize,
    options: &SplatOptions,
) -> (Vec<f32>, Vec<f32>) {
    let aa = if options.antialiased || splats.antialiased {
        1.0
    } else {
        0.0
    };
    let mut data = Vec::with_capacity(range.len() * STRIDE);
    for i in range.clone() {
        let [x, y, z] = splats.positions[i];
        let [xx, xy, xz, yy, yz, zz] = covariance(splats.scales[i], splats.rotations[i]);
        let [r, g, b] = splats.colors[i];
        data.extend_from_slice(&[x, y, z, splats.opacities[i]]);
        data.extend_from_slice(&[xx, xy, xz, yy, yz, zz, r, g, b, part as f32, aa, 0.0]);
    }
    let (have, want) = (
        sh_rest_coefficients(splats.sh_degree),
        sh_rest_coefficients(degree),
    );
    if want == 0 {
        return (data, Vec::new());
    }
    // the range's coefficients, each splat cut or padded to `want`
    let rest: Vec<f32> = range
        .flat_map(|i| {
            let own = &splats.sh[i * have * 3..(i + 1) * have * 3];
            let keep = have.min(want) * 3;
            own[..keep]
                .iter()
                .copied()
                .chain(std::iter::repeat_n(0.0, (want * 3).saturating_sub(keep)))
        })
        .collect();
    (data, pack_sh(&rest, degree))
}

/// The splat material for `slots` splats in `parts` parts, bands at
/// `degree`, holding `data` (slot 0, the part matrices after the splats)
/// and `sh` (slot 2).
pub(crate) fn material_for(
    slots: usize,
    parts: usize,
    degree: u32,
    options: &SplatOptions,
    data: Vec<f32>,
    sh: Vec<f32>,
) -> ShaderMaterial {
    let mut m = ShaderMaterial::new(SPLAT_FRAGMENT_WGSL);
    m.vertex = Some(splat_vertex(0.0));
    m.data = vec![
        [
            slots as f32,
            degree as f32,
            SPLATS_PER_INSTANCE as f32,
            options.max_std_dev.clamp(0.5, 3.0),
        ],
        // The bands' stride in texels, and the number of parts.
        [
            options.opacity,
            options.max_screen_radius,
            (sh_stride(degree) / 4) as f32,
            parts as f32,
        ],
    ];
    // Slots 2 to 13 hold the edits; 14 the edge fade (`edge_fade`); 15 the
    // compute pass's flag and where its footprints start, in texels.
    m.data.resize(EDGE_FADE_SLOT, [0.0; 4]);
    m.data.push(edge_fade(options.max_std_dev));
    m.storage0 = data;
    m.storage1 = (0..slots).map(|i| i as f32).collect();
    let (records, len) = compute_layout(slots);
    let fits = (len as u64) * 4 <= options.max_storage_bytes
        && slots.div_ceil(256) <= 65_535
        && records / 4 + 4 * slots < 1 << 24;
    if options.gpu_sort && slots > 0 && fits {
        m.data.push([1.0, (records / 4) as f32, 0.0, 0.0]);
        m.storage1 = vec![0.0; len];
        m.compute = Some(Arc::new(splat_compute(slots)));
    }
    m.storage2 = sh;
    m.transparent = true;
    m.render_state.blending = Blending::Premultiplied;
    m.side = 2;
    // The shader decodes the trained (display-space) colours to linear and
    // `framebuffer_encode` encodes them back: tone mapping would change them.
    m.tone_mapped = false;
    m.render_state.depth_write = Some(false);
    // The shadow passes run the vertex stage, which casts each splat's core.
    m.shadow_vertex = options.cast_shadows;
    m.fallback_color = Color::new(0.5, 0.5, 0.5);
    m
}

/// The spherical-harmonic degree `material` draws — [`splat_material`]'s:
/// the splats' own, capped at [`SplatOptions::max_sh_degree`].
pub fn splat_sh_degree(material: &ShaderMaterial) -> u32 {
    material.data.first().map_or(0, |d| d[1] as u32)
}

/// `splats` as an object to add to a scene, and the sorter that keeps them in
/// order: call [`SplatSorter::update`] once a frame before rendering. Fails as
/// [`splat_material`] does.
///
/// The object is an [`InstancedMesh`] of [`SPLATS_PER_INSTANCE`] quads whose
/// corners all sit at the origin — the vertex stage places them — so it casts
/// no shadow and a raycast passes through it.
pub fn splat_object(
    splats: &GaussianSplats,
    options: &SplatOptions,
) -> Result<(Object3D, SplatSorter), SplatError> {
    splat_group(&[splats], options)
}

/// Several splat sets as one object, sorted together, so that sets placed
/// through one another interleave splat by splat — separate
/// [`splat_object`]s are each sorted alone and drawn one after another,
/// which is right only while they do not overlap on screen. Set `k` is part
/// `k`, placed within the object by [`SplatSorter::set_part_matrix`] (the
/// identity to begin with). Fails as [`splat_group_material`] does.
pub fn splat_group(
    sets: &[&GaussianSplats],
    options: &SplatOptions,
) -> Result<(Object3D, SplatSorter), SplatError> {
    let material = splat_group_material(sets, options)?;
    let sorter = SplatSorter::for_group(sets, &material);
    let n: usize = sets.iter().map(|s| s.len()).sum();
    let instances = n.div_ceil(SPLATS_PER_INSTANCE as usize);
    let mut mesh = InstancedMesh::from_arc(
        Arc::new(quads(SPLATS_PER_INSTANCE as usize)),
        Arc::new(Material::Shader(material)),
        instances,
    );
    // The instances are identities and never change: upload them once.
    mesh.instance_version = Some(0);
    let mut object = Object3D::instanced_mesh(mesh);
    object.name = "GaussianSplats".into();
    object.cast_shadow = options.cast_shadows;
    object.receive_shadow = false;
    Ok((object, sorter))
}

/// `count` quads, two triangles each, every corner at the origin: the vertex
/// stage reads which corner it is from its index.
pub(crate) fn quads(count: usize) -> BufferGeometry {
    let mut g = BufferGeometry::new();
    g.set_attribute(
        "position",
        BufferAttribute::new(vec![0.0; count * 4 * 3], 3),
    );
    let index = (0..count as u32)
        .flat_map(|q| [0, 1, 2, 0, 2, 3].map(|c| q * 4 + c))
        .collect();
    g.set_index(index);
    g
}

/// Keeps splats sorted back to front, by their depth along the camera's view
/// axis, and uploads the order.
///
/// Holds the splats' centres and a handle on their material's live storage,
/// so it reaches the material however many clones of it there are.
pub struct SplatSorter {
    material: ShaderMaterial,
    /// The centres and the radix sort over them (`threers-splat-sort`), one
    /// part per set of a group.
    sort: threers_splat_sort::DepthSort,
    /// Each part's matrix within the object.
    parts: Vec<Matrix4>,
    /// Where each part's splats end.
    ends: Vec<usize>,
    /// At most this many splats drawn ([`set_budget`](Self::set_budget)).
    budget: Option<usize>,
    /// The regions hidden or recoloured ([`set_edits`](Self::set_edits)).
    edits: Vec<SplatEdit>,
    /// Each splat's weight for the budget: opacity times its footprint's
    /// area (the scales' product to the 2/3).
    weights: Vec<f32>,
    /// What the last sort was for: for one part, the (normalised)
    /// object-space view axis — the order depends on nothing else, not on
    /// where along it the camera stands, nor on any move across it; for
    /// several, every part's plane, offsets and all, since a move changes
    /// how the parts' depths compare.
    last: Option<Vec<[f32; 4]>>,
    /// The material projects and sorts on the GPU ([`SplatOptions::gpu_sort`]):
    /// nothing to sort here.
    gpu: bool,
    /// A thread that sorts, when [`sort_in_background`](Self::sort_in_background)
    /// is on.
    #[cfg(not(target_arch = "wasm32"))]
    background: Option<Background>,
}

/// The sort thread's ends: planes to sort along in, orders out.
#[cfg(not(target_arch = "wasm32"))]
struct Background {
    todo: std::sync::mpsc::Sender<Vec<[f32; 4]>>,
    done: std::sync::mpsc::Receiver<Vec<f32>>,
    /// A sort is under way.
    busy: bool,
}

impl SplatSorter {
    /// A sorter for `splats` drawn with `material` — [`splat_material`]'s, or
    /// any clone of it.
    pub fn new(splats: &GaussianSplats, material: &ShaderMaterial) -> Self {
        Self::for_group(&[splats], material)
    }

    /// A sorter for the sets of a group drawn with `material` —
    /// [`splat_group_material`]'s for the same sets, or any clone of it.
    pub fn for_group(sets: &[&GaussianSplats], material: &ShaderMaterial) -> Self {
        let centres: Vec<[f32; 3]> = sets
            .iter()
            .flat_map(|s| s.positions.iter().copied())
            .collect();
        let mut sort = threers_splat_sort::DepthSort::new(&centres);
        let mut ends: Vec<usize> = sets
            .iter()
            .scan(0, |end, s| {
                *end += s.len();
                Some(*end)
            })
            .collect();
        if ends.is_empty() {
            ends.push(0);
        }
        sort.set_parts(&ends);
        let weights = sets
            .iter()
            .flat_map(|s| {
                s.opacities
                    .iter()
                    .zip(&s.scales)
                    .map(|(a, [x, y, z])| a * (x * y * z).abs().powf(2.0 / 3.0))
            })
            .collect();
        Self {
            gpu: material.compute.is_some(),
            material: material.clone(),
            sort,
            parts: vec![Matrix4::identity(); ends.len()],
            ends,
            budget: None,
            edits: Vec::new(),
            weights,
            last: None,
            #[cfg(not(target_arch = "wasm32"))]
            background: None,
        }
    }

    /// Sort on a thread of its own (`on`), so that [`update`](Self::update)
    /// never waits for a sort: it hands the new view over and draws with the
    /// newest order that has come back, a frame or so behind a turning
    /// camera. The first sort after turning it on is made in place, so
    /// nothing is drawn unsorted. A sorter with a budget still sorts in
    /// place. Not on the web, which has no threads here: sort in a Worker
    /// with [`DepthSort`](threers_splat_sort::DepthSort) instead.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn sort_in_background(&mut self, on: bool) {
        if !on {
            self.background = None;
            return;
        }
        if self.background.is_some() {
            return;
        }
        let (todo, jobs) = std::sync::mpsc::channel::<Vec<[f32; 4]>>();
        let (results, done) = std::sync::mpsc::channel::<Vec<f32>>();
        let mut sort = self.sort.clone();
        std::thread::Builder::new()
            .name("threers splat sort".into())
            .spawn(move || {
                while let Ok(mut planes) = jobs.recv() {
                    // Only the newest view matters.
                    while let Ok(p) = jobs.try_recv() {
                        planes = p;
                    }
                    sort.sort_planes(&planes);
                    let mut order = Vec::with_capacity(sort.len());
                    sort.order_f32(&mut order);
                    if results.send(order).is_err() {
                        break;
                    }
                }
            })
            .expect("a thread for the splat sort");
        self.background = Some(Background {
            todo,
            done,
            busy: false,
        });
        // The first order is made here, not a frame late.
        self.last = None;
    }

    /// Hide or recolour regions of the splats: up to [`MAX_SPLAT_EDITS`]
    /// edits, applied in order, each to the splats whose centres it covers.
    /// Replaces the edits before; an empty slice clears them. Seen by the
    /// next frame, at the cost of a uniform write; hidden splats are also
    /// passed over by [`raycast`](Self::raycast), and by a
    /// [`depth_object`](Self::depth_object).
    ///
    /// # Panics
    ///
    /// If there are more than [`MAX_SPLAT_EDITS`].
    pub fn set_edits(&mut self, edits: &[SplatEdit]) {
        assert!(
            edits.len() <= MAX_SPLAT_EDITS,
            "at most {MAX_SPLAT_EDITS} splat edits"
        );
        self.edits = edits.to_vec();
        write_edits(&self.material, edits);
    }

    /// How far each splat reaches, as [`SplatOptions::max_std_dev`] says,
    /// changed in place: a uniform write, seen by the next frame. Lowering it
    /// is the cheapest way to hold a frame rate (the splats are bound by the
    /// pixels they cover), and costs less detail than a lower resolution.
    pub fn set_max_std_dev(&mut self, max_std_dev: f32) {
        write_max_std_dev(&self.material, max_std_dev);
    }

    /// The edits [`set_edits`](Self::set_edits) last set.
    pub fn edits(&self) -> &[SplatEdit] {
        &self.edits
    }

    /// How much of splat `i`'s opacity the hiding edits leave, its centre
    /// at `p` in the object's space.
    fn kept(&self, p: Vector3) -> f32 {
        self.edits
            .iter()
            .filter(|e| e.action == SplatAction::Hide)
            .fold(1.0, |k, e| k * (1.0 - e.weight(p)))
    }

    /// Draw at most `budget` splats (`None`, the default, draws them all):
    /// at each sort, those that matter most from where the camera is —
    /// opacity times footprint, over distance squared, so near and solid
    /// before far and faint — still back to front. Holds the frame's cost
    /// to the budget on a large scene, at the price of a pass over every
    /// splat and a selection whenever the camera moves at all, not only
    /// when it turns.
    pub fn set_budget(&mut self, budget: Option<usize>) {
        self.budget = budget;
        self.last = None;
    }

    /// Whether the splats are projected and sorted on the GPU
    /// ([`SplatOptions::gpu_sort`]): then [`update`](Self::update) sorts
    /// nothing, [`set_order`](Self::set_order) is ignored, and a budget does
    /// not apply.
    pub fn sorted_on_gpu(&self) -> bool {
        self.gpu
    }

    /// How many parts (sets) the splats are in.
    pub fn parts(&self) -> usize {
        self.parts.len()
    }

    /// Where part `part` sits within the object: its splats are drawn, and
    /// sorted, through `matrix` and then the object's own world matrix.
    /// Uploads one matrix; the next [`update`](Self::update) sorts again.
    ///
    /// # Panics
    ///
    /// If there is no such part.
    pub fn set_part_matrix(&mut self, part: usize, matrix: &Matrix4) {
        assert!(part < self.parts.len(), "no part {part}");
        self.parts[part] = *matrix;
        self.last = None;
        let offset = (self.sort.len() + part) * STRIDE;
        self.material.set_storage_range(0, offset, &matrix.elements);
    }

    /// A twin of the splat object that writes depth: each splat's centre
    /// depth wherever its alpha reaches `threshold` (0.5 is the usual
    /// choice), so what reads the depth attachment afterwards — depth of
    /// field, SSAO, fog passes, a transparent mesh behind — sees the splats,
    /// which themselves never write it (they are blended back to front).
    ///
    /// Add it under the splat object, so it follows it, and it draws right
    /// after the splats: `scene.add_to(id, sorter.depth_object(0.5))`. It
    /// shares their storage and order. It costs a second pass over the
    /// splats, writes no colour, and discards in its fragment.
    pub fn depth_object(&self, threshold: f32) -> Object3D {
        let mut m = self.material.clone();
        // The threshold goes into the source: the uniform block is shared
        // with the splats once edits write it.
        let t = format!("{:?}", threshold.clamp(1.0 / 255.0, 1.0));
        m.fragment = SPLAT_DEPTH_FRAGMENT_WGSL.replace("SPLAT_FLOOR", &t);
        m.vertex = Some(splat_vertex(threshold.clamp(1.0 / 255.0, 1.0)));
        m.render_state.depth_write = Some(true);
        m.shadow_vertex = false;
        let instances = self.sort.len().div_ceil(SPLATS_PER_INSTANCE as usize);
        let mut mesh = InstancedMesh::from_arc(
            Arc::new(quads(SPLATS_PER_INSTANCE as usize)),
            Arc::new(Material::Shader(m)),
            instances,
        );
        mesh.instance_version = Some(0);
        let mut object = Object3D::instanced_mesh(mesh);
        object.name = "GaussianSplatsDepth".into();
        object.cast_shadow = false;
        object.receive_shadow = false;
        // after the splats, with which it shares a position
        object.render_order = 1;
        object
    }

    /// The nearest splat of object `id` that `ray` (in world space) passes
    /// through at `min_alpha` or more, as
    /// [`GaussianSplats::raycast`] finds it, through the object's world
    /// matrix and each part's own; `sets` are the splats the object was made
    /// from, in order. The distance and point are in world space.
    ///
    /// # Panics
    ///
    /// If `sets` are not the object's.
    pub fn raycast(
        &self,
        scene: &mut Scene,
        id: ObjectId,
        sets: &[&GaussianSplats],
        ray: &crate::math::Ray,
        min_alpha: f32,
    ) -> Option<super::SplatHit> {
        assert_eq!(sets.len(), self.parts.len(), "one set a part");
        scene.update_world();
        let world = scene.get(id)?.matrix_world;
        let mut best: Option<super::SplatHit> = None;
        let mut start = 0;
        for (part, set) in sets.iter().enumerate() {
            assert_eq!(start + set.len(), self.ends[part], "the object's own sets");
            let m = world.multiply(&self.parts[part]);
            let inv = m.invert();
            let o = ray.origin.apply_matrix4(&inv);
            let d = (ray.origin + ray.direction).apply_matrix4(&inv) - o;
            let part_m = self.parts[part];
            let hit = if self.edits.iter().any(|e| e.action == SplatAction::Hide) {
                set.raycast_scaled(o, d, min_alpha, |i| {
                    let [x, y, z] = set.positions[i];
                    self.kept(Vector3::new(x, y, z).apply_matrix4(&part_m))
                })
            } else {
                set.raycast(o, d, min_alpha)
            };
            if let Some(h) = hit {
                let point = h.point.apply_matrix4(&m);
                let distance = (point - ray.origin).length();
                if best.is_none_or(|b| distance < b.distance) {
                    best = Some(super::SplatHit {
                        index: start + h.index,
                        part,
                        distance,
                        point,
                        alpha: h.alpha,
                    });
                }
            }
            start = self.ends[part];
        }
        best
    }

    /// Part `part`'s matrix within the object.
    pub fn part_matrix(&self, part: usize) -> Matrix4 {
        self.parts[part]
    }

    /// Sort for `camera` viewing the splat object `id` in `scene`, updating
    /// the scene's world matrices first. Returns whether the order was
    /// re-sorted (and is uploaded with the next frame).
    pub fn update<C: Camera + ?Sized>(
        &mut self,
        scene: &mut Scene,
        id: ObjectId,
        camera: &C,
    ) -> bool {
        scene.update_world();
        let Some(object) = scene.get(id) else {
            return false;
        };
        let model_view = camera.view_matrix().multiply(&object.matrix_world);
        self.sort(&model_view)
    }

    /// The axis [`update`](Self::update) would sort along for `camera`
    /// viewing object `id`: the unit view direction in the splats' own
    /// space. For sorting elsewhere — on another thread, with
    /// [`threers_splat_sort::DepthSort`] over [`centres`](Self::centres) —
    /// and handing the order back with [`set_order`](Self::set_order). For a
    /// group of several parts, see [`view_planes`](Self::view_planes).
    pub fn view_axis<C: Camera + ?Sized>(
        scene: &mut Scene,
        id: ObjectId,
        camera: &C,
    ) -> Option<[f32; 3]> {
        scene.update_world();
        let object = scene.get(id)?;
        axis_of(&camera.view_matrix().multiply(&object.matrix_world))
    }

    /// The planes [`update`](Self::update) would sort a group's parts along
    /// for `camera` viewing object `id`, one a part: give them to
    /// [`DepthSort::sort_planes`](threers_splat_sort::DepthSort::sort_planes)
    /// over [`centres`](Self::centres) split at
    /// [`part_ends`](Self::part_ends), to sort elsewhere.
    pub fn view_planes<C: Camera + ?Sized>(
        &self,
        scene: &mut Scene,
        id: ObjectId,
        camera: &C,
    ) -> Option<Vec<[f32; 4]>> {
        scene.update_world();
        let object = scene.get(id)?;
        Some(self.planes(&camera.view_matrix().multiply(&object.matrix_world)))
    }

    /// Where each part's splats end in [`centres`](Self::centres).
    pub fn part_ends(&self) -> &[usize] {
        &self.ends
    }

    /// The splats' centres, as `x`, `y` and `z` columns.
    pub fn centres(&self) -> [&[f32]; 3] {
        self.sort.columns()
    }

    /// Draw in `order` (splat indices as floats, back to front), sorted
    /// elsewhere; ignored when [sorted on the GPU](Self::sorted_on_gpu). [`order`](Self::order) still reports this sorter's own last
    /// sort; the next [`update`](Self::update) sorts again whatever the view.
    ///
    /// # Panics
    ///
    /// If `order` does not hold one index per splat.
    pub fn set_order(&mut self, order: Vec<f32>) {
        assert_eq!(order.len(), self.sort.len(), "an order of the wrong length");
        // Sorted on the GPU: slot 1 is the compute pass's, order and all.
        if self.gpu {
            return;
        }
        self.last = None;
        self.material.set_storage(1, order);
    }

    /// Sort for the object-to-view matrix `model_view` (the camera's view
    /// matrix times the object's world matrix). Returns whether the view had
    /// changed since the last sort in a way that changes the order, and so
    /// the order was redone.
    pub fn sort(&mut self, model_view: &Matrix4) -> bool {
        if self.gpu {
            return false;
        }
        let n = self.sort.len();
        let budget = self.budget.filter(|&b| b < n);
        let mut key =
            if budget.is_none() && self.parts.len() == 1 && self.parts[0] == Matrix4::identity() {
                let Some(axis) = axis_of(model_view) else {
                    return false;
                };
                vec![[axis[0], axis[1], axis[2], 0.0]]
            } else {
                self.planes(model_view)
            };
        // With a budget, which splats are drawn depends on where the camera
        // is in each part: that is part of what the order is for.
        let eyes: Vec<[f32; 3]> = if budget.is_some() {
            self.parts
                .iter()
                .map(|m| {
                    let e = model_view.multiply(m).invert().elements;
                    [e[12], e[13], e[14]]
                })
                .collect()
        } else {
            Vec::new()
        };
        key.extend(eyes.iter().map(|e| [e[0], e[1], e[2], 1.0]));
        if key.iter().flatten().any(|v| !v.is_finite()) {
            return false;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if budget.is_none()
            && self.last.is_some()
            && let Some(bg) = &mut self.background
        {
            // Draw with the newest order back, and hand over a new view when
            // the thread is free.
            let mut changed = false;
            while let Ok(order) = bg.done.try_recv() {
                self.material.set_storage(1, order);
                bg.busy = false;
                changed = true;
            }
            if self.last.as_ref() != Some(&key) && !bg.busy && bg.todo.send(key.clone()).is_ok() {
                bg.busy = true;
                self.last = Some(key);
            }
            return changed;
        }
        if self.last.as_ref() == Some(&key) {
            return false;
        }
        // Ascending view-space z, which is negative in front of the camera:
        // farthest first.
        self.sort.sort_planes(&key[..self.parts.len()]);
        self.last = Some(key);
        let mut order = Vec::with_capacity(n);
        match budget {
            None => self.sort.order_f32(&mut order),
            Some(b) => {
                // Each splat's importance from here, and the b-th largest.
                let [x, y, z] = self.sort.columns();
                let mut importance = Vec::with_capacity(n);
                let mut start = 0;
                for (part, &end) in self.ends.iter().enumerate() {
                    let [ex, ey, ez] = eyes[part];
                    importance.extend((start..end).map(|i| {
                        let d2 = (x[i] - ex).powi(2) + (y[i] - ey).powi(2) + (z[i] - ez).powi(2);
                        self.weights[i] / d2.max(1e-12)
                    }));
                    start = end;
                }
                let mut ranked = importance.clone();
                let (_, &mut cut, _) = ranked.select_nth_unstable_by(b, |a, b| b.total_cmp(a));
                // The kept, back to front; ties at the cut taken from the back.
                order.extend(
                    self.sort
                        .order()
                        .iter()
                        .filter(|&&i| importance[i as usize] > cut)
                        .map(|&i| i as f32),
                );
                let ties = b.saturating_sub(order.len());
                if ties > 0 {
                    let mut tied: Vec<f32> = Vec::with_capacity(ties);
                    for &i in self.sort.order() {
                        if tied.len() == ties {
                            break;
                        }
                        if importance[i as usize] == cut {
                            tied.push(i as f32);
                        }
                    }
                    order.extend(tied);
                    // back to front again, by where each sits in the sort
                    let mut rank = vec![0u32; n];
                    for (k, &i) in self.sort.order().iter().enumerate() {
                        rank[i as usize] = k as u32;
                    }
                    order.sort_by_key(|&i| rank[i as usize]);
                }
                // The rest of the slots hold an index past the last splat,
                // which the vertex stage skips.
                order.resize(n, n as f32);
            }
        }
        self.material.set_storage(1, order);
        true
    }

    /// Row 2 of each part's model-view matrix: view-space z of a centre.
    fn planes(&self, model_view: &Matrix4) -> Vec<[f32; 4]> {
        self.parts
            .iter()
            .map(|m| {
                let e = model_view.multiply(m).elements;
                [e[2], e[6], e[10], e[14]]
            })
            .collect()
    }

    /// The last sort's order: every splat's index, back to front — all of
    /// them, whatever the budget left out of the drawing.
    pub fn order(&self) -> &[u32] {
        self.sort.order()
    }
}

/// Row 2 of `model_view`, normalised: view-space z of a centre `p` is that
/// row applied to it.
pub(crate) fn axis_of(model_view: &Matrix4) -> Option<[f32; 3]> {
    let e = &model_view.elements;
    let row = [e[2], e[6], e[10]];
    let len = row.iter().map(|v| v * v).sum::<f32>().sqrt();
    (len > 0.0 && len.is_finite()).then(|| row.map(|v| v / len))
}

/// The fragment: the Gaussian's falloff at this point of the quad, whose `uv`
/// is the offset from the centre in standard deviations along the
/// footprint's axes. Fog, tone mapping and encoding stay here rather than
/// in the vertex stage, though they are the same across a splat: most
/// splats cover fewer pixels than their quad has corners, and moving them
/// to the corners made a scene of small splats 20% slower.
///
/// The colour goes out premultiplied ([`Blending::Premultiplied`]) and
/// unclamped, so a splat brighter than white at partial alpha adds what the
/// reference rasteriser's float blend adds. `framebuffer_encode` would clamp
/// it, so it only says which space the target blends in: encoded (an 8-bit
/// canvas the shader encodes for) or linear (a float target, or one that
/// encodes on write).
pub(crate) const SPLAT_FRAGMENT_WGSL: &str = crate::wgsl!(
    r#"
fn splat_srgb_encode(c : vec3<f32>) -> vec3<f32> {
    let lo = c * 12.92;
    let hi = pow(c, vec3<f32>(1.0 / 2.4)) * 1.055 - vec3<f32>(0.055);
    return select(hi, lo, c <= vec3<f32>(0.0031308));
}

@fragment
fn fs_main(in : VsOut) -> @location(0) vec4<f32> {
    // The Gaussian, faded to nothing at the quad's edge when it is cut short
    // of three deviations (`edge_fade`).
    let peak = in.vertex_color.a;
    let fade = max(peak * u_data.data[14].x - u_data.data[14].y, 0.0);
    var a = min((peak + fade) * exp(-0.5 * dot(in.uv, in.uv)) - fade, 0.99);
    // Below one step of an 8-bit target it would change nothing; written as
    // zero rather than discarded, which is far cheaper under MSAA.
    a = select(0.0, a, a >= 1.0 / 255.0);
    let linear = max(apply_tone_mapping(apply_fog(in.vertex_color.rgb, in.view_z)), vec3<f32>(0.0));
    let encoded = framebuffer_encode(vec3<f32>(0.5)).x > 0.6;
    let rgb = select(linear, splat_srgb_encode(linear), encoded);
    return vec4<f32>(rgb * a, a);
}
"#
);

/// The fragment of [`SplatSorter::depth_object`]: nothing below the
/// threshold (`SPLAT_FLOOR`, replaced with it), and where a splat reaches
/// it, depth and a colour the premultiplied blend leaves the target as it
/// was. (Not a
/// `colorWrite: false` draw, which WebGL2 turns into a black frame.)
pub(crate) const SPLAT_DEPTH_FRAGMENT_WGSL: &str = crate::wgsl!(
    r#"
@fragment
fn fs_main(in : VsOut) -> @location(0) vec4<f32> {
    let a = in.vertex_color.a * exp(-0.5 * dot(in.uv, in.uv));
    if (a < SPLAT_FLOOR) {
        discard;
    }
    return vec4<f32>(0.0);
}
"#
);

/// Splats a radix-sort workgroup takes: 256 threads, two each.
const SORT_TILE: usize = 512;

/// Where the compute pass's data lies in storage slot 1, in floats, for `n`
/// splats: the order (`n`), a header (16: the count of splats in view), the
/// footprints (16 a splat), the sort's keys and values twice over (`n`
/// each), and its histograms (256 a tile). Returns the footprints' start and
/// the whole length.
pub(crate) fn compute_layout(n: usize) -> (usize, usize) {
    let header = n.next_multiple_of(4);
    let records = header + 16;
    let hist = records + 16 * n + 4 * n;
    (records, hist + 256 * n.div_ceil(SORT_TILE).max(1))
}

/// The compute stage of a projected splat material: `splat_footprint` once a
/// splat into slot 1, then a stable radix sort by depth on the GPU, those in
/// view first (see `compute_layout`).
fn splat_compute(n: usize) -> crate::materials::ShaderCompute {
    use crate::materials::{ComputePass, ShaderCompute};
    static SOURCE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let source = SOURCE.get_or_init(|| {
        let helpers = SPLAT_VERTEX_WGSL
            .split("@vertex")
            .next()
            .expect("the vertex source");
        let mut src = String::from(SPLAT_COMPUTE_WGSL);
        src.push_str(helpers);
        // Four digit passes, each from one pair of key and value buffers into
        // the other.
        for p in 0..4 {
            let (from, to) = if p % 2 == 0 { (0, 2) } else { (2, 0) };
            src.push_str(&format!(
                "@compute @workgroup_size(256)\n\
                 fn splat_hist{p}(@builtin(local_invocation_index) lid : u32, \
                 @builtin(workgroup_id) wg : vec3<u32>) {{\n    \
                 radix_hist(lid, wg.x, {shift}u, sort_buf({from}u));\n}}\n\
                 @compute @workgroup_size(256)\n\
                 fn splat_scatter{p}(@builtin(local_invocation_index) lid : u32, \
                 @builtin(workgroup_id) wg : vec3<u32>) {{\n    \
                 radix_scatter(lid, wg.x, {shift}u, sort_buf({from}u), sort_buf({fv}u), \
                 sort_buf({to}u), sort_buf({tv}u));\n}}\n",
                shift = p * 8,
                fv = from + 1,
                tv = to + 1,
            ));
        }
        src
    });
    let per_splat = n.div_ceil(256) as u32;
    let tiles = n.div_ceil(SORT_TILE).max(1) as u32;
    let pass = |entry: &str, x: u32| ComputePass {
        entry: entry.into(),
        workgroups: [x, 1, 1],
    };
    let mut passes = vec![pass("splat_clear", 1), pass("splat_project", per_splat)];
    for p in 0..4 {
        passes.push(pass(&format!("splat_hist{p}"), tiles));
        passes.push(pass("splat_scan", 1));
        passes.push(pass(&format!("splat_scatter{p}"), tiles));
    }
    passes.push(pass("splat_finish", per_splat));
    // TEMPORARY profiling: keep only the passes whose entries start with one
    // of the comma-separated prefixes in THREERS_SPLAT_PASSES.
    if let Ok(keep) = std::env::var("THREERS_SPLAT_PASSES") {
        passes.retain(|p| keep.split(',').any(|k| p.entry.starts_with(k)));
    }
    ShaderCompute {
        source: source.clone(),
        passes,
        // A still camera leaves the order and footprints as they were.
        on_change: true,
    }
}

/// The compute stage's own half; `splat_footprint` and its helpers follow it
/// (`splat_compute`). Slot 1 is words, atomic for the count: floats go in as
/// their bits.
pub(crate) const SPLAT_COMPUTE_WGSL: &str = crate::wgsl!(
    r#"
@group(1) @binding(2) var<storage, read_write> c_s0 : array<f32>;
@group(1) @binding(3) var<storage, read_write> c_s1 : array<atomic<u32>>;
@group(1) @binding(4) var<storage, read_write> c_s2 : array<f32>;
// Slot 1 again, as plain words: atomics only for the count and histograms.
@group(1) @binding(5) var<storage, read_write> p_s1 : array<u32>;

fn s0x4(t : u32) -> vec4<f32> {
    let i = t * 4u;
    return vec4<f32>(c_s0[i], c_s0[i + 1u], c_s0[i + 2u], c_s0[i + 3u]);
}
fn s2x4(t : u32) -> vec4<f32> {
    let i = t * 4u;
    return vec4<f32>(c_s2[i], c_s2[i + 1u], c_s2[i + 2u], c_s2[i + 3u]);
}

const SORT_WG : u32 = 256u;
const SORT_TILE : u32 = 512u;

fn n_splats() -> u32 { return u32(u_data.data[0].x); }
fn header() -> u32 { return (n_splats() + 3u) & ~3u; }
fn records() -> u32 { return header() + 16u; }
// Key and value buffers: 0 and 1, then 2 and 3.
fn sort_buf(k : u32) -> u32 { return records() + 16u * n_splats() + k * n_splats(); }
fn hist() -> u32 { return records() + 20u * n_splats(); }
fn tiles() -> u32 { return max((n_splats() + SORT_TILE - 1u) / SORT_TILE, 1u); }
fn ld(i : u32) -> u32 { return p_s1[i]; }
fn st(i : u32, v : u32) { p_s1[i] = v; }
fn stf(i : u32, v : f32) { p_s1[i] = bitcast<u32>(v); }
fn ld_atomic(i : u32) -> u32 { return atomicLoad(&c_s1[i]); }

@compute @workgroup_size(1)
fn splat_clear() {
    atomicStore(&c_s1[header()], 0u);
}

// Each splat's footprint, and its key for the sort: the farthest first, and
// those out of view after all the rest. Every splat is sorted, from their
// own order, so that equal depths keep it (as the CPU's sort keeps it): an
// append in view would leave ties to whichever thread came first, and
// coplanar splats would trade places from frame to frame.
@compute @workgroup_size(256)
fn splat_project(@builtin(global_invocation_id) g : vec3<u32>) {
    let n = n_splats();
    let i = g.x;
    if (i >= n) {
        return;
    }
    st(sort_buf(1u) + i, i);
    let f = splat_footprint(i, n, 1.0 / 255.0);
    if (!f.ok) {
        st(sort_buf(0u) + i, 0xffffffffu);
        return;
    }
    let r = records() + i * 16u;
    stf(r, f.clip.x); stf(r + 1u, f.clip.y); stf(r + 2u, f.clip.z); stf(r + 3u, f.clip.w);
    stf(r + 4u, f.axes.x); stf(r + 5u, f.axes.y); stf(r + 6u, f.axes.z); stf(r + 7u, f.axes.w);
    stf(r + 8u, f.uvs.x); stf(r + 9u, f.uvs.y); stf(r + 10u, f.view_z); stf(r + 11u, f.alpha);
    stf(r + 12u, f.rgb.x); stf(r + 13u, f.rgb.y); stf(r + 14u, f.rgb.z);
    atomicAdd(&c_s1[header()], 1u);
    // A positive float's bits rise with it: the complement puts far first,
    // below the key of those out of view.
    st(sort_buf(0u) + i, 0xffffffffu - bitcast<u32>(max(f.view_z, 1e-30)));
}

var<workgroup> wg_hist : array<atomic<u32>, 256>;
var<workgroup> wg_masks : array<atomic<u32>, 2048>;
var<workgroup> wg_base : array<u32, 256>;
var<workgroup> wg_run : array<u32, 256>;
var<workgroup> wg_sums : array<u32, 256>;
var<workgroup> wg_keys : array<u32, 512>;
var<workgroup> wg_vals : array<u32, 512>;

// How many keys of each digit tile `tile` holds, into the histograms, digit
// by digit (digit d of tile t at d · tiles + t).
fn radix_hist(lid : u32, tile : u32, shift : u32, keys : u32) {
    atomicStore(&wg_hist[lid], 0u);
    workgroupBarrier();
    let count = n_splats();
    for (var r = 0u; r < 2u; r = r + 1u) {
        let e = tile * SORT_TILE + r * SORT_WG + lid;
        if (e < count) {
            atomicAdd(&wg_hist[(ld(keys + e) >> shift) & 255u], 1u);
        }
    }
    workgroupBarrier();
    st(hist() + lid * tiles() + tile, atomicLoad(&wg_hist[lid]));
}

// The histograms to where each digit of each tile starts: an exclusive sum
// in digit-major order, one workgroup, a digit a thread.
@compute @workgroup_size(256)
fn splat_scan(@builtin(local_invocation_index) lid : u32) {
    let t = tiles();
    let row = hist() + lid * t;
    var sum = 0u;
    for (var b = 0u; b < t; b = b + 1u) {
        sum = sum + ld(row + b);
    }
    wg_sums[lid] = sum;
    workgroupBarrier();
    for (var o = 1u; o < 256u; o = o * 2u) {
        var v = 0u;
        if (lid >= o) {
            v = wg_sums[lid - o];
        }
        workgroupBarrier();
        wg_sums[lid] = wg_sums[lid] + v;
        workgroupBarrier();
    }
    var run = wg_sums[lid] - sum;
    for (var b = 0u; b < t; b = b + 1u) {
        let h = ld(row + b);
        st(row + b, run);
        run = run + h;
    }
}

// Tile `tile`'s keys and values to where their digit says, in their order.
// Each key's rank among the tile's keys of its digit comes from bit masks of
// who holds which digit, 256 keys at a time; the tile is then laid out by
// digit in workgroup memory and written out in that order, so that the keys
// of one digit go to consecutive places rather than each to its own.
fn radix_scatter(lid : u32, tile : u32, shift : u32, keys : u32, vals : u32, to_keys : u32, to_vals : u32) {
    let count = n_splats();
    let start = tile * SORT_TILE;
    let in_tile = min(SORT_TILE, max(count, start) - start);
    wg_base[lid] = ld(hist() + lid * tiles() + tile);
    wg_run[lid] = 0u;
    for (var w = 0u; w < 8u; w = w + 1u) {
        atomicStore(&wg_masks[lid * 8u + w], 0u);
    }
    workgroupBarrier();
    let word = lid / 32u;
    let bit = 1u << (lid % 32u);
    var key : array<u32, 2>;
    var val : array<u32, 2>;
    var rank : array<u32, 2>;
    for (var r = 0u; r < 2u; r = r + 1u) {
        let i = r * SORT_WG + lid;
        let valid = i < in_tile;
        var d = 0u;
        if (valid) {
            key[r] = ld(keys + start + i);
            val[r] = ld(vals + start + i);
            d = (key[r] >> shift) & 255u;
            atomicOr(&wg_masks[d * 8u + word], bit);
        }
        workgroupBarrier();
        if (valid) {
            var k = countOneBits(atomicLoad(&wg_masks[d * 8u + word]) & (bit - 1u));
            for (var w = 0u; w < word; w = w + 1u) {
                k = k + countOneBits(atomicLoad(&wg_masks[d * 8u + w]));
            }
            rank[r] = wg_run[d] + k;
        }
        workgroupBarrier();
        var total = 0u;
        for (var w = 0u; w < 8u; w = w + 1u) {
            total = total + countOneBits(atomicLoad(&wg_masks[lid * 8u + w]));
            atomicStore(&wg_masks[lid * 8u + w], 0u);
        }
        wg_run[lid] = wg_run[lid] + total;
        workgroupBarrier();
    }
    // Where each digit starts within the tile: an exclusive sum of its counts.
    let mine = wg_run[lid];
    wg_sums[lid] = mine;
    workgroupBarrier();
    for (var o = 1u; o < 256u; o = o * 2u) {
        var v = 0u;
        if (lid >= o) {
            v = wg_sums[lid - o];
        }
        workgroupBarrier();
        wg_sums[lid] = wg_sums[lid] + v;
        workgroupBarrier();
    }
    wg_run[lid] = wg_sums[lid] - mine;
    workgroupBarrier();
    for (var r = 0u; r < 2u; r = r + 1u) {
        if (r * SORT_WG + lid < in_tile) {
            let at = wg_run[(key[r] >> shift) & 255u] + rank[r];
            wg_keys[at] = key[r];
            wg_vals[at] = val[r];
        }
    }
    workgroupBarrier();
    for (var r = 0u; r < 2u; r = r + 1u) {
        let i = r * SORT_WG + lid;
        if (i < in_tile) {
            let k = wg_keys[i];
            let d = (k >> shift) & 255u;
            let pos = wg_base[d] + i - wg_run[d];
            st(to_keys + pos, k);
            st(to_vals + pos, wg_vals[i]);
        }
    }
}

// The order the vertex stage reads: the sorted splats, then past the last
// splat for the slots beyond those in view.
@compute @workgroup_size(256)
fn splat_finish(@builtin(global_invocation_id) g : vec3<u32>) {
    let n = n_splats();
    let s = g.x;
    if (s >= n) {
        return;
    }
    var v = f32(n);
    if (s < ld_atomic(header())) {
        v = f32(ld(sort_buf(1u) + s));
    }
    stf(s, v);
}
"#
);

/// [`SPLAT_VERTEX_WGSL`] with its floor: 0 for the splats (1/255), the
/// threshold for the depth twin.
fn splat_vertex(floor: f32) -> String {
    SPLAT_VERTEX_WGSL.replace("SPLAT_FLOOR", &format!("{floor:?}"))
}

/// The vertex stage: one quad corner of one splat, projected as the
/// reference rasteriser projects it. `SPLAT_FLOOR` stands for the faintest
/// alpha drawn ([`splat_vertex`]).
pub(crate) const SPLAT_VERTEX_WGSL: &str = crate::wgsl!(
    r#"
// Coefficient k of the splat whose packed bands start at `base`: bytes
// r, g, b of an exact integer, over -m..=m with m the float at `base`. The
// float is converted as it is: adding 0.5 to round it, as this once did,
// cannot be represented past 2^23 and rounds to even — off by one in blue,
// and at blue 255 a carry that turned green and blue to their opposites.
fn splat_sh_k(packed : f32, m : f32) -> vec3<f32> {
    let v = u32(packed);
    let q = vec3<f32>(f32(v >> 16u), f32((v >> 8u) & 255u), f32(v & 255u));
    return (q - vec3<f32>(127.5)) * (m / 127.5);
}

// The bands above 0 towards the unit object-space direction `d`, as the
// reference rasteriser's computeColorFromSH has them. Splat `idx`'s bands
// are `stride` texels of slot 2: the scale m, then the coefficients.
fn splat_sh(idx : u32, degree : u32, stride : u32, d : vec3<f32>) -> vec3<f32> {
    let b = idx * stride;
    let x = d.x;
    let y = d.y;
    let z = d.z;
    let t0 = s2x4(b);
    let m = t0.x;
    var c = 0.48860251 * (-y * splat_sh_k(t0.y, m) + z * splat_sh_k(t0.z, m) - x * splat_sh_k(t0.w, m));
    if (degree >= 2u) {
        let t1 = s2x4(b + 1u);
        let t2 = s2x4(b + 2u);
        let xx = x * x;
        let yy = y * y;
        let zz = z * z;
        c = c + 1.09254843 * x * y * splat_sh_k(t1.x, m)
            - 1.09254843 * y * z * splat_sh_k(t1.y, m)
            + 0.31539157 * (2.0 * zz - xx - yy) * splat_sh_k(t1.z, m)
            - 1.09254843 * x * z * splat_sh_k(t1.w, m)
            + 0.54627421 * (xx - yy) * splat_sh_k(t2.x, m);
        if (degree >= 3u) {
            let t3 = s2x4(b + 3u);
            c = c - 0.59004359 * y * (3.0 * xx - yy) * splat_sh_k(t2.y, m)
                + 2.89061144 * x * y * z * splat_sh_k(t2.z, m)
                - 0.45704580 * y * (4.0 * zz - xx - yy) * splat_sh_k(t2.w, m)
                + 0.37317633 * z * (2.0 * zz - 3.0 * xx - 3.0 * yy) * splat_sh_k(t3.x, m)
                - 0.45704580 * x * (4.0 * zz - xx - yy) * splat_sh_k(t3.y, m)
                + 1.44530572 * z * (xx - yy) * splat_sh_k(t3.z, m)
                - 0.59004359 * x * (xx - 3.0 * yy) * splat_sh_k(t3.w, m);
        }
    }
    return c;
}

// How much edit `k` (three slots from 2) applies at `p`: its shape's signed
// distance, negated outside, ramped over its softness (`SplatEdit::weight`).
fn splat_edit_weight(k : u32, p : vec3<f32>) -> f32 {
    let a = u_data.data[2u + 3u * k];
    let b = u_data.data[3u + 3u * k];
    var d : f32;
    if (abs(a.w) < 1.5) {
        d = length(p - a.xyz) - b.x;
    } else {
        let q = abs(p - a.xyz) - b.xyz;
        d = length(max(q, vec3<f32>(0.0))) + min(max(q.x, max(q.y, q.z)), 0.0);
    }
    if (a.w < 0.0) {
        d = -d;
    }
    if (b.w > 0.0) {
        return clamp(0.5 - d / b.w, 0.0, 1.0);
    }
    return select(0.0, 1.0, d <= 0.0);
}

// What the hiding edits leave of `alpha`, the splat's centre at `obj`.
fn splat_hidden(alpha : f32, obj : vec3<f32>) -> f32 {
    var a = alpha;
    for (var k = 0u; k < 4u; k = k + 1u) {
        if (u_data.data[2u + 3u * k].w != 0.0 && u_data.data[4u + 3u * k].w < 0.0) {
            a = a * (1.0 - splat_edit_weight(k, obj));
        }
    }
    return a;
}

// Whether this is a shadow pass: `frame.view_proj` not `projection × view`
// by more than a thousandth of its largest element.
fn splat_in_shadow_pass() -> bool {
    let pv = frame.projection * frame.view;
    var d = 0.0;
    var n = 0.0;
    for (var c = 0u; c < 4u; c = c + 1u) {
        let a = abs(pv[c] - frame.view_proj[c]);
        let m = abs(frame.view_proj[c]);
        d = max(d, max(max(a.x, a.y), max(a.z, a.w)));
        n = max(n, max(max(m.x, m.y), max(m.z, m.w)));
    }
    return d > 1e-3 * n;
}

// A shadow pass's corner: the light's `view_proj` (in `frame.view_proj`, the
// camera's `view` and `projection` left as they were) projects the centre
// to `lc` and, through its Jacobian at the centre (perspective or not),
// the world covariance `cw` to a footprint in NDC. Only the solid core casts
// — where the opacity reaches a half — as a quad a little inside it, since
// no fragment runs to round the corners off.
fn splat_shadow_corner(lc : vec4<f32>, cw : mat3x3<f32>, alpha : f32, vid : u32) -> vec4<f32> {
    let off = vec4<f32>(2.0, 2.0, 2.0, 1.0);
    let core2 = 2.0 * log(min(alpha, 0.99) / 0.5);
    if (lc.w <= 0.0 || core2 <= 0.0) {
        return off;
    }
    let ndc = lc.xy / lc.w;
    let m = frame.view_proj;
    let rx = vec3<f32>(m[0].x, m[1].x, m[2].x);
    let ry = vec3<f32>(m[0].y, m[1].y, m[2].y);
    let rw = vec3<f32>(m[0].w, m[1].w, m[2].w);
    let j0 = (rx - ndc.x * rw) / lc.w;
    let j1 = (ry - ndc.y * rw) / lc.w;
    let a = dot(j0, cw * j0);
    let b = dot(j0, cw * j1);
    let c = dot(j1, cw * j1);
    let mid = 0.5 * (a + c);
    let rad = length(vec2<f32>(0.5 * (a - c), b));
    let l1 = mid + rad;
    let l2 = max(mid - rad, 0.0);
    var e1 = select(vec2<f32>(b, l1 - a), vec2<f32>(l1 - c, b), a >= c);
    let e1_len = length(e1);
    e1 = select(vec2<f32>(1.0, 0.0), e1 / e1_len, e1_len > 1e-20);
    let e2 = vec2<f32>(-e1.y, e1.x);
    let reach = 0.85 * sqrt(core2);
    let k = vid & 3u;
    let corner = vec2<f32>(select(-1.0, 1.0, k == 1u || k == 2u), select(-1.0, 1.0, k >= 2u));
    let px = e1 * (corner.x * reach * sqrt(l1)) + e2 * (corner.y * reach * sqrt(l2));
    return lc + vec4<f32>(px * lc.w, 0.0, 0.0);
}

fn splat_inverse3(m : mat3x3<f32>) -> mat3x3<f32> {
    let c0 = cross(m[1], m[2]);
    let c1 = cross(m[2], m[0]);
    let c2 = cross(m[0], m[1]);
    return transpose(mat3x3<f32>(c0, c1, c2)) * (1.0 / dot(m[0], c0));
}

fn splat_srgb_decode(c : vec3<f32>) -> vec3<f32> {
    let lo = c / 12.92;
    let hi = pow((c + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, c <= vec3<f32>(0.04045));
}

// A splat's footprint for the camera of the frame: what one corner of its
// quad needs, worked out once — per corner in the vertex stage, or once a
// splat in the compute pass (`SPLAT_COMPUTE_WGSL`) that the vertex stage then
// reads. `ok` false for a splat not drawn. `axes` holds the quad's two half
// axes in pixels, `uvs` how many deviations each reaches.
struct SplatFoot {
    clip : vec4<f32>,
    axes : vec4<f32>,
    rgb : vec3<f32>,
    alpha : f32,
    uvs : vec2<f32>,
    view_z : f32,
    ok : bool,
}

fn splat_footprint(idx : u32, count : u32, floor : f32) -> SplatFoot {
    var f : SplatFoot;
    f.ok = false;
    let p0 = s0x4(idx * 4u);
    let p1 = s0x4(idx * 4u + 1u);
    let p2 = s0x4(idx * 4u + 2u);
    let p3 = s0x4(idx * 4u + 3u);
    // A group's part: its matrix after the last splat, one splat's stride.
    var part_m = mat4x4<f32>(
        vec4<f32>(1.0, 0.0, 0.0, 0.0), vec4<f32>(0.0, 1.0, 0.0, 0.0),
        vec4<f32>(0.0, 0.0, 1.0, 0.0), vec4<f32>(0.0, 0.0, 0.0, 1.0));
    if (u_data.data[1].w > 1.5) {
        let base = (count + u32(p3.y)) * 4u;
        part_m = mat4x4<f32>(s0x4(base), s0x4(base + 1u), s0x4(base + 2u), s0x4(base + 3u));
    }
    let model = mesh.model * part_m;
    let local = p0.xyz;
    // Where the edits look: the object's own space.
    let obj = (part_m * vec4<f32>(local, 1.0)).xyz;
    let world = model * vec4<f32>(local, 1.0);
    let view = frame.view * world;
    let clip = frame.projection * view;
    if (clip.w <= 0.0) {
        return f;
    }
    // Centres well off screen are skipped, as the reference does.
    let ndc = clip.xy / clip.w;
    if (abs(ndc.x) > 1.3 || abs(ndc.y) > 1.3) {
        return f;
    }

    // The covariance into view space, then through the projection's local
    // affine approximation (its Jacobian) to pixels.
    let sigma = mat3x3<f32>(
        vec3<f32>(p1.x, p1.y, p1.z),
        vec3<f32>(p1.y, p1.w, p2.x),
        vec3<f32>(p1.z, p2.x, p2.y));
    let m3 = mat3x3<f32>(model[0].xyz, model[1].xyz, model[2].xyz);
    let v3 = mat3x3<f32>(frame.view[0].xyz, frame.view[1].xyz, frame.view[2].xyz);
    let w = v3 * m3;
    let cv = w * sigma * transpose(w);
    let fx = frame.projection[0][0] * 0.5 * frame.viewport_size.x;
    let fy = frame.projection[1][1] * 0.5 * frame.viewport_size.y;
    var j0 = vec3<f32>(fx, 0.0, 0.0);
    var j1 = vec3<f32>(0.0, fy, 0.0);
    if (frame.projection[3][3] < 0.5) {
        // Perspective. The point is held inside 1.3 times the frustum, as the
        // reference holds it, so a splat at the edge does not stretch without
        // bound.
        let d = -view.z;
        let lx = 1.3 / frame.projection[0][0];
        let ly = 1.3 / frame.projection[1][1];
        let tx = clamp(view.x / d, -lx, lx) * d;
        let ty = clamp(view.y / d, -ly, ly) * d;
        j0 = vec3<f32>(fx / d, 0.0, fx * tx / (d * d));
        j1 = vec3<f32>(0.0, fy / d, fy * ty / (d * d));
    }
    let a0 = dot(j0, cv * j0);
    let bb = dot(j0, cv * j1);
    let c0 = dot(j1, cv * j1);
    // The low-pass: every footprint at least a third of a pixel across.
    let a = a0 + 0.3;
    let c = c0 + 0.3;
    var alpha = p0.w * u_data.data[1].x;
    if (p3.z > 0.5) {
        alpha = alpha * sqrt(max(a0 * c0 - bb * bb, 0.0) / (a * c - bb * bb));
    }
    // Hiding edits.
    alpha = splat_hidden(alpha, obj);
    // The fragment writes nothing below `floor` (1/255; the depth twin's
    // threshold): past r standard deviations, with alpha·exp(-r²/2) at that
    // floor, there is nothing to draw. A faint splat gets a smaller quad
    // than three deviations, and one that never reaches the floor none.
    let reach2 = 2.0 * log(min(alpha, 0.99) / floor);
    if (reach2 <= 0.0) {
        return f;
    }
    let reach = min(select(3.0, u_data.data[0].w, u_data.data[0].w > 0.0), sqrt(reach2));

    // The footprint's axes: the 2x2 covariance's eigenvectors.
    let mid = 0.5 * (a + c);
    let rad = length(vec2<f32>(0.5 * (a - c), bb));
    let l1 = mid + rad;
    let l2 = max(mid - rad, 1e-4);
    var e1 = select(vec2<f32>(bb, l1 - a), vec2<f32>(l1 - c, bb), a >= c);
    let e1_len = length(e1);
    e1 = select(vec2<f32>(1.0, 0.0), e1 / e1_len, e1_len > 1e-12);
    let e2 = vec2<f32>(-e1.y, e1.x);
    // `max_std_dev` deviations at most, within the screen-radius guard.
    let r1 = min(reach * sqrt(l1), u_data.data[1].y);
    let r2 = min(reach * sqrt(l2), u_data.data[1].y);

    var rgb = vec3<f32>(p2.z, p2.w, p3.x);
    let degree = u32(u_data.data[0].y);
    if (degree > 0u) {
        // From the camera to the splat, in the frame the splats were trained
        // in: the object's own.
        let eye = splat_inverse3(m3) * (frame.camera_position.xyz - model[3].xyz);
        rgb = rgb + splat_sh(idx, degree, u32(u_data.data[1].z), normalize(local - eye));
    }
    // Tinting edits, on the display-space colour as trained.
    for (var k = 0u; k < 4u; k = k + 1u) {
        let t = u_data.data[4u + 3u * k];
        if (u_data.data[2u + 3u * k].w != 0.0 && t.w > 0.0) {
            rgb = mix(rgb, t.rgb, t.w * splat_edit_weight(k, obj));
        }
    }
    f.clip = clip;
    f.axes = vec4<f32>(e1 * r1, e2 * r2);
    f.uvs = vec2<f32>(r1 / sqrt(l1), r2 / sqrt(l2));
    // Clamped below only: past 1 is kept, as the reference keeps it, for the
    // premultiplied blend to add.
    f.rgb = splat_srgb_decode(max(rgb, vec3<f32>(0.0)));
    f.alpha = alpha;
    f.view_z = -view.z;
    f.ok = true;
    return f;
}

@vertex
fn vs_custom(in : InstancedCustomIn, @builtin(vertex_index) vid : u32,
             @builtin(instance_index) iid : u32) -> VsOut {
    var out : VsOut;
    // Outside the clip volume on every axis: what a skipped splat returns.
    out.clip_pos = vec4<f32>(2.0, 2.0, 2.0, 1.0);
    let count = u32(u_data.data[0].x);
    let slot = iid * u32(u_data.data[0].z) + vid / 4u;
    if (slot >= count) {
        return out;
    }
    let shadow = splat_in_shadow_pass();
    // Projected by the compute pass (`data[15].x`): the order and each
    // splat's footprint are in slot 1. Its order holds only what the camera
    // sees, so a shadow pass takes every splat, in any order, as it comes.
    let projected = u_data.data[15].x > 0.5;
    // An exact integer below 2^24, converted as it is (see `splat_sh_k`).
    let idx = select(u32(s1(slot)), slot, projected && shadow);
    // Past the last splat: a slot a budget, or the compute pass, left empty.
    if (idx >= count) {
        return out;
    }
    let k = vid & 3u;
    let corner = vec2<f32>(select(-1.0, 1.0, k == 1u || k == 2u), select(-1.0, 1.0, k >= 2u));
    if (shadow) {
        let p0 = s0x4(idx * 4u);
        let p1 = s0x4(idx * 4u + 1u);
        let p2 = s0x4(idx * 4u + 2u);
        let p3 = s0x4(idx * 4u + 3u);
        var part_m = mat4x4<f32>(
            vec4<f32>(1.0, 0.0, 0.0, 0.0), vec4<f32>(0.0, 1.0, 0.0, 0.0),
            vec4<f32>(0.0, 0.0, 1.0, 0.0), vec4<f32>(0.0, 0.0, 0.0, 1.0));
        if (u_data.data[1].w > 1.5) {
            let base = (count + u32(p3.y)) * 4u;
            part_m = mat4x4<f32>(s0x4(base), s0x4(base + 1u), s0x4(base + 2u), s0x4(base + 3u));
        }
        let model = mesh.model * part_m;
        let obj = (part_m * vec4<f32>(p0.xyz, 1.0)).xyz;
        let lc = frame.view_proj * (model * vec4<f32>(p0.xyz, 1.0));
        let sigma_l = mat3x3<f32>(
            vec3<f32>(p1.x, p1.y, p1.z),
            vec3<f32>(p1.y, p1.w, p2.x),
            vec3<f32>(p1.z, p2.x, p2.y));
        let ml = mat3x3<f32>(model[0].xyz, model[1].xyz, model[2].xyz);
        let alpha_l = splat_hidden(p0.w * u_data.data[1].x, obj);
        out.clip_pos = splat_shadow_corner(lc, ml * sigma_l * transpose(ml), alpha_l, vid);
        out.clip_zw = out.clip_pos.zw;
        return out;
    }
    var f : SplatFoot;
    if (projected) {
        // Four texels a splat after the order and its header.
        let rb = u32(u_data.data[15].y) + idx * 4u;
        let r0 = s1x4(rb);
        let r1 = s1x4(rb + 1u);
        let r2 = s1x4(rb + 2u);
        let r3 = s1x4(rb + 3u);
        f.clip = r0;
        f.axes = r1;
        f.uvs = r2.xy;
        f.view_z = r2.z;
        f.alpha = r2.w;
        f.rgb = r3.xyz;
        // The depth twin's floor is higher than the one projected for: past
        // it, the fragment discards.
    } else {
        f = splat_footprint(idx, count, select(1.0 / 255.0, SPLAT_FLOOR, SPLAT_FLOOR > 0.0));
        if (!f.ok) {
            return out;
        }
    }
    let px = f.axes.xy * corner.x + f.axes.zw * corner.y;
    out.clip_pos = f.clip + vec4<f32>(px * 2.0 / frame.viewport_size.xy * f.clip.w, 0.0, 0.0);
    out.uv = corner * f.uvs;
    out.vertex_color = vec4<f32>(f.rgb, f.alpha);
    out.view_z = f.view_z;
    out.clip_zw = out.clip_pos.zw;
    return out;
}
"#
);
