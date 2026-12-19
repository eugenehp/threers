//! Automatic instancing: turning a list of things to draw into as few draw
//! calls as their order allows.
//!
//! Items that share a geometry, a material and a pipeline can be one
//! instanced draw. How freely they may be gathered depends on blending:
//!
//! * **Opaque** items can be drawn in any order and the picture is the
//!   same; order only decides how much work the depth test saves. So every
//!   opaque item with the same key goes into a single batch, whatever lies
//!   between them, the instances in a batch run front to back, and the
//!   batches are ordered by their nearest instance — nearest first, so that
//!   what is in front is laid down before what it hides.
//! * **Transparent** items must be drawn back to front or they blend
//!   wrongly, so their order is not negotiable: they are sorted farthest
//!   first, and only items that end up next to each other with the same key
//!   are merged.
//!
//! Both sorts are stable — items at the same depth keep the order they were
//! given in — so a scene that does not move produces the same batches every
//! frame.

use std::collections::HashMap;
use std::fmt;
use std::ops::Range;
use threers_math::{Matrix4, Vector3};

/// How an item is blended, which decides how it may be ordered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Blend {
    #[default]
    Opaque,
    Transparent,
}

/// One thing to draw.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DrawItem {
    /// Which mesh.
    pub geometry: u32,
    /// Which material.
    pub material: u32,
    /// Whatever else must match for two items to share a draw call: the
    /// render pipeline's key.
    pub pipeline: u64,
    /// The item's model matrix. Its translation is where depth is measured.
    pub transform: Matrix4,
    pub blend: Blend,
}

/// What the items of a batch have in common.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BatchKey {
    pub geometry: u32,
    pub material: u32,
    pub pipeline: u64,
}

impl DrawItem {
    pub fn key(&self) -> BatchKey {
        BatchKey {
            geometry: self.geometry,
            material: self.material,
            pipeline: self.pipeline,
        }
    }
}

/// One instanced draw call.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Batch {
    pub key: BatchKey,
    /// Where the batch's instances start in [`DrawList::instances`] — the
    /// draw call's first instance.
    pub first_instance: u32,
    pub instance_count: u32,
    /// The depth the batch was ordered by: its nearest instance for an
    /// opaque batch, its farthest (and first) for a transparent one.
    pub depth: f32,
}

impl Batch {
    /// The batch's part of [`DrawList::instances`].
    pub fn range(&self) -> Range<usize> {
        self.first_instance as usize..(self.first_instance + self.instance_count) as usize
    }
}

/// The draw calls for a list of items.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DrawList {
    /// Indices into the items, in the order their per-instance data should
    /// be laid out: every opaque batch's instances, then every transparent
    /// batch's. Each item appears exactly once.
    pub instances: Vec<u32>,
    /// Opaque batches, in the order to draw them.
    pub opaque: Vec<Batch>,
    /// Transparent batches, in the order to draw them, after the opaque.
    pub transparent: Vec<Batch>,
}

/// Why batching was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatchError {
    /// More items than a 32-bit instance index can address.
    TooManyItems(usize),
}

impl fmt::Display for BatchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooManyItems(n) => write!(f, "{n} draw items are more than u32 can index"),
        }
    }
}

impl std::error::Error for BatchError {}

/// How far in front of the camera a point is: the distance along the view
/// direction, negative behind the eye. `view` is the world-to-camera matrix
/// of a camera looking down its own −z, as [`Matrix4::look_at`] makes.
pub fn view_depth(view: &Matrix4, point: Vector3) -> f32 {
    let e = &view.elements;
    // Adding 0.0 turns a negative zero into a positive one, so that the
    // two do not sort as different depths.
    -(e[2] * point.x + e[6] * point.y + e[10] * point.z + e[14]) + 0.0
}

/// Sorts and batches `items` as seen through `view`. See the module's
/// notes for the rules.
///
/// An item whose depth is not a number — a NaN in its transform or in the
/// view — is treated as the very farthest, so it is still drawn exactly once
/// and cannot upset the order of the rest.
pub fn build_batches(items: &[DrawItem], view: &Matrix4) -> Result<DrawList, BatchError> {
    if items.len() > u32::MAX as usize {
        return Err(BatchError::TooManyItems(items.len()));
    }
    let depths: Vec<f32> = items
        .iter()
        .map(|item| {
            let e = &item.transform.elements;
            let depth = view_depth(view, Vector3::new(e[12], e[13], e[14]));
            if depth.is_nan() {
                f32::INFINITY
            } else {
                depth
            }
        })
        .collect();
    let of = |blend: Blend| -> Vec<u32> {
        (0..items.len() as u32)
            .filter(|&i| items[i as usize].blend == blend)
            .collect()
    };
    let mut list = DrawList {
        instances: Vec::with_capacity(items.len()),
        ..DrawList::default()
    };

    // Opaque: nearest first, then gathered by key. A batch is created when
    // its nearest item comes by, so the batches are in order of nearest
    // instance without sorting them again.
    let mut order = of(Blend::Opaque);
    order.sort_by(|&a, &b| depths[a as usize].total_cmp(&depths[b as usize]));
    let mut batch_of: HashMap<BatchKey, usize> = HashMap::new();
    for &i in &order {
        let key = items[i as usize].key();
        let at = *batch_of.entry(key).or_insert_with(|| {
            list.opaque.push(Batch {
                key,
                first_instance: 0,
                instance_count: 0,
                depth: depths[i as usize],
            });
            list.opaque.len() - 1
        });
        list.opaque[at].instance_count += 1;
    }
    let mut next = 0;
    for batch in &mut list.opaque {
        batch.first_instance = next;
        next += batch.instance_count;
    }
    // Dealing the items out in sorted order keeps each batch's instances
    // front to back.
    let mut cursor: Vec<u32> = list.opaque.iter().map(|b| b.first_instance).collect();
    list.instances.resize(order.len(), 0);
    for &i in &order {
        let at = batch_of[&items[i as usize].key()];
        list.instances[cursor[at] as usize] = i;
        cursor[at] += 1;
    }

    // Transparent: farthest first, and only neighbours merge.
    let mut order = of(Blend::Transparent);
    order.sort_by(|&a, &b| depths[b as usize].total_cmp(&depths[a as usize]));
    for &i in &order {
        let key = items[i as usize].key();
        match list.transparent.last_mut() {
            Some(batch) if batch.key == key => batch.instance_count += 1,
            _ => list.transparent.push(Batch {
                key,
                first_instance: list.instances.len() as u32,
                instance_count: 1,
                depth: depths[i as usize],
            }),
        }
        list.instances.push(i);
    }
    Ok(list)
}

impl DrawList {
    /// Every batch in drawing order: the opaque ones, then the transparent.
    pub fn batches(&self) -> impl Iterator<Item = &Batch> {
        self.opaque.iter().chain(&self.transparent)
    }

    /// The per-instance transforms laid out for the instance buffer: one
    /// column-major matrix per entry of [`instances`](Self::instances), so
    /// that a batch's draw reads its own with `first_instance` and
    /// `instance_count`. `items` must be the slice the list was built from;
    /// an index past its end is skipped.
    pub fn instance_transforms(&self, items: &[DrawItem]) -> Vec<[f32; 16]> {
        self.instances
            .iter()
            .filter_map(|&i| items.get(i as usize))
            .map(|item| item.transform.elements)
            .collect()
    }
}
