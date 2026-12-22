#!/usr/bin/env bash
# The parity image's commands (see parity/Dockerfile), run in the threers
# checkout mounted at /threers:
#
#   test       the parity tests (threers-physics with `mujoco`)
#   reference  rewrite the references from this image's MuJoCo: for every
#              scene in parity/manifest.txt its trajectory (golden/<scene>.txt),
#              compiled masses (.bodies.txt), noise floor (.floor.txt, every
#              qpos nudged by up to 1e-9) and MJB (mjb/<scene>.mjb); inverse
#              dynamics (inverse.txt), rays against flexes (rayflex.txt),
#              lights (lights.txt) and skins (skins.txt) likewise. A scene
#              MuJoCo cannot load keeps its old references and the command
#              fails once the others are written.
#   layout     rewrite src/mj/mjb_layout.txt for this MuJoCo
#   mjref ...  the reference tool itself
set -euo pipefail
parity=/threers/crates/threers-physics/parity
# (Scenes by their paths from here: MuJoCo records their assets' paths.)
cd "$parity"
cmd=${1:-test}
shift || true

case "$cmd" in
  test)
    exec cargo test --release --manifest-path /threers/crates/threers-physics/Cargo.toml \
      --features mujoco --test parity "$@" -- --nocapture
    ;;
  layout)
    mjb-layout > /threers/crates/threers-physics/src/mj/mjb_layout.txt
    ;;
  mjref)
    exec mjref "$@"
    ;;
  reference)
    failed=()
    mkdir -p "$parity/mjb"
    new=$(mktemp -d)
    trap 'rm -rf "$new"' EXIT
    while read -r scene steps every _; do
      [ -n "$scene" ] || continue
      if [ $# -gt 0 ] && [[ " $* " != *" $scene "* ]]; then continue; fi
      if mjref "scenes/$scene.xml" "$steps" "$every" "$new/$scene.txt" </dev/null \
        && mjref "scenes/$scene.xml" bodies "$new/$scene.bodies.txt" </dev/null \
        && mjref "scenes/$scene.xml" "$steps" "$every" "$new/$scene.floor.txt" 1e-9 </dev/null \
        && mjref "scenes/$scene.xml" mjb "$new/$scene.mjb" </dev/null; then
        mv "$new/$scene.txt" "$new/$scene.bodies.txt" "$new/$scene.floor.txt" "$parity/golden/"
        mv "$new/$scene.mjb" "$new/$scene.mjb.plugins" "$parity/mjb/"
        echo "$scene: $(($(wc -l < "$parity/golden/$scene.txt") - 1)) frames"
      else
        echo "$scene: FAILED" >&2
        failed+=("$scene")
      fi
    done < <(grep -v '^#' "$parity/manifest.txt")
    for kind in inverse rayflex lights skins; do
      while read -r scene steps _; do
        [ -n "$scene" ] || continue
        if [ $# -gt 0 ] && [[ " $* " != *" $scene "* ]]; then continue; fi
        if mjref "scenes/$scene.xml" "$kind" "$steps" "$new/$scene.$kind.txt" </dev/null \
          && { [ "$kind" = inverse ] || [ "$kind" = rayflex ] || mjref "scenes/$scene.xml" mjb "$new/$scene.mjb" </dev/null; }; then
          mv "$new/$scene.$kind.txt" "$parity/golden/"
          if [ -e "$new/$scene.mjb" ]; then mv "$new/$scene.mjb" "$new/$scene.mjb.plugins" "$parity/mjb/"; fi
          echo "$scene: $kind"
        else
          echo "$scene: $kind FAILED" >&2
          failed+=("$scene ($kind)")
        fi
      done < <(grep -v '^#' "$parity/$kind.txt")
    done
    if [ ${#failed[@]} -gt 0 ]; then
      echo "reference: ${#failed[@]} failed: ${failed[*]}" >&2
      exit 1
    fi
    ;;
  *)
    echo "usage: parity [test|reference [scene...]|layout|mjref ...]" >&2
    exit 2
    ;;
esac
