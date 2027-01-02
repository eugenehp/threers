# Physics

Part of the [threers](../README.md) documentation.

## Physics

Rigid-body physics lives in the companion crate
[`threers-physics`](../crates/threers-physics), a workspace member:

```toml
[dependencies]
threers = "0.1.8"
threers-physics = "0.1.8"
```

```rust
use threers_physics::prelude::*;

let mut world = World::new();
world.add_body(RigidBody::fixed().shape(Shape::ground()));
let ball = world.add_body(
    RigidBody::dynamic()
        .shape(Shape::ball(0.5))
        .translation(Vector3::new(0.0, 10.0, 0.0))
        .scene_object(node),          // bind it to a scene node
);

world.step(1.0 / 60.0);               // per frame
world.sync_to_scene_interpolated(&mut arena);
```

![A ball thrown into a tower of planks, which falls and settles](images/tower_collapse.jpg)

*`cargo run --release -p threers-physics --example tower_collapse`: 36
planks and a ball with continuous collision detection, `sync_to_scene` each
step, drawn by the headless renderer.*

Shapes, joints, sleeping, collision filtering, sensors, raycasts, shape casts,
inverse kinematics (FABRIK and cyclic coordinate descent), a kinematic character
controller, raycast vehicles and routed tendons. Bodies can opt into continuous
collision detection, so a projectile is swept rather than sampled and cannot
cross a thin wall between two frames. Colliders can be built straight from the
geometry you are already drawing.

```bash
cargo run -p threers-physics --example bouncing_balls
cargo run -p threers-physics --example scene_sync
cargo run -p threers-physics --features gpu --example gpu_broadphase
```

Optional features: `parallel` (rayon narrow phase, native), `gpu` (broad phase on
a wgpu compute shader — works on wasm32/WebGPU, where rayon cannot run), `async`
(tokio), `openscad` (colliders straight from `Solid`s, no STL round trip). Full
documentation in the [crate README](../crates/threers-physics/README.md).

# Robots from URDF and MJCF

`threers::loaders::robot` reads a robot — URDF, or MuJoCo's MJCF — into one
description of bodies, joints, inertia and geometry, with meshes (STL, OBJ,
COLLADA) and MJCF `<include>`s fetched next to the file or through
`package://` paths. `threers_physics::robot::spawn_robot` builds that into a
world: rigid bodies, colliders, joints and scene nodes that follow them.

```rust
use threers::loaders::robot::load_robot;
use threers_physics::prelude::*;
use threers_physics::robot::{spawn_robot, RobotOptions};

let model = load_robot("humanoid.xml", &[])?;          // or a .urdf
let mut world = World::new();
let robot = spawn_robot(&model, &mut world, Some((&mut scene.arena, scene.root)), &RobotOptions::default());
let knee = robot.joints["knee_right"];                 // drive it with the joint API
```

Both formats are Z-up; `RobotOptions::base` turns them Y-up by default.
Links welded together become one rigid body; hinges, slides, balls and free
joints map to this engine's joints, with limits, springs and dampers measured
from the model's pose; several perpendicular joints through one point on an
MJCF body become one generic joint, and other combinations a chain. A body
never collides with its parent. Collision meshes are their convex hulls, as
in MuJoCo.

MJCF actuators on joints become those joints' motors and springs:
`robot.set_control(&mut world, "knee", 0.5)` is MuJoCo's `ctrl`. A `motor`
pushes with `gear · ctrl` within its force range, a `position` servo (or a
`general` one with an affine bias) is the joint's spring pulled to
`ctrl / gear`, and a `velocity` servo is a motor at `ctrl / gear`, rigid up
to the force it would give at its largest control. Controls start at 0, as in
MuJoCo, so position servos hold their joints there from the first step. A
position servo's force range caps its pull (it drives through a coupling of
its joint, whose tension has a ceiling).

Every other actuator is MuJoCo's general model, `force = gain · input + bias`
with `input` the control or the activation, evaluated each step: muscles
(MuJoCo's force–length–velocity and passive curves, with `lengthrange` and
`acc0` worked out at spawn when the model leaves them out — a spatial tendon's
range by moving its joints through theirs), cylinders, dampers,
`intvelocity`, position servos with a `timeconst`, and any `general` with
`dyntype` integrator, filter, filterexact or muscle. Actuators on a `site`
push and twist it along their 6-vector `gear` in the site's frame (or, with a
`refsite`, the reference site's, its length then measured from it — Cartesian
control); `adhesion` on a `body` pulls it onto what it touches, shared among
its contacts. Robots with any of these step through
`robot.step(&mut world, dt)` (or `robot.step_fixed(&mut world)`), which
applies their forces, steps the world, advances activations and reads the
sensors; `robot.activation("name")` is MuJoCo's `act`. Muscle activation is
advanced exactly over a step rather than by Euler, as this engine's steps are
longer than a muscle's activation time.

URDF `<transmission>`s with an effort interface become motors on their
joints, force-limited to the joint's effort over the mechanical reduction.

Bodies keep the model's full inertia tensor (`fullinertia`, or `diaginertia`
in a rotated `<inertial>` frame). Equality constraints become joints: `connect`
and `weld` (body or site form) pins and welds, `joint` and `tendon`
couplings (linear terms of their polynomial); `robot.set_equality_active`
switches one, as MuJoCo's `eq_active`. Ball joints' `range` is a cone limit.
`robot.reset_to_keyframe(&mut world, "name")` loads a keyframe's `qpos`,
`qvel`, `ctrl`, `act` and mocap poses, and `robot.set_state(&mut world, qpos,
qvel)` places the robot from MuJoCo's coordinates. Spawning reports the
model's gravity in `robot.gravity`; `RobotOptions::use_model_gravity` sets the
world's to it.

MJCF sensors are read off the world into `robot.sensordata`, laid out as
MuJoCo's: call `robot.update_sensors(&world)` after stepping, and read one by
name with `robot.sensor("knee_pos")`. Joint, ball-joint and actuator sensors;
frame position, orientation, axes and velocities of bodies, geoms and sites;
subtree centre of mass; a site's gyro, velocimeter, accelerometer (velocity
differenced over `World::time`, so update once per step) and touch (the normal
force of contacts inside the site's volume); force and torque (what the
parent exerts on the subtree rooted at the site's body, in the site's frame
and about it — MuJoCo's `cfrc_int`, by Newton–Euler over the subtree's masses
less its contacts with everything else); rangefinder (the distance along the
site's +Z to the nearest collider not on the site's own body, −1 for none);
magnetometer (`<option magnetic>`, MuJoCo's `(0, -0.5, 0)` by default, in the
site's frame); tendon length and rate, for fixed tendons (joint coordinates
times coefficients) and spatial ones (through sites, around sphere and
cylinder geoms, split by pulleys); joint and tendon limit position,
velocity and force; actuator force on a joint or tendon; frame accelerations;
subtree linear velocity and angular momentum; geom distance, normal and from-to;
`insidesite`; potential and kinetic energy; `contact` sensors with MuJoCo's
matching, `num` slots and reductions; `user` sensors written with
`robot.set_user_sensor`; any frame sensor relative to another frame
(`reftype`), cameras among the frames; `camprojection` (where a site falls
in a camera's image, in pixels); each sensor's `cutoff`; and the clock.

Tendons are simulated too. A tendon's range holds its length between two
ends (solved ahead, as joint limits are, so a fast approach stops at the end),
its stiffness and damping are a spring toward `springlength` (or its length in
the model's pose), its `frictionloss` is dry friction along it, and `motor`,
`position` and `velocity` actuators on a tendon push or pull along it — both
ways, as MuJoCo's do. Dry joint friction (MJCF `frictionloss`, URDF
`dynamics friction`) is a coupling of the one joint with the friction as its
force ceiling, so it leaves the joint's motor to its actuators. Spatial tendons are this
engine's routed tendons (a side site may sit on another body and is followed
as it moves); fixed tendons are its joint couplings (`Tendon::coupling`),
a constraint on a weighted sum of joint coordinates. Readings are in
MuJoCo's terms — the model's Z-up frame, a site's own frame for its
instruments, joint coordinates as the model counts them — so a controller
written against MuJoCo reads the same numbers.

The model's settings carry over too. `<option>` is read into
`robot.options` — `timestep`, `integrator`, `cone`, `impratio`, the medium and
every `<flag>` — and `RobotOptions::use_model_options` gives the world its
timestep, and no gravity when the `gravity` flag is off; the `contact` flag
off leaves the robot colliding with nothing. A medium (`density`,
`viscosity`, `wind`) drags on bodies by MuJoCo's own models: the inertia box
by default, or the ellipsoid model (added mass, Kutta and Magnus lift, blunt,
slender and angular drag) for bodies with a `fluidshape="ellipsoid"` geom.
`gravcomp` holds that fraction of a body's weight up. Geoms collide by
MuJoCo's filter — `contype` and `conaffinity`, either way round
(`InteractionGroups::mujoco`) — with the larger friction of the two and no
bounce, and `margin` and `gap` hold surfaces apart (`Collider::margin`);
`<contact><pair>`s collide two geoms whatever their filters and bodies say,
with their own friction and margin (`World::add_contact_pair`). Actuators
and sensors with a `delay` act and report late, read from a history of
`nsample` steps by `interp` (held, linear or cubic), as MuJoCo does; until
the delay has passed, a delayed control is 0. `<frame>`s and `<replicate>`s
are expanded (replicas named with MuJoCo's padded suffixes), and meshes may
be given by `vertex` (and `face`) data. The medium, gravity compensation and
delays act through `robot.step`.

Robots collide by MuJoCo's contact model (`threers_physics::contact_model`,
on any collider by `Collider::contact_model`; `RobotOptions::mujoco_contacts`
turns it off for a robot). A contact takes the higher-`priority` geom's
settings, or at equal priority the larger `condim`, the frictions combined as
`<option fricmix>` says and `solref`/`solimp` as `<option solmix>` says
(the larger friction and the average unless the file says otherwise), as
`mj_contactParam` does. `condim` 1 is
frictionless, 3 sliding friction, 4 adds torsional friction (a torque about
the normal up to μ_t·N) and 6 rolling friction (torques about the tangents
up to μ_r·N). Contacts are soft: the normal impulse drives the approach
toward MuJoCo's reference — `−B·v − K·d·r` from `solref`, with the
impedance `d` from `solimp` at the penetration — blended by `d` (Catto's
soft step, `Δλ = d·m·(v_ref − v) − (1 − d)·λ`), so a body rests at MuJoCo's
penetration (`(1 − d)·g / (K·d²)` for one on the ground) and does not bounce;
`solref`'s time constant is held to two steps, as MuJoCo's `refsafe` does.
Friction is soft too, `impratio` times stiffer. Friction impulses are held in
MuJoCo's cone: the pyramid — the weighted L1 ball Σ|fᵢ|/μᵢ ≤ N, projected
onto as MuJoCo's solver would — or, with `cone="elliptic"`
(`SolverConfig::elliptic_cones`), the ellipse Σ(fᵢ/μᵢ)² ≤ N². As in MuJoCo, the
pyramid allows less friction along a diagonal of the contact frame than
along an axis. Contacts without a model keep this engine's rigid ones.

Robots answer MuJoCo's generalized-coordinate questions, computed from
this world's bodies by recursive Newton–Euler over the model's joint tree:
`robot.qpos(&world)` and `robot.qvel(&world)` (MuJoCo's layout; several hinges
on one body solved exactly as MuJoCo composes them), `robot.nv()`,
`robot.mass_matrix(&world)`, `robot.bias_forces(&world)` (Coriolis,
centrifugal, gravity), `robot.passive_forces(&world)`,
`robot.inverse_dynamics(&world, qacc)` and `robot.forward_dynamics(&world,
qfrc)` (without contacts or limits, as `mj_inverse` and `mj_forward`'s smooth
part), `robot.body_jacobian` and `robot.site_jacobian` (`mj_jacBody`,
`mj_jacSite`), and `robot.transition_derivatives(&mut world, eps, centered)`
— MuJoCo's `mjd_transitionFD`, `A`, `B`, `C` and `D` by finite differences of
`step_fixed`, the world and robot put back after. The world itself still
steps by this engine's integrator: a motor on a body with several hinges
turns about the engine's joint axes, close to MuJoCo's while one is turned.

`<flexcomp>` deformables (`grid` in one, two or three dimensions, and
`direct`) are points — small bodies with their rotation locked, as MuJoCo's
vertex bodies have slider joints — pinned to their body where `<pin>` says,
their edges held (`<edge equality="true">`) or sprung by tendons, and
MuJoCo's elasticity as forces each step: each triangle's or tetrahedron's
stretch by Young's modulus and Poisson's ratio (MuJoCo's metric on squared
edge lengths, its λ term as MuJoCo assembles it) and a shell's bending
(`elastic2d`; MuJoCo's discrete shell, exact for flat rest shapes), with
their damping. Like MuJoCo's, these are explicit forces: a stiff flex needs
a step well inside its stiffest element's period — MuJoCo's 2 ms
(`RobotOptions::use_model_options`), not 1/60 s. Points collide with
everything but each other; `robot.flex_points(&world, name)` reads them, and
`sync_scene` redraws the surface.

A model writes back out as MJCF: `threers::loaders::robot::write_mjcf(&model)`
gives the XML and the files it names — texture pixels as PNGs, height fields
in MuJoCo's binary format — with meshes inline; read back, it is the same
model.

MJCF height fields are terrain: `<hfield>` from a PNG (grey levels, the
image's top row at +Y), MuJoCo's binary file (under `meshdir`), an
`elevation` list, or flat from just its size — normalized to 0..1 and scaled
by `size`, as MuJoCo does — become a [`Shape::HeightField`] collider on the
ground and a drawn surface. The shape collides like a triangle mesh but finds
its triangles by grid lookup, with no tree, and is one-sided: solid below
its surface, so a fast body hitting it is pushed back up rather than through.
Rays and point queries see it.

With a scene to draw into, a robot looks as MuJoCo draws it. Materials keep
their colour, `emission`, `shininess` (as a roughness) and `metallic` and
`roughness`, and their textures: image files (PNG, and JPEG with the `jpeg`
feature, under `texturedir`), MuJoCo's built-in gradients, checkers and flat
colours with their edge, cross and random marks, and cube textures cut from
a grid or six files. Texture coordinates are MuJoCo's: a 2D texture is
projected in the geom's frame, `texrepeat` times across it, or `texrepeat / 2`
times a metre with `texuniform` (meshes keep their own coordinates); a cube
texture puts each face of a box or a sphere's sixth on that face of the cube.
URDF materials' `<texture filename>`s are read too. A `skybox` texture is six
faces around the world (`robot.skybox`). Lights become scene lights —
directional, spot (its `cutoff` the cone, its `exponent` the softness) and
point, MuJoCo's `diffuse` as their colour and strength, `attenuation`
deciding whether they fall off, `castshadow` and `active` kept — on their
bodies, or moved by `robot.sync_scene(&world, &mut arena)` when they track a
body or aim at one; the ambient terms and the headlight's add up to one
ambient light, and the headlight is a directional light
`robot.follow_viewer(&mut arena, &camera)` keeps with the viewer (as it
keeps the sky centred on it). Cameras are posed on demand:
`robot.camera_pose(&world, "side")`, or `robot.perspective_camera(&world,
"side")` (`orthographic_camera` for `projection="orthographic"`), with
MuJoCo's `fixed`, `track`, `trackcom`, `targetbody` and `targetbodycom`
modes, the field of view from `fovy` or the lens (`focal`, `sensorsize`), and
the aspect from `resolution`. Light strengths are MuJoCo's unitless ones
times π, the factor three.js's physical lights need for the same brightness,
unless the file gives `intensity` in candela; specular colours, `reflectance`
and image lights' images are not used.

Not carried over by `spawn_robot`, and listed in `RobotModel::warnings` (or
the spawned robot's) when a file uses them: height fields on moving bodies,
the `tactile`, touch-grid and plugin sensors, rangefinders that read more
than a distance or look through a camera, frame sensors on a camera that
tracks or aims, skins, planes on moving bodies, equality polynomials beyond their
linear term, and a free joint combined with others on one body. Read but not
acted on there: the `integrator` — this engine's own runs. The joint-space
engine below runs all of those that MuJoCo itself has.

## Destruction: glue that breaks

`threers_physics::glue` holds the pieces of a fractured object together
until something hits it hard enough. A `GlueNetwork` finds where pieces
touch and puts a bond there, as strong as the touching area; every glued
cluster is one rigid body, so a standing wall costs one body, not a
thousand, and does not sag or jitter. After each step the contact impulses
on a cluster are spread through its bonds, those past their strength
break, and the cluster is split into the bodies its remaining bonds make.

```rust
use threers_physics::glue::{GlueNetwork, GlueSettings};
use threers_physics::prelude::*;

let mut world = World::new();
world.add_body(RigidBody::fixed().shape(Shape::ground()));
// Pieces are convex point sets; `from_fracture` takes the instances of a
// geometry-nodes Voronoi Fracture instead.
let mut wall = GlueNetwork::from_pieces(&pieces, &GlueSettings::default());
wall.anchor_where(|centre| centre.y < 0.1);        // the footing stays put
wall.spawn(&mut world);

loop {
    let broke = wall.step(&mut world);              // step, then break
    for piece in 0..wall.pieces().len() {
        if let Some(pose) = wall.piece_transform(&world, piece) {
            // place the piece's mesh
        }
    }
}
```

`GlueSettings::strength` is the impulse a square metre of bond carries
(N·s/m²); `set_strengths` gives each bond its own, for a wall with a weak
course. A bond is loaded by blows, not by weight: an object resting on a
wall loads nothing, since the impulse that holds it up changes nobody's
momentum. `break_bond`, `break_within` (a sphere: a blast) and `strike` (an impulse
on a piece, from something the world does not simulate) break by hand. A
split removes the cluster's body and makes new ones, whose ids are in the
`Breakage` returned; `body_of(piece)` is always current.

A bond need not be glue. `set_kind(bond, kind)`, before `spawn`, makes it
a joint between the bodies either side, at the middle of the face the
pieces share (`Bond::at`): `BondKind::Pin`, `Hinge { axis }`,
`Soft { frequency, damping_ratio }` (a weld that gives) or
`Spring { stiffness, damping }`. The network keeps these joints on the
right bodies through every split, and they break when the joint's own
impulse passes the bond's strength.

```rust
// A door on two hinges in a wall that can be knocked down.
wall.set_kinds(|bond| {
    if is_door_edge(bond.at) {
        BondKind::Hinge { axis: Vector3::new(0.0, 1.0, 0.0) }
    } else {
        BondKind::Glue
    }
});
// Concrete on steel: where the glue is overloaded, a soft weld holds on.
wall.yield_where(|bond| {
    Some((BondKind::Soft { frequency: 6.0, damping_ratio: 1.0 }, 40.0 * bond.area))
});
```

`yield_to` and `yield_where` say what a bond's glue becomes when it is
overloaded, and how strong that is: the beam bends where it cracked and
hangs there until that breaks too. Yielded bonds are in
`Breakage::yielded`.

What it is not: glue itself does not bend or stretch before it gives, and
a bond's load is an estimate from the blow and the mass beyond it, not a
stress analysis.

## MuJoCo's pipeline, ported: the joint-space engine

`threers_physics::mj` is MuJoCo's own pipeline in Rust, function for
function after its C, in double precision, down to the order of its
arithmetic: forward kinematics, composite rigid-body inertia and MuJoCo's
sparse `L'·D·L` factorization of it, recursive Newton-Euler, tendons
(fixed, and spatial ones through sites, pulleys and around spheres and
cylinders with side sites), actuator transmissions (joint, tendon, site with
`refsite`, body for adhesion), MuJoCo's actuator model (gains, biases,
filter, integrator and muscle dynamics, `acc0`, the `mujoco.pid` plugin),
passive forces (springs, dampers, gravity compensation, both fluid models,
contact adhesion), collisions in MuJoCo's order (its sweep over the bodies'
boxes, then the two bodies' trees of boxes walked together; its plane, sphere, capsule,
cylinder and box colliders, and its native convex collider — GJK, EPA and
the polygon clipping that finds several contacts between flat faces — for
every other convex pair, meshes and height-field prisms; meshes compiled as
MuJoCo compiles them: hull graph, polygons, centred on their centre of mass
and turned to their principal axes), constraints (equalities with `J̇·v`,
dry friction, joint and tendon limits, contacts with condim 1–6, pyramidal
or elliptic cones, adhesive contacts across their gap) with MuJoCo's
impedance and reference acceleration, constraint islands solved one at a
time, the Newton, CG and PGS solvers with MuJoCo's line search, incremental
Hessian updates and warm start, the no-slip pass (dual, or `primalnoslip`), the Euler, RK4,
`implicit` and `implicitfast` integrators (with MuJoCo's analytic velocity
derivatives: actuators, dampers, fluid, and the bias forces' `mjd_rne_vel`),
its sensors read in its three stages (the `contact` sensor among them),
sleeping (islands that have rested fall asleep and wake whole when touched,
tied to by a tendon limit or an equality, or moved from outside; `sleep`
policies on root bodies, `sleep_tolerance`), signed-distance collisions
(`type="sdf"` geoms: a mesh's octree as MuJoCo's compiler builds it, or a
`mujoco.sdf.*` plugin's function — torus, bowl, bolt, nut, gear — meshed by
marching cubes for its mass and hull; primitive- and mesh-vs-SDF as
`engine_collision_sdf.c` descends them), the `tactile` sensor, MuJoCo 3.11's
actuators (the built-in `<pid>` with several inputs, `<dcmotor>` with
its controller, inductance, cogging, thermal and LuGre states, the `<orientation>` SO(3) servo on a
ball joint or a site pair, `dampratio`, `inheritrange`, `actearly`, actuator
`armature` and `damping`, and the `user` dynamics, gain and bias, which a
program computes through `Model::callbacks` and which, as in MuJoCo, hold
the activation, give 1 and give 0 without one), polynomial joint springs
and dampers, delays
(`delay`, `nsample`, `interp` on actuators and sensors, sensor `interval`s, from MuJoCo's history
buffers), the state API, Jacobians of named frames, `mjd_transitionFD` and
`mjd_inverseFD` (`mj::api`), and `mj_step`'s reset on a bad state,
`mj_step1`/`mj_step2`, and inverse dynamics (`mj_inverse`, discrete or
not). The compiler's constants come from the file's own numbers: geom and
mesh masses in double precision, `fromto` placed as MuJoCo places it, poses
from the attributes' text as `ResolveOrientation` reads them, numbers that
single precision cannot hold kept beside their `f32`s.

```rust
use threers_physics::mj::{Data, Model, MjRobot};

let model = Model::compile(&robot_model)?;
let mut data = Data::new(&model);
data.reset_to_keyframe(&model, 0);
data.ctrl[0] = 0.5;
data.step(&model);                     // mj_step
let tip = data.sensor(&model, "tip");  // sensordata, MuJoCo's layout
data.inverse(&model);                  // mj_inverse: data.qfrc_inverse

// Many states side by side (rayon with the `parallel` feature).
let runs = threers_physics::mj::rollout::rollout(&model, &mut states, &controls, 500);

// Or mirrored into a world and a scene: kinematic bodies other bodies
// collide with, nodes that follow, and skins bent over them.
let mut arm = MjRobot::spawn(&robot_model, &mut world, Some((&mut arena, root)))?;
arm.set_control("shoulder", 0.3);
arm.step(&mut world, Some(&mut arena), dt);
```

MJCF composition: `<include>`, and `<asset><model>` with `<attach model
body prefix>`, which grafts another file's body with everything below it —
its names prefixed, its default classes, assets, plugin instances,
actuators, sensors, tendons, equalities, contact elements, and the flexes
and skins over the bodies that came, along. Where its `<option>`, `<size>`
or `<visual>` disagree with the file it goes into, `<compiler conflict>`
decides as in MuJoCo (`user_resolver.cc`): `warning` keeps the parent's,
`merge` takes the finer or larger value or refuses, `error` refuses
(`attach_merge`). A 1D `<flexcomp>` with
`<elasticity>` is MuJoCo's discrete elastic rod (bending and twist, the
per-edge twist hinges flexcomp adds, their time-parallel frames), which
replaced the `cable` composite and the `mujoco.elasticity.cable` plugin in
MuJoCo 4;
`<deformable><skin>` (inline or `.skn`) follows its bones as MuJoCo's
`mjv_updateActiveSkin` bends it.

### Parity with MuJoCo

`tests/parity.rs` holds the engine to MuJoCo's own runs. Each scene in
`crates/threers-physics/parity/manifest.txt` — pendulums, ball joints, a
tumbling box, contacts (boxes, spheres, stacked boxes, capsule piles,
meshes on the floor and on each other, a height field, elliptic cones with
torsion and rolling), actuators (a muscle, PID plugins, adhesion),
limits, tendons, a four-bar closed by a connect, welds and joint couplings,
RK4, `implicit` and `implicitfast`, the fluid models, PGS and CG, no-slip
on both cones, a sensor zoo, contact sensors, a cable, attached models,
islands falling asleep and woken, rings of both kinds of distance field
with primitives and meshes dropped on them, a tactile fingertip, PID and
DC-motor and orientation servos, delays,
and MuJoCo's humanoid — has MuJoCo's trajectory beside it (`parity/golden`).
The engine is the `mujoco` feature of `threers-physics`, off by default;
the parity tests need it. References and tests run in the parity image,
`crates/threers-physics/parity/Dockerfile`: MuJoCo's upstream `main` (4.2.1,
pinned) built on Linux with GCC and `-ffp-contract=off` — left to itself the
compiler fuses multiply-adds, and the goldens would hold one compiler's
rounding rather than MuJoCo's source arithmetic — and the reference tool,
`crates/threers-physics/mujoco-ref` (Rust, linking libmujoco through
bindgen; outside the workspace, so nothing else builds or links MuJoCo).
`docker run … threers-parity test` runs the tests, `reference` rewrites the
goldens (`scripts/parity-reference.sh` builds and runs it), `layout` the MJB
layout. Linux because the port reproduces libstdc++'s hash-table order
(mesh polygons), `std::hash` and `nth_element`, and glibc's libm; on macOS a
few scenes part in the last bits.
`parity/inverse.txt` adds inverse
dynamics on four scenes. The test prints, per scene, the largest qpos,
qvel and sensor differences, when they first exceed 1e-3 and 1e-2, the
compiled masses' difference, and MuJoCo's own noise floor (MuJoCo against
itself with every qpos nudged by 1e-9), and fails past a scene's bound.
`mjref` also dumps contacts, states and constraint rows step by step
(`contacts`, `state`, `inverse` modes), with `dump_contacts` the same on
this side, for finding where two runs part.

What it shows: the compiled masses match MuJoCo's to the last digit; the
scenes match MuJoCo bit for bit or to 1e-14 over seconds — contacts in
MuJoCo's order, the same constraint rows, the same solver iterates, the
capsule pile included; the humanoid, chaotic and long, stays near MuJoCo's
own noise floor. Where MuJoCo leans on qhull's ordering of a hull — a
mesh's support points, its polygons, the triangles of a mesh given only
by vertices — this crate builds the hull as qhull does, its merged facets
and their triangulation included (`mj/qhull.rs`); only where qhull itself
gives up on a near-flat hull does another stand in, in an order of its
own. This crate's own body-coordinate world is tracked beside it: it strays by
millimetres to radians within a second.

Flexcomps of every MuJoCo type — `grid`, `box`, `cylinder`, `ellipsoid`,
`square`, `disc`, `circle`, `direct`, `mesh` (an OBJ's vertices in file
order, as MuJoCo's decoder reads them) and `gmsh` (formats 4.1 and 2.2,
text or binary) — are in the joint-space engine with `full`, `radial` and `2d`
point dofs, and interpolated flexes (`trilinear`, `quadratic`): a grid
of node bodies whose shape functions move the vertices, each cell's
linear stiffness acting in its corotated frame, contacts pushing the
nodes. An interpolated shell (`elastic2d`) keeps only its box's boundary
nodes, the interior carried by transfinite interpolation, its face quads
membranes with bending across their edges; `edge equality="strain"`
holds each element to its rest shape mode by mode (its stiffness's
eigenmodes, by MuJoCo's own Jacobi iteration). Otherwise each point is a body of slides, placed among its parent's
children where the flexcomp stands (as MuJoCo adds them, so dofs line up;
a `direct` flexcomp's unused points dropped), with cloth stretch and
bending, solid stretch, edge springs, and edge equalities by edge or by
vertex (`equality="vert"`, each vertex's strain invariants). Flexes
collide as MuJoCo has them collide: vertices with static planes; spheres,
capsules and boxes with cloth triangles and cable segments by their own
colliders, every other convex geom by GJK on the element, height fields
cell by cell, SDF geoms by sampling each triangle; flexes with flexes and
with themselves (sweep and prune, their hierarchies, or every pair), and
internal element-vertex pairs. A gap reaches through the midphase as a
margin does (`flex_gap`, `flex_gap_override`), and pairs swept and pruned
in single precision keep their ties (`flex_sap_tie`). The order of a cloth's own contacts
hangs on its boxes to the last bit (`flex_disc`). With `<flag
midphase="disable"/>` every element is tried, and the IPC step then works
from boxes no one updates, as in MuJoCo (`ipc_no_midphase`). For touch and contact
sensors and for waking, a flex's side of a contact is its vertex's body or
its element's first that can move (`flex_contact_body`). A contact on an element pushes its vertices
by inverse distance. The bodies' and the flexes' bounding-volume
hierarchies are MuJoCo's, walked in its order, so the contacts come in its
order and the 50 kept per pair are its. From 60 dofs on the constraint
rows are sparse as MuJoCo's are and the Newton step factors its sparse
Hessian with MuJoCo's reverse Cholesky, so large models match it bit for
bit too. `flex_basic`, `flex_floor`, `flex_geoms`, `flex_convex`,
`flex_terrain`, `flex_self`, `flex_dofs`, `flex_vert_*`, `flex_trilinear`,
`flex_sleep`, `flex_shapes`, `flex_mesh`, `flex_gmsh`, `flex_shell` and
`flex_strain` hold all this to
MuJoCo, sleep included (a flex without
an equality never sleeps; a sleeping one is woken through its contacts
and equalities).

With `integrator="discrete"`, MuJoCo 4's implicit effective metric
(`engine_metric.c`; `mj/efm.rs`, `mj/efm_flex.rs`): the solver works in
`M + h·D + h²·K` over joint, tendon and actuator stiffness and damping,
fluid drag, and the elastic stiffness of every kind of flex (cloths,
solids, shells' cages, interpolated volumes, rods and the twist of their
edges), assembled over the dofs or applied as an operator; the smooth
force is shifted to match, the constraint rows are implicit too, and the
integrator takes the solver's acceleration as it is. The CG and Newton
solvers, `noslip_iterations` with `primalnoslip`, PGS without elastic
flexes, islands and sleep all work with it (`discrete_metric`,
`discrete_flex`, `flex_implicit`, `flex_implicit_bend`,
`flex_passive`). As in MuJoCo, an elastic flex rules out PGS, the dual
no-slip pass, sleep without islands, and edge stiffness and damping.
Capstan friction (`mj/capstan.rs`), yielding springs and flexes, and
stable neo-Hookean solids (`mj/snh.rs`; MJCF has no word for these last,
so from an MJB file) are in it too.

`<contact ipc="true">` on a flex takes its contacts from the constraint
solver to the discrete step's own intersection-free ones (`engine_ipc.c`,
`engine_collision_continuous.c`; `mj/ipc.rs`, `mj/ccd.rs`): an augmented
Lagrangian over the pairs that come near, each inner solve the same CG or
Newton one with a row per pair, lagged friction and adhesion in the metric,
and every move cut short of the first touch (`ipc_contact`). What MuJoCo
rejects beside it (other integrators, sleep, inverse dynamics) is rejected
here. A 2D flex's `shear` makes its membrane orthotropic in the axes of its
texture coordinates, a shell's in its cage's (`flex_shear`).
MuJoCo 4 has no `<contact passive="true">` left: `flex_passive`'s
contacts are the constraint solver's, like any other.

Raw `<deformable><flex>` elements, whose vertices
sit on bodies already in the model, and `<equality>`'s `flex`,
`flexvert` and `flexstrain` are read as MuJoCo reads them (`flex_raw`).

Raw flexes may be interpolated too (`node`, `nodecoord`, `dof`,
`cellcount`): their vertices ride a grid of the model's own bodies, empty
cells found from the surface's winding number as MuJoCo finds them (open
surfaces too), a grid that is not
square rejected (`flex_raw_interp`). MuJoCo's built-in meshes
(`<mesh builtin=... params=...>`: `sphere`, `hemisphere`, `supersphere`,
`supertorus`, `cone`, `wedge`, `plate`) are made as its compiler makes
them, and mesh `scale`, `refpos` and `refquat` are read in double precision. A tactile sensor
whose mesh gives each vertex a frame (a `wedge`, a `plate`, or three
normals per vertex) reads its two slip channels — each taxel's sliding
speed along the frame's tangents, summed over what it touches
(`mesh_builtin`).

MuJoCo's binary models (MJB, `mj_saveModel`) are read by `mj::mjb::load`
straight into a compiled `Model`: the arrays as MuJoCo compiled them —
its hull graphs, polygons, hierarchies and octrees included — so nothing
is compiled again. The format is a memory dump tied to one MuJoCo
version; `mj/mjb_layout.txt` is this build's (MuJoCo 4.2.1), made by
the parity image's `mjb-layout` from MuJoCo's own field lists, and a file from another
version is refused. Flexes come with MuJoCo's own elements, edges,
stiffness and bending, shells with their cages (an MJB file keeps no Young's
modulus to work them out from). A file names its plugins only by the slot the writing process
registered them at, so `mjb::load_with_plugins` takes that registry (slot
→ name); `mujoco.pid` and the distance-field plugins are read.
Every parity scene, saved by MuJoCo as MJB, matches its MJCF golden
(`mjb_with_mujoco`).

Also as MuJoCo has them: the slider-crank transmission and
`jointinparent` (a ball's or free joint's wrench gear in the parent's
frame; actuators keep their whole 6D `gear`), polynomial tendon springs
and dampers (`stiffness`/`damping` with three numbers, actuators' damping
polynomials folded in, the energy from the polynomials' potential), a
`<pair>`'s `solreffriction`, `actuatorgroupdisable`, the `insidesite`
sensor, `diagexact` (each row's inverse inertia worked out from the mass
matrix or the metric, not estimated), and cameras with their modes (fixed, track, trackcom,
targetbody, targetbodycom) and the `camprojection` sensor. The kinetic
energy sensor is read in the position stage, as MuJoCo reads it — a step
late with `energy` on. `xyaxes` and `zaxis` orientations are worked out
in double precision. Scenes `transmissions`, `tendon_poly`,
`pair_friction`, `actuator_groups`, `insidesite`, `camprojection`,
`diag_exact`, `diag_exact_pgs`, `midphase`.

Rays are MuJoCo's (`engine_ray.c`; `mj/ray.rs`): every primitive, height
fields cell by cell, meshes through their hierarchy, distance fields by
marching, geoms nobody can see passed through. Rangefinders use them with
every datum (`dist`, `dir`, `origin`, `point`, `normal`, `depth`), from a
site or over a camera's pixels, as do the `mujoco.sensor.touch_grid` plugin
and `touch`. `distance`, `normal` and `fromto` read between geoms and
bodies, and frame sensors read cameras too (`ray_sensors`).

Of the compiler's settings, `balanceinertia`, `boundmass`, `boundinertia`,
`settotalmass`, `alignfree`, `discardvisual`, `fitaabb`, `inertiafromgeom`
and `inertiagrouprange` act as MuJoCo's do (`compile_inertia`), and a
class's actuator tags all set up its one actuator, partly given arrays
keeping the class's tail (`compile_defaults`). Mesh files are STL, OBJ, DAE
and MuJoCo's `.msh`; a hull may be held to `maxhullvert` vertices; a
primitive geom naming a mesh is fitted to it; a flexcomp's OBJ may be lines
(`mesh_formats`).

Contact sensors report all nine of MuJoCo's fields, `linvel` and `angvel`
among them: the second side's velocity less the first's, in the contact's
frame (`contact_velocity`). With `<flag nativeccd="disable"/>` convex pairs
go through libccd's MPR (`mj/libccd.rs`) as in MuJoCo, one contact at a time
(`libccd`).

What MuJoCo runs and this engine does not is refused when the model is
read or compiled, with an error that names it, never run differently:

- `<general>` or `<plugin>` under a class whose defaults set a `<pid>`,
  `<orientation>` or `<dcmotor>`, and `<muscle>`, `<pid>`,
  `<orientation>` or `<dcmotor>` under a `<general>` default of the same
  gain type;
- actuator plugins other than `mujoco.pid`, and sensor plugins other than
  the touch grid;
- `<frame scale>` with three different factors, and a flexcomp in a
  scaled frame (uniform scales, `massscale` and both `scaling` policies are
  read, with everything that names a scaled element: `frame_scale`,
  `frame_scale_links`, `frame_scale_actuators`, `frame_scale_assets`,
  `frame_scale_dcmotor`);
- an attached file whose `<compiler>` reads numbers another way (`angle`,
  `eulerseq`, `autolimits`, `inertiafromgeom`, `inertiagrouprange`,
  `boundmass`, `boundinertia`, the asset directories), whose keyframes give
  `act` or `plastic`, or which has both keyframes and flexes;
- an element with two numbers that differ but are the same in single
  precision.

A file that is missing is not an error here as it is in MuJoCo: what used it
is left out, and `RobotModel::warnings` says so. Lights and skins, drawn and
not simulated, are in the compiled model from MJCF and MJB alike: lights
placed by `mj_camlight` (`light_xpos`, `light_xdir`; `lights`), skins' vertices
and normals as `mjv_updateActiveSkin` makes them (`mj::skin::vertices`;
`skins`). A mesh's normals and tangent frames are not written back by
`write_mjcf`.

# Mechanisms

> `threers-mechanism-tour` is `exclude`d from the workspace: it builds as a
> library, but its examples still call an older shape of its own API, so the
> `cargo run -p threers-mechanism-tour …` lines below need that reconciled first.
> `threers-robot-arm` and `threers-physics-bench` *are* members and build.
> See [docs/releasing.md](releasing.md).

A `.scad` file can declare its own parts, joints and drives, and the assembly
stack reads them: it puts the mechanism together, checks it for interference,
sweeps its travel, runs it, records the run as poses, reduces that to keyframes,
and then asks the geometry whether the declarations were true.

[The mechanism tour](../crates/threers-mechanism-tour) — twelve mechanisms in a browser.
(The banner picture is regenerated by `cargo run -p threers-mechanism-tour --example look --docs`,
which needs that crate back in the workspace first.)

[`threers-mechanism-tour`](../crates/threers-mechanism-tour) is twelve of them in a
browser — a bench, a pendulum, a gear train, a four-bar, a slider-crank, a
universal joint, a worm and wheel, a Geneva, a cam, a ratchet, a stage and a
latched gate. Four have a closed form to check against and none has it written
down: the pendulum's period lands within 0.04% of `2π√(I/mgd)`, the slider-crank's
piston within 0.006 mm of `R·sinφ + √(L²−R²cos²φ)`, the universal joint's wobble
within 0.01° of `tan θ_out = cos β·tan θ_in`, and the cam's lift within 0.1 mm rms.

```bash
crates/threers-mechanism-tour/build.sh
python3 -m http.server --directory web 8080
open http://localhost:8080/mechanism-tour/
```

Joints have **bearings**: `friction` and `bearing = [mu, radius]` give a mate
Coulomb friction of its own, scaled by what it carries. That is what makes a worm
drive irreversible — driven backwards, a frictionless mesh spins the worm 3,022°
and one at μ 0.05 moves it 0.0°, while driving forward costs 1.2%.

# OpenSCAD parts, without an STL round trip

A `Solid` evaluates straight to the same `BufferGeometry` the renderer draws, so
the collider and the mesh come from one evaluation:

```rust
use threers_physics::scad::SolidPhysics;

let part = SolidPhysics::dynamic()
    .density(2.7)
    .fit(ColliderFit::ConvexHull)
    .build(difference_all(vec![cube([4.0, 2.0, 2.0]), cylinder(3.0, 0.5)]))
    .unwrap();

let (node, body) = part.spawn(&mut arena, Some(root), &mut world, material);
```

# A machine that has to survive its own numbers

[`threers-robot-arm`](../crates/threers-robot-arm) is a four-axis pick-and-place
cell that runs the *same* programme on two different machines — one kinematic,
one built from dynamic bodies and PI position servos — so what you are looking
at is the difference between the models rather than between two demos.

```bash
cargo run -p threers-robot-arm --example console       # runs the cycle, prints a report
cargo run -p threers-robot-arm --example performance   # sizes the motors and the links
crates/threers-robot-arm/build.sh                      # browser player -> /robot-arm/
```

It is also where the physics gets held to account. `performance` runs the whole
trajectory, differentiates it for accelerations, and sums
`τ = Σ [(c−p) × m(a−g) + Iα + ω×Iω] · axle` per axis — so the motors are chosen
against measured demand, and every link section is sized against the peak bending
moment *and* torsion at its own root, checked for stiffness and for strength:

```text
axis       motor       holding      peak       rms  headroom
base yaw   NEMA 17      0.00Nm    0.33Nm    0.06Nm      6.9×
shoulder   NEMA 23      1.37Nm    1.89Nm    0.90Nm      2.9×
elbow      NEMA 17      0.56Nm    1.09Nm    0.36Nm      2.1×
wrist      NEMA 11      0.07Nm    0.36Nm    0.05Nm      1.9×

link              section    mass   bending   torsion   margin  sized by
upper arm     20×26  mm    92 g    1.89 Nm    0.38 Nm     4.1×  stiffness
forearm       16×21  mm    58 g    1.09 Nm    0.12 Nm     4.5×  stiffness
wrist         14×14  mm    35 g    0.36 Nm    0.09 Nm     6.6×  printability
```

The loop is closed — the simulation weighs what the optimiser specifies, to
within 1% — so those torques are the torques of the arm as drawn.

# Browser benchmark

```bash
crates/threers-physics-bench/build.sh
python3 -m http.server --directory web 8080    # then open /physics-bench/
```

Six scenes — stacking, bouncing, chains, orbits, mixed shapes, bullets — with
live step-time, body count and sleep stats, and switchable quality presets.
