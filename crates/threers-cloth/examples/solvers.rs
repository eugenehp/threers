//! The cloth solvers side by side: milliseconds a frame, the largest strain
//! and self-intersections, for a sheet dropped into a pile on a ball.
//!
//! ```text
//! cargo run --release -p threers-cloth --features parallel,gpu --example solvers -- [cells]
//! ```

use threers_cloth::{Cloth, Collider, Fabric, Panel, Solver, Vec3};

/// This thread's time on a processor, s: unlike the clock on the wall it does
/// not count waiting for other programs. (Threads and the GPU are not in it.)
#[cfg(unix)]
fn busy() -> f64 {
    #[repr(C)]
    struct Time(i64, i64);
    unsafe extern "C" {
        fn clock_gettime(clock: i32, t: *mut Time) -> i32;
    }
    let mut t = Time(0, 0);
    let clock = if cfg!(target_vendor = "apple") { 16 } else { 3 };
    // SAFETY: writes one timespec, two 64-bit words on every 64-bit unix
    unsafe { clock_gettime(clock, &mut t) };
    t.0 as f64 + t.1 as f64 * 1e-9
}
#[cfg(not(unix))]
fn busy() -> f64 {
    0.0
}

fn pile(cells: usize) -> Cloth {
    let panel = Panel::hanging(0.5, 0.5, cells, cells, Vec3::new(0.0, 0.62, 0.0));
    let mut c = Cloth::panel(panel, Fabric::COTTON);
    c.settings.self_collision = true;
    c.add_collider(Collider::ground(0.0));
    c.add_collider(Collider::sphere(Vec3::new(0.0, 0.0, 0.03), 0.07));
    c
}

fn report(name: &str, mut c: Cloth, mut step: impl FnMut(&mut Cloth)) {
    let (mut worst, mut strain, mut ms, mut cpu) = (0, 0.0f32, 0.0, 0.0);
    let mut fastest = f64::MAX;
    for _ in 0..120 {
        let (t, b) = (std::time::Instant::now(), busy());
        step(&mut c);
        let wall = t.elapsed().as_secs_f64() * 1e3;
        fastest = fastest.min(wall);
        ms += wall / 120.0;
        cpu += (busy() - b) * 1e3 / 120.0;
        worst = worst.max(c.intersections());
        strain = strain.max(c.stats().max_strain);
    }
    let residual = c.implicit_stats().map_or(String::from("      -"), |s| {
        format!("{:7.4}", s.residual / s.first_residual)
    });
    println!(
        "{name:<14} {ms:8.2} {fastest:8.2} {cpu:8.2} {:9.1}% {worst:14} {residual}",
        100.0 * strain
    );
}

fn main() {
    let cells = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(30);
    println!(
        "{} particles, 120 frames of 1/60 s",
        pile(cells).particle_count()
    );
    println!("solver         ms/frame  fastest      cpu max strain  intersections residual left");
    for solver in Solver::ALL {
        let mut c = pile(cells);
        c.settings.solver = solver;
        report(solver.name(), c, |c| c.step(1.0 / 60.0));
    }
    #[cfg(feature = "gpu")]
    {
        use std::sync::Arc;
        use threers_cloth::{
            default_net,
            gpu::{GpuCloth, GpuPipelines},
        };
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
            return;
        };
        let (d, q) =
            pollster::block_on(adapter.request_device(&Default::default())).expect("a device");
        let pipes =
            GpuPipelines::new(Arc::new(d), Arc::new(q), default_net().width()).expect("pipelines");
        let mut c = pile(cells);
        c.settings.solver = Solver::Nedo;
        let mut gpu = GpuCloth::new(Arc::new(pipes), &c).expect("a matching network");
        report("nedo, gpu", c, |c| gpu.step(c, 1.0 / 60.0));
    }
}
