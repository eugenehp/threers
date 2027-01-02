//! Bones that lag and swing: tails, ears, hair in locks, straps, a belly.
//!
//! A [`SpringBones`] holds chains of joints of a [`Scene`]. Whatever moves a
//! chain's first joint — a clip, a hand — the joints after it follow late,
//! swing past, and settle where the pose has them, pulled there by
//! `stiffness` and down by `gravity`, and kept out of [`Collider`]s. Bones
//! keep their lengths. Call [`SpringBones::step`] after the pose is set each
//! frame.
//!
//! ```
//! use threers::rigging::{SpringBones, SpringOptions};
//! use threers::{Object3D, Scene, Vector3};
//!
//! let mut scene = Scene::new();
//! let mut joint = |scene: &mut Scene, parent, y: f32| {
//!     let mut o = Object3D::group();
//!     o.position = Vector3::new(0.0, y, 0.0);
//!     scene.add_to(parent, o)
//! };
//! let root = scene.root;
//! let base = joint(&mut scene, root, 1.0);
//! let mid = joint(&mut scene, base, -0.3);
//! let tip = joint(&mut scene, mid, -0.3);
//!
//! let mut tail = SpringBones::new();
//! tail.add_chain(&mut scene, &[base, mid, tip], SpringOptions::default())?;
//! scene.get_mut(base).unwrap().position.x = 0.5; // the body moves
//! tail.step(&mut scene, 1.0 / 60.0);
//! # Ok::<(), threers::rigging::RigError>(())
//! ```

use super::constraints::{place, set_turn, turn};
use super::{fail, RigError};
use crate::core::ObjectId;
use crate::math::{Quaternion, Vector3};
use crate::scene::Scene;

/// How a chain moves.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpringOptions {
    /// The pull back to the pose, per second squared for each unit away.
    pub stiffness: f32,
    /// How fast swinging dies away, per second.
    pub damping: f32,
    /// What pulls on every joint, in the world: units per second squared.
    pub gravity: Vector3,
    /// How thick the chain is to colliders.
    pub radius: f32,
}

impl Default for SpringOptions {
    fn default() -> Self {
        SpringOptions {
            stiffness: 120.0,
            damping: 6.0,
            gravity: Vector3::new(0.0, -9.81, 0.0),
            radius: 0.0,
        }
    }
}

/// A ball, or a capsule when it has a `tail`, that chains are kept out of.
/// It moves with `object`; `offset` and `tail` are in that object's space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Collider {
    pub object: ObjectId,
    pub offset: Vector3,
    pub tail: Option<Vector3>,
    pub radius: f32,
}

#[derive(Debug, Clone)]
pub(super) struct Link {
    pub(super) joint: ObjectId,
    pub(super) child: ObjectId,
    /// The joint's turn under its parent, and where its child is in the
    /// joint's own space, both as posed when the chain was added.
    rest: Quaternion,
    child_at: Vector3,
    /// Where the child's end is and was, in the world.
    now: Vector3,
    was: Vector3,
}

#[derive(Debug, Clone)]
pub(super) struct Chain {
    pub(super) links: Vec<Link>,
    pub(super) options: SpringOptions,
}

/// Chains of joints that swing, and what they bump into.
#[derive(Debug, Clone, Default)]
pub struct SpringBones {
    pub(super) chains: Vec<Chain>,
    pub(super) colliders: Vec<Collider>,
}

/// The longest step taken at once, in seconds.
const STEP: f32 = 1.0 / 120.0;

impl SpringBones {
    pub fn new() -> SpringBones {
        SpringBones::default()
    }

    /// Adds a chain: `joints` from the one that is held to the tip, each the
    /// child of the one before. The pose they have now is the one they
    /// settle to. Returns the chain's number.
    pub fn add_chain(
        &mut self,
        scene: &mut Scene,
        joints: &[ObjectId],
        options: SpringOptions,
    ) -> Result<usize, RigError> {
        if joints.len() < 2 {
            return fail("a chain needs two joints");
        }
        scene.update_world();
        let mut links = Vec::new();
        for pair in joints.windows(2) {
            let (Some(joint), Some(child)) = (scene.get(pair[0]), scene.get(pair[1])) else {
                return fail("a joint of the chain is not in the scene");
            };
            if child.parent != Some(pair[0]) {
                return fail("each joint of a chain must be the child of the one before");
            }
            let end = place(scene, pair[1]);
            links.push(Link {
                joint: pair[0],
                child: pair[1],
                rest: joint.quaternion,
                child_at: child.position,
                now: end,
                was: end,
            });
        }
        self.chains.push(Chain { links, options });
        Ok(self.chains.len() - 1)
    }

    pub fn add_collider(&mut self, collider: Collider) {
        self.colliders.push(collider);
    }

    /// A chain's options, to change.
    pub fn options_mut(&mut self, chain: usize) -> Option<&mut SpringOptions> {
        self.chains.get_mut(chain).map(|c| &mut c.options)
    }

    /// Puts every chain back in its pose, at rest: after a cut, or a jump
    /// from one place to another that should not whip the chains.
    pub fn reset(&mut self, scene: &mut Scene) {
        for chain in &mut self.chains {
            for link in &chain.links {
                if let Some(o) = scene.get_mut(link.joint) {
                    o.quaternion = link.rest;
                }
            }
        }
        scene.update_world();
        for link in self.chains.iter_mut().flat_map(|c| &mut c.links) {
            link.now = place(scene, link.child);
            link.was = link.now;
        }
    }

    /// Moves every chain on by `dt` seconds, and turns its joints to match.
    /// Joints that are gone from the scene stop their chain.
    pub fn step(&mut self, scene: &mut Scene, dt: f32) {
        scene.update_world();
        if !(dt > 0.0 && dt.is_finite()) {
            return;
        }
        let balls: Vec<(Vector3, Vector3, f32)> = (self.colliders.iter())
            .filter_map(|c| {
                let m = scene.get(c.object)?.matrix_world;
                let a = c.offset.apply_matrix4(&m);
                let b = c.tail.map_or(a, |t| t.apply_matrix4(&m));
                Some((a, b, c.radius))
            })
            .collect();
        let steps = (dt / STEP).ceil().clamp(1.0, 64.0) as usize;
        let h = dt / steps as f32;
        for chain in &mut self.chains {
            let o = chain.options;
            let keep = (-o.damping.max(0.0) * h).exp();
            for link in &mut chain.links {
                let (Some(joint), Some(_)) = (scene.get(link.joint), scene.get(link.child)) else {
                    break;
                };
                let over = joint
                    .parent
                    .map_or(Quaternion::identity(), |p| turn(scene, p));
                let scale = joint.matrix_world.decompose().2;
                let pivot = place(scene, link.joint);
                // Where the pose has the child, from the joint as it is now.
                let posed = (over * link.rest).normalize();
                let arm = Vector3::new(
                    link.child_at.x * scale.x,
                    link.child_at.y * scale.y,
                    link.child_at.z * scale.z,
                );
                let length = arm.length();
                if length.is_nan() || length <= 0.0 {
                    continue;
                }
                let home = pivot + posed * arm;
                for _ in 0..steps {
                    let pull = (home - link.now) * o.stiffness.max(0.0) + o.gravity;
                    let next = link.now + (link.now - link.was) * keep + pull * (h * h);
                    link.was = link.now;
                    link.now = hold(pivot, next, length);
                    // Out of a collider and back to the bone's length, a few
                    // times: each undoes a little of the other.
                    for _ in 0..4 {
                        let before = link.now;
                        for &(a, b, r) in &balls {
                            let out = push_out(link.now, a, b, r + o.radius);
                            if out != link.now {
                                link.now = hold(pivot, out, length);
                            }
                        }
                        if link.now == before {
                            break;
                        }
                    }
                }
                if !link.now.length_sq().is_finite() {
                    (link.now, link.was) = (home, home);
                }
                let swing = Quaternion::from_unit_vectors(
                    (home - pivot).normalize(),
                    (link.now - pivot).normalize(),
                );
                set_turn(scene, link.joint, swing * posed);
            }
        }
        scene.update_world();
    }
}

/// `p` brought to `length` from `pivot`.
fn hold(pivot: Vector3, p: Vector3, length: f32) -> Vector3 {
    let off = p - pivot;
    let far = off.length();
    if far > 1e-12 {
        pivot + off * (length / far)
    } else {
        p
    }
}

/// `p` moved out of a capsule from `a` to `b`, if it is inside.
fn push_out(p: Vector3, a: Vector3, b: Vector3, radius: f32) -> Vector3 {
    let ab = b - a;
    let t = if ab.length_sq() > 0.0 {
        ((p - a).dot(ab) / ab.length_sq()).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let nearest = a + ab * t;
    let off = p - nearest;
    let far = off.length();
    if far >= radius || far <= 1e-12 {
        return p;
    }
    nearest + off * (radius / far)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::Object3D;

    fn joint(scene: &mut Scene, parent: Option<ObjectId>, p: [f32; 3]) -> ObjectId {
        let mut o = Object3D::group();
        o.position = Vector3::new(p[0], p[1], p[2]);
        match parent {
            Some(parent) => scene.add_to(parent, o),
            None => scene.add(o),
        }
    }

    fn run(bones: &mut SpringBones, scene: &mut Scene, seconds: f32) {
        for _ in 0..(seconds * 60.0) as usize {
            bones.step(scene, 1.0 / 60.0);
        }
    }

    /// One bone held level against gravity by its spring hangs at the angle
    /// where the two balance: `tan θ = g / (k L)`.
    #[test]
    fn a_bone_hangs_where_spring_and_gravity_balance() {
        for (k, l, g) in [
            (40.0f32, 0.5f32, 9.81f32),
            (15.0, 1.2, 4.0),
            (200.0, 0.25, 9.81),
        ] {
            let mut scene = Scene::new();
            let base = joint(&mut scene, None, [1.0, 2.0, 3.0]);
            let tip = joint(&mut scene, Some(base), [l, 0.0, 0.0]);
            let mut bones = SpringBones::new();
            let options = SpringOptions {
                stiffness: k,
                damping: 8.0,
                gravity: Vector3::new(0.0, -g, 0.0),
                radius: 0.0,
            };
            bones.add_chain(&mut scene, &[base, tip], options).unwrap();
            run(&mut bones, &mut scene, 6.0);
            let off = place(&scene, tip) - place(&scene, base);
            assert!((off.length() - l).abs() < 1e-4);
            let angle = (-off.y).atan2(off.x);
            assert!((angle - (g / (k * l)).atan()).abs() < 2e-3, "{angle}");
            assert!(off.z.abs() < 1e-4);
        }
    }

    #[test]
    fn a_chain_at_rest_stays_in_its_pose_and_follows_when_carried() {
        let mut scene = Scene::new();
        let base = joint(&mut scene, None, [0.0, 1.0, 0.0]);
        scene.get_mut(base).unwrap().quaternion = Quaternion::from_euler_xyz(0.2, 0.5, -0.4);
        let a = joint(&mut scene, Some(base), [0.0, -0.4, 0.1]);
        let b = joint(&mut scene, Some(a), [0.1, -0.3, 0.0]);
        let c = joint(&mut scene, Some(b), [0.0, -0.3, 0.0]);
        scene.update_world();
        let before = [a, b, c].map(|j| place(&scene, j));
        let mut bones = SpringBones::new();
        let options = SpringOptions {
            gravity: Vector3::ZERO,
            ..SpringOptions::default()
        };
        bones
            .add_chain(&mut scene, &[base, a, b, c], options)
            .unwrap();
        run(&mut bones, &mut scene, 1.0);
        for (j, was) in [a, b, c].into_iter().zip(before) {
            assert!((place(&scene, j) - was).length() < 1e-5);
        }
        // Carried off at once, the tip is left behind, then comes after.
        let shift = Vector3::new(2.0, 0.0, 0.0);
        scene.get_mut(base).unwrap().position = Vector3::new(2.0, 1.0, 0.0);
        bones.step(&mut scene, 1.0 / 60.0);
        let lag = (place(&scene, c) - (before[2] + shift)).length();
        assert!(lag > 0.2, "{lag}");
        let lengths = |scene: &Scene| {
            [(base, a), (a, b), (b, c)].map(|(p, q)| (place(scene, q) - place(scene, p)).length())
        };
        let kept = lengths(&scene);
        assert!((kept[0] - 0.41231).abs() < 1e-4 && (kept[2] - 0.3).abs() < 1e-4);
        run(&mut bones, &mut scene, 10.0);
        for (j, was) in [a, b, c].into_iter().zip(before) {
            assert!((place(&scene, j) - (was + shift)).length() < 1e-3);
        }
        // Put back by hand, nothing is left swinging.
        scene.get_mut(base).unwrap().position = Vector3::new(-5.0, 1.0, 0.0);
        bones.reset(&mut scene);
        bones.step(&mut scene, 1.0 / 60.0);
        let back = before[2] + Vector3::new(-5.0, 0.0, 0.0);
        assert!((place(&scene, c) - back).length() < 1e-5);
    }

    #[test]
    fn a_chain_stays_out_of_a_ball() {
        let mut scene = Scene::new();
        let base = joint(&mut scene, None, [0.0, 1.0, 0.0]);
        let mid = joint(&mut scene, Some(base), [0.0, -0.5, 0.0]);
        let tip = joint(&mut scene, Some(mid), [0.0, -0.5, 0.0]);
        let ball = joint(&mut scene, None, [0.25, 0.1, 0.0]);
        let mut bones = SpringBones::new();
        let options = SpringOptions {
            stiffness: 30.0,
            radius: 0.05,
            ..SpringOptions::default()
        };
        bones
            .add_chain(&mut scene, &[base, mid, tip], options)
            .unwrap();
        bones.add_collider(Collider {
            object: ball,
            offset: Vector3::ZERO,
            tail: Some(Vector3::new(0.0, 0.0, 0.4)),
            radius: 0.35,
        });
        let mut least = f32::INFINITY;
        for _ in 0..240 {
            bones.step(&mut scene, 1.0 / 60.0);
            let p = place(&scene, tip);
            let on = Vector3::new(0.25, 0.1, p.z.clamp(0.0, 0.4));
            least = least.min((p - on).length());
        }
        // The tip started 0.27 from the ball's middle, inside it.
        assert!(least > 0.4 - 4e-3, "{least}");
        assert!(place(&scene, tip).x < 0.0);
    }

    #[test]
    fn chains_that_are_no_chains_are_refused() {
        let mut scene = Scene::new();
        let a = joint(&mut scene, None, [0.0; 3]);
        let b = joint(&mut scene, None, [1.0, 0.0, 0.0]);
        let mut bones = SpringBones::new();
        let o = SpringOptions::default();
        assert!(bones.add_chain(&mut scene, &[a], o).is_err());
        assert!(bones.add_chain(&mut scene, &[a, b], o).is_err());
        bones.step(&mut scene, 0.1);
    }
}
