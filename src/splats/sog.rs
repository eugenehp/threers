//! PlayCanvas's SOG (versions 2 and 3, as `splat-transform` writes them): a
//! zip of WebP images and a `meta.json`, each splat a pixel of each image
//! (row by row). About a twentieth of the trainer's PLY.
//!
//! - `means_l` / `means_u`: each axis's position as 16 bits, low and high
//!   bytes, over `means.mins..maxs` of `sign(v) ln(|v| + 1)`.
//! - `quats`: version 2, the "smallest three" (`w x y z` order, times √2),
//!   the largest's place in the alpha as 252 + its index; version 3, the
//!   exponential map `(2/π) θ v/|v|` (θ half the angle), a byte an axis as
//!   `(b - 128) / 127`.
//! - `scales`: each axis's index into `scales.codebook` (log standard
//!   deviations).
//! - `sh0`: each channel's index into `sh0.codebook` (`f_dc`), opacity in the
//!   alpha: `b / 255` in version 2, `(b / 204)²` in version 3, which reaches
//!   past 1 (merged splats a decimator flattened to a plateau). Opacity is
//!   kept to 1 here: these are drawn as Gaussians.
//! - `shN` (optional): `shN_labels` holds each splat's entry in a palette of
//!   coefficient sets (16 bits in version 2, 24 in 3); `shN_centroids` holds
//!   the palette, 64 entries a row, one pixel per coefficient, each channel
//!   an index into `shN.codebook`. Version 3's degree 4 is cut to 3, as
//!   `.spz`'s is.

use super::{io::SplatError, normalize_quat, GaussianSplats, SH_C0};

/// A zip's stored or deflated members, by name.
fn members(bytes: &[u8]) -> Result<Vec<(String, Vec<u8>)>, SplatError> {
    let bad = |m: &str| SplatError::new(format!("SOG: {m}"));
    let u16_at = |i: usize| {
        bytes
            .get(i..i + 2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]) as usize)
    };
    let u32_at = |i: usize| {
        bytes
            .get(i..i + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
    };
    let end = (0..bytes.len().saturating_sub(21))
        .rev()
        .find(|&i| bytes[i..i + 4] == *b"PK\x05\x06")
        .ok_or_else(|| bad("not a zip (no end of directory)"))?;
    let (count, mut at) = (
        u16_at(end + 10).ok_or_else(|| bad("cut short"))?,
        u32_at(end + 16).ok_or_else(|| bad("cut short"))?,
    );
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        if bytes.get(at..at + 4) != Some(b"PK\x01\x02") {
            return Err(bad("a bad directory entry"));
        }
        let short = || bad("cut short");
        let method = u16_at(at + 10).ok_or_else(short)?;
        let csize = u32_at(at + 20).ok_or_else(short)?;
        let (name_len, extra, note) = (
            u16_at(at + 28).ok_or_else(short)?,
            u16_at(at + 30).ok_or_else(short)?,
            u16_at(at + 32).ok_or_else(short)?,
        );
        let local = u32_at(at + 42).ok_or_else(short)?;
        let name =
            String::from_utf8_lossy(bytes.get(at + 46..at + 46 + name_len).ok_or_else(short)?)
                .into_owned();
        at += 46 + name_len + extra + note;
        // the data after the member's own header (its name and extra field)
        let start = local
            + 30
            + u16_at(local + 26).ok_or_else(short)?
            + u16_at(local + 28).ok_or_else(short)?;
        let data = bytes.get(start..start + csize).ok_or_else(short)?;
        let data = match method {
            0 => data.to_vec(),
            8 => crate::loaders::deflate::inflate_raw(data)
                .map_err(|e| bad(&format!("{name}: {e:?}")))?,
            m => return Err(bad(&format!("{name}: compression method {m}"))),
        };
        out.push((name, data));
    }
    Ok(out)
}

/// A WebP's pixels, RGBA, and its width.
fn rgba(name: &str, bytes: &[u8]) -> Result<(Vec<u8>, usize), SplatError> {
    let bad = |e: &dyn std::fmt::Display| SplatError::new(format!("SOG: {name}: {e}"));
    let mut d = image_webp::WebPDecoder::new(std::io::Cursor::new(bytes)).map_err(|e| bad(&e))?;
    let (w, h) = d.dimensions();
    let mut px = vec![0u8; d.output_buffer_size().ok_or_else(|| bad(&"too large"))?];
    d.read_image(&mut px).map_err(|e| bad(&e))?;
    if !d.has_alpha() {
        // RGB to RGBA, opaque
        px = px
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect();
    }
    if px.len() < (w as usize) * (h as usize) * 4 {
        return Err(bad(&"fewer pixels than its size"));
    }
    Ok((px, w as usize))
}

impl GaussianSplats {
    /// Reads a SOG (PlayCanvas, version 2 or 3): see the module's notes.
    pub fn from_sog(bytes: &[u8]) -> Result<Self, SplatError> {
        Self::from_sog_files(&members(bytes)?)
    }

    /// Reads a SOG laid out as files rather than zipped — `meta.json` and the
    /// images it names, by those names — as a streamed SOG's
    /// (`lod-meta.json`) files are. [`sog_file_names`] says which a
    /// `meta.json` needs.
    pub fn from_sog_files(files: &[(String, Vec<u8>)]) -> Result<Self, SplatError> {
        let bad = |m: String| SplatError::new(format!("SOG: {m}"));
        let file = |name: &str| {
            files
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, b)| b.as_slice())
                .ok_or_else(|| bad(format!("no {name}")))
        };
        let meta: serde_json::Value = serde_json::from_slice(file("meta.json")?)
            .map_err(|e| bad(format!("meta.json: {e}")))?;
        let v3 = match meta["version"].as_u64() {
            Some(2) => false,
            Some(3) => true,
            _ => return Err(bad(format!("version {}, not 2 or 3", meta["version"]))),
        };
        let n = meta["count"]
            .as_u64()
            .ok_or_else(|| bad("no count".into()))? as usize;
        let floats = |v: &serde_json::Value, what: &str| -> Result<Vec<f32>, SplatError> {
            v.as_array()
                .map(|a| a.iter().map(|x| x.as_f64().unwrap_or(0.0) as f32).collect())
                .ok_or_else(|| bad(format!("no {what}")))
        };
        let texture = |part: &str, k: usize| -> Result<(Vec<u8>, usize), SplatError> {
            let name = meta[part]["files"][k]
                .as_str()
                .ok_or_else(|| bad(format!("no {part} file")))?;
            rgba(name, file(name)?)
        };
        let image = |part: &str, k: usize| -> Result<Vec<u8>, SplatError> {
            let (px, _) = texture(part, k)?;
            if px.len() < n * 4 {
                let name = meta[part]["files"][k].as_str().unwrap_or(part);
                return Err(bad(format!(
                    "{name}: {} pixels for {n} splats",
                    px.len() / 4
                )));
            }
            Ok(px)
        };
        let (mins, maxs) = (
            floats(&meta["means"]["mins"], "means.mins")?,
            floats(&meta["means"]["maxs"], "means.maxs")?,
        );
        let (scale_book, color_book) = (
            floats(&meta["scales"]["codebook"], "scales.codebook")?,
            floats(&meta["sh0"]["codebook"], "sh0.codebook")?,
        );
        if mins.len() < 3 || maxs.len() < 3 || scale_book.len() < 256 || color_book.len() < 256 {
            return Err(bad("short means range or codebooks".into()));
        }
        let (lo, hi, quats, scales, sh0) = (
            image("means", 0)?,
            image("means", 1)?,
            image("quats", 0)?,
            image("scales", 0)?,
            image("sh0", 0)?,
        );
        // The higher bands: a palette of coefficient sets, each splat's entry.
        let bands = meta["shN"]["bands"].as_u64().unwrap_or(0) as u32;
        let palette = if bands == 0 {
            None
        } else {
            if bands > 4 {
                return Err(bad(format!("{bands} bands")));
            }
            let book = floats(&meta["shN"]["codebook"], "shN.codebook")?;
            let entries = meta["shN"]["count"]
                .as_u64()
                .ok_or_else(|| bad("no shN.count".into()))? as usize;
            let (centroids, width) = texture("shN", 0)?;
            let labels = image("shN", 1)?;
            // coefficients a set holds in the file, and those kept
            let stored = super::sh_rest_coefficients(bands.min(3)) + if bands == 4 { 9 } else { 0 };
            if book.len() < 256 || width != 64 * stored {
                return Err(bad(format!(
                    "shN: a palette {width} pixels wide for {bands} bands"
                )));
            }
            Some((book, entries, centroids, width, labels, stored))
        };
        let degree = bands.min(3);
        let kept = super::sh_rest_coefficients(degree);

        let mut out = GaussianSplats {
            positions: Vec::with_capacity(n),
            scales: Vec::with_capacity(n),
            rotations: Vec::with_capacity(n),
            opacities: Vec::with_capacity(n),
            colors: Vec::with_capacity(n),
            sh_degree: degree,
            sh: Vec::with_capacity(n * kept * 3),
            ..Default::default()
        };
        for i in 0..n {
            let p = i * 4;
            out.positions.push(std::array::from_fn(|k| {
                let q = (lo[p + k] as u32 | (hi[p + k] as u32) << 8) as f32 / 65535.0;
                let v = mins[k] + (maxs[k] - mins[k]) * q;
                v.signum() * (v.abs().exp() - 1.0)
            }));
            if v3 {
                // the exponential map, w x y z out
                let v: [f32; 3] = std::array::from_fn(|k| (quats[p + k] as f32 - 128.0) / 127.0);
                let r = v.iter().map(|c| c * c).sum::<f32>().sqrt();
                let t = std::f32::consts::FRAC_PI_2 * r;
                let k = if r > 1e-12 {
                    t.sin() / r
                } else {
                    std::f32::consts::FRAC_PI_2
                };
                out.rotations
                    .push(normalize_quat([v[0] * k, v[1] * k, v[2] * k, t.cos()]));
            } else {
                out.rotations.push(smallest_three(i, &quats[p..p + 4])?);
            }
            out.scales.push(std::array::from_fn(|k| {
                scale_book[scales[p + k] as usize].exp()
            }));
            out.colors.push(std::array::from_fn(|k| {
                0.5 + SH_C0 * color_book[sh0[p + k] as usize]
            }));
            let b = sh0[p + 3] as f32;
            out.opacities.push(if v3 {
                ((b / 204.0) * (b / 204.0)).min(1.0)
            } else {
                b / 255.0
            });
            if let Some((book, entries, centroids, width, labels, stored)) = &palette {
                let label = labels[p] as usize
                    | (labels[p + 1] as usize) << 8
                    | if v3 {
                        (labels[p + 2] as usize) << 16
                    } else {
                        0
                    };
                // past the palette, or its texture: no view-dependent colour
                let row = (label < *entries).then(|| {
                    let at = (label / 64 * width + label % 64 * stored) * 4;
                    centroids.get(at..at + kept * 4)
                });
                match row.flatten() {
                    // each pixel a coefficient's red, green and blue
                    Some(px) => out.sh.extend(
                        px.as_chunks::<4>()
                            .0
                            .iter()
                            .flat_map(|c| [c[0], c[1], c[2]].map(|b| book[b as usize])),
                    ),
                    None => out.sh.extend(std::iter::repeat_n(0.0, kept * 3)),
                }
            }
        }
        Ok(out)
    }
}

/// The images a SOG's `meta.json` names, each once, in the order it names
/// them: what to fetch beside it before
/// [`GaussianSplats::from_sog_files`].
pub fn sog_file_names(meta_json: &[u8]) -> Result<Vec<String>, SplatError> {
    let meta: serde_json::Value = serde_json::from_slice(meta_json)
        .map_err(|e| SplatError::new(format!("SOG: meta.json: {e}")))?;
    let mut names: Vec<String> = Vec::new();
    for part in ["means", "scales", "quats", "sh0", "shN"] {
        for f in meta[part]["files"].as_array().into_iter().flatten() {
            if let Some(n) = f.as_str()
                && !names.iter().any(|m| m == n)
            {
                names.push(n.to_string());
            }
        }
    }
    Ok(names)
}

/// A version-2 rotation: the smallest three of `w x y z` (times √2) in the
/// first three bytes, the largest's place in the fourth as 252 + its index.
fn smallest_three(i: usize, px: &[u8]) -> Result<[f32; 4], SplatError> {
    let largest = px[3].wrapping_sub(252) as usize;
    if largest > 3 {
        return Err(SplatError::new(format!(
            "SOG: splat {i}: a rotation's mark {}",
            px[3]
        )));
    }
    let three: [f32; 3] =
        std::array::from_fn(|k| (px[k] as f32 / 255.0 - 0.5) * std::f32::consts::SQRT_2);
    let mut wxyz = [0f32; 4];
    let mut k = 0;
    for (j, c) in wxyz.iter_mut().enumerate() {
        if j != largest {
            *c = three[k];
            k += 1;
        }
    }
    wxyz[largest] = (1.0 - three.iter().map(|c| c * c).sum::<f32>())
        .max(0.0)
        .sqrt();
    Ok(normalize_quat([wxyz[1], wxyz[2], wxyz[3], wxyz[0]]))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A SOG as `splat-transform` writes one (`SOG_FILE`): read whole, its
    /// splats where its range says, unit rotations, colours near 0..1.
    #[test]
    fn a_published_sog_reads() {
        let Ok(path) = std::env::var("SOG_FILE") else {
            return;
        };
        let s = GaussianSplats::from_sog(&std::fs::read(path).unwrap()).unwrap();
        assert!(s.len() > 1000);
        let (lo, hi) =
            s.positions
                .iter()
                .fold(([f32::MAX; 3], [f32::MIN; 3]), |(mut lo, mut hi), p| {
                    for k in 0..3 {
                        lo[k] = lo[k].min(p[k]);
                        hi[k] = hi[k].max(p[k]);
                    }
                    (lo, hi)
                });
        eprintln!("{} splats, from {lo:?} to {hi:?}", s.len());
        assert!(s
            .rotations
            .iter()
            .all(|q| (q.iter().map(|c| c * c).sum::<f32>() - 1.0).abs() < 1e-3));
        let mean: [f32; 3] =
            std::array::from_fn(|k| s.colors.iter().map(|c| c[k]).sum::<f32>() / s.len() as f32);
        eprintln!(
            "mean colour {mean:?}, mean opacity {}",
            s.opacities.iter().sum::<f32>() / s.len() as f32
        );
        assert!(mean.iter().all(|c| (-0.5..1.5).contains(c)));
    }

    #[test]
    fn not_a_sog() {
        assert!(GaussianSplats::from_sog(b"not a zip at all, not even close to one").is_err());
    }
}
