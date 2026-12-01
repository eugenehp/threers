//! InkEdgesPass, threers's own: line art from the scene's depth and normals.

use std::sync::Arc;

use super::basic::out;
use super::screen_space::normal_material;
use crate::materials::Material;
use crate::math::Color;
use crate::postprocessing::context::{kinds, Dest, Fx, PassContext, SceneDraw, Visibility};
use crate::postprocessing::params::{assign_bool, assign_f32, ParamInfo, ParamKind, ParamValue};
use crate::postprocessing::pass::{pass_common, Pass, PassState};
use crate::postprocessing::target::Target;
use crate::renderer::PostFxBlend;

/// Ink lines over the whole scene, threers's own: an outline wherever the
/// depth jumps (silhouettes, one part in front of another) or the surface
/// turns (creases, box edges), found in a normal prepass. `depthThreshold`
/// is how far the depth may bend across a pixel (the second difference of
/// 1/z, relative — 0 on any flat surface however steeply it recedes, so a
/// floor's horizon draws no line), `normalThreshold` the turn
/// (`1 − cos` of the angle; 0.1 is about 25°), `thickness` the line's half
/// width in pixels, `opacity` its strength and `color` its colour. With
/// `paper` the lines are drawn on white in place of the frame — a technical
/// drawing. OutlinePass outlines a selection; this outlines everything.
#[derive(Debug)]
pub struct InkEdgesPass {
    pub state: PassState,
    pub scene: usize,
    pub camera: usize,
    pub depth_threshold: f32,
    pub normal_threshold: f32,
    pub thickness: f32,
    pub opacity: f32,
    pub color: Color,
    pub paper: bool,
    normal_material: Arc<Material>,
    normal_rt: Option<Target>,
}

impl InkEdgesPass {
    pub fn new(scene: usize, camera: usize) -> Self {
        Self {
            state: PassState::default(),
            scene,
            camera,
            depth_threshold: 0.02,
            normal_threshold: 0.1,
            thickness: 1.0,
            opacity: 1.0,
            color: Color::new(0.02, 0.02, 0.03),
            paper: false,
            normal_material: normal_material(),
            normal_rt: None,
        }
    }
}

impl Pass for InkEdgesPass {
    pass_common!("InkEdgesPass");

    fn render(
        &mut self,
        ctx: &mut PassContext<'_, '_>,
        write: &Target,
        read: &Target,
        _d: f32,
        _m: bool,
    ) {
        let normal = ctx.target(&mut self.normal_rt, read.width(), read.height());
        ctx.render_scene(
            Dest::Target(&normal),
            &SceneDraw {
                scene: self.scene,
                camera: self.camera,
                override_material: Some(self.normal_material.clone()),
                visibility: Visibility::MeshesOnly,
                clear: Some((Color::from_hex(0x7777ff), 1.0)),
                ..SceneDraw::default()
            },
        );
        let fx = Fx::new(kinds::INK_EDGES)
            .input(read)
            .normal(&normal)
            .hw_depth(&normal)
            .camera(ctx.postfx_camera(self.camera))
            .p2([
                self.depth_threshold,
                self.normal_threshold,
                self.thickness,
                self.opacity,
            ])
            .p3([
                self.color.r,
                self.color.g,
                self.color.b,
                if self.paper { 1.0 } else { 0.0 },
            ]);
        let dest = out(&self.state, write);
        if self.state.clear && !self.state.render_to_screen {
            ctx.clear(dest, Color::BLACK, 0.0);
        }
        ctx.fx(fx.blend(PostFxBlend::Overwrite), dest);
    }

    fn params(&self) -> Vec<ParamInfo> {
        [
            ("depthThreshold", ParamKind::Float),
            ("normalThreshold", ParamKind::Float),
            ("thickness", ParamKind::Float),
            ("opacity", ParamKind::Float),
            ("color", ParamKind::Color),
            ("paper", ParamKind::Bool),
        ]
        .into_iter()
        .map(|(n, k)| ParamInfo::prop(n, k))
        .collect()
    }

    fn get(&self, name: &str) -> Option<ParamValue> {
        Some(match name {
            "depthThreshold" => ParamValue::Float(self.depth_threshold),
            "normalThreshold" => ParamValue::Float(self.normal_threshold),
            "thickness" => ParamValue::Float(self.thickness),
            "opacity" => ParamValue::Float(self.opacity),
            "color" => ParamValue::Color([self.color.r, self.color.g, self.color.b]),
            "paper" => ParamValue::Bool(self.paper),
            _ => return None,
        })
    }

    fn set(&mut self, name: &str, value: ParamValue) -> bool {
        match name {
            "depthThreshold" => assign_f32(&mut self.depth_threshold, &value),
            "normalThreshold" => assign_f32(&mut self.normal_threshold, &value),
            "thickness" => assign_f32(&mut self.thickness, &value),
            "opacity" => assign_f32(&mut self.opacity, &value),
            "color" => value
                .as_array::<3>()
                .map(|c| self.color = Color::new(c[0], c[1], c[2]))
                .is_some(),
            "paper" => assign_bool(&mut self.paper, &value),
            _ => false,
        }
    }

    fn scene_slots(&self) -> Vec<(usize, usize)> {
        vec![(self.scene, self.camera)]
    }

    fn set_scene_slot(&mut self, n: usize, scene: usize, camera: usize) {
        if n == 0 {
            self.scene = scene;
            self.camera = camera;
        }
    }
}
