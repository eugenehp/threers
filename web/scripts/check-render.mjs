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
//     to look over: the thumbnails were taken from the hosted site.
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
// As web/scripts/capture-thumbs.mjs has them: pages that need longer, the
// whole page as their picture, or a button pressed first.
const special = {
  'materials': { wait: 15000 },
  'earth': { wait: 15000 },
  'openscad-printer': { wait: 15000 },
  'openscad-gallery': { wait: 12000 },
  'mechanism-tour': { wait: 10000 },
  'fem': { wait: 12000 },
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
  if (f.endsWith('.html') && f !== 'index.html' && !hrefs.includes(`/web/examples/${f}`)) {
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
  args: ['--enable-unsafe-webgpu', '--enable-gpu', '--hide-scrollbars', '--mute-audio'],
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
  await page.setViewport({ width: 1200, height: 750 });
  const errors = [];
  page.on('pageerror', (e) => errors.push(`exception: ${e.message.split('\n')[0]}`));
  page.on('console', (m) => {
    if (m.type() === 'error') errors.push(`console: ${m.text().split('\n')[0]}`);
  });
  page.on('requestfailed', (r) => {
    if (r.url().startsWith(origin)) errors.push(`request: ${r.url().slice(origin.length)} ${r.failure()?.errorText}`);
  });
  page.on('response', (r) => {
    if (r.url().startsWith(origin) && r.status() >= 400 && !r.url().endsWith('favicon.ico')) {
      errors.push(`http ${r.status()}: ${r.url().slice(origin.length)}`);
    }
  });
  let shot = null, cover = 0;
  try {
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
          if (w < 200 || h < 150) continue;
          if (!best || w * h > best.width * best.height) {
            best = { x: Math.max(r.left, 0), y: Math.max(r.top, 0), width: w, height: h };
          }
        }
        return best;
      });
    }
    shot = await page.screenshot(clip ? { clip } : {});
    fs.writeFileSync(path.join(out, `${name}.png`), shot);
    cover = coverage(shot);
  } catch (e) {
    errors.push(`navigation: ${e.message.split('\n')[0]}`);
  }
  // Demos built without a feature say so on purpose; that is a message.
  const real = [...new Set(errors)].filter((e) => !/rebuild wasm|Rebuild with|disabled/i.test(e));
  const blank = shot !== null && cover < 0.01;
  results.push({ name, href, errors: real, cover, blank, shot: !!shot });
  const status = real.length ? 'ERROR' : blank ? 'BLANK' : 'ok';
  console.log(`  ${status.padEnd(5)} ${name.padEnd(28)} drawn ${(cover * 100).toFixed(0).padStart(3)}%` +
    (real.length ? `  ${real[0].slice(0, 110)}` : ''));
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
  img { width: 320px; height: 200px; object-fit: cover; background: #000; display: block; }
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
console.log(`\n${results.length} pages, ${bad.length} with errors or nothing drawn; pictures and sheets in ${path.relative(repo, out)}`);
process.exit(bad.length ? 1 : 0);
