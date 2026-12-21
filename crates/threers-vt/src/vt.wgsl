// Virtual texture sampling, for a shader with the page table and the atlas
// bound. `p0` is (size, tile, border, mips) and `p1` (atlas width, atlas
// height, lod bias, 0) in texels, as threers's `VirtualTexture::params` gives
// them.

// The mip the hardware would pick at `uv`, plus the bias. Call in uniform
// control flow: it takes derivatives.
fn vt_lod(uv: vec2<f32>, p0: vec4<f32>, p1: vec4<f32>) -> f32 {
    let t = uv * p0.x;
    let d = max(dot(dpdx(t), dpdx(t)), dot(dpdy(t), dpdy(t)));
    return clamp(0.5 * log2(max(d, 1e-12)) + p1.z, 0.0, p0.w - 1.0);
}

// Bilinear filtering at atlas texel coordinate `px`, from four exact loads.
// Not a sampler: an anisotropic one reaches past a page's border into the
// next slot, and the renderer's is anisotropic. With a border of at least
// one texel the four stay inside the page's own square.
fn vt_bilinear(atlas: texture_2d<f32>, px: vec2<f32>) -> vec4<f32> {
    let p = px - 0.5;
    let i = vec2<i32>(floor(p));
    let f = p - floor(p);
    let a = textureLoad(atlas, i, 0);
    let b = textureLoad(atlas, i + vec2<i32>(1, 0), 0);
    let c = textureLoad(atlas, i + vec2<i32>(0, 1), 0);
    let d = textureLoad(atlas, i + vec2<i32>(1, 1), 0);
    return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}

// The texture at `uv` (wrapped), filtered at whole mip `mip`, from the
// finest page of the atlas that covers it.
fn vt_read(table: texture_2d<f32>, atlas: texture_2d<f32>,
           uv: vec2<f32>, mip: u32, p0: vec4<f32>) -> vec4<f32> {
    let w = fract(uv);
    let pages = max(u32(p0.x / p0.y) >> mip, 1u);
    let page = min(vec2<u32>(w * f32(pages)), vec2<u32>(pages - 1u));
    let e = textureLoad(table, page, i32(mip)) * 255.0 + 0.5;
    let held = u32(e.z);
    // Texels across the page that is there, at its own mip.
    let texels = p0.x / f32(1u << held);
    let at = w * texels;
    let corner = floor(at / p0.y) * p0.y;
    let slot = p0.y + 2.0 * p0.z;
    return vt_bilinear(atlas, floor(e.xy) * slot + p0.z + (at - corner));
}

// Trilinear filtering of the virtual texture: `table` and `atlas` as bound,
// `lod` from `vt_lod`.
fn vt_sample(table: texture_2d<f32>, atlas: texture_2d<f32>,
             uv: vec2<f32>, lod: f32, p0: vec4<f32>) -> vec4<f32> {
    let m = u32(floor(lod));
    let a = vt_read(table, atlas, uv, m, p0);
    let top = u32(p0.w) - 1u;
    let b = vt_read(table, atlas, uv, min(m + 1u, top), p0);
    return mix(a, b, lod - floor(lod));
}

// The feedback texel for `uv` at `lod`: the page that would serve it best,
// encoded as `threers_vt::encode` does. Write it to an Rgba8Unorm target.
fn vt_feedback(uv: vec2<f32>, lod: f32, p0: vec4<f32>) -> vec4<f32> {
    let mip = u32(floor(lod));
    let pages = max(u32(p0.x / p0.y) >> mip, 1u);
    let page = min(vec2<u32>(fract(uv) * f32(pages)), vec2<u32>(pages - 1u));
    let b = ((page.x >> 8u) & 15u) | (((page.y >> 8u) & 15u) << 4u);
    return vec4<f32>(f32(page.x & 255u), f32(page.y & 255u), f32(b), f32(128u | mip)) / 255.0;
}

// What to write so that an sRGB target stores `c` exactly: its decoding.
// The feedback image is read back as bytes, and the store encodes.
fn vt_unencode(c: vec3<f32>) -> vec3<f32> {
    return select(pow((c + 0.055) / 1.055, vec3<f32>(2.4)), c / 12.92, c <= vec3<f32>(0.04045));
}
