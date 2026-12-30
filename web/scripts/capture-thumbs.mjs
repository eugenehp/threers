#!/usr/bin/env node
// Capture a thumbnail of every demo the gallery (web/examples/index.html)
// links, into web/examples/thumbs/<name>.webp — the pictures on its cards.
//
//   node web/scripts/capture-thumbs.mjs                  # from the hosted site
//   ORIGIN=http://localhost:8087 node web/scripts/capture-thumbs.mjs
//   node web/scripts/capture-thumbs.mjs fur jelly        # only these
//
// The hosted site has every demo's wasm built, which a working copy seldom
// does. Each page gets a few seconds to load and settle, then the largest
// canvas (or svg) on it is captured — the scene without the controls — or the
// viewport when there is none. Chrome itself crops and encodes the WebP, so
// nothing but Puppeteer (the parity harness's) is needed. WebGPU wants a real
// GPU: run it on a machine with one, not a headless CI runner.
//
// Clips for the video cards, as well or instead (they need ffmpeg on PATH):
//
//   CLIPS=1 node web/scripts/capture-thumbs.mjs          # thumbnails and clips
//   CLIPS_ONLY=1 node web/scripts/capture-thumbs.mjs     # clips alone
//
// A clip is four seconds of the same region, 640×400 H.264 MP4 without sound,
// in web/examples/clips/<name>.mp4. They are not committed (forty of them are
// ~10 MB): web/scripts/site-media.sh packs them into the `site-media` release
// that the Pages build fetches.

import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const origin = (process.env.ORIGIN || 'https://threers.dev').replace(/\/$/, '');
const outDir = path.join(repo, 'web/examples/thumbs');
const W = 480, H = 300, QUALITY = 0.8;
const clipsOnly = process.env.CLIPS_ONLY === '1';
const clips = clipsOnly || process.env.CLIPS === '1';
const clipDir = path.join(repo, 'web/examples/clips');
const CLIP_MS = 4000, CLIP_W = 640, CLIP_H = 400;
// A page that draws slowly (a busy GPU, a heavy demo) is captured for longer,
// up to MAX_CLIP_MS, until it has MIN_FRAMES, and played back at no less than
// MIN_FPS: a time-lapse rather than a slideshow.
const MIN_FRAMES = 40, MAX_CLIP_MS = 30000, MIN_FPS = 12;
const puppeteer = createRequire(path.join(repo, 'tests/parity/'))('puppeteer');

// Pages that need longer than the default to have something worth showing,
// the whole page rather than one canvas, or a button pressed first (`click`,
// its text) — the fluid is black until something stirs it.
const WAIT_MS = 7000;
const special = {
  // `drag`: the clip turns the view with a slow drag across the canvas, for a
  // demo that stands still until someone orbits it.
  'materials': { wait: 15000, drag: true },
  'bvh-csg-threers': { drag: true },
  'earth': { wait: 15000 },
  'openscad-printer': { wait: 15000 },
  'openscad-gallery': { wait: 12000 },
  'mechanism-tour': { wait: 10000 },
  'fem': { wait: 12000 },
  // the phone layout, whose picture is near the card's shape: all three fit
  'cloth-solvers': { wait: 15000, view: { width: 740, height: 750 } },
  'probe': { wait: 12000 },
  'fluid': { click: 'random splats', wait: 4000 },
  // Its six-second loop, about three seconds in: everything on screen.
  'motion-reel': { wait: 10000 },
  'geometry-nodes-rust-editor': { page: true },
  'controls-threejs': { page: true },
  'controls-threers': { page: true },
  'swipe-demo': { page: true },
  'whiteboard': { page: true },
  'ui-demo': { page: true },
  'scroll-video-example': { page: true },
  'scroll-video-calibration': { page: true },
};

/** Card URL → thumbnail name: `/web/examples/fur.html` → `fur`, `/web/fem/` → `fem`. */
export function thumbName(href) {
  const rel = href.replace(/^\/web\//, '').replace(/^examples\//, '').replace(/\/$/, '').replace(/\.html$/, '');
  return rel.replace(/\/index$/, '').replace(/[^a-z0-9]+/gi, '-').toLowerCase();
}

const index = fs.readFileSync(path.join(repo, 'web/examples/index.html'), 'utf8');
let cards = [...index.matchAll(/<a class="card" href="([^"]+)"/g)].map((m) => m[1]);
const only = process.argv.slice(2);
if (only.length) cards = cards.filter((h) => only.includes(thumbName(h)));
fs.mkdirSync(outDir, { recursive: true });

const browser = await puppeteer.launch({
  executablePath: process.env.CHROME || '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
  headless: 'new',
  args: ['--enable-unsafe-webgpu', '--enable-gpu', '--hide-scrollbars', '--mute-audio'],
});
const encoder = await browser.newPage();

for (const href of cards) {
  const name = thumbName(href);
  const opt = special[name] || {};
  const page = await browser.newPage();
  await page.setViewport(opt.view ?? { width: 1200, height: 750 });
  try {
    await page.goto(origin + href, { waitUntil: 'load', timeout: 60000 });
    await new Promise((r) => setTimeout(r, opt.wait || WAIT_MS));
    if (opt.click) {
      await page.evaluate((text) => {
        [...document.querySelectorAll('button')].find((b) => b.textContent.trim() === text)?.click();
      }, opt.click);
      await new Promise((r) => setTimeout(r, 1500));
    }
    // The largest visible canvas or svg, unless the page as a whole is the picture.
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
    if (clips) {
      // Screenshots as fast as they come (~20 a second here; headless Chrome's
      // screencast sends a frame only when the compositor draws one, which a
      // WebGPU canvas never asks for), played back at the rate they were
      // taken (MIN_FPS at least), then cover-cropped and made H.264, which
      // every browser plays.
      fs.mkdirSync(clipDir, { recursive: true });
      const tmp = fs.mkdtempSync(path.join(os.tmpdir(), `threers-clip-${name}-`));
      const t0 = Date.now();
      let frames = 0;
      const seen = new Set();
      const box = clip ?? { x: 0, y: 0, width: 1200, height: 750 };
      const cx = box.x + box.width / 2, cy = box.y + box.height / 2;
      if (opt.drag) {
        await page.mouse.move(cx - box.width * 0.15, cy);
        await page.mouse.down();
      }
      for (;;) {
        const elapsed = Date.now() - t0;
        if ((elapsed >= CLIP_MS && frames >= MIN_FRAMES) || elapsed >= MAX_CLIP_MS) break;
        // A third of the width over the clip, there and back: a slow orbit.
        if (opt.drag) {
          const t = Math.min(1, elapsed / Math.max(CLIP_MS, 1)), sweep = Math.sin(t * Math.PI);
          await page.mouse.move(cx - box.width * 0.15 + sweep * box.width * 0.3, cy + sweep * box.height * 0.03);
        }
        const jpg = await page.screenshot({ type: 'jpeg', quality: 90, ...(clip ? { clip } : {}) });
        seen.add(createHash('sha1').update(jpg).digest('hex'));
        fs.writeFileSync(path.join(tmp, `${String(frames++).padStart(4, '0')}.jpg`), jpg);
      }
      if (opt.drag) await page.mouse.up();
      const measured = frames / ((Date.now() - t0) / 1000);
      const rate = Math.max(measured, MIN_FPS).toFixed(2);
      const mp4 = path.join(clipDir, `${name}.mp4`);
      if (seen.size <= 2) {
        // Nothing moved: no clip, and the card keeps its picture.
        fs.rmSync(mp4, { force: true });
        console.log(`  --     ${name}.mp4  (still: ${seen.size} distinct of ${frames} frames, no clip)`);
      } else {
        execFileSync('ffmpeg', ['-y', '-loglevel', 'error', '-framerate', rate, '-i', path.join(tmp, '%04d.jpg'),
          '-vf', `scale=${CLIP_W}:${CLIP_H}:force_original_aspect_ratio=increase,crop=${CLIP_W}:${CLIP_H},fps=24`,
          '-c:v', 'libx264', '-preset', 'slow', '-crf', '30', '-pix_fmt', 'yuv420p', '-movflags', '+faststart', '-an', mp4]);
        console.log(`${(fs.statSync(mp4).size / 1024).toFixed(0).padStart(4)} KB  ${name}.mp4  (${frames} frames, ${seen.size} distinct, ` +
          `${measured.toFixed(1)}/s${measured < MIN_FPS ? `, played at ${MIN_FPS}` : ''})`);
      }
      fs.rmSync(tmp, { recursive: true, force: true });
      if (clipsOnly) {
        await page.close();
        continue;
      }
    }
    const png = await page.screenshot(clip ? { clip, encoding: 'base64' } : { encoding: 'base64' });
    // Cover-crop to W×H and encode, in the browser.
    const webp = await encoder.evaluate(async (src, W, H, q) => {
      const img = new Image();
      img.src = src;
      await img.decode();
      const s = Math.max(W / img.width, H / img.height);
      const c = document.createElement('canvas');
      c.width = W; c.height = H;
      const g = c.getContext('2d');
      g.imageSmoothingQuality = 'high';
      g.drawImage(img, (W - img.width * s) / 2, (H - img.height * s) / 2, img.width * s, img.height * s);
      return c.toDataURL('image/webp', q).split(',')[1];
    }, `data:image/png;base64,${png}`, W, H, QUALITY);
    const file = path.join(outDir, `${name}.webp`);
    fs.writeFileSync(file, Buffer.from(webp, 'base64'));
    console.log(`${(fs.statSync(file).size / 1024).toFixed(0).padStart(4)} KB  ${name}${clip ? '' : '  (page)'}`);
  } catch (e) {
    console.error(`failed  ${name}: ${e.message.split('\n')[0]}`);
  }
  await page.close();
}
await browser.close();
