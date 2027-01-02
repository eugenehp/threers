//! A skinned mesh set to blend its bones as dual quaternions is drawn that
//! way by the vertex stage of each renderer: a tube twisted end against end
//! keeps its width where matrices pinch it to a thread, and is the same
//! picture as the mesh posed on the CPU.

use threers::cameras::PerspectiveCamera;
use threers::core::{Bone, BufferAttribute, Mesh, Object3D, Skeleton, SkinnedMesh};
use threers::geometries::CylinderGeometry;
use threers::materials::BasicMaterial;
use threers::math::{Color, Matrix4, Quaternion, Vector3};
use threers::scene::Scene;
use threers::SkinningMode;

const N: u32 = 128;

fn camera() -> PerspectiveCamera {
    let fov: f32 = 30.0;
    let d = N as f32 / (2.0 * (fov.to_radians() / 2.0).tan());
    let mut c = PerspectiveCamera::new(fov, 1.0, 0.1, 1000.0);
    c.position = Vector3::new(0.0, 0.0, d);
    c.look_at(Vector3::ZERO);
    c
}

/// A tube 28 across and 90 tall, its foot on one bone and its head on
/// another that is turned 170 degrees about the tube's own axis, with the
/// weights running evenly between.
fn tube(mode: SkinningMode) -> SkinnedMesh {
    let mut geom =
        CylinderGeometry::new(14.0, 14.0, 90.0, 40, 24, true, 0.0, std::f32::consts::TAU);
    let ys: Vec<f32> = geom.positions().unwrap().map(|p| p.y).collect();
    let (mut joints, mut weights) = (Vec::new(), Vec::new());
    for y in ys {
        let up = (y / 90.0 + 0.5).clamp(0.0, 1.0);
        joints.extend([0.0, 1.0, 0.0, 0.0]);
        weights.extend([1.0 - up, up, 0.0, 0.0]);
    }
    geom.set_attribute("joint", BufferAttribute::new(joints, 4));
    geom.set_attribute("weight", BufferAttribute::new(weights, 4));
    // Bones that are no nodes of the scene: the matrices are as set here.
    let bone = || Bone {
        node: threers::core::ObjectId::default(),
        inverse_bind: Matrix4::identity(),
    };
    let mut skeleton = Skeleton::new(vec![bone(), bone()]);
    let twist = Quaternion::from_axis_angle(Vector3::new(0.0, 1.0, 0.0), 170f32.to_radians());
    skeleton.bone_matrices = vec![Matrix4::identity(), Matrix4::from_quaternion(twist)];
    let mut mesh = SkinnedMesh::new(geom, BasicMaterial::new(Color::WHITE).into(), skeleton);
    mesh.skinning = mode;
    mesh
}

fn scene(object: Object3D) -> Scene {
    let mut s = Scene::new();
    s.background = Color::from_hex(0x000000);
    s.add(object);
    s
}

/// How many pixels of a row are lit.
fn width(px: &[u8], row: u32) -> usize {
    (0..N)
        .filter(|x| px[((row * N + x) * 4) as usize] > 127)
        .count()
}

fn check(name: &str, mut draw: impl FnMut(&mut Scene) -> Vec<u8>) {
    let linear = draw(&mut scene(Object3D::skinned_mesh(tube(
        SkinningMode::Linear,
    ))));
    let dual = draw(&mut scene(Object3D::skinned_mesh(tube(
        SkinningMode::DualQuaternion,
    ))));
    // Near its foot the tube is 28 across as screws; matrices have begun
    // to pinch it there, to |0.92 + 0.08·e^(170°i)| of that, which is 24.
    let foot = N / 2 + 38;
    let (thin, full) = (width(&linear, foot), width(&dual, foot));
    assert!((22..=25).contains(&thin), "{name}: {thin}");
    assert!((26..=30).contains(&full), "{name}: {full}");
    // Half way up, matrices leave cos 85° of it, under three pixels; as
    // screws it is as wide as at its foot.
    let (pinched, whole) = (width(&linear, N / 2), width(&dual, N / 2));
    eprintln!("{name}: {pinched} px across the middle as matrices, {whole} as dual quaternions");
    assert!(pinched <= 4, "{name}: {pinched}");
    assert!((26..=30).contains(&whole), "{name}: {whole}");
    // And the picture of the mesh posed on the CPU, drawn as a plain mesh.
    let posed = tube(SkinningMode::DualQuaternion).posed_geometry(&Matrix4::identity());
    let plain = Mesh::new((*posed).clone(), BasicMaterial::new(Color::WHITE).into());
    let cpu = draw(&mut scene(Object3D::mesh(plain)));
    let differ = (0..(N * N) as usize)
        .filter(|i| (cpu[i * 4] > 127) != (dual[i * 4] > 127))
        .count();
    let lit = (0..(N * N) as usize).filter(|i| dual[i * 4] > 127).count();
    assert!(
        lit > 2000 && differ * 200 < lit,
        "{name}: {differ} of {lit} pixels differ"
    );
}

#[test]
fn wgpu_blends_bones_as_dual_quaternions() {
    let Ok(mut r) = threers::HeadlessRenderer::builder().size(N, N).build() else {
        eprintln!("skipping: no GPU adapter");
        return;
    };
    check("wgpu", |s| r.render_to_rgba(s, &camera()));
}

#[cfg(feature = "metal")]
#[test]
fn metal_blends_bones_as_dual_quaternions() {
    use threers::metal::{MetalError, MetalHeadlessRenderer};
    let mut m = match MetalHeadlessRenderer::builder().size(N, N).build() {
        Ok(m) => m,
        Err(MetalError::NoDevice) => {
            eprintln!("skipping: no Metal device on this machine");
            return;
        }
        Err(e) => panic!("metal renderer: {e:?}"),
    };
    check("metal", |s| m.render_to_rgba(s, &camera()).expect("metal"));
}
