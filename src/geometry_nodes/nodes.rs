//! The nodes: each a function from geometry and fields to geometry, named
//! and behaving as Blender's geometry node of the same name. Threers is
//! Y-up, so where Blender lays a primitive in its XY plane (Z up) these lay
//! it in XZ (Y up), facing +Y.

use std::sync::Arc;

use super::field::{
    hash01, CurveContext, Field, FieldContext, InstanceContext, MeshContext, PointContext,
};
use super::geometry::{
    Attributes, Column, Curves, Domain, Geometry, Instances, Mesh, PointCloud, Value,
};
use crate::core::BufferGeometry;
use crate::math::{Euler, Matrix4, Quaternion, Vector3};

// ---- helpers ---------------------------------------------------------------

fn bools(field: &Field, ctx: &dyn FieldContext) -> Vec<bool> {
    field.evaluate(ctx).iter().map(Value::as_bool).collect()
}

fn vectors(field: &Field, ctx: &dyn FieldContext) -> Vec<Vector3> {
    field.evaluate(ctx).iter().map(Value::as_vector).collect()
}

fn floats(field: &Field, ctx: &dyn FieldContext) -> Vec<f32> {
    field.evaluate(ctx).iter().map(Value::as_float).collect()
}

/// Reverse any face of a convex, origin-centred primitive that faces in.
fn orient_outward(mut mesh: Mesh) -> Mesh {
    let normals = mesh.face_normals();
    let centres = mesh.face_centers();
    for f in 0..mesh.faces_len() {
        if normals[f].dot(centres[f]) < 0.0 {
            let r = mesh.corner_range(f);
            mesh.corner_verts[r].reverse();
        }
    }
    mesh
}

/// A rotation from a Euler vector (radians, XYZ order) to a quaternion.
fn euler(v: Vector3) -> Quaternion {
    Quaternion::from_euler(Euler::new(v.x, v.y, v.z))
}

/// A BufferGeometry (indexed or not) as a mesh of triangles, coincident
/// corners welded into shared points.
pub fn mesh_from_buffer_geometry(g: &BufferGeometry) -> Mesh {
    let Some(pos) = g.get_attribute("position") else {
        return Mesh::default();
    };
    let pts: Vec<Vector3> = pos
        .array
        .chunks(3)
        .map(|p| Vector3::new(p[0], p[1], p[2]))
        .collect();
    let tris: Vec<[u32; 3]> = match &g.index {
        Some(idx) => idx.chunks(3).map(|t| [t[0], t[1], t[2]]).collect(),
        None => (0..pts.len() as u32 / 3)
            .map(|t| [t * 3, t * 3 + 1, t * 3 + 2])
            .collect(),
    };
    let faces: Vec<Vec<u32>> = tris.iter().map(|t| t.to_vec()).collect();
    let mesh = Mesh::new(pts, &faces);
    weld(&mesh, 1e-6)
}

/// Points within `distance` of one another merged (the first of each
/// cluster kept); faces that collapse below three distinct points dropped.
fn weld(mesh: &Mesh, distance: f32) -> Mesh {
    let cell = distance.max(1e-9);
    let key = |p: Vector3| {
        (
            (p.x / cell).round() as i64,
            (p.y / cell).round() as i64,
            (p.z / cell).round() as i64,
        )
    };
    let mut grid: std::collections::HashMap<(i64, i64, i64), Vec<u32>> =
        std::collections::HashMap::new();
    let mut remap = vec![0u32; mesh.positions.len()];
    let mut kept: Vec<usize> = Vec::new();
    for (i, &p) in mesh.positions.iter().enumerate() {
        let (kx, ky, kz) = key(p);
        let mut found = None;
        'search: for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    if let Some(list) = grid.get(&(kx + dx, ky + dy, kz + dz)) {
                        for &j in list {
                            if mesh.positions[kept[j as usize]].distance_to(p) <= distance {
                                found = Some(j);
                                break 'search;
                            }
                        }
                    }
                }
            }
        }
        remap[i] = match found {
            Some(j) => j,
            None => {
                let j = kept.len() as u32;
                kept.push(i);
                grid.entry((kx, ky, kz)).or_default().push(j);
                j
            }
        };
    }
    let mut out = Mesh {
        positions: kept.iter().map(|&i| mesh.positions[i]).collect(),
        ..Default::default()
    };
    out.point_attributes = mesh
        .point_attributes
        .iter()
        .map(|(k, c)| (k.clone(), c.gather(&kept)))
        .collect();
    out.face_offsets.push(0);
    let mut faces_kept = Vec::new();
    let mut corners_kept = Vec::new();
    for f in 0..mesh.faces_len() {
        let mut verts: Vec<u32> = Vec::new();
        let mut corners = Vec::new();
        for c in mesh.corner_range(f) {
            let v = remap[mesh.corner_verts[c] as usize];
            if verts.last() != Some(&v)
                && !(verts.first() == Some(&v) && c + 1 == mesh.corner_range(f).end)
            {
                verts.push(v);
                corners.push(c);
            }
        }
        if verts.len() >= 3 {
            out.corner_verts.extend_from_slice(&verts);
            out.face_offsets.push(out.corner_verts.len() as u32);
            faces_kept.push(f);
            corners_kept.extend(corners);
        }
    }
    out.face_attributes = mesh
        .face_attributes
        .iter()
        .map(|(k, c)| (k.clone(), c.gather(&faces_kept)))
        .collect();
    out.corner_attributes = mesh
        .corner_attributes
        .iter()
        .map(|(k, c)| (k.clone(), c.gather(&corners_kept)))
        .collect();
    out.loose_edges = mesh
        .loose_edges
        .iter()
        .map(|e| [remap[e[0] as usize], remap[e[1] as usize]])
        .filter(|e| e[0] != e[1])
        .collect();
    out
}

// ---- mesh primitives --------------------------------------------------------

/// Grid: `vertices_x × vertices_y` points over `size_x × size_y` in XZ,
/// facing +Y, with a `uv` point attribute.
pub fn mesh_grid(size_x: f32, size_y: f32, vertices_x: u32, vertices_y: u32) -> Geometry {
    let (nx, ny) = (vertices_x.max(2) as usize, vertices_y.max(2) as usize);
    let mut pos = Vec::with_capacity(nx * ny);
    let mut uv = Vec::with_capacity(nx * ny);
    for j in 0..ny {
        for i in 0..nx {
            let (u, v) = (i as f32 / (nx - 1) as f32, j as f32 / (ny - 1) as f32);
            pos.push(Vector3::new((u - 0.5) * size_x, 0.0, (v - 0.5) * size_y));
            uv.push(Vector3::new(u, 1.0 - v, 0.0));
        }
    }
    let at = |i: usize, j: usize| (j * nx + i) as u32;
    let mut faces = Vec::new();
    for j in 0..ny - 1 {
        for i in 0..nx - 1 {
            faces.push(vec![at(i, j), at(i, j + 1), at(i + 1, j + 1), at(i + 1, j)]);
        }
    }
    let mut m = Mesh::new(pos, &faces);
    m.point_attributes
        .insert("uv".into(), Column::Vector(uv.into()));
    Geometry::from_mesh(m)
}

// ---- UV maps for the primitives ---------------------------------------------------

/// The angle about Y of `p` as a fraction of a turn, 0 at +X.
fn turn(p: Vector3) -> f32 {
    (p.z.atan2(p.x) / std::f32::consts::TAU).rem_euclid(1.0)
}

/// Corner UVs from `f` (corner → (u, v)), each face's u unwrapped across
/// the seam at u = 0 (corners just below 1 beside ones just above 0 move
/// past 1) and `pole` corners — where u means nothing — given their face's
/// mean u.
fn wrapped_uvs(
    m: &Mesh,
    f: impl Fn(Vector3) -> (f32, f32),
    pole: impl Fn(Vector3) -> bool,
) -> Column {
    let mut uv = vec![Vector3::ZERO; m.corner_verts.len()];
    for face in 0..m.faces_len() {
        let r = m.corner_range(face);
        let mut us: Vec<(f32, f32, bool)> = r
            .clone()
            .map(|c| {
                let p = m.positions[m.corner_verts[c] as usize];
                let (u, v) = f(p);
                (u, v, pole(p))
            })
            .collect();
        let real: Vec<f32> = us.iter().filter(|x| !x.2).map(|x| x.0).collect();
        let (lo, hi) = real
            .iter()
            .fold((f32::MAX, f32::MIN), |(a, b), &u| (a.min(u), b.max(u)));
        if hi - lo > 0.5 {
            for x in us.iter_mut().filter(|x| !x.2 && x.0 < 0.5) {
                x.0 += 1.0;
            }
        }
        let mean = {
            let real: Vec<f32> = us.iter().filter(|x| !x.2).map(|x| x.0).collect();
            real.iter().sum::<f32>() / real.len().max(1) as f32
        };
        for (c, x) in r.zip(us) {
            uv[c] = Vector3::new(if x.2 { mean } else { x.0 }, x.1, 0.0);
        }
    }
    Column::Vector(uv.into())
}

/// A sphere's UVs: u around Y, v from the bottom pole to the top.
fn spherical_uvs(m: &Mesh) -> Column {
    wrapped_uvs(
        m,
        |p| {
            (
                turn(p),
                1.0 - (p.y / p.length().max(1e-12)).clamp(-1.0, 1.0).acos() / std::f32::consts::PI,
            )
        },
        |p| p.x.abs() < 1e-6 && p.z.abs() < 1e-6,
    )
}

/// A cone or cylinder's UVs: the sides u around Y and v up their height;
/// the flat caps (faces whose normal is along Y) as discs in the unit
/// square, as Blender lays them.
fn cylindrical_uvs(m: &Mesh, depth: f32) -> Column {
    let normals = m.face_normals();
    let sides = match wrapped_uvs(
        m,
        |p| (turn(p), p.y / depth.max(1e-12) + 0.5),
        |p| p.x.abs() < 1e-6 && p.z.abs() < 1e-6,
    ) {
        Column::Vector(v) => v,
        _ => unreachable!(),
    };
    let radius = m
        .positions
        .iter()
        .map(|p| (p.x * p.x + p.z * p.z).sqrt())
        .fold(0.0f32, f32::max)
        .max(1e-12);
    let mut uv = sides;
    for (f, n) in normals.iter().enumerate().take(m.faces_len()) {
        if n.y.abs() > 0.999 {
            for c in m.corner_range(f) {
                let p = m.positions[m.corner_verts[c] as usize];
                uv[c] = Vector3::new(0.5 + 0.5 * p.x / radius, 0.5 + 0.5 * p.z / radius, 0.0);
            }
        }
    }
    Column::Vector(uv)
}

/// Each face's corners around the unit square, for a box's faces.
fn square_uvs(m: &Mesh) -> Column {
    let corners = [
        Vector3::new(0.0, 0.0, 0.0),
        Vector3::new(1.0, 0.0, 0.0),
        Vector3::new(1.0, 1.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
    ];
    let mut uv = vec![Vector3::ZERO; m.corner_verts.len()];
    for f in 0..m.faces_len() {
        for (k, c) in m.corner_range(f).enumerate() {
            uv[c] = corners[k % 4];
        }
    }
    Column::Vector(uv.into())
}

/// Cube: `size` along each axis, centred, six quads.
pub fn mesh_cube(size: Vector3) -> Geometry {
    let h = size * 0.5;
    let p = |x: f32, y: f32, z: f32| Vector3::new(x * h.x, y * h.y, z * h.z);
    let pos = vec![
        p(-1.0, -1.0, -1.0),
        p(1.0, -1.0, -1.0),
        p(1.0, 1.0, -1.0),
        p(-1.0, 1.0, -1.0),
        p(-1.0, -1.0, 1.0),
        p(1.0, -1.0, 1.0),
        p(1.0, 1.0, 1.0),
        p(-1.0, 1.0, 1.0),
    ];
    let faces = vec![
        vec![0, 3, 2, 1],
        vec![4, 5, 6, 7],
        vec![0, 1, 5, 4],
        vec![3, 7, 6, 2],
        vec![0, 4, 7, 3],
        vec![1, 2, 6, 5],
    ];
    let mut m = orient_outward(Mesh::new(pos, &faces));
    m.face_attributes
        .insert("shade_smooth".into(), Column::Bool(vec![false; 6].into()));
    m.corner_attributes.insert("uv".into(), square_uvs(&m));
    Geometry::from_mesh(m)
}

/// UV sphere: `segments` around, `rings` from pole to pole, poles on Y.
pub fn uv_sphere(segments: u32, rings: u32, radius: f32) -> Geometry {
    let (s, r) = (segments.max(3) as usize, rings.max(2) as usize);
    let mut pos = vec![Vector3::new(0.0, radius, 0.0)];
    for j in 1..r {
        let phi = std::f32::consts::PI * j as f32 / r as f32;
        for i in 0..s {
            let th = std::f32::consts::TAU * i as f32 / s as f32;
            pos.push(Vector3::new(
                radius * phi.sin() * th.cos(),
                radius * phi.cos(),
                radius * phi.sin() * th.sin(),
            ));
        }
    }
    pos.push(Vector3::new(0.0, -radius, 0.0));
    let bottom = (pos.len() - 1) as u32;
    let ring = |j: usize, i: usize| (1 + (j - 1) * s + i % s) as u32;
    let mut faces = Vec::new();
    for i in 0..s {
        faces.push(vec![0, ring(1, i + 1), ring(1, i)]);
        faces.push(vec![bottom, ring(r - 1, i), ring(r - 1, i + 1)]);
    }
    for j in 1..r - 1 {
        for i in 0..s {
            faces.push(vec![
                ring(j, i),
                ring(j, i + 1),
                ring(j + 1, i + 1),
                ring(j + 1, i),
            ]);
        }
    }
    let mut m = orient_outward(Mesh::new(pos, &faces));
    m.corner_attributes.insert("uv".into(), spherical_uvs(&m));
    Geometry::from_mesh(m)
}

/// Icosphere: an icosahedron with each triangle split into four
/// `subdivisions` times, pushed out to `radius`.
pub fn ico_sphere(radius: f32, subdivisions: u32) -> Geometry {
    let t = (1.0 + 5f32.sqrt()) / 2.0;
    let mut pos: Vec<Vector3> = [
        (-1.0, t, 0.0),
        (1.0, t, 0.0),
        (-1.0, -t, 0.0),
        (1.0, -t, 0.0),
        (0.0, -1.0, t),
        (0.0, 1.0, t),
        (0.0, -1.0, -t),
        (0.0, 1.0, -t),
        (t, 0.0, -1.0),
        (t, 0.0, 1.0),
        (-t, 0.0, -1.0),
        (-t, 0.0, 1.0),
    ]
    .iter()
    .map(|&(x, y, z)| Vector3::new(x, y, z).normalize())
    .collect();
    let mut tris: Vec<[u32; 3]> = vec![
        [0, 11, 5],
        [0, 5, 1],
        [0, 1, 7],
        [0, 7, 10],
        [0, 10, 11],
        [1, 5, 9],
        [5, 11, 4],
        [11, 10, 2],
        [10, 7, 6],
        [7, 1, 8],
        [3, 9, 4],
        [3, 4, 2],
        [3, 2, 6],
        [3, 6, 8],
        [3, 8, 9],
        [4, 9, 5],
        [2, 4, 11],
        [6, 2, 10],
        [8, 6, 7],
        [9, 8, 1],
    ];
    for _ in 0..subdivisions.min(7) {
        let mut mid = std::collections::HashMap::new();
        let mut midpoint = |a: u32, b: u32, pos: &mut Vec<Vector3>| -> u32 {
            *mid.entry((a.min(b), a.max(b))).or_insert_with(|| {
                pos.push(((pos[a as usize] + pos[b as usize]) * 0.5).normalize());
                (pos.len() - 1) as u32
            })
        };
        let mut next = Vec::with_capacity(tris.len() * 4);
        for [a, b, c] in tris {
            let ab = midpoint(a, b, &mut pos);
            let bc = midpoint(b, c, &mut pos);
            let ca = midpoint(c, a, &mut pos);
            next.extend([[a, ab, ca], [b, bc, ab], [c, ca, bc], [ab, bc, ca]]);
        }
        tris = next;
    }
    let pos = pos.into_iter().map(|p| p * radius).collect();
    let faces: Vec<Vec<u32>> = tris.iter().map(|t| t.to_vec()).collect();
    let mut m = orient_outward(Mesh::new(pos, &faces));
    m.corner_attributes.insert("uv".into(), spherical_uvs(&m));
    Geometry::from_mesh(m)
}

/// Cone (and, with equal radii, cylinder): `vertices` around, from
/// `radius_bottom` at `y = −depth/2` to `radius_top` at `+depth/2`; a
/// radius of 0 meets at a point. Caps are n-gons, sides flat-normalled at
/// the caps' edges as Blender's are.
pub fn cone(
    vertices: u32,
    radius_top: f32,
    radius_bottom: f32,
    depth: f32,
    fill_caps: bool,
) -> Geometry {
    let n = vertices.max(3) as usize;
    let mut pos = Vec::new();
    let ring = |r: f32, y: f32, pos: &mut Vec<Vector3>| -> Vec<u32> {
        if r <= 0.0 {
            pos.push(Vector3::new(0.0, y, 0.0));
            return vec![(pos.len() - 1) as u32; n];
        }
        (0..n)
            .map(|i| {
                let a = std::f32::consts::TAU * i as f32 / n as f32;
                pos.push(Vector3::new(r * a.cos(), y, r * a.sin()));
                (pos.len() - 1) as u32
            })
            .collect()
    };
    let bottom = ring(radius_bottom, -depth * 0.5, &mut pos);
    let top = ring(radius_top, depth * 0.5, &mut pos);
    let mut faces: Vec<Vec<u32>> = Vec::new();
    for i in 0..n {
        let j = (i + 1) % n;
        let mut f = vec![bottom[i], top[i], top[j], bottom[j]];
        f.dedup();
        if f.first() == f.last() && f.len() > 1 {
            f.pop();
        }
        if f.len() >= 3 {
            faces.push(f);
        }
    }
    let mut smooth = vec![true; faces.len()];
    if fill_caps {
        if radius_bottom > 0.0 {
            faces.push(bottom.clone());
            smooth.push(false);
        }
        if radius_top > 0.0 {
            faces.push(top.clone());
            smooth.push(false);
        }
    }
    let mut m = orient_outward(Mesh::new(pos, &faces));
    m.face_attributes
        .insert("shade_smooth".into(), Column::Bool(smooth.into()));
    m.corner_attributes
        .insert("uv".into(), cylindrical_uvs(&m, depth));
    Geometry::from_mesh(m)
}

/// Cylinder: a cone with equal radii.
pub fn cylinder(vertices: u32, radius: f32, depth: f32, fill_caps: bool) -> Geometry {
    cone(vertices, radius, radius, depth, fill_caps)
}

/// Mesh Line: `count` points from `start`, each `offset` on from the last,
/// joined by edges.
pub fn mesh_line(count: u32, start: Vector3, offset: Vector3) -> Geometry {
    let n = count.max(1);
    let pos = (0..n).map(|i| start + offset * i as f32).collect();
    let mut m = Mesh {
        positions: pos,
        face_offsets: vec![0].into(),
        ..Default::default()
    };
    m.loose_edges = (0..n.saturating_sub(1)).map(|i| [i, i + 1]).collect();
    Geometry::from_mesh(m)
}

/// Mesh Circle: `vertices` points on a circle of `radius` in XZ; with
/// `fill`, one n-gon facing +Y.
pub fn mesh_circle(vertices: u32, radius: f32, fill: bool) -> Geometry {
    let n = vertices.max(3);
    let pos: Vec<Vector3> = (0..n)
        .map(|i| {
            let a = -std::f32::consts::TAU * i as f32 / n as f32;
            Vector3::new(radius * a.cos(), 0.0, radius * a.sin())
        })
        .collect();
    let mut m = if fill {
        Mesh::new(pos, &[(0..n).collect()])
    } else {
        Mesh {
            positions: pos.into(),
            face_offsets: vec![0].into(),
            ..Default::default()
        }
    };
    if !fill {
        m.loose_edges = (0..n).map(|i| [i, (i + 1) % n]).collect();
    }
    Geometry::from_mesh(m)
}

// ---- curve primitives -------------------------------------------------------

/// Curve Line: from `start` to `end`.
pub fn curve_line(start: Vector3, end: Vector3) -> Geometry {
    Geometry::from_curves(Curves::single(vec![start, end], false))
}

/// Curve Circle: `resolution` points round a closed circle of `radius` in
/// XZ.
pub fn curve_circle(resolution: u32, radius: f32) -> Geometry {
    let n = resolution.max(3);
    let pts = (0..n)
        .map(|i| {
            let a = std::f32::consts::TAU * i as f32 / n as f32;
            Vector3::new(radius * a.cos(), 0.0, radius * a.sin())
        })
        .collect();
    Geometry::from_curves(Curves::single(pts, true))
}

/// Spiral: `rotations` turns about +Y, `resolution` points a turn, the
/// radius going from `start_radius` to `end_radius` as it rises `height`.
pub fn curve_spiral(
    resolution: u32,
    rotations: f32,
    start_radius: f32,
    end_radius: f32,
    height: f32,
) -> Geometry {
    let total = ((resolution.max(3) as f32) * rotations.abs())
        .ceil()
        .max(2.0) as usize;
    let pts = (0..=total)
        .map(|i| {
            let t = i as f32 / total as f32;
            let a = std::f32::consts::TAU * rotations * t;
            let r = start_radius + (end_radius - start_radius) * t;
            Vector3::new(r * a.cos(), height * t, r * a.sin())
        })
        .collect();
    Geometry::from_curves(Curves::single(pts, false))
}

/// Quadratic Bézier: `resolution + 1` points from `start` towards `middle`
/// to `end`.
pub fn quadratic_bezier(
    resolution: u32,
    start: Vector3,
    middle: Vector3,
    end: Vector3,
) -> Geometry {
    let n = resolution.max(1) as usize;
    let pts = (0..=n)
        .map(|i| {
            let t = i as f32 / n as f32;
            start * ((1.0 - t) * (1.0 - t)) + middle * (2.0 * (1.0 - t) * t) + end * (t * t)
        })
        .collect();
    Geometry::from_curves(Curves::single(pts, false))
}

// ---- geometry ----------------------------------------------------------------

/// Set Position: each selected point moved to `position` (when given) and
/// then by `offset` — mesh points, cloud points, curve points, and
/// instances (their translation).
pub fn set_position(
    geometry: &Geometry,
    selection: &Field,
    position: Option<&Field>,
    offset: &Field,
) -> Geometry {
    let mut g = geometry.clone();
    let apply = |pos: &mut Vec<Vector3>, ctx: &dyn FieldContext| {
        let roots: Vec<&Field> = [Some(selection), position, Some(offset)]
            .into_iter()
            .flatten()
            .collect();
        let (sel, target, off) = super::eval::scope(ctx, &roots, || {
            (
                bools(selection, ctx),
                position.map(|p| vectors(p, ctx)),
                vectors(offset, ctx),
            )
        });
        for i in 0..pos.len() {
            if sel[i] {
                if let Some(t) = &target {
                    pos[i] = t[i];
                }
                pos[i] = pos[i] + off[i];
            }
        }
    };
    if let Some(m) = &mut g.mesh {
        let snapshot = m.clone();
        apply(
            &mut m.positions,
            &MeshContext {
                mesh: &snapshot,
                domain: Domain::Point,
            },
        );
    }
    if let Some(p) = &mut g.points {
        let snapshot = p.clone();
        apply(&mut p.positions, &PointContext(&snapshot));
    }
    if let Some(c) = &mut g.curves {
        let snapshot = c.clone();
        apply(
            &mut c.positions,
            &CurveContext {
                curves: &snapshot,
                domain: Domain::Point,
            },
        );
        // Bézier handles go with their points; Auto and Vector ones are
        // then placed afresh from the new positions.
        for name in ["handle_left", "handle_right"] {
            if let Some(Column::Vector(h)) = c.point_attributes.get_mut(name) {
                for (i, v) in h.iter_mut().enumerate() {
                    *v = *v + (c.positions[i] - snapshot.positions[i]);
                }
            }
        }
        super::curve_types::update_handles(c);
    }
    if let Some(inst) = &mut g.instances {
        let snapshot = inst.clone();
        let ctx = InstanceContext(&snapshot);
        let mut pos = ctx.position();
        apply(&mut pos, &ctx);
        for (m, p) in inst.transforms.iter_mut().zip(pos) {
            m.elements[12] = p.x;
            m.elements[13] = p.y;
            m.elements[14] = p.z;
        }
    }
    g
}

/// Transform Geometry: everything moved, rotated (Euler XYZ, radians) and
/// scaled.
pub fn transform(
    geometry: &Geometry,
    translation: Vector3,
    rotation: Vector3,
    scale: Vector3,
) -> Geometry {
    let m = Matrix4::compose(translation, euler(rotation), scale);
    transform_matrix(geometry, &m)
}

pub fn transform_matrix(geometry: &Geometry, m: &Matrix4) -> Geometry {
    let mut g = geometry.clone();
    if let Some(mesh) = &mut g.mesh {
        mesh.transform(m);
    }
    if let Some(p) = &mut g.points {
        for v in &mut p.positions {
            *v = v.apply_matrix4(m);
        }
    }
    if let Some(c) = &mut g.curves {
        for v in &mut c.positions {
            *v = v.apply_matrix4(m);
        }
        for name in ["handle_left", "handle_right"] {
            if let Some(Column::Vector(h)) = c.point_attributes.get_mut(name) {
                for v in h.iter_mut() {
                    *v = v.apply_matrix4(m);
                }
            }
        }
    }
    if let Some(inst) = &mut g.instances {
        for t in &mut inst.transforms {
            *t = m.multiply(t);
        }
    }
    if let Some(v) = &mut g.volume {
        // Resampled; a map that would need more voxels than allowed leaves
        // the grid where it was.
        if let Ok(t) = v.transformed(m) {
            *v = t;
        }
    }
    g
}

/// Join Geometry: all of `geometries` as one, component by component.
pub fn join(geometries: &[Geometry]) -> Geometry {
    let mut out = Geometry::default();
    for g in geometries {
        if let Some(m) = &g.mesh {
            match &mut out.mesh {
                Some(o) => o.append(m),
                None => out.mesh = Some(m.clone()),
            }
        }
        if let Some(p) = &g.points {
            match &mut out.points {
                Some(o) => {
                    let mut mo = Mesh {
                        positions: o.positions.clone(),
                        point_attributes: o.attributes.clone(),
                        face_offsets: vec![0].into(),
                        ..Default::default()
                    };
                    let mp = Mesh {
                        positions: p.positions.clone(),
                        point_attributes: p.attributes.clone(),
                        face_offsets: vec![0].into(),
                        ..Default::default()
                    };
                    mo.append(&mp);
                    o.positions = mo.positions;
                    o.attributes = mo.point_attributes;
                }
                None => out.points = Some(p.clone()),
            }
        }
        if let Some(c) = &g.curves {
            match &mut out.curves {
                Some(o) => o.append(c),
                None => out.curves = Some(c.clone()),
            }
        }
        if let Some(i) = &g.instances {
            match &mut out.instances {
                Some(o) => o.append(i),
                None => out.instances = Some(i.clone()),
            }
        }
        if let Some(v) = &g.volume {
            out.volume = Some(match &out.volume {
                Some(o) => o.union(v).unwrap_or_else(|_| o.clone()),
                None => v.clone(),
            });
        }
    }
    out
}

/// Delete Geometry: the selected elements of `domain` removed — points
/// (and the faces using them), faces (and points only they used), curve
/// points or whole curves, instances.
pub fn delete_geometry(geometry: &Geometry, domain: Domain, selection: &Field) -> Geometry {
    let mut g = geometry.clone();
    if let Some(m) = &g.mesh {
        let ctx = MeshContext {
            mesh: m,
            domain: if domain == Domain::Face {
                Domain::Face
            } else {
                Domain::Point
            },
        };
        let keep: Vec<bool> = bools(selection, &ctx).iter().map(|s| !s).collect();
        g.mesh = Some(if domain == Domain::Face {
            m.keep_faces(&keep)
        } else {
            m.keep_points(&keep)
        });
    }
    if let Some(p) = &g.points {
        let keep: Vec<usize> = bools(selection, &PointContext(p))
            .iter()
            .enumerate()
            .filter(|(_, s)| !**s)
            .map(|(i, _)| i)
            .collect();
        g.points = Some(PointCloud {
            positions: keep.iter().map(|&i| p.positions[i]).collect(),
            attributes: p
                .attributes
                .iter()
                .map(|(k, c)| (k.clone(), c.gather(&keep)))
                .collect(),
        });
    }
    if let Some(c) = &g.curves {
        let curve_domain = domain == Domain::Curve;
        let sel = bools(
            selection,
            &CurveContext {
                curves: c,
                domain: if curve_domain {
                    Domain::Curve
                } else {
                    Domain::Point
                },
            },
        );
        let mut out = Curves {
            curve_offsets: vec![0].into(),
            ..Default::default()
        };
        let mut kept_points = Vec::new();
        let mut kept_curves = Vec::new();
        for k in 0..c.curves_len() {
            if curve_domain && sel[k] {
                continue;
            }
            let pts: Vec<usize> = c.points(k).filter(|&i| curve_domain || !sel[i]).collect();
            if pts.len() < 2 {
                continue;
            }
            out.positions.extend(pts.iter().map(|&i| c.positions[i]));
            out.curve_offsets.push(out.positions.len() as u32);
            out.cyclic.push(c.cyclic[k]);
            kept_points.extend(pts);
            kept_curves.push(k);
        }
        out.point_attributes = c
            .point_attributes
            .iter()
            .map(|(n, col)| (n.clone(), col.gather(&kept_points)))
            .collect();
        out.curve_attributes = c
            .curve_attributes
            .iter()
            .map(|(n, col)| (n.clone(), col.gather(&kept_curves)))
            .collect();
        g.curves = Some(out);
    }
    if let Some(inst) = &g.instances {
        let keep: Vec<usize> = bools(selection, &InstanceContext(inst))
            .iter()
            .enumerate()
            .filter(|(_, s)| !**s)
            .map(|(i, _)| i)
            .collect();
        g.instances = Some(Instances {
            references: inst.references.clone(),
            reference_index: keep.iter().map(|&i| inst.reference_index[i]).collect(),
            transforms: keep.iter().map(|&i| inst.transforms[i]).collect(),
            attributes: inst
                .attributes
                .iter()
                .map(|(k, c)| (k.clone(), c.gather(&keep)))
                .collect(),
        });
    }
    g
}

/// Separate Geometry: (the selection, the rest).
pub fn separate_geometry(
    geometry: &Geometry,
    domain: Domain,
    selection: &Field,
) -> (Geometry, Geometry) {
    let inverted = Field::unary(super::field::Unary::Not, selection.clone());
    (
        delete_geometry(geometry, domain, &inverted),
        delete_geometry(geometry, domain, selection),
    )
}

/// Merge by Distance: mesh and cloud points closer than `distance` become
/// one; faces left with fewer than three points go.
pub fn merge_by_distance(geometry: &Geometry, distance: f32) -> Geometry {
    let mut g = geometry.clone();
    if let Some(m) = &g.mesh {
        g.mesh = Some(weld(m, distance));
    }
    if let Some(p) = &g.points {
        let as_mesh = Mesh {
            positions: p.positions.clone(),
            point_attributes: p.attributes.clone(),
            face_offsets: vec![0].into(),
            ..Default::default()
        };
        let w = weld(&as_mesh, distance);
        g.points = Some(PointCloud {
            positions: w.positions,
            attributes: w.point_attributes,
        });
    }
    g
}

/// Subdivide Mesh: each face split `level` times into quads through its
/// edges' midpoints and its centre, the shape kept (linear).
pub fn subdivide_mesh(geometry: &Geometry, level: u32) -> Geometry {
    subdivide(geometry, level, false)
}

/// Subdivision Surface: Catmull–Clark `level` times — the smooth limit
/// shape, boundaries kept as B-spline curves, no creases. See
/// [`subdivision_surface_with`].
pub fn subdivision_surface(geometry: &Geometry, level: u32) -> Geometry {
    subdivision_surface_with(geometry, level, &0.0.into(), &0.0.into(), false)
}

/// Subdivision Surface with Blender's inputs: `edge_crease` (on edges) and
/// `vertex_crease` (on points), 0–1, become OpenSubdiv sharpness `10·c²`, as
/// Blender converts them — 1 is sharp at every level, 0.5 for two and a half.
/// `keep_corners` is Boundary Smooth *Keep Corners*: a border vertex on one
/// face stays put (otherwise *All*: it rounds along the border).
///
/// The rules are [`crate::geometries::subdivision`]'s, which are checked
/// against Blender's OpenSubdiv.
pub fn subdivision_surface_with(
    geometry: &Geometry,
    level: u32,
    edge_crease: &Field,
    vertex_crease: &Field,
    keep_corners: bool,
) -> Geometry {
    let mut g = geometry.clone();
    let Some(mut m) = g.mesh.take() else {
        return g;
    };
    let sharpness = |field: &Field, domain: Domain, m: &Mesh| -> Vec<f32> {
        floats(field, &MeshContext { mesh: m, domain })
            .into_iter()
            .map(|c| {
                let c = if c.is_nan() { 0.0 } else { c.clamp(0.0, 1.0) };
                10.0 * c * c
            })
            .collect()
    };
    let mut crease = Crease {
        edges: sharpness(edge_crease, Domain::Edge, &m),
        points: sharpness(vertex_crease, Domain::Point, &m),
        keep_corners,
    };
    for _ in 0..level.min(6) {
        m = subdivide_once(&m, Some(&mut crease));
    }
    g.mesh = Some(m);
    g
}

/// Sharpness per edge (in [`Mesh::edges`] order) and per point, carried from
/// level to level.
struct Crease {
    edges: Vec<f32>,
    points: Vec<f32>,
    keep_corners: bool,
}

fn subdivide(geometry: &Geometry, level: u32, smooth: bool) -> Geometry {
    if smooth {
        return subdivision_surface(geometry, level);
    }
    let mut g = geometry.clone();
    let Some(mut m) = g.mesh.take() else {
        return g;
    };
    for _ in 0..level.min(6) {
        m = subdivide_once(&m, None);
    }
    g.mesh = Some(m);
    g
}

/// One level: linear without `crease`, Catmull–Clark with it.
fn subdivide_once(m: &Mesh, crease: Option<&mut Crease>) -> Mesh {
    use crate::geometries::subdivision::{decay, refine_points, Level, SHARPNESS_INFINITE};
    let np = m.positions.len();
    let edges = m.edges();
    let edge_index: std::collections::HashMap<[u32; 2], usize> =
        edges.iter().enumerate().map(|(i, e)| (*e, i)).collect();
    let mut edge_faces = vec![Vec::new(); edges.len()];
    for f in 0..m.faces_len() {
        let face = m.face(f);
        for i in 0..face.len() {
            let (a, b) = (face[i], face[(i + 1) % face.len()]);
            edge_faces[edge_index[&[a.min(b), a.max(b)]]].push(f);
        }
    }
    let (mut points, mut edge_points, centres) = match &crease {
        Some(c) => {
            let infinite = |s: &f32| {
                if *s >= SHARPNESS_INFINITE {
                    f32::INFINITY
                } else {
                    *s
                }
            };
            let edge_sharpness: Vec<f32> = c.edges.iter().map(infinite).collect();
            let vertex_sharpness: Vec<f32> = c.points.iter().map(infinite).collect();
            let offsets: Vec<u32> = m.face_offsets.iter().map(|&o| o as u32).collect();
            let r = refine_points(&Level {
                positions: &m.positions,
                offsets: &offsets,
                corners: &m.corner_verts,
                edges: &edges,
                edge_faces: &edge_faces,
                edge_sharpness: &edge_sharpness,
                vertex_sharpness: &vertex_sharpness,
                keep_corners: c.keep_corners,
            });
            (r.vertices, r.edges, r.faces)
        }
        None => (
            m.positions.to_vec(),
            edges
                .iter()
                .map(|e| (m.positions[e[0] as usize] + m.positions[e[1] as usize]) * 0.5)
                .collect(),
            m.face_centers(),
        ),
    };
    let edge_base = np as u32;
    let face_base = (np + edges.len()) as u32;
    points.append(&mut edge_points);
    points.extend_from_slice(&centres);
    let mut faces = Vec::new();
    let mut face_src = Vec::new();
    // Each new corner as a mix of old corners: the point's own, the middle
    // of an edge, the middle of the face.
    let mut corner_mix: Vec<Vec<(usize, f32)>> = Vec::new();
    for f in 0..m.faces_len() {
        let face = m.face(f);
        let k = face.len();
        let base = m.face_offsets[f] as usize;
        let whole: Vec<(usize, f32)> = (0..k).map(|c| (base + c, 1.0 / k as f32)).collect();
        for i in 0..k {
            let prev = face[(i + k - 1) % k];
            let cur = face[i];
            let next = face[(i + 1) % k];
            let e_in = edge_index[&[prev.min(cur), prev.max(cur)]] as u32 + edge_base;
            let e_out = edge_index[&[cur.min(next), cur.max(next)]] as u32 + edge_base;
            faces.push(vec![cur, e_out, face_base + f as u32, e_in]);
            face_src.push(f);
            let (cp, cc, cn) = (base + (i + k - 1) % k, base + i, base + (i + 1) % k);
            corner_mix.push(vec![(cc, 1.0)]);
            corner_mix.push(vec![(cc, 0.5), (cn, 0.5)]);
            corner_mix.push(whole.clone());
            corner_mix.push(vec![(cp, 0.5), (cc, 0.5)]);
        }
    }
    // Each new point's attributes: an old point's own, an edge's middle, a
    // face's mean.
    let mut point_mix: Vec<Vec<(usize, f32)>> = (0..np).map(|v| vec![(v, 1.0)]).collect();
    point_mix.extend(
        edges
            .iter()
            .map(|e| vec![(e[0] as usize, 0.5), (e[1] as usize, 0.5)]),
    );
    for f in 0..m.faces_len() {
        let face = m.face(f);
        point_mix.push(
            face.iter()
                .map(|&v| (v as usize, 1.0 / face.len() as f32))
                .collect(),
        );
    }
    let mut out = Mesh::new(points, &faces);
    if let Some(c) = crease {
        // The children's sharpness: each half of an edge one level less, the
        // inner edges smooth; each old point one level less, new ones smooth.
        let mut halves = std::collections::HashMap::new();
        for (e, &[a, b]) in edges.iter().enumerate() {
            let s = c.edges.get(e).map_or(0.0, |&s| decay(s));
            if s > 0.0 {
                let ep = edge_base + e as u32;
                halves.insert([a.min(ep), a.max(ep)], s);
                halves.insert([b.min(ep), b.max(ep)], s);
            }
        }
        c.edges = out
            .edges()
            .iter()
            .map(|e| halves.get(e).copied().unwrap_or(0.0))
            .collect();
        c.points = (0..out.positions.len())
            .map(|v| c.points.get(v).map_or(0.0, |&s| decay(s)))
            .collect();
    }
    out.face_attributes = m
        .face_attributes
        .iter()
        .map(|(k, c)| (k.clone(), c.gather(&face_src)))
        .collect();
    out.point_attributes = m
        .point_attributes
        .iter()
        .map(|(k, c)| (k.clone(), c.mix_rows(&point_mix)))
        .collect();
    out.corner_attributes = m
        .corner_attributes
        .iter()
        .map(|(k, c)| (k.clone(), c.mix_rows(&corner_mix)))
        .collect();
    out
}

/// Triangulate: every face of more than three corners fanned into
/// triangles.
pub fn triangulate(geometry: &Geometry) -> Geometry {
    let mut g = geometry.clone();
    if let Some(m) = &g.mesh {
        let tris = m.triangle_corners();
        let faces: Vec<Vec<u32>> = tris
            .iter()
            .map(|t| t.iter().map(|&c| m.corner_verts[c]).collect())
            .collect();
        let corner_face: Vec<usize> = (0..m.faces_len())
            .flat_map(|f| m.corner_range(f).map(move |_| f))
            .collect();
        let src: Vec<usize> = tris.iter().map(|t| corner_face[t[0]]).collect();
        let corners: Vec<usize> = tris.iter().flatten().copied().collect();
        let mut out = Mesh::new(m.positions.to_vec(), &faces);
        out.point_attributes = m.point_attributes.clone();
        out.face_attributes = m
            .face_attributes
            .iter()
            .map(|(k, c)| (k.clone(), c.gather(&src)))
            .collect();
        out.corner_attributes = m
            .corner_attributes
            .iter()
            .map(|(k, c)| (k.clone(), c.gather(&corners)))
            .collect();
        g.mesh = Some(out);
    }
    g
}

/// Flip Faces: the selected faces turned to face the other way.
pub fn flip_faces(geometry: &Geometry, selection: &Field) -> Geometry {
    let mut g = geometry.clone();
    if let Some(m) = &mut g.mesh {
        let sel = bools(
            selection,
            &MeshContext {
                mesh: m,
                domain: Domain::Face,
            },
        );
        for f in (0..m.faces_len()).filter(|&f| sel[f]) {
            let r = m.corner_range(f);
            m.corner_verts[r].reverse();
        }
    }
    g
}

/// Extrude Mesh (faces): the selected faces pushed out by `offset` (default
/// the normal) times `offset_scale`, walls built along the region's border —
/// the offset evaluated on the region's points. `individual` extrudes each
/// face on its own, the offset evaluated on that face (its normal, one
/// random value per face).
pub fn extrude_mesh(
    geometry: &Geometry,
    selection: &Field,
    offset: Option<&Field>,
    offset_scale: f32,
    individual: bool,
) -> Geometry {
    let mut g = geometry.clone();
    let Some(m) = g.mesh.take() else {
        return g;
    };
    let sel = bools(
        selection,
        &MeshContext {
            mesh: &m,
            domain: Domain::Face,
        },
    );
    let mut out = m.clone();
    let face_n = m.face_normals();
    let face_off: Option<Vec<Vector3>> = offset.filter(|_| individual).map(|f| {
        vectors(
            f,
            &MeshContext {
                mesh: &m,
                domain: Domain::Face,
            },
        )
    });
    let point_off: Vec<Vector3> = match offset {
        Some(f) => vectors(
            f,
            &MeshContext {
                mesh: &m,
                domain: Domain::Point,
            },
        ),
        None => m.point_normals(),
    };
    let mut new_faces: Vec<Vec<u32>> = (0..m.faces_len()).map(|f| m.face(f).to_vec()).collect();
    let mut extra: Vec<Vec<u32>> = Vec::new();
    // Where each new point and each side face's corners come from, so
    // their attributes follow (a side's corners take the corners of the
    // edge it was swept from).
    let mut point_src: Vec<usize> = (0..m.positions.len()).collect();
    let mut extra_corners: Vec<[usize; 4]> = Vec::new();
    if individual {
        for f in 0..m.faces_len() {
            if !sel[f] {
                continue;
            }
            let face = m.face(f).to_vec();
            let base = m.face_offsets[f] as usize;
            // Individually, the offset is the face's own, as Blender
            // evaluates it on the face domain: a random value is one per
            // face, the normal is the face's.
            let dir = match &face_off {
                Some(v) => v[f],
                None => face_n[f],
            };
            let top: Vec<u32> = face
                .iter()
                .map(|&v| {
                    out.positions
                        .push(m.positions[v as usize] + dir * offset_scale);
                    point_src.push(v as usize);
                    (out.positions.len() - 1) as u32
                })
                .collect();
            for i in 0..face.len() {
                let j = (i + 1) % face.len();
                extra.push(vec![face[i], face[j], top[j], top[i]]);
                extra_corners.push([base + i, base + j, base + j, base + i]);
            }
            new_faces[f] = top;
        }
    } else {
        // The region's points duplicated once, offset by their own offset.
        let mut dup = std::collections::HashMap::new();
        let mut region_normal = vec![Vector3::ZERO; m.positions.len()];
        for f in 0..m.faces_len() {
            if sel[f] {
                for &v in m.face(f) {
                    region_normal[v as usize] = region_normal[v as usize] + face_n[f];
                }
            }
        }
        let mut edge_count: std::collections::BTreeMap<[u32; 2], (u32, u32, usize, [usize; 2])> =
            Default::default();
        for f in 0..m.faces_len() {
            if !sel[f] {
                continue;
            }
            let face = m.face(f);
            let base = m.face_offsets[f] as usize;
            for i in 0..face.len() {
                let j = (i + 1) % face.len();
                let (a, b) = (face[i], face[j]);
                let e = edge_count.entry([a.min(b), a.max(b)]).or_insert((
                    a,
                    b,
                    0,
                    [base + i, base + j],
                ));
                e.2 += 1;
            }
        }
        for f in 0..m.faces_len() {
            if !sel[f] {
                continue;
            }
            let top: Vec<u32> = m
                .face(f)
                .iter()
                .map(|&v| {
                    *dup.entry(v).or_insert_with(|| {
                        let dir = match offset {
                            Some(_) => point_off[v as usize],
                            None => region_normal[v as usize].normalize(),
                        };
                        out.positions
                            .push(m.positions[v as usize] + dir * offset_scale);
                        point_src.push(v as usize);
                        (out.positions.len() - 1) as u32
                    })
                })
                .collect();
            new_faces[f] = top;
        }
        for (a, b, count, [ca, cb]) in edge_count.values() {
            if *count == 1 {
                extra.push(vec![*a, *b, dup[b], dup[a]]);
                extra_corners.push([*ca, *cb, *cb, *ca]);
            }
        }
    }
    // New points carry the attributes of the points they came from.
    let mut all = new_faces;
    let n_old = all.len();
    all.extend(extra);
    let mut rebuilt = Mesh::new(out.positions.to_vec(), &all);
    rebuilt.loose_edges = m.loose_edges.clone();
    let corner_face: Vec<usize> = (0..m.faces_len())
        .flat_map(|f| m.corner_range(f).map(move |_| f))
        .collect();
    for (k, c) in &m.face_attributes {
        let mut idx: Vec<usize> = (0..n_old).collect();
        idx.extend(extra_corners.iter().map(|q| corner_face[q[0]]));
        rebuilt.face_attributes.insert(k.clone(), c.gather(&idx));
    }
    for (k, c) in &m.point_attributes {
        rebuilt
            .point_attributes
            .insert(k.clone(), c.gather(&point_src));
    }
    let mut corner_src: Vec<usize> = (0..m.corner_verts.len()).collect();
    corner_src.extend(extra_corners.iter().flatten());
    for (k, c) in &m.corner_attributes {
        rebuilt
            .corner_attributes
            .insert(k.clone(), c.gather(&corner_src));
    }
    rebuilt.face_attributes.insert(
        "top".into(),
        Column::Bool((0..all.len()).map(|f| f < n_old && sel[f]).collect()),
    );
    rebuilt.face_attributes.insert(
        "side".into(),
        Column::Bool((0..all.len()).map(|f| f >= n_old).collect()),
    );
    g.mesh = Some(rebuilt);
    g
}

/// Convex Hull: the smallest convex mesh around every point of the
/// geometry.
pub fn convex_hull(geometry: &Geometry) -> Geometry {
    let mut pts = Vec::new();
    if let Some(m) = geometry.realized_mesh() {
        pts.extend(m.positions);
    }
    if let Some(p) = &geometry.points {
        pts.extend_from_slice(&p.positions);
    }
    if let Some(c) = &geometry.curves {
        pts.extend_from_slice(&c.positions);
    }
    if pts.len() < 4 {
        return Geometry::default();
    }
    let g = crate::geometries::ConvexGeometry::new(&pts);
    Geometry::from_mesh(mesh_from_buffer_geometry(&g))
}

/// Mesh Boolean: `a` with `b` added, taken away, or kept only where both
/// are — exact CSG (the `bvh-csg` feature).
#[cfg(feature = "bvh-csg")]
pub fn mesh_boolean(a: &Geometry, b: &Geometry, operation: BooleanOperation) -> Geometry {
    use crate::csg::{CsgBrush, CsgEvaluator, ADDITION, INTERSECTION, SUBTRACTION};
    let (Some(ma), Some(mb)) = (a.realized_mesh(), b.realized_mesh()) else {
        return a.clone();
    };
    let mut ev = CsgEvaluator::new();
    let mut ba = CsgBrush::new(ma.to_buffer_geometry());
    let mut bb = CsgBrush::new(mb.to_buffer_geometry());
    let op = match operation {
        BooleanOperation::Union => ADDITION,
        BooleanOperation::Difference => SUBTRACTION,
        BooleanOperation::Intersect => INTERSECTION,
    };
    let out = ev.evaluate(&mut ba, &mut bb, op);
    Geometry::from_mesh(mesh_from_buffer_geometry(&out))
}

/// What `mesh_boolean` does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BooleanOperation {
    Union,
    Difference,
    Intersect,
}

// ---- points and instances -----------------------------------------------------

/// Distribute Points on Faces: random points over the mesh's surface, on
/// average `density` a unit area (times the `density_factor` field per
/// face, if given), with `normal` and `id` attributes. Deterministic for a
/// `seed`.
/// About how many points [`distribute_points_on_faces`] would scatter: the
/// faces' area times their density. What a tree checks before asking.
pub fn distribute_estimate(
    geometry: &Geometry,
    density: f32,
    density_factor: Option<&Field>,
) -> f64 {
    let Some(m) = geometry.realized_mesh() else {
        return 0.0;
    };
    let ctx = MeshContext {
        mesh: &m,
        domain: Domain::Face,
    };
    let factor = density_factor.map(|f| floats(f, &ctx));
    let area: f64 = (0..m.faces_len())
        .map(|f| {
            let face = m.face(f);
            let p0 = m.positions[face[0] as usize];
            let a: f32 = (1..face.len().saturating_sub(1))
                .map(|i| {
                    (m.positions[face[i] as usize] - p0)
                        .cross(m.positions[face[i + 1] as usize] - p0)
                        .length()
                        * 0.5
                })
                .sum();
            let k = factor.as_ref().map_or(1.0, |v| v[f].max(0.0));
            // NaN counts as none, as the scattering takes it.
            if (a * k).is_nan() {
                0.0
            } else {
                (a * k) as f64
            }
        })
        .sum();
    area * density.max(0.0) as f64
}

pub fn distribute_points_on_faces(
    geometry: &Geometry,
    density: f32,
    density_factor: Option<&Field>,
    seed: u32,
) -> Geometry {
    let Some(m) = geometry.realized_mesh() else {
        return Geometry::default();
    };
    let ctx = MeshContext {
        mesh: &m,
        domain: Domain::Face,
    };
    let factor = density_factor.map(|f| floats(f, &ctx));
    let normals = m.face_normals();
    let mut pos = Vec::new();
    let mut nor = Vec::new();
    let mut ids = Vec::new();
    for f in 0..m.faces_len() {
        let face = m.face(f);
        let p0 = m.positions[face[0] as usize];
        for i in 1..face.len().saturating_sub(1) {
            let (p1, p2) = (
                m.positions[face[i] as usize],
                m.positions[face[i + 1] as usize],
            );
            let area = (p1 - p0).cross(p2 - p0).length() * 0.5;
            let d = density * factor.as_ref().map(|v| v[f].max(0.0)).unwrap_or(1.0);
            let expect = area * d;
            let tri = (f * 64 + i) as u32;
            let mut count = expect.floor() as u32;
            if hash01(tri, seed, 99) < expect - expect.floor() {
                count += 1;
            }
            for k in 0..count {
                let id = tri.wrapping_mul(4099).wrapping_add(k);
                let (mut u, mut v) = (hash01(id, seed, 1), hash01(id, seed, 2));
                if u + v > 1.0 {
                    u = 1.0 - u;
                    v = 1.0 - v;
                }
                pos.push(p0 + (p1 - p0) * u + (p2 - p0) * v);
                nor.push(normals[f]);
                ids.push(id as i32);
            }
        }
    }
    let mut cloud = PointCloud {
        positions: pos.into(),
        ..Default::default()
    };
    cloud
        .attributes
        .insert("normal".into(), Column::Vector(nor.into()));
    cloud
        .attributes
        .insert("id".into(), Column::Int(ids.into()));
    Geometry::from_points(cloud)
}

/// The points of a geometry and a context to evaluate fields on them: a
/// point cloud's, a mesh's points, curve points.
fn source_points(geometry: &Geometry) -> Option<(Vec<Vector3>, PointCloud)> {
    if let Some(p) = &geometry.points {
        return Some((p.positions.to_vec(), p.clone()));
    }
    if let Some(m) = &geometry.mesh {
        let mut cloud = PointCloud {
            positions: m.positions.clone(),
            attributes: m.point_attributes.clone(),
        };
        cloud
            .attributes
            .insert("normal".into(), Column::Vector(m.point_normals().into()));
        return Some((m.positions.to_vec(), cloud));
    }
    if let Some(c) = &geometry.curves {
        let mut cloud = PointCloud {
            positions: c.positions.clone(),
            attributes: c.point_attributes.clone(),
        };
        cloud
            .attributes
            .insert("normal".into(), Column::Vector(c.tangents().into()));
        return Some((c.positions.to_vec(), cloud));
    }
    None
}

/// Instance on Points: a copy of `instance` at each selected point,
/// rotated by `rotation` (Euler XYZ, radians — [`Field::align_to_normal`]
/// stands copies up along the surface) and scaled by `scale` (a float or a
/// vector). The point attributes go to the instances.
pub fn instance_on_points(
    points: &Geometry,
    selection: &Field,
    instance: &Geometry,
    rotation: &Field,
    scale: &Field,
) -> Geometry {
    let Some((pos, cloud)) = source_points(points) else {
        return Geometry::default();
    };
    let ctx = PointContext(&cloud);
    let sel = bools(selection, &ctx);
    // Rotations as rotations: an Euler is converted, a rotation (from Align
    // Rotation to Vector, say) taken as it is, gimbal lock and all avoided.
    let rot: Vec<Quaternion> = rotation
        .evaluate(&ctx)
        .iter()
        .map(Value::as_rotation)
        .collect();
    let scl = vectors(scale, &ctx);
    let kept: Vec<usize> = (0..pos.len()).filter(|&i| sel[i]).collect();
    let reference = Arc::new(instance.clone());
    let transforms = kept
        .iter()
        .map(|&i| Matrix4::compose(pos[i], rot[i], scl[i]))
        .collect();
    let mut out = Instances {
        references: vec![reference],
        reference_index: vec![0; kept.len()].into(),
        transforms,
        attributes: cloud
            .attributes
            .iter()
            .map(|(k, c)| (k.clone(), c.gather(&kept)))
            .collect(),
    };
    if let Some(existing) = &points.instances {
        out.append(existing);
    }
    Geometry::from_instances(out)
}

/// Realize Instances: every instance made real geometry — their meshes
/// transformed and joined into the one mesh.
pub fn realize_instances(geometry: &Geometry) -> Geometry {
    let Some(inst) = &geometry.instances else {
        return geometry.clone();
    };
    // Every component of every copy, nested instances realised first.
    let mut parts = vec![Geometry {
        instances: None,
        ..geometry.clone()
    }];
    let realized: Vec<Geometry> = inst
        .references
        .iter()
        .map(|r| realize_instances(r))
        .collect();
    for (i, m) in inst.transforms.iter().enumerate() {
        let mut part = transform_matrix(&realized[inst.reference_index[i] as usize], m);
        // Each instance's attributes onto its copy's points, as Blender
        // realises them — a clone coloured on the instance domain stays
        // that colour. The copy's own attribute of a name wins.
        for (name, col) in &inst.attributes {
            let v = col.get(i);
            if let Some(mesh) = &mut part.mesh
                && !mesh.point_attributes.contains_key(name)
                && !mesh.face_attributes.contains_key(name)
                && !mesh.corner_attributes.contains_key(name)
            {
                mesh.point_attributes
                    .insert(name.clone(), Column::filled(v, mesh.positions.len()));
            }
            if let Some(c) = &mut part.curves
                && !c.point_attributes.contains_key(name)
                && !c.curve_attributes.contains_key(name)
            {
                c.point_attributes
                    .insert(name.clone(), Column::filled(v, c.positions.len()));
            }
            if let Some(p) = &mut part.points {
                p.attributes
                    .entry(name.clone())
                    .or_insert_with(|| Column::filled(v, p.positions.len()));
            }
        }
        parts.push(part);
    }
    let mut out = join(&parts);
    out.instances = None;
    out
}

/// Mesh to Points: a point at each selected element of `domain` (points or
/// face centres), `radius` big.
pub fn mesh_to_points(
    geometry: &Geometry,
    domain: Domain,
    selection: &Field,
    radius: f32,
) -> Geometry {
    let Some(m) = &geometry.mesh else {
        return Geometry::default();
    };
    let d = if domain == Domain::Face {
        Domain::Face
    } else {
        Domain::Point
    };
    let ctx = MeshContext { mesh: m, domain: d };
    let sel = bools(selection, &ctx);
    let pos = ctx.position();
    let nor = ctx.normal();
    let kept: Vec<usize> = (0..pos.len()).filter(|&i| sel[i]).collect();
    let mut cloud = PointCloud {
        positions: kept.iter().map(|&i| pos[i]).collect(),
        ..Default::default()
    };
    if let Some(attrs) = m.attributes(d) {
        cloud.attributes = attrs
            .iter()
            .map(|(k, c)| (k.clone(), c.gather(&kept)))
            .collect();
    }
    cloud.attributes.insert(
        "normal".into(),
        Column::Vector(kept.iter().map(|&i| nor[i]).collect()),
    );
    cloud.attributes.insert(
        "radius".into(),
        Column::Float(vec![radius; kept.len()].into()),
    );
    Geometry::from_points(cloud)
}

/// Points to Vertices: the cloud as a mesh of loose points.
pub fn points_to_vertices(geometry: &Geometry) -> Geometry {
    let Some(p) = &geometry.points else {
        return Geometry::default();
    };
    Geometry::from_mesh(Mesh {
        positions: p.positions.clone(),
        face_offsets: vec![0].into(),
        point_attributes: p.attributes.clone(),
        ..Default::default()
    })
}

// ---- curves --------------------------------------------------------------------

/// Resample Curve: each curve as `count` points evenly spaced along its
/// length.
pub fn resample_curve(geometry: &Geometry, count: u32) -> Geometry {
    let geometry = &*super::curve_types::poly(geometry);
    let mut g = geometry.clone();
    let Some(c) = &geometry.curves else {
        return g;
    };
    let n = count.max(2) as usize;
    // Point attributes (radius, tilt…) are interpolated along.
    let lists = (0..c.curves_len())
        .map(|k| {
            let (idx, acc) = curve_lengths(c, k);
            let total = *acc.last().unwrap();
            let list = (0..n)
                .map(|s| {
                    let t = if c.cyclic[k] {
                        total * s as f32 / n as f32
                    } else {
                        total * s as f32 / (n - 1) as f32
                    };
                    sample_at(&idx, &acc, t)
                })
                .collect();
            (list, c.cyclic[k], k)
        })
        .collect();
    g.curves = Some(rebuild_curves(c, lists));
    g
}

/// Curve `k`'s rotation-minimising frames: (tangent, normal, binormal) per
/// point.
pub(super) fn curve_frames(curves: &Curves, k: usize) -> Vec<(Vector3, Vector3, Vector3)> {
    frames(curves, k)
}

/// Rotation-minimising frames along a curve: (tangent, normal, binormal)
/// per point, parallel-transported so a swept profile does not twist.
fn frames(curves: &Curves, k: usize) -> Vec<(Vector3, Vector3, Vector3)> {
    let tangents = curves.tangents();
    // Set Curve Normal's modes.
    if let Some(f) = super::elements::curve_normal_frames(curves, k, &tangents) {
        return f;
    }
    let r = curves.points(k);
    let mut out = Vec::with_capacity(r.len());
    let t0 = tangents[r.start];
    let mut n = if t0.cross(Vector3::UP).length() > 1e-3 {
        t0.cross(Vector3::UP).normalize()
    } else {
        t0.cross(Vector3::RIGHT).normalize()
    };
    for i in r {
        let t = tangents[i];
        n = (n - t * n.dot(t)).normalize();
        let b = t.cross(n);
        out.push((t, n, b));
    }
    out
}

/// Curve to Mesh: `profile` (a curve, in its XZ — or XY — plane) swept
/// along every curve, rings joined by quads; closed profiles make tubes,
/// and with `fill_caps` an open path's ends are closed. Without a profile,
/// each curve becomes a line of edges.
///
/// Attributes go to the mesh's points as Blender's do: each path point's
/// to the ring made from it, each curve's to all its points, and the
/// profile's points' to their place on every ring — the path's winning
/// where both have a name. The curve's own settings (`radius`, `tilt`,
/// handles) stay behind.
pub fn curve_to_mesh(geometry: &Geometry, profile: Option<&Geometry>, fill_caps: bool) -> Geometry {
    let geometry = &*super::curve_types::poly(geometry);
    let Some(c) = &geometry.curves else {
        return Geometry::default();
    };
    // The profile's shape, as the path's: a Bézier or NURBS profile
    // evaluated, not its control points.
    let profile = profile.map(super::curve_types::poly);
    let prof = profile
        .as_deref()
        .and_then(|p| p.curves.as_ref())
        .filter(|p| p.curves_len() > 0);
    let mut out = Mesh {
        face_offsets: vec![0].into(),
        ..Default::default()
    };
    // Where each mesh point came from: the path point, its curve, and
    // the profile point.
    let (mut from_point, mut from_curve, mut from_profile) = (Vec::new(), Vec::new(), Vec::new());
    for k in 0..c.curves_len() {
        let r = c.points(k);
        let fr = frames(c, k);
        match prof {
            None => {
                let base = out.positions.len() as u32;
                out.positions.extend(r.clone().map(|i| c.positions[i]));
                from_point.extend(r.clone());
                from_curve.extend(r.clone().map(|_| k));
                let n = r.len() as u32;
                for i in 0..n.saturating_sub(1) {
                    out.loose_edges.push([base + i, base + i + 1]);
                }
                if c.cyclic[k] && n > 2 {
                    out.loose_edges.push([base + n - 1, base]);
                }
            }
            Some(p) => {
                let pr_index: Vec<usize> = p.points(0).collect();
                let pr: Vec<Vector3> = pr_index.iter().map(|&i| p.positions[i]).collect();
                let pc = p.cyclic[0];
                let m = pr.len();
                let base = out.positions.len() as u32;
                let radius = match c.point_attributes.get("radius") {
                    Some(Column::Float(v)) => Some(v),
                    _ => None,
                };
                let tilt = match c.point_attributes.get("tilt") {
                    Some(Column::Float(v)) => Some(v),
                    _ => None,
                };
                for (j, i) in r.clone().enumerate() {
                    let (_, nrm, bin) = fr[j];
                    // Set Curve Radius scales the profile at each point,
                    // Set Curve Tilt turns it about the curve.
                    let rs = radius.map(|v| v[i]).unwrap_or(1.0);
                    let tilt = tilt.map(|v| v[i]).unwrap_or(0.0);
                    let (nrm, bin) = (
                        nrm * tilt.cos() + bin * tilt.sin(),
                        bin * tilt.cos() - nrm * tilt.sin(),
                    );
                    let (nrm, bin) = (nrm * rs, bin * rs);
                    for q in &pr {
                        // The profile's X across the curve's normal, its
                        // other axis (Z, or Y for an XY profile) along the
                        // binormal.
                        let v = if q.z.abs() > q.y.abs() { q.z } else { q.y };
                        out.positions.push(c.positions[i] + nrm * q.x + bin * v);
                    }
                    from_point.extend(std::iter::repeat_n(i, m));
                    from_curve.extend(std::iter::repeat_n(k, m));
                    from_profile.extend(pr_index.iter().copied());
                }
                let rings = r.len();
                let ring_pairs = if c.cyclic[k] { rings } else { rings - 1 };
                let cols = if pc { m } else { m - 1 };
                let at = |ring: usize, q: usize| base + ((ring % rings) * m + q % m) as u32;
                let mut faces = Vec::new();
                for ring in 0..ring_pairs {
                    for q in 0..cols {
                        faces.push(vec![
                            at(ring, q),
                            at(ring + 1, q),
                            at(ring + 1, q + 1),
                            at(ring, q + 1),
                        ]);
                    }
                }
                if fill_caps && pc && !c.cyclic[k] {
                    faces.push((0..m).rev().map(|q| at(0, q)).collect());
                    faces.push((0..m).map(|q| at(rings - 1, q)).collect());
                }
                for f in faces {
                    out.corner_verts.extend(f);
                    out.face_offsets.push(out.corner_verts.len() as u32);
                }
            }
        }
    }
    // Make the tube face out: if most faces point toward their curve, flip.
    if out.faces_len() > 0 {
        let normals = out.face_normals();
        let centres = out.face_centers();
        let mut inward = 0i64;
        for f in 0..out.faces_len() {
            let path_point = nearest(&c.positions, centres[f]);
            if normals[f].dot(centres[f] - path_point) < 0.0 {
                inward += 1;
            } else {
                inward -= 1;
            }
        }
        if inward > 0 {
            out.flip_faces();
        }
    }
    const SETTINGS: [&str; 9] = [
        "radius",
        "tilt",
        "handle_left",
        "handle_right",
        "handle_type_left",
        "handle_type_right",
        "nurbs_weight",
        "curve_type",
        "resolution",
    ];
    let carried = |name: &String| !SETTINGS.contains(&name.as_str());
    for (name, col) in c.point_attributes.iter().filter(|(k, _)| carried(k)) {
        out.point_attributes
            .insert(name.clone(), col.gather(&from_point));
    }
    for (name, col) in c.curve_attributes.iter().filter(|(k, _)| carried(k)) {
        out.point_attributes
            .entry(name.clone())
            .or_insert_with(|| col.gather(&from_curve));
    }
    if let Some(p) = prof.filter(|_| from_profile.len() == out.positions.len()) {
        for (name, col) in p.point_attributes.iter().filter(|(k, _)| carried(k)) {
            out.point_attributes
                .entry(name.clone())
                .or_insert_with(|| col.gather(&from_profile));
        }
    }
    Geometry::from_mesh(out)
}

fn nearest(points: &[Vector3], p: Vector3) -> Vector3 {
    points
        .iter()
        .copied()
        .min_by(|a, b| a.distance_to(p).total_cmp(&b.distance_to(p)))
        .unwrap_or(p)
}

/// Fill Curve: the closed curves filled — each with one n-gon, or, where
/// curves lie inside others (a letter's counter), the outer one
/// triangulated with the inner ones as holes (even–odd nesting, so an
/// island in a hole is filled again). The curves are taken to lie in one
/// plane; the faces face +Y, or toward the viewer of a vertical plane.
pub fn fill_curve(geometry: &Geometry) -> Geometry {
    let geometry = &*super::curve_types::poly(geometry);
    let Some(c) = &geometry.curves else {
        return Geometry::default();
    };
    let rings: Vec<Vec<usize>> = (0..c.curves_len())
        .map(|k| c.points(k).collect::<Vec<_>>())
        .filter(|r| r.len() >= 3)
        .collect();
    // The plane: the summed Newell normal of all the rings.
    let mut normal = Vector3::ZERO;
    for r in &rings {
        for i in 0..r.len() {
            let (a, b) = (c.positions[r[i]], c.positions[r[(i + 1) % r.len()]]);
            normal.x += (a.y - b.y) * (a.z + b.z);
            normal.y += (a.z - b.z) * (a.x + b.x);
            normal.z += (a.x - b.x) * (a.y + b.y);
        }
    }
    let normal = if normal.length() > 1e-12 {
        normal.normalize()
    } else {
        Vector3::UP
    };
    let seed = if normal.y.abs() < 0.9 {
        Vector3::UP
    } else {
        Vector3::RIGHT
    };
    let u = seed.cross(normal).normalize();
    let v = normal.cross(u);
    let flat = |i: usize| {
        crate::curves::shapes::Vec2d::new(
            c.positions[i].dot(u) as f64,
            c.positions[i].dot(v) as f64,
        )
    };
    let polys: Vec<Vec<crate::curves::shapes::Vec2d>> = rings
        .iter()
        .map(|r| r.iter().map(|&i| flat(i)).collect())
        .collect();
    let inside = |p: crate::curves::shapes::Vec2d, poly: &[crate::curves::shapes::Vec2d]| {
        let mut odd = false;
        for i in 0..poly.len() {
            let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
            if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x) {
                odd = !odd;
            }
        }
        odd
    };
    let area = |poly: &[crate::curves::shapes::Vec2d]| {
        crate::curves::shapes::shape_utils::area(poly).abs()
    };
    // Each ring's parents: the rings containing it.
    let containers: Vec<Vec<usize>> = (0..rings.len())
        .map(|a| {
            (0..rings.len())
                .filter(|&b| b != a && inside(polys[a][0], &polys[b]))
                .collect()
        })
        .collect();
    let mut faces: Vec<Vec<u32>> = Vec::new();
    for outer in 0..rings.len() {
        if containers[outer].len() % 2 == 1 {
            continue;
        }
        // Holes: rings one level deeper whose nearest container is this.
        let holes: Vec<usize> = (0..rings.len())
            .filter(|&h| {
                containers[h].len() == containers[outer].len() + 1
                    && containers[h]
                        .iter()
                        .min_by(|&&a, &&b| area(&polys[a]).total_cmp(&area(&polys[b])))
                        == Some(&outer)
            })
            .collect();
        if holes.is_empty() {
            faces.push(rings[outer].iter().map(|&i| i as u32).collect());
            continue;
        }
        let mut contour = polys[outer].clone();
        let mut hole_pts: Vec<Vec<crate::curves::shapes::Vec2d>> =
            holes.iter().map(|&h| polys[h].clone()).collect();
        let tris =
            crate::curves::shapes::shape_utils::triangulate_shape(&mut contour, &mut hole_pts);
        let mut index: Vec<u32> = rings[outer].iter().map(|&i| i as u32).collect();
        for &h in &holes {
            index.extend(rings[h].iter().map(|&i| i as u32));
        }
        faces.extend(
            tris.iter()
                .map(|t| t.iter().map(|&k| index[k as usize]).collect()),
        );
    }
    let mut m = Mesh::new(c.positions.to_vec(), &faces);
    // Face +Y (or toward the viewer of its plane) as Blender's fill faces up.
    let normals = m.face_normals();
    for (f, n) in normals.iter().enumerate().take(m.faces_len()) {
        if n.y < -1e-6 || (n.y.abs() <= 1e-6 && n.z < 0.0) {
            let r = m.corner_range(f);
            m.corner_verts[r].reverse();
        }
    }
    Geometry::from_mesh(m)
}

// ---- attributes --------------------------------------------------------------

/// Set Shade Smooth: the selected faces smooth (point normals) or flat.
pub fn set_shade_smooth(geometry: &Geometry, selection: &Field, smooth: bool) -> Geometry {
    let mut g = geometry.clone();
    if let Some(m) = &mut g.mesh {
        let sel = bools(
            selection,
            &MeshContext {
                mesh: m,
                domain: Domain::Face,
            },
        );
        let mut cur: Vec<bool> = match m.face_attributes.get("shade_smooth") {
            Some(Column::Bool(v)) => v.to_vec(),
            _ => vec![true; m.faces_len()],
        };
        for f in 0..cur.len() {
            if sel[f] {
                cur[f] = smooth;
            }
        }
        m.face_attributes
            .insert("shade_smooth".into(), Column::Bool(cur.into()));
    }
    g
}

/// Store Named Attribute: `value` evaluated on `domain` of every component
/// that has it, stored as `name`.
pub fn store_named_attribute(
    geometry: &Geometry,
    domain: Domain,
    name: &str,
    value: &Field,
) -> Geometry {
    let mut g = geometry.clone();
    if let Some(m) = &mut g.mesh {
        let d = match domain {
            Domain::Face | Domain::Corner => domain,
            _ => Domain::Point,
        };
        let col = value.evaluate_column(&MeshContext { mesh: m, domain: d });
        if let Some(a) = m.attributes_mut(d) {
            a.insert(name.into(), col);
        }
    }
    if let Some(p) = &mut g.points {
        let col = value.evaluate_column(&PointContext(p));
        p.attributes.insert(name.into(), col);
    }
    if let Some(c) = &mut g.curves {
        let d = if domain == Domain::Curve {
            Domain::Curve
        } else {
            Domain::Point
        };
        let col = value.evaluate_column(&CurveContext {
            curves: c,
            domain: d,
        });
        if d == Domain::Curve {
            c.curve_attributes.insert(name.into(), col);
        } else {
            c.point_attributes.insert(name.into(), col);
        }
    }
    if let Some(i) = &mut g.instances {
        let col = value.evaluate_column(&InstanceContext(i));
        i.attributes.insert(name.into(), col);
    }
    g
}

/// Capture Attribute: `value` evaluated now, on this geometry, and kept —
/// so it can be read after later nodes have moved or remade things. The
/// geometry carries it, and the field returned reads it back.
pub fn capture_attribute(geometry: &Geometry, domain: Domain, value: &Field) -> (Geometry, Field) {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let name = format!(
        ".capture_{}",
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    );
    (
        store_named_attribute(geometry, domain, &name, value),
        Field::Attribute(name),
    )
}

// ---- fields that need geometry nodes' own knowledge ----------------------------

impl Field {
    /// Align Euler to Vector: the rotation (Euler XYZ) turning +Y to
    /// `vector` — copies stood up along a surface's normal.
    pub fn align_to_normal(vector: Field) -> Field {
        Field::AlignToVector(Arc::new(vector))
    }
}

/// The Euler XYZ rotation taking +Y onto `v`.
pub(crate) fn euler_aligning_y(v: Vector3) -> Vector3 {
    let to = if v.length() > 0.0 {
        v.normalize()
    } else {
        Vector3::UP
    };
    let axis = Vector3::UP.cross(to);
    let q = if axis.length() < 1e-6 {
        if to.y > 0.0 {
            Quaternion::IDENTITY
        } else {
            Quaternion::from_axis_angle(Vector3::RIGHT, std::f32::consts::PI)
        }
    } else {
        Quaternion::from_axis_angle(
            axis.normalize(),
            Vector3::UP.dot(to).clamp(-1.0, 1.0).acos(),
        )
    };
    let e = Euler::from_quaternion(q, crate::math::EulerOrder::XYZ);
    Vector3::new(e.x, e.y, e.z)
}

/// Set Curve Radius: the `radius` of each selected curve point, which
/// Curve to Mesh scales its profile by (1 where unset).
pub fn set_curve_radius(geometry: &Geometry, selection: &Field, radius: &Field) -> Geometry {
    let mut g = geometry.clone();
    if let Some(c) = &mut g.curves {
        let ctx = CurveContext {
            curves: c,
            domain: Domain::Point,
        };
        let sel = bools(selection, &ctx);
        let new = floats(radius, &ctx);
        let mut col = match c.point_attributes.get("radius") {
            Some(Column::Float(v)) => v.clone(),
            _ => vec![1.0; c.positions.len()].into(),
        };
        for i in 0..col.len() {
            if sel[i] {
                col[i] = new[i];
            }
        }
        c.point_attributes
            .insert("radius".into(), Column::Float(col));
    }
    g
}

/// Curve to Points: a point at each curve point (after resampling every
/// curve to `count` when it is at least 2), with `tangent`, `normal` and
/// `rotation` (Euler aligning +Y to the tangent) attributes, and the curve
/// points' own attributes.
pub fn curve_to_points(geometry: &Geometry, count: u32) -> Geometry {
    let geometry = &*super::curve_types::poly(geometry);
    let src = if count >= 2 {
        resample_curve(geometry, count)
    } else {
        geometry.clone()
    };
    let Some(c) = &src.curves else {
        return Geometry::default();
    };
    let mut tangent = Vec::with_capacity(c.positions.len());
    let mut normal = Vec::with_capacity(c.positions.len());
    for k in 0..c.curves_len() {
        for (t, n, _) in frames(c, k) {
            tangent.push(t);
            normal.push(n);
        }
    }
    let rotation = tangent.iter().map(|t| euler_aligning_y(*t)).collect();
    let mut attributes = c.point_attributes.clone();
    attributes.insert("tangent".into(), Column::Vector(tangent.into()));
    attributes.insert("normal".into(), Column::Vector(normal.into()));
    attributes.insert("rotation".into(), Column::Vector(rotation));
    Geometry::from_points(PointCloud {
        positions: c.positions.clone(),
        attributes,
    })
}

/// Mesh to Curve: the selected edges chained into poly curves — closed
/// where a chain comes back to its start. Branch points end chains.
pub fn mesh_to_curve(geometry: &Geometry, selection: &Field) -> Geometry {
    let Some(m) = &geometry.mesh else {
        return Geometry::default();
    };
    let edges = m.edges();
    let sel = bools(
        selection,
        &MeshContext {
            mesh: m,
            domain: Domain::Edge,
        },
    );
    let mut adj: Vec<Vec<(u32, usize)>> = vec![Vec::new(); m.positions.len()];
    for (e, &[a, b]) in edges.iter().enumerate() {
        if sel[e] {
            adj[a as usize].push((b, e));
            adj[b as usize].push((a, e));
        }
    }
    let mut used = vec![false; edges.len()];
    let mut out = Curves {
        curve_offsets: vec![0].into(),
        ..Default::default()
    };
    let mut point_index: Vec<usize> = Vec::new();
    let walk =
        |start: usize, used: &mut Vec<bool>, out: &mut Curves, point_index: &mut Vec<usize>| {
            let mut chain = vec![start];
            let mut at = start;
            let mut cyclic = false;
            while let Some(&(next, e)) = adj[at].iter().find(|(_, e)| !used[*e]) {
                used[e] = true;
                if next as usize == start {
                    cyclic = true;
                    break;
                }
                chain.push(next as usize);
                at = next as usize;
                if adj[at].len() != 2 {
                    break;
                }
            }
            out.positions.extend(chain.iter().map(|&v| m.positions[v]));
            point_index.extend(&chain);
            out.curve_offsets.push(out.positions.len() as u32);
            out.cyclic.push(cyclic);
        };
    // Chains from ends and branch points first, then the closed loops left.
    for (v, edges) in adj.iter().enumerate() {
        if edges.len() != 2 {
            while edges.iter().any(|(_, e)| !used[*e]) {
                walk(v, &mut used, &mut out, &mut point_index);
            }
        }
    }
    for (v, edges) in adj.iter().enumerate() {
        while edges.iter().any(|(_, e)| !used[*e]) {
            walk(v, &mut used, &mut out, &mut point_index);
        }
    }
    out.point_attributes = m
        .point_attributes
        .iter()
        .map(|(k, c)| (k.clone(), c.gather(&point_index)))
        .collect();
    Geometry::from_curves(out)
}

/// Points: `count` points, each at `position` and `radius` big (fields of
/// the point's index).
pub fn points(count: u32, position: &Field, radius: &Field) -> Geometry {
    let cloud = PointCloud {
        positions: vec![Vector3::ZERO; count as usize].into(),
        ..Default::default()
    };
    let ctx = PointContext(&cloud);
    let positions = vectors(position, &ctx);
    let radius = floats(radius, &ctx);
    let mut attributes = Attributes::new();
    attributes.insert("radius".into(), Column::Float(radius.into()));
    Geometry::from_points(PointCloud {
        positions: positions.into(),
        attributes,
    })
}

/// Duplicate Elements: each selected point, face or instance copied
/// `amount` times (a field per element), a `duplicate_index` attribute
/// numbering the copies of each. The result is only the copies, as
/// Blender's is.
/// How many elements [`duplicate_elements`] would make: the selected
/// elements' amounts summed, each face counted with its corners.
pub fn duplicate_estimate(
    geometry: &Geometry,
    domain: Domain,
    selection: &Field,
    amount: &Field,
) -> f64 {
    let total = |ctx: &dyn FieldContext, size: &dyn Fn(usize) -> usize| -> f64 {
        let sel = bools(selection, ctx);
        let amount = amount.evaluate(ctx);
        (0..ctx.size())
            .filter(|&i| sel[i])
            .map(|i| amount[i].as_int().max(0) as f64 * size(i).max(1) as f64)
            .sum()
    };
    match domain {
        Domain::Instance => geometry
            .instances
            .as_ref()
            .map_or(0.0, |inst| total(&InstanceContext(inst), &|_| 1)),
        Domain::Face => geometry.mesh.as_ref().map_or(0.0, |m| {
            total(
                &MeshContext {
                    mesh: m,
                    domain: Domain::Face,
                },
                &|f| m.face(f).len(),
            )
        }),
        _ => source_points(geometry).map_or(0.0, |(_, cloud)| total(&PointContext(&cloud), &|_| 1)),
    }
}

pub fn duplicate_elements(
    geometry: &Geometry,
    domain: Domain,
    selection: &Field,
    amount: &Field,
) -> Geometry {
    let repeat = |ctx: &dyn FieldContext| -> (Vec<usize>, Vec<i32>) {
        let sel = bools(selection, ctx);
        let amount: Vec<i32> = amount
            .evaluate(ctx)
            .iter()
            .map(|v| v.as_int().max(0))
            .collect();
        let mut src = Vec::new();
        let mut dup = Vec::new();
        for i in 0..ctx.size() {
            if sel[i] {
                for k in 0..amount[i] {
                    src.push(i);
                    dup.push(k);
                }
            }
        }
        (src, dup)
    };
    match domain {
        Domain::Instance => {
            let Some(inst) = &geometry.instances else {
                return Geometry::default();
            };
            let (src, dup) = repeat(&InstanceContext(inst));
            let mut attributes: Attributes = inst
                .attributes
                .iter()
                .map(|(k, c)| (k.clone(), c.gather(&src)))
                .collect();
            attributes.insert("duplicate_index".into(), Column::Int(dup.into()));
            Geometry::from_instances(Instances {
                references: inst.references.clone(),
                reference_index: src.iter().map(|&i| inst.reference_index[i]).collect(),
                transforms: src.iter().map(|&i| inst.transforms[i]).collect(),
                attributes,
            })
        }
        Domain::Face => {
            let Some(m) = &geometry.mesh else {
                return Geometry::default();
            };
            let (src, dup) = repeat(&MeshContext {
                mesh: m,
                domain: Domain::Face,
            });
            let mut out = Mesh {
                face_offsets: vec![0].into(),
                ..Default::default()
            };
            let mut point_src = Vec::new();
            let mut corner_src = Vec::new();
            for &f in &src {
                for c in m.face_offsets[f] as usize..m.face_offsets[f + 1] as usize {
                    out.corner_verts.push(out.positions.len() as u32);
                    out.positions.push(m.positions[m.corner_verts[c] as usize]);
                    point_src.push(m.corner_verts[c] as usize);
                    corner_src.push(c);
                }
                out.face_offsets.push(out.corner_verts.len() as u32);
            }
            out.point_attributes = m
                .point_attributes
                .iter()
                .map(|(k, c)| (k.clone(), c.gather(&point_src)))
                .collect();
            out.face_attributes = m
                .face_attributes
                .iter()
                .map(|(k, c)| (k.clone(), c.gather(&src)))
                .collect();
            out.corner_attributes = m
                .corner_attributes
                .iter()
                .map(|(k, c)| (k.clone(), c.gather(&corner_src)))
                .collect();
            out.face_attributes
                .insert("duplicate_index".into(), Column::Int(dup.into()));
            Geometry::from_mesh(out)
        }
        _ => {
            let Some((pos, cloud)) = source_points(geometry) else {
                return Geometry::default();
            };
            let (src, dup) = repeat(&PointContext(&cloud));
            let mut attributes: Attributes = cloud
                .attributes
                .iter()
                .map(|(k, c)| (k.clone(), c.gather(&src)))
                .collect();
            attributes.insert("duplicate_index".into(), Column::Int(dup.into()));
            Geometry::from_points(PointCloud {
                positions: src.iter().map(|&i| pos[i]).collect(),
                attributes,
            })
        }
    }
}

fn find_root(p: &mut [usize], mut i: usize) -> usize {
    while p[i] != i {
        p[i] = p[p[i]];
        i = p[i];
    }
    i
}

/// Faces grouped into islands: selected faces sharing a point are one.
fn face_islands(m: &Mesh, sel: &[bool]) -> Vec<Vec<usize>> {
    let mut parent: Vec<usize> = (0..m.faces_len()).collect();
    let mut owner: Vec<Option<usize>> = vec![None; m.positions.len()];
    for f in (0..m.faces_len()).filter(|&f| sel[f]) {
        for &v in m.face(f) {
            match owner[v as usize] {
                Some(g) => {
                    let (a, b) = (find_root(&mut parent, g), find_root(&mut parent, f));
                    parent[a] = b;
                }
                None => owner[v as usize] = Some(f),
            }
        }
    }
    let mut groups: std::collections::BTreeMap<usize, Vec<usize>> = Default::default();
    for f in (0..m.faces_len()).filter(|&f| sel[f]) {
        let root = find_root(&mut parent, f);
        groups.entry(root).or_default().push(f);
    }
    groups.into_values().collect()
}

/// Scale Elements: each island of selected faces (faces sharing a point
/// move together) scaled about its centre — or the mean `center` of its
/// faces when given — by its faces' mean `scale`.
pub fn scale_elements(
    geometry: &Geometry,
    selection: &Field,
    scale: &Field,
    center: Option<&Field>,
) -> Geometry {
    let mut g = geometry.clone();
    let Some(m) = &mut g.mesh else {
        return g;
    };
    let ctx = MeshContext {
        mesh: m,
        domain: Domain::Face,
    };
    let sel = bools(selection, &ctx);
    let scl = floats(scale, &ctx);
    let ctr = center.map(|c| vectors(c, &ctx));
    let centres = m.face_centers();
    let mut moved = m.positions.clone();
    for island in face_islands(m, &sel) {
        let n = island.len() as f32;
        let s = island.iter().map(|&f| scl[f]).sum::<f32>() / n;
        let from = ctr.as_ref().unwrap_or(&centres);
        let c = island.iter().fold(Vector3::ZERO, |a, &f| a + from[f]) * (1.0 / n);
        let mut seen = std::collections::HashSet::new();
        for &f in &island {
            for &v in m.face(f) {
                if seen.insert(v) {
                    moved[v as usize] = c + (m.positions[v as usize] - c) * s;
                }
            }
        }
    }
    m.positions = moved;
    g
}

/// Split Edges: every selected edge cut open — the faces on either side
/// get their own copies of its points, so it shades sharp and the faces
/// can move apart.
pub fn split_edges(geometry: &Geometry, selection: &Field) -> Geometry {
    let mut g = geometry.clone();
    let Some(m) = &geometry.mesh else {
        return g;
    };
    let edges = m.edges();
    let sel = bools(
        selection,
        &MeshContext {
            mesh: m,
            domain: Domain::Edge,
        },
    );
    let selected: std::collections::HashSet<[u32; 2]> = edges
        .iter()
        .zip(&sel)
        .filter(|(_, s)| **s)
        .map(|(e, _)| *e)
        .collect();
    // Corners at one point are joined across every unselected edge their
    // two faces share; each joined group keeps one point.
    let n = m.corner_verts.len();
    let mut parent: Vec<usize> = (0..n).collect();
    let mut by_edge: std::collections::BTreeMap<[u32; 2], Vec<(usize, usize)>> = Default::default();
    for f in 0..m.faces_len() {
        let (s, e) = (m.face_offsets[f] as usize, m.face_offsets[f + 1] as usize);
        let len = e - s;
        for i in 0..len {
            let (c0, c1) = (s + i, s + (i + 1) % len);
            let (a, b) = (m.corner_verts[c0], m.corner_verts[c1]);
            let pair = if a < b { (c0, c1) } else { (c1, c0) };
            by_edge.entry([a.min(b), a.max(b)]).or_default().push(pair);
        }
    }
    for (key, uses) in &by_edge {
        if selected.contains(key) {
            continue;
        }
        for w in uses.windows(2) {
            for (x, y) in [(w[0].0, w[1].0), (w[0].1, w[1].1)] {
                let (a, b) = (find_root(&mut parent, x), find_root(&mut parent, y));
                parent[a] = b;
            }
        }
    }
    let mut new_index: std::collections::HashMap<usize, u32> = Default::default();
    let mut point_src = Vec::new();
    let mut corner_verts = Vec::with_capacity(n);
    for c in 0..n {
        let root = find_root(&mut parent, c);
        let v = *new_index.entry(root).or_insert_with(|| {
            point_src.push(m.corner_verts[c] as usize);
            (point_src.len() - 1) as u32
        });
        corner_verts.push(v);
    }
    // Points no face uses (a line mesh's) are kept, after.
    let mut used = vec![false; m.positions.len()];
    for &v in &m.corner_verts {
        used[v as usize] = true;
    }
    let mut remap_loose = vec![u32::MAX; m.positions.len()];
    for v in 0..m.positions.len() {
        if !used[v] {
            remap_loose[v] = point_src.len() as u32;
            point_src.push(v);
        }
    }
    let out = g.mesh.as_mut().unwrap();
    out.positions = point_src.iter().map(|&v| m.positions[v]).collect();
    out.corner_verts = corner_verts.into();
    out.point_attributes = m
        .point_attributes
        .iter()
        .map(|(k, c)| (k.clone(), c.gather(&point_src)))
        .collect();
    out.loose_edges = m
        .loose_edges
        .iter()
        .filter(|e| !used[e[0] as usize] && !used[e[1] as usize])
        .map(|e| [remap_loose[e[0] as usize], remap_loose[e[1] as usize]])
        .collect();
    g
}

fn edit_instances(
    geometry: &Geometry,
    selection: &Field,
    value: &Field,
    f: impl Fn(&Matrix4, Vector3) -> Matrix4,
) -> Geometry {
    let mut g = geometry.clone();
    if let Some(inst) = &mut g.instances {
        let ctx = InstanceContext(inst);
        let sel = bools(selection, &ctx);
        let v = vectors(value, &ctx);
        let transforms = inst.transforms.make_mut();
        for i in 0..transforms.len() {
            if sel[i] {
                transforms[i] = f(&transforms[i], v[i]);
            }
        }
    }
    g
}

/// Translate Instances: moved by a vector — along each instance's own
/// axes when `local`, else the geometry's.
pub fn translate_instances(
    geometry: &Geometry,
    selection: &Field,
    translation: &Field,
    local: bool,
) -> Geometry {
    edit_instances(geometry, selection, translation, |m, t| {
        let step = Matrix4::compose(t, Quaternion::IDENTITY, Vector3::ONE);
        if local {
            m.multiply(&step)
        } else {
            step.multiply(m)
        }
    })
}

/// Rotate Instances: turned by an Euler rotation (XYZ, radians) about each
/// instance's own origin — about its own axes when `local`.
pub fn rotate_instances(
    geometry: &Geometry,
    selection: &Field,
    rotation: &Field,
    local: bool,
) -> Geometry {
    edit_instances(geometry, selection, rotation, |m, r| {
        let (t, q, s) = m.decompose();
        let rq = euler(r);
        let q = if local {
            q.multiply(rq)
        } else {
            rq.multiply(q)
        };
        Matrix4::compose(t, q, s)
    })
}

/// Scale Instances: each scaled about its own origin, along its own axes.
pub fn scale_instances(geometry: &Geometry, selection: &Field, scale: &Field) -> Geometry {
    edit_instances(geometry, selection, scale, |m, s| {
        m.multiply(&Matrix4::compose(Vector3::ZERO, Quaternion::IDENTITY, s))
    })
}

pub use super::sample::{attribute_statistic, bounding_box, domain_size};

// ---- more curves ---------------------------------------------------------------

/// A new curve point between two old ones: `a + (b − a) × t`, or — with a
/// position given — placed there, its attributes still from `a`…`b`.
#[derive(Clone, Copy)]
pub(super) struct CurveSample {
    pub(super) a: usize,
    pub(super) b: usize,
    pub(super) t: f32,
    pub(super) at: Option<Vector3>,
}

impl CurveSample {
    pub(super) fn lerp(a: usize, b: usize, t: f32) -> Self {
        Self { a, b, t, at: None }
    }
}

/// Curves rebuilt from samples of `c` — one list per new curve, with its
/// cyclic flag and the old curve it came from — point attributes
/// interpolated (floats and vectors linearly, others from the nearer).
pub(super) fn rebuild_curves(c: &Curves, curves: Vec<(Vec<CurveSample>, bool, usize)>) -> Curves {
    let mut out = Curves {
        curve_offsets: vec![0].into(),
        ..Default::default()
    };
    let mut samples = Vec::new();
    let mut from_curve = Vec::new();
    for (list, cyclic, k) in curves {
        for s in &list {
            out.positions
                .push(s.at.unwrap_or_else(|| c.positions[s.a].lerp(c.positions[s.b], s.t)));
        }
        samples.extend(list);
        out.curve_offsets.push(out.positions.len() as u32);
        out.cyclic.push(cyclic);
        from_curve.push(k);
    }
    for (name, col) in &c.point_attributes {
        let near: Vec<usize> = samples
            .iter()
            .map(|s| if s.t < 0.5 { s.a } else { s.b })
            .collect();
        let new = match col {
            Column::Float(v) => Column::Float(
                samples
                    .iter()
                    .map(|s| v[s.a] + (v[s.b] - v[s.a]) * s.t)
                    .collect(),
            ),
            Column::Vector(v) => {
                Column::Vector(samples.iter().map(|s| v[s.a].lerp(v[s.b], s.t)).collect())
            }
            other => other.gather(&near),
        };
        out.point_attributes.insert(name.clone(), new);
    }
    out.curve_attributes = c
        .curve_attributes
        .iter()
        .map(|(k, col)| (k.clone(), col.gather(&from_curve)))
        .collect();
    out
}

/// Cumulative lengths along curve `k`'s points (closing segment included
/// when cyclic), with the point index each length is at.
fn curve_lengths(c: &Curves, k: usize) -> (Vec<usize>, Vec<f32>) {
    let mut idx: Vec<usize> = c.points(k).collect();
    if c.cyclic[k] && idx.len() > 1 {
        idx.push(idx[0]);
    }
    let mut acc = vec![0.0f32];
    for w in idx.windows(2) {
        acc.push(acc.last().unwrap() + c.positions[w[0]].distance_to(c.positions[w[1]]));
    }
    (idx, acc)
}

/// The sample at length `t` along a curve described by `curve_lengths`.
fn sample_at(idx: &[usize], acc: &[f32], t: f32) -> CurveSample {
    if idx.len() < 2 {
        return CurveSample::lerp(idx[0], idx[0], 0.0);
    }
    let seg = acc
        .windows(2)
        .position(|w| t <= w[1])
        .unwrap_or(acc.len() - 2);
    let (a, b) = (acc[seg], acc[seg + 1]);
    CurveSample::lerp(
        idx[seg],
        idx[seg + 1],
        if b > a {
            ((t - a) / (b - a)).clamp(0.0, 1.0)
        } else {
            0.0
        },
    )
}

pub use super::curve_types::{
    bezier_segment, handle_type_selection, set_handle_positions, set_handle_type,
    set_spline_cyclic, set_spline_resolution, set_spline_type,
};
pub use super::volume::{
    distribute_points_in_volume, mesh_to_volume, points_to_volume, volume_cube, volume_to_mesh,
};

/// Arc: part of a circle in the XZ plane, `sweep` radians from
/// `start_angle`, `resolution` points; closed when it goes all the way.
pub fn curve_arc(resolution: u32, radius: f32, start_angle: f32, sweep: f32) -> Geometry {
    let n = resolution.max(2) as usize;
    let full = sweep.abs() >= std::f32::consts::TAU - 1e-5;
    let steps = if full { n } else { n - 1 };
    let pts = (0..n)
        .map(|i| {
            let a = start_angle + sweep * i as f32 / steps as f32;
            Vector3::new(radius * a.cos(), 0.0, radius * a.sin())
        })
        .collect();
    Geometry::from_curves(Curves::single(pts, full))
}

/// Star: `points` tips at `outer_radius` and as many dents at
/// `inner_radius`, the dents turned by `twist` radians; closed, in XZ. A
/// `selection` attribute marks the tips, as Blender's Outer Points.
pub fn curve_star(points: u32, inner_radius: f32, outer_radius: f32, twist: f32) -> Geometry {
    let n = points.max(3) as usize;
    let mut pts = Vec::with_capacity(2 * n);
    let mut outer = Vec::with_capacity(2 * n);
    for i in 0..2 * n {
        let tip = i % 2 == 0;
        let a = std::f32::consts::PI * i as f32 / n as f32 + if tip { 0.0 } else { twist };
        let r = if tip { outer_radius } else { inner_radius };
        pts.push(Vector3::new(r * a.cos(), 0.0, r * a.sin()));
        outer.push(tip);
    }
    let mut c = Curves::single(pts, true);
    c.point_attributes
        .insert("outer_points".into(), Column::Bool(outer.into()));
    Geometry::from_curves(c)
}

/// Quadrilateral: a `width` × `height` rectangle in XZ, closed.
pub fn curve_quadrilateral(width: f32, height: f32) -> Geometry {
    let (x, z) = (width / 2.0, height / 2.0);
    let pts = vec![
        Vector3::new(-x, 0.0, -z),
        Vector3::new(x, 0.0, -z),
        Vector3::new(x, 0.0, z),
        Vector3::new(-x, 0.0, z),
    ];
    Geometry::from_curves(Curves::single(pts, true))
}

/// Reverse Curve: each selected curve's points in the other order.
pub fn reverse_curve(geometry: &Geometry, selection: &Field) -> Geometry {
    let Some(c) = &geometry.curves else {
        return geometry.clone();
    };
    let sel = bools(
        selection,
        &CurveContext {
            curves: c,
            domain: Domain::Curve,
        },
    );
    let lists = (0..c.curves_len())
        .map(|k| {
            let mut idx: Vec<usize> = c.points(k).collect();
            if sel[k] {
                idx.reverse();
            }
            (
                idx.into_iter()
                    .map(|i| CurveSample::lerp(i, i, 0.0))
                    .collect(),
                c.cyclic[k],
                k,
            )
        })
        .collect();
    let mut out = rebuild_curves(c, lists);
    // A reversed Bézier's left handles are its right ones.
    if let (Some(Column::Vector(l)), Some(Column::Vector(r))) = (
        out.point_attributes.get("handle_left").cloned(),
        out.point_attributes.get("handle_right").cloned(),
    ) {
        let (mut nl, mut nr) = (l.clone(), r.clone());
        for k in (0..out.curves_len()).filter(|&k| sel[k]) {
            for i in out.points(k) {
                nl[i] = r[i];
                nr[i] = l[i];
            }
        }
        out.point_attributes
            .insert("handle_left".into(), Column::Vector(nl));
        out.point_attributes
            .insert("handle_right".into(), Column::Vector(nr));
    }
    let mut g = geometry.clone();
    g.curves = Some(out);
    g
}

/// Subdivide Curve: `cuts` new points evenly in every segment.
pub fn subdivide_curve(geometry: &Geometry, cuts: u32) -> Geometry {
    let geometry = &*super::curve_types::poly(geometry);
    let Some(c) = &geometry.curves else {
        return geometry.clone();
    };
    let lists = (0..c.curves_len())
        .map(|k| {
            let idx: Vec<usize> = c.points(k).collect();
            let mut list = Vec::new();
            let segs = if c.cyclic[k] {
                idx.len()
            } else {
                idx.len().saturating_sub(1)
            };
            for s in 0..idx.len() {
                list.push(CurveSample::lerp(idx[s], idx[s], 0.0));
                if s < segs {
                    let (a, b) = (idx[s], idx[(s + 1) % idx.len()]);
                    for j in 1..=cuts {
                        list.push(CurveSample::lerp(a, b, j as f32 / (cuts + 1) as f32));
                    }
                }
            }
            (list, c.cyclic[k], k)
        })
        .collect();
    let mut g = geometry.clone();
    g.curves = Some(rebuild_curves(c, lists));
    g
}

/// Trim Curve: each curve kept from `start` to `end` (factors of its
/// length, 0 to 1); a trimmed closed curve opens.
pub fn trim_curve(geometry: &Geometry, start: f32, end: f32) -> Geometry {
    let geometry = &*super::curve_types::poly(geometry);
    let Some(c) = &geometry.curves else {
        return geometry.clone();
    };
    let (start, end) = (start.clamp(0.0, 1.0), end.clamp(0.0, 1.0));
    let (start, end) = (start.min(end), start.max(end));
    let lists = (0..c.curves_len())
        .map(|k| {
            let (idx, acc) = curve_lengths(c, k);
            let total = *acc.last().unwrap();
            let (t0, t1) = (start * total, end * total);
            let mut list = vec![sample_at(&idx, &acc, t0)];
            for (j, &l) in acc.iter().enumerate() {
                if l > t0 + 1e-6 && l < t1 - 1e-6 {
                    list.push(CurveSample::lerp(idx[j], idx[j], 0.0));
                }
            }
            list.push(sample_at(&idx, &acc, t1));
            let whole = start <= 0.0 && end >= 1.0 && c.cyclic[k];
            if whole {
                list.pop();
                list.remove(0);
                list.insert(0, CurveSample::lerp(idx[0], idx[0], 0.0));
            }
            (list, whole, k)
        })
        .collect();
    let mut g = geometry.clone();
    g.curves = Some(rebuild_curves(c, lists));
    g
}

/// Fillet Curve: every corner rounded with `count` points, `radius` back
/// along each segment (at most half of it) — a quadratic arc through the
/// corner's tangents, so a fillet of a right angle is near a circle's.
pub fn fillet_curve(geometry: &Geometry, radius: f32, count: u32) -> Geometry {
    let geometry = &*super::curve_types::poly(geometry);
    let Some(c) = &geometry.curves else {
        return geometry.clone();
    };
    let count = count.max(1);
    let lists = (0..c.curves_len())
        .map(|k| {
            let idx: Vec<usize> = c.points(k).collect();
            let n = idx.len();
            let mut list = Vec::new();
            for (j, &i) in idx.iter().enumerate() {
                let end = !c.cyclic[k] && (j == 0 || j + 1 == n);
                if end || n < 3 {
                    list.push(CurveSample::lerp(i, i, 0.0));
                    continue;
                }
                let (pi, ni) = (idx[(j + n - 1) % n], idx[(j + 1) % n]);
                let (p, a, b) = (c.positions[i], c.positions[pi], c.positions[ni]);
                let (la, lb) = (p.distance_to(a), p.distance_to(b));
                let da = radius.min(la / 2.0);
                let db = radius.min(lb / 2.0);
                let pa = p + (a - p) * (da / la.max(1e-12));
                let pb = p + (b - p) * (db / lb.max(1e-12));
                for s in 0..=count {
                    let t = s as f32 / count as f32;
                    let u = 1.0 - t;
                    let at = pa * (u * u) + p * (2.0 * u * t) + pb * (t * t);
                    // Attributes from the corner's own point.
                    list.push(CurveSample {
                        a: i,
                        b: i,
                        t: 0.0,
                        at: Some(at),
                    });
                }
            }
            (list, c.cyclic[k], k)
        })
        .collect();
    let mut g = geometry.clone();
    g.curves = Some(rebuild_curves(c, lists));
    g
}

/// Curve Length: all the curves' lengths together.
pub fn curve_length(geometry: &Geometry) -> f32 {
    let geometry = &*super::curve_types::poly(geometry);
    let Some(c) = &geometry.curves else {
        return 0.0;
    };
    (0..c.curves_len())
        .map(|k| *curve_lengths(c, k).1.last().unwrap())
        .sum()
}

/// Set Curve Tilt: each selected curve point's `tilt`, radians, which
/// Curve to Mesh turns its profile by about the curve.
pub fn set_curve_tilt(geometry: &Geometry, selection: &Field, tilt: &Field) -> Geometry {
    let mut g = geometry.clone();
    if let Some(c) = &mut g.curves {
        let ctx = CurveContext {
            curves: c,
            domain: Domain::Point,
        };
        let sel = bools(selection, &ctx);
        let new = floats(tilt, &ctx);
        let mut col = match c.point_attributes.get("tilt") {
            Some(Column::Float(v)) => v.clone(),
            _ => vec![0.0; c.positions.len()].into(),
        };
        for i in 0..col.len() {
            if sel[i] {
                col[i] = new[i];
            }
        }
        c.point_attributes.insert("tilt".into(), Column::Float(col));
    }
    g
}

// ---- more mesh -------------------------------------------------------------------

/// Set Material Index: the selected faces' `material_index`, which
/// `to_buffer_geometry` turns into render groups — one per index, for a
/// mesh with several materials.
pub fn set_material_index(geometry: &Geometry, selection: &Field, index: &Field) -> Geometry {
    let mut g = geometry.clone();
    if let Some(m) = &mut g.mesh {
        let ctx = MeshContext {
            mesh: m,
            domain: Domain::Face,
        };
        let sel = bools(selection, &ctx);
        let new: Vec<i32> = index
            .evaluate(&ctx)
            .iter()
            .map(|v| v.as_int().max(0))
            .collect();
        let mut col = match m.face_attributes.get("material_index") {
            Some(Column::Int(v)) => v.clone(),
            _ => vec![0; m.faces_len()].into(),
        };
        for f in 0..col.len() {
            if sel[f] {
                col[f] = new[f];
            }
        }
        m.face_attributes
            .insert("material_index".into(), Column::Int(col));
    }
    g
}

/// Dual Mesh: a point at each face's centre, a face around each point
/// joining the centres of the faces about it. Points on a boundary or
/// where the surface is not a simple fan are left out.
pub fn dual_mesh(geometry: &Geometry) -> Geometry {
    let Some(m) = &geometry.mesh else {
        return Geometry::default();
    };
    let centres = m.face_centers();
    let point_n = m.point_normals();
    // The face that has each directed edge.
    let mut edge_face: std::collections::HashMap<(u32, u32), usize> = Default::default();
    for f in 0..m.faces_len() {
        let face = m.face(f);
        for i in 0..face.len() {
            edge_face.insert((face[i], face[(i + 1) % face.len()]), f);
        }
    }
    let mut first_face = vec![usize::MAX; m.positions.len()];
    for f in 0..m.faces_len() {
        for &v in m.face(f) {
            if first_face[v as usize] == usize::MAX {
                first_face[v as usize] = f;
            }
        }
    }
    let mut faces = Vec::new();
    let mut from_point = Vec::new();
    'points: for v in 0..m.positions.len() as u32 {
        let f0 = first_face[v as usize];
        if f0 == usize::MAX {
            continue;
        }
        let mut ring = vec![f0 as u32];
        let mut f = f0;
        loop {
            // The edge into `v` in `f` is (prev → v); the face across it
            // has (v → prev).
            let face = m.face(f);
            let at = face.iter().position(|&x| x == v).unwrap();
            let prev = face[(at + face.len() - 1) % face.len()];
            match edge_face.get(&(v, prev)) {
                Some(&g) if g == f0 => break,
                Some(&g) => {
                    if ring.len() > m.faces_len() {
                        continue 'points;
                    }
                    ring.push(g as u32);
                    f = g;
                }
                None => continue 'points,
            }
        }
        if ring.len() >= 3 {
            // Wound to face the way the surface did at the point.
            let mut n = Vector3::ZERO;
            for k in 0..ring.len() {
                let (p, q) = (
                    centres[ring[k] as usize],
                    centres[ring[(k + 1) % ring.len()] as usize],
                );
                n = n + p.cross(q);
            }
            if n.dot(point_n[v as usize]) < 0.0 {
                ring.reverse();
            }
            faces.push(ring);
            from_point.push(v as usize);
        }
    }
    let mut out = Mesh::new(centres, &faces);
    out.face_attributes = m
        .point_attributes
        .iter()
        .map(|(k, c)| (k.clone(), c.gather(&from_point)))
        .collect();
    Geometry::from_mesh(out)
}

/// Extrude Mesh in point mode: each selected point gets a new point moved
/// by `offset` (its normal when `None`) × `offset_scale`, joined by an
/// edge. The new points are marked `top`.
pub fn extrude_points(
    geometry: &Geometry,
    selection: &Field,
    offset: Option<&Field>,
    offset_scale: f32,
) -> Geometry {
    let mut g = geometry.clone();
    let Some(m) = &mut g.mesh else {
        return g;
    };
    let ctx = MeshContext {
        mesh: m,
        domain: Domain::Point,
    };
    let sel = bools(selection, &ctx);
    let off = match offset {
        Some(f) => vectors(f, &ctx),
        None => m.point_normals(),
    };
    let n = m.positions.len();
    let mut src = (0..n).collect::<Vec<_>>();
    let mut top = vec![false; n];
    for v in 0..n {
        if sel[v] {
            let new = m.positions.len() as u32;
            let p = m.positions[v] + off[v] * offset_scale;
            m.positions.push(p);
            m.loose_edges.push([v as u32, new]);
            src.push(v);
            top.push(true);
        }
    }
    m.point_attributes = m
        .point_attributes
        .iter()
        .map(|(k, c)| (k.clone(), c.gather(&src)))
        .collect();
    m.point_attributes
        .insert("top".into(), Column::Bool(top.into()));
    g
}

/// Extrude Mesh in edge mode: each selected edge swept by its points'
/// offsets into a quad (points shared between selected edges move once).
/// The new edges' points are marked `top`, the new faces `side`.
pub fn extrude_edges(
    geometry: &Geometry,
    selection: &Field,
    offset: Option<&Field>,
    offset_scale: f32,
) -> Geometry {
    let mut g = geometry.clone();
    let Some(m) = &mut g.mesh else {
        return g;
    };
    let edges = m.edges();
    let sel = bools(
        selection,
        &MeshContext {
            mesh: m,
            domain: Domain::Edge,
        },
    );
    let ctx = MeshContext {
        mesh: m,
        domain: Domain::Point,
    };
    let off = match offset {
        Some(f) => vectors(f, &ctx),
        None => m.point_normals(),
    };
    let n = m.positions.len();
    let old_faces = m.faces_len();
    let mut copy = vec![u32::MAX; n];
    let mut src: Vec<usize> = (0..n).collect();
    let mut new_faces = Vec::new();
    for (e, &[a, b]) in edges.iter().enumerate() {
        if !sel[e] {
            continue;
        }
        for v in [a, b] {
            if copy[v as usize] == u32::MAX {
                copy[v as usize] = m.positions.len() as u32;
                let p = m.positions[v as usize] + off[v as usize] * offset_scale;
                m.positions.push(p);
                src.push(v as usize);
            }
        }
        new_faces.push(vec![a, b, copy[b as usize], copy[a as usize]]);
    }
    let mut top = vec![false; n];
    top.resize(m.positions.len(), true);
    m.point_attributes = m
        .point_attributes
        .iter()
        .map(|(k, c)| (k.clone(), c.gather(&src)))
        .collect();
    m.point_attributes
        .insert("top".into(), Column::Bool(top.into()));
    // The loose edges that were extruded become faces' edges.
    m.loose_edges.retain(|e| {
        let k = [e[0].min(e[1]), e[0].max(e[1])];
        !edges.iter().zip(&sel).any(|(x, s)| *s && *x == k)
    });
    let mut face_src: Vec<usize> = (0..old_faces).collect();
    for f in new_faces {
        m.corner_verts.extend(f);
        m.face_offsets.push(m.corner_verts.len() as u32);
        face_src.push(usize::MAX);
    }
    // Face and corner attributes are padded for the new faces.
    let added = m.faces_len() - old_faces;
    for col in m.face_attributes.values_mut() {
        *col = col.append_default(added);
    }
    let corners_added = added * 4;
    for col in m.corner_attributes.values_mut() {
        *col = col.append_default(corners_added);
    }
    let mut side = vec![false; old_faces];
    side.resize(m.faces_len(), true);
    m.face_attributes
        .insert("side".into(), Column::Bool(side.into()));
    g
}

// ---- text and instances ---------------------------------------------------------

/// String to Curves: `text` in a typeface `font` (three.js's typeface
/// JSON), `size` high, as closed poly curves in the XY plane — outlines and
/// their holes — standing up and facing +Z, lines going down. Each
/// glyph's curve segments are cut into `resolution` pieces.
pub fn string_to_curves(
    font: &crate::loaders::typeface::Font,
    text: &str,
    size: f32,
    resolution: u32,
) -> Geometry {
    let mut out = Curves {
        curve_offsets: vec![0].into(),
        ..Default::default()
    };
    for shape in font.generate_shapes(text, size as f64) {
        let pts = shape.extract_points(resolution.max(1) as usize);
        for ring in std::iter::once(&pts.shape).chain(pts.holes.iter()) {
            let mut ring: Vec<Vector3> = ring
                .iter()
                .map(|p| Vector3::new(p.x as f32, p.y as f32, 0.0))
                .collect();
            if ring.len() > 1 && ring[0].distance_to(*ring.last().unwrap()) < 1e-6 {
                ring.pop();
            }
            if ring.len() >= 3 {
                out.positions.extend(ring);
                out.curve_offsets.push(out.positions.len() as u32);
                out.cyclic.push(true);
            }
        }
    }
    Geometry::from_curves(out)
}

/// Geometry to Instance: each geometry one instance of itself, in place.
pub fn geometry_to_instance(geometries: &[Geometry]) -> Geometry {
    let n = geometries.len();
    Geometry::from_instances(Instances {
        references: geometries.iter().map(|g| Arc::new(g.clone())).collect(),
        reference_index: (0..n as u32).collect(),
        transforms: vec![Matrix4::identity(); n].into(),
        attributes: Default::default(),
    })
}

/// Instance on Points with Pick Instance: `instance` is itself instances,
/// and each point takes the one at `instance_index` (wrapped), its own
/// transform kept beneath the point's.
pub fn instance_on_points_pick(
    points: &Geometry,
    selection: &Field,
    instance: &Geometry,
    instance_index: &Field,
    rotation: &Field,
    scale: &Field,
) -> Geometry {
    let Some(pool) = &instance.instances else {
        return instance_on_points(points, selection, instance, rotation, scale);
    };
    if pool.is_empty() {
        return Geometry::default();
    }
    let Some((pos, cloud)) = source_points(points) else {
        return Geometry::default();
    };
    let ctx = PointContext(&cloud);
    let sel = bools(selection, &ctx);
    let rot: Vec<Quaternion> = rotation
        .evaluate(&ctx)
        .iter()
        .map(Value::as_rotation)
        .collect();
    let scl = vectors(scale, &ctx);
    let pick: Vec<usize> = instance_index
        .evaluate(&ctx)
        .iter()
        .map(|v| v.as_int().rem_euclid(pool.len() as i32) as usize)
        .collect();
    let kept: Vec<usize> = (0..pos.len()).filter(|&i| sel[i]).collect();
    let mut out = Instances {
        references: pool.references.clone(),
        reference_index: kept
            .iter()
            .map(|&i| pool.reference_index[pick[i]])
            .collect(),
        transforms: kept
            .iter()
            .map(|&i| Matrix4::compose(pos[i], rot[i], scl[i]).multiply(&pool.transforms[pick[i]]))
            .collect(),
        attributes: cloud
            .attributes
            .iter()
            .map(|(k, c)| (k.clone(), c.gather(&kept)))
            .collect(),
    };
    if let Some(existing) = &points.instances {
        out.append(existing);
    }
    Geometry::from_instances(out)
}

/// Where String to Curves puts each character's pivot point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PivotPoint {
    Midpoint,
    TopLeft,
    TopCenter,
    TopRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
}

impl PivotPoint {
    pub fn from_name(s: &str) -> Option<Self> {
        Some(match s {
            "Midpoint" => PivotPoint::Midpoint,
            "Top Left" => PivotPoint::TopLeft,
            "Top Center" => PivotPoint::TopCenter,
            "Top Right" => PivotPoint::TopRight,
            "Bottom Left" => PivotPoint::BottomLeft,
            "Bottom Center" => PivotPoint::BottomCenter,
            "Bottom Right" => PivotPoint::BottomRight,
            _ => return None,
        })
    }
}

/// How String to Curves lays text out.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextLayout {
    /// Character height.
    pub size: f32,
    /// Advance multiplier between characters (1: the font's).
    pub character_spacing: f32,
    /// Advance multiplier for spaces.
    pub word_spacing: f32,
    /// Line height multiplier.
    pub line_spacing: f32,
    /// −1 left, 0 centred, 1 right: where each line sits on x = 0.
    pub align: f32,
    pub pivot: PivotPoint,
    /// Pieces each glyph curve segment is cut into.
    pub resolution: u32,
}

impl Default for TextLayout {
    fn default() -> Self {
        Self {
            size: 1.0,
            character_spacing: 1.0,
            word_spacing: 1.0,
            line_spacing: 1.0,
            align: -1.0,
            pivot: PivotPoint::BottomLeft,
            resolution: 8,
        }
    }
}

/// String to Curves as Blender's: one instance per character, each
/// referencing its glyph's curves (one reference per distinct glyph), placed
/// along lines — with the instance attributes `line` (the line's index) and
/// `pivot_point` (where the layout's pivot is on that character, in the
/// text's frame). Text stands in the XY plane facing +Z, lines going down.
pub fn string_to_curve_instances(
    font: &crate::loaders::typeface::Font,
    text: &str,
    layout: &TextLayout,
) -> Geometry {
    let scale = layout.size as f64 / font.resolution;
    let line_height = ((font.bounding_box_y_max - font.bounding_box_y_min
        + font.underline_thickness)
        * scale) as f32
        * layout.line_spacing;
    // One reference per glyph drawn: characters without one share `?`.
    let mut glyph_of: std::collections::HashMap<String, u32> = Default::default();
    let mut references: Vec<Arc<Geometry>> = Vec::new();
    // Per character: its glyph reference, pen position, line, advance.
    let mut placed: Vec<(u32, f32, usize, f32, char)> = Vec::new();
    let mut line_width: Vec<f32> = vec![0.0];
    let (mut x, mut line) = (0.0f32, 0usize);
    let mut buf = [0u8; 4];
    for ch in text.chars() {
        if ch == '\n' {
            line += 1;
            line_width.push(0.0);
            x = 0.0;
            continue;
        }
        let key: &str = ch.encode_utf8(&mut buf);
        let (key, glyph) = match font.glyphs.get(key) {
            Some(g) => (key.to_string(), g),
            None => match font.glyphs.get("?") {
                Some(g) => ("?".to_string(), g),
                None => continue,
            },
        };
        let advance = (glyph.ha * scale) as f32
            * if ch == ' ' {
                layout.word_spacing
            } else {
                layout.character_spacing
            };
        if ch != ' ' {
            let r = *glyph_of.entry(key.clone()).or_insert_with(|| {
                references.push(Arc::new(string_to_curves(
                    font,
                    &key,
                    layout.size,
                    layout.resolution,
                )));
                (references.len() - 1) as u32
            });
            placed.push((r, x, line, advance, ch));
        }
        x += advance;
        line_width[line] = x;
    }
    let n = placed.len();
    let mut transforms = Vec::with_capacity(n);
    let mut lines = Vec::with_capacity(n);
    let mut pivots = Vec::with_capacity(n);
    for &(r, x, line, advance, _) in &placed {
        let shift = -line_width[line] * (layout.align + 1.0) * 0.5;
        let at = Vector3::new(x + shift, -(line as f32) * line_height, 0.0);
        transforms.push(Matrix4::compose(at, Quaternion::IDENTITY, Vector3::ONE));
        lines.push(line as i32);
        // The glyph's box (or its advance, for an empty one).
        let pts = &references[r as usize]
            .curves
            .as_ref()
            .map(|c| c.positions.clone())
            .unwrap_or_default();
        let (lo, hi) = if pts.is_empty() {
            (Vector3::ZERO, Vector3::new(advance, layout.size, 0.0))
        } else {
            (
                pts.iter().fold(pts[0], |a, p| a.min(*p)),
                pts.iter().fold(pts[0], |a, p| a.max(*p)),
            )
        };
        let mid = (lo + hi) * 0.5;
        let local = match layout.pivot {
            PivotPoint::Midpoint => mid,
            PivotPoint::TopLeft => Vector3::new(lo.x, hi.y, 0.0),
            PivotPoint::TopCenter => Vector3::new(mid.x, hi.y, 0.0),
            PivotPoint::TopRight => Vector3::new(hi.x, hi.y, 0.0),
            PivotPoint::BottomLeft => Vector3::new(lo.x, lo.y, 0.0),
            PivotPoint::BottomCenter => Vector3::new(mid.x, lo.y, 0.0),
            PivotPoint::BottomRight => Vector3::new(hi.x, lo.y, 0.0),
        };
        pivots.push(at + local);
    }
    let mut attributes = Attributes::new();
    attributes.insert("line".into(), Column::Int(lines.into()));
    attributes.insert("pivot_point".into(), Column::Vector(pivots.into()));
    Geometry::from_instances(Instances {
        references,
        reference_index: placed.iter().map(|p| p.0).collect(),
        transforms: transforms.into(),
        attributes,
    })
}

/// A node applied where Blender applies it: to the geometry's own
/// components and, in place, to every instance's referenced geometry —
/// so text from String to Curves can be filled, swept or extruded without
/// realising it first.
pub fn on_instances(geometry: &Geometry, f: &dyn Fn(&Geometry) -> Geometry) -> Geometry {
    let Some(inst) = &geometry.instances else {
        return f(geometry);
    };
    let own = Geometry {
        instances: None,
        ..geometry.clone()
    };
    let mut out = if own.is_empty() {
        Geometry::default()
    } else {
        f(&own)
    };
    let references = inst
        .references
        .iter()
        .map(|r| Arc::new(on_instances(r, f)))
        .collect();
    let mut done = inst.clone();
    done.references = references;
    out.instances = Some(match out.instances.take() {
        Some(mut o) => {
            o.append(&done);
            o
        }
        None => done,
    });
    out
}

// ---- components --------------------------------------------------------------------

/// Separate Components: the mesh, curves, point cloud, instances and
/// volume as five geometries.
pub fn separate_components(geometry: &Geometry) -> [Geometry; 5] {
    [
        Geometry {
            mesh: geometry.mesh.clone(),
            ..Default::default()
        },
        Geometry {
            curves: geometry.curves.clone(),
            ..Default::default()
        },
        Geometry {
            points: geometry.points.clone(),
            ..Default::default()
        },
        Geometry {
            instances: geometry.instances.clone(),
            ..Default::default()
        },
        Geometry {
            volume: geometry.volume.clone(),
            ..Default::default()
        },
    ]
}

/// Split to Instances: the selected elements of `domain` grouped by
/// `group_id`, each group an instance of its own geometry (in place), with
/// the instance attribute `group_id`.
pub fn split_to_instances(
    geometry: &Geometry,
    domain: Domain,
    selection: &Field,
    group_id: &Field,
) -> Geometry {
    let ids: Vec<i32> = match super::sample::context_for(geometry, domain) {
        Some(ctx) => {
            let sel = bools(selection, ctx.as_ref());
            group_id
                .evaluate(ctx.as_ref())
                .iter()
                .zip(&sel)
                .filter(|(_, s)| **s)
                .map(|(v, _)| v.as_int())
                .collect()
        }
        None => return Geometry::default(),
    };
    let mut groups: Vec<i32> = ids;
    groups.sort();
    groups.dedup();
    let mut references = Vec::new();
    for &k in &groups {
        let not_k = Field::binary(
            super::field::Binary::Or,
            Field::unary(super::field::Unary::Not, selection.clone()),
            Field::compare(
                super::field::Compare::NotEqual,
                group_id.clone(),
                Field::from(k),
            ),
        );
        references.push(Arc::new(delete_geometry(geometry, domain, &not_k)));
    }
    let n = references.len();
    let mut attributes = Attributes::new();
    attributes.insert("group_id".into(), Column::Int(groups.into()));
    Geometry::from_instances(Instances {
        references,
        reference_index: (0..n as u32).collect(),
        transforms: vec![Matrix4::identity(); n].into(),
        attributes,
    })
}

/// Instances to Points: a point at each selected instance's position,
/// `radius` big, carrying the instances' attributes.
pub fn instances_to_points(geometry: &Geometry, selection: &Field, radius: &Field) -> Geometry {
    let Some(inst) = &geometry.instances else {
        return Geometry::default();
    };
    let ctx = InstanceContext(inst);
    let sel = bools(selection, &ctx);
    let r = floats(radius, &ctx);
    let kept: Vec<usize> = (0..inst.len()).filter(|&i| sel[i]).collect();
    let pos = ctx.position();
    let mut attributes: Attributes = inst
        .attributes
        .iter()
        .map(|(k, c)| (k.clone(), c.gather(&kept)))
        .collect();
    attributes.insert(
        "radius".into(),
        Column::Float(kept.iter().map(|&i| r[i]).collect()),
    );
    Geometry::from_points(PointCloud {
        positions: kept.iter().map(|&i| pos[i]).collect(),
        attributes,
    })
}

/// Points to Curves: the points joined into curves, one per `curve_group_id`
/// (ascending), each ordered by `weight` (then index).
pub fn points_to_curves(geometry: &Geometry, curve_group_id: &Field, weight: &Field) -> Geometry {
    let Some((pos, cloud)) = source_points(geometry) else {
        return Geometry::default();
    };
    let ctx = PointContext(&cloud);
    let ids: Vec<i32> = curve_group_id
        .evaluate(&ctx)
        .iter()
        .map(|v| v.as_int())
        .collect();
    let w = floats(weight, &ctx);
    let mut order: Vec<usize> = (0..pos.len()).collect();
    order.sort_by(|&a, &b| {
        ids[a]
            .cmp(&ids[b])
            .then(w[a].partial_cmp(&w[b]).unwrap_or(std::cmp::Ordering::Equal))
            .then(a.cmp(&b))
    });
    let mut out = Curves {
        curve_offsets: vec![0].into(),
        ..Default::default()
    };
    for (k, &i) in order.iter().enumerate() {
        if k > 0 && ids[i] != ids[order[k - 1]] {
            out.curve_offsets.push(out.positions.len() as u32);
            out.cyclic.push(false);
        }
        out.positions.push(pos[i]);
    }
    if !order.is_empty() {
        out.curve_offsets.push(out.positions.len() as u32);
        out.cyclic.push(false);
    }
    out.point_attributes = cloud
        .attributes
        .iter()
        .map(|(k, c)| (k.clone(), c.gather(&order)))
        .collect();
    Geometry::from_curves(out)
}

pub use super::deform::{
    bend, bulge, collision, displace, explode, jiggle, lattice, shear, smooth, spherify,
    spline_wrap, taper, twist, wave, wind,
};
pub use super::edit::{bridge, edge_slide, knife, loop_cut};
pub use super::modeling::{clip, mirror, solidify, voronoi_fracture, voxel_remesh, wireframe};
pub use super::mograph::{
    clone_onto, cloner, delay_effector, inheritance_effector, plain_effector, push_apart,
    random_effector, signal_effector, sound_effector, spectrum, spectrum_points, step_effector,
    target_effector, time_effector, tracer,
};

/// Remove Named Attribute: the attribute gone from every domain and
/// component.
pub fn remove_named_attribute(geometry: &Geometry, name: &str) -> Geometry {
    let mut g = geometry.clone();
    if let Some(m) = &mut g.mesh {
        m.point_attributes.remove(name);
        m.face_attributes.remove(name);
        m.corner_attributes.remove(name);
    }
    if let Some(p) = &mut g.points {
        p.attributes.remove(name);
    }
    if let Some(c) = &mut g.curves {
        c.point_attributes.remove(name);
        c.curve_attributes.remove(name);
    }
    if let Some(i) = &mut g.instances {
        i.attributes.remove(name);
    }
    g
}
