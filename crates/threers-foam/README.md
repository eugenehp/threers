# threers-foam

Radiant Foam for threers, and editable subsurface scattering on it after
JADE (*Translucency Needs a Medium*, arXiv:2611.39801).

- `delaunay` — 3D Delaunay tetrahedralisation by Bowyer–Watson, with exact
  integer predicates (sites are snapped to a ±2²⁰ grid; `i128` evaluation
  behind a floating-point filter). Degenerate input (lattices, duplicates)
  is handled.
- `foam` — the Voronoi foam: cell adjacency, face polygons, cell volumes,
  and ray traversal from cell to cell through bisector planes.
- `jade` — the reconstruction model: inside cells are the medium, faces
  between inside and outside cells the surface. Rough-dielectric surface
  reflection, single scattering through the cells, and multiple scattering
  as finite-volume diffusion solved by conjugate gradients (one SPD system
  per light). σ_t, g and the per-cell albedo are independent of light and
  view, so edits re-solve rather than retrain. `export` writes the walls as a
  closed mesh with a mean free path for path tracers.
- `train` (feature `train`) — fitting all of it to multi-view, multi-light
  images through [rlx](https://github.com/MIT-RLX/rlx): a signed distance
  network on the foam (geometry), the physical parameters (appearance; the
  diffusion solve differentiated by its adjoint), and a learned correction
  over the physical terms (residual).

## Examples (in the threers crate)

<img src="../../docs/images/jade_render.jpg" width="640" alt="A translucent soap bar six ways: front-lit, back-lit at three extinctions, the inside recoloured red, and lit from inside">
<br><sub>Front-lit; back-lit with the extinction ×¼ and ×1; ×4; only the inside recoloured; a light inside the soap (<code>jade_render</code>).</sub>

```text
# Forward rendering of a foam built from a signed distance field
cargo run --release --features foam --example jade_render

# Ground truth: OLAT images path traced by threers (random-walk SSS)
cargo run --release --features foam,raytrace --example jade_dataset -- out/jade-olat

# Reconstruction, evaluation on held-out lights, edits
cargo run --release --features foam-train --example jade_train -- out/jade-olat

# The reconstruction handed to the threers path tracer, next to JADE's render
cargo run --release --features foam,raytrace --example jade_pathtrace
```

## Differences from the paper

- No Marigold depth/normal priors in the geometry stage: masks, a Lambertian
  photometric term with the network's normals, and the Eikonal term. On the
  soap bar with 12 poses the fitted surface is 25% closer to the truth than
  the visual hull it starts from.
- Near the surface the Voronoi cells straddle it, and the walls between
  inside and outside cells are a crinkled version of it (about 1.6× its
  area). Site-based values alone are noisy and biased there, so:
  - Fresnel factors use the smooth normal (mean of the corners' SDF normals);
  - the diffusion boundary leaks through each wall's area projected on it;
  - a path's medium length ends at the smooth surface, estimated from the
    tangent planes of a neighbourhood of walls, and short excursions through
    outside cells are not counted as leaving the medium;
  - each cell's diffusion source is the power the light loses crossing it
    (the cell as a prism along the light), so sources add up to what the beam
    deposits even when it decays within one cell;
  - single scattering is integrated in closed form per segment, the light
    path linear along it.
- The diffusion is finite volumes on the cells, and a source concentrated
  within a mean free path of the surface is resolved only as well as the
  cells there: against the half-space solution the exitance is 0.53 of
  analytic at σ_t·cell ≈ 1.3 and 0.70 at half that cell size. Sample the
  surface band densely for dense media (the training example uses 120,000
  sites in ±0.035); with that, a thick sphere's reflectance is flat to within
  6% up to σ_t = 40. `examples/diffusion_check.rs` and `albedo_check.rs`
  measure this; `rte_check.rs` compares slab transmission and reflection with
  a Monte Carlo transport solution (transmission within 4%).
- Ground truth from the threers path tracer needs adaptive sampling off
  (`adaptive_threshold: 0.0`, as `jade_dataset` sets it): the default stops
  a pixel lit only by rare, heavy subsurface walks before any arrives, and
  renders back-lit translucency two to three times too dark. With it off,
  the path tracer's random walk matches a Monte Carlo slab solution.
- An RGB power per light trades freely against the base colour's chroma;
  with white lights (`AppearanceConfig::grey_lights`, the default) each light
  has one grey power.
- Base colour → albedo: Chiang et al.'s random-walk inversion by default
  (`AlbedoMap::CHIANG`, what path tracers use), under which the diffusion
  model reflects 74–96% of the base colour; `AlbedoMap::self_calibrated`
  inverts this model's own thick-slab reflectance instead
  (`AppearanceConfig::self_calibrated_albedo`). On the path-traced soap the
  default recovered σ_t better (mean |log error| 0.09 against 0.14) at the
  same held-out PSNR. Neither recovers the base colour's chroma: every
  variant tried fits a greyer colour than the path tracer was given.
- Multiple scattering: the volume diffusion by default; the dipole profile
  summed over the surface (`MultipleScattering::Dipole`) for rendering and
  edits — it needs nothing of the inside, but carries no light through thin
  parts, over-reflects more against Monte Carlo and is slower here.
- Diffusion coefficient: classical `1/(3σ'_t)` by default; Grosjean's is
  available (`DiffusionModel::Grosjean`) but matched the Monte Carlo slab
  worse here.
- Training graphs run on the CPU or, with the `metal` feature, on Apple GPUs
  through rlx (about 4× faster for the graph; the diffusion solves stay on the
  CPU).
- No GPU renderer: rendering, solves and training run on the CPU with rayon.
