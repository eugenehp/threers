//! The dependency graph, as numbers: node `i` depends on the nodes in
//! `deps[i]`. Nothing here recurses, so a graph a million nodes deep in a
//! hostile pack costs memory in proportion and no stack.
//!
//! Every function expects each number in `deps` to be below `deps.len()`;
//! the callers check that first.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

/// An order in which every node comes after all it depends on, or else a
/// cycle.
///
/// Among the nodes that are ready at any moment the lowest number goes
/// first (Kahn's algorithm with a heap for the ready set), so the order is
/// a function of the graph alone and not of how it was put together.
///
/// The error is one cycle: each node in it depends on the next, and the
/// last on the first. It starts at its lowest-numbered node.
pub(crate) fn dependency_order(deps: &[Vec<u32>]) -> Result<Vec<u32>, Vec<u32>> {
    let n = deps.len();
    let mut waiting_on: Vec<usize> = deps.iter().map(Vec::len).collect();
    let mut dependents: Vec<Vec<u32>> = vec![Vec::new(); n];
    for (node, list) in deps.iter().enumerate() {
        for &dep in list {
            dependents[dep as usize].push(node as u32);
        }
    }
    let mut ready: BinaryHeap<Reverse<u32>> = (0..n as u32)
        .filter(|&node| waiting_on[node as usize] == 0)
        .map(Reverse)
        .collect();
    let mut order = Vec::with_capacity(n);
    while let Some(Reverse(node)) = ready.pop() {
        order.push(node);
        for &dependent in &dependents[node as usize] {
            waiting_on[dependent as usize] -= 1;
            if waiting_on[dependent as usize] == 0 {
                ready.push(Reverse(dependent));
            }
        }
    }
    if order.len() == n {
        return Ok(order);
    }
    Err(cycle_among(deps, &waiting_on))
}

/// A cycle among the nodes Kahn's algorithm could not place: those still
/// waiting on something.
///
/// Each of them waits on a node that is itself still waiting (a placed node
/// would have been counted off), so stepping from a stuck node to its first
/// stuck dependency never leaves the stuck set, and within `n` steps must
/// come back to a node already walked. From there round is the cycle.
fn cycle_among(deps: &[Vec<u32>], waiting_on: &[usize]) -> Vec<u32> {
    let stuck = |node: u32| waiting_on[node as usize] > 0;
    let Some(start) = (0..deps.len() as u32).find(|&node| stuck(node)) else {
        return Vec::new();
    };
    // step[node]: how many steps into the walk the node was reached.
    let mut step = vec![usize::MAX; deps.len()];
    let mut walk = Vec::new();
    let mut node = start;
    while step[node as usize] == usize::MAX {
        step[node as usize] = walk.len();
        walk.push(node);
        match deps[node as usize].iter().copied().find(|&dep| stuck(dep)) {
            Some(next) => node = next,
            None => return Vec::new(), // cannot happen, by the argument above
        }
    }
    let mut cycle = walk.split_off(step[node as usize]);
    let lowest = cycle
        .iter()
        .enumerate()
        .min_by_key(|&(_, &node)| node)
        .map_or(0, |(at, _)| at);
    cycle.rotate_left(lowest);
    cycle
}

/// `root` and everything it depends on, directly or not, each node once and
/// after all of its own dependencies; `root` is last. Dependencies are
/// visited in the order `deps` lists them.
///
/// A depth-first walk with its own stack. On a graph with a cycle it still
/// ends (a node is never entered twice) but the order means nothing.
pub(crate) fn closure(deps: &[Vec<u32>], root: u32) -> Vec<u32> {
    let mut seen = vec![false; deps.len()];
    let mut order = Vec::new();
    // (node, how many of its dependencies have been looked at)
    let mut stack = vec![(root, 0usize)];
    seen[root as usize] = true;
    while let Some(top) = stack.last_mut() {
        let (node, next) = *top;
        match deps[node as usize].get(next) {
            Some(&dep) => {
                top.1 += 1;
                if !seen[dep as usize] {
                    seen[dep as usize] = true;
                    stack.push((dep, 0));
                }
            }
            None => {
                order.push(node);
                stack.pop();
            }
        }
    }
    order
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn order_puts_dependencies_first_and_lowest_first() {
        // 0 depends on 3, 3 on 2; 1 and 2 on nothing.
        let deps = vec![vec![3], vec![], vec![], vec![2]];
        assert_eq!(dependency_order(&deps), Ok(vec![1, 2, 3, 0]));
        assert_eq!(dependency_order(&[]), Ok(vec![]));
    }

    #[test]
    fn a_cycle_is_named_in_order_from_its_lowest_node() {
        // 4 -> 2 -> 5 -> 4 is the ring; 0 hangs off it and 1 is free.
        let deps = vec![vec![4], vec![], vec![5], vec![], vec![2], vec![4]];
        assert_eq!(dependency_order(&deps), Err(vec![2, 5, 4]));
        assert_eq!(dependency_order(&[vec![0]]), Err(vec![0]));
    }

    #[test]
    fn closure_is_the_reachable_set_dependencies_first() {
        let deps = vec![vec![1, 2], vec![3], vec![3], vec![], vec![0]];
        assert_eq!(closure(&deps, 0), vec![3, 1, 2, 0]);
        assert_eq!(closure(&deps, 3), vec![3]);
        // A chain deep enough to overflow a recursive walk's stack.
        let n = 200_000u32;
        let chain: Vec<Vec<u32>> = (0..n)
            .map(|i| if i + 1 < n { vec![i + 1] } else { vec![] })
            .collect();
        let order = closure(&chain, 0);
        assert_eq!(order.len(), n as usize);
        assert_eq!((order[0], order[n as usize - 1]), (n - 1, 0));
        assert_eq!(dependency_order(&chain).map(|o| o.len()), Ok(n as usize));
    }
}
