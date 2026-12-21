//! Modeling nodes from Houdini and Blender: Clip (Bisect) with a capped
//! cut, Voronoi Fracture, Solidify, Mirror, Wireframe and Voxel Remesh.

use std::collections::HashMap;
use std::sync::Arc;

use super::field::Field;
use super::geometry::{Column, Curves, Geometry, Instances, Mesh};
use crate::math::{Matrix4, Quaternion, Vector3};

/// Clip: the mesh cut by the plane through `origin` facing `normal`, the
/// part on the normal's side kept. Every attribute is interpolated where
/// edges are cut; with `cap`, the opening is closed with faces (marked by
/// the face attribute `cap`, flat) built on the cut's own points, so a
/// closed mesh stays closed.
pub fn clip(geometry: &Geometry, origin: Vector3, normal: Vector3, cap: bool) -> Geometry {
    let mut g = geometry.clone();
    if let Some(m) = &geometry.mesh {
        g.mesh = Some(clip_mesh(m, origin, normal, cap));
    }
    let keep = |p: Vector3| (p - origin).dot(normal) >= 0.0;
    if let Some(p) = &g.points {
        let kept: Vec<usize> = (0..p.positions.len())
            .filter(|&i| keep(p.positions[i]))
            .collect();
        g.points = Some(super::geometry::PointCloud {
            positions: kept.iter().map(|&i| p.positions[i]).collect(),
            attributes: p
                .attributes
                .iter()
                .map(|(k, c)| (k.clone(), c.gather(&kept)))
                .collect(),
        });
    }
    g
}

pub(super) fn clip_mesh(m: &Mesh, origin: Vector3, normal: Vector3, cap: bool) -> Mesh {
    let n = if normal.length() > 0.0 {
        normal.normalize()
    } else {
        Vector3::UP
    };
    let d: Vec<f32> = m.positions.iter().map(|p| (*p - origin).dot(n)).collect();
    if d.iter().all(|&x| x >= 0.0) {
        return m.clone();
    }
    // New points: kept old ones, then one per cut edge.
    let mut point_mix: Vec<Vec<(usize, f32)>> = Vec::new();
    let mut positions: Vec<Vector3> = Vec::new();
    let mut old_to_new = vec![u32::MAX; m.positions.len()];
    let mut on_plane: Vec<bool> = Vec::new();
    for (v, &dv) in d.iter().enumerate() {
        if dv >= 0.0 {
            old_to_new[v] = positions.len() as u32;
            positions.push(m.positions[v]);
            point_mix.push(vec![(v, 1.0)]);
            on_plane.push(dv == 0.0);
        }
    }
    let mut cut: HashMap<[u32; 2], u32> = HashMap::new();
    let mut cut_point = |a: u32,
                         b: u32,
                         positions: &mut Vec<Vector3>,
                         point_mix: &mut Vec<Vec<(usize, f32)>>,
                         on_plane: &mut Vec<bool>|
     -> u32 {
        *cut.entry([a.min(b), a.max(b)]).or_insert_with(|| {
            let (lo, hi) = (a.min(b) as usize, a.max(b) as usize);
            let t = d[lo] / (d[lo] - d[hi]);
            positions.push(m.positions[lo].lerp(m.positions[hi], t));
            point_mix.push(vec![(lo, 1.0 - t), (hi, t)]);
            on_plane.push(true);
            (positions.len() - 1) as u32
        })
    };
    let mut faces: Vec<Vec<u32>> = Vec::new();
    let mut face_src: Vec<usize> = Vec::new();
    let mut corner_mix: Vec<Vec<(usize, f32)>> = Vec::new();
    for f in 0..m.faces_len() {
        let r = m.corner_range(f);
        let k = r.len();
        let mut out = Vec::new();
        let mut mix = Vec::new();
        for i in 0..k {
            let (c0, c1) = (r.start + i, r.start + (i + 1) % k);
            let (a, b) = (m.corner_verts[c0], m.corner_verts[c1]);
            let (da, db) = (d[a as usize], d[b as usize]);
            if da >= 0.0 {
                out.push(old_to_new[a as usize]);
                mix.push(vec![(c0, 1.0)]);
            }
            if (da > 0.0 && db < 0.0) || (da < 0.0 && db > 0.0) {
                out.push(cut_point(
                    a,
                    b,
                    &mut positions,
                    &mut point_mix,
                    &mut on_plane,
                ));
                let t = da / (da - db);
                mix.push(vec![(c0, 1.0 - t), (c1, t)]);
            }
        }
        if out.len() >= 3 {
            faces.push(out);
            face_src.push(f);
            corner_mix.extend(mix);
        }
    }
    let mut out = Mesh::new(positions.clone(), &faces);
    out.point_attributes = m
        .point_attributes
        .iter()
        .map(|(k, c)| (k.clone(), c.mix_rows(&point_mix)))
        .collect();
    out.face_attributes = m
        .face_attributes
        .iter()
        .map(|(k, c)| (k.clone(), c.gather(&face_src)))
        .collect();
    out.corner_attributes = m
        .corner_attributes
        .iter()
        .map(|(k, c)| (k.clone(), c.mix_rows(&corner_mix)))
        .collect();
    let n_faces = out.faces_len();
    let mut caps = 0;
    if cap {
        // The opening: edges used by one face, both ends on the plane.
        let mut uses: HashMap<[u32; 2], usize> = HashMap::new();
        for f in 0..out.faces_len() {
            let face = out.face(f);
            for i in 0..face.len() {
                let (a, b) = (face[i], face[(i + 1) % face.len()]);
                *uses.entry([a.min(b), a.max(b)]).or_default() += 1;
            }
        }
        let mut adj: HashMap<u32, Vec<u32>> = HashMap::new();
        // In order: each point's two neighbours come out in a hash map's
        // order otherwise, which picks the way round each ring goes and so
        // the cap's triangles — a different cap each run.
        let mut open: Vec<([u32; 2], usize)> = uses.into_iter().collect();
        open.sort_unstable();
        for (e, count) in &open {
            if *count == 1 && on_plane[e[0] as usize] && on_plane[e[1] as usize] {
                adj.entry(e[0]).or_default().push(e[1]);
                adj.entry(e[1]).or_default().push(e[0]);
            }
        }
        // Closed loops through points with two such edges each.
        let mut loops: Vec<Vec<u32>> = Vec::new();
        let mut seen: std::collections::HashSet<u32> = Default::default();
        let mut starts: Vec<u32> = adj.keys().copied().collect();
        starts.sort();
        for s in starts {
            if seen.contains(&s) || adj[&s].len() != 2 {
                continue;
            }
            let mut ring = vec![s];
            seen.insert(s);
            let (mut prev, mut at) = (s, adj[&s][0]);
            let mut closed = false;
            while ring.len() <= adj.len() {
                if at == s {
                    closed = true;
                    break;
                }
                if seen.contains(&at) || adj.get(&at).map(|v| v.len()) != Some(2) {
                    break;
                }
                seen.insert(at);
                ring.push(at);
                let next = if adj[&at][0] == prev {
                    adj[&at][1]
                } else {
                    adj[&at][0]
                };
                prev = at;
                at = next;
            }
            if closed && ring.len() >= 3 {
                loops.push(ring);
            }
        }
        if !loops.is_empty() {
            // Filled as curves (holes found by nesting), then put back on
            // the cut's own points.
            let mut curves = Curves {
                curve_offsets: vec![0].into(),
                ..Default::default()
            };
            let mut index = Vec::new();
            for ring in &loops {
                curves
                    .positions
                    .extend(ring.iter().map(|&v| positions[v as usize]));
                index.extend(ring.iter().copied());
                curves.curve_offsets.push(curves.positions.len() as u32);
                curves.cyclic.push(true);
            }
            let filled = super::nodes::fill_curve(&Geometry::from_curves(curves));
            if let Some(fm) = &filled.mesh {
                let fnormals = fm.face_normals();
                for (f, fnormal) in fnormals.iter().enumerate().take(fm.faces_len()) {
                    let mut face: Vec<u32> =
                        fm.face(f).iter().map(|&k| index[k as usize]).collect();
                    // Out of the kept part: away from the normal.
                    if fnormal.dot(n) > 0.0 {
                        face.reverse();
                    }
                    out.corner_verts.extend(face);
                    out.face_offsets.push(out.corner_verts.len() as u32);
                    caps += 1;
                }
            }
        }
    }
    let total = out.faces_len();
    let corners = out.corner_verts.len();
    for col in out.face_attributes.values_mut() {
        if col.len() < total {
            *col = col.append_default(total - col.len());
        }
    }
    for col in out.corner_attributes.values_mut() {
        if col.len() < corners {
            *col = col.append_default(corners - col.len());
        }
    }
    let mut smooth: Vec<bool> = match m.face_attributes.get("shade_smooth") {
        Some(c) => face_src.iter().map(|&f| c.get(f).as_bool()).collect(),
        None => vec![true; n_faces],
    };
    smooth.resize(total, false);
    out.face_attributes
        .insert("shade_smooth".into(), Column::Bool(smooth.into()));
    let mut is_cap: Vec<bool> = match m.face_attributes.get("cap") {
        Some(c) => face_src.iter().map(|&f| c.get(f).as_bool()).collect(),
        None => vec![false; n_faces],
    };
    is_cap.resize(n_faces + caps, true);
    out.face_attributes
        .insert("cap".into(), Column::Bool(is_cap.into()));
    out
}

/// Voronoi Fracture: the mesh broken into one piece per point of `seeds` —
/// the part nearer that point than any other, cut and capped — each piece
/// an instance placed at its centre, so effectors can move the pieces. The
/// instance attribute `piece` numbers them; cut faces are marked `cap`.
pub fn voronoi_fracture(geometry: &Geometry, seeds: &[Vector3]) -> Geometry {
    let Some(m) = geometry.realized_mesh() else {
        return Geometry::default();
    };
    let mut references = Vec::new();
    let mut transforms = Vec::new();
    let mut pieces = Vec::new();
    for (i, &si) in seeds.iter().enumerate() {
        let mut piece = m.clone();
        // Nearest neighbours first: their planes cut the most.
        let mut others: Vec<usize> = (0..seeds.len())
            .filter(|&j| j != i && seeds[j].distance_to(si) > 1e-9)
            .collect();
        others.sort_by(|&a, &b| {
            seeds[a]
                .distance_to(si)
                .total_cmp(&seeds[b].distance_to(si))
        });
        for j in others {
            let mid = (si + seeds[j]) * 0.5;
            let normal = (si - seeds[j]).normalize();
            if piece
                .positions
                .iter()
                .all(|p| (*p - mid).dot(normal) >= 0.0)
            {
                continue;
            }
            piece = clip_mesh(&piece, mid, normal, true);
            if piece.faces_len() == 0 {
                break;
            }
        }
        if piece.faces_len() == 0 {
            continue;
        }
        let centre = piece.positions.iter().fold(Vector3::ZERO, |a, p| a + *p)
            * (1.0 / piece.positions.len() as f32);
        piece.transform(&Matrix4::compose(
            -centre,
            Quaternion::IDENTITY,
            Vector3::ONE,
        ));
        references.push(Arc::new(Geometry::from_mesh(piece)));
        transforms.push(Matrix4::compose(centre, Quaternion::IDENTITY, Vector3::ONE));
        pieces.push(i as i32);
    }
    let n = references.len();
    let mut attributes = super::geometry::Attributes::new();
    attributes.insert("piece".into(), Column::Int(pieces.into()));
    Geometry::from_instances(Instances {
        references,
        reference_index: (0..n as u32).collect(),
        transforms: transforms.into(),
        attributes,
    })
}

/// Solidify: the surface given `thickness` — an offset copy turned inside
/// out, joined to it round the open edges. `offset` −1 grows it inward
/// (Blender's default), 1 outward, 0 both ways.
pub fn solidify(geometry: &Geometry, thickness: f32, offset: f32) -> Geometry {
    let mut g = geometry.clone();
    let Some(m) = &geometry.mesh else {
        return g;
    };
    let normals = m.point_normals();
    let np = m.positions.len();
    let outer = thickness * (1.0 + offset) * 0.5;
    let inner = thickness * (offset - 1.0) * 0.5;
    let mut positions: Vec<Vector3> = m
        .positions
        .iter()
        .zip(&normals)
        .map(|(p, n)| *p + *n * outer)
        .collect();
    positions.extend(
        m.positions
            .iter()
            .zip(&normals)
            .map(|(p, n)| *p + *n * inner),
    );
    let mut faces: Vec<Vec<u32>> = (0..m.faces_len()).map(|f| m.face(f).to_vec()).collect();
    let mut face_src: Vec<usize> = (0..m.faces_len()).collect();
    for f in 0..m.faces_len() {
        let mut back: Vec<u32> = m.face(f).iter().map(|&v| v + np as u32).collect();
        back.reverse();
        faces.push(back);
        face_src.push(f);
    }
    // Rims along the edges only one face uses, wound to match it.
    let mut uses: HashMap<[u32; 2], Vec<(u32, u32)>> = HashMap::new();
    for f in 0..m.faces_len() {
        let face = m.face(f);
        for i in 0..face.len() {
            let (a, b) = (face[i], face[(i + 1) % face.len()]);
            uses.entry([a.min(b), a.max(b)]).or_default().push((a, b));
        }
    }
    let mut rims: Vec<Vec<u32>> = uses
        .values()
        .filter(|u| u.len() == 1)
        .map(|u| {
            let (a, b) = u[0];
            vec![b, a, a + np as u32, b + np as u32]
        })
        .collect();
    rims.sort();
    let n_rims = rims.len();
    faces.extend(rims);
    let mut out = Mesh::new(positions, &faces);
    let point_src: Vec<usize> = (0..np).chain(0..np).collect();
    out.point_attributes = m
        .point_attributes
        .iter()
        .map(|(k, c)| (k.clone(), c.gather(&point_src)))
        .collect();
    let mut fsrc = face_src.clone();
    fsrc.extend(std::iter::repeat_n(0, n_rims));
    out.face_attributes = m
        .face_attributes
        .iter()
        .map(|(k, c)| (k.clone(), c.gather(&fsrc)))
        .collect();
    if m.faces_len() > 0 {
        let mut rim = vec![false; 2 * m.faces_len()];
        rim.resize(out.faces_len(), true);
        out.face_attributes
            .insert("rim".into(), Column::Bool(rim.into()));
    }
    g.mesh = Some(out);
    g
}

/// Mirror: the geometry and its reflection across the plane through the
/// origin normal to `axis`, points within `merge` of each other welded so
/// the halves join.
pub fn mirror(geometry: &Geometry, axis: super::deform::Axis, merge: f32) -> Geometry {
    let a = axis.vector();
    let scale = Vector3::ONE - a * 2.0;
    let mirrored = super::nodes::transform(geometry, Vector3::ZERO, Vector3::ZERO, scale);
    let joined = super::nodes::join(&[geometry.clone(), mirrored]);
    if merge > 0.0 {
        super::nodes::merge_by_distance(&joined, merge)
    } else {
        joined
    }
}

/// Wireframe: every edge of the mesh a tube `thickness` across,
/// `resolution` sides round, with a ball at each point when `joints`.
pub fn wireframe(geometry: &Geometry, thickness: f32, resolution: u32, joints: bool) -> Geometry {
    let Some(m) = &geometry.mesh else {
        return Geometry::default();
    };
    let edges = Geometry::from_curves(Curves {
        positions: m
            .edges()
            .iter()
            .flat_map(|e| [m.positions[e[0] as usize], m.positions[e[1] as usize]])
            .collect(),
        curve_offsets: (0..=m.edges().len() as u32).map(|k| 2 * k).collect(),
        cyclic: vec![false; m.edges().len()].into(),
        ..Default::default()
    });
    let tubes = super::nodes::curve_to_mesh(
        &edges,
        Some(&super::nodes::curve_circle(
            resolution.max(3),
            thickness / 2.0,
        )),
        false,
    );
    if !joints {
        return tubes;
    }
    let ball = super::nodes::ico_sphere(thickness / 2.0, 1);
    let at = super::nodes::instance_on_points(
        &Geometry::from_mesh(m.clone()),
        &Field::from(true),
        &ball,
        &Field::vector(0.0, 0.0, 0.0),
        &Field::vector(1.0, 1.0, 1.0),
    );
    super::nodes::join(&[tubes, super::nodes::realize_instances(&at)])
}

/// Voxel Remesh: the closed mesh rebuilt as an even, closed surface from
/// voxels of `voxel_size`, smoothed `smooth` times.
pub fn voxel_remesh(geometry: &Geometry, voxel_size: f32, smooth: u32) -> Result<Geometry, String> {
    let vol = super::volume::mesh_to_volume(geometry, voxel_size)?;
    let surface = super::volume::volume_to_mesh(&vol, 0.5);
    Ok(if smooth > 0 {
        super::deform::smooth(&surface, smooth, 0.5, &Field::from(1.0))
    } else {
        surface
    })
}

/// Decimate (collapse): the mesh reduced to about `ratio` of its triangles
/// by collapsing the edges whose loss of shape is least (quadric error
/// metrics, Garland & Heckbert), each moved to the best point between.
/// Collapses that would tear the surface (more than the edge's own faces
/// sharing neighbours) or turn a face over are refused; open borders are
/// held by planes across them.
pub fn decimate(geometry: &Geometry, ratio: f32) -> Geometry {
    use std::cmp::Ordering;
    use std::collections::BinaryHeap;
    let mut g = geometry.clone();
    let Some(src) = &geometry.mesh else {
        return g;
    };
    let tri = super::nodes::triangulate(geometry);
    let m = tri.mesh.as_ref().unwrap();
    let nf = m.faces_len();
    let target = ((nf as f32) * ratio.clamp(0.0, 1.0)).round() as usize;
    if target >= nf || nf == 0 {
        return g;
    }
    let mut pos: Vec<Vector3> = m.positions.to_vec();
    let mut faces: Vec<[u32; 3]> = (0..nf)
        .map(|f| [m.face(f)[0], m.face(f)[1], m.face(f)[2]])
        .collect();
    let mut alive = vec![true; nf];
    let mut vfaces: Vec<Vec<usize>> = vec![Vec::new(); pos.len()];
    for (f, t) in faces.iter().enumerate() {
        for &v in t {
            vfaces[v as usize].push(f);
        }
    }
    // Quadrics: Σ area × p pᵀ over each point's face planes, as the ten
    // entries of a symmetric 4×4.
    type Q = [f64; 10];
    let plane_q = |n: Vector3, p: Vector3, w: f64| -> Q {
        let (a, b, c) = (n.x as f64, n.y as f64, n.z as f64);
        let d = -(n.dot(p) as f64);
        [
            a * a * w,
            a * b * w,
            a * c * w,
            a * d * w,
            b * b * w,
            b * c * w,
            b * d * w,
            c * c * w,
            c * d * w,
            d * d * w,
        ]
    };
    let add = |a: &mut Q, b: &Q| a.iter_mut().zip(b).for_each(|(x, y)| *x += y);
    let mut q: Vec<Q> = vec![[0.0; 10]; pos.len()];
    let mut edge_faces: HashMap<[u32; 2], Vec<usize>> = HashMap::new();
    for (f, t) in faces.iter().enumerate() {
        let (a, b, c) = (pos[t[0] as usize], pos[t[1] as usize], pos[t[2] as usize]);
        let cr = (b - a).cross(c - a);
        let area = cr.length() as f64 * 0.5;
        if area <= 0.0 {
            continue;
        }
        let pq = plane_q(cr.normalize(), a, area);
        for &v in t {
            add(&mut q[v as usize], &pq);
        }
        for k in 0..3 {
            let (u, v) = (t[k], t[(k + 1) % 3]);
            edge_faces.entry([u.min(v), u.max(v)]).or_default().push(f);
        }
    }
    // In order, so the quadrics sum the same way every run (a hash map's
    // order changes from run to run, and with it their last bits).
    let mut edges: Vec<[u32; 2]> = edge_faces.keys().copied().collect();
    edges.sort_unstable();
    // Borders: a steep plane along each open edge, so it stays put.
    for e in &edges {
        let fs = &edge_faces[e];
        if fs.len() == 1 {
            let t = faces[fs[0]];
            let (a, b) = (pos[e[0] as usize], pos[e[1] as usize]);
            let n = (pos[t[1] as usize] - pos[t[0] as usize])
                .cross(pos[t[2] as usize] - pos[t[0] as usize]);
            let across = (b - a).cross(n).normalize();
            if across.length() > 0.0 {
                let pq = plane_q(across, a, ((b - a).length_sq() as f64) * 10.0);
                add(&mut q[e[0] as usize], &pq);
                add(&mut q[e[1] as usize], &pq);
            }
        }
    }
    let error = |q: &Q, p: Vector3| -> f64 {
        let (x, y, z) = (p.x as f64, p.y as f64, p.z as f64);
        q[0] * x * x
            + 2.0 * q[1] * x * y
            + 2.0 * q[2] * x * z
            + 2.0 * q[3] * x
            + q[4] * y * y
            + 2.0 * q[5] * y * z
            + 2.0 * q[6] * y
            + q[7] * z * z
            + 2.0 * q[8] * z
            + q[9]
    };
    // The best point for an edge: the quadric's minimum when it has one,
    // else the better of the ends and the middle.
    let best = |qs: &Q, a: Vector3, b: Vector3| -> (f64, Vector3) {
        let m3 = [
            [qs[0], qs[1], qs[2]],
            [qs[1], qs[4], qs[5]],
            [qs[2], qs[5], qs[7]],
        ];
        let det = m3[0][0] * (m3[1][1] * m3[2][2] - m3[1][2] * m3[2][1])
            - m3[0][1] * (m3[1][0] * m3[2][2] - m3[1][2] * m3[2][0])
            + m3[0][2] * (m3[1][0] * m3[2][1] - m3[1][1] * m3[2][0]);
        let mut candidates = vec![a, b, (a + b) * 0.5];
        if det.abs() > 1e-12 {
            let r = [-qs[3], -qs[6], -qs[8]];
            let solve = |col: usize| {
                let mut mm = m3;
                for row in 0..3 {
                    mm[row][col] = r[row];
                }
                (mm[0][0] * (mm[1][1] * mm[2][2] - mm[1][2] * mm[2][1])
                    - mm[0][1] * (mm[1][0] * mm[2][2] - mm[1][2] * mm[2][0])
                    + mm[0][2] * (mm[1][0] * mm[2][1] - mm[1][1] * mm[2][0]))
                    / det
            };
            let p = Vector3::new(solve(0) as f32, solve(1) as f32, solve(2) as f32);
            // Only a minimum near the edge: far away is ill-conditioned.
            if p.distance_to((a + b) * 0.5) < 2.0 * a.distance_to(b).max(1e-6) {
                candidates.push(p);
            }
        }
        candidates
            .into_iter()
            .map(|p| (error(qs, p), p))
            .min_by(|x, y| x.0.partial_cmp(&y.0).unwrap_or(Ordering::Equal))
            .unwrap()
    };
    #[derive(PartialEq)]
    struct Item(f64, u32, u32, u32, u32);
    impl Eq for Item {}
    impl PartialOrd for Item {
        fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
            Some(self.cmp(o))
        }
    }
    impl Ord for Item {
        // Cheapest first, then by edge: a symmetric mesh has many edges of
        // one cost, and ties left to the heap's insertion order made the
        // result change from run to run.
        fn cmp(&self, o: &Self) -> Ordering {
            o.0.total_cmp(&self.0)
                .then_with(|| (o.1, o.2).cmp(&(self.1, self.2)))
        }
    }
    let mut stamp = vec![0u32; pos.len()];
    let mut heap = BinaryHeap::new();
    let push = |heap: &mut BinaryHeap<Item>,
                q: &Vec<Q>,
                pos: &Vec<Vector3>,
                stamp: &Vec<u32>,
                u: u32,
                v: u32| {
        let mut qs = q[u as usize];
        add(&mut qs, &q[v as usize]);
        let (cost, _) = best(&qs, pos[u as usize], pos[v as usize]);
        heap.push(Item(cost, u, v, stamp[u as usize], stamp[v as usize]));
    };
    for e in &edges {
        push(&mut heap, &q, &pos, &stamp, e[0], e[1]);
    }
    let neighbours = |vfaces: &Vec<Vec<usize>>,
                      faces: &Vec<[u32; 3]>,
                      alive: &Vec<bool>,
                      v: u32|
     -> std::collections::BTreeSet<u32> {
        vfaces[v as usize]
            .iter()
            .filter(|&&f| alive[f])
            .flat_map(|&f| faces[f])
            .filter(|&w| w != v)
            .collect()
    };
    let mut live = nf;
    let mut gone = vec![false; pos.len()];
    while live > target {
        let Some(Item(_, u, v, su, sv)) = heap.pop() else {
            break;
        };
        if gone[u as usize]
            || gone[v as usize]
            || stamp[u as usize] != su
            || stamp[v as usize] != sv
        {
            continue;
        }
        let shared: Vec<usize> = vfaces[u as usize]
            .iter()
            .copied()
            .filter(|&f| alive[f] && faces[f].contains(&v))
            .collect();
        if shared.is_empty() {
            continue;
        }
        // Link condition: the edge's ends share only its faces' far points.
        let (nu, nv) = (
            neighbours(&vfaces, &faces, &alive, u),
            neighbours(&vfaces, &faces, &alive, v),
        );
        if nu.intersection(&nv).count() != shared.len() {
            continue;
        }
        let mut qs = q[u as usize];
        add(&mut qs, &q[v as usize]);
        let (_, p) = best(&qs, pos[u as usize], pos[v as usize]);
        // No face turned over or squashed flat.
        let flips = vfaces[u as usize]
            .iter()
            .chain(&vfaces[v as usize])
            .filter(|&&f| alive[f] && !shared.contains(&f))
            .any(|&f| {
                let t = faces[f];
                let at = |w: u32| if w == u || w == v { p } else { pos[w as usize] };
                let before = (pos[t[1] as usize] - pos[t[0] as usize])
                    .cross(pos[t[2] as usize] - pos[t[0] as usize]);
                let after = (at(t[1]) - at(t[0])).cross(at(t[2]) - at(t[0]));
                after.length() < 1e-12 || before.normalize().dot(after.normalize()) < 0.2
            });
        if flips {
            continue;
        }
        for &f in &shared {
            alive[f] = false;
        }
        live -= shared.len();
        let moved: Vec<usize> = vfaces[v as usize]
            .iter()
            .copied()
            .filter(|&f| alive[f])
            .collect();
        for &f in &moved {
            for w in faces[f].iter_mut() {
                if *w == v {
                    *w = u;
                }
            }
        }
        vfaces[u as usize].retain(|&f| alive[f]);
        vfaces[u as usize].extend(moved);
        vfaces[v as usize].clear();
        gone[v as usize] = true;
        pos[u as usize] = p;
        q[u as usize] = qs;
        stamp[u as usize] += 1;
        for w in neighbours(&vfaces, &faces, &alive, u) {
            push(&mut heap, &q, &pos, &stamp, u, w);
        }
    }
    // Compacted: the points still used, attributes from the points kept.
    let kept: Vec<usize> = (0..nf).filter(|&f| alive[f]).collect();
    let mut remap = vec![u32::MAX; pos.len()];
    let mut point_src = Vec::new();
    for &f in &kept {
        for &w in &faces[f] {
            if remap[w as usize] == u32::MAX {
                remap[w as usize] = point_src.len() as u32;
                point_src.push(w as usize);
            }
        }
    }
    let out_faces: Vec<Vec<u32>> = kept
        .iter()
        .map(|&f| faces[f].iter().map(|&w| remap[w as usize]).collect())
        .collect();
    let mut out = Mesh::new(point_src.iter().map(|&w| pos[w]).collect(), &out_faces);
    out.point_attributes = m
        .point_attributes
        .iter()
        .map(|(k, c)| (k.clone(), c.gather(&point_src)))
        .collect();
    out.face_attributes = m
        .face_attributes
        .iter()
        .map(|(k, c)| (k.clone(), c.gather(&kept)))
        .collect();
    let corners: Vec<usize> = kept
        .iter()
        .flat_map(|&f| [3 * f, 3 * f + 1, 3 * f + 2])
        .collect();
    out.corner_attributes = m
        .corner_attributes
        .iter()
        .map(|(k, c)| (k.clone(), c.gather(&corners)))
        .collect();
    let _ = src;
    g.mesh = Some(out);
    g
}

/// Inset Faces (individual): each selected face shrunk inward by
/// `thickness` — its edges moved in parallel — and raised `depth` along its
/// normal, joined to its old edges by a ring of quads. The inner faces are
/// marked `top`, the ring `side`.
pub fn inset(geometry: &Geometry, selection: &Field, thickness: f32, depth: f32) -> Geometry {
    let mut g = geometry.clone();
    let Some(m) = &geometry.mesh else {
        return g;
    };
    let sel: Vec<bool> = selection
        .evaluate(&super::field::MeshContext {
            mesh: m,
            domain: super::geometry::Domain::Face,
        })
        .iter()
        .map(|v| v.as_bool())
        .collect();
    let normals = m.face_normals();
    let mut positions = m.positions.clone();
    let mut point_src: Vec<usize> = (0..m.positions.len()).collect();
    let mut faces: Vec<Vec<u32>> = Vec::new();
    let mut face_src = Vec::new();
    let mut corner_src: Vec<usize> = Vec::new();
    let (mut top, mut side) = (Vec::new(), Vec::new());
    for f in 0..m.faces_len() {
        let r = m.corner_range(f);
        let face = m.face(f).to_vec();
        if !sel[f] {
            faces.push(face);
            face_src.push(f);
            corner_src.extend(r);
            top.push(false);
            side.push(false);
            continue;
        }
        let n = normals[f];
        let k = face.len();
        let p = |i: usize| m.positions[face[i % k] as usize];
        let inner: Vec<u32> = (0..k)
            .map(|i| {
                let (prev, here, next) = (p(i + k - 1), p(i), p(i + 1));
                let in_prev = n.cross((here - prev).normalize());
                let in_next = n.cross((next - here).normalize());
                let bis = (in_prev + in_next).normalize();
                // Each edge moves `thickness` in: along the bisector by
                // thickness ÷ sin(half the angle).
                let step = thickness / bis.dot(in_next).max(0.1);
                positions.push(here + bis * step + n * depth);
                point_src.push(face[i] as usize);
                (positions.len() - 1) as u32
            })
            .collect();
        faces.push(inner.clone());
        face_src.push(f);
        corner_src.extend(r.clone());
        top.push(true);
        side.push(false);
        for i in 0..k {
            let j = (i + 1) % k;
            faces.push(vec![face[i], face[j], inner[j], inner[i]]);
            face_src.push(f);
            corner_src.extend([r.start + i, r.start + j, r.start + j, r.start + i]);
            top.push(false);
            side.push(true);
        }
    }
    let mut out = Mesh::new(positions.into_vec(), &faces);
    out.loose_edges = m.loose_edges.clone();
    out.point_attributes = m
        .point_attributes
        .iter()
        .map(|(k, c)| (k.clone(), c.gather(&point_src)))
        .collect();
    out.face_attributes = m
        .face_attributes
        .iter()
        .map(|(k, c)| (k.clone(), c.gather(&face_src)))
        .collect();
    out.corner_attributes = m
        .corner_attributes
        .iter()
        .map(|(k, c)| (k.clone(), c.gather(&corner_src)))
        .collect();
    out.face_attributes
        .insert("top".into(), Column::Bool(top.into()));
    out.face_attributes
        .insert("side".into(), Column::Bool(side.into()));
    g.mesh = Some(out);
    g
}

/// Smooth by Angle: smooth shading, the edges sharper than `angle`
/// radians kept hard — they are split, so each side shades by its own
/// faces.
pub fn smooth_by_angle(geometry: &Geometry, angle: f32) -> Geometry {
    let sharp = Field::input(super::texture::InputKind::EdgeAngleUnsigned).gt(angle);
    let split = super::nodes::split_edges(geometry, &sharp);
    super::nodes::set_shade_smooth(&split, &Field::from(true), true)
}

/// Bevel (all edges): every edge of the mesh cut off — see
/// [`bevel_edges`].
pub fn bevel(geometry: &Geometry, width: f32, segments: u32) -> Geometry {
    bevel_edges(geometry, &Field::from(true), width, segments)
}

/// Bevel: the selected edges (a field on the edge domain) cut off `width`
/// wide, rounded through `segments` steps along an arc through the old
/// edge. Each face is offset in its own plane from its bevelled edges;
/// where a corner has only some of its edges bevelled, it slides along the
/// others, and the faces on either side of such an edge share one point
/// on it (faces with no bevelled edge there gain it on their edge), so the
/// mesh stays whole. Each bevelled edge becomes a strip, each point where
/// bevelled edges meet a cap. An open border edge, selected, is bevelled
/// down onto a wall below the surface — a sheet's rim rounded over. The
/// new faces are marked `bevel`.
pub fn bevel_edges(geometry: &Geometry, selection: &Field, width: f32, segments: u32) -> Geometry {
    let mut g = geometry.clone();
    let Some(m) = &geometry.mesh else {
        return g;
    };
    let s = segments.clamp(1, 16) as usize;
    let normals = m.face_normals();
    let edges = m.edges();
    let picked: std::collections::HashSet<[u32; 2]> = selection
        .evaluate(&super::field::MeshContext {
            mesh: m,
            domain: super::geometry::Domain::Edge,
        })
        .iter()
        .zip(&edges)
        .filter(|(v, _)| v.as_bool())
        .map(|(_, e)| *e)
        .collect();
    let bevelled = |a: u32, b: u32| picked.contains(&[a.min(b), a.max(b)]);
    // Directed edges → their face.
    let mut directed: HashMap<(u32, u32), usize> = HashMap::new();
    for f in 0..m.faces_len() {
        let face = m.face(f);
        for i in 0..face.len() {
            directed.insert((face[i], face[(i + 1) % face.len()]), f);
        }
    }
    let mut vn = vec![Vector3::ZERO; m.positions.len()];
    for (f, &normal) in normals.iter().enumerate().take(m.faces_len()) {
        for &v in m.face(f) {
            vn[v as usize] = vn[v as usize] + normal;
        }
    }
    let vn: Vec<Vector3> = vn.iter().map(|n| n.normalize()).collect();
    let mut positions: Vec<Vector3> = m.positions.to_vec();
    // Slides: a point on an unbevelled edge {lo, hi} near end v, asked for
    // by the faces either side — averaged into one.
    let mut slide_sum: HashMap<([u32; 2], u32), (Vector3, f32)> = HashMap::new();
    // Each corner's point: (face, corner) → Corner.
    #[derive(Clone, Copy)]
    enum Corner {
        Original,
        Own(Vector3),
        Slide([u32; 2]),
    }
    let mut corners: Vec<Corner> = vec![Corner::Original; m.corner_verts.len()];
    for f in 0..m.faces_len() {
        let face = m.face(f);
        let k = face.len();
        let n = normals[f];
        for i in 0..k {
            let (prev, v, next) = (face[(i + k - 1) % k], face[i], face[(i + 1) % k]);
            let (p, here, q) = (
                m.positions[prev as usize],
                m.positions[v as usize],
                m.positions[next as usize],
            );
            let (bin, bout) = (bevelled(prev, v), bevelled(v, next));
            let c = m.face_offsets[f] as usize + i;
            corners[c] = match (bin, bout) {
                (true, true) => {
                    let in_prev = n.cross((here - p).normalize());
                    let in_next = n.cross((q - here).normalize());
                    let bis = (in_prev + in_next).normalize();
                    Corner::Own(here + bis * (width / bis.dot(in_next).max(0.1)))
                }
                (false, false) => Corner::Original,
                (bin, _) => {
                    // Slide along the unbevelled edge until `width` from the
                    // bevelled one.
                    let (along, other) = if bin { (q, p) } else { (p, q) };
                    let u = (along - here).normalize();
                    let d = (other - here).normalize();
                    let sin = u.cross(d).length().max(0.1);
                    let point = here + u * (width / sin);
                    let key = if bin {
                        [v.min(next), v.max(next)]
                    } else {
                        [prev.min(v), prev.max(v)]
                    };
                    let e = slide_sum.entry((key, v)).or_insert((Vector3::ZERO, 0.0));
                    e.0 = e.0 + point;
                    e.1 += 1.0;
                    Corner::Slide(key)
                }
            };
        }
    }
    let mut slide_point: HashMap<([u32; 2], u32), u32> = HashMap::new();
    let mut keys: Vec<&([u32; 2], u32)> = slide_sum.keys().collect();
    keys.sort();
    for key in keys {
        let (sum, n) = slide_sum[key];
        positions.push(sum * (1.0 / n));
        slide_point.insert(*key, (positions.len() - 1) as u32);
    }
    let mut own_point = vec![u32::MAX; m.corner_verts.len()];
    let corner_index = |c: usize, own_point: &Vec<u32>| -> u32 {
        let v = m.corner_verts[c];
        match corners[c] {
            Corner::Original => v,
            Corner::Own(_) => own_point[c],
            Corner::Slide(key) => slide_point[&(key, v)],
        }
    };
    for (c, corner) in corners.iter().enumerate() {
        if let Corner::Own(p) = corner {
            positions.push(*p);
            own_point[c] = (positions.len() - 1) as u32;
        }
    }
    let corner_of = |f: usize, v: u32| m.corner_range(f).find(|&c| m.corner_verts[c] == v).unwrap();
    // A wall point below each end of a bevelled open edge.
    let mut wall: HashMap<u32, u32> = HashMap::new();
    let mut border: Vec<(u32, u32)> = directed
        .keys()
        .filter(|(a, b)| !directed.contains_key(&(*b, *a)) && bevelled(*a, *b))
        .copied()
        .collect();
    border.sort();
    for (a, b) in border {
        for v in [a, b] {
            wall.entry(v).or_insert_with(|| {
                positions.push(m.positions[v as usize] - vn[v as usize] * width);
                (positions.len() - 1) as u32
            });
        }
    }
    let wall_of = |v: u32| wall[&v];
    // Arcs across a bevelled edge {lo, hi} at end v: from the lo→hi side
    // (a face's corner, or the wall) to the hi→lo side, through the old
    // point.
    let mut arcs: HashMap<([u32; 2], u32), Vec<u32>> = HashMap::new();
    let mut arc = |lo: u32,
                   hi: u32,
                   v: u32,
                   positions: &mut Vec<Vector3>,
                   own_point: &Vec<u32>|
     -> Vec<u32> {
        if let Some(a) = arcs.get(&([lo, hi], v)) {
            return a.clone();
        }
        let side = |a: u32, b: u32| match directed.get(&(a, b)) {
            Some(&f) => corner_index(corner_of(f, v), own_point),
            None => wall_of(v),
        };
        let (from, to) = (side(lo, hi), side(hi, lo));
        let (pa, pb, pc) = (
            positions[from as usize],
            positions[to as usize],
            m.positions[v as usize],
        );
        let mut out = vec![from];
        for k in 1..s {
            let t = k as f32 / s as f32;
            let u = 1.0 - t;
            positions.push(pa * (u * u) + pc * (2.0 * u * t) + pb * (t * t));
            out.push((positions.len() - 1) as u32);
        }
        out.push(to);
        arcs.insert(([lo, hi], v), out.clone());
        out
    };
    let mut faces: Vec<(Vec<u32>, Vector3, bool)> = Vec::new();
    // The faces, each with the slide points its unbevelled edges gained.
    for (f, &normal) in normals.iter().enumerate().take(m.faces_len()) {
        let r = m.corner_range(f);
        let k = r.len();
        let mut poly = Vec::new();
        for i in 0..k {
            let (c0, c1) = (r.start + i, r.start + (i + 1) % k);
            let (a, b) = (m.corner_verts[c0], m.corner_verts[c1]);
            let pa = corner_index(c0, &own_point);
            poly.push(pa);
            if !bevelled(a, b) {
                let key = [a.min(b), a.max(b)];
                for end in [a, b] {
                    if let Some(&sp) = slide_point.get(&(key, end))
                        && !poly.contains(&sp)
                        && sp != corner_index(c1, &own_point)
                    {
                        poly.push(sp);
                    }
                }
            }
        }
        poly.dedup();
        if poly.len() >= 3 {
            faces.push((poly, normal, false));
        }
    }
    // Strips along the bevelled edges.
    let mut sel: Vec<[u32; 2]> = picked.iter().copied().collect();
    sel.sort();
    for [lo, hi] in sel {
        let fa = directed.get(&(lo, hi)).copied();
        let fb = directed.get(&(hi, lo)).copied();
        let (want, ok) = match (fa, fb) {
            (Some(a), Some(b)) => (normals[a] + normals[b], true),
            (Some(f), None) | (None, Some(f)) => {
                // Out across the border, and up.
                let (x, y) = if fa.is_some() { (lo, hi) } else { (hi, lo) };
                let d = (m.positions[y as usize] - m.positions[x as usize]).normalize();
                (normals[f] + d.cross(normals[f]), true)
            }
            _ => (Vector3::UP, false),
        };
        if !ok {
            continue;
        }
        let at_lo = arc(lo, hi, lo, &mut positions, &own_point);
        let at_hi = arc(lo, hi, hi, &mut positions, &own_point);
        for k in 0..s {
            faces.push((
                vec![at_lo[k], at_lo[k + 1], at_hi[k + 1], at_hi[k]],
                want,
                true,
            ));
        }
    }
    // Caps: round each point with a bevelled edge, its faces in order.
    let mut capped = vec![false; m.positions.len()];
    for f0 in 0..m.faces_len() {
        for &v in m.face(f0) {
            if capped[v as usize] {
                continue;
            }
            capped[v as usize] = true;
            let around: Vec<u32> = edges
                .iter()
                .filter(|e| e[0] == v || e[1] == v)
                .map(|e| if e[0] == v { e[1] } else { e[0] })
                .collect();
            if !around.iter().any(|&u| bevelled(v, u)) {
                continue;
            }
            // Walk back to a border, if there is one: start at the face
            // whose next edge has no twin.
            let next_of = |f: usize| {
                let c = corner_of(f, v);
                let r = m.corner_range(f);
                m.corner_verts[if c + 1 == r.end { r.start } else { c + 1 }]
            };
            let prev_of = |f: usize| {
                let c = corner_of(f, v);
                let r = m.corner_range(f);
                m.corner_verts[if c == r.start { r.end - 1 } else { c - 1 }]
            };
            let mut start = f0;
            for _ in 0..=m.faces_len() {
                match directed.get(&(next_of(start), v)) {
                    Some(&g) if g != f0 => start = g,
                    Some(_) => break,
                    None => break,
                }
            }
            let open = !directed.contains_key(&(next_of(start), v));
            let mut ring: Vec<u32> = Vec::new();
            let mut want = vn[v as usize];
            if open {
                let first = next_of(start);
                if bevelled(v, first) {
                    let mut a = arc(v.min(first), v.max(first), v, &mut positions, &own_point);
                    // From the wall to the face.
                    if a.first() != Some(&wall_of(v)) {
                        a.reverse();
                    }
                    a.pop();
                    ring.extend(a);
                } else {
                    ring.push(v);
                }
            }
            let mut f = start;
            for _ in 0..=m.faces_len() {
                want = want + normals[f];
                ring.push(corner_index(corner_of(f, v), &own_point));
                let p = prev_of(f);
                let across = directed.get(&(v, p)).copied();
                if bevelled(v, p) {
                    let mut a = arc(v.min(p), v.max(p), v, &mut positions, &own_point);
                    if a.first() != Some(&corner_index(corner_of(f, v), &own_point)) {
                        a.reverse();
                    }
                    a.remove(0);
                    if across.is_some() {
                        a.pop();
                    }
                    ring.extend(a);
                } else if across.is_none() {
                    ring.push(v);
                }
                match across {
                    Some(gf) if gf == start => break,
                    Some(gf) => f = gf,
                    None => break,
                }
            }
            ring.dedup();
            if ring.len() > 1 && ring.first() == ring.last() {
                ring.pop();
            }
            if ring.len() < 3 {
                continue;
            }
            if s > 1 {
                let mean = ring
                    .iter()
                    .fold(Vector3::ZERO, |a, &i| a + positions[i as usize])
                    * (1.0 / ring.len() as f32);
                positions.push(mean + (m.positions[v as usize] - mean) * 0.5);
                let c = (positions.len() - 1) as u32;
                for k in 0..ring.len() {
                    faces.push((vec![ring[k], ring[(k + 1) % ring.len()], c], want, true));
                }
            } else {
                faces.push((ring, want, true));
            }
        }
    }
    // Each new face wound to face the way the surface did there; points
    // nothing uses dropped.
    let mut out_faces = Vec::with_capacity(faces.len());
    let mut is_bevel = Vec::with_capacity(faces.len());
    for (mut face, want, bev) in faces {
        if bev {
            let mut n = Vector3::ZERO;
            for i in 0..face.len() {
                n = n + positions[face[i] as usize]
                    .cross(positions[face[(i + 1) % face.len()] as usize]);
            }
            if n.dot(want) < 0.0 {
                face.reverse();
            }
        }
        out_faces.push(face);
        is_bevel.push(bev);
    }
    let mut used = vec![false; positions.len()];
    for f in &out_faces {
        for &v in f {
            used[v as usize] = true;
        }
    }
    let mut remap = vec![u32::MAX; positions.len()];
    let mut kept = Vec::new();
    for (i, u) in used.iter().enumerate() {
        if *u {
            remap[i] = kept.len() as u32;
            kept.push(positions[i]);
        }
    }
    let out_faces: Vec<Vec<u32>> = out_faces
        .iter()
        .map(|f| f.iter().map(|&v| remap[v as usize]).collect())
        .collect();
    let mut out = Mesh::new(kept, &out_faces);
    let smooth: Vec<bool> = is_bevel.iter().map(|b| *b && s > 1).collect();
    out.face_attributes
        .insert("shade_smooth".into(), Column::Bool(smooth.into()));
    out.face_attributes
        .insert("bevel".into(), Column::Bool(is_bevel.into()));
    g.mesh = Some(out);
    g
}

/// Inset Faces as a region: the selected faces inset together — the ring
/// of new faces only round the region's border, its inside raised by
/// `depth`, each border point moved in along the border's bisector so
/// the border keeps `thickness` from where it was.
pub fn inset_region(
    geometry: &Geometry,
    selection: &Field,
    thickness: f32,
    depth: f32,
) -> Geometry {
    let mut g = geometry.clone();
    let Some(m) = &geometry.mesh else {
        return g;
    };
    let sel: Vec<bool> = selection
        .evaluate(&super::field::MeshContext {
            mesh: m,
            domain: super::geometry::Domain::Face,
        })
        .iter()
        .map(|v| v.as_bool())
        .collect();
    let normals = m.face_normals();
    let mut in_region: HashMap<(u32, u32), usize> = HashMap::new();
    for f in (0..m.faces_len()).filter(|&f| sel[f]) {
        let face = m.face(f);
        for i in 0..face.len() {
            in_region.insert(
                (face[i], face[(i + 1) % face.len()]),
                m.face_offsets[f] as usize + i,
            );
        }
    }
    // The border: region edges whose twin is not in the region.
    let border: Vec<(u32, u32)> = in_region
        .keys()
        .filter(|(a, b)| !in_region.contains_key(&(*b, *a)))
        .copied()
        .collect();
    let mut outgoing: HashMap<u32, Vec<u32>> = HashMap::new();
    let mut incoming: HashMap<u32, Vec<u32>> = HashMap::new();
    for &(a, b) in &border {
        outgoing.entry(a).or_default().push(b);
        incoming.entry(b).or_default().push(a);
    }
    // Each region point's normal: the mean of its selected faces'.
    let mut vn = vec![Vector3::ZERO; m.positions.len()];
    for f in (0..m.faces_len()).filter(|&f| sel[f]) {
        for &v in m.face(f) {
            vn[v as usize] = vn[v as usize] + normals[f];
        }
    }
    let mut positions = m.positions.clone();
    let mut point_src: Vec<usize> = (0..m.positions.len()).collect();
    let mut moved_to: HashMap<u32, u32> = HashMap::new();
    let mut region_points: Vec<u32> = in_region.keys().map(|e| e.0).collect();
    region_points.sort();
    region_points.dedup();
    for &v in &region_points {
        let n = vn[v as usize].normalize();
        let p = m.positions[v as usize];
        match (
            incoming.get(&v).map(|x| x.as_slice()),
            outgoing.get(&v).map(|x| x.as_slice()),
        ) {
            (Some([x]), Some([y])) => {
                let in_prev = n.cross((p - m.positions[*x as usize]).normalize());
                let in_next = n.cross((m.positions[*y as usize] - p).normalize());
                let bis = (in_prev + in_next).normalize();
                let step = thickness / bis.dot(in_next).max(0.1);
                positions.push(p + bis * step + n * depth);
                point_src.push(v as usize);
                moved_to.insert(v, (positions.len() - 1) as u32);
            }
            (None, None) => positions[v as usize] = p + n * depth,
            // A pinch (two border loops through one point): raised only.
            _ => {
                positions.push(p + n * depth);
                point_src.push(v as usize);
                moved_to.insert(v, (positions.len() - 1) as u32);
            }
        }
    }
    let mut faces = Vec::new();
    let mut face_src = Vec::new();
    let mut corner_src = Vec::new();
    let (mut top, mut side) = (Vec::new(), Vec::new());
    for (f, &selected) in sel.iter().enumerate().take(m.faces_len()) {
        let face: Vec<u32> = m
            .face(f)
            .iter()
            .map(|&v| {
                if selected {
                    *moved_to.get(&v).unwrap_or(&v)
                } else {
                    v
                }
            })
            .collect();
        faces.push(face);
        face_src.push(f);
        corner_src.extend(m.corner_range(f));
        top.push(selected);
        side.push(false);
    }
    let mut border = border;
    border.sort();
    for (a, b) in border {
        let c = in_region[&(a, b)];
        let f = (0..m.faces_len())
            .find(|&f| m.corner_range(f).contains(&c))
            .unwrap();
        let r = m.corner_range(f);
        let cn = if c + 1 == r.end { r.start } else { c + 1 };
        faces.push(vec![a, b, moved_to[&b], moved_to[&a]]);
        face_src.push(f);
        corner_src.extend([c, cn, cn, c]);
        top.push(false);
        side.push(true);
    }
    let mut out = Mesh::new(positions.into_vec(), &faces);
    out.loose_edges = m.loose_edges.clone();
    out.point_attributes = m
        .point_attributes
        .iter()
        .map(|(k, c)| (k.clone(), c.gather(&point_src)))
        .collect();
    out.face_attributes = m
        .face_attributes
        .iter()
        .map(|(k, c)| (k.clone(), c.gather(&face_src)))
        .collect();
    out.corner_attributes = m
        .corner_attributes
        .iter()
        .map(|(k, c)| (k.clone(), c.gather(&corner_src)))
        .collect();
    out.face_attributes
        .insert("top".into(), Column::Bool(top.into()));
    out.face_attributes
        .insert("side".into(), Column::Bool(side.into()));
    g.mesh = Some(out);
    g
}
