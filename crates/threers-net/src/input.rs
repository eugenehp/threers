//! Player input on its way to the server, and in order once it is there.
//!
//! Inputs are numbered from one. The client sends, every tick and on the
//! unreliable channel, all the inputs the server has not yet acknowledged —
//! so an input lost in one packet is in the next, with no resend timer — and
//! the server applies them strictly in sequence, one per simulation step.

use crate::bits::{BitReader, BitWriter};
use crate::component::Encode;
use crate::error::BitError;
use std::collections::BTreeMap;

/// The most inputs one frame carries. A client more than this many inputs
/// ahead of the server's acknowledgements sends the oldest ones, which are
/// the ones the server needs next.
pub const MAX_FRAME_INPUTS: usize = 64;

/// What a client sends the server each tick.
#[derive(Debug, Clone, PartialEq)]
pub struct ClientFrame<I> {
    /// The newest snapshot tick the client holds; see
    /// [`ReplicationServer::acknowledge`](crate::ReplicationServer::acknowledge).
    pub ack_tick: Option<u32>,
    /// The sequence number of `inputs[0]`; the rest follow consecutively.
    pub first_sequence: u32,
    pub inputs: Vec<I>,
}

impl<I: Encode> ClientFrame<I> {
    /// Encodes the frame, with at most [`MAX_FRAME_INPUTS`] of its inputs.
    pub fn encode(&self) -> Vec<u8> {
        let mut w = BitWriter::new();
        w.write_bool(self.ack_tick.is_some());
        if let Some(tick) = self.ack_tick {
            w.write_varint(tick as u64);
        }
        let count = self.inputs.len().min(MAX_FRAME_INPUTS);
        w.write_varint(count as u64);
        if count > 0 {
            w.write_varint(self.first_sequence as u64);
        }
        for input in self.inputs.iter().take(count) {
            input.encode(&mut w);
        }
        w.finish()
    }

    pub fn decode(message: &[u8]) -> Result<Self, BitError> {
        let mut r = BitReader::new(message);
        let ack_tick = if r.read_bool()? {
            Some(r.read_varint_u32()?)
        } else {
            None
        };
        let count = r.read_len(MAX_FRAME_INPUTS)?;
        let first_sequence = if count > 0 { r.read_varint_u32()? } else { 0 };
        let mut inputs = Vec::with_capacity(count);
        for _ in 0..count {
            inputs.push(I::decode(&mut r)?);
        }
        Ok(Self {
            ack_tick,
            first_sequence,
            inputs,
        })
    }
}

/// One client's inputs on the server, waiting their turn.
#[derive(Debug, Clone)]
pub struct InputQueue<I> {
    /// The sequence number of the last input handed to the simulation.
    processed: u32,
    waiting: BTreeMap<u32, I>,
    capacity: usize,
}

impl<I> InputQueue<I> {
    /// A queue that holds inputs up to `capacity` sequence numbers ahead of
    /// the last one processed, and ignores anything further: a client
    /// cannot make the server store more than that.
    pub fn new(capacity: usize) -> Self {
        Self {
            processed: 0,
            waiting: BTreeMap::new(),
            capacity,
        }
    }

    /// Offers one input. `false` if it was already processed, already
    /// waiting, or too far ahead.
    pub fn insert(&mut self, sequence: u32, input: I) -> bool {
        let ahead = sequence.saturating_sub(self.processed) as usize;
        if ahead == 0 || ahead > self.capacity || self.waiting.contains_key(&sequence) {
            return false;
        }
        self.waiting.insert(sequence, input);
        true
    }

    /// Offers every input in a frame; most will be repeats.
    pub fn receive(&mut self, frame: ClientFrame<I>) {
        for (offset, input) in frame.inputs.into_iter().enumerate() {
            let Some(sequence) = frame.first_sequence.checked_add(offset as u32) else {
                return;
            };
            self.insert(sequence, input);
        }
    }

    /// The next input in sequence, if it has arrived. When it has not, the
    /// simulation has nothing to apply for this client this step: repeat
    /// its last input or stand still, and the client will be corrected.
    pub fn pop(&mut self) -> Option<(u32, I)> {
        let next = self.processed.checked_add(1)?;
        let input = self.waiting.remove(&next)?;
        self.processed = next;
        Some((next, input))
    }

    /// Gives up on the inputs missing before the oldest one waiting, so
    /// that [`pop`](Self::pop) can move again; returns how many were
    /// skipped. Call it when a gap has lasted longer than the client's
    /// redundancy could cover. The client is told through the usual
    /// acknowledgement and reconciles as for any other misprediction.
    pub fn skip_gap(&mut self) -> u32 {
        let Some((&oldest, _)) = self.waiting.first_key_value() else {
            return 0;
        };
        let skipped = oldest - 1 - self.processed;
        self.processed = oldest - 1;
        skipped
    }

    /// The sequence number of the last input processed; zero for none. This
    /// is the number to give
    /// [`ReplicationServer::set_input_ack`](crate::ReplicationServer::set_input_ack).
    pub fn processed(&self) -> u32 {
        self.processed
    }

    /// Inputs waiting.
    pub fn len(&self) -> usize {
        self.waiting.len()
    }

    pub fn is_empty(&self) -> bool {
        self.waiting.is_empty()
    }
}
