//! Editable subsurface scattering on a Radiant Foam, after JADE
//! (Figueroa-Araneda, Andrade-Loarca et al., *Translucency Needs a Medium*,
//! arXiv:2611.39801).
//!
//! One foam is used twice. Cells inside the object (signed distance below
//! zero at the site) are the **medium**; the Voronoi faces between inside and
//! outside cells — the **walls** — are a closed surface that reflects light.
//! Light reaches the camera along three paths, each computed on the cells:
//!
//! - **surface** reflection off the walls: a rough dielectric (GGX, Smith,
//!   Schlick) plus a diffuse share, with base colour, roughness and a tilted
//!   normal stored per wall corner (Voronoi vertex) and blended across each
//!   wall with mean value coordinates;
//! - **single scattering** in each medium cell the camera ray crosses, lit
//!   through the medium toward the light (Henyey–Greenstein);
//! - **multiple scattering** as diffusion, `−∇·(κ∇φ) + σ_a φ = Q`, solved by
//!   finite volumes on the cells (one SPD system per light, [`diffusion`]).
//!
//! The medium is one extinction per colour channel, one anisotropy `g` and a
//! per-cell single-scattering albedo taken from the nearest wall's base
//! colour (Chiang et al.'s inversion), so recolouring the surface recolours
//! the inside. None of these depend on light or view: editing one and
//! solving again is an edit, with nothing retrained.

pub mod diffusion;
pub mod dipole;
pub mod export;
pub mod optics;
pub mod render;

use crate::foam::{Foam, FoamGeometry};
use crate::vec::V3;

pub use render::{Camera, PointLight};

/// The scattering medium's constants.
#[derive(Clone, Copy, Debug)]
pub struct Medium {
    /// Extinction per channel, per unit length.
    pub sigma_t: [f64; 3],
    /// Henyey–Greenstein anisotropy.
    pub g: f64,
    /// Relative refractive index of the surface.
    pub eta: f64,
}

impl Default for Medium {
    fn default() -> Self {
        Medium {
            sigma_t: [8.0, 12.0, 20.0],
            g: 0.0,
            eta: 1.4,
        }
    }
}

/// A face between an inside and an outside cell.
#[derive(Clone, Copy, Debug)]
pub struct Wall {
    pub inner: u32,
    pub outer: u32,
    /// Range in [`Jade::wall_ring`] of the face's corners, wound
    /// counter-clockwise seen from outside.
    pub ring_start: u32,
    pub ring_len: u32,
    /// Outward unit normal of the face plane.
    pub normal: V3,
    pub area: f64,
    pub centroid: V3,
    /// The smooth surface's position at the wall: the centroid moved along
    /// the smooth normal by the mean offset of the walls around it
    /// ([`Jade::update_surface`]). A single wall's centroid is biased for
    /// the cell it bounds — a shallow cell's wall tends to lie above the
    /// surface — the neighbourhood's mean is not.
    pub surface: V3,
}

/// Per-corner surface parameters. Corners are the Voronoi vertices on the
/// walls.
#[derive(Clone, Debug)]
pub struct Surface {
    pub position: Vec<V3>,
    /// Normal of the signed distance field at the corner (or the mean of the
    /// adjacent walls' when there is no field).
    pub base_normal: Vec<V3>,
    /// Unbounded tilt offsets; the applied tilt is `MAX_TILT·tanh(t)` along
    /// two tangents.
    pub tilt: Vec<[f64; 2]>,
    pub base_color: Vec<[f64; 3]>,
    /// Logits of the convex combination over [`Surface::rough_levels`].
    pub rough_logits: Vec<[f64; 4]>,
    pub rough_levels: [f64; 4],
}

pub const MAX_TILT: f64 = 0.35;

impl Surface {
    pub fn roughness(&self, c: usize) -> f64 {
        let w = softmax4(self.rough_logits[c]);
        (0..4).map(|k| w[k] * self.rough_levels[k]).sum()
    }

    pub fn normal(&self, c: usize) -> V3 {
        let n0 = self.base_normal[c];
        let (t1, t2) = tangent_frame(n0);
        let [a, b] = self.tilt[c];
        (n0 + t1 * (MAX_TILT * a.tanh()) + t2 * (MAX_TILT * b.tanh())).normalize()
    }
}

pub fn softmax4(z: [f64; 4]) -> [f64; 4] {
    let m = z.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
    let e = z.map(|v| (v - m).exp());
    let s: f64 = e.iter().sum();
    e.map(|v| v / s)
}

/// Two unit tangents completing `n` (Duff et al.'s branchless frame).
pub fn tangent_frame(n: V3) -> (V3, V3) {
    let s = if n.z() >= 0.0 { 1.0 } else { -1.0 };
    let a = -1.0 / (s + n.z());
    let b = n.x() * n.y() * a;
    (
        V3::new(1.0 + s * n.x() * n.x() * a, s * b, -s * n.x()),
        V3::new(b, s + n.y() * n.y() * a, -n.y()),
    )
}

/// A reconstruction: foam, walls, surface and medium.
pub struct Jade {
    pub foam: Foam,
    pub geom: FoamGeometry,
    pub inside: Vec<bool>,
    pub walls: Vec<Wall>,
    /// Corner ids of every wall, concatenated.
    pub wall_ring: Vec<u32>,
    /// For each adjacency entry of the foam, the wall on that face (either
    /// direction), or `u32::MAX`.
    pub wall_of_edge: Vec<u32>,
    pub surface: Surface,
    pub medium: Medium,
    /// For each cell inside, the wall whose base colour gives its albedo.
    pub cell_wall: Vec<u32>,
    /// Single-scattering albedo per cell, overriding the one from the walls
    /// (an edit of the inside alone).
    pub albedo_override: Option<Vec<[f64; 3]>>,
    /// Share of the light below the surface that leaves as a Lambertian
    /// reflection at the surface instead of through the medium.
    pub diffuse_share: f64,
    /// Gain on the diffusion term's exitance.
    pub gamma: f64,
    /// Outside runs shorter than this on a path are the walls' crinkle, not a
    /// gap between parts: no Fresnel is applied across them.
    pub crinkle: f64,
    /// The diffusion coefficient's form.
    pub diffusion_model: diffusion::DiffusionModel,
    /// Base colour → single-scattering albedo.
    pub albedo_map: optics::AlbedoMap,
    /// How light scattered more than once is computed.
    pub multiple_scattering: MultipleScattering,
}

/// The model for light scattered more than once below the surface.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MultipleScattering {
    /// Finite-volume diffusion through the inside cells ([`diffusion`]): uses
    /// the object's inside, so light crosses thin parts. Differentiable (the
    /// trainer's adjoint).
    #[default]
    VolumeDiffusion,
    /// The dipole profile summed over the surface ([`dipole`]): each point a
    /// flat semi-infinite medium; no light through thin parts, and less
    /// accurate and slower here than the volume solve. Rendering and editing
    /// only.
    Dipole,
}

impl Jade {
    /// Build from sites and an inside test per site. Sites should cover the
    /// object and a margin around it (see [`sample_sites`]): an inside cell
    /// with an unbounded neighbour gets no wall on that side.
    pub fn new(foam: Foam, inside: Vec<bool>, medium: Medium) -> Jade {
        let geom = foam.geometry();
        let n = foam.len();
        let inside: Vec<bool> = (0..n).map(|i| inside[i] && !foam.unbounded[i]).collect();
        let mut wall_of_edge = vec![u32::MAX; foam.adj.len()];
        let mut walls = Vec::new();
        let mut wall_ring = Vec::new();
        let mut corner_of_tet = std::collections::HashMap::new();
        let mut positions = Vec::new();
        let mut ring = Vec::new();
        for i in 0..n as u32 {
            if !inside[i as usize] {
                continue;
            }
            for &j in foam.neighbors(i) {
                if inside[j as usize] || foam.unbounded[j as usize] {
                    continue;
                }
                foam.face_ring(i, j, &mut ring);
                if ring.len() < 3 {
                    continue;
                }
                let start = wall_ring.len() as u32;
                for &t in &ring {
                    let c = *corner_of_tet.entry(t).or_insert_with(|| {
                        positions.push(foam.corners[t as usize]);
                        positions.len() as u32 - 1
                    });
                    wall_ring.push(c);
                }
                let w = walls.len() as u32;
                let e = foam.edge_index(i, j).unwrap();
                let pi = foam.sites[i as usize];
                let pj = foam.sites[j as usize];
                let normal = (pj - pi).normalize();
                let pts: Vec<V3> = ring.iter().map(|&t| foam.corners[t as usize]).collect();
                let centroid = pts.iter().fold(V3::ZERO, |a, &b| a + b) / pts.len() as f64;
                walls.push(Wall {
                    inner: i,
                    outer: j,
                    ring_start: start,
                    ring_len: ring.len() as u32,
                    normal,
                    area: geom.face_area[e],
                    centroid,
                    surface: centroid,
                });
                wall_of_edge[e] = w;
                wall_of_edge[foam.edge_index(j, i).unwrap()] = w;
            }
        }
        // Corner normals: area-weighted mean of the adjacent walls'.
        let mut base_normal = vec![V3::ZERO; positions.len()];
        for w in &walls {
            for k in 0..w.ring_len {
                let c = wall_ring[(w.ring_start + k) as usize] as usize;
                base_normal[c] += w.normal * w.area;
            }
        }
        for v in &mut base_normal {
            *v = v.normalize();
        }
        let nc = positions.len();
        let surface = Surface {
            position: positions,
            base_normal,
            tilt: vec![[0.0; 2]; nc],
            base_color: vec![[0.8; 3]; nc],
            rough_logits: vec![[0.0; 4]; nc],
            rough_levels: [0.08, 0.2, 0.4, 0.7],
        };
        let mut j = Jade {
            foam,
            geom,
            inside,
            walls,
            wall_ring,
            wall_of_edge,
            surface,
            medium,
            cell_wall: Vec::new(),
            albedo_override: None,
            diffuse_share: 0.0,
            gamma: 1.0,
            crinkle: 0.0,
            diffusion_model: diffusion::DiffusionModel::default(),
            albedo_map: optics::AlbedoMap::default(),
            multiple_scattering: MultipleScattering::default(),
        };
        j.crinkle = 2.0 * j.mean_wall_size();
        j.cell_wall = j.nearest_walls();
        j.update_surface();
        j
    }

    /// Recompute [`Wall::surface`] from the current corner normals: four
    /// rounds over the walls sharing a corner, offsets measured along each
    /// wall's smooth normal. Two leave protruding walls protruding (the
    /// shallow cells that exit through them read their depth long); twelve
    /// start to shrink a curved surface.
    pub fn update_surface(&mut self) {
        let nc = self.surface.position.len();
        let mut walls_of_corner: Vec<Vec<u32>> = vec![Vec::new(); nc];
        for w in 0..self.walls.len() as u32 {
            for &c in self.corners_of(w) {
                walls_of_corner[c as usize].push(w);
            }
        }
        let normals: Vec<V3> = (0..self.walls.len() as u32)
            .map(|w| self.smooth_normal(w))
            .collect();
        let mut pos: Vec<V3> = self.walls.iter().map(|w| w.centroid).collect();
        for _ in 0..4 {
            let next: Vec<V3> = (0..self.walls.len())
                .map(|w| {
                    let n = normals[w];
                    let mut seen = std::collections::HashSet::new();
                    let (mut sum, mut k) = (0.0, 0.0);
                    for &c in self.corners_of(w as u32) {
                        for &v in &walls_of_corner[c as usize] {
                            if seen.insert(v) {
                                sum += (pos[v as usize] - pos[w]).dot(n);
                                k += 1.0;
                            }
                        }
                    }
                    if k > 0.0 {
                        pos[w] + n * (sum / k)
                    } else {
                        pos[w]
                    }
                })
                .collect();
            pos = next;
        }
        for (w, p) in self.walls.iter_mut().zip(pos) {
            w.surface = p;
        }
    }

    /// Replace corner normals by a signed distance field's gradient.
    pub fn set_normals_from_sdf(&mut self, sdf: impl Fn(V3) -> f64) {
        let scale = self.mean_wall_size().max(1e-9) * 0.05;
        for (c, p) in self.surface.position.iter().enumerate() {
            let g = V3::new(
                sdf(*p + V3::new(scale, 0.0, 0.0)) - sdf(*p - V3::new(scale, 0.0, 0.0)),
                sdf(*p + V3::new(0.0, scale, 0.0)) - sdf(*p - V3::new(0.0, scale, 0.0)),
                sdf(*p + V3::new(0.0, 0.0, scale)) - sdf(*p - V3::new(0.0, 0.0, scale)),
            );
            if g.length_sq() > 0.0 {
                self.surface.base_normal[c] = g.normalize();
            }
        }
        self.update_surface();
    }

    pub fn mean_wall_size(&self) -> f64 {
        if self.walls.is_empty() {
            return 0.0;
        }
        self.walls.iter().map(|w| w.area.sqrt()).sum::<f64>() / self.walls.len() as f64
    }

    /// Assign every inside cell the wall nearest its site, by propagating
    /// labels from the boundary cells through the medium (a graph Dijkstra
    /// on Euclidean distance to the seed wall's centroid).
    fn nearest_walls(&self) -> Vec<u32> {
        use std::cmp::Reverse;
        use std::collections::BinaryHeap;
        let n = self.foam.len();
        let mut label = vec![u32::MAX; n];
        let mut best = vec![f64::INFINITY; n];
        let mut heap = BinaryHeap::new();
        let key = |d: f64| Reverse((d * 1e12) as u64);
        for (w, wall) in self.walls.iter().enumerate() {
            let i = wall.inner as usize;
            let d = (self.foam.sites[i] - wall.centroid).length();
            if d < best[i] {
                best[i] = d;
                label[i] = w as u32;
                heap.push((key(d), i as u32));
            }
        }
        while let Some((Reverse(k), i)) = heap.pop() {
            if k != (best[i as usize] * 1e12) as u64 {
                continue;
            }
            let w = label[i as usize];
            let c = self.walls[w as usize].centroid;
            for &j in self.foam.neighbors(i) {
                if !self.inside[j as usize] {
                    continue;
                }
                let d = (self.foam.sites[j as usize] - c).length();
                if d < best[j as usize] {
                    best[j as usize] = d;
                    label[j as usize] = w;
                    heap.push((key(d), j));
                }
            }
        }
        label
    }

    /// Mean base colour of a wall's corners.
    pub fn wall_color(&self, w: u32) -> [f64; 3] {
        let wall = &self.walls[w as usize];
        let mut c = [0.0; 3];
        for k in 0..wall.ring_len {
            let b =
                self.surface.base_color[self.wall_ring[(wall.ring_start + k) as usize] as usize];
            for ch in 0..3 {
                c[ch] += b[ch];
            }
        }
        c.map(|v| v / wall.ring_len as f64)
    }

    /// Single-scattering albedo of an inside cell.
    pub fn albedo(&self, cell: u32) -> [f64; 3] {
        if let Some(o) = &self.albedo_override {
            return o[cell as usize];
        }
        let w = self.cell_wall[cell as usize];
        if w == u32::MAX {
            return [0.5; 3];
        }
        let m = self.albedo_map;
        self.wall_color(w).map(|c| m.eval(c))
    }

    pub fn corners_of(&self, w: u32) -> &[u32] {
        let wall = &self.walls[w as usize];
        &self.wall_ring[wall.ring_start as usize..(wall.ring_start + wall.ring_len) as usize]
    }

    /// Wall area projected onto the smooth surface (the mean of its corners'
    /// base normals). Voronoi walls are a crinkled version of the surface,
    /// about 1.6 times its area; flux leaving through them is flux through
    /// the smooth surface, so the projected area is the one that counts.
    pub fn projected_area(&self, w: u32) -> f64 {
        let wall = &self.walls[w as usize];
        wall.area * wall.normal.dot(self.smooth_normal(w)).max(0.0)
    }

    /// The smooth surface's normal at a wall: the mean of its corners' base
    /// normals. Used wherever the crinkled face normal would put cell-scale
    /// noise into a smooth quantity (Fresnel transmission, projected area).
    pub fn smooth_normal(&self, w: u32) -> V3 {
        let mut n = V3::ZERO;
        for &c in self.corners_of(w) {
            n += self.surface.base_normal[c as usize];
        }
        n.normalize()
    }

    pub fn num_inside(&self) -> usize {
        self.inside.iter().filter(|&&b| b).count()
    }
}

/// Sites for a foam around a shape given by a signed distance: `n_volume`
/// uniform in the box, `n_surface` within a band of the zero level set
/// (rejection-sampled), and a sparse shell on the box's faces so cells near
/// the object are all bounded.
pub fn sample_sites(
    sdf: impl Fn(V3) -> f64,
    lo: V3,
    hi: V3,
    n_volume: usize,
    n_surface: usize,
    band: f64,
    seed: u64,
) -> Vec<V3> {
    let mut s = seed | 1;
    let mut r = move || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        (s >> 11) as f64 / (1u64 << 53) as f64
    };
    let ext = hi - lo;
    let mut pts = Vec::with_capacity(n_volume + n_surface + 1000);
    for _ in 0..n_volume {
        pts.push(lo + V3::new(r(), r(), r()).mul_elem(ext));
    }
    let mut tries = 0usize;
    let mut got = 0;
    while got < n_surface && tries < n_surface * 400 {
        tries += 1;
        let p = lo + V3::new(r(), r(), r()).mul_elem(ext);
        if sdf(p).abs() < band {
            pts.push(p);
            got += 1;
        }
    }
    // Shell: a grid on each face of a box 20% larger.
    let c = (lo + hi) * 0.5;
    let h = ext * 0.6;
    let k = 8;
    for a in 0..=k {
        for b in 0..=k {
            let u = -1.0 + 2.0 * a as f64 / k as f64;
            let v = -1.0 + 2.0 * b as f64 / k as f64;
            for (x, y, z) in [
                (1.0, u, v),
                (-1.0, u, v),
                (u, 1.0, v),
                (u, -1.0, v),
                (u, v, 1.0),
                (u, v, -1.0),
            ] {
                pts.push(c + V3::new(x, y, z).mul_elem(h));
            }
        }
    }
    pts
}

/// A foam and its inside test from a signed distance field.
pub fn from_sdf(sdf: impl Fn(V3) -> f64, sites: &[V3], medium: Medium) -> Jade {
    let (foam, _) = Foam::new(sites);
    let inside = foam.sites.iter().map(|p| sdf(*p) < 0.0).collect();
    let mut j = Jade::new(foam, inside, medium);
    j.set_normals_from_sdf(&sdf);
    j
}
