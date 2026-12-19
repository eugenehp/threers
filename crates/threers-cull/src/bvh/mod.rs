//! A bounding volume hierarchy over the bounds of a scene's objects.
//!
//! The tree is binary and every leaf holds exactly one object, which is what
//! lets it change shape cheaply: an insert adds one leaf and one inner node,
//! a remove takes one of each away, and neither touches the rest. Three ways
//! of building it share the one structure:
//!
//! * [`SceneBvh::build`] sorts a whole scene top-down with the binned surface
//!   area heuristic (see `build.rs`) — the best tree, for a level load.
//! * [`SceneBvh::insert`] walks down from the root choosing, at each node,
//!   the side whose box grows least, and then rotates the ancestors where a
//!   swap of a child with a grandchild shrinks a box. This is the scheme of
//!   Box2D's dynamic tree.
//! * [`SceneBvh::refit_object`] leaves the shape alone and only regrows the
//!   boxes above an object that moved. It is the cheapest and it is exact —
//!   a query can never miss — but a tree refitted many times over objects
//!   that have wandered far queries slowly. [`SceneBvh::sah_cost`] measures
//!   that, and [`SceneBvh::rebuild`] or [`SceneBvh::reinsert`] repairs it.
//!
//! An inner node's box is always exactly the union of its children's, with
//! no padding. Queries rely on that: it is why a frustum query returns the
//! same set as testing every object by itself (see `query.rs`).

mod build;
mod inspect;
mod query;
mod update;

pub use query::Overlap;

use std::fmt;
use threers_math::Box3;

/// "No node": the parent of the root, the children of a leaf.
const NIL: u32 = u32::MAX;

/// An object in a [`SceneBvh`].
///
/// [`index`](Self::index) is small and dense — a removed object's index is
/// handed to the next insert — so it can address a side array of per-object
/// data. The generation beside it is what tells a stale id, kept after its
/// object was removed, from the newer object now using the index.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ObjectId {
    index: u32,
    generation: u32,
}

impl ObjectId {
    /// The object's slot: unique among live objects, reused after a remove.
    pub fn index(self) -> usize {
        self.index as usize
    }
}

/// Why a [`SceneBvh`] call was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BvhError {
    /// The bounds have a coordinate that is not finite, or a `min` above its
    /// `max` (an empty box). `index` is the position in the slice passed in,
    /// 0 for a single box.
    InvalidBounds { index: usize },
    /// The id's object has been removed, or the id came from another tree.
    StaleId,
    /// More objects than a 32-bit node index can address.
    Full,
    /// [`SceneBvh::validate`] found the tree inconsistent. This is a bug in
    /// this crate, never the caller's doing.
    Corrupt(Invariant),
}

/// What [`SceneBvh::validate`] found wrong.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Invariant {
    /// A child does not name its parent as its parent.
    ParentLink,
    /// An inner node's box is not the union of its children's boxes.
    InnerBounds,
    /// An inner node with fewer than two children, or a leaf with any.
    Shape,
    /// A leaf and its object's slot do not point at each other.
    LeafSlot,
    /// The leaves, the live nodes or the free lists do not add up.
    Count,
}

impl fmt::Display for BvhError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidBounds { index } => {
                write!(f, "bounds {index} are empty or not finite")
            }
            Self::StaleId => write!(f, "the object id is stale or from another tree"),
            Self::Full => write!(f, "the tree cannot hold more objects"),
            Self::Corrupt(what) => write!(f, "the tree is inconsistent: {what:?}"),
        }
    }
}

impl std::error::Error for BvhError {}

#[derive(Debug, Clone, Copy)]
struct Node {
    bounds: Box3,
    parent: u32,
    /// Both `NIL` in a leaf, both set in an inner node.
    left: u32,
    right: u32,
    /// The object's slot in a leaf, `NIL` in an inner node.
    object: u32,
}

impl Node {
    fn is_leaf(&self) -> bool {
        self.left == NIL
    }
}

#[derive(Debug, Clone, Copy)]
struct Slot {
    generation: u32,
    /// The object's leaf, `NIL` while the slot is free.
    leaf: u32,
}

/// A bounding volume hierarchy over object bounds. See the module's notes.
#[derive(Debug, Clone)]
pub struct SceneBvh {
    nodes: Vec<Node>,
    free_nodes: Vec<u32>,
    root: u32,
    slots: Vec<Slot>,
    free_slots: Vec<u32>,
    len: usize,
}

impl Default for SceneBvh {
    fn default() -> Self {
        Self::new()
    }
}

/// Half the surface area of a box: the measure the surface area heuristic
/// compares, since a random ray's chance of hitting a convex box is
/// proportional to its area.
fn half_area(b: &Box3) -> f32 {
    let (dx, dy, dz) = (b.max.x - b.min.x, b.max.y - b.min.y, b.max.z - b.min.z);
    dx * dy + dy * dz + dz * dx
}

fn check_bounds(b: &Box3, index: usize) -> Result<(), BvhError> {
    let finite = [b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z]
        .iter()
        .all(|v| v.is_finite());
    if finite && !b.is_empty() {
        Ok(())
    } else {
        Err(BvhError::InvalidBounds { index })
    }
}

impl SceneBvh {
    /// An empty tree.
    pub fn new() -> Self {
        Self {
            nodes: Vec::new(),
            free_nodes: Vec::new(),
            root: NIL,
            slots: Vec::new(),
            free_slots: Vec::new(),
            len: 0,
        }
    }

    /// The number of objects.
    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The box around every object, or `None` for an empty tree.
    pub fn bounds(&self) -> Option<Box3> {
        (self.root != NIL).then(|| self.nodes[self.root as usize].bounds)
    }

    /// An object's bounds as last given.
    pub fn object_bounds(&self, id: ObjectId) -> Result<Box3, BvhError> {
        Ok(self.nodes[self.leaf_of(id)? as usize].bounds)
    }

    /// Whether `id` names an object that is still in the tree.
    pub fn contains(&self, id: ObjectId) -> bool {
        self.leaf_of(id).is_ok()
    }

    /// Every object and its bounds, in slot order.
    pub fn iter(&self) -> impl Iterator<Item = (ObjectId, Box3)> + '_ {
        self.slots
            .iter()
            .enumerate()
            .filter(|(_, slot)| slot.leaf != NIL)
            .map(|(i, slot)| {
                let id = ObjectId {
                    index: i as u32,
                    generation: slot.generation,
                };
                (id, self.nodes[slot.leaf as usize].bounds)
            })
    }

    /// Adds an object. The tree stays valid for queries; the cost is one
    /// walk down and one walk back up.
    pub fn insert(&mut self, bounds: Box3) -> Result<ObjectId, BvhError> {
        check_bounds(&bounds, 0)?;
        // An object costs a leaf and an inner node, and NIL is reserved.
        if self.nodes.len() - self.free_nodes.len() >= NIL as usize - 2 {
            return Err(BvhError::Full);
        }
        let slot = match self.free_slots.pop() {
            Some(slot) => slot,
            None => {
                self.slots.push(Slot {
                    generation: 0,
                    leaf: NIL,
                });
                (self.slots.len() - 1) as u32
            }
        };
        let leaf = self.alloc(Node {
            bounds,
            parent: NIL,
            left: NIL,
            right: NIL,
            object: slot,
        });
        self.slots[slot as usize].leaf = leaf;
        self.attach(leaf);
        self.len += 1;
        Ok(ObjectId {
            index: slot,
            generation: self.slots[slot as usize].generation,
        })
    }

    /// Removes an object and returns its bounds. Its id, and any copy of it,
    /// is stale from here on.
    pub fn remove(&mut self, id: ObjectId) -> Result<Box3, BvhError> {
        let leaf = self.leaf_of(id)?;
        self.detach(leaf);
        let bounds = self.nodes[leaf as usize].bounds;
        self.free_nodes.push(leaf);
        let slot = &mut self.slots[id.index as usize];
        slot.leaf = NIL;
        slot.generation = slot.generation.wrapping_add(1);
        self.free_slots.push(id.index);
        self.len -= 1;
        Ok(bounds)
    }

    /// Gives a moved object its new bounds and regrows (or shrinks) the
    /// boxes above it, keeping the tree's shape. The walk stops at the first
    /// ancestor whose box does not change, so an object jittering inside its
    /// parent's box costs one step.
    pub fn refit_object(&mut self, id: ObjectId, bounds: Box3) -> Result<(), BvhError> {
        check_bounds(&bounds, 0)?;
        let leaf = self.leaf_of(id)?;
        self.nodes[leaf as usize].bounds = bounds;
        let mut at = self.nodes[leaf as usize].parent;
        while at != NIL {
            let node = self.nodes[at as usize];
            let union = self.child_union(&node);
            if union == node.bounds {
                break;
            }
            self.nodes[at as usize].bounds = union;
            at = node.parent;
        }
        Ok(())
    }

    /// New bounds for many objects at once, then a single bottom-up pass
    /// over the whole tree — cheaper than [`refit_object`](Self::refit_object)
    /// per object once a good share of the scene moves each frame.
    ///
    /// Every update is checked before any is applied, so an error leaves the
    /// tree as it was. When an id appears twice the later bounds win.
    pub fn refit_many(&mut self, updates: &[(ObjectId, Box3)]) -> Result<(), BvhError> {
        for (index, (id, bounds)) in updates.iter().enumerate() {
            check_bounds(bounds, index)?;
            self.leaf_of(*id)?;
        }
        for (id, bounds) in updates {
            let leaf = self.slots[id.index as usize].leaf;
            self.nodes[leaf as usize].bounds = *bounds;
        }
        self.refit_all();
        Ok(())
    }

    /// Takes a moved object out and inserts it again where it now belongs,
    /// under the same id. Costlier than a refit, but the tree's quality does
    /// not decay: the right call for an object that teleports.
    pub fn reinsert(&mut self, id: ObjectId, bounds: Box3) -> Result<(), BvhError> {
        check_bounds(&bounds, 0)?;
        let leaf = self.leaf_of(id)?;
        self.detach(leaf);
        self.nodes[leaf as usize].bounds = bounds;
        self.attach(leaf);
        Ok(())
    }

    fn leaf_of(&self, id: ObjectId) -> Result<u32, BvhError> {
        match self.slots.get(id.index as usize) {
            Some(slot) if slot.generation == id.generation && slot.leaf != NIL => Ok(slot.leaf),
            _ => Err(BvhError::StaleId),
        }
    }

    fn alloc(&mut self, node: Node) -> u32 {
        match self.free_nodes.pop() {
            Some(at) => {
                self.nodes[at as usize] = node;
                at
            }
            None => {
                self.nodes.push(node);
                (self.nodes.len() - 1) as u32
            }
        }
    }

    fn child_union(&self, node: &Node) -> Box3 {
        self.nodes[node.left as usize]
            .bounds
            .union(&self.nodes[node.right as usize].bounds)
    }

    fn replace_child(&mut self, parent: u32, old: u32, new: u32) {
        let node = &mut self.nodes[parent as usize];
        if node.left == old {
            node.left = new;
        } else {
            node.right = new;
        }
    }
}
