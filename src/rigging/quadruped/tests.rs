use super::*;
use crate::core::BufferAttribute;
use crate::rigging::{walk_pose, Gait, WalkOptions};

/// Boxes as one mesh, each from its least corner to its most.
pub(crate) fn boxes(all: &[([f32; 3], [f32; 3])]) -> BufferGeometry {
    let mut places = Vec::new();
    let mut index = Vec::new();
    for (lo, hi) in all {
        let base = (places.len() / 3) as u32;
        for k in 0..8 {
            let pick = |a: usize| if k >> a & 1 == 1 { hi[a] } else { lo[a] };
            places.extend([pick(0), pick(1), pick(2)]);
        }
        // Each face's four corners, facing out.
        for f in [
            [0, 2, 3, 1],
            [4, 5, 7, 6],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 4, 6, 2],
            [1, 3, 7, 5],
        ] {
            index.extend([f[0], f[1], f[2], f[0], f[2], f[3]].map(|i: u32| base + i));
        }
    }
    let mut g = BufferGeometry::new();
    g.set_attribute("position", BufferAttribute::new(places, 3));
    g.set_index(index);
    g
}

/// An animal of boxes looking along `front` (+1 or −1 on z): a trunk, four
/// legs, a neck and head at one end and a thin tail at the other.
pub(crate) fn animal(front: f32) -> BufferGeometry {
    let z = |a: f32, b: f32| if front > 0.0 { (a, b) } else { (-b, -a) };
    let part = |x: [f32; 2], y: [f32; 2], zs: (f32, f32)| ([x[0], y[0], zs.0], [x[1], y[1], zs.1]);
    let mut all = vec![
        part([-0.3, 0.3], [1.0, 1.6], z(-1.0, 1.0)),
        // Neck and head.
        part([-0.15, 0.15], [1.3, 1.9], z(1.0, 1.5)),
        part([-0.2, 0.2], [1.6, 2.0], z(1.5, 2.1)),
        // A tail.
        part([-0.04, 0.04], [1.45, 1.55], z(-2.2, -1.0)),
    ];
    for x in [-0.3f32, 0.1] {
        all.push(part([x, x + 0.2], [0.0, 1.0], z(0.7, 0.9)));
        all.push(part([x, x + 0.2], [0.0, 1.0], z(-0.9, -0.7)));
    }
    boxes(&all)
}

fn at(rig: &Rig, name: &str) -> V3 {
    rig.joints()[rig.joint(name).unwrap_or_else(|| panic!("no joint {name}"))].at
}

#[test]
fn an_animal_gets_its_joints() {
    for front in [1.0f32, -1.0] {
        let f = f64::from(front);
        let rig = Rig::fit_quadruped(&animal(front), &QuadrupedOptions::default()).unwrap();
        // Along the back, from the hind legs to the head, in the trunk.
        let back = ["Hips", "Spine", "Chest", "Neck", "Head"].map(|n| at(&rig, n));
        for pair in back.windows(2) {
            assert!(pair[1][2] * f > pair[0][2] * f + 0.1, "{front}: {back:?}");
        }
        assert!((back[0][2] * f + 0.8).abs() < 0.05 && (back[2][2] * f - 0.8).abs() < 0.05);
        for p in &back[..3] {
            assert!(p[0].abs() < 0.02 && p[1] > 1.3 && p[1] < 1.6, "{p:?}");
        }
        assert!(
            back[4][1] > back[2][1] + 0.1,
            "the head is carried over the back"
        );
        let head = rig.joints()[rig.joint("Head").unwrap()].end.unwrap();
        assert!(head[2] * f > 1.9);
        // Each leg down its own column, its foot near the ground.
        for (end, z) in [("Front", 0.8), ("Hind", -0.8)] {
            // The animal's left is +x when it looks along +z.
            for (side, x) in [("Left", 0.2 * f), ("Right", -0.2 * f)] {
                let [hip, knee, foot] =
                    ["UpLeg", "Leg", "Foot"].map(|j| at(&rig, &format!("{end}{side}{j}")));
                for p in [hip, knee, foot] {
                    assert!((p[0] - x).abs() < 0.06, "{end}{side}: {p:?}");
                    assert!((p[2] * f - z).abs() < 0.12, "{end}{side}: {p:?}");
                }
                assert!(hip[1] > 1.0 && hip[1] < 1.5, "{hip:?}");
                assert!(knee[1] > 0.4 && knee[1] < 0.8 && foot[1] > 0.05 && foot[1] < 0.3);
                // Bent a little, the front forward and the hind back.
                let bend = (knee[2] - 0.5 * (hip[2] + foot[2])) * f;
                assert!(
                    if end == "Front" {
                        bend > 0.01
                    } else {
                        bend < -0.01
                    },
                    "{bend}"
                );
                let parent = rig.joints()[rig.joint(&format!("{end}{side}UpLeg")).unwrap()].parent;
                let want = if end == "Front" { "Chest" } else { "Hips" };
                assert_eq!(parent, rig.joint(want));
            }
        }
        // The tail, out behind.
        let tail = ["Tail1", "Tail2", "Tail3"].map(|n| at(&rig, n));
        assert!(
            tail[0][2] * f < -1.0 && tail[2][2] * f < tail[0][2] * f - 0.4,
            "{tail:?}"
        );
        assert!(tail
            .iter()
            .all(|p| (p[1] - 1.5).abs() < 0.06 && p[0].abs() < 0.03));
        assert_eq!(rig.joints().len(), 5 + 12 + 3);
    }
}

#[test]
fn the_front_can_be_given_and_no_tail_asked_for() {
    // Told that it looks the other way, it is taken so: head for tail.
    let wrong = QuadrupedOptions {
        front: Some([0.0, 0.0, -1.0]),
        tail: 0,
        ..QuadrupedOptions::default()
    };
    let rig = Rig::fit_quadruped(&animal(1.0), &wrong).unwrap();
    assert!(at(&rig, "Chest")[2] < at(&rig, "Hips")[2]);
    assert!(at(&rig, "FrontLeftFoot")[0] < 0.0);
    assert!(rig.joint("Tail1").is_none());
    // Lying along x with z up.
    let mut turned = animal(1.0);
    let places: Vec<f32> = turned
        .positions()
        .unwrap()
        .flat_map(|p| [p.z, p.x, p.y])
        .collect();
    turned.set_attribute("position", BufferAttribute::new(places, 3));
    let options = QuadrupedOptions {
        up: [0.0, 0.0, 1.0],
        ..QuadrupedOptions::default()
    };
    let rig = Rig::fit_quadruped(&turned, &options).unwrap();
    assert!(at(&rig, "Head")[0] > at(&rig, "Chest")[0] + 0.3);
    assert!(at(&rig, "Head")[2] > 1.5);
    assert!(at(&rig, "HindRightFoot")[2] < 0.3);
}

#[test]
fn what_is_no_animal_is_refused() {
    let default = QuadrupedOptions::default();
    // A box on the ground: nothing parts its feet.
    let slab = boxes(&[([-1.0, 0.0, -1.0], [1.0, 1.0, 1.0])]);
    assert!(Rig::fit_quadruped(&slab, &default).is_err());
    // Two legs only.
    let two = boxes(&[
        ([-0.3, 1.0, -1.0], [0.3, 1.6, 1.0]),
        ([-0.1, 0.0, 0.7], [0.1, 1.0, 0.9]),
        ([-0.1, 0.0, -0.9], [0.1, 1.0, -0.7]),
    ]);
    let e = Rig::fit_quadruped(&two, &default).unwrap_err();
    assert!(e.0.contains("four feet"), "{e}");
    let up = QuadrupedOptions {
        front: Some([0.0, 1.0, 0.0]),
        ..default
    };
    assert!(Rig::fit_quadruped(&animal(1.0), &up).is_err());
}

#[test]
fn a_fitted_animal_can_be_weighed_and_walked() {
    let mesh = animal(1.0);
    let rig = Rig::fit_quadruped(&mesh, &QuadrupedOptions::default()).unwrap();
    let weighed = rig.weigh(&mesh).unwrap();
    assert!(weighed.attributes.contains_key("joint") && weighed.attributes.contains_key("weight"));
    for gait in [Gait::Walk, Gait::Trot, Gait::Pace, Gait::Gallop] {
        let (root, legs) = rig.walk_legs(gait).unwrap();
        assert_eq!((rig.joints()[root].name.as_str(), legs.len()), ("Hips", 4));
        let options = WalkOptions::for_legs(&rig, &legs).gait(gait);
        let pose = walk_pose(&rig, root, &legs, &options, 0.3).unwrap();
        assert_eq!(pose.turns.len(), 12);
    }
    assert!(rig.walk_legs(Gait::Biped).is_err());
}
