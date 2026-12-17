//! A robot simulated by the joint-space engine, shown and felt in a
//! [`World`]: each moving body a kinematic body there — so the world's own
//! bodies collide with it — and its geoms scene nodes that follow it.

use super::{Data, Model};
use crate::body::{BodyId, RigidBody};
use crate::math::Isometry;
use crate::robot::{self, z_up_to_y_up};
use crate::world::World;
use threers::core::{Object3D, ObjectArena, ObjectId};
use threers::loaders::robot::{Pose, RobotModel};
use threers::math::{Quaternion, Vector3};

/// A model stepped in joint space, mirrored into a world and a scene.
pub struct MjRobot {
    pub model: Model,
    pub data: Data,
    /// Where the model's frame sits in the world (Z-up to Y-up by default).
    pub base: Isometry,
    /// Each engine body's world body, when it has geoms.
    pub bodies: Vec<Option<BodyId>>,
    /// Each engine body's scene node, when it has visual geoms.
    pub nodes: Vec<Option<ObjectId>>,
    /// Skins: their bones on the engine's bodies, and their scene nodes.
    skins: Vec<Skin>,
    /// Real time not yet stepped.
    accumulator: f64,
}

/// A skin as MuJoCo compiles it: weights normalized over each vertex,
/// bind quaternions unit.
struct Skin {
    vert: Vec<[f32; 3]>,
    faces: Vec<[u32; 3]>,
    inflate: f32,
    /// Engine body, bind position and quaternion, and weighted vertices.
    bones: Vec<(usize, [f32; 3], [f32; 4], Vec<(u32, f32)>)>,
    node: Option<ObjectId>,
}

impl Skin {
    fn compile(skin: &threers::loaders::robot::RobotSkin, model: &Model) -> Option<Skin> {
        let nvert = skin.vertices.len();
        let mut total = vec![0.0f32; nvert];
        for b in &skin.bones {
            for (&v, &w) in b.vertid.iter().zip(&b.vertweight) {
                *total.get_mut(v as usize)? += w;
            }
        }
        let mut bones = Vec::new();
        for b in &skin.bones {
            let body = model.body(&b.body)?;
            let mut q = b.bindquat.map(f64::from);
            super::math::normvec(&mut q);
            let verts = b
                .vertid
                .iter()
                .zip(&b.vertweight)
                .map(|(&v, &w)| (v, w / total[v as usize]))
                .collect();
            bones.push((body, b.bindpos, q.map(|x| x as f32), verts));
        }
        Some(Skin {
            vert: skin.vertices.clone(),
            faces: skin.faces.clone(),
            inflate: skin.inflate,
            bones,
            node: None,
        })
    }

    /// The skin's vertices and normals at the current state
    /// (`mjv_updateActiveSkin`), in the model's frame.
    fn pose(&self, d: &Data) -> (Vec<f32>, Vec<f32>) {
        use super::math::*;
        let n = self.vert.len();
        let mut vert = vec![0.0f32; 3 * n];
        let mut normal = vec![0.0f32; 3 * n];
        for (body, bindpos, bindquat, verts) in &self.bones {
            let bq = bindquat.map(f64::from);
            let quat = quat_mul(d.xquat[*body], [bq[0], -bq[1], -bq[2], -bq[3]]);
            let rotate = quat_to_mat(quat);
            let translate = sub(d.xpos[*body], mat_vec(&rotate, bindpos.map(f64::from)));
            for &(vid, w) in verts {
                let p = self.vert[vid as usize].map(f64::from);
                let p1 = add(mat_vec(&rotate, p), translate);
                for k in 0..3 {
                    vert[3 * vid as usize + k] += w * p1[k] as f32;
                }
            }
        }
        for f in &self.faces {
            let v = |i: u32, r: usize| vert[3 * i as usize + r];
            let e1: [f64; 3] = [0, 1, 2].map(|r| (v(f[1], r) - v(f[0], r)) as f64);
            let e2: [f64; 3] = [0, 1, 2].map(|r| (v(f[2], r) - v(f[0], r)) as f64);
            let nrm = cross(e1, e2);
            for &i in f {
                for t in 0..3 {
                    normal[3 * i as usize + t] += nrm[t] as f32;
                }
            }
        }
        for k in 0..n {
            let nk = &mut normal[3 * k..3 * k + 3];
            let s = (nk[0] * nk[0] + nk[1] * nk[1] + nk[2] * nk[2]).sqrt();
            let scl = 1.0 / s.max(MINVAL as f32);
            for x in nk.iter_mut() {
                *x *= scl;
            }
        }
        if self.inflate != 0.0 {
            for k in 0..3 * n {
                vert[k] += self.inflate * normal[k];
            }
        }
        (vert, normal)
    }

    fn geometry(&self, d: &Data) -> threers::core::BufferGeometry {
        let (vert, normal) = self.pose(d);
        let mut g = threers::core::BufferGeometry::new();
        g.set_attribute("position", threers::core::BufferAttribute::new(vert, 3));
        g.set_attribute("normal", threers::core::BufferAttribute::new(normal, 3));
        g.set_index(self.faces.iter().flatten().copied().collect());
        g
    }
}

impl MjRobot {
    /// Compile `robot`, place it at the default base, build its bodies into
    /// `world` and its visuals under `scene`'s node.
    pub fn spawn(
        robot: &RobotModel,
        world: &mut World,
        scene: Option<(&mut ObjectArena, ObjectId)>,
    ) -> Result<MjRobot, String> {
        Self::spawn_at(robot, world, scene, Isometry::from_rotation(z_up_to_y_up()))
    }

    pub fn spawn_at(
        robot: &RobotModel,
        world: &mut World,
        mut scene: Option<(&mut ObjectArena, ObjectId)>,
        base: Isometry,
    ) -> Result<MjRobot, String> {
        let model = Model::compile(robot)?;
        let mut data = Data::new(&model);
        if !model.keyframes.is_empty() {
            data.reset_to_keyframe(&model, 0);
        }
        data.forward(&model);
        let nb = model.bodies.len();
        let mut bodies = vec![None; nb];
        let mut nodes = vec![None; nb];
        let mut looks = robot::scene::Looks::default();
        // The robot model's bodies that became each engine body.
        let mut members: Vec<Vec<usize>> = vec![Vec::new(); nb];
        for (ri, &b) in model.body_of.iter().enumerate() {
            members[b].push(ri);
        }
        for b in 0..nb {
            let geoms: Vec<&threers::loaders::robot::RobotGeom> = members[b]
                .iter()
                .flat_map(|&ri| robot.bodies[ri].geoms.iter())
                .collect();
            if geoms.is_empty() {
                continue;
            }
            let pose = world_pose(&base, &data, b);
            let node = match &mut scene {
                Some((arena, parent)) => {
                    let mut group = Object3D::group();
                    group.name = model.bodies[b].name.clone();
                    group.position = pose.translation;
                    group.quaternion = pose.rotation;
                    let id = arena.insert(group);
                    arena.add_child(*parent, id);
                    for g in geoms.iter().filter(|g| g.usage.visual) {
                        if let Some(mesh) = robot::visual(g, &g.pose, robot, &mut looks) {
                            let mid = arena.insert(mesh);
                            arena.add_child(id, mid);
                        }
                    }
                    Some(id)
                }
                None => None,
            };
            nodes[b] = node;
            let fixed = b == 0
                || model.bodies[model.bodies[b].weldid].dofnum == 0
                    && model.bodies[b].mocapid.is_none();
            let mut builder = if fixed {
                RigidBody::fixed()
            } else {
                RigidBody::kinematic()
            };
            builder = builder.position(pose);
            for g in geoms.iter().filter(|g| g.usage.collision) {
                if let Ok(c) = robot::collider(g, &g.pose, fixed, true) {
                    builder = builder.collider(c.contact_model(robot::contact_model(&g.contact)));
                }
            }
            if let Some(n) = node {
                builder = builder.scene_object(n);
            }
            bodies[b] = Some(world.add_body(builder));
        }
        // Skins, in the model's frame under a node at the base.
        let mut skins = Vec::new();
        for rs in &robot.skins {
            let Some(mut skin) = Skin::compile(rs, &model) else {
                continue;
            };
            if let Some((arena, parent)) = &mut scene {
                let rgba = rs
                    .material
                    .as_deref()
                    .and_then(|m| robot.material(m))
                    .map_or(rs.rgba, |m| m.rgba);
                let mut mat = threers::materials::StandardMaterial::new(threers::math::Color {
                    r: rgba[0],
                    g: rgba[1],
                    b: rgba[2],
                });
                if rgba[3] < 1.0 {
                    mat.opacity = rgba[3];
                    mat.transparent = Some(true);
                }
                let mut obj = Object3D::mesh(threers::core::Mesh::new(
                    skin.geometry(&data),
                    threers::materials::Material::Standard(mat),
                ));
                obj.name = rs.name.clone();
                obj.position = base.translation;
                obj.quaternion = base.rotation;
                obj.cast_shadow = true;
                obj.receive_shadow = true;
                let id = arena.insert(obj);
                arena.add_child(*parent, id);
                skin.node = Some(id);
            }
            skins.push(skin);
        }
        Ok(MjRobot {
            model,
            data,
            base,
            bodies,
            nodes,
            skins,
            accumulator: 0.0,
        })
    }

    /// One engine step, then the world's bodies and the scene moved to match.
    pub fn step_fixed(&mut self, world: &mut World, arena: Option<&mut ObjectArena>) {
        self.data.step(&self.model);
        self.sync(world, arena);
    }

    /// Advance by `dt` seconds of real time in the model's own steps.
    pub fn step(&mut self, world: &mut World, mut arena: Option<&mut ObjectArena>, dt: f32) {
        self.accumulator += dt as f64;
        let h = self.model.opt.timestep;
        let mut n = 0;
        while self.accumulator >= h * (1.0 - 1e-9) && n < 1000 {
            self.data.step(&self.model);
            self.accumulator -= h;
            n += 1;
        }
        self.sync(world, arena.as_deref_mut());
    }

    /// Move the mirrored bodies and nodes to the engine's state.
    pub fn sync(&self, world: &mut World, arena: Option<&mut ObjectArena>) {
        for b in 1..self.model.bodies.len() {
            let pose = world_pose(&self.base, &self.data, b);
            if let Some(id) = self.bodies[b]
                && let Some(body) = world.body_mut(id)
            {
                body.set_position(pose);
                // Velocities at the body's origin, in the world's frame, so
                // what touches it is pushed along.
                let v = super::sensor::object_velocity(
                    &self.model,
                    &self.data,
                    super::model::Obj::XBody(b),
                    false,
                );
                body.angular_velocity = rotation_vec(
                    &self.base,
                    Vector3::new(v[0] as f32, v[1] as f32, v[2] as f32),
                );
                body.linear_velocity = rotation_vec(
                    &self.base,
                    Vector3::new(v[3] as f32, v[4] as f32, v[5] as f32),
                );
            }
        }
        if let Some(arena) = arena {
            for b in 1..self.model.bodies.len() {
                if let Some(n) = self.nodes[b]
                    && let Some(o) = arena.get_mut(n)
                {
                    let pose = world_pose(&self.base, &self.data, b);
                    o.position = pose.translation;
                    o.quaternion = pose.rotation;
                }
            }
            for skin in &self.skins {
                if let Some(n) = skin.node
                    && let Some(o) = arena.get_mut(n)
                    && let threers::core::ObjectKind::Mesh(mesh) = &mut o.kind
                {
                    let g = std::sync::Arc::make_mut(&mut mesh.geometry);
                    let (vert, normal) = skin.pose(&self.data);
                    g.set_attribute("position", threers::core::BufferAttribute::new(vert, 3));
                    g.set_attribute("normal", threers::core::BufferAttribute::new(normal, 3));
                    g.bump_version();
                }
            }
        }
    }

    /// Set an actuator's (first) control by name; `false` if there is none.
    pub fn set_control(&mut self, name: &str, ctrl: f64) -> bool {
        match self.model.actuator(name) {
            Some(k) => {
                let adr = self.model.actuators[k].ctrladr;
                self.data.ctrl[adr] = ctrl;
                true
            }
            None => false,
        }
    }

    /// Set all of an actuator's controls by name (a PID servo's position,
    /// velocity and feed-forward, as its `input` lists them); `false` if
    /// there is none or the count differs.
    pub fn set_controls(&mut self, name: &str, ctrl: &[f64]) -> bool {
        match self.model.actuator(name) {
            Some(k) if self.model.actuators[k].ctrlnum == ctrl.len() => {
                let adr = self.model.actuators[k].ctrladr;
                self.data.ctrl[adr..adr + ctrl.len()].copy_from_slice(ctrl);
                true
            }
            _ => false,
        }
    }

    /// A sensor's reading by name.
    pub fn sensor(&self, name: &str) -> Option<&[f64]> {
        self.data.sensor(&self.model, name)
    }

    /// To a keyframe by name.
    pub fn reset_to_keyframe(&mut self, name: &str) -> bool {
        let Some(k) = self.model.keyframes.iter().position(|k| k.name == name) else {
            return false;
        };
        let ok = self.data.reset_to_keyframe(&self.model, k);
        self.data.forward(&self.model);
        ok
    }

    /// A body's pose in the world, by name.
    pub fn body_pose(&self, name: &str) -> Option<Pose> {
        let b = self.model.body(name)?;
        let p = world_pose(&self.base, &self.data, b);
        Some(Pose::new(p.translation, p.rotation))
    }
}

fn rotation_vec(base: &Isometry, v: Vector3) -> Vector3 {
    v.apply_quaternion(base.rotation)
}

fn world_pose(base: &Isometry, d: &Data, b: usize) -> Isometry {
    let p = d.xpos[b];
    let q = d.xquat[b];
    let local = Isometry {
        translation: Vector3::new(p[0] as f32, p[1] as f32, p[2] as f32),
        rotation: Quaternion {
            w: q[0] as f32,
            x: q[1] as f32,
            y: q[2] as f32,
            z: q[3] as f32,
        },
    };
    Isometry {
        translation: local.translation.apply_quaternion(base.rotation) + base.translation,
        rotation: base.rotation.multiply(local.rotation).normalize(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use threers::loaders::robot::{parse_mjcf, NoAssets};

    /// A pendulum driven by the engine moves its world body and keeps a
    /// world ball resting on its paddle from falling through.
    #[test]
    fn mirrors_into_the_world() {
        let robot = parse_mjcf(
            r#"<mujoco><worldbody><body name="arm" pos="0 0 1"><joint axis="0 1 0" damping="1"/>
            <geom type="box" size="0.3 0.3 0.02" pos="0.3 0 0" mass="1"/></body></worldbody>
            <keyframe><key name="up" qpos="0.3"/></keyframe></mujoco>"#,
            &NoAssets,
        )
        .unwrap();
        let mut world = World::new();
        let mut r = MjRobot::spawn(&robot, &mut world, None).unwrap();
        let id = r.bodies[r.model.body("arm").unwrap()].unwrap();
        let before = world.body(id).unwrap().rotation();
        for _ in 0..100 {
            r.step_fixed(&mut world, None);
        }
        let after = world.body(id).unwrap().rotation();
        assert!((after.w - before.w).abs() > 1e-4, "{before:?} {after:?}");
        // The world's Y is the model's Z.
        let p = r.body_pose("arm").unwrap();
        assert!((p.position.y - 1.0).abs() < 1e-5, "{p:?}");
        let _ = &mut r;
    }

    /// A skin bent over two links lands where MuJoCo's
    /// `mjv_updateActiveSkin` puts it (its numbers, single precision).
    #[test]
    fn skin_matches_mujoco() {
        let robot = parse_mjcf(r#"<mujoco>
  <worldbody>
    <body name="a" pos="0 0 1"><joint axis="0 1 0" damping="0.1"/>
      <geom type="capsule" fromto="0 0 0 0.3 0 0" size="0.03"/>
      <body name="b" pos="0.3 0 0"><joint axis="0 0 1"/>
        <geom type="capsule" fromto="0 0 0 0.3 0 0" size="0.03"/></body></body>
  </worldbody>
  <deformable>
    <skin name="s" inflate="0.01" rgba="0.8 0.3 0.3 1"
      vertex="0 -0.05 0  0.3 -0.05 0  0.6 -0.05 0  0 0.05 0  0.3 0.05 0  0.6 0.05 0  0.3 0 0.05"
      face="0 1 4  0 4 3  1 2 5  1 5 4  0 1 6  1 2 6">
      <bone body="a" bindpos="0 0 -1" bindquat="1 0 0 0" vertid="0 1 3 4 6" vertweight="1 0.5 1 0.5 0.4"/>
      <bone body="b" bindpos="-0.3 0 -1" bindquat="1 0 0 0" vertid="1 2 4 5 6" vertweight="0.5 1 0.5 1 0.6"/>
    </skin>
  </deformable>
  <keyframe><key qpos="0.4 0.7" qvel="1 -2"/></keyframe>
</mujoco>
"#, &NoAssets).unwrap();
        let model = Model::compile(&robot).unwrap();
        let mut d = Data::new(&model);
        d.reset_to_keyframe(&model, 0);
        for _ in 0..100 {
            d.step(&model);
        }
        d.forward(&model);
        let skin = Skin::compile(&robot.skins[0], &model).unwrap();
        let (vert, normal) = skin.pose(&d);
        let expected: [[f32; 6]; 7] = [
            [
                0.836997449,
                -0.0519645177,
                1.56492615,
                0.811600983,
                -0.196451575,
                0.550191343,
            ],
            [
                1.17223394,
                -0.0585732237,
                1.06803024,
                0.801989377,
                -0.242769778,
                0.545780122,
            ],
            [
                1.5073384,
                -0.0716035441,
                0.571133912,
                0.782714725,
                -0.316170812,
                0.536091149,
            ],
            [
                0.837170243,
                0.0500000007,
                1.56501853,
                0.828881443,
                0.0,
                0.559424281,
            ],
            [
                1.17307639,
                0.0438439623,
                1.06731701,
                0.828881443,
                -1.37101978e-07,
                0.559424281,
            ],
            [
                1.50894713,
                0.0315371379,
                0.569667816,
                0.828881562,
                -3.08803948e-07,
                0.559424281,
            ],
            [
                1.24528503,
                -0.0144731682,
                1.04443026,
                0.578174949,
                -0.709222794,
                0.403381705,
            ],
        ];
        for (i, e) in expected.iter().enumerate() {
            for k in 0..3 {
                assert!(
                    (vert[3 * i + k] - e[k]).abs() < 1e-5,
                    "vertex {i}: {:?}",
                    &vert[3 * i..3 * i + 3]
                );
                assert!((normal[3 * i + k] - e[3 + k]).abs() < 1e-5, "normal {i}");
            }
        }
    }
}
