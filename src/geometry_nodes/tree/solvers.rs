//! The image solvers and cloth generators as nodes (see
//! [`super::super::image_solvers`]), and the volume-module tools (see
//! [`super::super::volume_modules`]). A solver takes its state by `Image`
//! and gives it on, some steps later: kept by a Simulation zone it runs
//! over time.

use std::sync::Arc;

use super::super::image_solvers::{self as solve, FluidSettings};
use super::super::volume_modules as modules;
use super::{Inputs, Outputs, Socket};
use crate::cameras::{Camera, PerspectiveCamera};
use crate::compositing::Plate;
use crate::math::Vector3;

/// The most steps one node runs: a pattern grown from a seed wants a few
/// thousand.
const MAX_STEPS: i32 = 100_000;

fn out(name: &str, p: Plate) -> (String, Socket) {
    (name.to_string(), Socket::Image(Arc::new(p)))
}

fn volume(g: super::Geometry) -> Outputs {
    vec![("Volume".to_string(), Socket::Geometry(Box::new(g)))]
}

/// One channel as grey.
fn grey(p: &Plate, c: usize) -> Plate {
    let mut g = p.clone();
    for px in g.rgba.chunks_mut(4) {
        let v = px[c];
        px.copy_from_slice(&[v, v, v, 1.0]);
    }
    g
}

/// The node, if it is one of these; `None` hands it to the main table.
pub(super) fn evaluate(kind: &str, i: &Inputs) -> Option<Result<Outputs, String>> {
    let res = || {
        i.int("Resolution", 256)
            .clamp(1, super::super::image::MAX_SIZE as i32) as u32
    };
    let steps = |default: i32| i.int("Steps", default).clamp(0, MAX_STEPS) as u32;
    let blank = |n: u32| {
        let mut p = Plate::new(n, n);
        p.rgba.chunks_mut(4).for_each(|px| px[3] = 1.0);
        p
    };
    let need = |name: &str| i.image(name).ok_or_else(|| format!("no image on {name:?}"));
    Some((|| {
        Ok(match kind {
            "TuringPattern" => {
                let (feed, kill) = match i.name("Pattern", "").as_str() {
                    "" => (i.float("Feed", 0.0545), i.float("Kill", 0.062)),
                    name => {
                        solve::turing_preset(name).ok_or(format!("no such pattern {name:?}"))?
                    }
                };
                let state = match i.image("Image") {
                    Some(p) => (*p).clone(),
                    None => solve::turing_seed(
                        res(),
                        i.int("Seeds", 12).clamp(0, 10_000) as u32,
                        i.int("Seed", 0) as u32,
                    ),
                };
                let grown = solve::reaction_diffusion(
                    &state,
                    feed,
                    kill,
                    i.float("Diffusion", 1.0),
                    steps(1000),
                );
                // The state first: it is what a link with no socket named takes.
                vec![out("Image", grown.clone()), out("Pattern", grey(&grown, 1))]
            }
            "RippleSolver" => {
                let state = i
                    .image("Image")
                    .map_or_else(|| blank(res()), |p| (*p).clone());
                let drops = i.image("Drops");
                let moved = solve::ripple(
                    &state,
                    drops.as_deref(),
                    i.float("Speed", 0.5),
                    i.float("Damping", 0.01),
                    steps(1),
                );
                vec![out("Image", moved.clone()), out("Height", grey(&moved, 0))]
            }
            "FluidSolver" => {
                let dye = need("Dye")?;
                let velocity =
                    (i.image("Velocity")).map_or_else(|| blank(dye.width), |p| (*p).clone());
                let force = i.image("Force");
                let settings = FluidSettings {
                    dt: i.float("Delta Time", 1.0 / 24.0),
                    vorticity: i.float("Vorticity", 0.0),
                    drag: i.float("Drag", 0.0),
                    fade: i.float("Fade", 0.0),
                    iterations: i.int("Iterations", 40).clamp(0, 10_000) as u32,
                };
                let (dye, velocity) =
                    solve::fluid(&dye, &velocity, force.as_deref(), &settings, steps(1));
                vec![out("Dye", dye), out("Velocity", velocity)]
            }
            "Strata" => vec![out(
                "Image",
                solve::strata(
                    &*need("Height")?,
                    i.int("Layers", 8).clamp(1, 100_000) as u32,
                    i.float("Sharpness", 0.7),
                ),
            )],
            "ClipHeight" => vec![out(
                "Image",
                solve::clip(
                    &*need("Height")?,
                    i.float("Low", 0.0),
                    i.float("High", 1.0),
                    i.float("Softness", 0.0),
                ),
            )],
            "Weave" | "Knit" => {
                let count = |name: &str, d: i32| i.int(name, d).clamp(1, 4096) as u32;
                let c = if kind == "Weave" {
                    solve::weave(
                        res(),
                        count("Warp", 16),
                        count("Weft", 16),
                        i.float("Gap", 0.1),
                    )
                } else {
                    solve::knit(
                        res(),
                        count("Columns", 12),
                        count("Rows", 12),
                        i.float("Thickness", 0.2),
                    )
                };
                vec![out("Height", c.height), out("ID", c.id), out("UV", c.uv)]
            }
            // Clouds and plumes built of modules (see `volume_modules`).
            "MergeVolumes" => {
                let how = i.name("Mode", "Max");
                let how =
                    modules::Merge::from_name(&how).ok_or(format!("no such merge {how:?}"))?;
                volume(modules::merge_modules(
                    &i.geometry("Geometry"),
                    i.float("Voxel Size", 0.1),
                    how,
                )?)
            }
            "BillowVolume" => volume(modules::billow(
                &i.geometry("Volume"),
                i.float("Amplitude", 0.2),
                i.float("Scale", 1.0),
                i.int("Octaves", 4).clamp(1, 8) as u32,
                i.float("Time", 0.0),
                i.int("Seed", 0) as u32,
            )?),
            "FrustumCropVolume" => {
                let eye = i.vector("Camera", Vector3::new(0.0, 0.0, 5.0));
                let mut camera = PerspectiveCamera::new(
                    i.float("FOV", 50.0),
                    i.float("Aspect", 16.0 / 9.0),
                    i.float("Near", 0.1),
                    i.float("Far", 1000.0),
                );
                camera.position = eye;
                camera.look_at(i.vector("Target", Vector3::ZERO));
                let vp = camera.projection_matrix().multiply(&camera.view_matrix());
                volume(modules::crop_to_frustum(
                    &i.geometry("Volume"),
                    &vp,
                    i.float("Padding", 0.1),
                ))
            }
            "CoarsenVolume" => volume(modules::coarsen(
                &i.geometry("Volume"),
                i.int("Factor", 2).clamp(1, 64) as u32,
            )?),
            "PruneVolume" => volume(modules::prune_below(
                &i.geometry("Volume"),
                i.float("Threshold", 0.001),
            )),
            _ => return Err(String::new()),
        })
    })())
    .filter(|r| !matches!(r, Err(e) if e.is_empty()))
}
