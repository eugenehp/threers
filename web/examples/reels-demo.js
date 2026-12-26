/**
 * Slot reels: the split-flap board's pages on a slot machine. Every cell is
 * a reel that spins down through a strip of fruit, sevens and bars and stops,
 * with a bounce, on its letter or emoji, one reel after another, in a
 * cabinet with chasing lights, a marquee and a lever.
 *
 * A reel draws only the faces in front of it, and its strip is endless: the
 * symbol at any place on it is a hash of the reel and the place, except the
 * places a page put a symbol. So a reel can spin any distance and land on
 * anything, without a drum carrying every symbol.
 *
 * `?gl=1` uses WebGL2; `?text=`, `?rows=`, `?cols=` and the other settings'
 * ids set them from the link.
 */
import THREE, { initThreers, captureSceneFrames, OrbitControls } from '/web/threejs-shim.js';
import { reelsUsda, usdzArchive } from '/web/examples/reels-usdz.js';
// The streaming GIF writer is only in builds with the encoders, so it is looked up.
import * as wasm from '/web/pkg/threers.js';
import { host } from '/web/demo-host.js';

// The page's DOM: the page itself, or a bridge to it when this runs in a
// worker (web/demo-host.js).
const { document, window } = host;

const params = new URLSearchParams(location.search);
const $ = (id) => document.getElementById(id);
const setStatus = (msg) => { $('status').textContent = msg; };
function fail(e) {
    console.error(e);
    $('err').textContent += `${e?.message || e}\n`;
    setStatus('error');
}

// ---- the reels -----------------------------------------------------------

/** A symbol's face on a reel, and the spacing of the reels. */
const CELL_W = 0.62;
const CELL_H = 0.9;
const PITCH_X = 0.74;
/** The bars between windows, top to bottom; arcs a face is drawn in. */
const BAR = 0.1;
const SEG = 3;
const FOV = 40;

/**
 * The drum of a reel showing `span` symbols, tight enough that the outer
 * ones turn away round it as on a slot machine. The window shows `peek` of
 * a symbol past the outer ones; nothing is drawn past `limit` round the
 * drum, where it would only be behind the bars or poke out of the cabinet.
 */
function drum(span) {
    const faces = span === 1 ? 9 : Math.max(10, Math.ceil(3.6 * span) + 1);
    const alpha = (2 * Math.PI) / faces;
    const radius = CELL_H / (2 * Math.tan(Math.PI / faces));
    const peek = span === 1 ? 0.22 : 0.3;
    return { faces, alpha, radius, half: radius * Math.sin((span / 2 + peek) * alpha), limit: (span / 2 + peek + 0.15) * alpha };
}

/**
 * Where the reels go: one tall reel a column, every row on it (`slot`), or
 * a small reel a cell. With the bars, the windows and each row's height.
 */
function machine(rows, cols, slot) {
    const units = [];
    const x = (c) => (c - (cols - 1) / 2) * PITCH_X;
    if (slot) {
        const d = drum(rows);
        for (let c = 0; c < cols; c++) units.push({ c, r: 0, span: rows, x: x(c), y: 0, d });
        return {
            units, w: cols * PITCH_X, h: 2 * d.half + BAR, depth: d.radius,
            bars: [d.half + BAR / 2, -d.half - BAR / 2], windows: [[-d.half, d.half]],
            rowY: [...Array(rows).keys()].map((r) => d.radius * Math.sin(((rows - 1) / 2 - r) * d.alpha)),
        };
    }
    const d = drum(1);
    const pitch = 2 * d.half + BAR;
    const y = (r) => ((rows - 1) / 2 - r) * pitch;
    for (let r = 0; r < rows; r++) for (let c = 0; c < cols; c++) units.push({ c, r, span: 1, x: x(c), y: y(r), d });
    return {
        units, w: cols * PITCH_X, h: rows * pitch, depth: d.radius,
        bars: [...Array(rows + 1).keys()].map((r) => (rows / 2 - r) * pitch),
        windows: [...Array(rows).keys()].map((r) => [y(r) - d.half, y(r) + d.half]),
        rowY: [...Array(rows).keys()].map(y),
    };
}

const CHARSET = ' ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789.:-/\',!?&+()#%=*"<>@$';
const FRUIT = ['🍒', '🍋', '🔔', '⭐', '💎', '🍉', '🍇', '🍀', 'SEVEN', 'BAR'];
const LETTERS = 'ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789';
const TYPOGRAPHIC = { '‘': "'", '’': "'", '`': "'", '“': '"', '”': '"', '–': '-', '—': '-', '…': '.' };
const EMOJI = /[0-9#*]️?⃣|\p{Extended_Pictographic}(?:️|\p{Emoji_Modifier}|‍\p{Extended_Pictographic}️?|[\u{E0020}-\u{E007F}])*|[\u{1F1E6}-\u{1F1FF}]{2}/u;
const TOKEN = new RegExp(`\\{(7|bar|\\?)\\}|${EMOJI.source}|.`, 'giu');
/** A symbol rather than a letter: three of a kind in a row is a win. */
const isSymbol = (key) => key !== ' ' && key !== 'ANY' && !CHARSET.includes(key);

/** A stable number in [0, 1) for a pair of integers. */
function hash(a, b) {
    let h = Math.imul(a ^ 0x9e3779b9, 0x85ebca6b) ^ Math.imul((b | 0) + 0x632be5ab, 0xc2b2ae35);
    h ^= h >>> 15;
    h = Math.imul(h, 0x2c1b3c6d);
    h ^= h >>> 12;
    h = Math.imul(h, 0x297a2d39);
    h ^= h >>> 15;
    return (h >>> 0) / 4294967296;
}

/** What a reel's strip carries at place `i`, where no page put anything. */
function filler(strip, id, i) {
    if (strip === 'letters' || (strip === 'mixed' && hash(id, i) < 0.5)) return LETTERS[Math.floor(hash(i, id + 7) * LETTERS.length)];
    return FRUIT[Math.floor(hash(id * 3 + 1, i) * FRUIT.length)];
}

// ---- text ----------------------------------------------------------------

const PAGE_BREAK = /^\s*-{3,}\s*$/;

/** The text's pages, each a list of lines. */
function pagesOf(text) {
    const pages = [[]];
    for (const line of text.replace(/\r/g, '').split('\n')) {
        if (PAGE_BREAK.test(line)) pages.push([]);
        else pages.at(-1).push(...line.split('|'));
    }
    for (const p of pages) while (p.length && !p.at(-1).trim()) p.pop();
    const kept = pages.filter((p) => p.length);
    return kept.length ? kept : [[]];
}

/** A line as reel symbols: letters, emoji, {7}, {bar} and {?}. */
function tokens(line) {
    const out = [];
    for (const [m, word] of line.matchAll(TOKEN)) {
        if (word) out.push({ 7: 'SEVEN', bar: 'BAR', '?': 'ANY' }[word.toLowerCase()]);
        else if (EMOJI.test(m)) out.push(m);
        else if (m === '️' || m === '‍') continue;
        else {
            const c = (TYPOGRAPHIC[m] ?? m).toUpperCase();
            out.push(CHARSET.includes(c) ? c : ' ');
        }
    }
    return out;
}

/** A line wrapped at spaces to `cols`. */
function wrap(line, cols) {
    if (line.length <= cols) return [line];
    const rows = [];
    let row = [];
    let word = [];
    const flush = () => {
        while (word.length > cols) {
            if (row.length) rows.push(row);
            rows.push(word.slice(0, cols));
            word = word.slice(cols);
            row = [];
        }
        if (row.length && row.length + 1 + word.length > cols) {
            rows.push(row);
            row = [];
        }
        if (word.length) row = row.length ? [...row, ' ', ...word] : word;
        word = [];
    };
    for (const k of line) {
        if (k === ' ') flush();
        else word.push(k);
    }
    flush();
    if (row.length) rows.push(row);
    return rows;
}

/** A page as screens of rows × cols symbols: a page longer than the rows goes on to another. */
function screensOf(page, rows, cols, align, valign) {
    const lines = page.flatMap((l) => {
        const t = tokens(l);
        if (t.length <= cols) return [t];
        return wrap(t, cols);
    });
    const screens = [];
    for (let at = 0; at < Math.max(1, lines.length); at += rows) {
        const part = lines.slice(at, at + rows);
        const top = valign === 'top' ? 0 : valign === 'bottom' ? rows - part.length : Math.floor((rows - part.length) / 2);
        const keys = new Array(rows * cols).fill(' ');
        part.forEach((line, r) => {
            const spare = cols - line.length;
            const left = align === 'left' ? 0 : align === 'right' ? spare : Math.floor(spare / 2);
            line.forEach((k, c) => { keys[(top + r) * cols + left + c] = k; });
        });
        screens.push(keys);
    }
    return screens;
}

/** Whether a screen has three or more of one symbol side by side in a row. */
function isWin(keys, rows, cols) {
    for (let r = 0; r < rows; r++) {
        let run = 1;
        for (let c = 1; c < cols; c++) {
            const [a, b] = [keys[r * cols + c - 1], keys[r * cols + c]];
            run = a === b && isSymbol(b) ? run + 1 : 1;
            if (run >= 3) return true;
        }
    }
    return false;
}

// ---- the strip's artwork -------------------------------------------------

const TILE_W = 192;
const TILE_H = 280;
const ATLAS_COLS = 16;

const FONTS = {
    slab: (px) => `900 ${px}px Rockwell, "Roboto Slab", "Courier New", serif`,
    sans: (px) => `900 ${px}px system-ui, -apple-system, "Helvetica Neue", Arial, sans-serif`,
    condensed: (px) => `${px}px Impact, Haettenschweiler, "Arial Narrow Bold", sans-serif`,
    serif: (px) => `700 ${px}px Georgia, "Times New Roman", serif`,
    rounded: (px) => `800 ${px}px ui-rounded, "SF Pro Rounded", "Arial Rounded MT Bold", system-ui, sans-serif`,
    mono: (px) => `700 ${px}px ui-monospace, Menlo, Consolas, monospace`,
};
const EMOJI_FONT = (px) => `${px}px "Apple Color Emoji", "Segoe UI Emoji", "Noto Color Emoji", sans-serif`;

const STYLES = {
    classic: { edge: '#b3121d', reel: '#f5f0e3', ink: '#1b1b1b', cabinet: '#a5121c', metalness: 0.35, roughness: 0.32, trim: '#d8d8dc', marquee: '#1c0606', marqueeInk: '#ffcf3a', bulb: '#ffd36b', glow: 0, scene: '#140a0c' },
    gold: { edge: '#b8860b', reel: '#fff8e8', ink: '#7c0d12', cabinet: '#c3922a', metalness: 1, roughness: 0.28, trim: '#fff1c2', marquee: '#3a0a0a', marqueeInk: '#ffe07a', bulb: '#ffb347', glow: 0, scene: '#120d06' },
    chrome: { edge: '#59616b', reel: '#ffffff', ink: '#101418', cabinet: '#b8bec7', metalness: 1, roughness: 0.18, trim: '#30343a', marquee: '#0b1630', marqueeInk: '#ffffff', bulb: '#e8f2ff', glow: 0, scene: '#0d1015' },
    neon: { edge: '#ff2fb4', reel: '#0c0b14', ink: '#3ff4ff', cabinet: '#17121f', metalness: 0.2, roughness: 0.4, trim: '#ff2fb4', marquee: '#09070f', marqueeInk: '#ff4fd0', bulb: '#ff4fd0', glow: 1, scene: '#07060b' },
    mint: { edge: '#e05050', reel: '#fbfaf3', ink: '#1f3b4d', cabinet: '#7fd1b9', metalness: 0.1, roughness: 0.35, trim: '#f2f2f2', marquee: '#f05a5a', marqueeInk: '#fff6e0', bulb: '#fff2b0', glow: 0, scene: '#0f1514' },
};

/** `a` toward `b` by `t`, both #rrggbb. */
function mix(a, b, t) {
    const ch = (h, i) => parseInt(h.slice(i, i + 2), 16);
    return `rgb(${[1, 3, 5].map((i) => Math.round(ch(a, i) + (ch(b, i) - ch(a, i)) * t)).join(', ')})`;
}

/** Text drawn centred on its ink, squeezed across if it is too wide. */
function centred(g, text, cx, cy, maxW) {
    g.textAlign = 'center';
    g.textBaseline = 'alphabetic';
    const m = g.measureText(text);
    const w = m.actualBoundingBoxLeft + m.actualBoundingBoxRight;
    const squeeze = w > maxW ? maxW / w : 1;
    g.save();
    g.translate(cx, cy + (m.actualBoundingBoxAscent - m.actualBoundingBoxDescent) / 2);
    g.scale(squeeze, 1);
    g.fillText(text, (m.actualBoundingBoxLeft - m.actualBoundingBoxRight) / 2, 0);
    g.restore();
}

/** One symbol, on a transparent tile. */
function drawSymbol(g, key, look, font) {
    const [w, h] = [TILE_W, TILE_H];
    if (key === ' ') return;
    g.save();
    // Pictures sit a little proud of the strip.
    if (!look.glow) {
        g.shadowColor = 'rgba(0, 0, 0, 0.28)';
        g.shadowOffsetY = h * 0.012;
        g.shadowBlur = h * 0.02;
    }
    drawPicture(g, key, look, font, w, h);
    g.restore();
}

function drawPicture(g, key, look, font, w, h) {
    if (key === 'SEVEN') {
        g.font = `italic 900 ${h * 0.7}px Georgia, "Times New Roman", serif`;
        g.lineJoin = 'round';
        g.lineWidth = 10;
        g.strokeStyle = '#4a0006';
        g.textAlign = 'center';
        const m = g.measureText('7');
        const y = h / 2 + (m.actualBoundingBoxAscent - m.actualBoundingBoxDescent) / 2;
        g.strokeText('7', w / 2, y);
        const grad = g.createLinearGradient(0, h * 0.2, 0, h * 0.8);
        grad.addColorStop(0, '#ff5a4a');
        grad.addColorStop(1, '#c0000f');
        g.fillStyle = grad;
        g.fillText('7', w / 2, y);
        return;
    }
    if (key === 'BAR') {
        const [bw, bh] = [w * 0.86, h * 0.3];
        g.fillStyle = '#121212';
        g.beginPath();
        g.roundRect((w - bw) / 2, (h - bh) / 2, bw, bh, 14);
        g.fill();
        g.lineWidth = 5;
        g.strokeStyle = '#e8c35a';
        g.stroke();
        g.fillStyle = '#ffffff';
        g.font = `900 ${h * 0.2}px system-ui, -apple-system, Arial, sans-serif`;
        centred(g, 'BAR', w / 2, h / 2, bw * 0.8);
        return;
    }
    if (!CHARSET.includes(key)) {
        g.font = EMOJI_FONT(Math.round(h * 0.5));
        g.fillStyle = '#000';
        centred(g, key, w / 2, h / 2, w * 0.92);
        return;
    }
    g.font = FONTS[font](Math.round(h * 0.66));
    if (look.glow) {
        g.fillStyle = look.ink;
        g.shadowColor = look.ink;
        g.shadowBlur = 18;
        centred(g, key, w / 2, h / 2, w * 0.84);
        g.shadowBlur = 0;
        return;
    }
    // Printed into the strip: a light edge under the ink, which is a
    // touch lighter at its head than its foot, and a soft dark rim.
    g.fillStyle = 'rgba(255, 255, 255, 0.75)';
    centred(g, key, w / 2, h / 2 + h * 0.012, w * 0.84);
    const grad = g.createLinearGradient(0, h * 0.18, 0, h * 0.82);
    grad.addColorStop(0, mix(look.ink, '#ffffff', 0.1));
    grad.addColorStop(1, look.ink);
    g.fillStyle = grad;
    g.shadowColor = 'rgba(0, 0, 0, 0.25)';
    g.shadowBlur = h * 0.012;
    centred(g, key, w / 2, h / 2, w * 0.84);
    g.shadowBlur = 0;
}

/** A top-down RGBA image as a texture (DataTexture rows run bottom-up). */
function imageTexture(px, w, h) {
    const row = w * 4;
    const swap = new Uint8Array(row);
    for (let y = 0; y < h >> 1; y++) {
        const [a, b] = [y * row, (h - 1 - y) * row];
        swap.set(px.subarray(a, a + row));
        px.copyWithin(a, b, b + row);
        px.set(swap, b);
    }
    const texture = new THREE.DataTexture(px, w, h, 'srgb');
    // The renderer keeps its own copy.
    texture.image = { data: null, width: w, height: h };
    return texture;
}

/**
 * Every symbol in use, twice: sharp, and smeared down the reel for when it
 * spins past too fast to read.
 */
function paintAtlas(keys, look, font) {
    const tiles = keys.length * 2;
    const [W, H] = [ATLAS_COLS * TILE_W, Math.ceil(tiles / ATLAS_COLS) * TILE_H];
    const atlas = new OffscreenCanvas(W, H);
    const ctx = atlas.getContext('2d');
    const glyph = new OffscreenCanvas(TILE_W, TILE_H);
    const g = glyph.getContext('2d');
    keys.forEach((key, i) => {
        g.clearRect(0, 0, TILE_W, TILE_H);
        drawSymbol(g, key, look, font);
        for (const blur of [0, 1]) {
            const tile = i * 2 + blur;
            const [x, y] = [(tile % ATLAS_COLS) * TILE_W, Math.floor(tile / ATLAS_COLS) * TILE_H];
            ctx.save();
            ctx.beginPath();
            ctx.rect(x, y, TILE_W, TILE_H);
            ctx.clip();
            ctx.fillStyle = look.reel;
            ctx.fillRect(x, y, TILE_W, TILE_H);
            if (!blur) ctx.drawImage(glyph, x, y);
            else {
                ctx.globalAlpha = 0.17;
                for (let k = -5; k <= 5; k++) ctx.drawImage(glyph, x, y + k * TILE_H * 0.045);
                ctx.globalAlpha = 1;
            }
            // The strip's printed bands down both edges.
            const band = TILE_W * 0.045;
            for (const bx of [x, x + TILE_W - band]) {
                ctx.fillStyle = look.edge;
                ctx.fillRect(bx, y, band, TILE_H);
            }
            ctx.fillStyle = 'rgba(0, 0, 0, 0.35)';
            ctx.fillRect(x + band, y, 1.5, TILE_H);
            ctx.fillRect(x + TILE_W - band - 1.5, y, 1.5, TILE_H);
            ctx.restore();
        }
    });
    // Paper: a fine grain, and fibres running round the reel.
    const image = ctx.getImageData(0, 0, W, H);
    const d = image.data;
    const fibre = Float32Array.from({ length: W }, (_, x) => (hash(x, 5) - 0.5) * 5 + (hash(x >> 2, 6) - 0.5) * 4);
    let seed = 0x2545f491;
    for (let i = 0, x = 0; i < d.length; i += 4) {
        seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
        const n = ((seed >>> 24) - 128) * 0.045 + fibre[x];
        d[i] += n;
        d[i + 1] += n;
        d[i + 2] += n;
        x = x + 1 === W ? 0 : x + 1;
    }
    ctx.putImageData(image, 0, 0);
    const px = new Uint8Array(ctx.getImageData(0, 0, W, H).data.buffer);
    const index = new Map(keys.map((k, i) => [k, i]));
    return {
        texture: imageTexture(px, W, H),
        // Kept for a .usdz's texture.
        canvas: atlas,
        /** [u0, u1, v at the symbol's foot, v at its head], inset half a texel. */
        uv(key, blur) {
            const tile = (index.get(key) ?? 0) * 2 + (blur ? 1 : 0);
            const [x, y] = [(tile % ATLAS_COLS) * TILE_W, Math.floor(tile / ATLAS_COLS) * TILE_H];
            return [(x + 1) / W, (x + TILE_W - 1) / W, 1 - (y + TILE_H - 1) / H, 1 - (y + 1) / H];
        },
    };
}

/** The marquee's sign. */
function marqueeTexture(title, look, w, h) {
    const c = new OffscreenCanvas(w, h);
    const g = c.getContext('2d');
    g.fillStyle = look.marquee;
    g.fillRect(0, 0, w, h);
    const grad = g.createLinearGradient(0, 0, 0, h);
    grad.addColorStop(0, 'rgba(255,255,255,0.10)');
    grad.addColorStop(0.5, 'rgba(255,255,255,0)');
    g.fillStyle = grad;
    g.fillRect(0, 0, w, h);
    g.font = `italic 900 ${Math.round(h * 0.62)}px Rockwell, Georgia, serif`;
    g.lineJoin = 'round';
    g.lineWidth = h * 0.05;
    g.strokeStyle = 'rgba(0,0,0,0.6)';
    g.shadowColor = look.marqueeInk;
    g.shadowBlur = h * 0.18;
    g.fillStyle = look.marqueeInk;
    const text = `★ ${title} ★`;
    const m = g.measureText(text);
    const squeeze = Math.min(1, (w * 0.92) / m.width);
    g.save();
    g.translate(w / 2, h / 2 + (m.actualBoundingBoxAscent - m.actualBoundingBoxDescent) / 2);
    g.scale(squeeze, 1);
    g.textAlign = 'center';
    g.strokeText(text, 0, 0);
    g.fillText(text, 0, 0);
    g.restore();
    const texture = imageTexture(new Uint8Array(g.getImageData(0, 0, w, h).data.buffer), w, h);
    texture.canvas = c;
    return texture;
}

// ---- motion --------------------------------------------------------------

const WINDUP = 0.1;
const WINDUP_BACK = 0.18;
const RAMP = 0.3;
const SETTLE = 0.7;

/** A reel's place on its strip at `t`, and how fast it moves (symbols a second). */
function placeAt(cell, t, bounce) {
    const m = cell.m;
    if (!m) return [cell.s, 0];
    const u = t - m.t0;
    if (u <= 0) return [m.s0, 0];
    if (u < WINDUP) return [m.s0 - WINDUP_BACK * Math.sin((Math.PI * u) / WINDUP), 0];
    if (t < m.t1) {
        const r = u - WINDUP;
        const d = r < RAMP ? (m.v * r * r) / (2 * RAMP) : m.v * (RAMP / 2) + m.v * (r - RAMP);
        return [m.s0 + d, r < RAMP ? (m.v * r) / RAMP : m.v];
    }
    // Stopped: a jolt past the symbol, and back.
    const τ = t - m.t1;
    return [m.T + bounce * Math.exp(-τ * 10) * Math.sin(τ * 24), 0];
}

// ---- the machine ---------------------------------------------------------

class Reels {
    constructor(scene, rows, cols, slot, material) {
        Object.assign(this, { rows, cols, slot });
        this.layout = machine(rows, cols, slot);
        this.units = this.layout.units;
        let quads = 0;
        this.units.forEach((u, id) => {
            // The place on the strip (of the bottom row), the symbols pages put
            // there, the ones showing, a spin under way, and its first quad.
            Object.assign(u, { id, s: Math.floor(hash(id, 99) * 50), fixed: new Map(), keys: null, m: null, drawn: '', q0: quads });
            quads += (u.span + 3) * SEG;
        });
        const g = new THREE.BufferGeometry();
        this.position = new THREE.BufferAttribute(new Float32Array(quads * 12), 3);
        this.normal = new THREE.BufferAttribute(new Float32Array(quads * 12), 3);
        this.uv = new THREE.BufferAttribute(new Float32Array(quads * 8), 2);
        g.setAttribute('position', this.position);
        g.setAttribute('normal', this.normal);
        g.setAttribute('uv', this.uv);
        const index = new Uint32Array(quads * 6);
        for (let q = 0; q < quads; q++) index.set([0, 2, 3, 0, 3, 1].map((i) => q * 4 + i), q * 6);
        g.setIndex(new THREE.BufferAttribute(index, 1));
        this.mesh = new THREE.Mesh(g, material);
        this.mesh.frustumCulled = false;
        this.mesh.receiveShadow = true;
        scene.add(this.mesh);
    }

    symbolAt(unit, i, strip) {
        return unit.fixed.get(i) ?? filler(strip, unit.id, i);
    }

    /** Writes the faces of every reel that moved. */
    write(t, atlas, strip, bounce, force = false) {
        let changed = false;
        const [P, N, U] = [this.position.array, this.normal.array, this.uv.array];
        for (const unit of this.units) {
            const [s, v] = placeAt(unit, t, bounce);
            const blur = Math.abs(v) > 7;
            const stamp = `${s},${blur}`;
            if (!force && stamp === unit.drawn) continue;
            unit.drawn = stamp;
            changed = true;
            const { alpha, radius, limit } = unit.d;
            const clamp = (a) => Math.min(limit, Math.max(-limit, a));
            const at = (a) => [unit.y + radius * Math.sin(a), radius * (Math.cos(a) - 1)];
            const base = Math.floor(s);
            const [x0, x1] = [unit.x - CELL_W / 2, unit.x + CELL_W / 2];
            for (let f = 0; f < unit.span + 3; f++) {
                const i = base - 1 + f;
                // Place `s` is the bottom row, the reel's middle (span - 1) / 2 above it.
                const off = i - s - (unit.span - 1) / 2;
                const [u0, u1, vb, vt] = atlas.uv(this.symbolAt(unit, i, strip), blur);
                for (let j = 0; j < SEG; j++) {
                    const q = unit.q0 + f * SEG + j;
                    const a0 = clamp((off - 0.5 + j / SEG) * alpha);
                    const a1 = clamp((off - 0.5 + (j + 1) / SEG) * alpha);
                    // Out of sight round the reel: not drawn.
                    const hidden = a0 >= a1;
                    const [yb, zb] = hidden ? [unit.y, 0] : at(a0);
                    const [yt, zt] = hidden ? [unit.y, 0] : at(a1);
                    P.set([x0, yt, zt, hidden ? x0 : x1, yt, zt, x0, yb, zb, hidden ? x0 : x1, yb, zb], q * 12);
                    const [nb, nt] = [[0, Math.sin(a0), Math.cos(a0)], [0, Math.sin(a1), Math.cos(a1)]];
                    N.set([...nt, ...nt, ...nb, ...nb], q * 12);
                    const [v0, v1] = [vb + ((vt - vb) * j) / SEG, vb + ((vt - vb) * (j + 1)) / SEG];
                    U.set([u0, v1, u1, v1, u0, v0, u1, v0], q * 8);
                }
            }
        }
        if (changed) {
            this.position.needsUpdate = true;
            this.normal.needsUpdate = true;
            this.uv.needsUpdate = true;
        }
    }
}

/** The cabinet, marquee, lights and lever around the reels. */
function buildCabinet(scene, layout, cols, look, title, { bulbs: withBulbs, lever: withLever }) {
    const { w, h } = layout;
    const side = 0.55;
    const foot = 0.75;
    const top = title ? 1.35 : 0.55;
    const [x0, x1, y0, y1] = [-w / 2 - side, w / 2 + side, -h / 2 - foot, h / 2 + top];
    // Each material says what it is, for a .usdz.
    const std = (name, opts, usd = {}) => Object.assign(new THREE.MeshStandardMaterial(opts), {
        usd: { name, color: opts.color ?? '#ffffff', roughness: opts.roughness ?? 1, metalness: opts.metalness ?? 0, ...usd },
    });
    const cabinet = std('Cabinet', { color: look.cabinet, metalness: look.metalness, roughness: look.roughness });
    const trim = std('Trim', { color: look.trim, metalness: 1, roughness: 0.2 });
    const dark = std('Back', { color: '#0a0a0a', roughness: 0.8 });
    const group = new THREE.Group();
    const box = (material, cx, cy, cz, bw, bh, bd, cast = true) => {
        const m = new THREE.Mesh(new THREE.BoxGeometry(bw, bh, bd), material);
        m.position.set(cx, cy, cz);
        m.castShadow = cast;
        m.receiveShadow = true;
        group.add(m);
        return m;
    };
    // The bars between the windows, a thin panel in front of the reels.
    const [pz, pd] = [0.06, 0.1];
    for (let c = 0; c <= cols; c++) box(cabinet, (c - cols / 2) * PITCH_X, 0, pz, PITCH_X - CELL_W + 0.05, h, pd);
    for (const y of layout.bars) box(cabinet, 0, y, pz, w, BAR, pd);
    // The face around them, standing proud.
    const [fz, fd] = [0.1, 0.2];
    box(cabinet, (x0 - w / 2) / 2, (y0 + y1) / 2, fz, side, y1 - y0, fd);
    box(cabinet, (x1 + w / 2) / 2, (y0 + y1) / 2, fz, side, y1 - y0, fd);
    box(cabinet, 0, (y0 - h / 2) / 2, fz, w, foot, fd);
    box(cabinet, 0, (y1 + h / 2) / 2, fz, w, top, fd);
    // A chrome rim round the reels.
    const rim = 0.05;
    box(trim, 0, h / 2 + rim / 2, 0.21, w + 2 * rim, rim, 0.04);
    box(trim, 0, -h / 2 - rim / 2, 0.21, w + 2 * rim, rim, 0.04);
    box(trim, -w / 2 - rim / 2, 0, 0.21, rim, h, 0.04);
    box(trim, w / 2 + rim / 2, 0, 0.21, rim, h, 0.04);
    // The box behind, open at the front where the reels are.
    // Deep enough for a whole drum, which a .usdz turns in full.
    const depth = 2 * layout.depth + 0.3;
    const bz = -depth / 2;
    box(dark, 0, 0, -depth, x1 - x0, y1 - y0, 0.08);
    box(cabinet, x0 + 0.04, (y0 + y1) / 2, bz, 0.08, y1 - y0, depth);
    box(cabinet, x1 - 0.04, (y0 + y1) / 2, bz, 0.08, y1 - y0, depth);
    box(cabinet, 0, y1 - 0.04, bz, x1 - x0, 0.08, depth);
    box(cabinet, 0, y0 + 0.04, bz, x1 - x0, 0.08, depth);
    // The reels darken as they curve away, top and bottom of each window.
    {
        const th = 1024;
        const c = new OffscreenCanvas(4, th);
        const g = c.getContext('2d');
        const row = (y) => ((h / 2 - y) / h) * th;
        for (const [lo, hi] of layout.windows) {
            const grad = g.createLinearGradient(0, row(hi), 0, row(lo));
            for (const [at, a] of [[0, 0.82], [0.08, 0.55], [0.22, 0.18], [0.4, 0.03], [0.5, 0], [0.6, 0.03], [0.78, 0.18], [0.92, 0.55], [1, 0.82]]) {
                grad.addColorStop(at, `rgba(0,0,0,${a})`);
            }
            g.fillStyle = grad;
            g.fillRect(0, row(hi), 4, row(lo) - row(hi));
        }
        const map = imageTexture(new Uint8Array(g.getImageData(0, 0, 4, th).data.buffer), 4, th);
        const shade = new THREE.Mesh(new THREE.PlaneGeometry(w, h),
            Object.assign(new THREE.MeshBasicMaterial({ map, transparent: true, depthWrite: false }),
                { usd: { name: 'Shade', color: '#000000', roughness: 1, opacity: c } }));
        shade.position.z = 0.006;
        group.add(shade);
    }
    // Pay-line arrows by each row.
    const arrow = std('Arrows', { color: '#ff2a2a', emissive: '#ff2a2a', emissiveIntensity: 0.8 }, { emissive: '#cc2020' });
    for (const y of layout.rowY) {
        box(arrow, -w / 2 - 0.24, y, 0.22, 0.2, 0.07, 0.03, false);
        box(arrow, w / 2 + 0.24, y, 0.22, 0.2, 0.07, 0.03, false);
    }
    // The marquee.
    if (title) {
        const [mw, mh] = [w + 0.2, top - 0.45];
        const tw = 1024;
        const map = marqueeTexture(title, look, tw, Math.max(64, Math.round((tw * mh) / mw)));
        const sign = new THREE.Mesh(new THREE.PlaneGeometry(mw, mh),
            std('Marquee', { map, emissive: '#ffffff', emissiveMap: map, emissiveIntensity: 0.85, roughness: 0.3 }, { texture: map.canvas, glow: 0.85 }));
        sign.position.set(0, h / 2 + 0.2 + mh / 2, 0.205);
        group.add(sign);
    }
    // Bulbs round the face, chasing.
    const bulbs = [];
    const on = std('Bulbs', { color: look.bulb, emissive: look.bulb, emissiveIntensity: 2.2, roughness: 0.3 }, { emissive: look.bulb });
    const off = new THREE.MeshStandardMaterial({ color: look.bulb, emissive: look.bulb, emissiveIntensity: 0.08, roughness: 0.3 });
    if (withBulbs) {
        const ball = new THREE.SphereGeometry(0.075, 14, 10);
        const [ix0, ix1, iy0, iy1] = [x0 + side / 2, x1 - side / 2, y0 + foot / 2, y1 - 0.22];
        const edges = [[ix0, iy0, ix1, iy0], [ix1, iy0, ix1, iy1], [ix1, iy1, ix0, iy1], [ix0, iy1, ix0, iy0]];
        for (const [ax, ay, bx, by] of edges) {
            const n = Math.max(1, Math.round(Math.hypot(bx - ax, by - ay) / 0.36));
            for (let k = 0; k < n; k++) {
                const m = new THREE.Mesh(ball, off);
                m.position.set(ax + ((bx - ax) * k) / n, ay + ((by - ay) * k) / n, 0.23);
                group.add(m);
                bulbs.push(m);
            }
        }
    }
    // The lever, on the right.
    let arm = null;
    let knob = null;
    if (withLever) {
        const hub = new THREE.Mesh(new THREE.CylinderGeometry(0.17, 0.17, 0.26, 24), trim);
        hub.rotation.z = Math.PI / 2;
        hub.position.set(x1 + 0.13, -h * 0.1, -0.5);
        group.add(hub);
        arm = new THREE.Group();
        arm.position.set(x1 + 0.2, -h * 0.1, -0.5);
        const rod = new THREE.Mesh(new THREE.CylinderGeometry(0.045, 0.055, 1.9, 16), trim);
        rod.position.y = 0.95;
        rod.castShadow = true;
        knob = new THREE.Mesh(new THREE.SphereGeometry(0.21, 24, 16),
            std('Knob', { color: '#e0141f', roughness: 0.18, metalness: 0.05 }));
        knob.position.y = 1.95;
        knob.castShadow = true;
        arm.add(rod, knob);
        group.add(arm);
    }
    scene.add(group);
    return { group, bulbs, on, off, arm, knob, size: [x1 - x0 + (withLever ? 0.9 : 0), y1 - y0], centre: [(withLever ? 0.45 : 0), (y0 + y1) / 2] };
}

// ---- sound ---------------------------------------------------------------

function makeSound() {
    const ctx = new AudioContext();
    const noise = ctx.createBuffer(1, ctx.sampleRate / 2, ctx.sampleRate);
    const d = noise.getChannelData(0);
    for (let i = 0; i < d.length; i++) d[i] = Math.random() * 2 - 1;
    const out = ctx.createGain();
    out.gain.value = 0.6;
    out.connect(ctx.destination);
    const burst = (len, filter, freq, gain) => {
        const src = ctx.createBufferSource();
        src.buffer = noise;
        const f = ctx.createBiquadFilter();
        f.type = filter;
        f.frequency.value = freq;
        const g = ctx.createGain();
        const t = ctx.currentTime;
        g.gain.setValueAtTime(gain, t);
        g.gain.exponentialRampToValueAtTime(0.001, t + len);
        src.connect(f).connect(g).connect(out);
        src.start(t, Math.random() * 0.3, len + 0.02);
    };
    const tone = (freq, at, len, gain, type = 'sine') => {
        const o = ctx.createOscillator();
        o.type = type;
        o.frequency.value = freq;
        const g = ctx.createGain();
        const t = ctx.currentTime + at;
        g.gain.setValueAtTime(0.0001, t);
        g.gain.exponentialRampToValueAtTime(gain, t + 0.01);
        g.gain.exponentialRampToValueAtTime(0.0001, t + len);
        o.connect(g).connect(out);
        o.start(t);
        o.stop(t + len + 0.05);
    };
    return {
        ctx,
        tick: () => burst(0.012, 'highpass', 2500, 0.12),
        thunk: () => { burst(0.07, 'lowpass', 700, 0.7); tone(85, 0, 0.12, 0.5); },
        ding: () => tone(1318, 0, 0.6, 0.18, 'triangle'),
        win: () => [523, 659, 784, 1047, 784, 1047, 1319].forEach((f, i) => tone(f, i * 0.11, 0.35, 0.2, 'square')),
    };
}

// ---- page ----------------------------------------------------------------

const DEFAULT_TEXT = `🍒 {7}{7}{7} 🍒
JACKPOT!
---
WELCOME TO
THE REELS
---
🍋🔔💎⭐🍉
{bar} {bar} {bar}
---
SPIN
TO WIN`;

const STOP_ORDERS = ['columns', 'reverse', 'rows', 'centre', 'random', 'together'];
function rankOf(order, cell, rows, cols) {
    switch (order) {
        case 'reverse': return cols - 1 - cell.c;
        case 'rows': return cell.r * 1.5 + cell.c / Math.max(1, cols);
        case 'centre': return Math.abs(cell.c - (cols - 1) / 2);
        case 'random': return hash(cell.id, 17) * cols;
        case 'together': return 0;
        default: return cell.c;
    }
}

async function main() {
    setStatus('loading wasm…');
    await initThreers({ module_or_path: '/web/pkg/threers_bg.wasm' });
    const forceGl = params.get('gl') === '1';
    const isSafari = /Safari\//.test(navigator.userAgent) && !/Chrom(e|ium)\/|Edg\//.test(navigator.userAgent);
    const canvas = $('canvas');
    const renderer = await THREE.WebGLRenderer.create(canvas, {
        antialias: params.has('aa') ? params.get('aa') !== '0' : !isSafari,
        backend: forceGl ? 'webgl2' : 'auto',
    });
    const backend = forceGl || !('gpu' in navigator && navigator.gpu) ? 'WebGL2' : 'WebGPU';
    $('backend').textContent = `wasm · ${backend}`;
    renderer.setPixelRatio(Math.min(2, window.devicePixelRatio || 1));
    renderer.shadowMap.enabled = true;
    renderer.toneMapping = THREE.NeutralToneMapping;

    // Settings: kept in this browser, a link's own parameters over them.
    const SAVED_KEY = 'reels-settings';
    const IDS = ['text', 'mode', 'rows', 'cols', 'align', 'valign', 'hold', 'auto', 'order', 'strip', 'spintime', 'stagger', 'speed',
        'bounce', 'hold-same', 'sound', 'style', 'font', 'title', 'bulbs', 'lever', 'shadows', 'key', 'ambient', 'azimuth', 'elevation'];
    let saved = {};
    try {
        saved = JSON.parse(localStorage.getItem(SAVED_KEY)) ?? {};
    } catch {}
    const save = () => {
        const out = {};
        for (const id of IDS) out[id] = $(id).type === 'checkbox' ? $(id).checked : $(id).value;
        localStorage.setItem(SAVED_KEY, JSON.stringify(out));
    };
    $('text').value = DEFAULT_TEXT;
    for (const id of IDS) {
        const v = params.has(id) ? params.get(id) : saved[id];
        if (v === undefined || v === null) continue;
        if ($(id).type === 'checkbox') $(id).checked = v === true || v === '1' || v === 'true';
        else $(id).value = v;
    }
    // Sound needs a press on the page first, whatever was kept.
    $('sound').checked = false;
    const value = (id) => Number($(id).value);
    const num = (id, lo, hi) => Math.min(hi, Math.max(lo, Math.round(value(id)) || lo));

    const SECTIONS_KEY = 'reels-sections';
    let sections = {};
    try {
        sections = JSON.parse(localStorage.getItem(SECTIONS_KEY)) ?? {};
    } catch {}
    for (const d of document.querySelectorAll('#inspector details')) {
        if (d.dataset.sec in sections) d.open = sections[d.dataset.sec];
        d.addEventListener('toggle', () => {
            sections[d.dataset.sec] = d.open;
            localStorage.setItem(SECTIONS_KEY, JSON.stringify(sections));
        });
    }
    $('settings').addEventListener('click', () => document.body.classList.toggle('settings-open'));

    const camera = new THREE.PerspectiveCamera(FOV, 2, 0.1, 200);
    const controls = new OrbitControls(camera, canvas);
    controls.enableDamping = true;
    let environment = null;
    let scene;
    let reels;
    let cabinet;
    let atlas;
    let atlasKeys = [];
    let key;
    let ambient;
    let screens = [];
    let pageStarts = [];
    let sound = null;
    // The playback: which screen is up, when the next spin is, when this one settles.
    const play = { screen: -1, nextAt: 0.4, settleAt: Infinity, settled: true, win: false, winUntil: 0, pullAt: -9, lastTick: 0 };
    let t0 = performance.now();
    const now = () => (performance.now() - t0) / 1000;

    function look() {
        return STYLES[$('style').value] ?? STYLES.classic;
    }

    function applyLight() {
        if (!key) return;
        const az = (value('azimuth') * Math.PI) / 180;
        const el = (value('elevation') * Math.PI) / 180;
        key.position.set(14 * Math.sin(az) * Math.cos(el), 14 * Math.sin(el), 14 * Math.cos(az) * Math.cos(el));
        key.intensity = value('key');
        ambient.intensity = value('ambient');
    }

    function showValues() {
        const units = { spintime: ' s', stagger: ' s', speed: '/s', azimuth: '°', elevation: '°' };
        for (const out of document.querySelectorAll('#inspector output')) {
            const input = $(out.htmlFor.value);
            out.textContent = `${Number(input.value).toFixed(input.step < 1 ? 2 : 0)}${units[input.id] ?? ''}`;
        }
    }

    /** The text's screens, and the screen each page starts on. */
    function layoutText() {
        const [rows, cols] = [num('rows', 1, 12), num('cols', 1, 40)];
        screens = [];
        pageStarts = [];
        for (const page of pagesOf($('text').value)) {
            pageStarts.push(screens.length);
            screens.push(...screensOf(page, rows, cols, $('align').value, $('valign').value));
        }
    }

    /** The atlas, with every symbol the text and the strips need. */
    function paint() {
        const keys = new Set([' ', ...CHARSET, ...FRUIT]);
        for (const s of screens) for (const k of s) if (k !== 'ANY') keys.add(k);
        atlasKeys = [...keys];
        atlas?.texture.dispose?.();
        atlas = paintAtlas(atlasKeys, look(), $('font').value);
        const l = look();
        return new THREE.MeshStandardMaterial({
            map: atlas.texture, roughness: 0.42, metalness: 0,
            ...(l.glow ? { emissive: '#ffffff', emissiveMap: atlas.texture, emissiveIntensity: 0.55 * l.glow } : {}),
        });
    }

    /** The whole scene, from the settings; reels that showed something keep showing it. */
    function build() {
        layoutText();
        const [rows, cols] = [num('rows', 1, 12), num('cols', 1, 40)];
        const slot = $('mode').value !== 'cells';
        const refit = !reels || reels.rows !== rows || reels.cols !== cols || reels.slot !== slot;
        const kept = reels && !refit ? reels.units.map((u) => u.keys) : null;
        const material = paint();
        const l = look();
        scene = new THREE.Scene();
        scene.background = new THREE.Color(l.scene);
        ambient = new THREE.AmbientLight(0xffffff, 0.4);
        key = new THREE.DirectionalLight(0xffffff, 2.4);
        key.castShadow = $('shadows').checked;
        key.shadow.mapSize.set(2048, 2048);
        const span = Math.max(cols * PITCH_X, rows * 1.3) / 2 + 3;
        Object.assign(key.shadow.camera, { left: -span, right: span, top: span, bottom: -span, near: 0.5, far: 60 });
        key.shadow.radius = 3;
        scene.add(ambient, key);
        environment ??= new THREE.PMREMGenerator(renderer).fromScene(new THREE.RoomEnvironment(), 0.04).texture;
        scene.environment = environment;
        scene.environmentIntensity = 0.45;
        applyLight();
        reels = new Reels(scene, rows, cols, slot, material);
        kept?.forEach((keys, i) => {
            if (!keys) return;
            const unit = reels.units[i];
            unit.keys = keys;
            keys.forEach((k, n) => unit.fixed.set(unit.s + n, k));
        });
        cabinet = buildCabinet(scene, reels.layout, cols, l, $('title').value.trim().toUpperCase(), { bulbs: $('bulbs').checked, lever: $('lever').checked });
        reels.write(now(), atlas, $('strip').value, value('bounce'), true);
        resize(refit);
        setStatus(`${rows}×${cols}, ${screens.length} page${screens.length === 1 ? '' : 's'}`);
    }

    function fitView() {
        const [w, h] = cabinet.size;
        const tan = Math.tan((FOV * Math.PI) / 360);
        const fit = Math.max(h / 2 / tan, w / 2 / (tan * camera.aspect));
        const [cx, cy] = cabinet.centre;
        camera.position.set(cx - 0.08 * w, cy + 0.05 * h, fit * 1.12);
        controls.target.set(cx, cy, 0);
        camera.lookAt(cx, cy, 0);
        controls.update();
    }

    function resize(refit = false) {
        const [w, h] = cabinet.size;
        canvas.style.aspectRatio = `${w + 0.8} / ${h + 0.8}`;
        const [cw, ch] = [canvas.clientWidth, canvas.clientHeight];
        if (!cw || !ch) return;
        renderer.setSize(cw, ch, false);
        camera.aspect = cw / ch;
        camera.updateProjectionMatrix();
        if (refit) fitView();
    }
    new ResizeObserver(() => cabinet && resize()).observe(canvas);

    /** Sends the reels spinning to screen `n`, starting at `t`. */
    function spinTo(n, t) {
        if (!screens.length) return;
        n = ((n % screens.length) + screens.length) % screens.length;
        play.screen = n;
        const keys = screens[n];
        const { rows, cols } = reels;
        const order = $('order').value;
        const [spin, stagger, speed] = [value('spintime'), value('stagger'), value('speed')];
        const strip = $('strip').value;
        let last = t;
        for (const unit of reels.units) {
            // What the page wants on this reel, bottom row first: place T + k for row k up.
            const want = [];
            for (let k = 0; k < unit.span; k++) {
                const r = unit.r + unit.span - 1 - k;
                let key = keys[r * cols + unit.c] ?? ' ';
                if (key === 'ANY') key = filler('fruit', unit.id * 31 + k, Math.floor(t * 1000) + n);
                want.push(key);
            }
            const [s] = placeAt(unit, t, 0);
            const landed = !unit.m || t >= unit.m.t1;
            if ($('hold-same').checked && landed && unit.keys?.every((k, i) => k === want[i])) continue;
            const rank = rankOf(order, unit, rows, cols);
            const start = t + rank * 0.025;
            const stop = t + spin + stagger * rank;
            const s0 = Math.round(s);
            const run = stop - start - WINDUP - RAMP / 2;
            let T = s0 + Math.max(unit.span + 5, Math.round(speed * run));
            // Far enough round a real drum (a .usdz's) that the page's
            // symbols and the ones they replace are on different faces.
            const F = unit.d.faces;
            while ((T - s0) % F < unit.span + 1 || (T - s0) % F > F - unit.span - 1) T += 1;
            // The symbols showing stay put until the reel moves on (mid-spin,
            // whatever was passing); the new ones wait further up the strip.
            unit.fixed = new Map();
            const old = [];
            for (let k = 0; k < unit.span; k++) {
                old.push(landed && unit.keys ? unit.keys[k] : filler(strip, unit.id, s0 + k));
                unit.fixed.set(s0 + k, old[k]);
                unit.fixed.set(T + k, want[k]);
            }
            play.record?.push({ unit: unit.id, s0, T, old, want });
            unit.s = T;
            unit.keys = want;
            unit.m = { s0, T, t0: start, t1: stop, v: (T - s0) / Math.max(0.05, run), stopped: false };
            last = Math.max(last, stop);
        }
        play.settleAt = last + 0.45;
        play.settled = false;
        play.win = isWin(keys, rows, cols);
        play.nextAt = $('auto').checked ? last + SETTLE + value('hold') : Infinity;
        play.pullAt = t;
    }

    /** Everything that moves, at `t`; `live` for sound and the status line. */
    function step(t, live) {
        if (t >= play.nextAt) spinTo(play.screen + 1, t);
        reels.write(t, atlas, $('strip').value, value('bounce'));
        // Thunks as reels stop, a ticking while any spin.
        let spinning = 0;
        let stops = 0;
        for (const cell of reels.units) {
            const m = cell.m;
            if (!m) continue;
            if (t < m.t1 && t >= m.t0) spinning += 1;
            if (!m.stopped && t >= m.t1) {
                m.stopped = true;
                stops += 1;
            }
            if (t >= m.t1 + SETTLE) cell.m = null;
        }
        if (!play.settled && t >= play.settleAt) {
            play.settled = true;
            if (play.win) play.winUntil = t + 3.5;
            if (live) {
                if (sound) (play.win ? sound.win : sound.ding)();
                setStatus(`page ${play.screen + 1} of ${screens.length}${play.win ? ' · WIN!' : ''}`);
            }
        }
        if (live && sound) {
            if (stops) sound.thunk();
            if (spinning && t - play.lastTick > 0.045) {
                play.lastTick = t;
                sound.tick();
            }
        }
        // The lights chase, and flash together for a win.
        const { bulbs, on, off, arm } = cabinet;
        if (bulbs.length) {
            const winning = t < play.winUntil;
            const phase = Math.floor(t / (winning ? 0.14 : spinning ? 0.06 : 0.12));
            bulbs.forEach((b, i) => {
                const lit = winning ? (phase + (i & 1)) % 2 === 0 : (i + phase) % 3 === 0;
                const m = lit ? on : off;
                if (b.material !== m) b.material = m;
            });
        }
        // The lever: down hard, back up slower.
        if (arm) {
            const u = t - play.pullAt;
            const pull = u < 0 ? 0 : u < 0.15 ? u / 0.15 : Math.max(0, 1 - (u - 0.15) / 0.5);
            arm.rotation.x = 1.15 * pull * pull * (3 - 2 * pull);
        }
    }

    function restart() {
        t0 = performance.now();
        for (const unit of reels.units) unit.m = null;
        play.screen = -1;
        play.nextAt = 0.3;
        play.winUntil = 0;
    }

    // Spinning on request.
    const spinNow = () => {
        if (busy) return;
        spinTo(play.screen + 1, now());
    };
    $('spin').addEventListener('click', spinNow);
    $('restart').addEventListener('click', () => !busy && restart());
    const showText = () => {
        if (busy) return;
        build();
        // The page the cursor is in.
        const before = $('text').value.slice(0, $('text').selectionStart);
        const page = before.split('\n').filter((l) => PAGE_BREAK.test(l)).length;
        spinTo(pageStarts[Math.min(page, pageStarts.length - 1)] ?? 0, now());
    };
    $('apply').addEventListener('click', showText);
    let typing = 0;
    $('text').addEventListener('input', () => {
        save();
        clearTimeout(typing);
        typing = setTimeout(showText, 900);
    });
    $('text').addEventListener('keydown', (e) => {
        if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) {
            e.preventDefault();
            clearTimeout(typing);
            showText();
        }
    });
    document.addEventListener('keydown', (e) => {
        if (e.target.closest?.('input, textarea, select, button')) return;
        if (e.key === ' ') {
            e.preventDefault();
            spinNow();
        } else if (e.key === 'r' || e.key === 'R') restart();
    });

    // Settings: a rebuild for what shapes the machine, nothing more for the rest.
    let rebuildTimer = 0;
    const rebuild = () => {
        clearTimeout(rebuildTimer);
        rebuildTimer = setTimeout(() => !busy && build(), 250);
    };
    for (const id of ['mode', 'rows', 'cols', 'align', 'valign', 'style', 'font', 'title', 'bulbs', 'lever']) $(id).addEventListener('input', rebuild);
    for (const id of ['key', 'ambient', 'azimuth', 'elevation']) $(id).addEventListener('input', applyLight);
    $('shadows').addEventListener('change', () => { key.castShadow = $('shadows').checked; });
    $('strip').addEventListener('change', () => reels.write(now(), atlas, $('strip').value, value('bounce'), true));
    $('auto').addEventListener('change', () => {
        play.nextAt = $('auto').checked ? Math.max(now() + 0.5, play.settleAt + value('hold')) : Infinity;
    });
    $('sound').addEventListener('change', () => {
        if ($('sound').checked) {
            sound ??= makeSound();
            sound.ctx.resume();
        } else if (sound) {
            sound.ctx.close();
            sound = null;
        }
    });
    for (const id of IDS) $(id).addEventListener(id === 'text' ? 'change' : 'input', () => { save(); showValues(); });
    $('view').addEventListener('click', fitView);
    $('reset').addEventListener('click', () => {
        localStorage.removeItem(SAVED_KEY);
        localStorage.removeItem(SECTIONS_KEY);
        location.href = location.pathname;
    });

    // The symbol buttons put one in at the cursor.
    const SYMBOLS = ['🍒', '🍋', '🍉', '🍇', '🔔', '⭐', '💎', '🍀', '{7}', '{bar}', '{?}', '💰', '🪙', '🎰', '🎲', '♠️', '♥️', '♦️', '♣️', '🃏', '🏆', '🔥', '🧠'];
    for (const s of SYMBOLS) {
        const b = document.createElement('button');
        b.type = 'button';
        b.textContent = { '{7}': '7', '{bar}': 'BAR', '{?}': '?' }[s] ?? s;
        if (s.startsWith('{')) b.className = 'word';
        b.title = s.startsWith('{') ? `${s}: ${{ '{7}': 'a lucky seven', '{bar}': 'a BAR', '{?}': 'whatever the reel stops on' }[s]}` : s;
        b.addEventListener('click', () => {
            const t = $('text');
            t.setRangeText(s, t.selectionStart, t.selectionEnd, 'end');
            t.focus();
            t.dispatchEvent(new Event('input'));
        });
        $('symbols').append(b);
    }

    // The lever: a click near its knob pulls it.
    let downAt = null;
    canvas.addEventListener('pointerdown', (e) => { downAt = [e.clientX, e.clientY]; });
    canvas.addEventListener('pointerup', (e) => {
        if (!downAt || Math.hypot(e.clientX - downAt[0], e.clientY - downAt[1]) > 5 || !cabinet.knob) return;
        const p = cabinet.knob.getWorldPosition(new THREE.Vector3()).project(camera);
        const rect = canvas.getBoundingClientRect();
        const [sx, sy] = [rect.left + ((p.x + 1) / 2) * rect.width, rect.top + ((1 - p.y) / 2) * rect.height];
        if (Math.hypot(e.clientX - sx, e.clientY - sy) < Math.max(24, rect.width * 0.04)) spinNow();
    });

    // Stills and clips.
    let busy = false;
    async function capture(w, h, frames, fps, update, consume) {
        const target = new THREE.WebGLRenderTarget(w, h, { colorSpace: 'srgb', samples: 4 });
        const cam = new THREE.PerspectiveCamera(FOV, w / h, 0.1, 200);
        cam.position.copy(camera.position);
        cam.lookAt(controls.target);
        cam.updateProjectionMatrix();
        let pending = Promise.resolve();
        try {
            return await captureSceneFrames(renderer, scene, cam, {
                width: w, height: h, fps, frames, update, renderTarget: target, concurrency: 1,
                mapFrame: (rgba, i) => {
                    if (!consume) return rgba;
                    pending = pending.then(() => consume(rgba, i));
                    return null;
                },
            }).then(async (out) => { await pending; return out; });
        } finally {
            target.dispose?.();
        }
    }
    const sizeFor = (width) => {
        const [w, h] = cabinet.size;
        return [width & ~1, Math.round((width * (h + 0.8)) / (w + 0.8)) & ~1];
    };
    const download = (blob, name) => {
        const a = document.createElement('a');
        a.href = URL.createObjectURL(blob);
        a.download = name;
        a.click();
        setTimeout(() => URL.revokeObjectURL(a.href), 5000);
    };
    const guarded = (fn) => async () => {
        if (busy) return;
        busy = true;
        for (const id of ['png', 'gif', 'usdz', 'spin', 'apply']) $(id).disabled = true;
        try {
            await fn();
        } catch (e) {
            fail(e);
        } finally {
            busy = false;
            for (const id of ['png', 'gif', 'usdz', 'spin', 'apply']) $(id).disabled = false;
        }
    };
    $('png').addEventListener('click', guarded(async () => {
        const [w, h] = sizeFor(1920);
        const [rgba] = await capture(w, h, 1, 30);
        const c = new OffscreenCanvas(w, h);
        const px = new Uint8ClampedArray(rgba);
        for (let i = 3; i < px.length; i += 4) px[i] = 255;
        c.getContext('2d').putImageData(new ImageData(px, w, h), 0, 0);
        download(await c.convertToBlob({ type: 'image/png' }), 'reels.png');
        setStatus(`saved reels.png (${w}×${h})`);
    }));
    $('gif').addEventListener('click', guarded(async () => {
        if (!('WebGifWriter' in wasm)) throw new Error('GIF export needs a wasm build with the encoders: NATIVE_CODEC=1 web/build.sh');
        const fps = 20;
        const [w, h] = sizeFor(720);
        // Every screen once, each spinning in and held, from a fresh start.
        const { rows, cols } = reels;
        const maxRank = Math.max(0, ...reels.units.map((c) => rankOf($('order').value, c, rows, cols)));
        const cycle = value('spintime') + value('stagger') * maxRank + SETTLE + Math.min(value('hold'), 3);
        const seconds = 0.3 + screens.length * cycle;
        const frames = Math.round(seconds * fps);
        const auto = $('auto').checked;
        $('auto').checked = true;
        for (const unit of reels.units) unit.m = null;
        Object.assign(play, { screen: -1, nextAt: 0.3, winUntil: 0 });
        const holdWas = $('hold').value;
        $('hold').value = Math.min(value('hold'), 3);
        const worker = new Worker('/web/examples/flipboard-gif-worker.js', { type: 'module' });
        const messages = [];
        let wake = null;
        worker.onmessage = ({ data }) => { messages.push(data); wake?.(); };
        const waitFor = (ok) => new Promise((resolve, reject) => {
            const check = () => {
                const err = messages.find((m) => m.error);
                if (err) reject(new Error(err.error));
                else if (ok()) resolve();
                else wake = check;
            };
            check();
        });
        worker.postMessage({ start: { width: w, height: h, fps, colors: 256 } });
        await waitFor(() => messages.some((m) => m.ready));
        let sent = 0;
        try {
            await capture(w, h, frames, fps, (i) => {
                step(i / fps, false);
                if (i % 10 === 0) setStatus(`GIF ${Math.round((100 * i) / frames)}%`);
            }, async (rgba) => {
                const own = rgba.slice();
                worker.postMessage({ frame: own.buffer }, [own.buffer]);
                sent += 1;
                await waitFor(() => (messages.filter((m) => m.done).at(-1)?.done ?? 0) >= sent - 4);
            });
            worker.postMessage({ finish: true });
            await waitFor(() => messages.some((m) => m.bytes));
            const bytes = messages.find((m) => m.bytes).bytes;
            download(new Blob([bytes], { type: 'image/gif' }), 'reels.gif');
            setStatus(`saved reels.gif (${w}×${h}, ${seconds.toFixed(1)} s, ${(bytes.byteLength / 1e6).toFixed(1)} MB)`);
        } finally {
            worker.terminate();
            $('auto').checked = auto;
            $('hold').value = holdWas;
            restart();
        }
    }));

    // ---- .usdz ----
    const toLinear = (hex) => [1, 3, 5].map((i) => {
        const c = parseInt(hex.slice(i, i + 2), 16) / 255;
        return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
    });
    const pngOf = async (canvas, type = 'image/png') => new Uint8Array(await (await canvas.convertToBlob({ type, quality: 0.9 })).arrayBuffer());
    /** An object's own transform (Euler XYZ, then its place), column-major. */
    function localMatrix(o) {
        const [a, b, c, d, e, f] = [Math.cos(o.rotation.x), Math.sin(o.rotation.x), Math.cos(o.rotation.y), Math.sin(o.rotation.y), Math.cos(o.rotation.z), Math.sin(o.rotation.z)];
        const [ae, af, be, bf] = [a * e, a * f, b * e, b * f];
        return [c * e, af + be * d, bf - ae * d, 0, -c * f, ae - bf * d, be + af * d, 0, d, -b * c, a * c, 0, o.position.x, o.position.y, o.position.z, 1];
    }
    /** A geometry's triangles, moved by `m`. */
    function triangles(geometry, m) {
        const P = geometry.attributes.position.array;
        const N = geometry.attributes.normal?.array;
        const U = geometry.attributes.uv?.array;
        const n = P.length / 3;
        const out = { points: [], normals: [], uvs: [], indices: [] };
        const move = (x, y, z, w) => [0, 1, 2].map((k) => m[k] * x + m[4 + k] * y + m[8 + k] * z + w * m[12 + k]);
        for (let i = 0; i < n; i++) {
            out.points.push(move(P[3 * i], P[3 * i + 1], P[3 * i + 2], 1));
            out.normals.push(N ? move(N[3 * i], N[3 * i + 1], N[3 * i + 2], 0) : [0, 0, 1]);
            out.uvs.push(U ? [U[2 * i], U[2 * i + 1]] : [0, 0]);
        }
        const index = geometry.index?.array ?? geometry.index;
        out.indices = index ? Array.from(index) : [...Array(n).keys()];
        return out;
    }
    const merge = (parts) => {
        const all = { points: [], normals: [], uvs: [], indices: [] };
        for (const p of parts) {
            const base = all.points.length;
            all.points.push(...p.points);
            all.normals.push(...p.normals);
            all.uvs.push(...p.uvs);
            all.indices.push(...p.indices.map((i) => i + base));
        }
        return all;
    };
    /** A whole drum of a reel, round its axis, with `slots[f]` on face f. */
    function drumPart(unit, slots) {
        const { faces, alpha, radius } = unit.d;
        const mid = (unit.span - 1) / 2;
        const out = { points: [], normals: [], uvs: [], indices: [] };
        for (let f = 0; f < faces; f++) {
            const [u0, u1, vb, vt] = atlas.uv(slots[f], false);
            for (let j = 0; j < SEG; j++) {
                const [a0, a1] = [(f - mid - 0.5 + j / SEG) * alpha, (f - mid - 0.5 + (j + 1) / SEG) * alpha];
                const [v0, v1] = [vb + ((vt - vb) * j) / SEG, vb + ((vt - vb) * (j + 1)) / SEG];
                const base = out.points.length;
                for (const [x, a, u, v] of [[-CELL_W / 2, a1, u0, v1], [CELL_W / 2, a1, u1, v1], [-CELL_W / 2, a0, u0, v0], [CELL_W / 2, a0, u1, v0]]) {
                    out.points.push([x, radius * Math.sin(a), radius * Math.cos(a)]);
                    out.normals.push([0, Math.sin(a), Math.cos(a)]);
                    out.uvs.push([u, v]);
                }
                out.indices.push(base, base + 2, base + 3, base, base + 3, base + 1);
            }
        }
        return out;
    }

    /** Every page spinning in once and held, from a fresh start, as a .usdz. */
    async function usdzBytes() {
        const rate = 24;
        const { rows, cols, units } = reels;
        const maxRank = Math.max(0, ...units.map((u) => rankOf($('order').value, u, rows, cols)));
        const seconds = 0.3 + screens.length * (value('spintime') + value('stagger') * maxRank + SETTLE + value('hold'));
        const bounce = value('bounce');
        const auto = $('auto').checked;
        $('auto').checked = true;
        for (const unit of units) unit.m = null;
        Object.assign(play, { screen: -1, nextAt: 0.3, winUntil: 0, record: [] });
        // The run, sampled: each reel's place, its drum (the spins so far), the lever.
        const spins = units.map(() => 0);
        const sample = (t) => ({ t, s: units.map((u) => placeAt(u, t, bounce)[0]), drum: [...spins], lever: cabinet.arm?.rotation.x ?? 0 });
        const samples = [];
        let record;
        try {
            for (let f = 0; f <= Math.ceil(seconds * rate); f++) {
                const t = f / rate;
                const before = sample(t);
                const n = play.record.length;
                step(t, false);
                for (const r of play.record.slice(n)) spins[r.unit] += 1;
                // A hand-over to the next drums, just after the last still moment.
                if (play.record.length > n && f > 0) samples.push({ ...before, t: t - 1e-3 });
                samples.push(sample(t));
            }
            record = play.record;
        } finally {
            delete play.record;
            $('auto').checked = auto;
            restart();
        }
        // Only the samples where something changes, and their neighbours.
        const key = (sm) => `${sm.s.map((x) => x.toFixed(4))}|${sm.drum}|${sm.lever.toFixed(4)}`;
        const keys = samples.map(key);
        const kept = samples.filter((_, i) => i === 0 || i === samples.length - 1 || keys[i] !== keys[i - 1] || keys[i] !== keys[i + 1]);
        const times = kept.map((sm) => sm.t);

        const strip = $('strip').value;
        const rigs = units.map((u, i) => {
            const F = u.d.faces;
            const mod = (x) => ((x % F) + F) % F;
            const recs = record.filter((r) => r.unit === u.id);
            const parts = (recs.length ? recs : [null]).map((r) => {
                const slots = [...Array(F).keys()].map((f) => filler(strip, u.id, f));
                if (r) {
                    for (let k = 0; k < u.span; k++) {
                        slots[mod(r.s0 + k)] = r.old[k];
                        slots[mod(r.T + k)] = r.want[k];
                    }
                }
                return drumPart(u, slots);
            });
            return {
                name: `Reel_${u.id}`, translate: [u.x, u.y, -u.d.radius], material: 'Reels', parts,
                angles: parts.map(() => kept.map((sm) => sm.s[i] * u.d.alpha)),
                // Before its first spin a reel shows its first drum.
                scales: parts.map((_, k) => kept.map((sm) => (Math.max(1, sm.drum[i]) - 1 === k ? 1 : 0))),
            };
        });
        // The lever turns, its rod and knob each a rig of their own material.
        const specs = new Map();
        const use = (mat) => {
            const spec = mat.usd ?? cabinet.on.usd;
            specs.set(spec.name, spec);
            return spec.name;
        };
        if (cabinet.arm) {
            for (const part of cabinet.arm.children) {
                rigs.push({
                    name: `Lever_${use(part.material)}`, translate: [cabinet.arm.position.x, cabinet.arm.position.y, cabinet.arm.position.z],
                    material: use(part.material), parts: [triangles(part.geometry, localMatrix(part))],
                    angles: [kept.map((sm) => sm.lever)], scales: [kept.map(() => 1)],
                });
            }
        }
        // The cabinet, a mesh a material.
        const byMaterial = new Map();
        for (const o of cabinet.group.children) {
            if (!o.geometry) continue;
            const name = use(o.material);
            if (!byMaterial.has(name)) byMaterial.set(name, []);
            byMaterial.get(name).push(triangles(o.geometry, localMatrix(o)));
        }
        const statics = [...byMaterial].map(([name, parts]) => ({ name, material: name, ...merge(parts) }));
        // The materials, and their textures as PNGs.
        const files = [];
        // The strip's grain doesn't compress as a PNG: a JPEG is a fifth the size.
        const materials = [{ name: 'Reels', texture: 'textures/reels.jpg', roughness: 0.42, glow: look().glow ? 0.55 : 0 }];
        files.push({ name: 'textures/reels.jpg', data: await pngOf(atlas.canvas, 'image/jpeg') });
        for (const spec of specs.values()) {
            const m = { name: spec.name, color: toLinear(spec.color), roughness: spec.roughness, metalness: spec.metalness };
            if (spec.emissive) m.emissive = toLinear(spec.emissive);
            if (spec.texture) {
                m.texture = `textures/${spec.name.toLowerCase()}.png`;
                m.glow = spec.glow ?? 0;
                files.push({ name: m.texture, data: await pngOf(spec.texture) });
            }
            if (spec.opacity) {
                m.opacity = `textures/${spec.name.toLowerCase()}.png`;
                files.push({ name: m.opacity, data: await pngOf(spec.opacity) });
            }
            materials.push(m);
        }
        const layer = reelsUsda({ rate, times, materials, statics, rigs });
        return usdzArchive([{ name: 'scene.usda', data: new TextEncoder().encode(layer) }, ...files]);
    }
    $('usdz').addEventListener('click', guarded(async () => {
        setStatus('building the .usdz…');
        const t = performance.now();
        const bytes = await usdzBytes();
        download(new Blob([bytes], { type: 'model/vnd.usdz+zip' }), 'reels.usdz');
        setStatus(`saved reels.usdz (${(bytes.length / 1e6).toFixed(1)} MB, ${((performance.now() - t) / 1000).toFixed(1)} s)`);
    }));
    // A hook for tests: the .usdz's bytes.
    window.__reelsUsdz = async () => {
        busy = true;
        try {
            return Array.from(await usdzBytes());
        } finally {
            busy = false;
        }
    };

    showValues();
    build();
    function tick() {
        if (!busy) {
            step(now(), true);
            controls.update();
            renderer.setRenderTarget(null);
            renderer.render(scene, camera);
        }
        requestAnimationFrame(tick);
    }
    requestAnimationFrame(tick);
    // A hook for tests: the screen up and the reels still moving.
    window.__reels = () => ({ screen: play.screen, moving: reels.units.filter((u) => u.m).length, win: play.win, screens: screens.length });
}

main().catch(fail);
