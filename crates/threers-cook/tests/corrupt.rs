//! Damaged packs. Every one must come back as an error — the right one —
//! and never as a panic.
//!
//! Two kinds of damage are tried across the test files. Plain damage, here,
//! leaves the hashes stale, and the hashes catch it. Hostile damage, in
//! `fields.rs` and `hostile.rs`, is **resealed**: the hashes are recomputed
//! to match, as an attacker would, so the structural checks behind them
//! have to do the work.

mod common;

use common::{base_pack, exercise, header_of, index_layout, put_u32, resealed};
use threers_cook::format::*;
use threers_cook::{Hash256, Pack, PackError};

#[test]
fn the_base_pack_is_sound() {
    exercise(&base_pack()).unwrap();
    // Resealing an untouched pack changes nothing: the test's own idea of
    // the hashes is the format's.
    assert!(resealed(|_| {}) == base_pack());
}

#[test]
fn truncated_at_every_length() {
    let bytes = base_pack();
    for len in 0..bytes.len() {
        let result = Pack::from_bytes(&bytes[..len]);
        assert!(
            matches!(result, Err(PackError::Truncated { needed, available }) if available == len as u64 && needed > available),
            "cut to {len} bytes: {result:?}"
        );
    }
    let mut longer = bytes.clone();
    longer.push(0);
    let (declared, actual) = (bytes.len() as u64, bytes.len() as u64 + 1);
    assert!(
        matches!(Pack::from_bytes(&longer), Err(PackError::TrailingData { declared: d, actual: a }) if d == declared && a == actual)
    );
}

/// Plain damage: every byte of the header and both tables, changed three
/// ways, hashes left as they were.
#[test]
fn every_header_and_table_byte_is_covered_by_a_hash() {
    let bytes = base_pack();
    let header = header_of(&bytes);
    let tables_end = (header.asset_table_offset + header.asset_table_len) as usize;
    assert_eq!(
        header.chunk_table_offset as usize, HEADER_LEN,
        "no gap for a change to hide in"
    );
    for at in 0..tables_end {
        for mask in [0x01u8, 0x80, 0xff] {
            let mut damaged = bytes.clone();
            damaged[at] ^= mask;
            let result = Pack::from_bytes(&damaged);
            let expected = match at {
                0..HEADER_VERSION => {
                    matches!(result, Err(PackError::BadMagic { found }) if found == damaged[..8])
                }
                HEADER_VERSION..HEADER_ALIGNMENT => {
                    matches!(result, Err(PackError::UnsupportedVersion { .. }))
                }
                HEADER_ALIGNMENT..HEADER_LEN => {
                    matches!(result, Err(PackError::HeaderHashMismatch))
                }
                _ => matches!(result, Err(PackError::TableHashMismatch)),
            };
            assert!(expected, "byte {at} ^ {mask:#04x}: {result:?}");
        }
    }
}

/// Plain damage to the rest of the file: opening does not read it, but
/// verifying finds every changed byte, and so does reading the asset it
/// belongs to.
#[test]
fn every_data_byte_is_covered_by_verify() {
    let bytes = base_pack();
    let header = header_of(&bytes);
    let tables_end = (header.asset_table_offset + header.asset_table_len) as usize;
    let chunks = Pack::from_bytes(&bytes).unwrap().chunks().to_vec();
    let (mut in_chunks, mut in_padding) = (0, 0);
    for at in tables_end..bytes.len() {
        let mut damaged = bytes.clone();
        damaged[at] ^= 1 << (at % 8);
        let mut pack =
            Pack::from_bytes(&damaged).expect("opening reads only the header and tables");
        let result = pack.verify();
        let owner = chunks
            .iter()
            .position(|c| (c.offset..c.offset + u64::from(c.stored_len)).contains(&(at as u64)));
        match owner {
            Some(chunk) => {
                let chunk = chunk as u32;
                assert!(
                    matches!(result, Err(PackError::ChunkHashMismatch { chunk: c } | PackError::Decompress { chunk: c, .. }) if c == chunk),
                    "byte {at} in chunk {chunk}: {result:?}"
                );
                // Every asset that uses the chunk fails to read; no other does.
                for asset in pack.assets().to_vec() {
                    let read = pack.read(&asset.path);
                    assert_eq!(
                        read.is_err(),
                        asset.chunks.contains(&chunk),
                        "asset {} with byte {at} changed",
                        asset.path
                    );
                }
                in_chunks += 1;
            }
            None => {
                assert!(
                    matches!(result, Err(PackError::NonZeroPadding { offset }) if offset == at as u64),
                    "byte {at}: {result:?}"
                );
                in_padding += 1;
            }
        }
    }
    assert!(
        in_chunks > 500 && in_padding > 50,
        "{in_chunks} chunk bytes, {in_padding} padding bytes"
    );
}

/// What resealed damage cannot be told from an honest pack: fields that
/// are only labels. The cook key is carried, not checked, and a pack may
/// claim a finer alignment than it was laid out on. Stated here so that
/// nobody reads the other tests as promising otherwise.
#[test]
fn what_the_reader_does_not_check() {
    let base = base_pack();
    let layout = index_layout(&base, &header_of(&base));
    let bytes = resealed(|x| x[layout[0].key_at] ^= 1);
    exercise(&bytes).unwrap();
    assert_ne!(
        Pack::from_bytes(&bytes).unwrap().asset("a").unwrap().key,
        Hash256::of(&[1])
    );
    let bytes = resealed(|x| put_u32(x, HEADER_ALIGNMENT, 32));
    exercise(&bytes).unwrap();
}
