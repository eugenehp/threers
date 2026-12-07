// Picks between the two builds `web/scripts/build-dual.sh` lays out — a
// WebGPU-only wasm (small) and one with the WebGL2 fallback (about three times
// larger) — so browsers with WebGPU never fetch the WebGL2 backend.
//
//   import { createRenderer } from './threers-loader.js';
//   const { THREE, renderer } = await createRenderer(canvas, { antialias: true });
//
// Or in two steps, to start the download before there is a canvas:
//
//   const loading = loadThreers();          // shim + wasm, compiled
//   …
//   const { THREE } = await loading;
//
// Works in a worker too, with an OffscreenCanvas.

const _loads = new Map();

/// Whether this browser (or worker) offers WebGPU at all.
function _hasWebGpu() {
    return typeof navigator !== 'undefined' && !!navigator.gpu;
}

/**
 * Import one build's shim and compile its wasm.
 *
 * - `variant`: 'threers' (WebGPU only), 'threers-gl' (WebGPU and WebGL2), or
 *   'auto' (default): 'threers' where `navigator.gpu` exists, else 'threers-gl'.
 * - `base`: the directory holding `threers/` and `threers-gl/` (default: this
 *   file's).
 * - `gzip`: fetch `threers_bg.wasm.gz` and unpack it as it streams, for a
 *   host that will not gzip.
 *
 * Resolves to `{ THREE, module, variant }`. Repeated calls share one load.
 */
export function loadThreers({ variant = 'auto', base = new URL('.', import.meta.url), gzip = false } = {}) {
    const v = variant === 'auto' ? (_hasWebGpu() ? 'threers' : 'threers-gl') : variant;
    const key = `${v}|${base}|${gzip}`;
    if (!_loads.has(key)) {
        const p = (async () => {
            const dir = new URL(`${v}/`, base);
            const module = await import(new URL('threejs-shim.js', dir).href);
            const wasm = new URL(`pkg/threers_bg.wasm${gzip ? '.gz' : ''}`, dir);
            await module.initThreers({ module_or_path: wasm, gzip });
            return { THREE: module.default, module, variant: v };
        })();
        p.catch(() => _loads.delete(key));
        _loads.set(key, p);
    }
    return _loads.get(key);
}

/**
 * Load the right build and make a renderer on `canvas`, falling back to the
 * WebGL2 build when WebGPU is missing or fails to start.
 *
 * `parameters` are `WebGLRenderer.create`'s, plus `base` and `gzip` as
 * `loadThreers`'s, and `backend`: 'auto' (default), 'webgpu' (no fallback)
 * or 'webgl2' (the WebGL2 build, WebGL2 only).
 *
 * A canvas that has handed out a WebGPU context never gives a WebGL2 one, so
 * the fallback swaps in a fresh copy of an in-page canvas; `renderer.domElement`
 * is the canvas in use. An OffscreenCanvas cannot be swapped: its WebGPU
 * failure throws, and the page starts over with `backend: 'webgl2'`.
 *
 * Resolves to `{ THREE, module, variant, renderer }`.
 */
export async function createRenderer(canvas, parameters = {}) {
    const { base, gzip, backend = 'auto', ...rest } = parameters;
    const opts = { base, gzip };
    if (base === undefined) delete opts.base;
    if (backend === 'webgl2') {
        const lib = await loadThreers({ ...opts, variant: 'threers-gl' });
        return { ...lib, renderer: await lib.THREE.WebGLRenderer.create(canvas, { ...rest, backend: 'webgl2' }) };
    }
    if (_hasWebGpu()) {
        const lib = await loadThreers({ ...opts, variant: 'threers' });
        try {
            return { ...lib, renderer: await lib.THREE.WebGLRenderer.create(canvas, { ...rest, backend: 'webgpu' }) };
        } catch (e) {
            if (backend === 'webgpu') throw e;
            const fresh = typeof HTMLCanvasElement !== 'undefined' && canvas instanceof HTMLCanvasElement && canvas.parentNode
                ? canvas.cloneNode(false) : null;
            if (!fresh) throw e;
            canvas.replaceWith(fresh);
            canvas = fresh;
            console.warn('[threers] WebGPU failed, loading the WebGL2 build:', e?.message ?? e);
        }
    } else if (backend === 'webgpu') {
        throw new Error('threers: this browser has no WebGPU');
    }
    const lib = await loadThreers({ ...opts, variant: 'threers-gl' });
    return { ...lib, renderer: await lib.THREE.WebGLRenderer.create(canvas, { ...rest, backend: 'webgl2' }) };
}
