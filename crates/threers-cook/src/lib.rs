//! Cooked asset packs: the build side of an asset pipeline. See the README
//! for an example.
//!
//! A **pack** is one file holding many assets. Each asset is cut into
//! chunks, each chunk is named by the SHA-256 of its bytes, and a chunk is
//! stored once however many assets contain it. Chunks are compressed one
//! by one, so an asset can be read a chunk at a time, and each starts on
//! an alignment boundary, so an uncompressed one can be used in place in a
//! mapped file. An index maps each path to its chunks and to the assets it
//! depends on. [mod@format] has the layout byte by byte.
//!
//! - [Cooker] turns declared sources into a pack, running an [Importer]
//!   only for the assets whose inputs changed since the [CookCache] last
//!   saw them — an asset's own, or those of anything it depends on.
//! - [Wedge] declares the same few assets once for each of many settings —
//!   a parameter sweep — sharing whatever two settings have in common.
//! - [PackBuilder] writes a pack from bytes that are already cooked.
//! - [Pack] opens one, from memory or anything that reads and seeks, and
//!   reads assets whole, with their dependencies, or as a stream.
//!
//! Two things hold throughout. **Packs are deterministic**: the same
//! assets and configuration give the same bytes, whatever order they were
//! declared in and whatever the cache held. **Readers trust nothing**: a
//! pack is checked against its hashes and every count and offset against
//! the file before it is believed, so a damaged or hostile file is a
//! [PackError], not a panic, an endless loop or an allocation sized by
//! the attacker.

#![forbid(unsafe_code)]

pub mod codec;
pub mod format;

mod cook;
mod error;
mod graph;
mod hash;
mod index;
mod reader;
mod wedge;
mod writer;

pub use codec::CodecError;
pub use cook::{AssetDecl, CookCache, CookOutput, Cooker, FnImporter, ImportInput, Importer};
pub use error::{BuildError, CookError, ImportError, IndexFault, PackError, Table};
pub use format::{ChunkEntry, Codec, Header};
pub use hash::{Hash256, Sha256};
pub use index::AssetEntry;
pub use reader::{AssetReader, Limits, Pack};
pub use wedge::{Wedge, WedgeError, WedgePlan, WedgeStage, WedgeVariant, DEFAULT_VARIANT_LIMIT};
pub use writer::{PackBuilder, PackConfig};

/// Compiles and runs the README's example with the tests.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
