//! Refusing an effect that cannot be simulated, with the module and field at
//! fault named.
//!
//! Both back ends validate first and then trust: the CPU simulation never
//! divides by a zero axis and the WGSL generator never has to write a NaN.

use crate::effect::*;
use crate::error::{EffectError, Problem, Stage};
use threers_math::{Box3, Plane, Sphere, Vector3};

/// One module's checks: remembers where it is so each check only names the
/// field.
struct Checker {
    stage: Stage,
    index: usize,
}

type Check = Result<(), EffectError>;

impl Checker {
    fn fail(&self, field: &'static str, problem: Problem) -> Check {
        Err(EffectError::Field {
            stage: self.stage,
            index: self.index,
            field,
            problem,
        })
    }

    fn finite(&self, field: &'static str, v: f32) -> Check {
        if v.is_finite() {
            Ok(())
        } else {
            self.fail(field, Problem::NonFinite)
        }
    }

    fn non_negative(&self, field: &'static str, v: f32) -> Check {
        self.finite(field, v)?;
        if v < 0.0 {
            self.fail(field, Problem::Negative)
        } else {
            Ok(())
        }
    }

    fn unit_interval(&self, field: &'static str, v: f32) -> Check {
        self.non_negative(field, v)?;
        if v > 1.0 {
            self.fail(field, Problem::OutOfRange)
        } else {
            Ok(())
        }
    }

    fn vector(&self, field: &'static str, v: Vector3) -> Check {
        self.finite(field, v.x)?;
        self.finite(field, v.y)?;
        self.finite(field, v.z)
    }

    /// A direction: finite and long enough to normalise.
    fn axis(&self, field: &'static str, v: Vector3) -> Check {
        self.vector(field, v)?;
        let len = v.length();
        if !len.is_finite() {
            return self.fail(field, Problem::NonFinite);
        }
        if len < 1e-12 {
            self.fail(field, Problem::ZeroLength)
        } else {
            Ok(())
        }
    }

    /// A non-negative range with its ends the right way round.
    fn range(&self, field: &'static str, min: f32, max: f32) -> Check {
        self.non_negative(field, min)?;
        self.non_negative(field, max)?;
        if min > max {
            self.fail(field, Problem::MinAboveMax)
        } else {
            Ok(())
        }
    }

    fn angle(&self, field: &'static str, v: f32) -> Check {
        self.non_negative(field, v)?;
        if v > std::f32::consts::PI {
            self.fail(field, Problem::OutOfRange)
        } else {
            Ok(())
        }
    }

    fn boxed(&self, field: &'static str, b: &Box3) -> Check {
        self.vector(field, b.min)?;
        self.vector(field, b.max)?;
        if b.min.x > b.max.x || b.min.y > b.max.y || b.min.z > b.max.z {
            return self.fail(field, Problem::MinAboveMax);
        }
        Ok(())
    }

    fn sphere(&self, field: &'static str, s: &Sphere) -> Check {
        self.vector(field, s.center)?;
        self.non_negative(field, s.radius)
    }

    fn plane(&self, field: &'static str, p: &Plane) -> Check {
        self.axis(field, p.normal)?;
        self.finite(field, p.constant)
    }
}

impl Effect {
    /// Checks every field of every module. Both back ends call this first,
    /// so an effect that validates simulates and compiles.
    pub fn validate(&self) -> Result<(), EffectError> {
        if self.capacity == 0 {
            return Err(EffectError::ZeroCapacity);
        }
        if self.capacity > MAX_CAPACITY {
            return Err(EffectError::CapacityTooLarge);
        }
        if self.spawn.len() > MAX_SPAWNERS {
            return Err(EffectError::TooManySpawners);
        }
        for (index, m) in self.spawn.iter().enumerate() {
            spawn(
                &Checker {
                    stage: Stage::Spawn,
                    index,
                },
                m,
            )?;
        }
        for (index, m) in self.init.iter().enumerate() {
            init(
                &Checker {
                    stage: Stage::Init,
                    index,
                },
                m,
            )?;
        }
        for (index, m) in self.update.iter().enumerate() {
            update(
                &Checker {
                    stage: Stage::Update,
                    index,
                },
                m,
            )?;
        }
        if let RenderMode::Stretched { velocity_scale } = self.render.mode {
            Checker {
                stage: Stage::Render,
                index: 0,
            }
            .finite("velocity_scale", velocity_scale)?;
        }
        Ok(())
    }
}

fn spawn(c: &Checker, m: &Spawn) -> Check {
    match *m {
        Spawn::Rate {
            rate,
            start,
            duration,
        } => {
            c.non_negative("rate", rate)?;
            c.finite("start", start)?;
            duration.map_or(Ok(()), |d| c.non_negative("duration", d))
        }
        Spawn::Burst {
            time,
            count: _,
            interval,
            cycles,
        } => {
            c.finite("time", time)?;
            c.non_negative("interval", interval)?;
            // A repeating burst with no interval would fire all its cycles,
            // or an endless number, in one instant.
            if cycles != 1 && interval <= 0.0 {
                return c.fail("interval", Problem::OutOfRange);
            }
            Ok(())
        }
    }
}

fn init(c: &Checker, m: &Init) -> Check {
    match *m {
        Init::Position(shape) => match shape {
            Shape::Point(p) => c.vector("point", p),
            Shape::Sphere {
                center,
                radius,
                inner_radius,
            } => {
                c.vector("center", center)?;
                c.range("radius", inner_radius, radius)
            }
            Shape::Box(b) => c.boxed("box", &b),
            Shape::Cone {
                apex,
                axis,
                angle,
                near,
                far,
            } => {
                c.vector("apex", apex)?;
                c.axis("axis", axis)?;
                c.angle("angle", angle)?;
                c.range("far", near, far)
            }
            Shape::Disc {
                center,
                normal,
                radius,
                inner_radius,
            } => {
                c.vector("center", center)?;
                c.axis("normal", normal)?;
                c.range("radius", inner_radius, radius)
            }
            Shape::Line { start, end } => {
                c.vector("start", start)?;
                c.vector("end", end)
            }
        },
        Init::Velocity(v) => match v {
            Velocity::Box { min, max } => {
                c.vector("min", min)?;
                c.vector("max", max)
            }
            Velocity::Cone {
                axis,
                angle,
                speed_min,
                speed_max,
            } => {
                c.axis("axis", axis)?;
                c.angle("angle", angle)?;
                c.finite("speed_min", speed_min)?;
                c.finite("speed_max", speed_max)
            }
            Velocity::Radial {
                origin,
                speed_min,
                speed_max,
            } => {
                c.vector("origin", origin)?;
                c.finite("speed_min", speed_min)?;
                c.finite("speed_max", speed_max)
            }
        },
        Init::Lifetime { min, max } => c.range("lifetime", min, max),
        Init::Color { min, max } => min
            .iter()
            .chain(max.iter())
            .try_for_each(|&v| c.finite("color", v)),
        Init::Size { min, max } => c.range("size", min, max),
    }
}

fn update(c: &Checker, m: &Update) -> Check {
    match m {
        Update::Gravity(g) => c.vector("gravity", *g),
        Update::Drag { linear, quadratic } => {
            c.non_negative("linear", *linear)?;
            c.non_negative("quadratic", *quadratic)
        }
        Update::Turbulence {
            strength,
            frequency,
            octaves,
            scroll,
        } => {
            c.finite("strength", *strength)?;
            c.finite("frequency", *frequency)?;
            c.vector("scroll", *scroll)?;
            if !(1..=crate::kernel::MAX_OCTAVES).contains(octaves) {
                c.fail("octaves", Problem::OutOfRange)
            } else {
                Ok(())
            }
        }
        Update::Vortex {
            center,
            axis,
            strength,
            pull,
        } => {
            c.vector("center", *center)?;
            c.axis("axis", *axis)?;
            c.finite("strength", *strength)?;
            c.finite("pull", *pull)
        }
        Update::Attractor {
            position,
            strength,
            falloff: _,
            softening,
        } => {
            c.vector("position", *position)?;
            c.finite("strength", *strength)?;
            c.non_negative("softening", *softening)
        }
        Update::Collide(col) => {
            match &col.collider {
                Collider::Plane(p) => c.plane("plane", p)?,
                Collider::Sphere { sphere, inside: _ } => c.sphere("sphere", sphere)?,
            }
            c.non_negative("restitution", col.restitution)?;
            c.unit_interval("friction", col.friction)?;
            c.non_negative("radius_scale", col.radius_scale)
        }
        Update::Kill { volume, invert: _ } => match volume {
            Volume::Box(b) => c.boxed("box", b),
            Volume::Sphere(s) => c.sphere("sphere", s),
            Volume::HalfSpace(p) => c.plane("plane", p),
        },
        Update::ColorOverLife(g) => g.check().or_else(|p| c.fail("gradient", p)),
        Update::SizeOverLife(curve) => curve.check().or_else(|p| c.fail("curve", p)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(
        stage: Stage,
        index: usize,
        field: &'static str,
        problem: Problem,
    ) -> Result<(), EffectError> {
        Err(EffectError::Field {
            stage,
            index,
            field,
            problem,
        })
    }

    #[test]
    fn the_default_effect_is_valid() {
        assert_eq!(Effect::default().validate(), Ok(()));
    }

    #[test]
    fn faults_name_their_module_and_field() {
        let mut e = Effect {
            capacity: 0,
            ..Effect::default()
        };
        assert_eq!(e.validate(), Err(EffectError::ZeroCapacity));
        e.capacity = 8;

        e.spawn = vec![
            Spawn::Rate {
                rate: 1.0,
                start: 0.0,
                duration: None,
            },
            Spawn::Rate {
                rate: -1.0,
                start: 0.0,
                duration: None,
            },
        ];
        assert_eq!(
            e.validate(),
            field(Stage::Spawn, 1, "rate", Problem::Negative)
        );
        e.spawn = vec![Spawn::Burst {
            time: 0.0,
            count: 5,
            interval: 0.0,
            cycles: 0,
        }];
        assert_eq!(
            e.validate(),
            field(Stage::Spawn, 0, "interval", Problem::OutOfRange)
        );
        e.spawn = vec![Spawn::Burst {
            time: 0.0,
            count: 5,
            interval: 0.0,
            cycles: 1,
        }];
        assert_eq!(e.validate(), Ok(()));

        e.init = vec![Init::Position(Shape::Cone {
            apex: Vector3::ZERO,
            axis: Vector3::ZERO,
            angle: 0.3,
            near: 0.0,
            far: 1.0,
        })];
        assert_eq!(
            e.validate(),
            field(Stage::Init, 0, "axis", Problem::ZeroLength)
        );
        e.init = vec![Init::Lifetime { min: 2.0, max: 1.0 }];
        assert_eq!(
            e.validate(),
            field(Stage::Init, 0, "lifetime", Problem::MinAboveMax)
        );
        e.init = vec![Init::Size {
            min: 0.0,
            max: f32::INFINITY,
        }];
        assert_eq!(
            e.validate(),
            field(Stage::Init, 0, "size", Problem::NonFinite)
        );
        e.init.clear();

        e.update = vec![Update::Gravity(Vector3::new(0.0, f32::NAN, 0.0))];
        assert_eq!(
            e.validate(),
            field(Stage::Update, 0, "gravity", Problem::NonFinite)
        );
        e.update = vec![
            Update::Gravity(Vector3::ZERO),
            Update::Turbulence {
                strength: 1.0,
                frequency: 1.0,
                octaves: 9,
                scroll: Vector3::ZERO,
            },
        ];
        assert_eq!(
            e.validate(),
            field(Stage::Update, 1, "octaves", Problem::OutOfRange)
        );
        e.update = vec![Update::SizeOverLife(crate::Curve { keys: vec![] })];
        assert_eq!(
            e.validate(),
            field(Stage::Update, 0, "curve", Problem::Empty)
        );
        e.update = vec![Update::Collide(Collision {
            collider: Collider::Plane(Plane::new(Vector3::ZERO, 0.0)),
            restitution: 0.5,
            friction: 0.0,
            radius_scale: 0.0,
            kill: false,
        })];
        assert_eq!(
            e.validate(),
            field(Stage::Update, 0, "plane", Problem::ZeroLength)
        );
    }

    #[test]
    fn too_many_spawners_are_refused() {
        let e = Effect {
            spawn: vec![
                Spawn::Rate {
                    rate: 1.0,
                    start: 0.0,
                    duration: None
                };
                MAX_SPAWNERS + 1
            ],
            ..Effect::default()
        };
        assert_eq!(e.validate(), Err(EffectError::TooManySpawners));
        assert!(e.validate().unwrap_err().to_string().contains("spawn"));
    }
}
