//! Cutting the walkable spans into regions that can each be outlined by a
//! single loop.
//!
//! This is the monotone partition: the grid is swept a row at a time, each
//! row is cut into runs of spans linked side to side, and a run joins the
//! region of the row before only when the two are each other's sole contact
//! across that row line and are linked at every cell they share. A region is
//! then a stack of runs, one per row, each linked to the next along the
//! whole of their overlap. That shape has three properties the later stages
//! lean on:
//!
//! * it has no holes and no slits, so its outline is one closed loop;
//! * it never lies over itself (a spiral ramp is cut into several regions),
//!   so the outline can be triangulated seen from above;
//! * two regions only ever meet along a row line, so the border between
//!   them is straight and both sides describe it with the same two corners.
//!
//! The watershed partition Recast prefers gives rounder regions and fewer
//! polygons, at the price of regions with holes; the convex polygons that
//! come out of either are equally valid to path over.

use crate::compact::OpenField;
use std::collections::HashMap;

/// What a run has met in the row before it.
#[derive(Clone, Copy, PartialEq)]
enum Below {
    Nothing,
    One(u32),
    /// More than one region, or one it is not linked to all the way along.
    Mixed,
}

struct Run {
    below: Below,
    /// How many of its spans link down into `below`.
    contacts: u32,
    region: u32,
}

/// A region id for every span, 0 for none, and one more than the highest
/// id. Groups of touching regions with fewer than `min_cells` spans between
/// them are discarded.
pub(crate) fn build_regions(field: &OpenField, min_cells: usize) -> (Vec<u32>, u32) {
    let n = field.spans.len();
    let mut regions = vec![0u32; n];
    let mut run_of = vec![0usize; n];
    let mut next = 1u32;
    let mut runs: Vec<Run> = Vec::new();
    // For each region of the row before, how many spans of this row link
    // down into it from runs that have met nothing else.
    let mut contacts: HashMap<u32, u32> = HashMap::new();
    for z in 0..field.depth {
        runs.clear();
        contacts.clear();
        for x in 0..field.width {
            for i in field.column(x, z) {
                if !field.alive[i] {
                    continue;
                }
                let run = match field.link(i, 0) {
                    Some(left) => run_of[left],
                    None => {
                        runs.push(Run {
                            below: Below::Nothing,
                            contacts: 0,
                            region: 0,
                        });
                        runs.len() - 1
                    }
                };
                run_of[i] = run;
                let Some(down) = field.link(i, 3) else {
                    continue;
                };
                let region = regions[down];
                if region == 0 {
                    continue;
                }
                let run = &mut runs[run];
                match run.below {
                    Below::Nothing => {
                        run.below = Below::One(region);
                        run.contacts = 1;
                        *contacts.entry(region).or_default() += 1;
                    }
                    Below::One(r) if r == region => {
                        run.contacts += 1;
                        *contacts.entry(region).or_default() += 1;
                    }
                    _ => run.below = Below::Mixed,
                }
            }
        }
        // A cell where the run sits beside its region-to-be without a link
        // (a step too tall, one cell wide) would leave a slit inside the
        // region.
        if z > 0 {
            for x in 0..field.width {
                for i in field.column(x, z) {
                    if !field.alive[i] || field.link(i, 3).is_some() {
                        continue;
                    }
                    if let Below::One(r) = runs[run_of[i]].below
                        && field
                            .column(x, z - 1)
                            .any(|j| field.alive[j] && regions[j] == r)
                    {
                        runs[run_of[i]].below = Below::Mixed;
                    }
                }
            }
        }
        for run in &mut runs {
            run.region = match run.below {
                Below::One(r) if contacts.get(&r) == Some(&run.contacts) => r,
                _ => {
                    next += 1;
                    next - 1
                }
            };
        }
        for x in 0..field.width {
            for i in field.column(x, z) {
                if field.alive[i] {
                    regions[i] = runs[run_of[i]].region;
                }
            }
        }
    }
    drop_small_islands(field, &mut regions, next, min_cells);
    (regions, next)
}

/// Clears the regions of every group of touching regions that has fewer
/// than `min_cells` spans in all.
fn drop_small_islands(field: &OpenField, regions: &mut [u32], count: u32, min_cells: usize) {
    if min_cells <= 1 {
        return;
    }
    let mut parent: Vec<u32> = (0..count).collect();
    fn find(parent: &mut [u32], mut i: u32) -> u32 {
        while parent[i as usize] != i {
            parent[i as usize] = parent[parent[i as usize] as usize];
            i = parent[i as usize];
        }
        i
    }
    for i in 0..regions.len() {
        if regions[i] == 0 {
            continue;
        }
        for dir in 0..4 {
            if let Some(j) = field.link(i, dir) {
                let (a, b) = (find(&mut parent, regions[i]), find(&mut parent, regions[j]));
                if a != b && b != 0 {
                    parent[a as usize] = b;
                }
            }
        }
    }
    let mut cells = vec![0usize; count as usize];
    for &r in regions.iter() {
        if r != 0 {
            cells[find(&mut parent, r) as usize] += 1;
        }
    }
    for r in regions.iter_mut() {
        if *r != 0 && cells[find(&mut parent, *r) as usize] < min_cells {
            *r = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use threers_math::Rng;

    /// On random floors: every span gets a region; a region is one run per
    /// row over consecutive rows, each run overlapping the next (so it is
    /// connected); and it has no hole, checked by flooding everything that
    /// is not the region from outside its bounding box and finding nothing
    /// left over.
    #[test]
    fn regions_are_stacks_of_runs_without_holes() {
        let mut rng = Rng::new(3);
        for round in 0..60 {
            let (field, open) = OpenField::random(&mut rng, round % 9);
            let (w, d) = (field.width, field.depth);
            let (regions, count) = build_regions(&field, 0);
            let at = |x: usize, z: usize| field.column(x, z).next().map_or(0, |i| regions[i]);
            for z in 0..d {
                for x in 0..w {
                    assert_eq!(at(x, z) != 0, open[x + z * w]);
                }
            }
            for r in 1..count {
                let mut rows: Vec<(usize, usize, usize)> = Vec::new();
                for z in 0..d {
                    let xs: Vec<usize> = (0..w).filter(|&x| at(x, z) == r).collect();
                    if xs.is_empty() {
                        continue;
                    }
                    assert_eq!(
                        xs[xs.len() - 1] - xs[0] + 1,
                        xs.len(),
                        "region {r} has two runs in row {z}"
                    );
                    rows.push((z, xs[0], xs[xs.len() - 1]));
                }
                if rows.is_empty() {
                    continue;
                }
                for pair in rows.windows(2) {
                    assert_eq!(pair[1].0, pair[0].0 + 1, "region {r} skips a row");
                    assert!(
                        pair[1].1 <= pair[0].2 && pair[0].1 <= pair[1].2,
                        "region {r} is disconnected"
                    );
                }
                // Flood the complement on a grid one cell larger all round,
                // moving in eight directions (two parts of the complement
                // touching at a corner are not separated by the region,
                // whose cells there only touch at a corner too).
                let (pw, pd) = (w + 2, d + 2);
                let inside = |x: usize, z: usize| {
                    x >= 1 && z >= 1 && x <= w && z <= d && at(x - 1, z - 1) == r
                };
                let mut seen = vec![false; pw * pd];
                let mut stack = vec![(0usize, 0usize)];
                seen[0] = true;
                while let Some((x, z)) = stack.pop() {
                    for dz in -1i32..=1 {
                        for dx in -1i32..=1 {
                            let (nx, nz) = (x as i32 + dx, z as i32 + dz);
                            if nx < 0 || nz < 0 || nx >= pw as i32 || nz >= pd as i32 {
                                continue;
                            }
                            let (nx, nz) = (nx as usize, nz as usize);
                            if !seen[nx + nz * pw] && !inside(nx, nz) {
                                seen[nx + nz * pw] = true;
                                stack.push((nx, nz));
                            }
                        }
                    }
                }
                for z in 0..pd {
                    for x in 0..pw {
                        assert!(
                            seen[x + z * pw] || inside(x, z),
                            "region {r} encloses {x},{z}"
                        );
                    }
                }
            }
        }
    }

    /// A 3-cell patch walled off from a large floor goes when the minimum
    /// is 4 cells and stays when it is 3.
    #[test]
    fn small_islands_are_dropped() {
        let (w, d) = (10usize, 6usize);
        let mut open = vec![true; w * d];
        for z in 0..d {
            open[3 + z * w] = false;
        }
        for z in 1..d {
            for x in 0..3 {
                open[x + z * w] = false;
            }
        }
        let field = OpenField::flat(&open, w, d);
        let (regions, _) = build_regions(&field, 4);
        assert_eq!(regions.iter().filter(|&&r| r != 0).count(), 6 * 6);
        let (regions, _) = build_regions(&field, 3);
        assert_eq!(regions.iter().filter(|&&r| r != 0).count(), 6 * 6 + 3);
    }
}
