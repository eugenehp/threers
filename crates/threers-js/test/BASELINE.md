# Test baseline

The suites in this directory with a debug **mini** wasm in web/pkg, and with
skips turned into failures:

    web/scripts/build-test-pkg.sh
    THREERS_REQUIRE_PKG=1 node --test 'crates/threers-js/test/*.test.mjs'

Recorded 2026-12-16, after the Color kernels moved to Rust (the suites that
lift `Color` out of the shim take them from `shim-kernels.mjs`). Every file
passes; nothing skipped except where noted. `FULL=1 web/scripts/build-test-pkg.sh`
builds wasm-full instead: the same table, except where the last column says.

| file | tests | pass | fail | skipped | FULL=1 |
|---|---:|---:|---:|---:|---|
| animation-parity.test.mjs | 20 | 20 | 0 | 0 | same |
| color-parity.test.mjs | 11 | 11 | 0 | 0 | same |
| curves-parity.test.mjs | 27 | 27 | 0 | 0 | same |
| exporters.test.mjs | 8 | 8 | 0 | 0 | same |
| extras-wasm.test.mjs | 8 | 8 | 0 | 0 | same |
| fur.test.mjs | 5 | 5 | 0 | 0 | same |
| glass-and-shadow-settings.test.mjs | 3 | 3 | 0 | 0 | same |
| interleaved-parity.test.mjs | 26 | 26 | 0 | 0 | same |
| lod.test.mjs | 8 | 8 | 0 | 0 | same |
| math-parity.test.mjs | 23 | 23 | 0 | 0 | same |
| mesh-builder.test.mjs | 4 | 4 | 0 | 0 | same |
| orbit-controls.test.mjs | 3 | 3 | 0 | 0 | same |
| package.test.mjs | 3 | 2 | 0 | 1 (dist/mini and dist/full are staged by the npm build, not by build-test-pkg.sh) | same |
| postfx-passes.test.mjs | 13 | 13 | 0 | 0 | same |
| primitives.test.mjs | 32 | 32 | 0 | 0 | same |
| quad-topology.test.mjs | 9 | 9 | 0 | 0 | same |
| quad-view-controls.test.mjs | 5 | 5 | 0 | 0 | same |
| raycaster-parity.test.mjs | 19 | 19 | 0 | 0 | 22 tests, 22 pass |
| scene-mirror.test.mjs | 17 | 17 | 0 | 0 | same |
| shapes-parity.test.mjs | 8 | 8 | 0 | 0 | same |
| shim-glue-audit.test.mjs | 3 | 3 | 0 | 0 (needs no wasm) | same |
| svg-renderer.test.mjs | 13 | 13 | 0 | 0 | same |
| texture-binding.test.mjs | 27 | 27 | 0 | 0 | same |
| transform-controls.test.mjs | 50 | 50 | 0 | 0 | same |
| webgl-renderer.test.mjs | 25 | 25 | 0 | 0 | same |
