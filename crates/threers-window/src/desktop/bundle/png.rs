//! A PNG of a picture, unpacked: an icon is made once, and its tools pack it.

fn crc(all: &[u8]) -> u32 {
    !all.iter().fold(!0u32, |c, b| {
        (0..8).fold(c ^ u32::from(*b), |c, _| {
            (c >> 1) ^ (0xEDB8_8320 & (c & 1).wrapping_neg())
        })
    })
}

fn adler(all: &[u8]) -> u32 {
    let (a, b) = all.iter().fold((1u32, 0u32), |(a, b), v| {
        let a = (a + u32::from(*v)) % 65521;
        (a, (b + a) % 65521)
    });
    b << 16 | a
}

/// `None` if the pixels are not of this size.
pub(super) fn png(width: u32, height: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    let row = width as usize * 4;
    if row == 0 || height == 0 || rgba.len() != row * height as usize {
        return None;
    }
    let mut raw = Vec::with_capacity(rgba.len() + height as usize);
    for r in rgba.chunks(row) {
        raw.push(0);
        raw.extend_from_slice(r);
    }
    let mut packed = vec![0x78, 1];
    let blocks = raw.chunks(65535);
    let last = blocks.len() - 1;
    for (i, b) in blocks.enumerate() {
        let n = b.len() as u16;
        packed.push(u8::from(i == last));
        packed.extend(n.to_le_bytes());
        packed.extend((!n).to_le_bytes());
        packed.extend_from_slice(b);
    }
    packed.extend(adler(&raw).to_be_bytes());
    let mut head = Vec::new();
    head.extend(width.to_be_bytes());
    head.extend(height.to_be_bytes());
    head.extend([8, 6, 0, 0, 0]);
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    for (kind, data) in [(b"IHDR", &head), (b"IDAT", &packed), (b"IEND", &Vec::new())] {
        let mut one = kind.to_vec();
        one.extend_from_slice(data);
        out.extend((data.len() as u32).to_be_bytes());
        out.extend_from_slice(&one);
        out.extend(crc(&one).to_be_bytes());
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn its_sums_are_the_known_ones() {
        assert_eq!(crc(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc(b"IEND"), 0xAE42_6082);
        assert_eq!(adler(b"Wikipedia"), 0x11E6_0398);
        assert!(png(2, 2, &[0; 15]).is_none());
        // More than one block.
        let big = png(200, 200, &[7; 160_000]).unwrap();
        assert_eq!(&big[16..24], &[0, 0, 0, 200, 0, 0, 0, 200]);
    }
}
