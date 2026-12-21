//! A reconstruction as a triangle mesh plus a homogeneous medium, for
//! renderers that do their own subsurface transport (the threers path
//! tracer's random walk, Cycles, Arnold).
//!
//! The walls become triangles fanned from each wall's first corner, sharing
//! corners, so the mesh is closed and indexed. Corner normals and base colours
//! become vertex attributes; the medium maps to a mean free path per channel
//! (`1/σ_t`, what the threers path tracer calls `subsurface_radius`), with the
//! base colour inverted to the same single-scattering albedo on both sides.

use super::Jade;

#[derive(Clone, Debug, Default)]
pub struct MeshExport {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    /// Linear base colour per vertex.
    pub colors: Vec<[f32; 3]>,
    pub roughness: Vec<f32>,
    pub indices: Vec<u32>,
    /// Mean free path per channel, `1/σ_t`.
    pub mean_free_path: [f32; 3],
    pub ior: f32,
    pub anisotropy: f32,
}

impl Jade {
    pub fn export_mesh(&self) -> MeshExport {
        let s = &self.surface;
        let n = s.position.len();
        let mut out = MeshExport {
            positions: s.position.iter().map(|p| p.to_f32()).collect(),
            normals: (0..n).map(|c| s.normal(c).to_f32()).collect(),
            colors: s
                .base_color
                .iter()
                .map(|c| [c[0] as f32, c[1] as f32, c[2] as f32])
                .collect(),
            roughness: (0..n).map(|c| s.roughness(c) as f32).collect(),
            indices: Vec::new(),
            mean_free_path: self.medium.sigma_t.map(|v| (1.0 / v.max(1e-9)) as f32),
            ior: self.medium.eta as f32,
            anisotropy: self.medium.g as f32,
        };
        for w in 0..self.walls.len() as u32 {
            let c = self.corners_of(w);
            for k in 1..c.len() - 1 {
                out.indices.extend_from_slice(&[c[0], c[k], c[k + 1]]);
            }
        }
        out
    }
}

impl Jade {
    /// [`Jade::export_mesh`] with the corners smoothed by Taubin's λ|μ
    /// filter, which removes the walls' cell-scale crinkle without
    /// shrinking the shape. Path tracers that walk the medium need this: on
    /// the raw walls a random walk leaves and re-enters the surface at every
    /// crinkle.
    pub fn export_mesh_smoothed(&self, iterations: usize) -> MeshExport {
        let mut ex = self.export_mesh();
        let n = ex.positions.len();
        let mut nb: Vec<Vec<u32>> = vec![Vec::new(); n];
        for t in ex.indices.chunks(3) {
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                if !nb[a as usize].contains(&b) {
                    nb[a as usize].push(b);
                    nb[b as usize].push(a);
                }
            }
        }
        let mut p: Vec<[f64; 3]> = ex.positions.iter().map(|v| v.map(|x| x as f64)).collect();
        for _ in 0..iterations {
            for factor in [0.5, -0.53] {
                let next: Vec<[f64; 3]> = (0..n)
                    .map(|i| {
                        if nb[i].is_empty() {
                            return p[i];
                        }
                        let mut m = [0.0; 3];
                        for &j in &nb[i] {
                            for c in 0..3 {
                                m[c] += p[j as usize][c];
                            }
                        }
                        [0, 1, 2].map(|c| p[i][c] + factor * (m[c] / nb[i].len() as f64 - p[i][c]))
                    })
                    .collect();
                p = next;
            }
        }
        ex.positions = p.iter().map(|v| v.map(|x| x as f32)).collect();
        ex
    }
}

impl MeshExport {
    /// Wavefront OBJ with vertex colours (the common `v x y z r g b`
    /// extension) and normals.
    pub fn to_obj(&self) -> String {
        use std::fmt::Write;
        let mut s = String::new();
        let _ = writeln!(
            s,
            "# threers-foam JADE export; mean free path {:?}, ior {}",
            self.mean_free_path, self.ior
        );
        for (p, c) in self.positions.iter().zip(&self.colors) {
            let _ = writeln!(s, "v {} {} {} {} {} {}", p[0], p[1], p[2], c[0], c[1], c[2]);
        }
        for n in &self.normals {
            let _ = writeln!(s, "vn {} {} {}", n[0], n[1], n[2]);
        }
        for t in self.indices.chunks(3) {
            let _ = writeln!(
                s,
                "f {0}//{0} {1}//{1} {2}//{2}",
                t[0] + 1,
                t[1] + 1,
                t[2] + 1
            );
        }
        s
    }
}
