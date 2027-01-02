// Solids, files, skeletons, bent pictures, sculpting and fire through Node.
import { test } from "node:test";
import assert from "node:assert/strict";
import { createRequire } from "node:module";

const require = createRequire(import.meta.url);
const t = require(process.env.THREERS_NODE_INDEX ?? "../index.js");
const skip = !t.Solid && "built without studio";

// A tube along y, as arrays.
function tube(radius, height, around, along) {
  const positions = [];
  const indices = [];
  for (let j = 0; j <= along; j++) {
    for (let i = 0; i < around; i++) {
      const a = (2 * Math.PI * i) / around;
      positions.push(radius * Math.cos(a), height * (j / along - 0.5), radius * Math.sin(a));
    }
  }
  for (let j = 0; j < along; j++) {
    for (let i = 0; i < around; i++) {
      const a = j * around + i;
      const b = j * around + ((i + 1) % around);
      indices.push(a, a + around, b, b, a + around, b + around);
    }
  }
  return [new Float32Array(positions), new Uint32Array(indices)];
}

test("a plate with a hole is measured and written", { skip }, () => {
  const plate = t.Solid.cuboid([40, 30, 5]);
  const hole = t.Solid.cylinder([0, 0, -5], [0, 0, 1], 6, 10);
  const part = plate.subtract(hole);
  const want = 6000 - Math.PI * 36 * 5;
  assert.ok(Math.abs(part.volume() - want) < 1, String(part.volume()));
  assert.equal(part.faceCount, 7);
  assert.deepEqual(part.bounds(), [-20, -15, -2.5, 20, 15, 2.5]);
  const mesh = part.mesh(0.05);
  assert.ok(mesh.positions instanceof Float32Array && mesh.indices.length > 100);
  const step = part.toStep("plate");
  assert.ok(Math.abs(t.Solid.fromStep(step).volume() - want) < 1);
  const sat = t.Solid.fromSat(new TextEncoder().encode(part.toSat()));
  assert.equal(sat.length, 1);
  assert.ok(Math.abs(sat[0].volume() - want) < 1);
  assert.ok(Math.abs(plate.union(plate.moved([20, 0, 0])).volume() - 9000) < 1e-3);
  assert.throws(() => t.Solid.fromStep("no file"));
  assert.throws(() => t.Solid.cuboid([1, 2]));
  assert.throws(() => t.Design.fromJson("{"));
  assert.throws(() => t.Dwg.read(new Uint8Array(8)));
});

test("a skeleton weighs a mesh", { skip }, () => {
  const [positions, indices] = tube(0.2, 4, 12, 16);
  const skeleton = {
    names: ["lower", "upper"],
    parents: [-1, 0],
    positions: new Float64Array([0, -1.9, 0, 0, 0, 0]),
    ends: new Float64Array([NaN, NaN, NaN, 0, 1.9, 0]),
  };
  const { joints, weights } = t.rigWeigh(skeleton, positions, indices);
  assert.equal(joints.length, (positions.length / 3) * 4);
  const top = positions.length / 3 - 1;
  assert.equal(joints[top * 4], 1);
  assert.ok(weights[top * 4] > 0.8);
  // A tube is no figure.
  assert.throws(() => t.rigFit(positions, indices, { fingers: true }), /stand|arm|leg/);
});

test("a picture follows its pins", { skip }, () => {
  const [w, h] = [40, 24];
  const image = new Uint8Array(w * h * 4);
  for (let y = 8; y < 16; y++) {
    for (let x = 4; x < 36; x++) image.set([255, 0, 0, 255], (y * w + x) * 4);
  }
  const p = new t.Puppet(w, h, image, 4);
  p.pin(6, 12);
  const right = p.pin(34, 12);
  p.movePin(right, 34, 18);
  const out = p.draw();
  assert.ok(out instanceof Uint8Array && out.length === image.length);
  assert.ok(out[(19 * w + 33) * 4 + 3] > 128 && image[(19 * w + 33) * 4 + 3] === 0);
  assert.throws(() => p.movePin(9, 0, 0));
});

test("a mesh is sculpted, laid flat and remeshed; a fire burns", { skip }, () => {
  const [positions, indices] = tube(1, 2, 24, 8);
  const s = new t.Sculpt(positions, indices);
  assert.ok(t.Sculpt.tools().includes("inflate"));
  s.stroke("inflate", 0.5, 1, new Float32Array([1, 0, 0, 1, 0.1, 0]));
  const far = Math.max(...s.mesh().positions.filter((_, i) => i % 3 === 0));
  assert.ok(far > 1.005, String(far));
  assert.ok(s.undo());
  assert.throws(() => s.stroke("dig", 0.5, 1, new Float32Array([1, 0, 0])));

  // Half the tube unrolls without stretching.
  const half = indices.filter((_, i) => Math.floor(i / 6) % 24 < 12);
  const flat = t.flattenMesh(positions, half);
  assert.ok(Math.abs(flat.stretch[0] - 1) < 1e-6 && flat.svg.includes("<svg"));

  const f = new t.Fire([-1, 0, -1], [1, 3, 1], 0.125);
  assert.deepEqual(f.cells, [16, 24, 16]);
  for (let i = 0; i < 12; i++) {
    f.feedFuel([0, 0.3, 0], 0.3, 1, 1 / 30);
    f.step(1 / 30);
  }
  assert.ok(f.hottest > 400, String(f.hottest));
  assert.equal(f.temperature().length, 16 * 24 * 16);
});
