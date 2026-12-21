//! Virtual texturing: a texture far larger than GPU memory, of which only the
//! tiles the camera needs are on the GPU.
//!
//! The virtual texture is cut into square **pages** at every mip. A fixed
//! **atlas** on the GPU holds some of them, each with a border of its
//! neighbours' texels so filtering inside it is seamless. A **page table**, a
//! texture with one texel a page and a mip chain like the virtual texture's,
//! says for each page where in the atlas to read: the page itself when it is
//! there, else its nearest coarser ancestor that is. A **feedback** pass draws
//! the scene small with each pixel's page as its colour, and what it shows is
//! what to load next.
//!
//! This crate is the bookkeeping, on plain data: [`Layout`], [`PageCache`],
//! [`PageTable`], [`TileSource`]s, the feedback encoding and [`WGSL`] for
//! the shader side. `threers`'s `virtual_texture` feature puts it on the GPU.
//!
//! ```
//! use threers_vt::*;
//!
//! // 16384 texels square, in pages of 128 with 4-texel borders.
//! let layout = Layout::new(16384, 128, 4).unwrap();
//! assert_eq!(layout.mips(), 8); // 128 pages across at mip 0, 1 at mip 7
//! let mut cache = PageCache::new(layout, 16, 16); // 256 pages on the GPU
//! let mut table = PageTable::new(layout);
//!
//! // The coarsest page is loaded first and kept: everything falls back to it.
//! let first = cache.request([], 8);
//! assert_eq!(first[0].page, layout.root());
//!
//! // A frame's feedback asks for a page; it and its ancestors load.
//! let wanted = PageId::new(0, 37, 90);
//! let loads = cache.request([wanted], 64);
//! assert_eq!(loads.len(), 7);
//! table.update(&cache);
//! assert_eq!(table.entry(wanted).mip, 0);
//! ```

#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod cache;
mod feedback;
mod layout;
mod source;
mod table;

pub use cache::{Load, PageCache};
pub use feedback::{decode, encode, Requests, INVALID};
pub use layout::{Layout, LayoutError, PageId};
pub use source::{FnSource, ImageSource, TileSource};
pub use table::{Entry, PageTable};

/// WGSL for the shader side: `vt_lod`, `vt_sample` and `vt_feedback`. See
/// the comments in it for what each takes.
pub const WGSL: &str = include_str!("vt.wgsl");

#[doc = include_str!("../README.md")]
#[cfg(doctest)]
struct ReadmeDoctests;
