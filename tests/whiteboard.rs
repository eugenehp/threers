//! The whiteboard example's board (`examples/whiteboard_app.inc`), driven
//! with the input a window or a page would send it, no window needed.
//!
//! ```text
//! cargo test --features ui,font --test whiteboard
//! ```
//!
//! The browser build of the same code is driven in real Chrome by
//! `scripts/whiteboard-browser-test.py`.

// The board's window-facing parts (the cursor, the redraw timer) are the
// hosts' business, not these tests'.
#![allow(dead_code)]

include!("../examples/whiteboard_app.inc");

const CMD: Mods = Mods {
    shift: false,
    control: false,
    alt: false,
    meta: true,
};
const CMD_SHIFT: Mods = Mods {
    shift: true,
    control: false,
    alt: false,
    meta: true,
};
const NONE: Mods = Mods {
    shift: false,
    control: false,
    alt: false,
    meta: false,
};

/// An empty board in a 1200×800 window at one pixel to the point.
fn board() -> App {
    let mut app = App::new("test.board", 1);
    app.size = (1200, 800);
    app
}

fn press(app: &mut App, x: f32, y: f32, clicks: u32) {
    app.event(&Input::Press {
        x,
        y,
        clicks,
        mods: NONE,
    });
}

fn release(app: &mut App, x: f32, y: f32) {
    app.event(&Input::Release { x, y });
}

/// Press, move through the midpoint, and let go.
fn drag(app: &mut App, from: (f32, f32), to: (f32, f32)) {
    press(app, from.0, from.1, 1);
    app.event(&Input::Move {
        x: (from.0 + to.0) * 0.5,
        y: (from.1 + to.1) * 0.5,
    });
    app.event(&Input::Move { x: to.0, y: to.1 });
    release(app, to.0, to.1);
}

fn key(app: &mut App, key: &str, mods: Mods) {
    let text = (key.chars().count() == 1).then(|| key.to_string());
    app.event(&Input::Key {
        key: key.into(),
        text,
        mods,
    });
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
    assert_eq!(
        (r.kind, r.x, r.y, r.w, r.h),
        (Kind::Rectangle, 400.0, 200.0, 160.0, 100.0)
    );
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
    assert!(
        (a.start().x - (560.0 + GAP)).abs() < 0.5,
        "starts on the rectangle's right side: {:?}",
        a.start()
    );
    assert!(
        (a.end().x - (800.0 - GAP)).abs() < 2.0,
        "ends at the ellipse's left side: {:?}",
        a.end()
    );

    // An unfilled shape is picked up by its outline.
    let start = a.start();
    drag(&mut app, (400.0, 250.0), (400.0, 450.0));
    assert_eq!(el(&app, rect).y, 400.0);
    let a = el(&app, arrow);
    assert_eq!(a.start_bind, Some(rect));
    assert!(a.start().y > 400.0, "the arrow followed: {:?}", a.start());

    key(&mut app, "z", CMD);
    assert_eq!(el(&app, rect).y, 200.0);
    assert_eq!(
        el(&app, arrow).start(),
        start,
        "undo puts the arrow back too"
    );
    key(&mut app, "z", CMD_SHIFT);
    assert_eq!(el(&app, rect).y, 400.0, "redo");
}

#[test]
fn an_arrow_dragged_alone_comes_loose() {
    let (mut app, _, _, arrow) = flowchart();
    // A third of the way along: its middle, selected, is the handle that bends it.
    let on = el(&app, arrow).start().lerp(el(&app, arrow).end(), 0.33);
    drag(&mut app, (on.x, on.y), (on.x, on.y + 100.0));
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
    let top_level = app
        .elements
        .iter()
        .filter(|e| !e.deleted && e.container.is_none())
        .count();
    assert_eq!(app.selected.len(), top_level);
    key(&mut app, "d", CMD);
    assert_eq!(app.selected.len(), top_level);
    let copied_arrow = app
        .selected
        .iter()
        .map(|&id| el(&app, id))
        .find(|e| e.kind == Kind::Arrow)
        .unwrap();
    assert!(copied_arrow
        .start_bind
        .is_some_and(|b| app.selected.contains(&b)));
    assert!(copied_arrow
        .end_bind
        .is_some_and(|b| app.selected.contains(&b)));
}

#[test]
fn files_round_trip_exactly_and_go_through_the_outbox() {
    let mut app = board();
    app.demo();
    let saved = save_text(&app.elements);
    let live: Vec<Element> = app
        .elements
        .iter()
        .filter(|e| !e.deleted)
        .cloned()
        .collect();
    assert_eq!(load_text(&saved).unwrap(), live);

    let png = app.render_png().unwrap();
    assert_eq!(png_text(&png, PNG_KEY).as_deref(), Some(saved.as_str()));
    assert_eq!(
        load_bytes("renamed.dat", &png).unwrap(),
        live,
        "a PNG is known by its signature"
    );
    assert!(
        threers::utils::png::decode_png(&png).is_ok(),
        "and is still a PNG"
    );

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
    assert!(
        button[2] >= 70.0,
        "the buttons are sized in points: {button:?}"
    );
    press(
        &mut app,
        button[0] + button[2] * 0.5,
        button[1] + button[3] * 0.5,
        1,
    );
    release(
        &mut app,
        button[0] + button[2] * 0.5,
        button[1] + button[3] * 0.5,
    );
    assert_eq!(
        app.tool,
        Tool::Rectangle,
        "a click on the toolbar picks the tool"
    );

    drag(&mut app, (800.0, 400.0), (1120.0, 600.0));
    let id = app.selected[0];
    let r = el(&app, id);
    assert_eq!(
        (r.x, r.y, r.w, r.h),
        (400.0, 200.0, 160.0, 100.0),
        "a drag is measured in points"
    );

    // The bottom-right handle sits 4 points out from the corner.
    let corner = (1120.0 + 8.0, 600.0 + 8.0);
    assert!(app.handle_at(Vector2::new(corner.0, corner.1)).is_some());
    drag(&mut app, corner, (corner.0 + 80.0, corner.1 + 40.0));
    let r = el(&app, id);
    assert_eq!(
        (r.x, r.y, r.w, r.h),
        (400.0, 200.0, 200.0, 120.0),
        "resized by its handle"
    );

    // Painted where it is: ink on the outline, none inside or outside it.
    let mut ov = Overlay::new(2400, 1600);
    app.selected.clear();
    app.draw(&mut ov);
    let alpha = |x: u32, y: u32| ov.pixels()[((y * 2400 + x) * 4 + 3) as usize];
    let ink_near =
        |x: u32, y: u32| (x - 4..=x + 4).any(|x| (y - 4..=y + 4).any(|y| alpha(x, y) > 0));
    assert!(ink_near(800, 500), "the left side");
    assert!(ink_near(1200, 500), "the right side");
    assert!(ink_near(1000, 400), "the top");
    assert!(ink_near(1000, 640), "the bottom");
    assert_eq!(alpha(1000, 520), 0, "unfilled inside");
    assert_eq!(alpha(1300, 520), 0, "nothing outside");
}

/// The name a PDF's page uses for the font named `base` (`/F3`): the
/// object that names it, and the page's entry for that object.
fn pdf_font(pdf: &str, base: &str) -> String {
    let at = pdf
        .find(&format!("/BaseFont /{base} "))
        .or_else(|| pdf.find(&format!("/BaseFont /{base}>")))
        .unwrap_or_else(|| panic!("no font {base}"));
    let obj = pdf[..at].rfind(" 0 obj").unwrap();
    let start = pdf[..obj].rfind('\n').map_or(0, |i| i + 1);
    let number = &pdf[start..obj];
    let entry = format!(" {number} 0 R");
    let mut from = 0;
    while let Some(i) = pdf[from..].find(&entry) {
        let i = from + i;
        let name_start = pdf[..i].rfind("/F").unwrap();
        if pdf[name_start + 2..i].chars().all(|c| c.is_ascii_digit()) {
            return pdf[name_start..i].to_string();
        }
        from = i + entry.len();
    }
    panic!("no page entry for {base}")
}

/// Press and let go at the centre of the first button doing `action`.
fn tap(app: &mut App, action: UiAction) {
    let r = app
        .ui_layout()
        .items
        .iter()
        .find(|i| i.action == action)
        .expect("the button is laid out")
        .rect;
    let (x, y) = (r[0] + r[2] * 0.5, r[1] + r[3] * 0.5);
    press(app, x, y, 1);
    release(app, x, y);
}

/// Every button on screen, none on top of another, each inside a panel.
fn assert_fits(app: &App, what: &str) {
    let layout = app.ui_layout();
    let (w, h) = (app.size.0 as f32, app.size.1 as f32);
    for r in &layout.panels {
        assert!(
            r[0] >= 0.0 && r[1] >= 0.0 && r[0] + r[2] <= w && r[1] + r[3] <= h,
            "{what}: a panel off screen {r:?}"
        );
    }
    for (i, a) in layout.items.iter().enumerate() {
        let r = a.rect;
        assert!(
            layout.panels.iter().any(|p| r[0] >= p[0]
                && r[1] >= p[1]
                && r[0] + r[2] <= p[0] + p[2]
                && r[1] + r[3] <= p[1] + p[3]),
            "{what}: a button outside every panel {r:?}"
        );
        for b in &layout.items[i + 1..] {
            let s = b.rect;
            let apart = r[0] + r[2] <= s[0]
                || s[0] + s[2] <= r[0]
                || r[1] + r[3] <= s[1]
                || s[1] + s[3] <= r[1];
            assert!(apart, "{what}: buttons overlap {r:?} {s:?}");
        }
    }
    for (i, a) in layout.panels.iter().enumerate() {
        for b in &layout.panels[i + 1..] {
            let apart = a[0] + a[2] <= b[0]
                || b[0] + b[2] <= a[0]
                || a[1] + a[3] <= b[1]
                || b[1] + b[3] <= a[1];
            assert!(apart, "{what}: panels overlap {a:?} {b:?}");
        }
    }
}

#[test]
fn a_phone_gets_the_tools_at_the_bottom_and_the_style_on_request() {
    // Points × scale: an iPhone upright and on its side, a small Android, a
    // narrow desktop window.
    for (w, h, sf) in [(390, 844, 3), (844, 390, 3), (320, 568, 2), (700, 900, 1)] {
        let what = format!("{w}×{h} at {sf}x");
        let mut app = board();
        app.view.sf = sf as f32;
        app.size = (w * sf, h * sf);
        app.touch = true;
        app.demo();
        assert!(app.compact(), "{what}");
        let bar = app.ui_layout().panels[0];
        assert!(
            bar[1] > app.size.1 as f32 * 0.5,
            "{what}: the tools along the bottom"
        );
        let tool = app.ui_layout().items[0].rect;
        assert!(
            tool[2] >= 28.0 * sf as f32,
            "{what}: buttons a finger can hit {tool:?}"
        );
        assert_fits(&app, &what);
        assert!(
            !app.ui_layout()
                .items
                .iter()
                .any(|i| matches!(i.action, UiAction::Stroke(_))),
            "{what}: no style panel yet"
        );

        tap(&mut app, UiAction::Command(Command::Style));
        assert!(app.style_open);
        assert_fits(&app, &format!("{what}, style open"));
        tap(&mut app, UiAction::Stroke(STROKES[1]));
        assert_eq!(
            app.style.stroke, STROKES[1],
            "{what}: a swatch picks the colour"
        );

        app.selected = vec![app.elements[0].id];
        assert_fits(&app, &format!("{what}, with a selection"));
        // (a page's menu: Open… and Upload font… too)
        app.can_open = true;
        tap(&mut app, UiAction::Command(Command::Menu));
        assert!(
            app.menu_open && !app.style_open,
            "{what}: the menu takes the sheet's place"
        );
        assert_fits(&app, &format!("{what}, menu open"));
    }
    // The wide layout's shortest window holds the style panel with an
    // arrow's rows too.
    let mut short = board();
    short.size = (1200, COMPACT_HEIGHT as u32);
    short.tool = Tool::Arrow;
    assert!(!short.compact());
    assert_fits(&short, "the wide layout at its shortest, arrow rows shown");
    let mut app = board();
    assert!(!app.compact(), "a 1200×800 window keeps the wide layout");
    app.selected = vec![1];
    tap(&mut app, UiAction::Command(Command::Menu));
    assert_fits(&app, "wide, menu open");
}

#[test]
fn the_buttons_undo_redo_duplicate_and_delete() {
    let (mut app, rect, ..) = flowchart();
    let live = |app: &App| app.elements.iter().filter(|e| !e.deleted).count();
    let before = live(&app);
    app.selected = vec![rect];
    tap(&mut app, UiAction::Command(Command::Duplicate));
    assert_eq!(live(&app), before + 1);
    tap(&mut app, UiAction::Command(Command::Delete));
    assert_eq!(live(&app), before);
    assert!(app.selected.is_empty());
    tap(&mut app, UiAction::Command(Command::Undo));
    assert_eq!(live(&app), before + 1, "undo brings the copy back");
    tap(&mut app, UiAction::Command(Command::Redo));
    assert_eq!(live(&app), before, "and redo takes it away again");
}

#[test]
fn the_menu_saves_and_exports_and_a_press_elsewhere_closes_it() {
    let mut app = board();
    app.demo();
    for (row, name) in [
        (Command::Save, "test.board"),
        (Command::ExportPng, "test.png"),
        (Command::ExportSvg, "test.svg"),
        (Command::ExportPdf, "test.pdf"),
    ] {
        tap(&mut app, UiAction::Command(Command::Menu));
        assert!(app.menu_open);
        tap(&mut app, UiAction::Command(row));
        assert!(!app.menu_open, "a row closes the menu");
        assert_eq!(app.outbox.last().unwrap().0, name);
    }
    assert!(
        !app.ui_layout()
            .items
            .iter()
            .any(|i| i.action == UiAction::Command(Command::Open)),
        "no Open… where the host has no file picker"
    );
    app.can_open = true;
    tap(&mut app, UiAction::Command(Command::Menu));
    tap(&mut app, UiAction::Command(Command::Open));
    assert!(app.open_requested);

    tap(&mut app, UiAction::Command(Command::Menu));
    let count = app.elements.len();
    key(&mut app, "r", NONE);
    assert!(app.menu_open);
    drag(&mut app, (900.0, 500.0), (1000.0, 600.0));
    assert!(!app.menu_open, "a press on the board closes the menu");
    assert_eq!(app.elements.len(), count, "and draws nothing");
}

#[test]
fn svg_and_pdf_exports_open_again_as_the_board() {
    let mut app = board();
    app.demo();
    let live: Vec<Element> = app
        .elements
        .iter()
        .filter(|e| !e.deleted)
        .cloned()
        .collect();
    let svg = app.render_svg().unwrap();
    assert!(svg.starts_with("<svg ") && svg.trim_end().ends_with("</svg>"));
    assert!(svg.matches("<path ").count() >= live.iter().filter(|e| e.kind != Kind::Text).count());
    assert_eq!(load_bytes("renamed.svg", svg.as_bytes()).unwrap(), live);

    let pdf = app.render_pdf().unwrap();
    assert!(pdf.starts_with(b"%PDF-1.4") && pdf.ends_with(b"%%EOF\n"));
    assert_eq!(
        load_bytes("renamed.dat", &pdf).unwrap(),
        live,
        "a PDF is known by its signature"
    );
    // Every cross-reference entry points at its object.
    // Offsets are in bytes, and the second line is binary.
    let xref = pdf.windows(6).rposition(|w| w == b"\nxref\n").unwrap() + 1;
    let table = std::str::from_utf8(&pdf[xref..]).unwrap();
    for (n, entry) in table
        .lines()
        .skip(3)
        .take_while(|l| l.ends_with(" n "))
        .enumerate()
    {
        let at: usize = entry[..10].parse().unwrap();
        assert!(
            pdf[at..].starts_with(format!("{} 0 obj", n + 1).as_bytes()),
            "object {}",
            n + 1
        );
    }
    assert!(table.contains(&format!("startxref\n{xref}\n")));
    assert_eq!(pdf_string("a(b)\\ é→"), "a\\(b\\)\\\\ \\351?");
    assert_eq!(
        pdf_string("“—”…€"),
        "\\223\\227\\224\\205\\200",
        "Windows-1252's own"
    );
}

/// The exports put a line of text where the overlay does.
#[test]
fn the_exported_baseline_is_the_overlays() {
    let mut ov = Overlay::new(300, 200);
    ov.no_stroke();
    ov.fill(Color::BLACK);
    ov.text_size(100.0);
    ov.text(10.0, 0.0, "H");
    let bottom = (0..200u32)
        .rev()
        .find(|&y| (0..300u32).any(|x| ov.pixels()[((y * 300 + x) * 4 + 3) as usize] > 128))
        .unwrap() as f32
        + 1.0;
    assert!(
        (bottom - BASELINE * 100.0).abs() < 2.0,
        "the baseline is at {bottom} of 100"
    );
}

#[test]
fn a_second_finger_calls_off_the_gesture_under_way() {
    let (mut app, rect, ..) = flowchart();
    let (board, undo) = (app.elements.clone(), app.undo.len());

    key(&mut app, "r", NONE);
    press(&mut app, 100.0, 500.0, 1);
    app.event(&Input::Move { x: 200.0, y: 600.0 });
    app.event(&Input::Cancel);
    release(&mut app, 200.0, 600.0);
    assert_eq!(app.elements, board, "no half-drawn rectangle");

    app.tool = Tool::Select;
    press(&mut app, 400.0, 250.0, 1);
    app.event(&Input::Move { x: 300.0, y: 450.0 });
    assert_ne!(
        el(&app, rect).x,
        board.iter().find(|e| e.id == rect).unwrap().x
    );
    app.event(&Input::Cancel);
    release(&mut app, 300.0, 450.0);
    assert_eq!(app.elements, board, "a move goes back");
    assert_eq!(app.undo.len(), undo, "and leaves no undo step");
}

#[test]
fn a_text_field_types_into_a_label() {
    let (mut app, rect, ..) = flowchart();
    press(&mut app, 400.0, 250.0, 2);
    let (text, anchor, caret) = app.editing_text().expect("a double-click starts a label");
    assert_eq!((text.as_str(), anchor, caret), ("", 0, 0));
    // As a phone keyboard leaves its field: the whole text and a selection
    // (in characters), with a tab that has no place in a label.
    app.set_editing_text("héllo\tthere\nworld", 1, "héllo\tthere".chars().count());
    let (text, anchor, caret) = app.editing_text().unwrap();
    assert_eq!(text, "héllothere\nworld");
    assert_eq!(
        (anchor, caret),
        (1, "héllothere".chars().count()),
        "the selection keeps its place without the tab"
    );
    let label = app.label_of(rect).unwrap();
    assert_eq!(el(&app, label).text, text);
    key(&mut app, "Escape", NONE);
    assert!(app.editing_text().is_none());
}

/// A label "one two\nthree" being typed into, the box it labels, and where
/// its characters are on screen.
fn typing() -> (App, u64, TextLayout) {
    let (mut app, rect, ..) = flowchart();
    press(&mut app, 400.0, 250.0, 2);
    release(&mut app, 400.0, 250.0);
    app.set_editing_text("one two\nthree", 13, 13);
    let id = app.editing.as_ref().unwrap().id;
    let layout = app.text_layout(id).unwrap();
    (app, rect, layout)
}

fn at(layout: &TextLayout, i: usize) -> (f32, f32) {
    let c = layout.caret(i);
    (c.x + 0.5, c.y + c.height * 0.5)
}

#[test]
fn the_mouse_moves_the_caret_and_selects_in_the_text() {
    let (mut app, _, layout) = typing();
    let sel = |app: &App| {
        let (_, a, c) = app.editing_text().unwrap();
        (a, c)
    };
    // A click between "one" and " two" puts the caret there.
    let (x, y) = at(&layout, 3);
    press(&mut app, x, y, 1);
    release(&mut app, x, y);
    assert_eq!(sel(&app), (3, 3));
    // A drag from there to the start of "three" selects across the line.
    let (x2, y2) = at(&layout, 8);
    press(&mut app, x, y, 1);
    app.event(&Input::Move { x: x2, y: y2 });
    release(&mut app, x2, y2);
    assert_eq!(sel(&app), (3, 8));
    // Two clicks select a word, three the line.
    let (x, y) = at(&layout, 5);
    press(&mut app, x, y, 2);
    release(&mut app, x, y);
    assert_eq!(sel(&app), (4, 7), "the word \"two\"");
    // Shift-click extends.
    let (x, y) = at(&layout, 1);
    app.event(&Input::Press {
        x,
        y,
        clicks: 1,
        mods: Mods {
            shift: true,
            ..NONE
        },
    });
    release(&mut app, x, y);
    assert_eq!(sel(&app).1, 1);
    // Still typing: the press stayed in the text.
    assert!(app.editing.is_some());
}

#[test]
fn keys_move_select_delete_cut_copy_and_paste() {
    let (mut app, rect, _) = typing();
    let text = |app: &App| app.editing_text().unwrap().0;
    let sel = |app: &App| {
        let (_, a, c) = app.editing_text().unwrap();
        (a, c)
    };
    let shift = Mods {
        shift: true,
        ..NONE
    };
    let word = Mods { alt: true, ..NONE };
    // Up a line, from the end of "three" to the end of "one two" or before.
    key(&mut app, "ArrowUp", NONE);
    assert!(sel(&app).1 <= 7, "up onto the first line: {:?}", sel(&app));
    // Select all, copy, and paste at the end: the text twice.
    key(&mut app, "a", CMD);
    assert_eq!(sel(&app), (0, 13));
    key(&mut app, "c", CMD);
    key(&mut app, "ArrowRight", NONE);
    key(&mut app, "v", CMD);
    assert_eq!(text(&app), "one two\nthreeone two\nthree");
    // Undo the paste.
    key(&mut app, "z", CMD);
    assert_eq!(text(&app), "one two\nthree");
    // A word back with the shift held selects "three"; cut takes it.
    key(
        &mut app,
        "ArrowLeft",
        Mods {
            shift: true,
            alt: true,
            ..NONE
        },
    );
    assert_eq!(sel(&app), (13, 8));
    key(&mut app, "x", CMD);
    assert_eq!(text(&app), "one two\n");
    // Backspace a character, then a word.
    key(&mut app, "Backspace", NONE);
    key(&mut app, "Backspace", word);
    assert_eq!(text(&app), "one ");
    // Typing replaces a selection: the space.
    key(&mut app, "ArrowLeft", shift);
    key(&mut app, "!", NONE);
    assert_eq!(text(&app), "one!");
    let label = app.label_of(rect).unwrap();
    assert_eq!(el(&app, label).text, "one!", "the label is what is typed");
}

#[test]
fn a_finger_taps_the_caret_selects_a_word_and_uses_the_edit_menu() {
    let (mut app, _, layout) = typing();
    app.touch = true;
    let sel = |app: &App| {
        let (_, a, c) = app.editing_text().unwrap();
        (a, c)
    };
    let tap = |app: &mut App, (x, y): (f32, f32), t: f32| {
        app.now = t;
        press(app, x, y, 1);
        app.now = t + 0.05;
        release(app, x, y);
    };
    // A tap puts the caret where it lands, by "two".
    tap(&mut app, at(&layout, 4), 10.0);
    assert_eq!(sel(&app), (4, 4));
    // Two taps select it, and the edit menu comes up over it.
    tap(&mut app, at(&layout, 5), 11.0);
    tap(&mut app, at(&layout, 5), 11.2);
    assert_eq!(sel(&app), (4, 7));
    let menu = app.edit_menu();
    let actions: Vec<EditAction> = menu.iter().map(|m| m.1).collect();
    assert_eq!(
        actions,
        [
            EditAction::Cut,
            EditAction::Copy,
            EditAction::Paste,
            EditAction::SelectAll
        ]
    );
    assert!(menu[0].0[3] <= layout.caret(4).y, "above the line");
    // Copy from the menu: to a host's clipboard, if it has one.
    app.host_clipboard = true;
    let copy = menu[1].0;
    tap(
        &mut app,
        ((copy[0] + copy[2]) * 0.5, (copy[1] + copy[3]) * 0.5),
        12.0,
    );
    assert_eq!(app.clipboard_out.take().as_deref(), Some("two"));
    assert!(
        app.editing.is_some(),
        "a choice in the menu leaves the typing on"
    );
    // Paste asks the host, which pastes back.
    // (at the start of "three": a label's lines are centred, and the end
    // of "three" sits under the selection's end handle, which a finger
    // there would take)
    tap(&mut app, at(&layout, 8), 13.0);
    tap(&mut app, at(&layout, 8), 14.0);
    let paste = app
        .edit_menu()
        .into_iter()
        .find(|m| m.1 == EditAction::Paste)
        .expect("paste at a caret")
        .0;
    tap(
        &mut app,
        ((paste[0] + paste[2]) * 0.5, (paste[1] + paste[3]) * 0.5),
        15.0,
    );
    assert!(std::mem::take(&mut app.paste_requested));
    app.paste(" more");
    assert_eq!(app.editing_text().unwrap().0, "one two\n morethree");
    // A tap away from the text ends the typing.
    tap(&mut app, (1100.0, 700.0), 16.0);
    assert!(app.editing.is_none());
}

#[test]
fn a_finger_gets_bigger_targets() {
    let (mut app, rect, ..) = flowchart();
    app.selected = vec![rect];
    // The rectangle's bottom-right handle is at (564, 304).
    let near = Vector2::new(564.0 + 14.0, 304.0 + 10.0);
    assert!(
        app.handle_at(near).is_none(),
        "a mouse must be on the handle"
    );
    app.touch = true;
    assert!(app.handle_at(near).is_some(), "a finger only near it");
}

#[test]
fn the_dark_theme_turns_lightness_over_and_keeps_hue() {
    let rgb = |h: u32| [(h >> 16) & 0xff, (h >> 8) & 0xff, h & 0xff];
    for c in [INK, 0xe03131, 0xa5d8ff, PAPER] {
        assert_eq!(themed(c, false), c, "light is as picked");
    }
    let [r, g, b] = rgb(themed(INK, true));
    assert!(
        r > 200 && r == g && g == b,
        "ink goes light grey: {r} {g} {b}"
    );
    let [r, g, b] = rgb(themed(0xffffff, true));
    assert!(r < 30 && r == g && g == b, "white goes near black");
    let [r, g, b] = rgb(themed(0xa5d8ff, true));
    assert!(
        b > g && g > r && b < 140,
        "a pale blue fill goes deep blue: {r} {g} {b}"
    );
    let [r, g, b] = rgb(themed(0xe03131, true));
    assert!(r > 2 * g && r > 2 * b, "red stays red: {r} {g} {b}");
}

#[test]
fn the_theme_follows_the_system_until_picked_and_repaints_the_board() {
    let mut app = board();
    app.demo();
    assert_eq!(app.theme, Theme::System, "the system's by default");
    assert!(!app.dark());
    app.system_dark = true;
    assert!(app.dark());

    // The painted canvases are redone in the theme's colours.
    let mut ov = Overlay::new(1200, 800);
    app.draw(&mut ov);
    assert!(app.rasters.values().all(|r| r.dark));
    tap(&mut app, UiAction::Command(Command::Menu));
    tap(&mut app, UiAction::Command(Command::Theme(Theme::Light)));
    assert!(app.menu_open, "the menu stays open for another pick");
    assert!(!app.dark(), "a pick beats the system");
    ov.clear();
    app.draw(&mut ov);
    assert!(app.rasters.values().all(|r| !r.dark));

    // A host that paints no background gets the paper from the board.
    app.paints_paper = true;
    tap(&mut app, UiAction::Command(Command::Theme(Theme::Dark)));
    ov.clear();
    app.draw(&mut ov);
    let corner = &ov.pixels()[((790 * 1200 + 600) * 4) as usize..][..4];
    assert_eq!(corner, &[0x12, 0x12, 0x14, 0xff], "dark paper");
}

#[test]
fn every_fill_saves_and_draws_inside_its_shape() {
    let mut app = board();
    for (i, fill) in FILLS.into_iter().enumerate() {
        let mut el = app.new_element(Kind::Rectangle, Vector2::new(i as f32 * 200.0, 0.0));
        (el.w, el.h, el.fill, el.background) = (150.0, 100.0, fill, Some(BACKGROUNDS[3].unwrap()));
        app.add(el);
    }
    let live: Vec<Element> = app.elements.clone();
    assert_eq!(
        load_text(&save_text(&live)).unwrap(),
        live,
        "every fill by its name"
    );
    for el in &live {
        let shape = build_shape(el);
        if el.fill == Fill::Solid {
            assert_eq!(shape.fills.len(), 1);
            continue;
        }
        assert!(shape.hatch.len() >= 5, "{:?} draws a pattern", el.fill);
        // Inside, give or take the wobble of a rough line.
        let slack = 4.0;
        for p in shape.hatch.iter().flatten() {
            assert!(
                p.x > -slack && p.y > -slack && p.x < el.w + slack && p.y < el.h + slack,
                "{:?} strays to {p:?}",
                el.fill
            );
        }
    }
    let dots = build_shape(&live[3]);
    assert!(
        dots.hatch
            .iter()
            .all(|l| l.len() == 2 && l[0].distance_to(l[1]) < 0.1),
        "dots are dots"
    );
    assert!(
        dots.hatch_weight > build_shape(&live[0]).hatch_weight,
        "drawn heavier than lines"
    );
}

#[test]
fn a_drag_lifts_what_moves_and_leaves_what_bends_live() {
    let (mut app, rect, ellipse, arrow) = flowchart();
    let label = |app: &mut App| {
        press(app, 400.0, 250.0, 2);
        app.set_editing_text("Go", 2, 2);
        key(app, "Escape", NONE);
        app.label_of(rect).unwrap()
    };
    let text = label(&mut app);
    let set = |ids: &[u64]| {
        ids.iter()
            .copied()
            .collect::<std::collections::HashSet<u64>>()
    };

    // One shape: it and its label go up; the arrow to the other bends.
    app.selected = vec![rect];
    app.lift();
    assert_eq!(app.layer, Some((set(&[rect, text]), set(&[arrow]))));

    // Both ends: the arrow goes up with them.
    app.selected = vec![rect, ellipse];
    app.lift();
    assert_eq!(
        app.layer,
        Some((set(&[rect, text, ellipse, arrow]), set(&[])))
    );

    // The arrow alone, pinned at both ends: it is all that moves, and bends.
    app.selected = vec![arrow];
    app.lift();
    assert_eq!(app.layer, Some((set(&[]), set(&[arrow]))));

    // The passes split the board between them: the base without the lifted
    // shape, the lifted pass only it.
    app.selected = vec![rect];
    app.lift();
    let ink = |app: &mut App, pass: Pass| {
        app.pass = pass;
        let mut ov = Overlay::new(1200, 800);
        app.draw_board(&mut ov);
        app.pass = Pass::All;
        let alpha = |x: u32, y: u32| ov.pixels()[((y * 1200 + x) * 4 + 3) as usize];
        // The rectangle's left side, the ellipse's left side, the arrow's middle.
        let near =
            |x: u32, y: u32| (x - 3..=x + 3).any(|x| (y - 3..=y + 3).any(|y| alpha(x, y) > 0));
        [near(400, 250), near(800, 260), near(680, 255)]
    };
    assert_eq!(ink(&mut app, Pass::Base), [false, true, false]);
    assert_eq!(ink(&mut app, Pass::Lifted), [true, false, false]);
    assert_eq!(ink(&mut app, Pass::Live), [false, false, true]);
    assert_eq!(ink(&mut app, Pass::All), [true, true, true]);
}

#[test]
fn an_arrow_bends_at_its_middle_and_its_bend_stays_as_its_shapes_move() {
    let (mut app, rect, _, arrow) = flowchart();
    app.selected = vec![arrow];
    let a = el(&app, arrow);
    let mid = (a.start() + a.end()) * 0.5;
    // A click on the middle handle adds nothing.
    press(&mut app, mid.x, mid.y, 1);
    release(&mut app, mid.x, mid.y);
    assert_eq!(el(&app, arrow).points.len(), 2, "no bend without a drag");
    // Dragged, it bends there.
    drag(&mut app, (mid.x, mid.y), (mid.x, mid.y - 120.0));
    let a = el(&app, arrow);
    assert_eq!(a.points.len(), 3);
    let bend = a.origin() + a.points[1];
    assert!(
        (bend - Vector2::new(mid.x, mid.y - 120.0)).length() < 0.5,
        "the bend is where it was let go: {bend:?}"
    );
    assert_eq!(
        (a.start_bind, a.end_bind),
        (Some(rect), a.end_bind),
        "still attached"
    );
    // The curve passes through the bend, and the box it covers holds it.
    let (lo, hi) = a.bounds();
    assert!(lo.y <= bend.y + 0.5 && hi.y >= bend.y - 0.5);
    let near = path_curve(&a)
        .iter()
        .map(|&p| (a.origin() + p).distance_to(bend))
        .fold(f32::MAX, f32::min);
    assert!(near < 1.0, "the curve goes through the bend");
    // Its ends aim at the bend: the arrow leaves the rectangle upwards.
    let start = a.start();
    assert!(
        start.y < 250.0,
        "leaves the rectangle towards the bend: {start:?}"
    );

    // The rectangle moves: its end follows it, the bend stays put.
    app.selected = vec![rect];
    drag(&mut app, (480.0, 202.0), (480.0, 402.0));
    let moved = el(&app, arrow);
    let bend2 = moved.origin() + moved.points[1];
    assert!(
        (bend2 - bend).length() < 0.01,
        "the bend stays: {bend:?} -> {bend2:?}"
    );
    assert!(
        moved.start().y > start.y + 100.0,
        "the end went with the rectangle"
    );
    assert_eq!(moved.points.len(), 3);
    // Moved with both its shapes, the arrow takes its bend along.
    app.selected = vec![rect, el(&app, arrow).end_bind.unwrap()];
    drag(&mut app, (480.0, 402.0), (480.0, 452.0));
    let along = el(&app, arrow);
    let bend3 = along.origin() + along.points[1];
    assert!(
        (bend3 - bend2 - Vector2::new(0.0, 50.0)).length() < 0.01,
        "carried along: {bend2:?} -> {bend3:?}"
    );
    let bend2 = bend3;

    // Two clicks on the bend take it out.
    app.selected = vec![arrow];
    press(&mut app, bend2.x, bend2.y, 1);
    release(&mut app, bend2.x, bend2.y);
    press(&mut app, bend2.x, bend2.y, 2);
    release(&mut app, bend2.x, bend2.y);
    assert_eq!(el(&app, arrow).points.len(), 2, "straight again");
}

#[test]
fn arrowheads_save_draw_and_come_from_the_panel() {
    let (mut app, _, _, arrow) = flowchart();
    app.selected = vec![arrow];
    assert!(
        app.ui_layout()
            .items
            .iter()
            .any(|i| matches!(i.action, UiAction::Heads(_))),
        "offered for an arrow"
    );
    for heads in HEADS {
        tap(&mut app, UiAction::Heads(heads));
        let a = el(&app, arrow);
        assert_eq!(a.heads, heads);
        let shape = build_shape(&a);
        let filled = !shape.ink.is_empty();
        assert_eq!(
            filled,
            matches!(heads, Heads::Triangle | Heads::Dot),
            "{heads:?} filled"
        );
        // The line twice over, and the head's strokes.
        let strokes = shape.strokes.len();
        let expect = match heads {
            Heads::Arrow | Heads::Bar => 2 + 4 - if heads == Heads::Bar { 2 } else { 0 },
            Heads::Both => 2 + 8,
            Heads::Triangle => 2 + 3,
            Heads::Dot | Heads::None => 2,
        };
        assert_eq!(strokes, expect, "{heads:?}");
        assert_eq!(
            load_text(&save_text(&app.elements)).unwrap(),
            app.elements
                .iter()
                .filter(|e| !e.deleted)
                .cloned()
                .collect::<Vec<_>>()
        );
    }
    // An old file, without the heads, routing and anchors, gets each kind's own.
    let saved = save_text(&app.elements);
    let old: String = saved
        .lines()
        .map(|l| {
            let cols: Vec<&str> = l.split('\t').collect();
            // the 19 columns before heads, routing and anchors
            if cols.len() > 19 {
                cols[..19].join("\t") + "\n"
            } else {
                format!("{l}\n")
            }
        })
        .collect();
    let loaded = load_text(&old).unwrap();
    assert_eq!(
        loaded.iter().find(|e| e.id == arrow).unwrap().heads,
        Heads::Arrow
    );
    // Not offered with nothing that has them.
    app.selected.clear();
    app.tool = Tool::Rectangle;
    assert!(!app
        .ui_layout()
        .items
        .iter()
        .any(|i| matches!(i.action, UiAction::Heads(_))));
}

#[test]
fn a_pencil_stroke_tapers_to_its_ends() {
    let mut app = board();
    key(&mut app, "p", NONE);
    press(&mut app, 300.0, 300.0, 1);
    for i in 1..=60 {
        let x = 300.0 + i as f32 * 8.0;
        app.event(&Input::Move {
            x,
            y: 300.0 + (x * 0.03).sin() * 40.0,
        });
    }
    release(&mut app, 780.0, 300.0 + (780.0f32 * 0.03).sin() * 40.0);
    let id = app.selected[0];
    let shape = build_shape(&el(&app, id));
    assert!(shape.strokes.is_empty() && shape.brush.len() > 60);
    let widths: Vec<f32> = shape.brush.iter().map(|b| b.1).collect();
    let middle = widths[widths.len() / 2];
    assert!(
        widths[0] < middle * 0.5 && *widths.last().unwrap() < middle * 0.5,
        "thin at its ends: {widths:?}"
    );
    // Drawn: ink along the middle, none far off it.
    let mut ov = Overlay::new(1200, 800);
    app.selected.clear();
    app.draw(&mut ov);
    let alpha = |x: u32, y: u32| ov.pixels()[((y * 1200 + x) * 4 + 3) as usize];
    let y = (300.0 + (540.0f32 * 0.03).sin() * 40.0).round() as u32;
    assert!(
        (y - 2..=y + 2).any(|y| alpha(540, y) > 200),
        "solid along its middle"
    );
    assert_eq!(alpha(540, y + 30), 0);
    // And exported: an SVG line a stretch, a PDF stroke a stretch.
    let svg = app.render_svg().unwrap();
    assert!(svg.matches("<line ").count() >= 60);
}

/// Each stretch of `el`'s path, in board units.
fn stretches(el: &Element) -> Vec<(Vector2, Vector2)> {
    el.points
        .windows(2)
        .map(|w| (el.origin() + w[0], el.origin() + w[1]))
        .collect()
}

fn square(el: &Element) -> bool {
    stretches(el)
        .iter()
        .all(|(a, b)| (a.x - b.x).abs() < 1e-3 || (a.y - b.y).abs() < 1e-3)
}

#[test]
fn an_elbow_arrow_runs_in_right_angles_from_side_to_side() {
    let (mut app, rect, ellipse, arrow) = flowchart();
    app.selected = vec![arrow];
    assert!(
        app.ui_layout()
            .items
            .iter()
            .any(|i| i.action == UiAction::Elbow(true)),
        "offered for an arrow"
    );
    tap(&mut app, UiAction::Elbow(true));
    let a = el(&app, arrow);
    assert!(a.elbow && square(&a), "right angles: {:?}", a.points);
    assert_eq!(
        (a.start_bind, a.end_bind),
        (Some(rect), Some(ellipse)),
        "still attached"
    );
    // Out of the rectangle's right side (560, 250), into the ellipse's left (800, 260).
    assert!(
        (a.start() - Vector2::new(560.0 + GAP, 250.0)).length() < 0.01,
        "{:?}",
        a.start()
    );
    assert!(
        (a.end() - Vector2::new(800.0 - GAP, 260.0)).length() < 0.01,
        "{:?}",
        a.end()
    );
    assert_eq!(a.points.len(), 4, "a Z: across, down, across");
    // Only its ends as handles.
    assert_eq!(app.handles(&a).len(), 2);

    // The ellipse moves below and behind the rectangle: the route turns
    // round, and never through either shape.
    app.selected = vec![ellipse];
    // (by its outline: it is not filled)
    drag(&mut app, (880.0, 201.0), (420.0, 501.0));
    assert!(el(&app, ellipse).center().y > 500.0, "the ellipse moved");
    let a = el(&app, arrow);
    assert!(square(&a), "right angles still: {:?}", a.points);
    let boxes = [el(&app, rect).bounds(), el(&app, ellipse).bounds()];
    for (i, (p, q)) in stretches(&a).into_iter().enumerate() {
        let n = a.points.len() - 1;
        if i == 0 || i + 1 == n {
            continue;
        }
        for (lo, hi) in boxes {
            let (x0, x1, y0, y1) = (p.x.min(q.x), p.x.max(q.x), p.y.min(q.y), p.y.max(q.y));
            assert!(
                !(x1 > lo.x && x0 < hi.x && y1 > lo.y && y0 < hi.y),
                "stretch {i} through a shape: {:?}",
                a.points
            );
        }
    }
    assert!(
        a.start().y > 300.0 - 1.0,
        "leaves the rectangle from below: {:?}",
        a.start()
    );
    // Its head points the way the last stretch runs.
    let curve = path_curve(&a);
    let last = curve[curve.len() - 1] - curve[curve.len() - 2];
    assert!(last.x.abs() < 1e-3 || last.y.abs() < 1e-3);

    // Saved and read back as an elbow.
    let read = load_text(&save_text(&app.elements)).unwrap();
    assert!(read.iter().find(|e| e.id == arrow).unwrap().elbow);
    // And back to a plain arrow: straight between its ends.
    app.selected = vec![arrow];
    tap(&mut app, UiAction::Elbow(false));
    assert_eq!(el(&app, arrow).points.len(), 2);
}

#[test]
fn an_elbow_drawn_free_turns_once_or_twice() {
    let mut app = board();
    app.style.elbow = true;
    key(&mut app, "a", NONE);
    drag(&mut app, (300.0, 200.0), (700.0, 500.0));
    let a = el(&app, app.selected[0]);
    assert!(
        a.elbow && square(&a) && a.points.len() == 4,
        "a Z between free ends: {:?}",
        a.points
    );
    assert!(
        (a.end() - Vector2::new(700.0, 500.0)).length() < 0.01,
        "ends where it was let go"
    );
    // Straight across: one stretch.
    key(&mut app, "a", NONE);
    drag(&mut app, (300.0, 650.0), (700.0, 650.0));
    assert_eq!(el(&app, app.selected[0]).points.len(), 2);
    // An end dragged: routed again.
    let id = app.selected[0];
    let end = el(&app, id).end();
    drag(&mut app, (end.x, end.y), (500.0, 750.0));
    let a = el(&app, id);
    assert!(
        square(&a) && (a.end() - Vector2::new(500.0, 750.0)).length() < 0.01,
        "{:?}",
        a.points
    );
}

#[test]
fn a_bent_line_moves_when_dragged_by_its_body() {
    let mut app = board();
    app.touch = true;
    let mut line = app.new_element(Kind::Line, Vector2::new(300.0, 400.0));
    line.points = vec![
        Vector2::new(0.0, 0.0),
        Vector2::new(80.0, -60.0),
        Vector2::new(160.0, 0.0),
        Vector2::new(240.0, -60.0),
        Vector2::new(320.0, 0.0),
    ];
    let id = app.add(line);
    app.commit();
    app.selected = vec![id];
    let before = el(&app, id);
    // A quarter of the way along a stretch, on the curve: not a handle.
    let curve = path_curve(&before);
    // (12 samples a stretch: the 3rd is a quarter of the first)
    let on = before.origin() + curve[3];
    assert!(
        app.handle_at(on).is_none(),
        "the line itself, not a handle, at {on:?}"
    );
    drag(&mut app, (on.x, on.y), (on.x + 50.0, on.y + 30.0));
    let after = el(&app, id);
    assert_eq!(after.points, before.points, "moved, not reshaped");
    assert!((after.origin() - before.origin() - Vector2::new(50.0, 30.0)).length() < 0.01);
    // Right on a stretch's middle, it still bends.
    let mids: Vec<Vector2> = app
        .handles(&after)
        .into_iter()
        .filter(|h| matches!(h.0, Handle::Mid(_)))
        .map(|h| h.1)
        .collect();
    assert!(!mids.is_empty(), "long stretches keep their middles");
    let m = mids[0];
    drag(&mut app, (m.x, m.y), (m.x, m.y + 40.0));
    assert_eq!(el(&app, id).points.len(), 6, "bent there");
}

#[test]
fn an_arrow_snaps_to_a_side_and_stays_on_it() {
    let (mut app, rect, ellipse, _) = flowchart();
    // The rectangle (400, 200)–(560, 300): its bottom's middle (480, 300).
    // The ellipse (800, 200)–(960, 320): its top's middle (880, 200).
    key(&mut app, "a", NONE);
    // Hovering with the arrow tool shows the connectors.
    app.event(&Input::Move { x: 470.0, y: 320.0 });
    let (_, _, shapes) = app.connecting().expect("connectors show");
    assert!(shapes.contains(&rect));
    // Drawn from near the bottom's middle to near the top's: held there.
    drag(&mut app, (476.0, 304.0), (884.0, 195.0));
    let id = app.selected[0];
    let a = el(&app, id);
    assert_eq!(
        (a.start_bind, a.start_anchor),
        (Some(rect), Some([0.5, 1.0]))
    );
    assert_eq!(
        (a.end_bind, a.end_anchor),
        (Some(ellipse), Some([0.5, 0.0]))
    );
    assert!(
        (a.start() - Vector2::new(480.0, 300.0 + GAP)).length() < 0.01,
        "{:?}",
        a.start()
    );
    assert!(
        (a.end() - Vector2::new(880.0, 200.0 - GAP)).length() < 0.01,
        "{:?}",
        a.end()
    );

    // The ellipse moves below and left of the rectangle: the end stays on
    // its top, where by itself it would go to the side facing the start.
    app.selected = vec![ellipse];
    // (by its bottom edge: arrows end on its top and left)
    // (below and left of the rectangle, clear of the style panel)
    drag(&mut app, (880.0, 319.0), (330.0, 619.0));
    assert!(el(&app, ellipse).center().x < 400.0, "the ellipse moved");
    let a = el(&app, id);
    let e = el(&app, ellipse);
    assert!(
        (a.end() - Vector2::new(e.center().x, e.y - GAP)).length() < 0.01,
        "still on its top: {:?}",
        a.end()
    );

    // An elbow leaves square to the side it is held on: down from the
    // rectangle's bottom, down into the ellipse's top.
    app.selected = vec![id];
    tap(&mut app, UiAction::Elbow(true));
    let a = el(&app, id);
    assert!(a.elbow && a.start_anchor.is_some(), "anchors kept");
    let pts: Vec<Vector2> = a.points.iter().map(|&p| a.origin() + p).collect();
    assert!(
        (pts[1].x - pts[0].x).abs() < 1e-3 && pts[1].y > pts[0].y,
        "leaves downwards: {pts:?}"
    );
    let n = pts.len();
    assert!(
        (pts[n - 1].x - pts[n - 2].x).abs() < 1e-3 && pts[n - 1].y > pts[n - 2].y,
        "arrives downwards: {pts:?}"
    );

    // Saved and read back held where they are.
    let read = load_text(&save_text(&app.elements)).unwrap();
    let r = read.iter().find(|e| e.id == id).unwrap();
    assert_eq!(
        (r.start_anchor, r.end_anchor),
        (Some([0.5, 1.0]), Some([0.5, 0.0]))
    );

    // An end dragged off its connector into the open: free, and unheld.
    let end = el(&app, id).end();
    drag(&mut app, (end.x, end.y), (1000.0, 650.0));
    let a = el(&app, id);
    assert_eq!((a.end_bind, a.end_anchor), (None, None));
    // Dropped inside a shape away from its connectors: bound, not held.
    let end = a.end();
    // (the ellipse's: the rectangle holds its start, and an arrow joins two)
    drag(&mut app, (end.x, end.y), (300.0, 540.0));
    let a = el(&app, id);
    assert_eq!((a.end_bind, a.end_anchor), (Some(ellipse), None));
}

#[test]
fn an_arrow_snaps_to_a_corner_and_leaves_it_straight_out() {
    let (mut app, rect, ellipse, _) = flowchart();
    // Eight connectors each: sides, then corners on the outline.
    for id in [rect, ellipse] {
        let e = el(&app, id);
        let points = connectors(&e);
        assert_eq!(points.len(), 8);
        for a in points {
            let d = outline_distance(&e, connector_point(&e, a));
            assert!(
                d.abs() < 0.5,
                "{:?} connector {a:?} on its outline ({d})",
                e.kind
            );
        }
    }
    // From the rectangle's bottom-right corner (560, 300) to the ellipse's
    // lower-left point at 45°.
    key(&mut app, "a", NONE);
    let e = el(&app, ellipse);
    let lower_left = connector_point(&e, connectors(&e)[6]);
    drag(
        &mut app,
        (562.0, 302.0),
        (lower_left.x - 3.0, lower_left.y + 3.0),
    );
    let id = app.selected[0];
    let a = el(&app, id);
    assert_eq!(
        (a.start_bind, a.start_anchor),
        (Some(rect), Some([1.0, 1.0]))
    );
    assert_eq!(a.end_bind, Some(ellipse));
    // Out of the corner diagonally, GAP away.
    let diag = Vector2::new(1.0, 1.0) * (GAP / 2f32.sqrt());
    assert!(
        (a.start() - (Vector2::new(560.0, 300.0) + diag)).length() < 0.05,
        "{:?}",
        a.start()
    );
    // Off the ellipse square to its curve there: further from the centre.
    let c = e.center();
    // (an ellipse's normal there: its distance's slope, (x/rx², y/ry²))
    let q = lower_left - c;
    let n = Vector2::new(q.x / (80.0 * 80.0), q.y / (60.0 * 60.0));
    let n = n * (1.0 / n.length());
    assert!(
        (a.end() - (lower_left + n * GAP)).length() < 0.05,
        "{:?}",
        a.end()
    );
    assert!(a.end().distance_to(c) > lower_left.distance_to(c));
    // An elbow from the corner leaves along one of the corner's sides, and
    // the one that heads towards the ellipse (right).
    app.selected = vec![id];
    tap(&mut app, UiAction::Elbow(true));
    let a = el(&app, id);
    let p: Vec<Vector2> = a.points.iter().map(|&q| a.origin() + q).collect();
    assert!(
        (p[1].y - p[0].y).abs() < 1e-3 && p[1].x > p[0].x,
        "leaves rightwards: {p:?}"
    );
    for w in p.windows(2) {
        assert!(
            (w[0].x - w[1].x).abs() < 1e-3 || (w[0].y - w[1].y).abs() < 1e-3,
            "right angles: {p:?}"
        );
    }
    // A diamond's corners are its sides' middles; its extra points sit on its edges.
    let mut d = app.new_element(Kind::Diamond, Vector2::new(300.0, 500.0));
    (d.w, d.h) = (200.0, 120.0);
    for a in connectors(&d) {
        assert!(outline_distance(&d, connector_point(&d, a)).abs() < 0.5);
    }
    d.id = 999;
}

/// Type `text` into the label being edited, and finish.
fn type_label(app: &mut App, text: &str) {
    let n = text.chars().count();
    app.set_editing_text(text, n, n);
    key(app, "Escape", NONE);
}

#[test]
fn an_arrow_takes_a_label_at_its_middle_that_goes_with_it() {
    let (mut app, _, ellipse, arrow) = flowchart();
    // Two clicks on the arrow, a third of the way along.
    let on = el(&app, arrow).start().lerp(el(&app, arrow).end(), 0.33);
    app.selected.clear();
    press(&mut app, on.x, on.y, 1);
    release(&mut app, on.x, on.y);
    press(&mut app, on.x, on.y, 2);
    release(&mut app, on.x, on.y);
    assert!(app.editing.is_some(), "a label is being typed");
    type_label(&mut app, "yes");
    let label = app.label_of(arrow).expect("the arrow's label");
    let middle = path_middle(&el(&app, arrow));
    assert!(
        (el(&app, label).center() - middle).length() < 0.01,
        "centred halfway along"
    );
    assert!(
        el(&app, arrow).end_bind.is_some(),
        "a click on an arrow leaves it attached"
    );
    // A press on the label takes the arrow.
    let c = el(&app, label).center();
    app.selected.clear();
    press(&mut app, c.x, c.y, 1);
    release(&mut app, c.x, c.y);
    assert_eq!(app.selected, vec![arrow]);
    // The ellipse moves: the arrow's middle moves, and the label with it.
    app.selected = vec![ellipse];
    drag(&mut app, (880.0, 319.0), (880.0, 619.0));
    let middle2 = path_middle(&el(&app, arrow));
    assert!((middle2 - middle).length() > 50.0);
    assert!(
        (el(&app, label).center() - middle2).length() < 0.01,
        "still halfway along"
    );
    // Drawn on a patch of paper, in the picture and the exports.
    let svg = app.render_svg().unwrap();
    assert!(
        svg.contains(&format!("fill=\"#{PAPER:06x}\"/>\n<text")),
        "a paper patch under it"
    );
    // The arrow goes, its label with it.
    app.selected = vec![arrow];
    key(&mut app, "Delete", NONE);
    assert!(app.get(label).is_none());
}

#[test]
fn arrows_snap_to_the_connectors_of_labels() {
    let (mut app, rect, _, arrow) = flowchart();
    // A label on the rectangle: "Go", centred in it.
    app.selected = vec![rect];
    key(&mut app, "Enter", NONE);
    type_label(&mut app, "Go");
    let go = app.label_of(rect).unwrap();
    let g = el(&app, go);
    // Its right side's middle is a connector of its own.
    let right = connector_point(&g, [1.0, 0.5]);
    key(&mut app, "a", NONE);
    drag(&mut app, (480.0, 600.0), (right.x + 3.0, right.y + 2.0));
    let id = app.selected[0];
    let a = el(&app, id);
    assert_eq!(
        (a.end_bind, a.end_anchor),
        (Some(go), Some([1.0, 0.5])),
        "held to the label"
    );
    assert!((a.end() - (right + Vector2::new(GAP, 0.0))).length() < 0.01);
    // The rectangle moves: its label with it, and the arrow's end with that.
    app.selected = vec![rect];
    drag(&mut app, (401.0, 250.0), (401.0, 150.0));
    let moved = connector_point(&el(&app, go), [1.0, 0.5]);
    assert!(
        (moved.y - right.y + 100.0).abs() < 0.01,
        "the label moved with its shape"
    );
    assert!(
        (el(&app, id).end() - (moved + Vector2::new(GAP, 0.0))).length() < 0.01,
        "and the arrow's end with it"
    );

    // An arrow's label is held to as well, but never by the arrow itself.
    app.selected = vec![arrow];
    key(&mut app, "Enter", NONE);
    type_label(&mut app, "then");
    let then = app.label_of(arrow).unwrap();
    assert!(
        !app.connects(&el(&app, then), arrow),
        "not to its own label"
    );
    assert!(app.connects(&el(&app, then), id), "another arrow's, yes");
    let top = connector_point(&el(&app, then), [0.5, 0.0]);
    key(&mut app, "a", NONE);
    // (from below and to the right, clear of the toolbar)
    drag(
        &mut app,
        (top.x + 200.0, top.y + 300.0),
        (top.x + 1.0, top.y - 2.0),
    );
    let b = el(&app, app.selected[0]);
    assert_eq!((b.end_bind, b.end_anchor), (Some(then), Some([0.5, 0.0])));
    // Saved and read back held to the label.
    let read = load_text(&save_text(&app.elements)).unwrap();
    assert_eq!(
        read.iter().find(|e| e.id == b.id).unwrap().end_bind,
        Some(then)
    );
}

#[test]
fn labels_take_a_size_emphasis_and_alignment_from_the_panel() {
    let (mut app, rect, ..) = flowchart();
    app.selected = vec![rect];
    key(&mut app, "Enter", NONE);
    type_label(&mut app, "a long first line\nshort");
    let label = app.label_of(rect).unwrap();
    // Offered with the shape selected, for its label.
    app.selected = vec![rect];
    let offered = |app: &App| {
        app.ui_layout()
            .items
            .iter()
            .any(|i| matches!(i.action, UiAction::Text(_)))
    };
    assert!(offered(&app));
    let before = el(&app, label);
    assert_eq!(
        (before.align, before.bold),
        (Align::Center, false),
        "a label starts centred and regular"
    );

    tap(&mut app, UiAction::Text(TextFlag::Bold));
    tap(&mut app, UiAction::Text(TextFlag::Italic));
    tap(&mut app, UiAction::Text(TextFlag::Underline));
    tap(&mut app, UiAction::FontSize(28.0));
    tap(&mut app, UiAction::Align(Align::Right));
    let l = el(&app, label);
    assert!(l.bold && l.italic && l.underline && l.font_size == 28.0 && l.align == Align::Right);
    assert!(
        l.w > before.w * 1.3 && l.h > before.h * 1.3,
        "laid out again at its new size"
    );
    assert!(
        app.active(UiAction::Text(TextFlag::Bold)),
        "the panel shows it"
    );
    // Turned off again by the same button.
    tap(&mut app, UiAction::Text(TextFlag::Italic));
    assert!(!el(&app, label).italic);
    // One undo step each.
    key(&mut app, "z", CMD);
    assert!(el(&app, label).italic);

    // Right-aligned: the short line ends where the long one does.
    app.editing = Some(Editing::new(label, &el(&app, label).text, 1.0));
    let layout = app.text_layout(label).unwrap();
    let (first_end, second_end) = (layout.caret(17).x, layout.caret(23).x);
    assert!(
        (first_end - second_end).abs() < 1.0,
        "{first_end} vs {second_end}"
    );
    assert!(
        layout.caret(18).x > layout.caret(0).x + 50.0,
        "the short line starts further in"
    );
    // While typing, the panel formats the text and the typing goes on.
    tap(&mut app, UiAction::Align(Align::Left));
    assert!(app.editing.is_some(), "still typing");
    assert_eq!(el(&app, label).align, Align::Left);
    let layout = app.text_layout(label).unwrap();
    assert!(
        (layout.caret(18).x - layout.caret(0).x).abs() < 0.5,
        "both lines start at the left"
    );
    key(&mut app, "Escape", NONE);

    // Saved, read back, and exported as formatted.
    let read = load_text(&save_text(&app.elements)).unwrap();
    let r = read.iter().find(|e| e.id == label).unwrap();
    assert!(r.bold && r.italic && r.underline && r.align == Align::Left && r.font_size == 28.0);
    let svg = app.render_svg().unwrap();
    assert!(svg.contains(r#"font-weight="bold" font-style="italic" text-decoration="underline""#));
    let pdf = String::from_utf8_lossy(&app.render_pdf().unwrap()).into_owned();
    assert!(pdf.contains(&format!(
        "{} 28 Tf",
        pdf_font(&pdf, "Helvetica-BoldOblique")
    )));
    // And drawn heavier than regular text.
    let ink = |app: &mut App| {
        let mut ov = Overlay::new(1200, 800);
        app.selected.clear();
        app.draw(&mut ov);
        ov.pixels().chunks(4).filter(|p| p[3] > 128).count()
    };
    let bold = ink(&mut app);
    app.get_mut(label).unwrap().bold = false;
    app.get_mut(label).unwrap().version += 1;
    app.layout();
    assert!(bold > ink(&mut app), "bold inks more");
    // Free text starts on the left; a plain shape offers no text rows.
    app.selected = vec![el(&app, rect).id];
    app.get_mut(label).unwrap().deleted = true;
    assert!(!offered(&app));
}

#[test]
fn the_style_sheet_fits_a_phone_on_its_side_with_every_row() {
    for (w, h) in [(844u32, 390u32), (390, 844), (320, 568)] {
        let mut app = board();
        app.view.sf = 3.0;
        app.size = (w * 3, h * 3);
        app.touch = true;
        app.demo();
        // A labelled shape and an arrow selected: text and arrow rows both.
        let shape = app
            .elements
            .iter()
            .find(|e| e.kind.is_box() && app.label_of(e.id).is_some())
            .unwrap()
            .id;
        let arrow_id = app
            .elements
            .iter()
            .find(|e| e.kind == Kind::Arrow)
            .unwrap()
            .id;
        app.selected = vec![shape, arrow_id];
        app.style_open = true;
        // A page's: the Font row's "+" too.
        app.can_open = true;
        assert!(app.text_apply() && app.heads_apply());
        assert_fits(&app, &format!("{w}×{h}, every row"));
    }
}

#[test]
fn a_label_takes_a_font_the_host_gives() {
    let (mut app, rect, ..) = flowchart();
    app.selected = vec![rect];
    key(&mut app, "Enter", NONE);
    type_label(&mut app, "Hello there");
    let label = app.label_of(rect).unwrap();
    app.selected = vec![rect];
    assert!(
        app.ui_layout()
            .items
            .iter()
            .any(|i| i.action == UiAction::Family(Family::Serif)),
        "offered"
    );
    let sans = el(&app, label).w;
    tap(&mut app, UiAction::Family(Family::Serif));
    assert_eq!(el(&app, label).family, Family::Serif);
    // No serif yet: asked for, and drawn in sans meanwhile.
    assert_eq!(app.wanted_faces(), vec![Family::Serif]);
    assert_eq!(el(&app, label).w, sans);
    let mut ov = Overlay::new(1200, 800);
    app.selected.clear();
    app.draw(&mut ov);
    let before: Vec<u8> = ov.pixels().to_vec();
    // Given one (the repo's DejaVu Sans stands in: it measures unlike the
    // UI face), the label is measured and drawn in it.
    let bytes = std::fs::read("src/openscad/DejaVuSans.ttf").unwrap();
    app.set_face(
        Family::Serif,
        threers::captions::CaptionFont::from_family_files(&bytes, None, None, None).unwrap(),
    );
    assert!(app.wanted_faces().is_empty());
    let given = el(&app, label);
    assert!(
        (given.w - sans).abs() > 1.0,
        "laid out again in it: {sans} -> {}",
        given.w
    );
    assert!(
        (given.center() - el(&app, rect).center()).length() < 0.01,
        "still centred"
    );
    let mut ov = Overlay::new(1200, 800);
    app.draw(&mut ov);
    assert_ne!(ov.pixels(), &before[..], "drawn again in it");
    // Saved, and exported by family.
    let read = load_text(&save_text(&app.elements)).unwrap();
    assert_eq!(
        read.iter().find(|e| e.id == label).unwrap().family,
        Family::Serif
    );
    assert!(app
        .render_svg()
        .unwrap()
        .contains(&format!("font-family=\"{}\"", Family::Serif.css())));
    let pdf = String::from_utf8_lossy(&app.render_pdf().unwrap()).into_owned();
    assert!(pdf.contains(&format!("{} 20 Tf", pdf_font(&pdf, "Times-Roman"))));
    // Bold serif is Times-Bold.
    app.selected = vec![rect];
    tap(&mut app, UiAction::Text(TextFlag::Bold));
    let pdf = String::from_utf8_lossy(&app.render_pdf().unwrap()).into_owned();
    assert!(pdf.contains(&format!("{} 20 Tf", pdf_font(&pdf, "Times-Bold"))));
}

#[test]
fn an_uploaded_font_joins_the_font_row_and_the_board_file() {
    let (mut app, rect, ..) = flowchart();
    app.selected = vec![rect];
    key(&mut app, "Enter", NONE);
    type_label(&mut app, "Mine");
    let label = app.label_of(rect).unwrap();
    app.selected = vec![rect];
    // No "+" where the host has no file picker; one where it has.
    let has = |app: &App, a: UiAction| app.ui_layout().items.iter().any(|i| i.action == a);
    assert!(!has(&app, UiAction::AddFont));
    app.can_open = true;
    assert!(has(&app, UiAction::AddFont));
    tap(&mut app, UiAction::AddFont);
    assert!(
        std::mem::take(&mut app.font_requested),
        "asks the host for a file"
    );

    // The host gives it: the selected label takes it.
    let bytes = std::fs::read("src/openscad/DejaVuSans.ttf").unwrap();
    let family = app.add_font("My, Hand!", &bytes, true).unwrap();
    assert_eq!(family.label(), "My Hand", "only what a board file can hold");
    assert_eq!(el(&app, label).family, family);
    assert!(has(&app, UiAction::Family(family)), "in the Font row");
    assert!(app.active(UiAction::Family(family)));
    // The same name, the same family.
    assert_eq!(custom_family("My Hand"), family);

    // Saved by name; read where it has not been given, it is asked for.
    let saved = save_text(&app.elements);
    assert!(saved.contains("font:My Hand"));
    let mut other = board();
    other.set_elements(load_text(&saved).unwrap());
    assert_eq!(other.get(label).unwrap().family, family);
    assert!(other.wanted_faces().contains(&family));
    assert!(
        !other.font_choices().contains(&family),
        "not offered before it is given"
    );
    other.add_font("My Hand", &bytes, false).unwrap();
    assert!(other.wanted_faces().is_empty());
    // Exported by its name.
    assert!(app
        .render_svg()
        .unwrap()
        .contains("font-family=\"My Hand, sans-serif\""));
}

#[test]
fn exports_carry_the_uploaded_fonts_they_use() {
    let (mut app, rect, ..) = flowchart();
    app.selected = vec![rect];
    key(&mut app, "Enter", NONE);
    type_label(&mut app, "Embedded é");
    app.selected = vec![rect];
    let bytes = std::fs::read("src/openscad/DejaVuSans.ttf").unwrap();
    let family = app.add_font("Embed Me", &bytes, true).unwrap();
    // Not a font: refused, and said why.
    assert!(app
        .add_font("Junk", b"not a font at all", false)
        .unwrap_err()
        .contains("TrueType"));

    // The SVG: an @font-face with the font, cut to the label's characters.
    let cut = export_font(&bytes, 400.0, "Embedded é".chars());
    assert!(
        cut.len() * 3 < bytes.len(),
        "kilobytes, not the whole file: {} of {}",
        cut.len(),
        bytes.len()
    );
    let svg = app.render_svg().unwrap();
    let start = svg.find("base64,").expect("embedded") + "base64,".len();
    let end = start + svg[start..].find(')').unwrap();
    assert_eq!(
        svg[start..end],
        base64(&cut),
        "the font cut to what it draws"
    );
    assert!(svg.contains("font-family: \"Embed Me\""));
    assert_eq!(
        svg.matches("@font-face").count(),
        1,
        "once, however many texts use it"
    );

    // The PDF: a TrueType font with its file, and the text set in it.
    let pdf = app.render_pdf().unwrap();
    let text: String = pdf.iter().map(|&b| b as char).collect();
    assert!(text.contains("/Subtype /TrueType /BaseFont /EmbedMe"));
    assert!(text.contains(&format!("/Length1 {}", cut.len())));
    assert!(
        text.contains(&format!("{} 20 Tf", pdf_font(&text, "EmbedMe"))),
        "the label in it"
    );
    let at = pdf
        .windows(64)
        .position(|w| w == &cut[..64])
        .expect("the font in the PDF");
    assert_eq!(&pdf[at..at + cut.len()], &cut[..]);
    // Its cross-references still point at their objects.
    let xref = pdf.windows(6).rposition(|w| w == b"\nxref\n").unwrap() + 1;
    let table = std::str::from_utf8(&pdf[xref..]).unwrap();
    for (n, entry) in table
        .lines()
        .skip(3)
        .take_while(|l| l.ends_with(" n "))
        .enumerate()
    {
        let at: usize = entry[..10].parse().unwrap();
        assert!(
            pdf[at..].starts_with(format!("{} 0 obj", n + 1).as_bytes()),
            "object {}",
            n + 1
        );
    }
    // A board with no uploaded font carries none.
    let label = app.label_of(rect).unwrap();
    app.get_mut(label).unwrap().family = Family::Sans;
    assert!(!app.render_svg().unwrap().contains("@font-face"));
    assert!(!String::from_utf8_lossy(&app.render_pdf().unwrap()).contains("FontFile2"));
    let _ = family;
}

#[test]
fn exports_carry_the_fetched_fonts_too() {
    let (mut app, rect, ..) = flowchart();
    app.selected = vec![rect];
    key(&mut app, "Enter", NONE);
    type_label(&mut app, "Serif text");
    app.selected = vec![rect];
    tap(&mut app, UiAction::Family(Family::Serif));
    // As a page gives what it fetched (DejaVu standing in for Lora): the
    // upright file, and an italic one.
    let upright = std::fs::read("src/openscad/DejaVuSans.ttf").unwrap();
    let mut italic = upright.clone();
    italic.extend_from_slice(b"\0"); // a different file, the same font
    app.set_face_files(Family::Serif, &upright, Some(&italic))
        .unwrap();

    // The SVG: a face under the name its texts give, Lora, for what they
    // use: upright only, while nothing is italic.
    let svg = app.render_svg().unwrap();
    assert_eq!(svg.matches("@font-face { font-family: \"Lora\"").count(), 1);
    assert!(!svg.contains("font-style: italic"));

    // The PDF: the upright file, the label in it.
    let pdf = String::from_utf8_lossy(&app.render_pdf().unwrap()).into_owned();
    assert!(!pdf.contains("/BaseFont /Lora-Italic "));
    assert!(pdf.contains(&format!("{} 20 Tf", pdf_font(&pdf, "Lora"))));
    // Italic: the italic file; bold, in a font without a weight axis (this
    // stand-in): stroked as well.
    tap(&mut app, UiAction::Text(TextFlag::Italic));
    tap(&mut app, UiAction::Text(TextFlag::Bold));
    let svg = app.render_svg().unwrap();
    assert!(svg.contains("font-style: italic"));
    let pdf = String::from_utf8_lossy(&app.render_pdf().unwrap()).into_owned();
    assert!(pdf.contains(&format!(
        "2 Tr 100.00 Tz {} 20 Tf",
        pdf_font(&pdf, "Lora-Italic")
    )));
    assert!(
        !pdf.contains(" 0.2100 1.0000 "),
        "no slant: it has its italic"
    );
    // Without an italic file, italic is slanted.
    app.set_face_files(Family::Serif, &upright, None).unwrap();
    let pdf = String::from_utf8_lossy(&app.render_pdf().unwrap()).into_owned();
    assert!(pdf.contains(" 0.2100 1.0000 "), "slanted");

    // A font whose licence keeps it off documents is not carried, but drawn.
    let mut restricted = upright.clone();
    let os2 = {
        let n = u16::from_be_bytes([upright[4], upright[5]]) as usize;
        (0..n)
            .map(|i| 12 + 16 * i)
            .find(|&e| &upright[e..e + 4] == b"OS/2")
            .map(|e| u32::from_be_bytes(upright[e + 8..e + 12].try_into().unwrap()) as usize)
            .unwrap()
    };
    restricted[os2 + 8..os2 + 10].copy_from_slice(&0x0002u16.to_be_bytes());
    assert!(embeddable(&upright) && !embeddable(&restricted));
    app.set_face_files(Family::Serif, &restricted, None)
        .unwrap();
    assert!(app.has_face(Family::Serif), "drawn in it");
    assert!(
        !app.render_svg().unwrap().contains("@font-face"),
        "but not carried"
    );
    // A collection is not carried either.
    assert!(!embeddable(b"ttcf\0\x01\0\0"));
}

#[test]
fn katagamis_five_are_offered_saved_and_fetched_italic_only_when_used() {
    let (mut app, rect, ..) = flowchart();
    app.selected = vec![rect];
    key(&mut app, "Enter", NONE);
    type_label(&mut app, "Katagami");
    let label = app.label_of(rect).unwrap();
    app.selected = vec![rect];
    for f in KATAGAMI {
        assert!(
            app.ui_layout()
                .items
                .iter()
                .any(|i| i.action == UiAction::Family(f)),
            "{f:?} offered"
        );
        assert_eq!(Family::parse(&f.name()), Some(f), "{f:?} by its name");
        assert!(f.tag().is_some(), "told apart before its font comes");
    }
    tap(&mut app, UiAction::Family(Family::KatagamiSerif));
    let read = load_text(&save_text(&app.elements)).unwrap();
    assert_eq!(
        read.iter().find(|e| e.id == label).unwrap().family,
        Family::KatagamiSerif
    );
    assert_eq!(app.wanted_faces(), vec![Family::KatagamiSerif]);
    // Its italic only once a text in it is italic.
    assert!(app.italic_families().is_empty());
    tap(&mut app, UiAction::Text(TextFlag::Italic));
    assert_eq!(app.italic_families(), vec![Family::KatagamiSerif]);
    // Exported by its name, and in Times in a PDF until it is given.
    assert!(app
        .render_svg()
        .unwrap()
        .contains("font-family=\"Katagami Serif, serif\""));
    let pdf = String::from_utf8_lossy(&app.render_pdf().unwrap()).into_owned();
    assert!(pdf.contains(&format!("{} 20 Tf", pdf_font(&pdf, "Times-Italic"))));
}

#[test]
fn cjk_fonts_are_asked_for_by_script_and_carried_by_the_exports() {
    // What each script needs, Chinese characters by the board's choice.
    assert_eq!(cjk_needs("hello", Cjk::Sc), vec![]);
    assert_eq!(cjk_needs("中文", Cjk::Tc), vec![Cjk::Tc]);
    assert_eq!(cjk_needs("ひらがな 漢字", Cjk::Sc), vec![Cjk::Jp, Cjk::Sc]);
    assert_eq!(cjk_needs("한국어", Cjk::Sc), vec![Cjk::Kr]);

    let (mut app, rect, ..) = flowchart();
    app.selected = vec![rect];
    key(&mut app, "Enter", NONE);
    type_label(&mut app, "Ωмир 中");
    let label = app.label_of(rect).unwrap();
    assert_eq!(app.wanted_cjk(), vec![Cjk::Sc]);
    // The menu's choice changes which forms are wanted.
    app.can_open = true;
    tap(&mut app, UiAction::Command(Command::Menu));
    tap(&mut app, UiAction::Command(Command::Han(Cjk::Jp)));
    assert_eq!(app.han, Cjk::Jp);
    assert_eq!(app.wanted_cjk(), vec![Cjk::Jp]);
    tap(&mut app, UiAction::Command(Command::Han(Cjk::Sc)));
    key(&mut app, "Escape", NONE);

    // Given (DejaVu stands in: no Chinese, but Greek and Cyrillic, which a
    // PDF's simple fonts can't encode either, so they take the same road).
    let bytes = std::fs::read("src/openscad/DejaVuSans.ttf").unwrap();
    let (faces, version) = (app.faces, el(&app, label).version);
    app.set_cjk(Cjk::Sc, &bytes).unwrap();
    assert!(app.wanted_cjk().is_empty());
    assert!(
        app.faces > faces && el(&app, label).version > version,
        "drawn and measured again with it"
    );
    assert!(ttf_glyph(&bytes, 'Ω').is_some() && ttf_glyph(&bytes, '中').is_none());
    assert!(ttf_advance(&bytes, ttf_glyph(&bytes, 'Ω').unwrap()).unwrap() > 500.0);

    // The SVG: the font, and named in the label's list before its generic.
    let svg = app.render_svg().unwrap();
    assert!(svg.contains("font-family: \"Katagami CJK SC\""));
    assert!(svg.contains("font-family=\"DejaVu Sans, Verdana, Katagami CJK SC, sans-serif\""));

    // The PDF: a Type 0 font over a CID font, drawn by glyph, mapped back.
    let pdf = app.render_pdf().unwrap();
    let text: String = pdf.iter().map(|&b| b as char).collect();
    assert!(text.contains("/Subtype /Type0 /BaseFont /KatagamiCJKSC /Encoding /Identity-H"));
    assert!(text.contains("/CIDFontType2") && text.contains("/CIDToGIDMap /Identity"));
    let omega = ttf_glyph(&bytes, 'Ω').unwrap();
    assert!(
        text.contains(&format!("<{omega:04X}> <03A9>")),
        "Ω mapped back to its character"
    );
    assert!(text.contains(&format!("{omega} [")), "its width");
    assert!(
        text.contains(&format!("<{omega:04X}")),
        "drawn by its glyph"
    );
    // (中 has no glyph in it: a ? in the label's own font)
    assert!(text.contains("(?) Tj") || text.contains(" ?) Tj"));
    let xref = pdf.windows(6).rposition(|w| w == b"\nxref\n").unwrap() + 1;
    let table = std::str::from_utf8(&pdf[xref..]).unwrap();
    for (n, entry) in table
        .lines()
        .skip(3)
        .take_while(|l| l.ends_with(" n "))
        .enumerate()
    {
        let at: usize = entry[..10].parse().unwrap();
        assert!(
            pdf[at..].starts_with(format!("{} 0 obj", n + 1).as_bytes()),
            "object {}",
            n + 1
        );
    }
}

#[test]
fn standard_pdf_fonts_are_fitted_to_the_boards_spacing() {
    // Adobe's widths: Helvetica's A, Times' A, Courier's anything.
    assert_eq!(standard_width(1, "A"), 667.0);
    assert_eq!(standard_width(3, "A"), 667.0, "oblique as wide as upright");
    assert_eq!(standard_width(5, "A"), 722.0);
    assert_eq!(standard_width(9, "Aé—"), 1800.0);
    assert_eq!(
        standard_width(1, "—"),
        1000.0,
        "an em dash, from Windows-1252's own codes"
    );

    // A sans label: Helvetica, scaled so each run is as wide as on screen.
    let (mut app, rect, ..) = flowchart();
    app.selected = vec![rect];
    key(&mut app, "Enter", NONE);
    type_label(&mut app, "Wide words here");
    let label = app.label_of(rect).unwrap();
    let pdf = String::from_utf8_lossy(&app.render_pdf().unwrap()).into_owned();
    let tz: f32 = {
        let at = pdf.find(" Tz /F1 20 Tf").expect("Helvetica, scaled");
        pdf[..at].rsplit(' ').next().unwrap().parse().unwrap()
    };
    let screen = el(&app, label).w;
    let helvetica = standard_width(1, "Wide words here") / 1000.0 * 20.0;
    assert!(
        (tz - 100.0 * screen / helvetica).abs() < 0.1,
        "{tz} vs {}",
        100.0 * screen / helvetica
    );
    assert!(pdf.contains("100 Tz\n"), "and back");

    // Given its sans as a file (a page's DejaVu Sans), it carries it: no
    // scaling, the face itself.
    // A host with the system's Helvetica Bold (DejaVu stands in): bold sans
    // text carries it, still fitted to the board, not Helvetica by name.
    let bytes = std::fs::read("src/openscad/DejaVuSans.ttf").unwrap();
    app.set_standard_face(2, &bytes);
    app.selected = vec![rect];
    tap(&mut app, UiAction::Text(TextFlag::Bold));
    let pdf = String::from_utf8_lossy(&app.render_pdf().unwrap()).into_owned();
    let bold = pdf_font(&pdf, "Helvetica-Bold");
    assert!(
        pdf.contains("/Subtype /TrueType /BaseFont /Helvetica-Bold") && pdf.contains("/FontFile2")
    );
    assert!(
        pdf.contains(&format!("0 Tr {} Tz {bold} 20 Tf", {
            let at = pdf.find(&format!(" Tz {bold} 20 Tf")).unwrap();
            pdf[..at].rsplit(' ').next().unwrap().to_string()
        })),
        "not stroked: a bold face"
    );
    assert!(
        !pdf.contains("/BaseFont /Helvetica "),
        "only the fonts used go in"
    );
    tap(&mut app, UiAction::Text(TextFlag::Bold));

    // Given its sans as a file (a page's DejaVu Sans), it carries it: no
    // scaling, the face itself; and its bold file for bold text.
    app.set_sans_file(&bytes, Some(&bytes[..]));
    let pdf = String::from_utf8_lossy(&app.render_pdf().unwrap()).into_owned();
    assert!(pdf.contains(&format!("100.00 Tz {} 20 Tf", pdf_font(&pdf, "DejaVuSans"))));
    assert!(!pdf.contains("/Helvetica"), "only the fonts used go in");
    app.selected = vec![rect];
    tap(&mut app, UiAction::Text(TextFlag::Bold));
    let pdf = String::from_utf8_lossy(&app.render_pdf().unwrap()).into_owned();
    assert!(
        pdf.contains(&format!(
            "0 Tr 100.00 Tz {} 20 Tf",
            pdf_font(&pdf, "DejaVuSans-Bold")
        )),
        "its bold file, not stroked"
    );
    assert!(app.render_svg().unwrap().contains("font-weight: 700"));
}

#[test]
fn a_shape_turns_by_its_handle_and_everything_follows_it() {
    let (mut app, rect, _, arrow) = flowchart();
    app.selected = vec![rect];
    key(&mut app, "Enter", NONE);
    type_label(&mut app, "Turned");
    let label = app.label_of(rect).unwrap();
    app.selected = vec![rect];
    let r = el(&app, rect);
    let c = r.pivot();
    let handle = |app: &App, h: Handle| {
        app.handles(&el(app, rect))
            .into_iter()
            .find(|x| x.0 == h)
            .unwrap()
            .1
    };
    // The handle stands above; dragged round to the right, a quarter turn.
    let top = handle(&app, Handle::Rotate);
    assert!(top.y < r.y && (top.x - c.x).abs() < 0.01);
    drag(&mut app, (top.x, top.y), (c.x + 150.0, c.y + 2.0));
    let r = el(&app, rect);
    assert!(
        (r.angle - std::f32::consts::FRAC_PI_2).abs() < 1e-5,
        "90°, held there: {}",
        r.angle.to_degrees()
    );
    // Its box: 160 × 100 stood on end, about the same middle.
    let (lo, hi) = r.bounds();
    assert!(((hi.x - lo.x) - 100.0).abs() < 0.01 && ((hi.y - lo.y) - 160.0).abs() < 0.01);
    assert!((r.pivot() - c).length() < 0.01);
    // Hit where it now is, not where it was.
    assert!(
        app.hits(&r, Vector2::new(c.x, c.y - 79.0)),
        "its turned end"
    );
    assert!(
        !app.hits(&r, Vector2::new(c.x - 79.0, c.y)),
        "not its old side"
    );
    // Near 45°: 45°.
    let top = handle(&app, Handle::Rotate);
    let near = c + turn(Vector2::new(0.0, -150.0), 47f32.to_radians());
    drag(&mut app, (top.x, top.y), (near.x, near.y));
    assert!((el(&app, rect).angle - std::f32::consts::FRAC_PI_4).abs() < 1e-5);

    // A corner of the turned box dragged out: the opposite one stays put.
    let fixed = handle(&app, Handle::Corner(0));
    let corner = handle(&app, Handle::Corner(2));
    let out = corner + turn(Vector2::new(40.0, 20.0), std::f32::consts::FRAC_PI_4);
    drag(&mut app, (corner.x, corner.y), (out.x, out.y));
    let grown = el(&app, rect);
    assert!(
        ((grown.w - 200.0).abs() < 0.5) && ((grown.h - 120.0).abs() < 0.5),
        "grown in its own frame: {} × {}",
        grown.w,
        grown.h
    );
    assert!(
        (handle(&app, Handle::Corner(0)) - fixed).length() < 0.5,
        "the far corner held"
    );

    // Its label turns with it; the arrow meets its turned outline.
    assert_eq!(el(&app, label).angle, grown.angle);
    // (GAP on from its outline along the arrow, which leaves a turned side
    // at a slant: within GAP of it, square to it)
    let a = el(&app, arrow);
    let d = outline_distance(&grown, a.start());
    assert!(
        d > 0.5 && d <= GAP + 0.01,
        "just off the turned outline: {d}"
    );
    let toward = el(&app, a.end_bind.unwrap()).center() - grown.pivot();
    let along = a.start() - grown.pivot();
    assert!(
        (along.x * toward.y - along.y * toward.x).abs() / toward.length() < 0.5,
        "on the way to its other shape"
    );
    // Saved with its turn.
    let read = load_text(&save_text(&app.elements)).unwrap();
    assert_eq!(
        read.iter().find(|e| e.id == rect).unwrap().angle,
        grown.angle
    );

    // A free text turns too: its picture, and its SVG and PDF.
    let mut t = app.new_element(Kind::Text, Vector2::new(700.0, 500.0));
    t.text = "Turned text".into();
    t.angle = std::f32::consts::FRAC_PI_2;
    let id = app.add(t);
    app.layout();
    let t = el(&app, id);
    let mut ov = Overlay::new(1200, 800);
    app.selected.clear();
    app.draw(&mut ov);
    let alpha = |x: u32, y: u32| ov.pixels()[((y * 1200 + x) * 4 + 3) as usize];
    let c = t.pivot();
    let ink = |x0: f32, y0: f32, x1: f32, y1: f32| {
        (x0 as u32..x1 as u32).any(|x| (y0 as u32..y1 as u32).any(|y| alpha(x, y) > 100))
    };
    assert!(
        ink(c.x - 8.0, c.y - t.w * 0.45, c.x + 8.0, c.y + t.w * 0.45),
        "down its turned length"
    );
    assert!(
        !ink(c.x - t.w * 0.45, c.y - 30.0, c.x - t.w * 0.3, c.y - 15.0),
        "not across where it was"
    );
    assert!(app
        .render_svg()
        .unwrap()
        .contains("transform=\"rotate(90.000 "));
    let pdf = String::from_utf8_lossy(&app.render_pdf().unwrap()).into_owned();
    assert!(
        pdf.contains("-0.0000 -1.0000 1.0000 -0.0000")
            || pdf.contains("0.0000 -1.0000 1.0000 0.0000"),
        "a quarter turn in its matrix"
    );

    // A line turns its points.
    let mut line = app.new_element(Kind::Line, Vector2::new(300.0, 600.0));
    line.points = vec![Vector2::new(0.0, 0.0), Vector2::new(100.0, 0.0)];
    let id = app.add(line);
    app.selected = vec![id];
    let top = app
        .handles(&el(&app, id))
        .into_iter()
        .find(|h| h.0 == Handle::Rotate)
        .unwrap()
        .1;
    drag(&mut app, (top.x, top.y), (350.0 + 150.0, 600.0));
    let l = el(&app, id);
    assert_eq!(l.angle, 0.0);
    assert!(
        (l.end() - l.start() - Vector2::new(0.0, 100.0)).length() < 0.01,
        "stood on end: {:?}",
        l.points
    );
}

#[test]
fn several_things_turn_together_about_their_middle() {
    let (mut app, rect, ellipse, arrow) = flowchart();
    // A line beside them, selected with both shapes.
    let mut line = app.new_element(Kind::Line, Vector2::new(400.0, 400.0));
    line.points = vec![Vector2::new(0.0, 0.0), Vector2::new(100.0, 0.0)];
    let line = app.add(line);
    app.commit();
    app.selected = vec![rect, ellipse, line];
    assert!(
        app.handles(&el(&app, rect))
            .iter()
            .any(|h| h.0 == Handle::Rotate),
        "(its own, alone)"
    );
    let ((lo, hi), at) = app.group_handle().expect("one handle for them all");
    let center = (lo + hi) * 0.5;
    let before: Vec<Element> = [rect, ellipse, line]
        .iter()
        .map(|&id| el(&app, id))
        .collect();
    // Round a quarter turn, to the right of the middle.
    drag(&mut app, (at.x, at.y), (center.x + 300.0, center.y + 3.0));
    let quarter = std::f32::consts::FRAC_PI_2;
    for (i, &id) in [rect, ellipse].iter().enumerate() {
        let e = el(&app, id);
        assert!((e.angle - quarter).abs() < 1e-5, "each turned a quarter");
        let want = center + turn(before[i].pivot() - center, quarter);
        assert!(
            (e.pivot() - want).length() < 0.01,
            "each swung round the middle"
        );
    }
    let l = el(&app, line);
    assert_eq!(l.angle, 0.0);
    assert!(
        (l.end() - l.start() - Vector2::new(0.0, 100.0)).length() < 0.01,
        "the line's points turned"
    );
    // The arrow they hold at both ends went round with them, still held.
    let a = el(&app, arrow);
    assert_eq!((a.start_bind, a.end_bind), (Some(rect), Some(ellipse)));
    // One step to undo.
    key(&mut app, "z", CMD);
    assert_eq!(el(&app, rect).angle, 0.0);
    assert!((el(&app, rect).pivot() - before[0].pivot()).length() < 0.01);
    // A second finger calls it off midway.
    app.touch = true;
    let ((_, _), at) = app.group_handle().unwrap();
    press(&mut app, at.x, at.y, 1);
    app.event(&Input::Move {
        x: center.x + 300.0,
        y: center.y,
    });
    app.event(&Input::Cancel);
    assert_eq!(el(&app, rect).angle, 0.0, "called off");
}

#[test]
fn things_snap_to_the_grid_and_to_angles() {
    let mut app = board();
    app.can_open = true;
    // Off at first; the menu's toggles and G turn them on.
    tap(&mut app, UiAction::Command(Command::Menu));
    tap(&mut app, UiAction::Command(Command::Grid));
    tap(&mut app, UiAction::Command(Command::Angles));
    assert!(
        app.grid && app.snap_angles && app.menu_open,
        "both on, the menu still open"
    );
    key(&mut app, "Escape", NONE);
    key(&mut app, "g", NONE);
    assert!(!app.grid);
    key(&mut app, "g", NONE);
    assert!(app.grid);

    // Drawn to the grid.
    key(&mut app, "r", NONE);
    drag(&mut app, (401.0, 203.0), (559.0, 297.0));
    let id = app.selected[0];
    let r = el(&app, id);
    assert_eq!((r.x, r.y, r.w, r.h), (400.0, 200.0, 160.0, 100.0));
    // Moved to the grid: its corner lands on a grid point.
    drag(&mut app, (401.0, 250.0), (414.0, 258.0));
    let r = el(&app, id);
    assert_eq!((r.x % GRID, r.y % GRID), (0.0, 0.0), "at {}, {}", r.x, r.y);
    // A corner dragged: to the grid.
    let corner = app
        .handles(&r)
        .into_iter()
        .find(|h| h.0 == Handle::Corner(2))
        .unwrap()
        .1;
    drag(
        &mut app,
        (corner.x, corner.y),
        (corner.x + 33.0, corner.y + 9.0),
    );
    let r = el(&app, id);
    assert_eq!(
        ((r.x + r.w) % GRID, (r.y + r.h) % GRID),
        (0.0, 0.0),
        "{} × {}",
        r.w,
        r.h
    );

    // A line, to 15°: drawn at about 11°.
    key(&mut app, "l", NONE);
    drag(&mut app, (600.0, 600.0), (800.0, 640.0));
    let l = el(&app, app.selected[0]);
    let d = l.end() - l.start();
    assert!(
        (d.y.atan2(d.x).to_degrees() - 15.0).abs() < 0.01,
        "{}",
        d.y.atan2(d.x).to_degrees()
    );

    // A turn, to 15° always: 52° is 45°, which a magnet alone would leave.
    app.selected = vec![id];
    let r = el(&app, id);
    let top = app
        .handles(&r)
        .into_iter()
        .find(|h| h.0 == Handle::Rotate)
        .unwrap()
        .1;
    let to = r.pivot() + turn(Vector2::new(0.0, -150.0), 52f32.to_radians());
    drag(&mut app, (top.x, top.y), (to.x, to.y));
    assert!((el(&app, id).angle.to_degrees() - 45.0).abs() < 0.01);

    // The grid is drawn: its lines on the paper, none without it.
    let mut empty = board();
    empty.paints_paper = true;
    let lines = |app: &mut App| {
        let mut ov = Overlay::new(1200, 800);
        app.draw(&mut ov);
        let px = |x: u32, y: u32| ov.pixels()[((y * 1200 + x) * 4) as usize];
        // a column of the paper away from the panels: how many rows differ
        (300..700)
            .filter(|&y| px(700, y) != px(700, 300) || px(700, y) != px(700, 301))
            .count()
    };
    let none = lines(&mut empty);
    empty.grid = true;
    assert!(lines(&mut empty) > none + 10, "grid lines across the board");
}

/// A small PNG: `w × h`, a gradient, its right half see-through where `alpha`.
fn png(w: u32, h: u32, alpha: bool) -> Vec<u8> {
    let rgba: Vec<u8> = (0..h)
        .flat_map(|y| {
            (0..w).flat_map(move |x| {
                [
                    (x * 255 / w) as u8,
                    (y * 255 / h) as u8,
                    128,
                    if alpha && x >= w / 2 { 0 } else { 255 },
                ]
            })
        })
        .collect();
    threers::utils::png::encode_png(w, h, &rgba)
}

#[test]
fn a_picture_dropped_on_the_board_is_placed_drawn_saved_and_exported() {
    let mut app = board();
    // Dropped at (600, 400): its middle there, at its own size.
    app.drop_file(
        "photo.png",
        &png(120, 80, false),
        Vector2::new(600.0, 400.0),
    )
    .unwrap();
    let id = app.selected[0];
    let p = el(&app, id);
    assert_eq!(p.kind, Kind::Image);
    assert_eq!((p.w, p.h), (120.0, 80.0));
    assert!((p.pivot() - Vector2::new(600.0, 400.0)).length() < 0.01);
    // Drawn: its pixels where it is.
    let mut ov = Overlay::new(1200, 800);
    app.selected.clear();
    app.draw(&mut ov);
    let px = |x: u32, y: u32| &ov.pixels()[((y * 1200 + x) * 4) as usize..][..4];
    assert_eq!(px(600, 400)[3], 255, "opaque where it is");
    assert!(
        px(545, 400)[0] < 40 && px(655, 400)[0] > 215,
        "its gradient, left to right"
    );
    assert_eq!(px(700, 400)[3], 0, "nothing past it");
    // A big one is fitted to 480 points.
    app.drop_file(
        "big.png",
        &png(2000, 1000, false),
        Vector2::new(300.0, 300.0),
    )
    .unwrap();
    let big = el(&app, app.selected[0]);
    assert_eq!((big.w, big.h), (480.0, 240.0));
    // Not a picture: said so.
    assert!(app
        .drop_file("notes.txt", b"hello", Vector2::new(0.0, 0.0))
        .unwrap_err()
        .contains("PNG or a JPEG"));

    // A corner dragged: it keeps its proportions.
    app.selected = vec![id];
    let corner = app
        .handles(&el(&app, id))
        .into_iter()
        .find(|h| h.0 == Handle::Corner(2))
        .unwrap()
        .1;
    drag(
        &mut app,
        (corner.x, corner.y),
        (corner.x + 60.0, corner.y + 5.0),
    );
    let p = el(&app, id);
    assert!(
        (p.w / p.h - 1.5).abs() < 1e-3 && p.w > 170.0,
        "{} × {}",
        p.w,
        p.h
    );
    // Arrows hold to it.
    key(&mut app, "a", NONE);
    drag(&mut app, (900.0, 700.0), (p.x + 10.0, p.y + 10.0));
    assert_eq!(el(&app, app.selected[0]).end_bind, Some(id));

    // Saved with its file, read back the same.
    let saved = save_text(&app.elements);
    let read = load_text(&saved).unwrap();
    let back = read.iter().find(|e| e.id == id).unwrap();
    assert_eq!(
        back.image.as_ref().unwrap().bytes,
        p.image.as_ref().unwrap().bytes
    );
    // A board dropped opens rather than going on as a picture.
    let mut other = board();
    let png_board = app.render_png().unwrap();
    other
        .drop_file("exported.png", &png_board, Vector2::new(0.0, 0.0))
        .unwrap();
    assert!(
        other.elements.iter().any(|e| e.kind == Kind::Image),
        "opened, its pictures with it"
    );

    // Exported: the SVG carries its file; the PDF draws it as an image.
    let svg = app.render_svg().unwrap();
    assert!(svg.contains(&format!(
        "href=\"data:image/png;base64,{}\"",
        base64(&p.image.as_ref().unwrap().bytes)
    )));
    let pdf = String::from_utf8_lossy(&app.render_pdf().unwrap()).into_owned();
    assert!(pdf.contains("/Subtype /Image /Width 120 /Height 80") && pdf.contains("/Im1 Do"));
    assert!(pdf.contains("/XObject << /Im1 "), "{}", &pdf[..0]);
    // A see-through one carries its alpha as a soft mask.
    let mut clear = board();
    clear
        .drop_file("clear.png", &png(40, 20, true), Vector2::new(200.0, 200.0))
        .unwrap();
    let pdf = String::from_utf8_lossy(&clear.render_pdf().unwrap()).into_owned();
    assert!(pdf.contains("/SMask") && pdf.contains("/ColorSpace /DeviceGray"));
}

#[test]
fn shapes_copy_cut_and_paste_with_their_labels_and_arrows() {
    let (mut app, rect, ellipse, arrow) = flowchart();
    app.selected = vec![rect];
    key(&mut app, "Enter", NONE);
    type_label(&mut app, "One");
    let count = |app: &App| app.elements.iter().filter(|e| !e.deleted).count();
    let before = count(&app);

    // Both shapes copied: their labels and the arrow between them come too.
    app.selected = vec![rect, ellipse];
    key(&mut app, "c", CMD);
    app.pointer = Vector2::new(600.0, 600.0);
    key(&mut app, "v", CMD);
    assert_eq!(count(&app), before + 4, "two shapes, a label and the arrow");
    let pasted: Vec<Element> = app.selected.iter().map(|&id| el(&app, id)).collect();
    assert_eq!(
        pasted.len(),
        3,
        "the shapes and the arrow selected, not the label"
    );
    assert!(
        pasted
            .iter()
            .all(|e| ![rect, ellipse, arrow].contains(&e.id)),
        "new numbers"
    );
    let new_arrow = pasted.iter().find(|e| e.kind == Kind::Arrow).unwrap();
    let ids: Vec<u64> = pasted.iter().map(|e| e.id).collect();
    assert!(
        ids.contains(&new_arrow.start_bind.unwrap()) && ids.contains(&new_arrow.end_bind.unwrap()),
        "held to the copies"
    );
    let new_rect = pasted.iter().find(|e| e.kind == Kind::Rectangle).unwrap();
    assert_eq!(
        el(&app, app.label_of(new_rect.id).unwrap()).text,
        "One",
        "its label with it"
    );
    // Where the pointer is: their middle there.
    let (lo, hi) = pasted.iter().map(Element::bounds).fold(
        (
            Vector2::new(f32::MAX, f32::MAX),
            Vector2::new(f32::MIN, f32::MIN),
        ),
        |(a, b), (c, d)| {
            (
                Vector2::new(a.x.min(c.x), a.y.min(c.y)),
                Vector2::new(b.x.max(d.x), b.y.max(d.y)),
            )
        },
    );
    assert!(((lo + hi) * 0.5 - Vector2::new(600.0, 600.0)).length() < 2.0);

    // One shape alone: an arrow to something not copied comes loose.
    app.selected = vec![arrow, rect];
    let text = app.copy_selection().unwrap();
    let mut other = board();
    assert!(
        other.paste_text(&text, Some(Vector2::new(300.0, 300.0))),
        "another board takes it"
    );
    let a = other
        .elements
        .iter()
        .find(|e| e.kind == Kind::Arrow)
        .unwrap();
    assert!(
        a.start_bind.is_some() && a.end_bind.is_none(),
        "held to what came, loose of what did not"
    );

    // Cut: gone here, on the clipboard.
    app.selected = vec![ellipse];
    let with = count(&app);
    key(&mut app, "x", CMD);
    assert!(app.get(ellipse).is_none() && count(&app) < with);
    key(&mut app, "v", CMD);
    assert!(
        app.elements
            .iter()
            .filter(|e| !e.deleted && e.kind == Kind::Ellipse)
            .count()
            >= 2,
        "pasted back"
    );

    // Plain text from elsewhere: a text of it.
    assert!(app.paste_text("hello\nworld", Some(Vector2::new(800.0, 200.0))));
    let t = el(&app, app.selected[0]);
    assert_eq!((t.kind, t.text.as_str()), (Kind::Text, "hello\nworld"));

    // The menu's, on a phone: through the host's clipboard.
    app.host_clipboard = true;
    app.can_open = true;
    app.selected = vec![rect];
    tap(&mut app, UiAction::Command(Command::Menu));
    tap(&mut app, UiAction::Command(Command::Copy));
    let copied = app.clipboard_out.take().expect("for the page to write");
    assert!(copied.starts_with("threers-board 1"));
    tap(&mut app, UiAction::Command(Command::Menu));
    tap(&mut app, UiAction::Command(Command::Paste));
    assert!(std::mem::take(&mut app.paste_requested));
    let n = count(&app);
    app.paste(&copied);
    assert!(count(&app) > n, "the page hands it back");
}

#[test]
fn groups_select_move_and_copy_whole_and_things_align_and_spread() {
    let (mut app, rect, ellipse, _arrow) = flowchart();
    key(&mut app, "r", NONE);
    drag(&mut app, (400.0, 500.0), (440.0, 560.0));
    let small = app.selected[0];

    // Grouped: a click on one takes both, a drag moves both.
    app.selected = vec![rect, ellipse];
    key(&mut app, "g", CMD);
    let g = el(&app, rect).group;
    assert!(g.is_some() && el(&app, ellipse).group == g);
    app.selected.clear();
    drag(&mut app, (400.0, 250.0), (400.0, 250.0));
    let mut sel = app.selected.clone();
    sel.sort();
    assert_eq!(
        sel,
        {
            let mut v = vec![rect, ellipse];
            v.sort();
            v
        },
        "a member's click takes its group"
    );
    let ex = el(&app, ellipse).x;
    drag(&mut app, (400.0, 250.0), (420.0, 270.0));
    assert_eq!(el(&app, ellipse).x, ex + 20.0, "moved with it");
    // A box catching part of it takes all of it.
    app.selected.clear();
    drag(&mut app, (380.0, 180.0), (600.0, 400.0));
    assert!(app.selected.contains(&ellipse), "{:?}", app.selected);

    // Saved and read back: still a group.
    let read = load_text(&save_text(&app.elements)).unwrap();
    assert_eq!(read.iter().find(|e| e.id == rect).unwrap().group, g);
    // Duplicated: a group of its own.
    app.selected = vec![rect, ellipse];
    key(&mut app, "d", CMD);
    let copies = app.selected.clone();
    let cg = el(&app, copies[0]).group;
    assert!(cg.is_some() && cg != g && copies.iter().all(|&c| el(&app, c).group == cg));
    key(&mut app, "Delete", NONE);

    // Lined up: the group moves whole, as one thing.
    app.selected = vec![rect, ellipse, small];
    app.style_open = true;
    let (rx, ey) = (el(&app, rect).x, el(&app, ellipse).y);
    let lo = [rect, ellipse, small]
        .iter()
        .map(|&i| el(&app, i).bounds().0.y)
        .fold(f32::MAX, f32::min);
    tap(&mut app, UiAction::Arrange(Arrange::Top));
    let top = |app: &App, id| el(app, id).bounds().0.y;
    assert!(
        (top(&app, small) - lo).abs() < 0.01,
        "the lone one to the top"
    );
    assert!(
        (top(&app, rect) - lo).abs() < 0.01 && (el(&app, ellipse).y - ey).abs() < 0.01,
        "the group as one: its top already is"
    );
    let ex = el(&app, ellipse).x;
    tap(&mut app, UiAction::Arrange(Arrange::Left));
    assert!((el(&app, small).bounds().0.x - el(&app, rect).bounds().0.x).abs() < 0.01);
    assert!(
        ((el(&app, rect).x - rx) - (el(&app, ellipse).x - ex)).abs() < 0.01,
        "the group moved whole"
    );

    // Ungrouped, then spread across: equal gaps, the outer two kept.
    key(&mut app, "g", CMD_SHIFT);
    assert!(el(&app, rect).group.is_none());
    key(&mut app, "o", NONE);
    drag(&mut app, (100.0, 700.0), (130.0, 730.0));
    let far = app.selected[0];
    app.selected = vec![rect, ellipse, small, far];
    let ids = [rect, ellipse, small, far];
    let (l0, r0) = (
        ids.iter()
            .map(|&i| el(&app, i).bounds().0.x)
            .fold(f32::MAX, f32::min),
        ids.iter()
            .map(|&i| el(&app, i).bounds().1.x)
            .fold(f32::MIN, f32::max),
    );
    tap(&mut app, UiAction::Arrange(Arrange::SpreadX));
    let mut spans: Vec<(f32, f32)> = ids
        .iter()
        .map(|&i| {
            let b = el(&app, i).bounds();
            (b.0.x, b.1.x)
        })
        .collect();
    spans.sort_by(|a, b| (a.0 + a.1).total_cmp(&(b.0 + b.1)));
    let gaps: Vec<f32> = spans.windows(2).map(|w| w[1].0 - w[0].1).collect();
    assert!(gaps.iter().all(|g| (g - gaps[0]).abs() < 0.01), "{gaps:?}");
    assert!(
        (spans[0].0 - l0).abs() < 0.01 && (spans[3].1 - r0).abs() < 0.01,
        "the outer two stay"
    );
}

#[test]
fn a_finger_selects_several_groups_aligns_and_restacks_from_the_sheet() {
    let (mut app, rect, ellipse, arrow) = flowchart();
    app.view.sf = 3.0;
    app.size = (390 * 3, 844 * 3);
    app.touch = true;
    // (the shapes where a phone's board shows them)
    let at = |app: &App, id| {
        app.view
            .to_screen(el(app, id).bounds().0 + Vector2::new(0.0, 20.0))
    };
    let tap_at = |app: &mut App, p: Vector2| {
        press(app, p.x, p.y, 1);
        release(app, p.x, p.y);
    };
    let r = at(&app, rect);
    tap_at(&mut app, r);
    assert_eq!(app.selected, vec![rect]);
    tap(&mut app, UiAction::Command(Command::Style));
    tap(&mut app, UiAction::Command(Command::Several));
    assert!(app.several && app.style_open);
    // Taps now add, and take away.
    let e = at(&app, ellipse);
    tap_at(&mut app, e);
    assert_eq!(app.selected, vec![rect, ellipse]);
    let a = app.view.to_screen(Vector2::new(680.0, 255.0));
    tap_at(&mut app, a);
    assert!(app.selected.contains(&arrow));
    tap_at(&mut app, a);
    assert_eq!(
        app.selected,
        vec![rect, ellipse],
        "a second tap takes it off"
    );
    // Grouped, lined up, restacked: every one a button on the sheet.
    tap(&mut app, UiAction::Command(Command::Group));
    assert!(el(&app, rect).group.is_some());
    tap(&mut app, UiAction::Command(Command::Ungroup));
    assert!(el(&app, rect).group.is_none());
    tap(&mut app, UiAction::Arrange(Arrange::Middle));
    assert!((el(&app, rect).center().y - el(&app, ellipse).center().y).abs() < 0.01);
    app.selected = vec![rect];
    tap(&mut app, UiAction::Command(Command::Back));
    assert_eq!(app.elements[0].id, rect);
    tap(&mut app, UiAction::Command(Command::Front));
    assert_eq!(
        app.elements
            .iter()
            .rfind(|e| !e.deleted && e.container.is_none())
            .unwrap()
            .id,
        rect
    );
    tap(&mut app, UiAction::Command(Command::SelectAll));
    assert_eq!(app.selected.len(), 3);
    assert_fits(&app, "390×844, the selection rows");
    // And from the menu, with nothing selected.
    app.selected.clear();
    tap(&mut app, UiAction::Command(Command::Menu));
    tap(&mut app, UiAction::Command(Command::SelectAll));
    assert_eq!(app.selected.len(), 3);
}

#[test]
fn the_layers_panel_lists_front_first_and_selects() {
    let (mut app, rect, ellipse, arrow) = flowchart();
    app.selected = vec![rect];
    key(&mut app, "Enter", NONE);
    type_label(&mut app, "Start here");
    app.selected.clear();
    tap(&mut app, UiAction::Command(Command::Layers));
    assert!(app.layers_open);
    let rows: Vec<u64> = app
        .ui_layout()
        .items
        .iter()
        .filter_map(|i| {
            if let UiAction::Layer(id) = i.action {
                Some(id)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(
        rows,
        vec![arrow, ellipse, rect],
        "the front first, no labels"
    );
    assert_eq!(
        (
            app.layer_name(rect).as_str(),
            app.layer_name(ellipse).as_str()
        ),
        ("Start here", "Ellipse")
    );
    assert_eq!(
        app.layer_name(arrow),
        "Start here → Ellipse",
        "an arrow by what it joins"
    );
    tap(&mut app, UiAction::Layer(ellipse));
    assert_eq!(app.selected, vec![ellipse]);
    // Shift adds.
    let r = app
        .ui_layout()
        .items
        .iter()
        .find(|i| i.action == UiAction::Layer(rect))
        .unwrap()
        .rect;
    let (x, y) = (r[0] + 20.0, r[1] + 5.0);
    app.event(&Input::Press {
        x,
        y,
        clicks: 1,
        mods: Mods {
            shift: true,
            control: false,
            alt: false,
            meta: false,
        },
    });
    release(&mut app, x, y);
    assert_eq!(app.selected, vec![ellipse, rect]);
    assert_fits(&app, "wide, layers open");

    // On a phone: from the menu, paged when long.
    app.view.sf = 3.0;
    app.size = (320 * 3, 568 * 3);
    app.touch = true;
    app.layers_open = false;
    for i in 0..30 {
        key(&mut app, "r", NONE);
        let (x, y) = (
            100.0 + (i % 6) as f32 * 120.0,
            600.0 + (i / 6) as f32 * 90.0,
        );
        drag(&mut app, (x, y), (x + 60.0, y + 60.0));
    }
    tap(&mut app, UiAction::Command(Command::Menu));
    tap(&mut app, UiAction::Command(Command::Layers));
    assert!(app.layers_open);
    assert_fits(&app, "320×568, layers open");
    let first = app.ui_layout().items.iter().find_map(|i| {
        if let UiAction::Layer(id) = i.action {
            Some(id)
        } else {
            None
        }
    });
    tap(&mut app, UiAction::LayersPage(true));
    let next = app.ui_layout().items.iter().find_map(|i| {
        if let UiAction::Layer(id) = i.action {
            Some(id)
        } else {
            None
        }
    });
    assert!(
        first.is_some() && next.is_some() && first != next,
        "paged on"
    );
    tap(&mut app, UiAction::LayersPage(false));
    assert_eq!(
        app.ui_layout()
            .items
            .iter()
            .find_map(|i| if let UiAction::Layer(id) = i.action {
                Some(id)
            } else {
                None
            }),
        first
    );
    // The style sheet takes its place, and back.
    app.selected = vec![rect];
    tap(&mut app, UiAction::Command(Command::Style));
    assert!(!app.layers_open && app.style_open);
}

#[test]
fn layers_reorder_by_dragging_their_rows() {
    let (mut app, rect, ellipse, arrow) = flowchart();
    app.selected = vec![rect];
    key(&mut app, "Enter", NONE);
    type_label(&mut app, "One");
    let label = app.label_of(rect).unwrap();
    app.layers_open = true;
    let row = |app: &App, id| {
        app.ui_layout()
            .items
            .iter()
            .find(|i| i.action == UiAction::Layer(id))
            .unwrap()
            .rect
    };
    let stack = |app: &App| app.layer_ids();
    assert_eq!(stack(&app), vec![arrow, ellipse, rect]);
    // The back one dragged to the top: in front of everything, its label with it.
    let (r, top) = (row(&app, rect), row(&app, arrow));
    drag(
        &mut app,
        (r[0] + 40.0, r[1] + r[3] * 0.5),
        (top[0] + 40.0, top[1] + 2.0),
    );
    assert_eq!(stack(&app), vec![rect, arrow, ellipse]);
    let at = |id| app.elements.iter().position(|e| e.id == id).unwrap();
    assert!(at(label) > at(rect), "its label still drawn over it");
    // Undone in one step.
    key(&mut app, "z", CMD);
    assert_eq!(stack(&app), vec![arrow, ellipse, rect]);
    // The front one to the bottom, past the last row.
    let (a, last) = (row(&app, arrow), row(&app, rect));
    drag(
        &mut app,
        (a[0] + 40.0, a[1] + a[3] * 0.5),
        (last[0] + 40.0, last[1] + last[3] + 4.0),
    );
    assert_eq!(stack(&app), vec![ellipse, rect, arrow]);
    // A press without a move only selects.
    let e = row(&app, ellipse);
    drag(
        &mut app,
        (e[0] + 40.0, e[1] + 8.0),
        (e[0] + 41.0, e[1] + 9.0),
    );
    assert_eq!(stack(&app), vec![ellipse, rect, arrow]);
    assert_eq!(app.selected, vec![ellipse]);
}

#[test]
fn layers_hide_and_lock() {
    let (mut app, rect, ellipse, arrow) = flowchart();
    app.selected = vec![rect];
    key(&mut app, "Enter", NONE);
    type_label(&mut app, "One");
    let label = app.label_of(rect).unwrap();
    app.layers_open = true;
    app.selected = vec![rect];
    assert_fits(&app, "wide, layers with their toggles");

    // Hidden: out of the selection, not drawn or exported, not picked.
    tap(&mut app, UiAction::LayerHide(rect));
    assert!(
        el(&app, rect).hidden && el(&app, label).hidden,
        "its label with it"
    );
    assert!(app.selected.is_empty());
    let mut ov = Overlay::new(1200, 800);
    app.draw(&mut ov);
    let inside =
        |ov: &Overlay, x: u32, y: u32| ov.pixels()[((y * 1200 + x) * 4) as usize..][..4].to_vec();
    assert_eq!(inside(&ov, 400, 250)[3], 0, "its edge not drawn");
    assert!(!app.render_svg().unwrap().contains(">One<"), "nor exported");
    drag(&mut app, (400.0, 250.0), (400.0, 250.0));
    assert!(!app.selected.contains(&rect), "a click passes through it");
    tap(&mut app, UiAction::Layer(rect));
    assert!(app.selected.is_empty(), "its row does not select it");
    key(&mut app, "a", CMD);
    assert!(!app.selected.contains(&rect));
    // Kept in the file; undone in one step.
    let read = load_text(&save_text(&app.elements)).unwrap();
    assert!(read.iter().find(|e| e.id == rect).unwrap().hidden);
    key(&mut app, "z", CMD);
    assert!(!el(&app, rect).hidden && !el(&app, label).hidden);

    // Locked: drawn and exported, but a click or a box does not take it;
    // its arrow still holds to it.
    app.selected.clear();
    tap(&mut app, UiAction::LayerLock(ellipse));
    assert!(el(&app, ellipse).locked);
    let mut ov = Overlay::new(1200, 800);
    app.draw(&mut ov);
    assert!(app.render_svg().unwrap().matches("<path").count() > 0);
    drag(&mut app, (880.0, 320.0), (880.0, 320.0));
    assert!(!app.selected.contains(&ellipse));
    let x = el(&app, ellipse).x;
    drag(&mut app, (880.0, 320.0), (900.0, 360.0));
    assert_eq!(el(&app, ellipse).x, x, "not moved");
    drag(&mut app, (700.0, 100.0), (1100.0, 500.0));
    assert!(!app.selected.contains(&ellipse), "nor boxed");
    assert_eq!(el(&app, arrow).end_bind, Some(ellipse));
    let read = load_text(&save_text(&app.elements)).unwrap();
    assert!(read.iter().find(|e| e.id == ellipse).unwrap().locked);
    tap(&mut app, UiAction::LayerLock(ellipse));
    drag(&mut app, (880.0, 320.0), (880.0, 320.0));
    assert!(app.selected.contains(&ellipse), "unlocked, picked again");

    // On a phone, the toggles fit beside every row.
    app.view.sf = 3.0;
    app.size = (320 * 3, 568 * 3);
    app.touch = true;
    assert_fits(&app, "320×568, layers with their toggles");
}
