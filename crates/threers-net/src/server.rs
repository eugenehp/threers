//! Many connections over one transport: the listening side.

use crate::config::ConnectionConfig;
use crate::connection::{Connection, ConnectionState, DisconnectReason};
use crate::error::{ConfigError, SendError};
use crate::packet::Packet;
use crate::transport::{Addr, Transport};
use crate::Micros;
use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;
use threers_math::Rng;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerConfig {
    pub connection: ConnectionConfig,
    /// Connections held at once; a handshake completed beyond this is denied.
    pub max_clients: usize,
    /// Handshakes that may be half done at once. Each is 24 bytes and an
    /// address; when the table is full new requests go unanswered until old
    /// ones expire, so a flood of forged requests — this many inside one
    /// `pending_timeout` — delays newcomers and costs nothing else. Fewer
    /// than that do no harm at all, even when they carry a real client's
    /// address: each request has its own entry, and a forged one cannot
    /// displace the one the client is answering.
    pub max_pending: usize,
    /// How long a challenge waits for its response, in microseconds.
    pub pending_timeout: Micros,
    /// Seeds the challenge salts. Use something unpredictable in production.
    pub seed: u64,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            connection: ConnectionConfig::default(),
            max_clients: 64,
            max_pending: 256,
            pending_timeout: 5_000_000,
            seed: 0x5EED,
        }
    }
}

/// Something that happened on the server, in the order it happened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerEvent {
    Connected(Addr),
    Disconnected(Addr, DisconnectReason),
    Message {
        from: Addr,
        channel: u8,
        data: Vec<u8>,
    },
}

/// Counts of what the server could not use.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ServerStats {
    /// Datagrams dropped as malformed, mistimed or from nobody known.
    pub rejected: u64,
    /// Handshakes turned away because the server was full.
    pub denied: u64,
    /// Datagrams the transport refused to send.
    pub send_errors: u64,
}

struct Pending {
    server_salt: u64,
    created: Micros,
}

/// Accepts connections and routes datagrams to them.
///
/// A tick is [`receive`](Self::receive), then the game's own work with
/// [`poll_event`](Self::poll_event) and [`send`](Self::send), then
/// [`flush`](Self::flush). Clients are iterated in address order, so a run
/// is reproducible.
pub struct Server<T: Transport> {
    transport: T,
    config: Arc<ConnectionConfig>,
    max_clients: usize,
    max_pending: usize,
    pending_timeout: Micros,
    rng: Rng,
    connections: BTreeMap<Addr, Connection>,
    /// Challenges sent and not yet answered, by who asked and the salt they
    /// asked with. The salt is part of the key so that a request forged
    /// with a client's address — which costs its sender one datagram and no
    /// knowledge — lands beside the client's own entry and not on top of
    /// it. Keyed by address alone, one forged request per handshake
    /// interval was enough to keep that client out for good.
    pending: BTreeMap<(Addr, u64), Pending>,
    events: VecDeque<ServerEvent>,
    stats: ServerStats,
}

impl<T: Transport> Server<T> {
    pub fn new(transport: T, config: ServerConfig) -> Result<Self, ConfigError> {
        config.connection.validate()?;
        Ok(Self {
            transport,
            config: Arc::new(config.connection),
            max_clients: config.max_clients,
            max_pending: config.max_pending,
            pending_timeout: config.pending_timeout,
            rng: Rng::new(config.seed),
            connections: BTreeMap::new(),
            pending: BTreeMap::new(),
            events: VecDeque::new(),
            stats: ServerStats::default(),
        })
    }

    /// Reads everything the transport has and acts on it.
    pub fn receive(&mut self, now: Micros) {
        while let Some((from, data)) = self.transport.recv() {
            self.handle(now, from, &data);
        }
    }

    fn reply(&mut self, to: Addr, packet: Packet) {
        let bytes = packet.encode(self.config.protocol_id);
        if self.transport.send(to, &bytes).is_err() {
            self.stats.send_errors += 1;
        }
    }

    fn handle(&mut self, now: Micros, from: Addr, data: &[u8]) {
        match Packet::decode(self.config.protocol_id, data) {
            Err(_) => self.stats.rejected += 1,
            Ok(Packet::Request { client_salt }) => self.on_request(now, from, client_salt),
            Ok(Packet::Response { token }) => self.on_response(now, from, token),
            Ok(_) => {
                let Some(connection) = self.connections.get_mut(&from) else {
                    self.stats.rejected += 1;
                    return;
                };
                if connection.handle_datagram(now, data).is_err() {
                    self.stats.rejected += 1;
                }
                while let Some((channel, data)) = connection.recv() {
                    self.events.push_back(ServerEvent::Message {
                        from,
                        channel,
                        data,
                    });
                }
            }
        }
    }

    fn on_request(&mut self, now: Micros, from: Addr, client_salt: u64) {
        let timeout = self.pending_timeout;
        let key = (from, client_salt);
        // An entry past its time is as good as absent: answering from it
        // would hand out a challenge whose response is then refused.
        let known = self
            .pending
            .get(&key)
            .is_some_and(|p| now.saturating_sub(p.created) < timeout);
        if !known {
            if self.pending.len() >= self.max_pending {
                self.pending
                    .retain(|_, p| now.saturating_sub(p.created) < timeout);
            }
            if self.pending.len() >= self.max_pending && !self.pending.contains_key(&key) {
                self.stats.rejected += 1;
                return;
            }
            let server_salt = self.rng.next_u64();
            self.pending.insert(
                key,
                Pending {
                    server_salt,
                    created: now,
                },
            );
        }
        // A repeated request gets the same challenge, so that whichever copy
        // the client answers, the answer is right.
        if let Some(p) = self.pending.get(&key) {
            let challenge = Packet::Challenge {
                client_salt,
                server_salt: p.server_salt,
            };
            self.reply(from, challenge);
        }
    }

    fn on_response(&mut self, now: Micros, from: Addr, token: u64) {
        // Every challenge this address still has open; the response is good
        // if it answers any one of them.
        let open = (from, u64::MIN)..=(from, u64::MAX);
        let answered = self
            .pending
            .range(open.clone())
            .any(|((_, client_salt), p)| {
                now.saturating_sub(p.created) < self.pending_timeout
                    && client_salt ^ p.server_salt == token
            });
        if !answered {
            // Usually a repeat of a response that already connected.
            if self.connections.get(&from).map(Connection::token) != Some(token) {
                self.stats.rejected += 1;
            }
            return;
        }
        // The address has proved itself, so whatever else was open for it
        // is stale or forged.
        let stale: Vec<(Addr, u64)> = self.pending.range(open).map(|(key, _)| *key).collect();
        for key in stale {
            self.pending.remove(&key);
        }
        let replaces = self.connections.contains_key(&from);
        if !replaces && self.connections.len() >= self.max_clients {
            self.stats.denied += 1;
            self.reply(from, Packet::Denied { token });
            return;
        }
        // The configuration was validated when the server was made.
        let Ok(connection) = Connection::accept(Arc::clone(&self.config), now, token) else {
            return;
        };
        if replaces {
            // The same address has proved itself again with new salts: the
            // old connection's client is gone.
            self.events.push_back(ServerEvent::Disconnected(
                from,
                DisconnectReason::ClosedByPeer,
            ));
        }
        self.connections.insert(from, connection);
        self.events.push_back(ServerEvent::Connected(from));
    }

    /// Sends what every connection has due, and drops the ones that have
    /// ended or gone silent.
    pub fn flush(&mut self, now: Micros) {
        let mut ended = Vec::new();
        for (&addr, connection) in self.connections.iter_mut() {
            let transport = &mut self.transport;
            let errors = &mut self.stats.send_errors;
            connection.flush(now, &mut |bytes| {
                if transport.send(addr, bytes).is_err() {
                    *errors += 1;
                }
            });
            if let ConnectionState::Disconnected(reason) = connection.state() {
                ended.push((addr, reason));
            }
        }
        for (addr, reason) in ended {
            self.connections.remove(&addr);
            self.events
                .push_back(ServerEvent::Disconnected(addr, reason));
        }
    }

    /// Queues a message for one client.
    pub fn send(&mut self, to: Addr, channel: u8, data: &[u8]) -> Result<(), SendError> {
        self.connections
            .get_mut(&to)
            .ok_or(SendError::UnknownPeer)?
            .send(channel, data)
    }

    /// The next thing that happened.
    pub fn poll_event(&mut self) -> Option<ServerEvent> {
        self.events.pop_front()
    }

    /// Closes a client's connection; the next flush says goodbye and reports
    /// it as an event.
    pub fn disconnect(&mut self, addr: Addr) {
        if let Some(connection) = self.connections.get_mut(&addr) {
            connection.close();
        }
    }

    /// Connected clients, in address order.
    pub fn clients(&self) -> impl Iterator<Item = Addr> + '_ {
        self.connections.keys().copied()
    }

    pub fn connection(&self, addr: Addr) -> Option<&Connection> {
        self.connections.get(&addr)
    }

    pub fn stats(&self) -> ServerStats {
        self.stats
    }

    pub fn transport(&self) -> &T {
        &self.transport
    }

    pub fn transport_mut(&mut self) -> &mut T {
        &mut self.transport
    }
}
