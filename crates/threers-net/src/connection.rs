//! One peer's end of a connection: handshake, acknowledgements, channels.
//!
//! A [`Connection`] does no I/O. Datagrams that arrive are handed to
//! [`handle_datagram`](Connection::handle_datagram), and
//! [`flush`](Connection::flush) calls back with the datagrams to send; the
//! clock is whatever the caller passes in. [`Client`](crate::Client) and
//! [`Server`](crate::Server) wrap this around a [`Transport`](crate::Transport).
//!
//! # Handshake
//!
//! The client sends a request carrying a salt, repeated until answered. The
//! server answers with a challenge carrying a salt of its own, and keeps
//! nothing but the two salts. The client answers with their xor, which only
//! someone who received the challenge can know, and from then on that token
//! is in every packet. A forged source address therefore costs the server
//! one small table entry and a reply smaller than the request.
//!
//! # Acknowledgement
//!
//! Every payload packet has a 16-bit sequence number, and carries the newest
//! sequence its sender has received together with a bit for each of the 32
//! before that. A packet is thus acknowledged in up to 33 packets coming
//! back, and survives the loss of all but one of them. The reliable channel
//! is built on this: it remembers which fragments went in which packet.

use crate::config::{ChannelKind, ConnectionConfig};
use crate::error::{ConfigError, PacketError, SendError};
use crate::packet::{seq_diff, Packet, Payload, Section, PAYLOAD_HEADER};
use crate::reliable::{Accept, FragmentRef, ReliableReceiver, ReliableSender};
use crate::rtt::RttEstimator;
use crate::unreliable::{SequencedReceiver, SequencedSender};
use crate::Micros;
use std::collections::VecDeque;
use std::sync::Arc;

/// A packet is taken for lost, and what it carried sent again without
/// waiting for the timeout, once the peer has acknowledged another that was
/// sent at least this fraction of a round trip after it. Going by time and
/// not by count is what TCP's RACK does, and it matters here because a flush
/// can send a burst of packets at one instant: those overtake each other
/// freely on a jittery link, and none of them says anything about the
/// others. A packet delayed by more than a quarter of the round trip costs
/// a spurious resend, which the receiver discards.
const REORDER_FRACTION: u64 = 4;
/// Sent packets remembered. Only the newest 33 can still be acknowledged, so
/// this is slack for a burst of sends between acknowledgements.
const SENT_HISTORY: usize = 256;

/// Why a connection ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisconnectReason {
    /// Nothing valid arrived for the configured timeout.
    TimedOut,
    /// The peer said goodbye, or connected afresh from the same address.
    ClosedByPeer,
    /// This side closed it.
    ClosedLocally,
    /// The server had no room.
    Denied,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionState {
    /// The handshake is still going.
    Connecting,
    Connected,
    Disconnected(DisconnectReason),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Requesting,
    Responding,
    Connected,
    Closed(DisconnectReason),
}

/// Counts kept by a connection since it was made.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ConnectionStats {
    pub packets_sent: u64,
    pub bytes_sent: u64,
    /// Datagrams that decoded and belonged to this connection.
    pub packets_received: u64,
    pub bytes_received: u64,
    /// Datagrams refused: see the error [`Connection::handle_datagram`] gave.
    pub malformed: u64,
    /// Authentic packets dropped as repeats, or as too old to tell.
    pub duplicates: u64,
    /// Reliable fragments sent a second or later time.
    pub fragments_resent: u64,
    /// Messages handed to the application.
    pub messages_received: u64,
}

#[derive(Debug)]
enum Channel {
    Sequenced {
        tx: SequencedSender,
        rx: SequencedReceiver,
    },
    Reliable {
        tx: ReliableSender,
        rx: ReliableReceiver,
    },
}

#[derive(Debug)]
struct SentPacket {
    seq: u16,
    time: Micros,
    acked: bool,
    lost: bool,
    carried: Vec<FragmentRef>,
}

/// One end of a connection. See the [module documentation](self).
#[derive(Debug)]
pub struct Connection {
    config: Arc<ConnectionConfig>,
    phase: Phase,
    salt: u64,
    token: u64,
    started: Micros,
    last_recv: Micros,
    last_send: Option<Micros>,
    last_handshake: Option<Micros>,
    local_seq: u16,
    /// The newest sequence received, and a bit for it (bit 0) and each of
    /// the 63 before it.
    remote: Option<(u16, u64)>,
    /// Something arrived that the peer needs to hear was received.
    ack_pending: bool,
    sent: VecDeque<SentPacket>,
    /// When the most recently sent packet known to have arrived was sent.
    newest_acked_sent: Micros,
    rtt: RttEstimator,
    channels: Vec<Channel>,
    inbox: VecDeque<(u8, Vec<u8>)>,
    /// Disconnect packets still to send.
    goodbyes: u8,
    stats: ConnectionStats,
}

impl Connection {
    fn new(
        config: Arc<ConnectionConfig>,
        now: Micros,
        phase: Phase,
        salt: u64,
        token: u64,
    ) -> Result<Self, ConfigError> {
        config.validate()?;
        let channels = config
            .channels
            .iter()
            .map(|kind| match kind {
                ChannelKind::UnreliableSequenced => Channel::Sequenced {
                    tx: SequencedSender::default(),
                    rx: SequencedReceiver::default(),
                },
                ChannelKind::ReliableOrdered => Channel::Reliable {
                    tx: ReliableSender::default(),
                    rx: ReliableReceiver::default(),
                },
            })
            .collect();
        Ok(Self {
            config,
            phase,
            salt,
            token,
            started: now,
            last_recv: now,
            last_send: None,
            last_handshake: None,
            local_seq: 0,
            remote: None,
            ack_pending: false,
            sent: VecDeque::new(),
            newest_acked_sent: 0,
            rtt: RttEstimator::default(),
            channels,
            inbox: VecDeque::new(),
            goodbyes: 0,
            stats: ConnectionStats::default(),
        })
    }

    /// The connecting side. `salt` should be unpredictable in production —
    /// it is what stops someone else answering the challenge — and anything
    /// at all in a test.
    pub fn connect(
        config: Arc<ConnectionConfig>,
        now: Micros,
        salt: u64,
    ) -> Result<Self, ConfigError> {
        Self::new(config, now, Phase::Requesting, salt, 0)
    }

    /// The accepting side, for a peer that has already answered a challenge
    /// with `token`. [`Server`](crate::Server) calls this; it is public for
    /// servers that do their own handshake.
    pub fn accept(
        config: Arc<ConnectionConfig>,
        now: Micros,
        token: u64,
    ) -> Result<Self, ConfigError> {
        Self::new(config, now, Phase::Connected, 0, token)
    }

    pub fn state(&self) -> ConnectionState {
        match self.phase {
            Phase::Requesting | Phase::Responding => ConnectionState::Connecting,
            Phase::Connected => ConnectionState::Connected,
            Phase::Closed(reason) => ConnectionState::Disconnected(reason),
        }
    }

    pub fn is_connected(&self) -> bool {
        self.phase == Phase::Connected
    }

    /// The token both sides put in every packet; zero until the challenge
    /// has been seen.
    pub fn token(&self) -> u64 {
        self.token
    }

    pub fn config(&self) -> &ConnectionConfig {
        &self.config
    }

    pub fn stats(&self) -> ConnectionStats {
        let mut stats = self.stats;
        stats.fragments_resent = self
            .channels
            .iter()
            .map(|c| match c {
                Channel::Reliable { tx, .. } => tx.resent,
                Channel::Sequenced { .. } => 0,
            })
            .sum();
        stats
    }

    /// The round-trip estimator; see [`RttEstimator`] for what it measures.
    pub fn rtt(&self) -> &RttEstimator {
        &self.rtt
    }

    /// Reliable messages queued and not yet fully acknowledged, over all
    /// channels. Zero means the peer has everything.
    pub fn unacked_messages(&self) -> usize {
        self.channels
            .iter()
            .map(|c| match c {
                Channel::Reliable { tx, .. } => tx.pending(),
                Channel::Sequenced { .. } => 0,
            })
            .sum()
    }

    /// Bytes this connection is holding: reliable data awaiting
    /// acknowledgement, and received reliable data awaiting an earlier
    /// message.
    pub fn buffered_bytes(&self) -> usize {
        self.channels
            .iter()
            .map(|c| match c {
                Channel::Reliable { tx, rx } => tx.queued_bytes() + rx.buffered(),
                Channel::Sequenced { .. } => 0,
            })
            .sum()
    }

    /// Queues a message. It goes out at the next [`flush`](Self::flush);
    /// while the handshake is still going it waits for it.
    pub fn send(&mut self, channel: u8, data: &[u8]) -> Result<(), SendError> {
        if matches!(self.phase, Phase::Closed(_)) {
            return Err(SendError::NotConnected);
        }
        if data.len() > self.config.max_message_size {
            return Err(SendError::MessageTooLarge {
                len: data.len(),
                max: self.config.max_message_size,
            });
        }
        let fragment = self.config.fragment_size();
        let queue = self.config.max_send_queue_bytes;
        match self.channels.get_mut(channel as usize) {
            None => Err(SendError::UnknownChannel(channel)),
            Some(Channel::Sequenced { tx, .. }) => tx.push(channel, data, fragment, queue),
            Some(Channel::Reliable { tx, .. }) => tx.push(data, fragment, queue),
        }
    }

    /// The next message received, with its channel.
    pub fn recv(&mut self) -> Option<(u8, Vec<u8>)> {
        self.inbox.pop_front()
    }

    /// Ends the connection. The next flush tells the peer three times over,
    /// since nothing will be there to resend a lost goodbye.
    pub fn close(&mut self) {
        match self.phase {
            Phase::Closed(_) => {}
            Phase::Requesting => self.phase = Phase::Closed(DisconnectReason::ClosedLocally),
            Phase::Responding | Phase::Connected => {
                self.goodbyes = 3;
                self.phase = Phase::Closed(DisconnectReason::ClosedLocally);
            }
        }
    }

    /// Takes a datagram from the peer. An error means the datagram was
    /// refused and is counted in [`ConnectionStats::malformed`]. One that
    /// does not decode, or carries the wrong token, changes nothing. One
    /// that is authentic and goes wrong part way — a fragment that
    /// contradicts an earlier one, say — is not acknowledged, but the
    /// acknowledgements it carried have been read and the messages its
    /// sound pieces completed have been delivered; the peer sends those
    /// pieces again and they are dropped as repeats. No input makes this
    /// panic.
    pub fn handle_datagram(&mut self, now: Micros, data: &[u8]) -> Result<(), PacketError> {
        let result = Packet::decode(self.config.protocol_id, data)
            .and_then(|packet| self.handle_packet(now, packet));
        match result {
            Ok(()) => {
                self.stats.packets_received += 1;
                self.stats.bytes_received += data.len() as u64;
            }
            Err(_) => self.stats.malformed += 1,
        }
        result
    }

    fn handle_packet(&mut self, now: Micros, packet: Packet) -> Result<(), PacketError> {
        let check = |token: u64, expected: u64| {
            if token == expected {
                Ok(())
            } else {
                Err(PacketError::BadToken)
            }
        };
        match (packet, self.phase) {
            (
                Packet::Challenge {
                    client_salt,
                    server_salt,
                },
                Phase::Requesting | Phase::Responding,
            ) => {
                check(client_salt, self.salt)?;
                self.token = client_salt ^ server_salt;
                if self.phase == Phase::Requesting {
                    self.phase = Phase::Responding;
                    self.last_handshake = None;
                }
                self.last_recv = now;
                Ok(())
            }
            // A repeat of the challenge that got us here.
            (Packet::Challenge { client_salt, .. }, Phase::Connected) if self.salt != 0 => {
                check(client_salt, self.salt)
            }
            (Packet::Denied { token }, Phase::Responding) => {
                check(token, self.token)?;
                self.phase = Phase::Closed(DisconnectReason::Denied);
                Ok(())
            }
            (Packet::Disconnect { token }, Phase::Responding | Phase::Connected) => {
                check(token, self.token)?;
                self.phase = Phase::Closed(DisconnectReason::ClosedByPeer);
                Ok(())
            }
            (Packet::Payload(payload), Phase::Responding | Phase::Connected) => {
                check(payload.token, self.token)?;
                self.phase = Phase::Connected;
                self.last_recv = now;
                self.on_payload(now, payload)
            }
            _ => Err(PacketError::Unexpected),
        }
    }

    fn on_payload(&mut self, now: Micros, payload: Payload) -> Result<(), PacketError> {
        // What the peer has received is true whether or not this packet is a
        // repeat, so the acknowledgements are read first.
        if let Some((ack, bits)) = payload.ack {
            self.on_acks(now, ack, bits);
        }
        let received = match self.remote {
            None => (payload.seq, 1u64),
            Some((newest, bits)) => {
                let ahead = seq_diff(payload.seq, newest);
                if ahead > 0 {
                    let shifted = if ahead >= 64 { 0 } else { bits << ahead };
                    (payload.seq, shifted | 1)
                } else {
                    let behind = (-ahead) as u32;
                    if behind >= 64 || bits & (1u64 << behind) != 0 {
                        self.stats.duplicates += 1;
                        return Ok(());
                    }
                    (newest, bits | (1u64 << behind))
                }
            }
        };
        if let Some(bad) = payload
            .sections
            .iter()
            .find(|s| s.channel as usize >= self.channels.len())
        {
            return Err(PacketError::UnknownChannel(bad.channel));
        }
        let carries_data = !payload.sections.is_empty();
        let max_message = self.config.max_message_size;
        let budget = self.config.max_reassembly_bytes;
        let inbox = &mut self.inbox;
        let delivered = &mut self.stats.messages_received;
        let mut refused = false;
        let mut error = None;
        for section in payload.sections {
            let channel = section.channel;
            let outcome = match self.channels.get_mut(channel as usize) {
                None => Ok(()),
                Some(Channel::Sequenced { rx, .. }) => {
                    rx.on_section(section, max_message).map(|message| {
                        if let Some(message) = message {
                            *delivered += 1;
                            inbox.push_back((channel, message));
                        }
                    })
                }
                Some(Channel::Reliable { rx, .. }) => rx
                    .on_section(section, max_message, budget, &mut |message| {
                        *delivered += 1;
                        inbox.push_back((channel, message));
                    })
                    .map(|accept| refused |= accept == Accept::Refused),
            };
            if let Err(e) = outcome {
                error.get_or_insert(e);
            }
        }
        // A packet any part of which could not be taken is left out of the
        // record of what was received, so the peer sees it as lost and sends
        // its reliable fragments again. Taking a piece twice is harmless.
        if let Some(e) = error {
            return Err(e);
        }
        if !refused {
            self.remote = Some(received);
            self.ack_pending |= carries_data;
        }
        Ok(())
    }

    fn on_acks(&mut self, now: Micros, ack: u16, bits: u32) {
        let channels = &mut self.channels;
        for packet in self.sent.iter_mut() {
            let behind = seq_diff(ack, packet.seq);
            if behind < 0 || packet.acked {
                continue;
            }
            let hit = behind == 0 || (behind <= 32 && bits & (1u32 << (behind - 1)) != 0);
            if hit {
                packet.acked = true;
                self.newest_acked_sent = self.newest_acked_sent.max(packet.time);
                // Only the newest acknowledged packet times the round trip:
                // an older one may have been waiting in the bit field for a
                // while.
                if behind == 0 {
                    self.rtt.sample(now.saturating_sub(packet.time));
                }
                for (channel, id, index) in packet.carried.drain(..) {
                    if let Some(Channel::Reliable { tx, .. }) = channels.get_mut(channel as usize) {
                        tx.on_ack(id, index);
                    }
                }
            }
        }
        if let Some(rtt) = self.rtt.rtt() {
            let window = (rtt / REORDER_FRACTION).max(1);
            for packet in self.sent.iter_mut() {
                if packet.acked
                    || packet.lost
                    || packet.time.saturating_add(window) > self.newest_acked_sent
                {
                    continue;
                }
                packet.lost = true;
                for &(channel, id, index) in &packet.carried {
                    if let Some(Channel::Reliable { tx, .. }) = channels.get_mut(channel as usize) {
                        tx.on_lost(id, index, packet.seq);
                    }
                }
            }
        }
        while self
            .sent
            .front()
            .is_some_and(|p| p.acked || seq_diff(ack, p.seq) > 32)
        {
            self.sent.pop_front();
        }
    }

    /// Sends what is due, by calling `emit` once per datagram: handshake
    /// packets while connecting, then message pieces, acknowledgements and
    /// keep-alives. Also where timeouts are noticed. Call it once a tick.
    pub fn flush(&mut self, now: Micros, emit: &mut dyn FnMut(&[u8])) {
        let id = self.config.protocol_id;
        match self.phase {
            Phase::Requesting | Phase::Responding => {
                if now.saturating_sub(self.started) >= self.config.connect_timeout {
                    self.phase = Phase::Closed(DisconnectReason::TimedOut);
                    return;
                }
                let interval = self.config.handshake_interval;
                if self
                    .last_handshake
                    .is_none_or(|t| now.saturating_sub(t) >= interval)
                {
                    let packet = if self.phase == Phase::Requesting {
                        Packet::Request {
                            client_salt: self.salt,
                        }
                    } else {
                        Packet::Response { token: self.token }
                    };
                    self.emit(&packet.encode(id), emit);
                    self.last_handshake = Some(now);
                }
            }
            Phase::Connected => {
                if now.saturating_sub(self.last_recv) >= self.config.timeout {
                    self.phase = Phase::Closed(DisconnectReason::TimedOut);
                    return;
                }
                self.flush_payload(now, emit);
            }
            Phase::Closed(_) => {
                while self.goodbyes > 0 {
                    self.goodbyes -= 1;
                    let bytes = Packet::Disconnect { token: self.token }.encode(id);
                    self.emit(&bytes, emit);
                }
            }
        }
    }

    fn emit(&mut self, bytes: &[u8], emit: &mut dyn FnMut(&[u8])) {
        self.stats.packets_sent += 1;
        self.stats.bytes_sent += bytes.len() as u64;
        emit(bytes);
    }

    fn flush_payload(&mut self, now: Micros, emit: &mut dyn FnMut(&[u8])) {
        let config = Arc::clone(&self.config);
        let rto = self
            .rtt
            .rto(config.initial_rto, config.min_rto, config.max_rto);
        for sent in 0..config.max_packets_per_flush {
            let mut space = config.max_packet_size.saturating_sub(PAYLOAD_HEADER);
            let mut sections: Vec<Section> = Vec::new();
            let mut carried: Vec<FragmentRef> = Vec::new();
            let seq = self.local_seq;
            // Unreliable data first: it is the data that goes stale.
            for channel in self.channels.iter_mut() {
                if let Channel::Sequenced { tx, .. } = channel {
                    tx.take(&mut space, &mut sections);
                }
            }
            for (index, channel) in self.channels.iter_mut().enumerate() {
                if let Channel::Reliable { tx, .. } = channel {
                    tx.take_due(
                        index as u8,
                        now,
                        rto,
                        seq,
                        &mut space,
                        &mut sections,
                        &mut carried,
                    );
                }
            }
            let empty = sections.is_empty();
            if empty {
                let quiet = self
                    .last_send
                    .is_none_or(|t| now.saturating_sub(t) >= config.keepalive_interval);
                if sent > 0 || !(self.ack_pending || quiet) {
                    return;
                }
            }
            let payload = Payload {
                token: self.token,
                seq,
                ack: self
                    .remote
                    .map(|(newest, bits)| (newest, (bits >> 1) as u32)),
                sections,
            };
            let bytes = Packet::Payload(payload).encode(config.protocol_id);
            self.emit(&bytes, emit);
            self.local_seq = seq.wrapping_add(1);
            self.last_send = Some(now);
            self.ack_pending = false;
            if self.sent.len() >= SENT_HISTORY {
                self.sent.pop_front();
            }
            self.sent.push_back(SentPacket {
                seq,
                time: now,
                acked: false,
                lost: false,
                carried,
            });
            if empty {
                return;
            }
        }
    }

    /// Whether every unreliable message queued has been put in a packet.
    pub fn unreliable_flushed(&self) -> bool {
        self.channels.iter().all(|c| match c {
            Channel::Sequenced { tx, .. } => tx.is_empty(),
            Channel::Reliable { .. } => true,
        })
    }
}
