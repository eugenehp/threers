//! Datagrams in and out, and a network in memory to carry them badly.
//!
//! [`Transport`] is all the rest of the crate asks of a network: hand over a
//! datagram for an address, and give back whatever has arrived. It promises
//! what UDP promises, which is nothing — a datagram may be lost, repeated or
//! overtaken — and the channels above are what make that usable.
//!
//! [`SimNetwork`] is the implementation the tests run on. It holds every
//! datagram in flight in one process and decides each one's fate from a seeded
//! generator, so a run with 30% loss is the same run every time.

use crate::error::TransportError;
use crate::Micros;
use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BinaryHeap};
use std::rc::Rc;
use threers_math::Rng;

/// Who a datagram is for or from.
///
/// An opaque number rather than a socket address, so that the in-memory
/// network, a UDP socket and a WebRTC data channel can all be transports: one
/// that talks to real sockets keeps the table from these to its addresses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Addr(pub u64);

/// An unreliable datagram service.
pub trait Transport {
    /// Sends one datagram. Success means it was handed over, not that it
    /// will arrive.
    fn send(&mut self, to: Addr, datagram: &[u8]) -> Result<(), TransportError>;

    /// The next datagram that has arrived and who sent it, or `None` when
    /// there is nothing waiting. Never blocks.
    fn recv(&mut self) -> Option<(Addr, Vec<u8>)>;
}

/// What a simulated link does to the datagrams crossing it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LinkConditions {
    /// The least time a datagram takes, in microseconds.
    pub latency: Micros,
    /// Extra delay, uniform in `[0, jitter]` and drawn per datagram. Jitter
    /// wider than the gap between sends already reorders them.
    pub jitter: Micros,
    /// Probability a datagram is dropped.
    pub loss: f32,
    /// Probability a datagram that was not dropped arrives twice. The copy
    /// draws its own delay.
    pub duplicate: f32,
    /// Probability a datagram is held back by `reorder_delay` on top of its
    /// other delay, so that ones sent after it arrive first.
    pub reorder: f32,
    /// How long a reordered datagram is held back, in microseconds.
    pub reorder_delay: Micros,
}

impl LinkConditions {
    /// Instant and lossless: what arrives is what was sent, in order.
    pub const PERFECT: Self = Self {
        latency: 0,
        jitter: 0,
        loss: 0.0,
        duplicate: 0.0,
        reorder: 0.0,
        reorder_delay: 0,
    };
}

impl Default for LinkConditions {
    fn default() -> Self {
        Self::PERFECT
    }
}

/// Counts of what the simulated network has done, over all links.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SimStats {
    /// Datagrams handed to `send`.
    pub sent: u64,
    /// Bytes handed to `send`.
    pub sent_bytes: u64,
    /// Datagrams dropped by the loss roll.
    pub lost: u64,
    /// Datagrams addressed to nobody.
    pub unroutable: u64,
    /// Extra copies made.
    pub duplicated: u64,
    /// Datagrams held back to arrive out of order.
    pub reordered: u64,
    /// Datagrams handed out by `recv`.
    pub delivered: u64,
}

struct Flight {
    at: Micros,
    /// Sending order, to break ties in arrival time the same way every run.
    order: u64,
    from: Addr,
    data: Vec<u8>,
}

impl PartialEq for Flight {
    fn eq(&self, other: &Self) -> bool {
        self.at == other.at && self.order == other.order
    }
}

impl Eq for Flight {}

impl PartialOrd for Flight {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Flight {
    /// Reversed, so that the heap's greatest is the earliest arrival.
    fn cmp(&self, other: &Self) -> Ordering {
        (other.at, other.order).cmp(&(self.at, self.order))
    }
}

struct Inner {
    now: Micros,
    rng: Rng,
    default: LinkConditions,
    links: BTreeMap<(Addr, Addr), LinkConditions>,
    /// In flight, by destination. An address has a queue once an endpoint
    /// has been made for it.
    queues: BTreeMap<Addr, BinaryHeap<Flight>>,
    order: u64,
    max_datagram: usize,
    stats: SimStats,
}

impl Inner {
    fn send(&mut self, from: Addr, to: Addr, data: &[u8]) -> Result<(), TransportError> {
        if data.len() > self.max_datagram {
            return Err(TransportError::TooLarge {
                len: data.len(),
                max: self.max_datagram,
            });
        }
        self.stats.sent += 1;
        self.stats.sent_bytes += data.len() as u64;
        let link = self.links.get(&(from, to)).copied().unwrap_or(self.default);
        if !self.queues.contains_key(&to) {
            self.stats.unroutable += 1;
            return Ok(());
        }
        if self.rng.chance(link.loss) {
            self.stats.lost += 1;
            return Ok(());
        }
        let copies = if self.rng.chance(link.duplicate) {
            self.stats.duplicated += 1;
            2
        } else {
            1
        };
        for _ in 0..copies {
            // Saturating throughout: conditions are the caller's numbers,
            // and a latency of `u64::MAX` means "never", not a panic.
            let mut delay = link.latency;
            if link.jitter > 0 {
                let extra = match link.jitter.checked_add(1) {
                    Some(range) => self.rng.next_u64() % range,
                    None => self.rng.next_u64(),
                };
                delay = delay.saturating_add(extra);
            }
            if self.rng.chance(link.reorder) {
                self.stats.reordered += 1;
                delay = delay.saturating_add(link.reorder_delay);
            }
            let flight = Flight {
                at: self.now.saturating_add(delay),
                order: self.order,
                from,
                data: data.to_vec(),
            };
            self.order += 1;
            if let Some(queue) = self.queues.get_mut(&to) {
                queue.push(flight);
            }
        }
        Ok(())
    }

    fn recv(&mut self, at: Addr) -> Option<(Addr, Vec<u8>)> {
        let queue = self.queues.get_mut(&at)?;
        if queue.peek()?.at > self.now {
            return None;
        }
        let flight = queue.pop()?;
        self.stats.delivered += 1;
        Some((flight.from, flight.data))
    }
}

/// A network in one process: a clock, a seeded generator, and every datagram
/// between its endpoints that has not arrived yet.
///
/// Time only moves when [`set_time`](Self::set_time) is called. A datagram
/// sent at time `t` over a link with latency `l` can be received once the
/// clock reads `t + l` or later, plus whatever jitter and reordering added.
///
/// Cloning gives another handle on the same network.
#[derive(Clone)]
pub struct SimNetwork {
    inner: Rc<RefCell<Inner>>,
}

impl SimNetwork {
    /// A network whose every link has `conditions`, with the clock at zero.
    /// The same seed and the same calls give the same deliveries.
    pub fn new(seed: u64, conditions: LinkConditions) -> Self {
        Self {
            inner: Rc::new(RefCell::new(Inner {
                now: 0,
                rng: Rng::new(seed),
                default: conditions,
                links: BTreeMap::new(),
                queues: BTreeMap::new(),
                order: 0,
                max_datagram: 1500,
                stats: SimStats::default(),
            })),
        }
    }

    /// The endpoint at `addr`. A second endpoint for the same address shares
    /// its queue of arrivals with the first.
    pub fn endpoint(&self, addr: Addr) -> SimEndpoint {
        self.inner.borrow_mut().queues.entry(addr).or_default();
        SimEndpoint {
            inner: Rc::clone(&self.inner),
            addr,
        }
    }

    /// Moves the clock. It does not run backwards: an earlier time is ignored.
    pub fn set_time(&self, now: Micros) {
        let mut inner = self.inner.borrow_mut();
        inner.now = inner.now.max(now);
    }

    pub fn time(&self) -> Micros {
        self.inner.borrow().now
    }

    /// Conditions for every link without its own.
    pub fn set_conditions(&self, conditions: LinkConditions) {
        self.inner.borrow_mut().default = conditions;
    }

    /// Conditions for datagrams from `from` to `to` only; the other direction
    /// is a different link.
    pub fn set_link(&self, from: Addr, to: Addr, conditions: LinkConditions) {
        self.inner.borrow_mut().links.insert((from, to), conditions);
    }

    /// The largest datagram `send` accepts; 1500 bytes unless changed.
    pub fn set_max_datagram(&self, bytes: usize) {
        self.inner.borrow_mut().max_datagram = bytes;
    }

    pub fn stats(&self) -> SimStats {
        self.inner.borrow().stats
    }

    /// Datagrams sent and not yet received, whether or not they are due.
    pub fn in_flight(&self) -> usize {
        self.inner
            .borrow()
            .queues
            .values()
            .map(BinaryHeap::len)
            .sum()
    }
}

/// One address on a [`SimNetwork`].
pub struct SimEndpoint {
    inner: Rc<RefCell<Inner>>,
    addr: Addr,
}

impl SimEndpoint {
    pub fn addr(&self) -> Addr {
        self.addr
    }
}

impl Transport for SimEndpoint {
    fn send(&mut self, to: Addr, datagram: &[u8]) -> Result<(), TransportError> {
        self.inner.borrow_mut().send(self.addr, to, datagram)
    }

    fn recv(&mut self) -> Option<(Addr, Vec<u8>)> {
        self.inner.borrow_mut().recv(self.addr)
    }
}
