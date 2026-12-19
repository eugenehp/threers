//! Writing `vfx_spawn`: the init modules of one effect as WGSL.
//!
//! Line for line the body of [`spawn_particle`](crate::spawn_particle), with
//! each module's fields written in as literals.

use super::lit::{f, v3, v4};
use crate::effect::{Effect, Init, Shape, Velocity};
use crate::step::{frame, CHANNELS_PER_MODULE, X, Y, Z};
use std::fmt::Write;

pub(crate) fn write_spawn(out: &mut String, effect: &Effect) {
    out.push_str(
        "
fn vfx_spawn(seed: u32, spawner: u32, index: u32) -> VfxParticle {
    let key = vfx_key(seed, spawner, index);
    var p: VfxParticle;
    p.lifetime = 1.0;
    p.base_color = vec4<f32>(1.0, 1.0, 1.0, 1.0);
    p.base_size = 1.0;
    p.index = index;
    p.tag = spawner + 1u;
",
    );
    for (i, module) in effect.init.iter().enumerate() {
        // The module's k-th random number.
        let u = |k: u32| {
            format!(
                "vfx_rand(key, {}u)",
                (i as u32).wrapping_mul(CHANNELS_PER_MODULE).wrapping_add(k)
            )
        };
        let line = match *module {
            Init::Position(shape) => {
                let value = match shape {
                    Shape::Point(at) => v3(at),
                    Shape::Sphere {
                        center,
                        radius,
                        inner_radius,
                    } => format!(
                        "{} + vfx_cap({}, {}, {}, -1.0, {}, {}) * vfx_shell_radius({}, {}, {})",
                        v3(center),
                        v3(X),
                        v3(Y),
                        v3(Z),
                        u(0),
                        u(1),
                        f(inner_radius),
                        f(radius),
                        u(2)
                    ),
                    Shape::Box(b) => format!(
                        "vfx_in_box({}, {}, {}, {}, {})",
                        v3(b.min),
                        v3(b.max),
                        u(0),
                        u(1),
                        u(2)
                    ),
                    Shape::Cone {
                        apex,
                        axis,
                        angle,
                        near,
                        far,
                    } => {
                        let (t, b, n) = frame(axis);
                        format!(
                            "{} + vfx_cap({}, {}, {}, {}, {}, {}) * vfx_shell_radius({}, {}, {})",
                            v3(apex),
                            v3(t),
                            v3(b),
                            v3(n),
                            f(angle.cos()),
                            u(0),
                            u(1),
                            f(near),
                            f(far),
                            u(2)
                        )
                    }
                    Shape::Disc {
                        center,
                        normal,
                        radius,
                        inner_radius,
                    } => {
                        let (t, b, _) = frame(normal);
                        format!(
                            "vfx_in_disc({}, {}, {}, {}, {}, {}, {})",
                            v3(center),
                            v3(t),
                            v3(b),
                            f(inner_radius),
                            f(radius),
                            u(0),
                            u(1)
                        )
                    }
                    // Differences of fields are taken here and written as one
                    // literal: as subtractions in the shader they would be
                    // constant expressions, which WGSL refuses if they overflow.
                    Shape::Line { start, end } => {
                        format!("{} + {} * {}", v3(start), v3(end - start), u(0))
                    }
                };
                format!("p.position = {value};")
            }
            Init::Velocity(velocity) => {
                let value = match velocity {
                    Velocity::Box { min, max } => {
                        format!(
                            "vfx_in_box({}, {}, {}, {}, {})",
                            v3(min),
                            v3(max),
                            u(0),
                            u(1),
                            u(2)
                        )
                    }
                    Velocity::Cone {
                        axis,
                        angle,
                        speed_min,
                        speed_max,
                    } => {
                        let (t, b, n) = frame(axis);
                        format!(
                            "vfx_cap({}, {}, {}, {}, {}, {}) * vfx_mix({}, {}, {})",
                            v3(t),
                            v3(b),
                            v3(n),
                            f(angle.cos()),
                            u(0),
                            u(1),
                            f(speed_min),
                            f(speed_max),
                            u(2)
                        )
                    }
                    Velocity::Radial {
                        origin,
                        speed_min,
                        speed_max,
                    } => format!(
                        "vfx_unit(p.position - {}) * vfx_mix({}, {}, {})",
                        v3(origin),
                        f(speed_min),
                        f(speed_max),
                        u(0)
                    ),
                };
                format!("p.velocity = p.velocity + {value};")
            }
            Init::Lifetime { min, max } => {
                format!("p.lifetime = vfx_mix({}, {}, {});", f(min), f(max), u(0))
            }
            Init::Color { min, max } => {
                let span: [f32; 4] = std::array::from_fn(|k| max[k] - min[k]);
                format!("p.base_color = {} + {} * {};", v4(min), v4(span), u(0))
            }
            Init::Size { min, max } => {
                format!("p.base_size = vfx_mix({}, {}, {});", f(min), f(max), u(0))
            }
        };
        // Writing to a String cannot fail.
        let _ = writeln!(out, "    {line}");
    }
    out.push_str(
        "    p.color = p.base_color;
    p.size = p.base_size;
    return p;
}
",
    );
}
