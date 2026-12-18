#!/usr/bin/env bash
set -euo pipefail

# Build the wasm package the crates/threers-js/test/*.test.mjs suites run
# against: a debug build, into web/pkg, through web/build.sh.
#
#   web/scripts/build-test-pkg.sh          — mini (--no-default-features --features render,audio)
#   FULL=1 web/scripts/build-test-pkg.sh   — wasm-full
#
# Then run the suites with the skips turned into failures:
#
#   THREERS_REQUIRE_PKG=1 node --test 'crates/threers-js/test/*.test.mjs'
#
# (A bare directory argument is one file to Node 26's runner, and fails.)
#
# The cargo build goes to target-shimtest/ inside the repo: other sessions
# build in this repo at the same time, and two cargo runs sharing one target
# directory corrupt it.

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="$ROOT/target-shimtest"
# Debug: the suites test behaviour, and a release-wasm build takes minutes.
export PROFILE=debug
# wasm-opt on a debug module is slow and changes nothing a test reads.
export WASM_OPT="${WASM_OPT:-0}"

if [ "${FULL:-}" = "1" ]; then
    export VARIANT=full
else
    export VARIANT=mini
fi

bash "$ROOT/web/build.sh"
