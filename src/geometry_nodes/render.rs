//! Volumes drawn as volumes: a box around the active voxels whose
//! material ray-marches the density in a 3D texture — light absorbed on
//! the way through (Beer–Lambert), scattered toward the camera from the
//! first directional light (with a shadow ray toward it) and the ambient
//! and hemisphere lights, and emitted.
//!
//! The box draws its back faces, so the march starts at the camera when
//! the camera is inside. Like any blended material it does not sort
//! against other transparent meshes, and it is not drawn into shadow maps.

use std::sync::Arc;

use super::geometry::Geometry;
use super::volume::Volume;
use crate::core::Mesh;
use crate::materials::{Material, ShaderMaterial};
use crate::math::Vector3;
use crate::volume::{Data3DTexture, VolumeFormat};

/// How a volume looks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VolumeLook {
    /// The colour light scatters with (single-scattering albedo).
    pub color: Vector3,
    /// Extinction per unit of density per world unit: how thick it is.
    pub density: f32,
    /// Light given off per unit of density, linear colour.
    pub emission: Vector3,
    /// Samples along a view ray through the whole box.
    pub steps: u32,
    /// Samples along each shadow ray toward the light.
    pub shadow_steps: u32,
    /// The finest the 3D texture may be, voxels a side.
    pub max_resolution: usize,
}

impl Default for VolumeLook {
    fn default() -> Self {
        Self {
            color: Vector3::new(0.9, 0.9, 0.9),
            density: 8.0,
            emission: Vector3::ZERO,
            steps: 96,
            shadow_steps: 12,
            max_resolution: 160,
        }
    }
}

const SHADER: &str = r#"
// World → volume: the inverse of the mesh's affine model matrix.
fn gn_to_local(p: vec3<f32>) -> vec3<f32> {
    let a = mesh.model[0].xyz;
    let b = mesh.model[1].xyz;
    let c = mesh.model[2].xyz;
    let t = mesh.model[3].xyz;
    let r0 = cross(b, c);
    let r1 = cross(c, a);
    let r2 = cross(a, b);
    let det = dot(a, r0);
    let q = p - t;
    return vec3<f32>(dot(r0, q), dot(r1, q), dot(r2, q)) / det;
}

// The whole volume's box (where its texture lies), in this mesh's frame.
fn gn_density(local: vec3<f32>) -> f32 {
    let lo = u_data.data[4].xyz;
    let hi = u_data.data[5].xyz;
    let uvw = (local - lo) / (hi - lo);
    if (any(uvw < vec3<f32>(0.0)) || any(uvw > vec3<f32>(1.0))) {
        return 0.0;
    }
    return textureSampleLevel(u_vol0, u_vol_samp, uvw, 0.0).r * u_data.data[3].w;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let lo = u_data.data[0].xyz;
    let hi = u_data.data[1].xyz;
    let steps = max(u_data.data[0].w, 1.0);
    let shadow_steps = max(u_data.data[1].w, 1.0);
    let albedo = u_data.data[2].xyz;
    let sigma_scale = u_data.data[2].w;
    let emission = u_data.data[3].xyz;

    let cam_w = frame.camera_position.xyz;
    let exit_w = in.world_pos;
    // The ray in the volume's frame: from the camera to this back face.
    let o = gn_to_local(cam_w);
    let e = in.local_pos;
    let d = e - o;
    let inv = 1.0 / d;
    let t_a = (lo - o) * inv;
    let t_b = (hi - o) * inv;
    let t_near = max(max(min(t_a.x, t_b.x), min(t_a.y, t_b.y)), min(t_a.z, t_b.z));
    let t0 = clamp(t_near, 0.0, 1.0);
    if (t0 >= 1.0) {
        discard;
    }
    // Samples spaced evenly through the whole box's diagonal, so a short
    // chord takes fewer.
    let seg_w = length(exit_w - cam_w);
    // Steps spaced by the whole volume, so bricks of it sample alike and
    // meet without seams.
    let diag_w = length((mesh.model * vec4<f32>(u_data.data[5].xyz - u_data.data[4].xyz, 0.0)).xyz);
    let ds = diag_w / steps;
    let n = min(u32(ceil(seg_w * (1.0 - t0) / ds)), 512u);
    let dt = (1.0 - t0) / f32(max(n, 1u));
    let ds_w = seg_w * dt;

    var to_light = vec3<f32>(0.0, 1.0, 0.0);
    var light = vec3<f32>(0.0);
    if (frame.light_counts.x > 0u) {
        to_light = normalize(-frame.dir_lights[0].direction.xyz);
        light = frame.dir_lights[0].color.rgb;
    }
    var ambient = frame.ambient.rgb;
    for (var h = 0u; h < min(frame.light_counts.w, 8u); h = h + 1u) {
        // Sky and ground averaged: a volume scatters from all around.
        ambient = ambient + 0.5 * (frame.hemi_lights[h].sky_color.rgb + frame.hemi_lights[h].ground_color.rgb);
    }
    let light_step = diag_w / shadow_steps;
    // Henyey–Greenstein leaning forward (bright silver edges against the
    // sun), half blended with an even phase, scaled so even gives 1/π —
    // what a white Lambert surface lit the same way shows.
    let g = 0.35;
    let cos_t = dot(normalize(exit_w - cam_w), to_light);
    let hg = (1.0 - g * g) / pow(1.0 + g * g - 2.0 * g * cos_t, 1.5);
    let phase = (0.5 + 0.5 * hg) / 3.14159265;
    ambient = ambient / 3.14159265;

    var transmittance = 1.0;
    var color = vec3<f32>(0.0);
    for (var i = 0u; i < n; i = i + 1u) {
        let t = t0 + (f32(i) + 0.5) * dt;
        let p_w = mix(cam_w, exit_w, t);
        let rho = gn_density(o + d * t);
        if (rho <= 0.0) {
            continue;
        }
        // Light reaching this sample through the volume toward the sun.
        var optical = 0.0;
        for (var s = 0u; s < u32(shadow_steps); s = s + 1u) {
            let q = p_w + to_light * light_step * (f32(s) + 0.5);
            optical = optical + gn_density(gn_to_local(q)) * light_step;
        }
        // Single scattering, plus light scattered many times — the usual
        // approximation: a weaker term seeing a quarter of the depth.
        let through = exp(-sigma_scale * optical) + 0.5 * exp(-0.25 * sigma_scale * optical);
        let lit = light * phase * through + ambient;
        let absorbed = 1.0 - exp(-sigma_scale * rho * ds_w);
        color = color + transmittance * (absorbed * albedo * lit + emission * rho * ds_w);
        transmittance = transmittance * (1.0 - absorbed);
        if (transmittance < 0.01) {
            break;
        }
    }
    let alpha = 1.0 - transmittance;
    if (alpha < 0.002) {
        discard;
    }
    // Straight alpha for normal blending.
    return vec4<f32>(color / alpha, alpha);
}
"#;

/// A volume ready to draw: its densities as a 3D texture, the box it
/// covers, and the densest value.
struct Prepared {
    texture: Arc<Data3DTexture>,
    dense: Vec<f32>,
    dims: [usize; 3],
    lo: Vector3,
    hi: Vector3,
    max_density: f32,
}

fn prepare(volume: &Volume, look: &VolumeLook) -> Option<Prepared> {
    let (dense, dims, lo, hi) = volume.to_dense(look.max_resolution.max(2))?;
    let max_density = dense.iter().cloned().fold(0.0f32, f32::max);
    if max_density <= 0.0 {
        return None;
    }
    // Densities to bytes, the largest 255: a filterable 3D texture on
    // every backend.
    let bytes: Vec<u8> = dense
        .iter()
        .map(|d| ((d / max_density).clamp(0.0, 1.0) * 255.0).round() as u8)
        .collect();
    let texture = Arc::new(Data3DTexture::new(
        dims[0] as u32,
        dims[1] as u32,
        dims[2] as u32,
        VolumeFormat::R8Unorm,
        bytes,
    ));
    Some(Prepared {
        texture,
        dense,
        dims,
        lo,
        hi,
        max_density,
    })
}

/// A box marching `blo`…`bhi` of the volume, its geometry and bounds given
/// relative to `centre` (where its object will stand).
fn brick_mesh(
    p: &Prepared,
    look: &VolumeLook,
    blo: Vector3,
    bhi: Vector3,
    centre: Vector3,
) -> Mesh {
    let mut m = ShaderMaterial::new(SHADER);
    // One texture shared by every brick: uploaded once.
    m.volume_maps = vec![p.texture.clone()];
    let (a, b, tl, th) = (blo - centre, bhi - centre, p.lo - centre, p.hi - centre);
    m.data = vec![
        [a.x, a.y, a.z, look.steps.max(1) as f32],
        [b.x, b.y, b.z, look.shadow_steps.max(1) as f32],
        [look.color.x, look.color.y, look.color.z, look.density],
        [
            look.emission.x,
            look.emission.y,
            look.emission.z,
            p.max_density,
        ],
        [tl.x, tl.y, tl.z, 0.0],
        [th.x, th.y, th.z, 0.0],
    ];
    m.transparent = true;
    m.side = 1;
    m.render_state.depth_write = Some(false);
    let box_ = super::nodes::transform(
        &super::nodes::mesh_cube(bhi - blo),
        (blo + bhi) * 0.5 - centre,
        Vector3::ZERO,
        Vector3::ONE,
    );
    Mesh::new(box_.to_buffer_geometry(), Material::Shader(m))
}

/// The volume as a mesh that draws it: a box around its active voxels with
/// a ray-marching material, `None` when the volume is empty. Place it like
/// any mesh; the march follows the mesh's transform. As one transparent
/// object it sorts against others as one: see [`volume_objects`] for a
/// volume that other transparent things sit inside.
pub fn volume_mesh(volume: &Volume, look: &VolumeLook) -> Option<Mesh> {
    let p = prepare(volume, look)?;
    Some(brick_mesh(&p, look, p.lo, p.hi, Vector3::ZERO))
}

/// The volume as bricks — `bricks` a side, each its own object at its own
/// centre, marching only its part of the one shared texture — placed at
/// `at`, the empty ones left out.
///
/// Transparent objects are sorted back to front by where they stand, one
/// against another: a single box sorts as one, so a glass sphere inside a
/// cloud is either wholly in front of it or wholly behind. As bricks the
/// cloud sorts piece by piece — the bricks in front of the sphere blend
/// over it, those behind under it — and an opaque thing inside hides only
/// the brick behind it, not the whole far side. The error left is within a
/// brick; more bricks, less of it (and the empty ones cost nothing).
#[cfg(feature = "render")]
pub fn volume_objects(
    volume: &Volume,
    look: &VolumeLook,
    bricks: u32,
    at: Vector3,
) -> Vec<crate::core::Object3D> {
    let Some(p) = prepare(volume, look) else {
        return Vec::new();
    };
    // No more bricks along an axis than it has texels: no brick is thinner
    // than one.
    let n = [0, 1, 2].map(|a| (bricks.clamp(1, 16) as usize).min(p.dims[a]));
    let size = p.hi - p.lo;
    let mut out = Vec::new();
    for k in 0..n[2] {
        for j in 0..n[1] {
            for i in 0..n[0] {
                let cell = [i, j, k];
                // This brick's texels, and one either side (what filtering
                // reads at its faces).
                let range = |a: usize| {
                    let d = p.dims[a];
                    let (s, e) = (cell[a] * d / n[a], (cell[a] + 1) * d / n[a]);
                    (s.saturating_sub(1), (e + 1).min(d))
                };
                let (rx, ry, rz) = (range(0), range(1), range(2));
                let mut any = false;
                'scan: for z in rz.0..rz.1 {
                    for y in ry.0..ry.1 {
                        for x in rx.0..rx.1 {
                            if p.dense[x + p.dims[0] * (y + p.dims[1] * z)] > 0.0 {
                                any = true;
                                break 'scan;
                            }
                        }
                    }
                }
                if !any {
                    continue;
                }
                let f = |a: usize, c: usize| (c * p.dims[a] / n[a]) as f32 / p.dims[a] as f32;
                let blo = p.lo + Vector3::new(f(0, i) * size.x, f(1, j) * size.y, f(2, k) * size.z);
                let bhi = p.lo
                    + Vector3::new(
                        f(0, i + 1) * size.x,
                        f(1, j + 1) * size.y,
                        f(2, k + 1) * size.z,
                    );
                let centre = (blo + bhi) * 0.5;
                let mut o = crate::core::Object3D::mesh(brick_mesh(&p, look, blo, bhi, centre));
                o.position = at + centre;
                out.push(o);
            }
        }
    }
    out
}

impl Geometry {
    /// The volume component drawn as a volume — see [`volume_mesh`].
    pub fn volume_mesh(&self, look: &VolumeLook) -> Option<Mesh> {
        volume_mesh(self.volume.as_ref()?, look)
    }

    /// The volume component as bricks that sort against other transparent
    /// objects — see [`volume_objects`].
    pub fn volume_objects(
        &self,
        look: &VolumeLook,
        bricks: u32,
        at: Vector3,
    ) -> Vec<crate::core::Object3D> {
        self.volume
            .as_ref()
            .map(|v| volume_objects(v, look, bricks, at))
            .unwrap_or_default()
    }
}

/// The volume's shadow: `shells` invisible meshes — iso-surfaces of the
/// density at rising levels — that only cast shadows, each letting through
/// the light its depth would (Beer–Lambert across the shell, at the look's
/// density). The shadow pass gives every caster at a shadow-map texel one
/// dither threshold, so a texel lets light through only where every shell
/// in front of it does: the light reaching a point is the least any shell
/// lets through — the densest it passes — dark at the core, soft at the
/// edges. Add them to the scene beside [`volume_mesh`], placed the same,
/// with `cast_shadow` on.
pub fn volume_shadow_casters(volume: &Volume, look: &VolumeLook, shells: u32) -> Vec<Mesh> {
    let Some((dense, _, _, _)) = volume.to_dense(look.max_resolution.max(2)) else {
        return Vec::new();
    };
    let max = dense.iter().cloned().fold(0.0f32, f32::max);
    if max <= 0.0 {
        return Vec::new();
    }
    let geometry = Geometry {
        volume: Some(volume.clone()),
        ..Default::default()
    };
    // A distance grid is solid inside: its surface is its one shell.
    let n = if volume.kind == super::volume::GridKind::Sdf {
        1
    } else {
        shells.clamp(1, 8)
    };
    let mut out = Vec::new();
    // Nested shells as an onion: a ray reaching shell k crosses every
    // shell outside it, so its optical depth is the sum over them of the
    // density each adds times its chord — growing inward.
    let mut optical = 0.0f32;
    let mut below = 0.0f32;
    for k in 0..n {
        // Levels spread through the density's range: the outermost thin,
        // the innermost near the peak.
        let level = (k as f32 + 0.5) / n as f32;
        let threshold = match volume.kind {
            super::volume::GridKind::Density => max * level,
            // A distance grid is solid inside: shells just within its
            // surface.
            super::volume::GridKind::Sdf => -(level * 2.0) * volume.voxel_size,
        };
        let shell = super::volume::volume_to_mesh(&geometry, threshold);
        let Some(m) = shell.mesh.as_ref().filter(|m| m.faces_len() > 0) else {
            continue;
        };
        // Its thickness: the diameter of a ball of its volume.
        let enclosed: f32 = m
            .triangle_corners()
            .iter()
            .map(|t| {
                let [a, b, c] = t.map(|i| m.positions[m.corner_verts[i] as usize]);
                a.dot(b.cross(c)) / 6.0
            })
            .sum::<f32>()
            .abs();
        let chord = 2.0 * (3.0 * enclosed / (4.0 * std::f32::consts::PI)).cbrt();
        let added = match volume.kind {
            super::volume::GridKind::Density => threshold - below,
            super::volume::GridKind::Sdf => 1.0,
        };
        below = threshold;
        optical += look.density * added * chord;
        let through = (-optical).exp().clamp(0.0, 1.0);
        if through > 0.995 {
            continue;
        }
        let mut mat =
            crate::materials::PhysicalMaterial::new(crate::math::Color::new(1.0, 1.0, 1.0));
        // Thin glass with no reflection: its shadow lets `through` pass.
        mat.transmission = through;
        mat.thickness = 0.0;
        mat.ior = 1.0;
        mat.side = 2;
        // Shadow only: neither colour nor depth in the frame.
        mat.render_state.color_write = false;
        mat.render_state.depth_write = Some(false);
        out.push(Mesh::new(
            shell.to_buffer_geometry(),
            Material::Physical(mat),
        ));
    }
    out
}

impl Geometry {
    /// The volume component's shadow casters — see
    /// [`volume_shadow_casters`].
    pub fn volume_shadow_casters(&self, look: &VolumeLook, shells: u32) -> Vec<Mesh> {
        self.volume
            .as_ref()
            .map(|v| volume_shadow_casters(v, look, shells))
            .unwrap_or_default()
    }
}
