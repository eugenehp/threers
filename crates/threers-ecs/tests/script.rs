//! Scripts on entities: what they change lands, what they break stays theirs,
//! and files reload.

use threers_ecs::prelude::*;
use threers_ecs::script::{run_line, Script, ScriptErrors, ScriptEvent, ScriptHost, Scripting};

#[derive(Default, Debug, PartialEq)]
struct Health {
    hp: f32,
    alive: bool,
}
impl Component for Health {}
threers_ecs::reflect!(Health { hp, alive });

fn app() -> App {
    let mut app = App::new();
    app.plugin(Scripting);
    app.world.register::<Health>();
    app
}

fn named(app: &mut App, name: &str) -> Entity {
    let id = app.world.spawn(Object3D::group());
    app.world.node_mut(id).unwrap().name = name.into();
    id
}

#[test]
fn scripts_move_their_entity_and_change_its_components() {
    let mut app = app();
    let id = named(&mut app, "crate");
    app.world.insert(
        id,
        (
            Health {
                hp: 10.0,
                alive: true,
            },
            Script::new(
                "fn start() { this.ticks = 0; }
                 fn update(dt) {
                     this.ticks += 1;
                     this.position = this.position + vec3(1.0, 0.0, 0.0) * dt;
                     this.rotation.y = 0.5;
                     this.Health.hp -= 1.0;
                     this.Health.alive = this.Health.hp > 7.5;
                 }",
            ),
        ),
    );
    for _ in 0..3 {
        app.frame(0.25);
    }
    assert!(app.world.resource::<ScriptErrors>().0.is_empty());
    let node = app.world.node(id).unwrap();
    assert!((node.position.x - 0.75).abs() < 1e-6);
    let turned = threers::math::Quaternion::from_euler_xyz(0.0, 0.5, 0.0);
    assert!((node.quaternion.y - turned.y).abs() < 1e-6);
    assert_eq!(
        app.world.get::<Health>(id),
        Some(&Health {
            hp: 7.0,
            alive: false
        })
    );
    assert_eq!(run_line(&mut app.world, id, "this.ticks"), Ok("3".into()));
}

#[test]
fn only_what_a_script_changed_is_written_back() {
    let mut app = app();
    let id = named(&mut app, "ball");
    app.world.insert(
        id,
        Script::new("fn update(dt) { let p = this.position; this.seen = p.y; }"),
    );
    // A system after it moves the node; the script read it and must not undo it.
    app.system(move |w: &mut World| w.node_mut(id).unwrap().position.y += 1.0);
    for _ in 0..4 {
        app.frame(0.1);
    }
    assert_eq!(app.world.node(id).unwrap().position.y, 4.0);
    assert_eq!(run_line(&mut app.world, id, "this.seen"), Ok("3.0".into()));
}

#[test]
fn every_script_sees_the_frame_as_it_began() {
    // Two followers each step towards the other; in either order of running,
    // the same result, as each read the other's position before either moved.
    let mut app = app();
    let a = named(&mut app, "a");
    let b = named(&mut app, "b");
    app.world.node_mut(b).unwrap().position.x = 10.0;
    for (id, other) in [(a, "b"), (b, "a")] {
        let source = format!(
            "fn update(dt) {{ let o = position_of(find(\"{other}\")); this.position.x += (o.x - this.position.x) * 0.5; }}"
        );
        app.world.insert(id, Script::new(source));
    }
    app.frame(0.1);
    assert_eq!(app.world.node(a).unwrap().position.x, 5.0);
    assert_eq!(app.world.node(b).unwrap().position.x, 5.0);
}

#[test]
fn scripts_spawn_despawn_send_and_read_input() {
    let mut app = app();
    let bullet = app.world.spawn(Object3D::group());
    app.world.insert(
        bullet,
        Health {
            hp: 1.0,
            alive: true,
        },
    );
    let prefab = app.world.capture_prefab(bullet).unwrap();
    app.world.despawn(bullet);
    app.world.script_prefab("bullet", prefab);
    let gun = named(&mut app, "gun");
    app.world.insert(
        gun,
        Script::new(
            "fn update(dt) {
                 if key_pressed(\"Space\") { spawn_prefab(\"bullet\", vec3(1.0, 2.0, 3.0)); send(\"fired\"); }
                 if action(\"quit\") { despawn(me()); }
                 print(\"t=\" + time());
             }",
        ),
    );
    app.world.resource_mut::<Input>().bind("quit", Key::KeyQ);
    app.frame(0.1);
    assert_eq!(app.world.iter::<&Health>().count(), 0);
    app.world.resource_mut::<Input>().press(Key::Space);
    app.frame(0.1);
    let spawned: Vec<Entity> = app
        .world
        .iter::<(Entity, &Health)>()
        .map(|(e, _)| e)
        .collect();
    assert_eq!(spawned.len(), 1);
    assert_eq!(
        app.world.node(spawned[0]).unwrap().position,
        Vector3::new(1.0, 2.0, 3.0)
    );
    assert_eq!(
        app.world.events::<ScriptEvent>(),
        [ScriptEvent {
            name: "fired".into(),
            from: gun
        }]
    );
    app.world.resource_mut::<Input>().press(Key::KeyQ);
    app.frame(0.1);
    assert!(!app.world.is_alive(gun));
    let printed = &app.world.resource::<ScriptHost>().printed;
    assert!(printed.iter().any(|p| p.starts_with("t=")), "{printed:?}");
}

#[test]
fn a_broken_script_stops_alone() {
    let mut app = app();
    let good = named(&mut app, "good");
    app.world.insert(
        good,
        Script::new("fn update(dt) { this.position.x += 1.0; }"),
    );
    let cases = [
        (
            "syntax",
            "fn update(dt) { this.position.x += ; }",
            "compile",
        ),
        ("throws", "fn update(dt) { throw \"no\"; }", "no"),
        ("forever", "fn update(dt) { loop { } }", "operations"),
        ("unknown", "fn update(dt) { nonsense(); }", "nonsense"),
    ];
    let mut bad = Vec::new();
    for (name, source, _) in cases {
        let id = named(&mut app, name);
        app.world.insert(id, Script::new(source));
        bad.push(id);
    }
    app.frame(0.1);
    app.frame(0.1);
    assert_eq!(app.world.node(good).unwrap().position.x, 2.0);
    let errors = &app.world.resource::<ScriptErrors>().0;
    assert_eq!(errors.len(), cases.len());
    for ((id, error), (_, _, says)) in errors.iter().zip(cases) {
        assert!(bad.contains(id));
        assert!(
            error.to_lowercase().contains(says),
            "{error:?} should mention {says:?}"
        );
    }
}

#[test]
fn a_file_script_reloads_and_keeps_its_fields() {
    let dir = std::env::temp_dir().join(format!("threers-script-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("mover.rhai");
    std::fs::write(
        &path,
        "fn start() { this.count = 0; } fn update(dt) { this.count += 1; this.position.x = 1.0; }",
    )
    .unwrap();
    let mut app = app();
    let id = named(&mut app, "mover");
    app.world.insert(id, Script::file(&path));
    app.frame(0.1);
    assert_eq!(app.world.node(id).unwrap().position.x, 1.0);

    // A broken edit stops it; a fixed one brings it back with its count.
    let reload = |app: &mut App, source: &str| {
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&path, source).unwrap();
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
        file.set_modified(later).unwrap();
        // Files are looked at every quarter second of real time.
        app.frame(0.3);
    };
    reload(&mut app, "fn update(dt) { this.position.x = ; }");
    assert_eq!(app.world.resource::<ScriptErrors>().0.len(), 1);
    reload(
        &mut app,
        "fn update(dt) { this.count += 1; this.position.x = 2.0 + this.count; }",
    );
    assert!(app.world.resource::<ScriptErrors>().0.is_empty());
    assert_eq!(
        app.world.node(id).unwrap().position.x,
        4.0,
        "the count carried over"
    );
    std::fs::remove_dir_all(&dir).ok();
}
