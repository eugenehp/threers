//! three.js r165 `Object3D.toJSON`'s decisions: which keys of `object` are
//! written, in its order, with the defaults left out, and which library
//! sections of the root's output are kept. The page gathers the facts below
//! in a flat list and copies the named values; it never tests a default.

/// Slots of the facts list, one number each (booleans as 0 / 1).
pub mod fact {
    pub const NAME_EMPTY: usize = 0;
    pub const CAST_SHADOW: usize = 1;
    pub const RECEIVE_SHADOW: usize = 2;
    pub const VISIBLE: usize = 3;
    pub const FRUSTUM_CULLED: usize = 4;
    pub const RENDER_ORDER: usize = 5;
    /// `Object.keys(userData).length`.
    pub const USER_DATA_KEYS: usize = 6;
    pub const MATRIX_AUTO_UPDATE: usize = 7;
    pub const INSTANCED_MESH: usize = 8;
    /// `instanceColor !== null`.
    pub const INSTANCE_COLOR: usize = 9;
    pub const SCENE: usize = 10;
    /// `background` is a Color.
    pub const BACKGROUND_COLOR: usize = 11;
    /// `background` is a Texture.
    pub const BACKGROUND_TEXTURE: usize = 12;
    /// `environment` is a Texture.
    pub const ENVIRONMENT_TEXTURE: usize = 13;
    /// `environment.isRenderTargetTexture === true`.
    pub const ENVIRONMENT_RENDER_TARGET: usize = 14;
    /// `isMesh || isLine || isPoints`.
    pub const DRAWABLE: usize = 15;
    pub const SKINNED_MESH: usize = 16;
    /// `skeleton !== undefined`.
    pub const SKELETON: usize = 17;
    /// `material !== undefined`.
    pub const MATERIAL: usize = 18;
    pub const CHILDREN: usize = 19;
    pub const ANIMATIONS: usize = 20;
    pub const LEN: usize = 21;
}

/// The root output's `metadata`.
pub const VERSION: f64 = 4.6;
pub const GENERATOR: &str = "Object3D.toJSON";

/// The libraries a root call collects into, in the order r165 writes them.
pub const LIBRARIES: [&str; 8] = [
    "geometries",
    "materials",
    "textures",
    "images",
    "shapes",
    "skeletons",
    "animations",
    "nodes",
];

/// The keys of r165's `object`, in its order, for an object with `facts`
/// (`fact::LEN` slots; missing ones read as 0). `type` is written once even
/// where r165 overwrites it (an InstancedMesh's).
pub fn object_keys(facts: &[f64]) -> Vec<&'static str> {
    let f = |i: usize| facts.get(i).copied().unwrap_or(0.0);
    let on = |i: usize| f(i) != 0.0;
    let mut keys = vec!["uuid", "type"];
    let mut when = |c: bool, k: &'static str| {
        if c {
            keys.push(k);
        }
    };
    when(!on(fact::NAME_EMPTY), "name");
    when(on(fact::CAST_SHADOW), "castShadow");
    when(on(fact::RECEIVE_SHADOW), "receiveShadow");
    when(!on(fact::VISIBLE), "visible");
    when(!on(fact::FRUSTUM_CULLED), "frustumCulled");
    when(on(fact::RENDER_ORDER), "renderOrder");
    when(f(fact::USER_DATA_KEYS) > 0.0, "userData");
    when(true, "layers");
    when(true, "matrix");
    when(true, "up");
    when(!on(fact::MATRIX_AUTO_UPDATE), "matrixAutoUpdate");
    let instanced = on(fact::INSTANCED_MESH);
    when(instanced, "count");
    when(instanced, "instanceMatrix");
    when(instanced && on(fact::INSTANCE_COLOR), "instanceColor");
    let scene = on(fact::SCENE);
    when(
        scene && (on(fact::BACKGROUND_COLOR) || on(fact::BACKGROUND_TEXTURE)),
        "background",
    );
    when(
        scene && on(fact::ENVIRONMENT_TEXTURE) && !on(fact::ENVIRONMENT_RENDER_TARGET),
        "environment",
    );
    when(!scene && on(fact::DRAWABLE), "geometry");
    let skinned = on(fact::SKINNED_MESH);
    when(skinned, "bindMode");
    when(skinned, "bindMatrix");
    when(skinned && on(fact::SKELETON), "skeleton");
    when(on(fact::MATERIAL), "material");
    when(f(fact::CHILDREN) > 0.0, "children");
    when(f(fact::ANIMATIONS) > 0.0, "animations");
    keys
}

/// The library sections a root call writes: those with entries, in
/// [`LIBRARIES`] order. `counts` are the entries in each, in that order.
pub fn library_keys(counts: &[f64]) -> Vec<&'static str> {
    LIBRARIES
        .iter()
        .zip(counts)
        .filter(|&(_, &n)| n > 0.0)
        .map(|(&k, _)| k)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fresh `Object3D`: name empty, visible, frustum-culled, auto-updated.
    fn plain() -> Vec<f64> {
        let mut f = vec![0.0; fact::LEN];
        f[fact::NAME_EMPTY] = 1.0;
        f[fact::VISIBLE] = 1.0;
        f[fact::FRUSTUM_CULLED] = 1.0;
        f[fact::MATRIX_AUTO_UPDATE] = 1.0;
        f
    }

    #[test]
    fn a_default_object_writes_only_the_fixed_keys() {
        assert_eq!(
            object_keys(&plain()),
            ["uuid", "type", "layers", "matrix", "up"]
        );
    }

    #[test]
    fn non_default_flags_are_written_in_r165_order() {
        let mut f = plain();
        f[fact::NAME_EMPTY] = 0.0;
        f[fact::CAST_SHADOW] = 1.0;
        f[fact::RECEIVE_SHADOW] = 1.0;
        f[fact::VISIBLE] = 0.0;
        f[fact::FRUSTUM_CULLED] = 0.0;
        f[fact::RENDER_ORDER] = -2.0;
        f[fact::USER_DATA_KEYS] = 1.0;
        f[fact::MATRIX_AUTO_UPDATE] = 0.0;
        f[fact::MATERIAL] = 1.0;
        f[fact::DRAWABLE] = 1.0;
        f[fact::CHILDREN] = 3.0;
        f[fact::ANIMATIONS] = 1.0;
        assert_eq!(
            object_keys(&f),
            [
                "uuid",
                "type",
                "name",
                "castShadow",
                "receiveShadow",
                "visible",
                "frustumCulled",
                "renderOrder",
                "userData",
                "layers",
                "matrix",
                "up",
                "matrixAutoUpdate",
                "geometry",
                "material",
                "children",
                "animations",
            ]
        );
    }

    #[test]
    fn scenes_write_background_not_geometry() {
        let mut f = plain();
        f[fact::SCENE] = 1.0;
        f[fact::DRAWABLE] = 1.0;
        f[fact::BACKGROUND_COLOR] = 1.0;
        f[fact::ENVIRONMENT_TEXTURE] = 1.0;
        f[fact::ENVIRONMENT_RENDER_TARGET] = 1.0;
        assert_eq!(object_keys(&f)[5..], ["background"]);
        f[fact::ENVIRONMENT_RENDER_TARGET] = 0.0;
        f[fact::BACKGROUND_COLOR] = 0.0;
        assert_eq!(object_keys(&f)[5..], ["environment"]);
    }

    #[test]
    fn instanced_and_skinned_meshes_add_their_keys() {
        let mut f = plain();
        f[fact::INSTANCED_MESH] = 1.0;
        f[fact::DRAWABLE] = 1.0;
        f[fact::MATERIAL] = 1.0;
        assert_eq!(
            object_keys(&f)[5..],
            ["count", "instanceMatrix", "geometry", "material"]
        );
        f[fact::INSTANCE_COLOR] = 1.0;
        assert_eq!(object_keys(&f)[7], "instanceColor");
        let mut f = plain();
        f[fact::SKINNED_MESH] = 1.0;
        f[fact::SKELETON] = 1.0;
        assert_eq!(object_keys(&f)[5..], ["bindMode", "bindMatrix", "skeleton"]);
    }

    #[test]
    fn only_libraries_with_entries_are_written() {
        assert!(library_keys(&[0.0; 8]).is_empty());
        assert_eq!(
            library_keys(&[2.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0]),
            ["geometries", "materials", "animations"]
        );
    }
}
