// Writes src/three_shim/bounds/fixtures.txt: three.js r165's own results for
// the native tests of crate::three_shim::bounds (src/three_shim/bounds/tests.rs).
// One line per case, `Op|inputs|outputs`: inputs packed as the bindings'
// scratch slots, outputs the receiver after the call (when the method changes
// it) and then the result; `null` for three.js's null.
//
//   node web/scripts/gen-bounds-fixtures.mjs [path/to/node_modules/three]

import { writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const repo = join(dirname(fileURLToPath(import.meta.url)), '../..');
const threeDir = process.argv[2] || join(repo, 'web/node_modules/three');
const T = await import(pathToFileURL(join(threeDir, 'build/three.module.js')).href);
const { OBB } = await import(pathToFileURL(join(threeDir, 'examples/jsm/math/OBB.js')).href);
const { Capsule } = await import(pathToFileURL(join(threeDir, 'examples/jsm/math/Capsule.js')).href);

let seed = 0x5eed;
function rnd() {
  seed = (seed + 0x6d2b79f5) | 0;
  let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
  t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
  return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
}
/// Short exact decimals, often small integers, so degenerate branches come up.
const n = () => (rnd() < 0.3 ? Math.round(rnd() * 4 - 2) : Math.round((rnd() * 6 - 3) * 64) / 64);
const v2 = () => new T.Vector2(n(), n());
const v3 = () => new T.Vector3(n(), n(), n());
const unit = () => { const v = v3(); return v.lengthSq() === 0 ? new T.Vector3(0, 0, -1) : v.normalize(); };
const quat = () => new T.Quaternion(rnd() - 0.5, rnd() - 0.5, rnd() - 0.5, rnd() - 0.5).normalize();
function m4() {
  if (rnd() < 0.15) return new T.Matrix4().fromArray(Array.from({ length: 16 }, n));
  const s = new T.Vector3(rnd() * 2 + 0.25, rnd() * 2 + 0.25, rnd() * 2 + 0.25);
  if (rnd() < 0.2) s.x = -s.x;
  return new T.Matrix4().compose(v3(), quat(), s);
}
const rot3 = () => new T.Matrix3().setFromMatrix4(new T.Matrix4().makeRotationFromQuaternion(quat()));
function box(V, dims) {
  const min = V(), max = V();
  for (const k of dims) max[k] = min[k] + (rnd() < 0.1 ? -1 : rnd() * 3);
  return [min, max];
}

// Input kinds: a generator and the flattening the bindings use.
const kinds = {
  n: [n, (x) => [x]],
  b: [() => rnd() < 0.5, (x) => [+x]],
  v2: [v2, (v) => [v.x, v.y]],
  v3: [v3, (v) => [v.x, v.y, v.z]],
  v4: [() => new T.Vector4(n(), n(), n(), n()), (v) => [v.x, v.y, v.z, v.w]],
  m3: [rot3, (m) => [...m.elements]],
  m4: [m4, (m) => [...m.elements]],
  box2: [() => new T.Box2(...box(v2, 'xy')), (b) => [b.min.x, b.min.y, b.max.x, b.max.y]],
  box3: [() => new T.Box3(...box(v3, 'xyz')), (b) => [...b.min.toArray(), ...b.max.toArray()]],
  sph: [() => new T.Sphere(v3(), rnd() < 0.1 ? -1 : rnd() * 3), (s) => [...s.center.toArray(), s.radius]],
  pl: [() => new T.Plane(unit(), n()), (p) => [...p.normal.toArray(), p.constant]],
  ray: [() => new T.Ray(v3(), rnd() < 0.2 ? new T.Vector3(0, 0, Math.sign(n()) || 1) : unit()), (r) => [...r.origin.toArray(), ...r.direction.toArray()]],
  l3: [() => new T.Line3(v3(), v3()), (l) => [...l.start.toArray(), ...l.end.toArray()]],
  tri: [() => { const a = v3(), b = v3(); return new T.Triangle(a, b, rnd() < 0.1 ? a.clone() : v3()); }, (t) => [...t.a.toArray(), ...t.b.toArray(), ...t.c.toArray()]],
  obb: [() => new OBB(v3(), new T.Vector3(rnd() * 2, rnd() * 2, rnd() * 2), rot3()), (o) => [...o.center.toArray(), ...o.halfSize.toArray(), ...o.rotation.elements]],
  fr: [() => {
    const p = new T.Matrix4().makePerspective(-1, 1, 1, -1, 0.5 + rnd(), 10 + rnd() * 10);
    const view = new T.Matrix4().compose(v3(), quat(), new T.Vector3(1, 1, 1));
    return new T.Frustum().setFromProjectionMatrix(p.multiply(view.invert()));
  }, (f) => f.planes.flatMap((p) => [...p.normal.toArray(), p.constant])],
  arr: [() => Array.from({ length: 3 * (1 + Math.floor(rnd() * 5)) }, n), (a) => [a.length, ...a]],
  arr2: [() => Array.from({ length: 2 * (1 + Math.floor(rnd() * 5)) }, n), (a) => [a.length, ...a]],
};
const V3 = () => new T.Vector3();
const flat = (x) => (x === null ? ['null'] : typeof x === 'boolean' ? [+x] : typeof x === 'number' ? [x]
  : x.isVector2 ? [x.x, x.y] : x.isVector3 ? [x.x, x.y, x.z] : x.isVector4 ? [x.x, x.y, x.z, x.w]
    : x.isBox2 ? [...flat(x.min), ...flat(x.max)] : x.isBox3 ? [...flat(x.min), ...flat(x.max)]
      : x.isSphere ? [...flat(x.center), x.radius] : x.isPlane ? [...flat(x.normal), x.constant]
        : x instanceof T.Ray ? [...flat(x.origin), ...flat(x.direction)] : x instanceof OBB ? [...flat(x.center), ...flat(x.halfSize), ...x.rotation.elements]
          : Array.isArray(x) ? x.flatMap(flat) : (() => { throw new Error(`can't flatten ${x}`); })());
const pts = (a, d) => Array.from({ length: a.length / d }, (_, i) => (d === 2 ? new T.Vector2() : V3()).fromArray(a, i * d));

// [op, input kinds, the call returning what to flatten, cases]
const ops = [
  ['Box2.setFromPoints', 'arr2', (a) => new T.Box2().setFromPoints(pts(a, 2))],
  ['Box2.setFromCenterAndSize', 'box2 v2 v2', (b, c, s) => b.setFromCenterAndSize(c, s)],
  ['Box2.isEmpty', 'box2', (b) => b.isEmpty()],
  ['Box2.getCenter', 'box2', (b) => b.getCenter(new T.Vector2())],
  ['Box2.getSize', 'box2', (b) => b.getSize(new T.Vector2())],
  ['Box2.expandByPoint', 'box2 v2', (b, p) => b.expandByPoint(p)],
  ['Box2.expandByVector', 'box2 v2', (b, p) => b.expandByVector(p)],
  ['Box2.expandByScalar', 'box2 n', (b, s) => b.expandByScalar(s)],
  ['Box2.containsPoint', 'box2 v2', (b, p) => b.containsPoint(p)],
  ['Box2.containsBox', 'box2 box2', (b, c) => b.containsBox(c)],
  ['Box2.getParameter', 'box2 v2', (b, p) => b.getParameter(p, new T.Vector2())],
  ['Box2.intersectsBox', 'box2 box2', (b, c) => b.intersectsBox(c)],
  ['Box2.clampPoint', 'box2 v2', (b, p) => b.clampPoint(p, new T.Vector2())],
  ['Box2.distanceToPoint', 'box2 v2', (b, p) => b.distanceToPoint(p)],
  ['Box2.intersect', 'box2 box2', (b, c) => b.intersect(c)],
  ['Box2.union', 'box2 box2', (b, c) => b.union(c)],
  ['Box2.translate', 'box2 v2', (b, p) => b.translate(p)],

  ['Box3.setFromArray', 'arr', (a) => new T.Box3().setFromArray(a)],
  ['Box3.setFromCenterAndSize', 'box3 v3 v3', (b, c, s) => b.setFromCenterAndSize(c, s)],
  ['Box3.isEmpty', 'box3', (b) => b.isEmpty()],
  ['Box3.getCenter', 'box3', (b) => b.getCenter(V3())],
  ['Box3.getSize', 'box3', (b) => b.getSize(V3())],
  ['Box3.expandByPoint', 'box3 v3', (b, p) => b.expandByPoint(p)],
  ['Box3.expandByVector', 'box3 v3', (b, p) => b.expandByVector(p)],
  ['Box3.expandByScalar', 'box3 n', (b, s) => b.expandByScalar(s)],
  ['Box3.unionTransformed', 'box3 box3 m4', (b, c, m) => b.union(c.clone().applyMatrix4(m))],
  ['Box3.containsPoint', 'box3 v3', (b, p) => b.containsPoint(p)],
  ['Box3.containsBox', 'box3 box3', (b, c) => b.containsBox(c)],
  ['Box3.getParameter', 'box3 v3', (b, p) => b.getParameter(p, V3())],
  ['Box3.intersectsBox', 'box3 box3', (b, c) => b.intersectsBox(c)],
  ['Box3.intersectsSphere', 'box3 sph', (b, s) => b.intersectsSphere(s)],
  ['Box3.intersectsPlane', 'box3 pl', (b, p) => b.intersectsPlane(p), 16],
  ['Box3.intersectsTriangle', 'box3 tri', (b, t) => b.intersectsTriangle(t), 12],
  ['Box3.clampPoint', 'box3 v3', (b, p) => b.clampPoint(p, V3())],
  ['Box3.distanceToPoint', 'box3 v3', (b, p) => b.distanceToPoint(p)],
  ['Box3.getBoundingSphere', 'box3', (b) => b.getBoundingSphere(new T.Sphere())],
  ['Box3.intersect', 'box3 box3', (b, c) => b.intersect(c)],
  ['Box3.union', 'box3 box3', (b, c) => b.union(c)],
  ['Box3.applyMatrix4', 'box3 m4', (b, m) => b.applyMatrix4(m), 12],
  ['Box3.translate', 'box3 v3', (b, p) => b.translate(p)],

  ['Sphere.setFromPoints', 'arr', (a) => new T.Sphere().setFromPoints(pts(a, 3))],
  ['Sphere.setFromPoints+center', 'arr v3', (a, c) => new T.Sphere().setFromPoints(pts(a, 3), c)],
  ['Sphere.isEmpty', 'sph', (s) => s.isEmpty()],
  ['Sphere.containsPoint', 'sph v3', (s, p) => s.containsPoint(p)],
  ['Sphere.distanceToPoint', 'sph v3', (s, p) => s.distanceToPoint(p)],
  ['Sphere.intersectsSphere', 'sph sph', (s, t) => s.intersectsSphere(t)],
  ['Sphere.intersectsBox', 'sph box3', (s, b) => s.intersectsBox(b)],
  ['Sphere.intersectsPlane', 'sph pl', (s, p) => s.intersectsPlane(p)],
  ['Sphere.clampPoint', 'sph v3', (s, p) => s.clampPoint(p, V3())],
  ['Sphere.getBoundingBox', 'sph', (s) => s.getBoundingBox(new T.Box3())],
  ['Sphere.applyMatrix4', 'sph m4', (s, m) => s.applyMatrix4(m)],
  ['Sphere.translate', 'sph v3', (s, p) => s.translate(p)],
  ['Sphere.expandByPoint', 'sph v3', (s, p) => s.expandByPoint(p)],
  ['Sphere.union', 'sph sph', (s, t) => s.union(t), 12],
  ['Sphere.equals', 'sph sph', (s, t) => [s.equals(s.clone()), s.equals(t)]],

  ['Ray.at', 'ray n', (r, t) => r.at(t, V3())],
  ['Ray.lookAt', 'ray v3', (r, p) => r.lookAt(p)],
  ['Ray.recast', 'ray n', (r, t) => r.recast(t)],
  ['Ray.closestPointToPoint', 'ray v3', (r, p) => r.closestPointToPoint(p, V3())],
  ['Ray.distanceToPoint', 'ray v3', (r, p) => r.distanceToPoint(p)],
  ['Ray.distanceSqToPoint', 'ray v3', (r, p) => r.distanceSqToPoint(p)],
  ['Ray.distanceSqToSegment', 'ray v3 v3', (r, a, b) => { const p = V3(), q = V3(); const d = r.distanceSqToSegment(a, b, p, q); return [p, q, d]; }, 20],
  ['Ray.intersectSphere', 'ray sph', (r, s) => r.intersectSphere(s, V3()), 12],
  ['Ray.intersectsSphere', 'ray sph', (r, s) => r.intersectsSphere(s)],
  ['Ray.distanceToPlane', 'ray pl', (r, p) => r.distanceToPlane(p), 12],
  ['Ray.intersectPlane', 'ray pl', (r, p) => r.intersectPlane(p, V3()), 12],
  ['Ray.intersectsPlane', 'ray pl', (r, p) => r.intersectsPlane(p)],
  ['Ray.intersectBox', 'ray box3', (r, b) => r.intersectBox(b, V3()), 12],
  ['Ray.intersectsBox', 'ray box3', (r, b) => r.intersectsBox(b)],
  ['Ray.intersectTriangle', 'ray v3 v3 v3 b', (r, a, b, c, cull) => r.intersectTriangle(a, b, c, cull, V3()), 12],
  ['Ray.applyMatrix4', 'ray m4', (r, m) => r.applyMatrix4(m)],

  ['Plane.setFromNormalAndCoplanarPoint', 'pl v3 v3', (p, a, b) => p.setFromNormalAndCoplanarPoint(a, b)],
  ['Plane.setFromCoplanarPoints', 'pl v3 v3 v3', (p, a, b, c) => p.setFromCoplanarPoints(a, b, c)],
  ['Plane.normalize', 'v3 n', (v, c) => new T.Plane(v, c).normalize()],
  ['Plane.negate', 'pl', (p) => p.negate()],
  ['Plane.distanceToPoint', 'pl v3', (p, v) => p.distanceToPoint(v)],
  ['Plane.distanceToSphere', 'pl sph', (p, s) => p.distanceToSphere(s)],
  ['Plane.projectPoint', 'pl v3', (p, v) => p.projectPoint(v, V3())],
  ['Plane.intersectLine', 'pl l3', (p, l) => p.intersectLine(l, V3()), 12],
  ['Plane.intersectsLine', 'pl l3', (p, l) => p.intersectsLine(l)],
  ['Plane.intersectsBox', 'pl box3', (p, b) => p.intersectsBox(b)],
  ['Plane.intersectsSphere', 'pl sph', (p, s) => p.intersectsSphere(s)],
  ['Plane.coplanarPoint', 'pl', (p) => p.coplanarPoint(V3())],
  ['Plane.applyMatrix4', 'pl m4', (p, m) => p.applyMatrix4(m)],
  ['Plane.applyMatrix4+normalMatrix', 'pl m4 m3', (p, m, nm) => p.applyMatrix4(m, nm)],
  ['Plane.translate', 'pl v3', (p, v) => p.translate(v)],
  ['Plane.equals', 'pl pl', (p, q) => [p.equals(p.clone()), p.equals(q)]],

  ['Triangle.getNormal', 'tri', (t) => t.getNormal(V3())],
  ['Triangle.getBarycoord', 'tri v3', (t, p) => { const w = V3(); return [w, t.getBarycoord(p, w) !== null]; }],
  ['Triangle.containsPoint', 'tri v3', (t, p) => t.containsPoint(p), 12],
  ['Triangle.getInterpolation', 'tri v3 v4 v4 v4', (t, p, a, b, c) => { const w = new T.Vector4(); return [w, t.getInterpolation(p, a, b, c, w) !== null]; }],
  ['Triangle.isFrontFacing', 'tri v3', (t, d) => t.isFrontFacing(d)],
  ['Triangle.getArea', 'tri', (t) => t.getArea()],
  ['Triangle.getMidpoint', 'tri', (t) => t.getMidpoint(V3())],
  ['Triangle.getPlane', 'tri', (t) => t.getPlane(new T.Plane())],
  ['Triangle.intersectsBox', 'tri box3', (t, b) => t.intersectsBox(b), 12],
  ['Triangle.closestPointToPoint', 'tri v3', (t, p) => t.closestPointToPoint(p, V3()), 20],

  ['Frustum.setFromProjectionMatrix', 'm4 n', (m, s) => {
    const sys = s > 0 ? 2000 : s < 0 ? 2001 : 1999;
    const f = new T.Frustum();
    let ok = true;
    try { f.setFromProjectionMatrix(m, sys); } catch { ok = false; f.planes.forEach((p) => p.set(new T.Vector3(1, 0, 0), 0)); }
    return [f.planes, ok];
  }, 12, (m, s) => [...m.elements, s > 0 ? 2000 : s < 0 ? 2001 : 1999]],
  ['Frustum.intersectsSphere', 'fr sph', (f, s) => f.intersectsSphere(s), 12],
  ['Frustum.intersectsSphereTransformed', 'fr sph m4', (f, s, m) => f.intersectsSphere(s.clone().applyMatrix4(m)), 12],
  ['Frustum.intersectsSprite', 'fr m4', (f, m) => { const o = new T.Sprite(); o.matrixWorld.copy(m); return f.intersectsSprite(o); }, 12],
  ['Frustum.intersectsBox', 'fr box3', (f, b) => f.intersectsBox(b), 12],
  ['Frustum.containsPoint', 'fr v3', (f, p) => f.containsPoint(p), 12],

  ['Spherical.makeSafe', 'n n n', (r, p, t) => { const s = new T.Spherical(r, p * 2, t).makeSafe(); return [s.radius, s.phi, s.theta]; }, 6, (r, p, t) => [r, p * 2, t]],
  ['Spherical.setFromCartesianCoords', 'n n n', (x, y, z) => { const s = new T.Spherical().setFromCartesianCoords(x, y, z); return [s.radius, s.phi, s.theta]; }],
  ['Cylindrical.setFromCartesianCoords', 'n n n', (x, y, z) => { const s = new T.Cylindrical().setFromCartesianCoords(x, y, z); return [s.radius, s.theta, s.y]; }],

  ['Line3.getCenter', 'l3', (l) => l.getCenter(V3())],
  ['Line3.delta', 'l3', (l) => l.delta(V3())],
  ['Line3.distanceSq', 'l3', (l) => l.distanceSq()],
  ['Line3.distance', 'l3', (l) => l.distance()],
  ['Line3.at', 'l3 n', (l, t) => l.at(t, V3())],
  ['Line3.closestPointToPointParameter', 'l3 v3 b', (l, p, c) => l.closestPointToPointParameter(p, c)],
  ['Line3.closestPointToPoint', 'l3 v3 b', (l, p, c) => l.closestPointToPoint(p, c, V3())],
  ['Line3.applyMatrix4', 'l3 m4', (l, m) => [l.applyMatrix4(m).start, l.end]],

  ['OBB.getSize', 'obb', (o) => o.getSize(V3())],
  ['OBB.clampPoint', 'obb v3', (o, p) => o.clampPoint(p, V3())],
  ['OBB.containsPoint', 'obb v3', (o, p) => o.containsPoint(p), 12],
  ['OBB.intersectsBox3', 'obb box3', (o, b) => o.intersectsBox3(b), 12],
  ['OBB.intersectsSphere', 'obb sph', (o, s) => o.intersectsSphere(s), 12],
  ['OBB.intersectsOBB', 'obb obb n', (o, p, e) => o.intersectsOBB(p, Math.abs(e) * 1e-3), 20],
  ['OBB.intersectsPlane', 'obb pl', (o, p) => o.intersectsPlane(p), 12],
  ['OBB.intersectRay', 'obb ray', (o, r) => o.intersectRay(r, V3()), 16],
  ['OBB.intersectsRay', 'obb ray', (o, r) => o.intersectsRay(r), 12],
  ['OBB.fromBox3', 'box3', (b) => new OBB().fromBox3(b)],
  ['OBB.equals', 'obb obb', (o, p) => [o.equals(o.clone()), o.equals(p)]],
  ['OBB.applyMatrix4', 'obb m4', (o, m) => o.applyMatrix4(m), 12],

  ['Capsule.getCenter', 'v3 v3 n', (s, e, r) => new Capsule(s, e, r).getCenter(V3())],
  ['Capsule.translate', 'v3 v3 n v3', (s, e, r, v) => { const c = new Capsule(s, e, r); c.translate(v); return [c.start, c.end]; }],
];

// The counts above weigh the ops by how many branches they have; one case
// per 12 of that (at least one per op) keeps fixtures.txt near 30 KB. The JS
// parity suite (crates/threers-js/test/math-parity.test.mjs) covers volume.
const out = [];
for (const [op, sig, call, count = 4, inputsOf] of ops) {
  const ks = sig.split(' ').map((k) => kinds[k]);
  for (let i = 0; i < Math.ceil(count / 12); i++) {
    const args = ks.map(([gen]) => gen());
    let input = args.flatMap((a, j) => ks[j][1](a));
    if (op === 'OBB.intersectsOBB') input[input.length - 1] = Math.abs(args[2]) * 1e-3;
    if (inputsOf) input = inputsOf(...args);
    // Inputs are taken before the call: it may change them.
    const snapshot = input.map(String).join(' ');
    let res = call(...args);
    // A mutating method returns its receiver, flattened like any value.
    out.push(`${op}|${snapshot}|${flat(res).map(String).join(' ')}`);
  }
}
const file = join(repo, 'src/three_shim/bounds/fixtures.txt');
writeFileSync(file, out.join('\n') + '\n');
console.log(`${out.length} cases → ${file}`);
