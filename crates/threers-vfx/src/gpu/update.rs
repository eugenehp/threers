//! Writing `vfx_update`: the update modules of one effect as WGSL.
//!
//! Line for line the body of [`update_particle`](crate::update_particle),
//! with each module's fields written in as literals and each curve unrolled
//! into a function of its own.

use super::lit::{f, v3, v4};
use crate::collide::Response;
use crate::curve::{Curve, Gradient};
use crate::effect::{Collider, Effect, Falloff, Update, Volume};
use crate::kernel::{unit, OCTAVE_SHIFT};
use crate::step::{colliders, response, unit_plane, BREACH_TOLERANCE};
use std::fmt::Write;
use threers_math::Vector3;

/// Writes the curve and gradient functions and then `vfx_update`.
pub(crate) fn write_update(out: &mut String, effect: &Effect) {
    for (i, module) in effect.update.iter().enumerate() {
        match module {
            Update::ColorOverLife(g) => write_gradient(out, i, g),
            Update::SizeOverLife(c) => write_curve(out, i, c),
            _ => {}
        }
    }
    if colliders(effect).count() >= 2 {
        write_breach(out, effect);
    }
    out.push_str(
        "
fn vfx_update(p_in: VfxParticle, dt: f32, time: f32) -> VfxParticle {
    var p = p_in;
    let age = p.age + dt;
    p.age = age;
    if age >= p.lifetime {
        p.tag = 0u;
        return p;
    }
    let x0 = p.position;
    let v0 = p.velocity;
    var acc = vec3<f32>(0.0, 0.0, 0.0);
    var drag = 0.0;
",
    );
    for (i, module) in effect.update.iter().enumerate() {
        write_force(out, i, module);
    }
    out.push_str(
        "    var z = drag * dt;
    if !(z < VFX_DRAG_LIMIT) {
        z = VFX_DRAG_LIMIT;
    }
    let decay = exp(-z);
    let f1 = dt * vfx_phi1(z);
    let f2 = dt * dt * vfx_phi2(z);
    p.position = x0 + v0 * f1 + acc * f2;
    p.velocity = v0 * decay + acc * f1;
",
    );
    // Writing to a String cannot fail, here and below.
    for module in &effect.update {
        if let Update::Collide(c) = module {
            let r = response_args(&response(c));
            let call = match c.collider {
                Collider::Plane(plane) => {
                    let (n, d) = unit_plane(&plane);
                    format!("vfx_collide_plane(p, {}, {}, {r})", v3(n), f(d))
                }
                Collider::Sphere {
                    sphere,
                    inside: false,
                } => {
                    format!(
                        "vfx_collide_sphere(p, x0, {}, {}, {r})",
                        v3(sphere.center),
                        f(sphere.radius)
                    )
                }
                Collider::Sphere {
                    sphere,
                    inside: true,
                } => {
                    format!(
                        "vfx_contain_sphere(p, {}, {}, {r})",
                        v3(sphere.center),
                        f(sphere.radius)
                    )
                }
            };
            let _ = writeln!(out, "    p = {call};");
        }
    }
    if colliders(effect).count() >= 2 {
        // See update_particle: with several colliders one's answer can
        // breach another, and then the step's start is the better place.
        let _ = writeln!(
            out,
            "    let breach = vfx_breach(p.position, p.size);
    if breach > {} * (1.0 + length(p.position)) && vfx_breach(x0, p.size) < breach {{
        p.position = x0;
    }}",
            f(BREACH_TOLERANCE)
        );
    }
    for module in &effect.update {
        if let Update::Kill { volume, invert } = module {
            let inside = inside(volume);
            let not = if *invert { "!" } else { "" };
            let _ = writeln!(
                out,
                "    if {not}({inside}) {{\n        p.tag = 0u;\n    }}"
            );
        }
    }
    out.push_str("    let life = clamp(age / p.lifetime, 0.0, 1.0);\n");
    for (i, module) in effect.update.iter().enumerate() {
        match module {
            Update::ColorOverLife(_) => {
                let _ = writeln!(out, "    p.color = p.base_color * vfx_gradient_{i}(life);");
            }
            Update::SizeOverLife(_) => {
                let _ = writeln!(out, "    p.size = p.base_size * vfx_curve_{i}(life);");
            }
            _ => {}
        }
    }
    out.push_str("    return p;\n}\n");
}

/// `vfx_breach`: the `breach` of `step.rs` for every collider of the
/// effect, the largest kept. Only written for effects with two or more.
fn write_breach(out: &mut String, effect: &Effect) {
    out.push_str("\nfn vfx_breach(x: vec3<f32>, size: f32) -> f32 {\n");
    for (k, c) in colliders(effect).enumerate() {
        let r = format!("size * {}", f(c.radius_scale));
        let depth = match c.collider {
            Collider::Plane(plane) => {
                let (n, d) = unit_plane(&plane);
                format!("{r} - (dot({}, x) + {})", v3(n), f(d))
            }
            Collider::Sphere {
                sphere,
                inside: false,
            } => format!(
                "({} + {r}) - length(x - {})",
                f(sphere.radius),
                v3(sphere.center)
            ),
            Collider::Sphere {
                sphere,
                inside: true,
            } => format!(
                "length(x - {}) - max({} - {r}, 0.0)",
                v3(sphere.center),
                f(sphere.radius)
            ),
        };
        let _ = if k == 0 {
            writeln!(out, "    var worst = {depth};")
        } else {
            writeln!(out, "    worst = max(worst, {depth});")
        };
    }
    out.push_str("    return worst;\n}\n");
}

/// The force and drag modules, each adding to `acc` or `drag`.
fn write_force(out: &mut String, i: usize, module: &Update) {
    let line = match *module {
        Update::Gravity(g) => format!("acc = acc + {};", v3(g)),
        Update::Drag { linear, quadratic } => format!(
            "drag = drag + ({} + {} * length(v0));",
            f(linear),
            f(quadratic)
        ),
        Update::Turbulence {
            strength,
            frequency,
            octaves,
            scroll,
        } => {
            // The same running scale and gain as kernel::turbulence, so the
            // literals are the numbers its loop computes.
            let mut text = format!(
                "let q{i} = (x0 + {} * time) * {};\n    var turbulence{i} = vec3<f32>(0.0, 0.0, 0.0);\n",
                v3(scroll),
                f(frequency)
            );
            let (mut scale, mut gain) = (1.0f32, strength);
            for octave in 0..octaves {
                let shift = OCTAVE_SHIFT * octave as f32;
                let _ = writeln!(
                    text,
                    "    turbulence{i} = turbulence{i} + vfx_curl(q{i} * {} + {}) * {};",
                    f(scale),
                    v3(Vector3::new(shift, shift, shift)),
                    f(gain)
                );
                scale *= 2.0;
                gain *= 0.5;
            }
            let _ = write!(text, "    acc = acc + turbulence{i};");
            text
        }
        Update::Vortex {
            center,
            axis,
            strength,
            pull,
        } => {
            format!(
                "acc = acc + vfx_vortex(x0, {}, {}, {}, {});",
                v3(center),
                v3(unit(axis)),
                f(strength),
                f(pull)
            )
        }
        Update::Attractor {
            position,
            strength,
            falloff,
            softening,
        } => {
            let name = match falloff {
                Falloff::Constant => "vfx_attract_constant",
                Falloff::InverseSquare => "vfx_attract_inverse_square",
            };
            format!(
                "acc = acc + {name}(x0, {}, {}, {});",
                v3(position),
                f(strength),
                f(softening * softening)
            )
        }
        _ => return,
    };
    let _ = writeln!(out, "    {line}");
}

fn response_args(r: &Response) -> String {
    format!(
        "{}, {}, {}, {}",
        f(r.restitution),
        f(r.friction),
        f(r.radius_scale),
        r.kill
    )
}

/// A boolean expression: is `p.position` in the volume.
fn inside(volume: &Volume) -> String {
    match volume {
        Volume::Box(b) => {
            let axis = |name: &str, lo: f32, hi: f32| {
                format!(
                    "p.position.{name} >= {} && p.position.{name} <= {}",
                    f(lo),
                    f(hi)
                )
            };
            format!(
                "{} && {} && {}",
                axis("x", b.min.x, b.max.x),
                axis("y", b.min.y, b.max.y),
                axis("z", b.min.z, b.max.z)
            )
        }
        Volume::Sphere(s) => {
            let d = format!("(p.position - {})", v3(s.center));
            format!("dot({d}, {d}) <= {}", f(s.radius * s.radius))
        }
        Volume::HalfSpace(plane) => {
            let (n, c) = unit_plane(plane);
            format!("dot({}, p.position) + {} < 0.0", v3(n), f(c))
        }
    }
}

/// [`Curve::sample`] unrolled: one early return per key.
fn write_curve(out: &mut String, i: usize, curve: &Curve) {
    let keys: Vec<(f32, [f32; 4])> = curve
        .keys
        .iter()
        .map(|&(t, v)| (t, [v, 0.0, 0.0, 0.0]))
        .collect();
    write_keys(out, &format!("vfx_curve_{i}"), "f32", "1.0", &keys, &|v| {
        f(v[0])
    });
}

/// [`Gradient::sample`] unrolled.
fn write_gradient(out: &mut String, i: usize, gradient: &Gradient) {
    write_keys(
        out,
        &format!("vfx_gradient_{i}"),
        "vec4<f32>",
        "vec4<f32>(1.0, 1.0, 1.0, 1.0)",
        &gradient.keys,
        &v4,
    );
}

/// The differences between neighbouring keys are taken here, in `f32` as
/// the CPU takes them, and written as single literals: left as
/// subtractions in the shader they would be constant expressions, which
/// WGSL evaluates at compile time and refuses when they overflow.
fn write_keys(
    out: &mut String,
    name: &str,
    ty: &str,
    empty: &str,
    keys: &[(f32, [f32; 4])],
    value: &dyn Fn([f32; 4]) -> String,
) {
    let _ = writeln!(out, "\nfn {name}(t: f32) -> {ty} {{");
    let (Some(&(first_t, first_v)), Some(&(_, last_v))) = (keys.first(), keys.last()) else {
        let _ = writeln!(out, "    return {empty};\n}}");
        return;
    };
    let _ = writeln!(
        out,
        "    if t <= {} {{\n        return {};\n    }}",
        f(first_t),
        value(first_v)
    );
    for w in keys.windows(2) {
        let ((ta, va), (tb, vb)) = (w[0], w[1]);
        // Two keys at one time are a step: no t lies strictly between them,
        // and writing the segment out would divide by zero.
        if tb <= ta {
            continue;
        }
        let rise: [f32; 4] = std::array::from_fn(|k| vb[k] - va[k]);
        let _ = writeln!(
            out,
            "    if t < {} {{\n        return {} + {} * ((t - {}) / {});\n    }}",
            f(tb),
            value(va),
            value(rise),
            f(ta),
            f(tb - ta)
        );
    }
    let _ = writeln!(out, "    return {};\n}}", value(last_v));
}
