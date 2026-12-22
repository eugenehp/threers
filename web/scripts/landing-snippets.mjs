#!/usr/bin/env node
// The landing page's code (web/index.html, `<pre data-snippet="path">`) has to
// be the code in the files it names, which CI builds and runs:
//
//   examples/landing_cube.rs                    cargo clippy --all-targets
//   crates/threers-py/examples/landing_cube.py  tests/test_landing.py
//   crates/threers-node/examples/landing_cube.cjs  test/landing.test.mjs
//   crates/threers-js/examples/landing_cube.mjs  parsed here
//
// The playground's first example (web/playground/examples/cube.mjs) is the
// browser snippet too, without its leading comment.
//
//   node web/scripts/landing-snippets.mjs           # check
//   node web/scripts/landing-snippets.mjs --write   # copy the files into the page
//
// A file's leading comment (the lines before its first blank line, when they
// are all comments) says why it exists and is not on the page.

import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const page = path.join(repo, 'web/index.html');
const write = process.argv.includes('--write');

const decode = (s) => s.replace(/<[^>]+>/g, '').replace(/&lt;/g, '<').replace(/&gt;/g, '>')
  .replace(/&quot;/g, '"').replace(/&#39;/g, '\'').replace(/&amp;/g, '&');
const encode = (s) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');

function code(file) {
  const text = fs.readFileSync(path.join(repo, file), 'utf8').replace(/\s+$/, '');
  const [head, ...rest] = text.split(/\n\s*\n/);
  const comment = /^\s*(\/\/|#)/;
  return rest.length && head.split('\n').every((l) => comment.test(l)) ? rest.join('\n\n') : text;
}

let html = fs.readFileSync(page, 'utf8');
const pre = /(<pre\b[^>]*\bdata-snippet="([^"]+)"[^>]*>)([\s\S]*?)(<\/pre>)/g;
let failures = 0, count = 0;
html = html.replace(pre, (all, open, file, body, close) => {
  count++;
  const want = code(file);
  if (write) return open + encode(want) + close;
  if (decode(body) !== want) {
    failures++;
    const a = decode(body).split('\n'), b = want.split('\n');
    const line = a.findIndex((l, i) => l !== b[i]);
    console.error(`web/index.html: the ${file} snippet differs, from its line ${line + 1}:`);
    console.error(`  page: ${JSON.stringify(a[line])}\n  file: ${JSON.stringify(b[line])}`);
  }
  if (/\.(mjs|cjs|js)$/.test(file)) {
    try {
      execFileSync(process.execPath, ['--check', path.join(repo, file)], { stdio: 'pipe' });
    } catch (e) {
      failures++;
      console.error(`${file} does not parse:\n${e.stderr}`);
    }
  }
  return all;
});
const copies = [['web/playground/examples/cube.mjs', 'crates/threers-js/examples/landing_cube.mjs']];
for (const [copy, of] of copies) {
  const want = code(of);
  if (write) fs.writeFileSync(path.join(repo, copy), `${want}\n`);
  else if (code(copy) !== want) {
    failures++;
    console.error(`${copy} differs from ${of}`);
  }
}
if (!count) {
  console.error('web/index.html has no <pre data-snippet> blocks');
  process.exit(1);
}
if (write) {
  fs.writeFileSync(page, html);
  console.log(`wrote ${count} snippets into web/index.html`);
} else if (failures) {
  console.error('Run `node web/scripts/landing-snippets.mjs --write` after changing a file.');
  process.exit(1);
} else {
  console.log(`${count} landing snippets match their files`);
}
