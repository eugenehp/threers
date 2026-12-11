///////////////////////////////////////////////////////////////////////////////////////////////////////////////////////
// Copyright (c) 2018, Intel Corporation
//
// Licensed under the Apache License, Version 2.0 ( the "License" );
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
// http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.
///////////////////////////////////////////////////////////////////////////////////////////////////////////////////////
//
// Conservative Morphological Anti-Aliasing, version: 2.3
//
// Author(s):       Filip Strugar (filip.strugar@intel.com)
//
// More info:       https://github.com/GameTechDev/CMAA2
//
///////////////////////////////////////////////////////////////////////////////////////////////////////////////////////
//
// MODIFIED for threers: ported from HLSL (Projects/CMAA2/CMAA2/CMAA2.hlsl) to WGSL, 2026-12. The algorithm, constants
// and kernels are Intel's; what changed is how they are bound:
//
// - The configuration is fixed to the defaults: no MSAA, luma edge detection computed in place (path 1), quality
//   preset HIGH, no extra sharpness, edges packed two to a texel, collect-expand blend items and the deferred-apply
//   thread-group swap on, f32 throughout.
// - WebGPU allows 4 storage buffers a stage, where the HLSL binds 7 UAVs. The control buffer, shape candidates, blend
//   location list and blend item list heads share one `array<atomic<u32>>` (`work`) at the offsets in `Params`; the
//   heads move there from a texture because WGSL has no atomics on storage textures. Edges are their own `array<u32>`
//   (no R8_UINT storage texture in WebGPU), packed as the HLSL packs them; the indirect arguments are bound alone, in
//   group 1, so the dispatch they drive does not also bind them as storage.
// - Every append and every load near the frame's border is bounds-checked: WGSL leaves out-of-range access
//   implementation-defined, where the HLSL relied on D3D's robust behaviour and buffers sized "99.99% safe".
//   One visible difference follows: D3D reads colour outside the frame as black, so the HLSL finds edges along the
//   frame's border and blends border pixels toward black; here colour reads clamp to the border, which has no edge.
// - Output is sRGB-encoded by hand into an rgba8unorm storage texture (CMAA2_UAV_STORE_TYPED 1,
//   CMAA2_UAV_STORE_CONVERT_TO_SRGB 1), the input read through an sRGB view as linear.
//
///////////////////////////////////////////////////////////////////////////////////////////////////////////////////////

const CMAA2_CS_INPUT_KERNEL_SIZE_X: u32 = 16u;
const CMAA2_CS_INPUT_KERNEL_SIZE_Y: u32 = 16u;
const CMAA2_CS_OUTPUT_KERNEL_SIZE_X: u32 = 14u;
const CMAA2_CS_OUTPUT_KERNEL_SIZE_Y: u32 = 14u;
const CMAA2_PROCESS_CANDIDATES_NUM_THREADS: u32 = 128u;
const CMAA2_DEFERRED_APPLY_NUM_THREADS: u32 = 32u;
const CMAA2_BLEND_ITEM_SLM_SIZE: u32 = 768u;

const c_maxLineLength: f32 = 86.0;
const g_CMAA2_EdgeThreshold: f32 = 0.07;                    // HIGH preset
const g_CMAA2_LocalContrastAdaptationAmount: f32 = 0.10;
const g_CMAA2_SimpleShapeBlurinessAmount: f32 = 0.10;
const c_symmetryCorrectionOffset: f32 = 0.22;
const c_dampeningEffect: f32 = 0.15;

// Control words in `work`, as the HLSL's byte offsets 4*n into g_workingControlBuffer.
const CTRL_ITEMS_TO_PROCESS: u32 = 3u;   // 4*3
const CTRL_SHAPE_CANDIDATES: u32 = 4u;   // 4*4
const CTRL_BLEND_LOCATIONS: u32 = 8u;    // 4*8
const CTRL_BLEND_ITEMS: u32 = 12u;       // 4*12

struct Params {
    width: u32,
    height: u32,
    // Offsets into `work`, and capacities.
    candidates_at: u32,
    candidates_cap: u32,
    locations_at: u32,
    locations_cap: u32,
    heads_at: u32,
    heads_width: u32,
    items_cap: u32,
    edges_width: u32,
    _pad0: u32,
    _pad1: u32,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read_write> work: array<atomic<u32>>;
@group(0) @binding(2) var<storage, read_write> edges_buf: array<u32>;
@group(0) @binding(3) var<storage, read_write> items: array<vec2<u32>>;
@group(0) @binding(4) var g_inoutColorReadonly: texture_2d<f32>;
@group(0) @binding(5) var g_inoutColorWriteonly: texture_storage_2d<rgba8unorm, write>;

@group(1) @binding(0) var<storage, read_write> indirect: array<u32, 4>;

///////////////////////////////////////////////////////////////////////////////////////////////////////////////////////
// encoding/decoding of edges
//
//                   A - 0x08               (A - there's an edge between us and a pixel above us)
//              |---------|                 (R - there's an edge between us and a pixel to the right)
//              |         |                 (G - there's an edge between us and a pixel at the bottom)
//     0x04 - B |  pixel  | R - 0x01        (B - there's an edge between us and a pixel to the left)
//              |         |
//              |_________|
//                   G - 0x02
fn PackEdges(edges: vec4<f32>) -> u32 {
    return u32(dot(edges, vec4<f32>(1.0, 2.0, 4.0, 8.0)));
}
fn UnpackEdgesFlt(value: u32) -> vec4<f32> {
    return vec4<f32>(
        select(0.0, 1.0, (value & 0x01u) != 0u),
        select(0.0, 1.0, (value & 0x02u) != 0u),
        select(0.0, 1.0, (value & 0x04u) != 0u),
        select(0.0, 1.0, (value & 0x08u) != 0u),
    );
}

///////////////////////////////////////////////////////////////////////////////////////////////////////////////////////
// source color & color conversion helpers

fn LoadSourceColor(pixelPos: vec2<i32>, offset: vec2<i32>) -> vec3<f32> {
    // Clamped to the frame: the HLSL relied on D3D returning zero out of range.
    let p = clamp(pixelPos + offset, vec2<i32>(0), vec2<i32>(i32(params.width) - 1, i32(params.height) - 1));
    return textureLoad(g_inoutColorReadonly, p, 0).rgb;
}

// R11G11B10 E4 packing (from MiniEngine's PixelPacking_R11G11B10.hlsli, Copyright (c) Microsoft, MIT license, via
// the HLSL). WGSL has pack2x16float where HLSL has f32tof16; the halves are taken from it.
fn f32tof16(v: f32) -> u32 {
    return pack2x16float(vec2<f32>(v, 0.0)) & 0xFFFFu;
}
fn f16tof32(v: u32) -> f32 {
    return unpack2x16float(v & 0xFFFFu).x;
}
fn Pack_R11G11B10_E4_FLOAT(rgb_in: vec3<f32>) -> u32 {
    // Clamp to [0.0, 2.0). The magic number is 1.FFFFF x 2^0.
    let rgb = clamp(rgb_in, vec3<f32>(0.0), vec3<f32>(bitcast<f32>(0x3FFFFFFFu)));
    let r = ((f32tof16(rgb.r) + 4u) >> 3u) & 0x000007FFu;
    let g = ((f32tof16(rgb.g) + 4u) << 8u) & 0x003FF800u;
    let b = ((f32tof16(rgb.b) + 8u) << 18u) & 0xFFC00000u;
    return r | g | b;
}
fn Unpack_R11G11B10_E4_FLOAT(rgb: u32) -> vec3<f32> {
    let r = f16tof32((rgb << 3u) & 0x3FF8u);
    let g = f16tof32((rgb >> 8u) & 0x3FF8u);
    let b = f16tof32((rgb >> 18u) & 0x3FF0u);
    return vec3<f32>(r, g, b);
}
fn InternalUnpackColor(packedColor: u32) -> vec3<f32> {
    return Unpack_R11G11B10_E4_FLOAT(packedColor);
}
fn InternalPackColor(color: vec3<f32>) -> u32 {
    return Pack_R11G11B10_E4_FLOAT(color);
}

fn StoreColorSample(pixelPos: vec2<u32>, color: vec3<f32>, isComplexShape: bool) {
    let counterIndex = atomicAdd(&work[CTRL_BLEND_ITEMS], 1u);
    if (counterIndex >= params.items_cap) {
        return;
    }

    // quad coordinates
    let quadPos = pixelPos / vec2<u32>(2u, 2u);
    // 2x2 inter-quad coordinates
    let offsetXY = (pixelPos.y % 2u) * 2u + (pixelPos.x % 2u);
    // encode item-specific info: {2 bits for 2x2 quad location}, {3 bits for MSAA sample index}, {1 bit for isComplexShape flag}, {26 bits left for address (index)}
    let header = (offsetXY << 30u) | (select(0u, 1u, isComplexShape) << 26u);

    let counterIndexWithHeader = counterIndex | header;

    let head = params.heads_at + quadPos.y * params.heads_width + quadPos.x;
    let originalIndex = atomicExchange(&work[head], counterIndexWithHeader);
    items[counterIndex] = vec2<u32>(originalIndex, InternalPackColor(color));

    // First one added?
    if (originalIndex == 0xFFFFFFFFu) {
        // Make a list of all edge pixels - these cover all potential pixels where AA is applied.
        let edgeListCounter = atomicAdd(&work[CTRL_BLEND_LOCATIONS], 1u);
        if (edgeListCounter < params.locations_cap) {
            atomicStore(&work[params.locations_at + edgeListCounter], (quadPos.x << 16u) | quadPos.y);
        }
    }
}

var<workgroup> g_groupSharedBlendItemCount: atomic<u32>;
var<workgroup> g_groupSharedBlendItems: array<vec2<u32>, CMAA2_BLEND_ITEM_SLM_SIZE>;

fn LINEAR_to_SRGB1(val: f32) -> f32 {
    if (val < 0.0031308) {
        return val * 12.92;
    }
    return 1.055 * pow(abs(val), 1.0 / 2.4) - 0.055;
}
fn LINEAR_to_SRGB(val: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(LINEAR_to_SRGB1(val.x), LINEAR_to_SRGB1(val.y), LINEAR_to_SRGB1(val.z));
}

fn FinalUAVStore(pixelPos: vec2<u32>, color_in: vec3<f32>) {
    let color = LINEAR_to_SRGB(color_in);
    // The HLSL writes alpha 0; the frame's alpha is the scene's, and the output starts as a copy of it, but a typed
    // store writes all four channels — so keep it opaque, as every pixel CMAA2 touches lies inside the image.
    textureStore(g_inoutColorWriteonly, vec2<i32>(pixelPos), vec4<f32>(color, 1.0));
}

///////////////////////////////////////////////////////////////////////////////////////////////////////////////////////
// Edge detection and local contrast adaptation helpers

fn GetActualEdgeThreshold() -> f32 {
    return g_CMAA2_EdgeThreshold;
}

// color -> log luma-for-edges conversion
fn RGBToLumaForEdges(linearRGB: vec3<f32>) -> f32 {
    // this is what original FXAA (and consequently CMAA2) use by default - Rec. 601 on gamma-compressed components
    return dot(sqrt(linearRGB.rgb), vec3<f32>(0.299, 0.587, 0.114));
}

// neighbourhood[x][y], flattened as [x * 4 + y]
fn ComputeLocalContrastV(x: i32, y: i32, n: ptr<function, array<vec2<f32>, 16>>) -> f32 {
    // new, small kernel 4-connecting-edges-only local contrast adaptation
    return max(max((*n)[(x + 1) * 4 + (y + 0)].y, (*n)[(x + 1) * 4 + (y + 1)].y),
               max((*n)[(x + 2) * 4 + (y + 0)].y, (*n)[(x + 2) * 4 + (y + 1)].y)) * g_CMAA2_LocalContrastAdaptationAmount;
}
fn ComputeLocalContrastH(x: i32, y: i32, n: ptr<function, array<vec2<f32>, 16>>) -> f32 {
    return max(max((*n)[(x + 0) * 4 + (y + 1)].x, (*n)[(x + 1) * 4 + (y + 1)].x),
               max((*n)[(x + 0) * 4 + (y + 2)].x, (*n)[(x + 1) * 4 + (y + 2)].x)) * g_CMAA2_LocalContrastAdaptationAmount;
}

fn ComputeSimpleShapeBlendValues(edges: vec4<f32>, edgesLeft: vec4<f32>, edgesRight: vec4<f32>, edgesTop: vec4<f32>, edgesBottom: vec4<f32>, dontTestShapeValidity: bool) -> vec4<f32> {
    // a 3x3 kernel for higher quality handling of L-based shapes (still rather basic and conservative)
    var fromRight = edges.r;
    var fromBelow = edges.g;
    var fromLeft = edges.b;
    var fromAbove = edges.a;

    var blurCoeff = g_CMAA2_SimpleShapeBlurinessAmount;

    let numberOfEdges = dot(edges, vec4<f32>(1.0));

    let numberOfEdgesAllAround = dot(edgesLeft.bga + edgesRight.rga + edgesTop.rba + edgesBottom.rgb, vec3<f32>(1.0));

    // skip if already tested for before calling this function
    if (!dontTestShapeValidity) {
        // No blur for straight edge
        if (numberOfEdges == 1.0) {
            blurCoeff = 0.0;
        }
        // L-like step shape ( only blur if it's a corner, not if it's two parallel edges)
        if (numberOfEdges == 2.0) {
            blurCoeff *= ((1.0 - fromBelow * fromAbove) * (1.0 - fromRight * fromLeft));
        }
    }

    // L-like step shape
    if (numberOfEdges == 2.0) {
        blurCoeff *= 0.75;

        let k = 0.9;
        fromRight += k * (edges.g * edgesTop.r * (1.0 - edgesLeft.g) + edges.a * edgesBottom.r * (1.0 - edgesLeft.a));
        fromBelow += k * (edges.b * edgesRight.g * (1.0 - edgesTop.b) + edges.r * edgesLeft.g * (1.0 - edgesTop.r));
        fromLeft += k * (edges.a * edgesBottom.b * (1.0 - edgesRight.a) + edges.g * edgesTop.b * (1.0 - edgesRight.g));
        fromAbove += k * (edges.r * edgesLeft.a * (1.0 - edgesBottom.r) + edges.b * edgesRight.a * (1.0 - edgesBottom.b));
    }

    // Dampen the blurring effect when lots of neighbouring edges - additionally preserves text and texture detail
    blurCoeff *= saturate(1.30 - numberOfEdgesAllAround / 10.0);

    return vec4<f32>(fromLeft, fromAbove, fromRight, fromBelow) * blurCoeff;
}

fn LoadEdge(pixelPos: vec2<i32>, offset: vec2<i32>) -> u32 {
    let p = pixelPos + offset;
    // Out of the frame there are no edges (the HLSL read zero there from D3D's robust access).
    if (p.x < 0 || p.y < 0 || p.x >= i32(params.width) || p.y >= i32(params.height)) {
        return 0u;
    }
    let a = u32(p.x) % 2u;
    let edge = edges_buf[u32(p.y) * params.edges_width + u32(p.x) / 2u];
    return (edge >> (a * 4u)) & 0xFu;
}

var<workgroup> g_groupShared2x2FracEdgesH: array<vec4<f32>, 256>;
var<workgroup> g_groupShared2x2FracEdgesV: array<vec4<f32>, 256>;

struct Quad {
    e00: vec2<f32>,
    e10: vec2<f32>,
    e01: vec2<f32>,
    e11: vec2<f32>,
}
fn GroupsharedLoadQuadHV(addr: u32) -> Quad {
    let valH = g_groupShared2x2FracEdgesH[addr];
    let valV = g_groupShared2x2FracEdgesV[addr];
    return Quad(vec2<f32>(valV.x, valH.x), vec2<f32>(valV.y, valH.y), vec2<f32>(valV.z, valH.z), vec2<f32>(valV.w, valH.w));
}

///////////////////////////////////////////////////////////////////////////////////////////////////////////////////////
// Edge detection compute shader

@compute @workgroup_size(16, 16, 1)
fn EdgesColor2x2CS(@builtin(workgroup_id) groupID: vec3<u32>, @builtin(local_invocation_id) groupThreadID: vec3<u32>) {
    // screen position in the input (expanded) kernel (shifted one 2x2 block up/left)
    let pixelPos = (vec2<i32>(groupID.xy) * vec2<i32>(i32(CMAA2_CS_OUTPUT_KERNEL_SIZE_X), i32(CMAA2_CS_OUTPUT_KERNEL_SIZE_Y))
        + vec2<i32>(groupThreadID.xy) - vec2<i32>(1, 1)) * 2;

    let rowStride2x2 = CMAA2_CS_INPUT_KERNEL_SIZE_X;
    let centerAddr2x2 = groupThreadID.x + groupThreadID.y * rowStride2x2;
    let inOutputKernel = !(groupThreadID.x == (CMAA2_CS_INPUT_KERNEL_SIZE_X - 1u) || groupThreadID.x == 0u
        || groupThreadID.y == (CMAA2_CS_INPUT_KERNEL_SIZE_Y - 1u) || groupThreadID.y == 0u);

    var outEdges = vec4<u32>(0u, 0u, 0u, 0u);

    // edge detection, luma computed in place (CMAA2_EDGE_DETECTION_LUMA_PATH 1)
    var pixelLumas: array<f32, 8>;
    for (var i = 0; i < 8; i++) {
        let color = LoadSourceColor(pixelPos, vec2<i32>(i % 3, i / 3));
        pixelLumas[i] = RGBToLumaForEdges(color);
    }
    // ComputeEdgeLuma( x, y, pixelLumas )
    let qe0 = vec2<f32>(abs(pixelLumas[0] - pixelLumas[1]), abs(pixelLumas[0] - pixelLumas[3]));
    let qe1 = vec2<f32>(abs(pixelLumas[1] - pixelLumas[2]), abs(pixelLumas[1] - pixelLumas[4]));
    let qe2 = vec2<f32>(abs(pixelLumas[3] - pixelLumas[4]), abs(pixelLumas[3] - pixelLumas[6]));
    let qe3 = vec2<f32>(abs(pixelLumas[4] - pixelLumas[5]), abs(pixelLumas[4] - pixelLumas[7]));

    g_groupShared2x2FracEdgesV[centerAddr2x2] = vec4<f32>(qe0.x, qe1.x, qe2.x, qe3.x);
    g_groupShared2x2FracEdgesH[centerAddr2x2] = vec4<f32>(qe0.y, qe1.y, qe2.y, qe3.y);

    workgroupBarrier();

    if (inOutputKernel) {
        var topRow = g_groupShared2x2FracEdgesH[centerAddr2x2 - rowStride2x2].zw;   // top row's bottom edge
        var leftColumn = g_groupShared2x2FracEdgesV[centerAddr2x2 - 1u].yw;         // left column's right edge

        let someNonZeroEdges = any((vec4<f32>(qe0, qe1) + vec4<f32>(qe2, qe3) + vec4<f32>(topRow[0], topRow[1], leftColumn[0], leftColumn[1])) != vec4<f32>(0.0));

        if (someNonZeroEdges && pixelPos.x >= 0 && pixelPos.y >= 0) {
            // Clear deferred color list heads to empty (if potentially needed - even though some edges might get culled by
            // local contrast adaptation step below, it's still cheaper to just clear it without additional logic)
            let quad = vec2<u32>(pixelPos) / 2u;
            if (quad.x < params.heads_width && quad.y < (params.height + 1u) / 2u) {
                atomicStore(&work[params.heads_at + quad.y * params.heads_width + quad.x], 0xFFFFFFFFu);
            }

            var ce: array<vec4<f32>, 4>;

            // local contrast adaptation
            var neighbourhood: array<vec2<f32>, 16>;   // [x][y] as [x * 4 + y]

            // load & unpack kernel data from SLM
            let q0 = GroupsharedLoadQuadHV(centerAddr2x2 - rowStride2x2 - 1u);
            neighbourhood[0 * 4 + 0] = q0.e11;
            let q1 = GroupsharedLoadQuadHV(centerAddr2x2 - rowStride2x2);
            neighbourhood[1 * 4 + 0] = q1.e01;
            neighbourhood[2 * 4 + 0] = q1.e11;
            let q2 = GroupsharedLoadQuadHV(centerAddr2x2 - rowStride2x2 + 1u);
            neighbourhood[3 * 4 + 0] = q2.e01;
            let q3 = GroupsharedLoadQuadHV(centerAddr2x2 - 1u);
            neighbourhood[0 * 4 + 1] = q3.e10;
            neighbourhood[0 * 4 + 2] = q3.e11;
            let q4 = GroupsharedLoadQuadHV(centerAddr2x2 + 1u);
            neighbourhood[3 * 4 + 1] = q4.e00;
            neighbourhood[3 * 4 + 2] = q4.e01;
            let q5 = GroupsharedLoadQuadHV(centerAddr2x2 - 1u + rowStride2x2);
            neighbourhood[0 * 4 + 3] = q5.e10;
            let q6 = GroupsharedLoadQuadHV(centerAddr2x2 + rowStride2x2);
            neighbourhood[1 * 4 + 3] = q6.e00;
            neighbourhood[2 * 4 + 3] = q6.e10;
            neighbourhood[1 * 4 + 0].y = topRow[0]; // already in registers
            neighbourhood[2 * 4 + 0].y = topRow[1]; // already in registers
            neighbourhood[0 * 4 + 1].x = leftColumn[0]; // already in registers
            neighbourhood[0 * 4 + 2].x = leftColumn[1]; // already in registers
            neighbourhood[1 * 4 + 1] = qe0; // already in registers
            neighbourhood[2 * 4 + 1] = qe1; // already in registers
            neighbourhood[1 * 4 + 2] = qe2; // already in registers
            neighbourhood[2 * 4 + 2] = qe3; // already in registers

            let t = GetActualEdgeThreshold();
            topRow[0] = select(0.0, 1.0, (topRow[0] - ComputeLocalContrastH(0, -1, &neighbourhood)) > t);
            topRow[1] = select(0.0, 1.0, (topRow[1] - ComputeLocalContrastH(1, -1, &neighbourhood)) > t);
            leftColumn[0] = select(0.0, 1.0, (leftColumn[0] - ComputeLocalContrastV(-1, 0, &neighbourhood)) > t);
            leftColumn[1] = select(0.0, 1.0, (leftColumn[1] - ComputeLocalContrastV(-1, 1, &neighbourhood)) > t);

            ce[0].x = select(0.0, 1.0, (qe0.x - ComputeLocalContrastV(0, 0, &neighbourhood)) > t);
            ce[0].y = select(0.0, 1.0, (qe0.y - ComputeLocalContrastH(0, 0, &neighbourhood)) > t);
            ce[1].x = select(0.0, 1.0, (qe1.x - ComputeLocalContrastV(1, 0, &neighbourhood)) > t);
            ce[1].y = select(0.0, 1.0, (qe1.y - ComputeLocalContrastH(1, 0, &neighbourhood)) > t);
            ce[2].x = select(0.0, 1.0, (qe2.x - ComputeLocalContrastV(0, 1, &neighbourhood)) > t);
            ce[2].y = select(0.0, 1.0, (qe2.y - ComputeLocalContrastH(0, 1, &neighbourhood)) > t);
            ce[3].x = select(0.0, 1.0, (qe3.x - ComputeLocalContrastV(1, 1, &neighbourhood)) > t);
            ce[3].y = select(0.0, 1.0, (qe3.y - ComputeLocalContrastH(1, 1, &neighbourhood)) > t);

            //left
            ce[0].z = leftColumn[0];
            ce[1].z = ce[0].x;
            ce[2].z = leftColumn[1];
            ce[3].z = ce[2].x;

            // top
            ce[0].w = topRow[0];
            ce[1].w = topRow[1];
            ce[2].w = ce[0].y;
            ce[3].w = ce[1].y;

            let qeOffsets = array<vec2<u32>, 4>(vec2<u32>(0u, 0u), vec2<u32>(1u, 0u), vec2<u32>(0u, 1u), vec2<u32>(1u, 1u));
            for (var i = 0u; i < 4u; i++) {
                let localPixelPos = vec2<u32>(pixelPos) + qeOffsets[i];

                let edges = ce[i];

                // if there's at least one two edge corner, this is a candidate for simple or complex shape processing...
                let isCandidate = (edges.x * edges.y + edges.y * edges.z + edges.z * edges.w + edges.w * edges.x) != 0.0;
                if (isCandidate && localPixelPos.x < params.width && localPixelPos.y < params.height) {
                    let counterIndex = atomicAdd(&work[CTRL_SHAPE_CANDIDATES], 1u);
                    if (counterIndex < params.candidates_cap) {
                        atomicStore(&work[params.candidates_at + counterIndex], (localPixelPos.x << 18u) | localPixelPos.y);
                    }
                }

                // Write out edges - we write out all, including empty pixels, to make sure shape detection edge tracing
                // doesn't continue on previous frame's edges that no longer exist.
                outEdges[i] = PackEdges(edges);
            }
        }
    }

    // finally, write the edges!
    if (inOutputKernel && pixelPos.x >= 0 && pixelPos.y >= 0) {
        let ex = u32(pixelPos.x) / 2u;
        let y = u32(pixelPos.y);
        if (ex < params.edges_width) {
            if (y < params.height) {
                edges_buf[y * params.edges_width + ex] = (outEdges[1] << 4u) | outEdges[0];
            }
            if (y + 1u < params.height) {
                edges_buf[(y + 1u) * params.edges_width + ex] = (outEdges[3] << 4u) | outEdges[2];
            }
        }
    }
}

///////////////////////////////////////////////////////////////////////////////////////////////////////////////////////
// Compute shader used to generate DispatchIndirect() control buffer

// Compute dispatch arguments for the DispatchIndirect() that calls ProcessCandidatesCS and DeferredColorApply2x2CS
@compute @workgroup_size(1, 1, 1)
fn ComputeDispatchArgsCS(@builtin(workgroup_id) groupID: vec3<u32>) {
    // activated once on Dispatch( 2, 1, 1 )
    if (groupID.x == 1u) {
        // get current count; check for overflow!
        let shapeCandidateCount = min(atomicLoad(&work[CTRL_SHAPE_CANDIDATES]), params.candidates_cap);

        // write dispatch indirect arguments for ProcessCandidatesCS
        indirect[0] = (shapeCandidateCount + CMAA2_PROCESS_CANDIDATES_NUM_THREADS - 1u) / CMAA2_PROCESS_CANDIDATES_NUM_THREADS;
        indirect[1] = 1u;
        indirect[2] = 1u;

        // write actual number of items to process in ProcessCandidatesCS
        atomicStore(&work[CTRL_ITEMS_TO_PROCESS], shapeCandidateCount);
    }
    // activated once on Dispatch( 1, 2, 1 )
    else if (groupID.y == 1u) {
        // get current count; check for overflow!
        let blendLocationCount = min(atomicLoad(&work[CTRL_BLEND_LOCATIONS]), params.locations_cap);

        // write dispatch indirect arguments for DeferredColorApply2x2CS (CMAA2_DEFERRED_APPLY_THREADGROUP_SWAP)
        indirect[0] = 1u;
        indirect[1] = (blendLocationCount + CMAA2_DEFERRED_APPLY_NUM_THREADS - 1u) / CMAA2_DEFERRED_APPLY_NUM_THREADS;
        indirect[2] = 1u;

        // write actual number of items to process in DeferredColorApply2x2CS
        atomicStore(&work[CTRL_ITEMS_TO_PROCESS], blendLocationCount);

        // clear counters for next frame
        atomicStore(&work[CTRL_SHAPE_CANDIDATES], 0u);
        atomicStore(&work[CTRL_BLEND_LOCATIONS], 0u);
        atomicStore(&work[CTRL_BLEND_ITEMS], 0u);
    }
}

///////////////////////////////////////////////////////////////////////////////////////////////////////////////////////

struct LineLengths {
    left: f32,
    right: f32,
}

fn FindZLineLengths(screenPos: vec2<i32>, horizontal: bool, invertedZShape: bool, stepRight: vec2<i32>) -> LineLengths {
    // Horizontal (vertical is the same, just rotated 90- counter-clockwise)
    // Inverted Z case:              // Normal Z case:
    //   __                          // __
    //  X|                           //  X|
    // --                            //   --
    var maskTraceLeft: u32;
    var maskTraceRight: u32;
    if (horizontal) {
        maskTraceLeft = 0x08u; // tracing top edge
        maskTraceRight = 0x02u; // tracing bottom edge
    } else {
        maskTraceLeft = 0x04u; // tracing left edge
        maskTraceRight = 0x01u; // tracing right edge
    }
    if (invertedZShape) {
        let temp = maskTraceLeft;
        maskTraceLeft = maskTraceRight;
        maskTraceRight = temp;
    }
    let maskLeft = maskTraceLeft;
    let bitsContinueLeft = maskTraceLeft;
    let maskRight = maskTraceRight;
    let bitsContinueRight = maskTraceRight;

    var continueLeft = true;
    var continueRight = true;
    var lineLengthLeft = 1.0;
    var lineLengthRight = 1.0;
    loop {
        let edgeLeft = LoadEdge(screenPos - stepRight * i32(lineLengthLeft), vec2<i32>(0, 0));
        let edgeRight = LoadEdge(screenPos + stepRight * (i32(lineLengthRight) + 1), vec2<i32>(0, 0));

        // stop on encountering 'stopping' edge (as defined by masks)
        continueLeft = continueLeft && ((edgeLeft & maskLeft) == bitsContinueLeft);
        continueRight = continueRight && ((edgeRight & maskRight) == bitsContinueRight);

        lineLengthLeft += select(0.0, 1.0, continueLeft);
        lineLengthRight += select(0.0, 1.0, continueRight);

        var maxLR = max(lineLengthRight, lineLengthLeft);

        // both stopped? cause the search end by setting maxLR to max length.
        if (!continueLeft && !continueRight) {
            maxLR = c_maxLineLength;
        }

        // either the longer one is ahead of the smaller (already stopped) one by more than a factor of x, or both
        // are stopped - end the search.
        if (maxLR >= min(c_maxLineLength, (1.25 * min(lineLengthRight, lineLengthLeft) - 0.25))) {
            break;
        }
    }
    return LineLengths(lineLengthLeft, lineLengthRight);
}

fn CollectBlendZs(screenPos: vec2<u32>, horizontal: bool, invertedZShape: bool, shapeQualityScore: f32, lineLengthLeft: f32, lineLengthRight: f32) -> bool {
    let leftOdd = c_symmetryCorrectionOffset * (lineLengthLeft % 2.0);
    let rightOdd = c_symmetryCorrectionOffset * (lineLengthRight % 2.0);

    let dampenEffect = saturate((lineLengthLeft + lineLengthRight - shapeQualityScore) * c_dampeningEffect);

    let loopFrom = -floor((lineLengthLeft + 1.0) / 2.0) + 1.0;
    let loopTo = floor((lineLengthRight + 1.0) / 2.0);

    let blendItemCount = u32(loopTo - loopFrom + 1.0);
    var itemIndex = atomicAdd(&g_groupSharedBlendItemCount, blendItemCount);
    // safety
    if ((itemIndex + blendItemCount) > CMAA2_BLEND_ITEM_SLM_SIZE) {
        return false;
    }

    let totalLength = (loopTo - loopFrom) + 1.0 - leftOdd - rightOdd;
    let lerpStep = 1.0 / totalLength;

    let lerpFromK = (0.5 - leftOdd - loopFrom) * lerpStep;

    let itemHeader = (screenPos.x << 18u) | screenPos.y;
    let itemValStatic = (select(0u, 1u, horizontal) << 31u) | (select(0u, 1u, invertedZShape) << 30u);

    for (var i = loopFrom; i <= loopTo; i += 1.0) {
        let secondPart = select(0.0, 1.0, i > 0.0);
        let srcOffset = 1.0 - secondPart * 2.0;

        var lerpK = (lerpStep * i + lerpFromK) * srcOffset + secondPart;
        lerpK *= dampenEffect;

        let encodedItem = vec2<u32>(
            itemHeader,
            itemValStatic | (u32(i + 256.0) << 20u) | (u32(srcOffset + 256.0) << 10u) | u32(saturate(lerpK) * 1023.0 + 0.5),
        );
        g_groupSharedBlendItems[itemIndex] = encodedItem;
        itemIndex += 1u;
    }
    return true;
}

fn BlendZs(screenPos: vec2<u32>, horizontal: bool, invertedZShape: bool, shapeQualityScore: f32, lineLengthLeft: f32, lineLengthRight: f32, stepRight: vec2<i32>) {
    var blendDir = select(vec2<i32>(-1, 0), vec2<i32>(0, -1), horizontal);
    if (invertedZShape) {
        blendDir = -blendDir;
    }

    let leftOdd = c_symmetryCorrectionOffset * (lineLengthLeft % 2.0);
    let rightOdd = c_symmetryCorrectionOffset * (lineLengthRight % 2.0);

    let dampenEffect = saturate((lineLengthLeft + lineLengthRight - shapeQualityScore) * c_dampeningEffect);

    let loopFrom = -floor((lineLengthLeft + 1.0) / 2.0) + 1.0;
    let loopTo = floor((lineLengthRight + 1.0) / 2.0);

    let totalLength = (loopTo - loopFrom) + 1.0 - leftOdd - rightOdd;
    let lerpStep = 1.0 / totalLength;

    let lerpFromK = (0.5 - leftOdd - loopFrom) * lerpStep;

    for (var i = loopFrom; i <= loopTo; i += 1.0) {
        let secondPart = select(0.0, 1.0, i > 0.0);
        let srcOffset = 1.0 - secondPart * 2.0;

        var lerpK = (lerpStep * i + lerpFromK) * srcOffset + secondPart;
        lerpK *= dampenEffect;

        let pixelPos = vec2<i32>(screenPos) + stepRight * i32(i);
        if (pixelPos.x < 0 || pixelPos.y < 0 || pixelPos.x >= i32(params.width) || pixelPos.y >= i32(params.height)) {
            continue;
        }

        let colorCenter = LoadSourceColor(pixelPos, vec2<i32>(0, 0));
        let colorFrom = LoadSourceColor(pixelPos + blendDir * i32(srcOffset), vec2<i32>(0, 0));

        let outputColor = mix(colorCenter, colorFrom, vec3<f32>(lerpK));

        StoreColorSample(vec2<u32>(pixelPos), outputColor, true);
    }
}

struct ZScores {
    inverted: f32,
    normal: f32,
}

fn DetectZsHorizontal(edges: vec4<f32>, edgesM1P0: vec4<f32>, edgesP1P0: vec4<f32>, edgesP2P0: vec4<f32>) -> ZScores {
    // Inverted Z case:
    //   __
    //  X|
    // --
    var invertedZScore = edges.r * edges.g * edgesP1P0.a;
    invertedZScore *= 2.0 + ((edgesM1P0.g + edgesP2P0.a)) - (edges.a + edgesP1P0.g) - 0.7 * (edgesP2P0.g + edgesM1P0.a + edges.b + edgesP1P0.r);

    // Normal Z case:
    // __
    //  X|
    //   --
    var normalZScore = edges.r * edges.a * edgesP1P0.g;
    normalZScore *= 2.0 + ((edgesM1P0.a + edgesP2P0.g)) - (edges.g + edgesP1P0.a) - 0.7 * (edgesP2P0.a + edgesM1P0.g + edges.b + edgesP1P0.r);

    return ZScores(invertedZScore, normalZScore);
}

@compute @workgroup_size(128, 1, 1)
fn ProcessCandidatesCS(@builtin(global_invocation_id) dispatchThreadID: vec3<u32>, @builtin(local_invocation_id) groupThreadID: vec3<u32>) {
    if (groupThreadID.x == 0u) {
        atomicStore(&g_groupSharedBlendItemCount, 0u);
    }
    workgroupBarrier();

    let numCandidates = atomicLoad(&work[CTRL_ITEMS_TO_PROCESS]);
    if (dispatchThreadID.x < numCandidates) {
        let pixelID = atomicLoad(&work[params.candidates_at + dispatchThreadID.x]);

        let pixelPosU = vec2<u32>(pixelID >> 18u, pixelID & 0x3FFFu);
        let pixelPos = vec2<i32>(pixelPosU);

        let edgesCenterPacked = LoadEdge(pixelPos, vec2<i32>(0, 0));
        let edges = UnpackEdgesFlt(edgesCenterPacked);
        let edgesLeft = UnpackEdgesFlt(LoadEdge(pixelPos, vec2<i32>(-1, 0)));
        let edgesRight = UnpackEdgesFlt(LoadEdge(pixelPos, vec2<i32>(1, 0)));
        let edgesBottom = UnpackEdgesFlt(LoadEdge(pixelPos, vec2<i32>(0, 1)));
        let edgesTop = UnpackEdgesFlt(LoadEdge(pixelPos, vec2<i32>(0, -1)));

        // simple shapes
        {
            let blendVal = ComputeSimpleShapeBlendValues(edges, edgesLeft, edgesRight, edgesTop, edgesBottom, true);

            let fourWeightSum = dot(blendVal, vec4<f32>(1.0));
            let centerWeight = 1.0 - fourWeightSum;

            var outColor = LoadSourceColor(pixelPos, vec2<i32>(0, 0)) * centerWeight;
            if (blendVal.x > 0.0) {   // from left
                outColor += blendVal.x * LoadSourceColor(pixelPos, vec2<i32>(-1, 0));
            }
            if (blendVal.y > 0.0) {   // from above
                outColor += blendVal.y * LoadSourceColor(pixelPos, vec2<i32>(0, -1));
            }
            if (blendVal.z > 0.0) {   // from right
                outColor += blendVal.z * LoadSourceColor(pixelPos, vec2<i32>(1, 0));
            }
            if (blendVal.w > 0.0) {   // from below
                outColor += blendVal.w * LoadSourceColor(pixelPos, vec2<i32>(0, 1));
            }

            StoreColorSample(pixelPosU, outColor, false);
        }

        // complex shapes - detect
        {
            var maxScore: f32;
            var horizontal = true;
            var invertedZ = false;

            // horizontal
            {
                let edgesM1P0 = edgesLeft;
                let edgesP1P0 = edgesRight;
                let edgesP2P0 = UnpackEdgesFlt(LoadEdge(pixelPos, vec2<i32>(2, 0)));

                let z = DetectZsHorizontal(edges, edgesM1P0, edgesP1P0, edgesP2P0);
                maxScore = max(z.inverted, z.normal);

                if (maxScore > 0.0) {
                    invertedZ = z.inverted > z.normal;
                }
            }

            // vertical
            {
                // Reuse the same code for vertical (used for horizontal above), but rotate input data 90 degrees
                // counter-clockwise, so that: left becomes bottom, top becomes left, right becomes top, bottom becomes
                // right; we also have to rotate edges, thus .argb
                let edgesM1P0 = edgesBottom;
                let edgesP1P0 = edgesTop;
                let edgesP2P0 = UnpackEdgesFlt(LoadEdge(pixelPos, vec2<i32>(0, -2)));

                let z = DetectZsHorizontal(edges.argb, edgesM1P0.argb, edgesP1P0.argb, edgesP2P0.argb);
                let vertScore = max(z.inverted, z.normal);

                if (vertScore > maxScore) {
                    maxScore = vertScore;
                    horizontal = false;
                    invertedZ = z.inverted > z.normal;
                }
            }

            if (maxScore > 0.0) {
                // 0 - best quality, 1 - some edges missing but ok, 2 & 3 - dubious but better than nothing
                let shapeQualityScore = floor(clamp(4.0 - maxScore, 0.0, 3.0));

                let stepRight = select(vec2<i32>(0, -1), vec2<i32>(1, 0), horizontal);
                let lengths = FindZLineLengths(pixelPos, horizontal, invertedZ, stepRight);

                let lineLengthLeft = lengths.left - shapeQualityScore;
                let lineLengthRight = lengths.right - shapeQualityScore;

                if ((lineLengthLeft + lineLengthRight) >= 5.0) {
                    // try adding to SLM but fall back to in-place processing if full (which only really happens in synthetic test cases)
                    if (!CollectBlendZs(pixelPosU, horizontal, invertedZ, shapeQualityScore, lineLengthLeft, lineLengthRight)) {
                        BlendZs(pixelPosU, horizontal, invertedZ, shapeQualityScore, lineLengthLeft, lineLengthRight, stepRight);
                    }
                }
            }
        }
    }

    workgroupBarrier();

    let totalItemCount = min(CMAA2_BLEND_ITEM_SLM_SIZE, atomicLoad(&g_groupSharedBlendItemCount));

    // spread items into waves
    let loops = (totalItemCount + (CMAA2_PROCESS_CANDIDATES_NUM_THREADS - 1u) - groupThreadID.x) / CMAA2_PROCESS_CANDIDATES_NUM_THREADS;

    for (var loop_i = 0u; loop_i < loops; loop_i++) {
        let index = loop_i * CMAA2_PROCESS_CANDIDATES_NUM_THREADS + groupThreadID.x;

        let itemVal = g_groupSharedBlendItems[index];

        let startingPos = vec2<i32>(i32(itemVal.x >> 18u), i32(itemVal.x & 0x3FFFu));

        let itemHorizontal = ((itemVal.y >> 31u) & 1u) != 0u;
        let itemInvertedZ = ((itemVal.y >> 30u) & 1u) != 0u;
        let itemStepIndex = i32((itemVal.y >> 20u) & 0x3FFu) - 256;
        let itemSrcOffset = i32((itemVal.y >> 10u) & 0x3FFu) - 256;
        let itemLerpK = f32(itemVal.y & 0x3FFu) / 1023.0;

        let itemStepRight = select(vec2<i32>(0, -1), vec2<i32>(1, 0), itemHorizontal);
        var itemBlendDir = select(vec2<i32>(-1, 0), vec2<i32>(0, -1), itemHorizontal);
        if (itemInvertedZ) {
            itemBlendDir = -itemBlendDir;
        }

        let itemPixelPos = startingPos + itemStepRight * itemStepIndex;
        if (itemPixelPos.x < 0 || itemPixelPos.y < 0 || itemPixelPos.x >= i32(params.width) || itemPixelPos.y >= i32(params.height)) {
            continue;
        }

        let colorCenter = LoadSourceColor(itemPixelPos, vec2<i32>(0, 0));
        let colorFrom = LoadSourceColor(itemPixelPos + itemBlendDir * itemSrcOffset, vec2<i32>(0, 0));

        let outputColor = mix(colorCenter, colorFrom, vec3<f32>(itemLerpK));

        StoreColorSample(vec2<u32>(itemPixelPos), outputColor, true);
    }
}

// CMAA2_DEFERRED_APPLY_THREADGROUP_SWAP
@compute @workgroup_size(4, 32, 1)
fn DeferredColorApply2x2CS(@builtin(global_invocation_id) dispatchThreadID: vec3<u32>, @builtin(local_invocation_id) groupThreadID: vec3<u32>) {
    let numCandidates = atomicLoad(&work[CTRL_ITEMS_TO_PROCESS]);
    let currentCandidate = dispatchThreadID.y;
    let currentQuadOffsetXY = groupThreadID.x;

    if (currentCandidate >= numCandidates) {
        return;
    }

    let pixelID = atomicLoad(&work[params.locations_at + currentCandidate]);
    let quadPos = vec2<u32>(pixelID >> 16u, pixelID & 0xFFFFu);
    let qeOffsets = array<vec2<u32>, 4>(vec2<u32>(0u, 0u), vec2<u32>(1u, 0u), vec2<u32>(0u, 1u), vec2<u32>(1u, 1u));
    let pixelPos = quadPos * 2u + qeOffsets[currentQuadOffsetXY];

    var counterIndexWithHeader = atomicLoad(&work[params.heads_at + quadPos.y * params.heads_width + quadPos.x]);

    var outColors = vec4<f32>(0.0);

    let maxLoops = 32u;   // do the loop to prevent bad data hanging the GPU
    for (var i = 0u; (counterIndexWithHeader != 0xFFFFFFFFu) && (i < maxLoops); i++) {
        // decode item-specific info: {2 bits for 2x2 quad location}, {3 bits for MSAA sample index}, {1 bit for isComplexShape flag}, {26 bits for address}
        let offsetXY = (counterIndexWithHeader >> 30u) & 0x03u;
        let isComplexShape = ((counterIndexWithHeader >> 26u) & 0x01u) != 0u;

        let address = counterIndexWithHeader & ((1u << 26u) - 1u);
        if (address >= params.items_cap) {
            break;
        }
        let val = items[address];

        counterIndexWithHeader = val.x;

        if (offsetXY == currentQuadOffsetXY) {
            let color = InternalUnpackColor(val.y);
            let weight = 0.8 + 1.0 * select(0.0, 1.0, isComplexShape);
            outColors += vec4<f32>(color * weight, weight);
        }
    }

    if (outColors.a == 0.0) {
        return;
    }
    if (pixelPos.x >= params.width || pixelPos.y >= params.height) {
        return;
    }

    FinalUAVStore(pixelPos, outColors.rgb / outColors.a);
}
