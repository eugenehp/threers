//! Looking at a tree without changing it: how good it is, how deep, and
//! whether it is sound.

use super::{half_area, BvhError, Invariant, SceneBvh, NIL};

impl SceneBvh {
    /// The tree's expected query cost by the surface area heuristic: the sum
    /// of the inner nodes' areas over the root's area. It is the expected
    /// number of inner nodes a random ray through the root's box visits, so
    /// lower is better, and it is comparable between two trees over the same
    /// objects. 0 for fewer than two objects or a root without area.
    pub fn sah_cost(&self) -> f32 {
        if self.root == NIL {
            return 0.0;
        }
        let root_area = half_area(&self.nodes[self.root as usize].bounds);
        if root_area <= 0.0 || root_area.is_nan() {
            return 0.0;
        }
        let mut sum = 0.0f64;
        let mut stack = vec![self.root];
        while let Some(at) = stack.pop() {
            let node = &self.nodes[at as usize];
            if !node.is_leaf() {
                sum += half_area(&node.bounds) as f64;
                stack.push(node.left);
                stack.push(node.right);
            }
        }
        (sum / root_area as f64) as f32
    }

    /// The number of nodes on the longest path from the root to a leaf: 0
    /// for an empty tree, 1 for a single object.
    pub fn depth(&self) -> usize {
        let mut deepest = 0;
        let mut stack = Vec::new();
        if self.root != NIL {
            stack.push((self.root, 1usize));
        }
        while let Some((at, depth)) = stack.pop() {
            let node = &self.nodes[at as usize];
            deepest = deepest.max(depth);
            if !node.is_leaf() {
                stack.push((node.left, depth + 1));
                stack.push((node.right, depth + 1));
            }
        }
        deepest
    }

    /// Checks every structural invariant: parent links, that each inner box
    /// is exactly the union of its children's, that each object sits in
    /// exactly one leaf, and that nothing is leaked. For tests and debugging;
    /// it walks the whole tree.
    pub fn validate(&self) -> Result<(), BvhError> {
        let corrupt = |what| Err(BvhError::Corrupt(what));
        let mut leaves = 0usize;
        let mut visited = 0usize;
        let mut stack = Vec::new();
        if self.root != NIL {
            if self.nodes[self.root as usize].parent != NIL {
                return corrupt(Invariant::ParentLink);
            }
            stack.push(self.root);
        }
        while let Some(at) = stack.pop() {
            visited += 1;
            if visited > self.nodes.len() {
                return corrupt(Invariant::Count);
            }
            let node = &self.nodes[at as usize];
            if node.is_leaf() {
                if node.right != NIL {
                    return corrupt(Invariant::Shape);
                }
                match self.slots.get(node.object as usize) {
                    Some(slot) if slot.leaf == at => leaves += 1,
                    _ => return corrupt(Invariant::LeafSlot),
                }
                continue;
            }
            if node.right == NIL || node.object != NIL {
                return corrupt(Invariant::Shape);
            }
            for child in [node.left, node.right] {
                if self.nodes[child as usize].parent != at {
                    return corrupt(Invariant::ParentLink);
                }
                stack.push(child);
            }
            if self.child_union(node) != node.bounds {
                return corrupt(Invariant::InnerBounds);
            }
        }
        let live_slots = self.slots.iter().filter(|s| s.leaf != NIL).count();
        let expected_nodes = if leaves == 0 { 0 } else { 2 * leaves - 1 };
        if leaves != self.len
            || live_slots != self.len
            || visited != expected_nodes
            || self.nodes.len() - self.free_nodes.len() != expected_nodes
            || self.slots.len() - self.free_slots.len() != self.len
        {
            return corrupt(Invariant::Count);
        }
        Ok(())
    }
}
