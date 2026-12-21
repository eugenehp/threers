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
# A scene this MuJoCo cannot load or run keeps its old references and makes
# the script exit 1 once the others are written.
#
# Run it on Linux (GCC, libstdc++, glibc): the port follows MuJoCo as that
# toolchain builds it — libstdc++'s unordered_map order (mesh polygons),
# std::hash and nth_element, and glibc's libm, which Rust's f64 functions
# call on Linux. On macOS (libc++, Apple's libm) the references differ in
# the last bits and in hash order, so some scenes fail spuriously. From a
# Mac, run it in an Ubuntu container with gcc, cmake, ninja and rustup, and
# run the parity test there too.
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
# MuJoCo's first-party plugins, which some scenes use. Each is its own
# target, built on its own: one a checkout does not have (elasticity went
# with MuJoCo 4) must not keep the others from being built. Since MuJoCo 4
# they land in lib/mujoco_plugin.
for plugin in elasticity actuator sensor sdf_plugin; do
  ninja -C "$build" "$plugin" >/dev/null 2>&1 || true
done
if [ -d "$build/lib/mujoco_plugin" ]; then
  export MUJOCO_PLUGIN_DIR="$build/lib/mujoco_plugin"
else
  export MUJOCO_PLUGIN_DIR="$build/lib"
fi
cc -O2 -Wall -ffp-contract=off -I"$mujoco/include" "$parity/mjref.c" -L"$build/lib" -lmujoco \
  -Wl,-rpath,"$build/lib" -lm -o "$build/mjref"

# A scene MuJoCo cannot load (or run) is reported and its old references are
# left as they were; the others are still written, and the script fails at
# the end naming the scenes it could not do.
failed=()
mkdir -p "$parity/mjb"
new=$(mktemp -d)
trap 'rm -rf "$new"' EXIT
while read -r scene steps every _; do
  [ -n "$scene" ] || continue
  if "$build/mjref" "$parity/scenes/$scene.xml" "$steps" "$every" "$new/$scene.txt" </dev/null \
    && "$build/mjref" "$parity/scenes/$scene.xml" bodies "$new/$scene.bodies.txt" </dev/null \
    && "$build/mjref" "$parity/scenes/$scene.xml" "$steps" "$every" "$new/$scene.floor.txt" 1e-9 </dev/null \
    && "$build/mjref" "$parity/scenes/$scene.xml" mjb "$new/$scene.mjb" </dev/null; then
    mv "$new/$scene.txt" "$new/$scene.bodies.txt" "$new/$scene.floor.txt" "$parity/golden/"
    mv "$new/$scene.mjb" "$parity/mjb/"
    echo "$scene: $(($(wc -l < "$parity/golden/$scene.txt") - 1)) frames"
  else
    echo "$scene: FAILED" >&2
    failed+=("$scene")
  fi
done < <(grep -v '^#' "$parity/manifest.txt")

# Inverse dynamics on a few scenes (parity/inverse.txt): qfrc_inverse after
# each step.
while read -r scene steps _; do
  [ -n "$scene" ] || continue
  if "$build/mjref" "$parity/scenes/$scene.xml" inverse "$steps" "$new/$scene.inverse.txt" </dev/null; then
    mv "$new/$scene.inverse.txt" "$parity/golden/"
    echo "$scene: inverse dynamics"
  else
    echo "$scene: inverse dynamics FAILED" >&2
    failed+=("$scene (inverse)")
  fi
done < <(grep -v '^#' "$parity/inverse.txt")

# Rays against flexes, lights and skins (parity/rayflex.txt, lights.txt,
# skins.txt), each in its own mjref form; lights and skins also as MJB.
for kind in rayflex lights skins; do
  while read -r scene steps _; do
    [ -n "$scene" ] || continue
    if "$build/mjref" "$parity/scenes/$scene.xml" "$kind" "$steps" "$new/$scene.$kind.txt" </dev/null \
      && { [ "$kind" = rayflex ] || "$build/mjref" "$parity/scenes/$scene.xml" mjb "$new/$scene.mjb" </dev/null; }; then
      mv "$new/$scene.$kind.txt" "$parity/golden/"
      [ "$kind" = rayflex ] || mv "$new/$scene.mjb" "$parity/mjb/"
      echo "$scene: $kind"
    else
      echo "$scene: $kind FAILED" >&2
      failed+=("$scene ($kind)")
    fi
  done < <(grep -v '^#' "$parity/$kind.txt")
done

if [ ${#failed[@]} -gt 0 ]; then
  echo "parity-reference: ${#failed[@]} failed: ${failed[*]}" >&2
  exit 1
fi
