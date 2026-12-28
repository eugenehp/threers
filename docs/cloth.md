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
cloth under the pointer to pull about. The solver crate is compiled at
`opt-level = 3` inside the size-optimised wasm build.
