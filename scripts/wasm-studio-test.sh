#!/usr/bin/env bash
# Builds the wasm package with the `studio-js` bindings alone and runs them in
# Node: solids and their files, skeletons, bent pictures, sculpting and fire,
# then parts made step by step, assemblies, drawings, sheet metal, moulds,
# milling and painting.
#
#   scripts/wasm-studio-test.sh
#
# Needs the wasm32-unknown-unknown target, a wasm-bindgen CLI of the version in
# Cargo.lock, and Node. Builds into CARGO_TARGET_DIR, or target-wasm-studio.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target-wasm-studio}"
cargo build --release --target wasm32-unknown-unknown --lib \
    --no-default-features --features studio-js
OUT="$CARGO_TARGET_DIR/wasm-studio-pkg"
rm -rf "$OUT"
wasm-bindgen --target nodejs --out-dir "$OUT" \
    "$CARGO_TARGET_DIR/wasm32-unknown-unknown/release/threers.wasm"
node tests/wasm_studio/check.cjs "$OUT"
