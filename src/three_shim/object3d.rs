//! Object3D transforms and the scene mirror: TRS ↔ matrix, `updateMatrix`,
//! `updateMatrixWorld`/`updateWorldMatrix`, `lookAt`, the dirty flags, and the
//! diff that decides what `_SceneGraph` pushes to the wasm scene at each render.

use crate::three_shim::math::{
    m4_compose, m4_decompose, m4_extract_rotation, m4_invert, m4_look_at, m4_multiply,
    quat_conjugate, quat_from_axis_angle, quat_from_m4, quat_multiply, v3_apply_m4, v3_apply_quat,
    vec_add, vec_mul_scalar, vec_normalize, Mat4, Quat, Vec3,
};

// ---- the subtree pass: updateMatrixWorld / updateWorldMatrix ----

/// Doubles before the first node in a [`update_world_matrices`] buffer:
/// `[mode, force, has_parent, root, parent matrixWorld × 16]`. `mode` is 0
/// for `updateMatrixWorld(force)`, 1 for `updateWorldMatrix` (which never
/// clears `matrixWorldNeedsUpdate`). `root` is the index of the node the call
/// is on; the nodes before it are its ancestors (mode 1). The parent matrix
/// is the first node's parent's `matrixWorld`, when `has_parent` is 1.
pub const WORLD_HEADER: usize = 20;
/// Doubles per node: `[parent, flags, position × 3, quaternion × 4, scale × 3,
/// matrix × 16, matrixWorld × 16]`. `parent` is the index of an earlier node,
/// or -1 for the header's parent; it is not read up to `root`, where each node
/// is the previous one's child. As r165, a node past `root` is visited when
/// its parent was and it has `matrixWorldAutoUpdate` (or, mode 0, its parent
/// passes `force`), unless it has its own update method (then it is called);
/// a visited node recomposes `matrix` with
/// `matrixAutoUpdate` (else reads it), and writes `matrixWorld` in mode 1 or
/// when forced or marked (else its children read it).
pub const WORLD_STRIDE: usize = 44;
/// Offset of `matrix` in a node.
pub const WORLD_MATRIX: usize = 12;
/// Offset of `matrixWorld` in a node.
pub const WORLD_MATRIX_WORLD: usize = 28;
/// `flags` bit: `matrixAutoUpdate`.
pub const MATRIX_AUTO_UPDATE: u32 = 1;
/// `flags` bit: `matrixWorldAutoUpdate`.
pub const MATRIX_WORLD_AUTO_UPDATE: u32 = 2;
/// `flags` bit: `matrixWorldNeedsUpdate`, in and out.
pub const MATRIX_WORLD_NEEDS_UPDATE: u32 = 4;
/// `flags` bit, out: the `force` the node passes its children (for a child
/// the glue updates itself, as one with its own `updateMatrixWorld`).
pub const FORCE_CHILDREN: u32 = 8;

/// `flags` bit, out: `matrixWorld` was written (else the slots are as given,
/// which the glue may have left unfilled).
pub const MATRIX_WORLD_WRITTEN: u32 = 16;

/// `flags` bit, out: the node was visited (else nothing of it changed).
pub const VISITED: u32 = 32;

/// `flags` bit: the node has its own `updateMatrixWorld` (mode 0 calls it
/// instead of visiting it).
pub const OVERRIDES_UPDATE_MATRIX_WORLD: u32 = 64;

/// `flags` bit: the node has its own `updateWorldMatrix` (mode 1 calls it
/// instead of visiting it).
pub const OVERRIDES_UPDATE_WORLD_MATRIX: u32 = 128;

/// `flags` bit, out: `matrix` was composed (else the slots are as given,
/// which the glue leaves unfilled with `matrixAutoUpdate`).
pub const MATRIX_WRITTEN: u32 = 256;

/// `matrixWorld` = `a` × `matrix` in `node`'s slots: three.js
/// `multiplyMatrices` written out, in its order of terms, on the buffer
/// itself. The size-tuned wasm build leaves loops rolled and 16-double copies
/// out of line, which cost the subtree pass most of its time.
#[inline(always)]
fn world_into(a: &[f64], node: &mut [f64]) {
    let a = &a[..16];
    let (a11, a21, a31, a41, a12, a22, a32, a42) = (a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7]);
    let (a13, a23, a33, a43, a14, a24, a34, a44) =
        (a[8], a[9], a[10], a[11], a[12], a[13], a[14], a[15]);
    let (b, w) = node[WORLD_MATRIX..].split_at_mut(16);
    let w = &mut w[..16];
    for c in 0..4 {
        let (b1, b2, b3, b4) = (b[4 * c], b[4 * c + 1], b[4 * c + 2], b[4 * c + 3]);
        w[4 * c] = a11 * b1 + a12 * b2 + a13 * b3 + a14 * b4;
        w[4 * c + 1] = a21 * b1 + a22 * b2 + a23 * b3 + a24 * b4;
        w[4 * c + 2] = a31 * b1 + a32 * b2 + a33 * b3 + a34 * b4;
        w[4 * c + 3] = a41 * b1 + a42 * b2 + a43 * b3 + a44 * b4;
    }
}

/// `matrix` = compose(position, quaternion, scale) in `node`'s slots, as
/// [`m4_compose`] (three.js `Matrix4.compose`), on the buffer itself.
#[inline(always)]
fn compose_into(node: &mut [f64]) {
    let node = &mut node[..WORLD_MATRIX + 16];
    let (px, py, pz) = (node[2], node[3], node[4]);
    let (x, y, z, w) = (node[5], node[6], node[7], node[8]);
    let (sx, sy, sz) = (node[9], node[10], node[11]);
    let (x2, y2, z2) = (x + x, y + y, z + z);
    let (xx, xy, xz) = (x * x2, x * y2, x * z2);
    let (yy, yz, zz) = (y * y2, y * z2, z * z2);
    let (wx, wy, wz) = (w * x2, w * y2, w * z2);
    let m = &mut node[WORLD_MATRIX..];
    m[0] = (1.0 - (yy + zz)) * sx;
    m[1] = (xy + wz) * sx;
    m[2] = (xz - wy) * sx;
    m[3] = 0.0;
    m[4] = (xy - wz) * sy;
    m[5] = (1.0 - (xx + zz)) * sy;
    m[6] = (yz + wx) * sy;
    m[7] = 0.0;
    m[8] = (xz + wy) * sz;
    m[9] = (yz - wx) * sz;
    m[10] = (1.0 - (xx + yy)) * sz;
    m[11] = 0.0;
    m[12] = px;
    m[13] = py;
    m[14] = pz;
    m[15] = 1.0;
}

/// three.js r165 `Object3D.updateMatrixWorld(force)` over a subtree, or
/// `updateWorldMatrix(updateParents, updateChildren)` over an ancestor chain
/// and subtree, in one call: every visited node's `matrix` (when it updates
/// itself) and `matrixWorld`, laid out as [`WORLD_HEADER`] and
/// [`WORLD_STRIDE`] describe, each node after its parent.
///
/// A node past `root` with its own update method (its `OVERRIDES_*` bit for
/// the mode) is not visited: when three.js would call it, its index and the
/// `force` to pass it (0 or 1; mode 1 passes `(false, true)`) go into
/// `calls`, in node order, for the glue to call after the pass. Returns how
/// many; `calls` holds two doubles per node.
pub fn update_world_matrices(buf: &mut [f64], calls: &mut [f64]) -> usize {
    let (head, nodes) = buf.split_at_mut(WORLD_HEADER);
    let world_mode = head[0] != 0.0;
    let outer_force = head[1] != 0.0;
    let outer = (head[2] != 0.0).then_some(&head[4..20]);
    let root = head[3] as usize;
    let own = if world_mode {
        OVERRIDES_UPDATE_WORLD_MATRIX
    } else {
        OVERRIDES_UPDATE_MATRIX_WORLD
    };
    let mut called = 0;
    for i in 0..nodes.len() / WORLD_STRIDE {
        let (done, rest) = nodes.split_at_mut(i * WORLD_STRIDE);
        let node = &mut rest[..WORLD_STRIDE];
        // Up to `root` the nodes are a chain, each the previous one's child.
        let parent = if i <= root { i as f64 - 1.0 } else { node[0] };
        let (parent, parent_visited, force) = if parent < 0.0 {
            (outer, true, outer_force)
        } else {
            let p = &done[parent as usize * WORLD_STRIDE..];
            let f = p[1] as u32;
            (
                Some(&p[WORLD_MATRIX_WORLD..]),
                f & VISITED != 0,
                f & FORCE_CHILDREN != 0,
            )
        };
        let mut flags =
            node[1] as u32 & !(FORCE_CHILDREN | MATRIX_WORLD_WRITTEN | VISITED | MATRIX_WRITTEN);
        let reached = i <= root
            || parent_visited && (flags & MATRIX_WORLD_AUTO_UPDATE != 0 || !world_mode && force);
        if reached && i > root && flags & own != 0 {
            calls[2 * called] = i as f64;
            calls[2 * called + 1] = (!world_mode && force) as u32 as f64;
            called += 1;
        }
        if !reached || i > root && flags & own != 0 {
            node[1] = flags as f64;
            continue;
        }
        flags |= VISITED;
        if flags & MATRIX_AUTO_UPDATE != 0 {
            compose_into(node);
            flags |= MATRIX_WORLD_NEEDS_UPDATE | MATRIX_WRITTEN;
        }
        if world_mode || force || flags & MATRIX_WORLD_NEEDS_UPDATE != 0 {
            match parent {
                Some(pw) => world_into(pw, node),
                None => node.copy_within(WORLD_MATRIX..WORLD_MATRIX + 16, WORLD_MATRIX_WORLD),
            }
            flags |= MATRIX_WORLD_WRITTEN | FORCE_CHILDREN;
            if !world_mode {
                flags &= !MATRIX_WORLD_NEEDS_UPDATE;
            }
        }
        node[1] = flags as f64;
    }
    called
}

/// `updateWorldMatrix(true, …)`'s walk up, as r165: `flags` are the node's
/// ancestors' (parent first, node flag bits). It goes on through each with
/// `matrixWorldAutoUpdate`, and stops at one with its own `updateWorldMatrix`,
/// which the glue calls with `(true, false)` before the pass instead. Returns
/// how many ancestors the pass computes, and the index of the one to call.
pub fn world_ancestors(flags: &[f64]) -> (usize, Option<usize>) {
    for (i, &f) in flags.iter().enumerate() {
        let f = f as u32;
        if f & MATRIX_WORLD_AUTO_UPDATE == 0 {
            return (i, None);
        }
        if f & OVERRIDES_UPDATE_WORLD_MATRIX != 0 {
            return (i, Some(i));
        }
    }
    (flags.len(), None)
}

/// Whether the glue collects a node's children for [`update_world_matrices`]
/// (past the root, whose children it always collects): not under a node with
/// its own update method for the mode, which the pass calls instead of
/// visiting, and whose method then walks its own subtree.
pub fn world_descends(world_mode: bool, flags: u32) -> bool {
    let own = if world_mode {
        OVERRIDES_UPDATE_WORLD_MATRIX
    } else {
        OVERRIDES_UPDATE_MATRIX_WORLD
    };
    flags & own == 0
}

/// [`world_descends`] as the glue reads it, one entry per input flags value
/// (all below 256): where its loop over a node's children starts, 0 or
/// infinity (past any list, so none are collected).
pub fn world_child_starts(world_mode: bool) -> Vec<f64> {
    (0..256)
        .map(|f| {
            if world_descends(world_mode, f) {
                0.0
            } else {
                f64::INFINITY
            }
        })
        .collect()
}

/// Doubles a buffer for [`update_world_matrices`] over `nodes` nodes takes:
/// the header, the nodes, then two per node for the calls.
pub fn world_buffer_len(nodes: usize) -> usize {
    WORLD_HEADER + nodes * (WORLD_STRIDE + 2)
}

/// Nodes a buffer of `len` doubles holds, as [`world_buffer_len`] lays it out.
pub fn world_buffer_nodes(len: usize) -> usize {
    len.saturating_sub(WORLD_HEADER) / (WORLD_STRIDE + 2)
}

/// Nodes to hold when a buffer for `have` must take `need`: as it is when it
/// fits, else twice `need`, and never under 64, so a growing tree rarely
/// reallocates (which detaches the glue's view).
pub fn world_capacity(have: usize, need: usize) -> usize {
    let grown = if need > have { 2 * need } else { have };
    grown.max(64)
}

// ---- one object's transforms ----

/// `updateMatrix`: the local matrix from position, quaternion and scale.
pub fn update_matrix(position: Vec3, quaternion: Quat, scale: Vec3) -> Mat4 {
    m4_compose(position, quaternion, scale)
}

/// `applyMatrix4(m)`: `(matrix, position, quaternion, scale)` after it.
/// `matrix` is the object's own; with `matrix_auto_update` it is recomposed
/// from the TRS first, as three.js's `updateMatrix`.
pub fn apply_matrix4(
    m: &Mat4,
    matrix_auto_update: bool,
    matrix: &Mat4,
    position: Vec3,
    quaternion: Quat,
    scale: Vec3,
) -> (Mat4, Vec3, Quat, Vec3) {
    let local = if matrix_auto_update {
        update_matrix(position, quaternion, scale)
    } else {
        *matrix
    };
    let out = m4_multiply(m, &local);
    let (p, q, s) = m4_decompose(&out);
    (out, p, q, s)
}

/// `applyQuaternion(q)`: the object's quaternion premultiplied by `q`.
pub fn apply_quaternion(quaternion: Quat, q: Quat) -> Quat {
    quat_multiply(q, quaternion)
}

/// `rotateOnAxis(axis, angle)` (`rotateX`/`Y`/`Z` with the unit axes): a
/// rotation in object space.
pub fn rotate_on_axis(quaternion: Quat, axis: Vec3, angle: f64) -> Quat {
    quat_multiply(quaternion, quat_from_axis_angle(axis, angle))
}

/// `rotateOnWorldAxis(axis, angle)`: a rotation in the parent's space.
pub fn rotate_on_world_axis(quaternion: Quat, axis: Vec3, angle: f64) -> Quat {
    quat_multiply(quat_from_axis_angle(axis, angle), quaternion)
}

/// `translateOnAxis(axis, distance)` (`translateX`/`Y`/`Z`): the new position.
pub fn translate_on_axis(position: Vec3, quaternion: Quat, axis: Vec3, distance: f64) -> Vec3 {
    vec_add(
        position,
        vec_mul_scalar(v3_apply_quat(axis, quaternion), distance),
    )
}

/// `localToWorld(v)`, given the up-to-date `matrixWorld`.
pub fn local_to_world(v: Vec3, matrix_world: &Mat4) -> Vec3 {
    v3_apply_m4(v, matrix_world)
}

/// `worldToLocal(v)`, given the up-to-date `matrixWorld`.
pub fn world_to_local(v: Vec3, matrix_world: &Mat4) -> Vec3 {
    v3_apply_m4(v, &m4_invert(matrix_world))
}

/// `lookAt(target)`: the new quaternion. Cameras and lights (`invert`) turn
/// their -Z to the target, other objects their +Z; `parent_world` is the
/// parent's `matrixWorld`, whose rotation is divided out.
pub fn look_at(
    matrix_world: &Mat4,
    target: Vec3,
    up: Vec3,
    invert: bool,
    parent_world: Option<&Mat4>,
) -> Quat {
    let position = world_position(matrix_world);
    let m = if invert {
        m4_look_at(position, target, up)
    } else {
        m4_look_at(target, position, up)
    };
    let q = quat_from_m4(&m);
    match parent_world {
        Some(pw) => quat_multiply(quat_conjugate(quat_from_m4(&m4_extract_rotation(pw))), q),
        None => q,
    }
}

/// `attach(object)`'s matrix: the object's old world space (its parent's
/// `matrixWorld`, or none) into its new parent's local space.
pub fn attach_matrix(new_parent_world: &Mat4, old_parent_world: Option<&Mat4>) -> Mat4 {
    let m = m4_invert(new_parent_world);
    match old_parent_world {
        Some(ow) => m4_multiply(&m, ow),
        None => m,
    }
}

/// `getWorldPosition`.
pub fn world_position(matrix_world: &Mat4) -> Vec3 {
    [matrix_world[12], matrix_world[13], matrix_world[14]]
}

/// `getWorldQuaternion`.
pub fn world_quaternion(matrix_world: &Mat4) -> Quat {
    m4_decompose(matrix_world).1
}

/// `getWorldScale`.
pub fn world_scale(matrix_world: &Mat4) -> Vec3 {
    m4_decompose(matrix_world).2
}

/// `getWorldDirection`: the world +Z (a camera's glue negates it).
pub fn world_direction(matrix_world: &Mat4) -> Vec3 {
    vec_normalize([matrix_world[8], matrix_world[9], matrix_world[10]])
}

// ---- Layers ----

/// ECMAScript ToInt32, as `x | 0`.
fn to_int32(x: f64) -> i32 {
    if !x.is_finite() {
        return 0;
    }
    (x.trunc().rem_euclid(4294967296.0) as u64 as u32) as i32
}

/// `1 << channel`, as JavaScript shifts (the channel mod 32).
pub fn layer_bit(channel: f64) -> i32 {
    1i32.wrapping_shl(to_int32(channel) as u32 & 31)
}

/// `Layers.set(channel)`: the new mask, unsigned as three.js's `>>> 0`.
pub fn layers_set(channel: f64) -> f64 {
    layer_bit(channel) as u32 as f64
}

/// `Layers.enable(channel)`. Masks are JavaScript numbers, read as int32.
pub fn layers_enable(mask: f64, channel: f64) -> f64 {
    (to_int32(mask) | layer_bit(channel)) as f64
}

/// `Layers.toggle(channel)`.
pub fn layers_toggle(mask: f64, channel: f64) -> f64 {
    (to_int32(mask) ^ layer_bit(channel)) as f64
}

/// `Layers.disable(channel)`.
pub fn layers_disable(mask: f64, channel: f64) -> f64 {
    (to_int32(mask) & !layer_bit(channel)) as f64
}

/// `Layers.test(layers)`.
pub fn layers_test(mask: f64, other: f64) -> bool {
    to_int32(mask) & to_int32(other) != 0
}

/// `Layers.isEnabled(channel)`.
pub fn layers_is_enabled(mask: f64, channel: f64) -> bool {
    to_int32(mask) & layer_bit(channel) != 0
}

#[cfg(test)]
mod fixtures;

/// Each transform kernel against three.js r165 (`fixtures`, from
/// web/scripts/gen-object3d-fixtures.mjs).
#[cfg(test)]
mod transform_tests {
    use super::fixtures::*;
    use super::*;

    fn close(what: &str, got: &[f64], want: &[f64]) {
        assert_eq!(got.len(), want.len(), "{what}: length");
        for (i, (g, w)) in got.iter().zip(want).enumerate() {
            assert!(
                (g - w).abs() <= 1e-12 * w.abs().max(1.0),
                "{what}[{i}]: {g} vs three.js {w}"
            );
        }
    }
    fn a<const N: usize>(s: &[f64], at: usize) -> [f64; N] {
        s[at..at + N].try_into().unwrap()
    }
    fn trs((m, p, q, s): (Mat4, Vec3, Quat, Vec3)) -> Vec<f64> {
        [&m[..], &p, &q, &s].concat()
    }

    /// Per node: matrix, matrixWorld and matrixWorldNeedsUpdate, as three.js
    /// left them.
    fn subtree(what: &str, [input, want]: [&[f64]; 2]) {
        let mut buf = input.to_vec();
        let mut calls = vec![0.0; 2 * buf.len() / WORLD_STRIDE];
        assert_eq!(
            update_world_matrices(&mut buf, &mut calls),
            0,
            "{what}: nothing to call"
        );
        let got: Vec<f64> = buf[WORLD_HEADER..]
            .chunks(WORLD_STRIDE)
            .flat_map(|n| {
                let needs = (n[1] as u32 & MATRIX_WORLD_NEEDS_UPDATE != 0) as u32 as f64;
                n[WORLD_MATRIX..WORLD_MATRIX + 32]
                    .iter()
                    .copied()
                    .chain([needs])
            })
            .collect();
        close(what, &got, want);
    }

    #[test]
    fn update_matrix_world_skips_clean_nodes_unforced() {
        subtree("updateMatrixWorld(false)", UMW_UNFORCED);
    }

    #[test]
    fn update_matrix_world_forced() {
        subtree("updateMatrixWorld(true)", UMW_FORCED);
    }

    #[test]
    fn update_world_matrix_over_parents_and_children() {
        subtree("updateWorldMatrix(true, true)", UWM);
    }

    /// Nodes with their own update method are left to the glue with the
    /// force three.js would pass them, and their subtrees are not visited;
    /// the walk up stops at one, or at a node without matrixWorldAutoUpdate.
    #[test]
    fn overriding_nodes_are_called_not_visited() {
        let pass = |mode: f64, force: f64, nodes: &[(f64, u32)]| {
            let mut buf = vec![0.0; WORLD_HEADER + nodes.len() * WORLD_STRIDE];
            buf[..4].copy_from_slice(&[mode, force, 0.0, 0.0]);
            for (i, &(parent, flags)) in nodes.iter().enumerate() {
                let n = &mut buf[WORLD_HEADER + i * WORLD_STRIDE..];
                n[0] = parent;
                n[1] = flags as f64;
                n[8] = 1.0;
                n[9..12].fill(1.0);
            }
            let mut calls = vec![0.0; 2 * nodes.len()];
            let k = update_world_matrices(&mut buf, &mut calls);
            let visited: Vec<bool> = (0..nodes.len())
                .map(|i| buf[WORLD_HEADER + i * WORLD_STRIDE + 1] as u32 & VISITED != 0)
                .collect();
            (calls[..2 * k].to_vec(), visited)
        };
        let (auto, world) = (MATRIX_AUTO_UPDATE, MATRIX_WORLD_AUTO_UPDATE);
        let (umw, uwm) = (OVERRIDES_UPDATE_MATRIX_WORLD, OVERRIDES_UPDATE_WORLD_MATRIX);
        // root; 1 overrides both, without matrixWorldAutoUpdate; 2 plain; 3
        // under 1; 4 overrides both, under 2.
        let tree = [
            (-1.0, auto | world),
            (0.0, auto | umw | uwm),
            (0.0, auto | world),
            (1.0, auto | world),
            (2.0, auto | world | umw | uwm),
        ];
        // The root recomposes, so it forces its children: 1 is called too.
        assert_eq!(
            pass(0.0, 0.0, &tree),
            (
                vec![1.0, 1.0, 4.0, 1.0],
                vec![true, false, true, false, false]
            )
        );
        // Mode 1 skips 1 for its matrixWorldAutoUpdate and never forces.
        assert_eq!(
            pass(1.0, 0.0, &tree),
            (vec![4.0, 0.0], vec![true, false, true, false, false])
        );
        // Only the mode's own method counts.
        let only_uwm = [(-1.0, auto | world), (0.0, auto | world | uwm)];
        assert_eq!(pass(0.0, 0.0, &only_uwm), (vec![], vec![true, true]));

        let f =
            |flags: &[u32]| world_ancestors(&flags.iter().map(|&f| f as f64).collect::<Vec<_>>());
        assert_eq!(f(&[world, world]), (2, None));
        assert_eq!(f(&[world, 0, world]), (1, None));
        assert_eq!(f(&[world, world | uwm, world]), (1, Some(1)));
        assert_eq!(f(&[world | umw]), (1, None));
        assert_eq!(f(&[uwm]), (0, None));

        assert_eq!(world_capacity(0, 0), 64);
        assert_eq!(world_capacity(64, 10), 64);
        assert_eq!(world_capacity(64, 100), 200);
        assert_eq!(world_buffer_nodes(world_buffer_len(200)), 200);
    }

    /// The glue stops collecting at a node with the mode's own update method,
    /// whose subtree the pass would not visit anyway.
    #[test]
    fn collection_stops_at_overriding_nodes() {
        let (umw, uwm) = (OVERRIDES_UPDATE_MATRIX_WORLD, OVERRIDES_UPDATE_WORLD_MATRIX);
        let plain = MATRIX_AUTO_UPDATE | MATRIX_WORLD_AUTO_UPDATE | MATRIX_WORLD_NEEDS_UPDATE;
        assert!(world_descends(false, plain) && world_descends(true, plain));
        assert!(!world_descends(false, plain | umw) && world_descends(true, plain | umw));
        assert!(world_descends(false, plain | uwm) && !world_descends(true, plain | uwm));
        for mode in [false, true] {
            let starts = world_child_starts(mode);
            assert_eq!(starts.len(), 256);
            for f in 0..256 {
                assert_eq!(
                    starts[f as usize] == 0.0,
                    world_descends(mode, f),
                    "mode {mode} flags {f}"
                );
            }
            assert!(starts[(umw | uwm) as usize].is_infinite());
        }
    }

    #[test]
    fn apply_matrix4_recomposes_or_keeps_the_matrix() {
        for (what, [i, want], auto) in [
            ("auto", APPLY_MATRIX4_AUTO, true),
            ("manual", APPLY_MATRIX4_MANUAL, false),
        ] {
            let got = apply_matrix4(&a(i, 0), auto, &a(i, 16), a(i, 32), a(i, 35), a(i, 39));
            close(what, &trs(got), want);
        }
    }

    #[test]
    fn rotations_and_translation() {
        let [i, want] = APPLY_QUATERNION;
        close("applyQuaternion", &apply_quaternion(a(i, 0), a(i, 4)), want);
        let [i, want] = ROTATE_ON_AXIS;
        close(
            "rotateOnAxis",
            &rotate_on_axis(a(i, 0), a(i, 4), i[7]),
            want,
        );
        let [i, want] = ROTATE_ON_WORLD_AXIS;
        close(
            "rotateOnWorldAxis",
            &rotate_on_world_axis(a(i, 0), a(i, 4), i[7]),
            want,
        );
        let [i, want] = ROTATE_Y;
        close(
            "rotateY",
            &rotate_on_axis(a(i, 0), [0.0, 1.0, 0.0], i[4]),
            want,
        );
        let [i, want] = TRANSLATE_ON_AXIS;
        close(
            "translateOnAxis",
            &translate_on_axis(a(i, 0), a(i, 3), a(i, 7), i[10]),
            want,
        );
    }

    #[test]
    fn local_world_and_world_decomposition() {
        let [i, to_world, to_local] = LOCAL_WORLD;
        close("localToWorld", &local_to_world(a(i, 0), &a(i, 3)), to_world);
        close("worldToLocal", &world_to_local(a(i, 0), &a(i, 3)), to_local);
        let [w, q, s, d, p] = WORLD_DECOMPOSE;
        let w: Mat4 = a(w, 0);
        close("getWorldQuaternion", &world_quaternion(&w), q);
        close("getWorldScale", &world_scale(&w), s);
        close("getWorldDirection", &world_direction(&w), d);
        close("getWorldPosition", &world_position(&w), p);
    }

    #[test]
    fn look_at_inverts_for_cameras_under_a_rotated_parent() {
        for (what, [i, want], invert) in [
            ("object", LOOK_AT_OBJECT, false),
            ("camera", LOOK_AT_CAMERA, true),
        ] {
            let parent: Mat4 = a(i, 22);
            close(
                what,
                &look_at(&a(i, 0), a(i, 16), a(i, 19), invert, Some(&parent)),
                want,
            );
        }
    }

    #[test]
    fn attach_keeps_the_world_transform() {
        let [i, want] = ATTACH;
        let old: Mat4 = a(i, 16);
        let m = attach_matrix(&a(i, 0), Some(&old));
        let (_, p, q, s) = apply_matrix4(&m, true, &a(i, 32), a(i, 48), a(i, 51), a(i, 55));
        // attach ends with updateWorldMatrix, which recomposes the matrix.
        close("attach", &trs((update_matrix(p, q, s), p, q, s)), want);
    }

    #[test]
    fn layers_bit_ops_match_javascript() {
        for r in LAYERS[0].chunks(7) {
            let (mask, ch) = (r[0], r[1]);
            let got = [
                layers_set(ch),
                layers_enable(mask, ch),
                layers_toggle(mask, ch),
                layers_disable(mask, ch),
                layers_is_enabled(mask, ch) as u32 as f64,
            ];
            assert_eq!(got, r[2..], "mask {mask}, channel {ch}");
        }
        assert!(layers_test(5.0, 4.0) && !layers_test(5.0, 2.0));
    }
}
pub mod kinds;

pub mod json;
pub mod mirror;
