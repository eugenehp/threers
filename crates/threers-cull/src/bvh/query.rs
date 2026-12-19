//! Queries: which objects does a volume touch.
//!
//! All of them walk down from the root and skip a subtree as soon as its
//! box is outside the volume. That is only right if "the box is outside"
//! implies "every box inside it is outside" *in the arithmetic actually
//! used*, rounding included — otherwise a query through the tree and a test
//! of each object alone would disagree on some knife-edge box. For the
//! frustum it holds exactly: the test takes the box corner furthest along
//! each plane's normal and evaluates the plane there, a child's corner is
//! never further along than its parent's, and rounded multiplication and
//! addition are monotonic. So [`SceneBvh::query_frustum`] returns precisely
//! the objects [`Frustum::intersects_box`] accepts, never one more or less.

use super::{ObjectId, SceneBvh, NIL};
use threers_math::{Box3, Frustum, Plane, Vector3};

/// How a volume stands to a box, as told to [`SceneBvh::traverse`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Overlap {
    /// They share no point: skip everything in the box.
    Outside,
    /// They may overlap: look inside the box.
    Partial,
    /// The box is wholly within the volume: take everything in it without
    /// testing further.
    Inside,
}

/// The corner of `b` furthest along `normal`.
fn far_corner(b: &Box3, normal: Vector3) -> Vector3 {
    Vector3::new(
        if normal.x > 0.0 { b.max.x } else { b.min.x },
        if normal.y > 0.0 { b.max.y } else { b.min.y },
        if normal.z > 0.0 { b.max.z } else { b.min.z },
    )
}

/// The corner of `b` least far along `normal`.
fn near_corner(b: &Box3, normal: Vector3) -> Vector3 {
    Vector3::new(
        if normal.x > 0.0 { b.min.x } else { b.max.x },
        if normal.y > 0.0 { b.min.y } else { b.max.y },
        if normal.z > 0.0 { b.min.z } else { b.max.z },
    )
}

fn box_against_plane(b: &Box3, plane: &Plane) -> Overlap {
    // The same expression Frustum::intersects_box evaluates.
    if plane.distance_to_point(far_corner(b, plane.normal)) < 0.0 {
        Overlap::Outside
    } else if plane.distance_to_point(near_corner(b, plane.normal)) >= 0.0 {
        Overlap::Inside
    } else {
        Overlap::Partial
    }
}

impl SceneBvh {
    /// Appends to `out` every object whose bounds [`Frustum::intersects_box`]
    /// accepts — exactly that set, in no particular order. `out` is not
    /// cleared.
    ///
    /// Once a node's box is wholly on the inner side of a plane, so is
    /// everything below it, and the plane is not tested again on the way
    /// down; a node inside all six hands over its whole subtree untested.
    /// So the work is proportional to the objects near the frustum's surface
    /// plus those returned, not to the scene.
    pub fn query_frustum(&self, frustum: &Frustum, out: &mut Vec<ObjectId>) {
        if self.root == NIL {
            return;
        }
        // (node, the planes still to be tested below here as a bit set)
        let mut stack = vec![(self.root, 0b11_1111u8)];
        'nodes: while let Some((at, mut active)) = stack.pop() {
            let node = &self.nodes[at as usize];
            for (i, plane) in frustum.planes.iter().enumerate() {
                if active & (1 << i) == 0 {
                    continue;
                }
                match box_against_plane(&node.bounds, plane) {
                    Overlap::Outside => continue 'nodes,
                    Overlap::Inside => active &= !(1 << i),
                    Overlap::Partial => {}
                }
            }
            if node.is_leaf() {
                out.push(self.id_of(node.object));
            } else if active == 0 {
                self.collect(at, out);
            } else {
                stack.push((node.left, active));
                stack.push((node.right, active));
            }
        }
    }

    /// Appends to `out` every object whose bounds touch `volume`, by
    /// [`Box3::intersects_box`]: boxes that share only a face count.
    pub fn query_box(&self, volume: &Box3, out: &mut Vec<ObjectId>) {
        self.traverse(
            |b| {
                if !volume.intersects_box(b) {
                    Overlap::Outside
                } else if volume.contains_box(b) {
                    Overlap::Inside
                } else {
                    Overlap::Partial
                }
            },
            |id, _| out.push(id),
        );
    }

    /// The general query. `classify` is asked about boxes from the root
    /// down, and `visit` is called for every object whose own bounds it
    /// does not call [`Overlap::Outside`] and none of whose enclosing boxes
    /// it did.
    ///
    /// For the result to equal a test of each object alone, `classify` must
    /// be consistent the way the module notes describe: `Outside` for a box
    /// must mean `Outside` for every box within it, and `Inside` must mean
    /// not `Outside` for every box within it.
    pub fn traverse(
        &self,
        mut classify: impl FnMut(&Box3) -> Overlap,
        mut visit: impl FnMut(ObjectId, &Box3),
    ) {
        if self.root == NIL {
            return;
        }
        // (node, whether an enclosing box was wholly inside)
        let mut stack = vec![(self.root, false)];
        while let Some((at, mut inside)) = stack.pop() {
            let node = &self.nodes[at as usize];
            if !inside {
                match classify(&node.bounds) {
                    Overlap::Outside => continue,
                    Overlap::Inside => inside = true,
                    Overlap::Partial => {}
                }
            }
            if node.is_leaf() {
                visit(self.id_of(node.object), &node.bounds);
            } else {
                stack.push((node.left, inside));
                stack.push((node.right, inside));
            }
        }
    }

    fn id_of(&self, slot: u32) -> ObjectId {
        ObjectId {
            index: slot,
            generation: self.slots[slot as usize].generation,
        }
    }

    /// Every object under `from`.
    fn collect(&self, from: u32, out: &mut Vec<ObjectId>) {
        let mut stack = vec![from];
        while let Some(at) = stack.pop() {
            let node = &self.nodes[at as usize];
            if node.is_leaf() {
                out.push(self.id_of(node.object));
            } else {
                stack.push(node.left);
                stack.push(node.right);
            }
        }
    }
}
