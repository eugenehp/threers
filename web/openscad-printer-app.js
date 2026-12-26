// The page's script, run by web/demo-host.js in a worker where the browser
// can draw in one (with `window` and `document` standing in for the page's),
// and on the page otherwise.
import THREE, { initThreers, Vector3, Euler } from '/web/threejs-shim.js';
import { printer_scene } from '/web/pkg/threers.js';
import { initTheme } from '/web/viewer-theme.js';

// The module's work, as an exported promise rather than top-level await
// (which Safari 14 cannot parse); web/demo-host.js waits on `ready`.
export const ready = (async () => {
  const $ = (s) => document.querySelector(s);
  const canvas = $('#canvas'), errEl = $('#err');

  try {
    await initThreers({ module_or_path: '/web/pkg/threers_bg.wasm' });

    // Supersample the canvas (the browser WebGPU renderer has no MSAA): render at a
    // higher backing resolution and let the element downscale it -> smooth edges.
    function resize() {
      const cw = canvas.parentElement.clientWidth, ch = canvas.parentElement.clientHeight;
      const base = Math.min(devicePixelRatio || 1, 2), ss = 1, cap = 3400;
      let w = cw * base * ss, h = ch * base * ss;
      const k = Math.min(1, cap / Math.max(w, h));
      w = Math.max(1, Math.round(w * k)); h = Math.max(1, Math.round(h * k));
      canvas.width = w; canvas.height = h; return { w, h };
    }
    let { w, h } = resize();

    const renderer = await THREE.WebGLRenderer.create(canvas, { antialias: true });
    renderer._w?.setMsaa?.(4); // hardware 4× MSAA on the opaque pass
    renderer.setSize(w, h, false);
    const camera = new THREE.PerspectiveCamera(42, w / h, 1, 6000);
    const controls = new THREE.OrbitControls(camera, renderer.domElement);

    const matCache = new Map();
    function material(c) {
      const key = c.map((x) => Math.round(x * 255)).join(',');
      if (!matCache.has(key)) {
        const hex = (Math.round(c[0]*255) << 16) | (Math.round(c[1]*255) << 8) | Math.round(c[2]*255);
        matCache.set(key, new THREE.MeshStandardMaterial({ color: hex, roughness: 0.45, metalness: 0.25 }));
      }
      return matCache.get(key);
    }

    let scene, meshes = [], cents = [], center = [0, 0, 0], spinAngle = 0;
    let sceneBg = 0x0e1016;
    initTheme((_, bg) => { sceneBg = bg; if (scene) scene.background = new THREE.Color(bg); });

    function makeScene() {
      const s = new THREE.Scene();
      s.background = new THREE.Color(sceneBg);
      s.add(new THREE.AmbientLight(0xffffff, 0.5));
      const d1 = new THREE.DirectionalLight(0xffffff, 2.6); d1.position.set(-6, -9, 8); s.add(d1);
      const d2 = new THREE.DirectionalLight(0xffffff, 0.8); d2.position.set(7, 5, -4); s.add(d2);
      return s;
    }

    function params() {
      const z = +$('#z').value;
      const gantry = Math.min(+$('#gantry').value, z - 20);
      const bed = +$('#bed').value;
      return { bed, z, gantry, carriage: Math.min(+$('#carriage').value, bed), bedpos: +$('#bedpos').value };
    }

    function rebuild(reframe) {
      const p = params();
      $('#v-bed').textContent = `${p.bed} mm`;
      $('#v-z').textContent = `${p.z} mm`;
      $('#v-gantry').textContent = `${p.gantry} mm`;
      $('#v-carriage').textContent = `${p.carriage} mm`;
      $('#v-bedpos').textContent = `${p.bedpos} mm`;

      const ps = printer_scene(p.bed, p.bed, p.z, 20, p.gantry, p.carriage, p.bedpos);
      scene = makeScene();
      meshes = []; cents = [];
      let tris = 0, mn = [1e9, 1e9, 1e9], mx = [-1e9, -1e9, -1e9];
      for (let i = 0; i < ps.count; i++) {
        const pos = ps.positions(i), nrm = ps.normals(i), col = ps.color(i);
        tris += pos.length / 9;
        let sx = 0, sy = 0, sz = 0;
        for (let k = 0; k < pos.length; k += 3) {
          sx += pos[k]; sy += pos[k+1]; sz += pos[k+2];
          for (let a = 0; a < 3; a++) { mn[a] = Math.min(mn[a], pos[k+a]); mx[a] = Math.max(mx[a], pos[k+a]); }
        }
        const nv = pos.length / 3;
        const g = new THREE.BufferGeometry();
        g.setAttribute('position', new THREE.BufferAttribute(pos, 3));
        g.setAttribute('normal', new THREE.BufferAttribute(nrm, 3));
        const mesh = new THREE.Mesh(g, material(Array.from(col)));
        scene.add(mesh);
        if (mesh._handle) { meshes.push(mesh); cents.push([sx/nv, sy/nv, sz/nv]); }
      }
      center = [(mn[0]+mx[0])/2, (mn[1]+mx[1])/2, (mn[2]+mx[2])/2];
      const radius = Math.hypot(mx[0]-mn[0], mx[1]-mn[1], mx[2]-mn[2]) / 2;
      $('#stats').textContent = `${ps.count} parts · ${tris.toLocaleString()} triangles`;
      if (reframe) frame(radius);
      applyTransforms();
    }

    function frame(radius) {
      camera.up = new Vector3(0, 0, 1);
      const dist = radius * 2.1;
      camera.position.set(center[0] + dist*0.85, center[1] - dist*0.95, center[2] + dist*0.5);
      camera.lookAt(center[0], center[1], center[2]);
      controls?.resetFromCamera?.();
    }

    // Wire the controls.
    for (const id of ['bed', 'z', 'gantry', 'carriage', 'bedpos'])
      $('#' + id).addEventListener('input', () => rebuild(false));
    $('#reset').addEventListener('click', () => {
      // recompute a fresh bbox radius and re-frame
      rebuild(false);
      const p = params();
      frame(Math.hypot(p.bed + 60, p.bed + 90, p.z) / 2 * 1.1);
    });
    addEventListener('resize', () => { ({ w, h } = resize()); renderer.setSize(w, h, false);
      camera.aspect = w / h; camera.updateProjectionMatrix?.(); });

    const spin = $('#spin'), explode = $('#explode');
    // Compose spin (rotate about the assembly centre) with an exploded view
    // (translate each part outward from the centre by `factor`). Per-part pos =
    // Rz·(E − c) + c, where E is the explode offset and the geometry is baked at p.
    function applyTransforms() {
      if (!meshes.length) return;
      const f = (+explode.value) / 100 * 1.6;
      const ca = Math.cos(spinAngle), sa = Math.sin(spinAngle);
      for (let i = 0; i < meshes.length; i++) {
        const ct = cents[i];
        const ex = (ct[0] - center[0]) * f, ey = (ct[1] - center[1]) * f, ez = (ct[2] - center[2]) * f;
        const vx = ex - center[0], vy = ey - center[1], vz = ez - center[2];
        const px = ca * vx - sa * vy + center[0], py = sa * vx + ca * vy + center[1], pz = vz + center[2];
        meshes[i].position.set(px, py, pz);
        meshes[i].rotation.set(0, 0, spinAngle);
      }
    }
    explode.addEventListener('input', () => { $('#v-explode').textContent = explode.value + '%'; applyTransforms(); });
    function loop() {
      requestAnimationFrame(loop);
      if (spin.checked) { spinAngle = (spinAngle + 0.005) % (Math.PI * 2); applyTransforms(); }
      renderer.render(scene, camera);
    }

    rebuild(true);
    loop();
    void controls;
  } catch (e) {
    errEl.style.display = 'grid';
    errEl.innerHTML = 'Failed to start: ' + (e?.message || e) +
      '<br><br>Needs a WebGPU browser (Chrome/Edge 113+). Serve over http, not file://.';
    console.error(e);
  }
})();
