# Cloth

Woven and knitted fabric for real time: `threers::cloth` (feature `cloth`),
the `threers-cloth` crate on its own. Small-step XPBD, but with what makes
cloth behave like *fabric* rather than a rubber sheet: a weave that is stiff
along its yarns and soft on the bias, bending from measured rigidity, strain
limits, air, friction, self-collision and tearing.

![Seven cloths: a cotton flag, silk and denim on a drape tester, a velvet curtain, linen on a rolling ball, a chiffon pile and a torn wool banner](images/cloth.jpg)

<sub>`cargo run --release --example cloth` — the scenes of the browser demo,
`web/examples/cloth.html`.</sub>

```rust
use threers::cloth::{Cloth, Collider, Fabric, Panel, Vec3, Wind};

// a linen flag on a pole, in a gusty breeze
let mut flag = Cloth::panel(Panel::hanging(0.9, 0.6, 30, 20, Vec3::new(0.45, 2.0, 0.0)), Fabric::LINEN);
flag.pin_where(|p| p.x < 1e-4);
flag.settings.wind = Wind::new(Vec3::new(6.0, 0.0, 0.0), 0.35, 1.0, 1.5, 1);
flag.add_collider(Collider::ground(0.0));
for _ in 0..60 {
    flag.step(1.0 / 60.0);
}
let mesh = threers::cloth::geometry(&flag); // positions, normals, uvs, triangles
```

## Fabrics

A [`Fabric`] is the handful of numbers a textile lab measures (Kawabata's
KES-F, the cantilever and the drape tester), in SI units:

| | |
|---|---|
| `density` | areal density, kg/m² (grams per square metre over 1000) |
| `warp_stiffness`, `weft_stiffness` | tensile stiffness along each yarn direction, N/m |
| `shear_stiffness` | in-plane shear stiffness, N/m |
| `warp_bending`, `weft_bending` | bending rigidity, N·m |
| `stretch_limit` | strain past which the yarns are straight and it stops stretching |
| `tear_strain` | strain at which a yarn breaks, with tearing on |
| `stretch_damping`, `bend_damping` | damping as time constants, s |
| `friction`, `drag`, `skin_drag`, `thickness` | contact and air |

The presets, lightest first: `CHIFFON`, `SILK`, `COTTON`, `LINEN`,
`JERSEY` (a knit), `WOOL`, `VELVET`, `DENIM`, `CANVAS` and `LEATHER`.

Two derived numbers say most about how a fabric looks:

- **Peirce's bending length** `c = (B / ρg)^⅓`
  (`Fabric::bending_length`): a strip overhanging an edge by `2c` droops
  41.5° at its tip. Chiffon's is 7 mm, cotton's 20, denim's 42, leather's 61.
- **The bias stiffness** (`Fabric::stiffness_at(π/4)`): a woven sheet's
  compliance turned to an angle φ from the warp is
  `cos⁴φ/Yw + sin⁴φ/Yf + cos²φ sin²φ/G`, and with `G` a few hundredths of the
  yarns' stiffness the bias comes out near `4G`. Cotton is 12 kN/m along its
  warp and 160 N/m on the bias. Leather, not woven, keeps a third of its
  stiffness there. That difference decides whether a tablecloth falls into
  round folds or stands out in creases.

## The solver

Each step is cut into substeps (16 by default), and each substep predicts the
particles' motion under gravity and air, then makes one pass over the
constraints:

- **stretch**: every edge, with the stiffness of the sheet along the edge's
  direction in the weave, `k = Y(φ) A / l²` for the area `A` of its
  triangles. On a regular panel this is exact for stretching along either
  yarn;
- **bending**: the dihedral angle of every pair of triangles, stiffness
  `B |e|² / (A₁ + A₂)` with `B` along the direction the sheet bends there.
  That is exact for cylindrical bending of a regular panel. A curved rest
  shape keeps its curvature;
- **strain limits** on each yarn direction, then collisions, then tears.

Damping is applied to the velocities afterwards, implicitly, as each
constraint's rate times its stiffness times the fabric's time constant.
XPBD's own damping term sits in the denominator of the position update, and
once it passes one it weakens every constraint: at a fine mesh's substeps a
cantilevered strip came out a third too soft. One pass also leaves a soft
constraint only `1/(1+r)` of its force, `r = W / α̃`, so bending is
over-relaxed by `1+r` while `r` is small, which restores the force. The
over-relaxation tapers off past `r = ½`, where it would ring against the
stretch.

**Air** acts on every triangle, from the air's velocity relative to it:
pressure drag on the flow through it (`drag`, lower for open weaves) and
skin friction along it (`skin_drag`). Both are applied as the exact decay of
that velocity over the substep, so chiffon in a gale settles into the flow
instead of overshooting it. `Wind` adds gusts that travel downstream with
the mean flow, and turbulence across it.

**Contact**: planes, spheres, capsules, cylinders and rounded boxes
(`Shape`), each with a pose that may move between steps. The cloth sees a
collider sweep across the step's substeps. Coulomb friction acts on motion
relative to the collider's surface, so a rolling ball draws a napkin along
and a sliding tray carries a cloth with it. Depth a particle already had at
the start of a substep is pushed out without turning into speed. **Self
collision** (`settings.self_collision`) keeps particles of the same cloth
apart, from a hashed grid built once a step.

**Tearing** (`settings.tearing`): a yarn still stretched past `tear_strain`
after the strain limit and the colliders have had their turn, as when a
hand pulls against a pin or a ball is driven through a pinned sheet, breaks.
The triangles either side of it go with it. `topology_version()` moves when
that happens; re-read `indices()`.

Hands: `pick(origin, dir)` finds the particle where a ray first meets the
cloth. `grab(i)`, `drag_to(p)` and `release()` move it, and it leaves with
the speed it had. `pin`, `pin_where`, `move_pin` and `unpin` hold particles.
`set_positions` starts a cloth gathered or crumpled while keeping its flat
rest shape.

## The implicit solvers

XPBD is the default. `settings.solver` picks one of two others, which take
backward Euler steps of 1/300 s by minimising

`G(X) = ‖X − Y‖²_M / 2h² + E(X)`

for the predicted positions `Y`, where `E` is a stable neo-Hookean membrane
with stiffer yarns along warp and weft, hinge bending, a cubic contact
barrier and smoothed Coulomb friction:

- **`Solver::Descent`**: conjugate gradient with a Jacobi preconditioner. Two
  gradients an iteration.
- **`Solver::Nedo`**: a small network in the optimizer's place, after the
  [Neural Deformable Optimizer](https://arxiv.org/abs/2612.31513) (NeDO). It
  sees each vertex's current gradient, its last three gradients and its last
  three moves, mixes them once with the vertex's neighbours, and gives a
  direction and a change of step length. One gradient and one pass of the
  network an iteration.

```rust
use threers::cloth::{Cloth, Fabric, Panel, Solver, Vec3};

let mut c = Cloth::panel(Panel::horizontal(0.4, 0.4, 20, 20, 0.3), Fabric::SILK);
c.settings.solver = Solver::Nedo;
c.settings.self_collision = true;
c.settings.implicit.iterations = 10; // more is more accurate
c.step(1.0 / 60.0);
let left = c.implicit_stats().unwrap().residual; // N, root mean square
```

**No self-intersections.** With `self_collision` on, both cut every move by
*Divide and Truncate*: each vertex–triangle and edge–edge pair within reach
gets a plane between its two sides, and no vertex may cross its share of the
gap. A cloth that starts without intersections therefore keeps none whatever
the optimizer proposes, and a test runs a network with all its weights zero to
show it. `Cloth::intersections()` counts them. The guarantee is as good as
`f32`: pairs closer than 20 µm are frozen rather than divided. Colliders are
tested against vertices only, so a sharp corner can still poke through between
them.

**On the GPU** (feature `cloth-gpu`): `threers::cloth::gpu::GpuCloth` runs
the NeDO step as WebGPU compute, contact included. Set `wait` to have each
step's result at once, or leave it off, as a browser must, and the cloth shows
the frame before.

**What differs from XPBD.** Yarns stiffer than
`settings.implicit.yarn_stiffness` (200 N/m) are solved as that stiff, so
cloth stretches a little more than its fabric should; there is no strain-limit
pass. Few iterations leave force unbalanced, which reads as extra damping.

### Training

`cargo run --release -p threers-cloth --features train --example train_nedo -- out.bin`
trains the network from scratch. There is no data set: scenes are generated
(panels and tubes, random fabrics, pins, wind and moving colliders), and the
loss is the potential `G` after each move. The gradient of `G` is the solver's
own, handed to [rlx](https://crates.io/crates/rlx) as the cotangent of the
network's output, so autodiff only ever sees the network. Matrices are trained
with Muon and vectors with Adam, on rollouts that lengthen from 1 to 16
steps by default. `Cloth::set_net` uses the result.

The shipped weights (27,168 of them, 54 kB) are the checkpoint after 16,000
steps of an 80,000-step run at a learning rate of 2e-5, chosen on 32 generated
scenes. The rest of that run, with rollouts up to 128 steps, made the network
worse on scenes it had not seen, as did fine-tuning.

### How the solvers compare

How far each brings the force left on the cloth down in a time step, as log₁₀
(−1 is tenfold), on 32 other generated scenes, at the same number of
gradients:

| gradients | descent, mean | median | NeDO, mean | median |
|---|---|---|---|---|
| 6 | −0.60 | −0.52 | −0.38 | −0.49 |
| 10 | −0.83 | −0.78 | −0.79 | −0.91 |
| 20 | −1.32 | −1.09 | −1.35 | −1.33 |
| 40 | −1.95 | −1.68 | −2.02 | −1.75 |
| 80 | −2.48 | −2.40 | −2.51 | −2.41 |

So this network is level with conjugate gradient, not ahead of it, and at few
iterations it is the less reliable of the two: at 10 gradients 3 of the 32
scenes ended a step with more force than they started, against 1. The network
also has to be evaluated, so on a CPU it is no faster, and in WebAssembly it is
many times slower. The case for it is the GPU, where all of its work runs in
parallel and the CPU spends about 1 ms a frame; how long the GPU itself takes
has only been timed on a machine busy with other work (130–370 ms a frame for
the pile below), so take that as untested.

What both have over XPBD is folds that hold. A cotton towel of 405 particles
wrung through a turn and a half (`wring`, native) reaches about 1,270
self-intersections under XPBD, stretching several times over as it tangles; with
descent and with NeDO there are none. Dropped in a pile, none of
them has more than a stray crossing or two.

Choose before a cloth folds. The implicit solvers pack layers to the contact
radius (3 mm at most), where XPBD keeps particles `self_distance` apart, by
default 0.9 of their spacing: a heap settled by one and handed to XPBD bursts
and tangles. The other way round works, except that the implicit solvers keep
any crossings they are given.

Neither replaces XPBD for speed. On a 625-particle pile, one thread spends
about 5 ms a frame in XPBD, 60 ms in descent and 105 ms in NeDO. Use the
implicit solvers for piles and folds that must not pass through themselves
(`cargo run --release -p threers-cloth --features gpu --example solvers`
prints the comparison).

## What the tests hold it to

`cargo test -p threers-cloth --release`:

- **Peirce's cantilever.** The heavy elastica, solved numerically, gives
  41.49° for an overhang of `2c`. The discrete strip the mesh is, solved
  exactly, gives 51.8° at 5 cells and 46.9° at 10, first-order convergence
  that extrapolates to 42.0°. The solver lands within 4° of the discrete
  strip at both, cotton and denim. It runs 2–3.5° above, so bending rigidity
  reads 10–15% low there, from the near-rigid stretch at a finite step.
- **Cusick's drape coefficient** on a 30 cm specimen over an 18 cm disc:
  silk 0.26, cotton 0.46, denim 0.80, inside the ranges drape testers
  measure for each (about 0.2–0.35, 0.4–0.6 and 0.7 up).
  `Cloth::drape_coefficient` measures it from the cloth's shadow.
- **The friction angle**: at μ = 0.5 a cloth stays on a 20° slope and
  slides down a 35° one.
- **The implicit solvers**: the gradient against the potential's differences, moves
  cut by Divide and Truncate never intersecting where the uncut ones do, both
  solvers draping a sheet over a ball without intersections, NeDO within 1.5×
  of descent's residual at 30 gradients, and the GPU against the CPU (features
  `gpu`, `train`).
- The dihedral gradient against finite differences, a flag that streams
  downwind and flaps, a sphere it cannot pass into, self-collision through a
  fold, a tray that carries it by friction, tearing only when it is on, and
  bit-identical reruns.

## In the browser

`web/examples/cloth.html`, through `WebCloth` (built with `VARIANT=full`, or
`CLOTH=1 web/build.sh`): six scenes (a flag, Cusick's drape tester with its drape coefficient, a
gathered curtain, a rolling ball under a napkin, a sheet dropped into a pile,
a pendulum that tears a banner), the ten fabrics drawn with sheen and a woven
pattern at true scale, wind, self-collision and tearing switches, and the
cloth under the pointer to pull about. Its solver buttons switch between XPBD,
descent and NeDO, the last on WebGPU, falling back to descent without it.

`web/examples/cloth-solvers.html` runs one towel through all three side by
side, wrung or dropped in a pile (`ClothScene`'s `wring` and `pile`), and
counts self-intersections as it goes. Each solver has a worker of its own
(`cloth-worker.js`) a few ticks ahead of the picture, which is drawn in another
and waits for none of them, and each plays on a clock of its own, blended from
tick to tick (`cloth-player.js`): one that cannot keep up shows slow motion at
a full frame rate, and holds up nobody else. `cloth.html` plays its cloth the
same way. (Workers and messages, not wasm threads: those
need shared memory, and with it headers that GitHub Pages does not send.)

On the GPU, `WebCloth.step` puts a whole frame's work in one submission, and
nothing else is drawn until it is done. A page that must stay smooth gives the
solver a device of its own and cuts the frame into slices:

```js
const device = await requestClothDevice();      // in the worker
cloth.useGpuDevice(device);
cloth.beginStep(1 / 60);
while (!await cloth.slice(iterations)) { /* time it, and choose the next */ }
cloth.endStep();
```

In Rust these are `GpuCloth::begin`, `slice` and `collect`. `WebCloth.gpuBusy()`
says when plain `step` would only be adding to a queue. The solver crate is compiled at
`opt-level = 3` inside the size-optimised wasm build.
