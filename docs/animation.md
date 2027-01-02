# Animation

threers keeps the **three.js animation API** as the browser entry point
(`AnimationClip` / `AnimationMixer` / `AnimationAction` / `KeyframeTrack`) and
adds cinematic cameras plus general motion helpers on top — without requiring
apps to migrate off the classic surface.

## three.js surface (shim)

```js
const mixer = new THREE.AnimationMixer(scene);
const a = mixer.clipAction(idleClip).play();
const b = mixer.clipAction(runClip);
b.crossFadeFrom(a, 0.4);          // real fade, not a stub
b.setEffectiveWeight(1);
runClip.blendMode = THREE.AdditiveAnimationBlendMode;

// PropertyBinding resolves node.property, material.color, morphTargetInfluences[i]
mixer.update(dt);
```

Tracks may carry procedural modifiers:

```js
track.modifiers = [
  THREE.TrackModifier.noise({ amplitude: 0.02, frequency: 3 }),
  THREE.TrackModifier.cycles(),
];
```

## Motion primitives (additive)

| Need | Use |
|------|-----|
| A→B over a duration | `THREE.Tween` |
| Chase a moving target | `THREE.Spring` / `THREE.ObjectSpring` |
| Shared clock + markers | `THREE.Timeline` |
| Animated ↔ limp pose | `THREE.PoseBlend` |
| Cinematic camera | `THREE.CameraAnimator` / `ShotTimeline` |

```js
const tween = new THREE.Tween(from, to, 1.2).setEasing('cubicOut');
const lag = new THREE.ObjectSpring(follower, { frequency: 6 });
lag.setTarget(leader).update(dt);
```

Demo: [`web/examples/animation-demo.html`](../web/examples/animation-demo.html) ·
camera shots: [`web/examples/camera-shots.html`](../web/examples/camera-shots.html).

## Rust

![Three skinned tentacles swaying, cross-fading and curled](images/skinned_animation.jpg)

*`cargo run --release --example skinned_animation`: a rig built in code
(bones as scene nodes, every vertex weighted between two of them), a sway
clip, then `cross_fade` into a curl over 1.2 s.*

- Core mixer: `threers::animation` — weighted apply, fades, `cross_fade`,
  `TrackTarget::MorphWeight`, glTF `weights` channels.
- Companion crate: [`threers-animation`](../crates/threers-animation) — Tween,
  Spring, Timeline (markers + time remap), cinematic camera stack, optional
  `PhysicsBlend` (`--features physics`).

### Animation ↔ physics

`PhysicsBlend` / `RagdollBlend` crossfade kinematic animation into the solver
(and back) without a visible snap. Important rules:

1. Freeze the animated pose at limp time (a continuing clip must not yank the fade).
2. Inherit stride velocity when the kinematic body had none yet.
3. During a handover, **do not** call bare `world.sync_to_scene` — it overwrites
   the blended draw pose. Use `blend.apply_to_scene` + `sync_to_scene_where`.

```rust
let drawn = blend.update(dt, animated, &mut world);
blend.apply_to_scene(drawn, &world, &mut arena);
world.step(dt);
world.sync_to_scene_where(&mut arena, |id, _| !(id == body && blend.owns_scene_write()));
```

Demo: `cargo run -p threers-animation --example anim_physics_blend --features physics`

## Shaping and rigging

Tools for what is to be animated, in Rust and without a feature. Each module's
documentation has an example, and
`cargo run --release --example studio_tour --features render,brep-kernel,captions`
draws them in one picture.

| | |
|---|---|
| `warp::Puppet` | A picture cut out by its transparency and bent by pins. It stretches as little as it can; pins can also turn, scale, stiffen and put a part in front |
| `warp::MeshWarp` | The whole picture bent by a grid of points with tangents |
| `rigging::Rig::fit` | A skeleton of 22 joints with Mixamo's names for a figure that stands, arms out or by its sides, or sits. Arms that hang straight down may be sunk into the sides by up to half their thickness. With `FitOptions::fingers`, 52 joints with three for each finger; with `fists` too, a hand whose fingers are not found gets none, where the figure would be refused |
| `rigging::Rig::weigh` | Skin weights, for that skeleton or your own |
| `rigging::retarget` | One figure's clip on another, whose proportions, names and rest pose may differ; feet that stand stay put |
| `brush::Sculptor` | Draw, inflate, clay, smooth, flatten, pinch, crease, grab and mask, mirrored, with new triangles where a mesh stretches, and undo |
| `brush::WeightPainter`, `ColorPainter`, `Canvas` | Skin weights, vertex colours and a texture, painted where a pointer's ray meets the mesh |
| `fire::Fire` | Fuel, heat and soot on a grid: flames, smoke and explosions, drawn by the path tracer through `Fire::volume` |

```rust
let rig = Rig::fit(&figure, &FitOptions::default())?;
let rigged = rig.add_to(&mut scene, root, &figure, skin)?;
let (from, to) = (Bones::of(&mut scene, actor)?, Bones::of(&mut scene, root)?);
let walk = retarget(&walk, &from, &to, &match_names(&from, &to), &RetargetOptions::default())?;
```

What they do not do: `fit` needs a figure with two arms and two legs away from
its body, and finds no fingers, tail or wings. `Canvas` paints on a mesh that
has UVs and makes none. Fire runs on the processor, so a fine grid is for
rendering, not for a game.

## Four legs, and walking

`Rig::fit_quadruped(&geometry, &QuadrupedOptions::default())` fits a skeleton
to an animal standing on four legs: hips, spine, chest, neck and head, three
joints a leg, and a tail if it has one. It finds which way the animal faces
unless `front` says. `rig.walk_legs(Gait::Trot)` then names the legs and when
each steps, and `rigging::walk_clip` makes a walk cycle as an `AnimationClip`
that loops: feet are planted while they carry weight and lifted in an arc,
the body rises and sways with them. `Gait` is `Biped`, `Walk`, `Trot`, `Pace`
or `Gallop`; `WalkOptions` sets the stride, its time, the lift and the bounce.
`walk_pose` gives one moment of it, to drive by your own clock or speed.

## Rigs that move

What a rig needs once it has a skeleton and weights: rules between objects,
skin that bends well, and parts that follow on their own. In Rust, without a
feature; each module's documentation has an example.

| | |
|---|---|
| `rigging::Constraints` | Rules on any object of a scene, applied in order: `Point`, `Orient`, `Parent`, `Aim` (with an up direction or object), `Clamp`, `Distance`, `Spring`, `Path`, each with a weight |
| `Constraint::Limb` | A limb of two bones brought to a goal, its bend pointed at a pole object or kept in its own plane |
| `Constraint::Spline` | A chain laid along a line at its bones' lengths, with twist: spines, tails, tentacles |
| `SkinnedMesh::skinning` | `SkinningMode::DualQuaternion` on a mesh: skinning that keeps its volume through a twist, in both renderers' vertex stage, the raycaster and the path tracer |
| `rigging::dual_quaternion_skin`, `posed_dual_quaternion` | The same blend on any geometry and any matrices, as geometry |
| `rigging::DeltaMush` | A posed mesh smoothed at its creases with its detail put back, so rough weights bend cleanly |
| `rigging::PoseDriver` | Values for any pose from values given at a few: corrective shapes by a joint's rotation, or a driven key on one number |
| `rigging::SpringBones` | Chains that lag, swing and settle under gravity, kept out of balls and capsules |
| `rigging::{world_path, contacts, plant}` | Where a joint goes over a clip, the frames where it stands, and its path held still through them |
| `rigging::lock_feet` | A clip in, the clip out with its feet held where they stand: contacts found, paths planted, legs bent to reach them |
| `rigging::FullBodyIk` | A whole skeleton posed by several goals at once (hands reaching, feet held, a palm turned), with a stiffness a joint and a root that may move |
| `rigging::bake_clip` | Whatever poses a scene (constraints, springs, a solver) written down as a clip |
| `rigging::RigFile` | Constraints, spring chains, colliders and pose drivers as JSON, by the names of their objects, read onto any scene that has those names |
| `rigging::{Shape, ShapeRig}` | Blend shapes made from shapes: mirrored, split left and right, carried to another mesh, with in-betweens and combinations, written as morph targets |
| `rigging::{solve_markers, Segment}` | A skeleton's motion from motion capture markers: each part fitted to its markers in every frame |
| `animation::edit` | Clips cut, slowed, reversed, warped in time, looped, stitched with the second lined up on the first, mirrored left for right, and thinned |
| `deform::Wrap` | A mesh bound to a surface and carried as the surface deforms |
| `deform::Cage` | Points held in a closed cage by mean value coordinates, moved by its corners |
| `deform::shrink_wrap` | Vertices moved onto another mesh: the nearest place, along a direction, or along their normals |
| `fur::dynamics::HairSim` | Strands as chains: gravity, stiffness to the groomed shape, lengths kept, ball, capsule and mesh colliders; with a `cell` set, strands carry each other and push apart where pressed |
| `params::Keys::{bake, baked, reduced, euler_filtered}` | Keys read off anything, thinned to a tolerance, and Euler angles that do not jump |
| `params::KeyLayers` | Layers of keys over a base, overriding or adding, each with a weight that can be keyed; a source of a parameter (`Params::set_layers`) |
| `Params::set_driver` | A parameter that is one value of a `PoseDriver` reading other parameters as its pose |
| `loaders::bvh::BvhMotion` | Biovision motion capture read and written, as a skeleton in a scene and a clip to play or retarget |
| `loaders::c3d::C3d` | C3D marker and analog data read, from Intel, DEC and MIPS files, whole numbers or floats; gaps filled, axes turned y up |
| `uv_tools` | A UV map's islands found, one relaxed (with its outline free or held), texel density measured and set |

```rust
// A captured walk, on a rigged figure, with a hand held on a rail.
let motion = BvhMotion::parse(&text)?;
let (actor, walk) = motion.add_to(&mut scene, root, 0.01);
let (from, to) = (Bones::of(&mut scene, actor[0])?, Bones::of(&mut scene, figure)?);
let walk = retarget(&walk, &from, &to, &match_names(&from, &to), &RetargetOptions::default())?;

let mut rules = Constraints::new();
rules.add(hand, Constraint::Limb { root: shoulder, mid: elbow, target: rail, pole: Some(behind) });
// each frame, after the clip has posed the figure:
rules.solve(&mut scene, dt);
```

What they do not do: delta mush runs on the processor and gives geometry;
it widens a pinched twist, about four times in its test, and does not
restore it. Dual quaternions take bones as turns and moves, so a bone's
scale is left out. Rotations are taken from world matrices, so a parent
scaled unevenly is only roughly right. Strands feel each other through a
grid of how crowded they are, not strand against strand: a lock holds
together and hair keeps its body, but two strands can still pass through
each other. `FullBodyIk` has no joint limits: a knee can be made stiff, not
stopped from bending backwards. `solve_markers` fits rigid parts: it wants
three markers a part that are not on a line, and does not estimate joint
centres or bone lengths from the data. Relaxing a UV island starts from the
map it has, and does not untangle one that is badly folded.

With `RaytraceSettings::curves`, the path tracer's CPU backend traces line
segments as round tubes met exactly (`raytrace::curves`), as thick as the
geometry's `radius` attribute says at each vertex:
`HairStrands::curve_geometry` gives strands that way. The GPU kernel does
not draw curves, and says so in its notes.

See also [`docs/camera-animation.md`](camera-animation.md), and
[`docs/parameters.md`](parameters.md) for keyframes and expressions that drive
any property, node-tree input or dimension.
