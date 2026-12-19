//! Packs written here by hand from the layout in the format documentation,
//! with none of the crate's writer: honest ones the reader must read back,
//! and dishonest ones no writer would produce. Then every numeric field of
//! a real pack set to every value that could matter, alone and in pairs,
//! with the hashes made to match: the reader must refuse the pack or give
//! back exactly the bytes that went in.

mod common;

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Cursor, Read, Seek, SeekFrom};
use std::rc::Rc;

use common::{
    get_u32, header_of, index_layout, put_u32, put_u64, random_bytes, reseal, reseal_header,
    LIMITS, NONE,
};
use threers_cook::format::*;
use threers_cook::{
    codec, CookCache, Hash256, Header, IndexFault, Limits, Pack, PackBuilder, PackConfig,
    PackError, Sha256,
};
use threers_math::Rng;

/// A chunk as a hand-written pack stores it.
struct Piece {
    hash: Hash256,
    raw_len: u32,
    codec: u32,
    stored: Vec<u8>,
}

impl Piece {
    fn raw(bytes: &[u8]) -> Self {
        Self {
            hash: Hash256::of(bytes),
            raw_len: bytes.len() as u32,
            codec: 0,
            stored: bytes.to_vec(),
        }
    }

    fn compressed(bytes: &[u8]) -> Self {
        Self {
            codec: 1,
            stored: codec::compress(bytes),
            ..Self::raw(bytes)
        }
    }
}

/// An asset index entry as a hand-written pack states it.
struct Entry {
    path: String,
    hash: Hash256,
    len: u64,
    chunks: Vec<u32>,
    deps: Vec<u32>,
}

impl Entry {
    /// An asset of no bytes.
    fn empty(path: &str, deps: Vec<u32>) -> Self {
        Self {
            path: path.to_owned(),
            hash: Hash256::of(b""),
            len: 0,
            chunks: Vec::new(),
            deps,
        }
    }
}

/// Writes a pack byte by byte as the format documentation lays it out. The
/// pieces and entries go in as given: putting them in order, or not, is
/// the caller's business.
fn craft(alignment: usize, pieces: &[Piece], entries: &[Entry]) -> Vec<u8> {
    let align = |n: usize| n.div_ceil(alignment) * alignment;
    let mut index = Vec::new();
    for entry in entries {
        index.extend_from_slice(&(entry.path.len() as u16).to_le_bytes());
        index.extend_from_slice(entry.path.as_bytes());
        index.extend_from_slice(&[0; 32]);
        index.extend_from_slice(&entry.hash.0);
        index.extend_from_slice(&entry.len.to_le_bytes());
        index.extend_from_slice(&(entry.chunks.len() as u32).to_le_bytes());
        index.extend_from_slice(&(entry.deps.len() as u32).to_le_bytes());
        for number in entry.chunks.iter().chain(&entry.deps) {
            index.extend_from_slice(&number.to_le_bytes());
        }
    }
    let table_at = 128;
    let index_at = table_at + 56 * pieces.len();
    let data_at = align(index_at + index.len());
    let mut table = Vec::new();
    let mut file_len = data_at;
    for piece in pieces {
        let at = align(file_len);
        table.extend_from_slice(&piece.hash.0);
        table.extend_from_slice(&(at as u64).to_le_bytes());
        table.extend_from_slice(&(piece.stored.len() as u32).to_le_bytes());
        table.extend_from_slice(&piece.raw_len.to_le_bytes());
        table.extend_from_slice(&piece.codec.to_le_bytes());
        table.extend_from_slice(&[0; 4]);
        file_len = at + piece.stored.len();
    }
    let mut tables = Sha256::new();
    tables.update(&table);
    tables.update(&index);

    let mut out = b"3RSCOOK\0".to_vec();
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&(alignment as u32).to_le_bytes());
    out.extend_from_slice(&(pieces.len() as u32).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u32).to_le_bytes());
    out.extend_from_slice(&(table_at as u64).to_le_bytes());
    out.extend_from_slice(&(index_at as u64).to_le_bytes());
    out.extend_from_slice(&(index.len() as u64).to_le_bytes());
    out.extend_from_slice(&(data_at as u64).to_le_bytes());
    out.extend_from_slice(&(file_len as u64).to_le_bytes());
    out.extend_from_slice(&tables.finish().0);
    let header_hash = Hash256::of(&out);
    out.extend_from_slice(&header_hash.0);
    assert_eq!(out.len(), 128);
    out.extend_from_slice(&table);
    out.extend_from_slice(&index);
    out.resize(data_at, 0);
    for piece in pieces {
        out.resize(align(out.len()), 0);
        out.extend_from_slice(&piece.stored);
    }
    assert_eq!(out.len(), file_len);
    out
}

/// A pack written by hand reads back, and the crate's writer, given the
/// same assets, produces the very same file: the documentation, the writer
/// and the reader all describe one format.
#[test]
fn a_pack_written_by_hand_is_the_pack_the_writer_writes() {
    let mut rng = Rng::new(911);
    let noise = random_bytes(&mut rng, 100);
    let text = b"over and over and over and over and over and over and over and over and over and over and over and over".to_vec();
    let cut = text.len();
    for alignment in [1usize, 8, 4096] {
        // "pair" is the two chunks end to end twice over; "solo" is the
        // text chunk alone and depends on nothing; "pair" depends on it.
        let mut pieces = vec![Piece::raw(&noise), Piece::compressed(&text)];
        assert!(pieces[1].stored.len() < text.len());
        pieces.sort_by_key(|piece| piece.hash);
        let noise_at = pieces.iter().position(|piece| piece.codec == 0).unwrap() as u32;
        let text_at = 1 - noise_at;
        // The writer below cuts at the text's length, so "pair" is that
        // one chunk named twice and the shorter noise is a chunk by itself.
        let mut pair = text.clone();
        pair.extend_from_slice(&text);
        let entries = [
            Entry {
                path: "pair".into(),
                hash: Hash256::of(&pair),
                len: 2 * cut as u64,
                chunks: vec![text_at, text_at],
                deps: vec![1, 2],
            },
            Entry {
                path: "solo".into(),
                hash: Hash256::of(&text),
                len: cut as u64,
                chunks: vec![text_at],
                deps: Vec::new(),
            },
            Entry {
                path: "tail".into(),
                hash: Hash256::of(&noise),
                len: 100,
                chunks: vec![noise_at],
                deps: vec![1],
            },
        ];
        let bytes = craft(alignment, &pieces, &entries);

        let mut pack = Pack::from_bytes(&bytes).unwrap();
        pack.verify().unwrap();
        assert_eq!(pack.read("pair").unwrap(), pair);
        assert_eq!(pack.read("solo").unwrap(), text);
        assert_eq!(pack.read("tail").unwrap(), noise);
        assert_eq!(pack.closure("pair").unwrap(), ["solo", "tail", "pair"]);
        assert_eq!(pack.dependencies("tail").unwrap(), ["solo"]);

        let mut builder = PackBuilder::new(PackConfig {
            alignment: alignment as u32,
            chunk_len: cut as u32,
            compress: true,
        });
        builder
            .add("tail", Hash256::default(), noise.clone(), ["solo"])
            .unwrap();
        builder
            .add("pair", Hash256::default(), pair.clone(), ["tail", "solo"])
            .unwrap();
        builder
            .add("solo", Hash256::default(), text.clone(), NONE)
            .unwrap();
        assert!(builder.build().unwrap() == bytes, "alignment {alignment}");
    }
}

/// Under half a megabyte of pack whose three thousand assets each name one
/// compressed chunk of zeros sixteen times: a mebibyte apiece, so each is
/// within the limit on one asset, and three gibibytes between them. Work
/// over the whole pack is refused on the total before anything is read:
/// verifying would hash all of it, and a cache would hold all of it.
#[test]
fn many_assets_each_within_the_limit() {
    let zeros = vec![0u8; 64 * 1024];
    let one = {
        let mut whole = Sha256::new();
        for _ in 0..16 {
            whole.update(&zeros);
        }
        whole.finish()
    };
    let entries: Vec<Entry> = (0..3000)
        .map(|n| Entry {
            path: format!("{n:04}"),
            hash: one,
            len: 1 << 20,
            chunks: vec![0; 16],
            deps: Vec::new(),
        })
        .collect();
    let bytes = craft(64, &[Piece::compressed(&zeros)], &entries);
    assert!(bytes.len() < 500_000, "{} bytes", bytes.len());

    let mut pack = Pack::open_with(Cursor::new(&bytes[..]), LIMITS).unwrap();
    assert_eq!(pack.total_len(), 3000 << 20);
    // The pack is honest, as far as it goes: any one asset reads.
    assert!(pack.read("1234").unwrap().iter().all(|&byte| byte == 0));
    assert!(matches!(
        pack.verify(),
        Err(PackError::TotalTooLarge { len, limit }) if len == 3000 << 20 && limit == LIMITS.max_verify_len
    ));
    assert!(matches!(
        CookCache::from_pack(&mut pack),
        Err(PackError::TotalTooLarge { len, limit }) if len == 3000 << 20 && limit == LIMITS.max_closure_len
    ));
    // Under limits that allow the total, the same calls go through. (Three
    // assets, to keep the test short.)
    let bytes = craft(64, &[Piece::compressed(&zeros)], &entries[..3]);
    let roomy = Limits {
        max_closure_len: 3 << 20,
        max_verify_len: 3 << 20,
        ..LIMITS
    };
    let mut pack = Pack::open_with(Cursor::new(&bytes[..]), roomy).unwrap();
    pack.verify().unwrap();
    assert_eq!(
        CookCache::from_pack(&mut pack).unwrap().len(),
        1,
        "all share the zero key"
    );
}

/// Verifying holds one chunk at a time, so an asset too long to read whole
/// can still be verified, and a flipped byte in it is still found.
#[test]
fn verify_reaches_an_asset_too_long_to_read_whole() {
    let mut rng = Rng::new(912);
    let mut builder = PackBuilder::new(PackConfig {
        alignment: 1,
        chunk_len: 4096,
        compress: false,
    });
    let long = random_bytes(&mut rng, 3 << 20);
    builder.add("long", Hash256::default(), long, NONE).unwrap();
    let mut bytes = builder.build().unwrap();
    let mut pack = Pack::open_with(Cursor::new(&bytes[..]), LIMITS).unwrap();
    assert!(matches!(
        pack.read("long"),
        Err(PackError::AssetTooLarge { .. })
    ));
    pack.verify().unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    let mut pack = Pack::open_with(Cursor::new(&bytes[..]), LIMITS).unwrap();
    assert!(matches!(
        pack.verify(),
        Err(PackError::ChunkHashMismatch { .. })
    ));
}

/// Which nodes each node reaches by one or more steps, by Warshall's
/// algorithm: the plainest way there is to say what a cycle is (a node
/// that reaches itself) and what a closure is.
fn reach(deps: &[Vec<u32>]) -> Vec<Vec<bool>> {
    let n = deps.len();
    let mut reach = vec![vec![false; n]; n];
    for (node, list) in deps.iter().enumerate() {
        for &dep in list {
            reach[node][dep as usize] = true;
        }
    }
    for k in 0..n {
        for i in 0..n {
            for j in 0..n {
                if reach[i][k] && reach[k][j] {
                    reach[i][j] = true;
                }
            }
        }
    }
    reach
}

/// Random dependency graphs written straight into an index, rings and all.
/// With a ring the pack does not open, and the error names a real one:
/// each path depends on the next and the last on the first. Without, every
/// asset's closure is exactly what it reaches, dependencies first.
#[test]
fn dependency_rings_in_a_hand_written_index() {
    let mut rng = Rng::new(913);
    let (mut rings, mut sound) = (0, 0);
    for _ in 0..600 {
        let n = 2 + rng.below(7);
        let deps: Vec<Vec<u32>> = (0..n)
            .map(|node| {
                (0..n)
                    .filter(|&dep| dep != node && rng.below(n + 2) == 0)
                    .map(|dep| dep as u32)
                    .collect()
            })
            .collect();
        let name = |node: usize| format!("asset-{node}");
        let entries: Vec<Entry> = (0..n)
            .map(|node| Entry::empty(&name(node), deps[node].clone()))
            .collect();
        let bytes = craft(16, &[], &entries);
        let reach = reach(&deps);
        let cyclic = (0..n).any(|node| reach[node][node]);
        match Pack::from_bytes(&bytes) {
            Err(PackError::DependencyCycle { cycle }) => {
                assert!(cyclic, "{deps:?} has no ring, yet {cycle:?}");
                let numbers: Vec<usize> = cycle
                    .iter()
                    .map(|path| (0..n).find(|&node| name(node) == *path).unwrap())
                    .collect();
                assert!(!numbers.is_empty());
                assert_eq!(
                    numbers.iter().collect::<BTreeSet<_>>().len(),
                    numbers.len(),
                    "{cycle:?} repeats"
                );
                for (at, &node) in numbers.iter().enumerate() {
                    let next = numbers[(at + 1) % numbers.len()];
                    assert!(deps[node].contains(&(next as u32)), "{cycle:?} in {deps:?}");
                }
                rings += 1;
            }
            Ok(mut pack) => {
                assert!(!cyclic, "{deps:?} has a ring");
                for (node, reaches) in reach.iter().enumerate() {
                    let closure: Vec<String> = pack
                        .closure(&name(node))
                        .unwrap()
                        .into_iter()
                        .map(str::to_owned)
                        .collect();
                    let expected: BTreeSet<String> = (0..n)
                        .filter(|&other| other == node || reaches[other])
                        .map(name)
                        .collect();
                    assert_eq!(closure.iter().cloned().collect::<BTreeSet<_>>(), expected);
                    assert_eq!(closure.len(), expected.len(), "each once");
                    assert_eq!(closure.last(), Some(&name(node)));
                    for (at, path) in closure.iter().enumerate() {
                        let number = (0..n).find(|&other| name(other) == *path).unwrap();
                        for &dep in &deps[number] {
                            let dep_at = closure
                                .iter()
                                .position(|p| *p == name(dep as usize))
                                .unwrap();
                            assert!(dep_at < at, "{closure:?} in {deps:?}");
                        }
                    }
                    let read = pack.read_with_dependencies(&name(node)).unwrap();
                    assert_eq!(
                        read.into_iter().map(|(path, _)| path).collect::<Vec<_>>(),
                        closure
                    );
                }
                pack.verify().unwrap();
                sound += 1;
            }
            Err(other) => panic!("{deps:?}: {other:?}"),
        }
    }
    assert!(rings > 100 && sound > 100, "{rings} rings, {sound} sound");
    // One asset naming itself is its own error.
    let bytes = craft(16, &[], &[Entry::empty("me", vec![0])]);
    assert!(matches!(
        Pack::from_bytes(&bytes),
        Err(PackError::BadIndex {
            asset: 0,
            fault: IndexFault::SelfDependency
        })
    ));
}

/// Chunk tables no writer writes.
#[test]
fn chunk_tables_that_lie() {
    let zeros = vec![0u8; 5000];
    let honest = Piece::compressed(&zeros);
    let stored = honest.stored.len() as u32;
    let asset = |len: u64| Entry {
        path: "z".into(),
        hash: Hash256::of(&zeros),
        len,
        chunks: vec![0],
        deps: Vec::new(),
    };
    let with_raw_len = |raw_len: u32| {
        let piece = Piece {
            raw_len,
            ..Piece::compressed(&zeros)
        };
        craft(64, &[piece], &[asset(u64::from(raw_len))])
    };
    assert_eq!(
        Pack::from_bytes(&with_raw_len(5000))
            .unwrap()
            .read("z")
            .unwrap(),
        zeros
    );

    // More than the stored bytes could ever decode to: refused on opening,
    // from the table alone.
    assert!(matches!(
        Pack::from_bytes(&with_raw_len(stored * 255 + 1)),
        Err(PackError::BadChunkLength { chunk: 0, .. })
    ));
    // As much as they conceivably could: opens, and the lie comes out when
    // the chunk is decoded, with the output never past what was declared.
    for raw_len in [4999, 5001, stored * 255] {
        let bytes = with_raw_len(raw_len);
        let mut pack = Pack::from_bytes(&bytes).unwrap();
        assert!(
            matches!(pack.read("z"), Err(PackError::Decompress { chunk: 0, .. })),
            "{raw_len}"
        );
        assert!(matches!(
            pack.read_chunk(0),
            Some(Err(PackError::Decompress { .. }))
        ));
        assert!(matches!(pack.verify(), Err(PackError::Decompress { .. })));
        let mut stream = pack.stream("z").unwrap();
        assert!(matches!(
            stream.next_chunk(),
            Err(PackError::Decompress { .. })
        ));
        assert!(matches!(
            stream.next_chunk(),
            Err(PackError::StreamFailed { .. })
        ));
    }
    // "Compressed" to the same size or larger is not something the writer
    // does, and a stored chunk is exactly as long as it is.
    for (codec, stored_len) in [(1u32, 5000usize), (1, 5001), (0, 4999), (0, 5001), (0, 0)] {
        let piece = Piece {
            hash: Hash256::of(&zeros),
            raw_len: 5000,
            codec,
            stored: vec![0; stored_len],
        };
        let bytes = craft(64, &[piece], &[asset(5000)]);
        assert!(
            matches!(
                Pack::from_bytes(&bytes),
                Err(PackError::BadChunkLength { .. })
            ),
            "codec {codec}, {stored_len} stored"
        );
    }
    // A chunk of nothing, and one a byte over the format's sixteen mebibytes
    // (declared only: the file holds a few bytes).
    for raw_len in [0, MAX_CHUNK_LEN + 1] {
        assert!(matches!(
            Pack::from_bytes(&with_raw_len(raw_len)),
            Err(PackError::BadChunkLength { .. })
        ));
    }

    // Two chunks, the second made to start where the first does, then one
    // byte before the first ends, then before the data region.
    let mut pieces = vec![
        Piece::raw(b"first chunk....."),
        Piece::raw(b"second chunk...."),
    ];
    pieces.sort_by_key(|piece| piece.hash);
    let bytes = craft(1, &pieces, &[]);
    let header = header_of(&bytes);
    let second = HEADER_LEN + CHUNK_ENTRY_LEN + CHUNK_OFFSET;
    for offset in [
        header.data_offset,
        header.data_offset + 15,
        header.data_offset - 1,
        0,
        header.file_len - 15,
        u64::MAX,
        u64::MAX - 15,
    ] {
        let mut bytes = bytes.clone();
        put_u64(&mut bytes, second, offset);
        reseal(&mut bytes, &header);
        assert!(
            matches!(
                Pack::from_bytes(&bytes),
                Err(PackError::ChunkOutOfRange { chunk: 1, .. })
            ),
            "offset {offset}"
        );
    }
    // The same two chunks in the wrong order, and one listed twice.
    pieces.swap(0, 1);
    assert!(matches!(
        Pack::from_bytes(&craft(1, &pieces, &[])),
        Err(PackError::ChunksOutOfOrder { chunk: 1 })
    ));
    let twice = [Piece::raw(b"twice"), Piece::raw(b"twice")];
    assert!(matches!(
        Pack::from_bytes(&craft(1, &twice, &[])),
        Err(PackError::ChunksOutOfOrder { chunk: 1 })
    ));
}

/// The assets of the pack the field tests below damage, and the pack.
fn subject() -> (BTreeMap<String, Vec<u8>>, Vec<u8>) {
    let mut rng = Rng::new(914);
    let mut assets = BTreeMap::new();
    assets.insert("a".to_owned(), random_bytes(&mut rng, 250));
    assets.insert("b".to_owned(), vec![0; 330]);
    assets.insert(
        "c".to_owned(),
        b"said and said again; "
            .iter()
            .copied()
            .cycle()
            .take(120)
            .collect(),
    );
    assets.insert("d".to_owned(), random_bytes(&mut rng, 100));
    assets.insert("e".to_owned(), Vec::new());
    let mut builder = PackBuilder::new(PackConfig {
        alignment: 16,
        chunk_len: 100,
        compress: true,
    });
    for (path, bytes) in &assets {
        let deps: &[&str] = match path.as_str() {
            "a" => &["b", "c"],
            "b" => &["c", "e"],
            _ => &[],
        };
        builder
            .add(
                path,
                Hash256::of(path.as_bytes()),
                bytes.clone(),
                deps.iter().copied(),
            )
            .unwrap();
    }
    (assets, builder.build().unwrap())
}

/// Opens, verifies and reads every asset every way. Whatever the reader
/// hands back under a path must be the bytes that were packed under it;
/// if the pack verifies, everything in it must read. Returns whether the
/// pack was accepted whole.
fn refused_or_faithful(bytes: &[u8], assets: &BTreeMap<String, Vec<u8>>) -> bool {
    let Ok(mut pack) = Pack::open_with(Cursor::new(bytes), LIMITS) else {
        return false;
    };
    let verified = pack.verify().is_ok();
    let paths: Vec<String> = pack.paths().map(str::to_owned).collect();
    let mut all_read = true;
    for path in &paths {
        let original = assets.get(path);
        match pack.read(path) {
            Ok(read) => assert_eq!(
                Some(&read),
                original,
                "{path:?} read back as something else"
            ),
            Err(_) => all_read = false,
        }
        if let Ok(read) = pack.read_with_dependencies(path) {
            for (path, bytes) in &read {
                assert_eq!(Some(bytes), assets.get(path));
            }
        }
        let mut streamed = Vec::new();
        if pack
            .stream(path)
            .unwrap()
            .read_to_end(&mut streamed)
            .is_ok()
        {
            assert_eq!(Some(&streamed), original);
        }
        pack.closure(path).unwrap();
    }
    for chunk in 0..pack.chunks().len() as u32 {
        let _ = pack.read_chunk(chunk);
    }
    assert!(
        !verified || all_read,
        "verified, yet an asset does not read"
    );
    verified
}

/// Recomputes both hashes over wherever the header now says the tables
/// are, as someone forging a header would. (If it points outside the file
/// there is nothing to hash, and the old table hash stays.)
fn reseal_as_claimed(bytes: &mut [u8]) {
    let u64_at = |at: usize| u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap());
    let within = |start: u64, len: u64| {
        let end = start.checked_add(len)?;
        (end <= bytes.len() as u64).then_some(start as usize..end as usize)
    };
    let chunks = within(
        u64_at(HEADER_CHUNK_TABLE_OFFSET),
        u64::from(get_u32(bytes, HEADER_CHUNK_COUNT)) * CHUNK_ENTRY_LEN as u64,
    );
    let assets = within(
        u64_at(HEADER_ASSET_TABLE_OFFSET),
        u64_at(HEADER_ASSET_TABLE_LEN),
    );
    if let (Some(chunks), Some(assets)) = (chunks, assets) {
        let mut hasher = Sha256::new();
        hasher.update(&bytes[chunks]);
        hasher.update(&bytes[assets]);
        let hash = hasher.finish();
        bytes[HEADER_TABLE_HASH..HEADER_HASH].copy_from_slice(&hash.0);
    }
    reseal_header(bytes);
}

/// Every numeric header field set to every value with a meaning somewhere
/// in the file — each offset, length and count the pack really has, one
/// either side of each, and the extremes — one field at a time and then
/// two at a time, the tables rehashed wherever the forged header says they
/// are. Two fields moved together are what a single consistency check
/// misses: a table slid over the header, over the other table or into the
/// chunk data with its length adjusted to suit.
#[test]
fn header_fields_alone_and_in_pairs() {
    let (assets, base) = subject();
    assert!(refused_or_faithful(&base, &assets));
    let h = header_of(&base);
    let chunk_table_end = h.chunk_table_offset + u64::from(h.chunk_count) * CHUNK_ENTRY_LEN as u64;
    let real = [
        0,
        HEADER_HASH as u64,
        HEADER_LEN as u64,
        u64::from(h.alignment),
        u64::from(h.chunk_count),
        u64::from(h.asset_count),
        chunk_table_end,
        chunk_table_end + CHUNK_ENTRY_LEN as u64,
        chunk_table_end - CHUNK_ENTRY_LEN as u64,
        h.asset_table_offset + h.asset_table_len,
        h.asset_table_len,
        h.data_offset,
        h.file_len,
        h.file_len - h.data_offset,
    ];
    let mut near: Vec<u64> = real
        .iter()
        .flat_map(|&v| [v.wrapping_sub(1), v, v + 1])
        .collect();
    near.sort_unstable();
    near.dedup();
    let mut every = near.clone();
    every.extend([
        2,
        8,
        32,
        1 << 16,
        1 << 24,
        u64::from(u32::MAX),
        1 << 32,
        1 << 63,
        u64::MAX - 55,
        u64::MAX - 1,
    ]);
    let fields = [
        (HEADER_ALIGNMENT, 4),
        (HEADER_CHUNK_COUNT, 4),
        (HEADER_ASSET_COUNT, 4),
        (HEADER_CHUNK_TABLE_OFFSET, 8),
        (HEADER_ASSET_TABLE_OFFSET, 8),
        (HEADER_ASSET_TABLE_LEN, 8),
        (HEADER_DATA_OFFSET, 8),
        (HEADER_FILE_LEN, 8),
    ];
    let set = |bytes: &mut [u8], (at, width): (usize, usize), value: u64| match width {
        4 => put_u32(bytes, at, value as u32),
        _ => put_u64(bytes, at, value),
    };
    let tables_end = h.asset_table_offset + h.asset_table_len;
    let (mut accepted, mut refused) = (0u32, 0u32);
    let finer = |alignment: u32| alignment.is_power_of_two() && alignment < h.alignment;
    let mut run = |bytes: &mut Vec<u8>| {
        if *bytes == base {
            return;
        }
        // Once with the tables rehashed where the forged header puts them,
        // once where they really are.
        let mut other = bytes.clone();
        reseal_as_claimed(bytes);
        reseal(&mut other, &h);
        for bytes in [&*bytes, &other] {
            if refused_or_faithful(bytes, &assets) {
                // Only a finer alignment leaves a pack that still holds
                // together: the layout is on every divisor of sixteen too,
                // and the data may then be said to start anywhere in the
                // zeros between the index and the first chunk.
                let forged = header_of(bytes);
                assert!(finer(forged.alignment), "accepted {forged:?}");
                assert!(
                    (tables_end..=h.data_offset).contains(&forged.data_offset),
                    "accepted {forged:?}"
                );
                let rest = Header {
                    alignment: h.alignment,
                    data_offset: h.data_offset,
                    ..forged
                };
                assert_eq!(rest, h, "accepted {forged:?}");
                accepted += 1;
            } else {
                refused += 1;
            }
        }
    };
    for &field in &fields {
        for &value in &every {
            let mut bytes = base.clone();
            set(&mut bytes, field, value);
            run(&mut bytes);
        }
    }
    for (n, &first) in fields.iter().enumerate() {
        for &second in &fields[n + 1..] {
            for &a in &near {
                for &b in &near {
                    let mut bytes = base.clone();
                    set(&mut bytes, first, a);
                    set(&mut bytes, second, b);
                    run(&mut bytes);
                }
            }
        }
    }
    assert!(
        refused > 20_000 && accepted > 0,
        "{accepted} accepted, {refused} refused"
    );
}

/// Every number in the chunk table and the asset index — offsets, lengths,
/// codecs, counts, chunk numbers, dependency numbers — set to the values
/// either side of it and of every count in the pack, to the extremes, and
/// to each of its neighbours' values, with the hashes made to match.
#[test]
fn table_numbers_resealed() {
    let (assets, base) = subject();
    let h = header_of(&base);
    let mut slots: Vec<usize> = Vec::new();
    for chunk in 0..h.chunk_count as usize {
        let at = h.chunk_table_offset as usize + chunk * CHUNK_ENTRY_LEN;
        slots.extend(
            [
                CHUNK_OFFSET,
                CHUNK_OFFSET + 4,
                CHUNK_STORED_LEN,
                CHUNK_RAW_LEN,
                CHUNK_CODEC,
                CHUNK_RESERVED,
            ]
            .map(|field| at + field),
        );
    }
    for asset in index_layout(&base, &h) {
        slots.extend([
            asset.len_at,
            asset.len_at + 4,
            asset.chunk_count_at,
            asset.dep_count_at,
        ]);
        slots.extend((0..asset.chunk_count + asset.dep_count).map(|n| asset.chunks_at + 4 * n));
    }
    let (mut accepted, mut refused) = (0u32, 0u32);
    for &slot in &slots {
        let original = get_u32(&base, slot);
        let mut values = vec![
            0,
            1,
            2,
            original.wrapping_sub(1),
            original.wrapping_add(1),
            original.wrapping_add(16),
            original.wrapping_sub(16),
            original ^ (1 << 31),
            h.chunk_count - 1,
            h.chunk_count,
            h.asset_count - 1,
            h.asset_count,
            100,
            MAX_CHUNK_LEN,
            MAX_CHUNK_LEN + 1,
            u32::MAX,
        ];
        // What the numbers around it hold: another chunk's length, the next
        // dependency, a count where a number should be.
        for near in [slot - 8, slot - 4, slot + 4, slot + 8] {
            values.push(get_u32(&base, near));
        }
        for value in values {
            if value == original {
                continue;
            }
            let mut bytes = base.clone();
            put_u32(&mut bytes, slot, value);
            reseal(&mut bytes, &h);
            if refused_or_faithful(&bytes, &assets) {
                accepted += 1;
            } else {
                refused += 1;
            }
        }
    }
    // A dependency number can be changed to another that still makes a
    // sound graph, and that is all: every other change must be caught.
    assert!(
        refused > 1000 && accepted < 40,
        "{accepted} accepted, {refused} refused"
    );
}

/// A reader over shared bytes that gives one byte per call, can be made to
/// see less of the file than there is, and can be made to fail.
struct Grudging {
    bytes: Rc<Vec<u8>>,
    visible: Rc<Cell<usize>>,
    broken: Rc<Cell<bool>>,
    at: u64,
}

impl Read for Grudging {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.broken.get() {
            return Err(io::Error::other("the disk is gone"));
        }
        let visible = &self.bytes[..self.visible.get()];
        match (visible.get(self.at as usize), buf.first_mut()) {
            (Some(&byte), Some(slot)) => {
                *slot = byte;
                self.at += 1;
                Ok(1)
            }
            _ => Ok(0),
        }
    }
}

impl Seek for Grudging {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.at = match to {
            SeekFrom::Start(at) => at,
            SeekFrom::End(back) => (self.visible.get() as i64 + back) as u64,
            SeekFrom::Current(by) => (self.at as i64 + by) as u64,
        };
        Ok(self.at)
    }
}

/// A reader that returns a byte at a time is still read in full; a file
/// that shrinks after it was opened is Truncated, and a failing reader is
/// its own error, each as a value and through the stream's `Read`.
#[test]
fn readers_that_give_little_shrink_or_fail() {
    let (assets, bytes) = subject();
    let (visible, broken) = (Rc::new(Cell::new(bytes.len())), Rc::new(Cell::new(false)));
    let reader = Grudging {
        bytes: Rc::new(bytes.clone()),
        visible: visible.clone(),
        broken: broken.clone(),
        at: 0,
    };
    let mut pack = Pack::open_with(reader, LIMITS).unwrap();
    pack.verify().unwrap();
    for (path, original) in &assets {
        assert_eq!(&pack.read(path).unwrap(), original);
        // Through `Read`, into buffers that do not line up with chunks.
        for size in [1usize, 7, 99, 100, 101, 1000] {
            let mut stream = pack.stream(path).unwrap();
            assert_eq!(stream.len(), original.len() as u64);
            let (mut out, mut buf) = (Vec::new(), vec![0u8; size]);
            loop {
                let n = stream.read(&mut buf).unwrap();
                if n == 0 {
                    break;
                }
                out.extend_from_slice(&buf[..n]);
            }
            assert_eq!(&out, original, "{path} in reads of {size}");
            assert_eq!(stream.read(&mut buf).unwrap(), 0, "the end stays the end");
        }
    }

    visible.set(bytes.len() - 1);
    assert!(matches!(pack.verify(), Err(PackError::Truncated { .. })));
    visible.set(header_of(&bytes).data_offset as usize);
    assert!(matches!(pack.read("a"), Err(PackError::Truncated { .. })));
    assert_eq!(
        pack.read("e").unwrap(),
        b"",
        "an asset of no chunks needs no data"
    );
    let mut sink = Vec::new();
    let error = pack
        .stream("a")
        .unwrap()
        .read_to_end(&mut sink)
        .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    assert!(matches!(
        error
            .get_ref()
            .and_then(|inner| inner.downcast_ref::<PackError>()),
        Some(PackError::Truncated { .. })
    ));

    visible.set(bytes.len());
    broken.set(true);
    assert!(matches!(pack.read("a"), Err(PackError::Io(_))));
    assert!(matches!(pack.verify(), Err(PackError::Io(_))));
    let error = pack
        .stream("a")
        .unwrap()
        .read_to_end(&mut sink)
        .unwrap_err();
    assert_eq!(error.to_string(), "the disk is gone");
    // And the same reader cannot be opened at all.
    let reader = Grudging {
        bytes: Rc::new(bytes.clone()),
        visible,
        broken,
        at: 0,
    };
    assert!(matches!(Pack::open(reader), Err(PackError::Io(_))));
}

/// Fifty assets with the same ten kibibytes of noise, uncompressed and
/// unaligned: the file is the header, three chunk entries, fifty index
/// entries and one copy of the bytes, to the byte.
#[test]
fn fifty_copies_cost_one() {
    let mut rng = Rng::new(915);
    let noise = random_bytes(&mut rng, 10 * 1024);
    let mut builder = PackBuilder::new(PackConfig {
        alignment: 1,
        chunk_len: 4096,
        compress: false,
    });
    for n in 0..50 {
        builder
            .add(
                &format!("copy/{n:02}"),
                Hash256::default(),
                noise.clone(),
                NONE,
            )
            .unwrap();
    }
    let bytes = builder.build().unwrap();
    // path_len, a seven-byte path, key, hash, len, two counts, three chunks.
    let entry = 2 + 7 + 32 + 32 + 8 + 4 + 4 + 3 * 4;
    assert_eq!(bytes.len(), 128 + 3 * 56 + 50 * entry + noise.len());
    let mut pack = Pack::from_bytes(&bytes).unwrap();
    assert_eq!(pack.read("copy/37").unwrap(), noise);
    // One shifted by a byte shares nothing: fixed-size chunks only line up
    // when the bytes do.
    let mut shifted = vec![0u8];
    shifted.extend_from_slice(&noise);
    builder
        .add("shifted", Hash256::default(), shifted, NONE)
        .unwrap();
    let more = builder.build().unwrap();
    assert_eq!(Pack::from_bytes(&more).unwrap().chunks().len(), 6);
}

/// A chunk of the full sixteen mebibytes: an asset of that many zeros and
/// three more bytes, whose first chunk compresses about as far as the
/// codec can go. The reader's bound on that ratio must not refuse what
/// the writer wrote. (Hashing is slow unoptimized, so this is the one
/// asset and it is read once.)
#[test]
fn chunks_of_the_greatest_length() {
    let mut zeros = vec![0u8; MAX_CHUNK_LEN as usize];
    zeros.extend_from_slice(b"end");
    let mut builder = PackBuilder::new(PackConfig {
        alignment: 4096,
        chunk_len: MAX_CHUNK_LEN,
        compress: true,
    });
    builder
        .add("zeros", Hash256::default(), zeros.clone(), NONE)
        .unwrap();
    let bytes = builder.build().unwrap();
    let mut pack = Pack::from_bytes(&bytes).unwrap();
    assert_eq!(pack.chunks().len(), 2);
    assert!(pack
        .chunks()
        .iter()
        .any(|chunk| chunk.raw_len == MAX_CHUNK_LEN && chunk.stored_len < MAX_CHUNK_LEN / 250));
    assert!(pack.read("zeros").unwrap() == zeros);
}
