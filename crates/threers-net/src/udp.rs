//! Datagrams over a real UDP socket.

use crate::error::TransportError;
use crate::transport::{Addr, Transport};
use std::collections::HashMap;
use std::hash::{BuildHasher, RandomState};
use std::io::{self, ErrorKind};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, SocketAddrV6, ToSocketAddrs, UdpSocket};

/// The largest payload an IPv4 UDP datagram has room for.
const MAX_DATAGRAM: usize = 65_507;

/// How many IPv6 peers are remembered at once.
const MAX_PEERS: usize = 4096;

/// Set in the [`Addr`] of an IPv6 peer.
const V6: u64 = 1 << 63;

/// A non-blocking UDP socket as a [`Transport`].
///
/// An IPv4 peer's [`Addr`] is its address and port, so it needs no memory. An
/// IPv6 peer's does not fit and is a hash of them under a key drawn at random
/// for each socket; the socket remembers the most recent few thousand, so that
/// a flood of forged senders costs a bounded amount. A peer pushed out by such
/// a flood gets the same `Addr` back with its next datagram, so its connection
/// survives.
///
/// Nothing here is encrypted or authenticated beyond the handshake's salts:
/// whoever can read the traffic can forge it.
#[derive(Debug)]
pub struct UdpTransport {
    socket: UdpSocket,
    /// Bound to an IPv6 address, where IPv4 peers have mapped addresses.
    v6: bool,
    key: RandomState,
    /// IPv6 peers, with when each was last heard of or asked for.
    peers: HashMap<Addr, (SocketAddrV6, u64)>,
    clock: u64,
    buffer: Vec<u8>,
}

impl UdpTransport {
    /// Binds a socket: port 0 for any free one, as a client wants.
    pub fn bind(address: impl ToSocketAddrs) -> io::Result<Self> {
        let socket = UdpSocket::bind(address)?;
        socket.set_nonblocking(true)?;
        Ok(Self {
            v6: socket.local_addr()?.is_ipv6(),
            socket,
            key: RandomState::new(),
            peers: HashMap::new(),
            clock: 0,
            buffer: vec![0; MAX_DATAGRAM],
        })
    }

    /// The address it is bound to, with the port that was picked.
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.socket.local_addr()
    }

    /// The [`Addr`] that stands for a socket address on this transport, as
    /// [`Client::connect`](crate::Client::connect) needs for its server.
    pub fn addr(&mut self, peer: SocketAddr) -> Addr {
        let peer = match peer {
            SocketAddr::V4(p) if self.v6 => {
                SocketAddrV6::new(p.ip().to_ipv6_mapped(), p.port(), 0, 0)
            }
            SocketAddr::V4(p) => {
                return Addr(u64::from(u32::from(*p.ip())) << 16 | u64::from(p.port()));
            }
            SocketAddr::V6(p) => p,
        };
        let identity = (peer.ip().octets(), peer.port(), peer.scope_id());
        let addr = Addr(self.key.hash_one(identity) | V6);
        if self.peers.len() >= MAX_PEERS && !self.peers.contains_key(&addr) {
            // Half at a time, so a flood pays for the search rarely.
            let mut times: Vec<u64> = self.peers.values().map(|p| p.1).collect();
            let (_, &mut median, _) = times.select_nth_unstable(MAX_PEERS / 2);
            self.peers.retain(|_, p| p.1 > median);
        }
        self.clock += 1;
        self.peers.insert(addr, (peer, self.clock));
        addr
    }

    /// The socket address behind an [`Addr`], or `None` for an IPv6 peer this
    /// transport does not remember.
    pub fn socket_addr(&self, addr: Addr) -> Option<SocketAddr> {
        if addr.0 & V6 != 0 {
            return self.peers.get(&addr).map(|p| p.0.into());
        }
        let ip = Ipv4Addr::from(u32::try_from(addr.0 >> 16).ok()?);
        Some(SocketAddrV4::new(ip, addr.0 as u16).into())
    }
}

impl Transport for UdpTransport {
    /// A full send buffer counts as a datagram lost on the way.
    fn send(&mut self, to: Addr, datagram: &[u8]) -> Result<(), TransportError> {
        if datagram.len() > MAX_DATAGRAM {
            return Err(TransportError::TooLarge {
                len: datagram.len(),
                max: MAX_DATAGRAM,
            });
        }
        let peer = self.socket_addr(to).ok_or(TransportError::UnknownAddress)?;
        match self.socket.send_to(datagram, peer) {
            Ok(_) => Ok(()),
            Err(e) if e.kind() == ErrorKind::WouldBlock => Ok(()),
            Err(e) => Err(TransportError::Io(e.kind())),
        }
    }

    fn recv(&mut self) -> Option<(Addr, Vec<u8>)> {
        loop {
            match self.socket.recv_from(&mut self.buffer) {
                Ok((len, from)) => return Some((self.addr(from), self.buffer[..len].to_vec())),
                // What some systems say of an *earlier* send whose peer had
                // gone. There may be good datagrams behind it.
                Err(e)
                    if matches!(
                        e.kind(),
                        ErrorKind::ConnectionReset
                            | ErrorKind::ConnectionRefused
                            | ErrorKind::Interrupted
                    ) => {}
                Err(_) => return None,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_ipv4_address_survives_the_round_trip() {
        let mut t = UdpTransport::bind("127.0.0.1:0").unwrap();
        for text in ["127.0.0.1:1", "255.255.255.255:65535", "10.1.2.3:27015"] {
            let peer: SocketAddr = text.parse().unwrap();
            let addr = t.addr(peer);
            assert_eq!(t.socket_addr(addr), Some(peer));
        }
        assert!(t.peers.is_empty(), "IPv4 needs no table");
    }

    /// The table stays bounded, and a forgotten peer is the same peer again.
    #[test]
    fn a_flood_of_ipv6_senders_is_bounded_and_forgets_nobody_for_good() {
        let mut t = UdpTransport::bind("127.0.0.1:0").unwrap();
        let peer = |n: u32| SocketAddr::new(std::net::Ipv6Addr::from(u128::from(n)).into(), 7);
        let first = t.addr(peer(1));
        assert_eq!(t.socket_addr(first), Some(peer(1)));
        for n in 2..3 * MAX_PEERS as u32 {
            t.addr(peer(n));
            assert!(t.peers.len() <= MAX_PEERS);
        }
        assert_eq!(t.socket_addr(first), None);
        assert_eq!(t.send(first, b"x"), Err(TransportError::UnknownAddress));
        assert_eq!(t.addr(peer(1)), first);
        assert_eq!(t.socket_addr(first), Some(peer(1)));
    }
}
