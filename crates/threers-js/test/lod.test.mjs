// The shim's `LOD` over the Rust core's, against three.js r165's on the same
// scenes: `update(camera)` (zoom and hysteresis included), the level a
// distance picks, `getCurrentLevel()`, levels added out of order or after the
// LOD has a node, a level whose node is re-created, and `clone()`. Then a
// render: the SVG renderer picks levels in Rust as three.js's renderer does,
// and the levels' `visible` is read back.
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
  if (typeof m.WebScene?.prototype?.createLod !== 'function') return null;
  m.initSync({ module: readFileSync(join(dir, 'threers_bg.wasm')) });
  const web = join(repo, 'web');
  const src = readFileSync(join(web, 'threejs-shim.js'), 'utf8')
    .replaceAll("'./pkg/threers.js'", JSON.stringify(pkgUrl))
    .replace(/from '\.\/([^']+)'/g, (_, p) => `from ${JSON.stringify(pathToFileURL(join(web, p)).href)}`);
  const file = join(mkdtempSync(join(tmpdir(), 'threers-lod-')), 'shim.mjs');
  writeFileSync(file, src);
  return import(pathToFileURL(file).href);
}

const haveThree = existsSync(join(threeDir, 'build/three.module.js'));
const S = existsSync(join(pkgDir, 'threers_bg.wasm')) ? await loadShimOver(pkgDir) : null;
const THREE = haveThree ? await import(pathToFileURL(join(threeDir, 'build/three.module.js')).href) : null;
const skip = (!S && `no wasm build with createLod in ${pkgDir}`) || (!haveThree && 'three missing');
if (skip && process.env.THREERS_REQUIRE_PKG) throw new Error(`THREERS_REQUIRE_PKG is set, but: ${skip}`);

/// The same LOD built on one side: levels at 0, 10 (hysteresis 0.2) and 50,
/// added out of order, under a scene, offset so distance is from the world
/// position. Returns [scene, lod, [near, mid, far]].
function build(T) {
  const scene = new T.Scene();
  const parent = new T.Group();
  parent.position.set(5, 0, 0);
  scene.add(parent);
  const lod = new T.LOD();
  lod.position.set(0, 0, -5);
  parent.add(lod);
  const near = new T.Group(), mid = new T.Group(), far = new T.Group();
  lod.addLevel(far, -50);
  lod.addLevel(near, 0);
  lod.addLevel(mid, 10, 0.2);
  scene.updateMatrixWorld();
  return [scene, lod, [near, mid, far]];
}

function camera(T, z, zoom = 1) {
  const c = new T.PerspectiveCamera(50, 1, 0.1, 1000);
  c.position.set(5, 0, -5 + z);
  c.zoom = zoom;
  c.updateMatrixWorld();
  return c;
}

const shown = (levels) => levels.map((o) => o.visible);

describe('LOD over the Rust core, against three.js r165', { skip }, () => {
  it('update(camera) shows the level three.js shows, with hysteresis and zoom', () => {
    const [, sLod, sLevels] = build(S);
    const [, tLod, tLevels] = build(THREE);
    assert.deepEqual(sLod.levels.map((l) => l.distance), [0, 10, 50]);
    // A walk out and back in, through the hysteresis band of the middle
    // level (shown from 10, held down to 8), and once at zoom 2.
    for (const [z, zoom] of [[1, 1], [9, 1], [10, 1], [9, 1], [8.5, 1], [7.9, 1], [60, 1], [30, 1], [60, 2], [1, 1]]) {
      sLod.update(camera(S, z, zoom));
      tLod.update(camera(THREE, z, zoom));
      assert.deepEqual(shown(sLevels), shown(tLevels), `at ${z} zoom ${zoom}`);
      assert.equal(sLod.getCurrentLevel(), tLod.getCurrentLevel(), `level at ${z} zoom ${zoom}`);
    }
  });

  it('getObjectForDistance picks the level three.js picks', () => {
    const [, sLod, sLevels] = build(S);
    const [, tLod, tLevels] = build(THREE);
    for (const d of [0, 5, 7.9, 8, 9.99, 10, 49, 50, 1e6]) {
      const s = sLevels.indexOf(sLod.getObjectForDistance(d));
      const t = tLevels.indexOf(tLod.getObjectForDistance(d));
      assert.equal(s, t, `at ${d}`);
    }
    assert.equal(new S.LOD().getObjectForDistance(1), null);
  });

  it('a level added after the LOD has a node is sent too', () => {
    const [, lod, [near]] = build(S);
    lod.update(camera(S, 1));
    const farther = new S.Group();
    lod.addLevel(farther, 100);
    lod.update(camera(S, 200));
    assert.equal(farther.visible, true);
    assert.equal(near.visible, false);
    assert.equal(lod.getCurrentLevel(), 3);
  });

  it('a level whose node is re-created stays a level', () => {
    const [, lod, levels] = build(S);
    lod.update(camera(S, 1));
    const before = levels[2]._m.id;
    // A mesh without geometry is mirrored as a group; with one it needs a
    // mesh node, so its node is replaced.
    const mesh = new S.Mesh();
    lod.remove(levels[2]);
    lod.levels.splice(2, 1);
    lod.addLevel(mesh, 50);
    lod.update(camera(S, 60));
    mesh.geometry = new S.BoxGeometry(1, 1, 1);
    mesh.material = new S.MeshBasicMaterial();
    lod.update(camera(S, 1));
    lod.update(camera(S, 60));
    assert.notEqual(mesh._m.id, before);
    assert.equal(mesh.visible, true, 'the new node is the far level');
    assert.equal(lod.getCurrentLevel(), 2);
  });

  it('clone() copies the levels, as three.js does', () => {
    const [, lod] = build(S);
    const copy = lod.clone();
    assert.equal(copy.isLOD, true);
    assert.deepEqual(copy.levels.map((l) => [l.distance, l.hysteresis]), [[0, 0], [10, 0.2], [50, 0]]);
    assert.ok(copy.levels.every((l, i) => l.object !== lod.levels[i].object && l.object.parent === copy));
  });

  it('raycasts as three.js does: the level for the distance twice, every level once', () => {
    /// Three boxes stacked along the ray as levels, so each hit says which
    /// level it was; the ray runs down -z from `z`.
    const scene = (T) => {
      const s = new T.Scene();
      const lod = new T.LOD();
      s.add(lod);
      const levels = [0, 10, 50].map((d, i) => {
        const m = new T.Mesh(new T.BoxGeometry(1, 1, 1), new T.MeshBasicMaterial());
        m.position.set(0, 0, -2 * i);
        lod.addLevel(m, d);
        return m;
      });
      s.updateMatrixWorld();
      return [s, lod, levels];
    };
    const cast = (T, [s, lod, levels], z, recursive = true, root = s) => {
      const rc = new T.Raycaster(new T.Vector3(0.1, 0.2, z), new T.Vector3(0, 0, -1));
      return rc.intersectObject(root, recursive).map((h) => [levels.indexOf(h.object), +h.distance.toFixed(4)]);
    };
    const sSide = scene(S), tSide = scene(THREE);
    // Levels as built (all visible); then after an update has hidden two —
    // three.js's raycaster hits invisible objects, and so does the shim's.
    for (const updateAt of [null, 1, 30, 80]) {
      if (updateAt !== null) {
        sSide[1].update(camera(S, updateAt + 5));
        tSide[1].update(camera(THREE, updateAt + 5));
      }
      for (const z of [3, 15, 70]) {
        assert.deepEqual(cast(S, sSide, z), cast(THREE, tSide, z), `update ${updateAt}, ray from ${z}`);
        assert.deepEqual(cast(S, sSide, z, false, sSide[1]), cast(THREE, tSide, z, false, tSide[1]),
          `update ${updateAt}, ray from ${z}, the LOD alone`);
      }
    }
    // The case itself, spelled out: from 15 the middle level is chosen.
    assert.deepEqual(cast(S, sSide, 15).map(([i]) => i).sort(), [0, 1, 1, 2]);
  });

  it('a render picks the level in Rust and reads it back', { skip: !S?.SVGRenderer && 'no SVGRenderer in this build' }, () => {
    const [scene, lod, levels] = build(S);
    const renderer = new S.SVGRenderer();
    renderer.renderToString(scene, camera(S, 60));
    assert.deepEqual(shown(levels), [false, false, true]);
    assert.equal(lod.getCurrentLevel(), 2);
    renderer.renderToString(scene, camera(S, 1));
    assert.deepEqual(shown(levels), [true, false, false]);

    lod.autoUpdate = false;
    renderer.renderToString(scene, camera(S, 60));
    assert.deepEqual(shown(levels), [true, false, false], 'autoUpdate off: left alone');
  });

  it('a render divides by camera.zoom, as three.js\'s lod.update does', { skip: !S?.SVGRenderer && 'no SVGRenderer in this build' }, () => {
    const [scene, , levels] = build(S);
    const [, tLod, tLevels] = build(THREE);
    const renderer = new S.SVGRenderer();
    // Zoom read live, with no updateProjectionMatrix — as three.js's LOD reads it.
    for (const [z, zoom] of [[60, 2], [60, 1], [30, 0.5], [9, 1], [18, 2]]) {
      const cam = camera(S, z);
      cam.zoom = zoom;
      renderer.renderToString(scene, cam);
      tLod.update(camera(THREE, z, zoom));
      assert.deepEqual(shown(levels), shown(tLevels), `at ${z} zoom ${zoom}`);
    }
  });
});
