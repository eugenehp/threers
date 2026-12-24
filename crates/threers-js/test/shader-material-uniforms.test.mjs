// The shim's `ShaderMaterial` with three.js-style named uniforms, and the
// threers `ShaderBackground`: the layout and WGSL come from Rust
// (`UniformLayout`), the values reach the block at construction and again
// whenever a `.value` changes, and values with no WGSL type are left out.
//
// Runs over a real wasm build (`THREERS_PKG_DIR`, else web/pkg); skips when
// that build predates named uniforms.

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
  m.initSync({ module: readFileSync(join(dir, 'threers_bg.wasm')) });
  if (!m.WebShaderMaterial?.prototype?.syncUniforms) return null;
  const web = join(repo, 'web');
  const src = readFileSync(join(web, 'threejs-shim.js'), 'utf8')
    .replaceAll("'./pkg/threers.js'", JSON.stringify(pkgUrl))
    .replace(/from '\.\/([^']+)'/g, (_, p) => `from ${JSON.stringify(pathToFileURL(join(web, p)).href)}`);
  const file = join(mkdtempSync(join(tmpdir(), 'threers-uniforms-')), 'shim.mjs');
  writeFileSync(file, src);
  return import(pathToFileURL(file).href);
}

const S = existsSync(join(pkgDir, 'threers_bg.wasm')) ? await loadShimOver(pkgDir) : null;
const skip = !S && 'wasm build missing or older than named uniforms';
if (skip && process.env.THREERS_REQUIRE_PKG) throw new Error(`THREERS_REQUIRE_PKG is set, but: ${skip}`);

const FRAGMENT = `
@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
  let u = uniforms();
  return vec4<f32>(u.tint * u.time, 1.0);
}`;

const close = (a, b) => Math.abs(a - b) < 1e-6;

describe('shim ShaderMaterial named uniforms', { skip }, () => {
  it('lays three.js uniforms out as WGSL fields and writes their values', () => {
    const m = new S.ShaderMaterial({
      fragment: FRAGMENT,
      uniforms: {
        time: { value: 2 },
        tint: { value: new S.Color(1, 0.5, 0.25) },
        offset: { value: new S.Vector2(3, 4) },
        on: { value: true },
      },
    });
    assert.equal(m.isShaderMaterial, true);
    const wgsl = m.uniformsWgsl;
    assert.match(wgsl, /struct Uniforms \{/);
    assert.match(wgsl, /time: f32/);
    assert.match(wgsl, /tint: vec3<f32>/);
    assert.match(wgsl, /offset: vec2<f32>/);
    // time at float 0, tint on the next vec4 (4..6), offset on an even float
    // after it (8, 9), on after that (10).
    const d = m.uniformData();
    assert.ok(close(d[0], 2), `time ${d[0]}`);
    assert.deepEqual([d[4], d[5], d[6]].map((x) => +x.toFixed(6)), [1, 0.5, 0.25]);
    assert.deepEqual([d[8], d[9], d[10]], [3, 4, 1]);
  });

  it('picks up a changed .value on the next sync, as a render runs it', () => {
    const uniforms = { time: { value: 0 }, tint: { value: new S.Vector3(1, 1, 1) } };
    const m = new S.ShaderMaterial({ fragment: FRAGMENT, uniforms });
    uniforms.time.value = 7.5;
    uniforms.tint.value.set(0.1, 0.2, 0.3);
    assert.ok(close(m.uniformData()[0], 0), 'nothing changes before the sync');
    m._syncUniforms();
    const d = m.uniformData();
    assert.ok(close(d[0], 7.5));
    assert.ok(close(d[4], 0.1) && close(d[5], 0.2) && close(d[6], 0.3), `${[d[4], d[5], d[6]]}`);
  });

  it('leaves out what has no WGSL type, and keeps the raw-array form', () => {
    const tex = new S.DataTexture(new Uint8Array(4), 1, 1);
    const m = new S.ShaderMaterial({
      fragment: FRAGMENT,
      uniforms: { time: { value: 1 }, tint: { value: [1, 0, 0] }, map: { value: tex }, none: { value: null } },
    });
    assert.doesNotMatch(m.uniformsWgsl, /map|none/);
    assert.match(m.uniformsWgsl, /tint: vec3<f32>/);

    const raw = new S.ShaderMaterial({ fragment: FRAGMENT, uniforms: new Float32Array([5, 6, 7, 8]) });
    assert.equal(raw.uniformsWgsl, '');
    assert.deepEqual(Array.from(raw.uniformData().slice(0, 4)), [5, 6, 7, 8]);
  });
});

describe('shim ShaderBackground', { skip }, () => {
  it('is a never-culled mesh over a background material', () => {
    const bg = new S.ShaderBackground({ fragment: FRAGMENT, uniforms: { time: { value: 1 }, tint: { value: [1, 1, 1] } } });
    assert.equal(bg.isMesh, true);
    assert.equal(bg.isShaderBackground, true);
    assert.equal(bg.frustumCulled, false);
    assert.equal(bg.material.isShaderMaterial, true);
    assert.equal(bg.geometry.getAttribute('position').count, 3);
    const scene = new S.Scene();
    scene.add(bg);
    assert.equal(scene.children[0], bg);
  });

  it('takes a ready-made material as it is', () => {
    const m = new S.ShaderMaterial({ fragment: FRAGMENT, background: true, uniforms: { time: { value: 0 }, tint: { value: [0, 0, 0] } } });
    assert.equal(new S.ShaderBackground(m).material, m);
  });
});

describe('shim ShaderMaterial textures and validation', { skip }, () => {
  it('binds a texture slot once the texture exists, and clears it', () => {
    const tex = new S.DataTexture(new Uint8Array([255, 0, 0, 255]), 1, 1);
    const m = new S.ShaderMaterial({ fragment: FRAGMENT, textures: [null, tex] });
    assert.equal(m._textureSent[0], null);
    assert.equal(m._textureSent[1]?.w, tex._w, 'slot 1 bound at construction');
    m.setTexture(1, null);
    assert.equal(m._textureSent[1], null, 'cleared');
    m.setTexture(3, tex);
    assert.equal(m._textureSent[3]?.w, tex._w);
    assert.throws(() => m.setTexture(4, tex), RangeError);
  });

  it('falls back to validate() where there is no WebGPU', async () => {
    const m = new S.ShaderMaterial({ fragment: FRAGMENT });
    assert.equal(await m.validateAsync(), m.validate());
  });
});

describe('shim ShaderBackground resolution', { skip }, () => {
  it('draws a smaller target and scales it up below full resolution', () => {
    const bg = new S.ShaderBackground({ fragment: FRAGMENT, resolution: 0.5, uniforms: { time: { value: 0 }, tint: { value: [1, 1, 1] } } });
    assert.equal(bg.resolution, 0.5);
    assert.notEqual(bg.material, bg.backgroundMaterial, 'what is drawn is the upscale');
    assert.match(bg.material.fragmentShader, /textureSampleLevel\(u_tex0/);
    assert.match(bg.backgroundMaterial.uniformsWgsl, /tint: vec3<f32>/);
    assert.equal(bg._lowScene.children[0].material, bg.backgroundMaterial);
  });

  it('draws directly at full resolution', () => {
    const bg = new S.ShaderBackground({ fragment: FRAGMENT, uniforms: { time: { value: 0 }, tint: { value: [1, 1, 1] } } });
    assert.equal(bg.material, bg.backgroundMaterial);
    assert.equal(bg._lowScene, null);
  });
});
