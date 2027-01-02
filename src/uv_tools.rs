//! A UV map worked on by hand: its islands found, one relaxed, and the
//! texels a unit of surface gets measured and set.
//!
//! Unwrapping ([`geometry_nodes::uv`](crate::geometry_nodes::uv)) makes a
//! map from nothing. These work on the map a mesh has: the one that came
//! with a model, or an unwrap to be mended. An island is the triangles
//! that share UV vertices; a seam is where the mesh's vertices are doubled.
//!
//! ```
//! use threers::uv_tools::{islands, relax, set_texel_density, texel_density, Relax};
//! use threers::SphereGeometry;
//!
//! let mut ball = SphereGeometry::new(1.0, 24, 16);
//! let all = islands(&ball)?;
//! // The sphere's own map squeezes the poles; relaxed, it is stretched
//! // less, at the same size.
//! let before = threers::uv_tools::stretch(&ball, &all[0])?;
//! relax(&mut ball, &all[0], &Relax::default())?;
//! assert!(threers::uv_tools::stretch(&ball, &all[0])? < before);
//! // 512 texels a unit on a 2048 texture, whatever it was.
//! set_texel_density(&mut ball, &all, 512.0, 2048.0)?;
//! assert!((texel_density(&ball, &all[0], 2048.0)? - 512.0).abs() < 0.5);
//! # Ok::<(), threers::uv_tools::UvError>(())
//! ```

use crate::core::{BufferAttribute, BufferGeometry};
use crate::math::Vector3;
use std::collections::HashMap;

/// What a UV tool could not do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UvError(pub String);

impl std::fmt::Display for UvError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for UvError {}

fn fail<T>(m: impl Into<String>) -> Result<T, UvError> {
    Err(UvError(m.into()))
}

/// The triangles of one piece of a UV map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Island {
    pub triangles: Vec<usize>,
}

/// A mesh's places and UVs, with its vertices made one where triangles
/// share an edge that is the same in both at both its ends: a mesh
/// without an index still has islands, and one whose vertices are doubled
/// for its normals alone is not cut there. Vertices that only touch at a
/// corner stay apart, as a box's sides do.
struct Map {
    at: Vec<Vector3>,
    uv: Vec<[f64; 2]>,
    /// Each of the mesh's vertices as one of `uv`'s.
    of: Vec<usize>,
    tris: Vec<[usize; 3]>,
}

impl Map {
    fn new(g: &BufferGeometry) -> Result<Map, UvError> {
        let Some(places) = g.positions() else {
            return fail("the mesh has no positions");
        };
        let places: Vec<Vector3> = places.collect();
        let uv = match g.get_attribute("uv") {
            Some(uv) if uv.item_size == 2 && uv.count() == places.len() => &uv.array,
            Some(_) => return fail("the mesh's uv is not two numbers a vertex"),
            None => return fail("the mesh has no uv"),
        };
        // Each vertex as what it looks like: those alike in place and uv
        // share a number.
        let mut look = Vec::with_capacity(places.len());
        let mut seen: HashMap<[u32; 5], usize> = HashMap::new();
        for (i, p) in places.iter().enumerate() {
            let (u, v) = (uv[2 * i], uv[2 * i + 1]);
            if !(p.length_sq().is_finite() && u.is_finite() && v.is_finite()) {
                return fail("the mesh has a position or a uv that is not finite");
            }
            // Zero and minus zero are one place.
            let key = [p.x, p.y, p.z, u, v].map(|c| (c + 0.0).to_bits());
            let next = seen.len();
            look.push(*seen.entry(key).or_insert(next));
        }
        let mut corners = Vec::with_capacity(g.triangle_count());
        for t in 0..g.triangle_count() {
            let tri = g.triangle(t).map(|v| v as usize);
            if tri.iter().any(|&v| v >= places.len()) {
                return fail("the mesh's index points past its vertices");
            }
            corners.push(tri);
        }
        // Triangles joined across the edges they share.
        let mut piece: Vec<usize> = (0..corners.len()).collect();
        fn find(p: &mut [usize], mut i: usize) -> usize {
            while p[i] != i {
                p[i] = p[p[i]];
                i = p[i];
            }
            i
        }
        let mut edges: HashMap<(usize, usize), usize> = HashMap::new();
        for (t, tri) in corners.iter().enumerate() {
            for k in 0..3 {
                let (a, b) = (look[tri[k]], look[tri[(k + 1) % 3]]);
                let other = *edges.entry((a.min(b), a.max(b))).or_insert(t);
                let (x, y) = (find(&mut piece, other), find(&mut piece, t));
                piece[y] = x;
            }
        }
        // And vertices made one within each piece, never across two.
        let (mut at, mut uvs) = (Vec::new(), Vec::new());
        let mut of = vec![usize::MAX; places.len()];
        let mut made: HashMap<(usize, usize), usize> = HashMap::new();
        let mut tris = Vec::with_capacity(corners.len());
        for (t, tri) in corners.iter().enumerate() {
            let root = find(&mut piece, t);
            tris.push(tri.map(|v| {
                let n = *made.entry((look[v], root)).or_insert_with(|| {
                    at.push(places[v]);
                    uvs.push([uv[2 * v] as f64, uv[2 * v + 1] as f64]);
                    at.len() - 1
                });
                of[v] = n;
                n
            }));
        }
        Ok(Map {
            at,
            uv: uvs,
            of,
            tris,
        })
    }

    fn check(&self, island: &Island) -> Result<(), UvError> {
        if island.triangles.iter().any(|&t| t >= self.tris.len()) {
            return fail("the island has a triangle the mesh does not");
        }
        Ok(())
    }

    /// Writes the UVs back to the mesh's own vertices.
    fn write(&self, g: &mut BufferGeometry) {
        // A vertex no triangle uses keeps the uv it had.
        let mut flat = g
            .get_attribute("uv")
            .map_or(Vec::new(), |a| a.array.clone());
        for (i, &v) in self.of.iter().enumerate() {
            if v != usize::MAX {
                flat[2 * i] = self.uv[v][0] as f32;
                flat[2 * i + 1] = self.uv[v][1] as f32;
            }
        }
        g.set_attribute("uv", BufferAttribute::new(flat, 2));
    }

    /// An island's area on the surface and in the map.
    fn areas(&self, island: &Island) -> (f64, f64) {
        let (mut world, mut map) = (0.0, 0.0);
        for &t in &island.triangles {
            let [a, b, c] = self.tris[t];
            world += (self.at[b] - self.at[a])
                .cross(self.at[c] - self.at[a])
                .length() as f64
                / 2.0;
            let (p, q, r) = (self.uv[a], self.uv[b], self.uv[c]);
            map += ((q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0])).abs() / 2.0;
        }
        (world, map)
    }

    /// A triangle laid flat at its true size: its corners in a plane.
    fn flat(&self, t: usize) -> [[f64; 2]; 3] {
        let [a, b, c] = self.tris[t];
        let (e, f) = (self.at[b] - self.at[a], self.at[c] - self.at[a]);
        let len = e.length() as f64;
        if len <= 0.0 {
            return [[0.0; 2]; 3];
        }
        let along = e.dot(f) as f64 / len;
        let up = e.cross(f).length() as f64 / len;
        [[0.0, 0.0], [len, 0.0], [along, up]]
    }
}

/// The islands of a mesh's UV map: triangles that share a vertex are of
/// one island. Largest first.
pub fn islands(geometry: &BufferGeometry) -> Result<Vec<Island>, UvError> {
    let map = Map::new(geometry)?;
    let mut parent: Vec<usize> = (0..map.at.len()).collect();
    fn find(p: &mut [usize], mut i: usize) -> usize {
        while p[i] != i {
            p[i] = p[p[i]];
            i = p[i];
        }
        i
    }
    for t in &map.tris {
        let a = find(&mut parent, t[0]);
        for &v in &t[1..] {
            let b = find(&mut parent, v);
            parent[b] = a;
        }
    }
    let mut by_root: HashMap<usize, Vec<usize>> = HashMap::new();
    for (t, tri) in map.tris.iter().enumerate() {
        by_root
            .entry(find(&mut parent, tri[0]))
            .or_default()
            .push(t);
    }
    let mut out: Vec<Island> = (by_root.into_values())
        .map(|triangles| Island { triangles })
        .collect();
    out.sort_by(|a, b| {
        (b.triangles.len(), a.triangles[0]).cmp(&(a.triangles.len(), b.triangles[0]))
    });
    Ok(out)
}

/// How many texels a unit of the surface gets along a line, for a square
/// texture `texture_size` texels on a side: the root of the island's area
/// in the map over its area on the surface, times the size.
pub fn texel_density(
    geometry: &BufferGeometry,
    island: &Island,
    texture_size: f32,
) -> Result<f32, UvError> {
    let map = Map::new(geometry)?;
    map.check(island)?;
    let (world, uv) = map.areas(island);
    if world <= 0.0 {
        return fail("the island has no area");
    }
    Ok(((uv / world).sqrt() * texture_size as f64) as f32)
}

/// Scales each island, about the middle of its box, so that it has
/// `density` texels to a unit of surface on a texture of `texture_size`:
/// every part of a model, or every model of a scene, as sharp as the next.
/// Islands of no area are left. They may then overlap, or leave the unit
/// square: pack them again
/// ([`pack_islands`](crate::geometry_nodes::uv::pack_islands)).
pub fn set_texel_density(
    geometry: &mut BufferGeometry,
    islands: &[Island],
    density: f32,
    texture_size: f32,
) -> Result<(), UvError> {
    if !(density > 0.0 && texture_size > 0.0 && (density / texture_size).is_finite()) {
        return fail("a density and a texture size are more than nothing");
    }
    let mut map = Map::new(geometry)?;
    for island in islands {
        map.check(island)?;
        let (world, uv) = map.areas(island);
        if world <= 0.0 || uv <= 0.0 {
            continue;
        }
        let by = (density / texture_size) as f64 / (uv / world).sqrt();
        let mut verts: Vec<usize> = (island.triangles.iter())
            .flat_map(|&t| map.tris[t])
            .collect();
        verts.sort();
        verts.dedup();
        let mut lo = [f64::INFINITY; 2];
        let mut hi = [f64::NEG_INFINITY; 2];
        for &v in &verts {
            for k in 0..2 {
                lo[k] = lo[k].min(map.uv[v][k]);
                hi[k] = hi[k].max(map.uv[v][k]);
            }
        }
        for &v in &verts {
            for k in 0..2 {
                let mid = (lo[k] + hi[k]) / 2.0;
                map.uv[v][k] = mid + (map.uv[v][k] - mid) * by;
            }
        }
    }
    map.write(geometry);
    Ok(())
}

/// How far an island's map is from the surface's own shape, at the
/// island's size: 0 for a map that only moves, turns and scales it, and
/// about the square of the share by which lengths are wrong otherwise
/// (0.01 where they are a tenth out). Averaged over the surface.
pub fn stretch(geometry: &BufferGeometry, island: &Island) -> Result<f32, UvError> {
    let map = Map::new(geometry)?;
    map.check(island)?;
    let (world, uv) = map.areas(island);
    if world <= 0.0 || uv <= 0.0 {
        return fail("the island has no area");
    }
    let scale = (uv / world).sqrt();
    let mut sum = 0.0;
    for &t in &island.triangles {
        let x = map.flat(t);
        let u = map.tris[t].map(|v| map.uv[v]);
        // The map of the flat triangle to its UVs, as a matrix.
        let (p, q) = ([x[1][0], x[1][1]], [x[2][0], x[2][1]]);
        let det = p[0] * q[1] - p[1] * q[0];
        if det.abs() < 1e-300 {
            continue;
        }
        let (du, dv) = (
            [u[1][0] - u[0][0], u[1][1] - u[0][1]],
            [u[2][0] - u[0][0], u[2][1] - u[0][1]],
        );
        let m = [
            (du[0] * q[1] - dv[0] * p[1]) / det,
            (dv[0] * p[0] - du[0] * q[0]) / det,
            (du[1] * q[1] - dv[1] * p[1]) / det,
            (dv[1] * p[0] - du[1] * q[0]) / det,
        ];
        // Its two stretches.
        let (e, f) = ((m[0] + m[3]) / 2.0, (m[0] - m[3]) / 2.0);
        let (g, h) = ((m[2] + m[1]) / 2.0, (m[2] - m[1]) / 2.0);
        let (big, small) = (e.hypot(h) + f.hypot(g), (e.hypot(h) - f.hypot(g)).abs());
        sum += det.abs() / 2.0 * ((big / scale - 1.0).powi(2) + (small / scale - 1.0).powi(2));
    }
    Ok((sum / world) as f32)
}

/// How an island is relaxed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Relax {
    /// How many times over. Each makes it better; ten is most of the way.
    pub rounds: usize,
    /// Keeps the island's outline where it is and moves only what is
    /// inside: for an island already fitted to its neighbours or to a
    /// painted texture's edge.
    pub pin_border: bool,
}

impl Default for Relax {
    fn default() -> Self {
        Relax {
            rounds: 10,
            pin_border: false,
        }
    }
}

/// Relaxes an island: moves its UVs so that each triangle is as nearly
/// its own shape on the surface as a flat map allows, at the size the
/// island has. Where a map has been pulled about, or was projected from
/// one side, texture stops smearing. (As rigid as possible, Liu et al.
/// 2008: each triangle's best turn is found, then all vertices placed to
/// agree with them, in turn.) The outline moves too, unless
/// [`pin_border`](Relax::pin_border); what is folded over unfolds. It
/// starts from the map there is, so one that is badly tangled may stay so:
/// unwrap that afresh.
pub fn relax(geometry: &mut BufferGeometry, island: &Island, how: &Relax) -> Result<(), UvError> {
    let mut map = Map::new(geometry)?;
    map.check(island)?;
    let (world, uv_area) = map.areas(island);
    if world <= 0.0 || uv_area <= 0.0 {
        return fail("the island has no area");
    }
    let scale = (uv_area / world).sqrt();
    // The island's vertices, numbered from 0.
    let mut local: HashMap<usize, usize> = HashMap::new();
    let mut verts = Vec::new();
    let tris: Vec<[usize; 3]> = (island.triangles.iter())
        .map(|&t| {
            map.tris[t].map(|v| {
                *local.entry(v).or_insert_with(|| {
                    verts.push(v);
                    verts.len() - 1
                })
            })
        })
        .collect();
    let n = verts.len();
    // Each triangle flat at the island's size, and the weight of each of
    // its edges: the cotangent of the angle across from it.
    let mut flat = Vec::with_capacity(tris.len());
    let mut cot = Vec::with_capacity(tris.len());
    for &t in &island.triangles {
        let x = map.flat(t).map(|p| [p[0] * scale, p[1] * scale]);
        let mut w = [0.0f64; 3];
        for (k, w) in w.iter_mut().enumerate() {
            // Edge k runs from corner k to k+1, across from corner k+2.
            let (a, b, c) = (x[k], x[(k + 1) % 3], x[(k + 2) % 3]);
            let (p, q) = ([a[0] - c[0], a[1] - c[1]], [b[0] - c[0], b[1] - c[1]]);
            let cross = (p[0] * q[1] - p[1] * q[0]).abs();
            let c = if cross > 1e-300 {
                (p[0] * q[0] + p[1] * q[1]) / cross
            } else {
                0.0
            };
            // A wide angle would pull the wrong way and leave no answer.
            *w = c.clamp(1e-4, 1e4);
        }
        flat.push(x);
        cot.push(w);
    }
    // What is held: the outline, or else one vertex, to say where it all is.
    let mut held = vec![false; n];
    if how.pin_border {
        let mut uses: HashMap<(usize, usize), u32> = HashMap::new();
        for t in &tris {
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                *uses.entry((a.min(b), a.max(b))).or_insert(0) += 1;
            }
        }
        for ((a, b), count) in uses {
            if count == 1 {
                (held[a], held[b]) = (true, true);
            }
        }
    } else {
        held[0] = true;
    }
    let mut diag = vec![0.0f64; n];
    for (t, w) in tris.iter().zip(&cot) {
        for k in 0..3 {
            diag[t[k]] += w[k];
            diag[t[(k + 1) % 3]] += w[k];
        }
    }
    let mut uv: Vec<[f64; 2]> = verts.iter().map(|&v| map.uv[v]).collect();
    // The Laplacian times `x`, over the vertices that are free.
    let apply = |x: &[[f64; 2]], out: &mut [[f64; 2]]| {
        out.iter_mut().for_each(|o| *o = [0.0; 2]);
        for (t, w) in tris.iter().zip(&cot) {
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                for c in 0..2 {
                    let d = w[k] * (x[a][c] - x[b][c]);
                    out[a][c] += d;
                    out[b][c] -= d;
                }
            }
        }
        for (o, &h) in out.iter_mut().zip(&held) {
            if h {
                *o = [0.0; 2];
            }
        }
    };
    let dot = |a: &[[f64; 2]], b: &[[f64; 2]]| -> f64 {
        a.iter()
            .zip(b)
            .map(|(a, b)| a[0] * b[0] + a[1] * b[1])
            .sum()
    };
    for _ in 0..how.rounds {
        // Each triangle's best turn from flat to where it is, then what
        // every edge would be were each triangle only turned.
        let mut rhs = vec![[0.0f64; 2]; n];
        for ((t, w), x) in tris.iter().zip(&cot).zip(&flat) {
            let (mut c, mut s) = (0.0, 0.0);
            for k in 0..3 {
                let (a, b) = (k, (k + 1) % 3);
                let e = [x[a][0] - x[b][0], x[a][1] - x[b][1]];
                let f = [uv[t[a]][0] - uv[t[b]][0], uv[t[a]][1] - uv[t[b]][1]];
                c += w[k] * (e[0] * f[0] + e[1] * f[1]);
                s += w[k] * (e[0] * f[1] - e[1] * f[0]);
            }
            let len = c.hypot(s);
            let (c, s) = if len > 1e-300 {
                (c / len, s / len)
            } else {
                (1.0, 0.0)
            };
            for k in 0..3 {
                let (a, b) = (k, (k + 1) % 3);
                let e = [x[a][0] - x[b][0], x[a][1] - x[b][1]];
                let turned = [c * e[0] - s * e[1], s * e[0] + c * e[1]];
                for d in 0..2 {
                    rhs[t[a]][d] += w[k] * turned[d];
                    rhs[t[b]][d] -= w[k] * turned[d];
                }
            }
        }
        // Conjugate gradients from where it is: the held stay, having no
        // residual and no step.
        let mut r = vec![[0.0f64; 2]; n];
        apply(&uv, &mut r);
        for ((r, b), &h) in r.iter_mut().zip(&rhs).zip(&held) {
            *r = if h {
                [0.0; 2]
            } else {
                [b[0] - r[0], b[1] - r[1]]
            };
        }
        let pre = |r: &[[f64; 2]]| -> Vec<[f64; 2]> {
            (r.iter().zip(&diag))
                .map(|(r, d)| [r[0] / d, r[1] / d])
                .collect()
        };
        let mut z = pre(&r);
        let mut p = z.clone();
        let mut rz = dot(&r, &z);
        let start = rz;
        let mut ap = vec![[0.0f64; 2]; n];
        for _ in 0..(4 * n).clamp(50, 2000) {
            if rz <= start * 1e-20 || rz <= 0.0 {
                break;
            }
            // `p` is zero at the held, so `apply` acts on the free alone.
            apply(&p, &mut ap);
            let pap = dot(&p, &ap);
            if pap <= 0.0 || !pap.is_finite() {
                break;
            }
            let alpha = rz / pap;
            for i in 0..n {
                for c in 0..2 {
                    uv[i][c] += alpha * p[i][c];
                    r[i][c] -= alpha * ap[i][c];
                }
            }
            z = pre(&r);
            let next = dot(&r, &z);
            let beta = next / rz;
            rz = next;
            for i in 0..n {
                for c in 0..2 {
                    p[i][c] = z[i][c] + beta * p[i][c];
                }
            }
        }
    }
    if uv.iter().any(|p| !(p[0].is_finite() && p[1].is_finite())) {
        return fail("the island could not be relaxed");
    }
    if !how.pin_border {
        // Where it was: the middle of its box stays.
        let mid = |uv: &mut dyn Iterator<Item = [f64; 2]>| {
            let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
            for p in uv {
                for k in 0..2 {
                    (lo[k], hi[k]) = (lo[k].min(p[k]), hi[k].max(p[k]));
                }
            }
            [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0]
        };
        let was = mid(&mut verts.iter().map(|&v| map.uv[v]));
        let now = mid(&mut uv.iter().copied());
        for p in &mut uv {
            *p = [p[0] + was[0] - now[0], p[1] + was[1] - now[1]];
        }
    }
    for (&v, p) in verts.iter().zip(&uv) {
        map.uv[v] = *p;
    }
    map.write(geometry);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometries::{BoxGeometry, CylinderGeometry, PlaneGeometry, SphereGeometry};

    fn uvs(g: &BufferGeometry) -> Vec<[f32; 2]> {
        let a = &g.get_attribute("uv").unwrap().array;
        a.chunks_exact(2).map(|c| [c[0], c[1]]).collect()
    }

    fn set_uvs(g: &mut BufferGeometry, f: impl Fn([f32; 2]) -> [f32; 2]) {
        let flat = uvs(g).into_iter().flat_map(f).collect();
        g.set_attribute("uv", BufferAttribute::new(flat, 2));
    }

    #[test]
    fn islands_are_what_shares_vertices() {
        // A box's six sides are mapped apart; a sphere is one piece.
        let cube = BoxGeometry::with_segments(1.0, 2.0, 3.0, 2, 2, 2);
        let found = islands(&cube).unwrap();
        assert_eq!(found.len(), 6);
        assert!(found.iter().all(|i| i.triangles.len() == 8));
        let mut all: Vec<usize> = found.iter().flat_map(|i| i.triangles.clone()).collect();
        all.sort();
        assert_eq!(all, (0..48).collect::<Vec<_>>());
        assert_eq!(islands(&SphereGeometry::new(1.0, 12, 8)).unwrap().len(), 1);
        // Without an index, triangles that meet are still joined.
        let loose = cube.to_non_indexed();
        assert_eq!(islands(&loose).unwrap().len(), 6);
        // A mesh with no map, or a broken one, is refused.
        let mut bare = cube.clone();
        bare.attributes.remove("uv");
        assert!(islands(&bare).is_err());
        let mut odd = cube.clone();
        odd.set_attribute("uv", BufferAttribute::new(vec![0.0; 9], 3));
        assert!(islands(&odd).is_err());
        let mut past = cube.clone();
        past.index.as_mut().unwrap()[0] = 9999;
        assert!(islands(&past).is_err());
        let mut nan = cube.clone();
        set_uvs(&mut nan, |_| [f32::NAN, 0.0]);
        assert!(islands(&nan).is_err());
        let off = Island {
            triangles: vec![48],
        };
        assert!(texel_density(&cube, &off, 1.0).is_err());
        assert!(relax(&mut cube.clone(), &off, &Relax::default()).is_err());
    }

    #[test]
    fn texel_density_is_measured_and_set() {
        // A 2 by 2 plane over the whole unit square of a 1024 texture:
        // 512 texels to a unit.
        let mut plane = PlaneGeometry::with_segments(2.0, 2.0, 4, 4);
        let all = islands(&plane).unwrap();
        assert!((texel_density(&plane, &all[0], 1024.0).unwrap() - 512.0).abs() < 1e-3);
        set_texel_density(&mut plane, &all, 128.0, 1024.0).unwrap();
        assert!((texel_density(&plane, &all[0], 1024.0).unwrap() - 128.0).abs() < 1e-3);
        // About its middle: a quarter the size, centred.
        let (lo, hi) = uvs(&plane)
            .iter()
            .fold(([9.0f32; 2], [-9.0f32; 2]), |(lo, hi), p| {
                (
                    [lo[0].min(p[0]), lo[1].min(p[1])],
                    [hi[0].max(p[0]), hi[1].max(p[1])],
                )
            });
        for k in 0..2 {
            assert!((lo[k] - 0.375).abs() < 1e-6 && (hi[k] - 0.625).abs() < 1e-6);
        }
        // A box's sides, of three sizes, all brought to one density.
        let mut cube = BoxGeometry::new(1.0, 2.0, 3.0);
        let sides = islands(&cube).unwrap();
        let before: Vec<f32> = sides
            .iter()
            .map(|i| texel_density(&cube, i, 256.0).unwrap())
            .collect();
        assert!(
            before.iter().cloned().fold(0.0, f32::max)
                > 1.5 * before.iter().cloned().fold(9e9, f32::min)
        );
        set_texel_density(&mut cube, &sides, 40.0, 256.0).unwrap();
        for side in &sides {
            assert!((texel_density(&cube, side, 256.0).unwrap() - 40.0).abs() < 1e-3);
        }
        assert!(set_texel_density(&mut cube, &sides, 0.0, 256.0).is_err());
        assert!(set_texel_density(&mut cube, &sides, 1.0, f32::NAN).is_err());
    }

    /// A flat square's map pulled about inside comes back to the plain one
    /// when relaxed with its outline held.
    #[test]
    fn a_warped_map_of_a_plane_relaxes_to_the_plain_one() {
        let mut plane = PlaneGeometry::with_segments(1.0, 1.0, 8, 8);
        let plain = uvs(&plane);
        let pi = std::f32::consts::PI;
        // Nothing at the outline; a swirl within.
        set_uvs(&mut plane, |[u, v]| {
            let bump = (pi * u).sin() * (pi * v).sin();
            [
                u + 0.09 * bump * (3.0 * v).cos(),
                v + 0.07 * bump * (4.0 * u).sin(),
            ]
        });
        let all = islands(&plane).unwrap();
        let before = stretch(&plane, &all[0]).unwrap();
        assert!(before > 0.01, "{before}");
        let how = Relax {
            rounds: 30,
            pin_border: true,
        };
        relax(&mut plane, &all[0], &how).unwrap();
        assert!(stretch(&plane, &all[0]).unwrap() < 1e-8);
        for (a, b) in uvs(&plane).iter().zip(&plain) {
            assert!(
                (a[0] - b[0]).abs() < 1e-4 && (a[1] - b[1]).abs() < 1e-4,
                "{a:?} {b:?}"
            );
        }
    }

    /// A cylinder's side can be laid flat without stretch. From a map
    /// that is sheared and squeezed at one end, relaxing with the outline
    /// free finds it, at the same size and in the same place.
    #[test]
    fn a_free_outline_finds_the_unstretched_map() {
        let mut tube =
            CylinderGeometry::new(1.0, 1.0, 3.0, 24, 6, true, 0.0, std::f32::consts::TAU);
        set_uvs(&mut tube, |[u, v]| [u * (0.5 + 0.5 * v) + 0.2 * v * v, v]);
        let all = islands(&tube).unwrap();
        assert_eq!(all.len(), 1);
        let before = stretch(&tube, &all[0]).unwrap();
        let density = texel_density(&tube, &all[0], 100.0).unwrap();
        let mid = |g: &BufferGeometry| {
            let (lo, hi) = uvs(g)
                .iter()
                .fold(([9.0f32; 2], [-9.0f32; 2]), |(lo, hi), p| {
                    (
                        [lo[0].min(p[0]), lo[1].min(p[1])],
                        [hi[0].max(p[0]), hi[1].max(p[1])],
                    )
                });
            [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0]
        };
        let was = mid(&tube);
        relax(
            &mut tube,
            &all[0],
            &Relax {
                rounds: 60,
                pin_border: false,
            },
        )
        .unwrap();
        let after = stretch(&tube, &all[0]).unwrap();
        assert!(before > 0.05 && after < before / 100.0, "{before} {after}");
        assert!((texel_density(&tube, &all[0], 100.0).unwrap() / density - 1.0).abs() < 0.02);
        let now = mid(&tube);
        assert!((now[0] - was[0]).abs() < 1e-5 && (now[1] - was[1]).abs() < 1e-5);
        // A sphere cannot be flat: it gets better, and stays a map.
        let mut ball = SphereGeometry::new(1.0, 24, 16);
        let all = islands(&ball).unwrap();
        let before = stretch(&ball, &all[0]).unwrap();
        relax(&mut ball, &all[0], &Relax::default()).unwrap();
        let after = stretch(&ball, &all[0]).unwrap();
        assert!(after < before * 0.8 && after > 0.0, "{before} {after}");
        assert!(uvs(&ball)
            .iter()
            .all(|p| p[0].is_finite() && p[1].is_finite()));
        // No rounds, nothing done.
        let same = uvs(&ball);
        relax(
            &mut ball,
            &all[0],
            &Relax {
                rounds: 0,
                pin_border: true,
            },
        )
        .unwrap();
        assert_eq!(uvs(&ball), same);
    }
}
