//! The reliable-ordered channel: everything arrives, once, in the order sent.
//!
//! The sender numbers its messages and cuts each into fragments that fit a
//! packet. A fragment is put in a packet when it has never been sent, or when
//! it was sent a retransmission timeout ago and no packet carrying it has
//! been acknowledged, or as soon as the packet carrying it is taken for
//! lost because a clearly later one was acknowledged and it was not. Only
//! that fragment goes again, not its message and not its neighbours — the
//! resend is selective. Acknowledgement is per packet (see
//! [`Connection`](crate::Connection)); the sender remembers which fragments
//! each packet carried.
//!
//! The receiver accepts messages up to [`WINDOW`] ahead of the next one it
//! owes the application, reassembles them, and releases them in order. It
//! holds at most a configured number of bytes of messages that are waiting on
//! an earlier one; a fragment over that budget is refused, which makes the
//! connection treat the whole packet as lost so that the sender tries again
//! later. Fragments of the very next message are never refused, so the
//! stream always moves.

use crate::error::{PacketError, SendError};
use crate::fragment::{Inserted, Reassembly};
use crate::packet::{Section, MAX_SECTIONS};
use crate::Micros;
use std::collections::{BTreeMap, VecDeque};

/// Messages the sender may have in flight beyond the oldest unacknowledged
/// one, and so the furthest ahead the receiver will buffer.
pub(crate) const WINDOW: u16 = 256;

#[derive(Debug)]
struct OutFragment {
    data: Vec<u8>,
    acked: bool,
    last_sent: Option<Micros>,
    /// The sequence of the last packet it went in.
    last_packet: u16,
}

#[derive(Debug)]
struct OutMessage {
    id: u16,
    fragments: Vec<OutFragment>,
    /// Fragments not yet acknowledged.
    remaining: usize,
}

/// A fragment a packet carried: channel, message id, fragment index.
pub(crate) type FragmentRef = (u8, u16, u16);

#[derive(Debug, Default)]
pub(crate) struct ReliableSender {
    next_id: u16,
    /// Oldest first; the front always has something unacknowledged.
    messages: VecDeque<OutMessage>,
    queued_bytes: usize,
    /// Fragments sent a second or later time.
    pub resent: u64,
}

impl ReliableSender {
    pub fn push(
        &mut self,
        data: &[u8],
        fragment_size: usize,
        max_queue: usize,
    ) -> Result<(), SendError> {
        if self.queued_bytes + data.len() > max_queue {
            return Err(SendError::QueueFull);
        }
        let fresh = |chunk: &[u8]| OutFragment {
            data: chunk.to_vec(),
            acked: false,
            last_sent: None,
            last_packet: 0,
        };
        let fragments: Vec<OutFragment> = if data.is_empty() {
            vec![fresh(data)]
        } else {
            data.chunks(fragment_size.max(1)).map(fresh).collect()
        };
        if fragments.len() > u16::MAX as usize {
            return Err(SendError::MessageTooLarge {
                len: data.len(),
                max: fragment_size * u16::MAX as usize,
            });
        }
        self.messages.push_back(OutMessage {
            id: self.next_id,
            remaining: fragments.len(),
            fragments,
        });
        self.next_id = self.next_id.wrapping_add(1);
        self.queued_bytes += data.len();
        Ok(())
    }

    /// Puts every fragment that is due into the packet numbered `packet`,
    /// oldest message first, until one does not fit in `space` bytes.
    #[allow(clippy::too_many_arguments)]
    pub fn take_due(
        &mut self,
        channel: u8,
        now: Micros,
        rto: Micros,
        packet: u16,
        space: &mut usize,
        sections: &mut Vec<Section>,
        carried: &mut Vec<FragmentRef>,
    ) {
        for message in self.messages.iter_mut().take(WINDOW as usize) {
            if message.remaining == 0 {
                continue;
            }
            let count = message.fragments.len() as u16;
            for (index, fragment) in message.fragments.iter_mut().enumerate() {
                if fragment.acked {
                    continue;
                }
                if fragment
                    .last_sent
                    .is_some_and(|t| now.saturating_sub(t) < rto)
                {
                    continue;
                }
                let section = Section {
                    channel,
                    id: message.id,
                    fragment: (count > 1).then_some((index as u16, count)),
                    data: fragment.data.clone(),
                };
                if section.cost() > *space || sections.len() >= MAX_SECTIONS {
                    return;
                }
                *space -= section.cost();
                if fragment.last_sent.is_some() {
                    self.resent += 1;
                }
                fragment.last_sent = Some(now);
                fragment.last_packet = packet;
                carried.push((channel, message.id, index as u16));
                sections.push(section);
            }
        }
    }

    fn fragment_mut(&mut self, id: u16, index: u16) -> Option<(&mut OutMessage, usize)> {
        let front = self.messages.front()?.id;
        let position = id.wrapping_sub(front);
        // Only messages inside the window are ever sent, so an id outside it
        // is a stale acknowledgement of something long finished.
        if position >= WINDOW {
            return None;
        }
        let message = self.messages.get_mut(position as usize)?;
        ((index as usize) < message.fragments.len()).then_some((message, index as usize))
    }

    /// A packet carrying this fragment arrived.
    pub fn on_ack(&mut self, id: u16, index: u16) {
        let mut freed = 0;
        if let Some((message, index)) = self.fragment_mut(id, index) {
            let fragment = &mut message.fragments[index];
            if !fragment.acked {
                fragment.acked = true;
                freed = std::mem::take(&mut fragment.data).len();
                message.remaining -= 1;
            }
        }
        self.queued_bytes -= freed;
        while self.messages.front().is_some_and(|m| m.remaining == 0) {
            self.messages.pop_front();
        }
    }

    /// The packet numbered `packet`, which carried this fragment, is taken
    /// for lost. If that was the fragment's latest trip it is due again now.
    pub fn on_lost(&mut self, id: u16, index: u16, packet: u16) {
        if let Some((message, index)) = self.fragment_mut(id, index) {
            let fragment = &mut message.fragments[index];
            if !fragment.acked && fragment.last_packet == packet {
                fragment.last_sent = None;
            }
        }
    }

    /// Bytes queued and not yet acknowledged.
    pub fn queued_bytes(&self) -> usize {
        self.queued_bytes
    }

    /// Messages not yet fully acknowledged.
    pub fn pending(&self) -> usize {
        self.messages.len()
    }
}

#[derive(Debug)]
enum Slot {
    Partial(Reassembly),
    Complete(Vec<u8>),
}

/// What the receiver did with a piece.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Accept {
    /// Kept, or already had: the packet may be acknowledged.
    Taken,
    /// No room, or too far ahead: the packet must look lost.
    Refused,
}

#[derive(Debug, Default)]
pub(crate) struct ReliableReceiver {
    /// The id of the next message the application is owed.
    next: u16,
    slots: BTreeMap<u16, Slot>,
    /// Bytes held in `slots`.
    buffered: usize,
}

impl ReliableReceiver {
    /// Takes one piece. Messages that become deliverable are passed to
    /// `deliver` in order.
    pub fn on_section(
        &mut self,
        section: Section,
        max_message: usize,
        budget: usize,
        deliver: &mut dyn FnMut(Vec<u8>),
    ) -> Result<Accept, PacketError> {
        let id = section.id;
        let ahead = id.wrapping_sub(self.next);
        if ahead >= 0x8000 {
            // Behind: a resend of something already delivered.
            return Ok(Accept::Taken);
        }
        if ahead >= WINDOW {
            return Ok(Accept::Refused);
        }
        if matches!(self.slots.get(&id), Some(Slot::Complete(_))) {
            return Ok(Accept::Taken);
        }
        let len = section.data.len();
        if len > max_message {
            return Err(PacketError::MessageTooLarge {
                len,
                max: max_message,
            });
        }
        if ahead != 0 && self.buffered + len > budget {
            return Ok(Accept::Refused);
        }
        match section.fragment {
            None => {
                if self.slots.contains_key(&id) {
                    return Err(PacketError::BadFragment(
                        "whole message after its fragments",
                    ));
                }
                self.buffered += len;
                self.slots.insert(id, Slot::Complete(section.data));
            }
            Some((index, count)) => {
                let slot = self
                    .slots
                    .entry(id)
                    .or_insert_with(|| Slot::Partial(Reassembly::new(count)));
                let Slot::Partial(reassembly) = slot else {
                    return Ok(Accept::Taken);
                };
                match reassembly.insert(index, count, section.data, max_message)? {
                    Inserted::Duplicate => {}
                    Inserted::Partial => self.buffered += len,
                    Inserted::Complete(message) => {
                        self.buffered += len;
                        *slot = Slot::Complete(message);
                    }
                }
            }
        }
        while let Some(Slot::Complete(_)) = self.slots.get(&self.next) {
            if let Some(Slot::Complete(message)) = self.slots.remove(&self.next) {
                self.buffered -= message.len();
                deliver(message);
            }
            self.next = self.next.wrapping_add(1);
        }
        Ok(Accept::Taken)
    }

    /// Bytes held for messages not yet delivered.
    pub fn buffered(&self) -> usize {
        self.buffered
    }
}
