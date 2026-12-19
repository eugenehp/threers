//! Events: exactly once per crossing, whatever the step.

mod common;
use common::*;
use std::sync::Arc;
use threers_animgraph::*;

const STEP: u32 = 7;
const LAND: u32 = 9;

/// A one-state animator over a clip of "duration" seconds with marks at the
/// given times.
fn marked(duration: f32, marks: &[(f32, u32)], looping: bool) -> Animator {
    let skeleton = Arc::new(Skeleton::flat(1));
    let mut tree = BlendTree::new(skeleton.clone());
    let node = tree.clip(still_x(0.0, duration)).unwrap();
    for &(time, id) in marks {
        tree.add_event(node, time, id).unwrap();
    }
    let mut machine = StateMachine::new();
    machine.add_state(State::new("only", tree).looping(looping));
    let mut animator = Animator::new(skeleton, Params::new());
    animator.add_layer(Layer::new(machine)).unwrap();
    animator
}

/// How many of the instants lap + phase (lap = 0, 1, 2...) are at or before
/// "laps", by walking them.
fn crossings_by(laps: f64, phase: f64) -> usize {
    (0..).take_while(|&k| k as f64 + phase <= laps).count()
}

#[test]
fn each_crossing_is_reported_once_for_any_step_size() {
    let duration = 0.8f32;
    let marks = [(0.24f32, STEP), (0.64f32, LAND)];
    for dt in [
        0.001f32,
        1.0 / 60.0,
        0.05,
        0.1,
        0.37,
        0.8,
        1.0,
        2.5,
        7.3,
        31.0,
    ] {
        let mut animator = marked(duration, &marks, true);
        let mut events = EventBuffer::new(4096);
        let mut laps = 0.0f64;
        let mut counts = [0usize; 2];
        let steps = ((40.0 / dt) as usize).max(3);
        for _ in 0..steps {
            events.clear();
            animator.update(dt, &mut events).unwrap();
            assert_eq!(events.dropped(), 0);
            let before = laps;
            // The same arithmetic the state's clock does, so the expected
            // count is for exactly the time that has gone by.
            laps += dt as f64 * (1.0 / duration as f64);
            for (slot, &(time, id)) in marks.iter().enumerate() {
                let phase = time as f64 / duration as f64;
                let expected = crossings_by(laps, phase) - crossings_by(before, phase);
                let got = events.events().iter().filter(|e| e.id == id).count();
                assert_eq!(
                    got, expected,
                    "dt {dt}: mark {id} between laps {before} and {laps}"
                );
                counts[slot] += got;
            }
            for e in events.events() {
                assert_eq!((e.layer, e.state, e.weight), (0, StateId(0), 1.0));
                assert_eq!(e.time, if e.id == STEP { 0.24 } else { 0.64 });
            }
        }
        assert!((animator.machine(0).unwrap().laps(StateId(0)) - laps).abs() < 1e-9);
        for (slot, &(time, _)) in marks.iter().enumerate() {
            assert_eq!(
                counts[slot],
                crossings_by(laps, time as f64 / duration as f64)
            );
        }
        assert!(counts[0] >= 40, "dt {dt} ran {laps} laps");
    }
}

#[test]
fn a_step_longer_than_the_clip_reports_every_lap_in_order() {
    let mut animator = marked(1.0, &[(0.25, STEP), (0.75, LAND)], true);
    let mut events = EventBuffer::new(64);
    // Ten and a half laps in one go: eleven steps, ten landings, alternating.
    animator.update(10.5, &mut events).unwrap();
    let ids: Vec<u32> = events.events().iter().map(|e| e.id).collect();
    let mut expected = Vec::new();
    for _ in 0..10 {
        expected.extend([STEP, LAND]);
    }
    expected.push(STEP);
    assert_eq!(ids, expected);
    // And nothing again until the next crossing.
    events.clear();
    animator.update(0.2, &mut events).unwrap();
    assert!(events.is_empty());
    animator.update(0.1, &mut events).unwrap();
    assert_eq!(
        events.events().iter().map(|e| e.id).collect::<Vec<_>>(),
        vec![LAND]
    );
}

#[test]
fn a_full_buffer_counts_what_it_could_not_keep() {
    let mut animator = marked(1.0, &[(0.5, STEP)], true);
    let mut events = EventBuffer::new(4);
    animator.update(10.25, &mut events).unwrap();
    assert_eq!(events.len(), 4);
    assert_eq!(events.dropped(), 6);
    // A step of a billion laps costs nothing when nobody listens, and
    // exactly the crossings are counted when somebody does.
    animator.update(1.0e9, &mut NoEvents).unwrap();
    events.clear();
    animator.update(1.0e6, &mut events).unwrap();
    assert_eq!(events.len() as u64 + events.dropped(), 1_000_000);
}

#[test]
fn marks_at_the_ends_of_a_clip() {
    // A mark at time zero is crossed on entering the state and at each wrap;
    // one at the clip's end is crossed at each wrap.
    let mut animator = marked(1.0, &[(0.0, STEP), (1.0, LAND)], true);
    let mut events = EventBuffer::new(16);
    animator.update(0.25, &mut events).unwrap();
    assert_eq!(
        events.events().iter().map(|e| e.id).collect::<Vec<_>>(),
        vec![STEP]
    );
    events.clear();
    animator.update(0.5, &mut events).unwrap();
    assert!(events.is_empty());
    animator.update(0.5, &mut events).unwrap();
    let mut ids: Vec<u32> = events.events().iter().map(|e| e.id).collect();
    ids.sort();
    assert_eq!(ids, vec![STEP, LAND]);
    // Landing exactly on a wrap reports it in that update and not the next.
    events.clear();
    animator.update(0.75, &mut events).unwrap();
    assert_eq!(events.len(), 2);
    events.clear();
    animator.update(0.5, &mut events).unwrap();
    assert!(events.is_empty());
}

#[test]
fn a_clip_that_does_not_loop_reports_each_mark_once() {
    for dt in [0.01f32, 0.3, 5.0] {
        let mut animator = marked(1.0, &[(0.0, 1), (0.5, 2), (1.0, 3)], false);
        let mut events = EventBuffer::new(16);
        for _ in 0..((6.0 / dt) as usize + 2) {
            animator.update(dt, &mut events).unwrap();
        }
        let ids: Vec<u32> = events.events().iter().map(|e| e.id).collect();
        assert_eq!(ids, vec![1, 2, 3], "dt {dt}");
    }
}

/// A mark that sits exactly where an update is cut in two (at a transition's
/// exit time) belongs to one of the two pieces only.
#[test]
fn a_mark_on_a_transition_boundary_is_reported_once() {
    let skeleton = Arc::new(Skeleton::flat(1));
    for dt in [0.05f32, 0.25, 0.3, 2.0] {
        let mut a = BlendTree::new(skeleton.clone());
        let node = a.clip(still_x(0.0, 1.0)).unwrap();
        a.add_event(node, 0.5, STEP).unwrap();
        let mut b = BlendTree::new(skeleton.clone());
        let node = b.clip(still_x(1.0, 1.0)).unwrap();
        b.add_event(node, 0.0, LAND).unwrap();
        let mut machine = StateMachine::new();
        let sa = machine.add_state(State::new("a", a));
        let sb = machine.add_state(State::new("b", b).looping(false));
        machine
            .add_transition(Transition::between(sa, sb).exit_time(0.5).fade(0.25))
            .unwrap();
        let mut animator = Animator::new(skeleton.clone(), Params::new());
        animator.add_layer(Layer::new(machine)).unwrap();
        let mut events = EventBuffer::new(16);
        for _ in 0..((2.0 / dt) as usize) {
            animator.update(dt, &mut events).unwrap();
        }
        // "a" is left at 0.5 with its mark crossed, plays on under the fade
        // until 0.75 without reaching the mark again, and "b" reports its
        // mark at zero on being entered.
        let got: Vec<(u32, StateId)> = events.events().iter().map(|e| (e.id, e.state)).collect();
        assert_eq!(got, vec![(STEP, sa), (LAND, sb)], "dt {dt}");
    }
}

#[test]
fn events_carry_the_weight_of_their_clip() {
    let skeleton = Arc::new(Skeleton::flat(1));
    let mut params = Params::new();
    let mix = params.add_float("mix", 0.25).unwrap();
    let mut tree = BlendTree::new(skeleton.clone());
    let a = tree.clip(still_x(0.0, 1.0)).unwrap();
    let b = tree.clip(still_x(1.0, 1.0)).unwrap();
    tree.add_event(a, 0.5, 1).unwrap();
    tree.add_event(b, 0.5, 2).unwrap();
    tree.blend_1d(mix, &[(0.0, a), (1.0, b)]).unwrap();
    let mut animator = single_state(skeleton, params, tree);
    let mut events = EventBuffer::new(8);
    animator.update(0.75, &mut events).unwrap();
    let got: Vec<(u32, f32)> = events.events().iter().map(|e| (e.id, e.weight)).collect();
    assert_eq!(got, vec![(1, 0.75), (2, 0.25)]);
    // A clip with no weight at all is not playing and reports nothing.
    animator.params_mut().set_float(mix, 0.0).unwrap();
    events.clear();
    animator.update(1.0, &mut events).unwrap();
    assert_eq!(
        events.events().iter().map(|e| e.id).collect::<Vec<_>>(),
        vec![1]
    );
}

#[test]
fn events_must_lie_on_their_clip() {
    let skeleton = Arc::new(Skeleton::flat(1));
    let mut tree = BlendTree::new(skeleton);
    let a = tree.clip(still_x(0.0, 1.0)).unwrap();
    let blend = tree.blend(&[(a, Weight::Constant(1.0))]).unwrap();
    assert_eq!(tree.add_event(a, 1.5, 1).unwrap_err(), AnimError::EventTime);
    assert_eq!(
        tree.add_event(a, -0.1, 1).unwrap_err(),
        AnimError::EventTime
    );
    assert_eq!(
        tree.add_event(a, f32::NAN, 1).unwrap_err(),
        AnimError::EventTime
    );
    assert_eq!(
        tree.add_event(blend, 0.5, 1).unwrap_err(),
        AnimError::UnknownNode { node: 1 }
    );
    let mut animator = marked(1.0, &[], true);
    assert_eq!(
        animator.update(-1.0, &mut NoEvents).unwrap_err(),
        AnimError::BadStep
    );
    assert_eq!(
        animator.update(f32::NAN, &mut NoEvents).unwrap_err(),
        AnimError::BadStep
    );
}
