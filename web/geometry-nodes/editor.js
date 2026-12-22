// A node editor for threers geometry node trees: nodes from the catalogue
// (catalog.json, made from docs/geometry_nodes.md), wired by dragging, the
// tree evaluated in wasm on every change and drawn beside it. What it edits
// is the tree's JSON, the same NodeTree::from_json reads, so a tree saved
// here loads in Rust and in `THREE.GeometryNodesGeometry`.

import THREE, { initThreers } from '/web/threejs-shim.js';

const $ = (s) => document.querySelector(s);
const graph = $('#graph'), world = $('#world'), wires = $('#wires');
const statusEl = $('#status'), jsonEl = $('#json'), palette = $('#palette');
const STORE = 'threers.geometry-nodes-editor.tree';

const EXAMPLES = {
  'VEX spiral of blocks': {
    nodes: [
      { id: 'spiral', type: 'DetailWrangle', x: 40, y: 40, inputs: { Count: 90,
        Snippet: 'int pts[];\nfor (int i = 0; i < chi("Count"); i++) {\n    float a = i * 0.21;\n    float r = 0.2 + i * 0.006;\n    append(pts, addpoint(0, set(cos(a) * r, i * 0.017, sin(a) * r)));\n}\naddprim(0, "polyline", pts);' } },
      { id: 'look', type: 'PointWrangle', x: 380, y: 40, inputs: { Geometry: { node: 'spiral' },
        Snippet: 'float t = @ptnum / float(@numpt - 1);\n@pscale = fit(t, 0, 1, 0.6, 1.5);\np@orient = quaternion(atan2(@P.x, @P.z), {0, 1, 0});\n@Cd = lerp({0.95, 0.45, 0.2}, {0.25, 0.5, 0.95}, t);' } },
      { id: 'block', type: 'MeshCube', x: 380, y: 400, inputs: { Size: [0.16, 0.05, 0.07] } },
      { id: 'copies', type: 'CopyToPoints', x: 720, y: 120, inputs: { Geometry: { node: 'block' }, Points: { node: 'look' } } },
    ],
    output: { node: 'copies' },
  },
  'Scattered rocks': {
    nodes: [
      { id: 'grid', type: 'MeshGrid', x: 40, y: 40, inputs: { 'Size X': 3, 'Size Y': 3, 'Vertices X': 40, 'Vertices Y': 40 } },
      { id: 'hills', type: 'PointWrangle', x: 330, y: 40, inputs: { Geometry: { node: 'grid' },
        Snippet: '@P.y = noise(@P * 1.5) * 0.6;\n@group_high = @P.y > 0.3;\n@Cd = @group_high ? set(0.8, 0.8, 0.75) : set(0.35, 0.55, 0.3);' } },
      { id: 'pts', type: 'DistributePointsOnFaces', x: 330, y: 300, inputs: { Mesh: { node: 'hills' }, Density: 25, Selection: 'high', Seed: 3 } },
      { id: 'rock', type: 'IcoSphere', x: 40, y: 330, inputs: { Radius: 0.04, Subdivisions: 1 } },
      { id: 'inst', type: 'InstanceOnPoints', x: 640, y: 280, inputs: { Points: { node: 'pts' }, Instance: { node: 'rock' } } },
      { id: 'all', type: 'JoinGeometry', x: 900, y: 120, inputs: { Geometry: [{ node: 'hills' }, { node: 'inst' }] } },
    ],
    output: { node: 'all' },
  },
  'Lumpy ball': {
    nodes: [
      { id: 'ball', type: 'IcoSphere', x: 40, y: 40, inputs: { Radius: 1, Subdivisions: 4 } },
      { id: 'n', type: 'Normal', x: 40, y: 220 },
      { id: 'noise', type: 'NoiseTexture', x: 40, y: 320, inputs: { Scale: 2 } },
      { id: 'off', type: 'VectorMath', x: 320, y: 220, inputs: { Operation: 'Scale', A: { node: 'n' }, Scale: { node: 'noise' } } },
      { id: 'lumpy', type: 'SetPosition', x: 600, y: 60, inputs: { Geometry: { node: 'ball' }, Offset: { node: 'off' } } },
    ],
    output: { node: 'lumpy' },
  },
};

let catalog = [];
let byType = new Map();
// The tree being edited: nodes keep the JSON's shape plus x, y and any
// extra input names given beyond the catalogue's.
let tree = { nodes: [], output: null };
let view = { x: 0, y: 0, k: 1 };
let selected = null;

// ---------- catalogue ----------

function spec(type) {
  return byType.get(type) || { type, group: '?', inputs: [], outputs: ['Geometry'] };
}

function inputsOf(node) {
  const known = spec(node.type).inputs.map((i) => i.name);
  const extra = Object.keys(node.inputs || {}).filter((k) => !known.includes(k));
  return [...spec(node.type).inputs, ...extra.map((name) => ({ name, kind: 'value', extra: true }))];
}

// ---------- values ----------

const isLink = (v) => v && typeof v === 'object' && !Array.isArray(v) && 'node' in v;
const isLinks = (v) => Array.isArray(v) && v.length > 0 && v.every(isLink);

/** What an input box's text means: a number, a vector, a boolean, or a word. */
function parseValue(text) {
  const t = text.trim();
  if (t === '') return undefined;
  try {
    const v = JSON.parse(t);
    if (typeof v === 'number' || typeof v === 'boolean' || Array.isArray(v)) return v;
  } catch (_) { /* a word */ }
  if (/^-?[\d.]+(\s*[, ]\s*-?[\d.]+){2,3}$/.test(t)) return t.split(/[\s,]+/).map(Number);
  return t;
}

const showValue = (v) => (v === undefined ? '' : typeof v === 'string' ? v : JSON.stringify(v));

// ---------- the tree as JSON ----------

function toJSON() {
  const nodes = tree.nodes.map((n) => {
    const out = { id: n.id, type: n.type };
    const inputs = {};
    for (const [k, v] of Object.entries(n.inputs || {})) if (v !== undefined && !(Array.isArray(v) && v.length === 0)) inputs[k] = v;
    if (Object.keys(inputs).length) out.inputs = inputs;
    return out;
  });
  const t = { nodes, output: tree.output };
  if (tree.inputs) t.inputs = tree.inputs;
  if (tree.groups) t.groups = tree.groups;
  if (tree.outputs) t.outputs = tree.outputs;
  // Where each node sits, outside the tree proper: from_json ignores it.
  t.editor = Object.fromEntries(tree.nodes.map((n) => [n.id, [Math.round(n.x), Math.round(n.y)]]));
  return t;
}

function load(json) {
  const t = typeof json === 'string' ? JSON.parse(json) : structuredClone(json);
  const pos = t.editor || {};
  tree = { nodes: [], output: t.output || null, inputs: t.inputs, groups: t.groups, outputs: t.outputs };
  (t.nodes || []).forEach((n, i) => {
    const p = pos[n.id] || [n.x ?? 40 + (i % 4) * 300, n.y ?? 40 + Math.floor(i / 4) * 260];
    tree.nodes.push({ id: n.id, type: n.type, x: p[0], y: p[1], inputs: { ...(n.inputs || {}) } });
  });
  selected = null;
  render();
  fit();
  changed();
}

// ---------- drawing ----------

function render() {
  world.querySelectorAll('.node').forEach((e) => e.remove());
  for (const n of tree.nodes) world.appendChild(nodeElement(n));
  drawWires();
}

function nodeElement(n) {
  const s = spec(n.type);
  const el = document.createElement('div');
  el.className = 'node' + (n === selected ? ' selected' : '') + (tree.output?.node === n.id ? ' output' : '');
  el.style.left = n.x + 'px';
  el.style.top = n.y + 'px';
  el.dataset.id = n.id;
  const head = document.createElement('header');
  head.innerHTML = `<span></span><span class="id"></span><span class="sp"></span>`;
  head.children[0].textContent = n.type;
  head.children[1].textContent = n.id;
  const star = button('★', 'make this the tree\'s output', () => { tree.output = { node: n.id }; render(); changed(); });
  const del = button('✕', 'delete', () => removeNode(n));
  head.append(star, del);
  el.appendChild(head);
  dragNode(head, n, el);

  for (const out of s.outputs) {
    const row = document.createElement('div');
    row.className = 'sock out';
    row.innerHTML = '<label></label><span class="dot"></span>';
    row.querySelector('label').textContent = out;
    const dot = row.querySelector('.dot');
    dot.dataset.node = n.id;
    dot.dataset.out = out;
    if (/^(Geometry|Mesh|Curve|Points|Instances|Volume|Grid|Image|Particles|Convex Hull|Top|Side)$/.test(out)) dot.classList.add('geometry');
    dot.addEventListener('pointerdown', (e) => startWire(e, n, out));
    el.appendChild(row);
  }
  for (const inp of inputsOf(n)) el.appendChild(inputRow(n, inp));
  const add = button('+ input', 'add an input by name: a parameter for ch(), or one the catalogue misses', () => {
    const name = prompt('Input name');
    if (name && !(name in n.inputs)) { n.inputs[name] = undefined; render(); }
  });
  add.className = 'add-input';
  el.appendChild(add);
  el.addEventListener('pointerdown', () => { if (selected !== n) { selected = n; highlight(); } });
  return el;
}

function button(text, title, onClick) {
  const b = document.createElement('button');
  b.textContent = text;
  b.title = title;
  b.addEventListener('pointerdown', (e) => e.stopPropagation());
  b.addEventListener('click', (e) => { e.stopPropagation(); onClick(); });
  return b;
}

function inputRow(n, inp) {
  const v = n.inputs[inp.name];
  const linked = isLink(v) || isLinks(v);
  const row = document.createElement('div');
  row.className = 'sock in' + (inp.kind === 'code' && !linked ? ' code' : '');
  const dot = document.createElement('span');
  dot.className = 'dot' + (inp.kind === 'geometry' ? ' geometry' : '') + (linked ? ' linked' : '');
  dot.dataset.node = n.id;
  dot.dataset.in = inp.name;
  dot.title = linked ? 'linked: click to cut' : 'drop a wire here';
  dot.addEventListener('click', () => { if (linked) { delete n.inputs[inp.name]; render(); changed(); } });
  const label = document.createElement('label');
  label.textContent = inp.name;
  row.append(dot, label);
  if (linked) {
    const what = document.createElement('label');
    what.textContent = '← ' + (isLink(v) ? [v] : v).map((l) => l.node + (l.socket ? '.' + l.socket : '')).join(', ');
    row.appendChild(what);
  } else if (inp.kind === 'code') {
    const ta = document.createElement('textarea');
    ta.spellcheck = false;
    ta.value = showValue(v);
    ta.addEventListener('pointerdown', (e) => e.stopPropagation());
    ta.addEventListener('input', () => { n.inputs[inp.name] = ta.value || undefined; changed(); });
    row.appendChild(ta);
  } else if (inp.choices) {
    const sel = document.createElement('select');
    sel.innerHTML = '<option value="">default</option>' + inp.choices.map((c) => `<option>${c}</option>`).join('');
    sel.value = typeof v === 'string' ? v : '';
    sel.addEventListener('pointerdown', (e) => e.stopPropagation());
    sel.addEventListener('change', () => { n.inputs[inp.name] = sel.value || undefined; changed(); });
    row.appendChild(sel);
  } else if (inp.kind !== 'geometry') {
    const box = document.createElement('input');
    box.value = showValue(v);
    box.placeholder = 'default';
    box.title = 'a number, a vector [x, y, z], true/false, or a word (a choice, a group pattern)';
    box.addEventListener('pointerdown', (e) => e.stopPropagation());
    box.addEventListener('input', () => { n.inputs[inp.name] = parseValue(box.value); changed(); });
    row.appendChild(box);
  }
  return row;
}

function highlight() {
  world.querySelectorAll('.node').forEach((e) => e.classList.toggle('selected', selected?.id === e.dataset.id));
}

function dotCenter(sel) {
  const d = world.querySelector(sel);
  if (!d) return null;
  const r = d.getBoundingClientRect(), w = world.getBoundingClientRect();
  return [(r.left + r.width / 2 - w.left) / view.k, (r.top + r.height / 2 - w.top) / view.k];
}

const curve = (a, b) => {
  const dx = Math.max(40, Math.abs(b[0] - a[0]) * 0.5);
  return `M${a[0]},${a[1]} C${a[0] + dx},${a[1]} ${b[0] - dx},${b[1]} ${b[0]},${b[1]}`;
};

function drawWires(drag) {
  wires.innerHTML = '';
  for (const n of tree.nodes) {
    for (const [name, v] of Object.entries(n.inputs || {})) {
      const links = isLink(v) ? [v] : isLinks(v) ? v : [];
      for (const l of links) {
        const from = spec(tree.nodes.find((m) => m.id === l.node)?.type || '').outputs;
        const out = l.socket || from[0];
        const a = dotCenter(`.dot[data-node="${CSS.escape(l.node)}"][data-out="${CSS.escape(out)}"]`);
        const b = dotCenter(`.dot[data-node="${CSS.escape(n.id)}"][data-in="${CSS.escape(name)}"]`);
        if (!a || !b) continue;
        const p = document.createElementNS('http://www.w3.org/2000/svg', 'path');
        p.setAttribute('d', curve(a, b));
        p.addEventListener('click', () => { unlink(n, name, l); });
        p.appendChild(document.createElementNS('http://www.w3.org/2000/svg', 'title')).textContent = 'click to cut';
        wires.appendChild(p);
      }
    }
  }
  if (drag) {
    const p = document.createElementNS('http://www.w3.org/2000/svg', 'path');
    p.setAttribute('d', curve(drag[0], drag[1]));
    p.setAttribute('class', 'drag');
    wires.appendChild(p);
  }
}

// ---------- editing ----------

function unlink(n, name, l) {
  const v = n.inputs[name];
  if (isLinks(v) && v.length > 1) n.inputs[name] = v.filter((x) => x !== l);
  else delete n.inputs[name];
  render();
  changed();
}

function removeNode(n) {
  tree.nodes = tree.nodes.filter((m) => m !== n);
  for (const m of tree.nodes) {
    for (const [k, v] of Object.entries(m.inputs)) {
      if (isLink(v) && v.node === n.id) delete m.inputs[k];
      else if (isLinks(v)) { m.inputs[k] = v.filter((l) => l.node !== n.id); if (!m.inputs[k].length) delete m.inputs[k]; }
    }
  }
  if (tree.output?.node === n.id) tree.output = null;
  if (selected === n) selected = null;
  render();
  changed();
}

function addNode(type, x, y) {
  let k = 1;
  const base = type.replace(/[A-Z]/g, (c, i) => (i ? '_' : '') + c.toLowerCase());
  while (tree.nodes.some((n) => n.id === `${base}${k}`)) k++;
  const n = { id: `${base}${k}`, type, x, y, inputs: {} };
  tree.nodes.push(n);
  if (!tree.output) tree.output = { node: n.id };
  selected = n;
  render();
  changed();
  return n;
}

function dragNode(handle, n, el) {
  handle.addEventListener('pointerdown', (e) => {
    if (e.button !== 0) return;
    e.stopPropagation();
    const start = [e.clientX, e.clientY, n.x, n.y];
    handle.setPointerCapture(e.pointerId);
    const move = (ev) => {
      n.x = start[2] + (ev.clientX - start[0]) / view.k;
      n.y = start[3] + (ev.clientY - start[1]) / view.k;
      el.style.left = n.x + 'px';
      el.style.top = n.y + 'px';
      drawWires();
    };
    const up = () => { handle.removeEventListener('pointermove', move); handle.removeEventListener('pointerup', up); save(); };
    handle.addEventListener('pointermove', move);
    handle.addEventListener('pointerup', up);
  });
}

function toWorld(e) {
  const r = world.getBoundingClientRect();
  return [(e.clientX - r.left) / view.k, (e.clientY - r.top) / view.k];
}

function startWire(e, from, out) {
  e.stopPropagation();
  e.preventDefault();
  const a = dotCenter(`.dot[data-node="${CSS.escape(from.id)}"][data-out="${CSS.escape(out)}"]`);
  const move = (ev) => drawWires([a, toWorld(ev)]);
  const up = (ev) => {
    window.removeEventListener('pointermove', move);
    window.removeEventListener('pointerup', up);
    const target = document.elementFromPoint(ev.clientX, ev.clientY)?.closest('.sock.in');
    const dot = target?.querySelector('.dot');
    if (dot && dot.dataset.node !== from.id) {
      const n = tree.nodes.find((m) => m.id === dot.dataset.node);
      const link = { node: from.id };
      if (out !== spec(from.type).outputs[0]) link.socket = out;
      const old = n.inputs[dot.dataset.in];
      // Join Geometry's input takes several links; the rest take one.
      if (n.type === 'JoinGeometry' && dot.dataset.in === 'Geometry' && (isLink(old) || isLinks(old))) {
        n.inputs.Geometry = [...(isLink(old) ? [old] : old), link];
      } else {
        n.inputs[dot.dataset.in] = link;
      }
      render();
      changed();
    } else drawWires();
  };
  window.addEventListener('pointermove', move);
  window.addEventListener('pointerup', up);
}

// ---------- pan, zoom ----------

function applyView() {
  world.style.transform = `translate(${view.x}px, ${view.y}px) scale(${view.k})`;
}

graph.addEventListener('pointerdown', (e) => {
  if (e.target !== graph && e.target !== world && e.target !== wires) return;
  if (e.button === 2) return;
  palette.style.display = 'none';
  selected = null;
  highlight();
  const start = [e.clientX, e.clientY, view.x, view.y];
  graph.classList.add('panning');
  graph.setPointerCapture(e.pointerId);
  const move = (ev) => { view.x = start[2] + ev.clientX - start[0]; view.y = start[3] + ev.clientY - start[1]; applyView(); };
  const up = () => { graph.classList.remove('panning'); graph.removeEventListener('pointermove', move); graph.removeEventListener('pointerup', up); };
  graph.addEventListener('pointermove', move);
  graph.addEventListener('pointerup', up);
});

graph.addEventListener('wheel', (e) => {
  e.preventDefault();
  const r = graph.getBoundingClientRect();
  const [mx, my] = [e.clientX - r.left, e.clientY - r.top];
  const k = Math.min(2, Math.max(0.25, view.k * Math.exp(-e.deltaY * 0.0015)));
  view.x = mx - (mx - view.x) * (k / view.k);
  view.y = my - (my - view.y) * (k / view.k);
  view.k = k;
  applyView();
}, { passive: false });

function fit() {
  if (!tree.nodes.length) { view = { x: 0, y: 0, k: 1 }; applyView(); return; }
  const xs = tree.nodes.map((n) => n.x), ys = tree.nodes.map((n) => n.y);
  const [x0, y0, x1, y1] = [Math.min(...xs), Math.min(...ys), Math.max(...xs) + 300, Math.max(...ys) + 300];
  const r = graph.getBoundingClientRect();
  view.k = Math.min(1, Math.max(0.25, Math.min(r.width / (x1 - x0 + 40), r.height / (y1 - y0 + 40))));
  view.x = -x0 * view.k + 20;
  view.y = -y0 * view.k + 20;
  applyView();
  requestAnimationFrame(() => drawWires());
}

// ---------- the palette ----------

let paletteAt = [60, 60];

function openPalette(clientX, clientY) {
  const r = graph.getBoundingClientRect();
  palette.style.left = Math.min(clientX - r.left, r.width - 310) + 'px';
  palette.style.top = Math.min(clientY - r.top, r.height - 370) + 'px';
  paletteAt = [(clientX - r.left - view.x) / view.k, (clientY - r.top - view.y) / view.k];
  palette.style.display = 'flex';
  $('#search').value = '';
  fillPalette('');
  $('#search').focus();
}

function fillPalette(q) {
  const words = q.toLowerCase().split(/\s+/).filter(Boolean);
  const hits = catalog.filter((c) => words.every((w) => (c.type + ' ' + c.group).toLowerCase().includes(w))).slice(0, 80);
  $('#list').innerHTML = '';
  hits.forEach((c, i) => {
    const li = document.createElement('li');
    li.innerHTML = '<span></span><small></small>';
    li.children[0].textContent = c.type;
    li.children[1].textContent = c.group;
    if (i === 0) li.classList.add('on');
    li.addEventListener('click', () => { palette.style.display = 'none'; addNode(c.type, ...paletteAt); });
    $('#list').appendChild(li);
  });
}

$('#search').addEventListener('input', (e) => fillPalette(e.target.value));
$('#search').addEventListener('keydown', (e) => {
  const items = [...$('#list').children];
  let k = items.findIndex((li) => li.classList.contains('on'));
  if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
    e.preventDefault();
    items[k]?.classList.remove('on');
    k = Math.max(0, Math.min(items.length - 1, k + (e.key === 'ArrowDown' ? 1 : -1)));
    items[k]?.classList.add('on');
    items[k]?.scrollIntoView({ block: 'nearest' });
  } else if (e.key === 'Enter') {
    items[k]?.click();
  } else if (e.key === 'Escape') {
    palette.style.display = 'none';
  }
});
graph.addEventListener('contextmenu', (e) => { e.preventDefault(); openPalette(e.clientX, e.clientY); });
$('#add').addEventListener('click', () => { const r = graph.getBoundingClientRect(); openPalette(r.left + 60, r.top + 60); });

window.addEventListener('keydown', (e) => {
  const typing = /INPUT|TEXTAREA|SELECT/.test(document.activeElement?.tagName);
  if (e.key === 'A' && e.shiftKey && !typing) { e.preventDefault(); const r = graph.getBoundingClientRect(); openPalette(r.left + r.width / 3, r.top + r.height / 3); }
  if ((e.key === 'Delete' || e.key === 'Backspace') && selected && !typing) removeNode(selected);
  if (e.key === 'Enter' && (e.metaKey || e.ctrlKey) && document.activeElement === jsonEl) {
    try { load(jsonEl.value); } catch (err) { setStatus('JSON: ' + err.message, true); }
  }
});

// ---------- files ----------

$('#new').addEventListener('click', () => load({ nodes: [], output: null }));
$('#save').addEventListener('click', () => {
  const blob = new Blob([JSON.stringify(toJSON(), null, 2)], { type: 'application/json' });
  const a = document.createElement('a');
  a.href = URL.createObjectURL(blob);
  a.download = 'geometry-nodes.json';
  a.click();
  URL.revokeObjectURL(a.href);
});
$('#open').addEventListener('click', () => $('#file').click());
$('#file').addEventListener('change', async (e) => {
  const f = e.target.files[0];
  if (f) { try { load(await f.text()); } catch (err) { setStatus('could not read ' + f.name + ': ' + err.message, true); } }
  e.target.value = '';
});
$('#fit').addEventListener('click', fit);
for (const name of Object.keys(EXAMPLES)) $('#examples').add(new Option(name, name));
$('#examples').addEventListener('change', (e) => { if (e.target.value) load(EXAMPLES[e.target.value]); e.target.value = ''; });

function save() {
  const j = JSON.stringify(toJSON(), null, 1);
  jsonEl.value = j;
  try { localStorage.setItem(STORE, j); } catch (_) { /* private mode */ }
}

function setStatus(text, err = false) {
  statusEl.textContent = text;
  statusEl.title = text;
  statusEl.classList.toggle('err', err);
}

// ---------- evaluation and the preview ----------

let evaluate = () => {};
let timer = 0;

function changed() {
  save();
  clearTimeout(timer);
  timer = setTimeout(() => evaluate(), 200);
}

async function main() {
  catalog = await (await fetch('/web/geometry-nodes/catalog.json')).json();
  catalog.sort((a, b) => a.type.localeCompare(b.type));
  byType = new Map(catalog.map((c) => [c.type, c]));
  let saved = null;
  try { saved = localStorage.getItem(STORE); } catch (_) { /* private mode */ }
  try { load(saved ? JSON.parse(saved) : EXAMPLES['VEX spiral of blocks']); } catch (_) { load(EXAMPLES['VEX spiral of blocks']); }

  await initThreers({ module_or_path: '/web/pkg/threers_bg.wasm' });
  const canvas = $('#canvas');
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

  evaluate = () => {
    world.querySelectorAll('.node.failed').forEach((e) => e.classList.remove('failed'));
    if (!tree.output) { setStatus('no output: ★ a node to see it'); if (mesh) { scene.remove(mesh); mesh = null; } return; }
    const t0 = performance.now();
    let g;
    try {
      g = new THREE.GeometryNodesGeometry(toJSON());
    } catch (err) {
      const msg = String(err?.message ?? err);
      setStatus(msg, true);
      window.__gnEditor = { triangles: 0, ms: 0, error: msg };
      // Errors start with the failing node's id: mark it.
      const id = msg.match(/^(\S+) \(/)?.[1];
      world.querySelector(`.node[data-id="${CSS.escape(id || '')}"]`)?.classList.add('failed');
      return;
    }
    const ms = performance.now() - t0;
    if (mesh) { scene.remove(mesh); mesh.geometry.dispose?.(); }
    mesh = new THREE.Mesh(g, g.getAttribute('color') ? painted : plain);
    scene.add(mesh);
    const verts = g.getAttribute('position')?.count ?? 0;
    setStatus(`${(verts / 3) | 0} triangles · ${ms.toFixed(1)} ms`);
    window.__gnEditor = { triangles: (verts / 3) | 0, ms, error: null };
    if (!framed && g.boundingSphere && g.boundingSphere.radius > 0) {
      framed = true;
      const c = g.boundingSphere.center, r = g.boundingSphere.radius;
      camera.position.set(c.x + r * 1.6, c.y + r * 1.2, c.z + r * 2.0);
      camera.lookAt(c.x, c.y, c.z);
      controls.target?.set?.(c.x, c.y, c.z);
      controls.update?.();
    }
  };
  window.__gnEditor = { triangles: 0, ms: 0, error: null };
  evaluate();
  new ResizeObserver(() => {
    [w, h] = size();
    canvas.width = w; canvas.height = h;
    renderer.setSize(w, h, false);
    camera.aspect = w / h;
    camera.updateProjectionMatrix();
  }).observe(canvas.parentElement);
  renderer.setAnimationLoop(() => { controls.update?.(); renderer.render(scene, camera); });
}

main().catch((err) => setStatus('could not start: ' + (err?.message ?? err), true));
