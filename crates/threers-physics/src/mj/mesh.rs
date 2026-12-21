//! A mesh as MuJoCo's compiler leaves it (`mjCMesh::Process`): its convex
//! hull as a vertex graph (MuJoCo asks qhull, which `qhull.rs` follows; a
//! hull built here stands in where qhull gives up), its
//! coplanar hull triangles merged into polygons, and its vertices moved to
//! their centre of mass and turned to their principal axes, then narrowed
//! to single precision. The collider climbs the graph for support points
//! and clips the polygons for multi-point contacts.

use super::math::*;
use threers::loaders::robot::{MeshInertia, MeshSource};

/// The hull's vertex graph, as MuJoCo's `mesh_graph` lays it out.
#[derive(Debug, Clone)]
pub struct Graph {
    /// Each hull vertex's first entry in `edge_localid`.
    pub vert_edgeadr: Vec<usize>,
    /// Each hull vertex's index among the mesh's vertices.
    pub vert_globalid: Vec<usize>,
    /// Each hull vertex's neighbours (hull indices), each list ended by -1.
    pub edge_localid: Vec<i32>,
    /// The hull's triangles, outward, by mesh vertex.
    pub faces: Vec<[usize; 3]>,
}

/// A compiled mesh.
#[derive(Debug, Clone)]
pub struct MeshData {
    /// Vertices in the mesh's principal frame, single precision.
    pub vert: Vec<[f32; 3]>,
    /// The frame taken out of the file's vertices: their centre of mass
    /// and principal axes.
    pub pos: V3,
    pub quat: Q4,
    /// The vertices' box (min, max) in that frame, double precision.
    pub aamm: [f64; 6],
    /// Volume (a shell's area), and the half-sizes of the box of the same
    /// inertia (`boxsz`), which is where a mesh geom's inertia comes from.
    pub volume: f64,
    pub boxsz: V3,
    pub graph: Option<Graph>,
    /// Hull polygons by mesh vertex, and their outward normals.
    pub polyvert: Vec<Vec<usize>>,
    pub polynormal: Vec<V3>,
    /// Each vertex's polygons.
    pub polymap: Vec<Vec<usize>>,
    /// The hull vertex farthest toward each of the 27 directions of a
    /// 3×3×3 grid (`mesh_extrema`): where hill climbing starts.
    pub extrema: [usize; 27],
    /// Its triangles, their hierarchy, and — for a mesh an `sdf` geom
    /// uses — the signed-distance octree around it.
    pub faces: Vec<[usize; 3]>,
    pub bvh: super::sdf_build::Bvh,
    pub octree: Option<super::sdf_build::Octree>,
    /// The file's normals, scaled, made unit and turned into the
    /// principal frame (`mesh_normal`), single precision.
    pub normal: Vec<[f32; 3]>,
}

impl MeshData {
    /// Whether support points climb the graph (MuJoCo's
    /// `mjMESH_HILLCLIMB_MIN`) rather than search every vertex.
    pub fn hillclimb(&self) -> bool {
        self.graph.is_some() && self.vert.len() >= 10
    }
}

/// MuJoCo's `triangle`: area, unit normal and centre of a triangle; zero
/// area for a degenerate one.
fn triangle(v1: V3, v2: V3, v3: V3) -> (f64, V3, V3) {
    let center = [
        (v1[0] + v2[0] + v3[0]) / 3.0,
        (v1[1] + v2[1] + v3[1]) / 3.0,
        (v1[2] + v2[2] + v3[2]) / 3.0,
    ];
    let mut normal = cross(sub(v2, v1), sub(v3, v1));
    let len = norm(normal);
    if len < MINVAL {
        return (0.0, normal, center);
    }
    for x in &mut normal {
        *x /= len;
    }
    (0.5 * len, normal, center)
}

/// Compile a mesh as MuJoCo does, or why it has none.
pub fn process(src: &MeshSource, needsdf: bool) -> Result<MeshData, String> {
    let no = |why: &str| Err(why.to_string());
    let mut dvert: Vec<V3> = src.vertices.iter().map(|v| v.map(f64::from)).collect();
    if dvert.len() < 4 {
        return no("at least 4 vertices required");
    }
    // qhull's own lists; where it gives up, a hull of this file's making,
    // whose order is not qhull's.
    let graph = match super::qhull::qhull(&dvert, src.max_hull_vert) {
        Some(h) => Some(graph_from_qhull(dvert.len(), &h)),
        None if src.max_hull_vert.is_some() => {
            return no("no convex hull of at most maxhullvert vertices")
        }
        None => hull(&dvert).map(|h| make_graph(dvert.len(), &h)),
    };
    let faces: Vec<[usize; 3]> = if src.faces.is_empty() {
        match &graph {
            Some(g) => g.faces.clone(),
            None => return no("its vertices have no convex hull"),
        }
    } else {
        src.faces.iter().map(|f| f.map(|i| i as usize)).collect()
    };
    let (mut graph, mut faces) = (graph, faces);
    let (mut polyvert, polymap) = make_polygons(&dvert, graph.as_ref().map_or(&[], |g| &g.faces));
    // A scale that mirrors turns every winding over.
    if src.scale[0] * src.scale[1] * src.scale[2] <= 0.0 {
        for f in faces
            .iter_mut()
            .chain(graph.iter_mut().flat_map(|g| &mut g.faces))
        {
            f.swap(1, 2);
        }
        for p in &mut polyvert {
            p[1..].reverse();
        }
    }
    let hull_faces: &[[usize; 3]] = graph.as_ref().map_or(&[], |g| &g.faces);

    // The asset's reference frame, then its scale (`ApplyTransformations`).
    let reference = src.reference.map(|(pos, mut quat)| {
        normvec(&mut quat);
        (
            pos,
            (quat != [1.0, 0.0, 0.0, 0.0]).then(|| user_quat_to_mat(quat)),
        )
    });
    if let Some((pos, rot)) = &reference {
        for v in &mut dvert {
            *v = sub(*v, *pos);
            if let Some(rot) = rot {
                *v = mat_t_vec(rot, *v);
            }
        }
    }
    let scale = src.scale;
    if scale != [1.0; 3] {
        for v in &mut dvert {
            for k in 0..3 {
                v[k] *= scale[k];
            }
        }
    }

    // Centroid of the faces, then volume and centre of mass.
    let mut facecen = [0.0; 3];
    let mut total_area = 0.0;
    for f in &faces {
        let (area, _, center) = triangle(dvert[f[0]], dvert[f[1]], dvert[f[2]]);
        for k in 0..3 {
            facecen[k] += area * center[k];
        }
        total_area += area;
    }
    if total_area >= MINVAL {
        for x in &mut facecen {
            *x /= total_area;
        }
    }
    if total_area < MINVAL {
        return no("mesh surface area is too small");
    }
    let kind = src.inertia;
    let solid: &[[usize; 3]] = if kind == MeshInertia::Convex {
        hull_faces
    } else {
        &faces
    };
    if kind == MeshInertia::Exact && inconsistent(&dvert, &faces) {
        return no("faces of mesh have inconsistent orientation");
    }
    // A pyramid's volume (a shell's triangle's area).
    let weigh = |area: f64, normal: V3, from: V3| match kind {
        MeshInertia::Shell => area,
        MeshInertia::Legacy => (dot(from, normal) * area / 3.0).abs(),
        _ => dot(from, normal) * area / 3.0,
    };
    let mut com = [0.0; 3];
    let mut total_volume = 0.0;
    for f in solid {
        let (area, normal, center) = triangle(dvert[f[0]], dvert[f[1]], dvert[f[2]]);
        let volume = weigh(area, normal, sub(center, facecen));
        total_volume += volume;
        for k in 0..3 {
            com[k] += volume * (center[k] * 3.0 / 4.0 + facecen[k] / 4.0);
        }
    }
    if total_volume >= MINVAL {
        for x in &mut com {
            *x /= total_volume;
        }
    }

    if total_volume < MINVAL {
        return no(if kind == MeshInertia::Shell {
            "mesh surface area is too small"
        } else if total_volume < 0.0 {
            "mesh volume is negative (misoriented triangles)"
        } else {
            "mesh volume is too small. Try setting inertia to shell"
        });
    }

    // Inertia about the centre of mass, and its principal axes.
    const K: [[usize; 2]; 6] = [[0, 0], [1, 1], [2, 2], [0, 1], [0, 2], [1, 2]];
    let mut p = [0.0; 6];
    let mut volume = 0.0;
    let share = if kind == MeshInertia::Shell {
        12.0
    } else {
        20.0
    };
    for f in solid {
        let (d, e, ff) = (
            sub(dvert[f[0]], com),
            sub(dvert[f[1]], com),
            sub(dvert[f[2]], com),
        );
        let (area, normal, center) = triangle(d, e, ff);
        let v = weigh(area, normal, center);
        volume += v;
        for j in 0..6 {
            let (a, b) = (K[j][0], K[j][1]);
            p[j] += v / share
                * (2.0 * (d[a] * d[b] + e[a] * e[b] + ff[a] * ff[b])
                    + d[a] * e[b]
                    + d[b] * e[a]
                    + d[a] * ff[b]
                    + d[b] * ff[a]
                    + e[a] * ff[b]
                    + e[b] * ff[a]);
        }
    }
    let inert = [p[1] + p[2], p[0] + p[2], p[0] + p[1], -p[3], -p[4], -p[5]];
    let full = [
        inert[0], inert[3], inert[4], inert[3], inert[1], inert[5], inert[4], inert[5], inert[2],
    ];
    // The vertices are single precision, so the axes stop at 1e-7.
    let (eigval, quat) = eig3_tol(&full, 1e-7);
    let boxsz = [
        0.5 * (6.0 * (eigval[1] + eigval[2] - eigval[0]) / volume).sqrt(),
        0.5 * (6.0 * (eigval[0] + eigval[2] - eigval[1]) / volume).sqrt(),
        0.5 * (6.0 * (eigval[0] + eigval[1] - eigval[2]) / volume).sqrt(),
    ];

    // A mesh made from a distance field keeps the field's frame.
    let (com, quat) = if src.keep_frame {
        ([0.0; 3], [1.0, 0.0, 0.0, 0.0])
    } else {
        (com, quat)
    };
    // Move the vertices into that frame.
    let rot = user_quat_to_mat([quat[0], -quat[1], -quat[2], -quat[3]]);
    let mut aamm = [
        f64::INFINITY,
        f64::INFINITY,
        f64::INFINITY,
        -f64::INFINITY,
        -f64::INFINITY,
        -f64::INFINITY,
    ];
    for v in &mut dvert {
        *v = mat_vec(&rot, sub(*v, com));
        for k in 0..3 {
            aamm[k] = aamm[k].min(v[k]);
            aamm[k + 3] = aamm[k + 3].max(v[k]);
        }
    }
    let polynormal = polyvert.iter().map(|p| polygon_normal(&dvert, p)).collect();
    // Normals: covectors under the scale, made unit in single precision,
    // then turned with the vertices.
    let normal: Vec<[f32; 3]> = src
        .normals
        .iter()
        .map(|n0| {
            let mut n = *n0;
            if let Some((_, Some(rot))) = &reference {
                n = mat_t_vec(rot, n.map(f64::from)).map(|x| x as f32);
            }
            if scale != [1.0; 3] {
                for k in 0..3 {
                    n[k] = (n[k] as f64 / scale[k]) as f32;
                }
            }
            let len = n[0] * n[0] + n[1] * n[1] + n[2] * n[2];
            if (len as f64) > MINVAL {
                let scl = 1.0 / len.sqrt();
                for x in &mut n {
                    *x *= scl;
                }
            } else {
                n = [0.0, 0.0, 1.0];
            }
            mat_vec(&rot, n.map(f64::from)).map(|x| x as f32)
        })
        .collect();
    let bvh = super::sdf_build::mesh_bvh(&dvert, &faces);
    let octree = needsdf.then(|| super::sdf_build::octree(&dvert, &faces, &aamm, &bvh, 6));
    let vert: Vec<[f32; 3]> = dvert.iter().map(|v| v.map(|x| x as f32)).collect();

    // The grid's extreme hull vertices, in single precision as MuJoCo
    // finds them.
    let mut extrema = [0usize; 27];
    let mut best = [f32::MIN; 27];
    for (local, &global) in graph.iter().flat_map(|g| &g.vert_globalid).enumerate() {
        let [x, y, z] = vert[global];
        let mut k = 0;
        for cx in -1..=1 {
            for cy in -1..=1 {
                for cz in -1..=1 {
                    let d = x * cx as f32 + y * cy as f32 + z * cz as f32;
                    if d > best[k] {
                        best[k] = d;
                        extrema[k] = local;
                    }
                    k += 1;
                }
            }
        }
    }
    Ok(MeshData {
        vert,
        pos: com,
        quat,
        aamm,
        volume,
        boxsz,
        graph,
        polyvert,
        polynormal,
        polymap,
        extrema,
        faces,
        bvh,
        octree,
        normal,
    })
}

/// Whether two faces run along an edge the same way.
fn inconsistent(dvert: &[V3], faces: &[[usize; 3]]) -> bool {
    let mut edges: Vec<(usize, usize)> = faces
        .iter()
        .filter(|f| triangle(dvert[f[0]], dvert[f[1]], dvert[f[2]]).0 > MINVAL.sqrt())
        .flat_map(|f| [(f[0], f[1]), (f[1], f[2]), (f[2], f[0])])
        .collect();
    edges.sort_unstable();
    edges.windows(2).any(|w| w[0] == w[1])
}

/// A polygon's unit normal by Newell's method (`MakePolygonNormals`).
fn polygon_normal(dvert: &[V3], poly: &[usize]) -> V3 {
    let mut n = [0.0; 3];
    let nvert = poly.len();
    for j in 0..nvert {
        let v0 = dvert[poly[j]];
        let v1 = dvert[poly[(j + 1) % nvert]];
        n[0] += (v0[1] - v1[1]) * (v0[2] + v1[2]);
        n[1] += (v0[2] - v1[2]) * (v0[0] + v1[0]);
        n[2] += (v0[0] - v1[0]) * (v0[1] + v1[1]);
    }
    let nrm = dot(n, n).sqrt();
    if nrm < 1e-14 {
        return [1.0, 0.0, 0.0];
    }
    [n[0] / nrm, n[1] / nrm, n[2] / nrm]
}

/// The convex hull of `p` as outward triangles, by incremental insertion;
/// points within a hair of the hull are left off it, as qhull leaves its
/// coplanar points. `None` for points that span no volume.
fn hull(p: &[V3]) -> Option<Vec<[usize; 3]>> {
    let n = p.len();
    let size = p
        .iter()
        .flat_map(|v| v.iter())
        .fold(0.0f64, |m, x| m.max(x.abs()))
        .max(MINVAL);
    let eps = 1e-11 * size;

    // A starting tetrahedron of well-spread points.
    let i0 = (0..n).min_by(|&a, &b| p[a][0].total_cmp(&p[b][0]))?;
    let i1 = (0..n).max_by(|&a, &b| norm(sub(p[a], p[i0])).total_cmp(&norm(sub(p[b], p[i0]))))?;
    let axis = sub(p[i1], p[i0]);
    if norm(axis) < eps {
        return None;
    }
    let off_line = |i: usize| norm(cross(axis, sub(p[i], p[i0])));
    let i2 = (0..n).max_by(|&a, &b| off_line(a).total_cmp(&off_line(b)))?;
    if off_line(i2) < eps * norm(axis) {
        return None;
    }
    let pn = cross(axis, sub(p[i2], p[i0]));
    let off_plane = |i: usize| dot(pn, sub(p[i], p[i0])).abs();
    let i3 = (0..n).max_by(|&a, &b| off_plane(a).total_cmp(&off_plane(b)))?;
    if off_plane(i3) < eps * norm(pn) {
        return None;
    }

    struct Face {
        v: [usize; 3],
        n: V3,
        d: f64,
        alive: bool,
    }
    let make = |v: [usize; 3]| {
        let mut nn = cross(sub(p[v[1]], p[v[0]]), sub(p[v[2]], p[v[0]]));
        let len = norm(nn);
        if len > 0.0 {
            nn = scl(nn, 1.0 / len);
        }
        Face {
            v,
            n: nn,
            d: dot(nn, p[v[0]]),
            alive: true,
        }
    };
    let mut faces: Vec<Face> = Vec::new();
    let mut edges: std::collections::HashMap<(usize, usize), usize> =
        std::collections::HashMap::new();
    let tet = [i0, i1, i2, i3];
    for (k, &opp) in tet.iter().enumerate().rev() {
        let mut v = [0usize; 3];
        let mut c = 0;
        for (j, &t) in tet.iter().enumerate() {
            if j != k {
                v[c] = t;
                c += 1;
            }
        }
        let mut f = make(v);
        if dot(f.n, p[opp]) - f.d > 0.0 {
            v.swap(1, 2);
            f = make(v);
        }
        for e in 0..3 {
            edges.insert((f.v[e], f.v[(e + 1) % 3]), faces.len());
        }
        faces.push(f);
    }

    // Quickhull: each point waits outside one face; a face's farthest
    // point is added, the faces it sees replaced by a fan to their horizon,
    // and their waiting points handed to the new faces.
    let mut outside: Vec<Vec<usize>> = vec![Vec::new(); faces.len()];
    for i in 0..n {
        if tet.contains(&i) {
            continue;
        }
        if let Some(f) = (0..faces.len()).find(|&f| dot(faces[f].n, p[i]) - faces[f].d > eps) {
            outside[f].push(i);
        }
    }
    let mut pending: Vec<usize> = (0..faces.len())
        .filter(|&f| !outside[f].is_empty())
        .collect();
    while let Some(f0) = pending.pop() {
        if !faces[f0].alive || outside[f0].is_empty() {
            continue;
        }
        let pts = &outside[f0];
        let i = *pts
            .iter()
            .max_by(|&&a, &&b| {
                (dot(faces[f0].n, p[a]) - faces[f0].d)
                    .total_cmp(&(dot(faces[f0].n, p[b]) - faces[f0].d))
            })
            .unwrap();
        // The faces `i` sees, found across shared edges from `f0`.
        let mut visible = vec![f0];
        let mut seen = std::collections::HashSet::from([f0]);
        let mut k = 0;
        while k < visible.len() {
            let v = faces[visible[k]].v;
            k += 1;
            for e in 0..3 {
                let (a, b) = (v[e], v[(e + 1) % 3]);
                if let Some(&g) = edges.get(&(b, a))
                    && faces[g].alive
                    && !seen.contains(&g)
                {
                    seen.insert(g);
                    if dot(faces[g].n, p[i]) - faces[g].d > eps {
                        visible.push(g);
                    }
                }
            }
        }
        let vis: std::collections::HashSet<usize> = visible.iter().copied().collect();
        let mut horizon = Vec::new();
        for &f in &visible {
            let v = faces[f].v;
            for e in 0..3 {
                let (a, b) = (v[e], v[(e + 1) % 3]);
                let across = edges.get(&(b, a)).copied();
                if across.is_none_or(|g| !vis.contains(&g)) {
                    horizon.push((a, b));
                }
            }
        }
        let mut orphans = Vec::new();
        for &f in &visible {
            faces[f].alive = false;
            orphans.append(&mut outside[f]);
            let v = faces[f].v;
            for e in 0..3 {
                let key = (v[e], v[(e + 1) % 3]);
                if edges.get(&key) == Some(&f) {
                    edges.remove(&key);
                }
            }
        }
        let first = faces.len();
        for (a, b) in horizon {
            let f = make([a, b, i]);
            for e in 0..3 {
                edges.insert((f.v[e], f.v[(e + 1) % 3]), faces.len());
            }
            faces.push(f);
            outside.push(Vec::new());
        }
        for q in orphans {
            if q == i {
                continue;
            }
            if let Some(f) =
                (first..faces.len()).find(|&f| dot(faces[f].n, p[q]) - faces[f].d > eps)
            {
                outside[f].push(q);
            }
        }
        for f in first..faces.len() {
            if !outside[f].is_empty() {
                pending.push(f);
            }
        }
    }
    Some(faces.into_iter().filter(|f| f.alive).map(|f| f.v).collect())
}

/// `MakeGraph` over qhull's lists: hull vertices in the order of qhull's
/// vertex list, each with the vertices of its facets (in the order of its
/// own facet set, each facet's vertex set in order), and the facets as triangles, the
/// first two vertices swapped for a `toporient` facet.
fn graph_from_qhull(nvert: usize, h: &super::qhull::Hull) -> Graph {
    let vert_globalid = h.vertices.clone();
    let mut local = vec![usize::MAX; nvert];
    for (l, &g) in vert_globalid.iter().enumerate() {
        local[g] = l;
    }
    let mut vert_edgeadr = Vec::with_capacity(vert_globalid.len());
    let mut edge_globalid: Vec<i32> = Vec::new();
    for (&g, facets) in vert_globalid.iter().zip(&h.neighbors) {
        vert_edgeadr.push(edge_globalid.len());
        let start = edge_globalid.len();
        for &f in facets {
            for &v in &h.facets[f].0 {
                if v != g && !edge_globalid[start..].contains(&(v as i32)) {
                    edge_globalid.push(v as i32);
                }
            }
        }
        edge_globalid.push(-1);
    }
    let edge_localid = edge_globalid
        .iter()
        .map(|&e| if e >= 0 { local[e as usize] as i32 } else { -1 })
        .collect();
    let faces = h
        .facets
        .iter()
        .map(|&(v, toporient)| if toporient { [v[1], v[0], v[2]] } else { v })
        .collect();
    Graph {
        vert_edgeadr,
        vert_globalid,
        edge_localid,
        faces,
    }
}

/// MuJoCo's graph of a hull: its vertices in mesh order, each with the
/// vertices it shares a triangle with.
fn make_graph(nvert: usize, faces: &[[usize; 3]]) -> Graph {
    let mut on_hull = vec![false; nvert];
    for f in faces {
        for &v in f {
            on_hull[v] = true;
        }
    }
    let vert_globalid: Vec<usize> = (0..nvert).filter(|&v| on_hull[v]).collect();
    let mut local = vec![usize::MAX; nvert];
    for (l, &g) in vert_globalid.iter().enumerate() {
        local[g] = l;
    }
    let mut vert_edgeadr = Vec::with_capacity(vert_globalid.len());
    let mut edge_localid = Vec::new();
    for &g in &vert_globalid {
        vert_edgeadr.push(edge_localid.len());
        let start = edge_localid.len();
        for f in faces.iter().filter(|f| f.contains(&g)) {
            for &v in f {
                let l = local[v] as i32;
                if v != g && !edge_localid[start..].contains(&l) {
                    edge_localid.push(l);
                }
            }
        }
        edge_localid.push(-1);
    }
    Graph {
        vert_edgeadr,
        vert_globalid,
        edge_localid,
        faces: faces.to_vec(),
    }
}

/// MuJoCo's `MakePolygons`: hull triangles grouped by their normal's
/// rounded angles, each group traced into its boundary loops; and each
/// vertex's polygons, which count the vertices inside a polygon too.
fn make_polygons(dvert: &[V3], faces: &[[usize; 3]]) -> (Vec<Vec<usize>>, Vec<Vec<usize>>) {
    const TOL: f64 = 0.01;
    let mut keys: Vec<(u64, u64)> = Vec::new();
    let mut polys: Vec<Polygon> = Vec::new();
    for f in faces {
        let (v1, v2, v3) = (dvert[f[0]], dvert[f[1]], dvert[f[2]]);
        let mut normal = cross(sub(v2, v1), sub(v3, v1));
        let len = norm(normal);
        if len < MINVAL {
            continue;
        }
        for x in &mut normal {
            *x = *x / len + 0.0;
        }
        let key = if normal[2].abs() > 1.0 - 1e-7 {
            let rphi = if normal[2] < 0.0 {
                (std::f64::consts::PI / TOL).round()
            } else {
                0.0
            };
            (0.0f64, rphi)
        } else {
            let mut rtheta = (normal[1].atan2(normal[0]) / TOL).round();
            let rphi = (normal[2].acos() / TOL).round();
            // The bins either side of atan2's branch cut are one.
            let rpole = (std::f64::consts::PI / TOL).round();
            if rtheta == -rpole {
                rtheta = rpole;
            }
            (rtheta, rphi)
        };
        // The map's keys are equal when their numbers are, so -0 is 0.
        let bits = ((key.0 + 0.0).to_bits(), key.1.to_bits());
        match keys.iter().position(|k| *k == bits) {
            Some(i) => polys[i].insert(f[0], f[1], f[2]),
            None => {
                keys.push(bits);
                polys.push(Polygon::new(f[0], f[1], f[2]));
            }
        }
    }
    let mut polygons = Vec::new();
    let mut polymap = vec![Vec::new(); dvert.len()];
    // MuJoCo walks its std::unordered_map of the groups.
    for i in unordered_order(&keys) {
        let p = &polys[i];
        for (path, mut verts) in p.paths() {
            if path.len() < 3 {
                continue;
            }
            verts.sort_unstable();
            verts.dedup();
            for v in verts {
                polymap[v].push(polygons.len());
            }
            polygons.push(path);
        }
    }
    (polygons, polymap)
}

/// libstdc++'s `std::hash<double>`: zero for either zero, else
/// `_Hash_bytes` over the eight bytes.
fn hash_double(bits: u64) -> u64 {
    if bits << 1 == 0 {
        return 0;
    }
    const MUL: u64 = 0xc6a4_a793_5bd1_e995;
    let mix = |v: u64| v ^ (v >> 47);
    let mut hash = 0xc70f_6907u64 ^ 8u64.wrapping_mul(MUL);
    let data = mix(bits.wrapping_mul(MUL)).wrapping_mul(MUL);
    hash ^= data;
    hash = hash.wrapping_mul(MUL);
    hash = mix(hash).wrapping_mul(MUL);
    mix(hash)
}

/// The order in which libstdc++'s `std::unordered_map` with MuJoCo's
/// `PairHash` iterates keys inserted in the order given (bit patterns of
/// the two doubles): a singly linked list where a key goes to the front
/// of its bucket, or to the front of the list when its bucket is empty,
/// rebuilt the same way whenever the bucket count grows.
fn unordered_order(keys: &[(u64, u64)]) -> Vec<usize> {
    // Bucket counts libstdc++ steps through when keys arrive one by one.
    const BUCKETS: [usize; 19] = [
        13, 29, 59, 127, 257, 541, 1109, 2357, 5087, 10273, 20753, 42043, 85229, 172933, 351061,
        712697, 1447153, 2938679, 5967347,
    ];
    const NIL: usize = usize::MAX;
    const HEAD: usize = usize::MAX - 1;
    let hashes: Vec<u64> = keys
        .iter()
        .map(|k| {
            let (h1, h2) = (hash_double(k.0), hash_double(k.1));
            h1 ^ (h2
                .wrapping_add(0x9e37_79b9)
                .wrapping_add(h1 << 6)
                .wrapping_add(h1 >> 2))
        })
        .collect();
    let mut nbucket = 1usize;
    let mut grown = 0;
    // Each bucket's node before its first (HEAD for the list's start).
    let mut buckets = vec![NIL; 1];
    let mut head = NIL;
    let mut next: Vec<usize> = Vec::with_capacity(keys.len());
    for i in 0..keys.len() {
        if i + 1 > if grown == 0 { 0 } else { nbucket } && grown < BUCKETS.len() {
            // _M_rehash_aux
            nbucket = BUCKETS[grown];
            grown += 1;
            buckets = vec![NIL; nbucket];
            let mut p = head;
            head = NIL;
            let mut bbegin = 0;
            while p != NIL {
                let after = next[p];
                let b = (hashes[p] % nbucket as u64) as usize;
                if buckets[b] == NIL {
                    next[p] = head;
                    head = p;
                    buckets[b] = HEAD;
                    if next[p] != NIL {
                        buckets[bbegin] = p;
                    }
                    bbegin = b;
                } else {
                    let before = buckets[b];
                    if before == HEAD {
                        next[p] = head;
                        head = p;
                    } else {
                        next[p] = next[before];
                        next[before] = p;
                    }
                }
                p = after;
            }
        }
        // _M_insert_bucket_begin
        let b = (hashes[i] % nbucket as u64) as usize;
        next.push(NIL);
        let before = buckets[b];
        if before == NIL {
            next[i] = head;
            head = i;
            if next[i] != NIL {
                let nb = (hashes[next[i]] % nbucket as u64) as usize;
                buckets[nb] = i;
            }
            buckets[b] = HEAD;
        } else if before == HEAD {
            next[i] = head;
            head = i;
        } else {
            next[i] = next[before];
            next[before] = i;
        }
    }
    let mut order = Vec::with_capacity(keys.len());
    let mut p = head;
    while p != NIL {
        order.push(p);
        p = next[p];
    }
    order
}

/// MuJoCo's `MeshPolygon`: coplanar triangles' outer edges, grouped into
/// islands until a triangle joins them.
struct Polygon {
    edges: Vec<(usize, usize)>,
    islands: Vec<usize>,
    /// Every vertex of the triangles in each island.
    island_verts: Vec<Vec<usize>>,
    nisland: usize,
}

impl Polygon {
    fn new(a: usize, b: usize, c: usize) -> Self {
        Self {
            edges: vec![(a, b), (b, c), (c, a)],
            islands: vec![0, 0, 0],
            island_verts: vec![vec![a, b, c]],
            nisland: 1,
        }
    }

    fn combine(&mut self, i1: &mut usize, i2: &mut usize) {
        if *i2 < *i1 {
            std::mem::swap(i1, i2);
        }
        for k in &mut self.islands {
            if *k == *i2 {
                *k = *i1;
            } else if *k > *i2 {
                *k -= 1;
            }
        }
        let moved = self.island_verts.remove(*i2);
        self.island_verts[*i1].extend(moved);
    }

    fn insert(&mut self, v1: usize, v2: usize, v3: usize) {
        let mut island: Option<usize> = None;
        let mut add = [true; 3];
        for (slot, (a, b)) in [(v2, v1), (v3, v2), (v1, v3)].into_iter().enumerate() {
            if let Some(i) = self.edges.iter().position(|e| *e == (a, b)) {
                let mut other = self.islands[i];
                match island {
                    None => island = Some(other),
                    Some(mut is) if is != other => {
                        self.nisland -= 1;
                        self.combine(&mut is, &mut other);
                        island = Some(is);
                    }
                    _ => {}
                }
                add[slot] = false;
                self.edges.remove(i);
                self.islands.remove(i);
            }
        }
        let island = island.unwrap_or_else(|| {
            self.nisland += 1;
            self.island_verts.push(Vec::new());
            self.nisland - 1
        });
        self.island_verts[island].extend([v1, v2, v3]);
        for (slot, e) in [(v1, v2), (v2, v3), (v3, v1)].into_iter().enumerate() {
            if add[slot] {
                self.edges.push(e);
                self.islands.push(island);
            }
        }
    }

    /// Each island's outline, with all of the island's vertices.
    fn paths(&self) -> Vec<(Vec<usize>, Vec<usize>)> {
        let mut paths = Vec::new();
        for i in 0..self.nisland {
            let Some(j) = (0..self.edges.len()).find(|&j| self.islands[j] == i) else {
                continue;
            };
            let mut path = vec![self.edges[j].0, self.edges[j].1];
            let mut next = *path.last().unwrap();
            for _ in 0..self.edges.len() {
                let mut finished = false;
                for k in 1..self.edges.len() {
                    if self.islands[k] == i && self.edges[k].0 == next {
                        next = self.edges[k].1;
                        if next == path[0] {
                            paths.push((path.clone(), self.island_verts[i].clone()));
                            finished = true;
                            break;
                        }
                        path.push(next);
                        break;
                    }
                }
                if finished {
                    break;
                }
            }
        }
        paths
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube(extra: &[[f32; 3]]) -> MeshSource {
        let mut vertices = Vec::new();
        for i in 0..8 {
            vertices.push([
                if i & 1 != 0 { 1.0 } else { -1.0 },
                if i & 2 != 0 { 1.0 } else { -1.0 },
                if i & 4 != 0 { 1.0 } else { -1.0 },
            ]);
        }
        vertices.extend_from_slice(extra);
        MeshSource {
            reference: None,
            keep_frame: false,
            inertia: MeshInertia::Legacy,
            max_hull_vert: None,
            vertices,
            faces: Vec::new(),
            scale: [1.0; 3],
            normals: Vec::new(),
        }
    }

    /// A cube's hull is its corners; its polygons its six squares.
    #[test]
    fn unordered_map_order_is_libstdcxx() {
        // Keys (i*37 % 23 - 11, i*i % 17) for i < 40, first of each kept,
        // iterated by g++ 12's std::unordered_map with MuJoCo's PairHash.
        let mut keys: Vec<(u64, u64)> = Vec::new();
        let mut ids = Vec::new();
        for i in 0..40i64 {
            let k = (
                (((i * 37) % 23 - 11) as f64).to_bits(),
                (((i * i) % 17) as f64).to_bits(),
            );
            if !keys.contains(&k) {
                keys.push(k);
                ids.push(i);
            }
        }
        let got: Vec<i64> = unordered_order(&keys).into_iter().map(|j| ids[j]).collect();
        let want = [
            39, 38, 34, 33, 31, 35, 9, 11, 19, 21, 29, 8, 36, 7, 5, 10, 32, 4, 20, 30, 2, 1, 0, 12,
            6, 24, 13, 22, 3, 15, 18, 28, 16, 17, 23, 14, 25, 27, 26,
        ];
        assert_eq!(got, want);
        assert_eq!(hash_double(1.0f64.to_bits()), 8386164645967068059);
        assert_eq!(hash_double(314.0f64.to_bits()), 12515453775069752800);
    }

    #[test]
    fn cube_hull_and_squares() {
        let m = process(
            &cube(&[[0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 0.0, 0.0]]),
            false,
        )
        .unwrap();
        let g = m.graph.as_ref().unwrap();
        // MuJoCo 4.2.1's `mesh_graph` of the same vertices.
        assert_eq!(g.vert_globalid, [3, 2, 0, 1, 5, 4, 7, 6]);
        let edges = [
            1, 2, 3, 4, 6, 7, -1, 0, 2, 7, -1, 0, 1, 3, 4, 5, 7, -1, 0, 2, 4, -1, 3, 2, 5, 0, 6, 7,
            -1, 4, 2, 7, -1, 4, 0, 7, -1, 1, 2, 5, 0, 6, 4, -1,
        ];
        assert_eq!(g.edge_localid, edges);
        let faces = [
            2, 3, 0, 3, 1, 0, 1, 5, 0, 5, 4, 0, 3, 5, 1, 5, 3, 7, 6, 2, 0, 4, 6, 0, 6, 3, 2, 3, 6,
            7, 5, 6, 4, 6, 5, 7,
        ];
        assert_eq!(g.faces.concat(), faces);
        assert_eq!(m.polyvert.len(), 6);
        assert!(m.polyvert.iter().all(|p| p.len() == 4));
        for (p, n) in m.polyvert.iter().zip(&m.polynormal) {
            for &v in p {
                let x = m.vert[v].map(f64::from);
                assert!((dot(x, *n) - 1.0).abs() < 1e-6, "{n:?}");
            }
        }
        assert!(m.hillclimb());
        assert!(norm(m.pos) < 1e-12);
    }

    /// A prism's ends are hexagons, merged and triangulated as qhull does:
    /// MuJoCo 4.2.1's `mesh_graph` and `mesh_polyvert` of one.
    #[test]
    fn prism_hull_is_qhulls() {
        let mut src = cube(&[]);
        src.vertices.clear();
        for z in [-1.0, 1.0] {
            for [x, y] in [
                [2.0, 0.0],
                [1.0, 2.0],
                [-1.0, 2.0],
                [-2.0, 0.0],
                [-1.0, -2.0],
                [1.0, -2.0],
            ] {
                src.vertices.push([x, y, z]);
            }
        }
        let m = process(&src, false).unwrap();
        let g = m.graph.as_ref().unwrap();
        assert_eq!(g.vert_globalid, [2, 5, 0, 4, 3, 1, 10, 9, 7, 6, 11, 8]);
        let edges = [
            1, 2, 3, 4, 5, 11, -1, 0, 2, 3, 10, -1, 0, 1, 5, 8, 9, 10, -1, 0, 4, 1, 6, 10, -1, 0,
            3, 6, 7, 11, -1, 0, 2, 8, 11, -1, 3, 4, 7, 10, 11, -1, 6, 4, 11, -1, 5, 2, 9, 11, -1,
            8, 2, 10, 11, -1, 1, 2, 9, 3, 6, 11, -1, 6, 7, 8, 9, 10, 0, 4, 5, -1,
        ];
        assert_eq!(g.edge_localid, edges);
        let faces = [
            5, 2, 0, 2, 4, 3, 2, 1, 0, 2, 5, 4, 4, 10, 3, 10, 9, 3, 1, 7, 0, 7, 6, 0, 11, 5, 0, 6,
            11, 0, 5, 11, 4, 11, 10, 4, 10, 8, 9, 7, 8, 6, 8, 11, 6, 11, 8, 10, 8, 2, 3, 9, 8, 3,
            2, 8, 1, 8, 7, 1,
        ];
        assert_eq!(g.faces.concat(), faces);
        let polygons: [&[usize]; 8] = [
            &[8, 2, 3, 9],
            &[8, 9, 10, 11, 6, 7],
            &[5, 11, 10, 4],
            &[11, 5, 0, 6],
            &[1, 7, 6, 0],
            &[2, 8, 7, 1],
            &[4, 10, 9, 3],
            &[0, 5, 4, 3, 2, 1],
        ];
        assert_eq!(m.polyvert, polygons);
    }
}
