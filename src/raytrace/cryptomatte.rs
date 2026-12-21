//! Cryptomatte IDs (Friedman and Jones, Psyop, 2015): a name's
//! MurmurHash3, stored as a float a compositor can carry losslessly.
//!
//! Each pixel of a Cryptomatte keeps a few (ID, coverage) pairs, most
//! coverage first: the objects its samples first saw, and how much of the
//! pixel each covers. A compositor picks an object by its ID — clicked, or
//! looked up by name in the manifest — and gets an antialiased matte for it
//! from every rank, with no matte named before the render. See
//! [`RaytraceSettings::cryptomatte`](super::RaytraceSettings::cryptomatte).

/// MurmurHash3, x86 32-bit, as the Cryptomatte specification hashes names.
pub fn murmur3_32(bytes: &[u8], seed: u32) -> u32 {
    const C1: u32 = 0xcc9e_2d51;
    const C2: u32 = 0x1b87_3593;
    let mut h = seed;
    let (chunks, tail) = bytes.as_chunks::<4>();
    for c in chunks {
        let mut k = u32::from_le_bytes(*c);
        k = k.wrapping_mul(C1).rotate_left(15).wrapping_mul(C2);
        h ^= k;
        h = h.rotate_left(13).wrapping_mul(5).wrapping_add(0xe654_6b64);
    }
    if !tail.is_empty() {
        let mut k = 0u32;
        for (i, &b) in tail.iter().enumerate() {
            k |= (b as u32) << (8 * i);
        }
        h ^= k.wrapping_mul(C1).rotate_left(15).wrapping_mul(C2);
    }
    h ^= bytes.len() as u32;
    h ^= h >> 16;
    h = h.wrapping_mul(0x85eb_ca6b);
    h ^= h >> 13;
    h = h.wrapping_mul(0xc2b2_ae35);
    h ^= h >> 16;
    h
}

/// A hash as the float it is stored as: its bits, with the exponent's lowest
/// bit flipped where the exponent is all zeros or all ones, so the float is
/// never a denormal, an infinity or a NaN (which a compositor may flush or
/// mangle). The specification's `uint32_to_float32`.
pub fn hash_to_float(hash: u32) -> f32 {
    let exponent = (hash >> 23) & 0xff;
    let bits = if exponent == 0 || exponent == 0xff {
        hash ^ (1 << 23)
    } else {
        hash
    };
    f32::from_bits(bits)
}

/// A name's Cryptomatte ID.
pub fn crypto_id(name: &str) -> f32 {
    hash_to_float(murmur3_32(name.as_bytes(), 0))
}

/// The key a Cryptomatte layer's metadata goes under: the first seven hex
/// digits of the layer name's hash.
pub fn layer_key(layer: &str) -> String {
    format!("{:08x}", murmur3_32(layer.as_bytes(), 0))[..7].to_string()
}

/// The manifest: a JSON object from each name to its ID's bits in hex.
pub fn manifest<'a>(names: impl IntoIterator<Item = &'a str>) -> String {
    let mut names: Vec<&str> = names.into_iter().collect();
    names.sort_unstable();
    names.dedup();
    let escape = |s: &str| {
        let mut o = String::with_capacity(s.len());
        for c in s.chars() {
            match c {
                '"' => o.push_str("\\\""),
                '\\' => o.push_str("\\\\"),
                c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
                c => o.push(c),
            }
        }
        o
    };
    let body: Vec<String> = names
        .iter()
        .map(|n| format!("\"{}\":\"{:08x}\"", escape(n), crypto_id(n).to_bits()))
        .collect();
    format!("{{{}}}", body.join(","))
}

/// Ranks a pixel keeps per kind while rendering. The EXR writes the six with
/// the most coverage (three layers of two), the specification's default.
pub const CRYPTO_SLOTS: usize = 8;

/// Add one sample's `id` to a pixel's ranks: `slots` holds
/// [`CRYPTO_SLOTS`] (ID, weight) pairs, weight 0 for an empty one. A new ID
/// takes the first empty pair; with none empty, the sample is not counted
/// (an object then covering under an eighth of the pixel's samples, at the
/// least).
pub fn add_sample(slots: &mut [f32], id: f32) {
    for k in 0..slots.len() / 2 {
        if slots[k * 2 + 1] == 0.0 {
            slots[k * 2] = id;
            slots[k * 2 + 1] = 1.0;
            return;
        }
        if slots[k * 2].to_bits() == id.to_bits() {
            slots[k * 2 + 1] += 1.0;
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn murmur3_matches_its_reference_values() {
        // SMHasher's MurmurHash3_x86_32 at seed 0.
        assert_eq!(murmur3_32(b"", 0), 0);
        assert_eq!(murmur3_32(b"hello", 0), 0x248b_fa47);
        assert_eq!(
            murmur3_32(b"The quick brown fox jumps over the lazy dog", 0),
            0x2e4f_f723
        );
        assert_eq!(murmur3_32(b"", 1), 0x514e_28b7);
    }

    #[test]
    fn ids_are_never_special_floats() {
        for h in [
            0u32,
            1,
            0x007f_ffff,
            0x7f80_0000,
            0x7fff_ffff,
            0xff80_0001,
            0x8000_0000,
        ] {
            let f = hash_to_float(h);
            assert!(f.is_normal(), "{h:08x} -> {f:e} is not a normal float");
        }
    }

    #[test]
    fn ranks_gather_and_cap() {
        let mut slots = [0.0f32; CRYPTO_SLOTS * 2];
        for (id, n) in [(1.5f32, 3), (2.5, 1), (1.5, 2)] {
            for _ in 0..n {
                add_sample(&mut slots, id);
            }
        }
        assert_eq!(&slots[..4], &[1.5, 5.0, 2.5, 1.0]);
        for k in 0..20 {
            add_sample(&mut slots, 100.0 + k as f32);
        }
        assert_eq!(
            slots
                .iter()
                .skip(1)
                .step_by(2)
                .filter(|&&w| w > 0.0)
                .count(),
            CRYPTO_SLOTS
        );
    }

    #[test]
    fn the_manifest_is_json_by_name() {
        let m = manifest(["b", "a\"x", "b"]);
        assert!(m.starts_with("{\"a\\\"x\":\""), "{m}");
        assert_eq!(m.matches(':').count(), 2);
    }
}
