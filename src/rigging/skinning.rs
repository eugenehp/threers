//! Skinning that keeps its volume: bones blended as screw motions instead
//! of as matrices.
//!
//! A vertex between two bones is drawn, by default, at the average of where
//! each bone alone would put it. Where the bones twist against one another
//! the average falls inside the limb, which is the forearm that pinches like
//! a sweet wrapper. Blending the bones as dual quaternions keeps the vertex
//! at its distance from the bone's line (Kavan et al., 2008).
//!
//! ```
//! use threers::rigging::dual_quaternion_skin;
//! use threers::{BufferAttribute, BufferGeometry, Matrix4, Quaternion, Vector3};
//!
//! // One vertex a unit from the y axis, half on each of two bones.
//! let mut g = BufferGeometry::new();
//! g.set_attribute("position", BufferAttribute::new(vec![1.0, 0.0, 0.0], 3));
//! g.set_attribute("joint", BufferAttribute::new(vec![0.0, 1.0, 0.0, 0.0], 4));
//! g.set_attribute("weight", BufferAttribute::new(vec![0.5, 0.5, 0.0, 0.0], 4));
//! let half_turn = Quaternion::from_axis_angle(Vector3::new(0.0, 1.0, 0.0), 3.1415927);
//! let bones = [Matrix4::identity(), Matrix4::from_quaternion(half_turn)];
//! let posed = dual_quaternion_skin(&g, &bones).unwrap();
//! let p = posed.positions().unwrap().next().unwrap();
//! // Still a unit away, a quarter turn round; matrices would leave it on the axis.
//! assert!((p.length() - 1.0).abs() < 1e-5);
//! ```

use crate::core::{BufferAttribute, BufferGeometry, SkinnedMesh};
use crate::math::{Matrix4, Quaternion, Vector3};

/// A turn and a move as one number: what is blended.
#[derive(Debug, Clone, Copy)]
struct Screw {
    real: [f32; 4],
    dual: [f32; 4],
}

impl Screw {
    fn of(m: &Matrix4) -> Screw {
        let (t, q, _) = m.decompose();
        let q = q.normalize();
        // The dual part is half the move times the turn.
        let d = Quaternion::new(t.x, t.y, t.z, 0.0) * q;
        Screw {
            real: [q.x, q.y, q.z, q.w],
            dual: [d.x * 0.5, d.y * 0.5, d.z * 0.5, d.w * 0.5],
        }
    }
}

fn read4(attr: &BufferAttribute, v: usize) -> [f32; 4] {
    let n = attr.item_size;
    let mut out = [0.0; 4];
    if let Some(src) = attr.array.get(v * n..v * n + n.min(4)) {
        out[..src.len()].copy_from_slice(src);
    }
    out
}

/// The geometry posed by `bones`, one matrix per joint taking a rest place
/// to its posed place, blended as dual quaternions. Positions and normals
/// are moved; everything else is as it was. `None` without `position`,
/// `joint` and `weight` attributes.
///
/// A bone's scale is left out: this blends turns and moves only. A vertex
/// with no weights stays where it is.
pub fn dual_quaternion_skin(
    geometry: &BufferGeometry,
    bones: &[Matrix4],
) -> Option<BufferGeometry> {
    let position = geometry.get_attribute("position")?;
    let (joints, weights) = (
        geometry.get_attribute("joint")?,
        geometry.get_attribute("weight")?,
    );
    let screws: Vec<Screw> = bones.iter().map(Screw::of).collect();
    let mut out = geometry.clone();
    let mut places = position.array.clone();
    let mut normals = geometry.get_attribute("normal").map(|n| n.array.clone());
    for v in 0..position.count() {
        let (j, w) = (read4(joints, v), read4(weights, v));
        let (mut real, mut dual) = ([0.0f32; 4], [0.0f32; 4]);
        let mut first: Option<[f32; 4]> = None;
        for k in 0..4 {
            let Some(s) = screws.get(j[k].max(0.0) as usize) else {
                continue;
            };
            if w[k] == 0.0 {
                continue;
            }
            // A turn and its negative are one turn: keep them on one side.
            let lead = *first.get_or_insert(s.real);
            let same: f32 = (0..4).map(|i| lead[i] * s.real[i]).sum();
            let w = if same < 0.0 { -w[k] } else { w[k] };
            for i in 0..4 {
                real[i] += s.real[i] * w;
                dual[i] += s.dual[i] * w;
            }
        }
        let size = real.iter().map(|c| c * c).sum::<f32>().sqrt();
        if size.is_nan() || size <= 1e-12 {
            continue;
        }
        let (real, dual) = (real.map(|c| c / size), dual.map(|c| c / size));
        let q = Quaternion::new(real[0], real[1], real[2], real[3]);
        let (r, d) = (
            Vector3::new(real[0], real[1], real[2]),
            Vector3::new(dual[0], dual[1], dual[2]),
        );
        let shift = (d * real[3] - r * dual[3] + r.cross(d)) * 2.0;
        let at = |a: &[f32], v: usize| Vector3::new(a[v * 3], a[v * 3 + 1], a[v * 3 + 2]);
        let p = q * at(&places, v) + shift;
        places[v * 3..v * 3 + 3].copy_from_slice(&p.to_array());
        if let Some(n) = normals.as_mut().filter(|n| n.len() >= v * 3 + 3) {
            let turned = q * at(n, v);
            n[v * 3..v * 3 + 3].copy_from_slice(&turned.to_array());
        }
    }
    out.set_attribute("position", BufferAttribute::new(places, 3));
    if let Some(n) = normals {
        out.set_attribute("normal", BufferAttribute::new(n, 3));
    }
    Some(out)
}

/// A skinned mesh in the pose its skeleton has now, in the mesh's own space,
/// as [`SkinnedMesh::posed_geometry`] gives it but with the bones blended as
/// dual quaternions. Update the scene's world matrices first. Morph targets
/// are not applied, nor a bind matrix other than the identity.
pub fn posed_dual_quaternion(mesh: &SkinnedMesh, matrix_world: &Matrix4) -> Option<BufferGeometry> {
    let back = matrix_world.invert();
    let bones: Vec<Matrix4> = (mesh.skeleton.bone_matrices.iter())
        .map(|b| back.multiply(b))
        .collect();
    dual_quaternion_skin(&mesh.geometry, &bones)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn geometry(points: &[[f32; 3]], shares: &[[f32; 2]]) -> BufferGeometry {
        let mut g = BufferGeometry::new();
        let flat: Vec<f32> = points.iter().flatten().copied().collect();
        let normals: Vec<f32> = (points.iter())
            .flat_map(|p| Vector3::new(p[0], 0.0, p[2]).normalize().to_array())
            .collect();
        let joints: Vec<f32> = shares.iter().flat_map(|_| [0.0, 1.0, 0.0, 0.0]).collect();
        let weights: Vec<f32> = shares.iter().flat_map(|s| [s[0], s[1], 0.0, 0.0]).collect();
        g.set_attribute("position", BufferAttribute::new(flat, 3));
        g.set_attribute("normal", BufferAttribute::new(normals, 3));
        g.set_attribute("joint", BufferAttribute::new(joints, 4));
        g.set_attribute("weight", BufferAttribute::new(weights, 4));
        g
    }

    /// A ring of a limb along y, twisted by `angle` between its two bones:
    /// each vertex stays at its radius and height and goes round by its share
    /// of the angle. Matrices would bring it in to `cos(angle / 2)`.
    #[test]
    fn a_twist_keeps_its_radius() {
        let ring: Vec<[f32; 3]> = (0..12)
            .map(|i| {
                let a = i as f32 * std::f32::consts::FRAC_PI_6;
                [0.7 * a.cos(), 0.3, 0.7 * a.sin()]
            })
            .collect();
        for angle in [0.5f32, 1.5, 3.0] {
            for share in [0.5f32, 0.25] {
                let g = geometry(&ring, &vec![[1.0 - share, share]; ring.len()]);
                let twist = Quaternion::from_axis_angle(Vector3::new(0.0, 1.0, 0.0), angle);
                let bones = [Matrix4::identity(), Matrix4::from_quaternion(twist)];
                let posed = dual_quaternion_skin(&g, &bones).unwrap();
                let normals = posed.get_attribute("normal").unwrap();
                for (i, p) in posed.positions().unwrap().enumerate() {
                    let [x, y, z] = ring[i];
                    let radius = (p.x * p.x + p.z * p.z).sqrt();
                    assert!((radius - 0.7).abs() < 2e-5 && (p.y - y).abs() < 2e-5);
                    // Round by the angle of the two turns' blend: half the
                    // twist at equal shares, and otherwise what the sum of
                    // the two quaternions, so weighted, turns by.
                    let round = -(x * p.z - z * p.x).atan2(x * p.x + z * p.z);
                    let half = angle / 2.0;
                    let want = 2.0 * (share * half.sin()).atan2(1.0 - share + share * half.cos());
                    assert!((round - want).abs() < 3e-5, "{angle} {share}: {round}");
                    assert!(share != 0.5 || (want - half).abs() < 1e-6);
                    let n = &normals.array[i * 3..i * 3 + 3];
                    let n = Vector3::new(n[0], n[1], n[2]);
                    assert!((n - Vector3::new(p.x, 0.0, p.z).normalize()).length() < 2e-5);
                }
            }
        }
    }

    #[test]
    fn one_bone_alone_moves_a_vertex_as_its_matrix_does() {
        let points = [[0.3, -1.0, 2.0], [1.0, 1.0, 1.0], [-2.0, 0.5, 0.0]];
        let g = geometry(&points, &[[1.0, 0.0], [0.0, 1.0], [0.0, 0.0]]);
        let make = |e: [f32; 3], t: [f32; 3]| {
            Matrix4::compose(
                Vector3::new(t[0], t[1], t[2]),
                Quaternion::from_euler_xyz(e[0], e[1], e[2]).normalize(),
                Vector3::new(1.0, 1.0, 1.0),
            )
        };
        let bones = [
            make([0.3, -2.0, 1.1], [1.0, 2.0, 3.0]),
            make([2.9, 0.4, -0.6], [-4.0, 0.1, 0.7]),
        ];
        let posed = dual_quaternion_skin(&g, &bones).unwrap();
        let got: Vec<Vector3> = posed.positions().unwrap().collect();
        for (i, b) in bones.iter().enumerate() {
            let [x, y, z] = points[i];
            let want = Vector3::new(x, y, z).apply_matrix4(b);
            assert!((got[i] - want).length() < 1e-5, "{:?} {want:?}", got[i]);
        }
        // No weights: left where it was.
        assert_eq!(got[2].to_array(), points[2]);
    }

    /// Two bones that differ by nearly a whole turn are nearly the same
    /// bone: the blend must not go the long way round between them.
    #[test]
    fn turns_on_opposite_sides_blend_the_short_way() {
        let g = geometry(&[[1.0, 0.0, 0.0]], &[[0.5, 0.5]]);
        let y = Vector3::new(0.0, 1.0, 0.0);
        let bones = [
            Matrix4::from_quaternion(Quaternion::from_axis_angle(y, 0.1)),
            Matrix4::from_quaternion(Quaternion::from_axis_angle(y, 0.3 - 6.2831855)),
        ];
        let posed = dual_quaternion_skin(&g, &bones).unwrap();
        let p = posed.positions().unwrap().next().unwrap();
        let want = Quaternion::from_axis_angle(y, 0.2) * Vector3::new(1.0, 0.0, 0.0);
        assert!((p - want).length() < 1e-5, "{p:?}");
    }

    #[test]
    fn a_geometry_without_weights_is_not_skinned() {
        let mut g = BufferGeometry::new();
        g.set_attribute("position", BufferAttribute::new(vec![0.0; 3], 3));
        assert!(dual_quaternion_skin(&g, &[Matrix4::identity()]).is_none());
    }

    /// A mesh set to dual quaternions is posed that way by everything that
    /// poses on the CPU, and hit there by a ray: the same places
    /// [`dual_quaternion_skin`] gives, which matrices do not.
    #[test]
    fn a_mesh_set_to_dual_quaternions_is_posed_and_hit_as_one() {
        use crate::core::{Bone, Object3D, ObjectId, Raycaster, Skeleton, SkinningMode};
        use crate::geometries::CylinderGeometry;
        use crate::materials::BasicMaterial;
        use crate::math::Color;
        use crate::scene::Scene;

        let mut geom =
            CylinderGeometry::new(1.0, 1.0, 4.0, 24, 12, true, 0.0, std::f32::consts::TAU);
        let (mut joints, mut weights) = (Vec::new(), Vec::new());
        for p in geom.positions().unwrap() {
            let up = (p.y / 4.0 + 0.5).clamp(0.0, 1.0);
            joints.extend([0.0, 1.0, 0.0, 0.0]);
            weights.extend([1.0 - up, up, 0.0, 0.0]);
        }
        geom.set_attribute("joint", BufferAttribute::new(joints, 4));
        geom.set_attribute("weight", BufferAttribute::new(weights, 4));
        let bone = || Bone {
            node: ObjectId::default(),
            inverse_bind: Matrix4::identity(),
        };
        // The head turned 170 degrees about the tube, and moved a little.
        let head = Matrix4::compose(
            Vector3::new(0.3, 0.5, -0.2),
            Quaternion::from_axis_angle(Vector3::new(0.0, 1.0, 0.0), 170f32.to_radians()),
            Vector3::new(1.0, 1.0, 1.0),
        );
        let mut skeleton = Skeleton::new(vec![bone(), bone()]);
        skeleton.bone_matrices = vec![Matrix4::identity(), head];
        let mut mesh = SkinnedMesh::new(
            geom.clone(),
            BasicMaterial::new(Color::WHITE).into(),
            skeleton,
        );
        let world = Matrix4::identity();
        let linear = mesh.posed_positions(&world).unwrap();
        mesh.skinning = SkinningMode::DualQuaternion;
        let dual = mesh.posed_positions(&world).unwrap();
        let want = dual_quaternion_skin(&geom, &[Matrix4::identity(), head]).unwrap();
        let want = &want.get_attribute("position").unwrap().array;
        let far = |a: &[f32], b: &[f32]| {
            a.iter()
                .zip(b)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0, f32::max)
        };
        assert!(far(&dual, want) < 1e-5, "{}", far(&dual, want));
        assert!(far(&linear, want) > 0.5);
        // The posed geometry, normals and all, and the palette the shaders get.
        let posed = mesh.posed_geometry(&world);
        assert!(far(&posed.get_attribute("position").unwrap().array, want) < 1e-5);
        let normals: Vec<Vector3> = (posed.get_attribute("normal").unwrap().array.chunks_exact(3))
            .map(|n| Vector3::new(n[0], n[1], n[2]))
            .collect();
        // Every normal still a unit long and level: a tube twisted about
        // itself is the same tube.
        assert!(normals
            .iter()
            .all(|n| (n.length() - 1.0).abs() < 1e-4 && n.y.abs() < 1e-4));
        let (palette, pad) = mesh.vertex_palette();
        assert_eq!(
            (palette.len(), palette[0].elements[15], pad.elements[15]),
            (2, 0.0, 0.0)
        );
        assert_eq!(
            &palette[0].elements[..8],
            &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0]
        );
        // Half way up, the tube is a unit from its axis still, where
        // matrices leave it a thread: a ray beside the axis meets it.
        let ring: Vec<Vector3> = (geom.positions().unwrap().enumerate())
            .filter(|(_, p)| p.y.abs() < 1e-4)
            .map(|(i, _)| Vector3::new(dual[i * 3], dual[i * 3 + 1], dual[i * 3 + 2]))
            .collect();
        assert!(ring.len() >= 24);
        // The middle of the ring's box: the tube's seam is two vertices in
        // one place, which would pull a mean towards it.
        let (lo, hi) = ring
            .iter()
            .fold((ring[0], ring[0]), |(lo, hi), p| (lo.min(*p), hi.max(*p)));
        let mid = (lo + hi) * 0.5;
        assert!(ring
            .iter()
            .all(|p| ((*p - mid).length() - 1.0).abs() < 1e-4));
        let mut scene = Scene::new();
        let id = scene.add(Object3D::skinned_mesh(mesh));
        scene.update_world();
        let from = mid + Vector3::new(0.7, 0.0, 5.0);
        let caster = Raycaster::new(from, Vector3::new(0.0, 0.0, -1.0), 0.0, f32::INFINITY);
        let hits = caster.intersect_objects(&scene.arena, scene.root, true);
        assert!(!hits.is_empty() && hits[0].object == id, "{}", hits.len());
        let want = 5.0 - (1.0f32 - 0.49).sqrt();
        assert!(
            (hits[0].distance - want).abs() < 0.05,
            "{} {want}",
            hits[0].distance
        );
        if let crate::core::ObjectKind::SkinnedMesh(m) = &mut scene.get_mut(id).unwrap().kind {
            m.skinning = SkinningMode::Linear;
        }
        assert!(caster
            .intersect_objects(&scene.arena, scene.root, true)
            .is_empty());
    }
}
