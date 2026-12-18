// The shim's object kinds against three.js r165: Skeleton (calculateInverses,
// pose, update, getBoneByName), SkinnedMesh (normalizeSkinWeights,
// applyBoneTransform, the bind modes), InstancedMesh bounds, Line /
// LineSegments computeLineDistances and LOD.addLevel, each built the same on
// both sides. Their computation is in src/three_shim/object3d/kinds.rs.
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
  if (typeof m.shimSkeletonInvertAll !== 'function') return null;
  m.initSync({ module: readFileSync(join(dir, 'threers_bg.wasm')) });
  const web = join(repo, 'web');
  const src = readFileSync(join(web, 'threejs-shim.js'), 'utf8')
    .replaceAll("'./pkg/threers.js'", JSON.stringify(pkgUrl))
    .replace(/from '\.\/([^']+)'/g, (_, p) => `from ${JSON.stringify(pathToFileURL(join(web, p)).href)}`);
  const file = join(mkdtempSync(join(tmpdir(), 'threers-kinds-')), 'shim.mjs');
  writeFileSync(file, src);
  return import(pathToFileURL(file).href);
}

const haveThree = existsSync(join(threeDir, 'build/three.module.js'));
const S = existsSync(join(pkgDir, 'threers_bg.wasm')) ? await loadShimOver(pkgDir) : null;
const THREE = haveThree ? await import(pathToFileURL(join(threeDir, 'build/three.module.js')).href) : null;
const skip = (!S && `no wasm build with the object-kind kernels in ${pkgDir}`) || (!haveThree && 'three missing');
if (skip && process.env.THREERS_REQUIRE_PKG) throw new Error(`THREERS_REQUIRE_PKG is set, but: ${skip}`);

function near(a, b, what) {
  a = Array.from(a);
  b = Array.from(b);
  assert.equal(a.length, b.length, `${what}: length`);
  a.forEach((x, i) => assert.ok(Math.abs(x - b[i]) <= 1e-6 * Math.max(1, Math.abs(b[i])), `${what}[${i}]: ${x} vs ${b[i]}`));
}

/// Two bones (the second the first's child) under a SkinnedMesh with one
/// triangle weighted to both, the root then turned.
function rig(T) {
  const root = new T.Bone(), child = new T.Bone();
  root.name = 'root';
  child.name = 'child';
  root.position.set(1, 2, 3);
  root.rotation.set(0.3, -0.2, 0.7);
  root.scale.set(1.5, 0.5, 2);
  child.position.set(0.25, -1, 0.5);
  child.rotation.set(-0.4, 0.9, 0.1);
  root.add(child);
  const g = new T.BufferGeometry();
  g.setAttribute('position', new T.BufferAttribute(new Float32Array([0.3, -0.7, 1.1, 1, 0, 0, 0, 1, 0]), 3));
  g.setAttribute('skinIndex', new T.BufferAttribute(new Uint16Array([0, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0]), 4));
  g.setAttribute('skinWeight', new T.BufferAttribute(new Float32Array([1, 3, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0]), 4));
  const mesh = new T.SkinnedMesh(g, new T.MeshBasicMaterial());
  mesh.position.set(0.5, 0, -1);
  mesh.add(root);
  mesh.updateMatrixWorld(true);
  const skeleton = new T.Skeleton([root, child]);
  mesh.bind(skeleton);
  root.rotation.z += 0.3;
  mesh.updateMatrixWorld(true);
  return { root, child, mesh, skeleton };
}

describe('object kinds against three.js r165', { skip }, () => {
  it('Skeleton and SkinnedMesh', () => {
    const [s, t] = [rig(S), rig(THREE)];
    s.skeleton.boneInverses.forEach((m, i) => near(m.elements, t.skeleton.boneInverses[i].elements, `inverse ${i}`));
    s.skeleton.update();
    t.skeleton.update();
    near(s.skeleton.boneMatrices, t.skeleton.boneMatrices, 'boneMatrices');
    near(s.mesh.applyBoneTransform(0, new S.Vector3(0.3, -0.7, 1.1)).toArray(),
      t.mesh.applyBoneTransform(0, new THREE.Vector3(0.3, -0.7, 1.1)).toArray(), 'applyBoneTransform');
    s.mesh.normalizeSkinWeights();
    t.mesh.normalizeSkinWeights();
    near(s.mesh.geometry.attributes.skinWeight.array, t.mesh.geometry.attributes.skinWeight.array, 'skinWeight');
    s.mesh.bindMode = t.mesh.bindMode = 'detached';
    s.mesh.updateMatrixWorld(true);
    t.mesh.updateMatrixWorld(true);
    near(s.mesh.bindMatrixInverse.elements, t.mesh.bindMatrixInverse.elements, 'detached bindMatrixInverse');
    s.skeleton.pose();
    t.skeleton.pose();
    for (const k of ['root', 'child']) {
      near(s[k].matrix.elements, t[k].matrix.elements, `${k} matrix after pose`);
      near(s[k].quaternion.toArray(), t[k].quaternion.toArray(), `${k} quaternion after pose`);
      near(s[k].scale.toArray(), t[k].scale.toArray(), `${k} scale after pose`);
    }
    assert.equal(s.skeleton.getBoneByName('child'), s.child);
    assert.equal(s.skeleton.getBoneByName('none'), undefined);
  });

  it('InstancedMesh bounds', () => {
    const [s, t] = [S, THREE].map((T) => {
      const m = new T.InstancedMesh(new T.BoxGeometry(1, 2, 3), new T.MeshBasicMaterial(), 3);
      const o = new T.Object3D();
      o.position.set(4, -1, 2);
      o.rotation.set(0.5, 0.2, -0.3);
      o.updateMatrix();
      m.setMatrixAt(1, o.matrix);
      m.computeBoundingBox();
      m.computeBoundingSphere();
      return m;
    });
    near([...s.boundingBox.min.toArray(), ...s.boundingBox.max.toArray()],
      [...t.boundingBox.min.toArray(), ...t.boundingBox.max.toArray()], 'boundingBox');
    near([...s.boundingSphere.center.toArray(), s.boundingSphere.radius],
      [...t.boundingSphere.center.toArray(), t.boundingSphere.radius], 'boundingSphere');
  });

  it('line distances and LOD levels', () => {
    const points = [0, 0, 0, 1, 2, 2, 1, 2, -1, 4, 6, -1];
    for (const kind of ['Line', 'LineSegments']) {
      const [s, t] = [S, THREE].map((T) => {
        const g = new T.BufferGeometry();
        g.setAttribute('position', new T.BufferAttribute(new Float32Array(points), 3));
        return new T[kind](g, new T.LineBasicMaterial()).computeLineDistances();
      });
      near(s.geometry.attributes.lineDistance.array, t.geometry.attributes.lineDistance.array, kind);
    }
    const [s, t] = [S, THREE].map((T) => {
      const lod = new T.LOD();
      for (const d of [10, -5, 50, 10, 0]) lod.addLevel(new T.Object3D(), d, 0.1);
      return lod.levels.map((l) => l.distance);
    });
    assert.deepEqual(s, t);
  });
});
