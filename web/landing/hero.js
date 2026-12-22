// The landing page's live scene: the threers wasm drawing in the hero, faded
// in over the grid of demo pictures once its first frame is up. The wasm is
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

export function startHero(box, builds = BUILDS) {
    if (!box || reduceMotion || slow || small) return;
    const canvas = box.querySelector('canvas');
    const idle = window.requestIdleCallback || ((f) => setTimeout(f, 1200));
    const seen = new IntersectionObserver((entries) => {
        if (!entries.some((e) => e.isIntersecting)) return;
        seen.disconnect();
        idle(() => run(box, canvas, builds).catch((e) => console.info('threers hero: staying on the pictures —', e)), { timeout: 4000 });
    });
    seen.observe(box);
}

async function load(builds) {
    let last;
    for (const { shim, wasm } of builds) {
        try {
            // Joined at run time so the staging's preload hints, which look
            // for the shim's name in a page, leave this page's first load alone.
            const mod = await import(shim.join('/'));
            await mod.initThreers({ module_or_path: wasm });
            return mod.default;
        } catch (e) {
            last = e;
        }
    }
    throw last;
}

async function run(box, canvas, builds) {
    const THREE = await load(builds);

    const w = () => Math.max(1, box.clientWidth), h = () => Math.max(1, box.clientHeight);
    const renderer = await THREE.WebGLRenderer.create(canvas, { antialias: true });
    renderer.setPixelRatio(Math.min(devicePixelRatio || 1, 2));
    renderer.setSize(w(), h(), false);
    renderer.toneMapping = THREE.ACESFilmicToneMapping;

    const scene = new THREE.Scene();
    scene.background = new THREE.Color(0x0b0e13); // the stage's colour in both themes (.hero-stage)
    const pmrem = new THREE.PMREMGenerator(renderer);
    scene.environment = pmrem.fromScene(new THREE.RoomEnvironment(), 0.04).texture;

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
        if (!shown) { shown = true; box.classList.add('live'); }
    };
    frame();
}
