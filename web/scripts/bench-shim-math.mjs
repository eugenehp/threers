#!/usr/bin/env node
// Time the shim's math in Node, the way crates/threers-js/test/math-parity.test.mjs
// loads it: web/threejs-shim.js over the wasm in `THREERS_PKG_DIR` (else
// web/pkg — build one with web/scripts/build-test-pkg.sh).
//
// Each case runs at least `--iters` iterations (default 1e6) per run, doubled
// until a run takes at least `--min-ms` (default 50) ms of CPU time, so cheap
// cases aren't timer and tier-up noise; the calibration doubles as warm-up.
// Nine runs, timed with process.cpuUsage (user + system: this machine is
// shared, and wall-clock time reads other sessions' load). Prints the median
// ns per iteration and the spread (min–max) over the runs. Every result goes
// into a sink that is printed, so the JIT can't drop the work. Inputs cycle
// through 64 seeded values so nothing is constant.
//
//   node web/scripts/bench-shim-math.mjs            print, and compare with the baseline if there is one
//   node web/scripts/bench-shim-math.mjs --save     also write bench-shim-math.baseline.json
//   node web/scripts/bench-shim-math.mjs --filter Matrix4 --iters 100000

import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const repo = join(here, '../..');
const web = join(repo, 'web');
const pkgDir = process.env.THREERS_PKG_DIR || join(web, 'pkg');
const baselinePath = join(here, 'bench-shim-math.baseline.json');

const args = process.argv.slice(2);
const opt = (name) => {
  const i = args.indexOf(name);
  return i >= 0 ? args[i + 1] : undefined;
};
const save = args.includes('--save');
const filter = opt('--filter');
const ITERS = Number(opt('--iters') ?? 1e6);
const MIN_MS = Number(opt('--min-ms') ?? 50);
const RUNS = 9;

/// The shim as a module whose relative imports point at `pkgDir` and web/
/// (the rewritten copy goes to .scratch/, inside the repo).
async function loadShimOver(pkgDir) {
  const pkgUrl = pathToFileURL(join(pkgDir, 'threers.js')).href;
  const pkg = await import(pkgUrl);
  pkg.initSync({ module: readFileSync(join(pkgDir, 'threers_bg.wasm')) });
  const src = readFileSync(join(web, 'threejs-shim.js'), 'utf8')
    .replaceAll("'./pkg/threers.js'", JSON.stringify(pkgUrl))
    .replace(/from '\.\/([^']+)'/g, (_, p) => `from ${JSON.stringify(pathToFileURL(join(web, p)).href)}`);
  const dir = join(repo, '.scratch/bench-shim-math');
  mkdirSync(dir, { recursive: true });
  const file = join(dir, `shim-${process.pid}.mjs`);
  writeFileSync(file, src);
  return import(pathToFileURL(file).href);
}

if (!existsSync(join(pkgDir, 'threers_bg.wasm'))) {
  console.error(`bench-shim-math: no wasm in ${pkgDir}; run web/scripts/build-test-pkg.sh first`);
  process.exit(2);
}
const S = await loadShimOver(pkgDir);

// ---- seeded inputs ----
let seed = 0x9e3779b9;
const rand = () => {
  seed ^= seed << 13; seed >>>= 0;
  seed ^= seed >>> 17;
  seed ^= seed << 5; seed >>>= 0;
  return seed / 2 ** 32;
};
const N = 64;
const vec = () => new S.Vector3(rand() * 2 - 1, rand() * 2 - 1, rand() * 2 - 1);
const euler = () => new S.Euler(rand() * 6 - 3, rand() * 6 - 3, rand() * 6 - 3);
const quat = () => new S.Quaternion().setFromEuler(euler());
const vecs = Array.from({ length: N }, vec);
const eulers = Array.from({ length: N }, euler);
const quats = Array.from({ length: N }, quat);
const scales = Array.from({ length: N }, () => new S.Vector3(0.5 + rand(), 0.5 + rand(), 0.5 + rand()));
// Rotations, so repeated products and applications stay bounded.
const rotations = quats.map((q) => new S.Matrix4().makeRotationFromQuaternion(q));
// General affine matrices; `invert` flips each between it and its inverse.
const affine = Array.from({ length: N }, (_, i) => new S.Matrix4().compose(vecs[i], quats[i], scales[i]));

/// 100 nodes, each the child of node ⌊(i − 1) / 3⌋, with their own transforms.
function tree() {
  const nodes = [new S.Object3D()];
  for (let i = 1; i < 100; i++) {
    const o = new S.Object3D();
    o.position.copy(vecs[i % N]);
    o.quaternion.copy(quats[i % N]);
    o.scale.copy(scales[i % N]);
    nodes[Math.floor((i - 1) / 3)].add(o);
    nodes.push(o);
  }
  return nodes[0];
}

const cases = {
  'Vector3.add': () => {
    const v = new S.Vector3();
    return (i) => v.add(vecs[i & 63]);
  },
  'Vector3.applyMatrix4': () => {
    const v = vec();
    return (i) => v.applyMatrix4(rotations[i & 63]);
  },
  'Vector3.normalize': () => (i) => vecs[i & 63].normalize(),
  'Matrix4.multiply': () => {
    const m = new S.Matrix4();
    return (i) => m.multiply(rotations[i & 63]);
  },
  'Matrix4.invert': () => (i) => affine[i & 63].invert(),
  'Matrix4.compose': () => {
    const m = new S.Matrix4();
    return (i) => m.compose(vecs[i & 63], quats[i & 63], scales[i & 63]);
  },
  'Quaternion.slerp': () => {
    const q = quat();
    return (i) => q.slerp(quats[i & 63], 0.5);
  },
  'Quaternion.setFromEuler': () => {
    const q = new S.Quaternion();
    return (i) => q.setFromEuler(eulers[i & 63]);
  },
  'Object3D.updateMatrixWorld (100 nodes)': () => {
    const root = tree();
    return () => root.updateMatrixWorld(true);
  },
};

const cpu = () => { const u = process.cpuUsage(); return u.user + u.system; };
const median = (xs) => { const s = [...xs].sort((a, b) => a - b); return s[s.length >> 1]; };

// Every step's result is checked in the loop and the last lands here; a
// number from it is folded into `checksum` after each run and printed at the
// end.
let sink;
let checksum = 0;
const fold = (x) => {
  const e = x?.elements;
  const n = e ? e[0] + e[5] + e[10] : (x?.x ?? 0) + (x?.y ?? 0) + (x?.z ?? 0) + (x?.w ?? 0);
  if (Number.isFinite(n)) checksum = (checksum + n) % 1e6;
};
/// A timer for one case: `timed(n)` is the CPU microseconds for `n` steps.
/// Compiled per case, so its call to `step` stays monomorphic instead of
/// sharing one call site (and its feedback) with every other case.
function timer(step) {
  const loop = new Function('step', 'set', `return (n) => {
    let s, none = 0;
    for (let i = 0; i < n; i++) { s = step(i); if (s === undefined) none++; }
    set(s, none);
  };`)(step, (s, none) => { sink = s; checksum = (checksum + none) % 1e6; });
  return (n) => {
    const t0 = cpu();
    loop(n);
    const us = cpu() - t0;
    fold(sink);
    return us;
  };
}

const baseline = existsSync(baselinePath) ? JSON.parse(readFileSync(baselinePath, 'utf8')) : null;
const results = {};
console.log(`>= ${ITERS} iterations and >= ${MIN_MS} ms CPU per run x ${RUNS} runs, CPU time (user + system), ns per iteration`);
console.log(`${'case'.padEnd(40)} ${'median'.padStart(10)} ${'min'.padStart(10)} ${'max'.padStart(10)} ${'iters'.padStart(10)}${baseline ? '   vs baseline' : ''}`);
const benches = [];
for (const [name, make] of Object.entries(cases)) {
  if (filter && !name.includes(filter)) continue;
  const timed = timer(make());
  // Calibrate: double from ITERS until a run takes MIN_MS, then again until a
  // second, warm run at that count does too (early runs are slower before the
  // JIT tiers up, so the first estimate is short).
  let iters = ITERS;
  while (timed(iters) < MIN_MS * 1e3) iters *= 2;
  while (timed(iters) < MIN_MS * 1e3) iters *= 2;
  // One case at a time: taking turns spreads the runs, but lets the other
  // cases' objects reach the shared shim methods between runs, and the JIT
  // then compiles them generically (Vector3.add went from 1.2 to 5 ns).
  const runs = [];
  for (let r = 0; r < RUNS; r++) runs.push((timed(iters) * 1e3) / iters);
  benches.push({ name, iters, runs });
}
for (const { name, iters, runs } of benches) {
  const med = median(runs), min = Math.min(...runs), max = Math.max(...runs);
  results[name] = { iterations: iters, median_ns: +med.toFixed(2), min_ns: +min.toFixed(2), max_ns: +max.toFixed(2), runs_ns: runs.map((x) => +x.toFixed(2)) };
  const was = baseline?.results?.[name]?.median_ns;
  const vs = was ? `   ${(med / was).toFixed(2)}x (was ${was.toFixed(1)})` : '';
  console.log(`${name.padEnd(40)} ${med.toFixed(1).padStart(10)} ${min.toFixed(1).padStart(10)} ${max.toFixed(1).padStart(10)} ${iters.toExponential(1).padStart(10)}${vs}`);
}
console.log(`checksum ${checksum}`);

if (save) {
  const buildId = existsSync(join(pkgDir, 'build-id.txt')) ? readFileSync(join(pkgDir, 'build-id.txt'), 'utf8').trim() : null;
  const variant = existsSync(join(pkgDir, 'variant.txt')) ? readFileSync(join(pkgDir, 'variant.txt'), 'utf8').trim() : null;
  writeFileSync(baselinePath, `${JSON.stringify({
    note: 'web/scripts/bench-shim-math.mjs --save; CPU time per iteration, median and spread over the runs',
    date: new Date().toISOString().slice(0, 10),
    node: process.version, platform: `${process.platform}-${process.arch}`,
    pkg: { variant, buildId }, min_iterations: ITERS, min_run_ms: MIN_MS, runs: RUNS, results,
  }, null, 2)}\n`);
  console.log(`wrote ${baselinePath}`);
}
