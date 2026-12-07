// Rendering in a worker, so neither the page's work (DOM, layout, parsing)
// nor the renderer's (uploads, draws) delays the other. The scene lives in the
// worker; the page drives it with calls.
//
// Page:
//
//   import { startWorkerRenderer } from './worker-renderer.js';
//   const view = await startWorkerRenderer(canvas, new URL('./view-worker.js', import.meta.url), { init: { city: 'potsdam' } });
//   view.backend;                                   // 'webgpu' | 'gl', from the worker's renderer
//   await view.call('loadTile', [id, bytes], [bytes.buffer]);   // a reply, transferables moved
//   view.post('setCamera', [pos, target]);          // no reply
//   view.on('stats', (s) => …);                     // events the worker emits
//
// Worker (view-worker.js, a module worker):
//
//   import THREE, { initThreers } from './threejs-shim.js';
//   import { serveRenderer } from './worker-renderer.js';
//   serveRenderer(async ({ canvas, width, height, pixelRatio, init, emit }) => {
//     await initThreers();
//     const renderer = await THREE.WebGLRenderer.create(canvas, { antialias: true });
//     const scene = new THREE.Scene(), camera = new THREE.PerspectiveCamera(50, width / height, 0.1, 1000);
//     return {
//       renderer, camera,                           // resized for you (renderer, and a perspective camera's aspect)
//       frame(time) { renderer.render(scene, camera); },
//       handlers: { loadTile(id, bytes) { … return 'ok'; }, setCamera(p, t) { … } },
//     };
//   });
//
// Frames: with `frames: true` (default) the page sends one per animation
// frame and the worker draws on receipt, in step with the page and the
// display. When the page goes quiet (busy, or a background tab) for
// `fallbackMs`, the worker's own animation frames keep drawing. With
// `frames: false` the worker draws on its own animation frames only.

const OP = '__threersWorker';

/**
 * Page side: hand `canvas` to the module worker at `url` and resolve once it
 * has a renderer. Rejects where there is no OffscreenCanvas; render on the
 * page there.
 *
 * Options: `init` (anything structured-cloneable, given to the worker's
 * setup), `frames` (default true), `fallbackMs` (default 50), `timeoutMs`
 * (default 20000), `worker` (an already-started Worker, to overlap its module
 * download with the page's).
 */
export function startWorkerRenderer(canvas, url, options = {}) {
    const { init = null, frames = true, fallbackMs = 50, timeoutMs = 20000 } = options;
    if (typeof OffscreenCanvas === 'undefined' || !canvas.transferControlToOffscreen) {
        return Promise.reject(new Error('worker renderer: this browser has no OffscreenCanvas'));
    }
    const worker = options.worker ?? new Worker(url, { type: 'module' });
    const off = canvas.transferControlToOffscreen();
    const size = () => {
        const r = canvas.getBoundingClientRect?.() ?? { width: canvas.width, height: canvas.height };
        const dpr = globalThis.devicePixelRatio || 1;
        return { width: Math.max(1, Math.round(r.width)) || canvas.width, height: Math.max(1, Math.round(r.height)) || canvas.height, pixelRatio: dpr };
    };
    const pending = new Map();
    const listeners = new Map();
    let nextId = 1;
    let raf = null, ro = null;

    return new Promise((resolve, reject) => {
        const timer = setTimeout(() => reject(new Error(`worker renderer: no answer in ${timeoutMs} ms`)), timeoutMs);
        worker.onerror = (e) => { clearTimeout(timer); reject(new Error(e.message || 'worker renderer: worker failed to load')); };
        worker.onmessage = ({ data }) => {
            if (!data || data[OP] === undefined) return;
            switch (data[OP]) {
                case 'ready': {
                    clearTimeout(timer);
                    const view = {
                        worker, canvas,
                        /** What the worker's renderer reported: `backend`, `msaa`. */
                        info: data.info,
                        get backend() { return data.info?.backend; },
                        /** Run a handler in the worker; resolves with what it returns. */
                        call(op, args = [], transfer = []) {
                            const id = nextId++;
                            return new Promise((ok, fail) => {
                                pending.set(id, { ok, fail });
                                worker.postMessage({ [OP]: 'call', id, op, args }, transfer);
                            });
                        },
                        /** Run a handler in the worker, no reply. */
                        post(op, args = [], transfer = []) { worker.postMessage({ [OP]: 'call', id: 0, op, args }, transfer); },
                        /** Listen for `emit(event, data)` from the worker. */
                        on(event, fn) { (listeners.get(event) ?? listeners.set(event, new Set()).get(event)).add(fn); return () => listeners.get(event)?.delete(fn); },
                        /** Ask for a frame now (with `frames: false`, or between page frames). */
                        frame() { worker.postMessage({ [OP]: 'frame', time: performance.now() }); },
                        terminate() {
                            if (raf) cancelAnimationFrame(raf);
                            ro?.disconnect();
                            worker.terminate();
                            for (const { fail } of pending.values()) fail(new Error('worker renderer: terminated'));
                            pending.clear();
                        },
                    };
                    if (typeof ResizeObserver !== 'undefined' && canvas.isConnected) {
                        ro = new ResizeObserver(() => worker.postMessage({ [OP]: 'resize', ...size() }));
                        ro.observe(canvas);
                    }
                    if (frames) {
                        const tick = (t) => { raf = requestAnimationFrame(tick); worker.postMessage({ [OP]: 'frame', time: t }); };
                        raf = requestAnimationFrame(tick);
                    }
                    resolve(view);
                    break;
                }
                case 'error':
                    clearTimeout(timer);
                    reject(new Error(data.error));
                    break;
                case 'reply': {
                    const p = pending.get(data.id);
                    if (!p) break;
                    pending.delete(data.id);
                    if ('error' in data) p.fail(new Error(data.error)); else p.ok(data.result);
                    break;
                }
                case 'event':
                    for (const fn of listeners.get(data.event) ?? []) fn(data.data);
                    break;
            }
        };
        worker.postMessage({ [OP]: 'init', canvas: off, ...size(), init, frames, fallbackMs, timeOrigin: performance.timeOrigin }, [off]);
    });
}

/**
 * Worker side: wait for the page's canvas, run `setup` with it, then serve
 * the page's calls and frames. `setup({ canvas, width, height, pixelRatio,
 * init, emit })` returns `{ renderer, camera?, frame?(time), resize?(w, h,
 * pixelRatio), handlers? }`; `time` is on the page's clock (ms, as its
 * `performance.now()`). Calls that arrive before setup finishes wait for it.
 */
export function serveRenderer(setup) {
    let ctx = null, ready = false, fallbackMs = 50, lastPageFrame = 0, pageOrigin = 0, ownFrames = false;
    const queue = [];
    const emit = (event, data, transfer = []) => postMessage({ [OP]: 'event', event, data }, transfer);
    const pageTime = (now) => performance.timeOrigin + now - pageOrigin;
    const draw = (time) => { try { ctx.frame?.(time); } catch (e) { emit('error', String(e?.stack ?? e)); } };
    const resize = (w, h, dpr) => {
        if (ctx.resize) return ctx.resize(w, h, dpr);
        ctx.renderer?.setPixelRatio?.(dpr);
        ctx.renderer?.setSize?.(w, h, false);
        if (ctx.camera?.isPerspectiveCamera) { ctx.camera.aspect = w / h; ctx.camera.updateProjectionMatrix(); }
    };
    const handle = async (data) => {
        if (data[OP] === 'resize') { resize(data.width, data.height, data.pixelRatio); return; }
        if (data[OP] === 'frame') { lastPageFrame = performance.now(); draw(data.time); return; }
        if (data[OP] !== 'call') return;
        const fn = ctx.handlers?.[data.op];
        try {
            if (!fn) throw new Error(`worker renderer: no handler '${data.op}'`);
            const result = await fn(...data.args);
            if (data.id) postMessage({ [OP]: 'reply', id: data.id, result });
        } catch (e) {
            if (data.id) postMessage({ [OP]: 'reply', id: data.id, error: String(e?.message ?? e) });
            else emit('error', String(e?.stack ?? e));
        }
    };
    const tick = (now) => {
        requestAnimationFrame(tick);
        if (ownFrames || now - lastPageFrame > fallbackMs) draw(pageTime(now));
    };
    self.addEventListener('message', async ({ data }) => {
        if (!data || data[OP] === undefined) return;
        if (data[OP] === 'init') {
            fallbackMs = data.fallbackMs;
            pageOrigin = data.timeOrigin;
            ownFrames = !data.frames;
            try {
                ctx = await setup({ canvas: data.canvas, width: data.width, height: data.height, pixelRatio: data.pixelRatio, init: data.init, emit });
                resize(data.width, data.height, data.pixelRatio);
                ready = true;
                for (const q of queue.splice(0)) handle(q);
                postMessage({ [OP]: 'ready', info: { backend: ctx.renderer?.backend, msaa: ctx.renderer?.msaa } });
                if (typeof requestAnimationFrame === 'function') requestAnimationFrame(tick);
            } catch (e) {
                postMessage({ [OP]: 'error', error: String(e?.stack ?? e) });
            }
            return;
        }
        if (!ready) { queue.push(data); return; }
        handle(data);
    });
}
