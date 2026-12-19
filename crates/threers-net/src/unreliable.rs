//! The unreliable-sequenced channel: send once, deliver only what is newer.
//!
//! This is the channel for state that is replaced rather than accumulated —
//! snapshots, inputs — where a late message is worse than a lost one. Each
//! message is sent exactly once. The receiver hands over a message only if it
//! is newer than everything it has handed over before, so the application
//! sees a subsequence of what was sent, in order, each at most once.
//!
//! A message too large for one packet is split, and is delivered only if all
//! its fragments arrive; the receiver holds the fragments of one message at a
//! time, the newest it has seen any part of.

use crate::error::{PacketError, SendError};
use crate::fragment::{Inserted, Reassembly};
use crate::packet::{seq_diff, Section, MAX_SECTIONS};
use std::collections::VecDeque;

#[derive(Debug, Default)]
pub(crate) struct SequencedSender {
    next_id: u16,
    queue: VecDeque<Section>,
    queued_bytes: usize,
}

impl SequencedSender {
    pub fn push(
        &mut self,
        channel: u8,
        data: &[u8],
        fragment_size: usize,
        max_queue: usize,
    ) -> Result<(), SendError> {
        if self.queued_bytes + data.len() > max_queue {
            return Err(SendError::QueueFull);
        }
        let id = self.next_id;
        if data.len() <= fragment_size {
            self.queue.push_back(Section {
                channel,
                id,
                fragment: None,
                data: data.to_vec(),
            });
        } else {
            let count = data.len().div_ceil(fragment_size);
            let Ok(count) = u16::try_from(count) else {
                return Err(SendError::MessageTooLarge {
                    len: data.len(),
                    max: fragment_size * u16::MAX as usize,
                });
            };
            for (index, chunk) in data.chunks(fragment_size).enumerate() {
                self.queue.push_back(Section {
                    channel,
                    id,
                    fragment: Some((index as u16, count)),
                    data: chunk.to_vec(),
                });
            }
        }
        self.next_id = id.wrapping_add(1);
        self.queued_bytes += data.len();
        Ok(())
    }

    /// Moves queued pieces into a packet while they fit in `space` bytes.
    pub fn take(&mut self, space: &mut usize, sections: &mut Vec<Section>) {
        while let Some(front) = self.queue.front() {
            let cost = front.cost();
            if cost > *space || sections.len() >= MAX_SECTIONS {
                return;
            }
            *space -= cost;
            self.queued_bytes -= front.data.len();
            if let Some(section) = self.queue.pop_front() {
                sections.push(section);
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }
}

#[derive(Debug, Default)]
pub(crate) struct SequencedReceiver {
    /// The id of the last message handed over.
    delivered: Option<u16>,
    /// The one split message being collected.
    partial: Option<(u16, Reassembly)>,
}

impl SequencedReceiver {
    /// Takes one piece; gives back a message when the piece completes one
    /// that is newer than the last.
    pub fn on_section(
        &mut self,
        section: Section,
        max_message: usize,
    ) -> Result<Option<Vec<u8>>, PacketError> {
        let id = section.id;
        if self.delivered.is_some_and(|last| seq_diff(id, last) <= 0) {
            return Ok(None);
        }
        let Some((index, count)) = section.fragment else {
            if section.data.len() > max_message {
                return Err(PacketError::MessageTooLarge {
                    len: section.data.len(),
                    max: max_message,
                });
            }
            self.deliver(id);
            return Ok(Some(section.data));
        };
        match &self.partial {
            Some((held, _)) if seq_diff(id, *held) < 0 => return Ok(None),
            Some((held, _)) if *held == id => {}
            _ => self.partial = Some((id, Reassembly::new(count))),
        }
        let Some((_, reassembly)) = self.partial.as_mut() else {
            return Ok(None);
        };
        match reassembly.insert(index, count, section.data, max_message) {
            Ok(Inserted::Complete(message)) => {
                self.deliver(id);
                Ok(Some(message))
            }
            Ok(_) => Ok(None),
            Err(e) => {
                self.partial = None;
                Err(e)
            }
        }
    }

    fn deliver(&mut self, id: u16) {
        self.delivered = Some(id);
        // Whatever was being collected is now older than what was delivered.
        if self
            .partial
            .as_ref()
            .is_some_and(|(held, _)| seq_diff(*held, id) <= 0)
        {
            self.partial = None;
        }
    }
}
