//! Rendering a reconstruction under a point light.
//!
//! [`Jade::light`] does the per-light work once: walks from every inside
//! cell to the light (the unscattered light each cell receives and how much
//! medium it crossed) and solves the diffusion system for each channel. A
//! camera ray then costs one walk: to the first wall (surface reflection and
//! the diffusion exitance there), on through the medium (single scattering),
//! and from the hit point to the light (the surface's shadow, attenuated
//! through any medium in between rather than blocked).
//!
//! [`Jade::trace`] returns each term separately ([`RayTerms`]) so a learned
//! correction can reweight them; [`RayTerms::physics`] composes them as
//! `S + (1 − s)(L¹ + L^ms)`.

use super::diffusion::{self, System};
use super::{optics, Jade};
use crate::vec::V3;

#[derive(Clone, Copy, Debug)]
pub struct PointLight {
    pub position: V3,
    /// Radiant intensity per channel (W/sr, or any consistent unit).
    pub intensity: [f64; 3],
}

/// A pinhole camera.
#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pub position: V3,
    pub forward: V3,
    pub right: V3,
    pub up: V3,
    /// tan(fov_y / 2).
    pub tan_half_fov: f64,
    pub width: u32,
    pub height: u32,
}

impl Camera {
    pub fn look_at(
        position: V3,
        target: V3,
        up: V3,
        fov_y_deg: f64,
        width: u32,
        height: u32,
    ) -> Camera {
        let forward = (target - position).normalize();
        let right = forward.cross(up).normalize();
        let up = right.cross(forward);
        Camera {
            position,
            forward,
            right,
            up,
            tan_half_fov: (fov_y_deg.to_radians() * 0.5).tan(),
            width,
            height,
        }
    }

    /// Direction through pixel `(x, y)` at sub-pixel offset `(u, v)` in [0,1).
    pub fn ray(&self, x: f64, y: f64) -> V3 {
        let aspect = self.width as f64 / self.height as f64;
        let px = (2.0 * x / self.width as f64 - 1.0) * self.tan_half_fov * aspect;
        let py = (1.0 - 2.0 * y / self.height as f64) * self.tan_half_fov;
        (self.forward + self.right * px + self.up * py).normalize()
    }
}

/// What one light does to the medium, cached per inside cell.
pub struct LightState {
    pub light: PointLight,
    /// Per foam cell: unscattered irradiance reaching the site before
    /// attenuation by the medium — `I/d²` times the Fresnel transmission at
    /// every wall crossed (0 outside).
    pub e_geo: Vec<[f64; 3]>,
    /// Per foam cell: medium length on the straight path to the light,
    /// signed — negative where the smooth surface lies between the site and
    /// the light — so neighbour averaging stays unbiased; clamp before use.
    pub len: Vec<f64>,
    /// Per foam cell: unit direction from the light to the site.
    pub dir: Vec<V3>,
    /// The diffusion systems and fluence, per channel.
    pub systems: [System; 3],
    pub phi: [Vec<f64>; 3],
    /// Diffusion exitance per wall corner, per channel.
    pub corner_exitance: Vec<[f64; 3]>,
    pub cg_iterations: usize,
    /// The last adjoint solution per channel, to warm-start the next
    /// (training only).
    pub adjoint: [Vec<f64>; 3],
}

impl LightState {
    /// An empty state, to hold a slot while the real one is taken out.
    pub fn placeholder() -> LightState {
        LightState {
            light: PointLight {
                position: V3::ZERO,
                intensity: [0.0; 3],
            },
            e_geo: Vec::new(),
            len: Vec::new(),
            dir: Vec::new(),
            systems: [System::empty(), System::empty(), System::empty()],
            phi: [Vec::new(), Vec::new(), Vec::new()],
            corner_exitance: Vec::new(),
            cg_iterations: 0,
            adjoint: [Vec::new(), Vec::new(), Vec::new()],
        }
    }
}

/// A wall hit on a camera ray.
#[derive(Clone, Debug)]
pub struct Hit {
    pub wall: u32,
    pub t: f64,
    pub point: V3,
    /// Mean value coordinates over the wall's corners.
    pub weights: Vec<f64>,
}

/// The parts of a ray's radiance, before light power and exposure.
#[derive(Clone, Copy, Debug, Default)]
pub struct RayTerms {
    pub hit: bool,
    /// Specular reflection.
    pub specular: [f64; 3],
    /// Lambertian reflection of the diffuse share (before `s`).
    pub lambert: [f64; 3],
    /// Single scattering.
    pub single: [f64; 3],
    /// Diffusion exitance.
    pub diffusion: [f64; 3],
}

impl RayTerms {
    pub fn physics(&self, s: f64) -> [f64; 3] {
        let mut c = [0.0; 3];
        for k in 0..3 {
            c[k] = self.specular[k]
                + s * self.lambert[k]
                + (1.0 - s) * (self.single[k] + self.diffusion[k]);
        }
        c
    }
}

impl Jade {
    /// Walk from `x` (in `cell`) toward `target`, returning the medium length
    /// crossed and the product of Fresnel transmissions at the surface.
    ///
    /// Near the surface the cells straddle it, so a path leaves and re-enters
    /// the medium many times over a distance of a cell or two — the walls'
    /// crinkle. Runs outside shorter than [`Jade::crinkle`] are such a
    /// cluster, and the true surface is somewhere inside it: its position is
    /// estimated as the mean of where the path meets each crossed wall's
    /// smooth tangent plane (the walls straddle the surface, so this is
    /// unbiased; counting the re-entered cells overestimates the length by
    /// most of a cell). Only the cluster's last exit, or a real gap's two
    /// interfaces, count for Fresnel.
    pub fn path_to(&self, cell: u32, x: V3, target: V3) -> (f64, f64) {
        let dvec = target - x;
        let dist = dvec.length();
        if dist <= 0.0 {
            return (0.0, 1.0);
        }
        let d = dvec / dist;
        let mut len = 0.0;
        let mut trans = 1.0;
        let mut c = cell;
        let mut t = 0.0;
        // An open cluster: (first exit, last exit, Fresnel of the last exit,
        // sum and count of the crossed walls' surface estimates).
        let mut cluster: Option<(f64, f64, f64, f64, f64)> = None;
        let surface_t = |w: u32, tc: f64| -> f64 {
            let n = self.smooth_normal(w);
            let dn = d.dot(n);
            let off = (self.walls[w as usize].surface - (x + d * tc)).dot(n);
            if dn.abs() > 0.2 {
                tc + off / dn
            } else {
                tc
            }
        };
        let fres = |w: u32| {
            1.0 - optics::fresnel_dielectric(self.smooth_normal(w).dot(d).abs(), self.medium.eta)
        };
        for _ in 0..100_000 {
            let step = self.foam.exit(c, x, d, t);
            let (te, nc) = match step {
                Some((te, nc)) => (te.min(dist), Some(nc)),
                None => (dist, None),
            };
            let ins = self.inside[c as usize];
            if ins && cluster.is_none() {
                len += te - t;
            }
            if let (Some(nc), true) = (nc, te < dist) {
                let ni = self.inside[nc as usize];
                if ins != ni {
                    let w = self.wall_of_edge[self.foam.edge_index(c, nc).unwrap()];
                    if w != u32::MAX {
                        let est = surface_t(w, te);
                        if ins {
                            let f = fres(w);
                            cluster = Some(match cluster {
                                Some((first, _, _, sum, k)) => (first, te, f, sum + est, k + 1.0),
                                None => (te, te, f, est, 1.0),
                            });
                        } else if let Some((first, last, f_exit, sum, k)) = cluster {
                            if te - last > self.crinkle {
                                // A real gap: close the cluster, cross two
                                // more interfaces.
                                len += sum / k - first;
                                trans *= f_exit * fres(w);
                                cluster = None;
                            } else {
                                cluster = Some((first, last, f_exit, sum + est, k + 1.0));
                            }
                        }
                    }
                }
                t = te;
                c = nc;
            } else {
                break;
            }
        }
        if let Some((first, _, f_exit, sum, k)) = cluster {
            len += sum / k - first;
            trans *= f_exit;
        }
        (len, trans)
    }

    /// Per-light work: unscattered light at every inside cell, and the
    /// diffusion solve.
    pub fn light(&self, light: PointLight) -> LightState {
        let mut ls = self.light_paths(light);
        self.solve_light(&mut ls, 1e-7);
        ls
    }

    /// The part of [`Jade::light`] that depends only on geometry: walks from
    /// every inside cell to the light. The diffusion fields are left empty.
    pub fn light_paths(&self, light: PointLight) -> LightState {
        let n = self.foam.len();
        let walk = |i: usize| -> ([f64; 3], f64, V3) {
            if !self.inside[i] {
                return ([0.0; 3], 0.0, V3::ZERO);
            }
            let p = self.foam.sites[i];
            let (len, trans) = self.path_to(i as u32, p, light.position);
            let d2 = (light.position - p).length_sq().max(1e-12);
            let e = light.intensity.map(|v| v * trans / d2);
            (e, len, (p - light.position).normalize())
        };
        #[cfg(feature = "parallel")]
        let per: Vec<_> = {
            use rayon::prelude::*;
            (0..n).into_par_iter().map(walk).collect()
        };
        #[cfg(not(feature = "parallel"))]
        let per: Vec<_> = (0..n).map(walk).collect();
        let mut e_geo: Vec<[f64; 3]> = per.iter().map(|p| p.0).collect();
        let len: Vec<f64> = per.iter().map(|p| p.1).collect();
        let dir: Vec<V3> = per.iter().map(|p| p.2).collect();
        self.smooth_irradiance(&mut e_geo);
        LightState {
            light,
            e_geo,
            len,
            dir,
            systems: [System::empty(), System::empty(), System::empty()],
            phi: [Vec::new(), Vec::new(), Vec::new()],
            corner_exitance: vec![[0.0; 3]; self.surface.position.len()],
            cg_iterations: 0,
            adjoint: [Vec::new(), Vec::new(), Vec::new()],
        }
    }

    /// Assemble the diffusion systems under the current medium and solve
    /// them, warm-started from the previous fluence when its size matches.
    pub fn solve_light(&self, ls: &mut LightState, tol: f64) {
        if self.multiple_scattering == super::MultipleScattering::Dipole {
            ls.corner_exitance = super::dipole::corner_exitance(self, ls);
            ls.systems = [System::empty(), System::empty(), System::empty()];
            ls.phi = [Vec::new(), Vec::new(), Vec::new()];
            ls.cg_iterations = 0;
            return;
        }
        let solve = |ch: usize| -> (System, Vec<f64>, usize) {
            let sys = diffusion::assemble(self, ch);
            let q = self.diffusion_source(&sys, ls, ch);
            let warm = (ls.phi[ch].len() == sys.len()).then(|| ls.phi[ch].clone());
            let (x, it) = sys.solve_from(&q, warm, tol, 4000);
            (sys, x, it)
        };
        #[cfg(feature = "parallel")]
        let mut out: Vec<(System, Vec<f64>, usize)> = {
            use rayon::prelude::*;
            (0..3).into_par_iter().map(solve).collect()
        };
        #[cfg(not(feature = "parallel"))]
        let mut out: Vec<(System, Vec<f64>, usize)> = (0..3).map(solve).collect();
        let mut iters = 0;
        let mut systems = [System::empty(), System::empty(), System::empty()];
        for ch in (0..3).rev() {
            let (sys, x, it) = out.pop().unwrap();
            iters += it;
            systems[ch] = sys;
            ls.phi[ch] = x;
        }
        ls.corner_exitance = self.corner_exitance(&systems, &ls.phi);
        ls.systems = systems;
        ls.cg_iterations = iters;
    }

    /// The diffusion source `σ'_s V E` of every row, for one channel.
    pub fn diffusion_source(&self, sys: &System, ls: &LightState, ch: usize) -> Vec<f64> {
        let st = self.medium.sigma_t[ch];
        sys.cells
            .iter()
            .enumerate()
            .map(|(r, &c)| {
                sys.source_scale[r] * ls.e_geo[c as usize][ch] * self.cell_attenuation(ls, c, st).0
            })
            .collect()
    }

    /// Mean over cell `c` of the unscattered light's attenuation
    /// `e^{−σ_t len(x)}`, and its derivative in σ_t.
    ///
    /// The light decays over 1/σ_t; once that is shorter than a cell, a value
    /// at a point of the cell is far off. The cell is taken as a prism along
    /// the light's direction, its extent there `[u_min, u_max]` from its
    /// Voronoi vertices, the length to the light linear across it
    /// (`len = len_site + u`, clamped at zero outside the medium). The mean of
    /// the attenuation along the prism is then exact,
    /// `(e^{−σ_t L_in} − e^{−σ_t L_out}) / (σ_t (u_max − u_min))`, and the
    /// sources of the cells along a beam add up to the power the beam loses —
    /// which a point value does not, by a factor of two at a mean free path
    /// per cell.
    pub fn cell_attenuation(&self, ls: &LightState, c: u32, st: f64) -> (f64, f64) {
        let i = c as usize;
        let site = self.foam.sites[i];
        // Toward the light is −dir; u measured along −dir lowers the length.
        let dir = ls.dir[i];
        let l0 = ls.len[i];
        let ids = self.foam.cell_corner_ids(c);
        let (mut umin, mut umax) = (0.0f64, 0.0f64);
        for &t in ids {
            let u = (self.foam.corners[t as usize] - site).dot(dir);
            umin = umin.min(u);
            umax = umax.max(u);
        }
        let chord = umax - umin;
        let (la, lb) = ((l0 + umin).max(0.0), (l0 + umax).max(0.0));
        let x = st * chord;
        if chord <= 0.0 || x < 1e-6 {
            let l = l0.max(0.0);
            let e = (-st * l).exp();
            return (e, -l * e);
        }
        let (ea, eb) = ((-st * la).exp(), (-st * lb).exp());
        let s = (ea - eb) / x;
        // d/dσ_t of (ea − eb)/(σ_t chord).
        let ds = (-la * ea + lb * eb) / x - s / st;
        (s, ds)
    }

    /// Two passes of neighbour averaging of the unattenuated irradiance over
    /// the inside cells: it carries the Fresnel factor of wherever each
    /// site's path happened to cross the crinkled walls, which varies cell to
    /// cell. The medium length is not averaged — near the surface the inside
    /// neighbours are all deeper, and averaging them biased it long by more
    /// than the walk's own error.
    fn smooth_irradiance(&self, e_geo: &mut [[f64; 3]]) {
        for _ in 0..2 {
            let pass = |i: usize| -> [f64; 3] {
                if !self.inside[i] {
                    return e_geo[i];
                }
                let (mut e, mut w) = (e_geo[i], 1.0);
                for &j in self.foam.neighbors(i as u32) {
                    let j = j as usize;
                    if !self.inside[j] {
                        continue;
                    }
                    for ch in 0..3 {
                        e[ch] += e_geo[j][ch];
                    }
                    w += 1.0;
                }
                e.map(|v| v / w)
            };
            #[cfg(feature = "parallel")]
            let next: Vec<[f64; 3]> = {
                use rayon::prelude::*;
                (0..e_geo.len()).into_par_iter().map(pass).collect()
            };
            #[cfg(not(feature = "parallel"))]
            let next: Vec<[f64; 3]> = (0..e_geo.len()).map(pass).collect();
            e_geo.copy_from_slice(&next);
        }
    }

    /// Area-weighted mean over each corner's walls of `M_w = g_w φ_inner`.
    pub fn corner_exitance(&self, systems: &[System; 3], phi: &[Vec<f64>; 3]) -> Vec<[f64; 3]> {
        let nc = self.surface.position.len();
        let mut acc = vec![[0.0; 3]; nc];
        let mut wsum = vec![0.0; nc];
        for (w, wall) in self.walls.iter().enumerate() {
            let mut m = [0.0; 3];
            for ch in 0..3 {
                let row = systems[ch].row_of[wall.inner as usize] as usize;
                m[ch] = systems[ch].wall_g[w] * phi[ch][row];
            }
            for &c in self.corners_of(w as u32) {
                for ch in 0..3 {
                    acc[c as usize][ch] += wall.area * m[ch];
                }
                wsum[c as usize] += wall.area;
            }
        }
        for (a, w) in acc.iter_mut().zip(&wsum) {
            if *w > 0.0 {
                *a = a.map(|v| v / w);
            }
        }
        acc
    }

    /// First wall a ray meets from outside, walking from `cell`.
    pub fn first_hit(&self, cell: u32, o: V3, d: V3, t_max: f64) -> Option<(Hit, u32)> {
        let mut c = cell;
        let mut t = 0.0;
        if self.inside[c as usize] {
            return None;
        }
        for _ in 0..1_000_000 {
            let (te, nc) = self.foam.exit(c, o, d, t)?;
            if te > t_max {
                return None;
            }
            if self.inside[nc as usize] {
                let e = self.foam.edge_index(c, nc).unwrap();
                let w = self.wall_of_edge[e];
                if w == u32::MAX {
                    return None;
                }
                let point = o + d * te;
                let weights = self.mvc(w, point);
                return Some((
                    Hit {
                        wall: w,
                        t: te,
                        point,
                        weights,
                    },
                    nc,
                ));
            }
            t = te;
            c = nc;
        }
        None
    }

    /// Mean value coordinates of `x` on wall `w` (Floater 2003), computed in
    /// the wall's plane.
    pub fn mvc(&self, w: u32, x: V3) -> Vec<f64> {
        let corners = self.corners_of(w);
        let n = corners.len();
        let p: Vec<V3> = corners
            .iter()
            .map(|&c| self.surface.position[c as usize] - x)
            .collect();
        let r: Vec<f64> = p.iter().map(|v| v.length()).collect();
        if let Some(k) = r.iter().position(|&v| v < 1e-14) {
            let mut wts = vec![0.0; n];
            wts[k] = 1.0;
            return wts;
        }
        let nrm = self.walls[w as usize].normal;
        // tan(α/2) = |a×b|·sign / (|a||b| + a·b)
        let tan_half = |a: V3, b: V3, ra: f64, rb: f64| -> f64 {
            let cr = a.cross(b);
            let s = cr.dot(nrm);
            let den = ra * rb + a.dot(b);
            if den.abs() < 1e-300 {
                1e300
            } else {
                s / den
            }
        };
        let mut t = vec![0.0; n];
        for k in 0..n {
            let k1 = (k + 1) % n;
            t[k] = tan_half(p[k], p[k1], r[k], r[k1]);
        }
        let mut wts: Vec<f64> = (0..n).map(|k| (t[(k + n - 1) % n] + t[k]) / r[k]).collect();
        let s: f64 = wts.iter().sum();
        if s.abs() > 0.0 && s.is_finite() {
            for v in &mut wts {
                *v /= s;
            }
        } else {
            wts = vec![1.0 / n as f64; n];
        }
        wts
    }

    /// Everything about one camera ray under one light that does not depend
    /// on a fitted parameter: the wall it hits and where, the corners and
    /// their blending weights, the light's direction and distance, the
    /// shadow path, and every medium segment behind the hit. `cell` must
    /// contain `o`.
    pub fn record(
        &self,
        ls: &LightState,
        cell: u32,
        o: V3,
        d: V3,
        t_max: f64,
    ) -> Option<HitRecord> {
        let (hit, inner) = self.first_hit(cell, o, d, t_max)?;
        let eta = self.medium.eta;
        let corners = self.corners_of(hit.wall).to_vec();
        let wall = &self.walls[hit.wall as usize];
        let mut n_smooth = V3::ZERO;
        for (k, &c) in corners.iter().enumerate() {
            n_smooth += self.surface.base_normal[c as usize] * hit.weights[k];
        }
        let n_smooth = n_smooth.normalize();
        let v = -d;
        let lvec = ls.light.position - hit.point;
        let d2 = lvec.length_sq().max(1e-12);
        let l = lvec / d2.sqrt();
        // Surface shadow: medium between the hit and the light attenuates.
        // Starting in the inner cell counts the wall the reflection never
        // crosses; divide that Fresnel factor back out.
        let (slen, strans) = self.path_to(inner, hit.point + d * 1e-9, ls.light.position);
        let slen = slen.max(0.0);
        let leave =
            1.0 - optics::fresnel_dielectric(self.smooth_normal(hit.wall).dot(l).abs(), eta);
        let strans = if wall.normal.dot(l) > 0.0 && leave > 0.0 {
            (strans / leave).min(1.0)
        } else {
            strans
        };
        let ft_cam = 1.0 - optics::fresnel_dielectric(n_smooth.dot(v).abs(), eta);

        // Medium segments. Walk on through outside runs: short ones are the
        // walls' crinkle, long ones a gap between parts, re-entered through
        // two more interfaces. Stop when the medium has absorbed the ray.
        let mut segments = Vec::new();
        let mut c = inner;
        let mut t = hit.t;
        let mut depth = 0.0;
        let mut outside_run = 0.0;
        let mut ft = ft_cam;
        let st_min = self
            .medium
            .sigma_t
            .iter()
            .cloned()
            .fold(f64::INFINITY, f64::min)
            .max(1e-3);
        let mut prev_inside = true;
        for _ in 0..100_000 {
            if t >= t_max || st_min * depth > 14.0 {
                break;
            }
            let Some((te, nc)) = self.foam.exit(c, o, d, t) else {
                break;
            };
            let te = te.min(t_max);
            let delta = te - t;
            let ci = c as usize;
            if !self.inside[ci] {
                if prev_inside {
                    outside_run = 0.0;
                }
                outside_run += delta;
                prev_inside = false;
                t = te;
                c = nc;
                continue;
            }
            if !prev_inside && outside_run > self.crinkle {
                let f = 1.0 - optics::fresnel_dielectric(n_smooth.dot(v).abs(), eta);
                ft *= f * f;
            }
            prev_inside = true;
            let (len0, k) = light_len_along(ls, ci, self.foam.sites[ci], o + d * t, d);
            segments.push(Segment {
                cell: c,
                base: depth + len0,
                rate: (1.0 + k).max(0.0),
                delta,
                ft,
                e: ls.e_geo[ci],
                cos: ls.dir[ci].dot(v),
            });
            depth += delta;
            t = te;
            c = nc;
        }
        Some(HitRecord {
            wall: hit.wall,
            corners,
            weights: hit.weights,
            point: hit.point,
            v,
            l,
            d2,
            shadow_len: slen,
            shadow_trans: strans,
            ft_cam,
            segments,
        })
    }

    /// The radiance terms of a recorded ray under the current parameters.
    pub fn evaluate(&self, ls: &LightState, r: &HitRecord) -> RayTerms {
        let mut out = RayTerms {
            hit: true,
            ..Default::default()
        };
        let eta = self.medium.eta;
        let mut n = V3::ZERO;
        let mut base = [0.0; 3];
        let mut rough = 0.0;
        let mut m_exit = [0.0; 3];
        for (k, &c) in r.corners.iter().enumerate() {
            let w = r.weights[k];
            n += self.surface.normal(c as usize) * w;
            let b = self.surface.base_color[c as usize];
            for ch in 0..3 {
                base[ch] += w * b[ch];
                m_exit[ch] += w * ls.corner_exitance[c as usize][ch];
            }
            rough += w * self.surface.roughness(c as usize);
        }
        let n = n.normalize();
        let n_l = n.dot(r.l);
        if n_l > 0.0 {
            let spec = optics::specular(n.0, r.v.0, r.l.0, rough, eta);
            for ch in 0..3 {
                let shadow = (-self.medium.sigma_t[ch] * r.shadow_len).exp() * r.shadow_trans;
                let e = ls.light.intensity[ch] / r.d2 * shadow;
                out.specular[ch] = spec * e;
                out.lambert[ch] = base[ch] / std::f64::consts::PI * n_l * e;
            }
        }
        for ch in 0..3 {
            out.diffusion[ch] = self.gamma * r.ft_cam / std::f64::consts::PI * m_exit[ch];
        }
        let g = self.medium.g;
        for s in &r.segments {
            let a = self.albedo(s.cell);
            let phase = optics::henyey_greenstein(s.cos, g);
            for ch in 0..3 {
                let w = segment_weight(self.medium.sigma_t[ch], s.base, s.rate, s.delta);
                out.single[ch] += s.ft * w * a[ch] * phase * s.e[ch];
            }
        }
        out
    }

    /// Shade one camera ray. `cell` must contain `o`.
    pub fn trace(&self, ls: &LightState, cell: u32, o: V3, d: V3, t_max: f64) -> RayTerms {
        match self.record(ls, cell, o, d, t_max) {
            Some(r) => self.evaluate(ls, &r),
            None => RayTerms::default(),
        }
    }

    /// Render the physics-only image under one light: linear RGB, row-major,
    /// plus the coverage mask.
    pub fn render(&self, ls: &LightState, cam: &Camera) -> (Vec<[f32; 3]>, Vec<f32>) {
        self.render_spp(ls, cam, 1)
    }

    /// [`Jade::render`] with `spp` rays per pixel on a jittered `k × k` grid
    /// (`spp` rounded up to a square), averaged. The walls are a crinkled
    /// surface, and one ray per pixel draws a ragged silhouette and aliases
    /// the cell structure; a few rays per pixel smooth both. The second
    /// return is coverage, the share of a pixel's rays that hit.
    pub fn render_spp(&self, ls: &LightState, cam: &Camera, spp: u32) -> (Vec<[f32; 3]>, Vec<f32>) {
        let start = self.foam.locate(cam.position, 0);
        let w = cam.width as usize;
        let h = cam.height as usize;
        let s = self.diffuse_share;
        let k = (spp.max(1) as f64).sqrt().ceil() as usize;
        let shade = |idx: usize| -> ([f32; 3], f32) {
            let (px, py) = ((idx % w) as f64, (idx / w) as f64);
            // A hash per pixel jitters the grid without visible pattern.
            let mut seed = (idx as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15);
            let mut rnd = move || {
                seed ^= seed >> 33;
                seed = seed.wrapping_mul(0xff51_afd7_ed55_8ccd);
                seed ^= seed >> 33;
                (seed >> 11) as f64 / (1u64 << 53) as f64
            };
            let (mut c, mut cover) = ([0.0f64; 3], 0.0f64);
            for sy in 0..k {
                for sx in 0..k {
                    let (jx, jy) = if k == 1 {
                        (0.5, 0.5)
                    } else {
                        (
                            (sx as f64 + rnd()) / k as f64,
                            (sy as f64 + rnd()) / k as f64,
                        )
                    };
                    let d = cam.ray(px + jx, py + jy);
                    let r = self.trace(ls, start, cam.position, d, 1e30);
                    if r.hit {
                        let v = r.physics(s);
                        for ch in 0..3 {
                            c[ch] += v[ch];
                        }
                        cover += 1.0;
                    }
                }
            }
            let n = (k * k) as f64;
            (c.map(|v| (v / n) as f32), (cover / n) as f32)
        };
        #[cfg(feature = "parallel")]
        let px: Vec<_> = {
            use rayon::prelude::*;
            (0..w * h).into_par_iter().map(shade).collect()
        };
        #[cfg(not(feature = "parallel"))]
        let px: Vec<_> = (0..w * h).map(shade).collect();
        (
            px.iter().map(|p| p.0).collect(),
            px.iter().map(|p| p.1).collect(),
        )
    }
}

/// A recorded camera ray that hit the object.
#[derive(Clone, Debug)]
pub struct HitRecord {
    pub wall: u32,
    pub corners: Vec<u32>,
    /// Mean value coordinates of the hit over `corners`.
    pub weights: Vec<f64>,
    pub point: V3,
    /// Toward the camera.
    pub v: V3,
    /// Toward the light.
    pub l: V3,
    /// Squared distance to the light.
    pub d2: f64,
    /// Medium length and Fresnel transmission between the hit and the light.
    pub shadow_len: f64,
    pub shadow_trans: f64,
    /// Fresnel transmission into the surface toward the camera.
    pub ft_cam: f64,
    pub segments: Vec<Segment>,
}

/// One inside cell on a camera ray, behind the hit.
#[derive(Clone, Copy, Debug)]
pub struct Segment {
    pub cell: u32,
    /// Camera-side medium depth plus light-side medium length, at the
    /// segment's start.
    pub base: f64,
    /// How fast that sum grows along the segment, per unit length (≥ 0).
    pub rate: f64,
    pub delta: f64,
    /// Fresnel transmission on the camera side.
    pub ft: f64,
    /// Unattenuated irradiance at the cell, per channel.
    pub e: [f64; 3],
    /// Cosine between the light's propagation and the view direction.
    pub cos: f64,
}

/// `∫_0^δ σ_t e^{−σ_t(base + rate·s)} ds`: light scattered once from a
/// segment, per unit albedo, phase and irradiance.
pub fn segment_weight(st: f64, base: f64, rate: f64, delta: f64) -> f64 {
    let x = st * rate * delta;
    let frac = if x < 1e-6 {
        st * delta * (1.0 - 0.5 * x)
    } else {
        (1.0 - (-x).exp()) / rate
    };
    (-st * base).exp() * frac
}

/// Medium length to the light from `x0`, the start of a camera segment in
/// cell `ci`, and its rate of change along the segment. The cell's walk gives
/// the length at its site; moving by `δx` changes it by `δx·dir`, `dir` the
/// light's propagation direction. Linear in the segment, so the single
/// scattering integral has a closed form ([`segment_weight`]) and
/// does not take the site's depth for the whole cell — which near the
/// surface, where cells straddle it, varies cell to cell.
pub fn light_len_along(ls: &LightState, ci: usize, site: V3, x0: V3, d: V3) -> (f64, f64) {
    let dir = ls.dir[ci];
    ((ls.len[ci] + (x0 - site).dot(dir)).max(0.0), d.dot(dir))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jade::{from_sdf, sample_sites, Medium};

    fn sphere() -> Jade {
        let sdf = |p: V3| p.length() - 1.0;
        let sites = sample_sites(sdf, V3::splat(-1.3), V3::splat(1.3), 6000, 6000, 0.06, 9);
        from_sdf(
            sdf,
            &sites,
            Medium {
                sigma_t: [6.0, 10.0, 20.0],
                g: 0.0,
                eta: 1.4,
            },
        )
    }

    #[test]
    fn walls_are_a_closed_surface_near_the_sphere() {
        let j = sphere();
        let area: f64 = j.walls.iter().map(|w| w.area).sum();
        let sphere_area = 4.0 * std::f64::consts::PI;
        // Voronoi walls are a crinkled sphere, about 1.6 times its area; their
        // area projected on the smooth normal is the sphere's.
        assert!(
            area > sphere_area && area < sphere_area * 1.8,
            "wall area {area}"
        );
        let proj: f64 = (0..j.walls.len() as u32).map(|w| j.projected_area(w)).sum();
        assert!(
            (proj / sphere_area - 1.0).abs() < 0.03,
            "projected area {proj} vs {sphere_area}"
        );
        // Closed: every corner edge is shared by exactly two walls.
        let mut edges = std::collections::HashMap::new();
        for w in 0..j.walls.len() as u32 {
            let c = j.corners_of(w);
            for k in 0..c.len() {
                let (a, b) = (c[k], c[(k + 1) % c.len()]);
                *edges.entry((a.min(b), a.max(b))).or_insert(0) += 1;
            }
        }
        assert!(
            edges.values().all(|&v| v == 2),
            "open or non-manifold wall edge"
        );
    }

    #[test]
    fn mvc_reproduces_linear_functions() {
        let j = sphere();
        for w in (0..j.walls.len() as u32).step_by(97) {
            let wall = &j.walls[w as usize];
            let x = wall.centroid;
            let wts = j.mvc(w, x);
            let mut rec = V3::ZERO;
            for (k, &c) in j.corners_of(w).iter().enumerate() {
                rec += j.surface.position[c as usize] * wts[k];
            }
            assert!(
                (rec - x).length() < 1e-9 * (1.0 + x.length()),
                "MVC does not reproduce position"
            );
        }
    }

    #[test]
    fn backlit_glow_follows_extinction() {
        // A light behind the sphere: the less extinction, the brighter the
        // side facing the camera.
        let mut j = sphere();
        let cam = Camera::look_at(
            V3::new(0.0, 0.0, 4.0),
            V3::ZERO,
            V3::new(0.0, 1.0, 0.0),
            30.0,
            24,
            24,
        );
        let light = PointLight {
            position: V3::new(0.0, 0.0, -4.0),
            intensity: [10.0; 3],
        };
        let mut means = Vec::new();
        for scale in [0.5, 1.0, 2.0] {
            j.medium.sigma_t = [6.0 * scale; 3];
            let ls = j.light(light);
            let (img, mask) = j.render(&ls, &cam);
            let m: f64 = img
                .iter()
                .zip(&mask)
                .filter(|(_, m)| **m > 0.5)
                .map(|(c, _)| c[0] as f64)
                .sum::<f64>();
            means.push(m);
        }
        assert!(means[0] > means[1] && means[1] > means[2], "{means:?}");
    }
}
