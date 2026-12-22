#!/usr/bin/env node
// The docs and changelog pages for the dev server (tests/parity/server.js),
// which runs this when /docs/ or /changelog/ is asked for and a source changed
// since: the same pages as the site (site-docs.mjs, site-changelog.mjs),
// written to web/node_modules/.cache/docs-preview/, with the home link pointed
// at /web/, where the dev server has the landing page.
//
//   node web/scripts/preview-docs.mjs     # → prints the directory it wrote

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { buildChangelog, readVersion } from './site-changelog.mjs';
import { buildDocs } from './site-docs.mjs';
import { sitePage } from './site-seo.mjs';

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const out = path.join(repo, 'web', 'node_modules', '.cache', 'docs-preview');
fs.rmSync(path.join(out, 'docs'), { recursive: true, force: true });
fs.rmSync(path.join(out, 'changelog'), { recursive: true, force: true });
const siteUrl = 'http://localhost:8087';
const version = readVersion(repo);
const page = ({ path: pagePath, ...rest }) =>
  sitePage({ siteUrl, pagePath, current: 'docs', version, ...rest })
    .replaceAll('href="/"', 'href="/web/"');
const { written, broken } = await buildDocs({ repo, out, page });
await buildChangelog({ repo, out, siteUrl, page: (o) => page({ ...o, current: 'changelog' }) });
for (const { from, href } of broken) console.warn(`${from}: no heading for ${href}`);
fs.writeFileSync(path.join(out, 'docs', '.built'), String(Date.now()));
console.log(`${path.join(out, 'docs')} (${written.length} pages)`);
