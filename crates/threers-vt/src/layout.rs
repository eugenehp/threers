//! The shape of a virtual texture.

use std::fmt;

/// A virtual texture's size and how it is paged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Layout {
    size: u32,
    tile: u32,
    border: u32,
}

/// Why a [`Layout`] cannot be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutError {
    /// The size and the tile must be powers of two, the tile no larger than
    /// the size.
    NotPowersOfTwo,
    /// More than 4096 pages across at mip 0 (the feedback encoding's limit),
    /// or more than 16 mips.
    TooLarge,
    /// A border as wide as the tile, or wider.
    BorderTooWide,
}

impl fmt::Display for LayoutError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotPowersOfTwo => "the size and tile must be powers of two, the tile no larger",
            Self::TooLarge => "over 4096 pages across, or over 16 mips",
            Self::BorderTooWide => "the border must be narrower than the tile",
        })
    }
}

impl std::error::Error for LayoutError {}

impl Layout {
    /// A virtual texture `size` texels square, paged in `tile`-texel squares
    /// each stored with `border` texels of its neighbours round it. Filtering
    /// needs a border of at least one texel to be seamless.
    ///
    /// # Errors
    ///
    /// See [`LayoutError`].
    pub fn new(size: u32, tile: u32, border: u32) -> Result<Self, LayoutError> {
        if !size.is_power_of_two() || !tile.is_power_of_two() || tile > size {
            return Err(LayoutError::NotPowersOfTwo);
        }
        if size / tile > 4096 || (size / tile).trailing_zeros() >= 16 {
            return Err(LayoutError::TooLarge);
        }
        if border >= tile {
            return Err(LayoutError::BorderTooWide);
        }
        Ok(Self { size, tile, border })
    }

    /// Texels across at mip 0.
    pub fn size(&self) -> u32 {
        self.size
    }

    /// Texels across a page, without its border.
    pub fn tile(&self) -> u32 {
        self.tile
    }

    /// Texels of border on each side of a page.
    pub fn border(&self) -> u32 {
        self.border
    }

    /// Texels across a page in the atlas, border included.
    pub fn slot(&self) -> u32 {
        self.tile + 2 * self.border
    }

    /// Mips, down to the one that is a single page.
    pub fn mips(&self) -> u32 {
        (self.size / self.tile).trailing_zeros() + 1
    }

    /// Pages across at `mip`.
    pub fn pages(&self, mip: u32) -> u32 {
        ((self.size / self.tile) >> mip).max(1)
    }

    /// Texels across at `mip`.
    pub fn texels(&self, mip: u32) -> u32 {
        (self.size >> mip).max(1)
    }

    /// The one page of the coarsest mip.
    pub fn root(&self) -> PageId {
        PageId::new(self.mips() - 1, 0, 0)
    }

    /// Whether `page` is in this texture.
    pub fn contains(&self, page: PageId) -> bool {
        u32::from(page.mip) < self.mips()
            && u32::from(page.x) < self.pages(page.mip.into())
            && u32::from(page.y) < self.pages(page.mip.into())
    }

    /// Every page, coarsest mip first.
    pub fn all(&self) -> impl Iterator<Item = PageId> + '_ {
        (0..self.mips()).rev().flat_map(move |mip| {
            let n = self.pages(mip);
            (0..n * n).map(move |i| PageId::new(mip, i % n, i / n))
        })
    }
}

/// One page: its mip, and where it is among that mip's pages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PageId {
    /// 0 is the finest.
    pub mip: u8,
    /// Across.
    pub x: u16,
    /// Down.
    pub y: u16,
}

impl PageId {
    /// A page.
    pub fn new(mip: u32, x: u32, y: u32) -> Self {
        Self {
            mip: mip as u8,
            x: x as u16,
            y: y as u16,
        }
    }

    /// The page of the next coarser mip that covers this one.
    pub fn parent(self) -> Self {
        Self::new(
            u32::from(self.mip) + 1,
            u32::from(self.x) / 2,
            u32::from(self.y) / 2,
        )
    }
}
