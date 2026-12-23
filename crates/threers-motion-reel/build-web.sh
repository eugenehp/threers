#!/bin/zsh
# Builds the motion reel for the browser into web/pkg-motion-reel/, for
# web/examples/motion-reel.html, and with SERVE=1 serves web/ on 0.0.0.0
# (PORT, default 8787), uncached:
#
#   crates/threers-motion-reel/build-web.sh
#   SERVE=1 crates/threers-motion-reel/build-web.sh   # then open http://<host>:8787/examples/motion-reel.html
#
# The scene is examples/motion_reel/reel.rs, the same code
# `cargo run --example motion_reel` renders to files.
set -eu
here=${0:A:h}
root=${here:h:h}
. "$root/scripts/wasm-bindgen-cli.sh"
use_matching_wasm_bindgen "$root"
target=${CARGO_TARGET_DIR:-$root/target}
out="$root/web/pkg-motion-reel"
# Plain `--release` (opt-level 3), not the size-tuned `release-wasm`: every
# frame lays the reel out and animates its text, and building it encodes and
# decodes the video card, all loops `z` would leave scalar. Without threers'
# own JS bindings, which the page calls none of.
export RUSTFLAGS="${RUSTFLAGS:-} --cfg threers_no_js_bindings -C target-feature=+simd128"
cargo build -p threers-motion-reel --target wasm32-unknown-unknown --release
wasm-bindgen --target web --no-typescript --remove-name-section --remove-producers-section \
  --out-dir "$out" "$target/wasm32-unknown-unknown/release/threers_motion_reel.wasm"
# The reel's text is drawn in these, which the page fetches: a browser has
# no font files to read. Cut down to ASCII where fontTools is installed
# (pip install fonttools), else copied whole.
fonts=("$root/src/openscad/DejaVuSans.ttf" "$root/web/ui-demo/DejaVuSans-Bold.ttf")
for f in $fonts; do
  if command -v pyftsubset >/dev/null; then
    pyftsubset "$f" --unicodes="U+0020-007E" \
      --layout-features=kern --no-hinting --output-file="$out/${f:t}"
  else
    cp "$f" "$out/"
  fi
done
echo "built web/pkg-motion-reel/ ($(du -h "$out/threers_motion_reel_bg.wasm" | cut -f1))"
if [[ -n "${SERVE:-}" ]]; then
  exec python3 "$root/web/ui-demo/serve.py" "$root/web" "${PORT:-8787}"
fi
