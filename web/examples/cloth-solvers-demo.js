// Cloth solvers side by side: one towel each for XPBD, conjugate gradient and
// the neural optimizer (threers::cloth's `Solver`), wrung or dropped from the
// same start, and how often each passes through itself.
//
// Each has a worker and a clock of its own (cloth-player.js): one that cannot
// keep up plays in slow motion while the others go on, and waits for nobody.
// The picture is drawn in another worker (demo-host.js), and the page's own
// thread does neither.
//
// URL: `?scene=pile&fabric=silk&effort=30&detail=0.8`; `?t=4` runs to four
// simulated seconds, stops, and reports to the dev server's /__status.
import THREE, { initThreers } from '../threejs-shim.js';
import * as pkg from '../pkg/threers.js';
import { host } from '../demo-host.js';
import { ClothPlayer } from './cloth-player.js';

const { document } = host;
const $ = (id) => document.getElementById(id);
const params = new URLSearchParams(location.search);
const beacon = (p) => fetch('/__status?' + new URLSearchParams(p)).catch(() => {});
const stopAt = Number(params.get('t') ?? 0);

const RUN = { wring: 8, pile: 5 }; // s of cloth time
const REST = 3; // s, from the last one's end to starting over
const APART = { wring: 1.04, pile: 1.5 }; // m, between neighbours
const COLOURS = { xpbd: [240, 163, 94], descent: [127, 178, 255], nedo: [127, 214, 164] };

function fail(e) {
    $('err').textContent += (e && e.stack ? e.stack : String(e)) + '\n';
    $('status').textContent = 'failed';
    beacon({ error: String(e?.message ?? e) });
}

/// Stripes across the towel, so the twist can be read.
function towel([r, g, b]) {
    const W = 64, H = 4, d = new Uint8Array(W * H * 4);
    for (let y = 0; y < H; y++) for (let x = 0; x < W; x++) {
        const k = (x >> 3) & 1 ? 1 : 0.62, i = 4 * (y * W + x);
        d.set([r * k, g * k, b * k, 255], i);
    }
    const t = new THREE.DataTexture(d, W, H);
    t.colorSpace = THREE.SRGBColorSpace;
    t.magFilter = THREE.LinearFilter;
    t.needsUpdate = true;
    return t;
}

async function main() {
    await initThreers({ module_or_path: new URL('../pkg/threers_bg.wasm', import.meta.url) });
    const { WebCloth } = pkg;
    if (!WebCloth?.prototype.intersections) throw new Error('this wasm build is older than the page: rebuild web/pkg (VARIANT=full, or CLOTH=1 web/build.sh)');

    const pick = (key, allowed, otherwise) => (allowed.includes(params.get(key)) ? params.get(key) : otherwise);
    const state = {
        scene: pick('scene', ['wring', 'pile'], 'wring'),
        fabric: pick('fabric', ['silk', 'cotton', 'wool', 'denim'], 'cotton'),
        effort: Math.min(60, Math.max(6, 2 * Math.round(Number(params.get('effort') ?? 20) / 2) || 20)),
        detail: Math.min(1.5, Math.max(0.3, Number(params.get('detail') ?? 0.6) || 0.6)),
        paused: false,
    };

    // (literal selectors: the bridge to the page reads them from the source)
    const scenes = [...document.querySelectorAll('.scene')], fabrics = [...document.querySelectorAll('.fabric')];

    // ── the stage
    const canvas = $('c');
    const renderer = await THREE.WebGLRenderer.create(canvas, { antialias: true });
    renderer.shadowMap.enabled = true;
    renderer.shadowMap.type = THREE.PCFSoftShadowMap;
    renderer.toneMapping = THREE.ACESFilmicToneMapping;
    const scene = new THREE.Scene();
    scene.background = new THREE.Color(0x12141a);
    scene.fog = new THREE.Fog(0x12141a, 5, 13); // no hard edge where the floor ends
    scene.add(new THREE.HemisphereLight(0xdfe6f5, 0x3a3328, 1.3));
    const sun = new THREE.DirectionalLight(0xfff2e0, 2.8);
    sun.position.set(-2.5, 5, 4);
    sun.castShadow = true;
    sun.shadow.mapSize.set(2048, 2048);
    Object.assign(sun.shadow.camera, { left: -3, right: 3, top: 3, bottom: -3, near: 0.5, far: 14 });
    sun.shadow.radius = 3;
    sun.shadow.bias = -0.0004;
    scene.add(sun);
    const floor = new THREE.Mesh(new THREE.PlaneGeometry(30, 30), new THREE.MeshStandardMaterial({ color: 0x23262e, roughness: 0.95 }));
    floor.rotation.x = -Math.PI / 2;
    floor.receiveShadow = true;
    scene.add(floor);
    const camera = new THREE.PerspectiveCamera(30, 2.4, 0.05, 60);
    const controls = new THREE.OrbitControls(camera, canvas);
    controls.enableZoom = false;
    controls.enablePan = false;
    controls.maxPolarAngle = 1.55;

    let size = [0, 0];
    function fit() {
        const dpr = Math.min(devicePixelRatio || 1, 2);
        const w = Math.max(1, Math.round((canvas.clientWidth || 1280) * dpr)), h = Math.max(1, Math.round((canvas.clientHeight || 474) * dpr));
        if (w === size[0] && h === size[1]) return;
        size = [w, h];
        renderer.setSize(w, h, false);
        camera.aspect = w / h;
        camera.updateProjectionMatrix();
        frameAll();
    }
    /// All three in view whatever the canvas's shape.
    function frameAll() {
        const pile = state.scene === 'pile';
        const half = APART[state.scene] + (pile ? 0.75 : 0.48), tall = pile ? 1.1 : 0.42;
        const tan = Math.tan((15 * Math.PI) / 180);
        const far = Math.max(half / (tan * camera.aspect), tall / tan) + (pile ? 0.8 : 0.3);
        controls.target.set(0, pile ? 0.95 : 0.9, 0);
        const up = pile ? 0.22 : 0.16;
        camera.position.set(0, controls.target.y + far * Math.sin(up), far * Math.cos(up));
        controls.update();
    }

    // ── the three
    const three = ['xpbd', 'descent', 'nedo'].map((key, k) => ({
        key, side: k - 1, player: null, mesh: null, props: [], on: true,
        material: new THREE.MeshPhysicalMaterial({ map: towel(COLOURS[key]), roughness: 0.85, sheen: 0.4, side: THREE.DoubleSide }),
        hits: [], worst: 0, strain: 0,
    }));

    // ── the workers
    // conjugate gradient takes two forces an iteration
    const iterations = (key) => (key === 'descent' ? state.effort / 2 : key === 'nedo' ? state.effort : 0);
    for (const c of three) {
        c.player = new ClothPlayer({
            onError: stop,
            onSolver: (name) => { if (!name) without(c); },
            onTick: (t) => {
                c.strain = Math.max(c.strain, t.stats[3]);
                if (t.hits === undefined) return;
                c.hits.push([c.player.time, t.hits]);
                c.worst = Math.max(c.worst, t.hits);
                changed = true;
            },
        });
    }
    /// The neural solver where there is no WebGPU.
    function without(c) {
        if (!c.on) return;
        c.on = false;
        for (const m of [c.mesh, ...c.props]) scene.remove(m);
        $(`${c.key}-panel`).classList.add('off');
        $('nedo-hits').textContent = '–';
        $('nedo-hits-label').textContent = 'needs WebGPU, which this browser does not offer here';
    }
    function stop(why) {
        renderer.setAnimationLoop(null);
        fail(why);
    }

    function setEffort() {
        for (const c of three) if (iterations(c.key)) c.player.call('setIterations', iterations(c.key));
        $('effort-now').textContent = `${state.effort} gradients a step`;
    }

    let changed = false, rested = 0, done = false;
    function build() {
        rested = 0;
        done = false;
        // read for its mesh and colliders alone
        const start = new WebCloth(state.scene, state.fabric, state.detail);
        for (const c of three) {
            for (const m of [c.mesh, ...c.props]) if (m) scene.remove(m);
            Object.assign(c, { hits: [], worst: 0, strain: 0, mesh: null, props: [] });
            if (!c.on) continue;
            const g = new THREE.BufferGeometry();
            g.setAttribute('position', new THREE.BufferAttribute(start.positions(), 3));
            g.setAttribute('normal', new THREE.BufferAttribute(start.normals(), 3));
            g.setAttribute('uv', new THREE.BufferAttribute(start.uvs(), 2));
            g.setIndex(new THREE.BufferAttribute(start.indices(), 1));
            c.mesh = new THREE.Mesh(g, c.material);
            c.mesh.position.x = c.side * APART[state.scene];
            c.mesh.castShadow = c.mesh.receiveShadow = true;
            c.mesh.frustumCulled = false;
            scene.add(c.mesh);
            addProps(c, start.colliders());
            // `?gl=1`, which draws with WebGL2, does without WebGPU altogether
            const solver = c.key !== 'nedo' ? c.key : params.get('gl') === '1' ? null : 'gpu';
            if (!solver) { without(c); continue; }
            c.player.build({
                scene: state.scene, fabric: state.fabric, detail: state.detail, solver, iterations: iterations(c.key),
                count: true, seconds: stopAt || RUN[state.scene], positions: start.positions(), normals: start.normals(),
            });
        }
        start.free();
        $('effort-now').textContent = `${state.effort} gradients a step`;
        frameAll();
        scenes.forEach((b) => b.setAttribute('aria-pressed', String(b.dataset.scene === state.scene)));
        fabrics.forEach((b) => b.setAttribute('aria-pressed', String(b.dataset.fabric === state.fabric)));
        report();
    }
    /// What the cloth falls on: the pile's box.
    function addProps(c, f) {
        for (let o = 0; o < f.length; o += 17) {
            if (f[o] !== 4) continue;
            const m = new THREE.Mesh(
                new THREE.RoundedBoxGeometry(1.98 * f[o + 13], 1.98 * f[o + 14], 1.98 * f[o + 15], 3, f[o + 16]),
                new THREE.MeshStandardMaterial({ color: 0x6a6258, roughness: 0.7 }));
            m.position.set(f[o + 1] + c.side * APART[state.scene], f[o + 2], f[o + 3]);
            m.castShadow = m.receiveShadow = true;
            scene.add(m);
            c.props.push(m);
        }
    }

    function report() {
        // one scale for all three, so the lines compare
        const top = Math.max(20, ...three.map((c) => c.worst)), long = RUN[state.scene];
        for (const c of three) {
            if (!c.on) continue;
            const now = c.hits.length ? c.hits[c.hits.length - 1][1] : 0;
            $(`${c.key}-hits`).textContent = now.toLocaleString('en');
            $(`${c.key}-hits`).classList.toggle('bad', now > 0);
            $(`${c.key}-worst`).textContent = c.worst.toLocaleString('en');
            $(`${c.key}-strain`).textContent = `${(100 * c.strain).toFixed(0)}%`;
            const { time, ms, speed } = c.player;
            $(`${c.key}-cost`).textContent = ms ? `${ms.toFixed(ms < 10 ? 1 : 0)} ms` : '–';
            $(`${c.key}-at`).textContent = `${time.toFixed(1)} s`;
            $(`${c.key}-speed`).textContent = !c.player.ticks ? '–' : speed > 0.93 ? 'real time' : `${speed.toFixed(2)}×`;
            $(`${c.key}-line`).setAttribute('d', 'M0 35' + c.hits.map(([t, n]) => `L${((200 * t) / long).toFixed(1)} ${(35 - (33 * n) / top).toFixed(1)}`).join(''));
        }
        $('status').textContent = state.paused ? 'paused' : 'running';
    }

    // ── controls
    scenes.forEach((b) => b.addEventListener('click', () => { state.scene = b.dataset.scene; build(); }));
    fabrics.forEach((b) => b.addEventListener('click', () => { state.fabric = b.dataset.fabric; build(); }));
    $('again').addEventListener('click', build);
    $('pause').addEventListener('click', () => {
        state.paused = !state.paused;
        $('pause').setAttribute('aria-pressed', String(state.paused));
        report();
    });
    $('effort').value = String(state.effort);
    $('effort').addEventListener('input', (e) => { state.effort = Number(e.target.value); setEffort(); });

    fit();
    build();

    const began = performance.now();
    let last = began, frames = 0, longest = 0;
    renderer.setAnimationLoop((now) => {
        try {
            const dt = (now - last) / 1000;
            last = now;
            frames++;
            if (frames > 60) longest = Math.max(longest, dt);
            if (!state.paused && !done) {
                const on = three.filter((c) => c.on);
                for (const c of on) {
                    if (!c.player.advance(dt)) continue;
                    const a = c.mesh.geometry.attributes;
                    c.player.shape(a.position.array, a.normal.array);
                    a.position.needsUpdate = a.normal.needsUpdate = true;
                }
                if (changed) { changed = false; report(); }
                if (on.every((c) => c.player.finished)) {
                    if (stopAt) {
                        done = true;
                        beacon({
                            scene: state.scene, fabric: state.fabric, worker: String(host.inWorker), gpu: String(three[2].on), frames, seconds: ((now - began) / 1000).toFixed(1), longestFrameMs: (1000 * longest).toFixed(0),
                            ...Object.fromEntries(three.flatMap((c) => [[c.key, c.worst], [c.key + 'Strain', c.strain.toFixed(2)], [c.key + 'Ms', c.player.ms.toFixed(1)], [c.key + 'Speed', c.player.speed.toFixed(3)]])),
                            finite: String(on.every((c) => c.mesh.geometry.attributes.position.array.every(Number.isFinite))),
                        });
                    } else if ((rested += dt) > REST) build();
                }
            }
            fit();
            controls.update();
            renderer.render(scene, camera);
        } catch (e) {
            renderer.setAnimationLoop(null);
            fail(e);
        }
    });
}

main().catch(fail);
