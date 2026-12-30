//! Trains the Neural Deformable Optimizer and writes its weights.
//!
//! ```text
//! cargo run --release -p threers-cloth --features train --example train_nedo -- \
//!     out.bin [steps] [width] [cpu|metal] [start.bin]
//! cargo run ... --example train_nedo -- eval weights.bin [seed]
//! ```

use std::sync::Arc;
use std::time::Instant;
use threers_cloth::train::{evaluate, train, Device, TrainConfig};
use threers_cloth::{NedoNet, Solver};

fn load(path: &str) -> NedoNet {
    NedoNet::from_bytes(&std::fs::read(path).expect(path)).expect("a weights file")
}

/// The mean, the median, and how many cloths ended worse than they started.
fn sum_up(falls: &[f32]) -> String {
    let mean = falls.iter().sum::<f32>() / falls.len() as f32;
    let worse = falls.iter().filter(|f| **f > 0.0).count();
    format!("{mean:6.2} {:6.2} {worse:5}", falls[falls.len() / 2])
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |i: usize| args.get(i).map(String::as_str);
    if arg(0) == Some("eval") {
        let net = Arc::new(load(arg(1).expect("a weights file")));
        let seed = arg(2).and_then(|s| s.parse().ok()).unwrap_or(77);
        println!(
            "log10 fall in residual on unseen cloths ({} weights)",
            net.parameter_count()
        );
        println!("            descent                 nedo");
        println!("gradients   mean median worse       mean median worse");
        for n in [6u32, 10, 20, 40, 80] {
            let d = sum_up(&evaluate(Solver::Descent, &net, n / 2, seed));
            let e = sum_up(&evaluate(Solver::Nedo, &net, n, seed));
            println!("{n:9} {d}      {e}");
        }
        return;
    }
    let out = arg(0).unwrap_or("nedo.bin").to_string();
    let mut cfg = TrainConfig::default();
    if let Some(s) = arg(1) {
        cfg.steps = s.parse().expect("steps");
    }
    if let Some(w) = arg(2) {
        cfg.width = w.parse().expect("width");
    }
    if arg(3) == Some("metal") {
        cfg.device = Device::Metal;
    }
    // e.g. LR=5e-4 ADAM=1 BATCH=16 HORIZON=64
    let var = |k: &str| std::env::var(k).ok().and_then(|v| v.parse::<f32>().ok());
    if let Some(lr) = var("LR") {
        (cfg.lr, cfg.last_lr) = (lr, lr * 1e-2);
    }
    if let Some(b) = var("BATCH") {
        (cfg.batch, cfg.pool) = (b as usize, b as usize * 3 / 2);
    }
    if let Some(h) = var("HORIZON") {
        cfg.horizon = h as u32;
    }
    cfg.adam = var("ADAM").is_some();
    let start = arg(4).map(load);
    let every = (cfg.steps / 100).max(1);
    let clock = Instant::now();
    train(&cfg, start, every, |p, net| {
        std::fs::write(&out, net.to_bytes()).expect("writable");
        let checked = (p.step / every) % 10 == 0;
        let test = if checked {
            format!(
                "  unseen, 10 iterations: {}",
                sum_up(&evaluate(Solver::Nedo, &Arc::new(net.clone()), 10, 5))
            )
        } else {
            String::new()
        };
        println!(
            "{:7}  {:6.0}s  fall {:6.2}  failures {:4}  horizon {:3}{test}",
            p.step,
            clock.elapsed().as_secs_f32(),
            p.fall,
            p.failures,
            p.horizon
        );
    });
}
