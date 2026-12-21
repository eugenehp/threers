//! The decisions in the shim's `Raycaster`: three.js's `intersect` walk over
//! a JS tree, the layer test before each `raycast`, and the distance order of
//! the hits. The cast itself is `crate::core::Raycaster`.

/// A depth-first, pre-order walk over a tree the caller holds as a flat list:
/// the roots are entries `0..roots`, and each visited node's children are
/// appended to the list as it is visited (whether or not they are entered),
/// so they take the next `children` indices. three.js's `Raycaster.intersect`
/// (`descend`: `recursive`; a `raycast` returning `false` prunes) and
/// `PropertyBinding.findNode`'s search (stops at the first match) both walk
/// this way.
#[derive(Debug, Clone)]
pub struct TreeWalk {
    stack: Vec<u32>,
    len: u32,
    current: Option<u32>,
    descend: bool,
    found: Option<u32>,
}

impl TreeWalk {
    pub fn new(roots: u32, descend: bool) -> Self {
        TreeWalk {
            stack: (0..roots).rev().collect(),
            len: roots,
            current: None,
            descend,
            found: None,
        }
    }

    /// The next entry to visit, or `None` when the walk is over.
    pub fn pop(&mut self) -> Option<u32> {
        self.current = self.stack.pop();
        self.current
    }

    /// The entry `pop` returned has `children` (now at the end of the
    /// list); `enter`: walk into them; `found`: it is what the walk looked
    /// for, which ends it.
    pub fn visit(&mut self, children: u32, enter: bool, found: bool) {
        let base = self.len;
        self.len += children;
        if found {
            self.found = self.current;
            self.stack.clear();
        } else if enter && self.descend {
            self.stack.extend((base..base + children).rev());
        }
    }

    /// The entry a visit reported found.
    pub fn found(&self) -> Option<u32> {
        self.found
    }
}

/// three.js casts an object when it has no `layers` or they share a layer
/// with the raycaster's.
pub fn layers_pass(mask: Option<f64>, against: f64) -> bool {
    mask.is_none_or(|m| super::object3d::layers_test(m, against))
}

/// The order three.js's `intersects.sort` (ascending `distance`, stable)
/// leaves hits in, as indices into `distances`. A NaN distance goes last.
pub fn distance_order(distances: &[f64]) -> Vec<u32> {
    let mut order: Vec<u32> = (0..distances.len() as u32).collect();
    // `+ 0.0` makes -0 equal to 0, as JavaScript's subtraction does.
    order.sort_by(|&a, &b| (distances[a as usize] + 0.0).total_cmp(&(distances[b as usize] + 0.0)));
    order
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Walk `roots` as the shim does and return the visit order and what was
    /// found; `prune` names a node whose children are skipped, `find` the
    /// node searched for.
    fn walk(
        roots: &[Node],
        descend: bool,
        prune: &str,
        find: &str,
    ) -> (Vec<&'static str>, Option<&'static str>) {
        let mut list: Vec<&Node> = roots.iter().collect();
        let mut w = TreeWalk::new(roots.len() as u32, descend);
        let mut seen = Vec::new();
        while let Some(i) = w.pop() {
            let n = list[i as usize];
            seen.push(n.0);
            w.visit(n.1.len() as u32, n.0 != prune, n.0 == find);
            list.extend(n.1.iter());
        }
        (seen, w.found().map(|i| list[i as usize].0))
    }

    struct Node(&'static str, Vec<Node>);

    fn tree() -> Vec<Node> {
        vec![
            Node(
                "a",
                vec![Node("a1", vec![Node("a11", vec![])]), Node("a2", vec![])],
            ),
            Node("b", vec![Node("b1", vec![])]),
        ]
    }

    #[test]
    fn walk_is_three_js_pre_order() {
        assert_eq!(
            walk(&tree(), true, "", "").0,
            ["a", "a1", "a11", "a2", "b", "b1"]
        );
        assert_eq!(walk(&tree(), false, "", "").0, ["a", "b"]);
    }

    #[test]
    fn a_false_raycast_prunes_only_that_subtree() {
        assert_eq!(
            walk(&tree(), true, "a1", "").0,
            ["a", "a1", "a2", "b", "b1"]
        );
    }

    #[test]
    fn find_stops_at_the_first_match() {
        let (seen, found) = walk(&tree(), true, "", "a2");
        assert_eq!(seen, ["a", "a1", "a11", "a2"]);
        assert_eq!(found, Some("a2"));
        assert_eq!(walk(&tree(), true, "", "zz").1, None);
    }

    #[test]
    fn layers_pass_without_layers_or_sharing_one() {
        assert!(layers_pass(None, 0.0));
        assert!(layers_pass(Some(3.0), 2.0));
        assert!(!layers_pass(Some(1.0), 2.0));
    }

    #[test]
    fn distance_order_is_stable_ascending() {
        assert_eq!(
            distance_order(&[2.0, 1.0, 2.0, -0.0, 0.0, f64::NAN, 0.5]),
            [3, 4, 6, 1, 0, 2, 5]
        );
        assert!(distance_order(&[]).is_empty());
    }
}
