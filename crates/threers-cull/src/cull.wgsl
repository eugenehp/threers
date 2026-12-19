// GPU culling: one invocation per object decides whether the object can be
// seen and writes its indirect draw arguments accordingly.
//
// This is the same test as threers-cull's CPU reference (gpu.rs,
// project.rs and hzb.rs), step for step:
//
//   1. Frustum: the bounds against the six planes.
//   2. Occlusion: the bounds projected to a pixel rectangle and a nearest
//      depth, compared with the farthest occluder depth over that rectangle
//      read from the hierarchical-Z pyramid.
//
// A visible object's draw is its template unchanged; a culled object's draw
// has an instance count of zero, which a multi-draw-indirect call skips.
//
// Bind group 0:
//   0  uniform               CullUniforms
//   1  storage, read         one ObjectBounds per object
//   2  storage, read         one DrawIndexedIndirect per object: the template
//   3  storage, read_write   one DrawIndexedIndirect per object: the output
//   4  texture_2d<f32>       the pyramid, r32float, with a full mip chain:
//                            HzbPyramid::texture_size() texels (the first
//                            level's size, each side rounded up to a power
//                            of two), mip k = HzbPyramid::texture_level(k).
//                            A level's texels sit in the top-left corner of
//                            its mip; the test reads no others.
//   5  storage, read_write   one atomic<u32>: the count of visible objects,
//                            which the caller zeroes before dispatching
//
// Dispatch ceil(object_count / 64) workgroups.

struct CullUniforms {
    // Projection times view, column-major.
    view_proj: mat4x4<f32>,
    // The frustum's planes as (normal, constant); inside is where
    // dot(normal, p) + constant >= 0.
    frustum: array<vec4<f32>, 6>,
    // The size in pixels of the depth buffer the pyramid was reduced from.
    screen_size: vec2<f32>,
    // How many times that buffer was halved to make the texture's mip 0.
    hzb_base_level: u32,
    // How many mips the texture has.
    hzb_level_count: u32,
    object_count: u32,
    // Bit 0: test the frustum. Bit 1: test occlusion.
    flags: u32,
}

// shape 0, a box: a = min corner, b = max corner.
// shape 1, a sphere: a = centre, b.x = radius.
struct ObjectBounds {
    a: vec3<f32>,
    shape: u32,
    b: vec3<f32>,
    reserved: u32,
}

// The argument layout of an indexed indirect draw.
struct DrawIndexedIndirect {
    index_count: u32,
    instance_count: u32,
    first_index: u32,
    base_vertex: i32,
    first_instance: u32,
}

@group(0) @binding(0) var<uniform> cull: CullUniforms;
@group(0) @binding(1) var<storage, read> objects: array<ObjectBounds>;
@group(0) @binding(2) var<storage, read> templates: array<DrawIndexedIndirect>;
@group(0) @binding(3) var<storage, read_write> draws: array<DrawIndexedIndirect>;
@group(0) @binding(4) var hzb: texture_2d<f32>;
@group(0) @binding(5) var<storage, read_write> visible_count: atomic<u32>;

const FLAG_FRUSTUM: u32 = 1u;
const FLAG_OCCLUSION: u32 = 2u;

const SHAPE_SPHERE: u32 = 1u;

const BOUNDED: u32 = 0u;
const CLIPPED: u32 = 1u;
const CROSSES_NEAR: u32 = 2u;

// The allowance for rounding, as a fraction of the size of the terms summed.
const ROUNDING: f32 = 5e-7;

// A pixel rectangle (y down) and a nearest depth that contain a volume, or
// the reason there is none.
struct Projected {
    px_min: vec2<f32>,
    px_max: vec2<f32>,
    min_depth: f32,
    status: u32,
}

fn unbounded(status: u32) -> Projected {
    return Projected(vec2<f32>(0.0), vec2<f32>(0.0), 0.0, status);
}

// From normalised device coordinates (y up) to pixels (y down).
fn to_pixels(low: vec3<f32>, high: vec2<f32>) -> Projected {
    let size = cull.screen_size;
    // The half added here is rounded at the scale of 1, however small the
    // coordinate; the pad takes that back, in pixels.
    let pad = ROUNDING * size;
    return Projected(
        vec2<f32>((low.x * 0.5 + 0.5) * size.x, (0.5 - high.y * 0.5) * size.y) - pad,
        vec2<f32>((high.x * 0.5 + 0.5) * size.x, (0.5 - low.y * 0.5) * size.y) + pad,
        low.z,
        BOUNDED,
    );
}

fn project_box(box_min: vec3<f32>, box_max: vec3<f32>) -> Projected {
    if (any(box_min > box_max)) {
        return unbounded(CLIPPED);
    }
    let m = cull.view_proj;
    // The matrix of magnitudes: applied to a point's magnitudes it gives
    // the scale each clip coordinate's rounding error goes by.
    let magnitudes = mat4x4<f32>(abs(m[0]), abs(m[1]), abs(m[2]), abs(m[3]));
    var all_before_near = true;
    var any_before_near = false;
    var low = vec3<f32>(3.0e38);
    var high = vec2<f32>(-3.0e38);
    for (var i = 0u; i < 8u; i += 1u) {
        let p = vec3<f32>(
            select(box_min.x, box_max.x, (i & 1u) != 0u),
            select(box_min.y, box_max.y, (i & 2u) != 0u),
            select(box_min.z, box_max.z, (i & 4u) != 0u),
        );
        let clip = m * vec4<f32>(p, 1.0);
        let scale = magnitudes * vec4<f32>(abs(p), 1.0);
        if (clip.z < 0.0) {
            any_before_near = true;
        }
        // A corner counts as before the near plane, towards dropping the
        // box, only beyond what rounding could have done to z.
        if (!(clip.z < -ROUNDING * scale.z)) {
            all_before_near = false;
        }
        // Written so that a NaN counts as crossing.
        if (!(clip.w > 0.0)) {
            any_before_near = true;
        }
        let q = clip.xyz / clip.w;
        let error = ROUNDING * ((scale.xyz + abs(q) * scale.w) / clip.w + abs(q));
        low = min(low, q - error);
        high = max(high, q.xy + error.xy);
    }
    if (all_before_near) {
        return unbounded(CLIPPED);
    }
    if (any_before_near) {
        return unbounded(CROSSES_NEAR);
    }
    return to_pixels(low, high);
}

// The least and greatest of (dot(a, p) + a4) / (dot(d, p) + d4) over the
// ball of radius r, given the numerator n and the denominator w at its
// centre: the two values whose level planes just touch the ball.
fn ratio_range(a: vec3<f32>, n: f32, d: vec3<f32>, w: f32, r: f32) -> vec2<f32> {
    let r2 = r * r;
    let length_d = length(d);
    let qa = (w - r * length_d) * (w + r * length_d);
    let qb = n * w - r2 * dot(a, d);
    let u = w * a - n * d;
    let x = cross(a, d);
    let root = sqrt(max(r2 * (dot(u, u) - r2 * dot(x, x)), 0.0));
    return vec2<f32>((qb - root) / qa, (qb + root) / qa);
}

fn project_sphere(center: vec3<f32>, radius: f32) -> Projected {
    if (radius < 0.0) {
        return unbounded(CLIPPED);
    }
    // rows[k] is the row of the matrix that makes clip coordinate k.
    var rows = transpose(cull.view_proj);
    let c = vec4<f32>(center, 1.0);
    let z = dot(rows[2], c);
    let w = dot(rows[3], c);
    let z_reach = radius * length(rows[2].xyz);
    let w_reach = radius * length(rows[3].xyz);
    let z_scale = dot(abs(rows[2]), abs(c)) + z_reach;
    if (z + z_reach < -ROUNDING * z_scale) {
        return unbounded(CLIPPED);
    }
    let w_least = w - w_reach;
    if (!(z - z_reach >= 0.0 && w_least > 0.0)) {
        return unbounded(CROSSES_NEAR);
    }
    let w_scale = dot(abs(rows[3]), abs(c)) + w_reach;
    let magnify = (w + w_reach) / w_least;
    var low = vec3<f32>(0.0);
    var high = vec3<f32>(0.0);
    for (var k = 0u; k < 3u; k += 1u) {
        let row = rows[k];
        let n = dot(row, c);
        let n_scale = dot(abs(row), abs(c)) + radius * length(row.xyz);
        let range = ratio_range(row.xyz, n, rows[3].xyz, w, radius);
        let bound = abs(range);
        let error = ROUNDING * magnify * ((n_scale + bound * w_scale) / w_least + bound);
        low[k] = range.x - error.x;
        high[k] = range.y + error.y;
    }
    return to_pixels(low, high.xy);
}

fn hzb_depth(x: u32, y: u32, mip: u32) -> f32 {
    return textureLoad(hzb, vec2<u32>(x, y), mip).x;
}

// Whether the pyramid shows the volume to be behind occluders at every
// pixel its rectangle can touch.
fn occluded(p: Projected) -> bool {
    if (p.status == CLIPPED) {
        return true;
    }
    if (p.status == CROSSES_NEAR) {
        return false;
    }
    // Written so that a NaN fails the comparison: not a rectangle, visible.
    if (!(p.px_min.x <= p.px_max.x && p.px_min.y <= p.px_max.y)) {
        return false;
    }
    let size = cull.screen_size;
    if (p.px_max.x < 0.0 || p.px_max.y < 0.0 || p.px_min.x >= size.x || p.px_min.y >= size.y) {
        return true;
    }
    // The pixels the corners fall in; every pixel whose centre is in the
    // rectangle lies between them.
    let last = size - vec2<f32>(1.0);
    let lo = vec2<u32>(clamp(floor(p.px_min), vec2<f32>(0.0), last));
    let hi = vec2<u32>(clamp(floor(p.px_max), vec2<f32>(0.0), last));

    // Climb until the rectangle is within two texels each way.
    let top = cull.hzb_base_level + cull.hzb_level_count - 1u;
    var level = cull.hzb_base_level;
    loop {
        let span = (hi >> vec2<u32>(level)) - (lo >> vec2<u32>(level));
        if (level >= top || (span.x <= 1u && span.y <= 1u)) {
            break;
        }
        level += 1u;
    }
    let t0 = lo >> vec2<u32>(level);
    let t1 = hi >> vec2<u32>(level);
    if (t1.x - t0.x > 1u || t1.y - t0.y > 1u) {
        // The pyramid stops short of a level coarse enough: no verdict.
        return false;
    }
    let mip = level - cull.hzb_base_level;
    let farthest = max(
        max(hzb_depth(t0.x, t0.y, mip), hzb_depth(t1.x, t0.y, mip)),
        max(hzb_depth(t0.x, t1.y, mip), hzb_depth(t1.x, t1.y, mip)),
    );
    return p.min_depth > farthest;
}

fn outside_frustum(object: ObjectBounds) -> bool {
    for (var i = 0u; i < 6u; i += 1u) {
        let plane = cull.frustum[i];
        if (object.shape == SHAPE_SPHERE) {
            if (dot(plane.xyz, object.a) + plane.w < -object.b.x) {
                return true;
            }
        } else {
            // The corner of the box furthest along the plane's normal.
            let corner = select(object.a, object.b, plane.xyz > vec3<f32>(0.0));
            if (dot(plane.xyz, corner) + plane.w < 0.0) {
                return true;
            }
        }
    }
    return false;
}

@compute @workgroup_size(64)
fn cull_main(@builtin(global_invocation_id) id: vec3<u32>) {
    let index = id.x;
    if (index >= cull.object_count) {
        return;
    }
    let object = objects[index];
    var visible = true;
    if ((cull.flags & FLAG_FRUSTUM) != 0u && outside_frustum(object)) {
        visible = false;
    }
    if (visible && (cull.flags & FLAG_OCCLUSION) != 0u) {
        var projected: Projected;
        if (object.shape == SHAPE_SPHERE) {
            projected = project_sphere(object.a, object.b.x);
        } else {
            projected = project_box(object.a, object.b);
        }
        visible = !occluded(projected);
    }
    var draw = templates[index];
    if (visible) {
        atomicAdd(&visible_count, 1u);
    } else {
        draw.instance_count = 0u;
    }
    draws[index] = draw;
}
