//! Lists: rows swiped open on actions at either side, and rows reordered
//! by dragging, by the keys and by assistive technology.

use threers_ui::input::{
    Event, Input, PointerButton, SwipeActions, SwipeEdge, SwipePhase, TouchPhase,
};
use threers_ui::reorder::{reorderable, ReorderStart};
use threers_ui::{style, FixedWidthText, NodeId, Ui};

type Log = Vec<String>;

fn layout(ui: &mut Ui) {
    ui.layout(400.0, 400.0, &mut FixedWidthText(7.0));
}

#[allow(clippy::too_many_arguments)]
fn touch(
    input: &mut Input<Log>,
    ui: &mut Ui,
    log: &mut Log,
    phase: TouchPhase,
    x: f32,
    y: f32,
    t: f64,
) {
    input.dispatch(
        ui,
        log,
        Event::Touch {
            id: 1,
            phase,
            x,
            y,
            time: t,
        },
    );
}

/// A finger from `x` on the row at `y`, `by` pixels sideways, let go.
fn slide(input: &mut Input<Log>, ui: &mut Ui, log: &mut Log, x: f32, y: f32, by: f32, t: f64) {
    touch(input, ui, log, TouchPhase::Start, x, y, t);
    for i in 1..=10 {
        let at = x + by * i as f32 / 10.0;
        touch(
            input,
            ui,
            log,
            TouchPhase::Move,
            at,
            y + 1.0,
            t + i as f64 * 0.02,
        );
    }
    touch(input, ui, log, TouchPhase::End, x + by, y + 1.0, t + 0.25);
    for i in 1..=40 {
        input.tick(ui, log, t + 0.25 + i as f64 / 60.0);
    }
}

fn swipe_list() -> (Ui, Input<Log>, NodeId, Vec<NodeId>) {
    let mut ui = Ui::new();
    let root = ui.root();
    let list = ui.add_box(
        root,
        style! { width: 300px; height: 200px; overflow: auto; },
    );
    let rows: Vec<NodeId> = (0..10)
        .map(|_| ui.add_box(list, style! { height: 40px; }))
        .collect();
    layout(&mut ui);
    let mut input: Input<Log> = Input::new();
    input.on_swipe_actions(
        list,
        SwipeActions::trailing(160.0).and_leading(80.0).full_swipe(),
        |log, _, row, edge| log.push(format!("{edge:?} {row:?}")),
    );
    (ui, input, list, rows)
}

#[test]
fn a_row_opens_on_either_side_and_a_full_swipe_acts() {
    let (mut ui, mut input, list, rows) = swipe_list();
    let mut log = vec![];
    // Rightwards: the leading actions, held open at their width.
    slide(&mut input, &mut ui, &mut log, 50.0, 60.0, 60.0, 0.0);
    let s = input.swipe(list).expect("open");
    assert_eq!(
        (s.row, s.phase, s.offset),
        (rows[1], SwipePhase::Open, 80.0)
    );
    // A tap on the leading actions is the app's: the row stays open.
    touch(
        &mut input,
        &mut ui,
        &mut log,
        TouchPhase::Start,
        20.0,
        60.0,
        1.0,
    );
    touch(
        &mut input,
        &mut ui,
        &mut log,
        TouchPhase::End,
        20.0,
        60.0,
        1.05,
    );
    assert_eq!(input.swipe(list).map(|s| s.phase), Some(SwipePhase::Open));
    // A tap elsewhere closes it.
    touch(
        &mut input,
        &mut ui,
        &mut log,
        TouchPhase::Start,
        200.0,
        150.0,
        1.2,
    );
    touch(
        &mut input,
        &mut ui,
        &mut log,
        TouchPhase::End,
        200.0,
        150.0,
        1.25,
    );
    for i in 1..=40 {
        input.tick(&mut ui, &mut log, 1.25 + i as f64 / 60.0);
    }
    assert_eq!(input.swipe(list), None);
    // Leftwards past half the trailing actions: open on them.
    slide(&mut input, &mut ui, &mut log, 250.0, 100.0, -100.0, 3.0);
    let s = input.swipe(list).expect("open");
    assert_eq!((s.row, s.offset), (rows[2], -160.0));
    // A touch with a row open only closes it.
    touch(
        &mut input,
        &mut ui,
        &mut log,
        TouchPhase::Start,
        200.0,
        20.0,
        4.0,
    );
    touch(
        &mut input,
        &mut ui,
        &mut log,
        TouchPhase::End,
        200.0,
        20.0,
        4.05,
    );
    for i in 1..=40 {
        input.tick(&mut ui, &mut log, 4.05 + i as f64 / 60.0);
    }
    assert_eq!(input.swipe(list), None);
    // All the way: the side's first action, at once.
    slide(&mut input, &mut ui, &mut log, 280.0, 140.0, -250.0, 5.0);
    slide(&mut input, &mut ui, &mut log, 10.0, 180.0, 250.0, 7.0);
    assert_eq!(
        log,
        [
            format!("{:?} {:?}", SwipeEdge::Trailing, rows[3]),
            format!("{:?} {:?}", SwipeEdge::Leading, rows[4]),
        ]
    );
}

#[test]
fn a_side_without_actions_does_not_slide() {
    let mut ui = Ui::new();
    let root = ui.root();
    let list = ui.add_box(
        root,
        style! { width: 300px; height: 200px; overflow: auto; },
    );
    for _ in 0..5 {
        ui.add_box(list, style! { height: 40px; });
    }
    layout(&mut ui);
    let mut input: Input<Log> = Input::new();
    input.on_swipe_actions(list, SwipeActions::trailing(80.0), |_, _, _, _| {});
    let mut log = vec![];
    touch(
        &mut input,
        &mut ui,
        &mut log,
        TouchPhase::Start,
        50.0,
        60.0,
        0.0,
    );
    touch(
        &mut input,
        &mut ui,
        &mut log,
        TouchPhase::Move,
        120.0,
        61.0,
        0.05,
    );
    assert_eq!(input.swipe(list).map(|s| s.offset), Some(0.0));
    // And without a full swipe, it stops a little past its actions.
    touch(
        &mut input,
        &mut ui,
        &mut log,
        TouchPhase::Move,
        -250.0,
        61.0,
        0.1,
    );
    assert_eq!(input.swipe(list).map(|s| s.offset), Some(-100.0));
}

struct Fruit {
    names: Vec<&'static str>,
}

fn fruit_list(
    start: ReorderStart,
) -> (
    Ui,
    Input<Fruit>,
    Fruit,
    NodeId,
    threers_ui::reorder::Reorder,
) {
    let mut ui = Ui::new();
    let mut input: Input<Fruit> = Input::new();
    let f = Fruit {
        names: vec!["apple", "pear", "plum", "fig"],
    };
    let root = ui.root();
    let list = ui.add_box(
        root,
        style! { display: flex; flex-direction: column; width: 200px; },
    );
    for n in &f.names {
        let row = ui.add_box(list, style! { height: 30px; display: flex; });
        let grip = ui.add_box(row, style! { width: 20px; });
        ui.add_text(grip, "≡");
        ui.add_text(row, *n);
    }
    let r = reorderable(
        &mut ui,
        &mut input,
        list,
        start,
        |f: &mut Fruit, _, from, to| {
            let n = f.names.remove(from);
            f.names.insert(to, n);
        },
    );
    layout(&mut ui);
    (ui, input, f, list, r)
}

fn names_shown(ui: &Ui, list: NodeId) -> Vec<String> {
    ui.children(list)
        .iter()
        .map(|&r| ui.text_content(r))
        .collect()
}

fn drag(input: &mut Input<Fruit>, ui: &mut Ui, f: &mut Fruit, x: f32, from: f32, to: f32) {
    let b = PointerButton::Primary;
    input.dispatch(
        ui,
        f,
        Event::PointerDown {
            x,
            y: from,
            button: b,
        },
    );
    for k in 1..=6 {
        let y = from + (to - from) * k as f32 / 6.0;
        input.dispatch(ui, f, Event::PointerMove { x, y });
        layout(ui);
    }
    input.dispatch(
        ui,
        f,
        Event::PointerUp {
            x,
            y: to,
            button: b,
        },
    );
    layout(ui);
}

#[test]
fn a_row_dragged_lands_where_it_is_let_go() {
    let (mut ui, mut input, mut f, list, r) = fruit_list(ReorderStart::Row);
    // apple (0..30) dragged down to the middle of plum's place.
    let b = PointerButton::Primary;
    input.dispatch(
        &mut ui,
        &mut f,
        Event::PointerDown {
            x: 50.0,
            y: 15.0,
            button: b,
        },
    );
    input.dispatch(&mut ui, &mut f, Event::PointerMove { x: 50.0, y: 50.0 });
    layout(&mut ui);
    // Its middle past plum's (75): it goes after plum.
    input.dispatch(&mut ui, &mut f, Event::PointerMove { x: 50.0, y: 80.0 });
    layout(&mut ui);
    // While dragged, it follows the pointer and the rows it passed make way.
    let (row, dy) = r.dragging().expect("lifted");
    assert_eq!(dy, 65.0);
    assert_eq!(ui.rect(row).y, 65.0);
    let pear = ui.children(list)[1];
    assert_eq!(ui.rect(pear).y, 0.0, "pear moved up into apple's place");
    input.dispatch(
        &mut ui,
        &mut f,
        Event::PointerUp {
            x: 50.0,
            y: 80.0,
            button: b,
        },
    );
    layout(&mut ui);
    assert_eq!(f.names, ["pear", "plum", "apple", "fig"]);
    assert_eq!(
        names_shown(&ui, list),
        ["≡ pear", "≡ plum", "≡ apple", "≡ fig"]
    );
    assert_eq!(ui.rect(pear).y, 0.0);
    assert_eq!(r.dragging(), None);
    // Up to the top.
    drag(&mut input, &mut ui, &mut f, 50.0, 105.0, 2.0);
    assert_eq!(f.names, ["fig", "pear", "plum", "apple"]);
    // A press that does not move is a click, not a drag.
    drag(&mut input, &mut ui, &mut f, 50.0, 40.0, 42.0);
    assert_eq!(f.names, ["fig", "pear", "plum", "apple"]);
}

#[test]
fn with_grips_only_a_grip_starts_a_drag() {
    let (mut ui, mut input, mut f, list, r) = fruit_list(ReorderStart::Handle);
    for &row in ui.children(list).to_vec().iter() {
        let grip = ui.children(row)[0];
        r.handle(&mut ui, grip);
    }
    drag(&mut input, &mut ui, &mut f, 100.0, 15.0, 80.0);
    assert_eq!(f.names, ["apple", "pear", "plum", "fig"], "not on a grip");
    drag(&mut input, &mut ui, &mut f, 5.0, 15.0, 80.0);
    assert_eq!(f.names, ["pear", "plum", "apple", "fig"]);
}

#[test]
fn rows_move_by_keys_and_by_assistive_technology() {
    let (mut ui, mut input, mut f, list, _) = fruit_list(ReorderStart::Row);
    input.tick(&mut ui, &mut f, 0.0);
    let pear = ui.children(list)[1];
    ui.semantics_mut(pear).focusable = Some(true);
    input.set_focus(&mut ui, &mut f, Some(pear));
    input
        .simulate_keystrokes(&mut ui, &mut f, "alt-down")
        .unwrap();
    assert_eq!(f.names, ["apple", "plum", "pear", "fig"]);
    input
        .simulate_keystrokes(&mut ui, &mut f, "alt-up alt-up alt-up")
        .unwrap();
    assert_eq!(f.names, ["pear", "apple", "plum", "fig"]);
    // Each row offers the moves.
    layout(&mut ui);
    let fig = ui.children(list)[3];
    let tree = ui.accessibility_tree();
    let node = tree.iter().find(|a| a.id == fig).unwrap();
    assert_eq!(node.actions, ["Move up", "Move down"]);
    assert!(input.accessibility_action(&mut ui, &mut f, fig, "Move up"));
    input.tick(&mut ui, &mut f, 1.0);
    assert_eq!(f.names, ["pear", "apple", "fig", "plum"]);
}
