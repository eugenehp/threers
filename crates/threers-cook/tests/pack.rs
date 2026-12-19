//! Packs written and read back: contents, layout, sharing of chunks and
//! independence from the order things were added in.

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Read};

use common::{random_bytes, varied_bytes};
use threers_cook::{BuildError, Codec, Hash256, Limits, Pack, PackBuilder, PackConfig, PackError};
use threers_math::Rng;

/// An asset as a test declares it.
#[derive(Clone)]
struct Asset {
    path: String,
    key: Hash256,
    bytes: Vec<u8>,
    dependencies: Vec<String>,
}

/// Random assets whose dependencies form a random acyclic graph: each may
/// depend only on assets made before it, and the paths are random so that
/// path order has nothing to do with dependency order.
fn random_assets(rng: &mut Rng, count: usize, max_len: usize) -> Vec<Asset> {
    let mut assets: Vec<Asset> = Vec::new();
    while assets.len() < count {
        let path = format!(
            "{}/{:08x}.bin",
            ["mesh", "tex", "été", "s"][rng.below(4)],
            rng.next_u32()
        );
        if assets.iter().any(|a| a.path == path) {
            continue;
        }
        let mut dependencies = BTreeSet::new();
        for _ in 0..rng.below(4) {
            if let Some(other) = rng.pick(&assets) {
                dependencies.insert(other.path.clone());
            }
        }
        let key = Hash256::of(&rng.next_u64().to_le_bytes());
        let bytes = varied_bytes(rng, max_len);
        assets.push(Asset {
            path,
            key,
            bytes,
            dependencies: dependencies.into_iter().collect(),
        });
    }
    assets
}

fn build(config: PackConfig, assets: &[Asset]) -> Vec<u8> {
    let mut builder = PackBuilder::new(config);
    for asset in assets {
        builder
            .add(
                &asset.path,
                asset.key,
                asset.bytes.clone(),
                asset.dependencies.iter().cloned(),
            )
            .unwrap();
    }
    builder.build().unwrap()
}

/// Everything `path` depends on, directly or not, and itself: found by
/// growing the set until it stops growing.
fn closure_by_fixpoint(assets: &BTreeMap<String, Asset>, path: &str) -> BTreeSet<String> {
    let mut set = BTreeSet::from([path.to_owned()]);
    loop {
        let before = set.len();
        for member in set.clone() {
            set.extend(assets[&member].dependencies.iter().cloned());
        }
        if set.len() == before {
            return set;
        }
    }
}

#[test]
fn random_assets_round_trip() {
    let mut rng = Rng::new(11);
    let configs = [
        PackConfig::default(),
        PackConfig {
            alignment: 1,
            chunk_len: 1,
            compress: true,
        },
        PackConfig {
            alignment: 8,
            chunk_len: 7,
            compress: false,
        },
        PackConfig {
            alignment: 4096,
            chunk_len: 256,
            compress: true,
        },
        PackConfig {
            alignment: 65536,
            chunk_len: 1000,
            compress: true,
        },
        PackConfig {
            alignment: 16,
            chunk_len: 1 << 24,
            compress: true,
        },
    ];
    for (round, config) in configs.iter().cycle().take(18).enumerate() {
        let max_len = if config.chunk_len == 1 { 300 } else { 5000 };
        let count = if round < 6 { round } else { rng.below(25) };
        let assets = random_assets(&mut rng, count, max_len);
        let by_path: BTreeMap<String, Asset> =
            assets.iter().map(|a| (a.path.clone(), a.clone())).collect();
        let bytes = build(*config, &assets);

        // Once from memory, once through an owning reader that is not a slice.
        let mut pack = Pack::from_bytes(&bytes).unwrap();
        let mut owned = Pack::open(Cursor::new(bytes.clone())).unwrap();
        assert_eq!(pack.header().alignment, config.alignment);
        assert_eq!(pack.header().file_len, bytes.len() as u64);
        assert_eq!(
            pack.paths().collect::<Vec<_>>(),
            by_path.keys().collect::<Vec<_>>(),
            "paths, in order"
        );

        for (path, asset) in &by_path {
            let entry = pack.asset(path).unwrap().clone();
            assert_eq!(entry.len, asset.bytes.len() as u64);
            assert_eq!(entry.hash, Hash256::of(&asset.bytes));
            assert_eq!(entry.key, asset.key);
            assert_eq!(
                entry.chunks.len(),
                asset.bytes.len().div_ceil(config.chunk_len as usize)
            );
            assert_eq!(pack.read(path).unwrap(), asset.bytes);
            assert_eq!(owned.read(path).unwrap(), asset.bytes);

            // Streamed: the same bytes, never more than a chunk at a time.
            let mut stream = pack.stream(path).unwrap();
            assert_eq!(stream.len(), asset.bytes.len() as u64);
            let mut streamed = Vec::new();
            while let Some(chunk) = stream.next_chunk().unwrap() {
                assert!(!chunk.is_empty() && chunk.len() <= config.chunk_len as usize);
                streamed.extend_from_slice(chunk);
            }
            assert_eq!(streamed, asset.bytes);
            let mut through_read = Vec::new();
            pack.stream(path)
                .unwrap()
                .read_to_end(&mut through_read)
                .unwrap();
            assert_eq!(through_read, asset.bytes);

            // Dependencies, direct and transitive.
            assert_eq!(pack.dependencies(path).unwrap(), asset.dependencies);
            let expected = closure_by_fixpoint(&by_path, path);
            let closure: Vec<String> = pack
                .closure(path)
                .unwrap()
                .into_iter()
                .map(str::to_owned)
                .collect();
            assert_eq!(closure.iter().cloned().collect::<BTreeSet<_>>(), expected);
            assert_eq!(closure.len(), expected.len(), "each path once");
            assert_eq!(closure.last(), Some(path));
            for (at, member) in closure.iter().enumerate() {
                for dependency in &by_path[member].dependencies {
                    assert!(
                        closure[..at].contains(dependency),
                        "{dependency} comes before {member}"
                    );
                }
            }
            let loaded = pack.read_with_dependencies(path).unwrap();
            assert_eq!(
                loaded.iter().map(|(p, _)| p.clone()).collect::<Vec<_>>(),
                closure
            );
            for (member, bytes) in &loaded {
                assert_eq!(bytes, &by_path[member].bytes);
            }
        }
        pack.verify().unwrap();
        assert!(matches!(
            pack.read("no such asset"),
            Err(PackError::AssetNotFound { .. })
        ));
        assert!(pack.asset("no such asset").is_none());
    }
}

/// The layout promises: chunks on the alignment, in order, not overlapping,
/// and an uncompressed chunk's bytes usable where they lie.
#[test]
fn chunks_are_aligned_and_raw_ones_usable_in_place() {
    let mut rng = Rng::new(12);
    for alignment in [1u32, 2, 64, 4096, 65536] {
        let config = PackConfig {
            alignment,
            chunk_len: 512,
            compress: true,
        };
        let assets = random_assets(&mut rng, 12, 4000);
        let bytes = build(config, &assets);
        let mut pack = Pack::from_bytes(&bytes).unwrap();
        assert_eq!(pack.header().data_offset % u64::from(alignment), 0);
        let chunks = pack.chunks().to_vec();
        let (mut raw, mut packed) = (0, 0);
        let mut end = pack.header().data_offset;
        for (number, chunk) in chunks.iter().enumerate() {
            assert_eq!(chunk.offset % u64::from(alignment), 0);
            assert!(
                chunk.offset >= end && chunk.offset - end < u64::from(alignment),
                "no more padding than alignment needs"
            );
            end = chunk.offset + u64::from(chunk.stored_len);
            let stored = &bytes[chunk.offset as usize..end as usize];
            let decoded = pack.read_chunk(number as u32).unwrap().unwrap();
            assert_eq!(Hash256::of(&decoded), chunk.hash);
            match chunk.codec {
                Codec::Raw => {
                    assert_eq!(stored, decoded);
                    raw += 1;
                }
                Codec::Lz => {
                    assert!(stored.len() < decoded.len(), "compressed only when smaller");
                    packed += 1;
                }
            }
        }
        assert_eq!(end, bytes.len() as u64, "the file ends with its last chunk");
        assert!(
            raw > 0 && packed > 0,
            "both kinds of chunk were looked at: {raw} raw, {packed} compressed"
        );
        assert!(pack.read_chunk(chunks.len() as u32).is_none());
    }
}

#[test]
fn same_assets_in_any_order_give_the_same_bytes() {
    let mut rng = Rng::new(13);
    for _ in 0..8 {
        let mut assets = random_assets(&mut rng, 20, 3000);
        let config = PackConfig {
            alignment: 64,
            chunk_len: 300,
            compress: true,
        };
        let first = build(config, &assets);
        for _ in 0..5 {
            rng.shuffle(&mut assets);
            for asset in &mut assets {
                rng.shuffle(&mut asset.dependencies);
                // A dependency named twice is still one dependency.
                if let Some(again) = asset.dependencies.first().cloned() {
                    asset.dependencies.push(again);
                }
            }
            assert!(build(config, &assets) == first, "byte-identical");
        }
    }
}

/// Chunks are stored once however many times they occur: the chunk table
/// has exactly one entry per distinct piece, counted here by collecting the
/// pieces themselves.
#[test]
fn identical_chunks_are_stored_once() {
    let mut rng = Rng::new(14);
    let chunk_len = 128usize;
    let pool: Vec<Vec<u8>> = (0..6).map(|_| random_bytes(&mut rng, chunk_len)).collect();
    let mut assets = Vec::new();
    for i in 0..30 {
        let mut bytes = Vec::new();
        for _ in 0..rng.below(8) {
            bytes.extend_from_slice(&pool[rng.below(pool.len())]);
        }
        bytes.extend_from_slice(&pool[0][..rng.below(3) * 10]); // a tail shorter than a chunk
        assets.push(Asset {
            path: format!("a{i:02}"),
            key: Hash256::default(),
            bytes,
            dependencies: Vec::new(),
        });
    }
    assets.push(Asset {
        path: "twin".into(),
        ..assets[3].clone()
    });

    let config = PackConfig {
        alignment: 1,
        chunk_len: chunk_len as u32,
        compress: false,
    };
    let bytes = build(config, &assets);
    let mut pack = Pack::from_bytes(&bytes).unwrap();

    let distinct: BTreeSet<&[u8]> = assets
        .iter()
        .flat_map(|a| a.bytes.chunks(chunk_len))
        .collect();
    let occurrences: usize = assets
        .iter()
        .map(|a| a.bytes.chunks(chunk_len).count())
        .sum();
    assert!(
        distinct.len() <= pool.len() + 2 && occurrences > 60,
        "the test shares heavily"
    );
    assert_eq!(pack.chunks().len(), distinct.len());
    // Uncompressed and unpadded, the data region is the distinct pieces and
    // nothing else.
    let stored: u64 = distinct.iter().map(|piece| piece.len() as u64).sum();
    assert_eq!(pack.header().file_len - pack.header().data_offset, stored);
    assert_eq!(
        pack.asset("twin").unwrap().chunks,
        pack.asset("a03").unwrap().chunks
    );
    for asset in &assets {
        assert_eq!(pack.read(&asset.path).unwrap(), asset.bytes);
    }
    pack.verify().unwrap();
}

#[test]
fn empty_pack_and_empty_asset() {
    let bytes = PackBuilder::new(PackConfig::default()).build().unwrap();
    let mut pack = Pack::from_bytes(&bytes).unwrap();
    assert!(pack.assets().is_empty() && pack.chunks().is_empty());
    pack.verify().unwrap();

    let mut builder = PackBuilder::default();
    builder
        .add("nothing", Hash256::default(), Vec::new(), [] as [&str; 0])
        .unwrap();
    let bytes = builder.build().unwrap();
    let mut pack = Pack::from_bytes(&bytes).unwrap();
    assert_eq!(pack.read("nothing").unwrap(), b"");
    assert_eq!(pack.asset("nothing").unwrap().hash, Hash256::of(b""));
    assert!(pack
        .stream("nothing")
        .unwrap()
        .next_chunk()
        .unwrap()
        .is_none());
    pack.verify().unwrap();
}

/// A pack read from a real file through std's reader, not from memory.
#[test]
fn opens_from_a_file() {
    let mut rng = Rng::new(15);
    let assets = random_assets(&mut rng, 10, 20_000);
    let bytes = build(PackConfig::default(), &assets);
    let path = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("opens_from_a_file.pack");
    std::fs::write(&path, &bytes).unwrap();
    let mut pack = Pack::open(std::fs::File::open(&path).unwrap()).unwrap();
    for asset in &assets {
        assert_eq!(pack.read(&asset.path).unwrap(), asset.bytes);
    }
    pack.verify().unwrap();
    // Cut the file short behind the open pack's back: a typed error.
    drop(pack);
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&path)
        .unwrap();
    let mut pack = Pack::open(file.try_clone().unwrap()).unwrap();
    file.set_len(bytes.len() as u64 / 2).unwrap();
    assert!(matches!(pack.verify(), Err(PackError::Truncated { .. })));
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn limits_bound_what_reading_returns() {
    let mut builder = PackBuilder::new(PackConfig {
        chunk_len: 100,
        ..PackConfig::default()
    });
    builder
        .add("big", Hash256::default(), vec![1; 1000], ["small"])
        .unwrap();
    builder
        .add("small", Hash256::default(), vec![2; 600], [] as [&str; 0])
        .unwrap();
    let bytes = builder.build().unwrap();
    let limits = Limits {
        max_asset_len: 999,
        max_closure_len: 1599,
        ..Limits::default()
    };
    let mut pack = Pack::open_with(Cursor::new(&bytes[..]), limits).unwrap();
    assert!(matches!(
        pack.read("big"),
        Err(PackError::AssetTooLarge {
            len: 1000,
            limit: 999,
            ..
        })
    ));
    assert_eq!(pack.read("small").unwrap(), vec![2; 600]);
    // Too long to return whole, but it still streams.
    let mut total = 0;
    let mut stream = pack.stream("big").unwrap();
    while let Some(chunk) = stream.next_chunk().unwrap() {
        total += chunk.len();
    }
    assert_eq!(total, 1000);
    let limits = Limits {
        max_closure_len: 1599,
        ..Limits::default()
    };
    let mut pack = Pack::open_with(Cursor::new(&bytes[..]), limits).unwrap();
    assert!(matches!(
        pack.read_with_dependencies("big"),
        Err(PackError::ClosureTooLarge {
            len: 1600,
            limit: 1599,
            ..
        })
    ));
    assert_eq!(pack.read_with_dependencies("small").unwrap().len(), 1);
    let limits = Limits {
        max_index_len: 100,
        ..Limits::default()
    };
    assert!(matches!(
        Pack::open_with(Cursor::new(&bytes[..]), limits),
        Err(PackError::IndexTooLarge { limit: 100, .. })
    ));
}

#[test]
fn builder_refuses_what_cannot_be_packed() {
    let none = [] as [&str; 0];
    let key = Hash256::default();
    let mut builder = PackBuilder::default();
    assert_eq!(
        builder.add("", key, vec![], none),
        Err(BuildError::EmptyPath)
    );
    let long = "p".repeat(4097);
    assert!(matches!(
        builder.add(&long, key, vec![], none),
        Err(BuildError::PathTooLong { .. })
    ));
    builder.add(&long[1..], key, vec![], none).unwrap(); // 4096 bytes is allowed
    builder.add("a", key, vec![1], ["b"]).unwrap();
    assert_eq!(
        builder.add("a", key, vec![2], none),
        Err(BuildError::DuplicateAsset { path: "a".into() })
    );
    assert_eq!(
        builder.build(),
        Err(BuildError::UnknownDependency {
            asset: "a".into(),
            dependency: "b".into()
        })
    );
    builder.add("b", key, vec![2], ["c"]).unwrap();
    builder.add("c", key, vec![3], ["a"]).unwrap();
    let cycle = builder.build().unwrap_err();
    assert_eq!(
        cycle,
        BuildError::Cycle {
            cycle: vec!["a".into(), "b".into(), "c".into()]
        }
    );
    assert!(cycle.to_string().contains("a -> b -> c -> a"), "{cycle}");

    for alignment in [0, 3, 1 << 17] {
        let config = PackConfig {
            alignment,
            ..PackConfig::default()
        };
        assert_eq!(
            PackBuilder::new(config).build(),
            Err(BuildError::BadAlignment { alignment })
        );
    }
    for chunk_len in [0, (1 << 24) + 1] {
        let config = PackConfig {
            chunk_len,
            ..PackConfig::default()
        };
        assert_eq!(
            PackBuilder::new(config).build(),
            Err(BuildError::BadChunkLen { chunk_len })
        );
    }
    // A long path survives the trip.
    let mut builder = PackBuilder::default();
    builder.add(&long[1..], key, vec![9], none).unwrap();
    let bytes = builder.build().unwrap();
    assert_eq!(
        Pack::from_bytes(&bytes).unwrap().read(&long[1..]).unwrap(),
        [9]
    );
}
