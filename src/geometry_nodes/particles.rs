//! Particles, as Niagara, Unity's VFX Graph, Tyflow and Bifrost build them:
//! points carrying `velocity`, `age`, `lifetime` and `id`, changed a frame
//! at a time by modules — emit from a surface, push with forces, bounce off
//! colliders, move and age (dying when old), and draw trails behind.
//!
//! Each is a node that takes the particles and gives them back, so a
//! Simulation zone's body chains them: Emit → Forces → Integrate →
//! Collide (move, then put back what went through), its state the
//! particles from the frame before.

use std::collections::HashMap;

use super::field::{hash01, Field, PointContext};
use super::geometry::{Column, Curves, Geometry, PointCloud};
use crate::math::Vector3;

fn vecs(p: &PointCloud, name: &str) -> Vec<Vector3> {
    match p.attributes.get(name) {
        Some(Column::Vector(v)) => v.to_vec(),
        _ => vec![Vector3::ZERO; p.positions.len()],
    }
}

fn floats(p: &PointCloud, name: &str, default: f32) -> Vec<f32> {
    match p.attributes.get(name) {
        Some(c) if c.len() == p.positions.len() => {
            c.values().iter().map(|v| v.as_float()).collect()
        }
        _ => vec![default; p.positions.len()],
    }
}

/// Where new particles start: random points on a mesh's faces (by area),
/// or random picks of its points when it has none.
fn spawn_points(source: &Geometry, count: usize, seed: u32) -> (Vec<Vector3>, Vec<Vector3>) {
    if let Some(m) = source.realized_mesh().filter(|m| m.faces_len() > 0) {
        let tris = m.triangle_corners();
        let normals: Vec<Vector3> = m.face_normals();
        let corner_face: Vec<usize> = (0..m.faces_len())
            .flat_map(|f| m.corner_range(f).map(move |_| f))
            .collect();
        let area: Vec<f32> = tris
            .iter()
            .map(|t| {
                let [a, b, c] = t.map(|k| m.positions[m.corner_verts[k] as usize]);
                (b - a).cross(c - a).length() * 0.5
            })
            .collect();
        let total: f32 = area.iter().sum::<f32>().max(1e-12);
        let mut acc = Vec::with_capacity(area.len());
        let mut s = 0.0;
        for a in &area {
            s += a / total;
            acc.push(s);
        }
        let mut pos = Vec::with_capacity(count);
        let mut nrm = Vec::with_capacity(count);
        for k in 0..count as u32 {
            let r = |c: u32| hash01(k, seed, c);
            let t = acc.partition_point(|&x| x < r(0)).min(tris.len() - 1);
            let [a, b, c] = tris[t].map(|q| m.positions[m.corner_verts[q] as usize]);
            let (mut u, mut v) = (r(1), r(2));
            if u + v > 1.0 {
                u = 1.0 - u;
                v = 1.0 - v;
            }
            pos.push(a + (b - a) * u + (c - a) * v);
            nrm.push(normals[corner_face[tris[t][0]]]);
        }
        return (pos, nrm);
    }
    let pts = super::sample::all_positions(source);
    if pts.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let pos: Vec<Vector3> = (0..count as u32)
        .map(|k| pts[(hash01(k, seed, 0) * pts.len() as f32) as usize % pts.len()])
        .collect();
    let n = pos.len();
    (pos, vec![Vector3::UP; n])
}

/// What Emit gives new particles.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Emission {
    /// Particles a second.
    pub rate: f32,
    /// Start velocity, plus `normal_speed` along the surface's normal.
    pub velocity: Vector3,
    pub normal_speed: f32,
    /// Each component of the velocity varied by up to this much.
    pub spread: f32,
    /// Lifetimes between these, seconds.
    pub lifetime: (f32, f32),
    pub seed: u32,
}

/// Emit: `rate × dt` new particles on `source` (the fraction carried by a
/// random draw), added to `particles`, numbered on from the last id.
pub fn emit(
    particles: &Geometry,
    source: &Geometry,
    e: &Emission,
    dt: f32,
    frame: i32,
) -> Geometry {
    let mut p = particles.points.clone().unwrap_or_default();
    let expected = (e.rate * dt).max(0.0);
    let seed = e.seed ^ (frame as u32).wrapping_mul(2_654_435_761);
    let count = expected.floor() as usize
        + usize::from(hash01(frame as u32, e.seed, 77) < expected.fract());
    let count = count.min(100_000);
    if count == 0 {
        return Geometry {
            points: Some(p),
            ..particles.clone()
        };
    }
    let (pos, nrm) = spawn_points(source, count, seed);
    let next_id = floats(&p, "id", -1.0)
        .iter()
        .cloned()
        .fold(-1.0f32, f32::max) as i32
        + 1;
    let n0 = p.positions.len();
    let mut vel = vecs(&p, "velocity");
    let mut age = floats(&p, "age", 0.0);
    let mut life = floats(&p, "lifetime", 1.0);
    let mut ids: Vec<i32> = floats(&p, "id", 0.0).iter().map(|x| *x as i32).collect();
    for (k, (q, n)) in pos.iter().zip(&nrm).enumerate() {
        let r = |c: u32| hash01(k as u32, seed, c) * 2.0 - 1.0;
        p.positions.push(*q);
        vel.push(e.velocity + *n * e.normal_speed + Vector3::new(r(3), r(4), r(5)) * e.spread);
        age.push(0.0);
        life.push(e.lifetime.0 + (e.lifetime.1 - e.lifetime.0) * (r(6) * 0.5 + 0.5));
        ids.push(next_id + k as i32);
    }
    // Other attributes padded for the newcomers.
    let added = p.positions.len() - n0;
    for (name, col) in p.attributes.iter_mut() {
        if !matches!(name.as_str(), "velocity" | "age" | "lifetime" | "id") && col.len() == n0 {
            *col = col.append_default(added);
        }
    }
    p.attributes
        .insert("velocity".into(), Column::Vector(vel.into()));
    p.attributes.insert("age".into(), Column::Float(age.into()));
    p.attributes
        .insert("lifetime".into(), Column::Float(life.into()));
    p.attributes.insert("id".into(), Column::Int(ids.into()));
    Geometry {
        points: Some(p),
        ..particles.clone()
    }
}

/// The forces Forces applies.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Forces {
    pub gravity: Vector3,
    /// Fraction of velocity lost a second.
    pub drag: f32,
    /// Curl-free noise push: strength, and cells a unit.
    pub turbulence: f32,
    pub turbulence_scale: f32,
    /// Pulled toward a point (negative pushes away), falling off with
    /// distance.
    pub attractor: Vector3,
    pub attractor_strength: f32,
    /// Swirled about a vertical axis through `attractor`.
    pub vortex: f32,
}

/// Forces: each particle's velocity changed over `dt` by gravity, drag,
/// turbulence (moving with `time`), an attractor and a vortex, weighted by
/// `strength` (a field on the particles).
pub fn apply_forces(
    particles: &Geometry,
    f: &Forces,
    dt: f32,
    time: f32,
    strength: &Field,
) -> Geometry {
    let mut g = particles.clone();
    let Some(p) = &mut g.points else {
        return g;
    };
    let w: Vec<f32> = strength
        .evaluate(&PointContext(p))
        .iter()
        .map(|v| v.as_float())
        .collect();
    let mut vel = vecs(p, "velocity");
    for (i, v) in vel.iter_mut().enumerate() {
        let q = p.positions[i];
        let mut a = f.gravity;
        if f.turbulence != 0.0 {
            let s = q * f.turbulence_scale.max(1e-3) + Vector3::new(0.0, time * 0.5, 0.0);
            let n = |o: f32| super::field::fbm(s + Vector3::new(o, o * 1.7, o * 2.3)) * 2.0 - 1.0;
            a = a + Vector3::new(n(0.0), n(31.0), n(67.0)) * (f.turbulence * 4.0);
        }
        if f.attractor_strength != 0.0 || f.vortex != 0.0 {
            let d = f.attractor - q;
            let r = d.length().max(1e-3);
            a = a + d * (f.attractor_strength / (r * r + 0.1));
            let swirl = Vector3::new(-d.z, 0.0, d.x);
            a = a + swirl * (f.vortex / (r + 0.1));
        }
        *v = (*v + a * (dt * w[i])) * (1.0 - f.drag * dt * w[i]).max(0.0);
    }
    p.attributes
        .insert("velocity".into(), Column::Vector(vel.into()));
    g
}

/// Collide: particles kept above the plane `y = ground` (when `Some`) and
/// out of the distance grid `collider` (when it has a volume) — pushed out
/// to the surface, the velocity into it reflected by `bounce` and the rest
/// slowed by `friction`.
pub fn collide(
    particles: &Geometry,
    ground: Option<f32>,
    collider: &Geometry,
    bounce: f32,
    friction: f32,
) -> Geometry {
    let mut g = particles.clone();
    let Some(p) = &mut g.points else {
        return g;
    };
    let mut vel = vecs(p, "velocity");
    let sdf = collider
        .volume
        .as_ref()
        .filter(|v| v.kind == super::volume::GridKind::Sdf);
    let respond = |v: Vector3, n: Vector3| {
        let into = v.dot(n);
        if into >= 0.0 {
            return v;
        }
        let normal = n * into;
        (v - normal) * (1.0 - friction).max(0.0) - normal * bounce
    };
    for i in 0..p.positions.len() {
        if let Some(y) = ground
            && p.positions[i].y < y
        {
            p.positions[i].y = y;
            vel[i] = respond(vel[i], Vector3::UP);
        }
        if let Some(s) = sdf {
            // Pushed out along the distance's gradient; deep inside, where
            // the stored distance is clamped to the band, a step at a time
            // until clear.
            let mut q = p.positions[i];
            let mut hit = None;
            for _ in 0..64 {
                let d = s.sample(q);
                if d >= 0.0 {
                    break;
                }
                let e = s.voxel_size * 0.5;
                let grad = Vector3::new(
                    s.sample(q + Vector3::new(e, 0.0, 0.0))
                        - s.sample(q - Vector3::new(e, 0.0, 0.0)),
                    s.sample(q + Vector3::new(0.0, e, 0.0))
                        - s.sample(q - Vector3::new(0.0, e, 0.0)),
                    s.sample(q + Vector3::new(0.0, 0.0, e))
                        - s.sample(q - Vector3::new(0.0, 0.0, e)),
                );
                // Deep inside the clamped distances are flat, their
                // differences rounding noise: no direction there, so step
                // straight up until the surface's slope is found.
                let n = if grad.length() > 1e-3 * s.voxel_size {
                    grad.normalize()
                } else {
                    Vector3::UP
                };
                q = q - n * (d - s.voxel_size * 0.01);
                hit = Some(n);
            }
            if let Some(n) = hit {
                p.positions[i] = q;
                vel[i] = respond(vel[i], n);
            }
        }
    }
    p.attributes
        .insert("velocity".into(), Column::Vector(vel.into()));
    g
}

/// Integrate: each particle moved by its velocity over `dt` and aged; those
/// past their lifetime removed.
pub fn integrate(particles: &Geometry, dt: f32) -> Geometry {
    let mut g = particles.clone();
    let Some(p) = &g.points else {
        return g;
    };
    let vel = vecs(p, "velocity");
    let age: Vec<f32> = floats(p, "age", 0.0).iter().map(|a| a + dt).collect();
    let life = floats(p, "lifetime", f32::INFINITY);
    let kept: Vec<usize> = (0..p.positions.len())
        .filter(|&i| age[i] <= life[i])
        .collect();
    let mut out = PointCloud {
        positions: kept.iter().map(|&i| p.positions[i] + vel[i] * dt).collect(),
        attributes: p
            .attributes
            .iter()
            .map(|(k, c)| (k.clone(), c.gather(&kept)))
            .collect(),
    };
    out.attributes.insert(
        "age".into(),
        Column::Float(kept.iter().map(|&i| age[i]).collect()),
    );
    g.points = Some(out);
    g
}

/// Trails: `trails` (curves from the frame before, one per particle id)
/// each extended by its particle's position and trimmed to `length`
/// points; the trails of particles gone are dropped.
pub fn trails(particles: &Geometry, trails: &Geometry, length: usize) -> Geometry {
    let length = length.max(2);
    let Some(p) = &particles.points else {
        return Geometry::default();
    };
    let ids: Vec<i32> = floats(p, "id", 0.0).iter().map(|x| *x as i32).collect();
    let mut old: HashMap<i32, Vec<Vector3>> = HashMap::new();
    if let Some(c) = &trails.curves {
        let cid: Vec<i32> = match c.curve_attributes.get("id") {
            Some(col) => col.values().iter().map(|v| v.as_int()).collect(),
            None => vec![],
        };
        for (k, &id) in cid.iter().enumerate().take(c.curves_len()) {
            old.insert(id, c.points(k).map(|i| c.positions[i]).collect());
        }
    }
    let mut out = Curves {
        curve_offsets: vec![0].into(),
        ..Default::default()
    };
    let mut out_ids = Vec::new();
    let mut fade = Vec::new();
    for (i, id) in ids.iter().enumerate() {
        let mut pts = old.remove(id).unwrap_or_default();
        pts.push(p.positions[i]);
        if pts.len() > length {
            pts.drain(..pts.len() - length);
        }
        // Kept from its first point, so the next frame has one to extend.
        let n = pts.len();
        fade.extend((0..n).map(|k| {
            if n > 1 {
                k as f32 / (n - 1) as f32
            } else {
                1.0
            }
        }));
        out.positions.extend(pts);
        out.curve_offsets.push(out.positions.len() as u32);
        out.cyclic.push(false);
        out_ids.push(*id);
    }
    out.curve_attributes
        .insert("id".into(), Column::Int(out_ids.into()));
    // 0 at a trail's tail, 1 at its head: for tapering and fading.
    out.point_attributes
        .insert("trail".into(), Column::Float(fade.into()));
    Geometry::from_curves(out)
}

/// How particles act on one another.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Interaction {
    /// Boids (Reynolds): within `radius`, steer toward the neighbours'
    /// mean heading (`alignment`) and their centre (`cohesion`), and away
    /// from any within a third of it (`separation`), speed capped at
    /// `max_speed`.
    Flock {
        radius: f32,
        separation: f32,
        alignment: f32,
        cohesion: f32,
        max_speed: f32,
    },
    /// A fluid by smoothed-particle hydrodynamics (Müller et al. 2003):
    /// each particle's density from its neighbours within `radius`,
    /// pressure `stiffness × (density − rest_density)` pushing them apart
    /// where crowded, `viscosity` evening out their velocities. Leaves a
    /// `density` attribute. Particles have unit mass, so the rest density
    /// is about the kernel's density at the spacing wanted: some 2,000 at
    /// radius 0.2 with particles half a radius apart, scaling with
    /// radius⁻³ — read the `density` of a settled cloud to choose it.
    Fluid {
        radius: f32,
        rest_density: f32,
        stiffness: f32,
        viscosity: f32,
    },
    /// Particles closer than `radius` pushed apart, `strength` hard.
    Repel { radius: f32, strength: f32 },
}

/// Each particle's neighbours within `radius` (itself left out), by a
/// spatial hash.
fn neighbours_within(pts: &[Vector3], radius: f32) -> Vec<Vec<(usize, Vector3, f32)>> {
    let cell = radius.max(1e-6);
    let key = |p: Vector3| {
        [
            (p.x / cell).floor() as i64,
            (p.y / cell).floor() as i64,
            (p.z / cell).floor() as i64,
        ]
    };
    let mut grid: HashMap<[i64; 3], Vec<usize>> = HashMap::new();
    for (i, p) in pts.iter().enumerate() {
        grid.entry(key(*p)).or_default().push(i);
    }
    pts.iter()
        .enumerate()
        .map(|(i, p)| {
            let k = key(*p);
            let mut out = Vec::new();
            for dz in -1..=1 {
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        for &j in grid
                            .get(&[k[0] + dx, k[1] + dy, k[2] + dz])
                            .into_iter()
                            .flatten()
                        {
                            if j != i {
                                let d = pts[j] - *p;
                                let r = d.length();
                                if r < radius {
                                    out.push((j, d, r));
                                }
                            }
                        }
                    }
                }
            }
            out
        })
        .collect()
}

/// Interact: particles changing one another's velocity over `dt` —
/// flocking, a fluid, or repulsion — weighted by `strength`.
pub fn interact(particles: &Geometry, how: &Interaction, dt: f32, strength: &Field) -> Geometry {
    let mut g = particles.clone();
    let Some(p) = &mut g.points else {
        return g;
    };
    let n = p.positions.len();
    if n == 0 {
        return g;
    }
    let w: Vec<f32> = strength
        .evaluate(&PointContext(p))
        .iter()
        .map(|v| v.as_float())
        .collect();
    let mut vel = vecs(p, "velocity");
    let pts = p.positions.clone();
    match *how {
        Interaction::Flock {
            radius,
            separation,
            alignment,
            cohesion,
            max_speed,
        } => {
            let nb = neighbours_within(&pts, radius);
            let old = vel.clone();
            for i in 0..n {
                if nb[i].is_empty() {
                    continue;
                }
                let k = nb[i].len() as f32;
                let mut sep = Vector3::ZERO;
                let mut heading = Vector3::ZERO;
                let mut centre = Vector3::ZERO;
                for &(j, d, r) in &nb[i] {
                    // Away from the nearest only: a unit push, more the
                    // closer.
                    if r < radius / 3.0 && r > 1e-6 {
                        sep = sep - d * ((radius / 3.0 - r) / (r * radius / 3.0));
                    }
                    heading = heading + old[j];
                    centre = centre + pts[j];
                }
                let steer = sep * separation
                    + (heading * (1.0 / k) - old[i]) * alignment
                    + (centre * (1.0 / k) - pts[i]) * cohesion;
                let mut v = old[i] + steer * (dt * w[i]);
                if v.length() > max_speed {
                    v = v.normalize() * max_speed;
                }
                vel[i] = v;
            }
        }
        Interaction::Fluid {
            radius,
            rest_density,
            stiffness,
            viscosity,
        } => {
            let h = radius.max(1e-6);
            let nb = neighbours_within(&pts, h);
            let pi = std::f32::consts::PI;
            let poly6 = 315.0 / (64.0 * pi * h.powi(9));
            let spiky = -45.0 / (pi * h.powi(6));
            let visc = 45.0 / (pi * h.powi(6));
            // Unit-mass particles: the kernel's density at the particle
            // itself counts too.
            let density: Vec<f32> = (0..n)
                .map(|i| {
                    poly6 * h.powi(6)
                        + nb[i]
                            .iter()
                            .map(|&(_, _, r)| poly6 * (h * h - r * r).powi(3))
                            .sum::<f32>()
                })
                .collect();
            let pressure: Vec<f32> = density
                .iter()
                .map(|d| stiffness * (d - rest_density))
                .collect();
            let old = vel.clone();
            for i in 0..n {
                let mut a = Vector3::ZERO;
                for &(j, d, r) in &nb[i] {
                    if r < 1e-6 {
                        continue;
                    }
                    let dir = d * (1.0 / r);
                    // Pressure: down its gradient (away from crowds).
                    a = a + dir
                        * (spiky * (h - r).powi(2) * (pressure[i] + pressure[j])
                            / (2.0 * density[j]));
                    // Viscosity: toward the neighbours' velocity.
                    a = a + (old[j] - old[i]) * (viscosity * visc * (h - r) / density[j]);
                }
                vel[i] = old[i] + a * (dt * w[i] / density[i]);
            }
            p.attributes
                .insert("density".into(), Column::Float(density.into()));
        }
        Interaction::Repel {
            radius,
            strength: s,
        } => {
            let nb = neighbours_within(&pts, radius);
            for i in 0..n {
                let mut a = Vector3::ZERO;
                for &(_, d, r) in &nb[i] {
                    let dir = if r > 1e-6 {
                        d * (1.0 / r)
                    } else {
                        Vector3::new(1.0, 0.0, 0.0)
                    };
                    a = a - dir * (s * (1.0 - r / radius));
                }
                vel[i] = vel[i] + a * (dt * w[i]);
            }
        }
    }
    p.attributes
        .insert("velocity".into(), Column::Vector(vel.into()));
    g
}
