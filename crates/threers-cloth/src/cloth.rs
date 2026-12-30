//! The cloth: particles on a triangle mesh, held by XPBD constraints.

use crate::collide::Collider;
use crate::fabric::Fabric;
use crate::implicit::{
    contact::SelfContact,
    default_net,
    energy::Bend,
    energy::Triangle,
    net::NedoNet,
    obstacles, ImplicitSettings, ImplicitStats, Solver, {Implicit, Sheet},
};
use crate::math::Vec3;
use crate::wind::Wind;
use std::collections::HashMap;
use std::sync::Arc;

const NONE: u32 = u32::MAX;

/// Which way an edge runs through the weave.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EdgeKind {
    /// Within 22.5° of the warp.
    Warp,
    /// Within 22.5° of the weft.
    Weft,
    /// On the bias, between them: it stretches by shearing the weave.
    Bias,
}

#[derive(Clone, Debug)]
struct Edge {
    a: u32,
    b: u32,
    rest: f32,
    /// The edge's direction from the warp, radians, in material space.
    angle: f32,
    /// The area it stands for (its triangles'), m².
    area: f32,
    compliance: f32,
    limit: f32,
    kind: EdgeKind,
    tris: [u32; 2],
    alive: bool,
}

/// Two triangles' shared edge `a`–`b`, with the wings `c` (on the first) and
/// `d`: a hinge the sheet bends about.
#[derive(Clone, Debug)]
struct Hinge {
    v: [u32; 4],
    rest_angle: f32,
    /// The direction the sheet bends in (across the hinge), from the warp.
    angle: f32,
    /// `3|e|² / (A₁ + A₂)`: the discrete shell's weight on the hinge.
    weight: f32,
    compliance: f32,
    tris: [u32; 2],
    alive: bool,
}

/// A particle held by a hand or a pin.
#[derive(Clone, Copy, Debug)]
struct Anchor {
    particle: u32,
    /// Where it was at the end of the last step…
    last: Vec3,
    /// …and where it is going by the end of this one.
    target: Vec3,
}

/// Settings that are not the fabric's: the world it is in and how finely it
/// is solved.
#[derive(Clone, Debug)]
pub struct Settings {
    /// XPBD, or one of the implicit solvers, which take [`Settings::implicit`]
    /// instead of the substeps, iterations and distances below.
    pub solver: Solver,
    pub implicit: ImplicitSettings,
    /// Substeps per [`Cloth::step`]. Small steps with one constraint pass
    /// each converge better than few steps with many passes (Macklin et al.
    /// 2019, "Small Steps in Physics Simulation").
    pub substeps: u32,
    /// Constraint passes per substep.
    pub iterations: u32,
    pub gravity: Vec3,
    pub wind: Wind,
    /// Air drag on and through the sheet.
    pub aerodynamics: bool,
    /// Particles keep apart from non-neighbouring particles of the same
    /// cloth, so it folds onto itself instead of through.
    pub self_collision: bool,
    /// Yarns break past the fabric's tear strain.
    pub tearing: bool,
    /// How far the cloth stays off colliders, m (fabric thickness at least).
    pub collision_margin: f32,
    /// How close two particles of the cloth may come, m.
    pub self_distance: f32,
    /// A step longer than this is cut to it, s (a stalled frame should not
    /// throw the cloth).
    pub max_step: f32,
}

/// What the cloth is doing, for a readout.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stats {
    pub particles: usize,
    pub triangles: usize,
    pub edges: usize,
    pub hinges: usize,
    /// Edges torn so far.
    pub torn: usize,
    /// The largest strain along an edge after the last step (positive is
    /// stretch).
    pub max_strain: f32,
    /// Self-collision pairs considered in the last step.
    pub self_pairs: usize,
    /// Contacts with colliders in the last substep.
    pub contacts: usize,
    pub kinetic_energy: f32,
}

/// A piece of fabric.
#[derive(Clone, Debug)]
pub struct Cloth {
    pub settings: Settings,
    fabric: Fabric,
    pos: Vec<Vec3>,
    prev: Vec<Vec3>,
    vel: Vec<Vec3>,
    rest_pos: Vec<Vec3>,
    /// Coordinates in the weave, m: x along the warp, y along the weft.
    material: Vec<[f32; 2]>,
    uv: Vec<[f32; 2]>,
    mass: Vec<f32>,
    inv_mass: Vec<f32>,
    pinned: Vec<bool>,
    tris: Vec<[u32; 3]>,
    tri_alive: Vec<bool>,
    tri_area: Vec<f32>,
    edges: Vec<Edge>,
    hinges: Vec<Hinge>,
    anchors: Vec<Anchor>,
    grab: Option<(Anchor, bool)>,
    colliders: Vec<Collider>,
    normals: Vec<Vec3>,
    time: f32,
    topology: u32,
    torn: usize,
    stats: Stats,
    /// The air at each triangle this step, sampled once a step: gusts
    /// change over tenths of a second, not substeps.
    tri_wind: Vec<Vec3>,
    /// Each constraint's multiplier, accumulated over a substep's passes.
    lambda_edge: Vec<f32>,
    lambda_hinge: Vec<f32>,
    // self-collision scratch
    neighbors_start: Vec<u32>,
    neighbors: Vec<u32>,
    cell_start: Vec<u32>,
    cell_entries: Vec<u32>,
    implicit: Option<Box<Implicit>>,
    /// Counts changes made to the particles from outside the solver.
    edits: u32,
    net: Option<Arc<NedoNet>>,
}

/// A rectangular panel: `width` along the warp (`u`), `height` along the
/// weft (`v`), cut into `nx × ny` cells, its corner at `origin`.
#[derive(Clone, Copy, Debug)]
pub struct Panel {
    pub width: f32,
    pub height: f32,
    pub nx: usize,
    pub ny: usize,
    pub origin: Vec3,
    /// The warp's direction in the world.
    pub u: Vec3,
    /// The weft's.
    pub v: Vec3,
}

impl Panel {
    /// A panel lying flat at height `y`, centred on the Y axis.
    pub fn horizontal(width: f32, height: f32, nx: usize, ny: usize, y: f32) -> Panel {
        Panel {
            width,
            height,
            nx,
            ny,
            origin: Vec3::new(-width / 2.0, y, height / 2.0),
            u: Vec3::X,
            v: -Vec3::Z,
        }
    }
    /// A panel hanging straight down from its top edge, centred on `top`.
    pub fn hanging(width: f32, height: f32, nx: usize, ny: usize, top: Vec3) -> Panel {
        Panel {
            width,
            height,
            nx,
            ny,
            origin: top - Vec3::new(width / 2.0, height, 0.0),
            u: Vec3::X,
            v: Vec3::Y,
        }
    }
}

pub(crate) fn wrap_angle(a: f32) -> f32 {
    use core::f32::consts::{PI, TAU};
    let mut a = a;
    while a > PI {
        a -= TAU;
    }
    while a < -PI {
        a += TAU;
    }
    a
}

/// The dihedral angle of the hinge `a`–`b` with wings `c` and `d`, and its
/// gradient with respect to the four (Bridson et al. 2003; Wardetzky et al.
/// 2007): each wing moves along its triangle's normal, scaled by one over its
/// height above the hinge, and the hinge's ends take the rest so the four sum
/// to zero.
pub(crate) fn dihedral(a: Vec3, b: Vec3, c: Vec3, d: Vec3) -> Option<(f32, [Vec3; 4])> {
    let e = b - a;
    let el2 = e.length_squared();
    if el2 < 1e-20 {
        return None;
    }
    let el = el2.sqrt();
    let n1 = (a - c).cross(b - c);
    let n2 = (b - d).cross(a - d);
    let l1 = n1.length_squared();
    let l2 = n2.length_squared();
    if l1 < 1e-24 || l2 < 1e-24 {
        return None;
    }
    let n1h = n1 / l1.sqrt();
    let n2h = n2 / l2.sqrt();
    let sin = n1h.cross(n2h).dot(e / el);
    let cos = n1h.dot(n2h);
    let theta = sin.atan2(cos);
    let gc = n1 * (-el / l1);
    let gd = n2 * (-el / l2);
    let tc = (c - a).dot(e) / el2;
    let td = (d - a).dot(e) / el2;
    let ga = -(gc * (1.0 - tc) + gd * (1.0 - td));
    let gb = -(gc * tc + gd * td);
    Some((theta, [ga, gb, gc, gd]))
}

/// [`dihedral`]'s gradient alone, without the angle.
fn dihedral_gradient(a: Vec3, b: Vec3, c: Vec3, d: Vec3) -> Option<[Vec3; 4]> {
    let e = b - a;
    let el2 = e.length_squared();
    if el2 < 1e-20 {
        return None;
    }
    let el = el2.sqrt();
    let n1 = (a - c).cross(b - c);
    let n2 = (b - d).cross(a - d);
    let l1 = n1.length_squared();
    let l2 = n2.length_squared();
    if l1 < 1e-24 || l2 < 1e-24 {
        return None;
    }
    let gc = n1 * (-el / l1);
    let gd = n2 * (-el / l2);
    let tc = (c - a).dot(e) / el2;
    let td = (d - a).dot(e) / el2;
    Some([
        -(gc * (1.0 - tc) + gd * (1.0 - td)),
        -(gc * tc + gd * td),
        gc,
        gd,
    ])
}

impl Cloth {
    /// A rectangular panel of `fabric`.
    pub fn panel(panel: Panel, fabric: Fabric) -> Cloth {
        Cloth::panel_where(panel, fabric, |_, _| true)
    }

    /// A panel cut to a shape: a cell is kept where `keep(x, y)` holds at its
    /// centre, in metres from the panel's corner along the warp and the weft.
    /// A disc for a round tablecloth: `|x, y| (x - r).hypot(y - r) < r`.
    pub fn panel_where(panel: Panel, fabric: Fabric, keep: impl Fn(f32, f32) -> bool) -> Cloth {
        let (nx, ny) = (panel.nx.max(1), panel.ny.max(1));
        let dx = panel.width / nx as f32;
        let dy = panel.height / ny as f32;
        let mut index = vec![NONE; (nx + 1) * (ny + 1)];
        let mut positions = Vec::new();
        let mut material = Vec::new();
        let mut uvs = Vec::new();
        let mut tris = Vec::new();
        let mut vertex = |i: usize,
                          j: usize,
                          positions: &mut Vec<Vec3>,
                          material: &mut Vec<[f32; 2]>,
                          uvs: &mut Vec<[f32; 2]>|
         -> u32 {
            let k = j * (nx + 1) + i;
            if index[k] == NONE {
                index[k] = positions.len() as u32;
                let (x, y) = (i as f32 * dx, j as f32 * dy);
                positions.push(panel.origin + panel.u * x + panel.v * y);
                material.push([x, y]);
                uvs.push([i as f32 / nx as f32, j as f32 / ny as f32]);
            }
            index[k]
        };
        for j in 0..ny {
            for i in 0..nx {
                if !keep((i as f32 + 0.5) * dx, (j as f32 + 0.5) * dy) {
                    continue;
                }
                let a = vertex(i, j, &mut positions, &mut material, &mut uvs);
                let b = vertex(i + 1, j, &mut positions, &mut material, &mut uvs);
                let c = vertex(i + 1, j + 1, &mut positions, &mut material, &mut uvs);
                let d = vertex(i, j + 1, &mut positions, &mut material, &mut uvs);
                // diagonals alternate cell by cell, so the mesh has no
                // preferred shear direction
                if (i + j) % 2 == 0 {
                    tris.push([a, b, c]);
                    tris.push([a, c, d]);
                } else {
                    tris.push([a, b, d]);
                    tris.push([b, c, d]);
                }
            }
        }
        Cloth::from_mesh(&positions, &material, &uvs, &tris, fabric)
    }

    /// Any triangle mesh: `material` places each vertex in the weave (metres
    /// along the warp and the weft, flat), `uv` is for drawing.
    pub fn from_mesh(
        positions: &[Vec3],
        material: &[[f32; 2]],
        uv: &[[f32; 2]],
        triangles: &[[u32; 3]],
        fabric: Fabric,
    ) -> Cloth {
        let n = positions.len();
        assert_eq!(material.len(), n, "one material coordinate per vertex");
        assert_eq!(uv.len(), n, "one uv per vertex");
        let mut edges: Vec<Edge> = Vec::new();
        let mut edge_of: HashMap<(u32, u32), usize> = HashMap::new();
        let mut tri_area = Vec::with_capacity(triangles.len());
        for (t, tri) in triangles.iter().enumerate() {
            let [a, b, c] = tri.map(|i| positions[i as usize]);
            let area = 0.5 * (b - a).cross(c - a).length();
            tri_area.push(area);
            for k in 0..3 {
                let (i, j) = (tri[k], tri[(k + 1) % 3]);
                let key = (i.min(j), i.max(j));
                let e = *edge_of.entry(key).or_insert_with(|| {
                    let (mi, mj) = (material[i as usize], material[j as usize]);
                    let angle = (mj[1] - mi[1]).atan2(mj[0] - mi[0]);
                    edges.push(Edge {
                        a: key.0,
                        b: key.1,
                        rest: (positions[j as usize] - positions[i as usize]).length(),
                        angle,
                        area: 0.0,
                        compliance: 0.0,
                        limit: 0.0,
                        kind: EdgeKind::Bias,
                        tris: [NONE; 2],
                        alive: true,
                    });
                    edges.len() - 1
                });
                let edge = &mut edges[e];
                edge.area += area;
                if edge.tris[0] == NONE {
                    edge.tris[0] = t as u32;
                } else {
                    edge.tris[1] = t as u32;
                }
            }
        }
        let mut hinges = Vec::new();
        for edge in &edges {
            let [t0, t1] = edge.tris;
            if t1 == NONE {
                continue;
            }
            let tri0 = triangles[t0 as usize];
            // the hinge's ends in the first triangle's winding order
            let k = (0..3).find(|&k| {
                let (i, j) = (tri0[k], tri0[(k + 1) % 3]);
                (i, j) == (edge.a, edge.b) || (i, j) == (edge.b, edge.a)
            });
            let Some(k) = k else { continue };
            let (a, b, c) = (tri0[k], tri0[(k + 1) % 3], tri0[(k + 2) % 3]);
            let Some(&d) = triangles[t1 as usize].iter().find(|&&v| v != a && v != b) else {
                continue;
            };
            let p = |i: u32| positions[i as usize];
            let Some((theta, _)) = dihedral(p(a), p(b), p(c), p(d)) else {
                continue;
            };
            let el2 = (p(b) - p(a)).length_squared();
            let area = tri_area[t0 as usize] + tri_area[t1 as usize];
            hinges.push(Hinge {
                v: [a, b, c, d],
                rest_angle: theta,
                // the sheet bends across the hinge
                angle: edge.angle + core::f32::consts::FRAC_PI_2,
                weight: el2 / area.max(1e-12),
                compliance: 0.0,
                tris: [t0, t1],
                alive: true,
            });
        }
        let spacing = if edges.is_empty() {
            0.01
        } else {
            let mut r: Vec<f32> = edges.iter().map(|e| e.rest).collect();
            r.sort_by(|a, b| a.total_cmp(b));
            r[r.len() / 4]
        };
        let mut cloth = Cloth {
            settings: Settings {
                solver: Solver::Xpbd,
                implicit: ImplicitSettings::for_spacing(spacing),
                substeps: 16,
                iterations: 1,
                gravity: Vec3::new(0.0, -9.81, 0.0),
                wind: Wind::calm(),
                aerodynamics: true,
                self_collision: false,
                tearing: false,
                collision_margin: (0.35 * spacing).max(fabric.thickness),
                self_distance: 0.9 * spacing,
                max_step: 1.0 / 30.0,
            },
            fabric,
            pos: positions.to_vec(),
            prev: positions.to_vec(),
            vel: vec![Vec3::ZERO; n],
            rest_pos: positions.to_vec(),
            material: material.to_vec(),
            uv: uv.to_vec(),
            mass: vec![0.0; n],
            inv_mass: vec![0.0; n],
            pinned: vec![false; n],
            tris: triangles.to_vec(),
            tri_alive: vec![true; triangles.len()],
            tri_area,
            edges,
            hinges,
            anchors: Vec::new(),
            grab: None,
            colliders: Vec::new(),
            normals: vec![Vec3::Y; n],
            time: 0.0,
            topology: 0,
            torn: 0,
            stats: Stats::default(),
            tri_wind: Vec::new(),
            lambda_edge: Vec::new(),
            lambda_hinge: Vec::new(),
            neighbors_start: Vec::new(),
            neighbors: Vec::new(),
            cell_start: Vec::new(),
            cell_entries: Vec::new(),
            implicit: None,
            edits: 0,
            net: None,
        };
        cloth.set_fabric(fabric);
        cloth.update_normals();
        cloth
    }

    /// Changes the fabric, keeping the cloth where it is.
    pub fn set_fabric(&mut self, fabric: Fabric) {
        self.fabric = fabric;
        for e in &mut self.edges {
            let a = e.angle.rem_euclid(core::f32::consts::PI);
            let off = (a - core::f32::consts::FRAC_PI_2).abs(); // 0 on the weft, π/2 on the warp
            e.kind = if off > 3.0 * core::f32::consts::FRAC_PI_8 {
                EdgeKind::Warp
            } else if off < core::f32::consts::FRAC_PI_8 {
                EdgeKind::Weft
            } else {
                EdgeKind::Bias
            };
            // an edge stands for the strip of sheet it crosses: k = Y A / l²
            let k = fabric.stiffness_at(e.angle) * e.area / (e.rest * e.rest).max(1e-12);
            e.compliance = 1.0 / k.max(1e-9);
            // the yarns straighten at the stretch limit; on the bias the
            // weave shears much further before it locks
            e.limit = match e.kind {
                EdgeKind::Bias => fabric.stretch_limit.max(0.2),
                _ => fabric.stretch_limit,
            };
        }
        for h in &mut self.hinges {
            let k = fabric.bending_at(h.angle) * h.weight;
            h.compliance = 1.0 / k.max(1e-12);
        }
        self.update_masses();
    }

    fn update_masses(&mut self) {
        self.mass.iter_mut().for_each(|m| *m = 0.0);
        for (t, tri) in self.tris.iter().enumerate() {
            if !self.tri_alive[t] {
                continue;
            }
            let m = self.fabric.density * self.tri_area[t] / 3.0;
            for &i in tri {
                self.mass[i as usize] += m;
            }
        }
        for i in 0..self.pos.len() {
            self.inv_mass[i] = if self.pinned[i] || self.mass[i] <= 0.0 {
                0.0
            } else {
                1.0 / self.mass[i]
            };
        }
    }

    pub fn fabric(&self) -> &Fabric {
        &self.fabric
    }
    pub fn particle_count(&self) -> usize {
        self.pos.len()
    }
    pub fn positions(&self) -> &[Vec3] {
        &self.pos
    }
    pub fn velocities(&self) -> &[Vec3] {
        &self.vel
    }
    pub fn rest_positions(&self) -> &[Vec3] {
        &self.rest_pos
    }
    pub fn normals(&self) -> &[Vec3] {
        &self.normals
    }
    pub fn uvs(&self) -> &[[f32; 2]] {
        &self.uv
    }
    pub fn material_coords(&self) -> &[[f32; 2]] {
        &self.material
    }
    /// The particle's mass, kg.
    pub fn mass(&self, i: usize) -> f32 {
        self.mass[i]
    }
    pub fn total_mass(&self) -> f32 {
        self.mass.iter().sum()
    }
    pub fn is_pinned(&self, i: usize) -> bool {
        self.pinned[i]
    }
    /// Seconds simulated.
    pub fn time(&self) -> f32 {
        self.time
    }
    pub fn stats(&self) -> Stats {
        self.stats
    }
    /// Counts topology changes (tears): when it moves, re-read
    /// [`Cloth::indices`].
    pub fn topology_version(&self) -> u32 {
        self.topology
    }
    /// The triangles still whole.
    pub fn triangles(&self) -> impl Iterator<Item = [u32; 3]> + '_ {
        self.tris
            .iter()
            .zip(&self.tri_alive)
            .filter(|(_, a)| **a)
            .map(|(t, _)| *t)
    }
    /// The whole triangles as a flat index list.
    pub fn indices(&self) -> Vec<u32> {
        self.triangles().flatten().collect()
    }
    pub fn triangle_count(&self) -> usize {
        self.tri_alive.iter().filter(|a| **a).count()
    }
    /// How many edges run each way through the weave, `[warp, weft, bias]`.
    pub fn edge_kinds(&self) -> [usize; 3] {
        let mut n = [0; 3];
        for e in self.edges.iter().filter(|e| e.alive) {
            n[e.kind as usize] += 1;
        }
        n
    }

    // ── pins and hands ──

    /// Holds a particle where it is.
    pub fn pin(&mut self, i: usize) {
        if !self.pinned[i] {
            self.pinned[i] = true;
            self.inv_mass[i] = 0.0;
            let p = self.pos[i];
            self.anchors.push(Anchor {
                particle: i as u32,
                last: p,
                target: p,
            });
        }
    }
    /// Lets a pinned particle go.
    pub fn unpin(&mut self, i: usize) {
        if self.pinned[i] {
            self.pinned[i] = false;
            self.inv_mass[i] = if self.mass[i] > 0.0 {
                1.0 / self.mass[i]
            } else {
                0.0
            };
            self.anchors.retain(|a| a.particle as usize != i);
        }
    }
    /// Pins every particle whose rest position satisfies `f`; returns how
    /// many.
    pub fn pin_where(&mut self, f: impl Fn(Vec3) -> bool) -> usize {
        let mut n = 0;
        for i in 0..self.pos.len() {
            if f(self.rest_pos[i]) {
                self.pin(i);
                n += 1;
            }
        }
        n
    }
    pub fn unpin_all(&mut self) {
        for i in 0..self.pos.len() {
            self.unpin(i);
        }
    }
    /// Moves a pin; the particle travels there over the next step.
    pub fn move_pin(&mut self, i: usize, to: Vec3) {
        if let Some(a) = self.anchors.iter_mut().find(|a| a.particle as usize == i) {
            a.target = to;
        }
    }
    /// The pinned particles.
    pub fn pins(&self) -> Vec<usize> {
        self.anchors.iter().map(|a| a.particle as usize).collect()
    }

    /// Takes hold of a particle, to be drawn toward [`Cloth::drag_to`]'s
    /// point. A pinned particle stays pinned and its pin moves with the hand.
    pub fn grab(&mut self, i: usize) {
        self.release();
        let p = self.pos[i];
        let was_pinned = self.pinned[i];
        if !was_pinned {
            self.pin(i);
        }
        self.grab = Some((
            Anchor {
                particle: i as u32,
                last: p,
                target: p,
            },
            was_pinned,
        ));
    }
    pub fn drag_to(&mut self, to: Vec3) {
        if let Some((a, _)) = &mut self.grab {
            a.target = to;
            let i = a.particle as usize;
            self.move_pin(i, to);
        }
    }
    /// Lets go of what the hand holds; it keeps the velocity it was moving
    /// at.
    pub fn release(&mut self) {
        if let Some((a, false)) = self.grab.take() {
            self.unpin(a.particle as usize);
        }
    }
    pub fn grabbed(&self) -> Option<usize> {
        self.grab.map(|(a, _)| a.particle as usize)
    }

    /// The particle nearest where a ray first meets the cloth, and the
    /// distance along the ray.
    pub fn pick(&self, origin: Vec3, dir: Vec3) -> Option<(usize, f32)> {
        let d = dir.normalize_or_zero();
        let mut best: Option<(usize, f32)> = None;
        for (t, tri) in self.tris.iter().enumerate() {
            if !self.tri_alive[t] {
                continue;
            }
            let [a, b, c] = tri.map(|i| self.pos[i as usize]);
            // Möller–Trumbore, both faces
            let e1 = b - a;
            let e2 = c - a;
            let pv = d.cross(e2);
            let det = e1.dot(pv);
            if det.abs() < 1e-12 {
                continue;
            }
            let inv = 1.0 / det;
            let tv = origin - a;
            let u = tv.dot(pv) * inv;
            if !(0.0..=1.0).contains(&u) {
                continue;
            }
            let qv = tv.cross(e1);
            let v = d.dot(qv) * inv;
            if v < 0.0 || u + v > 1.0 {
                continue;
            }
            let dist = e2.dot(qv) * inv;
            if dist <= 0.0 || best.is_some_and(|(_, b)| b <= dist) {
                continue;
            }
            let w = [1.0 - u - v, u, v];
            let k = (0..3).max_by(|&x, &y| w[x].total_cmp(&w[y])).unwrap();
            best = Some((tri[k] as usize, dist));
        }
        best
    }

    // ── colliders ──

    pub fn add_collider(&mut self, c: Collider) -> usize {
        self.colliders.push(c);
        self.colliders.len() - 1
    }
    pub fn colliders(&self) -> &[Collider] {
        &self.colliders
    }
    pub fn collider_mut(&mut self, i: usize) -> &mut Collider {
        &mut self.colliders[i]
    }
    pub fn clear_colliders(&mut self) {
        self.colliders.clear();
    }

    /// Back to the rest shape, still, everything torn mended; pins kept.
    pub fn reset(&mut self) {
        self.implicit = None;
        self.edits = self.edits.wrapping_add(1);
        self.pos.copy_from_slice(&self.rest_pos);
        self.prev.copy_from_slice(&self.rest_pos);
        self.vel.iter_mut().for_each(|v| *v = Vec3::ZERO);
        self.tri_alive.iter_mut().for_each(|a| *a = true);
        self.edges.iter_mut().for_each(|e| e.alive = true);
        self.hinges.iter_mut().for_each(|h| h.alive = true);
        self.release();
        for a in &mut self.anchors {
            let p = self.rest_pos[a.particle as usize];
            a.last = p;
            a.target = p;
        }
        self.torn = 0;
        self.time = 0.0;
        self.topology = self.topology.wrapping_add(1);
        self.update_masses();
        self.update_normals();
    }

    /// Places the particles, still, without changing the rest shape: to
    /// start a cloth gathered, crumpled or draped rather than flat. Pins hold
    /// their particles where they are put.
    pub fn set_positions(&mut self, positions: &[Vec3]) {
        self.implicit = None;
        self.edits = self.edits.wrapping_add(1);
        assert_eq!(positions.len(), self.pos.len(), "one position per particle");
        self.pos.copy_from_slice(positions);
        self.prev.copy_from_slice(positions);
        self.vel.iter_mut().for_each(|v| *v = Vec3::ZERO);
        for a in &mut self.anchors {
            let p = self.pos[a.particle as usize];
            a.last = p;
            a.target = p;
        }
        self.update_normals();
    }

    /// Moves the whole cloth (and its rest shape and pins) by `offset`.
    pub fn translate(&mut self, offset: Vec3) {
        self.implicit = None;
        self.edits = self.edits.wrapping_add(1);
        for p in self
            .pos
            .iter_mut()
            .chain(self.prev.iter_mut())
            .chain(self.rest_pos.iter_mut())
        {
            *p += offset;
        }
        for a in &mut self.anchors {
            a.last += offset;
            a.target += offset;
        }
    }

    // ── the step ──

    /// Advances by `dt` seconds.
    pub fn step(&mut self, dt: f32) {
        let dt = dt.min(self.settings.max_step);
        if dt <= 0.0 {
            return;
        }
        if self.settings.solver != Solver::Xpbd {
            self.step_implicit(dt);
            return;
        }
        let n = self.settings.substeps.max(1);
        let h = dt / n as f32;
        if self.settings.self_collision {
            self.find_neighbors(dt);
        }
        if self.settings.aerodynamics {
            self.sample_wind(self.time + 0.5 * dt);
        }
        let mut contacts = 0;
        for s in 0..n {
            let t0 = s as f32 / n as f32;
            let t1 = (s + 1) as f32 / n as f32;
            self.integrate(h);
            for a in &self.anchors {
                self.pos[a.particle as usize] = a.last.lerp(a.target, t1);
            }
            self.lambda_edge.clear();
            self.lambda_edge.resize(self.edges.len(), 0.0);
            self.lambda_hinge.clear();
            self.lambda_hinge.resize(self.hinges.len(), 0.0);
            for _ in 0..self.settings.iterations.max(1) {
                self.solve_stretch(h);
                self.solve_bending(h);
                self.limit_strain();
            }
            if self.settings.self_collision {
                self.solve_self(h);
            }
            contacts = self.collide(t0, t1);
            if self.settings.tearing {
                self.tear();
            }
            for i in 0..self.pos.len() {
                self.vel[i] = (self.pos[i] - self.prev[i]) / h;
            }
            self.damp_stretch(h);
            self.damp_bending(h);
            self.time += h;
        }
        self.finish_step(contacts);
    }

    /// Pins and colliders have arrived; what is drawn follows.
    pub(crate) fn finish_step(&mut self, contacts: usize) {
        for a in &mut self.anchors {
            a.last = a.target;
        }
        if let Some((a, _)) = &mut self.grab {
            a.last = a.target;
        }
        for c in &mut self.colliders {
            c.last_pose = c.pose;
        }
        self.update_normals();
        self.update_stats(contacts);
    }

    /// The network [`Solver::Nedo`] runs, in place of the shipped one.
    pub fn set_net(&mut self, net: Arc<NedoNet>) {
        self.net = Some(net);
    }

    #[cfg(feature = "gpu")]
    pub(crate) fn net(&self) -> Option<Arc<NedoNet>> {
        self.net.clone()
    }
    #[cfg(feature = "gpu")]
    pub(crate) fn edits(&self) -> u32 {
        self.edits
    }
    /// The held particles, and where each goes over the next step.
    #[cfg(feature = "gpu")]
    pub(crate) fn held(&self) -> impl Iterator<Item = (u32, Vec3, Vec3)> + '_ {
        self.anchors.iter().map(|a| (a.particle, a.last, a.target))
    }
    /// The air's velocity at each whole triangle at time `t`.
    #[cfg(feature = "gpu")]
    pub(crate) fn air(&mut self, t: f32) -> Vec<[f32; 3]> {
        self.sample_wind(t);
        let whole = self
            .tri_wind
            .iter()
            .zip(&self.tri_alive)
            .filter(|(_, a)| **a);
        whole.map(|(w, _)| w.to_array()).collect()
    }
    /// A GPU step of `dt` is on its way: pins and colliders have arrived.
    #[cfg(feature = "gpu")]
    pub(crate) fn arrive(&mut self, dt: f32) {
        self.time += dt;
        self.finish_step(0);
    }
    /// Takes positions, then velocities, read back from a GPU.
    #[cfg(feature = "gpu")]
    pub(crate) fn take(&mut self, n: usize, at: impl Fn(usize) -> Vec3) {
        for i in 0..n {
            self.prev[i] = self.pos[i];
            self.pos[i] = at(i);
            self.vel[i] = at(n + i);
        }
        if self.settings.tearing {
            self.tear();
        }
        self.update_normals();
        self.update_stats(0);
    }

    /// What the implicit solver did in the last time step.
    pub fn implicit_stats(&self) -> Option<ImplicitStats> {
        self.implicit.as_ref().map(|s| s.stats)
    }

    /// Edges of the cloth passing through its triangles. The implicit solvers
    /// with self-collision keep this at zero from a start at zero.
    pub fn intersections(&self) -> usize {
        SelfContact::new(self.triangles().collect(), &self.rest_pos, 0.0).intersections(&self.pos)
    }

    /// The implicit solver's view of the cloth as it is now.
    pub(crate) fn build_implicit(&self) -> Implicit {
        let f = &self.fabric;
        let n = self.pos.len();
        let tris: Vec<[u32; 3]> = self.triangles().collect();
        let (start, nbr) = Sheet::neighbours(n, &tris);
        let alive = || self.edges.iter().filter(|e| e.alive);
        let sheet = Sheet {
            fabric: *f,
            settings: self.settings.implicit,
            self_collision: self.settings.self_collision,
            membrane: Sheet::membrane_of(f, &self.settings.implicit),
            tris: tris
                .iter()
                .filter_map(|&t| {
                    Triangle::new(
                        t,
                        t.map(|i| self.rest_pos[i as usize]),
                        t.map(|i| self.material[i as usize]),
                    )
                })
                .collect(),
            bends: self
                .hinges
                .iter()
                .filter(|h| h.alive)
                .map(|h| Bend {
                    v: h.v,
                    rest: h.rest_angle,
                    k: 1.0 / h.compliance,
                })
                .collect(),
            mass: self.mass.clone(),
            free: self.inv_mass.iter().map(|&w| w > 0.0).collect(),
            start,
            nbr,
            spacing: alive().map(|e| e.rest).sum::<f32>() / alive().count().max(1) as f32,
        };
        let contact = SelfContact::new(tris, &self.rest_pos, self.settings.implicit.contact_radius);
        Implicit::new(sheet, contact, self.topology)
    }

    /// Makes `st` fit the cloth, keeping its history if the mesh is the same.
    pub(crate) fn refresh_implicit(&self, st: Option<Box<Implicit>>) -> Box<Implicit> {
        let mut st = match st {
            Some(st)
                if st.topology == self.topology
                    && st.sheet.fabric == self.fabric
                    && st.sheet.settings == self.settings.implicit
                    && st.sheet.self_collision == self.settings.self_collision =>
            {
                st
            }
            _ => Box::new(self.build_implicit()),
        };
        for (f, w) in st.sheet.free.iter_mut().zip(&self.inv_mass) {
            *f = *w > 0.0;
        }
        st
    }

    /// Gravity and air for one implicit time step, and where pins go in it;
    /// `st` is ready to iterate.
    pub(crate) fn begin_implicit(
        &mut self,
        st: &mut Implicit,
        t0: f32,
        t1: f32,
        h: f32,
        cut: bool,
    ) {
        let gravity = self.settings.gravity;
        for i in 0..self.pos.len() {
            if self.inv_mass[i] > 0.0 {
                self.vel[i] += gravity * h;
            }
        }
        if self.settings.aerodynamics {
            self.apply_air(h);
        }
        let held: Vec<(u32, Vec3)> = self
            .anchors
            .iter()
            .map(|a| (a.particle, a.last.lerp(a.target, t1)))
            .collect();
        obstacles(&self.colliders, &self.fabric, t0, t1, &mut st.obstacles);
        st.begin(&self.pos, &self.vel, gravity, h, &held, cut);
    }

    /// Takes the implicit step's result.
    pub(crate) fn end_implicit(&mut self, st: &Implicit) {
        self.prev.copy_from_slice(&self.pos);
        self.pos.copy_from_slice(&st.x);
        for i in 0..self.pos.len() {
            self.vel[i] = (self.pos[i] - self.prev[i]) / st.h;
        }
        self.time += st.h;
    }

    fn step_implicit(&mut self, dt: f32) {
        let net = match (&self.net, self.settings.solver) {
            (Some(n), _) => n.clone(),
            _ => default_net(),
        };
        let n = (dt / self.settings.implicit.step.max(1e-5) - 1e-3)
            .ceil()
            .max(1.0) as u32;
        let h = dt / n as f32;
        if self.settings.aerodynamics {
            self.sample_wind(self.time + 0.5 * dt);
        }
        let mut st = self.implicit.take();
        for s in 0..n {
            let mut now = self.refresh_implicit(st.take());
            let (t0, t1) = (s as f32 / n as f32, (s + 1) as f32 / n as f32);
            self.begin_implicit(&mut now, t0, t1, h, true);
            for k in 0..self.settings.implicit.iterations.max(1) {
                now.iterate(self.settings.solver, &net, k == 0);
            }
            self.end_implicit(&now);
            if self.settings.tearing {
                self.tear();
            }
            st = Some(now);
        }
        let reach = self.settings.implicit.collider_radius;
        let contacts = st.as_ref().map_or(0, |st| {
            let near = |o: &crate::implicit::Obstacle, p: &Vec3| {
                o.shape.distance(o.to.to_local(*p)).0 < reach
            };
            st.obstacles
                .iter()
                .map(|o| self.pos.iter().filter(|p| near(o, p)).count())
                .sum()
        });
        self.implicit = st;
        self.finish_step(contacts);
        self.stats.self_pairs = self.implicit_stats().map_or(0, |s| s.pairs);
    }

    /// External forces and the prediction: gravity, then air, as velocity
    /// changes; then each free particle moves on.
    fn integrate(&mut self, h: f32) {
        let g = self.settings.gravity;
        for i in 0..self.pos.len() {
            if self.inv_mass[i] > 0.0 {
                self.vel[i] += g * h;
            }
        }
        if self.settings.aerodynamics {
            self.apply_air(h);
        }
        for i in 0..self.pos.len() {
            self.prev[i] = self.pos[i];
            if self.inv_mass[i] > 0.0 {
                self.pos[i] += self.vel[i] * h;
            }
        }
    }

    /// Air on each triangle: pressure drag on the flow through it and skin
    /// friction along it, `½ ρ C A |v| v` for the air's velocity relative to
    /// the triangle, split among its corners. Applied as the exact decay of
    /// the relative velocity under that drag over the substep, so a sheer
    /// fabric in a gale settles into the flow rather than overshooting it.
    pub(crate) fn sample_wind(&mut self, t: f32) {
        let wind = &self.settings.wind;
        self.tri_wind.clear();
        for tri in &self.tris {
            let [a, b, c] = tri.map(|i| self.pos[i as usize]);
            self.tri_wind.push(wind.sample((a + b + c) / 3.0, t));
        }
    }

    fn apply_air(&mut self, h: f32) {
        let rho = self.settings.wind.air_density;
        let (cd, cf) = (self.fabric.drag, self.fabric.skin_drag);
        for (k, tri) in self.tris.iter().enumerate() {
            if !self.tri_alive[k] {
                continue;
            }
            let [i, j, l] = tri.map(|v| v as usize);
            let (a, b, c) = (self.pos[i], self.pos[j], self.pos[l]);
            let cr = (b - a).cross(c - a);
            let a2 = cr.length();
            if a2 < 1e-12 {
                continue;
            }
            let area = 0.5 * a2;
            let nrm = cr / a2;
            let v = (self.vel[i] + self.vel[j] + self.vel[l]) / 3.0;
            let rel = v - self.tri_wind[k];
            let speed = rel.length();
            if speed < 1e-6 {
                continue;
            }
            let vn = nrm * rel.dot(nrm);
            let vt = rel - vn;
            let m = self.fabric.density * area;
            // rate of the velocity's decay under each drag, 1/s
            let kn = 0.5 * rho * cd * area * speed / m;
            let kt = 0.5 * rho * cf * area * speed / m;
            let dv = vn * -(1.0 - (-kn * h).exp()) + vt * -(1.0 - (-kt * h).exp());
            for v in [i, j, l] {
                if self.inv_mass[v] > 0.0 {
                    // each corner carries a third of the triangle; the
                    // corner's whole mass is its triangles' thirds, so the
                    // change is weighted by its share
                    let share = m / 3.0 * self.inv_mass[v];
                    self.vel[v] += dv * share;
                }
            }
        }
    }

    fn solve_stretch(&mut self, h: f32) {
        let h2 = h * h;
        for (ei, e) in self.edges.iter().enumerate() {
            if !e.alive {
                continue;
            }
            let (a, b) = (e.a as usize, e.b as usize);
            let (wa, wb) = (self.inv_mass[a], self.inv_mass[b]);
            let w = wa + wb;
            if w == 0.0 {
                continue;
            }
            let d = self.pos[b] - self.pos[a];
            let l = d.length();
            if l < 1e-9 {
                continue;
            }
            let n = d / l;
            let c = l - e.rest;
            let alpha = e.compliance / h2;
            let lambda = &mut self.lambda_edge[ei];
            let dl = (-c - alpha * *lambda) / (w + alpha);
            *lambda += dl;
            self.pos[a] -= n * (dl * wa);
            self.pos[b] += n * (dl * wb);
        }
    }

    fn solve_bending(&mut self, h: f32) {
        let h2 = h * h;
        for (hi, hg) in self.hinges.iter().enumerate() {
            if !hg.alive {
                continue;
            }
            let [a, b, c, d] = hg.v.map(|v| v as usize);
            let w = [
                self.inv_mass[a],
                self.inv_mass[b],
                self.inv_mass[c],
                self.inv_mass[d],
            ];
            if w == [0.0; 4] {
                continue;
            }
            let Some((theta, g)) = dihedral(self.pos[a], self.pos[b], self.pos[c], self.pos[d])
            else {
                continue;
            };
            let cval = wrap_angle(theta - hg.rest_angle);
            let idx = [a, b, c, d];
            let mut wsum = 0.0;
            for k in 0..4 {
                wsum += w[k] * g[k].length_squared();
            }
            if wsum < 1e-12 {
                continue;
            }
            let alpha = hg.compliance / h2;
            let lambda = &mut self.lambda_hinge[hi];
            // XPBD's one pass gives a soft constraint only 1/(1+r) of its
            // force, r = W/α̃ (W = Σ w|∇C|²): a cantilevered strip came out
            // a quarter too soft. Over-relaxing by 1+r restores the force
            // exactly while r is small; past r = ½ the over-relaxation
            // tapers off again, as a hinge that stiff against its particles
            // would otherwise ring against the stretch constraints
            let r = wsum / alpha;
            let omega = if r <= 0.5 {
                1.0 + r
            } else {
                (2.0 - r).max(1.0)
            };
            let dl = omega * (-cval - alpha * *lambda) / (wsum + alpha);
            *lambda += dl;
            for k in 0..4 {
                if w[k] > 0.0 {
                    self.pos[idx[k]] += g[k] * (dl * w[k]);
                }
            }
        }
    }

    /// Viscous damping of each edge's stretching (and, in
    /// [`Cloth::damp_bending`], each hinge's folding),
    /// the force `−c Ċ ∇C` with `c` the stiffness times the fabric's time
    /// constant, taken implicitly on the velocities: the rate falls by
    /// `c h W / (1 + c h W)`, `W = Σ w|∇C|²`, so it is stable at any
    /// stiffness. Damping inside the XPBD position solve instead (its γ term)
    /// leaves the γ in the denominator to weaken every constraint once γ
    /// passes one — at a fine mesh's substeps a cantilevered strip came out
    /// a third too soft — while here it cannot touch where the cloth comes to
    /// rest.
    fn damp_stretch(&mut self, h: f32) {
        let ts = self.fabric.stretch_damping;
        if ts > 0.0 {
            for e in &self.edges {
                if !e.alive {
                    continue;
                }
                let (a, b) = (e.a as usize, e.b as usize);
                let (wa, wb) = (self.inv_mass[a], self.inv_mass[b]);
                let w = wa + wb;
                if w == 0.0 {
                    continue;
                }
                let n = (self.pos[b] - self.pos[a]).normalize_or_zero();
                let rate = n.dot(self.vel[b] - self.vel[a]);
                let chw = ts * h * w / e.compliance;
                let f = chw / (1.0 + chw);
                let dv = rate * f / w;
                self.vel[a] += n * (dv * wa);
                self.vel[b] -= n * (dv * wb);
            }
        }
    }

    /// The hinges' share of [`Cloth::damp_stretch`]'s damping. (Once a step
    /// instead of every substep was cheaper, and changed how the cloth
    /// moves: a cantilever that had not settled, a sheet that folded less.)
    fn damp_bending(&mut self, h: f32) {
        let tb = self.fabric.bend_damping;
        if tb > 0.0 {
            for hg in &self.hinges {
                if !hg.alive {
                    continue;
                }
                let idx = hg.v.map(|v| v as usize);
                let w = idx.map(|i| self.inv_mass[i]);
                if w == [0.0; 4] {
                    continue;
                }
                let Some(g) = dihedral_gradient(
                    self.pos[idx[0]],
                    self.pos[idx[1]],
                    self.pos[idx[2]],
                    self.pos[idx[3]],
                ) else {
                    continue;
                };
                let mut wsum = 0.0;
                let mut rate = 0.0;
                for k in 0..4 {
                    wsum += w[k] * g[k].length_squared();
                    rate += g[k].dot(self.vel[idx[k]]);
                }
                if wsum < 1e-12 {
                    continue;
                }
                let chw = tb * h * wsum / hg.compliance;
                let f = chw / (1.0 + chw);
                let dl = -rate * f / wsum;
                for k in 0..4 {
                    self.vel[idx[k]] += g[k] * (dl * w[k]);
                }
            }
        }
    }

    /// Breaks every edge still stretched past the tear strain once the
    /// strain limit and the colliders have had their turn — a yarn that is
    /// straight and still being pulled apart, by a hand against a pin or a
    /// ball driven through a pinned sheet — and the triangles either side of
    /// it with it.
    fn tear(&mut self) {
        let limit = self.fabric.tear_strain;
        let mut broke = false;
        for ei in 0..self.edges.len() {
            let e = &self.edges[ei];
            if !e.alive || e.kind == EdgeKind::Bias {
                continue;
            }
            let l = (self.pos[e.b as usize] - self.pos[e.a as usize]).length();
            if l <= e.rest * (1.0 + limit) {
                continue;
            }
            let tris = e.tris;
            for t in tris {
                if t != NONE && self.tri_alive[t as usize] {
                    self.tri_alive[t as usize] = false;
                    broke = true;
                }
            }
            self.edges[ei].alive = false;
            self.torn += 1;
        }
        if !broke {
            return;
        }
        // what hangs on a removed triangle goes with it
        for e in &mut self.edges {
            if e.alive {
                let has = e
                    .tris
                    .iter()
                    .any(|&t| t != NONE && self.tri_alive[t as usize]);
                if !has {
                    e.alive = false;
                }
            }
        }
        for hg in &mut self.hinges {
            if hg.alive
                && !(self.tri_alive[hg.tris[0] as usize] && self.tri_alive[hg.tris[1] as usize])
            {
                hg.alive = false;
            }
        }
        self.topology = self.topology.wrapping_add(1);
        // masses follow the triangles that remain; a particle left on none
        // keeps its old mass so it falls away rather than freezing
        let old = self.mass.clone();
        self.update_masses();
        for i in 0..self.pos.len() {
            if self.mass[i] == 0.0 {
                self.mass[i] = old[i];
                if !self.pinned[i] && old[i] > 0.0 {
                    self.inv_mass[i] = 1.0 / old[i];
                }
            }
        }
    }

    /// No yarn stretches past the fabric's limit (Provot 1995, as a
    /// projection): a woven fabric's stress–strain curve turns nearly
    /// vertical once its yarns are straight.
    fn limit_strain(&mut self) {
        for e in &self.edges {
            if !e.alive {
                continue;
            }
            let (a, b) = (e.a as usize, e.b as usize);
            let (wa, wb) = (self.inv_mass[a], self.inv_mass[b]);
            let w = wa + wb;
            if w == 0.0 {
                continue;
            }
            let d = self.pos[b] - self.pos[a];
            let l = d.length();
            let max = e.rest * (1.0 + e.limit);
            if l <= max || l < 1e-9 {
                continue;
            }
            let corr = d * ((l - max) / (l * w));
            self.pos[a] += corr * wa;
            self.pos[b] -= corr * wb;
        }
    }

    /// Particle pairs that might meet this step: within the self distance
    /// plus twice the farthest any particle can travel (Müller's "ten
    /// minute physics" cloth self-collision, on a hashed grid).
    fn find_neighbors(&mut self, dt: f32) {
        let n = self.pos.len();
        let vmax = self.vel.iter().map(|v| v.length()).fold(0.0f32, f32::max);
        let travel = (vmax * dt).min(self.settings.self_distance);
        let reach = self.settings.self_distance + 2.0 * travel;
        let cell = reach.max(1e-5);
        let size = (2 * n).max(1);
        let key = |p: Vec3| -> (i32, i32, i32) {
            (
                (p.x / cell).floor() as i32,
                (p.y / cell).floor() as i32,
                (p.z / cell).floor() as i32,
            )
        };
        let hash = |c: (i32, i32, i32)| -> usize {
            let h = (c.0.wrapping_mul(92_837_111))
                ^ (c.1.wrapping_mul(689_287_499))
                ^ (c.2.wrapping_mul(283_923_481));
            (h.unsigned_abs() as usize) % size
        };
        self.cell_start.clear();
        self.cell_start.resize(size + 1, 0);
        for p in &self.pos {
            self.cell_start[hash(key(*p))] += 1;
        }
        let mut acc = 0;
        for c in self.cell_start.iter_mut() {
            acc += *c;
            *c = acc;
        }
        self.cell_entries.clear();
        self.cell_entries.resize(n, 0);
        for (i, p) in self.pos.iter().enumerate() {
            let h = hash(key(*p));
            self.cell_start[h] -= 1;
            self.cell_entries[self.cell_start[h] as usize] = i as u32;
        }
        self.neighbors_start.clear();
        self.neighbors.clear();
        let r2 = reach * reach;
        for i in 0..n {
            self.neighbors_start.push(self.neighbors.len() as u32);
            if self.mass[i] == 0.0 {
                continue;
            }
            let c = key(self.pos[i]);
            for x in c.0 - 1..=c.0 + 1 {
                for y in c.1 - 1..=c.1 + 1 {
                    for z in c.2 - 1..=c.2 + 1 {
                        let h = hash((x, y, z));
                        for k in self.cell_start[h]..self.cell_start[h + 1] {
                            let j = self.cell_entries[k as usize];
                            if j as usize <= i {
                                continue;
                            }
                            if (self.pos[j as usize] - self.pos[i]).length_squared() < r2 {
                                self.neighbors.push(j);
                            }
                        }
                    }
                }
            }
        }
        self.neighbors_start.push(self.neighbors.len() as u32);
        // hashing can list a pair twice (two cells on one bucket)
        for i in 0..n {
            let (s, e) = (
                self.neighbors_start[i] as usize,
                self.neighbors_start[i + 1] as usize,
            );
            self.neighbors[s..e].sort_unstable();
        }
    }

    fn solve_self(&mut self, _h: f32) {
        let d = self.settings.self_distance;
        let d2 = d * d;
        let mu = self.fabric.friction.min(1.0);
        let n = self.pos.len();
        for i in 0..n {
            let (s, e) = (
                self.neighbors_start[i] as usize,
                self.neighbors_start[i + 1] as usize,
            );
            let mut last = NONE;
            for k in s..e {
                let j = self.neighbors[k];
                if j == last {
                    continue;
                }
                last = j;
                let j = j as usize;
                let (wi, wj) = (self.inv_mass[i], self.inv_mass[j]);
                let w = wi + wj;
                if w == 0.0 {
                    continue;
                }
                let dp = self.pos[j] - self.pos[i];
                let l2 = dp.length_squared();
                if l2 >= d2 || l2 < 1e-18 {
                    continue;
                }
                // particles closer than this at rest are the sheet's own
                // neighbours: they only keep from coming closer than they were
                let rest2 = (self.rest_pos[j] - self.rest_pos[i]).length_squared();
                let min = if rest2 < d2 { rest2.sqrt() } else { d };
                let l = l2.sqrt();
                if l >= min {
                    continue;
                }
                let corr = dp * ((min - l) / (l * w));
                self.pos[i] -= corr * wi;
                self.pos[j] += corr * wj;
                // friction: the two move toward their common motion
                let vi = self.pos[i] - self.prev[i];
                let vj = self.pos[j] - self.prev[j];
                let avg = (vi * wj + vj * wi) / w;
                self.pos[i] += (avg - vi) * (mu * wi / w * 2.0).min(1.0);
                self.pos[j] += (avg - vj) * (mu * wj / w * 2.0).min(1.0);
            }
        }
    }

    /// Pushes particles out of colliders, with Coulomb friction against the
    /// surface's own motion over the substep `t0..t1` of the step.
    fn collide(&mut self, t0: f32, t1: f32) -> usize {
        let margin = self.settings.collision_margin;
        let mut contacts = 0;
        for c in &self.colliders {
            if !c.enabled {
                continue;
            }
            let from = c.last_pose.lerp(&c.pose, t0);
            let to = c.last_pose.lerp(&c.pose, t1);
            let mu = (self.fabric.friction * c.friction).sqrt();
            let moving = from != to;
            for i in 0..self.pos.len() {
                if self.inv_mass[i] == 0.0 {
                    continue;
                }
                let x = self.pos[i];
                let (dist, nl) = c.shape.distance(to.to_local(x));
                if dist >= margin {
                    continue;
                }
                contacts += 1;
                let n = to.frame.apply(nl);
                let pen = margin - dist;
                let mut x = x + n * pen;
                // the surface under the particle moved by this much
                let surf = if moving {
                    let start = self.prev[i];
                    to.to_world(from.to_local(start)) - start
                } else {
                    Vec3::ZERO
                };
                let rel = (x - self.prev[i]) - surf;
                let tang = rel - n * rel.dot(n);
                let tl = tang.length();
                if tl > 1e-12 {
                    if tl < mu * pen {
                        x -= tang;
                    } else {
                        x -= tang * ((0.8 * mu * pen) / tl).min(1.0);
                    }
                }
                self.pos[i] = x;
                // depth it already had at the substep's start is pushed out
                // without turning into speed: a cloth laid a little into a
                // surface settles onto it instead of leaping off
                let (d0, _) = c.shape.distance(from.to_local(self.prev[i]));
                let pre = (margin - d0).clamp(0.0, pen);
                if pre > 0.0 {
                    self.prev[i] += n * pre;
                }
            }
        }
        contacts
    }

    /// Recomputes the vertex normals (area-weighted, over whole triangles).
    pub fn update_normals(&mut self) {
        self.normals.iter_mut().for_each(|n| *n = Vec3::ZERO);
        for (t, tri) in self.tris.iter().enumerate() {
            if !self.tri_alive[t] {
                continue;
            }
            let [a, b, c] = tri.map(|i| self.pos[i as usize]);
            let n = (b - a).cross(c - a);
            for &i in tri {
                self.normals[i as usize] += n;
            }
        }
        for n in &mut self.normals {
            let u = n.normalize_or_zero();
            *n = if u == Vec3::ZERO { Vec3::Y } else { u };
        }
    }

    fn update_stats(&mut self, contacts: usize) {
        let mut max_strain = f32::MIN;
        for e in self.edges.iter().filter(|e| e.alive) {
            let l = (self.pos[e.b as usize] - self.pos[e.a as usize]).length();
            max_strain = max_strain.max(l / e.rest - 1.0);
        }
        let ke = (0..self.pos.len())
            .map(|i| 0.5 * self.mass[i] * self.vel[i].length_squared())
            .sum();
        self.stats = Stats {
            particles: self.pos.len(),
            triangles: self.triangle_count(),
            edges: self.edges.iter().filter(|e| e.alive).count(),
            hinges: self.hinges.iter().filter(|h| h.alive).count(),
            torn: self.torn,
            max_strain: if max_strain == f32::MIN {
                0.0
            } else {
                max_strain
            },
            self_pairs: self.neighbors.len(),
            contacts,
            kinetic_energy: ke,
        };
    }

    // ── measurements ──

    /// The area the cloth covers seen from above (its shadow under a sun
    /// overhead), m², by rasterising its triangles onto a `resolution²` grid
    /// over its footprint.
    pub fn projected_area(&self, resolution: usize) -> f32 {
        let res = resolution.max(8);
        let (mut lo, mut hi) = ((f32::MAX, f32::MAX), (f32::MIN, f32::MIN));
        for tri in self.triangles() {
            for i in tri {
                let p = self.pos[i as usize];
                lo = (lo.0.min(p.x), lo.1.min(p.z));
                hi = (hi.0.max(p.x), hi.1.max(p.z));
            }
        }
        if lo.0 >= hi.0 || lo.1 >= hi.1 {
            return 0.0;
        }
        let cw = (hi.0 - lo.0) / res as f32;
        let ch = (hi.1 - lo.1) / res as f32;
        let mut grid = vec![false; res * res];
        for tri in self.triangles() {
            let p = tri.map(|i| {
                let v = self.pos[i as usize];
                ((v.x - lo.0) / cw, (v.z - lo.1) / ch)
            });
            let minx = p
                .iter()
                .map(|q| q.0)
                .fold(f32::MAX, f32::min)
                .floor()
                .max(0.0) as usize;
            let maxx = (p.iter().map(|q| q.0).fold(f32::MIN, f32::max).ceil() as usize).min(res);
            let miny = p
                .iter()
                .map(|q| q.1)
                .fold(f32::MAX, f32::min)
                .floor()
                .max(0.0) as usize;
            let maxy = (p.iter().map(|q| q.1).fold(f32::MIN, f32::max).ceil() as usize).min(res);
            let edge = |a: (f32, f32), b: (f32, f32), x: f32, y: f32| {
                (b.0 - a.0) * (y - a.1) - (b.1 - a.1) * (x - a.0)
            };
            let area = edge(p[0], p[1], p[2].0, p[2].1);
            if area.abs() < 1e-12 {
                continue;
            }
            for y in miny..maxy {
                for x in minx..maxx {
                    let (sx, sy) = (x as f32 + 0.5, y as f32 + 0.5);
                    let w0 = edge(p[1], p[2], sx, sy) * area.signum();
                    let w1 = edge(p[2], p[0], sx, sy) * area.signum();
                    let w2 = edge(p[0], p[1], sx, sy) * area.signum();
                    if w0 >= 0.0 && w1 >= 0.0 && w2 >= 0.0 {
                        grid[y * res + x] = true;
                    }
                }
            }
        }
        grid.iter().filter(|g| **g).count() as f32 * cw * ch
    }

    /// Cusick's drape coefficient of a round specimen of radius `specimen`
    /// draped over a disc of radius `support`: the share of the overhanging
    /// ring its shadow still covers — 0 hanging straight down, 1 standing
    /// out flat. Silks measure about 0.2–0.35, shirtings 0.4–0.6, denims
    /// 0.7 and up.
    pub fn drape_coefficient(&self, specimen: f32, support: f32) -> f32 {
        let pi = core::f32::consts::PI;
        let disc = pi * support * support;
        let ring = pi * specimen * specimen - disc;
        (self.projected_area(256) - disc) / ring
    }
}
