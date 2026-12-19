//! The moves that change a tree's shape one leaf at a time: hanging a leaf,
//! unhooking one, and the rotations and refits that follow.

use super::{half_area, Node, SceneBvh, NIL};
use threers_math::Box3;

impl SceneBvh {
    /// Hangs a detached leaf in the tree.
    pub(super) fn attach(&mut self, leaf: u32) {
        if self.root == NIL {
            self.root = leaf;
            self.nodes[leaf as usize].parent = NIL;
            return;
        }
        let bounds = self.nodes[leaf as usize].bounds;
        let sibling = self.best_sibling(&bounds, leaf);
        let old_parent = self.nodes[sibling as usize].parent;
        let parent = self.alloc(Node {
            bounds: bounds.union(&self.nodes[sibling as usize].bounds),
            parent: old_parent,
            left: sibling,
            right: leaf,
            object: NIL,
        });
        self.nodes[sibling as usize].parent = parent;
        self.nodes[leaf as usize].parent = parent;
        if old_parent == NIL {
            self.root = parent;
        } else {
            self.replace_child(old_parent, sibling, parent);
        }
        self.refit_and_rotate_upward(old_parent);
    }

    /// Unhooks a leaf; its sibling takes their parent's place. The leaf's
    /// node is kept, the parent's is freed.
    pub(super) fn detach(&mut self, leaf: u32) {
        let parent = self.nodes[leaf as usize].parent;
        if parent == NIL {
            self.root = NIL;
            return;
        }
        let p = self.nodes[parent as usize];
        let sibling = if p.left == leaf { p.right } else { p.left };
        self.nodes[sibling as usize].parent = p.parent;
        if p.parent == NIL {
            self.root = sibling;
        } else {
            self.replace_child(p.parent, parent, sibling);
        }
        self.free_nodes.push(parent);
        self.nodes[leaf as usize].parent = NIL;
        self.refit_and_rotate_upward(p.parent);
    }

    /// The node a new leaf with these bounds should become the sibling of.
    ///
    /// Pairing with a node costs the area of the new parent's box plus what
    /// every ancestor's box has to grow by. Finding the true minimum means a
    /// search over the tree; this walks down greedily instead, at each inner
    /// node comparing "pair with this node" against a lower bound on the
    /// cost of going into either child, and stops where pairing is cheapest.
    ///
    /// When the two children cost the same — as they do all the way down
    /// when many objects have the very same bounds — the side is taken from
    /// the bits of a number hashed from `seed`. Always preferring one side
    /// would hang such objects in a chain as long as their count; a coin
    /// keeps them about as deep as its logarithm.
    fn best_sibling(&self, bounds: &Box3, seed: u32) -> u32 {
        let mut coin = seed.wrapping_mul(0x9E37_79B9) | 1;
        let mut at = self.root;
        loop {
            let node = &self.nodes[at as usize];
            if node.is_leaf() {
                return at;
            }
            let area = half_area(&node.bounds);
            let combined = half_area(&node.bounds.union(bounds));
            // Pairing here makes a new parent with the combined box.
            let pair_here = 2.0 * combined;
            // Going deeper grows this node's box to the combined one.
            let inherited = 2.0 * (combined - area);
            let descend = |child: u32| {
                let c = &self.nodes[child as usize];
                let grown = half_area(&c.bounds.union(bounds));
                if c.is_leaf() {
                    grown + inherited
                } else {
                    grown - half_area(&c.bounds) + inherited
                }
            };
            let (left, right) = (descend(node.left), descend(node.right));
            if pair_here < left && pair_here < right {
                return at;
            }
            at = if left < right {
                node.left
            } else if right < left {
                node.right
            } else {
                // xorshift32: a fresh bit for each level.
                coin ^= coin << 13;
                coin ^= coin >> 17;
                coin ^= coin << 5;
                if coin & 1 == 0 {
                    node.left
                } else {
                    node.right
                }
            };
        }
    }

    /// From `at` to the root: recompute each box from its children, then try
    /// a rotation there.
    fn refit_and_rotate_upward(&mut self, mut at: u32) {
        while at != NIL {
            let node = self.nodes[at as usize];
            self.nodes[at as usize].bounds = self.child_union(&node);
            self.rotate(at);
            at = node.parent;
        }
    }

    /// Swaps one child of `at` with one of the other child's children when
    /// that shrinks the other child's box — the tree rotation of Kensler
    /// (2008). The leaves under `at` stay the same, so its own box does not
    /// change; only the box of the child that was split up does.
    fn rotate(&mut self, at: u32) {
        let (left, right) = {
            let node = &self.nodes[at as usize];
            (node.left, node.right)
        };
        // (child moved down, grandchild moved up, child whose box changes,
        // the changed box)
        let mut best: Option<(u32, u32, u32, Box3)> = None;
        let mut best_gain = 0.0f32;
        for (whole, split) in [(left, right), (right, left)] {
            let s = self.nodes[split as usize];
            if s.is_leaf() {
                continue;
            }
            let whole_bounds = self.nodes[whole as usize].bounds;
            let old = half_area(&s.bounds);
            for (up, stay) in [(s.left, s.right), (s.right, s.left)] {
                let merged = whole_bounds.union(&self.nodes[stay as usize].bounds);
                let gain = old - half_area(&merged);
                if gain > best_gain {
                    best_gain = gain;
                    best = Some((whole, up, split, merged));
                }
            }
        }
        if let Some((whole, up, split, merged)) = best {
            self.replace_child(at, whole, up);
            self.nodes[up as usize].parent = at;
            self.replace_child(split, up, whole);
            self.nodes[whole as usize].parent = split;
            self.nodes[split as usize].bounds = merged;
        }
    }

    /// Recomputes every inner box from the leaves up.
    pub(super) fn refit_all(&mut self) {
        if self.root == NIL {
            return;
        }
        // Parents before children going down, so children before parents
        // coming back.
        let mut order = Vec::with_capacity(self.len.saturating_sub(1));
        let mut stack = vec![self.root];
        while let Some(at) = stack.pop() {
            let node = &self.nodes[at as usize];
            if !node.is_leaf() {
                order.push(at);
                stack.push(node.left);
                stack.push(node.right);
            }
        }
        for &at in order.iter().rev() {
            let node = self.nodes[at as usize];
            self.nodes[at as usize].bounds = self.child_union(&node);
        }
    }
}
