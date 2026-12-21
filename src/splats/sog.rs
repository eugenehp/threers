//! PlayCanvas's SOG (version 2, as `splat-transform` writes it): a zip of
//! WebP images and a `meta.json`, each splat a pixel of each image (row by
//! row). About a twentieth of the trainer's PLY.
//!
//! - `means_l` / `means_u`: each axis's position as 16 bits, low and high
//!   bytes, over `means.mins..maxs` of `sign(v) ln(|v| + 1)`.
//! - `quats`: the "smallest three" (`w x y z` order, times √2), the largest's
//!   place in the alpha as 252 + its index.
//! - `scales`: each axis's index into `scales.codebook` (log standard
//!   deviations).
//! - `sh0`: each channel's index into `sh0.codebook` (`f_dc`), opacity in the
//!   alpha (0..255).
//!
//! The higher bands (`shN`: a palette of coefficients and each splat's
//! entry) are not read: the splats come out at degree 0.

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
    /// Reads a SOG (PlayCanvas, version 2): see the module's notes. Degree
    /// 0: the higher bands are left out.
    pub fn from_sog(bytes: &[u8]) -> Result<Self, SplatError> {
        let bad = |m: String| SplatError::new(format!("SOG: {m}"));
        let files = members(bytes)?;
        let file = |name: &str| {
            files
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, b)| b.as_slice())
                .ok_or_else(|| bad(format!("no {name}")))
        };
        let meta: serde_json::Value = serde_json::from_slice(file("meta.json")?)
            .map_err(|e| bad(format!("meta.json: {e}")))?;
        if meta["version"].as_u64() != Some(2) {
            return Err(bad(format!("version {}, not 2", meta["version"])));
        }
        let n = meta["count"]
            .as_u64()
            .ok_or_else(|| bad("no count".into()))? as usize;
        let floats = |v: &serde_json::Value, what: &str| -> Result<Vec<f32>, SplatError> {
            v.as_array()
                .map(|a| a.iter().map(|x| x.as_f64().unwrap_or(0.0) as f32).collect())
                .ok_or_else(|| bad(format!("no {what}")))
        };
        let image = |part: &str, k: usize| -> Result<Vec<u8>, SplatError> {
            let name = meta[part]["files"][k]
                .as_str()
                .ok_or_else(|| bad(format!("no {part} file")))?;
            let (px, _) = rgba(name, file(name)?)?;
            if px.len() < n * 4 {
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

        let mut out = GaussianSplats {
            positions: Vec::with_capacity(n),
            scales: Vec::with_capacity(n),
            rotations: Vec::with_capacity(n),
            opacities: Vec::with_capacity(n),
            colors: Vec::with_capacity(n),
            ..Default::default()
        };
        for i in 0..n {
            let p = i * 4;
            out.positions.push(std::array::from_fn(|k| {
                let q = (lo[p + k] as u32 | (hi[p + k] as u32) << 8) as f32 / 65535.0;
                let v = mins[k] + (maxs[k] - mins[k]) * q;
                v.signum() * (v.abs().exp() - 1.0)
            }));
            // the smallest three (w x y z order, times √2), the largest rebuilt
            let largest = quats[p + 3].wrapping_sub(252) as usize;
            if largest > 3 {
                return Err(bad(format!(
                    "splat {i}: a rotation's mark {}",
                    quats[p + 3]
                )));
            }
            let three: [f32; 3] = std::array::from_fn(|k| {
                (quats[p + k] as f32 / 255.0 - 0.5) * std::f32::consts::SQRT_2
            });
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
            out.rotations
                .push(normalize_quat([wxyz[1], wxyz[2], wxyz[3], wxyz[0]]));
            out.scales.push(std::array::from_fn(|k| {
                scale_book[scales[p + k] as usize].exp()
            }));
            out.colors.push(std::array::from_fn(|k| {
                0.5 + SH_C0 * color_book[sh0[p + k] as usize]
            }));
            out.opacities.push(sh0[p + 3] as f32 / 255.0);
        }
        Ok(out)
    }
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
