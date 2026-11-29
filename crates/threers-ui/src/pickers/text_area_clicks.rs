use super::*;
use crate::input::PointerButton;
use crate::FixedWidthText;

fn area() -> (Ui, Input<String>, String, NodeId) {
    let mut ui = Ui::new();
    let mut input = Input::new();
    let text = String::from("first line\nsecond line");
    let root = ui.root();
    let b = text_area(
        &mut ui,
        &mut input,
        &text,
        root,
        "notes",
        Binding::new(|s: &String| s.clone(), |s: &mut String, v| *s = v),
        3,
    );
    ui.layout(400.0, 200.0, &mut FixedWidthText(7.0));
    (ui, input, text, b)
}

/// A press on row `row`, just after letter `letters` of it.
fn press(
    ui: &mut Ui,
    input: &mut Input<String>,
    text: &mut String,
    b: NodeId,
    row: usize,
    letters: f32,
) {
    let r = ui.rect(ui.children(ui.children(b)[0])[row]);
    let (x, y) = (r.x + letters * 7.0 + 1.0, r.y + r.height / 2.0);
    let button = PointerButton::Primary;
    for e in [
        Event::PointerDown { x, y, button },
        Event::PointerUp { x, y, button },
    ] {
        input.dispatch(ui, text, e);
    }
    ui.layout(400.0, 200.0, &mut FixedWidthText(7.0));
}

#[test]
fn a_press_on_a_row_places_the_caret_there_two_select_its_word() {
    let (mut ui, mut input, mut text, b) = area();
    press(&mut ui, &mut input, &mut text, b, 1, 6.0);
    input.type_text(&mut ui, &mut text, "!");
    assert_eq!(
        text, "first line\nsecond! line",
        "the caret where the press fell, on its row"
    );

    let (mut ui, mut input, mut text, b) = area();
    press(&mut ui, &mut input, &mut text, b, 1, 9.0);
    press(&mut ui, &mut input, &mut text, b, 1, 9.0);
    input.type_text(&mut ui, &mut text, "row");
    assert_eq!(text, "first line\nsecond row", "two presses: the word");
}

/// A drag held past the bottom of a box that scrolls goes on selecting
/// the rows that scroll into it.
#[test]
fn a_drag_past_the_edge_scrolls_and_selects_on() {
    let mut ui = Ui::new();
    let mut input = Input::new();
    let mut text = (0..12)
        .map(|i| format!("line {i}"))
        .collect::<Vec<_>>()
        .join("\n");
    let root = ui.root();
    let frame = ui.add_box(
        root,
        style! { width: 200px; height: 60px; display: flex; flex-direction: column; },
    );
    let b = text_area(
        &mut ui,
        &mut input,
        &text,
        frame,
        "notes",
        Binding::new(|s: &String| s.clone(), |s: &mut String, v| *s = v),
        2,
    );
    let layout = |ui: &mut Ui| ui.layout(400.0, 300.0, &mut FixedWidthText(7.0));
    layout(&mut ui);
    let r = ui.rect(b);
    assert!(r.height <= 61.0, "{r:?}");
    let button = PointerButton::Primary;
    let row0 = ui.rect(ui.children(ui.children(b)[0])[0]);
    input.dispatch(
        &mut ui,
        &mut text,
        Event::PointerDown {
            x: row0.x + 1.0,
            y: row0.y + 4.0,
            button,
        },
    );
    let (x, y) = (r.x + 20.0, r.y + r.height + 30.0);
    input.dispatch(&mut ui, &mut text, Event::PointerMove { x, y });
    let mut t = 0.0;
    for _ in 0..120 {
        t += 1.0 / 60.0;
        input.tick(&mut ui, &mut text, t);
        layout(&mut ui);
    }
    assert!(ui.style(b).scroll_top > 0.0, "it scrolled");
    input.dispatch(&mut ui, &mut text, Event::PointerUp { x, y, button });
    input.type_text(&mut ui, &mut text, "|");
    assert!(text.starts_with('|'), "{text}");
    // (more rows went than the box shows: 3)
    assert!(text.lines().count() < 12 - 3, "{text}");
}

/// A line wider than the box goes on in the next row, and a press there
/// places the caret in that part of the line.
#[test]
fn a_long_line_wraps_and_its_rows_take_presses() {
    let mut ui = Ui::new();
    let mut input = Input::new();
    let mut text = String::from("one two three four five six seven");
    let root = ui.root();
    let frame = ui.add_box(
        root,
        style! { width: 120px; display: flex; flex-direction: column; },
    );
    let b = text_area(
        &mut ui,
        &mut input,
        &text,
        frame,
        "notes",
        Binding::new(|s: &String| s.clone(), |s: &mut String, v| *s = v),
        3,
    );
    ui.layout(400.0, 200.0, &mut FixedWidthText(7.0));
    // (drawn again now its width is known)
    input.tick(&mut ui, &mut text, 0.0);
    ui.layout(400.0, 200.0, &mut FixedWidthText(7.0));
    let shown = ui.children(b)[0];
    let rows = ui.children(shown).len();
    assert!(rows >= 3, "{rows} rows");
    for &r in ui.children(shown) {
        assert!(ui.rect(r).width <= 120.0, "{:?}", ui.rect(r));
    }
    // the second row's first letter
    let r = ui.rect(ui.children(shown)[1]);
    let button = PointerButton::Primary;
    let (x, y) = (r.x + 1.0, r.y + r.height / 2.0);
    for e in [
        Event::PointerDown { x, y, button },
        Event::PointerUp { x, y, button },
    ] {
        input.dispatch(&mut ui, &mut text, e);
    }
    input.type_text(&mut ui, &mut text, "|");
    let second = crate::fields::wrap_rows(
        "one two three four five six seven",
        ui.rect(shown).width - 1.0,
        &style! { font-size: 13px; },
    )[1]
    .0;
    assert_eq!(text.find('|'), Some(second), "{text}");
}

fn key(ui: &mut Ui, input: &mut Input<String>, text: &mut String, k: &str) {
    let modifiers = crate::text_field::KeyModifiers::default();
    input.dispatch(
        ui,
        text,
        Event::Key {
            key: k.into(),
            modifiers,
        },
    );
    input.tick(ui, text, 0.0);
    ui.layout(400.0, 300.0, &mut FixedWidthText(7.0));
}

/// Down and Up go by the rows a wrapped line is drawn in, to the letter
/// as far across, and past the last row to the end.
#[test]
fn up_and_down_go_by_the_rows_drawn() {
    let mut ui = Ui::new();
    let mut input = Input::new();
    let mut text = String::from("one two three four five six seven");
    let root = ui.root();
    let frame = ui.add_box(
        root,
        style! { width: 120px; display: flex; flex-direction: column; },
    );
    let b = text_area(
        &mut ui,
        &mut input,
        &text,
        frame,
        "notes",
        Binding::new(|s: &String| s.clone(), |s: &mut String, v| *s = v),
        3,
    );
    ui.layout(400.0, 300.0, &mut FixedWidthText(7.0));
    input.tick(&mut ui, &mut text, 0.0);
    ui.layout(400.0, 300.0, &mut FixedWidthText(7.0));
    let shown = ui.children(b)[0];
    let rows = area_rows(&ui, shown, &text);
    assert!(rows.len() >= 3, "{rows:?}");
    // the first row's second letter
    let r = ui.rect(ui.children(shown)[0]);
    let button = PointerButton::Primary;
    let at = |i: f32| (r.x + i * 7.15 + 1.0, r.y + r.height / 2.0);
    let (x, y) = at(1.0);
    for e in [
        Event::PointerDown { x, y, button },
        Event::PointerUp { x, y, button },
    ] {
        input.dispatch(&mut ui, &mut text, e);
    }
    key(&mut ui, &mut input, &mut text, "ArrowDown");
    input.type_text(&mut ui, &mut text, "|");
    assert_eq!(text.find('|'), Some(rows[1].0 + 1), "{text}");
    for _ in 0..rows.len() + 1 {
        key(&mut ui, &mut input, &mut text, "ArrowDown");
    }
    input.type_text(&mut ui, &mut text, "$");
    assert!(text.ends_with('$'), "past the last row, the end: {text}");
}

/// Keys moving the caret below what the box shows scroll it there.
#[test]
fn the_caret_moved_out_of_view_is_scrolled_to() {
    let mut ui = Ui::new();
    let mut input = Input::new();
    let mut text = (0..12)
        .map(|i| format!("line {i}"))
        .collect::<Vec<_>>()
        .join("\n");
    let root = ui.root();
    let frame = ui.add_box(
        root,
        style! { width: 200px; height: 60px; display: flex; flex-direction: column; },
    );
    let b = text_area(
        &mut ui,
        &mut input,
        &text,
        frame,
        "notes",
        Binding::new(|s: &String| s.clone(), |s: &mut String, v| *s = v),
        2,
    );
    ui.layout(400.0, 300.0, &mut FixedWidthText(7.0));
    let r = ui.rect(ui.children(ui.children(b)[0])[0]);
    let (x, y, button) = (r.x + 1.0, r.y + 4.0, PointerButton::Primary);
    for e in [
        Event::PointerDown { x, y, button },
        Event::PointerUp { x, y, button },
    ] {
        input.dispatch(&mut ui, &mut text, e);
    }
    for _ in 0..9 {
        key(&mut ui, &mut input, &mut text, "ArrowDown");
    }
    // (once more: laid out where it went)
    input.tick(&mut ui, &mut text, 0.0);
    ui.layout(400.0, 300.0, &mut FixedWidthText(7.0));
    assert!(ui.style(b).scroll_top > 0.0, "scrolled");
    let (row, view) = (ui.rect(ui.children(ui.children(b)[0])[9]), ui.rect(b));
    assert!(
        row.y >= view.y && row.y + row.height <= view.y + view.height,
        "{row:?} in {view:?}"
    );
}

/// Home and End go to the ends of the row drawn; Page Down a box of rows.
#[test]
fn home_end_and_page_go_by_rows_drawn() {
    let mut ui = Ui::new();
    let mut input = Input::new();
    let mut text = String::from("one two three four five six seven");
    let root = ui.root();
    let frame = ui.add_box(
        root,
        style! { width: 120px; display: flex; flex-direction: column; },
    );
    let b = text_area(
        &mut ui,
        &mut input,
        &text,
        frame,
        "notes",
        Binding::new(|s: &String| s.clone(), |s: &mut String, v| *s = v),
        3,
    );
    ui.layout(400.0, 300.0, &mut FixedWidthText(7.0));
    input.tick(&mut ui, &mut text, 0.0);
    ui.layout(400.0, 300.0, &mut FixedWidthText(7.0));
    let shown = ui.children(b)[0];
    let rows = area_rows(&ui, shown, &text);
    // a press in the second row, then End: before the space it broke at
    let r = ui.rect(ui.children(shown)[1]);
    let (x, y, button) = (r.x + 8.0, r.y + r.height / 2.0, PointerButton::Primary);
    for e in [
        Event::PointerDown { x, y, button },
        Event::PointerUp { x, y, button },
    ] {
        input.dispatch(&mut ui, &mut text, e);
    }
    key(&mut ui, &mut input, &mut text, "End");
    input.type_text(&mut ui, &mut text, "|");
    let end_of_second = rows[2].0 - 1;
    assert_eq!(text.find('|'), Some(end_of_second), "{text}");
    key(&mut ui, &mut input, &mut text, "Home");
    input.type_text(&mut ui, &mut text, "^");
    assert_eq!(text.find('^'), Some(rows[1].0), "{text}");

    // Page Down in a box of 12 lines that shows about 2: two rows on
    let mut text = (0..12)
        .map(|i| format!("line {i}"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut ui = Ui::new();
    let mut input = Input::new();
    let root = ui.root();
    let frame = ui.add_box(
        root,
        style! { width: 200px; height: 60px; display: flex; flex-direction: column; },
    );
    let b = text_area(
        &mut ui,
        &mut input,
        &text,
        frame,
        "notes",
        Binding::new(|s: &String| s.clone(), |s: &mut String, v| *s = v),
        2,
    );
    ui.layout(400.0, 300.0, &mut FixedWidthText(7.0));
    let page = rows_shown(&ui, b, ui.children(b)[0]);
    assert!((1..=3).contains(&page), "{page}");
    let r = ui.rect(ui.children(ui.children(b)[0])[0]);
    let (x, y) = (r.x + 1.0, r.y + 4.0);
    for e in [
        Event::PointerDown { x, y, button },
        Event::PointerUp { x, y, button },
    ] {
        input.dispatch(&mut ui, &mut text, e);
    }
    key(&mut ui, &mut input, &mut text, "PageDown");
    input.type_text(&mut ui, &mut text, "|");
    assert!(
        text.lines().nth(page).is_some_and(|l| l.starts_with('|')),
        "{page}: {text}"
    );
}
