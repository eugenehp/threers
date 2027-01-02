//! Catmull–Clark subdivision of a polygon cage, and
//! [`BufferGeometry::subdivide`] on top of it.
//!
//! One round turns every n-gon into n quads:
//!
//! - a **face point** at the average of each face's vertices;
//! - an **edge point** at the average of the edge's two ends and the two face
//!   points either side, or the edge's midpoint where the edge is sharp;
//! - each original vertex moved toward its neighbours by
//!   `(F + 2R + (n-3)P) / n`, where `F` averages the touching face points and
//!   `R` averages the touching edge midpoints; or along its crease by
//!   `(E₀ + 6P + E₁) / 8`; or not at all, at a corner.
//!
//! **Sharpness** follows OpenSubdiv, which is what USD, Blender and most quad
//! modellers mean by a subdivision surface. Each edge and vertex has a
//! sharpness: 0 is smooth, [`SHARPNESS_INFINITE`] (10) or more is sharp at
//! every level, and anything between is *semi-sharp*: sharp for that many
//! levels, then smooth, so a crease of 2 makes a tight fillet and 0.5 a soft
//! one. Each level takes 1 off every child edge's sharpness (OpenSubdiv's
//! *uniform* creasing). A vertex's rule comes from its sharp edges — none or
//! one (a dart) is smooth, two a crease, more a corner — and where that rule
//! changes from one level to the next the two are blended by the fractional
//! sharpness that ran out, which is what makes a sharpness of 0.3 differ from
//! 0.6.
//!
//! **Boundaries** and edges with more than two faces are infinitely sharp, so
//! an open border follows its own cubic B-spline rather than shrinking into
//! the surface. [`SubdivisionOptions::sharp_boundary`] says what happens at a
//! border's corners: a vertex on just one face is held (USD's default
//! `edgeAndCorner`, Blender's *Keep Corners*) or rounded along the border
//! (`edgeOnly`, Blender's *All*).
//!
//! The rules are one kernel ([`refine_points`]), shared with the geometry
//! nodes' Subdivision Surface, and checked against Blender's OpenSubdiv in
//! `tests/subdivision_fixtures`.
//!
//! The same code refines USD subdivision surfaces (`crate::loaders::usd`); it
//! lives here so it needs no feature. three.js shipped this job as the
//! `SubdivisionModifier` addon (Loop subdivision, triangles only) and its
//! successor `LoopSubdivision`; this is Catmull–Clark, which works on
//! triangles too (each becomes three quads).

use crate::core::{BufferAttribute, BufferGeometry};
use crate::math::Vector3;
use std::collections::HashMap;

/// Sharpness at which an edge or vertex is sharp at every level, as in
/// OpenSubdiv and USD: anything this high or higher never decays.
pub const SHARPNESS_INFINITE: f32 = 10.0;

/// A polygon mesh — the control cage — before triangulation: positions,
/// corners per face, and the faces' corner indices back to back.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Cage {
    pub positions: Vec<[f32; 3]>,
    /// How many vertices each face has.
    pub counts: Vec<u32>,
    pub indices: Vec<u32>,
}

impl Cage {
    /// A mesh to draw: each face with its polygon kept, and smooth normals.
    pub fn to_geometry(&self) -> BufferGeometry {
        let mut index = Vec::with_capacity(self.indices.len() * 3 / 2);
        let mut polygons = Vec::with_capacity(self.counts.len());
        let mut at = 0;
        for &n in &self.counts {
            let face = &self.indices[at..at + n as usize];
            at += n as usize;
            for k in 2..face.len() {
                index.extend([face[0], face[k - 1], face[k]]);
            }
            polygons.push(n.saturating_sub(2));
        }
        let mut g = BufferGeometry::new();
        let p = self.positions.iter().flatten().copied().collect();
        g.set_attribute("position", BufferAttribute::new(p, 3));
        g.set_index(index);
        g.set_polygons(polygons);
        crate::utils::compute_vertex_normals(&mut g);
        g
    }
}

/// Creases, corners and boundary rule for a refinement.
#[derive(Debug, Clone, Default)]
pub struct SubdivisionOptions {
    /// Vertices held in place entirely (infinitely sharp corners).
    pub corners: Vec<u32>,
    /// Edges held to a crease at every level, as vertex pairs.
    pub creases: Vec<(u32, u32)>,
    /// Whether a boundary vertex on just one face — the corner of an open
    /// sheet — is held. Boundary *edges* always keep to their own B-spline
    /// curve; this decides only their corners. USD's default
    /// (`edgeAndCorner`) holds them; `edgeOnly` rounds them.
    pub sharp_boundary: bool,
    /// Semi-sharp creases: an edge, as a vertex pair, and its sharpness
    /// (levels it stays sharp; [`SHARPNESS_INFINITE`] or more is always).
    /// An edge listed here and in [`creases`](Self::creases) takes the
    /// larger.
    pub edge_sharpness: Vec<(u32, u32, f32)>,
    /// Semi-sharp corners: a vertex and its sharpness, as for edges.
    pub vertex_sharpness: Vec<(u32, f32)>,
}

/// Refine a cage `level` times with Catmull–Clark.
pub fn catmull_clark(cage: Cage, level: usize, options: &SubdivisionOptions) -> Cage {
    refine(cage, level, options, &mut |_| {})
}

/// An edge, keyed so that `(a, b)` and `(b, a)` are the same edge.
fn key(a: u32, b: u32) -> (u32, u32) {
    if a < b {
        (a, b)
    } else {
        (b, a)
    }
}

/// Sharpness as the kernel holds it: NaN and negatives are smooth,
/// [`SHARPNESS_INFINITE`] and up are `INFINITY`, so that decay leaves them be.
pub(crate) fn sharpness(s: f32) -> f32 {
    if s >= SHARPNESS_INFINITE {
        f32::INFINITY
    } else if s > 0.0 {
        s
    } else {
        0.0
    }
}

/// A child's sharpness: one level less (OpenSubdiv's uniform creasing).
pub(crate) fn decay(s: f32) -> f32 {
    (s - 1.0).max(0.0)
}

// ---------------------------------------------------------------------------
// The rules
// ---------------------------------------------------------------------------

/// One level's topology, as both callers describe it: faces as offsets into
/// a corner list, the edges, and which faces touch each edge.
pub(crate) struct Level<'a> {
    pub positions: &'a [Vector3],
    /// `faces + 1` offsets into `corners`.
    pub offsets: &'a [u32],
    pub corners: &'a [u32],
    pub edges: &'a [[u32; 2]],
    pub edge_faces: &'a [Vec<usize>],
    /// Per edge, or empty for all smooth. Boundaries need not be listed.
    pub edge_sharpness: &'a [f32],
    /// Per vertex, or empty for all smooth.
    pub vertex_sharpness: &'a [f32],
    /// Hold a boundary vertex on a single face.
    pub keep_corners: bool,
}

/// The new points of one level: the original vertices moved, one point per
/// edge (in `edges` order), one per face.
pub(crate) struct Refined {
    pub vertices: Vec<Vector3>,
    pub edges: Vec<Vector3>,
    pub faces: Vec<Vector3>,
}

#[derive(Clone, Copy, PartialEq)]
enum Rule {
    Smooth,
    /// Along the two sharp edges with these far ends.
    Crease(u32, u32),
    Corner,
}

/// Catmull–Clark with OpenSubdiv's sharpness rules, for one level.
pub(crate) fn refine_points(l: &Level) -> Refined {
    let p = l.positions;
    let faces = l.offsets.len().saturating_sub(1);
    let face = |f: usize| &l.corners[l.offsets[f] as usize..l.offsets[f + 1] as usize];
    let face_points: Vec<Vector3> = (0..faces)
        .map(|f| {
            let c = face(f);
            let sum = c.iter().fold(Vector3::ZERO, |a, &v| a + p[v as usize]);
            sum * (1.0 / c.len().max(1) as f32)
        })
        .collect();
    // An edge on other than two faces is a boundary or a fin: sharp always.
    let edge_sharp = |e: usize| {
        if l.edge_faces[e].len() != 2 {
            f32::INFINITY
        } else {
            l.edge_sharpness.get(e).copied().unwrap_or(0.0)
        }
    };

    let edge_points: Vec<Vector3> = l
        .edges
        .iter()
        .enumerate()
        .map(|(e, &[a, b])| {
            let (pa, pb) = (p[a as usize], p[b as usize]);
            let mid = (pa + pb) * 0.5;
            let s = edge_sharp(e);
            if s >= 1.0 {
                return mid;
            }
            let [fa, fb] = [l.edge_faces[e][0], l.edge_faces[e][1]];
            let smooth = (pa + pb + face_points[fa] + face_points[fb]) * 0.25;
            if s <= 0.0 {
                smooth
            } else {
                smooth * (1.0 - s) + mid * s
            }
        })
        .collect();

    let mut vert_edges = vec![Vec::new(); p.len()];
    for (e, &[a, b]) in l.edges.iter().enumerate() {
        vert_edges[a as usize].push(e);
        vert_edges[b as usize].push(e);
    }
    let mut vert_faces = vec![Vec::new(); p.len()];
    for f in 0..faces {
        for &v in face(f) {
            vert_faces[v as usize].push(f);
        }
    }

    let vertices = (0..p.len())
        .map(|v| {
            let pv = p[v];
            let (ve, vf) = (&vert_edges[v], &vert_faces[v]);
            if vf.is_empty() {
                return pv;
            }
            let far = |e: usize| {
                let [a, b] = l.edges[e];
                if a as usize == v {
                    b
                } else {
                    a
                }
            };
            let boundary = ve.iter().filter(|&&e| l.edge_faces[e].len() < 2).count();
            let mut vs = l.vertex_sharpness.get(v).copied().unwrap_or(0.0);
            if l.keep_corners && vf.len() == 1 && boundary == 2 {
                vs = f32::INFINITY;
            }
            let rule = |vs: f32, sharp: &dyn Fn(usize) -> f32| {
                let mut ends = ve.iter().filter(|&&e| sharp(e) > 0.0).map(|&e| far(e));
                let count = ve.iter().filter(|&&e| sharp(e) > 0.0).count();
                if vs > 0.0 || count > 2 {
                    Rule::Corner
                } else if count == 2 {
                    Rule::Crease(ends.next().unwrap(), ends.next().unwrap())
                } else {
                    Rule::Smooth
                }
            };
            let apply = |r: Rule| match r {
                Rule::Corner => pv,
                Rule::Crease(a, b) => (p[a as usize] + pv * 6.0 + p[b as usize]) * 0.125,
                Rule::Smooth => {
                    let n = vf.len() as f32;
                    if n < 3.0 {
                        return pv;
                    }
                    let f = vf.iter().fold(Vector3::ZERO, |a, &f| a + face_points[f]) * (1.0 / n);
                    let r = ve.iter().fold(Vector3::ZERO, |a, &e| {
                        a + (p[l.edges[e][0] as usize] + p[l.edges[e][1] as usize]) * 0.5
                    }) * (1.0 / ve.len() as f32);
                    (f + r * 2.0 + pv * (n - 3.0)) * (1.0 / n)
                }
            };
            let parent = rule(vs, &|e| edge_sharp(e));
            let child = rule(decay(vs), &|e| decay(edge_sharp(e)));
            if parent == child {
                return apply(parent);
            }
            // The rule changes this level: blend by the sharpness that runs
            // out, averaged over what runs out (OpenSubdiv's fractional
            // weight).
            let (mut sum, mut count) = (0.0, 0);
            if vs > 0.0 && decay(vs) <= 0.0 {
                sum += vs;
                count += 1;
            }
            for &e in ve {
                let s = edge_sharp(e);
                if s > 0.0 && decay(s) <= 0.0 {
                    sum += s;
                    count += 1;
                }
            }
            let w = if count == 0 {
                0.0
            } else {
                (sum / count as f32).min(1.0)
            };
            apply(parent) * w + apply(child) * (1.0 - w)
        })
        .collect();

    Refined {
        vertices,
        edges: edge_points,
        faces: face_points,
    }
}

// ---------------------------------------------------------------------------
// The cage
// ---------------------------------------------------------------------------

/// Where a refined face came from: the parent face and which of its corners
/// the child sits on. The child's corners are that corner, the edge point
/// after it, the face point and the edge point before it.
#[derive(Clone, Copy)]
pub(crate) struct Origin {
    pub(crate) face: usize,
    pub(crate) corner: usize,
}

/// Refine `level` times, telling `level_done` where each level's faces came
/// from (for face-varying data).
fn refine(
    cage: Cage,
    level: usize,
    options: &SubdivisionOptions,
    level_done: &mut dyn FnMut(&[(Vec<u32>, Origin)]),
) -> Cage {
    let (mut edge_sharp, mut vert_sharp) = sharpnesses(cage.positions.len(), options);
    let mut cage = cage;
    for _ in 0..level {
        let Some((next, origins, e, v)) = once(&cage, &edge_sharp, &vert_sharp, options) else {
            break;
        };
        level_done(&origins);
        cage = next;
        edge_sharp = e;
        vert_sharp = v;
    }
    cage
}

/// The sharpness of each edge that has some, its lower vertex first, and of
/// each vertex.
pub(crate) fn sharpnesses(
    vertices: usize,
    options: &SubdivisionOptions,
) -> (HashMap<(u32, u32), f32>, Vec<f32>) {
    let mut edge_sharp: HashMap<(u32, u32), f32> = HashMap::new();
    for &(a, b) in &options.creases {
        edge_sharp.insert(key(a, b), f32::INFINITY);
    }
    for &(a, b, s) in &options.edge_sharpness {
        let s = sharpness(s);
        let slot = edge_sharp.entry(key(a, b)).or_insert(0.0);
        *slot = slot.max(s);
    }
    let mut vert_sharp = vec![0.0f32; vertices];
    let mut set = |v: u32, s: f32| {
        if let Some(slot) = vert_sharp.get_mut(v as usize) {
            *slot = slot.max(s);
        }
    };
    for &v in &options.corners {
        set(v, f32::INFINITY);
    }
    for &(v, s) in &options.vertex_sharpness {
        set(v, sharpness(s));
    }
    (edge_sharp, vert_sharp)
}

/// One level: the cage, where each face is from, and what sharpness is left.
#[allow(clippy::type_complexity)]
pub(crate) fn once(
    cage: &Cage,
    edge_sharp: &HashMap<(u32, u32), f32>,
    vert_sharp: &[f32],
    options: &SubdivisionOptions,
) -> Option<(
    Cage,
    Vec<(Vec<u32>, Origin)>,
    HashMap<(u32, u32), f32>,
    Vec<f32>,
)> {
    let np = cage.positions.len();
    if np == 0 || cage.counts.is_empty() {
        return None;
    }
    // The faces that are whole and in range; anything else is dropped.
    let mut offsets = vec![0u32];
    let mut corners = Vec::with_capacity(cage.indices.len());
    let mut kept = Vec::with_capacity(cage.counts.len());
    let mut at = 0usize;
    for (f, &count) in cage.counts.iter().enumerate() {
        let count = count as usize;
        if at + count > cage.indices.len() {
            break;
        }
        let face = &cage.indices[at..at + count];
        at += count;
        if count < 3 || face.iter().any(|&v| v as usize >= np) {
            continue;
        }
        corners.extend_from_slice(face);
        offsets.push(corners.len() as u32);
        kept.push(f);
    }
    let faces = offsets.len() - 1;

    // Edges in the order first met, so the new vertices come out in the same
    // order every run rather than in a hash map's.
    let mut edge_index: HashMap<(u32, u32), usize> = HashMap::new();
    let mut edges: Vec<[u32; 2]> = Vec::new();
    let mut edge_faces: Vec<Vec<usize>> = Vec::new();
    for f in 0..faces {
        let face = &corners[offsets[f] as usize..offsets[f + 1] as usize];
        for i in 0..face.len() {
            let k = key(face[i], face[(i + 1) % face.len()]);
            let e = *edge_index.entry(k).or_insert_with(|| {
                edges.push([k.0, k.1]);
                edge_faces.push(Vec::new());
                edges.len() - 1
            });
            edge_faces[e].push(f);
        }
    }
    let edge_sharpness: Vec<f32> = edges
        .iter()
        .map(|&[a, b]| edge_sharp.get(&(a, b)).copied().unwrap_or(0.0))
        .collect();

    let positions: Vec<Vector3> = cage
        .positions
        .iter()
        .map(|p| Vector3::new(p[0], p[1], p[2]))
        .collect();
    let refined = refine_points(&Level {
        positions: &positions,
        offsets: &offsets,
        corners: &corners,
        edges: &edges,
        edge_faces: &edge_faces,
        edge_sharpness: &edge_sharpness,
        vertex_sharpness: vert_sharp,
        keep_corners: options.sharp_boundary,
    });

    let edge_base = np as u32;
    let face_base = (np + edges.len()) as u32;
    let new_positions: Vec<[f32; 3]> = refined
        .vertices
        .iter()
        .chain(&refined.edges)
        .chain(&refined.faces)
        .map(|v| [v.x, v.y, v.z])
        .collect();

    // Every n-gon becomes n quads, each one corner of the original.
    let mut new_counts = Vec::with_capacity(corners.len());
    let mut new_indices = Vec::with_capacity(corners.len() * 4);
    let mut origins = Vec::with_capacity(corners.len());
    for f in 0..faces {
        let face = &corners[offsets[f] as usize..offsets[f + 1] as usize];
        let k = face.len();
        for i in 0..k {
            let (prev, cur, next) = (face[(i + k - 1) % k], face[i], face[(i + 1) % k]);
            let before = edge_base + edge_index[&key(prev, cur)] as u32;
            let after = edge_base + edge_index[&key(cur, next)] as u32;
            let quad = vec![cur, after, face_base + f as u32, before];
            new_counts.push(4);
            new_indices.extend_from_slice(&quad);
            origins.push((
                quad,
                Origin {
                    face: kept[f],
                    corner: i,
                },
            ));
        }
    }

    // The children's sharpness: each half of an edge one level less, the
    // new inner edges smooth; each old vertex one level less.
    let mut child_edges = HashMap::new();
    for (e, &[a, b]) in edges.iter().enumerate() {
        let s = decay(edge_sharpness[e]);
        if s > 0.0 {
            let ep = edge_base + e as u32;
            child_edges.insert(key(a, ep), s);
            child_edges.insert(key(b, ep), s);
        }
    }
    let mut child_verts: Vec<f32> = (0..np)
        .map(|v| decay(vert_sharp.get(v).copied().unwrap_or(0.0)))
        .collect();
    child_verts.resize(new_positions.len(), 0.0);

    Some((
        Cage {
            positions: new_positions,
            counts: new_counts,
            indices: new_indices,
        },
        origins,
        child_edges,
        child_verts,
    ))
}

// ---------------------------------------------------------------------------
// BufferGeometry
// ---------------------------------------------------------------------------

/// Attributes subdivision cannot carry: recomputed (`normal`), made wrong by
/// the smoothing (`tangent`), or indices that do not blend (`skinIndex`, and
/// `skinWeight` with it).
const NOT_CARRIED: [&str; 5] = ["position", "normal", "tangent", "skinIndex", "skinWeight"];

impl BufferGeometry {
    /// Catmull–Clark subdivision, `levels` rounds, with an open boundary held
    /// where it is (USD's default `edgeAndCorner`: border edges stay on their
    /// curve and border corners stay put). See
    /// [`subdivide_with`](Self::subdivide_with).
    pub fn subdivide(&self, levels: usize) -> BufferGeometry {
        self.subdivide_with(
            levels,
            &SubdivisionOptions {
                sharp_boundary: true,
                ..Default::default()
            },
        )
    }

    /// Catmull–Clark subdivision with explicit creases, corners, semi-sharp
    /// edges and boundary rule. Crease and corner indices refer to the
    /// **cage** vertices — this geometry's vertices welded by position,
    /// numbered in order of first use by [`faces`](Self::faces) — which
    /// [`subdivision_cage`](Self::subdivision_cage) returns.
    ///
    /// The cage is the geometry's polygons ([`faces`](Self::faces): a quad
    /// read from OBJ or made by a generator is refined as a quad), or its
    /// triangles where there is no grouping, with vertices welded by position
    /// so a seam that splits vertices for UVs or normals does not tear the
    /// surface open.
    ///
    /// The result is indexed, every face a quad (for `levels ≥ 1`) fanned into
    /// two triangles, with the polygon grouping set so wireframes, exporters
    /// and picking see quads. Positions are smoothed; `normal` is recomputed
    /// from the welded surface, so it stays smooth across UV seams. Every
    /// other attribute — `uv`, `uv1`, `color`, custom ones — is carried
    /// *per face corner*, interpolated linearly within each original face
    /// (OpenSubdiv's linear face-varying rule, Blender's UV Smooth *None*):
    /// a UV seam stays a seam, with vertices split along it exactly where the
    /// cage had them split. `tangent`, `skinIndex` and `skinWeight` are
    /// dropped, being wrong once the surface moves or unblendable.
    pub fn subdivide_with(&self, levels: usize, options: &SubdivisionOptions) -> BufferGeometry {
        let (cage, source) = self.cage_with_sources();
        let carried: Vec<(&String, &BufferAttribute)> = self
            .attributes
            .iter()
            .filter(|(name, a)| {
                !NOT_CARRIED.contains(&name.as_str())
                    && a.item_size > 0
                    && a.count() == self.vertex_count()
            })
            .collect();
        let width: usize = carried.iter().map(|(_, a)| a.item_size).sum();

        // Face-varying values, one row of `width` per cage corner.
        let mut values: Vec<f32> = Vec::with_capacity(source.len() * width);
        for &v in &source {
            for (_, a) in &carried {
                let at = v as usize * a.item_size;
                values.extend_from_slice(&a.array[at..at + a.item_size]);
            }
        }
        let mut offsets = vec![0usize];
        for &n in &cage.counts {
            offsets.push(offsets.last().unwrap() + n as usize);
        }
        let refined = refine(cage, levels, options, &mut |origins| {
            if width == 0 {
                return;
            }
            // Each child corner, in the child's corner order: the parent
            // corner, the middle of the edge after it, the face's mean, the
            // middle of the edge before it.
            let row = |c: usize| &values[c * width..(c + 1) * width];
            let mut next = Vec::with_capacity(origins.len() * 4 * width);
            for (_, o) in origins {
                let (start, end) = (offsets[o.face], offsets[o.face + 1]);
                let k = end - start;
                let cur = row(start + o.corner);
                let after = row(start + (o.corner + 1) % k);
                let before = row(start + (o.corner + k - 1) % k);
                next.extend_from_slice(cur);
                next.extend((0..width).map(|i| (cur[i] + after[i]) * 0.5));
                next.extend(
                    (0..width).map(|i| (start..end).map(|c| row(c)[i]).sum::<f32>() / k as f32),
                );
                next.extend((0..width).map(|i| (before[i] + cur[i]) * 0.5));
            }
            values = next;
            offsets = (0..=origins.len()).map(|f| f * 4).collect();
        });

        // Normals on the welded surface, so a UV seam does not crease them.
        let mut welded = BufferGeometry::new();
        welded.set_attribute(
            "position",
            BufferAttribute::new(refined.positions.iter().flatten().copied().collect(), 3),
        );
        let mut tris = Vec::with_capacity(refined.indices.len() / 4 * 6);
        let mut polygons = Vec::with_capacity(refined.counts.len());
        let mut at = 0usize;
        for &n in &refined.counts {
            let n = n as usize;
            if n >= 3 && at + n <= refined.indices.len() {
                for k in 1..n - 1 {
                    tris.extend_from_slice(&[at, at + k, at + k + 1]);
                }
                polygons.push(n as u32 - 2);
            }
            at += n;
        }
        welded.set_index(tris.iter().map(|&c| refined.indices[c]).collect());
        crate::utils::compute_vertex_normals(&mut welded);
        if width == 0 {
            welded.set_polygons(polygons);
            return welded;
        }

        // One output vertex per distinct (point, corner values).
        let normals = welded.get_attribute("normal").map(|n| n.array.clone());
        let mut ids: HashMap<(u32, Vec<u32>), u32> = HashMap::new();
        let mut corner_vertex = Vec::with_capacity(refined.indices.len());
        let mut points = Vec::new();
        for (c, &p) in refined.indices.iter().enumerate() {
            let row = &values[c * width..(c + 1) * width];
            let bits = row.iter().map(|x| if *x == 0.0 { 0 } else { x.to_bits() });
            let next = ids.len() as u32;
            let id = *ids.entry((p, bits.collect())).or_insert_with(|| {
                points.push((p, c));
                next
            });
            corner_vertex.push(id);
        }
        let mut g = BufferGeometry::new();
        let gather = |src: &[f32], size: usize| -> Vec<f32> {
            points
                .iter()
                .flat_map(|&(p, _)| src[p as usize * size..(p as usize + 1) * size].to_vec())
                .collect()
        };
        let flat: Vec<f32> = refined.positions.iter().flatten().copied().collect();
        g.set_attribute("position", BufferAttribute::new(gather(&flat, 3), 3));
        if let Some(n) = normals {
            g.set_attribute("normal", BufferAttribute::new(gather(&n, 3), 3));
        }
        let mut column = 0;
        for (name, a) in &carried {
            let size = a.item_size;
            let data = points
                .iter()
                .flat_map(|&(_, c)| values[c * width + column..c * width + column + size].to_vec())
                .collect();
            g.set_attribute(name.as_str(), BufferAttribute::new(data, size));
            column += size;
        }
        g.set_index(tris.iter().map(|&c| corner_vertex[c]).collect());
        g.set_polygons(polygons);
        g
    }

    /// The control cage [`subdivide`](Self::subdivide) refines: one face per
    /// [`faces`](Self::faces) entry, vertices welded by position (numbered in
    /// order of first use; `-0` and `0` are one).
    pub fn subdivision_cage(&self) -> Cage {
        self.cage_with_sources().0
    }

    /// Each of this geometry's vertices as a [`subdivision_cage`](Self::subdivision_cage)
    /// vertex: what to put in [`SubdivisionOptions`] to crease an edge between
    /// two of *this* geometry's vertices. `None` for a vertex no face uses.
    /// Vertices split for UVs or normals map to the same cage vertex.
    pub fn subdivision_cage_ids(&self) -> Vec<Option<u32>> {
        self.cage_parts().2
    }

    /// Cage-vertex creases and corners from ones given by this geometry's
    /// vertex indices (as the language bindings take them): edges `(a, b,
    /// sharpness)`, corners `(v, sharpness)`. Pairs that weld to one cage
    /// vertex, and vertices no face uses, are skipped.
    pub fn subdivision_options_by_vertex(
        &self,
        sharp_boundary: bool,
        edges: &[(u32, u32, f32)],
        corners: &[(u32, f32)],
    ) -> SubdivisionOptions {
        let ids = self.subdivision_cage_ids();
        let id = |v: u32| ids.get(v as usize).copied().flatten();
        SubdivisionOptions {
            sharp_boundary,
            edge_sharpness: edges
                .iter()
                .filter_map(|&(a, b, s)| Some((id(a)?, id(b)?, s)))
                .filter(|(a, b, _)| a != b)
                .collect(),
            vertex_sharpness: corners
                .iter()
                .filter_map(|&(v, s)| Some((id(v)?, s)))
                .collect(),
            ..Default::default()
        }
    }

    /// The cage, and for each of its corners the geometry vertex it came
    /// from (where the face-varying data lives).
    fn cage_with_sources(&self) -> (Cage, Vec<u32>) {
        let (cage, source, _) = self.cage_parts();
        (cage, source)
    }

    /// The cage, each cage corner's source vertex, and each vertex's cage id.
    fn cage_parts(&self) -> (Cage, Vec<u32>, Vec<Option<u32>>) {
        let Some(position) = self.get_attribute("position").filter(|p| p.item_size == 3) else {
            return (Cage::default(), Vec::new(), Vec::new());
        };
        let p = &position.array;
        let vertices = position.count();
        let canonical = |x: f32| if x == 0.0 { 0u32 } else { x.to_bits() };
        let mut ids: HashMap<[u32; 3], u32> = HashMap::new();
        let mut weld: Vec<Option<u32>> = vec![None; vertices];
        let mut cage = Cage::default();
        let mut source = Vec::new();
        for face in self.faces() {
            if face.iter().any(|&v| v as usize >= vertices) {
                continue;
            }
            cage.counts.push(face.len() as u32);
            for v in face {
                let i = v as usize;
                let id = *weld[i].get_or_insert_with(|| {
                    let at = [p[i * 3], p[i * 3 + 1], p[i * 3 + 2]];
                    *ids.entry(at.map(canonical)).or_insert_with(|| {
                        cage.positions.push(at);
                        cage.positions.len() as u32 - 1
                    })
                });
                cage.indices.push(id);
                source.push(v);
            }
        }
        (cage, source, weld)
    }

    fn vertex_count(&self) -> usize {
        self.get_attribute("position").map_or(0, |p| p.count())
    }
}

#[cfg(test)]
mod tests;
