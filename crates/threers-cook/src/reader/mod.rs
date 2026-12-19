//! Opening a pack and looking things up in it.
//!
//! Opening reads the header and the two tables and checks all of it — the
//! hashes, every offset and count, the dependency graph — so that the
//! methods that follow can trust the tables. Chunk data is not touched
//! until an asset is read, and is checked against its hash then.

mod stream;

use std::io::{Cursor, Read, Seek, SeekFrom};

use crate::codec;
use crate::error::{PackError, Table};
use crate::format::{ChunkEntry, Codec, Header, CHUNK_ENTRY_LEN, HEADER_LEN, MAX_ALIGNMENT};
use crate::graph;
use crate::hash::{Hash256, Sha256};
use crate::index::{parse_assets, parse_chunks, AssetEntry};

pub use stream::AssetReader;

/// What a reader will put up with, so that a pack cannot make it allocate
/// without bound. One chunk is never more than 16 MiB whatever these say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// The most bytes the chunk table and asset index may take together.
    /// Opening allocates in proportion to this.
    pub max_index_len: u64,
    /// The longest asset [Pack::read] will return whole. A longer one can
    /// still be streamed.
    pub max_asset_len: u64,
    /// The most bytes [Pack::read_with_dependencies] will return in all,
    /// and the most [CookCache::from_pack](crate::CookCache::from_pack)
    /// will hold: both keep several assets in memory at once.
    pub max_closure_len: u64,
    /// The most asset bytes [Pack::verify] will decode and hash in all.
    /// This bounds time, not memory: verifying holds one chunk at a time,
    /// but four bytes of index can name a 16 MiB chunk once more, so
    /// without a ceiling a pack of a megabyte could ask for terabytes of
    /// hashing.
    pub max_verify_len: u64,
}

impl Default for Limits {
    /// 256 MiB of tables, 1 GiB an asset, 4 GiB an asset with its
    /// dependencies, 64 GiB of assets to verify (minutes of hashing; a
    /// larger pack that is trusted that far needs the limit raised).
    fn default() -> Self {
        Self {
            max_index_len: 256 << 20,
            max_asset_len: 1 << 30,
            max_closure_len: 4 << 30,
            max_verify_len: 64 << 30,
        }
    }
}

/// An open pack.
#[derive(Debug)]
pub struct Pack<R> {
    reader: R,
    header: Header,
    limits: Limits,
    chunks: Vec<ChunkEntry>,
    assets: Vec<AssetEntry>,
    /// Each asset's dependencies, as the graph functions want them.
    graph: Vec<Vec<u32>>,
}

impl<'a> Pack<Cursor<&'a [u8]>> {
    /// Opens a pack held in memory, with the default [Limits].
    pub fn from_bytes(bytes: &'a [u8]) -> Result<Self, PackError> {
        Self::open(Cursor::new(bytes))
    }
}

impl<R: Read + Seek> Pack<R> {
    /// Opens a pack with the default [Limits].
    pub fn open(reader: R) -> Result<Self, PackError> {
        Self::open_with(reader, Limits::default())
    }

    /// Opens a pack: reads and checks its header and tables.
    pub fn open_with(mut reader: R, limits: Limits) -> Result<Self, PackError> {
        let actual_len = reader.seek(SeekFrom::End(0))?;
        if actual_len < HEADER_LEN as u64 {
            return Err(PackError::Truncated {
                needed: HEADER_LEN as u64,
                available: actual_len,
            });
        }
        let mut header_bytes = [0u8; HEADER_LEN];
        read_at(&mut reader, 0, &mut header_bytes, actual_len)?;
        let header = Header::decode(&header_bytes)?;

        if !header.alignment.is_power_of_two() || header.alignment > MAX_ALIGNMENT {
            return Err(PackError::BadAlignment {
                alignment: header.alignment,
            });
        }
        if header.file_len > actual_len {
            return Err(PackError::Truncated {
                needed: header.file_len,
                available: actual_len,
            });
        }
        if header.file_len < actual_len {
            return Err(PackError::TrailingData {
                declared: header.file_len,
                actual: actual_len,
            });
        }
        if header.data_offset > header.file_len
            || header.data_offset % u64::from(header.alignment) != 0
        {
            return Err(PackError::BadDataOffset {
                data_offset: header.data_offset,
                file_len: header.file_len,
                alignment: header.alignment,
            });
        }
        // The tables: after the header, the chunk table before the index,
        // both before the chunk data.
        let chunk_table_len = u64::from(header.chunk_count) * CHUNK_ENTRY_LEN as u64;
        let chunk_table_end = header.chunk_table_offset.checked_add(chunk_table_len);
        let chunk_table_end = chunk_table_end
            .filter(|&end| {
                header.chunk_table_offset >= HEADER_LEN as u64 && end <= header.data_offset
            })
            .ok_or(PackError::TableOutOfRange {
                table: Table::Chunks,
                offset: header.chunk_table_offset,
                len: chunk_table_len,
            })?;
        header
            .asset_table_offset
            .checked_add(header.asset_table_len)
            .filter(|&end| {
                header.asset_table_offset >= chunk_table_end && end <= header.data_offset
            })
            .ok_or(PackError::TableOutOfRange {
                table: Table::Assets,
                offset: header.asset_table_offset,
                len: header.asset_table_len,
            })?;
        // Both tables lie inside the file, so this cannot overflow.
        let index_len = chunk_table_len + header.asset_table_len;
        let too_large = PackError::IndexTooLarge {
            len: index_len,
            limit: limits.max_index_len,
        };
        if index_len > limits.max_index_len {
            return Err(too_large);
        }
        let (Ok(chunk_table_len), Ok(asset_table_len)) = (
            usize::try_from(chunk_table_len),
            usize::try_from(header.asset_table_len),
        ) else {
            return Err(too_large);
        };

        let mut chunk_table = vec![0u8; chunk_table_len];
        read_at(
            &mut reader,
            header.chunk_table_offset,
            &mut chunk_table,
            actual_len,
        )?;
        let mut asset_table = vec![0u8; asset_table_len];
        read_at(
            &mut reader,
            header.asset_table_offset,
            &mut asset_table,
            actual_len,
        )?;
        let mut hasher = Sha256::new();
        hasher.update(&chunk_table);
        hasher.update(&asset_table);
        if hasher.finish() != header.table_hash {
            return Err(PackError::TableHashMismatch);
        }

        let chunks = parse_chunks(&chunk_table, &header)?;
        let assets = parse_assets(&asset_table, header.asset_count, &chunks)?;
        let graph: Vec<Vec<u32>> = assets
            .iter()
            .map(|asset| asset.dependencies.clone())
            .collect();
        if let Err(cycle) = graph::dependency_order(&graph) {
            let cycle = cycle
                .iter()
                .map(|&node| assets[node as usize].path.clone())
                .collect();
            return Err(PackError::DependencyCycle { cycle });
        }
        Ok(Self {
            reader,
            header,
            limits,
            chunks,
            assets,
            graph,
        })
    }

    /// The header as it was read.
    pub fn header(&self) -> &Header {
        &self.header
    }

    /// The limits the pack was opened with.
    pub fn limits(&self) -> Limits {
        self.limits
    }

    /// Every asset, in path order. An asset's place here is its number.
    pub fn assets(&self) -> &[AssetEntry] {
        &self.assets
    }

    /// Every asset's path, in order.
    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.assets.iter().map(|asset| asset.path.as_str())
    }

    /// Every chunk, in hash order, which is also the order of their bytes
    /// in the file. An uncompressed chunk's `offset` and `stored_len` say
    /// where its bytes can be used in place in a mapped file.
    pub fn chunks(&self) -> &[ChunkEntry] {
        &self.chunks
    }

    /// The asset at `path`, if there is one.
    pub fn asset(&self, path: &str) -> Option<&AssetEntry> {
        self.number(path)
            .ok()
            .map(|number| &self.assets[number as usize])
    }

    /// The paths the asset at `path` depends on directly, in path order.
    pub fn dependencies(&self, path: &str) -> Result<Vec<&str>, PackError> {
        let number = self.number(path)?;
        Ok(self.graph[number as usize]
            .iter()
            .map(|&dep| self.assets[dep as usize].path.as_str())
            .collect())
    }

    /// The asset at `path` and everything it depends on, directly or not:
    /// each path once, after all of its own dependencies, `path` last. This
    /// is an order the assets can be loaded in.
    pub fn closure(&self, path: &str) -> Result<Vec<&str>, PackError> {
        let number = self.number(path)?;
        Ok(graph::closure(&self.graph, number)
            .iter()
            .map(|&node| self.assets[node as usize].path.as_str())
            .collect())
    }

    /// Gives the reader back.
    pub fn into_inner(self) -> R {
        self.reader
    }

    /// The number of the asset at `path`.
    fn number(&self, path: &str) -> Result<u32, PackError> {
        self.assets
            .binary_search_by(|asset| asset.path.as_str().cmp(path))
            .map(|number| number as u32)
            .map_err(|_| PackError::AssetNotFound {
                path: path.to_owned(),
            })
    }

    /// Reads and decodes one chunk into `raw`, using `stored` as scratch,
    /// and checks it against its name.
    ///
    /// Opening checked the entry, so `stored` grows to at most 16 MiB and
    /// only as far as bytes the file really has; the decoder keeps `raw` to
    /// the declared length.
    fn read_chunk_into(
        &mut self,
        chunk: u32,
        stored: &mut Vec<u8>,
        raw: &mut Vec<u8>,
    ) -> Result<(), PackError> {
        let entry = self.chunks[chunk as usize];
        let target = match entry.codec {
            Codec::Raw => &mut *raw,
            Codec::Lz => &mut *stored,
        };
        target.clear();
        target.resize(entry.stored_len as usize, 0);
        read_at(&mut self.reader, entry.offset, target, self.header.file_len)?;
        if entry.codec == Codec::Lz {
            codec::decompress_into(stored, entry.raw_len as usize, raw)
                .map_err(|source| PackError::Decompress { chunk, source })?;
        }
        if Hash256::of(raw) != entry.hash {
            return Err(PackError::ChunkHashMismatch { chunk });
        }
        Ok(())
    }

    /// One chunk's decoded bytes, checked against its name. `chunk` is a
    /// number into [chunks](Self::chunks); `None` if there is no such chunk.
    pub fn read_chunk(&mut self, chunk: u32) -> Option<Result<Vec<u8>, PackError>> {
        self.chunks.get(chunk as usize)?;
        let (mut stored, mut raw) = (Vec::new(), Vec::new());
        Some(
            self.read_chunk_into(chunk, &mut stored, &mut raw)
                .map(|()| raw),
        )
    }
}

/// Fills `buf` from `offset`. A file that ends early — it was cut short
/// after it was opened, or the reader lied about its length — is
/// [PackError::Truncated].
fn read_at<R: Read + Seek>(
    reader: &mut R,
    offset: u64,
    buf: &mut [u8],
    file_len: u64,
) -> Result<(), PackError> {
    reader.seek(SeekFrom::Start(offset))?;
    reader.read_exact(buf).map_err(|e| match e.kind() {
        std::io::ErrorKind::UnexpectedEof => PackError::Truncated {
            needed: offset.saturating_add(buf.len() as u64),
            available: file_len,
        },
        _ => PackError::Io(e),
    })
}
