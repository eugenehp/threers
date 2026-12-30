// The implicit cloth solver as compute: the potential's gradient, the Neural
// Deformable Optimizer's network, pairs by hashed grids and Divide and
// Truncate. The CPU's algorithm (mod.rs, contact.rs, net.rs), each particle
// gathering what it needs, so nothing is summed atomically. See gpu.rs.
//
// `W4` (the network's width over four) and `WIDE` (its width) are prepended.

const RELAX: f32 = 0.85;
const LEAST: f32 = 2e-5;
const NONE: u32 = 0xffffffffu;
const HISTORY: u32 = 3u;

struct Pose { p: vec4<f32>, x: vec4<f32>, y: vec4<f32>, z: vec4<f32> };
struct Obstacle {
    size: vec4<f32>,
    // shape (0 plane, 1 sphere, 2 capsule, 3 cylinder, 4 box), friction
    kind: vec4<f32>,
    a: Pose,
    b: Pose,
};
struct Params {
    n: u32, tris: u32, edges: u32, verts: u32,
    // sections of `mesh`, in words
    node_at: u32, near_at: u32, corner_at: u32, hinge_at: u32,
    tri_at: u32, bend_at: u32, edge_at: u32, vert_at: u32,
    rest_at: u32, wind_at: u32, hold_at: u32, pair_cap: u32,
    // sections of `at`
    tri_head: u32, tri_next: u32, edge_head: u32, edge_next: u32,
    pair_head: u32, pair_next: u32, tri_mask: u32, edge_mask: u32,
    h: f32, t: f32, self_on: u32, obstacles: u32,
    mu: f32, lambda: f32, warp: f32, weft: f32,
    contact_r: f32, contact_k: f32, collider_r: f32, collider_k: f32,
    friction: f32, slip: f32, spacing: f32, density: f32,
    gravity: vec4<f32>,
    // air density · drag / 2, air density · skin drag / 2, air on, softness
    air: vec4<f32>,
    ob: array<Obstacle, 16>,
};

@group(0) @binding(0) var<uniform> P: Params;
@group(0) @binding(1) var<storage, read> mesh: array<u32>;
@group(0) @binding(2) var<storage, read> wts: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read_write> s: array<vec4<f32>>;
@group(0) @binding(4) var<storage, read_write> lat: array<vec4<f32>>;
@group(0) @binding(5) var<storage, read_write> pairs: array<u32>;
@group(0) @binding(6) var<storage, read_write> at: array<atomic<u32>>;

// a pair: four corners, whether they are two edges, where contact starts,
// and how far apart it was when gathered
const PAIR: u32 = 7u;

// sections of `s`, each n long
const X: u32 = 0u;        // and in w, how far that is from ANCHOR
const V: u32 = 1u;
const LAST: u32 = 2u;
const PG: u32 = 3u;       // three past gradients, newest first
const PD: u32 = 6u;       // three past moves
const X0: u32 = 9u;
const Y: u32 = 10u;
const G: u32 = 11u;
const D: u32 = 12u;
const ANCHOR: u32 = 13u;
const SECTIONS: u32 = 14u;
// then globals: [scale, rms, -, query], [free particles, -, -, -]

fn sec(k: u32, i: u32) -> u32 { return k * P.n + i; }
fn globals() -> u32 { return SECTIONS * P.n; }
fn fetch(k: u32, i: u32) -> vec3<f32> { return s[k * P.n + i].xyz; }
fn put(k: u32, i: u32, v: vec3<f32>) { s[k * P.n + i] = vec4<f32>(v, 0.0); }
fn place(i: u32, x: vec3<f32>) { s[i] = vec4<f32>(x, distance(x, fetch(ANCHOR, i))); }
fn real(i: u32) -> f32 { return bitcast<f32>(mesh[i]); }
fn mass(i: u32) -> f32 { return real(P.node_at + 2u * i); }
fn is_free(i: u32) -> bool { return mesh[P.hold_at + 8u * i + 7u] == 0u; }
fn mesh3(i: u32) -> vec3<f32> { return vec3<f32>(real(i), real(i + 1u), real(i + 2u)); }

// ── elasticity ──

fn membrane_force(i: u32) -> vec3<f32> {
    var f = vec3<f32>(0.0);
    let e = mesh[P.corner_at + i + 1u];
    for (var c = mesh[P.corner_at + i]; c < e; c++) {
        let corner = mesh[P.corner_at + c];
        let t = P.tri_at + 8u * (corner >> 2u);
        let k = corner & 3u;
        let a = fetch(X, mesh[t]);
        let e1 = fetch(X, mesh[t + 1u]) - a;
        let e2 = fetch(X, mesh[t + 2u]) - a;
        let g1 = vec2<f32>(real(t + 3u), real(t + 4u));
        let g2 = vec2<f32>(real(t + 5u), real(t + 6u));
        let u = e1 * g1.x + e2 * g2.x;
        let w = e1 * g1.y + e2 * g2.y;
        let cr = cross(u, w);
        let j = length(cr);
        var pu = u * P.mu;
        var pw = w * P.mu;
        if (j > 1e-9) {
            let n = cr / j;
            let q = P.lambda * (j - 1.0) - P.mu;
            pu += cross(w, n) * q;
            pw += cross(n, u) * q;
        }
        let lu = length(u);
        let lw = length(w);
        if (lu > 1e-9) { pu += u * (P.warp * (lu - 1.0) / lu); }
        if (lw > 1e-9) { pw += w * (P.weft * (lw - 1.0) / lw); }
        var g = -g1 - g2;
        if (k == 1u) { g = g1; }
        if (k == 2u) { g = g2; }
        f += (pu * g.x + pw * g.y) * real(t + 7u);
    }
    return f;
}

fn bend_force(i: u32) -> vec3<f32> {
    var f = vec3<f32>(0.0);
    let last = mesh[P.hinge_at + i + 1u];
    for (var c = mesh[P.hinge_at + i]; c < last; c++) {
        let corner = mesh[P.hinge_at + c];
        let b = P.bend_at + 6u * (corner >> 2u);
        let k = corner & 3u;
        let pa = fetch(X, mesh[b]);
        let pb = fetch(X, mesh[b + 1u]);
        let pc = fetch(X, mesh[b + 2u]);
        let pd = fetch(X, mesh[b + 3u]);
        let e = pb - pa;
        let el2 = dot(e, e);
        let n1 = cross(pa - pc, pb - pc);
        let n2 = cross(pb - pd, pa - pd);
        let l1 = dot(n1, n1);
        let l2 = dot(n2, n2);
        if (el2 < 1e-20 || l1 < 1e-24 || l2 < 1e-24) { continue; }
        let el = sqrt(el2);
        let n1h = n1 / sqrt(l1);
        let n2h = n2 / sqrt(l2);
        var th = atan2(dot(cross(n1h, n2h), e) / el, dot(n1h, n2h)) - real(b + 4u);
        if (th > 3.14159265) { th -= 6.28318531; }
        if (th < -3.14159265) { th += 6.28318531; }
        let gc = n1 * (-el / l1);
        let gd = n2 * (-el / l2);
        let tc = dot(pc - pa, e) / el2;
        let td = dot(pd - pa, e) / el2;
        var g = gc;
        if (k == 0u) { g = -(gc * (1.0 - tc) + gd * (1.0 - td)); }
        if (k == 1u) { g = -(gc * tc + gd * td); }
        if (k == 3u) { g = gd; }
        f += g * (real(b + 5u) * th);
    }
    return f;
}

// ── contact ──

fn on_edge(p: vec3<f32>, a: vec3<f32>, b: vec3<f32>) -> vec2<f32> {
    let e = b - a;
    let t = clamp(dot(p - a, e) / max(dot(e, e), 1e-30), 0.0, 1.0);
    let d = p - a - e * t;
    return vec2<f32>(t, dot(d, d));
}
// For needles, whose insides are lost in rounding.
fn closest_on_outline(p: vec3<f32>, a: vec3<f32>, b: vec3<f32>, c: vec3<f32>) -> vec3<f32> {
    let u = on_edge(p, a, b);
    let v = on_edge(p, b, c);
    let w = on_edge(p, c, a);
    if (u.y <= v.y && u.y <= w.y) { return vec3<f32>(1.0 - u.x, u.x, 0.0); }
    if (v.y <= w.y) { return vec3<f32>(0.0, 1.0 - v.x, v.x); }
    return vec3<f32>(w.x, 0.0, 1.0 - w.x);
}

fn closest_on_triangle(p: vec3<f32>, a: vec3<f32>, b: vec3<f32>, c: vec3<f32>) -> vec3<f32> {
    let ab = b - a;
    let ac = c - a;
    let ap = p - a;
    let face = cross(ab, ac);
    if (dot(face, face) < 1e-7 * dot(ab, ab) * dot(ac, ac)) { return closest_on_outline(p, a, b, c); }
    let d1 = dot(ab, ap);
    let d2 = dot(ac, ap);
    if (d1 <= 0.0 && d2 <= 0.0) { return vec3<f32>(1.0, 0.0, 0.0); }
    let bp = p - b;
    let d3 = dot(ab, bp);
    let d4 = dot(ac, bp);
    if (d3 >= 0.0 && d4 <= d3) { return vec3<f32>(0.0, 1.0, 0.0); }
    let vc = d1 * d4 - d3 * d2;
    if (vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0) {
        let t = d1 / (d1 - d3);
        return vec3<f32>(1.0 - t, t, 0.0);
    }
    let cp = p - c;
    let d5 = dot(ab, cp);
    let d6 = dot(ac, cp);
    if (d6 >= 0.0 && d5 <= d6) { return vec3<f32>(0.0, 0.0, 1.0); }
    let vb = d5 * d2 - d1 * d6;
    if (vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0) {
        let t = d2 / (d2 - d6);
        return vec3<f32>(1.0 - t, 0.0, t);
    }
    let va = d3 * d6 - d5 * d4;
    if (va <= 0.0 && d4 - d3 >= 0.0 && d5 - d6 >= 0.0) {
        let t = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return vec3<f32>(0.0, 1.0 - t, t);
    }
    let q = 1.0 / (va + vb + vc);
    return vec3<f32>(1.0 - (vb + vc) * q, vb * q, vc * q);
}

fn closest_on_segments(p0: vec3<f32>, p1: vec3<f32>, q0: vec3<f32>, q1: vec3<f32>) -> vec2<f32> {
    let d1 = p1 - p0;
    let d2 = q1 - q0;
    let r = p0 - q0;
    let a = dot(d1, d1);
    let e = dot(d2, d2);
    let f = dot(d2, r);
    if (a <= 1e-18 && e <= 1e-18) { return vec2<f32>(0.0); }
    if (a <= 1e-18) { return vec2<f32>(0.0, clamp(f / e, 0.0, 1.0)); }
    let c = dot(d1, r);
    if (e <= 1e-18) { return vec2<f32>(clamp(-c / a, 0.0, 1.0), 0.0); }
    let b = dot(d1, d2);
    let den = a * e - b * b;
    var u = 0.0;
    if (den > 1e-6 * a * e) { u = clamp((b * f - c * e) / den, 0.0, 1.0); }
    var t = (b * u + f) / e;
    if (t < 0.0) {
        t = 0.0;
        u = clamp(-c / a, 0.0, 1.0);
    } else if (t > 1.0) {
        t = 1.0;
        u = clamp((b - c) / a, 0.0, 1.0);
    }
    return vec2<f32>(u, t);
}

// Signed weights of a pair's four corners: Σ wᵢ xᵢ runs from the second
// primitive to the first.
fn weights(edges: bool, a: vec3<f32>, b: vec3<f32>, c: vec3<f32>, d: vec3<f32>) -> vec4<f32> {
    if (edges) {
        let t = closest_on_segments(a, b, c, d);
        return vec4<f32>(1.0 - t.x, t.x, t.y - 1.0, -t.y);
    }
    return vec4<f32>(1.0, -closest_on_triangle(a, b, c, d));
}
fn apart(w: vec4<f32>, a: vec3<f32>, b: vec3<f32>, c: vec3<f32>, d: vec3<f32>) -> vec3<f32> {
    return (b - a) * w.y + (c - a) * w.z + (d - a) * w.w;
}

// ψ'(s) / s of the smoothed Coulomb potential.
fn slip_slope(v: f32, eps: f32) -> f32 {
    if (v < eps) { return 2.0 / eps - v / (eps * eps); }
    return 1.0 / v;
}

// No less than the pair's distance now: neither primitive has come closer than
// its farthest-moved corner. Reading this spares most pairs the rest.
fn at_least(q: u32) -> f32 {
    let a = s[pairs[q]].w;
    let b = s[pairs[q + 1u]].w;
    let cd = max(s[pairs[q + 2u]].w, s[pairs[q + 3u]].w);
    let far = select(a + max(b, cd), max(a, b) + cd, pairs[q + 4u] != 0u);
    return bitcast<f32>(pairs[q + 6u]) - far;
}

fn contact_force(i: u32) -> vec3<f32> {
    var f = vec3<f32>(0.0);
    let eps = P.h * P.slip;
    var link = atomicLoad(&at[P.pair_head + i]);
    while (link != NONE) {
        let q = PAIR * (link >> 2u);
        if (at_least(q) > bitcast<f32>(pairs[q + 5u])) {
            link = atomicLoad(&at[P.pair_next + link]);
            continue;
        }
        let v = vec4<u32>(pairs[q], pairs[q + 1u], pairs[q + 2u], pairs[q + 3u]);
        let a = fetch(X, v.x);
        let b = fetch(X, v.y);
        let c = fetch(X, v.z);
        let d = fetch(X, v.w);
        let w = weights(pairs[q + 4u] != 0u, a, b, c, d);
        let gap = apart(w, a, b, c, d);
        let dist = length(gap);
        let deep = bitcast<f32>(pairs[q + 5u]) - dist;
        if (deep > 0.0 && dist > 1e-12) {
            let n = gap / dist;
            let load = 3.0 * P.contact_k * deep * deep;
            var slip = (a - fetch(X0, v.x)) * w.x + (b - fetch(X0, v.y)) * w.y
                + (c - fetch(X0, v.z)) * w.z + (d - fetch(X0, v.w)) * w.w;
            slip -= n * dot(slip, n);
            let rub = P.friction * load * slip_slope(length(slip), eps);
            f += (slip * rub - n * load) * w[link & 3u];
        }
        link = atomicLoad(&at[P.pair_next + link]);
    }
    return f;
}

// ── colliders ──

fn turn(p: Pose, v: vec3<f32>) -> vec3<f32> { return p.x.xyz * v.x + p.y.xyz * v.y + p.z.xyz * v.z; }
fn to_local(p: Pose, v: vec3<f32>) -> vec3<f32> {
    let q = v - p.p.xyz;
    return vec3<f32>(dot(q, p.x.xyz), dot(q, p.y.xyz), dot(q, p.z.xyz));
}
fn sign1(v: vec3<f32>) -> vec3<f32> { return select(vec3<f32>(1.0), vec3<f32>(-1.0), v < vec3<f32>(0.0)); }

// Outward normal and signed distance, in the collider's frame.
fn surface(kind: u32, z: vec4<f32>, p: vec3<f32>) -> vec4<f32> {
    switch kind {
        case 0u: { return vec4<f32>(z.xyz, dot(p, z.xyz)); }
        case 1u, 2u: {
            var q = p;
            var r = z.x;
            var fall = vec3<f32>(0.0, 1.0, 0.0);
            if (kind == 2u) {
                q.y -= clamp(p.y, -z.x, z.x);
                r = z.y;
                fall = vec3<f32>(1.0, 0.0, 0.0);
            }
            let l = length(q);
            if (l > 1e-9) { fall = q / l; }
            return vec4<f32>(fall, l - r);
        }
        case 3u: {
            let r = length(p.xz);
            var out = vec3<f32>(1.0, 0.0, 0.0);
            if (r > 1e-9) { out = vec3<f32>(p.x / r, 0.0, p.z / r); }
            let ax = vec3<f32>(0.0, sign1(p).y, 0.0);
            let dx = r - (z.x - z.z);
            let dy = abs(p.y) - (z.y - z.z);
            if (dx > 0.0 && dy > 0.0) {
                let l = sqrt(dx * dx + dy * dy);
                return vec4<f32>((out * dx + ax * dy) / l, l - z.z);
            }
            if (dx > dy) { return vec4<f32>(out, dx - z.z); }
            return vec4<f32>(ax, dy - z.z);
        }
        default: {
            let q = abs(p) - (z.xyz - z.w);
            let sg = sign1(p);
            let o = max(q, vec3<f32>(0.0));
            let l = length(o);
            if (l > 0.0) { return vec4<f32>(o * sg / l, l - z.w); }
            let m = max(q.x, max(q.y, q.z));
            if (m == q.x) { return vec4<f32>(sg.x, 0.0, 0.0, m - z.w); }
            if (m == q.y) { return vec4<f32>(0.0, sg.y, 0.0, m - z.w); }
            return vec4<f32>(0.0, 0.0, sg.z, m - z.w);
        }
    }
}

fn collider_force(i: u32) -> vec3<f32> {
    var f = vec3<f32>(0.0);
    let x = fetch(X, i);
    let eps = P.h * P.slip;
    for (var k = 0u; k < P.obstacles; k++) {
        let p = to_local(P.ob[k].b, x);
        let c = surface(u32(P.ob[k].kind.x), P.ob[k].size, p);
        let deep = P.collider_r - c.w;
        if (deep <= 0.0) { continue; }
        let n = turn(P.ob[k].b, c.xyz);
        let load = 3.0 * P.collider_k * deep * deep;
        var slip = turn(P.ob[k].a, p) + P.ob[k].a.p.xyz - fetch(X0, i);
        slip -= n * dot(slip, n);
        let rub = P.ob[k].kind.y * load * slip_slope(length(slip), eps);
        f += slip * rub - n * load;
    }
    return f;
}

@compute @workgroup_size(64)
fn gradient(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    if (i >= P.n) { return; }
    if (!is_free(i)) {
        put(G, i, vec3<f32>(0.0));
        return;
    }
    var g = (fetch(X, i) - fetch(Y, i)) * (mass(i) / (P.h * P.h));
    g += membrane_force(i) + bend_force(i) + collider_force(i);
    if (P.self_on != 0u) { g += contact_force(i); }
    put(G, i, g);
}

// ── sums over the sheet ──

// A dispatch costs about the same however little it does, so each of these is
// one workgroup, an invocation to every 64th particle, and not a tree.

var<workgroup> sum_: array<vec4<f32>, 64>;

// Into `sum_[0]`: free particles, |g|², and |d|² before and after the cut.
fn add_up(k: u32) {
    var a = vec4<f32>(0.0);
    for (var i = k; i < P.n; i += 64u) {
        if (is_free(i)) {
            let g = fetch(G, i);
            let d = s[sec(D, i)];
            a += vec4<f32>(1.0, dot(g, g), d.w, dot(d.xyz, d.xyz));
        }
    }
    sum_[k] = a;
    workgroupBarrier();
    if (k == 0u) {
        for (var q = 1u; q < 64u; q++) { a += sum_[q]; }
        sum_[0] = a;
    }
}

@compute @workgroup_size(64)
fn total_gradient(@builtin(local_invocation_index) k: u32) {
    add_up(k);
    if (k != 0u) { return; }
    let a = sum_[0];
    let r = max(sqrt(a.y / (3.0 * max(a.x, 1.0))), 1e-20);
    s[globals()].y = r;
    s[globals() + 1u].x = a.x;
    // a time step's first: one Jacobi move
    if (s[globals()].x == 0.0) { s[globals()].x = clamp(r * P.air.w, 1e-10, 0.1); }
}

// Truncation shortened the step the network thought it took.
fn total_move(k: u32) {
    add_up(k);
    if (k != 0u) { return; }
    let a = sum_[0];
    if (a.z > 0.0) {
        let r = sqrt(a.w / a.z);
        if (r < 0.999) { s[globals()].x = max(s[globals()].x * clamp(r, 0.1, 1.0), 1e-10); }
    }
}

// ── the network: a workgroup a particle, an invocation four channels ──

var<workgroup> a_: array<vec4<f32>, WIDE>;
var<workgroup> b_: array<vec4<f32>, W4>;
var<workgroup> stat: vec2<f32>;

fn silu(x: vec4<f32>) -> vec4<f32> { return x / (1.0 + exp(-clamp(x, vec4<f32>(-80.0), vec4<f32>(80.0)))); }

// where each matrix starts in `wts`, rows padded to whole vectors
const ENC1: u32 = 0u;
const ENC1B: u32 = ENC1 + 21u * W4;
const ENC2: u32 = ENC1B + W4;
const ENC2B: u32 = ENC2 + WIDE * W4;
const LN1G: u32 = ENC2B + W4;
const LN1B: u32 = LN1G + W4;
const AGG1: u32 = LN1B + W4;
const AGG1B: u32 = AGG1 + WIDE * WIDE;
const AGG2: u32 = AGG1B + WIDE;
const AGG2B: u32 = AGG2 + 4u * WIDE * W4;
const LN2G: u32 = AGG2B + W4;
const LN2B: u32 = LN2G + W4;
const DIR1: u32 = LN2B + W4;
const DIR1B: u32 = DIR1 + WIDE * W4;
const DIR2: u32 = DIR1B + W4;
const SC1: u32 = DIR2 + WIDE;
const SC1B: u32 = SC1 + WIDE * W4;
const SC2: u32 = SC1B + W4;

fn feature(i: u32, q: u32) -> vec3<f32> {
    let gl = s[globals()];
    var v: vec3<f32>;
    if (q == 0u) {
        v = fetch(G, i) / gl.y;
    } else if (q <= HISTORY) {
        v = fetch(PG + q - 1u, i) / gl.y;
    } else {
        v = fetch(PD + q - 1u - HISTORY, i) / gl.x;
    }
    let a = min(length(v), 1e6);
    if (a < 1e-3) { return v; }
    return v * (log(a + sqrt(a * a + 1.0)) / a);
}

// lat: [0, n·W4) the encoding · [n·W4, 2n·W4) after aggregation · then sums
@compute @workgroup_size(W4)
fn encode(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_index) k: u32) {
    let i = wg.x;
    var h = wts[ENC1B + k];
    for (var q = 0u; q < 7u; q++) {
        let v = feature(i, q);
        let r = ENC1 + 3u * q * W4 + k;
        h += wts[r] * v.x + wts[r + W4] * v.y + wts[r + 2u * W4] * v.z;
    }
    b_[k] = silu(h);
    workgroupBarrier();
    var o = wts[ENC2B + k];
    for (var q = 0u; q < W4; q++) {
        let v = b_[q];
        let r = ENC2 + 4u * q * W4 + k;
        o += wts[r] * v.x + wts[r + W4] * v.y + wts[r + 2u * W4] * v.z + wts[r + 3u * W4] * v.w;
    }
    lat[i * W4 + k] = o;
}

fn spread() -> vec2<f32> {
    var m = 0.0;
    for (var q = 0u; q < W4; q++) { m += dot(b_[q], vec4<f32>(1.0)); }
    m /= f32(WIDE);
    var v = 0.0;
    for (var q = 0u; q < W4; q++) {
        let d = b_[q] - m;
        v += dot(d, d);
    }
    return vec2<f32>(m, inverseSqrt(v / f32(WIDE) + 1e-5));
}

@compute @workgroup_size(WIDE)
fn aggregate(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_index) k: u32) {
    let i = wg.x;
    if (k < W4) {
        var m = vec4<f32>(0.0);
        let lo = mesh[P.near_at + i];
        let hi = mesh[P.near_at + i + 1u];
        for (var c = lo; c < hi; c++) { m += lat[mesh[P.near_at + c] * W4 + k]; }
        b_[k] = m / f32(max(hi - lo, 1u));
    }
    workgroupBarrier();
    if (k == 0u) { stat = spread(); }
    workgroupBarrier();
    if (k < W4) { a_[k] = (b_[k] - stat.x) * stat.y * wts[LN1G + k] + wts[LN1B + k]; }
    workgroupBarrier();
    var h = wts[AGG1B + k];
    for (var q = 0u; q < W4; q++) {
        let v = a_[q];
        let r = AGG1 + 4u * q * WIDE + k;
        h += wts[r] * v.x + wts[r + WIDE] * v.y + wts[r + 2u * WIDE] * v.z + wts[r + 3u * WIDE] * v.w;
    }
    workgroupBarrier();
    a_[k] = silu(h);
    workgroupBarrier();
    if (k < W4) {
        var o = wts[AGG2B + k] + lat[i * W4 + k];
        for (var q = 0u; q < WIDE; q++) {
            let v = a_[q];
            let r = AGG2 + 4u * q * W4 + k;
            o += wts[r] * v.x + wts[r + W4] * v.y + wts[r + 2u * W4] * v.z + wts[r + 3u * W4] * v.w;
        }
        b_[k] = o;
        lat[(P.n + i) * W4 + k] = o;
    }
    workgroupBarrier();
    if (k == 0u) { stat = spread(); }
    workgroupBarrier();
    if (k < W4) { a_[k] = (b_[k] - stat.x) * stat.y * wts[LN2G + k] + wts[LN2B + k]; }
    workgroupBarrier();
    if (k < W4) {
        var o = wts[DIR1B + k];
        for (var q = 0u; q < W4; q++) {
            let v = a_[q];
            let r = DIR1 + 4u * q * W4 + k;
            o += wts[r] * v.x + wts[r + W4] * v.y + wts[r + 2u * W4] * v.z + wts[r + 3u * W4] * v.w;
        }
        b_[k] = silu(o);
    }
    workgroupBarrier();
    if (k == 0u) {
        var d = vec4<f32>(0.0);
        for (var q = 0u; q < W4; q++) {
            let v = b_[q];
            let r = DIR2 + 4u * q;
            d += wts[r] * v.x + wts[r + 1u] * v.y + wts[r + 2u] * v.z + wts[r + 3u] * v.w;
        }
        put(D, i, d.xyz);
    }
}

const PARTS: u32 = 256u / W4;
const POOL: u32 = PARTS * W4;
var<workgroup> pool_: array<vec4<f32>, POOL>;

// The mean latent of the free particles, and the step length from it.
@compute @workgroup_size(POOL)
fn next_scale(@builtin(local_invocation_index) j: u32) {
    let k = j % W4;
    var m = vec4<f32>(0.0);
    for (var i = j / W4; i < P.n; i += PARTS) {
        if (is_free(i)) { m += lat[(P.n + i) * W4 + k]; }
    }
    pool_[j] = m;
    workgroupBarrier();
    if (j < W4) {
        for (var q = 1u; q < PARTS; q++) { m += pool_[q * W4 + k]; }
        b_[k] = m / max(s[globals() + 1u].x, 1.0);
    }
    workgroupBarrier();
    if (j < W4) {
        var h = wts[SC1B + k];
        for (var q = 0u; q < W4; q++) {
            let v = b_[q];
            let r = SC1 + 4u * q * W4 + k;
            h += wts[r] * v.x + wts[r + W4] * v.y + wts[r + 2u * W4] * v.z + wts[r + 3u * W4] * v.w;
        }
        a_[k] = silu(h);
    }
    workgroupBarrier();
    if (j == 0u) {
        var l = 0.0;
        for (var q = 0u; q < W4; q++) { l += dot(a_[q], wts[SC2 + q]); }
        let g = s[globals()];
        s[globals()].x = clamp(g.x * exp(2.0 * tanh(clamp(0.5 * l, -10.0, 10.0))), 1e-10, 0.1);
    }
}

// ── divide and truncate ──

fn room(h: f32) -> f32 { return max(min(RELAX * h, h - LEAST), 0.0); }

// Four corners' heights along `n`, the first at zero, and the gap between
// the two primitives in that direction as (upper, lower).
fn across(edges: bool, b: vec3<f32>, c: vec3<f32>, d: vec3<f32>, n: vec3<f32>) -> vec2<f32> {
    let r = vec3<f32>(dot(b, n), dot(c, n), dot(d, n));
    if (edges) { return vec2<f32>(min(0.0, r.x), max(r.y, r.z)); }
    return vec2<f32>(0.0, max(r.x, max(r.y, r.z)));
}

// Whether a move this long could reach the pair's plane, wherever that is: it
// is halfway, so the corner has half the gap to itself.
fn reaches(link: u32, long: f32) -> bool {
    return long >= room(0.499 * at_least(PAIR * (link >> 2u)));
}

// A pair's plane as one corner sees it: the way out, and the room it has, −1
// if nothing separates the pair (contact.rs, `Pair::divide`).
fn plane(link: u32) -> vec4<f32> {
    let q = PAIR * (link >> 2u);
    let k = link & 3u;
    let edges = pairs[q + 4u] != 0u;
    let a = fetch(X, pairs[q]);
    let b = fetch(X, pairs[q + 1u]) - a;
    let c = fetch(X, pairs[q + 2u]) - a;
    let d = fetch(X, pairs[q + 3u]) - a;
    let z = vec3<f32>(0.0);
    let gap = apart(weights(edges, z, b, c, d), z, b, c, d);
    let l = length(gap);
    var n = vec3<f32>(0.0);
    if (l > 1e-12) { n = gap / l; }
    var g = across(edges, b, c, d, n);
    var sq = cross(c - b, d - b);
    if (edges) { sq = cross(b, d - c); }
    let ls = length(sq);
    if (ls > 1e-12) {
        sq /= ls;
        let g1 = across(edges, b, c, d, sq);
        let g2 = across(edges, b, c, d, -sq);
        if (g1.x - g1.y > g.x - g.y) { n = sq; g = g1; }
        if (g2.x - g2.y > g.x - g.y) { n = -sq; g = g2; }
    }
    if (g.x <= g.y) { return vec4<f32>(n, -1.0); }
    let m = 0.5 * (g.x + g.y);
    var r = 0.0;
    if (k == 1u) { r = dot(b, n); }
    if (k == 2u) { r = dot(c, n); }
    if (k == 3u) { r = dot(d, n); }
    if (k == 0u || (edges && k == 1u)) { return vec4<f32>(n, room(r - m)); }
    return vec4<f32>(-n, room(m - r));
}

fn cut_colliders(x: vec3<f32>, d0: vec3<f32>, slide: bool) -> vec3<f32> {
    var d = d0;
    for (var k = 0u; k < P.obstacles; k++) {
        let c = surface(u32(P.ob[k].kind.x), P.ob[k].size, to_local(P.ob[k].b, x));
        let n = turn(P.ob[k].b, c.xyz);
        let into = -dot(d, n);
        let most = RELAX * max(c.w, 0.0);
        if (into > most) {
            if (slide) { d += n * (into - most); } else { d *= most / into; }
        }
    }
    return d;
}

fn cut(i: u32, d0: vec3<f32>) -> vec3<f32> {
    let x = fetch(X, i);
    let free = is_free(i);
    var d = d0;
    if (free) { d = cut_colliders(x, d, true); }
    if (P.self_on != 0u) {
        let head = atomicLoad(&at[P.pair_head + i]);
        for (var r = 0u; r < 2u; r++) {
            var link = head;
            while (link != NONE) {
                if (reaches(link, length(d))) {
                    let p = plane(link);
                    let into = -dot(d, p.xyz);
                    if (p.w >= 0.0 && into > p.w) { d += p.xyz * (into - p.w); }
                }
                link = atomicLoad(&at[P.pair_next + link]);
            }
        }
        var t = 1.0;
        let long = length(d);
        var link = head;
        while (link != NONE) {
            if (reaches(link, long)) {
                let p = plane(link);
                let into = -dot(d, p.xyz);
                if (p.w < 0.0) { t = 0.0; } else if (into > p.w) { t = min(t, p.w / into); }
            }
            link = atomicLoad(&at[P.pair_next + link]);
        }
        d *= t;
        // pairs that did not fit in the list were this far apart
        let query = min(s[globals()].w, bitcast<f32>(atomicLoad(&at[1])));
        let bound = 0.5 * RELAX * query;
        let a = x - fetch(ANCHOR, i);
        let e = a + d;
        if (dot(e, e) > bound * bound) {
            let mm = dot(d, d);
            let am = dot(a, d);
            let c = min(dot(a, a) - bound * bound, 0.0);
            let root = sqrt(max(am * am - mm * c, 0.0));
            d *= clamp((root - am) / max(mm, 1e-30), 0.0, 1.0) * 0.999;
        }
    }
    if (free) { d = cut_colliders(x, d, false); }
    return d;
}

@compute @workgroup_size(64)
fn cut_move(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    if (i >= P.n) { return; }
    var d = fetch(D, i) * s[globals()].x;
    if (!(dot(d, d) < 1e6)) { d = vec3<f32>(0.0); }
    if (!is_free(i)) { d = fetch(Y, i) - fetch(X, i); }
    s[sec(D, i)] = vec4<f32>(cut(i, d), dot(d, d));
}

// The first workgroup corrects the step length; the rest make the move and
// remember it, which touches nothing the first one reads.
@compute @workgroup_size(64)
fn advance(
    @builtin(workgroup_id) wg: vec3<u32>,
    @builtin(global_invocation_id) id: vec3<u32>,
    @builtin(local_invocation_index) k0: u32,
) {
    if (wg.x == 0u) {
        total_move(k0);
        return;
    }
    let i = id.x - 64u;
    if (i >= P.n) { return; }
    for (var k = HISTORY - 1u; k > 0u; k--) {
        s[sec(PG + k, i)] = s[sec(PG + k - 1u, i)];
        s[sec(PD + k, i)] = s[sec(PD + k - 1u, i)];
    }
    let d = fetch(D, i);
    put(PG, i, fetch(G, i));
    put(PD, i, select(vec3<f32>(0.0), d, is_free(i)));
    place(i, fetch(X, i) + d);
}

// ── a time step's beginning and end ──

// Gravity, and the air as each triangle's exact decay toward the wind.
@compute @workgroup_size(64)
fn forces(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    if (i >= P.n) { return; }
    var v = fetch(V, i);
    if (is_free(i)) {
        v += P.gravity.xyz * P.h;
        if (P.air.z > 0.0) {
            let last = mesh[P.corner_at + i + 1u];
            var dv = vec3<f32>(0.0);
            for (var c = mesh[P.corner_at + i]; c < last; c++) {
                let k = mesh[P.corner_at + c] >> 2u;
                let t = P.tri_at + 8u * k;
                let v0 = vec3<u32>(mesh[t], mesh[t + 1u], mesh[t + 2u]);
                let a = fetch(X, v0.x);
                let cr = cross(fetch(X, v0.y) - a, fetch(X, v0.z) - a);
                let a2 = length(cr);
                if (a2 < 1e-12) { continue; }
                let n = cr / a2;
                let area = 0.5 * a2;
                let vel = (fetch(V, v0.x) + fetch(V, v0.y) + fetch(V, v0.z)) / 3.0 + P.gravity.xyz * P.h;
                let rel = vel - mesh3(P.wind_at + 3u * k);
                let speed = length(rel);
                let vn = n * dot(rel, n);
                let vt = rel - vn;
                let fall = -P.air.xy * speed * P.h / P.density;
                dv += (vn * (exp(fall.x) - 1.0) + vt * (exp(fall.y) - 1.0))
                    * (P.density * area / 3.0 / mass(i));
            }
            v += dv;
        }
    }
    put(G, i, v);
}

@compute @workgroup_size(64)
fn begin(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    if (i >= P.n) { return; }
    let x = fetch(X, i);
    let v = fetch(G, i);
    let g = P.gravity.xyz;
    let gl2 = dot(g, g);
    var y = x + v * P.h;
    var d = v * P.h;
    if (gl2 > 0.0) {
        let a = dot(v - g * P.h - fetch(LAST, i), g) / (P.h * gl2);
        d -= g * (P.h * P.h * (1.0 - clamp(a, 0.0, 1.0)));
    }
    if (is_free(i)) {
        put(LAST, i, v - g * P.h);
    } else {
        put(LAST, i, v);
        let h = P.hold_at + 8u * i;
        y = mix(mesh3(h), mesh3(h + 4u), P.t);
        d = y - x;
    }
    put(Y, i, y);
    put(X0, i, x);
    put(D, i, d);
    atomicMax(&at[4], bitcast<u32>(length(d)));
}

@compute @workgroup_size(1)
fn choose_query() {
    let far = bitcast<f32>(atomicLoad(&at[4]));
    let base = 3.5 * P.contact_r;
    s[globals()].x = 0.0;
    s[globals()].w = clamp(2.6 * far + 2.0 * P.contact_r, base, max(P.spacing, base));
    atomicStore(&at[4], 0u);
}

@compute @workgroup_size(64)
fn cut_start(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    if (i >= P.n) { return; }
    put(D, i, cut(i, fetch(D, i)));
}

@compute @workgroup_size(64)
fn start(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    if (i >= P.n) { return; }
    place(i, fetch(X, i) + fetch(D, i));
}

@compute @workgroup_size(64)
fn finish(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    if (i >= P.n) { return; }
    put(V, i, (fetch(X, i) - fetch(X0, i)) / P.h);
}

// ── gathering pairs ──
//
// at: [0] pairs · [1] nearest pair that did not fit · [2] triangles' reach ·
// [3] longest edge · [4] farthest move, then the lists the parameters name

@compute @workgroup_size(64)
fn clear(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x + 64u * 65535u * id.y;
    if (i == 0u || i == 2u || i == 3u) { atomicStore(&at[i], 0u); }
    if (i == 1u) { atomicStore(&at[1], 0x7f000000u); }
    if (i >= P.tri_head && i < P.pair_next) { atomicStore(&at[i], NONE); }
    if (i < P.n) {
        let x = fetch(X, i);
        put(ANCHOR, i, x);
        put(X, i, x);
    }
}

fn tri_verts(t: u32) -> vec3<u32> {
    let k = P.tri_at + 8u * t;
    return vec3<u32>(mesh[k], mesh[k + 1u], mesh[k + 2u]);
}
fn tri_centre(t: u32) -> vec3<f32> {
    let v = tri_verts(t);
    return (fetch(ANCHOR, v.x) + fetch(ANCHOR, v.y) + fetch(ANCHOR, v.z)) / 3.0;
}
fn edge_verts(e: u32) -> vec2<u32> { return vec2<u32>(mesh[P.edge_at + 2u * e], mesh[P.edge_at + 2u * e + 1u]); }
fn edge_centre(e: u32) -> vec3<f32> {
    let v = edge_verts(e);
    return (fetch(ANCHOR, v.x) + fetch(ANCHOR, v.y)) * 0.5;
}
fn tri_cell() -> f32 { return 1.0 / (1.001 * (bitcast<f32>(atomicLoad(&at[2])) + s[globals()].w)); }
fn edge_cell() -> f32 { return 1.0 / (1.001 * (bitcast<f32>(atomicLoad(&at[3])) + s[globals()].w)); }
fn cell_of(p: vec3<f32>, inv: f32) -> vec3<i32> { return vec3<i32>(floor(p * inv)); }
fn hash(c: vec3<i32>) -> u32 { return bitcast<u32>((c.x * 73856093) ^ (c.y * 19349663) ^ (c.z * 83492791)); }

@compute @workgroup_size(64)
fn measure(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x < P.tris) {
        let v = tri_verts(id.x);
        let c = tri_centre(id.x);
        let r = max(distance(fetch(ANCHOR, v.x), c), max(distance(fetch(ANCHOR, v.y), c), distance(fetch(ANCHOR, v.z), c)));
        atomicMax(&at[2], bitcast<u32>(r));
    }
    if (id.x < P.edges) {
        let v = edge_verts(id.x);
        atomicMax(&at[3], bitcast<u32>(distance(fetch(ANCHOR, v.x), fetch(ANCHOR, v.y))));
    }
}

@compute @workgroup_size(64)
fn insert(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x < P.tris) {
        let c = cell_of(tri_centre(id.x), tri_cell());
        let old = atomicExchange(&at[P.tri_head + (hash(c) & P.tri_mask)], id.x);
        atomicStore(&at[P.tri_next + id.x], old);
    }
    if (id.x < P.edges) {
        let c = cell_of(edge_centre(id.x), edge_cell());
        let old = atomicExchange(&at[P.edge_head + (hash(c) & P.edge_mask)], id.x);
        atomicStore(&at[P.edge_next + id.x], old);
    }
}

fn rest(i: u32) -> vec3<f32> { return mesh3(P.rest_at + 3u * i); }

fn offer(v: vec4<u32>, edges: bool) {
    let a = fetch(ANCHOR, v.x);
    let b = fetch(ANCHOR, v.y);
    let c = fetch(ANCHOR, v.z);
    let d = fetch(ANCHOR, v.w);
    let dist = length(apart(weights(edges, a, b, c, d), a, b, c, d));
    if (dist >= s[globals()].w) { return; }
    let k = atomicAdd(&at[0], 1u);
    if (k >= P.pair_cap) {
        atomicMin(&at[1], bitcast<u32>(dist));
        return;
    }
    let ra = rest(v.x);
    let rb = rest(v.y);
    let rc = rest(v.z);
    let rd = rest(v.w);
    let flat = length(apart(weights(edges, ra, rb, rc, rd), ra, rb, rc, rd));
    let q = PAIR * k;
    pairs[q + 4u] = select(0u, 1u, edges);
    pairs[q + 5u] = bitcast<u32>(min(P.contact_r, 0.5 * flat));
    pairs[q + 6u] = bitcast<u32>(dist);
    for (var j = 0u; j < 4u; j++) {
        pairs[q + j] = v[j];
        let old = atomicExchange(&at[P.pair_head + v[j]], 4u * k + j);
        atomicStore(&at[P.pair_next + 4u * k + j], old);
    }
}

@compute @workgroup_size(64)
fn pair_triangles(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= P.verts) { return; }
    let i = mesh[P.vert_at + id.x];
    let inv = tri_cell();
    let c = cell_of(fetch(ANCHOR, i), inv);
    for (var k = 0; k < 27; k++) {
        let q = c + vec3<i32>(k % 3, (k / 3) % 3, k / 9) - 1;
        var t = atomicLoad(&at[P.tri_head + (hash(q) & P.tri_mask)]);
        while (t != NONE) {
            let v = tri_verts(t);
            if (all(v != vec3<u32>(i)) && all(cell_of(tri_centre(t), inv) == q)) {
                offer(vec4<u32>(i, v), false);
            }
            t = atomicLoad(&at[P.tri_next + t]);
        }
    }
}

@compute @workgroup_size(64)
fn pair_edges(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= P.edges) { return; }
    let a = edge_verts(id.x);
    let inv = edge_cell();
    let c = cell_of(edge_centre(id.x), inv);
    for (var k = 0; k < 27; k++) {
        let q = c + vec3<i32>(k % 3, (k / 3) % 3, k / 9) - 1;
        var t = atomicLoad(&at[P.edge_head + (hash(q) & P.edge_mask)]);
        while (t != NONE) {
            if (t > id.x) {
                let b = edge_verts(t);
                if (all(a != b) && all(a != b.yx) && all(cell_of(edge_centre(t), inv) == q)) {
                    offer(vec4<u32>(a, b), true);
                }
            }
            t = atomicLoad(&at[P.edge_next + t]);
        }
    }
}
