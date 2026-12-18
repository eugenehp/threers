// The shim's lights, SphericalHarmonics3 and texture bookkeeping over a real
// wasm build (`THREERS_PKG_DIR`, else web/pkg): the glue reaches
// src/wasm/shim_textures.rs and gets three.js's answers back. The SH3 values
// are three.js 0.165.0's, as in src/three_shim/lights.rs's tests.

import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { existsSync, readFileSync, writeFileSync, mkdtempSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const repo = join(dirname(fileURLToPath(import.meta.url)), '../../..');
const pkgDir = process.env.THREERS_PKG_DIR || join(repo, 'web/pkg');

async function loadShimOver(dir) {
  const pkgUrl = pathToFileURL(join(dir, 'threers.js')).href;
  const m = await import(pkgUrl);
  if (typeof m.shimSh3GetAt !== 'function') return null;
  m.initSync({ module: readFileSync(join(dir, 'threers_bg.wasm')) });
  const web = join(repo, 'web');
  const src = readFileSync(join(web, 'threejs-shim.js'), 'utf8')
    .replaceAll("'./pkg/threers.js'", JSON.stringify(pkgUrl))
    .replace(/from '\.\/([^']+)'/g, (_, p) => `from ${JSON.stringify(pathToFileURL(join(web, p)).href)}`);
  const file = join(mkdtempSync(join(tmpdir(), 'threers-lt-')), 'shim.mjs');
  writeFileSync(file, src);
  return import(pathToFileURL(file).href);
}

const S = existsSync(join(pkgDir, 'threers_bg.wasm')) ? await loadShimOver(pkgDir) : null;
const skip = !S && `no wasm build with shimSh3GetAt in ${pkgDir}`;
if (skip && process.env.THREERS_REQUIRE_PKG) throw new Error(`THREERS_REQUIRE_PKG is set, but: ${skip}`);

const A = [
  0.26596818599520561, 0.81836768414311356, -0.47685252681764367, -0.69548803880038890,
  0.65607213611328841, 0.52642547360258551, -0.79172618397450301, -0.32240635401314433,
  0.87480675125547835, 0.096978287069499652, -0.89979698796571006, 0.13488948869665712,
  0.86503745205190485, -0.35780011480928964, -0.77283630234893652, 0.55695151990803538,
  0.62931602848958801, -0.71911933079365231, -0.44400689546110050, 0.83353501861247326,
  0.22921409955963157, -0.89260096809880329, 0.00079934112513943805, 0.89239498669272699,
  -0.23075970266971002, -0.83293075230419766, 0.44539678579735975,
];
const N = [0.30304576336566319, -0.50507627227610530, 0.80812203564176854];

describe('lights and textures through shim_textures', { skip }, () => {
  it('SphericalHarmonics3 matches three.js', () => {
    const sh = new S.SphericalHarmonics3().fromArray(A);
    const n = new S.Vector3(...N);
    const v = sh.getAt(n, new S.Vector3());
    assert.deepEqual([v.x, v.y, v.z], [-0.79718176138573826, -0.085724882008587674, 0.81927211952761825]);
    const e = sh.getIrradianceAt(n, new S.Vector3());
    assert.deepEqual([e.x, e.y, e.z], [-0.61507051480538544, -0.076357872023291140, 0.63474709761803294]);
    assert.deepEqual(sh.toArray(), A);
    const c = sh.clone();
    assert.ok(c.equals(sh));
    c.scale(2);
    assert.ok(!c.equals(sh));
    assert.equal(c.coefficients[1].y, A[4] * 2);
    c.lerp(sh, 1);
    assert.ok(c.equals(sh));
    const basis = [];
    S.SphericalHarmonics3.getBasisAt(n, basis);
    assert.equal(basis.length, 9);
    assert.equal(basis[0], 0.282095);
    const probe = new S.LightProbe(sh, 2);
    assert.equal(probe.intensity, 2);
    assert.ok(probe.isLightProbe && probe.sh === sh);
  });

  it('light power, spot angle, shadow defaults', () => {
    const p = new S.PointLight(0xffffff, 1);
    assert.equal(p.power, 4 * Math.PI);
    p.power = 2 * Math.PI;
    assert.equal(p.intensity, 0.5);
    const s = new S.SpotLight();
    assert.equal(s.angle, Math.PI / 3);
    assert.equal(s.power, s.intensity * Math.PI);
    assert.deepEqual({ ...s.shadow.camera }, { left: -5, right: 5, top: 5, bottom: -5, near: 0.1, far: 500 });
    assert.equal(s.shadow.mapSize.width, 512);
    assert.equal(s.shadow.radius, 1);
    const r = new S.RectAreaLight(0xffffff, 1, 2, 3);
    r.power = 6 * Math.PI;
    assert.equal(r.intensity, 1);
  });

  it('a spot light points at its target in its own frame', () => {
    const l = new S.SpotLight();
    l.position.set(0, 10, 0);
    l.target.position.set(0, 0, 0);
    const d = l._lightDirection();
    assert.deepEqual(d.map((x) => x + 0), [0, -10, 0]);
  });

  it('texture defaults and versions', () => {
    const t = new S.Texture();
    assert.deepEqual([t.magFilter, t.minFilter, t.wrapS, t.wrapT, t.format, t.type], [1006, 1008, 1001, 1001, 1023, 1009]);
    t.needsUpdate = true;
    t.needsUpdate = true;
    assert.equal(t.version, 2);
    const v = new S.Data3DTexture(new Float32Array(8), 2, 2, 2);
    assert.deepEqual([v.format, v.type, v.magFilter, v.wrapR, v.unpackAlignment, v.flipY], [1028, 1015, 1003, 1001, 1, false]);
    v.needsUpdate = true;
    assert.equal(v.version, 1);
    const src = new S.Source({});
    src.needsUpdate = true;
    assert.equal(src.version, 1);
    assert.match(src.uuid, /^[0-9a-f-]{36}$/i);
  });
});
