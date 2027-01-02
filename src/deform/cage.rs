//! Points held inside a cage.

use super::{fail, places, with_places, DeformError};
use crate::core::BufferGeometry;
use crate::math::Vector3;

/// Points bound to a closed mesh of triangles round them.
///
/// Each point is a blend of the cage's corners, by shares that are smooth
/// across the cage and add up to the point itself (mean value coordinates:
/// Ju, Schaefer and Warren, 2005). Move the corners and the blend moves: a
/// cage moved, turned or scaled as a whole carries its points exactly, and
/// a corner pulled alone carries those near it most.
///
/// ```
/// use threers::deform::Cage;
/// use threers::{BoxGeometry, SphereGeometry};
///
/// let cage = BoxGeometry::new(2.0, 2.0, 2.0);
/// let ball = SphereGeometry::new(0.8, 16, 12);
/// let held = Cage::bind(&cage, &ball)?;
/// let same = held.apply(&cage, &ball)?; // an unmoved cage moves nothing
/// # let _ = same;
/// # Ok::<(), threers::deform::DeformError>(())
/// ```
#[derive(Debug, Clone)]
pub struct Cage {
    corners: usize,
    /// For each point, its share of each corner it has any of.
    pub(super) shares: Vec<Vec<(u32, f32)>>,
}

impl Cage {
    /// Binds `mesh`'s vertices to `cage`, both as they are now. The cage
    /// should be closed, its triangles all facing out or all in; the mesh
    /// is best inside it, though points outside are carried too.
    pub fn bind(cage: &BufferGeometry, mesh: &BufferGeometry) -> Result<Cage, DeformError> {
        Cage::bind_points(cage, &places(mesh)?)
    }

    /// Binds any points.
    pub fn bind_points(cage: &BufferGeometry, points: &[Vector3]) -> Result<Cage, DeformError> {
        let at = places(cage)?;
        let triangles: Vec<[u32; 3]> = (0..cage.triangle_count())
            .map(|t| cage.triangle(t))
            .collect();
        if triangles.is_empty() {
            return fail("the cage has no triangles");
        }
        let f64s = |p: Vector3| [p.x as f64, p.y as f64, p.z as f64];
        let at: Vec<[f64; 3]> = at.into_iter().map(f64s).collect();
        let size = (at.iter().flatten()).fold(0.0f64, |s, c| s.max(c.abs()));
        let shares = (points.iter())
            .map(|&p| shares(&at, &triangles, f64s(p), size.max(1e-300)))
            .collect();
        Ok(Cage {
            corners: at.len(),
            shares,
        })
    }

    /// Where the bound points are for the cage as it is now: the one bound,
    /// its vertices moved.
    pub fn points(&self, cage: &BufferGeometry) -> Result<Vec<Vector3>, DeformError> {
        let at = places(cage)?;
        if at.len() != self.corners {
            return fail(format!(
                "the cage has {} vertices, and the one bound had {}",
                at.len(),
                self.corners
            ));
        }
        let out = (self.shares.iter())
            .map(|row| {
                let mut sum = [0.0f64; 3];
                for &(i, w) in row {
                    let p = at[i as usize];
                    sum[0] += p.x as f64 * w as f64;
                    sum[1] += p.y as f64 * w as f64;
                    sum[2] += p.z as f64 * w as f64;
                }
                Vector3::new(sum[0] as f32, sum[1] as f32, sum[2] as f32)
            })
            .collect();
        Ok(out)
    }

    /// `mesh`, the one bound, with its vertices carried by the cage as it
    /// is now.
    pub fn apply(
        &self,
        cage: &BufferGeometry,
        mesh: &BufferGeometry,
    ) -> Result<BufferGeometry, DeformError> {
        let moved = self.points(cage)?;
        if mesh.positions().map_or(0, |p| p.count()) != moved.len() {
            return fail("the mesh is not the one bound");
        }
        Ok(with_places(mesh, &moved))
    }
}

type V = [f64; 3];

fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V, b: V) -> V {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn norm(a: V) -> f64 {
    dot(a, a).sqrt()
}

fn sparse(all: Vec<f64>) -> Vec<(u32, f32)> {
    let sum: f64 = all.iter().sum();
    (all.iter().enumerate())
        .filter(|w| *w.1 != 0.0)
        .map(|(i, w)| (i as u32, (w / sum) as f32))
        .collect()
}

/// A point's shares of a cage's corners.
fn shares(at: &[V], triangles: &[[u32; 3]], x: V, size: f64) -> Vec<(u32, f32)> {
    let near = 1e-9 * size;
    let mut total = vec![0.0f64; at.len()];
    for t in triangles {
        let p = t.map(|i| at[i as usize]);
        let d = p.map(|p| norm(sub(p, x)));
        // On a corner: all that corner's.
        if let Some(k) = (0..3).find(|&k| d[k] < near) {
            return vec![(t[k], 1.0)];
        }
        let u = [0, 1, 2].map(|k| sub(p[k], x).map(|c| c / d[k]));
        let l = [0, 1, 2].map(|k| norm(sub(u[(k + 1) % 3], u[(k + 2) % 3])));
        let theta = l.map(|l| 2.0 * (l / 2.0).clamp(-1.0, 1.0).asin());
        let h = (theta[0] + theta[1] + theta[2]) / 2.0;
        if std::f64::consts::PI - h < 1e-9 {
            // On this triangle: its three corners', by areas.
            let w = [0, 1, 2].map(|k| theta[k].sin() * d[(k + 1) % 3] * d[(k + 2) % 3]);
            let mut only = vec![0.0; at.len()];
            for k in 0..3 {
                only[t[k] as usize] += w[k];
            }
            return sparse(only);
        }
        let (sh, det) = (h.sin(), dot(u[0], cross(u[1], u[2])));
        let c = [0, 1, 2].map(|k| {
            let (a, b) = (theta[(k + 1) % 3], theta[(k + 2) % 3]);
            2.0 * sh * (h - theta[k]).sin() / (a.sin() * b.sin()) - 1.0
        });
        let s = c.map(|c| det.signum() * (1.0 - c * c).max(0.0).sqrt());
        // In the triangle's plane but outside it: it has no say.
        if s.iter().any(|s| s.abs() < 1e-9) {
            continue;
        }
        for k in 0..3 {
            let (a, b) = ((k + 1) % 3, (k + 2) % 3);
            let w = (theta[k] - c[a] * theta[b] - c[b] * theta[a]) / (d[k] * theta[a].sin() * s[b]);
            total[t[k] as usize] += w;
        }
    }
    sparse(total)
}
