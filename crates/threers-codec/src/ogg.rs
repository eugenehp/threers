//! Ogg pages and packets as libogg delivers them: packets reassembled
//! across pages, each tagged with the page's granule position when it is
//! the last packet completed on that page (`-1` otherwise), a running packet
//! number, and the end-of-stream flag on the final packet of an EOS page.
//! Only the first logical stream (the first BOS page's serial) is followed.

/// One reassembled Ogg packet.
#[derive(Debug, Clone)]
pub struct Packet {
    /// The packet's bytes.
    pub data: Vec<u8>,
    /// The page's granule position if this packet completed last on it, else `-1`.
    pub granulepos: i64,
    /// Running packet number, from 0.
    pub packetno: i64,
    /// The last packet of the stream.
    pub eos: bool,
    /// Index of the page this packet completed on.
    pub page: usize,
}

/// All packets of the first logical stream, plus the last page's granule.
pub fn packets(data: &[u8]) -> Result<(Vec<Packet>, i64), String> {
    let mut out = Vec::new();
    let mut partial: Vec<u8> = Vec::new();
    let mut serial: Option<u32> = None;
    let mut off = 0;
    let mut page_no = 0;
    let mut last_granule = -1;
    let mut packetno = 0i64;
    while off + 27 <= data.len() {
        if &data[off..off + 4] != b"OggS" {
            // Resync on the next capture pattern.
            match data[off + 1..].windows(4).position(|w| w == b"OggS") {
                Some(p) => {
                    off += 1 + p;
                    continue;
                }
                None => break,
            }
        }
        let flags = data[off + 5];
        let granule = i64::from_le_bytes(data[off + 6..off + 14].try_into().unwrap());
        let ser = u32::from_le_bytes(data[off + 14..off + 18].try_into().unwrap());
        let nseg = data[off + 26] as usize;
        let lacing = data
            .get(off + 27..off + 27 + nseg)
            .ok_or("truncated Ogg page")?;
        let body_len: usize = lacing.iter().map(|&l| l as usize).sum();
        let body_start = off + 27 + nseg;
        let body = data
            .get(body_start..body_start + body_len)
            .ok_or("truncated Ogg page")?;
        let next = body_start + body_len;
        if serial.is_none() {
            serial = Some(ser);
        }
        if Some(ser) != serial {
            off = next;
            continue;
        }
        if flags & 1 == 0 {
            // A fresh page drops any unterminated packet only when the
            // continuation flag says the page does not continue it.
            partial.clear();
        }
        let eos_page = flags & 4 != 0;
        // Index of the last segment that ends a packet.
        let last_end = lacing.iter().rposition(|&l| l < 255);
        let mut at = 0;
        for (i, &l) in lacing.iter().enumerate() {
            partial.extend_from_slice(&body[at..at + l as usize]);
            at += l as usize;
            if l < 255 {
                let is_last = Some(i) == last_end;
                out.push(Packet {
                    data: std::mem::take(&mut partial),
                    granulepos: if is_last { granule } else { -1 },
                    packetno,
                    eos: eos_page && is_last,
                    page: page_no,
                });
                packetno += 1;
            }
        }
        if granule != -1 {
            last_granule = granule;
        }
        page_no += 1;
        off = next;
        if eos_page {
            break;
        }
    }
    Ok((out, last_granule))
}

/// FLAC in Ogg (`\x7fFLAC` mapping): STREAMINFO from the first packet, one
/// frame per audio packet.
pub fn decode_flac(data: &[u8]) -> Result<super::flac::Flac, String> {
    let (pk, _) = packets(data)?;
    let first = pk.first().ok_or("empty Ogg stream")?;
    if !first.data.starts_with(b"\x7fFLAC") || first.data.len() < 13 + 4 + 34 {
        return Err("not FLAC in Ogg".into());
    }
    let info = super::flac::parse_streaminfo(&first.data[13 + 4..])?;
    let mut channels = vec![Vec::new(); info.channels as usize];
    // Metadata packets follow (their count may be 0 = unknown); audio
    // packets start with the frame sync.
    for p in pk.iter().skip(1) {
        if p.data.len() >= 2 && p.data[0] == 0xff && p.data[1] & 0xfe == 0xf8 {
            super::flac::decode_frames(&p.data, &info, &mut channels)?;
        }
    }
    Ok(super::flac::Flac { info, channels })
}

/// Ogg's page checksum: CRC-32 with polynomial `0x04C11DB7`, not reflected,
/// starting from 0.
fn crc(data: &[u8]) -> u32 {
    static TABLE: std::sync::OnceLock<[u32; 256]> = std::sync::OnceLock::new();
    let table = TABLE.get_or_init(|| {
        std::array::from_fn(|i| {
            let mut r = (i as u32) << 24;
            for _ in 0..8 {
                r = if r & 0x8000_0000 != 0 {
                    (r << 1) ^ 0x04C1_1DB7
                } else {
                    r << 1
                };
            }
            r
        })
    });
    data.iter().fold(0u32, |c, &b| {
        (c << 8) ^ table[((c >> 24) as u8 ^ b) as usize]
    })
}

/// One Ogg page holding `packets` whole: `flags` (1 continued, 2 first, 4
/// last), its granule position, the stream's serial and the page's number.
fn page(packets: &[&[u8]], flags: u8, granule: i64, serial: u32, seq: u32) -> Vec<u8> {
    let mut lacing = Vec::new();
    for p in packets {
        lacing.extend(std::iter::repeat_n(255u8, p.len() / 255));
        lacing.push((p.len() % 255) as u8);
    }
    let mut page = b"OggS".to_vec();
    page.push(0);
    page.push(flags);
    page.extend_from_slice(&granule.to_le_bytes());
    page.extend_from_slice(&serial.to_le_bytes());
    page.extend_from_slice(&seq.to_le_bytes());
    page.extend_from_slice(&[0; 4]);
    page.push(lacing.len() as u8);
    page.extend_from_slice(&lacing);
    for p in packets {
        page.extend_from_slice(p);
    }
    let sum = crc(&page);
    page[22..26].copy_from_slice(&sum.to_le_bytes());
    page
}

/// An Ogg Opus file (RFC 7845, a `.opus`): `head` (the `OpusHead`), a
/// minimal `OpusTags`, then the 20 ms `packets` about a second to a page,
/// the last page's granule position ending the sound `samples` samples
/// (48 kHz) after the head's pre-skip, which trims the padding.
pub fn write_opus(head: &[u8], packets: &[Vec<u8>], pre_skip: u32, samples: u64) -> Vec<u8> {
    let serial = 0x7468_7273; // "thrs"
    let mut tags = b"OpusTags".to_vec();
    let vendor = b"threers";
    tags.extend_from_slice(&(vendor.len() as u32).to_le_bytes());
    tags.extend_from_slice(vendor);
    tags.extend_from_slice(&0u32.to_le_bytes());
    let mut out = page(&[head], 2, 0, serial, 0);
    out.extend(page(&[&tags], 0, 0, serial, 1));
    let end = pre_skip as u64 + samples;
    let mut seq = 2;
    let mut decoded = 0u64;
    let chunks: Vec<&[Vec<u8>]> = packets.chunks(50).collect();
    for (k, chunk) in chunks.iter().enumerate() {
        // A page's lacing table holds 255 entries at most.
        let mut group: Vec<&[u8]> = Vec::new();
        let mut segments = 0;
        let last_chunk = k + 1 == chunks.len();
        for (j, p) in chunk.iter().enumerate() {
            let need = p.len() / 255 + 1;
            if segments + need > 255 {
                out.extend(page(&group, 0, decoded as i64, serial, seq));
                seq += 1;
                group.clear();
                segments = 0;
            }
            group.push(p);
            segments += need;
            decoded += 960;
            let last = last_chunk && j + 1 == chunk.len();
            if last {
                out.extend(page(&group, 4, decoded.min(end) as i64, serial, seq));
                seq += 1;
                group.clear();
                segments = 0;
            }
        }
        if !group.is_empty() {
            out.extend(page(&group, 0, decoded as i64, serial, seq));
            seq += 1;
        }
    }
    out
}

#[cfg(test)]
mod write_tests {
    use super::*;

    #[test]
    fn opus_pages_read_back_with_their_checksums() {
        let head = crate::opus::encoder::Encoder::new(1, 32_000)
            .unwrap()
            .head();
        let sent: Vec<Vec<u8>> = (0..120u8).map(|i| vec![i; 80 + i as usize * 3]).collect();
        let file = write_opus(&head, &sent, 120, 100_000);
        let (back, granule) = packets(&file).unwrap();
        assert_eq!(back.len(), 2 + 120);
        assert_eq!(back[0].data, head);
        assert!(back[1].data.starts_with(b"OpusTags"));
        for (b, p) in back[2..].iter().zip(&sent) {
            assert_eq!(&b.data, p);
        }
        assert!(back.last().unwrap().eos);
        assert_eq!(granule, 120 + 100_000);
        // Every page's checksum is what it should be.
        let mut at = 0;
        while at < file.len() {
            let n = file[at + 26] as usize;
            let len = 27
                + n
                + file[at + 27..at + 27 + n]
                    .iter()
                    .map(|&s| s as usize)
                    .sum::<usize>();
            let mut copy = file[at..at + len].to_vec();
            let want = u32::from_le_bytes(copy[22..26].try_into().unwrap());
            copy[22..26].fill(0);
            assert_eq!(crc(&copy), want);
            at += len;
        }
    }
}
