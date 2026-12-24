//! `WebFingerBox`: a finger-jointed laser-cut box
//! ([`crate::geometries::finger_box`]). Settings go in by name with `set`,
//! `solve` works the box out, and then it is read part by part (a mesh for
//! each board, its hinge cuts, how it moves apart and when it goes in) and
//! sheet by sheet (the cut files).

use std::sync::Arc;

use wasm_bindgen::prelude::*;

use super::WebGeometry;
use crate::geometries::finger_box::{
    hinge_test_part, pack_sheets, sheet_svg, BentMesh, CutSheet, FingerBox, FingerBoxLid,
    FingerBoxShape, Motion, SheetOptions, SlabGroup, SolvedBox, HINGE_MATERIALS,
};

#[wasm_bindgen]
pub struct WebFingerBox {
    /// Every setting by name, as `set` was given it.
    lid: u32,
    lid_height: f64,
    clearance: f64,
    rounded: bool,
    radius: f64,
    settings: FingerBox,
    sheet: SheetOptions,
    solved: SolvedBox,
    sheets: Vec<CutSheet>,
    /// Each bent part's mesh, built once a solve, for bending part way.
    bent: Vec<Option<BentMesh>>,
}

#[wasm_bindgen]
impl WebFingerBox {
    /// The default box, not yet solved.
    #[wasm_bindgen(constructor)]
    pub fn new() -> WebFingerBox {
        WebFingerBox {
            lid: 0,
            lid_height: 24.0,
            clearance: 0.4,
            rounded: false,
            radius: 20.0,
            settings: FingerBox::default(),
            sheet: SheetOptions::default(),
            solved: SolvedBox::default(),
            sheets: Vec::new(),
            bent: Vec::new(),
        }
    }

    /// One setting by name; lengths in mm, switches 0 or 1. `width`,
    /// `depth`, `height`, `inside`, `thickness`, `finger`, `kerf`, `shape`
    /// (0 square, 1 rounded), `radius`, `lid` (0 open, 1 closed, 2 lift-off,
    /// 3 inset, 4 sliding), `lidHeight`, `clearance`, `rows`, `columns`,
    /// `dividerHeight` (0.1 to 1), `handles`, `notch`, `shear` (the wood's
    /// allowable shear strain), `density` (kg/m³), `bedWidth` and `bedHeight` (0 for one sheet
    /// as small as it goes), `rotate`, `gap`. Returns false for a name it
    /// does not know.
    pub fn set(&mut self, key: &str, value: f64) -> bool {
        let s = &mut self.settings;
        let on = value != 0.0;
        let count = value.max(0.0).min(u32::MAX as f64) as u32;
        match key {
            "width" => s.width = value,
            "depth" => s.depth = value,
            "height" => s.height = value,
            "inside" => s.inside = on,
            "thickness" => s.thickness = value,
            "finger" => s.finger = value,
            "kerf" => {
                s.kerf = value;
                self.sheet.kerf = value.max(0.0);
            }
            "shape" => self.rounded = on,
            "radius" => self.radius = value,
            "lid" => self.lid = count,
            "lidHeight" => self.lid_height = value,
            "clearance" => self.clearance = value,
            "rows" => s.rows = count,
            "columns" => s.columns = count,
            "dividerHeight" => s.divider_height = value,
            "handles" => s.handles = on,
            "notch" => s.notch = on,
            "shear" => s.shear_strain = value,
            "density" => s.density = value,
            "bedWidth" | "bedHeight" => {
                let mut bed = self.sheet.bed.unwrap_or([0.0, 0.0]);
                bed[usize::from(key == "bedHeight")] = value.max(0.0);
                self.sheet.bed = Some(bed);
            }
            "rotate" => self.sheet.rotate = on,
            "gap" => self.sheet.gap = value.max(0.0),
            _ => return false,
        }
        true
    }

    /// Works the box out from the settings, and lays out its sheets.
    pub fn solve(&mut self) {
        let (c, h) = (self.clearance, self.lid_height);
        self.settings.lid = match self.lid {
            1 => FingerBoxLid::Closed,
            2 => FingerBoxLid::LiftOff {
                height: h,
                clearance: c,
            },
            3 => FingerBoxLid::Inset { clearance: c },
            4 => FingerBoxLid::Sliding { clearance: c },
            _ => FingerBoxLid::Open,
        };
        self.settings.shape = if self.rounded {
            FingerBoxShape::Rounded {
                radius: self.radius,
            }
        } else {
            FingerBoxShape::Square
        };
        self.solved = self.settings.solve();
        let mut sheet = self.sheet;
        sheet.bed = sheet.bed.filter(|b| b[0] > 0.0 && b[1] > 0.0);
        self.sheets = pack_sheets(&self.solved.parts, &sheet);
        self.bent = self.solved.parts.iter().map(BentMesh::new).collect();
    }

    #[wasm_bindgen(js_name = partCount)]
    pub fn part_count(&self) -> u32 {
        self.solved.parts.len() as u32
    }

    #[wasm_bindgen(js_name = partName)]
    pub fn part_name(&self, i: u32) -> String {
        self.part(i).map_or_else(String::new, |p| p.name.clone())
    }

    /// `"body"`, `"lid"` or `"divider"`.
    #[wasm_bindgen(js_name = partGroup)]
    pub fn part_group(&self, i: u32) -> String {
        match self.part(i).map(|p| p.group) {
            Some(SlabGroup::Lid) => "lid",
            Some(SlabGroup::Divider) => "divider",
            _ => "body",
        }
        .into()
    }

    /// The axis a flat board's thickness runs along (0 x, 1 y, 2 z); 3 for
    /// a bent strip.
    #[wasm_bindgen(js_name = partNormal)]
    pub fn part_normal(&self, i: u32) -> u32 {
        use crate::geometries::finger_box::Placement;
        match self.part(i).map(|p| &p.place) {
            Some(Placement::Flat { normal, .. }) => *normal as u32,
            _ => 3,
        }
    }

    /// The board as it stands in the box, in mm.
    #[wasm_bindgen(js_name = partGeometry)]
    pub fn part_geometry(&self, i: u32) -> Result<WebGeometry, JsError> {
        let part = self
            .part(i)
            .ok_or_else(|| JsError::new("WebFingerBox.partGeometry: no such part"))?;
        Ok(WebGeometry {
            inner: Arc::new(part.geometry()),
        })
    }

    /// The living hinge's cuts on both faces, a line list; `undefined`
    /// for a part without any.
    #[wasm_bindgen(js_name = partLines)]
    pub fn part_lines(&self, i: u32) -> Option<WebGeometry> {
        let g = self.part(i)?.lines_geometry()?;
        Some(WebGeometry { inner: Arc::new(g) })
    }

    /// Unit vector `[x, y, z]` the part moves along when the view explodes.
    #[wasm_bindgen(js_name = partExplode)]
    pub fn part_explode(&self, i: u32) -> Vec<f32> {
        self.part(i).map_or(vec![0.0; 3], |p| {
            p.explode_direction().map(|x| x as f32).to_vec()
        })
    }

    /// When the part goes in as the box is put together, from 0.
    #[wasm_bindgen(js_name = partStep)]
    pub fn part_step(&self, i: u32) -> u32 {
        self.part(i).map_or(0, |p| p.step)
    }

    /// Unit vector `[x, y, z]` it comes in along, towards where it comes
    /// from.
    #[wasm_bindgen(js_name = partApproach)]
    pub fn part_approach(&self, i: u32) -> Vec<f32> {
        self.part(i).map_or(vec![0.0, 1.0, 0.0], |p| {
            p.approach.map(|x| x as f32).to_vec()
        })
    }

    /// A bent part bent only as far as `bend`, 0 flat to 1 the box, the
    /// corners in turn; `undefined` for a flat part.
    #[wasm_bindgen(js_name = partBentGeometry)]
    pub fn part_bent_geometry(&self, i: u32, bend: f64) -> Option<WebGeometry> {
        let m = self.bent.get(i as usize)?.as_ref()?;
        Some(WebGeometry {
            inner: Arc::new(m.geometry(bend)),
        })
    }

    /// Its hinge cuts, bent as far as `bend`.
    #[wasm_bindgen(js_name = partBentLines)]
    pub fn part_bent_lines(&self, i: u32, bend: f64) -> Option<WebGeometry> {
        let m = self.bent.get(i as usize)?.as_ref()?;
        Some(WebGeometry {
            inner: Arc::new(m.lines_geometry(bend)),
        })
    }

    /// Steps of the assembly, in order.
    #[wasm_bindgen(js_name = stepCount)]
    pub fn step_count(&self) -> u32 {
        self.solved.assembly.steps.len() as u32
    }

    /// The parts a step puts in.
    #[wasm_bindgen(js_name = stepParts)]
    pub fn step_parts(&self, k: u32) -> Vec<u32> {
        self.step(k)
            .map_or(Vec::new(), |s| s.parts.iter().map(|&i| i as u32).collect())
    }

    /// `"place"`, `"lower"`, `"push"`, `"slide"` or `"wrap"`.
    #[wasm_bindgen(js_name = stepMotion)]
    pub fn step_motion(&self, k: u32) -> String {
        match self.step(k).map(|s| s.motion) {
            Some(Motion::Place) => "place",
            Some(Motion::Lower) | None => "lower",
            Some(Motion::Push) => "push",
            Some(Motion::Slide) => "slide",
            Some(Motion::Wrap) => "wrap",
        }
        .into()
    }

    /// Whether the step's part needs holding until a later one locks it.
    #[wasm_bindgen(js_name = stepHeld)]
    pub fn step_held(&self, k: u32) -> bool {
        self.step(k).is_some_and(|s| s.held)
    }

    /// What to do, in words.
    #[wasm_bindgen(js_name = stepText)]
    pub fn step_text(&self, k: u32) -> String {
        self.step(k).map_or_else(String::new, |s| s.text.clone())
    }

    /// What the box weighs, grams.
    pub fn mass(&self) -> f64 {
        self.solved.assembly.mass
    }

    /// Its centre of mass `[x, y, z]`, mm.
    pub fn centre(&self) -> Vec<f64> {
        self.solved.assembly.centre.to_vec()
    }

    #[wasm_bindgen(js_name = sheetCount)]
    pub fn sheet_count(&self) -> u32 {
        self.sheets.len() as u32
    }

    /// A sheet's cut file; with `labels`, part names on a layer of their own.
    #[wasm_bindgen(js_name = sheetSvg)]
    pub fn sheet_svg(&self, i: u32, labels: bool) -> String {
        self.sheets
            .get(i as usize)
            .map_or_else(String::new, |s| sheet_svg(&self.solved.parts, s, labels))
    }

    /// `[width, height, share of it the wood takes, 1 if a part is larger
    /// than the bed]`.
    #[wasm_bindgen(js_name = sheetInfo)]
    pub fn sheet_info(&self, i: u32) -> Vec<f64> {
        self.sheets.get(i as usize).map_or(vec![0.0; 4], |s| {
            vec![
                s.width,
                s.height,
                s.utilisation(&self.solved.parts),
                f64::from(u8::from(s.oversize)),
            ]
        })
    }

    /// The body's living hinge: `[lines, spacing, web, cut, bridge, twist°,
    /// tightest radius, holds]`; empty for square corners.
    #[wasm_bindgen(js_name = hingeInfo)]
    pub fn hinge_info(&self) -> Vec<f64> {
        self.solved.hinge.as_ref().map_or(Vec::new(), |h| {
            vec![
                h.lines as f64,
                h.spacing,
                h.web,
                h.cut,
                h.bridge,
                h.twist,
                h.min_radius + 0.5 * self.settings.clamped().thickness,
                f64::from(u8::from(h.holds)),
            ]
        })
    }

    /// A strip to cut and bend first: this box's hinge for a quarter turn at
    /// its corner radius.
    #[wasm_bindgen(js_name = hingeTestSvg)]
    pub fn hinge_test_svg(&self) -> String {
        let b = self.settings.clamped();
        let r = match b.shape {
            FingerBoxShape::Rounded { radius } => radius,
            FingerBoxShape::Square => self.radius,
        } - 0.5 * b.thickness;
        let part = [hinge_test_part(r, b.thickness, b.kerf, b.shear_strain)];
        let sheets = pack_sheets(
            &part,
            &SheetOptions {
                bed: None,
                ..self.sheet
            },
        );
        sheets
            .first()
            .map_or_else(String::new, |s| sheet_svg(&part, s, true))
    }

    /// What will not work as drawn, one line each; empty when all is well.
    pub fn warnings(&self) -> Vec<String> {
        self.solved.warnings.clone()
    }

    /// The outside size `[width, depth, height]` after clamping, mm.
    pub fn size(&self) -> Vec<f64> {
        let b = self.settings.clamped();
        vec![b.width, b.depth, b.height]
    }

    /// Names of the woods the hinge knows, their shear strains and
    /// densities, as `name=strain=density` lines.
    pub fn materials() -> Vec<String> {
        HINGE_MATERIALS
            .iter()
            .map(|m| format!("{}={}={}", m.name, m.shear_strain, m.density))
            .collect()
    }
}

impl WebFingerBox {
    fn part(&self, i: u32) -> Option<&crate::geometries::finger_box::BoxPart> {
        self.solved.parts.get(i as usize)
    }

    fn step(&self, k: u32) -> Option<&crate::geometries::finger_box::AssemblyStep> {
        self.solved.assembly.steps.get(k as usize)
    }
}
