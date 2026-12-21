//! Training a reconstruction from multi-view, multi-light images, through
//! rlx's reverse-mode autodiff and optimizers.

pub mod appearance;
pub mod geometry;
pub mod residual;
mod rng;

pub use appearance::{AppearanceConfig, AppearanceTrainer};
pub use geometry::{fit_geometry, GeometryConfig, GeometryResult, SdfNet};
pub use residual::{Residual, ResidualInput};
pub use rlx::Device;

/// The device named by `name` (`cpu`, `metal`, `mlx`, `gpu`, …) if this build
/// and machine have it, else the CPU.
pub fn device_or_cpu(name: &str) -> Device {
    match name.parse::<Device>() {
        Ok(d) if rlx::is_available(d) => d,
        _ => Device::Cpu,
    }
}

#[cfg(test)]
mod smoke {
    use rlx::{grad_with_loss, DType, Device, Graph, GraphExt, Session, Shape};

    /// Volume rendering along padded rays: σ gathered from a per-cell table,
    /// transmittance by exclusive cumulative product. Gradients against
    /// finite differences.
    #[test]
    fn gathered_volume_rendering_differentiates() {
        let (r, k, n) = (2usize, 3usize, 4usize);
        let build = |param: bool| {
            let mut g = Graph::new("vr");
            let sh = Shape::new(&[n], DType::F32);
            let sigma = if param {
                g.param("sigma", sh)
            } else {
                g.input("sigma", sh)
            };
            let idx = g.input("idx", Shape::new(&[r * k], DType::F32));
            let delta = g.input("delta", Shape::new(&[r, k], DType::F32));
            let s = g.gather_(sigma, idx, 0);
            let s = g.reshape_(s, vec![r as i64, k as i64]);
            let tau = g.mul(s, delta);
            let ntau = g.neg(tau);
            let keep = g.exp(ntau);
            let t = g.cumprod_(keep, 1, true);
            let one = g.constant(1.0, DType::F32);
            let alpha = g.sub(one, keep);
            let w = g.mul(t, alpha);
            let op = g.sum(w, vec![1], false);
            let sq = g.sqrt(op);
            let loss = g.sum(sq, vec![0], false);
            g.set_outputs(vec![loss]);
            (g, sigma)
        };
        let idx = [0.0f32, 1.0, 2.0, 3.0, 1.0, 0.0];
        let delta = [0.5f32, 0.25, 0.4, 0.3, 0.2, 0.6];
        let sig = [1.0f32, 2.0, 0.5, 3.0];
        let (g, s) = build(true);
        let mut c = Session::new(Device::Cpu).compile(grad_with_loss(&g, &[s]));
        c.set_param("sigma", &sig);
        let out = c.run(&[("idx", &idx), ("delta", &delta), ("d_output", &[1.0])]);
        let (fg, _) = build(false);
        let mut f = Session::new(Device::Cpu).compile(fg);
        let mut eval =
            |sv: &[f32]| f.run(&[("sigma", sv), ("idx", &idx), ("delta", &delta)])[0][0] as f64;
        for i in 0..n {
            let mut p = sig;
            let mut m = sig;
            p[i] += 1e-2;
            m[i] -= 1e-2;
            let fd = (eval(&p) - eval(&m)) / 2e-2;
            assert!(
                (fd - out[1][i] as f64).abs() < 2e-3,
                "σ[{i}]: fd {fd} vs {}",
                out[1][i]
            );
        }
    }
}
