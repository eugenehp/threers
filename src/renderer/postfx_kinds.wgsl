
// ---------------------------------------------------------------------------
// Post-fx kinds 40 and up: the shaders of three.js r165's post-processing
// passes, ported for the composer in `crate::postprocessing` and run through
// `Renderer::run_postfx`. Appended to POSTFX_SHADER, so every binding and
// helper above is in scope; `postfx_fragment` hands kinds >= 40 to
// `postfx_fragment_ext` at the bottom.
//
// Conventions, the same for every kind here:
//
// * `uv` is texture space (v = 0 at the top row). A three.js shader's `vUv`
//   is GL's (v = 0 at the bottom); a port that does arithmetic in `vUv` — an
//   edge walk, a ring of samples, `gl_FragCoord` — works in `gl_uv(uv)` and
//   converts back with `gl_uv` for each fetch of a rendered target. Data
//   textures (SMAA's tables, a LUT) are uploaded row 0 first, which is where
//   GL puts row 0 too, so their coordinates are used as they are.
// * Inputs are linear: `run_postfx` binds every target through a view that
//   decodes, so a half-float and an 8-bit target read alike.
// * What a kind returns is three.js's `gl_FragColor`. Into a float target
//   that is stored as is. Onto the display a `ShaderMaterial` writes it
//   clamped and unconverted (`fx_raw`), and a `MeshBasicMaterial` — or a
//   shader that includes `colorspace_fragment` — converts to sRGB first
//   (`fx_display`).
// ---------------------------------------------------------------------------


fn fx_raw(c: vec4<f32>) -> vec4<f32> {
    if (postfx_linear_out()) {
        return c;
    }
    return clamp(c, vec4<f32>(0.0), vec4<f32>(1.0));
}

fn fx_display(c: vec4<f32>) -> vec4<f32> {
    if (postfx_linear_out()) {
        return c;
    }
    return vec4<f32>(postfx_srgb_encode(c.rgb), clamp(c.a, 0.0, 1.0));
}

// `input_tex` at a texture-space position, filtered.
fn fx_tex(uv: vec2<f32>) -> vec4<f32> {
    return textureSampleLevel(input_tex, input_sampler, uv, 0.0);
}

// `input_tex` at a GL `vUv` position, filtered.
fn fx_tex_gl(p: vec2<f32>) -> vec4<f32> {
    return textureSampleLevel(input_tex, input_sampler, gl_uv(p), 0.0);
}

// `input_tex` with nearest filtering, for a three.js target whose texture is
// `NearestFilter`: the texel under `uv`.
fn fx_load(uv: vec2<f32>) -> vec4<f32> {
    let dim = textureDimensions(input_tex, 0);
    let c = clamp(
        vec2<i32>(floor(uv * vec2<f32>(dim))),
        vec2<i32>(0),
        vec2<i32>(i32(dim.x) - 1, i32(dim.y) - 1),
    );
    return textureLoad(input_tex, c, 0);
}

// `depth_tex` / `normal_tex` read through the aux sampler.
fn fx_depth_tex(uv: vec2<f32>) -> vec4<f32> {
    return textureSampleLevel(depth_tex, depth_sampler, uv, 0.0);
}

fn fx_normal_tex(uv: vec2<f32>) -> vec4<f32> {
    return textureSampleLevel(normal_tex, depth_sampler, uv, 0.0);
}

// The hardware depth bound as `hw_depth_tex`, at a texture-space position.
fn fx_hw_depth(uv: vec2<f32>) -> f32 {
    return sample_postfx_depth(uv, true);
}

// A second depth buffer, bound in the `noise_tex` slot: the texel under
// `uv`, sampled nearest at its centre (see `sample_postfx_depth` for why a
// sample rather than a fetch).
fn fx_noise_depth(uv: vec2<f32>) -> f32 {
    let dim = textureDimensions(noise_tex, 0);
    let c = clamp(
        vec2<i32>(uv * vec2<f32>(dim)),
        vec2<i32>(0),
        vec2<i32>(i32(dim.x) - 1, i32(dim.y) - 1),
    );
    let centre = (vec2<f32>(c) + vec2<f32>(0.5)) / vec2<f32>(dim);
    let d = textureSampleLevel(noise_tex, noise_sampler, centre, 0.0).r;
    // The renderer drew it too: reversed with bit 16, like `hw_depth_tex`.
    return select(d, 1.0 - d, postfx_flag(16u));
}

// One float of the uniform weight array, four to a `vec4`.
fn fx_weight(i: u32) -> f32 {
    let v = ssao_kernel_buf.samples[i / 4u];
    let j = i % 4u;
    if (j == 0u) { return v.x; }
    if (j == 1u) { return v.y; }
    if (j == 2u) { return v.z; }
    return v.w;
}

// three.js `common` `rand`: the `mod(dt, PI)` variant.
fn fx_three_rand(uv: vec2<f32>) -> f32 {
    let dt = dot(uv, vec2<f32>(12.9898, 78.233));
    let sn = dt - 3.141592653589793 * floor(dt / 3.141592653589793);
    return fract(sin(sn) * 43758.5453);
}

fn fx_view_z(depth: f32, near: f32, far: f32, perspective: bool) -> f32 {
    if (perspective) {
        return perspective_depth_to_view_z(depth, near, far);
    }
    // three.js `orthographicDepthToViewZ`.
    return depth * (near - far) - near;
}

// An 8-bit `UnsignedByteType` target's storage: three.js's SSR targets are
// those, and their reflections are quantized in them.
fn fx_q8(c: vec4<f32>) -> vec4<f32> {
    return floor(clamp(c, vec4<f32>(0.0), vec4<f32>(1.0)) * 255.0 + vec4<f32>(0.5)) / 255.0;
}

// ---- 40, 41: copies ------------------------------------------------------

// 40: CopyShader, `opacity * texel` (params2.x = opacity).
fn fx_copy(uv: vec2<f32>) -> vec4<f32> {
    return fx_raw(fx_tex(uv) * u.params2.x);
}

// 41: a MeshBasicMaterial copy — the map, alpha times params2.x, into the
// output colour space.
fn fx_basic_copy(uv: vec2<f32>) -> vec4<f32> {
    let t = fx_tex(uv);
    return fx_display(vec4<f32>(t.rgb, t.a * u.params2.x));
}

// ---- 42-44: UnrealBloomPass ----------------------------------------------

// 42: LuminosityHighPassShader. params2: threshold, smoothWidth,
// defaultOpacity; params3.rgb: defaultColor.
fn fx_luminosity_high_pass(uv: vec2<f32>) -> vec4<f32> {
    let texel = fx_tex(uv);
    let v = dot(texel.xyz, vec3<f32>(0.299, 0.587, 0.114));
    let output_color = vec4<f32>(u.params3.xyz, u.params2.z);
    let alpha = smoothstep(u.params2.x, u.params2.x + u.params2.y, v);
    return fx_raw(mix(output_color, texel, alpha));
}

// 43: UnrealBloomPass's separable blur. params2: KERNEL_RADIUS, direction;
// `invSize` is the output's (each mip blurs at its own size).
fn fx_bloom_blur(uv: vec2<f32>, res: vec2<f32>) -> vec4<f32> {
    let kernel = i32(u.params2.x + 0.5);
    let kf = f32(kernel);
    let direction = u.params2.yz;
    let inv_size = 1.0 / res;
    var weight_sum = 0.39894 / kf;
    var diffuse_sum = fx_tex(uv).rgb * weight_sum;
    // params2.w: tap reach in sigmas. 0/1 is three.js (cut at 1σ: nearly flat weights, so a
    // bright point blurs into a square); 3 samples the same Gaussian out to 3σ, which is round.
    let taps = kernel * max(1, i32(u.params2.w + 0.5));
    for (var i: i32 = 1; i < taps; i = i + 1) {
        let x = f32(i);
        let w = 0.39894 * exp(-0.5 * x * x / (kf * kf)) / kf;
        // Symmetric, so the GL +y needs no flip.
        let uv_offset = direction * inv_size * x;
        let sample1 = fx_tex(uv + uv_offset).rgb;
        let sample2 = fx_tex(uv - uv_offset).rgb;
        diffuse_sum = diffuse_sum + (sample1 + sample2) * w;
        weight_sum = weight_sum + 2.0 * w;
    }
    return fx_raw(vec4<f32>(diffuse_sum / weight_sum, 1.0));
}

// 44: UnrealBloomPass's composite, a few mips at a time: params2.z is the
// first mip, params2.w how many (at most three: `input_tex`, `depth_tex`,
// `normal_tex`). The weight array holds (tint, bloomFactor) per mip;
// params2.xy = bloomStrength, bloomRadius.
fn fx_bloom_composite(uv: vec2<f32>) -> vec4<f32> {
    let first = u32(u.params2.z + 0.5);
    let count = u32(u.params2.w + 0.5);
    // count 0: `preserveAlpha`'s final add. The colour is what AddAlpha would add (rgb · a);
    // the alpha is the glow's own coverage, so pixels without glow stay transparent. Drawn
    // with plain additive blending.
    if (count == 0u) {
        // fx_raw first, as the default path's copy does: onto the display that clamps the
        // composite (alpha included) before the blend multiplies by alpha
        let c = fx_raw(fx_tex(uv));
        let rgb = c.rgb * c.a;
        return fx_raw(vec4<f32>(rgb, clamp(max(rgb.r, max(rgb.g, rgb.b)), 0.0, 1.0)));
    }
    var acc = vec4<f32>(0.0);
    for (var j: u32 = 0u; j < 3u; j = j + 1u) {
        if (j >= count) {
            break;
        }
        let k = ssao_kernel_buf.samples[first + j];
        let factor = mix(k.w, 1.2 - k.w, u.params2.y);
        var t = fx_tex(uv);
        if (j == 1u) {
            t = fx_depth_tex(uv);
        } else if (j == 2u) {
            t = fx_normal_tex(uv);
        }
        acc = acc + factor * vec4<f32>(k.xyz, 1.0) * t;
    }
    return fx_raw(u.params2.x * acc);
}

// ---- 45, 46: BloomPass ---------------------------------------------------

// 45: ConvolutionShader. params2: uImageIncrement (GL units), KERNEL_SIZE;
// the kernel in the weight array.
fn fx_convolution(uv: vec2<f32>) -> vec4<f32> {
    let increment = u.params2.xy;
    let n = i32(u.params2.z + 0.5);
    var coord = gl_uv(uv) - ((f32(n) - 1.0) / 2.0) * increment;
    var sum = vec4<f32>(0.0);
    for (var i: i32 = 0; i < n; i = i + 1) {
        sum = sum + fx_tex_gl(coord) * fx_weight(u32(i));
        coord = coord + increment;
    }
    return fx_raw(sum);
}

// 46: BloomPass's CombineShader, `strength * texel`.
fn fx_combine(uv: vec2<f32>) -> vec4<f32> {
    return fx_raw(u.params2.x * fx_tex(uv));
}

// ---- 47: AfterimagePass --------------------------------------------------

// 47: AfterimageShader. `input_tex` is tNew, `normal_tex` tOld; params2.x =
// damp.
fn fx_afterimage(uv: vec2<f32>) -> vec4<f32> {
    var texel_old = fx_normal_tex(uv);
    let texel_new = fx_tex(uv);
    texel_old = texel_old * (u.params2.x * max(sign(texel_old - vec4<f32>(0.1)), vec4<f32>(0.0)));
    return fx_raw(max(texel_new, texel_old));
}

// ---- 48-51: OutlinePass --------------------------------------------------

// 48: the selection mask. three.js renders the selected objects with a
// material comparing each fragment's view depth against a depth pass of
// everything else; here the two depth buffers are compared directly — the
// non-selected objects' as `hw_depth_tex`, the selected ones' in `noise_tex`.
// White where nothing is selected (the cleared mask), else
// `(0, hidden, 1, 1)`.
fn fx_outline_mask(uv: vec2<f32>) -> vec4<f32> {
    let selected = fx_noise_depth(uv);
    if (selected >= 1.0) {
        return vec4<f32>(1.0);
    }
    let others = fx_hw_depth(uv);
    let hidden = select(0.0, 1.0, selected > others);
    return vec4<f32>(0.0, hidden, 1.0, 1.0);
}

// 49: OutlinePass's edge detection. params2.rgb: visibleEdgeColor,
// params3.rgb: hiddenEdgeColor; `texSize` is the output's.
fn fx_outline_edge(uv: vec2<f32>, res: vec2<f32>) -> vec4<f32> {
    let inv_size = 1.0 / res;
    let c1 = fx_tex(uv + vec2<f32>(inv_size.x, 0.0));
    let c2 = fx_tex(uv - vec2<f32>(inv_size.x, 0.0));
    let c3 = fx_tex(uv + vec2<f32>(0.0, inv_size.y));
    let c4 = fx_tex(uv - vec2<f32>(0.0, inv_size.y));
    let diff1 = (c1.r - c2.r) * 0.5;
    let diff2 = (c3.r - c4.r) * 0.5;
    let d = length(vec2<f32>(diff1, diff2));
    let a1 = min(c1.g, c2.g);
    let a2 = min(c3.g, c4.g);
    let visibility = min(a1, a2);
    let edge_color = select(u.params3.rgb, u.params2.rgb, 1.0 - visibility > 0.001);
    return fx_raw(vec4<f32>(edge_color, 1.0) * vec4<f32>(d));
}

// 50: OutlinePass's separable blur. params2: kernelRadius, direction,
// MAX_RADIUS; `texSize` is the output's.
fn fx_outline_blur(uv: vec2<f32>, res: vec2<f32>) -> vec4<f32> {
    let kernel_radius = u.params2.x;
    let direction = u.params2.yz;
    let max_radius = i32(u.params2.w + 0.5);
    let inv_size = 1.0 / res;
    let sigma = kernel_radius / 2.0;
    var weight_sum = outline_gaussian_pdf(0.0, sigma);
    var diffuse_sum = fx_tex(uv) * weight_sum;
    let delta = direction * inv_size * kernel_radius / f32(max_radius);
    var uv_offset = delta;
    for (var i: i32 = 1; i <= max_radius; i = i + 1) {
        let x = kernel_radius * f32(i) / f32(max_radius);
        let w = outline_gaussian_pdf(x, sigma);
        diffuse_sum = diffuse_sum + (fx_tex(uv + uv_offset) + fx_tex(uv - uv_offset)) * w;
        weight_sum = weight_sum + 2.0 * w;
        uv_offset = uv_offset + delta;
    }
    return fx_raw(diffuse_sum / weight_sum);
}

// 51: OutlinePass's overlay. `input_tex`: edgeTexture1, `depth_tex`:
// edgeTexture2, `normal_tex`: maskTexture, `noise_tex`: patternTexture;
// params2: edgeStrength, edgeGlow, usePatternTexture.
fn fx_outline_overlay(uv: vec2<f32>) -> vec4<f32> {
    let edge_value1 = fx_tex(uv);
    let edge_value2 = fx_depth_tex(uv);
    let mask_color = fx_normal_tex(uv);
    let pattern_color = textureSampleLevel(noise_tex, noise_sampler, gl_uv(6.0 * gl_uv(uv)), 0.0);
    let visibility = select(0.5, 1.0, 1.0 - mask_color.g > 0.0);
    let edge_value = edge_value1 + edge_value2 * u.params2.y;
    var final_color = u.params2.x * mask_color.r * edge_value;
    if (u.params2.z > 0.5) {
        final_color = final_color + vec4<f32>(visibility * (1.0 - mask_color.r) * (1.0 - pattern_color.r));
    }
    return fx_raw(final_color);
}

// ---- 52: linear depth (SSAODepthShader / SSRDepthShader) ------------------

// 52: `1 - linear depth` of `hw_depth_tex`. params2.x > 0.5 first rounds the
// depth to 16 bits — SSRPass's depth texture is `UnsignedShortType`.
fn fx_depth_view(uv: vec2<f32>) -> vec4<f32> {
    var depth = fx_hw_depth(uv);
    if (u.params2.x > 0.5) {
        depth = floor(depth * 65535.0 + 0.5) / 65535.0;
    }
    let view_z = perspective_depth_to_view_z(depth, u.ssao0.x, u.ssao0.y);
    let lin = view_z_to_ortho_depth(view_z, u.ssao0.x, u.ssao0.y);
    return fx_raw(vec4<f32>(vec3<f32>(1.0 - lin), 1.0));
}

// ---- 53, 54: SAOPass -----------------------------------------------------

// 53: DepthLimitedBlurShader (DEPTH_PACKING 0). params2: KERNEL_RADIUS,
// direction (pixels), depthCutoff; params3.x: perspective camera; the
// weights in the weight array. A discarded fragment keeps the white the pass
// clears to.
fn fx_depth_limited_blur(uv: vec2<f32>, res: vec2<f32>) -> vec4<f32> {
    let near = u.ssao0.x;
    let far = u.ssao0.y;
    let perspective = u.params3.x > 0.5;
    let p = gl_uv(uv);
    let depth = fx_hw_depth(uv);
    if (depth >= 1.0 - 1e-6) {
        return fx_raw(vec4<f32>(1.0));
    }
    let center_view_z = -fx_view_z(depth, near, far, perspective);
    var r_break = false;
    var l_break = false;
    let kernel = i32(u.params2.x + 0.5);
    let direction = u.params2.yz;
    let cutoff = u.params2.w;
    let inv_size = 1.0 / res;
    var weight_sum = fx_weight(0u);
    var diffuse_sum = fx_tex(uv) * weight_sum;
    for (var i: i32 = 1; i <= kernel; i = i + 1) {
        let sample_weight = fx_weight(u32(i));
        let sample_offset = direction * f32(i) * inv_size;
        var sample_uv = p + sample_offset;
        var view_z = -fx_view_z(fx_hw_depth(gl_uv(sample_uv)), near, far, perspective);
        if (abs(view_z - center_view_z) > cutoff) {
            r_break = true;
        }
        if (!r_break) {
            diffuse_sum = diffuse_sum + fx_tex_gl(sample_uv) * sample_weight;
            weight_sum = weight_sum + sample_weight;
        }
        sample_uv = p - sample_offset;
        view_z = -fx_view_z(fx_hw_depth(gl_uv(sample_uv)), near, far, perspective);
        if (abs(view_z - center_view_z) > cutoff) {
            l_break = true;
        }
        if (!l_break) {
            diffuse_sum = diffuse_sum + fx_tex_gl(sample_uv) * sample_weight;
            weight_sum = weight_sum + sample_weight;
        }
    }
    return fx_raw(diffuse_sum / weight_sum);
}

// 54: SAOShader (NUM_SAMPLES 7, NUM_RINGS 4, DIFFUSE_TEXTURE 0). Depth is
// `hw_depth_tex`, normals `normal_tex`. params2: bias, intensity, scale,
// kernelRadius; params3: minResolution, randomSeed, perspective camera.
fn fx_sao_view_position(p: vec2<f32>, depth: f32, view_z: f32) -> vec3<f32> {
    return view_pos_from_depth(p, depth, view_z, u.proj, u.inv_proj);
}

fn fx_sao(uv: vec2<f32>, res: vec2<f32>) -> vec4<f32> {
    let near = u.ssao0.x;
    let far = u.ssao0.y;
    let perspective = u.params3.z > 0.5;
    let p = gl_uv(uv);
    let center_depth = fx_hw_depth(uv);
    if (center_depth >= 1.0 - 1e-6) {
        return fx_raw(vec4<f32>(1.0));
    }
    let center_view_z = fx_view_z(center_depth, near, far, perspective);
    let view_position = fx_sao_view_position(p, center_depth, center_view_z);

    let bias = u.params2.x;
    let intensity = u.params2.y;
    let scale = u.params2.z;
    let kernel_radius = u.params2.w;
    let scale_divided_by_far = scale / far;
    let min_resolution_by_far = u.params3.x * far;
    let center_normal = 2.0 * fx_normal_tex(uv).xyz - 1.0;

    let num_samples = 7;
    let angle_step = 6.283185307179586 * 4.0 / 7.0;
    var angle = fx_three_rand(p + vec2<f32>(u.params3.y)) * 6.283185307179586;
    var radius = vec2<f32>(kernel_radius * (1.0 / 7.0)) / res;
    let radius_step = radius;
    var occlusion_sum = 0.0;
    var weight_sum = 0.0;
    for (var i: i32 = 0; i < num_samples; i = i + 1) {
        let sample_uv = p + vec2<f32>(cos(angle), sin(angle)) * radius;
        radius = radius + radius_step;
        angle = angle + angle_step;
        let sample_depth = fx_hw_depth(gl_uv(sample_uv));
        if (sample_depth >= 1.0 - 1e-6) {
            continue;
        }
        let sample_view_z = fx_view_z(sample_depth, near, far, perspective);
        let sample_position = fx_sao_view_position(sample_uv, sample_depth, sample_view_z);
        let view_delta = sample_position - view_position;
        let view_distance = length(view_delta);
        let scaled_distance = scale_divided_by_far * view_distance;
        occlusion_sum = occlusion_sum
            + max(0.0, (dot(center_normal, view_delta) - min_resolution_by_far) / scaled_distance - bias)
            / (1.0 + scaled_distance * scaled_distance);
        weight_sum = weight_sum + 1.0;
    }
    if (weight_sum == 0.0) {
        return fx_raw(vec4<f32>(1.0));
    }
    let ao = occlusion_sum * (intensity / weight_sum);
    return fx_raw(vec4<f32>(vec3<f32>(1.0 - ao), 1.0));
}

// ---- 55, 56: SSRPass -----------------------------------------------------

// 55: SSRShader. `input_tex`: the beauty (nearest), `hw_depth_tex`: its
// depth (16-bit, as SSRPass's `UnsignedShortType` depth texture), `normal_tex`:
// normals, `depth_tex`: metalness. params2: opacity, maxDistance, thickness,
// flags (1 DISTANCE_ATTENUATION, 2 FRESNEL, 4 INFINITE_THICK, 8 SELECTIVE);
// params3: MAX_STEP, perspective camera. Written quantized, as into
// SSRPass's 8-bit target; a fragment three.js leaves unwritten is zero.
fn fx_ssr_depth(uv_gl: vec2<f32>) -> f32 {
    let d = fx_hw_depth(gl_uv(uv_gl));
    return floor(d * 65535.0 + 0.5) / 65535.0;
}

fn fx_ssr_view_position(uv_gl: vec2<f32>, depth: f32, clip_w: f32) -> vec3<f32> {
    var clip_position = vec4<f32>((vec3<f32>(uv_gl, depth) - 0.5) * 2.0, 1.0);
    clip_position = clip_position * clip_w;
    return (u.inv_proj * clip_position).xyz;
}

fn fx_ssr_xy(view_position: vec3<f32>, res: vec2<f32>) -> vec2<f32> {
    let clip = u.proj * vec4<f32>(view_position, 1.0);
    var xy = clip.xy / clip.w;
    xy = (xy + 1.0) / 2.0;
    return xy * res;
}

fn fx_point_line_distance(x0: vec3<f32>, x1: vec3<f32>, x2: vec3<f32>) -> f32 {
    return length(cross(x0 - x1, x0 - x2)) / length(x2 - x1);
}

fn fx_point_plane_distance(point: vec3<f32>, plane_point: vec3<f32>, n: vec3<f32>) -> f32 {
    let d = -(n.x * plane_point.x + n.y * plane_point.y + n.z * plane_point.z);
    return (n.x * point.x + n.y * point.y + n.z * point.z + d) / sqrt(n.x * n.x + n.y * n.y + n.z * n.z);
}

fn fx_ssr(uv: vec2<f32>, res: vec2<f32>, frag: vec2<f32>) -> vec4<f32> {
    let near = u.ssao0.x;
    let far = u.ssao0.y;
    let opacity = u.params2.x;
    let max_distance = u.params2.y;
    let thickness = u.params2.z;
    let flags = u32(u.params2.w + 0.5);
    let max_step = u.params3.x;
    let perspective = u.params3.y > 0.5;
    let none = vec4<f32>(0.0);
    let v_uv = gl_uv(uv);

    if ((flags & 8u) != 0u) {
        let metalness = fx_depth_tex(uv).r;
        if (metalness == 0.0) {
            return none;
        }
    }
    let depth = fx_ssr_depth(v_uv);
    let view_z = fx_view_z(depth, near, far, perspective);
    if (-view_z >= far) {
        return none;
    }
    let clip_w = u.proj[2][3] * view_z + u.proj[3][3];
    let view_position = fx_ssr_view_position(v_uv, depth, clip_w);
    // gl_FragCoord: pixel centres counted up from the bottom row.
    let d0 = vec2<f32>(frag.x, res.y - frag.y);
    let view_normal = 2.0 * fx_normal_tex(uv).xyz - 1.0;
    var view_incident = vec3<f32>(0.0, 0.0, -1.0);
    if (perspective) {
        view_incident = normalize(view_position);
    }
    let view_reflect = reflect(view_incident, view_normal);
    let max_reflect_len = max_distance / dot(-view_incident, view_normal);
    var d1_view_position = view_position + view_reflect * max_reflect_len;
    if (perspective && d1_view_position.z > -near) {
        let t = (-near - view_position.z) / view_reflect.z;
        d1_view_position = view_position + view_reflect * t;
    }
    let d1 = fx_ssr_xy(d1_view_position, res);
    let total_len = length(d1 - d0);
    let x_len = d1.x - d0.x;
    let y_len = d1.y - d0.y;
    let total_step = max(abs(x_len), abs(y_len));
    let x_span = x_len / total_step;
    let y_span = y_len / total_step;
    var i = 0.0;
    loop {
        if (i >= max_step || i >= total_step) {
            break;
        }
        let xy = vec2<f32>(d0.x + i * x_span, d0.y + i * y_span);
        i = i + 1.0;
        if (xy.x < 0.0 || xy.x > res.x || xy.y < 0.0 || xy.y > res.y) {
            break;
        }
        let s = length(xy - d0) / total_len;
        let suv = xy / res;
        let d = fx_ssr_depth(suv);
        let vz = fx_view_z(d, near, far, perspective);
        if (-vz >= far) {
            continue;
        }
        let cw = u.proj[2][3] * vz + u.proj[3][3];
        let vp = fx_ssr_view_position(suv, d, cw);
        var view_reflect_ray_z = view_position.z + s * (d1_view_position.z - view_position.z);
        if (perspective) {
            let recip = 1.0 / view_position.z;
            view_reflect_ray_z = 1.0 / (recip + s * (1.0 / d1_view_position.z - recip));
        }
        if (view_reflect_ray_z <= vz) {
            var hit = true;
            if ((flags & 4u) == 0u) {
                let away = fx_point_line_distance(vp, view_position, d1_view_position);
                let uv_neighbor = (xy + vec2<f32>(1.0, 0.0)) / res;
                let vp_neighbor = fx_ssr_view_position(uv_neighbor, d, cw);
                let min_thickness = (vp_neighbor.x - vp.x) * 3.0;
                let tk = max(min_thickness, thickness);
                hit = away <= tk;
            }
            if (hit) {
                let vn = 2.0 * fx_normal_tex(gl_uv(suv)).xyz - 1.0;
                if (dot(view_reflect, vn) >= 0.0) {
                    continue;
                }
                let distance = fx_point_plane_distance(vp, view_position, view_normal);
                if (distance > max_distance) {
                    break;
                }
                var op = opacity;
                if ((flags & 1u) != 0u) {
                    let ratio = 1.0 - (distance / max_distance);
                    op = opacity * ratio * ratio;
                }
                if ((flags & 2u) != 0u) {
                    op = op * (dot(view_incident, view_reflect) + 1.0) / 2.0;
                }
                let reflect_color = fx_load(gl_uv(suv));
                return fx_q8(vec4<f32>(reflect_color.xyz, op));
            }
        }
    }
    return none;
}

// 56: SSRBlurShader, into an 8-bit target like SSRPass's.
fn fx_ssr_blur(uv: vec2<f32>, res: vec2<f32>) -> vec4<f32> {
    let texel = 1.0 / res;
    let c = fx_tex(uv);
    let cl = fx_tex(uv + vec2<f32>(-texel.x, 0.0));
    let cr = fx_tex(uv + vec2<f32>(texel.x, 0.0));
    let cb = fx_tex(uv + vec2<f32>(0.0, texel.y));
    let ct = fx_tex(uv + vec2<f32>(0.0, -texel.y));
    let a = (c.a + cl.a + cr.a + cb.a + ct.a) * 0.2;
    if (a == 0.0) {
        // 0 / 0 in three.js; an 8-bit target stores NaN as zero.
        return vec4<f32>(0.0);
    }
    let rgb = (c.rgb * c.a + cl.rgb * cl.a + cr.rgb * cr.a + cb.rgb * cb.a + ct.rgb * ct.a) * 0.2 / a;
    return fx_q8(vec4<f32>(rgb, a));
}

// ---- 58-60: SMAAPass -----------------------------------------------------

// `resolution` in SMAA is the texel size of the pass's targets.
fn fx_smaa_tex(p: vec2<f32>) -> vec4<f32> {
    return fx_tex_gl(p);
}

// 58: SMAAEdgesShader (colour edge detection, SMAA_THRESHOLD 0.1). A
// discarded fragment is the zero an untouched edges target holds.
fn fx_smaa_edges(uv: vec2<f32>, res: vec2<f32>) -> vec4<f32> {
    let r = 1.0 / res;
    let p = gl_uv(uv);
    let off0 = p.xyxy + r.xyxy * vec4<f32>(-1.0, 0.0, 0.0, 1.0);
    let off1 = p.xyxy + r.xyxy * vec4<f32>(1.0, 0.0, 0.0, -1.0);
    let off2 = p.xyxy + r.xyxy * vec4<f32>(-2.0, 0.0, 0.0, 2.0);
    let threshold = vec2<f32>(0.1, 0.1);
    var delta = vec4<f32>(0.0);
    let c = fx_smaa_tex(p).rgb;
    var t = abs(c - fx_smaa_tex(off0.xy).rgb);
    delta.x = max(max(t.r, t.g), t.b);
    t = abs(c - fx_smaa_tex(off0.zw).rgb);
    delta.y = max(max(t.r, t.g), t.b);
    var edges = step(threshold, delta.xy);
    if (dot(edges, vec2<f32>(1.0, 1.0)) == 0.0) {
        return vec4<f32>(0.0);
    }
    t = abs(c - fx_smaa_tex(off1.xy).rgb);
    delta.z = max(max(t.r, t.g), t.b);
    t = abs(c - fx_smaa_tex(off1.zw).rgb);
    delta.w = max(max(t.r, t.g), t.b);
    var max_delta = max(max(max(delta.x, delta.y), delta.z), delta.w);
    t = abs(c - fx_smaa_tex(off2.xy).rgb);
    delta.z = max(max(t.r, t.g), t.b);
    t = abs(c - fx_smaa_tex(off2.zw).rgb);
    delta.w = max(max(t.r, t.g), t.b);
    max_delta = max(max(max_delta, delta.z), delta.w);
    edges = edges * step(vec2<f32>(0.5 * max_delta), delta.xy);
    return vec4<f32>(edges, 0.0, 0.0);
}

// The edges target (`input_tex`) at a GL position.
fn fx_smaa_edges_at(p: vec2<f32>) -> vec2<f32> {
    return fx_tex_gl(p).rg;
}

// The search table (`noise_tex`, nearest): data coordinates.
fn fx_smaa_search_length(e_in: vec2<f32>, bias: f32, scale: f32) -> f32 {
    var e = e_in;
    e.x = bias + e.x * scale;
    return 255.0 * textureSampleLevel(noise_tex, noise_sampler, e, 0.0).r;
}

fn fx_smaa_search_x_left(tc: vec2<f32>, end: f32, r: vec2<f32>) -> f32 {
    var texcoord = tc;
    var e = vec2<f32>(0.0, 1.0);
    for (var i: i32 = 0; i < 8; i = i + 1) {
        e = fx_smaa_edges_at(texcoord);
        texcoord = texcoord - vec2<f32>(2.0, 0.0) * r;
        if (!(texcoord.x > end && e.y > 0.8281 && e.x == 0.0)) {
            break;
        }
    }
    texcoord.x = texcoord.x + 0.25 * r.x;
    texcoord.x = texcoord.x + r.x;
    texcoord.x = texcoord.x + 2.0 * r.x;
    texcoord.x = texcoord.x - r.x * fx_smaa_search_length(e, 0.0, 0.5);
    return texcoord.x;
}

fn fx_smaa_search_x_right(tc: vec2<f32>, end: f32, r: vec2<f32>) -> f32 {
    var texcoord = tc;
    var e = vec2<f32>(0.0, 1.0);
    for (var i: i32 = 0; i < 8; i = i + 1) {
        e = fx_smaa_edges_at(texcoord);
        texcoord = texcoord + vec2<f32>(2.0, 0.0) * r;
        if (!(texcoord.x < end && e.y > 0.8281 && e.x == 0.0)) {
            break;
        }
    }
    texcoord.x = texcoord.x - 0.25 * r.x;
    texcoord.x = texcoord.x - r.x;
    texcoord.x = texcoord.x - 2.0 * r.x;
    texcoord.x = texcoord.x + r.x * fx_smaa_search_length(e, 0.5, 0.5);
    return texcoord.x;
}

fn fx_smaa_search_y_up(tc: vec2<f32>, end: f32, r: vec2<f32>) -> f32 {
    var texcoord = tc;
    var e = vec2<f32>(1.0, 0.0);
    for (var i: i32 = 0; i < 8; i = i + 1) {
        e = fx_smaa_edges_at(texcoord);
        texcoord = texcoord + vec2<f32>(0.0, 2.0) * r;
        if (!(texcoord.y > end && e.x > 0.8281 && e.y == 0.0)) {
            break;
        }
    }
    texcoord.y = texcoord.y - 0.25 * r.y;
    texcoord.y = texcoord.y - r.y;
    texcoord.y = texcoord.y - 2.0 * r.y;
    texcoord.y = texcoord.y + r.y * fx_smaa_search_length(e.yx, 0.0, 0.5);
    return texcoord.y;
}

fn fx_smaa_search_y_down(tc: vec2<f32>, end: f32, r: vec2<f32>) -> f32 {
    var texcoord = tc;
    var e = vec2<f32>(1.0, 0.0);
    for (var i: i32 = 0; i < 8; i = i + 1) {
        e = fx_smaa_edges_at(texcoord);
        texcoord = texcoord - vec2<f32>(0.0, 2.0) * r;
        if (!(texcoord.y < end && e.x > 0.8281 && e.y == 0.0)) {
            break;
        }
    }
    texcoord.y = texcoord.y + 0.25 * r.y;
    texcoord.y = texcoord.y + r.y;
    texcoord.y = texcoord.y + 2.0 * r.y;
    texcoord.y = texcoord.y - r.y * fx_smaa_search_length(e.yx, 0.5, 0.5);
    return texcoord.y;
}

// The area table (`depth_tex`, bilinear): data coordinates.
fn fx_smaa_area(dist: vec2<f32>, e1: f32, e2: f32, offset: f32) -> vec2<f32> {
    let pixel_size = 1.0 / vec2<f32>(160.0, 560.0);
    var texcoord = 16.0 * round(4.0 * vec2<f32>(e1, e2)) + dist;
    texcoord = pixel_size * texcoord + 0.5 * pixel_size;
    texcoord.y = texcoord.y + (1.0 / 7.0) * offset;
    return fx_depth_tex(texcoord).rg;
}

// 59: SMAAWeightsShader. `input_tex`: edges, `depth_tex`: the area table,
// `noise_tex`: the search table.
fn fx_smaa_weights(uv: vec2<f32>, res: vec2<f32>) -> vec4<f32> {
    let r = 1.0 / res;
    let texcoord = gl_uv(uv);
    let pixcoord = texcoord / r;
    let off0 = texcoord.xyxy + r.xyxy * vec4<f32>(-0.25, 0.125, 1.25, 0.125);
    let off1 = texcoord.xyxy + r.xyxy * vec4<f32>(-0.125, 0.25, -0.125, -1.25);
    let off2 = vec4<f32>(off0.xz, off1.yw) + vec4<f32>(-2.0, 2.0, -2.0, 2.0) * r.xxyy * 8.0;
    var weights = vec4<f32>(0.0);
    let e = fx_smaa_edges_at(texcoord);
    if (e.y > 0.0) {
        var d: vec2<f32>;
        var coords: vec2<f32>;
        coords.x = fx_smaa_search_x_left(off0.xy, off2.x, r);
        coords.y = off1.y;
        d.x = coords.x;
        let e1 = fx_smaa_edges_at(coords).x;
        coords.x = fx_smaa_search_x_right(off0.zw, off2.y, r);
        d.y = coords.x;
        d = d / r.x - pixcoord.x;
        let sqrt_d = sqrt(abs(d));
        coords.y = coords.y - r.y;
        let e2 = fx_smaa_edges_at(coords + vec2<f32>(1.0, 0.0) * r).x;
        let area = fx_smaa_area(sqrt_d, e1, e2, 0.0);
        weights.x = area.x;
        weights.y = area.y;
    }
    if (e.x > 0.0) {
        var d: vec2<f32>;
        var coords: vec2<f32>;
        coords.y = fx_smaa_search_y_up(off1.xy, off2.z, r);
        coords.x = off0.x;
        d.x = coords.y;
        let e1 = fx_smaa_edges_at(coords).y;
        coords.y = fx_smaa_search_y_down(off1.zw, off2.w, r);
        d.y = coords.y;
        d = d / r.y - pixcoord.y;
        let sqrt_d = sqrt(abs(d));
        coords.y = coords.y - r.y;
        let e2 = fx_smaa_edges_at(coords + vec2<f32>(0.0, 1.0) * r).y;
        let area = fx_smaa_area(sqrt_d, e1, e2, 0.0);
        weights.z = area.x;
        weights.w = area.y;
    }
    return weights;
}

// 60: SMAABlendShader. `input_tex`: the colour, `normal_tex`: the weights.
fn fx_smaa_blend(uv: vec2<f32>, res: vec2<f32>) -> vec4<f32> {
    let r = 1.0 / res;
    var texcoord = gl_uv(uv);
    let off0 = texcoord.xyxy + r.xyxy * vec4<f32>(-1.0, 0.0, 0.0, 1.0);
    let off1 = texcoord.xyxy + r.xyxy * vec4<f32>(1.0, 0.0, 0.0, -1.0);
    var a: vec4<f32>;
    let w = fx_normal_tex(gl_uv(texcoord));
    a.x = w.x;
    a.z = w.z;
    a.y = fx_normal_tex(gl_uv(off1.zw)).g;
    a.w = fx_normal_tex(gl_uv(off0.xy)).a;
    if (dot(a, vec4<f32>(1.0)) < 1e-5) {
        return fx_raw(fx_tex_gl(texcoord));
    }
    var offset: vec2<f32>;
    offset.x = select(-a.z, a.w, a.w > a.z);
    offset.y = select(a.x, -a.y, a.y > a.x);
    if (abs(offset.x) > abs(offset.y)) {
        offset.y = 0.0;
    } else {
        offset.x = 0.0;
    }
    var c = fx_tex_gl(texcoord);
    texcoord = texcoord + sign(offset) * r;
    var cop = fx_tex_gl(texcoord);
    let s = select(abs(offset.y), abs(offset.x), abs(offset.x) > abs(offset.y));
    c = vec4<f32>(pow(c.xyz, vec3<f32>(2.2)), c.w);
    cop = vec4<f32>(pow(cop.xyz, vec3<f32>(2.2)), cop.w);
    var mixed = mix(c, cop, s);
    mixed = vec4<f32>(pow(mixed.xyz, vec3<f32>(1.0 / 2.2)), mixed.w);
    return fx_raw(mixed);
}

// ---- 61: RenderPixelatedPass ---------------------------------------------

// 61: the pixelated material. `input_tex`: the low-resolution beauty
// (nearest), `hw_depth_tex`: its depth, `normal_tex`: normals (nearest).
// params2: normalEdgeStrength, depthEdgeStrength; params3: the beauty's size
// and texel size (`resolution`).
fn fx_pixel_depth(p: vec2<f32>, x: i32, y: i32) -> f32 {
    return fx_hw_depth(gl_uv(p + vec2<f32>(f32(x), f32(y)) * u.params3.zw));
}

fn fx_pixel_normal(p: vec2<f32>, x: i32, y: i32) -> vec3<f32> {
    return fx_normal_tex(gl_uv(p + vec2<f32>(f32(x), f32(y)) * u.params3.zw)).rgb * 2.0 - 1.0;
}

fn fx_pixel_neighbor_normal_edge(p: vec2<f32>, x: i32, y: i32, depth: f32, normal: vec3<f32>) -> f32 {
    let depth_diff = fx_pixel_depth(p, x, y) - depth;
    let neighbor_normal = fx_pixel_normal(p, x, y);
    let normal_diff = dot(normal - neighbor_normal, vec3<f32>(1.0, 1.0, 1.0));
    let normal_indicator = clamp(smoothstep(-0.01, 0.01, normal_diff), 0.0, 1.0);
    let depth_indicator = clamp(sign(depth_diff * 0.25 + 0.0025), 0.0, 1.0);
    return (1.0 - dot(normal, neighbor_normal)) * depth_indicator * normal_indicator;
}

fn fx_pixelated(uv: vec2<f32>) -> vec4<f32> {
    let p = gl_uv(uv);
    let texel = fx_load(uv);
    let normal_strength = u.params2.x;
    let depth_strength = u.params2.y;
    var depth = 0.0;
    var normal = vec3<f32>(0.0);
    if (depth_strength > 0.0 || normal_strength > 0.0) {
        depth = fx_pixel_depth(p, 0, 0);
        normal = fx_pixel_normal(p, 0, 0);
    }
    var dei = 0.0;
    if (depth_strength > 0.0) {
        var diff = 0.0;
        diff = diff + clamp(fx_pixel_depth(p, 1, 0) - depth, 0.0, 1.0);
        diff = diff + clamp(fx_pixel_depth(p, -1, 0) - depth, 0.0, 1.0);
        diff = diff + clamp(fx_pixel_depth(p, 0, 1) - depth, 0.0, 1.0);
        diff = diff + clamp(fx_pixel_depth(p, 0, -1) - depth, 0.0, 1.0);
        dei = floor(smoothstep(0.01, 0.02, diff) * 2.0) / 2.0;
    }
    var nei = 0.0;
    if (normal_strength > 0.0) {
        var indicator = 0.0;
        indicator = indicator + fx_pixel_neighbor_normal_edge(p, 0, -1, depth, normal);
        indicator = indicator + fx_pixel_neighbor_normal_edge(p, 0, 1, depth, normal);
        indicator = indicator + fx_pixel_neighbor_normal_edge(p, -1, 0, depth, normal);
        indicator = indicator + fx_pixel_neighbor_normal_edge(p, 1, 0, depth, normal);
        nei = step(0.1, indicator);
    }
    let strength = select(1.0 + normal_strength * nei, 1.0 - depth_strength * dei, dei > 0.0);
    return fx_raw(texel * strength);
}

// ---- 62: LUTPass ---------------------------------------------------------

// 62: LUTShader. `normal_tex` holds the cube's slices side by side
// (`lutSize² × lutSize`), read bilinearly; the third axis is interpolated
// here, which is what a 3D texture's trilinear fetch does. params2: lutSize,
// intensity.
fn fx_lut(uv: vec2<f32>) -> vec4<f32> {
    let val = fx_tex(uv);
    let size = u.params2.x;
    let pixel_width = 1.0 / size;
    let half_pixel_width = 0.5 / size;
    let uvw = vec3<f32>(half_pixel_width) + val.rgb * (1.0 - pixel_width);
    let z = uvw.z * size - 0.5;
    let z0 = clamp(floor(z), 0.0, size - 1.0);
    let z1 = min(z0 + 1.0, size - 1.0);
    let t = clamp(z - floor(z), 0.0, 1.0);
    let a = fx_normal_tex(vec2<f32>((z0 + uvw.x) / size, uvw.y));
    let b = fx_normal_tex(vec2<f32>((z1 + uvw.x) / size, uvw.y));
    var w = t;
    if (z < 0.0) {
        w = 0.0;
    }
    let lut_val = vec4<f32>(mix(a, b, w).rgb, val.a);
    return fx_raw(mix(val, lut_val, u.params2.y));
}

// ---- 63: RenderTransitionPass --------------------------------------------

// 63: the transition material. `input_tex`: tDiffuse1, `normal_tex`:
// tDiffuse2, `depth_tex`: tMixTexture; params2: mixRatio, threshold,
// useTexture. It ends in `colorspace_fragment`.
fn fx_transition(uv: vec2<f32>) -> vec4<f32> {
    let texel1 = fx_tex(uv);
    let texel2 = fx_normal_tex(uv);
    let mix_ratio = u.params2.x;
    let threshold = u.params2.y;
    if (u.params2.z > 0.5) {
        let transition = fx_depth_tex(uv);
        let r = mix_ratio * (1.0 + threshold * 2.0) - threshold;
        let mixf = clamp((transition.r - r) * (1.0 / threshold), 0.0, 1.0);
        return fx_display(mix(texel1, texel2, mixf));
    }
    return fx_display(mix(texel2, texel1, mix_ratio));
}

// ---- 64: OutputPass ------------------------------------------------------

// The tone curves are the renderer's own (`SHARED_FUNCTIONS`), put in here.
@@SHARED_FUNCTIONS@@

// three.js `tonemapping_pars_fragment`, keyed by its constants: 1 Linear,
// 2 Reinhard, 3 Cineon, 4 ACESFilmic, 6 AgX, 7 Neutral; anything else none.
fn fx_tone_map(color: vec3<f32>, mode: u32, exposure: f32) -> vec3<f32> {
    let e = color * exposure;
    if (mode == 1u) { return linear_tonemap(e); }
    if (mode == 2u) { return reinhard_tonemap(e); }
    if (mode == 3u) { return cineon_tonemap(e); }
    if (mode == 4u) { return aces_tonemap(e); }
    if (mode == 6u) { return agx_tonemap(e); }
    if (mode == 7u) { return neutral_tonemap(e); }
    return color;
}

// three.js `sRGBTransferOETF`, its 0.41666 exponent and all.
fn fx_srgb_oetf(c: vec3<f32>) -> vec3<f32> {
    return select(
        pow(c, vec3<f32>(0.41666)) * 1.055 - vec3<f32>(0.055),
        c * 12.92,
        c <= vec3<f32>(0.0031308),
    );
}

// 64: OutputShader. params2: toneMapping, toneMappingExposure, SRGB_TRANSFER,
// premultipliedAlpha (threers). With it, a pixel of alpha a < 1 is un-premultiplied,
// tone-mapped and encoded, then premultiplied again — tone mapping and the sRGB curve lift
// faint colours, and done on premultiplied values they push colour above alpha. Opaque
// pixels (a = 1) come out exactly as without it.
fn fx_output(uv: vec2<f32>) -> vec4<f32> {
    var c = fx_tex(uv);
    let premul = u.params2.w > 0.5 && c.a < 1.0;
    let a = clamp(c.a, 0.0, 1.0);
    var base = c.rgb;
    if (premul) {
        base = c.rgb / max(a, 1e-4);
    }
    var rgb = fx_tone_map(base, u32(u.params2.x + 0.5), u.params2.y);
    if (u.params2.z > 0.5) {
        rgb = fx_srgb_oetf(rgb);
    }
    if (premul) {
        rgb = min(clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)) * a, vec3<f32>(a));
    }
    return fx_raw(vec4<f32>(rgb, c.a));
}

// ---- 65: MaskPass --------------------------------------------------------

// 65: what a stencil test does, after the fact. `input_tex`: the masked
// pass's output, `depth_tex`: what the destination held before it,
// `hw_depth_tex`: the mask scene's depth — covered where something was drawn.
// params2.x: MaskPass.inverse.
fn fx_mask_mix(uv: vec2<f32>) -> vec4<f32> {
    let covered = fx_hw_depth(uv) < 1.0;
    let inside = covered != (u.params2.x > 0.5);
    if (inside) {
        return fx_raw(fx_tex(uv));
    }
    return fx_raw(fx_depth_tex(uv));
}

// ---- 66: CubeTexturePass -------------------------------------------------

// 66: ShaderLib.cube. `normal_tex`: the six faces side by side (+x, -x, +y,
// -y, +z, -z), each in GL's cube-face orientation; `inv_proj`: the camera's
// inverse projection, and `proj` standing in for its world matrix, of which
// the rotation is used. params2: opacity, tFlip, face size.
fn fx_cube_background(uv: vec2<f32>) -> vec4<f32> {
    let ndc = gl_uv(uv) * 2.0 - 1.0;
    let v = u.inv_proj * vec4<f32>(ndc, 1.0, 1.0);
    let view_dir = v.xyz / v.w;
    let world = (u.proj * vec4<f32>(view_dir, 0.0)).xyz;
    let d = vec3<f32>(u.params2.y * world.x, world.y, world.z);
    let a = abs(d);
    var face = 0.0;
    var sc = 0.0;
    var tc = 0.0;
    var ma = 1.0;
    if (a.x >= a.y && a.x >= a.z) {
        ma = a.x;
        if (d.x > 0.0) { face = 0.0; sc = -d.z; tc = -d.y; } else { face = 1.0; sc = d.z; tc = -d.y; }
    } else if (a.y >= a.z) {
        ma = a.y;
        if (d.y > 0.0) { face = 2.0; sc = d.x; tc = d.z; } else { face = 3.0; sc = d.x; tc = -d.z; }
    } else {
        ma = a.z;
        if (d.z > 0.0) { face = 4.0; sc = d.x; tc = -d.y; } else { face = 5.0; sc = -d.x; tc = -d.y; }
    }
    let half_texel = 0.5 / max(u.params2.z, 1.0);
    let s = clamp((sc / ma + 1.0) * 0.5, half_texel, 1.0 - half_texel);
    let t = clamp((tc / ma + 1.0) * 0.5, half_texel, 1.0 - half_texel);
    var c = fx_normal_tex(vec2<f32>((face + s) / 6.0, t));
    c.a = c.a * u.params2.x;
    return fx_display(c);
}

// ---- 67: InvertPass -----------------------------------------------------

// 67: a colour negative, CSS `filter: invert(amount)`. The input is linear
// light, and `1 - c` there turns a mid grey (sRGB 0.5, linear 0.21) into
// linear 0.79, a light grey; the negative people expect is taken on the
// encoded values. So encode (which clamps HDR to the display's [0, 1]),
// invert, and decode again. params2.x: amount, 0 the input, 1 the negative.
// Alpha is kept.
fn fx_invert(uv: vec2<f32>) -> vec4<f32> {
    let c = fx_tex(uv);
    let e = postfx_srgb_encode(c.rgb);
    let n = mix(e, vec3<f32>(1.0) - e, clamp(u.params2.x, 0.0, 1.0));
    return fx_raw(vec4<f32>(postfx_srgb_decode(n), c.a));
}

// ---- 68-78: three.js's colour shaders, for ShaderPass --------------------
//
// Each runs on what the composer carries, linear light, as three.js's does
// in an EffectComposer; none converts on the way out.

// 68: BrightnessContrastShader. params2: brightness, contrast.
fn fx_brightness_contrast(uv: vec2<f32>) -> vec4<f32> {
    var c = fx_tex(uv);
    var rgb = c.rgb + vec3<f32>(u.params2.x);
    let contrast = u.params2.y;
    if (contrast > 0.0) {
        rgb = (rgb - vec3<f32>(0.5)) / (1.0 - contrast) + vec3<f32>(0.5);
    } else {
        rgb = (rgb - vec3<f32>(0.5)) * (1.0 + contrast) + vec3<f32>(0.5);
    }
    return fx_raw(vec4<f32>(rgb, c.a));
}

// 69: HueSaturationShader. params2: hue (−1..1, a half turn each way),
// saturation (−1..1).
fn fx_hue_saturation(uv: vec2<f32>) -> vec4<f32> {
    let c = fx_tex(uv);
    let angle = u.params2.x * 3.14159265;
    let s = sin(angle);
    let k = cos(angle);
    let weights = (vec3<f32>(2.0 * k, -sqrt(3.0) * s - k, sqrt(3.0) * s - k) + vec3<f32>(1.0)) / 3.0;
    var rgb = vec3<f32>(dot(c.rgb, weights.xyz), dot(c.rgb, weights.zxy), dot(c.rgb, weights.yzx));
    let average = (rgb.r + rgb.g + rgb.b) / 3.0;
    let saturation = u.params2.y;
    if (saturation > 0.0) {
        rgb = rgb + (vec3<f32>(average) - rgb) * (1.0 - 1.0 / (1.001 - saturation));
    } else {
        rgb = rgb + (vec3<f32>(average) - rgb) * (-saturation);
    }
    return fx_raw(vec4<f32>(rgb, c.a));
}

// 70: ExposureShader. params2.x: exposure.
fn fx_exposure(uv: vec2<f32>) -> vec4<f32> {
    let c = fx_tex(uv);
    return fx_raw(vec4<f32>(c.rgb * u.params2.x, c.a));
}

// 71: GammaCorrectionShader: three.js's `sRGBTransferOETF`.
fn fx_gamma_correction(uv: vec2<f32>) -> vec4<f32> {
    let c = fx_tex(uv);
    return fx_raw(vec4<f32>(fx_srgb_oetf(c.rgb), c.a));
}

// 72: VignetteShader. params2: offset, darkness.
fn fx_vignette(uv: vec2<f32>) -> vec4<f32> {
    let texel = fx_tex(uv);
    let p = (gl_uv(uv) - vec2<f32>(0.5)) * u.params2.x;
    let rgb = mix(texel.rgb, vec3<f32>(1.0 - u.params2.y), dot(p, p));
    return fx_raw(vec4<f32>(rgb, texel.a));
}

// 73: RGBShiftShader. params2: amount, angle — in GL `vUv`, so a positive
// angle moves red up the screen.
fn fx_rgb_shift(uv: vec2<f32>) -> vec4<f32> {
    let p = gl_uv(uv);
    let offset = u.params2.x * vec2<f32>(cos(u.params2.y), sin(u.params2.y));
    let cr = fx_tex_gl(p + offset);
    let cga = fx_tex(uv);
    let cb = fx_tex_gl(p - offset);
    return fx_raw(vec4<f32>(cr.r, cga.g, cb.b, cga.a));
}

// 74: SepiaShader. params2.x: amount.
fn fx_sepia(uv: vec2<f32>) -> vec4<f32> {
    let color = fx_tex(uv);
    let c = color.rgb;
    let a = u.params2.x;
    let rgb = vec3<f32>(
        dot(c, vec3<f32>(1.0 - 0.607 * a, 0.769 * a, 0.189 * a)),
        dot(c, vec3<f32>(0.349 * a, 1.0 - 0.314 * a, 0.168 * a)),
        dot(c, vec3<f32>(0.272 * a, 0.534 * a, 1.0 - 0.869 * a)),
    );
    return fx_raw(vec4<f32>(min(vec3<f32>(1.0), rgb), color.a));
}

// 75: ColorifyShader. params2.rgb: color.
fn fx_colorify(uv: vec2<f32>) -> vec4<f32> {
    let texel = fx_tex(uv);
    let v = dot(texel.xyz, vec3<f32>(0.299, 0.587, 0.114));
    return fx_raw(vec4<f32>(v * u.params2.xyz, texel.w));
}

// 76: BleachBypassShader. params2.x: opacity.
fn fx_bleach_bypass(uv: vec2<f32>) -> vec4<f32> {
    let base = fx_tex(uv);
    let lum = dot(vec3<f32>(0.25, 0.65, 0.1), base.rgb);
    let blend = vec3<f32>(lum);
    let l = min(1.0, max(0.0, 10.0 * (lum - 0.45)));
    let result1 = 2.0 * base.rgb * blend;
    let result2 = vec3<f32>(1.0) - 2.0 * (vec3<f32>(1.0) - blend) * (vec3<f32>(1.0) - base.rgb);
    let new_color = mix(result1, result2, l);
    let a2 = u.params2.x * base.a;
    let rgb = a2 * new_color + (1.0 - a2) * base.rgb;
    return fx_raw(vec4<f32>(rgb, base.a));
}

// 77: TechnicolorShader. Alpha is 1, as three.js's is.
fn fx_technicolor(uv: vec2<f32>) -> vec4<f32> {
    let t = fx_tex(uv);
    let gb = (t.g + t.b) * 0.5;
    return fx_raw(vec4<f32>(t.r, gb, gb, 1.0));
}

// 78: ColorCorrectionShader, `mulRGB * pow(rgb + addRGB, powRGB)`.
// params2.xyz: powRGB, params3.xyz: mulRGB; addRGB in params2.w, params3.w
// and params.y.
fn fx_color_correction(uv: vec2<f32>) -> vec4<f32> {
    let c = fx_tex(uv);
    let add = vec3<f32>(u.params2.w, u.params3.w, u.params.y);
    let rgb = u.params3.xyz * pow(c.rgb + add, u.params2.xyz);
    return fx_raw(vec4<f32>(rgb, c.a));
}

// ---- 79-83: three.js's other ShaderPass shaders ---------------------------

// 79: SobelOperatorShader on the red channel. params2.xy: resolution (the
// read buffer's size when unset — three.js's default, zero, divides by it).
fn fx_sobel(uv: vec2<f32>, res: vec2<f32>) -> vec4<f32> {
    var size = u.params2.xy;
    if (size.x <= 0.0 || size.y <= 0.0) {
        size = res;
    }
    let texel = vec2<f32>(1.0) / size;
    let p = gl_uv(uv);
    let t00 = fx_tex_gl(p + texel * vec2<f32>(-1.0, -1.0)).r;
    let t01 = fx_tex_gl(p + texel * vec2<f32>(-1.0, 0.0)).r;
    let t02 = fx_tex_gl(p + texel * vec2<f32>(-1.0, 1.0)).r;
    let t10 = fx_tex_gl(p + texel * vec2<f32>(0.0, -1.0)).r;
    let t12 = fx_tex_gl(p + texel * vec2<f32>(0.0, 1.0)).r;
    let t20 = fx_tex_gl(p + texel * vec2<f32>(1.0, -1.0)).r;
    let t21 = fx_tex_gl(p + texel * vec2<f32>(1.0, 0.0)).r;
    let t22 = fx_tex_gl(p + texel * vec2<f32>(1.0, 1.0)).r;
    // three.js's Gx and Gy, column-major mat3s, expanded.
    let gx = -t00 - 2.0 * t01 - t02 + t20 + 2.0 * t21 + t22;
    let gy = -t00 + t02 - 2.0 * t10 + 2.0 * t12 - t20 + t22;
    let g = sqrt(gx * gx + gy * gy);
    return fx_raw(vec4<f32>(vec3<f32>(g), 1.0));
}

// 80, 81: HorizontalBlurShader / VerticalBlurShader, nine taps `step`
// apart in GL `vUv` (params2.x: h or v). Unrolled: a runtime-indexed weight
// array goes to stack memory on Metal.
fn fx_blur9(uv: vec2<f32>, step: vec2<f32>) -> vec4<f32> {
    let p = gl_uv(uv);
    var sum = fx_tex_gl(p) * 0.1633;
    sum = sum + (fx_tex_gl(p - step) + fx_tex_gl(p + step)) * 0.1531;
    sum = sum + (fx_tex_gl(p - 2.0 * step) + fx_tex_gl(p + 2.0 * step)) * 0.12245;
    sum = sum + (fx_tex_gl(p - 3.0 * step) + fx_tex_gl(p + 3.0 * step)) * 0.0918;
    sum = sum + (fx_tex_gl(p - 4.0 * step) + fx_tex_gl(p + 4.0 * step)) * 0.051;
    return fx_raw(sum);
}

// GLSL's `mod`, which floors where WGSL's `%` truncates.
fn fx_glsl_mod(x: f32, y: f32) -> f32 {
    return x - y * floor(x / y);
}

// 82: KaleidoShader. params2: sides, angle.
fn fx_kaleido(uv: vec2<f32>) -> vec4<f32> {
    var p = gl_uv(uv) - vec2<f32>(0.5);
    let r = length(p);
    let sides = u.params2.x;
    let tau = 2.0 * 3.1416;
    var a = atan2(p.y, p.x) + u.params2.y;
    a = fx_glsl_mod(a, tau / sides);
    a = abs(a - tau / sides / 2.0);
    p = r * vec2<f32>(cos(a), sin(a));
    return fx_raw(fx_tex_gl(p + vec2<f32>(0.5)));
}

// 83: MirrorShader. params2.x: side — 0 the left half mirrored onto the
// right, 1 the right onto the left, 2 the top down, 3 the bottom up.
fn fx_mirror(uv: vec2<f32>) -> vec4<f32> {
    var p = gl_uv(uv);
    let side = i32(u.params2.x + 0.5);
    if (side == 0) {
        if (p.x > 0.5) { p.x = 1.0 - p.x; }
    } else if (side == 1) {
        if (p.x < 0.5) { p.x = 1.0 - p.x; }
    } else if (side == 2) {
        if (p.y < 0.5) { p.y = 1.0 - p.y; }
    } else if (side == 3) {
        if (p.y > 0.5) { p.y = 1.0 - p.y; }
    }
    return fx_raw(fx_tex_gl(p));
}

// ---- 84-86: threers's own: SharpenPass, GrainPass, MotionBlurPass -------

// 84: an unsharp mask on the four neighbours, in linear light — `amount` 1
// is the `[0 -1 0; -1 5 -1; 0 -1 0]` kernel. Negative lobes are clamped at 0,
// values above 1 kept. params2.x: amount.
fn fx_sharpen(uv: vec2<f32>) -> vec4<f32> {
    let t = vec2<f32>(1.0) / vec2<f32>(textureDimensions(input_tex, 0));
    let c = fx_tex(uv);
    let n = fx_tex(uv + vec2<f32>(0.0, -t.y)).rgb + fx_tex(uv + vec2<f32>(0.0, t.y)).rgb
        + fx_tex(uv + vec2<f32>(-t.x, 0.0)).rgb + fx_tex(uv + vec2<f32>(t.x, 0.0)).rgb;
    let rgb = c.rgb + u.params2.x * (4.0 * c.rgb - n);
    return fx_raw(vec4<f32>(max(rgb, vec3<f32>(0.0)), c.a));
}

// 85: zero-mean film grain, added to the sRGB-encoded colour so it is as
// visible in the shadows as in the highlights; light above 1 rides through
// unchanged. Triangular noise from two of three.js's `rand`, a cell of
// `size` pixels, a new pattern each frame. params2: amount (in encoded
// units), size, colored; params.y: the frame's seed.
fn fx_grain_noise(cell: vec2<f32>, seed: f32) -> f32 {
    let a = fx_three_rand(fract(cell * 0.001234 + vec2<f32>(seed, seed * 1.618)));
    let b = fx_three_rand(fract(cell * 0.003571 + vec2<f32>(seed * 2.414, seed)));
    return a + b - 1.0;
}

fn fx_grain(uv: vec2<f32>, frag: vec2<f32>) -> vec4<f32> {
    let c = fx_tex(uv);
    let cell = floor(frag / max(u.params2.y, 1.0));
    let seed = fract(u.params.y);
    var n = vec3<f32>(fx_grain_noise(cell, seed));
    if (u.params2.z > 0.5) {
        n = vec3<f32>(n.x, fx_grain_noise(cell, fract(seed + 0.31)), fx_grain_noise(cell, fract(seed + 0.67)));
    }
    let e = postfx_srgb_encode(c.rgb) + n * u.params2.x;
    let over = max(c.rgb - vec3<f32>(1.0), vec3<f32>(0.0));
    return fx_raw(vec4<f32>(postfx_srgb_decode(clamp(e, vec3<f32>(0.0), vec3<f32>(1.0))) + over, c.a));
}

// 86: camera motion blur. `hw_depth_tex`: this frame's depth; `inv_proj`:
// the inverse of this frame's view-projection, `proj`: last frame's. Each
// pixel goes back to the world and forward through last frame's camera, and
// the colour is averaged along the screen path between, centred on the pixel.
// params2: intensity (the shutter, as a fraction of a frame), samples,
// max blur (the longest path, in uv).
fn fx_motion_blur(uv: vec2<f32>) -> vec4<f32> {
    let p = gl_uv(uv);
    let depth = fx_hw_depth(uv);
    // The renderer's projections map depth to [0, 1]: NDC z is the depth.
    let ndc = vec4<f32>(p * 2.0 - vec2<f32>(1.0), depth, 1.0);
    let world = u.inv_proj * ndc;
    let prev = u.proj * vec4<f32>(world.xyz / world.w, 1.0);
    let base = fx_tex(uv);
    if (prev.w <= 0.0) {
        return fx_raw(base);
    }
    var v = (p - (prev.xy / prev.w * 0.5 + vec2<f32>(0.5))) * u.params2.x;
    let len = length(v);
    if (len > u.params2.z) {
        v = v * (u.params2.z / len);
    }
    let n = max(i32(u.params2.y + 0.5), 1);
    if (n == 1 || length(v * vec2<f32>(textureDimensions(input_tex, 0))) < 0.5) {
        return fx_raw(base);
    }
    var sum = vec4<f32>(0.0);
    for (var i = 0; i < n; i = i + 1) {
        let t = f32(i) / f32(n - 1) - 0.5;
        sum = sum + fx_tex_gl(p + v * t);
    }
    return fx_raw(vec4<f32>((sum / f32(n)).rgb, base.a));
}

// ---- 87-90: GTAOPass -----------------------------------------------------
//
// three.js r165 GTAOShader, PoissonDenoiseShader, GTAOBlendShader and
// GTAODepthShader. `hw_depth_tex` and `normal_tex` are the pass's
// MeshNormalMaterial prepass (NORMAL_VECTOR_TYPE 1, normals packed in rgb);
// `noise_tex` the pass's noise, sampled nearest and repeated by hand, as a
// DataTexture is. Where three.js discards, over the cleared white target,
// these write the white.

// The camera's view position at GL `vUv` `p` and hardware depth `depth`.
// three.js's `getViewPosition` takes NDC z as `2·depth − 1`, its projections
// mapping depth to [−1, 1]; the renderer's map it to [0, 1], wgpu's clip
// space, so the hardware depth is the NDC z as it is.
fn fx_gtao_view_position(p: vec2<f32>, depth: f32) -> vec3<f32> {
    let v = u.inv_proj * vec4<f32>(p * 2.0 - vec2<f32>(1.0), depth, 1.0);
    return v.xyz / v.w;
}

fn fx_gtao_depth(p: vec2<f32>) -> f32 {
    return fx_hw_depth(gl_uv(p));
}

fn fx_gtao_normal(p: vec2<f32>) -> vec3<f32> {
    return 2.0 * fx_normal_tex(gl_uv(p)).rgb - vec3<f32>(1.0);
}

// The noise texel under GL pixel `pixel`, wrapping.
fn fx_gtao_noise(pixel: vec2<f32>) -> vec4<f32> {
    let dim = vec2<f32>(textureDimensions(noise_tex, 0));
    let c = pixel - dim * floor(pixel / dim);
    return textureSampleLevel(noise_tex, noise_sampler, (c + vec2<f32>(0.5)) / dim, 0.0);
}

// The scene's uv and depth under view position `v`.
fn fx_gtao_scene_uv_depth(v: vec3<f32>) -> vec3<f32> {
    let clip = u.proj * vec4<f32>(v, 1.0);
    let uv = clip.xy / clip.w * 0.5 + vec2<f32>(0.5);
    return vec3<f32>(uv, fx_gtao_depth(uv));
}

// 87: GTAOShader. params2: radius, distanceExponent, thickness,
// distanceFallOff; params3: scale, SAMPLES, PERSPECTIVE_CAMERA (unused —
// the view position comes from the inverse projection either way),
// SCREEN_SPACE_RADIUS. The kernel buffer: [0] sceneBoxMin and
// SCENE_CLIP_BOX, [1] sceneBoxMax, [2..5] cameraWorldMatrix's columns.
fn fx_gtao(uv: vec2<f32>, res: vec2<f32>) -> vec4<f32> {
    let p = gl_uv(uv);
    let depth = fx_gtao_depth(p);
    if (depth >= 1.0) {
        return vec4<f32>(1.0);
    }
    let view_pos = fx_gtao_view_position(p, depth);
    let view_normal = fx_gtao_normal(p);
    var radius = u.params2.x;
    let distance_exponent = u.params2.y;
    let thickness = u.params2.z;
    let fall_off = u.params2.w;
    if (u.params3.w > 0.5) {
        // SCREEN_SPACE_RADIUS_SCALE 100.
        radius = radius * fx_gtao_view_position(vec2<f32>(0.5 + 100.0 / res.x, 0.0), depth).x;
    }
    let clip_box = ssao_kernel_buf.samples[0].w > 0.5;
    var box_distance = 0.0;
    if (clip_box) {
        let world_matrix = mat4x4<f32>(
            ssao_kernel_buf.samples[2],
            ssao_kernel_buf.samples[3],
            ssao_kernel_buf.samples[4],
            ssao_kernel_buf.samples[5],
        );
        let world = (world_matrix * vec4<f32>(view_pos, 1.0)).xyz;
        let lo = ssao_kernel_buf.samples[0].xyz;
        let hi = ssao_kernel_buf.samples[1].xyz;
        box_distance = length(max(vec3<f32>(0.0), max(lo - world, world - hi)));
        if (box_distance > radius) {
            return vec4<f32>(1.0);
        }
    }

    let noise = fx_gtao_noise(floor(p * res));
    let random_vec = noise.xyz * 2.0 - vec3<f32>(1.0);
    let tangent = normalize(vec3<f32>(random_vec.xy, 0.0));
    let bitangent = vec3<f32>(-tangent.y, tangent.x, 0.0);
    let kernel = mat3x3<f32>(tangent, bitangent, vec3<f32>(0.0, 0.0, 1.0));
    let samples = i32(u.params3.y + 0.5);
    var directions = 5;
    if (samples < 30) {
        directions = 3;
    }
    let steps = (samples + directions - 1) / directions;
    let view_dir = normalize(-view_pos);
    var ao = 0.0;
    for (var i = 0; i < directions; i = i + 1) {
        let angle = f32(i) / f32(directions) * 3.141592653589793;
        let reach = 0.5 + 0.5 * noise.w;
        let sample_dir = normalize(kernel * vec3<f32>(cos(angle), sin(angle), 0.0));
        let slice_bitangent = normalize(cross(sample_dir, view_dir));
        let slice_tangent = cross(slice_bitangent, view_dir);
        let normal_in_slice = normalize(view_normal - slice_bitangent * dot(view_normal, slice_bitangent));
        let tangent_to_normal = cross(normal_in_slice, slice_bitangent);
        var cos_h = vec2<f32>(dot(view_dir, tangent_to_normal), dot(view_dir, -tangent_to_normal));
        for (var j = 0; j < steps; j = j + 1) {
            let offset = sample_dir * radius * reach * pow(f32(j + 1) / f32(steps), distance_exponent);
            let k = mix(1.0, 2.0 / f32(j + 2), fall_off);
            var s = fx_gtao_scene_uv_depth(view_pos + offset);
            var delta = fx_gtao_view_position(s.xy, s.z) - view_pos;
            if (abs(delta.z) < thickness) {
                let c = dot(view_dir, normalize(delta));
                cos_h.x = cos_h.x + max(0.0, (c - cos_h.x) * k);
            }
            s = fx_gtao_scene_uv_depth(view_pos - offset);
            delta = fx_gtao_view_position(s.xy, s.z) - view_pos;
            if (abs(delta.z) < thickness) {
                let c = dot(view_dir, normalize(delta));
                cos_h.y = cos_h.y + max(0.0, (c - cos_h.y) * k);
            }
        }
        let sin_h = sqrt(vec2<f32>(1.0) - cos_h * cos_h);
        let nx = dot(normal_in_slice, slice_tangent);
        let ny = dot(normal_in_slice, view_dir);
        let nxb = 0.5 * (acos(cos_h.y) - acos(cos_h.x) + sin_h.x * cos_h.x - sin_h.y * cos_h.y);
        let nyb = 0.5 * (2.0 - cos_h.x * cos_h.x - cos_h.y * cos_h.y);
        ao = ao + nx * nxb + ny * nyb;
    }
    ao = clamp(ao / f32(directions), 0.0, 1.0);
    if (clip_box) {
        ao = mix(ao, 1.0, smoothstep(0.0, radius, box_distance));
    }
    ao = pow(ao, u.params3.x);
    return vec4<f32>(vec3<f32>(ao), 1.0);
}

// 88: PoissonDenoiseShader over `input_tex` (the AO). params2: lumaPhi,
// depthPhi, normalPhi, radius; params3: SAMPLES, rings, the disk's radius
// exponent, index. The disk is three.js's `generateDenoiseSamples`, made
// here rather than baked into a define.
fn fx_poisson_denoise(uv: vec2<f32>, res: vec2<f32>) -> vec4<f32> {
    let p = gl_uv(uv);
    let depth = fx_gtao_depth(p);
    let view_normal = fx_gtao_normal(p);
    if (depth == 1.0 || dot(view_normal, view_normal) == 0.0) {
        return vec4<f32>(1.0);
    }
    let luma = vec3<f32>(0.2125, 0.7154, 0.0721);
    let center = fx_tex(uv).rgb;
    let view_pos = fx_gtao_view_position(p, depth);
    let noise = fx_gtao_noise(floor(p * res));
    let index = i32(u.params3.w + 0.5) % 4;
    var nv = noise.x;
    if (index == 1) { nv = noise.y; }
    if (index == 2) { nv = noise.z; }
    if (index == 3) { nv = noise.w; }
    let a = nv * 2.0 * 3.141592653589793;
    let rotation = mat2x2<f32>(vec2<f32>(sin(a), -cos(a)), vec2<f32>(sin(a), cos(a)));
    let samples = i32(u.params3.x + 0.5);
    let rings = u.params3.y;
    let radius_exponent = u.params3.z;
    let luma_phi = u.params2.x;
    let depth_phi = u.params2.y;
    let normal_phi = u.params2.z;
    let radius = u.params2.w;
    var total = 1.0;
    var denoised = center;
    for (var i = 0; i < samples; i = i + 1) {
        let angle = 2.0 * 3.141592653589793 * rings * f32(i) / f32(samples);
        let r = pow(f32(i) / f32(max(samples - 1, 1)), radius_exponent);
        let dir = vec2<f32>(cos(angle), sin(angle));
        let sp = p + rotation * (dir * (1.0 + r * (radius - 1.0)) / res);
        let neighbor = fx_tex_gl(sp).rgb;
        let sample_depth = fx_gtao_depth(sp);
        let sample_normal = fx_gtao_normal(sp);
        let view_pos_sample = fx_gtao_view_position(sp, sample_depth);
        let normal_similarity = pow(max(dot(view_normal, sample_normal), 0.0), normal_phi);
        let luma_diff = abs(dot(luma, neighbor) - dot(luma, center));
        let luma_similarity = max(1.0 - luma_diff / luma_phi, 0.0);
        let depth_diff = abs(dot(view_pos - view_pos_sample, view_normal));
        let depth_similarity = max(1.0 - depth_diff / depth_phi, 0.0);
        let w = luma_similarity * depth_similarity * normal_similarity;
        denoised = denoised + w * neighbor;
        total = total + w;
    }
    if (total > 0.0) {
        denoised = denoised / total;
    }
    return vec4<f32>(denoised, 1.0);
}

// 89: GTAOBlendShader, multiplied over the copied frame. params2.x:
// intensity.
fn fx_gtao_blend(uv: vec2<f32>) -> vec4<f32> {
    let t = fx_tex(uv);
    return fx_raw(vec4<f32>(mix(vec3<f32>(1.0), t.rgb, u.params2.x), t.a));
}

// 90: GTAODepthShader: one minus the linear depth (for an orthographic
// camera the depth is already linear). params2.x: PERSPECTIVE_CAMERA.
fn fx_gtao_depth_view(uv: vec2<f32>) -> vec4<f32> {
    var d = fx_hw_depth(uv);
    if (u.params2.x > 0.5) {
        d = view_z_to_ortho_depth(perspective_depth_to_view_z(d, u.ssao0.x, u.ssao0.y), u.ssao0.x, u.ssao0.y);
    }
    return fx_raw(vec4<f32>(vec3<f32>(1.0 - d), 1.0));
}

// ---- 91-92: threers's own: GodRaysPass ------------------------------------

// 91: the occlusion mask in `input_tex` (1 where light gets through) averaged
// along the line from the pixel toward the light, each sample `decay` times
// the last, from a jittered start so few samples band less. Within
// `sun_size` (in screen heights) of the light a sample counts, fading to
// nothing at the edge; 0 counts everywhere. params2: light uv, density (how
// far toward the light, 1 all the way), decay; params3: samples, sun size,
// aspect.
fn fx_god_rays(uv: vec2<f32>, frag: vec2<f32>) -> vec4<f32> {
    let light = u.params2.xy;
    let n = max(i32(u.params3.x + 0.5), 1);
    let dp = (light - uv) * (u.params2.z / f32(n));
    let jitter = fract(52.9829189 * fract(dot(frag, vec2<f32>(0.06711056, 0.00583715))));
    var p = uv + dp * jitter;
    var w = 1.0;
    var sum = 0.0;
    var total = 0.0;
    for (var i = 0; i < n; i = i + 1) {
        var s = fx_tex(p).r;
        if (u.params3.y > 0.0) {
            let d = length((p - light) * vec2<f32>(u.params3.z, 1.0));
            let k = max(1.0 - d / u.params3.y, 0.0);
            s = s * k * k;
        }
        sum = sum + s * w;
        total = total + w;
        w = w * u.params2.w;
        p = p + dp;
    }
    let r = sum / max(total, 1e-6);
    return vec4<f32>(r, r, r, 1.0);
}

// 92: `depth_tex`, filtered up from its own size, times params2.rgb and
// added to `input_tex` in linear light — the last step of GodRaysPass,
// LensFlarePass and HalationPass.
// params2.w: how much a lens-dirt texture in `normal_tex` modulates it.
// params3.x: alpha from what is added too (0 for the passes that leave it 0).
fn fx_add_scaled(uv: vec2<f32>) -> vec4<f32> {
    let c = fx_tex(uv);
    var k = u.params2.rgb;
    if (u.params2.w > 0.0) {
        k = k * mix(vec3<f32>(1.0), fx_normal_tex(uv).rgb, u.params2.w);
    }
    let add = k * fx_depth_tex(uv).rgb;
    var a = c.a;
    // params3.x (threers, GodRaysPass.preserveAlpha): what is added also covers, so it shows
    // over a transparent frame and the pixel stays valid premultiplied (colour ≤ alpha)
    if (u.params3.x > 0.5) {
        a = clamp(max(a, max(add.r, max(add.g, add.b))), 0.0, 1.0);
    }
    return fx_raw(vec4<f32>(c.rgb + add, a));
}

// ---- 93-94: threers's own: LensFlarePass ---------------------------------

// `input_tex` at `p` with red and blue pushed apart along `dir`, as a lens
// with chromatic aberration images them; nothing outside the frame.
fn fx_flare_tap(p: vec2<f32>, dir: vec2<f32>, ca: f32) -> vec3<f32> {
    if (any(p < vec2<f32>(0.0)) || any(p > vec2<f32>(1.0))) {
        return vec3<f32>(0.0);
    }
    return vec3<f32>(
        fx_tex(p + dir * ca).r,
        fx_tex(p).g,
        fx_tex(p - dir * ca).b,
    );
}

// 93: ghosts and a halo from the bright pass in `input_tex` (John Chapman's
// pseudo lens flare). Each ghost is the frame mirrored through the centre
// and stepped toward it, weighted toward the centre; the halo is a ring
// `halo` from the centre, round on screen. params2: ghosts, spacing, halo
// width, chromatic spread; params3: aspect, output scale.
fn fx_lens_flare(uv: vec2<f32>) -> vec4<f32> {
    let tc = vec2<f32>(1.0) - uv;
    let ghost_vec = (vec2<f32>(0.5) - tc) * u.params2.y;
    let dir = normalize(ghost_vec + vec2<f32>(1e-6));
    let ca = u.params2.w;
    var result = vec3<f32>(0.0);
    let n = i32(u.params2.x + 0.5);
    for (var i = 0; i < n; i = i + 1) {
        let p = tc + ghost_vec * f32(i);
        let w = pow(max(1.0 - length(vec2<f32>(0.5) - p) / 0.70710678, 0.0), 10.0);
        result = result + fx_flare_tap(p, dir, ca) * w;
    }
    if (u.params2.z > 0.0) {
        let aspect = vec2<f32>(u.params3.x, 1.0);
        let to_centre = (vec2<f32>(0.5) - tc) * aspect;
        let hv = normalize(to_centre + vec2<f32>(1e-6)) / aspect * u.params2.z;
        let hp = tc + hv;
        let w = pow(max(1.0 - length((vec2<f32>(0.5) - hp) * aspect) / 0.70710678, 0.0), 5.0);
        result = result + fx_flare_tap(hp, dir, ca) * w;
    }
    return vec4<f32>(result * u.params3.y, 1.0);
}

// 94: one pass of Kawase's light streak along params2.xy (the tap step in
// uv): taps 4^pass apart, each `falloff^(4^pass · |i|)`, so three passes
// make one exponential tail. Normalised, then times params2.w. params2.z:
// falloff; params3.x: 4^pass.
fn fx_streak(uv: vec2<f32>) -> vec4<f32> {
    let b = u.params3.x;
    var sum = vec3<f32>(0.0);
    var total = 0.0;
    for (var i = -4; i <= 4; i = i + 1) {
        let w = pow(u.params2.z, b * abs(f32(i)));
        sum = sum + fx_tex(uv + u.params2.xy * (b * f32(i))).rgb * w;
        total = total + w;
    }
    return vec4<f32>(sum / total * u.params2.w, 1.0);
}

// ---- 95: threers's own: LensDistortionShader -----------------------------

// 95: barrel (positive) or pincushion (negative) distortion, `k1 r² + k2 r⁴`
// on the aspect-corrected radius (1 at the corners), divided by `scale` to zoom past the
// edges; red and blue distorted `chromatic` more and less than green.
// Outside the source: black. params2: k1, k2, scale, chromatic.
fn fx_lens_distort(uv: vec2<f32>, k: f32) -> vec2<f32> {
    let dim = vec2<f32>(textureDimensions(input_tex, 0));
    let aspect = vec2<f32>(dim.x / dim.y, 1.0);
    let p = (uv - vec2<f32>(0.5)) * aspect;
    // 1 at the corners, so `k1` is how far they move.
    let r2 = dot(p, p) / (0.25 * (1.0 + aspect.x * aspect.x));
    let f = (1.0 + u.params2.x * r2 + u.params2.y * r2 * r2) * k / max(u.params2.z, 1e-3);
    return p * f / aspect + vec2<f32>(0.5);
}

fn fx_lens_distortion_tap(uv: vec2<f32>) -> vec4<f32> {
    if (any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0))) {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    return fx_tex(uv);
}

fn fx_lens_distortion(uv: vec2<f32>) -> vec4<f32> {
    let ca = u.params2.w;
    let g = fx_lens_distortion_tap(fx_lens_distort(uv, 1.0));
    let r = fx_lens_distortion_tap(fx_lens_distort(uv, 1.0 + ca)).r;
    let b = fx_lens_distortion_tap(fx_lens_distort(uv, 1.0 - ca)).b;
    return fx_raw(vec4<f32>(r, g.g, b, g.a));
}

// ---- 96: threers's own: InkEdgesPass -------------------------------------

// 96: lines where the depth jumps or the surface turns, from the normal
// prepass in `normal_tex` and its depth, `thickness` pixels out either way.
// Depth: the second difference of 1/z across the pixel, against 1/z there.
// On any plane 1/z is linear on screen, so a floor running off to the
// horizon reads as no edge however steeply its depth climbs, and only a
// jump or a crease does. Normals: how far they turn across the pixel.
// params2: depth threshold, normal threshold, thickness, opacity; params3:
// colour, paper (1 draws on white rather than over the frame).
fn fx_ink_w(p: vec2<f32>) -> f32 {
    return 1.0 / max(-fx_gtao_view_position(p, fx_gtao_depth(p)).z, 1e-4);
}

// The second difference of 1/z along `d`. A side past the frame's edge is
// continued in a straight line from the other, so the border draws nothing.
fn fx_ink_bend(p: vec2<f32>, d: vec2<f32>, wc: f32) -> f32 {
    let a = p - d;
    let b = p + d;
    let a_in = all(a >= vec2<f32>(0.0)) && all(a <= vec2<f32>(1.0));
    let b_in = all(b >= vec2<f32>(0.0)) && all(b <= vec2<f32>(1.0));
    if (!a_in || !b_in) {
        return 0.0;
    }
    return abs(fx_ink_w(a) + fx_ink_w(b) - 2.0 * wc);
}

fn fx_ink_edges(uv: vec2<f32>, res: vec2<f32>) -> vec4<f32> {
    let p = gl_uv(uv);
    let d = u.params2.z / res;
    let dx = vec2<f32>(d.x, 0.0);
    let dy = vec2<f32>(0.0, d.y);
    let wc = fx_ink_w(p);
    let lap = max(fx_ink_bend(p, dx, wc), fx_ink_bend(p, dy, wc)) / max(wc, 1e-6);
    let dt = u.params2.x;
    let depth_edge = smoothstep(dt, dt * 2.0, lap);
    let turn = max(
        1.0 - dot(fx_gtao_normal(p - dx), fx_gtao_normal(p + dx)),
        1.0 - dot(fx_gtao_normal(p - dy), fx_gtao_normal(p + dy)),
    );
    let nt = u.params2.y;
    let normal_edge = smoothstep(nt, nt * 2.0, turn);
    let edge = max(depth_edge, normal_edge) * u.params2.w;
    var base = fx_tex(uv);
    if (u.params3.w > 0.5) {
        base = vec4<f32>(1.0);
    }
    return fx_raw(vec4<f32>(mix(base.rgb, u.params3.xyz, edge), base.a));
}

// ---- 97-98: threers's own: DepthOfFieldPass ------------------------------

// 97: the frame with each pixel's circle of confusion in alpha, in pixels,
// signed (negative in front of the focus). By depth: `blur · (z − focus) / z`,
// a thin lens's, less a sharp band `range` deep around the focus. Tilt-shift:
// by height on screen instead — sharp within `band` of `centre`, blurring
// over `feather`. params2: focus, range, blur, tilt-shift; params3: centre,
// band, feather (screen heights, from the top).
fn fx_dof_coc(uv: vec2<f32>) -> vec4<f32> {
    let c = fx_tex(uv);
    let blur = u.params2.z;
    var coc = 0.0;
    if (u.params2.w > 0.5) {
        let off = abs(uv.y - u.params3.x) - u.params3.y * 0.5;
        coc = blur * clamp(off / max(u.params3.z, 1e-4), 0.0, 1.0);
    } else {
        let z = -fx_gtao_view_position(gl_uv(uv), fx_hw_depth(uv)).z;
        let dz = z - u.params2.x;
        let outside = sign(dz) * max(abs(dz) - u.params2.y * 0.5, 0.0);
        coc = clamp(blur * outside / max(z, 1e-4), -blur, blur);
    }
    return vec4<f32>(c.rgb, coc);
}

// 98: the gather over the circle-of-confusion frame (Dennis Gustafsson's
// single-pass bokeh): taps on a golden-angle spiral out to `blur` pixels,
// each counted where its own circle reaches the centre, and blended toward
// the running mean where it does not. A tap behind the centre counts out to
// between one and two of the centre's circles, whatever its own: the
// background does not blur over a subject in focus, and a blurred subject's
// edge shows what is behind it. One in front spreads over by its own. params2: blur, samples,
// depth ordering (0 for tilt-shift, which has none).
// The aperture: the kernel buffer's [0] holds blades (0 for round), their
// rotation, the anamorphic squeeze (above 1 stretches bokeh tall) and the
// cat's-eye cut toward the frame's edge. A tap at radius `r` and angle
// `theta` on the round spiral moves to where that point of the aperture is:
// out to the polygon's edge along `theta`, squeezed, and dropped where the
// lens barrel's second circle, offset from the first toward the frame's
// edge, does not reach.
fn fx_bokeh_tap(uv: vec2<f32>, r: f32, theta: f32) -> vec3<f32> {
    let shape = ssao_kernel_buf.samples[0];
    var k = 1.0;
    let blades = floor(shape.x + 0.5);
    if (blades >= 3.0) {
        let seg = 6.28318531 / blades;
        let a = theta - shape.y;
        let local = a - seg * floor(a / seg) - seg * 0.5;
        k = cos(seg * 0.5) / cos(local);
    }
    var o = vec2<f32>(cos(theta), sin(theta)) * k;
    o.x = o.x / max(shape.z, 1e-3);
    var keep = 1.0;
    if (shape.w > 0.0) {
        let pull = (uv - vec2<f32>(0.5)) * 2.0 * shape.w;
        if (length(o * r + pull) > 1.0) {
            keep = 0.0;
        }
    }
    return vec3<f32>(o, keep);
}

fn fx_dof_gather(uv: vec2<f32>, res: vec2<f32>) -> vec4<f32> {
    // Nearest texels: a filtered tap would pair one pixel's colour with a
    // circle averaged across an edge, and leak a sharp subject outward.
    let centre = fx_load(uv);
    let c0 = centre.a;
    let r0 = abs(c0);
    let n = max(i32(u.params2.y + 0.5), 1);
    var color = centre.rgb;
    var tot = 1.0;
    for (var i = 0; i < n; i = i + 1) {
        let r = sqrt((f32(i) + 0.5) / f32(n)) * u.params2.x;
        let theta = f32(i) * 2.39996323;
        let tap = fx_bokeh_tap(uv, sqrt((f32(i) + 0.5) / f32(n)), theta);
        if (tap.z < 0.5) {
            continue;
        }
        let s = fx_load(uv + tap.xy * r / res);
        var sc = abs(s.a);
        if (u.params2.z > 0.5 && s.a > c0) {
            // Behind the centre: cut to twice the centre's circle, and seen
            // out to the centre's own — a blurred subject's edge is partly
            // see-through, a sharp one not at all.
            sc = clamp(sc, r0, r0 * 2.0);
        }
        let m = smoothstep(r - 0.5, r + 0.5, sc);
        color = color + mix(color / tot, s.rgb, m);
        tot = tot + 1.0;
    }
    return fx_raw(vec4<f32>(color / tot, 1.0));
}

// ---- 99-101: threers's own: Kuwahara, CRT and heat-haze shaders ----------

// 99: Kuwahara: of the four `radius`-texel squares meeting at the pixel,
// the mean of the one whose luminance varies least — flat patches, edges
// kept: a painted look. params2.x: radius.
fn fx_kuwahara(uv: vec2<f32>) -> vec4<f32> {
    let t = vec2<f32>(1.0) / vec2<f32>(textureDimensions(input_tex, 0));
    let r = clamp(i32(u.params2.x + 0.5), 1, 8);
    let luma = vec3<f32>(0.2126, 0.7152, 0.0722);
    var best = fx_tex(uv);
    var best_var = 1e30;
    for (var q = 0; q < 4; q = q + 1) {
        let sx = select(-1.0, 1.0, q == 1 || q == 3);
        let sy = select(-1.0, 1.0, q >= 2);
        var sum = vec3<f32>(0.0);
        var sum_l = 0.0;
        var sum_l2 = 0.0;
        for (var j = 0; j <= r; j = j + 1) {
            for (var i = 0; i <= r; i = i + 1) {
                let c = fx_tex(uv + vec2<f32>(sx * f32(i), sy * f32(j)) * t).rgb;
                let l = dot(c, luma);
                sum = sum + c;
                sum_l = sum_l + l;
                sum_l2 = sum_l2 + l * l;
            }
        }
        let k = f32((r + 1) * (r + 1));
        let mean_l = sum_l / k;
        let v = sum_l2 / k - mean_l * mean_l;
        if (v < best_var) {
            best_var = v;
            best = vec4<f32>(sum / k, best.a);
        }
    }
    return fx_raw(best);
}

// 100: a CRT: the picture bulged onto a curved tube (black past its edge),
// `lines` scanlines down the screen darkened by `scanlines`, and an aperture
// grille of red, green and blue columns `mask` deep, brightened back so
// mid-grey stays mid-grey. params2: curvature, scanlines, lines, mask.
fn fx_crt(uv: vec2<f32>, frag: vec2<f32>) -> vec4<f32> {
    var p = uv * 2.0 - vec2<f32>(1.0);
    p = p * (vec2<f32>(1.0) + u.params2.x * p.yx * p.yx);
    let q = p * 0.5 + vec2<f32>(0.5);
    if (any(q < vec2<f32>(0.0)) || any(q > vec2<f32>(1.0))) {
        return fx_raw(vec4<f32>(0.0, 0.0, 0.0, 1.0));
    }
    let c = fx_tex(q);
    let scan = 1.0 - u.params2.y * (0.5 - 0.5 * cos(q.y * u.params2.z * 6.28318531));
    let column = i32(floor(frag.x)) % 3;
    var mask = vec3<f32>(1.0 - u.params2.w);
    if (column == 0) { mask.r = 1.0; }
    if (column == 1) { mask.g = 1.0; }
    if (column == 2) { mask.b = 1.0; }
    let keep = (1.0 - u.params2.y * 0.5) * (1.0 - u.params2.w * 2.0 / 3.0);
    return fx_raw(vec4<f32>(c.rgb * scan * mask / max(keep, 1e-3), c.a));
}

// 101: heat haze: the frame displaced by a few crossed travelling waves,
// `strength` in uv at most, `scale` waves across the screen, moving at
// `speed` per second of `time`. params2: strength, scale, speed, time.
fn fx_heat_haze(uv: vec2<f32>) -> vec4<f32> {
    let k = u.params2.y * 6.28318531;
    let t = u.params2.w * u.params2.z;
    let o = vec2<f32>(
        sin(uv.y * k + t) * cos(uv.x * k * 0.73 + t * 1.31)
            + 0.5 * sin(uv.y * k * 2.17 - t * 1.7 + 1.3),
        cos(uv.x * k * 1.13 - t * 0.87) * sin(uv.y * k * 0.61 + t * 0.59)
            + 0.5 * cos(uv.x * k * 1.93 + t * 2.1 + 0.4),
    ) / 1.5;
    return fx_raw(fx_tex(clamp(uv + o * u.params2.x, vec2<f32>(0.0), vec2<f32>(1.0))));
}

// ---- 102-104: MotionBlurPass with per-object velocities -----------------
//
// McGuire, Hennessy, Bukowski and Osman's reconstruction filter (2012):
// velocities are gathered into tiles as wide as the longest blur and spread
// to their neighbours, so a pixel knows when something moving past it
// should smear over it; then each pixel samples along its neighbourhood's
// strongest velocity, weighing each sample by whether it, or the pixel, is
// in front and moving far enough to cover the other. `normal_tex` is the
// velocity prepass (texture-space uv per frame in rg, alpha 1 where a mesh
// was drawn) and `hw_depth_tex` its depth; where no mesh was drawn the
// velocity is the camera's alone, reprojected through `inv_proj` (this
// frame's inverse view-projection) and `proj` (last frame's).
// params2: intensity, samples, max blur (uv), tile size (pixels); params3.x:
// perspective.

// The velocity at `uv` as drawn — a mesh's own, else the camera's — in
// texture-space uv per frame.
fn fx_mb_raw_velocity(uv: vec2<f32>) -> vec2<f32> {
    let m = fx_normal_tex(uv);
    var v = m.xy;
    if (m.a < 0.5) {
        let p = gl_uv(uv);
        let ndc = vec4<f32>(p * 2.0 - vec2<f32>(1.0), fx_hw_depth(uv), 1.0);
        let world = u.inv_proj * ndc;
        let prev = u.proj * vec4<f32>(world.xyz / world.w, 1.0);
        v = vec2<f32>(0.0);
        if (prev.w > 0.0) {
            let g = p - (prev.xy / prev.w * 0.5 + vec2<f32>(0.5));
            v = vec2<f32>(g.x, -g.y);
        }
    }
    return v;
}

// The raw velocity through the shutter (`intensity`) and capped at the
// longest blur.
fn fx_mb_velocity(uv: vec2<f32>) -> vec2<f32> {
    var v = fx_mb_raw_velocity(uv) * u.params2.x;
    let len = length(v);
    if (len > u.params2.z) {
        v = v * (u.params2.z / len);
    }
    return v;
}

// 102: the longest velocity in each tile. At most 16 × 16 taps a tile,
// strided past that.
fn fx_motion_tile_max(frag: vec2<f32>) -> vec4<f32> {
    let full = vec2<f32>(textureDimensions(normal_tex, 0));
    let tile = max(i32(u.params2.w + 0.5), 1);
    let stride = max(tile / 16, 1);
    let origin = floor(frag) * f32(tile);
    var best = vec2<f32>(0.0);
    var best_len = 0.0;
    for (var j = 0; j < tile; j = j + stride) {
        for (var i = 0; i < tile; i = i + stride) {
            let uv = (origin + vec2<f32>(f32(i), f32(j)) + vec2<f32>(0.5)) / full;
            if (uv.x > 1.0 || uv.y > 1.0) {
                continue;
            }
            let v = fx_mb_velocity(uv);
            let l = dot(v, v);
            if (l > best_len) {
                best_len = l;
                best = v;
            }
        }
    }
    return vec4<f32>(best, 0.0, 1.0);
}

// 103: the longest of a tile's and its eight neighbours' maxima.
fn fx_motion_neighbor_max(uv: vec2<f32>) -> vec4<f32> {
    let t = vec2<f32>(1.0) / vec2<f32>(textureDimensions(input_tex, 0));
    var best = vec2<f32>(0.0);
    var best_len = 0.0;
    for (var j = -1; j <= 1; j = j + 1) {
        for (var i = -1; i <= 1; i = i + 1) {
            let v = fx_load(uv + vec2<f32>(f32(i), f32(j)) * t).xy;
            let l = dot(v, v);
            if (l > best_len) {
                best_len = l;
                best = v;
            }
        }
    }
    return vec4<f32>(best, 0.0, 1.0);
}

fn fx_mb_z(uv: vec2<f32>) -> f32 {
    let d = fx_hw_depth(uv);
    if (u.params3.x > 0.5) {
        return -perspective_depth_to_view_z(d, u.ssao0.x, u.ssao0.y);
    }
    return u.ssao0.x + d * (u.ssao0.y - u.ssao0.x);
}

// 1 where `zb` is in front of `za` (distances, so nearer is smaller),
// fading to 0 over 1% of `za` as `zb` passes behind it. The paper's z is
// view-space, negative, hence the order of the subtraction here.
fn fx_mb_soft_depth(za: f32, zb: f32) -> f32 {
    return clamp(1.0 - (zb - za) / (0.01 * max(za, 1e-4)), 0.0, 1.0);
}

fn fx_mb_cone(d: f32, v: f32) -> f32 {
    return clamp(1.0 - d / max(v, 1e-4), 0.0, 1.0);
}

fn fx_mb_cylinder(d: f32, v: f32) -> f32 {
    return 1.0 - smoothstep(0.95 * v, 1.05 * v, d);
}

// 104: the gather. Velocities as pixels; each spans the shutter centred on
// the pixel, so half of it either way. `depth_tex`: the neighbour maxima.
fn fx_motion_gather(uv: vec2<f32>, res: vec2<f32>, frag: vec2<f32>) -> vec4<f32> {
    let base = fx_tex(uv);
    let vn = fx_depth_tex(uv).xy * res * 0.5;
    let vn_len = length(vn);
    if (vn_len < 0.5) {
        return fx_raw(base);
    }
    let vx_len = max(length(fx_mb_velocity(uv) * res * 0.5), 0.5);
    let zx = fx_mb_z(uv);
    let n = max(i32(u.params2.y + 0.5), 2);
    let jitter = fx_three_rand(frag * 0.013) - 0.5;
    var weight = 1.0 / vx_len;
    var sum = base.rgb * weight;
    for (var i = 0; i < n; i = i + 1) {
        if (i == (n - 1) / 2) {
            continue;
        }
        let t = mix(-1.0, 1.0, (f32(i) + jitter + 1.0) / f32(n + 1));
        let y = uv + vn * t / res;
        let d = vn_len * abs(t);
        let vy_len = max(length(fx_mb_velocity(y) * res * 0.5), 0.5);
        let zy = fx_mb_z(y);
        let front = fx_mb_soft_depth(zx, zy);
        let back = fx_mb_soft_depth(zy, zx);
        let a = front * fx_mb_cone(d, vy_len)
            + back * fx_mb_cone(d, vx_len)
            + fx_mb_cylinder(d, vy_len) * fx_mb_cylinder(d, vx_len) * 2.0;
        weight = weight + a;
        sum = sum + fx_tex(y).rgb * a;
    }
    return fx_raw(vec4<f32>(sum / weight, base.a));
}

// ---- 105-108: threers's own: CAS, dither, posterize and hatching ---------

// 105: AMD's contrast-adaptive sharpening (FidelityFX CAS): the cross of
// neighbours pulls the pixel away from them by an amount that shrinks where
// the local contrast is already high, so edges sharpen without halos. Values
// above 1 are sharpened at their own scale. params2.x: sharpness, 0–1.
fn fx_cas(uv: vec2<f32>) -> vec4<f32> {
    let t = vec2<f32>(1.0) / vec2<f32>(textureDimensions(input_tex, 0));
    let centre = fx_tex(uv);
    let n = fx_tex(uv + vec2<f32>(0.0, -t.y)).rgb;
    let so = fx_tex(uv + vec2<f32>(0.0, t.y)).rgb;
    let we = fx_tex(uv + vec2<f32>(-t.x, 0.0)).rgb;
    let ea = fx_tex(uv + vec2<f32>(t.x, 0.0)).rgb;
    let mn0 = min(centre.rgb, min(min(n, so), min(we, ea)));
    let mx0 = max(centre.rgb, max(max(n, so), max(we, ea)));
    let peak = max(max(mx0.r, max(mx0.g, mx0.b)), 1.0);
    let mn = mn0 / peak;
    let mx = mx0 / peak;
    let amp = sqrt(clamp(min(mn, vec3<f32>(1.0) - mx) / max(mx, vec3<f32>(1e-5)), vec3<f32>(0.0), vec3<f32>(1.0)));
    let w = amp * (-1.0 / mix(8.0, 5.0, clamp(u.params2.x, 0.0, 1.0)));
    let rgb = (centre.rgb + (n + so + we + ea) * w) / (vec3<f32>(1.0) + 4.0 * w);
    return fx_raw(vec4<f32>(max(rgb, vec3<f32>(0.0)), centre.a));
}

// The 4 × 4 Bayer threshold at a pixel, in (0, 1): the bit-reversed
// interleave of x ^ y and y.
fn fx_bayer4(p: vec2<i32>) -> f32 {
    let x = p.x & 3;
    let y = p.y & 3;
    let a = x ^ y;
    let v = ((a & 1) << 3u) | ((y & 1) << 2u) | (a & 2) | ((y & 2) >> 1u);
    return (f32(v) + 0.5) / 16.0;
}

// 106: ordered dithering to `levels` per channel, on the sRGB-encoded
// colour, in Bayer cells `scale` pixels wide; `mono` makes it the luminance
// alone (two levels is 1-bit). params2: levels, scale, mono.
fn fx_dither(uv: vec2<f32>, frag: vec2<f32>) -> vec4<f32> {
    let c = fx_tex(uv);
    let n = max(u.params2.x, 2.0) - 1.0;
    let cell = vec2<i32>(floor(frag / max(u.params2.y, 1.0)));
    let b = fx_bayer4(cell) - 0.5;
    var e = postfx_srgb_encode(clamp(c.rgb, vec3<f32>(0.0), vec3<f32>(1.0)));
    if (u.params2.z > 0.5) {
        e = vec3<f32>(dot(e, vec3<f32>(0.2126, 0.7152, 0.0722)));
    }
    let q = clamp(floor(e * n + vec3<f32>(b + 0.5)) / n, vec3<f32>(0.0), vec3<f32>(1.0));
    return fx_raw(vec4<f32>(postfx_srgb_decode(q), c.a));
}

// 107: posterize: `levels` steps per channel on the sRGB-encoded colour,
// spaced by `gamma` (above 1 gives the shadows more of them). params2:
// levels, gamma.
fn fx_posterize(uv: vec2<f32>) -> vec4<f32> {
    let c = fx_tex(uv);
    let n = max(u.params2.x, 2.0) - 1.0;
    let g = max(u.params2.y, 0.05);
    let e = pow(postfx_srgb_encode(clamp(c.rgb, vec3<f32>(0.0), vec3<f32>(1.0))), vec3<f32>(1.0 / g));
    let q = pow(round(e * n) / n, vec3<f32>(g));
    return fx_raw(vec4<f32>(postfx_srgb_decode(q), c.a));
}

// A line `thickness` pixels wide every `spacing` along `v`, antialiased.
fn fx_hatch_line(v: f32, spacing: f32, thickness: f32) -> f32 {
    let d = abs(fract(v / spacing) - 0.5) * spacing;
    return 1.0 - smoothstep(thickness * 0.5 - 0.5, thickness * 0.5 + 0.5, d);
}

// 108: pen hatching: the darker the (encoded) luminance, the more layers of
// lines — one diagonal, then the other, then horizontals, then a second
// diagonal between the first — on paper that is white, or the frame's own
// colour by `tint`. params2: spacing, thickness, tint; params3.rgb: ink.
fn fx_hatching(uv: vec2<f32>, frag: vec2<f32>) -> vec4<f32> {
    let c = fx_tex(uv);
    let l = dot(postfx_srgb_encode(clamp(c.rgb, vec3<f32>(0.0), vec3<f32>(1.0))), vec3<f32>(0.2126, 0.7152, 0.0722));
    let sp = max(u.params2.x, 2.0);
    let th = max(u.params2.y, 0.5);
    var ink = 0.0;
    ink = max(ink, fx_hatch_line(frag.x + frag.y, sp, th) * (1.0 - smoothstep(0.8, 0.9, l)));
    ink = max(ink, fx_hatch_line(frag.x - frag.y, sp, th) * (1.0 - smoothstep(0.55, 0.65, l)));
    ink = max(ink, fx_hatch_line(frag.y, sp, th) * (1.0 - smoothstep(0.3, 0.4, l)));
    ink = max(ink, fx_hatch_line(frag.x + frag.y + sp * 0.5, sp, th) * (1.0 - smoothstep(0.1, 0.2, l)));
    let peak = max(max(c.r, max(c.g, c.b)), 1e-4);
    let paper = mix(vec3<f32>(1.0), c.rgb / peak, clamp(u.params2.z, 0.0, 1.0));
    return fx_raw(vec4<f32>(mix(paper, u.params3.rgb, ink), c.a));
}

// ---- 109: threers's own: HeightFogPass ------------------------------------

// 109: exponential height fog: the fog's density falls by e every
// 1/`falloff` above `base`, integrated in closed form along the view ray
// from `start` on, and lit by the sun as it looks toward it. `hw_depth_tex`:
// a depth prepass; `inv_proj`: this frame's inverse view-projection. The
// kernel buffer: [0] fog colour, density; [1] sun colour, exponent; [2] the
// direction to the sun, falloff; [3] the camera's position, base height;
// [4] start, the most it hides, the sky's distance.
fn fx_height_fog(uv: vec2<f32>) -> vec4<f32> {
    let c = fx_tex(uv);
    let k0 = ssao_kernel_buf.samples[0];
    let k1 = ssao_kernel_buf.samples[1];
    let k2 = ssao_kernel_buf.samples[2];
    let k3 = ssao_kernel_buf.samples[3];
    let k4 = ssao_kernel_buf.samples[4];
    let d = fx_hw_depth(uv);
    let p = gl_uv(uv);
    let w = u.inv_proj * vec4<f32>(p * 2.0 - vec2<f32>(1.0), d, 1.0);
    let world = w.xyz / w.w;
    let cam = k3.xyz;
    let dir = normalize(world - cam);
    var dist = length(world - cam);
    if (d >= 1.0) {
        dist = k4.z;
    }
    let len = max(dist - k4.x, 0.0);
    let falloff = max(k2.w, 1e-5);
    let h_start = cam.y + dir.y * k4.x - k3.w;
    let fh = falloff * dir.y * len;
    var along = 1.0;
    if (abs(fh) > 1e-4) {
        along = (1.0 - exp(-fh)) / fh;
    }
    let optical = k0.w * exp(-falloff * h_start) * len * along;
    let amount = min(1.0 - exp(-optical), k4.y);
    let sun = pow(max(dot(dir, k2.xyz), 0.0), max(k1.w, 1.0));
    let fog = k0.rgb + k1.rgb * sun;
    return fx_raw(vec4<f32>(mix(c.rgb, fog, amount), c.a));
}

// ---- 110: threers's own: ContactShadowsPass -------------------------------

// 110: a short march toward the light through the depth buffer from each
// surface: where it passes behind something within `thickness`, the pixel is
// in a contact shadow, softer the further along it was found. `inv_proj` and
// `proj` are the camera's projection and its inverse (view space).
// params2: length, steps, thickness, intensity; params3.xyz: the direction
// to the light in view space.
fn fx_contact_shadows(uv: vec2<f32>, frag: vec2<f32>) -> vec4<f32> {
    let c = fx_tex(uv);
    let d = fx_hw_depth(uv);
    if (d >= 1.0) {
        return fx_raw(c);
    }
    let v = fx_gtao_view_position(gl_uv(uv), d);
    let n = max(i32(u.params2.y + 0.5), 1);
    let dir = normalize(u.params3.xyz);
    let stride = u.params2.x / f32(n);
    let jitter = fx_three_rand(frag * 0.017);
    let eps = 0.002 * abs(v.z);
    var shadow = 0.0;
    for (var i = 0; i < n; i = i + 1) {
        let q = v + dir * stride * (f32(i) + jitter + 0.5);
        let clip = u.proj * vec4<f32>(q, 1.0);
        if (clip.w <= 0.0) {
            break;
        }
        let g = clip.xy / clip.w * 0.5 + vec2<f32>(0.5);
        if (any(g < vec2<f32>(0.0)) || any(g > vec2<f32>(1.0))) {
            break;
        }
        let sd = fx_gtao_depth(g);
        if (sd >= 1.0) {
            continue;
        }
        let scene_z = fx_gtao_view_position(g, sd).z;
        let behind = scene_z - q.z;
        if (behind > eps && behind < u.params2.z) {
            shadow = 1.0 - f32(i) / f32(n);
            break;
        }
    }
    return fx_raw(vec4<f32>(c.rgb * (1.0 - u.params2.w * shadow), c.a));
}

// ---- 111-113: threers's own: SsgiPass -------------------------------------

// A hash of a pixel, a ray and a frame, in [0, 1).
fn fx_ssgi_hash(p: vec2<f32>, k: f32) -> f32 {
    return fract(sin(dot(p, vec2<f32>(12.9898, 78.233)) + k * 37.719) * 43758.5453);
}

// 111: one bounce of indirect light, gathered in screen space: cosine-
// weighted rays from each surface over its normal, marched through the
// depth buffer; where one hits a surface facing it, it brings back the
// lit colour seen there. `normal_tex` / `hw_depth_tex`: a normal prepass
// (view normals); `proj` / `inv_proj`: the projection and its inverse.
// params2: radius, rays, steps, thickness; params3.x: the frame, for noise.
fn fx_ssgi(uv: vec2<f32>, frag: vec2<f32>) -> vec4<f32> {
    let p = gl_uv(uv);
    let d = fx_gtao_depth(p);
    if (d >= 1.0) {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    let v = fx_gtao_view_position(p, d);
    let nrm = fx_gtao_normal(p);
    var up = vec3<f32>(0.0, 1.0, 0.0);
    if (abs(nrm.y) > 0.9) {
        up = vec3<f32>(1.0, 0.0, 0.0);
    }
    let tx = normalize(cross(up, nrm));
    let ty = cross(nrm, tx);
    let rays = max(i32(u.params2.y + 0.5), 1);
    let steps = max(i32(u.params2.z + 0.5), 1);
    let seed = u.params3.x;
    var sum = vec3<f32>(0.0);
    for (var r = 0; r < rays; r = r + 1) {
        let e1 = fx_ssgi_hash(frag, f32(r) * 2.0 + seed);
        let e2 = fx_ssgi_hash(frag + vec2<f32>(17.0, 31.0), f32(r) * 2.0 + 1.0 + seed);
        let phi = 6.28318531 * e1;
        let sr = sqrt(e2);
        let dir = normalize(tx * (cos(phi) * sr) + ty * (sin(phi) * sr) + nrm * sqrt(max(1.0 - e2, 0.0)));
        let jitter = fx_ssgi_hash(frag + vec2<f32>(5.0, 3.0), f32(r) + seed);
        for (var i = 0; i < steps; i = i + 1) {
            let t = (f32(i) + jitter + 0.5) / f32(steps);
            let q = v + dir * (u.params2.x * t * t) + nrm * (0.01 * abs(v.z));
            let clip = u.proj * vec4<f32>(q, 1.0);
            if (clip.w <= 0.0) {
                break;
            }
            let g = clip.xy / clip.w * 0.5 + vec2<f32>(0.5);
            if (any(g < vec2<f32>(0.0)) || any(g > vec2<f32>(1.0))) {
                break;
            }
            let sd = fx_gtao_depth(g);
            if (sd >= 1.0) {
                continue;
            }
            let hit = fx_gtao_view_position(g, sd);
            let behind = hit.z - q.z;
            if (behind > 0.0 && behind < u.params2.w) {
                if (dot(fx_gtao_normal(g), -dir) > 0.0) {
                    sum = sum + fx_tex_gl(g).rgb;
                }
                break;
            }
        }
    }
    return vec4<f32>(sum / f32(rays), 1.0);
}

// 112: a separable blur of the indirect light that stays on its surface:
// taps weighted down by the depth gap (relative) and the normals' turn.
// `normal_tex` / `hw_depth_tex`: the normal prepass. params2.xy: the tap
// step in uv.
fn fx_ssgi_denoise(uv: vec2<f32>) -> vec4<f32> {
    let p = gl_uv(uv);
    let d = fx_gtao_depth(p);
    if (d >= 1.0) {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    let z = fx_gtao_view_position(p, d).z;
    let nrm = fx_gtao_normal(p);
    var sum = vec3<f32>(0.0);
    var total = 0.0;
    for (var i = -6; i <= 6; i = i + 1) {
        let q = uv + u.params2.xy * f32(i);
        let qp = gl_uv(q);
        let qd = fx_gtao_depth(qp);
        if (qd >= 1.0) {
            continue;
        }
        let qz = fx_gtao_view_position(qp, qd).z;
        let w = exp(-f32(i * i) / 18.0)
            * exp(-abs(qz - z) / (0.02 * abs(z)))
            * pow(max(dot(nrm, fx_gtao_normal(qp)), 0.0), 8.0);
        sum = sum + fx_tex(q).rgb * w;
        total = total + w;
    }
    return vec4<f32>(sum / max(total, 1e-5), 1.0);
}

// 113: the frame plus `intensity` × the indirect light in `depth_tex`,
// coloured by the surface: the frame's own colour scaled to its brightest
// channel stands in for the albedo, so a white floor takes a red wall's
// bounce and a black one none. params2.x: intensity.
fn fx_ssgi_composite(uv: vec2<f32>) -> vec4<f32> {
    let c = fx_tex(uv);
    let peak = max(max(c.r, max(c.g, c.b)), 0.05);
    let albedo = clamp(c.rgb / peak, vec3<f32>(0.0), vec3<f32>(1.0));
    return fx_raw(vec4<f32>(c.rgb + u.params2.x * fx_depth_tex(uv).rgb * albedo, c.a));
}

// ---- 114: threers's own: TemporalAaPass -----------------------------------

fn fx_taa_ycocg(c: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        dot(c, vec3<f32>(0.25, 0.5, 0.25)),
        dot(c, vec3<f32>(0.5, 0.0, -0.5)),
        dot(c, vec3<f32>(-0.25, 0.5, -0.25)),
    );
}

fn fx_taa_rgb(c: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(c.x + c.y - c.z, c.x + c.z, c.x - c.y - c.z);
}

// 114: the temporal resolve. `input_tex`: this frame, jittered; `depth_tex`:
// the history; `normal_tex` / `hw_depth_tex`: the velocity prepass, read at
// the nearest of the 3 × 3 so edges move with what is in front. The history
// is fetched where the pixel was, clipped to the box of this frame's 3 × 3
// neighbourhood (mean ± `gamma` deviations, in YCoCg) so what was uncovered
// or changed does not ghost, and blended in with weights that fall with
// brightness so a firefly does not flicker. params2: this frame's weight,
// gamma, first frame.
// A [0, 1] depth to distance from the camera, with the frame's near and
// far planes (`ssao0.xy`); perspective only, which is what the temporal
// passes draw with.
fn fx_taa_linear_depth(z: f32) -> f32 {
    let n = u.ssao0.x;
    let f = u.ssao0.y;
    return n * f / max(f - z * (f - n), 1e-6);
}

fn fx_taa_resolve(uv: vec2<f32>) -> vec4<f32> {
    let t = vec2<f32>(1.0) / vec2<f32>(textureDimensions(input_tex, 0));
    let cur = fx_tex(uv);
    var m1 = vec3<f32>(0.0);
    var m2 = vec3<f32>(0.0);
    var nearest = 2.0;
    var at = uv;
    for (var j = -1; j <= 1; j = j + 1) {
        for (var i = -1; i <= 1; i = i + 1) {
            let q = uv + vec2<f32>(f32(i), f32(j)) * t;
            let y = fx_taa_ycocg(fx_tex(q).rgb);
            m1 = m1 + y;
            m2 = m2 + y * y;
            let qd = fx_hw_depth(q);
            if (qd < nearest) {
                nearest = qd;
                at = q;
            }
        }
    }
    if (u.params2.z > 0.5) {
        return fx_raw(cur);
    }
    let prev_uv = uv - fx_mb_raw_velocity(at);
    if (any(prev_uv < vec2<f32>(0.0)) || any(prev_uv > vec2<f32>(1.0))) {
        return fx_raw(cur);
    }
    // params2.w: disocclusion. Where the motion is the camera's (no mesh
    // velocity at `at`), the surface here now should have been at
    // `prev_uv`'s depth last frame; last frame's depth (in `noise_tex`)
    // nearer than that means something hid it then, and the history at
    // `prev_uv` is of that other surface — which the colour clip keeps
    // whenever the two colours are alike. Drop it.
    if (u.params2.w > 0.5 && fx_normal_tex(at).a < 0.5) {
        let p = gl_uv(at);
        let world = u.inv_proj * vec4<f32>(p * 2.0 - vec2<f32>(1.0), fx_hw_depth(at), 1.0);
        let then = u.proj * vec4<f32>(world.xyz / world.w, 1.0);
        if (then.w > 0.0) {
            let expected = fx_taa_linear_depth(then.z / then.w);
            let found = fx_taa_linear_depth(fx_noise_depth(prev_uv));
            // A few percent of the distance, and a little for depth's own
            // quantisation: nearer than that was something else.
            if (found < expected * 0.97 - 1e-3) {
                return fx_raw(cur);
            }
        }
    }
    let mean = m1 / 9.0;
    let sigma = sqrt(max(m2 / 9.0 - mean * mean, vec3<f32>(0.0)));
    let lo = mean - sigma * u.params2.y;
    let hi = mean + sigma * u.params2.y;
    var hist = fx_taa_ycocg(fx_depth_tex(prev_uv).rgb);
    // Clip toward the mean rather than clamp each axis, which shifts hue.
    let centre = (lo + hi) * 0.5;
    let extent = max((hi - lo) * 0.5, vec3<f32>(1e-5));
    let off = hist - centre;
    let unit = abs(off / extent);
    let most = max(unit.x, max(unit.y, unit.z));
    if (most > 1.0) {
        hist = centre + off / most;
    }
    let h = fx_taa_rgb(hist);
    let wc = u.params2.x / (1.0 + dot(cur.rgb, vec3<f32>(0.2126, 0.7152, 0.0722)));
    let wh = (1.0 - u.params2.x) / (1.0 + dot(max(h, vec3<f32>(0.0)), vec3<f32>(0.2126, 0.7152, 0.0722)));
    return fx_raw(vec4<f32>(max((cur.rgb * wc + h * wh) / (wc + wh), vec3<f32>(0.0)), cur.a));
}

// 155: what the learned resolve (TemporalAaPass `learned`) takes from the
// history, fetched as 114 fetches it: rgb, the history where the pixel was
// (motion from the nearest of the 3 × 3); a, the depth cue — last frame's
// distance there against this pixel's now, relative, × 10, at most 1 (0
// without last frame's depth) — or 2 where there is no history (the first
// frame, or motion from off screen). Inputs and params2 as 114.
fn fx_taa_gather(uv: vec2<f32>) -> vec4<f32> {
    let t = vec2<f32>(1.0) / vec2<f32>(textureDimensions(input_tex, 0));
    var nearest = 2.0;
    var at = uv;
    for (var j = -1; j <= 1; j = j + 1) {
        for (var i = -1; i <= 1; i = i + 1) {
            let q = uv + vec2<f32>(f32(i), f32(j)) * t;
            let qd = fx_hw_depth(q);
            if (qd < nearest) {
                nearest = qd;
                at = q;
            }
        }
    }
    if (u.params2.z > 0.5) {
        return vec4<f32>(0.0, 0.0, 0.0, 2.0);
    }
    let prev_uv = uv - fx_mb_raw_velocity(at);
    if (any(prev_uv < vec2<f32>(0.0)) || any(prev_uv > vec2<f32>(1.0))) {
        return vec4<f32>(0.0, 0.0, 0.0, 2.0);
    }
    var cue = 0.0;
    if (u.params2.w > 0.5) {
        let now = fx_taa_linear_depth(fx_hw_depth(uv));
        let then = fx_taa_linear_depth(fx_noise_depth(prev_uv));
        cue = clamp(abs(then - now) / max(now, 1e-3) * 10.0, 0.0, 1.0);
    }
    return vec4<f32>(fx_depth_tex(prev_uv).rgb, cue);
}

// ---- 115-116: threers's own: OilPaintPass ---------------------------------

// 115: the structure tensor of the luminance, from a Sobel gradient:
// (gx², gy², gx·gy).
fn fx_structure_tensor(uv: vec2<f32>) -> vec4<f32> {
    let t = vec2<f32>(1.0) / vec2<f32>(textureDimensions(input_tex, 0));
    let lw = vec3<f32>(0.2126, 0.7152, 0.0722);
    let a = dot(fx_tex(uv + vec2<f32>(-t.x, -t.y)).rgb, lw);
    let b = dot(fx_tex(uv + vec2<f32>(0.0, -t.y)).rgb, lw);
    let c = dot(fx_tex(uv + vec2<f32>(t.x, -t.y)).rgb, lw);
    let d = dot(fx_tex(uv + vec2<f32>(-t.x, 0.0)).rgb, lw);
    let f = dot(fx_tex(uv + vec2<f32>(t.x, 0.0)).rgb, lw);
    let g = dot(fx_tex(uv + vec2<f32>(-t.x, t.y)).rgb, lw);
    let h = dot(fx_tex(uv + vec2<f32>(0.0, t.y)).rgb, lw);
    let k = dot(fx_tex(uv + vec2<f32>(t.x, t.y)).rgb, lw);
    let gx = (c + 2.0 * f + k - a - 2.0 * d - g) / 4.0;
    let gy = (g + 2.0 * h + k - a - 2.0 * b - c) / 4.0;
    return vec4<f32>(gx * gx, gy * gy, gx * gy, 1.0);
}

// 116: Kyprianidis et al.'s anisotropic Kuwahara filter with polynomial
// weights: an ellipse of `radius` stretched along the local edge (from the
// smoothed tensor in `depth_tex`), split into eight soft sectors, each
// sector's mean weighted by how little it varies — brush strokes that follow
// the shapes. params2: radius, sharpness (q), anisotropy (alpha).
fn fx_aniso_kuwahara(uv: vec2<f32>) -> vec4<f32> {
    let t = vec2<f32>(1.0) / vec2<f32>(textureDimensions(input_tex, 0));
    let tensor = fx_depth_tex(uv).xyz;
    let e = tensor.x;
    let g = tensor.y;
    let f = tensor.z;
    let root = sqrt(max((e - g) * (e - g) + 4.0 * f * f, 0.0));
    let l1 = 0.5 * (e + g + root);
    let l2 = 0.5 * (e + g - root);
    var dir = vec2<f32>(l1 - e, -f);
    if (length(dir) > 1e-8) {
        dir = normalize(dir);
    } else {
        dir = vec2<f32>(0.0, 1.0);
    }
    let phi = -atan2(dir.y, dir.x);
    var aniso = 0.0;
    if (l1 + l2 > 1e-8) {
        aniso = (l1 - l2) / (l1 + l2);
    }
    let radius = max(u.params2.x, 1.0);
    let alpha = max(u.params2.z, 1e-3);
    let ea = radius * clamp((alpha + aniso) / alpha, 0.1, 2.0);
    let eb = radius * clamp(alpha / (alpha + aniso), 0.1, 2.0);
    let cp = cos(phi);
    let sp = sin(phi);
    let max_x = i32(ceil(sqrt(ea * ea * cp * cp + eb * eb * sp * sp)));
    let max_y = i32(ceil(sqrt(ea * ea * sp * sp + eb * eb * cp * cp)));
    let zeta = 2.0 / radius;
    let sin_n = sin(3.14159265 / 8.0);
    let eta = (zeta + cos(3.14159265 / 8.0)) / (sin_n * sin_n);
    var m: array<vec4<f32>, 8>;
    var s: array<vec3<f32>, 8>;
    for (var k = 0; k < 8; k = k + 1) {
        m[k] = vec4<f32>(0.0);
        s[k] = vec3<f32>(0.0);
    }
    var w: array<f32, 8>;
    for (var j = -max_y; j <= max_y; j = j + 1) {
        for (var i = -max_x; i <= max_x; i = i + 1) {
            let o = vec2<f32>(f32(i), f32(j));
            var v = vec2<f32>(
                (cp * o.x - sp * o.y) * 0.5 / ea,
                (sp * o.x + cp * o.y) * 0.5 / eb,
            );
            if (dot(v, v) > 0.25) {
                continue;
            }
            let col = fx_tex(uv + o * t).rgb;
            var vxx = zeta - eta * v.x * v.x;
            var vyy = zeta - eta * v.y * v.y;
            var z = max(0.0, v.y + vxx);
            w[0] = z * z;
            z = max(0.0, -v.x + vyy);
            w[2] = z * z;
            z = max(0.0, -v.y + vxx);
            w[4] = z * z;
            z = max(0.0, v.x + vyy);
            w[6] = z * z;
            let r = 0.70710678 * vec2<f32>(v.x - v.y, v.x + v.y);
            vxx = zeta - eta * r.x * r.x;
            vyy = zeta - eta * r.y * r.y;
            z = max(0.0, r.y + vxx);
            w[1] = z * z;
            z = max(0.0, -r.x + vyy);
            w[3] = z * z;
            z = max(0.0, -r.y + vxx);
            w[5] = z * z;
            z = max(0.0, r.x + vyy);
            w[7] = z * z;
            var total = 0.0;
            for (var k = 0; k < 8; k = k + 1) {
                total = total + w[k];
            }
            let gw = exp(-3.125 * dot(v, v)) / max(total, 1e-6);
            for (var k = 0; k < 8; k = k + 1) {
                let wk = w[k] * gw;
                m[k] = m[k] + vec4<f32>(col * wk, wk);
                s[k] = s[k] + col * col * wk;
            }
        }
    }
    var out = vec3<f32>(0.0);
    var out_w = 0.0;
    for (var k = 0; k < 8; k = k + 1) {
        if (m[k].w <= 0.0) {
            continue;
        }
        let mean = m[k].rgb / m[k].w;
        let var3 = abs(s[k] / m[k].w - mean * mean);
        let sigma2 = var3.r + var3.g + var3.b;
        let wk = 1.0 / (1.0 + pow(255.0 * sigma2, 0.5 * u.params2.y));
        out = out + mean * wk;
        out_w = out_w + wk;
    }
    let c = fx_tex(uv);
    if (out_w <= 0.0) {
        return fx_raw(c);
    }
    return fx_raw(vec4<f32>(out / out_w, c.a));
}

// ---- 117: threers's own: PixelSortPass ------------------------------------

// 117: one step of an odd-even transposition sort along rows (or columns):
// pixels pair up with a neighbour, alternating which each step, and swap if
// they are out of order by luminance — so many steps sort every run of
// pixels whose luminance lies between `lo` and `hi`. params2: parity, lo,
// hi, vertical.
fn fx_pixel_sort(uv: vec2<f32>) -> vec4<f32> {
    let dims = vec2<i32>(textureDimensions(input_tex, 0));
    let px = vec2<i32>(floor(uv * vec2<f32>(dims)));
    let vertical = u.params2.w > 0.5;
    var a = px.x;
    var len = dims.x;
    if (vertical) {
        a = px.y;
        len = dims.y;
    }
    let first = ((a + i32(u.params2.x + 0.5)) & 1) == 0;
    var partner = a - 1;
    if (first) {
        partner = a + 1;
    }
    let me = textureLoad(input_tex, px, 0);
    if (partner < 0 || partner >= len) {
        return me;
    }
    var q = vec2<i32>(partner, px.y);
    if (vertical) {
        q = vec2<i32>(px.x, partner);
    }
    let other = textureLoad(input_tex, q, 0);
    let lw = vec3<f32>(0.2126, 0.7152, 0.0722);
    let lm = dot(me.rgb, lw);
    let lo = dot(other.rgb, lw);
    let inside = lm >= u.params2.y && lm <= u.params2.z && lo >= u.params2.y && lo <= u.params2.z;
    if (!inside) {
        return me;
    }
    if (first) {
        return select(other, me, lm <= lo);
    }
    return select(other, me, lo <= lm);
}

// ---- 118: threers's own: LensDropsShader ----------------------------------

// A pair of random numbers for a cell.
fn fx_drop_hash(c: vec2<f32>) -> vec2<f32> {
    let h = vec2<f32>(dot(c, vec2<f32>(127.1, 311.7)), dot(c, vec2<f32>(269.5, 183.3)));
    return fract(sin(h) * 43758.5453);
}

// 118: water drops on the lens: two layers of a grid `size` cells high, a
// drop in a cell with chance `amount`, sliding down with `time`; inside one
// the frame is seen magnified and turned over, as through a lens, a little
// darker at the rim. params2: amount, size, time, refraction.
fn fx_lens_drops(uv: vec2<f32>, res: vec2<f32>) -> vec4<f32> {
    let c = fx_tex(uv);
    let aspect = res.x / max(res.y, 1.0);
    var offset = vec2<f32>(0.0);
    var cover = 0.0;
    var rim = 0.0;
    for (var layer = 0; layer < 2; layer = layer + 1) {
        let scale = u.params2.y * (1.0 + 0.8 * f32(layer));
        let fall = u.params2.z * (0.04 + 0.03 * f32(layer));
        let q = vec2<f32>(uv.x * aspect, uv.y - fall) * scale;
        let cell = floor(q);
        let h = fx_drop_hash(cell + vec2<f32>(f32(layer) * 17.0, 3.0));
        if (h.x >= u.params2.x) {
            continue;
        }
        let r = 0.18 + 0.2 * h.y;
        let centre = (fx_drop_hash(cell + vec2<f32>(5.0, f32(layer) * 11.0)) - vec2<f32>(0.5)) * (0.9 - 2.0 * r);
        let d = (fract(q) - vec2<f32>(0.5)) - centre;
        let dist = length(d * vec2<f32>(1.0, 0.85));
        if (dist >= r) {
            continue;
        }
        let k = dist / r;
        let mask = 1.0 - smoothstep(0.85, 1.0, k);
        offset = offset + d / r * sqrt(max(1.0 - k * k, 0.0)) * mask;
        cover = max(cover, mask);
        rim = max(rim, smoothstep(0.6, 1.0, k) * mask);
    }
    if (cover <= 0.0) {
        return fx_raw(c);
    }
    let seen = fx_tex(clamp(uv - offset * u.params2.w, vec2<f32>(0.0), vec2<f32>(1.0)));
    let drop = seen.rgb * (1.0 - 0.15 * rim);
    return fx_raw(vec4<f32>(mix(c.rgb, drop, cover), c.a));
}

// ---- 119-122: threers's own: AutoExposurePass -----------------------------

// 119: log2 of the luminance, a 2 × 2 average of taps within each output
// texel of a smaller target.
fn fx_log_luminance(uv: vec2<f32>, res: vec2<f32>) -> vec4<f32> {
    let q = 0.25 / res;
    let lw = vec3<f32>(0.2126, 0.7152, 0.0722);
    var sum = 0.0;
    for (var j = 0; j < 2; j = j + 1) {
        for (var i = 0; i < 2; i = i + 1) {
            let o = vec2<f32>(f32(i) * 2.0 - 1.0, f32(j) * 2.0 - 1.0) * q;
            sum = sum + log2(dot(max(fx_tex(uv + o).rgb, vec3<f32>(0.0)), lw) + 1e-4);
        }
    }
    let l = sum * 0.25;
    return vec4<f32>(l, l, l, 1.0);
}

// 120: a histogram of the log luminance in `input_tex` (every texel): bin
// `frag.x` of the output row counts the share between params2.x and .y EV,
// split into as many bins as the row is wide.
fn fx_luminance_histogram(frag: vec2<f32>, res: vec2<f32>) -> vec4<f32> {
    let dims = vec2<i32>(textureDimensions(input_tex, 0));
    let bins = res.x;
    let lo = u.params2.x;
    let span = max(u.params2.y - lo, 1e-3);
    let bin = floor(frag.x);
    var count = 0.0;
    for (var y = 0; y < dims.y; y = y + 1) {
        for (var x = 0; x < dims.x; x = x + 1) {
            let l = textureLoad(input_tex, vec2<i32>(x, y), 0).r;
            let b = clamp(floor((l - lo) / span * bins), 0.0, bins - 1.0);
            if (b == bin) {
                count = count + 1.0;
            }
        }
    }
    let share = count / f32(dims.x * dims.y);
    return vec4<f32>(share, share, share, 1.0);
}

// 121: the exposure. The mean log luminance of the histogram's middle —
// between the `low` and `high` shares, so a few hot or black pixels do not
// swing it — puts middle grey at `key`; the exposure moves there from last
// frame's (in `depth_tex`) at `speed` per second of `dt`, in EV. params2:
// low, high, key, speed; params3: min EV, max EV, dt, first frame.
fn fx_exposure_adapt() -> vec4<f32> {
    let bins = i32(textureDimensions(input_tex, 0).x);
    let lo = u.params3.x;
    let span = max(u.params3.y - lo, 1e-3);
    var cum = 0.0;
    var sum = 0.0;
    var weight = 0.0;
    for (var b = 0; b < bins; b = b + 1) {
        let share = textureLoad(input_tex, vec2<i32>(b, 0), 0).r;
        let inside = clamp(cum + share, u.params2.x, u.params2.y) - clamp(cum, u.params2.x, u.params2.y);
        let ev = lo + (f32(b) + 0.5) / f32(bins) * span;
        sum = sum + inside * ev;
        weight = weight + inside;
        cum = cum + share;
    }
    var mean_ev = -2.47;
    if (weight > 1e-6) {
        mean_ev = sum / weight;
    }
    let target_ev = log2(max(u.params2.z, 1e-4)) - mean_ev;
    var ev = target_ev;
    if (u.params3.w < 0.5) {
        let last = log2(max(textureLoad(depth_tex, vec2<i32>(0, 0), 0).r, 1e-8));
        ev = mix(last, target_ev, 1.0 - exp(-u.params3.z * u.params2.w));
    }
    let e = exp2(ev);
    return vec4<f32>(e, e, e, 1.0);
}

// 122: the frame times the exposure in `depth_tex`.
fn fx_apply_exposure(uv: vec2<f32>) -> vec4<f32> {
    let c = fx_tex(uv);
    let e = textureLoad(depth_tex, vec2<i32>(0, 0), 0).r;
    return fx_raw(vec4<f32>(c.rgb * e, c.a));
}

// ---- 123: threers's own: LocalToneMapPass ---------------------------------

// 123: local tone mapping by a base-and-detail split of the log luminance:
// the blurred base in `depth_tex` is pulled toward middle grey by
// `compression` (0 flattens it, 1 leaves it), the detail on top kept or
// boosted by `detail` — bright windows and deep shade both readable, local
// contrast intact. params2: compression, detail, middle grey's log2.
fn fx_local_tone(uv: vec2<f32>) -> vec4<f32> {
    let c = fx_tex(uv);
    let lw = vec3<f32>(0.2126, 0.7152, 0.0722);
    let l = log2(dot(max(c.rgb, vec3<f32>(0.0)), lw) + 1e-4);
    let base = fx_depth_tex(uv).r;
    let mid = u.params2.z;
    let shaped = mid + (base - mid) * u.params2.x + (l - base) * u.params2.y;
    return fx_raw(vec4<f32>(c.rgb * exp2(shaped - l), c.a));
}

// ---- 124: threers's own: SubsurfacePass -----------------------------------

// 124: one direction of Jimenez's separable subsurface scattering: within
// the mask in `normal_tex` (its depth bound as `hw_depth_tex`), a 13-tap
// blur `width` wide in view units — so the same on screen however far — each
// channel spreading by its own `falloff` (red furthest, as light does in
// skin), the taps pulled back to the centre where the depth steps away so
// it stays on its surface. `proj` / `inv_proj`: the projection and its
// inverse. params2: direction (xy), width, strength; params3.rgb: falloff.
fn fx_sss_blur(uv: vec2<f32>, res: vec2<f32>) -> vec4<f32> {
    let c = fx_tex(uv);
    if (fx_normal_tex(uv).r < 0.5) {
        return fx_raw(c);
    }
    let d = fx_hw_depth(uv);
    let z = -fx_gtao_view_position(gl_uv(uv), d).z;
    // A perspective projection divides by depth (its [2][3] is -1); an
    // orthographic one draws a width the same size at any depth.
    var px = u.params2.z * u.proj[1][1] * 0.5 * res.y;
    if (abs(u.proj[2][3]) > 0.5) {
        px = px / max(z, 1e-4);
    }
    let fall = max(u.params3.rgb, vec3<f32>(1e-3));
    var sum = vec3<f32>(0.0);
    var total = vec3<f32>(0.0);
    for (var i = -6; i <= 6; i = i + 1) {
        let r = f32(i) / 6.0;
        let q = uv + u.params2.xy * (px * r) / res;
        var s = fx_tex(q).rgb;
        if (fx_normal_tex(q).r < 0.5) {
            s = c.rgb;
        } else {
            let qz = -fx_gtao_view_position(gl_uv(q), fx_hw_depth(q)).z;
            s = mix(s, c.rgb, clamp(abs(qz - z) / max(u.params2.z, 1e-4), 0.0, 1.0));
        }
        let w = exp(-(r * r) / (2.0 * fall * fall * 0.25));
        sum = sum + s * w;
        total = total + w;
    }
    return fx_raw(vec4<f32>(mix(c.rgb, sum / total, u.params2.w), c.a));
}

// ---- 125-142: threers's own, the third set ------------------------------

// A value noise in [0, 1) and four octaves of it.
fn fx_hash21(p: vec2<f32>) -> f32 {
    return fract(sin(dot(p, vec2<f32>(127.1, 311.7))) * 43758.5453);
}

fn fx_vnoise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let w = f * f * (vec2<f32>(3.0) - 2.0 * f);
    let a = fx_hash21(i);
    let b = fx_hash21(i + vec2<f32>(1.0, 0.0));
    let c = fx_hash21(i + vec2<f32>(0.0, 1.0));
    let d = fx_hash21(i + vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, w.x), mix(c, d, w.x), w.y);
}

fn fx_fbm(p: vec2<f32>) -> f32 {
    var v = 0.0;
    var a = 0.5;
    var q = p;
    for (var i = 0; i < 4; i = i + 1) {
        v = v + a * fx_vnoise(q);
        q = q * 2.03 + vec2<f32>(17.0, 9.0);
        a = a * 0.5;
    }
    return v;
}

fn fx_luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

fn fx_encode01(c: vec3<f32>) -> vec3<f32> {
    return postfx_srgb_encode(clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)));
}

// 125: temporal upscaling. `input_tex`: this frame at low resolution,
// rendered `params3.xy` low-res pixels off; `depth_tex`: the full-size
// history; `normal_tex` / `hw_depth_tex`: the low-res velocity prepass. Each
// output pixel takes the low-res sample nearest it, weighted by how near —
// so over the jitter sequence every output pixel is covered by a sample
// that landed on it — blended into the history fetched along the velocity
// and clipped to the samples around it. params2: feedback, gamma, first.
fn fx_upscale_resolve(uv: vec2<f32>, res: vec2<f32>) -> vec4<f32> {
    let lo = vec2<f32>(textureDimensions(input_tex, 0));
    let jitter = u.params3.xy;
    let p = uv * lo - vec2<f32>(0.5) - jitter;
    let nearest = clamp(round(p), vec2<f32>(0.0), lo - vec2<f32>(1.0));
    let d = (p - nearest) * res / lo;
    let w = exp(-2.0 * dot(d, d));
    let cur = textureLoad(input_tex, vec2<i32>(nearest), 0);
    var m1 = vec3<f32>(0.0);
    var m2 = vec3<f32>(0.0);
    var near_depth = 2.0;
    var at = nearest;
    for (var j = -1; j <= 1; j = j + 1) {
        for (var i = -1; i <= 1; i = i + 1) {
            let q = clamp(nearest + vec2<f32>(f32(i), f32(j)), vec2<f32>(0.0), lo - vec2<f32>(1.0));
            let y = fx_taa_ycocg(textureLoad(input_tex, vec2<i32>(q), 0).rgb);
            m1 = m1 + y;
            m2 = m2 + y * y;
            let qd = fx_hw_depth((q + vec2<f32>(0.5)) / lo);
            if (qd < near_depth) {
                near_depth = qd;
                at = q;
            }
        }
    }
    // Where there is no history yet, the frame upsampled.
    let upsampled = fx_tex((p + vec2<f32>(0.5)) / lo);
    if (u.params2.z > 0.5) {
        return fx_raw(upsampled);
    }
    let prev_uv = uv - fx_mb_raw_velocity((at + vec2<f32>(0.5)) / lo);
    if (any(prev_uv < vec2<f32>(0.0)) || any(prev_uv > vec2<f32>(1.0))) {
        return fx_raw(upsampled);
    }
    let mean = m1 / 9.0;
    let sigma = sqrt(max(m2 / 9.0 - mean * mean, vec3<f32>(0.0)));
    let centre = mean;
    let extent = max(sigma * u.params2.y, vec3<f32>(1e-5));
    var hist = fx_taa_ycocg(fx_depth_tex(prev_uv).rgb);
    let off = hist - centre;
    let most = max(abs(off.x / extent.x), max(abs(off.y / extent.y), abs(off.z / extent.z)));
    if (most > 1.0) {
        hist = centre + off / most;
    }
    let h = max(fx_taa_rgb(hist), vec3<f32>(0.0));
    let a = clamp(u.params2.x * w * 4.0, 0.02, 1.0);
    let wc = a / (1.0 + fx_luma(cur.rgb));
    let wh = (1.0 - a) / (1.0 + fx_luma(h));
    return fx_raw(vec4<f32>((cur.rgb * wc + h * wh) / (wc + wh), cur.a));
}

// 126: diffraction spikes from the bright pass in `input_tex`: along each
// of `spikes` directions the light behind the pixel is gathered out to
// `length` (of the frame's height), fading by `falloff`; red reaches
// further than blue by `chroma`, as diffraction spreads long waves more.
// params2: spikes, length, falloff, rotation; params3.x: chroma.
fn fx_starburst(uv: vec2<f32>, res: vec2<f32>) -> vec4<f32> {
    let aspect = vec2<f32>(res.y / res.x, 1.0);
    let n = max(i32(u.params2.x + 0.5), 1);
    let spread = vec3<f32>(1.0 + u.params3.x, 1.0, 1.0 - u.params3.x);
    var sum = vec3<f32>(0.0);
    var total = 0.0;
    for (var k = 0; k < n; k = k + 1) {
        let a = u.params2.w + f32(k) * 6.28318531 / f32(n);
        let dir = vec2<f32>(cos(a), sin(a)) * aspect * u.params2.y;
        for (var t = 1; t <= 16; t = t + 1) {
            let f = f32(t) / 16.0;
            let w = pow(1.0 - f, u.params2.z);
            sum = sum + w * vec3<f32>(
                fx_tex(uv - dir * f * spread.r).r,
                fx_tex(uv - dir * f * spread.g).g,
                fx_tex(uv - dir * f * spread.b).b,
            );
            total = total + w;
        }
    }
    return vec4<f32>(sum / max(total, 1e-5) * f32(n), 1.0);
}

// 127: exposure scopes over the frame. Mode 0, false colour: the encoded
// luminance's zones painted — purple crushed, blue near black, green
// middle grey, pink a stop over (skin), yellow near clipping, red clipped,
// grey between. Mode 1, zebra: moving stripes where it is over
// `threshold`. Mode 2, focus peaking: edges sharper than `threshold` in
// `color`. params2: mode, threshold, time; params3.rgb: peaking colour.
fn fx_scope(uv: vec2<f32>, frag: vec2<f32>) -> vec4<f32> {
    let c = fx_tex(uv);
    let e = fx_encode01(c.rgb);
    let l = fx_luma(e);
    let mode = i32(u.params2.x + 0.5);
    if (mode == 0) {
        var col = vec3<f32>(l);
        if (l < 0.025) {
            col = vec3<f32>(0.5, 0.0, 0.6);
        } else if (l < 0.1) {
            col = vec3<f32>(0.0, 0.25, 1.0);
        } else if (l > 0.42 && l < 0.5) {
            col = vec3<f32>(0.1, 0.8, 0.2);
        } else if (l > 0.62 && l < 0.68) {
            col = vec3<f32>(1.0, 0.45, 0.65);
        } else if (l > 0.99) {
            col = vec3<f32>(1.0, 0.0, 0.0);
        } else if (l > 0.94) {
            col = vec3<f32>(1.0, 0.9, 0.0);
        }
        return fx_raw(vec4<f32>(postfx_srgb_decode(col), c.a));
    }
    if (mode == 1) {
        if (l >= u.params2.y) {
            let stripe = fract((frag.x + frag.y + u.params2.z * 30.0) / 8.0) < 0.5;
            if (stripe) {
                return fx_raw(vec4<f32>(0.0, 0.0, 0.0, c.a));
            }
        }
        return fx_raw(c);
    }
    let t = vec2<f32>(1.0) / vec2<f32>(textureDimensions(input_tex, 0));
    let lap = 4.0 * l
        - fx_luma(fx_encode01(fx_tex(uv + vec2<f32>(t.x, 0.0)).rgb))
        - fx_luma(fx_encode01(fx_tex(uv - vec2<f32>(t.x, 0.0)).rgb))
        - fx_luma(fx_encode01(fx_tex(uv + vec2<f32>(0.0, t.y)).rgb))
        - fx_luma(fx_encode01(fx_tex(uv - vec2<f32>(0.0, t.y)).rgb));
    if (abs(lap) > u.params2.y) {
        return fx_raw(vec4<f32>(u.params3.rgb, c.a));
    }
    return fx_raw(c);
}

// 128: a luminance waveform: output texel (x, y) is the share of the
// source column x whose encoded luminance falls in level y (brightest at
// the top). `input_tex`: a small copy of the frame, as wide as the output.
fn fx_waveform(frag: vec2<f32>, res: vec2<f32>) -> vec4<f32> {
    let dims = vec2<i32>(textureDimensions(input_tex, 0));
    let x = min(i32(frag.x), dims.x - 1);
    let levels = res.y;
    let level = levels - 1.0 - floor(frag.y);
    var count = 0.0;
    for (var y = 0; y < dims.y; y = y + 1) {
        let l = fx_luma(fx_encode01(textureLoad(input_tex, vec2<i32>(x, y), 0).rgb));
        if (min(floor(l * levels), levels - 1.0) == level) {
            count = count + 1.0;
        }
    }
    let v = count / f32(dims.y);
    return vec4<f32>(v, v, v, 1.0);
}

// 129: an RGB histogram of the encoded channels, one bin a texel.
fn fx_rgb_histogram(frag: vec2<f32>, res: vec2<f32>) -> vec4<f32> {
    let dims = vec2<i32>(textureDimensions(input_tex, 0));
    let bins = res.x;
    let bin = floor(frag.x);
    var count = vec3<f32>(0.0);
    for (var y = 0; y < dims.y; y = y + 1) {
        for (var x = 0; x < dims.x; x = x + 1) {
            let e = fx_encode01(textureLoad(input_tex, vec2<i32>(x, y), 0).rgb);
            let b = min(floor(e * bins), vec3<f32>(bins - 1.0));
            count = count + select(vec3<f32>(0.0), vec3<f32>(1.0), b == vec3<f32>(bin));
        }
    }
    return vec4<f32>(count / f32(dims.x * dims.y), 1.0);
}

// 130: the frame with the scopes drawn over it: the waveform in
// `depth_tex` in a panel at the bottom right, the RGB histogram in
// `normal_tex` at the bottom left, each `size` of the frame's width.
// params2: size, opacity, show (1 waveform, 2 histogram, 3 both).
fn fx_scope_overlay(uv: vec2<f32>, res: vec2<f32>) -> vec4<f32> {
    let c = fx_tex(uv);
    var rgb = c.rgb;
    let pw = u.params2.x;
    let ph = pw * res.x / res.y * 0.5;
    let margin = vec2<f32>(0.02, 0.02 * res.x / res.y);
    let show = i32(u.params2.z + 0.5);
    let wave = vec4<f32>(1.0 - margin.x - pw, 1.0 - margin.y - ph, 1.0 - margin.x, 1.0 - margin.y);
    if ((show & 1) != 0 && uv.x >= wave.x && uv.x <= wave.z && uv.y >= wave.y && uv.y <= wave.w) {
        let q = (uv - wave.xy) / (wave.zw - wave.xy);
        let v = fx_depth_tex(q).r;
        let trace = 1.0 - exp(-v * 40.0);
        let panel = mix(min(rgb, vec3<f32>(1.0)) * 0.25, vec3<f32>(0.2, 1.0, 0.4), trace);
        rgb = mix(rgb, panel, u.params2.y);
    }
    let hist = vec4<f32>(margin.x, 1.0 - margin.y - ph, margin.x + pw, 1.0 - margin.y);
    if ((show & 2) != 0 && uv.x >= hist.x && uv.x <= hist.z && uv.y >= hist.y && uv.y <= hist.w) {
        let q = (uv - hist.xy) / (hist.zw - hist.xy);
        let counts = fx_normal_tex(vec2<f32>(q.x, 0.5)).rgb;
        let height = sqrt(counts) * 3.0;
        let lit = select(vec3<f32>(0.0), vec3<f32>(1.0), vec3<f32>(1.0 - q.y) < height);
        let panel = min(rgb, vec3<f32>(1.0)) * 0.25 + lit * 0.8;
        rgb = mix(rgb, panel, u.params2.y);
    }
    return fx_raw(vec4<f32>(rgb, c.a));
}

// 131: watercolour over a flattened frame in `input_tex`: the brush wobbles
// by `wobble` pixels, pigment pools dark at the edges of each wash
// (`edges`), settles into the paper's grain where it is thick
// (`granulation`), and the paper's fibre shows through (`paper`). Worked
// on the encoded colour as pigment density. params2: edges, granulation,
// paper, wobble.
fn fx_watercolor(uv: vec2<f32>, res: vec2<f32>) -> vec4<f32> {
    let aspect = vec2<f32>(res.x / res.y, 1.0);
    let wob = vec2<f32>(fx_fbm(uv * aspect * 6.0), fx_fbm(uv * aspect * 6.0 + vec2<f32>(19.0, 7.0))) - vec2<f32>(0.5);
    let q = uv + wob * u.params2.w / res * 2.0;
    let base = fx_tex(q);
    let e = fx_encode01(base.rgb);
    let t = 1.5 / res;
    let gx = fx_encode01(fx_tex(q + vec2<f32>(t.x, 0.0)).rgb) - fx_encode01(fx_tex(q - vec2<f32>(t.x, 0.0)).rgb);
    let gy = fx_encode01(fx_tex(q + vec2<f32>(0.0, t.y)).rgb) - fx_encode01(fx_tex(q - vec2<f32>(0.0, t.y)).rgb);
    let edge = clamp(length(gx) + length(gy), 0.0, 1.0);
    var density = vec3<f32>(1.0) - e;
    let grain = fx_vnoise(uv * res / 4.0) * 0.5 + fx_vnoise(uv * res / 11.0) * 0.5;
    density = density * (1.0 + u.params2.y * (grain - 0.5) * density);
    density = density * (1.0 + u.params2.x * edge * 2.0);
    let paper = 1.0 - u.params2.z * (0.12 * fx_fbm(uv * res / 5.0) + 0.04 * fx_vnoise(uv * res));
    let out = clamp((vec3<f32>(1.0) - density) * paper, vec3<f32>(0.0), vec3<f32>(1.0));
    return fx_raw(vec4<f32>(postfx_srgb_decode(out), base.a));
}

// 132: print looks, on the encoded colour. Mode 0, CMYK misregistration:
// the frame separated into cyan, magenta, yellow and black plates, the
// first three printed `misregistration` pixels out of line. Mode 1,
// risograph: two inks, the first for the darks and the second for the
// colour, laid as grainy stipple and slightly out of line. Mode 2,
// newsprint: black halftone dots `dot` pixels apart at 45° on yellowed
// paper. params2: mode, misregistration, dot, grain; params3.rgb: the
// first riso ink; the camera block's proj[0].xyz: the second.
fn fx_cmyk(e: vec3<f32>) -> vec4<f32> {
    let k = 1.0 - max(e.r, max(e.g, e.b));
    let d = max(1.0 - k, 1e-4);
    return vec4<f32>((1.0 - e.r - k) / d, (1.0 - e.g - k) / d, (1.0 - e.b - k) / d, k);
}

fn fx_print(uv: vec2<f32>, frag: vec2<f32>, res: vec2<f32>) -> vec4<f32> {
    let c = fx_tex(uv);
    let mode = i32(u.params2.x + 0.5);
    let m = u.params2.y / res;
    let grain = (fx_hash21(frag) - 0.5) * u.params2.w;
    if (mode == 0) {
        let cy = fx_cmyk(fx_encode01(fx_tex(uv + vec2<f32>(m.x, 0.0)).rgb)).x;
        let mg = fx_cmyk(fx_encode01(fx_tex(uv + vec2<f32>(0.0, m.y)).rgb)).y;
        let ye = fx_cmyk(fx_encode01(fx_tex(uv - m * 0.7).rgb)).z;
        let k = fx_cmyk(fx_encode01(c.rgb)).w;
        let out = (vec3<f32>(1.0) - vec3<f32>(cy, mg, ye)) * (1.0 - k) + vec3<f32>(grain);
        return fx_raw(vec4<f32>(postfx_srgb_decode(clamp(out, vec3<f32>(0.0), vec3<f32>(1.0))), c.a));
    }
    if (mode == 1) {
        let e1 = fx_encode01(c.rgb);
        let e2 = fx_encode01(fx_tex(uv + m).rgb);
        let cov1 = clamp((1.0 - fx_luma(e1)) * 1.15 - 0.05, 0.0, 1.0);
        let cov2 = clamp((max(e2.r, max(e2.g, e2.b)) - min(e2.r, min(e2.g, e2.b))) * 1.4, 0.0, 1.0);
        // Interleaved gradient noise (Jimenez): dots spread evenly, as a
        // riso's grain is, rather than clumping as white noise does.
        let n1 = fract(52.9829189 * fract(dot(frag, vec2<f32>(0.06711056, 0.00583715))));
        let n2 = fract(52.9829189 * fract(dot(frag + vec2<f32>(17.0, 5.0), vec2<f32>(0.00583715, 0.06711056))));
        let s1 = smoothstep(n1 - 0.25, n1 + 0.25, cov1);
        let s2 = smoothstep(n2 - 0.25, n2 + 0.25, cov2);
        let paper = vec3<f32>(0.97, 0.95, 0.9);
        let ink1 = fx_encode01(u.params3.rgb);
        let ink2 = fx_encode01(u.proj[0].xyz);
        let out = paper * mix(vec3<f32>(1.0), ink1, s1) * mix(vec3<f32>(1.0), ink2, s2);
        return fx_raw(vec4<f32>(postfx_srgb_decode(out), c.a));
    }
    let l = fx_luma(fx_encode01(c.rgb));
    let spacing = max(u.params2.z, 2.0);
    let rot = vec2<f32>(frag.x + frag.y, frag.y - frag.x) * 0.70710678;
    let cell = fract(rot / spacing) - vec2<f32>(0.5);
    let r = sqrt(clamp(1.0 - l, 0.0, 1.0)) * 0.7;
    let ink = 1.0 - smoothstep(r - 0.08, r + 0.08, length(cell));
    let paper = vec3<f32>(0.93, 0.9, 0.8) + vec3<f32>(grain);
    let out = mix(paper, vec3<f32>(0.08), ink);
    return fx_raw(vec4<f32>(postfx_srgb_decode(clamp(out, vec3<f32>(0.0), vec3<f32>(1.0))), c.a));
}

// 133: cel shading's bands: the encoded luminance stepped into `bands`
// flat tones — 1/bands, 2/bands … full — each step `softness` wide, the
// colour kept and black left black. params2: bands, softness.
fn fx_cel(uv: vec2<f32>) -> vec4<f32> {
    let c = fx_tex(uv);
    let e = fx_encode01(c.rgb);
    let l = fx_luma(e);
    let n = max(floor(u.params2.x + 0.5), 1.0);
    let x = l * n;
    let s = max(u.params2.y, 1e-3);
    let q = min((floor(x) + 1.0 + smoothstep(1.0 - s, 1.0, fract(x))) / n, 1.0);
    let out = clamp(e * (q / max(l, 1e-4)), vec3<f32>(0.0), vec3<f32>(1.0));
    return fx_raw(vec4<f32>(postfx_srgb_decode(out), c.a));
}

// 160: threers's own: FormStudyPass — a white model. Every surface shaded
// as the same near-white clay under one light fixed to the camera, from the
// normal prepass in `normal_tex` (view space) and its depth: Lambert's
// `n·l` stepped into `bands` tones, edges `softness` wide, between `shadow`
// (facing away, so nothing goes darker) and white, on the display scale. Cavity: where the normals converge across a few pixels (a valley,
// a crease turning in) the tone darkens, and where they diverge (a ridge)
// it lightens, by `cavity`. `tint` keeps that much of the frame's own hue
// (its chroma only, at full brightness), 0 for pure white. Where the
// prepass drew nothing, `params.z` grey, or below 0 the frame as it was.
// params2: bands, softness, shadow, cavity; params3: light (view space),
// tint. InkEdgesPass's lines go over this as a second draw.
fn fx_form_study(uv: vec2<f32>, res: vec2<f32>) -> vec4<f32> {
    let p = gl_uv(uv);
    let frame = fx_tex(uv);
    let bg = u.params.z;
    if (fx_gtao_depth(p) >= 1.0) {
        if (bg < 0.0) {
            return fx_raw(frame);
        }
        return fx_raw(vec4<f32>(postfx_srgb_decode(vec3<f32>(bg)), 1.0));
    }
    let n = normalize(fx_gtao_normal(p));
    let l = normalize(u.params3.xyz);
    let w = clamp(dot(n, l), 0.0, 1.0);
    let bands = max(floor(u.params2.x + 0.5), 1.0);
    var q = w;
    if (bands > 1.0) {
        let x = w * bands;
        let s = max(u.params2.y, 1e-3);
        q = min((floor(x) + smoothstep(1.0 - s, 1.0, fract(x))) / (bands - 1.0), 1.0);
    }
    var tone = mix(u.params2.z, 1.0, q);
    let r = 2.0 / res;
    let dx = vec2<f32>(r.x, 0.0);
    let dy = vec2<f32>(0.0, r.y);
    let div = (fx_gtao_normal(p + dx).x - fx_gtao_normal(p - dx).x)
        + (fx_gtao_normal(p + dy).y - fx_gtao_normal(p - dy).y);
    let k = u.params2.w;
    tone = tone * (1.0 - k * smoothstep(0.02, 0.4, -div))
        + k * 0.5 * smoothstep(0.02, 0.4, div) * (1.0 - tone);
    // The hue at full brightness; where the frame is black there is none to
    // keep, and the clay stays white rather than going grey.
    let e = fx_encode01(frame.rgb);
    let peak = max(e.r, max(e.g, e.b));
    let hue = mix(vec3<f32>(1.0), e / max(peak, 1e-4), smoothstep(0.0, 0.08, peak));
    let albedo = mix(vec3<f32>(1.0), hue, clamp(u.params3.w, 0.0, 1.0));
    let out = clamp(albedo * tone, vec3<f32>(0.0), vec3<f32>(1.0));
    return fx_raw(vec4<f32>(postfx_srgb_decode(out), 1.0));
}

// 134: vision modes. 0, night vision: the luminance amplified by `gain`
// onto green phosphor, with noise, scanlines and a round eyepiece. 1,
// thermal: the log luminance on an iron palette (black, purple, red,
// orange, yellow, white). 2, infrared: false-colour infrared film — green
// (foliage, bright in IR) turns red, red turns green. params2: mode, gain,
// noise, time.
fn fx_iron(t: f32) -> vec3<f32> {
    let x = clamp(t, 0.0, 1.0);
    let a = vec3<f32>(0.0);
    let b = vec3<f32>(0.35, 0.0, 0.5);
    let c = vec3<f32>(0.85, 0.1, 0.15);
    let d = vec3<f32>(1.0, 0.55, 0.0);
    let e = vec3<f32>(1.0, 0.95, 0.3);
    let f = vec3<f32>(1.0);
    if (x < 0.2) { return mix(a, b, x / 0.2); }
    if (x < 0.4) { return mix(b, c, (x - 0.2) / 0.2); }
    if (x < 0.6) { return mix(c, d, (x - 0.4) / 0.2); }
    if (x < 0.8) { return mix(d, e, (x - 0.6) / 0.2); }
    return mix(e, f, (x - 0.8) / 0.2);
}

fn fx_vision(uv: vec2<f32>, frag: vec2<f32>, res: vec2<f32>) -> vec4<f32> {
    let c = fx_tex(uv);
    let mode = i32(u.params2.x + 0.5);
    if (mode == 0) {
        let l = fx_luma(c.rgb) * u.params2.y;
        let n = (fx_hash21(frag + vec2<f32>(fract(u.params2.w) * 97.0)) - 0.5) * u.params2.z;
        let scan = 0.9 + 0.1 * sin(frag.y * 3.14159265);
        let p = (uv - vec2<f32>(0.5)) * vec2<f32>(res.x / res.y, 1.0);
        let eye = 1.0 - smoothstep(0.42, 0.5, length(p));
        let g = clamp(l + n, 0.0, 1.5) * scan * eye;
        return fx_raw(vec4<f32>(vec3<f32>(0.1, 1.0, 0.25) * g, c.a));
    }
    if (mode == 1) {
        let t = (log2(fx_luma(c.rgb) * u.params2.y + 1e-3) + 8.0) / 9.0;
        return fx_raw(vec4<f32>(postfx_srgb_decode(fx_iron(t)), c.a));
    }
    return fx_raw(vec4<f32>(c.g * 1.1 + c.r * 0.1, c.r * 0.9, c.b * 0.8 + c.g * 0.05, c.a));
}

// 135: VHS: chroma smeared to the right of the luma it belongs to, lines
// jittered sideways by `noise`, a tracking band rolling down the picture
// bending lines by `tracking`, the head-switching ragged bottom edge, and
// white dropout specks. In YIQ, on the encoded colour. params2: amount,
// tracking, noise, time.
fn fx_vhs(uv: vec2<f32>, frag: vec2<f32>, res: vec2<f32>) -> vec4<f32> {
    let t = u.params2.w;
    let line = floor(frag.y);
    var x = uv.x + (fx_hash21(vec2<f32>(line, floor(t * 30.0))) - 0.5) * u.params2.z * 0.004;
    let band = fract(t * 0.07);
    let in_band = 1.0 - smoothstep(0.0, 0.04, abs(uv.y - band));
    x = x + in_band * u.params2.y * 0.02 * sin(uv.y * 300.0 + t * 20.0);
    if (uv.y > 0.97) {
        x = x + (fx_hash21(vec2<f32>(line, t)) * 0.03 + 0.01) * u.params2.x;
    }
    let q = vec2<f32>(x, uv.y);
    let e = fx_encode01(fx_tex(q).rgb);
    let yv = dot(e, vec3<f32>(0.299, 0.587, 0.114));
    var iq = vec2<f32>(0.0);
    for (var i = 0; i < 6; i = i + 1) {
        let s = fx_encode01(fx_tex(q - vec2<f32>(f32(i) * 0.0015 * u.params2.x, 0.0)).rgb);
        iq = iq + vec2<f32>(dot(s, vec3<f32>(0.596, -0.274, -0.322)), dot(s, vec3<f32>(0.211, -0.523, 0.312)));
    }
    iq = iq / 6.0 * (1.0 - 0.2 * u.params2.x);
    var rgb = vec3<f32>(
        yv + 0.956 * iq.x + 0.621 * iq.y,
        yv - 0.272 * iq.x - 0.647 * iq.y,
        yv - 1.106 * iq.x + 1.703 * iq.y,
    );
    if (fx_hash21(vec2<f32>(floor(frag.x / 3.0), line + floor(t * 60.0) * 7.0)) > 1.0 - 0.002 * u.params2.z) {
        rgb = vec3<f32>(1.0);
    }
    let c = fx_tex(uv);
    return fx_raw(vec4<f32>(postfx_srgb_decode(clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0))), c.a));
}

// 136: a radial zoom blur toward `center`: each pixel averaged along its
// line to the centre over `strength` of the distance. params2: center,
// strength, samples.
fn fx_zoom_blur(uv: vec2<f32>) -> vec4<f32> {
    let c0 = u.params2.xy;
    let n = max(i32(u.params2.w + 0.5), 1);
    var sum = vec4<f32>(0.0);
    for (var i = 0; i < n; i = i + 1) {
        let s = 1.0 - u.params2.z * f32(i) / f32(n);
        sum = sum + fx_tex(c0 + (uv - c0) * s);
    }
    return fx_raw(sum / f32(n));
}

// 137: a rolling shutter: each row read out at its own moment, `readout`
// of a frame apart from top to bottom, so what moves leans and what spins
// bends. The pixel is fetched from where the velocity (as MotionBlurPass's
// prepass: `normal_tex`, `hw_depth_tex`, `inv_proj`, `proj`) had it at its
// row's moment. params2.x: readout.
fn fx_rolling_shutter(uv: vec2<f32>) -> vec4<f32> {
    let v = fx_mb_raw_velocity(uv);
    let when = (uv.y - 0.5) * u.params2.x;
    return fx_raw(fx_tex(clamp(uv + v * when, vec2<f32>(0.0), vec2<f32>(1.0))));
}

// 138: letterbox: bars of `color` to frame the picture at `aspect`, top and
// bottom or at the sides, and an anamorphic `squeeze` stretching it wide
// about the centre. params2: aspect, squeeze; params3.rgb: bar colour.
fn fx_letterbox(uv: vec2<f32>, res: vec2<f32>) -> vec4<f32> {
    let q = vec2<f32>((uv.x - 0.5) / max(u.params2.y, 1e-3) + 0.5, uv.y);
    let c = fx_tex(q);
    let a = res.x / res.y;
    let want = max(u.params2.x, 1e-3);
    var bar = false;
    if (want > a) {
        bar = abs(uv.y - 0.5) > 0.5 * a / want;
    } else {
        bar = abs(uv.x - 0.5) > 0.5 * want / a;
    }
    if (bar) {
        return fx_raw(vec4<f32>(u.params3.rgb, 1.0));
    }
    return fx_raw(c);
}

// 139: light leaks and a film burn. Leaks: warm soft blobs drifting in from
// the frame's edges, screened over the picture by `amount`. Burn: a ragged
// front opening from a point as `burn` goes 0 to 1, glowing orange at its
// edge and white behind it — a transition. params2: amount, burn, time,
// seed.
fn fx_light_leak(uv: vec2<f32>, res: vec2<f32>) -> vec4<f32> {
    let c = fx_tex(uv);
    let aspect = vec2<f32>(res.x / res.y, 1.0);
    let t = u.params2.z;
    let seed = u.params2.w;
    var leak = vec3<f32>(0.0);
    for (var i = 0; i < 3; i = i + 1) {
        let fi = f32(i);
        let h = vec2<f32>(fx_hash21(vec2<f32>(seed, fi)), fx_hash21(vec2<f32>(fi, seed + 3.0)));
        let edge = select(vec2<f32>(-0.1, h.y), vec2<f32>(1.1, h.y), h.x > 0.5);
        let centre = edge + vec2<f32>(sin(t * 0.3 + fi * 2.0), cos(t * 0.23 + fi)) * 0.15;
        let d = length((uv - centre) * aspect);
        let tint = mix(vec3<f32>(1.0, 0.35, 0.1), vec3<f32>(1.0, 0.75, 0.3), h.y);
        leak = leak + tint * exp(-d * d * 6.0);
    }
    var rgb = c.rgb + leak * u.params2.x * (vec3<f32>(1.0) - min(c.rgb, vec3<f32>(1.0)));
    if (u.params2.y > 0.0) {
        let origin = vec2<f32>(fx_hash21(vec2<f32>(seed, 9.0)), fx_hash21(vec2<f32>(seed, 4.0)));
        let d = length((uv - origin) * aspect) + (fx_fbm(uv * aspect * 5.0 + vec2<f32>(seed)) - 0.5) * 0.3;
        let front = u.params2.y * 1.8;
        let glow = exp(-abs(d - front) * 18.0);
        let burnt = 1.0 - smoothstep(front - 0.05, front, d);
        rgb = mix(rgb, vec3<f32>(1.2, 1.1, 0.95), burnt) + vec3<f32>(1.0, 0.45, 0.1) * glow * 2.0;
    }
    return fx_raw(vec4<f32>(rgb, c.a));
}

// 140: underwater: light absorbed along the view ray, red first (Beer–
// Lambert, `absorption` scaling 0.45, 0.09, 0.06 per unit for red, green,
// blue) and replaced by the water's scattered colour, and caustics — light
// focused by the waves above — rippling over the surfaces, fading with
// distance. `hw_depth_tex`: a depth prepass; `inv_proj`: the inverse
// view-projection; the kernel buffer's [0]: the camera's position.
// params2: absorption, caustics, time, caustic scale; params3.rgb: water.
fn fx_caustic(p: vec2<f32>, t: f32) -> f32 {
    var v = 0.0;
    var q = p;
    for (var i = 0; i < 3; i = i + 1) {
        let a = sin(q.x + sin(q.y + t));
        let b = sin(q.y + sin(q.x - t * 0.8));
        v = v + abs(a * b);
        q = q * 1.7 + vec2<f32>(1.3, 2.1);
    }
    return pow(1.0 - v / 3.0, 4.0);
}

fn fx_underwater(uv: vec2<f32>) -> vec4<f32> {
    let c = fx_tex(uv);
    let d = fx_hw_depth(uv);
    let w = u.inv_proj * vec4<f32>(gl_uv(uv) * 2.0 - vec2<f32>(1.0), d, 1.0);
    let world = w.xyz / w.w;
    let cam = ssao_kernel_buf.samples[0].xyz;
    var dist = length(world - cam);
    if (d >= 1.0) {
        dist = 1e4;
    }
    let tr = exp(-dist * u.params2.x * vec3<f32>(0.45, 0.09, 0.06));
    var lit = c.rgb;
    if (d < 1.0) {
        let k = fx_caustic(world.xz * u.params2.w, u.params2.z * 1.5);
        lit = lit * (1.0 + u.params2.y * k * exp(-dist * 0.1));
    }
    return fx_raw(vec4<f32>(lit * tr + u.params3.rgb * (vec3<f32>(1.0) - tr), c.a));
}

// 141: frost on the lens, growing in from the edges as `amount` goes 0 to
// 1: behind it the picture is blurred `blur` pixels and whitened, and the
// crystals' edges catch the light. params2: amount, scale, blur, time.
fn fx_lens_frost(uv: vec2<f32>, res: vec2<f32>) -> vec4<f32> {
    let c = fx_tex(uv);
    let aspect = vec2<f32>(res.x / res.y, 1.0);
    let edge = min(min(uv.x, 1.0 - uv.x) * aspect.x, min(uv.y, 1.0 - uv.y));
    let n = fx_fbm(uv * aspect * u.params2.y);
    let reach = u.params2.x * 0.6;
    // Faded in over the first tenth of `amount`, so none is none: the noisy
    // edge would otherwise reach into the corners at 0.
    let frost = (1.0 - smoothstep(reach - 0.05, reach + 0.05, edge + (n - 0.5) * 0.25))
        * clamp(u.params2.x * 10.0, 0.0, 1.0);
    if (frost <= 0.0) {
        return fx_raw(c);
    }
    var sum = vec3<f32>(0.0);
    for (var i = 0; i < 8; i = i + 1) {
        let a = f32(i) * 2.39996323 + n * 6.0;
        let r = sqrt((f32(i) + 0.5) / 8.0) * u.params2.z;
        sum = sum + fx_tex(uv + vec2<f32>(cos(a), sin(a)) * r / res).rgb;
    }
    let blurred = sum / 8.0;
    let crystal = fx_vnoise(uv * aspect * u.params2.y * 24.0);
    let sparkle = smoothstep(0.88, 0.97, crystal) * 0.3;
    let frosted = mix(blurred, vec3<f32>(0.85, 0.92, 1.0), 0.35) + vec3<f32>(sparkle);
    return fx_raw(vec4<f32>(mix(c.rgb, frosted, frost), c.a));
}

// 142: colour vision deficiency, Machado, Oliveira and Fernandes (2009),
// in linear RGB: 0 protanopia, 1 deuteranopia, 2 tritanopia, at `severity`;
// with `daltonize`, Fidaner's correction instead: what the viewer cannot
// tell apart is moved into channels they can. params2: mode, severity,
// daltonize.
fn fx_cvd(c: vec3<f32>, mode: i32) -> vec3<f32> {
    var m = mat3x3<f32>(
        vec3<f32>(0.152286, 0.114503, -0.003882),
        vec3<f32>(1.052583, 0.786281, -0.048116),
        vec3<f32>(-0.204868, 0.099216, 1.051998),
    );
    if (mode == 1) {
        m = mat3x3<f32>(
            vec3<f32>(0.367322, 0.280085, -0.011820),
            vec3<f32>(0.860646, 0.672501, 0.042940),
            vec3<f32>(-0.227968, 0.047413, 0.968881),
        );
    } else if (mode == 2) {
        m = mat3x3<f32>(
            vec3<f32>(1.255528, -0.078411, 0.004733),
            vec3<f32>(-0.076749, 0.930809, 0.691367),
            vec3<f32>(-0.178779, 0.147602, 0.303900),
        );
    }
    return m * c;
}

fn fx_color_vision(uv: vec2<f32>) -> vec4<f32> {
    let c = fx_tex(uv);
    let mode = i32(u.params2.x + 0.5);
    let sim = mix(c.rgb, fx_cvd(c.rgb, mode), clamp(u.params2.y, 0.0, 1.0));
    if (u.params2.z > 0.5) {
        let err = c.rgb - sim;
        let shift = vec3<f32>(0.0, 0.7 * err.r + err.g, 0.7 * err.r + err.b);
        return fx_raw(vec4<f32>(max(c.rgb + shift, vec3<f32>(0.0)), c.a));
    }
    return fx_raw(vec4<f32>(max(sim, vec3<f32>(0.0)), c.a));
}

// ---- 143-154: threers's own, the fourth set ------------------------------

// Panini's mapping of a point on the Panini image plane back to the
// rectilinear plane, for a viewer `d` behind the cylinder's axis (d = 0 is
// rectilinear, 1 is the classic Panini); Sharpless's formulation, as Unity
// HDRP writes it.
fn fx_panini_to_rect(view_pos: vec2<f32>, d: f32) -> vec2<f32> {
    let view_dist = 1.0 + d;
    let hyp_sq = view_pos.x * view_pos.x + view_dist * view_dist;
    let isect_d = view_pos.x * d;
    let discrim = max(hyp_sq - isect_d * isect_d, 0.0);
    let cyl_dist_minus_d = (-isect_d * view_pos.x + view_dist * sqrt(discrim)) / hyp_sq;
    let cyl_dist = cyl_dist_minus_d + d;
    let cyl_pos = view_pos * (cyl_dist / view_dist);
    return cyl_pos / max(cyl_dist - d, 1e-5);
}

// Where the rectilinear plane's `x` lands on the Panini plane.
fn fx_rect_to_panini_x(x: f32, d: f32) -> f32 {
    let phi = atan(x);
    return (d + 1.0) * sin(phi) / (d + cos(phi));
}

// 143: wide-angle projections of a rectilinear frame drawn with a `fov`°
// vertical field of view. Mode 0, Panini: verticals stay straight and the
// stretched edges of a wide shot come back to their shapes, by `distance`
// (0 none, 1 full), scaled by `fill` to keep the frame's width. Mode 1,
// fisheye: an equidistant fisheye `fisheye`° across the diagonal; what the
// source does not reach is black. params2: mode, fov, distance or fisheye,
// fill.
fn fx_panini(uv: vec2<f32>, res: vec2<f32>) -> vec4<f32> {
    let aspect = res.x / res.y;
    let t = tan(radians(clamp(u.params2.y, 1.0, 170.0)) * 0.5);
    let ext = vec2<f32>(t * aspect, t);
    let p = uv * 2.0 - vec2<f32>(1.0);
    var src = uv;
    if (u.params2.x < 0.5) {
        let d = max(u.params2.z, 0.0);
        let s = mix(1.0, fx_rect_to_panini_x(ext.x, d) / ext.x, clamp(u.params2.w, 0.0, 1.0));
        let rect = fx_panini_to_rect(vec2<f32>(p.x, -p.y) * ext * s, d);
        src = vec2<f32>(rect.x / ext.x, -rect.y / ext.y) * 0.5 + vec2<f32>(0.5);
    } else {
        let diag = length(vec2<f32>(aspect, 1.0));
        let q = vec2<f32>(p.x * aspect, p.y) / diag;
        let r = length(q);
        let theta = r * radians(clamp(u.params2.z, 1.0, 359.0)) * 0.5;
        if (theta >= 1.5707) {
            return fx_raw(vec4<f32>(0.0, 0.0, 0.0, 1.0));
        }
        var dir = vec2<f32>(0.0);
        if (r > 1e-6) {
            dir = q / r;
        }
        // The ray's point on the rectilinear image plane, a unit focal
        // length out; the source spans ±t·aspect by ±t of it.
        let rect = dir * tan(theta);
        src = vec2<f32>(rect.x / (t * aspect), rect.y / t) * 0.5 + vec2<f32>(0.5);
    }
    if (any(src < vec2<f32>(0.0)) || any(src > vec2<f32>(1.0))) {
        return fx_raw(vec4<f32>(0.0, 0.0, 0.0, 1.0));
    }
    return fx_raw(fx_tex(src));
}

// 144: datamosh. Without the key frames that would bring in what is new,
// the last picture (`depth_tex`) is pushed along this frame's velocity
// (`normal_tex` / `hw_depth_tex`, MotionBlurPass's prepass) by `amount`, so
// colour smears with the motion; blocks `block` pixels square refresh from
// this frame (`input_tex`) at `refresh` per frame, and a key frame
// refreshes all. params2: refresh, block, seed, key frame; params3.x:
// amount.
fn fx_datamosh(uv: vec2<f32>, frag: vec2<f32>) -> vec4<f32> {
    let cur = fx_tex(uv);
    if (u.params2.w > 0.5) {
        return fx_raw(cur);
    }
    let cell = floor(frag / max(u.params2.y, 1.0));
    if (fx_hash21(cell + vec2<f32>(u.params2.z * 13.0, u.params2.z * 7.0)) < u.params2.x) {
        return fx_raw(cur);
    }
    let v = fx_mb_raw_velocity(uv) * u.params3.x;
    let held = fx_depth_tex(clamp(uv - v, vec2<f32>(0.0), vec2<f32>(1.0)));
    return fx_raw(vec4<f32>(held.rgb, cur.a));
}

// The palettes: 0 the Game Boy's four greens, 1 CGA's black, cyan, magenta
// and white, 2 PICO-8's sixteen, 3 one-bit black and white, 4 four of your
// own from the camera block's proj (one a column, sRGB).
fn fx_palette_size(p: i32) -> i32 {
    if (p == 2) { return 16; }
    if (p == 3) { return 2; }
    return 4;
}

fn fx_palette_color(p: i32, i: i32) -> vec3<f32> {
    if (p == 0) {
        if (i == 0) { return vec3<f32>(0.059, 0.220, 0.059); }
        if (i == 1) { return vec3<f32>(0.188, 0.384, 0.188); }
        if (i == 2) { return vec3<f32>(0.545, 0.675, 0.059); }
        return vec3<f32>(0.608, 0.737, 0.059);
    }
    if (p == 1) {
        if (i == 0) { return vec3<f32>(0.0); }
        if (i == 1) { return vec3<f32>(0.333, 1.0, 1.0); }
        if (i == 2) { return vec3<f32>(1.0, 0.333, 1.0); }
        return vec3<f32>(1.0);
    }
    if (p == 2) {
        switch i {
            case 0: { return vec3<f32>(0.0, 0.0, 0.0); }
            case 1: { return vec3<f32>(0.114, 0.169, 0.325); }
            case 2: { return vec3<f32>(0.494, 0.145, 0.325); }
            case 3: { return vec3<f32>(0.0, 0.529, 0.318); }
            case 4: { return vec3<f32>(0.671, 0.322, 0.212); }
            case 5: { return vec3<f32>(0.373, 0.341, 0.310); }
            case 6: { return vec3<f32>(0.761, 0.765, 0.780); }
            case 7: { return vec3<f32>(1.0, 0.945, 0.910); }
            case 8: { return vec3<f32>(1.0, 0.0, 0.302); }
            case 9: { return vec3<f32>(1.0, 0.639, 0.0); }
            case 10: { return vec3<f32>(1.0, 0.925, 0.153); }
            case 11: { return vec3<f32>(0.0, 0.894, 0.212); }
            case 12: { return vec3<f32>(0.161, 0.678, 1.0); }
            case 13: { return vec3<f32>(0.514, 0.463, 0.612); }
            case 14: { return vec3<f32>(1.0, 0.467, 0.659); }
            default: { return vec3<f32>(1.0, 0.8, 0.667); }
        }
    }
    if (p == 3) {
        return select(vec3<f32>(0.0), vec3<f32>(1.0), i == 1);
    }
    let c = u.proj[min(i, 3)];
    return c.xyz;
}

// 145: the frame in a fixed palette: each pixel (in cells `pixel` wide)
// takes the nearest palette colour, judged on the encoded colour with the
// "redmean" weighting so greens and reds weigh as the eye weighs them,
// after an ordered dither of `dither` palette steps. params2: palette,
// dither, pixel.
fn fx_palette(uv: vec2<f32>, frag: vec2<f32>, res: vec2<f32>) -> vec4<f32> {
    let cell = max(u.params2.z, 1.0);
    let centre = (floor(frag / cell) + vec2<f32>(0.5)) * cell / res;
    let c = fx_tex(centre);
    let pal = i32(u.params2.x + 0.5);
    let n = fx_palette_size(pal);
    var e = fx_encode01(c.rgb);
    let b = fx_bayer4(vec2<i32>(floor(frag / cell))) - 0.5;
    e = clamp(e + vec3<f32>(b * u.params2.y / f32(max(n - 1, 1))), vec3<f32>(0.0), vec3<f32>(1.0));
    var best = fx_palette_color(pal, 0);
    var best_d = 1e9;
    for (var i = 0; i < n; i = i + 1) {
        let q = fx_palette_color(pal, i);
        let d = e - q;
        let rm = (e.r + q.r) * 0.5;
        let dist = (2.0 + rm) * d.r * d.r + 4.0 * d.g * d.g + (3.0 - rm) * d.b * d.b;
        if (dist < best_d) {
            best_d = dist;
            best = q;
        }
    }
    return fx_raw(vec4<f32>(postfx_srgb_decode(best), c.a));
}

// 146: rain or snow. Four layers of streaks (or flakes) at increasing
// distance, each falling at `speed` and blown by `wind`, drawn only where
// nothing in the scene is nearer than the layer (`hw_depth_tex`, a depth
// prepass; ssao0: near, far; params3.y: perspective). params2: mode (0
// rain, 1 snow), intensity, time, wind; params3.x: size; the kernel
// buffer's [0].rgb: colour, [0].w: speed.
fn fx_precip_layer(uv: vec2<f32>, aspect: f32, k: f32, mode: f32, density: f32) -> f32 {
    let t = u.params2.z * ssao_kernel_buf.samples[0].w;
    let scale = (6.0 + k * 5.0) / max(u.params3.x, 0.1);
    var p = vec2<f32>(uv.x * aspect, uv.y) * scale;
    let fall = t * (1.0 + 0.4 * k) * select(2.5, 0.25, mode > 0.5) * scale * 0.25;
    p = p + vec2<f32>(-u.params2.w * fall, -fall) + vec2<f32>(k * 17.3, k * 5.1);
    if (mode < 0.5) {
        let col = floor(p.x * 3.0);
        let h = fx_hash21(vec2<f32>(col, k));
        if (h >= density) {
            return 0.0;
        }
        let y = fract(p.y * 0.35 + h * 9.0);
        let x = fract(p.x * 3.0) - 0.5;
        let streak = (1.0 - smoothstep(0.0, 0.08, abs(x))) * smoothstep(0.0, 0.05, y) * (1.0 - smoothstep(0.15, 0.3, y));
        return streak * 0.6;
    }
    let cell = floor(p);
    let h = vec2<f32>(fx_hash21(cell + vec2<f32>(k, 0.0)), fx_hash21(cell + vec2<f32>(0.0, k + 3.0)));
    if (h.x >= density) {
        return 0.0;
    }
    let sway = sin(u.params2.z * 1.3 + h.y * 6.28) * 0.15;
    let centre = vec2<f32>(0.2 + 0.6 * h.y + sway, 0.2 + 0.6 * h.x);
    let d = length(fract(p) - centre);
    return 1.0 - smoothstep(0.03, 0.09, d * (1.2 - 0.15 * k));
}

fn fx_precipitation(uv: vec2<f32>, res: vec2<f32>) -> vec4<f32> {
    let c = fx_tex(uv);
    let d = fx_hw_depth(uv);
    var z = 1e9;
    if (d < 1.0) {
        if (u.params3.y > 0.5) {
            z = -perspective_depth_to_view_z(d, u.ssao0.x, u.ssao0.y);
        } else {
            z = u.ssao0.x + d * (u.ssao0.y - u.ssao0.x);
        }
    }
    let aspect = res.x / res.y;
    var amount = 0.0;
    for (var k = 0; k < 4; k = k + 1) {
        let layer_z = 1.5 * pow(2.2, f32(k));
        if (z <= layer_z) {
            continue;
        }
        let fade = 1.0 / (1.0 + 0.35 * f32(k));
        amount = max(amount, fx_precip_layer(uv, aspect, f32(k), u.params2.x, u.params2.y) * fade);
    }
    let tint = ssao_kernel_buf.samples[0].rgb;
    return fx_raw(vec4<f32>(mix(c.rgb, tint, clamp(amount, 0.0, 1.0)), c.a));
}

// 147: pencil sketch: strokes of a fine noise smeared along the local edge
// direction (from the smoothed structure tensor in `depth_tex`, a line
// integral convolution `length` pixels long), laid down where the frame is
// dark — darker, more of them — with the edges themselves traced, on white
// paper. params2: length, density, edges.
fn fx_pencil(uv: vec2<f32>, res: vec2<f32>) -> vec4<f32> {
    let c = fx_tex(uv);
    let tensor = fx_depth_tex(uv).xyz;
    let e = tensor.x;
    let g = tensor.y;
    let f = tensor.z;
    let root = sqrt(max((e - g) * (e - g) + 4.0 * f * f, 0.0));
    let l1 = 0.5 * (e + g + root);
    var dir = vec2<f32>(f, l1 - e);
    if (length(dir) < 1e-8) {
        dir = vec2<f32>(0.7071, 0.7071);
    }
    dir = normalize(dir);
    let steps = 8;
    var stroke = 0.0;
    for (var i = -steps; i <= steps; i = i + 1) {
        let q = uv * res + dir * (f32(i) * u.params2.x / f32(steps));
        stroke = stroke + fx_hash21(floor(q));
    }
    // The averaged noise clusters near 0.5; stretched, it spans the range,
    // and a pixel is inked where it falls under the local darkness — so the
    // strokes thicken and crowd as the tone deepens.
    stroke = clamp((stroke / f32(2 * steps + 1) - 0.5) * 4.0 + 0.5, 0.0, 1.0);
    let tone = fx_luma(fx_encode01(c.rgb));
    let dark = clamp((1.0 - tone) * u.params2.y * 1.6, 0.0, 1.0);
    let lines = 1.0 - smoothstep(dark - 0.12, dark + 0.12, stroke);
    // The outline from the local gradient, a pixel or two wide; the
    // smoothed tensor gives the strokes their direction only.
    let px1 = vec2<f32>(1.0) / res;
    let gx = fx_luma(fx_encode01(fx_tex(uv + vec2<f32>(px1.x, 0.0)).rgb))
        - fx_luma(fx_encode01(fx_tex(uv - vec2<f32>(px1.x, 0.0)).rgb));
    let gy = fx_luma(fx_encode01(fx_tex(uv + vec2<f32>(0.0, px1.y)).rgb))
        - fx_luma(fx_encode01(fx_tex(uv - vec2<f32>(0.0, px1.y)).rgb));
    let gradient = clamp(length(vec2<f32>(gx, gy)) * 2.0 * u.params2.z, 0.0, 1.0);
    let graphite = clamp(lines * 0.85 + gradient, 0.0, 1.0);
    let paper = vec3<f32>(0.97, 0.96, 0.93);
    let out = mix(paper, vec3<f32>(0.18, 0.18, 0.2), graphite);
    return fx_raw(vec4<f32>(postfx_srgb_decode(out), c.a));
}

// 148: mosaics on a jittered grid of points `cell` pixels apart. Mode 0,
// stained glass: each Voronoi cell one colour (the frame at its point,
// saturated a little), the cells leaded by dark lines `lead` pixels wide.
// Mode 1, pointillism: a dot of colour at each point on white paper.
// params2: mode, cell, lead.
fn fx_mosaic_point(cell: vec2<f32>) -> vec2<f32> {
    return cell + vec2<f32>(fx_hash21(cell), fx_hash21(cell + vec2<f32>(19.0, 41.0))) * 0.8 + vec2<f32>(0.1);
}

fn fx_mosaic(uv: vec2<f32>, frag: vec2<f32>, res: vec2<f32>) -> vec4<f32> {
    let size = max(u.params2.y, 2.0);
    let p = frag / size;
    let base = floor(p);
    var d1 = 1e9;
    var d2 = 1e9;
    var nearest = vec2<f32>(0.0);
    for (var j = -1; j <= 1; j = j + 1) {
        for (var i = -1; i <= 1; i = i + 1) {
            let q = fx_mosaic_point(base + vec2<f32>(f32(i), f32(j)));
            let d = length(p - q);
            if (d < d1) {
                d2 = d1;
                d1 = d;
                nearest = q;
            } else if (d < d2) {
                d2 = d;
            }
        }
    }
    let col = fx_tex(clamp(nearest * size / res, vec2<f32>(0.0), vec2<f32>(1.0)));
    let l = fx_luma(col.rgb);
    let vivid = max(mix(vec3<f32>(l), col.rgb, 1.3), vec3<f32>(0.0));
    if (u.params2.x < 0.5) {
        let lead = 1.0 - smoothstep(0.0, max(u.params2.z, 0.5) / size, d2 - d1);
        return fx_raw(vec4<f32>(mix(vivid, vec3<f32>(0.02), lead), col.a));
    }
    let spot = 1.0 - smoothstep(0.38, 0.45, d1);
    return fx_raw(vec4<f32>(mix(vec3<f32>(0.95, 0.94, 0.9), vivid, spot), col.a));
}

// The hue of a colour in turns (0 to 1).
fn fx_hue(c: vec3<f32>) -> f32 {
    let mx = max(c.r, max(c.g, c.b));
    let mn = min(c.r, min(c.g, c.b));
    let d = mx - mn;
    if (d < 1e-5) {
        return 0.0;
    }
    var h = 0.0;
    if (mx == c.r) {
        h = (c.g - c.b) / d;
    } else if (mx == c.g) {
        h = 2.0 + (c.b - c.r) / d;
    } else {
        h = 4.0 + (c.r - c.g) / d;
    }
    return fract(h / 6.0 + 1.0);
}

// 149: selective colour: the frame in black and white, except colours
// within `range`° of `hue` (with `softness`° of fade), which keep theirs —
// and only as much as they are saturated, so a grey is grey whatever its
// tint. params2: hue (degrees), range, softness.
fn fx_selective_color(uv: vec2<f32>) -> vec4<f32> {
    let c = fx_tex(uv);
    let e = fx_encode01(c.rgb);
    let h = fx_hue(e) * 360.0;
    var dh = abs(h - u.params2.x);
    dh = min(dh, 360.0 - dh);
    let keep = 1.0 - smoothstep(u.params2.y, u.params2.y + max(u.params2.z, 1e-3), dh);
    let sat = max(e.r, max(e.g, e.b)) - min(e.r, min(e.g, e.b));
    let k = keep * smoothstep(0.05, 0.2, sat);
    let grey = vec3<f32>(fx_luma(c.rgb));
    return fx_raw(vec4<f32>(mix(grey, c.rgb, k), c.a));
}

// 150: chroma key: what is near `key` in chroma (CbCr, so lighting on the
// screen matters less) — within `threshold`, fading over `softness` — is
// replaced by `background`, and the key's colour spilled onto the rest is
// pulled out by `spill`. params2: threshold, softness, spill; params3.rgb:
// key (sRGB); the camera block's proj[0].xyz: background (linear).
fn fx_cbcr(e: vec3<f32>) -> vec2<f32> {
    return vec2<f32>(
        -0.168736 * e.r - 0.331264 * e.g + 0.5 * e.b,
        0.5 * e.r - 0.418688 * e.g - 0.081312 * e.b,
    );
}

fn fx_chroma_key(uv: vec2<f32>) -> vec4<f32> {
    let c = fx_tex(uv);
    let e = fx_encode01(c.rgb);
    let key = u.params3.rgb;
    let d = length(fx_cbcr(e) - fx_cbcr(key));
    let alpha = smoothstep(u.params2.x, u.params2.x + max(u.params2.y, 1e-4), d);
    var fg = c.rgb;
    // Spill: the key's dominant channel held down to the other two's mean.
    let kd = select(select(2, 1, key.g >= key.b), 0, key.r >= max(key.g, key.b));
    var v = fg;
    if (kd == 1) {
        v.g = min(v.g, mix(v.g, (v.r + v.b) * 0.5, u.params2.z));
    } else if (kd == 2) {
        v.b = min(v.b, mix(v.b, (v.r + v.g) * 0.5, u.params2.z));
    } else {
        v.r = min(v.r, mix(v.r, (v.g + v.b) * 0.5, u.params2.z));
    }
    fg = v;
    return fx_raw(vec4<f32>(mix(u.proj[0].xyz, fg, alpha), c.a));
}

// A 5 × 5 glyph packed in 25 bits, bit x + 5y from the bottom-left;
// `p` counts rows from the top.
fn fx_glyph(n: u32, p: vec2<i32>) -> f32 {
    if (p.x < 0 || p.x > 4 || p.y < 0 || p.y > 4) {
        return 0.0;
    }
    let bit = u32(p.x + (4 - p.y) * 5);
    return f32((n >> bit) & 1u);
}

// 151: ASCII art: each `cell`-pixel cell drawn as the character whose ink
// matches its brightness — " .:*o&8@#█" — in `color` or, with `colored`,
// the cell's own colour. params2: cell, colored; params3.rgb: colour.
fn fx_ascii(uv: vec2<f32>, frag: vec2<f32>, res: vec2<f32>) -> vec4<f32> {
    let size = max(u.params2.x, 4.0);
    let cell = floor(frag / size);
    let centre = (cell + vec2<f32>(0.5)) * size / res;
    let c = fx_tex(centre);
    let l = fx_luma(fx_encode01(c.rgb));
    var glyphs = array<u32, 10>(0u, 4096u, 65600u, 332772u, 15255086u, 23385164u, 15252014u, 13199452u, 11512810u, 33554431u);
    let idx = clamp(i32(l * 10.0), 0, 9);
    let local = vec2<i32>(floor((frag - cell * size) / size * 6.0));
    let ink = fx_glyph(glyphs[idx], local);
    var tint = u.params3.rgb;
    if (u.params2.y > 0.5) {
        tint = c.rgb / max(max(c.r, max(c.g, c.b)), 1e-3);
    }
    return fx_raw(vec4<f32>(tint * ink, 1.0));
}

// 152: stereo from one picture and its depth (`hw_depth_tex`): each eye's
// view shifted by its disparity — `separation` of the frame's width, zero
// at `convergence` — and combined: mode 0 red/cyan anaglyph (the left eye's
// red taken from its luminance, against retinal rivalry), mode 1
// side-by-side, each half squeezed. Holes the shift opens are filled from
// beside them. params2: mode, separation, convergence; params3.x:
// perspective; ssao0: near, far.
fn fx_stereo_z(uv: vec2<f32>) -> f32 {
    let d = fx_hw_depth(uv);
    if (d >= 1.0) {
        return 1e6;
    }
    if (u.params3.x > 0.5) {
        return -perspective_depth_to_view_z(d, u.ssao0.x, u.ssao0.y);
    }
    return u.ssao0.x + d * (u.ssao0.y - u.ssao0.x);
}

fn fx_eye(uv: vec2<f32>, side: f32) -> vec3<f32> {
    let z = fx_stereo_z(uv);
    let disparity = u.params2.y * (1.0 - u.params2.z / max(z, 1e-4)) * 0.5 * side;
    return fx_tex(clamp(uv + vec2<f32>(disparity, 0.0), vec2<f32>(0.0), vec2<f32>(1.0))).rgb;
}

fn fx_stereo(uv: vec2<f32>) -> vec4<f32> {
    let c = fx_tex(uv);
    if (u.params2.x < 0.5) {
        let left = fx_eye(uv, 1.0);
        let right = fx_eye(uv, -1.0);
        return fx_raw(vec4<f32>(0.7 * left.g + 0.3 * left.b, right.g, right.b, c.a));
    }
    if (uv.x < 0.5) {
        return fx_raw(vec4<f32>(fx_eye(vec2<f32>(uv.x * 2.0, uv.y), 1.0), c.a));
    }
    return fx_raw(vec4<f32>(fx_eye(vec2<f32>(uv.x * 2.0 - 1.0, uv.y), -1.0), c.a));
}

// 153: an in-between frame `t` of the way from the last frame (`depth_tex`)
// to this one (`input_tex`): each fetched along the velocity (`normal_tex`
// / `hw_depth_tex`) to where the pixel was at `t`, and blended by `t`.
// params2.x: t.
// The velocity to interpolate a pixel with. A pixel an object has just
// left has no velocity of its own (the prepass draws what is there now), so
// it takes the fastest velocity of something in front of it close enough
// to have travelled across it this frame.
fn fx_interp_velocity(uv: vec2<f32>) -> vec2<f32> {
    let res = vec2<f32>(textureDimensions(input_tex, 0));
    var best = fx_mb_raw_velocity(uv);
    var best_len = length(best * res);
    let d0 = fx_hw_depth(uv);
    for (var ring = 0; ring < 4; ring = ring + 1) {
        let r = 4.0 * pow(2.0, f32(ring));
        for (var k = 0; k < 8; k = k + 1) {
            let a = f32(k) * 0.78539816;
            let q = uv + vec2<f32>(cos(a), sin(a)) * r / res;
            if (any(q < vec2<f32>(0.0)) || any(q > vec2<f32>(1.0))) {
                continue;
            }
            let vq = fx_mb_raw_velocity(q);
            let lq = length(vq * res);
            if (lq > best_len && lq >= r && fx_hw_depth(q) <= d0) {
                best = vq;
                best_len = lq;
            }
        }
    }
    return best;
}

fn fx_frame_interp(uv: vec2<f32>) -> vec4<f32> {
    let t = clamp(u.params2.x, 0.0, 1.0);
    let v = fx_interp_velocity(uv);
    let from_last = fx_depth_tex(clamp(uv - v * t, vec2<f32>(0.0), vec2<f32>(1.0)));
    let from_this = fx_tex(clamp(uv + v * (1.0 - t), vec2<f32>(0.0), vec2<f32>(1.0)));
    return fx_raw(mix(from_last, from_this, t));
}

// 154: a real lens's own darkening toward the edge — the cos⁴ law, for a
// lens of `fov`° vertical field, by `amount` — and lens breathing: the
// picture scaled by `breathing` about the centre, as focusing a real lens
// changes its framing. params2: fov, amount, breathing.
fn fx_lens_vignette(uv: vec2<f32>, res: vec2<f32>) -> vec4<f32> {
    let s = max(u.params2.z, 1e-3);
    let q = (uv - vec2<f32>(0.5)) / s + vec2<f32>(0.5);
    let c = fx_tex(clamp(q, vec2<f32>(0.0), vec2<f32>(1.0)));
    let t = tan(radians(clamp(u.params2.x, 1.0, 170.0)) * 0.5);
    let p = (uv * 2.0 - vec2<f32>(1.0)) * vec2<f32>(t * res.x / res.y, t);
    let cos_t = 1.0 / sqrt(1.0 + dot(p, p));
    let fall = mix(1.0, pow(cos_t, 4.0), clamp(u.params2.y, 0.0, 1.0));
    return fx_raw(vec4<f32>(c.rgb * fall, c.a));
}

// ---- 156-159: threers's own: GlarePass's FFT ---------------------------------

// The convolution `GlarePass` runs through its own pipelines on wgpu, as
// post-fx draws for a backend without them (Metal). `input_tex` is the grid
// (32-bit, two complex values a texel, read by texel), `normal_tex` the
// kernel. params2: n, stage, axis (0 rows, 1 columns), sign (-1 forward,
// +1 inverse); params3: the frame's region of the grid (x, y), the unpack's
// scale and the pack's.

fn fx_glare_cmul(a: vec2<f32>, b: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(a.x * b.x - a.y * b.y, a.x * b.y + a.y * b.x);
}

// 156: the frame (`input_tex`, filtered) into the grid's corner, R + iG and
// B + i0 a texel; zeros around it.
fn fx_glare_pack(pos: vec2<f32>) -> vec4<f32> {
    let region = u.params3.xy;
    if (pos.x > region.x || pos.y > region.y) {
        return vec4<f32>(0.0);
    }
    let c = textureSampleLevel(input_tex, input_sampler, pos / region, 0.0);
    return vec4<f32>(c.rgb * u.params3.w, 0.0);
}

// 157: one radix-2 Stockham stage along a row or a column.
fn fx_glare_stage(pos: vec2<f32>) -> vec4<f32> {
    let n = u32(u.params2.x);
    let ns = 1u << u32(u.params2.y);
    let c = vec2<u32>(pos);
    let o = select(c.x, c.y, u.params2.z > 0.5);
    let jmod = o % (2u * ns);
    let k = jmod % ns;
    let j = (o / (2u * ns)) * ns + k;
    var c0 = c;
    var c1 = c;
    if (u.params2.z < 0.5) {
        c0.x = j;
        c1.x = j + n / 2u;
    } else {
        c0.y = j;
        c1.y = j + n / 2u;
    }
    let v0 = textureLoad(input_tex, vec2<i32>(c0), 0);
    let v1 = textureLoad(input_tex, vec2<i32>(c1), 0);
    let a = u.params2.w * 6.283185307 * f32(k) / f32(2u * ns);
    let w = vec2<f32>(cos(a), sin(a));
    let t = vec4<f32>(fx_glare_cmul(v1.xy, w), fx_glare_cmul(v1.zw, w));
    return select(v0 - t, v0 + t, jmod < ns);
}

// 158: times the kernel, each channel by its own (R's and G's transforms
// separated from R + iG by its symmetry, Z(k) and conj Z(-k)).
fn fx_glare_multiply(pos: vec2<f32>) -> vec4<f32> {
    let n = i32(u.params2.x);
    let c = vec2<i32>(pos);
    let m = (vec2<i32>(n) - c) % vec2<i32>(n);
    let z = textureLoad(input_tex, c, 0);
    let zm = textureLoad(input_tex, m, 0);
    let k = textureLoad(normal_tex, c, 0);
    let zc = vec2<f32>(zm.x, -zm.y);
    let rg = k.r * 0.5 * (z.xy + zc) + k.g * 0.5 * (z.xy - zc);
    return vec4<f32>(rg, z.zw * k.b);
}

// 159: the grid's corner back out as RGB, scaled.
fn fx_glare_unpack(pos: vec2<f32>) -> vec4<f32> {
    let v = textureLoad(input_tex, vec2<i32>(pos), 0) * u.params3.z;
    return vec4<f32>(max(v.xyz, vec3<f32>(0.0)), 1.0);
}

fn postfx_fragment_ext(
    frag: Out,
    kind: u32,
    uv: vec2<f32>,
    res: vec2<f32>,
    texel: vec2<f32>,
    base: vec4<f32>,
) -> vec4<f32> {
    // Three switches of ~40 cases, not one of 115: as one, llvmpipe (Mesa's
    // software Vulkan, what CI renders on) ran CAS (105) and the kinds behind
    // 35 other post-processing tests as if they were absent — the input came
    // back unchanged, with alpha 0 — while the copy (40) was right. Split, all
    // of them pass there; Metal and RADV ran the single switch correctly.
    if (kind < 80u) {
        switch kind {
            case 40u: { return fx_copy(uv); }
            case 41u: { return fx_basic_copy(uv); }
            case 42u: { return fx_luminosity_high_pass(uv); }
            case 43u: { return fx_bloom_blur(uv, res); }
            case 44u: { return fx_bloom_composite(uv); }
            case 45u: { return fx_convolution(uv); }
            case 46u: { return fx_combine(uv); }
            case 47u: { return fx_afterimage(uv); }
            case 48u: { return fx_outline_mask(uv); }
            case 49u: { return fx_outline_edge(uv, res); }
            case 50u: { return fx_outline_blur(uv, res); }
            case 51u: { return fx_outline_overlay(uv); }
            case 52u: { return fx_depth_view(uv); }
            case 53u: { return fx_depth_limited_blur(uv, res); }
            case 54u: { return fx_sao(uv, res); }
            case 55u: { return fx_ssr(uv, res, frag.pos.xy); }
            case 56u: { return fx_ssr_blur(uv, res); }
            case 58u: { return fx_smaa_edges(uv, res); }
            case 59u: { return fx_smaa_weights(uv, res); }
            case 60u: { return fx_smaa_blend(uv, res); }
            case 61u: { return fx_pixelated(uv); }
            case 62u: { return fx_lut(uv); }
            case 63u: { return fx_transition(uv); }
            case 64u: { return fx_output(uv); }
            case 65u: { return fx_mask_mix(uv); }
            case 66u: { return fx_cube_background(uv); }
            case 67u: { return fx_invert(uv); }
            case 68u: { return fx_brightness_contrast(uv); }
            case 69u: { return fx_hue_saturation(uv); }
            case 70u: { return fx_exposure(uv); }
            case 71u: { return fx_gamma_correction(uv); }
            case 72u: { return fx_vignette(uv); }
            case 73u: { return fx_rgb_shift(uv); }
            case 74u: { return fx_sepia(uv); }
            case 75u: { return fx_colorify(uv); }
            case 76u: { return fx_bleach_bypass(uv); }
            case 77u: { return fx_technicolor(uv); }
            case 78u: { return fx_color_correction(uv); }
            case 79u: { return fx_sobel(uv, res); }
            default: {}
        }
    } else if (kind < 120u) {
        switch kind {
            case 80u: { return fx_blur9(uv, vec2<f32>(u.params2.x, 0.0)); }
            case 81u: { return fx_blur9(uv, vec2<f32>(0.0, u.params2.x)); }
            case 82u: { return fx_kaleido(uv); }
            case 83u: { return fx_mirror(uv); }
            case 84u: { return fx_sharpen(uv); }
            case 85u: { return fx_grain(uv, frag.pos.xy); }
            case 86u: { return fx_motion_blur(uv); }
            case 87u: { return fx_gtao(uv, res); }
            case 88u: { return fx_poisson_denoise(uv, res); }
            case 89u: { return fx_gtao_blend(uv); }
            case 90u: { return fx_gtao_depth_view(uv); }
            case 91u: { return fx_god_rays(uv, frag.pos.xy); }
            case 92u: { return fx_add_scaled(uv); }
            case 93u: { return fx_lens_flare(uv); }
            case 94u: { return fx_streak(uv); }
            case 95u: { return fx_lens_distortion(uv); }
            case 96u: { return fx_ink_edges(uv, res); }
            case 97u: { return fx_dof_coc(uv); }
            case 98u: { return fx_dof_gather(uv, res); }
            case 99u: { return fx_kuwahara(uv); }
            case 100u: { return fx_crt(uv, frag.pos.xy); }
            case 101u: { return fx_heat_haze(uv); }
            case 102u: { return fx_motion_tile_max(frag.pos.xy); }
            case 103u: { return fx_motion_neighbor_max(uv); }
            case 104u: { return fx_motion_gather(uv, res, frag.pos.xy); }
            case 105u: { return fx_cas(uv); }
            case 106u: { return fx_dither(uv, frag.pos.xy); }
            case 107u: { return fx_posterize(uv); }
            case 108u: { return fx_hatching(uv, frag.pos.xy); }
            case 109u: { return fx_height_fog(uv); }
            case 110u: { return fx_contact_shadows(uv, frag.pos.xy); }
            case 111u: { return fx_ssgi(uv, frag.pos.xy); }
            case 112u: { return fx_ssgi_denoise(uv); }
            case 113u: { return fx_ssgi_composite(uv); }
            case 114u: { return fx_taa_resolve(uv); }
            case 115u: { return fx_structure_tensor(uv); }
            case 116u: { return fx_aniso_kuwahara(uv); }
            case 117u: { return fx_pixel_sort(uv); }
            case 118u: { return fx_lens_drops(uv, res); }
            case 119u: { return fx_log_luminance(uv, res); }
            default: {}
        }
    } else {
        switch kind {
            case 155u: { return fx_taa_gather(uv); }
            case 160u: { return fx_form_study(uv, res); }
            case 156u: { return fx_glare_pack(frag.pos.xy); }
            case 157u: { return fx_glare_stage(frag.pos.xy); }
            case 158u: { return fx_glare_multiply(frag.pos.xy); }
            case 159u: { return fx_glare_unpack(frag.pos.xy); }
            case 120u: { return fx_luminance_histogram(frag.pos.xy, res); }
            case 121u: { return fx_exposure_adapt(); }
            case 122u: { return fx_apply_exposure(uv); }
            case 123u: { return fx_local_tone(uv); }
            case 124u: { return fx_sss_blur(uv, res); }
            case 125u: { return fx_upscale_resolve(uv, res); }
            case 126u: { return fx_starburst(uv, res); }
            case 127u: { return fx_scope(uv, frag.pos.xy); }
            case 128u: { return fx_waveform(frag.pos.xy, res); }
            case 129u: { return fx_rgb_histogram(frag.pos.xy, res); }
            case 130u: { return fx_scope_overlay(uv, res); }
            case 131u: { return fx_watercolor(uv, res); }
            case 132u: { return fx_print(uv, frag.pos.xy, res); }
            case 133u: { return fx_cel(uv); }
            case 134u: { return fx_vision(uv, frag.pos.xy, res); }
            case 135u: { return fx_vhs(uv, frag.pos.xy, res); }
            case 136u: { return fx_zoom_blur(uv); }
            case 137u: { return fx_rolling_shutter(uv); }
            case 138u: { return fx_letterbox(uv, res); }
            case 139u: { return fx_light_leak(uv, res); }
            case 140u: { return fx_underwater(uv); }
            case 141u: { return fx_lens_frost(uv, res); }
            case 142u: { return fx_color_vision(uv); }
            case 143u: { return fx_panini(uv, res); }
            case 144u: { return fx_datamosh(uv, frag.pos.xy); }
            case 145u: { return fx_palette(uv, frag.pos.xy, res); }
            case 146u: { return fx_precipitation(uv, res); }
            case 147u: { return fx_pencil(uv, res); }
            case 148u: { return fx_mosaic(uv, frag.pos.xy, res); }
            case 149u: { return fx_selective_color(uv); }
            case 150u: { return fx_chroma_key(uv); }
            case 151u: { return fx_ascii(uv, frag.pos.xy, res); }
            case 152u: { return fx_stereo(uv); }
            case 153u: { return fx_frame_interp(uv); }
            case 154u: { return fx_lens_vignette(uv, res); }
            default: {}
        }
    }
    return base;

}
