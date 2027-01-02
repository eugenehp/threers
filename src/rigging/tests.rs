use super::*;
use crate::animation::{AnimationClip, KeyframeTrack, TrackTarget};
use crate::math::Quaternion;
use crate::utils::sdf_mesh::{capsule_union_mesh, Capsule};

/// A figure two units high that looks along +z, its arms `down` radians below
/// level.
fn figure(down: f64) -> BufferGeometry {
    figure_with(down, 0.24)
}

/// The same with its shoulders so far from its middle: nearer, and arms that
/// hang are sunk into its sides.
fn figure_with(down: f64, out: f64) -> BufferGeometry {
    let cap = |a: V3, b: V3, ra: f64, rb: f64| Capsule { a, b, ra, rb };
    let mut all = vec![
        cap([0.0, 1.0, 0.0], [0.0, 1.45, 0.0], 0.17, 0.2),
        cap([0.0, 1.5, 0.0], [0.0, 1.72, 0.0], 0.07, 0.07),
        cap([0.0, 1.82, 0.01], [0.0, 1.88, 0.01], 0.13, 0.12),
    ];
    for s in [-1.0, 1.0] {
        let shoulder = [out * s, 1.52, 0.0];
        let reach = |l: f64| add(shoulder, [l * s * down.cos(), -l * down.sin(), 0.0]);
        all.push(cap(shoulder, reach(0.5), 0.065, 0.05));
        all.push(cap(reach(0.5), reach(0.72), 0.05, 0.035));
        all.push(cap([0.11 * s, 1.0, 0.0], [0.13 * s, 0.1, 0.0], 0.1, 0.05));
        all.push(cap(
            [0.13 * s, 0.05, -0.02],
            [0.14 * s, 0.05, 0.17],
            0.05,
            0.04,
        ));
    }
    capsule_union_mesh(&all, 0.02)
}

fn close(a: V3, b: V3, by: f64) {
    assert!(norm(sub(a, b)) < by, "{a:?} {b:?}");
}

#[test]
fn a_figure_gets_a_skeleton() {
    for down in [0.1, 0.8] {
        let rig = Rig::fit(&figure(down), &FitOptions::default()).unwrap();
        let at = |n: &str| rig.joints()[rig.joint(n).unwrap()].at;
        assert_eq!(rig.joints().len(), 22);
        // Its left is at +x when it looks along +z.
        close(at("LeftArm"), [0.24, 1.52, 0.0], 0.07);
        close(at("RightArm"), [-0.24, 1.52, 0.0], 0.08);
        let elbow = 0.423 * 0.76;
        let (c, s) = (down.cos(), down.sin());
        close(
            at("LeftForeArm"),
            [0.24 + elbow * c, 1.52 - elbow * s, 0.0],
            0.08,
        );
        close(at("LeftUpLeg"), [0.11, 0.93, 0.0], 0.1);
        close(at("RightLeg"), [-0.12, 0.53, 0.0], 0.08);
        close(at("LeftFoot"), [0.13, 0.09, 0.0], 0.06);
        assert!(at("LeftToeBase")[2] > 0.08, "{:?}", at("LeftToeBase"));
        close(at("Head"), [0.0, 1.72, 0.0], 0.08);
        assert!(at("Hips")[1] > 0.9 && at("Hips")[1] < 1.15);
    }
}

#[test]
fn a_figure_that_lies_or_looks_away_gets_one_too() {
    let mut g = figure(0.5);
    // Up along z and looking along x.
    let p = g.get_attribute("position").unwrap().array.clone();
    let p = p
        .as_chunks::<3>()
        .0
        .iter()
        .flat_map(|[x, y, z]| [*z, *x, *y])
        .collect();
    g.set_attribute("position", BufferAttribute::new(p, 3));
    let options = FitOptions {
        up: [0.0, 0.0, 1.0],
        ..Default::default()
    };
    let rig = Rig::fit(&g, &options).unwrap();
    close(
        rig.joints()[rig.joint("LeftArm").unwrap()].at,
        [0.0, 0.24, 1.52],
        0.08,
    );
    // Turned round by hand.
    let options = FitOptions {
        front: Some([-1.0, 0.0, 0.0]),
        ..options
    };
    let rig = Rig::fit(&g, &options).unwrap();
    close(
        rig.joints()[rig.joint("LeftArm").unwrap()].at,
        [0.0, -0.24, 1.52],
        0.08,
    );
    // A ball has no limbs.
    let ball = [Capsule {
        a: [0.0; 3],
        b: [0.0, 0.1, 0.0],
        ra: 1.0,
        rb: 1.0,
    }];
    let e = Rig::fit(&capsule_union_mesh(&ball, 0.1), &FitOptions::default());
    assert!(e.is_err());
}

#[test]
fn skin_follows_its_own_bones() {
    let g = figure(0.9);
    let rig = Rig::fit(&g, &FitOptions::default()).unwrap();
    let out = rig.weigh(&g).unwrap();
    let joints = &out.get_attribute("joint").unwrap().array;
    let weights = &out.get_attribute("weight").unwrap().array;
    let at: Vec<_> = out.positions().unwrap().collect();
    let name = |i: usize| rig.joints()[joints[i] as usize].name.as_str();
    for (i, p) in at.iter().enumerate() {
        let sum: f32 = weights[i * 4..i * 4 + 4].iter().sum();
        assert!((sum - 1.0).abs() < 1e-5, "{sum}");
        let share = |of: &str| -> f32 {
            let k = (0..4).filter(|k| name(i * 4 + k).contains(of));
            k.map(|k| weights[i * 4 + k]).sum()
        };
        // The side of the belly is not the arm's beside it.
        if p.y > 1.0 && p.y < 1.2 && p.x.abs() < 0.19 {
            assert!(share("Arm") + share("Hand") < 0.05, "{p:?}");
        }
        if p.y < 0.42 && p.y > 0.25 {
            let own = if p.x > 0.0 { "LeftLeg" } else { "RightLeg" };
            assert!(share(own) > 0.5, "{p:?} {}", share(own));
        }
        if p.y > 1.88 {
            assert!(share("Head") > 0.8, "{p:?}");
        }
    }
    // Neighbours follow nearly the same.
    let all = |v: u32| {
        let mut w = vec![0.0f32; rig.joints().len()];
        for k in v as usize * 4..v as usize * 4 + 4 {
            w[joints[k] as usize] += weights[k];
        }
        w
    };
    for t in 0..out.triangle_count() {
        let [a, b, _] = out.triangle(t).map(all);
        let d: f32 = a.iter().zip(&b).map(|(a, b)| (a - b).abs()).sum();
        assert!(d < 0.9, "{d}");
    }
}

/// Puts a rig in a scene and gives its joints other names and lengths.
fn stand(scene: &mut Scene, down: f64) -> (Bones, Rigged) {
    let g = figure(down);
    let rig = Rig::fit(&g, &FitOptions::default()).unwrap();
    let root = scene.root;
    let material = crate::materials::StandardMaterial::default().into();
    let rigged = rig.add_to(scene, root, &g, material).unwrap();
    let bones = Bones::of(scene, rigged.joints[0]).unwrap();
    (bones, rigged)
}

#[test]
fn a_rigged_mesh_is_where_it_was_and_bends() {
    let mut scene = Scene::new();
    let (bones, rigged) = stand(&mut scene, 0.2);
    let posed = |scene: &Scene| {
        let o = scene.get(rigged.mesh).unwrap();
        let crate::core::ObjectKind::SkinnedMesh(m) = &o.kind else {
            panic!()
        };
        (
            m.posed_positions(&o.matrix_world).unwrap(),
            m.geometry.clone(),
        )
    };
    let (p, g) = posed(&scene);
    let rest = &g.get_attribute("position").unwrap().array;
    assert!(p.iter().zip(rest).all(|(a, b)| (a - b).abs() < 1e-5));
    let arm = bones.nodes()[bones.find("LeftArm").unwrap()];
    scene.get_mut(arm).unwrap().quaternion =
        Quaternion::from_axis_angle(Vector3::new(0.0, 0.0, 1.0), 1.0);
    scene.update_world();
    let (p, _) = posed(&scene);
    let high = |p: &[f32]| {
        p.as_chunks::<3>()
            .0
            .iter()
            .map(|p| p[1])
            .fold(0.0, f32::max)
    };
    assert!(high(&p) < 2.3 && high(&p) > 1.95, "{}", high(&p));
}

#[test]
fn a_motion_is_carried_to_other_proportions_and_another_rest_pose() {
    let mut scene = Scene::new();
    let (from, _) = stand(&mut scene, 0.0);
    // The other has its arms down, is half as large and called otherwise.
    let holder = {
        let mut o = Object3D::group();
        o.scale = Vector3::new(0.5, 0.5, 0.5);
        o.position = Vector3::new(3.0, 0.0, 0.0);
        scene.add(o)
    };
    let g = figure(0.9);
    let rig = Rig::fit(&g, &FitOptions::default()).unwrap();
    let mut joints = rig.joints().to_vec();
    for j in &mut joints {
        let side = |n: &str, s: &str| n.replace("Left", "").replace("Right", "").to_lowercase() + s;
        j.name = match j.name.as_str() {
            n if n.starts_with("Left") => side(n, "_l"),
            n if n.starts_with("Right") => side(n, "_r"),
            "Hips" => "pelvis".into(),
            n => n.to_lowercase(),
        };
    }
    let rig = Rig::new(joints).unwrap();
    let material = crate::materials::StandardMaterial::default().into();
    let other = rig.add_to(&mut scene, holder, &g, material).unwrap();
    let to = Bones::of(&mut scene, other.joints[0]).unwrap();
    let pairs = match_names(&from, &to);
    assert_eq!(pairs.len(), 22, "{pairs:?}");

    let node = |n: &str| from.nodes()[from.find(n).unwrap()];
    let hips = scene.get(node("Hips")).unwrap().position;
    let clip = AnimationClip::new(
        "raise",
        1.0,
        vec![
            KeyframeTrack::quaternion(
                node("LeftArm"),
                TrackTarget::Quaternion,
                vec![0.0, 1.0],
                vec![
                    Quaternion::IDENTITY,
                    Quaternion::from_axis_angle(Vector3::new(0.0, 0.0, 1.0), 1.2),
                ],
            ),
            KeyframeTrack::vector(
                node("Hips"),
                TrackTarget::Position,
                vec![0.0, 1.0],
                vec![hips, hips + Vector3::new(0.0, 0.0, 1.0)],
            ),
        ],
    );
    let out = retarget(&clip, &from, &to, &pairs, &RetargetOptions::default()).unwrap();
    let play = |scene: &mut Scene, clip: &AnimationClip, t: f32| {
        for track in &clip.tracks {
            let o = scene.get_mut(track.object).unwrap();
            match track.target {
                TrackTarget::Position => o.position = track.sample_vector(t).unwrap(),
                _ => o.quaternion = track.sample_quaternion(t).unwrap(),
            }
        }
        scene.update_world();
    };
    for t in [0.0, 0.5, 1.0] {
        play(&mut scene, &clip, t);
        play(&mut scene, &out, t);
        let at = |id| scene.get(id).unwrap().world_position();
        for (a, b) in [
            ("LeftArm", "LeftForeArm"),
            ("LeftForeArm", "LeftHand"),
            ("LeftUpLeg", "LeftLeg"),
        ] {
            let way = |bones: &Bones, a: usize, b: usize| {
                (at(bones.nodes()[b]) - at(bones.nodes()[a])).normalize()
            };
            let (i, j) = (from.find(a).unwrap(), from.find(b).unwrap());
            let other = |i: usize| pairs.iter().find(|p| p.0 == i).unwrap().1;
            let (u, v) = (way(&from, i, j), way(&to, other(i), other(j)));
            assert!(u.dot(v) > 0.9999, "{t} {a}: {u:?} {v:?}");
        }
        let p = at(other.joints[0]);
        assert!((p.z - 0.5 * t).abs() < 0.03, "{p:?}");
    }
}

#[test]
fn a_standing_foot_does_not_slide() {
    let mut scene = Scene::new();
    let (from, _) = stand(&mut scene, 0.3);
    let (to, _) = stand(&mut scene, 0.3);
    let node = |n: &str| from.nodes()[from.find(n).unwrap()];
    // The hips go forward while the left foot stays: the leg turns back. With
    // another stride it would slide.
    let hips = scene.get(node("Hips")).unwrap().position;
    let keys = 20;
    let times: Vec<f32> = (0..=keys).map(|i| i as f32 / keys as f32).collect();
    let (a, c) = (
        from.at(from.find("LeftUpLeg").unwrap()),
        from.at(from.find("LeftFoot").unwrap()),
    );
    let long = a.distance_to(c);
    let mut places = Vec::new();
    let mut turns = Vec::new();
    for &t in &times {
        let angle = 0.5 * (t - 0.5);
        places.push(hips + Vector3::new(0.0, long * (angle.cos() - 1.0), long * angle.sin()));
        turns.push(Quaternion::from_axis_angle(
            Vector3::new(1.0, 0.0, 0.0),
            angle,
        ));
    }
    let clip = AnimationClip::new(
        "step",
        1.0,
        vec![
            KeyframeTrack::vector(node("Hips"), TrackTarget::Position, times.clone(), places),
            KeyframeTrack::quaternion(node("LeftUpLeg"), TrackTarget::Quaternion, times, turns),
        ],
    );
    let pairs = match_names(&from, &to);
    let slide = |plant_feet: bool, scene: &mut Scene| {
        let options = RetargetOptions {
            stride: Some(0.8),
            plant_feet,
            ..Default::default()
        };
        let out = retarget(&clip, &from, &to, &pairs, &options).unwrap();
        let foot = to.nodes()[to.find("LeftFoot").unwrap()];
        let mut z = Vec::new();
        for i in 0..=10 {
            for track in &out.tracks {
                let t = i as f32 / 10.0;
                let o = scene.get_mut(track.object).unwrap();
                match track.target {
                    TrackTarget::Position => o.position = track.sample_vector(t).unwrap(),
                    _ => o.quaternion = track.sample_quaternion(t).unwrap(),
                }
            }
            scene.update_world();
            z.push(scene.get(foot).unwrap().world_position().z);
        }
        let most = z.iter().copied().fold(f32::MIN, f32::max);
        most - z.iter().copied().fold(f32::MAX, f32::min)
    };
    let (held, loose) = (slide(true, &mut scene), slide(false, &mut scene));
    assert!(loose > 0.05 && held < 0.1 * loose, "{held} {loose}");
}

#[test]
fn arms_that_hang_by_the_sides_are_found() {
    // From nearly down to against the chest under the shoulders.
    for down in [1.2f64, 1.4, 1.5] {
        let rig = Rig::fit(&figure(down), &FitOptions::default()).unwrap();
        let at = |n: &str| rig.joints()[rig.joint(n).unwrap()].at;
        let (c, s) = (down.cos(), down.sin());
        let reach = |side: f64, l: f64| [side * (0.24 + l * c), 1.52 - l * s, 0.0];
        for (name, side) in [("Left", 1.0), ("Right", -1.0)] {
            close(at(&format!("{name}Arm")), reach(side, 0.0), 0.06);
            close(at(&format!("{name}ForeArm")), reach(side, 0.32), 0.08);
            close(at(&format!("{name}Hand")), reach(side, 0.57), 0.08);
        }
        close(at("Head"), [0.0, 1.72, 0.0], 0.08);
    }
}

/// A figure with hands: each a palm, four fingers and a thumb that points
/// forward. Gives where each finger starts and ends, by hand and by finger.
fn with_hands(down: f64) -> (BufferGeometry, Vec<[V3; 2]>) {
    with_hands_on(down, &[1.0, -1.0])
}

/// The same with hands on some sides only: the others end in a stump, as a
/// fist does.
fn with_hands_on(down: f64, sides: &[f64]) -> (BufferGeometry, Vec<[V3; 2]>) {
    let mut all = vec![figure(down)];
    let mut ends = Vec::new();
    for &s in sides {
        let way = [s * down.cos(), -down.sin(), 0.0];
        let wrist = add([0.24 * s, 1.52, 0.0], scale(way, 0.72));
        let front = [0.0, 0.0, 1.0];
        let at = |l: f64, f: f64| add(wrist, add(scale(way, l), scale(front, f)));
        let mut caps = vec![Capsule {
            a: at(0.0, 0.0),
            b: at(0.07, 0.0),
            ra: 0.035,
            rb: 0.042,
        }];
        let thumb = [at(0.03, 0.03), at(0.075, 0.1)];
        caps.push(Capsule {
            a: thumb[0],
            b: thumb[1],
            ra: 0.011,
            rb: 0.009,
        });
        ends.push(thumb);
        for (k, long) in [0.085, 0.095, 0.088, 0.07].into_iter().enumerate() {
            let f = 0.033 - 0.022 * k as f64;
            let finger = [at(0.09, f), at(0.09 + long, 1.9 * f)];
            caps.push(Capsule {
                a: finger[0],
                b: finger[1],
                ra: 0.009,
                rb: 0.008,
            });
            ends.push(finger);
        }
        all.push(capsule_union_mesh(&caps, 0.004));
    }
    // The pieces as one mesh.
    let mut position = Vec::new();
    let mut index = Vec::new();
    for g in &all {
        let first = position.len() as u32 / 3;
        position.extend(&g.get_attribute("position").unwrap().array);
        index.extend(g.index.as_ref().unwrap().iter().map(|i| i + first));
    }
    let mut g = BufferGeometry::new();
    g.set_attribute("position", BufferAttribute::new(position, 3));
    g.set_index(index);
    (g, ends)
}

#[test]
fn hands_get_fingers() {
    for down in [0.2, 1.1] {
        let (g, ends) = with_hands(down);
        let options = FitOptions {
            fingers: true,
            ..Default::default()
        };
        let rig = Rig::fit(&g, &options).unwrap();
        assert_eq!(rig.joints().len(), 52);
        let names = ["Thumb", "Index", "Middle", "Ring", "Pinky"];
        for (h, side) in ["Left", "Right"].iter().enumerate() {
            let hand = rig.joint(&format!("{side}Hand")).unwrap();
            assert_eq!(rig.joints()[hand].end, None);
            for (f, finger) in names.iter().enumerate() {
                let [from, to] = ends[h * 5 + f];
                let joint = |k: usize| {
                    let i = rig.joint(&format!("{side}Hand{finger}{k}")).unwrap();
                    rig.joints()[i].clone()
                };
                let (a, b, c) = (joint(1), joint(2), joint(3));
                assert_eq!((a.parent, b.parent), (Some(hand), rig.joint(&a.name)));
                // The tip is the finger's, and the joints are along it in turn.
                let tip = c.end.unwrap();
                close(tip, add(to, scale(unit(sub(to, from)), 0.008)), 0.012);
                let way = unit(sub(to, from));
                let on = |p: V3| dot(sub(p, from), way);
                let off = |p: V3| norm(sub(sub(p, from), scale(way, on(p))));
                assert!(on(b.at) < on(c.at) && on(c.at) < on(tip), "{finger}");
                assert!(
                    on(a.at) < on(b.at) && on(a.at) < 0.03,
                    "{finger} {}",
                    on(a.at)
                );
                assert!(off(b.at) < 0.012 && off(c.at) < 0.008, "{finger}");
            }
        }
        // Each finger's skin follows its own joints.
        let out = rig.weigh(&g).unwrap();
        let joints = &out.get_attribute("joint").unwrap().array;
        let weights = &out.get_attribute("weight").unwrap().array;
        let [_, tip] = ends[1];
        let at: Vec<_> = out.positions().unwrap().collect();
        let near = (0..at.len())
            .min_by(|&a, &b| {
                let far = |i: usize| norm(sub(at[i].to_array().map(f64::from), tip));
                far(a).total_cmp(&far(b))
            })
            .unwrap();
        let own: f32 = (0..4)
            .filter(|k| {
                rig.joints()[joints[near * 4 + k] as usize]
                    .name
                    .contains("LeftHandIndex")
            })
            .map(|k| weights[near * 4 + k])
            .sum();
        assert!(own > 0.8, "{own}");
    }
    // Without its fingers a hand is refused, if they were asked for.
    let options = FitOptions {
        fingers: true,
        ..Default::default()
    };
    let e = Rig::fit(&figure(0.2), &options).unwrap_err();
    assert!(e.0.contains("finger"), "{e}");
    // Unless fists are let be: then each hand has its fingers or none.
    let options = FitOptions {
        fists: true,
        ..options
    };
    let rig = Rig::fit(&figure(0.2), &options).unwrap();
    assert_eq!(rig.joints().len(), 22);
    let (g, _) = with_hands_on(0.2, &[1.0]);
    let rig = Rig::fit(&g, &options).unwrap();
    assert_eq!(rig.joints().len(), 37);
    assert!(rig.joint("LeftHandIndex1").is_some() && rig.joint("RightHandIndex1").is_none());
    let right = &rig.joints()[rig.joint("RightHand").unwrap()];
    close(
        right.end.unwrap(),
        [
            -0.24 - 0.755 * 0.2f64.cos(),
            1.52 - 0.755 * 0.2f64.sin(),
            0.0,
        ],
        0.03,
    );
}

/// A figure on a chair: its thighs forward, its shins down. With `up`, its
/// left leg is stretched out forward instead.
fn seated(up: bool) -> BufferGeometry {
    let cap = |a: V3, b: V3, ra: f64, rb: f64| Capsule { a, b, ra, rb };
    let mut all = vec![
        cap([0.0, 1.0, 0.0], [0.0, 1.45, 0.0], 0.17, 0.2),
        cap([0.0, 1.5, 0.0], [0.0, 1.72, 0.0], 0.07, 0.07),
        cap([0.0, 1.82, 0.01], [0.0, 1.88, 0.01], 0.13, 0.12),
    ];
    for s in [-1.0, 1.0] {
        let shoulder = [0.24 * s, 1.52, 0.0];
        let reach = |l: f64| add(shoulder, [l * s * 0.8, -l * 0.6, 0.0]);
        all.push(cap(shoulder, reach(0.5), 0.065, 0.05));
        all.push(cap(reach(0.5), reach(0.72), 0.05, 0.035));
        let knee = [0.12 * s, 0.98, 0.45];
        all.push(cap([0.11 * s, 1.0, 0.0], knee, 0.1, 0.07));
        if up && s > 0.0 {
            all.push(cap(knee, [0.13 * s, 0.96, 0.9], 0.07, 0.05));
            all.push(cap(
                [0.13 * s, 0.94, 0.93],
                [0.13 * s, 1.1, 0.95],
                0.05,
                0.04,
            ));
        } else {
            all.push(cap(knee, [0.13 * s, 0.55, 0.47], 0.07, 0.05));
            all.push(cap(
                [0.13 * s, 0.5, 0.45],
                [0.14 * s, 0.5, 0.64],
                0.05,
                0.04,
            ));
        }
    }
    capsule_union_mesh(&all, 0.02)
}

#[test]
fn a_figure_that_sits_gets_a_skeleton() {
    let rig = Rig::fit(&seated(false), &FitOptions::default()).unwrap();
    let at = |n: &str| rig.joints()[rig.joint(n).unwrap()].at;
    assert_eq!(rig.joints().len(), 22);
    for (name, s) in [("Left", 1.0), ("Right", -1.0)] {
        close(at(&format!("{name}Arm")), [0.24 * s, 1.52, 0.0], 0.09);
        close(at(&format!("{name}UpLeg")), [0.11 * s, 1.0, 0.0], 0.12);
        // A knee and an ankle are where the lines of the limb meet.
        close(at(&format!("{name}Leg")), [0.12 * s, 0.98, 0.45], 0.04);
        close(at(&format!("{name}Foot")), [0.13 * s, 0.53, 0.47], 0.03);
        let toe = rig.joints()[rig.joint(&format!("{name}ToeBase")).unwrap()].end;
        close(toe.unwrap(), [0.14 * s, 0.5, 0.68], 0.06);
    }
    close(at("Head"), [0.0, 1.72, 0.0], 0.09);
    close(at("Hips"), [0.0, 1.03, 0.0], 0.12);
    // With one leg out, which nothing tells from the front but the other.
    let rig = Rig::fit(&seated(true), &FitOptions::default()).unwrap();
    let at = |n: &str| rig.joints()[rig.joint(n).unwrap()].at;
    close(at("LeftLeg"), [0.12, 0.98, 0.45], 0.04);
    close(at("RightLeg"), [-0.12, 0.98, 0.45], 0.04);
    close(at("LeftFoot"), [0.13, 0.96, 0.9], 0.04);
    assert!(at("LeftFoot")[2] > 0.8 && at("RightFoot")[1] < 0.65);
}

#[test]
fn arms_sunk_into_the_sides_are_found() {
    let straight = std::f64::consts::FRAC_PI_2;
    // Against the sides all the way down, and in them: at 0.2 an arm's
    // middle is on the chest's surface.
    for (out, down) in [(0.24, straight), (0.22, straight), (0.2, 1.5), (0.18, 1.5)] {
        let rig = Rig::fit(&figure_with(down, out), &FitOptions::default())
            .unwrap_or_else(|e| panic!("{out} {down}: {e}"));
        assert_eq!(rig.joints().len(), 22);
        let at = |n: &str| rig.joints()[rig.joint(n).unwrap()].at;
        let (c, s) = (down.cos(), down.sin());
        let reach = |side: f64, l: f64| [side * (out + l * c), 1.52 - l * s, 0.0];
        for (name, side) in [("Left", 1.0), ("Right", -1.0)] {
            close(at(&format!("{name}Arm")), reach(side, 0.0), 0.05);
            close(at(&format!("{name}ForeArm")), reach(side, 0.32), 0.06);
            close(at(&format!("{name}Hand")), reach(side, 0.57), 0.06);
        }
        close(at("Head"), [0.0, 1.72, 0.0], 0.08);
        close(at("LeftUpLeg"), [0.11, 0.93, 0.0], 0.1);
        // And its skin goes with them.
        if out == 0.2 {
            let g = figure_with(down, out);
            let skinned = rig.weigh(&g).unwrap();
            let joints = &skinned.get_attribute("joint").unwrap().array;
            let weights = &skinned.get_attribute("weight").unwrap().array;
            let hand = reach(1.0, 0.7);
            let points: Vec<_> = skinned.positions().unwrap().collect();
            let near = (0..points.len())
                .min_by(|&a, &b| {
                    let far = |i: usize| norm(sub(points[i].to_array().map(f64::from), hand));
                    far(a).total_cmp(&far(b))
                })
                .unwrap();
            let own: f32 = (0..4)
                .filter(|k| {
                    let name = &rig.joints()[joints[near * 4 + k] as usize].name;
                    name.starts_with("LeftHand") || name.starts_with("LeftForeArm")
                })
                .map(|k| weights[near * 4 + k])
                .sum();
            assert!(own > 0.7, "{own}");
        }
    }
    // Wholly inside, there is nothing to find.
    let e = Rig::fit(&figure_with(straight, 0.1), &FitOptions::default()).unwrap_err();
    assert!(e.0.contains("arm"), "{e}");
}
