#!/usr/bin/env bash
# Fails if code that ends up in a browser calls a std function that only
# panics there (`Instant::now`, `thread::spawn`, …: scripts/browser-lint/
# clippy.toml). They compile for wasm32 and work in every native test, then
# take the whole page down the first time they run: a press in a text field
# did, through its double-click clock.
#
# Clippy reads the wasm build itself, so code under
# `cfg(not(target_arch = "wasm32"))` is not looked at. A call the browser
# never reaches (behind a thread count of one, say) says so where it is:
#
#   #[allow(clippy::disallowed_methods, reason = "one thread on wasm32")]
#
#   scripts/check-browser-safe.sh
#
# Needs: rustup target add wasm32-unknown-unknown; rustup component add clippy
set -euo pipefail
cd "$(dirname "$0")/.."
export CLIPPY_CONF_DIR="$PWD/scripts/browser-lint"
# Every crate a page loads, each with what its page's build turns on. Warnings
# rather than errors, so one crate's do not hide those built on it.
out=$(cargo clippy --color never --target wasm32-unknown-unknown --lib \
    -p threers -p threers-ui -p threers-ui-demo -p threers-swipe-web \
    -p threers-whiteboard-web -p threers-pool -p threers-motion-reel \
    -p threers-fem -p threers-mechanism-tour -p threers-physics-bench \
    -p threers-quadruped -p threers-ocean -p threers-robot-arm -p threers-hop \
    -p threers-ecs \
    --features threers/wasm-full,threers/webgl,threers/mesh-bvh,threers-fem/wasm \
    -- -A clippy::all -W clippy::disallowed_methods 2>&1) || {
    echo "$out"
    exit 1
}
found=$(grep -A8 'use of a disallowed method' <<<"$out" || true)
if [[ -n "$found" ]]; then
    echo "$found"
    echo
    echo "These panic in a browser and stop the page: see scripts/browser-lint/clippy.toml."
    exit 1
fi
echo "nothing here calls a std function a browser lacks"
