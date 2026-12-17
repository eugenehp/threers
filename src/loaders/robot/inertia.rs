//! A body's mass from its geoms, as MuJoCo's compiler works it out
//! (`mjCGeom::SetInertia`, `mjCBody::InertiaFromGeom`): every geom counts,
//! whether it collides or not, by its `mass` or its `density` times its
//! volume — or its area, for a `shellinertia` geom.

use super::{GeomShape, Inertial, Pose};
use crate::core::BufferGeometry;
use crate::math::Vector3;
use std::f32::consts::PI;

/// A geom's mass, centre and inertia about that centre, in the geom's
/// frame; `None` for what has no mass (planes, height fields, an empty
/// mesh).
pub(super) fn geom_inertial(
    shape: &GeomShape,
    mass: Option<f32>,
    density: f32,
    shell: bool,
) -> Option<Inertial> {
    let diagonal = |m: f32, d: [f32; 3]| Inertial {
        mass: m,
        center: Vector3::ZERO,
        inertia: [d[0], d[1], d[2], 0.0, 0.0, 0.0],
    };
    let volume = match *shape {
        GeomShape::Sphere { radius: r } => {
            if shell {
                4.0 * PI * r * r
            } else {
                4.0 * PI * r * r * r / 3.0
            }
        }
        GeomShape::Capsule {
            radius: r,
            half_length,
        } => {
            let h = 2.0 * half_length;
            if shell {
                4.0 * PI * r * r + 2.0 * PI * r * h
            } else {
                PI * (r * r * h + 4.0 * r * r * r / 3.0)
            }
        }
        GeomShape::Cylinder {
            radius: r,
            half_length,
        } => {
            let h = 2.0 * half_length;
            if shell {
                2.0 * PI * r * r + 2.0 * PI * r * h
            } else {
                PI * r * r * h
            }
        }
        GeomShape::Box { half_extents: s } => {
            if shell {
                8.0 * (s.x * s.y + s.y * s.z + s.z * s.x)
            } else {
                8.0 * s.x * s.y * s.z
            }
        }
        GeomShape::Ellipsoid { radii: s } => {
            if shell {
                // Thomsen's approximation, as MuJoCo has it.
                let p = 1.6075f32;
                let t = (s.x * s.y).powf(p) + (s.y * s.z).powf(p) + (s.z * s.x).powf(p);
                4.0 * PI * (t / 3.0).powf(1.0 / p)
            } else {
                4.0 * PI * s.x * s.y * s.z / 3.0
            }
        }
        GeomShape::Mesh { ref geometry } => {
            let (v, center, unit) = mesh_inertia(geometry, shell)?;
            let m = mass.unwrap_or(density * v);
            return Some(Inertial {
                mass: m,
                center,
                inertia: unit.map(|x| x * m),
            });
        }
        GeomShape::Plane { .. } | GeomShape::HeightField { .. } => return None,
    };
    let m = mass.unwrap_or(density * volume);
    Some(match *shape {
        GeomShape::Sphere { radius: r } => {
            let i = if shell { 2.0 / 3.0 } else { 2.0 / 5.0 } * m * r * r;
            diagonal(m, [i; 3])
        }
        GeomShape::Capsule {
            radius: r,
            half_length,
        } => {
            let h = 2.0 * half_length;
            if shell {
                let sphere_area = 4.0 * PI * r * r;
                let ms = m * sphere_area / (sphere_area + 2.0 * PI * r * h);
                let mc = m - ms;
                let hs_com = r / 2.0;
                let hs_pos = half_length + hs_com;
                let side = mc * (6.0 * r * r + h * h) / 12.0
                    + 2.0 * ms * r * r / 3.0
                    + ms * (hs_pos * hs_pos - hs_com * hs_com);
                diagonal(m, [side, side, mc * r * r + 2.0 * ms * r * r / 3.0])
            } else {
                let ms = m * 4.0 * r / (4.0 * r + 3.0 * h);
                let mc = m - ms;
                let si = 2.0 * ms * r * r / 5.0;
                let side =
                    mc * (3.0 * r * r + h * h) / 12.0 + si + ms * h * (3.0 * r + 2.0 * h) / 8.0;
                diagonal(m, [side, side, mc * r * r / 2.0 + si])
            }
        }
        GeomShape::Cylinder {
            radius: r,
            half_length,
        } => {
            let h = 2.0 * half_length;
            if shell {
                let disk = PI * r * r;
                let md = m * disk / (2.0 * disk + 2.0 * PI * r * h);
                let mc = m - 2.0 * md;
                let side = mc * (6.0 * r * r + h * h) / 12.0
                    + 2.0 * (md * r * r / 4.0 + md * half_length * half_length);
                diagonal(m, [side, side, mc * r * r + 2.0 * md * r * r / 2.0])
            } else {
                let side = m * (3.0 * r * r + h * h) / 12.0;
                diagonal(m, [side, side, m * r * r / 2.0])
            }
        }
        GeomShape::Box { half_extents: s } => {
            let (x, y, z) = (s.x * s.x, s.y * s.y, s.z * s.z);
            if shell {
                // Six faces, each a thin plate, as MuJoCo sums them.
                let area = 8.0 * (s.x * s.y + s.y * s.z + s.z * s.x);
                let (axy, ayz, azx) = (4.0 * s.x * s.y, 4.0 * s.y * s.z, 4.0 * s.z * s.x);
                let (mxy, myz, mzx) = (m * axy / area, m * ayz / area, m * azx / area);
                let ix = 2.0 * (myz * (y + z) / 3.0 + mxy * (y / 3.0 + z) + mzx * (z / 3.0 + y));
                let iy = 2.0 * (mzx * (x + z) / 3.0 + mxy * (x / 3.0 + z) + myz * (z / 3.0 + x));
                let iz = 2.0 * (mxy * (x + y) / 3.0 + myz * (y / 3.0 + x) + mzx * (x / 3.0 + y));
                diagonal(m, [ix, iy, iz])
            } else {
                diagonal(m, [m * (y + z) / 3.0, m * (x + z) / 3.0, m * (x + y) / 3.0])
            }
        }
        GeomShape::Ellipsoid { radii: s } => {
            let (x, y, z) = (s.x * s.x, s.y * s.y, s.z * s.z);
            if shell {
                // MuJoCo takes a solid ellipsoid less a hair smaller one, by
                // a difference of 1e-6; this is that difference's limit,
                // which f32 could not take as a difference:
                // m/5 · (b² + c² + 2abc(b + c)/(ab + bc + ca)) about x.
                let (a, b, c) = (s.x, s.y, s.z);
                let k = 2.0 * a * b * c / (a * b + b * c + c * a);
                diagonal(
                    m,
                    [
                        m * (y + z + k * (b + c)) / 5.0,
                        m * (x + z + k * (a + c)) / 5.0,
                        m * (x + y + k * (a + b)) / 5.0,
                    ],
                )
            } else {
                diagonal(m, [m * (y + z) / 5.0, m * (x + z) / 5.0, m * (x + y) / 5.0])
            }
        }
        _ => unreachable!(),
    })
}

/// A triangle mesh's volume (or area, as a shell), centre, and inertia
/// about that centre per unit mass — exact, by summing the signed
/// tetrahedra each triangle makes with the origin (or the triangles
/// themselves). An inside-out mesh counts by its size.
fn mesh_inertia(g: &BufferGeometry, shell: bool) -> Option<(f32, Vector3, [f32; 6])> {
    let p = &g.get_attribute("position")?.array;
    let vertex = |i: usize| Vector3::new(p[3 * i] as f32, p[3 * i + 1] as f32, p[3 * i + 2] as f32);
    let n = p.len() / 3;
    let triangles: Vec<[usize; 3]> = match &g.index {
        Some(ix) => ix
            .chunks_exact(3)
            .map(|t| [t[0] as usize, t[1] as usize, t[2] as usize])
            .collect(),
        None => (0..n / 3).map(|t| [3 * t, 3 * t + 1, 3 * t + 2]).collect(),
    };
    // Accumulated in f64: a mesh far from its origin loses the inertia to
    // cancellation in f32.
    let mut size = 0.0f64;
    let mut first = [0.0f64; 3];
    // Second moments ∫xx, ∫yy, ∫zz, ∫xy, ∫xz, ∫yz.
    let mut second = [0.0f64; 6];
    let d = |v: Vector3| [v.x as f64, v.y as f64, v.z as f64];
    for t in triangles {
        if t.iter().any(|&i| i >= n) {
            continue;
        }
        let (a, b, c) = (d(vertex(t[0])), d(vertex(t[1])), d(vertex(t[2])));
        let cross = [
            (b[1] - a[1]) * (c[2] - a[2]) - (b[2] - a[2]) * (c[1] - a[1]),
            (b[2] - a[2]) * (c[0] - a[0]) - (b[0] - a[0]) * (c[2] - a[2]),
            (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]),
        ];
        // A tetrahedron with the origin (weights 1/4 each, second moment
        // (Σ vi·vj + Σ vi²)/20 · 6V), or a triangle (centroid weights 1/3,
        // second moment (Σ vi·vj + Σ vi²)/12 · A).
        let (w, centroid_n, moment_n, pts) = if shell {
            let area =
                0.5 * (cross[0] * cross[0] + cross[1] * cross[1] + cross[2] * cross[2]).sqrt();
            (area, 3.0, 12.0, vec![a, b, c])
        } else {
            let v = (a[0] * cross[0] + a[1] * cross[1] + a[2] * cross[2]) / 6.0;
            (v, 4.0, 20.0, vec![[0.0; 3], a, b, c])
        };
        size += w;
        for k in 0..3 {
            first[k] += w * pts.iter().map(|p| p[k]).sum::<f64>() / centroid_n;
        }
        let pair = |i: usize, j: usize| -> f64 {
            let s: f64 =
                pts.iter().map(|p| p[i]).sum::<f64>() * pts.iter().map(|p| p[j]).sum::<f64>();
            let q: f64 = pts.iter().map(|p| p[i] * p[j]).sum();
            s + q
        };
        // ∫ x_i x_j over a simplex: (ΣxΣx + Σxx) / (n(n+1)) · size, with
        // n + 1 points: 20 for a tetrahedron, 12 for a triangle.
        for (k, (i, j)) in [(0, 0), (1, 1), (2, 2), (0, 1), (0, 2), (1, 2)]
            .into_iter()
            .enumerate()
        {
            second[k] += w * pair(i, j) / moment_n;
        }
    }
    if size.abs() < 1e-18 {
        return None;
    }
    let sign = size.signum();
    let (size, first, second) = (
        size * sign,
        first.map(|x| x * sign),
        second.map(|x| x * sign),
    );
    let c = first.map(|x| x / size);
    // Second moments about the centre, per unit mass.
    let s = [
        second[0] / size - c[0] * c[0],
        second[1] / size - c[1] * c[1],
        second[2] / size - c[2] * c[2],
        second[3] / size - c[0] * c[1],
        second[4] / size - c[0] * c[2],
        second[5] / size - c[1] * c[2],
    ];
    let inertia = [s[1] + s[2], s[0] + s[2], s[0] + s[1], -s[3], -s[4], -s[5]].map(|x| x as f32);
    Some((
        size as f32,
        Vector3::new(c[0] as f32, c[1] as f32, c[2] as f32),
        inertia,
    ))
}

/// Inertials in the body's frame, each at its pose, summed into one about
/// their common centre.
pub(super) fn combine(parts: &[(Inertial, Pose)]) -> Option<Inertial> {
    let mass: f32 = parts.iter().map(|(m, _)| m.mass).sum();
    if !(mass > 0.0) {
        return None;
    }
    let com = parts.iter().fold(Vector3::ZERO, |acc, (m, p)| {
        acc + p.transform_point(m.center) * m.mass
    }) * (1.0 / mass);
    let mut t = [0.0f32; 6];
    for (m, p) in parts {
        let r = Inertial::rotate_tensor(m.inertia, p.rotation);
        let d = p.transform_point(m.center) - com;
        let dd = d.dot(d);
        let shift = [
            m.mass * (dd - d.x * d.x),
            m.mass * (dd - d.y * d.y),
            m.mass * (dd - d.z * d.z),
            -m.mass * d.x * d.y,
            -m.mass * d.x * d.z,
            -m.mass * d.y * d.z,
        ];
        for k in 0..6 {
            t[k] += r[k] + shift[k];
        }
    }
    Some(Inertial {
        mass,
        center: com,
        inertia: t,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometries::BoxGeometry;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() <= 1e-4 * b.abs().max(1e-6)
    }

    /// A mesh box weighs and turns as the primitive box does.
    #[test]
    fn mesh_box_matches_the_primitive() {
        let g = BoxGeometry::new(0.4, 0.2, 0.1);
        let mesh = geom_inertial(
            &GeomShape::Mesh {
                geometry: std::sync::Arc::new(g),
            },
            None,
            1000.0,
            false,
        )
        .unwrap();
        let prim = geom_inertial(
            &GeomShape::Box {
                half_extents: Vector3::new(0.2, 0.1, 0.05),
            },
            None,
            1000.0,
            false,
        )
        .unwrap();
        assert!(
            close(mesh.mass, prim.mass),
            "{} vs {}",
            mesh.mass,
            prim.mass
        );
        for k in 0..3 {
            assert!(
                close(mesh.inertia[k], prim.inertia[k]),
                "{:?} vs {:?}",
                mesh.inertia,
                prim.inertia
            );
        }
        assert!(mesh.center.length() < 1e-5);
    }

    /// MuJoCo's capsule: volume πr²h + 4/3πr³, and its axial inertia that of
    /// a cylinder plus a sphere of the same radius.
    #[test]
    fn capsule_as_mujoco_has_it() {
        let c = geom_inertial(
            &GeomShape::Capsule {
                radius: 0.1,
                half_length: 0.2,
            },
            None,
            1000.0,
            false,
        )
        .unwrap();
        let v = PI * (0.01 * 0.4 + 4.0 * 0.001 / 3.0);
        assert!(close(c.mass, 1000.0 * v));
        let (mc, ms) = (1000.0 * PI * 0.01 * 0.4, 1000.0 * 4.0 * PI * 0.001 / 3.0);
        assert!(close(c.inertia[2], mc * 0.01 / 2.0 + 2.0 * ms * 0.01 / 5.0));
    }

    /// A shell sphere's inertia is ⅔ m r²; a given mass wins over density.
    #[test]
    fn shells_and_given_masses() {
        let s = geom_inertial(&GeomShape::Sphere { radius: 0.5 }, Some(2.0), 1000.0, true).unwrap();
        assert_eq!(s.mass, 2.0);
        assert!(close(s.inertia[0], 2.0 / 3.0 * 2.0 * 0.25));
        assert!(geom_inertial(
            &GeomShape::Plane {
                half_size: (1.0, 1.0)
            },
            None,
            1000.0,
            false
        )
        .is_none());
    }
}
