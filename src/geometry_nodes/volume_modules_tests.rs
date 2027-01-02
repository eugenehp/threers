//! Volume modules: merged, billowed, cropped and coarsened, against
//! what each must keep.

use super::geometry::{Geometry, Instances};
use super::volume::{GridKind, Volume};
use super::volume_modules::*;
use crate::cameras::{Camera, PerspectiveCamera};
use crate::math::{Matrix4, Quaternion, Vector3};
use std::sync::Arc;

fn v(x: f32, y: f32, z: f32) -> Vector3 {
    Vector3::new(x, y, z)
}

/// A ball of smoke: 1 at its middle, thinning to nothing at `radius`.
fn puff(radius: f32, voxel: f32) -> Volume {
    let r = Vector3::ONE * radius;
    Volume::from_fn(-r, r, voxel, |p| (1.0 - p.length() / radius).max(0.0)).unwrap()
}

fn of(volume: Volume) -> Geometry {
    Geometry {
        volume: Some(volume),
        ..Default::default()
    }
}

fn placed(module: &Volume, at: &[Matrix4]) -> Geometry {
    Geometry::from_instances(Instances {
        references: vec![Arc::new(of(module.clone()))],
        reference_index: vec![0; at.len()].into(),
        transforms: at.to_vec().into(),
        ..Default::default()
    })
}

fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs().max(1e-12)
}

#[test]
fn modules_become_one_grid() {
    let ball = puff(1.0, 0.25);
    let one = mass(&ball);
    // Two a ball and a half apart: they overlap.
    let pair = placed(
        &ball,
        &[Matrix4::identity(), Matrix4::translation(v(1.5, 0.0, 0.0))],
    );
    let max = merge_modules(&pair, 0.25, Merge::Max).unwrap();
    assert!(max.instances.is_none());
    let grid = max.volume.as_ref().unwrap();
    assert_eq!((grid.kind, grid.voxel_size), (GridKind::Density, 0.25));
    // Each voxel the denser of the two balls there.
    let mut checked = 0;
    for (i, d) in grid.active() {
        let p = grid.centre(i[0], i[1], i[2]);
        let want = ball.sample(p).max(ball.sample(p - v(1.5, 0.0, 0.0)));
        assert!((d - want).abs() < 1e-5, "{p:?}: {d} not {want}");
        checked += 1;
    }
    assert!(checked > ball.active_count() && checked < 2 * ball.active_count());
    let m = mass(grid);
    assert!(m > 1.2 * one && m < 1.99 * one, "{m} of {one}");
    // Added, nothing is lost where they overlap.
    let add = merge_modules(&pair, 0.25, Merge::Add).unwrap();
    assert!(rel(mass(add.volume.as_ref().unwrap()), 2.0 * one) < 1e-5);
    let mid = add.volume.as_ref().unwrap().sample(v(0.75, 0.0, 0.0));
    assert!((mid - 2.0 * ball.sample(v(0.75, 0.0, 0.0))).abs() < 1e-5);

    // A module turned and grown: eight times the smoke at twice the size.
    let big = Matrix4::compose(
        v(3.0, 1.0, -2.0),
        Quaternion::from_euler_xyz(0.4, 1.1, -0.3),
        Vector3::ONE * 2.0,
    );
    let grown = merge_modules(&placed(&ball, &[big]), 0.25, Merge::Max).unwrap();
    let g = grown.volume.as_ref().unwrap();
    assert!(
        rel(mass(g), 8.0 * one) < 0.03,
        "{} of {}",
        mass(g),
        8.0 * one
    );
    // Its middle is where the instance put it.
    assert!((g.sample(v(3.0, 1.0, -2.0)) - ball.sample(Vector3::ZERO)).abs() < 0.1);
    assert_eq!(g.sample(v(0.0, 0.0, 0.0)), 0.0);

    // The geometry's own volume counts, and instances of instances.
    let mut both = placed(&ball, &[Matrix4::translation(v(4.0, 0.0, 0.0))]);
    both.volume = Some(ball.clone());
    let nested = Geometry::from_instances(Instances {
        references: vec![Arc::new(both)],
        reference_index: vec![0, 0].into(),
        transforms: vec![Matrix4::identity(), Matrix4::translation(v(0.0, 8.0, 0.0))].into(),
        ..Default::default()
    });
    let all = merge_modules(&nested, 0.25, Merge::Add).unwrap();
    assert!(rel(mass(all.volume.as_ref().unwrap()), 4.0 * one) < 1e-5);

    // A coarser grid holds about the same smoke in fewer voxels.
    let coarse = merge_modules(&pair, 0.5, Merge::Add).unwrap();
    let c = coarse.volume.as_ref().unwrap();
    assert!(rel(mass(c), 2.0 * one) < 0.05);
    assert!(c.active_count() * 4 < add.volume.as_ref().unwrap().active_count());

    // Nothing to merge gives nothing; kinds do not mix.
    assert!(merge_modules(&Geometry::default(), 0.25, Merge::Max)
        .unwrap()
        .volume
        .is_none());
    assert!(merge_modules(&pair, 0.0, Merge::Max).is_err());
    let shell = Volume::new_sdf(Vector3::ZERO, 0.25, 0.75).unwrap();
    let mut mixed = pair.clone();
    mixed.volume = Some(shell.clone());
    assert!(merge_modules(&mixed, 0.25, Merge::Max).is_err());
    assert!(merge_modules(&of(shell), 0.25, Merge::Add).is_err());
    assert_eq!(Merge::from_name("Add"), Some(Merge::Add));
    assert_eq!(Merge::from_name("Blend"), None);
}

#[test]
fn distances_merge_to_the_nearer_surface() {
    let band = 0.6;
    let ball = |c: Vector3| {
        let mut s = Volume::new_sdf(Vector3::ZERO, 0.2, band).unwrap();
        let (a, b) = s
            .index_range(c - Vector3::ONE * 2.0, c + Vector3::ONE * 2.0)
            .unwrap();
        for k in a[2]..=b[2] {
            for j in a[1]..=b[1] {
                for i in a[0]..=b[0] {
                    let d = s.centre(i, j, k).distance_to(c) - 1.0;
                    if d < band {
                        s.set(i, j, k, d.max(-band));
                    }
                }
            }
        }
        s
    };
    let unit = ball(Vector3::ZERO);
    let pair = placed(
        &unit,
        &[Matrix4::identity(), Matrix4::translation(v(1.2, 0.0, 0.0))],
    );
    let merged = merge_modules(&pair, 0.2, Merge::Max).unwrap();
    let m = merged.volume.as_ref().unwrap();
    assert_eq!((m.kind, m.background), (GridKind::Sdf, band));
    for p in [
        v(0.0, 0.0, 0.0),
        v(1.2, 0.0, 0.0),
        v(0.3, 0.0, 0.0),
        v(0.6, 0.9, 0.0),
        v(2.5, 0.0, 0.0),
        v(-1.3, 0.2, 0.1),
    ] {
        let want = (p.length() - 1.0)
            .min((p - v(1.2, 0.0, 0.0)).length() - 1.0)
            .clamp(-band, band);
        assert!(
            (m.sample(p) - want).abs() < 0.05,
            "{p:?}: {} not {want}",
            m.sample(p)
        );
    }
}

#[test]
fn billows_push_a_surface_out_by_no_more_than_asked() {
    for k in 0..200 {
        let p = v(
            k as f32 * 0.37,
            (k % 11) as f32 * 0.53,
            (k % 7) as f32 * 0.91,
        );
        let b = billowy(p, 4);
        assert!((0.0..=1.0).contains(&b));
    }
    let ball = puff(1.0, 0.1);
    let g = of(ball.clone());
    assert_eq!(billow(&g, 0.0, 2.0, 4, 0.0, 1).unwrap(), g);
    let out = billow(&g, 0.3, 2.0, 4, 0.0, 1).unwrap();
    let b = out.volume.as_ref().unwrap();
    // More smoke, and no further out than the amplitude.
    assert!(
        mass(b) > 1.1 * mass(&ball),
        "{} from {}",
        mass(b),
        mass(&ball)
    );
    let reach = b
        .active()
        .map(|(i, _)| b.centre(i[0], i[1], i[2]).length())
        .fold(0.0f32, f32::max);
    assert!(reach > 1.1 && reach <= 1.3 + 0.1, "{reach}");
    assert!(b.active().all(|(_, d)| d > 0.0 && d <= 1.0 + 1e-5));
    // Lumpy: the edge is further out one way than another.
    let edge = |dir: Vector3| {
        (0..200)
            .map(|k| k as f32 * 0.01)
            .find(|r| b.sample(dir * *r) <= 0.02)
            .unwrap()
    };
    let dirs = [
        v(1.0, 0.0, 0.0),
        v(0.0, 1.0, 0.0),
        v(0.0, 0.0, 1.0),
        v(-1.0, 0.0, 0.0),
        v(0.0, -1.0, 0.0),
        v(0.6, 0.8, 0.0),
        v(0.0, 0.6, -0.8),
    ];
    let radii: Vec<f32> = dirs.iter().map(|d| edge(*d)).collect();
    let (lo, hi) = radii
        .iter()
        .fold((9.0f32, 0.0f32), |(l, h), r| (l.min(*r), h.max(*r)));
    assert!(hi - lo > 0.03, "{radii:?}");
    // Another seed or time, other lumps; the same, the same.
    assert_eq!(billow(&g, 0.3, 2.0, 4, 0.0, 1).unwrap(), out);
    assert_ne!(billow(&g, 0.3, 2.0, 4, 0.0, 2).unwrap(), out);
    assert_ne!(billow(&g, 0.3, 2.0, 4, 0.5, 1).unwrap(), out);

    // A distance grid moves by the noise exactly: out, by at most the
    // amplitude.
    let band = 0.5;
    let mut shell = Volume::new_sdf(Vector3::ZERO, 0.1, band).unwrap();
    let (a, c) = shell
        .index_range(Vector3::ONE * -2.0, Vector3::ONE * 2.0)
        .unwrap();
    for k in a[2]..=c[2] {
        for j in a[1]..=c[1] {
            for i in a[0]..=c[0] {
                let d = shell.centre(i, j, k).length() - 1.0;
                if d < band {
                    shell.set(i, j, k, d.max(-band));
                }
            }
        }
    }
    let grown = billow(&of(shell.clone()), 0.2, 2.0, 3, 0.0, 4).unwrap();
    let s = grown.volume.as_ref().unwrap();
    let mut moved = 0;
    for (i, d) in shell.active() {
        let now = s.at(i[0], i[1], i[2]);
        assert!(now <= d + 1e-5 && now >= d - 0.2 - 1e-5, "{d} -> {now}");
        moved += (now < d - 0.01) as usize;
    }
    assert!(moved > shell.active_count() / 2);
}

#[test]
fn a_frustum_crop_keeps_what_the_camera_sees() {
    // A slab of fog far wider than the view.
    let fog = Volume::from_fn(v(-12.0, -1.0, -12.0), v(12.0, 1.0, 12.0), 0.5, |_| 0.5).unwrap();
    let mut camera = PerspectiveCamera::new(50.0, 1.5, 0.5, 9.0);
    camera.position = v(0.0, 0.5, 10.0);
    camera.look_at(v(0.0, 0.0, 0.0));
    let vp = camera.projection_matrix().multiply(&camera.view_matrix());
    let ndc = |p: Vector3| {
        let e = &vp.elements;
        let w = e[3] * p.x + e[7] * p.y + e[11] * p.z + e[15];
        (
            (e[0] * p.x + e[4] * p.y + e[8] * p.z + e[12]) / w,
            (e[1] * p.x + e[5] * p.y + e[9] * p.z + e[13]) / w,
            (e[2] * p.x + e[6] * p.y + e[10] * p.z + e[14]) / w,
            w,
        )
    };
    let inside = |p: Vector3, edge: f32| {
        let (x, y, z, w) = ndc(p);
        w > 0.0 && x.abs() <= edge && y.abs() <= edge && (0.0..=1.0).contains(&z)
    };
    let cropped = crop_to_frustum(&of(fog.clone()), &vp, 0.0);
    let c = cropped.volume.as_ref().unwrap();
    // All that is left is in view, and all that was in view is left.
    assert!(c
        .active()
        .all(|(i, _)| inside(c.centre(i[0], i[1], i[2]), 1.0 + 1e-4)));
    let seen = fog
        .active()
        .filter(|(i, _)| inside(fog.centre(i[0], i[1], i[2]), 1.0 - 1e-4))
        .count();
    assert!(c.active_count() >= seen && seen > 100);
    assert!(
        c.active_count() * 3 < fog.active_count(),
        "{} of {}",
        c.active_count(),
        fog.active_count()
    );
    // In front of the camera it is there; beside it, behind it and past
    // its far plane it is not.
    assert_eq!(c.sample(v(0.0, 0.0, 5.0)), 0.5);
    for gone in [v(10.0, 0.0, 8.0), v(0.0, 0.0, 11.5), v(0.0, 0.0, -6.0)] {
        assert_eq!(c.sample(gone), 0.0, "{gone:?}");
    }
    // Padding keeps a margin round the frame.
    let padded = crop_to_frustum(&of(fog.clone()), &vp, 0.5);
    let p = padded.volume.as_ref().unwrap();
    assert!(p.active_count() > c.active_count());
    assert!(p
        .active()
        .all(|(i, _)| inside(p.centre(i[0], i[1], i[2]), 1.5 + 1e-4)));
    assert_eq!(
        crop_to_frustum(&Geometry::default(), &vp, 0.0),
        Geometry::default()
    );
}

#[test]
fn a_coarser_volume_weighs_the_same() {
    let ball = puff(2.0, 0.125);
    for factor in [2u32, 3, 4] {
        let g = coarsen(&of(ball.clone()), factor).unwrap();
        let c = g.volume.as_ref().unwrap();
        assert_eq!(c.voxel_size, 0.125 * factor as f32);
        assert!(
            rel(mass(c), mass(&ball)) < 1e-4,
            "×{factor}: {} of {}",
            mass(c),
            mass(&ball)
        );
        assert!(c.active_count() * (factor.pow(3) as usize) < ball.active_count() * 2);
        // The same smoke in the same place.
        for p in [
            v(0.0, 0.0, 0.0),
            v(1.0, 0.0, 0.0),
            v(0.0, -1.0, 0.5),
            v(3.0, 0.0, 0.0),
        ] {
            assert!(
                (c.sample(p) - ball.sample(p)).abs() < 0.25,
                "×{factor} {p:?}"
            );
        }
    }
    assert_eq!(coarsen(&of(ball.clone()), 1).unwrap(), of(ball.clone()));
    assert_eq!(coarsen(&of(ball.clone()), 0).unwrap(), of(ball));
}

#[test]
fn thin_smoke_is_pruned() {
    let ball = puff(1.0, 0.1);
    let kept = prune_below(&of(ball.clone()), 0.5);
    let k = kept.volume.as_ref().unwrap();
    assert!(k.active().all(|(_, d)| d >= 0.5));
    let dense = ball.active().filter(|(_, d)| *d >= 0.5).count();
    assert_eq!(k.active_count(), dense);
    assert!(k.blocks.len() < ball.blocks.len());
    assert_eq!(prune_below(&of(ball.clone()), 0.0), of(ball));
    // Distances are not densities.
    let mut shell = Volume::new_sdf(Vector3::ZERO, 0.1, 0.5).unwrap();
    shell.set(0, 0, 0, -0.2);
    assert_eq!(prune_below(&of(shell.clone()), 0.4), of(shell));
}

#[test]
fn the_tools_are_nodes() {
    // A plume: one puff, instanced up a line, merged, billowed, cropped
    // to the shot, and a light copy for its shadow.
    let src = |out: &str| {
        format!(
            r#"{{"nodes": [
        {{"id": "at", "type": "Position"}},
        {{"id": "len", "type": "VectorMath", "inputs": {{"Operation": "Length", "A": {{"node": "at"}}}}}},
        {{"id": "fall", "type": "Math", "inputs": {{"Operation": "Subtract", "A": 1.0, "B": {{"node": "len", "socket": "Value"}}}}}},
        {{"id": "dens", "type": "Math", "inputs": {{"Operation": "Maximum", "A": {{"node": "fall"}}, "B": 0.0}}}},
        {{"id": "puff", "type": "VolumeCube", "inputs": {{"Density": {{"node": "dens"}}, "Resolution": 8}}}},
        {{"id": "spine", "type": "MeshLine", "inputs": {{"Count": 3, "Start Location": [0, 0, 0], "Offset": [0, 3, 0]}}}},
        {{"id": "inst", "type": "InstanceOnPoints", "inputs": {{"Points": {{"node": "spine"}}, "Instance": {{"node": "puff"}}}}}},
        {{"id": "one", "type": "MergeVolumes", "inputs": {{"Geometry": {{"node": "inst"}}, "Voxel Size": 0.25, "Mode": "Add"}}}},
        {{"id": "lumpy", "type": "BillowVolume", "inputs": {{"Volume": {{"node": "one"}}, "Amplitude": 0.3, "Scale": 2.0, "Seed": 3}}}},
        {{"id": "shot", "type": "FrustumCropVolume", "inputs": {{"Volume": {{"node": "one"}}, "Camera": [0, 0, 6], "Target": [0, 0, 0], "FOV": 30, "Aspect": 1, "Padding": 0}}}},
        {{"id": "light", "type": "CoarsenVolume", "inputs": {{"Volume": {{"node": "one"}}, "Factor": 2}}}},
        {{"id": "thick", "type": "PruneVolume", "inputs": {{"Volume": {{"node": "one"}}, "Threshold": 0.5}}}}
        ], "output": {{"node": "{out}"}}}}"#
        )
    };
    let run = |out: &str| {
        super::NodeTree::from_json(&src(out))
            .unwrap()
            .evaluate()
            .unwrap()
    };
    let puff = run("puff").volume.unwrap();
    let one = run("one");
    let grid = one.volume.as_ref().unwrap();
    assert!(one.instances.is_none());
    assert!(
        rel(mass(grid), 3.0 * mass(&puff)) < 1e-4,
        "{} of {}",
        mass(grid),
        3.0 * mass(&puff)
    );
    assert!(mass(run("lumpy").volume.as_ref().unwrap()) > 1.05 * mass(grid));
    // The shot sees the puff at the origin, not the ones above it.
    let shot = run("shot").volume.unwrap();
    assert!(shot.sample(v(0.1, 0.1, 0.1)) > 0.5);
    assert!(shot
        .active()
        .all(|(i, _)| shot.centre(i[0], i[1], i[2]).y < 2.5));
    assert!(rel(mass(&shot), mass(&puff)) < 0.1);
    let light = run("light").volume.unwrap();
    assert!(rel(mass(&light), mass(grid)) < 1e-4 && light.voxel_size == 0.5);
    assert!(run("thick").volume.unwrap().active().all(|(_, d)| d >= 0.5));
    let bad = src("one").replace(r#""Mode": "Add""#, r#""Mode": "Blend""#);
    assert!(super::NodeTree::from_json(&bad)
        .unwrap()
        .evaluate()
        .is_err());
}
