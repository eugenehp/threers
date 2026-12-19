//! Hostile damage, field by field: one field of the header, of a chunk
//! table entry or of an asset index entry is changed and the pack's hashes
//! recomputed to match, so only the check that guards that field stands
//! between the damage and the reader. Each case names the error expected.

#[macro_use]
mod common;

use common::{
    base_pack, exercise, get_u32, header_of, index_layout, put_u32, put_u64, reseal, reseal_header,
    resealed, AssetAt,
};
use threers_cook::format::*;
use threers_cook::{CodecError, IndexFault, Pack, PackError, Table};

/// Hostile damage to each header field in turn.
#[test]
fn header_fields_resealed() {
    let base = base_pack();
    let h = header_of(&base);
    assert_eq!(h.alignment, 64);

    assert_rejected!(|b| b[0] = b'4', PackError::BadMagic { .. });
    assert_rejected!(
        |b| put_u32(b, HEADER_VERSION, 2),
        PackError::UnsupportedVersion { found: 2 }
    );
    assert_rejected!(
        |b| put_u32(b, HEADER_VERSION, 0),
        PackError::UnsupportedVersion { found: 0 }
    );

    for alignment in [0u32, 3, 63, 65, 1 << 17, u32::MAX] {
        assert_rejected!(|b| put_u32(b, HEADER_ALIGNMENT, alignment), PackError::BadAlignment { alignment: a } if a == alignment);
    }
    // A coarser alignment than the file was laid out on.
    assert_rejected!(
        |b| put_u32(b, HEADER_ALIGNMENT, 1 << 16),
        PackError::BadDataOffset { .. } | PackError::ChunkMisaligned { .. }
    );

    assert_rejected!(
        |b| put_u32(b, HEADER_CHUNK_COUNT, h.chunk_count + 1),
        PackError::TableOutOfRange {
            table: Table::Assets,
            ..
        }
    );
    assert_rejected!(
        |b| put_u32(b, HEADER_CHUNK_COUNT, u32::MAX),
        PackError::TableOutOfRange {
            table: Table::Chunks,
            ..
        }
    );
    // One entry fewer leaves a hole between the tables that the table hash
    // no longer covers the same way.
    assert_rejected!(
        |b| put_u32(b, HEADER_CHUNK_COUNT, h.chunk_count - 1),
        PackError::TableHashMismatch
    );
    assert_rejected!(
        |b| put_u32(b, HEADER_CHUNK_COUNT, 0),
        PackError::TableHashMismatch
    );

    assert_rejected!(
        |b| put_u32(b, HEADER_ASSET_COUNT, h.asset_count + 1),
        PackError::BadIndex {
            fault: IndexFault::Truncated,
            ..
        }
    );
    assert_rejected!(
        |b| put_u32(b, HEADER_ASSET_COUNT, u32::MAX),
        PackError::BadIndex {
            fault: IndexFault::Truncated,
            ..
        }
    );
    assert_rejected!(
        |b| put_u32(b, HEADER_ASSET_COUNT, h.asset_count - 1),
        PackError::BadIndex {
            asset: 3,
            fault: IndexFault::TrailingBytes
        }
    );
    assert_rejected!(
        |b| put_u32(b, HEADER_ASSET_COUNT, 0),
        PackError::BadIndex {
            asset: 0,
            fault: IndexFault::TrailingBytes
        }
    );

    for offset in [0, HEADER_LEN as u64 - 1, u64::MAX, u64::MAX - 100] {
        assert_rejected!(
            |b| put_u64(b, HEADER_CHUNK_TABLE_OFFSET, offset),
            PackError::TableOutOfRange {
                table: Table::Chunks,
                ..
            }
        );
    }
    assert_rejected!(
        |b| put_u64(b, HEADER_CHUNK_TABLE_OFFSET, h.chunk_table_offset + 8),
        PackError::TableOutOfRange {
            table: Table::Assets,
            ..
        }
    );

    for offset in [
        0,
        h.asset_table_offset - 1,
        h.asset_table_offset + 64,
        h.file_len,
        u64::MAX,
    ] {
        assert_rejected!(
            |b| put_u64(b, HEADER_ASSET_TABLE_OFFSET, offset),
            PackError::TableOutOfRange {
                table: Table::Assets,
                ..
            }
        );
    }
    for len in [h.asset_table_len + 64, h.file_len, u64::MAX] {
        assert_rejected!(
            |b| put_u64(b, HEADER_ASSET_TABLE_LEN, len),
            PackError::TableOutOfRange {
                table: Table::Assets,
                ..
            }
        );
    }
    assert_rejected!(
        |b| put_u64(b, HEADER_ASSET_TABLE_LEN, h.asset_table_len - 1),
        PackError::TableHashMismatch
    );
    assert_rejected!(
        |b| put_u64(b, HEADER_ASSET_TABLE_LEN, 0),
        PackError::TableHashMismatch
    );

    assert_rejected!(
        |b| put_u64(b, HEADER_DATA_OFFSET, 0),
        PackError::TableOutOfRange {
            table: Table::Chunks,
            ..
        }
    );
    assert_rejected!(
        |b| put_u64(b, HEADER_DATA_OFFSET, h.data_offset - 64),
        PackError::TableOutOfRange {
            table: Table::Assets,
            ..
        }
    );
    for offset in [h.data_offset + 1, h.file_len + 64, u64::MAX, !63u64] {
        assert_rejected!(
            |b| put_u64(b, HEADER_DATA_OFFSET, offset),
            PackError::BadDataOffset { .. }
        );
    }
    // Chunk data said to start after where the first chunk is.
    assert_rejected!(
        |b| put_u64(b, HEADER_DATA_OFFSET, h.data_offset + 64),
        PackError::ChunkOutOfRange { chunk: 0, .. }
    );

    for len in [h.file_len + 1, u64::MAX] {
        assert_rejected!(|b| put_u64(b, HEADER_FILE_LEN, len), PackError::Truncated { needed, .. } if needed == len);
    }
    for len in [0, h.file_len - 1] {
        assert_rejected!(|b| put_u64(b, HEADER_FILE_LEN, len), PackError::TrailingData { declared, .. } if declared == len);
    }

    // The table hash itself, with the header hash made to agree.
    let mut bytes = base.clone();
    bytes[HEADER_TABLE_HASH + 5] ^= 4;
    reseal_header(&mut bytes);
    assert!(matches!(
        exercise(&bytes),
        Err(PackError::TableHashMismatch)
    ));
    // And the header hash, which nothing can make agree.
    let mut bytes = base.clone();
    bytes[HEADER_HASH + 31] ^= 0x80;
    assert!(matches!(
        exercise(&bytes),
        Err(PackError::HeaderHashMismatch)
    ));
}

/// Hostile damage to each field of chunk table entries: one stored chunk
/// and one compressed chunk, neither the first nor the last.
#[test]
fn chunk_fields_resealed() {
    let base = base_pack();
    let h = header_of(&base);
    let chunks = Pack::from_bytes(&base).unwrap().chunks().to_vec();
    let middle = 1..chunks.len() - 1;
    let raw = middle
        .clone()
        .find(|&i| chunks[i].codec == threers_cook::Codec::Raw)
        .expect("a stored chunk");
    let lz = middle
        .clone()
        .find(|&i| chunks[i].codec == threers_cook::Codec::Lz)
        .expect("a compressed chunk");

    for i in [raw, lz] {
        let entry = h.chunk_table_offset as usize + i * CHUNK_ENTRY_LEN;
        let chunk = i as u32;
        let c = chunks[i];
        let is_raw = i == raw;

        // Its name: a copy of its neighbour's breaks the order; anything
        // else that keeps the order no longer matches the bytes.
        assert_rejected!(|b| b.copy_within(entry - CHUNK_ENTRY_LEN..entry - CHUNK_ENTRY_LEN + 32, entry), PackError::ChunksOutOfOrder { chunk: n } if n == chunk);
        assert_rejected!(|b| b[entry + CHUNK_HASH] = 0xff, PackError::ChunksOutOfOrder { chunk: n } if n == chunk + 1);
        assert_rejected!(|b| b[entry + CHUNK_HASH] = 0x00, PackError::ChunksOutOfOrder { chunk: n } if n == chunk);
        assert_rejected!(|b| b[entry + CHUNK_HASH + 31] ^= 1, PackError::ChunkHashMismatch { chunk: n } if n == chunk);

        assert_rejected!(|b| put_u64(b, entry + CHUNK_OFFSET, c.offset + 1), PackError::ChunkMisaligned { chunk: n, .. } if n == chunk);
        for offset in [
            0,
            h.data_offset - 64,
            chunks[i - 1].offset,
            h.file_len & !63,
            1 << 40,
            !63u64,
        ] {
            assert_rejected!(|b| put_u64(b, entry + CHUNK_OFFSET, offset), PackError::ChunkOutOfRange { chunk: n, .. } if n == chunk);
        }
        // Shifted one alignment step later it either runs into the next
        // chunk or reads the wrong bytes.
        assert_rejected!(
            |b| put_u64(b, entry + CHUNK_OFFSET, c.offset + 64),
            PackError::ChunkOutOfRange { .. }
                | PackError::ChunkHashMismatch { .. }
                | PackError::Decompress { .. }
                | PackError::NonZeroPadding { .. }
        );

        for stored_len in [0, c.raw_len + 1, MAX_CHUNK_LEN + 1, u32::MAX] {
            if !(is_raw && stored_len == c.raw_len) {
                assert_rejected!(|b| put_u32(b, entry + CHUNK_STORED_LEN, stored_len), PackError::BadChunkLength { chunk: n, .. } if n == chunk);
            }
        }
        if is_raw {
            for stored_len in [c.stored_len - 1, c.stored_len + 1] {
                assert_rejected!(|b| put_u32(b, entry + CHUNK_STORED_LEN, stored_len), PackError::BadChunkLength { chunk: n, .. } if n == chunk);
            }
        } else {
            // A compressed stream one byte short or one byte long (into the
            // padding, or into the next chunk) does not decode.
            assert_rejected!(|b| put_u32(b, entry + CHUNK_STORED_LEN, c.stored_len - 1), PackError::Decompress { chunk: n, .. } if n == chunk);
            assert_rejected!(
                |b| put_u32(b, entry + CHUNK_STORED_LEN, c.stored_len + 1),
                PackError::Decompress { .. } | PackError::ChunkOutOfRange { .. }
            );
            // As long as the lengths allow: into the padding and whatever
            // chunks follow.
            assert_rejected!(
                |b| put_u32(b, entry + CHUNK_STORED_LEN, c.raw_len - 1),
                PackError::Decompress { .. } | PackError::ChunkOutOfRange { .. }
            );
        }

        for raw_len in [0, MAX_CHUNK_LEN + 1, u32::MAX] {
            assert_rejected!(|b| put_u32(b, entry + CHUNK_RAW_LEN, raw_len), PackError::BadChunkLength { chunk: n, .. } if n == chunk);
        }
        if is_raw {
            assert_rejected!(|b| put_u32(b, entry + CHUNK_RAW_LEN, c.raw_len + 1), PackError::BadChunkLength { chunk: n, .. } if n == chunk);
        } else {
            // More than the codec could ever get out of that many bytes.
            assert_rejected!(|b| put_u32(b, entry + CHUNK_RAW_LEN, c.stored_len * 255 + 1), PackError::BadChunkLength { chunk: n, .. } if n == chunk);
            // Possible lengths, but the assets using the chunk no longer add up.
            for raw_len in [c.raw_len + 1, c.raw_len - 1, c.stored_len * 255] {
                assert_rejected!(
                    |b| put_u32(b, entry + CHUNK_RAW_LEN, raw_len),
                    PackError::BadIndex {
                        fault: IndexFault::LengthMismatch,
                        ..
                    }
                );
            }
        }

        for codec in [2, 255, u32::MAX] {
            assert_rejected!(|b| put_u32(b, entry + CHUNK_CODEC, codec), PackError::UnknownCodec { chunk: n, codec: k } if n == chunk && k == codec);
        }
        // The other codec: the lengths rule it out.
        assert_rejected!(|b| put_u32(b, entry + CHUNK_CODEC, is_raw as u32), PackError::BadChunkLength { chunk: n, .. } if n == chunk);
        assert_rejected!(|b| put_u32(b, entry + CHUNK_RESERVED, 1), PackError::ReservedNotZero { chunk: n } if n == chunk);
    }
}

/// A compressed chunk whose declared size lies, with the asset's length
/// adjusted so that the tables agree with each other: only decoding the
/// chunk can find it out, and does.
#[test]
fn a_decompressed_size_that_lies_is_caught_when_decoding() {
    let base = base_pack();
    let h = header_of(&base);
    let layout = index_layout(&base, &h);
    let c = &layout[2];
    assert_eq!((c.path.as_str(), c.chunk_count), ("c", 2));
    let chunk = get_u32(&base, c.chunks_at + 4); // its second chunk: 44 bytes, used once
    let entry = h.chunk_table_offset as usize + chunk as usize * CHUNK_ENTRY_LEN;
    assert_eq!(get_u32(&base, entry + CHUNK_CODEC), 1);
    assert_eq!(get_u32(&base, entry + CHUNK_RAW_LEN), 44);

    for (claimed, expected) in [
        (
            45u32,
            CodecError::TooShort {
                expected: 45,
                actual: 44,
            },
        ),
        (
            200,
            CodecError::TooShort {
                expected: 200,
                actual: 44,
            },
        ),
        (43, CodecError::TooLong { expected: 43 }),
    ] {
        let bytes = resealed(|b| {
            put_u32(b, entry + CHUNK_RAW_LEN, claimed);
            put_u64(b, c.len_at, 256 + u64::from(claimed));
        });
        let mut pack = Pack::from_bytes(&bytes).expect("the tables are consistent");
        assert_eq!(pack.asset("c").unwrap().len, 256 + u64::from(claimed));
        for result in [
            pack.read("c").map(drop),
            pack.verify(),
            pack.read_chunk(chunk).unwrap().map(drop),
        ] {
            assert!(
                matches!(result, Err(PackError::Decompress { chunk: n, source }) if n == chunk && source == expected),
                "{result:?}"
            );
        }
        // The stream gives the first, honest chunk, then the error, then
        // nothing but the fact that it failed.
        let mut stream = pack.stream("c").unwrap();
        assert_eq!(stream.next_chunk().unwrap().map(<[u8]>::len), Some(256));
        assert!(matches!(
            stream.next_chunk(),
            Err(PackError::Decompress { .. })
        ));
        assert!(matches!(
            stream.next_chunk(),
            Err(PackError::StreamFailed { .. })
        ));
        // Through io::Read the same failure is an io::Error carrying it.
        let mut sink = Vec::new();
        let error =
            std::io::Read::read_to_end(&mut pack.stream("c").unwrap(), &mut sink).unwrap_err();
        assert_eq!(sink.len(), 256);
        assert!(matches!(
            error.get_ref().and_then(|e| e.downcast_ref()),
            Some(PackError::Decompress { .. })
        ));
        assert_eq!(
            pack.read("d").unwrap().len(),
            100,
            "other assets are unaffected"
        );
    }
}

/// Hostile damage to each field of asset index entries.
#[test]
fn asset_fields_resealed() {
    let base = base_pack();
    let h = header_of(&base);
    let layout: Vec<AssetAt> = index_layout(&base, &h);
    let [a, b, c, d] = &layout[..] else {
        panic!("four assets")
    };
    assert_eq!(
        (a.dep_count, b.dep_count, c.dep_count, d.dep_count),
        (2, 1, 0, 0)
    );
    assert_eq!(
        (
            get_u32(&base, a.deps_at),
            get_u32(&base, a.deps_at + 4),
            get_u32(&base, b.deps_at)
        ),
        (1, 2, 2)
    );
    use IndexFault::*;

    assert_rejected!(
        |x| x[a.path_len_at..a.path_len_at + 2].fill(0),
        PackError::BadIndex {
            asset: 0,
            fault: EmptyPath
        }
    );
    assert_rejected!(
        |x| x[c.path_len_at..c.path_len_at + 2].copy_from_slice(&4097u16.to_le_bytes()),
        PackError::BadIndex {
            asset: 2,
            fault: PathTooLong
        }
    );
    assert_rejected!(
        |x| x[d.path_len_at..d.path_len_at + 2].copy_from_slice(&4096u16.to_le_bytes()),
        PackError::BadIndex {
            asset: 3,
            fault: Truncated
        }
    );
    assert_rejected!(
        |x| x[b.path_at] = 0xff,
        PackError::BadIndex {
            asset: 1,
            fault: PathNotUtf8
        }
    );
    // The same path twice, and a path sorting before the one ahead of it.
    assert_rejected!(
        |x| x[b.path_at] = b'a',
        PackError::BadIndex {
            asset: 1,
            fault: PathsOutOfOrder
        }
    );
    assert_rejected!(
        |x| x[d.path_at] = b'B',
        PackError::BadIndex {
            asset: 3,
            fault: PathsOutOfOrder
        }
    );

    // The content hash is found out when the asset is read.
    assert_rejected!(|x| x[a.hash_at + 7] ^= 2, PackError::AssetHashMismatch { path } if path == "a");
    assert_rejected!(|x| x[c.hash_at] ^= 0x80, PackError::AssetHashMismatch { path } if path == "c");

    for len in [0, 599, 601, u64::MAX] {
        assert_rejected!(
            |x| put_u64(x, a.len_at, len),
            PackError::BadIndex {
                asset: 0,
                fault: LengthMismatch
            }
        );
    }

    assert_rejected!(
        |x| put_u32(x, a.chunk_count_at, u32::MAX),
        PackError::BadIndex {
            asset: 0,
            fault: Truncated
        }
    );
    assert_rejected!(
        |x| put_u32(x, a.dep_count_at, u32::MAX),
        PackError::BadIndex {
            asset: 0,
            fault: Truncated
        }
    );
    assert_rejected!(
        |x| put_u32(x, d.chunk_count_at, 2),
        PackError::BadIndex {
            asset: 3,
            fault: Truncated
        }
    );
    assert_rejected!(
        |x| put_u32(x, d.dep_count_at, 1),
        PackError::BadIndex {
            asset: 3,
            fault: Truncated
        }
    );
    // Counts that still fit shift the entries after them, and what is then
    // read as an entry is not one.
    for (at, count) in [
        (a.chunk_count_at, 2),
        (a.chunk_count_at, 4),
        (a.dep_count_at, 1),
        (a.dep_count_at, 3),
        (c.chunk_count_at, 1),
    ] {
        assert_rejected!(|x| put_u32(x, at, count), PackError::BadIndex { .. });
    }

    for number in [h.chunk_count, u32::MAX] {
        assert_rejected!(
            |x| put_u32(x, a.chunks_at + 4, number),
            PackError::BadIndex {
                asset: 0,
                fault: ChunkOutOfRange
            }
        );
    }
    // Two of its chunks swapped: both real, both the same length, so only
    // the asset's own hash can tell.
    let (first, second) = (get_u32(&base, a.chunks_at), get_u32(&base, a.chunks_at + 4));
    assert_rejected!(
        |x| {
            put_u32(x, a.chunks_at, second);
            put_u32(x, a.chunks_at + 4, first);
        },
        PackError::AssetHashMismatch { path } if path == "a"
    );
    // A chunk of another length in its place.
    let short = get_u32(&base, a.chunks_at + 8);
    assert_rejected!(
        |x| put_u32(x, a.chunks_at, short),
        PackError::BadIndex {
            asset: 0,
            fault: LengthMismatch
        }
    );

    for number in [h.asset_count, u32::MAX] {
        assert_rejected!(
            |x| put_u32(x, a.deps_at + 4, number),
            PackError::BadIndex {
                asset: 0,
                fault: DependencyOutOfRange
            }
        );
    }
    assert_rejected!(
        |x| put_u32(x, a.deps_at, 0),
        PackError::BadIndex {
            asset: 0,
            fault: SelfDependency
        }
    );
    assert_rejected!(
        |x| put_u32(x, b.deps_at, 1),
        PackError::BadIndex {
            asset: 1,
            fault: SelfDependency
        }
    );
    assert_rejected!(
        |x| put_u32(x, a.deps_at, 2),
        PackError::BadIndex {
            asset: 0,
            fault: DependenciesOutOfOrder
        }
    ); // 2, 2
    assert_rejected!(
        |x| put_u32(x, a.deps_at, 3),
        PackError::BadIndex {
            asset: 0,
            fault: DependenciesOutOfOrder
        }
    ); // 3, 2
       // b made to depend on a, which depends on b.
    assert_rejected!(|x| put_u32(x, b.deps_at, 0), PackError::DependencyCycle { cycle } if cycle == ["a", "b"]);

    // Bytes after the last entry.
    let mut bytes = base.clone();
    let end = (h.asset_table_offset + h.asset_table_len) as usize;
    assert!(
        end < h.data_offset as usize,
        "the test needs a byte of padding to claim"
    );
    bytes[end] = 1;
    put_u64(&mut bytes, HEADER_ASSET_TABLE_LEN, h.asset_table_len + 1);
    let mut claimed = h;
    claimed.asset_table_len += 1;
    reseal(&mut bytes, &claimed);
    assert!(matches!(
        exercise(&bytes),
        Err(PackError::BadIndex {
            asset: 4,
            fault: TrailingBytes
        })
    ));
}
