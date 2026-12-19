//! The WGSL that does not depend on the effect: the particle's layout, the
//! hash, the integrator's helpers, the shapes, the collisions and the noise.
//!
//! Each function is the WGSL copy of the Rust function of the same name
//! without its `vfx_` prefix — [`hash`](crate::hash), [`kernel`](crate::kernel),
//! [`shapes`](crate::shapes), [`collide`](crate::collide),
//! [`noise`](crate::noise) — with the operations in the same order, so that
//! the two agree to the last few bits. `tests/equivalence.rs` runs this text
//! against those functions; edit both or neither.

/// The particle as the storage buffer holds it. 80 bytes: the two `vec3`s
/// each take a scalar into their padding, so nothing is wasted.
pub(crate) const PARTICLE: &str = "\
struct VfxParticle {
    position: vec3<f32>,
    age: f32,
    velocity: vec3<f32>,
    lifetime: f32,
    color: vec4<f32>,
    base_color: vec4<f32>,
    size: f32,
    base_size: f32,
    index: u32,
    tag: u32,
}
";

pub(crate) const CORE: &str = "
fn vfx_pcg(x: u32) -> u32 {
    let state = x * 747796405u + 2891336453u;
    let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
    return (word >> 22u) ^ word;
}

fn vfx_key(seed: u32, spawner: u32, index: u32) -> u32 {
    return vfx_pcg(index ^ vfx_pcg(spawner + vfx_pcg(seed)));
}

fn vfx_rand(key: u32, channel: u32) -> f32 {
    return f32(vfx_pcg(key ^ (channel * 0x9E3779B9u)) >> 8u) * (1.0 / 16777216.0);
}

fn vfx_phi1(z: f32) -> f32 {
    if z < 0.5 {
        return 1.0 - z * (1.0 / 2.0) * (1.0 - z * (1.0 / 3.0) * (1.0 - z * (1.0 / 4.0) * (1.0 - z * (1.0 / 5.0) * (1.0 - z * (1.0 / 6.0) * (1.0 - z * (1.0 / 7.0) * (1.0 - z * (1.0 / 8.0)))))));
    }
    return (1.0 - exp(-z)) / z;
}

fn vfx_phi2(z: f32) -> f32 {
    if z < 0.5 {
        return (1.0 / 2.0) * (1.0 - z * (1.0 / 3.0) * (1.0 - z * (1.0 / 4.0) * (1.0 - z * (1.0 / 5.0) * (1.0 - z * (1.0 / 6.0) * (1.0 - z * (1.0 / 7.0) * (1.0 - z * (1.0 / 8.0) * (1.0 - z * (1.0 / 9.0))))))));
    }
    return (z - 1.0 + exp(-z)) / (z * z);
}

fn vfx_unit(v: vec3<f32>) -> vec3<f32> {
    let len = length(v);
    if len > 1e-12 {
        return vec3<f32>(v.x / len, v.y / len, v.z / len);
    }
    return vec3<f32>(0.0, 0.0, 0.0);
}

fn vfx_mix(lo: f32, hi: f32, u: f32) -> f32 {
    return lo + (hi - lo) * u;
}

fn vfx_cap(t: vec3<f32>, b: vec3<f32>, n: vec3<f32>, cos_angle: f32, u0: f32, u1: f32) -> vec3<f32> {
    let cos_theta = 1.0 - u0 * (1.0 - cos_angle);
    let sin_theta = sqrt(max(1.0 - cos_theta * cos_theta, 0.0));
    let phi = VFX_TAU * u1;
    return t * (sin_theta * cos(phi)) + b * (sin_theta * sin(phi)) + n * cos_theta;
}

fn vfx_shell_radius(inner: f32, outer: f32, u: f32) -> f32 {
    let i3 = inner * inner * inner;
    let o3 = outer * outer * outer;
    return pow(i3 + (o3 - i3) * u, 1.0 / 3.0);
}

fn vfx_ring_radius(inner: f32, outer: f32, u: f32) -> f32 {
    let i2 = inner * inner;
    let o2 = outer * outer;
    return sqrt(i2 + (o2 - i2) * u);
}

fn vfx_in_box(lo: vec3<f32>, hi: vec3<f32>, u0: f32, u1: f32, u2: f32) -> vec3<f32> {
    return vec3<f32>(lo.x + (hi.x - lo.x) * u0, lo.y + (hi.y - lo.y) * u1, lo.z + (hi.z - lo.z) * u2);
}

fn vfx_in_disc(center: vec3<f32>, t: vec3<f32>, b: vec3<f32>, inner: f32, outer: f32, u0: f32, u1: f32) -> vec3<f32> {
    let r = vfx_ring_radius(inner, outer, u0);
    let phi = VFX_TAU * u1;
    return center + t * (r * cos(phi)) + b * (r * sin(phi));
}

fn vfx_vortex(x: vec3<f32>, center: vec3<f32>, axis: vec3<f32>, strength: f32, pull: f32) -> vec3<f32> {
    let r = x - center;
    let radial = r - axis * dot(axis, r);
    return cross(axis, radial) * strength - radial * pull;
}

fn vfx_attract_constant(x: vec3<f32>, position: vec3<f32>, strength: f32, soft2: f32) -> vec3<f32> {
    let d = position - x;
    let r2 = max(dot(d, d) + soft2, 1e-12);
    return d * (strength / sqrt(r2));
}

fn vfx_attract_inverse_square(x: vec3<f32>, position: vec3<f32>, strength: f32, soft2: f32) -> vec3<f32> {
    let d = position - x;
    let r2 = max(dot(d, d) + soft2, 1e-12);
    return d * (strength / (r2 * sqrt(r2)));
}

fn vfx_bounce(v: vec3<f32>, n: vec3<f32>, restitution: f32, friction: f32) -> vec3<f32> {
    let vn = dot(v, n);
    if vn >= 0.0 {
        return v;
    }
    let tangent = v - n * vn;
    return tangent * (1.0 - friction) - n * (vn * restitution);
}

fn vfx_collide_plane(p_in: VfxParticle, n: vec3<f32>, c: f32, restitution: f32, friction: f32, radius_scale: f32, kill: bool) -> VfxParticle {
    var p = p_in;
    let d = dot(n, p.position) + c - p.size * radius_scale;
    if d < 0.0 {
        p.position = p.position - n * d;
        p.velocity = vfx_bounce(p.velocity, n, restitution, friction);
        if kill {
            p.tag = 0u;
        }
    }
    return p;
}

fn vfx_collide_sphere(p_in: VfxParticle, x0: vec3<f32>, center: vec3<f32>, radius: f32, restitution: f32, friction: f32, radius_scale: f32, kill: bool) -> VfxParticle {
    var p = p_in;
    let reach = radius + p.size * radius_scale;
    let d = p.position - x0;
    let m = x0 - center;
    let a = max(dot(d, d), 1e-20);
    let b = dot(m, d);
    let nearest = m + d * clamp(-b / a, 0.0, 1.0);
    if dot(nearest, nearest) < reach * reach {
        let c = dot(m, m) - reach * reach;
        var t = 0.0;
        if c > 0.0 {
            t = clamp((-b - sqrt(max(b * b - a * c, 0.0))) / a, 0.0, 1.0);
        }
        var n = vfx_unit(m + d * t);
        if dot(n, n) == 0.0 {
            n = vec3<f32>(0.0, 1.0, 0.0);
        }
        p.position = center + n * reach;
        p.velocity = vfx_bounce(p.velocity, n, restitution, friction);
        if kill {
            p.tag = 0u;
        }
    }
    return p;
}

fn vfx_contain_sphere(p_in: VfxParticle, center: vec3<f32>, radius: f32, restitution: f32, friction: f32, radius_scale: f32, kill: bool) -> VfxParticle {
    var p = p_in;
    let reach = max(radius - p.size * radius_scale, 0.0);
    let m = p.position - center;
    if dot(m, m) > reach * reach {
        let n = vfx_unit(m);
        p.position = center + n * reach;
        p.velocity = vfx_bounce(p.velocity, -n, restitution, friction);
        if kill {
            p.tag = 0u;
        }
    }
    return p;
}
";

/// Curl noise, only included for effects with turbulence: it is the bulk of
/// the shader and of its cost.
pub(crate) const NOISE: &str = "
fn vfx_lattice(ix: i32, iy: i32, iz: i32, salt: u32) -> f32 {
    let h = vfx_pcg(bitcast<u32>(ix) + vfx_pcg(bitcast<u32>(iy) + vfx_pcg(bitcast<u32>(iz) + salt)));
    return f32(h >> 8u) * (1.0 / 8388608.0) - 1.0;
}

fn vfx_fade(t: f32) -> f32 {
    return t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
}

fn vfx_dfade(t: f32) -> f32 {
    return 30.0 * t * t * (t * (t - 2.0) + 1.0);
}

fn vfx_noise(p: vec3<f32>, salt: u32) -> vec4<f32> {
    let fx = floor(p.x);
    let fy = floor(p.y);
    let fz = floor(p.z);
    let ix = i32(fx);
    let iy = i32(fy);
    let iz = i32(fz);
    let ux = vfx_fade(p.x - fx);
    let uy = vfx_fade(p.y - fy);
    let uz = vfx_fade(p.z - fz);
    let dx = vfx_dfade(p.x - fx);
    let dy = vfx_dfade(p.y - fy);
    let dz = vfx_dfade(p.z - fz);

    let c000 = vfx_lattice(ix, iy, iz, salt);
    let c100 = vfx_lattice(ix + 1, iy, iz, salt);
    let c010 = vfx_lattice(ix, iy + 1, iz, salt);
    let c110 = vfx_lattice(ix + 1, iy + 1, iz, salt);
    let c001 = vfx_lattice(ix, iy, iz + 1, salt);
    let c101 = vfx_lattice(ix + 1, iy, iz + 1, salt);
    let c011 = vfx_lattice(ix, iy + 1, iz + 1, salt);
    let c111 = vfx_lattice(ix + 1, iy + 1, iz + 1, salt);

    let k1 = c100 - c000;
    let k2 = c010 - c000;
    let k3 = c001 - c000;
    let k4 = c000 - c100 - c010 + c110;
    let k5 = c000 - c010 - c001 + c011;
    let k6 = c000 - c100 - c001 + c101;
    let k7 = c100 - c000 + c010 - c110 + c001 - c101 - c011 + c111;

    let value = c000 + k1 * ux + k2 * uy + k3 * uz + k4 * ux * uy + k5 * uy * uz + k6 * uz * ux + k7 * ux * uy * uz;
    return vec4<f32>(
        dx * (k1 + k4 * uy + k6 * uz + k7 * uy * uz),
        dy * (k2 + k5 * uz + k4 * ux + k7 * uz * ux),
        dz * (k3 + k6 * ux + k5 * uy + k7 * ux * uy),
        value,
    );
}

fn vfx_curl(p: vec3<f32>) -> vec3<f32> {
    let a = vfx_noise(p, 0x1F83D9ABu);
    let b = vfx_noise(p, 0x5BE0CD19u);
    let c = vfx_noise(p, 0x9B05688Cu);
    return vec3<f32>(c.y - b.z, a.z - c.x, b.x - a.y);
}
";

/// The buffers, and the entry point that ties a slot to its particle's fate.
/// `VFX_SPAWNERS` and `VFX_CAPACITY` are constants the generator declares.
pub(crate) const MAIN: &str = "
struct VfxBatch {
    first: u32,
    count: u32,
    group: u32,
    pad0: u32,
    age0: f32,
    age_step: f32,
    pad1: f32,
    pad2: f32,
}

struct VfxParams {
    dt: f32,
    time: f32,
    seed: u32,
    spawn_total: u32,
    batches: array<VfxBatch, VFX_SPAWNERS>,
}

struct VfxCounters {
    spawned: atomic<u32>,
    alive: atomic<u32>,
}

@group(0) @binding(0) var<uniform> vfx_params: VfxParams;
@group(0) @binding(1) var<storage, read_write> vfx_particles: array<VfxParticle>;
@group(0) @binding(2) var<storage, read_write> vfx_counters: VfxCounters;

fn vfx_batch_age(b: VfxBatch, i: u32) -> f32 {
    return max(b.age0 + f32(i / b.group) * b.age_step, 0.0);
}

@compute @workgroup_size(VFX_WORKGROUP)
fn vfx_main(@builtin(global_invocation_id) id: vec3<u32>) {
    let slot = id.x;
    if slot >= min(arrayLength(&vfx_particles), VFX_CAPACITY) {
        return;
    }
    var p = vfx_particles[slot];
    if p.tag != 0u {
        p = vfx_update(p, vfx_params.dt, vfx_params.time);
    } else if vfx_params.spawn_total != 0u {
        // An empty slot draws a ticket; the first spawn_total tickets are
        // this frame's births, in the order the batches list them.
        let ticket = atomicAdd(&vfx_counters.spawned, 1u);
        if ticket < vfx_params.spawn_total {
            var rest = ticket;
            for (var k = 0u; k < VFX_SPAWNERS; k++) {
                let b = vfx_params.batches[k];
                if rest < b.count {
                    let age = vfx_batch_age(b, rest);
                    p = vfx_spawn(vfx_params.seed, k, b.first + rest);
                    p = vfx_update(p, age, vfx_params.time + vfx_params.dt - age);
                    break;
                }
                rest -= b.count;
            }
        }
    }
    if p.tag != 0u {
        let counted = atomicAdd(&vfx_counters.alive, 1u);
    }
    vfx_particles[slot] = p;
}
";
