//! Hostile input: random bytes, and real traffic damaged in every way the
//! test can think of, fed to everything that parses. Nothing may panic,
//! and nothing may grow beyond its configured bounds.

mod common;

use common::{random_bytes, random_position, registry, Health, Label, Position};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use threers_math::Rng;
use threers_net::{
    decode_snapshot, encode_snapshot, Addr, BitReader, Client, ClientFrame, Connection,
    ConnectionConfig, LifecycleEvent, LinkConditions, ReplicationClient, ReplicationConfig,
    ReplicationServer, Server, ServerConfig, SimNetwork, SnapshotHeader, Transport, TransportError,
    World, CHANNEL_RELIABLE, CHANNEL_UNRELIABLE,
};

/// One of the ways a datagram can be wrong.
fn damage(rng: &mut Rng, original: &[u8], other: &[u8]) -> Vec<u8> {
    let mut data = original.to_vec();
    match rng.below(7) {
        // Flipped bits.
        0 => {
            for _ in 0..1 + rng.below(8) {
                if !data.is_empty() {
                    let at = rng.below(data.len());
                    data[at] ^= 1 << rng.below(8);
                }
            }
        }
        // Cut short.
        1 => data.truncate(rng.below(data.len() + 1)),
        // Junk on the end.
        2 => {
            let extra = rng.below(64);
            data.extend(random_bytes(rng, extra));
        }
        // A run of bytes overwritten.
        3 => {
            if !data.is_empty() {
                let start = rng.below(data.len());
                let end = (start + 1 + rng.below(16)).min(data.len());
                for byte in &mut data[start..end] {
                    *byte = rng.next_u32() as u8;
                }
            }
        }
        // The head of one packet and the tail of another.
        4 => {
            let cut = rng.below(data.len().min(other.len()) + 1);
            data.truncate(cut);
            data.extend_from_slice(&other[cut..]);
        }
        // A run of bytes set to all ones: lengths and counts at their
        // largest.
        5 => {
            if !data.is_empty() {
                let start = rng.below(data.len());
                let end = (start + 1 + rng.below(10)).min(data.len());
                data[start..end].fill(0xFF);
            }
        }
        // Everything after a valid-looking header replaced.
        _ => {
            let keep = rng.below(data.len().min(24) + 1);
            data.truncate(keep);
            let extra = rng.below(200);
            data.extend(random_bytes(rng, extra));
        }
    }
    data
}

/// A transport that keeps a copy of everything sent through it.
struct Tap<T> {
    inner: T,
    log: Rc<RefCell<Vec<Vec<u8>>>>,
}

impl<T: Transport> Transport for Tap<T> {
    fn send(&mut self, to: Addr, datagram: &[u8]) -> Result<(), TransportError> {
        self.log.borrow_mut().push(datagram.to_vec());
        self.inner.send(to, datagram)
    }
    fn recv(&mut self) -> Option<(Addr, Vec<u8>)> {
        self.inner.recv()
    }
}

/// A real session's datagrams, each way, and the token they carry.
fn record_session(config: &ConnectionConfig) -> (Vec<Vec<u8>>, Vec<Vec<u8>>, u64) {
    let net = SimNetwork::new(
        1,
        LinkConditions {
            latency: 5_000,
            loss: 0.1,
            ..LinkConditions::PERFECT
        },
    );
    let (up, down) = (
        Rc::new(RefCell::new(Vec::new())),
        Rc::new(RefCell::new(Vec::new())),
    );
    let server_config = ServerConfig {
        connection: config.clone(),
        ..ServerConfig::default()
    };
    let mut server = Server::new(
        Tap {
            inner: net.endpoint(Addr(9)),
            log: down.clone(),
        },
        server_config,
    )
    .unwrap();
    let mut client = Client::connect(
        Tap {
            inner: net.endpoint(Addr(1)),
            log: up.clone(),
        },
        Addr(9),
        config.clone(),
        0,
        4242,
    )
    .unwrap();
    let mut rng = Rng::new(2);
    for tick in 1..=400u64 {
        let now = tick * 10_000;
        net.set_time(now);
        server.receive(now);
        client.receive(now);
        while server.poll_event().is_some() {}
        while client.recv().is_some() {}
        if client.is_connected() && tick % 3 == 0 {
            // Small and large, both channels, both ways.
            let len = if tick % 30 == 0 { 5000 } else { rng.below(300) };
            let message = random_bytes(&mut rng, len);
            client.send(CHANNEL_RELIABLE, &message).unwrap();
            client.send(CHANNEL_UNRELIABLE, &message).unwrap();
            server.send(Addr(1), CHANNEL_RELIABLE, &message).unwrap();
            server.send(Addr(1), CHANNEL_UNRELIABLE, &message).unwrap();
        }
        server.flush(now);
        client.flush(now);
    }
    let token = client.connection().token();
    assert!(client.is_connected() && token != 0);
    (up.take(), down.take(), token)
}

#[test]
fn damaged_traffic_never_panics_a_connection_or_bloats_it() {
    let config = Arc::new(ConnectionConfig {
        max_message_size: 16_000,
        max_reassembly_bytes: 32_000,
        ..ConnectionConfig::default()
    });
    let (up, down, token) = record_session(&config);
    assert!(up.len() > 300 && down.len() > 300);
    let mut rng = Rng::new(3);
    for (stream, name) in [(&up, "up"), (&down, "down")] {
        // A connection that is who the recorded traffic was for.
        let mut victim = Connection::accept(config.clone(), 0, token).unwrap();
        let mut accepted = 0u64;
        let mut refused = 0u64;
        let mut closed = 0;
        for round in 0..60_000u64 {
            // One flipped bit turns a payload into a goodbye with the right
            // token, which is a legitimate way to be closed. Start again.
            if !victim.is_connected() {
                closed += 1;
                victim = Connection::accept(config.clone(), round * 100, token).unwrap();
            }
            let original = &stream[rng.below(stream.len())];
            let other = &stream[rng.below(stream.len())];
            let datagram = damage(&mut rng, original, other);
            match victim.handle_datagram(round * 100, &datagram) {
                Ok(()) => accepted += 1,
                Err(_) => refused += 1,
            }
            while let Some((channel, message)) = victim.recv() {
                assert!(channel <= 1);
                assert!(message.len() <= config.max_message_size);
            }
            // What it holds is bounded by its configuration, whatever it
            // was told.
            assert!(
                victim.buffered_bytes() <= config.max_reassembly_bytes + config.max_message_size,
                "{name}: holding {} bytes",
                victim.buffered_bytes()
            );
            if round % 97 == 0 {
                let mut sent = 0;
                victim.flush(round * 100, &mut |bytes| {
                    assert!(bytes.len() <= config.max_packet_size);
                    sent += 1;
                });
                assert!(sent <= config.max_packets_per_flush);
            }
        }
        // The damage was not all rejected at the door: plenty of it got
        // past the protocol id and token and into the channel logic.
        assert!(accepted > 5_000, "{name}: {accepted} accepted");
        assert!(refused > 5_000, "{name}: {refused} refused");
        assert!(closed < 1_000, "{name}: closed {closed} times");
    }
}

#[test]
fn random_bytes_never_panic_a_connection_in_any_state() {
    let config = Arc::new(ConnectionConfig::default());
    let id = config.protocol_id.to_le_bytes();
    let mut rng = Rng::new(4);
    let mut connecting = Connection::connect(config.clone(), 0, 55).unwrap();
    let mut connected = Connection::accept(config.clone(), 0, 0).unwrap();
    let mut closed = Connection::accept(config.clone(), 0, 7).unwrap();
    closed.close();
    let mut got_in = 0;
    for round in 0..150_000u64 {
        let len = rng.below(120);
        let mut datagram = random_bytes(&mut rng, len);
        // Most with the right first four bytes, or they would all stop
        // there; and often a zero token, which is the one `connected` has.
        if rng.chance(0.9) && datagram.len() >= 4 {
            datagram[..4].copy_from_slice(&id);
        }
        if rng.chance(0.5) && datagram.len() >= 13 {
            let kind = datagram[4] & 7;
            datagram[4..13].fill(0);
            datagram[4] = kind;
        }
        for connection in [&mut connecting, &mut connected, &mut closed] {
            let _ = connection.handle_datagram(round, &datagram);
            while connection.recv().is_some() {}
            if round % 251 == 0 {
                connection.flush(round, &mut |_| {});
            }
        }
        assert!(
            connected.buffered_bytes() <= config.max_reassembly_bytes + config.max_message_size
        );
        got_in += connected.stats().packets_received;
        // Noise that happens to be a goodbye closes it; carry on afresh.
        connected = Connection::accept(config.clone(), round, 0).unwrap();
    }
    // Some of it got in.
    assert!(got_in > 100, "{got_in} accepted");
}

#[test]
fn a_server_under_a_flood_of_garbage_and_forged_requests_still_serves() {
    let net = SimNetwork::new(5, LinkConditions::PERFECT);
    let config = ServerConfig {
        max_pending: 32,
        pending_timeout: 500_000,
        ..ServerConfig::default()
    };
    let mut server = Server::new(net.endpoint(Addr(9)), config.clone()).unwrap();
    let (recorded, _, _) = record_session(&config.connection);
    let request = recorded[0].clone();
    assert_eq!(request.len(), 64);
    let mut rng = Rng::new(6);
    let mut flooders: Vec<_> = (0..2000u64)
        .map(|i| net.endpoint(Addr(10_000 + i)))
        .collect();
    let mut now = 0;
    for round in 0..20 {
        now += 10_000;
        net.set_time(now);
        for (i, flooder) in flooders.iter_mut().enumerate() {
            // Valid requests from addresses that will never answer the
            // challenge, and damaged copies of real packets.
            let datagram = if (i + round) % 2 == 0 {
                request.clone()
            } else {
                let original = &recorded[rng.below(recorded.len())];
                damage(&mut rng, original, &request)
            };
            flooder.send(Addr(9), &datagram).unwrap();
        }
        server.receive(now);
        server.flush(now);
        assert_eq!(server.clients().count(), 0);
        assert_eq!(server.poll_event(), None);
    }
    // It answered at most one challenge per pending slot per expiry
    // period, not one per request: 20 rounds in 0.2 s is under one period.
    let answered = net.stats().sent - 20 * 2000;
    assert!(answered <= 32 * 20, "{answered} replies");
    assert!(server.stats().rejected > 20_000);

    // The flood stops, the table drains, and an honest client gets in.
    let mut client = Client::connect(
        net.endpoint(Addr(1)),
        Addr(9),
        config.connection.clone(),
        now,
        99,
    )
    .unwrap();
    for _ in 0..200 {
        now += 10_000;
        net.set_time(now);
        server.receive(now);
        client.receive(now);
        server.flush(now);
        client.flush(now);
    }
    assert!(client.is_connected());
    assert_eq!(server.clients().collect::<Vec<_>>(), vec![Addr(1)]);
}

#[test]
fn damaged_snapshots_and_journals_are_errors_or_bounded_results() {
    let registry = registry();
    let mut rng = Rng::new(7);
    let mut world = World::new(registry.clone());
    let config = ReplicationConfig {
        max_entities: 200,
        ..ReplicationConfig::default()
    };
    let mut server = ReplicationServer::<u8>::new(registry.clone(), config);
    server.add_client(0);
    let mut client = ReplicationClient::new(registry.clone(), config);
    let mut ids = Vec::new();
    let mut messages = Vec::new();
    let mut journal = Vec::new();
    for tick in 1..=60u32 {
        for _ in 0..3 {
            let id = world.spawn();
            ids.push(id);
            world.insert(id, &random_position(&mut rng)).unwrap();
        }
        for _ in 0..5 {
            let id = ids[rng.below(ids.len())];
            if world.contains(id) {
                world.insert(id, &Health(rng.below(101) as u8)).unwrap();
                let len = rng.below(12);
                world
                    .insert(id, &Label(random_bytes(&mut rng, len)))
                    .unwrap();
            }
        }
        if tick % 4 == 0 {
            world.despawn(ids[rng.below(ids.len())]);
        }
        let out = server.build(0, tick, &world, &mut |_, _| true).unwrap();
        // The honest client follows along, a tick behind in its
        // acknowledgements so that deltas are in play.
        client.on_snapshot(&out.snapshot).unwrap();
        if tick > 1 {
            server.acknowledge(0, tick - 1).unwrap();
        }
        messages.push(out.snapshot);
        journal.extend(out.journal);
    }
    assert!(
        messages
            .iter()
            .filter(|m| SnapshotHeader::peek(m).unwrap().baseline.is_some())
            .count()
            > 50
    );

    let (mut ok, mut failed) = (0u32, 0u32);
    for _ in 0..40_000 {
        let original = &messages[rng.below(messages.len())];
        let other = &messages[rng.below(messages.len())];
        let message = damage(&mut rng, original, other);
        // Against whatever baseline it claims, if the honest client has it.
        let baseline = SnapshotHeader::peek(&message)
            .ok()
            .and_then(|h| h.baseline)
            .and_then(|tick| client.snapshot(tick));
        match decode_snapshot(&message, &registry, baseline, config.max_entities) {
            Ok((_, snapshot)) => {
                ok += 1;
                assert!(snapshot.len() <= config.max_entities);
                // Whatever came out can be read as its types.
                for id in snapshot.ids() {
                    let _ = snapshot.get::<Position>(id);
                    if let Some(label) = snapshot.get::<Label>(id) {
                        assert!(label.0.len() <= 32);
                    }
                    if snapshot.entity(id).unwrap().blob(1).is_some() {
                        assert!(snapshot.get::<Health>(id).unwrap().0 <= 100);
                    }
                }
                // And is itself a valid thing to encode and decode.
                let again = encode_snapshot(1, 0, None, &snapshot);
                let (_, back) =
                    decode_snapshot(&again, &registry, None, config.max_entities).unwrap();
                assert!(back == snapshot);
            }
            Err(_) => failed += 1,
        }
        // The stateful client takes the same abuse and keeps its head.
        let before = client.ack_tick();
        if client.on_snapshot(&message).is_err() {
            assert_eq!(client.ack_tick(), before);
        }
        let event = &journal[rng.below(journal.len())];
        let _ = LifecycleEvent::decode(&damage(&mut rng, event, original), &registry);
        let _ = ClientFrame::<Health>::decode(&message);
    }
    assert!(ok > 1000, "{ok} decoded");
    assert!(failed > 3_000, "{failed} failed");

    // Pure noise, too.
    for _ in 0..40_000 {
        let len = rng.below(100);
        let noise = random_bytes(&mut rng, len);
        if let Ok((_, snapshot)) = decode_snapshot(&noise, &registry, None, 50) {
            assert!(snapshot.len() <= 50);
        }
        let _ = LifecycleEvent::decode(&noise, &registry);
        let _ = ClientFrame::<Label>::decode(&noise);
    }
}

#[test]
fn a_bit_reader_survives_any_sequence_of_reads() {
    let mut rng = Rng::new(8);
    for _ in 0..3000 {
        let len = rng.below(40);
        let data = random_bytes(&mut rng, len);
        let mut r = BitReader::new(&data);
        for _ in 0..60 {
            let before = r.bit_pos();
            let ok = match rng.below(12) {
                0 => r.read_bits(rng.below(80) as u32).is_ok(),
                1 => r.read_varint().is_ok(),
                2 => r.read_signed_varint().is_ok(),
                3 => r.read_len(rng.below(1000)).is_ok(),
                4 => r.read_bytes(rng.below(1 << 20)).is_ok(),
                5 => r.read_quaternion(rng.below(40) as u32).is_ok(),
                6 => r.read_quantized(-1.0, 1.0, rng.below(40) as u32).is_ok(),
                7 => r
                    .read_ranged(rng.next_u64() as i64, rng.next_u64() as i64)
                    .is_ok(),
                8 => r.align().is_ok(),
                9 => r.read_vector3().is_ok(),
                10 => r.copy_bits(rng.below(400), rng.below(400)).is_ok(),
                _ => r.read_bool().is_ok(),
            };
            assert!(r.bit_pos() <= data.len() * 8);
            assert!(ok || r.bit_pos() >= before);
            assert_eq!(r.remaining_bits(), data.len() * 8 - r.bit_pos());
        }
    }
}
