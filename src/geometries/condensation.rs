//! Condensation: water drops beaded on a surface — a cold can, a frosted
//! bottle — as an instanced mesh of refracting caps.
//!
//! A drop on a surface is a spherical cap: surface tension makes it part of a
//! sphere, and how much of one is the contact angle where the water meets the
//! surface (about 70–90° on painted metal and glass). [`droplet_geometry`]
//! builds that cap, closed by its flat base. [`condensation`] scatters copies
//! of it over a surface ([`super::scatter_matrices`]: a density map says where
//! the water stands, a minimum spacing keeps drops apart) with radii skewed
//! small, as condensation's are — many fine drops, a few large ones.
//! [`water_material`] is clear water to refract through them.
//!
//! The drops are instances, so a few thousand cost one geometry in the path
//! tracer and one draw in the raster renderers.

use super::{scatter_matrices, ScatterOptions};
use crate::core::{BufferAttribute, BufferGeometry, InstancedMesh};
use crate::materials::{Material, PhysicalMaterial, TransparencyMode};
use crate::math::{Color, Matrix4, Vector3};
use std::f32::consts::{PI, TAU};
use std::sync::Arc;

/// A drop of base radius 1 resting on the XZ plane, bulging up +Y: a
/// spherical cap meeting the plane at `contact_angle` (radians, 0..π; π/2 is
/// a half sphere), closed by a flat base disc. Outward-facing triangles,
/// smooth normals on the cap, `segments` round and `rings` up it.
pub fn droplet_geometry(contact_angle: f32, segments: usize, rings: usize) -> BufferGeometry {
    let theta_c = contact_angle.clamp(0.05, PI - 0.05);
    let segments = segments.max(3);
    let rings = rings.max(1);
    // The sphere the cap is cut from: radius R with R sin θc = 1, centred
    // below the base by R cos θc.
    let radius = 1.0 / theta_c.sin();
    let centre_y = -radius * theta_c.cos();
    let (mut pos, mut nrm, mut uv, mut index) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    // The cap: ring 0 is the top, ring `rings` the base's edge.
    for r in 0..=rings {
        let theta = theta_c * r as f32 / rings as f32;
        for s in 0..=segments {
            let phi = TAU * s as f32 / segments as f32;
            let n = Vector3::new(theta.sin() * phi.cos(), theta.cos(), -theta.sin() * phi.sin());
            pos.extend([n.x * radius, centre_y + n.y * radius, n.z * radius]);
            nrm.extend([n.x, n.y, n.z]);
            uv.extend([s as f32 / segments as f32, 1.0 - r as f32 / rings as f32]);
        }
    }
    let row = segments as u32 + 1;
    for r in 0..rings as u32 {
        for s in 0..segments as u32 {
            let (a, b) = (r * row + s, (r + 1) * row + s);
            // Counter-clockwise seen from outside.
            index.extend([a, b, a + 1, a + 1, b, b + 1]);
        }
    }
    // The base: a disc facing down, a fan about its centre.
    let centre = (pos.len() / 3) as u32;
    pos.extend([0.0, 0.0, 0.0]);
    nrm.extend([0.0, -1.0, 0.0]);
    uv.extend([0.5, 0.5]);
    for s in 0..=segments {
        let phi = TAU * s as f32 / segments as f32;
        pos.extend([phi.cos(), 0.0, -phi.sin()]);
        nrm.extend([0.0, -1.0, 0.0]);
        uv.extend([0.5 + 0.5 * phi.cos(), 0.5 - 0.5 * phi.sin()]);
    }
    for s in 0..segments as u32 {
        index.extend([centre, centre + 2 + s, centre + 1 + s]);
    }
    let mut g = BufferGeometry::new();
    g.set_attribute("position", BufferAttribute::new(pos, 3));
    g.set_attribute("normal", BufferAttribute::new(nrm, 3));
    g.set_attribute("uv", BufferAttribute::new(uv, 2));
    g.set_index(index);
    g
}

/// Clear water: transmission 1, index of refraction 1.33, nearly smooth,
/// and solid — its thickness that of a [`droplet_geometry`] drop (about its
/// height, in the drop's own units, which each copy's scale sizes), so the
/// raster renderers bend what is behind it as three.js's transmission does,
/// and the path tracer refracts it as a closed volume rather than a thin
/// wall. Drawn by screen-space refraction in the raster renderers
/// ([`TransparencyMode::Refract`]).
pub fn water_material() -> Material {
    Material::Physical(
        PhysicalMaterial::new(Color::WHITE)
            .with_roughness(0.02)
            .with_metalness(0.0)
            .with_transmission(1.0, 1.33, 0.8)
            .with_transparency(TransparencyMode::Refract),
    )
}

/// How [`condensation`] beads a surface.
#[derive(Debug, Clone)]
pub struct CondensationOptions {
    /// Where the drops go, how many and how far apart: [`ScatterOptions`],
    /// whose `scale` is the range of the drops' base radii in world units.
    /// Its `align_to_normal` is taken as 1 (drops sit on the surface), and
    /// its `tilt` as 0.
    pub scatter: ScatterOptions,
    /// Radii are drawn from `scale` with density ∝ r^-`size_exponent`: 0 is
    /// uniform; condensation's own is about 2–3, many fine drops to each
    /// large one.
    pub size_exponent: f32,
    /// Where water meets the surface, radians: 1.2 (about 70°) beads as on
    /// painted metal; smaller spreads the drops flatter.
    pub contact_angle: f32,
    /// How far each drop runs down the surface under its own weight: its
    /// length along the downhill direction (projected `-scatter.up`) over its
    /// width, 1 for round drops.
    pub sag: f32,
    /// Segments round each drop.
    pub segments: usize,
}

impl Default for CondensationOptions {
    fn default() -> Self {
        Self {
            scatter: ScatterOptions {
                scale: (0.002, 0.012),
                min_spacing: 0.004,
                ..Default::default()
            },
            size_exponent: 2.5,
            contact_angle: 1.2,
            sag: 1.25,
            segments: 16,
        }
    }
}

/// Bead `surface` (placed by `transform`) with drops: an instanced mesh of
/// [`droplet_geometry`] in `material` (usually [`water_material`]), each copy
/// sitting on the surface along its normal, sized as
/// [`CondensationOptions::size_exponent`] says and stretched downhill.
pub fn condensation(
    surface: &BufferGeometry,
    transform: Matrix4,
    material: Material,
    options: &CondensationOptions,
) -> InstancedMesh {
    let mut scatter = options.scatter.clone();
    scatter.align_to_normal = 1.0;
    scatter.tilt = 0.0;
    // Placement only: the sizes are drawn below.
    let (lo, hi) = (scatter.scale.0.max(1e-6), scatter.scale.1.max(scatter.scale.0.max(1e-6)));
    scatter.scale = (1.0, 1.0);
    let placed = scatter_matrices(surface, transform, &scatter);
    let geometry = droplet_geometry(options.contact_angle, options.segments, options.segments.div_ceil(3));
    let mut mesh = InstancedMesh::from_arc(Arc::new(geometry), Arc::new(material), placed.len());
    let up = scatter.up.normalize();
    let mut state = options.scatter.seed ^ 0x9e37_79b9_7f4a_7c15;
    let mut uniform = || {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((state >> 40) as f32 + 0.5) / (1u64 << 24) as f32
    };
    let k = options.size_exponent;
    for (i, m) in placed.into_iter().enumerate() {
        // Inverse CDF of r^-k on [lo, hi].
        let u = uniform();
        let r = if (k - 1.0).abs() < 1e-3 {
            lo * (hi / lo).powf(u)
        } else {
            let e = 1.0 - k;
            (lo.powf(e) + u * (hi.powf(e) - lo.powf(e))).powf(1.0 / e)
        };
        // The copy's frame: Y along the normal, then turned so its X runs
        // downhill, stretched along it by `sag`.
        let e = &m.elements;
        let origin = Vector3::new(e[12], e[13], e[14]);
        let normal = Vector3::new(e[4], e[5], e[6]).normalize();
        let downhill = (up * -1.0) - normal * normal.dot(up * -1.0);
        let x = if downhill.length_sq() > 1e-8 {
            downhill.normalize()
        } else {
            Vector3::new(e[0], e[1], e[2]).normalize()
        };
        let z = x.cross(normal);
        let (sx, sz) = (r * options.sag.max(0.1), r);
        // Lifted a hair off the surface so the base does not fight it.
        let o = origin + normal * (r * 1e-3);
        let frame = Matrix4 {
            elements: [
                x.x * sx, x.y * sx, x.z * sx, 0.0,
                normal.x * r, normal.y * r, normal.z * r, 0.0,
                z.x * sz, z.y * sz, z.z * sz, 0.0,
                o.x, o.y, o.z, 1.0,
            ],
        };
        mesh.set_matrix_at(i, frame);
    }
    mesh
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometries::SphereGeometry;

    fn tri(g: &BufferGeometry, t: usize) -> [Vector3; 3] {
        let p = &g.get_attribute("position").unwrap().array;
        let idx = g.index.as_ref().unwrap();
        [0, 1, 2].map(|k| {
            let v = idx[t * 3 + k] as usize;
            Vector3::new(p[v * 3], p[v * 3 + 1], p[v * 3 + 2])
        })
    }

    /// The cap's height and the base's radius are the contact angle's, and
    /// every face points outward: away from the drop's inside.
    #[test]
    fn a_drop_is_a_closed_cap_facing_out() {
        for angle in [0.6f32, 1.2, std::f32::consts::FRAC_PI_2, 2.2] {
            let g = droplet_geometry(angle, 24, 8);
            let p = &g.get_attribute("position").unwrap().array;
            let top = p.chunks(3).map(|v| v[1]).fold(f32::MIN, f32::max);
            let want = (1.0 - angle.cos()) / angle.sin();
            assert!((top - want).abs() < 1e-4, "height {top}, the cap's {want}");
            let base = p.chunks(3).filter(|v| v[1].abs() < 1e-6).map(|v| (v[0] * v[0] + v[2] * v[2]).sqrt()).fold(0.0, f32::max);
            assert!((base - 1.0).abs() < 1e-4);
            // Inside: a point on the axis, between base and top.
            let inside = Vector3::new(0.0, top * 0.3, 0.0);
            let tris = g.index.as_ref().unwrap().len() / 3;
            for t in 0..tris {
                let [a, b, c] = tri(&g, t);
                let n = (b - a).cross(c - a);
                if n.length_sq() < 1e-14 {
                    continue; // the degenerate top fan
                }
                let centre = (a + b + c) * (1.0 / 3.0);
                assert!(n.dot(centre - inside) > 0.0, "angle {angle}: triangle {t} faces in");
            }
        }
    }

    /// Drops sit on the surface, along its normal, sized within the range and
    /// mostly small.
    #[test]
    fn condensation_beads_the_surface() {
        let ball = SphereGeometry::new(1.0, 48, 24);
        let options = CondensationOptions {
            scatter: ScatterOptions {
                count: 600,
                seed: 3,
                scale: (0.01, 0.05),
                min_spacing: 0.02,
                smooth_normals: true,
                ..Default::default()
            },
            ..Default::default()
        };
        let mesh = condensation(&ball, Matrix4::identity(), water_material(), &options);
        assert!(mesh.count() > 400, "only {} drops", mesh.count());
        let mut small = 0;
        for i in 0..mesh.count() {
            let m = mesh.transforms[i];
            let e = &m.elements;
            let o = Vector3::new(e[12], e[13], e[14]);
            let up = Vector3::new(e[4], e[5], e[6]);
            let r = up.length();
            assert!((0.0099..=0.0501).contains(&r), "radius {r}");
            assert!((o.length() - 1.0).abs() < 0.01, "a drop {} off the ball", o.length() - 1.0);
            assert!(up.normalize().dot(o.normalize()) > 0.99, "a drop not along the normal");
            small += (r < 0.025) as usize;
        }
        assert!(small * 3 > mesh.count() * 2, "{small} of {} small: not skewed small", mesh.count());
    }
}
