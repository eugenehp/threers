//! Connections over a bad network: the handshake, both channel kinds,
//! timeouts and the round-trip estimate.

mod common;

use common::random_bytes;
use threers_math::Rng;
use threers_net::{
    Addr, ChannelKind, Client, ConfigError, ConnectionConfig, ConnectionState, DisconnectReason,
    LinkConditions, SendError, Server, ServerConfig, ServerEvent, SimEndpoint, SimNetwork,
    CHANNEL_RELIABLE, CHANNEL_UNRELIABLE,
};

const SERVER: Addr = Addr(1000);

/// Thirty percent loss each way, with everything else wrong too.
const HOSTILE: LinkConditions = LinkConditions {
    latency: 30_000,
    jitter: 20_000,
    loss: 0.3,
    duplicate: 0.1,
    reorder: 0.2,
    reorder_delay: 80_000,
};

struct Harness {
    net: SimNetwork,
    server: Server<SimEndpoint>,
    clients: Vec<Client<SimEndpoint>>,
    now: u64,
}

impl Harness {
    fn new(seed: u64, conditions: LinkConditions, config: ServerConfig, clients: usize) -> Self {
        let net = SimNetwork::new(seed, conditions);
        let server = Server::new(net.endpoint(SERVER), config.clone()).unwrap();
        let clients = (0..clients)
            .map(|i| {
                let endpoint = net.endpoint(Addr(i as u64 + 1));
                Client::connect(
                    endpoint,
                    SERVER,
                    config.connection.clone(),
                    0,
                    77 + i as u64,
                )
                .unwrap()
            })
            .collect();
        Self {
            net,
            server,
            clients,
            now: 0,
        }
    }

    /// Moves time on and reads the network on both sides.
    fn begin(&mut self, dt: u64) {
        self.now += dt;
        self.net.set_time(self.now);
        self.server.receive(self.now);
        for client in &mut self.clients {
            client.receive(self.now);
        }
    }

    /// Sends what both sides have due.
    fn end(&mut self) {
        self.server.flush(self.now);
        for client in &mut self.clients {
            client.flush(self.now);
        }
    }

    fn step(&mut self, dt: u64) {
        self.begin(dt);
        self.end();
    }

    fn connect(&mut self) -> Vec<ServerEvent> {
        let mut events = Vec::new();
        for _ in 0..2000 {
            self.step(10_000);
            while let Some(event) = self.server.poll_event() {
                events.push(event);
            }
            if self.clients.iter().all(Client::is_connected) {
                return events;
            }
        }
        panic!("clients did not connect");
    }
}

#[test]
fn the_handshake_completes_under_heavy_loss() {
    let mut h = Harness::new(1, HOSTILE, ServerConfig::default(), 3);
    assert_eq!(h.clients[0].state(), ConnectionState::Connecting);
    let events = h.connect();
    let mut connected: Vec<Addr> = events
        .iter()
        .map(|e| match e {
            ServerEvent::Connected(addr) => *addr,
            other => panic!("unexpected {other:?}"),
        })
        .collect();
    connected.sort();
    // Each client exactly once, however many times its packets were
    // repeated by the client or duplicated by the network.
    assert_eq!(connected, vec![Addr(1), Addr(2), Addr(3)]);
    assert_eq!(h.server.clients().collect::<Vec<_>>(), connected);
    // Both ends derived the same token, and different clients different ones.
    let tokens: Vec<u64> = h.clients.iter().map(|c| c.connection().token()).collect();
    for (i, token) in tokens.iter().enumerate() {
        assert_eq!(
            h.server.connection(Addr(i as u64 + 1)).unwrap().token(),
            *token
        );
    }
    assert!(tokens[0] != tokens[1] && tokens[1] != tokens[2]);
}

/// Messages of mixed sizes: mostly small, some empty, a few needing dozens
/// of fragments.
fn mixed_messages(rng: &mut Rng, count: usize) -> Vec<Vec<u8>> {
    (0..count)
        .map(|i| {
            let len = match i % 97 {
                0 => 5_000 + rng.below(25_000),
                1 => 0,
                _ => rng.below(400),
            };
            random_bytes(rng, len)
        })
        .collect()
}

#[test]
fn reliable_delivers_everything_once_in_order_under_30_percent_loss() {
    let mut h = Harness::new(2, HOSTILE, ServerConfig::default(), 1);
    h.connect();
    let mut rng = Rng::new(22);
    let down = mixed_messages(&mut rng, 700);
    let up = mixed_messages(&mut rng, 700);
    let payload: usize = down.iter().map(Vec::len).sum();
    let (mut got_down, mut got_up) = (Vec::new(), Vec::new());
    let (mut next_down, mut next_up) = (0, 0);
    let mut ticks = 0;
    while got_down.len() < down.len() || got_up.len() < up.len() {
        ticks += 1;
        assert!(
            ticks < 100_000,
            "stalled at {} down, {} up",
            got_down.len(),
            got_up.len()
        );
        h.begin(10_000);
        while let Some(event) = h.server.poll_event() {
            match event {
                ServerEvent::Message {
                    from,
                    channel,
                    data,
                } => {
                    assert_eq!((from, channel), (Addr(1), CHANNEL_RELIABLE));
                    got_up.push(data);
                }
                other => panic!("unexpected {other:?}"),
            }
        }
        while let Some((channel, data)) = h.clients[0].recv() {
            assert_eq!(channel, CHANNEL_RELIABLE);
            got_down.push(data);
        }
        // A few new messages a tick, so that old and new are in flight
        // together.
        for _ in 0..3 {
            if next_down < down.len() {
                h.server
                    .send(Addr(1), CHANNEL_RELIABLE, &down[next_down])
                    .unwrap();
                next_down += 1;
            }
            if next_up < up.len() {
                h.clients[0].send(CHANNEL_RELIABLE, &up[next_up]).unwrap();
                next_up += 1;
            }
        }
        h.end();
    }
    // Exactly what was sent, in the order it was sent: nothing missing,
    // nothing twice, nothing out of place.
    assert!(got_down == down, "server to client stream differs");
    assert!(got_up == up, "client to server stream differs");

    // The network really was that bad.
    let net = h.net.stats();
    assert!(net.lost as f64 > 0.25 * net.sent as f64);
    assert!(net.duplicated > 0 && net.reordered > 0);

    // Resends were selective. With 30% loss a fragment needs 1/0.7 = 1.43
    // sends on average, and more because the acknowledgement can be lost
    // too; resending whole messages or whole windows would cost many times
    // the payload. Twice and a half, headers included, is the ceiling.
    let stats = h.server.connection(Addr(1)).unwrap().stats();
    assert!(stats.fragments_resent > 0);
    assert!(
        (stats.bytes_sent as f64) < 2.5 * payload as f64,
        "{} bytes sent for {payload} of payload",
        stats.bytes_sent
    );

    // Once everything is acknowledged both sides go quiet and hold nothing.
    for _ in 0..500 {
        h.step(10_000);
    }
    let server_side = h.server.connection(Addr(1)).unwrap();
    assert_eq!(server_side.unacked_messages(), 0);
    assert_eq!(server_side.buffered_bytes(), 0);
    assert_eq!(h.clients[0].connection().unacked_messages(), 0);
    assert_eq!(h.clients[0].connection().buffered_bytes(), 0);
    assert_eq!(h.clients[0].recv(), None);
}

#[test]
fn sequenced_delivers_an_increasing_subsequence_intact() {
    let mut h = Harness::new(3, HOSTILE, ServerConfig::default(), 1);
    h.connect();
    // Message n is n as four bytes, then filler derived from n; every
    // seventh is three fragments long.
    let message = |n: u32| {
        let len = if n.is_multiple_of(7) { 3000 } else { 40 };
        let mut data = n.to_le_bytes().to_vec();
        data.extend((0..len).map(|i| (n as usize * 31 + i) as u8));
        data
    };
    let sent = 3000u32;
    let mut received = Vec::new();
    for tick in 0..sent + 200 {
        h.begin(10_000);
        while let Some((channel, data)) = h.clients[0].recv() {
            assert_eq!(channel, CHANNEL_UNRELIABLE);
            let n = u32::from_le_bytes(data[..4].try_into().unwrap());
            assert!(data == message(n), "message {n} arrived damaged");
            received.push(n);
        }
        if tick < sent {
            h.server
                .send(Addr(1), CHANNEL_UNRELIABLE, &message(tick))
                .unwrap();
        }
        h.end();
    }
    // Never an older one after a newer one, never one twice.
    assert!(received.windows(2).all(|w| w[0] < w[1]));
    // A message survives if it is not lost (0.7) and is not overtaken by a
    // later one; with this much jitter and reordering most of a half do.
    // Sent once each: the stream is far from complete.
    let fraction = received.len() as f64 / sent as f64;
    assert!((0.15..0.75).contains(&fraction), "delivered {fraction}");
    // Split messages need all three fragments (0.7 cubed, before
    // overtaking) and some still make it.
    let large = received.iter().filter(|n| *n % 7 == 0).count();
    assert!(large > 10, "{large} large messages");
    assert!(large < received.len() / 7);
    // Nothing was resent.
    assert_eq!(
        h.server
            .connection(Addr(1))
            .unwrap()
            .stats()
            .fragments_resent,
        0
    );
}

#[test]
fn the_receiver_never_holds_more_than_its_budget() {
    let mut config = ServerConfig::default();
    config.connection.max_message_size = 64_000;
    config.connection.max_reassembly_bytes = 20_000;
    let conditions = LinkConditions {
        latency: 20_000,
        jitter: 10_000,
        loss: 0.2,
        ..LinkConditions::PERFECT
    };
    let mut h = Harness::new(4, conditions, config, 1);
    h.connect();
    let mut rng = Rng::new(44);
    // Every message is bigger than the whole budget, so the receiver has
    // to refuse fragments of all but the one it is waiting for.
    let messages: Vec<Vec<u8>> = (0..40)
        .map(|_| {
            let len = 30_000 + rng.below(30_000);
            random_bytes(&mut rng, len)
        })
        .collect();
    for message in &messages {
        h.server.send(Addr(1), CHANNEL_RELIABLE, message).unwrap();
    }
    let mut got = Vec::new();
    let mut peak = 0;
    let mut ticks = 0;
    while got.len() < messages.len() {
        ticks += 1;
        assert!(ticks < 200_000, "stalled at {}", got.len());
        h.begin(10_000);
        // The client sends nothing, so all it holds is what it received.
        peak = peak.max(h.clients[0].connection().buffered_bytes());
        while let Some((_, data)) = h.clients[0].recv() {
            got.push(data);
        }
        h.end();
    }
    assert!(got == messages);
    assert!(peak <= 20_000 + 64_000, "held {peak} bytes");
    // And the budget was really in play.
    assert!(peak > 20_000, "held only {peak} bytes");
}

#[test]
fn round_trip_time_matches_the_link() {
    let conditions = LinkConditions {
        latency: 40_000,
        ..LinkConditions::PERFECT
    };
    let mut h = Harness::new(5, conditions, ServerConfig::default(), 1);
    h.connect();
    // Nothing has made the round trip yet.
    assert_eq!(h.clients[0].connection().rtt().rtt(), None);
    for _ in 0..400 {
        h.begin(5_000);
        h.clients[0].send(CHANNEL_UNRELIABLE, b"ping").unwrap();
        h.server.send(Addr(1), CHANNEL_UNRELIABLE, b"pong").unwrap();
        h.end();
    }
    // 40 ms out, acknowledged at the peer's flush in the same tick, 40 ms
    // back: 80 ms, and never less. Both sides poll every 5 ms, which is
    // the most the estimate can exceed it by.
    for rtt in [
        h.clients[0].connection().rtt(),
        h.server.connection(Addr(1)).unwrap().rtt(),
    ] {
        let estimate = rtt.rtt().unwrap();
        assert!((80_000..=85_000).contains(&estimate), "rtt {estimate}");
        assert!(rtt.deviation().unwrap() < 5_000);
        let config = ConnectionConfig::default();
        let rto = rtt.rto(config.initial_rto, config.min_rto, config.max_rto);
        assert!((80_000..=105_000).contains(&rto), "rto {rto}");
    }

    // A slower link is noticed.
    h.net.set_conditions(LinkConditions {
        latency: 100_000,
        ..LinkConditions::PERFECT
    });
    for _ in 0..800 {
        h.begin(5_000);
        h.clients[0].send(CHANNEL_UNRELIABLE, b"ping").unwrap();
        h.server.send(Addr(1), CHANNEL_UNRELIABLE, b"pong").unwrap();
        h.end();
    }
    let estimate = h.clients[0].connection().rtt().rtt().unwrap();
    assert!((200_000..=205_000).contains(&estimate), "rtt {estimate}");
}

#[test]
fn silence_times_out_on_both_sides() {
    let mut h = Harness::new(6, LinkConditions::PERFECT, ServerConfig::default(), 2);
    h.connect();
    // Client 0 stops talking; client 1 carries on.
    let stopped = h.now;
    let mut dropped_at = None;
    for _ in 0..700 {
        h.now += 10_000;
        h.net.set_time(h.now);
        h.server.receive(h.now);
        h.clients[1].receive(h.now);
        h.server.flush(h.now);
        h.clients[1].flush(h.now);
        while let Some(event) = h.server.poll_event() {
            assert_eq!(
                event,
                ServerEvent::Disconnected(Addr(1), DisconnectReason::TimedOut)
            );
            dropped_at = Some(h.now);
        }
    }
    // Five seconds after its last packet, which was up to a keep-alive
    // interval (a quarter second) before it stopped.
    let silent_for = dropped_at.expect("server noticed") - stopped;
    assert!(
        (4_700_000..=5_010_000).contains(&silent_for),
        "after {silent_for}"
    );
    assert_eq!(h.server.clients().collect::<Vec<_>>(), vec![Addr(2)]);
    assert!(h.clients[1].is_connected());
    assert_eq!(
        h.server.send(Addr(1), CHANNEL_RELIABLE, b"x"),
        Err(SendError::UnknownPeer)
    );

    // Now the server stops: the remaining client gives up too.
    for _ in 0..600 {
        h.now += 10_000;
        h.net.set_time(h.now);
        h.clients[1].receive(h.now);
        h.clients[1].flush(h.now);
    }
    assert_eq!(
        h.clients[1].state(),
        ConnectionState::Disconnected(DisconnectReason::TimedOut)
    );
    assert_eq!(
        h.clients[1].send(CHANNEL_RELIABLE, b"x"),
        Err(SendError::NotConnected)
    );
}

#[test]
fn connecting_to_nobody_times_out() {
    let net = SimNetwork::new(7, LinkConditions::PERFECT);
    let mut client = Client::connect(
        net.endpoint(Addr(1)),
        SERVER,
        ConnectionConfig::default(),
        0,
        1,
    )
    .unwrap();
    let mut now = 0;
    while now < 4_990_000 {
        now += 10_000;
        client.flush(now);
        assert_eq!(client.state(), ConnectionState::Connecting);
    }
    client.flush(5_000_000);
    assert_eq!(
        client.state(),
        ConnectionState::Disconnected(DisconnectReason::TimedOut)
    );
    // It asked once every handshake interval, with padded requests.
    let stats = client.connection().stats();
    assert_eq!(stats.packets_sent, 50);
    assert_eq!(stats.bytes_sent, 50 * 64);
}

#[test]
fn a_full_server_denies_and_a_freed_slot_is_reusable() {
    let config = ServerConfig {
        max_clients: 1,
        ..ServerConfig::default()
    };
    let net = SimNetwork::new(8, LinkConditions::PERFECT);
    let mut server = Server::new(net.endpoint(SERVER), config.clone()).unwrap();
    let connect = |addr: u64, salt: u64, now: u64| {
        Client::connect(
            net.endpoint(Addr(addr)),
            SERVER,
            config.connection.clone(),
            now,
            salt,
        )
        .unwrap()
    };
    let mut first = connect(1, 11, 0);
    let mut second = connect(2, 22, 0);
    let mut now = 0;
    let mut pump =
        |server: &mut Server<SimEndpoint>, clients: &mut [&mut Client<SimEndpoint>], ticks: u32| {
            for _ in 0..ticks {
                now += 10_000;
                net.set_time(now);
                server.receive(now);
                for client in clients.iter_mut() {
                    client.receive(now);
                }
                server.flush(now);
                for client in clients.iter_mut() {
                    client.flush(now);
                }
            }
            now
        };
    pump(&mut server, &mut [&mut first], 20);
    assert!(first.is_connected());
    pump(&mut server, &mut [&mut first, &mut second], 50);
    assert_eq!(
        second.state(),
        ConnectionState::Disconnected(DisconnectReason::Denied)
    );
    assert_eq!(server.stats().denied, 1);
    assert_eq!(server.poll_event(), Some(ServerEvent::Connected(Addr(1))));
    assert_eq!(server.poll_event(), None);

    // The first client leaves, politely.
    first.close();
    assert_eq!(
        first.state(),
        ConnectionState::Disconnected(DisconnectReason::ClosedLocally)
    );
    pump(&mut server, &mut [&mut first], 5);
    assert_eq!(
        server.poll_event(),
        Some(ServerEvent::Disconnected(
            Addr(1),
            DisconnectReason::ClosedByPeer
        ))
    );
    assert_eq!(server.clients().count(), 0);

    // Now there is room.
    let now = pump(&mut server, &mut [], 1);
    let mut third = connect(3, 33, now);
    pump(&mut server, &mut [&mut third], 20);
    assert!(third.is_connected());
    assert_eq!(server.poll_event(), Some(ServerEvent::Connected(Addr(3))));

    // The server can end it too.
    server.disconnect(Addr(3));
    pump(&mut server, &mut [&mut third], 5);
    assert_eq!(
        third.state(),
        ConnectionState::Disconnected(DisconnectReason::ClosedByPeer)
    );
    assert_eq!(
        server.poll_event(),
        Some(ServerEvent::Disconnected(
            Addr(3),
            DisconnectReason::ClosedLocally
        ))
    );
}

#[test]
fn reconnecting_from_the_same_address_replaces_the_old_connection() {
    let mut h = Harness::new(9, LinkConditions::PERFECT, ServerConfig::default(), 1);
    h.connect();
    let old_token = h.clients[0].connection().token();
    // The client process restarts: same address, new salt, no goodbye.
    h.clients[0] = Client::connect(
        h.net.endpoint(Addr(1)),
        SERVER,
        ConnectionConfig::default(),
        h.now,
        123_456,
    )
    .unwrap();
    let events = h.connect();
    assert_eq!(
        events,
        vec![
            ServerEvent::Disconnected(Addr(1), DisconnectReason::ClosedByPeer),
            ServerEvent::Connected(Addr(1)),
        ]
    );
    let token = h.server.connection(Addr(1)).unwrap().token();
    assert_ne!(token, old_token);
    assert_eq!(token, h.clients[0].connection().token());
    // And the new connection carries traffic.
    h.clients[0].send(CHANNEL_RELIABLE, b"hello again").unwrap();
    h.step(10_000);
    h.step(10_000);
    assert_eq!(
        h.server.poll_event(),
        Some(ServerEvent::Message {
            from: Addr(1),
            channel: CHANNEL_RELIABLE,
            data: b"hello again".to_vec()
        })
    );
}

#[test]
fn a_different_protocol_id_is_not_spoken_to() {
    let net = SimNetwork::new(10, LinkConditions::PERFECT);
    let mut server = Server::new(net.endpoint(SERVER), ServerConfig::default()).unwrap();
    let other = ConnectionConfig {
        protocol_id: 0xDEAD_BEEF,
        ..ConnectionConfig::default()
    };
    let mut client = Client::connect(net.endpoint(Addr(1)), SERVER, other, 0, 5).unwrap();
    for tick in 1..=100u64 {
        net.set_time(tick * 10_000);
        server.receive(tick * 10_000);
        client.receive(tick * 10_000);
        server.flush(tick * 10_000);
        client.flush(tick * 10_000);
    }
    assert_eq!(client.state(), ConnectionState::Connecting);
    assert_eq!(server.clients().count(), 0);
    assert_eq!(server.stats().rejected, 10);
    // The server said nothing at all.
    assert_eq!(net.stats().sent, 10);
}

#[test]
fn sends_are_checked() {
    let mut h = Harness::new(11, LinkConditions::PERFECT, ServerConfig::default(), 1);
    h.connect();
    let max = ConnectionConfig::default().max_message_size;
    let client = &mut h.clients[0];
    assert_eq!(client.send(5, b"x"), Err(SendError::UnknownChannel(5)));
    for channel in [CHANNEL_RELIABLE, CHANNEL_UNRELIABLE] {
        assert_eq!(
            client.send(channel, &vec![0; max + 1]),
            Err(SendError::MessageTooLarge { len: max + 1, max })
        );
        assert_eq!(client.send(channel, &vec![0; max]), Ok(()));
    }
    // The queue has a limit, and says so instead of growing without bound.
    let mut queued = 0;
    while client.send(CHANNEL_RELIABLE, &vec![0; max]).is_ok() {
        queued += 1;
        assert!(queued < 100);
    }
    assert_eq!(
        client.send(CHANNEL_RELIABLE, &vec![0; max]),
        Err(SendError::QueueFull)
    );
    assert_eq!(queued, 4 * 1024 * 1024 / max - 1);
}

#[test]
fn impossible_configurations_are_refused() {
    let base = ConnectionConfig::default();
    assert_eq!(base.validate(), Ok(()));
    let check = |config: ConnectionConfig, error: ConfigError| {
        assert_eq!(config.validate(), Err(error));
        let net = SimNetwork::new(0, LinkConditions::PERFECT);
        assert!(Client::connect(net.endpoint(Addr(1)), SERVER, config.clone(), 0, 0).is_err());
        let server = ServerConfig {
            connection: config,
            ..ServerConfig::default()
        };
        assert!(Server::new(net.endpoint(SERVER), server).is_err());
    };
    check(
        ConnectionConfig {
            channels: vec![],
            ..base.clone()
        },
        ConfigError::NoChannels,
    );
    check(
        ConnectionConfig {
            channels: vec![ChannelKind::ReliableOrdered; 9],
            ..base.clone()
        },
        ConfigError::TooManyChannels { count: 9, max: 8 },
    );
    check(
        ConnectionConfig {
            max_packet_size: 100,
            ..base.clone()
        },
        ConfigError::PacketSizeTooSmall {
            size: 100,
            min: 128,
        },
    );
    check(
        ConnectionConfig {
            max_packets_per_flush: 0,
            ..base.clone()
        },
        ConfigError::Zero("max_packets_per_flush"),
    );
    // 128-byte packets carry 95 bytes of message each; 65535 fragments of
    // that is the most a message can be.
    let small = ConnectionConfig {
        max_packet_size: 128,
        ..base.clone()
    };
    assert_eq!(small.fragment_size(), 95);
    check(
        ConnectionConfig {
            max_message_size: 95 * 65_535 + 1,
            ..small.clone()
        },
        ConfigError::MessageSizeTooLarge {
            size: 95 * 65_535 + 1,
            max: 95 * 65_535,
        },
    );
    assert_eq!(small.validate(), Ok(()));
}

#[test]
fn small_packets_and_many_channels_still_deliver() {
    let mut config = ServerConfig::default();
    config.connection.max_packet_size = 128;
    config.connection.channels = vec![
        ChannelKind::ReliableOrdered,
        ChannelKind::UnreliableSequenced,
        ChannelKind::ReliableOrdered,
    ];
    let conditions = LinkConditions {
        latency: 10_000,
        loss: 0.1,
        ..LinkConditions::PERFECT
    };
    let mut h = Harness::new(12, conditions, config, 1);
    h.connect();
    let mut rng = Rng::new(120);
    // Two reliable channels, each ordered in itself.
    let streams: Vec<Vec<Vec<u8>>> = (0..2)
        .map(|_| {
            (0..60)
                .map(|_| {
                    let len = rng.below(2000);
                    random_bytes(&mut rng, len)
                })
                .collect()
        })
        .collect();
    for i in 0..60 {
        h.clients[0].send(0, &streams[0][i]).unwrap();
        h.clients[0].send(2, &streams[1][i]).unwrap();
    }
    let mut got: Vec<Vec<Vec<u8>>> = vec![Vec::new(), Vec::new()];
    for _ in 0..20_000 {
        h.begin(10_000);
        while let Some(event) = h.server.poll_event() {
            if let ServerEvent::Message { channel, data, .. } = event {
                got[channel as usize / 2].push(data);
            }
        }
        h.end();
        if got[0].len() == 60 && got[1].len() == 60 {
            break;
        }
    }
    assert!(got == streams);
    // No datagram was larger than asked for.
    let stats = h.clients[0].connection().stats();
    assert!(stats.bytes_sent <= stats.packets_sent * 128);
}
