# threers-vfx

Particle effects for threers as module graphs: one description, simulated on
the CPU or compiled to a WGSL compute kernel.

An effect is plain data — when particles are born (rate, burst), what they are
born with (position shapes, velocity, lifetime, colour, size), what happens to
them each step (gravity, drag, curl-noise turbulence, vortex, attractor,
collisions with planes and spheres, kill volumes, colour and size over life)
and how they are drawn (billboard, stretched, ribbon). The CPU back end is
deterministic from a seed and emits at the same instants whatever the frame
rate; the GPU back end writes the same formulas as a compute shader over a
storage buffer, and the tests run that shader's functions against the CPU's.

```rust
use threers_math::{Plane, Vector3};
use threers_vfx::*;

// Sparks: a fountain from the origin that falls, bounces and fades.
let effect = Effect {
    capacity: 2048,
    spawn: vec![Spawn::Rate { rate: 400.0, start: 0.0, duration: None }],
    init: vec![
        Init::Velocity(Velocity::Cone { axis: Vector3::UP, angle: 0.4, speed_min: 3.0, speed_max: 6.0 }),
        Init::Lifetime { min: 1.0, max: 2.0 },
        Init::Size { min: 0.02, max: 0.05 },
    ],
    update: vec![
        Update::Gravity(Vector3::new(0.0, -9.81, 0.0)),
        Update::Drag { linear: 0.2, quadratic: 0.0 },
        Update::Collide(Collision {
            collider: Collider::Plane(Plane::new(Vector3::UP, 0.0)),
            restitution: 0.5,
            friction: 0.2,
            radius_scale: 0.5,
            kill: false,
        }),
        Update::ColorOverLife(Gradient::linear([1.0, 0.8, 0.3, 1.0], [1.0, 0.1, 0.0, 0.0])),
    ],
    render: Render { mode: RenderMode::Stretched { velocity_scale: 0.02 }, ..Render::default() },
};

// On the CPU: step it, read the particles, build triangles.
let mut sim = Simulation::new(effect.clone(), 42)?;
for _ in 0..120 {
    sim.step(1.0 / 60.0)?;
}
assert_eq!(sim.emitted(), 800); // 400 a second for two seconds, at any frame rate
assert!(sim.particles().iter().all(|(_, p)| p.position.y >= 0.0)); // none under the floor

let camera = render::Camera { position: Vector3::new(0.0, 1.0, 5.0), right: Vector3::RIGHT, up: Vector3::UP };
let mesh = render::build(&effect.render, sim.particles().iter().map(|(_, p)| p), &camera);
assert_eq!(mesh.indices.len(), 6 * sim.particles().alive() as usize);

// On the GPU: the same effect as a compute shader, and each frame's uniforms.
let kernel = gpu::compile(&effect)?;
assert!(kernel.source.contains("fn vfx_update"));
let mut clock = SpawnClock::new(&effect.spawn);
let uniforms = kernel.params(&clock.advance(1.0 / 60.0), 42);
assert_eq!(uniforms.len(), kernel.params_size());
# Ok::<(), Box<dyn std::error::Error>>(())
```

The crate has no dependency on wgpu: it produces shader text and buffer
contents, and the caller creates the pipeline. `gpu`'s module documentation
lists the bindings.

## Example

`cargo run -p threers-vfx --example fountain` draws a fountain in the terminal, or with `-- --wgsl` prints its compute shader.
