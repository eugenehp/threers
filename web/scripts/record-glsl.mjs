#!/usr/bin/env node
// Record the GLSL WebGL2 translates threers' shaders to, for a build that
// ships it beside the wasm and skips naga for every stage it holds
// (`GLSL=1 ./web/build.sh`, docs/web.md):
//
//   GLSL_RECORD=1 ./web/build.sh                # a build that records
//   node web/scripts/record-glsl.mjs            # every example page
//   node web/scripts/record-glsl.mjs fur jelly  # some of them
//   GLSL=1 ./web/build.sh                       # ships the recording
//
// Each page is loaded in headless Chrome with `navigator.gpu` hidden, so it
// draws through WebGL2, given WAIT ms (6000) to build what it draws, and then
// asked for what it translated (`glslTakeRecording`, which the shim puts on
// `globalThis` in a recording build). The records of every page go to OUT
// (web/glsl/threers_glsl.bin), each kept once; APPEND=1 adds to what OUT
// holds. A stage is keyed by its WGSL, entry point, pipeline layout,
// constants and the GL's capabilities, so a recording only helps a build
// whose shaders it saw: record again after changing a shader. What a page
// does not draw while it is watched (a material picked later, a resize that
// changes the MSAA) is not recorded, and is translated at run time as before.
//
// Serves the repository itself (the pages load /web/pkg/) unless ORIGIN names
// a server. CHROME overrides the browser.

import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const out = path.resolve(process.env.OUT || path.join(repo, 'web/glsl/threers_glsl.bin'));
const WAIT_MS = Number(process.env.WAIT || 6000);
const puppeteer = createRequire(path.join(repo, 'tests/parity/'))('puppeteer');

/** Splits a recording into its records (wgpu-hal's `recorded`), keyed by tag and key. */
function records(bytes) {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const found = [];
  let at = 0;
  const u32 = () => { const v = view.getUint32(at, true); at += 4; return v; };
  const str = () => { const n = u32(); at += n; };
  while (at < bytes.length) {
    const start = at;
    const tag = String.fromCharCode(bytes[at++]);
    const key = view.getBigUint64(at, true);
    at += 8;
    if (tag === 'M') {
      for (let n = u32(); n > 0; n--) { str(); at += 1 + 12; }
    } else if (tag === 'G') {
      str();
      for (let n = u32(); n > 0; n--) { str(); at += 2; }
      const samplers = u32(); // not `at += 2 * u32()`: that reads `at` first
      at += 2 * samplers;
      for (let n = u32(); n > 0; n--) { str(); at += 4; }
      at += 4;
    } else if (tag !== 'U') {
      throw new Error(`not a GLSL recording: record '${tag}' at byte ${start}`);
    }
    if (at > bytes.length) throw new Error(`truncated record at byte ${start}`);
    found.push({ tag, key: `${tag}${key}`, bytes: bytes.subarray(start, at) });
  }
  return found;
}

const kept = new Map();
function keep(bytes) {
  let added = 0;
  for (const r of records(bytes)) {
    if (!kept.has(r.key)) {
      kept.set(r.key, r);
      added++;
    }
  }
  return added;
}
if (process.env.APPEND === '1' && fs.existsSync(out)) keep(new Uint8Array(fs.readFileSync(out)));

const nameOf = (href) =>
  href.replace(/^\/web\//, '').replace(/^examples\//, '').replace(/\/$/, '').replace(/\.html$/, '')
    .replace(/\/index$/, '').replace(/[^a-z0-9]+/gi, '-').toLowerCase();
const index = fs.readFileSync(path.join(repo, 'web/examples/index.html'), 'utf8');
let hrefs = [...index.matchAll(/<a class="card" href="([^"]+)"/g)].map((m) => m[1]);
for (const f of fs.readdirSync(path.join(repo, 'web/examples')).sort()) {
  if (f.endsWith('.html') && f !== 'index.html' && f !== 'video-export-test.html' &&
      !hrefs.includes(`/web/examples/${f}`)) {
    hrefs.push(`/web/examples/${f}`);
  }
}
const only = process.argv.slice(2);
if (only.length) hrefs = hrefs.filter((h) => only.includes(nameOf(h)));

let origin = process.env.ORIGIN?.replace(/\/$/, '');
let server = null;
if (!origin) {
  const port = 8793;
  server = spawn('python3', ['-m', 'http.server', String(port), '--bind', '127.0.0.1'], { cwd: repo, stdio: 'ignore' });
  origin = `http://127.0.0.1:${port}`;
  await new Promise((r) => setTimeout(r, 1500));
}

const browser = await puppeteer.launch({
  executablePath: process.env.CHROME || '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
  headless: 'new',
  args: ['--enable-gpu', '--hide-scrollbars', '--mute-audio'],
});

let pagesWithout = 0;
try {
  for (const href of hrefs) {
    const page = await browser.newPage();
    await page.setViewport({ width: 1200, height: 750 });
    // WebGL2: no navigator.gpu on the page, and ?gl=1 for an example that
    // draws in a worker (web/demo-host.js hides it there).
    await page.evaluateOnNewDocument(() => {
      Object.defineProperty(Navigator.prototype, 'gpu', { get: () => undefined, configurable: true });
    });
    let line = `${nameOf(href).padEnd(36)}`;
    try {
      await page.goto(origin + href + (href.includes('?') ? '&' : '?') + 'gl=1', { waitUntil: 'load', timeout: 30000 });
      await new Promise((r) => setTimeout(r, WAIT_MS));
      const b64 = await page.evaluate(async () => {
        // in a worker, the page has a stand-in that asks it (a promise)
        const take = globalThis.__threersGlslTakeRecording;
        if (!take) return null;
        const bytes = await take();
        let s = '';
        for (let i = 0; i < bytes.length; i += 0x8000) s += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
        return btoa(s);
      });
      if (b64 === null) {
        pagesWithout++;
        line += 'no recorder (not a GLSL_RECORD=1 build, or not the main threers wasm)';
      } else {
        const bytes = new Uint8Array(Buffer.from(b64, 'base64'));
        line += `${bytes.length} bytes, ${keep(bytes)} new records`;
      }
    } catch (e) {
      line += `failed: ${e.message.split('\n')[0]}`;
    }
    console.log(line);
    await page.close();
  }
} finally {
  await browser.close();
  server?.kill();
}

const all = [...kept.values()];
const total = all.reduce((n, r) => n + r.bytes.length, 0);
const joined = new Uint8Array(total);
let at = 0;
for (const r of all) {
  joined.set(r.bytes, at);
  at += r.bytes.length;
}
fs.mkdirSync(path.dirname(out), { recursive: true });
fs.writeFileSync(out, joined);
const count = (t) => all.filter((r) => r.tag === t).length;
console.log(`\n${path.relative(repo, out)}: ${total} bytes, ${count('M')} modules, ${count('G')} GL stages, ` +
  `${count('U')} modules left to run time (implicit layouts)`);
if (pagesWithout === hrefs.length) {
  console.error('no page had a recorder: build with GLSL_RECORD=1 ./web/build.sh first');
  process.exit(1);
}
