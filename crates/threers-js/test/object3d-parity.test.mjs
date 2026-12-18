// The shim's Object3D transforms against three.js r165: the same seeded scene
// built with both, then `updateMatrixWorld` (forced and not) and
// `updateWorldMatrix` (with and without parents and children) over a graph
// with `matrixAutoUpdate` off, `matrixWorldAutoUpdate` off, and cameras whose
// own update methods run inside the pass, then `attach`, `lookAt`,
// `applyMatrix4`, the rotations and translations, and the world getters. Every
// node's matrix, matrixWorld and matrixWorldNeedsUpdate is compared after each
// step. Both sides compute in f64, so they agree to 1e-9.
//
// The shim runs as a module over a real wasm build (`THREERS_PKG_DIR`, else
// web/pkg); three.js is web/node_modules/three (0.165).

import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { existsSync, readFileSync, writeFileSync, mkdtempSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const repo = join(dirname(fileURLToPath(import.meta.url)), '../../..');
const threeDir = join(repo, 'web/node_modules/three');
const pkgDir = process.env.THREERS_PKG_DIR || join(repo, 'web/pkg');

async function loadShimOver(dir) {
  const pkgUrl = pathToFileURL(join(dir, 'threers.js')).href;
  const m = await import(pkgUrl);
  if (typeof m.object3dUpdateWorldMatrices !== 'function') return null;
  m.initSync({ module: readFileSync(join(dir, 'threers_bg.wasm')) });
  const web = join(repo, 'web');
  const src = readFileSync(join(web, 'threejs-shim.js'), 'utf8')
    .replaceAll("'./pkg/threers.js'", JSON.stringify(pkgUrl))
    .replace(/from '\.\/([^']+)'/g, (_, p) => `from ${JSON.stringify(pathToFileURL(join(web, p)).href)}`);
  const file = join(mkdtempSync(join(tmpdir(), 'threers-o3d-')), 'shim.mjs');
  writeFileSync(file, src);
  return import(pathToFileURL(file).href);
}

const haveThree = existsSync(join(threeDir, 'build/three.module.js'));
const S = existsSync(join(pkgDir, 'threers_bg.wasm')) ? await loadShimOver(pkgDir) : null;
const THREE = haveThree ? await import(pathToFileURL(join(threeDir, 'build/three.module.js')).href) : null;
const skip = (!S && `no wasm build with the Object3D kernels in ${pkgDir}`) || (!haveThree && 'three missing');
if (skip && process.env.THREERS_REQUIRE_PKG) throw new Error(`THREERS_REQUIRE_PKG is set, but: ${skip}`);

function near(a, b, what) {
  assert.equal(a.length, b.length, `${what}: length`);
  for (let i = 0; i < a.length; i++) {
    assert.ok(Math.abs(a[i] - b[i]) <= 1e-9 * Math.max(1, Math.abs(b[i])), `${what}[${i}]: ${a[i]} vs three.js ${b[i]}`);
  }
}

/// The scene, built from `L` (the shim or three.js) with the same draws:
///   scene ─ a ─ b (matrixAutoUpdate off) ─ c (matrixWorldAutoUpdate off) ─ d
///         │   └ cam (PerspectiveCamera) ─ e
///         └ f ─ g
function build(L) {
  let seed = 7;
  const r = () => ((seed = (seed * 16807) % 2147483647) / 2147483647) * 4 - 2;
  const place = (o) => {
    o.position.set(r(), r(), r());
    o.quaternion.set(r(), r(), r(), r()).normalize();
    o.scale.set(0.5 + Math.abs(r()), 0.5 + Math.abs(r()), 0.5 + Math.abs(r()));
    return o;
  };
  const n = {};
  n.scene = new L.Scene();
  for (const k of ['a', 'b', 'c', 'd', 'e', 'f', 'g']) n[k] = place(new L.Object3D());
  n.cam = place(new L.PerspectiveCamera(50, 1.5, 0.1, 100));
  n.scene.add(n.a); n.a.add(n.b); n.b.add(n.c); n.c.add(n.d);
  n.a.add(n.cam); n.cam.add(n.e); n.scene.add(n.f); n.f.add(n.g);
  n.b.matrixAutoUpdate = false;
  n.b.matrix.compose(new L.Vector3(r(), r(), r()), new L.Quaternion(r(), r(), r(), r()).normalize(), new L.Vector3(1.2, 0.7, 1.9));
  n.c.matrixWorldAutoUpdate = false;
  return { n, r };
}

function compare(s, t, what) {
  for (const k of Object.keys(t.n)) {
    near(s.n[k].matrix.elements, t.n[k].matrix.elements, `${what}: ${k}.matrix`);
    near(s.n[k].matrixWorld.elements, t.n[k].matrixWorld.elements, `${what}: ${k}.matrixWorld`);
    assert.equal(s.n[k].matrixWorldNeedsUpdate, t.n[k].matrixWorldNeedsUpdate, `${what}: ${k}.matrixWorldNeedsUpdate`);
  }
  near(s.n.cam.matrixWorldInverse.elements, t.n.cam.matrixWorldInverse.elements, `${what}: cam.matrixWorldInverse`);
}

/// `step` run on both scenes, then everything compared.
function both(s, t, what, step) {
  step(s.n, S, s.r);
  step(t.n, THREE, t.r);
  compare(s, t, what);
}

describe('Object3D transforms against three.js r165', { skip }, () => {
  it('updateMatrixWorld and updateWorldMatrix over the graph', () => {
    const s = build(S), t = build(THREE);
    both(s, t, 'first updateMatrixWorld', (n) => n.scene.updateMatrixWorld());
    both(s, t, 'moved, unforced', (n, L, r) => {
      const x = r(), y = r();
      n.d.position.set(x, y, 1); n.e.position.set(y, x, 2); n.c.position.set(1, x, y);
      n.scene.updateMatrixWorld();
    });
    both(s, t, 'forced', (n, L, r) => { n.c.position.x = r(); n.scene.updateMatrixWorld(true); });
    both(s, t, 'updateWorldMatrix(true, false) on a leaf', (n, L, r) => {
      n.a.position.y = r(); n.g.position.z = r(); n.e.updateWorldMatrix(true, false);
    });
    both(s, t, 'updateWorldMatrix(true, true) mid-graph', (n, L, r) => {
      n.a.rotation.x = r(); n.d.position.x = r(); n.b.updateWorldMatrix(true, true);
    });
    both(s, t, 'updateWorldMatrix(false, true) on a camera', (n, L, r) => {
      n.e.scale.y = 2; n.cam.position.z = r(); n.cam.updateWorldMatrix(false, true);
    });
    both(s, t, 'under a node without matrixWorldAutoUpdate', (n, L, r) => {
      n.d.position.y = r(); n.d.updateWorldMatrix(true, false);
    });
  });

  it('reads nothing below a node with its own update method', () => {
    for (const L of [S, THREE]) {
      const scene = new L.Scene(), own = new L.Object3D(), below = new L.Object3D(), leaf = new L.Object3D();
      scene.add(own); own.add(below); below.add(leaf);
      own.updateMatrixWorld = function () { this.calls = (this.calls ?? 0) + 1; };
      own.updateWorldMatrix = function () { this.calls = (this.calls ?? 0) + 1; };
      // The first pass also builds the shim's scene mirror, which walks it all.
      scene.updateMatrixWorld(true);
      let reads = 0;
      const kids = below.children;
      Object.defineProperty(below, 'children', { get: () => { reads++; return kids; } });
      scene.updateMatrixWorld(true);
      scene.updateMatrixWorld();
      scene.updateWorldMatrix(false, true);
      assert.equal(own.calls, 4, 'the overriding node is called once a pass');
      assert.equal(reads, 0, 'its subtree is not walked');
      assert.deepEqual(below.matrixWorld.elements, new L.Matrix4().elements, 'nor computed');
    }
  });

  it('attach, lookAt, applyMatrix4, rotations and the world getters', () => {
    const s = build(S), t = build(THREE);
    both(s, t, 'setup', (n) => n.scene.updateMatrixWorld(true));
    both(s, t, 'attach', (n) => { n.f.attach(n.e); n.scene.updateMatrixWorld(); });
    both(s, t, 'lookAt', (n, L, r) => {
      const x = r(), y = r(), z = r();
      n.g.lookAt(x, y, z); n.cam.lookAt(new L.Vector3(z, x, y)); n.scene.updateMatrixWorld();
    });
    both(s, t, 'applyMatrix4', (n, L, r) => {
      const m = new L.Matrix4().compose(new L.Vector3(r(), r(), r()), new L.Quaternion(r(), r(), r(), r()).normalize(), new L.Vector3(1, 2, 3));
      n.g.applyMatrix4(m); n.b.applyMatrix4(m); n.scene.updateMatrixWorld();
    });
    both(s, t, 'rotations and translations', (n, L, r) => {
      const axis = new L.Vector3(r(), r(), r()).normalize();
      n.d.rotateOnAxis(axis, r()); n.d.rotateOnWorldAxis(axis, r()); n.g.rotateX(r()).rotateY(r()).rotateZ(r());
      n.g.translateOnAxis(axis, r()); n.g.translateX(r()).translateY(r()).translateZ(r());
      n.f.applyQuaternion(new L.Quaternion(r(), r(), r(), r()).normalize());
      n.scene.updateMatrixWorld();
    });
    const get = (n, L) => {
      const v = new L.Vector3(0.3, -1.2, 2.5), out = [];
      for (const k of ['d', 'g', 'cam']) {
        const o = n[k];
        out.push(...o.localToWorld(v.clone()).toArray(), ...o.worldToLocal(v.clone()).toArray());
        out.push(...o.getWorldPosition(new L.Vector3()).toArray(), ...o.getWorldQuaternion(new L.Quaternion()).toArray());
        out.push(...o.getWorldScale(new L.Vector3()).toArray(), ...o.getWorldDirection(new L.Vector3()).toArray());
      }
      return out;
    };
    near(get(s.n, S), get(t.n, THREE), 'world getters');
  });

  it('Layers matches three.js bit for bit', () => {
    for (const [mask, ch] of [[1, 0], [5, 2], [-1, 31], [2, 33], [9, 1.7], [3, -1]]) {
      for (const fn of ['set', 'enable', 'toggle', 'disable']) {
        const a = new S.Layers(), b = new THREE.Layers();
        a.mask = mask; b.mask = mask; a[fn](ch); b[fn](ch);
        assert.equal(a.mask, b.mask, `${fn}(${ch}) on ${mask}`);
      }
      const a = new S.Layers(), b = new THREE.Layers(), o = new S.Layers(), p = new THREE.Layers();
      a.mask = mask; b.mask = mask; o.mask = 6; p.mask = 6;
      assert.equal(a.isEnabled(ch), b.isEnabled(ch), `isEnabled(${ch}) on ${mask}`);
      assert.equal(a.test(o), b.test(p), `test on ${mask}`);
    }
  });

  it('toJSON writes r165\'s layout for a small hierarchy', () => {
    // root (Group, userData) ─ a (castShadow, hidden, renderOrder, layers,
    // matrixAutoUpdate off) ─ b (frustumCulled off, receiveShadow, up)
    //                        └ c (default: no optional keys)
    const tree = (L) => {
      const { n } = build(L);
      const root = new L.Group();
      root.name = 'root';
      root.userData = { tag: 'x', n: 2 };
      n.a.castShadow = true; n.a.visible = false; n.a.renderOrder = 3; n.a.layers.enable(4);
      n.a.matrixAutoUpdate = false; n.a.matrix.compose(n.a.position, n.a.quaternion, n.a.scale);
      n.b.matrixAutoUpdate = true; n.b.frustumCulled = false; n.b.receiveShadow = true; n.b.name = 'b'; n.b.up.set(0, 0, 1);
      n.a.parent?.remove(n.a); n.a.remove(n.cam); n.b.parent?.remove(n.b); n.c.parent?.remove(n.c); n.d.parent?.remove(n.d);
      root.add(n.a); n.a.add(n.b); n.a.add(n.c);
      root.updateMatrixWorld(true);
      return root;
    };
    // uuids differ between the two, so each becomes its first-seen position;
    // numbers are compared to 12 significant digits. Key order is compared.
    const canon = (json) => {
      const ids = new Map();
      return JSON.stringify(json, (k, v) => {
        if (k === 'uuid') { if (!ids.has(v)) ids.set(v, `#${ids.size}`); return ids.get(v); }
        return typeof v === 'number' ? Number(v.toPrecision(12)) : v;
      });
    };
    const s = tree(S), t = tree(THREE);
    assert.equal(canon(s.toJSON()), canon(t.toJSON()), 'root toJSON');
    assert.equal(canon(JSON.parse(JSON.stringify(s))), canon(JSON.parse(JSON.stringify(t))), 'JSON.stringify');
    const leaf = s.children[0].children[1].toJSON();
    assert.deepEqual(Object.keys(leaf.object), ['uuid', 'type', 'layers', 'matrix', 'up'], 'defaults are left out');
    // A library entry: written once, in its section, without metadata.
    const mesh = (L) => {
      const g = new L.Group(), geo = new L.BufferGeometry();
      geo.setAttribute('position', new L.BufferAttribute(new Float32Array([0, 0, 0, 1, 0, 0, 0, 1, 0]), 3));
      g.add(new L.Mesh(geo, new L.MeshBasicMaterial()), new L.Mesh(geo, new L.MeshBasicMaterial()));
      return g.toJSON();
    };
    const sm = mesh(S), tm = mesh(THREE);
    assert.equal(sm.geometries.length, tm.geometries.length, 'one geometry for two meshes');
    assert.equal(sm.geometries[0].metadata, undefined, 'library entries lose their metadata');
    assert.deepEqual(Object.keys(sm), Object.keys(tm), 'root sections');
    assert.deepEqual(sm.object.children.map((c) => Object.keys(c)), tm.object.children.map((c) => Object.keys(c)), 'mesh keys');
  });
});
