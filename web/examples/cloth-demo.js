// Cloth: woven and knitted fabric on threers::cloth (crates/threers-cloth),
// stepped in WebAssembly in a worker of its own (cloth-player.js) and drawn by
// the shim, so that a slow solver never holds up the picture or a hand on it.
//
//   scenes   flag, a drape test on a round table, a gathered curtain, a ball
//            rolling under a napkin, a sheet dropped into a pile, and a
//            pendulum that tears a pinned banner
//   fabrics  ten presets from measured magnitudes (WebCloth.fabrics())
//   hands    drag the cloth to pull it (it is grabbed where the ray meets
//            it, and follows the pointer on a plane facing the camera); drag
//            anywhere else to orbit, wheel to zoom, double-click for home
//
// URL: `?scene=table&fabric=silk&detail=1.5` start elsewhere; `?frames=N`
// reports to the dev server's /__status after N frames (for the
// verification harness). `globalThis.__cloth` holds the player.
import THREE, { initThreers } from '../threejs-shim.js';
import * as pkg from '../pkg/threers.js';
import { host } from '../demo-host.js';
import { ClothPlayer, pickVertex } from './cloth-player.js';

// The page's DOM: the page itself, or a bridge to it in a worker.
const { document, window } = host;
const $ = (id) => document.getElementById(id);
const params = new URLSearchParams(location.search);
const reportAt = Number(params.get('frames') ?? 0);
const beacon = (p) => fetch('/__status?' + new URLSearchParams(p)).catch(() => {});

function fail(e) {
    const msg = e && e.stack ? e.stack : String(e);
    $('err').textContent += msg + '\n';
    $('status').textContent = 'failed';
    beacon({ error: String(e?.message ?? e) });
}

// ── how each fabric looks: a woven pattern at true scale (cycles of the
// tile per metre of the weave), and the sheen that makes cloth read as cloth
const LOOKS = {
    chiffon: { pattern: 'plain', a: [236, 186, 196], b: [246, 210, 216], cycles: 60, roughness: 0.75, sheen: 0.7, sheenColor: 0xffe6ec, sheenRoughness: 0.3, opacity: 0.78 },
    silk: { pattern: 'plain', a: [18, 104, 88], b: [26, 124, 104], cycles: 80, roughness: 0.3, sheen: 0.9, sheenColor: 0xa8f0dc, sheenRoughness: 0.22 },
    cotton: { pattern: 'gingham', a: [196, 40, 48], b: [244, 240, 232], cycles: 20, roughness: 0.85, sheen: 0.3, sheenColor: 0xffffff, sheenRoughness: 0.6 },
    linen: { pattern: 'slub', a: [206, 192, 162], b: [222, 210, 184], cycles: 18, roughness: 0.9, sheen: 0.25, sheenColor: 0xfff6e0, sheenRoughness: 0.7 },
    jersey: { pattern: 'rib', a: [120, 124, 132], b: [150, 154, 162], cycles: 160, roughness: 0.9, sheen: 0.4, sheenColor: 0xdde2ea, sheenRoughness: 0.55 },
    wool: { pattern: 'tartan', a: [26, 70, 52], b: [30, 44, 96], cycles: 4, roughness: 0.95, sheen: 0.5, sheenColor: 0xc8d6c8, sheenRoughness: 0.8 },
    velvet: { pattern: 'plain', a: [112, 12, 32], b: [124, 16, 38], cycles: 40, roughness: 0.9, sheen: 1.0, sheenColor: 0xff7a96, sheenRoughness: 0.35 },
    denim: { pattern: 'twill', a: [28, 48, 96], b: [118, 136, 172], cycles: 70, roughness: 0.85, sheen: 0.25, sheenColor: 0xb8c8e8, sheenRoughness: 0.6 },
    canvas: { pattern: 'basket', a: [170, 152, 104], b: [188, 170, 122], cycles: 70, roughness: 0.92, sheen: 0.2, sheenColor: 0xfff2d0, sheenRoughness: 0.8 },
    leather: { pattern: 'grain', a: [92, 54, 30], b: [110, 66, 38], cycles: 12, roughness: 0.55, sheen: 0.0, sheenColor: 0x000000, sheenRoughness: 1 },
};

/// A 64×64 tile of the pattern, RGBA.
function weave(look) {
    const N = 64, data = new Uint8Array(N * N * 4);
    const hash = (x, y) => { let h = (x * 374761393 + y * 668265263) | 0; h = (h ^ (h >>> 13)) * 1274126177; return ((h ^ (h >>> 16)) & 0xffff) / 65535; };
    for (let y = 0; y < N; y++) for (let x = 0; x < N; x++) {
        let t; // 0 → colour a, 1 → colour b
        switch (look.pattern) {
            case 'gingham': { const cx = (x >> 4) & 1, cy = (y >> 4) & 1; t = cx && cy ? 0 : cx || cy ? 0.55 : 1; break; }
            case 'twill': t = ((x + y) >> 2) % 4 === 0 ? 1 : 0.15 * hash(x, y); break;
            case 'rib': t = (x >> 2) & 1 ? 0.8 : 0.1; break;
            case 'tartan': {
                const band = (v) => (v % 32 < 4 ? 2 : v % 32 < 14 ? 1 : 0);
                const bx = band(x), by = band(y);
                t = bx === 2 || by === 2 ? -1 : (bx + by) / 2;
                break;
            }
            case 'slub': t = 0.5 + 0.5 * Math.sin(y * 0.9 + 3 * hash(0, y)) * hash(x >> 3, y); break;
            case 'basket': t = (((x >> 2) + (y >> 2)) & 1) ? 0.85 : 0.15; break;
            case 'grain': t = hash(x, y) * hash(x >> 2, y >> 2); break;
            default: t = 0.5 + 0.3 * (hash(x, y) - 0.5);
        }
        const i = 4 * (y * N + x);
        for (let c = 0; c < 3; c++) {
            data[i + c] = t < 0 ? 230 : Math.round(look.a[c] + (look.b[c] - look.a[c]) * t);
        }
        data[i + 3] = 255;
    }
    const tex = new THREE.DataTexture(data, N, N);
    tex.colorSpace = THREE.SRGBColorSpace;
    tex.wrapS = tex.wrapT = THREE.RepeatWrapping;
    tex.magFilter = THREE.LinearFilter;
    tex.anisotropy = 8;
    tex.needsUpdate = true;
    return tex;
}

// ── a little matrix arithmetic, for the camera and the pointer's ray
const M4 = {
    mul(a, b) {
        const o = new Float32Array(16);
        for (let c = 0; c < 4; c++) for (let r = 0; r < 4; r++) o[4 * c + r] = a[r] * b[4 * c] + a[4 + r] * b[4 * c + 1] + a[8 + r] * b[4 * c + 2] + a[12 + r] * b[4 * c + 3];
        return o;
    },
    perspective(fovy, aspect, n, f) { const t = 1 / Math.tan(fovy / 2); return new Float32Array([t / aspect, 0, 0, 0, 0, t, 0, 0, 0, 0, f / (n - f), -1, 0, 0, n * f / (n - f), 0]); },
    lookAt(e, c) {
        let z = [e[0] - c[0], e[1] - c[1], e[2] - c[2]]; const zl = Math.hypot(...z); z = z.map((v) => v / zl);
        let x = [z[2], 0, -z[0]]; const xl = Math.hypot(...x) || 1; x = x.map((v) => v / xl);
        const y = [z[1] * x[2] - z[2] * x[1], z[2] * x[0] - z[0] * x[2], z[0] * x[1] - z[1] * x[0]], d = (a) => -(a[0] * e[0] + a[1] * e[1] + a[2] * e[2]);
        return new Float32Array([x[0], y[0], z[0], 0, x[1], y[1], z[1], 0, x[2], y[2], z[2], 0, d(x), d(y), d(z), 1]);
    },
    invert(m) {
        const [a00, a01, a02, a03, a10, a11, a12, a13, a20, a21, a22, a23, a30, a31, a32, a33] = m, o = new Float32Array(16);
        const b00 = a00 * a11 - a01 * a10, b01 = a00 * a12 - a02 * a10, b02 = a00 * a13 - a03 * a10, b03 = a01 * a12 - a02 * a11, b04 = a01 * a13 - a03 * a11, b05 = a02 * a13 - a03 * a12;
        const b06 = a20 * a31 - a21 * a30, b07 = a20 * a32 - a22 * a30, b08 = a20 * a33 - a23 * a30, b09 = a21 * a32 - a22 * a31, b10 = a21 * a33 - a23 * a31, b11 = a22 * a33 - a23 * a32;
        const det = 1 / (b00 * b11 - b01 * b10 + b02 * b09 + b03 * b08 - b04 * b07 + b05 * b06);
        o[0] = (a11 * b11 - a12 * b10 + a13 * b09) * det; o[1] = (a02 * b10 - a01 * b11 - a03 * b09) * det; o[2] = (a31 * b05 - a32 * b04 + a33 * b03) * det; o[3] = (a22 * b04 - a21 * b05 - a23 * b03) * det;
        o[4] = (a12 * b08 - a10 * b11 - a13 * b07) * det; o[5] = (a00 * b11 - a02 * b08 + a03 * b07) * det; o[6] = (a32 * b02 - a30 * b05 - a33 * b01) * det; o[7] = (a20 * b05 - a22 * b02 + a23 * b01) * det;
        o[8] = (a10 * b10 - a11 * b08 + a13 * b06) * det; o[9] = (a01 * b08 - a00 * b10 - a03 * b06) * det; o[10] = (a30 * b04 - a31 * b02 + a33 * b00) * det; o[11] = (a21 * b02 - a20 * b04 - a23 * b00) * det;
        o[12] = (a11 * b07 - a10 * b09 - a12 * b06) * det; o[13] = (a00 * b09 - a01 * b07 + a02 * b06) * det; o[14] = (a31 * b01 - a30 * b03 - a32 * b00) * det; o[15] = (a20 * b03 - a21 * b01 + a22 * b00) * det;
        return o;
    },
    apply(m, p) {
        const [x, y, z] = p, w = p[3] ?? 1;
        return [m[0] * x + m[4] * y + m[8] * z + m[12] * w, m[1] * x + m[5] * y + m[9] * z + m[13] * w, m[2] * x + m[6] * y + m[10] * z + m[14] * w, m[3] * x + m[7] * y + m[11] * z + m[15] * w];
    },
};

/// A rotation's quaternion from its matrix's columns.
function quatFromAxes(X, Y, Z) {
    const [m00, m10, m20] = X, [m01, m11, m21] = Y, [m02, m12, m22] = Z;
    const tr = m00 + m11 + m22;
    if (tr > 0) { const s = 0.5 / Math.sqrt(tr + 1); return [(m21 - m12) * s, (m02 - m20) * s, (m10 - m01) * s, 0.25 / s]; }
    if (m00 > m11 && m00 > m22) { const s = 2 * Math.sqrt(1 + m00 - m11 - m22); return [0.25 * s, (m01 + m10) / s, (m02 + m20) / s, (m21 - m12) / s]; }
    if (m11 > m22) { const s = 2 * Math.sqrt(1 + m11 - m00 - m22); return [(m01 + m10) / s, 0.25 * s, (m12 + m21) / s, (m02 - m20) / s]; }
    const s = 2 * Math.sqrt(1 + m22 - m00 - m11); return [(m02 + m20) / s, (m12 + m21) / s, 0.25 * s, (m10 - m01) / s];
}

const FOV = 40 * Math.PI / 180;

async function main() {
    await initThreers({ module_or_path: new URL('../pkg/threers_bg.wasm', import.meta.url) });
    const WebCloth = pkg.WebCloth;
    if (!WebCloth) throw new Error('this wasm build has no WebCloth: rebuild web/pkg with the cloth feature (VARIANT=full, or CLOTH=1 web/build.sh)');
    const FABRICS = Object.fromEntries(JSON.parse(WebCloth.fabrics()).map((f) => [f.name, f]));
    const SCENES = JSON.parse(WebCloth.scenes());

    const canvas = $('c');
    const renderer = await THREE.WebGLRenderer.create(canvas, { antialias: true });
    renderer.shadowMap.enabled = true;
    renderer.shadowMap.type = THREE.PCFSoftShadowMap;
    renderer.toneMapping = THREE.ACESFilmicToneMapping;
    renderer.toneMappingExposure = 1.0;

    const scene = new THREE.Scene();
    scene.background = new THREE.Color(0x0b0d12);
    try {
        const pmrem = new THREE.PMREMGenerator(renderer);
        scene.environment = pmrem.fromScene(new THREE.RoomEnvironment(), 0.04).texture;
        scene.environmentIntensity = 0.45;
    } catch (_) { /* lit by the lights alone */ }
    scene.add(new THREE.HemisphereLight(0xdfe6f5, 0x3a3328, 0.8));
    const sun = new THREE.DirectionalLight(0xfff2e0, 2.6);
    sun.position.set(-3, 6, 4);
    sun.castShadow = true;
    sun.shadow.mapSize.set(2048, 2048);
    Object.assign(sun.shadow.camera, { left: -3, right: 3, top: 3, bottom: -3, near: 0.5, far: 16 });
    sun.shadow.radius = 4;
    sun.shadow.bias = -0.0004;
    scene.add(sun);
    const floor = new THREE.Mesh(new THREE.PlaneGeometry(30, 30), new THREE.MeshStandardMaterial({ color: 0x23262e, roughness: 0.95 }));
    floor.rotation.x = -Math.PI / 2;
    floor.receiveShadow = true;
    scene.add(floor);

    const camera = new THREE.PerspectiveCamera(40, 16 / 9, 0.05, 60);
    const cam = { yaw: 0, pitch: 0.3, dist: 4, target: [0, 1, 0] };
    let home = { ...cam };
    let invViewProj = null, forward = [0, 0, -1];

    const state = {
        scene: SCENES.includes(params.get('scene')) ? params.get('scene') : 'flag',
        fabric: FABRICS[params.get('fabric')] ? params.get('fabric') : 'cotton',
        detail: Math.min(3, Math.max(0.3, Number(params.get('detail') ?? 1) || 1)),
        solver: ['xpbd', 'descent', 'nedo', 'gpu'].includes(params.get('solver')) ? params.get('solver') : 'xpbd',
        wind: 1, paused: false,
    };

    // `start`: the cloth as it was built, for its shape and what does not
    // change; `now`: the last tick shown
    let start = null, now = null, clothMesh = null, clothGeom = null, material = null;
    const player = new ClothPlayer({
        ahead: 2, // near enough that the cloth follows the hand
        onTick: (t) => {
            now = t;
            if (t.indices) clothGeom.setIndex(new THREE.BufferAttribute(t.indices, 1));
        },
        onSolver: (name) => { state.solver = name; setPressed('.solver', 'solver', name); },
        onError: (message) => { stopped = true; fail(message); },
    });
    globalThis.__cloth = player;
    let stopped = false;
    let props = [], rope = null, pinMesh = null;
    const MAX_PINS = 160;

    const looks = {};
    function lookFor(name) {
        if (!looks[name]) {
            const L = LOOKS[name];
            looks[name] = new THREE.MeshPhysicalMaterial({
                map: weave(L), roughness: L.roughness, metalness: 0,
                sheen: L.sheen, sheenColor: new THREE.Color(L.sheenColor), sheenRoughness: L.sheenRoughness,
                side: THREE.DoubleSide, transparent: (L.opacity ?? 1) < 1, opacity: L.opacity ?? 1,
            });
        }
        return looks[name];
    }

    function clothGeometry() {
        const g = new THREE.BufferGeometry();
        g.setAttribute('position', new THREE.BufferAttribute(start.positions(), 3));
        g.setAttribute('normal', new THREE.BufferAttribute(start.normals(), 3));
        const m = start.materialCoords(), cyc = LOOKS[state.fabric].cycles, uv = new Float32Array(m.length);
        for (let i = 0; i < m.length; i++) uv[i] = m[i] * cyc;
        g.setAttribute('uv', new THREE.BufferAttribute(uv, 2));
        g.setIndex(new THREE.BufferAttribute(start.indices(), 1));
        return g;
    }

    function buildProps() {
        for (const p of props) scene.remove(p.mesh);
        props = [];
        const c = now.colliders;
        const propMat = new THREE.MeshStandardMaterial({ color: 0x8a7a66, roughness: 0.6, metalness: 0.05 });
        const ballTex = (() => {
            const N = 32, d = new Uint8Array(N * N * 4);
            for (let y = 0; y < N; y++) for (let x = 0; x < N; x++) { const on = ((x >> 3) + (y >> 3)) & 1; const i = 4 * (y * N + x); d[i] = on ? 230 : 210; d[i + 1] = on ? 180 : 60; d[i + 2] = on ? 60 : 50; d[i + 3] = 255; }
            const t = new THREE.DataTexture(d, N, N); t.colorSpace = THREE.SRGBColorSpace; t.needsUpdate = true; return t;
        })();
        for (let k = 0; k * 17 < c.length; k++) {
            const o = 17 * k, kind = c[o], s = [c[o + 13], c[o + 14], c[o + 15], c[o + 16]];
            let geom = null, mat = propMat;
            if (kind === 1) { geom = new THREE.SphereGeometry(s[0] * 0.985, 48, 24); mat = new THREE.MeshStandardMaterial({ map: ballTex, roughness: 0.45 }); }
            else if (kind === 2) geom = new THREE.CapsuleGeometry(s[1] * 0.97, 2 * s[0], 8, 24);
            else if (kind === 3) geom = new THREE.CylinderGeometry(s[0] * 0.99, s[0] * 0.99, 2 * s[1], 72);
            else if (kind === 4) geom = new THREE.RoundedBoxGeometry(2 * s[0] * 0.99, 2 * s[1] * 0.99, 2 * s[2] * 0.99, 3, s[3]);
            if (!geom) continue;
            const mesh = new THREE.Mesh(geom, mat);
            mesh.castShadow = true; mesh.receiveShadow = true;
            scene.add(mesh);
            props.push({ mesh, index: k });
        }
        syncProps();
    }
    function syncProps() {
        const c = now.colliders;
        for (const p of props) {
            const o = 17 * p.index;
            p.mesh.position.set(c[o + 1], c[o + 2], c[o + 3]);
            const q = quatFromAxes([c[o + 4], c[o + 5], c[o + 6]], [c[o + 7], c[o + 8], c[o + 9]], [c[o + 10], c[o + 11], c[o + 12]]);
            p.mesh.quaternion.set(q[0], q[1], q[2], q[3]);
        }
        const L = now.lines;
        if (L.length && !rope) {
            const g = new THREE.BufferGeometry();
            g.setAttribute('position', new THREE.BufferAttribute(new Float32Array(L), 3));
            rope = new THREE.LineSegments(g, new THREE.LineBasicMaterial({ color: 0xc8ccd6 }));
            scene.add(rope);
        } else if (rope) {
            if (L.length) rope.geometry.attributes.position.array.set(L);
            rope.visible = L.length > 0;
            rope.geometry.attributes.position.needsUpdate = true;
        }
    }
    function syncPins() {
        const p = now.pins, n = Math.min(MAX_PINS, p.length / 3);
        const m = new THREE.Matrix4();
        for (let i = 0; i < n; i++) { m.makeTranslation(p[3 * i], p[3 * i + 1], p[3 * i + 2]); pinMesh.setMatrixAt(i, m); }
        pinMesh.count = n;
        pinMesh.instanceMatrix.needsUpdate = true;
    }

    function setPressed(cls, key, value) {
        document.querySelectorAll(cls).forEach((b) => b.setAttribute('aria-pressed', String(b.dataset[key] === value)));
    }
    function showFacts() {
        const f = FABRICS[state.fabric];
        const bias = 1 / (0.25 / f.warp + 0.25 / f.weft + 0.25 / f.shear);
        const kn = (v) => (v >= 1000 ? `${(v / 1000).toFixed(v >= 10000 ? 0 : 1)} kN/m` : `${v.toFixed(0)} N/m`);
        $('fabric-facts').textContent = `${state.fabric}: ${(f.density * 1000).toFixed(0)} g/m² · tensile ${kn(f.warp)} warp, ${kn(f.weft)} weft, ${kn(bias)} on the bias (shear ${kn(f.shear)}) · bending ${(f.warpBending * 1e6).toPrecision(2)} µN·m, bending length ${(f.bendingLength * 1000).toFixed(0)} mm · stretches at most ${(f.stretchLimit * 100).toFixed(0)}%`;
    }

    function build() {
        start?.free();
        start = new WebCloth(state.scene, state.fabric, state.detail);
        now = { colliders: start.colliders(), lines: start.lines(), pins: start.pins(), stats: start.stats() };
        player.build({
            scene: state.scene, fabric: state.fabric, detail: state.detail, solver: solverFor(state.solver), otherwise: 'descent',
            props: true, positions: start.positions(), normals: start.normals(),
        });
        player.call('setWind', state.wind);
        drag = null;
        material = lookFor(state.fabric);
        if (clothMesh) scene.remove(clothMesh);
        clothGeom = clothGeometry();
        clothMesh = new THREE.Mesh(clothGeom, material);
        clothMesh.castShadow = true; clothMesh.receiveShadow = true;
        scene.add(clothMesh);
        if (!pinMesh) {
            pinMesh = new THREE.InstancedMesh(new THREE.SphereGeometry(0.012, 12, 8), new THREE.MeshStandardMaterial({ color: 0xd8dde8, metalness: 0.6, roughness: 0.3 }), MAX_PINS);
            scene.add(pinMesh);
        }
        buildProps();
        syncPins();
        const v = start.camera();
        const e = [v[0], v[1], v[2]], t = [v[3], v[4], v[5]];
        const d = [e[0] - t[0], e[1] - t[1], e[2] - t[2]], dist = Math.hypot(...d);
        Object.assign(cam, { yaw: Math.atan2(d[0], d[2]), pitch: Math.asin(d[1] / dist), dist, target: t });
        home = { ...cam, target: t.slice() };
        $('self').checked = start.selfCollision();
        $('tear').checked = start.tearing();
        $('wind').disabled = start.baseWindSpeed() === 0;
        setPressed('.scene', 'scene', state.scene);
        setPressed('.fabric', 'fabric', state.fabric);
        showFacts();
    }

    // The network is far too slow in WebAssembly to watch (?solver=nedo runs it
    // there all the same), so without WebGPU compute the plain implicit solver
    // stands in. `?gl=1`, which draws with WebGL2, does without WebGPU too.
    const solverFor = (name) => (name === 'gpu' && params.get('gl') === '1' ? 'descent' : name);
    function setSolver(name) {
        // the implicit solvers fold cloth tighter than XPBD can hold it apart:
        // a heap of theirs would burst, so XPBD starts over with its own
        if (name === 'xpbd' && state.solver !== 'xpbd' && $('self').checked) {
            state.solver = name;
            build();
            return;
        }
        player.setSolver(solverFor(name), 'descent');
    }

    function setFabric(name) {
        state.fabric = name;
        player.call('setFabric', name);
        material = lookFor(name);
        clothMesh.material = material;
        // the pattern's scale is the fabric's: new uvs
        const m = start.materialCoords(), cyc = LOOKS[name].cycles, uv = clothGeom.attributes.uv.array;
        for (let i = 0; i < m.length; i++) uv[i] = m[i] * cyc;
        clothGeom.attributes.uv.needsUpdate = true;
        setPressed('.fabric', 'fabric', name);
        showFacts();
    }

    // ── controls
    document.querySelectorAll('.scene').forEach((b) => b.addEventListener('click', () => { state.scene = b.dataset.scene; build(); }));
    document.querySelectorAll('.fabric').forEach((b) => b.addEventListener('click', () => setFabric(b.dataset.fabric)));
    document.querySelectorAll('.solver').forEach((b) => b.addEventListener('click', () => setSolver(b.dataset.solver)));
    $('wind').addEventListener('input', (e) => { state.wind = Number(e.target.value); player.call('setWind', state.wind); });
    $('self').addEventListener('change', (e) => player.call('setSelfCollision', e.target.checked));
    $('tear').addEventListener('change', (e) => player.call('setTearing', e.target.checked));
    $('drop').addEventListener('click', () => player.call('releasePins'));
    $('reset').addEventListener('click', () => build());
    $('pause').addEventListener('click', () => { state.paused = !state.paused; $('pause').setAttribute('aria-pressed', String(state.paused)); });

    // ── camera and hands
    function frameCamera() {
        const dpr = Math.min(devicePixelRatio || 1, 2);
        const W = canvas.clientWidth || 1280, H = canvas.clientHeight || 720;
        const w = Math.max(1, Math.round(W * dpr)), h = Math.max(1, Math.round(H * dpr));
        if (canvas.width !== w || canvas.height !== h) renderer.setSize(w, h, false);
        const aspect = W / H;
        const t = cam.target;
        const eye = [t[0] + cam.dist * Math.sin(cam.yaw) * Math.cos(cam.pitch), t[1] + cam.dist * Math.sin(cam.pitch), t[2] + cam.dist * Math.cos(cam.yaw) * Math.cos(cam.pitch)];
        camera.aspect = aspect;
        camera.position.set(...eye);
        camera.lookAt(...t);
        camera.updateProjectionMatrix();
        const view = M4.lookAt(eye, t);
        invViewProj = M4.invert(M4.mul(M4.perspective(FOV, aspect, 0.05, 60), view));
        forward = [-view[2], -view[6], -view[10]];
    }
    function rayFrom(ev) {
        const r = canvas.getBoundingClientRect();
        const nx = (ev.clientX - r.left) / r.width * 2 - 1, ny = 1 - (ev.clientY - r.top) / r.height * 2;
        const a = M4.apply(invViewProj, [nx, ny, 0, 1]), b = M4.apply(invViewProj, [nx, ny, 1, 1]);
        const o = [a[0] / a[3], a[1] / a[3], a[2] / a[3]], f = [b[0] / b[3], b[1] / b[3], b[2] / b[3]];
        const d = [f[0] - o[0], f[1] - o[1], f[2] - o[2]], l = Math.hypot(...d);
        return { o, d: d.map((v) => v / l) };
    }
    function onPlane(ray, p) {
        const n = forward;
        const den = ray.d[0] * n[0] + ray.d[1] * n[1] + ray.d[2] * n[2];
        const t = ((p[0] - ray.o[0]) * n[0] + (p[1] - ray.o[1]) * n[1] + (p[2] - ray.o[2]) * n[2]) / (Math.abs(den) < 1e-6 ? 1e-6 : den);
        return [ray.o[0] + ray.d[0] * t, ray.o[1] + ray.d[1] * t, ray.o[2] + ray.d[2] * t];
    }
    let drag = null;
    canvas.addEventListener('pointerdown', (ev) => {
        try { canvas.setPointerCapture(ev.pointerId); } catch (_) {}
        const ray = rayFrom(ev);
        // against the cloth as it is drawn, which is what the hand reaches for
        const p = clothGeom.attributes.position.array, i = pickVertex(ray.o, ray.d, p, clothGeom.index.array);
        canvas.classList.add('dragging');
        if (i >= 0) {
            player.call('grab', i);
            drag = { kind: 'cloth', id: ev.pointerId, plane: Array.from(p.subarray(3 * i, 3 * i + 3)) };
        } else {
            drag = { kind: 'orbit', id: ev.pointerId, x: ev.clientX, y: ev.clientY, yaw: cam.yaw, pitch: cam.pitch };
        }
    });
    canvas.addEventListener('pointermove', (ev) => {
        if (!drag || ev.pointerId !== drag.id) return;
        if (drag.kind === 'orbit') {
            cam.yaw = drag.yaw - (ev.clientX - drag.x) * 0.005;
            cam.pitch = Math.min(1.35, Math.max(-0.1, drag.pitch + (ev.clientY - drag.y) * 0.004));
        } else {
            const p = onPlane(rayFrom(ev), drag.plane);
            p[1] = Math.max(p[1], 0.01);
            player.call('dragTo', p[0], p[1], p[2]);
        }
    });
    const release = (ev) => {
        if (!drag) canvas.classList.remove('dragging'); // a new scene took it away
        if (!drag || ev.pointerId !== drag.id) return;
        if (drag.kind === 'cloth') player.call('release');
        drag = null;
        canvas.classList.remove('dragging');
    };
    canvas.addEventListener('pointerup', release);
    canvas.addEventListener('pointercancel', release);
    canvas.addEventListener('wheel', (ev) => {
        ev.preventDefault();
        cam.dist = Math.min(12, Math.max(0.6, cam.dist * Math.exp(ev.deltaY * 0.001)));
    }, { passive: false });
    canvas.addEventListener('dblclick', () => Object.assign(cam, { ...home, target: home.target.slice() }));

    build();
    $('status').textContent = 'running';

    // ── the loop
    let last = performance.now(), frames = 0;
    function frame(at) {
        if (stopped) return;
        const dt = (at - last) / 1000;
        last = at;
        if (!state.paused && player.advance(dt)) {
            const a = clothGeom.attributes;
            player.shape(a.position.array, a.normal.array);
            a.position.needsUpdate = a.normal.needsUpdate = true;
            syncProps();
            syncPins();
        }
        frameCamera();
        renderer.render(scene, camera);
        frames++;
        if (frames % 12 === 0) {
            const s = now.stats;
            const lines = [
                `${state.fabric} · ${state.scene} · ${state.solver}`,
                `${s[0].toLocaleString()} particles · ${s[1].toLocaleString()} triangles`,
                `step ${player.ms.toFixed(1)} ms · largest strain ${(s[3] * 100).toFixed(1)}%`,
                player.speed > 0.93 ? 'real time' : `${player.speed.toFixed(2)}× real time`,
            ];
            if (s[9] >= 0) lines.push(`drape coefficient ${s[9].toFixed(2)}`);
            if (s[2] > 0) lines.push(`${s[2]} yarns torn`);
            if ($('self').checked) lines.push(`${s[6].toLocaleString()} self-collision pairs`);
            $('readout').textContent = lines.join('\n');
        }
        if (reportAt && frames === reportAt) {
            const s = now.stats, p = clothGeom.attributes.position.array;
            beacon({ frames, scene: state.scene, fabric: state.fabric, solver: state.solver, particles: s[0], triangles: s[1], strain: s[3].toFixed(4), stepMs: player.ms.toFixed(2), drape: s[9].toFixed(3), lowest: p.reduce((m, v, i) => i % 3 === 1 ? Math.min(m, v) : m, 1e9).toFixed(3), finite: String(p.every(Number.isFinite)) });
        }
        requestAnimationFrame(frame);
    }
    requestAnimationFrame(frame);
}

main().catch(fail);
