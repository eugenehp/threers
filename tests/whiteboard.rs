//! The whiteboard example's board (`examples/whiteboard_app.inc`), driven
//! with the input a window or a page would send it, no window needed.
//!
//! ```text
//! cargo test --test whiteboard
//! ```
//!
//! The browser build of the same code is driven in real Chrome by
//! `scripts/whiteboard-browser-test.py`.

// The board's window-facing parts (the cursor, the redraw timer) are the
// hosts' business, not these tests'.
#![allow(dead_code)]

include!("../examples/whiteboard_app.inc");

const CMD: Mods = Mods { shift: false, control: false, alt: false, meta: true };
const CMD_SHIFT: Mods = Mods { shift: true, control: false, alt: false, meta: true };
const NONE: Mods = Mods { shift: false, control: false, alt: false, meta: false };

/// An empty board in a 1200×800 window at one pixel to the point.
fn board() -> App {
    let mut app = App::new("test.board", 1);
    app.size = (1200, 800);
    app
}

fn press(app: &mut App, x: f32, y: f32, clicks: u32) {
    app.event(&Input::Press { x, y, clicks, mods: NONE });
}

fn release(app: &mut App, x: f32, y: f32) {
    app.event(&Input::Release { x, y });
}

/// Press, move through the midpoint, and let go.
fn drag(app: &mut App, from: (f32, f32), to: (f32, f32)) {
    press(app, from.0, from.1, 1);
    app.event(&Input::Move { x: (from.0 + to.0) * 0.5, y: (from.1 + to.1) * 0.5 });
    app.event(&Input::Move { x: to.0, y: to.1 });
    release(app, to.0, to.1);
}

fn key(app: &mut App, key: &str, mods: Mods) {
    let text = (key.chars().count() == 1).then(|| key.to_string());
    app.event(&Input::Key { key: key.into(), text, mods });
}

fn el(app: &App, id: u64) -> Element {
    app.get(id).expect("a live element").clone()
}

/// A rectangle (400, 200)–(560, 300), an ellipse (800, 200)–(960, 320), and
/// an arrow drawn from inside the one to inside the other.
fn flowchart() -> (App, u64, u64, u64) {
    let mut app = board();
    key(&mut app, "r", NONE);
    drag(&mut app, (400.0, 200.0), (560.0, 300.0));
    let rect = app.selected[0];
    key(&mut app, "o", NONE);
    drag(&mut app, (800.0, 200.0), (960.0, 320.0));
    let ellipse = app.selected[0];
    key(&mut app, "a", NONE);
    drag(&mut app, (480.0, 250.0), (880.0, 260.0));
    let arrow = app.selected[0];
    (app, rect, ellipse, arrow)
}

#[test]
fn a_drag_draws_a_shape_and_hands_back_the_selection_tool() {
    let mut app = board();
    key(&mut app, "r", NONE);
    assert_eq!(app.tool, Tool::Rectangle);
    drag(&mut app, (400.0, 200.0), (560.0, 300.0));
    let r = el(&app, app.selected[0]);
    assert_eq!((r.kind, r.x, r.y, r.w, r.h), (Kind::Rectangle, 400.0, 200.0, 160.0, 100.0));
    assert_eq!(app.tool, Tool::Select);
    // A click with a shape tool draws nothing.
    key(&mut app, "d", NONE);
    drag(&mut app, (100.0, 600.0), (101.0, 601.0));
    assert_eq!(app.elements.len(), 1);
}

#[test]
fn an_arrow_attaches_at_both_ends_and_follows_its_shapes() {
    let (mut app, rect, ellipse, arrow) = flowchart();
    let a = el(&app, arrow);
    assert_eq!((a.start_bind, a.end_bind), (Some(rect), Some(ellipse)));
    assert!((a.start().x - (560.0 + GAP)).abs() < 0.5, "starts on the rectangle's right side: {:?}", a.start());
    assert!((a.end().x - (800.0 - GAP)).abs() < 2.0, "ends at the ellipse's left side: {:?}", a.end());

    // An unfilled shape is picked up by its outline.
    let start = a.start();
    drag(&mut app, (400.0, 250.0), (400.0, 450.0));
    assert_eq!(el(&app, rect).y, 400.0);
    let a = el(&app, arrow);
    assert_eq!(a.start_bind, Some(rect));
    assert!(a.start().y > 400.0, "the arrow followed: {:?}", a.start());

    key(&mut app, "z", CMD);
    assert_eq!(el(&app, rect).y, 200.0);
    assert_eq!(el(&app, arrow).start(), start, "undo puts the arrow back too");
    key(&mut app, "z", CMD_SHIFT);
    assert_eq!(el(&app, rect).y, 400.0, "redo");
}

#[test]
fn an_arrow_dragged_alone_comes_loose() {
    let (mut app, _, _, arrow) = flowchart();
    let mid = (el(&app, arrow).start() + el(&app, arrow).end()) * 0.5;
    drag(&mut app, (mid.x, mid.y), (mid.x, mid.y + 100.0));
    let a = el(&app, arrow);
    assert_eq!((a.start_bind, a.end_bind), (None, None));
}

#[test]
fn a_double_click_labels_a_shape_and_the_label_goes_with_it() {
    let (mut app, rect, _, _) = flowchart();
    press(&mut app, 400.0, 250.0, 1);
    release(&mut app, 400.0, 250.0);
    press(&mut app, 400.0, 250.0, 2);
    assert!(app.editing.is_some());
    for c in ["H", "i"] {
        key(&mut app, c, NONE);
    }
    key(&mut app, "Escape", NONE);
    assert!(app.editing.is_none());
    let label = el(&app, app.label_of(rect).expect("a label"));
    assert_eq!(label.text, "Hi");
    assert!(label.center().distance_to(el(&app, rect).center()) < 0.5);
    // Labelled, the inside picks the shape up.
    drag(&mut app, (480.0, 250.0), (480.0, 290.0));
    assert_eq!(el(&app, rect).y, 240.0);
    let label = el(&app, label.id);
    assert!(label.center().distance_to(el(&app, rect).center()) < 0.5);
    // A label typed away to nothing is deleted.
    press(&mut app, 480.0, 290.0, 2);
    key(&mut app, "Backspace", NONE);
    key(&mut app, "Backspace", NONE);
    key(&mut app, "Escape", NONE);
    assert!(app.label_of(rect).is_none());
}

#[test]
fn deleting_keeps_a_tombstone_and_undo_reattaches() {
    let (mut app, _, ellipse, arrow) = flowchart();
    // Its right side: the arrow, drawn above it, takes clicks on the left.
    drag(&mut app, (960.0, 260.0), (960.0, 260.0));
    assert_eq!(app.selected, [ellipse]);
    key(&mut app, "Backspace", NONE);
    assert!(app.get(ellipse).is_none());
    assert!(app.elements.iter().any(|e| e.id == ellipse && e.deleted));
    assert_eq!(el(&app, arrow).end_bind, None, "the arrow lets go");
    key(&mut app, "z", CMD);
    assert_eq!(el(&app, arrow).end_bind, Some(ellipse));
}

#[test]
fn the_wobble_comes_from_the_seed_and_not_the_position() {
    let (app, rect, ellipse, arrow) = flowchart();
    for id in [rect, ellipse, arrow] {
        let e = el(&app, id);
        assert_eq!(build_shape(&e), build_shape(&e));
        let mut moved = e.clone();
        moved.x += 50.0;
        assert_eq!(moved.shape_key(), e.shape_key());
        let mut reseeded = e.clone();
        reseeded.seed ^= 1;
        assert_ne!(build_shape(&reseeded), build_shape(&e));
    }
}

#[test]
fn moving_keeps_the_painted_canvas() {
    let (mut app, rect, _, _) = flowchart();
    let mut ov = Overlay::new(1200, 800);
    app.draw(&mut ov);
    let before = app.rasters[&rect].rgba.clone();
    drag(&mut app, (400.0, 250.0), (380.0, 330.0));
    ov.clear();
    app.draw(&mut ov);
    assert_eq!(app.rasters[&rect].rgba, before);
    // A new style is a new picture.
    app.selected = vec![rect];
    app.apply(UiAction::Width(4.0));
    ov.clear();
    app.draw(&mut ov);
    assert_ne!(app.rasters[&rect].rgba, before);
}

#[test]
fn a_box_selects_and_duplicates_keep_their_arrows_attached() {
    let (mut app, _, _, _) = flowchart();
    drag(&mut app, (300.0, 100.0), (1100.0, 700.0));
    let top_level = app.elements.iter().filter(|e| !e.deleted && e.container.is_none()).count();
    assert_eq!(app.selected.len(), top_level);
    key(&mut app, "d", CMD);
    assert_eq!(app.selected.len(), top_level);
    let copied_arrow = app
        .selected
        .iter()
        .map(|&id| el(&app, id))
        .find(|e| e.kind == Kind::Arrow)
        .unwrap();
    assert!(copied_arrow.start_bind.is_some_and(|b| app.selected.contains(&b)));
    assert!(copied_arrow.end_bind.is_some_and(|b| app.selected.contains(&b)));
}

#[test]
fn files_round_trip_exactly_and_go_through_the_outbox() {
    let mut app = board();
    app.demo();
    let saved = save_text(&app.elements);
    let live: Vec<Element> = app.elements.iter().filter(|e| !e.deleted).cloned().collect();
    assert_eq!(load_text(&saved).unwrap(), live);

    let png = app.render_png().unwrap();
    assert_eq!(png_text(&png, PNG_KEY).as_deref(), Some(saved.as_str()));
    assert_eq!(load_bytes("renamed.dat", &png).unwrap(), live, "a PNG is known by its signature");
    assert!(threers::utils::png::decode_png(&png).is_ok(), "and is still a PNG");

    key(&mut app, "s", CMD);
    key(&mut app, "e", CMD);
    let names: Vec<&str> = app.outbox.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["test.board", "test.png"]);
    assert_eq!(app.outbox[0].1, saved.into_bytes());
}

/// Device pixels at two to the point, as on a Retina display or a phone:
/// the toolbar, drawing, handles and painting all in device pixels, the
/// board in points.
#[test]
fn at_device_scale_two() {
    let mut app = App::new("test.board", 1);
    // Straight lines, so the outline is exactly where the box is.
    app.style.roughness = 0.0;
    app.view.sf = 2.0;
    app.size = (2400, 1600);
    let layout = app.ui_layout();
    let button = layout
        .items
        .iter()
        .find(|i| i.action == UiAction::Tool(Tool::Rectangle))
        .unwrap()
        .rect;
    assert!(button[2] >= 70.0, "the buttons are sized in points: {button:?}");
    press(&mut app, button[0] + button[2] * 0.5, button[1] + button[3] * 0.5, 1);
    release(&mut app, button[0] + button[2] * 0.5, button[1] + button[3] * 0.5);
    assert_eq!(app.tool, Tool::Rectangle, "a click on the toolbar picks the tool");

    drag(&mut app, (800.0, 400.0), (1120.0, 600.0));
    let id = app.selected[0];
    let r = el(&app, id);
    assert_eq!((r.x, r.y, r.w, r.h), (400.0, 200.0, 160.0, 100.0), "a drag is measured in points");

    // The bottom-right handle sits 4 points out from the corner.
    let corner = (1120.0 + 8.0, 600.0 + 8.0);
    assert!(app.handle_at(Vector2::new(corner.0, corner.1)).is_some());
    drag(&mut app, corner, (corner.0 + 80.0, corner.1 + 40.0));
    let r = el(&app, id);
    assert_eq!((r.x, r.y, r.w, r.h), (400.0, 200.0, 200.0, 120.0), "resized by its handle");

    // Painted where it is: ink on the outline, none inside or outside it.
    let mut ov = Overlay::new(2400, 1600);
    app.selected.clear();
    app.draw(&mut ov);
    let alpha = |x: u32, y: u32| ov.pixels()[((y * 2400 + x) * 4 + 3) as usize];
    let ink_near = |x: u32, y: u32| (x - 4..=x + 4).any(|x| (y - 4..=y + 4).any(|y| alpha(x, y) > 0));
    assert!(ink_near(800, 500), "the left side");
    assert!(ink_near(1200, 500), "the right side");
    assert!(ink_near(1000, 400), "the top");
    assert!(ink_near(1000, 640), "the bottom");
    assert_eq!(alpha(1000, 520), 0, "unfilled inside");
    assert_eq!(alpha(1300, 520), 0, "nothing outside");
}
