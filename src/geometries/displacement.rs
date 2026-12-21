//! Geometry dense enough for a displacement map to show.
//!
//! A displacement map moves vertices, so it shows no more detail than the
//! mesh has vertices: a 4K height map on a 2×2 plane displaces four corners.
//! Offline renderers (Arnold, V-Ray) subdivide at render time until the
//! triangles are smaller than the detail; WebGPU has no tessellation stage, so
//! here it happens once, on the CPU, before the geometry is drawn.
//!
//! [`tessellate_for_displacement`] splits edges until each is shorter than a
//! target length, or until the height map along it is straight enough to
//! need no more — so flat regions of the map stay coarse and detailed ones get
//! the triangles. Every edge is decided from its own two ends alone, so the
//! two triangles sharing it always agree and the result has no cracks. The
//! output is not displaced: the material's `displacement_map` does that, in the
//! raster renderers and the path tracer alike. [`displace`] applies it on the
//! CPU instead, with the normals recomputed from the moved surface — what the
//! path tracer does with `RaytraceSettings::displacement_edge`, and what an
//! exporter wants.
//!
//! ```
//! use threers::geometries::{tessellate_for_displacement, PlaneGeometry, TessellateOptions};
//! use threers::textures::{Texture, TextureFormat};
//! let bumps = Texture::new(2, 2, TextureFormat::Rgba8Unorm, vec![0, 0, 0, 255, 255, 255, 255, 255, 255, 255, 255, 255, 0, 0, 0, 255]);
//! let plane = PlaneGeometry::new(1.0, 1.0);
//! let dense = tessellate_for_displacement(&plane, &bumps, &TessellateOptions {
//!     max_edge: 0.1,
//!     scale: 0.05,
//!     ..Default::default()
//! });
//! assert!(dense.index.as_ref().unwrap().len() > 100 * 3);
//! ```

use crate::core::{BufferAttribute, BufferGeometry};
use crate::math::{Vector2, Vector3};
use crate::textures::{CpuTexture, Texture};
use std::collections::HashMap;

/// How finely [`tessellate_for_displacement`] splits.
#[derive(Debug, Clone, Copy)]
pub struct TessellateOptions {
    /// Split any edge longer than this, in the geometry's units. 0 leaves
    /// edge length out of it (only `tolerance` splits).
    pub max_edge: f32,
    /// Split an edge when the displaced surface along it strays more than this
    /// from the straight line between its ends (geometry units, after
    /// `scale`). 0 leaves the map out of it (only `max_edge` splits).
    pub tolerance: f32,
    /// The displacement's scale, as the material's `displacement_scale`:
    /// what turns a height-map value into a distance for `tolerance`.
    pub scale: f32,
    /// At most this many rounds of splitting (each can halve an edge).
    pub max_depth: u32,
    /// Stop splitting once the result has this many triangles.
    pub max_triangles: usize,
    /// Screen-space dicing, as Cycles's adaptive subdivision: split any
    /// edge that looks longer than a number of pixels from a camera, so the
    /// mesh is fine near it and coarse far away. `None` leaves the view out
    /// of it.
    pub view: Option<ViewDicing>,
}

/// A camera, as [`TessellateOptions::view`] sees it — in the geometry's own
/// units and space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewDicing {
    /// The camera's position, in the geometry's space.
    pub eye: Vector3,
    /// Pixels a geometry unit covers at unit distance (perspective: the
    /// image height over `2·tan(fov/2)`), or at any distance (orthographic).
    pub pixels_per_unit: f32,
    pub perspective: bool,
    /// Split an edge longer than this many pixels on screen.
    pub rate: f32,
}

impl ViewDicing {
    /// How many pixels the edge `a`–`b` covers, measured at its middle.
    pub fn pixels(&self, a: Vector3, b: Vector3) -> f32 {
        let len = (a - b).length();
        if self.perspective {
            let d = ((a + b) * 0.5 - self.eye).length().max(1e-6);
            len / d * self.pixels_per_unit
        } else {
            len * self.pixels_per_unit
        }
    }
}

impl Default for TessellateOptions {
    fn default() -> Self {
        Self {
            max_edge: 0.0,
            tolerance: 0.0,
            scale: 1.0,
            max_depth: 10,
            max_triangles: 4_000_000,
            view: None,
        }
    }
}

/// The vertex attributes carried through: position, normal, UV, colour.
#[derive(Clone)]
struct Mesh {
    p: Vec<Vector3>,
    n: Vec<Vector3>,
    uv: Vec<Vector2>,
    color: Option<Vec<Vector3>>,
    tris: Vec<[u32; 3]>,
}

impl Mesh {
    /// The geometry's triangles (indices `first..first + count`, or all), its
    /// vertices welded where position, normal, UV and colour all agree — so a
    /// non-indexed mesh shares the corners it really shares.
    fn from(g: &BufferGeometry, span: Option<(u32, u32)>) -> Option<Self> {
        let pos = g.get_attribute("position").filter(|a| a.item_size >= 3)?;
        let count = pos.count();
        let nrm = g
            .get_attribute("normal")
            .filter(|a| a.item_size >= 3 && a.count() == count);
        let uva = g
            .get_attribute("uv")
            .filter(|a| a.item_size >= 2 && a.count() == count);
        let col = g
            .get_attribute("color")
            .filter(|a| a.item_size >= 3 && a.count() == count);
        let v3 = |a: &BufferAttribute, i: usize| {
            let b = i * a.item_size;
            Vector3::new(a.array[b], a.array[b + 1], a.array[b + 2])
        };
        let corners: Vec<u32> = match &g.index {
            Some(ix) => ix.clone(),
            None => (0..count as u32).collect(),
        };
        let (start, end) = span.map_or((0, corners.len()), |(s, e)| {
            (s as usize, (e as usize).min(corners.len()))
        });
        let mut m = Mesh {
            p: Vec::new(),
            n: Vec::new(),
            uv: Vec::new(),
            color: col.map(|_| Vec::new()),
            tris: Vec::new(),
        };
        let mut weld: HashMap<[u32; 11], u32> = HashMap::new();
        let mut vertex = |i: usize, m: &mut Mesh| -> u32 {
            let p = v3(pos, i);
            let n = nrm.map_or(Vector3::ZERO, |a| v3(a, i));
            let uv = uva.map_or(Vector2::new(0.0, 0.0), |a| {
                Vector2::new(a.array[i * a.item_size], a.array[i * a.item_size + 1])
            });
            let c = col.map_or(Vector3::ZERO, |a| v3(a, i));
            let key = [
                p.x.to_bits(),
                p.y.to_bits(),
                p.z.to_bits(),
                n.x.to_bits(),
                n.y.to_bits(),
                n.z.to_bits(),
                uv.x.to_bits(),
                uv.y.to_bits(),
                c.x.to_bits(),
                c.y.to_bits(),
                c.z.to_bits(),
            ];
            *weld.entry(key).or_insert_with(|| {
                m.p.push(p);
                m.n.push(n);
                m.uv.push(uv);
                if let Some(cs) = &mut m.color {
                    cs.push(c);
                }
                m.p.len() as u32 - 1
            })
        };
        let mut j = start;
        while j + 3 <= end {
            let [a, b, c] = [corners[j], corners[j + 1], corners[j + 2]].map(|x| x as usize);
            j += 3;
            if a >= count || b >= count || c >= count {
                continue;
            }
            let t = [vertex(a, &mut m), vertex(b, &mut m), vertex(c, &mut m)];
            m.tris.push(t);
        }
        Some(m)
    }

    fn into_geometry(self) -> BufferGeometry {
        let mut g = BufferGeometry::new();
        let flat3 = |v: &[Vector3]| v.iter().flat_map(|p| [p.x, p.y, p.z]).collect::<Vec<f32>>();
        g.set_attribute("position", BufferAttribute::new(flat3(&self.p), 3));
        g.set_attribute("normal", BufferAttribute::new(flat3(&self.n), 3));
        g.set_attribute(
            "uv",
            BufferAttribute::new(self.uv.iter().flat_map(|t| [t.x, t.y]).collect(), 2),
        );
        if let Some(c) = &self.color {
            g.set_attribute("color", BufferAttribute::new(flat3(c), 3));
        }
        g.set_index(self.tris.iter().flatten().copied().collect());
        g
    }

    /// A vertex halfway along `a`–`b`.
    fn midpoint(&mut self, a: u32, b: u32) -> u32 {
        let (a, b) = (a as usize, b as usize);
        self.p.push((self.p[a] + self.p[b]) * 0.5);
        let n = self.n[a] + self.n[b];
        self.n.push(if n.length_sq() > 0.0 {
            n.normalize()
        } else {
            n
        });
        self.uv.push(Vector2::new(
            (self.uv[a].x + self.uv[b].x) * 0.5,
            (self.uv[a].y + self.uv[b].y) * 0.5,
        ));
        if let Some(c) = &mut self.color {
            let m = (c[a] + c[b]) * 0.5;
            c.push(m);
        }
        self.p.len() as u32 - 1
    }
}

/// Whether the edge `a`–`b` needs splitting: too long, or the height map
/// along it bends away from the line between its ends by more than the
/// tolerance. Decided from the two ends alone, in an order that does not
/// depend on which triangle asks.
fn needs_split(m: &Mesh, a: u32, b: u32, map: &CpuTexture, o: &TessellateOptions) -> bool {
    let (a, b) = if a < b { (a, b) } else { (b, a) };
    let (pa, pb) = (m.p[a as usize], m.p[b as usize]);
    if o.max_edge > 0.0 && (pa - pb).length() > o.max_edge {
        return true;
    }
    if let Some(v) = &o.view
        && v.rate > 0.0
        && v.pixels(pa, pb) > v.rate
    {
        return true;
    }
    if o.tolerance > 0.0 {
        let (ua, ub) = (m.uv[a as usize], m.uv[b as usize]);
        let h = |t: f32| {
            map.sample(Vector2::new(
                ua.x + (ub.x - ua.x) * t,
                ua.y + (ub.y - ua.y) * t,
            ))[0]
        };
        let (ha, hb) = (h(0.0), h(1.0));
        for t in [0.25f32, 0.5, 0.75] {
            let line = ha + (hb - ha) * t;
            if ((h(t) - line) * o.scale).abs() > o.tolerance {
                return true;
            }
        }
    }
    false
}

/// One round: split every edge that needs it, and re-triangulate. Returns
/// whether anything was split.
fn split_round(m: &mut Mesh, map: &CpuTexture, o: &TessellateOptions) -> bool {
    let mut mids: HashMap<(u32, u32), Option<u32>> = HashMap::new();
    let mut mid = |m: &mut Mesh, a: u32, b: u32| -> Option<u32> {
        let key = (a.min(b), a.max(b));
        if let Some(v) = mids.get(&key) {
            return *v;
        }
        let v = needs_split(m, a, b, map, o).then(|| m.midpoint(key.0, key.1));
        mids.insert(key, v);
        v
    };
    let old = std::mem::take(&mut m.tris);
    let mut any = false;
    for [a, b, c] in old {
        let (ab, bc, ca) = (mid(m, a, b), mid(m, b, c), mid(m, c, a));
        any |= ab.is_some() || bc.is_some() || ca.is_some();
        match (ab, bc, ca) {
            (None, None, None) => m.tris.push([a, b, c]),
            (Some(x), Some(y), Some(z)) => {
                m.tris.extend([[a, x, z], [x, b, y], [z, y, c], [x, y, z]]);
            }
            // One edge: two triangles from the opposite corner.
            (Some(x), None, None) => m.tris.extend([[a, x, c], [x, b, c]]),
            (None, Some(y), None) => m.tris.extend([[a, b, y], [a, y, c]]),
            (None, None, Some(z)) => m.tris.extend([[a, b, z], [z, b, c]]),
            // Two edges: the corner they share gets its own triangle, and the
            // quad left over is cut along a fixed diagonal.
            (Some(x), Some(y), None) => m.tris.extend([[x, b, y], [a, x, y], [a, y, c]]),
            (None, Some(y), Some(z)) => m.tris.extend([[z, y, c], [a, b, y], [a, y, z]]),
            (Some(x), None, Some(z)) => m.tris.extend([[a, x, z], [x, b, c], [x, c, z]]),
        }
    }
    any
}

/// `geometry`, split until the displacement in `map` shows — see the module
/// docs and [`TessellateOptions`]. Indexed, with position, normal, UV (and
/// colour, if it had any); not displaced. Geometry groups are not kept.
pub fn tessellate_for_displacement(
    geometry: &BufferGeometry,
    map: &Texture,
    options: &TessellateOptions,
) -> BufferGeometry {
    match CpuTexture::from_texture(map) {
        Some(map) => tessellate_cpu(geometry, None, &map, options),
        None => geometry.clone(),
    }
}

/// [`tessellate_for_displacement`] of the triangles in `span` (a draw's
/// `start..end` of the index), over a decoded map — the path tracer's entry.
pub(crate) fn tessellate_cpu(
    geometry: &BufferGeometry,
    span: Option<(u32, u32)>,
    map: &CpuTexture,
    options: &TessellateOptions,
) -> BufferGeometry {
    let Some(mut m) = Mesh::from(geometry, span) else {
        return geometry.clone();
    };
    for _ in 0..options.max_depth {
        if m.tris.len() * 4 > options.max_triangles || !split_round(&mut m, map, options) {
            break;
        }
    }
    m.into_geometry()
}

/// `geometry` moved along its normals by `map` (red channel × `scale` +
/// `bias`, as three.js's `displacementMap`), with the normals recomputed from
/// the moved surface. Tessellate first for detail finer than the mesh.
pub fn displace(geometry: &BufferGeometry, map: &Texture, scale: f32, bias: f32) -> BufferGeometry {
    match CpuTexture::from_texture(map) {
        Some(map) => displace_cpu(geometry, &map, scale, bias),
        None => geometry.clone(),
    }
}

/// Bake `mesh`'s displacement into its geometry: tessellate by `options`
/// (its `scale` is taken from the material), displace, recompute the
/// normals, and take the map off the material so nothing moves twice. The
/// raster renderers move vertices but keep the undisplaced normals — as
/// three.js does — so relief otherwise shows only in silhouettes and shadows;
/// baked, it shades as the path tracer's `displacement_edge` does. Returns
/// `false`, changing nothing, for a mesh whose material (a `StandardMaterial`
/// or `PhysicalMaterial`) has no displacement map or a material array.
pub fn bake_displacement(mesh: &mut crate::core::Mesh, options: &TessellateOptions) -> bool {
    use crate::materials::Material;
    if !mesh.materials.is_empty() {
        return false;
    }
    let mut material = (*mesh.material).clone();
    let (map, scale, bias) = match &mut material {
        Material::Standard(m) => (
            m.displacement_map.take(),
            m.displacement_scale,
            m.displacement_bias,
        ),
        Material::Physical(m) => (
            m.displacement_map.take(),
            m.displacement_scale,
            m.displacement_bias,
        ),
        _ => return false,
    };
    let Some(map) = map.and_then(|t| CpuTexture::from_texture(&t)) else {
        return false;
    };
    let options = TessellateOptions { scale, ..*options };
    let dense = tessellate_cpu(&mesh.geometry, None, &map, &options);
    mesh.geometry = std::sync::Arc::new(displace_cpu(&dense, &map, scale, bias));
    mesh.material = std::sync::Arc::new(material);
    true
}

pub(crate) fn displace_cpu(
    geometry: &BufferGeometry,
    map: &CpuTexture,
    scale: f32,
    bias: f32,
) -> BufferGeometry {
    let Some(mut m) = Mesh::from(geometry, None) else {
        return geometry.clone();
    };
    for i in 0..m.p.len() {
        let h = map.sample(m.uv[i])[0] * scale + bias;
        let n = if m.n[i].length_sq() > 0.0 {
            m.n[i].normalize()
        } else {
            m.n[i]
        };
        m.p[i] = m.p[i] + n * h;
    }
    let mut g = m.into_geometry();
    g.attributes.remove("normal");
    crate::utils::compute_vertex_normals(&mut g);
    g
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometries::PlaneGeometry;
    use crate::textures::TextureFormat;

    /// A height map: one bright square in the middle of a black field.
    fn spot_map() -> Texture {
        let s = 64u32;
        let data = (0..s * s)
            .flat_map(|i| {
                let (x, y) = (i % s, i / s);
                let v = if (24..40).contains(&x) && (24..40).contains(&y) {
                    255
                } else {
                    0
                };
                [v, v, v, 255]
            })
            .collect();
        Texture::new(s, s, TextureFormat::Rgba8Unorm, data)
    }

    fn edges_ok(g: &BufferGeometry) -> bool {
        // Every edge is shared by at most two triangles, and every interior
        // edge by exactly two: no T-junctions, so no cracks.
        let ix = g.index.as_ref().unwrap();
        let mut count: HashMap<(u32, u32), u32> = HashMap::new();
        for t in ix.chunks(3) {
            for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                *count.entry((a.min(b), a.max(b))).or_default() += 1;
            }
        }
        let pos = &g.get_attribute("position").unwrap().array;
        let on_border = |i: u32| {
            let (x, y) = (pos[i as usize * 3], pos[i as usize * 3 + 1]);
            x.abs() > 0.4999 || y.abs() > 0.4999
        };
        count
            .iter()
            .all(|(&(a, b), &n)| n == 2 || (n == 1 && on_border(a) && on_border(b)))
    }

    #[test]
    fn max_edge_bounds_every_edge_and_leaves_no_cracks() {
        let g = tessellate_for_displacement(
            &PlaneGeometry::new(1.0, 1.0),
            &spot_map(),
            &TessellateOptions {
                max_edge: 0.05,
                ..Default::default()
            },
        );
        let pos = &g.get_attribute("position").unwrap().array;
        let p = |i: u32| {
            Vector3::new(
                pos[i as usize * 3],
                pos[i as usize * 3 + 1],
                pos[i as usize * 3 + 2],
            )
        };
        for t in g.index.as_ref().unwrap().chunks(3) {
            for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                assert!((p(a) - p(b)).length() <= 0.05 + 1e-6);
            }
        }
        assert!(edges_ok(&g));
    }

    /// Dicing by the view: edges near the camera come out about the rate in
    /// pixels, edges far away much longer in the world but the same on
    /// screen, and no cracks.
    #[test]
    fn view_dicing_is_fine_near_the_camera_and_coarse_far() {
        // A square running away from a camera low over its near edge.
        let view = ViewDicing {
            eye: Vector3::new(0.0, -0.6, 0.15),
            pixels_per_unit: 300.0,
            perspective: true,
            rate: 4.0,
        };
        let g = tessellate_for_displacement(
            &PlaneGeometry::new(1.0, 1.0),
            &spot_map(),
            &TessellateOptions {
                view: Some(view),
                max_depth: 12,
                ..Default::default()
            },
        );
        assert!(edges_ok(&g));
        let pos = &g.get_attribute("position").unwrap().array;
        let p = |i: u32| {
            Vector3::new(
                pos[i as usize * 3],
                pos[i as usize * 3 + 1],
                pos[i as usize * 3 + 2],
            )
        };
        let (mut near, mut far) = ((0.0f32, 0), (0.0f32, 0));
        for t in g.index.as_ref().unwrap().chunks(3) {
            for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                let (pa, pb) = (p(a), p(b));
                assert!(
                    view.pixels(pa, pb) <= view.rate + 1e-3,
                    "an edge of {} px",
                    view.pixels(pa, pb)
                );
                let y = (pa.y + pb.y) * 0.5;
                let len = (pa - pb).length();
                if y < -0.4 {
                    near = (near.0 + len, near.1 + 1);
                } else if y > 0.4 {
                    far = (far.0 + len, far.1 + 1);
                }
            }
        }
        let (near, far) = (near.0 / near.1 as f32, far.0 / far.1 as f32);
        assert!(far > 2.5 * near, "edges {near} near, {far} far");
    }

    #[test]
    fn tolerance_spends_triangles_where_the_map_has_detail() {
        let g = tessellate_for_displacement(
            &PlaneGeometry::new(1.0, 1.0),
            &spot_map(),
            &TessellateOptions {
                tolerance: 0.002,
                scale: 0.1,
                max_depth: 7,
                ..Default::default()
            },
        );
        assert!(edges_ok(&g));
        // Count triangles near the square's edge (u or v about 0.375 or 0.625)
        // against ones in the flat black corner.
        let uv = &g.get_attribute("uv").unwrap().array;
        let (mut edge, mut corner) = (0, 0);
        for t in g.index.as_ref().unwrap().chunks(3) {
            let c = t.iter().fold((0.0, 0.0), |a, &i| {
                (
                    a.0 + uv[i as usize * 2] / 3.0,
                    a.1 + uv[i as usize * 2 + 1] / 3.0,
                )
            });
            let near = |v: f32| (v - 0.375).abs() < 0.03 || (v - 0.625).abs() < 0.03;
            if (near(c.0) && (0.35..0.65).contains(&c.1))
                || (near(c.1) && (0.35..0.65).contains(&c.0))
            {
                edge += 1;
            } else if c.0 < 0.2 && c.1 < 0.2 {
                corner += 1;
            }
        }
        assert!(
            edge > 20 * corner.max(1),
            "{edge} triangles along the step, {corner} in a flat corner"
        );
    }

    #[test]
    fn displace_moves_along_the_normal_and_turns_the_normals() {
        let map = spot_map();
        let dense = tessellate_for_displacement(
            &PlaneGeometry::new(1.0, 1.0),
            &map,
            &TessellateOptions {
                max_edge: 0.02,
                ..Default::default()
            },
        );
        let g = displace(&dense, &map, 0.1, 0.0);
        let pos = &g.get_attribute("position").unwrap().array;
        let nrm = &g.get_attribute("normal").unwrap().array;
        let (mut raised, mut tilted) = (0, 0);
        for i in 0..pos.len() / 3 {
            let z = pos[i * 3 + 2];
            assert!((-1e-5..=0.1 + 1e-5).contains(&z), "displaced to {z}");
            if z > 0.099 {
                raised += 1;
            }
            if nrm[i * 3 + 2] < 0.9 {
                tilted += 1;
            }
        }
        assert!(raised > 50, "the bright square was not raised");
        assert!(tilted > 10, "the step's sides kept the flat normal");
    }
}
