// Chip floorplan: a two-die SoC package to scale, built from a measured
// floorplan table (millimetres from the centre of the substrate top; X and Z
// in the package plane, Y up), and a cross-section of the silicon itself
// built from a table of the transistor and wiring layers (nanometres).
//
// Package view: where the package and die models are present (local
// copies), the real substrate, interposer, DRAM, lid and the die surfaces
// with every function block; else every block is a box on its die. Either
// way blocks are coloured by function, hover names one, a legend row picks
// out one function.
//
// Transistors view: one patch of standard cells, 16 gates by 4 cells, with
// its fins, gates, spacers, source/drain contacts and wiring layers M0–M9,
// the dielectric between them removed.
//
// The tables and models are not in the repository: they ship in the
// `site-media` release (`bash web/scripts/site-media.sh fetch` puts them in
// web/workstation/). The same floorplan as `cargo run --example chip_floorplan`.
//
// Run by ../demo-host.js in a worker where the browser can draw in one;
// `?gl=1` draws with WebGL2, `?boxes=1` skips the models.

import THREE, { initThreers } from '../threejs-shim.js';
import { host } from '../demo-host.js';

const { document } = host;
const $ = (id) => document.getElementById(id);
const statusEl = $('status');
const errEl = $('err');
const params = new URL(location.href).searchParams;

// ---- Package ----

// Stack heights in mm, from the substrate top (the models agree: the dies
// sit face down on the interposer, their circuits at 0.12–0.24 and the bare
// silicon back above to 0.9).
const SUBSTRATE_BOTTOM = -1.2, INTERPOSER_TOP = 0.1, DIE_FACE = 0.12, DIE_TOP = 0.9, DRAM_TOP = 0.9;
// Boxes: a block's height above the die top is its roof (its tallest
// feature, from the table) times this, so the functions read apart.
const BOX_EXAGGERATION = 4, BOX_INSET = 0.03, DIM_H = 0.03;

// Function groups: key, label, sRGB colour.
const GROUPS = [
    ['cpu', 'CPU', 0x6df2b4],
    ['gpu', 'GPU', 0x8f7bff],
    ['ane', 'Neural Engine', 0xff63b8],
    ['memory', 'Cache + memory interfaces', 0x4fd4ff],
    ['media', 'Media engines', 0xff6a5b],
    ['display', 'Display', 0xe8f0ff],
    ['tb', 'Thunderbolt 5', 0x4b86ff],
    ['ssd', 'SSD controller', 0xff9f3d],
    ['fabric', 'Fabric, die-to-die', 0xb9c8e6],
    ['misc', 'PCIe, Secure Enclave, DSP, other', 0x8a8f9c],
];
const KIND_GROUP = {
    cpuSuper: 'cpu', cpuPerf: 'cpu', l2: 'cpu', l2ctl: 'cpu', sme: 'cpu',
    gpu: 'gpu', gpuL2: 'gpu', hub: 'gpu',
    ane: 'ane', aneMem: 'ane', aneFront: 'ane',
    slc: 'memory', ddr: 'memory',
    media: 'media', isp: 'media',
    display: 'display', phy: 'display',
    tb: 'tb', ssd: 'ssd',
    d2d: 'fabric', d2dUltra: 'fabric', fabric: 'fabric',
};
const groupOf = (kind) => GROUPS.findIndex(([k]) => k === (KIND_GROUP[kind] ?? 'misc'));
// The die model tags each vertex with its block kind: index into this list,
// times 31, in the red of its vertex colour.
const DIE_KINDS = 'ground cpuSuper cpuPerf l2 l2ctl sme ane aneMem aneFront isp display phy io ssd tb sep dsp unknown gpu gpuL2 hub slc ddr media d2d d2dUltra fabric'.split(' ');
// Roofs when the solids table is missing (mm above the die face).
const DEFAULT_ROOF = 0.06;

const rectOf = (r) => [r.x[0], r.x[1], r.z[0], r.z[1]];
const area = ([x0, x1, z0, z1]) => (x1 - x0) * (z1 - z0);
const hex = (n) => '#' + n.toString(16).padStart(6, '0');
const esc = (s) => String(s).replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c]);
const smooth = (t) => t * t * (3 - 2 * t);
const clamp01 = (t) => Math.min(1, Math.max(0, t));

function fail(msg) {
    statusEl.textContent = 'error';
    errEl.textContent = msg;
}

async function getJson(url) {
    const res = await fetch(url).catch(() => null);
    return res && res.ok ? res.json() : null;
}

// Boxes, merged into one geometry: `boxes` is a list of [x0, x1, y0, y1, z0, z1].
function mergedBoxes(boxes) {
    const pos = new Float32Array(boxes.length * 72), nrm = new Float32Array(boxes.length * 72);
    const idx = new Uint32Array(boxes.length * 36);
    // the six faces: normal, then four corners as (x, y, z) picks of [lo, hi]
    const faces = [
        [[1, 0, 0], [[1, 0, 0], [1, 1, 0], [1, 1, 1], [1, 0, 1]]],
        [[-1, 0, 0], [[0, 0, 1], [0, 1, 1], [0, 1, 0], [0, 0, 0]]],
        [[0, 1, 0], [[0, 1, 0], [0, 1, 1], [1, 1, 1], [1, 1, 0]]],
        [[0, -1, 0], [[0, 0, 0], [1, 0, 0], [1, 0, 1], [0, 0, 1]]],
        [[0, 0, 1], [[0, 0, 1], [1, 0, 1], [1, 1, 1], [0, 1, 1]]],
        [[0, 0, -1], [[1, 0, 0], [0, 0, 0], [0, 1, 0], [1, 1, 0]]],
    ];
    let v = 0, t = 0;
    for (const [x0, x1, y0, y1, z0, z1] of boxes) {
        const lim = [[x0, x1], [y0, y1], [z0, z1]];
        for (const [n, corners] of faces) {
            const base = v;
            for (const c of corners) {
                pos.set([lim[0][c[0]], lim[1][c[1]], lim[2][c[2]]], v * 3);
                nrm.set(n, v * 3);
                v++;
            }
            idx.set([base, base + 1, base + 2, base, base + 2, base + 3], t);
            t += 6;
        }
    }
    const g = new THREE.BufferGeometry();
    g.setAttribute('position', new THREE.BufferAttribute(pos, 3));
    g.setAttribute('normal', new THREE.BufferAttribute(nrm, 3));
    g.setIndex(new THREE.BufferAttribute(idx, 1));
    return g;
}

// A small deterministic random source, so the patch is the same each load.
function rng(seed) {
    let s = seed >>> 0;
    return () => {
        s = (s + 0x6d2b79f5) >>> 0;
        let t = s;
        t = Math.imul(t ^ (t >>> 15), t | 1);
        t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
        return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
    };
}

// Load timeline, ms from the module's start: `__chipFloorplan.marks`.
const T0 = performance.now();
const marks = [];
const mark = (name) => marks.push([name, Math.round(performance.now() - T0)]);

async function main() {
    // The tables first: without the floorplan there is nothing to draw.
    const dataUrl = (name) => new URL(`../workstation/${name}`, import.meta.url);
    // The models (24 MB) start downloading now, alongside everything else;
    // the page draws boxes until they are in.
    const modelBytes = params.get('boxes') === '1' ? Promise.resolve(null) : Promise.all(['package', 'die'].map((n) =>
        fetch(dataUrl(`models/${n}.glb`)).then((r) => (r.ok ? r.arrayBuffer() : null)).catch(() => null)));
    const [plan, solids, wiring] = await Promise.all([
        getJson(dataUrl('data/floorplan.json')), getJson(dataUrl('data/solids.json')), getJson(dataUrl('data/wiring.json')),
    ]);
    if (!plan) {
        fail(`No floorplan table at ${dataUrl('data/floorplan.json').pathname}.\nRun: bash web/scripts/site-media.sh fetch`);
        return;
    }
    mark('tables');
    const roofOf = (kind) => solids?.die?.roof?.[kind] ?? DEFAULT_ROOF;

    await initThreers({ module_or_path: new URL('../pkg/threers_bg.wasm', import.meta.url) });
    mark('wasm');

    const canvas = $('c');
    const dpr = Math.min(devicePixelRatio || 1, 2);
    // Drawn at `dpr` × `scale`: scale drops while a slow GPU is dragged
    // around, and comes back when the view rests.
    let scale = 1;
    const size = () => [Math.max(1, Math.round(canvas.clientWidth * dpr * scale)), Math.max(1, Math.round(canvas.clientHeight * dpr * scale))];
    let [w, h] = size();
    canvas.width = w;
    canvas.height = h;

    // ?gl=1: WebGL2 (in a worker demo-host hides navigator.gpu; on the page, ask).
    const gl = params.get('gl') === '1';
    let wake = 2; // frames still to draw
    let settle = 2; // frames to draw after a change (more with temporal AA)
    // anything that changes the picture: draw again (and restart the mean)
    const poke = (n = settle) => { wake = Math.max(wake, n); accDirty = true; };
    const stats = params.get('stats') === '1';
    const renderer = await THREE.WebGLRenderer.create(canvas, { antialias: true, trackTimestamp: stats, ...(gl ? { backend: 'webgl2' } : {}) });
    // 4× MSAA, and temporal AA over it while the view rests: the die's
    // circuits are finer than a pixel from most views and crawl without it.
    // ?aa=fast for MSAA alone.
    const aa = params.get('aa') ?? 'high';
    try { renderer.antialiasLevel = aa; } catch (_) { /* older build: MSAA only */ }
    if (aa === 'high') settle = 32;
    renderer.setSize(w, h, false);
    mark('renderer');
    // Neutral keeps the function colours saturated where ACES would wash
    // them toward white.
    renderer.toneMapping = THREE.NeutralToneMapping;
    renderer.toneMappingExposure = 1.0;
    renderer.shadowMap.enabled = true;
    renderer.shadowMap.type = THREE.PCFSoftShadowMap;
    // Nothing that casts moves unless the page moves it: redraw the shadow
    // maps then (`shadowsDirty`), not every frame. ?shadows=auto for each frame.
    const staticShadows = params.get('shadows') !== 'auto';
    renderer.shadowMap.autoUpdate = !staticShadows;
    let shadowsDirty = true;
    // A studio room to reflect in: silicon, copper and the lid are metals,
    // and a metal with nothing to reflect is black.
    const environment = new THREE.PMREMGenerator(renderer).fromScene(new THREE.RoomEnvironment(), 0.04, 0.1, 100, 128).texture;
    mark('environment');
    // At rest, the picture converges: each frame adds one more jittered
    // sample (each 4× multisampled) to a mean, up to ACC_SAMPLES, then the
    // page stops drawing. While the view moves: MSAA and temporal AA.
    // ?accumulate=0 keeps the moving path at rest too.
    const ACC_SAMPLES = 48;
    let composer = null, accPass = null, accDirty = true;
    if (params.get('accumulate') !== '0' && THREE.AccumulatePass && THREE.EffectComposer) {
        composer = new THREE.EffectComposer(renderer);
        accPass = new THREE.AccumulatePass(null, null, { maxSamples: ACC_SAMPLES, autoReset: true });
        composer.addPass(accPass);
        composer.addPass(new THREE.OutputPass());
        composer.setSize(w, h);
    }

    const mat = (color, metalness, roughness, extra = {}) =>
        new THREE.MeshStandardMaterial({ color, metalness, roughness, ...extra });

    const pkg = new THREE.Scene();
    pkg.background = new THREE.Color(0x06070a);
    pkg.environment = environment;
    pkg.environmentIntensity = 0.45;
    pkg.add(new THREE.AmbientLight(0xffffff, 0.08));
    const key = new THREE.DirectionalLight(0xfff4e8, 2.2);
    key.position.set(30, 60, 22);
    key.castShadow = true;
    // The package spans ±19 × ±30 mm: fit the shadow map to it, so a block a
    // tenth of a millimetre tall still throws a shadow a few texels long.
    Object.assign(key.shadow.camera, { left: -36, right: 36, top: 36, bottom: -36, near: 1, far: 160 });
    key.shadow.mapSize.set(2048, 2048);
    key.shadow.bias = -0.0004;
    key.shadow.normalBias = 0.01;
    key.shadow.radius = 2;
    pkg.add(key);
    const rim = new THREE.DirectionalLight(0x9cc8ff, 0.6);
    rim.position.set(-60, 30, -50);
    pkg.add(rim);

    // A floor that only shows the package's shadow, so it sits on something.
    const floor = new THREE.Mesh(new THREE.PlaneGeometry(400, 400), new THREE.ShadowMaterial({ opacity: 0.45 }));
    floor.rotation.x = -Math.PI / 2;
    floor.position.y = SUBSTRATE_BOTTOM - 0.05;
    floor.receiveShadow = true;
    pkg.add(floor);

    // A box spanning `rect` in X/Z and y0..y1.
    const unitBox = new THREE.BoxGeometry(1, 1, 1);
    const slab = ([x0, x1, z0, z1], y0, y1, m) => {
        const mesh = new THREE.Mesh(unitBox, m);
        mesh.scale.set(x1 - x0, y1 - y0, z1 - z0);
        mesh.position.set((x0 + x1) / 2, (y0 + y1) / 2, (z0 + z1) / 2);
        mesh.castShadow = true;
        mesh.receiveShadow = true;
        return mesh;
    };

    // Blocks: the table's, with their function, area and roof.
    const groupArea = GROUPS.map(() => 0);
    const groupCount = GROUPS.map(() => 0);
    const items = plan.blocks.map((b) => {
        const r = rectOf(b);
        const g = groupOf(b.kind);
        const a = area(r);
        groupArea[g] += a;
        groupCount[g] += 1;
        return { block: b, rect: r, group: g, area: a, roof: roofOf(b.kind) };
    });
    const dieArea = { cpu: area(rectOf(plan.dies.cpu)), gpu: area(rectOf(plan.dies.gpu)) };

    // ---- The models, where present ----
    // Set once the models are in (see `useModels` below); boxes until then.
    let model = null;
    const layersEl = $('model-layers');
    layersEl.style.display = 'none';

    // The package as boxes, every block a box on its die: what the page
    // draws without the models, and while they load.
    const boxPkg = new THREE.Group();
    pkg.add(boxPkg);
    const boxItems = new THREE.Group();
    boxPkg.add(boxItems);
    const groupMats = GROUPS.map(([, , c]) => mat(c, 0.1, 0.42, { emissive: c, emissiveIntensity: 0.1 }));
    const hotMats = GROUPS.map(([, , c]) => mat(c, 0.1, 0.35, { emissive: c, emissiveIntensity: 0.65 }));
    const dimMat = mat(0x262a33, 0.3, 0.6);
    {
        boxPkg.add(slab(rectOf(plan.substrate), SUBSTRATE_BOTTOM, 0, mat(0x1b2a22, 0, 0.72)));
        boxPkg.add(slab(rectOf(plan.interposer), 0, INTERPOSER_TOP, mat(0x5a5f6a, 0.9, 0.32)));
        const silicon = mat(0x2a2e38, 0.85, 0.22);
        for (const die of [plan.dies.cpu, plan.dies.gpu]) boxPkg.add(slab(rectOf(die), DIE_FACE, DIE_TOP, silicon));
        const dummy = mat(0x3a3e46, 0.6, 0.45);
        for (const d of plan.dummies) boxPkg.add(slab(rectOf(d), DIE_FACE, DIE_TOP, dummy));
        const dram = mat(0x101114, 0.05, 0.5);
        const dramLid = mat(0x30343c, 0.9, 0.28);
        for (const d of plan.dram) {
            const r = rectOf(d);
            boxPkg.add(slab(r, 0, DRAM_TOP - 0.06, dram));
            boxPkg.add(slab([r[0] + 0.5, r[1] - 0.5, r[2] + 0.5, r[3] - 0.5], DRAM_TOP - 0.06, DRAM_TOP, dramLid));
        }
        const cap = mat(0xc29a62, 0.8, 0.3);
        const capBody = mat(0x3b2f26, 0.1, 0.6);
        for (const c of plan.capacitors) {
            boxPkg.add(slab([c.x - 0.3, c.x + 0.3, c.z - 0.15, c.z + 0.15], 0, 0.3, capBody));
            boxPkg.add(slab([c.x - 0.3, c.x - 0.18, c.z - 0.155, c.z + 0.155], 0, 0.31, cap));
            boxPkg.add(slab([c.x + 0.18, c.x + 0.3, c.z - 0.155, c.z + 0.155], 0, 0.31, cap));
        }
        for (const it of items) {
            const [x0, x1, z0, z1] = it.rect;
            it.rest = it.roof * BOX_EXAGGERATION;
            it.h = it.rest;
            it.mesh = slab([x0 + BOX_INSET, x1 - BOX_INSET, z0 + BOX_INSET, z1 - BOX_INSET], DIE_TOP, DIE_TOP + it.rest, groupMats[it.group]);
            boxItems.add(it.mesh);
        }
    }
    // The top of the blocks, for picking with the pointer.
    const pickY = (it) => model ? DIE_FACE + it.roof : DIE_TOP + (it.h ?? 0) + boxItems.position.y;

    // With models: the hovered block glows through a lit box over it.
    const hoverBox = new THREE.Mesh(unitBox, mat(0xffffff, 0, 0.5, { transparent: true, opacity: 0.35, emissive: 0xffffff, emissiveIntensity: 0.9, depthWrite: false }));
    hoverBox.visible = false;
    pkg.add(hoverBox);

    // A millimetre scale on the substrate's near edge: 10 mm in 1 mm ticks.
    {
        const sx = plan.substrate.x[1] - 1.2, sz0 = plan.substrate.z[0] + 2, y = 0.01;
        const ticks = [[sx - 0.05, sx + 0.05, y, y + 0.03, sz0, sz0 + 10]];
        for (let i = 0; i <= 10; i++) {
            const len = i % 5 === 0 ? 0.9 : 0.5;
            ticks.push([sx - len, sx, y, y + 0.03, sz0 + i - 0.04, sz0 + i + 0.04]);
        }
        var ruler = new THREE.Mesh(mergedBoxes(ticks), mat(0xd3d3ce, 0, 0.6, { emissive: 0xd3d3ce, emissiveIntensity: 0.15 }));
        pkg.add(ruler);
    }

    // ---- Transistors: the cross-section ----
    const nano = wiring ? buildNano(wiring, environment, mat) : null;
    mark('nano built');

    // ---- Legend: one row a function, clicking picks it out ----
    const totalBlocks = groupArea.reduce((s, a) => s + a, 0);
    const legend = $('legend');
    let focus = -1;
    let hovered = null;
    const rows = GROUPS.map(([, label, c], i) => {
        const row = document.createElement('button');
        row.className = 'row';
        row.innerHTML = `<span class="sw" style="background:${hex(c)}"></span><span class="lbl">${esc(label)}</span>` +
            `<span class="num">${groupArea[i].toFixed(1)} mm²<small>${(100 * groupArea[i] / totalBlocks).toFixed(0)}%</small></span>`;
        row.addEventListener('click', () => setFocus(focus === i ? -1 : i));
        legend.appendChild(row);
        return row;
    });
    const boxMaterial = (it) => it === hovered ? hotMats[it.group] : focus < 0 || it.group === focus ? groupMats[it.group] : dimMat;
    let tint = true;
    const setFocus = (g) => {
        focus = g;
        rows.forEach((r, i) => {
            r.classList.toggle('on', i === g);
            r.classList.toggle('off', g >= 0 && i !== g);
        });
        if (model) model.paint(tint, focus);
        else for (const it of items) it.mesh.material = boxMaterial(it);
        poke();
    };

    // Model layers: the lid and the silicon backs hide the circuits; lift
    // raises them off to show how they stack.
    let showLid = false, showBacks = false;
    if (model) {
        const lidEl = $('show-lid'), backsEl = $('show-backs'), tintEl = $('show-tint');
        lidEl.addEventListener('change', (e) => { showLid = e.target.checked; setHover(null); });
        backsEl.addEventListener('change', (e) => { showBacks = e.target.checked; setHover(null); });
        tintEl.addEventListener('change', (e) => { tint = e.target.checked; model.paint(tint, focus); poke(); });
        model.paint(tint, focus);
    }

    // Labels pinned to the scenes, drawn by the page over the canvas.
    const stage = $('stage');
    const makeLabel = (text, p, cls = '') => {
        const el = document.createElement('div');
        el.className = `lab ${cls}`;
        el.textContent = text;
        stage.appendChild(el);
        return { el, p, last: '', lift: 0, side: cls.includes('side') };
    };
    const dieTop = DIE_TOP;
    const pkgLabels = [
        makeLabel('CPU die', new THREE.Vector3((plan.dies.cpu.x[0] + plan.dies.cpu.x[1]) / 2, dieTop, plan.dies.cpu.z[1])),
        makeLabel('GPU die', new THREE.Vector3((plan.dies.gpu.x[0] + plan.dies.gpu.x[1]) / 2, dieTop, plan.dies.gpu.z[1])),
        makeLabel('DRAM', new THREE.Vector3((plan.dram[0].x[0] + plan.dram[0].x[1]) / 2, DRAM_TOP, (plan.dram[0].z[0] + plan.dram[0].z[1]) / 2)),
        makeLabel('10 mm', new THREE.Vector3(plan.substrate.x[1] - 1.2, 0.2, plan.substrate.z[0] + 7), 'small'),
    ];
    const nanoLabels = nano ? nano.labels.map(([t, p, cls]) => makeLabel(t, p, cls)) : [];
    let labelsOn = true;
    $('labels').addEventListener('change', (e) => {
        labelsOn = e.target.checked;
        for (const l of [...pkgLabels, ...nanoLabels]) l.last = '';
    });

    // ---- Camera ----
    // The panel covers the canvas's left on a wide screen, so the
    // projection's centre moves to the middle of what is left (a view offset)
    // and each view is framed to fit there.
    // near and far follow the view's distance (see `fitDepth`): a fixed
    // 0.05–4000 left too little depth precision for the model's layers, a
    // few micrometres apart, and they flickered.
    const camera = new THREE.PerspectiveCamera(30, w / h, 0.5, 1000);
    const controls = new THREE.OrbitControls(camera, canvas);
    controls.enableDamping = true;
    const panel = $('panel');
    let free = { left: 0, width: 1, height: 1 }; // the canvas area not under the panel, CSS px
    const frame = () => {
        const cr = canvas.getBoundingClientRect();
        const pr = panel.getBoundingClientRect();
        const cw = Math.max(1, cr.width), ch = Math.max(1, cr.height);
        const overlays = pr.width > 0 && pr.top < cr.bottom && pr.bottom > cr.top && pr.right < cw * 0.6;
        const left = overlays ? pr.right - cr.left + 8 : 0;
        free = { left, width: Math.max(1, cw - left), height: ch };
        const cx = left + free.width / 2;
        camera.aspect = cw / ch;
        if (cx > cw / 2 + 1) camera.setViewOffset(2 * cx * dpr, ch * dpr, 0, 0, cw * dpr, ch * dpr);
        else camera.clearViewOffset();
        camera.updateProjectionMatrix();
    };
    // Distance at which a box of half-extents (sx across, sy up the screen)
    // fills the free area with a margin.
    const fitDistance = (sx, sy) => {
        const t = Math.tan(THREE.MathUtils.degToRad(camera.fov / 2));
        return 1.12 * Math.max(sy / t, sx / (t * free.width / free.height));
    };
    const sub = plan.substrate;
    const halfX = (sub.x[1] - sub.x[0]) / 2, halfZ = (sub.z[1] - sub.z[0]) / 2;
    // Views as spherical offsets from a target. Plan looks straight down with
    // +X up the screen: a hair off vertical, from the -X side, so the
    // controls keep the world's up.
    const views = {
        orbit: () => ({ target: new THREE.Vector3(-1, 0, 0), r: fitDistance(halfZ * 1.05, halfX * 1.3), phi: 0.86, theta: 0.82 }),
        plan: () => ({ target: new THREE.Vector3(0, 0, 0), r: fitDistance(halfZ, halfX) + 1.5, phi: 0.0015, theta: -Math.PI / 2 }),
        // the circuits close up: a corner of the GPU die and its neighbours
        close: () => ({ target: new THREE.Vector3(-0.5, DIE_FACE, -3.5), r: 9, phi: 0.95, theta: 0.6 }),
        nano: () => ({ target: new THREE.Vector3(0, nano.height * 0.42, 0), r: fitDistance(nano.width * 0.75, nano.height * 0.62), phi: 1.12, theta: 0.72 }),
        nanoTop: () => ({ target: new THREE.Vector3(0, nano.height * 0.3, 0), r: fitDistance(nano.width * 0.55, nano.height * 0.6), phi: 1.5, theta: 0.0001 }),
    };
    const sph = new THREE.Spherical();
    const place = (target, r, phi, theta) => {
        sph.set(r, phi, theta);
        camera.position.setFromSpherical(sph).add(target);
        controls.target.copy(target);
        camera.lookAt(target);
    };
    let mode = 'package';
    let glide = null;
    const viewButtons = ['orbit', 'plan', 'close', 'nano', 'nanoTop'];
    const setView = (v, animate = true) => {
        const to = views[v]();
        for (const k of viewButtons) $(`view-${k}`)?.classList.toggle('active', k === v);
        if (!animate) { place(to.target, to.r, to.phi, to.theta); controls.update(); return; }
        sph.setFromVector3(camera.position.clone().sub(controls.target));
        const from = { target: controls.target.clone(), r: sph.radius, phi: sph.phi, theta: sph.theta };
        while (to.theta - from.theta > Math.PI) to.theta -= 2 * Math.PI;
        while (to.theta - from.theta < -Math.PI) to.theta += 2 * Math.PI;
        glide = { from, to, t0: performance.now() };
    };
    for (const k of viewButtons) $(`view-${k}`)?.addEventListener('click', () => setView(k));
    canvas.addEventListener('pointerdown', () => { glide = null; });
    canvas.addEventListener('wheel', () => { glide = null; });

    // Modes: the package (mm) or the transistors (nm); each has its panel.
    const setMode = (m) => {
        mode = m;
        $('mode-package').classList.toggle('active', m === 'package');
        $('mode-nano').classList.toggle('active', m === 'nano');
        $('pane-package').style.display = m === 'package' ? '' : 'none';
        $('pane-nano').style.display = m === 'nano' ? '' : 'none';
        for (const l of [...pkgLabels, ...nanoLabels]) l.last = '';
        setHover(null);
        controls.minDistance = m === 'nano' ? 4 : 1.5;
        controls.maxDistance = m === 'nano' ? 600 : 400;
        glide = null;
        setView(m === 'nano' ? 'nano' : 'orbit', false);
        frame();
        shadowsDirty = true;
        poke();
    };
    $('mode-package').addEventListener('click', () => setMode('package'));
    $('mode-nano').addEventListener('click', () => nano && setMode('nano'));
    if (!nano) $('mode-nano').disabled = true;

    let lift = 0;
    $('lift').addEventListener('input', (e) => { lift = +e.target.value; poke(); });

    // ---- Hover ----
    const tip = $('tip');
    const raycaster = new THREE.Raycaster();
    const ndc = new THREE.Vector2();
    let tipShown = false;
    let tipKey = null;
    const showTip = (key, html, x, y) => {
        if (key !== tipKey) { tipKey = key; if (key) tip.innerHTML = html; }
        if (key) {
            const tx = Math.min(x + 16, free.left + free.width - 270);
            tip.style.transform = `translate(${Math.round(tx)}px, ${Math.round(y + 18)}px)`;
        }
        if (!!key !== tipShown) { tipShown = !!key; tip.style.opacity = key ? '1' : '0'; }
        canvas.style.cursor = key ? 'pointer' : '';
    };
    const blockTip = (it) => {
        const b = it.block;
        const [x0, x1, z0, z1] = it.rect;
        return `<b>${esc(b.name)}</b><span style="color:${hex(GROUPS[it.group][2])}">${esc(GROUPS[it.group][1])}</span>` +
            `<span>${b.die.toUpperCase()} die · ${it.area.toFixed(2)} mm² (${(100 * it.area / dieArea[b.die]).toFixed(1)}% of the die)</span>` +
            `<span>${(x1 - x0).toFixed(2)} × ${(z1 - z0).toFixed(2)} mm · ${(it.roof * 1000).toFixed(0)} µm tall</span>`;
    };
    const setHover = (it, x, y) => {
        if (hovered !== it) {
            const was = hovered;
            hovered = it;
            if (!model) { if (was) was.mesh.material = boxMaterial(was); if (it) it.mesh.material = boxMaterial(it); }
            if (model) {
                hoverBox.visible = !!it;
                if (it) {
                    const [x0, x1, z0, z1] = it.rect;
                    const y1 = DIE_FACE + it.roof + 0.01;
                    hoverBox.scale.set(x1 - x0, y1 - DIE_FACE, z1 - z0);
                    hoverBox.position.set((x0 + x1) / 2, (DIE_FACE + y1) / 2, (z0 + z1) / 2);
                }
            }
        }
        showTip(it ? 'b' + it.block.id : null, it ? blockTip(it) : '', x, y);
    };
    // The block under a ray: walk down through the block tops (picking on
    // the table's rectangles, not the half a million triangles of the model).
    const pickBlock = (ray) => {
        let best = null, bestT = Infinity;
        for (const it of items) {
            const y = pickY(it);
            if (Math.abs(ray.direction.y) < 1e-6) continue;
            const t = (y - ray.origin.y) / ray.direction.y;
            if (t <= 0 || t >= bestT) continue;
            const px = ray.origin.x + ray.direction.x * t, pz = ray.origin.z + ray.direction.z * t;
            const [x0, x1, z0, z1] = it.rect;
            if (px >= x0 && px <= x1 && pz >= z0 && pz <= z1) { best = it; bestT = t; }
        }
        // a lid or a silicon back over the dies hides them
        if (best && model && (showLid || showBacks) && lift < 0.5) return null;
        return best;
    };
    canvas.addEventListener('pointermove', (e) => {
        const r = canvas.getBoundingClientRect();
        const x = e.clientX - r.left, y = e.clientY - r.top;
        if (e.buttons !== 0) { setHover(null); nano?.hover(null); showTip(null); return; }
        ndc.set((x / r.width) * 2 - 1, -(y / r.height) * 2 + 1);
        raycaster.setFromCamera(ndc, camera);
        if (mode === 'package') setHover(pickBlock(raycaster.ray), x, y);
        else {
            const hit = raycaster.intersectObjects(nano.pickables, false)[0];
            const layer = hit ? nano.layerOf(hit.object) : null;
            nano.hover(layer);
            showTip(layer ? 'n' + layer.name : null, layer ? nano.tipFor(layer) : '', x, y);
        }
    });
    canvas.addEventListener('pointerleave', () => { setHover(null); nano?.hover(null); showTip(null); });

    // ---- Panel text ----
    const nBlocks = plan.blocks.length;
    const summarise = () => {
        $('summary').textContent =
            `A two-die SoC package to scale: CPU die ${dieArea.cpu.toFixed(0)} mm² + GPU die ${dieArea.gpu.toFixed(0)} mm², ` +
            `${nBlocks} function blocks coloured by function` + (model ? ', on the dies\u2019 own surfaces. ' : '. ') +
            'Drag to orbit, scroll to zoom, hover a block; click a row to pick out a function.';
    };
    summarise();
    if (nano) nano.fillPanel(document, $('nano-summary'), $('layers'), (layer) => nano.isolate(layer));

    const resize = () => {
        [w, h] = size();
        if (w === canvas.width && h === canvas.height) return;
        canvas.width = w;
        canvas.height = h;
        renderer.setSize(w, h, false);
        composer?.setSize(w, h);
        frame();
        poke();
    };
    new ResizeObserver(() => { resize(); frame(); poke(); }).observe(canvas);

    frame();
    setMode(params.get('mode') === 'nano' && nano ? 'nano' : 'package');

    const backend = renderer.backend === 'gl' ? 'WebGL2' : 'WebGPU';
    let statusBase = `${backend}${host.inWorker ? ' · worker' : ''} · boxes`;
    statusEl.textContent = statusBase;
    globalThis.__chipFloorplan = { marks, backend, blocks: nBlocks, get models() { return !!model; }, get scale() { return scale; }, get size() { return [w, h, canvas.clientWidth, canvas.clientHeight]; }, get acc() { return accPass?.samples; }, setFocus, setView, setMode, get model() { return model; }, nano };

    // The models, when they are in: they take the boxes' place. Parsing
    // waits for the first frames, so the boxes are up first.
    let modelState = 'loading';
    const useModels = async () => {
        const bytes = await modelBytes;
        if (!bytes || !bytes[0] || !bytes[1]) { modelState = 'none'; return; }
        statusEl.textContent = `${statusBase} · loading models…`;
        const dies = [plan.dies.cpu, plan.dies.gpu];
        const bounds = {
            x0: Math.min(...dies.map((d) => d.x[0])), x1: Math.max(...dies.map((d) => d.x[1])),
            z0: Math.min(...dies.map((d) => d.z[0])), z1: Math.max(...dies.map((d) => d.z[1])),
        };
        const m = await loadModels(pkg, bytes, bounds).catch((e) => { console.warn('models:', e); return null; });
        mark('models');
        if (!m) { modelState = 'none'; statusEl.textContent = statusBase; return; }
        setHover(null);
        model = m;
        model.onChange = () => poke();
        modelState = 'ready';
        boxPkg.visible = false;
        layersEl.style.display = '';
        ruler.position.y = 0.15;
        for (const l of pkgLabels.slice(0, 2)) { l.p.y = DIE_FACE + 0.12; l.lift = 0; }
        model.paint(tint, focus);
        summarise();
        statusBase = statusBase.replace(' · boxes', ' · models');
        statusEl.textContent = statusBase;
        shadowsDirty = true;
        poke();
    };

    // ---- Frame loop ----
    const p = new THREE.Vector3();
    let liftNow = 0;
    const lidNow = { v: 0 }, backsNow = { v: 0 };
    const pin = (labels, on) => {
        for (const l of labels) {
            let css = 'translate(-9999px, 0)';
            if (on) {
                p.copy(l.p);
                p.y += l.lift;
                p.project(camera);
                if (p.z < 1 && Math.abs(p.x) < 1.1 && Math.abs(p.y) < 1.1) {
                    const sx = Math.round((p.x + 1) / 2 * canvas.clientWidth), sy = Math.round((1 - p.y) / 2 * canvas.clientHeight);
                    css = l.side ? `translate(${sx + 8}px, ${sy}px) translate(0, -50%)` : `translate(${sx}px, ${sy - 6}px) translate(-50%, -100%)`;
                }
            }
            if (css !== l.last) { l.last = css; l.el.style.transform = css; }
        }
    };
    // Frames are drawn on demand: while something moves, then SETTLE more so
    // the temporal AA converges on a still view, then none until the next
    // change. ?ondemand=0 draws every frame.
    const onDemand = params.get('ondemand') !== '0';
    const lastView = new Float64Array(16).fill(NaN);
    let stillFrames = 0, lastDraw = 0, frameMs = 16, lastScaleChange = 0;
    let fpsCount = 0, fpsT0 = performance.now(), drawn = 0;
    // near/far around what the camera looks at
    const fitDepth = () => {
        const d = camera.position.distanceTo(controls.target);
        const near = Math.max(mode === 'nano' ? 0.05 : 0.005, d * 0.02);
        const far = d * 6 + (mode === 'nano' ? 400 : 160);
        if (Math.abs(near - camera.near) > camera.near * 0.05 || Math.abs(far - camera.far) > camera.far * 0.05) {
            camera.near = near;
            camera.far = far;
            camera.updateProjectionMatrix();
        }
    };
    const approach = (v, to, k) => (Math.abs(to - v) < 1e-4 ? to : v + (to - v) * k);
    renderer.setAnimationLoop(() => {
        const now = performance.now();
        let moving = false;
        if (glide) {
            const k = Math.min(1, (now - glide.t0) / 650);
            const e = smooth(smooth(k));
            const { from, to } = glide;
            const lerp = (a, b) => a + (b - a) * e;
            place(from.target.clone().lerp(to.target, e), lerp(from.r, to.r), lerp(from.phi, to.phi), lerp(from.theta, to.theta));
            if (k >= 1) glide = null;
            moving = true;
        }
        const liftWas = liftNow;
        liftNow = approach(liftNow, lift, 0.18);
        let casters = liftNow !== liftWas;
        if (mode === 'package') {
            if (model) {
                // shown parts ease in from above; lift raises them further
                const l0 = lidNow.v, b0 = backsNow.v;
                lidNow.v = approach(lidNow.v, showLid ? 1 : 0, 0.15);
                backsNow.v = approach(backsNow.v, showBacks ? 1 : 0, 0.15);
                casters ||= lidNow.v !== l0 || backsNow.v !== b0;
                if (casters || !model.placed) model.place(lidNow.v, backsNow.v, liftNow);
                // the far views draw the dies as a picture of them
                if (model.lod(camera.position)) { casters = true; }
            } else {
                boxItems.position.y = liftNow;
                for (const it of items) {
                    const want = focus < 0 || it.group === focus ? it.rest : DIM_H;
                    if (it.h === want) continue;
                    it.h = approach(it.h, want, 0.2);
                    it.mesh.scale.y = it.h;
                    it.mesh.position.y = DIE_TOP + it.h / 2;
                    casters = true;
                }
                for (const l of pkgLabels.slice(0, 2)) l.lift = liftNow;
            }
        } else if (casters) {
            nano.update(liftNow);
        }
        if (casters) { shadowsDirty = true; moving = true; }
        controls.update();
        camera.updateMatrixWorld();
        // did the view move (orbit, damping, zoom)?
        const m = camera.matrixWorld.elements;
        let viewMoved = false;
        for (let i = 0; i < 16; i++) if (m[i] !== lastView[i]) { viewMoved = true; lastView[i] = m[i]; }
        if (viewMoved || moving) { poke(); stillFrames = 0; } else if (stillFrames++ === 2) poke();
        // the picture of the dies is drawn once their models are on the GPU
        if (model?.wantsBake && drawn > 2) { model.bake(renderer); poke(); mark('baked'); }
        if (onDemand && wake <= 0) return;
        wake--;

        // Resolution: down while moving on a slow GPU, back up at rest.
        if (lastDraw) frameMs += (Math.min(100, now - lastDraw) - frameMs) * 0.1;
        lastDraw = now;
        if (stillFrames === 0 && frameMs > 26 && scale > 0.55 && now - lastScaleChange > 500) {
            scale = Math.max(0.55, scale * 0.85); lastScaleChange = now; resize();
        } else if (stillFrames > 3 && scale < 1) {
            scale = 1; lastScaleChange = now; resize();
        }
        fitDepth();
        if (staticShadows && shadowsDirty) { renderer.shadowMap.needsUpdate = true; shadowsDirty = false; }
        const r0 = performance.now();
        const scene = mode === 'package' ? pkg : nano.scene;
        if (composer && stillFrames > 2 && scale === 1) {
            // at rest: one more sample into the mean, until there are enough
            accPass.scene = scene;
            accPass.camera = camera;
            if (accDirty) { accPass.reset(); accDirty = false; }
            composer.render();
            if ((accPass.samples ?? ACC_SAMPLES) < ACC_SAMPLES) wake = Math.max(wake, 1);
        } else {
            renderer.render(scene, camera);
        }
        drawn++;
        const took = performance.now() - r0;
        if (drawn <= 3) mark(`frame ${drawn} (${Math.round(took)} ms)`);
        else if (took > 50) mark(`slow frame ${Math.round(took)} ms (${mode}${model ? ' ' + model.lodLevel : ''})`);
        if (drawn === 2 && modelState === 'loading') { modelState = 'parsing'; useModels(); }
        pin(pkgLabels, labelsOn && mode === 'package');
        pin(nanoLabels, labelsOn && mode === 'nano');
        if (stats) {
            fpsCount++;
            if (now - fpsT0 > 500) {
                const fps = fpsCount * 1000 / (now - fpsT0);
                const info = renderer.info.render;
                statusEl.textContent = `${statusBase} · ${fps.toFixed(0)} fps · ${(w * h / 1e6).toFixed(1)} MP` +
                    (info.gpuMs ? ` · gpu ${info.gpuMs.toFixed(1)} ms` : '') + (info.shadowGpuMs ? ` (+${info.shadowGpuMs.toFixed(1)} shadows)` : '') +
                    (model ? ` · ${model.lodLevel}` : '');
                fpsT0 = now; fpsCount = 0;
            }
        }
    });
    // anything the pointer does may change the picture (hover, drag)
    for (const t of ['pointermove', 'pointerdown', 'pointerup', 'wheel']) canvas.addEventListener(t, () => poke());
}

// ---- Models ----

// The package and the two dies' surfaces, in the floorplan's frame. Returns
// what the page moves and paints, or null when the files are not there.
async function loadModels(scene, [pkgBytes, dieBytes], bounds) {
    const loader = new THREE.GLTFLoader();
    const pkgGltf = await loader.parseAsync(pkgBytes, '');
    const dieGltf = await loader.parseAsync(dieBytes, '');
    mark('models parsed');
    const lid = [], backs = [], die = [];
    const nameOf = (o) => (o.material?.name ?? '').replace(/^mst\./, '');
    // the node a mesh came from: its own name, or its parent's for a primitive
    const nodeOf = (o) => (o.name && !/^mesh_|_\d+$/.test(o.name) ? o.name : o.parent?.name) ?? '';
    // Layers the model draws flush with one another (the DRAM markings on
    // their moulding, the pads on the substrate, the interposer's underfill
    // level with the die faces) are moved a few micrometres apart, so the
    // depth test can tell them apart from any distance.
    const nudge = { laser_mark: 0.003, gold: 0.002, ic_epoxy: -0.004 };
    pkgGltf.scene.traverse((o) => {
        if (!o.isMesh) return;
        o.castShadow = o.receiveShadow = true;
        if (nudge[nameOf(o)]) o.position.y += nudge[nameOf(o)];
        const node = nodeOf(o);
        const onLid = node === 'lid' || o.parent?.name === 'lid';
        // the maker's marks printed on the lid are left off
        if (onLid && nameOf(o) === 'black_anodised') { o.visible = false; return; }
        if (onLid) lid.push(o);
        else if (nameOf(o) === 'silicon_back') backs.push(o);
    });
    // The die surfaces: two materials take the function colours. Their
    // vertex colours say which block kind each vertex is part of.
    const tintMats = new Map();
    dieGltf.scene.traverse((o) => {
        if (!o.isMesh) return;
        o.castShadow = o.receiveShadow = true;
        const m = nameOf(o);
        if (m !== 'die_block' && m !== 'die_array') return;
        const col = o.geometry.getAttribute('color');
        if (!col || !col.array) return;
        const n = col.count, src = col.array, stride = col.itemSize;
        const scale = src instanceof Uint8Array ? 1 / 255 : src instanceof Uint16Array ? 1 / 65535 : 1;
        const kinds = new Uint8Array(n);
        for (let i = 0; i < n; i++) kinds[i] = Math.min(DIE_KINDS.length - 1, Math.round(src[i * stride] * scale * 31));
        const rgb = new Float32Array(n * 3);
        o.geometry.setAttribute('color', new THREE.BufferAttribute(rgb, 3));
        if (!tintMats.has(m)) {
            tintMats.set(m, new THREE.MeshStandardMaterial({
                color: 0xffffff, vertexColors: true,
                metalness: m === 'die_array' ? 0.55 : 0.35, roughness: m === 'die_array' ? 0.3 : 0.4,
            }));
        }
        die.push({ mesh: o, own: o.material, tinted: tintMats.get(m), kinds, rgb, attr: o.geometry.getAttribute('color') });
    });
    mark('die kinds');
    scene.add(pkgGltf.scene, dieGltf.scene);
    for (const o of [...lid, ...backs]) o.userData.y0 = o.position.y;

    // Linear colours of each kind by group, a block's array (cache, register
    // files) a little darker than its logic.
    const lin = GROUPS.map(([, , c]) => new THREE.Color(c));
    const kindGroup = DIE_KINDS.map((k) => (k === 'ground' ? -1 : groupOf(k)));
    const paint = (tint, focus) => {
        for (const d of die) {
            d.mesh.material = tint ? d.tinted : d.own;
            if (!tint) continue;
            const arrayShade = d.tinted === tintMats.get('die_array') ? 0.62 : 1;
            const table = kindGroup.map((g) => {
                if (g < 0) return [0.02, 0.022, 0.03];
                if (focus >= 0 && g !== focus) return [0.03, 0.033, 0.042];
                const c = lin[g];
                return [c.r * arrayShade, c.g * arrayShade, c.b * arrayShade];
            });
            const { kinds, rgb } = d;
            for (let i = 0; i < kinds.length; i++) {
                const c = table[kinds[i]];
                rgb[i * 3] = c[0]; rgb[i * 3 + 1] = c[1]; rgb[i * 3 + 2] = c[2];
            }
            d.attr.needsUpdate = true;
        }
    };
    // lid and backs: v 0..1 how far shown (they drop in from above), lift
    // raises the shown ones apart
    const place = (lidV, backsV, lift) => {
        const up = (v, extra) => (1 - smooth(clamp01(v))) * 25 + extra;
        for (const o of lid) { o.visible = lidV > 0.01; o.position.y = o.userData.y0 + up(lidV, lift * 4); }
        for (const o of backs) { o.visible = backsV > 0.01; o.position.y = o.userData.y0 + up(backsV, lift * 2); }
    };
    let placedAt = null;
    const placeOnce = (lidV, backsV, lift) => {
        const key = `${lidV} ${backsV} ${lift}`;
        if (key === placedAt) return;
        placedAt = key;
        place(lidV, backsV, lift);
    };
    placeOnce(0, 0, 0);
    mark('models placed');

    // Level of detail: from afar the dies are a picture of them, taken from
    // straight above (one quad, in place of 1.8 million triangles); close up,
    // the models. Taken again when their colours change.
    const { x0, x1, z0, z1 } = bounds;
    const cx = (x0 + x1) / 2, cz = (z0 + z1) / 2, wMm = x1 - x0, dMm = z1 - z0;
    // 6 µm a texel: finer than a pixel until the dies fill the screen several times over
    const tex = Math.min(4096, Math.round(wMm * 166));
    // 8-bit sRGB, so the dark die colours don't band
    const target = new THREE.WebGLRenderTarget(tex, Math.round(tex * dMm / wMm), { colorSpace: THREE.SRGBColorSpace });
    const shotCam = new THREE.OrthographicCamera(-wMm / 2, wMm / 2, dMm / 2, -dMm / 2, 0.1, 20);
    shotCam.position.set(cx, 6, cz);
    shotCam.up.set(0, 0, -1);
    shotCam.lookAt(cx, 0, cz);
    shotCam.updateMatrixWorld();
    // The shot holds the surfaces' colours, unlit; the quad is lit as the
    // models are, so it matches them from any side (less their relief, which
    // is under a pixel from where it is shown).
    const pictureLit = { tinted: [0.4, 0.38], own: [0.9, 0.28] };
    const picture = new THREE.Mesh(new THREE.PlaneGeometry(wMm, dMm), new THREE.MeshStandardMaterial({ map: target.texture, metalness: 0.4, roughness: 0.38 }));
    // the models' gaps shade one another; a flat quad has none of that:
    // darkened to the models' mean, measured from the same view
    picture.material.color.setRGB(0.78, 0.78, 0.78);
    picture.rotation.x = -Math.PI / 2;
    picture.position.set(cx, 0.24, cz);
    picture.visible = false;
    picture.receiveShadow = false;
    picture.castShadow = false;
    scene.add(picture);
    const city = die.map((d) => d.mesh);
    dieGltf.scene.traverse((o) => { if (o.isMesh && !city.includes(o)) city.push(o); });
    const forceLod = new URL(location.href).searchParams.get('lod'); // 'near', 'far', or auto
    let far = false, baked = false, bakes = 0;
    const unlitCache = new Map();
    const unlit = (m) => {
        if (!unlitCache.has(m)) {
            unlitCache.set(m, new THREE.MeshBasicMaterial({ color: m.color.getHex(), vertexColors: !!m.vertexColors, toneMapped: false }));
        }
        return unlitCache.get(m);
    };
    const state = {
        lid, backs, die, place: placeOnce, tintable: die.length > 0,
        get placed() { return placedAt !== null; },
        get wantsBake() { return !baked && forceLod !== 'near'; },
        get lodLevel() { return far ? 'far' : 'near'; },
        paint(tint, focus) {
            paint(tint, focus);
            const [metalness, roughness] = tint ? pictureLit.tinted : pictureLit.own;
            Object.assign(picture.material, { metalness, roughness });
            baked = false;
        },
        bake(renderer) {
            // only the dies, each surface in its own colour, unlit
            const hidden = scene.children.filter((o) => o !== dieGltf.scene && o.visible);
            for (const o of hidden) o.visible = false;
            for (const o of city) { o.visible = true; o.userData.lit = o.material; o.material = unlit(o.material); }
            const bg = scene.background;
            scene.background = new THREE.Color(0x05060a);
            renderer.setRenderTarget(target);
            renderer.render(scene, shotCam);
            renderer.setRenderTarget(null);
            scene.background = bg;
            for (const o of city) o.material = o.userData.lit;
            for (const o of hidden) o.visible = true;
            for (const o of city) o.visible = !far;
            picture.visible = far;
            baked = true;
            // A render target has one mip level, so a far view minifies it
            // with nothing to average and it crawls: read it back once and
            // show it as a texture with its whole mip chain.
            const shot = ++bakes;
            renderer.readRenderTargetPixels(target, 0, 0, target.width, target.height).then((px) => {
                if (!px || shot !== bakes) return;
                const t = new THREE.DataTexture(new Uint8Array(px.buffer, px.byteOffset, px.byteLength), target.width, target.height, 'srgb');
                t.anisotropy = 8;
                t.needsUpdate = true;
                picture.material.map?.isDataTexture && picture.material.map.dispose?.();
                picture.material.map = t;
                picture.material.needsUpdate = true;
                state.onChange?.();
            });
        },
        // the level for a camera there; true when it changed
        lod(eye) {
            const dx = Math.max(x0 - eye.x, 0, eye.x - x1), dz = Math.max(z0 - eye.z, 0, eye.z - z1);
            const dist = Math.hypot(dx, eye.y - 0.2, dz);
            // switch past ~30 mm, with some slack so it doesn't flicker at the edge
            const want = forceLod === 'far' ? true : forceLod === 'near' ? false : !baked ? false : far ? dist > 26 : dist > 32;
            if (want === far) return false;
            far = want;
            for (const o of city) o.visible = !far;
            picture.visible = far;
            return true;
        },
    };
    return state;
}

// ---- Transistors ----

// A patch of standard cells in section, from the wiring table (nanometres;
// its X along the fins, Y along the gates, Z up). Drawn with X→x, Y→z,
// Z→y, at 1 unit = 10 nm.
function buildNano(wiring, environment, mat) {
    const S = 0.1;
    const scene = new THREE.Scene();
    scene.background = new THREE.Color(0x06070a);
    scene.environment = environment;
    scene.environmentIntensity = 0.55;
    scene.add(new THREE.AmbientLight(0xffffff, 0.1));
    const key = new THREE.DirectionalLight(0xfff4e8, 2.0);
    key.position.set(60, 120, 80);
    key.castShadow = true;
    Object.assign(key.shadow.camera, { left: -80, right: 80, top: 80, bottom: -80, near: 1, far: 400 });
    key.shadow.mapSize.set(2048, 2048);
    key.shadow.bias = -0.0005;
    key.shadow.normalBias = 0.05;
    scene.add(key);
    const rim = new THREE.DirectionalLight(0x9cc8ff, 0.7);
    rim.position.set(-80, 40, -60);
    scene.add(rim);

    const fin = wiring.fin, gate = wiring.gate, cell = wiring.standard_cell;
    const gatePitch = gate.pitch_X, cellH = cell.height_Y.use, finPitch = fin.pitch_Y.use;
    const NG = 16, NC = 4;
    const W = NG * gatePitch, D = NC * cellH; // nm
    const x0 = -W / 2, y0 = -D / 2;
    const base = -(wiring.substrate.artist_block_depth_below_z0 ?? 200);
    const trench = wiring.substrate.trench_depth_between_paired_fins ?? 50;
    const rand = rng(20251226);

    // Colours are artistic (the table says so: nothing here is big enough
    // to have a colour you could see).
    const M = {
        silicon: mat(0x9fb0c8, 0.35, 0.35),
        oxide: mat(0x5d7086, 0.0, 0.25, { transparent: true, opacity: 0.45, depthWrite: false }),
        gate: mat(0xc4a670, 0.9, 0.3),
        spacer: mat(0xdfe4ec, 0.0, 0.55),
        epi: mat(0x8fa8c8, 0.3, 0.4),
        contact: mat(0xa0a6b0, 1.0, 0.3),
        copper: mat(0xc86f3c, 1.0, 0.28),
        via: mat(0xe79a78, 1.0, 0.3),
        rail: mat(0xd88a55, 1.0, 0.26),
    };
    const hotMat = mat(0xffffff, 0.2, 0.35, { emissive: 0x9cc8ff, emissiveIntensity: 0.35 });

    const layers = []; // { name, info, mesh, mat, z0, z1, labelY }
    const add = (name, info, boxes, m, z0, z1) => {
        // nm boxes [x0, x1, y0, y1 (along gates), z0, z1] to scene units
        const g = mergedBoxes(boxes.map(([a, b, c, d, e, f]) => [a * S, b * S, e * S, f * S, c * S, d * S]));
        const mesh = new THREE.Mesh(g, m);
        mesh.castShadow = mesh.receiveShadow = m !== M.oxide;
        scene.add(mesh);
        const layer = { name, info, mesh, mat: m, z0, z1, count: boxes.length };
        mesh.userData.layer = layers.length;
        layers.push(layer);
        return layer;
    };

    // Silicon below, the trench oxide to the base of the exposed fins.
    add('Silicon substrate', { what: wiring.substrate.material, tag: wiring.substrate.tag }, [[x0, x0 + W, y0, y0 + D, base, -trench]], M.silicon, base, -trench);
    // Fins: two per device, a P pair and an N pair in each cell.
    const finBoxes = [];
    for (let c = 0; c < NC; c++) {
        for (const frac of [0.3, 0.7]) {
            const yc = y0 + c * cellH + frac * cellH;
            for (const s of [-0.5, 0.5]) {
                const fy = yc + s * finPitch;
                finBoxes.push([x0, x0 + W, fy - fin.width / 2, fy + fin.width / 2, -trench, fin.height_above_oxide]);
            }
        }
    }
    add('Fins', { what: `${fin.material}; ${fin.width} nm wide, ${fin.height_above_oxide} nm above the oxide, ${finPitch} nm apart (${fin.pitch_Y.published} published)`, tag: fin.tag, note: fin.profile }, finBoxes, M.silicon, -trench, fin.height_above_oxide);
    add('Trench oxide', { what: wiring.substrate.trench_insulator, tag: wiring.substrate.tag }, [[x0, x0 + W, y0, y0 + D, -trench, 0]], M.oxide, -trench, 0);
    // Gates across the fins, a spacer each side; a gate cut at each cell
    // boundary is left out.
    const gateBoxes = [], spacerBoxes = [], epiBoxes = [], contactBoxes = [], cvBoxes = [];
    const sp = gate.side_spacer_each_side;
    for (let i = 0; i < NG; i++) {
        const gx = x0 + gatePitch / 2 + i * gatePitch;
        gateBoxes.push([gx - gate.length_X / 2, gx + gate.length_X / 2, y0, y0 + D, 0, gate.top_Z]);
        spacerBoxes.push([gx - gate.length_X / 2 - sp, gx - gate.length_X / 2, y0, y0 + D, 0, gate.top_Z]);
        spacerBoxes.push([gx + gate.length_X / 2, gx + gate.length_X / 2 + sp, y0, y0 + D, 0, gate.top_Z]);
    }
    add('Gates', { what: `wrap ${gate.wraps}; ${gate.length_X} nm long at a ${gatePitch} nm pitch; from the fin out: ${gate.layers_from_fin_outward.join(', ')}`, tag: gate.tag }, gateBoxes, M.gate, 0, gate.top_Z);
    add('Gate spacers', { what: `${sp} nm each side`, tag: 'E' }, spacerBoxes, M.spacer, 0, gate.top_Z);
    // Source and drain between the gates: raised silicon over each fin pair,
    // a metal contact on top, and on some a via up to M0.
    const sd = wiring.source_drain, cv = wiring.contact_vias_to_M0;
    const gap = gatePitch - gate.length_X - 2 * sp;
    for (let i = 0; i < NG - 1; i++) {
        const sx = x0 + (i + 1) * gatePitch;
        for (let c = 0; c < NC; c++) {
            for (const frac of [0.3, 0.7]) {
                const yc = y0 + c * cellH + frac * cellH;
                epiBoxes.push([sx - gap / 2, sx + gap / 2, yc - finPitch, yc + finPitch, 0, 62]);
                if (rand() < 0.8) {
                    contactBoxes.push([sx - sd.contact_width_X / 2, sx + sd.contact_width_X / 2, yc - finPitch * 0.8, yc + finPitch * 0.8, 62, sd.contact_top_Z]);
                    if (rand() < 0.55) cvBoxes.push([sx - 8, sx + 8, yc - 8, yc + 8, cv.Z[0], cv.Z[1]]);
                }
            }
        }
    }
    add('Source / drain', { what: sd.material, tag: sd.tag }, epiBoxes, M.epi, 0, 62);
    add('Contacts', { what: `${sd.contact_width_X} nm wide, to ${sd.contact_top_Z} nm`, tag: sd.tag }, contactBoxes, M.contact, 62, sd.contact_top_Z);
    add('Contact vias', { what: `${cv.width} nm wide, to M0`, tag: cv.tag }, cvBoxes, M.via, cv.Z[0], cv.Z[1]);

    // Wiring: even layers along X (with the fins), odd along Y (with the
    // gates); vias where two cross. Lines end and restart (cuts), as signal
    // wiring does. Above M9 the table is illustrative: left out.
    const metals = wiring.layers.filter((l) => /^M\d+$/.test(l.n) && l.z0 + l.t <= (wiring.totals?.fin_base_to_M9_top ?? 1015) + 1);
    const wires = new Map(); // name -> list of [pos across, start, end] for via placement
    for (const l of metals) {
        const along = l.dir;
        const width = l.w ?? ((l.w_top ?? 0) + (l.w_bot ?? 0)) / 2;
        const across = along === 'X' ? D : W, len = along === 'X' ? W : D;
        const a0 = along === 'X' ? y0 : x0, l0 = along === 'X' ? x0 : y0;
        const list = [], boxes = [], rails = [];
        const n = Math.floor(across / l.pitch);
        const off = (across - (n - 1) * l.pitch) / 2;
        for (let k = 0; k < n; k++) {
            const c = a0 + off + k * l.pitch;
            // M0: power rails on the cell edges, tracks between
            if (l.n === 'M0') continue;
            // cut each line into a few runs
            let s = l0;
            while (s < l0 + len - 1) {
                const run = l.pitch * (2 + rand() * 10);
                const e = Math.min(l0 + len, s + run);
                if (e - s > l.pitch && rand() < 0.88) {
                    list.push([c, s, e]);
                    boxes.push(along === 'X' ? [s, e, c - width / 2, c + width / 2, l.z0, l.z0 + l.t] : [c - width / 2, c + width / 2, s, e, l.z0, l.z0 + l.t]);
                }
                s = e + l.pitch * (0.6 + rand() * 0.8);
            }
        }
        if (l.n === 'M0') {
            // seven tracks a cell: a power rail on each edge (shared), six signals between
            for (let c = 0; c <= NC; c++) {
                const yc = y0 + c * cellH;
                rails.push([x0, x0 + W, Math.max(y0, yc - l.power_rail_w / 2), Math.min(y0 + D, yc + l.power_rail_w / 2), l.z0, l.z0 + l.t]);
                if (c === NC) break;
                for (let k = 1; k <= 6; k++) {
                    const ty = yc + k * cellH / 7;
                    let s = x0;
                    while (s < x0 + W - 1) {
                        const e = Math.min(x0 + W, s + gatePitch * (1 + Math.floor(rand() * 5)));
                        if (rand() < 0.8) { list.push([ty, s, e]); boxes.push([s, e - 10, ty - width / 2, ty + width / 2, l.z0, l.z0 + l.t]); }
                        s = e;
                    }
                }
            }
        }
        wires.set(l.n, { list, along });
        add(l.n, { what: `${l.mat}; runs along the ${along === 'X' ? 'fins' : 'gates'}; ${width} nm wide, ${l.t} nm thick, ${l.pitch} nm pitch`, tag: l.tag }, boxes, M.copper, l.z0, l.z0 + l.t).wire = true;
        if (rails.length) add('M0 power rails', { what: `${l.power_rail_w} nm wide, on every cell edge`, tag: l.tag }, rails, M.rail, l.z0, l.z0 + l.t).wire = true;
    }
    // Vias: between consecutive metals, at some crossings of their wires.
    const vias = wiring.layers.filter((l) => /^V\d+$/.test(l.n));
    for (const v of vias) {
        const i = +v.n.slice(1);
        const lo = wires.get(`M${i}`), hi = wires.get(`M${i + 1}`);
        if (!lo || !hi) continue;
        const boxes = [];
        const half = v.w_bot / 2;
        const xs = lo.along === 'X' ? hi.list : lo.list; // lines along Y give x
        const ys = lo.along === 'X' ? lo.list : hi.list; // lines along X give y
        const chance = Math.min(0.35, 18 / Math.max(1, xs.length * ys.length / 4));
        for (const [x, ya, yb] of xs) {
            for (const [y, xa, xb] of ys) {
                if (x < xa + half || x > xb - half || y < ya + half || y > yb - half) continue;
                if (rand() < chance) boxes.push([x - half, x + half, y - half, y + half, v.z0, v.z0 + v.t]);
            }
        }
        if (boxes.length) add(v.n, { what: `${v.mat ?? 'metal via'}; ${v.w_bot} nm across, ${v.t} nm tall`, tag: v.tag }, boxes, M.via, v.z0, v.z0 + v.t);
    }

    const top = Math.max(...layers.map((l) => l.z1));
    // Labels: each wiring layer's name at the patch's far corner.
    const labels = layers.filter((l) => l.wire && l.name !== 'M0 power rails').map((l) =>
        [l.name, new THREE.Vector3((x0 + W) * S, ((l.z0 + l.z1) / 2) * S, y0 * S), 'small side']);
    labels.push(['fins + gates', new THREE.Vector3((x0 + W) * S, 40 * S, y0 * S), 'small side']);
    labels.push([`${W} nm`, new THREE.Vector3(0, base * S, (y0 + D) * S), 'small']);

    const tags = Object.fromEntries((wiring.honesty?.tags ?? '').split(';').map((s) => s.trim().split('=')).filter((p) => p.length === 2));
    // the grades a tag names (it may say which number each covers)
    const letters = (t) => [...new Set(String(t ?? '').match(/\b[PIAE]\b/g) ?? [])];
    const tagText = (t) => letters(t).map((c) => `${c} = ${esc(tags[c] ?? '?')}`).join('<br>');

    let hovered = null, isolated = null;
    const matFor = (l) => (l === hovered ? hotMat : l.mat);
    const hover = (l) => {
        if (l === hovered) return;
        const was = hovered;
        hovered = l;
        if (was) was.mesh.material = matFor(was);
        if (l) l.mesh.material = matFor(l);
    };
    const rows = [];
    const isolate = (l) => {
        isolated = isolated === l ? null : l;
        for (const x of layers) x.mesh.visible = !isolated || x === isolated || x.z1 <= 0;
        rows.forEach(([r, x]) => { r.classList.toggle('on', x === isolated); r.classList.toggle('off', !!isolated && x !== isolated); });
    };
    return {
        scene, width: W * S, height: (top - base) * S, labels,
        pickables: layers.filter((l) => l.mat !== M.oxide).map((l) => l.mesh),
        layerOf: (mesh) => layers[mesh.userData.layer],
        hover,
        isolate,
        tipFor: (l) => {
            const t = tagText(l.info.tag);
            return `<b>${esc(l.name)}</b><span>${esc(l.info.what)}</span>` +
                `<span>${l.z0} – ${l.z1} nm above the fin base</span>` +
                (t ? `<span class="tag">${esc(String(l.info.tag))}<br>${t}</span>` : '');
        },
        // lift spreads the layers apart, more for higher ones
        update(lift) {
            for (const l of layers) l.mesh.position.y = lift * 6 * Math.max(0, l.z0) / 1000;
        },
        fillPanel(document, summaryEl, listEl, onPick) {
            summaryEl.textContent =
                `One patch of the logic, ${NG} gates by ${NC} cells (${W} × ${D} nm), in section with the insulation between the wires removed. ` +
                `${wiring.honesty?.node ?? ''} ${wiring.display_colour ?? ''}`.trim();
            for (const l of layers) {
                if (!l.wire && !/Gates|Fins|Contacts/.test(l.name)) continue;
                const row = document.createElement('button');
                row.className = 'row';
                const shown = l.wire ? `${l.z1 - l.z0} nm` : '';
                row.innerHTML = `<span class="sw" style="background:${hex(l.mat.color.getHex())}"></span><span class="lbl">${esc(l.name)}</span>` +
                    `<span class="num">${shown}<small>${letters(l.info.tag).join('·')}</small></span>`;
                row.addEventListener('click', () => onPick(l));
                listEl.appendChild(row);
                rows.push([row, l]);
            }
        },
    };
}

main().catch((e) => fail(e && e.stack ? e.stack : String(e)));
