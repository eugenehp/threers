// The CAD bindings of the wasm package, run in Node and in a page: parts
// made step by step, assemblies, drawings, sheet metal, moulds, milling and
// painting. `run(t)` takes the package and gives how many checks passed.
function run(t) {
  let checks = 0;
  const ok = (yes, what) => {
    if (!yes) throw new Error(`failed: ${what}`);
    checks++;
  };
  const near = (a, b, by) => ok(Math.abs(a - b) < by, `${a} is not ${b}`);
  const throws = (f, like) => {
    try {
      f();
    } catch (e) {
      return ok(!like || like.test(String(e.message)), `${e.message} is not like ${like}`);
    }
    ok(false, "nothing was refused");
  };
  const OVER = [0, 0, 20, 1, 0, 0, 0, 1, 0];
  const RECT = [[0, 0], [40, 0], [40, 30], [0, 30]];
  const thick = [["thick"], new Float64Array([5])];

  // A part, step by step.
  const d = new t.Design(0.001);
  const s = d.sketch("outline", { outlines: [RECT] });
  d.extrude("block", s, "thick");
  const at = d.sketch("places", { points: [[8, 10]], plane: OVER });
  d.hole("hole", at, 4);
  ok(d.features().join() === "outline,block,places,hole", "features");
  const hole = Math.PI * 4 * 5;
  near(d.rebuild(...thick).volume(), 6000 - hole, 0.5);
  d.pattern("row", new Uint32Array([3]), [1, 0, 0], 10, 3);
  const ring = d.sketch("ring", { circles: [[30, 22, 3]] });
  d.cut("pocket", ring, 3, "thick");
  const whole = 6000 - 3 * hole - Math.PI * 9 * 2;
  near(d.rebuild(...thick).volume(), whole, 1);
  const corner = d.edges().findIndex((e) => e[0] === 0 && e[1] === 0 && e[3] === 0 && e[4] === 0);
  d.fillet("round", new Uint32Array([corner]), 2);
  near(d.rebuild(...thick).volume(), whole - (4 - Math.PI) * 5, 1);
  d.suppress(7);
  near(t.Design.fromJson(d.toJson()).rebuild(...thick).volume(), whole, 1);
  throws(() => d.fillet("no", new Uint32Array([999]), 1), /edge/);
  throws(() => d.extrude("no", 99, 1), /feature/);
  throws(() => d.extrude("no", s, {}), /number or a formula/);
  throws(() => d.sketch("no", { plane: [1, 2] }), /9 numbers/);

  // Parts mated, and drawn.
  const base = t.Solid.cuboid([40, 30, 10]);
  const lid = t.Solid.cuboid([20, 20, 4]);
  const a = new t.Assembly();
  const [b, l] = [a.add("base", base), a.add("lid", lid)];
  a.fix(b);
  a.place(l, [100, 0, 0]);
  const top = [0, 0, 5, 1, 0, 0, 0, 1, 0];
  const under = [0, 0, -2, 1, 0, 0, 0, -1, 0];
  const m = a.mate("slides", "slider", b, top, l, under);
  ok(a.solve().freedom === 1, "a slider moves one way");
  a.hold(m, "z", "lift");
  const solved = a.solve(["lift"], [3]);
  ok(solved.freedom === 0 && solved.redundant.length === 0, "held");
  near(solved.poses[1][0], 0, 1e-6);
  near(solved.poses[1][2], 10, 1e-6);
  ok(a.clashes().length === 0, "no clash");
  ok(t.Assembly.fromJson(a.toJson()).names().join() === "base,lid", "names");
  ok(a.partsList().length === 2 && a.partsList()[0].count === 1, "parts list");
  throws(() => a.mate("no", "glued", b, top, l, under), /no mate/);
  const sheet = a.drawing();
  ok(sheet.counts()[0] > 20, "lines on the sheet");
  ok(sheet.toSvg().includes("<svg") && sheet.toDxf().includes("ENTITIES"), "svg and dxf");
  ok(String.fromCharCode(...sheet.toPdf().slice(0, 4)) === "%PDF", "pdf");
  ok(base.drawing([297, 210], true).counts()[0] >= 12, "a part's sheet");

  // Sheet metal.
  const p = new t.Design();
  p.extrude("plate", p.sketch("outline", { outlines: [RECT] }), 1);
  p.rebuild([], new Float64Array());
  const edge = p.edges().findIndex((e) => e[1] === 0 && e[4] === 0 && e[2] === 1 && e[5] === 1);
  p.flange("wall", new Uint32Array([edge]), 10, 1);
  const bent = p.rebuild([], new Float64Array());
  let laid = null;
  for (let face = 0; face < bent.faceCount && !laid; face++) {
    try {
      laid = bent.unfold(face, 0.4);
    } catch {}
  }
  ok(laid && laid.bends.length === 1 && laid.thickness === 1, "one bend");
  const size = [...laid.size].sort((x, y) => x - y);
  near(size[0], 40, 1e-6);
  ok(size[1] > 41 && size[1] < 43, "the flat length");
  ok(laid.toDxf().includes("ENTITIES") && laid.outlines[0].length >= 4, "the flat outline");

  // A mould, and paths.
  const cup = t.Solid.cuboid([30, 30, 20]).subtract(t.Solid.cuboid([26, 26, 18]).moved([0, 0, -1]));
  const mould = cup.mould([0, 0, 1], 5);
  near(mould.cavity.volume() + mould.core.volume() + cup.volume(), 48000, 1);
  ok(mould.slides().length === 0 && mould.lifters().length === 0, "no slides");
  near(mould.height, -10, 1e-6);
  const part = t.Solid.cuboid([30, 30, 20]).subtract(t.Solid.cuboid([20, 20, 10]).moved([0, 0, 5]));
  const mill = new t.Milling(part);
  ok(mill.bounds()[1].join() === "15,15,10", "bounds");
  const rough = mill.rough(6, 2.5, 3);
  ok(rough.length && mill.adaptive(6, 5, 1.5).length, "clearing");
  ok(mill.contour(6, 5).length && mill.parallel(6, 2).length, "finishing");
  const inside = rough.flat().filter((q) => Math.abs(q[0]) < 7 && Math.abs(q[1]) < 7);
  const low = Math.min(...inside.map((q) => q[2]));
  ok(low > -1e-6 && low < 0.5, `the pocket's floor, ${low}`);
  const code = t.gcode(rough, 600, 25);
  ok(code.includes("G1") && code.includes("F600"), "gcode");
  throws(() => mill.rough(0, 2.5, 3));

  // Painting.
  const positions = [];
  const indices = [];
  for (let i = 0; i <= 10; i++) {
    positions.push(i, 0, 0, i, 1, 0);
    if (i < 10) indices.push(i * 2, i * 2 + 2, i * 2 + 1, i * 2 + 1, i * 2 + 2, i * 2 + 3);
  }
  const [pos, ix] = [new Float32Array(positions), new Uint32Array(indices)];
  const paint = new t.Colors(pos, ix);
  paint.paint([0, 0.5, 0], 3, [1, 0, 0], 1);
  const c = paint.colors();
  ok(c[1] < 0.3 && c[0] > 0.99 && c[c.length - 1] === 1, "red where the brush was");
  const n = positions.length / 3;
  const joints = new Uint16Array(n * 4).map((_, i) => (i % 4 === 1 ? 1 : 0));
  const weights = new Float32Array(n * 4).map((_, i) => (i % 4 === 0 ? 1 : 0));
  const w = new t.Weights(pos, ix, joints, weights);
  for (let i = 0; i < 8; i++) w.paint([10, 0.5, 0], 3, 1, 1, 1);
  ok(w.shares(1)[n - 1] > 0.9 && w.shares(1)[0] === 0, "the far end follows the other joint");
  const out = w.weights();
  ok(out.joints instanceof Uint16Array && out.joints.length === n * 4, "joints");
  near([...out.weights.slice(-4)].reduce((x, y) => x + y), 1, 1e-5);
  return checks;
}
if (typeof module !== "undefined") module.exports = { run };
