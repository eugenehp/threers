//! Everything at once: a server and two clients over a lossy simulated
//! network, replicating a changing world through real connections.

mod common;

use common::{random_position, registry, Health};
use std::collections::{BTreeMap, BTreeSet};
use threers_math::Rng;
use threers_net::{
    Addr, Client, ClientFrame, ConnectionConfig, EntityId, EntityState, LifecycleEvent,
    LinkConditions, Registry, ReplicationClient, ReplicationConfig, ReplicationServer, Server,
    ServerConfig, ServerEvent, SimEndpoint, SimNetwork, Snapshot, World, CHANNEL_RELIABLE,
    CHANNEL_UNRELIABLE,
};

const SERVER: Addr = Addr(500);
const TICK: u64 = 16_667;

/// Each client is shown one half of the world, by entity id, and every
/// entity whose health is 100.
fn relevant(client: Addr, registry: &Registry, id: EntityId, state: &EntityState) -> bool {
    id.0 as u64 % 2 == client.0 % 2 || state.get::<Health>(registry) == Some(Health(100))
}

struct Player {
    addr: Addr,
    net: Client<SimEndpoint>,
    replica: ReplicationClient,
    /// Ticks of the snapshots decoded, in order.
    decoded: Vec<u32>,
    /// The journal as it arrived.
    events: Vec<LifecycleEvent>,
}

#[test]
fn two_clients_follow_a_changing_world_through_loss() {
    let registry = registry();
    let conditions = LinkConditions {
        latency: 40_000,
        jitter: 15_000,
        loss: 0.15,
        duplicate: 0.05,
        reorder: 0.05,
        reorder_delay: 50_000,
    };
    let net = SimNetwork::new(77, conditions);
    // The component list is part of the protocol.
    let connection = ConnectionConfig {
        protocol_id: ConnectionConfig::default().protocol_id ^ registry.schema_hash(),
        ..ConnectionConfig::default()
    };
    let config = ServerConfig {
        connection: connection.clone(),
        ..ServerConfig::default()
    };
    let mut server = Server::new(net.endpoint(SERVER), config).unwrap();
    let replication = ReplicationConfig::default();
    let mut replicator = ReplicationServer::<Addr>::new(registry.clone(), replication);
    let mut players: Vec<Player> = [Addr(1), Addr(2)]
        .into_iter()
        .map(|addr| Player {
            addr,
            net: Client::connect(net.endpoint(addr), SERVER, connection.clone(), 0, addr.0)
                .unwrap(),
            replica: ReplicationClient::new(registry.clone(), replication),
            decoded: Vec::new(),
            events: Vec::new(),
        })
        .collect();

    let mut rng = Rng::new(78);
    let mut world = World::new(registry.clone());
    let mut ids: Vec<EntityId> = Vec::new();
    // What the server showed each client at each tick, and the set of
    // entities that was, for checking against afterwards.
    let mut shown: BTreeMap<(Addr, u32), Snapshot> = BTreeMap::new();
    let mut last_tick = 0;

    for tick in 1..=1200u32 {
        let now = tick as u64 * TICK;
        net.set_time(now);

        // --- server ---
        server.receive(now);
        while let Some(event) = server.poll_event() {
            match event {
                ServerEvent::Connected(addr) => replicator.add_client(addr),
                ServerEvent::Disconnected(addr, reason) => panic!("{addr:?} dropped: {reason:?}"),
                ServerEvent::Message {
                    from,
                    channel,
                    data,
                } => {
                    assert_eq!(channel, CHANNEL_UNRELIABLE);
                    let frame = ClientFrame::<Health>::decode(&data).unwrap();
                    if let Some(acked) = frame.ack_tick {
                        replicator.acknowledge(from, acked).unwrap();
                    }
                }
            }
        }
        // The world changes for the first 1000 ticks and then rests.
        if tick <= 1000 {
            if rng.chance(0.2) {
                let id = world.spawn();
                world.insert(id, &random_position(&mut rng)).unwrap();
                world.insert(id, &Health(rng.below(101) as u8)).unwrap();
                ids.push(id);
            }
            for _ in 0..3 {
                if let Some(&id) = rng.pick(&ids)
                    && world.contains(id)
                {
                    world.insert(id, &random_position(&mut rng)).unwrap();
                }
            }
            if rng.chance(0.3)
                && let Some(&id) = rng.pick(&ids)
                && world.contains(id)
            {
                // Health 100 makes it relevant to everyone.
                let health = if rng.chance(0.3) {
                    100
                } else {
                    rng.below(100) as u8
                };
                world.insert(id, &Health(health)).unwrap();
            }
            if rng.chance(0.08)
                && let Some(&id) = rng.pick(&ids)
            {
                world.despawn(id);
            }
        }
        let clients: Vec<Addr> = replicator.clients().collect();
        for addr in clients {
            let out = replicator
                .build(addr, tick, &world, &mut |id, state| {
                    relevant(addr, &registry, id, state)
                })
                .unwrap();
            server
                .send(addr, CHANNEL_UNRELIABLE, &out.snapshot)
                .unwrap();
            for message in &out.journal {
                server.send(addr, CHANNEL_RELIABLE, message).unwrap();
            }
            let view = world
                .snapshot()
                .filtered(|id, state| relevant(addr, &registry, id, state));
            shown.insert((addr, tick), view);
            last_tick = tick;
        }
        server.flush(now);

        // --- clients ---
        for player in &mut players {
            player.net.receive(now);
            while let Some((channel, message)) = player.net.recv() {
                if channel == CHANNEL_RELIABLE {
                    player
                        .events
                        .push(player.replica.on_journal(&message).unwrap());
                    continue;
                }
                // Every snapshot that arrives can be applied: the server
                // never builds on a baseline this client does not hold.
                let header = player.replica.on_snapshot(&message).expect("decodes");
                let Some(header) = header else { continue };
                player.decoded.push(header.tick);
                let (_, latest) = player.replica.latest().unwrap();
                assert!(
                    latest == &shown[&(player.addr, header.tick)],
                    "{:?} differs from the server at tick {}",
                    player.addr,
                    header.tick
                );
            }
            if player.net.is_connected() {
                let frame = ClientFrame::<Health> {
                    ack_tick: player.replica.ack_tick(),
                    first_sequence: 0,
                    inputs: Vec::new(),
                };
                player
                    .net
                    .send(CHANNEL_UNRELIABLE, &frame.encode())
                    .unwrap();
            }
            player.net.flush(now);
        }
    }

    assert!(world.len() > 50, "{} entities", world.len());
    assert!(net.stats().lost > 500);
    for player in &players {
        // Snapshots: an increasing subsequence of the ticks, most of them,
        // ending at the very last one sent (the world rested for the last
        // 200 ticks, plenty for one to get through).
        assert!(player.decoded.windows(2).all(|w| w[0] < w[1]));
        assert!(
            player.decoded.len() > 500,
            "{} snapshots",
            player.decoded.len()
        );
        assert!(
            player.decoded.len() < 1150,
            "{} snapshots through 15% loss",
            player.decoded.len()
        );
        let (tick, latest) = player.replica.latest().unwrap();
        assert!(tick > 1150);
        assert!(latest == &shown[&(player.addr, last_tick)]);
        assert!(!latest.is_empty());

        // The journal: replaying it gives, at every tick, exactly the set
        // of entities the server showed this client at that tick. Since a
        // spawn must be of something absent and a despawn of something
        // present, that pins every event: none missing, none twice, none
        // out of order.
        let first = *shown
            .keys()
            .find(|(addr, _)| *addr == player.addr)
            .map(|(_, t)| t)
            .unwrap();
        let mut present: BTreeSet<EntityId> = BTreeSet::new();
        let mut events = player.events.iter().peekable();
        let mut expected_events = 0;
        let mut previous: BTreeSet<EntityId> = BTreeSet::new();
        for tick in first..=last_tick {
            while let Some(event) = events.next_if(|e| match e {
                LifecycleEvent::Spawned { tick: at, .. }
                | LifecycleEvent::Despawned { tick: at, .. } => *at == tick,
            }) {
                match event {
                    LifecycleEvent::Spawned { id, state, .. } => {
                        assert!(present.insert(*id), "{id:?} spawned twice");
                        assert_eq!(Some(state), shown[&(player.addr, tick)].entity(*id));
                    }
                    LifecycleEvent::Despawned { id, destroyed, .. } => {
                        assert!(present.remove(id), "{id:?} despawned while absent");
                        // Destroyed entities never come back; ones that
                        // only left view still exist somewhere.
                        let other = players.iter().find(|p| p.addr != player.addr).unwrap();
                        let elsewhere = shown
                            [&(other.addr, tick.max(first_tick_of(&shown, other.addr)))]
                            .contains(*id);
                        assert!(!(*destroyed && elsewhere));
                    }
                }
            }
            let truth: BTreeSet<EntityId> = shown[&(player.addr, tick)].ids().collect();
            assert!(
                present == truth,
                "{:?} journal is wrong at tick {tick}",
                player.addr
            );
            expected_events += truth.symmetric_difference(&previous).count();
            previous = truth;
        }
        assert!(
            events.next().is_none(),
            "journal has events for ticks that never were"
        );
        assert_eq!(player.events.len(), expected_events);
        assert!(expected_events > 100, "{expected_events} events");

        // The connection did its part quietly.
        let stats = player.net.connection().stats();
        assert_eq!(stats.malformed, 0);
        assert!(stats.duplicates > 0);
        assert_eq!(player.net.connection().unacked_messages(), 0);
    }
    assert_eq!(server.stats().rejected, 0);
}

fn first_tick_of(shown: &BTreeMap<(Addr, u32), Snapshot>, addr: Addr) -> u32 {
    shown
        .keys()
        .find(|(a, _)| *a == addr)
        .map_or(0, |(_, t)| *t)
}
