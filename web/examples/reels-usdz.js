/**
 * The slot reels as an animated `.usdz`. A `.usdz` can't swap what a reel
 * shows, and the page's endless strip is made up as it turns, so each spin
 * gets a real drum: the symbols showing before it where they are, the
 * page's further round, fillers everywhere else. A reel's drums are the
 * joints of one skinned mesh, all turning together; only the spin under way
 * has its scale at 1, and at a hand-over both drums show the same symbols
 * in the window, so the swap can't be seen. RealityKit ignores animated
 * visibility, which is why it is scale. The lever is a joint of its own;
 * the cabinet doesn't move.
 */
export { usdzArchive } from '/web/examples/flipboard-usdz.js';

const fmt = (x) => {
    const r = Math.round(x * 1e5) / 1e5;
    return Object.is(r, -0) ? '0' : String(r);
};
const tuple = (v) => `(${v.map(fmt).join(', ')})`;
const list = (items) => `[${items.join(', ')}]`;
// Three decimals hold a turn to a tenth of a degree.
const q4 = (x) => String(Math.round(x * 1e3) / 1e3 || 0);
/** A turn of `a` about x, real part first. */
const orient = (a) => (a === 0 ? '(1, 0, 0, 0)' : `(${q4(Math.cos(a / 2))}, ${q4(Math.sin(a / 2))}, 0, 0)`);
const identity = '( (1, 0, 0, 0), (0, 1, 0, 0), (0, 0, 1, 0), (0, 0, 0, 1) )';

/**
 * A material: a colour (linear) or a texture for it, roughness, metalness,
 * an emissive colour or texture (scaled by `glow`), and an opacity texture.
 */
function material({ name, color = [0.8, 0.8, 0.8], texture = null, roughness = 0.5, metalness = 0, emissive = null, glow = 0, opacity = null }) {
    const root = `/Root/Materials/${name}`;
    const tex = (shader, file, scale) => `
            def Shader "${shader}"
            {
                uniform token info:id = "UsdUVTexture"
                asset inputs:file = @${file}@
                token inputs:sourceColorSpace = "sRGB"
                float2 inputs:st.connect = <${root}/St.outputs:result>${scale ? `
                float4 inputs:scale = ${tuple([scale, scale, scale, 1])}` : ''}
                float3 outputs:rgb
                float outputs:a
            }
`;
    return `
        def Material "${name}"
        {
            token outputs:surface.connect = <${root}/Surface.outputs:surface>

            def Shader "Surface"
            {
                uniform token info:id = "UsdPreviewSurface"
                ${texture ? `color3f inputs:diffuseColor.connect = <${root}/Color.outputs:rgb>` : `color3f inputs:diffuseColor = ${tuple(color)}`}
                float inputs:roughness = ${fmt(roughness)}
                float inputs:metallic = ${fmt(metalness)}${emissive ? `
                color3f inputs:emissiveColor = ${tuple(emissive)}` : ''}${texture && glow ? `
                color3f inputs:emissiveColor.connect = <${root}/Glow.outputs:rgb>` : ''}${opacity ? `
                float inputs:opacity.connect = <${root}/Opacity.outputs:a>` : ''}
                token outputs:surface
            }
${texture ? tex('Color', texture) : ''}${texture && glow ? tex('Glow', texture, glow) : ''}${opacity ? tex('Opacity', opacity) : ''}
            def Shader "St"
            {
                uniform token info:id = "UsdPrimvarReader_float2"
                string inputs:varname = "st"
                float2 outputs:result
            }
        }
`;
}

/** Triangles as a USD mesh; `skin` adds a joint index for every point. */
function mesh(name, { points, normals, uvs, indices }, materialName, skin = null, skeleton = null) {
    const lo = [0, 1, 2].map((k) => Math.min(...points.map((p) => p[k])));
    const hi = [0, 1, 2].map((k) => Math.max(...points.map((p) => p[k])));
    // One point no face uses: SceneKit's importer (so Keynote) drops a
    // triangle from a mesh of exactly 128 points.
    const spare = points.length === 128;
    const pts = spare ? [...points, [0, 0, 0]] : points;
    return `
    def Mesh "${name}" (
        prepend apiSchemas = [${skin ? '"SkelBindingAPI", ' : ''}"MaterialBindingAPI"]
    )
    {
        point3f[] points = ${list(pts.map(tuple))}
        normal3f[] normals = ${list((spare ? [...normals, [0, 0, 1]] : normals).map(tuple))} (
            interpolation = "vertex"
        )
        texCoord2f[] primvars:st = ${list((spare ? [...uvs, [0, 0]] : uvs).map(tuple))} (
            interpolation = "vertex"
        )${skin ? `
        int[] primvars:skel:jointIndices = ${list(spare ? [...skin, 0] : skin)} (
            elementSize = 1
            interpolation = "vertex"
        )
        float[] primvars:skel:jointWeights = ${list(Array(pts.length).fill(1))} (
            elementSize = 1
            interpolation = "vertex"
        )
        rel skel:skeleton = <${skeleton}>` : ''}
        int[] faceVertexCounts = ${list(Array(indices.length / 3).fill(3))}
        int[] faceVertexIndices = ${list(indices)}
        float3[] extent = [${tuple(lo)}, ${tuple(hi)}]
        uniform token subdivisionScheme = "none"
        rel material:binding = </Root/Materials/${materialName}>
    }
`;
}

/**
 * @param {object} scene
 * @param {number} scene.rate        time codes per second
 * @param {number[]} scene.times     sample times, in seconds
 * @param {object[]} scene.materials see `material`
 * @param {Array<{name, material, points, normals, uvs, indices}>} scene.statics
 * @param {Array<{name, translate: number[], material: string, parts: object[],
 *     angles: number[][], scales: number[][]}>} scene.rigs
 *     skinned meshes turning about x: a part (triangles) a joint, and per
 *     joint an angle and a scale (0 or 1) a sample time
 * @returns {string} the layer
 */
export function reelsUsda({ rate, times, materials, statics, rigs }) {
    const out = [`#usda 1.0
(
    defaultPrim = "Root"
    metersPerUnit = 1
    upAxis = "Y"
    timeCodesPerSecond = ${rate}
    startTimeCode = 0
    endTimeCode = ${fmt(times.at(-1) * rate)}
)

def Xform "Root" (
    kind = "component"
)
{
    def Scope "Materials"
    {${materials.map(material).join('')}    }
`];
    for (const s of statics) out.push(mesh(s.name, s, s.material));
    for (const rig of rigs) {
        const root = `/Root/${rig.name}`;
        const n = rig.parts.length;
        // Joint names unique across the file: SceneKit matches animations to
        // skeletons by joint name.
        const joints = list(rig.parts.map((_, j) => `"${rig.name}_${j}"`));
        const each = (v) => list(Array(n).fill(v));
        const rotations = times.map((t, i) => `${fmt(t * rate)}: ${list(rig.angles.map((a) => orient(a[i])))}`);
        const scaled = rig.scales.some((s) => s.some((v) => v !== 1));
        const scales = times.map((t, i) => `${fmt(t * rate)}: ${list(rig.scales.map((s) => (s[i] ? '(1, 1, 1)' : '(0, 0, 0)')))}`);
        // The parts, as one skinned mesh.
        const all = { points: [], normals: [], uvs: [], indices: [] };
        const skin = [];
        rig.parts.forEach((p, j) => {
            const base = all.points.length;
            all.points.push(...p.points);
            all.normals.push(...p.normals);
            all.uvs.push(...p.uvs);
            all.indices.push(...p.indices.map((i) => i + base));
            skin.push(...Array(p.points.length).fill(j));
        });
        out.push(`
    def SkelRoot "${rig.name}"
    {
        double3 xformOp:translate = ${tuple(rig.translate)}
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
                ${scaled ? `half3[] scales.timeSamples = { ${scales.join(', ')} }` : `half3[] scales = ${each('(1, 1, 1)')}`}
                quatf[] rotations.timeSamples = { ${rotations.join(', ')} }
            }
        }
${mesh('Mesh', all, rig.material, skin, `${root}/Skel`).replace(/^ {4}/gm, '        ')}    }
`);
    }
    out.push('}\n');
    return out.join('');
}
