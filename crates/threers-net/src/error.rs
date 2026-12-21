//! Every way this crate can refuse something, as typed enums.
//!
//! Nothing here carries a `String`: a server that is being fed garbage should
//! be able to count and classify what it drops without allocating for it.

use std::fmt;

/// A bit stream that could not be read as what the reader asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BitError {
    /// The read ran past the end of the data.
    UnexpectedEnd,
    /// A varint used more groups than a 64-bit value has room for, or the
    /// value did not fit the narrower type asked for.
    VarintOverflow,
    /// More than 64 bits were asked for in one read.
    WidthTooLarge,
    /// A length prefix was larger than the reader was told to accept. This is
    /// the check that keeps a four-byte packet from asking for a gigabyte.
    LengthLimit { len: u64, max: u64 },
    /// The bits decoded, but to a value the type does not have.
    InvalidValue(&'static str),
}

impl fmt::Display for BitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnexpectedEnd => write!(f, "read past the end of the data"),
            Self::VarintOverflow => write!(f, "variable-length integer does not fit"),
            Self::WidthTooLarge => write!(f, "more than 64 bits asked for in one read"),
            Self::LengthLimit { len, max } => {
                write!(f, "length {len} is over the limit of {max}")
            }
            Self::InvalidValue(what) => write!(f, "invalid value: {what}"),
        }
    }
}

impl std::error::Error for BitError {}

/// A datagram the transport would not carry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportError {
    /// Larger than the transport's datagram limit.
    TooLarge { len: usize, max: usize },
    /// The endpoint has been closed.
    Closed,
    /// The transport has no peer by that address.
    UnknownAddress,
    /// The operating system refused it.
    Io(std::io::ErrorKind),
}

impl fmt::Display for TransportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge { len, max } => {
                write!(f, "datagram of {len} bytes is over the transport's {max}")
            }
            Self::Closed => write!(f, "transport is closed"),
            Self::UnknownAddress => write!(f, "transport knows no peer by that address"),
            Self::Io(kind) => write!(f, "the socket refused the datagram: {kind}"),
        }
    }
}

impl std::error::Error for TransportError {}

/// A connection configuration that cannot work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigError {
    /// The packet size leaves no room for a fragment after the headers.
    PacketSizeTooSmall { size: usize, min: usize },
    /// A connection needs at least one channel.
    NoChannels,
    /// The channel index is three bits on the wire.
    TooManyChannels { count: usize, max: usize },
    /// The message limit needs more fragments than the 16-bit fragment index
    /// can number at this packet size.
    MessageSizeTooLarge { size: usize, max: usize },
    /// A limit that must be at least one was zero.
    Zero(&'static str),
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PacketSizeTooSmall { size, min } => {
                write!(f, "packet size {size} is under the minimum of {min}")
            }
            Self::NoChannels => write!(f, "no channels configured"),
            Self::TooManyChannels { count, max } => {
                write!(f, "{count} channels configured, at most {max} fit")
            }
            Self::MessageSizeTooLarge { size, max } => {
                write!(
                    f,
                    "message limit {size} is over the {max} this packet size can fragment"
                )
            }
            Self::Zero(what) => write!(f, "{what} must not be zero"),
        }
    }
}

impl std::error::Error for ConfigError {}

/// A datagram that was not a packet this connection can use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PacketError {
    /// The bits ran out or held an impossible value.
    Bit(BitError),
    /// Not this protocol, or not this version of it.
    WrongProtocol,
    /// A connection request shorter than the padding it must carry.
    TooShort,
    /// The packet kind is not one this protocol has.
    UnknownKind(u8),
    /// Right protocol, wrong connection token.
    BadToken,
    /// A well-formed packet that makes no sense in the connection's state.
    Unexpected,
    /// A message for a channel the connection was not configured with.
    UnknownChannel(u8),
    /// Fragment numbering that contradicts itself or an earlier fragment.
    BadFragment(&'static str),
    /// A message, whole or reassembled, over the configured limit.
    MessageTooLarge { len: usize, max: usize },
}

impl fmt::Display for PacketError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bit(e) => write!(f, "malformed packet: {e}"),
            Self::WrongProtocol => write!(f, "wrong protocol id"),
            Self::TooShort => write!(f, "connection request is not padded"),
            Self::UnknownKind(k) => write!(f, "unknown packet kind {k}"),
            Self::BadToken => write!(f, "wrong connection token"),
            Self::Unexpected => write!(f, "packet does not fit the connection state"),
            Self::UnknownChannel(c) => write!(f, "unknown channel {c}"),
            Self::BadFragment(what) => write!(f, "bad fragment: {what}"),
            Self::MessageTooLarge { len, max } => {
                write!(f, "message of {len} bytes is over the limit of {max}")
            }
        }
    }
}

impl std::error::Error for PacketError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Bit(e) => Some(e),
            _ => None,
        }
    }
}

impl From<BitError> for PacketError {
    fn from(e: BitError) -> Self {
        Self::Bit(e)
    }
}

/// A message the connection would not queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendError {
    /// The connection is closed.
    NotConnected,
    /// No connection to that address.
    UnknownPeer,
    /// The connection has no such channel.
    UnknownChannel(u8),
    /// Over the configured message limit.
    MessageTooLarge { len: usize, max: usize },
    /// The send queue is at its byte limit: the peer is not keeping up.
    QueueFull,
}

impl fmt::Display for SendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotConnected => write!(f, "not connected"),
            Self::UnknownPeer => write!(f, "no connection to that address"),
            Self::UnknownChannel(c) => write!(f, "unknown channel {c}"),
            Self::MessageTooLarge { len, max } => {
                write!(f, "message of {len} bytes is over the limit of {max}")
            }
            Self::QueueFull => write!(f, "send queue is full"),
        }
    }
}

impl std::error::Error for SendError {}

/// A replication request or message that could not be honoured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplError {
    /// The bits ran out or held an impossible value.
    Bit(BitError),
    /// The registry is full: the per-entity component mask has that many bits.
    TooManyComponents { max: usize },
    /// The component type, or another with its name, is already registered.
    DuplicateComponent(&'static str),
    /// The component type was never registered.
    UnregisteredComponent(&'static str),
    /// No entity with that id.
    UnknownEntity(u32),
    /// No client with that key.
    UnknownClient,
    /// A snapshot was asked for at a tick not after the client's last one.
    StaleTick { tick: u32, last: u32 },
    /// The snapshot is a delta against a tick this side no longer holds.
    MissingBaseline { tick: u32, baseline: u32 },
    /// The delta contradicts its baseline or itself.
    InvalidDelta(&'static str),
    /// The snapshot would hold more entities than the configured limit.
    TooManyEntities { max: usize },
}

impl fmt::Display for ReplError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bit(e) => write!(f, "malformed replication message: {e}"),
            Self::TooManyComponents { max } => {
                write!(f, "at most {max} component types can be registered")
            }
            Self::DuplicateComponent(n) => write!(f, "component {n} is already registered"),
            Self::UnregisteredComponent(n) => write!(f, "component {n} is not registered"),
            Self::UnknownEntity(id) => write!(f, "no entity {id}"),
            Self::UnknownClient => write!(f, "no such client"),
            Self::StaleTick { tick, last } => {
                write!(
                    f,
                    "tick {tick} is not after the last snapshot's tick {last}"
                )
            }
            Self::MissingBaseline { tick, baseline } => {
                write!(
                    f,
                    "snapshot {tick} is a delta against {baseline}, which is not held"
                )
            }
            Self::InvalidDelta(what) => write!(f, "invalid delta: {what}"),
            Self::TooManyEntities { max } => {
                write!(f, "snapshot holds more than {max} entities")
            }
        }
    }
}

impl std::error::Error for ReplError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Bit(e) => Some(e),
            _ => None,
        }
    }
}

impl From<BitError> for ReplError {
    fn from(e: BitError) -> Self {
        Self::Bit(e)
    }
}

/// An input the predictor could not take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PredictionError {
    /// That many inputs are waiting for the server to acknowledge them. The
    /// client has outrun the connection and has to stop simulating ahead.
    BufferFull { capacity: usize },
}

impl fmt::Display for PredictionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BufferFull { capacity } => {
                write!(
                    f,
                    "{capacity} inputs are already waiting for acknowledgement"
                )
            }
        }
    }
}

impl std::error::Error for PredictionError {}
