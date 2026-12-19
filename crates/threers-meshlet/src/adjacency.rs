//! Which triangles share which edges, found by sorting.
//!
//! Every use of adjacency in the build — growing a meshlet across an edge,
//! finding the open boundary, counting the edges two meshlets have in common
//! — comes down to the same list: one entry per triangle side, keyed by the
//! two position ids at its ends, sorted so that the sides of one edge sit
//! next to each other.

/// "No triangle", "no group", "no meshlet": the all-ones index.
pub(crate) const NONE: u32 = u32::MAX;

/// An undirected edge between two position ids, as one sortable number.
#[inline]
pub(crate) fn edge_key(a: u32, b: u32) -> u64 {
    let (lo, hi) = if a < b { (a, b) } else { (b, a) };
    ((lo as u64) << 32) | hi as u64
}

/// The three sides of a triangle, side `k` running from corner `k` to the next.
#[inline]
pub(crate) fn sides(t: [u32; 3]) -> [u64; 3] {
    [
        edge_key(t[0], t[1]),
        edge_key(t[1], t[2]),
        edge_key(t[2], t[0]),
    ]
}

/// Every side of every triangle as `(edge, owner)`, sorted. `owner` is
/// whatever the caller wants to learn about an edge's sides: the triangle
/// itself, or the meshlet it belongs to.
pub(crate) fn sorted_sides(tris: &[[u32; 3]], owner: impl Fn(usize) -> u32) -> Vec<(u64, u32)> {
    let mut list = Vec::with_capacity(tris.len() * 3);
    for (i, t) in tris.iter().enumerate() {
        let o = owner(i);
        for k in sides(*t) {
            list.push((k, o));
        }
    }
    list.sort_unstable();
    list
}

/// Calls `f` with each run of entries that share an edge.
pub(crate) fn for_each_edge(sorted: &[(u64, u32)], mut f: impl FnMut(u64, &[(u64, u32)])) {
    let mut i = 0;
    while i < sorted.len() {
        let mut j = i + 1;
        while j < sorted.len() && sorted[j].0 == sorted[i].0 {
            j += 1;
        }
        f(sorted[i].0, &sorted[i..j]);
        i = j;
    }
}

/// For each triangle, the triangle across each of its three sides, or
/// [`NONE`] where the side is open or more than two triangles meet (an edge
/// like that has no one "other side" to grow across).
pub(crate) fn triangle_neighbours(tris: &[[u32; 3]]) -> Vec<[u32; 3]> {
    let mut out = vec![[NONE; 3]; tris.len()];
    let sorted = sorted_sides(tris, |i| i as u32);
    for_each_edge(&sorted, |key, run| {
        if run.len() != 2 {
            return;
        }
        let (a, b) = (run[0].1, run[1].1);
        for (me, other) in [(a, b), (b, a)] {
            for (k, side) in sides(tris[me as usize]).into_iter().enumerate() {
                if side == key {
                    out[me as usize][k] = other;
                }
            }
        }
    });
    out
}

/// Marks the position ids that lie on an edge only one triangle uses.
pub(crate) fn open_boundary(tris: &[[u32; 3]], pos_count: usize) -> Vec<bool> {
    let mut on = vec![false; pos_count];
    let sorted = sorted_sides(tris, |i| i as u32);
    for_each_edge(&sorted, |key, run| {
        if run.len() == 1 {
            on[(key >> 32) as usize] = true;
            on[(key & 0xffff_ffff) as usize] = true;
        }
    });
    on
}
