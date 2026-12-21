//! Replication for threers games: snapshots, delta compression, reliable and
//! unreliable channels over any transport, prediction and rollback.
//!
//! The crate is layers, each usable without the ones above it. None reads a
//! clock, and only [`UdpTransport`] opens a socket:
//!
//! 1. [`BitWriter`] and [`BitReader`] — the wire format: bit-packed
//!    integers, varints, quantised floats, smallest-three quaternions.
//!    Reading is checked throughout and returns [`BitError`].
//! 2. [`Transport`] — datagrams out and in. [`SimNetwork`] is one in memory
//!    that loses, delays, repeats and reorders them from a seed;
//!    [`UdpTransport`] is a real socket.
//! 3. [`Connection`], and [`Client`] and [`Server`] around it — a
//!    handshake, timeouts, round-trip estimation, and two kinds of channel:
//!    unreliable-sequenced and reliable-ordered, both of which fragment
//!    messages larger than a packet.
//! 4. [`Registry`], [`World`], [`ReplicationServer`] and
//!    [`ReplicationClient`] — entities with replicated components,
//!    snapshots of them, and per-client delta compression against the last
//!    snapshot each client acknowledged, behind a relevance filter.
//! 5. [`InterpolationBuffer`] for other players' entities and [`Predictor`]
//!    for the player's own, with [`InputQueue`] on the server.
//!
//! Time is a number the caller passes in — microseconds as [`Micros`] for
//! the connection layer — so a whole client-server session runs in one
//! thread in a test, the same way every time. The README has one.

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeExample;

mod bits;
mod client;
mod component;
mod config;
mod connection;
mod delta;
mod error;
mod fragment;
mod input;
mod interpolation;
mod packet;
mod prediction;
pub mod quant;
mod reliable;
mod replication;
mod rtt;
mod server;
mod transport;
#[cfg(not(target_arch = "wasm32"))]
mod udp;
mod unreliable;
mod world;

/// Time in microseconds, from whatever zero the caller likes.
pub type Micros = u64;

pub use bits::{BitReader, BitWriter};
pub use client::Client;
pub use component::{Blob, Component, Encode, EntityState, Registry, MAX_COMPONENTS};
pub use config::{
    ChannelKind, ConnectionConfig, CHANNEL_RELIABLE, CHANNEL_UNRELIABLE, MIN_PACKET_SIZE,
};
pub use connection::{Connection, ConnectionState, ConnectionStats, DisconnectReason};
pub use delta::{decode_snapshot, encode_snapshot, SnapshotHeader};
pub use error::{
    BitError, ConfigError, PacketError, PredictionError, ReplError, SendError, TransportError,
};
pub use input::{ClientFrame, InputQueue, MAX_FRAME_INPUTS};
pub use interpolation::{Bracket, Interpolate, InterpolationBuffer, InterpolationConfig};
pub use prediction::{Predictor, Reconciliation, Simulation};
pub use replication::{
    LifecycleEvent, Outgoing, ReplicationClient, ReplicationConfig, ReplicationServer,
};
pub use rtt::RttEstimator;
pub use server::{Server, ServerConfig, ServerEvent, ServerStats};
pub use transport::{Addr, LinkConditions, SimEndpoint, SimNetwork, SimStats, Transport};
#[cfg(not(target_arch = "wasm32"))]
pub use udp::UdpTransport;
pub use world::{EntityId, Snapshot, World};
