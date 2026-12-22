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
  marked.use({
    renderer: {
      link({ href, title, tokens }) {
        return `<a href="${escape(resolve(href))}"${title ? ` title="${escape(title)}"` : ''}>${this.parser.parseInline(tokens)}</a>`;
      },
      heading({ tokens, depth }) {
        // A release's ### Added / ### Fixed are the page's sections.
        return `<h${Math.max(2, depth - 1)}>${this.parser.parseInline(tokens)}</h${Math.max(2, depth - 1)}>\n`;
      },
    },
  });

  const slug = (v) => (v.toLowerCase() === 'unreleased' ? 'unreleased' : v);
  const title = (r) => (r.date ? `threers ${r.version}` : 'Coming in the next release');
  // The first bullet, as plain text: what a release opens with.
  const summary = (r) => {
    const first = r.body.match(/^- (.+)$/m)?.[1] || '';
    let s = first.replace(/\[([^\]]+)\]\([^)]*\)/g, '$1').replace(/[*_`]/g, '').replace(/\s+/g, ' ').trim();
    if (s.length > 200) s = s.slice(0, 197).replace(/\s+\S*$/, '') + '…';
    return s;
  };

  const written = [];
  const nav = (r) => {
    const i = releases.indexOf(r);
    const newer = releases[i - 1], older = releases[i + 1];
    return `<nav class="pager" aria-label="Newer and older">${
      newer ? `<a class="prev" href="${slug(newer.version)}.html"><small>Newer</small>${escape(title(newer))}</a>` : '<span></span>'}${
      older ? `<a class="next" href="${slug(older.version)}.html"><small>Older</small>${escape(title(older))}</a>` : ''}</nav>`;
  };
  for (const r of releases) {
    const file = `${slug(r.version)}.html`;
    fs.writeFileSync(path.join(dir, file), page({
      path: `/changelog/${file}`,
      title: `${title(r)} · threers changelog`,
      description: summary(r) || `What changed in threers ${r.version}.`,
      body: `<div class="wrap changelog">
    <p class="crumbs"><a href="./">Changelog</a></p>
    <article class="prose" data-pagefind-body>
      <h1>${escape(title(r))}</h1>
      ${r.date ? `<p class="release-date"><time datetime="${r.date}">${r.date}</time> · <a href="${GITHUB}/releases/tag/v${escape(r.version)}">on GitHub</a> · <a href="https://crates.io/crates/threers/${escape(r.version)}">crates.io</a></p>` : '<p class="release-date">On main, not yet released.</p>'}
${marked.parse(r.body)}
      ${nav(r)}
    </article>
</div>`,
    }));
    written.push(`/changelog/${file}`);
  }

  fs.writeFileSync(path.join(dir, 'index.html'), page({
    path: '/changelog/',
    title: 'Changelog · threers',
    description: `Every threers release, newest first, from ${releases.find((r) => r.date)?.version ?? 'the first'} back.`,
    body: `<div class="wrap changelog">
    <h1>Changelog</h1>
    <p class="lead">Every release, newest first. Follow them with the <a href="feed.xml">RSS feed</a>.</p>
    <ul class="releases">${releases.map((r) => `
      <li><a href="${slug(r.version)}.html"><strong>${escape(r.date ? r.version : 'Unreleased')}</strong>${r.date ? `<time datetime="${r.date}">${r.date}</time>` : '<time>next</time>'}<span>${escape(summary(r))}</span></a></li>`).join('')}
    </ul>
</div>`,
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
