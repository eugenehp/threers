//! The hash and the codec at the edges of their encodings, against things
//! that are not this crate: digests worked out by another SHA-256, and a
//! second decoder written from the format description and run over every
//! short stream there is.

use threers_cook::codec::{compress, decompress, decompress_into, MAX_DISTANCE, MAX_EXPANSION};
use threers_cook::{Hash256, Sha256};
use threers_math::Rng;

/// Byte `i` of the message the digests below are of.
fn message(len: usize) -> Vec<u8> {
    (0..len).map(|i| ((i * 7 + 3) % 251) as u8).collect()
}

/// Digests from Python's hashlib (OpenSSL) of `message(len)`, at the
/// lengths where the padding changes shape: 55 bytes is the most that
/// fits one block with its padding, 56 the first that needs a second, and
/// the same again one and two blocks on.
#[test]
fn digests_match_another_implementation_at_the_padding_edges() {
    let cases = [
        (
            1,
            "084fed08b978af4d7d196a7446a86b58009e636b611db16211b65a9aadff29c5",
        ),
        (
            55,
            "1deace58c745f3ecadde68a5923f494c3703fa73f0306483ccb898a5826e8d70",
        ),
        (
            56,
            "06dbe23685750e4d3881ded95047abaf93fa8f9c5d3501dc57c717a72ff1398e",
        ),
        (
            57,
            "011f4bced20a249afb834d24b3e4eca31ad5ea2bdd1d8a1a564c2d2410398e69",
        ),
        (
            63,
            "47fb38b12335c9298d09280515c0666489a189d1554bb0ac1a0740806ce9d8b6",
        ),
        (
            64,
            "dfa798724b1a8014994f363e5da7474ed26ce3757fb29e07aa47ad5a9352d37b",
        ),
        (
            65,
            "dd2eab5a5507d7717c63ce953d9ac61752c21e664425ad1227054722a0d97f69",
        ),
        (
            119,
            "c6e0f435df5d7d265baacca31e0602c00aa22fa6d3819aed664649294c743756",
        ),
        (
            120,
            "17eb8960823a644bde3065620bb9d45931fe8993fd8eb692a17aff0fd725db6a",
        ),
        (
            121,
            "8a9e7f672f828772a23530c5acca713a2a3ebae8a20e423fa0ee9ba59af9694a",
        ),
        (
            127,
            "2409a159329f4e770a7d8128130497abb1de01ffb6ad389d97d89ebbeeb7f02c",
        ),
        (
            128,
            "3a9c1e22e20578eebe442238f431befd688bd56698eb7c77d95d3f97d8f58207",
        ),
        (
            129,
            "956f5da998f608be52587f28902b608909b661f99a1b300e3d3046b4f69f6fb5",
        ),
        (
            1000,
            "a9425c416f534025a4e2422bd14adba4ec3d4a68d10c3329be8df612964d2b6e",
        ),
        (
            65537,
            "1f97534600bc110bc61e3d51829deadef8a1ec24e00bb2becc3f9f75b9527e79",
        ),
    ];
    for (len, digest) in cases {
        let data = message(len);
        assert_eq!(
            Hash256::of(&data).to_string(),
            digest,
            "{len} bytes at once"
        );
        for cut in [1, 17, 64] {
            let mut hasher = Sha256::new();
            for piece in data.chunks(cut) {
                hasher.update(piece);
            }
            assert_eq!(
                hasher.finish().to_string(),
                digest,
                "{len} bytes, {cut} at a time"
            );
        }
    }
}

/// A decoder written from the description at the top of the codec module
/// and nothing else: it first parses the stream into sequences, then plays
/// them a byte at a time. `None` is any refusal.
fn second_decoder(input: &[u8], raw_len: usize) -> Option<Vec<u8>> {
    struct Sequence<'a> {
        literals: &'a [u8],
        found: Option<(usize, usize)>, // distance, length
    }
    fn count(rest: &mut &[u8], nibble: u8) -> Option<usize> {
        let mut total = usize::from(nibble);
        if nibble == 15 {
            loop {
                let (&byte, tail) = rest.split_first()?;
                *rest = tail;
                total += usize::from(byte);
                if byte != 255 {
                    break;
                }
            }
        }
        Some(total)
    }
    let mut sequences = Vec::new();
    let mut rest = input;
    while let Some((&token, tail)) = rest.split_first() {
        rest = tail;
        let n = count(&mut rest, token >> 4)?;
        if n > rest.len() {
            return None;
        }
        let (literals, tail) = rest.split_at(n);
        rest = tail;
        if rest.is_empty() {
            if n == 0 {
                return None; // a sequence that says nothing
            }
            sequences.push(Sequence {
                literals,
                found: None,
            });
            break;
        }
        if rest.len() < 2 {
            return None;
        }
        let distance = usize::from(rest[0]) + 256 * usize::from(rest[1]);
        rest = &rest[2..];
        let length = count(&mut rest, token & 15)? + 4;
        sequences.push(Sequence {
            literals,
            found: Some((distance, length)),
        });
    }
    let mut out: Vec<u8> = Vec::new();
    for sequence in sequences {
        out.extend_from_slice(sequence.literals);
        if out.len() > raw_len {
            return None;
        }
        if let Some((distance, length)) = sequence.found {
            if distance == 0 || distance > out.len() || length > raw_len - out.len() {
                return None;
            }
            for _ in 0..length {
                out.push(out[out.len() - distance]);
            }
        }
    }
    (out.len() == raw_len).then_some(out)
}

/// Every stream of up to two bytes, and every stream of up to six bytes
/// over the values that matter to the format (0 and 1 as distances, 15 and
/// 255 as "and more", tokens with each nibble empty, small and full), is
/// decoded to a spread of declared lengths. The crate's decoder and the
/// second one must agree on which are valid and on every byte of those.
#[test]
fn every_short_stream_decodes_as_the_description_says() {
    const VALUES: [u8; 9] = [0x00, 0x01, 0x02, 0x0f, 0x10, 0x11, 0x1f, 0xf0, 0xff];
    // 5 is a literal and a shortest match; 19 and 20 straddle the token's
    // fifteen; 274 and 275 straddle one 255 of extension.
    const LENGTHS: [usize; 12] = [0, 1, 2, 4, 5, 6, 19, 20, 21, 274, 275, 530];
    let mut streams: Vec<Vec<u8>> = vec![Vec::new()];
    for a in 0..=255u8 {
        streams.push(vec![a]);
        for b in 0..=255u8 {
            streams.push(vec![a, b]);
        }
    }
    let mut level: Vec<Vec<u8>> = vec![Vec::new()];
    for _ in 0..6 {
        level = level
            .iter()
            .flat_map(|stream| {
                VALUES.iter().map(move |&value| {
                    let mut longer = stream.clone();
                    longer.push(value);
                    longer
                })
            })
            .collect();
        if level[0].len() > 2 {
            streams.extend(level.iter().cloned());
        }
    }
    let (mut valid, mut refused) = (0u32, 0u32);
    let mut out = Vec::new();
    for stream in &streams {
        for raw_len in LENGTHS {
            let expected = second_decoder(stream, raw_len);
            let got = decompress_into(stream, raw_len, &mut out);
            assert!(out.len() <= raw_len, "{stream:02x?} wrote past {raw_len}");
            match (&expected, got) {
                (Some(bytes), Ok(())) => {
                    assert_eq!(&out, bytes, "{stream:02x?} to {raw_len}");
                    valid += 1;
                }
                (None, Err(_)) => refused += 1,
                (expected, got) => {
                    panic!("{stream:02x?} to {raw_len}: {expected:?} against {got:?}")
                }
            }
        }
    }
    // Both happen often, or the comparison says little.
    assert!(
        valid > 1000 && refused > 1_000_000,
        "{valid} valid, {refused} refused"
    );
}

/// Compresses, checks the result with both decoders, and checks the two
/// size bounds the pack reader relies on: nothing decodes to more than
/// MAX_EXPANSION times its compressed length, and nothing grows by more
/// than a length byte per 255 literals plus a token.
fn round_trip(data: &[u8]) -> Vec<u8> {
    let packed = compress(data);
    assert_eq!(second_decoder(&packed, data.len()).as_deref(), Some(data));
    assert_eq!(decompress(&packed, data.len()).as_deref(), Ok(data));
    assert!(data.len() <= packed.len() * MAX_EXPANSION);
    assert!(packed.len() <= data.len() + data.len() / 255 + 16);
    assert!(decompress(&packed, data.len() + 1).is_err());
    if !data.is_empty() {
        assert!(decompress(&packed, data.len() - 1).is_err());
    }
    packed
}

/// Runs and noise of every length from nothing to past two length-byte
/// rollovers, where the token's fifteen and each 255 are crossed.
#[test]
fn every_length_of_run_and_of_noise() {
    let mut rng = Rng::new(901);
    let noise: Vec<u8> = (0..800).map(|_| rng.next_u32() as u8).collect();
    for len in 0..=800 {
        round_trip(&vec![0xa5; len]);
        round_trip(&noise[..len]);
        let period: Vec<u8> = (0..len).map(|i| noise[i % 3]).collect();
        round_trip(&period);
        // Noise, then a run, then the same noise: literals of every length
        // before a match of every length.
        let mut mixed = noise[..len / 2].to_vec();
        mixed.resize(len, 0);
        mixed.extend_from_slice(&noise[..len / 2]);
        round_trip(&mixed);
    }
}

/// A 64-byte block of noise, a run of zeros, and the block again, so that
/// the second copy lies exactly `gap` bytes after the first. Two bytes of
/// distance reach back 65535 and no further: at that gap the copy is a
/// match, one byte on it has to be spelled out again. Either way it must
/// decode to the input. (The run is one long match, which leaves the
/// compressor's memory of the block untouched, so the block is found
/// whenever it is in reach.)
#[test]
fn matches_at_the_limit_of_their_reach() {
    let mut rng = Rng::new(902);
    let block: Vec<u8> = (0..64).map(|_| rng.next_u32() as u8).collect();
    let packed_len = |gap: usize| {
        let mut data = block.clone();
        data.resize(gap, 0);
        data.extend_from_slice(&block);
        round_trip(&data).len()
    };
    for gap in MAX_DISTANCE - 5..=MAX_DISTANCE + 5 {
        packed_len(gap);
    }
    let (near, far) = (packed_len(MAX_DISTANCE), packed_len(MAX_DISTANCE + 1));
    assert!(
        near + 40 <= far,
        "in reach {near} bytes, out of reach {far}"
    );
}

/// The longest chunk a pack allows, all zeros: one match as long as a
/// match can be, and the input that comes closest to the expansion bound.
#[test]
fn sixteen_mebibytes_of_zeros() {
    let data = vec![0u8; 1 << 24];
    let packed = compress(&data);
    assert!(packed.len() * MAX_EXPANSION >= data.len());
    // 255 to one is the bound; this must come within a hair of it.
    assert!(packed.len() * 250 < data.len(), "{} bytes", packed.len());
    assert!(decompress(&packed, data.len()).as_deref() == Ok(&data[..]));
    assert!(decompress(&packed, data.len() - 1).is_err());
}
