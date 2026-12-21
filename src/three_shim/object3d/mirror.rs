//! The scene mirror's decisions: what the shim pushes into a wasm `WebScene`
//! at each sync. One [`Mirror`] per mirrored graph (a Scene's, or the hidden
//! one objects outside any Scene are drawn and cast in) holds what was last
//! linked there — each node's parent and children — and the sets the sync
//! walks: nodes whose state is compared each sync, the hidden graph's
//! detached roots, LODs, and nodes taken out of their parent since the last
//! sync. The page reports events (a remove, a pushed child list) and polled
//! facts (whether an object is still out, which graph a queued object's root
//! is in) in flat lists; these say which nodes to link, catch up, poll or
//! drop, and the numbers to push.

use std::collections::{BTreeSet, HashMap, HashSet};

/// Push bits (the shim's `_D_*` flags) applied here rather than in the page.
pub const D_VISIBLE: u32 = 2;
pub const D_LAYERS: u32 = 4;
pub const D_DRAW: u32 = 8;

/// A node's place as last pushed: its parent and its children in order.
#[derive(Debug, Default, Clone)]
struct Link {
    parent: Option<u64>,
    children: Vec<u64>,
}

/// One mirrored graph's links and sync sets.
#[derive(Debug)]
pub struct Mirror {
    root: u64,
    /// A Scene's graph (removed objects are dropped from it); false for the
    /// hidden graph, which keeps a removed root's node.
    scene: bool,
    links: HashMap<u64, Link>,
    polled: BTreeSet<u64>,
    detached: Vec<u64>,
    lods: Vec<u64>,
    removed: Vec<u64>,
}

impl Mirror {
    pub fn new(root: u64, scene: bool) -> Self {
        Mirror {
            root,
            scene,
            links: HashMap::new(),
            polled: BTreeSet::new(),
            detached: Vec::new(),
            lods: Vec::new(),
            removed: Vec::new(),
        }
    }

    /// Forget a node: dropped, moved to another graph, or collected.
    pub fn forget(&mut self, id: u64) {
        self.links.remove(&id);
        self.polled.remove(&id);
        self.detached.retain(|&d| d != id);
        self.lods.retain(|&d| d != id);
        self.removed.retain(|&d| d != id);
    }

    /// `parent`'s children are now `ids`, in order. Returns the ones linked
    /// under it anew, which catch up on what changed while they were elsewhere;
    /// children no longer listed stop naming `parent`.
    pub fn set_children(&mut self, parent: u64, ids: &[u64]) -> Vec<u64> {
        let mut fresh = Vec::new();
        for &id in ids {
            let l = self.links.entry(id).or_default();
            if l.parent != Some(parent) {
                l.parent = Some(parent);
                fresh.push(id);
            }
        }
        let old = std::mem::replace(
            &mut self.links.entry(parent).or_default().children,
            ids.to_vec(),
        );
        let now: HashSet<u64> = ids.iter().copied().collect();
        for id in old.into_iter().filter(|id| !now.contains(id)) {
            if let Some(l) = self.links.get_mut(&id).filter(|l| l.parent == Some(parent)) {
                l.parent = None;
            }
        }
        fresh
    }

    /// `id` and everything linked under it, parents before children.
    pub fn subtree(&self, id: u64) -> Vec<u64> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let mut stack = vec![id];
        while let Some(n) = stack.pop() {
            if !seen.insert(n) {
                continue;
            }
            out.push(n);
            if let Some(l) = self.links.get(&n) {
                stack.extend(l.children.iter().rev().copied());
            }
        }
        out
    }

    /// Whether `id` hangs, through what was linked, under the graph's root.
    fn in_tree(&self, id: u64) -> bool {
        let mut n = id;
        for _ in 0..=self.links.len() {
            if n == self.root {
                return true;
            }
            match self.links.get(&n).and_then(|l| l.parent) {
                Some(p) => n = p,
                None => return false,
            }
        }
        false
    }

    pub fn set_polled(&mut self, id: u64, on: bool) {
        if on {
            self.polled.insert(id);
        } else {
            self.polled.remove(&id);
        }
    }

    /// A catch-up over objects `ids` (a subtree): the clean ones
    /// (`dirty[i] == 0`) only record whether they are polled (`polled[i]`);
    /// returns the indices of the dirty ones, for the caller to sync.
    pub fn catch_up(&mut self, ids: &[u64], dirty: &[u32], polled: &[bool]) -> Vec<u32> {
        for (i, &id) in ids.iter().enumerate() {
            if dirty.get(i).is_none_or(|&d| d == 0) {
                self.set_polled(id, polled.get(i).copied().unwrap_or(false));
            }
        }
        flagged(dirty)
    }

    pub fn polled(&self) -> Vec<u64> {
        self.polled.iter().copied().collect()
    }

    /// The polled nodes in the graph's tree, to compare now; the rest stop
    /// being polled until they are linked again.
    pub fn poll_list(&mut self) -> Vec<u64> {
        let (keep, out): (Vec<u64>, Vec<u64>) =
            self.polled.iter().partition(|&&id| self.in_tree(id));
        for id in out {
            self.polled.remove(&id);
        }
        keep
    }

    /// Hidden graph: `id` is a root drawn or cast on its own. Empty when it
    /// is already linked under the graph's root; else the detached roots with
    /// it, for the page to say which are still parentless (`keep_detached`).
    pub fn add_detached(&mut self, id: u64) -> Vec<u64> {
        let linked = self
            .links
            .get(&id)
            .is_some_and(|l| l.parent == Some(self.root));
        if linked && self.detached.contains(&id) {
            return Vec::new();
        }
        if !self.detached.contains(&id) {
            self.detached.push(id);
        }
        self.links.entry(id).or_default().parent = Some(self.root);
        self.detached.clone()
    }

    /// Keep the detached roots whose `alive` entry is set (one per id
    /// `add_detached` returned); returns the root's children.
    pub fn keep_detached(&mut self, alive: &[bool]) -> Vec<u64> {
        let (keep, gone): KeptAndGone = self
            .detached
            .iter()
            .enumerate()
            .map(|(i, &id)| (id, alive.get(i) == Some(&true)))
            .partition(|p| p.1);
        for (id, _) in gone {
            if let Some(l) = self
                .links
                .get_mut(&id)
                .filter(|l| l.parent == Some(self.root))
            {
                l.parent = None;
            }
        }
        self.detached = keep.into_iter().map(|p| p.0).collect();
        self.links.entry(self.root).or_default().children = self.detached.clone();
        self.detached.clone()
    }

    pub fn detached(&self) -> &[u64] {
        &self.detached
    }

    /// An LOD with a node here, whose levels a render may switch.
    pub fn add_lod(&mut self, id: u64) {
        if !self.lods.contains(&id) {
            self.lods.push(id);
        }
    }

    pub fn lods(&self) -> &[u64] {
        &self.lods
    }

    /// `id` was taken out of its parent. Its node goes at the next sync
    /// unless it is back in a parent by then (a move goes through a remove).
    pub fn mark_removed(&mut self, id: u64) {
        if self.scene && id != self.root && !self.removed.contains(&id) {
            self.removed.push(id);
        }
    }

    pub fn removed(&self) -> &[u64] {
        &self.removed
    }

    /// The nodes to delete, children before parents: the subtrees of the
    /// removed nodes still out (`still_out[i]` for `removed()[i]`), less any
    /// removed node since put back elsewhere. They are forgotten here; the
    /// removed list is cleared.
    pub fn drop_removed(&mut self, still_out: &[bool]) -> Vec<u64> {
        let removed = std::mem::take(&mut self.removed);
        let back: HashSet<u64> = removed
            .iter()
            .enumerate()
            .filter(|&(i, _)| still_out.get(i) != Some(&true))
            .map(|(_, &id)| id)
            .collect();
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for (i, &r) in removed.iter().enumerate() {
            if still_out.get(i) != Some(&true) || seen.contains(&r) {
                continue;
            }
            let mut sub = Vec::new();
            let mut stack = vec![r];
            while let Some(n) = stack.pop() {
                if n == self.root || !seen.insert(n) || (n != r && back.contains(&n)) {
                    continue;
                }
                sub.push(n);
                if let Some(l) = self.links.get(&n) {
                    stack.extend(l.children.iter().rev().copied());
                }
            }
            out.extend(sub.into_iter().rev());
        }
        for &id in &out {
            self.forget(id);
        }
        out
    }
}

/// What a sync of graph `me` does with each queued object, given the graph
/// its root is in now (`graphs[i]`, 0 for none): its index to sync it here,
/// `!index` to take it off the queue (it catches up when linked or cast), and
/// nothing for one waiting on another Scene's sync.
pub fn queue_plan(me: u32, graphs: &[u32]) -> Vec<i32> {
    graphs
        .iter()
        .enumerate()
        .filter_map(|(i, &g)| match g {
            g if g == me => Some(i as i32),
            0 => Some(!(i as i32)),
            _ => None,
        })
        .collect()
}

/// `queue_plan` as two lists: the indices to take off the queue, then the
/// ones to sync here, each in queue order. Taking an object off first changes
/// nothing for the syncs: its root is in no graph.
pub fn queue_split(me: u32, graphs: &[u32]) -> (Vec<u32>, Vec<u32>) {
    let (drop, sync): (Vec<i32>, Vec<i32>) =
        queue_plan(me, graphs).into_iter().partition(|&k| k < 0);
    (
        drop.into_iter().map(|k| !k as u32).collect(),
        sync.into_iter().map(|k| k as u32).collect(),
    )
}

/// The indices of the non-zero `flags`, in order: the objects a pass acts on
/// (dirty after a poll, children that are mirrored, …) or the material slots
/// a pass takes (the keys `Material.copy` copies, the Colors
/// `_initMaterialBase` tracks).
pub fn flagged(flags: &[u32]) -> Vec<u32> {
    flags
        .iter()
        .enumerate()
        .filter(|&(_, &f)| f != 0)
        .map(|(i, _)| i as u32)
        .collect()
}

/// `keep_detached`'s split of the detached roots: (id, alive) kept, then gone.
type KeptAndGone = (Vec<(u64, bool)>, Vec<(u64, bool)>);

/// three.js `renderOrder` as the node's i32: `order | 0` (truncated and
/// wrapped) when finite, saturating at the infinities, NaN as 0.
pub fn render_order(order: f64) -> i32 {
    if order.is_nan() {
        0
    } else if order.is_infinite() {
        order as i32
    } else {
        (order.trunc() % 4_294_967_296.0) as i64 as u32 as i32
    }
}

/// The morph influences to push: `Some(list)` (empty to clear the ones
/// sent), `None` for nothing.
pub fn morph_push(influences: &[f32], sent: bool) -> Option<&[f32]> {
    if !influences.is_empty() || sent {
        Some(influences)
    } else {
        None
    }
}

/// three.js-style `===` over the first `n` numbers: `a` exactly `n` long and
/// equal to `b` (NaN never equal).
pub fn same_numbers(a: Option<&[f64]>, b: &[f64], n: usize) -> bool {
    match a {
        Some(a) => a.len() == n && b.len() >= n && a.iter().zip(b).all(|(x, y)| x == y),
        None => false,
    }
}

/// Which slots changed since they were pushed: `stride` numbers per slot,
/// the first a presence flag (a slot whose value is not there now is
/// skipped), the rest compared exactly.
pub fn changed_slots(cached: &[f64], now: &[f64], stride: usize) -> Vec<u32> {
    if stride == 0 {
        return Vec::new();
    }
    now.chunks(stride)
        .zip(cached.chunks(stride))
        .enumerate()
        .filter(|(_, (n, c))| n[0] == 1.0 && n[1..].iter().zip(&c[1..]).any(|(a, b)| a != b))
        .map(|(i, _)| i as u32)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOT: u64 = 1;

    #[test]
    fn children_link_and_report_fresh_once() {
        let mut m = Mirror::new(ROOT, true);
        assert_eq!(m.set_children(ROOT, &[2, 3]), vec![2, 3]);
        // the same list again: nothing to catch up
        assert_eq!(m.set_children(ROOT, &[3, 2]), Vec::<u64>::new());
        // 3 moves under 2: fresh there, unlinked from the root
        assert_eq!(m.set_children(ROOT, &[2]), Vec::<u64>::new());
        assert_eq!(m.set_children(2, &[3]), vec![3]);
        assert_eq!(m.subtree(ROOT), vec![ROOT, 2, 3]);
        // a re-add after a move away is fresh again
        assert_eq!(m.set_children(2, &[]), Vec::<u64>::new());
        assert_eq!(m.set_children(ROOT, &[2, 3]), vec![3]);
    }

    #[test]
    fn poll_keeps_only_what_is_in_the_tree() {
        let mut m = Mirror::new(ROOT, true);
        m.set_children(ROOT, &[2]);
        m.set_children(2, &[3]);
        m.set_polled(3, true);
        m.set_polled(9, true); // never linked
        assert_eq!(m.poll_list(), vec![3]);
        assert_eq!(m.polled(), vec![3]);
        m.set_children(2, &[]);
        assert_eq!(m.poll_list(), Vec::<u64>::new());
        assert!(m.polled().is_empty());
    }

    #[test]
    fn removed_subtree_drops_children_first_unless_put_back() {
        let mut m = Mirror::new(ROOT, true);
        m.set_children(ROOT, &[2]);
        m.set_children(2, &[3, 4]);
        m.set_children(4, &[5]);
        m.set_polled(5, true);
        m.mark_removed(2);
        // 4 moved to the scene before the sync: it and its child stay
        m.mark_removed(4);
        assert_eq!(m.removed(), &[2, 4]);
        assert_eq!(m.drop_removed(&[true, false]), vec![3, 2]);
        assert!(m.removed().is_empty());
        assert_eq!(m.polled(), vec![5]);
        // a remove followed by a re-add drops nothing
        m.mark_removed(4);
        assert_eq!(m.drop_removed(&[false]), Vec::<u64>::new());
        // the root and the hidden graph never drop
        m.mark_removed(ROOT);
        assert!(m.removed().is_empty());
        let mut hidden = Mirror::new(ROOT, false);
        hidden.mark_removed(2);
        assert!(hidden.removed().is_empty());
    }

    #[test]
    fn removed_node_drops_at_its_own_scenes_sync() {
        // Two Scenes: 2 (with child 3) is removed from the first.
        let mut a = Mirror::new(ROOT, true);
        let mut b = Mirror::new(10, true);
        a.set_children(ROOT, &[2]);
        a.set_children(2, &[3]);
        b.set_children(10, &[11]);
        a.mark_removed(2);
        a.set_children(ROOT, &[]);
        // The other Scene's sync has nothing of it to drop.
        assert!(b.removed().is_empty());
        assert_eq!(b.drop_removed(&[]), Vec::<u64>::new());
        assert_eq!(b.subtree(10), vec![10, 11]);
        // Its own Scene's sync drops it, children first, and forgets it.
        assert_eq!(a.drop_removed(&[true]), vec![3, 2]);
        assert_eq!(a.subtree(ROOT), vec![ROOT]);
        assert_eq!(a.set_children(ROOT, &[2]), vec![2]);
    }

    #[test]
    fn subtree_taken_out_and_put_back_before_the_sync_stays() {
        let mut m = Mirror::new(ROOT, true);
        m.set_children(ROOT, &[2, 4]);
        m.set_children(2, &[3]);
        m.set_polled(3, true);
        // 2 is taken out of the Scene, then put back under 4, before the sync.
        m.mark_removed(2);
        m.set_children(ROOT, &[4]);
        assert_eq!(m.set_children(4, &[2]), vec![2]);
        assert_eq!(m.drop_removed(&[false]), Vec::<u64>::new());
        // Nothing was forgotten: the subtree hangs under its new parent, still polled.
        assert_eq!(m.subtree(ROOT), vec![ROOT, 4, 2, 3]);
        assert_eq!(m.poll_list(), vec![3]);
        // Taken out and put back where it was: the same.
        m.mark_removed(2);
        assert_eq!(m.drop_removed(&[false]), Vec::<u64>::new());
        assert_eq!(m.subtree(ROOT), vec![ROOT, 4, 2, 3]);
    }

    #[test]
    fn detached_roots_link_under_the_hidden_root() {
        let mut m = Mirror::new(ROOT, false);
        assert_eq!(m.add_detached(2), vec![2]);
        assert_eq!(m.keep_detached(&[true]), vec![2]);
        assert_eq!(m.add_detached(2), Vec::<u64>::new());
        assert_eq!(m.add_detached(3), vec![2, 3]);
        // 2 was added to a parent meanwhile
        assert_eq!(m.keep_detached(&[false, true]), vec![3]);
        assert_eq!(m.detached(), &[3]);
        m.set_polled(3, true);
        m.set_polled(2, true);
        assert_eq!(m.poll_list(), vec![3]);
        m.forget(3);
        assert!(m.detached().is_empty());
    }

    #[test]
    fn queue_plan_syncs_here_drops_nowhere_keeps_elsewhere() {
        assert_eq!(queue_plan(7, &[7, 0, 3, 7]), vec![0, !1, 3]);
    }

    #[test]
    fn catch_up_records_polled_for_clean_and_returns_dirty() {
        let mut m = Mirror::new(ROOT, true);
        m.set_polled(2, true);
        let dirty = m.catch_up(&[1, 2, 3], &[0, 0, 4], &[true, false, false]);
        assert_eq!(dirty, [2]);
        assert_eq!(m.polled(), [1]);
    }

    #[test]
    fn queue_split_drops_first_then_syncs_in_order() {
        assert_eq!(queue_split(2, &[2, 0, 3, 2, 0]), (vec![1, 4], vec![0, 3]));
        assert_eq!(flagged(&[0, 5, 0, 1]), [1, 3]);
        assert_eq!(flagged(&[]), [] as [u32; 0]);
    }

    #[test]
    fn pushed_numbers() {
        assert_eq!(render_order(2.9), 2);
        assert_eq!(render_order(f64::NEG_INFINITY), i32::MIN);
        assert_eq!(render_order(4_294_967_301.0), 5);
        assert_eq!(render_order(-1.5), -1);
        assert_eq!(render_order(2_147_483_648.0), i32::MIN);
        assert_eq!(render_order(f64::INFINITY), i32::MAX);
        assert_eq!(render_order(f64::NAN), 0);
        assert_eq!(morph_push(&[0.5], false), Some(&[0.5f32][..]));
        assert_eq!(morph_push(&[], true), Some(&[][..]));
        assert_eq!(morph_push(&[], false), None);
        assert!(same_numbers(Some(&[1.0, 2.0]), &[1.0, 2.0, 3.0], 2));
        assert!(!same_numbers(Some(&[1.0, 2.0]), &[1.0, 2.0, 3.0], 3));
        assert!(!same_numbers(None, &[], 0));
        assert!(!same_numbers(Some(&[f64::NAN]), &[f64::NAN], 1));
    }

    #[test]
    fn changed_slots_skip_absent_values() {
        // vec2 slots: [present, x, y]
        let cached = [1.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 2.0, 2.0];
        let now = [1.0, 0.0, 0.5, 0.0, f64::NAN, f64::NAN, 1.0, 2.0, 2.0];
        assert_eq!(changed_slots(&cached, &now, 3), vec![0]);
    }
}
