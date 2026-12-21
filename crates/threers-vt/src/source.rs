//! Where page texels come from.

use crate::layout::{Layout, PageId};

/// Gives the texels of a page, border included: `layout.slot()` squared RGBA8
/// texels, row by row. The border is the neighbouring pages' texels, and the
/// edge texel repeated past the texture's edge.
pub trait TileSource {
    /// The page's texels.
    fn tile(&self, layout: &Layout, page: PageId) -> Vec<u8>;
}

/// Texels from a function of mip and texel position at that mip: procedural
/// texture, or a reader of a tiled file.
pub struct FnSource<F>(pub F);

impl<F: Fn(u32, u32, u32) -> [u8; 4]> TileSource for FnSource<F> {
    fn tile(&self, layout: &Layout, page: PageId) -> Vec<u8> {
        tile_from(layout, page, |mip, x, y| (self.0)(mip, x, y))
    }
}

fn tile_from(layout: &Layout, page: PageId, texel: impl Fn(u32, u32, u32) -> [u8; 4]) -> Vec<u8> {
    let (slot, border, tile) = (layout.slot(), layout.border() as i64, layout.tile() as i64);
    let mip = u32::from(page.mip);
    let last = i64::from(layout.texels(mip)) - 1;
    let mut out = Vec::with_capacity((slot * slot * 4) as usize);
    for j in 0..i64::from(slot) {
        for i in 0..i64::from(slot) {
            let x = (i64::from(page.x) * tile + i - border).clamp(0, last) as u32;
            let y = (i64::from(page.y) * tile + j - border).clamp(0, last) as u32;
            out.extend_from_slice(&texel(mip, x, y));
        }
    }
    out
}

/// A whole image in memory, with its mips made by averaging 2×2 texels.
/// For textures that fit in memory but not on the GPU, and for tests.
pub struct ImageSource {
    mips: Vec<Vec<u8>>,
    sizes: Vec<u32>,
}

impl ImageSource {
    /// From RGBA8 texels `layout.size()` square. Mips are averaged in the
    /// bytes as given, so for sRGB colour this darkens edges slightly, as most
    /// tools' mips do.
    ///
    /// # Panics
    ///
    /// If `rgba` is not `layout.size()` squared texels.
    pub fn new(layout: &Layout, rgba: Vec<u8>) -> Self {
        let size = layout.size();
        assert_eq!(
            rgba.len(),
            (size * size * 4) as usize,
            "an image the layout's size"
        );
        let mut mips = vec![rgba];
        let mut sizes = vec![size];
        for _ in 1..layout.mips() {
            let (above, n) = (mips.last().expect("mip 0"), sizes[sizes.len() - 1]);
            let half = n / 2;
            let mut next = vec![0u8; (half * half * 4) as usize];
            for y in 0..half {
                for x in 0..half {
                    for c in 0..4 {
                        let at = |dx: u32, dy: u32| {
                            u32::from(above[(((2 * y + dy) * n + 2 * x + dx) * 4 + c) as usize])
                        };
                        let sum = at(0, 0) + at(1, 0) + at(0, 1) + at(1, 1);
                        next[((y * half + x) * 4 + c) as usize] = ((sum + 2) / 4) as u8;
                    }
                }
            }
            mips.push(next);
            sizes.push(half);
        }
        Self { mips, sizes }
    }

    /// A texel of a mip.
    pub fn texel(&self, mip: u32, x: u32, y: u32) -> [u8; 4] {
        let n = self.sizes[mip as usize];
        let at = ((y * n + x) * 4) as usize;
        let m = &self.mips[mip as usize];
        [m[at], m[at + 1], m[at + 2], m[at + 3]]
    }
}

impl TileSource for ImageSource {
    fn tile(&self, layout: &Layout, page: PageId) -> Vec<u8> {
        tile_from(layout, page, |mip, x, y| self.texel(mip, x, y))
    }
}
