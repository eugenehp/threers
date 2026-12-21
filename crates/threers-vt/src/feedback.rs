//! What the feedback pass writes, and reading it back.
//!
//! One RGBA8 texel a pixel: page x and y in twelve bits each, the mip in four,
//! and the top bit of alpha set. A texel without it (the cleared background)
//! asks for nothing.

use crate::layout::PageId;
use std::collections::HashMap;

/// A texel that asks for nothing.
pub const INVALID: [u8; 4] = [0, 0, 0, 0];

/// Pages asked for, and by how many pixels.
pub type Requests = HashMap<PageId, u32>;

/// The texel asking for `page`.
pub fn encode(page: PageId) -> [u8; 4] {
    let (x, y) = (u32::from(page.x), u32::from(page.y));
    [
        (x & 255) as u8,
        (y & 255) as u8,
        ((x >> 8) & 15 | ((y >> 8) & 15) << 4) as u8,
        0x80 | (page.mip & 15),
    ]
}

/// The pages a feedback image asks for. `rgba` is the image's texels, four
/// bytes each, rows packed or padded: padding reads as zeros and asks for
/// nothing.
pub fn decode(rgba: &[u8]) -> Requests {
    let mut out = Requests::new();
    for t in rgba.as_chunks::<4>().0 {
        if t[3] & 0x80 == 0 {
            continue;
        }
        let x = u32::from(t[0]) | (u32::from(t[2]) & 15) << 8;
        let y = u32::from(t[1]) | (u32::from(t[2]) >> 4) << 8;
        *out.entry(PageId::new(u32::from(t[3] & 15), x, y))
            .or_default() += 1;
    }
    out
}
