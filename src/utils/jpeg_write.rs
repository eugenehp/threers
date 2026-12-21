//! Baseline JPEG encoding, the lossy counterpart of [`png`](super::png)'s
//! encoder for renders and photographs, where a PNG is several times the
//! size for no difference anyone sees. Pure Rust, no feature: the
//! sequential-DCT, Huffman-coded JPEG every decoder reads, with the
//! specification's example tables (ITU T.81 Annex K) scaled by a quality as
//! libjpeg scales them, so a quality means what it means elsewhere.

/// Zigzag position → row-major index in an 8×8 block.
const ZIGZAG: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

/// Annex K.1 quantization tables, row-major.
const LUMA_Q: [u16; 64] = [
    16, 11, 10, 16, 24, 40, 51, 61, 12, 12, 14, 19, 26, 58, 60, 55, 14, 13, 16, 24, 40, 57, 69, 56,
    14, 17, 22, 29, 51, 87, 80, 62, 18, 22, 37, 56, 68, 109, 103, 77, 24, 35, 55, 64, 81, 104, 113,
    92, 49, 64, 78, 87, 103, 121, 120, 101, 72, 92, 95, 98, 112, 100, 103, 99,
];
const CHROMA_Q: [u16; 64] = [
    17, 18, 24, 47, 99, 99, 99, 99, 18, 21, 26, 66, 99, 99, 99, 99, 24, 26, 56, 99, 99, 99, 99, 99,
    47, 66, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
    99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
];

/// Annex K.3 Huffman tables: code counts by length 1..=16, then symbols.
const DC_LUMA_BITS: [u8; 16] = [0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0];
const DC_CHROMA_BITS: [u8; 16] = [0, 3, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0];
const DC_VALUES: [u8; 12] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
const AC_LUMA_BITS: [u8; 16] = [0, 2, 1, 3, 3, 2, 4, 3, 5, 5, 4, 4, 0, 0, 1, 0x7d];
const AC_LUMA_VALUES: [u8; 162] = [
    0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21, 0x31, 0x41, 0x06, 0x13, 0x51, 0x61, 0x07,
    0x22, 0x71, 0x14, 0x32, 0x81, 0x91, 0xa1, 0x08, 0x23, 0x42, 0xb1, 0xc1, 0x15, 0x52, 0xd1, 0xf0,
    0x24, 0x33, 0x62, 0x72, 0x82, 0x09, 0x0a, 0x16, 0x17, 0x18, 0x19, 0x1a, 0x25, 0x26, 0x27, 0x28,
    0x29, 0x2a, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49,
    0x4a, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69,
    0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89,
    0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7,
    0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3, 0xc4, 0xc5,
    0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda, 0xe1, 0xe2,
    0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf1, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8,
    0xf9, 0xfa,
];
const AC_CHROMA_BITS: [u8; 16] = [0, 2, 1, 2, 4, 4, 3, 4, 7, 5, 4, 4, 0, 1, 2, 0x77];
const AC_CHROMA_VALUES: [u8; 162] = [
    0x00, 0x01, 0x02, 0x03, 0x11, 0x04, 0x05, 0x21, 0x31, 0x06, 0x12, 0x41, 0x51, 0x07, 0x61, 0x71,
    0x13, 0x22, 0x32, 0x81, 0x08, 0x14, 0x42, 0x91, 0xa1, 0xb1, 0xc1, 0x09, 0x23, 0x33, 0x52, 0xf0,
    0x15, 0x62, 0x72, 0xd1, 0x0a, 0x16, 0x24, 0x34, 0xe1, 0x25, 0xf1, 0x17, 0x18, 0x19, 0x1a, 0x26,
    0x27, 0x28, 0x29, 0x2a, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48,
    0x49, 0x4a, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68,
    0x69, 0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87,
    0x88, 0x89, 0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5,
    0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3,
    0xc4, 0xc5, 0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda,
    0xe2, 0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8,
    0xf9, 0xfa,
];

/// A Huffman table as (code, length) by symbol, from counts and symbols.
fn codes(bits: &[u8; 16], values: &[u8]) -> [(u16, u8); 256] {
    let mut table = [(0u16, 0u8); 256];
    let (mut code, mut k) = (0u16, 0usize);
    for (len, &n) in bits.iter().enumerate() {
        for _ in 0..n {
            table[values[k] as usize] = (code, len as u8 + 1);
            code += 1;
            k += 1;
        }
        code <<= 1;
    }
    table
}

/// libjpeg's quality scaling of a base table, returned in zigzag order.
fn scaled(base: &[u16; 64], quality: u8) -> [u16; 64] {
    let q = quality.clamp(1, 100) as u32;
    let scale = if q < 50 { 5000 / q } else { 200 - 2 * q };
    let mut out = [0u16; 64];
    for (z, &i) in ZIGZAG.iter().enumerate() {
        out[z] = ((base[i] as u32 * scale + 50) / 100).clamp(1, 255) as u16;
    }
    out
}

struct Bits {
    out: Vec<u8>,
    acc: u32,
    n: u32,
}

impl Bits {
    fn put(&mut self, code: u32, len: u8) {
        self.acc = (self.acc << len) | (code & ((1u32 << len) - 1));
        self.n += len as u32;
        while self.n >= 8 {
            let byte = (self.acc >> (self.n - 8)) as u8;
            self.out.push(byte);
            // A data byte of 0xFF would read as a marker: stuff a zero.
            if byte == 0xff {
                self.out.push(0);
            }
            self.n -= 8;
        }
        self.acc &= (1u32 << self.n) - 1;
    }

    fn flush(&mut self) {
        if self.n > 0 {
            let pad = 8 - self.n as u8;
            self.put((1 << pad) - 1, pad);
        }
    }
}

/// The number of bits in |v| and v's JPEG bit pattern (one's complement
/// for negatives).
fn magnitude(v: i32) -> (u8, u32) {
    let size = 32 - v.unsigned_abs().leading_zeros();
    let bits = if v < 0 { (v - 1) as u32 } else { v as u32 };
    (size as u8, bits)
}

/// The 8×8 forward DCT (orthonormal, as JPEG defines it), separably.
fn fdct(block: &[f32; 64], cos: &[[f32; 8]; 8]) -> [f32; 64] {
    let mut rows = [0f32; 64];
    for y in 0..8 {
        for u in 0..8 {
            rows[y * 8 + u] = (0..8).map(|x| block[y * 8 + x] * cos[u][x]).sum();
        }
    }
    let mut out = [0f32; 64];
    for u in 0..8 {
        for v in 0..8 {
            out[v * 8 + u] = (0..8).map(|y| rows[y * 8 + u] * cos[v][y]).sum();
        }
    }
    out
}

struct Component<'a> {
    dc: &'a [(u16, u8); 256],
    ac: &'a [(u16, u8); 256],
    quant: &'a [u16; 64],
    last_dc: i32,
}

fn encode_block(bits: &mut Bits, c: &mut Component, block: &[f32; 64], cos: &[[f32; 8]; 8]) {
    let coeffs = fdct(block, cos);
    let mut q = [0i32; 64];
    for (z, &i) in ZIGZAG.iter().enumerate() {
        q[z] = (coeffs[i] / c.quant[z] as f32).round() as i32;
    }
    let (size, value) = magnitude(q[0] - c.last_dc);
    c.last_dc = q[0];
    let (code, len) = c.dc[size as usize];
    bits.put(code as u32, len);
    bits.put(value, size);
    let mut run = 0u8;
    for &v in &q[1..] {
        if v == 0 {
            run += 1;
            continue;
        }
        while run >= 16 {
            let (code, len) = c.ac[0xf0];
            bits.put(code as u32, len);
            run -= 16;
        }
        let (size, value) = magnitude(v);
        let (code, len) = c.ac[((run << 4) | size) as usize];
        bits.put(code as u32, len);
        bits.put(value, size);
        run = 0;
    }
    if run > 0 {
        let (code, len) = c.ac[0x00];
        bits.put(code as u32, len);
    }
}

fn segment(out: &mut Vec<u8>, marker: u8, body: &[u8]) {
    out.extend_from_slice(&[0xff, marker]);
    out.extend_from_slice(&((body.len() + 2) as u16).to_be_bytes());
    out.extend_from_slice(body);
}

/// Encode 8-bit RGBA pixels (rows top-first; alpha ignored, so composite
/// first) as a baseline JPEG of `quality` 1..=100 (libjpeg's scale: 75 is
/// its default, 90 near-transparent for renders). Colour is stored at half
/// resolution each way (4:2:0) unless `full_chroma`, which keeps thin
/// coloured lines and small coloured text sharp at about a third more size.
///
/// Panics if `rgba.len() != width * height * 4` or either side is 0 or
/// above 65535.
pub fn encode_jpeg(
    width: u32,
    height: u32,
    rgba: &[u8],
    quality: u8,
    full_chroma: bool,
) -> Vec<u8> {
    let (w, h) = (width as usize, height as usize);
    assert!(
        w > 0 && h > 0 && w <= 65535 && h <= 65535,
        "jpeg: {width}×{height}"
    );
    assert_eq!(rgba.len(), w * h * 4, "jpeg: pixel count");

    // YCbCr (JFIF, full range), centred on zero for the DCT.
    let mut planes = [vec![0f32; w * h], vec![0f32; w * h], vec![0f32; w * h]];
    for (i, p) in rgba.as_chunks::<4>().0.iter().enumerate() {
        let (r, g, b) = (p[0] as f32, p[1] as f32, p[2] as f32);
        planes[0][i] = 0.299 * r + 0.587 * g + 0.114 * b - 128.0;
        planes[1][i] = -0.168_736 * r - 0.331_264 * g + 0.5 * b;
        planes[2][i] = 0.5 * r - 0.418_688 * g - 0.081_312 * b;
    }

    let luma_q = scaled(&LUMA_Q, quality);
    let chroma_q = scaled(&CHROMA_Q, quality);
    let tables = [
        codes(&DC_LUMA_BITS, &DC_VALUES),
        codes(&AC_LUMA_BITS, &AC_LUMA_VALUES),
        codes(&DC_CHROMA_BITS, &DC_VALUES),
        codes(&AC_CHROMA_BITS, &AC_CHROMA_VALUES),
    ];
    let mut cos = [[0f32; 8]; 8];
    for (u, row) in cos.iter_mut().enumerate() {
        let c = if u == 0 {
            std::f32::consts::FRAC_1_SQRT_2
        } else {
            1.0
        };
        for (x, v) in row.iter_mut().enumerate() {
            *v = 0.5 * c * ((2 * x + 1) as f32 * u as f32 * std::f32::consts::PI / 16.0).cos();
        }
    }

    let mut out = vec![0xff, 0xd8];
    segment(
        &mut out,
        0xe0,
        b"JFIF\0\x01\x01\x00\x00\x01\x00\x01\x00\x00",
    );
    for (id, q) in [(0u8, &luma_q), (1, &chroma_q)] {
        let mut body = vec![id];
        body.extend(q.iter().map(|&v| v as u8));
        segment(&mut out, 0xdb, &body);
    }
    let sub = if full_chroma { 1 } else { 2 };
    let luma_sampling = ((sub as u8) << 4) | sub as u8;
    let mut sof = vec![8];
    sof.extend_from_slice(&(height as u16).to_be_bytes());
    sof.extend_from_slice(&(width as u16).to_be_bytes());
    sof.extend_from_slice(&[3, 1, luma_sampling, 0, 2, 0x11, 1, 3, 0x11, 1]);
    segment(&mut out, 0xc0, &sof);
    for (class_id, bits, values) in [
        (0x00u8, &DC_LUMA_BITS, &DC_VALUES[..]),
        (0x10, &AC_LUMA_BITS, &AC_LUMA_VALUES[..]),
        (0x01, &DC_CHROMA_BITS, &DC_VALUES[..]),
        (0x11, &AC_CHROMA_BITS, &AC_CHROMA_VALUES[..]),
    ] {
        let mut body = vec![class_id];
        body.extend_from_slice(bits);
        body.extend_from_slice(values);
        segment(&mut out, 0xc4, &body);
    }
    segment(&mut out, 0xda, &[3, 1, 0x00, 2, 0x11, 3, 0x11, 0, 63, 0]);

    let mut bits = Bits { out, acc: 0, n: 0 };
    let mut comps = [
        Component {
            dc: &tables[0],
            ac: &tables[1],
            quant: &luma_q,
            last_dc: 0,
        },
        Component {
            dc: &tables[2],
            ac: &tables[3],
            quant: &chroma_q,
            last_dc: 0,
        },
        Component {
            dc: &tables[2],
            ac: &tables[3],
            quant: &chroma_q,
            last_dc: 0,
        },
    ];
    // An 8×8 block of a plane whose samples are `scale`×`scale` pixel
    // averages, edges repeated past the image.
    let block_of = |plane: &[f32], x0: usize, y0: usize, scale: usize| {
        let mut b = [0f32; 64];
        for by in 0..8 {
            for bx in 0..8 {
                let mut sum = 0.0;
                for dy in 0..scale {
                    for dx in 0..scale {
                        let x = (x0 + (bx * scale) + dx).min(w - 1);
                        let y = (y0 + (by * scale) + dy).min(h - 1);
                        sum += plane[y * w + x];
                    }
                }
                b[by * 8 + bx] = sum / (scale * scale) as f32;
            }
        }
        b
    };
    let mcu = 8 * sub;
    for my in (0..h).step_by(mcu) {
        for mx in (0..w).step_by(mcu) {
            for sy in 0..sub {
                for sx in 0..sub {
                    let b = block_of(&planes[0], mx + sx * 8, my + sy * 8, 1);
                    encode_block(&mut bits, &mut comps[0], &b, &cos);
                }
            }
            for k in 1..3 {
                let b = block_of(&planes[k], mx, my, sub);
                encode_block(&mut bits, &mut comps[k], &b, &cos);
            }
        }
    }
    bits.flush();
    let mut out = bits.out;
    out.extend_from_slice(&[0xff, 0xd9]);
    out
}

#[cfg(all(test, feature = "jpeg"))]
mod tests {
    use super::*;
    use crate::utils::jpeg::decode_jpeg;

    /// A render-like picture: a dark background, a lit gradient disc, thin
    /// bright lines, an odd size so the edge blocks are partial.
    fn picture(w: usize, h: usize) -> Vec<u8> {
        let mut px = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            for x in 0..w {
                let (dx, dy) = (x as f32 - w as f32 / 2.0, y as f32 - h as f32 / 2.0);
                let inside = dx * dx + dy * dy < (h as f32 / 3.0).powi(2);
                let mut c = if inside {
                    [
                        (80.0 + x as f32 * 0.8) as u8,
                        (120.0 + y as f32 * 0.5) as u8,
                        200,
                    ]
                } else {
                    [15, 18, 22]
                };
                if x % 37 == 0 || y % 41 == 0 {
                    c = [240, 230, 90];
                }
                px.extend_from_slice(&[c[0], c[1], c[2], 255]);
            }
        }
        px
    }

    fn gradient(w: usize, h: usize) -> Vec<u8> {
        let mut px = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            for x in 0..w {
                let n = (((x * 2_654_435_761) ^ (y * 40_503)).wrapping_mul(2_246_822_519) >> 29)
                    as u8
                    % 5; // noise, as renders have
                px.extend_from_slice(&[(x * 250 / w) as u8 + n, (y * 255 / h) as u8, 128 - n, 255]);
            }
        }
        px
    }

    /// Halved colour resolution loses only colour detail: a smooth picture
    /// comes back within a few levels either way.
    #[test]
    fn subsampled_colour_is_where_it_was() {
        let (w, h) = (203, 141);
        let px = gradient(w, h);
        for full in [false, true] {
            let back = decode_jpeg(&encode_jpeg(w as u32, h as u32, &px, 90, full)).unwrap();
            let worst = px
                .iter()
                .zip(&back.rgba)
                .map(|(a, b)| (*a as i32 - *b as i32).abs())
                .max()
                .unwrap();
            assert!(worst <= 8, "full {full}: off by {worst}");
        }
    }

    fn psnr(a: &[u8], b: &[u8]) -> f64 {
        let mut se = 0f64;
        let mut n = 0f64;
        for (p, q) in a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0) {
            for k in 0..3 {
                se += (p[k] as f64 - q[k] as f64).powi(2);
                n += 1.0;
            }
        }
        10.0 * (255f64.powi(2) / (se / n)).log10()
    }

    #[test]
    fn a_decoder_reads_it_back_close() {
        let (w, h) = (203, 141);
        let px = picture(w, h);
        for (quality, full, floor) in [
            (90u8, true, 38.0),
            (100, true, 50.0),
            (50, true, 28.0),
            (90, false, 24.0),
        ] {
            let jpeg = encode_jpeg(w as u32, h as u32, &px, quality, full);
            let back = decode_jpeg(&jpeg).expect("decodes");
            assert_eq!((back.width, back.height), (w as u32, h as u32));
            let p = psnr(&px, &back.rgba);
            assert!(p > floor, "quality {quality} full {full}: {p:.1} dB");
        }
    }

    #[test]
    fn quality_trades_size() {
        let (w, h) = (320, 240);
        let px = picture(w, h);
        let sizes: Vec<usize> = [30u8, 75, 95]
            .iter()
            .map(|&q| encode_jpeg(w as u32, h as u32, &px, q, false).len())
            .collect();
        assert!(sizes[0] < sizes[1] && sizes[1] < sizes[2], "{sizes:?}");
        // A smooth picture, where a PNG has nothing to repeat, is several
        // times smaller.
        let smooth = gradient(w, h);
        let jpeg = encode_jpeg(w as u32, h as u32, &smooth, 90, false).len();
        let png = crate::encode_png(w as u32, h as u32, &smooth).len();
        assert!(jpeg * 2 < png, "{jpeg} vs {png}");
    }

    #[test]
    fn one_pixel_and_flat_images_encode() {
        for (w, h) in [(1, 1), (8, 8), (17, 3)] {
            let px = [200u8, 10, 10, 255].repeat(w * h);
            let back = decode_jpeg(&encode_jpeg(w as u32, h as u32, &px, 85, false)).unwrap();
            assert!(psnr(&px, &back.rgba) > 30.0);
        }
    }
}
