//! The pack file, byte by byte. All numbers are little-endian.
//!
//! ```text
//! header        128 bytes at offset 0
//! chunk table   chunk_count entries of 56 bytes
//! asset index   asset_count entries of varying length
//! (zeros up to data_offset)
//! chunk data    each chunk at a multiple of the alignment, zeros between
//! ```
//!
//! **Header.** Offsets are the `HEADER_*` constants below.
//!
//! ```text
//!   0  magic [8]               "3RSCOOK\0"
//!   8  version u32             1
//!  12  alignment u32           a power of two, at most 65536
//!  16  chunk_count u32
//!  20  asset_count u32
//!  24  chunk_table_offset u64
//!  32  asset_table_offset u64
//!  40  asset_table_len u64     bytes
//!  48  data_offset u64         where chunk data starts; a multiple of alignment
//!  56  file_len u64            the whole file
//!  64  table_hash [32]         SHA-256 of the chunk table then the asset index
//!  96  header_hash [32]        SHA-256 of bytes 0..96
//! ```
//!
//! **Chunk table entry.** Entries are in strictly ascending order of hash,
//! and their data is laid out in the same order, so offsets ascend too.
//!
//! ```text
//!   0  hash [32]       SHA-256 of the chunk's decoded bytes: its name
//!  32  offset u64      from the start of the file; a multiple of alignment
//!  40  stored_len u32  bytes in the file
//!  44  raw_len u32     bytes once decoded; 1 to 16 MiB
//!  48  codec u32       0 stored as is, 1 compressed by crate::codec
//!  52  reserved u32    0
//! ```
//!
//! **Asset index entry.** Entries are in strictly ascending order of path
//! bytes; an asset's number is its place in that order.
//!
//! ```text
//!   path_len u16, path [path_len]   UTF-8, 1 to 4096 bytes
//!   key [32]                        the cook key the asset was made under
//!   hash [32]                       SHA-256 of the asset's bytes
//!   len u64                         the asset's length
//!   chunk_count u32, dep_count u32
//!   chunks [u32; chunk_count]       chunk numbers, in the order they concatenate
//!   deps [u32; dep_count]           asset numbers, strictly ascending
//! ```

use crate::error::PackError;
use crate::hash::Hash256;

/// What a pack starts with.
pub const MAGIC: [u8; 8] = *b"3RSCOOK\0";
/// The version this crate writes and reads.
pub const VERSION: u32 = 1;
/// Bytes in the header.
pub const HEADER_LEN: usize = 128;
/// Bytes in a chunk table entry.
pub const CHUNK_ENTRY_LEN: usize = 56;
/// The longest a chunk may be once decoded: 16 MiB. It bounds what reading
/// one chunk can allocate whatever a pack claims.
pub const MAX_CHUNK_LEN: u32 = 1 << 24;
/// The coarsest alignment: 64 KiB, the largest page size in common use.
pub const MAX_ALIGNMENT: u32 = 1 << 16;
/// The longest path, in bytes.
pub const MAX_PATH_LEN: usize = 4096;
/// The shortest an asset index entry can be: a one-byte path, no chunks, no
/// dependencies.
pub const MIN_ASSET_ENTRY_LEN: usize = 2 + 1 + 32 + 32 + 8 + 4 + 4;

pub const HEADER_MAGIC: usize = 0;
pub const HEADER_VERSION: usize = 8;
pub const HEADER_ALIGNMENT: usize = 12;
pub const HEADER_CHUNK_COUNT: usize = 16;
pub const HEADER_ASSET_COUNT: usize = 20;
pub const HEADER_CHUNK_TABLE_OFFSET: usize = 24;
pub const HEADER_ASSET_TABLE_OFFSET: usize = 32;
pub const HEADER_ASSET_TABLE_LEN: usize = 40;
pub const HEADER_DATA_OFFSET: usize = 48;
pub const HEADER_FILE_LEN: usize = 56;
pub const HEADER_TABLE_HASH: usize = 64;
pub const HEADER_HASH: usize = 96;

pub const CHUNK_HASH: usize = 0;
pub const CHUNK_OFFSET: usize = 32;
pub const CHUNK_STORED_LEN: usize = 40;
pub const CHUNK_RAW_LEN: usize = 44;
pub const CHUNK_CODEC: usize = 48;
pub const CHUNK_RESERVED: usize = 52;

/// How a chunk's bytes are stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Codec {
    /// As they are. Such a chunk can be used straight out of a mapped file.
    Raw = 0,
    /// Compressed by [crate::codec].
    Lz = 1,
}

/// The header's fields, less the magic, version and its own hash.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    pub alignment: u32,
    pub chunk_count: u32,
    pub asset_count: u32,
    pub chunk_table_offset: u64,
    pub asset_table_offset: u64,
    pub asset_table_len: u64,
    pub data_offset: u64,
    pub file_len: u64,
    pub table_hash: Hash256,
}

impl Header {
    /// The header as it is written, its hash worked out.
    pub fn encode(&self) -> [u8; HEADER_LEN] {
        let mut out = [0u8; HEADER_LEN];
        out[HEADER_MAGIC..HEADER_VERSION].copy_from_slice(&MAGIC);
        out[HEADER_VERSION..HEADER_ALIGNMENT].copy_from_slice(&VERSION.to_le_bytes());
        out[HEADER_ALIGNMENT..HEADER_CHUNK_COUNT].copy_from_slice(&self.alignment.to_le_bytes());
        out[HEADER_CHUNK_COUNT..HEADER_ASSET_COUNT]
            .copy_from_slice(&self.chunk_count.to_le_bytes());
        out[HEADER_ASSET_COUNT..HEADER_CHUNK_TABLE_OFFSET]
            .copy_from_slice(&self.asset_count.to_le_bytes());
        out[HEADER_CHUNK_TABLE_OFFSET..HEADER_ASSET_TABLE_OFFSET]
            .copy_from_slice(&self.chunk_table_offset.to_le_bytes());
        out[HEADER_ASSET_TABLE_OFFSET..HEADER_ASSET_TABLE_LEN]
            .copy_from_slice(&self.asset_table_offset.to_le_bytes());
        out[HEADER_ASSET_TABLE_LEN..HEADER_DATA_OFFSET]
            .copy_from_slice(&self.asset_table_len.to_le_bytes());
        out[HEADER_DATA_OFFSET..HEADER_FILE_LEN].copy_from_slice(&self.data_offset.to_le_bytes());
        out[HEADER_FILE_LEN..HEADER_TABLE_HASH].copy_from_slice(&self.file_len.to_le_bytes());
        out[HEADER_TABLE_HASH..HEADER_HASH].copy_from_slice(&self.table_hash.0);
        let hash = Hash256::of(&out[..HEADER_HASH]);
        out[HEADER_HASH..].copy_from_slice(&hash.0);
        out
    }

    /// Reads a header, checking the magic, the version and the header's
    /// hash, in that order. Whether the fields make sense together is for
    /// the reader to check against the file.
    pub fn decode(bytes: &[u8; HEADER_LEN]) -> Result<Self, PackError> {
        let mut fields = Fields::new(bytes);
        let magic = fields.array::<8>().unwrap_or_default();
        if magic != MAGIC {
            return Err(PackError::BadMagic { found: magic });
        }
        let version = fields.u32().unwrap_or_default();
        if version != VERSION {
            return Err(PackError::UnsupportedVersion { found: version });
        }
        if Hash256::of(&bytes[..HEADER_HASH]).0 != bytes[HEADER_HASH..] {
            return Err(PackError::HeaderHashMismatch);
        }
        // The slice is 128 bytes, so none of these can come up short.
        Ok(Self {
            alignment: fields.u32().unwrap_or_default(),
            chunk_count: fields.u32().unwrap_or_default(),
            asset_count: fields.u32().unwrap_or_default(),
            chunk_table_offset: fields.u64().unwrap_or_default(),
            asset_table_offset: fields.u64().unwrap_or_default(),
            asset_table_len: fields.u64().unwrap_or_default(),
            data_offset: fields.u64().unwrap_or_default(),
            file_len: fields.u64().unwrap_or_default(),
            table_hash: fields.hash().unwrap_or_default(),
        })
    }
}

/// One chunk: its name, where its bytes are and how they are stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChunkEntry {
    /// SHA-256 of the decoded bytes.
    pub hash: Hash256,
    /// Where the stored bytes start, from the start of the file.
    pub offset: u64,
    /// Bytes in the file.
    pub stored_len: u32,
    /// Bytes once decoded.
    pub raw_len: u32,
    pub codec: Codec,
}

impl ChunkEntry {
    /// Appends the entry as it is written.
    pub fn encode(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.hash.0);
        out.extend_from_slice(&self.offset.to_le_bytes());
        out.extend_from_slice(&self.stored_len.to_le_bytes());
        out.extend_from_slice(&self.raw_len.to_le_bytes());
        out.extend_from_slice(&(self.codec as u32).to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
    }
}

/// `value` rounded up to a multiple of `alignment`, a power of two. `None`
/// if that overflows.
pub fn align_up(value: u64, alignment: u32) -> Option<u64> {
    let mask = u64::from(alignment) - 1;
    Some(value.checked_add(mask)? & !mask)
}

/// Reads little-endian fields off the front of a slice. Every read is
/// checked: past the end it is `None`, never a panic.
pub(crate) struct Fields<'a> {
    bytes: &'a [u8],
}

impl<'a> Fields<'a> {
    pub(crate) fn new(bytes: &'a [u8]) -> Self {
        Self { bytes }
    }

    pub(crate) fn remaining(&self) -> usize {
        self.bytes.len()
    }

    pub(crate) fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, tail) = self.bytes.split_at_checked(n)?;
        self.bytes = tail;
        Some(head)
    }

    pub(crate) fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N)?.try_into().ok()
    }

    pub(crate) fn u16(&mut self) -> Option<u16> {
        self.array().map(u16::from_le_bytes)
    }

    pub(crate) fn u32(&mut self) -> Option<u32> {
        self.array().map(u32::from_le_bytes)
    }

    pub(crate) fn u64(&mut self) -> Option<u64> {
        self.array().map(u64::from_le_bytes)
    }

    pub(crate) fn hash(&mut self) -> Option<Hash256> {
        self.array().map(Hash256)
    }
}
