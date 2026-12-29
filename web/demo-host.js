// Pages draw in a worker: the page hands its canvas to a worker
// (OffscreenCanvas) and the page's own module runs there, so the wasm, the
// scene and every frame stay off the page's thread. Scrolling, clicks and the
// page's own work never wait for the renderer, nor it for them.
//
// A new page: `node web/scripts/new-demo.mjs examples/<name>` writes both
// halves. `node web/scripts/check-workers.mjs` (CI) fails on a page that draws
// on the page's thread without a stated reason. docs/web.md, "Pages draw in a
// worker", is the guide; this is the reference.
//
// ---- The two halves ----
//
// The page names the canvases the worker takes:
//
//   <script type="module">
//     import { runDemo } from '../demo-host.js';
//     runDemo(new URL('./materials-demo.js', import.meta.url), { canvas: '#canvas' });
//   </script>
//
// The module reaches the page's DOM through `host`: the real page when it runs
// on the page, a bridge to it in a worker.
//
//   import { host } from '../demo-host.js';
//   const { document, window } = host;
//   const canvas = document.getElementById('canvas');   // the OffscreenCanvas in a worker
//   document.getElementById('speed').addEventListener('input', (e) => speed = +e.target.value);
//
// A page script, or a Rust app's wasm (web_sys), that uses `window` and
// `document` as globals: `runDemo(url, { canvas, globals: true })`, and the
// worker has them (and the DOM classes wasm-bindgen's `instanceof` checks
// need), standing in for the page as below.
//
// runDemo(url, options) options:
//   canvas    selector, or an array of them: the canvases the worker draws in
//   select    selectors whose matches the module reads, beyond the literal
//             strings found in its source (querySelector('…') and the like)
//   media     media queries for matchMedia, beyond the literal ones found
//   handlers  { name: fn }: what only the page can do, for host.call/host.send
//   globals   true: window and document are globals in the worker
//   worker    false: run on the page (as `?worker=0` does)
// It resolves with { inWorker, call(name, ...args) }: `call` runs what the
// module registered with `host.handle(name, fn)`, and resolves with its result.
//
// ---- What the bridge carries, in a worker ----
//
// - The canvases named in `canvas`: drawn into from the worker, and standing
//   in for the element too: their size on the page (clientWidth,
//   getBoundingClientRect), style, pointer, wheel and key events (so the
//   shim's controls work on them unchanged), focus, and ownerDocument.
// - Elements by id, their neighbours, and those the selectors match: what they
//   held when the page started, or with the last event from them (value,
//   checked, textContent, dataset, selection, size …); setting properties,
//   style, classes, attributes, children; listening to their events.
// - `document.createElement`: an element made on the page; appended where you
//   append it. A canvas is made in the worker (an OffscreenCanvas) to draw
//   into; appending it shows a copy of what it held then, so draw, then append.
//   `document.activeElement`, and `clipboardData` in copy, cut and paste.
// - `window`: size, devicePixelRatio, events (resize, keys, pointer, hash),
//   matchMedia (the queries found or named, plus reduced motion and colour
//   scheme), location and history; `localStorage` (a copy, written back);
//   `getComputedStyle` for the root's CSS custom properties.
// - `ResizeObserver` and `IntersectionObserver` on those elements;
//   `requestAnimationFrame` is the worker's own.
// - `host.sound(channels, sampleRate)`: a sound buffer played on the page.
// - `host.download(blob, name)`, `host.copyText(text)`, `host.readText()`:
//   saving a file and the clipboard, which a worker has neither of;
//   `await host.cssVar('--x')`: a CSS custom property's value.
// - `host.call(name, ...args)`: a function the page gave `runDemo` in
//   `handlers` (sound, a file picker, fullscreen); resolves with what it
//   returns. `host.send(name, ...args)`: the same, with no answer. On the page
//   both call it directly.
// - `host.handle(name, fn)`: the other way, a function the page runs with
//   `call` (geometry-nodes/editor.js sends its graph to its 3D view so).
// - `host.inWorker`: which this is.
//
// The module has started (and the page's fallback no longer applies) once it
// has run, including its top-level awaits. A module that avoids top-level
// await (Safari 14 cannot parse it) can export `ready`, a promise, instead.
//
// What it does not carry throws, naming the element and property, rather than
// quietly reading undefined. Reads are of the page as it was last told: there
// is no waiting on the page from a worker.
//
// Where a worker cannot draw (no OffscreenCanvas, or the module fails while
// starting in one: a browser without WebGL in workers), the module runs on
// the page instead, on a fresh canvas, with `host` the real page.
// `globalThis.__threersDemo` says which ran; `?gl=1` gives the worker WebGL2.

const OP = '__threersDemo';
const inWorker = typeof WorkerGlobalScope !== 'undefined' && globalThis instanceof WorkerGlobalScope;

/** The page's DOM as the example sees it: filled in below. On the global
 * object, as Safari makes the worker's own copy of this module and the one
 * the example imports two instances. */
export const host = (globalThis.__threersHost ??= {});

// Selectors whose matches every example may read: none needed declaring.
const DEFAULT_MEDIA = ['(prefers-reduced-motion: reduce)', '(prefers-color-scheme: dark)', '(prefers-color-scheme: light)'];

// Event fields worth carrying, when the event has them.
const EVENT_KEYS = [
    'pointerId', 'pointerType', 'isPrimary', 'button', 'buttons', 'clientX', 'clientY', 'pageX', 'pageY',
    'screenX', 'screenY', 'offsetX', 'offsetY', 'movementX', 'movementY', 'pressure', 'tangentialPressure',
    'width', 'height', 'tiltX', 'tiltY', 'twist', 'deltaX', 'deltaY', 'deltaZ', 'deltaMode',
    'ctrlKey', 'shiftKey', 'altKey', 'metaKey', 'key', 'code', 'keyCode', 'which', 'charCode', 'repeat',
    'location', 'detail', 'data', 'inputType', 'newState', 'oldState', 'newURL', 'oldURL', 'persisted',
    'message', 'filename', 'lineno', 'colno', 'timeStamp',
];
// What an element's copy in the worker holds.
const SNAP_KEYS = [
    'tagName', 'id', 'type', 'name', 'value', 'checked', 'disabled', 'hidden', 'className', 'selectedIndex',
    'open', 'min', 'max', 'step', 'placeholder', 'title', 'href', 'src', 'tabIndex', 'readOnly',
    'clientWidth', 'clientHeight', 'offsetWidth', 'offsetHeight', 'offsetLeft', 'offsetTop',
    'scrollWidth', 'scrollHeight', 'scrollTop', 'scrollLeft', 'naturalWidth', 'naturalHeight',
    'currentTime', 'duration', 'paused', 'videoWidth', 'videoHeight', 'readyState',
    'selectionStart', 'selectionEnd', 'selectionDirection',
];
// Default prevented on the page for the worker, where preventDefault comes
// too late: the browser has acted on the event by then.
const PREVENT_ON_CANVAS = new Set(['wheel', 'contextmenu', 'touchstart', 'touchmove', 'dragover', 'drop', 'gesturestart', 'gesturechange']);
const PREVENT_ALWAYS = new Set(['submit', 'dragover', 'drop']);

// ===========================================================================
// The page
// ===========================================================================

const SOUNDS = new Map();
let nextSound = 1;

/** `host.sound(channels, sampleRate)`: a buffer of Float32Array channels,
 * played on the page by Web Audio from either side. Returns
 * `{ play(offset), stop(), close() }`. */
const soundWith = (send) => (channels, rate) => {
    const id = nextSound++;
    send('__soundLoad', id, channels, rate);
    return {
        play: (offset = 0) => send('__soundPlay', id, offset),
        stop: () => send('__soundStop', id),
        close: () => send('__soundClose', id),
    };
};

// What the page does for an example in a worker, without it giving a handler.
const BUILTIN = {
    /** Save `blob` as a file named `name`. */
    __download(blob, name) {
        const a = document.createElement('a');
        a.href = URL.createObjectURL(blob);
        a.download = name;
        a.click();
        setTimeout(() => URL.revokeObjectURL(a.href), 1000);
    },
    /** Put `text` on the clipboard. */
    __copyText: (text) => navigator.clipboard.writeText(text),
    /** The clipboard's text. */
    __readText: () => navigator.clipboard.readText(),
    // A sound buffer, played on the page (Web Audio is the page's alone).
    __soundLoad(id, channels, rate) {
        const ctx = new AudioContext();
        const buffer = ctx.createBuffer(channels.length, channels[0].length, rate);
        channels.forEach((c, i) => buffer.copyToChannel(c, i));
        SOUNDS.set(id, { ctx, buffer, source: null });
    },
    __soundPlay(id, offset = 0, onEnded = false) {
        const s = SOUNDS.get(id);
        if (!s) return;
        BUILTIN.__soundStop(id);
        const source = s.ctx.createBufferSource();
        source.buffer = s.buffer;
        source.connect(s.ctx.destination);
        source.start(0, Math.min(offset, s.buffer.duration));
        s.source = source;
    },
    __soundStop(id) {
        const s = SOUNDS.get(id);
        if (s?.source) { s.source.onended = null; s.source.stop(); s.source = null; }
    },
    __soundClose(id) {
        BUILTIN.__soundStop(id);
        SOUNDS.get(id)?.ctx.close();
        SOUNDS.delete(id);
    },
    /** A CSS custom property's value on the root element (or `selector`'s). */
    __cssVar: (name, selector) => getComputedStyle(selector ? document.querySelector(selector) : document.documentElement).getPropertyValue(name).trim(),
};

// What a module on the page registered with `host.handle`.
const pageHandles = new Map();

function pageHost(handlers = {}) {
    return {
        handle: (name, fn) => { pageHandles.set(name, fn); },
        download: BUILTIN.__download,
        copyText: BUILTIN.__copyText,
        readText: BUILTIN.__readText,
        cssVar: async (name, selector) => BUILTIN.__cssVar(name, selector),
        sound: soundWith((name, ...a) => BUILTIN[name](...a)),
        inWorker: false,
        document: globalThis.document,
        window: globalThis.window,
        get location() { return globalThis.location; },
        get localStorage() { try { return globalThis.localStorage; } catch (_) { return null; } },
        call: async (name, ...args) => {
            const fn = handlers[name];
            if (!fn) throw new Error(`host.call: the page gave no handler '${name}'`);
            return fn(...args);
        },
        send: (name, ...args) => {
            const fn = handlers[name];
            if (!fn) throw new Error(`host.send: the page gave no handler '${name}'`);
            fn(...args);
        },
        on: () => () => {},
        emit: () => {},
    };
}

if (!inWorker && typeof document !== 'undefined') Object.assign(host, pageHost());

/**
 * Page side: run the example module at `url` in a worker drawing into the
 * canvases `canvas` names (a selector or a list), or on the page where it
 * cannot. Options: `select` (selectors whose matches the example reads, as
 * lists, in a worker), `media` (media queries it asks matchMedia), `handlers`
 * (functions `host.call` reaches), `worker: false` (always on the page),
 * `onEvent(name, data)` (what the example sends with `host.emit`).
 * Resolves with `{ inWorker, worker? }` once the module has run its top level.
 */
export async function runDemo(url, options = {}) {
    const { handlers = {} } = options;
    watchForTraps(showStopped);
    const sels = [].concat(options.canvas ?? 'canvas');
    let canvases = sels.map((s) => document.querySelector(s));
    const params = new URLSearchParams(location.search);
    const wanted = options.worker !== false && params.get('worker') !== '0';
    const able = typeof OffscreenCanvas !== 'undefined' && typeof Worker !== 'undefined'
        && canvases.every((c) => c?.transferControlToOffscreen);
    let why = !wanted ? 'asked to (worker: false, or ?worker=0)' : !able ? 'no OffscreenCanvas' : null;
    if (wanted && able) {
        try {
            const r = await startInWorker(url, sels, canvases, options);
            globalThis.__threersDemo = { inWorker: true };
            return r;
        } catch (e) {
            console.info(`threers: ${url.pathname ?? url} runs on the page —`, e?.message ?? e);
            why = String(e?.message ?? e);
            // the canvases are the worker's now: fresh ones in their places
            canvases = canvases.map((c) => { const f = c.cloneNode(false); c.replaceWith(f); return f; });
        }
    }
    Object.assign(host, pageHost(handlers));
    if (options.onEvent) host.emit = (name, data) => options.onEvent(name, data);
    // where it ran, for tests and the console
    globalThis.__threersDemo = { inWorker: false, why };
    await (await import(String(url))).ready;
    return {
        inWorker: false,
        call: async (name, ...args) => {
            const fn = pageHandles.get(name);
            if (!fn) throw new Error(`call: the module registered no handler '${name}' (host.handle)`);
            return fn(...args);
        },
    };
}

// A panic in wasm ends the module: its state is half changed and every later
// call into it fails, while the page still looks alive. Said on the page, with
// a way out, rather than left to read as a hang. Only a trap nobody caught
// counts (a caller that recovers from one hears of it itself); an ordinary
// JavaScript error does not stop a page.
function watchForTraps(tell) {
    const look = (e) => {
        if (e instanceof WebAssembly.RuntimeError) tell(String(e.message));
    };
    addEventListener('error', (e) => look(e.error));
    addEventListener('unhandledrejection', (e) => look(e.reason));
}

let stopped = false;
function showStopped(message) {
    if (stopped) return;
    stopped = true;
    console.error(`threers: the wasm module stopped (${message}); nothing on this page responds until it is reloaded`);
    const bar = document.createElement('div');
    bar.id = 'threers-stopped';
    bar.setAttribute('role', 'alert');
    bar.style.cssText = 'position:fixed;left:50%;top:16px;transform:translateX(-50%);z-index:2147483647;box-sizing:border-box;max-width:calc(100vw - 32px);'
        + 'display:flex;gap:12px;align-items:center;padding:10px 12px 10px 16px;border-radius:10px;background:#7f1d1d;color:#fff;'
        + 'font:14px/1.4 system-ui,sans-serif;box-shadow:0 8px 30px rgba(0,0,0,.35)';
    const text = document.createElement('span');
    text.textContent = 'This page crashed and has stopped responding. The console says why.';
    const reload = document.createElement('button');
    reload.type = 'button';
    reload.textContent = 'Reload';
    reload.style.cssText = 'flex:none;padding:6px 12px;border:0;border-radius:6px;background:#fff;color:#7f1d1d;font:600 14px system-ui,sans-serif;cursor:pointer';
    reload.addEventListener('click', () => location.reload());
    bar.append(text, reload);
    document.body.append(bar);
}

// The selectors and media queries a module's source names as literals, so the
// page answers them ahead and they need no declaring.
async function literalQueries(url) {
    const found = { select: [], media: [] };
    try {
        const src = await (await fetch(url)).text();
        for (const m of src.matchAll(/querySelector(?:All)?\(\s*(['"`])((?:(?!\1)[^\\$])+)\1\s*\)/g)) found.select.push(m[2]);
        for (const m of src.matchAll(/matchMedia\(\s*(['"`])((?:(?!\1)[^\\$])+)\1\s*\)/g)) found.media.push(m[2]);
    } catch (_) { /* declared ones only */ }
    return found;
}

async function startInWorker(url, sels, canvases, options) {
    const { handlers = {}, onEvent, globals = false } = options;
    const literal = await literalQueries(url);
    const select = [...new Set([...(options.select ?? []), ...literal.select])];
    const media = [...new Set([...(options.media ?? []), ...literal.media])];
    const worker = new Worker(new URL('./demo-host.js', import.meta.url), { type: 'module' });
    // handle -> element: '#id' for elements with an id, '@…' for the rest
    const elements = new Map();
    const handleOf = new WeakMap();
    let next = 1;
    const handle = (el, preferred) => {
        if (!el) return null;
        let h = handleOf.get(el);
        if (h) return h;
        h = preferred ?? (el.id && !elements.has('#' + el.id) ? '#' + el.id : '@p' + next++);
        elements.set(h, el);
        handleOf.set(el, h);
        return h;
    };
    const snap = (el) => {
        const s = {};
        for (const k of SNAP_KEYS) {
            const v = el[k];
            if (v !== undefined && v !== null && typeof v !== 'object' && typeof v !== 'function') s[k] = v;
        }
        s.dataset = { ...el.dataset };
        s.attrs = {};
        for (const a of el.attributes ?? []) if (a.value.length < 512) s.attrs[a.name] = a.value;
        // text: of a leaf, or short
        const t = el.textContent ?? '';
        if (t.length <= 4096) s.textContent = t;
        if (el.getBoundingClientRect) {
            const r = el.getBoundingClientRect();
            s.rect = { x: r.x, y: r.y, left: r.left, top: r.top, right: r.right, bottom: r.bottom, width: r.width, height: r.height };
        }
        if (el.tagName === 'SELECT') s.options = [...el.options].map((o) => ({ value: o.value, text: o.text, selected: o.selected }));
        return s;
    };
    // An element's neighbours, one step: parent, siblings and children, as
    // handles (and copies of them), so `el.nextElementSibling.textContent = …`
    // reaches the page from a worker.
    const related = (el, out) => {
        const rel = {};
        const add = (k, x) => { if (!x) return null; const h = handle(x); out[h] ??= snap(x); return h; };
        rel.parentElement = add('parentElement', el.parentElement);
        rel.nextElementSibling = add('next', el.nextElementSibling);
        rel.previousElementSibling = add('prev', el.previousElementSibling);
        rel.firstElementChild = add('first', el.firstElementChild);
        rel.lastElementChild = add('last', el.lastElementChild);
        rel.children = el.children.length <= 64 ? [...el.children].map((c) => add('child', c)) : null;
        return rel;
    };
    const snapAll = () => {
        const out = {};
        const ided = [...document.querySelectorAll('[id]')];
        for (const el of ided) out[handle(el)] = snap(el);
        for (const el of ided) out[handle(el)].rel = related(el, out);
        for (const c of canvases) { out[handle(c)] = snap(c); if (c.parentElement) out[handle(c.parentElement)] = snap(c.parentElement); }
        out['@body'] = snap(document.body);
        out['@html'] = snap(document.documentElement);
        return out;
    };
    elements.set('@body', document.body); handleOf.set(document.body, '@body');
    elements.set('@html', document.documentElement); handleOf.set(document.documentElement, '@html');
    const canvasHandles = canvases.map((c) => handle(c));
    const parents = canvases.map((c) => c.parentElement && handle(c.parentElement));
    const queries = {};
    for (const s of select) { try { queries[s] = [...document.querySelectorAll(s)].map((el) => handle(el)); } catch (_) { /* not a selector */ } }
    const mediaAll = [...new Set([...DEFAULT_MEDIA, ...media])];
    const mqs = Object.fromEntries(mediaAll.map((q) => [q, matchMedia(q)]));
    // The root's CSS custom properties (`--scene`, `--muted` …), by name from
    // the page's stylesheets, for getComputedStyle in the worker.
    let varNames = null;
    const rootVars = () => {
        if (!varNames) {
            varNames = new Set();
            const walk = (rules) => {
                for (const r of rules) {
                    if (r.style) for (const n of r.style) if (n.startsWith('--')) varNames.add(n);
                    if (r.cssRules) walk(r.cssRules);
                }
            };
            for (const sheet of document.styleSheets) { try { walk(sheet.cssRules); } catch (_) { /* another origin's */ } }
        }
        const cs = getComputedStyle(document.documentElement);
        return Object.fromEntries([...varNames].map((n) => [n, cs.getPropertyValue(n)]));
    };
    const winState = () => ({
        vars: rootVars(),
        innerWidth, innerHeight, devicePixelRatio, outerWidth, outerHeight, scrollX, scrollY,
        hidden: document.hidden, visibilityState: document.visibilityState,
        fullscreen: !!document.fullscreenElement, href: location.href,
        screen: { width: screen.width, height: screen.height, availWidth: screen.availWidth, availHeight: screen.availHeight, colorDepth: screen.colorDepth, pixelDepth: screen.pixelDepth, orientation: { type: screen.orientation?.type, angle: screen.orientation?.angle ?? 0 } },
        media: Object.fromEntries(Object.entries(mqs).map(([q, m]) => [q, m.matches])),
    });
    let storage = {};
    try { for (let i = 0; i < localStorage.length; i++) { const k = localStorage.key(i); storage[k] = localStorage.getItem(k); } } catch (_) { storage = null; }

    const post = (m, t) => worker.postMessage({ [OP]: m.op, ...m }, t ?? []);
    const resolve = (h) => {
        if (h === 'window') return window;
        if (h === 'document') return document;
        let el = elements.get(h);
        // made since the page started (by the page, or with markup)
        if (!el && h.startsWith('#')) {
            el = document.getElementById(h.slice(1));
            if (el) { elements.set(h, el); handleOf.set(el, h); }
        }
        if (!el) throw new Error(`threers: no element '${h}' on the page`);
        return el;
    };
    const unref = (v) => {
        if (v && typeof v === 'object' && v.__ref) return resolveOrCreate(v.__ref, v.tag, v.ns);
        if (v && typeof v === 'object' && v.__bitmap) {
            // a canvas drawn in the worker: a copy of it
            const c = document.createElement('canvas');
            c.width = v.__bitmap.width; c.height = v.__bitmap.height;
            c.getContext('bitmaprenderer').transferFromImageBitmap(v.__bitmap);
            Object.assign(c.style, v.style);
            if (v.className) c.className = v.className;
            return c;
        }
        return v;
    };
    const resolveOrCreate = (h, tag, ns) => {
        let el = elements.get(h);
        if (!el && tag) {
            el = ns ? document.createElementNS(ns, tag) : document.createElement(tag);
            elements.set(h, el); handleOf.set(el, h);
        }
        if (!el) return resolve(h);
        return el;
    };

    const serialise = (e, currentHandle) => {
        const o = { type: e.type };
        for (const k of EVENT_KEYS) {
            const v = e[k];
            if (v !== undefined && (typeof v !== 'object' || v === null) && typeof v !== 'function') o[k] = v;
        }
        const t = e.target;
        if (t && t.nodeType === 1) {
            o.target = handle(t);
            o.targetSnap = snap(t);
            if (t.files) o.targetSnap.files = [...t.files];
        }
        if (e.dataTransfer) o.dataTransfer = { files: [...(e.dataTransfer.files ?? [])], types: [...(e.dataTransfer.types ?? [])] };
        if (e.clipboardData) {
            o.clipboard = {
                text: e.clipboardData.getData('text/plain'),
                files: [...(e.clipboardData.items ?? [])].filter((i) => i.kind === 'file').map((i) => i.getAsFile()).filter(Boolean),
            };
        }
        // what has focus, for document.activeElement in the worker
        o.active = document.activeElement && document.activeElement !== document.body ? handle(document.activeElement) : null;
        if (e.error) o.error = String(e.error?.stack ?? e.error);
        if (e.reason !== undefined) o.reason = String(e.reason?.stack ?? e.reason);
        const cur = currentHandle && elements.get(currentHandle);
        if (cur?.nodeType === 1) o.currentSnap = snap(cur);
        return o;
    };

    const invokes = new Map();
    let invokeId = 1;
    const listening = new Set();
    const listen = (h, type, opts = {}) => {
        const key = h + ' ' + type;
        if (listening.has(key)) return;
        listening.add(key);
        const target = resolve(h);
        const isCanvas = canvasHandles.includes(h);
        const prevent = opts.prevent ?? (PREVENT_ALWAYS.has(type) || (isCanvas && PREVENT_ON_CANVAS.has(type)));
        // copy and cut: the worker's text goes on the clipboard after the event
        // (it cannot set the event's data in time), so the browser's own copy
        // is held back, unless a field of the page's has the focus
        const editable = (el) => el && (el.isContentEditable || /^(INPUT|TEXTAREA)$/.test(el.tagName));
        const clip = type === 'copy' || type === 'cut';
        target.addEventListener(type, (e) => {
            if (prevent || (clip && !editable(document.activeElement))) e.preventDefault();
            // drags on a canvas keep reaching it outside it, as they would
            // after the worker's setPointerCapture, which comes too late
            if (isCanvas && type === 'pointerdown') { try { target.setPointerCapture(e.pointerId); } catch (_) { /* gone */ } }
            if (type === 'resize' || type === 'scroll') post({ op: 'win', win: winState(), sizes: sizes() });
            post({ op: 'event', h, event: serialise(e, h) });
        }, { passive: !prevent, capture: !!opts.capture });
    };

    // sizes of the canvases and every element with an id, for clientWidth and
    // getBoundingClientRect in the worker
    const sizes = () => {
        const out = {};
        for (const [h, el] of elements) {
            if (!el.isConnected || !el.getBoundingClientRect) continue;
            const r = el.getBoundingClientRect();
            out[h] = { clientWidth: el.clientWidth, clientHeight: el.clientHeight, offsetWidth: el.offsetWidth, offsetHeight: el.offsetHeight,
                rect: { x: r.x, y: r.y, left: r.left, top: r.top, right: r.right, bottom: r.bottom, width: r.width, height: r.height } };
        }
        return out;
    };
    let sizePending = false;
    const sendSizes = () => {
        if (sizePending) return;
        sizePending = true;
        requestAnimationFrame(() => { sizePending = false; post({ op: 'win', win: winState(), sizes: sizes() }); });
    };
    addEventListener('resize', sendSizes, { passive: true });
    addEventListener('scroll', sendSizes, { passive: true, capture: true });
    document.addEventListener('visibilitychange', () => post({ op: 'win', win: winState() }));
    // a theme switched on the root changes its custom properties
    new MutationObserver(() => post({ op: 'win', win: winState() }))
        .observe(document.documentElement, { attributes: true, attributeFilter: ['class', 'data-theme', 'data-ui', 'style'] });
    document.addEventListener('fullscreenchange', () => post({ op: 'win', win: winState(), sizes: sizes() }));
    addEventListener('hashchange', () => post({ op: 'win', win: winState() }));
    addEventListener('popstate', () => post({ op: 'win', win: winState() }));
    for (const m of Object.values(mqs)) m.addEventListener?.('change', () => post({ op: 'win', win: winState() }));

    const observers = new Map();
    const observe = (kind, id, h, on) => {
        let o = observers.get(id);
        if (!on) { o?.disconnect(); observers.delete(id); return; }
        if (!o) {
            const send = (entries) => post({ op: 'observed', id, sizes: sizes(), entries: entries.map((e) => ({
                target: handle(e.target),
                isIntersecting: e.isIntersecting, intersectionRatio: e.intersectionRatio,
                contentRect: e.contentRect && { x: e.contentRect.x, y: e.contentRect.y, width: e.contentRect.width, height: e.contentRect.height, top: e.contentRect.top, left: e.contentRect.left },
                contentBoxSize: e.contentBoxSize && [...e.contentBoxSize].map((s) => ({ inlineSize: s.inlineSize, blockSize: s.blockSize })),
                devicePixelContentBoxSize: e.devicePixelContentBoxSize && [...e.devicePixelContentBoxSize].map((s) => ({ inlineSize: s.inlineSize, blockSize: s.blockSize })),
            })) });
            o = kind === 'resize' ? new ResizeObserver(send) : new IntersectionObserver(send);
            observers.set(id, o);
        }
        const el = resolve(h);
        if (kind === 'resize') { try { o.observe(el, { box: 'device-pixel-content-box' }); } catch (_) { o.observe(el); } } else o.observe(el);
    };

    const apply = (m) => {
        switch (m[OP]) {
            case 'listen': listen(m.h, m.type, m.opts); break;
            case 'set': resolveOrCreate(m.h, m.tag, m.ns)[m.k] = unref(m.v); break;
            case 'style': {
                const st = resolveOrCreate(m.h, m.tag, m.ns).style;
                if (m.k.includes('-')) st.setProperty(m.k, m.v); else st[m.k] = m.v;
                break;
            }
            case 'class': resolveOrCreate(m.h, m.tag, m.ns).classList[m.method](...m.args); break;
            case 'dataset': resolveOrCreate(m.h, m.tag, m.ns).dataset[m.k] = m.v; break;
            case 'create': resolveOrCreate(m.h, m.tag, m.ns); break;
            case 'call': {
                const el = m.h === 'history' ? history : m.h === 'storage' ? localStorage : m.h === 'location' ? location
                    : m.h === 'window' ? window : m.h === 'document' ? document : resolveOrCreate(m.h, m.tag, m.ns);
                let result;
                try {
                    result = el[m.method](...m.args.map(unref));
                    if (result && typeof result === 'object' && result.nodeType) result = undefined;
                } catch (e) {
                    if (m.id) post({ op: 'reply', id: m.id, error: String(e?.message ?? e) });
                    else console.warn(`threers worker → page: ${m.h}.${m.method}:`, e);
                    break;
                }
                if (m.method === 'pushState' || m.method === 'replaceState') post({ op: 'win', win: winState() });
                if (m.id) Promise.resolve(result).then((r) => post({ op: 'reply', id: m.id, result: r }), (e) => post({ op: 'reply', id: m.id, error: String(e?.message ?? e) }));
                break;
            }
            case 'observe': observe(m.kind, m.id, m.h, m.on); break;
            case 'handler': {
                const fn = handlers[m.name] ?? BUILTIN[m.name];
                Promise.resolve()
                    .then(() => { if (!fn) throw new Error(`host.call: the page gave no handler '${m.name}'`); return fn(...m.args); })
                    .then((r) => m.id && post({ op: 'reply', id: m.id, result: r }), (e) => m.id && post({ op: 'reply', id: m.id, error: String(e?.message ?? e) }));
                break;
            }
            case 'emit': onEvent?.(m.name, m.data); break;
            case 'expose':
                if (m.value.__fn) window[m.k] = (...args) => new Promise((ok, fail) => { const id = invokeId++; invokes.set(id, { ok, fail }); post({ op: 'invoke', id, k: m.k, args }); });
                else window[m.k] = m.value.v;
                break;
            case 'invoked': {
                const p = invokes.get(m.id);
                invokes.delete(m.id);
                if ('error' in m) p?.fail(new Error(m.error)); else p?.ok(m.result);
                break;
            }
            case 'title': document.title = m.v; break;
            case 'stopped': showStopped(m.message); break;
        }
    };

    return new Promise((ok, fail) => {
        let started = false;
        worker.onerror = (e) => { if (!started) { worker.terminate(); fail(new Error(e.message || 'the worker failed to load')); } else console.error('threers worker:', e.message); };
        worker.onmessage = ({ data }) => {
            if (!data || data[OP] === undefined) return;
            if (data[OP] === 'started') {
                started = true;
                ok({
                    inWorker: true, worker,
                    /** Run what the module registered with `host.handle(name, fn)`; resolves with its result. */
                    call: (name, ...args) => new Promise((res, rej) => {
                        const id = invokeId++;
                        invokes.set(id, { ok: res, fail: rej });
                        post({ op: 'invoke', id, k: name, args });
                    }),
                });
                return;
            }
            if (data[OP] === 'failed') {
                if (!started) { worker.terminate(); fail(new Error(data.error)); }
                return;
            }
            try { apply(data); } catch (e) { console.warn('threers worker → page:', e); }
        };
        const offs = canvases.map((c) => c.transferControlToOffscreen());
        post({
            op: 'init', module: String(url), globals, canvases: canvasHandles, parents, sels, offs, snapshot: snapAll(), queries,
            win: winState(), sizes: sizes(), storage, timeOrigin: performance.timeOrigin,
        }, offs);
    });
}

// ===========================================================================
// The worker
// ===========================================================================

if (inWorker && !globalThis.__threersHostListening) {
    globalThis.__threersHostListening = true;
    const init = ({ data }) => {
        if (!data || data[OP] !== 'init') return;
        removeEventListener('message', init);
        watchForTraps((message) => postMessage({ [OP]: 'stopped', message }));
        workerHost(data);
        // started once the module has run, top-level awaits and an exported
        // `ready` promise included
        import(data.module).then((m) => m.ready).then(
            () => { host._exposeGlobals(); postMessage({ [OP]: 'started' }); },
            (e) => { console.error(e); postMessage({ [OP]: 'failed', error: String(e?.stack ?? e) }); },
        );
    };
    addEventListener('message', init);
}

function workerHost(init) {
    const post = (m, t) => postMessage({ [OP]: m.op, ...m }, t ?? []);
    const snaps = init.snapshot;          // handle -> what the element held
    const queries = init.queries;         // selector -> handles
    let win = init.win;
    const pageURL = () => new URL(win.href);
    const pending = new Map();
    let nextId = 1;
    const ask = (m) => new Promise((ok, fail) => { const id = nextId++; pending.set(id, { ok, fail }); post({ ...m, id }); });

    // ---- listeners, for every target the page forwards events from --------
    const registry = new Map();           // handle -> Map(type -> Set of { fn, once })
    const addListener = (h, type, fn, opts) => {
        if (!fn) return;
        let types = registry.get(h);
        if (!types) registry.set(h, types = new Map());
        let set = types.get(type);
        if (!set) types.set(type, set = new Set());
        for (const l of set) if (l.fn === fn) return;
        set.add({ fn, once: typeof opts === 'object' && !!opts?.once });
        if (h === 'self') return;
        post({ op: 'listen', h, type, opts: typeof opts === 'object' && opts ? { prevent: opts.prevent, capture: opts.capture } : {} });
    };
    const removeListener = (h, type, fn) => {
        const set = registry.get(h)?.get(type);
        if (set) for (const l of set) if (l.fn === fn) set.delete(l);
    };
    const dispatch = (h, ev, thisArg) => {
        const set = registry.get(h)?.get(ev.type);
        if (!set) return;
        for (const l of [...set]) {
            if (l.once) set.delete(l);
            try { typeof l.fn === 'function' ? l.fn.call(thisArg, ev) : l.fn.handleEvent(ev); } catch (e) { reportError?.(e) ?? console.error(e); }
        }
    };

    // ---- elements ----------------------------------------------------------
    const remotes = new Map();
    let made = 1;
    const SETTABLE = new Set(['textContent', 'innerHTML', 'innerText', 'value', 'checked', 'disabled', 'hidden', 'className',
        'title', 'href', 'src', 'download', 'open', 'selectedIndex', 'min', 'max', 'step', 'placeholder', 'id', 'tabIndex',
        'indeterminate', 'scrollTop', 'scrollLeft', 'type', 'name', 'htmlFor', 'alt', 'target', 'rel', 'width', 'height',
        'currentTime', 'playbackRate', 'muted', 'loop', 'autoplay', 'controls', 'volume', 'readOnly', 'accept', 'multiple',
        'colSpan', 'rowSpan', 'label', 'selected', 'draggable', 'contentEditable', 'spellcheck', 'role', 'ariaLabel',
        'ariaPressed', 'ariaExpanded', 'ariaHidden', 'ariaChecked', 'ariaSelected', 'ariaValueNow', 'ariaCurrent', 'lang', 'dir', 'onclick',
        'content', 'srcdoc', 'action', 'method', 'poster', 'preload', 'crossOrigin', 'size', 'cols', 'rows', 'wrap', 'maxLength',
        'pattern', 'required', 'autofocus', 'inputMode', 'enterKeyHint', 'autocomplete', 'autocapitalize', 'defaultValue', 'media']);
    // An element as the page knows it. A canvas made here (an OffscreenCanvas)
    // goes as a copy of what it holds now: draw it, then append it.
    const refOf = (v, transfer) => {
        if (v && v.__handle) return { __ref: v.__handle, tag: v.__tag, ns: v.__ns };
        if (typeof OffscreenCanvas !== 'undefined' && v instanceof OffscreenCanvas && !v.__handle) {
            const bitmap = v.transferToImageBitmap();
            transfer?.push(bitmap);
            return { __bitmap: bitmap, style: v.style ? { ...v.style } : {}, className: v.className ?? '' };
        }
        return v;
    };
    const describe = (h) => h.startsWith('#') ? `document.getElementById('${h.slice(1)}')` : `an element (${h})`;

    const remote = (h, tag, ns) => {
        let r = remotes.get(h);
        if (r) return r;
        const snap = snaps[h] ?? (snaps[h] = tag ? { tagName: tag.toUpperCase(), dataset: {}, attrs: {} } : { dataset: {}, attrs: {} });
        snap.dataset ??= {}; snap.attrs ??= {};
        const ident = { h, tag, ns };
        const send = (m) => post({ ...m, ...ident });
        const styleCache = {};
        const style = new Proxy(styleCache, {
            get(_, k) {
                if (k === 'setProperty') return (n, v) => { styleCache[n] = v; send({ op: 'style', k: n, v: String(v ?? '') }); };
                if (k === 'removeProperty') return (n) => { delete styleCache[n]; send({ op: 'style', k: n, v: '' }); };
                if (k === 'getPropertyValue') return (n) => styleCache[n] ?? '';
                if (k === 'cssText') return Object.entries(styleCache).map(([a, b]) => `${a}: ${b}`).join('; ');
                return typeof k === 'string' ? (styleCache[k] ?? '') : undefined;
            },
            set(_, k, v) {
                if (k === 'cssText') { send({ op: 'set', k: 'style', v: String(v) }); return true; }
                styleCache[k] = v; send({ op: 'style', k, v: v == null ? '' : String(v) }); return true;
            },
        });
        const classes = () => new Set((snap.className ?? '').split(/\s+/).filter(Boolean));
        const setClasses = (s) => { snap.className = [...s].join(' '); };
        const classList = {
            add: (...c) => { const s = classes(); c.forEach((x) => s.add(x)); setClasses(s); send({ op: 'class', method: 'add', args: c }); },
            remove: (...c) => { const s = classes(); c.forEach((x) => s.delete(x)); setClasses(s); send({ op: 'class', method: 'remove', args: c }); },
            toggle: (c, force) => {
                const s = classes();
                const on = force === undefined ? !s.has(c) : !!force;
                if (on) s.add(c); else s.delete(c);
                setClasses(s);
                send({ op: 'class', method: 'toggle', args: [c, on] });
                return on;
            },
            contains: (c) => classes().has(c),
            replace: (a, b) => { const s = classes(); const had = s.delete(a); if (had) s.add(b); setClasses(s); send({ op: 'class', method: 'replace', args: [a, b] }); return had; },
            get length() { return classes().size; },
            get value() { return snap.className ?? ''; },
            [Symbol.iterator]: () => classes()[Symbol.iterator](),
        };
        const dataset = new Proxy(snap.dataset, {
            set(t, k, v) { t[k] = String(v); send({ op: 'dataset', k, v: String(v) }); return true; },
            deleteProperty(t, k) { delete t[k]; send({ op: 'call', method: 'removeAttribute', args: ['data-' + String(k).replace(/[A-Z]/g, (c) => '-' + c.toLowerCase())] }); return true; },
        });
        const call = (method, args = []) => {
            const transfer = [];
            post({ op: 'call', method, args: args.map((a) => refOf(a, transfer)), ...ident }, transfer);
        };
        const query = (sel, all) => {
            const full = h.startsWith('#') ? `${h} ${sel}` : sel;
            const hs = queries[full] ?? queries[sel];
            if (!hs) throw new Error(`${describe(h)}.querySelector${all ? 'All' : ''}('${sel}'): name '${full}' in runDemo's \`select\` to read it in a worker`);
            return all ? hs.map((x) => remote(x)) : (hs[0] ? remote(hs[0]) : null);
        };
        const methods = {
            addEventListener: (type, fn, opts) => addListener(h, type, fn, opts),
            removeEventListener: (type, fn) => removeListener(h, type, fn),
            dispatchEvent: (ev) => { dispatch(h, ev, r); return true; },
            setAttribute: (n, v) => { snap.attrs[n] = String(v); if (n === 'class') snap.className = String(v); call('setAttribute', [n, String(v)]); },
            getAttribute: (n) => snap.attrs[n] ?? null,
            hasAttribute: (n) => n in snap.attrs,
            removeAttribute: (n) => { delete snap.attrs[n]; call('removeAttribute', [n]); },
            toggleAttribute: (n, force) => { const on = force === undefined ? !(n in snap.attrs) : !!force; if (on) snap.attrs[n] = ''; else delete snap.attrs[n]; call('toggleAttribute', [n, on]); return on; },
            append: (...c) => { (snap.made ??= []).push(...c.filter((x) => x?.__handle)); call('append', c); },
            appendChild: (c) => { if (c?.__handle) (snap.made ??= []).push(c); call('appendChild', [c]); return c; },
            prepend: (...c) => call('prepend', c),
            before: (...c) => call('before', c),
            after: (...c) => call('after', c),
            replaceWith: (...c) => call('replaceWith', c),
            replaceChildren: (...c) => call('replaceChildren', c),
            insertBefore: (c, ref) => { call('insertBefore', [c, ref ?? null]); return c; },
            removeChild: (c) => { call('removeChild', [c]); return c; },
            remove: () => call('remove'),
            // a select's option, made with `new Option` or createElement
            add: (opt, before) => {
                const o = remotes.get(opt?.__handle);
                const os = snaps[opt.__handle] ?? {};
                (snap.options ??= []).push({ value: os.value ?? os.textContent ?? '', text: os.textContent ?? '', selected: !!os.selected });
                if (snap.value === undefined || snap.options.length === 1) snap.value = snap.options[0].value;
                call('add', before === undefined ? [o ?? opt] : [o ?? opt, before]);
            },
            insertAdjacentHTML: (where, html) => call('insertAdjacentHTML', [where, html]),
            insertAdjacentElement: (where, el) => { call('insertAdjacentElement', [where, el]); return el; },
            insertAdjacentText: (where, t) => call('insertAdjacentText', [where, t]),
            click: () => call('click'), focus: (o) => call('focus', o ? [o] : []), blur: () => call('blur'),
            select: () => call('select'),
            setSelectionRange: (a, b, dir = 'none') => {
                Object.assign(snap, { selectionStart: a, selectionEnd: b, selectionDirection: dir });
                call('setSelectionRange', [a, b, dir]);
            }, scrollIntoView: (o) => call('scrollIntoView', o === undefined ? [] : [o]),
            showModal: () => { snap.open = true; call('showModal'); }, show: () => { snap.open = true; call('show'); }, close: (v) => { snap.open = false; call('close', v === undefined ? [] : [v]); },
            play: () => { snap.paused = false; return ask({ op: 'call', ...ident, method: 'play', args: [] }); },
            pause: () => { snap.paused = true; call('pause'); }, load: () => call('load'),
            requestFullscreen: () => ask({ op: 'call', ...ident, method: 'requestFullscreen', args: [] }),
            setPointerCapture: () => {}, releasePointerCapture: () => {}, hasPointerCapture: () => false,
            getBoundingClientRect: () => ({ ...(snap.rect ?? { x: 0, y: 0, left: 0, top: 0, right: 0, bottom: 0, width: 0, height: 0 }) }),
            getClientRects: () => [methods.getBoundingClientRect()],
            querySelector: (s) => query(s, false),
            querySelectorAll: (s) => query(s, true),
            getRootNode: () => host.document,
            contains: (o) => o === r,
            matches: (s) => { if (s.startsWith('.') && !/[\s>:[#]/.test(s.slice(1))) return classes().has(s.slice(1)); throw new Error(`${describe(h)}.matches('${s}'): only '.class' is known in a worker`); },
            animate: (...a) => call('animate', a),
            checkValidity: () => true,
            reportValidity: () => true,
        };
        r = new Proxy(Object.create(null), {
            get(_, k) {
                if (typeof k === 'symbol' || k === 'then' || k === 'toJSON') return undefined;
                if (k === '__handle') return h;
                if (k === '__tag') return tag;
                if (k === '__ns') return ns;
                if (k in methods) return methods[k];
                if (k === 'style') return style;
                if (k === 'classList') return classList;
                if (k === 'dataset') return dataset;
                if (k === 'nodeType') return 1;
                if (k === 'isConnected') return true;
                if (k === 'ownerDocument') return host.document;
                if (k === 'files') return snap.files ?? null;
                // a label's `for` (a string), an output's (a token list): both
                if (k === 'htmlFor') { const v = snap.attrs.for ?? ''; return Object.assign(new String(v), { value: v }); }
                if (k === 'children') {
                    if (snap.unknownChildren) throw new Error(`${describe(h)}.children: set from innerHTML, unknown in a worker`);
                    const page = snap.rel?.children;
                    if (snap.rel && !page) throw new Error(`${describe(h)}.children: too many to copy to a worker`);
                    return [...(page ?? []).map((x) => element(x)), ...(snap.made ?? [])];
                }
                if (snap.rel && k in snap.rel) return snap.rel[k] ? element(snap.rel[k]) : null;
                if (k === 'options' || k === 'selectedOptions') {
                    // a select's options, as plain copies; the chosen one by value
                    const opts = (snap.options ?? []).map((o) => ({ ...o, textContent: o.text, label: o.text, selected: o.value === snap.value }));
                    return k === 'options' ? opts : opts.filter((o) => o.selected);
                }
                if (k === 'valueAsNumber') return snap.valueAsNumber ?? (snap.value === '' || snap.value == null ? NaN : Number(snap.value));
                if (k === 'tagName' || k === 'nodeName') return snap.tagName ?? (tag ? tag.toUpperCase() : undefined);
                if (k === 'localName') return (snap.tagName ?? tag ?? '').toLowerCase();
                if (k in snap) return snap[k];
                if (k.startsWith('on')) return null;
                if (SETTABLE.has(k) || SNAP_KEYS.includes(k)) return k === 'textContent' || k === 'innerHTML' || k === 'innerText' || k === 'value' || k === 'className' ? '' : undefined;
                throw new Error(`${describe(h)}.${k} is not readable from a worker (see web/demo-host.js)`);
            },
            set(_, k, v) {
                if (k === 'valueAsNumber') { snap.value = String(v); snap.valueAsNumber = v; send({ op: 'set', k: 'value', v: String(v) }); return true; }
                if (k === 'style') { send({ op: 'set', k: 'style', v: String(v) }); return true; }
                if (k.startsWith('on') && typeof v === 'function') { addListener(h, k.slice(2), v); return true; }
                if (!SETTABLE.has(k)) throw new Error(`${describe(h)}.${k} = …: not carried to the page from a worker (see web/demo-host.js)`);
                snap[k] = v;
                // found by its id from here on, as on the page
                if (k === 'id' && v) remotes.set('#' + v, r);
                if (k === 'textContent' || k === 'innerText' || k === 'innerHTML') {
                    snap.textContent = k === 'innerHTML' ? undefined : String(v);
                    // the children are gone, and any from markup unknown here
                    if (snap.rel) snap.rel.children = [];
                    snap.made = [];
                    snap.unknownChildren = k === 'innerHTML' && /<[a-z]/i.test(String(v));
                }
                send({ op: 'set', k, v: refOf(v) });
                return true;
            },
            has(_, k) { return k in methods || k in snap || k === 'style' || k === 'classList' || k === 'dataset' || SETTABLE.has(k); },
        });
        remotes.set(h, r);
        return r;
    };

    // ---- canvases: the OffscreenCanvas, standing in for the element --------
    const canvasByHandle = new Map();
    init.canvases.forEach((h, i) => {
        const off = init.offs[i];
        const snap = snaps[h];
        const el = remote(h);
        for (const k of ['style', 'classList', 'dataset']) Object.defineProperty(off, k, { get: () => el[k], configurable: true });
        // methods: plain properties, so a page may wrap them (canvas.focus = …)
        for (const k of ['setAttribute', 'getAttribute', 'removeAttribute', 'hasAttribute', 'toggleAttribute', 'focus', 'blur', 'requestFullscreen', 'remove', 'click']) {
            Object.defineProperty(off, k, { value: el[k], writable: true, configurable: true });
        }
        const nativeAdd = off.addEventListener.bind(off), nativeRemove = off.removeEventListener.bind(off);
        Object.assign(off, {
            addEventListener(type, fn, opts) { if (type === 'contextlost' || type === 'contextrestored') return nativeAdd(type, fn, opts); addListener(h, type, fn, opts); },
            removeEventListener(type, fn, opts) { nativeRemove(type, fn, opts); removeListener(h, type, fn); },
            setPointerCapture() {}, releasePointerCapture() {}, hasPointerCapture: () => false,
            getBoundingClientRect: () => ({ ...(snap.rect ?? { x: 0, y: 0, left: 0, top: 0, right: off.width, bottom: off.height, width: off.width, height: off.height }) }),
            getClientRects() { return [this.getBoundingClientRect()]; },
            getRootNode: () => host.document,
            contains: (o) => o === off,
            closest: () => null,
        });
        for (const k of ['clientWidth', 'clientHeight', 'offsetWidth', 'offsetHeight', 'offsetLeft', 'offsetTop', 'id', 'className', 'tabIndex', 'title']) {
            Object.defineProperty(off, k, { get: () => snap[k] ?? (k === 'clientWidth' || k === 'offsetWidth' ? off.width : k === 'clientHeight' || k === 'offsetHeight' ? off.height : undefined), set: (v) => { el[k] = v; }, configurable: true });
        }
        Object.defineProperty(off, 'ownerDocument', { get: () => host.document, configurable: true });
        Object.defineProperty(off, 'isConnected', { value: true, configurable: true });
        Object.defineProperty(off, 'nodeType', { value: 1, configurable: true });
        Object.defineProperty(off, 'tagName', { value: 'CANVAS', configurable: true });
        const parent = init.parents[i];
        Object.defineProperty(off, 'parentElement', { get: () => parent ? remote(parent) : null, configurable: true });
        Object.defineProperty(off, 'parentNode', { get: () => parent ? remote(parent) : null, configurable: true });
        Object.defineProperty(off, '__handle', { value: h, configurable: true });
        canvasByHandle.set(h, off);
    });
    const element = (h) => canvasByHandle.get(h) ?? remote(h);
    const byId = (id) => {
        const h = '#' + id;
        if (canvasByHandle.has(h)) return canvasByHandle.get(h);
        return snaps[h] || remotes.has(h) ? remote(h) : null;
    };
    const querySelector = (sel, all) => {
        const m = /^#([\w-]+)$/.exec(sel);
        if (m && !all) return byId(m[1]);
        const ci = init.sels.indexOf(sel);
        if (ci >= 0) return all ? [element(init.canvases[ci])] : element(init.canvases[ci]);
        if (sel === 'canvas' && init.canvases.length === 1) return all ? [element(init.canvases[0])] : element(init.canvases[0]);
        if (sel === 'body') return all ? [element('@body')] : element('@body');
        const hs = queries[sel];
        if (!hs) throw new Error(`document.querySelector${all ? 'All' : ''}('${sel}'): name it in runDemo's \`select\` to read it in a worker`);
        return all ? hs.map(element) : (hs[0] ? element(hs[0]) : null);
    };

    // ---- the event as the example sees it ------------------------------------
    let activeHandle = null;
    const makeEvent = (h, e, thisEl) => {
        const ev = { ...e };
        let stopped = false;
        ev.defaultPrevented = false;
        ev.preventDefault = () => { ev.defaultPrevented = true; };
        ev.stopPropagation = () => { stopped = true; };
        ev.stopImmediatePropagation = () => { stopped = true; };
        ev.composedPath = () => [thisEl];
        ev.getModifierState = (k) => ({ Shift: e.shiftKey, Control: e.ctrlKey, Alt: e.altKey, Meta: e.metaKey })[k] ?? false;
        ev.getCoalescedEvents = () => [ev];
        ev.getPredictedEvents = () => [];
        ev.currentTarget = thisEl;
        if (e.target) {
            if (e.targetSnap) {
                const s = snaps[e.target] ?? (snaps[e.target] = { dataset: {}, attrs: {} });
                Object.assign(s, e.targetSnap);
            }
            ev.target = element(e.target);
        } else ev.target = thisEl;
        if (e.currentSnap && snaps[h]) Object.assign(snaps[h], e.currentSnap);
        if ('active' in e) activeHandle = e.active;
        if (e.clipboard) {
            const items = e.clipboard.files.map((f) => ({ kind: 'file', type: f.type, getAsFile: () => f }));
            if (e.clipboard.text) items.push({ kind: 'string', type: 'text/plain', getAsString: (cb) => cb(e.clipboard.text), getAsFile: () => null });
            ev.clipboardData = {
                getData: (t) => (t === 'text/plain' || t === 'text' ? e.clipboard.text : ''),
                // written after the handlers, by the clipboard API
                setData: (t, v) => { if (t === 'text/plain' || t === 'text') ev._copied = String(v); },
                items, files: e.clipboard.files, types: e.clipboard.text ? ['text/plain'] : [],
            };
        }
        if (e.error !== undefined) ev.error = new Error(e.error);
        if (e.reason !== undefined) ev.reason = e.reason;
        Object.defineProperty(ev, '_stopped', { get: () => stopped });
        return ev;
    };

    // ---- window, document, location, storage -------------------------------
    const pageLocation = () => {
        const u = pageURL();
        return {
            href: u.href, origin: u.origin, protocol: u.protocol, host: u.host, hostname: u.hostname, port: u.port,
            pathname: u.pathname, search: u.search, hash: u.hash, toString: () => u.href,
            assign: (url) => post({ op: 'call', h: 'location', method: 'assign', args: [new URL(url, win.href).href] }),
            replace: (url) => post({ op: 'call', h: 'location', method: 'replace', args: [new URL(url, win.href).href] }),
            reload: () => post({ op: 'call', h: 'history', method: 'go', args: [0] }),
        };
    };
    const history = {
        pushState: (s, t, u) => { if (u !== undefined) win.href = new URL(u, win.href).href; post({ op: 'call', h: 'history', method: 'pushState', args: [s ?? null, t ?? '', u === undefined ? undefined : String(u)] }); },
        replaceState: (s, t, u) => { if (u !== undefined) win.href = new URL(u, win.href).href; post({ op: 'call', h: 'history', method: 'replaceState', args: [s ?? null, t ?? '', u === undefined ? undefined : String(u)] }); },
        back: () => post({ op: 'call', h: 'history', method: 'back', args: [] }),
        forward: () => post({ op: 'call', h: 'history', method: 'forward', args: [] }),
        go: (n) => post({ op: 'call', h: 'history', method: 'go', args: [n ?? 0] }),
        get state() { return null; },
        get length() { return 1; },
    };
    let storageMap = init.storage ? new Map(Object.entries(init.storage)) : null;
    const storage = storageMap && {
        getItem: (k) => storageMap.has(String(k)) ? storageMap.get(String(k)) : null,
        setItem: (k, v) => { storageMap.set(String(k), String(v)); post({ op: 'call', h: 'storage', method: 'setItem', args: [String(k), String(v)] }); },
        removeItem: (k) => { storageMap.delete(String(k)); post({ op: 'call', h: 'storage', method: 'removeItem', args: [String(k)] }); },
        clear: () => { storageMap.clear(); post({ op: 'call', h: 'storage', method: 'clear', args: [] }); },
        key: (i) => [...storageMap.keys()][i] ?? null,
        get length() { return storageMap.size; },
    };
    const mediaLists = new Map();
    const matchMedia = (q) => {
        if (!(q in win.media)) throw new Error(`matchMedia('${q}'): name it in runDemo's \`media\` to ask it from a worker`);
        let m = mediaLists.get(q);
        if (m) return m;
        const fns = new Set();
        m = {
            media: q,
            get matches() { return win.media[q]; },
            addEventListener: (t, fn) => t === 'change' && fns.add(fn),
            removeEventListener: (t, fn) => fns.delete(fn),
            addListener: (fn) => fns.add(fn), removeListener: (fn) => fns.delete(fn),
            onchange: null,
            _fns: fns,
        };
        mediaLists.set(q, m);
        return m;
    };
    // The root's custom properties, as the page last sent them (they follow a
    // theme set on the root a moment later). Nothing else: layout is the page's.
    const getComputedStyle = (el) => ({
        getPropertyValue(n) {
            if (!String(n).startsWith('--')) throw new Error(`getComputedStyle(…).getPropertyValue('${n}'): only CSS custom properties are known in a worker; use host.call`);
            return win.vars?.[n] ?? '';
        },
    });
    const selfTypes = new Set(['error', 'unhandledrejection', 'rejectionhandled', 'message', 'messageerror', 'languagechange', 'online', 'offline']);
    const windowProps = {
        get innerWidth() { return win.innerWidth; }, get innerHeight() { return win.innerHeight; },
        get outerWidth() { return win.outerWidth; }, get outerHeight() { return win.outerHeight; },
        get devicePixelRatio() { return win.devicePixelRatio; },
        get screen() { return win.screen; },
        get scrollX() { return win.scrollX; }, get scrollY() { return win.scrollY; },
        get pageXOffset() { return win.scrollX; }, get pageYOffset() { return win.scrollY; },
        get location() { return pageLocation(); },
        set location(u) { post({ op: 'call', h: 'location', method: 'assign', args: [new URL(u, win.href).href] }); },
        history,
        get localStorage() { if (!storage) throw new Error('localStorage is not available on this page'); return storage; },
        matchMedia,
        addEventListener: (type, fn, opts) => globalThis.addEventListener(type, fn, opts),
        removeEventListener: (type, fn, opts) => globalThis.removeEventListener(type, fn, opts),
        scrollTo: (...a) => post({ op: 'call', h: 'window', method: 'scrollTo', args: a }),
        scrollBy: (...a) => post({ op: 'call', h: 'window', method: 'scrollBy', args: a }),
        open: (...a) => { post({ op: 'call', h: 'window', method: 'open', args: a.map(String) }); return null; },
        alert: (m) => post({ op: 'call', h: 'window', method: 'alert', args: [String(m)] }),
        getComputedStyle,
    };
    const windowProxy = new Proxy(globalThis, {
        get(t, k) {
            if (k === 'window' || k === 'self' || k === 'top' || k === 'parent') return windowProxy;
            if (k === 'document') return host.document;
            if (k in windowProps) return windowProps[k];
            const v = t[k];
            return typeof v === 'function' && !/^[A-Z]/.test(String(k)) ? v.bind(t) : v;
        },
        set(t, k, v) {
            if (k === 'location') { windowProps.location = v; return true; }
            if (typeof k === 'string' && k.startsWith('__')) expose(k, v);
            if (k.startsWith?.('on') && k in windowProps === false && typeof v === 'function' && !selfTypes.has(k.slice(2))) { addListener('window', k.slice(2), v); return true; }
            t[k] = v; return true;
        },
    });
    const docProps = {
        getElementById: byId,
        querySelector: (s) => querySelector(s, false),
        querySelectorAll: (s) => querySelector(s, true),
        getElementsByClassName: (c) => querySelector('.' + c, true),
        createElement: (tag) => {
            tag = String(tag).toLowerCase();
            if (tag === 'canvas') {
                // drawn into in the worker; append it to show it, and the page
                // gets a copy of its pixels (see `showCanvas`)
                const c = new OffscreenCanvas(300, 150);
                Object.defineProperty(c, 'style', { value: {}, configurable: true });
                return c;
            }
            return remote('@w' + made++, tag);
        },
        createElementNS: (ns, tag) => remote('@w' + made++, tag, ns),
        createTextNode: () => { throw new Error('document.createTextNode: set textContent instead in a worker'); },
        createDocumentFragment: () => { throw new Error('document.createDocumentFragment is not available in a worker; append elements directly'); },
        get body() { return element('@body'); },
        get documentElement() { return element('@html'); },
        get head() { throw new Error('document.head is not available in a worker'); },
        get hidden() { return win.hidden; },
        get visibilityState() { return win.visibilityState; },
        get fullscreenElement() { return win.fullscreen ? element(init.canvases[0]) : null; },
        get pointerLockElement() { return null; },
        get activeElement() { return activeHandle ? element(activeHandle) : element('@body'); },
        get readyState() { return 'complete'; },
        get location() { return pageLocation(); },
        get defaultView() { return windowProxy; },
        get title() { return ''; },
        set title(v) { post({ op: 'title', v: String(v) }); },
        exitFullscreen: () => ask({ op: 'call', h: 'document', method: 'exitFullscreen', args: [] }),
        addEventListener: (type, fn, opts) => addListener('document', type, fn, opts),
        removeEventListener: (type, fn) => removeListener('document', type, fn),
        hasFocus: () => true,
        nodeType: 9,
    };
    const documentProxy = new Proxy(docProps, {
        get(t, k) {
            if (typeof k === 'symbol' || k === 'then') return undefined;
            if (k in t) return t[k];
            throw new Error(`document.${k} is not available in a worker (see web/demo-host.js)`);
        },
        set(t, k, v) {
            if (k === 'title') { t.title = v; return true; }
            throw new Error(`document.${k} = …: not carried to the page from a worker`);
        },
    });

    // ---- observers -------------------------------------------------------------
    const observerCallbacks = new Map();
    let nextObserver = 1;
    const makeObserver = (kind) => class {
        constructor(cb) { this._id = nextObserver++; this._cb = cb; observerCallbacks.set(this._id, this); }
        observe(el) { post({ op: 'observe', kind, id: this._id, h: el?.__handle, on: true }); }
        unobserve() {}
        disconnect() { post({ op: 'observe', kind, id: this._id, on: false }); }
        takeRecords() { return []; }
    };

    // ---- messages from the page ----------------------------------------------
    const applySizes = (s) => { if (s) for (const [h, v] of Object.entries(s)) Object.assign(snaps[h] ?? (snaps[h] = { dataset: {}, attrs: {} }), v); };
    applySizes(init.sizes);
    addEventListener('message', ({ data }) => {
        if (!data || data[OP] === undefined) return;
        switch (data[OP]) {
            case 'event': {
                const h = data.h;
                const thisEl = h === 'window' ? windowProxy : h === 'document' ? documentProxy : element(h);
                const ev = makeEvent(h, data.event, thisEl);
                dispatch(h, ev, thisEl);
                if (ev._copied !== undefined) post({ op: 'handler', name: '__copyText', args: [ev._copied] });
                break;
            }
            case 'win': {
                const before = win.media;
                win = data.win;
                applySizes(data.sizes);
                for (const [q, m] of mediaLists) if (before[q] !== win.media[q]) for (const fn of m._fns) fn({ matches: win.media[q], media: q });
                break;
            }
            case 'observed': {
                applySizes(data.sizes);
                const o = observerCallbacks.get(data.id);
                if (o) o._cb(data.entries.map((e) => ({ ...e, target: element(e.target) })), o);
                break;
            }
            case 'reply': {
                const p = pending.get(data.id);
                if (!p) break;
                pending.delete(data.id);
                if ('error' in data) p.fail(new Error(data.error)); else p.ok(data.result);
                break;
            }
        }
    });

    // ---- what the worker's globals lack --------------------------------------
    const define = (k, get) => { try { Object.defineProperty(globalThis, k, { get, configurable: true }); } catch (_) { /* fixed */ } };
    define('devicePixelRatio', () => win.devicePixelRatio);
    // `location` is the page's, as on the page (a worker's is this file's)
    define('location', pageLocation);
    // ?gl=1: WebGL2, as the examples take it on the page
    if (pageURL().searchParams.get('gl') === '1' && 'gpu' in navigator) {
        try { Object.defineProperty(Object.getPrototypeOf(navigator), 'gpu', { get: () => undefined, configurable: true }); } catch (_) { /* fixed */ }
    }
    define('innerWidth', () => win.innerWidth);
    define('innerHeight', () => win.innerHeight);
    define('screen', () => win.screen);
    if (typeof globalThis.getComputedStyle !== 'function') globalThis.getComputedStyle = getComputedStyle;
    define('history', () => history);
    // `new Option(text, value)`: an option made on the page
    globalThis.Option = function Option(text = '', value, defaultSelected = false, selected = false) {
        const o = remote('@w' + made++, 'option');
        o.textContent = String(text);
        o.value = value === undefined ? String(text) : String(value);
        if (selected || defaultSelected) o.selected = true;
        return o;
    };
    if (typeof globalThis.matchMedia !== 'function') globalThis.matchMedia = matchMedia;
    // A bare addEventListener('resize' | 'keydown' | …) means the page's window,
    // as it does on the page; the worker's own events stay its own.
    const nativeAdd = globalThis.addEventListener.bind(globalThis), nativeRemove = globalThis.removeEventListener.bind(globalThis);
    globalThis.addEventListener = (type, fn, opts) => selfTypes.has(type) ? nativeAdd(type, fn, opts) : addListener('window', type, fn, opts);
    globalThis.removeEventListener = (type, fn, opts) => selfTypes.has(type) ? nativeRemove(type, fn, opts) : removeListener('window', type, fn);
    if (storage && !('localStorage' in globalThis)) define('localStorage', () => storage);
    if (typeof globalThis.ResizeObserver !== 'function') globalThis.ResizeObserver = makeObserver('resize');
    if (typeof globalThis.IntersectionObserver !== 'function') globalThis.IntersectionObserver = makeObserver('intersect');
    // Relative URLs mean the page's, as they do in the example on the page
    // (a worker's own are relative to this file).
    const nativeFetch = globalThis.fetch.bind(globalThis);
    const rebase = (u) => (/^https?:/.test(win.href) ? new URL(u, win.href) : u);
    globalThis.fetch = (input, opts) => nativeFetch(typeof input === 'string' || input instanceof URL ? rebase(input) : input, opts);
    const NativeWorker = globalThis.Worker;
    if (NativeWorker) {
        globalThis.Worker = class extends NativeWorker {
            constructor(u, o) { super(typeof u === 'string' && !u.startsWith('blob:') && !u.startsWith('data:') ? rebase(u) : u, o); }
        };
    }

    // Test hooks (`window.__…`): set on the page too, a function as one that
    // calls it here and resolves with what it returns.
    const exposed = new Map();
    function expose(k, v) {
        let value;
        if (typeof v === 'function') { exposed.set(k, v); value = { __fn: true }; }
        else { try { structuredClone(v); value = { v }; } catch (_) { return; } }
        post({ op: 'expose', k, value });
    }
    host._exposeGlobals = () => {
        for (const k of Object.getOwnPropertyNames(globalThis)) if (/^__(threers|THREERS)/.test(k)) expose(k, globalThis[k]);
    };
    addEventListener('message', ({ data }) => {
        if (data?.[OP] !== 'invoke') return;
        Promise.resolve().then(() => {
            const fn = exposed.get(data.k);
            if (!fn) throw new Error(`call: the module registered no handler '${data.k}' (host.handle)`);
            return fn(...data.args);
        })
            .then((r) => post({ op: 'invoked', id: data.id, result: r }), (e) => post({ op: 'invoked', id: data.id, error: String(e?.message ?? e) }));
    });

    // `globals: true`: `window` and `document` as globals, and the checks
    // wasm-bindgen makes (`web_sys::window()` is `instanceof Window`, a
    // canvas `dyn_into` is `instanceof HTMLCanvasElement`) answered for the
    // stand-ins, so a page script and a Rust app's web_sys code run here
    // as they are. Off for the shim's examples, whose `typeof document`
    // checks mean the page.
    if (init.globals) {
        const like = (name, test) => {
            if (typeof globalThis[name] === 'function' && name !== 'Window' && name !== 'Document') return;
            const C = { [name]: function () { throw new TypeError(`${name} is not constructible in a worker`); } }[name];
            Object.defineProperty(C, Symbol.hasInstance, { value: test });
            globalThis[name] = C;
        };
        const isOff = (o) => typeof OffscreenCanvas !== 'undefined' && o instanceof OffscreenCanvas;
        const isEl = (o) => !!o && (o.__handle !== undefined || isOff(o));
        const tagIs = (t) => (o) => isEl(o) && String(o.tagName ?? '').toUpperCase() === t;
        globalThis.window = windowProxy;
        globalThis.document = documentProxy;
        like('Window', (o) => o === globalThis || o === windowProxy);
        like('Document', (o) => o === documentProxy);
        like('HTMLDocument', (o) => o === documentProxy);
        for (const n of ['Node', 'Element', 'HTMLElement', 'SVGElement']) like(n, isEl);
        like('HTMLCanvasElement', (o) => isOff(o) || tagIs('CANVAS')(o));
        if (typeof OffscreenCanvasRenderingContext2D !== 'undefined') like('CanvasRenderingContext2D', (o) => o instanceof OffscreenCanvasRenderingContext2D);
        const tags = { HTMLInputElement: 'INPUT', HTMLSelectElement: 'SELECT', HTMLButtonElement: 'BUTTON', HTMLTextAreaElement: 'TEXTAREA',
            HTMLDivElement: 'DIV', HTMLSpanElement: 'SPAN', HTMLAnchorElement: 'A', HTMLImageElement: 'IMG', HTMLVideoElement: 'VIDEO',
            HTMLOptionElement: 'OPTION', HTMLLabelElement: 'LABEL', HTMLOutputElement: 'OUTPUT', HTMLDetailsElement: 'DETAILS',
            HTMLDialogElement: 'DIALOG', HTMLPreElement: 'PRE', HTMLParagraphElement: 'P' };
        for (const [n, t] of Object.entries(tags)) like(n, tagIs(t));
        const isEvent = (o) => !!o && typeof o.type === 'string' && typeof o.preventDefault === 'function';
        for (const n of ['UIEvent', 'MouseEvent', 'PointerEvent', 'WheelEvent', 'KeyboardEvent', 'TouchEvent', 'FocusEvent', 'InputEvent', 'DragEvent']) like(n, isEvent);
    }

    Object.assign(host, {
        handle: (name, fn) => { exposed.set(name, fn); },
        inWorker: true,
        document: documentProxy,
        window: windowProxy,
        get location() { return pageLocation(); },
        get localStorage() { return storage; },
        call: (name, ...args) => ask({ op: 'handler', name, args }),
        send: (name, ...args) => post({ op: 'handler', name, args }),
        download: (blob, name) => post({ op: 'handler', name: '__download', args: [blob, name] }),
        copyText: (text) => ask({ op: 'handler', name: '__copyText', args: [String(text)] }),
        readText: () => ask({ op: 'handler', name: '__readText', args: [] }),
        cssVar: (name, selector) => ask({ op: 'handler', name: '__cssVar', args: [name, selector] }),
        sound: soundWith((name, ...a) => post({ op: 'handler', name, args: a })),
        emit: (name, data) => post({ op: 'emit', name, data }),
    });
}
