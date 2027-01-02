//! Edits of a mesh's faces, as a modeller makes them by hand: a knife cut
//! along a plane, a loop cut across a ring of quads, an edge slide, and a
//! bridge between two open rims.
//!
//! Each works on polygons as they are — a quad stays a quad where it is not
//! cut — and carries every attribute onto what it makes: new points and
//! corners take a mix of those they lie between, new faces the values of the
//! face they were cut from.

use std::collections::{HashMap, HashSet};

use super::field::{Field, MeshContext};
use super::geometry::{Column, Domain, Geometry, Mesh};
use crate::math::Vector3;

/// A row as a mix of old rows.
type Mix = Vec<(usize, f32)>;

/// A mesh being made from another: points and corners as mixes of the old
/// ones, and each face's old face.
#[derive(Default)]
struct Build {
    positions: Vec<Vector3>,
    point_mix: Vec<Mix>,
    faces: Vec<Vec<u32>>,
    face_src: Vec<usize>,
    corner_mix: Vec<Mix>,
}

impl Build {
    /// Starting with every point of `m`, and no faces.
    fn points_of(m: &Mesh) -> Build {
        Build {
            positions: m.positions.to_vec(),
            point_mix: (0..m.positions.len()).map(|i| vec![(i, 1.0)]).collect(),
            ..Default::default()
        }
    }

    /// A point between two old ones, `t` of the way from `a` to `b`.
    fn point_between(&mut self, m: &Mesh, a: u32, b: u32, t: f32) -> u32 {
        self.positions
            .push(m.positions[a as usize].lerp(m.positions[b as usize], t));
        self.point_mix
            .push(vec![(a as usize, 1.0 - t), (b as usize, t)]);
        (self.positions.len() - 1) as u32
    }

    fn face(&mut self, from: usize, ring: impl IntoIterator<Item = (u32, Mix)>) {
        let (points, mixes): (Vec<u32>, Vec<Mix>) = ring.into_iter().unzip();
        if points.len() >= 3 {
            self.faces.push(points);
            self.face_src.push(from);
            self.corner_mix.extend(mixes);
        }
    }

    fn finish(self, m: &Mesh) -> Mesh {
        let mut out = Mesh::new(self.positions, &self.faces);
        out.loose_edges = m.loose_edges.clone();
        let mixed = |a: &super::geometry::Attributes, rows: &[Mix]| {
            a.iter()
                .map(|(k, c)| (k.clone(), c.mix_rows(rows)))
                .collect()
        };
        out.point_attributes = mixed(&m.point_attributes, &self.point_mix);
        out.corner_attributes = mixed(&m.corner_attributes, &self.corner_mix);
        out.face_attributes = m
            .face_attributes
            .iter()
            .map(|(k, c)| (k.clone(), c.gather(&self.face_src)))
            .collect();
        out
    }
}

fn key(a: u32, b: u32) -> [u32; 2] {
    [a.min(b), a.max(b)]
}

fn bools(m: &Mesh, selection: &Field, domain: Domain) -> Vec<bool> {
    selection
        .evaluate(&MeshContext { mesh: m, domain })
        .iter()
        .map(|v| v.as_bool())
        .collect()
}

fn picked_edges(m: &Mesh, selection: &Field) -> HashSet<[u32; 2]> {
    bools(m, selection, Domain::Edge)
        .iter()
        .zip(m.edges())
        .filter(|p| *p.0)
        .map(|p| p.1)
        .collect()
}

/// The old corner `c`, or a mix of two.
fn corner(c: usize) -> Mix {
    vec![(c, 1.0)]
}

fn corner_between(a: usize, b: usize, t: f32) -> Mix {
    vec![(a, 1.0 - t), (b, t)]
}

/// Knife: the selected faces cut in two where the plane through `origin`
/// facing `normal` crosses them, both sides kept. The cut's points are
/// shared by the faces on either side of it — and put into an unselected
/// neighbour's edge too, so that nothing comes apart — and marked by the
/// point attribute `cut`. A face the plane crosses more than once (a hollow
/// one) gets the points and stays one face.
pub fn knife(geometry: &Geometry, origin: Vector3, normal: Vector3, selection: &Field) -> Geometry {
    let mut g = geometry.clone();
    let Some(m) = &geometry.mesh else {
        return g;
    };
    let n = if normal.length() > 0.0 {
        normal.normalize()
    } else {
        Vector3::UP
    };
    let d: Vec<f32> = m.positions.iter().map(|p| (*p - origin).dot(n)).collect();
    let chosen = bools(m, selection, Domain::Face);
    let crosses = |a: u32, b: u32| d[a as usize] * d[b as usize] < 0.0;
    let mut b = Build::points_of(m);
    let mut marked = vec![false; m.positions.len()];
    // One point an edge, whichever face asks first.
    let mut cuts: HashMap<[u32; 2], u32> = HashMap::new();
    for f in (0..m.faces_len()).filter(|&f| chosen[f]) {
        let face = m.face(f);
        for i in 0..face.len() {
            let (a, c) = (face[i], face[(i + 1) % face.len()]);
            if crosses(a, c) {
                let [lo, hi] = key(a, c);
                cuts.entry([lo, hi]).or_insert_with(|| {
                    let t = d[lo as usize] / (d[lo as usize] - d[hi as usize]);
                    b.point_between(m, lo, hi, t)
                });
            }
        }
    }
    marked.resize(b.positions.len(), true);
    for (f, &picked) in chosen.iter().enumerate().take(m.faces_len()) {
        let (face, r) = (m.face(f), m.corner_range(f));
        let k = face.len();
        // The face's ring with the cut's points in it, and which are on the
        // plane.
        let mut ring: Vec<(u32, Mix, f32)> = Vec::new();
        for i in 0..k {
            let (a, c) = (face[i], face[(i + 1) % k]);
            let (c0, c1) = (r.start + i, r.start + (i + 1) % k);
            ring.push((a, corner(c0), d[a as usize]));
            if let Some(&p) = cuts.get(&key(a, c)) {
                let t = d[a as usize] / (d[a as usize] - d[c as usize]);
                ring.push((p, corner_between(c0, c1, t), 0.0));
            }
        }
        let on: Vec<usize> = (0..ring.len()).filter(|&i| ring[i].2 == 0.0).collect();
        let len = ring.len();
        let split = picked && on.len() == 2 && {
            let (i, j) = (on[0], on[1]);
            let apart = j - i > 1 && i + len - j > 1;
            // One side above the plane and the other below.
            let side = |from: usize, to: usize| {
                (from + 1..to)
                    .map(|x| ring[x % len].2)
                    .fold(0.0, |s: f32, v| if s == 0.0 { v } else { s })
            };
            apart && side(i, j) * side(j, i + len) < 0.0
        };
        if split {
            let (i, j) = (on[0], on[1]);
            for x in [i, j] {
                marked[ring[x].0 as usize] = true;
            }
            let take = |from: usize, to: usize| {
                (from..=to)
                    .map(|x| (ring[x % len].0, ring[x % len].1.clone()))
                    .collect::<Vec<_>>()
            };
            b.face(f, take(i, j));
            b.face(f, take(j, i + len));
        } else {
            b.face(f, ring.into_iter().map(|(p, mix, _)| (p, mix)));
        }
    }
    let mut out = b.finish(m);
    out.point_attributes
        .insert("cut".into(), Column::Bool(marked.into()));
    g.mesh = Some(out);
    g
}

/// The edges across a strip of quads from each of `seeds`, each with the
/// way it runs: the two ends of every edge correspond along the strip.
fn edge_rings(m: &Mesh, seeds: &HashSet<[u32; 2]>) -> HashMap<[u32; 2], (u32, u32)> {
    let mut faces_at: HashMap<[u32; 2], Vec<usize>> = HashMap::new();
    for f in 0..m.faces_len() {
        let face = m.face(f);
        for i in 0..face.len() {
            faces_at
                .entry(key(face[i], face[(i + 1) % face.len()]))
                .or_default()
                .push(f);
        }
    }
    let mut ring: HashMap<[u32; 2], (u32, u32)> = HashMap::new();
    let mut seeds: Vec<[u32; 2]> = seeds.iter().copied().collect();
    seeds.sort_unstable();
    for seed in seeds {
        if ring.contains_key(&seed) || !faces_at.contains_key(&seed) {
            continue;
        }
        ring.insert(seed, (seed[0], seed[1]));
        let mut todo = vec![(seed[0], seed[1])];
        while let Some((a, c)) = todo.pop() {
            for &f in &faces_at[&key(a, c)] {
                let face = m.face(f);
                if face.len() != 4 {
                    continue;
                }
                let Some(i) = (0..4).find(|&i| key(face[i], face[(i + 1) % 4]) == key(a, c)) else {
                    continue;
                };
                // The corner next to `a` across the quad, and next to `c`.
                let (pa, pc) = if face[i] == a {
                    (face[(i + 3) % 4], face[(i + 2) % 4])
                } else {
                    (face[(i + 2) % 4], face[(i + 3) % 4])
                };
                if let std::collections::hash_map::Entry::Vacant(e) = ring.entry(key(pa, pc)) {
                    e.insert((pa, pc));
                    todo.push((pa, pc));
                }
            }
        }
    }
    ring
}

/// Loop Cut: new edge loops across the strip of quads that each selected
/// edge lies across. Every edge of the strip is cut `cuts` times — once at
/// `position` (0 to 1 along the edge, the same way all round the strip), or
/// more often evenly — and each quad becomes `cuts + 1`. The strip ends at
/// a face that is no quad, which gets the new points in its edge and stays
/// one face. The new points are marked by the point attribute `cut`.
pub fn loop_cut(geometry: &Geometry, selection: &Field, cuts: u32, position: f32) -> Geometry {
    let mut g = geometry.clone();
    let Some(m) = &geometry.mesh else {
        return g;
    };
    let cuts = cuts.clamp(1, 1024) as usize;
    let ring = edge_rings(m, &picked_edges(m, selection));
    if ring.is_empty() {
        return g;
    }
    let share = |c: usize| {
        if cuts == 1 {
            position.clamp(0.0, 1.0)
        } else {
            (c + 1) as f32 / (cuts + 1) as f32
        }
    };
    let mut b = Build::points_of(m);
    let mut made: HashMap<[u32; 2], Vec<u32>> = HashMap::new();
    let mut edges: Vec<(&[u32; 2], &(u32, u32))> = ring.iter().collect();
    edges.sort_unstable();
    for (e, &(from, to)) in edges {
        let points = (0..cuts).map(|c| b.point_between(m, from, to, share(c)));
        made.insert(*e, points.collect());
    }
    // An edge's new points from `a` to `c`, with how far along each is.
    let along = |a: u32, c: u32| -> Vec<(u32, f32)> {
        let Some(points) = made.get(&key(a, c)) else {
            return Vec::new();
        };
        let forward = ring[&key(a, c)].0 == a;
        let mut out: Vec<(u32, f32)> = points
            .iter()
            .enumerate()
            .map(|(i, &p)| (p, if forward { share(i) } else { 1.0 - share(i) }))
            .collect();
        if !forward {
            out.reverse();
        }
        out
    };
    for f in 0..m.faces_len() {
        let (face, r) = (m.face(f), m.corner_range(f));
        let k = face.len();
        let cut: Vec<usize> = (0..k)
            .filter(|&i| made.contains_key(&key(face[i], face[(i + 1) % k])))
            .collect();
        if k == 4 && cut.len() == 2 && cut[1] - cut[0] == 2 {
            let i = cut[0];
            let at = |x: usize| (face[(i + x) % 4], r.start + (i + x) % 4);
            let ((v0, c0), (v1, c1), (v2, c2), (v3, c3)) = (at(0), at(1), at(2), at(3));
            // Two rails across the quad: v0 → v1 and v3 → v2.
            let rail = |a: u32, ca: usize, z: u32, cz: usize| {
                let mut out = vec![(a, corner(ca))];
                out.extend(
                    along(a, z)
                        .into_iter()
                        .map(|(p, t)| (p, corner_between(ca, cz, t))),
                );
                out.push((z, corner(cz)));
                out
            };
            let (near, far) = (rail(v0, c0, v1, c1), rail(v3, c3, v2, c2));
            for j in 0..=cuts {
                b.face(
                    f,
                    [
                        near[j].clone(),
                        near[j + 1].clone(),
                        far[j + 1].clone(),
                        far[j].clone(),
                    ],
                );
            }
        } else {
            let mut whole = Vec::new();
            for i in 0..k {
                let (c0, c1) = (r.start + i, r.start + (i + 1) % k);
                whole.push((face[i], corner(c0)));
                for (p, t) in along(face[i], face[(i + 1) % k]) {
                    whole.push((p, corner_between(c0, c1, t)));
                }
            }
            b.face(f, whole);
        }
    }
    let mut marked = vec![false; m.positions.len()];
    marked.resize(b.positions.len(), true);
    let mut out = b.finish(m);
    out.point_attributes
        .insert("cut".into(), Column::Bool(marked.into()));
    g.mesh = Some(out);
    g
}

/// The selected edges as runs end to end: each a list of points, the first
/// again at the end where the run is closed. A point where more than two
/// selected edges meet ends the runs there.
fn runs(picked: &HashSet<[u32; 2]>) -> Vec<Vec<u32>> {
    let mut at: HashMap<u32, Vec<u32>> = HashMap::new();
    for e in picked {
        at.entry(e[0]).or_default().push(e[1]);
        at.entry(e[1]).or_default().push(e[0]);
    }
    for v in at.values_mut() {
        v.sort_unstable();
    }
    let mut left: HashSet<[u32; 2]> = picked.clone();
    let mut starts: Vec<u32> = at.keys().copied().collect();
    // Ends first, so that open runs start at one.
    starts.sort_unstable_by_key(|v| (at[v].len() == 2, *v));
    let mut out = Vec::new();
    for s in starts {
        for &next in &at[&s] {
            if !left.remove(&key(s, next)) {
                continue;
            }
            let mut run = vec![s, next];
            loop {
                let last = *run.last().unwrap();
                if last == s || at[&last].len() != 2 {
                    break;
                }
                let Some(&on) = at[&last].iter().find(|&&o| left.contains(&key(last, o))) else {
                    break;
                };
                left.remove(&key(last, on));
                run.push(on);
            }
            out.push(run);
        }
    }
    out
}

/// Edge Slide: the selected edges moved along the edges that cross them,
/// the faces on either side stretching and shrinking to suit. `amount` is
/// how far, as a share of the way to the next edge: above zero to the left
/// of the way a run of edges goes (from its end with the lowest point
/// number), below zero to the right. Only places change.
pub fn edge_slide(geometry: &Geometry, selection: &Field, amount: f32) -> Geometry {
    let mut g = geometry.clone();
    let Some(m) = &geometry.mesh else {
        return g;
    };
    let picked = picked_edges(m, selection);
    // Each way along an edge, the face that has it and where.
    let mut directed: HashMap<(u32, u32), (usize, usize)> = HashMap::new();
    for f in 0..m.faces_len() {
        let face = m.face(f);
        for i in 0..face.len() {
            directed.insert((face[i], face[(i + 1) % face.len()]), (f, i));
        }
    }
    let n = m.positions.len();
    let (mut left, mut right) = (vec![Vec::new(); n], vec![Vec::new(); n]);
    for run in runs(&picked) {
        for w in run.windows(2) {
            let (a, c) = (w[0], w[1]);
            // In the face that goes a → c: the point before a, the one after c.
            if let Some(&(f, i)) = directed.get(&(a, c)) {
                let face = m.face(f);
                let k = face.len();
                left[a as usize].push(face[(i + k - 1) % k]);
                left[c as usize].push(face[(i + 2) % k]);
            }
            if let Some(&(f, i)) = directed.get(&(c, a)) {
                let face = m.face(f);
                let k = face.len();
                right[c as usize].push(face[(i + k - 1) % k]);
                right[a as usize].push(face[(i + 2) % k]);
            }
        }
    }
    let (to, share) = if amount >= 0.0 {
        (&left, amount)
    } else {
        (&right, -amount)
    };
    let mut positions = m.positions.to_vec();
    for v in 0..n {
        // Not towards a point of the selection itself.
        let goals: Vec<Vector3> = to[v]
            .iter()
            .filter(|&&t| !picked.contains(&key(v as u32, t)))
            .map(|&t| m.positions[t as usize])
            .collect();
        if !goals.is_empty() {
            let mean = goals.iter().fold(Vector3::ZERO, |s, p| s + *p) * (1.0 / goals.len() as f32);
            positions[v] = m.positions[v].lerp(mean, share);
        }
    }
    let mut out = m.clone();
    out.positions = positions.into();
    g.mesh = Some(out);
    g
}

/// Bridge: two open rims joined by a band of quads. The selected edges must
/// be two runs of rim edges — edges with a face on one side only — of as
/// many points each, both closed or both open. `segments` is how many quads
/// lie between the rims; `twist` turns closed rims against each other by so
/// many points from where they lie nearest. The new faces take the
/// attributes of the faces at the first rim and are marked by the face
/// attribute `bridge`.
pub fn bridge(
    geometry: &Geometry,
    selection: &Field,
    segments: u32,
    twist: i32,
) -> Result<Geometry, String> {
    let mut g = geometry.clone();
    let Some(m) = &geometry.mesh else {
        return Ok(g);
    };
    let mut uses: HashMap<[u32; 2], usize> = HashMap::new();
    let mut directed: HashMap<(u32, u32), (usize, usize)> = HashMap::new();
    for f in 0..m.faces_len() {
        let face = m.face(f);
        for i in 0..face.len() {
            let (a, c) = (face[i], face[(i + 1) % face.len()]);
            *uses.entry(key(a, c)).or_default() += 1;
            directed.insert((a, c), (f, i));
        }
    }
    let rim: HashSet<[u32; 2]> = picked_edges(m, selection)
        .into_iter()
        .filter(|e| uses.get(e) == Some(&1))
        .collect();
    let mut rims = runs(&rim);
    if rims.len() != 2 {
        return Err(format!(
            "a bridge joins two rims: the selection has {}",
            rims.len()
        ));
    }
    let closed = |r: &Vec<u32>| r.len() > 2 && r[0] == r[r.len() - 1];
    if closed(&rims[0]) != closed(&rims[1]) || rims[0].len() != rims[1].len() {
        return Err(format!(
            "a bridge needs rims alike: these have {} and {} edges",
            rims[0].len() - 1,
            rims[1].len() - 1
        ));
    }
    let is_closed = closed(&rims[0]);
    // The first rim the way its face goes along it, the second against its
    // own: the band between then faces as both do.
    let with_face = |r: &[u32]| directed.contains_key(&(r[0], r[1]));
    if !with_face(&rims[0]) {
        rims[0].reverse();
    }
    if with_face(&rims[1]) {
        rims[1].reverse();
    }
    let (mut a, mut c) = (rims[0].clone(), rims[1].clone());
    if is_closed {
        a.pop();
        c.pop();
        let n = a.len();
        let gap = |k: usize| -> f32 {
            (0..n)
                .map(|i| {
                    m.positions[a[i] as usize].distance_to(m.positions[c[(i + k) % n] as usize])
                })
                .map(|d| d * d)
                .sum()
        };
        let best = (0..n).min_by(|x, y| gap(*x).total_cmp(&gap(*y))).unwrap();
        c.rotate_left((best as i64 + i64::from(twist)).rem_euclid(n as i64) as usize);
    }
    let n = a.len();
    let segments = segments.clamp(1, 1024) as usize;
    let mut b = Build::points_of(m);
    for f in 0..m.faces_len() {
        let r = m.corner_range(f);
        b.face(f, m.face(f).iter().copied().zip(r.map(corner)));
    }
    let old_faces = b.faces.len();
    // The rows of points from one rim to the other.
    let mut rows: Vec<Vec<u32>> = vec![a.clone()];
    for s in 1..segments {
        let t = s as f32 / segments as f32;
        rows.push((0..n).map(|i| b.point_between(m, a[i], c[i], t)).collect());
    }
    rows.push(c.clone());
    let spans = if is_closed { n } else { n - 1 };
    for i in 0..spans {
        let j = (i + 1) % n;
        // The face at the first rim, and its corners at the edge's ends.
        let (f, at) = directed[&(a[i], a[j])];
        let r = m.corner_range(f);
        let (ci, cj) = (r.start + at, r.start + (at + 1) % r.len());
        for row in rows.windows(2) {
            b.face(
                f,
                [
                    (row[0][j], corner(cj)),
                    (row[0][i], corner(ci)),
                    (row[1][i], corner(ci)),
                    (row[1][j], corner(cj)),
                ],
            );
        }
    }
    let mut marked = vec![false; old_faces];
    marked.resize(b.faces.len(), true);
    let mut out = b.finish(m);
    out.face_attributes
        .insert("bridge".into(), Column::Bool(marked.into()));
    g.mesh = Some(out);
    Ok(g)
}

#[cfg(test)]
mod tests;
