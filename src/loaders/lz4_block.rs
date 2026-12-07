//! LZ4 block decoding — the format with no frame header and no checksum,
//! only tokens. USD crate files and the Blosc chunks in OpenVDB files
//! ([`vdb`](super::vdb)) both carry it.

/// Decode one LZ4 block.
///
/// `limit` is a hard ceiling — USD stores the decompressed size, so an overrun
/// is corruption rather than a reason to grow. Whether falling *short* of the
/// limit is also an error depends on the caller: a section knows its exact
/// size, a packed integer array only knows a bound.
pub(crate) fn decode(src: &[u8], limit: usize) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(limit.min(1 << 20));
    let mut i = 0usize;

    while i < src.len() {
        let token = src[i];
        i += 1;

        // Literals.
        let mut literal = (token >> 4) as usize;
        if literal == 15 {
            loop {
                let b = *src.get(i)?;
                i += 1;
                literal += b as usize;
                if b != 255 {
                    break;
                }
            }
        }
        if literal > 0 {
            let end = i.checked_add(literal)?;
            out.extend_from_slice(src.get(i..end)?);
            i = end;
        }
        // The last sequence is literals only and stops here.
        if i >= src.len() {
            break;
        }

        // Match: a distance back into what has been written already.
        let offset = u16::from_le_bytes([*src.get(i)?, *src.get(i + 1)?]) as usize;
        i += 2;
        if offset == 0 || offset > out.len() {
            return None;
        }
        let mut length = (token & 0x0F) as usize;
        if length == 15 {
            loop {
                let b = *src.get(i)?;
                i += 1;
                length += b as usize;
                if b != 255 {
                    break;
                }
            }
        }
        length += 4;

        // Byte at a time: the match is allowed to overlap what it is writing,
        // which is how a repeated byte is encoded.
        let start = out.len() - offset;
        for k in 0..length {
            let byte = out[start + k];
            out.push(byte);
        }
        if out.len() > limit {
            return None;
        }
    }
    Some(out)
}
