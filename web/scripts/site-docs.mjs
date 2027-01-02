// docs/*.md as pages of the site, for web/scripts/stage-site.mjs: /docs/ an
// index in groups, /docs/<name>.html each guide, with the site's header, a
// sidebar of every guide, code highlighted as on the landing page, and the
// pictures they show copied beside them. Links between guides stay on the
// site; links into the rest of the repository go to GitHub.
//
// Markdown by marked, fetched once into web/node_modules/.cache (as the
// staging fetches esbuild), so the repository carries no dependency for it.

import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { pathToFileURL } from 'node:url';

const MARKED = '18.4.2';
const GITHUB = 'https://github.com/eugenehp/threers';

// The index's groups, in order; a guide not named here goes under "More".
export const GROUPS = [
  ['Start here', 'Install, the shape of the engine, and how it measures up to three.js.',
    ['getting-started', 'vs-threejs', 'architecture', 'features', 'parity', 'examples', 'bindings']],
  ['Rendering', 'Materials, light, path tracing and the backends.',
    ['materials', 'path-tracing', 'splats', 'planets', 'fx', 'time-smear', 'texture-formats', 'webgl', 'headless-render']],
  ['Simulation', 'Particles, soft and rigid bodies, fluids and engineering analysis.',
    ['particles', 'softbody', 'cloth', 'fluid', 'physics', 'pool', 'fem']],
  ['Geometry and CAD', 'Procedural geometry, distance fields, booleans and fabrication.',
    ['geometry_nodes', 'sdf', 'mesh-bvh-csg', 'openscad', 'lattices', 'kirigami']],
  ['Media and data', 'Video and audio codecs, interchange formats, colour and maps.',
    ['codecs', 'codec-benchmark', 'usd', 'gltf', 'draco', 'ktx2', 'alembic', 'captions', 'svg', 'colors', 'marks', 'rlx']],
  ['Animation and interaction', 'Animation, cameras, controls and input.',
    ['animation', 'camera-animation', 'controls', 'scroll-video', 'virtual-keyboard']],
  ['Platforms and apps', 'The web, native apps, Apple platforms, Android, XR and games.',
    ['web', 'deploying', 'windows', 'embedding', 'apple-platforms', 'android', 'xr', 'ecs', 'ecs-tutorial']],
  ['Project', 'Releases, and plans for work in progress.',
    ['releasing', 'brep-nurbs-plan', 'brep-boolean-v2-plan', 'openscad-plan']],
];

export async function loadMarked(repo) {
  const dir = path.join(repo, 'web', 'node_modules', '.cache', 'stage-site-marked');
  const entry = path.join(dir, 'node_modules', 'marked', 'lib', 'marked.esm.js');
  const have = path.join(dir, 'node_modules', 'marked', 'package.json');
  if (!fs.existsSync(have) || JSON.parse(fs.readFileSync(have, 'utf8')).version !== MARKED) {
    fs.mkdirSync(dir, { recursive: true });
    execFileSync('npm', ['install', '--no-save', '--no-package-lock', '--no-audit', '--no-fund',
      '--prefix', dir, `marked@${MARKED}`], { stdio: 'inherit' });
  }
  return import(pathToFileURL(entry).href);
}

const escape = (s) => String(s).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');
const stripTags = (s) => s.replace(/<[^>]+>/g, '').replace(/&lt;/g, '<').replace(/&gt;/g, '>')
  .replace(/&quot;/g, '"').replace(/&#39;/g, '\'').replace(/&amp;/g, '&');

/**
 * A table whose header row is empty (`| | |`, a two-column list of names and
 * what they are) has its first column as the row headers instead, so each
 * cell has a header to be read with.
 */
function rowHeaders(html) {
  return html.replace(/<table>\s*<thead>\s*<tr>((?:\s*<th[^>]*>\s*<\/th>)+)\s*<\/tr>\s*<\/thead>([\s\S]*?)<\/table>/g,
    (m, heads, rest) => `<table>${rest.replace(/<tr>\s*<td([^>]*)>([\s\S]*?)<\/td>/g, '<tr><th scope="row"$1>$2</th>')}</table>`);
}

/** GitHub's heading anchors: lower case, punctuation dropped, spaces to dashes. */
function slugger() {
  const seen = new Map();
  return (text) => {
    let s = text.toLowerCase().trim().replace(/[^\p{L}\p{N}\s_-]/gu, '').replace(/\s/g, '-');
    const n = seen.get(s) || 0;
    seen.set(s, n + 1);
    return n ? `${s}-${n}` : s;
  };
}

/**
 * Write <out>/docs/. `page(opts)` wraps a body in the site's chrome (from
 * site-seo.mjs, so the header is the same as everywhere else). Returns the
 * pages written (site paths, titles, summaries) and the links to a heading
 * that no page has (`broken`: { from, href }).
 */
export async function buildDocs({ repo, out, page }) {
  const { Marked } = await loadMarked(repo);
  const docsDir = path.join(repo, 'docs');
  const names = fs.readdirSync(docsDir).filter((f) => f.endsWith('.md')).map((f) => f.slice(0, -3)).sort();
  const outDir = path.join(out, 'docs');
  fs.mkdirSync(outDir, { recursive: true });

  // First pass: every guide's title and summary, for the sidebar and index.
  const meta = new Map();
  for (const name of names) {
    const md = fs.readFileSync(path.join(docsDir, `${name}.md`), 'utf8');
    const title = (md.match(/^#\s+(.+)$/m)?.[1] || name).replace(/`/g, '').trim();
    // The first paragraph that isn't the "Part of the threers documentation" line.
    const blocks = md.replace(/```[\s\S]*?```/g, '').split(/\n\s*\n/).map((p) => p.trim())
      .filter((p) => p && !/^Part of the \[threers\]/.test(p));
    // A paragraph; failing that, the first list's items.
    const para = blocks.find((p) => !/^[#|<!>\-*]/.test(p) && !/^\d+\./.test(p))
      ?? (blocks.find((p) => /^[-*] /.test(p)) || '').split('\n').map((l) => l.replace(/^[-*]\s+/, '')).join('; ');
    let summary = (para || '').replace(/\s+/g, ' ')
      .replace(/!\[[^\]]*\]\([^)]*\)/g, '').replace(/\[([^\]]+)\]\([^)]*\)/g, '$1')
      .replace(/[*_`]/g, '').trim().replace(/:$/, '.');
    if (summary.length > 158) summary = summary.slice(0, 155).replace(/\s+\S*$/, '') + '…';
    meta.set(name, { title, summary });
  }

  const grouped = GROUPS.map(([title, blurb, list]) => [title, blurb, list.filter((n) => meta.has(n))]);
  const listed = new Set(grouped.flatMap(([, , l]) => l));
  const rest = names.filter((n) => !listed.has(n));
  if (rest.length) grouped.push(['More', '', rest]);

  const sidebar = (current) => grouped.map(([title, , list]) =>
    `<h3>${escape(title)}</h3><ul>${list.map((n) =>
      `<li><a href="${n}.html"${n === current ? ' aria-current="page"' : ''}>${escape(meta.get(n).title)}</a></li>`).join('')}</ul>`).join('\n');

  // Reading order, for previous and next.
  const order = grouped.flatMap(([, , l]) => l);
  const images = new Set();
  const written = [];
  const ids = new Map(); // guide → its heading ids
  const anchors = []; // { from, page, anchor, href }
  for (const name of names) {
    const md = fs.readFileSync(path.join(docsDir, `${name}.md`), 'utf8');
    const slug = slugger();
    const headings = [];
    ids.set(name, new Set());
    const noteAnchor = (url) => {
      const m = url.match(/^(?:([\w-]+)\.html)?#(.+)$/);
      if (m) anchors.push({ from: name, page: m[1] || name, anchor: decodeURIComponent(m[2]), href: url });
    };
    const marked = new Marked({ gfm: true });
    // Many guides have several `#` headings; the page has one title, so the
    // later ones become sections.
    let titled = false;
    const resolve = (href) => {
      if (!href || /^([a-z]+:|#|\/\/)/i.test(href)) return href;
      const [p, hash = ''] = href.split('#');
      const anchor = hash ? `#${hash}` : '';
      const target = path.posix.normalize(path.posix.join('docs', p));
      if (target.startsWith('docs/') && target.endsWith('.md') && meta.has(target.slice(5, -3)) && !target.slice(5).includes('/')) {
        return `${target.slice(5, -3)}.html${anchor}`;
      }
      if (target === 'docs' || target === 'docs/') return `./${anchor}`;
      if (target.startsWith('docs/images/')) {
        images.add(target);
        return target.slice(5) + anchor;
      }
      if (target.startsWith('../')) return href; // outside the repo: leave it
      const full = path.join(repo, target);
      const kind = fs.existsSync(full) && fs.statSync(full).isDirectory() ? 'tree' : 'blob';
      return `${GITHUB}/${kind}/main/${target}${anchor}`;
    };
    marked.use({
      renderer: {
        heading({ tokens, depth }) {
          if (depth === 1) {
            if (titled) depth = 2;
            titled = true;
          }
          const html = this.parser.parseInline(tokens);
          const id = slug(stripTags(html));
          ids.get(name).add(id);
          headings.push({ depth, id, text: stripTags(html).trim() });
          return `<h${depth} id="${id}"><a class="anchor" href="#${id}" aria-hidden="true" tabindex="-1">#</a>${html}</h${depth}>\n`;
        },
        link({ href, title, tokens }) {
          const text = this.parser.parseInline(tokens);
          const url = resolve(href);
          noteAnchor(url);
          const external = /^https?:/.test(url) && !url.startsWith(GITHUB);
          return `<a href="${escape(url)}"${title ? ` title="${escape(title)}"` : ''}${external ? ' rel="noopener"' : ''}>${text}</a>`;
        },
        image({ href, title, text }) {
          return `<img src="${escape(resolve(href))}" alt="${escape(text)}"${title ? ` title="${escape(title)}"` : ''} loading="lazy">`;
        },
        html({ text }) {
          // Raw HTML in a guide: its src and href resolved the same way.
          // Raw HTML can carry ids of its own (`<a id="…">`).
          for (const m of text.matchAll(/\b(?:id|name)="([^"]+)"/g)) ids.get(name).add(m[1]);
          return text.replace(/\b(src|href)="([^"]+)"/g, (m, attr, url) => {
            const resolved = resolve(url);
            if (attr === 'href') noteAnchor(resolved);
            return `${attr}="${escape(resolved)}"`;
          });
        },
      },
    });
    // The "Part of the threers documentation" line is the site's header here.
    const body = rowHeaders(marked.parse(md.replace(/^Part of the \[threers\]\([^)]*\) documentation\.\s*$/m, '')));
    const { title, summary } = meta.get(name);
    const firstImage = body.match(/<img src="(images\/[^"]+)"/)?.[1];
    // "On this page", for a guide long enough to want one.
    const sections = headings.filter((h) => h.depth === 2 || h.depth === 3);
    const toc = headings.filter((h) => h.depth === 2).length >= 3
      ? `<aside class="toc" aria-label="On this page"><h3>On this page</h3><ul>${sections.map((h) =>
        `<li class="d${h.depth}"><a href="#${h.id}">${escape(h.text)}</a></li>`).join('')}</ul></aside>`
      : '';
    const at = order.indexOf(name);
    const prev = at > 0 ? order[at - 1] : null;
    const next = at >= 0 && at < order.length - 1 ? order[at + 1] : null;
    const pager = `<nav class="pager" aria-label="Previous and next">${
      prev ? `<a class="prev" href="${prev}.html"><small>Previous</small>${escape(meta.get(prev).title)}</a>` : '<span></span>'}${
      next ? `<a class="next" href="${next}.html"><small>Next</small>${escape(meta.get(next).title)}</a>` : ''}</nav>`;
    fs.writeFileSync(path.join(outDir, `${name}.html`), page({
      path: `/docs/${name}.html`,
      title: `${title} · threers docs`,
      description: summary || `${title}, from the threers documentation.`,
      image: firstImage ? `/docs/${firstImage}` : null,
      body: `<div class="docs-layout wrap wide${toc ? ' has-toc' : ''}">
    <nav class="docs-nav" aria-label="Guides"><div class="docs-search" data-search></div>${sidebar(name)}</nav>
    <article class="prose" data-pagefind-body>
${body}
      ${pager}
      <p class="edit"><a href="${GITHUB}/blob/main/docs/${name}.md">Edit this page on GitHub</a></p>
    </article>
    ${toc}
</div>
<script type="module" src="/web/landing/docs-search.js"></script>`,
    }));
    written.push({ path: `/docs/${name}.html`, title, summary });
  }

  // The index.
  const index = grouped.map(([title, blurb, list]) => `<section class="docs-group">
      <h2>${escape(title)}</h2>${blurb ? `<p>${escape(blurb)}</p>` : ''}
      <div class="docs-cards">${list.map((n) => `
        <a class="docs-card" href="${n}.html"><strong>${escape(meta.get(n).title)}</strong><span>${escape(meta.get(n).summary)}</span></a>`).join('')}
      </div>
    </section>`).join('\n');
  fs.writeFileSync(path.join(outDir, 'index.html'), page({
    path: '/docs/',
    title: 'Documentation · threers',
    description: 'Guides to threers, the three.js replacement in Rust: getting started, materials, path tracing, splats, simulation, CAD, codecs, the web, native apps and XR.',
    body: `<div class="wrap docs-index">
    <h1>Documentation</h1>
    <p class="lead">Every guide stands alone. New here? Start with <a href="getting-started.html">getting started</a>.
      The API reference is on <a href="https://docs.rs/threers">docs.rs</a>.</p>
    <div class="docs-search wide-search" data-search></div>
    ${index}
</div>
<script type="module" src="/web/landing/docs-search.js"></script>`,
  }));
  written.push({ path: '/docs/', title: 'Documentation', summary: '' });

  for (const img of images) {
    const src = path.join(repo, img);
    if (!fs.existsSync(src) || !fs.statSync(src).isFile()) continue;
    fs.mkdirSync(path.join(out, path.dirname(img)), { recursive: true });
    fs.copyFileSync(src, path.join(out, img));
  }
  const broken = anchors.filter(({ page, anchor }) => !ids.get(page)?.has(anchor))
    .map(({ from, href }) => ({ from: `docs/${from}.md`, href }));
  return { written, broken };
}
