// Workstation teardown: a compact desktop computer, every part a glTF model
// in one millimetre frame, pulled apart along an exploded-view table. The
// same models and table as `cargo run --example workstation_teardown`.
//
// Seven models (about 4.5 million triangles): the aluminium shell and base,
// the cooling stack, power, the I/O boards, the logic board, the SSD and the
// chip package. `data/explode.json` gives each moving part an offset and a
// window on the explode fraction: the shell leaves first, the heatsink and
// blowers rise, the power stage drops, the I/O boards slide out and the SSD
// slides sideways last. The logic board's soldermask is painted from two
// mask images (copper, silkscreen, gold pads) projected from above.
//
// Hover a part for its name and size; click it to fly to it, and whatever
// is in the way steps aside; the list toggles parts. Flying to the CPU or GPU
// die loads the dies' circuits (the chip floorplan page's model): the lid and
// silicon back step aside, every function block shows in its function's
// colour, and hovering names the block from the floorplan table.
// Callouts name the main assemblies in the overview; the metals, plastics
// and epoxies carry generated micro-surfaces (blasted, brushed, moulded).
// The models and images are not in the repository: they ship in the
// `site-media` release (`bash web/scripts/site-media.sh fetch`).
//
// Run by ../demo-host.js in a worker where the browser can draw in one;
// `?gl=1` draws with WebGL2, `?t=0.5` starts half exploded, `?surfaces=0`
// and `?callouts=0` leave those out.

import THREE, { initThreers } from '../threejs-shim.js';
import { host } from '../demo-host.js';

const { document } = host;
const $ = (id) => document.getElementById(id);
const statusEl = $('status');
const errEl = $('err');
const params = new URL(location.href).searchParams;

const T0 = performance.now();
const marks = [];
const mark = (name) => marks.push([name, Math.round(performance.now() - T0)]);

// The model files, smallest first after the shell, so the machine closes
// early and fills in.
const MODELS = ['chassis', 'ssd', 'io', 'package', 'thermal', 'power', 'board'];
const GROUP_LABEL = {
    chassis: 'Enclosure', thermal: 'Cooling', power: 'Power', io: 'I/O boards',
    board: 'Logic board', ssd: 'Storage', package: 'Chip package',
};
const GROUP_ORDER = ['chassis', 'thermal', 'power', 'io', 'board', 'ssd', 'package'];
// Centre of the substrate top, where the package model has its origin, in mm.
const SOC_ORIGIN = [0, 38.65, 0.4];
// The names the models give their parts, for people.
const NAMES = {
    housing: 'Aluminium shell', base: 'Base', foot_ring: 'Foot ring', labels_rear: 'Rear markings',
    power_button: 'Power button', status_led: 'Status light',
    heatsink: 'Heatsink', fins: 'Cooling fins', fin_cap: 'Fin cap', fan_housing: 'Blower housing',
    impeller_l: 'Left blower impeller', impeller_r: 'Right blower impeller',
    psu: 'Power supply', busbar: 'Busbar', ac_filter: 'Mains filter', psu_insulator: 'Supply insulator',
    frame: 'Inner frame', frame_plate: 'Frame plate', speaker: 'Speaker', antennas: 'Antennas',
    io_thunderbolt: 'Rear USB-C ports', io_ethernet: 'Ethernet port', io_combo: 'Rear port board',
    io_power_inlet: 'Power inlet', io_sd: 'SD card slot', io_front_usb: 'Front USB-C ports',
    battery: 'Clock battery', can_frames: 'Shield frames', can_lids: 'Shield lids', can_lids_bottom: 'Shield lids, underside',
    parts_top: 'Components, top side', parts_bottom: 'Components, underside', pcb: 'Logic board',
    soc_clamp: 'Chip clamp', ssd_connectors: 'SSD sockets', ssd_module: 'SSD module',
    dram_1: 'Memory stack 1', dram_2: 'Memory stack 2', dram_3: 'Memory stack 3', dram_4: 'Memory stack 4',
    filler: 'Spacer silicon', interposer: 'Interposer', lid: 'Package lid', package_caps: 'Package capacitors',
    silicon_cpu: 'CPU die', silicon_gpu: 'GPU die', substrate: 'Package substrate',
    city_cpu: 'CPU die circuits', city_gpu: 'GPU die circuits',
};
// Callouts in the overview: an assembly, the part its leader points at.
const CALLOUTS = [
    ['housing', 'Aluminium shell'], ['fins', 'Heatsink'], ['fan_housing', 'Twin blowers'],
    ['frame_plate', 'Frame plate'], ['pcb', 'Logic board'], ['ssd_module', 'SSD module'],
    ['io_thunderbolt', 'Rear I/O'], ['psu', 'Power supply'], ['base', 'Base'],
];
// The dies' circuits (die.glb, the chip floorplan page's model) come in when
// a die is flown to: the silicon back and the lid step aside and every
// function block shows, coloured by what it does. The model tags each vertex
// with its block kind, an index into DIE_KINDS.
const DIE_KINDS = 'ground cpuSuper cpuPerf l2 l2ctl sme ane aneMem aneFront isp display phy io ssd tb sep dsp unknown gpu gpuL2 hub slc ddr media d2d d2dUltra fabric'.split(' ');
const FUNCTIONS = [
    ['cpu', 'CPU', 0x6df2b4], ['gpu', 'GPU', 0x8f7bff], ['ane', 'Neural Engine', 0xff63b8],
    ['memory', 'Cache + memory interfaces', 0x4fd4ff], ['media', 'Media engines', 0xff6a5b],
    ['display', 'Display', 0xe8f0ff], ['tb', 'Thunderbolt 5', 0x4b86ff], ['ssd', 'SSD controller', 0xff9f3d],
    ['fabric', 'Fabric, die-to-die', 0xb9c8e6], ['misc', 'PCIe, Secure Enclave, DSP, other', 0x8a8f9c],
];
const KIND_FUNCTION = {
    cpuSuper: 'cpu', cpuPerf: 'cpu', l2: 'cpu', l2ctl: 'cpu', sme: 'cpu',
    gpu: 'gpu', gpuL2: 'gpu', hub: 'gpu', ane: 'ane', aneMem: 'ane', aneFront: 'ane',
    slc: 'memory', ddr: 'memory', media: 'media', isp: 'media', display: 'display', phy: 'display',
    tb: 'tb', ssd: 'ssd', d2d: 'fabric', d2dUltra: 'fabric', fabric: 'fabric',
};
const functionOf = (kind) => FUNCTIONS.findIndex(([k]) => k === (KIND_FUNCTION[kind] ?? 'misc'));
const DIE_OF = { silicon_cpu: 'city_cpu', silicon_gpu: 'city_gpu' };
// The circuits are drawn only this close (mm): under the silicon backs they
// are out of sight, and they are 2.4 million triangles.
const DIE_NEAR = 110, DIE_FAR = 130;
// Layers the package model draws flush with one another, moved micrometres
// apart so the depth test can tell them apart close up (as the chip page).
// Parts scattered over the whole board: their box covers everything near
// it, but they hide little, so flying to something never sets them aside.
const SPREAD = new Set(['parts_top', 'parts_bottom', 'can_frames']);
const NUDGE = { laser_mark: 0.003, gold: 0.002, ic_epoxy: -0.004 };
// The maker's marks: the logo inlay on the shell is kept (without it the
// shell has a hole in that shape) but drawn in the shell's own aluminium, and
// left out of the part list.
const HIDDEN = new Set(['logo_top']);
// Materials of sub-millimetre detail (solder, chip capacitors and
// resistors, markings): drawn only within LOD_NEAR of the camera.
const FINE = new Set(['tin', 'mlcc', 'resistor', 'laser_mark', 'label_ink', 'copper_wire']);
const LOD_NEAR = 240, LOD_FAR = 280;

const esc = (s) => String(s).replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c]);
const smooth = (t) => t * t * (3 - 2 * t);
const smoother = (x) => x * x * x * (x * (x * 6 - 15) + 10);
const clamp01 = (t) => Math.min(1, Math.max(0, t));

// ---- Micro-surfaces ----
// The models' materials name a finish (data/materials.json `surface`):
// bead-blasted and anodised aluminium, brushed steel and nickel, moulded
// plastic, epoxy packages. Each gets a tiling normal map, made here, on UVs
// projected from the mesh's own millimetres, so a close look shows grain,
// brushing and stipple; from afar the mipmaps average it flat.
const SURFACE_OF = {
    alu_blasted: 'blasted', alu_silver: 'blasted', black_anodised: 'blasted', lid: 'blasted', alu_hole: 'blasted',
    alu_machined: 'brushed', nickel: 'brushed', steel: 'brushed', copper: 'brushed',
    black_plastic: 'moulded', foam: 'moulded', rubber: 'moulded',
    ic_epoxy: 'epoxy', inductor_grey: 'epoxy', ferrite: 'epoxy', dram_epoxy: 'epoxy',
};
// mm a texture covers, and how strongly it bends the normal
const SURFACES = {
    blasted: { tile: 1.6, scale: 0.16 },
    brushed: { tile: 10, scale: 0.22 },
    moulded: { tile: 5, scale: 0.45 },
    epoxy: { tile: 2.5, scale: 0.28 },
};
function surfaceHeights(kind, N) {
    let seed = { blasted: 11, brushed: 23, moulded: 37, epoxy: 51 }[kind];
    const rnd = () => { seed = (seed * 1664525 + 1013904223) >>> 0; return seed / 4294967296; };
    const w = (i) => (i + N) % N;
    const blur = (h, r, ax = true, ay = true) => {
        const o = new Float32Array(N * N);
        for (let y = 0; y < N; y++) for (let x = 0; x < N; x++) {
            let sum = 0, n = 0;
            for (let d = -r; d <= r; d++) {
                if (ax) { sum += h[y * N + w(x + d)]; n++; }
                if (ay) { sum += h[w(y + d) * N + x]; n++; }
            }
            o[y * N + x] = sum / n;
        }
        return o;
    };
    let h = new Float32Array(N * N);
    if (kind === 'brushed') {
        // streaks along u: a value per row, wandering slowly along the row
        const row = Array.from({ length: N }, () => rnd());
        const wander = Array.from({ length: N }, () => rnd());
        for (let y = 0; y < N; y++) for (let x = 0; x < N; x++) {
            const k = (x / N) * 8, i = Math.floor(k), f = k - i;
            const a = wander[(y * 7 + i) % N], b = wander[(y * 7 + i + 1) % N];
            h[y * N + x] = row[y] + 0.25 * (a + (b - a) * f * f * (3 - 2 * f));
        }
        h = blur(h, 1, false, true);
    } else {
        for (let i = 0; i < N * N; i++) h[i] = rnd();
        if (kind === 'blasted') {
            h = blur(h, 1);
            // the odd deeper pit
            for (let i = 0; i < N * N / 40; i++) h[Math.floor(rnd() * N * N)] -= 0.8;
            h = blur(h, 1);
        } else if (kind === 'moulded') {
            h = blur(blur(h, 2), 2);
            for (let i = 0; i < N * N; i++) h[i] = Math.tanh((h[i] - 0.5) * 18);
            h = blur(h, 1);
        } else {
            h = blur(h, 1);
        }
    }
    return h;
}
function surfaceNormalMap(THREE, kind, N = 256) {
    const h = surfaceHeights(kind, N);
    let lo = Infinity, hi = -Infinity;
    for (const v of h) { lo = Math.min(lo, v); hi = Math.max(hi, v); }
    const k = 6 / (hi - lo || 1);
    const data = new Uint8Array(N * N * 4);
    const at = (x, y) => h[((y + N) % N) * N + ((x + N) % N)];
    for (let y = 0; y < N; y++) for (let x = 0; x < N; x++) {
        const dx = (at(x + 1, y) - at(x - 1, y)) * k, dy = (at(x, y + 1) - at(x, y - 1)) * k;
        const l = Math.hypot(dx, dy, 1);
        const i = (y * N + x) * 4;
        data[i] = Math.round((-dx / l * 0.5 + 0.5) * 255);
        data[i + 1] = Math.round((-dy / l * 0.5 + 0.5) * 255);
        data[i + 2] = Math.round((1 / l * 0.5 + 0.5) * 255);
        data[i + 3] = 255;
    }
    const tex = new THREE.DataTexture(data, N, N);
    tex.wrapS = tex.wrapT = THREE.RepeatWrapping;
    tex.anisotropy = 8;
    tex.needsUpdate = true;
    return tex;
}
// UVs from the mesh's own positions, projected along each vertex normal's
// main axis, in units of `tile` mm.
function projectUvs(THREE, geometry, tile) {
    if (geometry.getAttribute('uv')) return;
    const pos = geometry.getAttribute('position')?.array, nrm = geometry.getAttribute('normal')?.array;
    if (!pos || !nrm) return;
    const n = pos.length / 3, uv = new Float32Array(n * 2);
    for (let i = 0; i < n; i++) {
        const ax = Math.abs(nrm[i * 3]), ay = Math.abs(nrm[i * 3 + 1]), az = Math.abs(nrm[i * 3 + 2]);
        const x = pos[i * 3], y = pos[i * 3 + 1], z = pos[i * 3 + 2];
        let u, v;
        if (ay >= ax && ay >= az) { u = x; v = z; } else if (ax >= az) { u = z; v = y; } else { u = x; v = y; }
        uv[i * 2] = u / tile;
        uv[i * 2 + 1] = v / tile;
    }
    geometry.setAttribute('uv', new THREE.BufferAttribute(uv, 2));
}

function fail(msg) {
    statusEl.textContent = 'error';
    errEl.textContent = msg;
}

async function main() {
    const assetUrl = (name) => new URL(`../workstation/${name}`, import.meta.url);
    // Everything starts downloading at once; each model goes in as it lands.
    const fetchBytes = (name) => fetch(assetUrl(name)).then((r) => (r.ok ? r.arrayBuffer() : null)).catch(() => null);
    const modelBytes = Object.fromEntries(MODELS.map((m) => [m, fetchBytes(`models/${m}.glb`)]));
    const maskBlobs = ['board_top', 'board_bottom'].map((n) =>
        fetch(assetUrl(`textures/${n}.png`)).then((r) => (r.ok ? r.blob() : null)).catch(() => null));
    const explode = await fetch(assetUrl('data/explode.json')).then((r) => (r.ok ? r.json() : null)).catch(() => null);
    if (!explode) {
        fail(`No exploded-view table at ${assetUrl('data/explode.json').pathname}.\nRun: bash web/scripts/site-media.sh fetch`);
        return;
    }
    mark('table');

    await initThreers({ module_or_path: new URL('../pkg/threers_bg.wasm', import.meta.url) });
    mark('wasm');

    const canvas = $('c');
    const dpr = Math.min(devicePixelRatio || 1, 2);
    let scale = 1;
    const size = () => [Math.max(1, Math.round(canvas.clientWidth * dpr * scale)), Math.max(1, Math.round(canvas.clientHeight * dpr * scale))];
    let [w, h] = size();
    canvas.width = w;
    canvas.height = h;

    let wake = 2, settle = 2, accDirty = true;
    const poke = (n = settle) => { wake = Math.max(wake, n); accDirty = true; };
    const stats = params.get('stats') === '1';
    const gl = params.get('gl') === '1';
    const renderer = await THREE.WebGLRenderer.create(canvas, { antialias: true, trackTimestamp: stats, ...(gl ? { backend: 'webgl2' } : {}) });
    const aa = params.get('aa') ?? 'high';
    try { renderer.antialiasLevel = aa; } catch (_) { /* MSAA only */ }
    if (aa === 'high') settle = 32;
    renderer.setSize(w, h, false);
    renderer.toneMapping = THREE.NeutralToneMapping;
    renderer.shadowMap.enabled = true;
    renderer.shadowMap.type = THREE.PCFSoftShadowMap;
    // shadows redrawn when parts move, not every frame
    renderer.shadowMap.autoUpdate = false;
    let shadowsDirty = true;
    mark('renderer');

    const scene = new THREE.Scene();
    scene.background = new THREE.Color(0x0b0d11);
    // 256: the shell is brushed aluminium, and its reflections are most of
    // what it looks like
    scene.environment = new THREE.PMREMGenerator(renderer).fromScene(new THREE.RoomEnvironment(), 0.04, 0.1, 100, 256).texture;
    scene.environmentIntensity = 0.85;
    scene.add(new THREE.HemisphereLight(0xdfe8ff, 0x1a1712, 0.35));
    // A studio backdrop: a sphere seen from inside, lighter overhead and
    // behind, so black plastic shows its outline against it.
    const backdrop = (() => {
        const g = new THREE.SphereGeometry(1, 48, 24);
        const pos = g.getAttribute('position').array;
        const col = new Float32Array(pos.length);
        const top = new THREE.Color(0x3a4352), mid = new THREE.Color(0x1a1e26), low = new THREE.Color(0x08090c);
        const c = new THREE.Color();
        for (let i = 0; i < pos.length; i += 3) {
            const y = pos[i + 1];
            if (y >= 0) c.copy(mid).lerp(top, Math.pow(y, 0.7));
            else c.copy(mid).lerp(low, Math.min(1, -y * 4));
            col.set([c.r, c.g, c.b], i);
        }
        g.setAttribute('color', new THREE.BufferAttribute(col, 3));
        const m = new THREE.Mesh(g, new THREE.MeshBasicMaterial({ vertexColors: true, side: THREE.BackSide, depthWrite: false, fog: false }));
        m.scale.setScalar(2500);
        m.renderOrder = -10;
        m.frustumCulled = false;
        m.userData.backdrop = true;
        return m;
    })();
    scene.add(backdrop);
    const key = new THREE.DirectionalLight(0xfff4e8, 2.4);
    key.position.set(-160, 340, 200);
    key.castShadow = true;
    // the machine exploded spans about ±130 mm across and 400 mm up
    Object.assign(key.shadow.camera, { left: -280, right: 280, top: 280, bottom: -280, near: 10, far: 1200 });
    key.shadow.mapSize.set(2048, 2048);
    key.shadow.bias = -0.0003;
    key.shadow.normalBias = 0.4;
    key.shadow.radius = 2;
    scene.add(key, key.target);
    const KEY_DIR = key.position.clone().normalize();
    const rim = new THREE.DirectionalLight(0x9cc8ff, 1.1);
    rim.position.set(220, 120, -260);
    scene.add(rim);
    // a soft fill from the front right, opposite the key
    const fill = new THREE.DirectionalLight(0xffffff, 0.55);
    fill.position.set(260, 90, 240);
    scene.add(fill);
    const floor = new THREE.Mesh(new THREE.PlaneGeometry(4000, 4000), new THREE.ShadowMaterial({ opacity: 0.5 }));
    floor.rotation.x = -Math.PI / 2;
    floor.receiveShadow = true;
    scene.add(floor);
    mark('environment');

    // At rest the picture converges over ACC_SAMPLES jittered samples, then
    // the page stops drawing; moving, MSAA and temporal AA.
    const ACC_SAMPLES = 48;
    let composer = null, accPass = null;
    if (params.get('accumulate') !== '0' && THREE.AccumulatePass && THREE.EffectComposer) {
        composer = new THREE.EffectComposer(renderer);
        accPass = new THREE.AccumulatePass(scene, null, { maxSamples: ACC_SAMPLES, autoReset: true });
        composer.addPass(accPass);
        composer.addPass(new THREE.OutputPass());
        composer.setSize(w, h);
    }

    // ---- Parts ----
    const moves = explode.parts ?? {};
    const parts = []; // { name, label, model, root, base, move, meshes, fine, box (at rest), tris, on }
    const machine = new THREE.Group();
    scene.add(machine);
    const progress = (m, t) => (m ? smoother(clamp01((t - m.window[0]) / (m.window[1] - m.window[0]))) : 0);
    let t = clamp01(Number(params.get('t') ?? 0.55));
    let tNow = t;
    const fine = []; // { mesh, box, near }

    const addModel = async (model, bytes) => {
        const gltf = await new THREE.GLTFLoader().parseAsync(bytes, '');
        const roots = [...gltf.scene.children];
        for (const root of roots) {
            if (model === 'package' || model === 'die') root.position.add(new THREE.Vector3(...SOC_ORIGIN));
            const name = root.name;
            const part = {
                name, label: NAMES[name] ?? name.replace(/_/g, ' '), model: model === 'die' ? 'package' : model, root,
                base: root.position.clone(), move: moves[name] ?? null, meshes: [], tris: 0,
                on: true,
            };
            root.traverse((o) => {
                if (!o.isMesh) return;
                const m = (o.material?.name ?? '').replace(/^mst\./, '');
                // the maker's marks on the package lid are left off too
                if (name === 'lid' && m === 'black_anodised') { o.visible = false; return; }
                if (model === 'package' && NUDGE[m]) o.position.y += NUDGE[m];
                const isFine = FINE.has(m) && model !== 'chassis';
                o.castShadow = !isFine && model !== 'die';
                o.receiveShadow = true;
                if (microSurfaces && SURFACE_OF[m]) giveSurface(o, SURFACE_OF[m]);
                o.userData.part = part;
                part.meshes.push(o);
                part.tris += (o.geometry.index?.count ?? o.geometry.getAttribute('position')?.count ?? 0) / 3;
                if (model === 'die') {
                    paintDie(o, m);
                    fine.push({ mesh: o, part, box: null, near: false, d0: DIE_NEAR, d1: DIE_FAR });
                    o.visible = false;
                } else if (isFine) fine.push({ mesh: o, part, box: null, near: true });
            });
            machine.add(root);
            root.updateMatrixWorld(true);
            part.box = new THREE.Box3().setFromObject(root);
            root.visible = part.on;
            parts.push(part);
        }
        for (const f of fine) if (!f.box) f.box = new THREE.Box3().setFromObject(f.mesh);
        if (model === 'chassis') {
            const shell = parts.find((p) => p.name === 'housing')?.meshes[0]?.material;
            const logo = parts.find((p) => p.name === 'logo_top');
            const housing = parts.find((p) => p.name === 'housing');
            if (shell && logo) for (const m of logo.meshes) { projectUvs(THREE, m.geometry, SURFACES.blasted.tile); m.material = shell; m.userData.part = housing; }
        }
        if (model === 'board') paintBoard(roots).catch((e) => console.warn('board masks:', e));
    };

    // A finish onto a mesh: projected UVs and the finish's normal map, the
    // material copied once per (material, finish) so nothing else changes.
    const microSurfaces = params.get('surfaces') !== '0';
    const surfaceMaps = {}, surfaced = new Map();
    const giveSurface = (o, kind) => {
        const spec = SURFACES[kind];
        try {
            projectUvs(THREE, o.geometry, spec.tile);
            if (!o.geometry.getAttribute('uv')) return;
            let mat = surfaced.get(o.material);
            if (!mat) {
                surfaceMaps[kind] ??= surfaceNormalMap(THREE, kind);
                mat = o.material.clone();
                mat.normalMap = surfaceMaps[kind];
                mat.normalScale = new THREE.Vector2(spec.scale, spec.scale);
                surfaced.set(o.material, mat);
            }
            o.material = mat;
        } catch (e) { console.warn('surface:', e); }
    };
    // A die surface's vertex colours from its block kinds: the function's
    // colour, a block's arrays (caches, register files) darker than its logic.
    const dieMats = new Map();
    const dieLin = FUNCTIONS.map(([, , c]) => new THREE.Color(c));
    const paintDie = (o, m) => {
        if (m !== 'die_block' && m !== 'die_array') return;
        const col = o.geometry.getAttribute('color');
        if (!col?.array) return;
        const n = col.count, src = col.array, stride = col.itemSize;
        const sc = src instanceof Uint8Array ? 1 / 255 : src instanceof Uint16Array ? 1 / 65535 : 1;
        const shade = m === 'die_array' ? 0.62 : 1;
        const table = DIE_KINDS.map((k) => {
            if (k === 'ground') return [0.02, 0.022, 0.03];
            const c = dieLin[functionOf(k)];
            return [c.r * shade, c.g * shade, c.b * shade];
        });
        const rgb = new Float32Array(n * 3);
        const kinds = new Uint8Array(n);
        for (let i = 0; i < n; i++) {
            const k = Math.min(DIE_KINDS.length - 1, Math.round(src[i * stride] * sc * 31));
            kinds[i] = k;
            rgb.set(table[k], i * 3);
        }
        o.geometry.setAttribute('color', new THREE.BufferAttribute(rgb, 3));
        o.userData.kinds = kinds;
        if (!dieMats.has(m)) {
            dieMats.set(m, new THREE.MeshStandardMaterial({
                color: 0xffffff, vertexColors: true,
                metalness: m === 'die_array' ? 0.55 : 0.35, roughness: m === 'die_array' ? 0.3 : 0.4,
            }));
        }
        o.material = dieMats.get(m);
    };
    // die.glb and the floorplan table: downloaded once every model is in,
    // parsed the first time a die is flown to.
    let dieBytes = null, floorplan = null, diesIn = null;
    const ensureDies = () => {
        diesIn ??= (async () => {
            dieBytes ??= fetchBytes('models/die.glb');
            floorplan ??= fetch(assetUrl('data/floorplan.json')).then((r) => (r.ok ? r.json() : null)).catch(() => null);
            setStatus(' · loading the dies’ circuits…');
            const bytes = await dieBytes;
            if (!bytes) { setStatus(''); return false; }
            await addModel('die', bytes);
            floorplan = await floorplan;
            for (const f of fine) if (!f.box) f.box = new THREE.Box3().setFromObject(f.mesh);
            buildList();
            mark('dies in');
            setStatus('');
            return true;
        })().catch((e) => { console.warn('die circuits:', e); setStatus(''); return false; });
        return diesIn;
    };
    // The function block under a point on a die (package frame, mm).
    const blockAt = (point, die) => {
        const blocks = floorplan?.blocks;
        if (!blocks) return null;
        const x = point.x - SOC_ORIGIN[0], z = point.z - SOC_ORIGIN[2];
        let best = null, area = Infinity;
        for (const b of blocks) {
            if (b.die !== die || x < b.x[0] || x > b.x[1] || z < b.z[0] || z > b.z[1]) continue;
            const a = (b.x[1] - b.x[0]) * (b.z[1] - b.z[0]);
            if (a < area) { best = b; area = a; }
        }
        return best ? { ...best, area } : null;
    };

    // The logic board's soldermask: two 8192² masks (red: copper under the
    // mask, blue: silkscreen, green: gold pads), projected from above at
    // ((x + 88) / 176, (z + 89.1) / 176), are mixed here into a colour map
    // and a roughness/metalness map at 4096² and 2048², one pair a side.
    const paintBoard = async (roots) => {
        let soldermask = null;
        for (const root of roots) root.traverse((o) => {
            if (o.isMesh && o.userData.part?.name === 'pcb' && (o.material?.name ?? '').endsWith('soldermask')) soldermask = o;
        });
        const blobs = await Promise.all(maskBlobs);
        if (!soldermask || !blobs[0] || !blobs[1] || typeof createImageBitmap !== 'function' || typeof OffscreenCanvas !== 'function') return;
        const g = soldermask.geometry;
        const pos = g.getAttribute('position')?.array, nrm = g.getAttribute('normal')?.array, idx = g.index?.array;
        if (!pos || !nrm) return;
        const maps = [];
        for (const blob of blobs) maps.push(await maskMaps(blob));
        mark('board masks');
        // the faces looking up take the top masks, those looking down the
        // bottom ones; the edges keep the plain material
        const sides = [[], [], []];
        const n = idx ? idx.length : pos.length / 3;
        for (let i = 0; i < n; i += 3) {
            const a = idx ? idx[i] : i;
            const ny = nrm[a * 3 + 1];
            sides[ny > 0.5 ? 0 : ny < -0.5 ? 1 : 2].push(idx ? idx[i] : i, idx ? idx[i + 1] : i + 1, idx ? idx[i + 2] : i + 2);
        }
        const piece = (tri, withUv) => {
            const p = new Float32Array(tri.length * 3), q = new Float32Array(tri.length * 3), uv = new Float32Array(tri.length * 2);
            tri.forEach((v, k) => {
                p.set([pos[v * 3], pos[v * 3 + 1], pos[v * 3 + 2]], k * 3);
                q.set([nrm[v * 3], nrm[v * 3 + 1], nrm[v * 3 + 2]], k * 3);
                uv[k * 2] = (pos[v * 3] + 88) / 176;
                uv[k * 2 + 1] = (pos[v * 3 + 2] + 89.1) / 176;
            });
            const geo = new THREE.BufferGeometry();
            geo.setAttribute('position', new THREE.BufferAttribute(p, 3));
            geo.setAttribute('normal', new THREE.BufferAttribute(q, 3));
            if (withUv) geo.setAttribute('uv', new THREE.BufferAttribute(uv, 2));
            return geo;
        };
        const parent = soldermask.parent;
        for (const s of [0, 1]) {
            if (!sides[s].length) continue;
            const material = new THREE.MeshStandardMaterial({
                map: maps[s].colour, roughnessMap: maps[s].mr, metalnessMap: maps[s].mr, roughness: 1, metalness: 1,
            });
            const mesh = new THREE.Mesh(piece(sides[s], true), material);
            mesh.position.copy(soldermask.position);
            mesh.castShadow = mesh.receiveShadow = true;
            mesh.userData.part = soldermask.userData.part;
            parent.add(mesh);
            soldermask.userData.part.meshes.push(mesh);
        }
        if (sides[2].length) {
            const edges = new THREE.Mesh(piece(sides[2], false), soldermask.material);
            edges.position.copy(soldermask.position);
            edges.castShadow = edges.receiveShadow = true;
            edges.userData.part = soldermask.userData.part;
            parent.add(edges);
            soldermask.userData.part.meshes.push(edges);
        }
        soldermask.visible = false;
        soldermask.userData.part.meshes = soldermask.userData.part.meshes.filter((m) => m !== soldermask);
        shadowsDirty = true;
        poke();
    };
    // One side's masks into a colour map (sRGB) and roughness (G) /
    // metalness (B) map, the way the masks mix: dark soldermask, a little
    // lighter over copper, white silkscreen, gold pads (metal).
    const toLin = (hex) => { const c = new THREE.Color(hex); return [c.r, c.g, c.b]; };
    const MASK = [0.0085, 0.0092, 0.0098], OVER_COPPER = [0.0185, 0.0172, 0.0148], SILK = toLin(0xc9ccce), GOLD = toLin(0xd8a94a);
    const enc = (v) => { const x = v <= 0.0031308 ? v * 12.92 : 1.055 * Math.pow(v, 1 / 2.4) - 0.055; return Math.round(Math.min(1, Math.max(0, x)) * 255); };
    const lut = new Uint8Array(4097);
    for (let i = 0; i <= 4096; i++) lut[i] = enc(i / 4096);
    const maskMaps = async (blob) => {
        const read = async (n) => {
            const bmp = await createImageBitmap(blob, { resizeWidth: n, resizeHeight: n, resizeQuality: 'medium' });
            const c = new OffscreenCanvas(n, n).getContext('2d', { willReadFrequently: true });
            c.drawImage(bmp, 0, 0);
            bmp.close?.();
            return c.getImageData(0, 0, n, n).data;
        };
        const C = 4096, M = 2048;
        const src = await read(C);
        const colour = new Uint8Array(C * C * 4);
        for (let i = 0; i < C * C; i++) {
            const r = src[i * 4] / 255, gg = src[i * 4 + 1] / 255, b = src[i * 4 + 2] / 255;
            for (let k = 0; k < 3; k++) {
                let v = MASK[k] + (OVER_COPPER[k] - MASK[k]) * r;
                v += (SILK[k] - v) * b;
                v += (GOLD[k] - v) * gg;
                colour[i * 4 + k] = lut[Math.round(v * 4096)];
            }
            colour[i * 4 + 3] = 255;
            // a frame between slices, so the page keeps drawing
            if ((i & 0xfffff) === 0xfffff) await new Promise((r) => setTimeout(r, 0));
        }
        const small = await read(M);
        const mr = new Uint8Array(M * M * 4);
        for (let i = 0; i < M * M; i++) {
            if ((i & 0xfffff) === 0xfffff) await new Promise((res) => setTimeout(res, 0));
            const r = small[i * 4] / 255, gg = small[i * 4 + 1] / 255, b = small[i * 4 + 2] / 255;
            let rough = 0.5 + (0.4 - 0.5) * r;
            rough += (0.62 - rough) * b;
            rough += (0.27 - rough) * gg;
            mr[i * 4] = 255;
            mr[i * 4 + 1] = Math.round(rough * 255);
            mr[i * 4 + 2] = Math.round(gg * 255);
            mr[i * 4 + 3] = 255;
        }
        const ct = new THREE.DataTexture(colour, C, C, 'srgb');
        const mt = new THREE.DataTexture(mr, M, M);
        for (const tx of [ct, mt]) { tx.anisotropy = 8; tx.needsUpdate = true; }
        return { colour: ct, mr: mt };
    };

    // Where every part is at explode fraction `t`.
    const placeParts = (tt) => {
        for (const p of parts) {
            const k = progress(p.move, tt);
            p.root.position.copy(p.base);
            if (p.move) p.root.position.add(new THREE.Vector3(p.move.to[0] * k, p.move.to[1] * k, p.move.to[2] * k));
        }
    };
    // The box around the shown parts at `t`.
    const boundsAt = (tt) => {
        const b = new THREE.Box3();
        for (const p of parts) {
            if (!p.on || p.box.isEmpty()) continue;
            const k = progress(p.move, tt);
            const off = p.move ? new THREE.Vector3(p.move.to[0] * k, p.move.to[1] * k, p.move.to[2] * k) : new THREE.Vector3();
            b.union(p.box.clone().translate(off));
        }
        return b;
    };

    // ---- Camera ----
    const camera = new THREE.PerspectiveCamera(30, w / h, 1, 5000);
    const controls = new THREE.OrbitControls(camera, canvas);
    controls.enableDamping = true;
    controls.minDistance = 4; // the dies are 9 and 15 mm across
    controls.maxDistance = 1500; // inside the backdrop
    const panel = $('panel');
    let free = { left: 0, width: 1, height: 1 };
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
    // Distance at which the box fills the free area seen from (phi, theta),
    // looking at its centre: every corner inside the frustum.
    const fitBox = (b, phi, theta) => {
        const tv = Math.tan(THREE.MathUtils.degToRad(camera.fov / 2));
        const th = tv * free.width / free.height;
        const dir = new THREE.Vector3().setFromSpherical(new THREE.Spherical(1, phi, theta));
        const right = new THREE.Vector3().crossVectors(new THREE.Vector3(0, 1, 0), dir);
        if (right.lengthSq() < 1e-8) right.set(1, 0, 0);
        right.normalize();
        const up = new THREE.Vector3().crossVectors(dir, right);
        const c = b.getCenter(new THREE.Vector3());
        let d = 0;
        const o = new THREE.Vector3();
        for (let i = 0; i < 8; i++) {
            o.set(i & 1 ? b.max.x : b.min.x, i & 2 ? b.max.y : b.min.y, i & 4 ? b.max.z : b.min.z).sub(c);
            const z = o.dot(dir);
            d = Math.max(d, z + Math.abs(o.dot(right)) / th, z + Math.abs(o.dot(up)) / tv);
        }
        return { center: c, r: d * 1.07 };
    };
    const VIEWS = {
        three: { phi: 1.05, theta: 0.7 },
        front: { phi: 1.45, theta: 0.0001 },
        top: { phi: 0.04, theta: 0.0001 },
    };
    let view = 'three';
    let follow = true; // frame the machine as it opens, until the user moves the view
    const sph = new THREE.Spherical();
    const place = (target, r, phi, theta) => {
        sph.set(r, phi, theta);
        camera.position.setFromSpherical(sph).add(target);
        controls.target.copy(target);
        // the controls hand their camera's up back each update, and from
        // straight above that is a direction in the floor: keep it the world's
        camera.up.set(0, 1, 0);
        camera.lookAt(target);
    };
    let glide = null;
    const glideTo = (target, r, phi, theta) => {
        sph.setFromVector3(camera.position.clone().sub(controls.target));
        const from = { target: controls.target.clone(), r: sph.radius, phi: sph.phi, theta: sph.theta };
        const to = { target, r, phi: phi ?? sph.phi, theta: theta ?? sph.theta };
        while (to.theta - from.theta > Math.PI) to.theta -= 2 * Math.PI;
        while (to.theta - from.theta < -Math.PI) to.theta += 2 * Math.PI;
        glide = { from, to, t0: performance.now() };
        poke();
    };
    const frameMachine = (animate = true, tt = t) => {
        const b = boundsAt(tt);
        if (b.isEmpty()) return;
        const v = VIEWS[view];
        const f = fitBox(b, v.phi, v.theta);
        if (animate) glideTo(f.center, f.r, v.phi, v.theta);
        else place(f.center, f.r, v.phi, v.theta);
    };
    const setView = (v) => {
        restoreAside();
        view = v;
        follow = true;
        for (const k of Object.keys(VIEWS)) $(`view-${k}`).classList.toggle('active', k === v);
        frameMachine(true);
    };
    for (const k of Object.keys(VIEWS)) $(`view-${k}`).addEventListener('click', () => setView(k));

    // ---- Callouts ----
    // A column of names beside the machine, each with a leader to its part,
    // while the whole machine is in view (not flown to a part).
    const calloutLayer = $('callouts');
    const callouts = CALLOUTS.map(([name, label]) => {
        const line = document.createElement('div');
        line.className = 'leader';
        const tag = document.createElement('div');
        tag.className = 'callout';
        tag.textContent = label;
        calloutLayer.append(line, tag);
        return { name, line, tag, part: null, shown: null, css: ['', ''] };
    });
    let calloutsOn = params.get('callouts') !== '0';
    const calloutBtn = $('callouts-toggle');
    calloutBtn.classList.toggle('active', calloutsOn);
    calloutBtn.addEventListener('click', () => {
        calloutsOn = !calloutsOn;
        calloutBtn.classList.toggle('active', calloutsOn);
        lastCallout = '';
        poke(2);
    });
    let lastCallout = '';
    const pv = new THREE.Vector3();
    const placeCallouts = () => {
        const cw = canvas.clientWidth, ch = canvas.clientHeight;
        const dist = camera.position.distanceTo(controls.target);
        const overview = calloutsOn && !setAside.length && !glide && dist > 300;
        const key = overview ? `${camera.matrixWorld.elements.join()}|${tNow}|${cw}|${parts.length}` : 'off';
        if (key === lastCallout) return;
        lastCallout = key;
        const live = [];
        for (const c of callouts) {
            c.part ??= parts.find((q) => q.name === c.name) ?? null;
            let show = overview && !!c.part?.on;
            if (show) {
                const b = boxAt(c.part, tNow);
                // the point on the part's right-hand face, a little forward
                pv.set(b.max.x, (b.min.y + b.max.y) / 2, b.min.z * 0.35 + b.max.z * 0.65).project(camera);
                const x = (pv.x + 1) / 2 * cw, y = (1 - pv.y) / 2 * ch;
                show = pv.z < 1 && x > free.left && x < cw && y > 0 && y < ch;
                if (show) live.push({ c, x, y, ly: y });
            }
            if (show !== c.shown) {
                c.shown = show;
                c.line.style.display = c.tag.style.display = show ? '' : 'none';
            }
        }
        if (!live.length) return;
        // the column right of the rightmost anchor, names at least 22 px apart
        const col = Math.min(cw - 150, Math.max(...live.map((l) => l.x)) + 48);
        live.sort((a, b) => a.y - b.y);
        for (let i = 1; i < live.length; i++) live[i].ly = Math.max(live[i].ly, live[i - 1].ly + 22);
        const over = live[live.length - 1].ly - (ch - 14);
        if (over > 0) for (const l of live) l.ly -= over;
        for (const l of live) {
            const dx = col - 6 - l.x, dy = l.ly - l.y;
            const len = Math.hypot(dx, dy), ang = Math.atan2(dy, dx);
            const lineCss = `translate(${l.x.toFixed(1)}px, ${l.y.toFixed(1)}px) rotate(${ang.toFixed(4)}rad)|${len.toFixed(1)}px`;
            if (lineCss !== l.c.css[0]) {
                l.c.css[0] = lineCss;
                l.c.line.style.transform = lineCss.split('|')[0];
                l.c.line.style.width = lineCss.split('|')[1];
            }
            const tagCss = `translate(${col.toFixed(1)}px, ${(l.ly - 9).toFixed(1)}px)`;
            if (tagCss !== l.c.css[1]) { l.c.css[1] = tagCss; l.c.tag.style.transform = tagCss; }
        }
    };
    const stopFollow = () => { follow = false; glide = null; };
    canvas.addEventListener('pointerdown', stopFollow);
    canvas.addEventListener('wheel', stopFollow);

    // ---- Panel ----
    const tEl = $('t');
    tEl.value = String(t);
    const tOut = $('t-out');
    const setT = (v) => { t = clamp01(v); tEl.value = String(t); tOut.textContent = `${Math.round(t * 100)}%`; poke(); };
    tEl.addEventListener('input', (e) => { play = null; restoreAside(); setT(+e.target.value); });
    setT(t);
    let play = null;
    $('play').addEventListener('click', () => {
        const to = t > 0.5 ? 0 : 1;
        restoreAside();
        play = { from: t, to, t0: performance.now() };
        follow = true;
        poke();
    });

    // the part list: a group a model, a row a part (click: fly to it; the
    // eye: show or hide it)
    const list = $('parts');
    const dieLegend = $('die-legend');
    let legendShown = false;
    dieLegend.style.display = 'none';
    {
        const head = document.createElement('div');
        head.className = 'group';
        head.innerHTML = '<span>Die circuits by function</span>';
        dieLegend.appendChild(head);
        for (const [, label, c] of FUNCTIONS) {
            const row = document.createElement('div');
            row.className = 'fn';
            row.innerHTML = `<i class="sw" style="background:#${c.toString(16).padStart(6, '0')}"></i>${esc(label)}`;
            dieLegend.appendChild(row);
        }
    }
    const rows = new Map();
    const buildList = () => {
        list.replaceChildren();
        rows.clear();
        for (const model of GROUP_ORDER) {
            const ps = parts.filter((p) => p.model === model && !HIDDEN.has(p.name));
            if (!ps.length) continue;
            const head = document.createElement('div');
            head.className = 'group';
            const tris = ps.reduce((s, p) => s + p.tris, 0);
            head.innerHTML = `<span>${esc(GROUP_LABEL[model])}</span><small>${(tris / 1e6).toFixed(2)} M tris</small>`;
            list.appendChild(head);
            for (const p of ps) {
                const row = document.createElement('div');
                row.className = 'row' + (p.on ? '' : ' off');
                const name = document.createElement('button');
                name.className = 'name';
                name.textContent = p.label;
                name.addEventListener('click', () => flyTo(p));
                name.addEventListener('pointerenter', () => { outline(p); });
                name.addEventListener('pointerleave', () => { outline(hoverPart); });
                const eye = document.createElement('button');
                eye.className = 'eye';
                eye.textContent = p.on ? 'hide' : 'show';
                eye.addEventListener('click', () => {
                    restoreAside();
                    p.on = !p.on;
                    p.root.visible = p.on;
                    row.classList.toggle('off', !p.on);
                    eye.textContent = p.on ? 'hide' : 'show';
                    shadowsDirty = true;
                    poke();
                });
                row.append(name, eye);
                list.appendChild(row);
                rows.set(p, row);
            }
        }
    };

    // A part's box drawn around it, for hovering in the scene or the list.
    const outlineBox = new THREE.LineSegments(
        new THREE.EdgesGeometry(new THREE.BoxGeometry(1, 1, 1)),
        new THREE.LineBasicMaterial({ color: 0x9cc8ff, transparent: true, opacity: 0.9, depthTest: false }));
    outlineBox.visible = false;
    outlineBox.renderOrder = 10;
    scene.add(outlineBox);
    let outlined = null;
    const outline = (p) => {
        if (p === outlined) return;
        outlined = p;
        outlineBox.visible = !!p;
        if (p) {
            const k = progress(p.move, tNow);
            const b = p.box.clone();
            if (p.move) b.translate(new THREE.Vector3(p.move.to[0] * k, p.move.to[1] * k, p.move.to[2] * k));
            const c = b.getCenter(new THREE.Vector3()), s = b.getSize(new THREE.Vector3());
            outlineBox.position.copy(c);
            outlineBox.scale.set(Math.max(s.x, 0.2) * 1.02, Math.max(s.y, 0.2) * 1.02, Math.max(s.z, 0.2) * 1.02);
        }
        for (const [q, r] of rows) r.classList.toggle('hot', q === p);
        poke();
    };
    // Parts set aside to see a part flown to: hidden until the view is
    // changed some other way (a view button, the slider, the list, Escape).
    let setAside = [];
    const restoreAside = () => {
        if (!setAside.length) return;
        for (const q of setAside) { q.root.visible = q.on; rows.get(q)?.classList.remove('aside'); }
        setAside = [];
        shadowsDirty = true;
        poke();
    };
    const boxAt = (q, tt) => {
        const k = progress(q.move, tt);
        const b = q.box.clone();
        if (q.move) b.translate(new THREE.Vector3(q.move.to[0] * k, q.move.to[1] * k, q.move.to[2] * k));
        return b;
    };
    const flyTo = (p) => {
        if (DIE_OF[p.name]) {
            const city = parts.find((q) => q.name === DIE_OF[p.name]);
            if (city) { flyTo(city); return; }
            ensureDies().then((ok) => {
                const c = ok && parts.find((q) => q.name === DIE_OF[p.name]);
                if (c) flyTo(c);
            });
        }
        restoreAside();
        const b = boxAt(p, t);
        sph.setFromVector3(camera.position.clone().sub(controls.target));
        const f = fitBox(b, sph.phi, sph.theta);
        const r = Math.max(controls.minDistance * 1.2, f.r);
        // whatever the line of sight to the part's centre and its corners
        // passes through goes; what the line only reaches at its end (the
        // board under a component on it) stays
        const eyeAt = new THREE.Vector3().setFromSpherical(new THREE.Spherical(r, sph.phi, sph.theta)).add(f.center);
        const aims = [f.center];
        for (let i = 0; i < 8; i++) {
            aims.push(new THREE.Vector3(i & 1 ? b.max.x : b.min.x, i & 2 ? b.max.y : b.min.y, i & 4 ? b.max.z : b.min.z).lerp(f.center, 0.25));
        }
        const ray = new THREE.Ray();
        const hit = new THREE.Vector3();
        for (const q of parts) {
            if (q === p || !q.on || SPREAD.has(q.name)) continue;
            const qb = boxAt(q, t);
            const blocks = aims.some((a) => {
                ray.origin.copy(eyeAt);
                ray.direction.copy(a).sub(eyeAt);
                const len = ray.direction.length();
                ray.direction.normalize();
                return ray.intersectBox(qb, hit) && hit.distanceTo(eyeAt) < len - Math.min(0.5, len * 0.004);
            });
            if (blocks) { setAside.push(q); q.root.visible = false; rows.get(q)?.classList.add('aside'); }
        }
        if (setAside.length) shadowsDirty = true;
        follow = false;
        glideTo(f.center, r);
    };

    // ---- Hover and click in the scene ----
    const tip = $('tip');
    const raycaster = new THREE.Raycaster();
    raycaster.firstHitOnly = true;
    const ndc = new THREE.Vector2();
    let hoverPart = null, tipShown = false, lastPick = 0, pending = null, lastHit = null, hoverBlock = null;
    const mm = (v) => (v >= 10 ? v.toFixed(0) : v >= 1 ? v.toFixed(1) : v.toFixed(2));
    const sizeOf = (p) => { const s = p.box.getSize(new THREE.Vector3()); return `${mm(s.x)} × ${mm(s.z)} × ${mm(s.y)} mm`; };
    const pickAt = (x, y) => {
        const r = canvas.getBoundingClientRect();
        ndc.set((x / r.width) * 2 - 1, -(y / r.height) * 2 + 1);
        raycaster.setFromCamera(ndc, camera);
        const targets = [];
        for (const p of parts) if (p.on && p.root.visible) for (const m of p.meshes) if (m.visible) targets.push(m);
        const hit = raycaster.intersectObjects(targets, false)[0];
        lastHit = hit ?? null;
        return hit?.object?.userData?.part ?? null;
    };
    const showTip = (p, x, y) => {
        // on a die's circuits: the function block under the pointer
        const die = p?.name === 'city_cpu' ? 'cpu' : p?.name === 'city_gpu' ? 'gpu' : null;
        const block = die && lastHit ? blockAt(lastHit.point, die) : null;
        if (p !== hoverPart || block?.id !== hoverBlock?.id) {
            hoverPart = p;
            hoverBlock = block;
            outline(block ? null : p);
            if (block) {
                // the block's rectangle on the die
                outlineBox.visible = true;
                outlineBox.position.set((block.x[0] + block.x[1]) / 2 + SOC_ORIGIN[0], SOC_ORIGIN[1] + 0.18, (block.z[0] + block.z[1]) / 2 + SOC_ORIGIN[2]);
                outlineBox.scale.set(block.x[1] - block.x[0], 0.12, block.z[1] - block.z[0]);
                outlined = { block };
                poke();
            }
            if (block) {
                const fn = FUNCTIONS[functionOf(block.kind)];
                tip.innerHTML = `<b>${esc(block.name)}</b><span><i class="sw" style="background:#${fn[2].toString(16).padStart(6, '0')}"></i>${esc(fn[1])}</span>` +
                    `<span>${die.toUpperCase()} die · ${block.area.toFixed(2)} mm²</span>`;
            } else if (p) {
                tip.innerHTML = `<b>${esc(p.label)}</b><span>${esc(GROUP_LABEL[p.model])}</span>` +
                    `<span>${sizeOf(p)}</span><span>${(p.tris / 1000).toFixed(0)} k triangles</span>` +
                    `<span class="hint">${DIE_OF[p.name] ? 'click to see its circuits' : 'click to fly to it'}</span>`;
            }
        }
        if (p) tip.style.transform = `translate(${Math.round(Math.min(x + 16, free.left + free.width - 220))}px, ${Math.round(y + 18)}px)`;
        if (!!p !== tipShown) { tipShown = !!p; tip.style.opacity = p ? '1' : '0'; }
        canvas.style.cursor = p ? 'pointer' : '';
    };
    canvas.addEventListener('pointermove', (e) => {
        const r = canvas.getBoundingClientRect();
        const x = e.clientX - r.left, y = e.clientY - r.top;
        if (e.buttons !== 0) { showTip(null); return; }
        // picking 4 million triangles: at most every 50 ms, on where the pointer is now
        pending = [x, y];
    });
    canvas.addEventListener('pointerleave', () => { pending = null; showTip(null); });
    canvas.addEventListener('keydown', (e) => { if (e.key === 'Escape') restoreAside(); });
    let down = null;
    canvas.addEventListener('pointerdown', (e) => { down = [e.clientX, e.clientY]; });
    canvas.addEventListener('pointerup', (e) => {
        if (!down || Math.hypot(e.clientX - down[0], e.clientY - down[1]) > 4) return;
        const r = canvas.getBoundingClientRect();
        const p = pickAt(e.clientX - r.left, e.clientY - r.top);
        if (p) flyTo(p);
        else restoreAside();
    });

    // ---- Resize ----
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

    const backend = renderer.backend === 'gl' ? 'WebGL2' : 'WebGPU';
    let statusBase = `${backend}${host.inWorker ? ' · worker' : ''}`;
    const setStatus = (extra = '') => { statusEl.textContent = statusBase + extra; };
    setStatus(' · loading models…');
    globalThis.__workstation = {
        marks, backend, get parts() { return parts.length; }, setView, setT: (v) => setT(v), get t() { return tNow; },
        get loaded() { return loaded; }, camera, controls, fly: (name) => { const p = parts.find((q) => q.name === name); if (p) flyTo(p); return !!p; }, get acc() { return accPass?.samples; },
    };

    // Models in as they land, one parse at a time.
    let loaded = 0;
    (async () => {
        const order = MODELS.map((m) => modelBytes[m].then((b) => [m, b]));
        const pendingSet = new Set(order);
        while (pendingSet.size) {
            const done = await Promise.race([...pendingSet].map((p) => p.then((v) => [p, v])));
            pendingSet.delete(done[0]);
            const [model, bytes] = done[1];
            if (!bytes) { console.warn(`no ${model}.glb`); continue; }
            await addModel(model, bytes).catch((e) => console.warn(`${model}:`, e));
            loaded++;
            mark(`${model} in`);
            placeParts(tNow);
            buildList();
            shadowsDirty = true;
            setStatus(loaded < MODELS.length ? ` · ${loaded}/${MODELS.length} models` : '');
            if (follow) frameMachine(loaded > 1);
            poke();
            // let a frame show this one before parsing the next
            await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
        }
        // the dies' circuits, ready for when a die is flown to
        dieBytes ??= fetchBytes('models/die.glb');
        if (!parts.length) fail(`No models in ${assetUrl('models/').pathname}.\nRun: bash web/scripts/site-media.sh fetch`);
        const tris = parts.reduce((s, p) => s + p.tris, 0);
        $('summary').textContent = `${parts.filter((p) => !HIDDEN.has(p.name)).length} parts in ${loaded} models, ` +
            `${(tris / 1e6).toFixed(1)} million triangles, in one millimetre frame. Drag the slider to take it apart; ` +
            'hover a part for its name and size, click it to fly to it. Click the CPU or GPU die to see its circuits.';
    })();

    // ---- Frame loop ----
    const lastView = new Float64Array(16).fill(NaN);
    let stillFrames = 0, lastDraw = 0, frameMs = 16, lastScaleChange = 0, drawn = 0, fpsCount = 0, fpsT0 = performance.now();
    const fitDepth = () => {
        const d = camera.position.distanceTo(controls.target);
        const near = Math.max(0.05, d * 0.01), far = d * 8 + 2600;
        if (Math.abs(near - camera.near) > camera.near * 0.05 || Math.abs(far - camera.far) > camera.far * 0.05) {
            camera.near = near;
            camera.far = far;
            camera.updateProjectionMatrix();
        }
    };
    const eye = new THREE.Vector3();
    renderer.setAnimationLoop(() => {
        const now = performance.now();
        let moving = false;
        if (play) {
            const k = Math.min(1, (now - play.t0) / 2600);
            setT(play.from + (play.to - play.from) * smooth(k));
            if (k >= 1) play = null;
        }
        if (glide) {
            const k = Math.min(1, (now - glide.t0) / 700);
            const e = smooth(smooth(k));
            const { from, to } = glide;
            const lerp = (a, b) => a + (b - a) * e;
            place(from.target.clone().lerp(to.target, e), lerp(from.r, to.r), lerp(from.phi, to.phi), lerp(from.theta, to.theta));
            if (k >= 1) glide = null;
            moving = true;
        }
        if (tNow !== t) {
            tNow = Math.abs(t - tNow) < 1e-4 ? t : tNow + (t - tNow) * 0.2;
            placeParts(tNow);
            shadowsDirty = true;
            moving = true;
            // keep the opening machine in frame
            if (follow && !glide) {
                const b = boundsAt(tNow);
                if (!b.isEmpty()) {
                    sph.setFromVector3(camera.position.clone().sub(controls.target));
                    const f = fitBox(b, sph.phi, sph.theta);
                    const r = sph.radius + (f.r - sph.radius) * 0.15;
                    place(controls.target.clone().lerp(f.center, 0.15), r, sph.phi, sph.theta);
                }
            }
            if (outlined?.box) { const o = outlined; outlined = null; outline(o); }
        }
        // the shadow floor under the lowest part
        if (moving || drawn < 2) {
            const b = boundsAt(tNow);
            if (!b.isEmpty()) floor.position.y = b.min.y - 0.5;
        }
        // fine detail only near the camera
        eye.copy(camera.position);
        for (const f of fine) {
            if (!f.part.on) continue;
            const k = progress(f.part.move, tNow);
            const off = f.part.move ? new THREE.Vector3(f.part.move.to[0] * k, f.part.move.to[1] * k, f.part.move.to[2] * k) : null;
            const b = off ? f.box.clone().translate(off) : f.box;
            const d = b.distanceToPoint(eye);
            const near = f.near ? d < (f.d1 ?? LOD_FAR) : d < (f.d0 ?? LOD_NEAR);
            if (near !== f.near) { f.near = near; f.mesh.visible = near; moving = true; }
        }
        // the function legend while circuits are in sight
        const diesNear = fine.some((f) => f.d0 && f.near && f.part.on);
        if (diesNear !== legendShown) {
            legendShown = diesNear;
            dieLegend.style.display = diesNear ? '' : 'none';
        }
        // a pick, at most every 50 ms
        if (pending && now - lastPick > 50) {
            const [x, y] = pending;
            pending = null;
            lastPick = now;
            showTip(pickAt(x, y), x, y);
        }
        controls.update();
        camera.updateMatrixWorld();
        const m = camera.matrixWorld.elements;
        let viewMoved = false;
        for (let i = 0; i < 16; i++) if (m[i] !== lastView[i]) { viewMoved = true; lastView[i] = m[i]; }
        if (viewMoved || moving) { poke(); stillFrames = 0; } else if (stillFrames++ === 2) poke();
        if (wake <= 0) return;
        wake--;
        if (lastDraw) frameMs += (Math.min(100, now - lastDraw) - frameMs) * 0.1;
        lastDraw = now;
        if (stillFrames === 0 && frameMs > 26 && scale > 0.55 && now - lastScaleChange > 500) {
            scale = Math.max(0.55, scale * 0.85); lastScaleChange = now; resize();
        } else if (stillFrames > 3 && scale < 1) {
            scale = 1; lastScaleChange = now; resize();
        }
        fitDepth();
        if (shadowsDirty) {
            // the key light's shadow camera around what is shown, for the
            // sharpest shadow map it can have
            const b = boundsAt(tNow);
            if (!b.isEmpty()) {
                const s = b.getBoundingSphere(new THREE.Sphere());
                key.target.position.copy(s.center);
                key.position.copy(s.center).addScaledVector(KEY_DIR, s.radius * 2 + 50);
                const sc = key.shadow.camera;
                const rr = s.radius * 1.05 + 2;
                Object.assign(sc, { left: -rr, right: rr, top: rr, bottom: -rr, near: 1, far: s.radius * 4 + 100 });
                sc.updateProjectionMatrix?.();
                key.target.updateMatrixWorld();
            }
            renderer.shadowMap.needsUpdate = true;
            shadowsDirty = false;
        }
        const r0 = performance.now();
        if (composer && stillFrames > 2 && scale === 1) {
            accPass.camera = camera;
            if (accDirty) { accPass.reset(); accDirty = false; }
            composer.render();
            if ((accPass.samples ?? ACC_SAMPLES) < ACC_SAMPLES) wake = Math.max(wake, 1);
        } else {
            renderer.render(scene, camera);
        }
        drawn++;
        placeCallouts();
        const took = performance.now() - r0;
        if (drawn <= 2) mark(`frame ${drawn} (${Math.round(took)} ms)`);
        else if (took > 50) mark(`slow frame ${Math.round(took)} ms`);
        if (stats) {
            fpsCount++;
            if (now - fpsT0 > 500) {
                const info = renderer.info.render;
                const shown = parts.reduce((s, p) => s + (p.on ? p.tris : 0), 0);
                setStatus(` · ${(fpsCount * 1000 / (now - fpsT0)).toFixed(0)} fps · ${(w * h / 1e6).toFixed(1)} MP · ${(shown / 1e6).toFixed(1)} M tris` +
                    (info.gpuMs ? ` · gpu ${info.gpuMs.toFixed(1)} ms` : '') + ` · fine ${fine.filter((f) => f.near).length}/${fine.length}`);
                fpsT0 = now; fpsCount = 0;
            }
        }
    });
    for (const ev of ['pointermove', 'pointerdown', 'pointerup', 'wheel']) canvas.addEventListener(ev, () => poke());
}

main().catch((e) => fail(e && e.stack ? e.stack : String(e)));
