#!/usr/bin/env node
// The large-scene API of the shim (docs/web.md, "Large scenes"), in Chrome:
// backend choice, an OffscreenCanvas in a worker, MSAA, compile, the upload
// budget, dispose, onUpload and a gzipped wasm.
//
//   WEBGL=1 VARIANT=mini ./web/build.sh && node web/scripts/check-large-scenes.mjs
//
// Needs a build with the WebGL2 backend (WEBGL=1): one check asks for it.

import { spawn } from 'node:child_process';
import { copyFileSync, existsSync, mkdirSync, readFileSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { gzipSync } from 'node:zlib';
import { createRequire } from 'node:module';

const WEB = dirname(dirname(fileURLToPath(import.meta.url)));
const ROOT = dirname(WEB);
const require = createRequire(join(WEB, 'noop.js'));
const puppeteer = require('puppeteer-core');

const chrome = process.env.CHROME
    ?? ['/Applications/Google Chrome.app/Contents/MacOS/Google Chrome', '/usr/bin/google-chrome', '/usr/bin/chromium']
        .find((p) => existsSync(p));
if (!chrome) { console.error('no Chrome found (set CHROME)'); process.exit(2); }

// the gzipped wasm initThreers is asked to unpack
const wasm = join(WEB, 'pkg', 'threers_bg.wasm');
writeFileSync(`${wasm}.gz`, gzipSync(readFileSync(wasm)));
// build-dual.sh's layout for threers-loader.js, both halves this build
const LOADER = join(WEB, '.loader-test');
rmSync(LOADER, { recursive: true, force: true });
mkdirSync(LOADER);
copyFileSync(join(WEB, 'threers-loader.js'), join(LOADER, 'threers-loader.js'));
symlinkSync('..', join(LOADER, 'threers'));
symlinkSync('..', join(LOADER, 'threers-gl'));

const port = 8000 + Math.floor(Math.random() * 1000);
const server = spawn('python3', ['-m', 'http.server', String(port)], { cwd: ROOT, stdio: 'ignore' });
await new Promise((r) => setTimeout(r, 800));

const browser = await puppeteer.launch({
    executablePath: chrome,
    headless: true,
    args: ['--enable-unsafe-webgpu', '--use-angle=metal', '--no-sandbox'],
});
let failures = 0;
try {
    const page = await browser.newPage();
    page.on('console', (m) => { if (m.type() === 'error') console.log('  [page]', m.text()); });
    await page.goto(`http://localhost:${port}/web/pkg/README.md`);
    const results = await page.evaluate(async () => {
        const out = [];
        const check = (name, ok, detail = '') => out.push({ name, ok: !!ok, detail: String(detail) });
        const mod = await import('/web/threejs-shim.js');
        const THREE = mod.default;
        await mod.initThreers('/web/pkg/threers_bg.wasm.gz');
        check('initThreers unpacks a .gz wasm', true);

        const canvas = (w = 64, h = 64) => {
            const c = document.createElement('canvas');
            c.width = w; c.height = h;
            document.body.appendChild(c);
            return c;
        };
        // A quad of `n` vertices' worth (a grid) in front of the camera.
        const grid = (n, z = 0) => {
            const side = Math.max(2, Math.round(Math.sqrt(n)));
            const pos = new Float32Array(side * side * 3);
            for (let j = 0; j < side; j++) for (let i = 0; i < side; i++) {
                const k = (j * side + i) * 3;
                pos[k] = i / (side - 1) * 4 - 2; pos[k + 1] = j / (side - 1) * 4 - 2; pos[k + 2] = z;
            }
            const idx = new Uint32Array((side - 1) * (side - 1) * 6);
            let t = 0;
            for (let j = 0; j < side - 1; j++) for (let i = 0; i < side - 1; i++) {
                const a = j * side + i, b = a + 1, c = a + side, d = c + 1;
                idx.set([a, b, d, a, d, c], t); t += 6;
            }
            const g = new THREE.BufferGeometry();
            g.setAttribute('position', new THREE.BufferAttribute(pos, 3));
            g.setIndex(new THREE.BufferAttribute(idx, 1));
            return g;
        };
        const camera = new THREE.PerspectiveCamera(50, 1, 0.1, 100);
        camera.position.set(0, 0, 6);
        camera.lookAt(0, 0, 0);

        // backend choice
        const gl = await THREE.WebGLRenderer.create(canvas(), { backend: 'webgl2' });
        check("backend: 'webgl2' gives WebGL2 where WebGPU exists", gl.backend === 'gl', gl.backend);
        check('supportsCompute is false on WebGL2', gl.supportsCompute === false);
        gl.dispose();
        const r = await THREE.WebGLRenderer.create(canvas(), { antialias: true });
        check('auto prefers WebGPU', r.backend === 'webgpu', r.backend);
        check('msaa reads 4 with antialias', r.msaa === 4, r.msaa);
        r.msaa = 1;
        check('msaa sets', r.msaa === 1, r.msaa);
        let bad = null;
        try { await THREE.WebGLRenderer.create(canvas(), { backend: 'vulkan' }); } catch (e) { bad = e; }
        check('an unknown backend is an error', bad && /backend/.test(String(bad)), bad);

        // Uint32 index kept exact
        const big = new THREE.BufferAttribute(new Uint32Array([16777217]), 1);
        check('a Uint32Array attribute stays a Uint32Array', big.array instanceof Uint32Array && big.array[0] === 16777217, big.array.constructor.name);

        // upload budget
        const mat = new THREE.MeshBasicMaterial({ color: 0xff0000 });
        const scene = new THREE.Scene();
        const meshes = [];
        for (let i = 0; i < 6; i++) { const m = new THREE.Mesh(grid(10000), mat); scene.add(m); meshes.push(m); }
        r.render(scene, camera);
        const g0 = r.info.memory.geometries;
        r.uploadBudget = 10000 * 64 + 60000 * 4;
        for (let i = 0; i < 6; i++) { const m = new THREE.Mesh(grid(10000), mat); scene.add(m); meshes.push(m); }
        r.render(scene, camera);
        const first = r.info.memory.geometries - g0;
        r.render(scene, camera);
        const deferred = r.deferredUploads;
        let frames = 2;
        while (r.deferredUploads > 0 && frames < 20) { r.render(scene, camera); frames++; }
        check('the budget uploads one new mesh a frame', first === 1, `first frame uploaded ${first}`);
        check('deferredUploads counts what waits', deferred === 4, deferred);
        check('every mesh is up after a few frames', r.info.memory.geometries - g0 === 6 && r.deferredUploads === 0, `${r.info.memory.geometries - g0} in ${frames} frames`);
        r.uploadBudget = null;
        check('uploadBudget null is no limit', r.uploadBudget === null, r.uploadBudget);

        // compile uploads what is out of view too
        const s2 = new THREE.Scene();
        s2.add(new THREE.Mesh(grid(400), new THREE.MeshStandardMaterial()));
        const behind = new THREE.Mesh(grid(400, 50), new THREE.MeshStandardMaterial());   // behind the camera
        s2.add(behind);
        s2.add(new THREE.DirectionalLight(0xffffff, 1));
        const before = r.info.memory.geometries;
        const mats = r.compile(s2, camera);
        check('compile uploads geometry, culled or not', r.info.memory.geometries - before === 2, r.info.memory.geometries - before);
        check('compile returns the materials', mats instanceof Set && mats.size === 2, mats.size);
        await r.compileAsync(s2, camera);
        check('compileAsync resolves', true);

        // dispose
        let heard = false;
        const gd = meshes[0].geometry;
        gd.addEventListener('dispose', () => { heard = true; });
        scene.remove(meshes[0]);
        const n0 = r.info.memory.geometries;
        gd.dispose();
        check('geometry.dispose frees its GPU buffers now', r.info.memory.geometries === n0 - 1, `${n0} -> ${r.info.memory.geometries}`);
        check('geometry.dispose dispatches dispose', heard);
        const tex = new THREE.DataTexture(new Uint8Array([255, 255, 255, 255]), 1, 1);
        const tm = new THREE.Mesh(grid(16), new THREE.MeshBasicMaterial({ map: tex }));
        scene.add(tm);
        r.render(scene, camera);
        const t0 = r.info.memory.textures;
        tex.dispose();
        check('texture.dispose frees its GPU copy now', r.info.memory.textures < t0, `${t0} -> ${r.info.memory.textures}`);
        r.render(scene, camera);
        check('a disposed texture still drawn is uploaded again', r.info.memory.textures === t0, r.info.memory.textures);

        // onUpload: the page lets go of the arrays, the mesh still draws
        const rt = new THREE.WebGLRenderTarget(32, 32);
        const s3 = new THREE.Scene();
        s3.background = new THREE.Color(0x000000);
        const dropped = grid(64);
        const disposeArray = function () { this.array = null; };
        dropped.attributes.position.onUpload(disposeArray);
        dropped.index.onUpload?.(disposeArray);
        const red = new THREE.Mesh(dropped, new THREE.MeshBasicMaterial({ color: 0xff0000 }));
        s3.add(red);
        r.setRenderTarget(rt);
        r.render(s3, camera);
        red.position.x = 0.01;   // a later sync must not lose the build
        r.render(s3, camera);
        const px = new Uint8Array(32 * 32 * 4);
        await r.readRenderTargetPixels(rt, 0, 0, 32, 32, px);
        r.setRenderTarget(null);
        const c = 16 * 32 * 4 + 16 * 4;
        check('onUpload let go of the array', dropped.attributes.position.array === null);
        check('the mesh draws with its arrays let go', px[c] > 200 && px[c + 1] < 50, `${px[c]},${px[c + 1]},${px[c + 2]}`);

        // a removed object's node goes at the next sync; a moved one keeps it
        const s4 = new THREE.Scene();
        const gone = new THREE.Mesh(grid(16), mat), moved = new THREE.Mesh(grid(16), mat), holder = new THREE.Group();
        s4.add(gone, moved, holder);
        r.render(s4, camera);
        s4.remove(gone);
        holder.add(moved);   // a move: removed from s4, added to holder
        r.render(s4, camera);
        check('a removed mesh lets go of its scene node', gone._m === null);
        check('a moved mesh keeps its node', moved._m !== null && moved._m !== undefined);
        s4.add(gone);
        r.render(s4, camera);
        check('a removed mesh added back gets a node again', !!gone._m);

        // the buffer pool: a rebuilt geometry reuses its old buffers
        const s5 = new THREE.Scene();
        const water = new THREE.Mesh(grid(2500), mat);
        s5.add(water);
        r.render(s5, camera);
        const reused0 = r.info.memory.bufferPool.reused;
        water.geometry.attributes.position.array[2] = 0.01;
        water.geometry.attributes.position.needsUpdate = true;
        r.render(s5, camera);
        check('a changed geometry reuses its buffers', r.info.memory.bufferPool.reused >= reused0 + 2, `${reused0} -> ${r.info.memory.bufferPool.reused}`);
        s5.remove(water);
        water.geometry.dispose();
        check('a disposed geometry\'s buffers go to the pool', r.info.memory.bufferPool.bytes > 0, r.info.memory.bufferPool.bytes);
        r.bufferPoolBytes = 0;
        check('bufferPoolBytes 0 empties the pool', r.info.memory.bufferPool.bytes === 0, r.info.memory.bufferPool.bytes);

        // upload priority is mirrored (the order itself is tested natively)
        const s6 = new THREE.Scene();
        const urgent = new THREE.Mesh(grid(100), mat);
        urgent.uploadPriority = 5;
        s6.add(urgent);
        r.render(s6, camera);
        check('uploadPriority round-trips', urgent.uploadPriority === 5 && urgent.clone().uploadPriority === 5);

        // compact vertices: the same picture at 36 bytes a vertex, on both backends
        const litScene = (compact) => {
            const s = new THREE.Scene();
            s.background = new THREE.Color(0x101418);
            const sun = new THREE.DirectionalLight(0xffffff, 2.5);
            sun.position.set(2, 3, 4);
            s.add(sun, new THREE.AmbientLight(0xffffff, 0.3));
            const g = new THREE.SphereGeometry(1.4, 48, 24);
            g.compactVertices = compact;
            s.add(new THREE.Mesh(g, new THREE.MeshStandardMaterial({ color: 0xd4553c, roughness: 0.35 })));
            return s;
        };
        const bytesOf = async (backend, compact) => {
            const rr = await THREE.WebGLRenderer.create(canvas(), { backend });
            rr.render(litScene(compact), camera);
            const b = rr.info.memory.geometryBytes;
            rr.dispose();
            return b;
        };
        for (const backend of ['webgpu', 'webgl2']) {
            const [full, compact] = [await bytesOf(backend, false), await bytesOf(backend, true)];
            // the sphere's 1225 vertices: 64 bytes each, or 36 (indices the same)
            check(`compactVertices uploads 36 bytes a vertex (${backend})`, full - compact === 1225 * 28, `${full} -> ${compact} bytes`);
        }
        const picture = async (renderer, s) => {
            const t = new THREE.WebGLRenderTarget(48, 48);
            renderer.setRenderTarget(t);
            renderer.render(s, camera);
            const px = new Uint8Array(48 * 48 * 4);
            await renderer.readRenderTargetPixels(t, 0, 0, 48, 48, px);
            renderer.setRenderTarget(null);
            return px;
        };
        for (const backend of ['webgpu', 'webgl2']) {
            const rr = await THREE.WebGLRenderer.create(canvas(), { backend });
            const full = await picture(rr, litScene(false));
            const compact = await picture(rr, litScene(true));
            let worst = 0, sum = 0, lit = 0;
            for (let i = 0; i < full.length; i++) { const d = Math.abs(full[i] - compact[i]); worst = Math.max(worst, d); sum += d; }
            for (let i = 0; i < compact.length; i += 4) if (compact[i] > 60) lit++;
            check(`compactVertices draws as the full layout (${backend})`, lit > 100 && sum / full.length < 0.5 && worst <= 24, `${lit} lit px, mean ${(sum / full.length).toFixed(3)}, worst ${worst}`);
            rr.dispose();
        }

        // captions: the classes are there; a build without them says so
        let capErr = null, track = null;
        try { track = THREE.CaptionTrack.parse('WEBVTT\n\n00:00:00.000 --> 00:00:02.000\nhello'); } catch (e) { capErr = String(e?.message ?? e); }
        check('CaptionTrack is exported, and parses or names the missing feature',
            'CaptionOverlay' in mod && (track ? track.textAt(1) === 'hello' : /captions are not in this build/.test(capErr)),
            track ? 'parsed' : capErr);

        r.dispose();
        check('renderer.dispose', r._w === null);
        return out;
    });

    // in a worker, on an OffscreenCanvas
    const worker = await page.evaluate(async () => {
        const c = document.createElement('canvas');
        c.width = c.height = 32;
        document.body.appendChild(c);
        const off = c.transferControlToOffscreen();
        const src = `
            import THREE, { initThreers } from '${location.origin}/web/threejs-shim.js';
            onmessage = async ({ data }) => {
                try {
                    await initThreers('${location.origin}/web/pkg/threers_bg.wasm');
                    const r = await THREE.WebGLRenderer.create(data.canvas);
                    const scene = new THREE.Scene();
                    scene.add(new THREE.Mesh(new THREE.BoxGeometry(), new THREE.MeshBasicMaterial()));
                    const cam = new THREE.PerspectiveCamera(50, 1, 0.1, 10);
                    cam.position.z = 3;
                    r.setSize(32, 32, false);
                    r.render(scene, cam);
                    postMessage({ ok: true, backend: r.backend });
                } catch (e) { postMessage({ ok: false, error: String(e && e.stack || e) }); }
            };`;
        const w = new Worker(URL.createObjectURL(new Blob([src], { type: 'text/javascript' })), { type: 'module' });
        const res = await new Promise((ok) => { w.onmessage = (e) => ok(e.data); w.onerror = (e) => ok({ ok: false, error: e.message }); w.postMessage({ canvas: off }, [off]); });
        w.terminate();
        return res;
    });
    results.push({ name: 'create on an OffscreenCanvas in a worker', ok: worker.ok, detail: worker.backend ?? worker.error });

    // worker-renderer.js: the page drives a renderer in a worker
    const served = await page.evaluate(async () => {
        const { startWorkerRenderer } = await import('/web/worker-renderer.js');
        const src = `
            import THREE, { initThreers } from '${location.origin}/web/threejs-shim.js';
            import { serveRenderer } from '${location.origin}/web/worker-renderer.js';
            serveRenderer(async ({ canvas, width, height, init, emit }) => {
                await initThreers('${location.origin}/web/pkg/threers_bg.wasm');
                const renderer = await THREE.WebGLRenderer.create(canvas);
                const scene = new THREE.Scene(), camera = new THREE.PerspectiveCamera(50, width / height, 0.1, 10);
                camera.position.z = 3;
                let frames = 0;
                return {
                    renderer, camera,
                    frame() { renderer.render(scene, camera); if (++frames === 3) emit('frames', frames); },
                    handlers: {
                        addBox(size) { scene.add(new THREE.Mesh(new THREE.BoxGeometry(size, size, size), new THREE.MeshBasicMaterial())); return scene.children.length; },
                        echo(x) { return [init.tag, x]; },
                        fail() { throw new Error('nope'); },
                    },
                };
            });`;
        const c = document.createElement('canvas');
        c.style.width = c.style.height = '40px';
        document.body.appendChild(c);
        const url = URL.createObjectURL(new Blob([src], { type: 'text/javascript' }));
        try {
            const view = await startWorkerRenderer(c, url, { init: { tag: 't' } });
            const sawFrames = new Promise((ok) => view.on('frames', ok));
            const n = await view.call('addBox', [1]);
            const echo = await view.call('echo', [7]);
            let failed = null;
            try { await view.call('fail'); } catch (e) { failed = e.message; }
            const frames = await Promise.race([sawFrames, new Promise((ok) => setTimeout(() => ok(0), 5000))]);
            view.terminate();
            return { ok: view.backend === 'webgpu' && n === 1 && echo[0] === 't' && echo[1] === 7 && failed === 'nope' && frames === 3, detail: JSON.stringify({ backend: view.backend, n, echo, failed, frames }) };
        } catch (e) { return { ok: false, detail: String(e?.stack ?? e) }; }
    });
    results.push({ name: 'worker-renderer: calls, replies, errors, events, frames', ok: served.ok, detail: served.detail });

    // threers-loader.js over build-dual.sh's layout
    const loaded = await page.evaluate(async () => {
        const { createRenderer } = await import('/web/.loader-test/threers-loader.js');
        const mk = () => { const c = document.createElement('canvas'); c.width = c.height = 16; document.body.appendChild(c); return c; };
        try {
            const a = await createRenderer(mk());
            const b = await createRenderer(mk(), { backend: 'webgl2' });
            return { ok: a.variant === 'threers' && a.renderer.backend === 'webgpu' && b.variant === 'threers-gl' && b.renderer.backend === 'gl', detail: `${a.variant}/${a.renderer.backend}, ${b.variant}/${b.renderer.backend}` };
        } catch (e) { return { ok: false, detail: String(e?.stack ?? e) }; }
    });
    results.push({ name: 'threers-loader picks the build and the backend', ok: loaded.ok, detail: loaded.detail });

    for (const t of results) {
        console.log(`${t.ok ? 'ok  ' : 'FAIL'}  ${t.name}${t.detail ? `  (${t.detail})` : ''}`);
        if (!t.ok) failures++;
    }
} finally {
    await browser.close();
    server.kill();
    rmSync(LOADER, { recursive: true, force: true });
    rmSync(`${wasm}.gz`, { force: true });
}
console.log(failures ? `\n${failures} failed` : '\nall passed');
process.exit(failures ? 1 : 0);
