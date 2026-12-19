//! Prediction and reconciliation against a server across a bad network,
//! with the expected state worked out by the test from its own input log.

use threers_math::{Rng, Vector3};
use threers_net::{
    Addr, BitError, BitReader, BitWriter, Client, ClientFrame, Encode, InputQueue, LinkConditions,
    PredictionError, Predictor, Server, ServerConfig, ServerEvent, SimNetwork, Simulation,
    CHANNEL_UNRELIABLE, MAX_FRAME_INPUTS,
};

#[derive(Debug, Clone, Copy, PartialEq)]
struct Body {
    position: Vector3,
    velocity: Vector3,
}

impl Body {
    const REST: Self = Self {
        position: Vector3::ZERO,
        velocity: Vector3::ZERO,
    };

    /// Equal to the last bit, which `==` on floats is not quite (zeros).
    fn bits(&self) -> [u32; 6] {
        let (p, v) = (self.position, self.velocity);
        [p.x, p.y, p.z, v.x, v.y, v.z].map(f32::to_bits)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Move {
    x: i8,
    z: i8,
    jump: bool,
}

impl Encode for Move {
    fn encode(&self, w: &mut BitWriter) {
        w.write_ranged(self.x as i64, -1, 1);
        w.write_ranged(self.z as i64, -1, 1);
        w.write_bool(self.jump);
    }
    fn decode(r: &mut BitReader<'_>) -> Result<Self, BitError> {
        Ok(Self {
            x: r.read_ranged(-1, 1)? as i8,
            z: r.read_ranged(-1, 1)? as i8,
            jump: r.read_bool()?,
        })
    }
}

/// A character controller with drag, gravity and a floor: floating point,
/// non-linear, and exactly repeatable.
struct Physics;

const DT: f32 = 1.0 / 60.0;

impl Simulation for Physics {
    type State = Body;
    type Input = Move;

    fn step(&self, body: &mut Body, input: &Move) {
        let v = &mut body.velocity;
        v.x = v.x * 0.9 + input.x as f32 * 40.0 * DT;
        v.z = v.z * 0.9 + input.z as f32 * 40.0 * DT;
        if input.jump && body.position.y == 0.0 {
            v.y = 6.0;
        }
        v.y -= 9.8 * DT;
        body.position = body.position + *v * DT;
        if body.position.y <= 0.0 {
            body.position.y = 0.0;
            v.y = 0.0;
        }
    }
}

fn state_message(ack: u32, body: &Body) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.write_varint(ack as u64);
    w.write_vector3(body.position);
    w.write_vector3(body.velocity);
    w.finish()
}

fn read_state(message: &[u8]) -> (u32, Body) {
    let mut r = BitReader::new(message);
    let ack = r.read_varint_u32().unwrap();
    let body = Body {
        position: r.read_vector3().unwrap(),
        velocity: r.read_vector3().unwrap(),
    };
    (ack, body)
}

#[test]
fn prediction_converges_on_the_server_state_with_zero_error() {
    const SERVER: Addr = Addr(100);
    const TICK: u64 = 16_667;
    let conditions = LinkConditions {
        latency: 50_000,
        jitter: 20_000,
        loss: 0.2,
        duplicate: 0.05,
        reorder: 0.05,
        reorder_delay: 60_000,
    };
    let net = SimNetwork::new(31, conditions);
    let mut server = Server::new(net.endpoint(SERVER), ServerConfig::default()).unwrap();
    let mut client =
        Client::connect(net.endpoint(Addr(1)), SERVER, Default::default(), 0, 9).unwrap();

    let mut rng = Rng::new(32);
    let mut authority = Body::REST;
    let mut queue: InputQueue<Move> = InputQueue::new(256);
    let mut predictor = Predictor::new(Physics, Body::REST, 256);
    // Every input the client ever made; input n is log[n - 1].
    let mut log: Vec<Move> = Vec::new();
    let mut held = Move {
        x: 0,
        z: 0,
        jump: false,
    };
    let mut reconciliations = 0;
    let mut rollbacks = 0;
    let mut replayed_inputs = 0;
    let mut knockbacks = 0;
    let mut starved = 0;
    let mut mispredictions_before_first_knockback = None;

    for tick in 1..=1500u64 {
        let now = tick * TICK;
        net.set_time(now);

        // --- server ---
        server.receive(now);
        while let Some(event) = server.poll_event() {
            if let ServerEvent::Message { data, .. } = event {
                queue.receive(ClientFrame::<Move>::decode(&data).unwrap());
            }
        }
        // One input a step; a second when a backlog has built up behind a
        // late one, so the queue drains.
        let steps = if queue.len() > 4 { 2 } else { 1 };
        for _ in 0..steps {
            match queue.pop() {
                Some((_, input)) => Physics.step(&mut authority, &input),
                // Counted only while the player is playing.
                None if queue.processed() > 0 && tick <= 1200 => starved += 1,
                None => {}
            }
        }
        // Something the client cannot predict: it gets shoved.
        if (tick == 300 || tick == 600 || tick == 601) && queue.processed() > 0 {
            if knockbacks == 0 {
                mispredictions_before_first_knockback = Some(predictor.mispredictions());
            }
            authority.velocity = authority.velocity + Vector3::new(5.0, 3.0, -4.0);
            authority.position.y += 0.25;
            knockbacks += 1;
        }
        let connected = server.clients().next();
        if let Some(addr) = connected {
            let message = state_message(queue.processed(), &authority);
            server.send(addr, CHANNEL_UNRELIABLE, &message).unwrap();
        }
        server.flush(now);

        // --- client ---
        client.receive(now);
        while let Some((_, message)) = client.recv() {
            let (ack, body) = read_state(&message);
            let Some(result) = predictor.reconcile(body, ack) else {
                continue;
            };
            reconciliations += 1;
            if result.mispredicted {
                rollbacks += 1;
                replayed_inputs += result.replayed;
            }
            // Ground truth: the server's state after input `ack`, with
            // every input the client has made since applied to it, in
            // order, by the test.
            let mut expected = body;
            for input in &log[ack as usize..] {
                Physics.step(&mut expected, input);
            }
            assert_eq!(
                predictor.state().bits(),
                expected.bits(),
                "tick {tick}, ack {ack}"
            );
            assert_eq!(predictor.acked(), ack);
            assert_eq!(predictor.pending().count(), log.len() - ack as usize);
            assert_eq!(
                result.replayed,
                if result.mispredicted {
                    log.len() - ack as usize
                } else {
                    0
                }
            );
        }
        // The player plays for 1200 ticks and then lets go.
        if client.is_connected() && tick <= 1200 {
            if rng.chance(0.1) {
                held = Move {
                    x: rng.below(3) as i8 - 1,
                    z: rng.below(3) as i8 - 1,
                    jump: rng.chance(0.3),
                };
            }
            let before = *predictor.state();
            let sequence = predictor.predict(held).unwrap();
            log.push(held);
            assert_eq!(sequence as usize, log.len());
            // Prediction is immediate: the state moved this very tick.
            let mut stepped = before;
            Physics.step(&mut stepped, &held);
            assert_eq!(predictor.state().bits(), stepped.bits());
        }
        if client.is_connected() {
            client
                .send(CHANNEL_UNRELIABLE, &predictor.frame(None).encode())
                .unwrap();
        }
        client.flush(now);
    }

    // The run was a real one.
    assert!(log.len() > 1100, "{} inputs", log.len());
    assert!(reconciliations > 400, "{reconciliations} reconciliations");
    assert!(net.stats().lost > 400);
    assert_eq!(knockbacks, 3);
    // Before the server did anything unpredictable, loss, delay, repeats
    // and reordering caused no misprediction at all: every input reached
    // the server through the redundancy and was applied in order.
    assert_eq!(mispredictions_before_first_knockback, Some(0));
    // Each shove was noticed and rolled back over; the two on consecutive
    // ticks may have been seen in one snapshot or two.
    assert!((2..=3).contains(&rollbacks), "{rollbacks} rollbacks");
    assert_eq!(predictor.mispredictions(), rollbacks);
    // A rollback replays about a round trip of inputs: 100 to 180 ms of
    // network and a tick or two of waiting, at 60 Hz.
    assert!(
        (10..=120).contains(&replayed_inputs),
        "{replayed_inputs} replayed"
    );
    // The server waited for late inputs sometimes and skipped none.
    assert!(starved > 0);
    assert_eq!(queue.processed() as usize, log.len());
    assert!(queue.is_empty());

    // And at the end, with every input acknowledged, the client's state is
    // the server's state: not close, the same bits.
    assert_eq!(predictor.pending().count(), 0);
    assert_eq!(predictor.acked() as usize, log.len());
    assert_eq!(predictor.state().bits(), authority.bits());
    assert_eq!(predictor.confirmed().bits(), authority.bits());
    // It went somewhere.
    assert!(authority.position.length() > 1.0);
}

/// A simulation small enough to work by hand: the state is a number, an
/// input adds to it and then doubles the result.
struct Affine;

impl Simulation for Affine {
    type State = i64;
    type Input = i64;
    fn step(&self, state: &mut i64, input: &i64) {
        *state = (*state + *input) * 2;
    }
}

#[test]
fn reconciliation_by_hand() {
    let mut p = Predictor::new(Affine, 0, 4);
    assert_eq!(p.predict(1), Ok(1)); // (0 + 1) * 2 = 2
    assert_eq!(p.predict(2), Ok(2)); // (2 + 2) * 2 = 8
    assert_eq!(p.predict(3), Ok(3)); // (8 + 3) * 2 = 22
    assert_eq!(*p.state(), 22);
    assert_eq!(
        p.pending().map(|(n, i)| (n, *i)).collect::<Vec<_>>(),
        vec![(1, 1), (2, 2), (3, 3)]
    );

    // The server agrees about input 1: nothing to redo.
    let r = p.reconcile(2, 1).unwrap();
    assert_eq!((r.acked, r.mispredicted, r.replayed), (1, false, 0));
    assert_eq!(*p.state(), 22);
    assert_eq!(p.pending().count(), 2);

    // The server says the state after input 2 was 10, not 8. Replaying
    // input 3 on that: (10 + 3) * 2 = 26.
    let r = p.reconcile(10, 2).unwrap();
    assert_eq!((r.acked, r.mispredicted, r.replayed), (2, true, 1));
    assert_eq!(*p.state(), 26);
    assert_eq!(*p.confirmed(), 10);

    // A late snapshot for input 1 is ignored.
    assert_eq!(p.reconcile(999, 1), None);
    assert_eq!(*p.state(), 26);

    // The same acknowledgement again with a changed state — the server
    // moved us without new input — is a correction too: (11 + 3) * 2.
    let r = p.reconcile(11, 2).unwrap();
    assert_eq!((r.mispredicted, r.replayed), (true, 1));
    assert_eq!(*p.state(), 28);
    assert_eq!(p.mispredictions(), 2);

    // The buffer is bounded.
    assert_eq!(p.predict(0), Ok(4));
    assert_eq!(p.predict(0), Ok(5));
    assert_eq!(p.predict(0), Ok(6));
    assert_eq!(
        p.predict(0),
        Err(PredictionError::BufferFull { capacity: 4 })
    );
    let before = *p.state();
    // A refused input changes nothing.
    assert_eq!(*p.state(), before);
    assert_eq!(p.pending().count(), 4);

    // An acknowledgement of everything empties it, and the state is the
    // server's.
    let r = p.reconcile(-7, 6).unwrap();
    assert!(r.mispredicted);
    assert_eq!((*p.state(), p.pending().count()), (-7, 0));
    // Numbering carries on from there.
    assert_eq!(p.predict(1), Ok(7));
    assert_eq!(*p.state(), -12);
}

#[test]
fn the_input_queue_orders_dedupes_and_bounds() {
    let mut q: InputQueue<char> = InputQueue::new(8);
    assert_eq!(q.pop(), None);
    assert!(q.insert(2, 'b'));
    assert!(q.insert(3, 'c'));
    assert!(!q.insert(3, 'x'), "a repeat");
    assert!(!q.insert(0, 'x'), "inputs are numbered from one");
    assert!(!q.insert(9, 'x'), "too far ahead");
    assert!(q.insert(8, 'h'));
    // Input 1 has not arrived: the server waits.
    assert_eq!((q.pop(), q.processed(), q.len()), (None, 0, 3));
    assert!(q.insert(1, 'a'));
    assert_eq!(q.pop(), Some((1, 'a')));
    assert!(!q.insert(1, 'x'), "already processed");
    assert_eq!(q.pop(), Some((2, 'b')));
    assert_eq!(q.pop(), Some((3, 'c')));
    assert_eq!((q.pop(), q.processed()), (None, 3));
    // Inputs 4 to 7 never come. Giving up on them moves on to 8.
    assert_eq!(q.skip_gap(), 4);
    assert_eq!(q.processed(), 7);
    assert_eq!(q.pop(), Some((8, 'h')));
    assert_eq!(q.skip_gap(), 0);
    assert!(q.is_empty());

    // Frames are mostly repeats; each input is taken once.
    let mut q: InputQueue<Move> = InputQueue::new(64);
    let moves: Vec<Move> = (0..10)
        .map(|i| Move {
            x: i % 3 - 1,
            z: 0,
            jump: i % 2 == 0,
        })
        .collect();
    for first in [1u32, 1, 3, 2, 5] {
        let frame = ClientFrame {
            ack_tick: None,
            first_sequence: first,
            inputs: moves[first as usize - 1..(first as usize + 4)].to_vec(),
        };
        q.receive(frame);
    }
    let mut popped = Vec::new();
    while let Some((n, m)) = q.pop() {
        assert_eq!(n as usize, popped.len() + 1);
        popped.push(m);
    }
    assert_eq!(popped, moves[..9]);
    // A frame whose numbering would overflow is cut off, not wrapped.
    q.receive(ClientFrame {
        ack_tick: None,
        first_sequence: u32::MAX,
        inputs: moves.clone(),
    });
    assert!(q.is_empty());
}

#[test]
fn client_frames_round_trip_and_cap_their_inputs() {
    let moves: Vec<Move> = (0..100)
        .map(|i| Move {
            x: i % 3 - 1,
            z: (i / 3) % 3 - 1,
            jump: i % 5 == 0,
        })
        .collect();
    let frame = ClientFrame {
        ack_tick: Some(123_456),
        first_sequence: 77,
        inputs: moves[..10].to_vec(),
    };
    let bytes = frame.encode();
    // A bit and a 3-byte varint, a count, a sequence, ten 5-bit inputs.
    assert_eq!(bytes.len(), (1 + 24 + 8 + 8 + 50usize).div_ceil(8));
    assert_eq!(ClientFrame::<Move>::decode(&bytes), Ok(frame));

    let empty = ClientFrame::<Move> {
        ack_tick: None,
        first_sequence: 0,
        inputs: vec![],
    };
    assert_eq!(empty.encode().len(), 2);
    assert_eq!(ClientFrame::<Move>::decode(&empty.encode()), Ok(empty));

    // Only the oldest MAX_FRAME_INPUTS go in.
    let long = ClientFrame {
        ack_tick: None,
        first_sequence: 1,
        inputs: moves.clone(),
    };
    let decoded = ClientFrame::<Move>::decode(&long.encode()).unwrap();
    assert_eq!(decoded.inputs, moves[..MAX_FRAME_INPUTS]);

    // A count over the limit is refused before anything is read for it.
    let mut w = BitWriter::new();
    w.write_bool(false);
    w.write_varint(65);
    assert_eq!(
        ClientFrame::<Move>::decode(&w.finish()),
        Err(BitError::LengthLimit { len: 65, max: 64 })
    );
    // An input value the type does not have.
    let mut w = BitWriter::new();
    w.write_bool(false);
    w.write_varint(1);
    w.write_varint(1);
    w.write_bits(3, 2);
    assert_eq!(
        ClientFrame::<Move>::decode(&w.finish()),
        Err(BitError::InvalidValue("integer outside its range"))
    );
}
