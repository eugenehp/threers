//! What the test files share: random data, and a second, independent
//! reading of the pack layout for tests that tamper with a file.

#![allow(dead_code)]

use std::io::Cursor;

use threers_cook::format::{HEADER_HASH, HEADER_TABLE_HASH, MAX_CHUNK_LEN};
use threers_cook::{Hash256, Header, Limits, Pack, PackBuilder, PackConfig, PackError, Sha256};
use threers_math::Rng;

pub fn random_bytes(rng: &mut Rng, len: usize) -> Vec<u8> {
    (0..len).map(|_| rng.next_u32() as u8).collect()
}

/// Bytes of one of several characters: empty, noise, a constant, a short
/// period, words from a small vocabulary, or noise with repeats of itself.
pub fn varied_bytes(rng: &mut Rng, max_len: usize) -> Vec<u8> {
    let len = rng.below(max_len + 1);
    match rng.below(6) {
        0 => Vec::new(),
        1 => random_bytes(rng, len),
        2 => vec![rng.next_u32() as u8; len],
        3 => {
            let n = 1 + rng.below(40);
            let period = random_bytes(rng, n);
            period.iter().copied().cycle().take(len).collect()
        }
        4 => {
            let words: Vec<Vec<u8>> = (0..8)
                .map(|_| {
                    let n = 1 + rng.below(12);
                    random_bytes(rng, n)
                })
                .collect();
            let mut out = Vec::new();
            while out.len() < len {
                out.extend_from_slice(&words[rng.below(words.len())]);
            }
            out.truncate(len);
            out
        }
        _ => {
            let mut out = random_bytes(rng, len.min(64));
            while out.len() < len {
                if rng.below(3) == 0 {
                    out.push(rng.next_u32() as u8);
                } else {
                    let from = rng.below(out.len());
                    let n = 1 + rng.below(300);
                    for k in 0..n {
                        out.push(out[from + k]); // may run into itself, like a match
                    }
                }
            }
            out.truncate(len);
            out
        }
    }
}

/// Makes a tampered pack self-consistent again, as an attacker would: the
/// table hash recomputed over where `original` says the tables are, then
/// the header hash over whatever the header now holds. With the hashes out
/// of the way, a test reaches the checks behind them.
pub fn reseal(bytes: &mut [u8], original: &Header) {
    reseal_tables(bytes, original);
    reseal_header(bytes);
}

/// The table hash alone, written into the header (whose own hash is then
/// stale).
pub fn reseal_tables(bytes: &mut [u8], original: &Header) {
    let chunks = original.chunk_table_offset as usize;
    let chunks_end = chunks + original.chunk_count as usize * threers_cook::format::CHUNK_ENTRY_LEN;
    let assets = original.asset_table_offset as usize;
    let assets_end = assets + original.asset_table_len as usize;
    let mut hasher = Sha256::new();
    hasher.update(&bytes[chunks..chunks_end]);
    hasher.update(&bytes[assets..assets_end]);
    let table_hash = hasher.finish();
    bytes[HEADER_TABLE_HASH..HEADER_HASH].copy_from_slice(&table_hash.0);
}

/// The header hash alone.
pub fn reseal_header(bytes: &mut [u8]) {
    let header_hash = Hash256::of(&bytes[..HEADER_HASH]);
    bytes[HEADER_HASH..HEADER_HASH + 32].copy_from_slice(&header_hash.0);
}

/// Where the fields of one asset index entry are, from the start of the
/// file.
#[derive(Debug, Clone)]
pub struct AssetAt {
    pub path: String,
    pub path_len_at: usize,
    pub path_at: usize,
    pub key_at: usize,
    pub hash_at: usize,
    pub len_at: usize,
    pub chunk_count_at: usize,
    pub dep_count_at: usize,
    pub chunks_at: usize,
    pub chunk_count: usize,
    pub deps_at: usize,
    pub dep_count: usize,
}

/// Walks the asset index of a well-formed pack by the layout in the format
/// documentation, without using the crate's parser.
pub fn index_layout(bytes: &[u8], header: &Header) -> Vec<AssetAt> {
    let u32_at = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
    let mut at = header.asset_table_offset as usize;
    let mut out = Vec::new();
    for _ in 0..header.asset_count {
        let path_len = u16::from_le_bytes(bytes[at..at + 2].try_into().unwrap()) as usize;
        let path_at = at + 2;
        let key_at = path_at + path_len;
        let hash_at = key_at + 32;
        let len_at = hash_at + 32;
        let chunk_count_at = len_at + 8;
        let dep_count_at = chunk_count_at + 4;
        let chunks_at = dep_count_at + 4;
        let chunk_count = u32_at(chunk_count_at);
        let dep_count = u32_at(dep_count_at);
        let deps_at = chunks_at + 4 * chunk_count;
        out.push(AssetAt {
            path: String::from_utf8(bytes[path_at..key_at].to_vec()).unwrap(),
            path_len_at: at,
            path_at,
            key_at,
            hash_at,
            len_at,
            chunk_count_at,
            dep_count_at,
            chunks_at,
            chunk_count,
            deps_at,
            dep_count,
        });
        at = deps_at + 4 * dep_count;
    }
    assert_eq!(
        at as u64,
        header.asset_table_offset + header.asset_table_len,
        "the index is as long as the header says"
    );
    out
}

pub fn header_of(bytes: &[u8]) -> Header {
    Header::decode(
        bytes[..threers_cook::format::HEADER_LEN]
            .try_into()
            .unwrap(),
    )
    .unwrap()
}

pub const NONE: [&str; 0] = [];

/// Limits small enough that a pack which talks the reader into reading up
/// to them still costs a test nothing.
pub const LIMITS: Limits = Limits {
    max_index_len: 1 << 20,
    max_asset_len: 1 << 20,
    max_closure_len: 4 << 20,
    max_verify_len: 4 << 20,
};

/// The pack the field tests tamper with. Alignment 64, 256-byte chunks.
///
/// - `a`: 600 bytes of noise (three stored chunks), depends on `b` and `c`
/// - `b`: 700 zeros (two distinct compressed chunks, one used twice),
///   depends on `c`
/// - `c`: 300 bytes of a repeating phrase (two compressed chunks)
/// - `d`: 100 bytes of noise
pub fn base_pack() -> Vec<u8> {
    let mut rng = Rng::new(31);
    let key = |n: u8| Hash256::of(&[n]);
    let mut builder = PackBuilder::new(PackConfig {
        alignment: 64,
        chunk_len: 256,
        compress: true,
    });
    builder
        .add("a", key(1), random_bytes(&mut rng, 600), ["b", "c"])
        .unwrap();
    builder.add("b", key(2), vec![0; 700], ["c"]).unwrap();
    builder
        .add(
            "c",
            key(3),
            b"a phrase, again. "
                .iter()
                .copied()
                .cycle()
                .take(300)
                .collect(),
            NONE,
        )
        .unwrap();
    builder
        .add("d", key(4), random_bytes(&mut rng, 100), NONE)
        .unwrap();
    builder.build().unwrap()
}

/// Everything a reader can be asked to do with a pack, stopping at the
/// first error: open, verify, then read every asset every way.
pub fn exercise(bytes: &[u8]) -> Result<(), PackError> {
    let mut pack = Pack::open_with(Cursor::new(bytes), LIMITS)?;
    let verified = pack.verify();
    let paths: Vec<String> = pack.paths().map(str::to_owned).collect();
    let mut first = verified;
    for path in &paths {
        let results = [
            pack.read(path).map(drop),
            pack.read_with_dependencies(path).map(drop),
            pack.closure(path).map(drop),
            pack.dependencies(path).map(drop),
        ];
        for result in results {
            first = first.and(result);
        }
        let mut stream = pack.stream(path)?;
        loop {
            match stream.next_chunk() {
                Ok(Some(chunk)) => assert!(chunk.len() <= MAX_CHUNK_LEN as usize),
                Ok(None) => break,
                Err(e) => {
                    first = first.and(Err(e));
                    break;
                }
            }
        }
    }
    for chunk in 0..pack.chunks().len() as u32 {
        first = first.and(pack.read_chunk(chunk).unwrap().map(drop));
    }
    first
}

/// The base pack with `change` applied and the hashes made to match again.
pub fn resealed(change: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
    let mut bytes = base_pack();
    let original = header_of(&bytes);
    change(&mut bytes);
    reseal(&mut bytes, &original);
    bytes
}

pub fn put_u32(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

pub fn put_u64(bytes: &mut [u8], at: usize, value: u64) {
    bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
}

pub fn get_u32(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

/// Asserts that the base pack, changed and resealed, fails with an error
/// matching the pattern.
#[allow(unused_macros)]
macro_rules! assert_rejected {
    ($change:expr, $pattern:pat $(if $guard:expr)?) => {{
        let bytes = $crate::common::resealed($change);
        let result = $crate::common::exercise(&bytes);
        let shown = format!("{result:?}");
        assert!(matches!(result, Err($pattern) $(if $guard)?), "{}: got {shown}", stringify!($pattern));
    }};
}
