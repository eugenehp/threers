//! Skeletons for meshes that have none, and motion carried from one skeleton
//! to another.
//!
//! [`Rig::fit`] finds the head, arms and legs of a figure, and its fingers if
//! asked, and puts a skeleton in it. [`Rig::weigh`] works out how much each vertex follows each
//! joint, for that skeleton or one of your own, and [`Rig::add_to`] puts the
//! result in a scene, ready to pose. [`Bones`] and [`retarget()`] play a clip
//! made for one figure on another with other proportions, names and rest pose.
//!
//! ```
//! use threers::rigging::{Joint, Rig};
//! use threers::{CylinderGeometry, Scene, StandardMaterial, Vector3};
//!
//! // An arm along y, with an elbow in the middle.
//! let skin = CylinderGeometry::new(0.2, 0.2, 4.0, 16, 32, false, 0.0, std::f32::consts::TAU);
//! let rig = Rig::new(vec![
//!     Joint::new("upper", None, [0.0, -1.9, 0.0]),
//!     Joint::new("lower", Some(0), [0.0, 0.0, 0.0]),
//!     Joint::new("hand", Some(1), [0.0, 1.9, 0.0]),
//! ])?;
//! let mut scene = Scene::new();
//! let root = scene.root;
//! let arm = rig.add_to(&mut scene, root, &skin, StandardMaterial::default().into())?;
//! scene.get_mut(arm.joints[1]).unwrap().rotate_z(1.0);
//! scene.update_world();
//! # let _ = Vector3::ZERO;
//! # Ok::<(), threers::rigging::RigError>(())
//! ```

mod bake_clip;
mod constraints;
mod contacts;
mod delta_mush;
mod fit;
mod foot_lock;
mod full_body;
mod markers;
mod pose_driver;
mod quadruped;
mod retarget;
mod save;
mod shapes;
mod skinning;
mod springs;
mod walk;
mod weights;

pub use bake_clip::bake_clip;
pub use constraints::{Constraint, Constraints, Space, Up};
pub use contacts::{contacts, plant, world_path, ContactOptions};
pub use delta_mush::DeltaMush;
pub use fit::FitOptions;
pub use foot_lock::{lock_feet, FootLock, Leg};
pub use full_body::{FullBodyIk, Goal};
pub use markers::{solve_markers, Segment};
pub use pose_driver::{Kernel, PoseDriver};
pub use quadruped::QuadrupedOptions;
pub use retarget::{match_names, retarget, Bones, RetargetOptions};
pub use save::RigFile;
pub(crate) use save::{driver_from_json, driver_to_json};
pub use shapes::{Axis, Shape, ShapeRig};
pub use skinning::{dual_quaternion_skin, posed_dual_quaternion};
pub use springs::{Collider, SpringBones, SpringOptions};
pub use walk::{walk_clip, walk_pose, Gait, WalkLeg, WalkOptions, WalkPose};

use crate::core::{BufferAttribute, BufferGeometry, Object3D, ObjectId, Skeleton, SkinnedMesh};
use crate::materials::Material;
use crate::math::{Matrix4, Vector3};
use crate::scene::Scene;
use crate::utils::weld::weld;

pub(crate) type V3 = [f64; 3];

/// Why a mesh could not be rigged or a motion not carried over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RigError(pub String);

impl std::fmt::Display for RigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for RigError {}

fn fail<T>(m: impl Into<String>) -> Result<T, RigError> {
    Err(RigError(m.into()))
}

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn scale(a: V3, s: f64) -> V3 {
    a.map(|c| c * s)
}
fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn norm(a: V3) -> f64 {
    dot(a, a).sqrt()
}
fn lerp(a: V3, b: V3, t: f64) -> V3 {
    add(a, scale(sub(b, a), t))
}
fn unit(a: V3) -> V3 {
    scale(a, 1.0 / norm(a).max(1e-300))
}

/// A mesh's places and triangles, those in one place made one.
struct Skin {
    points: Vec<V3>,
    triangles: Vec<[usize; 3]>,
    /// Which point each vertex is.
    of: Vec<usize>,
}

impl Skin {
    fn new(geometry: &BufferGeometry) -> Result<Skin, RigError> {
        let Some(all) = geometry.positions() else {
            return fail("the mesh has no positions");
        };
        let all: Vec<[f32; 3]> = all.map(|p| p.to_array()).collect();
        if all.iter().flatten().any(|c| !c.is_finite()) {
            return fail("the mesh has a place that is no number");
        }
        let (of, first) = weld(&all);
        let of: Vec<usize> = of.into_iter().map(|i| i as usize).collect();
        let points: Vec<V3> = (first.iter())
            .map(|&i| all[i as usize].map(f64::from))
            .collect();
        let triangles: Vec<[usize; 3]> = (0..geometry.triangle_count())
            .map(|t| geometry.triangle(t).map(|i| of[i as usize]))
            .filter(|t| t[0] != t[1] && t[1] != t[2] && t[2] != t[0])
            .collect();
        if triangles.is_empty() {
            return fail("the mesh has no triangles");
        }
        Ok(Skin {
            points,
            triangles,
            of,
        })
    }

    fn corners(&self) -> Vec<[V3; 3]> {
        let at = |t: &[usize; 3]| t.map(|i| self.points[i]);
        self.triangles.iter().map(at).collect()
    }
}

/// A joint of a [`Rig`], in the mesh's own space.
#[derive(Debug, Clone, PartialEq)]
pub struct Joint {
    pub name: String,
    /// Its parent's number, lower than its own.
    pub parent: Option<usize>,
    pub at: V3,
    /// Where the bone from a joint without children ends, if anywhere: a toe,
    /// the top of a head.
    pub end: Option<V3>,
}

impl Joint {
    pub fn new(name: impl Into<String>, parent: Option<usize>, at: V3) -> Joint {
        Joint {
            name: name.into(),
            parent,
            at,
            end: None,
        }
    }

    pub fn end(mut self, end: V3) -> Joint {
        self.end = Some(end);
        self
    }
}

/// A skeleton in the pose its mesh was made in.
#[derive(Debug, Clone, PartialEq)]
pub struct Rig {
    joints: Vec<Joint>,
}

/// What [`Rig::add_to`] put in a scene.
#[derive(Debug, Clone)]
pub struct Rigged {
    pub mesh: ObjectId,
    /// In the order of the rig's joints.
    pub joints: Vec<ObjectId>,
}

impl Rig {
    /// From its joints, each after its parent.
    pub fn new(joints: Vec<Joint>) -> Result<Rig, RigError> {
        if joints.is_empty() {
            return fail("a skeleton needs a joint");
        }
        if joints.len() > crate::core::MAX_BONES {
            return fail(format!(
                "{} joints are more than the {} drawn",
                joints.len(),
                crate::core::MAX_BONES
            ));
        }
        for (i, j) in joints.iter().enumerate() {
            if j.parent.is_some_and(|p| p >= i) {
                return fail(format!("joint {:?} comes before its parent", j.name));
            }
        }
        Ok(Rig { joints })
    }

    pub fn joints(&self) -> &[Joint] {
        &self.joints
    }

    /// The number of a joint by its name.
    pub fn joint(&self, name: &str) -> Option<usize> {
        self.joints.iter().position(|j| j.name == name)
    }

    /// Each bone: the joint that turns it, and its two ends.
    pub fn bones(&self) -> Vec<(usize, V3, V3)> {
        let mut out: Vec<(usize, V3, V3)> = (self.joints.iter())
            .filter_map(|j| j.parent.map(|p| (p, self.joints[p].at, j.at)))
            .collect();
        for (i, j) in self.joints.iter().enumerate() {
            if let Some(end) = j.end {
                out.push((i, j.at, end));
            } else if !self.joints.iter().any(|c| c.parent == Some(i)) {
                out.push((i, j.at, j.at));
            }
        }
        out
    }

    /// The geometry with `joint` and `weight` attributes: how much each vertex
    /// follows its four strongest joints.
    ///
    /// Warmth spreads from each bone over the skin it can see, and a vertex
    /// follows the bones that warm it. So an arm does not take the side of a
    /// body that it only hangs beside.
    pub fn weigh(&self, geometry: &BufferGeometry) -> Result<BufferGeometry, RigError> {
        let skin = Skin::new(geometry)?;
        let weights = weights::heat(&skin, &self.bones(), self.joints.len());
        let mut joint = Vec::with_capacity(skin.of.len() * 4);
        let mut weight = Vec::with_capacity(skin.of.len() * 4);
        for &p in &skin.of {
            let four = strongest(&weights[p]);
            joint.extend(four.map(|f| f.0 as f32));
            weight.extend(four.map(|f| f.1));
        }
        let mut out = geometry.clone();
        out.set_attribute("joint", BufferAttribute::new(joint, 4));
        out.set_attribute("weight", BufferAttribute::new(weight, 4));
        Ok(out)
    }

    /// Weighs a mesh, and adds it and the joints under `parent`. Each joint is
    /// an object with its name, unturned in the rest pose.
    pub fn add_to(
        &self,
        scene: &mut Scene,
        parent: ObjectId,
        geometry: &BufferGeometry,
        material: Material,
    ) -> Result<Rigged, RigError> {
        let geometry = self.weigh(geometry)?;
        if scene.get(parent).is_none() {
            return fail("the parent is not in the scene");
        }
        let mut joints: Vec<ObjectId> = Vec::new();
        let mut bones = Vec::new();
        for j in &self.joints {
            let from = j.parent.map_or([0.0; 3], |p| self.joints[p].at);
            let mut o = Object3D::group();
            o.name = j.name.clone();
            o.position = vector(sub(j.at, from));
            let node = scene.add_to(j.parent.map_or(parent, |p| joints[p]), o);
            joints.push(node);
            bones.push(crate::core::Bone {
                node,
                inverse_bind: Matrix4::translation(vector(scale(j.at, -1.0))),
            });
        }
        let mesh = SkinnedMesh::new(geometry, material, Skeleton::new(bones));
        let mesh = scene.add_to(parent, Object3D::skinned_mesh(mesh));
        scene.update_world();
        Ok(Rigged { mesh, joints })
    }
}

fn vector(p: V3) -> Vector3 {
    let [x, y, z] = p.map(|c| c as f32);
    Vector3::new(x, y, z)
}

/// The four largest shares, as shares of their sum.
pub(crate) fn strongest(all: &[(u32, f32)]) -> [(u32, f32); 4] {
    let mut all: Vec<(u32, f32)> = all.iter().copied().filter(|w| w.1 > 0.0).collect();
    all.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    all.resize(4, (0, 0.0));
    let sum: f32 = all.iter().map(|w| w.1).sum();
    let mut out = [(0, 0.0); 4];
    for (o, w) in out.iter_mut().zip(all) {
        *o = (w.0, if sum > 0.0 { w.1 / sum } else { 0.0 });
    }
    if sum <= 0.0 {
        out[0].1 = 1.0;
    }
    out
}

#[cfg(test)]
mod tests;
