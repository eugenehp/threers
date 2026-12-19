//! What a connection is told about itself.

use crate::error::ConfigError;
use crate::fragment::MIN_FRAGMENT_LEN;
use crate::packet::{MAX_CHANNELS, PAYLOAD_HEADER, SECTION_OVERHEAD};
use crate::Micros;

/// How a channel treats the messages given to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelKind {
    /// Sent once; delivered only if newer than the last one delivered. For
    /// state that the next message replaces.
    UnreliableSequenced,
    /// Resent until acknowledged; delivered exactly once, in sending order.
    /// For events that must not be missed.
    ReliableOrdered,
}

/// The index of the unreliable-sequenced channel in the default layout.
pub const CHANNEL_UNRELIABLE: u8 = 0;
/// The index of the reliable-ordered channel in the default layout.
pub const CHANNEL_RELIABLE: u8 = 1;

/// The smallest `max_packet_size`: headers, and a fragment worth sending.
pub const MIN_PACKET_SIZE: usize = 128;

/// Everything two peers have to agree on, and the limits each sets itself.
///
/// `protocol_id` and `channels` must match on both sides. The rest is local.
/// Times are in microseconds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionConfig {
    /// The first four bytes of every datagram. Anything else is dropped
    /// unread, so use a different value for each game and each incompatible
    /// version of it; [`Registry::schema_hash`](crate::Registry::schema_hash)
    /// is a good thing to mix in.
    pub protocol_id: u32,
    /// One channel per entry, at most eight; a message names its channel by
    /// index. The default is one of each kind: [`CHANNEL_UNRELIABLE`] and
    /// [`CHANNEL_RELIABLE`].
    pub channels: Vec<ChannelKind>,
    /// The largest datagram this side sends. 1200 bytes fits the path MTU of
    /// nearly every link on the internet without IP fragmentation.
    pub max_packet_size: usize,
    /// The largest message either channel takes or delivers. Larger ones
    /// arriving are a protocol error.
    pub max_message_size: usize,
    /// Bytes of reliable messages the receiver will hold while waiting for an
    /// earlier one, per channel. The message it is waiting for does not
    /// count, so the receiver's worst case is this plus `max_message_size`.
    pub max_reassembly_bytes: usize,
    /// Bytes the application may have queued and unacknowledged per channel
    /// before `send` starts refusing.
    pub max_send_queue_bytes: usize,
    /// The most packets one flush puts on the wire. This is the only rate
    /// limit there is: a megabyte message at 1200 bytes a packet and 16
    /// packets a flush takes 55 flushes to send once.
    pub max_packets_per_flush: usize,
    /// Silence after which a connected peer is given up on.
    pub timeout: Micros,
    /// How long a client keeps trying to connect.
    pub connect_timeout: Micros,
    /// The gap between a client's handshake packets.
    pub handshake_interval: Micros,
    /// With nothing to send, a packet goes out this often anyway so the
    /// other side does not time out.
    pub keepalive_interval: Micros,
    /// The retransmission timeout before any round trip has been measured.
    pub initial_rto: Micros,
    /// The retransmission timeout is never under this.
    pub min_rto: Micros,
    /// Nor over this.
    pub max_rto: Micros,
}

impl Default for ConnectionConfig {
    fn default() -> Self {
        Self {
            protocol_id: 0x7448_5233,
            channels: vec![
                ChannelKind::UnreliableSequenced,
                ChannelKind::ReliableOrdered,
            ],
            max_packet_size: 1200,
            max_message_size: 256 * 1024,
            max_reassembly_bytes: 1024 * 1024,
            max_send_queue_bytes: 4 * 1024 * 1024,
            max_packets_per_flush: 16,
            timeout: 5_000_000,
            connect_timeout: 5_000_000,
            handshake_interval: 100_000,
            keepalive_interval: 250_000,
            initial_rto: 200_000,
            min_rto: 30_000,
            max_rto: 1_000_000,
        }
    }
}

impl ConnectionConfig {
    /// Checks the limits against each other and against the wire format.
    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.channels.is_empty() {
            return Err(ConfigError::NoChannels);
        }
        if self.channels.len() > MAX_CHANNELS {
            return Err(ConfigError::TooManyChannels {
                count: self.channels.len(),
                max: MAX_CHANNELS,
            });
        }
        if self.max_packet_size < MIN_PACKET_SIZE {
            return Err(ConfigError::PacketSizeTooSmall {
                size: self.max_packet_size,
                min: MIN_PACKET_SIZE,
            });
        }
        if self.max_packets_per_flush == 0 {
            return Err(ConfigError::Zero("max_packets_per_flush"));
        }
        if self.max_message_size == 0 {
            return Err(ConfigError::Zero("max_message_size"));
        }
        let most = self.fragment_size().saturating_mul(u16::MAX as usize);
        if self.max_message_size > most {
            return Err(ConfigError::MessageSizeTooLarge {
                size: self.max_message_size,
                max: most,
            });
        }
        Ok(())
    }

    /// Bytes of message one packet carries when it carries nothing else.
    pub fn fragment_size(&self) -> usize {
        self.max_packet_size
            .saturating_sub(PAYLOAD_HEADER + SECTION_OVERHEAD)
            .max(MIN_FRAGMENT_LEN)
    }
}
