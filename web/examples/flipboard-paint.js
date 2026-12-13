// The flaps' painter: one texel of a flap half as a printed card, and a
// tile of them with its normals, shared by the board page and the workers
// that paint its atlas (flipboard-paint-worker.js). Pure arithmetic, no DOM.

/** The flaps with a glyph on them; the rest of CHARSET are TILES. */
export const GLYPHS = 58;

/**
 * Solid colour flaps after the glyphs, as real boards carry them, written
 * `{red}` and so on in the text: [name, sRGB]. On the drum they are the
 * private-use characters from U+E000, in this order. The same as the native
 * example's TILES.
 */
export const TILES = [
    ['red', [196, 38, 42]], ['orange', [232, 118, 34]], ['yellow', [238, 196, 42]],
    ['green', [38, 150, 78]], ['blue', [36, 104, 196]], ['violet', [126, 68, 176]], ['white', [236, 234, 226]],
];

/**
 * A flap as the card is designed (its corners, bevel, wear and grain are
 * sized in these texels), and as it is drawn: DETAIL times finer each way,
 * the card's shading sampled between its texels and the letters drawn at
 * the full size. The same as the native example.
 */
export const BASE_W = 96;
export const BASE_H = 144;
export const DETAIL = 2;
export const TEX_W = BASE_W * DETAIL;
export const TEX_H = BASE_H * DETAIL;

/** A deterministic hash of three integers to [0, 1); the same as the native example's. */
export function hash(x, y, s) {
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
 * shadowed slot behind. `x`, `y` are in the card's own texels (y down,
 * 0–BASE_H; between texels for a finer tile), `seed`
 * picks the tile's own grain. Writes the colour (sRGB 0–255), the surface's
 * height and its roughness into `out[0..5]`.
 */
export function flapTexel(style, cover, x, y, seed, out, paint = null) {
    const BASE_HALF = BASE_H / 2;
    const half = y < BASE_HALF ? 0 : 1;
    const ly = y - half * BASE_HALF + 0.5;
    const fx = x + 0.5;
    // A colour tile is its colour all over; a glyph's flap the style's.
    const flap = paint ?? TILES[(seed >> 1) - GLYPHS]?.[1] ?? style.flap;
    const wear = 1 - 0.18 * hash(x >> 1, y >> 1, seed + 2000) ** 2;
    // Use: each flap's plastic a shade apart, its print a little faded, the
    // odd faint scratch, dust gathering at its edges.
    const tone = 1 + 0.05 * (hash(seed, 0, 5000) - 0.5);
    const fade = 1 - 0.12 * hash(seed, 1, 5000) ** 3;
    const c = cover * wear * fade;
    const rim = 1 - 0.25 * (Math.abs((y + 0.5) / BASE_H - 0.5) * 2) ** 4;
    const side = 1 - 0.1 * (Math.abs(fx / BASE_W - 0.5) * 2) ** 8;
    const toSlit = half === 0 ? BASE_HALF - ly : ly;
    const slit = 1 - (half === 0 ? 0.18 : 0.4) * Math.exp(-toSlit / 3);
    const grain = 1 + 0.06 * (hash(x, y, seed) - 0.5) + 0.03 * (hash(0, y, seed + 1000) - 0.5);
    const [sa, sb] = [hash(seed, 2, 5000), hash(seed, 3, 5000)];
    const scratch = hash(seed, 4, 5000) < 0.35 && Math.abs(fx * (sb - 0.5) * 0.8 + ly - sa * BASE_HALF) < 0.6 ? 0.93 : 1;
    const edgeD = Math.min(fx, BASE_W - fx, ly, BASE_HALF - ly);
    const dust = 1 - 0.06 * Math.exp(-edgeD / 4) * hash(x >> 2, y >> 2, seed + 6000);
    const shade = rim * side * slit * grain * tone * scratch * dust;
    // Corners: round at the flap's outer edge, barely at the slit.
    const nearTop = ly < BASE_HALF / 2;
    const r = nearTop === (half === 0) ? 7 : 3;
    const rx = r - Math.min(fx, BASE_W - fx);
    const ry = r - Math.min(ly, BASE_HALF - ly);
    const inside = rx > 0 && ry > 0 ? Math.min(1, Math.max(0, r - Math.hypot(rx, ry) + 0.5)) : 1;
    const frame = [(style.frame >> 16) & 255, (style.frame >> 8) & 255, style.frame & 255];
    for (let k = 0; k < 3; k++) {
        const card = (flap[k] + (style.ink[k] - flap[k]) * c) * shade;
        out[k] = Math.min(255, card * inside + frame[k] * 0.45 * (1 - inside));
    }
    // The surface: a card bowed a little across its width, bevelled at its
    // edges, its ink printed just proud of it, grained — in texels, for the
    // normal map — and its roughness, the ink glossier than the plastic.
    const edge = Math.min(fx, BASE_W - fx, ly, BASE_HALF - ly);
    const bevel = edge < 3 ? 1.5 * (1 - edge / 3) ** 2 : 0;
    const bow = 2 * (1 - ((fx / BASE_W - 0.5) * 2) ** 2);
    out[3] = (bow - bevel + 0.5 * c + 0.15 * (hash(x, y, seed + 3000) - 0.5)) * inside - 2 * (1 - inside);
    const plastic = 0.62 * (1 + 0.1 * (hash(x >> 1, y >> 1, seed + 4000) - 0.5));
    out[4] = (plastic + (0.36 - plastic) * c) * inside + 0.85 * (1 - inside);
}

/**
 * A fine texel's place on the card, for flapTexel: `px`, `py` count texels
 * of a tile `scale` times finer than the card (py from the top of the
 * whole flap), kept on its own half's side of the slit.
 */
export function cardAt(px, py, scale, half) {
    const y = (py + 0.5) / scale - 0.5;
    return [(px + 0.5) / scale - 0.5, half ? Math.max(BASE_H / 2, y) : Math.min(BASE_H / 2 - 1e-3, y)];
}

/** One half of a glyph: an atlas tile, without its gutter. */
export const HALF_H = TEX_H / 2;

/** Texels of repeated edge around each tile, so mipmaps don't bleed. */
export const PAD = 4;

/**
 * One tile, gutters and all: `tw` × `th` texels of a flap half, `scale`
 * times finer than the card, each texel's colour, height and roughness from
 * `texel(x, y, out)` (y from the top of the whole flap); its normals from
 * its own heights, so neighbours never bleed across.
 */
export function paintTile(tw, th, half, scale, texel) {
    const [W, H] = [tw + 2 * PAD, th + 2 * PAD];
    const color = new Uint8Array(W * H * 4);
    const rough = new Uint8Array(W * H * 4);
    const normal = new Uint8Array(W * H * 4);
    const height = new Float32Array(W * H);
    const t = [0, 0, 0, 0, 0];
    for (let y = 0; y < H; y++) {
        // The gutter repeats the tile's edge.
        const py = Math.min(th - 1, Math.max(0, y - PAD)) + half * th;
        for (let x = 0; x < W; x++) {
            texel(Math.min(tw - 1, Math.max(0, x - PAD)), py, t);
            const i = y * W + x;
            color[i * 4] = t[0];
            color[i * 4 + 1] = t[1];
            color[i * 4 + 2] = t[2];
            color[i * 4 + 3] = 255;
            height[i] = t[3];
            rough[i * 4] = 255;
            rough[i * 4 + 1] = Math.min(1, t[4] / ROUGHNESS) * 255;
            rough[i * 4 + 3] = 255;
        }
    }
    // Normals from the height's slope, in the card's texels, so a finer
    // tile is no flatter. The atlas is drawn y down and sampled v up.
    const at = (x, y) => height[Math.min(H - 1, Math.max(0, y)) * W + Math.min(W - 1, Math.max(0, x))];
    for (let y = 0; y < H; y++) {
        for (let x = 0; x < W; x++) {
            const gx = ((at(x + 1, y) - at(x - 1, y)) / 2) * scale;
            const gy = ((at(x, y + 1) - at(x, y - 1)) / 2) * scale;
            const len = Math.hypot(gx, gy, 1);
            const i = (y * W + x) * 4;
            normal[i] = Math.round((-gx / len * 0.5 + 0.5) * 255);
            normal[i + 1] = Math.round((gy / len * 0.5 + 0.5) * 255);
            normal[i + 2] = Math.round((1 / len * 0.5 + 0.5) * 255);
            normal[i + 3] = 255;
        }
    }
    // Packed to keep: colour, the normal's x and y (z follows), roughness.
    const packed = new Uint8Array(W * H * 6);
    for (let i = 0; i < W * H; i++) {
        packed[i * 6] = color[i * 4];
        packed[i * 6 + 1] = color[i * 4 + 1];
        packed[i * 6 + 2] = color[i * 4 + 2];
        packed[i * 6 + 3] = normal[i * 4];
        packed[i * 6 + 4] = normal[i * 4 + 1];
        packed[i * 6 + 5] = rough[i * 4 + 1];
    }
    return { W, H, packed };
}

/** The flap material's roughness, which the roughness map is relative to; the slider scales it. */
export const ROUGHNESS = 0.62;

/**
 * A tile painted from a job the page sends: a glyph's half in a style
 * (`{ kind: 'g', style, cover, g, half }`), or a cell's piece of a picture
 * (`{ kind: 'p', style, px, sc, seed, half }`) at `sc` times a glyph's size.
 * Returns `{ W, H, packed }` (see paintTile).
 */
export function paintJob(job) {
    const { style, half } = job;
    if (job.kind === 'g') {
        const { cover, g } = job;
        return paintTile(TEX_W, HALF_H, half, DETAIL, (x, y, out) => {
            const [cx, cy] = cardAt(x, y, DETAIL, half);
            flapTexel(style, cover[y * TEX_W + x], cx, cy, 2 * g + half, out);
        });
    }
    const { px, sc, seed } = job;
    const [tw, th] = [sc * TEX_W, sc * HALF_H];
    const paint = [0, 0, 0];
    return paintTile(tw, th, half, sc * DETAIL, (x, y, out) => {
        const o = (y * tw + x) * 4;
        paint[0] = px[o];
        paint[1] = px[o + 1];
        paint[2] = px[o + 2];
        const [cx, cy] = cardAt(x, y, sc * DETAIL, half);
        flapTexel(style, 0, cx, cy, seed, out, paint);
    });
}
