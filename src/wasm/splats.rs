//! Gaussian splats (`threers::splats`) from JavaScript: a captured scene's file
//! added to a `WebScene`, kept sorted for the camera by every render.

use wasm_bindgen::prelude::*;

use super::{CameraInner, WebCamera, WebObjectHandle, WebScene};
use crate::core::ObjectId;
use crate::math::{Color, Matrix4, Ray, Vector3};
use crate::splats::{
    splat_group, DepthSort, GaussianSplats, SplatAction, SplatEdit, SplatOptions, SplatShape,
    SplatSorter, MAX_SPLAT_EDITS,
};

/// A splat object of a `WebScene`: its sorter, `splatFrame`'s centre and
/// radius, and its sets' shapes without their higher bands, for picking.
pub(crate) struct SplatEntry {
    id: ObjectId,
    sorter: SplatSorter,
    frame: [f32; 4],
    sets: Vec<GaussianSplats>,
}

/// Floats an edit takes in `setSplatEdits`.
const EDIT_FLOATS: usize = 13;

/// Whether this tab's renderer is on WebGPU, which runs compute passes:
/// splats are then projected and sorted on the GPU.
fn webgpu() -> bool {
    #[cfg(target_arch = "wasm32")]
    {
        super::SHARED_BROWSER_BACKEND.with(|b| *b.borrow() == Some(wgpu::Backend::BrowserWebGpu))
    }
    #[cfg(not(target_arch = "wasm32"))]
    false
}

/// What a storage slot may hold on this tab's WebGPU device, which asks for
/// all the adapter allows; the 128 MiB floor before a renderer has made one,
/// and on WebGL2 (whose float textures the floor fits).
fn storage_limit() -> u64 {
    #[cfg(target_arch = "wasm32")]
    {
        let webgpu = super::SHARED_BROWSER_BACKEND
            .with(|b| *b.borrow() == Some(wgpu::Backend::BrowserWebGpu));
        if webgpu
            && let Some(limit) = super::SHARED_BROWSER_GPU.with(|g| {
                g.borrow()
                    .as_ref()
                    .map(|(d, _)| d.limits().max_storage_buffer_binding_size)
            })
        {
            return limit;
        }
    }
    crate::splats::DEFAULT_MAX_STORAGE_BYTES
}

#[wasm_bindgen]
impl WebScene {
    /// Add the splats in a file's bytes: the reference trainer's PLY (plain
    /// or chunk-compressed), Niantic's `.spz`, PlayCanvas's SOG, or the
    /// 32-byte-a-splat `.splat` format, told apart by their first bytes.
    /// `.spz` is `y` up; the others are usually `y` down, as trainers write
    /// them. `maxShDegree` (default 3) caps the view-dependent colour
    /// uploaded; `castShadows` (default false) casts each splat's core from
    /// directional and spot lights. As many splats as the WebGPU device
    /// binds (made by a `WebRenderer` first), else about 2.1 million. The
    /// renderer sorts them for its camera on every `render`.
    #[wasm_bindgen(js_name = addSplats)]
    pub fn add_splats(
        &mut self,
        bytes: &[u8],
        max_sh_degree: Option<u32>,
        cast_shadows: Option<bool>,
    ) -> Result<WebObjectHandle, JsError> {
        let splats = GaussianSplats::from_bytes(bytes)?;
        self.add_sets(vec![splats], max_sh_degree, cast_shadows)
    }

    /// Add several files' splats as one object, sorted together, so that
    /// sets placed through one another interleave splat by splat (separate
    /// `addSplats` objects are each sorted alone). Set `k` is part `k`,
    /// placed by `setSplatPartMatrix`. Options as `addSplats`.
    #[wasm_bindgen(js_name = addSplatGroup)]
    pub fn add_splat_group(
        &mut self,
        files: Vec<js_sys::Uint8Array>,
        max_sh_degree: Option<u32>,
        cast_shadows: Option<bool>,
    ) -> Result<WebObjectHandle, JsError> {
        let sets = files
            .iter()
            .map(|f| GaussianSplats::from_bytes(&f.to_vec()))
            .collect::<Result<Vec<_>, _>>()?;
        self.add_sets(sets, max_sh_degree, cast_shadows)
    }

    /// Where to aim a camera at the splats of `handle`, in their own (object)
    /// space: `[x, y, z, distance]` — the per-axis median of their centres
    /// (trained scenes have far-flung outliers that would drag a box's centre
    /// off), and how far from it to look from. For a scanned object, far
    /// enough to see all of it; for a captured scene, whose background
    /// stretches far past its subject, close, among where its cameras were —
    /// from outside, a scene shows the floaters its training never had to
    /// clear. For a group, its first set's. Empty for a handle that is not a
    /// splat object.
    #[wasm_bindgen(js_name = splatFrame)]
    pub fn splat_frame(&self, handle: &WebObjectHandle) -> Vec<f32> {
        self.entry(handle)
            .map_or_else(Vec::new, |e| e.frame.to_vec())
    }

    /// Place part `part` of the group `handle` within it: `matrix`, 16
    /// floats column by column (three.js `Matrix4.elements`). Throws for a
    /// handle that is not a splat object or a part it does not have.
    #[wasm_bindgen(js_name = setSplatPartMatrix)]
    pub fn set_splat_part_matrix(
        &mut self,
        handle: &WebObjectHandle,
        part: u32,
        matrix: &[f32],
    ) -> Result<(), JsError> {
        let e = self.entry_mut(handle)?;
        let elements: [f32; 16] = matrix
            .try_into()
            .map_err(|_| JsError::new("a matrix is 16 floats"))?;
        if part as usize >= e.sorter.parts() {
            return Err(JsError::new(&format!("no part {part}")));
        }
        e.sorter
            .set_part_matrix(part as usize, &Matrix4 { elements });
        Ok(())
    }

    /// How far each splat of `handle` (a splat object or a stream) reaches,
    /// in standard deviations: 3 by default, as the reference draws; lower
    /// fades each one out sooner and covers far fewer pixels, the cheapest
    /// way to hold a frame rate (2.5 drew a captured scene about a third
    /// faster). Seen by the next `render`.
    #[wasm_bindgen(js_name = setSplatMaxStdDev)]
    pub fn set_splat_max_std_dev(&mut self, handle: &WebObjectHandle, max_std_dev: f32) {
        if let Some(e) = self.splat_sorters.iter_mut().find(|e| e.id == handle.id) {
            e.sorter.set_max_std_dev(max_std_dev);
        } else if let Some(s) = self.stream_mut(handle) {
            s.set_max_std_dev(max_std_dev);
        }
    }

    /// Draw at most `budget` of the splats of `handle`, those that matter
    /// most from the camera (near and solid before far and faint), or all of
    /// them for `undefined`. Each sort then also ranks them, a few
    /// milliseconds a million, whenever the camera moves.
    #[wasm_bindgen(js_name = setSplatBudget)]
    pub fn set_splat_budget(
        &mut self,
        handle: &WebObjectHandle,
        budget: Option<u32>,
    ) -> Result<(), JsError> {
        self.entry_mut(handle)?
            .sorter
            .set_budget(budget.map(|b| b as usize));
        Ok(())
    }

    /// Hide or recolour regions of the splats of `handle`: up to four edits,
    /// 13 floats each — the shape (1 a sphere, 2 an axis-aligned box);
    /// whether it applies outside (1) rather than in (0); its centre `x, y,
    /// z`; its radius, or its half size `x, y, z` (a sphere reads only the
    /// first); the softness of its edge; then -1 to hide, or a tint amount
    /// 0..1 followed by the tint's `r, g, b`. In the object's own space. An
    /// empty array clears them. Hidden splats are not picked.
    #[wasm_bindgen(js_name = setSplatEdits)]
    pub fn set_splat_edits(
        &mut self,
        handle: &WebObjectHandle,
        edits: &[f32],
    ) -> Result<(), JsError> {
        let parsed = parse_edits(edits)?;
        self.entry_mut(handle)?.sorter.set_edits(&parsed);
        Ok(())
    }

    /// The nearest splat of `handle` the world-space ray from `origin` along
    /// `direction` passes through at `minAlpha` (default 0.5) or more:
    /// `[index, part, distance, x, y, z]`, the point where its density peaks
    /// on the ray. Empty for no hit, or a handle that is not a splat object.
    /// A pass over every splat: for a click, not every frame.
    #[wasm_bindgen(js_name = pickSplat)]
    #[allow(clippy::too_many_arguments)]
    pub fn pick_splat(
        &mut self,
        handle: &WebObjectHandle,
        ox: f32,
        oy: f32,
        oz: f32,
        dx: f32,
        dy: f32,
        dz: f32,
        min_alpha: Option<f32>,
    ) -> Vec<f32> {
        let Some(k) = self.splat_sorters.iter().position(|e| e.id == handle.id) else {
            return Vec::new();
        };
        let e = &self.splat_sorters[k];
        let sets: Vec<&GaussianSplats> = e.sets.iter().collect();
        let ray = Ray {
            origin: Vector3::new(ox, oy, oz),
            direction: Vector3::new(dx, dy, dz),
        };
        e.sorter
            .raycast(
                &mut self.inner,
                handle.id,
                &sets,
                &ray,
                min_alpha.unwrap_or(0.5),
            )
            .map_or_else(Vec::new, |h| {
                vec![
                    h.index as f32,
                    h.part as f32,
                    h.distance,
                    h.point.x,
                    h.point.y,
                    h.point.z,
                ]
            })
    }

    /// Write the depth of the splats of `handle` where their opacity
    /// reaches `threshold` (default 0.5), for what reads depth afterwards —
    /// depth of field, ambient occlusion, a transparent mesh behind. A second
    /// pass over the splats. The twin object it adds under `handle` is
    /// returned, to remove again.
    #[wasm_bindgen(js_name = addSplatDepth)]
    pub fn add_splat_depth(
        &mut self,
        handle: &WebObjectHandle,
        threshold: Option<f32>,
    ) -> Result<WebObjectHandle, JsError> {
        let twin = self
            .entry(handle)
            .ok_or_else(|| JsError::new("not a splat object"))?
            .sorter
            .depth_object(threshold.unwrap_or(0.5));
        let id = self.inner.add_to(handle.id, twin);
        Ok(WebObjectHandle { id })
    }

    /// Leave sorting to the page: `render` stops sorting the splats, and the
    /// order comes from [`setSplatOrder`](Self::set_splat_order) — from a
    /// `WebSplatSort` in a worker, given [`splatCentres`](Self::splat_centres)
    /// once and [`splatViewAxis`](Self::splat_view_axis) each frame (for a
    /// group, [`splatPartEnds`](Self::splat_part_ends) and
    /// [`splatViewPlanes`](Self::splat_view_planes)), so the thread that
    /// renders never waits on a sort. `false` (the default) sorts on every
    /// `render`. A budget applies only to the sorts `render` makes.
    #[wasm_bindgen(js_name = setSplatsSortedElsewhere)]
    pub fn set_splats_sorted_elsewhere(&mut self, on: bool) {
        self.splats_sorted_elsewhere = on;
    }

    /// The centres of the splats of `handle`, for a `WebSplatSort`: every
    /// `x`, then every `y`, then every `z`. Empty for a handle that is not a
    /// splat object.
    #[wasm_bindgen(js_name = splatCentres)]
    pub fn splat_centres(&self, handle: &WebObjectHandle) -> Vec<f32> {
        self.entry(handle)
            .map_or_else(Vec::new, |e| e.sorter.centres().concat())
    }

    /// Where each part of the group `handle` ends among its centres, for
    /// `WebSplatSort.setParts`. Empty for a handle that is not a splat
    /// object.
    #[wasm_bindgen(js_name = splatPartEnds)]
    pub fn splat_part_ends(&self, handle: &WebObjectHandle) -> Vec<u32> {
        self.entry(handle).map_or_else(Vec::new, |e| {
            e.sorter.part_ends().iter().map(|&n| n as u32).collect()
        })
    }

    /// The axis to sort the splats of `handle` along for `camera`: the unit
    /// view direction in their own space, `[x, y, z]`. Empty for a handle that
    /// is not a splat object, or a degenerate view. For a group of several
    /// parts, or one whose part has moved, use `splatViewPlanes`.
    #[wasm_bindgen(js_name = splatViewAxis)]
    pub fn splat_view_axis(&mut self, handle: &WebObjectHandle, camera: &WebCamera) -> Vec<f32> {
        if self.entry(handle).is_none() {
            return Vec::new();
        }
        let axis = match &camera.inner {
            CameraInner::Perspective(c) => SplatSorter::view_axis(&mut self.inner, handle.id, c),
            CameraInner::Orthographic(c) => SplatSorter::view_axis(&mut self.inner, handle.id, c),
        };
        axis.map_or_else(Vec::new, |a| a.to_vec())
    }

    /// The planes to sort each part of the splats of `handle` along for
    /// `camera`, four floats a part, for `WebSplatSort.sortPlanesInto`.
    /// Empty for a handle that is not a splat object.
    #[wasm_bindgen(js_name = splatViewPlanes)]
    pub fn splat_view_planes(&mut self, handle: &WebObjectHandle, camera: &WebCamera) -> Vec<f32> {
        let Some(k) = self.splat_sorters.iter().position(|e| e.id == handle.id) else {
            return Vec::new();
        };
        let sorter = &self.splat_sorters[k].sorter;
        let planes = match &camera.inner {
            CameraInner::Perspective(c) => sorter.view_planes(&mut self.inner, handle.id, c),
            CameraInner::Orthographic(c) => sorter.view_planes(&mut self.inner, handle.id, c),
        };
        planes.map_or_else(Vec::new, |p| p.concat())
    }

    /// Draw the splats of `handle` in `order` — what a `WebSplatSort` made,
    /// one index a splat, back to front. Throws for an order of the wrong
    /// length or a handle that is not a splat object.
    #[wasm_bindgen(js_name = setSplatOrder)]
    pub fn set_splat_order(
        &mut self,
        handle: &WebObjectHandle,
        order: Vec<f32>,
    ) -> Result<(), JsError> {
        let sorter = &mut self.entry_mut(handle)?.sorter;
        if order.len() != sorter.order().len() {
            return Err(JsError::new(&format!(
                "an order of {} for {} splats",
                order.len(),
                sorter.order().len()
            )));
        }
        sorter.set_order(order);
        Ok(())
    }

    /// Stream a streamed SOG: `metaJson` is its `lod-meta.json`. Each
    /// `render` then picks the detail every part of the scene needs from the
    /// camera and draws what has loaded; fetch the files
    /// [`splatStreamWanted`](Self::splat_stream_wanted) lists (paths from
    /// [`splatStreamPath`](Self::splat_stream_path), relative to the
    /// `lod-meta.json`) and hand them over with
    /// [`splatStreamProvide`](Self::splat_stream_provide). `capacity` is the
    /// most splats drawn at once (default 2 million, or what the WebGPU
    /// device binds if less), `pixelSpacing` how far apart on screen a part's
    /// splats may lie before finer detail is loaded (default 2), and
    /// `maxShDegree` the view-dependent colour kept (default 3).
    #[wasm_bindgen(js_name = addSplatStream)]
    pub fn add_splat_stream(
        &mut self,
        meta_json: &[u8],
        capacity: Option<u32>,
        pixel_spacing: Option<f32>,
        max_sh_degree: Option<u32>,
    ) -> Result<WebObjectHandle, JsError> {
        let meta = crate::splats::LodMeta::from_json(meta_json)?;
        let limit = storage_limit();
        let degree = max_sh_degree.unwrap_or(3);
        // what one slot costs in the larger of the two storage slots
        let fits = (limit / (crate::splats::STREAM_SLOT_BYTES as u64)).saturating_sub(1) as usize;
        let options = crate::splats::StreamOptions {
            splat: SplatOptions {
                max_sh_degree: degree,
                max_storage_bytes: limit,
                ..Default::default()
            },
            capacity: capacity.map_or(2_000_000usize.min(fits), |c| c as usize),
            pixel_spacing: pixel_spacing.unwrap_or(2.0),
            ..Default::default()
        };
        let (object, stream) = crate::splats::SplatStream::new(meta, options)?;
        let id = self.inner.add(object);
        self.splat_streams.push((id, stream));
        Ok(WebObjectHandle { id })
    }

    /// The files the stream `handle` wants loaded, most wanted first, as of
    /// the last `render`: indices for `splatStreamPath` and
    /// `splatStreamProvide`. Each is listed once; one that fails to load is
    /// reported with `splatStreamFailed`. Empty for a handle that is not a
    /// stream.
    #[wasm_bindgen(js_name = splatStreamWanted)]
    pub fn splat_stream_wanted(&mut self, handle: &WebObjectHandle) -> Vec<u32> {
        self.stream_mut(handle).map_or_else(Vec::new, |s| {
            s.wanted().into_iter().map(|f| f as u32).collect()
        })
    }

    /// The path of file `file` of the stream `handle`, relative to its
    /// `lod-meta.json`: a SOG's `meta.json`, whose images lie beside it
    /// (`splatSogFiles` names them). Empty for no such file.
    #[wasm_bindgen(js_name = splatStreamPath)]
    pub fn splat_stream_path(&self, handle: &WebObjectHandle, file: u32) -> String {
        self.splat_streams
            .iter()
            .find(|(id, _)| *id == handle.id)
            .and_then(|(_, s)| s.meta().files().get(file as usize).map(|p| p.to_string()))
            .unwrap_or_default()
    }

    /// Hand file `file` of the stream `handle` over: `names[k]` and
    /// `bytes[k]` for its `meta.json` and each image it names. Drawn from the
    /// next `render`. Throws if it does not decode, and the stream does not
    /// ask for it again.
    #[wasm_bindgen(js_name = splatStreamProvide)]
    pub fn splat_stream_provide(
        &mut self,
        handle: &WebObjectHandle,
        file: u32,
        names: Vec<String>,
        bytes: Vec<js_sys::Uint8Array>,
    ) -> Result<(), JsError> {
        if names.len() != bytes.len() {
            return Err(JsError::new("a name for each file's bytes"));
        }
        let members: Vec<(String, Vec<u8>)> = names
            .into_iter()
            .zip(bytes.iter().map(|b| b.to_vec()))
            .collect();
        let stream = self
            .stream_mut(handle)
            .ok_or_else(|| JsError::new("not a splat stream"))?;
        if file as usize >= stream.meta().files().len() {
            return Err(JsError::new(&format!("no file {file}")));
        }
        stream.provide(file as usize, &members)?;
        Ok(())
    }

    /// File `file` of the stream `handle` could not be fetched: ask for it
    /// again (`retry`) or never.
    #[wasm_bindgen(js_name = splatStreamFailed)]
    pub fn splat_stream_failed(&mut self, handle: &WebObjectHandle, file: u32, retry: bool) {
        if let Some(s) = self.stream_mut(handle)
            && (file as usize) < s.meta().files().len()
        {
            s.failed(file as usize, retry);
        }
    }

    /// The images a SOG's `meta.json` names, to fetch beside it.
    #[wasm_bindgen(js_name = splatSogFiles)]
    pub fn splat_sog_files(meta_json: &[u8]) -> Result<Vec<String>, JsError> {
        Ok(crate::splats::sog_file_names(meta_json)?)
    }

    /// The stream `handle` as it stands: `[drawn, loading, minX, minY, minZ,
    /// maxX, maxY, maxZ]` and then how many of its leaves draw each level,
    /// finest first, and how many draw nothing yet. Empty for a handle that
    /// is not a stream.
    #[wasm_bindgen(js_name = splatStreamState)]
    pub fn splat_stream_state(&self, handle: &WebObjectHandle) -> Vec<f32> {
        let Some((_, s)) = self.splat_streams.iter().find(|(id, _)| *id == handle.id) else {
            return Vec::new();
        };
        let (lo, hi) = s.meta().bounds();
        let mut out = vec![
            s.drawn() as f32,
            s.loading() as f32,
            lo.x,
            lo.y,
            lo.z,
            hi.x,
            hi.y,
            hi.z,
        ];
        out.extend(s.levels_drawn().iter().map(|&n| n as f32));
        out
    }

    /// Hide or recolour regions of the stream `handle`, as `setSplatEdits`.
    #[wasm_bindgen(js_name = setSplatStreamEdits)]
    pub fn set_splat_stream_edits(
        &mut self,
        handle: &WebObjectHandle,
        edits: &[f32],
    ) -> Result<(), JsError> {
        let parsed = parse_edits(edits)?;
        self.stream_mut(handle)
            .ok_or_else(|| JsError::new("not a splat stream"))?
            .set_edits(&parsed);
        Ok(())
    }

    /// Whether the splats of `handle` are projected and sorted on the GPU, as
    /// they are on WebGPU: then the page has nothing to sort, and
    /// `setSplatOrder` is ignored. False for a handle that is not a splat
    /// object.
    #[wasm_bindgen(js_name = splatsSortedOnGpu)]
    pub fn splats_sorted_on_gpu(&self, handle: &WebObjectHandle) -> bool {
        self.entry(handle).is_some_and(|e| e.sorter.sorted_on_gpu())
    }

    /// How many splats the scene's splat objects hold between them.
    #[wasm_bindgen(js_name = splatCount)]
    pub fn splat_count(&self) -> u32 {
        self.splat_sorters
            .iter()
            .map(|e| e.sorter.order().len() as u32)
            .sum()
    }
}

impl WebScene {
    fn stream_mut(&mut self, handle: &WebObjectHandle) -> Option<&mut crate::splats::SplatStream> {
        self.splat_streams
            .iter_mut()
            .find(|(id, _)| *id == handle.id)
            .map(|(_, s)| s)
    }

    fn entry(&self, handle: &WebObjectHandle) -> Option<&SplatEntry> {
        self.splat_sorters.iter().find(|e| e.id == handle.id)
    }

    fn entry_mut(&mut self, handle: &WebObjectHandle) -> Result<&mut SplatEntry, JsError> {
        self.splat_sorters
            .iter_mut()
            .find(|e| e.id == handle.id)
            .ok_or_else(|| JsError::new("not a splat object"))
    }

    fn add_sets(
        &mut self,
        sets: Vec<GaussianSplats>,
        max_sh_degree: Option<u32>,
        cast_shadows: Option<bool>,
    ) -> Result<WebObjectHandle, JsError> {
        let options = SplatOptions {
            max_sh_degree: max_sh_degree.unwrap_or(3),
            max_storage_bytes: storage_limit(),
            cast_shadows: cast_shadows.unwrap_or(false),
            gpu_sort: webgpu(),
            ..Default::default()
        };
        let refs: Vec<&GaussianSplats> = sets.iter().collect();
        let (object, sorter) = splat_group(&refs, &options)?;
        let frame = sets.first().map_or([0.0; 4], frame);
        let id = self.inner.add(object);
        // Kept for picking, without the bands it does not need.
        let sets = sets
            .into_iter()
            .map(|mut s| {
                s.truncate_sh(0);
                s
            })
            .collect();
        self.splat_sorters.push(SplatEntry {
            id,
            sorter,
            frame,
            sets,
        });
        Ok(WebObjectHandle { id })
    }

    /// Order every splat object back to front for `camera`; a no-op for one
    /// whose view has not changed in a way that changes its order. Objects
    /// removed from the scene are forgotten.
    pub(crate) fn sort_splats<C: crate::cameras::Camera + ?Sized>(
        &mut self,
        camera: &C,
        viewport_height: f32,
    ) {
        let scene = &mut self.inner;
        self.splat_streams
            .retain(|(id, _)| scene.get(*id).is_some());
        for (id, stream) in &mut self.splat_streams {
            stream.update(scene, *id, camera, viewport_height);
        }
        if self.splat_sorters.is_empty() || self.splats_sorted_elsewhere {
            return;
        }
        let scene = &mut self.inner;
        self.splat_sorters.retain(|e| scene.get(e.id).is_some());
        for e in &mut self.splat_sorters {
            e.sorter.update(scene, e.id, camera);
        }
    }
}

/// `setSplatEdits`' floats as edits.
fn parse_edits(edits: &[f32]) -> Result<Vec<SplatEdit>, JsError> {
    if !edits.len().is_multiple_of(EDIT_FLOATS) || edits.len() / EDIT_FLOATS > MAX_SPLAT_EDITS {
        return Err(JsError::new(&format!(
            "up to {MAX_SPLAT_EDITS} edits of {EDIT_FLOATS} floats each"
        )));
    }
    edits
        .as_chunks::<EDIT_FLOATS>()
        .0
        .iter()
        .map(|e| {
            let centre = Vector3::new(e[2], e[3], e[4]);
            let shape = match e[0] as u32 {
                1 => SplatShape::Sphere {
                    centre,
                    radius: e[5],
                },
                2 => SplatShape::Box {
                    centre,
                    half_size: Vector3::new(e[5], e[6], e[7]),
                },
                k => return Err(JsError::new(&format!("shape {k}: 1 a sphere, 2 a box"))),
            };
            let action = if e[9] < 0.0 {
                SplatAction::Hide
            } else {
                SplatAction::Tint {
                    color: Color::new(e[10], e[11], e[12]),
                    amount: e[9],
                }
            };
            Ok(SplatEdit {
                shape,
                action,
                outside: e[1] != 0.0,
                softness: e[8],
            })
        })
        .collect::<Result<Vec<_>, _>>()
}

/// `[x, y, z, distance]` for `splatFrame`.
fn frame(splats: &GaussianSplats) -> [f32; 4] {
    let (c, distance) = splats.framing();
    [c.x, c.y, c.z, distance]
}

/// The splat sort on its own, for a Worker: made once from
/// `WebScene.splatCentres`, then asked for an order per view axis
/// (`WebScene.splatViewAxis`), which goes back to the renderer's thread for
/// `WebScene.setSplatOrder`. The radix sort of `threers-splat-sort`, its
/// keys in SIMD where the package was built with it.
#[wasm_bindgen]
pub struct WebSplatSort {
    sort: DepthSort,
    order: Vec<f32>,
}

#[wasm_bindgen]
impl WebSplatSort {
    /// From `centres` as `splatCentres` gives them: every `x`, `y`, `z`.
    #[wasm_bindgen(constructor)]
    pub fn new(centres: &[f32]) -> Result<WebSplatSort, JsError> {
        if centres.len() % 3 != 0 {
            return Err(JsError::new("centres come as three equal columns"));
        }
        let n = centres.len() / 3;
        let (x, rest) = centres.split_at(n);
        let (y, z) = rest.split_at(n);
        Ok(Self {
            sort: DepthSort::from_columns(x.to_vec(), y.to_vec(), z.to_vec()),
            order: Vec::new(),
        })
    }

    /// The order for view axis `(x, y, z)`: splat indices as floats, back
    /// to front.
    pub fn sort(&mut self, x: f32, y: f32, z: f32) -> Vec<f32> {
        self.sort.sort([x, y, z]);
        self.sort.order_f32(&mut self.order);
        self.order.clone()
    }

    /// [`sort`](Self::sort) into `out` (one float a splat), allocating
    /// nothing on the JavaScript side: hand the same buffers back and forth
    /// between threads, and a frame's sort makes no garbage to collect.
    /// Throws for an `out` of the wrong length.
    #[wasm_bindgen(js_name = sortInto)]
    pub fn sort_into(&mut self, x: f32, y: f32, z: f32, out: &mut [f32]) -> Result<(), JsError> {
        if out.len() != self.sort.len() {
            return Err(JsError::new(&format!(
                "an order buffer of {} for {} splats",
                out.len(),
                self.sort.len()
            )));
        }
        self.sort.sort([x, y, z]);
        for (o, &i) in out.iter_mut().zip(self.sort.order()) {
            *o = i as f32;
        }
        Ok(())
    }

    /// Split the centres into parts ending at `ends`, as
    /// `WebScene.splatPartEnds` gives them, for `sortPlanesInto`. Throws if
    /// they do not rise to the number of splats.
    #[wasm_bindgen(js_name = setParts)]
    pub fn set_parts(&mut self, ends: &[u32]) -> Result<(), JsError> {
        let ends: Vec<usize> = ends.iter().map(|&e| e as usize).collect();
        if ends.last() != Some(&self.sort.len()) || ends.windows(2).any(|w| w[0] > w[1]) {
            return Err(JsError::new("part ends must rise to the number of splats"));
        }
        self.sort.set_parts(&ends);
        Ok(())
    }

    /// [`sortInto`](Self::sort_into) for a group: each part along its plane
    /// from `WebScene.splatViewPlanes`, four floats a part. Throws for the
    /// wrong number of planes or an `out` of the wrong length.
    #[wasm_bindgen(js_name = sortPlanesInto)]
    pub fn sort_planes_into(&mut self, planes: &[f32], out: &mut [f32]) -> Result<(), JsError> {
        if planes.len() != self.sort.parts() * 4 || out.len() != self.sort.len() {
            return Err(JsError::new(&format!(
                "{} planes for {} parts, an order buffer of {} for {} splats",
                planes.len() / 4,
                self.sort.parts(),
                out.len(),
                self.sort.len()
            )));
        }
        let planes: Vec<[f32; 4]> = planes.as_chunks::<4>().0.to_vec();
        self.sort.sort_planes(&planes);
        for (o, &i) in out.iter_mut().zip(self.sort.order()) {
            *o = i as f32;
        }
        Ok(())
    }

    /// How many splats it sorts.
    #[wasm_bindgen(getter)]
    pub fn length(&self) -> u32 {
        self.sort.len() as u32
    }
}
