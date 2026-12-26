// The landing page's live scene, drawn in a worker (web/landing/hero.js hands
// it the hero's canvas): the wasm's download and compile, the renderer's
// start and every frame stay off the page's thread, so scrolling, clicks and
// the page's own scripts never wait for them. A module worker; the page gives
// it the wasm's URL, which the site's staging content-hashes in hero.js.

import THREE, { initThreers } from '/web/threejs-shim.js';
import { serveRenderer } from '/web/worker-renderer.js';

serveRenderer(async ({ canvas, init, emit }) => {
    // how long each part of the start took, for the page's performance marks
    const steps = [];
    let t = performance.now();
    await initThreers({ module_or_path: init.wasm });
    steps.push(['wasm', performance.now() - t]);
    t = performance.now();
    const renderer = await THREE.WebGLRenderer.create(canvas, { antialias: true });
    steps.push(['renderer', performance.now() - t]);
    renderer.toneMapping = THREE.ACESFilmicToneMapping;

    t = performance.now();
    const scene = new THREE.Scene();
    scene.background = new THREE.Color(0x0b0e13); // the stage's colour in both themes (.hero-stage)
    const pmrem = new THREE.PMREMGenerator(renderer);
    // A 64² room: what the knot reflects looks the same as at the default 256²
    // (compared at 2× density), and builds in 38 ms rather than 339.
    scene.environment = pmrem.fromScene(new THREE.RoomEnvironment(), 0.04, 0.1, 100, { size: 64 }).texture;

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
    steps.push(['scene', performance.now() - t]);

    const camera = new THREE.PerspectiveCamera(40, 1, 0.1, 50);
    camera.position.set(0, 0.4, 5.2);
    camera.lookAt(0, 0, 0);

    // The page says when the hero is scrolled away or its tab hidden.
    let visible = true;
    let shown = false;
    const start = performance.now();
    return {
        renderer,
        camera,
        resize(w, h, dpr) {
            renderer.setPixelRatio(Math.min(dpr || 1, 2));
            renderer.setSize(w, h, false);
            camera.aspect = w / h;
            camera.updateProjectionMatrix();
        },
        frame() {
            if (!visible) return;
            const s = (performance.now() - start) / 1000;
            knot.rotation.set(s * 0.21, s * 0.33, 0);
            balls.forEach((b, i) => {
                const a = s * 0.6 + (i * Math.PI * 2) / 3;
                b.position.set(Math.cos(a) * 1.75, Math.sin(a * 1.3) * 0.5, Math.sin(a) * 1.75);
            });
            renderer.render(scene, camera);
            if (!shown) {
                shown = true;
                emit('shown', steps);
            }
        },
        handlers: {
            visible(v) { visible = v; },
        },
    };
});
