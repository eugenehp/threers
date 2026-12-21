//! Flexes that yield (`flex_yield`, the flex part of `advanceFinish`): the
//! strain past the yield of a cloth's or solid's elements, a cloth's hinges,
//! a shell's cage or an interpolated solid's cells stays in them, kept in
//! `mjData.plastic` (here `Data::rod_state`, one block per flex). A rod's
//! is in [`super::rod`].

use super::flex::*;
use super::math::*;
use super::model::*;
use super::{sleep, Data};

/// `mjCFlex::PlasticMode`: 1 its bending yields, 2 its stretching.
pub fn mode(f: &Flex) -> u8 {
    if f.rigid || f.exact.young <= 0.0 {
        return 0;
    }
    let y = f.exact.stressyield;
    if f.order > 0 && !f.shell {
        return if y[0] > 0.0 && f.edge_equality != 3 {
            2
        } else {
            0
        };
    }
    let stretches = if f.shell {
        f.stiffness.chunks_exact(21).any(|k| k[0] != 0.0)
    } else {
        f.dim >= 2 && f.stiffness.first().is_some_and(|k| *k != 0.0)
    };
    let mut mode = 0;
    if stretches && y[0] > 0.0 {
        mode |= 2;
    }
    if (f.dim == 2 || f.shell) && !f.bending.is_empty() && f.exact.thickness > 0.0 && y[1] > 0.0 {
        mode |= 1;
    }
    if f.dim == 1 && f.order == 0 && !f.rod.is_empty() && y[1] > 0.0 {
        mode |= 1;
    }
    mode
}

/// How many numbers a flex keeps in `mjData.plastic` (`mj_resetPlastic`).
pub fn state_size(f: &Flex) -> usize {
    if f.order > 0 && !f.shell {
        return if f.plastic_mode & 2 != 0 {
            6 * f.cellnum.iter().product::<usize>()
        } else {
            0
        };
    }
    if f.dim == 1 && !f.shell {
        return super::rod::state_size(f);
    }
    let bend = match &f.cage {
        Some(c) => c.edges.len(),
        None => f.edges.len(),
    };
    stretch_size(f) + if f.plastic_mode & 1 != 0 { bend } else { 0 }
}

/// The stretching part of a flex's state, which comes first.
pub fn stretch_size(f: &Flex) -> usize {
    if f.plastic_mode & 2 == 0 {
        return 0;
    }
    match &f.cage {
        Some(c) => c.elem.len(),
        None if f.dim == 2 => f.elem.len(),
        None => 6 * (f.elem.len() / 4),
    }
}

/// The elements' yielded squared-length differences, if stretching yields.
pub fn stretch_state<'a>(f: &Flex, d: &'a Data, fi: usize) -> Option<&'a [f64]> {
    (f.plastic_mode & 2 != 0).then(|| &d.rod_state[fi][..stretch_size(f)])
}

/// The hinges' yielded angles, if bending yields.
pub fn bend_state<'a>(f: &Flex, d: &'a Data, fi: usize) -> Option<&'a [f64]> {
    (f.plastic_mode & 1 != 0).then(|| &d.rod_state[fi][stretch_size(f)..])
}

/// The flexes' part of `advanceFinish`: what the step just taken strained
/// past the yield stays. The vertices are taken where `qvel` carries them.
pub fn advance(m: &Model, d: &mut Data, qvel: &[f64]) {
    if !m.opt.spring || m.flexes.iter().all(|f| f.plastic_mode == 0) {
        return;
    }
    let filter = sleep::filtering(m, d);
    for (fi, f) in m.flexes.iter().enumerate() {
        if f.plastic_mode == 0 || (filter && sleep::flex(m, d, fi) != sleep::State::Awake) {
            continue;
        }
        let mut state = std::mem::take(&mut d.rod_state[fi]);
        if f.order > 0 && !f.shell {
            cells(m, d, fi, qvel, &mut state);
        } else if f.dim == 1 && !f.shell {
            super::rod::plastic_return(m, d, fi, qvel, &mut state);
        } else {
            let h = m.opt.timestep;
            let xpos: Vec<V3> = if f.shell {
                let x = node_xpos(m, d, fi);
                let v = node_gather(m, d, fi, &x, qvel);
                x.iter().zip(&v).map(|(x, v)| add_scl(*x, *v, h)).collect()
            } else {
                let v = gather(m, d, fi, qvel);
                d.flexvert_xpos[fi]
                    .iter()
                    .zip(&v)
                    .map(|(x, v)| add_scl(*x, *v, h))
                    .collect()
            };
            let (stretch, bend) = state.split_at_mut(stretch_size(f));
            if !stretch.is_empty() {
                elements(f, &xpos, stretch);
            }
            if f.plastic_mode & 1 != 0 {
                hinges(f, &xpos, bend);
            }
        }
        d.rod_state[fi] = state;
    }
}

/// An interpolated solid's cells: the strain at each cell's centre, in its
/// corotated frame, returned to the von Mises yield surface.
fn cells(m: &Model, d: &Data, fi: usize, qvel: &[f64], plastic: &mut [f64]) {
    let f = &m.flexes[fi];
    let order = f.order;
    let [_, cy, cz] = f.cellnum;
    let (ny, nz) = (cy * order + 1, cz * order + 1);
    let npe = (order + 1).pow(3);
    let x = node_xpos(m, d, fi);
    let v = node_gather(m, d, fi, &x, qvel);
    let xpos_g: Vec<V3> = x
        .iter()
        .zip(&v)
        .map(|(x, v)| add_scl(*x, *v, m.opt.timestep))
        .collect();
    let yld = f64::max(0.0, f.exact.stressyield[0]);
    for (fe, k) in f.cell_stiffness.iter().enumerate() {
        if k[0] == 0.0 {
            continue;
        }
        let (ci, cj, ck) = (fe / (cy * cz), (fe / cz) % cy, fe % cz);
        let mut gidx = Vec::with_capacity(npe);
        for li in 0..=order {
            for lj in 0..=order {
                for lk in 0..=order {
                    gidx.push(
                        (ci * order + li) * ny * nz + (cj * order + lj) * nz + ck * order + lk,
                    );
                }
            }
        }
        let xc: Vec<V3> = gidx.iter().map(|&g| xpos_g[g]).collect();
        let quat = cell_rotation(order, &xc, cell_dref(f, ci, cj, ck));
        let displ: Vec<V3> = xc
            .iter()
            .zip(&gidx)
            .map(|(x, &g)| sub(rot_vec_quat(*x, quat), f.node0[g]))
            .collect();
        let [dx, dy, dz] = sub(f.node0[gidx[npe - 1]], f.node0[gidx[0]]);
        if dx <= MINVAL || dy <= MINVAL || dz <= MINVAL {
            continue;
        }
        let g = def_gradient([0.5; 3], &displ, order);
        let sp = &mut plastic[6 * fe..6 * fe + 6];
        let e = [
            g[0] / dx - sp[0],
            g[4] / dy - sp[1],
            g[8] / dz - sp[2],
            (g[1] / dy + g[3] / dx) - sp[3],
            (g[2] / dz + g[6] / dx) - sp[4],
            (g[5] / dz + g[7] / dy) - sp[5],
        ];
        let mean = (e[0] + e[1] + e[2]) / 3.0;
        let dev = [e[0] - mean, e[1] - mean, e[2] - mean, e[3], e[4], e[5]];
        // (the shears are engineering strains)
        let square = |s: &[f64]| {
            s[0] * s[0]
                + s[1] * s[1]
                + s[2] * s[2]
                + (s[3] * s[3] + s[4] * s[4] + s[5] * s[5]) / 2.0
        };
        let eps = ((2.0 * square(&dev)) / 3.0).sqrt();
        if eps > yld {
            let scale = 1.0 - yld / eps;
            for c in 0..6 {
                sp[c] += scale * dev[c];
            }
            // Held to a norm of 0.35.
            let n2 = square(sp);
            if n2 > 0.1225 {
                let clamp = 0.35 / n2.sqrt();
                for c in sp.iter_mut() {
                    *c *= clamp;
                }
            }
        }
    }
}

/// `gramDet3D`: the determinant of the Gram matrix of a tetrahedron's
/// squared edge lengths, and its gradient by them.
fn gram_det(q: &[f64; 6]) -> (f64, [f64; 6]) {
    let (a, b, c) = (q[0], q[2], q[4]);
    let d = (q[0] + q[2] - q[1]) / 2.0;
    let e = (q[0] + q[4] - q[5]) / 2.0;
    let f = (q[2] + q[4] - q[3]) / 2.0;
    let (c0, c1, c2) = (b * c - f * f, a * c - e * e, a * b - d * d);
    let (c3, c4, c5) = (e * f - c * d, d * f - b * e, d * e - a * f);
    (
        a * c0 + d * c3 + e * c4,
        [c0 + c3 + c4, -c3, c1 + c3 + c5, -c5, c2 + c4 + c5, -c4],
    )
}

/// The elements' stretching, returned to the von Mises yield surface in the
/// space of their edges' squared lengths; a solid's keeps its volume.
fn elements(f: &Flex, xpos: &[V3], plastic: &mut [f64]) {
    let cage = f.cage.as_ref();
    let dim = if cage.is_some() { 2 } else { f.dim };
    let (ne, stride) = if dim == 2 { (3, 21) } else { (6, 24) };
    let (eelem, edges, rest): (&[usize], &[[usize; 2]], &[f64]) = match cage {
        Some(c) => (&c.elemedge, &c.edges, &c.len0),
        None => (&f.elemedge, &f.edges, &f.edge_length0),
    };
    let yld = f64::max(0.0, f.exact.stressyield[0]);
    let mut deformed = vec![0.0; edges.len()];
    let mut rest_sq = vec![0.0; edges.len()];
    for (e, v) in edges.iter().enumerate() {
        let dif = sub(xpos[v[1]], xpos[v[0]]);
        deformed[e] = dot(dif, dif);
        rest_sq[e] = rest[e] * rest[e];
    }
    for t in 0..plastic.len() / ne {
        let p = &f.stiffness[stride * t..stride * (t + 1)];
        let te = &eelem[ne * t..ne * (t + 1)];
        let sp = &mut plastic[ne * t..ne * (t + 1)];
        let (mut g, mut s) = ([0.0; 6], [0.0; 6]);
        for e in 0..ne {
            g[e] = rest_sq[te[e]];
            s[e] = deformed[te[e]] - g[e] - sp[e];
        }
        let fv = stretch_tension(p, &s, ne);
        let hv = stretch_tension(p, &g, ne);
        // tr(P·K_t), from the packed metric.
        let tr = if dim == 3 {
            let mut tr = g[0] * g[0] * p[0]
                + g[1] * g[1] * p[6]
                + g[2] * g[2] * p[11]
                + g[3] * g[3] * p[15]
                + g[4] * g[4] * p[18]
                + g[5] * g[5] * p[20];
            let (d01, d02, d12) = (g[0] + g[1] - g[2], g[0] + g[2] - g[1], g[1] + g[2] - g[0]);
            let (d04, d05, d45) = (g[0] + g[4] - g[5], g[0] + g[5] - g[4], g[4] + g[5] - g[0]);
            let (d13, d15, d35) = (g[1] + g[3] - g[5], g[1] + g[5] - g[3], g[3] + g[5] - g[1]);
            let (d23, d24, d34) = (g[2] + g[3] - g[4], g[2] + g[4] - g[3], g[3] + g[4] - g[2]);
            let (s0, s1, s2) = (g[0] + g[3], g[1] + g[4], g[2] + g[5]);
            let (d03, d14, d25) = (s1 - s2, s2 - s0, s0 - s1);
            tr += 0.5
                * (d01 * d01 * p[1]
                    + d02 * d02 * p[2]
                    + d12 * d12 * p[7]
                    + d04 * d04 * p[4]
                    + d05 * d05 * p[5]
                    + d45 * d45 * p[19]
                    + d13 * d13 * p[8]
                    + d15 * d15 * p[10]
                    + d35 * d35 * p[17]
                    + d23 * d23 * p[12]
                    + d24 * d24 * p[13]
                    + d34 * d34 * p[16]
                    + d03 * d03 * p[3]
                    + d14 * d14 * p[9]
                    + d25 * d25 * p[14]);
            tr
        } else {
            let (d01, d02, d12) = (g[0] + g[1] - g[2], g[0] + g[2] - g[1], g[1] + g[2] - g[0]);
            g[0] * g[0] * p[0]
                + g[1] * g[1] * p[3]
                + g[2] * g[2] * p[5]
                + 0.5 * (d01 * d01 * p[1] + d02 * d02 * p[2] + d12 * d12 * p[4])
        };
        let g_h = mj_dot(&g, &hv, ne);
        if g_h.abs() <= MINVAL {
            continue;
        }
        let alpha = mj_dot(&g, &fv, ne) / g_h;
        let (mut s_dev, mut f_dev) = ([0.0; 6], [0.0; 6]);
        for e in 0..ne {
            s_dev[e] = s[e] - alpha * g[e];
            f_dev[e] = fv[e] - alpha * hv[e];
        }
        let mu = (tr - g_h / dim as f64) / (ne - 1) as f64;
        if mu <= MINVAL {
            continue;
        }
        let dev2 = f64::max(0.0, mj_dot(&s_dev, &f_dev, ne) / (4.0 * mu));
        let alpha_pos = if dim == 2 { f64::max(0.0, alpha) } else { 0.0 };
        let eps = ((2.0 * dev2) / 3.0 + alpha_pos * alpha_pos).sqrt();
        if eps <= yld || eps.is_nan() {
            continue;
        }
        let scale = 1.0 - yld / eps;
        if dim == 2 {
            for e in 0..3 {
                sp[e] += scale * (s_dev[e] + alpha_pos * g[e]);
                sp[e] = f64::max(sp[e], -0.99 * g[e]);
            }
            continue;
        }
        let mut dev = [0.0; 6];
        for e in 0..6 {
            dev[e] = sp[e] + scale * s_dev[e];
        }
        let beta = mj_dot(&hv, &dev, 6) / g_h;
        for e in 0..6 {
            dev[e] -= beta * g[e];
        }
        // det(G(u·g + dev)) = det(G(g)), the cubic u³ - 3·m2·u - 2·q = 0.
        let mut g_max = 0.0;
        for e in 0..6 {
            g_max = f64::max(g_max, g[e]);
        }
        let mut u = 1.0;
        if g_max > MINVAL {
            let inv = 1.0 / g_max;
            let g_hat = g.map(|x| x * inv);
            let (c3, _) = gram_det(&g_hat);
            let (c0, grad) = gram_det(&dev.map(|x| x * inv));
            let c1 = mj_dot(&grad, &g_hat, 6);
            if c3 > MINVAL {
                let m2 = f64::max(0.0, -c1 / (3.0 * c3));
                let q = (c3 - c0) / (2.0 * c3);
                let cubed = m2 * m2 * m2;
                let q2 = q * q;
                if q >= 0.0 && q2 >= cubed {
                    let w = (q + f64::max(0.0, q2 - cubed).sqrt()).powf(1.0 / 3.0);
                    u = if w > MINVAL { w + m2 / w } else { 0.0 };
                } else if m2 > MINVAL {
                    let root = m2.sqrt();
                    let r = q / (root * m2);
                    u = 2.0 * root * (f64::max(-1.0, f64::min(1.0, r)).acos() / 3.0).cos();
                }
            }
        }
        for e in 0..6 {
            sp[e] = f64::max(dev[e] + (u - 1.0) * g[e], -0.99 * g[e]);
        }
    }
}

/// A cloth's hinges: the dihedral angle past the curvature at which the
/// surface fibres yield stays in the hinge.
fn hinges(f: &Flex, xpos: &[V3], plastic: &mut [f64]) {
    // (`flex_stiffness[6]` holds the thickness)
    let thickness = match f.stiffness.get(6) {
        Some(t) if *t > MINVAL => *t,
        _ => return,
    };
    let (edges, flaps, rest): (&[[usize; 2]], &[[i64; 2]], &[f64]) = match &f.cage {
        Some(c) => (&c.edges, &c.flaps, &c.len0),
        None => (&f.edges, &f.flaps, &f.edge_length0),
    };
    let kappa = 2.0 * f64::max(0.0, f.exact.stressyield[1]) / thickness;
    for e in 0..edges.len() {
        if flaps[e][1] == -1 {
            continue;
        }
        let v = [
            edges[e][0],
            edges[e][1],
            flaps[e][0] as usize,
            flaps[e][1] as usize,
        ];
        let Some((theta, _)) =
            dihedral_angle_grad(xpos[v[0]], xpos[v[1]], xpos[v[2]], xpos[v[3]], true)
        else {
            continue;
        };
        let ed = [1, 2, 3].map(|k| sub(xpos[v[k]], xpos[v[0]]));
        let n1 = cross(ed[0], ed[1]);
        let n2 = cross(ed[2], ed[0]);
        let l0 = rest[e];
        if l0 <= MINVAL {
            continue;
        }
        let y = (norm(n1) + norm(n2)) / (2.0 * l0) * kappa;
        let el = wrap_angle(theta - (f.bending[e] + plastic[e]));
        if el > y {
            plastic[e] = wrap_angle(plastic[e] + el - y);
        } else if el < -y {
            plastic[e] = wrap_angle(plastic[e] + el + y);
        }
    }
}
