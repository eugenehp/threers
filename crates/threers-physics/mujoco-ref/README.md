# threers-mujoco-ref

MuJoCo's side of the `threers-physics` parity harness: two binaries that
link the real libmujoco.

- `mjref` loads a scene (through MuJoCo's spec API, so `<custom>` numerics
  can set what MJCF cannot) and writes what the parity tests compare:
  trajectories, noise floors, compiled masses, inverse dynamics, rays
  against flexes, lights, skins, and the model as an MJB file; and, for
  debugging, step-by-step states and contacts. Usage is at the top of
  [`src/bin/mjref.rs`](src/bin/mjref.rs).
- `mjb-layout` prints how this MuJoCo lays out an MJB file
  (`threers-physics/src/mj/mjb_layout.txt`), from MuJoCo's own field lists in
  `mjxmacro.h`, expanded by `build.rs`.

Bindings come from bindgen over `mujoco.h`, so the build needs libclang, and:

| Variable | |
|---|---|
| `MUJOCO_SRC` | A MuJoCo checkout (its `include/`). |
| `MUJOCO_LIB` | The directory holding the `libmujoco` built from it (linked with an rpath). |
| `MUJOCO_PLUGIN_DIR` | At run time, MuJoCo's plugin libraries, loaded in name order. |

It is built in the parity image ([`../parity/Dockerfile`](../parity/Dockerfile)),
which sets all three; see [`../parity/README.md`](../parity/README.md). The
package has its own `[workspace]`: the threers workspace neither builds nor
links it.
