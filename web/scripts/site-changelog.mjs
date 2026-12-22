// CHANGELOG.md as pages of the site, for web/scripts/stage-site.mjs:
// /changelog/ lists the releases (and what is coming in the next), each
// release is /changelog/<version>.html, and /changelog/feed.xml is an RSS feed
// of them. Links into the repository resolve as the docs' do: a guide stays
// on the site, anything else goes to GitHub.

import fs from 'node:fs';
import path from 'node:path';
import { loadMarked } from './site-docs.mjs';

const GITHUB = 'https://github.com/eugenehp/threers';
const escape = (s) => String(s).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');

/** The releases in CHANGELOG.md, newest first: { version, date, body } (Unreleased has no date). */
export function readChangelog(repo) {
  const md = fs.readFileSync(path.join(repo, 'CHANGELOG.md'), 'utf8');
  const parts = md.split(/^## /m).slice(1);
  return parts.map((part) => {
    const nl = part.indexOf('\n');
    const head = part.slice(0, nl);
    const m = head.match(/^\[([^\]]+)\](?:\s*[—-]\s*(\d{4}-\d{2}-\d{2}))?/);
    return m ? { version: m[1], date: m[2] || null, body: part.slice(nl + 1).trim() } : null;
  }).filter(Boolean);
}

/** The version the site is built from: the workspace's, in Cargo.toml. */
export function readVersion(repo) {
  const toml = fs.readFileSync(path.join(repo, 'Cargo.toml'), 'utf8');
  return toml.match(/\[workspace\.package\][^[]*?\bversion\s*=\s*"([^"]+)"/)?.[1]
    || toml.match(/\[package\][^[]*?\bversion\s*=\s*"([^"]+)"/)?.[1] || '0.0.0';
}

/**
 * Write <out>/changelog/. `page(opts)` wraps a body in the site's chrome.
 * Returns the site paths written.
 */
export async function buildChangelog({ repo, out, page, siteUrl }) {
  const { Marked } = await loadMarked(repo);
  const releases = readChangelog(repo);
  const dir = path.join(out, 'changelog');
  fs.mkdirSync(dir, { recursive: true });
  const docs = new Set(fs.readdirSync(path.join(repo, 'docs')).filter((f) => f.endsWith('.md')).map((f) => f.slice(0, -3)));

  const resolve = (href) => {
    if (!href || /^([a-z]+:|#|\/\/)/i.test(href)) return href;
    const [p, hash = ''] = href.split('#');
    const anchor = hash ? `#${hash}` : '';
    const target = path.posix.normalize(p.replace(/^\.\//, ''));
    const doc = target.match(/^docs\/([\w-]+)\.md$/);
    if (doc && docs.has(doc[1])) return `/docs/${doc[1]}.html${anchor}`;
    const full = path.join(repo, target);
    const kind = fs.existsSync(full) && fs.statSync(full).isDirectory() ? 'tree' : 'blob';
    return `${GITHUB}/${kind}/main/${target}${anchor}`;
  };
  const marked = new Marked({ gfm: true });
  // Top-level entries (`- …` directly under a section) get an id and a link
  // of their own, so one change can be linked to and the filter can find it.
  let depth = 0;
  let entry = null; // { kind, n } while rendering a section's list
  marked.use({
    renderer: {
      link({ href, title, tokens }) {
        return `<a href="${escape(resolve(href))}"${title ? ` title="${escape(title)}"` : ''}>${this.parser.parseInline(tokens)}</a>`;
      },
      heading({ tokens, depth: d }) {
        return `<h${Math.max(3, d)}>${this.parser.parseInline(tokens)}</h${Math.max(3, d)}>\n`;
      },
      list(token) {
        depth++;
        let body = '';
        for (const item of token.items) body += this.listitem(item);
        depth--;
        const tag = token.ordered ? 'ol' : 'ul';
        const start = token.ordered && token.start !== 1 ? ` start="${token.start}"` : '';
        const cls = depth === 0 && entry ? ' class="entries"' : '';
        return `<${tag}${start}${cls}>\n${body}</${tag}>\n`;
      },
      listitem(item) {
        const body = this.parser.parse(item.tokens);
        if (depth !== 1 || !entry) return `<li>${body}</li>\n`;
        entry.n += 1;
        const id = `${entry.kind}-${entry.n}`;
        return `<li class="entry" id="${id}"><a class="entry-link" href="#${id}" aria-label="Link to this entry">#</a>${body}</li>\n`;
      },
    },
  });

  const slug = (v) => (v.toLowerCase() === 'unreleased' ? 'unreleased' : v);
  const label = (r) => (r.date ? `v${r.version}` : 'Unreleased');
  const title = (r) => (r.date ? `threers ${r.version}` : 'Coming in the next release');
  const kindOf = (name) => name.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '') || 'changes';
  // A release's `### Added`, `### Changed`… with how many entries each has.
  const sectionsOf = (r) => {
    const parts = r.body.split(/^### +/m);
    const lead = parts.shift().trim();
    const sections = parts.map((p) => {
      const nl = p.indexOf('\n');
      const name = (nl < 0 ? p : p.slice(0, nl)).trim();
      const md = nl < 0 ? '' : p.slice(nl + 1);
      return { name, kind: kindOf(name), md, count: (md.match(/^- /gm) || []).length };
    });
    if (!sections.length && lead) {
      return { lead: '', sections: [{ name: 'Changes', kind: 'changes', md: lead, count: (lead.match(/^- /gm) || []).length }] };
    }
    return { lead, sections };
  };
  // The first entry, as plain text: what a release opens with.
  const summary = (r) => {
    const first = r.body.match(/^- (.+)$/m)?.[1] || '';
    let s = first.replace(/\[([^\]]+)\]\([^)]*\)/g, '$1').replace(/[*_`]/g, '').replace(/\s+/g, ' ').trim();
    if (s.length > 200) s = s.slice(0, 197).replace(/\s+\S*$/, '') + '…';
    return s;
  };
  const chips = (secs) => secs.filter((x) => x.count)
    .map((x) => `<span class="chip k-${x.kind}">${x.count} ${escape(x.name.toLowerCase())}</span>`).join('');
  // Releases by minor version, newest first: "0.1", "0.0"; Unreleased first.
  const shown = releases.filter((r) => r.date || r.body.trim());
  const groups = [];
  for (const r of shown) {
    const key = r.date ? r.version.split('.').slice(0, 2).join('.') : 'Next';
    let g = groups.find((x) => x.key === key);
    if (!g) groups.push((g = { key, list: [] }));
    g.list.push(r);
  }
  const sidebar = (current) => groups.map((g) => `<h3>${g.key === 'Next' ? 'Next' : `${escape(g.key)}.x`}</h3><ul>${g.list.map((r) =>
    `<li><a href="${slug(r.version)}.html"${r === current ? ' aria-current="page"' : ''}>${escape(label(r))}${r.date ? ` <small>${r.date}</small>` : ''}</a></li>`).join('')}</ul>`).join('\n');

  const written = [];
  const nav = (r) => {
    const i = shown.indexOf(r);
    const newer = shown[i - 1], older = shown[i + 1];
    return `<nav class="pager" aria-label="Newer and older">${
      newer ? `<a class="prev" href="${slug(newer.version)}.html"><small>Newer</small>${escape(title(newer))}</a>` : '<span></span>'}${
      older ? `<a class="next" href="${slug(older.version)}.html"><small>Older</small>${escape(title(older))}</a>` : ''}</nav>`;
  };
  for (const r of shown) {
    const file = `${slug(r.version)}.html`;
    const { lead, sections } = sectionsOf(r);
    const total = sections.reduce((a, x) => a + x.count, 0);
    let html = lead ? marked.parse(lead) : '';
    for (const sec of sections) {
      entry = { kind: sec.kind, n: 0 };
      const inner = marked.parse(sec.md);
      entry = null;
      html += `<section class="cl-section" id="${sec.kind}" data-kind="${sec.kind}">
        <h2><a class="anchor" href="#${sec.kind}" aria-hidden="true" tabindex="-1">#</a>${escape(sec.name)} <span class="count">${sec.count}</span></h2>
${inner}</section>\n`;
    }
    const older = shown.slice(shown.indexOf(r) + 1).find((x) => x.date);
    const meta = r.date
      ? `<time datetime="${r.date}">${r.date}</time> · <a href="${GITHUB}/releases/tag/v${escape(r.version)}">GitHub release</a>${
        older ? ` · <a href="${GITHUB}/compare/v${escape(older.version)}...v${escape(r.version)}">what changed since v${escape(older.version)}</a>` : ''} · <a href="https://crates.io/crates/threers/${escape(r.version)}">crates.io</a>`
      : `On <code>main</code>, not yet released · <a href="${GITHUB}/compare/v${escape(shown.find((x) => x.date)?.version ?? '')}...main">the commits</a>`;
    const tools = total > 6 ? `<div class="entry-tools" data-entry-tools>
        <input type="search" data-entry-filter placeholder="Filter these ${total} entries" aria-label="Filter this release's entries">
        <div class="kinds" role="group" aria-label="Show">
          <button type="button" aria-pressed="true" data-kind="">All <span>${total}</span></button>${sections.filter((x) => x.count).map((x) =>
            `<button type="button" aria-pressed="false" data-kind="${x.kind}">${escape(x.name)} <span>${x.count}</span></button>`).join('')}
        </div>
        <span class="entry-count" data-entry-count aria-live="polite"></span>
      </div>` : '';
    const toc = sections.length > 1 || total > 6
      ? `<aside class="toc" aria-label="On this page"><h3>On this page</h3><ul>${sections.map((x) =>
        `<li><a href="#${x.kind}">${escape(x.name)} <small>${x.count}</small></a></li>`).join('')}</ul>
        <p class="toc-more"><a href="feed.xml">RSS feed</a></p></aside>`
      : '';
    fs.writeFileSync(path.join(dir, file), page({
      path: `/changelog/${file}`,
      title: `${title(r)} · threers changelog`,
      description: summary(r) || `What changed in threers ${r.version}.`,
      body: `<div class="docs-layout wrap wide${toc ? ' has-toc' : ''} changelog-release">
    <nav class="docs-nav" aria-label="Releases"><div class="docs-search" data-search></div>
      <p class="cl-home"><a href="./">← All releases</a></p>
      ${sidebar(r)}
    </nav>
    <article class="prose" data-pagefind-body>
      <p class="crumbs"><a href="./">Changelog</a> / ${escape(label(r))}</p>
      <h1>${escape(title(r))}</h1>
      <p class="release-meta">${meta}</p>
      <p class="cl-chips">${chips(sections)}</p>
      ${tools}
${html}
      <p class="cl-empty" data-entry-empty hidden>No entry in this release matches. <a href="#" data-entry-clear>Show them all</a>.</p>
      ${nav(r)}
    </article>
    ${toc}
</div>
<script type="module" src="/web/landing/changelog.js"></script>
<script type="module" src="/web/landing/docs-search.js"></script>`,
    }));
    written.push(`/changelog/${file}`);
  }

  const latest = shown.find((x) => x.date);
  const index = groups.map((g) => `<section class="cl-group">
      <h2>${g.key === 'Next' ? 'Coming next' : `${escape(g.key)}.x`}</h2>
      <ol class="timeline">${g.list.map((r) => {
        const { sections } = sectionsOf(r);
        return `
        <li class="release${r.date ? '' : ' next'}"><a href="${slug(r.version)}.html">
          <span class="ver">${escape(label(r))}</span>
          <time${r.date ? ` datetime="${r.date}"` : ''}>${r.date || 'on main'}</time>
          <span class="chips">${chips(sections)}</span>
          <span class="sum">${escape(summary(r))}</span>
        </a></li>`;
      }).join('')}
      </ol>
    </section>`).join('\n');
  fs.writeFileSync(path.join(dir, 'index.html'), page({
    path: '/changelog/',
    title: 'Changelog · threers',
    description: `Every threers release, newest first${latest ? `: the latest is ${latest.version}, from ${latest.date}` : ''}.`,
    body: `<div class="wrap changelog-index">
    <h1>Changelog</h1>
    <p class="lead">Every release of threers, newest first: what was added, changed and fixed, for the crates
      and the npm and PyPI packages alike.</p>
    <p class="cl-actions">${latest ? `<a class="button primary" href="${slug(latest.version)}.html">Latest: v${escape(latest.version)}</a>` : ''}
      <a class="button" href="feed.xml">RSS feed</a>
      <a class="button" href="${GITHUB}/releases">GitHub releases</a></p>
    <div class="docs-search wide-search" data-search></div>
    ${index}
</div>
<script type="module" src="/web/landing/docs-search.js"></script>`,
  }));
  written.push('/changelog/');

  const items = releases.filter((r) => r.date).map((r) => `  <item>
    <title>${escape(title(r))}</title>
    <link>${siteUrl}/changelog/${slug(r.version)}.html</link>
    <guid isPermaLink="true">${siteUrl}/changelog/${slug(r.version)}.html</guid>
    <pubDate>${new Date(`${r.date}T12:00:00Z`).toUTCString()}</pubDate>
    <description>${escape(summary(r))}</description>
  </item>`).join('\n');
  fs.writeFileSync(path.join(dir, 'feed.xml'), `<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:atom="http://www.w3.org/2005/Atom">
<channel>
  <title>threers releases</title>
  <link>${siteUrl}/changelog/</link>
  <atom:link href="${siteUrl}/changelog/feed.xml" rel="self" type="application/rss+xml"/>
  <description>Releases of threers, the three.js replacement in Rust.</description>
  <language>en</language>
${items}
</channel>
</rss>
`);
  return written;
}
