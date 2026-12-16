#!/bin/zsh
# Builds the whiteboard for the browser into web/pkg-whiteboard/, and with
# SERVE=1 serves web/ on 0.0.0.0 (PORT, default 8787), uncached:
#
#   web/whiteboard/build.sh
#   SERVE=1 web/whiteboard/build.sh   # then open http://<host>:8787/whiteboard/
#
# The board is examples/whiteboard_app.inc, the same code the native example
# runs; it is drawn on the CPU and needs no WebGPU.
set -eu
here=${0:A:h}
root=${here:h:h}
. "$root/scripts/wasm-bindgen-cli.sh"
use_matching_wasm_bindgen "$root"
target=${CARGO_TARGET_DIR:-$root/target}
out="$root/web/pkg-whiteboard"
# wasm SIMD: the overlay's rasteriser is the hot loop.
export RUSTFLAGS="${RUSTFLAGS:-} -C target-feature=+simd128"
cargo build -p threers-whiteboard-web --target wasm32-unknown-unknown --release
wasm-bindgen --target web --no-typescript --out-dir "$out" \
  "$target/wasm32-unknown-unknown/release/threers_whiteboard_web.wasm"
# The face text is drawn in: a browser has no font files to read.
cp "$root/src/openscad/DejaVuSans.ttf" "$out/"
# and its bold, for bold text (on screen and in the exports)
cp "$root/web/ui-demo/DejaVuSans-Bold.ttf" "$out/"
echo "built web/pkg-whiteboard/"
if [[ -n "${SERVE:-}" ]]; then
  exec python3 "$root/web/ui-demo/serve.py" "$root/web" "${PORT:-8787}"
fi
