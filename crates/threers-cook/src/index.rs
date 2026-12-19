//! The two tables of a pack — chunks and assets — written and, with every
//! field distrusted, read back.

use crate::codec::MAX_EXPANSION;
use crate::error::{IndexFault, PackError};
use crate::format::{
    ChunkEntry, Codec, Fields, Header, CHUNK_ENTRY_LEN, MAX_CHUNK_LEN, MAX_PATH_LEN,
    MIN_ASSET_ENTRY_LEN,
};
use crate::hash::Hash256;

/// One asset as the index describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetEntry {
    /// The asset's path: its name in the pack.
    pub path: String,
    /// The cook key the asset was made under: the hash of everything that
    /// went into it. All zeros in a pack built without a cooker.
    pub key: Hash256,
    /// SHA-256 of the asset's bytes.
    pub hash: Hash256,
    /// The asset's length in bytes.
    pub len: u64,
    /// The chunks whose bytes, end to end, are the asset: numbers into the
    /// chunk table.
    pub chunks: Vec<u32>,
    /// The assets this one depends on directly: numbers into the index,
    /// ascending.
    pub dependencies: Vec<u32>,
}

/// Appends the asset index as it is written. The entries must already be in
/// path order.
pub(crate) fn encode_assets(assets: &[AssetEntry], out: &mut Vec<u8>) {
    for asset in assets {
        out.extend_from_slice(&(asset.path.len() as u16).to_le_bytes());
        out.extend_from_slice(asset.path.as_bytes());
        out.extend_from_slice(&asset.key.0);
        out.extend_from_slice(&asset.hash.0);
        out.extend_from_slice(&asset.len.to_le_bytes());
        out.extend_from_slice(&(asset.chunks.len() as u32).to_le_bytes());
        out.extend_from_slice(&(asset.dependencies.len() as u32).to_le_bytes());
        for number in asset.chunks.iter().chain(&asset.dependencies) {
            out.extend_from_slice(&number.to_le_bytes());
        }
    }
}

/// Reads the chunk table, `bytes` being exactly `chunk_count` entries.
///
/// Checked here, so that nothing later has to doubt an entry: hashes
/// strictly ascend (so no chunk is listed twice), the codec is known, the
/// two lengths are possible together, and the stored bytes sit on the
/// alignment, inside the data region, after the chunk before.
pub(crate) fn parse_chunks(bytes: &[u8], header: &Header) -> Result<Vec<ChunkEntry>, PackError> {
    let mut chunks: Vec<ChunkEntry> = Vec::with_capacity(bytes.len() / CHUNK_ENTRY_LEN);
    let mut fields = Fields::new(bytes);
    // Where the next chunk's bytes may start at the earliest.
    let mut floor = header.data_offset;
    for chunk in 0..header.chunk_count {
        let truncated = PackError::Truncated {
            needed: CHUNK_ENTRY_LEN as u64,
            available: fields.remaining() as u64,
        };
        let Some(mut entry) = fields.take(CHUNK_ENTRY_LEN).map(Fields::new) else {
            return Err(truncated);
        };
        let hash = entry.hash().unwrap_or_default();
        let offset = entry.u64().unwrap_or_default();
        let stored_len = entry.u32().unwrap_or_default();
        let raw_len = entry.u32().unwrap_or_default();
        let codec = entry.u32().unwrap_or_default();
        let reserved = entry.u32().unwrap_or_default();

        if chunks.last().is_some_and(|previous| previous.hash >= hash) {
            return Err(PackError::ChunksOutOfOrder { chunk });
        }
        let codec = match codec {
            0 => Codec::Raw,
            1 => Codec::Lz,
            codec => return Err(PackError::UnknownCodec { chunk, codec }),
        };
        if reserved != 0 {
            return Err(PackError::ReservedNotZero { chunk });
        }
        // A compressed chunk is only ever written when that made it smaller,
        // and the codec cannot shrink anything by more than MAX_EXPANSION.
        let lengths_possible = raw_len != 0
            && raw_len <= MAX_CHUNK_LEN
            && match codec {
                Codec::Raw => stored_len == raw_len,
                Codec::Lz => {
                    stored_len < raw_len
                        && u64::from(raw_len) <= u64::from(stored_len) * MAX_EXPANSION as u64
                }
            };
        if !lengths_possible {
            return Err(PackError::BadChunkLength {
                chunk,
                stored_len,
                raw_len,
            });
        }
        if offset % u64::from(header.alignment) != 0 {
            return Err(PackError::ChunkMisaligned {
                chunk,
                offset,
                alignment: header.alignment,
            });
        }
        // Cannot overflow: a u64 plus a u32 that the check above kept small.
        let end = offset.saturating_add(u64::from(stored_len));
        if offset < floor || end > header.file_len {
            return Err(PackError::ChunkOutOfRange {
                chunk,
                offset,
                stored_len,
            });
        }
        floor = end;
        chunks.push(ChunkEntry {
            hash,
            offset,
            stored_len,
            raw_len,
            codec,
        });
    }
    Ok(chunks)
}

/// Reads the asset index, `bytes` being all of it.
///
/// Nothing is allocated on a count's say-so: the entry count is checked
/// against the bytes there are, and so is each entry's list length, before
/// either is believed.
pub(crate) fn parse_assets(
    bytes: &[u8],
    count: u32,
    chunks: &[ChunkEntry],
) -> Result<Vec<AssetEntry>, PackError> {
    if u64::from(count) * MIN_ASSET_ENTRY_LEN as u64 > bytes.len() as u64 {
        return Err(PackError::BadIndex {
            asset: 0,
            fault: IndexFault::Truncated,
        });
    }
    let mut assets: Vec<AssetEntry> = Vec::with_capacity(count as usize);
    let mut fields = Fields::new(bytes);
    for asset in 0..count {
        let bad = |fault| PackError::BadIndex { asset, fault };
        let truncated = || bad(IndexFault::Truncated);

        let path_len = usize::from(fields.u16().ok_or_else(truncated)?);
        if path_len == 0 {
            return Err(bad(IndexFault::EmptyPath));
        }
        if path_len > MAX_PATH_LEN {
            return Err(bad(IndexFault::PathTooLong));
        }
        let path = fields.take(path_len).ok_or_else(truncated)?;
        let path = std::str::from_utf8(path).map_err(|_| bad(IndexFault::PathNotUtf8))?;
        if assets
            .last()
            .is_some_and(|previous| previous.path.as_str() >= path)
        {
            return Err(bad(IndexFault::PathsOutOfOrder));
        }
        let key = fields.hash().ok_or_else(truncated)?;
        let hash = fields.hash().ok_or_else(truncated)?;
        let len = fields.u64().ok_or_else(truncated)?;
        let chunk_count = fields.u32().ok_or_else(truncated)?;
        let dep_count = fields.u32().ok_or_else(truncated)?;
        if (u64::from(chunk_count) + u64::from(dep_count)) * 4 > fields.remaining() as u64 {
            return Err(truncated());
        }

        let mut list = Vec::with_capacity(chunk_count as usize);
        // At most 2^32 chunks of 2^24 bytes: the sum fits a u64.
        let mut total = 0u64;
        for _ in 0..chunk_count {
            let number = fields.u32().ok_or_else(truncated)?;
            let chunk = chunks
                .get(number as usize)
                .ok_or_else(|| bad(IndexFault::ChunkOutOfRange))?;
            total += u64::from(chunk.raw_len);
            list.push(number);
        }
        if total != len {
            return Err(bad(IndexFault::LengthMismatch));
        }

        let mut dependencies: Vec<u32> = Vec::with_capacity(dep_count as usize);
        for _ in 0..dep_count {
            let number = fields.u32().ok_or_else(truncated)?;
            if number >= count {
                return Err(bad(IndexFault::DependencyOutOfRange));
            }
            if number == asset {
                return Err(bad(IndexFault::SelfDependency));
            }
            if dependencies
                .last()
                .is_some_and(|&previous| previous >= number)
            {
                return Err(bad(IndexFault::DependenciesOutOfOrder));
            }
            dependencies.push(number);
        }
        assets.push(AssetEntry {
            path: path.to_owned(),
            key,
            hash,
            len,
            chunks: list,
            dependencies,
        });
    }
    if fields.remaining() != 0 {
        return Err(PackError::BadIndex {
            asset: count,
            fault: IndexFault::TrailingBytes,
        });
    }
    Ok(assets)
}
