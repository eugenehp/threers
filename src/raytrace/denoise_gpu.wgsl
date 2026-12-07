// The trained denoiser's forward pass on the GPU (`denoise_gpu.rs`): one
// kernel, a 3x3 convolution, run twelve times a tile. Everything else the
// network does is folded into how a convolution reads its input, so no pass
// is spent copying: average pooling (input A at twice the resolution, read as
// 2x2 means), nearest upsampling (at half, read at half the coordinate), and
// the skip concatenation (a second input B whose channels follow A's in the
// weights). ReLU and the residual add are on the way out.
//
// Planar layout, as `denoise_net.rs`: channel c of an activation of `w × h`
// at `offset + c·w·h`. Zero padding outside the tile.

struct Params {
    // output width, height; input A channels; input B channels (0 for none)
    w: u32,
    h: u32,
    in_a: u32,
    in_b: u32,
    // output channels; input A mode: 0 as is, 1 pooled, 2 upsampled; ReLU;
    // where the residual's input is (0xffffffff for none)
    out_ch: u32,
    mode_a: u32,
    relu: u32,
    residual: u32,
    // offsets into the arena of A, B and the output; offset of the weights
    off_a: u32,
    off_b: u32,
    off_out: u32,
    off_w: u32,
};

@group(0) @binding(0) var<uniform> p: Params;
// Each convolution's weights transposed for this kernel: input channel, then
// tap, then output channels four to a vec4, padded to a multiple of 16
// (`GpuDenoiser::new`). `off_w` counts vec4s.
@group(0) @binding(1) var<storage, read> weights: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read_write> arena: array<f32>;

// Input A's channel c at output pixel (x, y), its mode applied; 0 outside.
fn read_a(c: u32, x: i32, y: i32) -> f32 {
    if (x < 0 || y < 0 || x >= i32(p.w) || y >= i32(p.h)) {
        return 0.0;
    }
    if (p.mode_a == 1u) {
        let sw = p.w * 2u;
        let base = p.off_a + c * sw * p.h * 2u + u32(y) * 2u * sw + u32(x) * 2u;
        return 0.25 * (arena[base] + arena[base + 1u] + arena[base + sw] + arena[base + sw + 1u]);
    }
    if (p.mode_a == 2u) {
        let sw = p.w / 2u;
        let sh = p.h / 2u;
        return arena[p.off_a + c * sw * sh + (u32(y) / 2u) * sw + u32(x) / 2u];
    }
    return arena[p.off_a + c * p.w * p.h + u32(y) * p.w + u32(x)];
}

fn read_b(c: u32, x: i32, y: i32) -> f32 {
    if (x < 0 || y < 0 || x >= i32(p.w) || y >= i32(p.h)) {
        return 0.0;
    }
    return arena[p.off_b + c * p.w * p.h + u32(y) * p.w + u32(x)];
}

// Input channel `c` of the stack (A then B) at (x, y); 0 outside.
fn read_in(c: u32, x: i32, y: i32) -> f32 {
    if (c < p.in_a) {
        return read_a(c, x, y);
    }
    return read_b(c - p.in_a, x, y);
}

// The workgroup's 10×10 patch of one input channel: its 8×8 pixels and the
// one-pixel ring the taps reach.
var<workgroup> tile_in: array<f32, 100>;

// One output pixel, sixteen output channels at a time: an input channel is
// read into the workgroup's patch once and its taps come from there, and four
// output channels' weights are one load. Every invocation runs to the end, so
// the barriers are reached in uniform control flow; those past the tile's
// edge only help load.
@compute @workgroup_size(8, 8, 1)
fn conv(
    @builtin(global_invocation_id) gid: vec3<u32>,
    @builtin(local_invocation_index) li: u32,
    @builtin(workgroup_id) wg: vec3<u32>,
) {
    let x = i32(gid.x);
    let y = i32(gid.y);
    let inside = gid.x < p.w && gid.y < p.h;
    let oc0 = gid.z * 16u;
    let n_in = p.in_a + p.in_b;
    // vec4s of weights per tap: the output channels padded to 16.
    let groups = (p.out_ch + 15u) / 16u * 4u;
    let g0 = gid.z * 4u;
    let ox = i32(wg.x * 8u) - 1;
    let oy = i32(wg.y * 8u) - 1;
    let lx = i32(li % 8u);
    let ly = i32(li / 8u);
    var a0 = vec4<f32>(0.0);
    var a1 = vec4<f32>(0.0);
    var a2 = vec4<f32>(0.0);
    var a3 = vec4<f32>(0.0);
    for (var ic = 0u; ic < n_in; ic = ic + 1u) {
        for (var k = li; k < 100u; k = k + 64u) {
            tile_in[k] = read_in(ic, ox + i32(k % 10u), oy + i32(k / 10u));
        }
        workgroupBarrier();
        var wi = p.off_w + ic * 9u * groups + g0;
        for (var k = 0; k < 9; k = k + 1) {
            let v = tile_in[(ly + k / 3) * 10 + lx + k % 3];
            a0 = a0 + weights[wi] * v;
            a1 = a1 + weights[wi + 1u] * v;
            a2 = a2 + weights[wi + 2u] * v;
            a3 = a3 + weights[wi + 3u] * v;
            wi = wi + groups;
        }
        workgroupBarrier();
    }
    if (!inside) {
        return;
    }
    let plane = p.w * p.h;
    let px = gid.y * p.w + gid.x;
    var acc = array<vec4<f32>, 4>(a0, a1, a2, a3);
    for (var j = 0u; j < 16u; j = j + 1u) {
        let oc = oc0 + j;
        if (oc >= p.out_ch) {
            break;
        }
        var v = acc[j / 4u][j % 4u];
        if (p.relu != 0u) {
            v = max(v, 0.0);
        }
        if (p.residual != 0xffffffffu) {
            v = v + arena[p.residual + oc * plane + px];
        }
        arena[p.off_out + oc * plane + px] = v;
    }
}
