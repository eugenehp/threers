//! `EXT_meshopt_compression` — meshoptimizer's vertex and index codecs.
//!
//! A large share of the `.glb` on the web is compressed, and a loader that
//! cannot decode it fails on real files while passing every test built from
//! files it wrote itself. This is a port of meshoptimizer's *reference*
//! decoder (`meshopt_decoder_reference.js`, MIT, Arseny Kapoulkine / Jasper
//! St. Pierre) rather than a reading of the specification, because a codec
//! recalled rather than transcribed decodes to plausible numbers instead of to
//! an error — and the numbers here are vertex positions, which look like a
//! modelling mistake when they are wrong.
//!
//! Three streams, named by the `mode` on the buffer view:
//!
//! | mode | what it holds |
//! |---|---|
//! | `ATTRIBUTES` | interleaved vertices, byte-plane delta coded |
//! | `TRIANGLES` | a triangle list, coded against two FIFOs of recent edges and vertices |
//! | `INDICES` | a plain index sequence, LEB128 deltas |
//!
//! `ATTRIBUTES` may carry a *filter* as well, which is a second decode step
//! that turns the stored bits into octahedral normals, quaternions, shared-
//! exponent floats or YCoCg colour.

/// How a stream is coded.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Mode {
    Attributes,
    Triangles,
    Indices,
}

/// The second decode step an attribute stream may ask for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Filter {
    None,
    Octahedral,
    Quaternion,
    Exponential,
    Color,
}

#[derive(Debug, PartialEq)]
pub enum MeshoptError {
    /// The leading byte is not one this decoder knows.
    BadHeader,
    /// A stride or count the codec does not allow — an octahedral filter on a
    /// 12-byte stride, an index buffer that is not whole triangles.
    BadParameters,
    /// The stream ended, or claimed a length that does not fit it.
    Truncated,
}

impl Mode {
    pub fn parse(name: &str) -> Option<Mode> {
        match name {
            "ATTRIBUTES" => Some(Mode::Attributes),
            "TRIANGLES" => Some(Mode::Triangles),
            "INDICES" => Some(Mode::Indices),
            _ => None,
        }
    }
}

impl Filter {
    pub fn parse(name: &str) -> Filter {
        match name {
            "OCTAHEDRAL" => Filter::Octahedral,
            "QUATERNION" => Filter::Quaternion,
            "EXPONENTIAL" => Filter::Exponential,
            "COLOR" => Filter::Color,
            _ => Filter::None,
        }
    }
}

/// Decode one buffer view, as glTF asks for it.
pub fn decode(
    count: usize,
    stride: usize,
    source: &[u8],
    mode: Mode,
    filter: Filter,
) -> Result<Vec<u8>, MeshoptError> {
    let mut target = vec![
        0u8;
        count
            .checked_mul(stride)
            .ok_or(MeshoptError::BadParameters)?
    ];
    match mode {
        Mode::Attributes => {
            decode_vertex_buffer(&mut target, count, stride, source)?;
            apply_filter(&mut target, count, stride, filter)?;
        }
        Mode::Triangles => decode_index_buffer(&mut target, count, stride, source)?,
        Mode::Indices => decode_index_sequence(&mut target, count, stride, source)?,
    }
    Ok(target)
}

fn dezig(v: u32) -> u32 {
    if v & 1 != 0 {
        !(v >> 1)
    } else {
        v >> 1
    }
}

/// A cursor that reports the end of the stream instead of panicking at it.
struct Bytes<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Bytes<'a> {
    fn byte(&mut self) -> Result<u8, MeshoptError> {
        let v = *self.data.get(self.at).ok_or(MeshoptError::Truncated)?;
        self.at += 1;
        Ok(v)
    }

    fn at(&self, index: usize) -> Result<u8, MeshoptError> {
        self.data.get(index).copied().ok_or(MeshoptError::Truncated)
    }

    fn slice(&mut self, n: usize) -> Result<&'a [u8], MeshoptError> {
        let end = self.at.checked_add(n).ok_or(MeshoptError::Truncated)?;
        let s = self.data.get(self.at..end).ok_or(MeshoptError::Truncated)?;
        self.at = end;
        Ok(s)
    }

    /// LEB128, as the index codecs write their escapes.
    fn leb128(&mut self) -> Result<u32, MeshoptError> {
        let mut n: u32 = 0;
        let mut shift = 0;
        loop {
            let b = self.byte()?;
            n |= ((b & 0x7f) as u32) << shift;
            if b < 0x80 {
                return Ok(n);
            }
            shift += 7;
            if shift > 28 {
                return Err(MeshoptError::Truncated);
            }
        }
    }
}

/// The interleaved vertex stream.
///
/// Deltas are stored one *byte plane* at a time — every vertex's first byte,
/// then every vertex's second byte — because the high byte of a coordinate
/// changes far less often than the low one, and a plane of mostly-equal bytes
/// compresses to almost nothing. Version 1 adds per-4-byte-group "channels",
/// which say whether a group is delta-coded as bytes, as 16-bit values, or as
/// rotated XOR.
fn decode_vertex_buffer(
    target: &mut [u8],
    count: usize,
    stride: usize,
    source: &[u8],
) -> Result<(), MeshoptError> {
    let header = *source.first().ok_or(MeshoptError::Truncated)?;
    if header != 0xa0 && header != 0xa1 {
        return Err(MeshoptError::BadHeader);
    }
    let version = (header & 0x0f) as usize;
    if stride == 0 || stride > 256 || !stride.is_multiple_of(4) {
        return Err(MeshoptError::BadParameters);
    }

    let max_block = ((0x2000 / stride) & !0x0f).clamp(1, 0x100);
    let tail_size = if version == 0 {
        stride
    } else {
        stride + stride / 4
    };
    let tail_at = source
        .len()
        .checked_sub(tail_size)
        .ok_or(MeshoptError::Truncated)?;

    // The tail holds what the first block's deltas are relative to, and for
    // version 1 the channel modes as well.
    let mut last = source
        .get(tail_at..tail_at + stride)
        .ok_or(MeshoptError::Truncated)?
        .to_vec();
    let channels = if version == 0 {
        Vec::new()
    } else {
        source
            .get(tail_at + stride..tail_at + tail_size)
            .ok_or(MeshoptError::Truncated)?
            .to_vec()
    };

    // Bits per delta, by version and control mode.
    const MODES: [[u32; 4]; 3] = [
        [0, 2, 4, 8], // version 0
        [0, 1, 2, 4], // version 1, control 0
        [1, 2, 4, 8], // version 1, control 1
    ];

    let mut reader = Bytes {
        data: source,
        at: 1,
    };
    let mut deltas = vec![0u8; max_block * stride];

    let mut base = 0usize;
    while base < count {
        let block = (count - base).min(max_block);
        let groups = (block + 0x0f) >> 4;
        let header_bytes = (groups + 3) >> 2;

        let control_at = reader.at;
        if version != 0 {
            reader.at += stride / 4;
        }
        deltas[..block * stride].fill(0);

        for byte in 0..stride {
            let delta_base = byte * block;
            let control = if version == 0 {
                0u8
            } else {
                (reader.at(control_at + (byte >> 2))? >> ((byte & 3) << 1)) & 3
            };
            // 2: the whole plane is zero. 3: stored verbatim, no header.
            if control == 2 {
                continue;
            }
            if control == 3 {
                let raw = reader.slice(block)?;
                deltas[delta_base..delta_base + block].copy_from_slice(raw);
                continue;
            }

            let header_at = reader.at;
            reader.at += header_bytes;
            for group in 0..groups {
                let selector = (reader.at(header_at + (group >> 2))? >> ((group & 3) << 1)) & 3;
                let bits = MODES[if version == 0 {
                    0
                } else {
                    control as usize + 1
                }][selector as usize];
                let out = delta_base + (group << 4);
                match bits {
                    // Every delta in the group is zero; nothing is stored.
                    0 => {}
                    // Sentinel encodings: the packed value is the delta unless
                    // it is all ones, which means "read a whole byte instead".
                    1 => {
                        let packed = reader.slice(2)?;
                        for m in 0..16 {
                            let mut d = (packed[m >> 3] >> (m & 7)) & 1;
                            if d == 1 {
                                d = reader.byte()?;
                            }
                            set(&mut deltas, out + m, d);
                        }
                    }
                    2 => {
                        let packed = reader.slice(4)?;
                        for m in 0..16 {
                            let shift = 6 - ((m & 3) << 1);
                            let mut d = (packed[m >> 2] >> shift) & 3;
                            if d == 3 {
                                d = reader.byte()?;
                            }
                            set(&mut deltas, out + m, d);
                        }
                    }
                    4 => {
                        let packed = reader.slice(8)?;
                        for m in 0..16 {
                            let shift = 4 - ((m & 1) << 2);
                            let mut d = (packed[m >> 1] >> shift) & 0x0f;
                            if d == 0x0f {
                                d = reader.byte()?;
                            }
                            set(&mut deltas, out + m, d);
                        }
                    }
                    _ => {
                        let raw = reader.slice(16)?;
                        for (m, v) in raw.iter().enumerate() {
                            set(&mut deltas, out + m, *v);
                        }
                    }
                }
            }
        }

        // Deltas are now a plane per byte; fold them into vertices a channel
        // (4 bytes, one mode) at a time, down each plane (channels are
        // independent, so this is the vertex-by-vertex order's result without
        // its per-byte mode test and bounds check).
        let out = target
            .get_mut(base * stride..(base + block) * stride)
            .ok_or(MeshoptError::BadParameters)?;
        for group in (0..stride).step_by(4) {
            let mode = if version == 0 {
                0
            } else {
                channels[group >> 2] & 3
            };
            match mode {
                // Byte deltas, zigzagged, against the previous vertex.
                0 => {
                    for byte in group..group + 4 {
                        let plane = &deltas[byte * block..(byte + 1) * block];
                        let mut v = last[byte];
                        for (element, &d) in plane.iter().enumerate() {
                            v = v.wrapping_add(dezig(d as u32) as u8);
                            out[element * stride + byte] = v;
                        }
                        last[byte] = v;
                    }
                }
                // 16-bit deltas across each pair of bytes.
                1 => {
                    for byte in (group..group + 4).step_by(2) {
                        let lo = &deltas[byte * block..(byte + 1) * block];
                        let hi = &deltas[(byte + 1) * block..(byte + 2) * block];
                        let mut v = last[byte] as u16 | ((last[byte + 1] as u16) << 8);
                        for element in 0..block {
                            let d = dezig(lo[element] as u32 | ((hi[element] as u32) << 8)) as u16;
                            v = v.wrapping_add(d);
                            out[element * stride + byte] = v as u8;
                            out[element * stride + byte + 1] = (v >> 8) as u8;
                        }
                        last[byte] = v as u8;
                        last[byte + 1] = (v >> 8) as u8;
                    }
                }
                // 32-bit XOR against a rotation of the delta, which is how
                // float mantissas compress when the exponent is stable.
                2 => {
                    let rot = (channels[group >> 2] >> 4) as u32 % 32;
                    let mut was = u32::from_le_bytes([
                        last[group],
                        last[group + 1],
                        last[group + 2],
                        last[group + 3],
                    ]);
                    for element in 0..block {
                        let mut d = 0u32;
                        for i in 0..4 {
                            d |= (deltas[(group + i) * block + element] as u32) << (8 * i);
                        }
                        was ^= d.rotate_right(rot);
                        let x = was.to_le_bytes();
                        let at = element * stride + group;
                        out[at] = x[0];
                        out[at + 1] = x[1];
                        out[at + 2] = x[2];
                        out[at + 3] = x[3];
                    }
                    last[group..group + 4].copy_from_slice(&was.to_le_bytes());
                }
                _ => return Err(MeshoptError::BadParameters),
            }
        }
        base += block;
    }
    Ok(())
}

fn set(buffer: &mut [u8], at: usize, value: u8) {
    if let Some(slot) = buffer.get_mut(at) {
        *slot = value;
    }
}

/// A triangle list.
///
/// Each triangle is a byte: the high nibble names an edge from a FIFO of the
/// last 16 edges, the low nibble names the third vertex — from a FIFO of recent
/// vertices, as the next unused index, or spelled out. A mesh whose triangles
/// share edges with their neighbours therefore costs about a byte a triangle,
/// which is the whole point of the codec.
fn decode_index_buffer(
    target: &mut [u8],
    count: usize,
    stride: usize,
    source: &[u8],
) -> Result<(), MeshoptError> {
    if source.first() != Some(&0xe1) {
        return Err(MeshoptError::BadHeader);
    }
    if !count.is_multiple_of(3) || (stride != 2 && stride != 4) {
        return Err(MeshoptError::BadParameters);
    }
    let triangles = count / 3;
    // Codes are a byte each, straight after the header; the variable-length
    // data follows them, and the last 16 bytes are a shared table of common
    // second/third-vertex pairs.
    let mut data = Bytes {
        data: source,
        at: 1 + triangles,
    };
    // One code byte per triangle, straight after the header.
    let codes = source
        .get(1..1 + triangles)
        .ok_or(MeshoptError::Truncated)?;
    let codeaux_at = source
        .len()
        .checked_sub(16)
        .ok_or(MeshoptError::Truncated)?;

    let mut next: u32 = 0;
    let mut last: u32 = 0;
    // The last 16 edges and vertices, as rings: entry `k` is the k-th newest
    // (a FIFO that shifted every entry on each push cost most of the decode).
    let mut edges = Ring::<[u32; 2]>::default();
    let mut vertices = Ring::<u32>::default();
    let mut out = 0usize;

    for &code in codes {
        let (hi, lo) = (code >> 4, code & 0x0f);

        let (a, b, c) = if hi < 0x0f {
            let [a, b] = edges.get(hi as usize);
            let c = match lo {
                0x00 => {
                    let c = next;
                    next += 1;
                    vertices.push(c);
                    c
                }
                v if v < 0x0d => vertices.get(v as usize),
                0x0d => {
                    last = last.wrapping_sub(1);
                    vertices.push(last);
                    last
                }
                0x0e => {
                    last = last.wrapping_add(1);
                    vertices.push(last);
                    last
                }
                _ => {
                    last = last.wrapping_add(dezig(data.leb128()?));
                    vertices.push(last);
                    last
                }
            };
            // The newest edge first: (c, a), then (b, c).
            edges.push([c, b]);
            edges.push([a, c]);
            (a, b, c)
        } else if lo < 0x0e {
            // A fresh triangle whose shape comes from the shared table.
            let e = *source
                .get(codeaux_at + lo as usize)
                .ok_or(MeshoptError::Truncated)?;
            let (z, w) = (e >> 4, e & 0x0f);
            let a = next;
            next += 1;
            let b = if z == 0 {
                let v = next;
                next += 1;
                v
            } else {
                vertices.get((z - 1) as usize)
            };
            let c = if w == 0 {
                let v = next;
                next += 1;
                v
            } else {
                vertices.get((w - 1) as usize)
            };
            vertices.push(a);
            if z == 0 {
                vertices.push(b);
            }
            if w == 0 {
                vertices.push(c);
            }
            edges.push([b, a]);
            edges.push([c, b]);
            edges.push([a, c]);
            (a, b, c)
        } else {
            // Fully spelled out, with the shape byte in the data stream.
            let e = data.byte()?;
            if e == 0 {
                next = 0;
            }
            let (z, w) = (e >> 4, e & 0x0f);
            let a = if lo == 0x0e {
                let v = next;
                next += 1;
                v
            } else {
                last = last.wrapping_add(dezig(data.leb128()?));
                last
            };
            let b = match z {
                0 => {
                    let v = next;
                    next += 1;
                    v
                }
                0x0f => {
                    last = last.wrapping_add(dezig(data.leb128()?));
                    last
                }
                _ => vertices.get((z - 1) as usize),
            };
            let c = match w {
                0 => {
                    let v = next;
                    next += 1;
                    v
                }
                0x0f => {
                    last = last.wrapping_add(dezig(data.leb128()?));
                    last
                }
                _ => vertices.get((w - 1) as usize),
            };
            vertices.push(a);
            if z == 0 || z == 0x0f {
                vertices.push(b);
            }
            if w == 0 || w == 0x0f {
                vertices.push(c);
            }
            edges.push([b, a]);
            edges.push([c, b]);
            edges.push([a, c]);
            (a, b, c)
        };

        // a triangle at a time; 32-bit indices byte by byte into one
        // 12-byte window (a short slice copy, as `write_index` makes, and an
        // iterator over the three are calls in the size-tuned wasm build)
        if stride == 4 {
            if let Some(s) = target.get_mut(out * 4..out * 4 + 12) {
                put_u32(s, 0, a);
                put_u32(s, 4, b);
                put_u32(s, 8, c);
            }
        } else {
            write_index(target, out, stride, a);
            write_index(target, out + 1, stride, b);
            write_index(target, out + 2, stride, c);
        }
        out += 3;
    }
    Ok(())
}

/// `v` as 4 little-endian bytes at `s[at..at + 4]`, byte by byte.
#[inline(always)]
fn put_u32(s: &mut [u8], at: usize, v: u32) {
    let x = v.to_le_bytes();
    s[at] = x[0];
    s[at + 1] = x[1];
    s[at + 2] = x[2];
    s[at + 3] = x[3];
}

/// 16 entries in a ring: `push` overwrites the oldest, `get(k)` is the
/// k-th newest (0 the newest), as meshoptimizer's decoder keeps its FIFOs.
#[derive(Default)]
struct Ring<T: Copy + Default> {
    items: [T; 16],
    at: usize,
}

impl<T: Copy + Default> Ring<T> {
    #[inline(always)]
    fn push(&mut self, v: T) {
        self.items[self.at] = v;
        self.at = (self.at + 1) & 15;
    }
    #[inline(always)]
    fn get(&self, k: usize) -> T {
        self.items[(self.at + 15 - (k & 15)) & 15]
    }
}

/// A plain index sequence — two interleaved running values, LEB128 deltas.
fn decode_index_sequence(
    target: &mut [u8],
    count: usize,
    stride: usize,
    source: &[u8],
) -> Result<(), MeshoptError> {
    if source.first() != Some(&0xd1) {
        return Err(MeshoptError::BadHeader);
    }
    if stride != 2 && stride != 4 {
        return Err(MeshoptError::BadParameters);
    }
    let mut data = Bytes {
        data: source,
        at: 1,
    };
    let mut last = [0u32; 2];
    for i in 0..count {
        let v = data.leb128()?;
        let which = (v & 1) as usize;
        last[which] = last[which].wrapping_add(dezig(v >> 1));
        write_index(target, i, stride, last[which]);
    }
    Ok(())
}

fn write_index(target: &mut [u8], slot: usize, stride: usize, value: u32) {
    let at = slot * stride;
    if stride == 2 {
        if let Some(s) = target.get_mut(at..at + 2) {
            s.copy_from_slice(&(value as u16).to_le_bytes());
        }
    } else if let Some(s) = target.get_mut(at..at + 4) {
        s.copy_from_slice(&value.to_le_bytes());
    }
}

// ---- Filters ----

fn apply_filter(
    target: &mut [u8],
    count: usize,
    stride: usize,
    filter: Filter,
) -> Result<(), MeshoptError> {
    match filter {
        Filter::None => Ok(()),
        Filter::Octahedral => octahedral(target, count, stride),
        Filter::Quaternion => quaternion(target, count, stride),
        Filter::Exponential => exponential(target, count, stride),
        Filter::Color => colour(target, count, stride),
    }
}

/// Two stored components and a scale become a unit vector.
///
/// The third component is recovered from the other two, which is what makes an
/// octahedral normal two numbers instead of three.
fn octahedral(target: &mut [u8], count: usize, stride: usize) -> Result<(), MeshoptError> {
    let wide = match stride {
        4 => false,
        8 => true,
        _ => return Err(MeshoptError::BadParameters),
    };
    let max = if wide { 32767.0f32 } else { 127.0f32 };
    for i in 0..count {
        let at = i * stride;
        let get = |k: usize| -> f32 {
            if wide {
                i16::from_le_bytes([target[at + k * 2], target[at + k * 2 + 1]]) as f32
            } else {
                target[at + k] as i8 as f32
            }
        };
        let one = get(2);
        if one == 0.0 {
            continue;
        }
        let mut x = get(0) / one;
        let mut y = get(1) / one;
        let z = 1.0 - x.abs() - y.abs();
        let t = (-z).max(0.0);
        x -= if x >= 0.0 { t } else { -t };
        y -= if y >= 0.0 { t } else { -t };
        let h = max / (x * x + y * y + z * z).sqrt();
        for (k, v) in [x, y, z].iter().enumerate() {
            let scaled = (v * h).round();
            if wide {
                let b = (scaled as i16).to_le_bytes();
                target[at + k * 2] = b[0];
                target[at + k * 2 + 1] = b[1];
            } else {
                target[at + k] = (scaled as i8) as u8;
            }
        }
    }
    Ok(())
}

/// Three components and two bits saying which one was dropped.
///
/// A unit quaternion's largest component is recoverable from the other three,
/// and its sign can be chosen, so only three need storing — but *which* three
/// varies per quaternion, and those two bits are what say so.
fn quaternion(target: &mut [u8], count: usize, stride: usize) -> Result<(), MeshoptError> {
    if stride != 8 {
        return Err(MeshoptError::BadParameters);
    }
    for i in 0..count {
        let at = i * 8;
        let get = |k: usize| i16::from_le_bytes([target[at + k * 2], target[at + k * 2 + 1]]);
        let input_w = get(3);
        let largest = (input_w & 3) as usize;
        let s = std::f32::consts::FRAC_1_SQRT_2 / (input_w | 3) as f32;
        let x = get(0) as f32 * s;
        let y = get(1) as f32 * s;
        let z = get(2) as f32 * s;
        let w = (1.0 - x * x - y * y - z * z).max(0.0).sqrt();
        for (offset, value) in [(1, x), (2, y), (3, z), (0, w)] {
            let k = (largest + offset) % 4;
            let b = ((value * 32767.0).round() as i16).to_le_bytes();
            target[at + k * 2] = b[0];
            target[at + k * 2 + 1] = b[1];
        }
    }
    Ok(())
}

/// A shared exponent and a 24-bit mantissa become a float.
fn exponential(target: &mut [u8], count: usize, stride: usize) -> Result<(), MeshoptError> {
    if !stride.is_multiple_of(4) {
        return Err(MeshoptError::BadParameters);
    }
    for i in 0..(stride * count) / 4 {
        let at = i * 4;
        let Some(word) = target.get(at..at + 4) else {
            break;
        };
        let v = i32::from_le_bytes([word[0], word[1], word[2], word[3]]);
        let exponent = v >> 24;
        // Sign-extend the low 24 bits.
        let mantissa = (v << 8) >> 8;
        let value = (exponent as f32).exp2() * mantissa as f32;
        target[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    Ok(())
}

/// YCoCg with a scale hidden in the alpha channel's high bit.
fn colour(target: &mut [u8], count: usize, stride: usize) -> Result<(), MeshoptError> {
    let wide = match stride {
        4 => false,
        8 => true,
        _ => return Err(MeshoptError::BadParameters),
    };
    let max = if wide { 65535.0f32 } else { 255.0f32 };
    for i in 0..count {
        let at = i * stride;
        let unsigned = |k: usize| -> i32 {
            if wide {
                u16::from_le_bytes([target[at + k * 2], target[at + k * 2 + 1]]) as i32
            } else {
                target[at + k] as i32
            }
        };
        let signed = |k: usize| -> i32 {
            if wide {
                i16::from_le_bytes([target[at + k * 2], target[at + k * 2 + 1]]) as i32
            } else {
                target[at + k] as i8 as i32
            }
        };
        let y = unsigned(0);
        let co = signed(1);
        let cg = signed(2);
        let alpha_in = unsigned(3);
        // The scale is the highest bit set in alpha.
        let scale = if alpha_in == 0 {
            1
        } else {
            (1i32 << (32 - (alpha_in as u32).leading_zeros())) - 1
        };
        let r = y + co - cg;
        let g = y + cg;
        let b = y - co - cg;
        let mut a = alpha_in & (scale >> 1);
        a = (a << 1) | (a & 1);
        let s = max / scale as f32;
        for (k, v) in [r, g, b, a].iter().enumerate() {
            let scaled = (*v as f32 * s).round();
            if wide {
                let bytes = (scaled.clamp(0.0, 65535.0) as u16).to_le_bytes();
                target[at + k * 2] = bytes[0];
                target[at + k * 2 + 1] = bytes[1];
            } else {
                target[at + k] = scaled.clamp(0.0, 255.0) as u8;
            }
        }
    }
    Ok(())
}

// ---- Encoders ----
//
// The other direction, for the glTF writer: meshoptimizer's version-0 vertex
// codec and version-1 triangle codec, written to what the decoders above (and
// meshoptimizer's own) read. Both are lossless; the loss, where there is any,
// is in [`encode_filter_exp`], which the caller asks for by name.

fn zig8(v: u8) -> u8 {
    (v << 1) ^ ((v as i8 >> 7) as u8)
}

/// What a group of 16 deltas costs at `bits` a delta, `None` if it cannot.
fn group_cost(group: &[u8; 16], bits: u32) -> Option<usize> {
    match bits {
        0 => group.iter().all(|&d| d == 0).then_some(0),
        8 => Some(16),
        _ => {
            let sentinel = (1u8 << bits) - 1;
            Some(2 * bits as usize + group.iter().filter(|&&d| d >= sentinel).count())
        }
    }
}

fn put_group(out: &mut Vec<u8>, group: &[u8; 16], bits: u32) {
    match bits {
        0 => {}
        8 => out.extend_from_slice(group),
        _ => {
            let sentinel = (1u8 << bits) - 1;
            let per_byte = 8 / bits as usize;
            for chunk in group.chunks(per_byte) {
                let mut byte = 0u8;
                for &d in chunk {
                    byte = (byte << bits) | d.min(sentinel);
                }
                out.push(byte);
            }
            out.extend(group.iter().copied().filter(|&d| d >= sentinel));
        }
    }
}

/// `count` interleaved vertices of `stride` bytes (a multiple of 4, at most
/// 256) as an `ATTRIBUTES` stream. Vertices that follow their neighbours
/// closely — sorted by first use, quantized — come out a fraction of their
/// size; noise comes out about the same.
pub fn encode_vertex_buffer(
    data: &[u8],
    count: usize,
    stride: usize,
) -> Result<Vec<u8>, MeshoptError> {
    if stride == 0 || stride > 256 || !stride.is_multiple_of(4) || data.len() < count * stride {
        return Err(MeshoptError::BadParameters);
    }
    let mut out = vec![0xa0];
    let max_block = ((0x2000 / stride) & !0x0f).clamp(1, 0x100);
    let first = if count > 0 {
        data[..stride].to_vec()
    } else {
        vec![0; stride]
    };
    let mut last = first.clone();
    let mut base = 0;
    while base < count {
        let block = (count - base).min(max_block);
        let groups = block.div_ceil(16);
        let mut plane = vec![0u8; groups * 16];
        for byte in 0..stride {
            plane.fill(0);
            let mut prev = last[byte];
            for (v, slot) in plane[..block].iter_mut().enumerate() {
                let now = data[(base + v) * stride + byte];
                *slot = zig8(now.wrapping_sub(prev));
                prev = now;
            }
            let header_at = out.len();
            out.resize(header_at + groups.div_ceil(4), 0);
            for (g, group) in plane.as_chunks::<16>().0.iter().enumerate() {
                let (selector, bits) = [0u32, 2, 4, 8]
                    .iter()
                    .enumerate()
                    .filter_map(|(s, &b)| group_cost(group, b).map(|c| (c, s, b)))
                    .min()
                    .map(|(_, s, b)| (s, b))
                    .unwrap_or((3, 8));
                out[header_at + g / 4] |= (selector as u8) << ((g % 4) * 2);
                put_group(&mut out, group, bits);
            }
        }
        last.copy_from_slice(&data[(base + block - 1) * stride..(base + block) * stride]);
        base += block;
    }
    // meshoptimizer's decoder wants at least 32 bytes after the last block,
    // so a short tail is padded in front.
    out.resize(out.len() + 32usize.saturating_sub(stride), 0);
    out.extend_from_slice(&first);
    Ok(out)
}

/// Where edge `(a, b)`, `(b, c)` or `(c, a)` of a triangle sits in the edge
/// FIFO (0 newest), and which of the three it was.
fn find_edge(edges: &[[u32; 2]; 16], at: usize, t: [u32; 3]) -> Option<(usize, usize)> {
    (0..16).find_map(|i| {
        let e = edges[(at + 15 - i) & 15];
        (0..3)
            .find(|&r| e == [t[r], t[(r + 1) % 3]])
            .map(|r| (i, r))
    })
}

fn find_vertex(vertices: &[u32; 16], at: usize, v: u32) -> Option<usize> {
    (0..16).find(|&i| vertices[(at + 15 - i) & 15] == v)
}

fn leb128(out: &mut Vec<u8>, mut v: u32) {
    while v >= 0x80 {
        out.push((v as u8 & 0x7f) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn delta(out: &mut Vec<u8>, v: u32, last: &mut u32) {
    let d = v.wrapping_sub(*last);
    leb128(out, (d << 1) ^ ((d as i32 >> 31) as u32));
    *last = v;
}

/// Shapes of a new triangle's second and third vertex common enough to cost no
/// extra byte (meshoptimizer's table, trained on real meshes).
const CODE_AUX: [u8; 16] = [
    0x00, 0x76, 0x87, 0x56, 0x67, 0x78, 0xa9, 0x86, 0x65, 0x89, 0x68, 0x98, 0x01, 0x69, 0, 0,
];

/// A triangle list as a `TRIANGLES` stream. Triangles may come back rotated
/// (`b, c, a` for `a, b, c`), which keeps their winding.
pub fn encode_index_buffer(indices: &[u32]) -> Result<Vec<u8>, MeshoptError> {
    if !indices.len().is_multiple_of(3) {
        return Err(MeshoptError::BadParameters);
    }
    let triangles = indices.len() / 3;
    let mut codes = Vec::with_capacity(triangles);
    let mut data = Vec::new();
    let mut edges = [[u32::MAX; 2]; 16];
    let mut vertices = [u32::MAX; 16];
    let (mut edge_at, mut vertex_at) = (0usize, 0usize);
    let (mut next, mut last) = (0u32, 0u32);
    let push_edge = |edges: &mut [[u32; 2]; 16], at: &mut usize, a: u32, b: u32| {
        edges[*at] = [a, b];
        *at = (*at + 1) & 15;
    };
    let push_vertex = |vertices: &mut [u32; 16], at: &mut usize, v: u32| {
        vertices[*at] = v;
        *at = (*at + 1) & 15;
    };

    for t in indices.as_chunks::<3>().0 {
        match find_edge(&edges, edge_at, *t) {
            Some((fe, r)) if fe < 15 => {
                let (a, b, c) = (t[r], t[(r + 1) % 3], t[(r + 2) % 3]);
                let mut fec = match find_vertex(&vertices, vertex_at, c) {
                    Some(fc) if (1..13).contains(&fc) => fc as u8,
                    _ if c == next => {
                        next += 1;
                        0
                    }
                    _ => 15,
                };
                if fec == 15 && c.wrapping_add(1) == last {
                    fec = 13;
                    last = c;
                } else if fec == 15 && c == last.wrapping_add(1) {
                    fec = 14;
                    last = c;
                }
                codes.push(((fe as u8) << 4) | fec);
                if fec == 15 {
                    delta(&mut data, c, &mut last);
                }
                if fec == 0 || fec >= 13 {
                    push_vertex(&mut vertices, &mut vertex_at, c);
                }
                push_edge(&mut edges, &mut edge_at, c, b);
                push_edge(&mut edges, &mut edge_at, a, c);
            }
            _ => {
                // Rotate so the next fresh vertex, if any, comes first.
                let r = if t[1] == next {
                    1
                } else if t[2] == next {
                    2
                } else {
                    0
                };
                let (a, b, c) = (t[r], t[(r + 1) % 3], t[(r + 2) % 3]);
                let fb = find_vertex(&vertices, vertex_at, b);
                let fc = find_vertex(&vertices, vertex_at, c);
                let fea = if a == next {
                    next += 1;
                    0
                } else {
                    15
                };
                let mut fresh = |v: u32, fifo: Option<usize>| match fifo {
                    Some(f) if f < 14 => f as u8 + 1,
                    _ if v == next => {
                        next += 1;
                        0
                    }
                    _ => 15,
                };
                let feb = fresh(b, fb);
                let fec = fresh(c, fc);
                let aux = (feb << 4) | fec;
                match CODE_AUX[..14].iter().position(|&x| x == aux) {
                    Some(i) if fea == 0 => codes.push(0xf0 | i as u8),
                    _ => {
                        codes.push(0xf0 | 14 | (fea & 1));
                        data.push(aux);
                    }
                }
                for (v, fe) in [(a, fea), (b, feb), (c, fec)] {
                    if fe == 15 {
                        delta(&mut data, v, &mut last);
                    }
                }
                for (v, fe) in [(a, fea), (b, feb), (c, fec)] {
                    if fe == 0 || fe == 15 {
                        push_vertex(&mut vertices, &mut vertex_at, v);
                    }
                }
                push_edge(&mut edges, &mut edge_at, b, a);
                push_edge(&mut edges, &mut edge_at, c, b);
                push_edge(&mut edges, &mut edge_at, a, c);
            }
        }
    }
    let mut out = Vec::with_capacity(1 + codes.len() + data.len() + 16);
    out.push(0xe1);
    out.extend_from_slice(&codes);
    out.extend_from_slice(&data);
    out.extend_from_slice(&CODE_AUX);
    Ok(out)
}

/// Floats as the `EXPONENTIAL` filter stores them: a signed mantissa of
/// `bits` (at most 24) under an exponent shared by each component across
/// every vector, so a mesh lands on one grid per axis and its deltas are
/// small integers. Returns the words to encode and the values they decode
/// to, which is what bounds must be computed from.
pub fn encode_filter_exp(data: &[f32], components: usize, bits: u32) -> (Vec<u8>, Vec<f32>) {
    let bits = bits.clamp(2, 24);
    let mut exponents = vec![0i32; components];
    for (k, e) in exponents.iter_mut().enumerate() {
        let max = data
            .iter()
            .skip(k)
            .step_by(components.max(1))
            .fold(0f32, |m, v| m.max(v.abs()));
        if max > 0.0 && max.is_finite() {
            // `max < 2^top`, so a mantissa of `bits - 1` magnitude bits fits.
            let top = max.log2().floor() as i32 + 1;
            *e = (top - (bits as i32 - 1)).clamp(-100, 100);
        }
    }
    let limit = (1i32 << 23) - 1;
    let mut words = Vec::with_capacity(data.len() * 4);
    let mut decoded = Vec::with_capacity(data.len());
    for (i, v) in data.iter().enumerate() {
        let e = exponents[i % components.max(1)];
        let m = ((v * (-e as f32).exp2()).round() as i32).clamp(-limit, limit);
        words.extend_from_slice(&(((e << 24) as u32) | (m as u32 & 0x00ff_ffff)).to_le_bytes());
        decoded.push((e as f32).exp2() * m as f32);
    }
    (words, decoded)
}

/// A triangle list reordered for a GPU's post-transform vertex cache
/// (Tipsify, Sander, Nehab and Barczak 2007): fans around each vertex in turn,
/// moving next to whichever recent vertex is still in a `cache`-entry FIFO.
/// Triangles keep their winding; only their order changes. Indices at or past
/// `vertex_count` leave the list as it was.
pub fn optimize_vertex_cache(indices: &[u32], vertex_count: usize, cache: usize) -> Vec<u32> {
    let triangles = indices.len() / 3;
    if indices.iter().any(|&v| v as usize >= vertex_count) || triangles == 0 {
        return indices.to_vec();
    }
    // Triangles around each vertex, as one list with offsets.
    let mut live = vec![0u32; vertex_count];
    for &v in &indices[..triangles * 3] {
        live[v as usize] += 1;
    }
    let mut start = vec![0usize; vertex_count + 1];
    for v in 0..vertex_count {
        start[v + 1] = start[v] + live[v] as usize;
    }
    let mut fill = start.clone();
    let mut around = vec![0u32; triangles * 3];
    for (t, tri) in indices.as_chunks::<3>().0.iter().enumerate() {
        for &v in tri {
            around[fill[v as usize]] = t as u32;
            fill[v as usize] += 1;
        }
    }

    let cache = cache.max(3) as i64;
    let mut stamp = vec![i64::MIN / 2; vertex_count];
    let mut emitted = vec![false; triangles];
    let mut dead_ends: Vec<u32> = Vec::new();
    let mut out = Vec::with_capacity(triangles * 3);
    let (mut time, mut cursor) = (cache + 1, 0usize);
    let mut fan = Some(0usize);
    let mut near: Vec<u32> = Vec::new();
    while let Some(f) = fan {
        near.clear();
        for &t in &around[start[f]..start[f + 1]] {
            let t = t as usize;
            if emitted[t] {
                continue;
            }
            emitted[t] = true;
            for &v in &indices[t * 3..t * 3 + 3] {
                out.push(v);
                dead_ends.push(v);
                near.push(v);
                live[v as usize] -= 1;
                if time - stamp[v as usize] > cache {
                    stamp[v as usize] = time;
                    time += 1;
                }
            }
        }
        // The next fan: a vertex with triangles left that will still be in
        // the cache once they are emitted, the oldest such; else a dead end.
        let mut best: Option<(i64, usize)> = None;
        for &v in &near {
            let v = v as usize;
            if live[v] == 0 {
                continue;
            }
            let age = time - stamp[v];
            let priority = if age + 2 * live[v] as i64 <= cache {
                age
            } else {
                0
            };
            if best.is_none_or(|(p, _)| priority > p) {
                best = Some((priority, v));
            }
        }
        fan = best.map(|(_, v)| v).or_else(|| {
            while let Some(d) = dead_ends.pop() {
                if live[d as usize] > 0 {
                    return Some(d as usize);
                }
            }
            while cursor < vertex_count {
                if live[cursor] > 0 {
                    return Some(cursor);
                }
                cursor += 1;
            }
            None
        });
    }
    out.extend_from_slice(&indices[triangles * 3..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn indices_of(bytes: &[u8]) -> Vec<u32> {
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| u32::from_le_bytes(*b))
            .collect()
    }

    #[test]
    fn vertices_round_trip() {
        for (count, stride) in [(0, 4), (1, 12), (17, 8), (1000, 12), (700, 32), (3000, 4)] {
            let data: Vec<u8> = (0..count * stride)
                .map(|i| {
                    let (v, b) = (i / stride, i % stride);
                    // Smooth low bytes, constant high ones, some noise.
                    match b % 4 {
                        0 => (v * 3 + b) as u8,
                        1 => (v / 40) as u8,
                        2 => {
                            if v % 7 == 0 {
                                (v * 31) as u8
                            } else {
                                0
                            }
                        }
                        _ => 0x42,
                    }
                })
                .collect();
            let encoded = encode_vertex_buffer(&data, count, stride).unwrap();
            let decoded = decode(count, stride, &encoded, Mode::Attributes, Filter::None).unwrap();
            assert_eq!(decoded, data, "count {count} stride {stride}");
            if count >= 1000 {
                assert!(
                    encoded.len() * 2 < data.len(),
                    "{} of {}",
                    encoded.len(),
                    data.len()
                );
            }
        }
    }

    #[test]
    fn triangles_round_trip() {
        // A grid in strip order, then the same triangles shuffled and with
        // far-flung indices, so every code path is taken.
        let n = 40u32;
        let mut grid = Vec::new();
        for y in 0..n - 1 {
            for x in 0..n - 1 {
                let i = y * n + x;
                grid.extend_from_slice(&[i, i + 1, i + n, i + 1, i + n + 1, i + n]);
            }
        }
        let mut scrambled: Vec<u32> = grid.clone();
        let mut seed = 7u32;
        for t in (1..scrambled.len() / 3).rev() {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            let j = (seed >> 8) as usize % (t + 1);
            for k in 0..3 {
                scrambled.swap(t * 3 + k, j * 3 + k);
            }
        }
        scrambled.extend_from_slice(&[0, 1, 2, 70000, 5, 1_000_000, 3, 2, 1]);
        for list in [grid, scrambled, vec![], vec![0, 0, 0]] {
            let encoded = encode_index_buffer(&list).unwrap();
            let decoded = indices_of(
                &decode(list.len(), 4, &encoded, Mode::Triangles, Filter::None).unwrap(),
            );
            assert_eq!(decoded.len(), list.len());
            for (got, want) in decoded
                .as_chunks::<3>()
                .0
                .iter()
                .zip(list.as_chunks::<3>().0)
            {
                let rotations = [
                    *want,
                    [want[1], want[2], want[0]],
                    [want[2], want[0], want[1]],
                ];
                assert!(rotations.contains(got), "{got:?} for {want:?}");
            }
        }
    }

    #[test]
    fn a_strip_ordered_mesh_costs_about_a_byte_a_triangle() {
        let n = 100u32;
        let mut grid = Vec::new();
        for y in 0..n - 1 {
            for x in 0..n - 1 {
                let i = y * n + x;
                grid.extend_from_slice(&[i, i + 1, i + n, i + 1, i + n + 1, i + n]);
            }
        }
        let encoded = encode_index_buffer(&grid).unwrap();
        assert!(
            encoded.len() < grid.len() / 3 * 2,
            "{} bytes for {} triangles",
            encoded.len(),
            grid.len() / 3
        );
    }

    #[test]
    fn the_exponential_filter_decodes_to_what_it_reports() {
        let data = [57.9f32, -0.001, 3.25, 0.0, 12.5, -57.0, 1e-6, 0.5, 0.0];
        let (words, decoded) = encode_filter_exp(&data, 3, 18);
        let encoded = encode_vertex_buffer(&words, 3, 12).unwrap();
        let back = decode(3, 12, &encoded, Mode::Attributes, Filter::Exponential).unwrap();
        let back: Vec<f32> = back
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect();
        assert_eq!(back, decoded);
        for (v, d) in data.iter().zip(&decoded) {
            assert!((v - d).abs() <= 57.9 / (1 << 16) as f32, "{v} -> {d}");
        }
    }
    fn misses(indices: &[u32], cache: usize) -> usize {
        let mut fifo: Vec<u32> = Vec::new();
        let mut n = 0;
        for &v in indices {
            if !fifo.contains(&v) {
                n += 1;
                fifo.push(v);
                if fifo.len() > cache {
                    fifo.remove(0);
                }
            }
        }
        n
    }

    #[test]
    fn the_cache_order_is_the_same_triangles_and_misses_less() {
        let n = 60u32;
        let mut grid = Vec::new();
        for y in 0..n - 1 {
            for x in 0..n - 1 {
                let i = y * n + x;
                grid.extend_from_slice(&[i, i + 1, i + n, i + 1, i + n + 1, i + n]);
            }
        }
        // Row by row is already a poor order for a 16-entry cache on a
        // 60-wide grid; shuffled is worse.
        let mut seed = 3u32;
        for t in (1..grid.len() / 3).rev() {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            let j = (seed >> 8) as usize % (t + 1);
            for k in 0..3 {
                grid.swap(t * 3 + k, j * 3 + k);
            }
        }
        let tidy = optimize_vertex_cache(&grid, (n * n) as usize, 16);
        let key = |t: &[u32; 3]| {
            let r = (0..3).min_by_key(|&r| t[r]).unwrap();
            [t[r], t[(r + 1) % 3], t[(r + 2) % 3]]
        };
        let mut a: Vec<_> = grid.as_chunks::<3>().0.iter().map(key).collect();
        let mut b: Vec<_> = tidy.as_chunks::<3>().0.iter().map(key).collect();
        a.sort();
        b.sort();
        assert_eq!(a, b, "the same triangles, the same winding");
        let (before, after) = (misses(&grid, 16), misses(&tidy, 16));
        let triangles = (grid.len() / 3) as f32;
        assert!(
            after as f32 / triangles < 0.8,
            "ACMR {} -> {}",
            before as f32 / triangles,
            after as f32 / triangles
        );
        // Out of range: left alone.
        assert_eq!(optimize_vertex_cache(&[0, 1, 9], 3, 16), vec![0, 1, 9]);
    }

    /// A version-1 stream (which the encoder here never writes) with a
    /// 16-bit channel and a rotated-XOR channel, its delta planes stored
    /// verbatim: decodes as the channels' rules applied vertex by vertex.
    #[test]
    fn version_1_channels_decode_vertex_by_vertex() {
        let (count, stride) = (20usize, 8usize);
        let channels = [0x01u8, 0x52]; // 16-bit deltas; XOR rotated right 5
        let base: Vec<u8> = (0..stride as u8)
            .map(|i| i.wrapping_mul(37).wrapping_add(11))
            .collect();
        // planes of deltas, one per byte of the vertex
        let planes: Vec<Vec<u8>> = (0..stride)
            .map(|b| {
                (0..count)
                    .map(|e| ((e * 29 + b * 53 + e * e * 7) % 256) as u8)
                    .collect()
            })
            .collect();
        let mut source = vec![0xa1];
        source.extend([0xff; 2]); // every plane stored verbatim (control 3)
        planes.iter().for_each(|p| source.extend(p));
        source.extend(&base);
        source.extend(channels);
        let mut want = vec![0u8; count * stride];
        let mut last = base.clone();
        for e in 0..count {
            for byte in [0, 2] {
                let d = dezig(planes[byte][e] as u32 | ((planes[byte + 1][e] as u32) << 8)) as u16;
                let v = (last[byte] as u16 | ((last[byte + 1] as u16) << 8)).wrapping_add(d);
                last[byte..byte + 2].copy_from_slice(&v.to_le_bytes());
            }
            let d = (0..4).fold(0u32, |a, i| a | (planes[4 + i][e] as u32) << (8 * i));
            let was = u32::from_le_bytes([last[4], last[5], last[6], last[7]]);
            last[4..8].copy_from_slice(&(was ^ d.rotate_right(5)).to_le_bytes());
            want[e * stride..(e + 1) * stride].copy_from_slice(&last);
        }
        assert_eq!(
            decode(count, stride, &source, Mode::Attributes, Filter::None).unwrap(),
            want
        );
    }
}
