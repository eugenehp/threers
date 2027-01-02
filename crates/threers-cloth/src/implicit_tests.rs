use crate::implicit::contact::*;
use crate::implicit::net::{from_half, to_half, NedoNet, FEATURES};
use crate::*;

struct Rng(u64);
impl Rng {
    fn f(&mut self) -> f32 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 40) as f32 / (1u32 << 24) as f32
    }
    fn v(&mut self, s: f32) -> Vec3 {
        Vec3::new(self.f() - 0.5, self.f() - 0.5, self.f() - 0.5) * (2.0 * s)
    }
}

/// The gradient is the potential's: against central differences on a
/// crumpled sheet touching itself and a sphere.
#[test]
fn gradient_matches_the_potential() {
    let mut rng = Rng(7);
    let mut c = Cloth::panel(Panel::horizontal(0.12, 0.12, 6, 6, 0.0), Fabric::COTTON);
    c.settings.aerodynamics = false;
    c.settings.self_collision = true;
    c.settings.implicit.contact_radius = 8e-3;
    c.settings.implicit.collider_radius = 1e-2;
    c.settings.implicit.contact_stiffness = 1e5;
    // friction's potential lags its load, so it has no plain derivative
    let mut f = *c.fabric();
    f.friction = 0.0;
    c.set_fabric(f);
    // folded in half, 6 mm apart, and ruffled
    let p: Vec<Vec3> = c
        .rest_positions()
        .iter()
        .map(|p| {
            let q = if p.x > 0.0 {
                Vec3::new(-p.x, 6e-3, p.z)
            } else {
                *p
            };
            q + rng.v(1.5e-3)
        })
        .collect();
    c.set_positions(&p);
    c.add_collider(Collider::sphere(Vec3::new(-0.03, -0.055, 0.0), 0.05));
    let mut st = c.build_implicit();
    c.begin_implicit(&mut st, 0.0, 1.0, 1.0 / 300.0, false);
    st.x.copy_from_slice(&p);
    st.contact.gather(&p, 0.02);
    let touching = st
        .contact
        .pairs
        .iter()
        .filter(|q| q.gap(&p).distance < q.radius)
        .count();
    assert!(touching > 10, "{touching} pairs in contact");
    let mut g = Vec::new();
    st.gradient(&p, &mut g, None);
    let (mut worst, scale) = (0.0f32, st.rms(&g));
    for i in (0..p.len()).step_by(3) {
        for axis in 0..3 {
            let at = |s: f32| {
                let mut q = p.clone();
                let mut e = [0.0; 3];
                e[axis] = s;
                q[i] += Vec3::from_array(e);
                // the step actually taken, in f32
                (st.potential(&q), q[i].to_array()[axis])
            };
            let ((ep, xp), (em, xm)) = (at(2e-5), at(-2e-5));
            let fd = ((ep - em) / (xp as f64 - xm as f64)) as f32;
            worst = worst.max((fd - g[i].to_array()[axis]).abs());
        }
    }
    assert!(
        worst < 0.03 * scale,
        "off by {worst} against an rms of {scale}"
    );
}

/// Violent random moves, truncated: no edge ever passes through a triangle,
/// and the moves are not simply refused.
#[test]
fn truncated_moves_never_intersect() {
    let mut rng = Rng(3);
    let c = Cloth::panel(Panel::horizontal(0.3, 0.3, 12, 12, 0.0), Fabric::COTTON);
    let tris: Vec<[u32; 3]> = c.triangles().collect();
    let mut contact = SelfContact::new(tris, c.rest_positions(), 3e-3);
    let mut x = c.rest_positions().to_vec();
    let mut free = x.clone();
    let (mut moved, mut crossed) = (0.0, 0);
    for _ in 0..400 {
        if contact.stale(&x) {
            contact.gather(&x, 0.012);
        }
        // everything is drawn to the middle, with noise
        let mut d: Vec<Vec3> = x.iter().map(|p| *p * -0.03 + rng.v(4e-3)).collect();
        for (f, d) in free.iter_mut().zip(&d) {
            *f += *d;
        }
        contact.truncate(&x, &mut d);
        for (x, d) in x.iter_mut().zip(&d) {
            *x += *d;
            moved += d.length();
        }
        assert_eq!(contact.intersections(&x), 0);
        crossed = crossed.max(contact.intersections(&free));
    }
    assert!(crossed > 100, "untruncated, it crosses itself: {crossed}");
    let moved = moved / x.len() as f32;
    assert!(moved > 0.1, "it still moves: {moved} m each");
    let size = x.iter().map(|p| p.length()).fold(0.0, f32::max);
    assert!(size < 0.17, "and crumples: {size}");
}

#[test]
fn descent_reduces_the_residual() {
    let mut c = Cloth::panel(Panel::hanging(0.4, 0.4, 14, 14, Vec3::ZERO), Fabric::COTTON);
    c.pin_where(|p| p.y > -1e-4 && p.x.abs() > 0.199);
    c.settings.solver = Solver::Descent;
    c.settings.aerodynamics = false;
    c.settings.implicit.yarn_stiffness = 100.0;
    c.settings.implicit.iterations = 60;
    // Over many steps: a single one's last residual can be a spike, and from
    // about 5e-6 N down it is f32 rounding, whatever the iterations.
    let mut sum = 0.0;
    for _ in 0..24 {
        c.step(1.0 / 60.0);
        let s = c.implicit_stats().unwrap();
        sum += (s.residual / s.first_residual).ln() / 24.0;
    }
    let left = sum.exp();
    assert!(left < 0.2, "{left} of the residual left");
}

fn hangs_and_drapes(solver: Solver, iterations: u32) {
    let mut c = Cloth::panel(Panel::horizontal(0.4, 0.4, 20, 20, 0.22), Fabric::COTTON);
    c.settings.solver = solver;
    c.settings.implicit.iterations = iterations;
    c.settings.self_collision = true;
    c.add_collider(Collider::sphere(Vec3::new(0.0, 0.1, 0.0), 0.1));
    c.add_collider(Collider::ground(0.0));
    for k in 0..90 {
        c.step(1.0 / 60.0);
        if k % 10 == 0 {
            assert_eq!(c.intersections(), 0, "{solver:?} frame {k}");
        }
    }
    let r = c
        .positions()
        .iter()
        .map(|p| (*p - Vec3::new(0.0, 0.1, 0.0)).length())
        .fold(f32::MAX, f32::min);
    assert!(r > 0.1, "outside the ball: {r}");
    let top = c.positions().iter().map(|p| p.y).fold(0.0, f32::max);
    assert!((0.2..0.21).contains(&top), "resting on it: {top}");
    let low = c.positions().iter().map(|p| p.y).fold(1.0, f32::min);
    assert!(low < 0.08, "hanging down its sides: {low}");
    assert!(c.stats().max_strain < 0.1, "{:?}", c.stats());
    assert!(c.stats().kinetic_energy < 1e-3, "{:?}", c.stats());
}

/// With a network that does nothing, only truncation stands between the
/// layers of a pile.
#[test]
fn a_useless_network_cannot_cause_intersections() {
    let mut idle = NedoNet::random(8, 1);
    idle.params.iter_mut().flatten().for_each(|v| *v = 0.0);
    let mut c = Cloth::panel(
        Panel::hanging(0.3, 0.3, 14, 14, Vec3::new(0.0, 0.35, 0.0)),
        Fabric::SILK,
    );
    c.set_net(std::sync::Arc::new(idle));
    c.settings.solver = Solver::Nedo;
    c.settings.self_collision = true;
    c.add_collider(Collider::ground(0.0));
    c.add_collider(Collider::sphere(Vec3::new(0.02, 0.0, 0.03), 0.04));
    for k in 0..60 {
        c.step(1.0 / 60.0);
        assert_eq!(c.intersections(), 0, "frame {k}");
    }
}

#[test]
fn descent_drapes_without_intersections() {
    hangs_and_drapes(Solver::Descent, 10);
}

#[test]
fn the_network_drapes_without_intersections() {
    hangs_and_drapes(Solver::Nedo, 10);
}

/// The learned optimizer does an optimizer's job: more iterations leave less
/// force, and about as little as conjugate gradient does with as many
/// gradients (it takes two an iteration).
#[test]
fn the_network_reduces_the_residual() {
    let left = |solver, iterations| {
        let mut c = Cloth::panel(Panel::hanging(0.4, 0.4, 14, 14, Vec3::ZERO), Fabric::COTTON);
        c.pin_where(|p| p.y > -1e-4 && p.x.abs() > 0.199);
        c.settings.solver = solver;
        c.settings.aerodynamics = false;
        c.settings.implicit.iterations = iterations;
        // over many steps: one step's ratio is noisy
        let mut sum = 0.0;
        for _ in 0..24 {
            c.step(1.0 / 60.0);
            let s = c.implicit_stats().unwrap();
            sum += (s.residual / s.first_residual).ln() / 24.0;
        }
        sum.exp()
    };
    let (few, many) = (left(Solver::Nedo, 6), left(Solver::Nedo, 30));
    let descent = left(Solver::Descent, 15);
    println!("6: {few}, 30: {many}, descent at 30 gradients: {descent}");
    assert!(many < 0.5 * few, "{few} {many}");
    assert!(many < 1.5 * descent, "{many} against {descent}");
}

#[test]
fn half_floats_round_trip() {
    for h in (0..0x7c00u16).chain(0x8000..0xfc00) {
        assert_eq!(to_half(from_half(h)), h);
    }
    assert_eq!(from_half(to_half(0.1)), 0.099_975_586);
    assert_eq!(to_half(1e9), 0x7c00);
}

#[test]
fn weights_round_trip_and_bad_files_are_refused() {
    let n = NedoNet::random(16, 1);
    let b = n.to_bytes();
    let m = NedoNet::from_bytes(&b).unwrap();
    assert_eq!(m.to_bytes(), b);
    assert_eq!(b.len(), 8 + 2 * n.parameter_count());
    assert!(NedoNet::from_bytes(&b[..b.len() - 2]).is_none());
    assert!(NedoNet::from_bytes(b"NeDO").is_none());
    assert_eq!(FEATURES, 21);
}

#[cfg(feature = "gpu")]
mod on_gpu {
    use super::*;
    use crate::gpu::{GpuCloth, GpuPipelines};
    use std::sync::Arc;

    fn pipelines(width: usize) -> Option<Arc<GpuPipelines>> {
        let instance = wgpu::Instance::default();
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).ok()?;
        let (d, q) = pollster::block_on(adapter.request_device(&Default::default())).ok()?;
        d.on_uncaptured_error(Arc::new(|e| panic!("{e}")));
        GpuPipelines::new(Arc::new(d), Arc::new(q), width).map(Arc::new)
    }

    /// A pinned, folded cloth in the wind, touching itself and every shape.
    fn scene(solver_iterations: u32) -> Cloth {
        let mut c = Cloth::panel(Panel::horizontal(0.4, 0.4, 16, 16, 0.3), Fabric::COTTON);
        c.settings.solver = Solver::Nedo;
        c.settings.implicit.iterations = solver_iterations;
        c.settings.self_collision = true;
        c.settings.wind = Wind::new(Vec3::new(1.0, 0.5, 0.0), 0.2, 1.0, 1.0, 3);
        let p: Vec<Vec3> = c
            .rest_positions()
            .iter()
            .map(|p| {
                if p.x > 0.0 {
                    Vec3::new(-p.x, p.y + 4e-3, p.z)
                } else {
                    *p
                }
            })
            .collect();
        c.set_positions(&p);
        c.pin(0);
        c.move_pin(0, p[0] + Vec3::new(0.0, 0.002, 0.0));
        let shapes = [
            Shape::Sphere { radius: 0.05 },
            Shape::Capsule {
                half_length: 0.05,
                radius: 0.03,
            },
            Shape::Cylinder {
                radius: 0.05,
                half_height: 0.03,
                rounding: 0.01,
            },
            Shape::Box {
                half: Vec3::new(0.05, 0.03, 0.04),
                rounding: 0.01,
            },
        ];
        for (k, shape) in shapes.into_iter().enumerate() {
            let top = [0.05, 0.08, 0.03, 0.03][k];
            let at = Vec3::new(
                -0.05 - 0.1 * (k / 2) as f32,
                0.297 - top,
                0.2 * (k % 2) as f32 - 0.1,
            );
            c.add_collider(Collider::new(shape, Pose::at(at)));
        }
        c.add_collider(Collider::ground(0.0));
        c
    }

    /// One time step of one iteration from rest is the CPU's, to rounding.
    #[test]
    fn a_step_matches_the_cpu() {
        let mut net = NedoNet::random(16, 9);
        net.params.iter_mut().flatten().for_each(|v| *v *= 1.1);
        let net = Arc::new(net);
        let Some(pipes) = pipelines(16) else { return };
        for iterations in [1, 3] {
            let mut a = scene(iterations);
            a.set_net(net.clone());
            let mut b = a.clone();
            let mut gpu = GpuCloth::new(pipes.clone(), &b).unwrap();
            let before = a.positions().to_vec();
            for _ in 0..3 {
                a.step(1.0 / 300.0);
                gpu.step(&mut b, 1.0 / 300.0);
            }
            let (mut moved, mut off) = (0.0f32, 0.0f32);
            for ((a, b), was) in a.positions().iter().zip(b.positions()).zip(&before) {
                moved = moved.max((*a - *was).length());
                off = off.max((*a - *b).length());
            }
            println!("{iterations} iterations: moved {moved}, apart {off}");
            assert!(
                moved > 1e-3 && off < 0.02 * moved,
                "moved {moved}, apart {off}"
            );
        }
    }

    /// Cut into slices of any size, a frame comes out the same: to the bit
    /// without self-contact, whose pairs come in whatever order the GPU
    /// finds them.
    #[test]
    fn slices_add_up_to_a_step() {
        let Some(pipes) = pipelines(default_net().width()) else {
            return;
        };
        let run = |most: Option<u32>, touching: bool| {
            let mut c = scene(7);
            c.settings.self_collision = touching;
            let mut gpu = GpuCloth::new(pipes.clone(), &c).unwrap();
            for _ in 0..6 {
                match most {
                    None => gpu.step(&mut c, 1.0 / 60.0),
                    Some(most) => {
                        assert!(gpu.begin(&mut c, 1.0 / 60.0));
                        while !gpu.slice(most, || {}) {}
                        pipes.wait();
                        gpu.collect(&mut c);
                    }
                }
            }
            c
        };
        let whole = run(None, false);
        for most in [1, 3, 100] {
            let cut = run(Some(most), false);
            assert_eq!(whole.positions(), cut.positions(), "slices of {most}");
        }
        assert_eq!(run(Some(3), true).intersections(), 0);
        let apart = |a: &Cloth, b: &Cloth| {
            let d = a.positions().iter().zip(b.positions());
            d.map(|(a, b)| (*a - *b).length()).fold(0.0, f32::max)
        };
        let again = [run(None, true), run(None, true), run(Some(3), true)];
        println!(
            "touching: whole and whole {} apart, whole and sliced {}",
            apart(&again[0], &again[1]),
            apart(&again[0], &again[2])
        );
    }

    #[test]
    fn the_gpu_drapes_without_intersections() {
        let Some(pipes) = pipelines(default_net().width()) else {
            return;
        };
        let mut c = scene(10);
        c.unpin_all();
        let mut gpu = GpuCloth::new(pipes, &c).unwrap();
        for k in 0..90 {
            gpu.step(&mut c, 1.0 / 60.0);
            if k % 5 == 0 {
                assert_eq!(c.intersections(), 0, "frame {k}");
            }
        }
        let low = c.positions().iter().map(|p| p.y).fold(1.0, f32::min);
        assert!((0.0..0.29).contains(&low), "{low}");
        assert!(c.stats().max_strain < 0.15, "{:?}", c.stats());
    }
}
