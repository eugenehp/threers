// The shim's cinematic camera and motion helpers — speedRamp, CameraPath,
// CameraAnimator, ShotTimeline, Tween, Spring, Timeline and PoseBlend — lifted
// out of the shim source and run against the real wasm kernels
// (src/wasm/shim_controls.rs) with small Vector3 / Quaternion stand-ins. The
// kernels themselves are unit-tested in Rust (`three_shim::controls::tools`);
// this checks the glue: what crosses to wasm, what comes back, and that JS
// callbacks are still called from JS.

import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { shimKernels } from './shim-kernels.mjs';

const repo = join(dirname(fileURLToPath(import.meta.url)), '../../..');
const shim = readFileSync(join(repo, 'web/threejs-shim.js'), 'utf8');

/// A top-level class or function, up to its closing brace in column 0.
function extract(name) {
  const heads = [`export class ${name} `, `export function ${name}(`, `function ${name}(`];
  let start = -1;
  for (const h of heads) {
    const i = shim.indexOf(`\n${h}`);
    if (i !== -1) { start = i + 1; break; }
  }
  assert.notEqual(start, -1, `${name} is missing from the shim`);
  const end = shim.indexOf('\n}', start);
  return shim.slice(start, end + 2).replace(/^export /, '');
}

class Vector3 {
  constructor(x = 0, y = 0, z = 0) { this.x = x; this.y = y; this.z = z; }
  set(x, y, z) { this.x = x; this.y = y; this.z = z; return this; }
  clone() { return new Vector3(this.x, this.y, this.z); }
  copy(v) { return this.set(v.x, v.y, v.z); }
  lerpVectors(a, b, t) {
    return this.set(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t, a.z + (b.z - a.z) * t);
  }
}
class Quaternion {
  constructor(x = 0, y = 0, z = 0, w = 1) { this.x = x; this.y = y; this.z = z; this.w = w; }
  clone() { return new Quaternion(this.x, this.y, this.z, this.w); }
  copy(q) { this.x = q.x; this.y = q.y; this.z = q.z; this.w = q.w; return this; }
  slerp() { return this; }
}

const K = await shimKernels();
const names = ['speedRamp', '_v3', '_v3Of', '_flat3', '_camPose', '_camPoseOf', '_sampleCurve', 'CameraPath',
  '_applyCamView', 'CameraAnimator', 'ShotTimeline', '_ease', '_lerpScalar', '_lerpAny', 'Tween',
  '_springParts', 'Spring', 'Timeline', 'PoseBlend'];
const mod = K && new Function(...K.names, 'Vector3', 'Quaternion',
  `${names.map(extract).join('\n')}\nreturn { ${names.join(', ')} };`,
)(...K.values, Vector3, Quaternion);
const skip = !K && 'no wasm build in web/pkg';

const near = (a, b, eps = 1e-9) => assert.ok(Math.abs(a - b) <= eps, `${a} vs ${b}`);
const nearV = (v, x, y, z, eps) => { near(v.x, x, eps); near(v.y, y, eps); near(v.z, z, eps); };

describe('shim camera tools', { skip }, () => {
  it('speedRamp: named ramps in wasm, functions in JS', () => {
    const { speedRamp } = mod;
    assert.equal(speedRamp(null, 0.3), 0.3);
    assert.equal(speedRamp('smoother', 0.5), 0.5);
    near(speedRamp('inOut', 0.5, { easeIn: 0.2, easeOut: 0.3 }), 0.5);
    assert.equal(speedRamp('unknown', 0.25), 0.0625);
    const seen = [];
    assert.equal(speedRamp((t) => { seen.push(t); return t * 2; }, 3), 2);
    assert.deepEqual(seen, [1]);
  });

  it('CameraPath samples its eye and target curves', () => {
    const path = mod.CameraPath.linear([[0, 0, 0], [10, 0, 0]], { ramp: 'linear', lookAhead: 2 });
    near(path.totalLength, 10);
    assert.equal(path._lengths.length, 65);
    nearV(path.sampleEye(0.5), 5, 0, 0);
    nearV(path.sampleTarget(0.5), 7, 0, 0);
    path.withFixedTarget({ x: 1, y: 2, z: 3 });
    nearV(path.sampleTarget(0.5), 1, 2, 3);
    path.withInterest([[0, 5, 0], [0, 7, 0]], 'linear');
    nearV(path.sampleTarget(0.5), 0, 6, 0);
    const one = new mod.CameraPath({ points: [[1, 2, 3]] });
    nearV(one.sampleEye(0.5), 1, 2, 3);
  });

  it('CameraAnimator flies, orbits and finishes', () => {
    const cam = { position: new Vector3(0, 0, 5), _lookAt: new Vector3(), fov: 50, isPerspectiveCamera: true,
      lookAt(v) { this.looked = v; }, updateProjectionMatrix() {} };
    const anim = new mod.CameraAnimator(cam);
    anim.flyTo({ position: [0, 0, 10], fov: 70, duration: 2, ramp: 'linear' });
    assert.equal(anim.update(1), true);
    nearV(cam.position, 0, 0, 7.5);
    near(cam.fov, 60);
    assert.equal(anim.update(5), false);
    nearV(cam.position, 0, 0, 10);
    cam.position.set(0, 0, 5);
    anim.orbitBy({ azimuth: Math.PI / 2, duration: 0 });
    anim.update(0);
    nearV(cam.position, 5, 0, 0, 1e-12);
  });

  it('ShotTimeline schedules shots and blends', () => {
    const tl = new mod.ShotTimeline();
    tl.hold('a', { position: [0, 0, 0], target: [0, 0, -1], duration: 1 });
    tl.hold('b', { position: [4, 0, 0], target: [0, 0, -1], duration: 2,
      transition: { type: 'blend', duration: 1, ramp: 'linear' } });
    assert.equal(tl.duration(), 3);
    tl.update(1.5);
    const p = tl.sample();
    assert.equal(p.shotName, 'b');
    nearV(p.position, 2, 0, 0);
    tl.update(2);
    assert.equal(tl.time, 0.5);
    tl.looping = false;
    tl.seek(10);
    assert.equal(tl.time, 3);
  });

  it('Tween eases, repeats, and calls back from JS', () => {
    const tw = new mod.Tween(0, 10, 1).setEasing('linear').setRepeat(1, true);
    const calls = [];
    tw.onUpdate = (v, e) => calls.push([v, e]);
    near(tw.update(0.25), 2.5);
    near(tw.update(1), 7.5); // second cycle, backwards
    assert.equal(tw.update(5), 0);
    assert.ok(tw.isFinished());
    assert.equal(calls.length, 3);
    const custom = new mod.Tween(new Vector3(), new Vector3(2, 4, 6), 1).setEasing((t) => t * t);
    nearV(custom.update(0.5), 0.5, 1, 1.5);
  });

  it('Spring integrates numbers and vectors and settles', () => {
    const s = mod.Spring.criticallyDamped(0, 8).setTarget(1);
    for (let i = 0; i < 2000; i++) s.update(1 / 120);
    assert.equal(s.value, 1);
    assert.ok(s.isSettled());
    const v = new mod.Spring(new Vector3(), 8, 1).setTarget(new Vector3(1, 2, 3));
    v.update(0.01);
    assert.ok(v.value.x > 0 && v.velocity.z > 0);
    for (let i = 0; i < 4000; i++) v.update(1 / 120);
    nearV(v.value, 1, 2, 3, 0);
  });

  it('Timeline tracks, markers and remap', () => {
    const tl = new mod.Timeline();
    const a = tl.add(0, 2, 'linear');
    const b = tl.then(2, 'quadIn');
    assert.equal(tl.duration, 4);
    tl.addMarker(3, 'late').addMarker(1, 'early');
    assert.deepEqual(tl.markers.map((m) => m.name), ['early', 'late']);
    tl.update(3);
    assert.equal(tl.progressOf(a), 1);
    assert.equal(tl.progressOf(b), 0.25);
    assert.equal(tl.markerAt().name, 'late');
    assert.equal(tl.markerAt(0.5), null);
    tl.setTimeRemap([{ t: 0, v: 0 }, { t: 4, v: 2 }]).seek(2);
    assert.equal(tl.time, 1);
    tl.setTimeRemap((t) => t * 3).seek(1);
    assert.equal(tl.time, 3);
    tl.repeat = Infinity;
    tl.setTimeRemap(null).seek(5);
    assert.equal(tl.time, 1);
  });

  it('PoseBlend fades between animated and simulated', () => {
    const target = { position: new Vector3(), quaternion: new Quaternion() };
    const pb = new mod.PoseBlend(target, 1);
    const anim = { position: new Vector3(0, 0, 0) };
    const sim = { position: new Vector3(4, 0, 0) };
    assert.equal(pb.update(0.1, anim, sim), 'animated');
    pb.goLimp();
    assert.equal(pb.update(0.5, anim, sim), 'toSimulated');
    nearV(target.position, 2, 0, 0);
    assert.equal(pb.update(0.5, anim, sim), 'simulated');
    nearV(target.position, 4, 0, 0);
    pb.getUp();
    pb.update(0.25, anim, sim);
    nearV(target.position, 4 - 4 * 0.0625, 0, 0);
  });
});
