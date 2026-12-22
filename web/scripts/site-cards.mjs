// Link-preview pictures for the demos, for web/scripts/stage-site.mjs: a
// 1200×630 JPEG per demo (the size Open Graph and X expect, in a format every
// preview reads, where the gallery's thumbnails are 480×300 WebP), with the
// demo's picture, title and line from its gallery card. Drawn by headless
// Chrome through puppeteer-core, which is fetched once into
// web/node_modules/.cache as the docs' Markdown is.
//
// Chrome: CHROME_PATH, else the usual places (GitHub's Ubuntu runners have
// /usr/bin/google-chrome). Without one, `renderCards` returns an empty map and
// the demos keep their thumbnails as preview pictures.

import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { pathToFileURL } from 'node:url';

const PUPPETEER = '26.3.0';
export const CARD_W = 1200;
export const CARD_H = 630;

const escape = (s) => String(s).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');

function findChrome() {
  const home = process.env.HOME || '';
  const fromCache = (dir) => {
    try {
      for (const v of fs.readdirSync(dir).sort().reverse()) {
        for (const sub of fs.readdirSync(path.join(dir, v))) {
          for (const bin of ['chrome-headless-shell', 'chrome']) {
            const p = path.join(dir, v, sub, bin);
            if (fs.existsSync(p)) return p;
          }
        }
      }
    } catch { /* none */ }
    return null;
  };
  const candidates = [
    process.env.CHROME_PATH,
    '/usr/bin/google-chrome', '/usr/bin/google-chrome-stable', '/usr/bin/chromium', '/usr/bin/chromium-browser',
    '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
  ];
  return candidates.find((p) => p && fs.existsSync(p))
    || fromCache(path.join(home, '.cache', 'puppeteer', 'chrome-headless-shell'))
    || fromCache(path.join(home, '.cache', 'puppeteer', 'chrome'));
}

async function loadPuppeteer(repo) {
  // A directory of its own: npm prunes from a prefix whatever its (absent)
  // package.json does not list, so sharing one with marked removed it.
  const dir = path.join(repo, 'web', 'node_modules', '.cache', 'stage-site-puppeteer');
  const pkg = path.join(dir, 'node_modules', 'puppeteer-core', 'package.json');
  if (!fs.existsSync(pkg) || JSON.parse(fs.readFileSync(pkg, 'utf8')).version !== PUPPETEER) {
    fs.mkdirSync(dir, { recursive: true });
    execFileSync('npm', ['install', '--no-save', '--no-package-lock', '--no-audit', '--no-fund',
      '--prefix', dir, `puppeteer-core@${PUPPETEER}`], { stdio: 'inherit' });
  }
  const entry = path.join(dir, 'node_modules', 'puppeteer-core', 'lib', 'puppeteer', 'puppeteer-core.js');
  return (await import(pathToFileURL(entry).href)).default;
}

const template = ({ thumb, title, description, logo }) => `<!doctype html><meta charset="utf-8">
<style>
  * { box-sizing: border-box; margin: 0; }
  body { width: ${CARD_W}px; height: ${CARD_H}px; overflow: hidden; font-family: -apple-system, "Segoe UI", Ubuntu, "DejaVu Sans", sans-serif;
         background: radial-gradient(1200px 630px at 85% 10%, #1d2b44 0%, #0e1116 60%); color: #e6edf3; }
  .pic { position: absolute; right: 56px; top: 92px; width: 640px; height: 400px; border-radius: 14px; overflow: hidden;
         border: 1px solid #30363d; box-shadow: 0 24px 60px rgba(0,0,0,0.5); }
  .pic img { width: 100%; height: 100%; object-fit: cover; display: block; }
  .text { position: absolute; left: 64px; top: 92px; width: 400px; }
  .eyebrow { color: #58a6ff; font-size: 20px; font-weight: 600; letter-spacing: 0.06em; text-transform: uppercase; margin-bottom: 18px; }
  h1 { font-size: 50px; line-height: 1.08; letter-spacing: -0.02em; margin-bottom: 20px; }
  p { color: #9ba7b4; font-size: 23px; line-height: 1.4; display: -webkit-box; -webkit-line-clamp: 6; -webkit-box-orient: vertical; overflow: hidden; }
  .brand { position: absolute; left: 64px; bottom: 52px; display: flex; align-items: center; gap: 12px; font-size: 26px; font-weight: 700; }
  .brand img { width: 34px; height: 34px; }
  .brand span { color: #8b949e; font-weight: 400; margin-left: 6px; }
</style>
<div class="text"><div class="eyebrow">Live demo</div><h1>${escape(title)}</h1><p>${escape(description)}</p></div>
<div class="pic"><img src="${escape(thumb)}"></div>
<div class="brand"><img src="${escape(logo)}">threers<span>threers.dev</span></div>`;

/**
 * One JPEG per gallery card, written under <out>/web/examples/cards/. Returns
 * href → the card's site path; empty when there is no Chrome to draw with.
 */
export async function renderCards({ repo, out, cards, shortName }) {
  const made = new Map();
  const chrome = findChrome();
  if (!chrome) return { made, reason: 'no Chrome (set CHROME_PATH)' };
  let puppeteer;
  try {
    puppeteer = await loadPuppeteer(repo);
  } catch (e) {
    return { made, reason: `puppeteer-core: ${e.message}` };
  }
  const dir = path.join(out, 'web', 'examples', 'cards');
  fs.mkdirSync(dir, { recursive: true });
  const browser = await puppeteer.launch({
    executablePath: chrome, headless: 'shell', args: ['--no-sandbox', '--allow-file-access-from-files'],
  });
  try {
    const page = await browser.newPage();
    await page.setViewport({ width: CARD_W, height: CARD_H, deviceScaleFactor: 1 });
    const logo = pathToFileURL(path.join(out, 'web', 'landing', 'favicon.svg')).href;
    const tmp = path.join(dir, '.card.html');
    for (const [href, card] of cards) {
      if (!card.thumb) continue;
      const thumbFile = path.join(out, card.thumb);
      if (!fs.existsSync(thumbFile)) continue;
      fs.writeFileSync(tmp, template({ ...card, thumb: pathToFileURL(thumbFile).href, logo }));
      await page.goto(pathToFileURL(tmp).href, { waitUntil: 'load' });
      const name = `${shortName(href)}.jpg`;
      await page.screenshot({ path: path.join(dir, name), type: 'jpeg', quality: 84 });
      made.set(href, `/web/examples/cards/${name}`);
    }
    fs.rmSync(tmp, { force: true });
  } finally {
    await browser.close();
  }
  return { made };
}
