//! Bindings for `crate::three_shim::object3d`: thin wrappers, numbers through
//! `super::shim_abi::scratch()` where a kernel takes or returns more than a few.

use super::shim_abi::{scratch, SCRATCH_LEN};
use crate::three_shim::math::Mat4;
use crate::three_shim::object3d as o3d;
use wasm_bindgen::prelude::*;

// ---- transforms ----
//
// Slots are doubles from the start of the scratch buffer; each binding lists
// its inputs, and its result replaces them from slot 0. A matrix is 16 slots,
// a quaternion 4, a vector 3.

fn rd<const N: usize>(o: usize) -> [f64; N] {
    const { assert!(N <= SCRATCH_LEN) };
    scratch()[o..o + N].try_into().unwrap()
}

fn out(at: usize, v: &[f64]) {
    scratch()[at..at + v.len()].copy_from_slice(v);
}

fn out_trs((m, p, q, s): (Mat4, [f64; 3], [f64; 4], [f64; 3])) {
    out(0, &m);
    out(16, &p);
    out(19, &q);
    out(23, &s);
}

/// The buffer `object3dUpdateWorldMatrices` works on.
struct WorldBuf(std::cell::UnsafeCell<Vec<f64>>);
// Only the shim's glue calls in, on one thread, as `shim_abi`'s scratch.
unsafe impl Sync for WorldBuf {}
static WORLD_BUF: WorldBuf = WorldBuf(std::cell::UnsafeCell::new(Vec::new()));

/// The buffer `object3dUpdateWorldMatrices` works on, grown (as
/// `three_shim::object3d::world_capacity` decides) to hold at least `nodes`
/// nodes: its byte offset in wasm memory, for the glue to view and fill.
/// Growing may grow memory, which detaches views taken before.
#[wasm_bindgen(js_name = object3dWorldBuffer)]
pub fn object3d_world_buffer(nodes: u32) -> u32 {
    let buf = unsafe { &mut *WORLD_BUF.0.get() };
    let cap = o3d::world_capacity(o3d::world_buffer_nodes(buf.len()), nodes as usize);
    let len = o3d::world_buffer_len(cap);
    if buf.len() < len {
        buf.resize(len, 0.0);
    }
    buf.as_ptr() as u32
}

/// Nodes `object3dWorldBuffer`'s buffer holds now.
#[wasm_bindgen(js_name = object3dWorldCapacity)]
pub fn object3d_world_capacity() -> u32 {
    o3d::world_buffer_nodes(unsafe { &*WORLD_BUF.0.get() }.len()) as u32
}

/// Doubles in `object3dWorldBuffer`'s buffer, for the glue's view.
#[wasm_bindgen(js_name = object3dWorldLength)]
pub fn object3d_world_length() -> u32 {
    unsafe { &*WORLD_BUF.0.get() }.len() as u32
}

/// `updateWorldMatrix(true, …)`'s walk up from a node: the buffer's first `n`
/// doubles are its ancestors' flags, parent first. Writes how many ancestors
/// the pass computes at 0, and the index of the one the glue calls first
/// (`updateWorldMatrix(true, false)`; -1: none) at 1.
#[wasm_bindgen(js_name = object3dWorldAncestors)]
pub fn object3d_world_ancestors(n: u32) {
    let buf = unsafe { &mut *WORLD_BUF.0.get() };
    if buf.len() < 2 {
        buf.resize(2, 0.0);
    }
    let n = (n as usize).min(buf.len());
    let (keep, call) = o3d::world_ancestors(&buf[..n]);
    buf[0] = keep as f64;
    buf[1] = call.map_or(-1.0, |i| i as f64);
}

/// `three_shim::object3d::world_child_starts` for `updateMatrixWorld` (mode
/// 0) or `updateWorldMatrix` (mode 1): by a node's flags, where the glue's
/// loop over its children starts.
#[wasm_bindgen(js_name = object3dWorldChildStarts)]
pub fn object3d_world_child_starts(mode: u32) -> Vec<f64> {
    o3d::world_child_starts(mode != 0)
}

/// `updateMatrixWorld` / `updateWorldMatrix` over the `nodes` nodes the glue
/// collected, in place in `object3dWorldBuffer`, laid out as
/// `three_shim::object3d::WORLD_HEADER` and `WORLD_STRIDE` describe. Returns
/// how many nodes the glue calls after (their own update methods): pairs of
/// node index and force right after the nodes.
#[wasm_bindgen(js_name = object3dUpdateWorldMatrices)]
pub fn object3d_update_world_matrices(nodes: u32) -> u32 {
    let buf = unsafe { &mut *WORLD_BUF.0.get() };
    let n = (nodes as usize).min(o3d::world_buffer_nodes(buf.len()));
    let (pass, calls) = buf.split_at_mut(o3d::WORLD_HEADER + n * o3d::WORLD_STRIDE);
    o3d::update_world_matrices(pass, &mut calls[..2 * n]) as u32
}

/// `applyMatrix4`: the object's matrix 0, position 16, quaternion 19, scale
/// 23, and `m` 26 → the object's matrix, position, quaternion and scale at
/// the same slots.
#[wasm_bindgen(js_name = object3dApplyMatrix4)]
pub fn object3d_apply_matrix4(matrix_auto_update: bool) {
    out_trs(o3d::apply_matrix4(
        &rd(26),
        matrix_auto_update,
        &rd(0),
        rd(16),
        rd(19),
        rd(23),
    ));
}

/// `attach`'s re-parenting, then `applyMatrix4` with it: the object as in
/// `object3dApplyMatrix4`, its new parent's matrixWorld 26 and its old
/// parent's 42 (with `has_old_parent`) → as `object3dApplyMatrix4`.
#[wasm_bindgen(js_name = object3dAttach)]
pub fn object3d_attach(has_old_parent: bool, matrix_auto_update: bool) {
    let old: Mat4 = rd(42);
    let m = o3d::attach_matrix(&rd(26), has_old_parent.then_some(&old));
    out_trs(o3d::apply_matrix4(
        &m,
        matrix_auto_update,
        &rd(0),
        rd(16),
        rd(19),
        rd(23),
    ));
}

/// `applyQuaternion`: quaternion 0, q 4 → quaternion 0.
#[wasm_bindgen(js_name = object3dApplyQuaternion)]
pub fn object3d_apply_quaternion() {
    out(0, &o3d::apply_quaternion(rd(0), rd(4)));
}

/// `rotateOnAxis`: quaternion 0, axis 4 → quaternion 0.
#[wasm_bindgen(js_name = object3dRotateOnAxis)]
pub fn object3d_rotate_on_axis(angle: f64) {
    out(0, &o3d::rotate_on_axis(rd(0), rd(4), angle));
}

/// `rotateOnWorldAxis`: quaternion 0, axis 4 → quaternion 0.
#[wasm_bindgen(js_name = object3dRotateOnWorldAxis)]
pub fn object3d_rotate_on_world_axis(angle: f64) {
    out(0, &o3d::rotate_on_world_axis(rd(0), rd(4), angle));
}

/// `translateOnAxis`: position 0, quaternion 3, axis 7 → position 0.
#[wasm_bindgen(js_name = object3dTranslateOnAxis)]
pub fn object3d_translate_on_axis(distance: f64) {
    out(0, &o3d::translate_on_axis(rd(0), rd(3), rd(7), distance));
}

/// `localToWorld`: vector 0, matrixWorld 3 → vector 0.
#[wasm_bindgen(js_name = object3dLocalToWorld)]
pub fn object3d_local_to_world() {
    out(0, &o3d::local_to_world(rd(0), &rd(3)));
}

/// `worldToLocal`: vector 0, matrixWorld 3 → vector 0.
#[wasm_bindgen(js_name = object3dWorldToLocal)]
pub fn object3d_world_to_local() {
    out(0, &o3d::world_to_local(rd(0), &rd(3)));
}

/// `lookAt`: matrixWorld 0, target 16, up 19, parent's matrixWorld 22 (with
/// `has_parent`) → quaternion 0. `invert` for cameras and lights.
#[wasm_bindgen(js_name = object3dLookAt)]
pub fn object3d_look_at(invert: bool, has_parent: bool) {
    let parent: Mat4 = rd(22);
    out(
        0,
        &o3d::look_at(
            &rd(0),
            rd(16),
            rd(19),
            invert,
            has_parent.then_some(&parent),
        ),
    );
}

/// `getWorldQuaternion`: matrixWorld 0 → quaternion 0.
#[wasm_bindgen(js_name = object3dWorldQuaternion)]
pub fn object3d_world_quaternion() {
    out(0, &o3d::world_quaternion(&rd(0)));
}

/// `getWorldScale`: matrixWorld 0 → scale 0.
#[wasm_bindgen(js_name = object3dWorldScale)]
pub fn object3d_world_scale() {
    out(0, &o3d::world_scale(&rd(0)));
}

/// `getWorldDirection`: matrixWorld 0 → direction 0.
#[wasm_bindgen(js_name = object3dWorldDirection)]
pub fn object3d_world_direction() {
    out(0, &o3d::world_direction(&rd(0)));
}

#[wasm_bindgen(js_name = layersSet)]
pub fn layers_set(channel: f64) -> f64 {
    o3d::layers_set(channel)
}

#[wasm_bindgen(js_name = layersEnable)]
pub fn layers_enable(mask: f64, channel: f64) -> f64 {
    o3d::layers_enable(mask, channel)
}

#[wasm_bindgen(js_name = layersToggle)]
pub fn layers_toggle(mask: f64, channel: f64) -> f64 {
    o3d::layers_toggle(mask, channel)
}

#[wasm_bindgen(js_name = layersDisable)]
pub fn layers_disable(mask: f64, channel: f64) -> f64 {
    o3d::layers_disable(mask, channel)
}

#[wasm_bindgen(js_name = layersTest)]
pub fn layers_test(mask: f64, other: f64) -> bool {
    o3d::layers_test(mask, other)
}

#[wasm_bindgen(js_name = layersIsEnabled)]
pub fn layers_is_enabled(mask: f64, channel: f64) -> bool {
    o3d::layers_is_enabled(mask, channel)
}

/// `Object3D.toJSON`: the keys of `object` to write, in order, for the facts
/// in `three_shim::object3d::json::fact` order.
#[wasm_bindgen(js_name = object3dJsonKeys)]
pub fn object3d_json_keys(facts: &[f64]) -> Vec<String> {
    o3d::json::object_keys(facts)
        .into_iter()
        .map(String::from)
        .collect()
}

/// `Object3D.toJSON`: the library sections a root call collects into.
#[wasm_bindgen(js_name = object3dJsonLibraries)]
pub fn object3d_json_libraries() -> Vec<String> {
    o3d::json::LIBRARIES.iter().map(|k| k.to_string()).collect()
}

/// `Object3D.toJSON`: the root's sections with entries (`counts` in
/// `object3dJsonLibraries` order).
#[wasm_bindgen(js_name = object3dJsonLibraryKeys)]
pub fn object3d_json_library_keys(counts: &[f64]) -> Vec<String> {
    o3d::json::library_keys(counts)
        .into_iter()
        .map(String::from)
        .collect()
}

/// `Object3D.toJSON`: the root's `metadata` as `[version, generator]`.
#[wasm_bindgen(js_name = object3dJsonMetadata)]
pub fn object3d_json_metadata() -> js_sys::Array {
    js_sys::Array::of2(&o3d::json::VERSION.into(), &o3d::json::GENERATOR.into())
}

use super::{WebObjectHandle, WebScene};
use crate::three_shim::object3d::mirror::{self, Mirror};

thread_local! {
    /// The last graph number handed out (0 stands for no graph).
    static GRAPHS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

fn node_ids(list: &[f64]) -> Vec<u64> {
    list.iter().map(|&id| id as u64).collect()
}

fn numbers(list: Vec<u64>) -> Vec<f64> {
    list.into_iter().map(|id| id as f64).collect()
}

fn node(id: u64) -> Option<WebObjectHandle> {
    super::object_id_from_f64(id as f64).map(|id| WebObjectHandle { id })
}

/// A `_SceneGraph`'s side in Rust (`three_shim::object3d::mirror::Mirror`):
/// it decides what each sync pushes to the graph's `WebScene`, which every
/// call that pushes takes.
#[wasm_bindgen]
pub struct WebSceneMirror {
    m: Mirror,
    graph: u32,
}

#[wasm_bindgen]
impl WebSceneMirror {
    /// The mirror of a graph whose root node is `root`; `scene` for a Scene's.
    #[wasm_bindgen(constructor)]
    pub fn new(root: f64, scene: bool) -> WebSceneMirror {
        let graph = GRAPHS.with(|g| {
            g.set(g.get() + 1);
            g.get()
        });
        WebSceneMirror {
            m: Mirror::new(root as u64, scene),
            graph,
        }
    }

    /// This graph's number, for `queuePlan`.
    #[wasm_bindgen(getter, js_name = graphId)]
    pub fn graph_id(&self) -> u32 {
        self.graph
    }

    pub fn forget(&mut self, id: f64) {
        self.m.forget(id as u64);
    }

    /// Link `children` under `parent` in `w`; returns the ones linked anew.
    #[wasm_bindgen(js_name = setChildren)]
    pub fn set_children(
        &mut self,
        w: &mut WebScene,
        parent: &WebObjectHandle,
        children: Vec<f64>,
    ) -> Vec<f64> {
        let fresh = self.m.set_children(
            super::object_id_to_f64(parent.id) as u64,
            &node_ids(&children),
        );
        w.set_children(parent, children);
        numbers(fresh)
    }

    pub fn subtree(&self, id: f64) -> Vec<f64> {
        numbers(self.m.subtree(id as u64))
    }

    #[wasm_bindgen(js_name = setPolled)]
    pub fn set_polled(&mut self, id: f64, on: bool) {
        self.m.set_polled(id as u64, on);
    }

    pub fn polled(&self) -> Vec<f64> {
        numbers(self.m.polled())
    }

    #[wasm_bindgen(js_name = pollList)]
    pub fn poll_list(&mut self) -> Vec<f64> {
        numbers(self.m.poll_list())
    }

    #[wasm_bindgen(js_name = addDetached)]
    pub fn add_detached(&mut self, id: f64) -> Vec<f64> {
        numbers(self.m.add_detached(id as u64))
    }

    /// `alive[i]` non-zero for each still-parentless root `addDetached`
    /// returned; links those under `w`'s root.
    #[wasm_bindgen(js_name = keepDetached)]
    pub fn keep_detached(&mut self, w: &mut WebScene, alive: Vec<f64>) {
        let alive: Vec<bool> = alive.iter().map(|&a| a != 0.0).collect();
        let kept = numbers(self.m.keep_detached(&alive));
        let root = w.root_handle();
        w.set_children(&root, kept);
    }

    #[wasm_bindgen(js_name = detachedIds)]
    pub fn detached_ids(&self) -> Vec<f64> {
        self.m.detached().iter().map(|&id| id as f64).collect()
    }

    #[wasm_bindgen(js_name = addLod)]
    pub fn add_lod(&mut self, id: f64) {
        self.m.add_lod(id as u64);
    }

    pub fn lods(&self) -> Vec<f64> {
        self.m.lods().iter().map(|&id| id as f64).collect()
    }

    #[wasm_bindgen(js_name = markRemoved)]
    pub fn mark_removed(&mut self, id: f64) {
        self.m.mark_removed(id as u64);
    }

    #[wasm_bindgen(js_name = removedIds)]
    pub fn removed_ids(&self) -> Vec<f64> {
        self.m.removed().iter().map(|&id| id as f64).collect()
    }

    /// Delete from `w` the nodes of the removed objects still out
    /// (`still_out[i]` non-zero for `removedIds()[i]`); returns their ids.
    #[wasm_bindgen(js_name = dropRemoved)]
    pub fn drop_removed(&mut self, w: &mut WebScene, still_out: Vec<f64>) -> Vec<f64> {
        let still_out: Vec<bool> = still_out.iter().map(|&a| a != 0.0).collect();
        let gone = self.m.drop_removed(&still_out);
        for h in gone.iter().filter_map(|&id| node(id)) {
            if w.has_node(&h) {
                w.delete_node(&h);
            }
        }
        numbers(gone)
    }

    /// `graphs[i]`: the `graphId` of the graph queued object `i`'s root is in
    /// (0 for none). The indices to take off the queue (see
    /// `mirror::queue_split`).
    #[wasm_bindgen(js_name = queueDrops)]
    pub fn queue_drops(&self, graphs: Vec<u32>) -> Vec<u32> {
        mirror::queue_split(self.graph, &graphs).0
    }

    /// As `queueDrops`: the indices to sync here, in queue order.
    #[wasm_bindgen(js_name = queueSyncs)]
    pub fn queue_syncs(&self, graphs: Vec<u32>) -> Vec<u32> {
        mirror::queue_split(self.graph, &graphs).1
    }

    /// Objects `ids` of a subtree with their dirty flags and whether they
    /// are polled: records polling for the clean ones, returns the indices
    /// of the dirty ones to sync.
    #[wasm_bindgen(js_name = catchUp)]
    pub fn catch_up(&mut self, ids: Vec<f64>, dirty: Vec<u32>, polled: Vec<u8>) -> Vec<u32> {
        let polled: Vec<bool> = polled.iter().map(|&p| p != 0).collect();
        self.m.catch_up(&node_ids(&ids), &dirty, &polled)
    }

    /// Push the visibility, layers and draw state `flags` name to `node`.
    #[allow(clippy::too_many_arguments)]
    #[wasm_bindgen(js_name = pushState)]
    pub fn push_state(
        &self,
        w: &mut WebScene,
        node: &WebObjectHandle,
        flags: u32,
        visible: bool,
        layers: u32,
        render_order: f64,
        cast_shadow: bool,
        receive_shadow: bool,
        upload_priority: i32,
    ) {
        if flags & mirror::D_VISIBLE != 0 {
            w.set_visible(node, visible);
        }
        if flags & mirror::D_LAYERS != 0 {
            w.set_layers_mask(node, layers);
        }
        if flags & mirror::D_DRAW != 0 {
            w.set_render_order(node, mirror::render_order(render_order));
            w.set_object_cast_shadow(node, cast_shadow);
            w.set_object_receive_shadow(node, receive_shadow);
            w.set_upload_priority(node, upload_priority);
        }
    }

    /// Push `influences` to `node` when there are some or some were sent;
    /// returns whether the node has influences now.
    #[wasm_bindgen(js_name = pushMorph)]
    pub fn push_morph(
        &self,
        w: &mut WebScene,
        node: &WebObjectHandle,
        influences: Vec<f32>,
        sent: bool,
    ) -> bool {
        if let Some(list) = mirror::morph_push(&influences, sent) {
            w.set_morph_target_influences(node, list.to_vec());
        }
        !influences.is_empty()
    }
}

/// `mirror::same_numbers`, for the polled comparisons.
#[wasm_bindgen(js_name = shimSameNumbers)]
pub fn shim_same_numbers(a: Option<Vec<f64>>, b: Vec<f64>, n: usize) -> bool {
    mirror::same_numbers(a.as_deref(), &b, n)
}

/// `mirror::changed_slots`, for a material's compared colours and vectors.
#[wasm_bindgen(js_name = shimChangedSlots)]
pub fn shim_changed_slots(cached: Vec<f64>, now: Vec<f64>, stride: usize) -> Vec<u32> {
    mirror::changed_slots(&cached, &now, stride)
}

/// The indices of the non-zero `flags`, in order.
#[wasm_bindgen(js_name = shimFlagged)]
pub fn shim_flagged(flags: Vec<u32>) -> Vec<u32> {
    mirror::flagged(&flags)
}

// ---- object kinds (`crate::three_shim::object3d::kinds`) ----
//
// Lists of matrices pass as packed `Float64Array`s (16 doubles each), bone
// presence and visibility as `Uint8Array`s of 0 / 1.

mod kind_bindings {
    use super::super::shim_abi::scratch;
    use crate::three_shim::bounds::{Box3, Sphere};
    use crate::three_shim::object3d::kinds::*;
    use wasm_bindgen::prelude::*;

    fn m4(s: &[f64], at: usize) -> [f64; 16] {
        s[at..at + 16].try_into().unwrap()
    }

    /// A packed list as an Array of `Float64Array`s of `n` each, for the glue
    /// to copy item by item without offsets.
    fn rows(flat: &[f64], n: usize) -> js_sys::Array {
        flat.chunks_exact(n)
            .map(|r| JsValue::from(js_sys::Float64Array::from(r)))
            .collect()
    }

    /// `Skeleton.calculateInverses` / `pose`: each matrix inverted, the
    /// identity where `present` is 0.
    #[wasm_bindgen(js_name = shimSkeletonInvertAll)]
    pub fn shim_skeleton_invert_all(matrices: &[f64], present: &[u8]) -> js_sys::Array {
        rows(&invert_all(matrices, present), 16)
    }

    /// `Skeleton.pose`'s local matrices: per bone a `Float64Array` of 26
    /// (matrix 0, position 16, quaternion 19, scale 23).
    #[wasm_bindgen(js_name = shimSkeletonLocals)]
    pub fn shim_skeleton_locals(
        worlds: &[f64],
        parent_worlds: &[f64],
        has_parent: &[u8],
    ) -> js_sys::Array {
        rows(
            &skeleton_locals(worlds, parent_worlds, has_parent),
            POSED_BONE,
        )
    }

    /// `Skeleton.update`'s `boneMatrices`.
    #[wasm_bindgen(js_name = shimSkeletonBoneMatrices)]
    pub fn shim_skeleton_bone_matrices(worlds: &[f64], inverses: &[f64]) -> Vec<f64> {
        bone_matrices(worlds, inverses)
    }

    /// `SkinnedMesh.normalizeSkinWeights`, in place.
    #[wasm_bindgen(js_name = shimSkinNormalizeWeights)]
    pub fn shim_skin_normalize_weights(array: &mut [f64], item_size: u32, count: u32) {
        normalize_skin_weights(array, item_size as usize, count as usize)
    }

    /// `SkinnedMesh.updateMatrixWorld`'s `bindMatrixInverse` for `mode`.
    /// Slots: matrixWorld 0..16, bindMatrix 16..32 → the inverse at 0; false
    /// (nothing written) for a mode three.js does not know.
    #[wasm_bindgen(js_name = shimSkinBindInverse)]
    pub fn shim_skin_bind_inverse(mode: &str) -> bool {
        let s = scratch();
        let Some(inverse) = bind_matrix_inverse(mode, &m4(s, 0), &m4(s, 16)) else {
            return false;
        };
        s[..16].copy_from_slice(&inverse);
        true
    }

    /// `SkinnedMesh.applyBoneTransform`. Slots: the vector 0..3, bindMatrix
    /// 3..19, bindMatrixInverse 19..35, the skin weights 35..39 and indices
    /// 39..43 → the vector at 0. `worlds` and `inverses`: every bone's
    /// matrixWorld and inverse, packed.
    #[wasm_bindgen(js_name = shimSkinApplyBoneTransform)]
    pub fn shim_skin_apply_bone_transform(worlds: &[f64], inverses: &[f64]) {
        let s = scratch();
        let v = skin_vertex(
            [s[0], s[1], s[2]],
            &m4(s, 3),
            &m4(s, 19),
            [s[35], s[36], s[37], s[38]],
            [s[39], s[40], s[41], s[42]],
            worlds,
            inverses,
        );
        s[..3].copy_from_slice(&v);
    }

    /// A new InstancedMesh's `instanceMatrix`: `count` identities (none for a
    /// negative count).
    #[wasm_bindgen(js_name = shimInstanceIdentities)]
    pub fn shim_instance_identities(count: i32) -> Vec<f32> {
        instance_identities(count.max(0) as usize)
    }

    /// Instances drawn: `count`, at most `available`, at least 0.
    #[wasm_bindgen(js_name = shimInstanceDrawCount)]
    pub fn shim_instance_draw_count(count: f64, available: f64) -> f64 {
        instance_draw_count(count, available)
    }

    /// `InstancedMesh.computeBoundingBox`: the geometry's box (min, max) in,
    /// the instances' (min, max) out.
    #[wasm_bindgen(js_name = shimInstancedBoundingBox)]
    pub fn shim_instanced_bounding_box(geometry: &[f64], matrices: &[f32], count: f64) -> Vec<f64> {
        let g = Box3 {
            min: [geometry[0], geometry[1], geometry[2]],
            max: [geometry[3], geometry[4], geometry[5]],
        };
        let b = instanced_bounding_box(&g, matrices, count.max(0.0) as usize);
        [b.min, b.max].concat()
    }

    /// `InstancedMesh.computeBoundingSphere`: (center, radius) in and out.
    #[wasm_bindgen(js_name = shimInstancedBoundingSphere)]
    pub fn shim_instanced_bounding_sphere(
        geometry: &[f64],
        matrices: &[f32],
        count: f64,
    ) -> Vec<f64> {
        let g = Sphere {
            center: [geometry[0], geometry[1], geometry[2]],
            radius: geometry[3],
        };
        let s = instanced_bounding_sphere(&g, matrices, count.max(0.0) as usize);
        vec![s.center[0], s.center[1], s.center[2], s.radius]
    }

    /// `Line.computeLineDistances` over xyz-packed positions.
    #[wasm_bindgen(js_name = shimLineDistances)]
    pub fn shim_line_distances(positions: &[f64], count: u32) -> Vec<f32> {
        line_distances(positions, count as usize)
    }

    /// `LineSegments.computeLineDistances`.
    #[wasm_bindgen(js_name = shimLineSegmentDistances)]
    pub fn shim_line_segment_distances(positions: &[f64], count: u32) -> Vec<f32> {
        line_segment_distances(positions, count as usize)
    }

    /// `LOD.addLevel`: [the level's distance, its index] among `distances`.
    #[wasm_bindgen(js_name = shimLodInsert)]
    pub fn shim_lod_insert(distances: &[f64], distance: f64) -> Vec<f64> {
        let (d, at) = lod_insert(distances, distance);
        vec![d, at as f64]
    }

    /// `LOD.getObjectForDistance`: the level's index, −1 with no levels.
    #[wasm_bindgen(js_name = shimLodLevelForDistance)]
    pub fn shim_lod_level_for_distance(
        distances: &[f64],
        hysteresis: &[f64],
        visible: &[u8],
        distance: f64,
    ) -> i32 {
        lod_level_for_distance(distances, hysteresis, visible, distance).map_or(-1, |i| i as i32)
    }

    /// `LOD.update`: [current level, each level's visible as 0 / 1], or empty
    /// when three.js changes nothing.
    #[wasm_bindgen(js_name = shimLodUpdate)]
    pub fn shim_lod_update(
        distances: &[f64],
        hysteresis: &[f64],
        visible: &[u8],
        distance: f64,
    ) -> Vec<f64> {
        lod_update(distances, hysteresis, visible, distance).map_or(vec![], |(shown, current)| {
            std::iter::once(current as f64)
                .chain(shown.into_iter().map(|v| v as u8 as f64))
                .collect()
        })
    }

    /// `LOD.update`'s distance. Slots: the camera's matrixWorld 0..16, the
    /// LOD's 16..32; `zoom` (undefined: 1).
    #[wasm_bindgen(js_name = shimLodCameraDistance)]
    pub fn shim_lod_camera_distance(zoom: Option<f64>) -> f64 {
        let s = scratch();
        lod_camera_distance(&m4(s, 0), &m4(s, 16), zoom.unwrap_or(1.0))
    }

    /// `LOD`'s levels sent to the node: the indices of those whose object is
    /// still a child (`is_child` 1).
    #[wasm_bindgen(js_name = shimLodSentLevels)]
    pub fn shim_lod_sent_levels(is_child: &[u8]) -> Vec<u32> {
        lod_sent_levels(is_child)
    }

    /// `LOD._readBackLevels`: each sent level's `visible` after a draw, from
    /// what the node shows, its JS value now and whether that is unsent.
    #[wasm_bindgen(js_name = shimLodReadBack)]
    pub fn shim_lod_read_back(shown: &[u8], visible: &[u8], pending: &[u8]) -> js_sys::Array {
        lod_read_back(shown, visible, pending)
            .into_iter()
            .map(JsValue::from_bool)
            .collect()
    }

    /// A `Particles` preset: `[constructor name, ...arguments]`, or undefined
    /// for `'custom'` and anything that is no preset.
    #[wasm_bindgen(js_name = shimParticlesPreset)]
    #[allow(clippy::too_many_arguments)]
    pub fn shim_particles_preset(
        preset: &str,
        radius: Option<f64>,
        size_x: Option<f64>,
        size_z: Option<f64>,
        height: Option<f64>,
        rate: Option<f64>,
        depth_per_second: Option<f64>,
        flow: Option<f64>,
        count: Option<f64>,
        wind: &[f64],
    ) -> JsValue {
        let o = PresetOptions {
            radius,
            size: size_x.map(|x| [x, size_z.unwrap_or(f64::NAN)]),
            height,
            rate,
            depth_per_second,
            flow,
            count,
            wind: [0, 1, 2].map(|i| wind.get(i).copied().unwrap_or(0.0)),
        };
        let Some((name, args)) = particle_preset(preset, &o) else {
            return JsValue::UNDEFINED;
        };
        let out = js_sys::Array::of1(&JsValue::from_str(name));
        args.into_iter().for_each(|a| {
            out.push(&JsValue::from_f64(a));
        });
        out.into()
    }

    /// `SoftBody` muscles: `bodyEdges()` as `[[mid, dir], …]`, each an
    /// `[x, y, z]` Array, for the weight and phase callbacks.
    #[wasm_bindgen(js_name = shimSoftBodyEdges)]
    pub fn shim_soft_body_edges(edges: &[f32]) -> js_sys::Array {
        let v3 =
            |v: [f64; 3]| -> js_sys::Array { v.iter().map(|&x| JsValue::from_f64(x)).collect() };
        soft_body_edges(edges)
            .into_iter()
            .map(|(mid, dir)| JsValue::from(js_sys::Array::of2(&v3(mid), &v3(dir))))
            .collect()
    }
}
