//! Snapshots on the wire: whole, or as the difference from one the receiver
//! already has.
//!
//! A snapshot message is a header and a list of entity records in ascending
//! id order, each id written as the gap from the one before:
//!
//! - **create** — an entity the baseline does not have, with every component
//!   it has. A snapshot with no baseline is all creates.
//! - **update** — an entity whose state differs from the baseline's. One bit
//!   per registered component says whether that component is touched; a
//!   touched component is then gone, or new, or changed.
//! - **remove** — an entity the baseline has and this snapshot does not.
//!
//! Entities that did not change have no record at all, so a world at rest
//! costs the header and a zero.
//!
//! A changed component is sent the cheaper of two ways: its new bits whole,
//! or, when it is the same length as before, a mask of which of its bytes
//! differ followed by only those bytes. The second needs no knowledge of the
//! component's fields and still sends one byte, not twelve, when one
//! coordinate of a position moves a little.
//!
//! Decoding rebuilds the snapshot's exact bits. Anything inconsistent with
//! the baseline — an update to an entity it lacks, a create for one it has —
//! is an error, never a guess.

use crate::bits::{BitReader, BitWriter};
use crate::component::{Blob, EntityState, Registry};
use crate::error::ReplError;
use crate::world::{EntityId, Snapshot};
use std::collections::BTreeMap;
use std::sync::Arc;

const KIND_UPDATE: u64 = 0;
const KIND_CREATE: u64 = 1;
const KIND_REMOVE: u64 = 2;

/// What a snapshot message says about itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SnapshotHeader {
    /// The server tick the snapshot was taken at.
    pub tick: u32,
    /// The sequence number of the last input from this client that the
    /// server had applied by then; zero for none. See
    /// [`Predictor`](crate::Predictor).
    pub input_ack: u32,
    /// The tick of the snapshot this one is a difference from, or `None` if
    /// it stands alone.
    pub baseline: Option<u32>,
}

impl SnapshotHeader {
    fn write(&self, w: &mut BitWriter) {
        w.write_varint(self.tick as u64);
        w.write_varint(self.input_ack as u64);
        // A baseline is always older, so the gap is what is written.
        let gap = self.baseline.map(|b| self.tick.wrapping_sub(b));
        w.write_bool(gap.is_some());
        if let Some(gap) = gap {
            w.write_varint(gap as u64);
        }
    }

    fn read(r: &mut BitReader<'_>) -> Result<Self, ReplError> {
        let tick = r.read_varint_u32()?;
        let input_ack = r.read_varint_u32()?;
        let baseline = if r.read_bool()? {
            let gap = r.read_varint_u32()?;
            if gap == 0 || gap > tick {
                return Err(ReplError::InvalidDelta("baseline is not an earlier tick"));
            }
            Some(tick - gap)
        } else {
            None
        };
        Ok(Self {
            tick,
            input_ack,
            baseline,
        })
    }

    /// Reads just the header of a snapshot message: enough to find the
    /// baseline it needs before decoding the rest.
    pub fn peek(message: &[u8]) -> Result<Self, ReplError> {
        Self::read(&mut BitReader::new(message))
    }
}

enum Record<'a> {
    Create(&'a EntityState),
    Update(&'a EntityState, &'a EntityState),
    Remove,
}

fn write_blob(w: &mut BitWriter, blob: &Blob) {
    w.write_bit_slice(blob.bytes(), blob.bits() as usize);
}

/// A changed component against its old bits: a mode bit, then either the
/// byte mask and the bytes that differ, or the new bits whole.
fn write_changed(w: &mut BitWriter, old: &Blob, new: &Blob) {
    if old.bits() == new.bits() {
        let differing = old
            .bytes()
            .iter()
            .zip(new.bytes())
            .filter(|(a, b)| a != b)
            .count();
        if new.bytes().len() + 8 * differing < new.bits() as usize {
            w.write_bool(true);
            for (a, b) in old.bytes().iter().zip(new.bytes()) {
                w.write_bool(a != b);
            }
            for (a, b) in old.bytes().iter().zip(new.bytes()) {
                if a != b {
                    w.write_u8(*b);
                }
            }
            return;
        }
    }
    w.write_bool(false);
    write_blob(w, new);
}

fn read_changed(
    r: &mut BitReader<'_>,
    registry: &Registry,
    index: usize,
    old: &Blob,
) -> Result<Blob, ReplError> {
    if !r.read_bool()? {
        return Ok(registry.read_blob(index, r)?);
    }
    let mut bytes = old.bytes().to_vec();
    let mut differs = Vec::with_capacity(bytes.len());
    for _ in 0..bytes.len() {
        differs.push(r.read_bool()?);
    }
    for (byte, differs) in bytes.iter_mut().zip(differs) {
        if differs {
            *byte = r.read_u8()?;
        }
    }
    let blob = Blob::from_raw(bytes, old.bits());
    // The patched bytes have to be a value of the component's type again,
    // or a later typed read of this snapshot would fail far from the cause.
    if !registry.is_valid(index, &blob) {
        return Err(ReplError::InvalidDelta("patched component does not decode"));
    }
    Ok(blob)
}

pub(crate) fn write_entity(w: &mut BitWriter, registry: &Registry, state: &EntityState) {
    for index in 0..registry.len() {
        let blob = state.blob(index);
        w.write_bool(blob.is_some());
        if let Some(blob) = blob {
            write_blob(w, blob);
        }
    }
}

pub(crate) fn read_entity(
    r: &mut BitReader<'_>,
    registry: &Registry,
) -> Result<EntityState, ReplError> {
    let mut state = EntityState::default();
    for index in 0..registry.len() {
        if r.read_bool()? {
            state.set(index, registry.read_blob(index, r)?);
        }
    }
    Ok(state)
}

/// Encodes `current` at `tick`, as a difference from `baseline` (a tick and
/// the snapshot of it) if there is one.
///
/// The receiver must hold that baseline bit for bit; which baselines are
/// safe to use is [`ReplicationServer`](crate::ReplicationServer)'s job. A
/// baseline whose tick is not before `tick` is ignored and the snapshot is
/// sent whole.
pub fn encode_snapshot(
    tick: u32,
    input_ack: u32,
    baseline: Option<(u32, &Snapshot)>,
    current: &Snapshot,
) -> Vec<u8> {
    let baseline = baseline.filter(|(base_tick, _)| *base_tick < tick);
    let registry = &current.registry;
    let mut records: Vec<(EntityId, Record<'_>)> = Vec::new();
    let empty = BTreeMap::new();
    let old = baseline.map_or(&empty, |(_, snapshot)| &snapshot.entities);
    for (id, state) in &current.entities {
        match old.get(id) {
            None => records.push((*id, Record::Create(state))),
            Some(before) => {
                if !Arc::ptr_eq(before, state) && before != state {
                    records.push((*id, Record::Update(before, state)));
                }
            }
        }
    }
    for id in old.keys() {
        if !current.entities.contains_key(id) {
            records.push((*id, Record::Remove));
        }
    }
    records.sort_by_key(|(id, _)| *id);

    let mut w = BitWriter::with_capacity(64);
    SnapshotHeader {
        tick,
        input_ack,
        baseline: baseline.map(|(base_tick, _)| base_tick),
    }
    .write(&mut w);
    w.write_varint(records.len() as u64);
    let mut previous = 0u32;
    for (id, record) in records {
        w.write_varint((id.0 - previous) as u64);
        previous = id.0;
        match record {
            Record::Create(state) => {
                w.write_bits(KIND_CREATE, 2);
                write_entity(&mut w, registry, state);
            }
            Record::Remove => w.write_bits(KIND_REMOVE, 2),
            Record::Update(before, state) => {
                w.write_bits(KIND_UPDATE, 2);
                for index in 0..registry.len() {
                    let (old, new) = (before.blob(index), state.blob(index));
                    w.write_bool(old != new);
                    if old == new {
                        continue;
                    }
                    w.write_bool(new.is_some());
                    match (old, new) {
                        (Some(old), Some(new)) => write_changed(&mut w, old, new),
                        (None, Some(new)) => write_blob(&mut w, new),
                        (_, None) => {}
                    }
                }
            }
        }
    }
    w.finish()
}

/// Decodes a snapshot message into its header and the snapshot it describes.
///
/// `baseline` must be the snapshot of the tick the header names
/// ([`SnapshotHeader::peek`] reads it); with a baseline named and none
/// given this fails with [`ReplError::MissingBaseline`]. The result never
/// holds more than `max_entities` entities, which bounds what a hostile
/// message can make this allocate.
pub fn decode_snapshot(
    message: &[u8],
    registry: &Arc<Registry>,
    baseline: Option<&Snapshot>,
    max_entities: usize,
) -> Result<(SnapshotHeader, Snapshot), ReplError> {
    let mut r = BitReader::new(message);
    let header = SnapshotHeader::read(&mut r)?;
    let mut entities = match (header.baseline, baseline) {
        (None, _) => BTreeMap::new(),
        (Some(_), Some(snapshot)) => snapshot.entities.clone(),
        (Some(base), None) => {
            return Err(ReplError::MissingBaseline {
                tick: header.tick,
                baseline: base,
            });
        }
    };
    // The shortest record is a one-byte gap and two bits of kind.
    let count = r.read_len(r.remaining_bits() / 10)?;
    let mut previous: Option<u32> = None;
    for _ in 0..count {
        let gap = r.read_varint_u32()?;
        let id = match previous {
            None => gap,
            Some(_) if gap == 0 => return Err(ReplError::InvalidDelta("ids do not ascend")),
            Some(p) => p
                .checked_add(gap)
                .ok_or(ReplError::InvalidDelta("id overflows"))?,
        };
        previous = Some(id);
        let id = EntityId(id);
        match r.read_bits(2)? {
            KIND_CREATE => {
                if entities.contains_key(&id) {
                    return Err(ReplError::InvalidDelta("created entity already exists"));
                }
                if entities.len() >= max_entities {
                    return Err(ReplError::TooManyEntities { max: max_entities });
                }
                entities.insert(id, Arc::new(read_entity(&mut r, registry)?));
            }
            KIND_REMOVE => {
                if entities.remove(&id).is_none() {
                    return Err(ReplError::InvalidDelta("removed entity does not exist"));
                }
            }
            KIND_UPDATE => {
                let before = entities
                    .get(&id)
                    .ok_or(ReplError::InvalidDelta("updated entity does not exist"))?;
                let mut state = EntityState::clone(before);
                for index in 0..registry.len() {
                    if !r.read_bool()? {
                        continue;
                    }
                    if !r.read_bool()? {
                        if !state.remove(index) {
                            return Err(ReplError::InvalidDelta("removed component is absent"));
                        }
                        continue;
                    }
                    let blob = match before.blob(index) {
                        Some(old) => read_changed(&mut r, registry, index, old)?,
                        None => registry.read_blob(index, &mut r)?,
                    };
                    state.set(index, blob);
                }
                entities.insert(id, Arc::new(state));
            }
            _ => return Err(ReplError::InvalidDelta("unknown record kind")),
        }
    }
    Ok((
        header,
        Snapshot {
            registry: Arc::clone(registry),
            entities,
        },
    ))
}
