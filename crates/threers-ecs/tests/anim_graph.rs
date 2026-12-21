//! Animation graphs on scene nodes, held to `AnimationMixer` where both can
//! play the same thing.

use threers::animation::{
    AnimationClip, AnimationMixer, Interpolation, KeyframeTrack, TrackTarget,
};
use threers_ecs::anim_graph::*;
use threers_ecs::prelude::*;
use threers_ecs::testing::TestGame;

struct Character {
    root: Entity,
    hip: Entity,
    knee: Entity,
}

fn character(w: &mut World) -> Character {
    let root = w.spawn(Object3D::group());
    let mut hip = Object3D::group();
    hip.position = Vector3::new(0.0, 1.0, 0.0);
    let hip = w.spawn_under(root, hip);
    let mut knee = Object3D::group();
    knee.position = Vector3::new(0.0, -0.5, 0.1);
    let knee = w.spawn_under(hip, knee);
    Character { root, hip, knee }
}

/// The hip travels `stride` along z and bobs; the knee bends; a step track
/// switches the knee's scale.
fn gait(c: &Character, stride: f32) -> AnimationClip {
    let turn = |a: f32| Quaternion::from_axis_angle(Vector3::new(1.0, 0.0, 0.0), a);
    let mut scale = KeyframeTrack::vector(
        c.knee,
        TrackTarget::Scale,
        vec![0.0, 0.5],
        vec![Vector3::new(1.0, 1.0, 1.0), Vector3::new(2.0, 2.0, 2.0)],
    );
    scale.interpolation = Interpolation::Step;
    AnimationClip::new(
        "gait",
        1.0,
        vec![
            KeyframeTrack::vector(
                c.hip,
                TrackTarget::Position,
                vec![0.0, 0.25, 1.0],
                vec![
                    Vector3::new(0.0, 1.0, 0.0),
                    Vector3::new(0.0, 1.2, stride * 0.25),
                    Vector3::new(0.0, 1.0, stride),
                ],
            ),
            KeyframeTrack::quaternion(
                c.knee,
                TrackTarget::Quaternion,
                vec![0.0, 0.4, 1.0],
                vec![turn(0.0), turn(1.1), turn(0.0)],
            ),
            scale,
        ],
    )
}

fn single(w: &World, rig: &Rig, clip: &AnimationClip) -> Animator {
    let mut machine = StateMachine::new();
    let clip = rig.clip(w, clip).unwrap();
    let tree = BlendTree::from_clip(rig.skeleton().clone(), clip).unwrap();
    machine.add_state(State::new("only", tree));
    let mut animator = Animator::new(rig.skeleton().clone(), Params::new());
    animator.add_layer(Layer::new(machine)).unwrap();
    animator
}

/// One clip through a graph poses every node as the scene's own mixer does.
#[test]
fn one_clip_plays_as_the_mixer_plays_it() {
    let mut game = TestGame::new(|app| {
        app.plugin(AnimGraphPlugin);
    });
    let w = game.world();
    let c = character(w);
    let clip = gait(&c, 1.5);
    let rig = Rig::of(w, c.root);
    assert_eq!(rig.joints(), [c.hip, c.knee]);
    let animator = single(w, &rig, &clip);
    w.insert(c.root, AnimGraph::new(&rig, animator).unwrap());

    let mut other = World::new();
    let o = character(&mut other);
    let mut mixer = AnimationMixer::new();
    let action = mixer.clip_action(gait(&o, 1.5));
    mixer.actions[action].play();
    for frame in 0..200 {
        game.frames(1);
        mixer.update(&mut other.scene, 1.0 / 60.0);
        for (a, b) in [(c.hip, o.hip), (c.knee, o.knee)] {
            let (a, b) = (game.world().node(a).unwrap(), other.node(b).unwrap());
            // At the wrap and the step the two may round to either side.
            let phase = (frame + 1) % 30;
            if phase == 0 {
                continue;
            }
            assert!(a.position.distance_to(b.position) < 1e-3, "frame {frame}");
            assert!(a.scale.distance_to(b.scale) < 1e-3, "frame {frame}");
            assert!(
                a.quaternion.dot(b.quaternion).abs() > 0.99999,
                "frame {frame}"
            );
        }
    }
}

/// Root motion leaves the joint and moves the entity, the way it faces.
#[test]
fn root_motion_walks_the_entity_and_not_the_hip() {
    let mut game = TestGame::new(|app| {
        app.plugin(AnimGraphPlugin);
    });
    let w = game.world();
    let c = character(w);
    let quarter = std::f32::consts::FRAC_PI_2;
    w.node_mut(c.root).unwrap().rotate_y(quarter);
    let rig = Rig::of(w, c.root);
    let mut animator = single(w, &rig, &gait(&c, 1.5));
    let hip = rig.joint(c.hip).unwrap();
    animator
        .set_root_motion(Some(RootMotion::planar(hip)))
        .unwrap();
    w.insert(c.root, AnimGraph::new(&rig, animator).unwrap());
    // Four strides.
    game.frames(240);
    let w = game.world();
    let at = w.node(c.root).unwrap().position;
    assert!(at.distance_to(Vector3::new(6.0, 0.0, 0.0)) < 0.02, "{at:?}");
    let hip = w.node(c.hip).unwrap().position;
    assert!(hip.z.abs() < 1e-4 && hip.y >= 1.0 - 1e-4, "{hip:?}");
}

#[test]
fn a_mark_is_reported_once_a_stride() {
    let mut game = TestGame::new(|app| {
        app.plugin(AnimGraphPlugin);
    });
    let w = game.world();
    let c = character(w);
    let rig = Rig::of(w, c.root);
    let clip = rig.clip(w, &gait(&c, 1.0)).unwrap();
    let mut tree = BlendTree::new(rig.skeleton().clone());
    let node = tree.clip(clip).unwrap();
    tree.add_event(node, 0.4, 77).unwrap();
    tree.set_root(node).unwrap();
    let mut machine = StateMachine::new();
    machine.add_state(State::new("walk", tree));
    let mut animator = Animator::new(rig.skeleton().clone(), Params::new());
    animator.add_layer(Layer::new(machine)).unwrap();
    w.insert(c.root, AnimGraph::new(&rig, animator).unwrap());

    let mut heard = Vec::new();
    for _ in 0..210 {
        game.frames(1);
        heard.extend(game.world().events::<AnimEvent>());
    }
    assert_eq!(heard.len(), 4);
    assert!(heard.iter().all(|e| e.entity == c.root && e.event.id == 77));
}

#[test]
fn a_graph_for_another_skeleton_is_refused() {
    let mut w = World::new();
    let c = character(&mut w);
    let rig = Rig::of(&w, c.root);
    let shin = Rig::of(&w, c.hip);
    let animator = single(&w, &rig, &gait(&c, 1.0));
    assert!(matches!(
        AnimGraph::new(&shin, animator),
        Err(AnimError::JointCount {
            expected: 1,
            found: 2
        })
    ));
    let endless = AnimationClip::new("", 0.0, vec![]);
    assert!(matches!(
        rig.clip(&w, &endless),
        Err(AnimError::BadDuration)
    ));
}
