// What the staged site tells search engines and link previews, for
// web/scripts/stage-site.mjs: the chrome of the pages the staging writes
// (docs, 404), each demo's description and social card from its gallery card,
// short addresses for the demos (/examples/jelly/), the contributors on the
// landing page, sitemap.xml and robots.txt.

import fs from 'node:fs';
import path from 'node:path';

const escape = (s) => String(s).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');
const text = (html) => html.replace(/<[^>]+>/g, '').replace(/\s+/g, ' ').trim()
  .replace(/&lt;/g, '<').replace(/&gt;/g, '>').replace(/&quot;/g, '"').replace(/&#39;/g, '\'').replace(/&amp;/g, '&');

export const DEFAULT_IMAGE = '/docs/images/dart_frog.jpg';

/**
 * Social and search tags for a page at `pagePath` (no base), as HTML. `skip`
 * names tags the page has already: 'description', 'canonical'.
 */
export function headTags({ siteUrl, pagePath, title, description, image = DEFAULT_IMAGE, imageSize, video, type = 'website', skip = [] }) {
  const url = siteUrl + pagePath;
  const img = image && (/^https?:/.test(image) ? image : siteUrl + image);
  return [
    description && !skip.includes('description') && `<meta name="description" content="${escape(description)}">`,
    !skip.includes('canonical') && `<link rel="canonical" href="${escape(url)}">`,
    '<meta property="og:site_name" content="threers">',
    `<meta property="og:type" content="${type}">`,
    `<meta property="og:title" content="${escape(title)}">`,
    description && `<meta property="og:description" content="${escape(description)}">`,
    `<meta property="og:url" content="${escape(url)}">`,
    img && `<meta property="og:image" content="${escape(img)}">`,
    img && imageSize && `<meta property="og:image:width" content="${imageSize[0]}">`,
    img && imageSize && `<meta property="og:image:height" content="${imageSize[1]}">`,
    video && `<meta property="og:video" content="${escape(siteUrl + video)}">`,
    video && `<meta property="og:video:secure_url" content="${escape(siteUrl + video)}">`,
    video && '<meta property="og:video:type" content="video/mp4">',
    video && '<meta property="og:video:width" content="640">',
    video && '<meta property="og:video:height" content="400">',
    `<meta name="twitter:card" content="${img ? 'summary_large_image' : 'summary'}">`,
    `<meta name="twitter:title" content="${escape(title)}">`,
    description && `<meta name="twitter:description" content="${escape(description)}">`,
    img && `<meta name="twitter:image" content="${escape(img)}">`,
  ].filter(Boolean).join('\n    ');
}

/** A whole page in the site's chrome: what the docs and the 404 page are. */
export function sitePage({ siteUrl, pagePath, title, description, image, body, noindex = false, current = '', version = '' }) {
  const nav = (href, label, key, cls = '') =>
    `<a${cls ? ` class="${cls}"` : ''} href="${href}"${key && current === key ? ' aria-current="page"' : ''}>${label}</a>`;
  return `<!DOCTYPE html>
<html lang="en">
<head>
    <meta charset="UTF-8">
    <meta name="viewport" content="width=device-width, initial-scale=1">
    <title>${escape(title)}</title>
    ${noindex ? '<meta name="robots" content="noindex">' : headTags({ siteUrl, pagePath, title, description, image })}
    <meta name="theme-color" content="#0e1116" media="(prefers-color-scheme: dark)">
    <meta name="theme-color" content="#ffffff" media="(prefers-color-scheme: light)">
    <link rel="icon" href="/web/landing/favicon.svg" type="image/svg+xml">
    <script src="/web/landing/theme.js"></script>
    <link rel="stylesheet" href="/web/landing/site.css">
</head>
<body>
    <a class="skip" href="#main">Skip to content</a>
    <header class="site-header">
        <div class="wrap">
            <a class="brand" href="/"><img src="/web/landing/favicon.svg" alt="" width="22" height="22">threers</a>
            <nav aria-label="Site">
                ${nav('/examples/', 'Examples', 'examples')}
                ${nav('/docs/', 'Docs', 'docs')}
                ${nav('/changelog/', 'Changelog', 'changelog')}
                ${nav('/web/playground/', 'Playground', 'playground', 'wide')}
                ${nav('https://docs.rs/threers', 'API', '', 'wide')}
                ${nav('https://github.com/eugenehp/threers', 'GitHub', '')}
                <button class="theme-btn" id="theme-btn" type="button">◑ system</button>
            </nav>
        </div>
    </header>
    <main id="main">
${body}
    </main>
    <footer class="site-footer">
        <div class="wrap">
            <span>threers <a href="/changelog/" data-version>${version ? `v${escape(version)}` : ''}</a> · MIT AND Apache-2.0 · © Eugene Hauptmann and contributors</span>
            <nav aria-label="Footer">
                <a href="/">Home</a>
                <a href="/examples/">Examples</a>
                <a href="/docs/">Docs</a>
                <a href="/changelog/">Changelog</a>
                <a href="https://github.com/eugenehp/threers">Source</a>
            </nav>
        </div>
    </footer>
    <script type="module">
        import { highlightAll } from '/web/landing/highlight.js';
        highlightAll();
    </script>
</body>
</html>
`;
}

/**
 * The gallery's cards: href → { title, description, thumb, gpu }. `gpu` is what
 * the card's badges say the demo needs: 'webgl2' (runs without WebGPU), 'none'
 * (no GPU, or three.js's own WebGL) or 'webgpu'.
 */
export function readGallery(html) {
  const cards = new Map();
  for (const m of html.matchAll(/<a class="card" href="([^"]+)">([\s\S]*?)<\/a>/g)) {
    const [, href, inner] = m;
    const title = text(inner.match(/<strong>([\s\S]*?)<\/strong>/)?.[1] || '');
    const description = text(inner.match(/<strong>[\s\S]*?<\/strong>\s*<span>([\s\S]*?)<\/span>/)?.[1] || '');
    const thumb = inner.match(/<img src="([^"]+)"/)?.[1];
    const badges = [...inner.matchAll(/<span class="badge">([^<]+)<\/span>/g)].map((b) => b[1].toLowerCase());
    const gpu = badges.includes('webgl2') ? 'webgl2'
      : badges.some((b) => b === 'no gpu' || b === 'three.js') ? 'none' : 'webgpu';
    cards.set(href, { title, description, thumb, gpu });
  }
  return cards;
}

/** The site path a staged file is served at: `/web/fem/` for its index.html. */
export const sitePath = (out, file) => {
  const rel = '/' + path.relative(out, file).split(path.sep).join('/');
  return rel.endsWith('/index.html') ? rel.slice(0, -'index.html'.length) : rel;
};

/**
 * Give each demo page the description, canonical address and social card its
 * gallery card implies, where it has none of its own, and web/landing/
 * demo-chrome.js (the way back to the gallery, and the WebGPU notice); and
 * every page an icon.
 * Returns the demo pages found, for the sitemap.
 */
export function tagPages({ out, siteUrl, cards, htmlFiles, previews = new Map(), previewSize, clips = new Map() }) {
  const demos = [];
  for (const f of htmlFiles) {
    let html = fs.readFileSync(f, 'utf8');
    if (!/<\/head>/i.test(html)) continue;
    const at = sitePath(out, f);
    const card = cards.get(at);
    const add = [];
    let changed = false;
    if (card && !/<meta[^>]+property=["']og:title["']/i.test(html)) {
      demos.push(at);
      const skip = [];
      if (/<meta[^>]+name=["']description["']/i.test(html)) skip.push('description');
      if (/<link[^>]+rel=["']canonical["']/i.test(html)) skip.push('canonical');
      add.push(headTags({
        siteUrl, pagePath: at, title: `${card.title} · threers demo`,
        description: card.description, skip,
        image: previews.get(at) || card.thumb,
        imageSize: previews.has(at) ? previewSize : [480, 300],
        video: clips.get(at),
      }));
    } else if (card) {
      demos.push(at);
    }
    if (card && /<\/body>/i.test(html)) {
      html = html.replace(/<\/body>(?![\s\S]*<\/body>)/i,
        `<script type="module" src="/web/landing/demo-chrome.js" data-gpu="${card.gpu}"></script>\n</body>`);
      changed = true;
    }
    if (!/<link[^>]+rel=["'](shortcut )?icon["']/i.test(html)) {
      add.push('<link rel="icon" href="/web/landing/favicon.svg" type="image/svg+xml">');
    }
    if (!add.length && !changed) continue;
    if (add.length) html = html.replace(/<\/head>/i, `    ${add.join('\n    ')}\n</head>`);
    fs.writeFileSync(f, html);
  }
  return demos;
}

/**
 * The video cards: href → its clip's site path, for every card whose clip is
 * in <out>/web/examples/clips/ (named as its thumbnail is); and `data-clip` on
 * those cards wherever they appear in `pages` (the gallery, the landing page).
 */
export function markClips({ out, cards, pages }) {
  const clips = new Map();
  for (const [href, card] of cards) {
    const name = card.thumb && path.basename(card.thumb).replace(/\.\w+$/, '');
    const clip = name && `/web/examples/clips/${name}.mp4`;
    if (clip && fs.existsSync(path.join(out, clip))) clips.set(href, clip);
  }
  for (const f of pages) {
    const html = fs.readFileSync(f, 'utf8');
    const marked = html.replace(/<a class="card" href="([^"]+)"/g, (m, href) =>
      clips.has(href) ? `${m} data-clip="${clips.get(href)}"` : m);
    if (marked !== html) fs.writeFileSync(f, marked);
  }
  return clips;
}

/** A demo's short name: /web/examples/jelly.html → jelly, /web/fem/ → fem. */
export const shortName = (href) => href.replace(/^\/web\//, '').replace(/^examples\//, '')
  .replace(/\/$/, '').replace(/\.html$/, '').replace(/\//g, '-');

/**
 * /examples/<name>/ for every demo: a page that forwards to it, query and
 * hash kept, and tells search engines the demo's own address is the one.
 */
export function writeAliases({ out, siteUrl, cards }) {
  const written = [];
  for (const href of cards.keys()) {
    const name = shortName(href);
    const dir = path.join(out, 'examples', name);
    // A real page there wins.
    if (fs.existsSync(path.join(dir, 'index.html'))) continue;
    // Relative, so it holds under any base path: from /examples/<name>/.
    const to = `../..${href}`;
    fs.mkdirSync(dir, { recursive: true });
    fs.writeFileSync(path.join(dir, 'index.html'), `<!doctype html><meta charset="utf-8">
<title>${escape(cards.get(href).title)} · threers</title>
<meta name="robots" content="noindex">
<link rel="canonical" href="${escape(siteUrl + href)}">
<meta http-equiv="refresh" content="0; url=${to}">
<script>location.replace(${JSON.stringify(to)} + location.search + location.hash)</script>
<a href="${to}">${escape(cards.get(href).title)}</a>
`);
    written.push(`/examples/${name}/`);
  }
  return written;
}

/**
 * The contributors, from GitHub's API, into the landing page's
 * `<!-- contributors -->…<!-- /contributors -->` (people already shown as
 * authors are left out). On any failure, offline or rate-limited, the page
 * keeps its link to GitHub's own list.
 */
export async function fillContributors({ file, repoSlug, token, exclude = [] }) {
  let people;
  try {
    const res = await fetch(`https://api.github.com/repos/${repoSlug}/contributors?per_page=100`, {
      headers: { Accept: 'application/vnd.github+json', ...(token ? { Authorization: `Bearer ${token}` } : {}) },
      signal: AbortSignal.timeout(10000),
    });
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    people = (await res.json()).filter((p) => p.type === 'User' && !/\[bot\]$/.test(p.login) && !exclude.includes(p.login));
  } catch (e) {
    return { ok: false, reason: String(e.message || e) };
  }
  if (!people.length) return { ok: true, count: 0 };
  const html = fs.readFileSync(file, 'utf8');
  const list = people.map((p) => `<a class="person" href="${escape(p.html_url)}">
                        <img src="${escape(p.avatar_url)}&amp;s=72" alt="" width="36" height="36" loading="lazy">
                        <span>${escape(p.login)}<small>${p.contributions} commit${p.contributions === 1 ? '' : 's'}</small></span>
                    </a>`).join('\n                    ');
  const filled = html.replace(/<!-- contributors -->[\s\S]*?<!-- \/contributors -->/,
    `${list}\n                    <a href="https://github.com/${repoSlug}/graphs/contributors">All contributors on GitHub →</a>`);
  fs.writeFileSync(file, filled);
  return { ok: true, count: people.length };
}

export function writeSitemap({ out, siteUrl, paths }) {
  const base = new URL(siteUrl).pathname.replace(/\/$/, '');
  const urls = [...new Set(paths)].map((p) => `  <url><loc>${escape(siteUrl + p)}</loc></url>`).join('\n');
  fs.writeFileSync(path.join(out, 'sitemap.xml'),
    `<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">\n${urls}\n</urlset>\n`);
  fs.writeFileSync(path.join(out, 'robots.txt'),
    // The short addresses only forward to the demos the sitemap lists.
    `User-agent: *\nAllow: /\nDisallow: ${base}/examples/*/\n\nSitemap: ${siteUrl}/sitemap.xml\n`);
}
