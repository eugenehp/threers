//! Random numbers as a function of who is asking, not of when.
//!
//! A particle's random attributes are hashed from the effect's seed, the
//! spawn module that made it and its number among that module's particles.
//! Nothing is drawn from a stream, so nothing depends on the order particles
//! are made in or on how time was cut into frames — and the GPU, where a
//! thousand particles are born at once with no order at all, computes the
//! same numbers the CPU does. That is why this crate does not use
//! [`threers_math::Rng`] for particles: a sequential generator would tie the
//! result to the order of the draws.
//!
//! Everything is 32-bit integer arithmetic that wraps, which WGSL defines
//! exactly as Rust's `wrapping_*` does; the results agree bit for bit.

/// The PCG hash of one word (Jarzynski and Olano, "Hash Functions for GPU
/// Rendering", 2020): one step of a linear congruential generator, then
/// PCG's RXS-M-XS output mix. A bijection on `u32`, so distinct inputs never
/// collide.
pub fn pcg(x: u32) -> u32 {
    let state = x.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
    let word = ((state >> ((state >> 28) + 4)) ^ state).wrapping_mul(277_803_737);
    (word >> 22) ^ word
}

/// The key all of one particle's random numbers hang from. `index` is the
/// particle's number among those its spawner has made, from 0.
pub fn particle_key(seed: u32, spawner: u32, index: u32) -> u32 {
    pcg(index ^ pcg(spawner.wrapping_add(pcg(seed))))
}

/// The `channel`-th random number of a key, uniform in `[0, 1)`.
///
/// The top 24 bits of the hash, because that is how many an `f32` mantissa
/// holds: every value is exact and 1.0 cannot come out. The channel is
/// spread by the golden-ratio constant first so that neighbouring channels
/// feed the hash inputs that differ in many bits.
pub fn rand(key: u32, channel: u32) -> f32 {
    (pcg(key ^ channel.wrapping_mul(0x9E37_79B9)) >> 8) as f32 * (1.0 / 16_777_216.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The same hash written out in 64-bit arithmetic with explicit
    /// reductions, from the paper's listing.
    fn pcg_wide(x: u32) -> u32 {
        const M: u64 = 1 << 32;
        let state = (x as u64 * 747_796_405 + 2_891_336_453) % M;
        let shift = (state >> 28) + 4;
        let word = (((state >> shift) ^ state) * 277_803_737) % M;
        (((word >> 22) ^ word) % M) as u32
    }

    #[test]
    fn pcg_wraps_the_way_the_wide_arithmetic_reduces() {
        for x in (0..200_000u32).chain([u32::MAX, u32::MAX - 1, 0x8000_0000, 0x7FFF_FFFF]) {
            let x = x.wrapping_mul(0x0101_0101);
            assert_eq!(pcg(x), pcg_wide(x));
        }
    }

    #[test]
    fn pcg_does_not_collide() {
        let mut seen: Vec<u32> = (0..1_000_000u32).map(pcg).collect();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), 1_000_000);
    }

    #[test]
    fn rand_is_uniform_in_the_half_open_unit_interval() {
        // 64 buckets of 4096 expected each. The chi-square statistic of a
        // uniform source has mean 63 and standard deviation about 11; a
        // counter, a constant or a biased hash is in the thousands.
        const N: u32 = 64 * 4096;
        let mut buckets = [0u32; 64];
        let mut sum = 0.0f64;
        for index in 0..N {
            let r = rand(particle_key(7, 3, index), 5);
            assert!((0.0..1.0).contains(&r));
            buckets[(r * 64.0) as usize] += 1;
            sum += r as f64;
        }
        let chi2: f64 = buckets
            .iter()
            .map(|&b| (b as f64 - 4096.0).powi(2) / 4096.0)
            .sum();
        assert!(chi2 < 130.0, "chi-square {chi2}");
        assert!((sum / N as f64 - 0.5).abs() < 0.005);
    }

    #[test]
    fn channels_and_neighbours_are_uncorrelated() {
        // The correlation of two independent uniform samples over n pairs is
        // within a few 1/sqrt(n) of zero: here 1/sqrt(100000) is 0.003.
        let corr = |a: &dyn Fn(u32) -> f32, b: &dyn Fn(u32) -> f32| {
            let n = 100_000u32;
            let (mut sab, mut sa, mut sb) = (0.0f64, 0.0f64, 0.0f64);
            for i in 0..n {
                let (x, y) = (a(i) as f64, b(i) as f64);
                sab += x * y;
                sa += x;
                sb += y;
            }
            let n = n as f64;
            (sab / n - sa / n * sb / n) * 12.0
        };
        let key = |i| particle_key(1, 0, i);
        assert!(corr(&|i| rand(key(i), 0), &|i| rand(key(i), 1)).abs() < 0.015);
        assert!(corr(&|i| rand(key(i), 0), &|i| rand(key(i + 1), 0)).abs() < 0.015);
        assert!(
            corr(&|i| rand(particle_key(1, 0, i), 0), &|i| rand(
                particle_key(1, 1, i),
                0
            ))
            .abs()
                < 0.015
        );
        assert!(
            corr(&|i| rand(particle_key(1, 0, i), 0), &|i| rand(
                particle_key(2, 0, i),
                0
            ))
            .abs()
                < 0.015
        );
    }
}
