# Pool

Part of the [threers](../README.md) documentation.

Eight-ball on a 9 ft table, with ball physics taken from David Alciatore's
("Dr. Dave") [technical proofs](https://drdavepoolinfo.com/technical-proof/)
for *The Illustrated Principles of Pool and Billiards*: the cue tip's
efficiency and squirt, sliding turning into rolling, throw, spin transfer,
draw off the cushion and the pockets' geometry. The tests check the
simulation against the numbers the proofs work out. It runs in a window and
in the browser, by mouse or by touch.

```bash
cargo run --release --example pool                    # a window
cargo run --release --example pool -- --still out.png # one frame, headless
cargo test --release --example pool                   # the physics and the rules
SERVE=1 web/pool/build.sh                             # → http://localhost:8787/pool/
```

<img src="images/pool.jpg" width="820" alt="the table after a break, the cue drawn back on the next shot with the ghost ball and aiming lines">

The code is three files: [`examples/pool/physics.rs`](../examples/pool/physics.rs)
(the models), [`examples/pool/game.rs`](../examples/pool/game.rs) (rules,
scene, HUD and input, as one `App` a window or a canvas drives) and two thin
shells, [`examples/pool.rs`](../examples/pool.rs) for the desktop and
[`crates/threers-pool`](../crates/threers-pool) for the browser. Both shells
include the same two files.

## Playing

| | Mouse and keys | Touch |
|---|---|---|
| Aim | move the pointer | drag on the table |
| Shoot | hold the left button and let go (the power swings 0 → full → 0 each second), or pull the bar on the right down and let go | pull the bar on the right down and let go; a short pull puts the cue down |
| Tip (english, follow, draw) | arrow keys, or click the cue ball in the corner; `0` centres it | drag on the cue ball in the corner |
| Ball in hand | the cue ball follows the pointer; click to put it down | drag it and lift |
| View | right-drag orbits, scroll zooms, `V` goes behind the cue ball | two fingers orbit, pinch zooms, the *view* button |
| New game | `N` | the *new game* button |

The tip stays inside half a radius from centre, past which the tip slips
off (TP A.30's miscue limit). The aiming line shows the ghost ball, the
object ball's line of centres and, for a stun cue ball, the tangent line
(TP 3.1's 90° rule). The readout gives the cue ball's speed and spin as it
left the tip. On a screen taller than it is wide the overview looks down the
table's length.

The rules are eight-ball's, simplified: the first ball the cue ball hits
must be one of yours (the 8 once your group is down), a foul gives ball in
hand anywhere, the first ball potted after the break sets the groups, and the
8 potted early (or with a foul) loses. There is no call-your-pocket and no
rail-after-contact rule, and an 8 on the break is spotted again.

## The physics

The frame is the table's: `x` along it, `y` across, `z` up, SI units. Each
ball has a position, velocity and angular velocity in 3D; a fixed step of
1/2000 s moves a ball at break speed a sixth of its radius, and collisions
are backed up to the moment of contact before they are resolved. Every
constant is a field of `Params`, at the proofs' values.

| Model | Proofs | What it does |
|---|---|---|
| Cue strike | TP A.30, A.31 | Momentum, and the stick's energy short by an efficiency from the tip's restitution (0.73, leather) and the ball-to-stick mass ratio (6 to 19 oz); the spin is the angular impulse of the tip's offset, `5 v x / 2R²`. Sidespin squirts the ball away from the side struck, by TP A.31's endmass model (mass ratio 25, between its high- and low-squirt shafts). The stroke is level: no swerve, massé or jump. |
| Cloth | TP 4.1, B.2, B.6 | A sliding ball's contact point slows at `7/2 μ g` (μ 0.2) until it rolls, at 5/7 of a stun ball's speed; a rolling ball slows at `μr g` (μr 0.01); sidespin dies at 10 rad/s². |
| Ball on ball | TP A.5, A.14, A.27 | A normal impulse with restitution 0.94, and a friction impulse against the sliding of the contact points, limited by friction that falls with sliding speed (TP A.14's fit to Marlow's data, `0.00995 + 0.108 e^(−1.088 v)`) and by the sliding stopping during the impact. That one impulse gives cut- and spin-induced throw, gearing english and spin transfer. |
| Cushions | TP 7.3, 6.3 | Restitution 0.7. The nose meets the ball 0.08 R above its centre and the table's friction under it acts as TP 7.3 sets out, so topspin into a cushion comes off nearly stunned and draw comes off rolling. Friction along the cushion, which running and reverse english need, is not in the proofs (TP 6.3 neglects it); here it is the same limited impulse as between balls, μ 0.2. |
| Pockets | TP 3.5, 3.6 | The proofs' pockets: corners with a 4.59 in mouth, 7° walls, a 2.75 in hole 1.125 in behind the mouth; sides with 5.06 in, 14°, 3 in and 0.19 in. A ball drops once its centre is over the hole. |

### What the tests check

`cargo test --example pool` runs them (the `[[example]]` has `test = true`):

| Test | Against |
|---|---|
| Centre-ball speed is `(1 + e)/(1 + mr)` of the stick's | TP A.30, Equation 22 |
| A tip 2/5 R above centre rolls at once | TP 4.2's centre of percussion |
| Squirt at half a radius on a mass-ratio-15 shaft is 3.47° | TP A.31's worked example |
| A stun ball rolls after `12 v² / 49 μ g`, at 5/7 of its speed | TP 4.1 |
| A rolling ball stops after `v² / 2 μr g` | TP B.6 |
| A full stun hit leaves `(1 − e)/2` with the cue ball | TP A.5 |
| Cut- and roll-induced throw at four speeds and angles | TP A.14's Equations 15–17, to 10⁻⁶ |
| Gearing outside english throws nothing | TP A.14 |
| The object ball takes spin opposite the cue ball's | TP A.27 |
| Rolling, topspin, stun and draw into a cushion | TP 7.3's four worked cases, including its 3.333 rad/s |
| The rebound angle opens when e < 1 | TP 6.3 |
| Every facing at its wall angle, closing in, ending on the hole | TP 3.5, 3.6 |
| A slow ball enters a side pocket at 67° and not at 70° | TP 3.5's 68.3° limit (the simulation's falls between 68° and 69°) |
| Stun, follow and draw after a full hit | TP 4.1 in play |
| A break leaves every ball on the bed and apart | |

And the rules: groups from the first ball potted, scratches and wrong-ball
fouls giving ball in hand, the 8 winning only after the group, and the touch
controls (a finger aims without shooting, the bar shoots as hard as it was
pulled, a second finger orbits instead).

### Where it departs

- The cue is level, so there is no swerve, massé or jump; it is drawn raised
  6° only to clear the rail.
- TP 7.3 treats the table's friction during a cushion impact as all or
  nothing by the sign of the spin; a twentieth of a roll either side of stun
  ramps between the two, so a ball does not jump from one case to the other.
- Friction along the cushion is an addition (above).
- Simultaneous contacts, a frozen rack above all, are resolved as sequential
  impulses, repeated until nothing closes.
- Breaks pot fewer balls than real ones: about 0.4 a break over 40 simulated
  breaks at full power. About 55% of the cue ball's energy reaches the
  object balls; the rest goes to restitution and to the cloth as they slide.

## In the browser

`web/pool/build.sh` builds `crates/threers-pool` into `web/pkg-pool/` for
`web/pool/index.html`, and `web/build-site.sh` runs it for the site. The page's
script only calls `start(canvas, assets)`; the rest is Rust: the GPU (WebGPU,
or WebGL2 where there is none, asked in the order that keeps the canvas usable
for the second), the fonts, the pointer and keys, and the frame loop.

The package is about 3.4 MB of wasm (1.1 MB brotli) and 140 KB of JavaScript:

- built with `--cfg threers_no_js_bindings`, as `threers`' own JS bindings
  would keep geometry nodes, the loaders and the SVG renderer for a game that
  calls none of them (15 MB with them);
- in the `release-wasm` size profile, with `threers-pool` itself at opt-level
  3 (`Cargo.toml`) for the physics;
- names stripped by wasm-bindgen and `wasm-opt -Oz` after it;
- its two fonts cut to the characters the game writes with `pyftsubset`
  (`pip install fonttools`; 1.4 MB to 24 KB), and copied whole without it.

It starts in about 0.4 s on WebGPU and 4 s on WebGL2, where most of the time
is compiling shaders, and draws at 60 fps on either. A phone gets the touch
hints from the start (`(pointer: coarse)`).
