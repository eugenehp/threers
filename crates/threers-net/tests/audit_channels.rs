//! The connection layer driven directly, over a wire the test owns, at the
//! places a short run never reaches: sequence numbers wrapping round, a
//! peer that is authentic and hostile, and a handshake someone is trying
//! to spoil.

use std::sync::Arc;
use threers_math::Rng;
use threers_net::{
    Addr, BitWriter, ChannelKind, Client, Connection, ConnectionConfig, LinkConditions,
    PacketError, Server, ServerConfig, ServerEvent, SimNetwork, Transport,
};

/// A one-way link kept by the test: loss, repeats, reordering, and now and
/// then a copy that turns up seconds late, long after its sequence number
/// has left every window.
struct Wire {
    rng: Rng,
    flights: Vec<(u64, u64, Vec<u8>)>,
    order: u64,
    carried: u64,
}

impl Wire {
    fn new(seed: u64) -> Self {
        Self {
            rng: Rng::new(seed),
            flights: Vec::new(),
            order: 0,
            carried: 0,
        }
    }

    fn send(&mut self, now: u64, data: &[u8]) {
        self.carried += 1;
        if self.rng.chance(0.02) {
            let late = now + 1_000_000 + self.rng.below(2_000_000) as u64;
            self.flights.push((late, self.order, data.to_vec()));
            self.order += 1;
        }
        if self.rng.chance(0.3) {
            return;
        }
        let copies = if self.rng.chance(0.1) { 2 } else { 1 };
        for _ in 0..copies {
            let mut delay = 5_000 + self.rng.below(20_000) as u64;
            if self.rng.chance(0.2) {
                delay += 60_000;
            }
            self.flights.push((now + delay, self.order, data.to_vec()));
            self.order += 1;
        }
    }

    fn due(&mut self, now: u64) -> Vec<Vec<u8>> {
        let mut due: Vec<(u64, u64, Vec<u8>)> = Vec::new();
        let mut rest = Vec::new();
        for flight in self.flights.drain(..) {
            if flight.0 <= now {
                due.push(flight)
            } else {
                rest.push(flight)
            }
        }
        self.flights = rest;
        due.sort_by_key(|f| (f.0, f.1));
        due.into_iter().map(|f| f.2).collect()
    }
}

/// Message 'n' of a stream: its number, then a length and filler that
/// follow from the number, so the receiver can check it without a copy.
fn message(stream: u8, n: u32) -> Vec<u8> {
    let mut x = (n as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ stream as u64;
    let mut next = || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    // One to a packet mostly (a 128-byte packet has 106 bytes for
    // sections and a section costs 11 over its data); now and then one of
    // twenty-odd fragments, or nothing at all.
    let len = match n % 500 {
        7 => 2000 + (next() % 500) as usize,
        11 => 0,
        _ => 60 + (next() % 36) as usize,
    };
    let mut data = n.to_le_bytes().to_vec();
    data.extend((0..len).map(|_| next() as u8));
    data
}

#[test]
fn streams_stay_exact_while_message_and_packet_numbers_wrap_round() {
    let config = Arc::new(ConnectionConfig {
        channels: vec![
            ChannelKind::ReliableOrdered,
            ChannelKind::UnreliableSequenced,
            ChannelKind::ReliableOrdered,
        ],
        max_packet_size: 128,
        ..ConnectionConfig::default()
    });
    // Two ends that have, as far as each knows, finished a handshake.
    let token = 0xFEED_F00D_0BAD_CAFE;
    let mut a = Connection::accept(config.clone(), 0, token).unwrap();
    let mut b = Connection::accept(config.clone(), 0, token).unwrap();
    let (mut a_to_b, mut b_to_a) = (Wire::new(1), Wire::new(2));

    // Past 65536 on the main stream, so its 16-bit message numbers wrap;
    // its packets, one message each and some sent twice, wrap sooner.
    const MAIN: u32 = 70_000;
    const SIDE: u32 = 4_000;
    let (mut sent_main, mut sent_side_a, mut sent_side_b) = (0u32, 0u32, 0u32);
    let (mut got_main, mut got_side_a, mut got_side_b) = (0u32, 0u32, 0u32);
    let mut sequenced_sent = 0u32;
    let mut sequenced_last: Option<u32> = None;
    let mut sequenced_got = 0u32;
    let mut now = 0u64;
    let mut ticks = 0u64;
    while got_main < MAIN || got_side_a < SIDE || got_side_b < SIDE {
        ticks += 1;
        assert!(
            ticks < 400_000,
            "stalled at {got_main} main, {got_side_a} and {got_side_b} side"
        );
        now += 5_000;
        for datagram in a_to_b.due(now) {
            // Honest traffic, however late or repeated, is never an error.
            assert_eq!(b.handle_datagram(now, &datagram), Ok(()));
        }
        for datagram in b_to_a.due(now) {
            assert_eq!(a.handle_datagram(now, &datagram), Ok(()));
        }
        while let Some((channel, data)) = b.recv() {
            let n = u32::from_le_bytes(data[..4].try_into().unwrap());
            match channel {
                0 => {
                    assert_eq!(n, got_main, "main stream out of order");
                    assert!(data == message(0, n), "main message {n} damaged");
                    got_main += 1;
                }
                1 => {
                    assert!(
                        sequenced_last.is_none_or(|last| n > last),
                        "sequenced went back to {n}"
                    );
                    assert!(data == message(1, n));
                    sequenced_last = Some(n);
                    sequenced_got += 1;
                }
                _ => {
                    assert_eq!(n, got_side_a, "side stream out of order");
                    assert!(data == message(2, n));
                    got_side_a += 1;
                }
            }
        }
        while let Some((channel, data)) = a.recv() {
            assert_eq!(channel, 2);
            let n = u32::from_le_bytes(data[..4].try_into().unwrap());
            assert_eq!(n, got_side_b);
            assert!(data == message(3, n));
            got_side_b += 1;
        }
        // Keep a couple of hundred in flight: old and new together.
        while sent_main < MAIN && a.unacked_messages() < 200 {
            a.send(0, &message(0, sent_main)).unwrap();
            sent_main += 1;
        }
        if sent_side_a < SIDE && ticks.is_multiple_of(3) {
            a.send(2, &message(2, sent_side_a)).unwrap();
            sent_side_a += 1;
        }
        if sent_side_b < SIDE && ticks.is_multiple_of(2) {
            b.send(2, &message(3, sent_side_b)).unwrap();
            sent_side_b += 1;
        }
        if ticks.is_multiple_of(4) {
            a.send(1, &message(1, sequenced_sent)).unwrap();
            sequenced_sent += 1;
        }
        a.flush(now, &mut |bytes| {
            assert!(bytes.len() <= 128, "a {}-byte datagram", bytes.len());
            a_to_b.send(now, bytes);
        });
        b.flush(now, &mut |bytes| {
            assert!(bytes.len() <= 128, "a {}-byte datagram", bytes.len());
            b_to_a.send(now, bytes);
        });
    }
    assert_eq!((got_main, got_side_a, got_side_b), (MAIN, SIDE, SIDE));
    // Both 16-bit counters went round at least once.
    assert!(
        a.stats().packets_sent > 70_000,
        "{} packets",
        a.stats().packets_sent
    );
    assert!(a.stats().fragments_resent > 10_000);
    // The sequenced stream lost some and delivered many, never backwards.
    assert!(sequenced_got > sequenced_sent / 3 && sequenced_got < sequenced_sent);
    // Late copies really were replayed at it, and were dropped as repeats.
    assert!(
        b.stats().duplicates > 1_000,
        "{} duplicates",
        b.stats().duplicates
    );

    // Left alone, both ends acknowledge everything and hold nothing.
    for _ in 0..2_000 {
        now += 5_000;
        for datagram in a_to_b.due(now) {
            assert_eq!(b.handle_datagram(now, &datagram), Ok(()));
        }
        // The last sequenced messages may still be landing.
        while let Some((channel, _)) = b.recv() {
            assert_eq!(channel, 1);
        }
        for datagram in b_to_a.due(now) {
            assert_eq!(a.handle_datagram(now, &datagram), Ok(()));
        }
        a.flush(now, &mut |bytes| a_to_b.send(now, bytes));
        b.flush(now, &mut |bytes| b_to_a.send(now, bytes));
    }
    assert_eq!((a.unacked_messages(), b.unacked_messages()), (0, 0));
    assert_eq!((a.buffered_bytes(), b.buffered_bytes()), (0, 0));
    assert_eq!((a.recv(), b.recv()), (None, None));
}

/// One piece of a message, as the packet format lays it out.
struct Piece<'a> {
    channel: u8,
    id: u16,
    fragment: Option<(u16, u16)>,
    data: &'a [u8],
}

/// A payload packet built by hand from the documented layout: what a peer
/// that holds the token but not this crate could send.
fn payload(protocol: u32, token: u64, seq: u16, pieces: &[Piece<'_>]) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.write_u32(protocol);
    w.write_bits(4, 3);
    w.write_u64(token);
    w.write_u16(seq);
    w.write_bool(false);
    w.write_u16(0);
    w.write_u32(0);
    w.write_u8(pieces.len() as u8);
    for piece in pieces {
        w.write_bits(piece.channel as u64, 3);
        w.write_u16(piece.id);
        w.write_bool(piece.fragment.is_some());
        if let Some((index, count)) = piece.fragment {
            w.write_u16(index);
            w.write_u16(count);
        }
        w.write_varint(piece.data.len() as u64);
        w.align();
        w.write_bytes(piece.data);
    }
    w.finish()
}

#[test]
fn an_authentic_hostile_peer_cannot_make_a_receiver_hold_more_than_its_limits() {
    let config = Arc::new(ConnectionConfig {
        max_message_size: 4_096,
        max_reassembly_bytes: 8_192,
        ..ConnectionConfig::default()
    });
    let limit = config.max_message_size + config.max_reassembly_bytes;
    let token = 77;
    let protocol = config.protocol_id;
    let filler = vec![0xA5u8; 1_100];

    // First, that the hand-built packets are the real format: a whole
    // message and a split one, by hand, are delivered.
    let mut victim = Connection::accept(config.clone(), 0, token).unwrap();
    let whole = payload(
        protocol,
        token,
        0,
        &[Piece {
            channel: 1,
            id: 0,
            fragment: None,
            data: b"hello",
        }],
    );
    assert_eq!(victim.handle_datagram(0, &whole), Ok(()));
    assert_eq!(victim.recv(), Some((1, b"hello".to_vec())));
    let split = payload(
        protocol,
        token,
        1,
        &[
            Piece {
                channel: 1,
                id: 1,
                fragment: Some((1, 2)),
                data: b"world",
            },
            Piece {
                channel: 1,
                id: 1,
                fragment: Some((0, 2)),
                data: &filler[..40],
            },
        ],
    );
    assert_eq!(victim.handle_datagram(0, &split), Ok(()));
    let (_, joined) = victim.recv().unwrap();
    assert_eq!(joined.len(), 45);
    assert_eq!(&joined[40..], b"world");

    // A message claimed to be 65535 fragments of 32 bytes is refused at
    // its first fragment, not after two megabytes have been kept.
    let huge = payload(
        protocol,
        token,
        2,
        &[Piece {
            channel: 1,
            id: 2,
            fragment: Some((0, u16::MAX)),
            data: &filler[..32],
        }],
    );
    assert!(matches!(
        victim.handle_datagram(0, &huge),
        Err(PacketError::MessageTooLarge { max: 4_096, .. })
    ));
    // One-byte fragments, which would cost far more to track than to send.
    let tiny = payload(
        protocol,
        token,
        3,
        &[Piece {
            channel: 1,
            id: 2,
            fragment: Some((0, 4_000)),
            data: &filler[..1],
        }],
    );
    assert!(matches!(
        victim.handle_datagram(0, &tiny),
        Err(PacketError::BadFragment(_))
    ));
    // A last fragment that arrives first is held to the size of the others
    // once one of them shows what that is.
    let mut fresh = Connection::accept(config.clone(), 0, token).unwrap();
    let backwards = payload(
        protocol,
        token,
        0,
        &[
            Piece {
                channel: 1,
                id: 0,
                fragment: Some((2, 3)),
                data: &filler[..300],
            },
            Piece {
                channel: 1,
                id: 0,
                fragment: Some((0, 3)),
                data: &filler[..40],
            },
        ],
    );
    assert_eq!(
        fresh.handle_datagram(0, &backwards),
        Err(PacketError::BadFragment("last fragment is the largest"))
    );
    // A whole message over the limit, on either kind of channel.
    for channel in [0, 1] {
        let config = Arc::new(ConnectionConfig {
            max_message_size: 1_000,
            ..ConnectionConfig::default()
        });
        let mut small = Connection::accept(config, 0, token).unwrap();
        let over = payload(
            protocol,
            token,
            0,
            &[Piece {
                channel,
                id: 0,
                fragment: None,
                data: &filler[..1_001],
            }],
        );
        assert!(matches!(
            small.handle_datagram(0, &over),
            Err(PacketError::MessageTooLarge {
                len: 1_001,
                max: 1_000
            })
        ));
        assert_eq!(small.recv(), None);
    }
    assert!(victim.buffered_bytes() <= limit);

    // Then everything a peer could say with well-formed packets: pieces of
    // any message near or far, any fragment numbering, any size.
    let mut rng = Rng::new(0xBAD);
    let mut victim = Connection::accept(config.clone(), 0, token).unwrap();
    let (mut accepted, mut refused, mut delivered, mut peak) = (0u32, 0u32, 0u32, 0usize);
    for round in 0..120_000u32 {
        let pieces: Vec<Piece<'_>> = (0..1 + rng.below(3))
            .map(|_| {
                let id = match rng.below(4) {
                    // Around where the stream is, where pieces are kept.
                    0 | 1 => (delivered as u16).wrapping_add(rng.below(300) as u16),
                    2 => (delivered as u16).wrapping_sub(rng.below(50) as u16),
                    _ => rng.next_u32() as u16,
                };
                let fragment = match rng.below(5) {
                    0 => None,
                    1 => Some((rng.next_u32() as u16, rng.next_u32() as u16)),
                    2 => Some((rng.below(4) as u16, 4)),
                    3 => Some((rng.below(120) as u16, 120)),
                    _ => Some((rng.below(3) as u16, 3)),
                };
                let len = match rng.below(5) {
                    0 => 0,
                    1 => 32,
                    2 => 300,
                    3 => rng.below(400),
                    _ => 34,
                };
                Piece {
                    channel: rng.below(3) as u8,
                    id,
                    fragment,
                    data: &filler[..len],
                }
            })
            .collect();
        let datagram = payload(protocol, token, round as u16, &pieces);
        assert!(datagram.len() <= 1_400);
        match victim.handle_datagram(round as u64 * 1_000, &datagram) {
            Ok(()) => accepted += 1,
            Err(_) => refused += 1,
        }
        while let Some((channel, message)) = victim.recv() {
            assert!(channel <= 1 && message.len() <= config.max_message_size);
            if channel == 1 {
                delivered += 1;
            }
        }
        peak = peak.max(victim.buffered_bytes());
        assert!(
            victim.buffered_bytes() <= limit,
            "holding {}",
            victim.buffered_bytes()
        );
        if round % 50 == 0 {
            victim.flush(round as u64 * 1_000, &mut |bytes| {
                assert!(bytes.len() <= config.max_packet_size)
            });
        }
        assert!(victim.is_connected());
    }
    // The attack reached the reassembly code and filled its budget; it
    // was not all turned away at the door.
    assert!(
        accepted > 20_000 && refused > 1_000,
        "{accepted} accepted, {refused} refused"
    );
    assert!(
        peak > config.max_reassembly_bytes / 2,
        "peak {peak}, {delivered} delivered"
    );
}

/// A connection request built by hand: protocol, kind 0, a salt, padding.
fn forged_request(protocol: u32, salt: u64) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.write_u32(protocol);
    w.write_bits(0, 3);
    w.write_u64(salt);
    let mut bytes = w.finish();
    bytes.resize(64, 0);
    bytes
}

#[test]
fn forged_requests_from_a_clients_address_do_not_stop_it_connecting() {
    const SERVER: Addr = Addr(500);
    const VICTIM: Addr = Addr(1);
    let net = SimNetwork::new(
        3,
        LinkConditions {
            latency: 20_000,
            ..LinkConditions::PERFECT
        },
    );
    let mut server = Server::new(net.endpoint(SERVER), ServerConfig::default()).unwrap();
    let mut client = Client::connect(
        net.endpoint(VICTIM),
        SERVER,
        ConnectionConfig::default(),
        0,
        0x1234,
    )
    .unwrap();
    // Someone who can put the victim's address on a datagram but cannot
    // read what is sent to it: a second endpoint that only ever sends.
    let mut spoofer = net.endpoint(VICTIM);
    let protocol = ConnectionConfig::default().protocol_id;
    let mut rng = Rng::new(4);
    let mut connected_at = None;
    let mut events = Vec::new();
    for tick in 1..=300u64 {
        let now = tick * 10_000;
        net.set_time(now);
        // One forged request a tick, each with a salt of its own.
        spoofer
            .send(SERVER, &forged_request(protocol, rng.next_u64()))
            .unwrap();
        server.receive(now);
        while let Some(event) = server.poll_event() {
            events.push(event);
        }
        server.flush(now);
        client.receive(now);
        client.flush(now);
        if client.is_connected() && connected_at.is_none() {
            connected_at = Some(tick);
        }
    }
    // Request out, challenge back, response out, first payload back: four
    // 20 ms hops and a tick or two of waiting.
    let at = connected_at.expect("the client connected in spite of the forgeries");
    assert!(at <= 12, "connected at tick {at}");
    assert_eq!(events, vec![ServerEvent::Connected(VICTIM)]);
    assert_eq!(
        server.connection(VICTIM).unwrap().token(),
        client.connection().token()
    );
    assert!(client.is_connected());
}
