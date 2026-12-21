//! Particle effects as entities.

use threers_ecs::particles::*;
use threers_ecs::prelude::*;
use threers_ecs::testing::TestGame;

/// A hundred particles at once at the node's origin, still, for a second.
fn burst() -> Effect {
    Effect {
        capacity: 100,
        spawn: vec![Spawn::Burst {
            time: 0.0,
            count: 100,
            interval: 0.0,
            cycles: 1,
        }],
        init: vec![
            Init::Lifetime { min: 1.0, max: 1.0 },
            Init::Size { min: 0.5, max: 0.5 },
        ],
        update: vec![],
        render: Render::default(),
    }
}

fn game() -> TestGame {
    TestGame::new(|app| {
        let mut camera = PerspectiveCamera::new(50.0, 1.5, 0.1, 100.0);
        camera.position = Vector3::new(6.0, 3.0, 8.0);
        app.resource(MainCamera(camera));
        app.plugin(ParticlesPlugin);
    })
}

fn geometry(w: &World, id: Entity) -> &BufferGeometry {
    match &w.node(id).unwrap().kind {
        ObjectKind::Mesh(mesh) => &mesh.geometry,
        _ => panic!("an effect is a mesh"),
    }
}

#[test]
fn it_is_drawn_while_it_lives_and_hidden_after() {
    let mut game = game();
    let id = game.world().spawn_effect(burst(), 1).unwrap();
    game.frames(5);
    let w = game.world();
    assert!(w.node(id).unwrap().visible);
    assert_eq!(geometry(w, id).triangle_count(), 200);
    game.seconds(1.2);
    let w = game.world();
    assert_eq!(
        w.get::<ParticleEffect>(id)
            .unwrap()
            .simulation
            .particles()
            .alive(),
        0
    );
    assert!(!w.node(id).unwrap().visible);
}

/// Each quad faces the camera in the world, however its node is turned.
#[test]
fn quads_face_the_camera_under_a_turned_and_moved_node() {
    let mut game = game();
    let w = game.world();
    let mut parent = Object3D::group();
    parent.position = Vector3::new(1.0, -2.0, 0.5);
    parent.rotate_x(0.9);
    let parent = w.spawn(parent);
    let id = w.spawn_effect(burst(), 1).unwrap();
    w.scene.arena.attach(parent, id);
    w.node_mut(id).unwrap().rotate_y(1.3);
    game.frames(2);

    let w = game.world();
    w.scene.update_world();
    let camera = &w.resource::<MainCamera>().0;
    let view = (camera.target - camera.position).normalize();
    let world = w.node(id).unwrap().matrix_world;
    let points: Vec<Vector3> = geometry(w, id)
        .positions()
        .unwrap()
        .map(|p| p.apply_matrix4(&world))
        .collect();
    let [a, b, c] = geometry(w, id).triangle(0).map(|i| points[i as usize]);
    let normal = (b - a).cross(c - a).normalize();
    assert!(
        normal.dot(view) < -0.9999,
        "faces {normal:?}, seen along {view:?}"
    );
    assert!(((b - a).length() - 0.5).abs() < 1e-4);
}

#[test]
fn a_paused_effect_and_a_paused_game_hold_it_still() {
    let mut game = game();
    let id = game.world().spawn_effect(burst(), 1).unwrap();
    game.frames(3);
    let time = |game: &mut TestGame| {
        let w = game.world();
        w.get::<ParticleEffect>(id).unwrap().simulation.time()
    };
    let at = time(&mut game);
    assert!(at > 0.0);
    game.world().get_mut::<ParticleEffect>(id).unwrap().paused = true;
    game.frames(10);
    assert_eq!(time(&mut game), at);
    game.world().get_mut::<ParticleEffect>(id).unwrap().paused = false;
    game.world().resource_mut::<Time>().paused = true;
    game.frames(10);
    assert_eq!(time(&mut game), at);
}
