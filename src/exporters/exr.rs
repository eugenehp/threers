//! OpenEXR output: linear HDR images and their render passes as scanline
//! EXR, half or full float, uncompressed or zlib — what three.js's
//! `EXRExporter` writes, and the layers a compositor reads.

const EXR_MAGIC: [u8; 4] = [0x76, 0x2f, 0x31, 0x01];

/// Encode linear RGBA f32 (`width × height × 4`) as a ZIP-compressed scanline EXR.
pub fn encode_exr_rgba(width: u32, height: u32, hdr: &[f32]) -> Result<Vec<u8>, String> {
    encode_exr_layers(width, height, &[("", hdr)])
}

/// Encode several linear RGBA f32 images (`width × height × 4` each) as the
/// layers of one ZIP-compressed scanline EXR, the way a compositor reads
/// render passes: a layer named `"DiffDir"` becomes channels `DiffDir.R`,
/// `DiffDir.G`, `DiffDir.B` and `DiffDir.A`, and the one named `""` the plain
/// `R`, `G`, `B`, `A` a viewer shows as the image. Half floats.
pub fn encode_exr_layers(
    width: u32,
    height: u32,
    layers: &[(&str, &[f32])],
) -> Result<Vec<u8>, String> {
    let expected = width as usize * height as usize * 4;
    for (name, hdr) in layers {
        if hdr.len() != expected {
            return Err(format!(
                "layer {name:?} has {} floats, expected {expected} for {width}×{height}",
                hdr.len()
            ));
        }
    }
    let mut channels = Vec::new();
    for (name, hdr) in layers {
        for (ci, c) in ["R", "G", "B", "A"].iter().enumerate() {
            let full = if name.is_empty() {
                c.to_string()
            } else {
                format!("{name}.{c}")
            };
            channels.push(ExrChannel {
                name: full,
                data: hdr,
                stride: 4,
                offset: ci,
                float: false,
            });
        }
    }
    encode_exr_channels(width, height, &channels, &[])
}

/// One channel of an EXR [`encode_exr_channels`] writes: the pixel's value
/// at `data[pixel * stride + offset]`, as a half float or (`float`) a full
/// one — what depth and position need, whose values a half's eleven bits of
/// precision would band.
pub struct ExrChannel<'a> {
    pub name: String,
    pub data: &'a [f32],
    pub stride: usize,
    pub offset: usize,
    pub float: bool,
}

/// Encode any set of channels (`width × height` values each, see
/// [`ExrChannel`]) as one ZIP-compressed scanline EXR. Names follow the
/// compositor's convention, `layer.channel`: `Z`, `P.R`, `N.G`, …. `strings`
/// are written as string attributes of the header (Cryptomatte's metadata).
pub fn encode_exr_channels(
    width: u32,
    height: u32,
    channels: &[ExrChannel<'_>],
    strings: &[(String, String)],
) -> Result<Vec<u8>, String> {
    encode_exr_with(width, height, channels, strings, &ExrOptions::default())
}

/// How an EXR's scanlines are stored — three.js `EXRExporter`'s
/// `compression` option.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ExrCompression {
    /// `NO_COMPRESSION`.
    None,
    /// `ZIPS_COMPRESSION`: zlib, one scanline a block.
    Zips,
    /// `ZIP_COMPRESSION`: zlib, sixteen scanlines a block.
    #[default]
    Zip,
}

/// The CIE xy of an image's red, green and blue primaries and its white
/// point, as the EXR `chromaticities` attribute holds them.
pub type Chromaticities = [f32; 8];

/// Rec. 709 / sRGB primaries, D65 white: what OpenEXR assumes when an image
/// says nothing.
pub const SRGB_CHROMATICITIES: Chromaticities =
    [0.64, 0.33, 0.30, 0.60, 0.15, 0.06, 0.3127, 0.3290];

/// ACEScg's AP1 primaries and the ACES white point (≈ D60).
pub const ACESCG_CHROMATICITIES: Chromaticities =
    [0.713, 0.293, 0.165, 0.830, 0.128, 0.044, 0.32168, 0.33767];

/// Linear sRGB (D65) to ACEScg (AP1, D60), the Bradford-adapted matrix of
/// the ACES reference: equal-energy white stays white.
pub fn linear_srgb_to_acescg(c: [f32; 3]) -> [f32; 3] {
    const M: [[f32; 3]; 3] = [
        [0.613_097_4, 0.339_523_1, 0.047_379_45],
        [0.070_193_72, 0.916_353_9, 0.013_452_4],
        [0.020_615_59, 0.109_569_8, 0.869_814_6],
    ];
    [
        M[0][0] * c[0] + M[0][1] * c[1] + M[0][2] * c[2],
        M[1][0] * c[0] + M[1][1] * c[1] + M[1][2] * c[2],
        M[2][0] * c[0] + M[2][1] * c[1] + M[2][2] * c[2],
    ]
}

/// What [`encode_exr_with`] writes beyond the channels: how they are
/// compressed, and which primaries they are in (written as the
/// `chromaticities` attribute; `None` leaves it out, which readers take as
/// sRGB's).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ExrOptions {
    pub compression: ExrCompression,
    pub chromaticities: Option<Chromaticities>,
}

/// [`encode_exr_channels`] with the compression and primaries chosen.
pub fn encode_exr_with(
    width: u32,
    height: u32,
    channels: &[ExrChannel<'_>],
    strings: &[(String, String)],
    options: &ExrOptions,
) -> Result<Vec<u8>, String> {
    let w = width as usize;
    let h = height as usize;
    if w == 0 || h == 0 {
        return Err("invalid EXR dimensions".into());
    }
    for c in channels {
        if c.stride == 0 || c.offset >= c.stride || c.data.len() < w * h * c.stride {
            return Err(format!(
                "channel {:?} does not hold {width}×{height} values",
                c.name
            ));
        }
    }
    // In the alphabetical order the channel list and each scanline must have.
    let mut channels: Vec<&ExrChannel<'_>> = channels.iter().collect();
    channels.sort_by(|a, b| a.name.as_bytes().cmp(b.name.as_bytes()));
    if channels.windows(2).any(|p| p[0].name == p[1].name) {
        return Err("two channels share a name".into());
    }

    let mut f = Vec::new();
    f.extend_from_slice(&EXR_MAGIC);
    // Version 2; bit 11 ("long names") once a channel name passes 31 bytes.
    let long_names =
        channels.iter().any(|c| c.name.len() > 31) || strings.iter().any(|(n, _)| n.len() > 31);
    f.extend_from_slice(&(2u32 | if long_names { 0x400 } else { 0 }).to_le_bytes());

    let attr = |name: &str, ty: &str, data: &[u8], f: &mut Vec<u8>| {
        f.extend_from_slice(name.as_bytes());
        f.push(0);
        f.extend_from_slice(ty.as_bytes());
        f.push(0);
        f.extend_from_slice(&(data.len() as u32).to_le_bytes());
        f.extend_from_slice(data);
    };

    // chlist: HALF or FLOAT samples, no sub-sampling.
    let mut chlist = Vec::new();
    for c in &channels {
        chlist.extend_from_slice(c.name.as_bytes());
        chlist.push(0);
        chlist.extend_from_slice(&(if c.float { 2i32 } else { 1 }).to_le_bytes()); // FLOAT / HALF
        chlist.extend_from_slice(&[0, 0, 0, 0]);
        chlist.extend_from_slice(&1i32.to_le_bytes());
        chlist.extend_from_slice(&1i32.to_le_bytes());
    }
    chlist.push(0);
    attr("channels", "chlist", &chlist, &mut f);
    let (code, scanlines_per_block) = match options.compression {
        ExrCompression::None => (0u8, 1),
        ExrCompression::Zips => (2, 1),
        ExrCompression::Zip => (3, 16),
    };
    attr("compression", "compression", &[code], &mut f);
    if let Some(c) = options.chromaticities {
        let bytes: Vec<u8> = c.iter().flat_map(|v| v.to_le_bytes()).collect();
        attr("chromaticities", "chromaticities", &bytes, &mut f);
    }
    let mut dw = Vec::new();
    for v in [0i32, 0, width as i32 - 1, height as i32 - 1] {
        dw.extend_from_slice(&v.to_le_bytes());
    }
    attr("dataWindow", "box2i", &dw, &mut f);
    attr("displayWindow", "box2i", &dw, &mut f);
    attr("lineOrder", "lineOrder", &[0u8], &mut f); // increasing Y
    attr("pixelAspectRatio", "float", &1.0f32.to_le_bytes(), &mut f);
    let mut centre = Vec::new();
    centre.extend_from_slice(&0.0f32.to_le_bytes());
    centre.extend_from_slice(&0.0f32.to_le_bytes());
    attr("screenWindowCenter", "v2f", &centre, &mut f);
    attr("screenWindowWidth", "float", &1.0f32.to_le_bytes(), &mut f);
    for (name, value) in strings {
        attr(name, "string", value.as_bytes(), &mut f);
    }
    f.push(0); // end of header

    let chunks = h.div_ceil(scanlines_per_block);
    let table = f.len();
    f.extend_from_slice(&vec![0u8; chunks * 8]);

    let bytes_per_scanline: usize = channels
        .iter()
        .map(|c| w * if c.float { 4 } else { 2 })
        .sum();
    for chunk in 0..chunks {
        let first_y = chunk * scanlines_per_block;
        let lines = scanlines_per_block.min(h - first_y);
        let mut raw = Vec::with_capacity(lines * bytes_per_scanline);
        for line in 0..lines {
            let row = (first_y + line) * w;
            for c in &channels {
                for x in 0..w {
                    let v = c.data[(row + x) * c.stride + c.offset];
                    if c.float {
                        raw.extend_from_slice(&v.to_le_bytes());
                    } else {
                        raw.extend_from_slice(&f32_to_f16(v).to_le_bytes());
                    }
                }
            }
        }
        let offset = f.len() as u64;
        f[table + chunk * 8..table + chunk * 8 + 8].copy_from_slice(&offset.to_le_bytes());
        // A chunk that compression does not shrink is stored as it is: a
        // reader takes one the size of its raw data to be uncompressed, and
        // OpenEXR rejects one that is larger.
        let payload = if options.compression == ExrCompression::None {
            raw
        } else {
            let packed = crate::utils::png::zlib(&exr_pack(&raw));
            if packed.len() < raw.len() {
                packed
            } else {
                raw
            }
        };
        f.extend_from_slice(&(first_y as i32).to_le_bytes());
        f.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        f.extend_from_slice(&payload);
    }
    Ok(f)
}

fn f32_to_f16(v: f32) -> u16 {
    crate::math::float::f32_to_f16(v)
}

fn exr_pack(raw: &[u8]) -> Vec<u8> {
    let half = raw.len().div_ceil(2);
    let mut split = vec![0u8; raw.len()];
    let (mut lo, mut hi) = (0usize, half);
    for (i, &b) in raw.iter().enumerate() {
        if i % 2 == 0 {
            split[lo] = b;
            lo += 1;
        } else {
            split[hi] = b;
            hi += 1;
        }
    }
    let mut out = split.clone();
    for i in (1..out.len()).rev() {
        out[i] = split[i].wrapping_sub(split[i - 1]).wrapping_add(128);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loaders::ExrLoader;

    fn ramp(w: u32, h: u32) -> Vec<f32> {
        let mut hdr = vec![0.0f32; (w * h * 4) as usize];
        for (i, px) in hdr.chunks_mut(4).enumerate() {
            let (x, y) = (i as u32 % w, i as u32 / w);
            px.copy_from_slice(&[x as f32 * 0.25, y as f32 * 3.0, 0.5, 1.0]);
        }
        hdr
    }

    /// Every compression decodes to what went in, and none is larger than
    /// the raw scanlines need.
    #[test]
    fn every_compression_round_trips() {
        let (w, h) = (5u32, 19u32);
        let hdr = ramp(w, h);
        let channels: Vec<ExrChannel<'_>> = ["R", "G", "B", "A"]
            .iter()
            .enumerate()
            .map(|(i, c)| ExrChannel {
                name: c.to_string(),
                data: &hdr,
                stride: 4,
                offset: i,
                float: true,
            })
            .collect();
        for compression in [
            ExrCompression::None,
            ExrCompression::Zips,
            ExrCompression::Zip,
        ] {
            let bytes = encode_exr_with(
                w,
                h,
                &channels,
                &[],
                &ExrOptions {
                    compression,
                    chromaticities: None,
                },
            )
            .expect("encode");
            let (iw, ih, data) = ExrLoader::parse_layer_f32(&bytes, "").expect("decode");
            assert_eq!((iw, ih), (w, h), "{compression:?}");
            for (a, b) in data.iter().zip(&hdr) {
                assert!((a - b).abs() < 1e-6, "{compression:?}: {a} vs {b}");
            }
        }
    }

    /// The chromaticities attribute is written when asked for, with its
    /// eight floats, and not otherwise.
    #[test]
    fn chromaticities_are_written() {
        let hdr = ramp(2, 2);
        let channel = [ExrChannel {
            name: "Y".into(),
            data: &hdr,
            stride: 4,
            offset: 0,
            float: false,
        }];
        let find = |bytes: &[u8]| {
            let key = b"chromaticities\0chromaticities\0";
            bytes.windows(key.len()).position(|w| w == key).map(|p| {
                let at = p + key.len() + 4;
                (0..8)
                    .map(|i| {
                        f32::from_le_bytes(bytes[at + i * 4..at + i * 4 + 4].try_into().unwrap())
                    })
                    .collect::<Vec<_>>()
            })
        };
        let plain = encode_exr_channels(2, 2, &channel, &[]).unwrap();
        assert!(find(&plain).is_none());
        let aces = encode_exr_with(
            2,
            2,
            &channel,
            &[],
            &ExrOptions {
                chromaticities: Some(ACESCG_CHROMATICITIES),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(find(&aces).unwrap(), ACESCG_CHROMATICITIES.to_vec());
    }

    /// ACEScg keeps white white and puts sRGB's saturated primaries inside
    /// its own wider gamut (all positive).
    #[test]
    fn srgb_to_acescg_keeps_white() {
        let w = linear_srgb_to_acescg([1.0, 1.0, 1.0]);
        for c in w {
            assert!((c - 1.0).abs() < 1e-5, "{w:?}");
        }
        for p in [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]] {
            let q = linear_srgb_to_acescg(p);
            assert!(q.iter().all(|&c| c > 0.0), "{p:?} -> {q:?}");
        }
    }
}
