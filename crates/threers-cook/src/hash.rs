//! SHA-256, written out here so the crate depends on nothing.
//!
//! A pack names every chunk by the hash of its bytes, and two chunks with
//! the same name are stored once. That is only sound if two different
//! chunks never share a name, so the hash is a cryptographic one: with 256
//! bits an accidental collision needs about 2^128 chunks, and nobody can
//! craft one on purpose either.

use std::fmt;

/// The first 32 bits of the fractional parts of the cube roots of the first
/// 64 primes (FIPS 180-4 §4.2.2). A test recomputes them from the primes.
const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

/// The first 32 bits of the fractional parts of the square roots of the
/// first 8 primes (FIPS 180-4 §5.3.3).
const INITIAL: [u32; 8] = [
    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
];

/// Bytes a SHA-256 block holds.
const BLOCK: usize = 64;

/// A SHA-256 digest: the name of a chunk, the fingerprint of an asset, or a
/// cook key. Ordered as its bytes, which is the order a pack keeps chunks in.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Hash256(pub [u8; 32]);

impl Hash256 {
    /// Bytes in a digest.
    pub const LEN: usize = 32;

    /// The digest of `data`.
    pub fn of(data: &[u8]) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(data);
        hasher.finish()
    }

    /// The digest's bytes.
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl fmt::Display for Hash256 {
    /// Sixty-four lower-case hex digits.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for byte in self.0 {
            write!(f, "{byte:02x}")?;
        }
        Ok(())
    }
}

impl fmt::Debug for Hash256 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Hash256({self})")
    }
}

/// SHA-256 over bytes that arrive in pieces.
#[derive(Clone)]
pub struct Sha256 {
    state: [u32; 8],
    /// Bytes not yet making a whole block.
    pending: [u8; BLOCK],
    filled: usize,
    /// Bytes taken so far. The standard counts the message in a 64-bit
    /// number of bits; this wraps where that would.
    len: u64,
}

impl Default for Sha256 {
    fn default() -> Self {
        Self::new()
    }
}

impl Sha256 {
    /// A hasher that has seen nothing.
    pub fn new() -> Self {
        Self {
            state: INITIAL,
            pending: [0; BLOCK],
            filled: 0,
            len: 0,
        }
    }

    /// Takes more of the message.
    pub fn update(&mut self, mut data: &[u8]) {
        self.len = self.len.wrapping_add(data.len() as u64);
        if self.filled > 0 {
            let take = data.len().min(BLOCK - self.filled);
            self.pending[self.filled..self.filled + take].copy_from_slice(&data[..take]);
            self.filled += take;
            data = &data[take..];
            if self.filled < BLOCK {
                return;
            }
            let block = self.pending;
            compress(&mut self.state, &block);
            self.filled = 0;
        }
        let (blocks, rest) = data.as_chunks::<BLOCK>();
        for block in blocks {
            compress(&mut self.state, block);
        }
        self.pending[..rest.len()].copy_from_slice(rest);
        self.filled = rest.len();
    }

    /// The digest of everything taken.
    pub fn finish(mut self) -> Hash256 {
        // Padding: a one bit, zeros up to 8 bytes short of a block boundary,
        // then the message length in bits, big-endian.
        let bits = self.len.wrapping_mul(8);
        let mut block = self.pending;
        block[self.filled] = 0x80;
        block[self.filled + 1..].fill(0);
        if self.filled + 1 > BLOCK - 8 {
            compress(&mut self.state, &block);
            block = [0; BLOCK];
        }
        block[BLOCK - 8..].copy_from_slice(&bits.to_be_bytes());
        compress(&mut self.state, &block);
        let mut out = [0u8; 32];
        for (bytes, word) in out.as_chunks_mut::<4>().0.iter_mut().zip(self.state) {
            *bytes = word.to_be_bytes();
        }
        Hash256(out)
    }
}

/// Folds one block into the state (FIPS 180-4 §6.2.2).
fn compress(state: &mut [u32; 8], block: &[u8; BLOCK]) {
    let mut w = [0u32; 64];
    for (word, bytes) in w.iter_mut().zip(block.as_chunks::<4>().0) {
        *word = u32::from_be_bytes(*bytes);
    }
    for t in 16..64 {
        let s0 = w[t - 15].rotate_right(7) ^ w[t - 15].rotate_right(18) ^ (w[t - 15] >> 3);
        let s1 = w[t - 2].rotate_right(17) ^ w[t - 2].rotate_right(19) ^ (w[t - 2] >> 10);
        w[t] = w[t - 16]
            .wrapping_add(s0)
            .wrapping_add(w[t - 7])
            .wrapping_add(s1);
    }
    let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
    for t in 0..64 {
        let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
        let choose = (e & f) ^ (!e & g);
        let t1 = h
            .wrapping_add(s1)
            .wrapping_add(choose)
            .wrapping_add(K[t])
            .wrapping_add(w[t]);
        let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
        let majority = (a & b) ^ (a & c) ^ (b & c);
        let t2 = s0.wrapping_add(majority);
        h = g;
        g = f;
        f = e;
        e = d.wrapping_add(t1);
        d = c;
        c = b;
        b = a;
        a = t1.wrapping_add(t2);
    }
    for (word, add) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
        *word = word.wrapping_add(add);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The largest `x` with `x^power <= n`.
    fn integer_root(n: u128, power: u32) -> u128 {
        let (mut lo, mut hi) = (0u128, 1u128 << (127 / power));
        while lo < hi {
            let mid = lo + (hi - lo).div_ceil(2);
            if mid.checked_pow(power).is_some_and(|p| p <= n) {
                lo = mid
            } else {
                hi = mid - 1
            }
        }
        lo
    }

    fn primes(count: usize) -> Vec<u128> {
        let mut found: Vec<u128> = Vec::new();
        let mut n = 2;
        while found.len() < count {
            if found.iter().all(|p| n % p != 0) {
                found.push(n);
            }
            n += 1;
        }
        found
    }

    /// The tables are what the standard says they are: roots of primes,
    /// worked out here in integers. floor(cbrt(p) * 2^32) is the integer cube
    /// root of p * 2^96, and its low 32 bits are the fraction.
    #[test]
    fn constants_are_roots_of_primes() {
        let primes = primes(64);
        for (i, &p) in primes.iter().enumerate() {
            assert_eq!(K[i], integer_root(p << 96, 3) as u32, "K[{i}]");
        }
        for (i, &p) in primes.iter().take(8).enumerate() {
            assert_eq!(INITIAL[i], integer_root(p << 64, 2) as u32, "INITIAL[{i}]");
        }
    }

    /// The test vectors of FIPS 180-2 appendix B and the empty message.
    #[test]
    fn published_vectors() {
        let cases: [(&[u8], &str); 3] = [
            (
                b"",
                "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            ),
            (
                b"abc",
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            ),
            (
                b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq",
                "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1",
            ),
        ];
        for (message, digest) in cases {
            assert_eq!(Hash256::of(message).to_string(), digest);
        }
        let million = vec![b'a'; 1_000_000];
        assert_eq!(
            Hash256::of(&million).to_string(),
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
        );
    }

    /// However the message is cut into pieces, the digest is that of the
    /// whole. Lengths around 55, 56 and 64 are where the padding changes
    /// shape.
    #[test]
    fn pieces_hash_as_the_whole() {
        let data: Vec<u8> = (0..300u32).map(|i| (i * 31 + 7) as u8).collect();
        for len in [0, 1, 54, 55, 56, 57, 63, 64, 65, 119, 120, 128, 300] {
            let whole = Hash256::of(&data[..len]);
            for cut in [1, 3, 63, 64, 65] {
                let mut hasher = Sha256::new();
                for piece in data[..len].chunks(cut) {
                    hasher.update(piece);
                }
                assert_eq!(hasher.finish(), whole, "len {len} cut {cut}");
            }
        }
    }
}
