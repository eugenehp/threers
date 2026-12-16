#!/usr/bin/env bash
# Build the browser benchmark and drop it where the page expects it.
#
#   crates/threers-physics-bench/build.sh
#   python3 -m http.server --directory web 8080
#   open http://localhost:8080/physics-bench/
#
# Plain `--release` (opt-level 3), not the size-tuned `release-wasm` profile:
# a benchmark of float loops should not time `opt-level = "z"`.
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
out="$root/web/pkg-physics-bench"
target="${CARGO_TARGET_DIR:-$root/target}"
. "$root/scripts/wasm-bindgen-cli.sh"
use_matching_wasm_bindgen "$root"
cargo build \
  --manifest-path "$root/crates/threers-physics-bench/Cargo.toml" \
  --target wasm32-unknown-unknown \
  --release
wasm-bindgen \
  "$target/wasm32-unknown-unknown/release/threers_physics_bench.wasm" \
  --target web \
  --no-typescript \
  --out-dir "$out" \
  --out-name threers_physics_bench
echo
echo "Built -> web/pkg-physics-bench/  ($(du -h "$out/threers_physics_bench_bg.wasm" | cut -f1))"
echo "Serve:  python3 -m http.server --directory $root/web 8080"
echo "Open:   http://localhost:8080/physics-bench/"
