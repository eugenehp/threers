//! Snapshots and their deltas, checked against a model the test keeps for
//! itself.

mod common;

use common::{random_bytes, random_position, registry, Frozen, Health, Label, Position};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;
use threers_math::{Rng, Vector3};
use threers_net::{
    decode_snapshot, encode_snapshot, BitWriter, Component, Encode, EntityId, EntityState,
    LifecycleEvent, Registry, ReplError, ReplicationClient, ReplicationConfig, ReplicationServer,
    Snapshot, SnapshotHeader, World, MAX_COMPONENTS,
};

/// What the test believes an entity is, kept apart from the world under
/// test and never read back from it.
#[derive(Debug, Clone, Default, PartialEq)]
struct Model {
    position: Option<Position>,
    health: Option<Health>,
    label: Option<Label>,
    frozen: bool,
}

/// One random change to the world, mirrored in the model.
fn mutate(rng: &mut Rng, world: &mut World, model: &mut BTreeMap<EntityId, Model>) {
    let ids: Vec<EntityId> = model.keys().copied().collect();
    let pick = |rng: &mut Rng| ids[rng.below(ids.len())];
    match rng.below(if ids.is_empty() { 1 } else { 12 }) {
        0 => {
            let id = world.spawn();
            let mut entry = Model::default();
            if rng.chance(0.9) {
                let p = random_position(rng);
                world.insert(id, &p).unwrap();
                entry.position = Some(p);
            }
            if rng.chance(0.5) {
                let h = Health(rng.below(101) as u8);
                world.insert(id, &h).unwrap();
                entry.health = Some(h);
            }
            model.insert(id, entry);
        }
        1 if ids.len() > 60 => {
            let id = pick(rng);
            assert!(world.despawn(id));
            model.remove(&id);
        }
        2..=5 => {
            // A small move along one axis: the common case in a game.
            let id = pick(rng);
            let entry = model.get_mut(&id).unwrap();
            let mut p = entry.position.unwrap_or(Position(Vector3::ZERO)).0;
            p.x = (p.x + rng.range(-0.5, 0.5)).clamp(-500.0, 500.0);
            world.insert(id, &Position(p)).unwrap();
            entry.position = Some(Position(p));
        }
        6 => {
            // A teleport, often across a relevance boundary.
            let id = pick(rng);
            let p = random_position(rng);
            world.insert(id, &p).unwrap();
            model.get_mut(&id).unwrap().position = Some(p);
        }
        7 => {
            let id = pick(rng);
            let h = Health(rng.below(101) as u8);
            world.insert(id, &h).unwrap();
            model.get_mut(&id).unwrap().health = Some(h);
        }
        8 => {
            let id = pick(rng);
            let len = rng.below(20);
            let label = Label(random_bytes(rng, len));
            world.insert(id, &label).unwrap();
            model.get_mut(&id).unwrap().label = Some(label);
        }
        9 => {
            let id = pick(rng);
            let had = model.get_mut(&id).unwrap().label.take().is_some();
            assert_eq!(world.remove::<Label>(id), Ok(had));
        }
        10 => {
            let id = pick(rng);
            let entry = model.get_mut(&id).unwrap();
            entry.frozen = !entry.frozen;
            if entry.frozen {
                world.insert(id, &Frozen).unwrap();
            } else {
                assert_eq!(world.remove::<Frozen>(id), Ok(true));
            }
        }
        _ => {
            let id = pick(rng);
            let had = model.get_mut(&id).unwrap().health.take().is_some();
            assert_eq!(world.remove::<Health>(id), Ok(had));
        }
    }
}

/// The relevance rule of the tests, on the model: client 0 sees the west,
/// client 1 the east, with an overlap; entities without a position are
/// seen by everyone.
fn relevant_in_model(client: u8, entry: &Model) -> bool {
    match entry.position {
        None => true,
        Some(p) if client == 0 => p.0.x < 100.0,
        Some(p) => p.0.x > -100.0,
    }
}

/// The same rule, as the interest filter sees it. It reads the quantised
/// position, so entities within a grid step of the boundary can differ from
/// the model; the tests keep entities off that sliver by construction of
/// the comparison (see `assert_matches_model`).
fn relevant_on_wire(client: u8, registry: &Registry, state: &EntityState) -> bool {
    match state.get::<Position>(registry) {
        None => true,
        Some(p) if client == 0 => p.0.x < 100.0,
        Some(p) => p.0.x > -100.0,
    }
}

/// Half a grid step of the 16-bit position, plus float rounding.
const POSITION_TOLERANCE: f32 = 1024.0 / 65535.0 / 2.0 + 1e-4;

fn assert_matches_model(client: u8, snapshot: &Snapshot, model: &BTreeMap<EntityId, Model>) {
    for (id, entry) in model {
        let near_boundary = entry
            .position
            .is_some_and(|p| (p.0.x.abs() - 100.0).abs() < 2.0 * POSITION_TOLERANCE);
        if near_boundary {
            continue;
        }
        assert_eq!(
            snapshot.contains(*id),
            relevant_in_model(client, entry),
            "entity {id:?}"
        );
        if !snapshot.contains(*id) {
            continue;
        }
        match (snapshot.get::<Position>(*id), entry.position) {
            (None, None) => {}
            (Some(got), Some(want)) => {
                let d = got.0 - want.0;
                assert!(
                    d.x.abs().max(d.y.abs()).max(d.z.abs()) <= POSITION_TOLERANCE,
                    "position of {id:?} is {got:?}, wanted {want:?}"
                );
            }
            other => panic!("position of {id:?}: {other:?}"),
        }
        assert_eq!(snapshot.get::<Health>(*id), entry.health);
        assert_eq!(snapshot.get::<Label>(*id), entry.label);
        assert_eq!(snapshot.get::<Frozen>(*id).is_some(), entry.frozen);
        let state = snapshot.entity(*id).unwrap();
        let components = entry.position.is_some() as usize
            + entry.health.is_some() as usize
            + entry.label.is_some() as usize
            + entry.frozen as usize;
        assert_eq!(state.len(), components);
    }
    for id in snapshot.ids() {
        assert!(
            model.contains_key(&id),
            "{id:?} is in the snapshot and not the world"
        );
    }
}

#[test]
fn delta_snapshots_reconstruct_the_state_bit_exactly_under_loss() {
    let registry = registry();
    let mut rng = Rng::new(1);
    let mut world = World::new(registry.clone());
    let mut model = BTreeMap::new();
    let config = ReplicationConfig::default();
    let mut server = ReplicationServer::<u8>::new(registry.clone(), config);
    let mut clients: Vec<ReplicationClient> = (0..2)
        .map(|_| ReplicationClient::new(registry.clone(), config))
        .collect();
    server.add_client(0);
    server.add_client(1);
    // Acknowledgements on their way back: (arrival tick, client, tick).
    let mut acks: VecDeque<(u32, u8, u32)> = VecDeque::new();
    // What each client has been told exists, by the journal.
    let mut told: Vec<BTreeSet<EntityId>> = vec![BTreeSet::new(), BTreeSet::new()];
    let (mut deltas, mut fulls, mut received) = (0, 0, 0);
    // Bytes of the deltas received, and of the same snapshots sent whole.
    let (mut delta_bytes, mut whole_bytes) = (0usize, 0usize);

    for tick in 1..=900u32 {
        for _ in 0..rng.below(6) {
            mutate(&mut rng, &mut world, &mut model);
        }
        acks.retain(|&(due, client, acked)| {
            if due <= tick {
                server.acknowledge(client, acked).unwrap();
            }
            due > tick
        });
        for client in 0..2u8 {
            let out = server
                .build(client, tick, &world, &mut |_, state| {
                    relevant_on_wire(client, &registry, state)
                })
                .unwrap();
            // The server's own view of this client's world at this tick,
            // for the bit-for-bit comparison.
            let truth = world
                .snapshot()
                .filtered(|_, state| relevant_on_wire(client, &registry, state));

            // The journal is reliable: every message arrives, in order.
            for message in &out.journal {
                match clients[client as usize].on_journal(message).unwrap() {
                    LifecycleEvent::Spawned {
                        id,
                        tick: at,
                        state,
                    } => {
                        assert_eq!(at, tick);
                        assert!(told[client as usize].insert(id), "{id:?} spawned twice");
                        assert_eq!(Some(&state), truth.entity(id));
                    }
                    LifecycleEvent::Despawned {
                        id,
                        tick: at,
                        destroyed,
                    } => {
                        assert_eq!(at, tick);
                        assert!(told[client as usize].remove(&id), "{id:?} despawned unseen");
                        assert_eq!(destroyed, !model.contains_key(&id));
                    }
                }
            }
            assert!(told[client as usize].iter().copied().eq(truth.ids()));

            // The snapshot is not: 30% are lost, and client 0 hears
            // nothing at all for 120 ticks, longer than any baseline lives.
            let blackout = client == 0 && (400..520).contains(&tick);
            if blackout || rng.chance(0.3) {
                continue;
            }
            if out.baseline.is_some() {
                deltas += 1;
                delta_bytes += out.snapshot.len();
                whole_bytes += encode_snapshot(tick, 0, None, &truth).len();
            } else {
                fulls += 1;
            }
            let replica = &mut clients[client as usize];
            let header = replica
                .on_snapshot(&out.snapshot)
                .expect("every snapshot the server sends decodes")
                .expect("and is new");
            received += 1;
            assert_eq!(
                header,
                SnapshotHeader {
                    tick,
                    input_ack: 0,
                    baseline: out.baseline
                }
            );
            let (latest_tick, latest) = replica.latest().unwrap();
            assert_eq!(latest_tick, tick);
            // Bit for bit what the server holds...
            assert!(*latest == truth, "client {client} differs at tick {tick}");
            // ...which is what the test's own model says it should be.
            assert_matches_model(client, latest, &model);
            // The acknowledgement can be lost too, and takes a while.
            if !rng.chance(0.3) {
                acks.push_back((
                    tick + 1 + rng.below(5) as u32,
                    client,
                    replica.ack_tick().unwrap(),
                ));
            }
            if client == 0 && tick == 520 {
                // First word after the blackout: the old baseline is gone
                // on both sides, so this one had to stand alone.
                assert_eq!(out.baseline, None);
            }
        }
    }
    assert!(received > 1000);
    // Deltas were the rule; full snapshots only at the start, after the
    // blackout, and nowhere else.
    assert!(deltas > 10 * fulls, "{deltas} deltas, {fulls} full");
    assert!(fulls >= 3);
    // The worlds were not trivial.
    assert!(model.len() > 40, "{} entities", model.len());
    // Even with baselines several ticks old and a busy world, the deltas
    // were a fraction of what whole snapshots would have cost.
    assert!(
        delta_bytes * 3 < whole_bytes,
        "{delta_bytes} against {whole_bytes}"
    );
}

#[test]
fn a_short_lived_entity_is_in_the_journal_even_if_no_snapshot_showed_it() {
    let registry = registry();
    let mut world = World::new(registry.clone());
    let config = ReplicationConfig::default();
    let mut server = ReplicationServer::<u32>::new(registry.clone(), config);
    let mut client = ReplicationClient::new(registry.clone(), config);
    server.add_client(7);
    let all = &mut |_: EntityId, _: &EntityState| true;

    let keeper = world.spawn();
    world.insert(keeper, &Health(50)).unwrap();
    let out = server.build(7, 1, &world, all).unwrap();
    client.on_snapshot(&out.snapshot).unwrap();
    server.acknowledge(7, 1).unwrap();
    assert_eq!(out.journal.len(), 1);

    // An explosion that exists for exactly one tick, whose snapshot is lost.
    let flash = world.spawn();
    world
        .insert(flash, &Position(Vector3::new(1.0, 2.0, 3.0)))
        .unwrap();
    let lost = server.build(7, 2, &world, all).unwrap();
    world.despawn(flash);
    let after = server.build(7, 3, &world, all).unwrap();

    client.on_snapshot(&after.snapshot).unwrap();
    let (_, latest) = client.latest().unwrap();
    assert!(!latest.contains(flash));
    assert_eq!(latest.len(), 1);

    let events: Vec<LifecycleEvent> = lost
        .journal
        .iter()
        .chain(&after.journal)
        .map(|m| client.on_journal(m).unwrap())
        .collect();
    assert_eq!(events.len(), 2);
    match &events[0] {
        LifecycleEvent::Spawned { id, tick, state } => {
            assert_eq!((*id, *tick), (flash, 2));
            let p = state.get::<Position>(&registry).unwrap();
            assert!((p.0 - Vector3::new(1.0, 2.0, 3.0)).length() < 0.03);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        events[1],
        LifecycleEvent::Despawned {
            id: flash,
            tick: 3,
            destroyed: true
        }
    );
}

#[test]
fn leaving_relevance_is_a_despawn_that_says_the_entity_lives() {
    let registry = registry();
    let mut world = World::new(registry.clone());
    let config = ReplicationConfig::default();
    let mut server = ReplicationServer::<u8>::new(registry.clone(), config);
    let mut client = ReplicationClient::new(registry.clone(), config);
    server.add_client(0);
    let id = world.spawn();
    let mut visible = true;
    let mut log = Vec::new();
    for tick in 1..=6 {
        if tick == 3 || tick == 5 {
            visible = !visible;
        }
        world.insert(id, &Health(tick as u8)).unwrap();
        let out = server.build(0, tick, &world, &mut |_, _| visible).unwrap();
        client.on_snapshot(&out.snapshot).unwrap().unwrap();
        server.acknowledge(0, tick).unwrap();
        assert_eq!(client.latest().unwrap().1.contains(id), visible);
        if visible {
            assert_eq!(
                client.latest().unwrap().1.get::<Health>(id),
                Some(Health(tick as u8))
            );
        }
        for message in &out.journal {
            log.push(client.on_journal(message).unwrap());
        }
    }
    assert_eq!(log.len(), 3);
    assert!(matches!(log[0], LifecycleEvent::Spawned { tick: 1, .. }));
    assert_eq!(
        log[1],
        LifecycleEvent::Despawned {
            id,
            tick: 3,
            destroyed: false
        }
    );
    match &log[2] {
        LifecycleEvent::Spawned { tick: 5, state, .. } => {
            assert_eq!(state.get::<Health>(&registry), Some(Health(5)));
        }
        other => panic!("{other:?}"),
    }
}

/// Runs a mostly-static world for some ticks and returns the bytes of
/// every snapshot after the first, with deltas on or off.
fn bandwidth(delta: bool, entities: usize, movers: usize, ticks: u32) -> (usize, Vec<Snapshot>) {
    let registry = registry();
    let mut rng = Rng::new(5);
    let mut world = World::new(registry.clone());
    let ids: Vec<EntityId> = (0..entities)
        .map(|_| {
            let id = world.spawn();
            world.insert(id, &random_position(&mut rng)).unwrap();
            world.insert(id, &Health(100)).unwrap();
            id
        })
        .collect();
    let config = ReplicationConfig {
        delta,
        ..ReplicationConfig::default()
    };
    let mut server = ReplicationServer::<u8>::new(registry.clone(), config);
    let mut client = ReplicationClient::new(registry, config);
    server.add_client(0);
    let mut bytes = 0;
    let mut seen = Vec::new();
    for tick in 1..=ticks {
        for &id in ids.iter().take(movers) {
            world.insert(id, &random_position(&mut rng)).unwrap();
        }
        let out = server.build(0, tick, &world, &mut |_, _| true).unwrap();
        assert_eq!(out.baseline.is_some(), delta && tick > 1);
        if tick > 1 {
            bytes += out.snapshot.len();
        }
        client.on_snapshot(&out.snapshot).unwrap().unwrap();
        server.acknowledge(0, tick).unwrap();
        seen.push(client.latest().unwrap().1.clone());
    }
    (bytes, seen)
}

#[test]
fn deltas_cost_a_fraction_of_full_snapshots_in_a_mostly_static_world() {
    // A thousand entities, ten of which move every tick.
    let (delta_bytes, delta_seen) = bandwidth(true, 1000, 10, 100);
    let (full_bytes, full_seen) = bandwidth(false, 1000, 10, 100);
    // Both ways the client ends up with the same worlds.
    assert!(delta_seen == full_seen);
    // A full snapshot is every entity: a gap byte, two bits of kind, four
    // presence bits, 48 bits of position and 7 of health — 69 bits, 8.6 KB
    // for the thousand. A delta is the ten that moved at about 9 bytes
    // each. The ratio should be near 1000 / 10; a factor of fifty leaves
    // room for the headers.
    let per_full = full_bytes / 99;
    let per_delta = delta_bytes / 99;
    println!("full {per_full} bytes per snapshot, delta {per_delta}");
    assert!(
        (8_500..8_800).contains(&per_full),
        "full snapshot is {per_full} bytes"
    );
    assert!(per_delta < 110, "delta snapshot is {per_delta} bytes");
    assert!(delta_bytes * 50 < full_bytes);

    // And a world in which nothing moves costs a header and a zero.
    let (still_bytes, _) = bandwidth(true, 1000, 0, 100);
    assert!(
        still_bytes / 99 <= 5,
        "{} bytes for nothing",
        still_bytes / 99
    );
}

#[test]
fn a_changed_byte_costs_a_byte() {
    let registry = registry();
    let mut world = World::new(registry.clone());
    let id = world.spawn();
    world
        .insert(id, &Position(Vector3::new(10.0, 20.0, 30.0)))
        .unwrap();
    let before = world.snapshot();
    let size_after = |world: &World| {
        let message = encode_snapshot(2, 0, Some((1, &before)), &world.snapshot());
        let (_, decoded) = decode_snapshot(&message, &registry, Some(&before), 100).unwrap();
        assert!(decoded == world.snapshot());
        message.len()
    };
    let unchanged = size_after(&world);
    // One grid step along x changes the low byte of one coordinate.
    world
        .insert(
            id,
            &Position(Vector3::new(10.0 + 1024.0 / 65535.0, 20.0, 30.0)),
        )
        .unwrap();
    let nudged = size_after(&world);
    world
        .insert(id, &Position(Vector3::new(-300.0, 250.0, -77.0)))
        .unwrap();
    let moved = size_after(&world);
    // Header and count are 33 bits. The nudge adds a record of 8 + 2 + 4
    // + 2 bits and then a 6-bit mask and one byte: 30 bits, 63 in all. The
    // full move sends all 48 bits of the position instead of the mask and
    // byte: 64 bits, 97 in all.
    assert_eq!(unchanged, 5);
    assert_eq!(nudged, 8);
    assert_eq!(moved, 13);
}

#[test]
fn full_snapshots_round_trip_and_inconsistent_deltas_are_refused() {
    let registry = registry();
    let mut rng = Rng::new(9);
    let mut world = World::new(registry.clone());
    let mut model = BTreeMap::new();
    for _ in 0..300 {
        mutate(&mut rng, &mut world, &mut model);
    }
    let first = world.snapshot();
    let message = encode_snapshot(10, 3, None, &first);
    let (header, decoded) = decode_snapshot(&message, &registry, None, 1000).unwrap();
    assert_eq!(
        header,
        SnapshotHeader {
            tick: 10,
            input_ack: 3,
            baseline: None
        }
    );
    assert!(decoded == first);
    assert_eq!(SnapshotHeader::peek(&message), Ok(header));

    // More entities than the receiver allows.
    assert_eq!(
        decode_snapshot(&message, &registry, None, first.len() - 1).unwrap_err(),
        ReplError::TooManyEntities {
            max: first.len() - 1
        }
    );

    for _ in 0..300 {
        mutate(&mut rng, &mut world, &mut model);
    }
    let second = world.snapshot();
    let delta = encode_snapshot(20, 0, Some((10, &first)), &second);
    assert!(delta.len() < encode_snapshot(20, 0, None, &second).len());
    let (header, decoded) = decode_snapshot(&delta, &registry, Some(&first), 1000).unwrap();
    assert_eq!(header.baseline, Some(10));
    assert!(decoded == second);

    // No baseline at all.
    assert_eq!(
        decode_snapshot(&delta, &registry, None, 1000).unwrap_err(),
        ReplError::MissingBaseline {
            tick: 20,
            baseline: 10
        }
    );
    // The wrong baseline: the delta removes and updates entities that an
    // empty world does not have.
    let empty = Snapshot::empty(registry.clone());
    assert!(matches!(
        decode_snapshot(&delta, &registry, Some(&empty), 1000),
        Err(ReplError::InvalidDelta(_))
    ));
    // Applying a full snapshot's creates on top of themselves.
    let recreate = encode_snapshot(
        30,
        0,
        Some((20, &Snapshot::empty(registry.clone()))),
        &second,
    );
    assert_eq!(
        decode_snapshot(&recreate, &registry, Some(&second), 1000).unwrap_err(),
        ReplError::InvalidDelta("created entity already exists")
    );
    // A baseline that is not in the past is not used.
    let not_older = encode_snapshot(20, 0, Some((20, &first)), &second);
    assert_eq!(SnapshotHeader::peek(&not_older).unwrap().baseline, None);

    // Hand-made nonsense: a baseline gap larger than the tick, ids that go
    // backwards, a record kind that does not exist.
    let craft = |build: &dyn Fn(&mut BitWriter)| {
        let mut w = BitWriter::new();
        build(&mut w);
        decode_snapshot(&w.finish(), &registry, Some(&first), 1000).unwrap_err()
    };
    let header = |w: &mut BitWriter, records: u64| {
        w.write_varint(20);
        w.write_varint(0);
        w.write_bool(true);
        w.write_varint(10);
        w.write_varint(records);
    };
    assert_eq!(
        craft(&|w| {
            w.write_varint(5);
            w.write_varint(0);
            w.write_bool(true);
            w.write_varint(6);
        }),
        ReplError::InvalidDelta("baseline is not an earlier tick")
    );
    let present = first.ids().next().unwrap().0 as u64;
    assert_eq!(
        craft(&|w| {
            header(w, 2);
            w.write_varint(present);
            w.write_bits(2, 2);
            w.write_varint(0);
            w.write_bits(2, 2);
        }),
        ReplError::InvalidDelta("ids do not ascend")
    );
    assert_eq!(
        craft(&|w| {
            header(w, 1);
            w.write_varint(present);
            w.write_bits(3, 2);
        }),
        ReplError::InvalidDelta("unknown record kind")
    );
    assert_eq!(
        craft(&|w| {
            header(w, 1);
            w.write_varint(4_000_000);
            w.write_bits(0, 2);
        }),
        ReplError::InvalidDelta("updated entity does not exist")
    );
    // A count the message is far too short to hold.
    assert!(matches!(craft(&|w| header(w, 1 << 40)), ReplError::Bit(_)));
}

#[test]
fn the_client_refuses_what_it_cannot_apply_and_does_not_acknowledge_it() {
    let registry = registry();
    let mut world = World::new(registry.clone());
    let config = ReplicationConfig::default();
    let mut server = ReplicationServer::<u8>::new(registry.clone(), config);
    let mut client = ReplicationClient::new(registry.clone(), config);
    assert_eq!(client.ack_tick(), None);
    assert!(client.latest().is_none());
    assert_eq!(
        server.build(0, 1, &world, &mut |_, _| true),
        Err(ReplError::UnknownClient)
    );
    assert_eq!(server.acknowledge(0, 1), Err(ReplError::UnknownClient));
    assert_eq!(server.set_input_ack(0, 1), Err(ReplError::UnknownClient));
    server.add_client(0);

    let id = world.spawn();
    world.insert(id, &Health(1)).unwrap();
    let first = server.build(0, 5, &world, &mut |_, _| true).unwrap();
    assert_eq!(
        server.build(0, 5, &world, &mut |_, _| true),
        Err(ReplError::StaleTick { tick: 5, last: 5 })
    );
    client.on_snapshot(&first.snapshot).unwrap().unwrap();
    // A tick the server never sent cannot become a baseline.
    server.acknowledge(0, 4).unwrap();
    server.acknowledge(0, 99).unwrap();
    assert_eq!(server.acknowledged(0), None);
    server.acknowledge(0, 5).unwrap();
    assert_eq!(server.acknowledged(0), Some(5));

    server.set_input_ack(0, 42).unwrap();
    world.insert(id, &Health(2)).unwrap();
    let second = server.build(0, 6, &world, &mut |_, _| true).unwrap();
    assert_eq!(second.baseline, Some(5));

    // A second client that never saw tick 5 is handed the delta by mistake.
    let mut stranger = ReplicationClient::new(registry.clone(), config);
    assert_eq!(
        stranger.on_snapshot(&second.snapshot),
        Err(ReplError::MissingBaseline {
            tick: 6,
            baseline: 5
        })
    );
    assert_eq!(stranger.ack_tick(), None);

    let header = client.on_snapshot(&second.snapshot).unwrap().unwrap();
    assert_eq!(header.input_ack, 42);
    assert_eq!(
        client.latest().unwrap().1.get::<Health>(id),
        Some(Health(2))
    );
    // Repeats and stragglers are skipped, not errors.
    assert_eq!(client.on_snapshot(&second.snapshot), Ok(None));
    assert_eq!(client.on_snapshot(&first.snapshot), Ok(None));
    assert_eq!(client.ack_tick(), Some(6));
    assert!(client.snapshot(5).is_some() && client.snapshot(7).is_none());
    // Truncation anywhere is an error and leaves the client as it was.
    for cut in 0..second.snapshot.len() {
        let mut fresh = ReplicationClient::new(registry.clone(), config);
        fresh.on_snapshot(&first.snapshot).unwrap();
        // Cutting inside the final padding can still leave a whole message.
        if fresh.on_snapshot(&second.snapshot[..cut]).is_err() {
            assert_eq!(fresh.ack_tick(), Some(5));
        }
    }
    assert!(client.on_snapshot(&[]).is_err());

    assert!(server.remove_client(0));
    assert!(!server.remove_client(0));
}

#[test]
fn the_registry_keeps_types_distinct_and_hashes_their_order() {
    let mut a = Registry::new();
    assert!(a.is_empty());
    assert_eq!(a.register::<Position>(), Ok(0));
    assert_eq!(a.register::<Health>(), Ok(1));
    assert_eq!(
        a.register::<Position>(),
        Err(ReplError::DuplicateComponent("position"))
    );
    assert_eq!(a.index_of::<Health>(), Ok(1));
    assert_eq!(
        a.index_of::<Label>(),
        Err(ReplError::UnregisteredComponent("label"))
    );

    /// A different type under a name already taken.
    struct Impostor;
    impl Encode for Impostor {
        fn encode(&self, _: &mut BitWriter) {}
        fn decode(_: &mut threers_net::BitReader<'_>) -> Result<Self, threers_net::BitError> {
            Ok(Self)
        }
    }
    impl Component for Impostor {
        const NAME: &'static str = "health";
    }
    assert_eq!(
        a.register::<Impostor>(),
        Err(ReplError::DuplicateComponent("health"))
    );

    let mut b = Registry::new();
    b.register::<Health>().unwrap();
    b.register::<Position>().unwrap();
    assert_ne!(a.schema_hash(), b.schema_hash());
    let mut c = Registry::new();
    c.register::<Position>().unwrap();
    assert_ne!(a.schema_hash(), c.schema_hash());
    c.register::<Health>().unwrap();
    assert_eq!(a.schema_hash(), c.schema_hash());
    // FNV-1a of "position\0health\0", worked by hand from its definition.
    let mut expected = 0x811C_9DC5u32;
    for byte in b"position\0health\0" {
        expected = (expected ^ *byte as u32).wrapping_mul(16_777_619);
    }
    assert_eq!(a.schema_hash(), expected);

    // A world refuses components its registry does not know.
    let mut world = World::new(Arc::new(a));
    let id = world.spawn();
    assert_eq!(
        world.insert(id, &Label(vec![1])),
        Err(ReplError::UnregisteredComponent("label"))
    );
    assert_eq!(
        world.insert(EntityId(99), &Health(1)),
        Err(ReplError::UnknownEntity(99))
    );
    assert_eq!(
        world.remove::<Health>(EntityId(99)),
        Err(ReplError::UnknownEntity(99))
    );
    assert_eq!(world.get::<Health>(id), None);
    assert!(!world.despawn(EntityId(99)));
    assert_eq!((world.len(), world.ids().next()), (1, Some(id)));
    assert_eq!(MAX_COMPONENTS, 32);
}
