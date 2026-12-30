#!/usr/bin/env node
// Every web demo loads, draws, and draws what it used to: for each page the
// gallery (web/examples/index.html) links, and every other page in
// web/examples/, load it in Chrome, give it time to settle, and report
//
//   - errors: uncaught exceptions, console errors, and same-origin requests
//     that failed (a missing wasm or asset);
//   - blank: the scene (the largest canvas or svg, or the page) all one
//     colour, which a WebGPU pipeline the device refused leaves behind;
//   - a contact sheet beside the gallery's own thumbnail of each, for a person
//     to look over: the thumbnails were taken from the hosted site;
//   - speed: frames a second (the page's own count where it reports one to
//     its `/__status` beacon, else its animation frames over three seconds),
//     the time to the first frame where reported, and the backend it drew
//     with. Under SLOW_FPS (20) is flagged, not failed: other work on the
//     machine moves these numbers, so compare runs made side by side.
//
// NO_WEBGPU=1 hides `navigator.gpu` before any script runs, as a browser
// without WebGPU has it: each page should fall back to WebGL2, or say why not.
// MOBILE=1 is a phone: 390×844 CSS pixels at 2×, touch, no hover.
// DPR=2 is a desktop window on a high-density screen (a Retina Mac).
// UNCAPPED=1 lifts the 60 fps vsync cap, so frame rates compare past it.
//
// Each page's cost is reported too: the bytes it fetched, the time until its
// last request ended, the main thread's milliseconds a frame (script, layout
// and paint; GPU time is not in it), which a capped rate hides, and the wasm
// chunks it loaded, in brackets (web/scripts/split-wasm.mjs).
//
//   node web/scripts/stage-site.mjs                    # after web/build-site.sh
//   node web/scripts/check-render.mjs                  # serves site/ itself
//   ORIGIN=http://localhost:8087 node web/scripts/check-render.mjs fur jelly
//
// Pictures and the sheet go to OUT (.scratch/render-check). WebGPU wants a
// real GPU: run it on a machine with one. Exits non-zero on any error or
// blank page.

import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const out = path.resolve(process.env.OUT || path.join(repo, '.scratch/render-check'));
const puppeteer = createRequire(path.join(repo, 'tests/parity/'))('puppeteer');
const { PNG } = createRequire(path.join(repo, 'tests/parity/'))('pngjs');

const WAIT_MS = 7000;
// Assets a page checks for and does without: the Earth imagery is fetched,
// not ours to ship (earth draws a procedural globe), and the probe's hold-out
// planes are generated (web/scripts/stage-site.mjs, .gitignore).
const OPTIONAL = [
  '/web/assets/earth/day.jpg',
  '/web/assets/probe/cornell_input.bin',
  '/web/assets/probe/cornell_ref.bin',
];
const SLOW_FPS = Number(process.env.SLOW_FPS || 20);
const noWebGpu = process.env.NO_WEBGPU === '1';
const mobile = process.env.MOBILE === '1';
const uncapped = process.env.UNCAPPED === '1';
const VIEWPORT = mobile
  ? { width: 390, height: 844, deviceScaleFactor: 2, isMobile: true, hasTouch: true }
  : { width: 1200, height: 750, deviceScaleFactor: Number(process.env.DPR || 1) };
// As web/scripts/capture-thumbs.mjs has them: pages that need longer, the
// whole page as their picture, or a button pressed first.
const special = {
  'materials': { wait: 15000 },
  'earth': { wait: 15000 },
  'openscad-printer': { wait: 15000 },
  'openscad-gallery': { wait: 12000 },
  'mechanism-tour': { wait: 10000 },
  'fem': { wait: 12000 },
  'cloth-solvers': { wait: 15000 },
  'probe': { wait: 12000 },
  'fluid': { click: 'random splats', wait: 4000 },
  'geometry-nodes-rust-editor': { page: true },
  'controls-threejs': { page: true },
  'controls-threers': { page: true },
  'swipe-demo': { page: true },
  'whiteboard': { page: true },
  'ui-demo': { page: true },
  'scroll-video-example': { page: true },
  'scroll-video-calibration': { page: true },
};

/** `/web/examples/fur.html` → `fur`, `/web/fem/` → `fem` (as the thumbnails are named). */
const nameOf = (href) =>
  href.replace(/^\/web\//, '').replace(/^examples\//, '').replace(/\/$/, '').replace(/\.html$/, '')
    .replace(/\/index$/, '').replace(/[^a-z0-9]+/gi, '-').toLowerCase();

const index = fs.readFileSync(path.join(repo, 'web/examples/index.html'), 'utf8');
let hrefs = [...index.matchAll(/<a class="card" href="([^"]+)"/g)].map((m) => m[1]);
for (const f of fs.readdirSync(path.join(repo, 'web/examples')).sort()) {
  // video-export-test.html is a test harness the site does not publish.
  if (f.endsWith('.html') && f !== 'index.html' && f !== 'video-export-test.html' &&
      !hrefs.includes(`/web/examples/${f}`)) {
    hrefs.push(`/web/examples/${f}`);
  }
}
const only = process.argv.slice(2);
if (only.length) hrefs = hrefs.filter((h) => only.includes(nameOf(h)));

// Serve the staged site unless told where it is.
let origin = process.env.ORIGIN?.replace(/\/$/, '');
let server = null;
if (!origin) {
  const site = path.join(repo, 'site');
  if (!fs.existsSync(path.join(site, 'web'))) {
    console.error('no site/: run web/build-site.sh (or node web/scripts/stage-site.mjs) first, or set ORIGIN');
    process.exit(2);
  }
  const port = 8791;
  server = spawn('python3', ['-m', 'http.server', String(port), '--bind', '127.0.0.1'], { cwd: site, stdio: 'ignore' });
  origin = `http://127.0.0.1:${port}`;
  await new Promise((r) => setTimeout(r, 1500));
}

fs.mkdirSync(out, { recursive: true });
const browser = await puppeteer.launch({
  executablePath: process.env.CHROME || '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
  headless: 'new',
  args: ['--enable-unsafe-webgpu', '--enable-gpu', '--hide-scrollbars', '--mute-audio',
    ...(uncapped ? ['--disable-gpu-vsync', '--disable-frame-rate-limit'] : [])],
});

/** How much of `png` differs from its commonest colour, 0 to 1. */
function coverage(png) {
  const img = PNG.sync.read(png);
  const counts = new Map();
  const key = (i) => ((img.data[i] >> 3) << 10) | ((img.data[i + 1] >> 3) << 5) | (img.data[i + 2] >> 3);
  for (let i = 0; i < img.data.length; i += 4) counts.set(key(i), (counts.get(key(i)) || 0) + 1);
  const most = Math.max(...counts.values());
  return 1 - most / (img.width * img.height);
}

const results = [];
for (const href of hrefs) {
  const name = nameOf(href);
  const opt = special[name] || {};
  const page = await browser.newPage();
  await page.setViewport(VIEWPORT);
  // Every page fetched as a first visit, so its bytes and load time count.
  await page.setCacheEnabled(false);
  const errors = [];
  page.on('pageerror', (e) => errors.push(`exception: ${e.message.split('\n')[0]}`));
  // `/__status`, `/debug` and `/beacon` are the demos' reports to a dev
  // server (tests/parity's, web/ui-demo/serve.py), which a static host
  // answers with 404; and some pages look for assets the site leaves out on
  // purpose and do without them. Neither is an error of the page.
  const beacon = (url) => /^\/(__status|debug|beacon)\?/.test(url.slice(origin.length)) ||
    OPTIONAL.some((a) => url.slice(origin.length).split('?')[0] === a);
  // What the page tells its beacon: the last value of each field.
  const reported = {};
  page.on('request', (r) => {
    if (beacon(r.url())) {
      for (const [k, v] of new URL(r.url()).searchParams) reported[k] = v;
    }
  });
  if (noWebGpu) {
    await page.evaluateOnNewDocument(() => {
      Object.defineProperty(Navigator.prototype, 'gpu', { get: () => undefined, configurable: true });
    });
  }
  page.on('console', (m) => {
    if (m.type() === 'error' && !beacon(m.location()?.url || '')) {
      errors.push(`console: ${m.text().split('\n')[0]}`);
    }
  });
  // Bytes as fetched and when the last request ended.
  let bytes = 0, lastDone = 0, t0 = 0;
  page.on('requestfinished', async (r) => {
    if (beacon(r.url())) return;
    lastDone = performance.now();
    try {
      const len = Number(r.response()?.headers()['content-length']);
      bytes += Number.isFinite(len) ? len : (await r.response().buffer()).length;
    } catch {}
  });
  page.on('requestfailed', (r) => {
    if (r.url().startsWith(origin) && !beacon(r.url())) errors.push(`request: ${r.url().slice(origin.length)} ${r.failure()?.errorText}`);
  });
  page.on('response', (r) => {
    if (r.url().startsWith(origin) && r.status() >= 400 && !beacon(r.url()) && !r.url().endsWith('favicon.ico')) {
      errors.push(`http ${r.status()}: ${r.url().slice(origin.length)}`);
    }
  });
  let shot = null, cover = 0;
  const speed = {};
  try {
    t0 = performance.now();
    await page.goto(origin + href, { waitUntil: 'load', timeout: 60000 });
    await new Promise((r) => setTimeout(r, opt.wait || WAIT_MS));
    if (opt.click) {
      await page.evaluate((text) => {
        [...document.querySelectorAll('button')].find((b) => b.textContent.trim() === text)?.click();
      }, opt.click);
      await new Promise((r) => setTimeout(r, 1500));
    }
    let clip = null;
    if (!opt.page) {
      clip = await page.evaluate(() => {
        let best = null;
        for (const el of document.querySelectorAll('canvas, svg')) {
          const r = el.getBoundingClientRect();
          const w = Math.min(r.right, innerWidth) - Math.max(r.left, 0);
          const h = Math.min(r.bottom, innerHeight) - Math.max(r.top, 0);
          if (w < 150 || h < 150) continue;
          if (!best || w * h > best.width * best.height) {
            best = { x: Math.max(r.left, 0), y: Math.max(r.top, 0), width: w, height: h };
          }
        }
        return best;
      });
    }
    // A Uint8Array from Puppeteer 22 on; pngjs and fs want a Buffer.
    // The page's own animation frames: a render loop that holds the main
    // thread shows here even where the page reports nothing.
    const busy = async () => {
      const m = await page.metrics();
      return m.TaskDuration * 1000;
    };
    const busy0 = await busy();
    const raf = await page.evaluate(() => new Promise((done) => {
      let n = 0;
      const t0 = performance.now();
      const tick = () => {
        n++;
        if (performance.now() - t0 < 3000) requestAnimationFrame(tick);
        else done((n * 1000) / (performance.now() - t0));
      };
      requestAnimationFrame(tick);
    }));
    speed.raf = raf;
    speed.cpu = (await busy() - busy0) / Math.max(1, raf * 3);
    // The wasm chunks it loaded (web/scripts/split-wasm.mjs).
    speed.chunks = await page.evaluate(() => globalThis.__threersChunksLoaded || []);
    shot = Buffer.from(await page.screenshot(clip ? { clip } : {}));
    fs.writeFileSync(path.join(out, `${name}.png`), shot);
    cover = coverage(shot);
  } catch (e) {
    errors.push(`navigation: ${e.message.split('\n')[0]}`);
  }
  // Demos built without a feature say so on purpose; that is a message.
  const real = [...new Set(errors)].filter((e) => !/rebuild wasm|Rebuild with|disabled/i.test(e));
  // Half a percent: a small model in a large view (cuboct) covers about one.
  const blank = shot !== null && cover < 0.005;
  const fps = reported.fps !== undefined ? Number(reported.fps) : speed.raf;
  const slow = fps !== undefined && fps < SLOW_FPS;
  const backend = reported.backend || '';
  const first = reported.first !== undefined ? `${reported.first} ms` : '';
  const loaded = lastDone ? (lastDone - t0) / 1000 : undefined;
  const mb = bytes / 1e6;
  results.push({ name, href, errors: real, cover, blank, shot: !!shot, fps, slow, backend, first,
    raf: speed.raf, cpuMs: speed.cpu, mb, loaded, chunks: speed.chunks || [] });
  const status = real.length ? 'ERROR' : blank ? 'BLANK' : slow ? 'SLOW' : 'ok';
  console.log(`  ${status.padEnd(5)} ${name.padEnd(28)} drawn ${(cover * 100).toFixed(0).padStart(3)}%` +
    `  ${fps === undefined ? '   - ' : fps.toFixed(1).padStart(5)} fps${reported.fps !== undefined ? '' : '*'}` +
    `  ${backend.padEnd(7)} ${first.padEnd(8)}` +
    ` ${speed.cpu === undefined ? '' : speed.cpu.toFixed(1).padStart(5) + ' ms/f'}` +
    ` ${mb.toFixed(1).padStart(5)} MB ${loaded === undefined ? '' : loaded.toFixed(1).padStart(4) + ' s'}` +
    (speed.chunks?.length ? ` [${speed.chunks.join(' ')}]` : '') +
    (real.length ? `  ${real[0].slice(0, 100)}` : ''));
  for (const e of real.slice(1, 4)) console.log(`        ${''.padEnd(28)}               ${e.slice(0, 110)}`);
  await page.close();
}

// The contact sheet: the gallery thumbnail beside this run's picture, per page.
const sheet = await browser.newPage();
const rows = results.map((r) => {
  const thumb = path.join(repo, 'web/examples/thumbs', `${r.name}.webp`);
  const img = (p, mime) => (fs.existsSync(p) ? `data:${mime};base64,${fs.readFileSync(p).toString('base64')}` : '');
  return { name: r.name, flag: r.errors.length ? 'ERROR' : r.blank ? 'BLANK' : '',
    was: img(thumb, 'image/webp'), now: img(path.join(out, `${r.name}.png`), 'image/png') };
});
await sheet.setViewport({ width: 1000, height: 200 });
await sheet.setContent(`<!doctype html><style>
  body { margin: 0; background: #111; color: #ddd; font: 14px -apple-system, sans-serif; }
  .row { display: grid; grid-template-columns: 220px 320px 320px; gap: 8px; padding: 6px 8px; border-bottom: 1px solid #333; align-items: center; }
  img { width: 320px; height: 200px; object-fit: contain; background: #000; display: block; }
  b { color: #f85149; } .h { color: #888; }
</style><div class="row h"><span>page</span><span>gallery thumbnail</span><span>this run</span></div>` +
  rows.map((r) => `<div class="row"><span>${r.name} <b>${r.flag}</b></span>` +
    `${r.was ? `<img src="${r.was}">` : '<span class="h">no thumbnail</span>'}` +
    `${r.now ? `<img src="${r.now}">` : '<span class="h">no picture</span>'}</div>`).join(''));
// Sheets of ten rows, small enough to look at.
const perSheet = 10;
for (let i = 0; i < rows.length; i += perSheet) {
  const clip = { x: 0, y: 0, width: 900, height: 0 };
  const box = await sheet.evaluate((a, b) => {
    const els = [...document.querySelectorAll('.row')].slice(1);
    const first = els[a].getBoundingClientRect(), last = els[Math.min(b, els.length) - 1].getBoundingClientRect();
    return { y: first.top + scrollY, h: last.bottom - first.top };
  }, i, i + perSheet);
  clip.y = box.y; clip.height = box.h;
  await sheet.screenshot({ path: path.join(out, `sheet-${String(i / perSheet + 1).padStart(2, '0')}.png`), clip, captureBeyondViewport: true });
}
await browser.close();
server?.kill();

const bad = results.filter((r) => r.errors.length || r.blank || !r.shot);
const slow = results.filter((r) => r.slow);
fs.writeFileSync(path.join(out, 'results.json'), JSON.stringify(results, null, 1));
console.log(`\n${results.length} pages${noWebGpu ? ' (no WebGPU)' : ''}${mobile ? ' (phone)' : ''}: ${bad.length} with errors or nothing drawn, ` +
  `${slow.length} under ${SLOW_FPS} fps (* animation frames; the rest as the page counts them). ` +
  `Pictures, sheets and results.json in ${path.relative(repo, out)}`);
process.exit(bad.length ? 1 : 0);
