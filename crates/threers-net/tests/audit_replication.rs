//! Delta snapshots over a link that loses, repeats, delays and reorders
//! them, checked against bits the test encodes for itself from its own
//! model of the world; and what the compression saves, against a size
//! worked out by hand.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use threers_math::Rng;
use threers_net::{
    BitError, BitReader, BitWriter, Component, Encode, EntityId, EntityState, LifecycleEvent,
    Registry, ReplicationClient, ReplicationConfig, ReplicationServer, Snapshot, World,
};

/// Twelve bits a coordinate: 36 bits, so nothing lines up with a byte.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Pos([f32; 3]);
impl Encode for Pos {
    fn encode(&self, w: &mut BitWriter) {
        for v in self.0 {
            w.write_quantized(v, -64.0, 64.0, 12);
        }
    }
    fn decode(r: &mut BitReader<'_>) -> Result<Self, BitError> {
        Ok(Self([
            r.read_quantized(-64.0, 64.0, 12)?,
            r.read_quantized(-64.0, 64.0, 12)?,
            r.read_quantized(-64.0, 64.0, 12)?,
        ]))
    }
}
impl Component for Pos {
    const NAME: &'static str = "pos";
}

/// Variable length.
#[derive(Debug, Clone, PartialEq)]
struct Name(Vec<u8>);
impl Encode for Name {
    fn encode(&self, w: &mut BitWriter) {
        w.write_varint(self.0.len() as u64);
        w.write_bytes(&self.0);
    }
    fn decode(r: &mut BitReader<'_>) -> Result<Self, BitError> {
        let len = r.read_len(40)?;
        Ok(Self(r.read_bytes(len)?))
    }
}
impl Component for Name {
    const NAME: &'static str = "name";
}

/// No bits at all.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Tag;
impl Encode for Tag {
    fn encode(&self, _: &mut BitWriter) {}
    fn decode(_: &mut BitReader<'_>) -> Result<Self, BitError> {
        Ok(Self)
    }
}
impl Component for Tag {
    const NAME: &'static str = "tag";
}

/// A varint: its length changes as it grows.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Score(u64);
impl Encode for Score {
    fn encode(&self, w: &mut BitWriter) {
        w.write_varint(self.0);
    }
    fn decode(r: &mut BitReader<'_>) -> Result<Self, BitError> {
        Ok(Self(r.read_varint()?))
    }
}
impl Component for Score {
    const NAME: &'static str = "score";
}

fn registry() -> Arc<Registry> {
    let mut registry = Registry::new();
    assert_eq!(registry.register::<Pos>(), Ok(0));
    assert_eq!(registry.register::<Name>(), Ok(1));
    assert_eq!(registry.register::<Tag>(), Ok(2));
    assert_eq!(registry.register::<Score>(), Ok(3));
    Arc::new(registry)
}

/// An entity as the test knows it. Nothing here is read back from the
/// world under test.
#[derive(Debug, Clone, Default, PartialEq)]
struct Entity {
    pos: Option<Pos>,
    name: Option<Name>,
    tag: bool,
    score: Option<Score>,
}

/// The bits of one component and how many, encoded by the test.
type Bits = Option<(Vec<u8>, u32)>;

fn bits_of<C: Encode>(value: Option<&C>) -> Bits {
    value.map(|v| {
        let mut w = BitWriter::new();
        v.encode(&mut w);
        let bits = w.bit_len() as u32;
        (w.finish(), bits)
    })
}

impl Entity {
    fn bits(&self) -> [Bits; 4] {
        [
            bits_of(self.pos.as_ref()),
            bits_of(self.name.as_ref()),
            bits_of(self.tag.then_some(&Tag)),
            bits_of(self.score.as_ref()),
        ]
    }
}

/// What a client should be shown: every relevant entity's bits.
type Expected = BTreeMap<u32, [Bits; 4]>;

/// The relevance rule, on the model. It turns on the entity's number, the
/// tick (so entities drift in and out of view on their own) and its
/// score, which decodes exactly, so the wire-side rule agrees to the bit.
fn relevant(client: u8, id: u32, tick: u32, score: Option<u64>) -> bool {
    !(id + client as u32 + tick / 23).is_multiple_of(5) && score.is_none_or(|s| s % 7 != 3)
}

fn expected(client: u8, tick: u32, model: &BTreeMap<u32, Entity>) -> Expected {
    model
        .iter()
        .filter(|(id, e)| relevant(client, **id, tick, e.score.map(|s| s.0)))
        .map(|(id, e)| (*id, e.bits()))
        .collect()
}

fn state_bits(state: &EntityState) -> [Bits; 4] {
    [0, 1, 2, 3].map(|i| state.blob(i).map(|b| (b.bytes().to_vec(), b.bits())))
}

fn snapshot_bits(snapshot: &Snapshot) -> Expected {
    snapshot
        .ids()
        .map(|id| (id.0, state_bits(snapshot.entity(id).unwrap())))
        .collect()
}

fn mutate(rng: &mut Rng, world: &mut World, model: &mut BTreeMap<u32, Entity>) {
    let ids: Vec<u32> = model.keys().copied().collect();
    if ids.is_empty() || rng.chance(0.08) {
        let id = world.spawn();
        assert!(model.insert(id.0, Entity::default()).is_none());
        return;
    }
    let id = ids[rng.below(ids.len())];
    let entity = model.get_mut(&id).unwrap();
    let eid = EntityId(id);
    match rng.below(12) {
        0 if ids.len() > 30 => {
            assert!(world.despawn(eid));
            model.remove(&id);
        }
        0..=4 => {
            // A nudge on one axis, or a jump anywhere.
            let mut p = entity.pos.unwrap_or(Pos([0.0; 3])).0;
            if rng.chance(0.8) {
                let axis = rng.below(3);
                p[axis] = (p[axis] + rng.range(-0.2, 0.2)).clamp(-64.0, 64.0);
            } else {
                p = [
                    rng.range(-64.0, 64.0),
                    rng.range(-64.0, 64.0),
                    rng.range(-64.0, 64.0),
                ];
            }
            world.insert(eid, &Pos(p)).unwrap();
            entity.pos = Some(Pos(p));
        }
        5 => {
            assert_eq!(world.remove::<Pos>(eid), Ok(entity.pos.take().is_some()));
        }
        6 | 7 => {
            // Sometimes the same length with one byte changed, sometimes
            // another length altogether.
            let mut bytes = entity.name.clone().map_or(Vec::new(), |n| n.0);
            if !bytes.is_empty() && rng.chance(0.6) {
                let at = rng.below(bytes.len());
                bytes[at] = rng.next_u32() as u8;
            } else {
                bytes = (0..rng.below(41)).map(|_| rng.next_u32() as u8).collect();
            }
            world.insert(eid, &Name(bytes.clone())).unwrap();
            entity.name = Some(Name(bytes));
        }
        8 => {
            assert_eq!(world.remove::<Name>(eid), Ok(entity.name.take().is_some()));
        }
        9 => {
            entity.tag = !entity.tag;
            if entity.tag {
                world.insert(eid, &Tag).unwrap();
            } else {
                assert_eq!(world.remove::<Tag>(eid), Ok(true));
            }
        }
        10 => {
            let score = Score(rng.next_u64() >> rng.below(64));
            world.insert(eid, &score).unwrap();
            entity.score = Some(score);
        }
        _ => {
            assert_eq!(
                world.remove::<Score>(eid),
                Ok(entity.score.take().is_some())
            );
        }
    }
}

#[test]
fn deltas_rebuild_the_exact_bits_through_loss_repeats_and_reordering() {
    let registry = registry();
    // A short baseline life, so that the edge of it is crossed often.
    let config = ReplicationConfig {
        max_baseline_age: 12,
        ..ReplicationConfig::default()
    };
    let mut rng = Rng::new(0xDE17A);
    let mut world = World::new(registry.clone());
    let mut model: BTreeMap<u32, Entity> = BTreeMap::new();
    let mut server = ReplicationServer::<u8>::new(registry.clone(), config);
    const CLIENTS: usize = 3;
    let mut replicas: Vec<ReplicationClient> = (0..CLIENTS)
        .map(|_| ReplicationClient::new(registry.clone(), config))
        .collect();
    for client in 0..CLIENTS as u8 {
        server.add_client(client);
    }
    // What each client should have been shown at each tick.
    let mut truth: Vec<BTreeMap<u32, Expected>> = vec![BTreeMap::new(); CLIENTS];
    // In flight: (arrival tick, client, message), and (arrival, client, tick).
    let mut snapshots: Vec<(u32, usize, Vec<u8>)> = Vec::new();
    let mut acks: Vec<(u32, usize, u32)> = Vec::new();
    let mut told: Vec<BTreeSet<u32>> = vec![BTreeSet::new(); CLIENTS];
    let (mut applied, mut skipped, mut deltas, mut fulls) = (0u32, 0u32, 0u32, 0u32);
    let mut first_after_blackout = None;
    let mut whole_while_unacknowledged = 0u32;

    for tick in 1..=1500u32 {
        for _ in 0..rng.below(5) {
            mutate(&mut rng, &mut world, &mut model);
        }
        // Client 2 is cut off both ways for forty ticks, more than three
        // baseline lives.
        let blackout = |client: usize, at: u32| client == 2 && (700..740).contains(&at);

        let mut due = Vec::new();
        acks.retain(|&(at, client, acked)| {
            if at <= tick {
                due.push((client, acked));
            }
            at > tick
        });
        for (client, acked) in due {
            // Client 1 goes on receiving through ticks 300 to 340 but none
            // of its acknowledgements get back. Its own copy of the old
            // baseline ages out as newer snapshots land, so the server
            // must stop using that baseline at the same age, unprompted.
            if client == 1 && (300..340).contains(&tick) {
                continue;
            }
            server.acknowledge(client as u8, acked).unwrap();
        }

        for client in 0..CLIENTS {
            let registry_for_filter = registry.clone();
            let out = server
                .build(client as u8, tick, &world, &mut |id, state| {
                    let score = state.get::<Score>(&registry_for_filter).map(|s| s.0);
                    relevant(client as u8, id.0, tick, score)
                })
                .unwrap();
            let want = expected(client as u8, tick, &model);

            // The journal arrives whole and in order (it rides the reliable
            // channel): replayed, it is exactly the set shown.
            for message in &out.journal {
                match replicas[client].on_journal(message).unwrap() {
                    LifecycleEvent::Spawned {
                        id,
                        tick: at,
                        state,
                    } => {
                        assert_eq!(at, tick);
                        assert!(told[client].insert(id.0), "{id:?} spawned twice");
                        assert_eq!(Some(&state_bits(&state)), want.get(&id.0));
                    }
                    LifecycleEvent::Despawned {
                        id,
                        tick: at,
                        destroyed,
                    } => {
                        assert_eq!(at, tick);
                        assert!(told[client].remove(&id.0), "{id:?} despawned unseen");
                        assert_eq!(destroyed, !model.contains_key(&id.0));
                    }
                }
            }
            assert!(
                told[client].iter().eq(want.keys()),
                "journal of client {client} at {tick}"
            );
            truth[client].insert(tick, want);
            truth[client].retain(|t, _| t + 40 > tick);

            if !blackout(client, tick) && !rng.chance(0.35) {
                let copies = if rng.chance(0.15) { 2 } else { 1 };
                for _ in 0..copies {
                    snapshots.push((tick + rng.below(7) as u32, client, out.snapshot.clone()));
                }
            }
        }

        // Deliveries, in an order of the test's choosing.
        let mut arriving = Vec::new();
        snapshots.retain(|(at, client, message)| {
            if *at <= tick {
                arriving.push((*client, message.clone()));
            }
            *at > tick
        });
        rng.shuffle(&mut arriving);
        for (client, message) in arriving {
            if blackout(client, tick) {
                continue;
            }
            let replica = &mut replicas[client];
            // Whatever the order, an honest snapshot is never an error:
            // its baseline is one this client acknowledged and still holds.
            let Some(header) = replica.on_snapshot(&message).expect("an honest snapshot") else {
                skipped += 1;
                continue;
            };
            applied += 1;
            if header.baseline.is_some() {
                deltas += 1
            } else {
                fulls += 1
            }
            if client == 1 && (320..340).contains(&header.tick) {
                assert_eq!(
                    header.baseline, None,
                    "tick {} leans on a baseline too old",
                    header.tick
                );
                whole_while_unacknowledged += 1;
            }
            if client == 2 && header.tick >= 740 && first_after_blackout.is_none() {
                first_after_blackout = Some(header);
            }
            let (latest_tick, latest) = replica.latest().unwrap();
            assert_eq!(latest_tick, header.tick);
            let want = &truth[client][&header.tick];
            assert!(
                snapshot_bits(latest) == *want,
                "client {client} at tick {} (baseline {:?}) differs from the model",
                header.tick,
                header.baseline
            );
            if !rng.chance(0.35) {
                acks.push((
                    tick + 1 + rng.below(4) as u32,
                    client,
                    replica.ack_tick().unwrap(),
                ));
            }
        }
    }
    // A real run: most snapshots were deltas, plenty arrived stale.
    assert!(applied > 1500, "{applied} applied");
    assert!(skipped > 300, "{skipped} skipped as stale or repeated");
    assert!(deltas > 4 * fulls, "{deltas} deltas, {fulls} whole");
    // Whole snapshots happened beyond the three first ones: baselines aged
    // out, as they must with acknowledgements this lossy and slow.
    assert!(fulls > CLIENTS as u32, "{fulls} whole");
    // After the blackout the old baseline was gone on the server, so the
    // first thing that got through stood alone.
    assert_eq!(
        first_after_blackout.expect("client 2 heard again").baseline,
        None
    );
    assert!(
        whole_while_unacknowledged > 5,
        "{whole_while_unacknowledged}"
    );
    assert!(model.len() >= 30, "{} entities", model.len());
}

#[test]
fn a_delta_costs_what_changed_and_a_whole_snapshot_costs_the_world() {
    let registry = registry();
    let config = ReplicationConfig::default();
    let mut world = World::new(registry.clone());
    let mut rng = Rng::new(5);
    const ENTITIES: usize = 2_000;
    let ids: Vec<EntityId> = (0..ENTITIES)
        .map(|_| {
            let id = world.spawn();
            let p = [
                rng.range(-64.0, 64.0),
                rng.range(-64.0, 64.0),
                rng.range(-64.0, 64.0),
            ];
            world.insert(id, &Pos(p)).unwrap();
            world.insert(id, &Score(rng.below(100) as u64)).unwrap();
            id
        })
        .collect();
    let mut delta_server = ReplicationServer::<u8>::new(registry.clone(), config);
    let mut whole_server = ReplicationServer::<u8>::new(
        registry.clone(),
        ReplicationConfig {
            delta: false,
            ..config
        },
    );
    delta_server.add_client(0);
    whole_server.add_client(0);
    let mut replica = ReplicationClient::new(registry.clone(), config);
    let mut whole_replica = ReplicationClient::new(registry.clone(), config);
    let all = &mut |_: EntityId, _: &EntityState| true;

    let (mut delta_total, mut whole_total) = (0usize, 0usize);
    for tick in 1..=200u32 {
        // One entity in a hundred moves, all three coordinates; on every
        // tenth tick nothing does.
        let moved = if tick % 10 == 0 { 0 } else { ENTITIES / 100 };
        let mut touched = BTreeSet::new();
        while touched.len() < moved {
            touched.insert(rng.below(ENTITIES));
        }
        for &i in &touched {
            // Far enough that every coordinate lands on another grid point.
            let mut p = world.get::<Pos>(ids[i]).unwrap().0;
            for v in &mut p {
                *v = if *v < 0.0 { *v + 1.0 } else { *v - 1.0 };
            }
            world.insert(ids[i], &Pos(p)).unwrap();
        }
        let delta = delta_server.build(0, tick, &world, all).unwrap();
        let whole = whole_server.build(0, tick, &world, all).unwrap();
        assert_eq!(whole.baseline, None);
        replica.on_snapshot(&delta.snapshot).unwrap().unwrap();
        whole_replica.on_snapshot(&whole.snapshot).unwrap().unwrap();
        // Both ways of sending arrive at the same world.
        assert!(replica.latest().unwrap().1 == whole_replica.latest().unwrap().1);
        assert!(*replica.latest().unwrap().1 == world.snapshot());
        delta_server.acknowledge(0, tick).unwrap();

        // A whole snapshot cannot be under the bits of its contents: 36 of
        // position, at least 8 of score and 4 presence bits an entity.
        assert!(
            whole.snapshot.len() >= ENTITIES * (36 + 8 + 4) / 8,
            "{} bytes whole",
            whole.snapshot.len()
        );
        if tick == 1 {
            assert_eq!(delta.baseline, None);
            continue;
        }
        assert_eq!(delta.baseline, Some(tick - 1));
        // A changed entity is at most: two bytes of id gap, two bits of
        // kind, four component flags, one bit "still there", one of mode,
        // and the 36 bits or a 5-bit mask and five bytes: under 9 bytes.
        // The header is three varints and a flag: under 10 bytes.
        let bound = 10 + 9 * moved;
        assert!(
            delta.snapshot.len() <= bound,
            "tick {tick}: {} bytes for {moved} moved",
            delta.snapshot.len()
        );
        // And at least the 36 bits that are new, when all of them moved.
        assert!(delta.snapshot.len() >= moved * 4);
        if moved == 0 {
            assert!(
                delta.snapshot.len() <= 6,
                "{} bytes for nothing",
                delta.snapshot.len()
            );
        }
        delta_total += delta.snapshot.len();
        whole_total += whole.snapshot.len();
    }
    // One percent of the world moving costs about one percent of it: under
    // a thirtieth here, with the per-record overhead.
    assert!(
        delta_total * 30 < whole_total,
        "{delta_total} against {whole_total}"
    );
}
