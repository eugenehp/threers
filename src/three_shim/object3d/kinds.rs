//! The object kinds over Object3D: what three.js r165's `Skeleton`,
//! `SkinnedMesh`, `InstancedMesh`, `Line` / `LineSegments` and `LOD` compute,
//! and the threers extensions' option defaults (`Particles` presets,
//! `SoftBody` muscles). Matrices are packed 16 doubles each, column-major as
//! three.js's `elements`, one after another for a list of bones or instances.

use crate::three_shim::bounds::{Box3, Sphere};
use crate::three_shim::math::{
    js_max, js_min, m4_decompose, m4_invert, m4_multiply, v3_apply_m4, vec_add_scaled,
    vec_distance_to, Mat4, Vec3, Vec4,
};

pub const IDENTITY: Mat4 = [
    1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
];

/// Matrix `i` of a packed list.
fn mat_at(a: &[f64], i: usize) -> Mat4 {
    a[i * 16..i * 16 + 16].try_into().unwrap()
}

// ---- Skeleton / SkinnedMesh ----

/// `Skeleton.calculateInverses`, and the first half of `pose`: each matrix
/// inverted, or the identity where `present[i]` is 0 (a missing bone).
pub fn invert_all(matrices: &[f64], present: &[u8]) -> Vec<f64> {
    (0..matrices.len() / 16)
        .flat_map(|i| {
            if present.get(i).copied().unwrap_or(0) != 0 {
                m4_invert(&mat_at(matrices, i))
            } else {
                IDENTITY
            }
        })
        .collect()
}

/// Doubles per bone in [`skeleton_locals`]'s result.
pub const POSED_BONE: usize = 26;

/// The second half of `Skeleton.pose`: each bone's local matrix from its
/// world matrix — relative to its parent's world matrix where `has_parent[i]`
/// (the parent is a Bone), else the world matrix itself — then decomposed.
/// Per bone: matrix (16), position (3), quaternion (4), scale (3).
pub fn skeleton_locals(worlds: &[f64], parent_worlds: &[f64], has_parent: &[u8]) -> Vec<f64> {
    let mut out = Vec::with_capacity(worlds.len() / 16 * POSED_BONE);
    for i in 0..worlds.len() / 16 {
        let world = mat_at(worlds, i);
        let matrix = if has_parent.get(i).copied().unwrap_or(0) != 0 {
            m4_multiply(&m4_invert(&mat_at(parent_worlds, i)), &world)
        } else {
            world
        };
        let (p, q, s) = m4_decompose(&matrix);
        out.extend_from_slice(&matrix);
        out.extend_from_slice(&p);
        out.extend_from_slice(&q);
        out.extend_from_slice(&s);
    }
    out
}

/// `Skeleton.update`'s `boneMatrices`: each bone's world matrix (the identity
/// for a missing bone, as the caller packs it) times its inverse.
pub fn bone_matrices(worlds: &[f64], inverses: &[f64]) -> Vec<f64> {
    (0..worlds.len() / 16)
        .flat_map(|i| m4_multiply(&mat_at(worlds, i), &mat_at(inverses, i)))
        .collect()
}

/// `SkinnedMesh.normalizeSkinWeights` over a skinWeight array of `count`
/// items of `item_size`: the first four of each scaled to sum (in absolute
/// value) to 1, or (1, 0, 0, 0) when they are all 0.
pub fn normalize_skin_weights(array: &mut [f64], item_size: usize, count: usize) {
    for i in 0..count {
        let o = i * item_size;
        let v = &mut array[o..o + 4];
        let scale = 1.0 / (v[0].abs() + v[1].abs() + v[2].abs() + v[3].abs());
        if scale != f64::INFINITY {
            v.iter_mut().for_each(|x| *x *= scale);
        } else {
            v.copy_from_slice(&[1.0, 0.0, 0.0, 0.0]);
        }
    }
}

/// `SkinnedMesh.applyBoneTransform`: `v` skinned by up to four bones (world
/// matrix, inverse) weighted by `weights`; a zero weight's bone is not read.
pub fn apply_bone_transform(
    v: Vec3,
    bind: &Mat4,
    bind_inverse: &Mat4,
    weights: Vec4,
    bones: &[(Mat4, Mat4); 4],
) -> Vec3 {
    let base = v3_apply_m4(v, bind);
    let mut out = [0.0; 3];
    for (w, (world, inverse)) in weights.into_iter().zip(bones) {
        if w != 0.0 {
            out = vec_add_scaled(out, v3_apply_m4(base, &m4_multiply(world, inverse)), w);
        }
    }
    v3_apply_m4(out, bind_inverse)
}

/// `applyBoneTransform` with the bones picked from the skeleton's lists:
/// `indices` into `worlds` and `inverses` (packed), a zero weight's bone not
/// read.
#[allow(clippy::too_many_arguments)]
pub fn skin_vertex(
    v: Vec3,
    bind: &Mat4,
    bind_inverse: &Mat4,
    weights: Vec4,
    indices: Vec4,
    worlds: &[f64],
    inverses: &[f64],
) -> Vec3 {
    let bones = std::array::from_fn(|k| {
        let b = indices[k] as usize;
        if weights[k] == 0.0 {
            (IDENTITY, IDENTITY)
        } else {
            (mat_at(worlds, b), mat_at(inverses, b))
        }
    });
    apply_bone_transform(v, bind, bind_inverse, weights, &bones)
}

/// `SkinnedMesh.updateMatrixWorld`'s `bindMatrixInverse`: the inverse of the
/// world matrix (`'attached'`) or of the bind matrix (`'detached'`); None for
/// any other mode, which leaves it as it is.
pub fn bind_matrix_inverse(mode: &str, world: &Mat4, bind: &Mat4) -> Option<Mat4> {
    match mode {
        "attached" => Some(m4_invert(world)),
        "detached" => Some(m4_invert(bind)),
        _ => None,
    }
}

// ---- InstancedMesh ----

/// `count` identity matrices, as a new InstancedMesh's `instanceMatrix`.
pub fn instance_identities(count: usize) -> Vec<f32> {
    IDENTITY
        .iter()
        .map(|&x| x as f32)
        .cycle()
        .take(count * 16)
        .collect()
}

/// Instances drawn: `count`, no more than the matrices there are.
pub fn instance_draw_count(count: f64, available: f64) -> f64 {
    js_max(0.0, js_min(count, available))
}

/// `InstancedMesh.computeBoundingBox`: the geometry's box under each of the
/// first `count` instance matrices, joined.
pub fn instanced_bounding_box(geometry: &Box3, matrices: &[f32], count: usize) -> Box3 {
    let mut out = Box3::EMPTY;
    for i in 0..count {
        let mut b = *geometry;
        b.apply_matrix4(&instance_matrix(matrices, i));
        out.union(&b);
    }
    out
}

/// `InstancedMesh.computeBoundingSphere`, the same with spheres.
pub fn instanced_bounding_sphere(geometry: &Sphere, matrices: &[f32], count: usize) -> Sphere {
    let mut out = Sphere::EMPTY;
    for i in 0..count {
        let mut s = *geometry;
        s.apply_matrix4(&instance_matrix(matrices, i));
        out.union(&s);
    }
    out
}

/// `getMatrixAt(i)`: past the end of the array three.js reads `undefined`,
/// which is NaN in the arithmetic.
fn instance_matrix(matrices: &[f32], i: usize) -> Mat4 {
    std::array::from_fn(|k| matrices.get(i * 16 + k).map_or(f64::NAN, |&x| x as f64))
}

// ---- Line / LineSegments ----

/// Point `i` of xyz-packed positions; NaN past the end, as three.js reads
/// `undefined` there.
fn line_point(positions: &[f64], i: usize) -> Vec3 {
    std::array::from_fn(|k| positions.get(i * 3 + k).copied().unwrap_or(f64::NAN))
}

/// `Line.computeLineDistances`: the distance along the strip to each of the
/// `count` points (`positions` xyz-packed), summed in doubles as three.js does.
pub fn line_distances(positions: &[f64], count: usize) -> Vec<f32> {
    let p = |i: usize| -> Vec3 { line_point(positions, i) };
    let mut d = vec![0.0f64; count];
    for i in 1..count {
        d[i] = d[i - 1] + vec_distance_to(p(i - 1), p(i));
    }
    d.into_iter().map(|x| x as f32).collect()
}

/// `LineSegments.computeLineDistances`: each pair's distances start from the
/// previous pair's end. A last point without a pair keeps 0.
pub fn line_segment_distances(positions: &[f64], count: usize) -> Vec<f32> {
    let p = |i: usize| -> Vec3 { line_point(positions, i) };
    let mut d = vec![0.0f64; count];
    let mut i = 0;
    while i + 1 < count {
        d[i] = if i == 0 { 0.0 } else { d[i - 1] };
        d[i + 1] = d[i] + vec_distance_to(p(i), p(i + 1));
        i += 2;
    }
    d.into_iter().map(|x| x as f32).collect()
}

// ---- LOD ----

/// `LOD.addLevel`: the level's distance (made positive) and where it goes in
/// `distances`, kept sorted — after any level at the same distance.
pub fn lod_insert(distances: &[f64], distance: f64) -> (f64, usize) {
    let distance = distance.abs();
    (
        distance,
        distances
            .iter()
            .position(|&d| distance < d)
            .unwrap_or(distances.len()),
    )
}

/// Level `i`'s switching distance: pulled in by its hysteresis while it shows.
fn lod_level_distance(distance: f64, hysteresis: f64, visible: bool) -> f64 {
    if visible {
        distance - distance * hysteresis
    } else {
        distance
    }
}

/// `LOD.getObjectForDistance`: the index of the level shown at `distance`, or
/// None with no levels.
pub fn lod_level_for_distance(
    distances: &[f64],
    hysteresis: &[f64],
    visible: &[u8],
    distance: f64,
) -> Option<usize> {
    if distances.is_empty() {
        return None;
    }
    let mut i = 1;
    while i < distances.len() {
        if distance < lod_level_distance(distances[i], hysteresis[i], visible[i] != 0) {
            break;
        }
        i += 1;
    }
    Some(i - 1)
}

/// `LOD.update` at `distance`: each level's `visible` after it, and the
/// current level. With fewer than two levels three.js changes nothing (None).
pub fn lod_update(
    distances: &[f64],
    hysteresis: &[f64],
    visible: &[u8],
    distance: f64,
) -> Option<(Vec<bool>, usize)> {
    let l = distances.len();
    if l <= 1 {
        return None;
    }
    let mut shown: Vec<bool> = visible.iter().map(|&v| v != 0).collect();
    shown[0] = true;
    let mut i = 1;
    while i < l {
        if distance >= lod_level_distance(distances[i], hysteresis[i], shown[i]) {
            shown[i - 1] = false;
            shown[i] = true;
        } else {
            break;
        }
        i += 1;
    }
    let current = i - 1;
    shown[i..].iter_mut().for_each(|v| *v = false);
    Some((shown, current))
}

/// `LOD.update`'s distance: from the camera's world position to the LOD's,
/// over the camera's zoom.
pub fn lod_camera_distance(camera_world: &Mat4, lod_world: &Mat4, zoom: f64) -> f64 {
    let at = |m: &Mat4| -> Vec3 { [m[12], m[13], m[14]] };
    vec_distance_to(at(camera_world), at(lod_world)) / zoom
}

/// The levels an LOD sends its node: those whose object is still its child
/// (`is_child[i]` non-zero; three.js keeps a level whose object was removed).
pub fn lod_sent_levels(is_child: &[u8]) -> Vec<u32> {
    (0..is_child.len() as u32)
        .filter(|&i| is_child[i as usize] != 0)
        .collect()
}

/// After a draw, each sent level's `visible`: what the node shows
/// (`shown[i]` 1), except where JS changed it since and has not sent it
/// (`pending[i]`), or past the levels the node knows — then `visible[i]`, the
/// JS value, stays. The node's choices come from the scene mirror's LOD list
/// (`mirror::Mirror::lods`), read back after every render.
pub fn lod_read_back(shown: &[u8], visible: &[u8], pending: &[u8]) -> Vec<bool> {
    (0..visible.len())
        .map(|i| match shown.get(i) {
            Some(&s) if pending[i] == 0 => s == 1,
            _ => visible[i] != 0,
        })
        .collect()
}

// ---- threers extensions ----

/// A `Particles` preset's options, each None when not given.
#[derive(Clone, Copy, Debug, Default)]
pub struct PresetOptions {
    pub radius: Option<f64>,
    /// `size`: [x, z] metres (8 × 8 when not given).
    pub size: Option<[f64; 2]>,
    pub height: Option<f64>,
    pub rate: Option<f64>,
    pub depth_per_second: Option<f64>,
    pub flow: Option<f64>,
    pub count: Option<f64>,
    pub wind: Vec3,
}

/// The `WebParticleSystem` constructor a preset calls and its arguments, the
/// emitter at the origin and every default filled in; None for `'custom'` or
/// a name that is no preset (an empty system with a point emitter).
pub fn particle_preset(preset: &str, o: &PresetOptions) -> Option<(&'static str, Vec<f64>)> {
    let [sx, sz] = o.size.unwrap_or([8.0, 8.0]);
    let [wx, wy, wz] = o.wind;
    let r = |d: f64| o.radius.unwrap_or(d);
    Some(match preset {
        "fire" => ("fire", vec![0.0, 0.0, 0.0, r(0.3)]),
        "smoke" => ("smoke", vec![0.0, 0.0, 0.0, r(0.25)]),
        "sparks" => ("sparks", vec![0.0, 0.0, 0.0]),
        "embers" => ("embers", vec![0.0, 0.0, 0.0, r(0.25)]),
        "heatHaze" => ("heatHaze", vec![0.0, 0.0, 0.0, r(0.25)]),
        "rain" => (
            "rain",
            vec![
                0.0,
                0.0,
                0.0,
                sx,
                sz,
                o.height.unwrap_or(6.0),
                o.rate.unwrap_or(4000.0),
                wx,
                wy,
                wz,
            ],
        ),
        "snowfall" => (
            "snowfall",
            vec![
                0.0,
                0.0,
                0.0,
                sx,
                sz,
                o.height.unwrap_or(5.0),
                o.rate.unwrap_or(4000.0),
                o.depth_per_second.unwrap_or(0.002),
                wx,
                wy,
                wz,
            ],
        ),
        "sandStream" => (
            "sandStream",
            vec![
                0.0,
                0.0,
                0.0,
                o.rate.unwrap_or(4000.0),
                o.flow.unwrap_or(0.001),
            ],
        ),
        "dust" => ("dust", vec![0.0, 0.0, 0.0, o.count.unwrap_or(120.0)]),
        "fountain" => ("fountain", vec![0.0, 0.0, 0.0, o.height.unwrap_or(1.5)]),
        _ => return None,
    })
}

/// `SoftBody` muscles: the body's edges (`[mid xyz, dir xyz]` per edge, as
/// `bodyEdges()` gives them) as (mid, dir) pairs for the weight and phase
/// callbacks.
pub fn soft_body_edges(edges: &[f32]) -> Vec<(Vec3, Vec3)> {
    edges
        .chunks_exact(6)
        .map(|e| {
            (
                [e[0] as f64, e[1] as f64, e[2] as f64],
                [e[3] as f64, e[4] as f64, e[5] as f64],
            )
        })
        .collect()
}

#[cfg(test)]
mod tests;
