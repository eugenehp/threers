//! One particle, as both back ends see it.

use threers_math::Vector3;

/// A particle's whole state. The CPU simulation keeps these as columns and
/// the GPU as an array of `VfxParticle` structs with the same fields; this
/// is the form the per-particle functions take and return.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Particle {
    pub position: Vector3,
    pub velocity: Vector3,
    /// Seconds since birth.
    pub age: f32,
    /// Seconds from birth to death.
    pub lifetime: f32,
    /// RGBA as drawn: `base_color` times any colour-over-life gradient.
    pub color: [f32; 4],
    /// The colour it was born with.
    pub base_color: [f32; 4],
    /// Diameter as drawn: `base_size` times any size-over-life curve.
    pub size: f32,
    /// The size it was born with.
    pub base_size: f32,
    /// Its number among the particles its spawner has made, from 0, wrapping
    /// after 2^32. With the spawner, the particle's identity.
    pub index: u32,
    /// 0 for a dead particle or an empty slot; otherwise one more than the
    /// position of the spawn module that made it.
    pub tag: u32,
}

impl Particle {
    /// An empty slot.
    pub const DEAD: Self = Self {
        position: Vector3::ZERO,
        velocity: Vector3::ZERO,
        age: 0.0,
        lifetime: 0.0,
        color: [0.0; 4],
        base_color: [0.0; 4],
        size: 0.0,
        base_size: 0.0,
        index: 0,
        tag: 0,
    };

    pub fn is_alive(&self) -> bool {
        self.tag != 0
    }

    /// The position of the spawn module that made it, if it is alive.
    pub fn spawner(&self) -> Option<u32> {
        self.tag.checked_sub(1)
    }
}
