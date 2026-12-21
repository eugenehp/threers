# threers-net

Replication for [threers](https://github.com/eugenehp/threers) games:
bit-packed serialisation, unreliable-sequenced and reliable-ordered channels
over any datagram transport, entity snapshots with per-client delta
compression and interest filtering, snapshot interpolation, and client
prediction with rollback. No sockets and no clocks inside: the caller passes
datagrams and the time, so a whole session runs deterministically in one
thread — here over the built-in simulated network, losing one packet in five.

```rust
use std::sync::Arc;
use threers_math::Vector3;
use threers_net::*;

#[derive(Debug, PartialEq)]
struct Position(Vector3);

impl Encode for Position {
    fn encode(&self, w: &mut BitWriter) {
        // 16 bits a coordinate over a kilometre: 15.6 mm steps.
        w.write_vector3_quantized(self.0, -512.0, 512.0, 16);
    }
    fn decode(r: &mut BitReader<'_>) -> Result<Self, BitError> {
        Ok(Self(r.read_vector3_quantized(-512.0, 512.0, 16)?))
    }
}
impl Component for Position {
    const NAME: &'static str = "position";
}

let mut registry = Registry::new();
registry.register::<Position>().unwrap();
let registry = Arc::new(registry);

// A network that loses a fifth of everything, 30 to 40 ms each way.
let net = SimNetwork::new(7, LinkConditions {
    latency: 30_000, jitter: 10_000, loss: 0.2, ..LinkConditions::PERFECT
});
let (server_addr, client_addr) = (Addr(1), Addr(2));
let mut server = Server::new(net.endpoint(server_addr), ServerConfig::default()).unwrap();
let mut client = Client::connect(
    net.endpoint(client_addr), server_addr, ConnectionConfig::default(), 0, 0xC0FFEE,
).unwrap();

let mut world = World::new(registry.clone());
let ball = world.spawn();
let mut replicator = ReplicationServer::new(registry.clone(), ReplicationConfig::default());
let mut replica = ReplicationClient::new(registry.clone(), ReplicationConfig::default());

for tick in 1..=300u32 {
    let now = tick as u64 * 16_667; // microseconds: 60 Hz
    net.set_time(now);

    // Server: read the network, move the world, send each client its view.
    server.receive(now);
    while let Some(event) = server.poll_event() {
        match event {
            ServerEvent::Connected(addr) => replicator.add_client(addr),
            ServerEvent::Message { from, data, .. } => {
                let frame = ClientFrame::<Position>::decode(&data).unwrap();
                if let Some(acked) = frame.ack_tick {
                    replicator.acknowledge(from, acked).unwrap();
                }
            }
            ServerEvent::Disconnected(addr, _) => { replicator.remove_client(addr); }
        }
    }
    let x = (tick.min(240) as f32) * 0.1;
    world.insert(ball, &Position(Vector3::new(x, 1.0, 0.0))).unwrap();
    let clients: Vec<Addr> = replicator.clients().collect();
    for addr in clients {
        // The closure is the interest filter: this client sees everything.
        let out = replicator.build(addr, tick, &world, &mut |_, _| true).unwrap();
        server.send(addr, CHANNEL_UNRELIABLE, &out.snapshot).unwrap();
        for event in &out.journal {
            server.send(addr, CHANNEL_RELIABLE, event).unwrap();
        }
    }
    server.flush(now);

    // Client: apply what arrived, and say which snapshot it now holds.
    client.receive(now);
    while let Some((channel, message)) = client.recv() {
        if channel == CHANNEL_UNRELIABLE {
            replica.on_snapshot(&message).unwrap();
        }
    }
    if client.is_connected() {
        let frame = ClientFrame::<Position> {
            ack_tick: replica.ack_tick(), first_sequence: 0, inputs: vec![],
        };
        client.send(CHANNEL_UNRELIABLE, &frame.encode()).unwrap();
    }
    client.flush(now);
}

// The ball stopped at tick 240; the client has exactly the server's bits.
let (_, latest) = replica.latest().unwrap();
assert_eq!(*latest, world.snapshot());
assert_eq!(latest.get::<Position>(ball), world.get::<Position>(ball));
assert!((latest.get::<Position>(ball).unwrap().0.x - 24.0).abs() < 0.01);
```

Other players' entities are drawn through an `InterpolationBuffer`, which
keeps the playhead just far enough in the past for the link's jitter and
loss; the player's own through a `Predictor`, which applies input at once
and replays unacknowledged inputs over each authoritative state. Everything
that reads bytes from the network returns a typed error on malformed input
and allocates nothing a packet's length does not justify.

## Example

`cargo run -p threers-net --example udp_replication` follows a moving ship over a real UDP socket, in one process or between two machines.
