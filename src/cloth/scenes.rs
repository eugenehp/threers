//! The cloth demo's scenes, shared by the browser page
//! (`web/examples/cloth.html`) and `examples/cloth.rs`: each a cloth, what
//! it hangs from and falls on, the wind, and whatever moves.

use threers_cloth::{Cloth, Collider, Fabric, Frame, Panel, Pose, Shape, Vec3, Wind};

/// The scenes by name, in the order the page lists them.
pub const SCENE_NAMES: [&str; 6] = ["flag", "table", "curtain", "ball", "pile", "tear"];

/// Something in a scene that moves on its own.
#[derive(Clone, Copy, Debug)]
enum Motion {
    None,
    /// A ball that rolls to and fro along x without slipping.
    Rolling {
        collider: usize,
        amplitude: f32,
        period: f32,
        radius: f32,
    },
    /// A ball on a rope from `pivot`, swinging in the y–z plane.
    Pendulum {
        collider: usize,
        pivot: Vec3,
        length: f32,
        amplitude: f32,
    },
    /// The pins let go at `at` seconds.
    Drop {
        at: f32,
    },
}

/// A cloth and its world.
#[derive(Clone, Debug)]
pub struct ClothScene {
    pub name: &'static str,
    pub cloth: Cloth,
    /// Where the camera starts, and what it looks at.
    pub eye: [f32; 3],
    pub target: [f32; 3],
    /// The wind at scale 1; [`ClothScene::set_wind_scale`] scales it.
    base_wind: Wind,
    wind_scale: f32,
    motion: Motion,
    /// Cusick's test, for the table: specimen and support radii.
    drape: Option<(f32, f32)>,
    time: f32,
    dropped: bool,
}

/// A small deterministic unevenness for seeding folds, in [-1, 1].
fn jitter(i: usize) -> f32 {
    let mut x = (i as u32).wrapping_mul(0x9E37_79B9) ^ 0x85EB_CA6B;
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^= x >> 12;
    (x & 0xFFFF) as f32 / 32767.5 - 1.0
}

impl ClothScene {
    /// Builds a scene of `fabric`; `detail` scales its resolution (1 is
    /// the page's default, about two thousand particles at most).
    pub fn build(name: &str, fabric: Fabric, detail: f32) -> Option<ClothScene> {
        let d = detail.clamp(0.25, 3.0);
        let n = |base: f32| ((base * d).round() as usize).max(4);
        let ground = Collider::ground(0.0).with_friction(0.8);
        let mut motion = Motion::None;
        let mut drape = None;
        let (cloth, eye, target, wind, name) = match name {
            "flag" => {
                let mut c = Cloth::panel(
                    Panel::hanging(1.5, 1.0, n(42.0), n(28.0), Vec3::new(0.79, 2.5, 0.0)),
                    fabric,
                );
                c.pin_where(|p| p.x < 0.04 + 1e-4);
                c.add_collider(Collider::new(
                    Shape::Capsule {
                        half_length: 1.3,
                        radius: 0.035,
                    },
                    Pose::at(Vec3::new(0.0, 1.3, 0.0)),
                ));
                c.add_collider(ground);
                let wind = Wind::new(Vec3::new(7.0, 0.0, 0.6), 0.35, 1.2, 2.0, 11);
                (c, [2.6, 1.9, 3.6], [0.75, 1.8, 0.0], wind, "flag")
            }
            "table" => {
                // Cusick's drape tester: a 30 cm specimen on an 18 cm disc
                let (r, top) = (0.15, 0.09);
                let k = n(40.0);
                let panel = Panel::horizontal(2.0 * r, 2.0 * r, k, k, 0.505);
                let mut c = Cloth::panel_where(panel, fabric, |x, y| (x - r).hypot(y - r) < r);
                // a little unevenness, as a real specimen has, to seed the folds
                let p: Vec<Vec3> = c
                    .positions()
                    .iter()
                    .enumerate()
                    .map(|(i, q)| Vec3::new(q.x, q.y + 0.002 * jitter(i), q.z))
                    .collect();
                c.set_positions(&p);
                c.add_collider(Collider::new(
                    Shape::Cylinder {
                        radius: top,
                        half_height: 0.25,
                        rounding: 0.002,
                    },
                    Pose::at(Vec3::new(0.0, 0.25, 0.0)),
                ));
                c.add_collider(ground);
                drape = Some((r, top));
                (
                    c,
                    [0.42, 0.78, 0.52],
                    [0.0, 0.4, 0.0],
                    Wind::calm(),
                    "table",
                )
            }
            "curtain" => {
                let (w, h) = (2.6, 2.2);
                let (nx, ny) = (n(48.0), n(40.0));
                let mut c = Cloth::panel(
                    Panel::hanging(w, h, nx, ny, Vec3::new(0.0, 2.26, 0.0)),
                    fabric,
                );
                // rings every third particle along the top
                let dx = w / nx as f32;
                c.pin_where(|p| {
                    p.y > 2.26 - 1e-4 && ((p.x + w / 2.0) / dx).round() as usize % 3 == 0
                });
                // gathered on the rod to 70% of its width, in pleats
                let p: Vec<Vec3> = c
                    .positions()
                    .iter()
                    .map(|q| {
                        let col = ((q.x + w / 2.0) / dx).round();
                        let pleat = (col * core::f32::consts::PI / 3.0).sin() * 0.05;
                        Vec3::new(q.x * 0.7, q.y, q.z + pleat)
                    })
                    .collect();
                c.set_positions(&p);
                c.settings.self_collision = true;
                c.add_collider(Collider::new(
                    Shape::Capsule {
                        half_length: 1.15,
                        radius: 0.02,
                    },
                    Pose {
                        position: Vec3::new(0.0, 2.3, 0.0),
                        frame: Frame::axis_angle(Vec3::Z, core::f32::consts::FRAC_PI_2),
                    },
                ));
                c.add_collider(ground);
                let wind = Wind::new(Vec3::new(0.0, 0.0, 2.2), 0.7, 0.8, 1.0, 5);
                (c, [0.9, 1.4, 3.7], [0.0, 1.2, 0.0], wind, "curtain")
            }
            "ball" => {
                let radius = 0.25;
                let k = n(40.0);
                let mut c = Cloth::panel(Panel::horizontal(1.1, 1.1, k, k, 0.8), fabric);
                let ball = c.add_collider(
                    Collider::sphere(Vec3::new(0.0, radius, 0.0), radius).with_friction(0.9),
                );
                c.add_collider(ground);
                motion = Motion::Rolling {
                    collider: ball,
                    amplitude: 0.7,
                    period: 7.0,
                    radius,
                };
                (c, [0.0, 1.5, 2.8], [0.0, 0.3, 0.0], Wind::calm(), "ball")
            }
            "pile" => {
                let k = n(36.0);
                let mut c = Cloth::panel(
                    Panel::hanging(1.2, 1.2, k, k, Vec3::new(0.0, 2.1, 0.0)),
                    fabric,
                );
                let last = c.particle_count() - 1;
                c.pin(last);
                c.pin(last - k);
                c.settings.self_collision = true;
                c.add_collider(Collider::new(
                    Shape::Box {
                        half: Vec3::new(0.3, 0.2, 0.3),
                        rounding: 0.03,
                    },
                    Pose::at(Vec3::new(0.15, 0.2, 0.05)),
                ));
                c.add_collider(ground);
                motion = Motion::Drop { at: 1.0 };
                (c, [1.7, 1.3, 2.4], [0.0, 0.6, 0.0], Wind::calm(), "pile")
            }
            "tear" => {
                let (w, h) = (1.6, 1.3);
                let (nx, ny) = (n(44.0), n(36.0));
                let mut c = Cloth::panel(
                    Panel::hanging(w, h, nx, ny, Vec3::new(0.0, 1.9, 0.0)),
                    fabric,
                );
                c.pin_where(|p| {
                    p.y > 1.9 - 1e-4 || (p.y < 0.6 + 1e-4 && (p.x.abs() > w / 2.0 - 1e-4))
                });
                c.settings.tearing = true;
                let pivot = Vec3::new(0.0, 3.6, 0.0);
                let length = 2.35;
                let ball =
                    c.add_collider(Collider::sphere(pivot - Vec3::new(0.0, length, 0.0), 0.22));
                c.add_collider(ground);
                motion = Motion::Pendulum {
                    collider: ball,
                    pivot,
                    length,
                    amplitude: 0.75,
                };
                (c, [2.8, 1.6, 2.6], [0.0, 1.2, 0.0], Wind::calm(), "tear")
            }
            _ => return None,
        };
        let mut s = ClothScene {
            name,
            cloth,
            eye,
            target,
            base_wind: wind,
            wind_scale: 1.0,
            motion,
            drape,
            time: 0.0,
            dropped: false,
        };
        s.set_wind_scale(1.0);
        s.animate(0.0);
        for c in 0..s.cloth.colliders().len() {
            let pose = s.cloth.colliders()[c].pose;
            s.cloth.collider_mut(c).last_pose = pose;
        }
        Some(s)
    }

    /// Scales the scene's wind (0 is still air).
    pub fn set_wind_scale(&mut self, scale: f32) {
        self.wind_scale = scale.max(0.0);
        let mut w = self.base_wind.clone();
        w.velocity *= self.wind_scale;
        w.turbulence *= self.wind_scale;
        self.cloth.settings.wind = w;
    }
    pub fn wind_scale(&self) -> f32 {
        self.wind_scale
    }
    /// The wind at scale 1, m/s.
    pub fn base_wind_speed(&self) -> f32 {
        self.base_wind.velocity.length()
    }

    /// Advances by `dt`: what moves, then the cloth.
    pub fn step(&mut self, dt: f32) {
        let dt = dt.min(self.cloth.settings.max_step);
        self.time += dt;
        self.animate(self.time);
        self.cloth.step(dt);
    }

    fn animate(&mut self, t: f32) {
        match self.motion {
            Motion::None => {}
            Motion::Rolling {
                collider,
                amplitude,
                period,
                radius,
            } => {
                let x = amplitude * (core::f32::consts::TAU * t / period).sin();
                // rolling without slipping: turned by distance over radius
                let frame = Frame::axis_angle(Vec3::Z, -x / radius);
                self.cloth.collider_mut(collider).set_pose(Pose {
                    position: Vec3::new(x, radius, 0.0),
                    frame,
                });
            }
            Motion::Pendulum {
                collider,
                pivot,
                length,
                amplitude,
            } => {
                // starts held out, released at t = 0.8 s
                let omega = (9.81 / length).sqrt();
                let a = if t < 0.8 {
                    amplitude
                } else {
                    amplitude * (omega * (t - 0.8)).cos()
                };
                let p = pivot + Vec3::new(0.0, -a.cos(), a.sin()) * length;
                self.cloth.collider_mut(collider).set_pose(Pose::at(p));
            }
            Motion::Drop { at } => {
                if t >= at && !self.dropped {
                    self.dropped = true;
                    self.cloth.unpin_all();
                }
            }
        }
    }

    /// Seconds since the scene started.
    pub fn time(&self) -> f32 {
        self.time
    }

    /// Cusick's drape coefficient, for the scene that is a drape test.
    pub fn drape_coefficient(&self) -> Option<f32> {
        self.drape.map(|(r, s)| self.cloth.drape_coefficient(r, s))
    }

    /// Lines to draw with the scene (a pendulum's rope), as point pairs.
    pub fn lines(&self) -> Vec<[f32; 3]> {
        match self.motion {
            Motion::Pendulum {
                collider, pivot, ..
            } => {
                vec![
                    pivot.to_array(),
                    self.cloth.colliders()[collider].pose.position.to_array(),
                ]
            }
            _ => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_scene_builds_and_runs() {
        for name in SCENE_NAMES {
            let mut s = ClothScene::build(name, Fabric::COTTON, 0.3).unwrap();
            for _ in 0..12 {
                s.step(1.0 / 60.0);
            }
            assert!(s.cloth.positions().iter().all(|p| p.is_finite()), "{name}");
        }
        assert!(ClothScene::build("nope", Fabric::COTTON, 1.0).is_none());
    }
}
