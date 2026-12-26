#!/usr/bin/env bash
# Build every demo the gallery (web/examples/index.html) links, then stage the
# lot as one static site in site/ — what .github/workflows/pages.yml publishes.
#
#   web/build-site.sh                    # → site/, for a host serving it at /
#   BASE=/threers web/build-site.sh      # → site/, for a project site at /threers/
#   python3 -m http.server --directory site 8080
#
# One wasm for all the threers pages: `full` plus WebGL2 (browsers without
# WebGPU), splats, WebXR and the node editor, split into a main module and
# chunks each page loads as it needs them. The demos with a wasm of their
# own are built by their own scripts, unchanged. Needs zsh for the three that
# are zsh scripts, and node for the post-build and the staging.
#
# BASE, OUT, MINIFY and STRICT go to web/scripts/stage-site.mjs. SKIP_BUILD=1
# stages whatever is built already.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

if [ "${SKIP_BUILD:-}" != "1" ]; then
    # Once here, so every script below finds the matching CLI on PATH.
    . "$ROOT/scripts/wasm-bindgen-cli.sh"
    use_matching_wasm_bindgen "$ROOT"

    # Through their interpreters: not every one is checked in executable.
    # Split into chunks a page loads only when it uses them
    # (web/scripts/split-wasm.mjs).
    # WebGL2 compiles shaders translated ahead where there is a recording
    # (web/glsl/threers_glsl.bin, from the site-media release: see
    # web/scripts/site-media.sh), and translates them in the browser otherwise.
    GLSL_FLAG=
    [ -f web/glsl/threers_glsl.bin ] && GLSL_FLAG=1
    GLSL=$GLSL_FLAG SPLIT=1 VARIANT=full WEBGL=1 SPLATS=1 XR=1 UI=1 bash web/build.sh
    bash web/build-probe.sh
    bash crates/threers-ocean/build.sh
    bash crates/threers-quadruped/build.sh
    bash crates/threers-fem/build-web.sh
    bash crates/threers-mechanism-tour/build.sh
    bash crates/threers-physics-bench/build.sh
    zsh web/swipe-demo/build.sh
    zsh web/ui-demo/build.sh
    zsh web/whiteboard/build.sh
    zsh web/pool/build.sh
    zsh crates/threers-motion-reel/build-web.sh
fi

node web/scripts/stage-site.mjs
