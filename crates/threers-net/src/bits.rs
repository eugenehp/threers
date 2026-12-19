//! A bit-level writer and reader: the wire format everything else is built on.
//!
//! Bits are laid down least significant first, so bit `i` of the stream is
//! bit `i % 8` of byte `i / 8`, and a value written with `n` bits is its
//! low `n` bits in that order. A stream is padded with zero bits to a whole
//! byte when it is finished.
//!
//! The writer cannot fail. The reader fails on every read that would run past
//! the end, and nothing it does allocates more than the data it was given: a
//! length prefix is checked against the bits that remain before a byte is
//! reserved for it.

use crate::error::BitError;
use crate::quant::{self, SmallestThree};
use threers_math::{Quaternion, Vector3};

/// Writes values into a growing byte buffer, a bit at a time.
#[derive(Debug, Clone, Default)]
pub struct BitWriter {
    bytes: Vec<u8>,
    /// Bits not yet a whole byte, in the low end.
    scratch: u64,
    scratch_bits: u32,
}

impl BitWriter {
    pub fn new() -> Self {
        Self::default()
    }

    /// With room for `bytes` before the buffer has to grow.
    pub fn with_capacity(bytes: usize) -> Self {
        Self {
            bytes: Vec::with_capacity(bytes),
            scratch: 0,
            scratch_bits: 0,
        }
    }

    /// Bits written so far.
    pub fn bit_len(&self) -> usize {
        self.bytes.len() * 8 + self.scratch_bits as usize
    }

    /// Bytes the stream would be if finished now.
    pub fn byte_len(&self) -> usize {
        self.bit_len().div_ceil(8)
    }

    /// At most 32 bits; the scratch holds under 8 before and after.
    fn put(&mut self, value: u64, bits: u32) {
        if bits == 0 {
            return;
        }
        let mask = (1u64 << bits) - 1;
        self.scratch |= (value & mask) << self.scratch_bits;
        self.scratch_bits += bits;
        while self.scratch_bits >= 8 {
            self.bytes.push(self.scratch as u8);
            self.scratch >>= 8;
            self.scratch_bits -= 8;
        }
    }

    /// The low `bits` bits of `value`. Widths over 64 are written as 64.
    pub fn write_bits(&mut self, value: u64, bits: u32) {
        let bits = bits.min(64);
        if bits > 32 {
            self.put(value & 0xFFFF_FFFF, 32);
            self.put(value >> 32, bits - 32);
        } else {
            self.put(value, bits);
        }
    }

    pub fn write_bool(&mut self, value: bool) {
        self.put(value as u64, 1);
    }

    pub fn write_u8(&mut self, value: u8) {
        self.put(value as u64, 8);
    }

    pub fn write_u16(&mut self, value: u16) {
        self.put(value as u64, 16);
    }

    pub fn write_u32(&mut self, value: u32) {
        self.put(value as u64, 32);
    }

    pub fn write_u64(&mut self, value: u64) {
        self.write_bits(value, 64);
    }

    /// An unsigned integer in as many 8-bit groups as it needs: seven bits of
    /// value and one bit saying another group follows, low groups first
    /// (LEB128). Values under 128 take one byte, under 16384 two, and a full
    /// 64 bits takes ten.
    pub fn write_varint(&mut self, mut value: u64) {
        loop {
            let group = value & 0x7F;
            value >>= 7;
            if value == 0 {
                self.put(group, 8);
                return;
            }
            self.put(group | 0x80, 8);
        }
    }

    /// A signed integer as a varint of its zigzag form (0, -1, 1, -2, ... map
    /// to 0, 1, 2, 3, ...), so small magnitudes of either sign stay short.
    pub fn write_signed_varint(&mut self, value: i64) {
        self.write_varint(((value << 1) ^ (value >> 63)) as u64);
    }

    /// An integer known to lie in `[min, max]`, in exactly the bits that range
    /// needs: none at all when the two are equal. Values outside are clamped;
    /// reversed bounds are swapped.
    pub fn write_ranged(&mut self, value: i64, min: i64, max: i64) {
        let (min, max) = if min <= max { (min, max) } else { (max, min) };
        let span = max.wrapping_sub(min) as u64;
        let offset = value.clamp(min, max).wrapping_sub(min) as u64;
        self.write_bits(offset, 64 - span.leading_zeros());
    }

    /// All 32 bits of a float, exactly.
    pub fn write_f32(&mut self, value: f32) {
        self.put(value.to_bits() as u64, 32);
    }

    /// A float on a grid of `2^bits` values across `[min, max]`; see
    /// [`quantize`](crate::quant::quantize) for the error this costs.
    pub fn write_quantized(&mut self, value: f32, min: f32, max: f32, bits: u32) {
        let bits = bits.min(32);
        self.put(quant::quantize(value, min, max, bits) as u64, bits);
    }

    /// All three components exactly: 96 bits.
    pub fn write_vector3(&mut self, v: Vector3) {
        self.write_f32(v.x);
        self.write_f32(v.y);
        self.write_f32(v.z);
    }

    /// Each component quantised to `bits` over the same `[min, max]`.
    pub fn write_vector3_quantized(&mut self, v: Vector3, min: f32, max: f32, bits: u32) {
        self.write_quantized(v.x, min, max, bits);
        self.write_quantized(v.y, min, max, bits);
        self.write_quantized(v.z, min, max, bits);
    }

    /// A rotation as its three smallest components at `bits` each, after two
    /// bits naming the one left out: 32 bits in all at `bits = 10`, against
    /// 128 for the four floats. See [`pack_quaternion`](crate::quant::pack_quaternion).
    pub fn write_quaternion(&mut self, q: Quaternion, bits: u32) {
        let bits = bits.min(32);
        let packed = quant::pack_quaternion(q, bits);
        self.put(packed.largest as u64, 2);
        for code in packed.codes {
            self.put(code as u64, bits);
        }
    }

    /// Zero bits up to the next whole byte.
    pub fn align(&mut self) {
        if self.scratch_bits > 0 {
            self.put(0, 8 - self.scratch_bits);
        }
    }

    /// Bytes as they are, wherever the stream happens to be.
    pub fn write_bytes(&mut self, data: &[u8]) {
        if self.scratch_bits == 0 {
            self.bytes.extend_from_slice(data);
        } else {
            for &b in data {
                self.put(b as u64, 8);
            }
        }
    }

    /// The first `bits` bits of `data`, in stream order. Bits past the end of
    /// `data` are written as zero.
    pub fn write_bit_slice(&mut self, data: &[u8], bits: usize) {
        let whole = (bits / 8).min(data.len());
        self.write_bytes(&data[..whole]);
        let mut done = whole * 8;
        while done < bits {
            let take = (bits - done).min(8) as u32;
            let byte = data.get(done / 8).copied().unwrap_or(0);
            self.put(byte as u64, take);
            done += take as usize;
        }
    }

    /// The stream, padded with zero bits to a whole byte.
    pub fn finish(mut self) -> Vec<u8> {
        self.align();
        self.bytes
    }
}

/// Reads what a [`BitWriter`] wrote. Every read is checked.
#[derive(Debug, Clone)]
pub struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
    /// Bits that may be read: at most `data.len() * 8`.
    len: usize,
}

impl<'a> BitReader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            pos: 0,
            len: data.len().saturating_mul(8),
        }
    }

    /// A reader over only the first `bits` bits of `data`, or all of it if it
    /// is shorter.
    pub fn with_bit_len(data: &'a [u8], bits: usize) -> Self {
        Self {
            data,
            pos: 0,
            len: bits.min(data.len().saturating_mul(8)),
        }
    }

    /// Bits read so far.
    pub fn bit_pos(&self) -> usize {
        self.pos
    }

    /// Bits left to read.
    pub fn remaining_bits(&self) -> usize {
        self.len - self.pos
    }

    /// `bits` bits as the low bits of the result.
    pub fn read_bits(&mut self, bits: u32) -> Result<u64, BitError> {
        if bits > 64 {
            return Err(BitError::WidthTooLarge);
        }
        if self.remaining_bits() < bits as usize {
            return Err(BitError::UnexpectedEnd);
        }
        let mut out = 0u64;
        let mut got = 0u32;
        while got < bits {
            let offset = (self.pos & 7) as u32;
            let take = (8 - offset).min(bits - got);
            // In bounds: the check above keeps `pos` under `len`.
            let byte = self.data.get(self.pos >> 3).copied().unwrap_or(0) as u64;
            let chunk = (byte >> offset) & ((1u64 << take) - 1);
            out |= chunk << got;
            got += take;
            self.pos += take as usize;
        }
        Ok(out)
    }

    pub fn read_bool(&mut self) -> Result<bool, BitError> {
        Ok(self.read_bits(1)? != 0)
    }

    pub fn read_u8(&mut self) -> Result<u8, BitError> {
        Ok(self.read_bits(8)? as u8)
    }

    pub fn read_u16(&mut self) -> Result<u16, BitError> {
        Ok(self.read_bits(16)? as u16)
    }

    pub fn read_u32(&mut self) -> Result<u32, BitError> {
        Ok(self.read_bits(32)? as u32)
    }

    pub fn read_u64(&mut self) -> Result<u64, BitError> {
        self.read_bits(64)
    }

    /// A varint. Ten groups hold 70 bits, so the tenth may only carry the one
    /// bit that is left; anything more, or an eleventh group, is an error
    /// rather than a silently truncated value.
    pub fn read_varint(&mut self) -> Result<u64, BitError> {
        let mut value = 0u64;
        for group in 0..10u32 {
            let byte = self.read_bits(8)?;
            let payload = byte & 0x7F;
            if group == 9 && payload > 1 {
                return Err(BitError::VarintOverflow);
            }
            value |= payload << (7 * group);
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err(BitError::VarintOverflow)
    }

    /// A varint that must fit 32 bits.
    pub fn read_varint_u32(&mut self) -> Result<u32, BitError> {
        u32::try_from(self.read_varint()?).map_err(|_| BitError::VarintOverflow)
    }

    pub fn read_signed_varint(&mut self) -> Result<i64, BitError> {
        let z = self.read_varint()?;
        Ok((z >> 1) as i64 ^ -((z & 1) as i64))
    }

    /// A varint used as a count or length, refused if it is over `max`. Pass
    /// the most the caller is prepared to allocate for.
    pub fn read_len(&mut self, max: usize) -> Result<usize, BitError> {
        let len = self.read_varint()?;
        if len > max as u64 {
            return Err(BitError::LengthLimit {
                len,
                max: max as u64,
            });
        }
        Ok(len as usize)
    }

    /// The counterpart of [`BitWriter::write_ranged`]. A code outside the
    /// range, which the padding of a non-power-of-two range allows, is an
    /// error.
    pub fn read_ranged(&mut self, min: i64, max: i64) -> Result<i64, BitError> {
        let (min, max) = if min <= max { (min, max) } else { (max, min) };
        let span = max.wrapping_sub(min) as u64;
        let offset = self.read_bits(64 - span.leading_zeros())?;
        if offset > span {
            return Err(BitError::InvalidValue("integer outside its range"));
        }
        Ok(min.wrapping_add(offset as i64))
    }

    pub fn read_f32(&mut self) -> Result<f32, BitError> {
        Ok(f32::from_bits(self.read_u32()?))
    }

    pub fn read_quantized(&mut self, min: f32, max: f32, bits: u32) -> Result<f32, BitError> {
        let bits = bits.min(32);
        let code = self.read_bits(bits)? as u32;
        Ok(quant::dequantize(code, min, max, bits))
    }

    pub fn read_vector3(&mut self) -> Result<Vector3, BitError> {
        Ok(Vector3::new(
            self.read_f32()?,
            self.read_f32()?,
            self.read_f32()?,
        ))
    }

    pub fn read_vector3_quantized(
        &mut self,
        min: f32,
        max: f32,
        bits: u32,
    ) -> Result<Vector3, BitError> {
        Ok(Vector3::new(
            self.read_quantized(min, max, bits)?,
            self.read_quantized(min, max, bits)?,
            self.read_quantized(min, max, bits)?,
        ))
    }

    /// A unit quaternion, whatever the bits were.
    pub fn read_quaternion(&mut self, bits: u32) -> Result<Quaternion, BitError> {
        let bits = bits.min(32);
        let largest = self.read_bits(2)? as u8;
        let mut codes = [0u32; 3];
        for code in &mut codes {
            *code = self.read_bits(bits)? as u32;
        }
        Ok(quant::unpack_quaternion(
            SmallestThree { largest, codes },
            bits,
        ))
    }

    /// Skips to the next whole byte.
    pub fn align(&mut self) -> Result<(), BitError> {
        let pad = (8 - (self.pos & 7)) & 7;
        if self.remaining_bits() < pad {
            return Err(BitError::UnexpectedEnd);
        }
        self.pos += pad;
        Ok(())
    }

    /// `len` bytes. The length is checked against what is left before
    /// anything is allocated.
    pub fn read_bytes(&mut self, len: usize) -> Result<Vec<u8>, BitError> {
        let bits = len.checked_mul(8).ok_or(BitError::UnexpectedEnd)?;
        if self.remaining_bits() < bits {
            return Err(BitError::UnexpectedEnd);
        }
        if self.pos & 7 == 0 {
            let start = self.pos >> 3;
            let out = self
                .data
                .get(start..start + len)
                .ok_or(BitError::UnexpectedEnd)?
                .to_vec();
            self.pos += bits;
            return Ok(out);
        }
        let mut out = Vec::with_capacity(len);
        for _ in 0..len {
            out.push(self.read_bits(8)? as u8);
        }
        Ok(out)
    }

    /// The bits in `[start, end)` of the stream, both positions being ones
    /// this reader has already passed, as bytes padded with zero bits. This is
    /// how a decoded value's exact encoding is kept without encoding it again.
    pub fn copy_bits(&self, start: usize, end: usize) -> Result<Vec<u8>, BitError> {
        if start > end || end > self.pos {
            return Err(BitError::UnexpectedEnd);
        }
        let mut sub = BitReader {
            data: self.data,
            pos: start,
            len: end,
        };
        let mut out = Vec::with_capacity((end - start).div_ceil(8));
        while sub.remaining_bits() > 0 {
            let take = sub.remaining_bits().min(8) as u32;
            out.push(sub.read_bits(take)? as u8);
        }
        Ok(out)
    }
}
