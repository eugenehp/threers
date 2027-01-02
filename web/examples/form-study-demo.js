// Form study: a coloured, lit scene drawn as a white model through
// FormStudyPass, its controls set straight onto the pass.
import THREE, { initThreers } from '../threejs-shim.js';
import { host } from '../demo-host.js';

// The page's DOM: the page itself, or a bridge to it when this runs in a
// worker (web/demo-host.js).
const { document, window } = host;

const statusEl = document.getElementById('status');
const infoEl = document.getElementById('info');
const errEl = document.getElementById('err');
// Reports to a dev server, if one is listening.
const beacon = (p) => fetch('/__status?' + new URLSearchParams(p)).catch(() => {});
window.addEventListener('error', (e) => { errEl.textContent += `${e.message}\n`; beacon({ error: e.message }); });
window.addEventListener('unhandledrejection', (e) => { errEl.textContent += `${e.reason}\n`; beacon({ error: String(e.reason) }); });

await initThreers({ module_or_path: '/web/pkg/threers_bg.wasm' });
const canvas = document.getElementById('c');
const dpr = Math.min(window.devicePixelRatio || 1, 2);
canvas.width = Math.round(canvas.clientWidth * dpr);
canvas.height = Math.round(canvas.clientWidth * dpr * 9 / 16);
const renderer = await THREE.WebGLRenderer.create(canvas, { antialias: true });
renderer.shadowMap.enabled = true;

// A coloured, lit scene: glossy, metallic and matte shapes on a floor.
const scene = new THREE.Scene();
scene.background = new THREE.Color(0x1a2230);
scene.add(new THREE.HemisphereLight(0xa8c4ff, 0x2c241c, 0.8));
const sun = new THREE.DirectionalLight(0xfff2e0, 2.6);
sun.position.set(4, 7, 3);
sun.castShadow = true;
Object.assign(sun.shadow.camera, { left: -6, right: 6, top: 6, bottom: -6, near: 0.5, far: 30 });
scene.add(sun);

const floor = new THREE.Mesh(
    new THREE.PlaneGeometry(40, 40),
    new THREE.MeshStandardMaterial({ color: 0x5a5046, roughness: 0.85 }),
);
floor.rotation.x = -Math.PI / 2;
floor.receiveShadow = true;
scene.add(floor);

const add = (geometry, color, roughness, metalness, [x, y, z], yaw = 0) => {
    const m = new THREE.Mesh(geometry, new THREE.MeshStandardMaterial({ color, roughness, metalness }));
    m.position.set(x, y, z);
    m.rotation.y = yaw;
    m.castShadow = true;
    m.receiveShadow = true;
    scene.add(m);
    return m;
};
add(new THREE.TeapotGeometry(0.9, 12), 0xc8553d, 0.35, 0, [0, 0.9, 0], 0.6);
add(new THREE.RoundedBoxGeometry(1.4, 1.4, 1.4, 4, 0.18), 0x3d7fc8, 0.5, 0, [-2.4, 0.7, -0.6], 0.5);
const knot = add(new THREE.TorusKnotGeometry(0.5, 0.16, 160, 24, 2, 3), 0xd8b050, 0.25, 1, [2.3, 1.0, -0.4]);
add(new THREE.CylinderGeometry(0.5, 0.5, 2.6, 48), 0x6a9a58, 0.6, 0, [-0.6, 1.3, -3.0]);
add(new THREE.SphereGeometry(0.55, 64, 32), 0xb070c8, 0.1, 0, [1.2, 0.55, 1.8]);
add(new THREE.BoxGeometry(1.0, 0.5, 1.0), 0xe0e0e0, 0.7, 0, [-1.6, 0.25, 1.6], 0.8);
add(new THREE.IcosahedronGeometry(0.6, 0), 0xe08a3c, 0.4, 0, [3.2, 0.6, 1.6], 0.3);
add(new THREE.TorusGeometry(0.55, 0.2, 24, 64), 0x48b8a8, 0.3, 0, [-3.4, 0.2, 2.2]).rotation.x = -Math.PI / 2;

const camera = new THREE.PerspectiveCamera(40, canvas.width / canvas.height, 0.1, 60);
camera.position.set(3.2, 3.6, 7.4);
const controls = new THREE.OrbitControls(camera, canvas);
controls.target.set(0, 0.8, -0.4);
controls.enableDamping = true;
controls.update();

const composer = new THREE.EffectComposer(renderer);
composer.addPass(new THREE.RenderPass(scene, camera));
const study = new THREE.FormStudyPass(scene, camera);
composer.addPass(study);
composer.addPass(new THREE.OutputPass());

// The controls, each straight onto the pass's parameter of the same name.
const $ = (id) => document.getElementById(id);
for (const name of ['bands', 'shadow', 'softness', 'cavity', 'tint', 'background', 'thickness']) {
    const el = $(name);
    const show = () => { $(name + 'v').textContent = el.value; study[name] = Number(el.value); };
    el.addEventListener('input', show);
    show();
}
$('outline').addEventListener('change', () => { study.outline = $('outline').checked; });
$('supersample').addEventListener('change', () => { study.supersample = Number($('supersample').value); });
$('on').addEventListener('change', () => { study.enabled = $('on').checked; });

statusEl.textContent = String(renderer._w.backend?.() ?? renderer._w.backend ?? 'running');
let frames = 0, last = performance.now(), drawn = 0;
function frame(now) {
    knot.rotation.y += 0.004;
    controls.update();
    composer.render();
    frames++;
    if (++drawn === 30) beacon({ ok: 1, backend: statusEl.textContent });
    if (now - last > 1000) {
        infoEl.textContent = `${((frames * 1000) / (now - last)).toFixed(0)} fps`;
        frames = 0;
        last = now;
    }
    requestAnimationFrame(frame);
}
requestAnimationFrame(frame);
