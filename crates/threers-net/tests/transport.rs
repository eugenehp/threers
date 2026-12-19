//! The simulated network: that it does what its conditions say, measurably,
//! and the same way for the same seed.

use threers_net::{Addr, LinkConditions, SimNetwork, Transport, TransportError};

const A: Addr = Addr(1);
const B: Addr = Addr(2);

/// Sends `count` numbered datagrams one millisecond apart and records when
/// each copy arrives: (number, send time, arrival time).
fn run(seed: u64, conditions: LinkConditions, count: u32) -> (Vec<(u32, u64, u64)>, SimNetwork) {
    let net = SimNetwork::new(seed, conditions);
    let mut a = net.endpoint(A);
    let mut b = net.endpoint(B);
    let mut arrivals = Vec::new();
    let mut tick = 0u64;
    while tick < count as u64 || net.in_flight() > 0 {
        net.set_time(tick * 1000);
        if tick < count as u64 {
            let mut payload = (tick as u32).to_le_bytes().to_vec();
            payload.extend_from_slice(&(tick * 1000).to_le_bytes());
            a.send(B, &payload).unwrap();
        }
        while let Some((from, data)) = b.recv() {
            assert_eq!(from, A);
            let number = u32::from_le_bytes(data[..4].try_into().unwrap());
            let sent = u64::from_le_bytes(data[4..12].try_into().unwrap());
            arrivals.push((number, sent, net.time()));
        }
        tick += 1;
    }
    (arrivals, net)
}

#[test]
fn a_perfect_link_delivers_everything_at_once_in_order() {
    let (arrivals, net) = run(1, LinkConditions::PERFECT, 1000);
    assert_eq!(arrivals.len(), 1000);
    for (i, (number, sent, arrived)) in arrivals.iter().enumerate() {
        assert_eq!(*number as usize, i);
        assert_eq!(sent, arrived);
    }
    let stats = net.stats();
    assert_eq!((stats.sent, stats.delivered, stats.lost), (1000, 1000, 0));
    assert_eq!(stats.sent_bytes, 12_000);
}

#[test]
fn delay_stays_within_latency_and_jitter_and_fills_the_range() {
    let conditions = LinkConditions {
        latency: 40_000,
        jitter: 25_000,
        ..LinkConditions::PERFECT
    };
    let (arrivals, _) = run(2, conditions, 5000);
    assert_eq!(arrivals.len(), 5000);
    let (mut least, mut most) = (u64::MAX, 0);
    let mut inversions = 0;
    for (i, (number, sent, arrived)) in arrivals.iter().enumerate() {
        // The receiver polls once a millisecond, so an arrival is seen up
        // to a millisecond after it is due.
        let delay = arrived - sent;
        assert!((40_000..=66_000).contains(&delay), "delay {delay}");
        least = least.min(delay);
        most = most.max(delay);
        if i > 0 && *number < arrivals[i - 1].0 {
            inversions += 1;
        }
    }
    assert!(least <= 41_000 && most >= 64_000, "range {least}..{most}");
    // Jitter 25 times the send interval cannot help but reorder.
    assert!(inversions > 1000, "{inversions} inversions");
}

#[test]
fn loss_and_duplication_happen_at_the_stated_rates() {
    let conditions = LinkConditions {
        latency: 5_000,
        loss: 0.3,
        duplicate: 0.1,
        ..LinkConditions::PERFECT
    };
    let n = 40_000u32;
    let (arrivals, net) = run(3, conditions, n);
    let stats = net.stats();
    // Binomial standard deviations: sqrt(n p q) is 92 for the loss and 53
    // for the duplicates; five of them is a margin no honest seed crosses.
    let lost = stats.lost as f64;
    assert!((lost - 0.3 * n as f64).abs() < 5.0 * 92.0, "lost {lost}");
    let survivors = (n as u64 - stats.lost) as f64;
    let duplicated = stats.duplicated as f64;
    assert!(
        (duplicated - 0.1 * survivors).abs() < 5.0 * 53.0,
        "duplicated {duplicated}"
    );
    // The books balance exactly.
    assert_eq!(stats.sent, n as u64);
    assert_eq!(stats.delivered, stats.sent - stats.lost + stats.duplicated);
    assert_eq!(arrivals.len() as u64, stats.delivered);
    let mut copies = vec![0u8; n as usize];
    for (number, _, _) in &arrivals {
        copies[*number as usize] += 1;
    }
    assert_eq!(
        copies.iter().filter(|c| **c == 0).count() as u64,
        stats.lost
    );
    assert_eq!(
        copies.iter().filter(|c| **c == 2).count() as u64,
        stats.duplicated
    );
    assert!(copies.iter().all(|c| *c <= 2));
}

#[test]
fn reordered_datagrams_arrive_late_by_the_reorder_delay() {
    let conditions = LinkConditions {
        latency: 10_000,
        reorder: 0.2,
        reorder_delay: 30_000,
        ..LinkConditions::PERFECT
    };
    let (arrivals, net) = run(4, conditions, 10_000);
    let late = arrivals
        .iter()
        .filter(|(_, sent, arrived)| arrived - sent == 40_000)
        .count();
    let on_time = arrivals
        .iter()
        .filter(|(_, sent, arrived)| arrived - sent == 10_000)
        .count();
    assert_eq!(late + on_time, 10_000);
    assert_eq!(late as u64, net.stats().reordered);
    assert!((late as f64 - 2000.0).abs() < 5.0 * 40.0, "late {late}");
    // Each late one was overtaken by the thirty sent after it.
    let overtaken = arrivals.windows(2).filter(|w| w[1].0 < w[0].0).count();
    assert!(overtaken >= late / 2);
}

#[test]
fn the_same_seed_gives_the_same_run_and_another_seed_another() {
    let conditions = LinkConditions {
        latency: 20_000,
        jitter: 20_000,
        loss: 0.2,
        duplicate: 0.1,
        reorder: 0.1,
        reorder_delay: 50_000,
    };
    let (first, _) = run(99, conditions, 3000);
    let (again, _) = run(99, conditions, 3000);
    let (other, _) = run(100, conditions, 3000);
    assert_eq!(first, again);
    assert_ne!(first, other);
}

#[test]
fn links_can_differ_by_direction_and_time_does_not_run_backwards() {
    let net = SimNetwork::new(5, LinkConditions::PERFECT);
    let mut a = net.endpoint(A);
    let mut b = net.endpoint(B);
    net.set_link(
        A,
        B,
        LinkConditions {
            loss: 1.0,
            ..LinkConditions::PERFECT
        },
    );
    net.set_link(
        B,
        A,
        LinkConditions {
            latency: 7_000,
            ..LinkConditions::PERFECT
        },
    );
    for _ in 0..100 {
        a.send(B, b"to b").unwrap();
        b.send(A, b"to a").unwrap();
    }
    assert_eq!(b.recv(), None);
    assert_eq!(a.recv(), None);
    net.set_time(6_999);
    assert_eq!(a.recv(), None);
    net.set_time(7_000);
    net.set_time(3);
    assert_eq!(net.time(), 7_000);
    let mut got = 0;
    while let Some((from, data)) = a.recv() {
        assert_eq!((from, data.as_slice()), (B, b"to a".as_slice()));
        got += 1;
    }
    assert_eq!(got, 100);
    assert_eq!(net.stats().lost, 100);
}

#[test]
fn oversized_and_unaddressed_datagrams() {
    let net = SimNetwork::new(6, LinkConditions::PERFECT);
    let mut a = net.endpoint(A);
    assert_eq!(a.addr(), A);
    assert_eq!(
        a.send(B, &[0; 1501]),
        Err(TransportError::TooLarge {
            len: 1501,
            max: 1500
        })
    );
    net.set_max_datagram(64);
    assert!(a.send(B, &[0; 65]).is_err());
    // Nobody is at B: the datagram goes nowhere, as on a real network.
    assert_eq!(a.send(B, &[0; 64]), Ok(()));
    assert_eq!(net.stats().unroutable, 1);
    assert_eq!(net.in_flight(), 0);
}
