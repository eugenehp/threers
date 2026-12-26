/**
 * Split-flap board: every character is a drum of flaps that steps through
 * the alphabet until it reaches its letter — the board of
 * `cargo run --example flipboard`, with the same text layout and the same
 * flaps, and exports to PNG, GIF and MP4 from the page.
 *
 * Animation export needs a wasm build with the encoders:
 * `NATIVE_CODEC=1 web/build.sh`. Without them the board and PNG still work.
 *
 * `?gl=1` uses WebGL2 (on a build with `WEBGL=1`). `?beacon=1` reports
 * progress and errors to `/__status`; `&test=1` also posts the settled first
 * page as a PNG, and `&export=gif|mp4&seconds=n` a clip; `&stream=0` takes
 * the collect-then-encode path, to compare.
 */
import THREE, {
    initThreers,
    captureSceneFrames,
    OrbitControls,
    isVideoExportAvailable,
    VideoExporter,
} from '/web/threejs-shim.js';
import { usda, usdzArchive } from '/web/examples/flipboard-usdz.js';
import {
    GLYPHS, TILES, BASE_W, BASE_H, DETAIL, TEX_W, TEX_H, hash, flapTexel, cardAt, HALF_H, PAD, paintTile, ROUGHNESS, paintJob,
} from '/web/examples/flipboard-paint.js';
// The same module instance the shim initialises; the streaming writers are
// only there in builds with the encoders, so they are looked up, not imported.
import * as wasm from '/web/pkg/threers.js';
import { host } from '/web/demo-host.js';

// The page's DOM: the page itself, or a bridge to it when this runs in a
// worker (web/demo-host.js).
const { document, window } = host;

const params = new URLSearchParams(location.search);
const $ = (id) => document.getElementById(id);
const statusEl = $('status');
const errEl = $('err');
const canvas = $('canvas');

function setStatus(msg) {
    statusEl.textContent = msg;
}
function beacon(data) {
    if (params.get('beacon') !== '1') return;
    fetch('/__status?' + new URLSearchParams(data)).catch(() => {});
}
function beaconFile(name, bytes) {
    if (params.get('beacon') !== '1') return Promise.resolve();
    return fetch('/__status?' + new URLSearchParams({ file: name }), { method: 'POST', body: bytes })
        .catch(() => {});
}
window.addEventListener('error', (e) => beacon({ error: `${e.message} @${e.lineno}` }));
window.addEventListener('unhandledrejection', (e) => beacon({ error: String(e.reason?.message || e.reason) }));
function fail(e) {
    console.error(e);
    errEl.textContent += `${e?.message || e}\n`;
    setStatus('error');
    beacon({ error: String(e?.message || e) });
}

// ---- the drums ----------------------------------------------------------

const CELL_W = 0.6;
const CELL_H = 0.9;
const PITCH_X = 0.66;
const PITCH_Y = 1.0;
/** The housing's margin around the drums. */
const MARGIN = 0.25;
/** The slit between the two halves of a flap. */
const SPLIT = 0.012;
/** One flap's fall, in seconds. */
const STEP = 0.085;
/** When the first page is sent. */
const FIRST_PAGE_AT = 0.4;
const FOV = 45;

/** The order of the flaps on every drum. */
const CHARSET = ' ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789.:-/\'>,!?&+()#%=*"<@$'
    + '\uE000\uE001\uE002\uE003\uE004\uE005\uE006' + '\uE0FF';
/**
 * The picture flap, last on every drum: each drum's shows its own piece of
 * an uploaded picture, so a page of them, `{i}`, assembles the picture
 * when the board settles. Without a picture it is blank.
 */
const IMAGE = '\uE0FF';
/** `{red}`, `{green}`… as the colour tiles' characters; other braces stay. */
/**
 * Ink colours for the letters, written `{ink:red}…{ink}` and picked in the
 * board editor: [name, sRGB], ink k + 1 (0 is the style's own). The same as
 * the native example's INKS.
 */
const INKS = [
    ['red', [222, 58, 52]], ['orange', [240, 140, 40]], ['yellow', [246, 206, 52]], ['green', [64, 186, 96]],
    ['blue', [70, 140, 230]], ['violet', [160, 100, 220]], ['white', [246, 244, 238]], ['black', [22, 22, 26]],
];
/**
 * A letter's look is its ink and its background, the flap it is printed on
 * (each 0 for the style's own, else 1 + an INKS index), taken together as
 * one "ink" k = ink + INK_KINDS · background. A letter in look k is its own
 * character, U+E100 + SLOT·k + its place on the drum; the board, the atlas
 * and a `.usdz` treat every look as an ink of its own.
 */
const INK_BASE = 0xe100;
const SLOT = 72;
const INK_KINDS = INKS.length + 1;
const inkLook = (ink, paper) => ink + INK_KINDS * paper;
const inkPart = (k) => k % INK_KINDS;
const paperPart = (k) => Math.floor(k / INK_KINDS);
/**
 * `c` (a drum character) in look `ink`; tiles and the picture have none,
 * and a blank has only a background.
 */
function inked(c, ink) {
    const g = CHARSET.indexOf(c);
    const first = paperPart(ink) ? 0 : 1;
    return ink > 0 && g >= first && g < GLYPHS ? String.fromCharCode(INK_BASE + SLOT * ink + g) : c;
}
/** A drum character's place on the drum, and its ink (0: the style's). */
/** How many pictures a board can hold: the picture flap's "inks". */
const MAX_PICTURES = 16;
/** How many places pictures and emoji can be shown in, over all the pages. */
const MAX_PLACEMENTS = 80;
const INK_END = INK_BASE + SLOT * Math.max(MAX_PICTURES, INK_KINDS * INK_KINDS);
function glyphOf(c) {
    const code = c.charCodeAt(0);
    return code >= INK_BASE + SLOT && code < INK_END ? (code - INK_BASE) % SLOT : Math.max(0, CHARSET.indexOf(c));
}
function inkOf(c) {
    const code = c.charCodeAt(0);
    return code >= INK_BASE + SLOT && code < INK_END ? Math.floor((code - INK_BASE) / SLOT) : 0;
}
/**
 * Picture `k` (from 0) on the picture flap: its "ink" is which picture,
 * so moving from one picture page to the next repaints the drums as a new
 * ink does (and swaps flaps in a `.usdz`). The first is plain IMAGE.
 */
function pictureChar(k) {
    return k > 0 ? String.fromCharCode(INK_BASE + SLOT * k + CHARSET.length - 1) : IMAGE;
}
/** `{ink:red}` to `{ink}` (or the page's end): the letters between in that ink. */
function applyInk(text) {
    let [ink, paper] = [0, 0];
    return text.replace(/\{(ink|bg)(?::(\w+))?\}|[^{]+|\{/gi, (m, kind, name) => {
        if (kind) {
            const k = name ? INKS.findIndex(([n]) => n === name.toLowerCase()) + 1 : 0;
            if (kind.toLowerCase() === 'ink') ink = k;
            else paper = k;
            return '';
        }
        const k = inkLook(ink, paper);
        return k ? [...m].map((c) => {
            if (/[\n|\[\]]/.test(c)) return c;
            // An emoji takes the background (an ink is nothing to it).
            const emoji = emojiOf(c);
            return emoji ? emojiChar(emoji.e, paperPart(k)) : inked(drumChar(c), k);
        }).join('') : m;
    });
}

function colourTiles(text) {
    return TILES.reduce((t, [name], i) => t.replaceAll(`{${name}}`, String.fromCharCode(0xe000 + i)), text)
        .replace(/\{i(?:mage)?(?::(\d+))?\}/gi, (_, k) => pictureChar(Math.max(0, Number(k || 1) - 1)));
}

/** 5×7 dot patterns in CHARSET order, one number a row, leftmost dot in bit 4. */
const FONT = [
    [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00], // space
    [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11], // A
    [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E], // B
    [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E], // C
    [0x1E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x1E], // D
    [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F], // E
    [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10], // F
    [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F], // G
    [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11], // H
    [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E], // I
    [0x07, 0x02, 0x02, 0x02, 0x02, 0x12, 0x0C], // J
    [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11], // K
    [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F], // L
    [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11], // M
    [0x11, 0x11, 0x19, 0x15, 0x13, 0x11, 0x11], // N
    [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E], // O
    [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10], // P
    [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D], // Q
    [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11], // R
    [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E], // S
    [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04], // T
    [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E], // U
    [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04], // V
    [0x11, 0x11, 0x11, 0x15, 0x15, 0x15, 0x0A], // W
    [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11], // X
    [0x11, 0x11, 0x11, 0x0A, 0x04, 0x04, 0x04], // Y
    [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F], // Z
    [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E], // 0
    [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E], // 1
    [0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F], // 2
    [0x1F, 0x02, 0x04, 0x02, 0x01, 0x11, 0x0E], // 3
    [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02], // 4
    [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E], // 5
    [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E], // 6
    [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08], // 7
    [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E], // 8
    [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C], // 9
    [0x00, 0x00, 0x00, 0x00, 0x00, 0x0C, 0x0C], // .
    [0x00, 0x0C, 0x0C, 0x00, 0x0C, 0x0C, 0x00], // :
    [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00], // -
    [0x00, 0x01, 0x02, 0x04, 0x08, 0x10, 0x00], // /
    [0x0C, 0x04, 0x08, 0x00, 0x00, 0x00, 0x00], // '
    [0x08, 0x04, 0x02, 0x01, 0x02, 0x04, 0x08], // >
    [0x00, 0x00, 0x00, 0x00, 0x0C, 0x04, 0x08], // ,
    [0x04, 0x04, 0x04, 0x04, 0x04, 0x00, 0x04], // !
    [0x0E, 0x11, 0x01, 0x02, 0x04, 0x00, 0x04], // ?
    [0x0C, 0x12, 0x14, 0x08, 0x15, 0x12, 0x0D], // &
    [0x00, 0x04, 0x04, 0x1F, 0x04, 0x04, 0x00], // +
    [0x02, 0x04, 0x08, 0x08, 0x08, 0x04, 0x02], // (
    [0x08, 0x04, 0x02, 0x02, 0x02, 0x04, 0x08], // )
    [0x0A, 0x0A, 0x1F, 0x0A, 0x1F, 0x0A, 0x0A], // #
    [0x18, 0x19, 0x02, 0x04, 0x08, 0x13, 0x03], // %
    [0x00, 0x00, 0x1F, 0x00, 0x1F, 0x00, 0x00], // =
    [0x00, 0x04, 0x15, 0x0E, 0x15, 0x04, 0x00], // *
    [0x0A, 0x0A, 0x0A, 0x00, 0x00, 0x00, 0x00], // "
    [0x02, 0x04, 0x08, 0x10, 0x08, 0x04, 0x02], // <
    [0x0E, 0x11, 0x01, 0x0D, 0x15, 0x15, 0x0E], // @
    [0x04, 0x0F, 0x14, 0x0E, 0x05, 0x1E, 0x04], // $
];


/** Flap colours: [paper, ink] in sRGB bytes. */
/**
 * The board's styles: the flaps' colour and the letters' (sRGB 0–255), and
 * the frame's colour, metalness and roughness. Kept in step with the native
 * example's STYLES.
 */
const STYLES = {
    classic: { flap: [30, 30, 33], ink: [240, 236, 224], frame: 0x0b0b0d, metalness: 0, roughness: 0.8 },
    black: { flap: [16, 16, 18], ink: [250, 250, 248], frame: 0x060607, metalness: 0.1, roughness: 0.3 },
    white: { flap: [234, 232, 226], ink: [22, 22, 26], frame: 0xcfccc5, metalness: 0, roughness: 0.5 },
    inverse: { flap: [232, 229, 220], ink: [26, 26, 30], frame: 0x0b0b0d, metalness: 0, roughness: 0.8 },
    amber: { flap: [24, 22, 20], ink: [255, 176, 40], frame: 0x0b0b0d, metalness: 0, roughness: 0.8 },
    navy: { flap: [26, 34, 52], ink: [250, 212, 70], frame: 0x10182a, metalness: 0, roughness: 0.7 },
    silver: { flap: [38, 40, 44], ink: [236, 236, 234], frame: 0xb4b8be, metalness: 1, roughness: 0.32 },
    red: { flap: [168, 26, 30], ink: [250, 244, 236], frame: 0x1c0a0b, metalness: 0, roughness: 0.7 },
    green: { flap: [14, 88, 58], ink: [246, 244, 236], frame: 0x0a1f16, metalness: 0, roughness: 0.7 },
};




/**
 * A glyph as rounded strokes: every lit dot a disc, joined to its lit
 * neighbours by capsules, diagonals only where no corner dot already turns
 * it. Ink coverage per texel, 0–1, top row first.
 */
function glyphCoverage(rows) {
    const lit = (c, r) => c >= 0 && c < 5 && r >= 0 && r < 7 && ((rows[r] >> (4 - c)) & 1) === 1;
    const spacing = 13 * DETAIL;
    const x0 = (TEX_W - 4 * spacing) / 2;
    const y0 = (TEX_H - 6 * spacing) / 2;
    const centre = (c, r) => [x0 + c * spacing, y0 + r * spacing];
    const segments = [];
    for (let r = 0; r < 7; r++) {
        for (let c = 0; c < 5; c++) {
            if (!lit(c, r)) continue;
            segments.push([...centre(c, r), ...centre(c, r)]);
            for (const [dc, dr] of [[1, 0], [0, 1], [1, 1], [-1, 1]]) {
                if (!lit(c + dc, r + dr)) continue;
                if (dc !== 0 && dr !== 0 && (lit(c + dc, r) || lit(c, r + dr))) continue;
                segments.push([...centre(c, r), ...centre(c + dc, r + dr)]);
            }
        }
    }

    // Distance to the nearest stroke, visiting only the texels each stroke
    // can reach.
    const radius = 4.2 * DETAIL;
    const reach = radius + 1;
    const dist = new Float32Array(TEX_W * TEX_H).fill(Infinity);
    for (const [ax, ay, bx, by] of segments) {
        const dx = bx - ax;
        const dy = by - ay;
        const len2 = dx * dx + dy * dy;
        const xa = Math.max(0, Math.floor(Math.min(ax, bx) - reach));
        const xb = Math.min(TEX_W - 1, Math.ceil(Math.max(ax, bx) + reach));
        const ya = Math.max(0, Math.floor(Math.min(ay, by) - reach));
        const yb = Math.min(TEX_H - 1, Math.ceil(Math.max(ay, by) + reach));
        for (let y = ya; y <= yb; y++) {
            for (let x = xa; x <= xb; x++) {
                const fx = x + 0.5;
                const fy = y + 0.5;
                const t = len2 > 0 ? Math.min(1, Math.max(0, ((fx - ax) * dx + (fy - ay) * dy) / len2)) : 0;
                const d = Math.hypot(fx - ax - t * dx, fy - ay - t * dy);
                const i = y * TEX_W + x;
                if (d < dist[i]) dist[i] = d;
            }
        }
    }
    const cover = new Float32Array(TEX_W * TEX_H);
    for (let i = 0; i < cover.length; i++) cover[i] = Math.min(1, Math.max(0, radius + 0.5 - dist[i]));
    return cover;
}

const COVERAGE_DOTS = [...FONT.map(glyphCoverage), ...TILES.map(() => new Float32Array(TEX_W * TEX_H)), new Float32Array(TEX_W * TEX_H)];

const TILE_W = TEX_W + 2 * PAD;
const TILE_H = HALF_H + 2 * PAD;
// The atlas grows with a picture's pieces, kept squarish so a big board's
// stays inside a GPU's texture limits.
let ATLAS_COLS = 12;
let ATLAS_W = ATLAS_COLS * TILE_W;
let ATLAS_H = Math.ceil((CHARSET.length * 2) / ATLAS_COLS) * TILE_H;
/**
 * Where each picture placement's tiles are: its region on the board, the
 * board's columns, its scale, and each tile's top-left (two a cell, in
 * reading order).
 */
let atlasPictureRects = [];

/**
 * The atlas's size for `glyphTiles` glyph tiles in a grid, and the picture
 * placements' tiles (each its own size) on shelves below; sets
 * atlasPictureRects.
 */
function layoutAtlas(glyphTiles, pictures, inks) {
    let area = glyphTiles * TILE_W * TILE_H;
    let widest = 0;
    const size = (p) => [p.scale * TEX_W + 2 * PAD, p.scale * HALF_H + 2 * PAD];
    for (const p of pictures) {
        const [tw, th] = size(p);
        area += 2 * p.slices.length * tw * th;
        widest = Math.max(widest, tw);
    }
    const cols = Math.max(12, Math.ceil(Math.sqrt(area) / TILE_W));
    const w = Math.max(cols * TILE_W, widest);
    let [x, y, shelf] = [0, Math.ceil(glyphTiles / cols) * TILE_H, 0];
    const rects = pictures.map((p) => {
        const [tw, th] = size(p);
        const at = [];
        for (let i = 0; i < 2 * p.slices.length; i++) {
            if (x + tw > w) [x, y, shelf] = [0, y + shelf, 0];
            at.push([x, y]);
            x += tw;
            shelf = Math.max(shelf, th);
        }
        return { region: p.region, cols: p.cols, scale: p.scale, at };
    });
    return { cols, w, h: y + shelf, rects, inks };
}

/** The layout the board's UVs are read from, made current. */
function useLayout(l) {
    [ATLAS_COLS, ATLAS_W, ATLAS_H, atlasPictureRects, atlasInks] = [l.cols, l.w, l.h, l.rects, l.inks];
}
/** The inks the atlas has a set of glyphs in, in order (0, the style's, first). */
let atlasInks = [0];
/** The inks a board's pages use. */
function inksUsed(pages) {
    const used = new Set([0]);
    // Letters' inks; a picture's number is no ink.
    for (const p of pages) for (const row of p) for (const c of row) if (glyphOf(c) < GLYPHS) used.add(inkOf(c));
    return [...used].sort((a, b) => a - b);
}

/**
 * Each place a picture is shown: on each page, the rectangle of cells that
 * show picture j becomes a placement [j, [r0, c0, r1, c1]] of its own, cut
 * to fit that rectangle — so one picture can fill a block on one page and
 * the whole board on another. The pages come back with each picture cell
 * naming its placement (as its "ink"), and the placements in order. The
 * same as the native `place_pictures`.
 */
function placePictures(pages) {
    const placements = [];
    const ids = new Map();
    // Cells showing a picture group by picture; an emoji is a cell of its own.
    const group = (j, r, k) => (j >= EMOJI_SOURCE ? `${j}@${r},${k}` : `${j}`);
    const out = pages.map((page) => {
        const boxes = new Map();
        page.forEach((row, r) => [...row].forEach((c, k) => {
            if (glyphOf(c) !== CHARSET.length - 1) return;
            const j = inkOf(c);
            const key = group(j, r, k);
            const g = boxes.get(key)?.[1];
            boxes.set(key, [j, g ? [Math.min(g[0], r), Math.min(g[1], k), Math.max(g[2], r), Math.max(g[3], k)] : [r, k, r, k]]);
        }));
        if (!boxes.size) return page;
        const at = new Map();
        for (const [key, [j, box]] of boxes) {
            const id = `${j}:${box}`;
            if (!ids.has(id) && placements.length < MAX_PLACEMENTS) {
                ids.set(id, placements.length);
                placements.push([j, box]);
            }
            at.set(key, ids.get(id) ?? 0);
        }
        return page.map((row, r) => [...row].map((c, k) => (glyphOf(c) === CHARSET.length - 1 ? pictureChar(at.get(group(inkOf(c), r, k))) : c)).join(''));
    });
    return { pages: out, placements };
}

/**
 * Emoji: each one met becomes a picture of its own, drawn by the browser on
 * a flap (see emojiTile), its number EMOJI_SOURCE on in the pictures' "ink"
 * so it never meets the pictures added; the board only has to place it.
 */
const EMOJI_SOURCE = 40;
const EMOJIS = [];
const EMOJI = /[0-9#*]\uFE0F?\u20E3|\p{Extended_Pictographic}(?:\uFE0F|\p{Emoji_Modifier}|\u200D\p{Extended_Pictographic}\uFE0F?|[\u{E0020}-\u{E007F}])*|[\u{1F1E6}-\u{1F1FF}]{2}/gu;
/** The character for an emoji on a background (0: the style's flap). */
function emojiChar(e, paper = 0) {
    let k = EMOJIS.findIndex((x) => x.e === e && x.paper === paper);
    if (k < 0) {
        if (EMOJIS.length >= MAX_PLACEMENTS - EMOJI_SOURCE) return ' ';
        k = EMOJIS.push({ e, paper }) - 1;
    }
    return pictureChar(EMOJI_SOURCE + k);
}
/** Text with each emoji as its picture's character. */
function emojify(text, paper = 0) {
    // Selectors and joiners left over from a sequence show nothing.
    return text.replace(EMOJI, (e) => emojiChar(e, paper)).replace(/[\uFE0E\uFE0F\u200D\u20E3]/g, '');
}
/** The emoji (and its background) a picture character stands for, if it is one. */
const emojiOf = (c) => (glyphOf(c) === CHARSET.length - 1 && inkOf(c) >= EMOJI_SOURCE ? EMOJIS[inkOf(c) - EMOJI_SOURCE] : null);
/**
 * An emoji on a flap in a style: the flap's own colour, the emoji most of
 * the cap height across the slit, RGBA top-down, TEX_W × TEX_H, for the
 * atlas to print as a picture.
 */
function emojiTile({ e: emoji, paper }, theme) {
    const canvas = new OffscreenCanvas(TEX_W, TEX_H);
    const ctx = canvas.getContext('2d', { willReadFrequently: true });
    const flap = paper ? INKS[paper - 1][1] : (STYLES[theme] ?? STYLES.classic).flap;
    ctx.fillStyle = `rgb(${flap.join(',')})`;
    ctx.fillRect(0, 0, TEX_W, TEX_H);
    const px = Math.round(TEX_W * 0.95);
    ctx.font = `${px}px "Apple Color Emoji", "Segoe UI Emoji", "Noto Color Emoji", sans-serif`;
    ctx.textAlign = 'center';
    ctx.textBaseline = 'middle';
    // Centred on the ink, not the line box: emoji fonts sit high.
    const m = ctx.measureText(emoji);
    const mid = (m.actualBoundingBoxDescent - m.actualBoundingBoxAscent) / 2;
    ctx.fillText(emoji, TEX_W / 2, TEX_H / 2 - mid);
    return ctx.getImageData(0, 0, TEX_W, TEX_H).data;
}

/** How many texels a picture placement may have, and all of them together. */
const PICTURE_BUDGET = 3e6;
const PICTURES_CAP = 16e6;
/**
 * The scale of each picture placement's tiles over a glyph's (1–4), from
 * how many cells it covers: a picture on one cell gets 4× the texels each
 * way, one across the whole board 1×, so a small picture is as sharp as a
 * big one. All together stay under PICTURES_CAP, so the atlas fits a GPU.
 * The same as the native `picture_scales`.
 */
function pictureScales(cells) {
    const per = TEX_W * TEX_H;
    // ¼ and ½ for a picture over many cells, which are small on screen
    // anyway, then 1× to 4×. (0 cells: an emoji, drawn at 1×, taking none of
    // the budget.)
    const STEPS = [0.25, 0.5, 1, 2, 3, 4];
    const fit = (s) => [...STEPS].reverse().find((q) => q <= s) ?? 0.25;
    const scales = cells.map((m) => (m ? fit(Math.sqrt(PICTURE_BUDGET / (m * per))) : 1));
    const total = () => cells.reduce((sum, m, k) => sum + m * per * scales[k] ** 2, 0);
    while (total() > PICTURES_CAP && scales.some((v) => v > 0.25)) {
        const k = scales.indexOf(Math.max(...scales));
        scales[k] = fit(scales[k] - 0.01);
    }
    return scales;
}

/**
 * A picture cut into the cells of its region ([r0, c0, r1, c1]): drawn to
 * cover the region, cropping what doesn't fit, then each cell's flap-sized
 * piece in reading order, RGBA top-down, `scale` × TEX_W by `scale` × TEX_H.
 * The gaps between cells take their share, as on a real board. The same as
 * the native `picture_slices`.
 */
function pictureSlices(bitmap, region, scale = 1) {
    const [r0, c0, r1, c1] = region;
    const [tw, th] = [scale * TEX_W, scale * TEX_H];
    const [ux, uy] = [tw / CELL_W, th / CELL_H];
    const [w, h] = [Math.round((c1 - c0 + 1) * PITCH_X * ux), Math.round((r1 - r0 + 1) * PITCH_Y * uy)];
    const canvas = new OffscreenCanvas(w, h);
    const ctx = canvas.getContext('2d', { willReadFrequently: true });
    ctx.imageSmoothingQuality = 'high';
    const k = Math.max(w / bitmap.width, h / bitmap.height);
    ctx.drawImage(bitmap, (w - bitmap.width * k) / 2, (h - bitmap.height * k) / 2, bitmap.width * k, bitmap.height * k);
    const [gx, gy] = [((PITCH_X - CELL_W) / 2) * ux, ((PITCH_Y - CELL_H) / 2) * uy];
    const slices = [];
    for (let r = r0; r <= r1; r++) {
        for (let c = c0; c <= c1; c++) {
            slices.push(ctx.getImageData(Math.round((c - c0) * PITCH_X * ux + gx), Math.round((r - r0) * PITCH_Y * uy + gy), tw, th).data);
        }
    }
    return slices;
}

/**
 * Fonts the browser can draw, as CSS: the board measures the capitals on an
 * `H` and sizes every glyph alike. `null` is the built-in dot font.
 */
const FONTS = {
    dots: null,
    sans: '700 {px}px "Helvetica Neue", Helvetica, Arial, sans-serif',
    narrow: '700 {px}px "Arial Narrow", "Roboto Condensed", "Helvetica Neue", sans-serif',
    din: '600 {px}px "DIN Alternate", "D-DIN", Bahnschrift, "Helvetica Neue", sans-serif',
    // Apple's system face, SF Pro, reached by its CSS names; elsewhere the
    // platform's own UI font.
    sf: '700 {px}px -apple-system, BlinkMacSystemFont, "SF Pro Display", "SF Pro", system-ui, sans-serif',
    mono: '700 {px}px "SF Mono", Menlo, Consolas, monospace',
    serif: '700 {px}px Georgia, "Times New Roman", serif',
};

/**
 * Ink coverage for every flap in CHARSET order, from a CSS font: its cap
 * height 60% of the flap, centred, squeezed across if it is too wide.
 */
function canvasCoverage(css) {
    const canvas = new OffscreenCanvas(TEX_W, TEX_H);
    const ctx = canvas.getContext('2d', { willReadFrequently: true });
    const probe = 100;
    ctx.font = css.replace('{px}', probe);
    const h = ctx.measureText('H');
    const px = (probe * TEX_H * 0.6) / (h.actualBoundingBoxAscent || probe * 0.7);
    ctx.font = css.replace('{px}', px.toFixed(2));
    const cap = ctx.measureText('H').actualBoundingBoxAscent;
    return [...CHARSET].map((c) => {
        ctx.setTransform(1, 0, 0, 1, 0, 0);
        ctx.clearRect(0, 0, TEX_W, TEX_H);
        // A blank or a colour tile has no ink.
        if (c === ' ' || c >= '\uE000') return new Float32Array(TEX_W * TEX_H);
        const m = ctx.measureText(c);
        const ink = m.actualBoundingBoxLeft + m.actualBoundingBoxRight;
        const squeeze = Math.min(1, (TEX_W * 0.86) / Math.max(1, ink));
        const mid = (m.actualBoundingBoxRight - m.actualBoundingBoxLeft) / 2;
        ctx.setTransform(squeeze, 0, 0, 1, TEX_W / 2 - mid * squeeze, 0);
        ctx.fillStyle = '#fff';
        ctx.fillText(c, 0, TEX_H / 2 + cap / 2);
        const alpha = ctx.getImageData(0, 0, TEX_W, TEX_H).data;
        const cover = new Float32Array(TEX_W * TEX_H);
        for (let i = 0; i < cover.length; i++) cover[i] = alpha[i * 4 + 3] / 255;
        return cover;
    });
}

/** Glyph coverage for a font key, or the family name of a font loaded here. */
function fontCoverage(font) {
    if (font === 'dots' || !font) return COVERAGE_DOTS;
    return canvasCoverage(FONTS[font] ?? `700 {px}px "${font}", sans-serif`);
}

/**
 * A font file as a family of its own. Its weight is declared as the whole
 * range, so asking for bold draws the face as it is rather than a bold the
 * browser fakes by thickening it.
 */
async function loadFace(family, source) {
    const face = new FontFace(family, source, { weight: '1 1000' });
    await face.load();
    document.fonts.add(face);
    return family;
}

/**
 * The MIT Media Lab Font (github.com/nataliyakosmyna/mlfont), a 7×7 grid
 * typeface by Nataliya Kosmyna and Eugene Hauptmann under CC BY-NC-SA 4.0. It
 * is fetched from its repository when picked rather than shipped here, where
 * the licence would not fit.
 */
const MLFONT = {
    url: (weight) => `https://raw.githubusercontent.com/nataliyakosmyna/mlfont/main/dist/MITMediaLabFont-${weight}.ttf`,
    credit: 'MIT Media Lab Font by Nataliya Kosmyna and Eugene Hauptmann, CC BY-NC-SA 4.0',
};

/** Coverage for a font menu value, fetching the Media Lab font's weights. */
async function coverageFor(value) {
    const ml = /^mlfont-(\w+)$/.exec(value);
    if (!ml) return fontCoverage(value);
    const weight = ml[1][0].toUpperCase() + ml[1].slice(1);
    return fontCoverage(await loadFace(`MLFont ${weight}`, `url(${MLFONT.url(weight)})`));
}

/**
 * Every glyph half in one texture, in a style's colours, so the board draws
 * with one material: tile `2 * glyph + half`, in rows of ATLAS_COLS, each
 * painted by flapTexel.
 */
/**
 * The workers that paint atlas tiles (flipboard-paint-worker.js): one per
 * core but one, up to six, made the first time they are wanted; null where
 * module workers can't be had, and the page paints them itself.
 */
let pool;
function paintPool() {
    if (pool !== undefined) return pool;
    try {
        const n = Math.max(1, Math.min(6, (navigator.hardwareConcurrency || 2) - 1));
        const workers = Array.from({ length: n }, () => new Worker('/web/examples/flipboard-paint-worker.js', { type: 'module' }));
        const waiting = new Map();
        let next = 0;
        for (const w of workers) {
            w.onmessage = ({ data: { id, tile } }) => {
                waiting.get(id)?.resolve(tile);
                waiting.delete(id);
            };
            // A worker that fails: the page paints from here on, and what
            // was waiting is painted here, a tile a task so the page keeps
            // answering.
            w.onerror = (e) => {
                console.warn('flipboard: a paint worker failed, painting on the page instead:', e.message ?? e);
                pool = null;
                for (const w2 of workers) w2.terminate();
                for (const { resolve, job } of waiting.values()) setTimeout(() => resolve(paintJob(job)), 0);
                waiting.clear();
            };
        }
        pool = {
            // Round the workers in turn; each answers in the order it's asked.
            paint: (job) => new Promise((resolve) => {
                if (pool === null) return setTimeout(() => resolve(paintJob(job)), 0);
                const id = next++;
                waiting.set(id, { resolve, job });
                workers[id % workers.length].postMessage({ id, job });
            }),
        };
    } catch {
        pool = null;
    }
    return pool;
}

/**
 * Painted tiles, kept: a letter in a look, or a piece of a picture or an
 * emoji, painted once and copied into every atlas after, so a new atlas
 * costs only the tiles it hasn't had before.
 */
const TILES_PAINTED = new Map();
/** At most this much kept (about two sets of letters), the oldest let go. */
const TILE_CACHE_BYTES = 48 << 20;
let tileBytes = 0;
const objectIds = new WeakMap();
let nextObjectId = 1;
/** A number for an object (a coverage set, a picture), for cache keys. */
const idOf = (o) => {
    if (!objectIds.has(o)) objectIds.set(o, nextObjectId++);
    return objectIds.get(o);
};


/**
 * The flaps' maps: a set of the glyphs for each look in use, then each
 * picture placement's pieces ({ cols, region, scale, slices, key }, see
 * slices()). Tiles already painted are copied; new ones are painted, and
 * every so often the page gets a turn (`pause`, awaited), so a big atlas
 * doesn't freeze it. Returns the pixels and the layout they go with, which
 * the caller makes current (useLayout) when the maps are in use.
 */
async function atlasPixels(coverage, theme, pictures = [], inks = [0], pause = null) {
    pictures = pictures ?? [];
    const style = STYLES[theme] ?? STYLES.classic;
    const layout = layoutAtlas(coverage.length * 2 * inks.length, pictures, inks);
    const { cols, w, h } = layout;
    const color = new Uint8Array(w * h * 4);
    const normal = new Uint8Array(w * h * 4);
    const rough = new Uint8Array(w * h * 4);
    // A kept tile unpacked into the maps at (tx, ty).
    const blit = ({ W, H, packed: p }, tx, ty) => {
        for (let r = 0; r < H; r++) {
            let o = ((ty + r) * w + tx) * 4;
            for (let i = r * W * 6, end = i + W * 6; i < end; i += 6, o += 4) {
                color[o] = p[i];
                color[o + 1] = p[i + 1];
                color[o + 2] = p[i + 2];
                color[o + 3] = 255;
                const [nx, ny] = [p[i + 3] / 127.5 - 1, p[i + 4] / 127.5 - 1];
                normal[o] = p[i + 3];
                normal[o + 1] = p[i + 4];
                normal[o + 2] = Math.round((Math.sqrt(Math.max(0, 1 - nx * nx - ny * ny)) * 0.5 + 0.5) * 255);
                normal[o + 3] = 255;
                rough[o] = 255;
                rough[o + 1] = p[i + 5];
                rough[o + 3] = 255;
            }
        }
    };
    // Every tile the atlas needs, and where it goes: kept ones are copied
    // in, new ones painted by the workers all at once (or here, a slice at
    // a time, without them).
    const jobs = [];
    const cov = idOf(coverage);
    for (const [set, ink] of inks.entries()) {
        // A look's ink, and the flap it is printed on.
        const [ki, kp] = [inkPart(ink), paperPart(ink)];
        const inkStyle = { ...style, ...(ki ? { ink: INKS[ki - 1][1] } : {}), ...(kp ? { flap: INKS[kp - 1][1] } : {}) };
        for (const [g, cover] of coverage.entries()) {
            for (let half = 0; half < 2; half++) {
                const k = 2 * (set * coverage.length + g) + half;
                jobs.push({
                    key: `g|${cov}|${theme}|${ink}|${g}|${half}`,
                    at: [(k % cols) * TILE_W, Math.floor(k / cols) * TILE_H],
                    job: { kind: 'g', style: inkStyle, cover, g, half },
                });
            }
        }
    }
    // Each cell's piece of each picture, a flap's two halves, at the
    // placement's scale: painted as a glyph's flap, sampled at fine steps.
    for (const [j, p] of pictures.entries()) {
        const [r0, c0, , c1] = p.region;
        const across = c1 - c0 + 1;
        for (const [i, px] of p.slices.entries()) {
            const cell = (r0 + Math.floor(i / across)) * p.cols + c0 + (i % across);
            for (let half = 0; half < 2; half++) {
                jobs.push({
                    key: `p|${p.key}|${theme}|${cell}|${i}|${half}`,
                    at: layout.rects[j].at[2 * i + half],
                    job: { kind: 'p', style, px, sc: p.scale, seed: 2 * (coverage.length + cell) + half, half },
                });
            }
        }
    }
    const keep = (key, t) => {
        tileBytes += t.packed.length;
        TILES_PAINTED.set(key, t);
        for (const [k, old] of TILES_PAINTED) {
            if (tileBytes <= TILE_CACHE_BYTES) break;
            tileBytes -= old.packed.length;
            TILES_PAINTED.delete(k);
        }
    };
    const fresh = [];
    for (const { key, at, job } of jobs) {
        const t = TILES_PAINTED.get(key);
        if (!t) {
            fresh.push({ key, at, job });
            continue;
        }
        // Most recently used last, so the oldest go first.
        TILES_PAINTED.delete(key);
        TILES_PAINTED.set(key, t);
        blit(t, ...at);
    }
    const workers = paintPool();
    if (workers) {
        await Promise.all(fresh.map(async ({ key, at, job }) => {
            const t = await workers.paint(job);
            keep(key, t);
            blit(t, ...at);
        }));
    } else {
        let since = performance.now();
        for (const { key, at, job } of fresh) {
            if (pause && performance.now() - since > 25) {
                await pause();
                since = performance.now();
            }
            const t = paintJob(job);
            keep(key, t);
            blit(t, ...at);
        }
    }
    return { color, normal, rough, layout };
}

/** A top-down image as a texture. DataTexture rows run bottom-up, as in three.js. */
function imageTexture(px, srgb, w, h) {
    // Flipped in place: the painted pixels aren't wanted after.
    const row = w * 4;
    const swap = new Uint8Array(row);
    for (let y = 0; y < h >> 1; y++) {
        const [a, b] = [y * row, (h - 1 - y) * row];
        swap.set(px.subarray(a, a + row));
        px.copyWithin(a, b, b + row);
        px.set(swap, b);
    }
    const texture = srgb ? new THREE.DataTexture(px, w, h, 'srgb') : new THREE.DataTexture(px, w, h);
    // The renderer keeps its own copy; the shim's JavaScript one is never
    // read again, so it needn't stay in memory as well.
    texture.image = { data: null, width: w, height: h };
    return texture;
}

/** The flaps' colour, normal and roughness maps. */
async function atlasTextures(coverage, theme, pictures = [], inks = [0], pause = null) {
    const { color, normal, rough, layout } = await atlasPixels(coverage, theme, pictures, inks, pause);
    const [w, h] = [layout.w, layout.h];
    return { map: imageTexture(color, true, w, h), normalMap: imageTexture(normal, false, w, h), roughnessMap: imageTexture(rough, false, w, h), layout };
}

/** Top-down RGBA as PNG bytes, made smaller to `[nw, nh]` if given. */
async function pngBytesOf(px, w, h, [nw, nh] = [w, h]) {
    let canvas = new OffscreenCanvas(w, h);
    canvas.getContext('2d').putImageData(new ImageData(new Uint8ClampedArray(px.buffer, px.byteOffset, px.byteLength), w, h), 0, 0);
    if (nw !== w || nh !== h) {
        const small = new OffscreenCanvas(nw, nh);
        const ctx = small.getContext('2d');
        ctx.imageSmoothingQuality = 'high';
        ctx.drawImage(canvas, 0, 0, nw, nh);
        canvas = small;
    }
    return new Uint8Array(await (await canvas.convertToBlob({ type: 'image/png' })).arrayBuffer());
}

/**
 * Only the tiles `quads` use, packed into a small atlas of their own, and
 * the quads' UVs moved to match: a `.usdz` carries the flaps its drums show
 * rather than the board's whole atlas (every symbol, every ink, every
 * picture's every piece). `full` is atlasPixels' maps at the current layout.
 * The same as the native `compact_atlas`.
 */
function compactAtlas(full, quads) {
    // A quad's tile, gutters and all, from its UVs: tiles differ in size.
    const tileOf = (uv) => {
        const [x, y] = [Math.round(uv[0] * ATLAS_W) - PAD, Math.round((1 - uv[2]) * ATLAS_H) - PAD];
        const [w, h] = [Math.round((uv[1] - uv[0]) * ATLAS_W) + 2 * PAD, Math.round((uv[2] - uv[3]) * ATLAS_H) + 2 * PAD];
        return [x, y, w, h];
    };
    const tiles = new Map();
    let area = 0;
    let widest = 0;
    for (const q of quads) {
        const r = tileOf(q.uv);
        const k = String(r);
        if (tiles.has(k)) continue;
        tiles.set(k, { r, at: null });
        area += r[2] * r[3];
        widest = Math.max(widest, r[2]);
    }
    // On shelves, tallest first so a shelf wastes little.
    const w = Math.max(widest, Math.ceil(Math.sqrt(area)));
    let [x, y, shelf] = [0, 0, 0];
    for (const t of [...tiles.values()].sort((p, q) => q.r[3] - p.r[3])) {
        if (x + t.r[2] > w) [x, y, shelf] = [0, y + shelf, 0];
        t.at = [x, y];
        x += t.r[2];
        shelf = Math.max(shelf, t.r[3]);
    }
    const h = Math.max(1, y + shelf);
    const out = { w, h, color: new Uint8Array(w * h * 4), normal: new Uint8Array(w * h * 4), rough: new Uint8Array(w * h * 4) };
    for (const { r: [sx, sy, tw, th], at: [nx, ny] } of tiles.values()) {
        for (const map of ['color', 'normal', 'rough']) {
            for (let r = 0; r < th; r++) {
                const from = ((sy + r) * ATLAS_W + sx) * 4;
                out[map].set(full[map].subarray(from, from + tw * 4), ((ny + r) * w + nx) * 4);
            }
        }
    }
    for (const q of quads) {
        const { r: [, , tw, th], at: [ax, ay] } = tiles.get(String(tileOf(q.uv)));
        const [nx, ny] = [ax + PAD, ay + PAD];
        q.uv = [nx / w, (nx + tw - 2 * PAD) / w, 1 - ny / h, 1 - (ny + th - 2 * PAD) / h];
    }
    return out;
}

/** The maps as PNG bytes, for the USDZ. */
async function atlasPngs(coverage, theme, pictures = [], inks = [0]) {
    const png = async (px) => {
        const canvas = new OffscreenCanvas(ATLAS_W, ATLAS_H);
        canvas.getContext('2d').putImageData(new ImageData(new Uint8ClampedArray(px.buffer), ATLAS_W, ATLAS_H), 0, 0);
        return new Uint8Array(await (await canvas.convertToBlob({ type: 'image/png' })).arrayBuffer());
    };
    const { color, normal, rough, layout } = await atlasPixels(coverage, theme, pictures, inks);
    useLayout(layout);
    return { color: await png(color), normal: await png(normal), rough: await png(rough) };
}

function atlasTile(k) {
    return [(k % ATLAS_COLS) * TILE_W, Math.floor(k / ATLAS_COLS) * TILE_H];
}

/** A glyph half's UVs: [u0, u1, vTop, vBottom]. */
function atlasUv(glyph, bottom, cell = 0, ink = 0) {
    // The picture flap is each cell's own piece, when there is a picture; a
    // glyph is in its ink's set, when the atlas has one.
    const set = glyph < GLYPHS ? Math.max(0, atlasInks.indexOf(ink)) : 0;
    const p = glyph === CHARSET.length - 1 ? atlasPictureRects[ink] : null;
    if (p) {
        const [r0, c0, r1, c1] = p.region;
        const [r, c] = [Math.floor(cell / p.cols), cell % p.cols];
        if (r >= r0 && r <= r1 && c >= c0 && c <= c1) {
            const [tx, ty] = p.at[2 * ((r - r0) * (c1 - c0 + 1) + c - c0) + (bottom ? 1 : 0)];
            const [x0, y0] = [tx + PAD, ty + PAD];
            return [x0 / ATLAS_W, (x0 + p.scale * TEX_W) / ATLAS_W, 1 - y0 / ATLAS_H, 1 - (y0 + p.scale * HALF_H) / ATLAS_H];
        }
    }
    const k = 2 * (set * CHARSET.length + glyph);
    const [tx, ty] = atlasTile(k + (bottom ? 1 : 0));
    const x0 = tx + PAD;
    const y0 = ty + PAD;
    return [x0 / ATLAS_W, (x0 + TEX_W) / ATLAS_W, 1 - y0 / ATLAS_H, 1 - (y0 + HALF_H) / ATLAS_H];
}

/** The one material every flap shares. */
/** The frame's material in a style. */
function frameMaterial(name) {
    const { frame, metalness, roughness } = STYLES[name] ?? STYLES.classic;
    return new THREE.MeshStandardMaterial({ color: frame, metalness, roughness });
}


function flapMaterial(maps, look) {
    const { normalMap, layout: _, ...rest } = maps;
    return new THREE.MeshStandardMaterial({
        ...rest, ...(look.normalMaps === false ? {} : { normalMap }),
        roughness: look.roughness, metalness: look.metalness, side: THREE.DoubleSide,
    });
}

// ---- text ---------------------------------------------------------------

const TYPOGRAPHIC = { '‘': "'", '’': "'", '`': "'", '“': '"', '”': '"', '–': '-', '—': '-', '…': '.' };

/** What a drum shows for `c`: capitals, plain quotes and dashes, else a blank. */
function drumChar(c) {
    if (inkOf(c)) return c;
    const d = TYPOGRAPHIC[c] ?? c.toUpperCase();
    return d.length === 1 && CHARSET.includes(d) ? d : ' ';
}

/** Blank-line-separated paragraphs, each keeping its own line breaks. */
function paragraphs(text) {
    const lines = text.split(/\r?\n/);
    // A line of `---` ends a page, and a blank line is then an empty row.
    // Text without one splits on blank lines, as it used to.
    if (!lines.some((l) => PAGE_BREAK.test(l))) {
        const pages = [];
        let page = [];
        for (const line of lines) {
            if (line.trim() === '') {
                if (page.length) pages.push(page.join('\n'));
                page = [];
            } else {
                page.push(line.trimEnd());
            }
        }
        if (page.length) pages.push(page.join('\n'));
        return pages;
    }
    const pages = [[]];
    for (const line of lines) {
        if (PAGE_BREAK.test(line)) pages.push([]);
        else pages[pages.length - 1].push(line.trimEnd());
    }
    // Blank lines around a break are spacing, not rows. A page with nothing
    // on it is a blank screen, kept, but not one after a closing break.
    const out = pages.map((p) => {
        while (p.length && p[0] === '') p.shift();
        while (p.length && p[p.length - 1] === '') p.pop();
        return p.join('\n');
    });
    if (out.length > 1 && out[out.length - 1] === '') out.pop();
    return out;
}

/** The line between pages. */
const PAGE_BREAK = /^\s*-{3,}\s*$/;
/**
 * Pages back into text, a `---` line between them, and one closing it
 * where `paragraphs` would otherwise read it back differently: a single
 * page with blank lines in it, or a blank last page.
 */
const joinPages = (pages) => {
    const text = pages.join('\n---\n');
    const last = pages[pages.length - 1] ?? '';
    const closed = pages.length === 1 ? /\n\s*\n/.test(last) : last.trim() === '';
    return closed ? `${text}\n---` : text;
};

/** A line's own alignment, from a leading `[l]`, `[c]` or `[r]` (or the word). */
const ALIGN_MARK = /^\[(l|left|c|center|centre|r|right)\]/i;

/**
 * Lays text pages out on boards of rows × cols: one or more board pages per
 * text page, each exactly `rows` lines of at most `cols` characters.
 * `align` ('left', 'center', 'right') places each line across, unless the
 * line starts with its own mark; `valign` ('top', 'middle', 'bottom') places
 * the lines on the page. A left-aligned line keeps its spaces as typed.
 */
function layout(pages, rows, cols, align = 'left', valign = 'top') {
    const boards = [];
    for (const page of pages) {
        // A page that is only `{i}` is the picture across the whole board.
        const whole = /^\{i(?:mage)?(?::(\d+))?\}$/i.exec(page.trim());
        if (whole) {
            boards.push(Array(rows).fill(pictureChar(Math.max(0, Number(whole[1] || 1) - 1)).repeat(cols)));
            continue;
        }
        const lines = [];
        for (let raw of applyInk(emojify(page)).split(/[\n|]/)) {
            let how = align;
            const mark = raw.match(ALIGN_MARK);
            if (mark) {
                how = { l: 'left', c: 'center', r: 'right' }[mark[1][0].toLowerCase()];
                raw = raw.slice(mark[0].length);
            }
            const hard = [...colourTiles(raw)].map(drumChar).join('').trimEnd();
            if (hard.length <= cols) {
                // A marked blank row is meant, so it stays even at the end.
                lines.push([hard, how, !!mark]);
                continue;
            }
            // Wrap at spaces; a word longer than the board is cut.
            let line = '';
            for (let word of hard.split(/\s+/).filter(Boolean)) {
                for (;;) {
                    const gap = line.length > 0 ? 1 : 0;
                    if (line.length + gap + word.length <= cols) {
                        line += (gap ? ' ' : '') + word;
                        break;
                    }
                    if (line.length > 0) {
                        lines.push([line, how]);
                        line = '';
                    } else {
                        lines.push([word.slice(0, cols), how]);
                        word = word.slice(cols);
                    }
                }
            }
            if (line) lines.push([line, how]);
        }
        while (lines.length > 1 && lines[lines.length - 1][0] === '' && !lines[lines.length - 1][2]) lines.pop();
        for (let i = 0; i < lines.length; i += rows) {
            const board = lines.slice(i, i + rows).map(([l, how]) => {
                if (how === 'left') return l;
                const t = l.trim();
                const room = cols - t.length;
                return ' '.repeat(how === 'right' ? room : Math.floor(room / 2)) + t;
            });
            const room = rows - board.length;
            const above = valign === 'bottom' ? room : valign === 'middle' ? Math.floor(room / 2) : 0;
            boards.push([...Array(above).fill(''), ...board, ...Array(room - above).fill('')]);
        }
    }
    return boards.length ? boards : [Array(rows).fill('')];
}

// ---- the board ----------------------------------------------------------

/**
 * A drum's four quads — the fixed top and bottom halves, then the falling
 * and the landing flap — as [glyph, bottom, angle], angle null when not drawn.
 */
/**
 * A flap's turn `p` of the way through its step: it falls under gravity (the
 * angle growing with the square of time) to land at 0.8, bounces a little
 * off the flap below, and settles. The same as the native `fall_angle`.
 */
function fallAngle(p) {
    if (p < LAND) return Math.PI * (p / LAND) ** 2;
    return Math.PI - BOUNCE * Math.sin((Math.PI * (p - LAND)) / (1 - LAND));
}
/** Where in its step a flap lands, and how far (radians) it bounces back up. */
const LAND = 0.8;
const BOUNCE = 0.12;

/**
 * How long a drum's `k`th step takes: the board's step give or take 6%, and
 * now and then (one step in 25) a hesitation nearly twice as long, as worn
 * mechanisms do. The same as the native `step_length`.
 */
function stepLength(step, cell, k) {
    const hesitate = hash(cell, k, 7200) < 0.04 ? 1.8 : 1;
    return step * (1 + 0.12 * (hash(cell, k, 7100) - 0.5)) * hesitate;
}

/**
 * Live text: `{time}` (14:05), `{date}` (DEC 12), `{day}` (SATURDAY) and
 * `{countdown:2026-12-31T23:59}` (2D 04:12, or 04:12 under a day — no
 * seconds: a drum only turns forward, so every second down would be a turn
 * of the whole drum, longer than a second), at `now`. The same as the native
 * `expand_live`.
 */
const LIVE = /\{(time|date|day|countdown:[^}]+)\}/gi;
function expandLive(text, now) {
    const pad = (n) => String(n).padStart(2, '0');
    const MONTHS = ['JAN', 'FEB', 'MAR', 'APR', 'MAY', 'JUN', 'JUL', 'AUG', 'SEP', 'OCT', 'NOV', 'DEC'];
    const DAYS = ['SUNDAY', 'MONDAY', 'TUESDAY', 'WEDNESDAY', 'THURSDAY', 'FRIDAY', 'SATURDAY'];
    return text.replace(LIVE, (_, token) => {
        const key = token.toLowerCase();
        if (key === 'time') return `${pad(now.getHours())}:${pad(now.getMinutes())}`;
        if (key === 'date') return `${MONTHS[now.getMonth()]} ${now.getDate()}`;
        if (key === 'day') return DAYS[now.getDay()];
        const target = new Date(token.slice('countdown:'.length));
        if (Number.isNaN(target.getTime())) return '';
        const left = Math.max(0, Math.floor((target - now) / 1000));
        const [d, h, m] = [Math.floor(left / 86400), Math.floor(left / 3600) % 24, Math.floor(left / 60) % 60];
        return d > 0 ? `${d}D ${pad(h)}:${pad(m)}` : `${pad(h)}:${pad(m)}`;
    });
}

/**
 * A photograph's look on RGBA8 pixels in place: a lens's vignette darkening
 * towards the corners, and film grain that changes with `frame`. The same as
 * the native `photo_look`.
 */
function photoLook(rgba, w, h, frame) {
    for (let y = 0; y < h; y++) {
        const dy = (y + 0.5) / h - 0.5;
        for (let x = 0; x < w; x++) {
            const dx = (x + 0.5) / w - 0.5;
            const v = 1 - 0.28 * ((dx * dx + dy * dy) * 2) ** 1.5;
            const grain = (hash(x, y, frame + 11000) - 0.5) * 10;
            const o = (y * w + x) * 4;
            for (let k = 0; k < 3; k++) rgba[o + k] = Math.max(0, Math.min(255, rgba[o + k] * v + grain));
        }
    }
}

// ---- sound --------------------------------------------------------------

/** Audio samples a second, for the clicks and the MP4's track. */
const SOUND_RATE = 48000;

/**
 * One flap landing, synthesised: a burst of bright noise, a little ring and
 * a low knock, 40 ms long, at `pitch` (about 1). The same as the native
 * `click`.
 */
function click(pitch) {
    const out = new Float32Array(Math.round(0.04 * SOUND_RATE));
    let previous = 0;
    for (let i = 0; i < out.length; i++) {
        const t = i / SOUND_RATE;
        const white = hash(i, 0, 9000) * 2 - 1;
        const bright = white - 0.6 * previous;
        previous = white;
        out[i] = 0.7 * bright * Math.exp(-t / 0.0035)
            + 0.25 * Math.sin(2 * Math.PI * 2400 * pitch * t) * Math.exp(-t / 0.002)
            + 0.5 * Math.sin(2 * Math.PI * 170 * pitch * t) * Math.exp(-t / 0.01);
    }
    return out;
}
/** Four takes of the click, a little apart in pitch. */
const CLICK_PITCHES = [0.92, 0.97, 1.02, 1.07];

/**
 * Landings ([time, column 0–1]) grouped into one click per 2.5 ms and third
 * of the board: a full board's thousand landings a second become a few
 * hundred clicks, louder where more land together. Each is [time, gain,
 * pan -1…1, take]. The same as the native `click_groups`.
 */
function clickGroups(events) {
    const groups = new Map();
    for (const [t, col] of events) {
        const key = `${Math.round(t * 400)}:${Math.min(2, Math.floor(col * 3))}`;
        const g = groups.get(key) ?? groups.set(key, [Math.round(t * 400) / 400, 0, Math.min(2, Math.floor(col * 3)) - 1]).get(key);
        g[1] += 1;
    }
    return [...groups.values()].map(([t, n, pan]) => [t, Math.min(0.9, 0.18 * Math.sqrt(n)), pan, Math.floor(hash(Math.round(t * 400), pan + 1, 9100) * 4)]);
}

/** Landings mixed into stereo PCM `seconds` long, for a video's track. */
function mixClicks(events, seconds) {
    const n = Math.ceil(seconds * SOUND_RATE);
    const [left, right] = [new Float32Array(n), new Float32Array(n)];
    const takes = CLICK_PITCHES.map(click);
    for (const [t, gain, pan, take] of clickGroups(events)) {
        const at = Math.round(t * SOUND_RATE);
        const [l, r] = [Math.cos(((pan + 1) * Math.PI) / 4), Math.sin(((pan + 1) * Math.PI) / 4)];
        const c = takes[take];
        for (let i = 0; i < c.length && at + i < n; i++) {
            if (at + i < 0) continue;
            left[at + i] += c[i] * gain * l;
            right[at + i] += c[i] * gain * r;
        }
    }
    // A soft ceiling, so a full board's roar saturates rather than clips.
    for (const ch of [left, right]) for (let i = 0; i < n; i++) ch[i] = Math.tanh(ch[i]);
    return [left, right];
}

/**
 * When a drum at (row, col) starts after a page is sent, in seconds, for
 * each order the board can flip in. Every order keeps a touch of jitter, so
 * no two drums move as one machine; the long ones are squeezed to finish
 * starting within about two seconds on a big board. The same as the native
 * `start_delay`.
 */
const ORDERS = ['sweep', 'rows', 'columns', 'rain', 'centre', 'edges', 'random', 'together'];
function startDelay(order, row, col, rows, cols, i) {
    const jitter = 0.025 * hash(i, 7, 7000);
    const span = (n, each) => Math.min(each, 2 / Math.max(1, n));
    const fromCentre = Math.hypot(col - (cols - 1) / 2, (row - (rows - 1) / 2) * (PITCH_Y / PITCH_X));
    const reach = Math.hypot((cols - 1) / 2, ((rows - 1) / 2) * (PITCH_Y / PITCH_X)) || 1;
    switch (order) {
        // Reading order, a drum at a time, like a typewriter.
        case 'rows': return (row * cols + col) * span(rows * cols, 0.03) + jitter;
        // Left to right, a column at a time.
        case 'columns': return col * span(cols, 0.09) + row * 0.012 + jitter;
        // Top to bottom, a row at a time, each row ragged.
        case 'rain': return row * span(rows, 0.16) + 0.12 * hash(i, 11, 3001);
        // A ripple out from the middle, and in from the edges.
        case 'centre': return (fromCentre / reach) * 1.0 + jitter;
        case 'edges': return (1 - fromCentre / reach) * 1.0 + jitter;
        // Scattered over a second.
        case 'random': return 1.0 * hash(i, 13, 911);
        // Every drum at once.
        case 'together': return jitter;
        // The sweep from the top-left corner.
        default: return col * 0.035 + row * 0.07 + jitter;
    }
}

/** How many flaps a drum rolls through, at most, on 'short' travel. */
const SHORT_ROLL = 3;
/**
 * The letters drum `cell` rolls through on 'short' travel before landing
 * on `target`: the SHORT_ROLL letters before it on the drum, or, before a
 * blank, a colour or a picture (whose neighbours on the drum are colours),
 * a run of letters of the drum's own, so the board still ripples with text
 * before a picture comes up.
 */
function rollFor(target, cell) {
    const start = target > SHORT_ROLL && target < GLYPHS
        ? target - SHORT_ROLL
        : 1 + Math.floor(hash(cell, target, 4242) * (GLYPHS - 1 - SHORT_ROLL));
    return Array.from({ length: SHORT_ROLL }, (_, k) => start + k);
}
/**
 * The flap a drum's next step uncovers: the next on the drum ('drum');
 * the target itself ('direct'); or ('short') through a few letters and on
 * to the target, like the end of a spin, so every change is a few flaps
 * long. The same as the native `next_flap`.
 */
function nextFlap(travel, current, target, n, cell = 0) {
    if (travel === 'direct') return target;
    if (travel !== 'short') return (current + 1) % n;
    // Near enough a letter already: on to it, as a drum would.
    if (target > 0 && target < GLYPHS && current < target && target - current <= SHORT_ROLL + 1) return current + 1;
    const roll = rollFor(target, cell);
    const k = roll.indexOf(current);
    return k < 0 ? roll[0] : k + 1 < roll.length ? roll[k + 1] : target;
}

function leaves(cell, step, t, n) {
    // The glyph a step uncovers: the next on the drum, or the target itself
    // when drums go straight there.
    const next = cell.stepping && cell.next !== undefined ? cell.next : (cell.current + 1) % n;
    if (!cell.stepping) {
        return [[cell.current, false, 0], [cell.current, true, 0], [cell.current, false, null], [next, true, null]];
    }
    const p = Math.min(1, Math.max(0, (t - cell.stepAt) / (cell.dur || step)));
    const angle = fallAngle(p);
    const falling = angle < Math.PI / 2;
    return [
        [next, false, 0],
        [cell.current, true, 0],
        [cell.current, false, falling ? angle : null],
        [next, true, falling ? null : angle - Math.PI],
    ];
}

/** How far an idle flap leans back from the one in front of it, in radians. */
const TUCK = 0.05;
/** A flap's thickness in the `.usdz`, between its front and its back. */
const FLAP_THICKNESS = 0.004;

/**
 * One drum's flaps for the `.usdz`, built from the steps it takes. Each flap
 * is a real one: a glyph's top half on its front and the next glyph's bottom
 * half on its back, so a fall needs no swap. The shown top flap stands at 0
 * with the waiting ones leaning back behind it; the one under the slit lies
 * at π, and once covered it tucks behind and swings back round to wait. Only
 * turns, so nothing has to be hidden, and a fall is two straight pieces.
 *
 * Angles are unwrapped (a lap adds 2π) so neighbouring keys always turn the
 * short way. Returns the flaps, every time any of them has a key (seconds),
 * and each flap's angle at each of those times.
 * @param {Array<[number, number, number]>} steps  [start time, glyph that falls, how long it takes]
 * @param {number} end  the clip's length: every drum keys it, as SceneKit (so
 *     Keynote) takes an animation's length from its last key, and drums
 *     looping on lengths of their own drift apart
 */
function drumFlaps(steps, first, step, n, end, cell = 0, recolours = [], firstInk = 0, glyphs = null) {
    // The symbol at each place on the drum: a real drum holds every one in
    // order; a direct one (see `glyphs`) only those it shows.
    const symbol = (g) => (glyphs ? glyphs[g] : g);
    const mod = (g) => ((g % n) + n) % n;
    // A flap is a glyph in an ink: USD can't repaint one, so a drum whose
    // ink changes has a set of flaps per ink, keyed ink · n + glyph.
    const key = (ink, g) => ink * n + mod(g);
    const tracks = new Map();
    const base = new Map();
    const track = (f) => {
        if (!tracks.has(f)) {
            tracks.set(f, [[0, -TUCK]]);
            base.set(f, 0);
        }
        return tracks.get(f);
    };
    track(key(firstInk, first))[0][1] = 0;
    track(key(firstInk, first - 1))[0][1] = Math.PI;
    // To 10 µs, so a step's end and the next one's start — the same moment
    // by different sums — are one key, not two.
    const at = (t) => Math.round(t * 1e5) / 1e5;
    const events = [
        ...steps.map((e, k) => ({ t: e[0], step: e, k })),
        ...recolours.map((e) => ({ t: e[0], recolour: e })),
    ].sort((p, q) => p.t - q.t);
    for (const ev of events) {
        if (ev.recolour) {
            // A drum repainted as a page is sent: the old ink's top and
            // bottom flaps tuck away behind, the new ink's take their places,
            // a millisecond apart so nothing is seen to swing.
            const [t0, g, from, to] = ev.recolour;
            const [before, t] = [at(t0 - 0.001), at(t0)];
            const [oldTop, newTop, oldUnder, newUnder] = [key(from, g), key(to, g), key(from, g - 1), key(to, g - 1)];
            const [bt, nt, bu, nu] = [oldTop, newTop, oldUnder, newUnder].map((f) => (track(f), base.get(f)));
            track(oldTop).push([before, bt], [t, bt - TUCK]);
            track(newTop).push([before, nt - TUCK], [t, nt]);
            track(oldUnder).push([before, bu + Math.PI], [t, bu + Math.PI + TUCK], [at(t0 + 0.05), bu + 2 * Math.PI - TUCK]);
            base.set(oldUnder, bu + 2 * Math.PI);
            // The new bottom flap swings down behind, the short way round.
            track(newUnder).push([before, nu - TUCK], [t, nu - Math.PI]);
            base.set(newUnder, nu - 2 * Math.PI);
            continue;
        }
        const [start, g, dur = step, ink = 0] = ev.step;
        // The fall as two straight pieces of gravity's curve, too quick to
        // tell apart; the live board's bounce is left out, as every key a
        // drum has costs a key for each of its flaps. The flap underneath
        // swings back round at the next step's half-way key, or half a step
        // on if the drum stops, so no time is keyed for it alone.
        const next = steps[ev.k + 1];
        const [s, half, done] = [start, start + dur / 2, start + dur].map(at);
        const past = at(next && Math.abs(next[0] - done) < 1e-4 ? next[0] + (next[2] ?? step) / 2 : done + dur / 2);
        const top = key(ink, g + 1);
        track(top).push([s, base.get(top)]);
        const fall = key(ink, g);
        track(fall);
        const b = base.get(fall);
        track(fall).push([s, b], [half, b + Math.PI / 4], [done, b + Math.PI]);
        const under = key(ink, g - 1);
        track(under);
        const u = base.get(under);
        track(under).push(
            [half, u + Math.PI],
            [done, u + Math.PI + TUCK],
            [past, u + 2 * Math.PI - TUCK],
        );
        base.set(under, u + 2 * Math.PI);
    }
    const flaps = [...tracks.keys()].sort((p, q) => p - q);
    // Nothing after the end: the pose there is interpolated, and a key past it
    // would stretch the drum's loop again.
    const times = [...new Set([0, end, ...flaps.flatMap((f) => tracks.get(f).map(([t]) => t))])]
        .filter((t) => t <= end)
        .sort((p, q) => p - q);
    const angles = flaps.map((f) => {
        const keys = tracks.get(f).sort((p, q) => p[0] - q[0]);
        let i = 0;
        return Float32Array.from(times, (t) => {
            while (i + 1 < keys.length && keys[i + 1][0] <= t) i++;
            const [t0, a0] = keys[i];
            const next = keys[i + 1];
            if (!next || t <= t0) return a0;
            return a0 + ((next[1] - a0) * (t - t0)) / (next[0] - t0);
        });
    });
    return {
        flaps: flaps.map((f) => {
            const front = quad(0, 0, false, 0, 0);
            const back = quad(0, 0, true, 0, 0);
            // The back, at rest, is the next glyph's bottom half turned up
            // through the slit to face the other way, a flap's thickness
            // behind the front: renderers that draw both faces (SceneKit,
            // so Keynote) then still show the right one by depth alone.
            back.corners = back.corners.map(([x, y, z]) => [x, -y, -z - FLAP_THICKNESS]);
            back.normal = [0, 0, -1];
            const [ink, g] = [Math.floor(f / n), f % n];
            return {
                name: `Flap_${f}`,
                front: { ...front, uv: atlasUv(symbol(g), false, cell, ink) },
                back: { ...back, uv: atlasUv(symbol(mod(g + 1)), true, cell, ink) },
            };
        }),
        times,
        angles,
    };
}

/**
 * A flap half's corners (TL, TR, BL, BR) and normal, turned `angle` about
 * the slit through (cx, cy), lifted `lift` off the face.
 */
function quad(cx, cy, bottom, angle, lift) {
    const halfH = (CELL_H - SPLIT) / 2;
    const [near, far] = bottom ? [-SPLIT / 2, -SPLIT / 2 - halfH] : [SPLIT / 2 + halfH, SPLIT / 2];
    const s = Math.sin(angle);
    const c = Math.cos(angle);
    const w = CELL_W / 2;
    const at = (x, dy) => [cx + x, cy + dy * c, lift + dy * s];
    return { corners: [at(-w, near), at(w, near), at(-w, far), at(w, far)], normal: [0, -s, c] };
}

/** Quads in one geometry, rewritten in place as they change: one draw. */
/**
 * The housing's boxes, as [min, max] corners: a back plate behind the drums,
 * then bars standing a little proud of the flaps along the border and the
 * gaps between cells, so each drum sits in its own pocket. A flap never
 * swings into a gap, so nothing passes through a bar. The same as the native
 * `frame_boxes`.
 */
function frameBoxes(cols, rows) {
    const [w, h] = [(cols * PITCH_X + 2 * MARGIN) / 2, (rows * PITCH_Y + 2 * MARGIN) / 2];
    const [back, front, proud] = [-0.35, -0.05, 0.05];
    const boxes = [[[-w, -h, back], [w, h, front]]];
    const [cx, cy] = [((cols - 1) / 2) * PITCH_X + CELL_W / 2, ((rows - 1) / 2) * PITCH_Y + CELL_H / 2];
    const [gx, gy] = [(PITCH_X - CELL_W) / 2, (PITCH_Y - CELL_H) / 2];
    boxes.push(
        [[-w, cy, front], [w, h, proud]],
        [[-w, -h, front], [w, -cy, proud]],
        [[-w, -cy, front], [-cx, cy, proud]],
        [[cx, -cy, front], [w, cy, proud]],
    );
    for (let c = 1; c < cols; c++) {
        const x = (c - cols / 2) * PITCH_X;
        boxes.push([[x - gx, -cy, front], [x + gx, cy, proud]]);
    }
    for (let r = 1; r < rows; r++) {
        const y = (rows / 2 - r) * PITCH_Y;
        boxes.push([[-cx, y - gy, front], [cx, y + gy, proud]]);
    }
    return boxes;
}

/** frameBoxes as one mesh's arrays: positions, normals, uvs and indices. */
function frameArrays(cols, rows) {
    const [position, normal, uv, index] = [[], [], [], []];
    for (const [lo, hi] of frameBoxes(cols, rows)) {
        for (const [axis, sign] of [[0, -1], [0, 1], [1, -1], [1, 1], [2, -1], [2, 1]]) {
            const [u, v] = [(axis + 1) % 3, (axis + 2) % 3];
            const k = position.length / 3;
            for (const [a, b] of [[0, 0], [1, 0], [0, 1], [1, 1]]) {
                const p = [0, 0, 0];
                p[axis] = sign > 0 ? hi[axis] : lo[axis];
                p[u] = a ? hi[u] : lo[u];
                p[v] = b ? hi[v] : lo[v];
                position.push(...p);
                const n = [0, 0, 0];
                n[axis] = sign;
                normal.push(...n);
                uv.push(a, b);
            }
            // Wound to face out along the normal.
            index.push(...(sign > 0 ? [k, k + 1, k + 3, k, k + 3, k + 2] : [k, k + 3, k + 1, k, k + 2, k + 3]));
        }
    }
    return { position, normal, uv, index };
}

function frameGeometry(cols, rows) {
    const { position, normal, uv, index } = frameArrays(cols, rows);
    const g = new THREE.BufferGeometry();
    g.setAttribute('position', new THREE.BufferAttribute(new Float32Array(position), 3));
    g.setAttribute('normal', new THREE.BufferAttribute(new Float32Array(normal), 3));
    g.setAttribute('uv', new THREE.BufferAttribute(new Float32Array(uv), 2));
    g.setIndex(new THREE.BufferAttribute(new Uint32Array(index), 1));
    return g;
}

/** How thick a moving flap is drawn: its edges show as it swings past edge-on. */
const THICKNESS = 0.006;

/**
 * A moving flap as a thin slab: its face, then the free edge and the two
 * sides, each { corners (TL TR BL BR), normal }; the back THICKNESS behind
 * the face. The same as the native `slab`.
 */
function slab({ corners, normal }, bottom) {
    const [tl, tr, bl, br] = corners;
    const [f0, f1, h0, h1] = bottom ? [bl, br, tl, tr] : [tl, tr, bl, br];
    const back = (p) => p.map((v, i) => v - normal[i] * THICKNESS);
    const d = f0.map((v, i) => v - h0[i]);
    const len = Math.hypot(...d);
    return [
        { corners, normal },
        { corners: [f0, f1, back(f0), back(f1)], normal: d.map((v) => v / len) },
        { corners: [f0, h0, back(f0), back(h0)], normal: [-1, 0, 0] },
        { corners: [f1, h1, back(f1), back(h1)], normal: [1, 0, 0] },
    ];
}

class Batch {
    /** `per` quads a face: 1, or 4 for a slab. */
    constructor(scene, faces, material, per = 1) {
        const quads = faces * per;
        this.per = per;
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
        this.mesh.castShadow = true;
        this.mesh.receiveShadow = true;
        scene.add(this.mesh);
        // Nothing written yet: every face is out of date.
        this.keys = new Array(faces).fill('');
    }

    /** Writes the quads that changed: [cx, cy, [glyph, bottom, angle], lift]. */
    write(quads) {
        let changed = false;
        quads.forEach(([cx, cy, [glyph, bottom, angle], lift, ink = 0], i) => {
            const key = `${glyph},${bottom},${angle},${ink}`;
            if (key === this.keys[i]) return;
            this.keys[i] = key;
            changed = true;
            // A quad not drawn collapses to a point.
            const face = angle === null
                ? { corners: [[cx, cy, 0], [cx, cy, 0], [cx, cy, 0], [cx, cy, 0]], normal: [0, 0, 1] }
                : quad(cx, cy, bottom, angle, lift);
            const quads = this.per === 4 ? slab(face, bottom) : [face];
            const [u0, u1, vt, vb] = atlasUv(glyph, bottom, Math.floor(i / 2), ink);
            // The edges take the flap's rim, at its free edge.
            const rim = bottom ? vb : vt;
            quads.forEach(({ corners, normal }, j) => {
                const q = i * this.per + j;
                corners.forEach((p, k) => {
                    this.position.array.set(p, q * 12 + k * 3);
                    this.normal.array.set(normal, q * 12 + k * 3);
                });
                this.uv.array.set(j === 0 ? [u0, vt, u1, vt, u0, vb, u1, vb] : [u0, rim, u1, rim, u0, rim, u1, rim], q * 8);
            });
        });
        if (changed) {
            this.position.needsUpdate = true;
            this.normal.needsUpdate = true;
            this.uv.needsUpdate = true;
        }
    }
}

class Board {
    constructor(scene, material, { rows, cols, pages, align, valign, hold, speed, style, order = 'sweep', travel = 'short' }) {
        this.rows = rows;
        // The order drums start in, and whether they turn through every
        // symbol on the drum ('drum') or flip straight to the new one
        // ('direct', one flap each), or roll in on the last few ('short').
        this.order = order;
        this.travel = travel;
        this.cols = cols;
        this.step = STEP / speed;
        this.shape = { rows, cols, align, valign };
        this.hold = hold;
        // The text pages as written; live tokens are filled in from the
        // clock at `clock0` + the board's time, and re-sent as they change.
        this.clock0 = Date.now();
        this.setSource(pages);
        // How many pages to send before stopping: all of them, once, when
        // exporting, so the last stays up to the clip's end.
        this.limit = Infinity;

        const [w, h] = this.size();
        // Everything hangs off one group, which the board's motion moves.
        this.root = new THREE.Group();
        scene.add(this.root);
        this.motion = { kind: 'none', amount: 1, tempo: 1, fit: 0, react: false };
        // A back plate, and a grid of bars that sits each drum in a pocket.
        const housing = new THREE.Mesh(frameGeometry(cols, rows), frameMaterial(style));
        // The bars shade the pockets they stand around.
        housing.receiveShadow = true;
        housing.castShadow = true;
        this.root.add(housing);
        this.housing = housing;

        this.cells = [];
        for (let i = 0; i < rows * cols; i++) {
            this.cells.push({
                cx: ((i % cols) - (cols - 1) / 2) * PITCH_X,
                cy: ((rows - 1) / 2 - Math.floor(i / cols)) * PITCH_Y,
                current: 0, target: 0, stepAt: 0, stepping: false,
            });
        }
        // The fixed halves, two a drum, and the moving flaps, two a drum:
        // three draws for the whole board with the housing.
        this.halves = new Batch(this.root, rows * cols * 2, material);
        // The moving flaps are slabs, their edges showing as they swing.
        this.flaps = new Batch(this.root, rows * cols * 2, material, 4);
        this.reset();
    }

    /** Shows board page `k` at `t`, held for a page's time before the rest carry on. */
    showPage(k, t) {
        this.page = k + 1;
        this.send(this.pages[k % this.pages.length], t);
        this.nextPageAt = t + this.hold;
    }

    /** New text pages, laid out now and sent from the next page on. */
    setSource(pages) {
        this.source = pages;
        this.live = pages.some((p) => new RegExp(LIVE.source, 'i').test(p));
        this.relayout(0);
    }

    relayout(t) {
        const now = new Date(this.clock0 + t * 1000);
        const { rows, cols, align, valign } = this.shape;
        const laid = layout(this.live ? this.source.map((p) => expandLive(p, now)) : this.source, rows, cols, align, valign);
        // Each picture's places on the pages, each cut to fit.
        // (The pages as written, pictures by number, for the editor.)
        this.laid = laid;
        ({ pages: this.pages, placements: this.placements } = placePictures(laid));
    }

    set material(m) {
        this.halves.mesh.material = m;
        this.flaps.mesh.material = m;
        // A new atlas may lay its tiles out anew: every quad's UVs again.
        this.halves.keys.fill('');
        this.flaps.keys.fill('');
    }

    /**
     * Back to the start. For an export, `once` sends each page a single time,
     * and `fromLast` starts on the last page rather than a blank board, so a
     * player that loops the clip flips straight on to the first.
     */
    reset({ once = false, fromLast = false, fit = 0 } = {}) {
        this.motion.fit = fit;
        const start = this.startGlyphs(fromLast);
        const inks = this.startInks(fromLast);
        this.cells.forEach((cell, i) => Object.assign(cell, {
            current: start[i], target: start[i], stepAt: 0, stepping: false, steps: 0, dur: 0, ink: inks[i],
        }));
        this.clock0 = Date.now();
        this.relayout(0);
        this.shownKey = '';
        this.liveAt = -1;
        this.page = 0;
        this.nextPageAt = FIRST_PAGE_AT;
        this.limit = once ? this.pages.length : Infinity;
        this.draw(0);
    }

    /** Each drum's ink at the start: the style's, or the last page's. */
    startInks(fromLast) {
        const last = this.pages[this.pages.length - 1];
        return this.cells.map((_, i) => (fromLast ? inkOf(last[Math.floor(i / this.cols)][i % this.cols] ?? ' ') : 0));
    }

    /** Each drum's glyph at the start: blank, or the last page's. */
    startGlyphs(fromLast) {
        const last = this.pages[this.pages.length - 1];
        return this.cells.map((_, i) => {
            if (!fromLast) return 0;
            const c = last[Math.floor(i / this.cols)][i % this.cols] ?? ' ';
            return glyphOf(c);
        });
    }

    size() {
        return [this.cols * PITCH_X + 2 * MARGIN, this.rows * PITCH_Y + 2 * MARGIN];
    }

    /** One pass through every page. */
    cycle() {
        return FIRST_PAGE_AT + this.pages.length * this.hold;
    }

    /** Sends a page, the start times sweeping from the top-left corner. */
    send(lines, at) {
        this.cells.forEach((cell, i) => {
            const row = Math.floor(i / this.cols);
            const col = i % this.cols;
            const c = lines[row][col] ?? ' ';
            cell.target = glyphOf(c);
            // The drum's flaps take the page's ink as it is sent.
            if (inkOf(c) !== (cell.ink ?? 0)) cell.inkAt = at;
            cell.ink = inkOf(c);
            // In the board's order, each drum a touch out of step with its
            // neighbours (never before the page is sent).
            if (!cell.stepping) cell.stepAt = at + startDelay(this.order, row, col, this.rows, this.cols, i);
        });
        this.shownKey = lines.join('\n');
    }

    settled() {
        return this.cells.every((c) => !c.stepping && c.current === c.target);
    }

    /** Advances every drum to `t`. */
    advance(t) {
        // Live text, once a second: a page that changed while up is sent
        // again, so a clock's minutes flip over on their own.
        if (this.live && Math.floor(t) !== this.liveAt) {
            this.liveAt = Math.floor(t);
            this.relayout(t);
            const lines = this.pages[(this.page - 1 + this.pages.length) % this.pages.length];
            if (this.page > 0 && t < this.nextPageAt && lines.join('\n') !== this.shownKey) this.send(lines, t);
        }
        while (t >= this.nextPageAt && this.page < this.limit) {
            if (this.live) this.relayout(this.nextPageAt);
            this.send(this.pages[this.page % this.pages.length], this.nextPageAt);
            this.page += 1;
            this.nextPageAt += this.hold;
        }
        const n = CHARSET.length;
        this.cells.forEach((cell, i) => {
            // Finish whole steps, chaining the next straight on from the
            // last one's end so the rhythm doesn't depend on the frame rate.
            for (;;) {
                if (cell.stepping) {
                    if (t < cell.stepAt + cell.dur) break;
                    cell.stepping = false;
                    cell.current = cell.next ?? (cell.current + 1) % n;
                    cell.stepAt += cell.dur;
                } else if (cell.current !== cell.target && t >= cell.stepAt) {
                    cell.stepping = true;
                    cell.next = nextFlap(this.travel, cell.current, cell.target, n, i);
                    cell.dur = stepLength(this.step, i, cell.steps++);
                    // Each landing, for the sound: when, and how far across.
                    this.events?.push([cell.stepAt + LAND * cell.dur, (i % this.cols) / Math.max(1, this.cols - 1)]);
                } else {
                    break;
                }
            }
        });
    }

    /** Writes what changed into the two batches. */
    draw(t) {
        const n = CHARSET.length;
        const halves = [];
        const flaps = [];
        for (const cell of this.cells) {
            const [top, bottom, falling, landing] = leaves(cell, this.step, t, n);
            const ink = cell.ink ?? 0;
            halves.push([cell.cx, cell.cy, top, 0, ink], [cell.cx, cell.cy, bottom, 0, ink]);
            // Flaps sit just proud of the halves they pass over.
            flaps.push([cell.cx, cell.cy, falling, 0.004, ink], [cell.cx, cell.cy, landing, 0.004, ink]);
        }
        this.halves.write(halves);
        this.flaps.write(flaps);
    }

    update(t) {
        this.advance(t);
        this.draw(t);
        const { kind, amount, tempo, fit, react } = this.motion;
        const pages = { first: FIRST_PAGE_AT, hold: this.hold, count: this.pages.length, once: this.limit !== Infinity, react };
        const m = motion(kind, amount, t, fit, this.size()[1], tempo, pages);
        this.root.position.set(...m.position);
        this.root.rotation.set(...m.rotation);
        this.root.scale.set(...m.scale);
    }
}

/** The moves a medley goes through, a page each. */
const MEDLEY = ['float', 'bounce', 'sway', 'dance', 'wobble', 'breathe'];
/** Seconds a medley takes to blend from one move into the next. */
const BLEND = 0.8;

/**
 * The board's motion at `t`: one of `move`'s, or a 'medley' of them that
 * changes with each page, blending from one into the next; and with
 * `pages.react` a hop as each new page arrives. `pages` is the schedule —
 * `first` (when the first page is sent), `hold`, `count`, and `once` for an
 * export, which holds the last page (and its move) to the end and, starting
 * on the last page's, closes the loop. The same as the native `Motion::with`.
 */
function motion(kind, amount, t, fit = 0, height = 0, tempo = 1, pages = null) {
    const pose = (k) => move(k, amount, t, fit, height, tempo);
    let m;
    if (kind === 'medley' && pages) {
        const { first, hold, count, once } = pages;
        const index = (k) => MEDLEY[((k % MEDLEY.length) + MEDLEY.length) % MEDLEY.length];
        const sent = Math.floor((t - first) / hold);
        const k = t < first ? count - 1 : once ? Math.min(count - 1, sent) : sent;
        m = pose(index(k));
        const since = t - (first + k * hold);
        if (t >= first && since < BLEND) {
            // Ease from the move before (the last page's, before the first).
            const from = pose(index(k === 0 ? count - 1 : k - 1));
            const w = (since / BLEND) ** 2 * (3 - 2 * since / BLEND);
            const mix = (a, b) => a.map((v, i) => v + (b[i] - v) * w);
            m = { position: mix(from.position, m.position), rotation: mix(from.rotation, m.rotation), scale: mix(from.scale, m.scale) };
        }
    } else {
        m = pose(kind);
    }
    if (pages?.react && t >= pages.first) {
        // A hop and a smaller second one as each page is sent.
        const sent = Math.floor((t - pages.first) / pages.hold);
        if (!pages.once || sent < pages.count) {
            const dt = t - (pages.first + sent * pages.hold);
            const hop = dt < 0.4 ? Math.sin((Math.PI * dt) / 0.4) : dt < 0.7 ? 0.3 * Math.sin((Math.PI * (dt - 0.4)) / 0.3) : 0;
            m.position = [m.position[0], m.position[1] + 0.25 * amount * hop, m.position[2]];
        }
    }
    return m;
}

/** `v` turned by the XYZ Euler angles `e` (three.js's order: z, then y, then x). */
function rotateXYZ([x, y, z], [vx, vy, vz]) {
    let [a, b, c] = [vx * Math.cos(z) - vy * Math.sin(z), vx * Math.sin(z) + vy * Math.cos(z), vz];
    [a, c] = [a * Math.cos(y) + c * Math.sin(y), -a * Math.sin(y) + c * Math.cos(y)];
    [b, c] = [b * Math.cos(x) - c * Math.sin(x), b * Math.sin(x) + c * Math.cos(x)];
    return [a, b, c];
}

/**
 * The whole board's motion at `t` seconds, a cartoon's worth of moves:
 * 'float' (hovers, rocking a little), 'breathe' (swells and settles),
 * 'sway' (side to side), 'hum' (a fast, tiny buzz), 'bounce' (hops,
 * squashing as it lands and stretching in the air), 'dance' (bops to a
 * 120 bpm beat, leaning and turning), 'wobble' (squashes and stretches like
 * jelly) or 'shake' (bursts of excited trembling). `amount` scales the moves
 * and `tempo` their speed. With `fit` (a clip's length) each period is
 * stretched so a whole number of them fill the clip, and a looping player
 * never sees it jump. The moves that squash or lean do it about the board's
 * bottom edge (`height` tall), as if it stood on something. Returns the
 * offset, the turn (XYZ, radians) and the scale per axis. The same as the
 * native example's `Motion::at`.
 */
function move(kind, amount, t, fit = 0, height = 0, tempo = 1) {
    const period = (p) => {
        const q = p / tempo;
        return fit > 0 ? fit / Math.max(1, Math.round(fit / q)) : q;
    };
    const turn = (p) => (2 * Math.PI * t) / period(p);
    const wave = (p, phase = 0) => Math.sin(turn(p) + phase);
    // Off the ground and back once a period, and a squash peaking each landing.
    const hop = (p) => Math.abs(Math.sin(turn(p) / 2));
    const land = (p) => Math.max(0, Math.cos(turn(p))) ** 6;
    const a = amount;
    let position = [0, 0, 0];
    let rotation = [0, 0, 0];
    let scale = [1, 1, 1];
    let standing = false;
    if (kind === 'float') {
        position[1] = 0.12 * a * wave(4);
        rotation = [0.012 * a * wave(5, 1.3), 0.018 * a * wave(7, 0.4), 0.006 * a * wave(6, 2.1)];
    } else if (kind === 'breathe') {
        const k = 1 + 0.012 * a * wave(4.5);
        scale = [k, k, k];
        position[2] = 0.1 * a * wave(4.5);
    } else if (kind === 'sway') {
        rotation = [0.01 * a * wave(6, Math.PI / 2), 0.07 * a * wave(6), 0];
        position[0] = 0.04 * a * wave(6);
    } else if (kind === 'hum') {
        position = [0.006 * a * (wave(0.07) + 0.6 * wave(0.11, 1)), 0.006 * a * (wave(0.09, 2) + 0.5 * wave(0.13)), 0];
        rotation[2] = 0.0025 * a * wave(0.08, 0.5);
        const k = 1 + 0.004 * a * wave(1.2);
        scale = [k, k, k];
    } else if (kind === 'bounce') {
        const [h, g] = [hop(0.8), land(0.8)];
        // Centred on rest, so the hop stays in the frame.
        position[1] = 0.45 * a * (h - 0.5);
        scale = [1 + 0.07 * a * g - 0.02 * a * h, 1 - 0.09 * a * g + 0.04 * a * h, 1];
        standing = true;
    } else if (kind === 'dance') {
        const [h, g] = [hop(0.5), land(0.5)];
        position = [0.12 * a * wave(1), 0.15 * a * (h - 0.5), 0];
        rotation = [0, 0.1 * a * wave(2, Math.PI / 2), 0.07 * a * wave(1)];
        scale = [1 + 0.05 * a * g, 1 - 0.07 * a * g + 0.03 * a * h, 1];
        standing = true;
    } else if (kind === 'wobble') {
        const w = wave(0.6);
        scale = [1 + 0.045 * a * w, 1 - 0.045 * a * w, 1];
        rotation[2] = 0.025 * a * wave(1.2, 0.7);
        standing = true;
    } else if (kind === 'shake') {
        const burst = Math.max(0, wave(2)) ** 8;
        rotation[2] = 0.035 * a * burst * wave(0.12);
        position[0] = 0.05 * a * burst * wave(0.12, 1.1);
    }
    if (standing && height > 0) {
        // Keep the bottom edge where the squash and the lean put it.
        const foot = [0, -height / 2, 0];
        const moved = rotateXYZ(rotation, foot.map((v, i) => v * scale[i]));
        position = position.map((v, i) => v + foot[i] - moved[i]);
    }
    return { position, rotation, scale };
}

/** Backs the camera off until the whole board fits, looking up from the left. */
function place(camera, board) {
    const [w, h] = board.size();
    const tan = Math.tan((FOV * Math.PI) / 360);
    const fit = Math.max(h / 2 / tan, w / 2 / (tan * camera.aspect));
    camera.position.set(-0.06 * w, -0.06 * h, fit * 1.25);
    camera.lookAt(0, 0, 0);
    camera.updateProjectionMatrix();
}

/** An even-sized output `width` wide with the board's shape. */
function sizeFor(board, width) {
    const [w, h] = board.size();
    const height = Math.max(2, Math.round((width * (h + 1)) / (w + 1)));
    return [width & ~1, height & ~1];
}

// ---- page ---------------------------------------------------------------

const DEFAULT_TEXT = `DEPARTURES       12:40

12:45 LISBON      A12
12:55 OSLO        B04
13:05 NAIROBI     C21
13:20 MONTREAL    A07
---
DEPARTURES       12:41

13:35 KYOTO       D02
13:50 VALPARAISO  B18
14:10 REYKJAVIK   C09
14:25 ZANZIBAR    A15
---
|[c]MIND THE GAP

[c]ALL FLIGHTS ON TIME

[c]HAVE A GOOD TRIP >>`;

/**
 * A file name from the text's first sentence, dashed — `DEPARTURES   12:40`
 * becomes `departures-12-40` — so exports of different boards tell apart.
 * The sentence ends at `.`, `!` or `?` before a space, or at a line break or
 * `|`; alignment marks are dropped, and so is anything past 60 characters
 * (at a dash). `flipboard` when there are no letters or digits.
 */
function fileStem(text) {
    // The first line, of the board's lines, with a letter or digit in it.
    const first = text
        .split(/\r?\n|\|/)
        .map((l) => l.replace(ALIGN_MARK, '').replace(/\{[^}]*\}/g, ''))
        .find((l) => /[\p{L}\p{N}]/u.test(l)) ?? '';
    const sentence = first.split(/[.!?](?:\s|$)/)[0];
    let stem = sentence
        .normalize('NFKD')
        .replace(/[\u0300-\u036f]/g, '')
        .toLowerCase()
        .replace(/[^\p{L}\p{N}]+/gu, '-')
        .replace(/^-+|-+$/g, '');
    if (stem.length > 60) stem = stem.slice(0, 60).replace(/-[^-]*$/, '');
    return stem || 'flipboard';
}

function downloadBlob(blob, name) {
    const a = document.createElement('a');
    a.href = URL.createObjectURL(blob);
    a.download = name;
    a.click();
    setTimeout(() => URL.revokeObjectURL(a.href), 1000);
}

/** Safari (not Chrome or Edge, which also say "Safari"). */
const isSafari = /Safari\//.test(navigator.userAgent) && !/Chrom(e|ium)\/|Edg\//.test(navigator.userAgent);

/**
 * The wasm as a Response that reports its download in the status line, and
 * still compiles as it streams in (the browser compiles a streamed module
 * while the bytes arrive). Over Wi-Fi the download is most of the wait.
 */
async function wasmWithProgress(url) {
    const r = await fetch(url);
    const total = Number(r.headers.get('Content-Length')) || 0;
    // A compressed response's length is of the compressed bytes, which the
    // stream below doesn't see; then only the megabytes so far are shown.
    const encoded = !!r.headers.get('Content-Encoding');
    if (!r.body) return r;
    let got = 0;
    let shown = 0;
    const counted = r.body.pipeThrough(new TransformStream({
        transform(chunk, out) {
            got += chunk.byteLength;
            const now = performance.now();
            if (now - shown > 100) {
                shown = now;
                setStatus(total && !encoded
                    ? `loading wasm… ${Math.round((100 * got) / total)}%`
                    : `loading wasm… ${(got / 1e6).toFixed(1)} MB`);
            }
            out.enqueue(chunk);
        },
    }));
    return new Response(counted, { headers: { 'Content-Type': 'application/wasm' } });
}

async function main() {
    setStatus('loading wasm…');
    const tStart = performance.now();
    const ms = () => (performance.now() - tStart).toFixed(0);
    beacon({ step: 'start' });
    await initThreers({ module_or_path: wasmWithProgress('/web/pkg/threers_bg.wasm') });
    const forceGl = params.get('gl') === '1';
    const renderer = await THREE.WebGLRenderer.create(canvas, {
        // Safari's WebGPU shades every sample under MSAA: 60 fps without it,
        // 30–40 with. Its Retina canvases are sharp enough unaided; ?aa=1
        // asks for it anyway, ?aa=0 turns it off anywhere.
        antialias: params.has('aa') ? params.get('aa') !== '0' : !isSafari,
        backend: forceGl ? 'webgl2' : 'auto',
    });
    const backend = forceGl || !('gpu' in navigator && navigator.gpu) ? 'WebGL2' : 'WebGPU';
    $('backend').textContent = `wasm · ${backend}`;
    // Why not WebGPU: browsers offer it only to secure pages (https, or
    // localhost), so a board opened over the LAN by its address gets WebGL2.
    $('backend').title = forceGl
        ? 'WebGL2, as ?gl=1 asks'
        : backend === 'WebGPU'
            ? 'WebGPU'
            : !window.isSecureContext
                ? 'WebGL2: this browser offers WebGPU only to https pages or localhost; open the board at http://localhost:… on this machine, or serve it over https, for WebGPU'
                : 'WebGL2: this browser has no WebGPU (or it is turned off)';
    if (backend === 'WebGL2' && !forceGl && !window.isSecureContext) $('backend').textContent += ' (WebGPU needs https or localhost)';
    beacon({ step: 'renderer', backend, ms: ms() });
    renderer.setPixelRatio(Math.min(2, window.devicePixelRatio || 1));
    renderer.shadowMap.enabled = true;
    // Khronos PBR Neutral: highlights roll off instead of clipping, blacks
    // deepen, and a style's colours stay its own.
    renderer.toneMapping = THREE.NeutralToneMapping;
    // Probes for slow GPUs: ?nmap=0 drops the normal map.
    const normalMaps = params.get('nmap') !== '0';
    const value = (id) => Number($(id).value);
    // The settings persist in this browser, restored before anything reads
    // them; a link's own parameters win over them.
    const SAVED_KEY = 'flipboard-settings';
    const SAVED = [
        'text', 'rows', 'cols', 'hold', 'align', 'valign', 'format', 'resolution', 'pause', 'seamless', 'seconds',
        'theme', 'font', 'roughness', 'metalness', 'speed', 'order', 'travel', 'motion', 'amount', 'tempo',
        'key', 'ambient', 'azimuth', 'elevation', 'shadows', 'react', 'sound', 'photo', 'board-edit',
    ];
    // What the page starts with, for a shared link to leave out.
    const DEFAULTS = Object.fromEntries(SAVED.filter((id) => id !== 'text').map((id) => {
        const el = $(id);
        return [id, el.type === 'checkbox' ? el.checked : el.value];
    }));
    const saved = (() => {
        try {
            return JSON.parse(localStorage.getItem(SAVED_KEY)) ?? {};
        } catch {
            return {};
        }
    })();
    const save = (patch) => {
        Object.assign(saved, patch);
        try {
            localStorage.setItem(SAVED_KEY, JSON.stringify(saved));
        } catch {
            // Storage off or full: the settings just don't outlive the page.
        }
    };
    for (const id of SAVED) {
        const el = $(id);
        // An uploaded font isn't kept, only its name; text goes in below.
        if (params.has(id) || !(id in saved) || id === 'text' || (id === 'font' && saved.font === 'file')) continue;
        if (el.type === 'checkbox') el.checked = saved[id];
        else el.value = saved[id];
        // A choice no longer offered falls back to the first.
        if (el.tagName === 'SELECT' && el.value !== String(saved[id])) el.selectedIndex = 0;
    }
    for (const id of SAVED) {
        const el = $(id);
        const live = el.tagName === 'TEXTAREA' || el.type === 'range' || el.type === 'number';
        el.addEventListener(live ? 'input' : 'change', () => save({ [id]: id === 'text' ? fullText() : el.type === 'checkbox' ? el.checked : el.value }));
    }
    $('reset').addEventListener('click', () => {
        localStorage.removeItem(SAVED_KEY);
        localStorage.removeItem('flipboard-ui');
        localStorage.removeItem('flipboard-sections');
        location.href = location.pathname;
    });
    // Every setting can come in the link too (a shared link's), over the kept one.
    for (const id of SAVED) {
        if (id === 'text' || !params.has(id)) continue;
        const el = $(id);
        if (el.type === 'checkbox') el.checked = ['1', 'true', 'on'].includes(params.get(id));
        else el.value = params.get(id);
    }
    const look = { theme: $('theme').value, roughness: value('roughness'), metalness: value('metalness'), normalMaps };
    let coverage;
    try {
        coverage = await coverageFor($('font').value);
    } catch (e) {
        // Offline, say: start on the dot font rather than not at all.
        fail(new Error(`${$('font').selectedOptions[0]?.textContent}: couldn't load (${e.message}); using the dot font`));
        $('font').value = 'dots';
        coverage = COVERAGE_DOTS;
    }
    const firstMaps = await atlasTextures(coverage, look.theme);
    useLayout(firstMaps.layout);
    let material = flapMaterial(firstMaps, look);
    beacon({ step: 'materials', ms: ms() });

    const textEl = $('text');
    // The pages as slides, designed one at a time: the text box and the
    // board editor show the current one, and the strip above them every
    // one, in order. The whole text (saved, shared, exported) joins them.
    const slides = { list: [''], at: 0 };
    const fullText = () => joinPages(slides.list);
    /** The slides from a whole text, the current one shown. */
    const setFullText = (text, at = slides.at) => {
        slides.list = paragraphs(text);
        if (!slides.list.length) slides.list = [''];
        slides.at = Math.min(Math.max(0, at), slides.list.length - 1);
        textEl.value = slides.list[slides.at];
        drawSlides();
    };
    /** The board pages before slide i: a slide that runs out of rows takes more than one. */
    const pageOf = (i) => {
        if (!board) return i;
        const { rows, cols, align, valign } = board.shape;
        return i ? layout(slides.list.slice(0, i), rows, cols, align, valign).length : 0;
    };
    /** The slide board page k belongs to. */
    const slideOf = (k) => {
        let i = 0;
        while (i + 1 < slides.list.length && pageOf(i + 1) <= k) i++;
        return i;
    };
    function drawSlides() {
        const strip = $('slides');
        strip.replaceChildren(...slides.list.map((text, i) => {
            const b = document.createElement('button');
            b.type = 'button';
            b.className = i === slides.at ? 'slide on' : 'slide';
            const first = text.split('\n').map((l) => l.replace(/\[[lcr]\]|\{[^}]*\}|\|/gi, ' ').trim()).find((l) => l) ?? '';
            const picture = /\{i(mage)?(:\d+)?\}/i.test(text);
            const num = document.createElement('b');
            num.textContent = String(i + 1);
            const line = document.createElement('span');
            line.textContent = first.slice(0, 16) || (picture ? '▦ picture' : 'blank');
            b.append(num, line);
            b.title = `slide ${i + 1}`;
            b.addEventListener('click', () => goSlide(i));
            return b;
        }));
        $('slide-del').disabled = slides.list.length < 2;
        $('slide-left').disabled = slides.at === 0;
        $('slide-right').disabled = slides.at === slides.list.length - 1;
    }
    setFullText(params.get('text') ?? saved.text ?? DEFAULT_TEXT, 0);
    const secondsEl = $('seconds');
    // A length typed before stays as typed; otherwise it follows the pages.
    let secondsTouched = params.has('seconds') || ('seconds' in saved && saved.seconds !== '');
    // An emptied length follows the pages again.
    secondsEl.addEventListener('input', () => { secondsTouched = secondsEl.value !== ''; });
    /** Extra seconds the last page stays up before an export ends (and a player loops). */
    const endPause = () => Math.max(0, Number($('pause').value) || 0);
    /** One pass through the pages and the pause after the last. */
    const clipLength = () => board.cycle() + endPause();
    /** How an export starts: each page sent once, from blank or the last page. */
    const exportStart = () => ({ once: true, fromLast: $('seamless').checked });
    $('pause').addEventListener('input', () => {
        if (!secondsTouched && board) secondsEl.value = clipLength().toFixed(1);
    });

    const canExport = isVideoExportAvailable();
    if (!canExport) {
        $('export').disabled = true;
        $('export').title = 'needs a wasm build with the encoders: NATIVE_CODEC=1 web/build.sh';
        $('format').disabled = true;
    }

    let scene;
    let board;
    let environment = null;
    /** Pictures added (Picture… or dropped), for the picture flaps; their pieces for this board. */
    const pictures = [];
    /** Each picture's region on this board's pages, as last cut. */
    let cutRegions = '';
    // Pictures and emoji cut into pieces, kept by what they were cut from
    // (an emoji's flap colour comes from the style, so a new style cuts again).
    const cuts = new Map();
    const cut = (key, make) => {
        const k = `${key}|${look.theme}`;
        if (!cuts.has(k)) {
            // A few at a time: a picture's pieces are big.
            if (cuts.size >= 8) cuts.delete(cuts.keys().next().value);
            cuts.set(k, make());
        }
        return cuts.get(k);
    };
    const regionsNow = () => (board ? board.placements : []);
    const slices = () => {
        if (!board) return [];
        cutRegions = JSON.stringify(board.placements);
        const { cols } = board.shape;
        const cells = ([r0, c0, r1, c1]) => (r1 - r0 + 1) * (c1 - c0 + 1);
        // An emoji is drawn at a letter's size, as a letter is.
        const scales = pictureScales(board.placements.map(([j, box]) => (j >= EMOJI_SOURCE ? 0 : cells(box))));
        return board.placements.map(([j, box], k) => {
            const scale = j >= EMOJI_SOURCE ? 1 : scales[k];
            const emoji = j >= EMOJI_SOURCE ? EMOJIS[j - EMOJI_SOURCE] ?? { e: ' ', paper: 0 } : null;
            // What the pieces are cut from, for the painted tiles' cache.
            const key = emoji ? `e|${emoji.e}|${emoji.paper}` : pictures[j] ? `i|${idOf(pictures[j])}|${box}|${scale}` : `b|${box}|${scale}`;
            return {
                cols,
                region: box,
                scale,
                key,
                // A number past the pictures added shows a blank flap.
                slices: cut(key, () => (emoji
                    ? [emojiTile(emoji, look.theme)]
                    : pictures[j]
                        ? pictureSlices(pictures[j], box, scale)
                        : Array(cells(box)).fill(new Uint8ClampedArray(scale ** 2 * TEX_W * TEX_H * 4)))),
            };
        });
    };

    // The flaps' sound: Web Audio, started by the checkbox (a page may only
    // make sound after a click). Landings are grouped as in an export and
    // scheduled ahead on the audio clock.
    let audio = null;
    const startSound = () => {
        if (!$('sound').checked) {
            if (board) board.events = null;
            audio?.ctx.suspend();
            return;
        }
        if (!audio) {
            const ctx = new AudioContext({ sampleRate: SOUND_RATE });
            const takes = CLICK_PITCHES.map((p) => {
                const b = ctx.createBuffer(1, click(p).length, SOUND_RATE);
                b.copyToChannel(click(p), 0);
                return b;
            });
            audio = { ctx, takes };
        }
        audio.ctx.resume();
        if (board) board.events = [];
    };
    const playClicks = (now) => {
        if (!audio || !board?.events?.length) return;
        for (const [t, gain, pan, take] of clickGroups(board.events)) {
            const when = audio.ctx.currentTime + (t - now);
            if (when < audio.ctx.currentTime - 0.05) continue;
            const src = audio.ctx.createBufferSource();
            src.buffer = audio.takes[take];
            const g = audio.ctx.createGain();
            g.gain.value = gain * 0.6;
            const p = audio.ctx.createStereoPanner();
            p.pan.value = pan * 0.8;
            src.connect(g).connect(p).connect(audio.ctx.destination);
            src.start(Math.max(audio.ctx.currentTime, when));
        }
        board.events = [];
    };

    /** The view's backdrop, from the page's light or dark look (the page's
     * styles, so asked of it: this may run in a worker). */
    const setBackdrop = async () => {
        const c = (await host.cssVar('--scene')) || '#16181d';
        if (scene) scene.background = new THREE.Color(c);
    };
    const uiEl = $('ui');
    uiEl.value = document.documentElement.dataset.ui;
    const applyUi = () => {
        document.documentElement.dataset.ui = uiEl.value;
        localStorage.setItem('flipboard-ui', uiEl.value);
        setBackdrop();
    };
    uiEl.addEventListener('change', applyUi);
    // "System" follows the OS as it changes.
    matchMedia('(prefers-color-scheme: light)').addEventListener('change', () => {
        setBackdrop();
    });
    let ambient;
    let key;
    const camera = new THREE.PerspectiveCamera(FOV, 2, 0.1, 200);
    const controls = new OrbitControls(camera, canvas);
    controls.enableDamping = true;
    let t0 = performance.now();
    let busy = false;

    /** Fits the board in view, as it starts; the orbit controls take it from there. */
    function resetView() {
        place(camera, board);
        controls.target.set(0, 0, 0);
        controls.update();
        save({ view: null });
    }
    // The view, once the camera settles after an orbit, pan or zoom.
    let viewTimer = 0;
    controls.addEventListener('change', () => {
        clearTimeout(viewTimer);
        viewTimer = setTimeout(() => save({
            view: { position: camera.position.toArray(), target: controls.target.toArray() },
        }), 400);
    });

    function resize(refit = false) {
        const [w, h] = board.size();
        canvas.style.aspectRatio = `${w + 1} / ${h + 1}`;
        const cw = canvas.clientWidth;
        const ch = canvas.clientHeight;
        if (cw === 0 || ch === 0) return;
        renderer.setSize(cw, ch, false);
        camera.aspect = cw / ch;
        camera.updateProjectionMatrix();
        if (refit) resetView();
    }

    function applyLight() {
        if (!key) return;
        const az = (value('azimuth') * Math.PI) / 180;
        const el = (value('elevation') * Math.PI) / 180;
        const r = 12;
        key.position.set(r * Math.sin(az) * Math.cos(el), r * Math.sin(el), r * Math.cos(az) * Math.cos(el));
        key.intensity = value('key');
        ambient.intensity = value('ambient');
    }


    /** Readouts beside the sliders. */
    function showValues() {
        for (const out of document.querySelectorAll('#inspector output')) {
            const input = $(out.htmlFor.value);
            const unit = { speed: '×', amount: '×', tempo: '×', azimuth: '°', elevation: '°' }[input.id] ?? '';
            out.textContent = `${Number(input.value).toFixed(input.step < 1 ? 2 : 0)}${unit}`;
        }
    }

    function show() {
        const num = (id, lo, hi, dflt) => {
            const v = Math.round(Number($(id).value));
            return Number.isFinite(v) ? Math.min(hi, Math.max(lo, v)) : dflt;
        };
        const options = {
            rows: num('rows', 1, 24, 6),
            cols: num('cols', 1, 60, 22),
            hold: Math.max(1, Number($('hold').value) || 9),
            align: $('align').value,
            valign: $('valign').value,
            speed: value('speed'),
            order: $('order').value,
            travel: $('travel').value,
            pages: [...slides.list],
            style: look.theme,
        };
        const refit = !board || board.rows !== options.rows || board.cols !== options.cols;
        scene = new THREE.Scene();
        scene.background = new THREE.Color('#16181d');
        setBackdrop();
        ambient = new THREE.AmbientLight(0xffffff, 0.35);
        key = new THREE.DirectionalLight(0xffffff, 2.2);
        // Soft shadows: a falling flap's on the half below it, the drums' on
        // the frame.
        key.castShadow = $('shadows').checked;
        key.shadow.mapSize.set(2048, 2048);
        Object.assign(key.shadow.camera, { left: -12, right: 12, top: 12, bottom: -12, near: 0.5, far: 60 });
        key.shadow.radius = 3;
        scene.add(ambient, key);
        // A studio room to reflect, without which metal looks black.
        environment ??= new THREE.PMREMGenerator(renderer).fromScene(new THREE.RoomEnvironment(), 0.04).texture;
        scene.environment = environment;
        scene.environmentIntensity = 0.35;
        applyLight();
        board = new Board(scene, material, options);
        if (audio && $('sound').checked) board.events = [];
        // The picture's pieces are cut to the board, so a new size cuts them
        // again; and the atlas carries a set of letters for each ink in use.
        if (pictures.length || board.placements.length || String(inksUsed(board.pages)) !== String(atlasInks)) retexture();
        board.motion.kind = $('motion').value;
        board.motion.amount = value('amount');
        board.motion.tempo = value('tempo');
        board.motion.react = $('react').checked;
        if (!secondsTouched) secondsEl.value = clipLength().toFixed(1);
        resize(refit);
        t0 = performance.now();
        const pages = board.pages.length;
        setStatus(`${options.rows}×${options.cols}, ${pages} page${pages === 1 ? '' : 's'}`);
    }

    /** Renders `frames` frames at w×h into an sRGB target, the colours the screen shows. */
    async function capture(w, h, frames, fps, update, consume) {
        const target = new THREE.WebGLRenderTarget(w, h, { colorSpace: 'srgb', samples: 4 });
        let pending = Promise.resolve();
        // The view on screen, at the output's shape.
        const cam = new THREE.PerspectiveCamera(FOV, w / h, 0.1, 200);
        cam.position.copy(camera.position);
        cam.lookAt(controls.target);
        cam.updateProjectionMatrix();
        const photo = $('photo').checked;
        try {
            return await captureSceneFrames(renderer, scene, cam, {
                width: w, height: h, fps, frames, update, renderTarget: target, concurrency: 1,
                mapFrame: (rgba, i) => {
                    if (photo) photoLook(rgba, w, h, i);
                    // Handed on and dropped, so only one frame is alive at a time.
                    if (!consume) return rgba;
                    pending = pending.then(() => consume(rgba, i));
                    return null;
                },
            }).then(async (out) => { await pending; return out; });
        } finally {
            target.dispose?.();
        }
    }

    async function pngBytes(width) {
        const [w, h] = sizeFor(board, width);
        const [rgba] = await capture(w, h, 1, 30);
        const pixels = new Uint8ClampedArray(rgba.length);
        pixels.set(rgba);
        for (let i = 3; i < pixels.length; i += 4) pixels[i] = 255;
        const c2d = document.createElement('canvas');
        c2d.width = w;
        c2d.height = h;
        c2d.getContext('2d').putImageData(new ImageData(pixels, w, h), 0, 0);
        const blob = await new Promise((r) => c2d.toBlob(r, 'image/png'));
        return { blob, w, h };
    }

    /**
     * Plays the board from the start into a GIF or MP4, encoding each frame
     * as it is captured so the clip never sits in memory whole: GIF through
     * the streaming writer in wasm, MP4 through the browser's own H.264
     * encoder (WebCodecs) muxed in wasm. Without those (an older build, or a
     * browser with no `VideoEncoder`) it falls back to collecting the frames
     * and encoding them at the end, at a smaller size.
     */
    async function animation(format, seconds) {
        const gif = format === 'gif';
        const streaming = params.get('stream') !== '0'
            && (gif ? !!wasm.WebGifWriter : !!(wasm.WebMp4Writer && await h264Supported()));
        const fps = gif ? 15 : streaming ? 30 : 24;
        // The chosen width; a GIF at half, as its palette and size suffer
        // more than a video's (and without WebCodecs, a little smaller).
        const wide = Number($('resolution').value) || 1280;
        const [w, h] = sizeFor(board, gif ? Math.min(1280, wide / 2) : streaming ? wide : Math.min(wide, 960));
        const frames = Math.max(1, Math.round(seconds * fps));
        const started = performance.now();
        // An MP4 carries the flaps' sound when the sound is on.
        const audio = !gif && streaming && $('sound').checked;
        const sink = !streaming ? null : gif ? gifSink(w, h, fps) : mp4Sink(w, h, fps, audio);
        const live = board.events;
        board.reset({ ...exportStart(), fit: seconds });
        board.events = audio ? [] : null;
        const rgba = await capture(w, h, frames, fps, (i) => {
            board.update(i / fps);
            if (i % fps === 0) setStatus(`rendering ${i + 1}/${frames}`);
        }, sink && ((frame, i) => sink.push(frame, i)));
        const captured = performance.now();
        setStatus(sink ? 'finishing…' : `encoding ${frames} frames…`);
        await new Promise((r) => setTimeout(r, 0));
        const sound = audio ? mixClicks(board.events, seconds) : null;
        board.events = live;
        const bytes = sink
            ? await sink.finish(sound)
            : new VideoExporter({ width: w, height: h, fps, format, gifColors: 256 }).encode(rgba).bytes;
        const timing = {
            streaming, frames, w, h, fps,
            captureMs: Math.round(captured - started),
            finishMs: Math.round(performance.now() - captured),
            encodeMs: sink?.encodeMs,
        };
        return { bytes, ...timing };
    }

    async function h264Supported() {
        if (typeof VideoEncoder === 'undefined') return false;
        const { supported } = await VideoEncoder.isConfigSupported(h264Config(1280, 720, 30));
        return !!supported;
    }

    function h264Config(width, height, fps) {
        // High profile, level 4.0 up to 1080p at 30, 5.1 past it (to 4K).
        const level = width * height > 1920 * 1088 ? '33' : '28';
        return {
            codec: `avc1.6400${level}`, width, height, framerate: fps,
            bitrate: Math.round(width * height * fps * 0.15), avc: { format: 'avc' },
        };
    }

    /** GIF frames go to a worker to be quantised, so the page keeps drawing. */
    function gifSink(w, h, fps) {
        const worker = new Worker('/web/examples/flipboard-gif-worker.js', { type: 'module' });
        let sent = 0;
        let done = 0;
        let failure = null;
        let wake = null;
        let finished = null;
        const ready = new Promise((resolve) => {
            worker.onmessage = ({ data }) => {
                if (data.ready) resolve();
                if (data.done) [done, sink.encodeMs] = [data.done, Math.round(data.busyMs)];
                if (data.error) failure = new Error(data.error);
                if (data.bytes) finished?.(new Uint8Array(data.bytes));
                wake?.();
            };
        });
        worker.postMessage({ start: { width: w, height: h, fps, colors: 256 } });
        const waitFor = (ok) => new Promise((resolve) => {
            const check = () => (ok() || failure ? resolve() : (wake = check));
            check();
        });
        const sink = {
            /** Time the worker spent encoding, for the record. */
            encodeMs: 0,
            async push(frame) {
                await ready;
                if (failure) throw failure;
                // Its own buffer, so it can be handed over rather than copied.
                const own = frame.byteOffset === 0 && frame.byteLength === frame.buffer.byteLength
                    ? frame : frame.slice();
                worker.postMessage({ frame: own.buffer }, [own.buffer]);
                sent += 1;
                // At most four frames waiting in the worker.
                await waitFor(() => sent - done <= 4);
            },
            async finish() {
                await ready;
                const bytes = new Promise((resolve) => { finished = resolve; });
                worker.postMessage({ finish: true });
                await Promise.race([bytes, waitFor(() => false)]);
                worker.terminate();
                if (failure) throw failure;
                return bytes;
            },
        };
        return sink;
    }

    function mp4Sink(w, h, fps, audio = false) {
        const us = Math.round(1e6 / fps);
        let writer = null;
        let failure = null;
        const encoder = new VideoEncoder({
            output(chunk, meta) {
                try {
                    // The first output carries the avcC the file header needs.
                    if (!writer) {
                        writer = new wasm.WebMp4Writer(w, h, 1e6, new Uint8Array(meta.decoderConfig.description), audio ? SOUND_RATE : 0);
                    }
                    const data = new Uint8Array(chunk.byteLength);
                    chunk.copyTo(data);
                    writer.pushSample(data, us, chunk.type === 'key');
                } catch (e) {
                    failure = e;
                }
            },
            error(e) { failure = e; },
        });
        encoder.configure(h264Config(w, h, fps));
        return {
            async push(frame, i) {
                if (failure) throw failure;
                const video = new VideoFrame(frame, {
                    format: 'RGBA', codedWidth: w, codedHeight: h, timestamp: i * us, duration: us,
                });
                // A keyframe every two seconds, so the file seeks.
                encoder.encode(video, { keyFrame: i % (fps * 2) === 0 });
                video.close();
                // Keep the encoder's queue short: frames waiting there are
                // frames held in memory.
                while (encoder.encodeQueueSize > 4) await new Promise((r) => setTimeout(r, 1));
            },
            async finish(sound) {
                await encoder.flush();
                encoder.close();
                if (failure) throw failure;
                if (sound) writer.pushAudio(...sound);
                const bytes = writer.finish();
                writer.free();
                return bytes;
            },
        };
    }

    /**
     * The board's animation as a `.usdz`: the drums replayed from the start
     * and their steps turned into flaps (see drumFlaps and flipboard-usdz.js).
     */
    async function usdzBytes(seconds) {
        const RATE = 60;
        const { fromLast } = exportStart();
        const start = board.startGlyphs(fromLast);
        const startInks = board.startInks(fromLast);
        const sim = Object.assign(Object.create(Board.prototype), {
            rows: board.rows, cols: board.cols, step: board.step, hold: board.hold, shape: board.shape,
            order: board.order, travel: board.travel,
            source: board.source, live: board.live, clock0: Date.now(), shownKey: '', liveAt: -1,
            cells: board.cells.map(({ cx, cy }, i) => ({
                cx, cy, current: start[i], target: start[i], stepAt: 0, stepping: false, steps: 0, dur: 0,
                ink: startInks[i],
            })),
            page: 0, nextPageAt: FIRST_PAGE_AT,
        });
        sim.relayout(0);
        sim.limit = sim.pages.length;
        const n = CHARSET.length;
        // Every step each drum takes: when it starts and the glyph that
        // falls, read off a replay fine enough that no step goes unseen.
        const steps = sim.cells.map(() => []);
        const recolours = sim.cells.map(() => []);
        const firstInks = sim.cells.map((cell) => cell.ink ?? 0);
        const inks = [...firstInks];
        const SCAN = 480;
        const scans = Math.ceil(seconds * SCAN);
        for (let i = 0; i <= scans; i++) {
            sim.advance(i / SCAN);
            sim.cells.forEach((cell, c) => {
                const s = steps[c];
                if (cell.stepping && s[s.length - 1]?.[0] !== cell.stepAt) s.push([cell.stepAt, cell.current, cell.dur, cell.ink ?? 0, cell.next]);
                // A page sent in another ink repaints the drum.
                if ((cell.ink ?? 0) !== inks[c]) {
                    // (Where a direct drum is, counted in the flaps it has shown.)
                    const at = sim.travel !== 'drum' ? s.length - (cell.stepping ? 1 : 0) : cell.current;
                    recolours[c].push([cell.inkAt ?? i / SCAN, at, inks[c], cell.ink ?? 0]);
                    inks[c] = cell.ink ?? 0;
                }
            });
            if (i % 2400 === 0) {
                setStatus(`USDZ: playing ${Math.round((100 * i) / scans)}%`);
                await new Promise((r) => setTimeout(r, 0));
            }
        }
        let halves = 0;
        // The full atlas, laid out as the flaps' UVs below expect.
        const full = await atlasPixels(coverage, look.theme, slices(), inksUsed(sim.pages), () => new Promise((r) => setTimeout(r, 0)));
        useLayout(full.layout);
        const drums = sim.cells.map((cell, c) => {
            if (sim.travel !== 'drum') {
                // A drum that goes straight to each symbol is built as one
                // holding just the symbols it shows, in the order it shows
                // them: its k-th step is from the k-th to the next. A loop
                // that comes back to the start reuses the first flap.
                const shown = [start[c], ...steps[c].map((e) => e[4])];
                // (At least three flaps: on two, the flap above the one
                // falling is the one below it too.)
                if (shown.length > 3 && shown[shown.length - 1] === shown[0]) shown.pop();
                while (shown.length < 3) shown.push((shown[shown.length - 1] + 1) % n);
                const virtual = steps[c].map((e, k) => [e[0], k, e[2], e[3]]);
                const skin = drumFlaps(virtual, 0, sim.step, shown.length, seconds, c, recolours[c], firstInks[c], shown);
                halves += 2 * skin.flaps.length;
                return { name: `Drum_${Math.floor(c / sim.cols)}_${c % sim.cols}`, x: cell.cx, y: cell.cy, ...skin };
            }
            const skin = drumFlaps(steps[c], start[c], sim.step, n, seconds, c, recolours[c], firstInks[c]);
            halves += 2 * skin.flaps.length;
            return { name: `Drum_${Math.floor(c / sim.cols)}_${c % sim.cols}`, x: cell.cx, y: cell.cy, ...skin };
        });
        setStatus('USDZ: writing…');
        await new Promise((r) => setTimeout(r, 0));
        const { frame: hex, metalness, roughness } = STYLES[look.theme] ?? STYLES.classic;
        const linear = (v) => (v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4);
        const frame = { color: [16, 8, 0].map((k) => linear(((hex >> k) & 255) / 255)), metalness, roughness };
        // The board's motion as the root's own transform, 60 samples a
        // second (a hum buzzes faster than 20), its periods fitted to the
        // clip so the loop closes.
        let sway = null;
        if (board.motion.kind !== 'none' || board.motion.react) {
            const steps = Math.max(2, Math.round(seconds * 60));
            const q = new THREE.Quaternion();
            const e = new THREE.Euler();
            sway = { times: [], translate: [], orient: [], scale: [] };
            for (let i = 0; i <= steps; i++) {
                const t = (seconds * i) / steps;
                const { kind, amount, tempo, react } = board.motion;
                const pages = { first: FIRST_PAGE_AT, hold: board.hold, count: sim.pages.length, once: true, react };
                const m = motion(kind, amount, t, seconds, board.size()[1], tempo, pages);
                q.setFromEuler(e.set(...m.rotation));
                sway.times.push(t * RATE);
                sway.translate.push(m.position);
                sway.orient.push([q.w, q.x, q.y, q.z]);
                sway.scale.push(m.scale);
            }
        }
        const maps = compactAtlas(full, drums.flatMap((d) => d.flaps.flatMap((f) => [f.front, f.back])));
        // Within what a phone's Quick Look plays: the colour to 4096 texels a
        // side, the normals and roughness (fine grain, and big as PNGs) to
        // 2048. UVs are fractions of the texture, so they hold at any size.
        const fit = (most) => {
            const k = Math.min(1, most / Math.max(maps.w, maps.h));
            return [Math.max(1, Math.round(maps.w * k)), Math.max(1, Math.round(maps.h * k))];
        };
        const text = usda({ housing: frameArrays(board.cols, board.rows), rate: RATE, end: seconds * RATE, look, frame, drums, sway });
        const bytes = usdzArchive([
            { name: 'scene.usda', data: new TextEncoder().encode(text) },
            { name: 'textures/atlas.png', data: await pngBytesOf(maps.color, maps.w, maps.h, fit(4096)) },
            { name: 'textures/normal.png', data: await pngBytesOf(maps.normal, maps.w, maps.h, fit(2048)) },
            { name: 'textures/roughness.png', data: await pngBytesOf(maps.rough, maps.w, maps.h, fit(2048)) },
        ]);
        return { bytes, halves };
    }

    async function guarded(work) {
        if (busy) return;
        busy = true;
        for (const id of ['png', 'export', 'usdz', 'apply']) $(id).disabled = true;
        errEl.textContent = '';
        try {
            await work();
        } catch (e) {
            fail(e);
        } finally {
            busy = false;
            for (const id of ['png', 'usdz', 'apply']) $(id).disabled = false;
            $('export').disabled = !canExport;
        }
    }

    $('apply').addEventListener('click', () => guarded(async () => show()));
    for (const id of ['align', 'valign']) $(id).addEventListener('change', () => guarded(async () => show()));
    textEl.addEventListener('keydown', (e) => {
        if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) {
            e.preventDefault();
            $('apply').click();
        }
    });
    $('png').addEventListener('click', () => guarded(async () => {
        setStatus('rendering PNG…');
        const { blob, w, h } = await pngBytes(Math.max(1600, Number($('resolution').value) || 0));
        const name = `${fileStem(fullText())}.png`;
        downloadBlob(blob, name);
        setStatus(`saved ${name} (${w}×${h})`);
    }));
    $('export').addEventListener('click', () => guarded(async () => {
        const format = $('format').value;
        const seconds = Math.max(0.5, Number(secondsEl.value) || clipLength());
        const clip = await animation(format, seconds);
        const name = `${fileStem(fullText())}.${format}`;
        if (seconds < board.cycle()) {
            fail(new Error(`${name} is ${seconds} s, shorter than one pass through the pages (${board.cycle().toFixed(1)} s): the last pages aren't in it. Clear the length to follow the pages.`));
        }
        downloadBlob(new Blob([clip.bytes], { type: format === 'gif' ? 'image/gif' : 'video/mp4' }), name);
        const secs = ((clip.captureMs + clip.finishMs) / 1000).toFixed(1);
        setStatus(`saved ${name} (${clip.w}×${clip.h}, ${(clip.bytes.length / 1e6).toFixed(1)} MB, ${secs} s)`);
        // The export replayed the board from the start; carry on from there.
        board.reset();
        t0 = performance.now();
    }));
    /** The animation from the top: the first page flips up as it did at the start. */
    const restart = () => {
        if (busy) return;
        board.reset();
        t0 = performance.now();
        if ($('board-edit').checked) {
            // Out of editing, so the pages play through.
            $('board-edit').checked = false;
            $('board-edit').dispatchEvent(new Event('change'));
        }
        setStatus('restarted');
    };
    $('restart').addEventListener('click', restart);
    // R restarts too, when no text field has the keys.
    document.addEventListener('keydown', (e) => {
        if (e.key.toLowerCase() !== 'r' || e.metaKey || e.ctrlKey || e.altKey) return;
        const at = document.activeElement;
        if (at && (at === gridEl || at.tagName === 'TEXTAREA' || at.tagName === 'INPUT' || at.isContentEditable)) return;
        restart();
    });
    $('usdz').addEventListener('click', () => guarded(async () => {
        const seconds = Math.max(0.5, Number(secondsEl.value) || clipLength());
        const started = performance.now();
        const { bytes, halves } = await usdzBytes(seconds);
        const name = `${fileStem(fullText())}.usdz`;
        downloadBlob(new Blob([bytes], { type: 'model/vnd.usdz+zip' }), name);
        if (seconds < board.cycle()) {
            fail(new Error(`${name} is ${seconds} s, shorter than one pass through the pages (${board.cycle().toFixed(1)} s): the last pages aren't in it. Clear the length to follow the pages.`));
        }
        const secs = ((performance.now() - started) / 1000).toFixed(1);
        setStatus(`saved ${name} (${halves} flap halves, ${(bytes.length / 1e6).toFixed(1)} MB, ${secs} s)`);
    }));
    $('view').addEventListener('click', resetView);
    /** A new atlas, in the theme's colours and the chosen font's shapes. */
    /**
     * New maps for the board, painted a slice at a time while it keeps
     * flipping on its current ones, then swapped in. A newer call wins.
     */
    let texturing = 0;
    async function retexture() {
        const generation = ++texturing;
        look.theme = $('theme').value;
        const maps = await atlasTextures(coverage, look.theme, slices(), board ? inksUsed(board.pages) : [0],
            () => new Promise((r) => requestAnimationFrame(() => r())));
        if (generation !== texturing) {
            for (const t of [maps.map, maps.normalMap, maps.roughnessMap]) t.dispose();
            return;
        }
        const old = material;
        useLayout(maps.layout);
        material = flapMaterial(maps, look);
        board.material = material;
        const frame = board.housing.material;
        board.housing.material = frameMaterial(look.theme);
        frame.dispose?.();
        for (const t of [old.map, old.normalMap, old.roughnessMap]) t?.dispose?.();
        old.dispose?.();
    }
    $('theme').addEventListener('change', retexture);
    $('shadows').addEventListener('change', () => { if (key) key.castShadow = $('shadows').checked; });
    $('sound').addEventListener('change', startSound);
    // The photo look on screen: the stage's vignette, and grain redrawn a few
    // times a second on a small canvas stretched over the view.
    const grain = $('grain');
    grain.width = 320;
    grain.height = 180;
    const grainCtx = grain.getContext('2d');
    let grainAt = 0;
    const drawGrain = (now) => {
        if (!$('photo').checked || now - grainAt < 80) return;
        grainAt = now;
        const img = grainCtx.createImageData(grain.width, grain.height);
        for (let i = 0; i < img.data.length; i += 4) {
            const v = Math.random() * 255;
            img.data.set([v, v, v, 255], i);
        }
        grainCtx.putImageData(img, 0, 0);
    };
    const applyPhoto = () => $('canvas').parentElement.classList.toggle('photo', $('photo').checked);
    $('photo').addEventListener('change', applyPhoto);
    applyPhoto();
    // Sound kept on from last time starts with the first click on the page.
    if ($('sound').checked) document.addEventListener('pointerdown', startSound, { once: true });
    $('font').addEventListener('change', async () => {
        if ($('font').value === 'file') {
            $('fontfile').click();
            return;
        }
        const pick = $('font').value;
        try {
            if (pick.startsWith('mlfont')) setStatus('loading the MIT Media Lab Font…');
            coverage = await coverageFor(pick);
            retexture();
            if (pick.startsWith('mlfont')) setStatus(MLFONT.credit);
        } catch (e) {
            fail(new Error(`${$('font').selectedOptions[0]?.textContent}: couldn't load (${e.message})`));
        }
    });
    $('picture').addEventListener('click', () => $('picturefile').click());
    /**
     * Pictures from files (Picture… or dropped on the page): each a page of
     * its own at the end, `{i:n}` (the first plain `{i}`; `{image}` works too), unless the
     * text already has a place for it, so a clip ends on them.
     */
    const addPictures = async (files) => {
        const added = [];
        for (const file of files) {
            if (!file.type.startsWith('image/')) continue;
            if (pictures.length >= MAX_PICTURES) {
                fail(new Error(`a board holds ${MAX_PICTURES} pictures; ${file.name} left out`));
                break;
            }
            try {
                pictures.push(await createImageBitmap(file));
            } catch (e) {
                fail(new Error(`${file.name}: not a picture this browser can read (${e.message})`));
                continue;
            }
            const n = pictures.length;
            const token = n === 1 ? '{i}' : `{i:${n}}`;
            const placed = new RegExp(n === 1 ? '\\{i(mage)?(:1)?\\}' : `\\{i(mage)?:${n}\\}`, 'i');
            if (!placed.test(fullText())) slides.list.push(token);
            added.push(`${file.name} as ${token}`);
        }
        if (!added.length) return;
        pictureSwatches();
        // The length back to following the pages, so a clip reaches the
        // new picture pages at the end rather than stopping short of them.
        secondsTouched = false;
        delete saved.seconds;
        setFullText(fullText());
        save({ text: fullText() });
        show();
        setStatus(added.join(', '));
    };
    $('picturefile').addEventListener('change', () => addPictures([...$('picturefile').files]));
    // Drop pictures anywhere on the page.
    let dragDepth = 0;
    const hasFiles = (e) => [...(e.dataTransfer?.types ?? [])].includes('Files');
    document.addEventListener('dragenter', (e) => {
        if (!hasFiles(e)) return;
        dragDepth += 1;
        document.body.classList.add('dropping');
    });
    document.addEventListener('dragleave', () => {
        dragDepth = Math.max(0, dragDepth - 1);
        if (!dragDepth) document.body.classList.remove('dropping');
    });
    document.addEventListener('dragover', (e) => {
        if (hasFiles(e)) e.preventDefault();
    });
    document.addEventListener('drop', (e) => {
        if (!hasFiles(e)) return;
        e.preventDefault();
        dragDepth = 0;
        document.body.classList.remove('dropping');
        addPictures([...e.dataTransfer.files]);
    });
    $('fontfile').addEventListener('change', async () => {
        const file = $('fontfile').files[0];
        if (!file) return;
        try {
            // Any font the browser reads: .ttf, .otf, .woff, .woff2.
            coverage = fontCoverage(await loadFace('FlipboardUpload', await file.arrayBuffer()));
            retexture();
            $('font').querySelector('option[value=file]').textContent = file.name;
        } catch (e) {
            fail(new Error(`${file.name}: not a font this browser can read (${e.message})`));
        }
    });
    for (const id of ['roughness', 'metalness']) {
        $(id).addEventListener('input', () => {
            look[id] = value(id);
            material[id] = look[id];
            showValues();
        });
    }
    $('motion').addEventListener('change', () => { board.motion.kind = $('motion').value; });
    // A new order or travel shows from the next page sent.
    for (const id of ['order', 'travel']) $(id).addEventListener('change', () => { board[id] = $(id).value; });
    $('amount').addEventListener('input', () => {
        board.motion.amount = value('amount');
        showValues();
    });
    $('react').addEventListener('change', () => { board.motion.react = $('react').checked; });
    $('tempo').addEventListener('input', () => {
        board.motion.tempo = value('tempo');
        showValues();
    });
    $('speed').addEventListener('input', () => {
        board.step = STEP / value('speed');
        showValues();
    });
    for (const id of ['key', 'ambient', 'azimuth', 'elevation']) {
        $(id).addEventListener('input', () => { applyLight(); showValues(); });
    }
    showValues();
    new ResizeObserver(() => board && resize()).observe(canvas);

    // ---- sharing, embedding, the phone layout --------------------------

    /** A link to this page with the text and every setting that differs from the start. */
    const shareLink = (embed) => {
        const q = new URLSearchParams();
        for (const id of SAVED) {
            // The length only when typed; otherwise it follows the pages.
            if (id === 'text' || (id === 'seconds' && !secondsTouched)) continue;
            const el = $(id);
            const v = el.type === 'checkbox' ? el.checked : el.value;
            if (v !== DEFAULTS[id]) q.set(id, el.type === 'checkbox' ? (v ? '1' : '0') : v);
        }
        if (fullText() !== DEFAULT_TEXT) q.set('text', fullText());
        if (embed) q.set('embed', '1');
        return `${location.origin}${location.pathname}?${q}`;
    };
    const copy = async (text, what) => {
        try {
            await navigator.clipboard.writeText(text);
            setStatus(`${what} copied`);
        } catch {
            // No clipboard over plain http on the LAN: show it to copy by hand.
            window.prompt(`${what}:`, text);
        }
    };
    $('share').addEventListener('click', () => copy(shareLink(false), 'link'));
    $('embedlink').addEventListener('click', () => copy(shareLink(true), 'embed link'));
    $('settings').addEventListener('click', () => document.body.classList.toggle('settings-open'));
    // The settings sections stay open or folded as they were left.
    const SECTIONS_KEY = 'flipboard-sections';
    const sections = (() => {
        try {
            return JSON.parse(localStorage.getItem(SECTIONS_KEY)) ?? {};
        } catch {
            return {};
        }
    })();
    for (const d of document.querySelectorAll('#inspector details')) {
        if (d.dataset.sec in sections) d.open = sections[d.dataset.sec];
        d.addEventListener('toggle', () => {
            sections[d.dataset.sec] = d.open;
            localStorage.setItem(SECTIONS_KEY, JSON.stringify(sections));
        });
    }
    if (params.get('embed') === '1') {
        document.body.classList.add('embed');
        // Double-click for the whole screen.
        canvas.addEventListener('dblclick', () => (document.fullscreenElement ? document.exitFullscreen() : document.documentElement.requestFullscreen?.()));
    }

    // ---- the board editor ------------------------------------------------

    /** A row back as text: colour tiles as `{name}`, inks as `{ink:name}` runs. */
    const tileNames = (row) => {
        let out = '';
        let [ink, paper] = [0, 0];
        for (const c of row) {
            const g = glyphOf(c);
            const k = inkOf(c);
            // A picture's number is no ink: written as the picture.
            const emoji = emojiOf(c);
            if (emoji) {
                // An emoji keeps the background run going (or starts one).
                if (emoji.paper !== paper) {
                    out += emoji.paper ? `{bg:${INKS[emoji.paper - 1][0]}}` : '{bg}';
                    paper = emoji.paper;
                }
                out += emoji.e;
                continue;
            }
            if (g === CHARSET.length - 1) {
                out += k ? `{i:${k + 1}}` : '{i}';
                continue;
            }
            const [ki, kp] = [inkPart(k), paperPart(k)];
            if (kp !== paper) {
                out += kp ? `{bg:${INKS[kp - 1][0]}}` : '{bg}';
                paper = kp;
            }
            // A blank has no ink to change, so it doesn't break an ink run.
            if (g === 0) {
                out += ' ';
                continue;
            }
            if (ki !== ink) {
                out += ki ? `{ink:${INKS[ki - 1][0]}}` : '{ink}';
                ink = ki;
            }
            const t = c.charCodeAt(0) - 0xe000;
            out += k ? CHARSET[g] : t >= 0 && t < TILES.length ? `{${TILES[t][0]}}` : c;
        }
        // Blanks with a background are meant, trailing or not.
        const tail = `${ink ? '{ink}' : ''}${paper ? '{bg}' : ''}`;
        return tail ? `${paper ? out : out.trimEnd()}${tail}` : out;
    };

    // The cursor, and the cells selected: a set of "r,c", any shape. A drag
    // or Shift selects a rectangle from the anchor; Cmd/Ctrl adds cells to
    // the set (or takes one out), so a selection can be anywhere.
    const ed = { pages: [], page: 0, row: 0, col: 0, ink: 0, paper: 0, sel: null, anchor: [0, 0], base: null, dragging: false };
    const cellKey = (r, c) => `${r},${c}`;
    /** The cells of the rectangle between two corners, as a set. */
    const rect = ([ra, ca], [rb, cb]) => {
        const out = new Set();
        for (let r = Math.min(ra, rb); r <= Math.max(ra, rb); r++) {
            for (let c = Math.min(ca, cb); c <= Math.max(ca, cb); c++) out.add(cellKey(r, c));
        }
        return out;
    };
    /** The selected cells, or the cursor's alone. */
    const selected = () => (ed.sel ? [...ed.sel].map((k) => k.split(',').map(Number)) : [[ed.row, ed.col]]);
    /** `make(char)` written into every selected cell. */
    const fill = (make) => {
        const rows = ed.pages[ed.page];
        for (const [r, c] of selected()) {
            const row = [...rows[r]];
            row[c] = make(row[c]);
            rows[r] = row.join('');
        }
    };
    window.addEventListener('mouseup', () => { ed.dragging = false; });
    const gridEl = $('ed-grid');
    /** The pages as the board lays them out, padded to whole rows. */
    const loadEditor = () => {
        const { rows, cols } = board.shape;
        ed.pages = board.laid.map((p) => Array.from({ length: rows }, (_, r) => (p[r] ?? '').padEnd(cols, ' ').slice(0, cols)));
        if (!ed.pages.length) ed.pages = [Array(rows).fill(' '.repeat(cols))];
        ed.page = Math.min(pageOf(slides.at), ed.pages.length - 1);
    };
    /**
     * The edited pages back into the text box, row for row: marked `[l]`
     * where the board's alignment would otherwise move a row, and blank rows
     * kept where it would otherwise drop them.
     */
    const saveEditor = () => {
        const { align, valign } = board.shape;
        // What it was, to undo to.
        history.back.push({ list: [...slides.list], at: slides.at });
        if (history.back.length > 200) history.back.shift();
        history.ahead.length = 0;
        slides.list = ed.pages.map((rows) => {
            // A page of one picture throughout is just that picture.
            const first = rows[0]?.[0];
            if (first && glyphOf(first) === CHARSET.length - 1 && rows.every((r) => [...r].every((c) => c === first))) return tileNames(first);
            const out = rows.map((r) => tileNames(r.trimEnd()));
            if (valign === 'top') while (out.length > 1 && out[out.length - 1] === '') out.pop();
            return out.map((r) => ((align !== 'left' && r) || (valign !== 'top' && !r) ? `[l]${r}` : r)).join('|');
        });
        // (The editor's pages are the board's: a slide that ran onto a
        // second page is two slides now.)
        slides.at = Math.min(ed.page, slides.list.length - 1);
        textEl.value = slides.list[slides.at];
        drawSlides();
        save({ text: fullText() });
        board.setSource([...slides.list]);
        refreshInks();
        board.showPage(ed.page, (performance.now() - t0) / 1000);
    };
    const drawEditor = () => {
        const { cols } = board.shape;
        drawMarks();
        const n = ed.sel?.size ?? 0;
        $('ed-hint').textContent = n > 1
            ? `${n} cells selected: a key, a swatch or an emoji fills them all · Esc lets go`
            : `row ${ed.row + 1}, column ${ed.col + 1} · type, or pick from the rows above`;
        gridEl.style.gridTemplateColumns = `repeat(${cols}, minmax(14px, 1fr))`;
        const rows = ed.pages[ed.page];
        gridEl.replaceChildren(...rows.flatMap((row, r) => [...row].map((c, k) => {
            const cell = document.createElement('span');
            const tile = c.charCodeAt(0) - 0xe000;
            const ink = inkOf(c);
            if (tile >= 0 && tile < TILES.length) cell.style.background = `rgb(${TILES[tile][1].join(',')})`;
            else if (emojiOf(c)) {
                const { e, paper } = emojiOf(c);
                cell.textContent = e;
                cell.classList.add('emoji');
                if (paper) cell.style.background = `rgb(${INKS[paper - 1][1].join(',')})`;
            } else if (glyphOf(c) === CHARSET.length - 1) cell.textContent = ink ? `▦${ink + 1}` : '▦';
            else if (ink) {
                const [ki, kp] = [inkPart(ink), paperPart(ink)];
                cell.textContent = CHARSET[glyphOf(c)];
                if (ki) cell.style.color = `rgb(${INKS[ki - 1][1].join(',')})`;
                if (kp) cell.style.background = `rgb(${INKS[kp - 1][1].join(',')})`;
            } else cell.textContent = c === IMAGE ? '▦' : c;
            if (r === ed.row && k === ed.col) cell.className = 'at';
            if (ed.sel?.has(cellKey(r, k))) cell.classList.add('sel');
            cell.addEventListener('mousedown', (e) => {
                e.preventDefault();
                pressCell(r, k, e);
            });
            // Dragging across cells selects a rectangle of them.
            cell.addEventListener('mouseenter', () => dragToCell(r, k));
            return cell;
        })));
    };
    /**
     * A press on cell (r, k), in the grid or on the board: Shift selects the
     * rectangle from the anchor (added to the rest with Cmd/Ctrl too),
     * Cmd/Ctrl takes the cell in or out of the selection (a drag from there
     * adds a rectangle), a plain press puts the cursor there and starts a
     * drag. Typing then goes to the cells.
     */
    function pressCell(r, k, e) {
        gridEl.focus({ preventScroll: true });
        if (e.shiftKey) {
            const add = (e.metaKey || e.ctrlKey) && ed.sel ? ed.sel : new Set();
            ed.sel = new Set([...add, ...rect(ed.anchor, [r, k])]);
            ed.base = null;
        } else if (e.metaKey || e.ctrlKey) {
            ed.sel ??= new Set([cellKey(ed.row, ed.col)]);
            const key = cellKey(r, k);
            if (ed.sel.has(key)) ed.sel.delete(key);
            else ed.sel.add(key);
            if (!ed.sel.size) ed.sel = null;
            ed.base = ed.sel ? new Set(ed.sel) : new Set();
            ed.anchor = [r, k];
            ed.dragging = true;
        } else {
            ed.sel = null;
            ed.base = new Set();
            ed.anchor = [r, k];
            ed.dragging = true;
        }
        [ed.row, ed.col] = [r, k];
        drawEditor();
    }
    /** A drag on to cell (r, k): the rectangle from where it started. */
    function dragToCell(r, k) {
        if (!ed.dragging) return;
        ed.sel = new Set([...(ed.base ?? []), ...rect(ed.anchor, [r, k])]);
        drawEditor();
    }

    // ---- editing on the board itself -----------------------------------
    // With the Board tab open, the 3D board is the editor: the flap under
    // the pointer lights up, a press or drag on the flaps selects them (on
    // the frame or the background, it still orbits), and the keys, swatches
    // and clipboard act on them, the board holding the slide being edited.
    const editingBoard = () => $('board-edit').checked && !busy;
    /** The board cell (r, k) under a point on the canvas, if any. */
    function cellAt(clientX, clientY) {
        const box = canvas.getBoundingClientRect();
        const [px, py] = [clientX - box.left, clientY - box.top];
        const m = new THREE.Matrix4().compose(board.root.position, new THREE.Quaternion().setFromEuler(board.root.rotation), board.root.scale);
        const screen = (x, y) => {
            const v = new THREE.Vector3(x, y, 0).applyMatrix4(m).project(camera);
            return [((v.x + 1) / 2) * box.width, ((1 - v.y) / 2) * box.height];
        };
        // Inside a cell's quad as the camera sees it (its corners in turn).
        const inside = (q) => {
            let sign = 0;
            for (let i = 0; i < 4; i++) {
                const [[ax, ay], [bx, by]] = [q[i], q[(i + 1) % 4]];
                const cross = (bx - ax) * (py - ay) - (by - ay) * (px - ax);
                if (cross !== 0) {
                    if (sign && Math.sign(cross) !== sign) return false;
                    sign = Math.sign(cross);
                }
            }
            return true;
        };
        const [w, h] = [PITCH_X / 2, PITCH_Y / 2];
        for (const [i, cell] of board.cells.entries()) {
            const q = [screen(cell.cx - w, cell.cy + h), screen(cell.cx + w, cell.cy + h), screen(cell.cx + w, cell.cy - h), screen(cell.cx - w, cell.cy - h)];
            if (inside(q)) return [Math.floor(i / board.cols), i % board.cols];
        }
        return null;
    }
    // The highlights on the board: the selection, the cursor, the hover.
    const marks = new THREE.Group();
    const markMaterials = {
        sel: new THREE.MeshBasicMaterial({ color: 0x58a6ff, transparent: true, opacity: 0.32, depthWrite: false, depthTest: false }),
        at: new THREE.MeshBasicMaterial({ color: 0x58a6ff, transparent: true, opacity: 0.9, depthWrite: false, depthTest: false }),
        hover: new THREE.MeshBasicMaterial({ color: 0xffffff, transparent: true, opacity: 0.14, depthWrite: false, depthTest: false }),
    };
    const markGeometry = new THREE.PlaneGeometry(CELL_W, CELL_H);
    const barGeometry = { across: new THREE.PlaneGeometry(CELL_W + 0.04, 0.035), down: new THREE.PlaneGeometry(0.035, CELL_H + 0.04) };
    let hovered = null;
    /** The highlights redrawn for the editor's state (none outside the Board tab). */
    function drawMarks() {
        if (!board) return;
        if (marks.parent !== board.root) board.root.add(marks);
        marks.clear();
        if (!$('board-edit').checked) return;
        const at = (r, k, z) => {
            const cell = board.cells[r * board.cols + k];
            return cell ? [cell.cx, cell.cy, z] : null;
        };
        // On the flaps' face, drawn over whatever is in front.
        const Z = 0.02;
        for (const [r, k] of ed.sel ? selected() : []) {
            const p = at(r, k, Z);
            if (!p) continue;
            const m = new THREE.Mesh(markGeometry, markMaterials.sel);
            m.position.set(...p);
            marks.add(m);
        }
        if (hovered && !(ed.sel?.has(cellKey(...hovered)))) {
            const p = at(...hovered, Z);
            if (p) {
                const m = new THREE.Mesh(markGeometry, markMaterials.hover);
                m.position.set(...p);
                marks.add(m);
            }
        }
        // The cursor: a frame round its cell.
        const p = at(ed.row, ed.col, Z + 0.001);
        if (p) {
            for (const [g, dx, dy] of [['across', 0, CELL_H / 2 + 0.02], ['across', 0, -CELL_H / 2 - 0.02], ['down', CELL_W / 2 + 0.02, 0], ['down', -CELL_W / 2 - 0.02, 0]]) {
                const m = new THREE.Mesh(barGeometry[g], markMaterials.at);
                m.position.set(p[0] + dx, p[1] + dy, p[2]);
                marks.add(m);
            }
        }
    }
    // Pointer events on the stage, caught before the orbit controls see them.
    const stage = canvas.parentElement;
    let boardDrag = false;
    stage.addEventListener('pointerdown', (e) => {
        if (!editingBoard() || e.button !== 0) return;
        const hit = cellAt(e.clientX, e.clientY);
        if (!hit) return;
        e.stopPropagation();
        e.preventDefault();
        boardDrag = true;
        pressCell(...hit, e);
    }, true);
    window.addEventListener('pointermove', (e) => {
        if (!editingBoard()) return;
        const hit = e.target === canvas || boardDrag ? cellAt(e.clientX, e.clientY) : null;
        if (boardDrag && hit) dragToCell(...hit);
        if (String(hit) !== String(hovered)) {
            hovered = hit;
            canvas.style.cursor = hit ? 'cell' : '';
            drawMarks();
        }
    });
    window.addEventListener('pointerup', () => {
        boardDrag = false;
        ed.dragging = false;
    });

    const put = (c) => {
        const rows = ed.pages[ed.page];
        const row = [...rows[ed.row]];
        row[ed.col] = c;
        rows[ed.row] = row.join('');
    };
    const move = (dr, dc) => {
        const { rows, cols } = board.shape;
        let [r, c] = [ed.row, ed.col + dc];
        if (c >= cols) [r, c] = [r + 1, 0];
        if (c < 0) [r, c] = [r - 1, cols - 1];
        r += dr;
        [ed.row, ed.col] = [Math.max(0, Math.min(rows - 1, r)), Math.max(0, Math.min(cols - 1, c))];
    };
    const turnPage = (d) => {
        ed.page = (ed.page + d + ed.pages.length) % ed.pages.length;
        slides.at = slideOf(ed.page);
        textEl.value = slides.list[slides.at];
        drawSlides();
        board.showPage(ed.page, (performance.now() - t0) / 1000);
        drawEditor();
    };
    gridEl.addEventListener('keydown', (e) => {
        // Cmd/Ctrl+Z undoes, Shift+Cmd/Ctrl+Z (or Ctrl+Y) redoes.
        if ((e.ctrlKey || e.metaKey) && (e.key.toLowerCase() === 'z' || e.key.toLowerCase() === 'y')) {
            e.preventDefault();
            if (e.key.toLowerCase() === 'y' || e.shiftKey) restore(history.ahead, history.back);
            else restore(history.back, history.ahead);
            return;
        }
        // Cmd/Ctrl+A: every cell of the page.
        if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'a') {
            e.preventDefault();
            ed.sel = rect([0, 0], [board.shape.rows - 1, board.shape.cols - 1]);
            drawEditor();
            return;
        }
        if (e.ctrlKey || e.metaKey || e.altKey) return;
        const keys = { ArrowLeft: [0, -1], ArrowRight: [0, 1], ArrowUp: [-1, 0], ArrowDown: [1, 0] };
        let edited = false;
        // Shift+arrows grow a rectangle from the anchor; plain arrows move
        // the cursor and let the selection go.
        if (keys[e.key] && e.shiftKey) {
            if (!ed.sel) ed.anchor = [ed.row, ed.col];
            move(...keys[e.key]);
            ed.sel = rect(ed.anchor, [ed.row, ed.col]);
        } else if (keys[e.key]) {
            ed.sel = null;
            move(...keys[e.key]);
            ed.anchor = [ed.row, ed.col];
        }
        else if (e.key === 'Enter') [ed.row, ed.col] = [Math.min(board.shape.rows - 1, ed.row + 1), 0];
        else if (e.key === 'Home') ed.col = 0;
        else if (e.key === 'End') ed.col = board.shape.cols - 1;
        else if (e.key === 'Tab') return turnPage(e.shiftKey ? -1 : 1), e.preventDefault();
        else if ((e.key === 'Backspace' || e.key === 'Delete') && ed.sel) { fill(() => ' '); ed.sel = null; edited = true; }
        else if (e.key === 'Backspace') { move(0, -1); put(' '); edited = true; }
        else if (e.key === 'Delete') { put(' '); edited = true; }
        else if (e.key === 'Escape') ed.sel = null;
        else if (EMOJI.test(e.key)) {
            EMOJI.lastIndex = 0;
            // (placeEmoji saves and redraws.)
            placeEmoji(e.key);
            return e.preventDefault();
        } else if (e.key.length === 1) {
            const c = inked(drumChar(e.key), inkLook(ed.ink, ed.paper));
            if (ed.sel) fill(() => c);
            else { put(c); move(0, 1); }
            edited = true;
        }
        else return;
        e.preventDefault();
        if (edited) saveEditor();
        drawEditor();
    });
    for (const [i, [name, rgb]] of TILES.entries()) {
        const b = document.createElement('button');
        b.type = 'button';
        b.className = 'swatch';
        b.title = `a ${name} flap`;
        b.style.background = `rgb(${rgb.join(',')})`;
        b.addEventListener('click', () => {
            // A selection fills; the cursor's cell takes it and moves on.
            const many = !!ed.sel;
            fill(() => String.fromCharCode(0xe000 + i));
            if (!many) move(0, 1);
            saveEditor();
            drawEditor();
            gridEl.focus();
        });
        $('ed-swatches').append(b);
    }
    // Inks: the one typing uses, and a click repaints the letter at the cursor.
    for (let k = 0; k <= INKS.length; k++) {
        const b = document.createElement('button');
        b.type = 'button';
        b.className = 'swatch ink';
        b.title = `type in ${k ? INKS[k - 1][0] : "the style's own ink"}; Shift-click repaints the letter at the cursor`;
        b.textContent = 'A';
        b.style.color = k ? `rgb(${INKS[k - 1][1].join(',')})` : 'inherit';
        b.addEventListener('click', (e) => {
            ed.ink = k;
            for (const o of document.querySelectorAll('#ed-inks .swatch')) o.classList.toggle('on', o === b);
            if (e.shiftKey || ed.sel) {
                // Repaint the letters selected (or at the cursor), keeping
                // their backgrounds.
                fill((c) => restyle(c, k, null));
                saveEditor();
            }
            drawEditor();
            gridEl.focus();
        });
        if (!k) b.classList.add('on');
        $('ed-inks').append(b);
    }
    /**
     * `c` with its ink and/or background changed (null keeps one); letters
     * take both, a blank only a background.
     */
    const restyle = (c, ink, paper) => {
        const emoji = emojiOf(c);
        if (emoji) return emojiChar(emoji.e, paper ?? emoji.paper);
        const g = glyphOf(c);
        if (g >= GLYPHS) return c;
        const k = inkOf(c);
        const plain = CHARSET[g];
        return inked(plain, inkLook(ink ?? inkPart(k), paper ?? paperPart(k)));
    };
    // Backgrounds: the flap a letter is printed on, as the inks are chosen;
    // with cells selected (or Shift), a click repaints them, blanks too.
    for (let k = 0; k <= INKS.length; k++) {
        const b = document.createElement('button');
        b.type = 'button';
        b.className = 'swatch paper';
        b.title = `type on ${k ? INKS[k - 1][0] : "the style's own flaps"}; with cells selected, or Shift-click, repaints them`;
        b.textContent = 'A';
        if (k) b.style.background = `rgb(${INKS[k - 1][1].join(',')})`;
        b.addEventListener('click', (e) => {
            ed.paper = k;
            for (const o of document.querySelectorAll('#ed-papers .swatch')) o.classList.toggle('on', o === b);
            if (e.shiftKey || ed.sel) {
                fill((c) => restyle(c, null, k));
                saveEditor();
            }
            drawEditor();
            gridEl.focus();
        });
        if (!k) b.classList.add('on');
        $('ed-papers').append(b);
    }
    /**
     * Emoji into the board: every one in `text` at the cursor, moving on,
     * or the first into every selected cell; on the background chosen.
     */
    function placeEmoji(text) {
        const found = text.match(EMOJI) ?? [];
        if (!found.length) return false;
        if (ed.sel) fill(() => emojiChar(found[0], ed.paper));
        else for (const e of found) { put(emojiChar(e, ed.paper)); move(0, 1); }
        saveEditor();
        drawEditor();
        return true;
    }
    const COMMON_EMOJI = ['😀', '😍', '😎', '🥳', '🎉', '❤️', '👍', '🔥', '⭐', '✅', '❌', '⚠️', '✈️', '🚀', '🚆', '☕', '🍕', '🌍', '☀️', '🌧️', '❄️', '🎄', '🎂', '💡', '🧠'];
    for (const emoji of COMMON_EMOJI) {
        const b = document.createElement('button');
        b.type = 'button';
        b.className = 'swatch emoji';
        b.textContent = emoji;
        b.title = `${emoji}: at the cursor, or into every selected cell`;
        b.addEventListener('click', () => {
            placeEmoji(emoji);
            gridEl.focus();
        });
        $('ed-emojis').append(b);
    }
    // Any other emoji: typed, pasted or from the system's picker
    // (Ctrl+Cmd+Space on a Mac, Win+. on Windows) into the box.
    $('ed-emoji-in').addEventListener('input', () => {
        if (placeEmoji($('ed-emoji-in').value)) $('ed-emoji-in').value = '';
    });
    // Pasting into the grid: letters and emoji in order from the cursor, or
    // the first into every selected cell.
    // ---- the clipboard: copy, cut and paste a block of cells ----------
    /** The selected block (the cursor's cell alone without one), unselected cells blank. */
    const block = () => {
        const cells = selected();
        const [r0, r1] = [Math.min(...cells.map(([r]) => r)), Math.max(...cells.map(([r]) => r))];
        const [c0, c1] = [Math.min(...cells.map(([, c]) => c)), Math.max(...cells.map(([, c]) => c))];
        const chosen = new Set(cells.map(([r, c]) => cellKey(r, c)));
        const rows = ed.pages[ed.page];
        return Array.from({ length: r1 - r0 + 1 }, (_, i) => Array.from({ length: c1 - c0 + 1 },
            (_, j) => (chosen.has(cellKey(r0 + i, c0 + j)) ? [...rows[r0 + i]][c0 + j] ?? ' ' : ' ')));
    };
    // The last block copied, cell for cell: pasting its text back puts the
    // very same cells (looks, emoji, pictures) where the cursor is.
    let clip = null;
    const editing = () => document.activeElement === gridEl;
    const copyBlock = (e) => {
        const cells = block();
        // As text, in the board's markup, so it pastes into the text box too.
        const text = cells.map((row) => tileNames(row.join('').trimEnd())).join('\n');
        clip = { text, cells };
        e.clipboardData.setData('text/plain', text);
        e.preventDefault();
    };
    document.addEventListener('copy', (e) => { if (editing()) copyBlock(e); });
    document.addEventListener('cut', (e) => {
        if (!editing()) return;
        copyBlock(e);
        fill(() => ' ');
        saveEditor();
        drawEditor();
    });
    /** A line of text (markup and all) as the board's characters, in the chosen look. */
    const boardChars = (line) => {
        const look = inkLook(ed.ink, ed.paper);
        return [...colourTiles(applyInk(emojify(line)))].map(drumChar).map((c) => {
            const emoji = emojiOf(c);
            if (emoji) return emoji.paper || !ed.paper ? c : emojiChar(emoji.e, ed.paper);
            return inkOf(c) || !look ? c : inked(c, look);
        });
    };
    document.addEventListener('paste', (e) => {
        if (!editing()) return;
        const text = e.clipboardData?.getData('text') ?? '';
        if (!text) return;
        e.preventDefault();
        const cells = clip && text === clip.text ? clip.cells : text.replace(/\r\n?/g, '\n').split('\n').map(boardChars);
        const { rows, cols } = board.shape;
        if (ed.sel && cells.length === 1 && cells[0].length === 1) {
            // One character: into every selected cell.
            fill(() => cells[0][0]);
        } else {
            // A block: from the cursor, row under row, cut off at the edges.
            const page = ed.pages[ed.page];
            cells.forEach((line, i) => {
                const r = ed.row + i;
                if (r >= rows) return;
                const row = [...page[r]];
                line.forEach((c, j) => { if (ed.col + j < cols) row[ed.col + j] = c; });
                page[r] = row.join('');
            });
            ed.sel = rect([ed.row, ed.col], [Math.min(rows - 1, ed.row + cells.length - 1), Math.min(cols - 1, ed.col + Math.max(...cells.map((l) => l.length)) - 1)]);
        }
        saveEditor();
        drawEditor();
    });

    // ---- undo: the slides as they were before each edit -----------------
    const history = { back: [], ahead: [] };
    const restore = (from, to) => {
        const state = from.pop();
        if (!state) return;
        to.push({ list: [...slides.list], at: slides.at });
        [slides.list, slides.at] = [state.list, state.at];
        textEl.value = slides.list[slides.at];
        drawSlides();
        save({ text: fullText() });
        board.setSource([...slides.list]);
        refreshInks();
        loadEditor();
        board.showPage(Math.min(ed.page, board.pages.length - 1), (performance.now() - t0) / 1000);
        drawEditor();
    };
    // ---- arranging, as a rich text editor does ---------------------------
    /** The rows the selection touches, or the cursor's. */
    const selectedRows = () => [...new Set(selected().map(([r]) => r))].sort((a, b) => a - b);
    /** Row r's content (first to last cell not plainly blank) moved left, to the centre or right. */
    const alignRow = (r, how) => {
        const page = ed.pages[ed.page];
        const cells = [...page[r]];
        const used = cells.map((c) => c !== ' ');
        const first = used.indexOf(true);
        if (first < 0) return;
        const last = used.lastIndexOf(true);
        const content = cells.slice(first, last + 1);
        const room = cells.length - content.length;
        const at = how === 'left' ? 0 : how === 'right' ? room : Math.floor(room / 2);
        page[r] = [...Array(at).fill(' '), ...content, ...Array(room - at).fill(' ')].join('');
    };
    for (const b of document.querySelectorAll('.ed-format [data-align]')) {
        b.addEventListener('click', () => {
            for (const r of selectedRows()) alignRow(r, b.dataset.align);
            saveEditor();
            drawEditor();
            gridEl.focus({ preventScroll: true });
        });
    }
    for (const b of document.querySelectorAll('.ed-format [data-valign]')) {
        b.addEventListener('click', () => {
            // The block from the first row with anything on it to the last.
            const page = ed.pages[ed.page];
            const used = page.map((row) => /[^ ]/.test(row));
            const first = used.indexOf(true);
            if (first >= 0) {
                const last = used.lastIndexOf(true);
                const block = page.slice(first, last + 1);
                const room = page.length - block.length;
                const at = { top: 0, bottom: room, middle: Math.floor(room / 2) }[b.dataset.valign];
                const blank = ' '.repeat(board.shape.cols);
                ed.pages[ed.page] = [...Array(at).fill(blank), ...block, ...Array(room - at).fill(blank)];
                ed.row = Math.min(page.length - 1, Math.max(0, ed.row - first + at));
                ed.sel = null;
            }
            saveEditor();
            drawEditor();
            gridEl.focus({ preventScroll: true });
        });
    }
    $('ed-unstyle').addEventListener('click', () => {
        fill((c) => {
            const emoji = emojiOf(c);
            if (emoji) return emojiChar(emoji.e, 0);
            const g = glyphOf(c);
            return g < GLYPHS ? CHARSET[g] : c;
        });
        saveEditor();
        drawEditor();
        gridEl.focus({ preventScroll: true });
    });
    $('ed-blank').addEventListener('click', () => {
        fill(() => ' ');
        saveEditor();
        drawEditor();
        gridEl.focus({ preventScroll: true });
    });
    $('ed-clear').addEventListener('click', () => {
        const { rows, cols } = board.shape;
        ed.pages[ed.page] = Array(rows).fill(' '.repeat(cols));
        saveEditor();
        drawEditor();
    });
    /**
     * Picture j out of the board: a page that was only it goes, a cell that
     * showed it turns blank, and the later pictures move down a number.
     */
    const removePicture = (j) => {
        pictures.splice(j, 1);
        const token = /\{i(?:mage)?(?::(\d+))?\}/gi;
        const renumber = (_, n) => {
            const k = Math.max(1, Number(n || 1)) - 1;
            if (k === j) return ' ';
            const m = k > j ? k - 1 : k;
            return m ? `{i:${m + 1}}` : '{i}';
        };
        setFullText(joinPages(paragraphs(fullText())
            .filter((p) => {
                const whole = /^\{i(?:mage)?(?::(\d+))?\}$/i.exec(p.trim());
                return !whole || Math.max(1, Number(whole[1] || 1)) - 1 !== j;
            })
            .map((p) => p.replace(token, renumber))));
        pictureSwatches();
        save({ text: fullText() });
        show();
        setStatus(`picture ${j + 1} removed`);
    };
    /** A swatch for each picture added, filling the selection with it; and a chip in the toolbar to remove it. */
    const pictureSwatches = () => {
        $('picture-chips').replaceChildren(...pictures.map((p, j) => {
            const chip = document.createElement('span');
            chip.className = 'chip';
            const c = document.createElement('canvas');
            [c.width, c.height] = [36, 24];
            const k = Math.max(36 / p.width, 24 / p.height);
            c.getContext('2d').drawImage(p, (36 - p.width * k) / 2, (24 - p.height * k) / 2, p.width * k, p.height * k);
            c.title = j ? `{i:${j + 1}}` : '{i}';
            const x = document.createElement('button');
            x.type = 'button';
            x.textContent = '×';
            x.title = `remove picture ${j + 1}`;
            x.addEventListener('click', () => removePicture(j));
            chip.append(c, x);
            return chip;
        }));
        $('ed-pictures').replaceChildren(...pictures.map((p, j) => {
            const b = document.createElement('button');
            b.type = 'button';
            b.className = 'swatch picture';
            b.title = `picture ${j + 1}: fills the selected cells, and fits itself to them`;
            const c = document.createElement('canvas');
            [c.width, c.height] = [36, 24];
            const ctx = c.getContext('2d');
            const k = Math.max(36 / p.width, 24 / p.height);
            ctx.drawImage(p, (36 - p.width * k) / 2, (24 - p.height * k) / 2, p.width * k, p.height * k);
            b.append(c);
            b.addEventListener('click', () => {
                fill(() => pictureChar(j));
                saveEditor();
                drawEditor();
                gridEl.focus();
            });
            return b;
        }));
        $('ed-pictures-label').hidden = !pictures.length;
    };
    const showTab = (boardTab) => {
        $('tab-text').classList.toggle('on', !boardTab);
        $('tab-board').classList.toggle('on', boardTab);
        textEl.hidden = boardTab;
        $('text-help').hidden = boardTab;
        // The board's tools want the room.
        textEl.closest('.text').classList.toggle('wide', boardTab);
        if (!boardTab) drawMarks();
        $('editor').hidden = !boardTab;
        if (boardTab) {
            // What was typed is on the board before the cells are read.
            syncText();
            pictureSwatches();
            loadEditor();
            drawEditor();
            gridEl.focus();
        }
    };
    /** A new atlas when the text's inks are no longer the ones it has sets for. */
    /** A new atlas when the text's inks, or where its pictures go, have changed. */
    function refreshInks() {
        // (Emoji are placed as pictures are, with or without pictures added.)
        const regions = JSON.stringify(regionsNow());
        if (String(inksUsed(board.pages)) !== String(atlasInks) || regions !== cutRegions) retexture();
    }
    /**
     * The text box's pages onto the board, if they differ from what it
     * shows, without rebuilding it: the page the cursor is in flips up.
     */
    function syncText() {
        if (!board || busy) return;
        if (JSON.stringify(slides.list) !== JSON.stringify(board.source)) {
            board.setSource([...slides.list]);
            refreshInks();
            if (!secondsTouched) secondsEl.value = clipLength().toFixed(1);
        }
        board.showPage(Math.min(pageOf(slides.at), board.pages.length - 1), (performance.now() - t0) / 1000);
    }
    // Typing goes into the current slide (a `---` typed in it starts the
    // next), and flips the board by itself once the typing pauses.
    let typing = 0;
    textEl.addEventListener('input', () => {
        const parts = textEl.value.split(/\r?\n/);
        const cut = parts.findIndex((l) => PAGE_BREAK.test(l));
        if (cut >= 0) {
            const before = parts.slice(0, cut).join('\n').replace(/\n+$/, '');
            const after = parts.slice(cut + 1).join('\n').replace(/^\n+/, '');
            slides.list.splice(slides.at, 1, before, after);
            slides.at += 1;
            textEl.value = after;
            textEl.setSelectionRange(0, 0);
        } else {
            slides.list[slides.at] = textEl.value;
        }
        drawSlides();
        save({ text: fullText() });
        clearTimeout(typing);
        typing = setTimeout(syncText, 700);
    });
    /** Slide i up: in the text box, the editor and on the board. */
    function goSlide(i) {
        slides.at = Math.min(Math.max(0, i), slides.list.length - 1);
        textEl.value = slides.list[slides.at];
        drawSlides();
        save({ text: fullText() });
        clearTimeout(typing);
        syncText();
        if (!$('editor').hidden) {
            loadEditor();
            drawEditor();
        }
    }
    // The strip's own buttons: a new slide chained after this one, a copy
    // of it, moving it, and removing it.
    $('slide-add').addEventListener('click', () => {
        slides.list.splice(slides.at + 1, 0, '');
        goSlide(slides.at + 1);
        ($('editor').hidden ? textEl : gridEl).focus();
    });
    $('slide-copy').addEventListener('click', () => {
        slides.list.splice(slides.at + 1, 0, slides.list[slides.at]);
        goSlide(slides.at + 1);
    });
    for (const [id, d] of [['slide-left', -1], ['slide-right', 1]]) {
        $(id).addEventListener('click', () => {
            const j = slides.at + d;
            if (j < 0 || j >= slides.list.length) return;
            [slides.list[slides.at], slides.list[j]] = [slides.list[j], slides.list[slides.at]];
            goSlide(j);
        });
    }
    $('slide-del').addEventListener('click', () => {
        if (slides.list.length < 2) return;
        slides.list.splice(slides.at, 1);
        goSlide(Math.min(slides.at, slides.list.length - 1));
    });
    // Alt+← / Alt+→ step through the slides from anywhere in the panel.
    document.addEventListener('keydown', (e) => {
        if (!e.altKey || (e.key !== 'ArrowLeft' && e.key !== 'ArrowRight')) return;
        e.preventDefault();
        goSlide(slides.at + (e.key === 'ArrowLeft' ? -1 : 1));
    });
    // The board's size, timing and alignment apply as they change: the
    // board is rebuilt a moment after the last step of a spinner or key.
    let resizing = 0;
    for (const id of ['rows', 'cols', 'hold', 'align', 'valign']) {
        $(id).addEventListener(id === 'align' || id === 'valign' ? 'change' : 'input', () => {
            clearTimeout(resizing);
            resizing = setTimeout(() => {
                if (busy || !(Number($('rows').value) >= 1 && Number($('cols').value) >= 1)) return;
                guarded(async () => {
                    show();
                    // Back on the slide being designed, not the first.
                    board.showPage(Math.min(pageOf(slides.at), board.pages.length - 1), (performance.now() - t0) / 1000);
                    if (!$('editor').hidden) {
                        loadEditor();
                        drawEditor();
                    }
                });
            }, 350);
        });
    }
    // The switch: the 3D board as the editor, the panel keeping its tools.
    const boardEdit = () => {
        const on = $('board-edit').checked;
        textEl.closest('.text').classList.toggle('board-edit', on);
        // (Turned on from the saved settings before the board is built:
        // it takes effect once it is, below.)
        if (!board) return;
        showTab(on);
        if (on) {
            gridEl.focus({ preventScroll: true });
            setStatus('editing on the board: point at a flap and type; drag, Shift or Cmd/Ctrl-click to select');
        }
        drawMarks();
    };
    $('board-edit').addEventListener('change', boardEdit);
    if ($('board-edit').checked) boardEdit();
    $('tab-text').addEventListener('click', () => showTab(false));
    $('tab-board').addEventListener('click', () => showTab(true));

    // ?feed=URL: pages from a text file (`---` lines between them, as in the
    // box), fetched now and every ?every= seconds (60), and sent from the
    // next page on without starting the board over.
    const feed = params.get('feed');
    if (feed) {
        let last = null;
        const pull = async () => {
            try {
                const r = await fetch(feed, { cache: 'no-store' });
                if (!r.ok) throw new Error(`HTTP ${r.status}`);
                const text = await r.text();
                if (text !== last) {
                    last = text;
                    setFullText(text);
                    // Before the first show the slides are all the board reads.
                    if (!board) return;
                    board.setSource([...slides.list]);
                    refreshInks();
                    setStatus(`feed: ${board.pages.length} page${board.pages.length === 1 ? '' : 's'}`);
                }
            } catch (e) {
                setStatus(`feed: ${e.message}`);
            }
        };
        await pull();
        setInterval(pull, Math.max(5, Number(params.get('every')) || 60) * 1000);
    }

    // The first show fits the camera, forgetting the kept view; put it back.
    const view = saved.view;
    show();
    if (view && !params.has('test')) {
        camera.position.fromArray(view.position);
        controls.target.fromArray(view.target);
        controls.update();
        save({ view });
    }
    beacon({ step: 'board', cells: board.cells.length, ms: ms() });
    // Editing on the board, if it was left on.
    if ($('board-edit').checked) boardEdit();
    let frames = 0;
    let last = 0;
    const stats = { n: 0, sum: 0, max: 0, cpu: 0, flipping: 0 };
    function tick(now) {
        if (!busy) {
            const c0 = performance.now();
            // Editing on the board: the slide being edited stays up.
            if ($('board-edit').checked) board.nextPageAt = Math.max(board.nextPageAt, (now - t0) / 1000 + 1);
            board.update((now - t0) / 1000);
            playClicks((now - t0) / 1000);
            drawGrain(now);
            controls.update();
            renderer.setRenderTarget(null);
            renderer.render(scene, camera);
            frames += 1;
            if (frames === 1) beacon({ step: 'frame', ms: ms() });
            if (last) {
                const dt = now - last;
                stats.n += 1;
                stats.sum += dt;
                stats.max = Math.max(stats.max, dt);
                stats.cpu += performance.now() - c0;
                stats.flipping = Math.max(stats.flipping, board.cells.filter((c) => c.stepping).length);
            }
            last = now;
        }
        requestAnimationFrame(tick);
    }
    requestAnimationFrame(tick);
    if (params.get('beacon') === '1') {
        setInterval(() => {
            if (!stats.n) return;
            beacon({
                frames, fps: (1000 * stats.n / stats.sum).toFixed(1), worst: stats.max.toFixed(1),
                cpu: (stats.cpu / stats.n).toFixed(2), flipping: stats.flipping,
            });
            Object.assign(stats, { n: 0, sum: 0, max: 0, cpu: 0, flipping: 0 });
        }, 2000);
    }

    if (params.get('beacon') === '1' && params.get('test') === '1') {
        // Settle the first page, then report it, and a clip if asked.
        busy = true;
        board.reset();
        let t = FIRST_PAGE_AT;
        board.update(t);
        while (!board.settled() && t < FIRST_PAGE_AT + board.hold) board.update((t += 1 / 60));
        const { blob, w, h } = await pngBytes(1280);
        await beaconFile('flipboard.png', blob);
        beacon({ png: `${w}x${h}`, settled: t.toFixed(2), pages: board.pages.length, export: canExport });
        const format = params.get('export');
        if (format === 'usdz') {
            const started = performance.now();
            const { bytes, halves } = await usdzBytes(Number(params.get('seconds')) || 2);
            await beaconFile('flipboard.usdz', bytes);
            beacon({ clip: 'usdz', bytes: bytes.length, halves, ms: Math.round(performance.now() - started) });
        } else if (format) {
            const clip = await animation(format, Number(params.get('seconds')) || 2);
            await beaconFile(`flipboard.${format}`, clip.bytes);
            const { bytes, ...timing } = clip;
            beacon({
                clip: format, bytes: bytes.length, ...timing,
                heapMB: performance.memory ? (performance.memory.usedJSHeapSize / 1e6).toFixed(0) : '?',
            });
        }
        busy = false;
        board.reset();
        t0 = performance.now();
        beacon({ done: 1 });
    }
}

main().catch(fail);
