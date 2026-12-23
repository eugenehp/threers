#!/bin/zsh
# Builds the pool game for the browser into web/pkg-pool/, and with SERVE=1
# serves web/ on 0.0.0.0 (PORT, default 8787), uncached:
#
#   web/pool/build.sh
#   SERVE=1 web/pool/build.sh   # then open http://<host>:8787/pool/
#
# The game is examples/pool/game.rs and examples/pool/physics.rs, the same
# code `cargo run --example pool` runs, through crates/threers-pool.
set -eu
here=${0:A:h}
root=${here:h:h}
. "$root/scripts/wasm-bindgen-cli.sh"
use_matching_wasm_bindgen "$root"
target=${CARGO_TARGET_DIR:-$root/target}
out="$root/web/pkg-pool"
# Without threers' own JS bindings, which would keep everything they reach
# (geometry nodes, loaders, the SVG renderer) for a game that calls none of
# it; and with the size profile, the game's crate at opt-level 3 (Cargo.toml).
export RUSTFLAGS="${RUSTFLAGS:-} --cfg threers_no_js_bindings"
cargo build -p threers-pool --target wasm32-unknown-unknown --profile release-wasm
wasm-bindgen --target web --no-typescript --remove-name-section --remove-producers-section \
  --out-dir "$out" "$target/wasm32-unknown-unknown/release-wasm/threers_pool.wasm"
# The flags are the features wasm-bindgen's output uses, which wasm-opt will
# not assume (web/build.sh).
if command -v wasm-opt >/dev/null; then
  wasm-opt --enable-bulk-memory --enable-bulk-memory-opt --enable-reference-types \
    --enable-nontrapping-float-to-int --enable-sign-ext --enable-mutable-globals \
    --enable-multivalue -Oz -o "$out/threers_pool_bg.wasm.opt" "$out/threers_pool_bg.wasm"
  mv "$out/threers_pool_bg.wasm.opt" "$out/threers_pool_bg.wasm"
else
  echo "(no wasm-opt: brew install binaryen)"
fi
# The HUD and the numbers on the balls are drawn in these, which start()
# fetches: a browser has no font files to read. Cut down to what the game
# writes (ASCII, the middle dot, ▶ and ▼: 1.4 MB to about 40 KB) where
# fontTools is installed (pip install fonttools), else copied whole.
fonts=("$root/src/openscad/DejaVuSans.ttf" "$root/web/ui-demo/DejaVuSans-Bold.ttf")
for f in $fonts; do
  if command -v pyftsubset >/dev/null; then
    pyftsubset "$f" --unicodes="U+0020-007E,U+00B7,U+25B6,U+25BC" \
      --layout-features=kern --no-hinting --output-file="$out/${f:t}"
  else
    cp "$f" "$out/"
  fi
done
echo "built web/pkg-pool/"
if [[ -n "${SERVE:-}" ]]; then
  exec python3 "$root/web/ui-demo/serve.py" "$root/web" "${PORT:-8787}"
fi
