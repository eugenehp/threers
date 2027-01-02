use super::*;
use crate::core::{Mesh, Object3D, ObjectId, ObjectKind};
use crate::geometries::BoxGeometry;
use crate::materials::{Material, StandardMaterial};
use crate::math::Color;
use crate::scene::Scene;
use std::sync::Arc;

fn mesh(name: &str, color: Color) -> Object3D {
    let mut o = Object3D::mesh(Mesh::new(
        BoxGeometry::new(1.0, 1.0, 1.0),
        Material::Standard(StandardMaterial::new(color)),
    ));
    o.name = name.into();
    o
}

/// A cup on a table in a room.
fn room() -> (Scene, [ObjectId; 3]) {
    let mut s = Scene::new();
    let ids = [
        s.add(mesh("Cup", Color::WHITE)),
        s.add(mesh("Table", Color::new(0.5, 0.25, 0.0))),
        s.add(mesh("Room", Color::new(0.2, 0.2, 0.2))),
    ];
    (s, ids)
}

fn material(s: &Scene, id: ObjectId) -> Arc<Material> {
    match &s.arena.get(id).unwrap().kind {
        ObjectKind::Mesh(m) => m.material.clone(),
        _ => panic!("not a mesh"),
    }
}

fn color(s: &mut Scene, path: &str) -> [f64; 3] {
    s.get_param(path).unwrap().as_vector().unwrap()
}

fn number(s: &mut Scene, path: &str) -> f64 {
    s.get_param(path).unwrap().as_number().unwrap()
}

#[test]
fn a_take_changes_the_scene_and_main_puts_it_back() {
    let (mut s, [cup, ..]) = room();
    let mut takes = Takes::new();
    takes
        .add(
            Take::new("Red")
                .set("Cup.material.color", Color::new(1.0, 0.0, 0.0))
                .set("Cup.scale.y", 2.0)
                .set("Cup.position", [0.0, 1.0, 0.0])
                .set("scene.fog.density", 0.5),
        )
        .unwrap();
    assert_eq!(takes.current(), MAIN_TAKE);
    takes.switch("Red", 0.0, &mut s).unwrap();
    assert_eq!(takes.current(), "Red");
    assert_eq!(color(&mut s, "Cup.material.color"), [1.0, 0.0, 0.0]);
    let o = s.get(cup).unwrap();
    assert_eq!((o.scale.x, o.scale.y, o.position.y), (1.0, 2.0, 1.0));
    assert_eq!(number(&mut s, "scene.fog.density"), 0.5);
    // What nothing overrides stays as it is.
    assert_eq!(color(&mut s, "Table.material.color"), [0.5, 0.25, 0.0]);

    takes.switch(MAIN_TAKE, 0.0, &mut s).unwrap();
    assert_eq!(color(&mut s, "Cup.material.color"), [1.0, 1.0, 1.0]);
    let o = s.get(cup).unwrap();
    assert_eq!((o.scale.y, o.position.y), (1.0, 0.0));
    assert_ne!(number(&mut s, "scene.fog.density"), 0.5);
    // Switching to the take it is in writes it again and changes nothing.
    takes.switch("Red", 0.0, &mut s).unwrap();
    takes.switch("Red", 0.0, &mut s).unwrap();
    takes.switch(MAIN_TAKE, 0.0, &mut s).unwrap();
    assert_eq!(s.get(cup).unwrap().scale.y, 1.0);
}

#[test]
fn what_changes_in_main_shows_through_takes_that_leave_it_alone() {
    // Main is the scene: moved while in a take, the table stays moved, and
    // the take's own change still goes back.
    let (mut s, [cup, table, _]) = room();
    let mut takes = Takes::new();
    takes
        .add(Take::new("Tall").set("Cup.scale.y", 3.0))
        .unwrap();
    takes.switch("Tall", 0.0, &mut s).unwrap();
    s.get_mut(table).unwrap().position.x = 4.0;
    takes.switch(MAIN_TAKE, 0.0, &mut s).unwrap();
    assert_eq!(s.get(table).unwrap().position.x, 4.0);
    assert_eq!(s.get(cup).unwrap().scale.y, 1.0);
}

#[test]
fn a_take_inherits_what_it_is_under() {
    let (mut s, [cup, ..]) = room();
    let mut takes = Takes::new();
    takes
        .add(
            Take::new("Red")
                .set("Cup.material.color", Color::new(1.0, 0.0, 0.0))
                .set("Cup.scale.y", 2.0)
                .camera("Front")
                .setting("samples", 64.0)
                .setting("width", 1920.0),
        )
        .unwrap();
    takes
        .add(
            Take::new("Red, tall")
                .under("Red")
                .set("Cup.scale.y", 5.0)
                .setting("samples", 256.0),
        )
        .unwrap();
    takes
        .add(
            Take::new("Red, tall, low")
                .under("Red, tall")
                .camera("Low")
                .set("Cup.position.y", -1.0),
        )
        .unwrap();
    takes
        .add(Take::new("Blue").set("Cup.material.color", Color::new(0.0, 0.0, 1.0)))
        .unwrap();

    takes.switch("Red, tall, low", 0.0, &mut s).unwrap();
    assert_eq!(color(&mut s, "Cup.material.color"), [1.0, 0.0, 0.0]);
    let o = s.get(cup).unwrap();
    assert_eq!((o.scale.y, o.position.y), (5.0, -1.0));
    // The nearest camera and settings up the tree.
    assert_eq!(takes.camera("Red"), Some("Front"));
    assert_eq!(takes.camera("Red, tall"), Some("Front"));
    assert_eq!(takes.camera("Red, tall, low"), Some("Low"));
    assert_eq!(takes.camera("Blue"), None);
    assert_eq!(
        takes.setting("Red, tall, low", "samples"),
        Some(256.0.into())
    );
    assert_eq!(
        takes.setting("Red, tall, low", "width"),
        Some(1920.0.into())
    );
    assert_eq!(takes.setting("Blue", "samples"), None);
    assert_eq!(takes.resolved("Red, tall, low").len(), 3);

    // Straight across to another branch: the first one's changes go back.
    takes.switch("Blue", 0.0, &mut s).unwrap();
    assert_eq!(color(&mut s, "Cup.material.color"), [0.0, 0.0, 1.0]);
    let o = s.get(cup).unwrap();
    assert_eq!((o.scale.y, o.position.y), (1.0, 0.0));

    assert_eq!(
        takes.names().collect::<Vec<_>>(),
        ["Main", "Red", "Red, tall", "Red, tall, low", "Blue"]
    );
    assert_eq!(takes.children(MAIN_TAKE), ["Red", "Blue"]);
    assert_eq!(takes.children("Red"), ["Red, tall"]);
}

#[test]
fn takes_replace_materials_by_name() {
    let (mut s, [cup, table, room]) = room();
    let before = [material(&s, cup), material(&s, table), material(&s, room)];
    let clay: Arc<Material> = Arc::new(Material::Standard(StandardMaterial::new(Color::new(
        0.6, 0.6, 0.6,
    ))));
    let mut takes = Takes::new();
    takes.add_material("Clay", clay.clone());
    takes.add_material(
        "Gold",
        Material::Standard(StandardMaterial::new(Color::new(1.0, 0.75, 0.25))),
    );
    takes
        .add(Take::new("Clay pass").materials(&["Cup", "Table", "Room"], "Clay"))
        .unwrap();
    takes
        .add(
            Take::new("Gold cup")
                .under("Clay pass")
                .material("Cup", "Gold")
                // A property of the material the take put on.
                .set("Cup.material.roughness", 0.125),
        )
        .unwrap();

    takes.switch("Clay pass", 0.0, &mut s).unwrap();
    for id in [cup, table, room] {
        assert!(Arc::ptr_eq(&material(&s, id), &clay));
    }
    takes.switch("Gold cup", 0.0, &mut s).unwrap();
    assert!(Arc::ptr_eq(&material(&s, table), &clay));
    assert_eq!(color(&mut s, "Cup.material.color"), [1.0, 0.75, 0.25]);
    assert_eq!(number(&mut s, "Cup.material.roughness"), 0.125);
    let rough = number(&mut s, "Table.material.roughness");
    takes.switch(MAIN_TAKE, 0.0, &mut s).unwrap();
    // The cup's own material was never touched, and the gold one is as it
    // was for the next take that uses it.
    assert_eq!(number(&mut s, "Cup.material.roughness"), rough);
    takes.switch("Gold cup", 0.0, &mut s).unwrap();
    assert_eq!(number(&mut s, "Cup.material.roughness"), 0.125);
    takes
        .add(Take::new("Plain gold").material("Cup", "Gold"))
        .unwrap();
    takes.switch("Plain gold", 0.0, &mut s).unwrap();
    assert_eq!(number(&mut s, "Cup.material.roughness"), rough);
    takes.switch(MAIN_TAKE, 0.0, &mut s).unwrap();
    for (id, was) in [cup, table, room].into_iter().zip(&before) {
        assert!(Arc::ptr_eq(&material(&s, id), was));
    }
    assert_eq!(color(&mut s, "Cup.material.color"), [1.0, 1.0, 1.0]);
}

#[test]
fn render_layers_hide_and_show() {
    let (mut s, [cup, table, room]) = room();
    let mut takes = Takes::new();
    takes
        .add(Take::new("Cup only").hide(&["Table", "Room"]))
        .unwrap();
    takes.add(Take::new("Set only").hide(&["Cup"])).unwrap();
    takes
        .add(Take::new("Cup on table").under("Cup only").show(&["Table"]))
        .unwrap();
    let seen = |s: &Scene| [cup, table, room].map(|id| s.get(id).unwrap().visible);
    takes.switch("Cup only", 0.0, &mut s).unwrap();
    assert_eq!(seen(&s), [true, false, false]);
    takes.switch("Cup on table", 0.0, &mut s).unwrap();
    assert_eq!(seen(&s), [true, true, false]);
    takes.switch("Set only", 0.0, &mut s).unwrap();
    assert_eq!(seen(&s), [false, true, true]);
    takes.switch(MAIN_TAKE, 0.0, &mut s).unwrap();
    assert_eq!(seen(&s), [true, true, true]);
}

#[test]
fn a_take_has_animation_of_its_own() {
    let (mut s, [cup, ..]) = room();
    let mut takes = Takes::new();
    takes
        .add(Take::new("Rise").animate("Cup.position.y", Keys::new().key(0.0, 0.0).key(2.0, 4.0)))
        .unwrap();
    takes
        .add(Take::new("Slide").animate("Cup.position.x", Keys::new().key(0.0, 0.0).key(2.0, -6.0)))
        .unwrap();
    // Switched to at a time, it is at that time.
    takes.switch("Rise", 1.0, &mut s).unwrap();
    assert_eq!(s.get(cup).unwrap().position.y, 2.0);
    assert_eq!(takes.update(1.5, &mut s).unwrap(), 1);
    assert_eq!(s.get(cup).unwrap().position.y, 3.0);
    // The other take moves it another way, from where main has it.
    takes.switch("Slide", 1.0, &mut s).unwrap();
    let p = s.get(cup).unwrap().position;
    assert_eq!((p.x, p.y), (-3.0, 0.0));
    takes.switch(MAIN_TAKE, 0.0, &mut s).unwrap();
    assert_eq!(takes.update(2.0, &mut s).unwrap(), 0);
    assert_eq!(s.get(cup).unwrap().position.x, 0.0);
}

#[test]
fn every_marked_take_renders_in_one_go() {
    let (mut s, [cup, ..]) = room();
    let mut takes = Takes::new();
    takes
        .add(
            Take::new("Short")
                .set("Cup.scale.y", 0.5)
                .camera("Top")
                .setting("samples", 16.0),
        )
        .unwrap();
    takes
        .add(Take::new("Tall").set("Cup.scale.y", 2.0))
        .unwrap();
    takes
        .add(Take::new("Draft").set("Cup.scale.y", 9.0).unmarked())
        .unwrap();
    takes.get_mut(MAIN_TAKE).unwrap().marked = false;
    takes.switch("Tall", 0.0, &mut s).unwrap();

    let mut frames = Vec::new();
    let done = takes
        .each(0.0, &mut s, |take, scene| {
            let height = scene.get(cup).unwrap().scale.y;
            frames.push((
                take.name.clone(),
                take.camera.clone(),
                take.settings.len(),
                height,
            ));
            assert_eq!(
                take.file_name("$parent/$take.$camera.$frame", 3),
                format!(
                    "Main/{}.{}.0003",
                    take.name,
                    take.camera.as_deref().unwrap_or("camera")
                )
            );
            Ok::<(), ParamError>(())
        })
        .unwrap();
    assert_eq!(done, 2);
    assert_eq!(
        frames,
        [
            ("Short".to_string(), Some("Top".to_string()), 1, 0.5),
            ("Tall".to_string(), None, 0, 2.0)
        ]
    );
    // Back in the take it was in.
    assert_eq!(takes.current(), "Tall");
    assert_eq!(s.get(cup).unwrap().scale.y, 2.0);

    // A render that fails stops the round, and the scene still goes back.
    let mut seen = 0;
    let failed = takes.each(0.0, &mut s, |take, _| {
        seen += 1;
        Err::<(), ParamError>(ParamError {
            param: take.name.clone(),
            message: "out of disk".into(),
        })
    });
    assert_eq!((seen, failed.unwrap_err().param.as_str()), (1, "Short"));
    assert_eq!(
        (takes.current(), s.get(cup).unwrap().scale.y),
        ("Tall", 2.0)
    );

    assert_eq!(
        takes.file_name("out/$take/$camera_$frame.png", "Short", 7),
        "out/Short/Top_0007.png"
    );
    assert_eq!(
        takes.file_name("$parent-$take.$frame", "Tall", 12345),
        "Main-Tall.12345"
    );
    takes.add(Take::new("a/b:c").under("Tall")).unwrap();
    assert_eq!(
        takes.file_name("$parent.$take.$camera", "a/b:c", 0),
        "Tall.a_b_c.camera"
    );
}

#[test]
fn what_cannot_be_written_is_reported_and_the_rest_is_made() {
    let (mut s, [cup, ..]) = room();
    let mut takes = Takes::new();
    takes
        .add(
            Take::new("Odd")
                .set("Nobody.scale.y", 2.0)
                .set("Cup.scale.y", 2.0)
                .set("Cup.visible", [1.0, 2.0, 3.0])
                .material("Cup", "Missing")
                .material("Nobody", "Missing"),
        )
        .unwrap();
    let e = takes.switch("Odd", 0.0, &mut s).unwrap_err();
    assert_eq!(e.param, "Cup.material");
    let failed: Vec<&str> = takes.errors().iter().map(|e| e.param.as_str()).collect();
    assert_eq!(
        failed,
        [
            "Cup.material",
            "Nobody.material",
            "Nobody.scale.y",
            "Cup.visible"
        ]
    );
    assert!(
        takes.errors()[0].message.contains("Missing"),
        "{:?}",
        takes.errors()
    );
    // It is in the take all the same, and comes back out of it whole.
    assert_eq!((takes.current(), s.get(cup).unwrap().scale.y), ("Odd", 2.0));
    takes.switch(MAIN_TAKE, 0.0, &mut s).unwrap();
    let o = s.get(cup).unwrap();
    assert_eq!((o.scale.y, o.visible), (1.0, true));

    assert_eq!(
        takes.switch("Nowhere", 0.0, &mut s).unwrap_err().message,
        "there is no such take"
    );
    assert!(takes.add(Take::new("Odd")).is_err());
    assert!(takes.add(Take::new("")).is_err());
    assert!(takes.add(Take::new("Lost").under("Nowhere")).is_err());
}

#[test]
fn takes_are_removed_with_what_is_under_them() {
    let (mut s, _) = room();
    let mut takes = Takes::new();
    takes.add(Take::new("A")).unwrap();
    takes.add(Take::new("A1").under("A")).unwrap();
    takes.add(Take::new("A1x").under("A1")).unwrap();
    takes.add(Take::new("B")).unwrap();
    assert!(takes.remove(MAIN_TAKE).is_err());
    // Not from under the scene.
    takes.switch("A1x", 0.0, &mut s).unwrap();
    assert!(takes.remove("A").is_err());
    assert!(takes.remove("A1x").is_err());
    takes.switch("B", 0.0, &mut s).unwrap();
    takes.remove("A1").unwrap();
    assert_eq!(takes.names().collect::<Vec<_>>(), ["Main", "A", "B"]);
    assert_eq!(takes.current(), "B");
    assert!(takes.remove("A1").is_err());
}

#[test]
fn a_look_can_be_kept_as_the_scene() {
    let (mut s, [cup, ..]) = room();
    let mut takes = Takes::new();
    takes
        .add(Take::new("Tall").set("Cup.scale.y", 3.0))
        .unwrap();
    takes.switch("Tall", 0.0, &mut s).unwrap();
    takes.keep();
    assert_eq!(takes.current(), MAIN_TAKE);
    takes.switch(MAIN_TAKE, 0.0, &mut s).unwrap();
    assert_eq!(s.get(cup).unwrap().scale.y, 3.0);
}

#[test]
fn takes_round_trip_through_json() {
    let mut takes = Takes::new();
    takes
        .add(
            Take::new("Red")
                .set("Cup.material.color", Color::new(1.0, 0.0, 0.0))
                .set("Cup.visible", false)
                .set("Cup.position", [1.0, 2.0, 3.0])
                .camera("Front")
                .setting("samples", 64.0)
                .setting("denoise", true),
        )
        .unwrap();
    takes
        .add(
            Take::new("Red \"moving\"")
                .under("Red")
                .animate(
                    "Cup.position.y",
                    Keys::new()
                        .eased(0.0, 0.0, Ease::Smooth)
                        .key(2.0, 4.0)
                        .after(Extrapolate::PingPong),
                )
                .material("Cup", "Gold")
                .unmarked(),
        )
        .unwrap();
    let text = takes.to_json();
    let back = Takes::from_json(&text).unwrap();
    for name in ["Main", "Red", "Red \"moving\""] {
        assert_eq!(back.get(name), takes.get(name), "{text}");
    }
    assert_eq!(back.names().count(), 3);
    assert_eq!(back.current(), MAIN_TAKE);

    // And the loaded ones work.
    let (mut s, [cup, ..]) = room();
    let mut back = back;
    back.add_material(
        "Gold",
        Material::Standard(StandardMaterial::new(Color::new(1.0, 0.8, 0.2))),
    );
    back.switch("Red \"moving\"", 1.0, &mut s).unwrap();
    let o = s.get(cup).unwrap();
    assert_eq!((o.position.x, o.position.y, o.visible), (1.0, 2.0, false));

    for bad in [
        "{",
        "{}",
        r#"{"takes": [{}]}"#,
        r#"{"takes": [{"name": "A", "parent": "B"}]}"#,
        r#"{"takes": [{"name": "A"}, {"name": "A"}]}"#,
        r#"{"takes": [{"name": "A", "overrides": [{"path": "x"}]}]}"#,
        r#"{"takes": [{"name": "A", "overrides": [{"value": 1}]}]}"#,
        r#"{"takes": [{"name": "A", "overrides": [{"path": "x", "value": "one"}]}]}"#,
        r#"{"takes": [{"name": "A", "materials": [{"object": "x"}]}]}"#,
    ] {
        assert!(Takes::from_json(bad).is_err(), "{bad}");
    }
}

#[test]
fn takes_work_on_anything_with_parameters() {
    struct Synth {
        cutoff: f64,
    }
    impl ParamTarget for Synth {
        fn read_param(&mut self, path: &str) -> Result<ParamValue, String> {
            match path {
                "cutoff" => Ok(self.cutoff.into()),
                _ => Err("a synth has no such property".into()),
            }
        }
        fn write_param(&mut self, path: &str, value: ParamValue) -> Result<(), String> {
            match (path, value.as_number()) {
                ("cutoff", Some(v)) => self.cutoff = v,
                _ => return Err("a synth has no such property".into()),
            }
            Ok(())
        }
    }
    impl TakeTarget for Synth {}
    let mut synth = Synth { cutoff: 200.0 };
    let mut takes = Takes::new();
    takes
        .add(
            Take::new("Bright")
                .set("cutoff", 4000.0)
                .material("Knob", "Gold"),
        )
        .unwrap();
    // It has no materials: that is said, and the value is set.
    let e = takes.switch("Bright", 0.0, &mut synth).unwrap_err();
    assert_eq!((e.param.as_str(), synth.cutoff), ("Knob.material", 4000.0));
    takes.switch(MAIN_TAKE, 0.0, &mut synth).unwrap();
    assert_eq!(synth.cutoff, 200.0);
}
