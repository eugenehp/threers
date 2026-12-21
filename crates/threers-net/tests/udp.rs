//! A client and a server over real sockets on this machine.

use std::net::SocketAddr;
use std::time::{Duration, Instant};
use threers_net::{
    Client, ConnectionConfig, Server, ServerConfig, ServerEvent, UdpTransport, CHANNEL_RELIABLE,
};

fn session(bind: &str, reach: impl Fn(SocketAddr) -> SocketAddr) {
    let Ok(socket) = UdpTransport::bind(bind) else {
        eprintln!("skipping: cannot bind {bind}");
        return;
    };
    let server_at = reach(socket.local_addr().unwrap());
    let mut server = Server::new(socket, ServerConfig::default()).unwrap();
    let any = if server_at.is_ipv4() {
        "127.0.0.1:0"
    } else {
        "[::1]:0"
    };
    let mut socket = UdpTransport::bind(any).unwrap();
    let to = socket.addr(server_at);
    let start = Instant::now();
    let now = || start.elapsed().as_micros() as u64;
    let mut client = Client::connect(socket, to, ConnectionConfig::default(), now(), 1234).unwrap();

    // Several packets' worth, so it is cut up and put together again.
    let question: Vec<u8> = (0..5000u32).map(|i| (i * 7) as u8).collect();
    let (mut asked, mut answer) = (false, None);
    while answer.is_none() {
        assert!(start.elapsed() < Duration::from_secs(20), "no answer");
        server.receive(now());
        while let Some(event) = server.poll_event() {
            if let ServerEvent::Message {
                from,
                channel,
                data,
            } = event
            {
                assert_eq!(data, question);
                server.send(from, channel, b"heard").unwrap();
            }
        }
        server.flush(now());
        client.receive(now());
        if client.is_connected() && !asked {
            client.send(CHANNEL_RELIABLE, &question).unwrap();
            asked = true;
        }
        answer = client.recv();
        client.flush(now());
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(answer, Some((CHANNEL_RELIABLE, b"heard".to_vec())));
    assert_eq!(server.clients().count(), 1);
}

#[test]
fn a_message_and_its_answer_cross_ipv4() {
    session("127.0.0.1:0", |a| a);
}

#[test]
fn a_message_and_its_answer_cross_ipv6() {
    session("[::1]:0", |a| a);
}

/// A server on every address, IPv4 and IPv6, reached over IPv4.
#[test]
fn a_dual_stack_server_answers_an_ipv4_client() {
    session("[::]:0", |a| SocketAddr::from(([127, 0, 0, 1], a.port())));
}
