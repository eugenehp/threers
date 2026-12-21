//! Which pages are in the atlas, and which go next.

use crate::layout::{Layout, PageId};
use std::collections::HashMap;

/// One page to put in the atlas: read it from a [`TileSource`](crate::TileSource)
/// and copy it to `slot`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Load {
    /// The page.
    pub page: PageId,
    /// Which atlas square, across and down.
    pub slot: (u32, u32),
    /// What was there before, now gone from the atlas.
    pub evicted: Option<PageId>,
}

/// The atlas's contents. Pages a frame asks for are loaded coarsest first, so
/// a page's ancestors are there before it and something always stands in
/// while it streams; when the atlas is full, the page unused for longest
/// makes room. The coarsest page is loaded first and never leaves.
#[derive(Debug, Clone)]
pub struct PageCache {
    layout: Layout,
    across: u32,
    slots: Vec<Option<PageId>>,
    resident: HashMap<PageId, usize>,
    /// The frame each slot's page was last asked for.
    used: Vec<u64>,
    frame: u64,
    short: usize,
}

impl PageCache {
    /// An empty atlas `across` by `down` pages. It needs room for the
    /// coarsest page, so at least one slot.
    pub fn new(layout: Layout, across: u32, down: u32) -> Self {
        let n = (across.max(1) * down.max(1)) as usize;
        Self {
            layout,
            across: across.max(1),
            slots: vec![None; n],
            resident: HashMap::new(),
            used: vec![0; n],
            frame: 0,
            short: 0,
        }
    }

    /// The layout it pages.
    pub fn layout(&self) -> Layout {
        self.layout
    }

    /// Slots across and down.
    pub fn size(&self) -> (u32, u32) {
        (self.across, self.slots.len() as u32 / self.across)
    }

    /// Where a page is, if it is in the atlas.
    pub fn slot(&self, page: PageId) -> Option<(u32, u32)> {
        self.resident.get(&page).map(|&s| self.at(s))
    }

    /// How many pages are in the atlas.
    pub fn len(&self) -> usize {
        self.resident.len()
    }

    /// Whether the atlas is empty.
    pub fn is_empty(&self) -> bool {
        self.resident.is_empty()
    }

    /// Pages the last frame asked for that had no room, every slot being in
    /// use that frame: the atlas is too small for the view.
    pub fn short(&self) -> usize {
        self.short
    }

    fn at(&self, slot: usize) -> (u32, u32) {
        (slot as u32 % self.across, slot as u32 / self.across)
    }

    /// One frame: marks `wanted` and their ancestors as in use, and returns up
    /// to `budget` pages to load, coarsest first and the most wanted first
    /// within a mip. Pages outside the layout are ignored.
    pub fn request(
        &mut self,
        wanted: impl IntoIterator<Item = PageId>,
        budget: usize,
    ) -> Vec<Load> {
        self.frame += 1;
        let root = self.layout.root();
        let mut asked: HashMap<PageId, u32> = HashMap::new();
        *asked.entry(root).or_default() += 1;
        for page in wanted {
            if !self.layout.contains(page) {
                continue;
            }
            let mut p = page;
            loop {
                *asked.entry(p).or_default() += 1;
                if p == root {
                    break;
                }
                p = p.parent();
            }
        }
        for page in asked.keys() {
            if let Some(&s) = self.resident.get(page) {
                self.used[s] = self.frame;
            }
        }
        let mut missing: Vec<(PageId, u32)> = asked
            .into_iter()
            .filter(|(p, _)| !self.resident.contains_key(p))
            .collect();
        missing.sort_by(|a, b| {
            b.0.mip
                .cmp(&a.0.mip)
                .then(b.1.cmp(&a.1))
                .then(a.0.cmp(&b.0))
        });
        let mut loads = Vec::new();
        self.short = 0;
        for (page, _) in missing {
            if loads.len() >= budget {
                break;
            }
            // A free slot, or the one unused longest, as long as it was not
            // asked for this frame. The root never leaves.
            let slot = (0..self.slots.len())
                .filter(|&s| self.slots[s] != Some(root))
                .filter(|&s| self.slots[s].is_none() || self.used[s] < self.frame)
                .min_by_key(|&s| (self.slots[s].is_some(), self.used[s], s));
            let Some(slot) = slot else {
                self.short += 1;
                continue;
            };
            let evicted = self.slots[slot].take();
            if let Some(old) = evicted {
                self.resident.remove(&old);
            }
            self.slots[slot] = Some(page);
            self.resident.insert(page, slot);
            self.used[slot] = self.frame;
            loads.push(Load {
                page,
                slot: self.at(slot),
                evicted,
            });
        }
        loads
    }
}
