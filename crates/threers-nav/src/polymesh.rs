//! Turning outlines into convex polygons.
//!
//! Each outline is triangulated by clipping ears, in whole-number cell
//! coordinates so that every orientation test is exact, and the triangles
//! are then merged along their longest shared edges for as long as the
//! result stays convex and within the corner limit. Corners are shared
//! between regions by position, which is what lets the mesh find neighbours
//! by matching edges afterwards.

use crate::contour::Contour;
use std::collections::HashMap;

pub(crate) struct PolyMesh {
    /// `[x, height, z]` in cells.
    pub vertices: Vec<[i32; 3]>,
    /// Convex, counter-clockwise on the (x, z) plane as usually drawn: the
    /// inside is on the left of each edge.
    pub polygons: Vec<Vec<u32>>,
    /// Outlines that could not be triangulated. Zero unless an outline is
    /// degenerate.
    pub dropped: usize,
}

type P2 = [i64; 2];

fn cross(a: P2, b: P2, c: P2) -> i64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

/// Triangles of a simple counter-clockwise polygon, as indices into it, or
/// `None` if it is not one.
///
/// An ear is a corner that turns strictly left and whose triangle holds no
/// other corner, edges included: a corner lying on the cut would be left
/// stranded on the edge of a triangle, and corners in the middle of straight
/// edges are common here (they are where three regions meet). Of the ears
/// available the one with the shortest cut goes first, which avoids long
/// slivers.
fn triangulate(points: &[P2]) -> Option<Vec<[usize; 3]>> {
    let mut ring: Vec<usize> = (0..points.len()).collect();
    let mut triangles = Vec::with_capacity(points.len().saturating_sub(2));
    while ring.len() > 3 {
        let m = ring.len();
        let mut best: Option<(i64, usize)> = None;
        for k in 0..m {
            let (ia, ib, ic) = (ring[(k + m - 1) % m], ring[k], ring[(k + 1) % m]);
            let (a, b, c) = (points[ia], points[ib], points[ic]);
            if cross(a, b, c) <= 0 {
                continue;
            }
            let blocked = ring.iter().any(|&j| {
                let p = points[j];
                p != a
                    && p != b
                    && p != c
                    && cross(a, b, p) >= 0
                    && cross(b, c, p) >= 0
                    && cross(c, a, p) >= 0
            });
            if blocked {
                continue;
            }
            let cut = (c[0] - a[0]).pow(2) + (c[1] - a[1]).pow(2);
            if best.is_none_or(|(len, _)| cut < len) {
                best = Some((cut, k));
            }
        }
        let (_, k) = best?;
        triangles.push([ring[(k + m - 1) % m], ring[k], ring[(k + 1) % m]]);
        ring.remove(k);
    }
    if ring.len() == 3 && cross(points[ring[0]], points[ring[1]], points[ring[2]]) > 0 {
        triangles.push([ring[0], ring[1], ring[2]]);
        Some(triangles)
    } else {
        None
    }
}

/// Whether every corner of `other` is within `tolerance` cells, in height,
/// of the plane `polygon` lies in: the plane through its centre whose
/// normal is Newell's, the sum of the cross products of consecutive
/// corners, which is exact for a flat polygon and a fair average for one
/// that is nearly so.
fn coplanar(vertices: &[[i32; 3]], polygon: &[u32], other: &[u32], tolerance: f64) -> bool {
    let at = |v: u32| vertices[v as usize].map(|c| c as f64);
    let n = polygon.len();
    let (mut normal, mut centre) = ([0.0f64; 3], [0.0f64; 3]);
    for i in 0..n {
        let (p, q) = (at(polygon[i]), at(polygon[(i + 1) % n]));
        normal[0] += (p[1] - q[1]) * (p[2] + q[2]);
        normal[1] += (p[2] - q[2]) * (p[0] + q[0]);
        normal[2] += (p[0] - q[0]) * (p[1] + q[1]);
        for k in 0..3 {
            centre[k] += p[k] / n as f64;
        }
    }
    // Counter-clockwise on (x, z) has its normal pointing down the y axis;
    // only its not being level matters.
    if normal[1].abs() < 1e-9 {
        return false;
    }
    other.iter().all(|&v| {
        let p = at(v);
        let off = (0..3).map(|k| normal[k] * (p[k] - centre[k])).sum::<f64>() / normal[1];
        off.abs() <= tolerance
    })
}

/// Merges polygons that share an edge, longest shared edge first, while the
/// union is convex, has at most `max_verts` corners, and is flat to within
/// `flatness` cells of height (so that a polygon does not span the foot of
/// a ramp and report heights that are neither the floor's nor the ramp's).
/// A straight corner counts as convex.
fn merge_convex(
    vertices: &[[i32; 3]],
    mut polygons: Vec<Vec<u32>>,
    max_verts: usize,
    flatness: f64,
) -> Vec<Vec<u32>> {
    let at = |v: u32| -> P2 {
        [
            vertices[v as usize][0] as i64,
            vertices[v as usize][2] as i64,
        ]
    };
    loop {
        let mut edges: HashMap<(u32, u32), (usize, usize)> = HashMap::new();
        let mut best: Option<(i64, [usize; 4])> = None;
        for (pb, b) in polygons.iter().enumerate() {
            let nb = b.len();
            for eb in 0..nb {
                let (v, u) = (b[eb], b[(eb + 1) % nb]);
                // The earlier polygon ran this edge from u to v.
                if let Some(&(pa, ea)) = edges.get(&(u, v)) {
                    let a = &polygons[pa];
                    let na = a.len();
                    let convex = na + nb - 2 <= max_verts
                        && cross(at(a[(ea + na - 1) % na]), at(u), at(b[(eb + 2) % nb])) >= 0
                        && cross(at(b[(eb + nb - 1) % nb]), at(v), at(a[(ea + 2) % na])) >= 0
                        && coplanar(vertices, a, b, flatness)
                        && coplanar(vertices, b, a, flatness);
                    let (pu, pv) = (at(u), at(v));
                    let len = (pu[0] - pv[0]).pow(2) + (pu[1] - pv[1]).pow(2);
                    if convex && best.is_none_or(|(longest, _)| len > longest) {
                        best = Some((len, [pa, ea, pb, eb]));
                    }
                }
                edges.insert((v, u), (pb, eb));
            }
        }
        let Some((_, [pa, ea, pb, eb])) = best else {
            break;
        };
        let (a, b) = (&polygons[pa], &polygons[pb]);
        let (na, nb) = (a.len(), b.len());
        let mut merged = Vec::with_capacity(na + nb - 2);
        merged.extend((0..na).map(|i| a[(ea + 1 + i) % na]));
        merged.extend((0..nb - 2).map(|i| b[(eb + 2 + i) % nb]));
        polygons[pa] = merged;
        polygons.remove(pb);
    }
    polygons
}

/// The polygons of every outline. Corners at the same grid point whose
/// heights differ by no more than `weld_height` cells are one vertex.
pub(crate) fn build_polymesh(
    contours: &[Contour],
    max_verts: usize,
    weld_height: i32,
    flatness: f64,
) -> PolyMesh {
    let mut mesh = PolyMesh {
        vertices: Vec::new(),
        polygons: Vec::new(),
        dropped: 0,
    };
    let mut lookup: HashMap<(i32, i32), Vec<u32>> = HashMap::new();
    for contour in contours {
        // Clockwise to counter-clockwise, and no corner twice running.
        let mut points: Vec<[i32; 3]> = Vec::with_capacity(contour.points.len());
        for &p in contour.points.iter().rev() {
            if points.last().is_none_or(|q| q[0] != p[0] || q[2] != p[2]) {
                points.push(p);
            }
        }
        while points.len() > 1
            && points[0][0] == points[points.len() - 1][0]
            && points[0][2] == points[points.len() - 1][2]
        {
            points.pop();
        }
        let flat: Vec<P2> = points.iter().map(|p| [p[0] as i64, p[2] as i64]).collect();
        let Some(triangles) = (flat.len() >= 3).then(|| triangulate(&flat)).flatten() else {
            mesh.dropped += 1;
            continue;
        };
        let ids: Vec<u32> = points
            .iter()
            .map(|&p| {
                let here = lookup.entry((p[0], p[2])).or_default();
                match here
                    .iter()
                    .find(|&&v| (mesh.vertices[v as usize][1] - p[1]).abs() <= weld_height)
                {
                    Some(&v) => v,
                    None => {
                        mesh.vertices.push(p);
                        here.push(mesh.vertices.len() as u32 - 1);
                        mesh.vertices.len() as u32 - 1
                    }
                }
            })
            .collect();
        let triangles = triangles
            .iter()
            .map(|t| vec![ids[t[0]], ids[t[1]], ids[t[2]]])
            .collect();
        mesh.polygons
            .extend(merge_convex(&mesh.vertices, triangles, max_verts, flatness));
    }
    mesh
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compact::OpenField;
    use crate::contour::build_contours;
    use crate::region::build_regions;
    use threers_math::Rng;

    fn area2(mesh: &PolyMesh, polygon: &[u32]) -> i64 {
        let at = |v: u32| {
            [
                mesh.vertices[v as usize][0] as i64,
                mesh.vertices[v as usize][2] as i64,
            ]
        };
        (0..polygon.len())
            .map(|i| {
                let (p, q) = (at(polygon[i]), at(polygon[(i + 1) % polygon.len()]));
                p[0] * q[1] - q[0] * p[1]
            })
            .sum()
    }

    /// A comb: the triangulation of a shape with many reflex corners has
    /// n - 2 triangles, all counter-clockwise, adding up to the area.
    #[test]
    fn ear_clipping_a_comb() {
        let mut points: Vec<P2> = vec![[0, 0], [9, 0]];
        for tooth in (0..5).rev() {
            let x = tooth * 2;
            if tooth != 4 {
                points.push([x + 1, 1]);
            }
            points.extend([[x + 1, 5], [x, 5]]);
            if tooth != 0 {
                points.push([x, 1]);
            }
        }
        let triangles = triangulate(&points).expect("a simple polygon");
        assert_eq!(triangles.len(), points.len() - 2);
        let mut total = 0;
        for t in &triangles {
            let c = cross(points[t[0]], points[t[1]], points[t[2]]);
            assert!(c > 0);
            total += c;
        }
        let outline: i64 = (0..points.len())
            .map(|i| {
                let (p, q) = (points[i], points[(i + 1) % points.len()]);
                p[0] * q[1] - q[0] * p[1]
            })
            .sum();
        assert_eq!(total, outline);
        // A clockwise polygon has no ears.
        points.reverse();
        assert!(triangulate(&points).is_none());
    }

    /// On random floors of axis-aligned blocks, with no straightening
    /// error: the polygons are convex and within the corner limit, their
    /// areas add up to the number of open cells, and every polygon edge is
    /// either matched by the reverse edge of another polygon or has a
    /// blocked cell on its far side, read off the grid.
    #[test]
    fn polygons_tile_the_floor_and_meet_edge_to_edge() {
        let mut rng = Rng::new(21);
        for round in 0..60 {
            let (field, open) = OpenField::random(&mut rng, round % 9);
            let (w, d) = (field.width as i64, field.depth as i64);
            let (regions, count) = build_regions(&field, 0);
            let contours = build_contours(&field, &regions, count, 0.0, 1);
            let max_verts = 3 + round % 5;
            let mesh = build_polymesh(&contours, max_verts, 1, 1.0);
            assert_eq!(mesh.dropped, 0);
            let total: i64 = mesh.polygons.iter().map(|p| area2(&mesh, p)).sum();
            assert_eq!(total, 2 * open.iter().filter(|&&o| o).count() as i64);
            let at = |v: u32| {
                [
                    mesh.vertices[v as usize][0] as i64,
                    mesh.vertices[v as usize][2] as i64,
                ]
            };
            let mut directed = std::collections::HashSet::new();
            for p in &mesh.polygons {
                assert!(p.len() >= 3 && p.len() <= max_verts);
                for i in 0..p.len() {
                    let (a, b, c) = (at(p[i]), at(p[(i + 1) % p.len()]), at(p[(i + 2) % p.len()]));
                    assert!(cross(a, b, c) >= 0, "reflex corner");
                    assert!(
                        directed.insert((p[i], p[(i + 1) % p.len()])),
                        "edge used twice"
                    );
                }
            }
            let is_open =
                |x: i64, z: i64| x >= 0 && z >= 0 && x < w && z < d && open[(x + z * w) as usize];
            for &(u, v) in &directed {
                if directed.contains(&(v, u)) {
                    continue;
                }
                let (a, b) = (at(u), at(v));
                // Unmatched edges lie on cell sides; the inside is on the
                // left, so the cells along the right must all be blocked.
                assert!(
                    a[0] == b[0] || a[1] == b[1],
                    "an unmatched edge is not along the grid"
                );
                if a[1] == b[1] {
                    let z = if b[0] > a[0] { a[1] - 1 } else { a[1] };
                    assert!((a[0].min(b[0])..a[0].max(b[0])).all(|x| !is_open(x, z)));
                } else {
                    let x = if b[1] > a[1] { a[0] } else { a[0] - 1 };
                    assert!((a[1].min(b[1])..a[1].max(b[1])).all(|z| !is_open(x, z)));
                }
            }
        }
    }

    /// Round and slanted holes, straightened with an error allowed: every
    /// outline still triangulates, and the polygons joined edge to edge
    /// fall into exactly as many pieces as the open cells do joined side
    /// to side. Straightening may give up ground but never cuts a way
    /// through.
    #[test]
    fn straightening_keeps_everything_connected() {
        let mut rng = Rng::new(33);
        for round in 0..40 {
            let (w, d) = (40usize, 36usize);
            let mut open = vec![true; w * d];
            for _ in 0..1 + round % 5 {
                let (cx, cz, r) = (
                    rng.range(0.0, w as f32),
                    rng.range(0.0, d as f32),
                    rng.range(2.0, 9.0),
                );
                let slant = rng.range(-1.0, 1.0);
                for z in 0..d {
                    for x in 0..w {
                        let (px, pz) = (x as f32 + 0.5 - cx, z as f32 + 0.5 - cz);
                        let hit = if round % 2 == 0 {
                            px * px + pz * pz < r * r
                        } else {
                            (px + slant * pz).abs() < r * 0.4 && pz.abs() < r
                        };
                        open[x + z * w] &= !hit;
                    }
                }
            }
            let field = OpenField::flat(&open, w, d);
            let (regions, count) = build_regions(&field, 0);
            let contours =
                build_contours(&field, &regions, count, [0.5, 1.0, 1.5, 3.0][round % 4], 1);
            let mesh = build_polymesh(&contours, 6, 1, 1.0);
            assert_eq!(mesh.dropped, 0);

            fn find(parent: &mut [usize], mut i: usize) -> usize {
                while parent[i] != i {
                    parent[i] = parent[parent[i]];
                    i = parent[i];
                }
                i
            }
            // Pieces of the polygon graph.
            let mut parent: Vec<usize> = (0..mesh.polygons.len()).collect();
            let mut edges = std::collections::HashMap::new();
            for (p, polygon) in mesh.polygons.iter().enumerate() {
                for i in 0..polygon.len() {
                    let (u, v) = (polygon[i], polygon[(i + 1) % polygon.len()]);
                    assert!(
                        cross(
                            [
                                mesh.vertices[u as usize][0] as i64,
                                mesh.vertices[u as usize][2] as i64
                            ],
                            [
                                mesh.vertices[v as usize][0] as i64,
                                mesh.vertices[v as usize][2] as i64
                            ],
                            {
                                let t = polygon[(i + 2) % polygon.len()] as usize;
                                [mesh.vertices[t][0] as i64, mesh.vertices[t][2] as i64]
                            }
                        ) >= 0
                    );
                    assert!(edges.insert((u, v), p).is_none(), "edge used twice");
                }
            }
            for (&(u, v), &p) in &edges {
                if let Some(&q) = edges.get(&(v, u)) {
                    let (a, b) = (find(&mut parent, p), find(&mut parent, q));
                    parent[a] = b;
                }
            }
            let polygon_pieces = (0..parent.len())
                .filter(|&i| find(&mut parent, i) == i)
                .count();
            // Pieces of the cell graph.
            let mut parent: Vec<usize> = (0..w * d).collect();
            for z in 0..d {
                for x in 0..w {
                    for (nx, nz) in [(x + 1, z), (x, z + 1)] {
                        if nx < w && nz < d && open[x + z * w] && open[nx + nz * w] {
                            let (a, b) =
                                (find(&mut parent, x + z * w), find(&mut parent, nx + nz * w));
                            parent[a] = b;
                        }
                    }
                }
            }
            let cell_pieces = (0..w * d)
                .filter(|&i| open[i] && find(&mut parent, i) == i)
                .count();
            assert_eq!(polygon_pieces, cell_pieces, "round {round}");
        }
    }
}
