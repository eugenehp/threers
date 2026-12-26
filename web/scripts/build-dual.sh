#!/usr/bin/env bash
# Build threers twice, WebGPU-only and with the WebGL2 fallback, side by side,
# for `threers-loader.js` to choose between at run time:
#
#   web/scripts/build-dual.sh OUT_DIR          (VARIANT=mini by default)
#   VARIANT=full SIMD=1 web/scripts/build-dual.sh dist/
#
# OUT_DIR/threers/     shim + WebGPU-only wasm (mini on 0.1.8: 5.35 MiB, 1.73 MB brotli)
# OUT_DIR/threers-gl/  shim + WebGPU-and-WebGL2 wasm (7.03 MiB, 2.26 MB brotli)
# OUT_DIR/threers-loader.js
#
# One wasm cannot load its WebGL2 backend later: wgpu compiles its backends
# into the binary, and the shim's imports bind to one wasm-bindgen glue
# module. So the fallback is a second build, fetched only by browsers that
# need it. A page that would rather ship one build uses WEBGL=1 ./web/build.sh
# and `WebGLRenderer.create(canvas, { backend })`.
#
# Every other build flag (VARIANT, SIMD, SPLATS, ...) applies to both halves.
# GLSL=1 (WebGL2's shaders translated ahead) applies to the WebGL2 half only.
# Also writes OUT_DIR/*/pkg/threers_bg.wasm.gz for hosts that will not gzip.
#
# MINIFY=1 minifies the JavaScript each half ships (the shim, the wasm-bindgen
# glue, video-export.js; about 1.9 MB raw, half that minified) with esbuild,
# through npx. Pages that bundle threers (Vite, Rollup) minify it themselves.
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
  if [ "$v" = webgl ]; then (cd "$ROOT" && WEBGL=1 bash ./web/build.sh); else (cd "$ROOT" && WEBGL= GLSL= GLSL_RECORD= bash ./web/build.sh); fi
  rm -rf "$dst" && mkdir -p "$dst/deps" "$dst/pkg"
  cp "$WEB/threejs-shim.js" "$WEB/video-export.js" "$dst/"
  [ -f "$WEB/features.js" ] && cp "$WEB/features.js" "$dst/"
  cp "$WEB/deps/"*.js "$dst/deps/"
  cp -R "$WEB/pkg/." "$dst/pkg/"
  gzip -9 -k -f "$dst/pkg/threers_bg.wasm"
  if [ "${MINIFY:-}" = "1" ]; then
    for js in "$dst/threejs-shim.js" "$dst/video-export.js" "$dst/pkg/threers.js"; do
      # each file alone: their relative imports of one another stay as they are
      npx --yes esbuild "$js" --minify --format=esm --log-level=warning --outfile="$js.min" && mv "$js.min" "$js"
    done
  fi
  echo "    $dst ($(du -h "$dst/pkg/threers_bg.wasm" | cut -f1) wasm)"
done
cp "$WEB/threers-loader.js" "$OUT/"
echo "==> $OUT/threers-loader.js"
