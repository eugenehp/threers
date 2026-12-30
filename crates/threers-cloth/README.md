# threers-cloth

Woven and knitted fabric for real time: small-step XPBD with orthotropic
stretch, discrete-shell bending, strain limits, aerodynamic wind, Coulomb
friction, self-collision and tearing, from measured fabric properties. The
core of [`threers::cloth`](https://docs.rs/threers/latest/threers/cloth/) on
its own, with no dependencies by default.

```rust
use threers_cloth::{Cloth, Collider, Fabric, Panel, Vec3, Wind};

// a linen flag on a pole, in a gusty breeze
let mut flag = Cloth::panel(Panel::hanging(0.9, 0.6, 30, 20, Vec3::new(0.45, 2.0, 0.0)), Fabric::LINEN);
flag.pin_where(|p| p.x < 1e-4);
flag.settings.wind = Wind::new(Vec3::new(6.0, 0.0, 0.0), 0.35, 1.0, 1.5, 1);
flag.add_collider(Collider::ground(0.0));
for _ in 0..60 {
    flag.step(1.0 / 60.0);
}
assert!(flag.positions().iter().all(|p| p.is_finite()));
```

A fabric is ten measured numbers ([`Fabric`]): areal density, warp and weft
tensile stiffness, in-plane shear stiffness, warp and weft bending rigidity,
strain and tear limits, friction and drag. The presets — chiffon, silk,
cotton, linen, jersey, wool, velvet, denim, canvas and leather — are real
fabrics' magnitudes, and the tests hold the solver to the textile lab's own
checks: Peirce's cantilever, Cusick's drape coefficient and the friction
angle on a slope.

`settings.solver` can also be `Solver::Descent` or `Solver::Nedo`: implicit
Euler steps by conjugate gradient, or by a small network trained to do the
optimizer's job (after the [Neural Deformable
Optimizer](https://arxiv.org/abs/2612.31513)). With self-collision on, both
cut every move so that a cloth which starts without self-intersections stays
without. The shipped network is level with conjugate gradient at equal cost,
not better, and XPBD, much the fastest, remains the default.

| feature | |
|---|---|
| `parallel` | the network and the contact search across threads (rayon) |
| `gpu` | `gpu::GpuCloth`: the learned solver as WebGPU compute (wgpu) |
| `train` | `train::train`: training the network, through [rlx](https://crates.io/crates/rlx) |
| `train-metal` | …with rlx on an Apple GPU |

The live demo is `web/examples/cloth.html` in the threers repository.
