#!/usr/bin/env bash
# Build threers twice, WebGPU-only and with the WebGL2 fallback, side by side,
# for `threers-loader.js` to choose between at run time:
#
#   web/scripts/build-dual.sh OUT_DIR          (VARIANT=mini by default)
#   VARIANT=full SIMD=1 web/scripts/build-dual.sh dist/
#
# OUT_DIR/threers/     shim + WebGPU-only wasm (small: ~1.6 MiB mini)
# OUT_DIR/threers-gl/  shim + WebGPU-and-WebGL2 wasm (~5.4 MiB mini)
# OUT_DIR/threers-loader.js
#
# One wasm cannot load its WebGL2 backend later: wgpu compiles its backends
# into the binary, and the shim's imports bind to one wasm-bindgen glue
# module. So the fallback is a second build, fetched only by browsers that
# need it. A page that would rather ship one build uses WEBGL=1 ./web/build.sh
# and `WebGLRenderer.create(canvas, { backend })`.
#
# Every other build flag (VARIANT, SIMD, SPLATS, ...) applies to both halves.
# Also writes OUT_DIR/*/pkg/threers_bg.wasm.gz for hosts that will not gzip.
set -euo pipefail
OUT="${1:?usage: build-dual.sh OUT_DIR}"
WEB="$(cd "$(dirname "$0")/.." && pwd)"
ROOT="$(dirname "$WEB")"
export VARIANT="${VARIANT:-mini}"
mkdir -p "$OUT"
OUT="$(cd "$OUT" && pwd)"

for v in webgpu webgl; do
  dst="$OUT/threers"; [ "$v" = webgl ] && dst="$OUT/threers-gl"
  echo "==> building threers $VARIANT ($v)"
  if [ "$v" = webgl ]; then (cd "$ROOT" && WEBGL=1 ./web/build.sh); else (cd "$ROOT" && WEBGL= ./web/build.sh); fi
  rm -rf "$dst" && mkdir -p "$dst/deps" "$dst/pkg"
  cp "$WEB/threejs-shim.js" "$WEB/video-export.js" "$dst/"
  [ -f "$WEB/features.js" ] && cp "$WEB/features.js" "$dst/"
  cp "$WEB/deps/"*.js "$dst/deps/"
  cp -R "$WEB/pkg/." "$dst/pkg/"
  gzip -9 -k -f "$dst/pkg/threers_bg.wasm"
  echo "    $dst ($(du -h "$dst/pkg/threers_bg.wasm" | cut -f1) wasm)"
done
cp "$WEB/threers-loader.js" "$OUT/"
echo "==> $OUT/threers-loader.js"
