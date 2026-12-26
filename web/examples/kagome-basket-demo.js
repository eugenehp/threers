// Kagome basket — wasm geometry (`WebGeometry.kagomeBasket`), wgpu renderer.

import THREE, { initThreers } from '../threejs-shim.js';
import { WebGeometry } from '../pkg/threers.js';
import { host } from '../demo-host.js';

// The page's DOM: the page itself, or a bridge to it when this runs in a
// worker (web/demo-host.js).
const { document, window } = host;

const statusEl = document.getElementById('status');
const errEl = document.getElementById('err');

/** Parts of the basket: 0 the horizontal rounds, 1–2 the diagonals, 3–4 the rims. */
const PARTS = [0, 1, 2, 3, 4];

async function main() {
    await initThreers({ module_or_path: new URL('../pkg/threers_bg.wasm', import.meta.url) });
    statusEl.textContent = 'wasm ready';

    const canvas = document.getElementById('c');
    const renderer = await THREE.WebGLRenderer.create(canvas, { antialias: true });
    renderer.setSize(canvas.width, canvas.height, false);
    renderer.shadowMap.enabled = true;

    const scene = new THREE.Scene();
    scene.background = new THREE.Color(0x1c1e21);
    scene.add(new THREE.AmbientLight(0xffffff, 0.35));
    const sun = new THREE.DirectionalLight(0xfff5e6, 2.8);
    sun.position.set(34, 40, 6);
    sun.castShadow = true;
    sun.shadow.mapSize.set(2048, 2048);
    Object.assign(sun.shadow.camera, { left: -30, right: 30, top: 30, bottom: -30, near: 1, far: 120 });
    scene.add(sun);

    const ground = new THREE.Mesh(
        new THREE.PlaneGeometry(600, 600),
        new THREE.MeshStandardMaterial({ color: 0x8a8379, roughness: 0.85, metalness: 0 }),
    );
    ground.rotation.x = -Math.PI / 2;
    ground.receiveShadow = true;
    scene.add(ground);

    const camera = new THREE.PerspectiveCamera(32, canvas.width / canvas.height, 1, 400);
    camera.position.set(30, 34, 42);
    const controls = new THREE.OrbitControls(camera, canvas);
    controls.target.set(0, 5, 0);
    controls.enableDamping = true;
    controls.update();

    // The rounds and rims in a darker cane than the diagonals.
    const dark = new THREE.MeshStandardMaterial({ color: 0xc28a52, roughness: 0.55, metalness: 0 });
    const light = new THREE.MeshStandardMaterial({ color: 0xeed7a8, roughness: 0.55, metalness: 0 });

    const basket = new THREE.Group();
    scene.add(basket);
    const inputs = ['around', 'width', 'flare'].map((id) => document.getElementById(id));
    const outputs = ['around', 'width', 'flare'].map((id) => document.querySelector(`output[for=${id}]`));

    function build() {
        const [around, width, flare] = inputs.map((el) => Number(el.value));
        inputs.forEach((el, i) => { outputs[i].textContent = el.value; });
        for (const child of [...basket.children]) basket.remove(child);
        for (const part of PARTS) {
            const geom = { _w: WebGeometry.kagomeBasket(part, around, width, flare) };
            const mesh = new THREE.Mesh(geom, part === 1 || part === 2 ? light : dark);
            mesh.castShadow = true;
            mesh.receiveShadow = true;
            basket.add(mesh);
        }
        statusEl.textContent = `${around} strips around · wasm ready`;
    }
    for (const el of inputs) el.addEventListener('input', () => {
        try { build(); } catch (e) { errEl.textContent = e && e.stack ? e.stack : String(e); }
    });
    build();

    let spinning = true;
    canvas.addEventListener('pointerdown', () => { spinning = false; });
    let prev = performance.now();
    function frame(now) {
        if (spinning) basket.rotation.y += (now - prev) * 0.00015;
        prev = now;
        controls.update();
        renderer.render(scene, camera);
        requestAnimationFrame(frame);
    }
    requestAnimationFrame(frame);
}

main().catch((e) => {
    errEl.textContent = e && e.stack ? e.stack : String(e);
    statusEl.textContent = 'failed';
});
