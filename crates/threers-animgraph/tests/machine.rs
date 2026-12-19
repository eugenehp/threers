//! State machines: what fires, when, and with what fade weight.
//!
//! Every state here holds one joint still at its own x (10 for "a", 20 for
//! "b", 30 for "c"...), so the x of the output pose is a direct reading of
//! the fade weights: 12.5 is a quarter of the way from a to b.

mod common;
use common::*;
use std::sync::Arc;
use threers_animgraph::*;
use threers_math::easing::Easing;

fn state(skeleton: &Arc<Skeleton>, name: &str, x: f32, lap: f32) -> State {
    State::new(
        name,
        BlendTree::from_clip(skeleton.clone(), still_x(x, lap)).unwrap(),
    )
}

fn x_of(animator: &Animator) -> f32 {
    animator.pose().joints()[0].translation.x
}

fn run(animator: &mut Animator, seconds: f32, dt: f32) {
    let steps = (seconds / dt).round() as usize;
    for _ in 0..steps {
        animator.update(dt, &mut NoEvents).unwrap();
    }
}

fn skeleton() -> Arc<Skeleton> {
    Arc::new(Skeleton::flat(1))
}

#[test]
fn a_condition_starts_a_fade_with_the_curve_as_its_weight() {
    for curve in [
        Easing::Linear,
        Easing::QuadIn,
        Easing::CubicOut,
        Easing::SineInOut,
    ] {
        let sk = skeleton();
        let mut params = Params::new();
        let go = params.add_bool("go", false).unwrap();
        let mut m = StateMachine::new();
        let a = m.add_state(state(&sk, "a", 10.0, 1.0));
        let b = m.add_state(state(&sk, "b", 20.0, 1.0));
        let t = m
            .add_transition(
                Transition::between(a, b)
                    .when(Condition::Bool(go, true))
                    .fade(0.4)
                    .curve(curve),
            )
            .unwrap();
        let mut animator = Animator::new(sk, params);
        animator.add_layer(Layer::new(m)).unwrap();

        run(&mut animator, 1.0, 0.1);
        assert_eq!(x_of(&animator), 10.0);
        assert_eq!(animator.machine(0).unwrap().current_state(), a);
        assert_eq!(animator.machine(0).unwrap().fade_status(), None);

        animator.params_mut().set_bool(go, true).unwrap();
        // The fade starts at the instant of the update that sees the
        // condition, so after 0.1 s it is a quarter done, and so on.
        for (step, progress) in [0.25f32, 0.5, 0.75].into_iter().enumerate() {
            animator.update(0.1, &mut NoEvents).unwrap();
            let w = curve.apply(progress);
            let status = animator.machine(0).unwrap().fade_status().unwrap();
            assert_eq!((status.transition, status.from, status.to), (t, Some(a), b));
            assert!((status.progress - progress).abs() < 1e-6, "step {step}");
            assert!((status.weight - w).abs() < 1e-6);
            assert!(
                (x_of(&animator) - (10.0 + 10.0 * w)).abs() < 1e-4,
                "{curve:?} step {step}"
            );
            assert_eq!(animator.machine(0).unwrap().current_state(), a);
        }
        animator.update(0.1, &mut NoEvents).unwrap();
        assert_eq!(x_of(&animator), 20.0);
        assert_eq!(animator.machine(0).unwrap().current_state(), b);
        assert_eq!(animator.machine(0).unwrap().fade_status(), None);
    }
}

/// a (1 s laps) leaves at 0.75 of a lap for b over 0.5 s; b (2 s laps)
/// leaves at 0.375 of a lap, 0.75 s after it was entered, for c over 1 s.
/// So: fade a to b from 0.75 to 1.25, all b until 1.5, fade b to c from 1.5
/// to 2.5.
fn relay() -> (Animator, [StateId; 3]) {
    let sk = skeleton();
    let mut m = StateMachine::new();
    let a = m.add_state(state(&sk, "a", 10.0, 1.0));
    let b = m.add_state(state(&sk, "b", 20.0, 2.0));
    let c = m.add_state(state(&sk, "c", 30.0, 1.0));
    m.add_transition(Transition::between(a, b).exit_time(0.75).fade(0.5))
        .unwrap();
    m.add_transition(Transition::between(b, c).exit_time(0.375).fade(1.0))
        .unwrap();
    let mut animator = Animator::new(sk, Params::new());
    animator.add_layer(Layer::new(m)).unwrap();
    (animator, [a, b, c])
}

/// The x the relay shows at a time, from the schedule above.
fn relay_x(t: f32) -> f32 {
    if t <= 0.75 {
        10.0
    } else if t <= 1.25 {
        10.0 + 10.0 * (t - 0.75) / 0.5
    } else if t <= 1.5 {
        20.0
    } else if t <= 2.5 {
        20.0 + 10.0 * (t - 1.5)
    } else {
        30.0
    }
}

#[test]
fn exit_times_fire_in_order_at_their_instants_whatever_the_step() {
    // Sampled at every step of several step sizes.
    for dt in [0.01f32, 0.05, 0.125, 0.3, 0.7] {
        let (mut animator, [a, b, c]) = relay();
        let mut time = 0.0f64;
        let mut seen = vec![a];
        while time < 3.0 {
            animator.update(dt, &mut NoEvents).unwrap();
            time += dt as f64;
            let expected = relay_x(time as f32);
            assert!(
                (x_of(&animator) - expected).abs() < 2e-4,
                "dt {dt} at {time}: {} vs {expected}",
                x_of(&animator)
            );
            let now = animator.machine(0).unwrap().current_state();
            if seen.last() != Some(&now) {
                seen.push(now);
            }
        }
        assert_eq!(seen, vec![a, b, c], "dt {dt}");
    }
    // Reached in one step: both transitions fire inside it, in order, and
    // the time left over is spent where it belongs.
    for t in [0.5f32, 1.0, 1.25, 1.4, 1.75, 2.0, 9.0] {
        let (mut animator, [_, b, c]) = relay();
        animator.update(t, &mut NoEvents).unwrap();
        assert!(
            (x_of(&animator) - relay_x(t)).abs() < 1e-4,
            "one step of {t}"
        );
        let m = animator.machine(0).unwrap();
        if t == 1.75 {
            // A quarter of a second into b's fade to c; b's clock has run
            // 1 s of its 2 s lap, c's a quarter of its own.
            let status = m.fade_status().unwrap();
            assert_eq!((status.from, status.to), (Some(b), c));
            assert!((status.weight - 0.25).abs() < 1e-6);
            assert!((m.laps(b) - 0.5).abs() < 1e-9);
            assert!((m.laps(c) - 0.25).abs() < 1e-9);
        }
        if t == 9.0 {
            assert_eq!(m.current_state(), c);
            assert!((m.laps(c) - (9.0 - 1.5)).abs() < 1e-6);
        }
    }
}

#[test]
fn exit_time_on_a_looping_state_comes_round_every_lap() {
    let sk = skeleton();
    let mut params = Params::new();
    let go = params.add_bool("go", false).unwrap();
    let mut m = StateMachine::new();
    let a = m.add_state(state(&sk, "a", 10.0, 1.0));
    let b = m.add_state(state(&sk, "b", 20.0, 1.0));
    m.add_transition(
        Transition::between(a, b)
            .when(Condition::Bool(go, true))
            .exit_time(0.5)
            .fade(0.2),
    )
    .unwrap();
    let mut animator = Animator::new(sk, params);
    animator.add_layer(Layer::new(m)).unwrap();
    // The condition is false as 0.5, 1.5 and 2.5 go by.
    run(&mut animator, 2.75, 0.25);
    assert_eq!(x_of(&animator), 10.0);
    animator.params_mut().set_bool(go, true).unwrap();
    // Now it holds, and the next time round is 3.5: nothing until then.
    animator.update(0.5, &mut NoEvents).unwrap();
    assert_eq!(x_of(&animator), 10.0);
    animator.update(0.35, &mut NoEvents).unwrap(); // 3.6: half way through the fade
    assert!((x_of(&animator) - 15.0).abs() < 1e-4);
    animator.update(0.2, &mut NoEvents).unwrap();
    assert_eq!(animator.machine(0).unwrap().current_state(), b);
}

#[test]
fn a_state_that_does_not_loop_can_leave_when_it_has_played_out() {
    let sk = skeleton();
    let mut m = StateMachine::new();
    let a = m.add_state(state(&sk, "a", 10.0, 0.5).looping(false));
    let b = m.add_state(state(&sk, "b", 20.0, 1.0));
    m.add_transition(Transition::between(a, b).exit_time(1.0))
        .unwrap();
    let mut animator = Animator::new(sk, Params::new());
    animator.add_layer(Layer::new(m)).unwrap();
    animator.update(0.49, &mut NoEvents).unwrap();
    assert_eq!(animator.machine(0).unwrap().current_state(), a);
    animator.update(0.02, &mut NoEvents).unwrap();
    // An instant transition: b at once, with the 0.01 s left over on its clock.
    assert_eq!(animator.machine(0).unwrap().current_state(), b);
    assert_eq!(x_of(&animator), 20.0);
    assert!((animator.machine(0).unwrap().laps(b) - 0.01).abs() < 1e-6);
}

#[test]
fn triggers_fire_once_and_come_down() {
    let sk = skeleton();
    let mut params = Params::new();
    let hit = params.add_trigger("hit").unwrap();
    let mut m = StateMachine::new();
    let a = m.add_state(state(&sk, "a", 10.0, 1.0));
    let b = m.add_state(state(&sk, "b", 20.0, 1.0));
    m.add_transition(Transition::between(a, b).when(Condition::Trigger(hit)))
        .unwrap();
    m.add_transition(Transition::between(b, a).when(Condition::Trigger(hit)))
        .unwrap();
    let mut animator = Animator::new(sk, params);
    animator.add_layer(Layer::new(m)).unwrap();
    animator.params_mut().set_trigger(hit).unwrap();
    assert!(animator.params().bool(hit));
    animator.update(0.1, &mut NoEvents).unwrap();
    // One pull of the trigger is one transition: a to b, and not back again.
    assert_eq!(animator.machine(0).unwrap().current_state(), b);
    assert!(!animator.params().bool(hit));
    animator.update(0.1, &mut NoEvents).unwrap();
    assert_eq!(animator.machine(0).unwrap().current_state(), b);
    animator.params_mut().set_trigger(hit).unwrap();
    animator.update(0.0, &mut NoEvents).unwrap();
    assert_eq!(animator.machine(0).unwrap().current_state(), a);
}

#[test]
fn typed_conditions() {
    let sk = skeleton();
    let mut params = Params::new();
    let speed = params.add_float("speed", 0.0).unwrap();
    let ammo = params.add_int("ammo", 3).unwrap();
    let mut m = StateMachine::new();
    let a = m.add_state(state(&sk, "a", 10.0, 1.0));
    let b = m.add_state(state(&sk, "b", 20.0, 1.0));
    let c = m.add_state(state(&sk, "c", 30.0, 1.0));
    // Both conditions of a transition must hold.
    m.add_transition(
        Transition::between(a, b)
            .when(Condition::Float(speed, FloatTest::Greater, 0.5))
            .when(Condition::Int(ammo, IntTest::NotEqual, 0)),
    )
    .unwrap();
    m.add_transition(Transition::between(a, c).when(Condition::Int(ammo, IntTest::Equal, 0)))
        .unwrap();
    m.add_transition(Transition::between(b, a).when(Condition::Float(speed, FloatTest::Less, 0.1)))
        .unwrap();
    m.add_transition(Transition::between(c, a).when(Condition::Int(ammo, IntTest::Greater, 5)))
        .unwrap();
    let mut animator = Animator::new(sk, params);
    animator.add_layer(Layer::new(m)).unwrap();
    let at = |animator: &mut Animator, s: f32, n: i32| {
        animator.params_mut().set_float(speed, s).unwrap();
        animator.params_mut().set_int(ammo, n).unwrap();
        animator.update(0.1, &mut NoEvents).unwrap();
        animator.machine(0).unwrap().current_state()
    };
    assert_eq!(at(&mut animator, 0.5, 3), a); // not strictly greater
    assert_eq!(at(&mut animator, 0.6, 3), b);
    assert_eq!(at(&mut animator, 0.3, 3), b);
    assert_eq!(at(&mut animator, 0.0, 3), a);
    assert_eq!(at(&mut animator, 0.0, 0), c);
    assert_eq!(at(&mut animator, 0.0, 5), c);
    assert_eq!(at(&mut animator, 0.0, 6), a);
    assert_eq!(at(&mut animator, 0.9, 6), b);
}

/// locomotion { idle, walk } and combat { aim, fire } as sub machines, a
/// "hit" state on top.
#[test]
fn sub_machines_and_any_state_transitions() {
    let sk = skeleton();
    let mut params = Params::new();
    let moving = params.add_bool("moving", false).unwrap();
    let armed = params.add_bool("armed", false).unwrap();
    let hit = params.add_trigger("hit").unwrap();
    let mut m = StateMachine::new();
    let locomotion = m.add_machine(StateMachine::ROOT).unwrap();
    let combat = m.add_machine(StateMachine::ROOT).unwrap();
    let idle = m
        .add_state_in(locomotion, state(&sk, "idle", 10.0, 1.0))
        .unwrap();
    let walk = m
        .add_state_in(locomotion, state(&sk, "walk", 20.0, 1.0))
        .unwrap();
    let _fire = m
        .add_state_in(combat, state(&sk, "fire", 40.0, 1.0))
        .unwrap();
    let aim = m
        .add_state_in(combat, state(&sk, "aim", 30.0, 1.0))
        .unwrap();
    let stagger = m.add_state(state(&sk, "stagger", 50.0, 0.5).looping(false));
    // Combat is entered at "aim", though "fire" was added first.
    m.set_entry(combat, Target::State(aim)).unwrap();
    m.add_transition(Transition::between(idle, walk).when(Condition::Bool(moving, true)))
        .unwrap();
    m.add_transition(Transition::between(walk, idle).when(Condition::Bool(moving, false)))
        .unwrap();
    // From anywhere in locomotion into combat, and back.
    m.add_transition(
        Transition::new(Source::Machine(locomotion), Target::Machine(combat))
            .when(Condition::Bool(armed, true)),
    )
    .unwrap();
    m.add_transition(
        Transition::new(Source::Machine(combat), Target::Machine(locomotion))
            .when(Condition::Bool(armed, false)),
    )
    .unwrap();
    // From any state at all, a hit staggers; then back to locomotion.
    m.add_transition(
        Transition::new(Source::Machine(StateMachine::ROOT), Target::State(stagger))
            .when(Condition::Trigger(hit)),
    )
    .unwrap();
    m.add_transition(
        Transition::new(Source::State(stagger), Target::Machine(locomotion)).exit_time(1.0),
    )
    .unwrap();
    assert_eq!(m.state_name(walk), Some("walk"));
    let mut animator = Animator::new(sk, params);
    animator.add_layer(Layer::new(m)).unwrap();
    let step = |animator: &mut Animator| {
        animator.update(0.1, &mut NoEvents).unwrap();
        animator.machine(0).unwrap().current_state()
    };
    // The top machine's entry is its first member, locomotion, whose entry
    // is idle.
    assert_eq!(step(&mut animator), idle);
    animator.params_mut().set_bool(moving, true).unwrap();
    assert_eq!(step(&mut animator), walk);
    // The group's transition fires from walk, a state that has none of its
    // own to combat, and lands on combat's entry.
    animator.params_mut().set_bool(armed, true).unwrap();
    assert_eq!(step(&mut animator), aim);
    assert_eq!(step(&mut animator), aim);
    // Any state: from inside combat.
    animator.params_mut().set_trigger(hit).unwrap();
    assert_eq!(step(&mut animator), stagger);
    // A second hit while staggering does not restart the stagger (an
    // any-state transition does not target the state it is in unless told
    // it may), and the trigger stays up.
    animator.params_mut().set_trigger(hit).unwrap();
    assert_eq!(step(&mut animator), stagger);
    assert!((animator.machine(0).unwrap().laps(stagger) - 0.4).abs() < 1e-6);
    assert!(animator.params().bool(hit));
    animator.params_mut().reset_trigger(hit).unwrap();
    // The stagger plays out at 0.5 s and goes to locomotion's entry, idle,
    // from where "moving" and then "armed" carry it on within the same
    // instant: walk, then aim.
    run(&mut animator, 0.2, 0.1);
    assert_eq!(animator.machine(0).unwrap().current_state(), stagger);
    assert_eq!(step(&mut animator), aim);
    animator.params_mut().set_bool(armed, false).unwrap();
    animator.params_mut().set_bool(moving, false).unwrap();
    assert_eq!(step(&mut animator), idle);
}

#[test]
fn priority_is_outermost_source_first_then_order_added() {
    let sk = skeleton();
    let build = |outer: bool| {
        let mut params = Params::new();
        let go = params.add_bool("go", true).unwrap();
        let mut m = StateMachine::new();
        let a = m.add_state(state(&sk, "a", 10.0, 1.0));
        let b = m.add_state(state(&sk, "b", 20.0, 1.0));
        let c = m.add_state(state(&sk, "c", 30.0, 1.0));
        let d = m.add_state(state(&sk, "d", 40.0, 1.0));
        m.add_transition(
            Transition::between(a, b)
                .when(Condition::Bool(go, true))
                .fade(1.0),
        )
        .unwrap();
        m.add_transition(
            Transition::between(a, c)
                .when(Condition::Bool(go, true))
                .fade(1.0),
        )
        .unwrap();
        if outer {
            m.add_transition(
                Transition::new(Source::Machine(StateMachine::ROOT), Target::State(d))
                    .when(Condition::Bool(go, true))
                    .fade(1.0),
            )
            .unwrap();
        }
        let mut animator = Animator::new(sk.clone(), params);
        animator.add_layer(Layer::new(m)).unwrap();
        animator.update(0.1, &mut NoEvents).unwrap();
        (
            animator.machine(0).unwrap().fade_status().unwrap().to,
            [b, d],
        )
    };
    let (to, [b, _]) = build(false);
    assert_eq!(to, b);
    let (to, [_, d]) = build(true);
    assert_eq!(to, d);
}

/// a fades to b over 1 s; half way, a trigger asks for c.
fn interrupted(rule: Interruption) -> (Animator, [StateId; 3]) {
    let sk = skeleton();
    let mut params = Params::new();
    let go = params.add_trigger("go").unwrap();
    let cut = params.add_trigger("cut").unwrap();
    let mut m = StateMachine::new();
    let a = m.add_state(state(&sk, "a", 10.0, 1.0));
    let b = m.add_state(state(&sk, "b", 20.0, 1.0));
    let c = m.add_state(state(&sk, "c", 30.0, 1.0));
    m.add_transition(
        Transition::between(a, b)
            .when(Condition::Trigger(go))
            .fade(1.0)
            .interruption(rule),
    )
    .unwrap();
    m.add_transition(
        Transition::between(a, c)
            .when(Condition::Trigger(cut))
            .fade(0.5),
    )
    .unwrap();
    let mut animator = Animator::new(sk, params);
    animator.add_layer(Layer::new(m)).unwrap();
    animator.params_mut().set_trigger(go).unwrap();
    animator.update(0.5, &mut NoEvents).unwrap();
    assert!((x_of(&animator) - 15.0).abs() < 1e-5);
    animator.params_mut().set_trigger(cut).unwrap();
    (animator, [a, b, c])
}

#[test]
fn interruption_fades_on_from_the_frozen_blend() {
    // Allowed: the half-done blend (x = 15) is frozen and fades to c.
    for rule in [Interruption::Source, Interruption::SourceThenDestination] {
        let (mut animator, [_, _, c]) = interrupted(rule);
        animator.update(0.25, &mut NoEvents).unwrap();
        let status = animator.machine(0).unwrap().fade_status().unwrap();
        assert_eq!((status.from, status.to), (None, c));
        assert!((status.weight - 0.5).abs() < 1e-6);
        assert!((x_of(&animator) - 22.5).abs() < 1e-4, "{rule:?}");
        animator.update(0.25, &mut NoEvents).unwrap();
        assert_eq!(x_of(&animator), 30.0);
        assert_eq!(animator.machine(0).unwrap().current_state(), c);
    }
    // Not allowed: the fade to b runs on, and b has no way to c.
    for rule in [Interruption::None, Interruption::Destination] {
        let (mut animator, [_, b, _]) = interrupted(rule);
        animator.update(0.25, &mut NoEvents).unwrap();
        assert!((x_of(&animator) - 17.5).abs() < 1e-4, "{rule:?}");
        animator.update(0.5, &mut NoEvents).unwrap();
        assert_eq!(animator.machine(0).unwrap().current_state(), b);
        assert_eq!(x_of(&animator), 20.0);
    }
}

#[test]
fn a_fade_can_be_cut_from_the_state_being_entered() {
    for rule in [
        Interruption::Destination,
        Interruption::DestinationThenSource,
    ] {
        let sk = skeleton();
        let mut params = Params::new();
        let cut = params.add_trigger("cut").unwrap();
        let mut m = StateMachine::new();
        let a = m.add_state(state(&sk, "a", 10.0, 1.0));
        let b = m.add_state(state(&sk, "b", 20.0, 1.0));
        let c = m.add_state(state(&sk, "c", 30.0, 1.0));
        m.add_transition(Transition::between(a, b).fade(1.0).interruption(rule))
            .unwrap();
        m.add_transition(
            Transition::between(b, c)
                .when(Condition::Trigger(cut))
                .fade(1.0),
        )
        .unwrap();
        let mut animator = Animator::new(sk, params);
        animator.add_layer(Layer::new(m)).unwrap();
        animator.update(0.25, &mut NoEvents).unwrap();
        assert!((x_of(&animator) - 12.5).abs() < 1e-5);
        // b is a quarter faded in when its own transition to c fires: the
        // blend at 12.5 is frozen and fades to 30 over a second.
        animator.params_mut().set_trigger(cut).unwrap();
        animator.update(0.5, &mut NoEvents).unwrap();
        assert!((x_of(&animator) - 21.25).abs() < 1e-4, "{rule:?}");
        assert_eq!(animator.machine(0).unwrap().fade_status().unwrap().to, c);
        animator.update(0.5, &mut NoEvents).unwrap();
        assert_eq!(animator.machine(0).unwrap().current_state(), c);
    }
}

#[test]
fn an_any_state_transition_may_restart_its_own_state_when_told_so() {
    let sk = skeleton();
    let mut params = Params::new();
    let hit = params.add_trigger("hit").unwrap();
    let mut m = StateMachine::new();
    let _idle = m.add_state(state(&sk, "idle", 10.0, 1.0));
    let stagger = m.add_state(state(&sk, "stagger", 20.0, 1.0));
    m.add_transition(
        Transition::new(Source::Machine(StateMachine::ROOT), Target::State(stagger))
            .when(Condition::Trigger(hit))
            .can_target_self(true),
    )
    .unwrap();
    let mut animator = Animator::new(sk, params);
    animator.add_layer(Layer::new(m)).unwrap();
    animator.params_mut().set_trigger(hit).unwrap();
    animator.update(0.75, &mut NoEvents).unwrap();
    assert!((animator.machine(0).unwrap().laps(stagger) - 0.75).abs() < 1e-9);
    animator.params_mut().set_trigger(hit).unwrap();
    animator.update(0.25, &mut NoEvents).unwrap();
    // Restarted: its clock went back to zero before the quarter second.
    assert_eq!(animator.machine(0).unwrap().current_state(), stagger);
    assert!((animator.machine(0).unwrap().laps(stagger) - 0.25).abs() < 1e-9);
}

#[test]
fn a_state_that_does_not_loop_holds_its_last_pose() {
    let sk = skeleton();
    let slide = fn_clip(1, 1.0, |_, phase| at_x(8.0 * phase));
    let mut m = StateMachine::new();
    let a = m.add_state(
        State::new("a", BlendTree::from_clip(sk.clone(), slide).unwrap()).looping(false),
    );
    let mut animator = Animator::new(sk, Params::new());
    animator.add_layer(Layer::new(m)).unwrap();
    animator.update(0.5, &mut NoEvents).unwrap();
    assert!((x_of(&animator) - 4.0).abs() < 1e-6);
    animator.update(3.25, &mut NoEvents).unwrap();
    assert_eq!(x_of(&animator), 8.0);
    // The clock goes on counting all the same.
    assert!((animator.machine(0).unwrap().laps(a) - 3.75).abs() < 1e-9);
}

#[test]
fn a_state_can_fade_to_itself() {
    // One joint sliding from 0 to 8 over a 1 s lap; a trigger restarts it
    // with a 0.5 s fade from wherever it was.
    let sk = skeleton();
    let mut params = Params::new();
    let again = params.add_trigger("again").unwrap();
    let slide = fn_clip(1, 1.0, |_, phase| at_x(8.0 * phase));
    let mut m = StateMachine::new();
    let a = m.add_state(State::new(
        "a",
        BlendTree::from_clip(sk.clone(), slide).unwrap(),
    ));
    m.add_transition(
        Transition::between(a, a)
            .when(Condition::Trigger(again))
            .fade(0.5),
    )
    .unwrap();
    let mut animator = Animator::new(sk, params);
    animator.add_layer(Layer::new(m)).unwrap();
    animator.update(0.75, &mut NoEvents).unwrap();
    assert!((x_of(&animator) - 6.0).abs() < 1e-5);
    animator.params_mut().set_trigger(again).unwrap();
    animator.update(0.25, &mut NoEvents).unwrap();
    // Half of the frozen 6, half of the restarted clip at 0.25 s (x = 2).
    assert!((x_of(&animator) - 4.0).abs() < 1e-5);
    animator.update(0.25, &mut NoEvents).unwrap();
    assert!((x_of(&animator) - 4.0).abs() < 1e-5); // all of the clip at 0.5 s
    assert_eq!(animator.machine(0).unwrap().fade_status(), None);
}

#[test]
fn offsets_fade_lengths_in_laps_and_speed() {
    let sk = skeleton();
    let mut params = Params::new();
    let rate = params.add_float("rate", 2.0).unwrap();
    let mut m = StateMachine::new();
    // a's lap is 2 s, played at double speed: 1 s a lap.
    let a = m.add_state(state(&sk, "a", 10.0, 2.0).speed(Weight::Param(rate)));
    let b = m.add_state(state(&sk, "b", 20.0, 4.0));
    // Leave half way round, fading over a quarter of a's lap as it is
    // playing (0.25 s), and enter b a quarter of the way round its own.
    m.add_transition(
        Transition::between(a, b)
            .exit_time(0.5)
            .fade_time(FadeTime::SourceLaps(0.25))
            .offset(0.25),
    )
    .unwrap();
    let mut animator = Animator::new(sk, params);
    animator.add_layer(Layer::new(m)).unwrap();
    animator.update(0.625, &mut NoEvents).unwrap();
    let machine = animator.machine(0).unwrap();
    assert!((machine.fade_status().unwrap().weight - 0.5).abs() < 1e-6);
    assert!((x_of(&animator) - 15.0).abs() < 1e-4);
    assert!((machine.laps(a) - 0.625).abs() < 1e-9);
    assert!((machine.laps(b) - (0.25 + 0.125 / 4.0)).abs() < 1e-9);
    // A speed of zero stops the clock; below zero is read as zero.
    animator.update(1.0, &mut NoEvents).unwrap();
    animator.params_mut().set_float(rate, -3.0).unwrap();
    assert_eq!(animator.machine(0).unwrap().current_state(), b);
}

#[test]
fn chasing_instant_transitions_stop() {
    let sk = skeleton();
    let mut m = StateMachine::new();
    let a = m.add_state(state(&sk, "a", 10.0, 1.0));
    let b = m.add_state(state(&sk, "b", 20.0, 1.0));
    m.add_transition(Transition::between(a, b)).unwrap();
    m.add_transition(Transition::between(b, a)).unwrap();
    let mut animator = Animator::new(sk, Params::new());
    animator.add_layer(Layer::new(m)).unwrap();
    // Returns, and has moved time on in one of the two.
    animator.update(1.0, &mut NoEvents).unwrap();
    let machine = animator.machine(0).unwrap();
    assert!((machine.laps(machine.current_state()) - 1.0).abs() < 1e-9);
}

#[test]
fn a_machine_is_checked_when_it_becomes_a_layer() {
    let sk = skeleton();
    let mut params = Params::new();
    let flag = params.add_bool("flag", false).unwrap();
    let number = params.add_float("number", 0.0).unwrap();

    let mut animator = Animator::new(sk.clone(), params.clone());
    assert_eq!(
        animator
            .add_layer(Layer::new(StateMachine::new()))
            .unwrap_err(),
        AnimError::NoEntry { machine: 0 }
    );

    let mut m = StateMachine::new();
    let a = m.add_state(state(&sk, "a", 10.0, 1.0));
    assert_eq!(
        m.add_transition(Transition::between(a, StateId(9)))
            .unwrap_err(),
        AnimError::UnknownState { state: 9 }
    );
    assert_eq!(
        m.add_transition(Transition::between(a, a).fade(-1.0))
            .unwrap_err(),
        AnimError::BadDuration
    );
    assert!(m
        .add_transition(Transition::between(a, a).exit_time(f32::NAN))
        .is_err());
    assert_eq!(
        m.add_machine(MachineId(4)).unwrap_err(),
        AnimError::UnknownMachine { machine: 4 }
    );
    let sub = m.add_machine(StateMachine::ROOT).unwrap();
    // An entry has to be directly inside the machine it is the entry of.
    assert_eq!(
        m.set_entry(sub, Target::State(a)).unwrap_err(),
        AnimError::EntryOutside { machine: sub.0 }
    );
    // A transition into a sub machine with nothing in it has nowhere to land.
    let mut broken = m.clone();
    broken
        .add_transition(Transition::new(Source::State(a), Target::Machine(sub)))
        .unwrap();
    assert_eq!(
        animator.add_layer(Layer::new(broken)).unwrap_err(),
        AnimError::NoEntry { machine: sub.0 }
    );
    // A condition that reads a parameter as the wrong type.
    let mut wrong = m.clone();
    wrong
        .add_transition(Transition::between(a, a).when(Condition::Trigger(flag)))
        .unwrap();
    assert_eq!(
        animator.add_layer(Layer::new(wrong)).unwrap_err(),
        AnimError::ParamType {
            id: flag,
            expected: ParamKind::Trigger,
            found: ParamKind::Bool
        }
    );
    let mut wrong = m.clone();
    wrong
        .add_transition(Transition::between(a, a).when(Condition::Bool(number, true)))
        .unwrap();
    assert!(animator.add_layer(Layer::new(wrong)).is_err());
    // A tree over a different skeleton.
    let mut other = StateMachine::new();
    other.add_state(state(&Arc::new(Skeleton::flat(1)), "a", 0.0, 1.0));
    let mut two = Animator::new(Arc::new(Skeleton::flat(2)), Params::new());
    assert_eq!(
        two.add_layer(Layer::new(other)).unwrap_err(),
        AnimError::JointCount {
            expected: 2,
            found: 1
        }
    );
    assert_eq!(
        animator.machine(3).unwrap_err(),
        AnimError::UnknownLayer { layer: 3 }
    );
    // Parameters keep their types.
    assert!(animator.params_mut().set_float(flag, 1.0).is_err());
    assert!(animator
        .params_mut()
        .set_float(number, f32::INFINITY)
        .is_err());
    assert_eq!(
        params.add_bool("flag", true).unwrap_err(),
        AnimError::DuplicateParam { existing: flag }
    );
}
