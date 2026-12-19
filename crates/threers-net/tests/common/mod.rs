//! Components and helpers the integration tests share.
#![allow(dead_code)]

use std::sync::Arc;
use threers_math::{Rng, Vector3};
use threers_net::{BitError, BitReader, BitWriter, Component, Encode, Registry};

/// A position on a 16-bit grid across a kilometre: 15.6 mm steps.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Position(pub Vector3);

pub const WORLD_MIN: f32 = -512.0;
pub const WORLD_MAX: f32 = 512.0;

impl Encode for Position {
    fn encode(&self, w: &mut BitWriter) {
        w.write_vector3_quantized(self.0, WORLD_MIN, WORLD_MAX, 16);
    }
    fn decode(r: &mut BitReader<'_>) -> Result<Self, BitError> {
        Ok(Self(r.read_vector3_quantized(WORLD_MIN, WORLD_MAX, 16)?))
    }
}
impl Component for Position {
    const NAME: &'static str = "position";
}

/// 0 to 100, in the seven bits that takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Health(pub u8);

impl Encode for Health {
    fn encode(&self, w: &mut BitWriter) {
        w.write_ranged(self.0 as i64, 0, 100);
    }
    fn decode(r: &mut BitReader<'_>) -> Result<Self, BitError> {
        Ok(Self(r.read_ranged(0, 100)? as u8))
    }
}
impl Component for Health {
    const NAME: &'static str = "health";
}

/// A component whose encoded length varies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Label(pub Vec<u8>);

impl Encode for Label {
    fn encode(&self, w: &mut BitWriter) {
        w.write_varint(self.0.len() as u64);
        for &b in &self.0 {
            w.write_u8(b);
        }
    }
    fn decode(r: &mut BitReader<'_>) -> Result<Self, BitError> {
        let len = r.read_len(32)?;
        let mut bytes = Vec::with_capacity(len);
        for _ in 0..len {
            bytes.push(r.read_u8()?);
        }
        Ok(Self(bytes))
    }
}
impl Component for Label {
    const NAME: &'static str = "label";
}

/// A component that is its own presence: no bits at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frozen;

impl Encode for Frozen {
    fn encode(&self, _: &mut BitWriter) {}
    fn decode(_: &mut BitReader<'_>) -> Result<Self, BitError> {
        Ok(Self)
    }
}
impl Component for Frozen {
    const NAME: &'static str = "frozen";
}

pub fn registry() -> Arc<Registry> {
    let mut registry = Registry::new();
    registry.register::<Position>().unwrap();
    registry.register::<Health>().unwrap();
    registry.register::<Label>().unwrap();
    registry.register::<Frozen>().unwrap();
    Arc::new(registry)
}

pub fn random_position(rng: &mut Rng) -> Position {
    Position(Vector3::new(
        rng.range(-400.0, 400.0),
        rng.range(-400.0, 400.0),
        rng.range(-400.0, 400.0),
    ))
}

pub fn random_bytes(rng: &mut Rng, len: usize) -> Vec<u8> {
    (0..len).map(|_| rng.next_u32() as u8).collect()
}
