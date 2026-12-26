// The playground: three.js code in an editor, run on threers in a sandboxed
// frame. `@threers/threers` is mapped (an import map) to this site's own shim,
// so the landing page's examples run as written; the frame's canvas is sized
// to the preview before the code starts. Errors and console output come back
// by postMessage. `?example=<name>` opens an example (examples/<name>.mjs),
// and `#code=` carries code compressed, for links.

import { highlight } from '/web/landing/highlight.js';

const root = new URL('../../', import.meta.url); // the site's root, base path included
const shim = new URL('web/threejs-shim.js', root).href;

const code = document.getElementById('code');
const shown = document.querySelector('.editor pre');
const frame = document.getElementById('frame');
const out = document.getElementById('console');
const example = document.getElementById('example');

// --- editor ------------------------------------------------------------------

function paint() {
    // A trailing newline keeps the highlighted copy as tall as the textarea.
    shown.textContent = code.value + '\n';
    highlight(shown, 'js');
}
code.addEventListener('input', paint);
code.addEventListener('scroll', () => { shown.scrollTop = code.scrollTop; shown.scrollLeft = code.scrollLeft; });
code.addEventListener('keydown', (e) => {
    if (e.key === 'Enter' && (e.metaKey || e.ctrlKey)) {
        e.preventDefault();
        run();
    } else if (e.key === 'Tab' && !e.shiftKey) {
        e.preventDefault();
        code.setRangeText('  ', code.selectionStart, code.selectionEnd, 'end');
        paint();
    }
});

function setCode(text) {
    code.value = text;
    paint();
}

// --- links: #code=<deflate, base64url> ----------------------------------------

const toB64 = (bytes) => btoa(String.fromCharCode(...bytes)).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
const fromB64 = (s) => Uint8Array.from(atob(s.replace(/-/g, '+').replace(/_/g, '/')), (c) => c.charCodeAt(0));
async function pack(text) {
    const stream = new Blob([text]).stream().pipeThrough(new CompressionStream('deflate-raw'));
    return toB64(new Uint8Array(await new Response(stream).arrayBuffer()));
}
async function unpack(s) {
    const stream = new Blob([fromB64(s)]).stream().pipeThrough(new DecompressionStream('deflate-raw'));
    return new Response(stream).text();
}

document.getElementById('share').addEventListener('click', async (e) => {
    const url = new URL(location.href);
    url.search = '';
    url.hash = `code=${await pack(code.value)}`;
    history.replaceState(null, '', url);
    try {
        await navigator.clipboard.writeText(url.href);
        e.target.textContent = 'Link copied';
    } catch {
        e.target.textContent = 'Link in the address bar';
    }
    setTimeout(() => { e.target.textContent = 'Copy link'; }, 2000);
});

// --- running ----------------------------------------------------------------------

function log(kind, text) {
    const line = document.createElement('div');
    if (kind === 'error') line.className = 'err';
    line.textContent = text;
    out.append(line);
    out.scrollTop = out.scrollHeight;
}

addEventListener('message', (e) => {
    if (e.source !== frame.contentWindow || !e.data || e.data.threersPlayground !== true) return;
    log(e.data.kind, e.data.text);
});

// The frame's page. The code's own `import`s are hoisted above the sizing,
// which is fine: nothing they do looks at the canvas before the code runs.
function page(src) {
    const json = JSON.stringify;
    return `<!doctype html><html><head><meta charset="utf-8">
<style>html,body{margin:0;height:100%;background:#0b0e13;overflow:hidden}canvas{display:block;width:100%;height:100%}</style>
<script type="importmap">${json({ imports: { '@threers/threers': shim } })}<\/script>
<script>
(() => {
  const send = (kind, text) => parent.postMessage({ threersPlayground: true, kind, text }, '*');
  const show = (a) => a.map((x) => typeof x === 'string' ? x : (() => { try { return JSON.stringify(x); } catch { return String(x); } })()).join(' ');
  for (const k of ['log', 'info', 'warn', 'error']) {
    const orig = console[k].bind(console);
    console[k] = (...a) => { orig(...a); send(k === 'error' ? 'error' : 'log', show(a)); };
  }
  addEventListener('error', (e) => send('error', e.message));
  addEventListener('unhandledrejection', (e) => send('error', String(e.reason && e.reason.message || e.reason)));
})();
<\/script></head><body><canvas></canvas>
<script type="module">
{
  const c = document.querySelector('canvas');
  const dpr = Math.min(devicePixelRatio || 1, 2);
  c.width = Math.max(1, Math.round(innerWidth * dpr));
  c.height = Math.max(1, Math.round(innerHeight * dpr));
}
${src.replace(/<\/script/gi, '<\\/script')}
<\/script></body></html>`;
}

function run() {
    out.textContent = '';
    if (!navigator.gpu) log('error', 'This browser has no WebGPU; threers falls back to WebGL2 where it can.');
    frame.srcdoc = page(code.value);
}
document.getElementById('run').addEventListener('click', run);

async function loadExample(name) {
    const res = await fetch(new URL(`examples/${name}.mjs`, import.meta.url));
    if (!res.ok) throw new Error(`no example ${name}`);
    setCode(await res.text());
}
example.addEventListener('change', async () => {
    await loadExample(example.value);
    const url = new URL(location.href);
    url.hash = '';
    url.searchParams.set('example', example.value);
    history.replaceState(null, '', url);
    run();
});

// --- start --------------------------------------------------------------------------

const hash = new URLSearchParams(location.hash.slice(1));
const asked = new URLSearchParams(location.search).get('example');
// (in a function: top-level await needs Safari 15)
(async () => {
    try {
        if (hash.get('code')) {
            setCode(await unpack(hash.get('code')));
        } else {
            if (asked && [...example.options].some((o) => o.value === asked)) example.value = asked;
            await loadExample(example.value);
        }
    } catch (e) {
        log('error', `Could not open that: ${e.message}`);
        await loadExample('cube');
    }
    run();
})();
