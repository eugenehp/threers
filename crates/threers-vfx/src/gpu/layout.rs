//! The bytes of the kernel's buffers, written and read without a GPU.
//!
//! WGSL fixes where every field of a struct sits; these functions put the
//! same fields at the same offsets by hand, little-endian as every GPU this
//! runs on is. `tests/wgsl.rs` checks the offsets against the ones naga
//! computes from the shader.

use crate::effect::MAX_SPAWNERS;
use crate::particle::Particle;
use crate::schedule::{Batch, FramePlan};
use threers_math::Vector3;

/// The size of one `VfxParticle` in the storage buffer.
pub const PARTICLE_SIZE: usize = 80;
/// The size of the `VfxCounters` buffer: tickets drawn, then particles alive.
pub const COUNTERS_SIZE: usize = 8;

/// Bytes of `VfxParams` before its batch array.
const PARAMS_HEADER: usize = 16;
/// Bytes of one `VfxBatch`: five fields padded to a multiple of 16, as a
/// uniform buffer requires of an array's elements.
const BATCH_SIZE: usize = 32;

/// The size of the uniform buffer for a kernel with `batch_slots` batches.
/// No effect has more than [`MAX_SPAWNERS`], so a larger count is read as
/// that many: the size cannot be driven to gigabytes by a wild argument.
pub fn params_size(batch_slots: u32) -> usize {
    PARAMS_HEADER + BATCH_SIZE * (batch_slots as usize).min(MAX_SPAWNERS)
}

fn put(bytes: &mut [u8], offset: usize, word: [u8; 4]) {
    bytes[offset..offset + 4].copy_from_slice(&word);
}

fn f32_at(bytes: &[u8], offset: usize) -> f32 {
    f32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

fn u32_at(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

/// One frame's `VfxParams`: the time step, the time at the frame's start,
/// the seed, the number of births and each spawner's batch.
///
/// The buffer always has `batch_slots` batches. A plan with fewer leaves the
/// rest empty; one with more — a plan from a different effect — has the
/// surplus ignored, and its births are not counted.
pub fn params_bytes(plan: &FramePlan, seed: u32, batch_slots: u32) -> Vec<u8> {
    let batch_slots = batch_slots.min(MAX_SPAWNERS as u32);
    let mut bytes = vec![0u8; params_size(batch_slots)];
    let batches = || plan.batches.iter().take(batch_slots as usize);
    let total = batches().fold(0u32, |sum, b| sum.saturating_add(b.count));
    put(&mut bytes, 0, plan.dt.to_le_bytes());
    put(&mut bytes, 4, plan.time.to_le_bytes());
    put(&mut bytes, 8, seed.to_le_bytes());
    put(&mut bytes, 12, total.to_le_bytes());
    for slot in 0..batch_slots as usize {
        let b = plan.batches.get(slot).copied().unwrap_or(Batch::EMPTY);
        let at = PARAMS_HEADER + BATCH_SIZE * slot;
        put(&mut bytes, at, b.first.to_le_bytes());
        put(&mut bytes, at + 4, b.count.to_le_bytes());
        // The shader divides by the group.
        put(&mut bytes, at + 8, b.group.max(1).to_le_bytes());
        put(&mut bytes, at + 16, b.age0.to_le_bytes());
        put(&mut bytes, at + 20, b.age_step.to_le_bytes());
    }
    bytes
}

/// A particle as the storage buffer holds it, to seed a buffer or to compare
/// against one read back.
pub fn particle_bytes(p: &Particle) -> [u8; PARTICLE_SIZE] {
    let mut bytes = [0u8; PARTICLE_SIZE];
    let floats = [
        (0, p.position.x),
        (4, p.position.y),
        (8, p.position.z),
        (12, p.age),
        (16, p.velocity.x),
        (20, p.velocity.y),
        (24, p.velocity.z),
        (28, p.lifetime),
        (64, p.size),
        (68, p.base_size),
    ];
    for (offset, value) in floats {
        put(&mut bytes, offset, value.to_le_bytes());
    }
    for k in 0..4 {
        put(&mut bytes, 32 + 4 * k, p.color[k].to_le_bytes());
        put(&mut bytes, 48 + 4 * k, p.base_color[k].to_le_bytes());
    }
    put(&mut bytes, 72, p.index.to_le_bytes());
    put(&mut bytes, 76, p.tag.to_le_bytes());
    bytes
}

/// Reads back one particle from the first [`PARTICLE_SIZE`] bytes of a
/// slice; `None` if it is shorter than that.
pub fn particle_from_bytes(bytes: &[u8]) -> Option<Particle> {
    let b = bytes.get(..PARTICLE_SIZE)?;
    Some(Particle {
        position: Vector3::new(f32_at(b, 0), f32_at(b, 4), f32_at(b, 8)),
        age: f32_at(b, 12),
        velocity: Vector3::new(f32_at(b, 16), f32_at(b, 20), f32_at(b, 24)),
        lifetime: f32_at(b, 28),
        color: std::array::from_fn(|k| f32_at(b, 32 + 4 * k)),
        base_color: std::array::from_fn(|k| f32_at(b, 48 + 4 * k)),
        size: f32_at(b, 64),
        base_size: f32_at(b, 68),
        index: u32_at(b, 72),
        tag: u32_at(b, 76),
    })
}

/// Reads the counters buffer after a dispatch: `(tickets, alive)`. Births
/// that happened are `min(tickets, plan.total())` — every empty slot draws a
/// ticket whether or not there is a birth left for it. `None` if the slice is
/// shorter than [`COUNTERS_SIZE`].
pub fn counters_from_bytes(bytes: &[u8]) -> Option<(u32, u32)> {
    let b = bytes.get(..COUNTERS_SIZE)?;
    Some((u32_at(b, 0), u32_at(b, 4)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_particle_survives_the_round_trip() {
        let p = Particle {
            position: Vector3::new(1.0, -2.0, 3.5),
            velocity: Vector3::new(0.25, 9.0, -7.0),
            age: 0.125,
            lifetime: 4.0,
            color: [0.1, 0.2, 0.3, 0.4],
            base_color: [0.5, 0.6, 0.7, 0.8],
            size: 2.0,
            base_size: 3.0,
            index: 0xDEAD_BEEF,
            tag: 7,
        };
        let bytes = particle_bytes(&p);
        assert_eq!(particle_from_bytes(&bytes), Some(p));
        assert_eq!(particle_from_bytes(&bytes[..79]), None);
        // A zeroed buffer is a buffer of empty slots.
        assert_eq!(
            particle_from_bytes(&[0u8; PARTICLE_SIZE]),
            Some(Particle::DEAD)
        );
    }

    #[test]
    fn params_hold_the_plan() {
        let plan = FramePlan {
            time: 2.5,
            dt: 0.125,
            batches: vec![
                Batch {
                    first: 10,
                    count: 3,
                    group: 1,
                    age0: 0.1,
                    age_step: -0.03,
                },
                Batch {
                    first: 6,
                    count: 6,
                    group: 3,
                    age0: 0.05,
                    age_step: -0.02,
                },
            ],
        };
        let bytes = params_bytes(&plan, 99, 3);
        assert_eq!(bytes.len(), params_size(3));
        assert_eq!(
            (
                f32_at(&bytes, 0),
                f32_at(&bytes, 4),
                u32_at(&bytes, 8),
                u32_at(&bytes, 12)
            ),
            (0.125, 2.5, 99, 9)
        );
        assert_eq!(
            (u32_at(&bytes, 48), u32_at(&bytes, 52), u32_at(&bytes, 56)),
            (6, 6, 3)
        );
        assert_eq!((f32_at(&bytes, 64), f32_at(&bytes, 68)), (0.05, -0.02));
        // The unused third slot is an empty batch with a group the shader can divide by.
        assert_eq!((u32_at(&bytes, 84), u32_at(&bytes, 88)), (0, 1));
        // Fewer slots than batches: the surplus is dropped from the total too.
        assert_eq!(u32_at(&params_bytes(&plan, 99, 1), 12), 3);
        assert_eq!(
            counters_from_bytes(&[5, 0, 0, 0, 2, 1, 0, 0]),
            Some((5, 258))
        );
        assert_eq!(counters_from_bytes(&[0; 7]), None);
    }
}
