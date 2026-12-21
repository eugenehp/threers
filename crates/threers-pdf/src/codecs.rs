//! The image codecs PDF names beside JPEG (§7.4.6–7.4.9): CCITT fax and
//! JBIG2 (both 1-bit, given back as PDF's samples: 0 black, 1 white) and
//! JPEG 2000 (its components, 8 bits each), through hayro's pure-Rust
//! decoders.

use crate::object::{Dict, Obj};

/// 1-bit rows, packed, padded to bytes: pixels pushed black or white.
struct Bits {
    w: usize,
    out: Vec<u8>,
    row: Vec<u8>,
    x: usize,
}

impl Bits {
    fn new(w: usize) -> Bits {
        Bits {
            w,
            out: Vec::new(),
            row: vec![0xFF; w.div_ceil(8)],
            x: 0,
        }
    }

    fn set(&mut self, black: bool) {
        if self.x < self.w && black {
            self.row[self.x / 8] &= !(0x80 >> (self.x % 8));
        }
        self.x += 1;
    }

    fn end_row(&mut self) {
        self.out.extend_from_slice(&self.row);
        self.row.fill(0xFF);
        self.x = 0;
    }
}

impl hayro_ccitt::Decoder for Bits {
    fn push_row(&mut self, changes: &[u32]) {
        for pair in changes.chunks(2) {
            let (a, b) = (
                pair[0] as usize,
                pair.get(1).map_or(self.w, |&b| b as usize).min(self.w),
            );
            for x in a..b {
                self.row[x / 8] &= !(0x80 >> (x % 8));
            }
        }
        self.end_row();
    }
}

impl hayro_jbig2::Decoder for Bits {
    fn push_pixel(&mut self, black: bool) {
        self.set(black);
    }

    fn push_pixel_chunk(&mut self, black: bool, chunk_count: u32) {
        for _ in 0..chunk_count * 8 {
            self.set(black);
        }
    }

    fn next_line(&mut self) {
        self.end_row();
    }
}

/// CCITT fax data as 1-bit samples, `w` × `h` (its parameters resolved).
pub fn ccitt(data: &[u8], p: &Dict, w: usize, h: usize) -> Result<Vec<u8>, String> {
    let num = |k: &str, d: i64| p.get(k).and_then(Obj::as_i64).unwrap_or(d);
    let flag = |k: &str, d: bool| p.get(k).and_then(Obj::as_bool).unwrap_or(d);
    let k = num("K", 0);
    let columns = num("Columns", w as i64).max(1) as u32;
    let settings = hayro_ccitt::DecodeSettings {
        columns,
        rows: num("Rows", h as i64).max(0) as u32,
        end_of_block: flag("EndOfBlock", true),
        end_of_line: flag("EndOfLine", false),
        rows_are_byte_aligned: flag("EncodedByteAlign", false),
        encoding: match k {
            k if k < 0 => hayro_ccitt::EncodingMode::Group4,
            0 => hayro_ccitt::EncodingMode::Group3_1D,
            _ => hayro_ccitt::EncodingMode::Group3_2D,
        },
        strict: false,
    };
    let mut ctx = hayro_ccitt::DecoderContext::new(settings);
    let mut bits = Bits::new(columns as usize);
    // (what came before an error is kept)
    let _ = hayro_ccitt::decode(data, &mut bits, &mut ctx);
    if bits.out.is_empty() {
        return Err("CCITT: nothing decoded".into());
    }
    let mut out = bits.out;
    // decoded black is 1 where BlackIs1 says so; else (PDF's default) 0
    if flag("BlackIs1", false) {
        out.iter_mut().for_each(|b| *b = !*b);
    }
    Ok(out)
}

/// A JBIG2 page (embedded, with its globals' bytes) as 1-bit samples.
pub fn jbig2(data: &[u8], globals: Option<&[u8]>) -> Result<(usize, usize, Vec<u8>), String> {
    let settings = hayro_jbig2::DecodeSettings::default();
    let globals = globals
        .map(|g| hayro_jbig2::Globals::new(g, &settings))
        .transpose()
        .map_err(|e| format!("JBIG2 globals: {e:?}"))?;
    let page = hayro_jbig2::Page::new_embedded(data, globals.as_ref(), &settings)
        .map_err(|e| format!("JBIG2: {e:?}"))?;
    let (w, h) = (page.width() as usize, page.height() as usize);
    let mut bits = Bits::new(w);
    page.decode(&mut bits)
        .map_err(|e| format!("JBIG2: {e:?}"))?;
    Ok((w, h, bits.out))
}

/// A JPEG 2000 image: its size, its components a pixel (an alpha last
/// where it has one), and whether it has one; 8 bits each.
pub fn jpx(data: &[u8]) -> Result<(usize, usize, usize, bool, Vec<u8>), String> {
    let settings = hayro_jpeg2000::DecodeSettings::default();
    let img =
        hayro_jpeg2000::Image::new(data, &settings).map_err(|e| format!("JPEG 2000: {e:?}"))?;
    let (w, h, alpha) = (img.width() as usize, img.height() as usize, img.has_alpha());
    let mut ctx = hayro_jpeg2000::DecoderContext::default();
    let decoded = img
        .decode(&mut ctx)
        .map_err(|e| format!("JPEG 2000: {e:?}"))?;
    let px = decoded.data_u8();
    let n = px.len().checked_div(w * h).unwrap_or(0);
    if n == 0 {
        return Err("JPEG 2000: empty".into());
    }
    Ok((w, h, n, alpha, px))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ccitt_row_of_white_and_black_is_read() {
        // Group 4, 8 columns: one row "vertical 0" against an all-white
        // reference line, so all white; then EOFB
        let p = Dict(vec![
            ("K".into(), Obj::Int(-1)),
            ("Columns".into(), Obj::Int(8)),
            ("Rows".into(), Obj::Int(1)),
        ]);
        let out = ccitt(&[0b1000_0000, 0x00, 0x10, 0x01], &p, 8, 1).unwrap();
        assert_eq!(out[0], 0xFF, "white is 1");
    }
}
