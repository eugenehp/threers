//! The chunk codec: what goes in comes out, and nothing that goes into the
//! decoder can hurt it.

mod common;

use common::{random_bytes, varied_bytes};
use threers_cook::codec::{compress, decompress, decompress_into, CodecError, MIN_MATCH};
use threers_math::Rng;

/// The format decoded the obvious way: one byte at a time, straight from
/// the description in the module documentation. What the real decoder must
/// agree with, on good input and bad.
fn reference_decode(input: &[u8], raw_len: usize) -> Option<Vec<u8>> {
    fn length(input: &[u8], pos: &mut usize, nibble: usize) -> Option<usize> {
        let mut len = nibble;
        if nibble == 15 {
            loop {
                let byte = *input.get(*pos)?;
                *pos += 1;
                len += byte as usize;
                if byte != 255 {
                    break;
                }
            }
        }
        Some(len)
    }
    let mut out = Vec::new();
    let mut pos = 0;
    while pos < input.len() {
        let token = input[pos];
        pos += 1;
        let literals = length(input, &mut pos, (token >> 4) as usize)?;
        for _ in 0..literals {
            out.push(*input.get(pos)?);
            pos += 1;
            if out.len() > raw_len {
                return None;
            }
        }
        if pos == input.len() {
            if literals == 0 {
                return None;
            }
            break;
        }
        let distance = *input.get(pos)? as usize | (*input.get(pos + 1)? as usize) << 8;
        pos += 2;
        let len = length(input, &mut pos, (token & 15) as usize)? + MIN_MATCH;
        if distance == 0 || distance > out.len() {
            return None;
        }
        for _ in 0..len {
            out.push(out[out.len() - distance]);
            if out.len() > raw_len {
                return None;
            }
        }
    }
    (out.len() == raw_len).then_some(out)
}

fn assert_round_trip(data: &[u8]) -> usize {
    let packed = compress(data);
    assert_eq!(
        decompress(&packed, data.len()).as_deref(),
        Ok(data),
        "{} bytes",
        data.len()
    );
    assert_eq!(
        reference_decode(&packed, data.len()).as_deref(),
        Some(data),
        "by the reference decoder"
    );
    packed.len()
}

#[test]
fn empty_data() {
    assert_eq!(compress(b""), b"");
    assert_eq!(decompress(b"", 0), Ok(Vec::new()));
    assert_eq!(
        decompress(b"", 3),
        Err(CodecError::TooShort {
            expected: 3,
            actual: 0
        })
    );
}

#[test]
fn random_data_round_trips() {
    let mut rng = Rng::new(1);
    for len in (0..600).chain([4095, 4096, 4097, 70_000, 200_000]) {
        let data = random_bytes(&mut rng, len);
        let packed = assert_round_trip(&data);
        // Noise does not compress, but must not blow up either: at worst a
        // token and a length byte per 255 literals.
        assert!(
            packed <= len + len / 255 + 16,
            "{len} bytes became {packed}"
        );
    }
}

#[test]
fn repetitive_data_round_trips_and_shrinks() {
    // A constant: one literal, then matches whose lengths cost a byte per
    // 255 bytes covered.
    for len in [1, 2, 4, 5, 18, 19, 20, 273, 274, 275, 100_000] {
        let packed = assert_round_trip(&vec![7u8; len]);
        assert!(packed <= len / 255 + 8, "{len} equal bytes became {packed}");
    }
    // Short periods, which make matches overlap what they produce.
    let mut rng = Rng::new(2);
    for period in 1..40 {
        let unit = random_bytes(&mut rng, period);
        let data: Vec<u8> = unit.iter().copied().cycle().take(5000).collect();
        let packed = assert_round_trip(&data);
        assert!(packed < 200, "period {period} became {packed}");
    }
    // A long block seen twice, far enough apart to need a real distance but
    // within reach of two bytes of it.
    let block = random_bytes(&mut rng, 20_000);
    let twice = [block.clone(), block].concat();
    let packed = assert_round_trip(&twice);
    assert!(
        packed < 20_000 + 200,
        "the second copy should cost almost nothing: {packed}"
    );
}

/// Literal runs and matches of every length around where their counts
/// spill out of the token (15) and out of each extension byte (15 + 255,
/// 15 + 510).
#[test]
fn lengths_at_the_edges_of_their_encodings() {
    let mut rng = Rng::new(3);
    let edges = [
        0usize, 1, 3, 4, 14, 15, 16, 18, 19, 20, 268, 269, 270, 271, 272, 273, 274, 275, 524, 525,
        526, 529, 530,
    ];
    for &literals in &edges {
        for &matched in &edges {
            // Distinct noise, then a repeat of its start: one literal run
            // and one match, give or take what the noise happens to hold.
            let mut data = random_bytes(&mut rng, literals.max(matched) + 8);
            let repeat = data[..matched].to_vec();
            data.extend_from_slice(&repeat);
            assert_round_trip(&data);
        }
    }
}

#[test]
fn varied_data_round_trips() {
    let mut rng = Rng::new(4);
    for _ in 0..400 {
        let data = varied_bytes(&mut rng, 20_000);
        assert_round_trip(&data);
    }
}

/// Streams written by hand from the format's description, so the decoder is
/// checked against the format and not only against the encoder.
#[test]
fn hand_written_streams_decode() {
    // One literal 'a', then a match of 4 at distance 1.
    assert_eq!(decompress(&[0x10, b'a', 1, 0], 5).unwrap(), b"aaaaa");
    // "ab", then 7 at distance 2: the match feeds on its own output.
    assert_eq!(
        decompress(&[0x23, b'a', b'b', 2, 0], 9).unwrap(),
        b"ababababa"
    );
    // Match length 15 in the token, then 255 and 0: 15 + 255 + 0 + 4 = 274.
    assert_eq!(
        decompress(&[0x1f, b'x', 1, 0, 255, 0], 275).unwrap(),
        vec![b'x'; 275]
    );
    // Literal length 15 in the token, then 2: 17 literals, and the end.
    let mut stream = vec![0xf0, 2];
    stream.extend_from_slice(b"seventeen letters");
    assert_eq!(decompress(&stream, 17).unwrap(), b"seventeen letters");
    // Two sequences: "abc" + 4 from distance 3, then a match with no literals.
    assert_eq!(
        decompress(&[0x30, b'a', b'b', b'c', 3, 0, 0x00, 7, 0], 11).unwrap(),
        b"abcabcaabca"
    );
}

#[test]
fn malformed_streams_are_errors() {
    use CodecError::*;
    assert_eq!(
        decompress(&[0x10, b'a', 0, 0], 5),
        Err(BadDistance {
            distance: 0,
            produced: 1
        })
    );
    assert_eq!(
        decompress(&[0x10, b'a', 2, 0], 5),
        Err(BadDistance {
            distance: 2,
            produced: 1
        })
    );
    assert_eq!(
        decompress(&[0x00, 1, 0], 4),
        Err(BadDistance {
            distance: 1,
            produced: 0
        })
    );
    assert_eq!(decompress(&[0x10, b'a', 1], 5), Err(Truncated)); // half a distance
    assert_eq!(decompress(&[0x20, b'a'], 2), Err(Truncated)); // a literal short
    assert_eq!(decompress(&[0xf0], 20), Err(Truncated)); // no length extension
    assert_eq!(decompress(&[0xf0, 255], 400), Err(Truncated)); // extension unfinished
    assert_eq!(decompress(&[0x1f, b'x', 1, 0, 255], 400), Err(Truncated));
    assert_eq!(decompress(&[0x10, b'a', 1, 0, 0x00], 5), Err(Truncated)); // a sequence of nothing
    assert_eq!(decompress(&[0x00], 0), Err(Truncated));
    // The declared size lies in either direction.
    assert_eq!(
        decompress(&[0x10, b'a', 1, 0], 4),
        Err(TooLong { expected: 4 })
    );
    assert_eq!(
        decompress(&[0x10, b'a', 1, 0], 0),
        Err(TooLong { expected: 0 })
    );
    assert_eq!(
        decompress(&[0x10, b'a', 1, 0], 6),
        Err(TooShort {
            expected: 6,
            actual: 5
        })
    );
    // A length of billions from a handful of bytes is refused before any of
    // it is produced.
    let mut bomb = vec![0x1f, b'x', 1, 0];
    bomb.extend_from_slice(&[255; 64]);
    bomb.push(0);
    assert_eq!(decompress(&bomb, 1000), Err(TooLong { expected: 1000 }));
}

/// Corrupted and random input, thousands of times over. The decoder must
/// return, must never hand back more than it was told to expect, and must
/// agree with the reference decoder about whether the input is valid and
/// what it holds.
#[test]
fn decoder_survives_corrupted_input() {
    let mut rng = Rng::new(5);
    let mut scratch = Vec::new();
    let (mut accepted, mut rejected) = (0, 0);
    for round in 0..6000 {
        let data = varied_bytes(&mut rng, 3000);
        let noise_len = rng.below(200);
        let mut stream = if round % 10 == 0 {
            random_bytes(&mut rng, noise_len)
        } else {
            compress(&data)
        };
        for _ in 0..rng.below(4) {
            match rng.below(5) {
                _ if stream.is_empty() => stream.push(rng.next_u32() as u8),
                0 => stream.truncate(rng.below(stream.len())),
                1 => stream.insert(rng.below(stream.len() + 1), rng.next_u32() as u8),
                2 => {
                    let at = rng.below(stream.len());
                    stream[at] = [0x00, 0x0f, 0xf0, 0xff][rng.below(4)];
                }
                3 => {
                    let at = rng.below(stream.len());
                    stream[at] ^= 1 << rng.below(8);
                }
                _ => {
                    stream.remove(rng.below(stream.len()));
                }
            }
        }
        let raw_len = match rng.below(4) {
            0 => rng.below(4000),
            1 => data.len() + 1,
            _ => data.len(),
        };
        let result = decompress_into(&stream, raw_len, &mut scratch);
        assert!(
            scratch.len() <= raw_len,
            "decoded {} bytes with {raw_len} declared",
            scratch.len()
        );
        match (result, reference_decode(&stream, raw_len)) {
            (Ok(()), Some(expected)) => {
                assert_eq!(scratch, expected);
                accepted += 1;
            }
            (Err(_), None) => rejected += 1,
            (result, reference) => panic!(
                "round {round}: decoder said {result:?}, reference {:?}",
                reference.map(|v| v.len())
            ),
        }
    }
    // The loop is only a test if it exercised both outcomes.
    assert!(
        accepted > 300 && rejected > 300,
        "{accepted} accepted, {rejected} rejected"
    );
}
