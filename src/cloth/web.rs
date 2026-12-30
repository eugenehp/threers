//! [`ClothScene`] for JavaScript (`WebCloth`): built by scene and fabric
//! name, stepped a frame at a time, read back as flat arrays.

use wasm_bindgen::prelude::*;

use super::scenes::{ClothScene, SCENE_NAMES};
#[cfg(feature = "cloth-gpu")]
use std::sync::Arc;
#[cfg(feature = "cloth-gpu")]
use threers_cloth::{
    default_net,
    gpu::{GpuCloth, GpuPipelines},
};
use threers_cloth::{Fabric, Shape, Solver, Vec3};

/// Floats per collider in [`WebCloth::colliders`].
const COLLIDER_STRIDE: usize = 17;

#[wasm_bindgen]
pub struct WebCloth {
    scene: ClothScene,
    last_step_ms: f64,
    #[cfg(feature = "cloth-gpu")]
    gpu: Option<GpuCloth>,
}

/// A WebGPU device for solving on, with no canvas.
#[cfg(feature = "cloth-gpu")]
#[wasm_bindgen]
pub struct WebClothDevice {
    device: Arc<wgpu::Device>,
    queue: Arc<wgpu::Queue>,
}

/// Opens a [`WebClothDevice`]; fails where there is no WebGPU.
#[cfg(feature = "cloth-gpu")]
#[wasm_bindgen(js_name = requestClothDevice)]
pub async fn request_cloth_device() -> Result<WebClothDevice, JsError> {
    let gpu = crate::gpu::GpuContext::headless()
        .await
        .map_err(|e| JsError::new(&e))?;
    Ok(WebClothDevice {
        device: gpu.device,
        queue: gpu.queue,
    })
}

/// A GPU's word that it has finished, as a future.
#[cfg(feature = "cloth-gpu")]
#[derive(Default)]
struct Done(std::sync::Mutex<(bool, Option<std::task::Waker>)>);

#[cfg(feature = "cloth-gpu")]
impl Done {
    fn tell(&self) {
        let mut s = self.0.lock().unwrap_or_else(|e| e.into_inner());
        s.0 = true;
        if let Some(w) = s.1.take() {
            w.wake();
        }
    }
    fn poll(&self, cx: &std::task::Context<'_>) -> std::task::Poll<()> {
        let mut s = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if s.0 {
            return std::task::Poll::Ready(());
        }
        s.1 = Some(cx.waker().clone());
        std::task::Poll::Pending
    }
}

fn fabric(name: &str) -> Result<Fabric, JsError> {
    Fabric::by_name(name).ok_or_else(|| JsError::new(&format!("WebCloth: no fabric '{name}'")))
}

fn flat(v: &[Vec3]) -> Vec<f32> {
    v.iter().flat_map(|p| p.to_array()).collect()
}

#[wasm_bindgen]
impl WebCloth {
    /// A scene (`WebCloth.scenes()`) of a fabric (`WebCloth.fabrics()`),
    /// `detail` scaling its resolution (1 by default).
    #[wasm_bindgen(constructor)]
    pub fn new(scene: &str, fabric_name: &str, detail: f32) -> Result<WebCloth, JsError> {
        let f = fabric(fabric_name)?;
        let scene = ClothScene::build(scene, f, detail)
            .ok_or_else(|| JsError::new(&format!("WebCloth: no scene '{scene}'")))?;
        Ok(WebCloth {
            scene,
            last_step_ms: 0.0,
            #[cfg(feature = "cloth-gpu")]
            gpu: None,
        })
    }

    /// The scene names, as JSON.
    pub fn scenes() -> String {
        format!(
            "[{}]",
            SCENE_NAMES
                .iter()
                .map(|n| format!("\"{n}\""))
                .collect::<Vec<_>>()
                .join(",")
        )
    }

    /// The fabric presets, as JSON: name, density (kg/m²), warp, weft and
    /// shear stiffness (N/m), warp and weft bending rigidity (N·m), stretch
    /// limit, and bending length (m).
    pub fn fabrics() -> String {
        let items: Vec<String> = Fabric::ALL
            .iter()
            .map(|f| {
                format!(
                    "{{\"name\":\"{}\",\"density\":{},\"warp\":{},\"weft\":{},\"shear\":{},\"warpBending\":{:e},\"weftBending\":{:e},\"stretchLimit\":{},\"bendingLength\":{}}}",
                    f.name,
                    f.density,
                    f.warp_stiffness,
                    f.weft_stiffness,
                    f.shear_stiffness,
                    f.warp_bending,
                    f.weft_bending,
                    f.stretch_limit,
                    f.bending_length(9.81)
                )
            })
            .collect();
        format!("[{}]", items.join(","))
    }

    pub fn name(&self) -> String {
        self.scene.name.to_string()
    }

    /// Advances by `dt` seconds.
    pub fn step(&mut self, dt: f32) {
        let t0 = js_sys::Date::now();
        #[cfg(feature = "cloth-gpu")]
        if let Some(g) = &mut self.gpu {
            self.scene.step_with(dt, |cloth, dt| g.step(cloth, dt));
            self.last_step_ms = js_sys::Date::now() - t0;
            return;
        }
        self.scene.step(dt);
        self.last_step_ms = js_sys::Date::now() - t0;
    }

    /// How the cloth is solved: `xpbd`, `descent` (implicit Euler by
    /// conjugate gradient) or `nedo` (implicit Euler by a learned optimizer).
    #[wasm_bindgen(js_name = setSolver)]
    pub fn set_solver(&mut self, name: &str) -> Result<(), JsError> {
        let s = Solver::by_name(name)
            .ok_or_else(|| JsError::new(&format!("WebCloth: no solver '{name}'")))?;
        self.scene.cloth.settings.solver = s;
        #[cfg(feature = "cloth-gpu")]
        {
            self.gpu = None;
        }
        Ok(())
    }
    pub fn solver(&self) -> String {
        self.scene.cloth.settings.solver.name().to_string()
    }
    /// Optimizer iterations per time step of the implicit solvers.
    #[wasm_bindgen(js_name = setIterations)]
    pub fn set_iterations(&mut self, n: u32) {
        self.scene.cloth.settings.implicit.iterations = n.clamp(1, 100);
    }
    /// Runs the learned optimizer on `renderer`'s GPU (WebGPU compute; the
    /// cloth shows the frame before), or, with `on` false, on the CPU.
    /// Returns whether it is on the GPU now: WebGL2 has no compute.
    #[cfg(feature = "cloth-gpu")]
    #[wasm_bindgen(js_name = useGpu)]
    pub fn use_gpu(&mut self, renderer: &crate::wasm::WebRenderer, on: bool) -> bool {
        self.switch_gpu(on.then(|| renderer.device_queue()))
    }

    #[cfg(feature = "cloth-gpu")]
    fn switch_gpu(&mut self, on: Option<(Arc<wgpu::Device>, Arc<wgpu::Queue>)>) -> bool {
        self.gpu = None;
        if let Some((device, queue)) = on {
            let limits = device.limits();
            if limits.max_compute_workgroups_per_dimension == 0
                || limits.max_storage_buffers_per_shader_stage < 6
            {
                return false;
            }
            self.scene.cloth.settings.solver = Solver::Nedo;
            self.gpu = GpuPipelines::new(device, queue, default_net().width())
                .and_then(|p| GpuCloth::new(Arc::new(p), &self.scene.cloth));
        }
        self.gpu.is_some()
    }

    /// [`useGpu`](Self::use_gpu) on a device of its own: for a worker, which
    /// has no renderer to share one with.
    #[cfg(feature = "cloth-gpu")]
    #[wasm_bindgen(js_name = useGpuDevice)]
    pub fn use_gpu_device(&mut self, device: &WebClothDevice) -> bool {
        self.switch_gpu(Some((device.device.clone(), device.queue.clone())))
    }
    /// Whether the GPU still has the last steps to do: `step` now would only
    /// put more in its queue, ahead of the next picture.
    #[cfg(feature = "cloth-gpu")]
    #[wasm_bindgen(js_name = gpuBusy)]
    pub fn gpu_busy(&self) -> bool {
        self.gpu.as_ref().is_some_and(GpuCloth::busy)
    }
    /// `step` on the GPU in slices, so that drawing gets its turn between
    /// them. `beginStep(dt)`, then `await slice(n)` — about `n` iterations —
    /// until it gives `true`; the cloth then has the step's result.
    #[cfg(feature = "cloth-gpu")]
    #[wasm_bindgen(js_name = beginStep)]
    pub fn begin_step(&mut self, dt: f32) {
        if let Some(g) = &mut self.gpu {
            self.scene.step_with(dt, |cloth, dt| {
                g.begin(cloth, dt);
            });
        }
    }
    #[cfg(feature = "cloth-gpu")]
    pub fn slice(&mut self, iterations: u32) -> js_sys::Promise {
        let done = Arc::new(Done::default());
        let told = done.clone();
        let last = self
            .gpu
            .as_mut()
            .is_none_or(|g| g.slice(iterations, move || told.tell()));
        wasm_bindgen_futures::future_to_promise(async move {
            std::future::poll_fn(|cx| done.poll(cx)).await;
            Ok(JsValue::from_bool(last))
        })
    }
    /// Takes up the results of a step that `slice` has finished.
    #[cfg(feature = "cloth-gpu")]
    #[wasm_bindgen(js_name = endStep)]
    pub fn end_step(&mut self) {
        if let Some(g) = &mut self.gpu {
            g.collect(&mut self.scene.cloth);
        }
    }

    /// Edges of the cloth passing through its triangles.
    pub fn intersections(&self) -> usize {
        self.scene.cloth.intersections()
    }
    /// What an implicit solver left in its last time step: the root mean
    /// square force on a particle before the first iteration and before the
    /// last, N. Empty for XPBD, and on the GPU, which does not send it back.
    pub fn residual(&self) -> Vec<f32> {
        #[cfg(feature = "cloth-gpu")]
        if self.gpu.is_some() {
            return Vec::new();
        }
        match self.scene.cloth.implicit_stats() {
            Some(s) if self.scene.cloth.settings.solver != Solver::Xpbd => {
                vec![s.first_residual, s.residual]
            }
            _ => Vec::new(),
        }
    }

    /// Changes the fabric, the cloth staying where it is.
    #[wasm_bindgen(js_name = setFabric)]
    pub fn set_fabric(&mut self, name: &str) -> Result<(), JsError> {
        let f = fabric(name)?;
        self.scene.cloth.set_fabric(f);
        Ok(())
    }
    #[wasm_bindgen(js_name = setWind)]
    pub fn set_wind(&mut self, scale: f32) {
        self.scene.set_wind_scale(scale);
    }
    /// The wind at scale 1, m/s.
    #[wasm_bindgen(js_name = baseWindSpeed)]
    pub fn base_wind_speed(&self) -> f32 {
        self.scene.base_wind_speed()
    }
    #[wasm_bindgen(js_name = setSelfCollision)]
    pub fn set_self_collision(&mut self, on: bool) {
        self.scene.cloth.settings.self_collision = on;
    }
    #[wasm_bindgen(js_name = selfCollision)]
    pub fn self_collision(&self) -> bool {
        self.scene.cloth.settings.self_collision
    }
    #[wasm_bindgen(js_name = setTearing)]
    pub fn set_tearing(&mut self, on: bool) {
        self.scene.cloth.settings.tearing = on;
    }
    pub fn tearing(&self) -> bool {
        self.scene.cloth.settings.tearing
    }
    #[wasm_bindgen(js_name = setSubsteps)]
    pub fn set_substeps(&mut self, n: u32) {
        self.scene.cloth.settings.substeps = n.clamp(1, 64);
    }
    /// Lets every pin go.
    #[wasm_bindgen(js_name = releasePins)]
    pub fn release_pins(&mut self) {
        self.scene.cloth.release();
        self.scene.cloth.unpin_all();
    }

    pub fn positions(&self) -> Vec<f32> {
        flat(self.scene.cloth.positions())
    }
    pub fn normals(&self) -> Vec<f32> {
        flat(self.scene.cloth.normals())
    }
    pub fn uvs(&self) -> Vec<f32> {
        self.scene.cloth.uvs().iter().flatten().copied().collect()
    }
    /// Each particle's place in the weave, metres along the warp and the
    /// weft: texture coordinates at true scale.
    #[wasm_bindgen(js_name = materialCoords)]
    pub fn material_coords(&self) -> Vec<f32> {
        self.scene
            .cloth
            .material_coords()
            .iter()
            .flatten()
            .copied()
            .collect()
    }
    /// The triangles still whole; re-read when `topologyVersion` moves.
    pub fn indices(&self) -> Vec<u32> {
        self.scene.cloth.indices()
    }
    #[wasm_bindgen(js_name = topologyVersion)]
    pub fn topology_version(&self) -> u32 {
        self.scene.cloth.topology_version()
    }
    /// The pinned particles' positions, flat.
    pub fn pins(&self) -> Vec<f32> {
        let p = self.scene.cloth.positions();
        self.scene
            .cloth
            .pins()
            .iter()
            .flat_map(|&i| p[i].to_array())
            .collect()
    }

    /// The colliders, 17 floats each: kind (0 plane, 1 sphere, 2 capsule
    /// along local Y, 3 cylinder along local Y, 4 box), position, the
    /// frame's X, Y and Z axes, then the shape's sizes (plane: normal;
    /// sphere: radius; capsule: half length, radius; cylinder: radius, half
    /// height, rounding; box: half extents, rounding).
    pub fn colliders(&self) -> Vec<f32> {
        let mut out = Vec::with_capacity(self.scene.cloth.colliders().len() * COLLIDER_STRIDE);
        for c in self.scene.cloth.colliders() {
            let (kind, p) = match c.shape {
                Shape::Plane { normal } => (0.0, [normal.x, normal.y, normal.z, 0.0]),
                Shape::Sphere { radius } => (1.0, [radius, 0.0, 0.0, 0.0]),
                Shape::Capsule {
                    half_length,
                    radius,
                } => (2.0, [half_length, radius, 0.0, 0.0]),
                Shape::Cylinder {
                    radius,
                    half_height,
                    rounding,
                } => (3.0, [radius, half_height, rounding, 0.0]),
                Shape::Box { half, rounding } => (4.0, [half.x, half.y, half.z, rounding]),
            };
            let f = c.pose.frame;
            out.push(kind);
            out.extend(c.pose.position.to_array());
            out.extend(f.x.to_array());
            out.extend(f.y.to_array());
            out.extend(f.z.to_array());
            out.extend(p);
        }
        out
    }

    /// Lines drawn with the scene (a pendulum's rope), as point pairs.
    pub fn lines(&self) -> Vec<f32> {
        self.scene.lines().into_iter().flatten().collect()
    }

    /// The camera's start: eye, then target.
    pub fn camera(&self) -> Vec<f32> {
        self.scene
            .eye
            .iter()
            .chain(&self.scene.target)
            .copied()
            .collect()
    }

    /// The particle where a ray first meets the cloth, and how far along
    /// the ray: `[index, distance]`, or empty for a miss.
    pub fn pick(&self, ox: f32, oy: f32, oz: f32, dx: f32, dy: f32, dz: f32) -> Vec<f32> {
        match self
            .scene
            .cloth
            .pick(Vec3::new(ox, oy, oz), Vec3::new(dx, dy, dz))
        {
            Some((i, t)) => vec![i as f32, t],
            None => Vec::new(),
        }
    }
    pub fn grab(&mut self, i: u32) {
        if (i as usize) < self.scene.cloth.particle_count() {
            self.scene.cloth.grab(i as usize);
        }
    }
    #[wasm_bindgen(js_name = dragTo)]
    pub fn drag_to(&mut self, x: f32, y: f32, z: f32) {
        self.scene.cloth.drag_to(Vec3::new(x, y, z));
    }
    pub fn release(&mut self) {
        self.scene.cloth.release();
    }
    /// Where particle `i` is.
    pub fn particle(&self, i: u32) -> Vec<f32> {
        self.scene
            .cloth
            .positions()
            .get(i as usize)
            .map(|p| p.to_array().to_vec())
            .unwrap_or_default()
    }

    /// For a readout: particles, triangles, edges torn, largest strain,
    /// kinetic energy (J), collider contacts, self-collision pairs, seconds
    /// simulated, the last step's milliseconds, and the drape coefficient
    /// (−1 where the scene is not a drape test).
    pub fn stats(&self) -> Vec<f64> {
        let s = self.scene.cloth.stats();
        vec![
            s.particles as f64,
            s.triangles as f64,
            s.torn as f64,
            s.max_strain as f64,
            s.kinetic_energy as f64,
            s.contacts as f64,
            s.self_pairs as f64,
            self.scene.time() as f64,
            self.last_step_ms,
            self.scene.drape_coefficient().map_or(-1.0, |d| d as f64),
        ]
    }
}
