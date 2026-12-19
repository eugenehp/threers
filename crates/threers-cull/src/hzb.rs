//! The hierarchical-Z pyramid and the occlusion test against it.
//!
//! Level 0 is the occluder depth buffer itself; each level above halves
//! the one below (rounding up) and keeps, for each texel, the *farthest* of
//! the up to four texels under it. So a texel at level k holds the farthest
//! occluder depth over a 2^k by 2^k block of pixels: if something is farther
//! than that, it is behind an occluder at every one of those pixels.
//!
//! The test finds the pixels a volume's screen rectangle can touch, climbs
//! to the first level where they fall within two texels each way, and
//! compares the volume's nearest depth to the farthest of those (at most
//! four) texels. It is **conservative**: the texels cover at least the
//! rectangle, the rectangle at least the volume, and the depth taken from
//! the pyramid is at least as far as any pixel's, so "hidden" is only ever
//! said of a volume that the depth buffer hides at every pixel. The price is
//! paid the other way — a volume peeking past an occluder's edge by less
//! than a texel, or hidden by two occluders at different depths, may be
//! called visible.
//!
//! How conservative that is about the *real* screen depends on the buffer:
//! drawn at the screen's own resolution and reduced through
//! [`HzbPyramid::build`]'s `base_level`, the low-resolution result is exact.
//! Drawn directly at a lower resolution, an occluder's edge is only placed
//! to within one of the buffer's larger pixels.

use crate::depth::DepthBuffer;
use crate::project::{project_box, project_sphere, Projection, ScreenBounds};
use threers_math::{Box3, Matrix4, Sphere};

#[derive(Debug, Clone, PartialEq)]
struct Level {
    width: u32,
    height: u32,
    depth: Vec<f32>,
}

/// A max-depth mip pyramid over a [`DepthBuffer`]. See the module's notes.
#[derive(Debug, Clone, PartialEq)]
pub struct HzbPyramid {
    /// The size of the depth buffer the pyramid was built from.
    screen: (u32, u32),
    /// The level of the first one kept: its texels are `1 << base` pixels
    /// wide.
    base: u32,
    levels: Vec<Level>,
}

/// `ceil(size / 2^shift)`: the number of blocks of `2^shift` that cover
/// `size`.
fn blocks(size: u32, shift: u32) -> u32 {
    ((size - 1) >> shift) + 1
}

impl HzbPyramid {
    /// Builds the pyramid, keeping levels `base_level` and up.
    ///
    /// With `base_level` 0 every level is kept, the depth buffer included.
    /// With 2, say, the first level kept has a sixteenth of the buffer's
    /// texels, each the farthest depth of a 4 by 4 block of pixels: the
    /// low-resolution buffer to hand a GPU, at no loss of correctness, only
    /// of how fine a gap between occluders can be seen through. The last
    /// level is always a single texel; a `base_level` beyond it gives that
    /// level alone.
    pub fn build(depth: &DepthBuffer, base_level: u32) -> Self {
        let (width, height) = (depth.width, depth.height);
        // The level at which both sides have come down to one texel.
        let top = 32 - (width.max(height) - 1).leading_zeros();
        let base = base_level.min(top);

        let (bw, bh) = (blocks(width, base), blocks(height, base));
        let mut first = vec![0.0f32; bw as usize * bh as usize];
        for (y, line) in depth.depth.chunks_exact(width as usize).enumerate() {
            let out = (y >> base) * bw as usize;
            for (x, &d) in line.iter().enumerate() {
                let texel = &mut first[out + (x >> base)];
                *texel = texel.max(d);
            }
        }
        let mut levels = vec![Level {
            width: bw,
            height: bh,
            depth: first,
        }];
        while let Some(below) = levels.last().filter(|l| l.width > 1 || l.height > 1) {
            let (w, h) = (blocks(below.width, 1), blocks(below.height, 1));
            let mut next = vec![0.0f32; w as usize * h as usize];
            for y in 0..below.height as usize {
                let line = &below.depth[y * below.width as usize..][..below.width as usize];
                let out = (y >> 1) * w as usize;
                for (x, &d) in line.iter().enumerate() {
                    let texel = &mut next[out + (x >> 1)];
                    *texel = texel.max(d);
                }
            }
            levels.push(Level {
                width: w,
                height: h,
                depth: next,
            });
        }
        Self {
            screen: (width, height),
            base,
            levels,
        }
    }

    /// The size in pixels of the depth buffer the pyramid stands for, and
    /// the screen that volumes are projected onto for the test.
    pub fn screen_size(&self) -> (u32, u32) {
        self.screen
    }

    /// The level of the first one kept: each of its texels is
    /// `1 << base_level()` pixels on a side.
    pub fn base_level(&self) -> u32 {
        self.base
    }

    /// The number of levels kept.
    pub fn level_count(&self) -> u32 {
        self.levels.len() as u32
    }

    /// Width, height and texels (row by row from the top) of a kept level,
    /// counted from 0 at the first one kept. `None` past the last.
    ///
    /// These are the pyramid's own sizes, which round up and so are not a
    /// texture's mip sizes unless the first level's sides are powers of two;
    /// [`texture_level`](Self::texture_level) gives the level as the mip to
    /// upload.
    pub fn level(&self, index: u32) -> Option<(u32, u32, &[f32])> {
        self.levels
            .get(index as usize)
            .map(|l| (l.width, l.height, l.depth.as_slice()))
    }

    /// The size of mip 0 of the texture the pyramid goes into on a GPU: the
    /// first level's size with each side rounded up to a power of two.
    ///
    /// The levels here halve rounding *up*, which is what keeps every pixel
    /// under a texel at every level. A texture's mips halve rounding *down*:
    /// a 45-texel side is followed by one of 22, where the pyramid's next
    /// level has 23, and the last column would have nowhere to go. A side
    /// that is a power of two halves exactly, and never to fewer texels than
    /// the pyramid's level has, so the texture is made that size and each
    /// level sits in the top-left corner of its mip. Such a texture's full
    /// mip chain has exactly [`level_count`](Self::level_count) mips.
    pub fn texture_size(&self) -> (u32, u32) {
        let first = &self.levels[0];
        // At most MAX_DIMENSION, itself a power of two: no overflow.
        (
            first.width.next_power_of_two(),
            first.height.next_power_of_two(),
        )
    }

    /// Mip `index` of that texture: its width, height and texels, row by
    /// row from the top. The level's own texels are in the top-left corner;
    /// the rest, which stand for no pixel and which the test never reads,
    /// are 1, the far plane. `None` past the last level.
    pub fn texture_level(&self, index: u32) -> Option<(u32, u32, Vec<f32>)> {
        let level = self.levels.get(index as usize)?;
        let (width, height) = self.texture_size();
        let (width, height) = (
            width.checked_shr(index).unwrap_or(0).max(1),
            height.checked_shr(index).unwrap_or(0).max(1),
        );
        let mut texels = vec![1.0f32; width as usize * height as usize];
        for (from, to) in level
            .depth
            .chunks_exact(level.width as usize)
            .zip(texels.chunks_exact_mut(width as usize))
        {
            to[..level.width as usize].copy_from_slice(from);
        }
        Some((width, height, texels))
    }

    /// Whether anything inside the box could be visible past the occluders.
    /// Never `false` for a box with a visible pixel.
    pub fn box_visible(&self, view_proj: &Matrix4, bounds: &Box3) -> bool {
        let screen = (self.screen.0 as f32, self.screen.1 as f32);
        self.projection_visible(&project_box(view_proj, bounds, screen))
    }

    /// Whether anything inside the sphere could be visible past the
    /// occluders. Never `false` for a sphere with a visible pixel.
    pub fn sphere_visible(&self, view_proj: &Matrix4, sphere: &Sphere) -> bool {
        let screen = (self.screen.0 as f32, self.screen.1 as f32);
        self.projection_visible(&project_sphere(view_proj, sphere, screen))
    }

    /// The test for a volume already projected.
    pub fn projection_visible(&self, projection: &Projection) -> bool {
        match projection {
            Projection::Clipped => false,
            Projection::CrossesNear => true,
            Projection::Bounded(bounds) => self.rect_visible(bounds),
        }
    }

    /// The test proper: is there a pixel in the rectangle where `min_depth`
    /// is not behind the occluders, as far as the pyramid can tell.
    ///
    /// A rectangle wholly off the screen is not visible. One that is not a
    /// rectangle — a NaN among its numbers — is.
    pub fn rect_visible(&self, bounds: &ScreenBounds) -> bool {
        // Written so that a NaN fails the comparison and lands here.
        if !(bounds.min[0] <= bounds.max[0] && bounds.min[1] <= bounds.max[1]) {
            return true;
        }
        let (w, h) = (self.screen.0 as f32, self.screen.1 as f32);
        if bounds.max[0] < 0.0 || bounds.max[1] < 0.0 || bounds.min[0] >= w || bounds.min[1] >= h {
            return false;
        }
        // A pixel is touched only if its centre is in the rectangle, and
        // every such pixel lies between the pixels the corners fall in.
        let x0 = bounds.min[0].floor().clamp(0.0, w - 1.0) as u32;
        let y0 = bounds.min[1].floor().clamp(0.0, h - 1.0) as u32;
        let x1 = bounds.max[0].floor().clamp(0.0, w - 1.0) as u32;
        let y1 = bounds.max[1].floor().clamp(0.0, h - 1.0) as u32;

        let top = self.base + self.levels.len() as u32 - 1;
        let mut level = self.base;
        while level < top
            && ((x1 >> level) - (x0 >> level) > 1 || (y1 >> level) - (y0 >> level) > 1)
        {
            level += 1;
        }
        let (tx0, ty0, tx1, ty1) = (x0 >> level, y0 >> level, x1 >> level, y1 >> level);
        if tx1 - tx0 > 1 || ty1 - ty0 > 1 {
            // Cannot happen with a pyramid built here, whose last level is
            // one texel; kept so the shader's copy is safe with any mips.
            return true;
        }
        let mip = &self.levels[(level - self.base) as usize];
        let at = |x: u32, y: u32| mip.depth[y as usize * mip.width as usize + x as usize];
        let farthest = at(tx0, ty0)
            .max(at(tx1, ty0))
            .max(at(tx0, ty1))
            .max(at(tx1, ty1));
        // Only a depth known to be behind is hidden: a NaN is not.
        let hidden = bounds.min_depth > farthest;
        !hidden
    }
}
