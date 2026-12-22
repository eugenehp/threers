# MuJoCo parity

`threers_physics::mj` (feature `mujoco`, off by default) is a port of
MuJoCo, and it is tested against MuJoCo: for every scene here, MuJoCo's own
run is kept beside the scene, and `tests/parity.rs` holds the port to it —
trajectories, sensors, compiled masses, and the same models read from
MuJoCo's binary files. Most scenes match to the last bit.

The reference side runs in Docker. The image builds MuJoCo at a pinned
commit and the tool that drives it, so nothing in the threers workspace
builds or links MuJoCo, and every reference is made with one toolchain.

## Running

From the repository root:

```sh
# Once, and again when the Dockerfile or mujoco-ref changes (cached otherwise).
docker build -t threers-parity -f crates/threers-physics/parity/Dockerfile crates/threers-physics

# The parity tests.
docker run --rm -v "$PWD":/threers threers-parity test

# Rewrite the references: every scene, or the ones named.
scripts/parity-reference.sh
scripts/parity-reference.sh pendulum humanoid
```

The checkout is mounted at `/threers`; references are written into it. The
image's commands:

| Command | What it does |
|---|---|
| `test [args]` | `cargo test --release --features mujoco --test parity` in the mounted checkout; arguments go to cargo (`test mjb_with_mujoco`, say). `PARITY_ONLY=a,b` (with `-e`) runs only those scenes. |
| `reference [scene…]` | Writes the references below from the image's MuJoCo. A scene MuJoCo cannot load keeps its old references, and the command fails once the others are written. |
| `layout` | Rewrites `src/mj/mjb_layout.txt`, how this MuJoCo lays out an MJB file. |
| `mjref …` | The reference tool itself (usage in [`mjref.rs`](../mujoco-ref/src/bin/mjref.rs)): trajectories, but also `state`, `contacts` and the rest, for finding where two runs part. |

A cargo cache makes repeated test runs quick:
`docker run --rm -v "$PWD":/threers -v threers-target:/target threers-parity test`.

## Why Linux, and why `-ffp-contract=off`

The port reproduces MuJoCo as GCC builds it on Linux: libstdc++'s hash-table
order (mesh polygons), `std::hash` and `nth_element`, and glibc's libm, which
Rust's `f64` functions also call there. On macOS, MuJoCo's own results differ
in the last bits (libc++, Apple's libm), so references are only made in the
image, and on macOS a few scenes miss them by about 1e-16.

MuJoCo is built with `-ffp-contract=off`. Left to itself the compiler fuses
`a*b + c` into one rounding where the processor has a fused multiply-add,
Rust never does, and the references would hold one compiler's rounding
rather than MuJoCo's source arithmetic.

## What is here

| Path | |
|---|---|
| `Dockerfile`, `entrypoint.sh` | The image and its commands. `MUJOCO_COMMIT` pins MuJoCo's upstream `main`. |
| `scenes/` | The scenes, MJCF. Each says in a comment what it is for. |
| `manifest.txt` | The trajectory scenes: steps, how often a row is written, the bound on the qpos difference (`-` reports without failing), and `mj-only` to leave out the body-coordinate engine. The file's header has the details. |
| `inverse.txt` | Scenes checked for inverse dynamics (`mj_inverse`) after each step, with bounds. |
| `rayflex.txt` | Scenes whose flexes are hit by a fixed fan of rays (`mj_rayFlex`), every combination of parts. |
| `lights.txt`, `skins.txt` | Scenes whose light positions and directions (`mj_camlight`) and skin vertices and normals (`mjv_updateActiveSkin`) are compared after each step. |
| `golden/` | MuJoCo's runs: `<scene>.txt` (time, qpos, qvel, sensors and contact count per row), `.floor.txt` (MuJoCo against itself with every qpos nudged by 1e-9: the scene's noise floor), `.bodies.txt` (compiled masses), and `.inverse.txt`, `.rayflex.txt`, `.lights.txt`, `.skins.txt`. Kept in the repository. |
| `mjb/` | Each scene as MuJoCo's binary model, with the plugin registry it was written with. Tied to one MuJoCo version, so not kept: `reference` writes them. |

## Adding a scene

1. Write `scenes/<name>.xml`. Name every body (the masses are compared by
   name), and start it from a keyframe if it needs a particular state: the
   first keyframe is used.
2. Add a line to `manifest.txt` (or to `inverse.txt`, `rayflex.txt`,
   `lights.txt` or `skins.txt`).
3. `scripts/parity-reference.sh <name>`, then
   `docker run --rm -v "$PWD":/threers threers-parity test`.

Controls are the same on both sides: actuator `k` at time `t` gets a slow
sine, `sin(π (k + 1) t)`, inside its control range when it has one.

A few things MJCF cannot express can be set from `<custom>` numerics, which
both sides apply before compiling: `<numeric name="flex_viscosity:NAME"
data="…"/>` sets a particle flex's SPH viscosity (`mjsFlex.viscosity`).

## Moving to a newer MuJoCo

1. Change `MUJOCO_COMMIT` in the `Dockerfile` and rebuild the image.
2. `docker run --rm -v "$PWD":/threers threers-parity layout`, for the MJB
   layout.
3. `scripts/parity-reference.sh`, then the tests. Any scene that now differs
   points at an upstream change to port; `git log` between the two commits,
   and bisecting upstream with `mjref` on one scene, find it.

## The reference tool

[`../mujoco-ref`](../mujoco-ref) is Rust: bindgen reads MuJoCo's headers,
and the binaries link the MuJoCo the image built. It is its own package
(with its own `[workspace]`), outside the threers workspace. It writes
numbers as C's `%.17g` does (`%.9g` for single precision), so references are
byte for byte what MuJoCo's own C would print. MuJoCo's warnings go to
stderr, not to a log file in the scenes' directory.
