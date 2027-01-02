// Parts made step by step, assemblies, drawings, sheet metal, moulds,
// milling, painting and shared designs through Node.
import { test } from "node:test";
import assert from "node:assert/strict";
import { createRequire } from "node:module";

const require = createRequire(import.meta.url);
const t = require(process.env.THREERS_NODE_INDEX ?? "../index.js");
const skip = !t.Assembly && "built without studio";

const near = (a, b, by) => assert.ok(Math.abs(a - b) < by, `${a} is not ${b}`);
const OVER = [0, 0, 20, 1, 0, 0, 0, 1, 0];
const RECT = [[0, 0], [40, 0], [40, 30], [0, 30]];

function plate() {
  const d = new t.Design(0.001);
  const s = d.sketch("outline", { outlines: [RECT] });
  d.extrude("block", s, "thick");
  const at = d.sketch("places", { points: [[8, 10]], plane: OVER });
  d.hole("hole", at, 4);
  return d;
}

test("a part is made step by step", { skip }, () => {
  const d = plate();
  assert.deepEqual(d.features(), ["outline", "block", "places", "hole"]);
  const hole = Math.PI * 4 * 5;
  near(d.rebuild({ thick: 5 }).volume(), 6000 - hole, 0.5);
  d.pattern("row", [3], [1, 0, 0], 10, 3);
  const ring = d.sketch("ring", { circles: [[30, 22, 3]] });
  d.cut("pocket", ring, 3, "thick");
  const whole = 6000 - 3 * hole - Math.PI * 9 * 2;
  near(d.rebuild({ thick: 5 }).volume(), whole, 1);
  const corner = d.edges().findIndex((e) => e[0] === 0 && e[1] === 0 && e[3] === 0 && e[4] === 0);
  d.fillet("round", [corner], 2);
  near(d.rebuild({ thick: 5 }).volume(), whole - (4 - Math.PI) * 5, 1);
  d.suppress(7);
  near(t.Design.fromJson(d.toJson()).rebuild({ thick: 5 }).volume(), whole, 1);
  assert.throws(() => d.fillet("no", [999], 1), /edge/);
  assert.throws(() => d.extrude("no", 99, 1), /feature/);
  assert.throws(() => d.sketch("no", { plane: [1, 2] }), /9 numbers/);
});

test("parts are mated and drawn", { skip }, () => {
  const base = t.Solid.cuboid([40, 30, 10]);
  const lid = t.Solid.cuboid([20, 20, 4]);
  const a = new t.Assembly();
  const [b, l] = [a.add("base", base), a.add("lid", lid)];
  a.fix(b);
  a.place(l, [100, 0, 0]);
  const top = [0, 0, 5, 1, 0, 0, 0, 1, 0];
  const under = [0, 0, -2, 1, 0, 0, 0, -1, 0];
  const m = a.mate("slides", "slider", b, top, l, under);
  assert.equal(a.solve().freedom, 1);
  a.hold(m, "z", "lift");
  const s = a.solve({ lift: 3 });
  assert.deepEqual([s.freedom, s.redundant], [0, []]);
  near(s.poses[1][0], 0, 1e-6);
  near(s.poses[1][2], 10, 1e-6);
  assert.deepEqual(a.clashes(), []);
  assert.deepEqual(t.Assembly.fromJson(a.toJson()).names(), ["base", "lid"]);
  assert.equal(a.partsList().length, 2);
  assert.throws(() => a.mate("no", "glued", b, top, l, under), /no mate/);
  const sheet = a.drawing();
  assert.ok(sheet.counts()[0] > 20);
  assert.ok(sheet.toSvg().includes("<svg") && sheet.toDxf().includes("ENTITIES"));
  assert.equal(Buffer.from(sheet.toPdf().slice(0, 4)).toString(), "%PDF");
  assert.ok(base.drawing([297, 210], true).counts()[0] >= 12);
});

test("sheet metal is bent and laid flat", { skip }, () => {
  const d = new t.Design();
  const s = d.sketch("outline", { outlines: [RECT] });
  d.extrude("plate", s, 1);
  d.rebuild();
  const edge = d.edges().findIndex((e) => e[1] === 0 && e[4] === 0 && e[2] === 1 && e[5] === 1);
  d.flange("wall", [edge], 10, 1);
  const bent = d.rebuild();
  let laid = null;
  for (let face = 0; face < bent.faceCount && !laid; face++) {
    try {
      laid = bent.unfold(face, 0.4);
    } catch {}
  }
  assert.ok(laid);
  assert.deepEqual([laid.bends.length, laid.thickness], [1, 1]);
  const size = [...laid.size].sort((x, y) => x - y);
  near(size[0], 40, 1e-6);
  assert.ok(size[1] > 41 && size[1] < 43);
  near(Math.abs(laid.bends[0][4]), Math.PI / 2, 1e-6);
  assert.ok(laid.toDxf().includes("ENTITIES") && laid.outlines[0].length >= 4);
});

test("a part gets a mould and paths", { skip }, () => {
  const cup = t.Solid.cuboid([30, 30, 20]).subtract(t.Solid.cuboid([26, 26, 18]).moved([0, 0, -1]));
  const m = cup.mould([0, 0, 1], 5);
  near(m.cavity.volume() + m.core.volume() + cup.volume(), 48000, 1);
  assert.deepEqual([m.slides().length, m.lifters()], [0, []]);
  near(m.height, -10, 1e-6);

  const part = t.Solid.cuboid([30, 30, 20]).subtract(t.Solid.cuboid([20, 20, 10]).moved([0, 0, 5]));
  const mill = new t.Milling(part);
  assert.deepEqual(mill.bounds()[1], [15, 15, 10]);
  const rough = mill.rough(6, 2.5, 3);
  assert.ok(rough.length && mill.adaptive(6, 5, 1.5).length);
  assert.ok(mill.contour(6, 5).length && mill.parallel(6, 2).length);
  const inside = rough.flat().filter((p) => Math.abs(p[0]) < 7 && Math.abs(p[1]) < 7);
  const low = Math.min(...inside.map((p) => p[2]));
  assert.ok(low > -1e-6 && low < 0.5, `${low}`);
  const code = t.gcode(rough, 600, 25);
  assert.ok(code.includes("G1") && code.includes("F600"));
  assert.throws(() => mill.rough(0, 2.5, 3));
});

test("a mesh is painted", { skip }, () => {
  const positions = [];
  const indices = [];
  for (let i = 0; i <= 10; i++) {
    positions.push(i, 0, 0, i, 1, 0);
    if (i < 10) {
      const a = i * 2;
      indices.push(a, a + 2, a + 1, a + 1, a + 2, a + 3);
    }
  }
  const [p, ix] = [new Float32Array(positions), new Uint32Array(indices)];
  const paint = new t.Colors(p, ix);
  paint.paint([0, 0.5, 0], 3, [1, 0, 0], 1);
  const c = paint.colors();
  assert.ok(c[1] < 0.3 && c[0] > 0.99);
  assert.deepEqual([...c.slice(-3)], [1, 1, 1]);
  const n = positions.length / 3;
  const joints = new Uint16Array(n * 4).map((_, i) => (i % 4 === 1 ? 1 : 0));
  const weights = new Float32Array(n * 4).map((_, i) => (i % 4 === 0 ? 1 : 0));
  const w = new t.Weights(p, ix, joints, weights);
  for (let i = 0; i < 8; i++) w.paint([10, 0.5, 0], 3, 1, 1, 1);
  const share = w.shares(1);
  assert.ok(share[n - 1] > 0.9 && share[0] === 0);
  const out = w.weights();
  assert.equal(out.joints.length, n * 4);
  near([...out.weights.slice(-4)].reduce((x, y) => x + y), 1, 1e-5);
});

test("a design is shared", { skip }, () => {
  const host = new t.Host("127.0.0.1:0", "word");
  host.share("plate", plate(), { thick: 5 });
  assert.throws(() => new t.Meeting(host.address, "other", "plate"), /word/);
  const a = new t.Meeting(host.address, "word", "plate");
  const b = new t.Meeting(host.address, "word", "plate");
  assert.notEqual(a.site, b.site);
  assert.equal(host.guests("plate"), 2);
  const before = b.rebuild().volume();
  const d = a.design();
  const ring = d.sketch("ring", { circles: [[30, 22, 3]] });
  d.cut("pocket", ring, 3, "thick");
  a.setDesign(d);
  a.sync();
  assert.ok(b.wait(20) > 0);
  assert.equal(b.design().features().length, 6);
  near(before - b.rebuild().volume(), Math.PI * 9 * 2, 0.5);
  assert.ok(host.save("plate").includes("pocket"));
});

test("a design is shared on an encrypted line", { skip }, () => {
  const hostKey = t.newKey();
  const ann = t.newKey();
  const eve = t.newKey();
  assert.deepEqual(t.publicKey(ann.secret), ann.public);
  const host = new t.Host("127.0.0.1:0", "a long word", { secret: hostKey.secret, only: [ann.public] });
  host.share("plate", plate(), { thick: 5 });
  const at = host.address;
  const a = new t.Meeting(at, "a long word", "plate", { secret: ann.secret, host: hostKey.public });
  const who = host.who("plate");
  assert.equal(who.length, 1);
  assert.equal(who[0].site, a.site);
  assert.deepEqual(who[0].key, ann.public);
  assert.throws(() => new t.Meeting(at, "a long word", "plate", { secret: eve.secret }), /not let in/);
  assert.throws(() => new t.Meeting(at, "another", "plate", { secret: ann.secret }), /word/);
  assert.throws(() => new t.Meeting(at, "a long word", "plate"), /sealed/);
  assert.throws(() => new t.Meeting(at, "a long word", "plate", { secret: new Uint8Array(5) }), /32 bytes/);
});
