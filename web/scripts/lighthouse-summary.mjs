#!/usr/bin/env node
// A Markdown table of the Lighthouse scores in an @lhci/cli filesystem upload
// (web/lighthouserc.json), for a CI run's summary:
//
//   node web/scripts/lighthouse-summary.mjs .lighthouseci >> "$GITHUB_STEP_SUMMARY"

import fs from 'node:fs';
import path from 'node:path';

const dir = process.argv[2] || '.lighthouseci';
const manifest = JSON.parse(fs.readFileSync(path.join(dir, 'manifest.json'), 'utf8'));
const pct = (x) => (x == null ? '–' : String(Math.round(x * 100)));
console.log('### Lighthouse\n');
console.log('| Page | Performance | Accessibility | Best practices | SEO |');
console.log('|---|---|---|---|---|');
for (const run of manifest) {
  const s = run.summary;
  const page = new URL(run.url).pathname;
  console.log(`| \`${page}\` | ${pct(s.performance)} | ${pct(s.accessibility)} | ${pct(s['best-practices'])} | ${pct(s.seo)} |`);
}
