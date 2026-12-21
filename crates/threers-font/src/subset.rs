//! A variable font set at one instance and cut to the glyphs a document
//! uses: a small static TrueType file to embed in a PDF or an SVG, where a
//! reader draws a variable font at its default instance (Katagami's CJK
//! fonts default to their Thin) and the whole file is megabytes.
//!
//! Each glyph kept is loaded as [`Glyph::load`] draws it at those
//! variations — composites flattened, no hinting — and written as a simple
//! glyph; the rest are left empty but keep their numbers, so text drawn by
//! glyph number (a PDF's `Identity` CID font) and the font's own `cmap` stay
//! right. `cmap`, `OS/2` and `name` are copied; the variation tables, the
//! layout tables and the hinting programs are dropped.
//!
//! ```no_run
//! use threers_font::subset::instance_subset;
//!
//! let font = std::fs::read("KatagamiCJKSC[wght].ttf").unwrap();
//! // Regular, and only glyphs 0 and 1234.
//! let small = instance_subset(&font, &[(*b"wght", 400.0)], &[0, 1234]).unwrap();
//! assert!(small.len() < font.len() / 100);
//! ```

use crate::glyph::{Glyph, TAG_CUBIC, TAG_ON};
use crate::sfnt::{Error, Face};
use crate::size::Size;

/// `data` (a TrueType font) at `variations`, with only the glyphs in `keep`
/// (and glyph 0) drawn. See the [module docs](self).
pub fn instance_subset(
    data: &[u8],
    variations: &[([u8; 4], f32)],
    keep: &[u16],
) -> Result<Vec<u8>, Error> {
    instance_subset_face(data, 0, variations, Some(keep))
}

/// [`instance_subset`] of face `index` of a collection (`.ttc`), or of
/// every glyph (`keep` `None`): one face of a collection as a file of its
/// own.
pub fn instance_subset_face(
    data: &[u8],
    index: u32,
    variations: &[([u8; 4], f32)],
    keep: Option<&[u16]>,
) -> Result<Vec<u8>, Error> {
    let mut face = Face::new(data.to_vec(), index)?;
    face.set_variations(variations);
    let upem = i64::from(face.units_per_em);
    // A size of one pixel to the font unit: 26.6 points are units × 64.
    let size = Size::char_size(&face, upem * 64, upem * 64, 72, 72);
    let n = face.num_glyphs as usize;
    let mut kept = vec![keep.is_none(); n];
    kept[0] = true;
    for &g in keep.unwrap_or(&[]) {
        if (g as usize) < n {
            kept[g as usize] = true;
        }
    }

    let unit = |v: i64| ((v + 32) >> 6) as i32;
    let mut glyf: Vec<u8> = Vec::new();
    let mut loca: Vec<u32> = Vec::with_capacity(n + 1);
    let mut hmtx: Vec<u8> = Vec::with_capacity(4 * n);
    let (mut max_points, mut max_contours) = (0usize, 0usize);
    let mut bounds = [i32::MAX, i32::MAX, i32::MIN, i32::MIN];
    for (gid, &kept) in kept.iter().enumerate() {
        loca.push(glyf.len() as u32);
        let gid = gid as u16;
        if !kept {
            let (advance, _) = face.h_metrics(gid);
            hmtx.extend_from_slice(&advance.to_be_bytes());
            hmtx.extend_from_slice(&0i16.to_be_bytes());
            continue;
        }
        let glyph = Glyph::load(&face, &size, gid)?;
        let advance = unit(glyph.advance).clamp(0, u16::MAX as i32) as u16;
        let outline = &glyph.outline;
        if outline.tags.iter().any(|&t| t & TAG_CUBIC != 0) {
            return Err(Error::Unsupported(
                "cubic outlines (a CFF font) in a TrueType instance",
            ));
        }
        let points: Vec<(i32, i32)> = outline
            .points
            .iter()
            .map(|&(x, y)| (unit(x), unit(y)))
            .collect();
        let left = points.iter().map(|p| p.0).min().unwrap_or(0);
        hmtx.extend_from_slice(&advance.to_be_bytes());
        hmtx.extend_from_slice(
            &(left.clamp(i16::MIN as i32, i16::MAX as i32) as i16).to_be_bytes(),
        );
        if outline.contours.is_empty() || points.is_empty() {
            continue;
        }
        let (x0, y0) = (left, points.iter().map(|p| p.1).min().unwrap());
        let (x1, y1) = (
            points.iter().map(|p| p.0).max().unwrap(),
            points.iter().map(|p| p.1).max().unwrap(),
        );
        bounds = [
            bounds[0].min(x0),
            bounds[1].min(y0),
            bounds[2].max(x1),
            bounds[3].max(y1),
        ];
        max_points = max_points.max(points.len());
        max_contours = max_contours.max(outline.contours.len());
        let i16of = |v: i32| v.clamp(i16::MIN as i32, i16::MAX as i32) as i16;
        glyf.extend_from_slice(&(outline.contours.len() as i16).to_be_bytes());
        for v in [x0, y0, x1, y1] {
            glyf.extend_from_slice(&i16of(v).to_be_bytes());
        }
        for &end in &outline.contours {
            glyf.extend_from_slice(&end.to_be_bytes());
        }
        glyf.extend_from_slice(&0u16.to_be_bytes()); // no instructions
                                                     // Every point a full flag and two-byte deltas: simple and always right.
        glyf.extend(outline.tags.iter().map(|&t| t & TAG_ON));
        let mut previous = (0, 0);
        let mut ys = Vec::with_capacity(2 * points.len());
        for &(x, y) in &points {
            glyf.extend_from_slice(&i16of(x - previous.0).to_be_bytes());
            ys.extend_from_slice(&i16of(y - previous.1).to_be_bytes());
            previous = (x, y);
        }
        glyf.extend_from_slice(&ys);
        while !glyf.len().is_multiple_of(4) {
            glyf.push(0);
        }
    }
    loca.push(glyf.len() as u32);
    if bounds[0] > bounds[2] {
        bounds = [0, 0, 0, 0];
    }

    let table = |tag: &[u8; 4]| face.table(tag).map(<[u8]>::to_vec);
    let mut head = table(b"head").ok_or(Error::Unsupported("a font without head"))?;
    head[8..12].copy_from_slice(&0u32.to_be_bytes()); // checksumAdjustment, set below
    for (i, v) in bounds.iter().enumerate() {
        head[36 + 2 * i..38 + 2 * i].copy_from_slice(&(*v as i16).to_be_bytes());
    }
    head[50..52].copy_from_slice(&1i16.to_be_bytes()); // long offsets
    let mut hhea = table(b"hhea").ok_or(Error::Unsupported("a font without hhea"))?;
    hhea[34..36].copy_from_slice(&(n as u16).to_be_bytes());
    let mut maxp = table(b"maxp").ok_or(Error::Unsupported("a font without maxp"))?;
    if maxp.len() >= 32 {
        maxp[6..8].copy_from_slice(&(max_points.min(u16::MAX as usize) as u16).to_be_bytes());
        maxp[8..10].copy_from_slice(&(max_contours.min(u16::MAX as usize) as u16).to_be_bytes());
        // no composites, no instructions left
        for at in [10, 12, 28, 30] {
            maxp[at..at + 2].copy_from_slice(&0u16.to_be_bytes());
        }
    }
    let mut post = vec![0u8; 32];
    post[0..4].copy_from_slice(&0x0003_0000u32.to_be_bytes()); // no glyph names
    if let Some(original) = face.table(b"post") {
        post[4..16].copy_from_slice(&original[4..16]); // italic angle, underline
    }

    let mut tables: Vec<([u8; 4], Vec<u8>)> = vec![
        (*b"glyf", glyf),
        (*b"head", head),
        (*b"hhea", hhea),
        (*b"hmtx", hmtx),
        (
            *b"loca",
            loca.iter().flat_map(|o| o.to_be_bytes()).collect(),
        ),
        (*b"maxp", maxp),
        (*b"post", post),
    ];
    for tag in [b"cmap", b"OS/2", b"name"] {
        if let Some(t) = table(tag) {
            tables.push((*tag, t));
        }
    }
    tables.sort_by_key(|t| t.0);
    Ok(write_sfnt(tables))
}

/// The table directory's checksum: the sum of big-endian words, padded.
fn checksum(bytes: &[u8]) -> u32 {
    bytes.chunks(4).fold(0u32, |sum, c| {
        let mut word = [0u8; 4];
        word[..c.len()].copy_from_slice(c);
        sum.wrapping_add(u32::from_be_bytes(word))
    })
}

/// A TrueType file of `tables` (sorted by tag), `head`'s checksum
/// adjustment set.
fn write_sfnt(tables: Vec<([u8; 4], Vec<u8>)>) -> Vec<u8> {
    let count = tables.len() as u16;
    let mut power = 1u16;
    while power * 2 <= count {
        power *= 2;
    }
    let mut out = Vec::new();
    out.extend_from_slice(&0x0001_0000u32.to_be_bytes());
    out.extend_from_slice(&count.to_be_bytes());
    out.extend_from_slice(&(power * 16).to_be_bytes());
    out.extend_from_slice(&(power.trailing_zeros() as u16).to_be_bytes());
    out.extend_from_slice(&(count * 16 - power * 16).to_be_bytes());
    let mut offset = 12 + 16 * tables.len();
    let mut head_at = None;
    for (tag, data) in &tables {
        out.extend_from_slice(tag);
        out.extend_from_slice(&checksum(data).to_be_bytes());
        out.extend_from_slice(&(offset as u32).to_be_bytes());
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        if tag == b"head" {
            head_at = Some(offset);
        }
        offset += data.len().div_ceil(4) * 4;
    }
    for (_, data) in &tables {
        out.extend_from_slice(data);
        while !out.len().is_multiple_of(4) {
            out.push(0);
        }
    }
    if let Some(at) = head_at {
        let adjust = 0xB1B0_AFBAu32.wrapping_sub(checksum(&out));
        out[at + 8..at + 12].copy_from_slice(&adjust.to_be_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The glyphs of `font` at `variations`, loaded unscaled.
    fn outlines(font: &[u8], variations: &[([u8; 4], f32)], glyphs: &[u16]) -> Vec<Glyph> {
        let mut face = Face::new(font.to_vec(), 0).unwrap();
        face.set_variations(variations);
        let upem = i64::from(face.units_per_em);
        let size = Size::char_size(&face, upem * 64, upem * 64, 72, 72);
        glyphs
            .iter()
            .map(|&g| Glyph::load(&face, &size, g).unwrap())
            .collect()
    }

    fn round(g: &Glyph) -> (Vec<(i64, i64)>, Vec<u8>, Vec<u16>, i64) {
        let r = |v: i64| (v + 32) >> 6;
        (
            g.outline
                .points
                .iter()
                .map(|&(x, y)| (r(x), r(y)))
                .collect(),
            g.outline.tags.iter().map(|t| t & TAG_ON).collect(),
            g.outline.contours.clone(),
            r(g.advance),
        )
    }

    /// The instance drawn as a static font is the variable one at those
    /// variations, point for point; the glyphs not kept are empty.
    #[test]
    fn an_instance_draws_as_the_variable_font_did() {
        let Ok(font) = std::fs::read("/System/Library/Fonts/SFNS.ttf") else {
            eprintln!("skipped: no SFNS.ttf");
            return;
        };
        let face = Face::new(font.clone(), 0).unwrap();
        let glyphs: Vec<u16> = (1..face.num_glyphs).step_by(97).take(40).collect();
        let bold = [(*b"wght", 700.0)];
        let small = instance_subset(&font, &bold, &glyphs).unwrap();
        assert!(
            small.len() < font.len() / 4,
            "{} of {}",
            small.len(),
            font.len()
        );
        let static_face = Face::new(small.clone(), 0).unwrap();
        assert!(static_face.table(b"gvar").is_none() && static_face.table(b"fvar").is_none());
        assert_eq!(
            static_face.num_glyphs, face.num_glyphs,
            "glyphs keep their numbers"
        );
        let want = outlines(&font, &bold, &glyphs);
        let got = outlines(&small, &[], &glyphs);
        for ((w, g), gid) in want.iter().zip(&got).zip(&glyphs) {
            assert_eq!(round(w), round(g), "glyph {gid}");
        }
        // One not kept: nothing to draw.
        let dropped = (1..face.num_glyphs).find(|g| !glyphs.contains(g)).unwrap();
        assert!(outlines(&small, &[], &[dropped])[0]
            .outline
            .points
            .is_empty());
    }

    /// A collection's face, taken out whole: a font of its own that draws as
    /// that face did.
    #[test]
    fn a_collections_face_comes_out_as_a_font_of_its_own() {
        let Ok(ttc) = std::fs::read("/System/Library/Fonts/Helvetica.ttc") else {
            eprintln!("skipped: no Helvetica.ttc");
            return;
        };
        let bold = instance_subset_face(&ttc, 1, &[], None).unwrap();
        assert!(!bold.starts_with(b"ttcf"));
        let original = Face::new(ttc.clone(), 1).unwrap();
        let alone = Face::new(bold.clone(), 0).unwrap();
        assert_eq!(alone.num_glyphs, original.num_glyphs);
        let some: Vec<u16> = (1..original.num_glyphs).step_by(37).collect();
        let upem = i64::from(original.units_per_em);
        let at = |f: &Face, g: u16| {
            let size = Size::char_size(f, upem * 64, upem * 64, 72, 72);
            round(&Glyph::load(f, &size, g).unwrap())
        };
        for g in some {
            assert_eq!(at(&original, g), at(&alone, g), "glyph {g}");
        }
    }

    /// A static font cut down reads back the same, and its checksums hold.
    #[test]
    fn a_static_font_cut_down_keeps_its_glyphs_and_checksums() {
        let font = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../src/openscad/DejaVuSans.ttf"
        ))
        .unwrap();
        let glyphs = [36u16, 37, 38, 72, 1000];
        let small = instance_subset(&font, &[], &glyphs).unwrap();
        assert!(small.len() < font.len() / 3);
        let want = outlines(&font, &[], &glyphs);
        let got = outlines(&small, &[], &glyphs);
        for (w, g) in want.iter().zip(&got) {
            assert_eq!(round(w), round(g));
        }
        assert_eq!(
            checksum(&small),
            0xB1B0_AFBA,
            "the whole file sums to the magic number"
        );
        let face = Face::new(small.clone(), 0).unwrap();
        assert!(face.table(b"cmap").is_some() && face.table(b"OS/2").is_some());
    }
}
