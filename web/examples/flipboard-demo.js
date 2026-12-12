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
// The same module instance the shim initialises; the streaming writers are
// only there in builds with the encoders, so they are looked up, not imported.
import * as wasm from '/web/pkg/threers.js';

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
const CHARSET = ' ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789.:-/\'>,!?&+()#%=*"<@$';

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

const TEX_W = 96;
const TEX_H = 144;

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

/** A deterministic hash of three integers to [0, 1); the same as the native example's. */
function hash(x, y, s) {
    let h = Math.imul(x, 0x8da6b343) ^ Math.imul(y, 0xd8163841) ^ Math.imul(s, 0xcb1ab31f);
    h ^= h >>> 16;
    h = Math.imul(h, 0x7feb352d);
    h ^= h >>> 15;
    h = Math.imul(h, 0x846ca68b);
    h ^= h >>> 16;
    return (h >>> 0) / 4294967296;
}

/**
 * One texel of a flap half as a printed plastic card: grain, slightly worn
 * ink, a curved card darkening towards its rims and sides, the shadow the
 * other half casts at the slit, and rounded corners that show the frame's
 * shadowed slot behind. `x`, `y` are in the glyph (y down, 0–TEX_H), `seed`
 * picks the tile's own grain. Returns sRGB 0–255 through `out`.
 */
function flapTexel(style, cover, x, y, seed, out) {
    const half = y < HALF_H ? 0 : 1;
    const ly = y - half * HALF_H + 0.5;
    const fx = x + 0.5;
    const wear = 1 - 0.18 * hash(x >> 1, y >> 1, seed + 2000) ** 2;
    const c = cover * wear;
    const rim = 1 - 0.25 * (Math.abs((y + 0.5) / TEX_H - 0.5) * 2) ** 4;
    const side = 1 - 0.1 * (Math.abs(fx / TEX_W - 0.5) * 2) ** 8;
    const toSlit = half === 0 ? HALF_H - ly : ly;
    const slit = 1 - (half === 0 ? 0.18 : 0.4) * Math.exp(-toSlit / 3);
    const grain = 1 + 0.06 * (hash(x, y, seed) - 0.5) + 0.03 * (hash(0, y, seed + 1000) - 0.5);
    const shade = rim * side * slit * grain;
    // Corners: round at the flap's outer edge, barely at the slit.
    const nearTop = ly < HALF_H / 2;
    const r = nearTop === (half === 0) ? 7 : 3;
    const rx = r - Math.min(fx, TEX_W - fx);
    const ry = r - Math.min(ly, HALF_H - ly);
    const inside = rx > 0 && ry > 0 ? Math.min(1, Math.max(0, r - Math.hypot(rx, ry) + 0.5)) : 1;
    const frame = [(style.frame >> 16) & 255, (style.frame >> 8) & 255, style.frame & 255];
    for (let k = 0; k < 3; k++) {
        const card = (style.flap[k] + (style.ink[k] - style.flap[k]) * c) * shade;
        out[k] = Math.min(255, card * inside + frame[k] * 0.45 * (1 - inside));
    }
}

/**
 * A glyph as rounded strokes: every lit dot a disc, joined to its lit
 * neighbours by capsules, diagonals only where no corner dot already turns
 * it. Ink coverage per texel, 0–1, top row first.
 */
function glyphCoverage(rows) {
    const lit = (c, r) => c >= 0 && c < 5 && r >= 0 && r < 7 && ((rows[r] >> (4 - c)) & 1) === 1;
    const spacing = 13;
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
    const radius = 4.2;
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

const COVERAGE_DOTS = FONT.map(glyphCoverage);

/** One half of a glyph: an atlas tile, without its gutter. */
const HALF_H = TEX_H / 2;
/** Texels of repeated edge around each tile, so mipmaps don't bleed. */
const PAD = 4;
const TILE_W = TEX_W + 2 * PAD;
const TILE_H = HALF_H + 2 * PAD;
const ATLAS_COLS = 12;
const ATLAS_W = ATLAS_COLS * TILE_W;
const ATLAS_H = Math.ceil((FONT.length * 2) / ATLAS_COLS) * TILE_H;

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
        if (c === ' ') return new Float32Array(TEX_W * TEX_H);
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

/** Glyph coverage for a font key, or a CSS font string for a loaded file. */
function fontCoverage(font) {
    if (font === 'dots' || !font) return COVERAGE_DOTS;
    return canvasCoverage(FONTS[font] ?? `700 {px}px "${font}", sans-serif`);
}

/**
 * Every glyph half in one texture, in a style's colours, so the board draws
 * with one material: tile `2 * glyph + half`, in rows of ATLAS_COLS, each
 * painted by flapTexel.
 */
function atlasPixels(coverage, theme) {
    const style = STYLES[theme] ?? STYLES.classic;
    const px = new Uint8Array(ATLAS_W * ATLAS_H * 4);
    const rgb = [0, 0, 0];
    coverage.forEach((cover, g) => {
        for (let half = 0; half < 2; half++) {
            const [tx, ty] = atlasTile(2 * g + half);
            for (let y = 0; y < TILE_H; y++) {
                // The gutter repeats the tile's edge.
                const sy = Math.min(HALF_H - 1, Math.max(0, y - PAD)) + half * HALF_H;
                const row = (ty + y) * ATLAS_W;
                for (let x = 0; x < TILE_W; x++) {
                    const sx = Math.min(TEX_W - 1, Math.max(0, x - PAD));
                    flapTexel(style, cover[sy * TEX_W + sx], sx, sy, 2 * g + half, rgb);
                    const o = (row + tx + x) * 4;
                    px[o] = rgb[0];
                    px[o + 1] = rgb[1];
                    px[o + 2] = rgb[2];
                    px[o + 3] = 255;
                }
            }
        }
    });
    return px;
}

/** The atlas as a texture. DataTexture rows run bottom-up, as in three.js. */
function atlasTexture(coverage, theme) {
    const px = atlasPixels(coverage, theme);
    const flipped = new Uint8Array(px.length);
    const row = ATLAS_W * 4;
    for (let y = 0; y < ATLAS_H; y++) flipped.set(px.subarray(y * row, (y + 1) * row), (ATLAS_H - 1 - y) * row);
    return new THREE.DataTexture(flipped, ATLAS_W, ATLAS_H, 'srgb');
}

/** The atlas as PNG bytes, for the USDZ. */
async function atlasPng(coverage, theme) {
    const canvas = new OffscreenCanvas(ATLAS_W, ATLAS_H);
    const pixels = new Uint8ClampedArray(atlasPixels(coverage, theme).buffer);
    canvas.getContext('2d').putImageData(new ImageData(pixels, ATLAS_W, ATLAS_H), 0, 0);
    const blob = await canvas.convertToBlob({ type: 'image/png' });
    return new Uint8Array(await blob.arrayBuffer());
}

function atlasTile(k) {
    return [(k % ATLAS_COLS) * TILE_W, Math.floor(k / ATLAS_COLS) * TILE_H];
}

/** A glyph half's UVs: [u0, u1, vTop, vBottom]. */
function atlasUv(glyph, bottom) {
    const [tx, ty] = atlasTile(2 * glyph + (bottom ? 1 : 0));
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

function flapMaterial(map, look) {
    return new THREE.MeshStandardMaterial({
        map, roughness: look.roughness, metalness: look.metalness, side: THREE.DoubleSide,
    });
}

// ---- text ---------------------------------------------------------------

const TYPOGRAPHIC = { '‘': "'", '’': "'", '`': "'", '“': '"', '”': '"', '–': '-', '—': '-', '…': '.' };

/** What a drum shows for `c`: capitals, plain quotes and dashes, else a blank. */
function drumChar(c) {
    const d = TYPOGRAPHIC[c] ?? c.toUpperCase();
    return d.length === 1 && CHARSET.includes(d) ? d : ' ';
}

/** Blank-line-separated paragraphs, each keeping its own line breaks. */
function paragraphs(text) {
    const pages = [];
    let page = [];
    for (const line of text.split(/\r?\n/)) {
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
        const lines = [];
        for (let raw of page.split(/[\n|]/)) {
            let how = align;
            const mark = raw.match(ALIGN_MARK);
            if (mark) {
                how = { l: 'left', c: 'center', r: 'right' }[mark[1][0].toLowerCase()];
                raw = raw.slice(mark[0].length);
            }
            const hard = [...raw].map(drumChar).join('').trimEnd();
            if (hard.length <= cols) {
                lines.push([hard, how]);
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
        while (lines.length > 1 && lines[lines.length - 1][0] === '') lines.pop();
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
function leaves(cell, step, t, n) {
    const next = (cell.current + 1) % n;
    if (!cell.stepping) {
        return [[cell.current, false, 0], [cell.current, true, 0], [cell.current, false, null], [next, true, null]];
    }
    // Falls under gravity: the angle grows with the square of time, half a
    // turn over one step.
    const p = Math.min(1, Math.max(0, (t - cell.stepAt) / step));
    const angle = Math.PI * p * p;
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
 * @param {Array<[number, number]>} steps  [start time, glyph that falls]
 * @param {number} end  the clip's length: every drum keys it, as SceneKit (so
 *     Keynote) takes an animation's length from its last key, and drums
 *     looping on lengths of their own drift apart
 */
function drumFlaps(steps, first, step, n, end) {
    const mod = (g) => ((g % n) + n) % n;
    const tracks = new Map();
    const base = new Map();
    const track = (f) => {
        if (!tracks.has(f)) {
            tracks.set(f, [[0, -TUCK]]);
            base.set(f, 0);
        }
        return tracks.get(f);
    };
    track(first)[0][1] = 0;
    track(mod(first - 1))[0][1] = Math.PI;
    // To 10 µs, so a step's end and the next one's start — the same moment
    // by different sums — are one key, not two.
    const at = (t) => Math.round(t * 1e5) / 1e5;
    for (const [start, g] of steps) {
        const [s, half, end, past] = [start, start + step / 2, start + step, start + 1.5 * step].map(at);
        const top = mod(g + 1);
        track(top).push([s, base.get(top)]);
        const b = base.get(g);
        // Gravity's π·p², as two straight pieces: too quick to tell apart.
        track(g).push([s, b], [half, b + Math.PI / 4], [end, b + Math.PI]);
        const under = mod(g - 1);
        const u = base.get(under);
        track(under).push(
            [half, u + Math.PI],
            [end, u + Math.PI + TUCK],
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
            return {
                name: `Flap_${f}`,
                front: { ...front, uv: atlasUv(f, false) },
                back: { ...back, uv: atlasUv(mod(f + 1), true) },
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
class Batch {
    constructor(scene, quads, material) {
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
        scene.add(this.mesh);
        // Nothing written yet: every quad is out of date.
        this.keys = new Array(quads).fill('');
    }

    /** Writes the quads that changed: [cx, cy, [glyph, bottom, angle], lift]. */
    write(quads) {
        let changed = false;
        quads.forEach(([cx, cy, [glyph, bottom, angle], lift], i) => {
            const key = `${glyph},${bottom},${angle}`;
            if (key === this.keys[i]) return;
            this.keys[i] = key;
            changed = true;
            // A quad not drawn collapses to a point.
            const { corners, normal } = angle === null
                ? { corners: [[cx, cy, 0], [cx, cy, 0], [cx, cy, 0], [cx, cy, 0]], normal: [0, 0, 1] }
                : quad(cx, cy, bottom, angle, lift);
            corners.forEach((p, k) => {
                this.position.array.set(p, i * 12 + k * 3);
                this.normal.array.set(normal, i * 12 + k * 3);
            });
            const [u0, u1, vt, vb] = atlasUv(glyph, bottom);
            this.uv.array.set([u0, vt, u1, vt, u0, vb, u1, vb], i * 8);
        });
        if (changed) {
            this.position.needsUpdate = true;
            this.normal.needsUpdate = true;
            this.uv.needsUpdate = true;
        }
    }
}

class Board {
    constructor(scene, material, { rows, cols, pages, align, valign, hold, speed, style }) {
        this.rows = rows;
        this.cols = cols;
        this.step = STEP / speed;
        this.pages = layout(pages, rows, cols, align, valign);
        this.hold = hold;
        // How many pages to send before stopping: all of them, once, when
        // exporting, so the last stays up to the clip's end.
        this.limit = Infinity;

        const [w, h] = this.size();
        // Everything hangs off one group, which the board's motion moves.
        this.root = new THREE.Group();
        scene.add(this.root);
        this.motion = { kind: 'none', amount: 1, fit: 0 };
        const housing = new THREE.Mesh(new THREE.BoxGeometry(w, h, 0.3), frameMaterial(style));
        housing.position.set(0, 0, -0.2);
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
        this.flaps = new Batch(this.root, rows * cols * 2, material);
        this.reset();
    }

    set material(m) {
        this.halves.mesh.material = m;
        this.flaps.mesh.material = m;
    }

    /** Every drum back to blank, ready to play from time 0. */
    /**
     * Back to the start. For an export, `once` sends each page a single time,
     * and `fromLast` starts on the last page rather than a blank board, so a
     * player that loops the clip flips straight on to the first.
     */
    reset({ once = false, fromLast = false, fit = 0 } = {}) {
        this.motion.fit = fit;
        const start = this.startGlyphs(fromLast);
        this.cells.forEach((cell, i) => Object.assign(cell, {
            current: start[i], target: start[i], stepAt: 0, stepping: false,
        }));
        this.page = 0;
        this.nextPageAt = FIRST_PAGE_AT;
        this.limit = once ? this.pages.length : Infinity;
        this.draw(0);
    }

    /** Each drum's glyph at the start: blank, or the last page's. */
    startGlyphs(fromLast) {
        const last = this.pages[this.pages.length - 1];
        return this.cells.map((_, i) => {
            if (!fromLast) return 0;
            const c = last[Math.floor(i / this.cols)][i % this.cols] ?? ' ';
            return Math.max(0, CHARSET.indexOf(c));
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
            cell.target = Math.max(0, CHARSET.indexOf(c));
            if (!cell.stepping) cell.stepAt = at + col * 0.035 + row * 0.07;
        });
    }

    settled() {
        return this.cells.every((c) => !c.stepping && c.current === c.target);
    }

    /** Advances every drum to `t`. */
    advance(t) {
        while (t >= this.nextPageAt && this.page < this.limit) {
            this.send(this.pages[this.page % this.pages.length], this.nextPageAt);
            this.page += 1;
            this.nextPageAt += this.hold;
        }
        const n = CHARSET.length;
        for (const cell of this.cells) {
            // Finish whole steps, chaining the next straight on from the
            // last one's end so the rhythm doesn't depend on the frame rate.
            for (;;) {
                if (cell.stepping) {
                    if (t < cell.stepAt + this.step) break;
                    cell.stepping = false;
                    cell.current = (cell.current + 1) % n;
                    cell.stepAt += this.step;
                } else if (cell.current !== cell.target && t >= cell.stepAt) {
                    cell.stepping = true;
                } else {
                    break;
                }
            }
        }
    }

    /** Writes what changed into the two batches. */
    draw(t) {
        const n = CHARSET.length;
        const halves = [];
        const flaps = [];
        for (const cell of this.cells) {
            const [top, bottom, falling, landing] = leaves(cell, this.step, t, n);
            halves.push([cell.cx, cell.cy, top, 0], [cell.cx, cell.cy, bottom, 0]);
            // Flaps sit just proud of the halves they pass over.
            flaps.push([cell.cx, cell.cy, falling, 0.004], [cell.cx, cell.cy, landing, 0.004]);
        }
        this.halves.write(halves);
        this.flaps.write(flaps);
    }

    update(t) {
        this.advance(t);
        this.draw(t);
        const { kind, amount, fit } = this.motion;
        const m = motion(kind, amount, t, fit);
        this.root.position.set(...m.position);
        this.root.rotation.set(...m.rotation);
        this.root.scale.setScalar(m.scale);
    }
}

/**
 * The whole board's motion at `t` seconds: `kind` is 'float' (drifts up and
 * down, rocking a little), 'breathe' (swells towards you and back) or 'sway'
 * (turns side to side); `amount` scales it. With `fit` (a clip's length) each
 * period is stretched so a whole number of them fill the clip, and a looping
 * player never sees it jump. Returns the offset, the turn (XYZ, radians) and
 * the scale. The same as the native example's `motion`.
 */
function motion(kind, amount, t, fit = 0) {
    const wave = (period, phase = 0) => {
        const p = fit > 0 ? fit / Math.max(1, Math.round(fit / period)) : period;
        return amount * Math.sin((2 * Math.PI * t) / p + phase);
    };
    const m = { position: [0, 0, 0], rotation: [0, 0, 0], scale: 1 };
    if (kind === 'float') {
        m.position[1] = 0.12 * wave(4);
        m.rotation = [0.012 * wave(5, 1.3), 0.018 * wave(7, 0.4), 0.006 * wave(6, 2.1)];
    } else if (kind === 'breathe') {
        m.scale = 1 + 0.012 * wave(4.5);
        m.position[2] = 0.1 * wave(4.5);
    } else if (kind === 'sway') {
        m.rotation[1] = 0.07 * wave(6);
        m.rotation[0] = 0.01 * wave(6, Math.PI / 2);
        m.position[0] = 0.04 * wave(6);
    }
    return m;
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

const DEFAULT_TEXT = `DEPARTURES       12:40|
12:45 LISBON      A12
12:55 OSLO        B04
13:05 NAIROBI     C21
13:20 MONTREAL    A07

DEPARTURES       12:41|
13:35 KYOTO       D02
13:50 VALPARAISO  B18
14:10 REYKJAVIK   C09
14:25 ZANZIBAR    A15

|[c]MIND THE GAP|
[c]ALL FLIGHTS ON TIME|
[c]HAVE A GOOD TRIP >>`;

function downloadBlob(blob, name) {
    const a = document.createElement('a');
    a.href = URL.createObjectURL(blob);
    a.download = name;
    a.click();
    setTimeout(() => URL.revokeObjectURL(a.href), 1000);
}

async function main() {
    setStatus('loading wasm…');
    const tStart = performance.now();
    const ms = () => (performance.now() - tStart).toFixed(0);
    beacon({ step: 'start' });
    await initThreers({ module_or_path: '/web/pkg/threers_bg.wasm' });
    const forceGl = params.get('gl') === '1';
    const renderer = await THREE.WebGLRenderer.create(canvas, {
        antialias: true,
        backend: forceGl ? 'webgl2' : 'auto',
    });
    const backend = forceGl || !('gpu' in navigator && navigator.gpu) ? 'WebGL2' : 'WebGPU';
    $('backend').textContent = `wasm · ${backend}`;
    beacon({ step: 'renderer', backend, ms: ms() });
    renderer.setPixelRatio(Math.min(2, window.devicePixelRatio || 1));
    const value = (id) => Number($(id).value);
    for (const id of ['font', 'theme', 'align', 'valign', 'pause', 'motion', 'amount']) if (params.get(id)) $(id).value = params.get(id);
    if (params.get('seamless') === '1') $('seamless').checked = true;
    const look = { theme: $('theme').value, roughness: value('roughness'), metalness: value('metalness') };
    let coverage = fontCoverage($('font').value);
    let material = flapMaterial(atlasTexture(coverage, look.theme), look);
    beacon({ step: 'materials', ms: ms() });

    const textEl = $('text');
    textEl.value = params.get('text') ?? DEFAULT_TEXT;
    const secondsEl = $('seconds');
    let secondsTouched = false;
    secondsEl.addEventListener('input', () => { secondsTouched = true; });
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

    /** The view's backdrop, from the page's light or dark look. */
    const sceneColor = () => getComputedStyle(document.documentElement).getPropertyValue('--scene').trim() || '#16181d';
    const uiEl = $('ui');
    uiEl.value = document.documentElement.dataset.ui;
    const applyUi = () => {
        document.documentElement.dataset.ui = uiEl.value;
        localStorage.setItem('flipboard-ui', uiEl.value);
        if (scene) scene.background = new THREE.Color(sceneColor());
    };
    uiEl.addEventListener('change', applyUi);
    // "System" follows the OS as it changes.
    matchMedia('(prefers-color-scheme: light)').addEventListener('change', () => {
        if (scene) scene.background = new THREE.Color(sceneColor());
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
    }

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
        for (const out of document.querySelectorAll('.toolbar output')) {
            const input = $(out.htmlFor.value);
            const unit = { speed: '×', amount: '×', azimuth: '°', elevation: '°' }[input.id] ?? '';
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
            pages: paragraphs(textEl.value),
            style: look.theme,
        };
        const refit = !board || board.rows !== options.rows || board.cols !== options.cols;
        scene = new THREE.Scene();
        scene.background = new THREE.Color(sceneColor());
        ambient = new THREE.AmbientLight(0xffffff, 0.35);
        key = new THREE.DirectionalLight(0xffffff, 2.2);
        scene.add(ambient, key);
        // A studio room to reflect, without which metal looks black.
        environment ??= new THREE.PMREMGenerator(renderer).fromScene(new THREE.RoomEnvironment(), 0.04).texture;
        scene.environment = environment;
        scene.environmentIntensity = 0.35;
        applyLight();
        board = new Board(scene, material, options);
        board.motion.kind = $('motion').value;
        board.motion.amount = value('amount');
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
        try {
            return await captureSceneFrames(renderer, scene, cam, {
                width: w, height: h, fps, frames, update, renderTarget: target, concurrency: 1,
                // Handed on and dropped, so only one frame is alive at a time.
                ...(consume && { mapFrame: (rgba, i) => { pending = pending.then(() => consume(rgba, i)); return null; } }),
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
        const [w, h] = sizeFor(board, gif ? 640 : streaming ? 1280 : 960);
        const frames = Math.max(1, Math.round(seconds * fps));
        const started = performance.now();
        const sink = !streaming ? null : gif ? gifSink(w, h, fps) : mp4Sink(w, h, fps);
        board.reset({ ...exportStart(), fit: seconds });
        const rgba = await capture(w, h, frames, fps, (i) => {
            board.update(i / fps);
            if (i % fps === 0) setStatus(`rendering ${i + 1}/${frames}`);
        }, sink && ((frame, i) => sink.push(frame, i)));
        const captured = performance.now();
        setStatus(sink ? 'finishing…' : `encoding ${frames} frames…`);
        await new Promise((r) => setTimeout(r, 0));
        const bytes = sink
            ? await sink.finish()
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
        // High profile, level 4.0: up to 1080p at 30.
        return {
            codec: 'avc1.640028', width, height, framerate: fps,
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

    function mp4Sink(w, h, fps) {
        const us = Math.round(1e6 / fps);
        let writer = null;
        let failure = null;
        const encoder = new VideoEncoder({
            output(chunk, meta) {
                try {
                    // The first output carries the avcC the file header needs.
                    if (!writer) writer = new wasm.WebMp4Writer(w, h, 1e6, new Uint8Array(meta.decoderConfig.description));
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
            async finish() {
                await encoder.flush();
                encoder.close();
                if (failure) throw failure;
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
        const sim = Object.assign(Object.create(Board.prototype), {
            rows: board.rows, cols: board.cols, step: board.step, pages: board.pages, hold: board.hold,
            cells: board.cells.map(({ cx, cy }, i) => ({ cx, cy, current: start[i], target: start[i], stepAt: 0, stepping: false })),
            page: 0, nextPageAt: FIRST_PAGE_AT, limit: board.pages.length,
        });
        const n = CHARSET.length;
        // Every step each drum takes: when it starts and the glyph that
        // falls, read off a replay fine enough that no step goes unseen.
        const steps = sim.cells.map(() => []);
        const SCAN = 480;
        const scans = Math.ceil(seconds * SCAN);
        for (let i = 0; i <= scans; i++) {
            sim.advance(i / SCAN);
            sim.cells.forEach((cell, c) => {
                const s = steps[c];
                if (cell.stepping && s[s.length - 1]?.[0] !== cell.stepAt) s.push([cell.stepAt, cell.current]);
            });
            if (i % 2400 === 0) {
                setStatus(`USDZ: playing ${Math.round((100 * i) / scans)}%`);
                await new Promise((r) => setTimeout(r, 0));
            }
        }
        let halves = 0;
        const drums = sim.cells.map((cell, c) => {
            const skin = drumFlaps(steps[c], start[c], sim.step, n, seconds);
            halves += 2 * skin.flaps.length;
            return { name: `Drum_${Math.floor(c / sim.cols)}_${c % sim.cols}`, x: cell.cx, y: cell.cy, ...skin };
        });
        setStatus('USDZ: writing…');
        await new Promise((r) => setTimeout(r, 0));
        const { frame: hex, metalness, roughness } = STYLES[look.theme] ?? STYLES.classic;
        const linear = (v) => (v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4);
        const frame = { color: [16, 8, 0].map((k) => linear(((hex >> k) & 255) / 255)), metalness, roughness };
        // The board's motion as the root's own transform, 20 samples a
        // second, its periods fitted to the clip so the loop closes.
        let sway = null;
        if (board.motion.kind !== 'none') {
            const steps = Math.max(2, Math.round(seconds * 20));
            const q = new THREE.Quaternion();
            const e = new THREE.Euler();
            sway = { times: [], translate: [], orient: [], scale: [] };
            for (let i = 0; i <= steps; i++) {
                const t = (seconds * i) / steps;
                const m = motion(board.motion.kind, board.motion.amount, t, seconds);
                q.setFromEuler(e.set(...m.rotation));
                sway.times.push(t * RATE);
                sway.translate.push(m.position);
                sway.orient.push([q.w, q.x, q.y, q.z]);
                sway.scale.push([m.scale, m.scale, m.scale]);
            }
        }
        const text = usda({ housing: board.size(), rate: RATE, end: seconds * RATE, look, frame, drums, sway });
        const bytes = usdzArchive([
            { name: 'scene.usda', data: new TextEncoder().encode(text) },
            { name: 'textures/atlas.png', data: await atlasPng(coverage, look.theme) },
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
        const { blob, w, h } = await pngBytes(1600);
        downloadBlob(blob, 'flipboard.png');
        setStatus(`saved flipboard.png (${w}×${h})`);
    }));
    $('export').addEventListener('click', () => guarded(async () => {
        const format = $('format').value;
        const seconds = Math.max(0.5, Number(secondsEl.value) || clipLength());
        const clip = await animation(format, seconds);
        const name = `flipboard.${format}`;
        downloadBlob(new Blob([clip.bytes], { type: format === 'gif' ? 'image/gif' : 'video/mp4' }), name);
        const secs = ((clip.captureMs + clip.finishMs) / 1000).toFixed(1);
        setStatus(`saved ${name} (${clip.w}×${clip.h}, ${(clip.bytes.length / 1e6).toFixed(1)} MB, ${secs} s)`);
        // The export replayed the board from the start; carry on from there.
        board.reset();
        t0 = performance.now();
    }));
    $('usdz').addEventListener('click', () => guarded(async () => {
        const seconds = Math.max(0.5, Number(secondsEl.value) || clipLength());
        const started = performance.now();
        const { bytes, halves } = await usdzBytes(seconds);
        downloadBlob(new Blob([bytes], { type: 'model/vnd.usdz+zip' }), 'flipboard.usdz');
        const secs = ((performance.now() - started) / 1000).toFixed(1);
        setStatus(`saved flipboard.usdz (${halves} flap halves, ${(bytes.length / 1e6).toFixed(1)} MB, ${secs} s)`);
    }));
    $('view').addEventListener('click', resetView);
    /** A new atlas, in the theme's colours and the chosen font's shapes. */
    function retexture() {
        const old = material;
        look.theme = $('theme').value;
        material = flapMaterial(atlasTexture(coverage, look.theme), look);
        board.material = material;
        const frame = board.housing.material;
        board.housing.material = frameMaterial(look.theme);
        frame.dispose?.();
        old.map?.dispose?.();
        old.dispose?.();
    }
    $('theme').addEventListener('change', retexture);
    $('font').addEventListener('change', async () => {
        if ($('font').value === 'file') {
            $('fontfile').click();
            return;
        }
        coverage = fontCoverage($('font').value);
        retexture();
    });
    $('fontfile').addEventListener('change', async () => {
        const file = $('fontfile').files[0];
        if (!file) return;
        try {
            // Any font the browser reads: .ttf, .otf, .woff, .woff2.
            const face = new FontFace('FlipboardUpload', await file.arrayBuffer());
            await face.load();
            document.fonts.add(face);
            coverage = fontCoverage('FlipboardUpload');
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
    $('amount').addEventListener('input', () => {
        board.motion.amount = value('amount');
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

    show();
    beacon({ step: 'board', cells: board.cells.length, ms: ms() });
    let frames = 0;
    let last = 0;
    const stats = { n: 0, sum: 0, max: 0, cpu: 0, flipping: 0 };
    function tick(now) {
        if (!busy) {
            const c0 = performance.now();
            board.update((now - t0) / 1000);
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
