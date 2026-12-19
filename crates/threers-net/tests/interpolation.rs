//! The interpolation buffer fed through a simulated network, and judged on
//! what it shows: a known motion, sampled at the playhead.

use threers_math::{Quaternion, Vector3};
use threers_net::{
    Addr, Interpolate, InterpolationBuffer, InterpolationConfig, LinkConditions, SimNetwork,
    Transport,
};

/// The motion being replicated: where the entity is at server time `t`.
/// Linear, so that blending two samples of it is exact and any error is
/// the buffer's.
fn truth(t: f64) -> f64 {
    3.0 * t + 1.0
}

/// The receiver's clock is not the sender's.
const CLOCK_SKEW: f64 = 1234.5;
/// Snapshots at 20 Hz.
const INTERVAL: u64 = 50_000;

struct Run {
    /// Fraction of samples, after warm-up, where the buffer had run dry.
    starved: f64,
    /// Mean of how far the playhead was behind the sender's clock.
    lag: f64,
    /// The delay the buffer settled on.
    delay: f64,
    /// The largest error of a sample that was not starved.
    worst_error: f64,
}

/// Sends for `seconds` under `phases` (conditions, each for an equal share
/// of the time), sampling at 200 Hz, and measures the last phase.
fn run(seed: u64, phases: &[LinkConditions], seconds: u64) -> Run {
    let net = SimNetwork::new(seed, phases[0]);
    let mut sender = net.endpoint(Addr(1));
    let mut receiver = net.endpoint(Addr(2));
    let mut buffer: InterpolationBuffer<f64> =
        InterpolationBuffer::new(InterpolationConfig::default());
    assert!(buffer.bracket(0.0).is_none());
    let total = seconds * 1_000_000;
    let phase_len = total / phases.len() as u64;
    let measure_from = total - phase_len / 2;
    let (mut samples, mut starved, mut lag_sum) = (0u32, 0u32, 0.0);
    let mut worst_error = 0.0f64;
    let mut last_playhead = f64::NEG_INFINITY;
    let mut now = 0u64;
    while now < total {
        now += 5_000;
        net.set_time(now);
        net.set_conditions(phases[((now - 1) / phase_len) as usize]);
        let server_time = now as f64 / 1e6;
        let local_time = server_time + CLOCK_SKEW;
        if now.is_multiple_of(INTERVAL) {
            sender.send(Addr(2), &server_time.to_le_bytes()).unwrap();
        }
        while let Some((_, data)) = receiver.recv() {
            let t = f64::from_le_bytes(data.try_into().unwrap());
            buffer.push(local_time, t, truth(t));
        }
        let Some(bracket) = buffer.bracket(local_time) else {
            continue;
        };
        let (time, starving, t) = (bracket.time, bracket.starved, bracket.t);
        let value = bracket.from.interpolate(bracket.to, t);
        // The playhead only ever moves forward (nothing here is big enough
        // to make it snap).
        assert!(
            time >= last_playhead,
            "playhead went back from {last_playhead} to {time}"
        );
        last_playhead = time;
        assert!((0.0..=1.0).contains(&t));
        if now >= measure_from {
            samples += 1;
            lag_sum += server_time - time;
            if starving {
                starved += 1;
            } else {
                // Shown at the playhead is what was true at the playhead.
                worst_error = worst_error.max((value - truth(time)).abs());
            }
        }
    }
    Run {
        starved: starved as f64 / samples as f64,
        lag: lag_sum / samples as f64,
        delay: buffer.delay(),
        worst_error,
    }
}

const CLEAN: LinkConditions = LinkConditions {
    latency: 40_000,
    ..LinkConditions::PERFECT
};
const ROUGH: LinkConditions = LinkConditions {
    latency: 40_000,
    jitter: 40_000,
    loss: 0.1,
    duplicate: 0.05,
    reorder: 0.0,
    reorder_delay: 0,
};

#[test]
fn a_clean_link_is_followed_one_snapshot_behind() {
    let r = run(1, &[CLEAN], 20);
    // Nothing varies, so the delay is the gap between snapshots and no
    // more, and the playhead sits that far behind what has arrived: 40 ms
    // of latency plus 50 of delay behind the sender.
    assert!((r.delay - 0.05).abs() < 1e-6, "delay {}", r.delay);
    assert!((r.lag - 0.09).abs() < 0.002, "lag {}", r.lag);
    assert_eq!(r.starved, 0.0);
    // The motion is linear, so interpolation reproduces it to the
    // precision of an f32 blend factor over a 0.15-unit step.
    assert!(r.worst_error < 1e-6, "error {}", r.worst_error);
}

#[test]
fn a_rough_link_gets_more_delay_and_stays_smooth() {
    let r = run(2, &[ROUGH], 40);
    // Jitter of 40 ms and one snapshot in ten missing: the buffer has to
    // stay further back than one interval, and does.
    assert!(r.delay > 0.09 && r.delay < 0.3, "delay {}", r.delay);
    // Mean latency is 60 ms; the rest of the lag is the delay.
    assert!(
        (r.lag - 0.06 - r.delay).abs() < 0.03,
        "lag {} for delay {}",
        r.lag,
        r.delay
    );
    // It almost never runs dry, and what it shows is right.
    assert!(r.starved < 0.02, "starved {}", r.starved);
    assert!(r.worst_error < 1e-6, "error {}", r.worst_error);

    // The same link with the delay pinned to one interval, as on a clean
    // link, runs dry constantly: the adaptation is what bought the
    // smoothness.
    let net = SimNetwork::new(2, ROUGH);
    let mut sender = net.endpoint(Addr(1));
    let mut receiver = net.endpoint(Addr(2));
    let pinned = InterpolationConfig {
        max_delay: 0.05,
        ..InterpolationConfig::default()
    };
    let mut buffer: InterpolationBuffer<f64> = InterpolationBuffer::new(pinned);
    let (mut samples, mut starved) = (0, 0);
    for step in 1..=8000u64 {
        let now = step * 5_000;
        net.set_time(now);
        let time = now as f64 / 1e6;
        if now.is_multiple_of(INTERVAL) {
            sender.send(Addr(2), &time.to_le_bytes()).unwrap();
        }
        while let Some((_, data)) = receiver.recv() {
            let t = f64::from_le_bytes(data.try_into().unwrap());
            buffer.push(time, t, truth(t));
        }
        if let Some(bracket) = buffer.bracket(time) {
            samples += 1;
            starved += bracket.starved as u32;
        }
    }
    assert!(
        starved as f64 / samples as f64 > 5.0 * r.starved.max(0.01),
        "{starved} of {samples}"
    );
}

#[test]
fn the_delay_follows_the_link_both_ways() {
    let worsened = run(3, &[CLEAN, ROUGH], 60);
    let improved = run(3, &[ROUGH, CLEAN], 60);
    assert!(
        worsened.delay > 0.09,
        "delay {} after the link got worse",
        worsened.delay
    );
    assert!(
        improved.delay < 0.06,
        "delay {} after the link got better",
        improved.delay
    );
    assert!(worsened.starved < 0.02);
    assert_eq!(improved.starved, 0.0);
    // The playhead followed the delay it was given.
    assert!((improved.lag - 0.04 - improved.delay).abs() < 0.01);
}

#[test]
fn frames_are_ordered_deduplicated_and_blended() {
    let config = InterpolationConfig {
        min_delay: 1.0,
        max_delay: 1.0,
        ..Default::default()
    };
    let mut buffer: InterpolationBuffer<Vector3> = InterpolationBuffer::new(config);
    assert!(buffer.is_empty());
    assert_eq!(buffer.sample(0.0), None);
    let at = |t: f64| Vector3::new(t as f32, 0.0, -2.0 * t as f32);
    // Each arrives the instant it was taken, so the two clocks agree and
    // the playhead is exactly the pinned second behind. Out of order, with
    // a repeat and a non-number.
    assert!(buffer.push(10.0, 10.0, at(10.0)));
    assert!(buffer.push(12.0, 12.0, at(12.0)));
    assert!(buffer.push(11.0, 11.0, at(11.0)));
    assert!(!buffer.push(11.0, 11.0, at(99.0)));
    assert!(!buffer.push(10.0, f64::NAN, at(0.0)));
    assert!(!buffer.push(f64::INFINITY, 13.0, at(0.0)));
    assert_eq!(buffer.len(), 3);
    assert_eq!(buffer.delay(), 1.0);

    // Before the first frame's time comes round, it waits at that frame.
    let waiting = buffer.bracket(10.5).unwrap();
    assert_eq!(
        (waiting.time, *waiting.from, waiting.starved),
        (9.5, at(10.0), false)
    );
    let first = buffer.sample(11.0).unwrap();
    assert_eq!(buffer.playhead(), Some(10.0));
    assert_eq!(first, at(10.0));
    // Half a second on it is half way to the next frame.
    let mid = buffer.sample(11.5).unwrap();
    assert!((mid - at(10.5)).length() < 1e-5, "{mid:?}");
    let later = buffer.sample(12.25).unwrap();
    assert!((later - at(11.25)).length() < 1e-5, "{later:?}");
    // Frames the playhead has passed are dropped, and one older than the
    // frame behind the playhead is refused.
    assert_eq!(buffer.len(), 2);
    assert!(!buffer.push(10.5, 10.5, at(0.0)));
    // Past the last frame there is nothing to blend toward: it holds.
    let bracket = buffer.bracket(14.0).unwrap();
    assert!(bracket.starved);
    assert_eq!(
        (*bracket.from, bracket.t, bracket.time),
        (at(12.0), 0.0, 13.0)
    );
    assert_eq!(buffer.len(), 1);
}

#[test]
fn blending_is_linear_for_vectors_and_spherical_for_rotations() {
    assert_eq!(2.0f32.interpolate(&6.0, 0.25), 3.0);
    assert_eq!(2.0f64.interpolate(&6.0, 0.25), 3.0);
    let v = Vector3::new(1.0, 2.0, 3.0).interpolate(&Vector3::new(3.0, 2.0, -1.0), 0.5);
    assert_eq!(v, Vector3::new(2.0, 2.0, 1.0));
    // Half way from no rotation to a quarter turn about Y is an eighth of
    // a turn about Y.
    let quarter = Quaternion::from_axis_angle(Vector3::UP, std::f32::consts::FRAC_PI_2);
    let eighth = Quaternion::from_axis_angle(Vector3::UP, std::f32::consts::FRAC_PI_4);
    let half = Quaternion::IDENTITY.interpolate(&quarter, 0.5);
    assert!((half.dot(eighth) - 1.0).abs() < 1e-6);
    assert!((half.dot(half) - 1.0).abs() < 1e-6);
}
