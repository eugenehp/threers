// web/scripts/generate-shim-types.mjs, run on a copy of the shim: the typed
// surface of ShaderMaterial and ShaderBackground, the renderer's tone mapping,
// and the `Name: value` constants on THREE, which the namespace used to drop
// (`ACESFilmicToneMapping: 4` was read as the token `ACESFilmicToneMapping:`).
// The output is compiled with TypeScript when web/node_modules has it.

import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const repo = join(dirname(fileURLToPath(import.meta.url)), '../../..');
const work = mkdtempSync(join(tmpdir(), 'threers-shim-types-'));
mkdirSync(join(work, 'web/scripts'), { recursive: true });
copyFileSync(join(repo, 'web/scripts/generate-shim-types.mjs'), join(work, 'web/scripts/generate-shim-types.mjs'));
copyFileSync(join(repo, 'web/threejs-shim.js'), join(work, 'web/threejs-shim.js'));
// What the generated types import, for the compile check.
const pkgTypes = join(repo, 'web/pkg/threers.d.ts');
if (existsSync(pkgTypes)) {
  mkdirSync(join(work, 'web/pkg'));
  copyFileSync(pkgTypes, join(work, 'web/pkg/threers.d.ts'));
}
copyFileSync(join(repo, 'web/video-export.d.ts'), join(work, 'web/video-export.d.ts'));
const run = spawnSync(process.execPath, [join(work, 'web/scripts/generate-shim-types.mjs')], { encoding: 'utf8' });
const dts = run.status === 0 ? readFileSync(join(work, 'web/threejs-shim.d.ts'), 'utf8') : '';

/** The body of `export class name` / `export interface name`, up to its closing brace. */
function block(kind, name) {
  const start = dts.indexOf(`export ${kind} ${name} `);
  assert.ok(start >= 0, `no ${kind} ${name}`);
  return dts.slice(start, dts.indexOf('\n}\n', start));
}

describe('generate-shim-types', () => {
  it('runs', () => assert.equal(run.status, 0, run.stderr));

  it('types ShaderMaterial, its parameters and ShaderBackground', () => {
    const sm = block('class', 'ShaderMaterial');
    assert.match(sm, /constructor\(parameters\?: ShaderMaterialParameters \| string\)/);
    assert.match(sm, /readonly uniformsWgsl: string;/);
    assert.match(sm, /setUniforms\(values: Float32Array \| number\[\]\): this;/);
    assert.match(sm, /validateAsync\(\): Promise<string \| null>;/);
    assert.match(sm, /setTexture\(slot: 0 \| 1 \| 2 \| 3, texture: Texture \| null\): this;/);
    assert.match(block('interface', 'ShaderBackgroundParameters'), /resolution\?: number;/);
    assert.match(block('interface', 'ShaderMaterialParameters'), /uniforms\?: ShaderUniforms \| Float32Array \| number\[\];/);
    assert.match(block('interface', 'ShaderMaterialParameters'), /background\?: boolean;/);
    assert.match(block('class', 'ShaderBackground'), /extends Mesh/);
    assert.match(dts, /    ShaderBackground: typeof ShaderBackground;/);
    // Declared once: the generic `[key: string]: any` stub is not emitted too.
    assert.equal(dts.match(/export class ShaderMaterial /g).length, 1);
  });

  it('types the renderer tone mapping and the constants it takes', () => {
    assert.match(block('class', 'WebGLRenderer'), /toneMapping: number;\n\s+toneMappingExposure: number;/);
    for (const [name, type] of [
      ['ACESFilmicToneMapping', 'number'], ['NoToneMapping', 'number'], ['AgXToneMapping', 'number'],
      ['PCFSoftShadowMap', 'number'], ['ClampToEdgeWrapping', 'number'],
      // typed by value, not by a name that suggests otherwise
      ['AttachedBindMode', 'string'], ['sRGBEncoding', 'number'], ['GLSL3', 'string'],
    ]) {
      assert.match(dts, new RegExp(`    readonly ${name}: ${type};`), name);
    }
  });

  const tsc = join(repo, 'web/node_modules/.bin/tsc');
  const skipCompile = (!existsSync(tsc) && 'no TypeScript in web/node_modules') || (!existsSync(pkgTypes) && 'no wasm build in web/pkg');
  it('compiles', { skip: skipCompile }, () => {
    const r = spawnSync(tsc, ['--noEmit', '--strict', '--lib', 'es2022,dom', '--target', 'es2022', join(work, 'web/threejs-shim.d.ts')], { encoding: 'utf8' });
    const own = (r.stdout + r.stderr).split('\n').filter((l) => l.includes('threejs-shim.d.ts'));
    assert.deepEqual(own, []);
  });
});
