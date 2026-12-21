//! A server moves a ship in a circle, and a client in another thread follows it
//! over a real UDP socket, drawn smoothly between snapshots.
//!
//! cargo run -p threers-net --example udp_replication
//!
//! Or in two terminals, or on two machines:
//!
//! cargo run -p threers-net --example udp_replication -- serve 0.0.0.0:7777
//! cargo run -p threers-net --example udp_replication -- join 127.0.0.1:7777

use std::error::Error;
use std::net::{SocketAddr, ToSocketAddrs};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use threers_math::Vector3;
use threers_net::*;

type Failure = Box<dyn Error + Send + Sync>;

/// Snapshots a second.
const RATE: f64 = 20.0;

#[derive(Debug, Clone, Copy, PartialEq)]
struct Position(Vector3);

impl Encode for Position {
    fn encode(&self, w: &mut BitWriter) {
        w.write_vector3_quantized(self.0, -512.0, 512.0, 16);
    }
    fn decode(r: &mut BitReader<'_>) -> Result<Self, BitError> {
        Ok(Self(r.read_vector3_quantized(-512.0, 512.0, 16)?))
    }
}

impl Component for Position {
    const NAME: &'static str = "position";
}

impl Interpolate for Position {
    fn interpolate(&self, other: &Self, t: f32) -> Self {
        Self(self.0.lerp(other.0, t))
    }
}

fn registry() -> Result<Arc<Registry>, Failure> {
    let mut registry = Registry::new();
    registry.register::<Position>()?;
    Ok(Arc::new(registry))
}

/// Something a stranger cannot guess, for the handshake.
fn salt() -> u64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.map_or(1, |t| t.as_nanos() as u64) ^ u64::from(std::process::id()) << 32
}

fn serve(socket: UdpTransport, run_for: Option<Duration>) -> Result<(), Failure> {
    let registry = registry()?;
    let config = ServerConfig {
        seed: salt(),
        ..Default::default()
    };
    let mut server = Server::new(socket, config)?;
    let mut replicator = ReplicationServer::new(registry.clone(), ReplicationConfig::default());
    let mut world = World::new(registry);
    let ship = world.spawn();

    let start = Instant::now();
    for tick in 1u32.. {
        if run_for.is_some_and(|limit| start.elapsed() > limit) {
            return Ok(());
        }
        let now = start.elapsed().as_micros() as Micros;
        server.receive(now);
        while let Some(event) = server.poll_event() {
            match event {
                ServerEvent::Connected(addr) => {
                    println!("server: {:?} joined", server.transport().socket_addr(addr));
                    replicator.add_client(addr);
                }
                ServerEvent::Disconnected(addr, why) => {
                    println!("server: a client left: {why:?}");
                    replicator.remove_client(addr);
                }
                // What a client sends is not to be trusted: a bad frame is
                // dropped, not unwrapped.
                ServerEvent::Message { from, data, .. } => {
                    if let Ok(frame) = ClientFrame::<Position>::decode(&data)
                        && let Some(tick) = frame.ack_tick
                    {
                        let _ = replicator.acknowledge(from, tick);
                    }
                }
            }
        }

        let angle = f64::from(tick) / RATE;
        let at = Vector3::new(angle.cos() as f32 * 10.0, 0.0, angle.sin() as f32 * 10.0);
        world.insert(ship, &Position(at))?;
        for addr in replicator.clients().collect::<Vec<_>>() {
            let out = replicator.build(addr, tick, &world, &mut |_, _| true)?;
            // Refused when the client is leaving: `Disconnected` comes next tick,
            // and one client's going is no reason to stop for the others.
            let _ = server.send(addr, CHANNEL_UNRELIABLE, &out.snapshot);
            for event in &out.journal {
                let _ = server.send(addr, CHANNEL_RELIABLE, event);
            }
        }
        server.flush(now);
        std::thread::sleep(Duration::from_secs_f64(1.0 / RATE));
    }
    Ok(())
}

fn join(server: SocketAddr, run_for: Duration) -> Result<(), Failure> {
    let any = if server.is_ipv4() {
        "0.0.0.0:0"
    } else {
        "[::]:0"
    };
    let mut socket = UdpTransport::bind(any)?;
    let to = socket.addr(server);
    let mut client = Client::connect(socket, to, ConnectionConfig::default(), 0, salt())?;
    let mut replica = ReplicationClient::new(registry()?, ReplicationConfig::default());
    let mut smooth = InterpolationBuffer::new(InterpolationConfig::default());
    let mut shown = 0;

    let start = Instant::now();
    while start.elapsed() < run_for {
        let now = start.elapsed().as_micros() as Micros;
        client.receive(now);
        while let Some((channel, message)) = client.recv() {
            if channel != CHANNEL_UNRELIABLE || replica.on_snapshot(&message).is_err() {
                continue;
            }
            if let Some((tick, snapshot)) = replica.latest()
                && let Some(ship) = snapshot.ids().next()
                && let Some(position) = snapshot.get::<Position>(ship)
            {
                let seconds = start.elapsed().as_secs_f64();
                smooth.push(seconds, f64::from(tick) / RATE, position);
            }
        }
        if client.is_connected() {
            let frame = ClientFrame::<Position> {
                ack_tick: replica.ack_tick(),
                first_sequence: 0,
                inputs: vec![],
            };
            client.send(CHANNEL_UNRELIABLE, &frame.encode())?;
        } else if let ConnectionState::Disconnected(why) = client.state() {
            return Err(format!("no connection to {server}: {why:?}").into());
        }
        client.flush(now);

        // A frame: the ship a moment in the past, where both sides of it are known.
        if let Some(Position(p)) = smooth.sample(start.elapsed().as_secs_f64()) {
            shown += 1;
            if shown % 15 == 0 {
                println!(
                    "client: ship at ({:6.2}, {:6.2}), shown {:.0} ms late",
                    p.x,
                    p.z,
                    smooth.delay() * 1000.0
                );
            }
        }
        std::thread::sleep(Duration::from_millis(16));
    }
    client.close();
    client.flush(start.elapsed().as_micros() as Micros);
    Ok(())
}

fn main() -> Result<(), Failure> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["serve", address] => serve(UdpTransport::bind(address)?, None),
        ["join", address] => {
            let server = address.to_socket_addrs()?.next().ok_or("no such address")?;
            join(server, Duration::from_secs(30))
        }
        [] => {
            let socket = UdpTransport::bind("127.0.0.1:0")?;
            let address = socket.local_addr()?;
            println!("server: listening on {address}");
            let server = std::thread::spawn(|| serve(socket, Some(Duration::from_secs(5))));
            join(address, Duration::from_secs(4))?;
            server.join().map_err(|_| "the server panicked")?
        }
        _ => Err("usage: udp_replication [serve ADDRESS | join ADDRESS]".into()),
    }
}
