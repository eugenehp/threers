// Hosts threers' node editor (`WebNodeEditor`, the Rust `NodeEditor`) on a
// 2D canvas: pointer, wheel and key events in, the editor painted when it
// asks, and the tree's result drawn in 3D through the shim whenever the tree
// changes. The tree persists in the page's storage; ⌘S downloads it.

import THREE, { initThreers } from '/web/threejs-shim.js';
import { WebNodeEditor } from '/web/pkg/threers.js';

// In a function rather than at the top level: top-level await is ES2022
// (Safari 15), above the floor web/scripts/check-web.mjs holds pages to.
async function main() {

  const STORE = 'threers.geometry-nodes-rust-editor.tree';
  const status = (t) => { document.getElementById('status').textContent = t; };

  await initThreers({ module_or_path: '/web/pkg/threers_bg.wasm' });
  if (!WebNodeEditor) {
    throw new Error('this wasm has no node editor: build it with UI=1 ./web/build.sh');
  }

  let editor;
  try { editor = new WebNodeEditor(localStorage.getItem(STORE) ?? undefined); }
  catch (_) { editor = new WebNodeEditor(undefined); }

  // The editor's canvas, in CSS pixels to it and device pixels underneath.
  const ed = document.getElementById('editor');
  const ctx = ed.getContext('2d');
  function sizeEditor() {
    const r = ed.getBoundingClientRect();
    const dpr = devicePixelRatio || 1;
    ed.width = Math.round(r.width * dpr);
    ed.height = Math.round(r.height * dpr);
    editor.resize(r.width, r.height);
  }
  const at = (e) => { const r = ed.getBoundingClientRect(); return [e.clientX - r.left, e.clientY - r.top]; };
  let lastDown = { t: 0, x: 0, y: 0 };
  ed.addEventListener('pointerdown', (e) => {
    ed.focus();
    ed.setPointerCapture(e.pointerId);
    const [x, y] = at(e);
    const double = e.timeStamp - lastDown.t < 350 && Math.hypot(x - lastDown.x, y - lastDown.y) < 8;
    lastDown = { t: e.timeStamp, x, y };
    editor.pointerDown(x, y, double ? 2 : 1, e.shiftKey, e.ctrlKey, e.altKey, e.metaKey);
    e.preventDefault();
  });
  ed.addEventListener('pointermove', (e) => { const [x, y] = at(e); editor.pointerMove(x, y); });
  ed.addEventListener('pointerup', (e) => { const [x, y] = at(e); editor.pointerUp(x, y); });
  ed.addEventListener('wheel', (e) => {
    const [x, y] = at(e);
    editor.wheel(e.deltaX, e.deltaY, x, y, e.ctrlKey, e.metaKey);
    e.preventDefault();
  }, { passive: false });
  ed.addEventListener('keydown', (e) => {
    if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 's') {
      const a = document.createElement('a');
      a.href = URL.createObjectURL(new Blob([editor.save()], { type: 'application/json' }));
      a.download = 'tree.json';
      a.click();
      e.preventDefault();
      return;
    }
    const text = e.key.length === 1 ? e.key : undefined;
    if (editor.key(e.key, text, e.shiftKey, e.ctrlKey, e.altKey, e.metaKey)) e.preventDefault();
  });

  // The 3D view.
  const canvas = document.getElementById('canvas');
  const r0 = canvas.getBoundingClientRect();
  canvas.width = Math.round(r0.width * Math.min(devicePixelRatio || 1, 2));
  canvas.height = Math.round(r0.height * Math.min(devicePixelRatio || 1, 2));
  const renderer = await THREE.WebGLRenderer.create(canvas, { antialias: true });
  renderer.setSize(canvas.width, canvas.height, false);
  const camera = new THREE.PerspectiveCamera(40, canvas.width / canvas.height, 0.05, 500);
  camera.position.set(7, 6, 7);
  camera.lookAt(0, 0.3, 0);
  const controls = new THREE.OrbitControls(camera, renderer.domElement);
  const scene = new THREE.Scene();
  scene.background = new THREE.Color(0x9fb3c8);
  scene.add(new THREE.HemisphereLight(0xdde8ff, 0x3a3328, 1.1));
  const sun = new THREE.DirectionalLight(0xfff2dc, 2.4);
  sun.position.set(-5, 8, 4);
  scene.add(sun);
  const material = new THREE.MeshStandardMaterial({ color: 0x8d9a6a, roughness: 0.85 });
  let mesh = null;

  function rebuild() {
    const tree = editor.save();
    localStorage.setItem(STORE, tree);
    let ms = 0;
    try {
      const t0 = performance.now();
      // The editor's own cached evaluation: its times, its failure outline.
      editor.evaluate();
      ms = performance.now() - t0;
      const g = new THREE.GeometryNodesGeometry(tree);
      if (mesh) { scene.remove(mesh); mesh.geometry.dispose?.(); }
      mesh = new THREE.Mesh(g, material);
      scene.add(mesh);
      status(`evaluated in ${ms.toFixed(1)} ms`);
    } catch (err) {
      status(String(err));
    }
  }

  sizeEditor();
  addEventListener('resize', sizeEditor);
  renderer.setAnimationLoop(() => {
    if (editor.takeChanged()) rebuild();
    if (editor.needsRedraw()) editor.paint(ctx, devicePixelRatio || 1);
    controls.update?.();
    renderer.render(scene, camera);
  });
}
main().catch((e) => {
  console.error(e);
  const el = document.getElementById('status');
  if (el) el.textContent = `failed: ${e?.message ?? e}`;
});
