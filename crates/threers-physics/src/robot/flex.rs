//! MuJoCo's deformables (`<flexcomp>`): every point a small body with
//! three translational dofs (rotation locked, as MuJoCo's vertex bodies
//! have slider joints only), its edges held or sprung by tendons, and
//! MuJoCo's own elasticity — the stretch of each triangle or tetrahedron by
//! Young's modulus and Poisson's ratio, and a shell's bending — as forces
//! each step. Pinned points are welded to their body. Drawn as a mesh the
//! points move ([`SpawnedRobot::sync_scene`]).

use super::SpawnedRobot;
use crate::body::{BodyId, LockedAxes, RigidBody};
use crate::collider::Collider;
use crate::joint::Joint;
use crate::material::InteractionGroups;
use crate::shape::Shape;
use crate::tendon::{Tendon, TendonKind, TendonPoint};
use crate::world::World;
use std::sync::Arc;
use threers::core::{BufferAttribute, BufferGeometry, Mesh, Object3D, ObjectArena, ObjectId};
use threers::loaders::robot::{Pose, RobotFlex, RobotModel};
use threers::materials::{Material, StandardMaterial};
use threers::math::{Color, Vector3};

/// The collision group flex points sit in: they collide with everything
/// but each other.
const FLEX_GROUP: u32 = 1 << 31;

/// A spawned flex.
#[derive(Debug, Clone)]
pub(super) struct FlexRuntime {
    pub(super) name: String,
    pub(super) bodies: Vec<BodyId>,
    /// Points free to move (not pinned).
    free: Vec<bool>,
    dim: usize,
    elements: Vec<Vec<usize>>,
    /// Each element's edges' rest lengths, in MuJoCo's local edge order.
    rest: Vec<[f64; 6]>,
    /// Each element's stretch metric (`nedge × nedge`), when it is elastic.
    metric: Vec<[f64; 36]>,
    /// Interior edges with their flaps, and MuJoCo's 17 bending numbers.
    flaps: Vec<[usize; 4]>,
    bending: Vec<[f64; 17]>,
    damping: f32,
    /// The surface drawn: triangles by point.
    faces: Vec<[usize; 3]>,
    node: Option<ObjectId>,
}

/// MuJoCo's local edges of a triangle and of a tetrahedron.
const EDGES_2D: [[usize; 2]; 3] = [[1, 2], [2, 0], [0, 1]];
const EDGES_3D: [[usize; 2]; 6] = [[0, 1], [1, 2], [2, 0], [2, 3], [0, 3], [1, 3]];
/// A tetrahedron's faces and which two faces each edge's basis uses.
const FACES_3D: [[usize; 3]; 4] = [[2, 1, 0], [0, 1, 3], [1, 2, 3], [2, 0, 3]];
const EDGE_FACES_3D: [[usize; 2]; 6] = [[2, 3], [1, 3], [2, 1], [1, 0], [0, 2], [0, 3]];

type V = [f64; 3];
fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn cross(a: V, b: V) -> V {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn norm(a: V) -> f64 {
    dot(a, a).sqrt()
}
fn v64(v: Vector3) -> V {
    [f64::from(v.x), f64::from(v.y), f64::from(v.z)]
}

/// MuJoCo's `ComputeStiffness`: an element's metric on its edges' squared
/// length changes, from the symmetrized edge-normal bases (Weischedel).
fn stiffness(x: &[V], v: &[usize], young: f64, poisson: f64, thickness: f64) -> [f64; 36] {
    let three = v.len() == 4;
    let nedge = if three { 6 } else { 3 };
    let volume = if three {
        dot(
            cross(sub(x[v[1]], x[v[0]]), sub(x[v[2]], x[v[0]])),
            sub(x[v[3]], x[v[0]]),
        ) / 6.0
    } else {
        norm(cross(sub(x[v[1]], x[v[0]]), sub(x[v[2]], x[v[0]]))) / 2.0
    };
    let mu = young / (2.0 * (1.0 + poisson)) * volume.abs() / 4.0 * thickness;
    let la = young * poisson / ((1.0 + poisson) * (1.0 - 2.0 * poisson)) * volume.abs() / 4.0
        * thickness;
    let mut basis = [[0.0f64; 9]; 6];
    for (e, b) in basis.iter_mut().enumerate().take(nedge) {
        let (l, r): (V, V) = if three {
            let [fl, fr] = EDGE_FACES_3D[e];
            let face = |f: usize| FACES_3D[f].map(|k| x[v[k]]);
            let (fl, fr) = (face(fl), face(fr));
            (
                cross(sub(fl[1], fl[0]), sub(fl[2], fl[0])),
                cross(sub(fr[1], fr[0]), sub(fr[2], fr[0])),
            )
        } else {
            // Faces of a triangle are its edges: the other two's normals.
            let face = |f: usize| EDGES_2D[f].map(|k| x[v[k]]);
            let (fl, fr) = (face((e + 1) % 3), face((e + 2) % 3));
            let edge_l = sub(fl[0], fl[1]);
            let edge_r = sub(fr[1], fr[0]);
            let n = cross(edge_r, edge_l);
            let n = n.map(|c| c / norm(n).max(1e-30));
            (cross(n, edge_l), cross(edge_r, n))
        };
        let scale = if three {
            36.0 * 2.0 * volume * volume
        } else {
            8.0 * volume * volume
        };
        for i in 0..3 {
            for j in 0..3 {
                b[3 * i + j] = (l[i] * r[j] + r[i] * l[j]) / scale;
            }
        }
    }
    let tr = |b: &[f64; 9]| b[0] + b[4] + b[8];
    let mut k = [0.0f64; 36];
    for e1 in 0..nedge {
        for e2 in 0..nedge {
            let mut tree = 0.0;
            for i in 0..3 {
                for j in 0..3 {
                    tree += basis[e1][3 * i + j] * basis[e2][3 * j + i];
                }
            }
            k[nedge * e1 + e2] = mu * tree + la * tr(&basis[e2]) * tr(&basis[e1]);
        }
    }
    k
}

/// MuJoCo's `ComputeBending`: the discrete shell's bending (Wardetzky's
/// cotangent operator, Garg's curved reference) for the edge `v[0]–v[1]`
/// with flaps `v[2]`, `v[3]`.
fn bending(x: &[V], v: [usize; 4], mu: f64, thickness: f64) -> [f64; 17] {
    let cot = |a: usize, b: usize, c: usize| {
        let (e1, e2) = (sub(x[b], x[a]), sub(x[c], x[a]));
        dot(e1, e2) / norm(cross(e1, e2)).max(1e-30)
    };
    let area = |a: usize, b: usize, c: usize| norm(cross(sub(x[b], x[a]), sub(x[c], x[a]))) / 2.0;
    let (a01, a02, a03, a04) = (
        cot(v[0], v[1], v[2]),
        cot(v[0], v[3], v[1]),
        cot(v[1], v[2], v[0]),
        cot(v[1], v[0], v[3]),
    );
    let c = [a03 + a04, a01 + a02, -(a01 + a03), -(a02 + a04)];
    let volume = area(v[0], v[1], v[2]) + area(v[1], v[0], v[3]);
    let k = 3.0 * mu * thickness.powi(3) / (24.0 * volume);
    let (v0, v1, v2, v3) = (x[v[0]], x[v[1]], x[v[2]], x[v[3]]);
    let (e0, e1, e2, e3, e4) = (
        sub(v1, v0),
        sub(v2, v0),
        sub(v3, v0),
        sub(v2, v1),
        sub(v3, v1),
    );
    let t0 = [0, 1, 2].map(|i| -(a03 * e1[i] + a01 * e3[i]));
    let t1 = [0, 1, 2].map(|i| -(a04 * e2[i] + a02 * e4[i]));
    let sqr = dot(e0, e0);
    let cos_theta = -dot(t0, t1) / sqr;
    let mut b = [0.0f64; 17];
    for i in 0..4 {
        for j in 0..4 {
            b[4 * i + j] += c[i] * c[j] * cos_theta * k;
        }
    }
    let n = cross(e0, e1);
    b[16] = dot(n, e2) * (a01 - a03) * (a04 - a02) * k / (sqr * sqr.sqrt());
    b
}

impl SpawnedRobot {
    /// Build every flex: points, pins, edges, elasticity, and its mesh.
    pub(super) fn spawn_flexes(
        &mut self,
        model: &RobotModel,
        world: &mut World,
        mut scene: Option<(&mut ObjectArena, ObjectId)>,
    ) {
        for flex in &model.flexes {
            if let Some(rt) = self.spawn_flex(
                flex,
                model,
                world,
                scene.as_mut().map(|(a, p)| (&mut **a, *p)),
            ) {
                self.flexes.push(rt);
            }
        }
    }

    fn spawn_flex(
        &mut self,
        flex: &RobotFlex,
        model: &RobotModel,
        world: &mut World,
        scene: Option<(&mut ObjectArena, ObjectId)>,
    ) -> Option<FlexRuntime> {
        let (parent, local) = self.frames.model_body(flex.body)?;
        let parent_body = world.body(parent)?;
        let frame = Pose::new(parent_body.translation(), parent_body.rotation()).compose(&local);
        let parent_fixed = parent_body.is_fixed();
        let n = flex.points.len();
        if n == 0 {
            return None;
        }
        let positions: Vec<Vector3> = flex
            .points
            .iter()
            .map(|p| frame.transform_point(*p))
            .collect();
        let mass = (flex.mass / n as f32).max(1e-6);
        let inertia = 0.4 * mass * flex.radius * flex.radius;
        let model_contact = super::contact_model(&flex.contact);
        let mut bodies = Vec::with_capacity(n);
        let mut free = vec![true; n];
        for (i, &p) in positions.iter().enumerate() {
            let pinned = flex.pinned.contains(&i);
            free[i] = !pinned;
            let builder = if pinned && parent_fixed {
                RigidBody::fixed()
            } else {
                RigidBody::dynamic()
            };
            let collider = Collider::new(Shape::ball(flex.radius.max(1e-4)))
                .groups(InteractionGroups::new(FLEX_GROUP, !FLEX_GROUP))
                .margin(flex.contact.margin, flex.contact.gap)
                .contact_model(model_contact);
            let id = world.add_body(
                builder
                    .translation(p)
                    .mass(mass)
                    .principal_inertia(Vector3::new(inertia, inertia, inertia))
                    .locked_axes(LockedAxes::ROTATION)
                    .linear_damping(0.0)
                    .angular_damping(0.0)
                    .collider(collider),
            );
            if pinned && !parent_fixed {
                let weld = Joint::fixed_at_point(world.bodies(), parent, id, p)?;
                world.add_joint(weld);
            }
            self.bodies.insert(format!("{}_{i}", flex.name), id);
            bodies.push(id);
        }
        let x: Vec<V> = positions.iter().map(|&p| v64(p)).collect();
        // Edges: each once, held or sprung.
        let local_edges: &[[usize; 2]] = match flex.dim {
            1 => &[[0, 1]],
            2 => &EDGES_2D,
            _ => &EDGES_3D,
        };
        let mut edges: Vec<[usize; 2]> = Vec::new();
        for el in &flex.elements {
            for e in local_edges {
                let (a, b) = (el[e[0]], el[e[1]]);
                let key = [a.min(b), a.max(b)];
                if !edges.contains(&key) {
                    edges.push(key);
                }
            }
        }
        if flex.edge_equality || flex.edge_stiffness > 0.0 || flex.edge_damping > 0.0 {
            for [a, b] in &edges {
                if !free[*a] && !free[*b] {
                    continue;
                }
                let length = (positions[*a] - positions[*b]).length();
                let mut t = Tendon::new(vec![
                    TendonPoint::new(bodies[*a], Vector3::ZERO),
                    TendonPoint::new(bodies[*b], Vector3::ZERO),
                ]);
                t.kind = if flex.edge_equality {
                    TendonKind::Limit {
                        min: length,
                        max: length,
                    }
                } else {
                    TendonKind::Spring {
                        rest_length: length,
                        stiffness: flex.edge_stiffness,
                        damping: flex.edge_damping,
                    }
                };
                t.pushes = true;
                world.add_tendon(t);
            }
        }
        // MuJoCo's elasticity: stretch for solids and (elastic2d ≥ 2) shells,
        // bending for shells (elastic2d 1 or 3).
        let (young, poisson) = (f64::from(flex.young), f64::from(flex.poisson));
        let stretch = young > 0.0
            && (flex.dim == 3 || (flex.dim == 2 && flex.elastic2d >= 2 && flex.thickness > 0.0));
        let metric: Vec<[f64; 36]> = if stretch {
            let thickness = if flex.dim == 3 {
                4.0
            } else {
                f64::from(flex.thickness)
            };
            flex.elements
                .iter()
                .map(|el| stiffness(&x, el, young, poisson, thickness))
                .collect()
        } else {
            Vec::new()
        };
        let rest: Vec<[f64; 6]> = flex
            .elements
            .iter()
            .map(|el| {
                let mut r = [0.0; 6];
                for (k, e) in local_edges.iter().enumerate() {
                    r[k] = norm(sub(x[el[e[0]]], x[el[e[1]]]));
                }
                r
            })
            .collect();
        let (mut flaps, mut bend) = (Vec::new(), Vec::new());
        if flex.dim == 2
            && young > 0.0
            && (flex.elastic2d == 1 || flex.elastic2d == 3)
            && flex.thickness > 0.0
        {
            // MuJoCo's flap stencil: each edge, and the far point of each
            // triangle on it.
            let mut open: Vec<([usize; 2], [i64; 4])> = Vec::new();
            for el in &flex.elements {
                for e in EDGES_2D {
                    let (a, b) = (el[e[0]], el[e[1]]);
                    let far = el[(e[1] + 1) % 3];
                    let key = [a.min(b), a.max(b)];
                    match open.iter_mut().find(|(k, _)| *k == key) {
                        Some((_, f)) => f[3] = far as i64,
                        None => open.push((key, [a as i64, b as i64, far as i64, -1])),
                    }
                }
            }
            let mu = young / (2.0 * (1.0 + poisson));
            for (_, f) in open {
                if f[3] < 0 {
                    continue;
                }
                let v = f.map(|k| k as usize);
                flaps.push(v);
                bend.push(bending(&x, v, mu, f64::from(flex.thickness)));
            }
        }
        // The surface: a shell's triangles, a solid's outer faces.
        let faces: Vec<[usize; 3]> = match flex.dim {
            2 => flex.elements.iter().map(|e| [e[0], e[1], e[2]]).collect(),
            3 => {
                let mut all: Vec<([usize; 3], [usize; 3])> = Vec::new();
                for el in &flex.elements {
                    for f in FACES_3D {
                        let tri = f.map(|k| el[k]);
                        let mut key = tri;
                        key.sort();
                        all.push((key, tri));
                    }
                }
                let mut out = Vec::new();
                for (key, tri) in &all {
                    if all.iter().filter(|(k, _)| k == key).count() == 1 {
                        out.push(*tri);
                    }
                }
                out
            }
            _ => Vec::new(),
        };
        let node = match scene {
            Some((arena, parent_node)) if !faces.is_empty() => {
                let rgba = flex
                    .rgba
                    .or_else(|| {
                        flex.material
                            .as_deref()
                            .and_then(|m| model.material(m))
                            .map(|m| m.rgba)
                    })
                    .unwrap_or([0.5, 0.5, 0.5, 1.0]);
                let mut m = StandardMaterial::new(Color {
                    r: rgba[0],
                    g: rgba[1],
                    b: rgba[2],
                });
                m.side = 2;
                if rgba[3] < 1.0 {
                    m.opacity = rgba[3];
                    m.transparent = Some(true);
                }
                let mut obj = Object3D::mesh(Mesh::from_arc(
                    Arc::new(surface(&positions, &faces)),
                    Arc::new(Material::Standard(m)),
                ));
                obj.name = flex.name.clone();
                obj.cast_shadow = true;
                obj.receive_shadow = true;
                let id = arena.insert(obj);
                arena.add_child(parent_node, id);
                Some(id)
            }
            _ => None,
        };
        Some(FlexRuntime {
            name: flex.name.clone(),
            bodies,
            free,
            dim: flex.dim,
            elements: flex.elements.clone(),
            rest,
            metric,
            flaps,
            bending: bend,
            damping: flex.damping,
            faces,
            node,
        })
    }

    /// Every flex's elasticity, as forces on its points this step: MuJoCo's
    /// `mj_flexPassiveStretch` and `mj_flexPassiveBend`.
    pub(super) fn apply_flex_forces(&self, world: &mut World) {
        let dt = f64::from(world.timestep);
        for f in &self.flexes {
            if f.metric.is_empty() && f.bending.is_empty() {
                continue;
            }
            let (mut x, mut v) = (
                Vec::with_capacity(f.bodies.len()),
                Vec::with_capacity(f.bodies.len()),
            );
            for &id in &f.bodies {
                let b = world.body(id);
                x.push(b.map_or([0.0; 3], |b| v64(b.translation())));
                v.push(b.map_or([0.0; 3], |b| v64(b.linear_velocity)));
            }
            let mut force = vec![[0.0f64; 3]; f.bodies.len()];
            let kd = if dt > 0.0 {
                f64::from(f.damping) / dt
            } else {
                0.0
            };
            let edges: &[[usize; 2]] = if f.dim == 3 { &EDGES_3D } else { &EDGES_2D };
            let nedge = edges.len();
            for (t, el) in f.elements.iter().enumerate() {
                let Some(k) = f.metric.get(t) else { break };
                let mut elongation = [0.0f64; 6];
                let mut gradient = [[[0.0f64; 3]; 2]; 6];
                for (e, ed) in edges.iter().enumerate() {
                    let (a, b) = (el[ed[0]], el[ed[1]]);
                    let d = sub(x[a], x[b]);
                    gradient[e] = [d, d.map(|c| -c)];
                    let length = norm(d);
                    let rate = if length > 0.0 {
                        dot(d, sub(v[a], v[b])) / length
                    } else {
                        0.0
                    };
                    let previous = length - rate * dt;
                    let r = f.rest[t][e];
                    elongation[e] =
                        length * length - r * r + (length * length - previous * previous) * kd;
                }
                for e1 in 0..nedge {
                    for e2 in 0..nedge {
                        for i in 0..2 {
                            let vert = el[edges[e2][i]];
                            for c in 0..3 {
                                force[vert][c] -=
                                    elongation[e1] * gradient[e2][i][c] * k[nedge * e1 + e2];
                            }
                        }
                    }
                }
            }
            for (e, flap) in f.flaps.iter().enumerate() {
                let b = &f.bending[e];
                let ed = [
                    sub(x[flap[1]], x[flap[0]]),
                    sub(x[flap[2]], x[flap[0]]),
                    sub(x[flap[3]], x[flap[0]]),
                ];
                let mut frc = [
                    cross(ed[1], ed[2]),
                    cross(ed[2], ed[0]),
                    cross(ed[0], ed[1]),
                    [0.0; 3],
                ];
                frc[3] = frc[2];
                frc[2] = frc[1];
                frc[1] = frc[0];
                frc[0] = [0, 1, 2].map(|c| -(frc[1][c] + frc[2][c] + frc[3][c]));
                for i in 0..4 {
                    if !f.free[flap[i]] {
                        continue;
                    }
                    for c in 0..3 {
                        let (mut spring, mut damper) = (0.0, 0.0);
                        for j in 0..4 {
                            spring += b[4 * i + j] * x[flap[j]][c];
                            let vj = if f.free[flap[j]] { v[flap[j]][c] } else { 0.0 };
                            damper += b[4 * i + j] * vj;
                        }
                        spring += b[16] * frc[i][c];
                        force[flap[i]][c] -= spring + f64::from(f.damping) * damper;
                    }
                }
            }
            for (i, &id) in f.bodies.iter().enumerate() {
                if !f.free[i] {
                    continue;
                }
                if let Some(b) = world.body_mut(id) {
                    let [fx, fy, fz] = force[i];
                    b.add_force(Vector3::new(fx as f32, fy as f32, fz as f32));
                }
            }
        }
    }

    /// A flex's points in the world, in its own order (MuJoCo's
    /// `flexvert_xpos`).
    pub fn flex_points(&self, world: &World, name: &str) -> Option<Vec<Vector3>> {
        let f = self.flexes.iter().find(|f| f.name == name)?;
        Some(
            f.bodies
                .iter()
                .map(|&id| world.body(id).map_or(Vector3::ZERO, |b| b.translation()))
                .collect(),
        )
    }

    /// Redraw every flex's surface where its points are.
    pub(super) fn sync_flexes(&self, world: &World, arena: &mut ObjectArena) {
        for f in &self.flexes {
            let Some(node) = f.node else { continue };
            let positions: Vec<Vector3> = f
                .bodies
                .iter()
                .map(|&id| world.body(id).map_or(Vector3::ZERO, |b| b.translation()))
                .collect();
            if let Some(obj) = arena.get_mut(node)
                && let threers::core::ObjectKind::Mesh(m) = &mut obj.kind
            {
                m.geometry = Arc::new(surface(&positions, &f.faces));
            }
        }
    }
}

/// The drawn surface at these points.
fn surface(points: &[Vector3], faces: &[[usize; 3]]) -> BufferGeometry {
    let mut g = BufferGeometry::new();
    g.set_attribute(
        "position",
        BufferAttribute::new(points.iter().flat_map(|p| [p.x, p.y, p.z]).collect(), 3),
    );
    g.set_index(faces.iter().flat_map(|f| f.map(|i| i as u32)).collect());
    threers::utils::compute_vertex_normals(&mut g);
    g
}

#[cfg(test)]
mod tests {
    use super::super::{spawn_robot, RobotOptions};
    use super::*;
    use threers::loaders::robot::{parse_mjcf, NoAssets};

    fn build(doc: &str) -> (World, SpawnedRobot) {
        let model = parse_mjcf(doc, &NoAssets).unwrap();
        let mut world = World::new();
        // MuJoCo's own step: elasticity is an explicit force, stable only
        // well under the stiffest element's period.
        let options = RobotOptions {
            use_model_options: true,
            ..Default::default()
        };
        let robot = spawn_robot(&model, &mut world, None, &options);
        assert!(
            !robot.warnings.iter().any(|w| w.contains("left out")),
            "{:?}",
            robot.warnings
        );
        (world, robot)
    }

    #[test]
    fn grids_as_mujoco_lays_them_out() {
        let m = parse_mjcf(
            r#"<mujoco><worldbody>
              <flexcomp name="cloth" type="grid" dim="2" count="3 2 1" spacing=".1 .2 .1" pos="0 0 1"><pin grid="0 0 2 1"/></flexcomp>
              <flexcomp name="jelly" type="grid" dim="3" count="2 2 2" spacing=".1 .1 .1"/></worldbody></mujoco>"#,
            &NoAssets,
        )
        .unwrap();
        let cloth = &m.flexes[0];
        assert_eq!((cloth.points.len(), cloth.elements.len()), (6, 4));
        assert!(
            (cloth.points[0] - Vector3::new(-0.1, -0.1, 1.0)).length() < 1e-6,
            "centred: {:?}",
            cloth.points[0]
        );
        assert_eq!(cloth.elements[0], vec![0, 2, 3], "MuJoCo's first triangle");
        assert_eq!(cloth.pinned, vec![0, 5]);
        let jelly = &m.flexes[1];
        assert_eq!((jelly.points.len(), jelly.elements.len()), (8, 6));
        // The cube's corners here are 0, 4, 6, 2, 1, 5, 7, 3; cube2tets' first
        // tetrahedron is corners 0, 3, 1, 7.
        assert_eq!(
            jelly.elements[0],
            vec![0, 2, 4, 3],
            "MuJoCo's first tetrahedron"
        );
    }

    /// Moving or turning a flex whole stores no elastic energy: its forces
    /// vanish.
    #[test]
    fn rigid_motions_cost_nothing() {
        for doc in [
            r#"<mujoco><worldbody><flexcomp name="f" type="grid" dim="2" count="3 3 1" spacing=".1 .1 .1">
              <elasticity young="1e5" poisson=".3" thickness=".01" elastic2d="both"/></flexcomp></worldbody></mujoco>"#,
            r#"<mujoco><worldbody><flexcomp name="f" type="grid" dim="3" count="3 3 3" spacing=".1 .1 .1">
              <elasticity young="1e5" poisson=".3"/></flexcomp></worldbody></mujoco>"#,
        ] {
            let (mut world, robot) = build(doc);
            world.gravity = Vector3::ZERO;
            let turn = threers::math::Quaternion::from_axis_angle(
                Vector3::new(0.3, 1.0, -0.2).normalize(),
                0.8,
            );
            for &id in &robot.flexes[0].bodies {
                let b = world.body_mut(id).unwrap();
                let p = b.translation();
                b.set_position(crate::math::Isometry::new(
                    p.apply_quaternion(turn) + Vector3::new(0.5, 2.0, -1.0),
                    threers::math::Quaternion::identity(),
                ));
            }
            robot.apply_flex_forces(&mut world);
            for &id in &robot.flexes[0].bodies {
                let f = world.body(id).unwrap().accumulated_force();
                assert!(f.length() < 1e-2, "{f:?}");
            }
            // And a stretch is resisted.
            for &id in &robot.flexes[0].bodies {
                let b = world.body_mut(id).unwrap();
                let p = b.translation();
                b.set_position(crate::math::Isometry::new(
                    Vector3::new(p.x * 1.1, p.y, p.z),
                    threers::math::Quaternion::identity(),
                ));
                b.reset_forces();
            }
            robot.apply_flex_forces(&mut world);
            // Pulled back: the forces do negative work on the stretch.
            let pulled: f32 = robot.flexes[0]
                .bodies
                .iter()
                .map(|&id| {
                    let b = world.body(id).unwrap();
                    -b.accumulated_force().x * b.translation().x
                })
                .sum();
            assert!(pulled > 1e-3, "{pulled}");
        }
    }

    /// Cloth held by two corners hangs, every edge at its length.
    #[test]
    fn cloth_hangs_with_its_edges_held() {
        let (mut world, mut robot) = build(
            r#"<mujoco><worldbody><flexcomp name="cloth" type="grid" dim="2" count="5 5 1" spacing=".1 .1 .1" pos="0 0 1"
               mass=".5" radius=".01"><edge equality="true"/><pin grid="0 4 4 4"/></flexcomp></worldbody></mujoco>"#,
        );
        let rest = robot.flex_points(&world, "cloth").unwrap();
        for _ in 0..720 {
            robot.step_fixed(&mut world);
        }
        let now = robot.flex_points(&world, "cloth").unwrap();
        // Pins stay put; the free edge has dropped.
        assert!((now[4] - rest[4]).length() < 1e-4 && (now[24] - rest[24]).length() < 1e-4);
        assert!(now[0].y < rest[0].y - 0.2, "{:?}", now[0]);
        // Neighbours along a grid row stay 0.1 apart — a little more while it
        // swings (it has no damping), as soft constraints stretch.
        let mut lengths = Vec::new();
        for i in 0..5 {
            for j in 0..4 {
                lengths.push((now[5 * i + j] - now[5 * i + j + 1]).length());
            }
        }
        let mean = lengths.iter().sum::<f32>() / lengths.len() as f32;
        let max = lengths.iter().copied().fold(0.0f32, f32::max);
        assert!(
            (mean - 0.1).abs() < 0.001 && max < 0.103,
            "mean {mean}, max {max}"
        );
    }

    /// An elastic jelly keeps its shape on the floor; without elasticity
    /// its points pile flat.
    #[test]
    fn jelly_holds_its_shape() {
        let height = |elastic: bool| {
            let doc = format!(
                r#"<mujoco><worldbody><geom type="plane" size="5 5 .1"/>
                  <flexcomp name="jelly" type="grid" dim="3" count="4 4 4" spacing=".05 .05 .05" pos="0 0 .1" mass="1" radius=".005">
                  {}</flexcomp></worldbody></mujoco>"#,
                if elastic {
                    r#"<elasticity young="5e3" poisson=".2" damping=".002"/>"#
                } else {
                    ""
                }
            );
            let (mut world, mut robot) = build(&doc);
            for _ in 0..1500 {
                robot.step_fixed(&mut world);
            }
            let pts = robot.flex_points(&world, "jelly").unwrap();
            pts.iter().map(|p| p.y).fold(f32::MIN, f32::max)
                - pts.iter().map(|p| p.y).fold(f32::MAX, f32::min)
        };
        let (firm, slump) = (height(true), height(false));
        assert!(firm > 0.13 && firm < 0.155, "holds near its 0.15 m: {firm}");
        assert!(slump < 0.05, "piles flat: {slump}");
    }

    /// Bending: fold one flap of a flat pair of triangles and it is pushed
    /// back toward flat, in proportion to Young's modulus and the cube of
    /// thickness; without
    /// `elastic2d="bend"` nothing pushes.
    #[test]
    fn bending_unfolds_a_shell() {
        let push = |young: &str, mode: &str, thickness: &str| {
            let (mut world, robot) = build(&format!(
                r#"<mujoco><worldbody><flexcomp name="f" type="direct" dim="2"
                  point="0 0 0  .1 0 0  .05 .1 0  .05 -.1 0" element="0 1 2  1 0 3">
                  <elasticity young="{young}" poisson=".3" thickness="{thickness}" elastic2d="{mode}"/></flexcomp></worldbody></mujoco>"#
            ));
            // The model's +Z is this world's +Y: lift the far flap's point.
            let id = robot.flexes[0].bodies[3];
            let b = world.body_mut(id).unwrap();
            let p = b.translation();
            b.set_position(crate::math::Isometry::new(
                p + Vector3::new(0.0, 0.02, 0.0),
                threers::math::Quaternion::identity(),
            ));
            robot.apply_flex_forces(&mut world);
            world.body(id).unwrap().accumulated_force().y
        };
        let (soft, stiff, none) = (
            push("1e5", "bend", ".01"),
            push("2e5", "bend", ".01"),
            push("1e5", "none", ".01"),
        );
        let thick = push("1e5", "bend", ".02");
        assert!(
            (thick / soft - 8.0).abs() < 1e-2,
            "as the cube of thickness: {soft} {thick}"
        );
        assert!(soft < -1e-4, "pushed back down: {soft}");
        assert!(
            (stiff / soft - 2.0).abs() < 1e-3,
            "in proportion: {soft} {stiff}"
        );
        assert_eq!(none, 0.0);
    }

    /// MuJoCo's stretch metric is linear elasticity in its own convention:
    /// its energy ¼·δᵀKδ (δ the edges' squared-length changes) is in
    /// proportion to μ·E:E + λ·(tr E)² for every small strain E — the same
    /// ratio for a stretch, a shear and a squeeze. (Its λ term lacks the
    /// textbook ½: `k = μ·trEE + λ·trE·trE`, as MuJoCo assembles it.)
    #[test]
    fn the_metric_is_linear_elasticity() {
        let rest: Vec<V> = vec![
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.2, 0.9, 0.0],
            [0.3, 0.2, 0.8],
        ];
        let (young, poisson) = (1000.0, 0.3);
        let k = stiffness(&rest, &[0, 1, 2, 3], young, poisson, 4.0);
        let mu = young / (2.0 * (1.0 + poisson));
        let la = young * poisson / ((1.0 + poisson) * (1.0 - 2.0 * poisson));
        let ratio = |f: [[f64; 3]; 3]| {
            let x: Vec<V> = rest
                .iter()
                .map(|p| [0, 1, 2].map(|r| f[r][0] * p[0] + f[r][1] * p[1] + f[r][2] * p[2]))
                .collect();
            let mut d = [0.0; 6];
            for (e, ed) in EDGES_3D.iter().enumerate() {
                let (now, then) = (sub(x[ed[0]], x[ed[1]]), sub(rest[ed[0]], rest[ed[1]]));
                d[e] = dot(now, now) - dot(then, then);
            }
            let mut energy = 0.0;
            for a in 0..6 {
                for b in 0..6 {
                    energy += 0.25 * d[a] * k[6 * a + b] * d[b];
                }
            }
            // Green strain, E = ½(FᵀF − I).
            let mut e = [[0.0f64; 3]; 3];
            for i in 0..3 {
                for j in 0..3 {
                    e[i][j] = 0.5
                        * ((0..3).map(|r| f[r][i] * f[r][j]).sum::<f64>()
                            - if i == j { 1.0 } else { 0.0 });
                }
            }
            let ee: f64 = (0..3)
                .flat_map(|i| (0..3).map(move |j| (i, j)))
                .map(|(i, j)| e[i][j] * e[i][j])
                .sum();
            let tr = e[0][0] + e[1][1] + e[2][2];
            energy / (mu * ee + la * tr * tr)
        };
        let stretch = ratio([[1.001, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);
        let shear = ratio([[1.0, 0.001, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);
        let squeeze = ratio([[1.0, 0.0, 0.0], [0.0, 0.999, 0.0], [0.0, 0.0, 1.002]]);
        assert!(
            (stretch / shear - 1.0).abs() < 1e-2 && (squeeze / shear - 1.0).abs() < 1e-2,
            "{stretch} {shear} {squeeze}"
        );
    }
}
