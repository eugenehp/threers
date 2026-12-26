#!/usr/bin/env node
// Every page under web/ that draws does it in a worker (web/demo-host.js), or
// says here why it cannot. A page that draws on the page's thread holds up
// scrolling, clicks and the page's own work while it builds a scene and draws
// it: it is what made threers.dev slow to show anything in Safari.
//
//   node web/scripts/check-workers.mjs
//
// A page draws if it has a <canvas> or loads the shim or a wasm package. It is
// in a worker if it, or a module it loads by a relative or root path, calls
// `runDemo(` or `startWorkerRenderer(` (web/worker-renderer.js). A new page:
// `node web/scripts/new-demo.mjs examples/<name>` lays one out that way.

import { readdirSync, readFileSync, existsSync } from 'node:fs';
import { dirname, join, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const WEB = dirname(dirname(fileURLToPath(import.meta.url)));

// Pages that draw on the page's thread, and why. Keep each reason to what
// would have to change for it to move.
const ON_PAGE = {
    'examples/webxr.html': 'WebXR sessions exist only on the page’s thread',
    'examples/svg-renderer.html': 'draws SVG elements into the page’s DOM, which a worker has none of',
    'examples/controls-threejs.html': 'runs real three.js through the page’s import map, which workers do not get',
    'examples/parity.html': 'a test page comparing threers with three.js on the page',
    'examples/video-export-test.html': 'a test page for the encoder, run by tests on the page',
    'scroll-video/example.html': 'draws video frames, which a worker has no <video> to decode',
    'scroll-video/calibration.html': 'draws video frames, which a worker has no <video> to decode',
    'rlx-bench.html': 'a benchmark that compares the page’s thread with its own worker',
    'splats.html': 'sorts and draws in workers of its own',
    'connectome/index.html': 'served by its own API server, not part of the site',
    'robot-arm/index.html': 'its wasm (pkg-robot-arm) is not built for the site',
};

const skip = (name) => name === 'node_modules' || name.startsWith('pkg') || name.startsWith('.') || name === 'glsl';
function* pages(dir) {
    for (const e of readdirSync(dir, { withFileTypes: true })) {
        if (skip(e.name)) continue;
        const p = join(dir, e.name);
        if (e.isDirectory()) yield* pages(p);
        else if (e.name.endsWith('.html')) yield p;
    }
}

// The local modules a file loads: script src, static and dynamic imports, by a
// relative path or one from the root (/web/…).
function modules(file, text) {
    const out = [];
    for (const m of text.matchAll(/(?:src=|import\s*\(?\s*|from\s*)["']([^"']+\.m?js)["']/g)) {
        const spec = m[1];
        if (/^[a-z]+:/i.test(spec)) continue;
        const p = spec.startsWith('/web/') ? join(WEB, spec.slice(5)) : spec.startsWith('/') ? null : resolve(dirname(file), spec);
        if (p && existsSync(p)) out.push(p);
    }
    return out;
}

const WORKER = /\brunDemo\(|\bstartWorkerRenderer\(/;
function inWorker(file, seen = new Set(), depth = 0) {
    if (seen.has(file) || depth > 2) return false;
    seen.add(file);
    const text = readFileSync(file, 'utf8');
    if (WORKER.test(text)) return true;
    // the page's own modules, not the shared ones every page loads
    return modules(file, text)
        .filter((m) => !/(threejs-shim|demo-host|worker-renderer)\.js$/.test(m))
        .some((m) => inWorker(m, seen, depth + 1));
}

const failures = [];
const listed = new Set();
for (const file of pages(WEB)) {
    const rel = relative(WEB, file);
    const text = readFileSync(file, 'utf8');
    const draws = /<canvas\b|threejs-shim\.js|\/pkg[-/]/.test(text);
    if (!draws) continue;
    const worker = inWorker(file);
    if (ON_PAGE[rel]) {
        listed.add(rel);
        if (worker) failures.push(`${rel}: draws in a worker now; take it out of ON_PAGE in web/scripts/check-workers.mjs`);
    } else if (!worker) {
        failures.push(`${rel}: draws on the page's thread. Hand its canvas to web/demo-host.js ` +
            `(runDemo; docs/web.md, "Pages draw in a worker"), or add it to ON_PAGE in web/scripts/check-workers.mjs with the reason`);
    }
}
for (const rel of Object.keys(ON_PAGE)) {
    if (!listed.has(rel)) failures.push(`${rel}: in ON_PAGE but not a page that draws (moved or removed?)`);
}

if (failures.length) {
    console.error(failures.join('\n'));
    process.exit(1);
}
console.log(`pages in workers: ok (${listed.size} on the page, each with a reason)`);
