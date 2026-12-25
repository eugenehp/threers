#!/usr/bin/env bash
set -euo pipefail
# Build the quadruped robot demo for the browser into web/pkg-quadruped.
# Requires: rustup target add wasm32-unknown-unknown && cargo install wasm-bindgen-cli
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT"

PROFILE="${PROFILE:-release}"
FLAG=""; DIR="${CARGO_TARGET_DIR:-target}/wasm32-unknown-unknown/debug"
if [ "$PROFILE" = "release" ]; then FLAG="--release"; DIR="${CARGO_TARGET_DIR:-target}/wasm32-unknown-unknown/release"; fi

echo "==> Building threers-quadruped ($PROFILE) for wasm32-unknown-unknown..."
cargo build --target wasm32-unknown-unknown -p threers-quadruped --lib $FLAG

echo "==> Generating JS bindings into web/pkg-quadruped..."
wasm-bindgen "$DIR/threers_quadruped.wasm" --target web --out-dir web/pkg-quadruped --no-typescript

# Same browser-compat fix web/post-build.sh applies to the main package: wgpu
# 0.20 asks for `maxInterStageShaderComponents`, which current WebGPU removed and
# which Safari rejects outright.
echo "==> Patching requestDevice limits..."
node -e '
const fs = require("fs");
const p = "web/pkg-quadruped/threers_quadruped.js";
let s = fs.readFileSync(p, "utf8");
const re = /(__wbg_requestDevice_[a-f0-9]+: function\(arg0, arg1\) \{)[\s\S]*?const ret = arg0\.requestDevice\(arg1\);/;
if (re.test(s)) {
  s = s.replace(re, `$1
            if (arg1) {
                const desc = { ...arg1 };
                if (desc.requiredLimits) {
                    const _rl = {};
                    for (const [_k, _v] of Object.entries(desc.requiredLimits)) {
                        if (_k !== "maxInterStageShaderComponents") _rl[_k] = _v;
                    }
                    if (Object.keys(_rl).length) desc.requiredLimits = _rl;
                    else delete desc.requiredLimits;
                }
                delete desc.maxInterStageShaderComponents;
                arg1 = desc;
            }
            const ret = arg0.requestDevice(arg1);`);
  fs.writeFileSync(p, s);
  console.log("    patched");
} else { console.log("    already patched or pattern absent"); }
'
echo "==> Done. Serve with:  python3 -m http.server -d web 8080"
echo "    then open http://localhost:8080/quadruped.html (after: bash web/scripts/site-media.sh fetch)"
