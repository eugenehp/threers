// Writes src/three_shim/object3d/fixtures.rs: inputs and three.js r165's
// outputs for the transform kernels in three_shim::object3d, which its tests
// replay. Run from the repo root:
//   node web/scripts/gen-object3d-fixtures.mjs [path/to/three.module.js]
import { writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const repo = join(dirname(fileURLToPath(import.meta.url)), '../..');
const T = await import(pathToFileURL(process.argv[2] || join(repo, 'web/node_modules/three/build/three.module.js')).href);
const { Object3D, PerspectiveCamera, Vector3: V3, Quaternion: Q, Matrix4: M4, Layers } = T;

let seed = 11;
const rnd = () => ((seed = (seed * 16807) % 2147483647) / 2147483647) * 4 - 2;
const v3 = () => new V3(rnd(), rnd(), rnd());
const q = () => new Q(rnd(), rnd(), rnd(), rnd()).normalize();
const pos = () => new V3(0.5 + Math.abs(rnd()), 0.5 + Math.abs(rnd()), 0.5 + Math.abs(rnd()));
const obj = (o = new Object3D()) => { o.position.copy(v3()); o.quaternion.copy(q()); o.scale.copy(pos()); return o; };
const trs = () => new M4().compose(v3(), q(), pos());
const f = (xs) => `&[${xs.map((x) => (Number.isInteger(x) ? x.toFixed(1) : String(x))).join(', ')}]`;
const V = (v) => [v.x, v.y, v.z];
const QQ = (v) => [v.x, v.y, v.z, v.w];
const out = [];
const line = (name, ...arrs) => out.push(`pub(super) const ${name}: [&[f64]; ${arrs.length}] = [${arrs.map(f).join(', ')}];`);

// ---- the subtree pass ----
// Nodes in pre-order: 0 root, 1 child of 0 (matrixAutoUpdate off), 2 child of
// 1 (matrixWorldAutoUpdate off), 3 child of 2, 4 child of 0. The root has an
// outer parent.
function tree() {
  const outer = obj(); outer.updateMatrixWorld(true);
  const n = [obj(), obj(), obj(), obj(), obj()];
  outer.add(n[0]); n[0].add(n[1]); n[1].add(n[2]); n[2].add(n[3]); n[0].add(n[4]);
  n[1].matrixAutoUpdate = false; n[1].matrix.copy(trs());
  n[2].matrixWorldAutoUpdate = false; n[2].matrixWorld.copy(trs());
  n[0].matrixAutoUpdate = false; n[0].matrix.copy(trs()); n[0].matrixWorld.copy(trs());
  for (const o of n) o.matrixWorldNeedsUpdate = false;
  return { outer, n };
}
const parents = [-1, 0, 1, 2, 0];
function flat(t, mode, force, from = 0) {
  const b = [mode, force ? 1 : 0, 1, 0, ...t.outer.matrixWorld.elements];
  t.n.slice(from).forEach((o, i) => {
    const flags = (o.matrixAutoUpdate ? 1 : 0) | (o.matrixWorldAutoUpdate ? 2 : 0) | (o.matrixWorldNeedsUpdate ? 4 : 0);
    b.push(i === 0 ? -1 : parents[i + from] - from, flags, ...V(o.position), ...QQ(o.quaternion), ...V(o.scale), ...o.matrix.elements, ...o.matrixWorld.elements);
  });
  return b;
}
const result = (t, from = 0) => t.n.slice(from).flatMap((o) => [...o.matrix.elements, ...o.matrixWorld.elements, o.matrixWorldNeedsUpdate ? 1 : 0]);
for (const [name, force] of [['UMW_UNFORCED', false], ['UMW_FORCED', true]]) {
  seed = 99; const t = tree();
  const b = flat(t, 0, force);
  t.n[0].updateMatrixWorld(force);
  line(name, b, result(t));
}
{
  // updateWorldMatrix(true, true) from node 1: the chain 0, then 1's subtree.
  seed = 99; const t = tree();
  const b = flat(t, 1, false);
  b[3] = 1; // the call is on node 1; node 0 is its ancestor
  b.splice(20 + 44 * 4, 44); // node 4 isn't on the chain or under 1
  t.n[1].updateWorldMatrix(true, true);
  line('UWM', b, result(t).slice(0, 33 * 4));
}

// ---- one object ----
seed = 5;
for (const [name, mau] of [['APPLY_MATRIX4_AUTO', true], ['APPLY_MATRIX4_MANUAL', false]]) {
  const o = obj(); o.matrixAutoUpdate = mau; o.matrix.copy(trs());
  const m = trs();
  const inp = [...m.elements, ...o.matrix.elements, ...V(o.position), ...QQ(o.quaternion), ...V(o.scale)];
  o.applyMatrix4(m);
  line(name, inp, [...o.matrix.elements, ...V(o.position), ...QQ(o.quaternion), ...V(o.scale)]);
}
{
  const o = obj(), a = q(), i = QQ(o.quaternion); o.applyQuaternion(a);
  line('APPLY_QUATERNION', [...i, ...QQ(a)], QQ(o.quaternion));
}
for (const [name, fn] of [['ROTATE_ON_AXIS', 'rotateOnAxis'], ['ROTATE_ON_WORLD_AXIS', 'rotateOnWorldAxis']]) {
  const o = obj(), axis = v3().normalize(), angle = rnd(), i = QQ(o.quaternion); o[fn](axis, angle);
  line(name, [...i, ...V(axis), angle], QQ(o.quaternion));
}
{
  const o = obj(), angle = rnd(), i = QQ(o.quaternion); o.rotateY(angle);
  line('ROTATE_Y', [...i, angle], QQ(o.quaternion));
}
{
  const o = obj(), axis = v3().normalize(), d = rnd(), i = [...V(o.position), ...QQ(o.quaternion)]; o.translateOnAxis(axis, d);
  line('TRANSLATE_ON_AXIS', [...i, ...V(axis), d], V(o.position));
}
{
  const p = obj(), o = obj(); p.add(o); o.updateWorldMatrix(true, false);
  const v = v3(), w = o.matrixWorld.elements.slice();
  line('LOCAL_WORLD', [...V(v), ...w], V(o.localToWorld(v.clone())), V(o.worldToLocal(v.clone())));
  line('WORLD_DECOMPOSE', w, QQ(o.getWorldQuaternion(new Q())), V(o.getWorldScale(new V3())), V(o.getWorldDirection(new V3())), V(o.getWorldPosition(new V3())));
}
for (const [name, make] of [['LOOK_AT_OBJECT', () => obj()], ['LOOK_AT_CAMERA', () => obj(new PerspectiveCamera())]]) {
  const p = obj(), o = make(); p.add(o); o.up.copy(v3().normalize()); o.updateWorldMatrix(true, false);
  const t = v3(), inp = [...o.matrixWorld.elements, ...V(t), ...V(o.up), ...p.matrixWorld.elements];
  o.lookAt(t);
  line(name, inp, QQ(o.quaternion));
}
{
  const oldP = obj(), newP = obj(), o = obj(); oldP.add(o); oldP.updateMatrixWorld(true); newP.updateMatrixWorld(true);
  const inp = [...newP.matrixWorld.elements, ...oldP.matrixWorld.elements, ...o.matrix.elements, ...V(o.position), ...QQ(o.quaternion), ...V(o.scale)];
  newP.attach(o);
  line('ATTACH', inp, [...o.matrix.elements, ...V(o.position), ...QQ(o.quaternion), ...V(o.scale)]);
}
{
  // [mask, channel, set, enable, toggle, disable, isEnabled] per row.
  const rows = [];
  for (const [mask, ch] of [[1, 0], [5, 2], [-1, 31], [0x7f, 3], [2, 33], [-2147483648, 31], [9, 1.7], [3, -1]]) {
    const l = new Layers(); l.mask = mask;
    const r = (fn) => { const c = new Layers(); c.mask = mask; c[fn](ch); return c.mask; };
    rows.push(mask, ch, r('set'), r('enable'), r('toggle'), r('disable'), l.isEnabled(ch) ? 1 : 0);
  }
  line('LAYERS', rows);
}
writeFileSync(join(repo, 'src/three_shim/object3d/fixtures.rs'),
  `// Generated by web/scripts/gen-object3d-fixtures.mjs from three.js r165; do not edit.\n${out.join('\n')}\n`);
