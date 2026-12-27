#!/usr/bin/env node
// Stage web/ as a static site for a CDN: Vercel, GitHub Pages, Netlify,
// Cloudflare Pages, or any host that serves files.
//
//   VARIANT=full ./web/build.sh          # build the wasm first
//   node web/scripts/stage-site.mjs      # → site/
//
// What it does to the copy (web/ itself is left alone):
//
// - **Content-hashed wasm.** Every `*_bg.wasm` becomes `*_bg.<hash>.wasm`, and
//   every reference to it — the wasm-bindgen glue's default URL and the
//   examples' explicit `initThreers('/web/pkg/threers_bg.wasm')` alike — is
//   rewritten. A wasm file can then be cached for a year (`immutable`): a new
//   build is a new name. The JS and HTML that name it stay revalidated on
//   every load, which costs a 304, not a download.
// - **Preload hints.** A page that loads the shim gets `modulepreload` for
//   the shim and the glue (a page drawing in a worker, demo-host.js instead),
//   and a `preload` for the wasm, so the 1–3 MB
//   download starts with the HTML instead of after two module round trips.
// - **Minified JS** (esbuild via npx, as `web/build.sh` fetches wasm-opt;
//   `MINIFY=0` skips it). The shim is 0.7 MB as written and well under half
//   that minified; source maps are written beside each file.
// - **Headers** for the hosts that take them: `vercel.json` and `_headers`
//   (Netlify, Cloudflare Pages) with `application/wasm` — without which the
//   browser cannot compile while downloading — and the caching above.
//   `.nojekyll` for GitHub Pages, which takes no headers but serves wasm with
//   the right type and is safe with hashed names.
// - **Size budget.** Fails if any file exceeds `MAX_FILE_MB` (default 25:
//   Cloudflare Pages' per-file limit, the tightest of the four), and prints
//   the largest files and the total.
// - **A base path.** The pages name each other from the server root
//   (`/web/pkg/threers.js`), which is how the dev server and a custom domain
//   serve them. A GitHub Pages project site lives under `/<repo>/` instead, so
//   `BASE=/threers` prefixes every root-absolute `/web/`, `/tests/` and
//   `/examples/` URL in the copy. Leave it empty for a host that serves the
//   site at its root.
// - **The site's layout.** The landing page (`web/index.html`) goes to `/`
//   and the gallery (`web/examples/index.html`) to `/examples/`, beside the
//   Rust sources there; links to either are renamed to match, and their old
//   addresses (`/web/`, `/web/examples/`) are left as redirects. On the dev
//   server they stay where they are in the repository.
// - **Docs and search.** `docs/*.md` become pages under `/docs/`
//   (web/scripts/site-docs.mjs). Every demo page gets a description, a
//   canonical address and a social card from its gallery card, and a short
//   address that forwards to it (`/examples/jelly/`); the landing page gets
//   its contributors from GitHub's API (`GITHUB_TOKEN` when set;
//   `CONTRIBUTORS=0` skips it); and `sitemap.xml`, `robots.txt` and a 404
//   page are written (web/scripts/site-seo.mjs). Absolute URLs use `SITE_URL`
//   (default `https://threers.dev` plus `BASE`).
// - **The parity compare** (`tests/parity/`, the files git tracks there) and
//   the Rust sources the code panels show (`/examples/*.rs`), which live
//   outside `web/` but are linked from it.
// - **A link check.** Every root-absolute URL left in the copy is looked up,
//   and the missing ones are listed — typically a demo whose own wasm was not
//   built. `STRICT=1` makes that an error.
//
// Left out: node_modules, build scripts, TypeScript sources, `.d.ts`, the
// pre-compressed `.br`/`.gz` copies (every host above compresses itself, with
// brotli where the browser asks for it; `PRECOMPRESS=1` writes fresh ones for
// a host that serves them, such as nginx `brotli_static`), and the 6 GB of
// fetched Earth imagery under `assets/earth/` (its `CREDITS` file is kept),
// and `connectome/`, which needs its own API server.

import { createHash } from 'node:crypto';
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import zlib from 'node:zlib';
import { CARD_H, CARD_W, renderCards } from './site-cards.mjs';
import { buildChangelog, readVersion } from './site-changelog.mjs';
import { buildDocs } from './site-docs.mjs';
import {
  DEFAULT_IMAGE, fillContributors, markClips, readGallery, shortName, sitePage, tagPages, writeAliases, writeSitemap,
} from './site-seo.mjs';

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const web = path.join(repo, 'web');
const out = path.resolve(process.env.OUT || path.join(repo, 'site'));
const siteWeb = path.join(out, 'web');
const minify = process.env.MINIFY !== '0';
const precompress = process.env.PRECOMPRESS === '1';
const maxFileMb = Number(process.env.MAX_FILE_MB || 25);
const strict = process.env.STRICT === '1';
// '' or '/threers': one leading slash, no trailing one.
const base = (process.env.BASE || '').replace(/^\/*/, '/').replace(/\/+$/, '');
// The site's address, base included, for canonical and social-card URLs.
const siteUrl = (process.env.SITE_URL || `https://threers.dev${base}`).replace(/\/+$/, '');

if (!fs.existsSync(path.join(web, 'pkg', 'threers_bg.wasm'))) {
  console.error('web/pkg/threers_bg.wasm is missing: run `VARIANT=mini ./web/build.sh` (or full) first.');
  process.exit(1);
}

// --- copy ------------------------------------------------------------------

const skipDirs = new Set(['node_modules']);
// TypeScript sources and declarations, build scripts, old source maps and
// compressed copies, and the npm metadata wasm-bindgen writes beside its output.
const skipFile = (rel) =>
  /\.(sh|ts|map|br|gz)$/.test(rel) || path.basename(rel) === '.DS_Store'
  || /^(package(-lock)?\.json|tsconfig\.json|variant\.txt)$/.test(path.basename(rel))
  || /^pkg[^/]*\/(README\.md|\.gitignore)$/.test(rel);
function copyTree(src, dst, rel = '') {
  for (const ent of fs.readdirSync(src, { withFileTypes: true })) {
    const r = rel ? `${rel}/${ent.name}` : ent.name;
    if (ent.isDirectory()) {
      if (skipDirs.has(ent.name) && !rel) continue;
      // Served by its own API server (`crates/threers-connectome`), not a
      // CDN; and the Node tooling that builds and tests these pages.
      if (r === 'connectome' || r === 'scripts') continue;
      // Models and data from the site-media release (site-media.sh), fetched
      // on the Pages runner too. What the pages read goes in: the chip
      // floorplan's three tables and the package and die models (it draws
      // boxes without them), and the teardown's table, seven models and the
      // two board masks. The rest (materials, palette, narration timing) is
      // for the native examples and stays out of the site.
      if (r === 'workstation') {
        const pageFiles = [
          'data/floorplan.json', 'data/solids.json', 'data/wiring.json', 'data/explode.json',
          ...['chassis', 'thermal', 'power', 'io', 'board', 'ssd', 'package', 'die'].map((m) => `models/${m}.glb`),
          'textures/board_top.png', 'textures/board_bottom.png',
        ];
        for (const name of pageFiles) {
          const file = path.join(src, ent.name, name);
          if (!fs.existsSync(file)) continue;
          fs.mkdirSync(path.dirname(path.join(dst, r, name)), { recursive: true });
          fs.copyFileSync(file, path.join(dst, r, name));
        }
        continue;
      }
      if (r === 'assets/earth') {
        // Fetched imagery, not ours to ship; keep the attribution.
        const credits = path.join(src, ent.name, 'CREDITS');
        if (fs.existsSync(credits)) {
          fs.mkdirSync(path.join(dst, r), { recursive: true });
          fs.copyFileSync(credits, path.join(dst, r, 'CREDITS'));
        }
        continue;
      }
      copyTree(path.join(src, ent.name), dst, r);
    } else if (ent.isFile() && !skipFile(r) && r !== 'examples/video-export-test.html') {
      fs.mkdirSync(path.join(dst, rel), { recursive: true });
      fs.copyFileSync(path.join(src, ent.name), path.join(dst, r));
    }
  }
}
fs.rmSync(out, { recursive: true, force: true });
copyTree(web, siteWeb);

// The parity compare, linked from the gallery: what git tracks only, so the
// local `out/` renders, `node_modules` and certificates stay behind. Its
// three.js side comes from unpkg, its threers side from /web/.
// The harness's Node scripts (the server, the scene generators, the runners
// that drive a browser) stay behind too.
const nodeOnly = /\bfrom ['"](node:)?(fs|path|url|child_process|puppeteer)['"]|\brequire\(/;
const parityFiles = execFileSync('git', ['ls-files', '-z', 'tests/parity'], { cwd: repo, encoding: 'utf8' })
  .split('\0').filter((f) => f && !skipFile(f) && !/(^|\/)(node_modules|out)\/|\.mjs$/.test(f));
for (const f of parityFiles) {
  if (!fs.existsSync(path.join(repo, f))) continue;
  if (f.endsWith('.js') && nodeOnly.test(fs.readFileSync(path.join(repo, f), 'utf8'))) continue;
  fs.mkdirSync(path.join(out, path.dirname(f)), { recursive: true });
  fs.copyFileSync(path.join(repo, f), path.join(out, f));
}

const walk = (dir) =>
  fs.readdirSync(dir, { withFileTypes: true }).flatMap((e) =>
    e.isDirectory() ? walk(path.join(dir, e.name)) : [path.join(dir, e.name)]);
const textExt = /\.(js|mjs|html|css|json|svg|txt|md)$/;

// The sources the code panels fetch to show (`url: '/examples/controls_orbit.rs'`,
// `url: '/web/examples/controls-threers.ts'`), which the copy above leaves out.
for (const f of walk(siteWeb).filter((f) => /\.(js|html)$/.test(f))) {
  for (const m of fs.readFileSync(f, 'utf8').matchAll(/['"`]\/((?:web\/)?examples\/[\w./-]+\.(?:rs|ts))['"`]/g)) {
    const src = path.join(repo, m[1]);
    if (!fs.existsSync(src)) continue;
    fs.mkdirSync(path.join(out, path.dirname(m[1])), { recursive: true });
    fs.copyFileSync(src, path.join(out, m[1]));
  }
}

// --- layout ----------------------------------------------------------------------

// Relative, so it holds under any base path.
const redirect = (to, title) =>
  `<!doctype html><meta charset="utf-8"><title>${title}</title><meta name="robots" content="noindex">` +
  `<meta http-equiv="refresh" content="0; url=${to}"><a href="${to}">${title}</a>\n`;
fs.renameSync(path.join(siteWeb, 'index.html'), path.join(out, 'index.html'));
fs.mkdirSync(path.join(out, 'examples'), { recursive: true });
fs.renameSync(path.join(siteWeb, 'examples', 'index.html'), path.join(out, 'examples', 'index.html'));
// `"/web/"` → `"/"` and `"/web/examples/"` → `"/examples/"`: the two pages
// themselves, not anything inside their old directories.
const movedUrl = /(["'`=])\/web\/(examples\/)?(?=["'`#?])/g;
for (const f of walk(out).filter((f) => textExt.test(f))) {
  const s = fs.readFileSync(f, 'utf8');
  const t = s.replace(movedUrl, '$1/$2');
  if (t !== s) fs.writeFileSync(f, t);
}
fs.writeFileSync(path.join(siteWeb, 'index.html'), redirect('../', 'threers'));
fs.writeFileSync(path.join(siteWeb, 'examples', 'index.html'), redirect('../../examples/', 'threers examples'));

// --- docs and search -------------------------------------------------------------

// The pages name the site as https://threers.dev; a staging for elsewhere
// (a project site, a preview) names its own address instead.
if (siteUrl !== 'https://threers.dev') {
  for (const f of walk(out).filter((f) => f.endsWith('.html'))) {
    const s = fs.readFileSync(f, 'utf8');
    const t = s.replaceAll('https://threers.dev', siteUrl);
    if (t !== s) fs.writeFileSync(f, t);
  }
}
// The version the site shows (Cargo.toml's): in every `data-version` link and
// the landing page's structured data.
const version = readVersion(repo);
for (const f of walk(out).filter((f) => f.endsWith('.html'))) {
  const s = fs.readFileSync(f, 'utf8');
  const t = s.replace(/(data-version>)[^<]*(<)/g, `$1v${version}$2`)
    .replace(/("softwareVersion":\s*")[^"]*(")/, `$1${version}$2`);
  if (t !== s) fs.writeFileSync(f, t);
}
const page = ({ path: pagePath, ...rest }) => sitePage({ siteUrl, pagePath, current: 'docs', version, ...rest });
const { written: docs, broken: brokenAnchors } = await buildDocs({ repo, out, page });
const changelog = await buildChangelog({
  repo, out, siteUrl, page: (o) => page({ ...o, current: 'changelog' }),
});
// `/docs/materials.md` on the dev server (which serves the Markdown) is
// `/docs/materials.html` here.
const docLink = /(["'=])\/docs\/([\w-]+)\.md(?=[#"'])/g;
for (const f of walk(out).filter((f) => /\.(html|m?js)$/.test(f))) {
  const s = fs.readFileSync(f, 'utf8');
  const t = s.replace(docLink, (m, q, name) =>
    fs.existsSync(path.join(repo, 'docs', `${name}.md`)) ? `${q}/docs/${name}.html` : m);
  if (t !== s) fs.writeFileSync(f, t);
}
// The landing page's social card.
fs.mkdirSync(path.join(out, path.dirname(DEFAULT_IMAGE)), { recursive: true });
fs.copyFileSync(path.join(repo, DEFAULT_IMAGE), path.join(out, DEFAULT_IMAGE));

const cards = readGallery(fs.readFileSync(path.join(out, 'examples', 'index.html'), 'utf8'));
// 1200×630 preview pictures (CARDS=0 skips; without Chrome the thumbnails stand in).
const previews = process.env.CARDS === '0'
  ? { made: new Map(), reason: 'CARDS=0' }
  : await renderCards({ repo, out, cards, shortName });
// Video cards, for the clips web/scripts/site-media.sh fetched (none: pictures).
const clips = markClips({ out, cards, pages: [path.join(out, 'index.html'), path.join(out, 'examples', 'index.html')] });
const demos = tagPages({
  out, siteUrl, cards, htmlFiles: walk(out).filter((f) => f.endsWith('.html')),
  previews: previews.made, previewSize: [CARD_W, CARD_H], clips,
});
const aliases = writeAliases({ out, siteUrl, cards });
const contributors = process.env.CONTRIBUTORS === '0'
  ? { ok: false, reason: 'CONTRIBUTORS=0' }
  : await fillContributors({
    file: path.join(out, 'index.html'),
    repoSlug: process.env.GITHUB_REPOSITORY || 'eugenehp/threers',
    token: process.env.GITHUB_TOKEN,
    exclude: ['eugenehp'], // shown as the author
  });
// GitHub Pages serves this for any missing path, at any depth, so its links
// are root-absolute (and rebased below like every other page's).
fs.writeFileSync(path.join(out, '404.html'), sitePage({
  siteUrl, pagePath: '/404.html', title: 'Not found · threers', noindex: true, version,
  body: `<div class="wrap not-found">
    <h1>Nothing here</h1>
    <p class="lead">That page doesn't exist, or it moved when the site did. The demos are now under
      <a href="/examples/">/examples/</a>, and the guides under <a href="/docs/">/docs/</a>.</p>
    <p><a class="button primary" href="/">Home</a> <a class="button" href="/examples/">Live demos</a>
      <a class="button" href="/docs/">Docs</a></p>
</div>`,
}));
writeSitemap({
  out, siteUrl,
  paths: ['/', '/examples/', '/web/playground/', ...docs.map((d) => d.path), ...changelog, ...demos, '/tests/parity/'],
});

// --- hashed wasm -------------------------------------------------------------

const renames = []; // [old basename, new basename, site path]
for (const f of walk(siteWeb).filter((f) => f.endsWith('_bg.wasm'))) {
  const hash = createHash('sha256').update(fs.readFileSync(f)).digest('hex').slice(0, 10);
  const name = path.basename(f);
  const hashed = name.replace(/\.wasm$/, `.${hash}.wasm`);
  fs.renameSync(f, path.join(path.dirname(f), hashed));
  renames.push([name, hashed, path.join(path.dirname(f), hashed)]);
}
// Every textual reference, quoted or in a path: `'threers_bg.wasm'`,
// `/web/pkg/threers_bg.wasm`, `new URL('../pkg/threers_bg.wasm', …)`.
for (const f of walk(out).filter((f) => textExt.test(f))) {
  let s = fs.readFileSync(f, 'utf8');
  let t = s;
  for (const [name, hashed] of renames) {
    t = t.replace(new RegExp(`(^|[^A-Za-z0-9_.-])${name.replace(/\./g, '\\.')}(?![A-Za-z0-9_.])`, 'g'), `$1${hashed}`);
  }
  if (t !== s) fs.writeFileSync(f, t);
}

// --- preload hints -------------------------------------------------------------

const main = renames.find(([name, , p]) => name === 'threers_bg.wasm' && p.includes(`${path.sep}pkg${path.sep}`));
const usesShim = (html, dir) => {
  if (/threejs-shim\.js|pkg\/threers\.js/.test(html)) return true;
  // A page whose own module script imports the shim.
  for (const m of html.matchAll(/<script[^>]+src=["']([^"']+\.js)["']/g)) {
    const src = m[1].startsWith('/') ? path.join(out, m[1]) : path.join(dir, m[1]);
    if (fs.existsSync(src) && /threejs-shim\.js|pkg\/threers\.js/.test(fs.readFileSync(src, 'utf8'))) return true;
  }
  return false;
};
// A page that draws in a worker (web/demo-host.js): whether it calls runDemo
// (itself, or from a module script of its own), and whether what the worker
// runs loads threers' own wasm. The Rust apps run their own wasm (pkg-<app>),
// which a preload of threers' would only make them download for nothing.
const SHIM = /threejs-shim\.js|pkg\/threers\.js/;
const local = (spec, dir) => (spec.startsWith('/') ? path.join(out, spec) : path.join(dir, spec));
const read = (f) => (fs.existsSync(f) ? fs.readFileSync(f, 'utf8') : '');
// The module, or one it imports (two deep), loads the shim or the glue.
const loadsShim = (f, depth = 0) => {
  const text = read(f);
  if (SHIM.test(text)) return true;
  if (depth >= 2) return false;
  return [...text.matchAll(/(?:from|import)\s*\(?\s*['"](\.{1,2}\/[^'"]+\.js|\/web\/[^'"]+\.js)['"]/g)]
    .some((m) => !/demo-host\.js$/.test(m[1]) && loadsShim(local(m[1], path.dirname(f)), depth + 1));
};
const workerPage = (html, dir) => {
  const sources = [[html, dir]];
  for (const m of html.matchAll(/<script[^>]+src=["']([^"']+\.js)["']/g)) {
    const f = local(m[1], dir);
    sources.push([read(f), path.dirname(f)]);
  }
  let found = false, shim = false;
  for (const [text, at] of sources) {
    if (!/runDemo\(/.test(text)) continue;
    found = true;
    for (const m of text.matchAll(/runDemo\(\s*new URL\(\s*['"]([^'"]+)['"]/g)) {
      if (loadsShim(local(m[1], at))) shim = true;
    }
  }
  return found ? { shim } : null;
};
let preloaded = 0;
if (main) {
  const wasmUrl = '/' + path.relative(out, main[2]).split(path.sep).join('/');
  const hints = [
    '<link rel="modulepreload" href="/web/threejs-shim.js">',
    '<link rel="modulepreload" href="/web/pkg/threers.js">',
    `<link rel="preload" href="${wasmUrl}" as="fetch" type="application/wasm" crossorigin>`,
  ].join('\n    ');
  // A page whose example draws in a worker (web/demo-host.js): the page needs
  // only demo-host.js; the wasm's preload fills the HTTP cache, where the
  // worker's fetch finds it (a page's preload cache is its own), and the
  // shim, not preloaded, is not parsed on the page for nothing.
  const workerHints = (shim) => [
    '<link rel="modulepreload" href="/web/demo-host.js">',
    ...(shim ? [`<link rel="preload" href="${wasmUrl}" as="fetch" type="application/wasm" crossorigin>`] : []),
  ].join('\n    ');
  for (const f of walk(out).filter((f) => f.endsWith('.html'))) {
    const html = fs.readFileSync(f, 'utf8');
    if (html.includes('rel="preload"')) continue;
    const inWorker = workerPage(html, path.dirname(f));
    if (!inWorker && !usesShim(html, path.dirname(f))) continue;
    // After `<meta charset>` when there is one (it has to come first), else
    // straight after `<head>`.
    const charset = html.search(/<meta[^>]+charset[^>]*>/i);
    const at = charset >= 0 ? charset : html.search(/<head[^>]*>/i);
    if (at < 0) continue;
    const end = html.indexOf('>', at) + 1;
    fs.writeFileSync(f, `${html.slice(0, end)}\n    ${inWorker ? workerHints(inWorker.shim) : hints}${html.slice(end)}`);
    preloaded++;
  }
}

// --- base path -------------------------------------------------------------------

// A root-absolute URL into the site: after a quote, `(` (CSS `url(…)`) or `=`
// (an unquoted attribute), so `./web/build.sh` in prose and `https://…/web/`
// are left alone.
const rootUrl = /(["'`(=])\/(web|tests|examples|docs|pagefind)\//g;
let rebased = 0;
if (base) {
  for (const f of walk(out).filter((f) => textExt.test(f))) {
    const s = fs.readFileSync(f, 'utf8');
    const t = s.replace(rootUrl, `$1${base}/$2/`);
    // and the landing page's own link, `href="/"`.
    const u = t.replace(/(href=["'])\/(?=["'#?])/g, `$1${base}/`);
    if (u !== s) { fs.writeFileSync(f, u); rebased++; }
  }
}

// --- link check ------------------------------------------------------------------

// Literal URLs only: a template's `${…}` part cannot be resolved here.
const linkUrl = new RegExp(`["'\`(=]${base.replace(/\//g, '\\/')}\\/((?:web|tests|examples|docs)\\/[^"'\`)\\s?#$]*)["'\`)?#]`, 'g');
const missing = new Map(); // target → pages naming it
for (const f of walk(out).filter((f) => /\.(html|m?js|css)$/.test(f))) {
  for (const m of fs.readFileSync(f, 'utf8').matchAll(linkUrl)) {
    let target = path.join(out, m[1]);
    if (m[1].endsWith('/')) target = path.join(target, 'index.html');
    if (fs.existsSync(target)) continue;
    const from = path.relative(out, f);
    if (!missing.has(m[1])) missing.set(m[1], new Set());
    missing.get(m[1]).add(from);
  }
}

// --- minify --------------------------------------------------------------------

let minified = 0;
if (minify) {
  const files = walk(siteWeb).filter((f) => /\.m?js$/.test(f));
  try {
    // One esbuild run over every file, in place, each transformed on its own
    // (no bundling): imports, exports and `import.meta.url` are untouched.
    execFileSync('npx', ['--yes', 'esbuild@0.24.2', ...files, '--minify', '--sourcemap',
      '--legal-comments=eof', `--outdir=${siteWeb}`, `--outbase=${siteWeb}`, '--allow-overwrite',
      '--log-level=warning'], { stdio: 'inherit' });
    minified = files.length;
  } catch {
    console.warn('    (esbuild unavailable — JS left unminified; MINIFY=0 silences this)');
  }
}

// --- search --------------------------------------------------------------------

// Pagefind indexes the pages marked `data-pagefind-body` (the docs, the
// gallery, the landing page) into /pagefind/, which web/landing/docs-search.js
// loads. `SEARCH=0` skips it; without it the docs simply have no search box.
let searchIndexed = false;
if (process.env.SEARCH !== '0') {
  try {
    execFileSync('npx', ['--yes', 'pagefind@1.6.0', '--site', out, '--output-subdir', 'pagefind', '--silent'],
      { stdio: 'inherit' });
    searchIndexed = true;
  } catch {
    console.warn('    (pagefind unavailable — the docs have no search; SEARCH=0 silences this)');
  }
}

// --- headers -------------------------------------------------------------------

const immutable = 'public, max-age=31536000, immutable';
const revalidate = 'public, max-age=0, must-revalidate';
fs.writeFileSync(path.join(out, 'vercel.json'), JSON.stringify({
  $schema: 'https://openapi.vercel.sh/vercel.json',
  // Every wasm here is content-hashed, so any of them can be kept forever.
  headers: [
    { source: '/(.*)\\.wasm', headers: [
      { key: 'Content-Type', value: 'application/wasm' },
      { key: 'Cache-Control', value: immutable },
    ] },
    { source: '/(.*)\\.(js|mjs|css|html|json|map)', headers: [
      { key: 'Cache-Control', value: revalidate },
    ] },
    { source: '/(.*)', headers: [{ key: 'X-Content-Type-Options', value: 'nosniff' }] },
  ],
}, null, 2) + '\n');
fs.writeFileSync(path.join(out, '_headers'), `# Netlify and Cloudflare Pages. Every wasm here is content-hashed.
/*.wasm
  Content-Type: application/wasm
  Cache-Control: ${immutable}
/*.js
  Cache-Control: ${revalidate}
/*.html
  Cache-Control: ${revalidate}
/*
  X-Content-Type-Options: nosniff
`);
fs.writeFileSync(path.join(out, '.nojekyll'), '');

// --- precompress -----------------------------------------------------------------

if (precompress) {
  for (const f of walk(siteWeb).filter((f) => /\.(wasm|m?js|css|html|json|svg)$/.test(f))) {
    const buf = fs.readFileSync(f);
    if (buf.length < 1024) continue;
    fs.writeFileSync(`${f}.br`, zlib.brotliCompressSync(buf, {
      params: { [zlib.constants.BROTLI_PARAM_QUALITY]: 11, [zlib.constants.BROTLI_PARAM_SIZE_HINT]: buf.length },
    }));
    fs.writeFileSync(`${f}.gz`, zlib.gzipSync(buf, { level: 9 }));
  }
}

// --- report ----------------------------------------------------------------------

const all = walk(out).map((f) => ({ f: path.relative(out, f), n: fs.statSync(f).size }));
const total = all.reduce((a, b) => a + b.n, 0);
const mb = (n) => (n / 1048576).toFixed(2);
const brOf = (f) => zlib.brotliCompressSync(fs.readFileSync(path.join(out, f)), {
  params: { [zlib.constants.BROTLI_PARAM_QUALITY]: 9 },
}).length;
console.log(`==> site staged in ${path.relative(repo, out) || out}`);
console.log(`    ${renames.length} wasm hashed, ${minified} JS minified, ${preloaded} pages preloaded, ${all.length} files, ${mb(total)} MB`);
if (base) console.log(`    base ${base}: ${rebased} files rebased`);
console.log(`    search index: ${searchIndexed ? 'built' : 'none'}; preview pictures: ${previews.made.size || `none (${previews.reason})`}; video cards: ${clips.size}`);
if (brokenAnchors.length) {
  const log = strict ? console.error : console.warn;
  log(`    ${brokenAnchors.length} links to a heading no guide has${strict ? '' : ' (STRICT=1 fails on these)'}:`);
  for (const { from, href } of brokenAnchors) log(`      ${from}: ${href}`);
}
console.log(`    v${version}: ${changelog.length} changelog pages and a feed`);
console.log(`    ${siteUrl}: ${docs.length} docs pages, ${demos.length} demos tagged, ${aliases.length} short addresses, ` +
  (contributors.ok ? `${contributors.count} contributors` : `contributors left as a link (${contributors.reason})`));
for (const { f, n } of all.filter((x) => !/\.(br|gz|map)$/.test(x.f)).sort((a, b) => b.n - a.n).slice(0, 6)) {
  console.log(`    ${mb(n).padStart(7)} MB  ${f}  (≈${mb(brOf(f))} MB brotli)`);
}
if (missing.size) {
  const log = strict ? console.error : console.warn;
  log(`    ${missing.size} linked files missing${strict ? '' : ' (STRICT=1 fails on these)'}:`);
  for (const [target, from] of [...missing].sort()) {
    const pages = [...from];
    log(`      /${target}  ← ${pages.slice(0, 2).join(', ')}${pages.length > 2 ? ` and ${pages.length - 2} more` : ''}`);
  }
}
const over = all.filter(({ n }) => n > maxFileMb * 1048576);
if (over.length) {
  for (const { f, n } of over) console.error(`    ${f}: ${mb(n)} MB, over the ${maxFileMb} MB per-file limit`);
}
if (over.length || (strict && (missing.size || brokenAnchors.length))) process.exit(1);
