//! What can be replicated: the traits, the registry, and the stored form.
//!
//! A replicated value is kept as the bits it encodes to, not as the value.
//! The server encodes a component once when it is set; from then on change
//! detection, delta compression and the client's reconstruction all work on
//! those bits and never encode again. That is what makes "the client has
//! exactly what the server has" a statement about bytes that a test can
//! check, with no float comparison and no requirement that decoding and
//! re-encoding a quantised value gives the same bits back.

use crate::bits::{BitReader, BitWriter};
use crate::error::{BitError, ReplError};
use std::any::TypeId;

/// A value with a wire form.
pub trait Encode: Sized {
    fn encode(&self, w: &mut BitWriter);

    /// Reads back what [`encode`](Self::encode) wrote, consuming exactly
    /// those bits. The data may be hostile: fail rather than panic, and use
    /// [`BitReader::read_len`] for anything that sizes an allocation.
    fn decode(r: &mut BitReader<'_>) -> Result<Self, BitError>;
}

/// A piece of replicated entity state.
///
/// Implement this and [`Encode`] for a type, and register it with a
/// [`Registry`] on both sides, in the same order.
pub trait Component: Encode + 'static {
    /// A name unique among the registered components. It goes into
    /// [`Registry::schema_hash`], so renaming a component makes the two
    /// sides incompatible on purpose.
    const NAME: &'static str;
}

/// The most component types a registry holds.
pub const MAX_COMPONENTS: usize = 32;

/// An encoded component: its bits, in bytes padded with zeros.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Blob {
    bytes: Box<[u8]>,
    bits: u32,
}

impl Blob {
    pub fn encode<C: Encode>(value: &C) -> Self {
        let mut w = BitWriter::new();
        value.encode(&mut w);
        let bits = w.bit_len() as u32;
        Self {
            bytes: w.finish().into_boxed_slice(),
            bits,
        }
    }

    /// From bytes already known to hold `bits` bits. Padding is cleared so
    /// that equal bits are always equal bytes.
    pub(crate) fn from_raw(mut bytes: Vec<u8>, bits: u32) -> Self {
        bytes.truncate((bits as usize).div_ceil(8));
        let used = bits as usize % 8;
        if used != 0
            && let Some(last) = bytes.last_mut()
        {
            *last &= (1u8 << used) - 1;
        }
        Self {
            bytes: bytes.into_boxed_slice(),
            bits,
        }
    }

    pub fn decode<C: Encode>(&self) -> Result<C, BitError> {
        C::decode(&mut self.reader())
    }

    pub fn reader(&self) -> BitReader<'_> {
        BitReader::with_bit_len(&self.bytes, self.bits as usize)
    }

    pub fn bits(&self) -> u32 {
        self.bits
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

struct Entry {
    name: &'static str,
    type_id: TypeId,
    /// Reads one value of the type and throws it away: how the length of an
    /// encoded component is found, and how its bits are checked.
    skip: fn(&mut BitReader<'_>) -> Result<(), BitError>,
}

fn skip<C: Encode>(r: &mut BitReader<'_>) -> Result<(), BitError> {
    C::decode(r).map(|_| ())
}

/// The component types both sides agree on, in an agreed order.
///
/// A component is identified on the wire by its position here, so the server
/// and every client must register the same types in the same order.
#[derive(Default)]
pub struct Registry {
    entries: Vec<Entry>,
}

impl std::fmt::Debug for Registry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list()
            .entries(self.entries.iter().map(|e| e.name))
            .finish()
    }
}

impl Registry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a component type and gives back its index.
    pub fn register<C: Component>(&mut self) -> Result<usize, ReplError> {
        if self.entries.len() >= MAX_COMPONENTS {
            return Err(ReplError::TooManyComponents {
                max: MAX_COMPONENTS,
            });
        }
        let type_id = TypeId::of::<C>();
        if self
            .entries
            .iter()
            .any(|e| e.type_id == type_id || e.name == C::NAME)
        {
            return Err(ReplError::DuplicateComponent(C::NAME));
        }
        self.entries.push(Entry {
            name: C::NAME,
            type_id,
            skip: skip::<C>,
        });
        Ok(self.entries.len() - 1)
    }

    /// How many types are registered.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The index of a registered type.
    pub fn index_of<C: Component>(&self) -> Result<usize, ReplError> {
        let type_id = TypeId::of::<C>();
        self.entries
            .iter()
            .position(|e| e.type_id == type_id)
            .ok_or(ReplError::UnregisteredComponent(C::NAME))
    }

    /// A hash of the component names in order (32-bit FNV-1a, a zero byte
    /// after each name). Two registries that would misread each other's
    /// snapshots because they list different components almost surely
    /// differ here; put it in the protocol id and they will not connect.
    pub fn schema_hash(&self) -> u32 {
        let mut hash = 0x811C_9DC5u32;
        for entry in &self.entries {
            for &byte in entry.name.as_bytes().iter().chain(&[0u8]) {
                hash = (hash ^ byte as u32).wrapping_mul(0x0100_0193);
            }
        }
        hash
    }

    /// Reads one encoded component of type `index` from the stream and
    /// keeps the very bits it occupied.
    pub(crate) fn read_blob(&self, index: usize, r: &mut BitReader<'_>) -> Result<Blob, BitError> {
        let entry = self
            .entries
            .get(index)
            .ok_or(BitError::InvalidValue("component index"))?;
        let start = r.bit_pos();
        (entry.skip)(r)?;
        let end = r.bit_pos();
        let bits =
            u32::try_from(end - start).map_err(|_| BitError::InvalidValue("component size"))?;
        Ok(Blob::from_raw(r.copy_bits(start, end)?, bits))
    }

    /// Whether `blob` is exactly one encoded component of type `index`.
    pub(crate) fn is_valid(&self, index: usize, blob: &Blob) -> bool {
        let Some(entry) = self.entries.get(index) else {
            return false;
        };
        let mut r = blob.reader();
        (entry.skip)(&mut r).is_ok() && r.remaining_bits() == 0
    }
}

/// One entity's components, encoded, in registry order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EntityState {
    /// Only the components present, as (registry index, bits).
    parts: Vec<(u8, Blob)>,
}

impl EntityState {
    /// The component with registry index `index`.
    pub fn blob(&self, index: usize) -> Option<&Blob> {
        self.parts
            .binary_search_by_key(&index, |(i, _)| *i as usize)
            .ok()
            .map(|at| &self.parts[at].1)
    }

    /// The component of type `C`, decoded.
    pub fn get<C: Component>(&self, registry: &Registry) -> Option<C> {
        let index = registry.index_of::<C>().ok()?;
        self.blob(index)?.decode().ok()
    }

    /// Sets a component; `false` if it already had exactly those bits.
    pub(crate) fn set(&mut self, index: usize, blob: Blob) -> bool {
        match self
            .parts
            .binary_search_by_key(&index, |(i, _)| *i as usize)
        {
            Ok(at) if self.parts[at].1 == blob => false,
            Ok(at) => {
                self.parts[at].1 = blob;
                true
            }
            Err(at) => {
                self.parts.insert(at, (index as u8, blob));
                true
            }
        }
    }

    pub(crate) fn remove(&mut self, index: usize) -> bool {
        match self
            .parts
            .binary_search_by_key(&index, |(i, _)| *i as usize)
        {
            Ok(at) => {
                self.parts.remove(at);
                true
            }
            Err(_) => false,
        }
    }

    /// How many components the entity has.
    pub fn len(&self) -> usize {
        self.parts.len()
    }

    pub fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }
}
