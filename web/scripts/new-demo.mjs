#!/usr/bin/env node
// A new page that draws, laid out the way every page on the site is: an HTML
// page that hands its canvas to web/demo-host.js, and a module that holds the
// scene and runs in a worker where the browser can draw in one (on the page
// where it cannot).
//
//   node web/scripts/new-demo.mjs examples/spinning-box     web/examples/spinning-box.html + -demo.js
//   node web/scripts/new-demo.mjs my-app/                   web/my-app/index.html + app.js
//
// Then open http://localhost:8000/web/examples/spinning-box.html (from the repo
// root: `python3 -m http.server`). `?worker=0` runs the module on the page,
// `?gl=1` gives the worker WebGL2; `globalThis.__threersDemo` says which ran.
// docs/web.md, "Pages draw in a worker", has the rest; the header of
// web/demo-host.js lists what the bridge to the page carries.

import { existsSync, mkdirSync, writeFileSync } from 'node:fs';
import { dirname, join, relative, basename } from 'node:path';
import { fileURLToPath } from 'node:url';

const WEB = dirname(dirname(fileURLToPath(import.meta.url)));
const arg = process.argv[2];
if (!arg || arg.startsWith('-')) {
    console.error('usage: node web/scripts/new-demo.mjs <path under web/>   (a name, or a directory ending in /)');
    process.exit(2);
}

const asDir = arg.endsWith('/');
const name = asDir ? basename(arg) : basename(arg).replace(/\.html$/, '');
const dir = join(WEB, asDir ? arg : dirname(arg));
const html = join(dir, asDir ? 'index.html' : `${name}.html`);
const mod = join(dir, asDir ? 'app.js' : `${name}-demo.js`);
for (const f of [html, mod]) {
    if (existsSync(f)) {
        console.error(`${relative(process.cwd(), f)} exists; not overwriting it`);
        process.exit(1);
    }
}
// Imports from the module and the page: relative, so the site works under a
// base path (GitHub Pages serves it under one).
const up = relative(dir, WEB) || '.';
const title = name.replace(/[-_]+/g, ' ');

mkdirSync(dir, { recursive: true });
writeFileSync(html, `<!DOCTYPE html>
<html lang="en">
<head>
    <meta charset="UTF-8">
    <meta name="viewport" content="width=device-width, initial-scale=1">
    <title>${title} — threers</title>
    <link rel="modulepreload" href="${up}/demo-host.js">
    <style>
        :root { color-scheme: dark; }
        body { margin: 0; background: #08090d; color: #e6e8ee; font: 14px/1.5 ui-sans-serif, -apple-system, "Segoe UI", Roboto, sans-serif; }
        header { display: flex; gap: 16px; align-items: baseline; padding: 14px 20px; }
        h1 { font-size: 16px; margin: 0; }
        #status { color: #7d879c; font-size: 12px; }
        #c { display: block; width: 100%; height: calc(100vh - 52px); }
    </style>
</head>
<body>
    <header>
        <h1>${title}</h1>
        <span id="status">loading…</span>
        <label>speed <input id="speed" type="range" min="0" max="3" step="0.1" value="1"></label>
    </header>
    <canvas id="c"></canvas>
    <script type="module">
        // The canvas goes to a worker, where ./${basename(mod)} draws in it.
        import { runDemo } from '${up}/demo-host.js';
        runDemo(new URL('./${basename(mod)}', import.meta.url), { canvas: '#c' });
    </script>
</body>
</html>
`);

writeFileSync(mod, `// ${title}: the scene, run by ${up}/demo-host.js in a worker where the
// browser can draw in one, and on the page where it cannot. \`host\` is the
// page's DOM either way: the page itself, or a bridge to it.

import THREE, { initThreers } from '${up}/threejs-shim.js';
import { host } from '${up}/demo-host.js';

const { document } = host;

await initThreers({ module_or_path: new URL('${up}/pkg/threers_bg.wasm', import.meta.url) });

// In a worker this is the OffscreenCanvas the page sent; it still has the
// element's size, style and events, so OrbitControls work on it unchanged.
const canvas = document.getElementById('c');
const dpr = Math.min(devicePixelRatio || 1, 2);
const size = () => [Math.max(1, Math.round(canvas.clientWidth * dpr)), Math.max(1, Math.round(canvas.clientHeight * dpr))];
let [w, h] = size();
canvas.width = w;
canvas.height = h;

const renderer = await THREE.WebGLRenderer.create(canvas, { antialias: true });
renderer.setSize(w, h, false);
const scene = new THREE.Scene();
scene.background = new THREE.Color(0x0d1018);
scene.add(new THREE.AmbientLight(0xffffff, 0.4));
const sun = new THREE.DirectionalLight(0xffffff, 2.5);
sun.position.set(3, 5, 4);
scene.add(sun);
const box = new THREE.Mesh(new THREE.BoxGeometry(1, 1, 1), new THREE.MeshStandardMaterial({ color: 0x6ea8fe }));
scene.add(box);
const camera = new THREE.PerspectiveCamera(45, w / h, 0.1, 100);
camera.position.set(2.5, 1.8, 3);
const controls = new THREE.OrbitControls(camera, canvas);

// The page's elements: read, write and listen to them as usual.
const status = document.getElementById('status');
let speed = +document.getElementById('speed').value;
document.getElementById('speed').addEventListener('input', (e) => { speed = +e.target.value; });

new ResizeObserver(() => {
    [w, h] = size();
    canvas.width = w;
    canvas.height = h;
    renderer.setSize(w, h, false);
    camera.aspect = w / h;
    camera.updateProjectionMatrix();
}).observe(canvas);

status.textContent = host.inWorker ? 'drawing in a worker' : 'drawing on the page';
let last = performance.now();
renderer.setAnimationLoop((now) => {
    box.rotation.y += ((now - last) / 1000) * speed;
    last = now;
    controls.update();
    renderer.render(scene, camera);
});
`);

console.log(`wrote ${relative(process.cwd(), html)}\n      ${relative(process.cwd(), mod)}`);
