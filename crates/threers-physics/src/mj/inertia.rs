//! A body's mass from its geoms in double precision, as MuJoCo's compiler
//! has it (`mjCGeom::SetInertia`, `mjCBody::InertiaFromGeom`) — the
//! loader's single-precision sum would break symmetries MuJoCo keeps
//! exact (a capsule's two equal moments).

use super::math::*;
use super::model::{Geom, GeomType};
use std::f64::consts::PI;

/// A primitive geom's mass and principal moments in its own frame; `None`
/// for planes. A height field weighs as its box does.
pub fn geom_mass(g: &Geom, mass: Option<f64>, density: f64, shell: bool) -> Option<(f64, V3)> {
    let s = g.size;
    let volume = match g.ty {
        GeomType::Sphere => {
            if shell {
                4.0 * PI * s[0] * s[0]
            } else {
                4.0 * PI * s[0] * s[0] * s[0] / 3.0
            }
        }
        GeomType::Capsule => {
            let h = 2.0 * s[1];
            if shell {
                4.0 * PI * s[0] * s[0] + 2.0 * PI * s[0] * h
            } else {
                PI * (s[0] * s[0] * h + 4.0 * s[0] * s[0] * s[0] / 3.0)
            }
        }
        GeomType::Cylinder => {
            let h = 2.0 * s[1];
            if shell {
                2.0 * PI * s[0] * s[0] + 2.0 * PI * s[0] * h
            } else {
                PI * s[0] * s[0] * h
            }
        }
        GeomType::Box | GeomType::HField => {
            if shell {
                8.0 * (s[0] * s[1] + s[1] * s[2] + s[2] * s[0])
            } else {
                s[0] * s[1] * s[2] * 8.0
            }
        }
        GeomType::Ellipsoid => {
            if shell {
                let p = 1.6075f64;
                let t = (s[0] * s[1]).powf(p) + (s[1] * s[2]).powf(p) + (s[2] * s[0]).powf(p);
                4.0 * PI * (t / 3.0).powf(1.0 / p)
            } else {
                4.0 * PI * s[0] * s[1] * s[2] / 3.0
            }
        }
        GeomType::Mesh | GeomType::Sdf => g.mesh.as_ref()?.volume,
        _ => return None,
    };
    let m = mass.unwrap_or(density * volume);
    let i = match g.ty {
        GeomType::Mesh | GeomType::Sdf => {
            let b = g.mesh.as_ref()?.boxsz;
            [
                m * (b[1] * b[1] + b[2] * b[2]) / 3.0,
                m * (b[0] * b[0] + b[2] * b[2]) / 3.0,
                m * (b[0] * b[0] + b[1] * b[1]) / 3.0,
            ]
        }
        GeomType::Sphere => {
            [if shell {
                2.0 * m * s[0] * s[0] / 3.0
            } else {
                2.0 * m * s[0] * s[0] / 5.0
            }; 3]
        }
        GeomType::Capsule => {
            let (r, hh) = (s[0], s[1]);
            let h = 2.0 * hh;
            if shell {
                let asph = 4.0 * PI * r * r;
                let ms = m * asph / (asph + 2.0 * PI * r * h);
                let mc = m - ms;
                let hs_com = r / 2.0;
                let hs_pos = hh + hs_com;
                let side = mc * (6.0 * r * r + h * h) / 12.0
                    + (2.0 * ms * r * r / 3.0 + ms * (hs_pos * hs_pos - hs_com * hs_com));
                [side, side, mc * r * r + 2.0 * ms * r * r / 3.0]
            } else {
                let ms = m * 4.0 * r / (4.0 * r + 3.0 * h);
                let mc = m - ms;
                let si = 2.0 * ms * r * r / 5.0;
                let side =
                    mc * (3.0 * r * r + h * h) / 12.0 + (si + ms * h * (3.0 * r + 2.0 * h) / 8.0);
                [side, side, mc * r * r / 2.0 + si]
            }
        }
        GeomType::Cylinder => {
            let (r, hh) = (s[0], s[1]);
            let h = 2.0 * hh;
            if shell {
                let ad = PI * r * r;
                let md = m * ad / (2.0 * ad + 2.0 * PI * r * h);
                let mc = m - 2.0 * md;
                let side =
                    mc * (6.0 * r * r + h * h) / 12.0 + 2.0 * (md * r * r / 4.0 + md * hh * hh);
                [side, side, mc * r * r + 2.0 * (md * r * r / 2.0)]
            } else {
                let side = m * (3.0 * r * r + h * h) / 12.0;
                [side, side, m * r * r / 2.0]
            }
        }
        GeomType::Box | GeomType::HField => {
            let (x, y, z) = (s[0] * s[0], s[1] * s[1], s[2] * s[2]);
            if shell {
                let (lx, ly, lz) = (2.0 * s[0], 2.0 * s[1], 2.0 * s[2]);
                let (a0, a1, a2) = (lx * ly, ly * lz, lz * lx);
                let at = 2.0 * (a0 + a1 + a2);
                let (m0, m1, m2) = (m * a0 / at, m * a1 / at, m * a2 / at);
                [
                    2.0 * (m0 * z
                        + m2 * y
                        + m0 * ly * ly / 12.0
                        + m1 * (ly * ly + lz * lz) / 12.0
                        + m2 * lz * lz / 12.0),
                    2.0 * (m0 * z
                        + m1 * x
                        + m0 * lx * lx / 12.0
                        + m1 * lz * lz / 12.0
                        + m2 * (lx * lx + lz * lz) / 12.0),
                    2.0 * (m1 * x
                        + m2 * y
                        + m0 * (lx * lx + ly * ly) / 12.0
                        + m1 * ly * ly / 12.0
                        + m2 * lx * lx / 12.0),
                ]
            } else {
                [m * (y + z) / 3.0, m * (x + z) / 3.0, m * (x + y) / 3.0]
            }
        }
        GeomType::Ellipsoid => {
            let (x, y, z) = (s[0] * s[0], s[1] * s[1], s[2] * s[2]);
            if shell {
                // A solid ellipsoid 1e-6 larger, less the solid one.
                let eps = 1e-6;
                let va = 4.0 * PI * s[0] * s[1] * s[2] / 3.0;
                let (ae, be, ce) = (s[0] + eps, s[1] + eps, s[2] + eps);
                let vb = 4.0 * PI * ae * be * ce / 3.0;
                let density = m / (vb - va);
                let (ma, mb) = (va * density, vb * density);
                [
                    mb * (be * be + ce * ce) / 5.0 - ma * (y + z) / 5.0,
                    mb * (ae * ae + ce * ce) / 5.0 - ma * (x + z) / 5.0,
                    mb * (ae * ae + be * be) / 5.0 - ma * (x + y) / 5.0,
                ]
            } else {
                [m * (y + z) / 5.0, m * (x + z) / 5.0, m * (x + y) / 5.0]
            }
        }
        _ => return None,
    };
    Some((m, i))
}

/// Bodies' inertials from their geoms, MuJoCo's way: one geom's frame as
/// it is, more summed about their common centre and decomposed.
pub fn from_geoms(parts: &[(f64, V3, V3, Q4)]) -> Option<(V3, Q4, f64, V3)> {
    let sel: Vec<&(f64, V3, V3, Q4)> = parts.iter().filter(|p| p.0 > 1e-14).collect();
    match sel.as_slice() {
        [] => None,
        [(m, i, pos, quat)] => Some((*pos, *quat, *m, *i)),
        _ => {
            let mass: f64 = sel.iter().map(|p| p.0).sum();
            let sum = sel.iter().fold([0.0; 3], |a, p| add_scl(a, p.2, p.0));
            let com = [sum[0] / mass, sum[1] / mass, sum[2] / mass];
            let mut t = [0.0; 6];
            for (m, i, pos, quat) in sel.iter().map(|p| (p.0, p.1, p.2, p.3)) {
                let r = user_quat_to_mat(quat);
                // R·diag(i)·Rᵀ (`mjuu_globalinertia`).
                let g = |a: usize, b: usize| {
                    let e = |k: usize| r[3 * a + k] * (r[3 * b + k] * i[k]);
                    e(0) + e(1) + e(2)
                };
                let v = sub(pos, com);
                let full = [g(0, 0), g(1, 1), g(2, 2), g(0, 1), g(0, 2), g(1, 2)];
                // The shift to the common centre (`mjuu_offcenter`).
                let off = [
                    m * (v[1] * v[1] + v[2] * v[2]),
                    m * (v[0] * v[0] + v[2] * v[2]),
                    m * (v[0] * v[0] + v[1] * v[1]),
                    -m * v[0] * v[1],
                    -m * v[0] * v[2],
                    -m * v[1] * v[2],
                ];
                for k in 0..6 {
                    t[k] = t[k] + full[k] + off[k];
                }
            }
            let full = [t[0], t[3], t[4], t[3], t[1], t[5], t[4], t[5], t[2]];
            let (moments, quat) = eig3(&full);
            Some((com, quat, mass, moments))
        }
    }
}
