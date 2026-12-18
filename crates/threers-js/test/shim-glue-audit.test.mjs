// web/scripts/check-shim-glue.mjs on a small shim: what it counts as glue,
// what it flags, the allowlist and the exit code.

import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdirSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const repo = join(dirname(fileURLToPath(import.meta.url)), '../../..');
const script = join(repo, 'web/scripts/check-shim-glue.mjs');
const dir = join(repo, '.scratch/shim-glue-audit');
mkdirSync(dir, { recursive: true });

const shim = `
export class Glue {
    constructor(w) { this._w = w; this.elements = new Float64Array(16 * 2); }
    set(x, y) { this._w.set(x, y); return this; }
    toArray(a, o = 0) { a[o] = this.x; a[o + 1] = this.y; return a; }
    copyOut(a) { for (let i = 0; i < 16; i++) a[i * 2 + 1] = this.elements[i]; }
    dispatch(o) { if (o.isMesh) return 1; else if (o instanceof Glue) return 2; return 0; }
    fail(i) { throw new Error('bad index ' + i); }
    unbounded() { return [-Infinity, Infinity]; }
}
export class Maths {
    add(v) { this.x += v.x; return this; }
    length() { return Math.sqrt(this.x * this.x); }
    each(a) { for (const x of a) this.add(x); }
    kind(t) { if (t === 1) return 'a'; else if (t === 2) return 'b'; return 'c'; }
    parse(s) { return s.split(','); }
    table() { return [1, 2, 3, 4]; }
}
function _helper(a) { return -a; }
export class Marshal {
    marked(list, w) {
        for (const c of list) w.add(c); // glue: marshal
        for (let i = 0; i < list.length; i++) { // glue: marshal
            const h = w.hole(i);
            for (let j = 0, n = h.count(); j < n; j++) h.add(list[i], j); // glue: marshal
        }
    }
    unmarked(list, w) { for (const c of list) w.add(c); }
    arith(list, w) { for (const c of list) w.add(c * 2); } // glue: marshal
    branch(list, w) { for (const c of list) { if (c) w.add(c); } } // glue: marshal
    whileLoop(w) { while (w.next()) w.step(); } // glue: marshal
}
export class Callbacks {
    each(list, w) { list.forEach((c) => w.add(c)); }
    sum(list) { return list.reduce((s, c) => s + c, 0); }
    marked(list, w) { return list.map((c) => w.wrap(c)); } // glue: marshal
    markedBlock(list, w) {
        list.forEach((c, i) => { // glue: marshal
            const h = w.hole(i);
            h.add(c);
        });
    }
    markedArith(list) { return list.map((c) => c * 2); } // glue: marshal
    markedBranch(list, w) { list.forEach((c) => { if (c) w.add(c); }); } // glue: marshal
    markedTest(list, w) { return list.some((c) => c !== w); } // glue: marshal
}
function _walk(n) { return n.parent ? _walk(n.parent) : n; }
export class Recursion {
    depth(n) { return n ? this.depth(n.next) : 0; }
    delegate(o) { return o.depth(this.next); }
}
`;
const shimFile = join(dir, 'shim.js');
writeFileSync(shimFile, shim);

function audit(allow, ...args) {
  const allowFile = join(dir, 'allow.json');
  writeFileSync(allowFile, JSON.stringify(allow));
  const r = spawnSync(process.execPath, [script, '--shim', shimFile, '--allow', allowFile, ...args], { encoding: 'utf8' });
  return { code: r.status, out: r.stdout + r.stderr };
}
const row = (out, name) => out.split('\n').find((l) => l.trim().startsWith(`${name} `)) ?? '';

describe('check-shim-glue', () => {
  it('passes glue: setters, copies, index offsets, isX dispatch, error messages', () => {
    const { code, out } = audit({}, '--class', 'Glue');
    assert.equal(code, 0, out);
    for (const m of ['constructor', 'set', 'toArray', 'copyOut', 'dispatch', 'fail', 'unbounded']) {
      assert.match(row(out, m), /\bglue\b/, `${m}: ${out}`);
    }
  });

  it('flags each kind of computation', () => {
    const { code, out } = audit({}, '--class', 'Maths');
    assert.equal(code, 1, out);
    assert.match(row(out, 'add'), /arith 1/);
    assert.match(row(out, 'length'), /arith 1 +math 1/);
    assert.match(row(out, 'each'), /loop 1/);
    assert.match(row(out, 'kind'), /chain 1/);
    assert.match(row(out, 'parse'), /string 1/);
    assert.match(row(out, 'table'), /table 1/);
  });

  it('reports top-level functions and exits 0 once everything flagged is allowlisted', () => {
    const open = audit({});
    assert.equal(open.code, 1);
    assert.match(open.out, /_helper .*arith 1/);
    assert.match(open.out, /6 not allowlisted: Maths, _helper, Marshal, Callbacks, _walk, Recursion/);
    const rest = { Marshal: 't', Callbacks: 't', _walk: 't', Recursion: 't' };
    const allowed = audit({ Maths: 'test', _helper: 'test', ...rest });
    assert.equal(allowed.code, 0, allowed.out);
    const byMethod = audit({ 'Maths.add': 't', 'Maths.length': 't', 'Maths.each': 't', 'Maths.kind': 't', 'Maths.parse': 't', 'Maths.table': 't', _helper: 't', ...rest });
    assert.equal(byMethod.code, 0, byMethod.out);
  });

  it('passes a `// glue: marshal` for loop only when its body is calls and assignments, no arithmetic', () => {
    const { out } = audit({}, '--class', 'Marshal');
    assert.match(row(out, 'marked'), /\bglue\b/, out);
    assert.match(row(out, 'unmarked'), /loop 1/, out);
    assert.match(row(out, 'arith'), /arith 1 +loop 1/, out);
    assert.match(row(out, 'branch'), /loop 1/, out);
    assert.match(row(out, 'whileLoop'), /loop 1/, out);
  });

  it('counts a forEach / map / … callback as a loop body unless it is a clean `// glue: marshal` one', () => {
    const { out } = audit({}, '--class', 'Callbacks');
    assert.match(row(out, 'each'), /loop 1/, out);
    assert.match(row(out, 'sum'), /arith 1 +loop 1/, out);
    assert.match(row(out, 'marked'), /\bglue\b/, out);
    assert.match(row(out, 'markedBlock'), /\bglue\b/, out);
    assert.match(row(out, 'markedArith'), /arith 1 +loop 1/, out);
    assert.match(row(out, 'markedBranch'), /loop 1/, out);
    assert.match(row(out, 'markedTest'), /loop 1/, out);
  });

  it('counts a function or method calling itself as a loop', () => {
    const fn = audit({});
    assert.match(fn.out, /_walk .*loop 1/, fn.out);
    const { out } = audit({}, '--class', 'Recursion');
    assert.match(row(out, 'depth'), /loop 1/, out);
    assert.match(row(out, 'delegate'), /\bglue\b/, out);
  });

  it('web/threejs-shim.js Vector2/3/4 are glue over the wasm kernels, nothing allowlisted', () => {
    for (const cls of ['Vector2', 'Vector3', 'Vector4']) {
      const r = spawnSync(process.execPath, [script, '--class', cls], { encoding: 'utf8' });
      const out = r.stdout + r.stderr;
      assert.equal(r.status, 0, out);
      assert.match(out, /^0 classes\/functions flagged/m, out);
    }
  });
  it('web/threejs-shim.js Box2 … Line3 and OBB are glue over the wasm kernels, nothing allowlisted', () => {
    for (const cls of ['Box2', 'Box3', 'Sphere', 'Ray', 'Plane', 'Triangle', 'Frustum', 'Spherical', 'Cylindrical', 'Line3', 'OBB']) {
      const r = spawnSync(process.execPath, [script, '--class', cls], { encoding: 'utf8' });
      const out = r.stdout + r.stderr;
      assert.equal(r.status, 0, out);
      assert.match(out, /^0 classes\/functions flagged/m, out);
    }
  });
  it('web/threejs-shim.js Euler, Quaternion, Matrix3/4, MathUtils and _ObservedVector3 are glue over the wasm kernels, nothing allowlisted', () => {
    for (const cls of ['Euler', 'Quaternion', 'Matrix3', 'Matrix4', 'MathUtils', '_ObservedVector3']) {
      const r = spawnSync(process.execPath, [script, '--class', cls], { encoding: 'utf8' });
      const out = r.stdout + r.stderr;
      assert.equal(r.status, 0, out);
      assert.match(out, /^0 classes\/functions flagged/m, out);
    }
  });
  it('web/threejs-shim.js Color, Capsule, the curve and animation classes are glue over the wasm kernels, nothing allowlisted', () => {
    const curves = ['Curve', 'LineCurve', 'LineCurve3', 'QuadraticBezierCurve', 'QuadraticBezierCurve3', 'CubicBezierCurve',
      'CubicBezierCurve3', 'SplineCurve', 'CatmullRomCurve3', 'EllipseCurve', 'ArcCurve', 'CurvePath', 'Path', 'Shape',
      'ShapePath', 'ShapeUtils', '_curveVecJSON', '_addShapeCurve', '_shapesFromWasmList', '_wasmShapeList'];
    const animation = ['Interpolant', 'DiscreteInterpolant', 'LinearInterpolant', 'CubicInterpolant', 'QuaternionLinearInterpolant',
      'KeyframeTrack', 'BooleanKeyframeTrack', 'ColorKeyframeTrack', 'NumberKeyframeTrack', 'QuaternionKeyframeTrack',
      'StringKeyframeTrack', 'VectorKeyframeTrack', 'TrackModifier', 'AnimationClip', 'AnimationUtils', 'PropertyBinding',
      'PropertyMixer', 'AnimationObjectGroup', 'AnimationAction', 'AnimationMixer'];
    const phase2 = ['_syncMaterialTextures', '_rebindTexture', '_mirrorRoot', '_shapeCurveFromData'];
    for (const cls of ['Color', 'ColorManagement', 'Capsule', ...curves, ...animation, ...phase2]) {
      const r = spawnSync(process.execPath, [script, '--class', cls], { encoding: 'utf8' });
      const out = r.stdout + r.stderr;
      assert.equal(r.status, 0, out);
      assert.match(out, /^0 classes\/functions flagged/m, out);
    }
  });
});
