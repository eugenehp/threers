// The shim's `EXRExporter` (three.js's API; the file written in Rust), HDR
// `DataTexture`s (three.js's `HalfFloatType` / `FloatType` arguments), the
// physical camera's exposure on `PerspectiveCamera`, and the passes
// `GlarePass` and `AccumulatePass` as JavaScript sees them.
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
  if (!m.encodeExr || !m.WebDataTexture?.newHalfFloat) return null;
  const web = join(repo, 'web');
  const src = readFileSync(join(web, 'threejs-shim.js'), 'utf8')
    .replaceAll("'./pkg/threers.js'", JSON.stringify(pkgUrl))
    .replace(/from '\.\/([^']+)'/g, (_, p) => `from ${JSON.stringify(pathToFileURL(join(web, p)).href)}`);
  const file = join(mkdtempSync(join(tmpdir(), 'threers-exr-')), 'shim.mjs');
  writeFileSync(file, src);
  return import(pathToFileURL(file).href);
}

const S = existsSync(join(pkgDir, 'threers_bg.wasm')) ? await loadShimOver(pkgDir) : null;
const skip = !S && 'wasm build missing or older than EXRExporter';
// three.js's constants live on the default export.
const T = S?.default;
if (skip && process.env.THREERS_REQUIRE_PKG) throw new Error(`THREERS_REQUIRE_PKG is set, but: ${skip}`);

// The EXR header's attributes, by name: { type, bytes }.
function exrAttributes(bytes) {
  assert.ok(bytes instanceof Uint8Array, 'bytes');
  const out = {};
  let p = 8;
  const str = () => {
    let s = '';
    while (p < bytes.length && bytes[p] !== 0) s += String.fromCharCode(bytes[p++]);
    p++;
    return s;
  };
  while (p < bytes.length && bytes[p] !== 0) {
    const name = str();
    const type = str();
    const size = new DataView(bytes.buffer, bytes.byteOffset + p, 4).getUint32(0, true);
    p += 4;
    out[name] = { type, bytes: bytes.slice(p, p + size) };
    p += size;
  }
  return out;
}

describe('EXRExporter', { skip }, () => {
  it('writes a float DataTexture as an OpenEXR file with its channels and compression', () => {
    const data = new Float32Array(4 * 3 * 4).map((_, i) => i * 0.5);
    const tex = new S.DataTexture(data, 4, 3, T.RGBAFormat, T.FloatType);
    const bytes = new S.EXRExporter().parse(tex, { type: T.FloatType, compression: T.NO_COMPRESSION });
    assert.deepEqual([...bytes.slice(0, 4)], [0x76, 0x2f, 0x31, 0x01], 'EXR magic');
    const attrs = exrAttributes(bytes);
    assert.equal(attrs.compression.bytes[0], 0, 'NO_COMPRESSION');
    const names = new TextDecoder().decode(attrs.channels.bytes).split('\0').filter((n) => /^[A-Z]$/.test(n));
    assert.deepEqual(names, ['A', 'B', 'G', 'R']);
    assert.equal(attrs.chromaticities, undefined, 'no primaries unless asked');
  });

  it("records ACEScg's primaries when asked, and compresses by default", () => {
    const data = new Float32Array(8 * 8 * 4).fill(0.5);
    const tex = new S.DataTexture(data, 8, 8, T.RGBAFormat, T.FloatType);
    const bytes = new S.EXRExporter().parse(tex, { colorSpace: 'acescg' });
    const attrs = exrAttributes(bytes);
    assert.equal(attrs.compression.bytes[0], T.ZIP_COMPRESSION);
    const c = new Float32Array(attrs.chromaticities.bytes.buffer.slice(attrs.chromaticities.bytes.byteOffset, attrs.chromaticities.bytes.byteOffset + 32));
    assert.ok(Math.abs(c[0] - 0.713) < 1e-6 && Math.abs(c[6] - 0.32168) < 1e-6, `${[...c]}`);
  });
});

describe('HDR DataTexture', { skip }, () => {
  it("keeps three.js's HalfFloatType and FloatType rather than treating the data as bytes", () => {
    const half = new S.DataTexture(new Uint16Array(2 * 2 * 4), 2, 2, T.RGBAFormat, T.HalfFloatType);
    assert.equal(half.type, T.HalfFloatType);
    assert.ok(half.image.data instanceof Uint16Array);
    const full = new S.DataTexture(new Float32Array(2 * 2 * 4), 2, 2, T.RGBAFormat, T.FloatType);
    assert.equal(full.type, T.FloatType);
    const bytes = new S.DataTexture(new Uint8Array(2 * 2 * 4), 2, 2);
    assert.equal(bytes.type, T.UnsignedByteType);
  });
});

describe('PerspectiveCamera exposure', { skip }, () => {
  it('follows the f-number, shutter and ISO by stops', () => {
    const cam = new S.PerspectiveCamera(50, 1.5, 0.1, 100);
    cam.fStop = 16;
    cam.shutterSpeed = 1 / 100;
    cam.iso = 100;
    assert.ok(Math.abs(cam.getEv100() - Math.log2((16 * 16 * 100) * 1)) < 1e-4, 'sunny 16');
    const base = cam.getExposure();
    cam.iso = 200;
    assert.ok(Math.abs(cam.getExposure() / base - 2) < 1e-4, 'twice the ISO, twice the exposure');
    cam.setFocalLength(50);
    cam.fStop = 2;
    assert.ok(Math.abs(cam.getApertureRadius() - 12.5) < 1e-3, '50 mm at f/2');
    const copy = new S.PerspectiveCamera().copy(cam);
    assert.equal(copy.fStop, 2);
  });
});

describe('GlarePass and AccumulatePass', { skip }, () => {
  it('expose their properties as three.js passes do', () => {
    const glare = new S.GlarePass({ blades: 8, intensity: 2 });
    assert.equal(glare.blades, 8);
    assert.equal(glare.intensity, 2);
    assert.equal(glare.spectral, true);
    const acc = new S.AccumulatePass(null, null, { maxSamples: 64 });
    assert.equal(acc.maxSamples, 64);
    assert.equal(acc.samples, 0);
    assert.equal(acc.renderTarget, null, 'no mean before the first frame');
    acc.reset();
  });
});
