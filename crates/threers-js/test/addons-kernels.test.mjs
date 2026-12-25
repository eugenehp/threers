// The three.js add-ons and loaders whose arithmetic moved from the shim's JS
// into Rust (`three_shim::misc`, `::loaders`, `::geometry::utils`, the
// interpolants): ImprovedNoise, ParametricGeometries, LoaderUtils.resolveURL,
// MTLLoader, BufferGeometryUtils, LineGeometry, ConvexHull's half-edges and
// GLTFLoader's cubic spline. The expected values are what the JS they
// replace computed.
//
// Runs over a real wasm build (`THREERS_PKG_DIR`, else web/pkg); skips when
// that build predates them.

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
  if (!m.shimImprovedNoise || !m.shimGeomHalfEdges) return null;
  const web = join(repo, 'web');
  const src = readFileSync(join(web, 'threejs-shim.js'), 'utf8')
    .replaceAll("'./pkg/threers.js'", JSON.stringify(pkgUrl))
    .replace(/from '\.\/([^']+)'/g, (_, p) => `from ${JSON.stringify(pathToFileURL(join(web, p)).href)}`);
  const file = join(mkdtempSync(join(tmpdir(), 'threers-addons-')), 'shim.mjs');
  writeFileSync(file, src);
  return import(pathToFileURL(file).href);
}

const S = existsSync(join(pkgDir, 'threers_bg.wasm')) ? await loadShimOver(pkgDir) : null;
const skip = !S && 'wasm build missing or older than the add-on kernels';
if (skip && process.env.THREERS_REQUIRE_PKG) throw new Error(`THREERS_REQUIRE_PKG is set, but: ${skip}`);

const close = (a, b, eps = 1e-12) => assert.ok(Math.abs(a - b) <= eps, `${a} vs ${b}`);

describe('noise and surfaces', { skip }, () => {
  it('ImprovedNoise is three.js r165 Perlin noise', () => {
    const n = new S.ImprovedNoise();
    close(n.noise(0.5, 0.5, 0.5), -0.25);
    close(n.noise(1.3, 2.7, -0.4), -0.11022378246927372);
    close(n.noise(-7.1, 300.6, 0.01), -0.3073763901146193);
  });

  it('ParametricGeometries evaluates klein, mobius and plane', () => {
    const v = new S.Vector3();
    S.ParametricGeometries.klein(0.75, 0.25, v);
    close(v.x, -3.6739403974420594e-16); close(v.y, -2); close(v.z, 8);
    S.ParametricGeometries.mobius(0.25, 0.5, v);
    close(v.x, -2); close(v.z, -0.25);
    S.ParametricGeometries.plane(2, 3)(0.5, 0.5, v);
    assert.deepEqual([v.x, v.y, v.z], [1, 0, 1.5]);
    const g = new S.ParametricGeometries.KleinGeometry(4, 4);
    assert.equal(g.attributes.position.count, 25);
  });

  it('SimplexNoise draws its permutation from the generator it is given', () => {
    let s = 1;
    const r = { random: () => (s = (s * 16807) % 2147483647) / 2147483647 };
    const a = new S.SimplexNoise(r).noise(0.3, 0.7);
    s = 1;
    assert.equal(new S.SimplexNoise(r).noise(0.3, 0.7), a);
  });
});

describe('loaders', { skip }, () => {
  it('LoaderUtils.resolveURL resolves as three.js does', () => {
    const cases = [
      ['tex.png', 'models/', 'models/tex.png'],
      ['/tex.png', 'https://cdn.example/a/b/', 'https://cdn.example/tex.png'],
      ['data:image/png;base64,AA', 'm/', 'data:image/png;base64,AA'],
      ['blob:x', 'm/', 'blob:x'],
      ['//h/x.png', 'm/', '//h/x.png'],
      [5, 'm/', ''],
    ];
    for (const [url, path, want] of cases) assert.equal(S.LoaderUtils.resolveURL(url, path), want);
  });

  it('MTLLoader reads each newmtl block', () => {
    const lib = new S.MTLLoader().parse('newmtl red\nKd 1 0 0\nKs 0.5 0.5 0.5\nNs 20\nd 0.75\nmap_Kd tex/red map.png\n'
      + 'newmtl two\nKd 0.2 0.4 0.6\n');
    assert.deepEqual(JSON.parse(JSON.stringify(lib.materials)), {
      red: { name: 'red', color: 16711680, specular: { r: 0.5, g: 0.5, b: 0.5 }, shininess: 20, opacity: 0.75, mapKd: 'tex/red map.png' },
      two: { name: 'two', color: 3368601 },
    });
    assert.deepEqual(lib.getAsArray().map((m) => m.name), ['red', 'two']);
  });

  it("GLTFLoader's cubic spline interpolates with the keys' tangents", async () => {
    // One node, a CUBICSPLINE translation over two keys: [in, value, out] each.
    const times = new Float32Array([0, 1]);
    const values = new Float32Array([0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 1, 0, 2, 4, 6, 0, 0, 0]);
    const bytes = new Uint8Array(times.byteLength + values.byteLength);
    bytes.set(new Uint8Array(times.buffer), 0);
    bytes.set(new Uint8Array(values.buffer), times.byteLength);
    const gltf = {
      asset: { version: '2.0' },
      scene: 0, scenes: [{ nodes: [0] }], nodes: [{ name: 'n' }],
      buffers: [{ byteLength: bytes.length, uri: `data:application/octet-stream;base64,${Buffer.from(bytes).toString('base64')}` }],
      bufferViews: [{ buffer: 0, byteOffset: 0, byteLength: 8 }, { buffer: 0, byteOffset: 8, byteLength: 72 }],
      accessors: [
        { bufferView: 0, componentType: 5126, count: 2, type: 'SCALAR', min: [0], max: [1] },
        { bufferView: 1, componentType: 5126, count: 6, type: 'VEC3' },
      ],
      animations: [{ samplers: [{ input: 0, output: 1, interpolation: 'CUBICSPLINE' }],
        channels: [{ sampler: 0, target: { node: 0, path: 'translation' } }] }],
    };
    const result = await new S.GLTFLoader().parseAsync(JSON.stringify(gltf), '');
    const track = result.animations[0].tracks[0];
    const v = track.createInterpolant(new Float32Array(3)).evaluate(0.5);
    // Hermite at t = 0.5: the values' midpoint, plus 1/8 of key 0's out
    // tangent, less 1/8 of key 1's in tangent.
    for (const [got, want] of [[v[0], 1.125], [v[1], 1.875], [v[2], 3]]) close(got, want, 1e-6);
  });
});

describe('geometry utilities', { skip }, () => {
  const tri = () => {
    const g = new S.BufferGeometry();
    g.setAttribute('position', new S.BufferAttribute(new Float32Array([0, 0, 0, 1, 0, 0, 0, 1, 0]), 3));
    g.setAttribute('uv', new S.BufferAttribute(new Float32Array([0, 0, 1, 0, 0, 1]), 2));
    return g;
  };
  const quad = () => {
    const g = new S.BufferGeometry();
    g.setAttribute('position', new S.BufferAttribute(new Float32Array([0, 0, 1, 1, 0, 1, 1, 1, 1, 0, 1, 1]), 3));
    g.setAttribute('normal', new S.BufferAttribute(new Float32Array(12).fill(1), 3));
    g.setIndex([0, 1, 2, 0, 2, 3]);
    return g;
  };

  it('mergeGeometries offsets each index and fills missing attributes with zeros', () => {
    const m = S.BufferGeometryUtils.mergeGeometries([tri(), quad()]);
    assert.equal(m.attributes.position.count, 7);
    assert.deepEqual(Array.from(m.index.array), [0, 1, 2, 3, 4, 5, 3, 5, 6]);
    assert.deepEqual(Array.from(m.attributes.normal.array.slice(0, 9)), new Array(9).fill(0));
    assert.deepEqual(Array.from(m.attributes.normal.array.slice(9)), new Array(12).fill(1));
    assert.deepEqual(Array.from(m.attributes.uv.array.slice(0, 6)), [0, 0, 1, 0, 0, 1]);
  });

  it('mergeAttributes and interleaveAttributes keep the array type and the values', () => {
    const a = new S.BufferAttribute(new Uint16Array([1, 2, 3, 4]), 2);
    const b = new S.BufferAttribute(new Uint16Array([5, 6]), 2);
    const merged = S.BufferGeometryUtils.mergeAttributes([a, b]);
    assert.ok(merged.array instanceof Uint16Array);
    assert.deepEqual(Array.from(merged.array), [1, 2, 3, 4, 5, 6]);

    const p = new S.BufferAttribute(new Float32Array([1, 2, 3, 4, 5, 6]), 3);
    const c = new S.BufferAttribute(new Float32Array([7, 8]), 1);
    const [ip, ic] = S.BufferGeometryUtils.interleaveAttributes([p, c]);
    assert.equal(ip.data.stride, 4);
    assert.deepEqual([ip.getX(1), ip.getY(1), ip.getZ(1), ic.getX(1)], [4, 5, 6, 8]);
    assert.equal(S.BufferGeometryUtils.interleaveAttributes([p, a]), null, 'mixed types');
  });

  it('estimateBytesUsed counts an interleaved attribute by its share', () => {
    const g = quad();
    assert.equal(S.BufferGeometryUtils.estimateBytesUsed(g), 48 + 48 + g.index.array.byteLength);
    // Two attributes sharing one 32-byte buffer: 24 bytes and 8.
    const [ip, ic] = S.BufferGeometryUtils.interleaveAttributes([
      new S.BufferAttribute(new Float32Array([1, 2, 3, 4, 5, 6]), 3), new S.BufferAttribute(new Float32Array([7, 8]), 1)]);
    const shared = new S.BufferGeometry();
    shared.setAttribute('position', ip);
    shared.setAttribute('c', ic);
    assert.equal(S.BufferGeometryUtils.estimateBytesUsed(shared), 24 + 8);
  });

  it('LineGeometry turns its strip into segment pairs', () => {
    const g = new S.LineGeometry().setPositions([0, 0, 0, 1, 2, 3, 4, 5, 6]);
    assert.deepEqual(Array.from(g.attributes.position.array), [0, 0, 0, 1, 2, 3, 1, 2, 3, 4, 5, 6]);
  });

  it("ConvexHull links its faces' half-edges and works in world space", () => {
    const mesh = new S.Mesh(new S.BoxGeometry(2, 2, 2), new S.MeshBasicMaterial());
    mesh.position.set(10, 0, 0);
    const hull = new S.ConvexHull().setFromObject(mesh);
    assert.ok(hull.faces.length >= 6);
    for (const face of hull.faces) {
      const e = face.edge;
      assert.equal(e.face, face);
      assert.equal(e.next.prev, e);
      assert.equal(e.twin.twin, e);
      assert.equal(e.twin.head(), e.tail());
      assert.equal(face.getEdge(-1), e.prev);
      assert.equal(face.getEdge(1), e.next);
      close(face.distanceToPoint(face.midpoint), 0, 1e-9);
    }
    assert.ok(hull.containsPoint(new S.Vector3(10, 0, 0)));
    assert.ok(!hull.containsPoint(new S.Vector3(0, 0, 0)));
  });
});

describe('imageVisibility', { skip: skip || (S && !S.imageVisibility && 'build predates imageVisibility') }, () => {
  it("puts a thin ring's first null where J0 does, and is 1 at zero frequency", () => {
    const w = 128;
    const d = 40;
    const img = new Float32Array(w * w);
    for (let y = 0; y < w; y++)
      for (let x = 0; x < w; x++) {
        const r = Math.hypot(x - 63.5, y - 63.5);
        img[y * w + x] = Math.exp(-0.5 * ((r - d / 2) / 0.7) ** 2);
      }
    const { size, amplitude } = S.imageVisibility(img, w, w);
    assert.equal(size, 256);
    assert.equal(amplitude.length, size * size);
    const c = size / 2;
    close(amplitude[c * size + c], 1, 1e-6);
    let k = 1;
    while (!(amplitude[c * size + c + k] < amplitude[c * size + c + k - 1] && amplitude[c * size + c + k] <= amplitude[c * size + c + k + 1])) k++;
    assert.ok(Math.abs(k - (2.405 / (Math.PI * d)) * size) <= 1, `first null at ${k}`);
    // It is also on THREE, as three.js-style code reaches it.
    assert.equal(S.default.imageVisibility, S.imageVisibility);
  });
});
