#!/usr/bin/env bash
# The landing page's live scene draws with the mini build (core renderer,
# WebGPU only: ~1.6 MB over the wire against the full build's ~3.6 MB; with
# the WebGL2 backend it was 2.15 MB, and a browser without WebGPU keeps the
# pictures instead).
# Build it with web/build.sh, then stage it in web/hero/ as the npm package
# stages its variants (crates/threers-js/build.sh): the shim and its addons
# beside a pkg/ of their own, so web/pkg can hold the full build after.
#
#   bash web/build-hero.sh     # → web/hero/ (and leaves the mini build in web/pkg)
#
# The wasm is renamed threers_hero_bg.wasm, so the site staging's content
# hashing (which goes by file name) tells it from the full build's.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
WEB="$ROOT/web"
DEST="$WEB/hero"
cd "$ROOT"

WEBGL= VARIANT=mini bash "$WEB/build.sh"

rm -rf "$DEST"
mkdir -p "$DEST/pkg"
cp "$WEB/threejs-shim.js" "$WEB/video-export.js" "$DEST/"
[ -f "$WEB/video-export-worker.js" ] && cp "$WEB/video-export-worker.js" "$DEST/"
[ -f "$WEB/features.js" ] && cp "$WEB/features.js" "$DEST/"
for addon in mesh-bvh-addon.js bvh-csg-addon.js nurbs-addon.js \
             mesh-bvh-impl.js mesh-bvh-stub.js bvh-csg-impl.js bvh-csg-stub.js \
             nurbs-impl.js nurbs-stub.js webgpu-limit-patch.js; do
    [ -f "$WEB/$addon" ] && cp "$WEB/$addon" "$DEST/$addon"
done
[ -d "$WEB/deps" ] && { mkdir -p "$DEST/deps"; cp -R "$WEB/deps/." "$DEST/deps/"; }
cp "$WEB/pkg/threers.js" "$DEST/pkg/"
cp "$WEB/pkg/threers_bg.wasm" "$DEST/pkg/threers_hero_bg.wasm"
# The glue's default URL for its wasm, the one place it names the file.
node -e '
const fs = require("fs"), f = process.argv[1];
const s = fs.readFileSync(f, "utf8"), t = s.replaceAll("threers_bg.wasm", "threers_hero_bg.wasm");
if (t === s) { console.error("web/build-hero.sh: the glue no longer names threers_bg.wasm"); process.exit(1); }
fs.writeFileSync(f, t);
' "$DEST/pkg/threers.js"
echo "==> web/hero/: mini build, $(wc -c < "$DEST/pkg/threers_hero_bg.wasm" | tr -d ' ') bytes of wasm"
