//! Choosing which meshlets are simplified together.
//!
//! A group's rim is locked while it is simplified, so the rim is exactly
//! what does not get simpler at this level. Grouping is therefore a graph
//! problem: meshlets are nodes, two meshlets are joined by as many links as
//! they share edges, and the groups should cut as few links as possible —
//! every link inside a group is an edge the simplifier is free to remove.
//!
//! The partition is built bottom-up by heavy-edge matching, the coarsening
//! step of multilevel graph partitioners: each round takes the links from
//! heaviest to lightest and pairs up the two nodes of each link whose ends
//! are both still free, then treats the pairs as nodes and goes again. Two
//! rounds make groups of four.

use crate::v3::P3;

/// One link: meshlets `a < b` and the weight of what they share.
pub(crate) type Link = (u32, u32, f64);

/// Partitions meshlets `0..count` into groups of about `size`.
///
/// `links` must be sorted and hold each pair once. `centres` are used only
/// for meshlets with no links at all (separate pieces of the mesh), which
/// are grouped with whatever is near them so that they, too, end up sharing
/// meshlets as they shrink.
pub(crate) fn group_meshlets(
    count: usize,
    links: &[Link],
    centres: &[P3],
    size: usize,
) -> Vec<Vec<u32>> {
    let mut groups: Vec<Vec<u32>> = (0..count as u32).map(|i| vec![i]).collect();
    let mut links: Vec<Link> = links.to_vec();
    loop {
        // The heaviest link first: of all the pairs that could be made, the
        // ones that share the most are the ones most worth making.
        let mut by_weight: Vec<usize> = (0..links.len()).collect();
        by_weight.sort_by(|&x, &y| links[y].2.total_cmp(&links[x].2).then(x.cmp(&y)));
        let mut partner: Vec<Option<usize>> = vec![None; groups.len()];
        let mut merged = false;
        for i in by_weight {
            let (u, v) = (links[i].0 as usize, links[i].1 as usize);
            if partner[u].is_none()
                && partner[v].is_none()
                && groups[u].len() + groups[v].len() <= size
            {
                partner[u] = Some(v);
                partner[v] = Some(u);
                merged = true;
            }
        }
        if !merged {
            break;
        }
        (groups, links) = contract(groups, &links, &partner);
    }
    adopt_strays(&mut groups, &mut links, size);
    gather_islands(groups, &links, centres, size)
}

/// Merges each matched pair into one node and re-derives the links between
/// the new nodes, summing the weights of links that now run in parallel.
fn contract(
    groups: Vec<Vec<u32>>,
    links: &[Link],
    partner: &[Option<usize>],
) -> (Vec<Vec<u32>>, Vec<Link>) {
    let n = groups.len();
    let mut id = vec![u32::MAX; n];
    let mut out: Vec<Vec<u32>> = Vec::new();
    for u in 0..n {
        if id[u] != u32::MAX {
            continue;
        }
        id[u] = out.len() as u32;
        let mut members = groups[u].clone();
        if let Some(v) = partner[u] {
            id[v] = id[u];
            members.extend_from_slice(&groups[v]);
        }
        out.push(members);
    }
    (out, relink(links, &id))
}

fn relink(links: &[Link], id: &[u32]) -> Vec<Link> {
    let mut moved: Vec<Link> = links
        .iter()
        .filter_map(|&(a, b, w)| {
            let (x, y) = (id[a as usize], id[b as usize]);
            (x != y).then_some(if x < y { (x, y, w) } else { (y, x, w) })
        })
        .collect();
    moved.sort_by_key(|x| (x.0, x.1));
    let mut summed: Vec<Link> = Vec::with_capacity(moved.len());
    for l in moved {
        match summed.last_mut() {
            Some(last) if last.0 == l.0 && last.1 == l.1 => last.2 += l.2,
            _ => summed.push(l),
        }
    }
    summed
}

/// A lone meshlet whose every neighbour is already in a full group would be
/// simplified with its whole rim locked, which usually achieves nothing.
/// It joins the neighbouring group it is most strongly linked to instead,
/// as long as that group stays within one and a half times the usual size.
fn adopt_strays(groups: &mut Vec<Vec<u32>>, links: &mut Vec<Link>, size: usize) {
    let n = groups.len();
    let mut id: Vec<u32> = (0..n as u32).collect();
    let mut len: Vec<usize> = groups.iter().map(Vec::len).collect();
    let mut best: Vec<Option<(f64, u32)>> = vec![None; n];
    for &(a, b, w) in links.iter() {
        for (me, other) in [(a, b), (b, a)] {
            if best[me as usize].is_none_or(|x| w > x.0) {
                best[me as usize] = Some((w, other));
            }
        }
    }
    let mut any = false;
    for u in 0..n {
        // Only true strays: a single meshlet, where a group has several.
        if groups[u].len() != 1 || size < 3 {
            continue;
        }
        let Some((_, v)) = best[u] else { continue };
        let v = id[v as usize] as usize;
        if v == u || id[u] as usize != u || len[v] + 1 > size + size / 2 {
            continue;
        }
        id[u] = v as u32;
        len[v] += 1;
        let stray = std::mem::take(&mut groups[u]);
        groups[v].extend(stray);
        any = true;
    }
    if any {
        // Renumber around the emptied slots.
        let mut dense = vec![u32::MAX; n];
        let mut next = 0;
        for u in 0..n {
            if !groups[u].is_empty() {
                dense[u] = next;
                next += 1;
            }
        }
        let final_id: Vec<u32> = (0..n).map(|u| dense[id[u] as usize]).collect();
        *links = relink(links, &final_id);
        groups.retain(|g| !g.is_empty());
    }
}

/// Interleaves the low ten bits of three coordinates: points near each other
/// in space get codes near each other in order.
fn morton(c: [u32; 3]) -> u32 {
    let spread = |mut v: u32| {
        v &= 0x3ff;
        v = (v | (v << 16)) & 0x0300_00ff;
        v = (v | (v << 8)) & 0x0300_f00f;
        v = (v | (v << 4)) & 0x030c_30c3;
        (v | (v << 2)) & 0x0924_9249
    };
    spread(c[0]) | (spread(c[1]) << 1) | (spread(c[2]) << 2)
}

/// Groups that are smaller than wanted and linked to nothing are separate
/// pieces of the mesh. They are put in order along a space-filling curve and
/// joined run by run, so that pieces near each other are simplified — and
/// afterwards packed into meshlets — together.
fn gather_islands(
    groups: Vec<Vec<u32>>,
    links: &[Link],
    centres: &[P3],
    size: usize,
) -> Vec<Vec<u32>> {
    let mut linked = vec![false; groups.len()];
    for &(a, b, _) in links {
        linked[a as usize] = true;
        linked[b as usize] = true;
    }
    let mut min = [f64::INFINITY; 3];
    let mut max = [f64::NEG_INFINITY; 3];
    for c in centres {
        for k in 0..3 {
            min[k] = min[k].min(c[k]);
            max[k] = max[k].max(c[k]);
        }
    }
    let extent = (0..3)
        .map(|k| max[k] - min[k])
        .fold(0.0, f64::max)
        .max(1e-300);
    let code = |g: &Vec<u32>| {
        let mut c = [0.0; 3];
        for &m in g {
            for k in 0..3 {
                c[k] += centres[m as usize][k] / g.len() as f64;
            }
        }
        morton([0, 1, 2].map(|k| (((c[k] - min[k]) / extent) * 1023.0) as u32))
    };
    let mut out = Vec::new();
    let mut islands: Vec<(u32, usize)> = Vec::new();
    for (i, g) in groups.iter().enumerate() {
        if !linked[i] && g.len() < size {
            islands.push((code(g), i));
        }
    }
    islands.sort_unstable();
    let mut taken = vec![false; groups.len()];
    let mut run: Vec<u32> = Vec::new();
    for &(_, i) in &islands {
        taken[i] = true;
        if run.len() + groups[i].len() > size && !run.is_empty() {
            out.push(std::mem::take(&mut run));
        }
        run.extend_from_slice(&groups[i]);
    }
    if !run.is_empty() {
        out.push(run);
    }
    for (i, g) in groups.into_iter().enumerate() {
        if !taken[i] {
            out.push(g);
        }
    }
    // Lowest member first, groups by lowest member: an order that depends
    // on nothing but the partition itself.
    for g in &mut out {
        g.sort_unstable();
    }
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Meshlets laid out as a w × h grid, each linked to its four neighbours.
    fn lattice(w: u32, h: u32) -> (Vec<Link>, Vec<P3>) {
        let mut links = Vec::new();
        let mut centres = Vec::new();
        for y in 0..h {
            for x in 0..w {
                centres.push([x as f64, y as f64, 0.0]);
                let i = y * w + x;
                if x + 1 < w {
                    links.push((i, i + 1, 10.0));
                }
                if y + 1 < h {
                    links.push((i, i + w, 10.0));
                }
            }
        }
        links.sort_by_key(|a| (a.0, a.1));
        (links, centres)
    }

    fn assert_partition(groups: &[Vec<u32>], count: usize) {
        let mut seen = vec![0; count];
        for g in groups {
            assert!(!g.is_empty());
            for &m in g {
                seen[m as usize] += 1;
            }
        }
        assert!(seen.iter().all(|&n| n == 1), "not a partition");
    }

    /// Every group must be connected through its own links: a group in two
    /// pieces has locked rim between the pieces that buys nothing.
    fn connected(group: &[u32], links: &[Link]) -> bool {
        let mut reached = vec![group[0]];
        let mut i = 0;
        while i < reached.len() {
            let u = reached[i];
            i += 1;
            for &(a, b, _) in links {
                for (x, y) in [(a, b), (b, a)] {
                    if x == u && group.contains(&y) && !reached.contains(&y) {
                        reached.push(y);
                    }
                }
            }
        }
        reached.len() == group.len()
    }

    #[test]
    fn lattice_is_cut_into_connected_groups_of_about_four() {
        for (w, h) in [(8, 8), (7, 5), (1, 9), (13, 3)] {
            let (links, centres) = lattice(w, h);
            let count = (w * h) as usize;
            let groups = group_meshlets(count, &links, &centres, 4);
            assert_partition(&groups, count);
            for g in &groups {
                assert!(g.len() <= 6, "group of {}", g.len());
                assert!(connected(g, &links));
            }
            // Mostly full: no more groups than if they averaged three.
            assert!(
                groups.len() <= count.div_ceil(3) + 1,
                "{} groups for {count}",
                groups.len()
            );
        }
    }

    /// Meshlets with no links are grouped by where they are.
    #[test]
    fn islands_are_grouped_with_their_neighbours_in_space() {
        // Two far-apart clumps of four unlinked meshlets each.
        let mut centres = Vec::new();
        for i in 0..8 {
            let base = if i % 2 == 0 { 0.0 } else { 1000.0 };
            centres.push([base + i as f64, 0.0, 0.0]);
        }
        let groups = group_meshlets(8, &[], &centres, 4);
        assert_partition(&groups, 8);
        assert_eq!(groups, vec![vec![0, 2, 4, 6], vec![1, 3, 5, 7]]);
    }

    /// A strong link is honoured before a weak one.
    #[test]
    fn heavier_links_are_matched_first() {
        let centres = vec![[0.0; 3]; 4];
        let links = [(0, 1, 1.0), (1, 2, 50.0), (2, 3, 1.0)];
        let groups = group_meshlets(4, &links, &centres, 2);
        assert_eq!(groups, vec![vec![0], vec![1, 2], vec![3]]);
    }
}
