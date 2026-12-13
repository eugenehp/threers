/**
 * The flipboard as an animated `.usdz` — the browser's counterpart of
 * `cargo run --example flipboard --features usd -- --usdz`, laid out the
 * same way. USD can't swap a material over time, so a drum is built like a
 * real one: a flap per glyph it shows, a top half on the front and the next
 * glyph's bottom half on the back, each a joint of the drum's one skinned
 * mesh and animated only by turning. RealityKit (Quick Look) ignores
 * animated visibility, and takes minutes to load a mesh per glyph half.
 *
 * A `.usdz` is a zip, stored and not compressed, whose first file is the
 * root layer and whose every file starts on a 64-byte boundary.
 */

const fmt = (x) => {
    const r = Math.round(x * 1e5) / 1e5;
    return Object.is(r, -0) ? '0' : String(r);
};
const tuple = (v) => `(${v.map(fmt).join(', ')})`;
const list = (items) => `[${items.join(', ')}]`;

/**
 * @param {object} scene
 * @param {{position: number[], normal: number[], index: number[]}} scene.housing
 *     the frame's mesh, as triangles
 * @param {number} scene.rate               time codes per second
 * @param {number} scene.end                last time code
 * @param {{roughness: number, metalness: number}} scene.look
 * @param {{color: number[], roughness: number, metalness: number}} scene.frame
 *     the frame's material, its colour linear
 * @param {{times: number[], translate: number[][], orient: number[][], scale: number[][]}} [scene.sway]
 *     the whole board's motion, if any: times in time codes, orient (w, x, y, z)
 * @param {Array<{name: string, x: number, y: number, flaps: Array<{name: string,
 *     front: Quad, back: Quad}>, times: number[], angles: Float32Array[]}>} scene.drums
 *     a Quad is {corners, normal, uv}: corners TL, TR, BL, BR at rest, relative
 *     to the drum, uv [u0, u1, vTop, vBottom]; times in seconds; angles per
 *     flap, one a time
 * @returns {string} the layer
 */
export function usda({ housing, rate, end, look, frame, drums, sway }) {
    const out = [];
    out.push(`#usda 1.0
(
    defaultPrim = "Root"
    metersPerUnit = 1
    upAxis = "Y"
    timeCodesPerSecond = ${rate}
    startTimeCode = 0
    endTimeCode = ${fmt(end)}
)

def Xform "Root" (
    kind = "component"
)
{${sway ? `
    double3 xformOp:translate.timeSamples = { ${sway.times.map((t, i) => `${fmt(t)}: ${tuple(sway.translate[i])}`).join(', ')} }
    quatf xformOp:orient.timeSamples = { ${sway.times.map((t, i) => `${fmt(t)}: ${tuple(sway.orient[i])}`).join(', ')} }
    float3 xformOp:scale.timeSamples = { ${sway.times.map((t, i) => `${fmt(t)}: ${tuple(sway.scale[i])}`).join(', ')} }
    uniform token[] xformOpOrder = ["xformOp:translate", "xformOp:orient", "xformOp:scale"]
` : ''}
    def Material "Flaps"
    {
        token outputs:surface.connect = </Root/Flaps/Surface.outputs:surface>

        def Shader "Surface"
        {
            uniform token info:id = "UsdPreviewSurface"
            color3f inputs:diffuseColor.connect = </Root/Flaps/Atlas.outputs:rgb>
            normal3f inputs:normal.connect = </Root/Flaps/Normals.outputs:rgb>
            float inputs:roughness.connect = </Root/Flaps/Roughness.outputs:g>
            float inputs:metallic = ${fmt(look.metalness)}
            token outputs:surface
        }

        def Shader "Normals"
        {
            uniform token info:id = "UsdUVTexture"
            asset inputs:file = @textures/normal.png@
            token inputs:sourceColorSpace = "raw"
            float4 inputs:scale = (2, 2, 2, 1)
            float4 inputs:bias = (-1, -1, -1, 0)
            float2 inputs:st.connect = </Root/Flaps/St.outputs:result>
            float3 outputs:rgb
        }

        def Shader "Roughness"
        {
            uniform token info:id = "UsdUVTexture"
            asset inputs:file = @textures/roughness.png@
            token inputs:sourceColorSpace = "raw"
            float4 inputs:scale = ${tuple([look.roughness, look.roughness, look.roughness, 1])}
            float2 inputs:st.connect = </Root/Flaps/St.outputs:result>
            float outputs:g
        }

        def Shader "Atlas"
        {
            uniform token info:id = "UsdUVTexture"
            asset inputs:file = @textures/atlas.png@
            token inputs:sourceColorSpace = "sRGB"
            float2 inputs:st.connect = </Root/Flaps/St.outputs:result>
            float3 outputs:rgb
        }

        def Shader "St"
        {
            uniform token info:id = "UsdPrimvarReader_float2"
            string inputs:varname = "st"
            float2 outputs:result
        }
    }

    def Material "Housing"
    {
        token outputs:surface.connect = </Root/Housing/Surface.outputs:surface>

        def Shader "Surface"
        {
            uniform token info:id = "UsdPreviewSurface"
            color3f inputs:diffuseColor = ${tuple(frame.color)}
            float inputs:roughness = ${fmt(frame.roughness)}
            float inputs:metallic = ${fmt(frame.metalness)}
            token outputs:surface
        }
    }
`);
    // The housing: a back plate and the bars between the drums, as triangles.
    const hp = [];
    for (let i = 0; i < housing.position.length; i += 3) hp.push(housing.position.slice(i, i + 3));
    const lo = [0, 1, 2].map((k) => Math.min(...hp.map((p) => p[k])));
    const hi = [0, 1, 2].map((k) => Math.max(...hp.map((p) => p[k])));
    out.push(`
    def Mesh "Frame" (
        prepend apiSchemas = ["MaterialBindingAPI"]
    )
    {
        point3f[] points = ${list(hp.map(tuple))}
        normal3f[] normals = ${list(Array.from({ length: hp.length }, (_, i) => tuple(housing.normal.slice(i * 3, i * 3 + 3))))} (
            interpolation = "vertex"
        )
        int[] faceVertexCounts = ${list(Array(housing.index.length / 3).fill(3))}
        int[] faceVertexIndices = ${list(housing.index)}
        float3[] extent = [${tuple(lo)}, ${tuple(hi)}]
        uniform token subdivisionScheme = "none"
        rel material:binding = </Root/Housing>
    }
`);
    const identity = '( (1, 0, 0, 0), (0, 1, 0, 0), (0, 0, 1, 0), (0, 0, 0, 1) )';
    // One point no face uses, after every drum's own: SceneKit's importer
    // (so Keynote) drops a triangle from a mesh of exactly 128 points, which
    // a drum of 16 flaps has; with the spare a drum is never 8 × flaps.
    const SPARE = '(0, 0, 0)';
    // The turn is about x: (cos ½θ, sin ½θ, 0, 0), real part first. Angles
    // are unwrapped, so neighbouring keys stay on the same side and any
    // player turns the short way between them.
    // Three decimals hold a flap's angle to a tenth of a degree.
    const q4 = (x) => String(Math.round(x * 1e3) / 1e3 || 0);
    const orient = (a) => (a === 0 ? '(1, 0, 0, 0)' : `(${q4(Math.cos(a / 2))}, ${q4(Math.sin(a / 2))}, 0, 0)`);
    for (const { name, x, y, flaps, times, angles } of drums) {
        const root = `/Root/${name}`;
        const n = flaps.length;
        // Joint names unique across the file: SceneKit (and so Keynote)
        // matches animations to skeletons by joint name, so drums sharing
        // `Flap_0`… each played every drum's turns.
        const joints = list(flaps.map((f) => `"${name}_${f.name}"`));
        const each = (v, k = n) => list(Array(k).fill(v));
        const rotations = times.map((t, i) => `${fmt(t * rate)}: ${list(angles.map((a) => orient(a[i])))}`);
        const quads = flaps.flatMap((f) => [f.front, f.back]);
        const corners = quads.flatMap((q) => q.corners);
        // A flap swings about the slit, as far out of the board as it is tall.
        const reach = Math.max(...corners.map((p) => Math.abs(p[1])));
        const xs = corners.map((p) => p[0]);
        out.push(`
    def SkelRoot "${name}"
    {
        double3 xformOp:translate = ${tuple([x, y, 0])}
        uniform token[] xformOpOrder = ["xformOp:translate"]

        def Skeleton "Skel" (
            prepend apiSchemas = ["SkelBindingAPI"]
        )
        {
            uniform token[] joints = ${joints}
            uniform matrix4d[] bindTransforms = ${each(identity)}
            uniform matrix4d[] restTransforms = ${each(identity)}
            rel skel:animationSource = <${root}/Skel/Turns>

            def SkelAnimation "Turns"
            {
                uniform token[] joints = ${joints}
                float3[] translations = ${each('(0, 0, 0)')}
                half3[] scales = ${each('(1, 1, 1)')}
                quatf[] rotations.timeSamples = { ${rotations.join(', ')} }
            }
        }

        def Mesh "Flaps" (
            prepend apiSchemas = ["SkelBindingAPI", "MaterialBindingAPI"]
        )
        {
            point3f[] points = ${list([...corners.map(tuple), SPARE])}
            normal3f[] normals = ${list([...quads.flatMap((q) => Array(4).fill(tuple(q.normal))), '(0, 0, 1)'])} (
                interpolation = "vertex"
            )
            texCoord2f[] primvars:st = ${list([...quads.flatMap(({ uv: [u0, u1, vt, vb] }) => [[u0, vt], [u1, vt], [u0, vb], [u1, vb]].map(tuple)), '(0, 0)'])} (
                interpolation = "vertex"
            )
            int[] primvars:skel:jointIndices = ${list([...flaps.flatMap((_, j) => Array(8).fill(j)), 0])} (
                elementSize = 1
                interpolation = "vertex"
            )
            float[] primvars:skel:jointWeights = ${each('1', 8 * n + 1)} (
                elementSize = 1
                interpolation = "vertex"
            )
            int[] faceVertexCounts = ${each('4', 2 * n)}
            int[] faceVertexIndices = ${list(quads.flatMap((_, q) => [4 * q, 4 * q + 2, 4 * q + 3, 4 * q + 1]))}
            float3[] extent = [${tuple([Math.min(...xs), -reach, -reach])}, ${tuple([Math.max(...xs), reach, reach])}]
            uniform token subdivisionScheme = "none"
            rel skel:skeleton = <${root}/Skel>
            rel material:binding = </Root/Flaps>
        }
    }
`);
    }
    out.push(`}
`);
    return out.join('');
}

const CRC = (() => {
    const table = new Uint32Array(256);
    for (let n = 0; n < 256; n++) {
        let c = n;
        for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
        table[n] = c >>> 0;
    }
    return table;
})();

function crc32(bytes) {
    let c = 0xffffffff;
    for (let i = 0; i < bytes.length; i++) c = CRC[(c ^ bytes[i]) & 0xff] ^ (c >>> 8);
    return (c ^ 0xffffffff) >>> 0;
}

/**
 * Files into a `.usdz`: stored, each one's data padded (through the local
 * header's extra field) to start on a 64-byte boundary, the root layer first.
 * @param {Array<{name: string, data: Uint8Array}>} files
 */
export function usdzArchive(files) {
    const enc = new TextEncoder();
    const parts = [];
    const central = [];
    let offset = 0;
    for (const { name, data } of files) {
        const fname = enc.encode(name);
        const crc = crc32(data);
        const headerEnd = offset + 30 + fname.length;
        // An extra field of at least 4 bytes (id + size) carries the padding.
        const pad = (64 - ((headerEnd + 4) % 64)) % 64;
        const extra = new Uint8Array(4 + pad);
        new DataView(extra.buffer).setUint16(0, 0x1986, true); // the padding id usdzip uses
        new DataView(extra.buffer).setUint16(2, pad, true);
        const local = new DataView(new ArrayBuffer(30));
        local.setUint32(0, 0x04034b50, true);
        local.setUint16(4, 20, true);
        local.setUint32(14, crc, true);
        local.setUint32(18, data.length, true);
        local.setUint32(22, data.length, true);
        local.setUint16(26, fname.length, true);
        local.setUint16(28, extra.length, true);
        parts.push(new Uint8Array(local.buffer), fname, extra, data);

        const entry = new DataView(new ArrayBuffer(46));
        entry.setUint32(0, 0x02014b50, true);
        entry.setUint16(4, 20, true);
        entry.setUint16(6, 20, true);
        entry.setUint32(16, crc, true);
        entry.setUint32(20, data.length, true);
        entry.setUint32(24, data.length, true);
        entry.setUint16(28, fname.length, true);
        entry.setUint32(42, offset, true);
        central.push(new Uint8Array(entry.buffer), fname);
        offset += 30 + fname.length + extra.length + data.length;
    }
    const centralSize = central.reduce((n, p) => n + p.length, 0);
    const end = new DataView(new ArrayBuffer(22));
    end.setUint32(0, 0x06054b50, true);
    end.setUint16(8, files.length, true);
    end.setUint16(10, files.length, true);
    end.setUint32(12, centralSize, true);
    end.setUint32(16, offset, true);
    parts.push(...central, new Uint8Array(end.buffer));
    const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
    let at = 0;
    for (const p of parts) {
        out.set(p, at);
        at += p.length;
    }
    return out;
}
