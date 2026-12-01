//! What threers's own scene-reading passes share: their properties kept in
//! a [`Uniforms`] table and exposed as plain properties (`pass.radius`, not
//! `pass.uniforms.radius.value`), the prepasses they draw, and where their
//! last draw goes.

use std::sync::Arc;

use super::basic::{out, Uniforms};
use crate::materials::Material;
use crate::math::Color;
use crate::postprocessing::context::{Dest, Fx, PassContext, SceneDraw, Visibility};
use crate::postprocessing::params::ParamInfo;
use crate::postprocessing::pass::PassState;
use crate::postprocessing::target::Target;
use crate::renderer::PostFxBlend;

/// `params` / `get` / `set` from a pass's `props` table, as properties.
macro_rules! prop_params {
    () => {
        fn params(&self) -> Vec<$crate::postprocessing::ParamInfo> {
            super::common::prop_infos(&self.props)
        }
        fn get(&self, name: &str) -> Option<$crate::postprocessing::ParamValue> {
            self.props.0.get(name).cloned()
        }
        fn set(&mut self, name: &str, value: $crate::postprocessing::ParamValue) -> bool {
            self.props.set(name, value)
        }
    };
}
pub(super) use prop_params;

/// `scene_slots` / `set_scene_slot` for a pass that draws one scene.
macro_rules! one_scene {
    () => {
        fn scene_slots(&self) -> Vec<(usize, usize)> {
            vec![(self.scene, self.camera)]
        }
        fn set_scene_slot(&mut self, n: usize, scene: usize, camera: usize) {
            if n == 0 {
                self.scene = scene;
                self.camera = camera;
            }
        }
    };
}
pub(super) use one_scene;

pub(super) fn prop_infos(props: &Uniforms) -> Vec<ParamInfo> {
    props
        .infos()
        .into_iter()
        .map(|i| ParamInfo::prop(i.name, i.kind))
        .collect()
}

/// The last draw of a pass, to its output, cleared first when it asks.
pub(super) fn finish(ctx: &mut PassContext<'_, '_>, state: &PassState, fx: Fx, write: &Target) {
    let dest = out(state, write);
    if state.clear && !state.render_to_screen {
        ctx.clear(dest, Color::BLACK, 0.0);
    }
    ctx.fx(fx.blend(PostFxBlend::Overwrite), dest);
}

/// The scene drawn with `material` over every mesh into `slot`, for its
/// depth (and, with a normal material, its normals; cleared to a flat
/// normal facing the camera).
pub(super) fn prepass(
    ctx: &mut PassContext<'_, '_>,
    slot: &mut Option<Target>,
    scene: usize,
    camera: usize,
    material: &Arc<Material>,
    width: u32,
    height: u32,
) -> Target {
    let t = ctx.target(slot, width, height);
    ctx.render_scene(
        Dest::Target(&t),
        &SceneDraw {
            scene,
            camera,
            override_material: Some(material.clone()),
            visibility: Visibility::MeshesOnly,
            clear: Some((Color::from_hex(0x7777ff), 1.0)),
            ..SceneDraw::default()
        },
    );
    t
}
