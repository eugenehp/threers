#!/usr/bin/env node
// Split web/pkg/threers_bg.wasm into a main module and chunks a page fetches
// only when it uses them: the OpenSCAD evaluator, the geometry-node editor,
// the video codecs, the WebGL2 fallback and the rest are each a file of their
// own, cached on their own, so a page that draws a mesh does not download
// them all and two pages share what they both use.
//
//   SPLIT=1 web/build.sh          # web/build-site.sh sets it
//   node web/scripts/split-wasm.mjs web/pkg
//
// Needs the wasm with its function names (`web/build.sh` keeps them when
// `SPLIT=1`), and binaryen's `wasm-opt` and `wasm-split` on PATH or through
// `WASM_OPT_BIN` / `WASM_SPLIT_BIN`.
//
// What goes where. Each chunk is seeded by the Rust paths in `CHUNKS`; a
// function joins a chunk too when everything that calls it directly is in
// that chunk (binaryen's call graph), which takes the generic code a feature
// instantiates (its `Vec`s, maps and iterators) along with it. The rest stays
// in the main module, as does all data (binaryen splits functions only).
//
// How it loads. `wasm-split` leaves a placeholder in the main module's table
// for every function it moved. The loader this writes (`threers_chunks.js`)
// answers a placeholder's call by loading its chunk — which writes the real
// functions over the placeholders — and calling the real one: so whatever a
// page calls works, whether or not anyone thought it would call it. That
// first load is synchronous (a page's first click into OpenSCAD waits for its
// chunk), so each page also remembers which chunks it used (localStorage) and
// fetches them in the background from its next visit on.
//
// Prints each file's size. Exits non-zero, leaving web/pkg as it was, if
// anything fails.

import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';

const pkg = path.resolve(process.argv[2] || 'web/pkg');
const wasmPath = path.join(pkg, 'threers_bg.wasm');
const gluePath = path.join(pkg, 'threers.js');

/** Chunk name → the demangled Rust paths that seed it (crate hashes removed). */
const CHUNKS = [
  ['geometry-nodes', /^threers::geometry_nodes::/],
  ['openscad', /^threers::(openscad|exact_csg|bvh_csg|csg)::/],
  ['codec', /^(threers_codec|h264|hevc|ruzstd|gif)::/],
  ['raytrace', /^threers::raytrace::/],
  ['ui', /^threers_ui::|^threers::ui::/],
  ['nurbs', /^threers::(nurbs|brep)::/],
  ['fluid', /^threers::fluid::/],
  ['softbody', /^threers_softbody::/],
  ['splats', /^threers::splats?::|^threers_splat_sort::/],
  // wgpu's WebGL2 backend: a browser with WebGPU never runs it.
  ['webgl', /^(wgpu_core|wgpu_hal|glow)::|^naga::back::glsl::/],
  // naga's WGSL front end and validator: the WebGL2 backend's, and what a
  // custom ShaderMaterial is checked with where a stage has sixteen texture
  // units (`custom_shader_reach`). A page without either never needs it.
  ['naga', /^naga::|^threers::renderer::renderer::custom_shader_reach/],
  ['usd', /^threers::loaders::usd/],
];

// The features `web/build.sh` gives wasm-opt: what wasm-bindgen's output uses.
const FEATURES = [
  '--enable-bulk-memory', '--enable-bulk-memory-opt', '--enable-reference-types',
  '--enable-nontrapping-float-to-int', '--enable-sign-ext', '--enable-mutable-globals',
  '--enable-multivalue',
];
const tool = (env, name) => (process.env[env] || name).split(' ');
const run = (cmd, args, opts = {}) => {
  const [bin, ...pre] = cmd;
  return execFileSync(bin, [...pre, ...args], { maxBuffer: 1 << 30, ...opts });
};

// --- the call graph ----------------------------------------------------------------

const work = fs.mkdtempSync(path.join(pkg, '.split-'));
try {
  const dot = run(tool('WASM_OPT_BIN', 'wasm-opt'), [...FEATURES, wasmPath, '--print-call-graph', '-o', path.join(work, 'unused.wasm')], {
    stdio: ['ignore', 'pipe', 'inherit'],
  }).toString();

  // A function can be listed twice: once as called, once more as an
  // indirect-call target (no fill colour). Both count.
  const nodeRe = /^ {2}"((?:[^"\\]|\\.)*)" \[style="([^"]*)"(?:, fillcolor="([^"]*)")?\];$/;
  const edgeRe = /^ {2}"((?:[^"\\]|\\.)*)" -> "((?:[^"\\]|\\.)*)"/;
  const nodes = new Map(); // name → { imported, exported, indirect }
  const callers = new Map();
  for (const line of dot.split('\n')) {
    let m = nodeRe.exec(line);
    if (m) {
      const n = nodes.get(m[1]) || { imported: false, exported: false, indirect: false };
      n.imported ||= m[3] === 'turquoise';
      n.exported ||= m[3] === 'gray';
      n.indirect ||= m[2].includes('rounded');
      nodes.set(m[1], n);
      continue;
    }
    m = edgeRe.exec(line);
    if (m && m[1] !== 'A') {
      if (!callers.has(m[2])) callers.set(m[2], new Set());
      callers.get(m[2]).add(m[1]);
    }
  }
  if (nodes.size < 1000) throw new Error(`the call graph has ${nodes.size} functions: are the names kept?`);

  const plain = (s) => s.replace(/\[[0-9a-f]{1,16}\]/g, '').replace(/^[<&*\s]+/, '');
  // Bodies this small are not worth a chunk, and are what wasm-opt folds
  // together: identical bodies become one function under one of their names,
  // so a two-instruction closure named for the node editor can be what every
  // page calls.
  const sizes = functionSizes(fs.readFileSync(wasmPath));
  const SMALL = 100;
  const chunkOf = new Map();
  for (const [name, n] of nodes) {
    if (n.imported || (sizes.get(name) ?? Infinity) < SMALL) continue;
    const p = plain(name);
    const hit = CHUNKS.find(([, re]) => re.test(p));
    if (hit) chunkOf.set(name, hit[0]);
  }
  // A feature's entry points are called from outside it by a binding or two;
  // one called from all over is shared code under a feature's name (folded,
  // as above, or a helper the rest borrowed), and stays in the main module.
  let unseeded = 0;
  for (const [name, c] of [...chunkOf]) {
    let outside = 0;
    for (const from of callers.get(name) || []) if (chunkOf.get(from) !== c) outside++;
    if (outside >= 3) { chunkOf.delete(name); unseeded++; }
  }
  // Called only from one chunk: into it, until nothing moves.
  for (let moved = true; moved;) {
    moved = false;
    for (const [name, n] of nodes) {
      if (chunkOf.has(name) || n.imported || n.exported || n.indirect) continue;
      const from = callers.get(name);
      if (!from || from.size === 0) continue;
      let only;
      for (const c of from) {
        const k = chunkOf.get(c);
        if (k === undefined || (only !== undefined && k !== only)) { only = null; break; }
        only = k;
      }
      if (only) { chunkOf.set(name, only); moved = true; }
    }
  }
  const byChunk = new Map(CHUNKS.map(([c]) => [c, []]));
  for (const [name, c] of chunkOf) byChunk.get(c).push(name);
  for (const [c, fns] of byChunk) if (fns.length === 0) byChunk.delete(c);
  const manifest = [...byChunk].map(([c, fns]) => `${c}\n${fns.join('\n')}\n`).join('\n');
  fs.writeFileSync(path.join(work, 'manifest.txt'), manifest);

  // --- split ------------------------------------------------------------------------

  const out = path.join(work, 'out');
  fs.mkdirSync(out);
  run(tool('WASM_SPLIT_BIN', 'wasm-split'), [
    '--multi-split', ...FEATURES, wasmPath,
    '--manifest', path.join(work, 'manifest.txt'),
    '--out-prefix', out + path.sep,
    '-o', path.join(out, 'primary.wasm'),
    '--strip-debug', '--placeholdermap',
  ], { stdio: ['ignore', 'ignore', 'inherit'] });

  // The table the placeholders are in, by the name the main module exports it.
  const map = fs.readFileSync(path.join(out, 'primary.wasm.placeholders'), 'utf8');
  // Which function each table slot is: with `__threersChunkCauses` in a page,
  // what made it load a chunk.
  if (process.env.SPLIT_MAP) fs.copyFileSync(path.join(out, 'primary.wasm.placeholders'), process.env.SPLIT_MAP);
  const tableIndex = Number(/^table (\d+)/m.exec(map)?.[1]);
  const primary = fs.readFileSync(path.join(out, 'primary.wasm'));
  const table = tableExportName(primary, tableIndex);
  if (!table) throw new Error(`the main module does not export table ${tableIndex}`);
  for (const c of byChunk.keys()) {
    const m = new WebAssembly.Module(fs.readFileSync(path.join(out, `${c}.wasm`)));
    const bad = WebAssembly.Module.imports(m).find((i) => i.module !== 'primary');
    if (bad) throw new Error(`chunk ${c} imports ${bad.module}.${bad.name}`);
  }
  WebAssembly.Module.imports(new WebAssembly.Module(primary)); // it compiles

  // --- the loader and the glue -----------------------------------------------------

  const files = Object.fromEntries([...byChunk.keys()].map((c) => [c, `threers_chunk_${c.replace(/-/g, '_')}_bg.wasm`]));
  const loader = loaderSource()
    .replace('@@CHUNKS@@', JSON.stringify(files, null, 4).replace(/\n}$/, '\n}'))
    .replace('@@TABLE@@', JSON.stringify(table));
  let glue = fs.readFileSync(gluePath, 'utf8');
  const before = glue;
  glue = glue.replace(/^function __wbg_get_imports\(\) \{/m, 'function __wbg_get_imports_whole() {');
  glue = glue.replace(/^(function __wbg_finalize_init\(instance, module\) \{\n)/m,
    '$1    __threersChunks.ready(instance.exports);\n');
  glue = `import * as __threersChunks from './threers_chunks.js';\n${glue}\n` +
    '// The chunks\' placeholders beside the bindings\' imports (web/scripts/split-wasm.mjs).\n' +
    'function __wbg_get_imports() {\n' +
    '    return Object.assign(__wbg_get_imports_whole(), __threersChunks.imports());\n' +
    '}\n';
  if (!glue.includes('__wbg_get_imports_whole() {') || !glue.includes('__threersChunks.ready(instance.exports)')) {
    throw new Error('the wasm-bindgen glue is not shaped as expected: not split');
  }
  if (before.includes('__threersChunks')) throw new Error('the glue is split already');

  // Everything checked: into web/pkg.
  fs.copyFileSync(path.join(out, 'primary.wasm'), wasmPath);
  for (const old of fs.readdirSync(pkg).filter((f) => /^threers_chunk_.*_bg\.wasm/.test(f))) fs.rmSync(path.join(pkg, old));
  for (const [c, file] of Object.entries(files)) fs.copyFileSync(path.join(out, `${c}.wasm`), path.join(pkg, file));
  fs.writeFileSync(path.join(pkg, 'threers_chunks.js'), loader);
  fs.writeFileSync(gluePath, glue);

  const kb = (f) => `${(fs.statSync(path.join(pkg, f)).size / 1024).toFixed(0).padStart(6)} KB`;
  console.log(`    ${kb('threers_bg.wasm')}  threers_bg.wasm (main)`);
  for (const file of Object.values(files)) console.log(`    ${kb(file)}  ${file}`);
} finally {
  fs.rmSync(work, { recursive: true, force: true });
}

/** Each named function's body size in bytes, from the code and name sections. */
function functionSizes(wasm) {
  let p = 8;
  const u = () => { let r = 0, s = 0, b; do { b = wasm[p++]; r += (b & 0x7f) * 2 ** s; s += 7; } while (b & 0x80); return r; };
  const skipLimits = () => { const f = u(); u(); if (f & 1) u(); };
  let imported = 0;
  const bodies = [];
  const names = new Map();
  while (p < wasm.length) {
    const id = wasm[p++];
    const size = u();
    const end = p + size;
    if (id === 2) {
      for (let n = u(); n > 0; n--) {
        for (let k = 0; k < 2; k++) { const l = u(); p += l; } // module, field
        const kind = wasm[p++];
        if (kind === 0) { u(); imported++; }
        else if (kind === 1) { p++; skipLimits(); }
        else if (kind === 2) skipLimits();
        else if (kind === 3) { p += 2; }
        else if (kind === 4) { p++; u(); }
        else throw new Error(`import kind ${kind}`);
      }
    } else if (id === 10) {
      for (let n = u(); n > 0; n--) { const len = u(); bodies.push(len); p += len; }
    } else if (id === 0) {
      const len = u();
      const section = new TextDecoder().decode(wasm.subarray(p, p + len));
      p += len;
      if (section === 'name') {
        while (p < end) {
          const sub = wasm[p++];
          const subEnd = u() + p;
          if (sub === 1) {
            for (let n = u(); n > 0; n--) {
              const index = u();
              const l = u();
              names.set(index, new TextDecoder().decode(wasm.subarray(p, p + l)));
              p += l;
            }
          }
          p = subEnd;
        }
      }
    }
    p = end;
  }
  const out = new Map();
  for (const [index, name] of names) {
    if (index >= imported) out.set(name, bodies[index - imported]);
  }
  return out;
}

/** The name `wasm` exports table `index` as: an index in the same space as
 *  the placeholder map's, imported tables first. */
function tableExportName(wasm, index) {
  let p = 8;
  const u = () => { let r = 0, s = 0, b; do { b = wasm[p++]; r |= (b & 0x7f) << s; s += 7; } while (b & 0x80); return r >>> 0; };
  const name = () => { const n = u(); const t = new TextDecoder().decode(wasm.subarray(p, p + n)); p += n; return t; };
  while (p < wasm.length) {
    const id = wasm[p++];
    const size = u();
    const end = p + size;
    if (id === 7) {
      for (let n = u(); n > 0; n--) {
        const field = name();
        const kind = wasm[p++];
        const at = u();
        if (kind === 1 && at === index) return field;
      }
    }
    p = end;
  }
  return null;
}

// --- the loader, as written to web/pkg/threers_chunks.js -------------------------------

function loaderSource() {
  return `// The threers wasm's chunks: loaded when a page first calls into one.
// Written by web/scripts/split-wasm.mjs; see there.

const CHUNKS = @@CHUNKS@@;
const TABLE = @@TABLE@@;

let primary = null;
const compiled = new Map(); // name → WebAssembly.Module, fetched ahead
const loaded = new Set();
const pending = new Map(); // name → Promise, while fetched ahead

const urlOf = (name) => new URL(CHUNKS[name], import.meta.url);
const hintKey = () => (typeof location !== 'undefined' ? 'threers-chunks:' + location.pathname : null);

function remember(name) {
    try {
        const key = hintKey();
        if (!key || typeof localStorage === 'undefined') return;
        const had = JSON.parse(localStorage.getItem(key) || '[]');
        if (!had.includes(name)) localStorage.setItem(key, JSON.stringify([...had, name]));
    } catch {}
}

/** The bytes at \`url\`, now: a synchronous request, which a page may still make. */
function fetchSync(url) {
    if (typeof XMLHttpRequest === 'undefined') {
        const fs = globalThis.process?.getBuiltinModule?.('node:fs');
        if (!fs) throw new Error('threers: cannot load the wasm chunk ' + url + ' here');
        return fs.readFileSync(new URL(url));
    }
    const xhr = new XMLHttpRequest();
    xhr.open('GET', url, false);
    // A synchronous request may not ask for bytes; a user-defined charset
    // hands them over one per character instead.
    xhr.overrideMimeType('text/plain; charset=x-user-defined');
    xhr.send();
    if (xhr.status !== 200 && xhr.status !== 0) {
        throw new Error('threers: the wasm chunk ' + url + ' failed to load: ' + xhr.status);
    }
    const text = xhr.responseText;
    const bytes = new Uint8Array(text.length);
    for (let i = 0; i < text.length; i++) bytes[i] = text.charCodeAt(i) & 0xff;
    return bytes;
}

function instantiate(name, module) {
    if (loaded.has(name)) return;
    // Its functions go over the placeholders in the main module's table.
    new WebAssembly.Instance(module, { primary });
    loaded.add(name);
    globalThis.__threersChunksLoaded = [...loaded];
    remember(name);
}

/** Load chunk \`name\` now, if it is not loaded yet. */
export function load(name, slot) {
    if (loaded.has(name)) return;
    if (!primary) throw new Error('threers: a wasm chunk was called before the module was ready');
    // The table slot that asked first: \`SPLIT_MAP=<file> web/build.sh\` says
    // which function that is.
    (globalThis.__threersChunkCauses ??= {})[name] = slot;
    instantiate(name, compiled.get(name) || new WebAssembly.Module(fetchSync(urlOf(name))));
}

/** Fetch and load chunk \`name\` in the background. */
export function prefetch(name) {
    if (loaded.has(name) || pending.has(name) || !(name in CHUNKS)) return pending.get(name);
    const p = (typeof fetch === 'function' && WebAssembly.compileStreaming
        ? WebAssembly.compileStreaming(fetch(urlOf(name)))
        : Promise.resolve(new WebAssembly.Module(fetchSync(urlOf(name)))))
        .then((m) => {
            compiled.set(name, m);
            if (primary) instantiate(name, m);
        })
        .catch(() => {}) // the placeholder loads it when it is called
        .finally(() => pending.delete(name));
    pending.set(name, p);
    return p;
}

/** The placeholders' import namespaces, for the main module's instantiation. */
export function imports() {
    const out = {};
    for (const name of Object.keys(CHUNKS)) {
        // Any field: the field is the table slot the function will be in.
        out['placeholder.' + name] = new Proxy({}, {
            get(_, slot) {
                const index = Number(slot);
                return (...args) => {
                    load(name, index);
                    return primary[TABLE].get(index)(...args);
                };
            },
        });
    }
    return out;
}

/** The main module is instantiated: chunks can load from here on, those
 *  fetched ahead first. */
export function ready(exports) {
    primary = exports;
    for (const [name, m] of compiled) instantiate(name, m);
}

// Fetched beside the main module, before anything calls into them: the
// chunks this page used last time, and without WebGPU the WebGL2 backend and
// naga, which every page then runs.
try {
    const key = hintKey();
    const had = key && typeof localStorage !== 'undefined' ? JSON.parse(localStorage.getItem(key) || '[]') : [];
    if (typeof navigator !== 'undefined' && !navigator.gpu) had.push('webgl', 'naga');
    for (const name of new Set(had)) prefetch(name);
} catch {}

export const chunks = Object.keys(CHUNKS);
`;
}
