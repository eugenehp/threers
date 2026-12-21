//! The page cache and table against what they stand for: reading a texel
//! through the table and the atlas gives the virtual texture's texel at the
//! mip the table names, and that mip is the finest one in the atlas.

use std::collections::HashMap;
use threers_vt::*;

/// A small xorshift, so the runs are the same every time.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u32) -> u32 {
        (self.next() % u64::from(n)) as u32
    }
}

fn image(layout: &Layout, rng: &mut Rng) -> ImageSource {
    let n = layout.size();
    let rgba = (0..n * n * 4).map(|_| rng.below(256) as u8).collect();
    ImageSource::new(layout, rgba)
}

/// The atlas as the GPU would hold it, filled from loads.
struct Atlas {
    w: u32,
    texels: Vec<u8>,
}

impl Atlas {
    fn new(layout: &Layout, cache: &PageCache) -> Self {
        let (a, d) = cache.size();
        let w = a * layout.slot();
        Self {
            w,
            texels: vec![0; (w * d * layout.slot() * 4) as usize],
        }
    }
    fn load(&mut self, layout: &Layout, source: &dyn TileSource, load: &Load) {
        let tile = source.tile(layout, load.page);
        let s = layout.slot();
        for j in 0..s {
            for i in 0..s {
                let to = (((load.slot.1 * s + j) * self.w + load.slot.0 * s + i) * 4) as usize;
                let from = ((j * s + i) * 4) as usize;
                self.texels[to..to + 4].copy_from_slice(&tile[from..from + 4]);
            }
        }
    }
    fn texel(&self, x: u32, y: u32) -> [u8; 4] {
        let at = ((y * self.w + x) * 4) as usize;
        self.texels[at..at + 4].try_into().unwrap()
    }
}

/// What the shader's `vt_read` does, at texel centres: the atlas texel for
/// virtual texel (x, y) of `mip`, and the mip it came from.
fn read(
    layout: &Layout,
    table: &PageTable,
    atlas: &Atlas,
    mip: u32,
    x: u32,
    y: u32,
) -> ([u8; 4], u32) {
    let tile = layout.tile();
    let page = PageId::new(mip, x / tile, y / tile);
    let e = table.entry(page);
    let held = u32::from(e.mip);
    let (hx, hy) = (x >> (held - mip), y >> (held - mip));
    let (cx, cy) = (hx / tile * tile, hy / tile * tile);
    let s = layout.slot();
    let px = u32::from(e.x) * s + layout.border() + hx - cx;
    let py = u32::from(e.y) * s + layout.border() + hy - cy;
    (atlas.texel(px, py), held)
}

#[test]
fn reads_through_the_table_are_the_textures_texels() {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    for round in 0..40 {
        let tile = 1 << (2 + rng.below(3)); // 4, 8 or 16
        let size = tile << rng.below(5); // up to 16 pages across
        let layout = Layout::new(size, tile, rng.below(tile.min(4))).unwrap();
        let source = image(&layout, &mut rng);
        let (a, d) = (1 + rng.below(6), 1 + rng.below(6));
        let mut cache = PageCache::new(layout, a, d);
        let mut table = PageTable::new(layout);
        let mut atlas = Atlas::new(&layout, &cache);
        let mut held: HashMap<PageId, (u32, u32)> = HashMap::new();
        for frame in 0..30 {
            // A view: a cluster of pages at one mip, as a camera sees.
            let mip = rng.below(layout.mips());
            let n = layout.pages(mip);
            let (cx, cy) = (rng.below(n), rng.below(n));
            let wanted: Vec<PageId> = (0..rng.below(12))
                .map(|_| {
                    let x = (cx + rng.below(3)).min(n - 1);
                    let y = (cy + rng.below(3)).min(n - 1);
                    PageId::new(mip, x, y)
                })
                .collect();
            let budget = 1 + rng.below(8) as usize;
            let loads = cache.request(wanted.iter().copied(), budget);
            assert!(loads.len() <= budget);
            for load in &loads {
                // Nothing this frame wants is thrown out for something else.
                if let Some(old) = load.evicted {
                    assert!(
                        !wanted.iter().any(|w| {
                            let mut p = *w;
                            while p != old && u32::from(p.mip) + 1 < layout.mips() {
                                p = p.parent();
                            }
                            p == old
                        }),
                        "round {round} frame {frame}: evicted {old:?}, wanted this frame"
                    );
                    held.remove(&old);
                }
                atlas.load(&layout, &source, load);
                held.insert(load.page, load.slot);
            }
            // The coarsest page is always there, once there is room for it.
            assert!(cache.slot(layout.root()).is_some());
            table.update(&cache);

            for page in layout.all() {
                let e = table.entry(page);
                // The finest of the page and its ancestors that is held.
                let mut want = page;
                while !held.contains_key(&want) {
                    want = want.parent();
                }
                assert_eq!(u32::from(e.mip), u32::from(want.mip), "{page:?}");
                assert_eq!((u32::from(e.x), u32::from(e.y)), held[&want]);
            }
            // Every texel of every mip reads as the texture's own, at the
            // mip the table gives.
            for mip in 0..layout.mips() {
                let n = layout.texels(mip);
                for _ in 0..64 {
                    let (x, y) = (rng.below(n), rng.below(n));
                    let (got, at) = read(&layout, &table, &atlas, mip, x, y);
                    let want = source.texel(at, x >> (at - mip), y >> (at - mip));
                    assert_eq!(
                        got, want,
                        "round {round} frame {frame} mip {mip} ({x}, {y})"
                    );
                }
            }
        }
    }
}

/// Bilinear filtering inside a page's square of the atlas, up to half a texel
/// past its edge, is the texture's own bilinear filtering (edges clamped):
/// the border carries the neighbours.
#[test]
fn borders_make_filtering_seamless() {
    let mut rng = Rng(7);
    let layout = Layout::new(64, 16, 2).unwrap();
    let source = image(&layout, &mut rng);
    let tex = |mip: u32, x: i64, y: i64| {
        let last = i64::from(layout.texels(mip)) - 1;
        source.texel(mip, x.clamp(0, last) as u32, y.clamp(0, last) as u32)
    };
    for page in layout.all() {
        let tile = source.tile(&layout, page);
        let s = i64::from(layout.slot());
        let at = |i: i64, j: i64| -> [u8; 4] {
            let k = ((j * s + i) * 4) as usize;
            tile[k..k + 4].try_into().unwrap()
        };
        let b = i64::from(layout.border());
        let t = i64::from(layout.tile());
        for j in -1..=t {
            for i in -1..=t {
                let vx = i64::from(page.x) * t + i;
                let vy = i64::from(page.y) * t + j;
                assert_eq!(
                    at(i + b, j + b),
                    tex(page.mip.into(), vx, vy),
                    "{page:?} ({i}, {j})"
                );
            }
        }
    }
}

#[test]
fn feedback_round_trips() {
    let mut texels = Vec::new();
    let pages = [
        PageId::new(0, 0, 0),
        PageId::new(0, 4095, 4095),
        PageId::new(3, 300, 17),
        PageId::new(15, 0, 0),
        PageId::new(3, 300, 17),
    ];
    for p in pages {
        texels.extend_from_slice(&encode(p));
    }
    texels.extend_from_slice(&INVALID);
    texels.extend_from_slice(&[255, 255, 255, 0x7f]);
    let got = decode(&texels);
    assert_eq!(got.len(), 4);
    assert_eq!(got[&PageId::new(3, 300, 17)], 2);
    assert_eq!(got[&PageId::new(0, 4095, 4095)], 1);
}

#[test]
fn a_full_atlas_says_it_is_short() {
    let layout = Layout::new(256, 16, 1).unwrap();
    let mut cache = PageCache::new(layout, 2, 2);
    let wanted: Vec<PageId> = (0..8).map(|x| PageId::new(0, x * 2, 0)).collect();
    let loads = cache.request(wanted.iter().copied(), 100);
    // The root, then three of the eight ancestors at the next mip can fit.
    assert_eq!(loads.len(), 4);
    assert!(cache.short() > 0);
    // A view that fits gets everything, the next frame.
    let one = [PageId::new(4, 0, 0)];
    cache.request(one, 100);
    assert_eq!(cache.short(), 0);
}

#[test]
fn layouts_refuse_what_cannot_be() {
    assert_eq!(Layout::new(100, 10, 1), Err(LayoutError::NotPowersOfTwo));
    assert_eq!(Layout::new(16, 32, 1), Err(LayoutError::NotPowersOfTwo));
    assert_eq!(Layout::new(1 << 20, 128, 4), Err(LayoutError::TooLarge));
    assert_eq!(Layout::new(256, 16, 16), Err(LayoutError::BorderTooWide));
    let l = Layout::new(512, 512, 0).unwrap();
    assert_eq!(l.mips(), 1);
    assert_eq!(l.all().count(), 1);
}
