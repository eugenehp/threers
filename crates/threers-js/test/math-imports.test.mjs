// The transcendental functions under the shim's math kernels are the engine's
// own Math.*, bound directly. Rust's libm differs from Node 26's Math.sin,
// cos, tan, asin, acos, atan2, exp, log and pow by an ulp on 0.1–5% of inputs,
// so a kernel that called it would stop agreeing with three.js to the bit; and
// web/build.sh rewrites wasm-bindgen's wrapper around each import
// (`function(arg0) { const ret = Math.sin(arg0); return ret; }`) into the
// function itself, which V8 calls about twice as fast.
//
// The wasm comes from `THREERS_PKG_DIR` or web/pkg, as in math-parity.

import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { existsSync, readFileSync, writeFileSync, mkdtempSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const repo = join(dirname(fileURLToPath(import.meta.url)), '../../..');
const pkgDir = process.env.THREERS_PKG_DIR || join(repo, 'web/pkg');

async function loadShimOver(pkgDir) {
  const pkgUrl = pathToFileURL(join(pkgDir, 'threers.js')).href;
  const pkg = await import(pkgUrl);
  pkg.initSync({ module: readFileSync(join(pkgDir, 'threers_bg.wasm')) });
  const web = join(repo, 'web');
  const src = readFileSync(join(web, 'threejs-shim.js'), 'utf8')
    .replaceAll("'./pkg/threers.js'", JSON.stringify(pkgUrl))
    .replace(/from '\.\/([^']+)'/g, (_, p) => `from ${JSON.stringify(pathToFileURL(join(web, p)).href)}`);
  const file = join(mkdtempSync(join(tmpdir(), 'threers-math-imports-')), 'shim.mjs');
  writeFileSync(file, src);
  return import(pathToFileURL(file).href);
}

const skip = existsSync(join(pkgDir, 'threers_bg.wasm')) ? false : `no wasm in ${pkgDir} (web/scripts/build-test-pkg.sh)`;
if (skip && process.env.THREERS_REQUIRE_PKG) throw new Error(`THREERS_REQUIRE_PKG is set, but: ${skip}`);
const S = skip ? null : await loadShimOver(pkgDir);

let seed = 0x2545f491;
const rand = () => {
  seed ^= seed << 13; seed >>>= 0;
  seed ^= seed >>> 17;
  seed ^= seed << 5; seed >>>= 0;
  return seed / 2 ** 32;
};
/// Arguments where libm and V8 disagree often: small, mid-range, and large
/// enough for the trig functions' argument reduction to matter.
const angle = (i) => (rand() * 2 - 1) * [4, 1e3, 1e6, 1e22, 1e300][i % 5];
const same = (a, b) => Object.is(a, b);

describe('math imports', { skip }, () => {
  it('the glue binds Math.* imports directly', () => {
    const glue = readFileSync(join(pkgDir, 'threers.js'), 'utf8');
    for (const f of ['sin', 'cos', 'tan', 'asin', 'acos', 'atan2', 'exp', 'log', 'pow']) {
      assert.ok(!glue.includes(`const ret = Math.${f}(`), `Math.${f} still wrapped`);
    }
    assert.match(glue, /__wbg_sin_[0-9a-f]+: Math\.sin\b/);
  });

  it('Quaternion.setFromEuler takes sin and cos from Math', () => {
    for (let i = 0; i < 5000; i++) {
      const a = angle(i);
      const q = new S.Quaternion().setFromEuler(new S.Euler(2 * a, 0, 0, 'XYZ'));
      assert.ok(same(q.x, Math.sin(a)) && same(q.w, Math.cos(a)), `setFromEuler(${2 * a}): ${q.x}, ${q.w}`);
    }
  });

  it('Euler.setFromRotationMatrix takes asin and atan2 from Math', () => {
    for (let i = 0; i < 5000; i++) {
      const s = rand() * 1.98 - 0.99, p = angle(i), q = angle(i + 1), r = angle(i + 2), t = angle(i + 3);
      const m = new S.Matrix4();
      // XYZ: y = asin(m13), x = atan2(-m23, m33), z = atan2(-m12, m11).
      m.elements[8] = s; m.elements[9] = -p; m.elements[10] = q; m.elements[4] = -r; m.elements[0] = t;
      const e = new S.Euler().setFromRotationMatrix(m, 'XYZ');
      assert.ok(same(e.y, Math.asin(s)), `asin(${s})`);
      assert.ok(same(e.x, Math.atan2(p, q)), `atan2(${p}, ${q})`);
      assert.ok(same(e.z, Math.atan2(r, t)), `atan2(${r}, ${t})`);
    }
  });

  it('Quaternion.angleTo takes acos from Math', () => {
    for (let i = 0; i < 5000; i++) {
      const d = rand() * 2 - 1;
      const got = new S.Quaternion(d, 0, 0, 0).angleTo(new S.Quaternion(1, 0, 0, 0));
      assert.ok(same(got, 2 * Math.acos(Math.abs(d))), `acos(${d})`);
    }
  });
});
