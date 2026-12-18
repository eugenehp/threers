// The wasm kernels behind the shim's value types (`Color`, and the math
// types as they move to Rust), for tests that lift classes out of
// web/threejs-shim.js and run them with `new Function`: every `shim*` export
// of a real wasm build (`THREERS_PKG_DIR`, else web/pkg), plus the shim's
// `_shimScratch()`. Pass `names` as the function's parameters and `values` as
// its arguments.
//
// Null when there is no build; with `THREERS_REQUIRE_PKG` set, that throws.

import { existsSync, readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const repo = join(dirname(fileURLToPath(import.meta.url)), '../../..');

/// The shim's top-level helpers `BufferAttribute` and `BufferGeometry` call
/// into the attribute kernels through: extract these ahead of them.
export const ATTRIBUTE_HELPERS = [
  '_elementsPut', '_attrKernelSet', '_K_F32', '_K_F64', '_K_I8', '_K_U8', '_K_I16', '_K_U16', '_K_I32', '_K_U32',
  '_ARRAY_KINDS', '_arrayKind', '_attrKind', '_attrKernels', '_attrLayout', '_attrGet', '_attrPut', '_attrTransform',
  '_attrValues', '_attrUpdate',
];

export async function shimKernels() {
  const pkgDir = process.env.THREERS_PKG_DIR || join(repo, 'web/pkg');
  const js = join(pkgDir, 'threers.js'), wasm = join(pkgDir, 'threers_bg.wasm');
  if (!existsSync(js) || !existsSync(wasm)) {
    if (process.env.THREERS_REQUIRE_PKG) throw new Error(`THREERS_REQUIRE_PKG is set, but there is no wasm build in ${pkgDir}`);
    return null;
  }
  const pkg = await import(pathToFileURL(js).href);
  pkg.initSync({ module: readFileSync(wasm) });
  const kernels = Object.fromEntries(Object.entries(pkg).filter(([k]) => k.startsWith('shim')));
  let view = null;
  kernels._shimScratch = () => {
    if (view === null || view.byteLength === 0) {
      view = new Float64Array(pkg.shimMemory().buffer, pkg.shimScratchPtr(), pkg.shimScratchLen());
    }
    return view;
  };
  return { pkg, names: Object.keys(kernels), values: Object.values(kernels) };
}
