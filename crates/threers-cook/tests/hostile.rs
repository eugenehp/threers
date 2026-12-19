//! Packs built to hurt the reader: sizes out of all proportion to the
//! file, dependency graphs too deep to recurse over or closed into rings,
//! and random resealed damage by the thousand. The reader must return,
//! with an error or within its limits, every time.

mod common;

use std::io::Cursor;

use common::{base_pack, exercise, header_of, index_layout, put_u32, reseal, LIMITS, NONE};
use threers_cook::format::*;
use threers_cook::{Hash256, Limits, Pack, PackBuilder, PackConfig, PackError};
use threers_math::Rng;

/// A few hundred bytes of pack that describe four megabytes of asset: one
/// chunk of zeros, named sixty-four times. Reading it whole is refused by
/// the limit; streaming it holds one chunk at a time.
#[test]
fn a_small_pack_declaring_a_large_asset() {
    let mut builder = PackBuilder::new(PackConfig::default());
    builder
        .add("bomb", Hash256::default(), vec![0; 4 << 20], NONE)
        .unwrap();
    builder
        .add("after", Hash256::default(), vec![1], ["bomb"])
        .unwrap();
    let bytes = builder.build().unwrap();
    assert!(bytes.len() < 2000, "{} bytes", bytes.len());

    let mut pack = Pack::open_with(Cursor::new(&bytes[..]), LIMITS).unwrap();
    assert_eq!(pack.chunks().len(), 2);
    assert!(
        matches!(pack.read("bomb"), Err(PackError::AssetTooLarge { len, limit, .. }) if len == 4 << 20 && limit == 1 << 20)
    );
    // Verifying would hash one byte more than LIMITS allows in all.
    assert!(
        matches!(pack.verify(), Err(PackError::TotalTooLarge { len, limit }) if len == (4 << 20) + 1 && limit == 4 << 20)
    );
    // One byte over the four megabytes LIMITS allows a closure.
    assert!(
        matches!(pack.read_with_dependencies("after"), Err(PackError::ClosureTooLarge { len, .. }) if len == (4 << 20) + 1)
    );
    // With room for the closure, the asset limit still applies to each.
    let roomy = Limits {
        max_closure_len: 64 << 20,
        ..LIMITS
    };
    let mut roomy = Pack::open_with(Cursor::new(&bytes[..]), roomy).unwrap();
    assert!(matches!(
        roomy.read_with_dependencies("after"),
        Err(PackError::AssetTooLarge { .. })
    ));

    let mut stream = pack.stream("bomb").unwrap();
    let mut total = 0u64;
    while let Some(chunk) = stream.next_chunk().unwrap() {
        assert!(chunk.len() <= 64 * 1024 && chunk.iter().all(|&byte| byte == 0));
        total += chunk.len() as u64;
    }
    assert_eq!(total, 4 << 20);
}

/// A dependency chain fifty thousand assets long: nothing in the reader
/// recurses, so depth costs no stack.
#[test]
fn a_very_deep_dependency_chain() {
    let n = 50_000;
    let name = |i: usize| format!("{i:05}");
    let mut builder = PackBuilder::new(PackConfig {
        alignment: 1,
        ..PackConfig::default()
    });
    for i in 0..n {
        let dependencies = if i + 1 < n { vec![name(i + 1)] } else { vec![] };
        builder
            .add(
                &name(i),
                Hash256::default(),
                vec![(i % 251) as u8],
                dependencies,
            )
            .unwrap();
    }
    let bytes = builder.build().unwrap();
    let mut pack = Pack::from_bytes(&bytes).unwrap();
    let closure = pack.closure(&name(0)).unwrap();
    assert_eq!(closure.len(), n);
    assert_eq!(
        (closure[0], closure[n - 1]),
        (name(n - 1).as_str(), name(0).as_str())
    );
    let loaded = pack.read_with_dependencies(&name(n - 3)).unwrap();
    assert_eq!(
        loaded
            .iter()
            .map(|(path, _)| path.clone())
            .collect::<Vec<_>>(),
        [name(n - 1), name(n - 2), name(n - 3)]
    );

    // Closed into a ring by pointing the last asset back at the first. The
    // last asset has no dependency slot, so give its neighbour's to it:
    // simpler to make the second-last depend on the first instead.
    let h = header_of(&bytes);
    let layout = index_layout(&bytes, &h);
    let mut ring = bytes.clone();
    put_u32(&mut ring, layout[n - 2].deps_at, 0);
    reseal(&mut ring, &h);
    match Pack::from_bytes(&ring) {
        Err(PackError::DependencyCycle { cycle }) => {
            assert_eq!(cycle.len(), n - 1);
            assert_eq!(
                (cycle[0].as_str(), cycle[n - 2].as_str()),
                ("00000", name(n - 2).as_str())
            );
        }
        other => panic!("{:?}", other.map(drop)),
    }
}

/// Resealed damage at random: a few bytes anywhere in the header and
/// tables set to random or extreme values, thousands of times. Whatever
/// comes of it, the reader must return, and anything it does return as an
/// asset must be within the limits it was given.
#[test]
fn random_resealed_damage_never_panics() {
    let mut rng = Rng::new(32);
    let base = base_pack();
    let h = header_of(&base);
    let tables_end = (h.asset_table_offset + h.asset_table_len) as usize;
    let (mut accepted, mut rejected) = (0, 0);
    for round in 0..4000 {
        let mut bytes = base.clone();
        for _ in 0..1 + rng.below(3) {
            // Past the magic and version, which only ever give the one error.
            let at = HEADER_ALIGNMENT
                + rng.below(
                    if round % 8 == 0 {
                        bytes.len()
                    } else {
                        tables_end
                    } - HEADER_ALIGNMENT,
                );
            bytes[at] = match rng.below(6) {
                0 => 0x00,
                1 => 0xff,
                2 => bytes[at].wrapping_add(1),
                3 => bytes[at].wrapping_sub(1),
                4 => bytes[at] ^ (1 << rng.below(8)),
                _ => rng.next_u32() as u8,
            };
        }
        if rng.below(10) != 0 {
            reseal(&mut bytes, &h);
        }
        match Pack::open_with(Cursor::new(&bytes[..]), LIMITS) {
            Ok(mut pack) => {
                for path in pack.paths().map(str::to_owned).collect::<Vec<_>>() {
                    if let Ok(read) = pack.read(&path) {
                        assert!(read.len() as u64 <= LIMITS.max_asset_len);
                        assert_eq!(
                            Hash256::of(&read),
                            pack.asset(&path).unwrap().hash,
                            "what is returned is what the index names"
                        );
                    }
                }
                match exercise(&bytes) {
                    Ok(()) => accepted += 1,
                    Err(_) => rejected += 1,
                }
            }
            Err(_) => rejected += 1,
        }
    }
    // Most damage is caught; some lands on labels, or puts back the value
    // that was there. Both must have happened for the loop to mean much.
    assert!(
        rejected > 3000 && accepted > 5,
        "{accepted} accepted, {rejected} rejected"
    );
}
