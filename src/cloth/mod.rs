//! Woven and knitted fabric: the `threers-cloth` solver, the demo's scenes,
//! and the browser binding behind `web/examples/cloth.html`.
//!
//! Small-step XPBD with orthotropic stretch (stiff along the yarns, soft on
//! the bias), discrete-shell bending from measured bending rigidity, strain
//! limits, aerodynamic drag in gusty wind, Coulomb friction against moving
//! colliders, self-collision and tearing. A [`Fabric`] is ten measured
//! numbers; the presets run from chiffon to leather, and the solver is held
//! to Peirce's cantilever, Cusick's drape coefficient and the friction angle.
//!
//! ```
//! use threers::cloth::{ClothScene, Fabric};
//!
//! // Cusick's drape tester
//! let mut scene = ClothScene::build("table", Fabric::SILK, 0.5).unwrap();
//! for _ in 0..90 {
//!     scene.step(1.0 / 60.0);
//! }
//! let dc = scene.drape_coefficient().unwrap();
//! assert!(dc > 0.0 && dc < 1.0);
//! ```

mod scenes;
#[cfg(all(target_arch = "wasm32", not(threers_no_js_bindings)))]
mod web;

pub use scenes::{ClothScene, SCENE_NAMES};
// The solver lives in its own crate, `threers-cloth`.
pub use threers_cloth::*;

use crate::core::{BufferAttribute, BufferGeometry};

/// The cloth as a mesh: positions, normals, uvs and the triangles still
/// whole.
pub fn geometry(cloth: &Cloth) -> BufferGeometry {
    let mut g = BufferGeometry::new();
    let flat = |v: &[Vec3]| v.iter().flat_map(|p| p.to_array()).collect::<Vec<f32>>();
    g.set_attribute("position", BufferAttribute::new(flat(cloth.positions()), 3));
    g.set_attribute("normal", BufferAttribute::new(flat(cloth.normals()), 3));
    g.set_attribute(
        "uv",
        BufferAttribute::new(cloth.uvs().iter().flatten().copied().collect(), 2),
    );
    g.set_index(cloth.indices());
    g
}
