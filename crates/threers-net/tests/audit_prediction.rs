//! Prediction when the server does not get every input: a client that
//! repeats only its last few, a server that gives up on the gaps, and a
//! simulation in which one wrong or missing step changes every bit after.
//! Also the interpolation buffer against a signal with a closed form, and
//! the simulated network at the ends of its parameters.

use threers_math::Rng;
use threers_net::{
    Addr, BitError, BitReader, BitWriter, ClientFrame, Encode, InputQueue, InterpolationBuffer,
    InterpolationConfig, LinkConditions, PredictionError, Predictor, SimNetwork, Simulation,
    Transport,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Key(u8);
impl Encode for Key {
    fn encode(&self, w: &mut BitWriter) {
        w.write_u8(self.0);
    }
    fn decode(r: &mut BitReader<'_>) -> Result<Self, BitError> {
        Ok(Self(r.read_u8()?))
    }
}

/// A state that is a running hash of every input applied, in order, with a
/// counter the server can disturb. Skip an input, repeat one or swap two,
/// and the hash is another number entirely.
struct Mixer;
impl Simulation for Mixer {
    type State = (u64, i64);
    type Input = Key;
    fn step(&self, state: &mut (u64, i64), input: &Key) {
        state.1 += input.0 as i64 - 100;
        state.0 = (state.0 ^ input.0 as u64 ^ state.1 as u64)
            .wrapping_mul(0x9E37_79B9_7F4A_7C15)
            .rotate_left(17);
    }
}

/// A link of the test's own: (arrival tick, message), lossy and slow.
struct Link {
    rng: Rng,
    flights: Vec<(u32, u64, Vec<u8>)>,
    order: u64,
}
impl Link {
    fn send(&mut self, tick: u32, loss: f32, message: Vec<u8>) {
        if self.rng.chance(loss) {
            return;
        }
        let copies = if self.rng.chance(0.1) { 2 } else { 1 };
        for _ in 0..copies {
            self.flights.push((
                tick + 2 + self.rng.below(5) as u32,
                self.order,
                message.clone(),
            ));
            self.order += 1;
        }
    }
    fn due(&mut self, tick: u32) -> Vec<Vec<u8>> {
        let mut due: Vec<_> = self
            .flights
            .iter()
            .filter(|f| f.0 <= tick)
            .cloned()
            .collect();
        self.flights.retain(|f| f.0 > tick);
        // Out of order on purpose: newest first.
        due.sort_by_key(|f| std::cmp::Reverse(f.1));
        due.into_iter().map(|f| f.2).collect()
    }
}

#[test]
fn the_client_ends_on_the_servers_state_even_when_inputs_are_skipped() {
    let mut rng = Rng::new(0x5EC);
    let mut up = Link {
        rng: Rng::new(1),
        flights: Vec::new(),
        order: 0,
    };
    let mut down = Link {
        rng: Rng::new(2),
        flights: Vec::new(),
        order: 0,
    };
    let mut authority = (0u64, 0i64);
    let mut queue: InputQueue<Key> = InputQueue::new(128);
    let mut predictor = Predictor::new(Mixer, (0u64, 0i64), 48);
    // Every input made; input n is log[n - 1].
    let mut log: Vec<Key> = Vec::new();
    let (mut stalled, mut skipped, mut skips, mut refused) = (0u32, 0u32, 0u32, 0u32);
    let (mut reconciled, mut rollbacks, mut clean, mut shoves) = (0u32, 0u32, 0u32, 0u32);

    for tick in 1..=4000u32 {
        // --- server ---
        for message in up.due(tick) {
            queue.receive(ClientFrame::<Key>::decode(&message).unwrap());
        }
        match queue.pop() {
            Some((_, input)) => {
                Mixer.step(&mut authority, &input);
                stalled = 0;
            }
            None if !queue.is_empty() => {
                // The next input is missing and later ones are here. The
                // client repeats each input three times; after that it is
                // not coming.
                stalled += 1;
                if stalled > 6 {
                    skipped += queue.skip_gap();
                    skips += 1;
                    stalled = 0;
                }
            }
            None => {}
        }
        if tick % 331 == 0 {
            // Something the client could not have known.
            authority.1 += 1_000_000;
            shoves += 1;
        }
        let mut w = BitWriter::new();
        w.write_varint(queue.processed() as u64);
        w.write_u64(authority.0);
        w.write_signed_varint(authority.1);
        down.send(tick, 0.25, w.finish());

        // --- client ---
        for message in down.due(tick) {
            let mut r = BitReader::new(&message);
            let ack = r.read_varint_u32().unwrap();
            let state = (r.read_u64().unwrap(), r.read_signed_varint().unwrap());
            let before = *predictor.state();
            let Some(result) = predictor.reconcile(state, ack) else {
                // Older than one already taken: nothing may change.
                assert_eq!(*predictor.state(), before);
                continue;
            };
            reconciled += 1;
            // Ground truth: the server's state, and every input the client
            // has made since the one it acknowledges, folded by the test.
            let mut want = state;
            for input in &log[ack as usize..] {
                Mixer.step(&mut want, input);
            }
            assert_eq!(*predictor.state(), want, "tick {tick}, ack {ack}");
            assert_eq!(*predictor.confirmed(), state);
            assert_eq!(predictor.pending().count(), log.len() - ack as usize);
            if result.mispredicted {
                rollbacks += 1;
                assert_eq!(result.replayed, log.len() - ack as usize);
            } else {
                clean += 1;
                // Nothing was wrong, so nothing moved.
                assert_eq!(*predictor.state(), before);
            }
        }
        // The player plays for 3000 ticks; the link is at its worst in the
        // middle, and dead for a while.
        if tick <= 3000 {
            match predictor.predict(Key(rng.next_u32() as u8)) {
                Ok(sequence) => {
                    log.push(*predictor.pending().last().unwrap().1);
                    assert_eq!(sequence as usize, log.len());
                }
                // Too far ahead of the server: the player waits a tick.
                Err(PredictionError::BufferFull { capacity: 48 }) => refused += 1,
                Err(other) => panic!("{other}"),
            }
        }
        // Only the newest three inputs go in a frame, so one lost three
        // times running never reaches the server at all.
        let pending: Vec<(u32, Key)> = predictor.pending().map(|(n, k)| (n, *k)).collect();
        let recent = &pending[pending.len().saturating_sub(3)..];
        let frame = ClientFrame {
            ack_tick: None,
            first_sequence: recent.first().map_or(0, |(n, _)| *n),
            inputs: recent.iter().map(|(_, k)| *k).collect(),
        };
        let loss = if (1500..1560).contains(&tick) {
            1.0
        } else if (1000..2000).contains(&tick) {
            0.5
        } else {
            0.2
        };
        up.send(tick, loss, frame.encode());
    }

    // The run did what it was set up to do.
    assert!(log.len() > 2500, "{} inputs", log.len());
    assert!(
        skips > 20 && skipped > 20,
        "{skips} skips of {skipped} inputs"
    );
    assert!(refused > 0, "the prediction buffer never filled");
    assert_eq!(shoves, 12);
    assert!(
        reconciled > 1500 && clean > 500,
        "{reconciled} reconciliations, {clean} clean"
    );
    // Every skip and every shove made the server's state one the client
    // had not predicted. One snapshot can carry several, so not one each.
    assert!(
        rollbacks >= 20 && rollbacks <= skips + shoves + skipped,
        "{rollbacks} rollbacks"
    );
    assert_eq!(predictor.mispredictions(), rollbacks as u64);
    // At the end the server has passed every input it will ever apply, the
    // client has heard so, and the two states are the same number.
    assert_eq!(queue.processed() as usize, log.len());
    assert!(queue.is_empty());
    assert_eq!(predictor.acked() as usize, log.len());
    assert_eq!(predictor.pending().count(), 0);
    assert_eq!(*predictor.state(), authority);
    // Which is not what the client's inputs alone give: the server's skips
    // and shoves are in it.
    let mut alone = (0u64, 0i64);
    for input in &log {
        Mixer.step(&mut alone, input);
    }
    assert_ne!(alone, authority);
}

#[test]
fn interpolation_reads_a_straight_line_exactly_and_never_runs_backwards() {
    // The value at server time t is 3t + 1. Whatever two snapshots the
    // buffer blends and however it weights them, on a straight line the
    // right answer is the line at the playhead.
    let line = |t: f64| 3.0 * t + 1.0;
    let mut buffer: InterpolationBuffer<f64> =
        InterpolationBuffer::new(InterpolationConfig::default());
    let mut rng = Rng::new(11);
    // Snapshots every 50 ms, a fifth lost, arriving 80 to 140 ms later.
    let mut arrivals: Vec<(f64, f64)> = Vec::new();
    for i in 0..600 {
        if !rng.chance(0.2) {
            let t = i as f64 * 0.05;
            arrivals.push((t + 0.08 + rng.range(0.0, 0.06) as f64, t));
        }
    }
    arrivals.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut next = 0;
    let mut last_playhead = f64::NEG_INFINITY;
    let (mut blended, mut starved, mut held) = (0u32, 0u32, 0u32);
    let mut newest_pushed = f64::NEG_INFINITY;
    for frame in 0..3600 {
        let now = frame as f64 / 120.0;
        while next < arrivals.len() && arrivals[next].0 <= now {
            let (_, t) = arrivals[next];
            buffer.push(now, t, line(t));
            newest_pushed = newest_pushed.max(t);
            next += 1;
        }
        let Some(bracket) = buffer.bracket(now) else {
            assert_eq!(next, 0, "nothing to show although snapshots have arrived");
            continue;
        };
        assert!(
            bracket.time >= last_playhead,
            "the playhead went back at {now}"
        );
        last_playhead = bracket.time;
        // The playhead shows the past, never a time not yet heard about.
        assert!((0.0..=1.0).contains(&bracket.t));
        let value = bracket.from + (bracket.to - bracket.from) * bracket.t as f64;
        if bracket.starved {
            starved += 1;
            assert!(bracket.time > newest_pushed);
            assert_eq!(value, line(newest_pushed));
        } else if bracket.from == bracket.to {
            // Waiting at the oldest snapshot held.
            held += 1;
        } else {
            blended += 1;
            // The weight is an f32: seven digits of a value up to 91.
            assert!(
                (value - line(bracket.time)).abs() < 2e-5,
                "at {now}: {value} for time {}",
                bracket.time
            );
            assert!(bracket.time <= newest_pushed);
        }
        if frame > 600 && now < 29.0 {
            // Settled: behind real time by the link's delay at least, and
            // not by much more than the delay it chose.
            let behind = now - bracket.time;
            assert!(behind >= 0.08, "only {behind} behind at {now}");
            assert!(
                behind <= 0.14 + buffer.delay() + 0.05,
                "{behind} behind at {now}"
            );
        }
    }
    // Nearly always between two snapshots, with a fifth of them missing.
    assert!(
        blended > 3000,
        "{blended} blended, {starved} starved, {held} held"
    );
    assert!(starved < 200, "{starved} starved");

    // A time that is not a number moves nothing and poisons nothing.
    let before = buffer.playhead();
    assert_eq!(buffer.advance(f64::NAN), before);
    assert_eq!(buffer.advance(f64::INFINITY), before);
    assert!(!buffer.push(f64::NAN, 1.0, 0.0));
    assert!(buffer.sample(31.0).is_some_and(f64::is_finite));
    let mut fresh: InterpolationBuffer<f64> =
        InterpolationBuffer::new(InterpolationConfig::default());
    assert!(fresh.push(0.0, 0.0, 5.0));
    assert_eq!(fresh.advance(f64::NAN), None);
    assert_eq!(fresh.sample(0.5), Some(5.0));
}

#[test]
fn the_simulated_network_takes_the_ends_of_its_parameters() {
    // "Never" as a latency, and every other number at its largest: the
    // datagram is in flight for good, and nothing overflows.
    let forever = LinkConditions {
        latency: u64::MAX,
        jitter: u64::MAX,
        loss: 0.0,
        duplicate: 1.0,
        reorder: 1.0,
        reorder_delay: u64::MAX,
    };
    let net = SimNetwork::new(1, forever);
    let (mut a, mut b) = (net.endpoint(Addr(1)), net.endpoint(Addr(2)));
    net.set_time(u64::MAX - 5);
    a.send(Addr(2), b"x").unwrap();
    assert_eq!(b.recv(), None);
    assert_eq!(net.in_flight(), 2);
    // Probabilities outside [0, 1] and not numbers are "always" or "never".
    for (loss, arrives) in [
        (-1.0, true),
        (2.0, false),
        (f32::NAN, true),
        (f32::INFINITY, false),
    ] {
        let net = SimNetwork::new(
            2,
            LinkConditions {
                loss,
                ..LinkConditions::PERFECT
            },
        );
        let (mut a, mut b) = (net.endpoint(Addr(1)), net.endpoint(Addr(2)));
        for _ in 0..50 {
            a.send(Addr(2), b"y").unwrap();
            assert_eq!(b.recv().is_some(), arrives, "loss {loss}");
        }
    }
}
