# threers-animgraph

Animation state machines and blend trees for threers: 1D and 2D blend spaces,
transitions, layers and events over sampled poses. It knows nothing of
meshes or renderers: clips go in, a pose per update comes out.

```rust
use std::sync::Arc;
use threers_animgraph::*;
use threers_math::Vector3;

// One joint that slides along x: 0 to 1 in the "walk" clip, 0 to 4 in "run".
let slide = |to: f32, seconds: f32| -> Result<Arc<dyn ClipSource>, AnimError> {
    let at = |x: f32| Transform::from_translation(Vector3::new(x, 0.0, 0.0));
    let keys = vec![Key::new(0.0, at(0.0)), Key::new(seconds, at(to))];
    Ok(Arc::new(KeyframeClip::new(1, seconds)?.with_track(0, keys)?))
};
let skeleton = Arc::new(Skeleton::flat(1));
let mut params = Params::new();
let running = params.add_bool("running", false)?;

let mut machine = StateMachine::new();
let walk = machine.add_state(State::new(
    "walk",
    BlendTree::from_clip(skeleton.clone(), slide(1.0, 1.0)?)?,
));
let run = machine.add_state(State::new(
    "run",
    BlendTree::from_clip(skeleton.clone(), slide(4.0, 1.0)?)?,
));
// Cross-fade to the run over half a second once "running" is set.
machine.add_transition(
    Transition::between(walk, run).when(Condition::Bool(running, true)).fade(0.5),
)?;

let mut animator = Animator::new(skeleton, params);
animator.add_layer(Layer::new(machine))?;

animator.update(0.25, &mut NoEvents)?;
assert!((animator.pose().joints()[0].translation.x - 0.25).abs() < 1e-6);

// The transition fires at the start of the next update. A quarter of a
// second later the fade is half done: half of the walk at 0.5 s (x = 0.5)
// and half of the run at 0.25 s (x = 1.0).
animator.params_mut().set_bool(running, true)?;
animator.update(0.25, &mut NoEvents)?;
assert!((animator.pose().joints()[0].translation.x - 0.75).abs() < 1e-6);
assert_eq!(animator.machine(0)?.fade_status().map(|f| f.weight), Some(0.5));
# Ok::<(), AnimError>(())
```

Blend trees keep all their clips in step, as fractions of their own lengths,
so a walk and a run of different lengths put their feet down together.
Updates are cut at the instants things happen (an exit time reached, a fade
ending), so the result does not depend on the frame rate, and clip events
are reported exactly once per crossing however long the step. Graphs are
checked when they are built; after that an update allocates nothing.

## Example

`cargo run -p threers-animgraph --example locomotion` takes a character from standing to a run and back, with root motion and footsteps.
