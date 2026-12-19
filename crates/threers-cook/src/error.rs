//! Every way a pack can fail to be built, cooked or read.

use std::fmt;
use std::io;

use crate::codec::CodecError;

/// Which of a pack's two tables an error is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Table {
    /// The chunk table.
    Chunks,
    /// The asset index.
    Assets,
}

/// What is wrong with an entry of the asset index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndexFault {
    /// The index ends inside the entry.
    Truncated,
    /// The path is empty.
    EmptyPath,
    /// The path is longer than the format allows.
    PathTooLong,
    /// The path is not UTF-8.
    PathNotUtf8,
    /// The path does not sort after the entry before it. Paths are kept in
    /// strictly ascending byte order, which also rules out duplicates.
    PathsOutOfOrder,
    /// A chunk number is not in the chunk table.
    ChunkOutOfRange,
    /// The chunks' lengths do not add up to the asset's declared length.
    LengthMismatch,
    /// A dependency number is not in the index.
    DependencyOutOfRange,
    /// The dependencies are not in strictly ascending order.
    DependenciesOutOfOrder,
    /// The asset lists itself as a dependency.
    SelfDependency,
    /// Bytes are left over after the last entry.
    TrailingBytes,
}

/// Why a pack could not be opened or read.
#[derive(Debug)]
pub enum PackError {
    /// The reader underneath failed.
    Io(io::Error),
    /// The file is shorter than it has to be: `needed` bytes where only
    /// `available` exist.
    Truncated { needed: u64, available: u64 },
    /// The file does not start with the pack magic.
    BadMagic { found: [u8; 8] },
    /// The file is a pack of a version this reader does not know.
    UnsupportedVersion { found: u32 },
    /// The header does not hash to the digest it carries.
    HeaderHashMismatch,
    /// The alignment is not a power of two the format allows.
    BadAlignment { alignment: u32 },
    /// The file is longer than its header says it is.
    TrailingData { declared: u64, actual: u64 },
    /// The chunk data starts past the end of the file or off the alignment.
    BadDataOffset {
        data_offset: u64,
        file_len: u64,
        alignment: u32,
    },
    /// A table does not lie between the header and the chunk data, or runs
    /// into the other table.
    TableOutOfRange { table: Table, offset: u64, len: u64 },
    /// The tables are larger than [Limits::max_index_len](crate::Limits).
    IndexTooLarge { len: u64, limit: u64 },
    /// The tables do not hash to the digest the header carries.
    TableHashMismatch,
    /// Chunk hashes are not in strictly ascending order.
    ChunksOutOfOrder { chunk: u32 },
    /// A chunk names a compression scheme this reader does not know.
    UnknownCodec { chunk: u32, codec: u32 },
    /// A chunk entry's reserved field is not zero.
    ReservedNotZero { chunk: u32 },
    /// A chunk's lengths cannot be true: empty, over the format's maximum,
    /// stored uncompressed at a different length, or compressed by more
    /// than the codec can manage.
    BadChunkLength {
        chunk: u32,
        stored_len: u32,
        raw_len: u32,
    },
    /// A chunk does not start on the pack's alignment.
    ChunkMisaligned {
        chunk: u32,
        offset: u64,
        alignment: u32,
    },
    /// A chunk's bytes lie before the data region, past the end of the
    /// file, or over the chunk before it.
    ChunkOutOfRange {
        chunk: u32,
        offset: u64,
        stored_len: u32,
    },
    /// An entry of the asset index is malformed. `asset` counts entries
    /// from zero.
    BadIndex { asset: u32, fault: IndexFault },
    /// Assets depend on each other in a ring. The paths are in order, each
    /// depending on the next and the last on the first.
    DependencyCycle { cycle: Vec<String> },
    /// A chunk's bytes do not hash to its name.
    ChunkHashMismatch { chunk: u32 },
    /// A compressed chunk does not decode to the length the table gives.
    Decompress { chunk: u32, source: CodecError },
    /// An asset's bytes do not hash to the digest in the index.
    AssetHashMismatch { path: String },
    /// The pack holds no asset at this path.
    AssetNotFound { path: String },
    /// An asset is longer than [Limits::max_asset_len](crate::Limits).
    AssetTooLarge { path: String, len: u64, limit: u64 },
    /// An asset and its dependencies together are longer than
    /// [Limits::max_closure_len](crate::Limits).
    ClosureTooLarge { path: String, len: u64, limit: u64 },
    /// All the pack's assets together are longer than the limit an
    /// operation over the whole pack works under:
    /// [Limits::max_verify_len](crate::Limits) for verifying,
    /// [Limits::max_closure_len](crate::Limits) for loading it as a cache.
    TotalTooLarge { len: u64, limit: u64 },
    /// A byte between the pack's parts, which should be zero padding, is not.
    NonZeroPadding { offset: u64 },
    /// The stream already returned an error and has nothing more to give.
    StreamFailed { path: String },
}

impl fmt::Display for PackError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "reading the pack failed: {e}"),
            Self::Truncated { needed, available } => {
                write!(f, "the pack is truncated: {needed} bytes needed, {available} present")
            }
            Self::BadMagic { found } => write!(f, "not a pack: it starts with {found:02x?}"),
            Self::UnsupportedVersion { found } => write!(f, "pack version {found} is not supported"),
            Self::HeaderHashMismatch => write!(f, "the pack header is corrupt: its hash does not match"),
            Self::BadAlignment { alignment } => write!(f, "alignment {alignment} is not an allowed power of two"),
            Self::TrailingData { declared, actual } => {
                write!(f, "the pack says it is {declared} bytes but the file is {actual}")
            }
            Self::BadDataOffset { data_offset, file_len, alignment } => write!(
                f,
                "chunk data at offset {data_offset} is outside the {file_len}-byte file or off its {alignment}-byte alignment"
            ),
            Self::TableOutOfRange { table, offset, len } => {
                let name = match table {
                    Table::Chunks => "chunk table",
                    Table::Assets => "asset index",
                };
                write!(f, "the {name} ({len} bytes at offset {offset}) is out of range")
            }
            Self::IndexTooLarge { len, limit } => {
                write!(f, "the pack's tables are {len} bytes, over the limit of {limit}")
            }
            Self::TableHashMismatch => write!(f, "the pack's tables are corrupt: their hash does not match"),
            Self::ChunksOutOfOrder { chunk } => write!(f, "chunk {chunk} is out of hash order"),
            Self::UnknownCodec { chunk, codec } => write!(f, "chunk {chunk} uses unknown codec {codec}"),
            Self::ReservedNotZero { chunk } => write!(f, "chunk {chunk} has a non-zero reserved field"),
            Self::BadChunkLength { chunk, stored_len, raw_len } => {
                write!(f, "chunk {chunk} cannot be {stored_len} bytes stored and {raw_len} bytes decoded")
            }
            Self::ChunkMisaligned { chunk, offset, alignment } => {
                write!(f, "chunk {chunk} at offset {offset} is off the {alignment}-byte alignment")
            }
            Self::ChunkOutOfRange { chunk, offset, stored_len } => {
                write!(f, "chunk {chunk} ({stored_len} bytes at offset {offset}) is out of range")
            }
            Self::BadIndex { asset, fault } => write!(f, "asset index entry {asset} is malformed: {fault:?}"),
            Self::DependencyCycle { cycle } => write!(f, "assets depend on each other in a cycle: {}", Ring(cycle)),
            Self::ChunkHashMismatch { chunk } => write!(f, "chunk {chunk} is corrupt: its hash does not match"),
            Self::Decompress { chunk, source } => write!(f, "chunk {chunk} does not decompress: {source}"),
            Self::AssetHashMismatch { path } => write!(f, "asset {path:?} is corrupt: its hash does not match"),
            Self::AssetNotFound { path } => write!(f, "the pack has no asset {path:?}"),
            Self::AssetTooLarge { path, len, limit } => {
                write!(f, "asset {path:?} is {len} bytes, over the limit of {limit}")
            }
            Self::ClosureTooLarge { path, len, limit } => {
                write!(f, "asset {path:?} and its dependencies are {len} bytes, over the limit of {limit}")
            }
            Self::TotalTooLarge { len, limit } => {
                write!(f, "the pack's assets are {len} bytes in all, over the limit of {limit}")
            }
            Self::NonZeroPadding { offset } => write!(f, "padding byte at offset {offset} is not zero"),
            Self::StreamFailed { path } => write!(f, "the stream of asset {path:?} already failed"),
        }
    }
}

impl std::error::Error for PackError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(e) => Some(e),
            Self::Decompress { source, .. } => Some(source),
            _ => None,
        }
    }
}

impl From<io::Error> for PackError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

/// Why a pack could not be built.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BuildError {
    /// The alignment is not a power of two from 1 to
    /// [MAX_ALIGNMENT](crate::format::MAX_ALIGNMENT).
    BadAlignment { alignment: u32 },
    /// The chunk length is not from 1 to
    /// [MAX_CHUNK_LEN](crate::format::MAX_CHUNK_LEN).
    BadChunkLen { chunk_len: u32 },
    /// An asset's path is empty.
    EmptyPath,
    /// An asset's path is longer than
    /// [MAX_PATH_LEN](crate::format::MAX_PATH_LEN) bytes.
    PathTooLong { path: String },
    /// Two assets were added at one path.
    DuplicateAsset { path: String },
    /// An asset depends on a path that was never added.
    UnknownDependency { asset: String, dependency: String },
    /// Assets depend on each other in a ring. The paths are in order, each
    /// depending on the next and the last on the first.
    Cycle { cycle: Vec<String> },
    /// More assets, chunks, or chunks or dependencies in one asset, than
    /// the format's 32-bit counts hold.
    TooMany { what: &'static str },
}

impl fmt::Display for BuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadAlignment { alignment } => {
                write!(f, "alignment {alignment} is not an allowed power of two")
            }
            Self::BadChunkLen { chunk_len } => write!(f, "chunk length {chunk_len} is not allowed"),
            Self::EmptyPath => write!(f, "an asset path is empty"),
            Self::PathTooLong { path } => {
                write!(f, "asset path of {} bytes is too long", path.len())
            }
            Self::DuplicateAsset { path } => write!(f, "asset {path:?} was added twice"),
            Self::UnknownDependency { asset, dependency } => {
                write!(
                    f,
                    "asset {asset:?} depends on {dependency:?}, which does not exist"
                )
            }
            Self::Cycle { cycle } => {
                write!(f, "assets depend on each other in a cycle: {}", Ring(cycle))
            }
            Self::TooMany { what } => write!(f, "too many {what} for a pack"),
        }
    }
}

impl std::error::Error for BuildError {}

/// What an importer fails with: any error of its own.
pub type ImportError = Box<dyn std::error::Error + Send + Sync + 'static>;

/// Why a cook failed.
#[derive(Debug)]
pub enum CookError {
    /// Two importers were registered under one id.
    DuplicateImporter { id: String },
    /// Two assets were declared at one path.
    DuplicateAsset { path: String },
    /// No asset is declared at this path.
    UnknownAsset { path: String },
    /// An asset names an importer that was never registered.
    UnknownImporter { asset: String, importer: String },
    /// An asset depends on a path that was never declared.
    UnknownDependency { asset: String, dependency: String },
    /// Assets depend on each other in a ring. The paths are in order, each
    /// depending on the next and the last on the first; the ring starts at
    /// its alphabetically first path.
    Cycle { cycle: Vec<String> },
    /// An importer failed on an asset.
    Import {
        asset: String,
        importer: String,
        source: ImportError,
    },
    /// The cooked assets could not be packed.
    Build(BuildError),
}

impl fmt::Display for CookError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DuplicateImporter { id } => write!(f, "importer {id:?} was registered twice"),
            Self::DuplicateAsset { path } => write!(f, "asset {path:?} was declared twice"),
            Self::UnknownAsset { path } => write!(f, "no asset {path:?} is declared"),
            Self::UnknownImporter { asset, importer } => {
                write!(
                    f,
                    "asset {asset:?} wants importer {importer:?}, which is not registered"
                )
            }
            Self::UnknownDependency { asset, dependency } => {
                write!(
                    f,
                    "asset {asset:?} depends on {dependency:?}, which is not declared"
                )
            }
            Self::Cycle { cycle } => {
                write!(f, "assets depend on each other in a cycle: {}", Ring(cycle))
            }
            Self::Import {
                asset,
                importer,
                source,
            } => {
                write!(
                    f,
                    "importer {importer:?} failed on asset {asset:?}: {source}"
                )
            }
            Self::Build(e) => write!(f, "packing failed: {e}"),
        }
    }
}

impl std::error::Error for CookError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Import { source, .. } => Some(source.as_ref()),
            Self::Build(e) => Some(e),
            _ => None,
        }
    }
}

impl From<BuildError> for CookError {
    fn from(e: BuildError) -> Self {
        match e {
            // The cooker's own words for what it checks before packing.
            BuildError::Cycle { cycle } => Self::Cycle { cycle },
            other => Self::Build(other),
        }
    }
}

/// A cycle written as `a -> b -> a`.
struct Ring<'a>(&'a [String]);

impl fmt::Display for Ring<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for path in self.0 {
            write!(f, "{path} -> ")?;
        }
        match self.0.first() {
            Some(first) => write!(f, "{first}"),
            None => Ok(()),
        }
    }
}
