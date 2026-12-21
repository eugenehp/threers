//! Where to read each page.

use crate::cache::PageCache;
use crate::layout::{Layout, PageId};

/// Where a page's texels are: an atlas slot holding the page or its nearest
/// coarser ancestor in the atlas, and which mip that is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Entry {
    /// The slot, across.
    pub x: u8,
    /// The slot, down.
    pub y: u8,
    /// The mip of the page in the slot: the page's own, or coarser.
    pub mip: u8,
}

/// The page table: an entry for every page of every mip, as the GPU reads it,
/// one RGBA8 texel each (slot across, slot down, mip, 255) and a mip level a
/// mip.
#[derive(Debug, Clone)]
pub struct PageTable {
    layout: Layout,
    mips: Vec<Vec<Entry>>,
}

impl PageTable {
    /// Every entry pointing at slot (0, 0), the coarsest page's place once
    /// it is loaded.
    pub fn new(layout: Layout) -> Self {
        let root = layout.root().mip;
        Self {
            layout,
            mips: (0..layout.mips())
                .map(|m| {
                    let n = layout.pages(m) as usize;
                    vec![
                        Entry {
                            x: 0,
                            y: 0,
                            mip: root
                        };
                        n * n
                    ]
                })
                .collect(),
        }
    }

    /// A page's entry.
    pub fn entry(&self, page: PageId) -> Entry {
        let n = self.layout.pages(page.mip.into()) as usize;
        self.mips[page.mip as usize][page.y as usize * n + page.x as usize]
    }

    /// Brings every entry up to date with the atlas, and returns for each mip
    /// the rows that changed, as `first..end`, empty where none did: what to
    /// upload. Slots past 255 across or down cannot be addressed.
    pub fn update(&mut self, cache: &PageCache) -> Vec<std::ops::Range<u32>> {
        let mut changed = vec![0..0; self.mips.len()];
        for mip in (0..self.layout.mips()).rev() {
            let n = self.layout.pages(mip);
            let mut first = u32::MAX;
            let mut last = 0;
            for y in 0..n {
                for x in 0..n {
                    let page = PageId::new(mip, x, y);
                    let entry = match cache.slot(page) {
                        Some((sx, sy)) => Entry {
                            x: sx as u8,
                            y: sy as u8,
                            mip: mip as u8,
                        },
                        None if mip + 1 < self.layout.mips() => self.entry(page.parent()),
                        None => Entry::default(),
                    };
                    let at = (y * n + x) as usize;
                    if self.mips[mip as usize][at] != entry {
                        self.mips[mip as usize][at] = entry;
                        first = first.min(y);
                        last = last.max(y + 1);
                    }
                }
            }
            if first < last {
                changed[mip as usize] = first..last;
            }
        }
        changed
    }

    /// One mip's entries as RGBA8 texels, row by row.
    pub fn texels(&self, mip: u32) -> Vec<u8> {
        self.mips[mip as usize]
            .iter()
            .flat_map(|e| [e.x, e.y, e.mip, 255])
            .collect()
    }
}
