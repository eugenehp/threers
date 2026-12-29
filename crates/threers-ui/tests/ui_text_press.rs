//! Pressing in text inputs in a real browser, where the standard library has
//! no clock (`Instant::now` panics, and the whole app stops with it):
//! `PACKAGE=threers-ui TEST=ui_text_press scripts/wasm-browser-test.sh`.
#![cfg(target_arch = "wasm32")]

use threers_ui::input::{Event, Input, PointerButton};
use threers_ui::{binding, shadcn, FixedWidthText, NodeId, Ui};
use wasm_bindgen_test::{wasm_bindgen_test, wasm_bindgen_test_configure};

wasm_bindgen_test_configure!(run_in_browser);

#[derive(Default)]
struct Form {
    name: String,
    about: String,
}

#[wasm_bindgen_test]
fn text_inputs_take_presses_and_a_double_press_picks_a_word() {
    let mut ui = Ui::new();
    shadcn::install(&mut ui);
    let mut input: Input<Form> = Input::new();
    let mut s = Form {
        name: "one two three".into(),
        about: "four five".into(),
    };
    let root = ui.root();
    let name = shadcn::input(
        &mut ui,
        &mut input,
        &s,
        root,
        "Name",
        binding!(|s: Form| s.name),
    );
    let about = shadcn::textarea(
        &mut ui,
        &mut input,
        &s,
        root,
        "About",
        binding!(|s: Form| s.about),
        3,
    );
    ui.layout(400.0, 300.0, &mut FixedWidthText(7.0));
    let press = |ui: &mut Ui, input: &mut Input<Form>, s: &mut Form, n: NodeId| {
        let r = ui.rect(n);
        let (x, y) = (r.x + 20.0, r.y + 16.0);
        let button = PointerButton::Primary;
        input.dispatch(ui, s, Event::PointerDown { x, y, button });
        input.dispatch(ui, s, Event::PointerUp { x, y, button });
    };
    for n in [name, about] {
        press(&mut ui, &mut input, &mut s, n);
        press(&mut ui, &mut input, &mut s, n);
        let (_, text, a, c) = input.focused_text(&ui, &s).expect("focus");
        assert_eq!(c.abs_diff(a), text.find(' ').unwrap(), "a word of {text:?}");
    }
}
