//! Agents on a mesh baked from a real scene.

use threers_ecs::nav::*;
use threers_ecs::prelude::*;
use threers_ecs::testing::TestGame;

/// A 20 by 20 floor, and a wall across it with a gap at one end.
fn level(app: &mut App) -> Vec<Entity> {
    let white = || Material::Basic(BasicMaterial::new(Color::WHITE));
    let mut floor = Object3D::mesh(Mesh::new(PlaneGeometry::new(20.0, 20.0), white()));
    floor.rotate_x(-std::f32::consts::FRAC_PI_2);
    let mut wall = Object3D::mesh(Mesh::new(BoxGeometry::new(16.0, 3.0, 0.5), white()));
    wall.position = Vector3::new(-2.0, 1.5, 0.0);
    vec![app.world.spawn(floor), app.world.spawn(wall)]
}

fn game() -> (TestGame, Vec<Entity>) {
    let mut roots = Vec::new();
    let game = TestGame::new(|app| {
        roots = level(app);
        let mesh = bake(&mut app.world, &roots, &NavMeshConfig::default()).unwrap();
        app.plugin(NavPlugin::new(mesh));
    });
    (game, roots)
}

fn walker(w: &mut World, at: Vector3) -> Entity {
    let mut node = Object3D::group();
    node.position = at;
    let id = w.spawn(node);
    w.attach_agent(id, AgentParams::default()).unwrap();
    id
}

/// On the ground plane.
fn flat(a: Vector3, b: Vector3) -> f32 {
    ((a.x - b.x).powi(2) + (a.z - b.z).powi(2)).sqrt()
}

#[test]
fn it_goes_round_the_wall_and_says_when_it_is_there() {
    let (mut game, _) = game();
    let from = Vector3::new(-5.0, 0.0, 5.0);
    let to = Vector3::new(-5.0, 0.0, -5.0);
    let id = walker(game.world(), from);
    game.world().walk_to(id, to).unwrap();

    let (mut arrivals, mut widest) = (0, f32::MIN);
    for _ in 0..1200 {
        game.frames(1);
        let p = game.world().node(id).unwrap().position;
        widest = widest.max(p.x);
        // The wall, and the agent's radius round it.
        let inside = p.x < 6.3 && p.z.abs() < 0.6;
        assert!(!inside, "walked through the wall at {p:?}");
        arrivals += game.world().events::<Arrived>().len();
    }
    assert!(
        widest > 6.0,
        "the gap is past x = 6, and it went to {widest}"
    );
    assert!(flat(game.world().node(id).unwrap().position, to) < 0.5);
    assert_eq!(arrivals, 1);
}

/// The agent is in the world whatever its node hangs from.
#[test]
fn a_node_under_a_moved_and_scaled_parent_stands_where_the_agent_is() {
    let (mut game, _) = game();
    let w = game.world();
    let mut parent = Object3D::group();
    parent.position = Vector3::new(3.0, 0.4, 2.0);
    parent.scale = Vector3::new(2.0, 2.0, 2.0);
    parent.rotate_y(0.7);
    let parent = w.spawn(parent);
    let id = w.spawn_under(parent, Object3D::group());
    w.attach_agent(id, AgentParams::default()).unwrap();
    w.walk_to(id, Vector3::new(8.0, 0.0, 8.0)).unwrap();
    game.frames(600);
    let w = game.world();
    let (at, _) = w.world_transform(id).unwrap();
    assert!(at.distance_to(w.agent(id).unwrap().position()) < 1e-3);
    assert!(flat(at, Vector3::new(8.0, 0.0, 8.0)) < 0.5, "{at:?}");
}

#[test]
fn a_despawned_agent_leaves_the_crowd() {
    let (mut game, _) = game();
    let w = game.world();
    let a = walker(w, Vector3::new(2.0, 0.0, 5.0));
    let b = walker(w, Vector3::new(4.0, 0.0, 5.0));
    w.despawn(a);
    w.remove::<NavAgent>(b);
    game.frames(1);
    assert!(game.resource::<Nav>().crowd().is_empty());
    assert_eq!(
        game.world().walk_to(b, Vector3::ZERO),
        Err(CrowdError::UnknownAgent)
    );
}

/// New ground: those on it carry on, those off it are told of.
#[test]
fn agents_move_over_to_a_new_mesh() {
    let (mut game, roots) = game();
    let w = game.world();
    let stays = walker(w, Vector3::new(1.0, 0.0, 1.5));
    let loses_its_floor = walker(w, Vector3::new(9.0, 0.0, 9.0));
    w.walk_to(stays, Vector3::new(1.0, 0.0, -1.5)).unwrap();
    // The wall goes and the floor shrinks to a quarter.
    w.despawn(roots[1]);
    w.node_mut(roots[0]).unwrap().scale = Vector3::new(0.5, 0.5, 1.0);
    let mesh = bake(w, &roots[..1], &NavMeshConfig::default()).unwrap();
    assert_eq!(w.set_nav_mesh(mesh), vec![loses_its_floor]);
    assert!(!w.has::<NavAgent>(loses_its_floor));
    assert_eq!(w.resource::<Nav>().crowd().len(), 1);

    // Three units straight on, where the old way round was some twenty.
    game.seconds(2.0);
    let at = game.world().node(stays).unwrap().position;
    assert!(flat(at, Vector3::new(1.0, 0.0, -1.5)) < 0.5, "{at:?}");
}
