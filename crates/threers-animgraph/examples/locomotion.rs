//! A character breaks from standing into a walk and a run and stops again: a
//! blend space by speed, a cross-fade in and out of it, root motion that says
//! how far it got, and a footstep for every foot put down.
//!
//! cargo run -p threers-animgraph --example locomotion

use std::sync::Arc;
use threers_animgraph::{
    AnimError, Animator, BlendTree, ClipSource, Condition, EventBuffer, FloatTest, Key,
    KeyframeClip, Layer, Params, RootMotion, Skeleton, State, StateMachine, Transform, Transition,
};
use threers_math::Vector3;

const HIP: usize = 0;
const LEFT: u32 = 0;
const RIGHT: u32 = 1;

/// The hip goes `stride` forward along z in `seconds`, bobbing `bob`.
fn gait(stride: f32, seconds: f32, bob: f32) -> Result<Arc<dyn ClipSource>, AnimError> {
    let keys = (0..=8)
        .map(|i| {
            let t = i as f32 / 8.0;
            let y = 1.0 + bob * (t * std::f32::consts::TAU * 2.0).sin();
            let at = Vector3::new(0.0, y, stride * t);
            Key::new(t * seconds, Transform::from_translation(at))
        })
        .collect();
    Ok(Arc::new(
        KeyframeClip::new(1, seconds)?.with_track(HIP, keys)?,
    ))
}

fn main() -> Result<(), AnimError> {
    let skeleton = Arc::new(Skeleton::flat(1));
    let mut params = Params::new();
    let speed = params.add_float("speed", 0.0)?;

    // Walk and run in one tree, blended by the speed asked for. The clips stay
    // in step, though a stride of one takes longer than of the other.
    let mut gaits = BlendTree::new(skeleton.clone());
    let walk = gaits.clip(gait(1.4, 1.0, 0.02)?)?;
    let run = gaits.clip(gait(3.0, 0.6, 0.06)?)?;
    for (clip, seconds) in [(walk, 1.0), (run, 0.6)] {
        gaits.add_event(clip, 0.1 * seconds, LEFT)?;
        gaits.add_event(clip, 0.6 * seconds, RIGHT)?;
    }
    // At the speeds the two clips were made for, in units a second.
    let blend = gaits.blend_1d(speed, &[(1.4, walk), (5.0, run)])?;
    gaits.set_root(blend)?;

    let mut machine = StateMachine::new();
    let standing = BlendTree::from_clip(skeleton.clone(), gait(0.0, 2.0, 0.005)?)?;
    let idle = machine.add_state(State::new("idle", standing));
    let moving = machine.add_state(State::new("moving", gaits));
    let faster = Condition::Float(speed, FloatTest::Greater, 0.5);
    let slower = Condition::Float(speed, FloatTest::Less, 0.3);
    machine.add_transition(Transition::between(idle, moving).when(faster).fade(0.25))?;
    machine.add_transition(Transition::between(moving, idle).when(slower).fade(0.4))?;

    let mut animator = Animator::new(skeleton, params);
    animator.add_layer(Layer::new(machine))?;
    animator.set_root_motion(Some(RootMotion::planar(HIP)))?;

    let dt = 1.0 / 60.0;
    let mut steps = EventBuffer::new(16);
    let (mut travelled, mut since, mut feet) = (0.0, 0.0, String::new());
    println!("  time  wanted  actual  state                 footsteps");
    for frame in 1..=480 {
        let time = frame as f32 * dt;
        // Stand, speed up to a run over three seconds, hold it, stop.
        let wanted = match time {
            t if t < 1.0 => 0.0,
            t if t < 4.0 => (t - 1.0) / 3.0 * 5.0,
            t if t < 6.5 => 5.0,
            _ => 0.0,
        };
        animator.params_mut().set_float(speed, wanted)?;
        steps.clear();
        animator.update(dt, &mut steps)?;
        travelled += animator.root_step().translation.z;
        // Both gaits report their feet, each with its weight in the blend: one
        // sound a step is the heavier one's.
        for step in steps.events().iter().filter(|e| e.weight >= 0.5) {
            feet.push_str(if step.id == LEFT { " left" } else { " right" });
        }

        if frame % 30 == 0 {
            let machine = animator.machine(0)?;
            let mut state = machine
                .state_name(machine.current_state())
                .unwrap_or_default()
                .to_owned();
            if let Some(fade) = machine.fade_status() {
                state += &format!(" (fading, {:.0}%)", fade.weight * 100.0);
            }
            let actual = (travelled - since) / (30.0 * dt);
            println!("{time:>5.1}s {wanted:>7.2} {actual:>7.2}  {state:<21}{feet}");
            since = travelled;
            feet.clear();
        }
    }
    println!("\nroot motion carried it {travelled:.1} units; the hip itself never left the spot:");
    println!("{:?}", animator.pose().joints()[HIP].translation);
    Ok(())
}
