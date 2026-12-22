#!/usr/bin/env bash
set -euo pipefail

# Bind the `Math.*` imports in wasm-bindgen's JS glue (js_sys::Math::sin etc.,
# which the shim's math kernels call) to the functions themselves, instead of
# wasm-bindgen's `function(arg0) { const ret = Math.sin(arg0); return ret; }`.
# V8 calls a builtin imported directly about twice as fast (~8 vs ~16 ns a
# call), and it is the same function, so every result is the same to the bit.
# (Rust's libm can't stand in: it differs from Node 26's Math.* by an ulp on
# 0.1–5% of inputs, for every one of these functions.)
#
#   web/scripts/bind-math-imports.sh web/pkg/threers.js
#
# web/build.sh runs it on every build, and CI on the package the JS tests use;
# crates/threers-js/test/math-imports.test.mjs checks the result.

glue="${1:?usage: bind-math-imports.sh <wasm-bindgen glue .js>}"
perl -0pi -e 's/(__wbg_(sin|cos|tan|asin|acos|atan2|exp|log|pow)_[0-9a-f]+): function\(([a-z0-9, ]*)\) \{\s*const ret = Math\.\2\(\3\);\s*return ret;\s*\}/$1: Math.$2/g' "$glue"
if grep -q "const ret = Math\.sin(" "$glue"; then
    echo "bind-math-imports.sh: Math.sin import still wrapped in $glue; update the rewrite for this wasm-bindgen" >&2
    exit 1
fi
