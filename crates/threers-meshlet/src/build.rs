//! Building the hierarchy, level by level.
//!
//! Level 0 is the source mesh cut into meshlets. Each later level takes the
//! meshlets that have not been replaced yet (*pending*), sorts them into
//! groups of about four neighbours, and for each group: merges its
//! triangles, simplifies them towards half with the group's rim locked,
//! measures how far the result strayed, and cuts the result into new
//! meshlets. The new meshlets replace the group's members in the pending
//! set and the next level begins, with different groups — so what was a
//! locked rim at one level is the inside of a group at the next, and gets
//! its turn to be simplified.
//!
//! Why that leaves no cracks: at every level the pending meshlets cover the
//! surface exactly once, and a group's replacement has the same rim as the
//! group, vertex for vertex. So replacing any set of groups by their
//! simplified versions, independently, still covers the surface exactly
//! once. A cut through the hierarchy is nothing more than such a choice
//! made at every level.
//!
//! A group that cannot be brought below [`BuildConfig::max_kept`] of its
//! size is left as it was and its members stay pending, to be grouped
//! differently at the next level. The build ends when one meshlet is left,
//! or when a whole level passes without any group getting simpler.

use crate::adjacency::{edge_key, for_each_edge, open_boundary, sorted_sides, NONE};
use crate::bounds::{enclose_spheres, min_sphere, normal_cone};
use crate::cluster::{build_clusters, total_area, Limits};
use crate::config::BuildConfig;
use crate::deviation::{lattice_deviation_sq, sorted3, TriSet, BETWEEN_VERTICES, SAFETY};
use crate::error::BuildError;
use crate::group::{group_meshlets, Link};
use crate::input::{check_and_weld, MeshInput};
use crate::layout::{BuildStats, Meshlet, MeshletMesh};
use crate::local::LocalMesh;
use crate::simplify::simplify;
use crate::v3::{dist, from_f32, round_up, to_f32, P3};
use std::sync::atomic::{AtomicUsize, Ordering};

/// How much more a shared edge counts when grouping if the two meshlets
/// came out of different groups. Such an edge was locked last time; making
/// it the inside of a group is what lets it be simplified this time.
const CROSS_GROUP_BOOST: f64 = 2.0;
/// The least by which a group's error exceeds a non-zero error below it, as
/// a fraction. Selection compares `error · scale` with `threshold · depth`
/// in floating point; a parent that was merely equal to its child could come
/// out on the other side of the threshold through rounding of the depth.
const ERROR_GROWTH: f64 = 1e-5;
/// The most worker threads a build will start, whatever it is asked for:
/// the setting is a caller's number, and a thread is not free.
const MAX_THREADS: usize = 256;
/// "Used by more than one group", in the per-position owner table.
const SHARED: u32 = u32::MAX - 1;

/// A meshlet while the hierarchy is being built.
struct Node {
    /// Source vertex indices, in order of first use.
    vertices: Vec<u32>,
    micro: Vec<u8>,
    center: [f32; 3],
    radius: f32,
    cone_axis: [f32; 3],
    cone_cutoff: f32,
    cone_apex: [f32; 3],
    lod: u32,
    lod_sphere: ([f32; 3], f32),
    error: f32,
    parent: Option<(([f32; 3], f32), f32, u32)>,
    group: u32,
    /// The sample points of the source (see `deviation`) that this meshlet
    /// stands for.
    samples: Vec<u32>,
}

impl Node {
    fn triangles(&self) -> impl Iterator<Item = [u32; 3]> + '_ {
        self.micro
            .as_chunks::<3>()
            .0
            .iter()
            .map(|t| t.map(|k| self.vertices[k as usize]))
    }
}

/// Turns a list of triangles into a meshlet: its vertex list and
/// micro-indices, its culling sphere and its normal cone.
fn make_node(tris: &[[u32; 3]], positions: &[[f32; 3]], lod: u32) -> Node {
    let mut vertices: Vec<u32> = Vec::new();
    let mut micro = Vec::with_capacity(tris.len() * 3);
    for t in tris {
        for &v in t {
            let i = vertices.iter().position(|&x| x == v).unwrap_or_else(|| {
                vertices.push(v);
                vertices.len() - 1
            });
            micro.push(i as u8);
        }
    }
    let points: Vec<P3> = vertices
        .iter()
        .map(|&v| from_f32(positions[v as usize]))
        .collect();
    let (c, _) = min_sphere(&points);
    // Measured again from the centre as it will be stored.
    let center = to_f32(c);
    let c = from_f32(center);
    let r = points.iter().map(|p| dist(*p, c)).fold(0.0, f64::max);
    let radius = round_up(r * (1.0 + 1e-6));
    let corners: Vec<[P3; 3]> = tris
        .iter()
        .map(|t| t.map(|v| from_f32(positions[v as usize])))
        .collect();
    let cone = normal_cone(&corners, c, r);
    Node {
        vertices,
        micro,
        center,
        radius,
        cone_axis: to_f32(cone.axis),
        cone_cutoff: round_up(cone.cutoff).min(1.0),
        cone_apex: to_f32(cone.apex),
        lod,
        lod_sphere: (center, radius),
        error: 0.0,
        parent: None,
        group: NONE,
        samples: Vec::new(),
    }
}

/// What simplifying one group produced.
struct GroupResult {
    /// The triangles of each new meshlet, by source vertex index.
    meshlets: Vec<Vec<[u32; 3]>>,
    /// The source sample points each new meshlet takes over.
    samples: Vec<Vec<u32>>,
    /// The measured distance between the group's new surface and the source.
    deviation: f64,
}

struct Context<'a> {
    positions: &'a [[f32; 3]],
    pos_of: &'a [u32],
    limits: Limits,
    config: &'a BuildConfig,
    /// Positions on the mesh's open boundary, when it is to be kept.
    border: Option<Vec<bool>>,
    /// The source surface, and the points on it that errors are measured
    /// from: one per distinct position, then one per triangle's centroid,
    /// then one per edge's midpoint.
    source: TriSet,
    samples: Vec<P3>,
    /// How many of `samples` are positions; the rest lie between them.
    vertex_samples: usize,
    /// For each sample that is not a position, the longest side of the
    /// source triangles it lies on: how far apart the vertices around it
    /// are, and so how much it can know that they do not.
    spacing: Vec<f64>,
}

impl Context<'_> {
    /// Simplifies one group. `None` when it could not be brought below
    /// `max_kept` of its size.
    fn simplify_group(
        &self,
        nodes: &[Node],
        members: &[u32],
        owner: &[u32],
    ) -> Option<GroupResult> {
        let tris: Vec<[u32; 3]> = members
            .iter()
            .flat_map(|&m| nodes[m as usize].triangles())
            .collect();
        let local = LocalMesh::new(&tris, self.pos_of, self.positions);
        let locked: Vec<bool> = local
            .pos_global
            .iter()
            .map(|&p| {
                owner[p as usize] == SHARED || self.border.as_ref().is_some_and(|b| b[p as usize])
            })
            .collect();
        // Removing a vertex removes two triangles, so the free vertices
        // that must stay put a floor under the triangle count.
        let free = locked.iter().filter(|&&l| !l).count() as f64;
        let floor = tris.len() as f64 - 2.0 * free * (1.0 - self.config.min_free_kept as f64);
        let target = (tris.len() as f64 * self.config.simplify_ratio as f64).max(floor) as usize;
        let out = simplify(&local.pos, &local.tp, &local.tw, &locked, target);
        if out.wedges.is_empty()
            || out.wedges.len() as f64 > tris.len() as f64 * self.config.max_kept as f64
        {
            return None;
        }
        let kept: Vec<[u32; 3]> = out.wedges.iter().map(|t| local.global(*t)).collect();
        let split = LocalMesh::new(&kept, self.pos_of, self.positions);
        // Everything in a group is near everything else in it, so a meshlet
        // may fill up from anywhere in the group.
        let clusters = build_clusters(&split, self.limits, f64::INFINITY);
        let mut cluster_of = vec![0u32; kept.len()];
        for (c, list) in clusters.iter().enumerate() {
            for &t in list {
                cluster_of[t as usize] = c as u32;
            }
        }
        let meshlets = clusters
            .iter()
            .map(|c| {
                c.iter()
                    .map(|&t| split.global(split.tw[t as usize]))
                    .collect()
            })
            .collect();

        // New surface to source. A triangle the simplifier left alone was
        // measured when it was made (or is a source triangle), and the
        // group's error is never taken below its members', so only the
        // triangles that changed need measuring.
        let mut before: Vec<[u32; 3]> = local.tp.iter().map(|t| sorted3(*t)).collect();
        before.sort_unstable();
        let corners = |t: &[u32; 3]| t.map(|p| local.pos[p as usize]);
        let changed = out
            .positions
            .iter()
            .filter(|t| before.binary_search(&sorted3(**t)).is_err())
            .map(corners);
        let mut worst = lattice_deviation_sq(&self.source, changed);

        // Source to new surface, handing each sample point to the new
        // meshlet whose surface it is nearest.
        let surface = TriSet::new(out.positions.iter().map(corners));
        let mut nearest: Vec<(u32, u32)> = Vec::new();
        for &m in members {
            for &s in &nodes[m as usize].samples {
                let (d, t) = surface.nearest(self.samples[s as usize]);
                worst = worst.max(d);
                nearest.push((s, cluster_of[t as usize]));
            }
        }
        let deviation = worst.sqrt();

        // The vertices are handed on for good; a centroid or a midpoint
        // only while it can still matter. A point of a source triangle is
        // never further from the nearest of the triangle's corners than
        // 0.58 of its longest side (the circumradius of an equilateral
        // one), and a distance to a surface changes by no more than the
        // distance moved; so no point of the triangle is more than that
        // much further from the new surface than its corners are found to
        // be. Once the error is BETWEEN_VERTICES times the longest side,
        // the quarter that SAFETY adds covers it, here and at every later
        // level, since the error only grows from here.
        let below = members
            .iter()
            .map(|&m| nodes[m as usize].error as f64)
            .fold(0.0, f64::max);
        let settled = deviation.max(below / SAFETY);
        let mut samples: Vec<Vec<u32>> = vec![Vec::new(); clusters.len()];
        for (s, cluster) in nearest {
            let keep = match (s as usize).checked_sub(self.vertex_samples) {
                None => true,
                Some(i) => settled < BETWEEN_VERTICES * self.spacing[i],
            };
            if keep {
                samples[cluster as usize].push(s);
            }
        }

        Some(GroupResult {
            meshlets,
            samples,
            deviation,
        })
    }
}

/// Runs `work(0..count)` on up to `threads` threads and returns the results
/// in index order, so the outcome is the same however many threads ran.
fn in_parallel<T: Send>(threads: usize, count: usize, work: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let threads = threads.min(count);
    if threads <= 1 {
        return (0..count).map(work).collect();
    }
    let next = AtomicUsize::new(0);
    let mut done: Vec<(usize, T)> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..threads)
            .map(|_| {
                scope.spawn(|| {
                    let mut mine = Vec::new();
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        if i >= count {
                            break mine;
                        }
                        mine.push((i, work(i)));
                    }
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| match h.join() {
                Ok(list) => list,
                // A worker can only have panicked through a bug in this
                // crate; pass it on rather than return half a result.
                Err(panic) => std::panic::resume_unwind(panic),
            })
            .collect()
    });
    done.sort_by_key(|x| x.0);
    done.into_iter().map(|x| x.1).collect()
}

fn thread_count(config: &BuildConfig) -> usize {
    if cfg!(target_family = "wasm") {
        return 1;
    }
    match config.threads {
        0 => std::thread::available_parallelism().map_or(1, |n| n.get()),
        n => n.min(MAX_THREADS),
    }
}

/// The links between pending meshlets: for each pair that shares edges, how
/// many, weighted up when the two came from different groups.
fn links_between(nodes: &[Node], pending: &[u32], pos_of: &[u32]) -> Vec<Link> {
    let mut sides: Vec<(u64, u32)> = Vec::new();
    for (i, &m) in pending.iter().enumerate() {
        for t in nodes[m as usize].triangles() {
            let p = t.map(|v| pos_of[v as usize]);
            for k in 0..3 {
                sides.push((edge_key(p[k], p[(k + 1) % 3]), i as u32));
            }
        }
    }
    sides.sort_unstable();
    let mut pairs: Vec<(u32, u32)> = Vec::new();
    for_each_edge(&sides, |_, run| {
        for w in run.windows(2) {
            if w[0].1 != w[1].1 {
                pairs.push((w[0].1, w[1].1));
            }
        }
    });
    pairs.sort_unstable();
    let mut links: Vec<Link> = Vec::new();
    for (a, b) in pairs {
        let (na, nb) = (
            &nodes[pending[a as usize] as usize],
            &nodes[pending[b as usize] as usize],
        );
        let w = if na.group != NONE && na.group == nb.group {
            1.0
        } else {
            CROSS_GROUP_BOOST
        };
        match links.last_mut() {
            Some(last) if last.0 == a && last.1 == b => last.2 += w,
            _ => links.push((a, b, w)),
        }
    }
    links
}

impl MeshletMesh {
    /// Builds meshlets and their level-of-detail hierarchy from a mesh.
    ///
    /// The source triangles become level 0 unchanged (apart from triangles
    /// with two corners at the same position, which are dropped and counted
    /// in [`BuildStats::degenerate_triangles`]). An empty mesh gives an empty
    /// result.
    ///
    /// # Errors
    ///
    /// When the mesh is malformed — indices out of range or not in threes,
    /// non-finite positions, an attribute buffer of the wrong length — or a
    /// field of `config` is out of its range.
    pub fn build(input: &MeshInput<'_>, config: &BuildConfig) -> Result<Self, BuildError> {
        config.validate()?;
        let soup = check_and_weld(input)?;
        let limits = Limits {
            max_vertices: config.max_vertices,
            max_triangles: config.max_triangles,
            cone_weight: config.cone_weight as f64,
        };
        // One sample point per position (whichever vertex comes first), one
        // per triangle at its centroid and one per edge at its midpoint.
        let mut samples = vec![[0.0; 3]; soup.pos_count];
        for (v, &p) in soup.pos_of.iter().enumerate().rev() {
            samples[p as usize] = from_f32(input.positions[v]);
        }
        let corners = |t: &[u32; 3]| t.map(|v| from_f32(input.positions[v as usize]));
        let longest_side = |t: &[u32; 3]| {
            let [a, b, c] = corners(t);
            dist(a, b).max(dist(b, c)).max(dist(c, a))
        };
        let mut spacing: Vec<f64> = Vec::with_capacity(soup.tris.len() * 5 / 2);
        for t in &soup.tris {
            let [a, b, c] = corners(t);
            samples.push([0, 1, 2].map(|k| (a[k] + b[k] + c[k]) / 3.0));
            spacing.push(longest_side(t));
        }
        // Each edge once, however many triangles meet there, credited to
        // the lowest-numbered of them.
        let by_position: Vec<[u32; 3]> = soup
            .tris
            .iter()
            .map(|t| t.map(|v| soup.pos_of[v as usize]))
            .collect();
        let edge_samples = samples.len();
        let mut edge_triangle: Vec<u32> = Vec::new();
        for_each_edge(&sorted_sides(&by_position, |i| i as u32), |key, run| {
            let (a, b) = (
                samples[(key >> 32) as usize],
                samples[(key & 0xffff_ffff) as usize],
            );
            samples.push([0, 1, 2].map(|k| 0.5 * (a[k] + b[k])));
            spacing.push(
                run.iter()
                    .map(|side| longest_side(&soup.tris[side.1 as usize]))
                    .fold(0.0, f64::max),
            );
            edge_triangle.push(run[0].1);
        });
        if samples.len() >= u32::MAX as usize {
            return Err(BuildError::TooLarge);
        }
        let ctx = Context {
            source: TriSet::new(soup.tris.iter().map(corners)),
            samples,
            vertex_samples: soup.pos_count,
            spacing,
            positions: input.positions,
            pos_of: &soup.pos_of,
            limits,
            config,
            border: config
                .lock_border
                .then(|| open_boundary(&by_position, soup.pos_count)),
        };
        let threads = thread_count(config);

        // Level 0. A meshlet short of triangles may reach across a gap of
        // up to twice the radius of a typical full meshlet for more.
        let whole = LocalMesh::new(&soup.tris, &soup.pos_of, input.positions);
        let typical_area =
            total_area(&whole) / soup.tris.len().max(1) as f64 * config.max_triangles as f64;
        let reach = 2.0 * (typical_area / std::f64::consts::PI).sqrt();
        let clusters = build_clusters(&whole, limits, reach);
        let mut nodes: Vec<Node> = in_parallel(threads, clusters.len(), |i| {
            let tris: Vec<[u32; 3]> = clusters[i]
                .iter()
                .map(|&t| whole.global(whole.tw[t as usize]))
                .collect();
            make_node(&tris, input.positions, 0)
        });
        // Each triangle's centroid belongs to the meshlet the triangle is
        // in, each edge's midpoint to the meshlet of its first triangle,
        // and each position to the first meshlet that uses it.
        let mut cluster_of = vec![0u32; soup.tris.len()];
        for (i, list) in clusters.iter().enumerate() {
            for &t in list {
                cluster_of[t as usize] = i as u32;
            }
        }
        for (e, &t) in edge_triangle.iter().enumerate() {
            nodes[cluster_of[t as usize] as usize]
                .samples
                .push((edge_samples + e) as u32);
        }
        drop(by_position);
        let mut taken = vec![false; soup.pos_count];
        for (i, node) in nodes.iter_mut().enumerate() {
            for &v in &node.vertices {
                let p = soup.pos_of[v as usize] as usize;
                if !taken[p] {
                    taken[p] = true;
                    node.samples.push(p as u32);
                }
            }
            node.samples
                .extend(clusters[i].iter().map(|&t| soup.pos_count as u32 + t));
        }
        drop(whole);
        let mut stats = BuildStats {
            source_triangles: soup.tris.len(),
            degenerate_triangles: soup.degenerate,
            leaf_meshlets: nodes.len(),
            ..BuildStats::default()
        };

        let mut pending: Vec<u32> = (0..nodes.len() as u32).collect();
        let mut owner = vec![NONE; soup.pos_count];
        for _ in 0..config.max_levels {
            if pending.len() <= 1 {
                break;
            }
            let links = links_between(&nodes, &pending, &soup.pos_of);
            let centres: Vec<P3> = pending
                .iter()
                .map(|&m| from_f32(nodes[m as usize].center))
                .collect();
            let groups: Vec<Vec<u32>> =
                group_meshlets(pending.len(), &links, &centres, config.group_size)
                    .into_iter()
                    .map(|g| g.into_iter().map(|i| pending[i as usize]).collect())
                    .collect();

            // A position that two groups use is on a rim, and locked.
            owner.fill(NONE);
            for (g, members) in groups.iter().enumerate() {
                for &m in members {
                    for &v in &nodes[m as usize].vertices {
                        let o = &mut owner[soup.pos_of[v as usize] as usize];
                        if *o == NONE {
                            *o = g as u32;
                        } else if *o != g as u32 {
                            *o = SHARED;
                        }
                    }
                }
            }
            let results = in_parallel(threads, groups.len(), |g| {
                ctx.simplify_group(&nodes, &groups[g], &owner)
            });

            let mut next: Vec<u32> = Vec::with_capacity(pending.len());
            let mut any = false;
            for (members, result) in groups.iter().zip(results) {
                // The measured distance to the source, and never less than
                // what the group was made from.
                let below = members
                    .iter()
                    .map(|&m| nodes[m as usize].error as f64)
                    .fold(0.0, f64::max);
                let mut error = result.as_ref().map_or(0.0, |r| r.deviation) * SAFETY;
                if below > 0.0 {
                    error = error.max(below * (1.0 + ERROR_GROWTH));
                }
                let error = round_up(error);
                let Some(result) =
                    result.filter(|_| error.is_finite() && stats.groups < (SHARED as usize))
                else {
                    next.extend_from_slice(members);
                    continue;
                };
                any = true;
                let id = stats.groups as u32;
                stats.groups += 1;
                let spheres: Vec<([f32; 3], f32)> = members
                    .iter()
                    .map(|&m| nodes[m as usize].lod_sphere)
                    .collect();
                let sphere = enclose_spheres(&spheres);
                let lod = 1 + members
                    .iter()
                    .map(|&m| nodes[m as usize].lod)
                    .max()
                    .unwrap_or(0);
                for &m in members {
                    nodes[m as usize].parent = Some((sphere, error, id));
                    // Handed on to the new meshlets; not needed here again.
                    nodes[m as usize].samples = Vec::new();
                }
                for (tris, samples) in result.meshlets.iter().zip(result.samples) {
                    let mut node = make_node(tris, input.positions, lod);
                    node.samples = samples;
                    node.lod_sphere = sphere;
                    node.error = error;
                    node.group = id;
                    next.push(nodes.len() as u32);
                    nodes.push(node);
                }
            }
            pending = next;
            if !any {
                break;
            }
        }
        stats.root_meshlets = pending.len();
        stats.levels = nodes.iter().map(|n| n.lod + 1).max().unwrap_or(0);
        flatten(nodes, input, stats)
    }
}

/// Lays the finished meshlets out end to end.
fn flatten(
    nodes: Vec<Node>,
    input: &MeshInput<'_>,
    stats: BuildStats,
) -> Result<MeshletMesh, BuildError> {
    let stride = input.attributes.map_or(0, |a| a.stride);
    let vertex_total: usize = nodes.iter().map(|n| n.vertices.len()).sum();
    let micro_total: usize = nodes.iter().map(|n| n.micro.len()).sum();
    if vertex_total > u32::MAX as usize
        || micro_total > u32::MAX as usize
        || nodes.len() >= u32::MAX as usize
    {
        return Err(BuildError::TooLarge);
    }
    let mut mesh = MeshletMesh {
        meshlets: Vec::with_capacity(nodes.len()),
        vertices: Vec::with_capacity(vertex_total),
        positions: Vec::with_capacity(vertex_total),
        attributes: Vec::with_capacity(vertex_total * stride),
        attribute_stride: stride,
        micro_indices: Vec::with_capacity(micro_total),
        stats,
    };
    for n in nodes {
        let (parent_sphere, parent_error, parent_group) =
            n.parent.unwrap_or((n.lod_sphere, f32::INFINITY, NONE));
        mesh.meshlets.push(Meshlet {
            center: n.center,
            radius: n.radius,
            cone_axis: n.cone_axis,
            cone_cutoff: n.cone_cutoff,
            cone_apex: n.cone_apex,
            lod: n.lod,
            lod_center: n.lod_sphere.0,
            lod_radius: n.lod_sphere.1,
            parent_center: parent_sphere.0,
            parent_radius: parent_sphere.1,
            error: n.error,
            parent_error,
            vertex_offset: mesh.vertices.len() as u32,
            triangle_offset: mesh.micro_indices.len() as u32,
            vertex_count: n.vertices.len() as u32,
            triangle_count: (n.micro.len() / 3) as u32,
            group: n.group,
            parent_group,
        });
        for &v in &n.vertices {
            mesh.positions.push(input.positions[v as usize]);
            if let Some(a) = &input.attributes {
                mesh.attributes
                    .extend_from_slice(&a.data[v as usize * a.stride..(v as usize + 1) * a.stride]);
            }
        }
        mesh.vertices.extend_from_slice(&n.vertices);
        mesh.micro_indices.extend_from_slice(&n.micro);
    }
    Ok(mesh)
}
