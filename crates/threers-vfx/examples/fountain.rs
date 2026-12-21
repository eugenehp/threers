//! A fountain that splashes on the ground, drawn in the terminal; or, with
//! `--wgsl`, the compute shader that runs the same effect on a GPU.
//!
//! cargo run -p threers-vfx --example fountain
//! cargo run -p threers-vfx --example fountain -- --wgsl > fountain.wgsl

use std::f32::consts::FRAC_PI_2;
use threers_math::{Plane, Vector3};
use threers_vfx::{
    gpu, Collider, Collision, Curve, Effect, Init, Render, Shape, Simulation, Spawn, Update,
    Velocity,
};

const COLUMNS: usize = 72;
const ROWS: usize = 22;

fn fountain() -> Effect {
    let up = Vector3::new(0.0, 1.0, 0.0);
    Effect {
        capacity: 2000,
        spawn: vec![Spawn::Rate {
            rate: 500.0,
            start: 0.0,
            duration: Some(3.0),
        }],
        init: vec![
            Init::Position(Shape::Disc {
                center: up * 0.1,
                normal: up,
                radius: 0.1,
                inner_radius: 0.0,
            }),
            Init::Velocity(Velocity::Cone {
                axis: up,
                angle: FRAC_PI_2 / 5.0,
                speed_min: 7.0,
                speed_max: 8.5,
            }),
            Init::Lifetime { min: 1.8, max: 2.6 },
            Init::Size {
                min: 0.04,
                max: 0.08,
            },
        ],
        update: vec![
            Update::Gravity(up * -9.8),
            Update::Drag {
                linear: 0.15,
                quadratic: 0.0,
            },
            Update::Collide(Collision {
                collider: Collider::Plane(Plane::new(up, 0.0)),
                restitution: 0.35,
                friction: 0.2,
                radius_scale: 0.5,
                kill: false,
            }),
            Update::SizeOverLife(Curve::linear(1.0, 0.2)),
        ],
        render: Render::default(),
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if std::env::args().any(|a| a == "--wgsl") {
        print!("{}", gpu::compile(&fountain())?.source);
        return Ok(());
    }

    let mut fountain = Simulation::new(fountain(), 42)?;
    let dt = 1.0 / 60.0;
    for frame in 1..=300 {
        let report = fountain.step(dt)?;
        if ![30, 90, 240].contains(&frame) {
            continue;
        }
        // Seen from the side: how many particles fall in each cell.
        let mut cells = [[0usize; COLUMNS]; ROWS];
        for (_, p) in fountain.particles().iter() {
            let column = (p.position.x / 8.0 + 0.5) * COLUMNS as f32;
            let row = (1.0 - p.position.y / 4.0) * (ROWS - 1) as f32;
            if column >= 0.0 && row >= 0.0 {
                let cell = cells
                    .get_mut(row as usize)
                    .and_then(|r| r.get_mut(column as usize));
                if let Some(cell) = cell {
                    *cell += 1;
                }
            }
        }
        for row in cells {
            let shade = |n: usize| [' ', '.', ':', 'o', 'O', '@'][n.min(5)];
            println!("{}", row.map(shade).iter().collect::<String>().trim_end());
        }
        println!("{}", "=".repeat(COLUMNS));
        println!(
            "{:.1} s: {} alive, {} born so far\n",
            fountain.time(),
            report.alive,
            fountain.emitted()
        );
    }
    Ok(())
}
