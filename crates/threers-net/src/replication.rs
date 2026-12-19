//! Keeping each client's copy of the world in step with the server's.
//!
//! Neither side here touches a connection. The server side turns a world
//! into messages for one client; the client side turns messages back into
//! snapshots. Which channel carries what is the caller's wiring, and it
//! matters:
//!
//! - The **snapshot** goes on an unreliable-sequenced channel. It is a
//!   difference from the newest snapshot that client has said it holds, so
//!   losing one costs nothing but the wait for the next, and a change keeps
//!   being sent until a snapshot containing it is acknowledged. A client
//!   that has acknowledged nothing recent is sent the whole state.
//! - The **journal** goes on a reliable-ordered channel: one message each
//!   time an entity enters or leaves what the client is shown. Snapshots
//!   alone would get the set of entities right eventually, but an entity
//!   that came and went between two snapshots the client happened to
//!   receive would never have existed for it. The journal reports every
//!   entity that was relevant at any replicated tick, once, in order, with
//!   the state it started with.
//!
//! The client acknowledges snapshots by tick, in whatever it sends back
//! (see [`ClientFrame`](crate::ClientFrame)).

use crate::bits::{BitReader, BitWriter};
use crate::component::{EntityState, Registry};
use crate::delta::{self, decode_snapshot, encode_snapshot, SnapshotHeader};
use crate::error::ReplError;
use crate::world::{EntityId, Snapshot, World};
use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

/// Limits both replication sides work within.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReplicationConfig {
    /// How many ticks old a baseline may be. The server keeps this many
    /// ticks of what it sent each client and the client this many of what
    /// it received, and the two must agree: a client that kept fewer would
    /// be sent differences from snapshots it had thrown away. 64 ticks is
    /// about a second at 60 Hz; a client silent for longer gets full state.
    pub max_baseline_age: u32,
    /// `false` sends every snapshot whole. For measuring what the
    /// compression saves.
    pub delta: bool,
    /// The most entities a client will accept in one snapshot.
    pub max_entities: usize,
}

impl Default for ReplicationConfig {
    fn default() -> Self {
        Self {
            max_baseline_age: 64,
            delta: true,
            max_entities: 65_536,
        }
    }
}

/// An entity entering or leaving a client's view of the world.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LifecycleEvent {
    Spawned {
        id: EntityId,
        /// The server tick at which the client was first shown it.
        tick: u32,
        /// Its components at that tick.
        state: EntityState,
    },
    Despawned {
        id: EntityId,
        /// The first server tick at which the client was no longer shown it.
        tick: u32,
        /// `true` if the entity was destroyed, `false` if it still exists
        /// and only stopped being relevant to this client.
        destroyed: bool,
    },
}

impl LifecycleEvent {
    fn encode(&self, registry: &Registry) -> Vec<u8> {
        let mut w = BitWriter::new();
        match self {
            Self::Spawned { id, tick, state } => {
                w.write_bool(true);
                w.write_varint(id.0 as u64);
                w.write_varint(*tick as u64);
                delta::write_entity(&mut w, registry, state);
            }
            Self::Despawned {
                id,
                tick,
                destroyed,
            } => {
                w.write_bool(false);
                w.write_varint(id.0 as u64);
                w.write_varint(*tick as u64);
                w.write_bool(*destroyed);
            }
        }
        w.finish()
    }

    /// Reads a journal message.
    pub fn decode(message: &[u8], registry: &Registry) -> Result<Self, ReplError> {
        let mut r = BitReader::new(message);
        let spawned = r.read_bool()?;
        let id = EntityId(r.read_varint_u32()?);
        let tick = r.read_varint_u32()?;
        Ok(if spawned {
            Self::Spawned {
                id,
                tick,
                state: delta::read_entity(&mut r, registry)?,
            }
        } else {
            Self::Despawned {
                id,
                tick,
                destroyed: r.read_bool()?,
            }
        })
    }
}

/// What to send one client for one tick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outgoing {
    /// For the unreliable-sequenced channel.
    pub snapshot: Vec<u8>,
    /// For the reliable-ordered channel, in this order. Usually empty.
    pub journal: Vec<Vec<u8>>,
    /// The tick the snapshot is a difference from, if it is one.
    pub baseline: Option<u32>,
}

#[derive(Debug)]
struct ClientView {
    /// What was sent, oldest first, back to the acknowledged baseline.
    history: VecDeque<(u32, Snapshot)>,
    /// The newest tick the client has said it holds.
    acked: Option<u32>,
    /// The tick of the last snapshot built, and what it showed.
    last: Option<(u32, Snapshot)>,
    input_ack: u32,
}

/// The server's side of replication, for clients keyed by `K` — an
/// [`Addr`](crate::Addr), a player id, whatever the game uses.
#[derive(Debug)]
pub struct ReplicationServer<K: Ord + Copy> {
    registry: Arc<Registry>,
    config: ReplicationConfig,
    clients: BTreeMap<K, ClientView>,
}

impl<K: Ord + Copy> ReplicationServer<K> {
    pub fn new(registry: Arc<Registry>, config: ReplicationConfig) -> Self {
        Self {
            registry,
            config,
            clients: BTreeMap::new(),
        }
    }

    /// Starts replicating to a client, from nothing. Adding one that is
    /// already there starts it over.
    pub fn add_client(&mut self, client: K) {
        self.clients.insert(
            client,
            ClientView {
                history: VecDeque::new(),
                acked: None,
                last: None,
                input_ack: 0,
            },
        );
    }

    pub fn remove_client(&mut self, client: K) -> bool {
        self.clients.remove(&client).is_some()
    }

    /// Clients being replicated to, in key order.
    pub fn clients(&self) -> impl Iterator<Item = K> + '_ {
        self.clients.keys().copied()
    }

    /// Records that the client holds the snapshot of `tick`. Ticks the
    /// server has no record of sending — too old, or never sent — are
    /// ignored, so a client cannot talk the server into a baseline that
    /// does not exist.
    pub fn acknowledge(&mut self, client: K, tick: u32) -> Result<(), ReplError> {
        let view = self
            .clients
            .get_mut(&client)
            .ok_or(ReplError::UnknownClient)?;
        let newer = view.acked.is_none_or(|acked| tick > acked);
        if newer && view.history.iter().any(|(t, _)| *t == tick) {
            view.acked = Some(tick);
            // Nothing older can be a baseline again.
            while view.history.front().is_some_and(|(t, _)| *t < tick) {
                view.history.pop_front();
            }
        }
        Ok(())
    }

    /// The newest tick the client has acknowledged.
    pub fn acknowledged(&self, client: K) -> Option<u32> {
        self.clients.get(&client)?.acked
    }

    /// Sets the input sequence number the client's next snapshots will
    /// carry: the last of its inputs the simulation has applied.
    pub fn set_input_ack(&mut self, client: K, sequence: u32) -> Result<(), ReplError> {
        self.clients
            .get_mut(&client)
            .ok_or(ReplError::UnknownClient)?
            .input_ack = sequence;
        Ok(())
    }

    /// Builds what to send `client` for `tick`.
    ///
    /// `relevant` is the interest filter: it is asked about every entity in
    /// the world and the client is shown only those it says yes to. An
    /// entity that stops being relevant is removed from the client's world
    /// exactly as if it had been destroyed (the journal says which), and
    /// one that becomes relevant again is created afresh.
    ///
    /// Ticks must increase from one call to the next for the same client.
    pub fn build(
        &mut self,
        client: K,
        tick: u32,
        world: &World,
        relevant: &mut dyn FnMut(EntityId, &EntityState) -> bool,
    ) -> Result<Outgoing, ReplError> {
        let view = self
            .clients
            .get_mut(&client)
            .ok_or(ReplError::UnknownClient)?;
        if let Some((last, _)) = &view.last
            && tick <= *last
        {
            return Err(ReplError::StaleTick { tick, last: *last });
        }
        let current = world.snapshot().filtered(relevant);

        let mut journal = Vec::new();
        let empty = BTreeMap::new();
        let shown = view.last.as_ref().map_or(&empty, |(_, s)| &s.entities);
        for id in shown.keys() {
            if !current.entities.contains_key(id) {
                let event = LifecycleEvent::Despawned {
                    id: *id,
                    tick,
                    destroyed: !world.contains(*id),
                };
                journal.push(event.encode(&self.registry));
            }
        }
        for (id, state) in &current.entities {
            if !shown.contains_key(id) {
                let event = LifecycleEvent::Spawned {
                    id: *id,
                    tick,
                    state: EntityState::clone(state),
                };
                journal.push(event.encode(&self.registry));
            }
        }

        let max_age = self.config.max_baseline_age;
        while view
            .history
            .front()
            .is_some_and(|(t, _)| tick - *t > max_age)
        {
            view.history.pop_front();
        }
        let baseline = view
            .acked
            .filter(|_| self.config.delta)
            .and_then(|acked| view.history.iter().find(|(t, _)| *t == acked))
            .map(|(t, snapshot)| (*t, snapshot));
        let snapshot = encode_snapshot(tick, view.input_ack, baseline, &current);
        let baseline = baseline.map(|(t, _)| t);
        view.history.push_back((tick, current.clone()));
        view.last = Some((tick, current));
        Ok(Outgoing {
            snapshot,
            journal,
            baseline,
        })
    }
}

/// The client's side of replication: the snapshots it holds.
#[derive(Debug)]
pub struct ReplicationClient {
    registry: Arc<Registry>,
    config: ReplicationConfig,
    /// Oldest first.
    history: VecDeque<(u32, Snapshot)>,
}

impl ReplicationClient {
    pub fn new(registry: Arc<Registry>, config: ReplicationConfig) -> Self {
        Self {
            registry,
            config,
            history: VecDeque::new(),
        }
    }

    /// Takes a snapshot message. `Ok(Some(header))` means a new snapshot was
    /// decoded and is now [`latest`](Self::latest); `Ok(None)` means the
    /// message was for a tick no newer than one already held and was
    /// skipped. On an error nothing changes — in particular the tick is not
    /// acknowledged, so the server's next snapshot will not build on it.
    pub fn on_snapshot(&mut self, message: &[u8]) -> Result<Option<SnapshotHeader>, ReplError> {
        let header = SnapshotHeader::peek(message)?;
        if self.history.back().is_some_and(|(t, _)| header.tick <= *t) {
            return Ok(None);
        }
        let baseline = match header.baseline {
            None => None,
            Some(base) => Some(
                self.history
                    .iter()
                    .find(|(t, _)| *t == base)
                    .map(|(_, snapshot)| snapshot)
                    .ok_or(ReplError::MissingBaseline {
                        tick: header.tick,
                        baseline: base,
                    })?,
            ),
        };
        let (header, snapshot) =
            decode_snapshot(message, &self.registry, baseline, self.config.max_entities)?;
        // Keep every tick the server may still use as a baseline: it never
        // uses one more than `max_baseline_age` behind the tick it sends,
        // and it sends nothing older than this one from now on.
        let max_age = self.config.max_baseline_age;
        while self
            .history
            .front()
            .is_some_and(|(t, _)| header.tick - *t > max_age)
        {
            self.history.pop_front();
        }
        self.history.push_back((header.tick, snapshot));
        Ok(Some(header))
    }

    /// Takes a journal message.
    pub fn on_journal(&self, message: &[u8]) -> Result<LifecycleEvent, ReplError> {
        LifecycleEvent::decode(message, &self.registry)
    }

    /// The newest snapshot held and its tick.
    pub fn latest(&self) -> Option<(u32, &Snapshot)> {
        self.history.back().map(|(t, s)| (*t, s))
    }

    /// The tick to acknowledge to the server: the newest held.
    pub fn ack_tick(&self) -> Option<u32> {
        self.history.back().map(|(t, _)| *t)
    }

    /// The snapshot of a tick, if it is still held.
    pub fn snapshot(&self, tick: u32) -> Option<&Snapshot> {
        self.history
            .iter()
            .find(|(t, _)| *t == tick)
            .map(|(_, s)| s)
    }

    pub fn registry(&self) -> &Arc<Registry> {
        &self.registry
    }
}
