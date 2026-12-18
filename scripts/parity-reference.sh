#!/usr/bin/env bash
# Regenerate the MuJoCo trajectories the parity test compares against.
#
#     scripts/parity-reference.sh /path/to/mujoco [build-dir]
#
# Builds MuJoCo from the given checkout (once, into build-dir, default
# /tmp/mujoco-parity-build), builds parity/mjref.c against it, and runs every
# scene in parity/manifest.txt, writing parity/golden/<scene>.txt (the
# trajectory), <scene>.bodies.txt (the compiled masses) and <scene>.floor.txt
# (MuJoCo again, every qpos nudged by up to 1e-9: the scene's noise floor),
# and parity/mjb/<scene>.mjb (the scene saved as MuJoCo's binary model, for
# the MJB reader's test; version-locked, so not kept in the repository).
#
# MuJoCo is built with -ffp-contract=off: left to itself the compiler fuses
# `a*b + c` into one rounding where the target has fused multiply-add
# (arm64 does), Rust never does, and the port is held to MuJoCo's source
# arithmetic, not to one compiler's contractions of it.
set -euo pipefail

mujoco=${1:?usage: $0 /path/to/mujoco [build-dir]}
build=${2:-/tmp/mujoco-parity-build-nofma}
here=$(cd "$(dirname "$0")/.." && pwd)
parity=$here/crates/threers-physics/parity

if [ ! -e "$build/lib/libmujoco.dylib" ] && [ ! -e "$build/lib/libmujoco.so" ]; then
  cmake -G Ninja -S "$mujoco" -B "$build" -DCMAKE_BUILD_TYPE=Release \
    -DCMAKE_C_FLAGS=-ffp-contract=off -DCMAKE_CXX_FLAGS=-ffp-contract=off \
    -DMUJOCO_BUILD_EXAMPLES=OFF -DMUJOCO_BUILD_SIMULATE=OFF \
    -DMUJOCO_BUILD_TESTS=OFF -DMUJOCO_TEST_PYTHON_UTIL=OFF
  ninja -C "$build" mujoco
fi
# MuJoCo's first-party plugins, which some scenes use.
ninja -C "$build" elasticity actuator sensor sdf_plugin >/dev/null 2>&1 || true
export MUJOCO_PLUGIN_DIR="$build/lib"
cc -O2 -Wall -ffp-contract=off -I"$mujoco/include" "$parity/mjref.c" -L"$build/lib" -lmujoco \
  -Wl,-rpath,"$build/lib" -lm -o "$build/mjref"

grep -v '^#' "$parity/manifest.txt" | while read -r scene steps every _; do
  [ -n "$scene" ] || continue
  "$build/mjref" "$parity/scenes/$scene.xml" "$steps" "$every" "$parity/golden/$scene.txt"
  "$build/mjref" "$parity/scenes/$scene.xml" bodies "$parity/golden/$scene.bodies.txt"
  "$build/mjref" "$parity/scenes/$scene.xml" "$steps" "$every" "$parity/golden/$scene.floor.txt" 1e-9
  mkdir -p "$parity/mjb"
  "$build/mjref" "$parity/scenes/$scene.xml" mjb "$parity/mjb/$scene.mjb"
  echo "$scene: $(($(wc -l < "$parity/golden/$scene.txt") - 1)) frames"
done

# Inverse dynamics on a few scenes (parity/inverse.txt): qfrc_inverse after
# each step.
grep -v '^#' "$parity/inverse.txt" | while read -r scene steps _; do
  [ -n "$scene" ] || continue
  "$build/mjref" "$parity/scenes/$scene.xml" inverse "$steps" "$parity/golden/$scene.inverse.txt"
  echo "$scene: inverse dynamics"
done
