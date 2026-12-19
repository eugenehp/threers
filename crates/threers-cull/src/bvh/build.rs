//! Building a whole tree at once, top-down, by the binned surface area
//! heuristic.
//!
//! The heuristic (Goldsmith and Salmon 1987; MacDonald and Booth 1990) says
//! a ray that enters a box hits a box inside it with probability equal to
//! the ratio of their surface areas. So the expected work under a split of a
//! set into L and R is `area(L) * count(L) + area(R) * count(R)`, and the
//! best split is the one that makes it smallest. Trying every split along an
//! axis needs a sort; the binned form (Wald 2007) drops each object's centre
//! into one of a fixed number of equal bins along the axis and only tries the
//! boundaries between bins, which costs one pass and loses very little.

use super::{check_bounds, half_area, BvhError, Node, ObjectId, SceneBvh, Slot, NIL};
use threers_math::Box3;

/// Bins along each axis. Sixteen is where the papers find the curve flat:
/// more bins cost time and buy almost no tree quality.
const BINS: usize = 16;

/// An object waiting to be placed.
#[derive(Clone, Copy)]
struct Entry {
    slot: u32,
    bounds: Box3,
    centre: [f32; 3],
}

impl Entry {
    fn new(slot: u32, bounds: Box3) -> Self {
        // Halved before adding so that two huge coordinates cannot overflow.
        let centre = [
            bounds.min.x * 0.5 + bounds.max.x * 0.5,
            bounds.min.y * 0.5 + bounds.max.y * 0.5,
            bounds.min.z * 0.5 + bounds.max.z * 0.5,
        ];
        Self {
            slot,
            bounds,
            centre,
        }
    }
}

/// Which bin a centre falls in. `scale` is `BINS / extent`; the centre at
/// the far end of the extent lands on `BINS` itself and is folded back into
/// the last bin.
fn bin_of(centre: f32, low: f32, scale: f32) -> usize {
    // A NaN (from an extent that overflowed) casts to 0.
    (((centre - low) * scale) as usize).min(BINS - 1)
}

impl SceneBvh {
    /// A tree over `bounds`, built by the binned surface area heuristic.
    /// Object `i` gets the id whose [`index`](ObjectId::index) is `i`;
    /// [`ids`](Self::ids) returns them in that order.
    pub fn build(bounds: &[Box3]) -> Result<Self, BvhError> {
        if bounds.len() >= (NIL / 2) as usize {
            return Err(BvhError::Full);
        }
        for (index, b) in bounds.iter().enumerate() {
            check_bounds(b, index)?;
        }
        let mut tree = Self::new();
        tree.slots = vec![
            Slot {
                generation: 0,
                leaf: NIL
            };
            bounds.len()
        ];
        tree.len = bounds.len();
        let entries = bounds
            .iter()
            .enumerate()
            .map(|(i, b)| Entry::new(i as u32, *b))
            .collect();
        tree.build_tree(entries);
        Ok(tree)
    }

    /// The ids of the live objects in slot order: after
    /// [`build`](Self::build), the ids of its boxes in the order given.
    pub fn ids(&self) -> Vec<ObjectId> {
        self.iter().map(|(id, _)| id).collect()
    }

    /// Throws the tree's shape away and builds it again over the same
    /// objects, which keep their ids. For when refits or many inserts and
    /// removes have let [`sah_cost`](Self::sah_cost) drift up.
    pub fn rebuild(&mut self) {
        let entries = self
            .slots
            .iter()
            .enumerate()
            .filter(|(_, slot)| slot.leaf != NIL)
            .map(|(i, slot)| Entry::new(i as u32, self.nodes[slot.leaf as usize].bounds))
            .collect();
        self.build_tree(entries);
    }

    /// Replaces every node. The slots must already exist; their leaves are
    /// set here.
    fn build_tree(&mut self, mut entries: Vec<Entry>) {
        self.nodes.clear();
        self.free_nodes.clear();
        self.root = NIL;
        if entries.is_empty() {
            return;
        }
        self.nodes.reserve(2 * entries.len() - 1);
        // Ranges of `entries` still to be turned into subtrees, each with
        // the node to hang it from. A stack and not recursion: the heuristic
        // is free to peel one object off at a time, and on a scene laid out
        // to provoke that the tree is as deep as the scene is large.
        let mut work = vec![(0usize, entries.len(), NIL)];
        while let Some((start, end, parent)) = work.pop() {
            let range = &mut entries[start..end];
            let at = self.nodes.len() as u32;
            if parent == NIL {
                self.root = at;
            } else {
                // The left range is always worked first, so it finds the
                // left place still empty.
                let p = &mut self.nodes[parent as usize];
                if p.left == NIL {
                    p.left = at;
                } else {
                    p.right = at;
                }
            }
            if let [only] = range {
                self.slots[only.slot as usize].leaf = at;
                self.nodes.push(Node {
                    bounds: only.bounds,
                    parent,
                    left: NIL,
                    right: NIL,
                    object: only.slot,
                });
                continue;
            }
            let bounds = range
                .iter()
                .fold(Box3::empty(), |all, e| all.union(&e.bounds));
            self.nodes.push(Node {
                bounds,
                parent,
                left: NIL,
                right: NIL,
                object: NIL,
            });
            let mid = start + split(range);
            // Pushed right then left: the left one is popped first.
            work.push((mid, end, at));
            work.push((start, mid, at));
        }
    }
}

/// Reorders `entries` (two or more) into a left and a right part, both
/// non-empty, and returns the length of the left one.
fn split(entries: &mut [Entry]) -> usize {
    let mut low = [f32::INFINITY; 3];
    let mut high = [f32::NEG_INFINITY; 3];
    for e in entries.iter() {
        for k in 0..3 {
            low[k] = low[k].min(e.centre[k]);
            high[k] = high[k].max(e.centre[k]);
        }
    }

    // (cost, axis, first bin of the right part)
    let mut best: Option<(f32, usize, usize)> = None;
    for axis in 0..3 {
        let extent = high[axis] - low[axis];
        // Every centre at the same place along this axis: nothing to bin.
        if extent.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
            continue;
        }
        let scale = BINS as f32 / extent;
        let mut boxes = [Box3::empty(); BINS];
        let mut counts = [0usize; BINS];
        for e in entries.iter() {
            let bin = bin_of(e.centre[axis], low[axis], scale);
            boxes[bin] = boxes[bin].union(&e.bounds);
            counts[bin] += 1;
        }
        // right_cost[i]: area times count of bins i.. taken together, or
        // None when they hold nothing.
        let mut right_cost = [None; BINS];
        let mut acc = Box3::empty();
        let mut n = 0usize;
        for i in (1..BINS).rev() {
            if counts[i] > 0 {
                acc = acc.union(&boxes[i]);
                n += counts[i];
            }
            right_cost[i] = (n > 0).then(|| half_area(&acc) * n as f32);
        }
        let mut acc = Box3::empty();
        let mut n = 0usize;
        for i in 1..BINS {
            if counts[i - 1] > 0 {
                acc = acc.union(&boxes[i - 1]);
                n += counts[i - 1];
            }
            // A side with nothing in it is not a split.
            let Some(right) = right_cost[i] else { continue };
            if n == 0 {
                continue;
            }
            let cost = half_area(&acc) * n as f32 + right;
            if best.is_none_or(|(least, _, _)| cost < least) {
                best = Some((cost, axis, i));
            }
        }
    }

    let Some((_, axis, first_right)) = best else {
        // All the centres coincide. Any even split is as good as another.
        return entries.len() / 2;
    };
    let scale = BINS as f32 / (high[axis] - low[axis]);
    let mut left = 0;
    for i in 0..entries.len() {
        if bin_of(entries[i].centre[axis], low[axis], scale) < first_right {
            entries.swap(left, i);
            left += 1;
        }
    }
    left
}
