//! A cheap hash of everything that changes what [`RaytraceScene::build`] produces.
//!
//! Used to skip BVH rebuilds when only the camera moves, or when `prepare` is
//! called repeatedly on an unchanged scene during viewport interaction.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use crate::core::{ObjectId, ObjectKind};
use crate::materials::Material;
use crate::scene::Scene;

use super::settings::RaytraceSettings;

/// Fingerprint of a scene + settings slice that affects flattening.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SceneFingerprint(u64);

impl SceneFingerprint {
    /// Hash visible geometry, transforms, materials, lights, fog, and settings
    /// that are baked into the flattened scene.
    pub fn of(scene: &Scene, settings: &RaytraceSettings) -> Self {
        let mut h = DefaultHasher::new();
        settings.environment_intensity.to_bits().hash(&mut h);
        (settings.background as u8).hash(&mut h);
        settings.sun_angular_radius.to_bits().hash(&mut h);
        settings.light_radius.to_bits().hash(&mut h);
        settings.displacement_edge.to_bits().hash(&mut h);
        settings.dicing_rate.to_bits().hash(&mut h);
        settings.light_tree.hash(&mut h);
        settings.curves.hash(&mut h);
        settings.light_groups.hash(&mut h);
        settings.mattes.hash(&mut h);
        settings.cryptomatte.hash(&mut h);
        settings.light_layers.mask.hash(&mut h);
        scene.background.r.to_bits().hash(&mut h);
        scene.background.g.to_bits().hash(&mut h);
        scene.background.b.to_bits().hash(&mut h);
        scene.background_alpha.to_bits().hash(&mut h);
        scene.fog.color.r.to_bits().hash(&mut h);
        scene.fog.color.g.to_bits().hash(&mut h);
        scene.fog.color.b.to_bits().hash(&mut h);
        scene.fog.near.to_bits().hash(&mut h);
        scene.fog.far.to_bits().hash(&mut h);
        scene.fog.density.to_bits().hash(&mut h);
        scene.fog.mode.hash(&mut h);
        // A participating medium changes every path through it.
        if let Some(m) = &scene.medium {
            for v in [m.density, m.albedo.x, m.albedo.y, m.albedo.z, m.anisotropy] {
                v.to_bits().hash(&mut h);
            }
            if let Some((lo, hi)) = m.bounds {
                for v in [lo.x, lo.y, lo.z, hi.x, hi.y, hi.z] {
                    v.to_bits().hash(&mut h);
                }
            }
        }
        for v in &scene.volumes {
            Arc::as_ptr(&v.density).hash(&mut h);
            v.transform
                .elements
                .iter()
                .for_each(|e| e.to_bits().hash(&mut h));
            for x in [
                v.density_scale,
                v.albedo.x,
                v.albedo.y,
                v.albedo.z,
                v.anisotropy,
            ] {
                x.to_bits().hash(&mut h);
            }
            for x in [
                v.emission_color.x,
                v.emission_color.y,
                v.emission_color.z,
                v.emission_strength,
                v.blackbody_intensity,
            ] {
                x.to_bits().hash(&mut h);
            }
            v.emission.as_ref().map(Arc::as_ptr).hash(&mut h);
            v.temperature.as_ref().map(Arc::as_ptr).hash(&mut h);
        }
        hash_opt_cube(&mut h, &scene.environment);
        hash_object(scene, scene.root, &mut h);
        Self(h.finish())
    }
}

fn hash_opt_cube(h: &mut DefaultHasher, env: &Option<Arc<crate::textures::CubeTexture>>) {
    match env {
        Some(c) => {
            Arc::as_ptr(c).hash(h);
            c.size.hash(h);
        }
        None => 0u8.hash(h),
    }
}

fn hash_object(scene: &Scene, id: ObjectId, h: &mut DefaultHasher) {
    let Some(obj) = scene.arena.get(id) else {
        return;
    };
    if !obj.visible {
        return;
    }
    obj.name.hash(h);
    // Ray visibility, catcher, holdout and light linking are baked into the
    // flattened materials.
    if let Some(o) = &obj.path_trace {
        o.visibility.hash(h);
        o.shadow_catcher.hash(h);
        o.holdout.hash(h);
        o.light_linking.hash(h);
        o.priority.hash(h);
        o.bevel.to_bits().hash(h);
        o.measured.as_ref().map(Arc::as_ptr).hash(h);
        o.pass_index.hash(h);
        o.ies.as_ref().map(Arc::as_ptr).hash(h);
        if let Some(w) = &o.wear {
            for v in [
                w.edge_radius,
                w.edge_amount,
                w.edge_color.r,
                w.edge_color.g,
                w.edge_color.b,
                w.edge_metalness,
                w.edge_roughness,
                w.cavity_radius,
                w.cavity_amount,
                w.cavity_color.r,
                w.cavity_color.g,
                w.cavity_color.b,
                w.cavity_roughness,
                w.noise_scale,
            ] {
                v.to_bits().hash(h);
            }
        }
        if let Some(f) = &o.flakes {
            for v in [
                f.color.r,
                f.color.g,
                f.color.b,
                f.size,
                f.coverage,
                f.spread,
                f.roughness,
            ] {
                v.to_bits().hash(h);
            }
        }
        for d in &o.decals {
            d.transform
                .elements
                .iter()
                .for_each(|v| v.to_bits().hash(h));
            Arc::as_ptr(&d.texture).hash(h);
            for v in [d.opacity, d.roughness, d.metalness, d.max_angle] {
                v.to_bits().hash(h);
            }
            match d.projection {
                crate::core::DecalProjection::Planar => 0u32.hash(h),
                crate::core::DecalProjection::Cylindrical { arc } => arc.to_bits().hash(h),
            }
        }
    }
    obj.matrix_world
        .elements
        .iter()
        .for_each(|v| v.to_bits().hash(h));
    obj.layers.mask.hash(h);
    match &obj.kind {
        ObjectKind::Mesh(m) => {
            hash_geometry(&m.geometry, h);
            hash_material(&m.material, h);
            hash_materials(&m.materials, h);
            hash_influences(&m.morph_influences, h);
        }
        ObjectKind::SkinnedMesh(sm) => {
            hash_geometry(&sm.geometry, h);
            hash_material(&sm.material, h);
            hash_materials(&sm.materials, h);
            hash_influences(&sm.morph_influences, h);
            sm.skeleton.bones.len().hash(h);
            // The pose is baked into the flattened triangles.
            for m in &sm.skeleton.bone_matrices {
                m.elements.iter().for_each(|v| v.to_bits().hash(h));
            }
        }
        ObjectKind::InstancedMesh(im) => {
            hash_geometry(&im.geometry, h);
            hash_material(&im.material, h);
            im.transforms.len().hash(h);
            for t in &im.transforms {
                t.elements.iter().for_each(|v| v.to_bits().hash(h));
            }
        }
        ObjectKind::LineSegments(ls) => {
            hash_geometry(&ls.geometry, h);
            hash_material(&ls.material, h);
        }
        ObjectKind::Points(p) => {
            hash_geometry(&p.geometry, h);
            hash_material(&p.material, h);
        }
        ObjectKind::Sprite(s) => {
            hash_material(&s.material, h);
            s.center.x.to_bits().hash(h);
            s.center.y.to_bits().hash(h);
        }
        ObjectKind::Light(l) => {
            std::mem::discriminant(l).hash(h);
            match l {
                crate::lights::Light::Ambient(a) => {
                    hash_color(&a.color, h);
                    a.intensity.to_bits().hash(h);
                }
                crate::lights::Light::Hemisphere(hl) => {
                    hash_color(&hl.sky_color, h);
                    hash_color(&hl.ground_color, h);
                    hl.intensity.to_bits().hash(h);
                }
                crate::lights::Light::Directional(d) => {
                    hash_color(&d.color, h);
                    d.cast_shadow.hash(h);
                    for v in [d.intensity, d.direction.x, d.direction.y, d.direction.z] {
                        v.to_bits().hash(h);
                    }
                }
                crate::lights::Light::Point(p) => {
                    hash_color(&p.color, h);
                    p.cast_shadow.hash(h);
                    for v in [p.intensity, p.distance, p.decay] {
                        v.to_bits().hash(h);
                    }
                }
                crate::lights::Light::Spot(s) => {
                    hash_color(&s.color, h);
                    s.cast_shadow.hash(h);
                    for v in [
                        s.intensity,
                        s.direction.x,
                        s.direction.y,
                        s.direction.z,
                        s.distance,
                        s.decay,
                        s.angle,
                        s.penumbra,
                    ] {
                        v.to_bits().hash(h);
                    }
                    // The cookie is baked into the flattened scene.
                    s.map.as_ref().map(Arc::as_ptr).hash(h);
                }
                crate::lights::Light::RectArea(r) => {
                    r.intensity.to_bits().hash(h);
                    r.width.to_bits().hash(h);
                    r.height.to_bits().hash(h);
                    r.color.r.to_bits().hash(h);
                    r.color.g.to_bits().hash(h);
                    r.color.b.to_bits().hash(h);
                    r.shape.hash(h);
                    r.spread.to_bits().hash(h);
                    r.map.as_ref().map(Arc::as_ptr).hash(h);
                }
            }
            obj.layers.mask.hash(h);
        }
        ObjectKind::Group => {}
        #[cfg(feature = "audio")]
        ObjectKind::Audio(_) => {}
    }
    for child in scene
        .arena
        .get(id)
        .into_iter()
        .flat_map(|o| o.children.clone())
    {
        hash_object(scene, child, h);
    }
}

fn hash_color(c: &crate::math::Color, h: &mut DefaultHasher) {
    for v in [c.r, c.g, c.b] {
        v.to_bits().hash(h);
    }
}

fn hash_geometry(g: &Arc<crate::core::BufferGeometry>, h: &mut DefaultHasher) {
    Arc::as_ptr(g).hash(h);
    // Version: a bumped geometry (new morph targets, edited attributes) is a
    // different surface. Groups and draw range decide which triangles exist
    // and which material each one has.
    g.geometry_version.hash(h);
    for grp in &g.groups {
        (grp.start, grp.count, grp.material_index).hash(h);
    }
    (g.draw_range.start, g.draw_range.count).hash(h);
    g.morph_targets_relative.hash(h);
    if let Some(pos) = g.get_attribute("position") {
        pos.count().hash(h);
        pos.array.len().hash(h);
    }
    if let Some(idx) = &g.index {
        idx.len().hash(h);
    }
}

fn hash_material(m: &Arc<Material>, h: &mut DefaultHasher) {
    Arc::as_ptr(m).hash(h);
}

/// three.js's material array (empty for one material).
fn hash_materials(ms: &[Arc<Material>], h: &mut DefaultHasher) {
    ms.len().hash(h);
    for m in ms {
        hash_material(m, h);
    }
}

fn hash_influences(w: &[f32], h: &mut DefaultHasher) {
    w.len().hash(h);
    for v in w {
        v.to_bits().hash(h);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lights::*;
    use crate::math::{Color, Vector3};

    /// Every colour channel and every number of every light is in the hash:
    /// one left out is a path tracer that keeps showing the old light.
    #[test]
    fn every_property_of_a_light_counts() {
        type Edit = fn(&mut Light);
        let with = |light: Light, edits: &[Edit]| {
            let mut scene = Scene::new();
            let id = scene.add_light(light);
            let settings = RaytraceSettings::default();
            let was = SceneFingerprint::of(&scene, &settings);
            for (n, edit) in edits.iter().enumerate() {
                let kept = scene.get_mut(id).expect("just added").kind.clone();
                let ObjectKind::Light(l) = &mut scene.get_mut(id).expect("just added").kind else {
                    unreachable!()
                };
                edit(l);
                let name = format!("edit {n} of {l:?}");
                assert_ne!(SceneFingerprint::of(&scene, &settings), was, "{name}");
                scene.get_mut(id).expect("just added").kind = kept;
                assert_eq!(SceneFingerprint::of(&scene, &settings), was);
            }
        };
        macro_rules! edits {
            ($kind:ident: $($field:ident $(. $part:ident)? = $value:expr),* $(,)?) => {
                &[$(|l: &mut Light| if let Light::$kind(l) = l { l.$field $(. $part)? = $value }),*]
            };
        }
        let white = Color::WHITE;
        with(
            Light::Ambient(AmbientLight::new(white, 1.0)),
            edits!(Ambient: color.r = 0.5, color.g = 0.5, color.b = 0.5, intensity = 2.0),
        );
        with(
            Light::Hemisphere(HemisphereLight::new(white, white, 1.0)),
            edits!(Hemisphere: sky_color.r = 0.5, sky_color.b = 0.5, ground_color.g = 0.5, intensity = 2.0),
        );
        with(
            Light::Directional(DirectionalLight::new(white, 1.0)),
            edits!(Directional: color.g = 0.5, color.b = 0.5, intensity = 2.0, direction = Vector3::new(1.0, 0.0, 0.0)),
        );
        with(
            Light::Point(PointLight::new(white, 1.0)),
            edits!(Point: color.r = 0.5, color.g = 0.5, color.b = 0.5, intensity = 2.0, distance = 7.0, decay = 1.5),
        );
        with(
            Light::Spot(SpotLight::new(white, 1.0)),
            edits!(Spot: color.r = 0.5, color.g = 0.5, color.b = 0.5, intensity = 2.0, distance = 7.0, decay = 1.5,
                angle = 0.2, penumbra = 0.3, direction = Vector3::new(1.0, 0.0, 0.0)),
        );
    }
}
