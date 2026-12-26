// Finger-jointed laser-cut box: solved in Rust (`WebFingerBox`, the module
// `threers::geometries::finger_box`), drawn by the wgpu renderer, its cut
// sheets shown and offered as SVG. Every setting lives in `state`, which the
// controls, the presets and the page's address all read and write.

import THREE, { initThreers } from '../threejs-shim.js';
import { WebFingerBox } from '../pkg/threers.js';
import { host } from '../demo-host.js';

// The page's DOM: the page itself, or a bridge to it when this runs in a
// worker (web/demo-host.js).
const { document, window } = host;

const $ = (id) => document.getElementById(id);
const statusEl = $('status');
const errEl = $('err');

// ----------------------------------------------------------- the settings

const DEFAULTS = {
    shape: 0, radius: 22, inside: 0, width: 160, depth: 110, height: 70,
    thickness: 4, finger: 12, kerf: 0.15, wood: 0,
    lid: 2, lidHeight: 24, clearance: 0.4,
    rows: 1, columns: 2, dividerHeight: 80, handles: 0, notch: 0,
    bedWidth: 0, bedHeight: 0, gap: 3, rotate: 1,
};

const PRESETS = [
    ['Keepsake box', { lid: 2, rows: 0, columns: 0 }],
    ['Desk tray', { lid: 0, width: 240, depth: 160, height: 45, rows: 0, columns: 2, notch: 1, handles: 1, dividerHeight: 70 }],
    ['Pencil box', { lid: 4, width: 210, depth: 70, height: 50, thickness: 3, finger: 10, rows: 0, columns: 0 }],
    ['Tea caddy', { shape: 1, radius: 25, lid: 3, width: 130, depth: 100, height: 110, thickness: 3, rows: 0, columns: 1, notch: 1 }],
    ['Organiser', { lid: 0, width: 300, depth: 200, height: 60, rows: 2, columns: 3, dividerHeight: 85, bedWidth: 600, bedHeight: 400 }],
    ['Rounded tin', { shape: 1, radius: 30, lid: 2, lidHeight: 30, width: 170, depth: 120, height: 80, thickness: 3, rows: 0, columns: 0 }],
];

const LIDS = [[0, 'Open'], [1, 'Closed'], [2, 'Lift-off'], [3, 'Inset'], [4, 'Sliding']];
/** The woods the hinge knows, filled in from the wasm once it is loaded. */
const MATERIALS = [{ name: 'birch plywood', strain: 0.02, density: 680 }];

/** The panel, section by section. `show` hides a control that does not apply. */
const SECTIONS = [
    ['Shape', true, [
        { seg: 'shape', options: [[0, 'Square corners'], [1, 'Rounded · living hinge']] },
        { id: 'radius', label: 'Corner radius', min: 6, max: 80, step: 1, unit: 'mm', show: (s) => s.shape === 1 },
        { readout: 'hinge', show: (s) => s.shape === 1 },
    ]],
    ['Size', true, [
        { id: 'width', label: 'Width', min: 40, max: 500, step: 1, unit: 'mm' },
        { id: 'depth', label: 'Depth', min: 40, max: 500, step: 1, unit: 'mm' },
        { id: 'height', label: 'Height', min: 20, max: 300, step: 1, unit: 'mm' },
        { check: 'inside', label: 'Sizes are the space inside' },
    ]],
    ['Top', true, [
        { seg: 'lid', options: LIDS, disabled: (v, s) => v === 4 && s.shape === 1 },
        { id: 'lidHeight', label: 'Lid height', min: 10, max: 80, step: 1, unit: 'mm', show: (s) => s.lid === 2 },
        { id: 'clearance', label: 'Play', min: 0, max: 2, step: 0.05, unit: 'mm', show: (s) => s.lid >= 2 },
    ]],
    ['Inside', false, [
        { id: 'rows', label: 'Across', min: 0, max: 6, step: 1 },
        { id: 'columns', label: 'Along', min: 0, max: 6, step: 1 },
        { id: 'dividerHeight', label: 'Height', min: 10, max: 100, step: 1, unit: '%', show: (s) => s.rows + s.columns > 0 },
        { check: 'handles', label: 'Handle slots in the sides' },
        { check: 'notch', label: 'Thumb notch in the front', show: (s) => s.lid === 0 || s.lid === 3 },
    ]],
    ['Material', false, [
        { id: 'thickness', label: 'Thickness', min: 1.5, max: 12, step: 0.5, unit: 'mm' },
        { id: 'finger', label: 'Finger', min: 4, max: 40, step: 0.5, unit: 'mm' },
        { id: 'kerf', label: 'Kerf', min: 0, max: 0.5, step: 0.01, unit: 'mm' },
        { select: 'wood', label: 'Wood', options: () => MATERIALS.map((m, i) => [i, m.name]) },
    ]],
    ['Laser bed', false, [
        { id: 'bedWidth', label: 'Bed width', min: 0, max: 1200, step: 10, unit: 'mm' },
        { id: 'bedHeight', label: 'Bed height', min: 0, max: 1200, step: 10, unit: 'mm' },
        { note: '0 × 0: everything on one sheet, as small as it packs.' },
        { id: 'gap', label: 'Gap', min: 0, max: 10, step: 0.5, unit: 'mm' },
        { check: 'rotate', label: 'Turn parts to pack tighter' },
    ]],
];

/** Settings from the page's address: only those that differ from the defaults are in it. */
function fromHash() {
    const s = { ...DEFAULTS };
    for (const [k, v] of new URLSearchParams(location.hash.slice(1))) {
        if (k in DEFAULTS && Number.isFinite(Number(v))) s[k] = Number(v);
    }
    return s;
}

function toHash(s) {
    const p = new URLSearchParams();
    for (const k of Object.keys(DEFAULTS)) if (s[k] !== DEFAULTS[k]) p.set(k, String(s[k]));
    const h = p.toString();
    history.replaceState(null, '', h ? `#${h}` : location.pathname + location.search);
}

let state = fromHash();

// -------------------------------------------------------------- the panel

const refreshers = [];

function buildPanel(onChange) {
    const panel = $('panel');
    const set = (k, v) => {
        state[k] = v;
        onChange();
    };
    for (const [title, open, items] of SECTIONS) {
        const det = document.createElement('details');
        det.open = open;
        det.innerHTML = `<summary>${title}</summary>`;
        for (const item of items) {
            let el;
            if (item.seg) {
                el = document.createElement('div');
                el.className = 'seg';
                const buttons = item.options.map(([v, label]) => {
                    const b = document.createElement('button');
                    b.type = 'button';
                    b.textContent = label;
                    b.addEventListener('click', () => set(item.seg, v));
                    el.appendChild(b);
                    return [v, b];
                });
                refreshers.push(() => {
                    for (const [v, b] of buttons) {
                        b.classList.toggle('on', state[item.seg] === v);
                        b.disabled = item.disabled?.(v, state) ?? false;
                    }
                });
            } else if (item.check) {
                el = document.createElement('label');
                el.className = 'check';
                const c = Object.assign(document.createElement('input'), { type: 'checkbox' });
                c.addEventListener('change', () => set(item.check, c.checked ? 1 : 0));
                el.append(c, item.label);
                refreshers.push(() => { c.checked = !!state[item.check]; });
            } else if (item.select) {
                el = document.createElement('label');
                el.className = 'row';
                const sel = document.createElement('select');
                sel.style.gridColumn = 'span 2';
                for (const [v, label] of item.options()) sel.add(new Option(label, String(v)));
                sel.addEventListener('change', () => set(item.select, Number(sel.value)));
                el.append(item.label, sel);
                refreshers.push(() => { sel.value = String(state[item.select]); });
            } else if (item.readout) {
                el = document.createElement('div');
                el.className = 'readout';
                el.id = `readout-${item.readout}`;
            } else if (item.note) {
                el = document.createElement('div');
                el.className = 'readout';
                el.textContent = item.note;
            } else {
                // A slider with the exact value beside it; either can be used.
                el = document.createElement('label');
                el.className = 'row';
                const range = Object.assign(document.createElement('input'), { type: 'range', min: item.min, max: item.max, step: item.step });
                const num = Object.assign(document.createElement('input'), { type: 'number', step: item.step, title: item.unit ?? '' });
                range.setAttribute('aria-label', item.label);
                num.setAttribute('aria-label', `${item.label}${item.unit ? `, ${item.unit}` : ''}`);
                range.addEventListener('input', () => set(item.id, Number(range.value)));
                num.addEventListener('change', () => {
                    const v = Number(num.value);
                    if (Number.isFinite(v)) set(item.id, v);
                });
                el.append(`${item.label}${item.unit === '%' ? ' %' : ''}`, range, num);
                refreshers.push(() => {
                    range.value = String(state[item.id]);
                    if (document.activeElement !== num) num.value = String(state[item.id]);
                });
            }
            if (item.show) refreshers.push(() => el.classList.toggle('hidden', !item.show(state)));
            det.appendChild(el);
        }
        panel.appendChild(det);
    }
    const warn = document.createElement('ul');
    warn.id = 'warnings';
    panel.appendChild(warn);
}

function refreshPanel() {
    for (const r of refreshers) r();
}

// --------------------------------------------------------------- the view

async function main() {
    await initThreers({ module_or_path: new URL('../pkg/threers_bg.wasm', import.meta.url) });
    MATERIALS.length = 0;
    for (const line of WebFingerBox.materials()) {
        const [name, strain, density] = line.split('=');
        MATERIALS.push({ name, strain: Number(strain), density: Number(density) });
    }

    const canvas = $('c');
    const renderer = await THREE.WebGLRenderer.create(canvas, { antialias: true });
    renderer.setSize(canvas.width, canvas.height, false);
    renderer.shadowMap.enabled = true;

    // Millimetres throughout.
    const scene = new THREE.Scene();
    scene.background = new THREE.Color(0x14161b);
    scene.add(new THREE.HemisphereLight(0xdfe8ff, 0x3a3027, 0.9));
    const sun = new THREE.DirectionalLight(0xfff3e0, 2.4);
    sun.position.set(260, 420, 180);
    sun.castShadow = true;
    sun.shadow.mapSize.set(2048, 2048);
    Object.assign(sun.shadow.camera, { left: -450, right: 450, top: 450, bottom: -450, near: 10, far: 1500 });
    scene.add(sun);
    const ground = new THREE.Mesh(
        new THREE.PlaneGeometry(5000, 5000),
        new THREE.MeshStandardMaterial({ color: 0x2b2e35, roughness: 0.95, metalness: 0 }),
    );
    ground.rotation.x = -Math.PI / 2;
    ground.receiveShadow = true;
    scene.add(ground);

    const camera = new THREE.PerspectiveCamera(30, canvas.width / canvas.height, 5, 8000);
    camera.position.set(330, 300, 420);
    const controls = new THREE.OrbitControls(camera, canvas);
    controls.target.set(0, 40, 0);
    controls.enableDamping = true;
    controls.update();

    // Plywood: the body, a darker lid, paler dividers, each in a tone per
    // facing (the last for bent strips) so fingers show where two boards
    // meet flush; the part found from the sheet in the accent blue.
    const wood = (rgb) => new THREE.MeshStandardMaterial({ color: new THREE.Color(...rgb), roughness: 0.7, metalness: 0 });
    const BASE = { body: [0.8, 0.64, 0.45], lid: [0.7, 0.5, 0.31], divider: [0.93, 0.86, 0.71] };
    const SHADE = [0.9, 1.0, 1.08, 0.96];
    const materials = Object.fromEntries(Object.entries(BASE).map(([g, rgb]) => [g, SHADE.map((k) => wood(rgb.map((c) => Math.min(1, c * k))))]));
    const hot = new THREE.MeshStandardMaterial({ color: 0x6ea8fe, roughness: 0.5, metalness: 0, emissive: 0x10264a });
    const edgeMaterial = new THREE.LineBasicMaterial({ color: 0x4a3420 });
    const hingeMaterial = new THREE.LineBasicMaterial({ color: 0x2a1a0c });

    const model = new THREE.Group();
    scene.add(model);
    const box = new WebFingerBox();
    let parts = [];
    let steps = [];
    let reach = 100;
    let sizeKey = '';
    let sheet = 0;

    function rebuild() {
        refreshPanel();
        toHash(state);
        for (const [k, v] of Object.entries(state)) {
            if (k !== 'wood') box.set(k, k === 'dividerHeight' ? v / 100 : v);
        }
        const material = MATERIALS[state.wood] ?? MATERIALS[0];
        box.set('shear', material.strain);
        box.set('density', material.density);
        box.solve();

        for (const child of [...model.children]) model.remove(child);
        parts = [];
        for (let i = 0; i < box.partCount(); i++) {
            const geometry = { _w: box.partGeometry(i) };
            const group = box.partGroup(i);
            const material = materials[group][box.partNormal(i)];
            const mesh = new THREE.Mesh(geometry, material);
            mesh.castShadow = true;
            mesh.receiveShadow = true;
            const holder = new THREE.Group();
            holder.add(mesh);
            holder.add(new THREE.LineSegments(new THREE.EdgesGeometry(geometry, 20), edgeMaterial));
            const edges = holder.children[1];
            const lines = box.partLines(i);
            const hinge = lines ? new THREE.LineSegments({ _w: lines }, hingeMaterial) : null;
            if (hinge) holder.add(hinge);
            model.add(holder);
            const bends = box.partNormal(i) === 3;
            parts.push({ i, holder, mesh, edges, hinge, material, group, bends, bent: 1, dir: box.partExplode(i), step: box.partStep(i), approach: box.partApproach(i) });
        }
        steps = [];
        for (let k = 0; k < box.stepCount(); k++) {
            steps.push({ motion: box.stepMotion(k), text: box.stepText(k), held: box.stepHeld(k) });
        }
        listSteps();
        $('bend-row').classList.toggle('hidden', !parts.some((p) => p.bends));
        const grams = box.mass();
        const c = box.centre();
        $('physics').textContent = `Weighs about ${grams >= 1000 ? `${(grams / 1000).toFixed(2)} kg` : `${Math.round(grams)} g`} in ${material.name}; `
            + `its centre of mass is ${Math.round(c[1])} mm above the floor.`;
        const [w, d, h] = box.size();
        reach = Math.max(w, d, h);
        place();

        // Frame the box again only when its size changes.
        const key = `${w}x${d}x${h}`;
        if (key !== sizeKey) {
            sizeKey = key;
            controls.target.set(0, h * 0.45, 0);
            controls.update();
        }

        sheet = Math.max(0, Math.min(sheet, box.sheetCount() - 1));
        drawSheets();
        $('warnings').replaceChildren(...box.warnings().map((t) => Object.assign(document.createElement('li'), { textContent: t })));
        hingeReadout();
        $('download-test').classList.toggle('hidden', state.shape !== 1);
        statusEl.textContent = `${parts.length} parts · ${w} × ${d} × ${h} mm outside`;
    }

    function hingeReadout() {
        const el = $('readout-hinge');
        const h = box.hingeInfo();
        if (!el || !h.length) return;
        const [lines, spacing, web, cut, bridge, twist, minR, holds] = h;
        el.innerHTML = `Each corner: <b>${lines}</b> lines ${spacing.toFixed(2)} mm apart,
            webs <b>${web.toFixed(2)}</b> mm wide, cuts ${cut.toFixed(1)} mm long with ${bridge.toFixed(1)} mm bridges,
            each web twisting up to ${twist.toFixed(1)}°.<br>
            <span class="${holds ? 'ok' : 'bad'}">${holds ? '✓ bends to this radius' : '⚠ too tight for this wood'}</span>
            · tightest ≈ ${minR.toFixed(0)} mm`;
    }

    // Assembly 0..1 runs through the steps in turn. A part lowered in falls
    // the last of the way under gravity and settles; one pushed or slid in
    // speeds up and slows down as a hand moves it; a strip bends round,
    // corner by corner. Explode pulls everything apart on top of that.
    const fall = (t) => {
        // Accelerating as it falls, then a small bounce on landing.
        if (t < 0.85) {
            const s = t / 0.85;
            return 1 - s * s;
        }
        return 0.03 * Math.sin(Math.PI * (t - 0.85) / 0.15);
    };
    const push = (t) => 1 - (t < 0.5 ? 4 * t ** 3 : 1 - (-2 * t + 2) ** 3 / 2);
    function place() {
        const e = Number($('explode').value);
        const a = Number($('assembly').value);
        const manual = Number($('bend').value);
        const pull = 0.45 * reach * e;
        const n = steps.length;
        const now = Math.min(n - 1, Math.floor(a * n));
        for (const p of parts) {
            const local = Math.min(1, Math.max(0, a * n - p.step));
            const motion = steps[p.step]?.motion ?? 'lower';
            let away = 0;
            if (motion === 'place' || motion === 'lower') away = 0.7 * reach * fall(local);
            else if (motion === 'push' || motion === 'slide') away = 0.7 * reach * push(local);
            if (p.bends) bendTo(p, Math.min(manual, motion === 'wrap' ? local : 1));
            // The lid lifts clear first, the dividers rise less than it.
            const f = p.group === 'lid' ? 1.6 : p.group === 'divider' ? 0.7 : 1;
            p.holder.visible = a >= 1 || local > 0;
            p.holder.position.set(
                p.dir[0] * pull * f + p.approach[0] * away,
                p.dir[1] * pull * f + p.approach[1] * away,
                p.dir[2] * pull * f + p.approach[2] * away,
            );
        }
        // The bottom drops when exploded: lift the lot so it stays on the ground.
        model.position.y = pull;
        for (const [k, li] of [...$('steps').children].entries()) {
            li.classList.toggle('now', a < 1 && k === now);
            li.classList.toggle('done', a < 1 && k < now);
        }
    }

    /** A bent part, bent only so far: its mesh again from the wasm. */
    function bendTo(p, f) {
        const target = Math.round(Math.min(1, Math.max(0, f)) * 400) / 400;
        if (target === p.bent) return;
        p.bent = target;
        p.mesh.geometry = { _w: box.partBentGeometry(p.i, target) };
        if (p.hinge) p.hinge.geometry = { _w: box.partBentLines(p.i, target) };
        // Its outline is drawn for the finished bend only.
        p.edges.visible = target >= 1;
    }

    function listSteps() {
        const ol = $('steps');
        ol.replaceChildren(...steps.map((st, k) => {
            const li = document.createElement('li');
            li.textContent = st.text;
            if (st.held) li.innerHTML += ' <span class="held" title="Nothing holds it up yet">✋</span>';
            li.addEventListener('click', () => {
                playing = false;
                updatePlay();
                $('assembly').value = String((k + 1) / steps.length);
                place();
            });
            return li;
        }));
    }

    function drawSheets() {
        const count = box.sheetCount();
        const tabs = $('sheet-tabs');
        tabs.replaceChildren();
        if (count > 1) {
            for (let i = 0; i < count; i++) {
                const b = document.createElement('button');
                b.type = 'button';
                b.textContent = `Sheet ${i + 1}`;
                b.classList.toggle('on', i === sheet);
                b.addEventListener('click', () => { sheet = i; drawSheets(); });
                tabs.appendChild(b);
            }
        }
        $('download-all').classList.toggle('hidden', count < 2);
        if (count === 0) return;
        const [w, h, used, oversize] = box.sheetInfo(sheet);
        $('sheet').innerHTML = box.sheetSvg(sheet, true);
        $('sheet-info').textContent = `${Math.round(w)} × ${Math.round(h)} mm · ${Math.round(used * 100)}% wood`
            + (count > 1 ? ` · ${count} sheets` : '') + (oversize ? ' · larger than the bed' : '');
    }
    // The parts on the sheet light up their mesh: listened to on the sheet,
    // which outlives the markup redrawn into it (and which a worker cannot
    // query: web/demo-host.js).
    const partOf = (e) => (/^part-(\d+)$/.exec(e.target?.id ?? '') ?? [])[1];
    $('sheet').addEventListener('pointerover', (e) => { const i = partOf(e); if (i !== undefined) highlight(Number(i), true); });
    $('sheet').addEventListener('pointerout', (e) => { const i = partOf(e); if (i !== undefined) highlight(Number(i), false); });

    function highlight(i, on) {
        const p = parts[i];
        if (!p) return;
        p.mesh.material = on ? hot : p.material;
        statusEl.textContent = on ? box.partName(i) : `${parts.length} parts`;
    }

    const save = (text, name) => host.download(new Blob([text], { type: 'image/svg+xml' }), name);
    const base = () => `box-${state.width}x${state.depth}x${state.height}-t${state.thickness}`;
    $('download').addEventListener('click', () => save(box.sheetSvg(sheet, false), `${base()}-sheet${sheet + 1}.svg`));
    $('download-all').addEventListener('click', () => {
        for (let i = 0; i < box.sheetCount(); i++) setTimeout(() => save(box.sheetSvg(i, false), `${base()}-sheet${i + 1}.svg`), i * 300);
    });
    $('download-test').addEventListener('click', () => save(box.hingeTestSvg(), `hinge-test-R${state.radius}-t${state.thickness}.svg`));
    $('share').addEventListener('click', async () => {
        toHash(state);
        try {
            await host.copyText(location.href);
            $('share').textContent = 'Copied';
        } catch {
            $('share').textContent = 'Link is in the address bar';
        }
        setTimeout(() => { $('share').textContent = 'Copy link'; }, 1500);
    });

    // Changes rebuild at most once a frame.
    let dirty = true;
    let playing = false;
    let last = 0;
    const playEl = $('play');
    const assemblyEl = $('assembly');
    const updatePlay = () => { playEl.textContent = playing ? '❚❚ Pause' : '▶ Assemble'; };
    const play = (restart) => {
        if (restart || Number(assemblyEl.value) >= 1) assemblyEl.value = '0';
        playing = true;
        last = performance.now();
        updatePlay();
    };

    for (const [name, p] of PRESETS) {
        const b = document.createElement('button');
        b.type = 'button';
        b.textContent = name;
        b.addEventListener('click', () => {
            state = { ...DEFAULTS, ...p };
            dirty = true;
            play(true);
        });
        $('presets').appendChild(b);
    }
    buildPanel(() => { dirty = true; });
    $('explode').addEventListener('input', place);
    $('bend').addEventListener('input', place);
    assemblyEl.addEventListener('input', () => { playing = false; updatePlay(); place(); });
    playEl.addEventListener('click', () => {
        if (playing) {
            playing = false;
            updatePlay();
        } else {
            play(false);
        }
    });
    window.addEventListener('keydown', (ev) => {
        if (ev.code === 'Space' && ev.target === document.body) {
            ev.preventDefault();
            playEl.click();
        }
    });
    window.addEventListener('hashchange', () => { state = fromHash(); dirty = true; });

    function frame(now) {
        if (dirty) {
            dirty = false;
            try {
                rebuild();
                errEl.textContent = '';
            } catch (e) {
                errEl.textContent = e && e.stack ? e.stack : String(e);
            }
        }
        if (playing) {
            // About two thirds of a second a step.
            const v = Math.min(1, Number(assemblyEl.value) + (now - last) / (700 * Math.max(1, steps.length)));
            assemblyEl.value = String(v);
            if (v >= 1) {
                playing = false;
                updatePlay();
            }
            place();
        }
        last = now;
        controls.update();
        renderer.render(scene, camera);
        requestAnimationFrame(frame);
    }
    requestAnimationFrame(frame);
    // Open on the box going together.
    play(true);
}

main().catch((e) => {
    errEl.textContent = e && e.stack ? e.stack : String(e);
    statusEl.textContent = 'failed';
});
