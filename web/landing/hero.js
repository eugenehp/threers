// The landing page's live scene: the threers wasm drawing in the hero, faded
// in over the grid of demo pictures once its first frame is up. It draws in a
// worker (hero-worker.js) where the browser can hand one the canvas, and on
// the page otherwise. The wasm is
// 3–4 MB over the wire, so it loads only once the page is idle and the hero
// is on screen, and not at all for reduced motion, Save-Data, a slow
// connection, a phone or a narrow window; the pictures stay then.
// Once loaded, the wasm is in the cache for every demo, which use the same
// file. (A mini build would be ~1.6 MB against ~3.6 MB, but it drew nothing
// here in headless tests, with WebGPU validation errors the full build does
// not have; check it in a real browser before trying it again.)

const reduceMotion = matchMedia('(prefers-reduced-motion: reduce)').matches;
const conn = navigator.connection;
const slow = conn && (conn.saveData || /(^|-)2g|3g/.test(conn.effectiveType || ''));
// A phone or a narrow window has the scene below the pictures, in one column,
// where 3–4 MB of wasm compiling would only slow the page it is reading.
const small = !matchMedia('(min-width: 861px) and (hover: hover) and (pointer: fine)').matches;

const BUILDS = [
    { shim: ['/web', 'threejs-shim.js'], wasm: '/web/pkg/threers_bg.wasm' },
];

// The hero gives way to the visitor: its start is cut into steps with the
// page's turn between them, so a click or a key is answered within a step,
// not after the whole start; and once a link is pressed (or the page is being
// left) it stops starting at all — that work would only hold up leaving.
let leaving = false;
for (const type of ['pointerdown', 'keydown']) {
    addEventListener(type, (e) => {
        const link = e.target instanceof Element && e.target.closest('a[href]');
        if (link && (type === 'pointerdown' || e.key === 'Enter')) leaving = true;
    }, { capture: true, passive: true });
}
addEventListener('pagehide', () => { leaving = true; });
// Back from the back/forward cache: the visitor is here again.
addEventListener('pageshow', (e) => { if (e.persisted) leaving = false; });

class Left extends Error {}

/** The page's turn: input and painting go before the next step. */
function step(name, t0) {
    if (t0 !== undefined) performance.measure?.(`threers hero: ${name}`, { start: t0 });
    const turn = globalThis.scheduler?.yield
        ? scheduler.yield()
        : new Promise((r) => setTimeout(r, 0));
    return turn.then(() => {
        if (leaving) throw new Left();
        return performance.now();
    });
}

export function startHero(box, builds = BUILDS) {
    if (!box || reduceMotion || slow || small) return;
    // Prerendered (a link's hover asked for it): not until it is shown.
    if (document.prerendering) {
        document.addEventListener('prerenderingchange', () => startHero(box, builds), { once: true });
        return;
    }
    const canvas = box.querySelector('canvas');
    const idle = window.requestIdleCallback || ((f) => setTimeout(f, 1200));
    const go = () => {
        if (leaving) return;
        start(box, canvas, builds).catch((e) => {
            if (!(e instanceof Left)) console.info('threers hero: staying on the pictures —', e);
        });
    };
    const seen = new IntersectionObserver((entries) => {
        if (!entries.some((e) => e.isIntersecting)) return;
        seen.disconnect();
        // A worker takes nothing from the page's thread, so it starts at
        // once; on the page, once the page is idle. (Safari has no
        // requestIdleCallback: its stand-in timer held the start 1.2 s.)
        if (workerCapable(canvas)) go();
        else idle(go, { timeout: 4000 });
    });
    seen.observe(box);
}

/// In a worker where the browser can hand it the canvas (OffscreenCanvas):
/// the wasm, the renderer's start and the frames all stay off the page's
/// thread. Otherwise, or if the worker fails, on the page, in steps.
function workerCapable(canvas) {
    return typeof OffscreenCanvas !== 'undefined' && !!canvas?.transferControlToOffscreen && typeof Worker !== 'undefined';
}

async function start(box, canvas, builds) {
    if (workerCapable(canvas)) {
        const worker = new Worker(new URL('./hero-worker.js', import.meta.url), { type: 'module' });
        try {
            await runInWorker(box, canvas, builds, worker);
            return;
        } catch (e) {
            worker.terminate();
            if (leaving) throw new Left();
            console.info('threers hero: the worker failed, drawing on the page —', e);
            // the canvas belongs to the worker now: draw on a fresh one
            const fresh = canvas.cloneNode(false);
            canvas.replaceWith(fresh);
            canvas = fresh;
        }
    }
    await run(box, canvas, builds);
}

async function runInWorker(box, canvas, builds, worker) {
    const t0 = performance.now();
    const { startWorkerRenderer } = await import('/web/worker-renderer.js');
    const view = await startWorkerRenderer(canvas, null, { worker, init: { wasm: builds[0].wasm }, timeoutMs: 30000 });
    performance.measure?.('threers hero: worker ready', { start: t0 });
    view.on('error', (e) => console.info('threers hero:', e));
    // Pause while scrolled away or in a background tab.
    let onScreen = true;
    const tell = () => view.post('visible', [onScreen && !document.hidden]);
    new IntersectionObserver((e) => { onScreen = e.some((x) => x.isIntersecting); tell(); }).observe(box);
    document.addEventListener('visibilitychange', tell);
    const steps = await new Promise((resolve) => view.on('shown', resolve));
    const now = performance.now();
    for (const [name, ms] of steps) performance.measure?.(`threers hero: ${name} (in the worker)`, { end: now, duration: ms });
    performance.measure?.('threers hero: first frame', { start: 0 });
    box.classList.add('live');
}

async function load(builds) {
    let last;
    for (const { shim, wasm } of builds) {
        try {
            // Joined at run time so the staging's preload hints, which look
            // for the shim's name in a page, leave this page's first load alone.
            let t = performance.now();
            const mod = await import(shim.join('/'));
            t = await step('shim', t);
            await mod.initThreers({ module_or_path: wasm });
            await step('wasm', t);
            return mod.default;
        } catch (e) {
            if (e instanceof Left) throw e;
            last = e;
        }
    }
    throw last;
}

async function run(box, canvas, builds) {
    const THREE = await load(builds);

    const w = () => Math.max(1, box.clientWidth), h = () => Math.max(1, box.clientHeight);
    let t = performance.now();
    const renderer = await THREE.WebGLRenderer.create(canvas, { antialias: true });
    t = await step('renderer', t);
    renderer.setPixelRatio(Math.min(devicePixelRatio || 1, 2));
    renderer.setSize(w(), h(), false);
    renderer.toneMapping = THREE.ACESFilmicToneMapping;

    const scene = new THREE.Scene();
    scene.background = new THREE.Color(0x0b0e13); // the stage's colour in both themes (.hero-stage)
    const pmrem = new THREE.PMREMGenerator(renderer);
    // A 64² room: what the knot reflects looks the same as at the default
    // 256² (compared at 2× density), and it is built in 38 ms rather than
    // 339 — on the main thread, where 339 ms held up a click on a link.
    scene.environment = pmrem.fromScene(new THREE.RoomEnvironment(), 0.04, 0.1, 100, { size: 64 }).texture;
    t = await step('environment', t);

    const knot = new THREE.Mesh(
        new THREE.TorusKnotGeometry(0.8, 0.28, 220, 32),
        new THREE.MeshPhysicalMaterial({
            color: 0xff8844, roughness: 0.25, metalness: 0.1,
            clearcoat: 1, clearcoatRoughness: 0.08, iridescence: 0.6,
        }),
    );
    scene.add(knot);
    const balls = [];
    const colors = [0x58a6ff, 0x3fb950, 0xd2a8ff];
    for (let i = 0; i < 3; i++) {
        const ball = new THREE.Mesh(
            new THREE.IcosahedronGeometry(0.22, 5),
            new THREE.MeshPhysicalMaterial({ color: colors[i], roughness: 0.15, metalness: 0.0, clearcoat: 1 }),
        );
        scene.add(ball);
        balls.push(ball);
    }
    const key = new THREE.DirectionalLight(0xffffff, 2.2);
    key.position.set(3, 4, 5);
    scene.add(key);
    scene.add(new THREE.HemisphereLight(0xbfd8ff, 0x302018, 0.6));

    t = await step('scene', t);
    const camera = new THREE.PerspectiveCamera(40, w() / h(), 0.1, 50);
    camera.position.set(0, 0.4, 5.2);
    camera.lookAt(0, 0, 0);

    new ResizeObserver(() => {
        renderer.setSize(w(), h(), false);
        camera.aspect = w() / h();
        camera.updateProjectionMatrix();
    }).observe(box);

    // Pause while scrolled away or in a background tab.
    let visible = true;
    new IntersectionObserver((e) => { visible = e.some((x) => x.isIntersecting); }).observe(box);

    const clock = new THREE.Clock();
    let shown = false;
    const frame = () => {
        requestAnimationFrame(frame);
        if (!visible || document.hidden) return;
        const t = clock.getElapsedTime();
        knot.rotation.set(t * 0.21, t * 0.33, 0);
        balls.forEach((b, i) => {
            const a = t * 0.6 + (i * Math.PI * 2) / 3;
            b.position.set(Math.cos(a) * 1.75, Math.sin(a * 1.3) * 0.5, Math.sin(a) * 1.75);
        });
        renderer.render(scene, camera);
        if (!shown) {
            shown = true;
            performance.measure?.('threers hero: first frame', { start: t });
            box.classList.add('live');
        }
    };
    frame();
}
