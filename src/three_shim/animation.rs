//! The small decisions of the shim's animation classes that are not three.js's
//! animation system itself (that is `crate::animation::three`, bound in
//! `src/wasm/animation.rs`): `KeyframeTrack`'s interpolation constants and
//! factory-method names, its value size and how a track type stores its
//! values, `TrackModifier` descriptor fields, `AnimationClip.findByName`'s
//! lookup, `AnimationUtils.sortedArray`'s source indices, and which action ids
//! the JS side may drop after the mixer uncaches them.

/// three.js `InterpolateDiscrete`, `InterpolateLinear`, `InterpolateSmooth`.
pub const INTERPOLATE_DISCRETE: u32 = 2300;
pub const INTERPOLATE_LINEAR: u32 = 2301;
pub const INTERPOLATE_SMOOTH: u32 = 2302;

/// `KeyframeTrack.setInterpolation`: the track method that makes interpolants
/// for a three.js interpolation constant, `None` for an unknown one.
pub fn interpolant_factory_name(interpolation: f64) -> Option<&'static str> {
    match interpolation {
        x if x == INTERPOLATE_DISCRETE as f64 => Some("InterpolantFactoryMethodDiscrete"),
        x if x == INTERPOLATE_LINEAR as f64 => Some("InterpolantFactoryMethodLinear"),
        x if x == INTERPOLATE_SMOOTH as f64 => Some("InterpolantFactoryMethodSmooth"),
        _ => None,
    }
}

/// `KeyframeTrack.getInterpolation`: the constant for whichever factory
/// method `createInterpolant` is, tested in three.js's order.
pub fn interpolation_of(discrete: bool, linear: bool, smooth: bool) -> Option<u32> {
    if discrete {
        Some(INTERPOLATE_DISCRETE)
    } else if linear {
        Some(INTERPOLATE_LINEAR)
    } else if smooth {
        Some(INTERPOLATE_SMOOTH)
    } else {
        None
    }
}

/// `KeyframeTrack.getValueSize`.
pub fn value_size(n_values: f64, n_times: f64) -> f64 {
    n_values / n_times
}

/// How a track type (`ValueTypeName`) keeps its values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackStorage {
    Numeric,
    Bool,
    String,
}

impl TrackStorage {
    pub fn of(type_name: &str) -> TrackStorage {
        match type_name {
            "bool" => TrackStorage::Bool,
            "string" => TrackStorage::String,
            _ => TrackStorage::Numeric,
        }
    }
}

/// A `TrackModifier` descriptor's kind code and the fields that become its
/// three parameters (`""`: a 0), `None` for an unknown kind.
pub fn modifier_fields(kind: &str) -> Option<(u8, [&'static str; 3])> {
    Some(match kind {
        "noise" => (0, ["amplitude", "frequency", "seed"]),
        "cycles" => (1, ["before", "after", ""]),
        "stepped" => (2, ["stepSize", "", ""]),
        "limit" => (3, ["min", "max", ""]),
        _ => return None,
    })
}

/// `AnimationClip.findByName` and friends: the first item equal to `want`.
pub fn find_by<T: PartialEq>(items: &[T], want: &T) -> Option<usize> {
    items.iter().position(|x| x == want)
}

/// `AnimationClip`'s check that some track overrides a method: the first item
/// not equal to `want`.
pub fn find_unlike<T: PartialEq>(items: &[T], want: &T) -> Option<usize> {
    items.iter().position(|x| x != want)
}

/// `AnimationUtils.sortedArray`: for each slot of the result, the index of the
/// value it copies — keys taken in `order`, `stride` values each.
pub fn sorted_source_indices(n_values: usize, stride: usize, order: &[u32]) -> Vec<u32> {
    let mut out = Vec::with_capacity(n_values);
    if stride == 0 {
        return out;
    }
    for &key in order {
        for j in 0..stride {
            if out.len() == n_values {
                return out;
            }
            out.push((key as usize * stride + j) as u32);
        }
    }
    out
}

/// The action ids JS holds that the mixer no longer caches (after an uncache).
pub fn uncached_ids(held: &[f64], cached: &[f64]) -> Vec<f64> {
    held.iter()
        .copied()
        .filter(|id| !cached.contains(id))
        .collect()
}

/// What `PropertyBinding.bind` knows of a node before it follows a track's
/// `objectName`: which of the objects it may bind through are there.
#[derive(Debug, Clone, Copy, Default)]
pub struct NodeFacts {
    /// `node.material`
    pub material: bool,
    /// `node.material.materials`
    pub materials: bool,
    /// `node.skeleton`
    pub skeleton: bool,
    /// `'map' in node`
    pub map: bool,
    /// `node.material.map`
    pub material_map: bool,
    /// `node[objectName] !== undefined`
    pub named: bool,
}

impl NodeFacts {
    /// From the shim's flags, in field order.
    pub fn of(flags: &[u8]) -> NodeFacts {
        let f = |i: usize| flags.get(i).is_some_and(|&v| v != 0);
        NodeFacts {
            material: f(0),
            materials: f(1),
            skeleton: f(2),
            map: f(3),
            material_map: f(4),
            named: f(5),
        }
    }
}

/// three.js `PropertyBinding.bind`'s `objectName` step: the properties to
/// follow from the node to the object bound, or the error three.js reports.
pub fn object_path(object_name: &str, n: NodeFacts) -> Result<Vec<String>, &'static str> {
    const NO_MATERIAL: &str =
        "THREE.PropertyBinding: Can not bind to material as node does not have a material.";
    let path: &[&str] = match object_name {
        "materials" if !n.material => return Err(NO_MATERIAL),
        "materials" if !n.materials => return Err(
            "THREE.PropertyBinding: Can not bind to material.materials as node.material does not have a materials array.",
        ),
        "materials" => &["material", "materials"],
        "bones" if !n.skeleton => {
            return Err("THREE.PropertyBinding: Can not bind to bones as node does not have a skeleton.")
        }
        "bones" => &["skeleton", "bones"],
        "map" if n.map => &["map"],
        "map" if !n.material => return Err(NO_MATERIAL),
        "map" if !n.material_map => {
            return Err("THREE.PropertyBinding: Can not bind to material.map as node.material does not have a map.")
        }
        "map" => &["material", "map"],
        _ if !n.named => return Err("THREE.PropertyBinding: Can not bind to objectName of node undefined."),
        _ => return Ok(vec![object_name.to_string()]),
    };
    Ok(path.iter().map(|s| s.to_string()).collect())
}

/// What a bound property's setter flags after a write: a material
/// re-reads itself (`needsUpdate`), a node its world matrix.
pub fn version_key(
    has_needs_update: bool,
    has_matrix_world_needs_update: bool,
) -> Option<&'static str> {
    if has_needs_update {
        Some("needsUpdate")
    } else if has_matrix_world_needs_update {
        Some("matrixWorldNeedsUpdate")
    } else {
        None
    }
}

/// JavaScript's `Math.min(a, b)` (NaN wins): how many values a setter takes
/// or copies.
pub fn copy_count(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.min(b)
    }
}

/// The width of an array property: its length, at least 1.
pub fn array_width(len: f64) -> f64 {
    if len.is_nan() {
        f64::NAN
    } else {
        len.max(1.0)
    }
}

/// The mixers' numeric writes, `[target, count, values…]` records back to
/// back, as each record's target, where its values start, and their count.
pub fn write_records(w: &[f64]) -> (Vec<f64>, Vec<u32>, Vec<u32>) {
    let (mut targets, mut starts, mut counts) = (Vec::new(), Vec::new(), Vec::new());
    let mut i = 0;
    while i + 1 < w.len() {
        let count = w[i + 1].max(0.0) as usize;
        targets.push(w[i]);
        starts.push((i + 2) as u32);
        counts.push(count as u32);
        i += 2 + count;
    }
    (targets, starts, counts)
}

/// A list of `[a, b, a, b, …]` pairs as the `a`s and the `b`s.
pub fn split_pairs<T: Clone>(items: &[T]) -> (Vec<T>, Vec<T>) {
    let firsts = items.iter().step_by(2).cloned().collect();
    let seconds = items.iter().skip(1).step_by(2).cloned().collect();
    (firsts, seconds)
}

/// Whether two lists hold the same items, one by one (`===` in the shim):
/// a cached clip's signature against the clip's now.
pub fn same_items<T: PartialEq>(a: &[T], b: &[T]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x == y)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interpolation_names_round_trip() {
        assert_eq!(
            interpolant_factory_name(2301.0),
            Some("InterpolantFactoryMethodLinear")
        );
        assert_eq!(
            interpolant_factory_name(2300.0),
            Some("InterpolantFactoryMethodDiscrete")
        );
        assert_eq!(
            interpolant_factory_name(2302.0),
            Some("InterpolantFactoryMethodSmooth")
        );
        assert_eq!(interpolant_factory_name(f64::NAN), None);
        assert_eq!(interpolant_factory_name(2303.0), None);
        // three.js's switch takes the first case that matches
        assert_eq!(
            interpolation_of(true, true, false),
            Some(INTERPOLATE_DISCRETE)
        );
        assert_eq!(
            interpolation_of(false, false, true),
            Some(INTERPOLATE_SMOOTH)
        );
        assert_eq!(interpolation_of(false, false, false), None);
    }

    #[test]
    fn storage_and_value_size() {
        assert_eq!(TrackStorage::of("bool"), TrackStorage::Bool);
        assert_eq!(TrackStorage::of("string"), TrackStorage::String);
        assert_eq!(TrackStorage::of("quaternion"), TrackStorage::Numeric);
        assert_eq!(value_size(12.0, 3.0), 4.0);
    }

    #[test]
    fn modifier_fields_match_the_codes_rust_decodes() {
        assert_eq!(
            modifier_fields("noise"),
            Some((0, ["amplitude", "frequency", "seed"]))
        );
        assert_eq!(modifier_fields("stepped").unwrap().0, 2);
        assert_eq!(modifier_fields("limit").unwrap().1, ["min", "max", ""]);
        assert_eq!(modifier_fields("bounce"), None);
    }

    #[test]
    fn find_by_takes_the_first_match() {
        let names = ["run", "walk", "run"];
        assert_eq!(find_by(&names, &"run"), Some(0));
        assert_eq!(find_by(&names, &"walk"), Some(1));
        assert_eq!(find_by(&names, &"idle"), None);
    }

    #[test]
    fn find_unlike_takes_the_first_difference() {
        assert_eq!(find_unlike(&["trim", "trim", "own"], &"trim"), Some(2));
        assert_eq!(find_unlike(&["trim", "trim"], &"trim"), None);
        assert_eq!(find_unlike::<&str>(&[], &"trim"), None);
    }

    #[test]
    fn sorted_indices_follow_three() {
        // keys 2, 0, 1 with two values each
        assert_eq!(
            sorted_source_indices(6, 2, &[2, 0, 1]),
            vec![4, 5, 0, 1, 2, 3]
        );
        // stops at the value count; a zero stride gives nothing
        assert_eq!(sorted_source_indices(3, 1, &[1, 0, 2, 3]), vec![1, 0, 2]);
        assert!(sorted_source_indices(4, 0, &[0, 1]).is_empty());
    }

    #[test]
    fn uncached_ids_keep_held_order() {
        assert_eq!(
            uncached_ids(&[3.0, 1.0, 7.0, 2.0], &[1.0, 2.0]),
            vec![3.0, 7.0]
        );
        assert!(uncached_ids(&[1.0], &[1.0, 5.0]).is_empty());
    }

    #[test]
    fn object_path_follows_three_bind() {
        let all = NodeFacts {
            material: true,
            materials: true,
            skeleton: true,
            map: false,
            material_map: true,
            named: true,
        };
        assert_eq!(
            object_path("materials", all).unwrap(),
            ["material", "materials"]
        );
        assert_eq!(object_path("bones", all).unwrap(), ["skeleton", "bones"]);
        assert_eq!(object_path("map", all).unwrap(), ["material", "map"]);
        assert_eq!(
            object_path(
                "map",
                NodeFacts {
                    map: true,
                    ..Default::default()
                }
            )
            .unwrap(),
            ["map"]
        );
        assert_eq!(object_path("userData", all).unwrap(), ["userData"]);
        assert!(object_path(
            "materials",
            NodeFacts {
                materials: false,
                ..all
            }
        )
        .unwrap_err()
        .contains("materials array"));
        assert!(object_path("bones", NodeFacts::default())
            .unwrap_err()
            .contains("skeleton"));
        assert!(object_path("map", NodeFacts::default())
            .unwrap_err()
            .contains("does not have a material."));
        assert!(object_path(
            "map",
            NodeFacts {
                material: true,
                ..Default::default()
            }
        )
        .unwrap_err()
        .contains("does not have a map"));
        assert!(object_path("other", NodeFacts::default())
            .unwrap_err()
            .contains("objectName of node undefined"));
        let f = NodeFacts::of(&[1, 0, 1, 0, 0, 1]);
        assert!(f.material && !f.materials && f.skeleton && !f.map && !f.material_map && f.named);
    }

    #[test]
    fn version_and_widths_match_javascript() {
        assert_eq!(version_key(true, true), Some("needsUpdate"));
        assert_eq!(version_key(false, true), Some("matrixWorldNeedsUpdate"));
        assert_eq!(version_key(false, false), None);
        assert_eq!(copy_count(3.0, 4.0), 3.0);
        assert!(copy_count(f64::NAN, 4.0).is_nan());
        assert_eq!(array_width(0.0), 1.0);
        assert_eq!(array_width(5.0), 5.0);
    }

    #[test]
    fn write_records_split_back_to_back_records() {
        let (t, s, c) = write_records(&[7.0, 2.0, 0.5, 0.25, 9.0, 0.0, 3.0, 1.0, 1.0]);
        assert_eq!(t, [7.0, 9.0, 3.0]);
        assert_eq!(s, [2, 6, 8]);
        assert_eq!(c, [2, 0, 1]);
        assert_eq!(
            split_pairs(&[1, 10, 2, 20, 3]),
            (vec![1, 2, 3], vec![10, 20])
        );
        assert!(same_items(&[1, 2], &[1, 2]));
        assert!(!same_items(&[1, 2], &[1, 3]));
        assert!(!same_items(&[1], &[1, 1]));
    }
}
