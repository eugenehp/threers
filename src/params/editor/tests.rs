use super::*;

fn plain() -> Mods {
    Mods::default()
}
fn command() -> Mods {
    Mods {
        meta: true,
        ..Mods::default()
    }
}

/// Two tracks and a constant; 100 pixels a second from the names' edge.
fn editor() -> KeyEditor {
    let mut p = Params::new();
    p.set("size", 2.0).unwrap();
    p.set_keys(
        "open",
        Keys::new().key(0.0, 0.0).key(1.0, 10.0).key(3.0, 4.0),
    )
    .unwrap();
    p.set_keys(
        "at",
        Keys::new()
            .key(0.0, [0.0, 1.0, 2.0])
            .key(2.0, [4.0, 1.0, 0.0]),
    )
    .unwrap();
    let mut e = KeyEditor::new(p);
    e.start = 0.0;
    e.scale = 100.0;
    e
}

fn drag(e: &mut KeyEditor, from: [f32; 2], to: [f32; 2], mods: Mods) {
    e.pointer_down(from[0], from[1], 1, Mods::default());
    e.pointer_move((from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0, mods);
    e.pointer_move(to[0], to[1], mods);
    e.pointer_up();
}

fn times(e: &KeyEditor, n: &str) -> Vec<f64> {
    e.keys(n).unwrap().keys().iter().map(|k| k.time).collect()
}

#[test]
fn only_keyed_parameters_are_tracks() {
    let e = editor();
    assert_eq!(e.rows(), ["open", "at"]);
    let k = KeyRef::new("open", 1.0);
    let p = e.place(&k, 0).unwrap();
    assert_eq!(p, [NAMES + 100.0, RULER + ROW / 2.0]);
    assert_eq!(
        e.hit(p),
        Hit::Key {
            key: k,
            component: 0
        }
    );
    assert_eq!(e.hit([5.0, RULER + ROW * 1.5]), Hit::Name("at".into()));
    assert_eq!(e.hit([5.0, 290.0]), Hit::Empty);
    assert_eq!(e.hit([5.0, 5.0]), Hit::Empty);
    assert_eq!(e.hit([300.0, 5.0]), Hit::Ruler);
}

#[test]
fn a_dragged_key_lands_on_a_frame() {
    let mut e = editor();
    let p = e.place(&KeyRef::new("open", 1.0), 0).unwrap();
    drag(&mut e, p, [p[0] + 51.0, p[1] + 40.0], plain());
    assert_eq!(times(&e, "open"), [0.0, 1.5, 3.0]);
    assert!(e.selection.contains(&KeyRef::new("open", 1.5)));
    assert!(e.take_changed() && !e.take_changed());
    // Freely with Alt, and never before the start.
    let p = e.place(&KeyRef::new("open", 1.5), 0).unwrap();
    let alt = Mods {
        alt: true,
        ..plain()
    };
    drag(&mut e, p, [p[0] + 1.0 + 3.0, p[1]], alt);
    assert!((times(&e, "open")[1] - 1.54).abs() < 1e-4);
    let p = e
        .place(&KeyRef::new("open", times(&e, "open")[1]), 0)
        .unwrap();
    drag(&mut e, p, [p[0] - 500.0, p[1]], plain());
    // It took the place of the key there.
    assert_eq!(times(&e, "open"), [0.0, 3.0]);
    e.undo();
    assert_eq!(times(&e, "open").len(), 3);
    e.undo();
    e.undo();
    assert_eq!(times(&e, "open"), [0.0, 1.0, 3.0]);
    e.redo();
    assert_eq!(times(&e, "open"), [0.0, 1.5, 3.0]);
}

#[test]
fn a_key_passed_over_in_a_drag_is_still_there() {
    let mut e = editor();
    let p = e.place(&KeyRef::new("open", 0.0), 0).unwrap();
    e.pointer_down(p[0], p[1], 1, plain());
    e.pointer_move(p[0] + 100.0, p[1], plain());
    assert_eq!(times(&e, "open"), [1.0, 3.0]);
    e.pointer_move(p[0] + 200.0, p[1], plain());
    e.pointer_up();
    assert_eq!(times(&e, "open"), [1.0, 2.0, 3.0]);
    assert_eq!(e.undo.len(), 1);
}

#[test]
fn a_trembling_press_moves_nothing() {
    let mut e = editor();
    let p = e.place(&KeyRef::new("open", 1.0), 0).unwrap();
    drag(&mut e, p, [p[0] + 2.0, p[1]], plain());
    assert_eq!(times(&e, "open"), [0.0, 1.0, 3.0]);
    assert!(e.undo.is_empty());
}

#[test]
fn a_box_and_shift_select_more() {
    let mut e = editor();
    let y = RULER + 1.0;
    drag(
        &mut e,
        [NAMES + 50.0, y],
        [NAMES + 250.0, y + 2.0 * ROW],
        plain(),
    );
    assert_eq!(e.selection.len(), 2);
    let p = e.place(&KeyRef::new("open", 1.0), 0).unwrap();
    drag(&mut e, p, [p[0] + 100.0, p[1]], plain());
    assert_eq!((times(&e, "open")[1], times(&e, "at")[1]), (2.0, 3.0));
    let shift = Mods {
        shift: true,
        ..plain()
    };
    let p = e.place(&KeyRef::new("at", 3.0), 0).unwrap();
    e.pointer_down(p[0], p[1], 1, shift);
    assert_eq!(e.selection.len(), 1);
    e.key("a", command());
    assert_eq!(e.selection.len(), 5);
    // A track keeps a key, for there is no track without.
    e.key("Backspace", plain());
    assert_eq!((times(&e, "open").len(), times(&e, "at").len()), (1, 1));
}

#[test]
fn a_new_key_is_on_the_curve() {
    let mut e = editor();
    e.pointer_down(NAMES + 50.0, RULER + ROW / 2.0, 2, plain());
    let k = e.keys("open").unwrap().keys()[1];
    assert_eq!((k.time, k.value), (0.5, 5.0.into()));
    // And one at the playhead on every chosen track, in one step.
    e.tracks = ["open".to_string(), "at".to_string()].into();
    e.seek(1.5);
    let steps = e.undo.len();
    e.key("k", plain());
    assert_eq!(e.selection.len(), 2);
    assert_eq!(e.undo.len(), steps + 1);
    assert_eq!(e.params.number("open"), Some(8.5));
    e.undo();
    assert_eq!(times(&e, "at"), [0.0, 2.0]);
    assert_eq!(times(&e, "open"), [0.0, 0.5, 1.0, 3.0]);
}

#[test]
fn copies_go_to_the_playhead() {
    let mut e = editor();
    e.selection = [KeyRef::new("open", 0.0), KeyRef::new("open", 1.0)].into();
    e.key("c", command());
    e.seek(5.0);
    e.key("v", command());
    assert_eq!(times(&e, "open"), [0.0, 1.0, 3.0, 5.0, 6.0]);
    assert_eq!(e.keys("open").unwrap().keys()[4].value, 10.0.into());
    assert!(e.selection.contains(&KeyRef::new("open", 6.0)));
}

#[test]
fn the_graph_moves_values_and_handles() {
    let mut e = editor();
    e.tracks.insert("open".into());
    e.key("g", plain());
    e.start = 0.0;
    e.scale = 100.0;
    let k = KeyRef::new("open", 1.0);
    let p = e.place(&k, 0).unwrap();
    let up = p[1] - (2.0 * e.rise) as f32;
    drag(&mut e, p, [p[0], up], plain());
    let v = e.keys("open").unwrap().keys()[1].value.as_number().unwrap();
    assert!((v - 12.0).abs() < 1e-4, "{v}");
    // Handles start as the straight line they replace.
    e.selection = [KeyRef::new("open", 0.0)].into();
    e.key("b", plain());
    let mid = |e: &KeyEditor| e.keys("open").unwrap().sample(0.5).unwrap().as_number();
    assert!((mid(&e).unwrap() - 6.0).abs() < 1e-3);
    let k = KeyRef::new("open", 0.0);
    let [a, _] = e.handles(&k, 0).unwrap();
    assert!(matches!(
        e.hit(a),
        Hit::Handle {
            arriving: false,
            ..
        }
    ));
    // Flat out of the first key, and no further than the next in time.
    let flat = e.y_of(0.0);
    drag(&mut e, a, [NAMES + 400.0, flat], plain());
    match e.keys("open").unwrap().keys()[0].ease {
        Ease::Bezier(x, y, ..) => {
            assert_eq!(x, 1.0);
            assert!(y.abs() < 1e-6);
        }
        o => panic!("{o:?}"),
    }
    assert!(mid(&e).unwrap() < 4.0);
}

#[test]
fn handles_keep_the_shape_of_a_smooth_curve() {
    let mut e = editor();
    e.key("a", command());
    e.key("s", plain());
    let before: Vec<f64> = (0..30)
        .map(|i| {
            e.keys("open")
                .unwrap()
                .sample(i as f64 / 10.0)
                .unwrap()
                .as_number()
                .unwrap()
        })
        .collect();
    e.key("b", plain());
    for (i, b) in before.iter().enumerate() {
        let v = e.keys("open").unwrap().sample(i as f64 / 10.0).unwrap();
        assert!((v.as_number().unwrap() - b).abs() < 2e-3, "at {i}");
    }
    assert!(e.keys("open").unwrap().check().is_ok());
    // The last key goes nowhere, so has no handles.
    assert_eq!(e.keys("open").unwrap().keys()[2].ease, Ease::Smooth);
}

#[test]
fn playing_goes_round_and_steps_keep_to_frames() {
    let mut e = editor();
    e.key(" ", plain());
    e.tick(2.5);
    assert_eq!(e.time, 2.5);
    e.tick(1.0);
    assert!((e.time - 0.5).abs() < 1e-12);
    e.key(" ", plain());
    e.tick(1.0);
    assert!((e.time - 0.5).abs() < 1e-12);
    e.key("ArrowRight", plain());
    assert!((e.time * 30.0 - 16.0).abs() < 1e-9);
    e.key(".", plain());
    assert_eq!(e.time, 1.0);
    e.key(".", plain());
    e.key(".", plain());
    e.key(".", plain());
    assert_eq!(e.time, 3.0);
    e.key(",", plain());
    assert_eq!(e.time, 2.0);
    // Scrubbing, off the left end too.
    e.pointer_down(NAMES + 120.0, 5.0, 1, plain());
    assert!((e.time - 1.2).abs() < 1e-6);
    e.pointer_move(0.0, 5.0, plain());
    assert_eq!(e.time, 0.0);
}

#[test]
fn zooming_holds_what_is_under_the_pointer() {
    let mut e = editor();
    let t = e.time_at(400.0);
    e.wheel(0.0, -50.0, 400.0, 100.0, command());
    assert!(e.scale > 100.0 && (e.time_at(400.0) - t).abs() < 1e-9);
    for _ in 0..100 {
        e.wheel(0.0, 500.0, 400.0, 100.0, command());
        e.ticks();
    }
    e.fit();
    for n in ["open", "at"] {
        for t in times(&e, n) {
            let x = e.x_of(t);
            assert!(x > NAMES && x < e.viewport[0]);
        }
    }
    let ticks = e.ticks();
    assert!(ticks.len() > 2);
    assert_eq!(ticks[0], (0.0, "0.0s".into()));
}

/// Random input does not break it, and undoing all of it gives back the
/// start.
#[test]
fn any_input_can_be_undone() {
    let mut seed = 7u64;
    let mut next = |n: u64| {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) % n
    };
    let mut e = editor();
    let start = e.snapshot().tracks;
    let keys = [
        "g",
        "k",
        "Backspace",
        "h",
        "l",
        "s",
        "b",
        "f",
        ",",
        ".",
        "ArrowLeft",
        " ",
    ];
    for _ in 0..1500 {
        let p = [next(820) as f32, next(320) as f32];
        let m = Mods {
            shift: next(4) == 0,
            alt: next(5) == 0,
            ..plain()
        };
        match next(8) {
            0 | 1 => e.pointer_down(p[0], p[1], 1 + next(2) as u32, m),
            2 | 3 => e.pointer_move(p[0], p[1], m),
            4 => e.pointer_up(),
            5 => e.key(keys[next(12) as usize], m),
            6 => e.key(["c", "v", "z", "a"][next(4) as usize], command()),
            _ => e.wheel(
                next(40) as f32 - 20.0,
                next(40) as f32 - 20.0,
                p[0],
                p[1],
                command(),
            ),
        }
        e.tick(0.01);
        for n in e.rows() {
            e.keys(&n).unwrap().check().unwrap();
        }
        if e.undo.len() >= UNDO_DEPTH - 2 {
            break;
        }
    }
    e.pointer_up();
    while !e.undo.is_empty() {
        e.undo();
    }
    assert_eq!(e.snapshot().tracks, start);
}

/// What the keys, the handles and the playhead are drawn as is there to see.
#[cfg(feature = "ui")]
#[test]
fn keys_and_handles_are_drawn() {
    use crate::overlay::Overlay;
    use crate::ui::{OverlayPainter, Ui};
    let shot = |e: &KeyEditor| {
        let mut o = Overlay::new(800, 300);
        let mut ui = Ui::new();
        let root = ui.root();
        e.build(&mut ui, root);
        let mut p = OverlayPainter::with_scale(&mut o, 1.0);
        ui.layout(800.0, 300.0, &mut p);
        ui.paint(&mut p);
        move |q: [f32; 2]| {
            let i = (q[1] as usize * 800 + q[0] as usize) * 4;
            [o.pixels()[i], o.pixels()[i + 1], o.pixels()[i + 2]]
        }
    };
    let mut e = editor();
    e.seek(1.7);
    let (a, b) = (KeyRef::new("open", 1.0), KeyRef::new("at", 2.0));
    e.selection = [a.clone()].into();
    let at = shot(&e);
    assert_eq!(at(e.place(&a, 0).unwrap()), [0xff, 0xb8, 0x4c]);
    assert_eq!(at(e.place(&b, 0).unwrap()), [0xc9, 0xc9, 0xd2]);
    assert_eq!(at([e.x_of(1.7) + 3.0, 4.0]), [0x4c, 0x9b, 0xff]);
    e.key("b", plain());
    e.tracks = ["open".to_string()].into();
    e.key("g", plain());
    let at = shot(&e);
    for h in e.handles(&a, 0).unwrap() {
        assert_eq!(at(h), [0xe4, 0xe4, 0xe8]);
    }
}
