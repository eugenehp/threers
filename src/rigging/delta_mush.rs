//! Delta mush: a skinned mesh smoothed where it creases, with its detail put
//! back.
//!
//! Smoothing a posed mesh takes out the pinches and folds that skinning
//! leaves at joints, and its detail with them. So the detail is measured
//! first, on the mesh at rest: how far each vertex stands from the smoothed
//! rest mesh, in the smoothed surface's own frame. Posed, the mesh is
//! smoothed and each vertex put back that far from it in the frame as it
//! lies now (Mancewicz et al., 2014). Rough skin weights then give a clean
//! bend, with no weights repainted.
//!
//! ```
//! use threers::rigging::DeltaMush;
//! use threers::SphereGeometry;
//!
//! let rest = SphereGeometry::new(1.0, 16, 12);
//! let mush = DeltaMush::bind(&rest, 8)?;
//! // (pose `rest` by its skeleton here)
//! let smooth = mush.apply(&rest, 1.0)?;
//! # let _ = smooth;
//! # Ok::<(), threers::rigging::RigError>(())
//! ```

use super::{fail, RigError};
use crate::core::{BufferAttribute, BufferGeometry};
use crate::math::Vector3;
use crate::utils::weld::weld;

/// A mesh's detail over its own smoothed shape, measured at rest.
#[derive(Debug, Clone)]
pub struct DeltaMush {
    /// Which point each vertex is.
    of: Vec<u32>,
    /// A vertex at each point.
    first: Vec<u32>,
    triangles: Vec<[u32; 3]>,
    around: Vec<Vec<u32>>,
    rounds: usize,
    /// Each point off its smoothed place, in the frame there.
    deltas: Vec<Vector3>,
    /// Each vertex's normal in its point's frame, if the mesh had normals.
    normals: Option<Vec<Vector3>>,
}

type Frame = [Vector3; 3];

fn into(f: &Frame, v: Vector3) -> Vector3 {
    Vector3::new(v.dot(f[0]), v.dot(f[1]), v.dot(f[2]))
}

fn out_of(f: &Frame, v: Vector3) -> Vector3 {
    f[0] * v.x + f[1] * v.y + f[2] * v.z
}

impl DeltaMush {
    /// Measures `rest`, a mesh in the pose it was skinned in. `rounds` is how
    /// many times it is smoothed: more reaches further from a joint and
    /// rounds a bend more. Vertices in one place are one point, so a seam
    /// in UVs or normals does not open.
    pub fn bind(rest: &BufferGeometry, rounds: usize) -> Result<DeltaMush, RigError> {
        let Some(all) = rest.positions() else {
            return fail("the mesh has no positions");
        };
        let all: Vec<[f32; 3]> = all.map(|p| p.to_array()).collect();
        if all.iter().flatten().any(|c| !c.is_finite()) {
            return fail("the mesh has a place that is no number");
        }
        let (of, first) = weld(&all);
        let triangles: Vec<[u32; 3]> = (0..rest.triangle_count())
            .map(|t| rest.triangle(t).map(|i| of[i as usize]))
            .filter(|t| t[0] != t[1] && t[1] != t[2] && t[2] != t[0])
            .collect();
        if triangles.is_empty() {
            return fail("the mesh has no triangles");
        }
        let mut around: Vec<Vec<u32>> = vec![Vec::new(); first.len()];
        for t in &triangles {
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                for (a, b) in [(a, b), (b, a)] {
                    if !around[a as usize].contains(&b) {
                        around[a as usize].push(b);
                    }
                }
            }
        }
        let mut mush = DeltaMush {
            of,
            first,
            triangles,
            around,
            rounds,
            deltas: Vec::new(),
            normals: None,
        };
        let points = mush.points(&all);
        let smooth = mush.smooth(&points);
        let frames = mush.frames(&smooth);
        mush.deltas = (0..points.len())
            .map(|i| into(&frames[i], points[i] - smooth[i]))
            .collect();
        mush.normals = rest.get_attribute("normal").map(|n| {
            (n.array.as_chunks::<3>().0.iter().zip(&mush.of))
                .map(|(n, &p)| into(&frames[p as usize], Vector3::new(n[0], n[1], n[2])))
                .collect()
        });
        Ok(mush)
    }

    fn points(&self, all: &[[f32; 3]]) -> Vec<Vector3> {
        let place = |&i: &u32| {
            let [x, y, z] = all[i as usize];
            Vector3::new(x, y, z)
        };
        self.first.iter().map(place).collect()
    }

    /// Each point moved to the middle of its neighbours, `rounds` times.
    fn smooth(&self, points: &[Vector3]) -> Vec<Vector3> {
        let mut now = points.to_vec();
        for _ in 0..self.rounds {
            now = (self.around.iter().zip(&now))
                .map(|(near, &p)| {
                    if near.is_empty() {
                        return p;
                    }
                    let sum = (near.iter()).fold(Vector3::ZERO, |s, &j| s + now[j as usize]);
                    sum * (1.0 / near.len() as f32)
                })
                .collect();
        }
        now
    }

    /// At each point: the way to its first neighbour along the surface, the
    /// way out of it, and the third at right angles to both.
    fn frames(&self, points: &[Vector3]) -> Vec<Frame> {
        let mut out = vec![Vector3::ZERO; points.len()];
        for t in &self.triangles {
            let [a, b, c] = t.map(|i| points[i as usize]);
            let n = (b - a).cross(c - a);
            t.iter()
                .for_each(|&i| out[i as usize] = out[i as usize] + n);
        }
        (0..points.len())
            .map(|i| {
                let n = unit(out[i]).unwrap_or(Vector3::new(0.0, 1.0, 0.0));
                let along = (self.around[i].iter())
                    .find_map(|&j| {
                        let e = points[j as usize] - points[i];
                        unit(e - n * e.dot(n))
                    })
                    .unwrap_or_else(|| {
                        let x = Vector3::new(1.0, 0.0, 0.0);
                        let other = if n.x.abs() < 0.9 {
                            x
                        } else {
                            Vector3::new(0.0, 0.0, 1.0)
                        };
                        n.cross(other).normalize()
                    });
                [along, n, n.cross(along)]
            })
            .collect()
    }

    /// The posed mesh smoothed, with the rest mesh's detail on it. `posed`
    /// is the mesh bound, its vertices moved; `amount` 0 returns it as it is
    /// and 1 the whole effect. Normals come out turned with the surface.
    pub fn apply(&self, posed: &BufferGeometry, amount: f32) -> Result<BufferGeometry, RigError> {
        let Some(all) = posed.positions() else {
            return fail("the mesh has no positions");
        };
        let all: Vec<[f32; 3]> = all.map(|p| p.to_array()).collect();
        if all.len() != self.of.len() {
            return fail(format!(
                "the mesh has {} vertices, and the one measured had {}",
                all.len(),
                self.of.len()
            ));
        }
        let points = self.points(&all);
        let smooth = self.smooth(&points);
        let frames = self.frames(&smooth);
        let moved: Vec<Vector3> = (0..points.len())
            .map(|i| smooth[i] + out_of(&frames[i], self.deltas[i]))
            .collect();
        let mut out = posed.clone();
        let mut places = Vec::with_capacity(all.len() * 3);
        for (v, &p) in self.of.iter().enumerate() {
            let [x, y, z] = all[v];
            // A vertex keeps how far it was from its point: none, welded.
            let was = Vector3::new(x, y, z);
            let to = was + (moved[p as usize] - points[p as usize]);
            places.extend(was.lerp(to, amount).to_array());
        }
        out.set_attribute("position", BufferAttribute::new(places, 3));
        if let (Some(kept), Some(now)) = (&self.normals, posed.get_attribute("normal")) {
            let mut normals = now.array.clone();
            for (v, (n, &p)) in kept.iter().zip(&self.of).enumerate() {
                let Some(slot) = normals.get_mut(v * 3..v * 3 + 3) else {
                    break;
                };
                let was = Vector3::new(slot[0], slot[1], slot[2]);
                let to = out_of(&frames[p as usize], *n);
                let mixed = unit(was.lerp(to, amount)).unwrap_or(to);
                slot.copy_from_slice(&mixed.to_array());
            }
            out.set_attribute("normal", BufferAttribute::new(normals, 3));
        }
        Ok(out)
    }
}

fn unit(v: Vector3) -> Option<Vector3> {
    let l = v.length();
    (l > 1e-20 && l.is_finite()).then(|| v * (1.0 / l))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometries::{CylinderGeometry, SphereGeometry};
    use crate::math::{Matrix4, Quaternion};

    fn moved(g: &BufferGeometry, f: impl Fn(Vector3) -> Vector3) -> BufferGeometry {
        let mut out = g.clone();
        let places: Vec<f32> = (g.positions().unwrap())
            .flat_map(|p| f(p).to_array())
            .collect();
        out.set_attribute("position", BufferAttribute::new(places, 3));
        out
    }

    fn lumpy() -> BufferGeometry {
        let g: BufferGeometry = SphereGeometry::new(1.0, 24, 16).into();
        moved(&g, |p| {
            p * (1.0 + 0.1 * (7.0 * p.x).sin() * (5.0 * p.y + 1.0).cos())
        })
    }

    /// Nothing about the method knows where the mesh is or how it is turned:
    /// a mesh moved as a whole comes back moved as a whole, detail and all.
    #[test]
    fn a_mesh_moved_as_a_whole_comes_back_as_it_was() {
        let rest = lumpy();
        let mush = DeltaMush::bind(&rest, 10).unwrap();
        let q = Quaternion::from_euler_xyz(0.7, -1.9, 2.4).normalize();
        let m = Matrix4::compose(Vector3::new(3.0, -1.0, 0.5), q, Vector3::new(1.0, 1.0, 1.0));
        let posed = moved(&rest, |p| p.apply_matrix4(&m));
        let back = mush.apply(&posed, 1.0).unwrap();
        for (a, b) in back.positions().unwrap().zip(posed.positions().unwrap()) {
            assert!((a - b).length() < 2e-5, "{a:?} {b:?}");
        }
        let (n, rest_n) = (
            back.get_attribute("normal").unwrap(),
            rest.get_attribute("normal").unwrap(),
        );
        for (a, b) in n.array.chunks_exact(3).zip(rest_n.array.chunks_exact(3)) {
            let want = q * Vector3::new(b[0], b[1], b[2]);
            assert!((Vector3::new(a[0], a[1], a[2]) - want).length() < 1e-4);
        }
    }

    #[test]
    fn nothing_is_changed_at_no_amount_or_no_rounds() {
        let rest = lumpy();
        let posed = moved(&rest, |p| Vector3::new(p.x + 0.3 * p.y * p.y, p.y, p.z));
        let same = |a: &BufferGeometry, by: f32| {
            (a.positions().unwrap().zip(posed.positions().unwrap()))
                .all(|(a, b)| (a - b).length() <= by)
        };
        let mush = DeltaMush::bind(&rest, 6).unwrap();
        assert!(same(&mush.apply(&posed, 0.0).unwrap(), 0.0));
        let none = DeltaMush::bind(&rest, 0).unwrap();
        assert!(same(&none.apply(&posed, 1.0).unwrap(), 1e-6));
    }

    /// A tube twisted half a turn over a short span by matrices pinches to a
    /// point in the middle. Delta mush opens the pinch: to four times as wide
    /// here, though not to the tube's own width.
    #[test]
    fn a_pinched_twist_is_opened() {
        let tau = std::f32::consts::TAU;
        let rest: BufferGeometry =
            CylinderGeometry::new(0.5, 0.5, 4.0, 24, 40, true, 0.0, tau).into();
        let mush = DeltaMush::bind(&rest, 12).unwrap();
        // Two bones, the second turned 170 degrees about y, weights crossing
        // over between y = -0.4 and 0.4, blended as matrices.
        let turn = Quaternion::from_axis_angle(Vector3::new(0.0, 1.0, 0.0), 2.967);
        let posed = moved(&rest, |p| {
            let w = ((p.y + 0.4) / 0.8).clamp(0.0, 1.0);
            p * (1.0 - w) + (turn * p) * w
        });
        let radius = |g: &BufferGeometry| {
            (g.positions().unwrap())
                .map(|p| (p.x * p.x + p.z * p.z).sqrt())
                .fold(f32::INFINITY, f32::min)
        };
        let before = radius(&posed);
        let after = radius(&mush.apply(&posed, 1.0).unwrap());
        assert!(before < 0.06, "{before}");
        assert!(after > 3.0 * before && after > 0.15, "{before} {after}");
        // Away from the joint nothing has moved.
        let fixed = mush.apply(&posed, 1.0).unwrap();
        for (a, b) in fixed.positions().unwrap().zip(posed.positions().unwrap()) {
            if b.y.abs() > 1.7 {
                assert!((a - b).length() < 2e-3, "{a:?} {b:?}");
            }
        }
    }

    #[test]
    fn another_mesh_is_refused() {
        let mush = DeltaMush::bind(&lumpy(), 4).unwrap();
        let other: BufferGeometry = SphereGeometry::new(1.0, 8, 6).into();
        assert!(mush.apply(&other, 1.0).is_err());
        assert!(DeltaMush::bind(&BufferGeometry::new(), 4).is_err());
    }
}
