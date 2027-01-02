// The studio bindings of the wasm package, run in Node: see
// scripts/wasm-studio-test.sh, which builds it and passes its directory.
const assert = require("node:assert/strict");
const t = require(require("node:path").resolve(process.argv[2], "threers.js"));
function tube(radius, height, around, along) {
  const p = [], ix = [];
  for (let j = 0; j <= along; j++) for (let i = 0; i < around; i++) {
    const a = (2 * Math.PI * i) / around;
    p.push(radius * Math.cos(a), height * (j / along - 0.5), radius * Math.sin(a));
  }
  for (let j = 0; j < along; j++) for (let i = 0; i < around; i++) {
    const a = j * around + i, b = j * around + ((i + 1) % around);
    ix.push(a, a + around, b, b, a + around, b + around);
  }
  return [new Float32Array(p), new Uint32Array(ix)];
}
const plate = t.Solid.cuboid([40, 30, 5]);
const part = plate.subtract(t.Solid.cylinder([0, 0, -5], [0, 0, 1], 6, 10));
const want = 6000 - Math.PI * 36 * 5;
assert.ok(Math.abs(part.volume() - want) < 1);
assert.equal(part.faceCount, 7);
const mesh = part.mesh(0.05);
assert.ok(mesh.positions instanceof Float32Array && mesh.indices.length > 100);
assert.ok(Math.abs(t.Solid.fromStep(part.toStep("plate")).volume() - want) < 1);
const sat = t.Solid.fromSat(new TextEncoder().encode(part.toSat()));
assert.equal(sat.length, 1);
assert.ok(Math.abs(sat.get(0).volume() - want) < 1);
assert.throws(() => t.Solid.fromStep("no file"));
assert.throws(() => t.Solid.cuboid([1, 2]));
assert.throws(() => t.Design.fromJson("{"));
assert.throws(() => t.Dwg.read(new Uint8Array(8)));

const [positions, indices] = tube(0.2, 4, 12, 16);
const s = new t.Skeleton(["lower", "upper"], new Int32Array([-1, 0]), new Float64Array([0, -1.9, 0, 0, 0, 0]));
const w = s.weigh(positions, indices);
assert.equal(w.joints.length, (positions.length / 3) * 4);
assert.throws(() => t.rigFit(positions, indices, undefined, undefined, undefined, true), /stand|arm|leg/);

const [W, H] = [40, 24];
const image = new Uint8Array(W * H * 4);
for (let y = 8; y < 16; y++) for (let x = 4; x < 36; x++) image.set([255, 0, 0, 255], (y * W + x) * 4);
const p = new t.Puppet(W, H, image, 4);
p.pin(6, 12);
p.movePin(p.pin(34, 12), 34, 18);
const out = p.draw();
assert.ok(out[(19 * W + 33) * 4 + 3] > 128);

const [tp, ti] = tube(1, 2, 24, 8);
const sc = new t.Sculpt(tp, ti);
sc.stroke("inflate", 0.5, 1, new Float32Array([1, 0, 0, 1, 0.1, 0]));
assert.ok(Math.max(...sc.mesh().positions.filter((_, i) => i % 3 === 0)) > 1.005);
assert.ok(sc.undo());
const flat = t.flattenMesh(tp, ti.filter((_, i) => Math.floor(i / 6) % 24 < 12));
assert.ok(Math.abs(flat.stretch[0] - 1) < 1e-6 && flat.svg.includes("<svg"));
const f = new t.Fire([-1, 0, -1], [1, 3, 1], 0.125);
for (let i = 0; i < 12; i++) { f.feedFuel([0, 0.3, 0], 0.3, 1, 1 / 30); f.step(1 / 30); }
assert.ok(f.hottest > 400);
assert.deepEqual([...f.cells], [16, 24, 16]);
const checks = require("./cad.cjs").run(t);
assert.ok(checks >= 38);
console.log(`wasm studio ok, with ${checks} checks of CAD`);
