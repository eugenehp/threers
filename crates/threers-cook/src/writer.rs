//! Building a pack from finished assets.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use crate::codec;
use crate::error::BuildError;
use crate::format::{
    align_up, ChunkEntry, Codec, Header, CHUNK_ENTRY_LEN, HEADER_LEN, MAX_ALIGNMENT, MAX_CHUNK_LEN,
    MAX_PATH_LEN,
};
use crate::graph;
use crate::hash::{Hash256, Sha256};
use crate::index::{encode_assets, AssetEntry};

/// How a pack is laid out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PackConfig {
    /// Every chunk's stored bytes start at a multiple of this many bytes
    /// from the start of the file: a power of two from 1 to 65536. Map the
    /// file at a page boundary and an uncompressed chunk is then aligned
    /// in memory to this (or to the page, if that is smaller). 64 suits
    /// reading chunks as typed slices up to cache-line alignment; the page
    /// size lets single chunks be mapped on their own, at the price of
    /// about half a page of zeros per chunk.
    pub alignment: u32,
    /// Assets are cut into chunks of this many bytes (the last one
    /// shorter): 1 to 16 MiB. A reader holds one chunk in memory at a time,
    /// and chunks are what is shared between assets, so smaller chunks
    /// share more and cost more table.
    pub chunk_len: u32,
    /// Whether to compress chunks. A chunk that does not get smaller is
    /// stored as it is regardless.
    pub compress: bool,
}

impl Default for PackConfig {
    /// 64-byte alignment, 64 KiB chunks, compressed.
    fn default() -> Self {
        Self {
            alignment: 64,
            chunk_len: 64 * 1024,
            compress: true,
        }
    }
}

impl PackConfig {
    fn validate(&self) -> Result<(), BuildError> {
        if !self.alignment.is_power_of_two() || self.alignment > MAX_ALIGNMENT {
            return Err(BuildError::BadAlignment {
                alignment: self.alignment,
            });
        }
        if self.chunk_len == 0 || self.chunk_len > MAX_CHUNK_LEN {
            return Err(BuildError::BadChunkLen {
                chunk_len: self.chunk_len,
            });
        }
        Ok(())
    }
}

struct Pending {
    key: Hash256,
    bytes: Vec<u8>,
    dependencies: BTreeSet<String>,
}

/// Collects assets and writes them as one pack.
///
/// The pack is a function of the set of assets and the configuration: the
/// order they were added in leaves no trace, because assets are written in
/// path order and chunks in hash order.
#[derive(Default)]
pub struct PackBuilder {
    config: PackConfig,
    assets: BTreeMap<String, Pending>,
}

impl PackBuilder {
    /// An empty pack to be laid out as `config` says.
    pub fn new(config: PackConfig) -> Self {
        Self {
            config,
            assets: BTreeMap::new(),
        }
    }

    /// Adds an asset: its path, the cook key it was made under (any value;
    /// the pack only carries it), its bytes, and the paths it depends on.
    /// Dependencies may be added after their dependents; they are resolved
    /// in [build](Self::build).
    pub fn add<I, S>(
        &mut self,
        path: &str,
        key: Hash256,
        bytes: Vec<u8>,
        dependencies: I,
    ) -> Result<(), BuildError>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        if path.is_empty() {
            return Err(BuildError::EmptyPath);
        }
        if path.len() > MAX_PATH_LEN {
            return Err(BuildError::PathTooLong {
                path: path.to_owned(),
            });
        }
        if self.assets.contains_key(path) {
            return Err(BuildError::DuplicateAsset {
                path: path.to_owned(),
            });
        }
        let dependencies = dependencies.into_iter().map(Into::into).collect();
        self.assets.insert(
            path.to_owned(),
            Pending {
                key,
                bytes,
                dependencies,
            },
        );
        Ok(())
    }

    /// The pack's bytes.
    pub fn build(&self) -> Result<Vec<u8>, BuildError> {
        self.config.validate()?;
        let paths: Vec<&str> = self.assets.keys().map(String::as_str).collect();
        let asset_count =
            u32::try_from(paths.len()).map_err(|_| BuildError::TooMany { what: "assets" })?;

        // Dependencies as asset numbers. A BTreeSet walks in path order and
        // numbers are given in path order, so each list comes out ascending.
        let mut graph_deps: Vec<Vec<u32>> = Vec::with_capacity(paths.len());
        for (path, pending) in &self.assets {
            let mut list = Vec::with_capacity(pending.dependencies.len());
            for dependency in &pending.dependencies {
                let number = paths.binary_search(&dependency.as_str()).map_err(|_| {
                    BuildError::UnknownDependency {
                        asset: path.clone(),
                        dependency: dependency.clone(),
                    }
                })?;
                list.push(number as u32);
            }
            graph_deps.push(list);
        }
        graph::dependency_order(&graph_deps).map_err(|cycle| BuildError::Cycle {
            cycle: cycle
                .iter()
                .map(|&node| paths[node as usize].to_owned())
                .collect(),
        })?;

        // Cut every asset into chunks and keep one copy of each distinct
        // chunk, in hash order.
        let chunk_len = self.config.chunk_len as usize;
        let mut unique: BTreeMap<Hash256, &[u8]> = BTreeMap::new();
        let mut cut: Vec<(Hash256, Vec<Hash256>)> = Vec::with_capacity(paths.len());
        for pending in self.assets.values() {
            let mut whole = Sha256::new();
            let mut names = Vec::with_capacity(pending.bytes.len().div_ceil(chunk_len));
            for piece in pending.bytes.chunks(chunk_len) {
                whole.update(piece);
                let name = Hash256::of(piece);
                unique.entry(name).or_insert(piece);
                names.push(name);
            }
            cut.push((whole.finish(), names));
        }
        let names: Vec<Hash256> = unique.keys().copied().collect();
        let chunk_count =
            u32::try_from(names.len()).map_err(|_| BuildError::TooMany { what: "chunks" })?;

        let mut entries = Vec::with_capacity(paths.len());
        for ((pending, (hash, chunk_names)), dependencies) in
            self.assets.values().zip(cut).zip(graph_deps)
        {
            u32::try_from(chunk_names.len()).map_err(|_| BuildError::TooMany {
                what: "chunks in an asset",
            })?;
            // Every name was put in `unique` above, so the search finds it.
            let chunks = chunk_names
                .iter()
                .filter_map(|name| names.binary_search(name).ok())
                .map(|n| n as u32);
            entries.push(AssetEntry {
                path: String::new(),
                key: pending.key,
                hash,
                len: pending.bytes.len() as u64,
                chunks: chunks.collect(),
                dependencies,
            });
        }
        for (entry, path) in entries.iter_mut().zip(&paths) {
            entry.path = (*path).to_owned();
        }

        let stored: Vec<(Codec, Cow<'_, [u8]>)> = unique
            .values()
            .map(|&raw| {
                if self.config.compress {
                    let packed = codec::compress(raw);
                    if packed.len() < raw.len() {
                        return (Codec::Lz, Cow::Owned(packed));
                    }
                }
                (Codec::Raw, Cow::Borrowed(raw))
            })
            .collect();

        // Lay the file out. The index does not mention offsets, so it can be
        // written before the chunks are placed.
        let mut index = Vec::new();
        encode_assets(&entries, &mut index);
        let too_big = || BuildError::TooMany { what: "bytes" };
        let chunk_table_offset = HEADER_LEN as u64;
        let asset_table_offset = chunk_table_offset + names.len() as u64 * CHUNK_ENTRY_LEN as u64;
        let tables_end = asset_table_offset + index.len() as u64;
        let data_offset = align_up(tables_end, self.config.alignment).ok_or_else(too_big)?;
        let mut end = data_offset;
        let mut table = Vec::with_capacity(names.len() * CHUNK_ENTRY_LEN);
        for ((name, raw), (codec, bytes)) in unique.iter().zip(&stored) {
            let offset = align_up(end, self.config.alignment).ok_or_else(too_big)?;
            end = offset + bytes.len() as u64;
            ChunkEntry {
                hash: *name,
                offset,
                stored_len: bytes.len() as u32,
                raw_len: raw.len() as u32,
                codec: *codec,
            }
            .encode(&mut table);
        }

        let mut tables = Sha256::new();
        tables.update(&table);
        tables.update(&index);
        let header = Header {
            alignment: self.config.alignment,
            chunk_count,
            asset_count,
            chunk_table_offset,
            asset_table_offset,
            asset_table_len: index.len() as u64,
            data_offset,
            file_len: end,
            table_hash: tables.finish(),
        };

        let mut out = Vec::with_capacity(usize::try_from(end).map_err(|_| too_big())?);
        out.extend_from_slice(&header.encode());
        out.extend_from_slice(&table);
        out.extend_from_slice(&index);
        out.resize(data_offset as usize, 0);
        for (_, bytes) in &stored {
            // Zeros up to the next multiple of the alignment.
            let padded = out.len().next_multiple_of(self.config.alignment as usize);
            out.resize(padded, 0);
            out.extend_from_slice(bytes);
        }
        Ok(out)
    }
}
