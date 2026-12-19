//! The datagrams a connection exchanges, and the message pieces inside them.
//!
//! Every datagram starts with the 32-bit protocol id and three bits of kind.
//! Four kinds make the handshake, one says goodbye, and the sixth — the
//! payload — carries everything else:
//!
//! | field      | bits | meaning                                              |
//! |------------|------|------------------------------------------------------|
//! | token      | 64   | the two handshake salts, xor-ed                      |
//! | sequence   | 16   | this packet's number, counting up                    |
//! | has ack    | 1    | whether the sender has received anything yet         |
//! | ack        | 16   | the newest sequence the sender has received          |
//! | ack bits   | 32   | bit `i` set: it also received `ack - 1 - i`          |
//! | sections   | 8    | how many message pieces follow                       |
//!
//! That is 172 bits; [`PAYLOAD_HEADER`] rounds it to 22 bytes. Each section is
//! a whole small message or one fragment of a large one, for one channel.

use crate::bits::{BitReader, BitWriter};
use crate::error::{BitError, PacketError};

/// The channel index is three bits.
pub(crate) const MAX_CHANNELS: usize = 8;
/// A section count is eight bits.
pub(crate) const MAX_SECTIONS: usize = 255;
/// Bytes a connection request is padded to. The challenge it draws is 21
/// bytes, so a forged source address gets back less than was sent and the
/// server is no use as an amplifier.
pub(crate) const REQUEST_SIZE: usize = 64;
/// Bytes a payload packet spends before its first section.
pub(crate) const PAYLOAD_HEADER: usize = 22;
/// The most a section costs beyond its data: 3 bits of channel, 16 of message
/// id, 1 fragment flag, 32 of fragment index and count, a length varint of up
/// to 3 bytes, and up to 7 bits of padding to the byte the data starts on —
/// 83 bits.
pub(crate) const SECTION_OVERHEAD: usize = 11;

const KIND_REQUEST: u64 = 0;
const KIND_CHALLENGE: u64 = 1;
const KIND_RESPONSE: u64 = 2;
const KIND_DENIED: u64 = 3;
const KIND_PAYLOAD: u64 = 4;
const KIND_DISCONNECT: u64 = 5;

/// A message, or one fragment of one, on its way through a channel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Section {
    pub channel: u8,
    /// The message's number on its channel.
    pub id: u16,
    /// `(index, count)` when the message was split.
    pub fragment: Option<(u16, u16)>,
    pub data: Vec<u8>,
}

impl Section {
    /// Bytes to budget for this section in a packet.
    pub fn cost(&self) -> usize {
        SECTION_OVERHEAD + self.data.len()
    }

    fn write(&self, w: &mut BitWriter) {
        w.write_bits(self.channel as u64, 3);
        w.write_u16(self.id);
        w.write_bool(self.fragment.is_some());
        if let Some((index, count)) = self.fragment {
            w.write_u16(index);
            w.write_u16(count);
        }
        w.write_varint(self.data.len() as u64);
        w.align();
        w.write_bytes(&self.data);
    }

    fn read(r: &mut BitReader<'_>) -> Result<Self, PacketError> {
        let channel = r.read_bits(3)? as u8;
        let id = r.read_u16()?;
        let fragment = if r.read_bool()? {
            let index = r.read_u16()?;
            let count = r.read_u16()?;
            if count == 0 || index >= count {
                return Err(PacketError::BadFragment("index is not under the count"));
            }
            Some((index, count))
        } else {
            None
        };
        // The data cannot be longer than what is left of the packet, so that
        // is the limit: nothing is allocated for a length the packet lies about.
        let len = r.read_len(r.remaining_bits() / 8)?;
        r.align()?;
        let data = r.read_bytes(len)?;
        Ok(Self {
            channel,
            id,
            fragment,
            data,
        })
    }
}

/// What a connected peer sends: acknowledgements and message pieces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Payload {
    pub token: u64,
    pub seq: u16,
    /// The newest sequence received and the 32 before it, if any was.
    pub ack: Option<(u16, u32)>,
    pub sections: Vec<Section>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Packet {
    /// Client to server: "I would like to connect", with a salt of the
    /// client's choosing.
    Request {
        client_salt: u64,
    },
    /// Server to client: the client's salt back, and one of the server's.
    /// Only whoever really receives at the client's address learns it.
    Challenge {
        client_salt: u64,
        server_salt: u64,
    },
    /// Client to server: both salts xor-ed, proving it saw the challenge.
    Response {
        token: u64,
    },
    /// Server to client: the handshake was good but there is no room.
    Denied {
        token: u64,
    },
    Payload(Payload),
    /// Either way: the connection is over.
    Disconnect {
        token: u64,
    },
}

impl Packet {
    pub fn encode(&self, protocol_id: u32) -> Vec<u8> {
        let mut w = BitWriter::with_capacity(32);
        w.write_u32(protocol_id);
        match self {
            Self::Request { client_salt } => {
                w.write_bits(KIND_REQUEST, 3);
                w.write_u64(*client_salt);
                let mut bytes = w.finish();
                if bytes.len() < REQUEST_SIZE {
                    bytes.resize(REQUEST_SIZE, 0);
                }
                return bytes;
            }
            Self::Challenge {
                client_salt,
                server_salt,
            } => {
                w.write_bits(KIND_CHALLENGE, 3);
                w.write_u64(*client_salt);
                w.write_u64(*server_salt);
            }
            Self::Response { token } => {
                w.write_bits(KIND_RESPONSE, 3);
                w.write_u64(*token);
            }
            Self::Denied { token } => {
                w.write_bits(KIND_DENIED, 3);
                w.write_u64(*token);
            }
            Self::Disconnect { token } => {
                w.write_bits(KIND_DISCONNECT, 3);
                w.write_u64(*token);
            }
            Self::Payload(p) => {
                w.write_bits(KIND_PAYLOAD, 3);
                w.write_u64(p.token);
                w.write_u16(p.seq);
                let (ack, bits) = p.ack.unwrap_or((0, 0));
                w.write_bool(p.ack.is_some());
                w.write_u16(ack);
                w.write_u32(bits);
                let count = p.sections.len().min(MAX_SECTIONS);
                w.write_u8(count as u8);
                for section in p.sections.iter().take(count) {
                    section.write(&mut w);
                }
            }
        }
        w.finish()
    }

    pub fn decode(protocol_id: u32, data: &[u8]) -> Result<Self, PacketError> {
        let mut r = BitReader::new(data);
        if r.read_u32()? != protocol_id {
            return Err(PacketError::WrongProtocol);
        }
        match r.read_bits(3)? {
            KIND_REQUEST => {
                if data.len() < REQUEST_SIZE {
                    return Err(PacketError::TooShort);
                }
                Ok(Self::Request {
                    client_salt: r.read_u64()?,
                })
            }
            KIND_CHALLENGE => Ok(Self::Challenge {
                client_salt: r.read_u64()?,
                server_salt: r.read_u64()?,
            }),
            KIND_RESPONSE => Ok(Self::Response {
                token: r.read_u64()?,
            }),
            KIND_DENIED => Ok(Self::Denied {
                token: r.read_u64()?,
            }),
            KIND_DISCONNECT => Ok(Self::Disconnect {
                token: r.read_u64()?,
            }),
            KIND_PAYLOAD => {
                let token = r.read_u64()?;
                let seq = r.read_u16()?;
                let has_ack = r.read_bool()?;
                let ack = r.read_u16()?;
                let bits = r.read_u32()?;
                let count = r.read_u8()? as usize;
                // A section is at least 20 bits of header and a length byte.
                if count * 28 > r.remaining_bits() {
                    return Err(PacketError::Bit(BitError::UnexpectedEnd));
                }
                let mut sections = Vec::with_capacity(count);
                for _ in 0..count {
                    sections.push(Section::read(&mut r)?);
                }
                Ok(Self::Payload(Payload {
                    token,
                    seq,
                    ack: has_ack.then_some((ack, bits)),
                    sections,
                }))
            }
            other => Err(PacketError::UnknownKind(other as u8)),
        }
    }
}

/// How far `a` is ahead of `b` on the 16-bit circle of sequence numbers:
/// positive when `a` is the newer, and right as long as the two are within
/// 32768 of each other.
pub(crate) fn seq_diff(a: u16, b: u16) -> i32 {
    a.wrapping_sub(b) as i16 as i32
}
