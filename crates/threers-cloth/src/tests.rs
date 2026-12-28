use crate::cloth::dihedral;
use crate::*;

fn quiet(cloth: &mut Cloth) {
    cloth.settings.aerodynamics = false;
}

#[test]
fn dihedral_gradient_matches_finite_differences() {
    let pts = [
        Vec3::new(0.0, 0.0, 0.0),
        Vec3::new(1.0, 0.1, -0.05),
        Vec3::new(0.4, 0.9, 0.3),
        Vec3::new(0.6, -0.8, 0.45),
    ];
    let (theta, g) = dihedral(pts[0], pts[1], pts[2], pts[3]).unwrap();
    assert!(theta.abs() > 0.1, "a bent hinge: {theta}");
    let eps = 1e-3;
    for v in 0..4 {
        for axis in 0..3 {
            let mut plus = pts;
            let mut minus = pts;
            let mut d = [0.0f32; 3];
            d[axis] = eps;
            plus[v] += Vec3::from_array(d);
            minus[v] -= Vec3::from_array(d);
            let tp = dihedral(plus[0], plus[1], plus[2], plus[3]).unwrap().0;
            let tm = dihedral(minus[0], minus[1], minus[2], minus[3]).unwrap().0;
            let fd = (tp - tm) / (2.0 * eps);
            let an = g[v].to_array()[axis];
            assert!(
                (fd - an).abs() < 2e-3 + 1e-2 * an.abs(),
                "vertex {v} axis {axis}: fd {fd} analytic {an}"
            );
        }
    }
    // translation invariance
    let sum = g[0] + g[1] + g[2] + g[3];
    assert!(sum.length() < 1e-5);
}

#[test]
fn orthotropic_stiffness() {
    let f = Fabric::COTTON;
    assert!((f.stiffness_at(0.0) - f.warp_stiffness).abs() < 1.0);
    assert!((f.stiffness_at(core::f32::consts::FRAC_PI_2) - f.weft_stiffness).abs() < 1.0);
    // a woven fabric's bias is a small fraction of its yarns, about 4G
    let bias = f.stiffness_at(core::f32::consts::FRAC_PI_4);
    assert!(bias < 0.02 * f.weft_stiffness, "{bias}");
    assert!(
        (bias / (4.0 * f.shear_stiffness) - 1.0).abs() < 0.05,
        "{bias}"
    );
    // leather is not woven: its bias is a good share of its tension
    let l = Fabric::LEATHER;
    assert!(l.stiffness_at(core::f32::consts::FRAC_PI_4) > 0.3 * l.weft_stiffness);
}

#[test]
fn panel_edges_run_through_the_weave() {
    let c = Cloth::panel(Panel::horizontal(1.0, 1.0, 10, 10, 0.0), Fabric::COTTON);
    let [warp, weft, bias] = c.edge_kinds();
    assert_eq!(warp, 10 * 11);
    assert_eq!(weft, 10 * 11);
    assert_eq!(bias, 100);
    let mass = c.total_mass();
    assert!((mass - Fabric::COTTON.density).abs() < 1e-4, "{mass}");
}

/// The tip chord's angle, degrees below the horizontal, of a strip of `cells`
/// segments overhanging by `2c`, solved as the discrete system the cloth's
/// mesh is: segments of length `dx`, hinges of stiffness `B/dx`, masses
/// lumped at the nodes (a half at the tip). In units of `c`, where `B = ρg = 1`.
fn discrete_cantilever(cells: usize) -> f64 {
    let dx = 2.0 / cells as f64;
    let k = 1.0 / dx;
    // the weight beyond each segment's start
    let load: Vec<f64> = (0..=cells)
        .map(|i| {
            (i.max(1)..=cells)
                .map(|j| if j == cells { dx / 2.0 } else { dx })
                .sum()
        })
        .collect();
    let mut phi = vec![0.0f64; cells + 1];
    for _ in 0..200_000 {
        for i in 1..=cells {
            let mut g = k * (phi[i] - phi[i - 1]) - dx * phi[i].cos() * load[i];
            if i < cells {
                g -= k * (phi[i + 1] - phi[i]);
            }
            phi[i] -= 0.2 * dx * g;
        }
    }
    let x: f64 = phi[1..].iter().map(|p| dx * p.cos()).sum();
    let y: f64 = phi[1..].iter().map(|p| dx * p.sin()).sum();
    y.atan2(x).to_degrees()
}

/// A strip of `fabric` clamped at x = 0 and overhanging by twice its
/// bending length, cut into `cells` along it; the tip chord's angle once
/// still.
fn cantilever(fabric: Fabric, cells: usize, substeps: u32) -> f32 {
    let overhang = 2.0 * fabric.bending_length(9.81);
    let dx = overhang / cells as f32;
    let clamp = 2;
    let panel = Panel {
        width: dx * (cells + clamp) as f32,
        height: dx * 3.0,
        nx: cells + clamp,
        ny: 3,
        origin: Vec3::new(-(clamp as f32) * dx, 0.0, 0.0),
        u: Vec3::X,
        v: -Vec3::Z,
    };
    let mut cloth = Cloth::panel(panel, fabric);
    cloth.settings.substeps = substeps;
    // still air damps the swing, and does nothing once it is still
    cloth.pin_where(|p| p.x <= 1e-6);
    for _ in 0..480 {
        cloth.step(1.0 / 60.0);
    }
    let tip: Vec<Vec3> = cloth
        .rest_positions()
        .iter()
        .zip(cloth.positions())
        .filter(|(r, _)| r.x > overhang - 1e-4)
        .map(|(_, p)| *p)
        .collect();
    let t = tip.iter().fold(Vec3::ZERO, |a, p| a + *p) / tip.len() as f32;
    (-t.y).atan2(t.x).to_degrees()
}

/// Peirce's cantilever (BS 3356, ASTM D1388): a strip pushed out over an
/// edge until its tip has dropped to a line 41.5° below the horizontal
/// overhangs by twice its bending length `c = (B / ρg)^⅓` — 41.49° by the
/// heavy elastica, solved numerically. The mesh converges to it at first
/// order (the clamp): the exact discrete strip reads 51.8° at 5 cells and
/// 46.9° at 10, which extrapolate to 42.0°. The solver lands 2–3.5° above
/// the discrete strip, 10–15% low in bending rigidity, from the near-rigid
/// stretch at a finite step; it shrinks only slowly with smaller steps.
#[test]
fn peirce_cantilever_bends_41_5_degrees_at_twice_the_bending_length() {
    let (d5, d10) = (discrete_cantilever(5), discrete_cantilever(10));
    assert!(
        (2.0 * d10 - d5 - 41.49).abs() < 1.0,
        "the discrete strip: {d5:.2}°, {d10:.2}°"
    );
    for fabric in [Fabric::COTTON, Fabric::DENIM] {
        let (a5, a10) = (cantilever(fabric, 5, 32), cantilever(fabric, 10, 64));
        let name = fabric.name;
        assert!(
            (a5 as f64 - d5).abs() < 4.0,
            "{name}, 5 cells: {a5:.1}° (exact {d5:.1}°)"
        );
        assert!(
            (a10 as f64 - d10).abs() < 4.0,
            "{name}, 10 cells: {a10:.1}° (exact {d10:.1}°)"
        );
        // finer is closer, toward Peirce's
        assert!(a10 < a5, "{name}: {a5:.1}° at 5 cells, {a10:.1}° at 10");
        let peirce = 2.0 * a10 - a5;
        assert!(
            (peirce - 41.5).abs() < 6.0,
            "{name}: extrapolated {peirce:.1}° (Peirce: 41.5°)"
        );
    }
}

#[test]
fn friction_holds_on_a_slope_until_the_friction_angle() {
    // μ 0.5: the friction angle is 26.6°
    let mu = 0.5f32;
    let slide = |deg: f32| -> f32 {
        let a = deg.to_radians();
        let mut fabric = Fabric::COTTON;
        fabric.friction = mu;
        let n = Vec3::new(-a.sin(), a.cos(), 0.0);
        let down = Vec3::new(a.cos(), a.sin(), 0.0); // up the slope, in the plane
        let mut cloth = Cloth::panel(
            Panel {
                width: 0.1,
                height: 0.1,
                nx: 5,
                ny: 5,
                origin: n * 0.004,
                u: down,
                v: -Vec3::Z,
            },
            fabric,
        );
        quiet(&mut cloth);
        cloth.add_collider(
            Collider::new(Shape::Plane { normal: n }, Pose::IDENTITY).with_friction(mu),
        );
        let start = cloth.positions()[0];
        for _ in 0..60 {
            cloth.step(1.0 / 60.0);
        }
        (start - cloth.positions()[0]).length()
    };
    let held = slide(20.0);
    let slid = slide(35.0);
    assert!(held < 0.005, "20° moved {held} m");
    assert!(slid > 0.1, "35° moved only {slid} m");
}

#[test]
fn cloth_rests_on_a_sphere_without_passing_into_it() {
    let mut cloth = Cloth::panel(Panel::horizontal(0.6, 0.6, 24, 24, 0.45), Fabric::SILK);
    let centre = Vec3::new(0.0, 0.2, 0.0);
    cloth.add_collider(Collider::sphere(centre, 0.15));
    cloth.add_collider(Collider::ground(0.0));
    for _ in 0..150 {
        cloth.step(1.0 / 60.0);
    }
    for p in cloth.positions() {
        assert!(p.is_finite());
        assert!((*p - centre).length() > 0.15, "inside the sphere: {p:?}");
        assert!(p.y > -1e-4);
    }
}

#[test]
fn a_hanging_sheet_settles() {
    let mut cloth = Cloth::panel(
        Panel::hanging(0.8, 0.8, 20, 20, Vec3::new(0.0, 1.0, 0.0)),
        Fabric::COTTON,
    );
    let n = cloth.particle_count();
    cloth.pin(n - 1);
    cloth.pin(n - 21);
    for _ in 0..300 {
        cloth.step(1.0 / 60.0);
    }
    let s = cloth.stats();
    assert!(cloth.positions().iter().all(|p| p.is_finite()));
    assert!(s.kinetic_energy < 1e-3, "{s:?}");
    // woven yarns stay within their limit (plus a solver tolerance)
    assert!(
        s.max_strain < Fabric::COTTON.stretch_limit * 1.5 + 0.01,
        "{s:?}"
    );
}

/// Cusick's drape test: a 30 cm specimen on an 18 cm disc.
#[test]
fn drape_coefficients_order_with_stiffness() {
    let dc = |fabric: Fabric| -> f32 {
        let r = 0.15;
        let panel = Panel::horizontal(2.0 * r, 2.0 * r, 36, 36, 0.505);
        let mut cloth = Cloth::panel_where(panel, fabric, |x, y| (x - r).hypot(y - r) < r);
        // a little unevenness, as a real specimen has, to seed the folds
        let mut p = cloth.positions().to_vec();
        for (i, q) in p.iter_mut().enumerate() {
            let a = (q.x.atan2(q.z) * 5.0).sin();
            q.y += 0.002 * a * ((i * 7919 % 13) as f32 / 13.0);
        }
        cloth.set_positions(&p);
        cloth.add_collider(Collider::new(
            Shape::Cylinder {
                radius: 0.09,
                half_height: 0.25,
                rounding: 0.002,
            },
            Pose::at(Vec3::new(0.0, 0.25, 0.0)),
        ));
        for _ in 0..240 {
            cloth.step(1.0 / 60.0);
        }
        cloth.drape_coefficient(r, 0.09)
    };
    let silk = dc(Fabric::SILK);
    let cotton = dc(Fabric::COTTON);
    let denim = dc(Fabric::DENIM);
    assert!(
        silk < cotton && cotton < denim,
        "silk {silk}, cotton {cotton}, denim {denim}"
    );
    // within the ranges Cusick drape testers measure for each
    assert!((0.15..0.4).contains(&silk), "silk {silk}");
    assert!((0.35..0.65).contains(&cotton), "cotton {cotton}");
    assert!((0.65..1.0).contains(&denim), "denim {denim}");
}

#[test]
fn a_flag_streams_downwind() {
    let mut cloth = Cloth::panel(
        Panel::hanging(0.9, 0.6, 18, 12, Vec3::new(0.45, 2.0, 0.0)),
        Fabric::COTTON,
    );
    cloth.pin_where(|p| p.x < 1e-4);
    cloth.settings.wind = Wind::new(Vec3::new(8.0, 0.0, 0.0), 0.3, 1.0, 1.5, 7);
    let mut xs = Vec::new();
    for f in 0..240 {
        cloth.step(1.0 / 60.0);
        if f > 120 {
            let tip = cloth.positions()[18];
            xs.push(tip.y);
        }
    }
    let mean_x = cloth.positions().iter().map(|p| p.x).sum::<f32>() / cloth.particle_count() as f32;
    assert!(mean_x > 0.35, "streams out: mean x {mean_x}");
    assert!(cloth.positions().iter().all(|p| p.is_finite()));
    // and flaps: the free bottom corner does not sit still
    let lo = xs.iter().copied().fold(f32::MAX, f32::min);
    let hi = xs.iter().copied().fold(f32::MIN, f32::max);
    assert!(hi - lo > 0.01, "flaps: {lo}..{hi}");
}

#[test]
fn pulling_against_pins_tears_only_when_tearing_is_on() {
    let run = |tearing: bool| -> (usize, usize) {
        let mut cloth = Cloth::panel(
            Panel::hanging(0.6, 0.6, 20, 20, Vec3::new(0.0, 1.0, 0.0)),
            Fabric::COTTON,
        );
        quiet(&mut cloth);
        cloth.settings.tearing = tearing;
        cloth.pin_where(|p| p.y > 1.0 - 1e-4);
        let before = cloth.triangle_count();
        let bottom = 10; // the middle of the bottom row
        cloth.grab(bottom);
        let start = cloth.positions()[bottom];
        for f in 0..60 {
            cloth.drag_to(start + Vec3::new(0.0, -0.6 * (f + 1) as f32 / 60.0, 0.0));
            cloth.step(1.0 / 60.0);
        }
        cloth.release();
        for _ in 0..30 {
            cloth.step(1.0 / 60.0);
        }
        assert!(cloth.positions().iter().all(|p| p.is_finite()));
        (before, cloth.triangle_count())
    };
    let (b, a) = run(false);
    assert_eq!(a, b);
    let (b, a) = run(true);
    assert!(a < b, "torn: {a} of {b}");
}

#[test]
fn self_collision_keeps_a_falling_sheet_from_passing_through_itself() {
    let mut cloth = Cloth::panel(
        Panel::hanging(0.5, 0.5, 20, 20, Vec3::new(0.0, 0.6, 0.0)),
        Fabric::SILK,
    );
    quiet(&mut cloth);
    cloth.settings.self_collision = true;
    // tilt it a little so it folds over rather than straight down
    let p: Vec<Vec3> = cloth
        .positions()
        .iter()
        .map(|p| Vec3::new(p.x, p.y, p.z + 0.15 * (p.y - 0.1)))
        .collect();
    cloth.set_positions(&p);
    cloth.add_collider(Collider::ground(0.0));
    for _ in 0..120 {
        cloth.step(1.0 / 60.0);
    }
    let d = cloth.settings.self_distance;
    let (pos, rest) = (cloth.positions(), cloth.rest_positions());
    let mut closest = f32::MAX;
    for i in 0..pos.len() {
        for j in i + 1..pos.len() {
            if (rest[i] - rest[j]).length() > 3.0 * d {
                closest = closest.min((pos[i] - pos[j]).length());
            }
        }
    }
    assert!(
        closest > 0.5 * d,
        "two layers {closest} apart (self distance {d})"
    );
    // it did fold onto itself: the pile is much smaller than the sheet
    assert!(cloth.projected_area(128) < 0.6 * 0.25);
}

#[test]
fn a_moving_collider_carries_cloth_by_friction() {
    let mut cloth = Cloth::panel(Panel::horizontal(0.2, 0.2, 8, 8, 0.105), Fabric::DENIM);
    quiet(&mut cloth);
    let tray = cloth.add_collider(
        Collider::new(
            Shape::Box {
                half: Vec3::new(0.3, 0.05, 0.3),
                rounding: 0.0,
            },
            Pose::at(Vec3::new(0.0, 0.05, 0.0)),
        )
        .with_friction(1.0),
    );
    for _ in 0..30 {
        cloth.step(1.0 / 60.0);
    }
    // the tray slides 10 cm along x, gently
    for f in 0..60 {
        let x = 0.1 * (f + 1) as f32 / 60.0;
        cloth
            .collider_mut(tray)
            .set_pose(Pose::at(Vec3::new(x, 0.05, 0.0)));
        cloth.step(1.0 / 60.0);
    }
    let mean = cloth.positions().iter().map(|p| p.x).sum::<f32>() / cloth.particle_count() as f32;
    assert!((mean - 0.1).abs() < 0.02, "rode along to {mean}");
}

#[test]
fn deterministic() {
    let run = || {
        let mut c = Cloth::panel(
            Panel::hanging(0.5, 0.5, 12, 12, Vec3::new(0.0, 1.0, 0.0)),
            Fabric::SILK,
        );
        c.pin_where(|p| p.y > 1.0 - 1e-4);
        c.settings.wind = Wind::new(Vec3::new(0.0, 0.0, 5.0), 0.4, 1.0, 1.0, 3);
        c.settings.self_collision = true;
        for _ in 0..60 {
            c.step(1.0 / 60.0);
        }
        c.positions()
            .iter()
            .flat_map(|p| p.to_array())
            .map(f32::to_bits)
            .collect::<Vec<_>>()
    };
    assert_eq!(run(), run());
}

#[test]
fn reset_mends_a_tear() {
    let mut cloth = Cloth::panel(
        Panel::hanging(0.4, 0.4, 10, 10, Vec3::new(0.0, 1.0, 0.0)),
        Fabric::SILK,
    );
    cloth.settings.tearing = true;
    cloth.pin_where(|p| p.y > 1.0 - 1e-4);
    let n = cloth.triangle_count();
    cloth.grab(5);
    for f in 0..30 {
        cloth.drag_to(Vec3::new(0.0, 0.6 - f as f32 * 0.03, 0.0));
        cloth.step(1.0 / 60.0);
    }
    assert!(cloth.triangle_count() < n);
    let v = cloth.topology_version();
    cloth.reset();
    assert_eq!(cloth.triangle_count(), n);
    assert_ne!(cloth.topology_version(), v);
    assert_eq!(cloth.positions(), cloth.rest_positions());
}

#[test]
fn shapes_report_distance_and_normal() {
    let cyl = Shape::Cylinder {
        radius: 1.0,
        half_height: 0.5,
        rounding: 0.0,
    };
    let (d, n) = cyl.distance(Vec3::new(2.0, 0.0, 0.0));
    assert!((d - 1.0).abs() < 1e-6 && n == Vec3::X);
    let (d, n) = cyl.distance(Vec3::new(0.0, 0.75, 0.0));
    assert!((d - 0.25).abs() < 1e-6 && n == Vec3::Y);
    let b = Shape::Box {
        half: Vec3::new(1.0, 1.0, 1.0),
        rounding: 0.1,
    };
    let (d, n) = b.distance(Vec3::new(0.0, 0.0, -0.95));
    assert!((d + 0.05).abs() < 1e-5 && n == -Vec3::Z);
    let cap = Shape::Capsule {
        half_length: 1.0,
        radius: 0.2,
    };
    let (d, _) = cap.distance(Vec3::new(0.0, 1.5, 0.0));
    assert!((d - 0.3).abs() < 1e-6);
}
