//! Streams' filters undone (§7.4): Flate (with PNG and TIFF predictors),
//! LZW, ASCIIHex, ASCII85 and RunLength. An image's own codec (DCT, JPX,
//! CCITT, JBIG2) is left for the image to decode: the bytes before it and
//! its name come back.

use crate::object::{Dict, Obj};

/// A stream's bytes with every filter but an image codec undone; the codec
/// (`DCTDecode`, …) and its parameters, if one's left.
pub struct Decoded {
    pub data: Vec<u8>,
    pub codec: Option<(String, Dict)>,
}

/// The filters and their parameters of a stream's dictionary (`F…` for an
/// inline image's abbreviations too), resolved by `resolve`.
pub fn decode(dict: &Dict, data: &[u8], resolve: &dyn Fn(&Obj) -> Obj) -> Result<Decoded, String> {
    let filters: Vec<String> = match dict.get("Filter").or_else(|| dict.get("F")).map(resolve) {
        Some(Obj::Name(n)) => vec![n],
        Some(Obj::Array(a)) => a
            .iter()
            .filter_map(|o| resolve(o).as_name().map(str::to_owned))
            .collect(),
        _ => Vec::new(),
    };
    let parms: Vec<Dict> = match dict
        .get("DecodeParms")
        .or_else(|| dict.get("DP"))
        .map(resolve)
    {
        Some(Obj::Dict(d)) => vec![d],
        Some(Obj::Array(a)) => a
            .iter()
            .map(|o| resolve(o).as_dict().cloned().unwrap_or_default())
            .collect(),
        _ => Vec::new(),
    };
    let mut out = data.to_vec();
    for (i, f) in filters.iter().enumerate() {
        let p = parms.get(i).cloned().unwrap_or_default();
        let p = Dict(p.0.into_iter().map(|(k, v)| (k, resolve(&v))).collect());
        out = match f.as_str() {
            "FlateDecode" | "Fl" => predict(&inflate(&out), &p)?,
            "LZWDecode" | "LZW" => predict(
                &lzw(
                    &out,
                    p.get("EarlyChange").and_then(Obj::as_i64).unwrap_or(1) != 0,
                ),
                &p,
            )?,
            "ASCIIHexDecode" | "AHx" => ascii_hex(&out),
            "ASCII85Decode" | "A85" => ascii85(&out),
            "RunLengthDecode" | "RL" => run_length(&out),
            "Crypt" => out,
            "DCTDecode" | "DCT" | "JPXDecode" | "CCITTFaxDecode" | "CCF" | "JBIG2Decode" => {
                let name = match f.as_str() {
                    "DCT" => "DCTDecode",
                    "CCF" => "CCITTFaxDecode",
                    n => n,
                };
                return Ok(Decoded {
                    data: out,
                    codec: Some((name.to_owned(), p)),
                });
            }
            other => return Err(format!("the {other} filter")),
        };
    }
    Ok(Decoded {
        data: out,
        codec: None,
    })
}

/// zlib (or bare deflate), as much as there is of it.
pub fn inflate(b: &[u8]) -> Vec<u8> {
    use miniz_oxide::inflate::{decompress_to_vec, decompress_to_vec_zlib};
    match decompress_to_vec_zlib(b) {
        Ok(v) => v,
        Err(e) if !e.output.is_empty() => e.output,
        Err(_) => match decompress_to_vec(b) {
            Ok(v) => v,
            Err(e) if !e.output.is_empty() => e.output,
            Err(_) => decompress_to_vec(b.get(2..).unwrap_or(&[])).unwrap_or_else(|e| e.output),
        },
    }
}

/// A predictor's rows undone (PNG's, 10 and up; TIFF's, 2).
fn predict(b: &[u8], p: &Dict) -> Result<Vec<u8>, String> {
    let pred = p.get("Predictor").and_then(Obj::as_i64).unwrap_or(1);
    if pred <= 1 {
        return Ok(b.to_vec());
    }
    let colors = p
        .get("Colors")
        .and_then(Obj::as_i64)
        .unwrap_or(1)
        .clamp(1, 32) as usize;
    let bpc = p
        .get("BitsPerComponent")
        .and_then(Obj::as_i64)
        .unwrap_or(8)
        .clamp(1, 16) as usize;
    let cols = p.get("Columns").and_then(Obj::as_i64).unwrap_or(1).max(1) as usize;
    let bpp = (colors * bpc).div_ceil(8);
    let row = (colors * bpc * cols).div_ceil(8);
    if pred == 2 {
        let mut out = b.to_vec();
        if bpc == 8 {
            for r in out.chunks_mut(row) {
                for i in bpp..r.len() {
                    r[i] = r[i].wrapping_add(r[i - bpp]);
                }
            }
        }
        return Ok(out);
    }
    let mut out = Vec::with_capacity(b.len());
    let mut prev = vec![0u8; row];
    let mut cur = vec![0u8; row];
    for chunk in b.chunks(row + 1) {
        let kind = chunk[0];
        let data = &chunk[1..];
        cur[..data.len()].copy_from_slice(data);
        cur[data.len()..].fill(0);
        for i in 0..row {
            let a = if i >= bpp { cur[i - bpp] } else { 0 };
            let up = prev[i];
            let c = if i >= bpp { prev[i - bpp] } else { 0 };
            cur[i] = match kind {
                1 => cur[i].wrapping_add(a),
                2 => cur[i].wrapping_add(up),
                3 => cur[i].wrapping_add(((a as u16 + up as u16) / 2) as u8),
                4 => {
                    let p = a as i16 + up as i16 - c as i16;
                    let (pa, pb, pc) = (
                        (p - a as i16).abs(),
                        (p - up as i16).abs(),
                        (p - c as i16).abs(),
                    );
                    let pr = if pa <= pb && pa <= pc {
                        a
                    } else if pb <= pc {
                        up
                    } else {
                        c
                    };
                    cur[i].wrapping_add(pr)
                }
                _ => cur[i],
            };
        }
        out.extend_from_slice(&cur[..data.len()]);
        std::mem::swap(&mut prev, &mut cur);
    }
    Ok(out)
}

fn lzw(b: &[u8], early: bool) -> Vec<u8> {
    let mut out = Vec::new();
    let mut dict: Vec<Vec<u8>> = (0..256).map(|i| vec![i as u8]).collect();
    dict.push(Vec::new());
    dict.push(Vec::new());
    let (mut bits, mut acc, mut nbits) = (9u32, 0u32, 0u32);
    let mut prev: Option<Vec<u8>> = None;
    for &byte in b {
        acc = acc << 8 | byte as u32;
        nbits += 8;
        while nbits >= bits {
            let code = (acc >> (nbits - bits)) & ((1 << bits) - 1);
            nbits -= bits;
            match code {
                256 => {
                    dict.truncate(258);
                    bits = 9;
                    prev = None;
                    continue;
                }
                257 => return out,
                _ => {}
            }
            let entry = if (code as usize) < dict.len() {
                dict[code as usize].clone()
            } else if let Some(p) = &prev {
                let mut e = p.clone();
                e.push(p[0]);
                e
            } else {
                return out;
            };
            out.extend_from_slice(&entry);
            if let Some(p) = prev.take() {
                let mut n = p;
                n.push(entry[0]);
                dict.push(n);
            }
            prev = Some(entry);
            let next = dict.len() as u32 + if early { 1 } else { 0 };
            bits = match next {
                0..=511 => 9,
                512..=1023 => 10,
                1024..=2047 => 11,
                _ => 12,
            };
        }
    }
    out
}

fn ascii_hex(b: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut half: Option<u8> = None;
    for &c in b {
        if c == b'>' {
            break;
        }
        let v = match c {
            b'0'..=b'9' => c - b'0',
            b'a'..=b'f' => c - b'a' + 10,
            b'A'..=b'F' => c - b'A' + 10,
            _ => continue,
        };
        match half.take() {
            Some(h) => out.push(h << 4 | v),
            None => half = Some(v),
        }
    }
    if let Some(h) = half {
        out.push(h << 4);
    }
    out
}

fn ascii85(b: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut group = [0u32; 5];
    let mut n = 0;
    let b = b.strip_prefix(b"<~").unwrap_or(b);
    for &c in b {
        match c {
            b'~' => break,
            b'z' if n == 0 => out.extend_from_slice(&[0; 4]),
            b'!'..=b'u' => {
                group[n] = (c - b'!') as u32;
                n += 1;
                if n == 5 {
                    let v = group
                        .iter()
                        .fold(0u32, |a, &d| a.wrapping_mul(85).wrapping_add(d));
                    out.extend_from_slice(&v.to_be_bytes());
                    n = 0;
                }
            }
            _ => {}
        }
    }
    if n > 1 {
        for g in group.iter_mut().skip(n) {
            *g = 84;
        }
        let v = group
            .iter()
            .fold(0u32, |a, &d| a.wrapping_mul(85).wrapping_add(d));
        out.extend_from_slice(&v.to_be_bytes()[..n - 1]);
    }
    out
}

fn run_length(b: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let l = b[i] as usize;
        i += 1;
        match l {
            128 => break,
            0..=127 => {
                let end = (i + l + 1).min(b.len());
                out.extend_from_slice(&b[i..end]);
                i = end;
            }
            _ => {
                if let Some(&c) = b.get(i) {
                    out.extend(std::iter::repeat_n(c, 257 - l));
                }
                i += 1;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_text_filters_undo_their_encodings() {
        assert_eq!(ascii_hex(b"48 65 6c6C6f>"), b"Hello");
        assert_eq!(ascii85(b"87cURD]i,\"Ebo80~>"), b"Hello World!");
        assert_eq!(
            run_length(&[2, b'a', b'b', b'c', 254, b'x', 128]),
            b"abcxxx"
        );
    }

    #[test]
    fn png_rows_are_predicted_from_those_above() {
        let p = Dict(vec![
            ("Predictor".into(), Obj::Int(12)),
            ("Columns".into(), Obj::Int(3)),
        ]);
        // row 1: none; row 2: up
        let out = predict(&[0, 1, 2, 3, 2, 1, 1, 1], &p).unwrap();
        assert_eq!(out, [1, 2, 3, 2, 3, 4]);
    }

    #[test]
    fn lzw_reads_the_specs_example() {
        // §7.4.4.2: 45 45 45 45 45 65 45 45 45 66
        let enc = [0x80, 0x0B, 0x60, 0x50, 0x22, 0x0C, 0x0C, 0x85, 0x01];
        assert_eq!(lzw(&enc, true), [45, 45, 45, 45, 45, 65, 45, 45, 45, 66]);
    }
}
