// The node editor's 3D view (web/geometry-nodes/editor.js is the editor):
// run by web/demo-host.js in a worker where the browser can draw in one, so
// building a geometry and drawing it never hold up dragging a node. The
// editor sends its graph with `view.call('show', graph)` and gets back what
// was built.

import THREE, { initThreers } from '/web/threejs-shim.js';
import { host } from '/web/demo-host.js';

const { document } = host;

// Started once the renderer is: an exported promise rather than top-level
// await, which Safari 14 cannot parse (web/demo-host.js waits on `ready`).
export const ready = (async () => {
    await initThreers({ module_or_path: '/web/pkg/threers_bg.wasm' });
    const canvas = document.getElementById('canvas');
    const size = () => {
        const r = canvas.parentElement.getBoundingClientRect();
        const k = Math.min(devicePixelRatio || 1, 2);
        return [Math.max(1, Math.round(r.width * k)), Math.max(1, Math.round(canvas.clientHeight * k))];
    };
    let [w, h] = size();
    canvas.width = w; canvas.height = h;
    const renderer = await THREE.WebGLRenderer.create(canvas, { antialias: true });
    renderer.setSize(w, h, false);
    const camera = new THREE.PerspectiveCamera(40, w / h, 0.01, 1000);
    camera.position.set(3, 2.4, 3.6);
    camera.lookAt(0, 0, 0);
    const controls = new THREE.OrbitControls(camera, renderer.domElement);
    const scene = new THREE.Scene();
    scene.background = new THREE.Color(0x14161c);
    scene.add(new THREE.HemisphereLight(0xc8d8ff, 0x2a241c, 1.1));
    const sun = new THREE.DirectionalLight(0xfff2e0, 2.4);
    sun.position.set(-4, 8, 5);
    scene.add(sun);
    const plain = new THREE.MeshStandardMaterial({ color: 0xd8dce4, roughness: 0.55 });
    const painted = new THREE.MeshStandardMaterial({ color: 0xffffff, roughness: 0.55, vertexColors: true });
    let mesh = null, framed = false;

    /** Build `graph` (the editor's JSON, or null for none) and show it:
     * `{ triangles, ms, error }`. */
    host.handle('show', (graph) => {
        if (!graph) {
            if (mesh) { scene.remove(mesh); mesh = null; }
            return { triangles: 0, ms: 0, error: null };
        }
        const t0 = performance.now();
        let g;
        try {
            g = new THREE.GeometryNodesGeometry(graph);
        } catch (err) {
            return { triangles: 0, ms: 0, error: String(err?.message ?? err) };
        }
        const ms = performance.now() - t0;
        if (mesh) { scene.remove(mesh); mesh.geometry.dispose?.(); }
        mesh = new THREE.Mesh(g, g.getAttribute('color') ? painted : plain);
        scene.add(mesh);
        const verts = g.getAttribute('position')?.count ?? 0;
        if (!framed && g.boundingSphere && g.boundingSphere.radius > 0) {
            framed = true;
            const c = g.boundingSphere.center, r = g.boundingSphere.radius;
            camera.position.set(c.x + r * 1.6, c.y + r * 1.2, c.z + r * 2.0);
            camera.lookAt(c.x, c.y, c.z);
            controls.target?.set?.(c.x, c.y, c.z);
            controls.update?.();
        }
        return { triangles: (verts / 3) | 0, ms, error: null };
    });

    new ResizeObserver(() => {
        [w, h] = size();
        canvas.width = w; canvas.height = h;
        renderer.setSize(w, h, false);
        camera.aspect = w / h;
        camera.updateProjectionMatrix();
    }).observe(canvas.parentElement);
    renderer.setAnimationLoop(() => { controls.update?.(); renderer.render(scene, camera); });
})();
