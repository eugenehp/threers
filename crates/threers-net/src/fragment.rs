//! Putting a split message back together.

use crate::error::PacketError;
use std::collections::BTreeMap;

/// The least a fragment other than the last may hold. A sender always fills
/// its fragments to the packet size, which is never under 95 bytes; without a
/// floor, a peer could claim a message of 65535 one-byte fragments and cost
/// the receiver far more in bookkeeping than it sent in data.
pub(crate) const MIN_FRAGMENT_LEN: usize = 32;

/// The fragments of one message received so far.
#[derive(Debug)]
pub(crate) struct Reassembly {
    count: u16,
    /// The size every fragment but the last has, once one has been seen.
    fragment_len: Option<usize>,
    parts: BTreeMap<u16, Vec<u8>>,
    bytes: usize,
}

pub(crate) enum Inserted {
    /// Kept; the message is not whole yet.
    Partial,
    /// Already had it.
    Duplicate,
    /// That was the last one missing.
    Complete(Vec<u8>),
}

impl Reassembly {
    pub fn new(count: u16) -> Self {
        Self {
            count,
            fragment_len: None,
            parts: BTreeMap::new(),
            bytes: 0,
        }
    }

    /// Adds fragment `index` of `count`. Memory held never exceeds
    /// `max_message` bytes of data: the size of the whole is known from the
    /// first full-sized fragment, and a message that would be too large is
    /// refused then, not when it is nearly complete.
    pub fn insert(
        &mut self,
        index: u16,
        count: u16,
        data: Vec<u8>,
        max_message: usize,
    ) -> Result<Inserted, PacketError> {
        if count != self.count {
            return Err(PacketError::BadFragment("fragment count changed"));
        }
        if index >= count {
            return Err(PacketError::BadFragment("index is not under the count"));
        }
        if self.parts.contains_key(&index) {
            return Ok(Inserted::Duplicate);
        }
        let last = index == count - 1;
        if last {
            if self.fragment_len.is_some_and(|len| data.len() > len) {
                return Err(PacketError::BadFragment("last fragment is the largest"));
            }
        } else {
            match self.fragment_len {
                Some(len) if len != data.len() => {
                    return Err(PacketError::BadFragment("fragment sizes differ"));
                }
                Some(_) => {}
                None => {
                    if data.len() < MIN_FRAGMENT_LEN {
                        return Err(PacketError::BadFragment("fragment is too small"));
                    }
                    // The last fragment may have come first, when nothing
                    // was known to hold it to.
                    if self
                        .parts
                        .get(&(count - 1))
                        .is_some_and(|last| last.len() > data.len())
                    {
                        return Err(PacketError::BadFragment("last fragment is the largest"));
                    }
                    let least = data.len().saturating_mul(count as usize - 1);
                    if least > max_message {
                        return Err(PacketError::MessageTooLarge {
                            len: least,
                            max: max_message,
                        });
                    }
                    self.fragment_len = Some(data.len());
                }
            }
        }
        let total = self.bytes + data.len();
        if total > max_message {
            return Err(PacketError::MessageTooLarge {
                len: total,
                max: max_message,
            });
        }
        self.bytes = total;
        self.parts.insert(index, data);
        if self.parts.len() < count as usize {
            return Ok(Inserted::Partial);
        }
        let mut whole = Vec::with_capacity(self.bytes);
        for part in std::mem::take(&mut self.parts).into_values() {
            whole.extend_from_slice(&part);
        }
        Ok(Inserted::Complete(whole))
    }
}
