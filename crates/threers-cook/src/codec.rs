//! The chunk compressor: byte-oriented LZ77 in the shape of an LZ4 block.
//!
//! Compressed data is a run of sequences. Each starts with a token byte:
//! the high four bits count literal bytes, the low four count a match's
//! length less [MIN_MATCH]. A count of 15 means "and more": bytes follow
//! that are added on, each 255 meaning another follows. Then come the
//! literals, a two-byte little-endian distance back into the output, and
//! the match-length extension if there is one. The data may end after a
//! sequence's literals, which is how the last literals are written — but
//! only if it has some: a sequence with neither literals nor a match says
//! nothing, the compressor never writes one, and the decoder refuses it,
//! so stray zero bytes after a stream are not quietly accepted.
//!
//! The decoder is told how long the output must be and stops with an error
//! the moment the data would go past that, reach back before the start of
//! the output, or run out mid-sequence. It never reads or writes outside
//! its buffers and never produces more than it was told to.

use std::fmt;

/// The shortest match worth writing: a match costs three bytes (token and
/// distance), so four is the first length that saves anything.
pub const MIN_MATCH: usize = 4;
/// The furthest back a match can reach: what two bytes of distance hold.
pub const MAX_DISTANCE: usize = u16::MAX as usize;
/// The most a byte of compressed data can turn into: a length-extension
/// byte of 255. No input of n bytes decodes to more than 255 n.
pub const MAX_EXPANSION: usize = 255;

/// log2 of the slots in the compressor's table of recent positions.
const TABLE_BITS: u32 = 14;
/// A slot that holds no position yet.
const EMPTY: usize = usize::MAX;

/// Why compressed data could not be decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodecError {
    /// The data ends inside a sequence.
    Truncated,
    /// A match reaches back `distance` bytes when only `produced` bytes
    /// exist (or `distance` is zero, which names no byte at all).
    BadDistance { distance: usize, produced: usize },
    /// The data decodes to more than the `expected` bytes.
    TooLong { expected: usize },
    /// The data ended after `actual` bytes when `expected` were promised.
    TooShort { expected: usize, actual: usize },
}

impl fmt::Display for CodecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::Truncated => write!(f, "compressed data ends inside a sequence"),
            Self::BadDistance { distance, produced } => {
                write!(
                    f,
                    "a match reaches back {distance} bytes with {produced} bytes decoded"
                )
            }
            Self::TooLong { expected } => {
                write!(
                    f,
                    "compressed data decodes to more than the {expected} bytes declared"
                )
            }
            Self::TooShort { expected, actual } => {
                write!(
                    f,
                    "compressed data decodes to {actual} bytes where {expected} were declared"
                )
            }
        }
    }
}

impl std::error::Error for CodecError {}

/// Compresses `input`. Empty input compresses to nothing.
///
/// Greedy: at each position the last place the same four bytes were seen is
/// looked up in a hash table, and if it is within reach and really matches,
/// the match is extended as far as it goes, both ways, and written. Through
/// data that is not matching the search strides — one byte further for
/// every 64 lookups that found nothing — so incompressible input costs
/// little time; extending a match backwards is what recovers the bytes a
/// stride stepped over.
///
/// The output depends on the input alone, so equal chunks compress to equal
/// bytes on every machine.
pub fn compress(input: &[u8]) -> Vec<u8> {
    let n = input.len();
    let mut out = Vec::with_capacity(n / 2 + 16);
    let mut table = vec![EMPTY; 1 << TABLE_BITS];
    let mut anchor = 0; // where the pending literals start
    let mut misses = 0usize; // lookups since the last match
    let mut i = 0;
    while i + MIN_MATCH <= n {
        let four = u32::from_le_bytes([input[i], input[i + 1], input[i + 2], input[i + 3]]);
        // Fibonacci hashing: the top bits of a multiple of 2^32 / phi.
        let slot = (four.wrapping_mul(2_654_435_761) >> (32 - TABLE_BITS)) as usize;
        let candidate = table[slot];
        table[slot] = i;
        if candidate != EMPTY
            && i - candidate <= MAX_DISTANCE
            && input[candidate..candidate + MIN_MATCH] == input[i..i + MIN_MATCH]
        {
            let mut len = MIN_MATCH;
            while i + len < n && input[candidate + len] == input[i + len] {
                len += 1;
            }
            // Backwards, as far as the pending literals go.
            let (mut from, mut at) = (candidate, i);
            while at > anchor && from > 0 && input[from - 1] == input[at - 1] {
                from -= 1;
                at -= 1;
            }
            write_sequence(
                &mut out,
                &input[anchor..at],
                Some((at - from, i + len - at)),
            );
            i += len;
            anchor = i;
            misses = 0;
        } else {
            misses += 1;
            i += 1 + (misses >> 6);
        }
    }
    if anchor < n {
        write_sequence(&mut out, &input[anchor..], None);
    }
    out
}

/// One sequence: literals, then a match as (distance, length) unless these
/// are the last literals.
fn write_sequence(out: &mut Vec<u8>, literals: &[u8], found: Option<(usize, usize)>) {
    let extra = found.map_or(0, |(_, len)| len - MIN_MATCH);
    out.push(((literals.len().min(15) as u8) << 4) | extra.min(15) as u8);
    if literals.len() >= 15 {
        write_length(out, literals.len() - 15);
    }
    out.extend_from_slice(literals);
    if let Some((distance, _)) = found {
        out.extend_from_slice(&(distance as u16).to_le_bytes());
        if extra >= 15 {
            write_length(out, extra - 15);
        }
    }
}

/// What a count has beyond the 15 its token holds: 255s, then the rest.
fn write_length(out: &mut Vec<u8>, mut rest: usize) {
    while rest >= 255 {
        out.push(255);
        rest -= 255;
    }
    out.push(rest as u8);
}

/// Decompresses `input`, which must decode to exactly `raw_len` bytes.
pub fn decompress(input: &[u8], raw_len: usize) -> Result<Vec<u8>, CodecError> {
    let mut out = Vec::new();
    decompress_into(input, raw_len, &mut out)?;
    Ok(out)
}

/// [decompress] into a buffer the caller keeps, replacing its contents. On
/// an error the buffer holds whatever was decoded before it.
///
/// The buffer never grows past `raw_len`, and is not reserved beyond what
/// the input could possibly decode to ([MAX_EXPANSION] times its length),
/// so a small input with a huge declared size allocates little.
pub fn decompress_into(input: &[u8], raw_len: usize, out: &mut Vec<u8>) -> Result<(), CodecError> {
    out.clear();
    out.reserve(raw_len.min(input.len().saturating_mul(MAX_EXPANSION)));
    let mut pos = 0;
    // Every turn takes at least the token byte, so this ends.
    while pos < input.len() {
        let token = input[pos];
        pos += 1;

        let literals = read_length(input, &mut pos, usize::from(token >> 4))?;
        let end = pos.checked_add(literals).filter(|&end| end <= input.len());
        let end = end.ok_or(CodecError::Truncated)?;
        if literals > raw_len - out.len() {
            return Err(CodecError::TooLong { expected: raw_len });
        }
        out.extend_from_slice(&input[pos..end]);
        pos = end;
        if pos == input.len() {
            if literals == 0 {
                return Err(CodecError::Truncated);
            }
            break;
        }

        let Some(&[low, high]) = input.get(pos..pos + 2) else {
            return Err(CodecError::Truncated);
        };
        pos += 2;
        let distance = usize::from(u16::from_le_bytes([low, high]));
        let len = read_length(input, &mut pos, usize::from(token & 15))?.saturating_add(MIN_MATCH);
        if distance == 0 || distance > out.len() {
            return Err(CodecError::BadDistance {
                distance,
                produced: out.len(),
            });
        }
        if len > raw_len - out.len() {
            return Err(CodecError::TooLong { expected: raw_len });
        }
        // A match may run into the bytes it is itself producing (a distance
        // of 1 repeats one byte). What it copies is then periodic with
        // period `distance`, so each pass can copy everything from `start` to
        // the end: a whole number of periods has been written so far.
        let start = out.len() - distance;
        let mut left = len;
        while left > 0 {
            let take = left.min(out.len() - start);
            out.extend_from_within(start..start + take);
            left -= take;
        }
    }
    if out.len() != raw_len {
        return Err(CodecError::TooShort {
            expected: raw_len,
            actual: out.len(),
        });
    }
    Ok(())
}

/// A count: the token's four bits, plus extension bytes if those are 15.
/// Saturates rather than overflow; the caller rejects anything that large.
fn read_length(input: &[u8], pos: &mut usize, nibble: usize) -> Result<usize, CodecError> {
    let mut len = nibble;
    if nibble == 15 {
        loop {
            let byte = *input.get(*pos).ok_or(CodecError::Truncated)?;
            *pos += 1;
            len = len.saturating_add(usize::from(byte));
            if byte != 255 {
                break;
            }
        }
    }
    Ok(len)
}
