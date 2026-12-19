//! Tests of the simplifier's guarantees, each on a mesh small enough to
//! reason about by hand.

use super::*;
use crate::adjacency::edge_key;

fn grid(n: usize, height: impl Fn(f64, f64) -> f64) -> (Vec<P3>, Vec<[u32; 3]>) {
    let mut pos = Vec::new();
    for j in 0..=n {
        for i in 0..=n {
            let (x, y) = (i as f64, j as f64);
            pos.push([x, y, height(x, y)]);
        }
    }
    let mut tris = Vec::new();
    let at = |i: usize, j: usize| (j * (n + 1) + i) as u32;
    for j in 0..n {
        for i in 0..n {
            tris.push([at(i, j), at(i + 1, j), at(i + 1, j + 1)]);
            tris.push([at(i, j), at(i + 1, j + 1), at(i, j + 1)]);
        }
    }
    (pos, tris)
}

fn edge_counts(tris: &[[u32; 3]]) -> Vec<(u64, usize)> {
    let sorted = sorted_sides(tris, |i| i as u32);
    let mut out = Vec::new();
    for_each_edge(&sorted, |k, run| out.push((k, run.len())));
    out
}

fn area(pos: &[P3], tris: &[[u32; 3]]) -> f64 {
    tris.iter()
        .map(|t| {
            0.5 * len(cross(
                sub(pos[t[1] as usize], pos[t[0] as usize]),
                sub(pos[t[2] as usize], pos[t[0] as usize]),
            ))
        })
        .sum()
}

/// A flat square can lose any number of inner vertices and stay the same
/// square: same area, same outline, no triangle upside down.
#[test]
fn flat_grid_keeps_its_area_and_outline() {
    let (pos, tris) = grid(10, |_, _| 0.0);
    let mut locked = vec![false; pos.len()];
    for (i, p) in pos.iter().enumerate() {
        locked[i] = p[0] == 0.0 || p[1] == 0.0 || p[0] == 10.0 || p[1] == 10.0;
    }
    let out = simplify(&pos, &tris, &tris, &locked, 0);
    // 40 rim vertices, all locked, cannot be triangulated with fewer
    // than 38 triangles. Greedy collapsing may strand an inner vertex or
    // two (each costs two triangles) but no more than that.
    assert!(
        (38..=42).contains(&out.positions.len()),
        "{} triangles",
        out.positions.len()
    );
    assert!((area(&pos, &out.positions) - 100.0).abs() < 1e-9);
    for t in &out.positions {
        let n = cross(
            sub(pos[t[1] as usize], pos[t[0] as usize]),
            sub(pos[t[2] as usize], pos[t[0] as usize]),
        );
        assert!(n[2] > 0.0);
    }
    let before: Vec<u64> = edge_counts(&tris)
        .into_iter()
        .filter(|e| e.1 == 1)
        .map(|e| e.0)
        .collect();
    let after: Vec<u64> = edge_counts(&out.positions)
        .into_iter()
        .filter(|e| e.1 == 1)
        .map(|e| e.0)
        .collect();
    assert_eq!(before, after);
}

/// With nothing locked the outline may simplify too, but only along
/// itself. Down to two triangles every collapse on a flat square is
/// free, so that is where it must get to with the four corners, the
/// area and the outline intact — a corner only goes when a target below
/// that forces it.
#[test]
fn free_boundary_slides_but_does_not_shrink() {
    let (pos, tris) = grid(8, |_, _| 0.0);
    let out = simplify(&pos, &tris, &tris, &vec![false; pos.len()], 2);
    assert_eq!(out.positions.len(), 2);
    assert!((area(&pos, &out.positions) - 64.0).abs() < 1e-9);
    assert!(edge_counts(&out.positions).iter().all(|e| e.1 <= 2));
}

/// The target is respected, and a locked rim is still exactly there.
#[test]
fn stops_at_the_target_with_the_rim_intact() {
    let (pos, tris) = grid(12, |x, y| (0.7 * x).sin() + (0.5 * y).cos());
    let mut locked = vec![false; pos.len()];
    for (i, p) in pos.iter().enumerate() {
        locked[i] = p[0] == 0.0 || p[1] == 0.0 || p[0] == 12.0 || p[1] == 12.0;
    }
    let out = simplify(&pos, &tris, &tris, &locked, tris.len() / 2);
    assert!(out.positions.len() <= tris.len() / 2 && out.positions.len() >= tris.len() / 2 - 1);
    let rim = |list: &[[u32; 3]]| -> Vec<u64> {
        edge_counts(list)
            .into_iter()
            .filter(|e| e.1 == 1)
            .map(|e| e.0)
            .collect()
    };
    assert_eq!(rim(&tris), rim(&out.positions));
    assert!(edge_counts(&out.positions).iter().all(|e| e.1 <= 2));
}

/// A tetrahedron is the smallest closed surface. Every collapse on it
/// breaks the link condition, so it must come back untouched.
#[test]
fn a_tetrahedron_cannot_be_simplified() {
    let pos = [
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
    ];
    let tris = [[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]];
    let out = simplify(&pos, &tris, &tris, &[false; 4], 0);
    assert_eq!(out.positions.len(), 4);
}

/// An octahedron's vertices each have four neighbours; collapsing an
/// edge leaves a closed surface only if the link condition is honoured.
/// Whatever is left must still be closed: every edge with two triangles.
#[test]
fn closed_surfaces_stay_closed() {
    let pos = [
        [1.0, 0.0, 0.0],
        [-1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, -1.0, 0.0],
        [0.0, 0.0, 1.0],
        [0.0, 0.0, -1.0],
    ];
    let tris = [
        [0, 2, 4],
        [2, 1, 4],
        [1, 3, 4],
        [3, 0, 4],
        [2, 0, 5],
        [1, 2, 5],
        [3, 1, 5],
        [0, 3, 5],
    ];
    let out = simplify(&pos, &tris, &tris, &[false; 6], 0);
    assert!(out.positions.len() >= 4);
    assert!(edge_counts(&out.positions).iter().all(|e| e.1 == 2));
}

/// Two wedges at every position along a line down the middle of a grid
/// make a seam. After simplifying, each triangle must still use the
/// wedges of its own side, and the seam must still be a straight run of
/// edges from one end to the other.
#[test]
fn seams_keep_their_sides() {
    let n = 8;
    let (pos, tp) = grid(n, |_, _| 0.0);
    // Wedge ids: the position id on the left of x = 4 and on it; the
    // position id plus an offset for triangles to the right of it.
    let offset = pos.len() as u32;
    let tw: Vec<[u32; 3]> = tp
        .iter()
        .map(|t| {
            let cx: f64 = t.iter().map(|&v| pos[v as usize][0]).sum::<f64>() / 3.0;
            if cx > 4.0 {
                [t[0] + offset, t[1] + offset, t[2] + offset]
            } else {
                *t
            }
        })
        .collect();
    // Four triangles is the fewest that keep both the outline and the
    // seam: two on each side.
    let out = simplify(&pos, &tp, &tw, &vec![false; pos.len()], 4);
    assert!(
        out.positions.len() <= 8,
        "{} triangles",
        out.positions.len()
    );
    let mut seam = Vec::new();
    for (p, w) in out.positions.iter().zip(&out.wedges) {
        let cx: f64 = p.iter().map(|&v| pos[v as usize][0]).sum::<f64>() / 3.0;
        for k in 0..3 {
            assert_eq!(
                w[k],
                if cx > 4.0 { p[k] + offset } else { p[k] },
                "a triangle took a wedge from across the seam"
            );
            let (a, b) = (p[k], p[(k + 1) % 3]);
            if pos[a as usize][0] == 4.0 && pos[b as usize][0] == 4.0 {
                seam.push(edge_key(a, b));
            }
        }
    }
    // Each seam edge is seen from both sides.
    seam.sort_unstable();
    seam.dedup();
    let length: f64 = seam
        .iter()
        .map(|k| (pos[(k >> 32) as usize][1] - pos[(k & 0xffff_ffff) as usize][1]).abs())
        .sum();
    assert!(
        (length - n as f64).abs() < 1e-9,
        "the seam no longer spans the grid"
    );
    assert!((area(&pos, &out.positions) - (n * n) as f64).abs() < 1e-9);
}

/// Lock a random third of a bumpy grid's vertices, simplify as far as it
/// will go, and look at every edge that joins two locked vertices
/// afterwards: each must have been there before. (And as always: locked
/// vertices all survive, no edge has more than two triangles.)
#[test]
fn no_new_edge_joins_two_locked_vertices() {
    let mut rng = threers_math::Rng::new(13);
    for round in 0..20 {
        let n = 9;
        let (pos, tris) = grid(n, |x, y| {
            0.4 * ((1.3 * x + round as f64).sin() + (0.9 * y).cos())
        });
        let locked: Vec<bool> = (0..pos.len()).map(|_| rng.chance(0.35)).collect();
        let out = simplify(&pos, &tris, &tris, &locked, 0);
        assert!(out.positions.len() < tris.len(), "nothing was simplified");
        let before: Vec<u64> = edge_counts(&tris).into_iter().map(|e| e.0).collect();
        let mut used = vec![false; pos.len()];
        for (key, count) in edge_counts(&out.positions) {
            assert!(count <= 2);
            let (a, b) = ((key >> 32) as usize, (key & 0xffff_ffff) as usize);
            used[a] = true;
            used[b] = true;
            if locked[a] && locked[b] {
                assert!(
                    before.binary_search(&key).is_ok(),
                    "round {round}: a new edge between locked vertices"
                );
            }
        }
        for v in 0..pos.len() {
            assert!(
                !locked[v] || used[v],
                "round {round}: a locked vertex is gone"
            );
        }
    }
}

/// Three triangles on one edge: its two ends are not ordinary surface
/// and must be left alone.
#[test]
fn crowded_edges_are_left_alone() {
    let pos = [
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.5, 1.0, 0.0],
        [0.5, -1.0, 0.0],
        [0.5, 0.0, 1.0],
    ];
    let tris = [[0, 1, 2], [1, 0, 3], [0, 1, 4]];
    let out = simplify(&pos, &tris, &tris, &[false; 5], 0);
    assert_eq!(out.positions.len(), 3);
}
