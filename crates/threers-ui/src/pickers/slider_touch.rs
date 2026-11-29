use super::*;
use crate::input::TouchPhase;
use crate::FixedWidthText;

/// A page that scrolls, a slider in it, and much more below.
fn page() -> (Ui, Input<(f32, f32)>, NodeId) {
    let mut ui = Ui::new();
    let mut input: Input<(f32, f32)> = Input::new();
    let root = ui.root();
    let page = ui.add_box(root, style! { width: 300px; height: 200px; overflow-y: auto; display: flex; flex-direction: column; });
    let v = Binding::new(|s: &(f32, f32)| s.0, |s: &mut (f32, f32), x| s.0 = x);
    let row = ui.add_box(page, style! { flex-shrink: 0; });
    slider(
        &mut ui,
        &mut input,
        &(0.5, 0.0),
        row,
        "Opacity",
        v,
        0.0..=1.0,
        0.01,
    );
    ui.add_box(page, style! { height: 2000px; flex-shrink: 0; });
    ui.layout(300.0, 200.0, &mut FixedWidthText(7.0));
    (ui, input, page)
}

fn touch(ui: &mut Ui, input: &mut Input<(f32, f32)>, s: &mut (f32, f32), path: &[(f32, f32)]) {
    let (x, y) = path[0];
    input.dispatch(
        ui,
        s,
        Event::Touch {
            id: 1,
            phase: TouchPhase::Start,
            x,
            y,
            time: 0.0,
        },
    );
    for (i, &(x, y)) in path.iter().enumerate().skip(1) {
        input.dispatch(
            ui,
            s,
            Event::Touch {
                id: 1,
                phase: TouchPhase::Move,
                x,
                y,
                time: i as f64 * 0.016,
            },
        );
    }
    let &(x, y) = path.last().unwrap();
    input.dispatch(
        ui,
        s,
        Event::Touch {
            id: 1,
            phase: TouchPhase::End,
            x,
            y,
            time: path.len() as f64 * 0.016,
        },
    );
    ui.layout(300.0, 200.0, &mut FixedWidthText(7.0));
}

#[test]
fn a_finger_up_a_slider_scrolls_the_page_and_leaves_the_value() {
    let (mut ui, mut input, page) = page();
    let mut s = (0.5, 0.0);
    let track = ui
        .accessibility_tree()
        .into_iter()
        .find(|a| a.role == Role::Slider)
        .unwrap()
        .bounds;
    let (x, y) = (track.x + track.width * 0.9, track.y + track.height / 2.0);
    touch(
        &mut ui,
        &mut input,
        &mut s,
        &[(x, y), (x, y - 20.0), (x, y - 60.0), (x, y - 120.0)],
    );
    assert_eq!(s.0, 0.5, "the slider kept its value");
    assert!(
        ui.scroll_extent(page).2 > 50.0,
        "the page scrolled: {}",
        ui.scroll_extent(page).2
    );
}

#[test]
fn a_finger_along_a_slider_slides_it_and_a_tap_sets_it() {
    let (mut ui, mut input, page) = page();
    let mut s = (0.5, 0.0);
    let track = ui
        .accessibility_tree()
        .into_iter()
        .find(|a| a.role == Role::Slider)
        .unwrap()
        .bounds;
    let (y, x0) = (track.y + track.height / 2.0, track.x + track.width / 2.0);
    touch(
        &mut ui,
        &mut input,
        &mut s,
        &[
            (x0, y),
            (x0 + 20.0, y + 2.0),
            (track.x + track.width, y + 3.0),
        ],
    );
    assert!(s.0 > 0.95, "slid to the end: {}", s.0);
    assert_eq!(ui.scroll_extent(page).2, 0.0, "the page stayed");
    touch(&mut ui, &mut input, &mut s, &[(track.x + 10.0, y)]);
    assert!(s.0 < 0.05, "a tap at its start: {}", s.0);
}
