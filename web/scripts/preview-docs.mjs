#!/usr/bin/env node
// The docs pages for the dev server (tests/parity/server.js), which runs this
// when /docs/ is asked for and a guide changed since: the same pages as the
// site (web/scripts/site-docs.mjs), written to web/node_modules/.cache/
// docs-preview/docs/, with the home link pointed at /web/, where the dev
// server has the landing page.
//
//   node web/scripts/preview-docs.mjs     # → prints the directory it wrote

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { buildDocs } from './site-docs.mjs';
import { sitePage } from './site-seo.mjs';

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const out = path.join(repo, 'web', 'node_modules', '.cache', 'docs-preview');
fs.rmSync(path.join(out, 'docs'), { recursive: true, force: true });
const page = ({ path: pagePath, ...rest }) =>
  sitePage({ siteUrl: 'http://localhost:8087', pagePath, current: 'docs', ...rest })
    .replaceAll('href="/"', 'href="/web/"');
const { written, broken } = await buildDocs({ repo, out, page });
for (const { from, href } of broken) console.warn(`${from}: no heading for ${href}`);
fs.writeFileSync(path.join(out, 'docs', '.built'), String(Date.now()));
console.log(`${path.join(out, 'docs')} (${written.length} pages)`);
